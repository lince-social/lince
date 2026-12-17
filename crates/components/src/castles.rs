//! Custom Castles (`05e` §9): a selected group of up to 256
//! items saved under a name, added again later at the camera's centre with new ids.
//!
//! The Program owns the scene and the files: it captures the selection (the items, the Areas they
//! link, their layout children and group members, positions relative to the group's centre),
//! writes the file into the Custom Castles directory (at most 4 MiB a file, 256 files, 32 MiB in
//! all) and adds a Castle's items back. This module is the model the Program and the library
//! component share — a list and a status the Program sets, an outbox of operations it carries out — and
//! the component: a name field, "Save the selection", and the saved Castles with Add and Delete. The
//! Program drains [`Castles::take_ops`] in its turn-end hook, does the work off the Content thread
//! and answers through `World::poster` with [`Castles::set_list`] and [`Castles::done`].

pub mod selection;

use lince_content::jobs::Poster;
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, ShellEvent, World};
use lince_controls::icon::{self, Icon};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The most items a Castle holds.
pub const MAX_ITEMS: usize = 256;
/// The longest name, in characters.
pub const MAX_NAME: usize = 80;

use crate::look::INK;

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
    Save {
        name: Arc<str>,
        items: Vec<ItemId>,
    },
    /// Add a saved Castle's items at the camera's centre, with new ids.
    Add {
        file: Arc<str>,
    },
    Delete {
        file: Arc<str>,
    },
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

/// The Castles' model, shared by the library components and the Program.
pub struct Castles {
    /// The saved Castles (the Program's).
    pub list: Signal<Vec<CastleEntry>>,
    /// What happened last ("Saved “Room”", or why it failed).
    pub status: Signal<Option<Arc<str>>>,
    /// An operation is being carried out.
    pub busy: Signal<bool>,
    /// The selection, as the Stage last said (`ShellEvent::Selection`).
    pub selection: Signal<Vec<ItemId>>,
    draft: Signal<Arc<str>>,
    /// Where the Program keeps the files (the info of the old Custom heading and each entry).
    pub directory: Signal<Option<Arc<str>>>,
    ops: RefCell<Vec<CastleOp>>,
}

