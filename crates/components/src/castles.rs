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

pub const MAX_ITEMS: usize = 256;
pub const MAX_NAME: usize = 80;

use crate::look::INK;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CastleEntry {
    pub file: Arc<str>,
    pub name: Arc<str>,
    pub items: u32,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CastleOp {
    Save {
        name: Arc<str>,
        items: Vec<ItemId>,
    },
    Add {
        file: Arc<str>,
    },
    Delete {
        file: Arc<str>,
    },
    Refresh,
}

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

pub struct Castles {
    pub list: Signal<Vec<CastleEntry>>,
    pub status: Signal<Option<Arc<str>>>,
    pub busy: Signal<bool>,
    pub selection: Signal<Vec<ItemId>>,
    draft: Signal<Arc<str>>,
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

    pub fn take_ops(&self) -> Vec<CastleOp> {
        std::mem::take(&mut *self.ops.borrow_mut())
    }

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

    pub fn set_list(&self, w: &mut World, mut entries: Vec<CastleEntry>) {
        entries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.file.cmp(&b.file)));
        w.set(self.list, entries);
    }

    pub fn done(&self, w: &mut World, result: Result<Arc<str>, Arc<str>>) {
        w.set(self.busy, false);
        w.set(
            self.status,
            Some(match result {
                Ok(m) | Err(m) => m,
            }),
        );
    }

    pub fn post_list(poster: &Poster, entries: Vec<CastleEntry>) {
        poster.post(move |w: &mut World| {
            if let Some(c) = w.ext::<Castles>() {
                c.set_list(w, entries);
            }
        });
    }

    pub fn post_done(poster: &Poster, result: Result<Arc<str>, Arc<str>>) {
        poster.post(move |w: &mut World| {
            if let Some(c) = w.ext::<Castles>() {
                c.done(w, result);
            }
        });
    }
}

fn text(size: f32, colour: u32) -> TextStyle {
    let size = if size >= 15.0 { 18.0 } else { 14.0 };
    TextStyle {
        face: 0,
        size,
        line_height: 1.2,
        colour,
    }
}

fn button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    crate::parts::button(w, parent, label, f)
}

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
                        .gap(ENTRY_PAD)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                let meta = w.node(
                    entry,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad(ENTRY_PAD)
                        .gap(4.0),
                    crate::look::button_visual(),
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
                crate::parts::make_button(w, meta, &format!("Add {}", e.name), move |w| {
                    c1.add(w, f1.clone())
                });
                let path = dir
                    .as_ref()
                    .map_or_else(|| e.file.to_string(), |d| format!("{d}/{}", e.file));
                lince_controls::look::tip(
                    w,
                    meta,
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
                lince_controls::look::bind_action_style(
                    w,
                    del,
                    lince_controls::look::ActionStyle::Destructive,
                    |_| false,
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
