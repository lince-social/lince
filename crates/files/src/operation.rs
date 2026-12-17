//! The Operation Sand: the Operation field as an element on the canvas —
//! `@slug` sets a Record's quantity to zero, `/command` runs a command — with up to six
//! suggestions from a catalogue of every Record's slug and title.
//!
//! The same field opens over the screen with Ctrl+K (the workspace components' palette); this is the
//! one the store places on the canvas. It is as tall as what it shows: 40 px at rest, growing
//! under its field while it has the keyboard and something to say (the Stage follows its natural
//! height). The catalogue is one subscription of two fields, paused with the element; each key
//! filters it locally, with no query per key. The commands after `/` are the Program's
//! ([`Commands`]): listed and run by their paths.

use lince_content::bus::{RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Live, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look::{self, BODY, INK};

/// The old text editor's text size.
const EDITOR: f32 = 22.0;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The field's size (OS1).
pub const SIZE: [f32; 2] = [520.0, 40.0];
/// The field's accessible name (OS2).
pub const FIELD_NAME: &str = "Operation: enter @slug or /command";
/// The catalogue's query: every Record's slug and head (the Program's adapter answers it; the
/// palette asks with the same text).
pub const CATALOGUE: &str = "catalogue: every Record's slug and head";
/// `@` suggestions shown (OS5).
pub const MAX_RECORDS: usize = 6;
/// The suggestions' greatest height (OS8).
pub const PANEL_MAX_H: f32 = 280.0;
pub const LOADING: &str = "Loading Records…";
pub const NO_MATCHES: &str = "No matches. Enter an exact @slug or /command.";
pub const EXACT: &str = "Enter an exact @slug or /command. Tab completes a suggestion.";
pub const SETTING: &str = "Setting quantity to zero…";
/// The field's help (OS3).
pub const HELP: &str = "Operation reference\n@slug: set a Record’s quantity to zero.\n/: find commands.\nUp / Down: choose a suggestion.\nTab or click: complete the input.\nEnter: send the operation.\nEscape: leave Operation.\n/help: open keyboard shortcuts and the interaction reference.";

/// A command the Operation offers after `/`: its path and what its row reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// "/launch/terminal".
    pub path: Arc<str>,
    /// "/launch/terminal — Open a terminal · Mod+Return".
    pub row: Arc<str>,
}

/// Lists the commands now; a tracked read, so the suggestions follow a change of bindings.
pub type ListCommands = dyn Fn(&mut World) -> Vec<Command>;
/// Runs the command at a path as its shortcut would, or says why it cannot run now.
pub type RunCommand = dyn Fn(&mut World, &str) -> Result<(), Arc<str>>;

/// The Program's commands (OS6, OS12).
#[derive(Clone)]
pub struct Commands {
    pub list: Rc<ListCommands>,
    pub run: Rc<RunCommand>,
}

/// An Operation Sand's settings: only its subscription (nothing typed is kept, OS15).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperationDef {
    pub sub: SubId,
}

/// Every Record with a slug, by slug: (slug without a leading "@", title, Record).
pub type Catalogue = Vec<(Arc<str>, Arc<str>, RecordId)>;

/// One suggestion: what Tab puts in the field, and what its row reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub text: Arc<str>,
    pub row: Arc<str>,
}

struct Kept {
    sub: SubId,
    /// The status line's message, until the text changes (OS13).
    status: Signal<Arc<str>>,
    /// The highlighted suggestion.
    highlight: Signal<usize>,
    field: Cell<NodeIdx>,
}

/// The Operation Sands' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("operation::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