impl std::fmt::Debug for Castles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Castles")
            .field("ops", &self.ops.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Castles {
    /// The model, in Content's root scope (it lives as long as Content), listening for the
    /// selection; it asks the Program for the list once.
    pub fn new(w: &mut World) -> Rc<Castles> {
        let root = w.rt().root();
        let c = w.within(root, |w| Castles {
            list: w.signal(Vec::new()),
            status: w.signal(None),
            busy: w.signal(false),
            selection: w.signal(Vec::new()),
            draft: w.signal("".into()),
            directory: w.signal(None),
            ops: RefCell::new(vec![CastleOp::Refresh]),
        });
        let c = Rc::new(c);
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

    pub fn refresh(&self, w: &mut World) {
        self.push(w, CastleOp::Refresh);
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
        w.set(
            self.status,
            Some(match result {
                Ok(m) | Err(m) => m,
            }),
        );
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

/// Text on the old line height: the old custom Castles' heading was 18 px and their lines 14
/// (`custom_castle/ui.rs` at `51684cbe`).
fn text(size: f32, colour: u32) -> TextStyle {
    let size = if size >= 15.0 { 18.0 } else { 14.0 };
    TextStyle {
        face: 0,
        size,
        line_height: 1.2,
        colour,
    }
}

/// The old panel button (14 px in the accent border, padded 8 × 5, 30 high).
fn button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    crate::parts::button(w, parent, label, f)
}

/// The old Custom section (`custom_castle/ui.rs` at `51684cbe`): the heading "Custom" with its
/// info (where the files are) and "Refresh custom Castles from disk"; the 14 px instruction; the
/// name's one-line editor (36 high, the accent border) with the save icon button; what happened
/// last, while there is something; "No custom Castles saved yet." or each saved Castle as the old
/// store entry (its name 16 px over "A saved composition of N parts." 13 px, padded 10 in the
/// accent border; a press adds it at the camera's centre).
pub fn castles_component(castles: Rc<Castles>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(crate::parts::PANEL_PAD)
                .gap(crate::parts::GAP)
                .clip(),
            crate::look::card_visual(),
        );
        let heading = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(8.0)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let title = w.label(heading, LayoutStyle::default(), text(18.0, INK), "Custom");
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some("Castles".into()),
                ..Default::default()
            },
        );
        let info = icon::icon_button(
            w,
            heading,
            Icon::Info,
            "Where custom Castles are saved",
            |_| {},
        );
        let c = castles.clone();
        w.effect(move |w| {
            let tip = match w.get(c.directory) {
                Some(dir) => format!("Your custom Castles are saved as files in {dir}. Back up these files before switching computers or wiping this one. Copy them into the same folder on another computer, then refresh Custom. Each entry's info shows its file."),
                None => "Your custom Castles are saved as files in this Organ's data folder.".to_string(),
            };
            w.untrack(|w| {
                lince_controls::look::tip(w, info, &tip, false);
                w.hit_dirty.insert(item);
            });
        });
        let c = castles.clone();
        icon::icon_button(
            w,
            heading,
            Icon::Reset,
            "Refresh custom Castles from disk",
            move |w| c.refresh(w),
        );
        crate::parts::label(
            w,
            col,
            14.0,
            "Select Sands or a group, name it, then save it here.",
        );
        let row = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(8.0)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let name = w.field(
            row,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(NAME_H))
                .pad(crate::parts::FIELD_PAD),
            Visual {
                border: 1.0,
                ..crate::look::field_visual()
            },
            TextStyle {
                line_height: 1.25,
                ..crate::parts::text(crate::parts::INPUT)
            },
            FieldBinding::Local,
            false,
        );
        w.semantics(
            name,
            Semantics {
                role: Role::TextInput,
                name: Some("Custom Castle name".into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&name) {
            fs.field.max_chars = MAX_NAME;
        }
        lince_controls::look::tip(w, name, "Custom Castle name", false);
        let c = castles.clone();
        let save = selection::library(w, name, c);
        let via_key = save.clone();
        if let Some(f) = w.fields.get_mut(&name) {
            f.on_submit = Some(lince_content::rows::Action::Fn(Rc::new(move |w, _| {
                via_key(w)
            })));
        }
        let disk = icon::icon_button(
            w,
            row,
            Icon::Save,
            "Save selected group as a custom Castle",
            move |w| save(w),
        );
        for node in [name, disk] {
            w.rows.handlers.entry(node).or_default().keep_selection = true;
        }
        let message = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let c = castles.clone();
        w.effect(move |w| {
            let said = if w.get(c.busy) {
                Some(Arc::from("Working…"))
            } else {
                w.get(c.status)
            };
            let Some(said) = said.filter(|s| !s.is_empty()) else {
                return;
            };
            w.untrack(|w| {
                let l = w.label(
                    message,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    text(14.0, INK),
                    &said,
                );
                w.semantics(
                    l,
                    Semantics {
                        role: Role::Label,
                        live: Some(lince_content::rows::Live::Polite),
                        ..Default::default()
                    },
                );
            });
        });
        let list = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gap(crate::parts::GAP),
            Visual::NONE,
        );
        let c = castles.clone();
        w.effect(move |w| {
            let entries = w.get(c.list);
            if entries.is_empty() {
                w.label(
                    list,
                    LayoutStyle::default(),
                    text(14.0, INK),
                    "No custom Castles saved yet.",
                );
                return;
            }
            let dir = w.peek(c.directory).flatten();
            for e in entries {
                let entry = w.node(
                    list,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .pad(ENTRY_PAD)
                        .gap(ENTRY_PAD)
                        .align(Align::Start, Align::Start),
                    crate::look::button_visual(),
                );
                let meta = w.node(
                    entry,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
                    Visual::NONE,
                );
                let t = w.label(meta, LayoutStyle::default(), text(16.0, INK), &e.name);
                w.semantics(
                    t,
                    Semantics {
                        role: Role::Label,
                        name: Some(e.name.clone()),
                        ..Default::default()
                    },
                );
                w.label(
                    meta,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    text(13.0, INK),
                    &format!("A saved composition of {} parts.", e.items),
                );
                let (c1, f1) = (c.clone(), e.file.clone());
                crate::parts::make_button(w, entry, &format!("Add {}", e.name), move |w| {
                    c1.add(w, f1.clone())
                });
                let path = dir
                    .as_ref()
                    .map_or_else(|| e.file.to_string(), |d| format!("{d}/{}", e.file));
                lince_controls::look::tip(
                    w,
                    entry,
                    &format!("Back up this custom Castle file: {path}"),
                    false,
                );
                let (c2, f2) = (c.clone(), e.file.clone());
                let del = button(
                    w,
                    entry,
                    crate::look::tr(crate::look::Tr::Delete),
                    move |w| c2.delete(w, f2.clone()),
                );
                w.semantics(
                    del,
                    Semantics {
                        role: Role::Button,
                        name: Some(Arc::from(format!("Delete {}", e.name))),
                        ..Default::default()
                    },
                );
            }
        });
    })
}

/// The old name editor's height and a store entry's padding and gap.
const NAME_H: f32 = 36.0;
const ENTRY_PAD: f32 = 10.0;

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
