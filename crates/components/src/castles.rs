//! Custom Castles (CC12 of `PARITY-compositions.md`; `05e` §9): a selected group of up to 256
//! items saved under a name, added again later at the camera's centre with new ids.
//!
//! The Program owns the scene and the files: it captures the selection (the items, the Areas they
//! link, their layout children and group members, positions relative to the group's centre),
//! writes the file into the Custom Castles directory (at most 4 MiB a file, 256 files, 32 MiB in
//! all) and adds a Castle's items back. This module is the model the Program and the library
//! tool share — a list and a status the Program sets, an outbox of operations it carries out — and
//! the tool: a name field, "Save the selection", and the saved Castles with Add and Delete. The
//! Program drains [`Castles::take_ops`] in its turn-end hook, does the work off the Content thread
//! and answers through `World::poster` with [`Castles::set_list`] and [`Castles::done`].

use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::jobs::Poster;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, ShellEvent, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The most items a Castle holds.
pub const MAX_ITEMS: usize = 256;
/// The longest name, in characters.
pub const MAX_NAME: usize = 80;

const INK: u32 = rgba(30, 32, 38, 255);
const MUTED: u32 = rgba(100, 104, 112, 255);
const PANEL: u32 = rgba(248, 248, 250, 255);
const BUTTON: u32 = rgba(232, 234, 240, 255);

/// A saved Castle, as the Program lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CastleEntry {
    /// The file, as the Program names it back in [`CastleOp::Add`] and [`CastleOp::Delete`].
    pub file: Arc<str>,
    pub name: Arc<str>,
    pub items: u32,
    pub bytes: u64,
}

/// What the user asked of the Castles, for the Program to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CastleOp {
    /// Save these items (the selection, at most [`MAX_ITEMS`]) under this name.
    Save { name: Arc<str>, items: Vec<ItemId> },
    /// Add a saved Castle's items at the camera's centre, with new ids.
    Add { file: Arc<str> },
    Delete { file: Arc<str> },
    /// Read the list again.
    Refresh,
}

/// A name a Castle can have: 1–80 characters once trimmed, no control characters.
pub fn check_name(name: &str) -> Result<Arc<str>, &'static str> {
    let t = name.trim();
    if t.is_empty() {
        return Err("Give the Castle a name");
    }
    if t.chars().count() > MAX_NAME {
        return Err("A Castle's name is at most 80 characters");
    }
    if t.chars().any(char::is_control) {
        return Err("A Castle's name cannot hold control characters");
    }
    Ok(Arc::from(t))
}

/// The Castles' model, shared by the library tools and the Program.
pub struct Castles {
    /// The saved Castles (the Program's).
    pub list: Signal<Vec<CastleEntry>>,
    /// What happened last ("Saved “Room”", or why it failed).
    pub status: Signal<Option<Arc<str>>>,
    /// An operation is being carried out.
    pub busy: Signal<bool>,
    /// The selection, as the Stage last said (`ShellEvent::Selection`).
    pub selection: Signal<Vec<ItemId>>,
    ops: RefCell<Vec<CastleOp>>,
}

impl std::fmt::Debug for Castles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Castles").field("ops", &self.ops.borrow().len()).finish_non_exhaustive()
    }
}

impl Castles {
    /// The model, in Content's root scope (it lives as long as Content), listening for the
    /// selection; it asks the Program for the list once.
    pub fn new(w: &mut World) -> Rc<Castles> {
        let root = w.rt().root();
        let c = w.within(root, |w| Castles { list: w.signal(Vec::new()), status: w.signal(None), busy: w.signal(false), selection: w.signal(Vec::new()), ops: RefCell::new(vec![CastleOp::Refresh]) });
        let c = Rc::new(c);
        // Found by the Program's answers, which run with only the World.
        w.set_ext(c.clone());
        let c2 = c.clone();
        w.within(root, |w| {
            w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
                if let ShellEvent::Selection { items, .. } = ev {
                    w.set(c2.selection, items.clone());
                }
            }))
        });
        c
    }

    /// What the user asked since the Program last looked (its turn-end hook).
    pub fn take_ops(&self) -> Vec<CastleOp> {
        std::mem::take(&mut *self.ops.borrow_mut())
    }

    /// Asks to save `items` as a Castle named `name`: refused here when the name or the count is
    /// not one a Castle can have.
    pub fn save(&self, w: &mut World, name: &str, items: Vec<ItemId>) -> Result<(), &'static str> {
        let name = check_name(name)?;
        if items.is_empty() {
            return Err("Select the items to save first");
        }
        if items.len() > MAX_ITEMS {
            return Err("A Castle holds at most 256 items");
        }
        self.push(w, CastleOp::Save { name, items });
        Ok(())
    }

    pub fn add(&self, w: &mut World, file: Arc<str>) {
        self.push(w, CastleOp::Add { file });
    }

    pub fn delete(&self, w: &mut World, file: Arc<str>) {
        self.push(w, CastleOp::Delete { file });
    }

    fn push(&self, w: &mut World, op: CastleOp) {
        self.ops.borrow_mut().push(op);
        w.set(self.busy, true);
    }

    /// The Program's answer: the saved Castles.
    pub fn set_list(&self, w: &mut World, mut entries: Vec<CastleEntry>) {
        entries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.file.cmp(&b.file)));
        w.set(self.list, entries);
    }

    /// The Program's answer to an operation: what to tell the user, or why it failed.
    pub fn done(&self, w: &mut World, result: Result<Arc<str>, Arc<str>>) {
        w.set(self.busy, false);
        w.set(self.status, Some(match result {
            Ok(m) | Err(m) => m,
        }));
    }

    /// [`Castles::set_list`] from another thread (the Program's file work): it runs on the Content
    /// thread in its next turn.
    pub fn post_list(poster: &Poster, entries: Vec<CastleEntry>) {
        poster.post(move |w: &mut World| {
            if let Some(c) = w.ext::<Castles>() {
                c.set_list(w, entries);
            }
        });
    }

    /// [`Castles::done`] from another thread.
    pub fn post_done(poster: &Poster, result: Result<Arc<str>, Arc<str>>) {
        poster.post(move |w: &mut World| {
            if let Some(c) = w.ext::<Castles>() {
                c.done(w, result);
            }
        });
    }
}

fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle { face: 0, size, line_height: 1.3, colour }
}

fn button(w: &mut World, parent: NodeIdx, label: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let b = w.node(parent, NodeKind::Box, LayoutStyle::row().pad(6.0), Visual { fill: BUTTON, radius: 4.0, ..Visual::NONE });
    w.label(b, LayoutStyle::default(), text(13.0, INK), label);
    w.semantics(b, Semantics { role: Role::Button, name: Some(Arc::from(label)), ..Default::default() });
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    b
}

/// The Castles library: save the selection under a name; the saved Castles, each with Add and
/// Delete; what happened last.
pub fn castles_tool(castles: Rc<Castles>) -> Builder {
    Rc::new(move |w: &mut World, _item: ItemId, root: NodeIdx| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(12.0).gap(8.0), Visual { fill: PANEL, radius: 6.0, ..Visual::NONE });
        let title = w.label(col, LayoutStyle::default(), text(16.0, INK), "Castles");
        w.semantics(title, Semantics { role: Role::Label, name: Some("Castles".into()), ..Default::default() });
        // Save the selection.
        let row = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
        let name = w.field(row, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0), Visual { fill: rgba(255, 255, 255, 255), radius: 4.0, ..Visual::NONE }, text(13.0, INK), FieldBinding::Local, false);
        w.semantics(name, Semantics { role: Role::TextInput, name: Some("Castle name".into()), ..Default::default() });
        let c = castles.clone();
        let save = move |w: &mut World| {
            let typed = w.field_text(name).unwrap_or("").to_string();
            let items = w.peek(c.selection).unwrap_or_default();
            match c.save(w, &typed, items) {
                Ok(()) => w.set_field_text(name, ""),
                Err(why) => w.set(c.status, Some(Arc::from(why))),
            }
        };
        button(w, row, "Save the selection", save);
        let c = castles.clone();
        let hint = w.bound_label(col, LayoutStyle::default(), text(12.0, MUTED), move |w| {
            let n = w.get(c.selection).len();
            Arc::from(match n {
                0 => "Select items on the canvas to save them as a Castle".to_string(),
                1 => "1 item selected".to_string(),
                n => format!("{n} items selected"),
            })
        });
        w.semantics(hint, Semantics { role: Role::Label, ..Default::default() });
        // The saved Castles: rows made again when the list changes.
        let list = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
        let c = castles.clone();
        w.effect(move |w| {
            let entries = w.get(c.list);
            if entries.is_empty() {
                w.label(list, LayoutStyle::default(), text(13.0, MUTED), "No Castles saved yet.");
                return;
            }
            for e in entries {
                let r = w.node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(8.0), Visual::NONE);
                let kb = e.bytes.div_ceil(1024);
                let t = w.label(r, LayoutStyle::default().w(Sizing::Fill(1.0)), text(13.0, INK), &format!("{} · {} items · {kb} KB", e.name, e.items));
                w.semantics(t, Semantics { role: Role::Label, name: Some(e.name.clone()), ..Default::default() });
                let (c1, f1) = (c.clone(), e.file.clone());
                let add = button(w, r, "Add", move |w| c1.add(w, f1.clone()));
                w.semantics(add, Semantics { role: Role::Button, name: Some(Arc::from(format!("Add {}", e.name))), ..Default::default() });
                let (c2, f2) = (c.clone(), e.file.clone());
                let del = button(w, r, "Delete", move |w| c2.delete(w, f2.clone()));
                w.semantics(del, Semantics { role: Role::Button, name: Some(Arc::from(format!("Delete {}", e.name))), ..Default::default() });
            }
        });
        let c = castles.clone();
        let status = w.bound_label(col, LayoutStyle::default(), text(12.0, MUTED), move |w| {
            if w.get(c.busy) {
                return Arc::from("Working…");
            }
            w.get(c.status).unwrap_or_else(|| Arc::from(""))
        });
        w.semantics(status, Semantics { role: Role::Label, live: Some(lince_content::rows::Live::Polite), ..Default::default() });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert_eq!(check_name("  Room  ").as_deref(), Ok("Room"));
        assert!(check_name("   ").is_err());
        assert!(check_name(&"x".repeat(81)).is_err());
        assert!(check_name(&"é".repeat(80)).is_ok(), "characters, not bytes");
        assert!(check_name("a\u{7}b").is_err());
    }
}