impl Store {
    pub fn settings(&self, w: &World, item: ItemId) -> Option<OperationDef> {
        self.kept.get(w, item).map(|k| OperationDef { sub: k.sub })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

/// The catalogue from the subscription's rows: Records without a slug are left out, a leading "@"
/// of a stored slug is ignored, a Record without a head is titled by its slug; by slug.
pub fn catalogue(w: &mut World, sub: SubId) -> Catalogue {
    let (Some(slug), head) = (w.schema.id("slug"), w.schema.id("head")) else {
        return Vec::new();
    };
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    let mut out: Catalogue = Vec::with_capacity(keys.len());
    for k in keys {
        let r = recs.get(&k).copied().unwrap_or(k);
        let s = match w.cell(r, slug) {
            Value::None => continue,
            v => v.display(),
        };
        let s: Arc<str> = Arc::from(s.strip_prefix('@').unwrap_or(&s));
        if s.is_empty() {
            continue;
        }
        let title = head
            .map(|h| w.cell(r, h))
            .filter(|v| !matches!(v, Value::None))
            .map(|v| v.display())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| s.clone());
        out.push((s, title, r));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
    out
}

/// The suggestions for `text` (OS5–OS6): up to six Records whose slug starts with the prefix
/// after `@` (case-sensitive, in slug order), or the commands whose path starts with the text
/// after `/`; nothing for other text.
pub fn suggest(text: &str, cat: &Catalogue, commands: &[Command]) -> Vec<Suggestion> {
    let t = text.trim();
    if let Some(prefix) = t.strip_prefix('@') {
        let start = cat.partition_point(|e| &*e.0 < prefix);
        return cat[start..]
            .iter()
            .take_while(|e| e.0.starts_with(prefix))
            .take(MAX_RECORDS)
            .map(|(s, title, _)| Suggestion {
                text: format!("@{s}").into(),
                row: format!("@{s} — {title}").into(),
            })
            .collect();
    }
    if t.starts_with('/') {
        return commands
            .iter()
            .filter(|c| c.path.starts_with(t))
            .map(|c| Suggestion {
                text: c.path.clone(),
                row: c.row.clone(),
            })
            .collect();
    }
    Vec::new()
}

fn loaded(w: &World, sub: SubId) -> bool {
    w.store.subs.get(&sub).is_some_and(|s| s.rev > 0)
}

/// Enter acts on the text as typed (OS10–OS12).
fn enter(
    w: &mut World,
    item: ItemId,
    k: &Rc<Kept>,
    commands: Option<Commands>,
    cat: lince_content::reactive::Memo<Rc<Catalogue>>,
) {
    let field = k.field.get();
    if field == NIL {
        return;
    }
    let t = look::field_text(w, field);
    if t.starts_with('/') {
        return match commands.map(|c| (c.run)(w, &t)) {
            Some(Ok(())) => leave(w, k),
            Some(Err(reason)) => w.set(k.status, reason),
            None => w.set(k.status, Arc::from(EXACT)),
        };
    }
    let found = t.strip_prefix('@').and_then(|slug| {
        let c = w.untrack(|w| w.read(cat));
        c.iter().find(|e| &*e.0 == slug).map(|e| (e.0.clone(), e.2))
    });
    let (Some((slug, record)), Some(q), true) = (found, w.schema.id("quantity"), loaded(w, k.sub))
    else {
        return w.set(k.status, Arc::from(EXACT));
    };
    let id = w.mutate(record, q, Value::Int(0));
    w.set(k.status, Arc::from(SETTING));
    let k = k.clone();
    w.on_receipt(id, move |w, r| {
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        if r.is_ok() {
            w.report_operation(item, "submit an operation");
        }
        let msg: Arc<str> = match r {
            Ok(()) => format!("@{slug}: quantity set to zero.").into(),
            Err(e) => format!("Change not confirmed: {e}").into(),
        };
        w.set(k.status, msg);
    });
}

/// Escape, or a command that ran (OS14–OS15): the field is emptied and gives the keyboard up.
fn leave(w: &mut World, k: &Kept) {
    let field = k.field.get();
    if field != NIL {
        w.set_field_text(field, "");
    }
    w.set(k.status, Arc::from(""));
    w.set(k.highlight, 0);
    w.set_focus(None);
}

/// The builder of an Operation Sand.
pub fn operation(
    store: Rc<Store>,
    commands: Rc<RefCell<Option<Commands>>>,
    def: OperationDef,
) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = store.kept.get_or_make(w, item, |w| Kept {
            sub: def.sub,
            status: w.signal(Arc::from("")),
            highlight: w.signal(0),
            field: Cell::new(NIL),
        });
        let sub = k.sub;
        w.set_layout(
            root,
            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        );
        let fields: Vec<_> = ["slug", "head"]
            .iter()
            .filter_map(|f| w.schema.id(f))
            .collect();
        w.open_query(
            item,
            sub,
            Arc::from(CATALOGUE),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.into(),
                keys_only: false,
            },
        );
        let cat = w.memo(move |w| Rc::new(catalogue(w, sub)));
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
            look::sand_visual(),
        );
        look::block_input(w, frame);
        let field = w.field(
            frame,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(SIZE[1]))
                .pad(6.0),
            look::field_visual(),
            look::text(EDITOR, INK),
            lince_content::world::FieldBinding::Local,
            false,
        );
        w.semantics(
            field,
            Semantics {
                role: Role::TextInput,
                name: Some(FIELD_NAME.into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&field) {
            fs.field.max_chars = 256;
        }
        look::tip(w, field, HELP, false);
        k.field.set(field);
        let cmds = commands.clone();
        let sugg = w.memo(move |w| {
            let text: Arc<str> = w.field_value(field).map(|(t, _)| t).unwrap_or_default();
            let list = match cmds.borrow().clone() {
                Some(c) if text.trim_start().starts_with('/') => (c.list)(w),
                _ => Vec::new(),
            };
            let cat = w.read(cat);
            Rc::new(suggest(&text, &cat, &list))
        });
        let k1 = k.clone();
        w.effect(move |w| {
            let _ = w.field_value(field);
            w.untrack(|w| {
                w.set(k1.highlight, 0);
                w.set(k1.status, Arc::from(""));
            });
        });
        let feedback = w.node(
            frame,
            NodeKind::Scroll,
            LayoutStyle {
                max: [f32::INFINITY, PANEL_MAX_H],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fit)
                    .gap(4.0)
                    .scroll_y()
            },
            Visual::NONE,
        );
        let shown = Cell::new(false);
        let k2 = k.clone();
        w.effect(move |w| {
            if w.focus_tracked() != Some(field) {
                if shown.replace(false) {
                    w.untrack(|w| {
                        w.set_visual(feedback, Visual::NONE);
                        w.set_layout(
                            feedback,
                            LayoutStyle {
                                max: [f32::INFINITY, PANEL_MAX_H],
                                ..LayoutStyle::column()
                                    .w(Sizing::Fill(1.0))
                                    .h(Sizing::Fit)
                                    .gap(4.0)
                                    .scroll_y()
                            },
                        );
                    });
                }
                return;
            }
            let (v, h, said) = (w.read(sugg), w.get(k2.highlight), w.get(k2.status));
            let text: Arc<str> = w.field_value(field).map(|(t, _)| t).unwrap_or_default();
            let t = text.trim();
            let closed = w.store.subs.get(&sub).and_then(|s| s.closed.clone());
            let message: Arc<str> = if !said.is_empty() {
                said
            } else if t.starts_with('@') && !loaded(w, sub) {
                closed.unwrap_or_else(|| Arc::from(LOADING))
            } else if t.starts_with('@') && v.iter().any(|s| &*s.text == t) {
                format!("Enter sets the quantity of {t} to zero.").into()
            } else if v.is_empty() && !t.is_empty() {
                Arc::from(NO_MATCHES)
            } else {
                Arc::from("")
            };
            let k = k2.clone();
            w.untrack(|w| {
                let any = !v.is_empty() || !message.is_empty();
                if shown.replace(any) != any {
                    w.set_visual(
                        feedback,
                        if any {
                            Visual {
                                fill: look::PANEL,
                                border: look::LINE,
                                border_colour: look::ACCENT,
                                ..Visual::NONE
                            }
                        } else {
                            Visual::NONE
                        },
                    );
                    w.set_layout(
                        feedback,
                        LayoutStyle {
                            max: [f32::INFINITY, PANEL_MAX_H],
                            ..LayoutStyle::column()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fit)
                                .gap(4.0)
                                .pad(if any { 8.0 } else { 0.0 })
                                .scroll_y()
                        },
                    );
                }
                for (i, s) in v.iter().enumerate() {
                    let on = i == h;
                    let row = w.node(
                        feedback,
                        NodeKind::Box,
                        LayoutStyle::row().w(Sizing::Fill(1.0)).pad(6.0),
                        look::button_visual(),
                    );
                    w.label(
                        row,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        look::text(BODY, INK),
                        &format!("{}{}", if on { "› " } else { "" }, s.row),
                    );
                    let (k, t) = (k.clone(), s.text.clone());
                    w.on_click(
                        row,
                        lince_content::rows::Action::Fn(Rc::new(
                            move |w: &mut World, _n: NodeIdx| {
                                let f = k.field.get();
                                if f != NIL {
                                    w.set_field_text(f, &t);
                                    w.set_focus(Some(f));
                                }
                            },
                        )),
                    );
                    w.semantics(
                        row,
                        Semantics {
                            role: Role::ListItem,
                            name: Some(s.row.clone()),
                            set: Some((i as u32 + 1, v.len() as u32)),
                            selected: Some(on),
                            ..Default::default()
                        },
                    );
                }
                if !message.is_empty() {
                    let l = w.label(
                        feedback,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        look::text(BODY, INK),
                        &message,
                    );
                    w.semantics(
                        l,
                        Semantics {
                            role: Role::Label,
                            name: Some("Operation status".into()),
                            live: Some(Live::Polite),
                            ..Default::default()
                        },
                    );
                }
            });
        });
        let (k3, cmds) = (k.clone(), commands.clone());
        look::on_key(w, field, move |w, n, ks, repeat| {
            let composing = w.fields.get(&n).is_some_and(|fs| fs.field.is_composing());
            if composing || repeat {
                return matches!(
                    ks,
                    keysym::RETURN | keysym::TAB | keysym::UP | keysym::DOWN | keysym::ESCAPE
                ) && repeat;
            }
            let v = w.untrack(|w| w.read(sugg));
            let h = w.peek(k3.highlight).unwrap_or(0);
            match ks {
                keysym::DOWN | keysym::UP if !v.is_empty() => {
                    let n = v.len();
                    w.set(
                        k3.highlight,
                        if ks == keysym::DOWN {
                            (h + 1) % n
                        } else {
                            (h + n - 1) % n
                        },
                    );
                }
                keysym::DOWN | keysym::UP => {}
                keysym::TAB => {
                    if let Some(s) = v.get(h) {
                        w.set_field_text(n, &s.text);
                    }
                }
                keysym::RETURN => enter(w, item, &k3, cmds.borrow().clone(), cat),
                keysym::ESCAPE => leave(w, &k3),
                _ => return false,
            }
            true
        });
        let k4 = k.clone();
        w.on_cleanup(move |_w| k4.field.set(NIL));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_follow_the_prefix() {
        let cat: Catalogue = vec![
            ("apple".into(), "Apple pie".into(), 1),
            ("apricot".into(), "Apricot jam".into(), 2),
            ("banana".into(), "banana".into(), 3),
        ];
        let commands = [
            Command {
                path: "/help".into(),
                row: "/help — Open keyboard shortcuts and the interaction reference".into(),
            },
            Command {
                path: "/launch/terminal".into(),
                row: "/launch/terminal — Open a terminal · Mod+Return".into(),
            },
        ];
        assert_eq!(
            suggest("@ap", &cat, &commands)
                .iter()
                .map(|s| &*s.text)
                .collect::<Vec<_>>(),
            ["@apple", "@apricot"]
        );
        assert_eq!(&*suggest(" @b", &cat, &commands)[0].row, "@banana — banana");
        assert!(suggest("@Ap", &cat, &commands).is_empty(), "case-sensitive");
        assert_eq!(
            suggest("/l", &cat, &commands)
                .iter()
                .map(|s| &*s.text)
                .collect::<Vec<_>>(),
            ["/launch/terminal"]
        );
        assert_eq!(suggest("/", &cat, &commands).len(), 2);
        assert!(
            suggest("apple", &cat, &commands).is_empty(),
            "neither @ nor /"
        );
        let many: Catalogue = (0..20)
            .map(|i| (Arc::from(format!("s{i:02}")), Arc::from("t"), i))
            .collect();
        assert_eq!(suggest("@s", &many, &[]).len(), MAX_RECORDS);
    }
}
