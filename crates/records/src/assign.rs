//! The assignee picker of a Record (RV39–RV43): a full-width button showing who is assigned
//! ("Assignees ▾" while nobody is), and a picker that floats under it — a filter that takes the
//! keyboard and the people it matches.
//!
//! The people are a windowed query re-issued as the filter changes, the older one cancelled
//! (RV41 changed, `05k`, `05u` #31), owned by the picker: it ends when the picker closes. A press on
//! a person, or Enter for the first one, assigns or unassigns them at once (RV42): the row shows
//! the new state before the backend answers, one change per person at a time, a refusal shown in
//! the picker with the row back as it was (`05f` §8). The picker is a popup of the shared controls
//! (`lince-controls`): it closes on Escape, on a press outside it, when its button is pressed
//! again or another popup opens, and gives the keyboard back to its button (RV43).
//!
//! With the keyboard on the button, Ctrl+Z takes back the last confirmed change of the assignees
//! and Ctrl+Shift+Z (or Ctrl+Y) makes it again, each as a new change (RV56): nothing while a change
//! waits, and a refused one keeps its step, its reason shown under the button.

use crate::actions::RecordAction;
use crate::kit;
use crate::queries::{PEOPLE, RecordQuery};
use lince_content::bus::{FieldId, RecordId, SubDemand, Value};
use lince_content::list::ListDef;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, Mods, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::popup::{self, PopupDef};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The picker's box (RV40): 320 px wide, at most 340 tall.
pub const SIZE: [f32; 2] = [320.0, 340.0];
/// The people list's height (RV40: at most 280).
pub const LIST_HEIGHT: f32 = 280.0;
const ROW_H: f32 = 28.0;
/// Confirmed changes kept to undo (RV56).
pub const STEPS: usize = 256;

/// A person as an `assignees` cell names them.
#[derive(Clone, Debug, PartialEq)]
pub struct Assignee {
    /// The person's Record, when the adapter named it (its id in Content's store).
    pub id: Option<RecordId>,
    pub name: String,
}

/// The people of an `assignees` cell: the Record query's JSON list of `{id, head}` (the adapter
/// adds each person's Record id); a person without a title is "Unnamed person" (RV41).
pub fn assigned(v: &Value) -> Vec<Assignee> {
    let Value::Text(t) = v else { return Vec::new() };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(t) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|a| Assignee {
            id: a.get("id").and_then(serde_json::Value::as_u64),
            name: a
                .get("head")
                .and_then(|h| h.as_str())
                .filter(|h| !h.trim().is_empty())
                .unwrap_or("Unnamed person")
                .to_string(),
        })
        .collect()
}

/// What the picker keeps while open, and the changes on their way.
struct Picker {
    record: RecordId,
    field: FieldId,
    button: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
    /// Whether the picker is open, for the host (a property keeps its place while it is).
    shown: Signal<bool>,
    /// Person → the state asked for, until the Record shows it or the change is refused.
    pending: Signal<FxHashMap<RecordId, bool>>,
    /// The last refusal (RV42), shown in the picker, and under the button while it is closed.
    message: Signal<Option<Arc<str>>>,
    /// Confirmed changes, the newest last: (person, the state they were given), to undo (RV56).
    done: RefCell<Vec<(RecordId, bool)>>,
    /// Changes undone, the newest last, to redo.
    undone: RefCell<Vec<(RecordId, bool)>>,
}

/// Where a change comes from: the user's press, or the history (RV56).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Press,
    Undo,
    Redo,
}

impl Picker {
    /// Whether `person` shows as assigned: the change on its way, else the Record.
    fn shows(&self, w: &mut World, person: RecordId) -> bool {
        if let Some(on) = w.get(self.pending).get(&person) {
            return *on;
        }
        assigned(&w.cell(self.record, self.field))
            .iter()
            .any(|a| a.id == Some(person))
    }

    /// Assigns or unassigns `person` at once; one change per person at a time.
    fn toggle(self: &Rc<Self>, w: &mut World, person: RecordId) {
        if w.peek(self.pending)
            .is_some_and(|p| p.contains_key(&person))
        {
            return;
        }
        let on = !w.untrack(|w| self.shows(w, person));
        self.change(w, person, on, Origin::Press);
    }

    /// Sends the change that gives `person` the state `on`, shown at once. Confirmed, it becomes a
    /// step of the history: a press's can be undone (and nothing redone any more), an undo's
    /// redone, a redo's undone again. Refused, the row goes back as the Record has it, the reason
    /// shows, and a step of the history stays where it was (RV56).
    fn change(self: &Rc<Self>, w: &mut World, person: RecordId, on: bool, origin: Origin) {
        let mut p = w.peek(self.pending).unwrap_or_default();
        p.insert(person, on);
        w.set_always(self.pending, p);
        w.set(self.message, None);
        let id = w.action(
            Some(self.record),
            &RecordAction::Assign {
                record: self.record,
                person,
                on,
            }
            .json(),
        );
        let me = self.clone();
        w.on_receipt(id, move |w, result| {
            let step = (person, if origin == Origin::Undo { !on } else { on });
            match (result, origin) {
                (Ok(()), Origin::Press) => {
                    me.undone.borrow_mut().clear();
                    me.keep(step);
                }
                (Ok(()), Origin::Redo) => me.keep(step),
                (Ok(()), Origin::Undo) => me.undone.borrow_mut().push(step),
                (Err(reason), _) => {
                    let mut p = w.peek(me.pending).unwrap_or_default();
                    p.remove(&person);
                    w.set_always(me.pending, p);
                    w.set(me.message, Some(reason));
                    match origin {
                        Origin::Press => {}
                        Origin::Undo => me.keep(step),
                        Origin::Redo => me.undone.borrow_mut().push(step),
                    }
                }
            }
        });
    }

    /// A confirmed step, the oldest dropped past [`STEPS`].
    fn keep(&self, step: (RecordId, bool)) {
        let mut done = self.done.borrow_mut();
        if done.len() == STEPS {
            done.remove(0);
        }
        done.push(step);
    }

    /// Ctrl+Z or its redo on the button (RV56): the newest step taken back, or made again, as a
    /// new change. False when there is none (the chord is then not the assignees'); nothing while
    /// a change waits.
    fn history(self: &Rc<Self>, w: &mut World, redo: bool) -> bool {
        if w.peek(self.pending).is_some_and(|p| !p.is_empty()) {
            return true;
        }
        let step = if redo {
            self.undone.borrow_mut().pop()
        } else {
            self.done.borrow_mut().pop()
        };
        let Some((person, on)) = step else {
            return false;
        };
        if redo {
            self.change(w, person, on, Origin::Redo);
        } else {
            self.change(w, person, !on, Origin::Undo);
        }
        true
    }

    fn close(&self, w: &mut World) {
        if let Some(p) = self.open.take() {
            popup::close(w, p);
        }
    }
}

/// The assignees of `record` under `parent`: the button and its picker; `shown` follows whether
/// the picker is open. Returns the button.
pub fn assignees(w: &mut World, parent: NodeIdx, record: RecordId, shown: Signal<bool>) -> NodeIdx {
    let Some(field) = w.schema.id("assignees") else {
        return parent;
    };
    let st = Rc::new(Picker {
        record,
        field,
        button: Cell::new(parent),
        open: Cell::new(None),
        shown,
        pending: w.signal(FxHashMap::default()),
        message: w.signal(None),
        done: RefCell::default(),
        undone: RefCell::default(),
    });
    let s2 = st.clone();
    w.effect(move |w| {
        let shown = assigned(&w.cell(record, field));
        w.untrack(|w| {
            let mut p = w.peek(s2.pending).unwrap_or_default();
            let before = p.len();
            p.retain(|person, on| shown.iter().any(|a| a.id == Some(*person)) != *on);
            if p.len() != before {
                w.set_always(s2.pending, p);
            }
        });
    });
    let s3 = st.clone();
    let label = move |w: &mut World| -> Arc<str> {
        let names: Vec<String> = assigned(&w.cell(record, field))
            .into_iter()
            .map(|a| a.name)
            .collect();
        let _ = &s3;
        Arc::from(if names.is_empty() {
            "Assignees ▾".to_string()
        } else {
            format!("{} ▾", names.join(", "))
        })
    };
    let s4 = st.clone();
    let b = kit::text_button(
        w,
        parent,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .min_h(32.0)
            .pad(4.0),
        kit::text(14.0, kit::SAND_INK),
        label,
        move |w| {
            if s4.open.get().is_some_and(popup::is_open) {
                s4.close(w);
            } else {
                open(w, &s4);
            }
        },
    );
    w.set_visual(b, kit::button_visual(0));
    st.button.set(b);
    w.semantics(
        b,
        Semantics {
            role: Role::ComboBox,
            name: Some("Assignees".into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
    let s6 = st.clone();
    w.rows.handlers.entry(b).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _n, ks, mods: Mods, _repeat| {
            if !mods.has(Mods::CTRL) || mods.has(Mods::ALT) || mods.has(Mods::SUPER) {
                return false;
            }
            match ks {
                keysym::LOWER_Z | keysym::UPPER_Z => s6.history(w, mods.has(Mods::SHIFT)),
                keysym::LOWER_Y | UPPER_Y => s6.history(w, true),
                _ => false,
            }
        },
    ));
    let (message, shown) = (st.message, st.shown);
    kit::line_when_said(
        w,
        parent,
        12.0,
        kit::DANGER,
        "Assignment message",
        true,
        move |w| {
            if w.get(shown) {
                Arc::from("")
            } else {
                w.get(message).unwrap_or_else(|| Arc::from(""))
            }
        },
    );
    let s5 = st.clone();
    w.on_cleanup(move |w| s5.close(w));
    b
}

/// Capital Y (Caps Lock, or Shift with it).
const UPPER_Y: u32 = 0x59;

fn set_expanded(w: &mut World, button: NodeIdx, open: bool) {
    w.semantics(
        button,
        Semantics {
            role: Role::ComboBox,
            name: Some("Assignees".into()),
            expanded: Some(open),
            ..Default::default()
        },
    );
}

fn open(w: &mut World, st: &Rc<Picker>) {
    let button = st.button.get();
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, item, root| picker(w, item, root, &s));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        s.open.set(None);
        w.set(s.shown, false);
        let b = s.button.get();
        if w.rows.is_live(b) {
            set_expanded(w, b, false);
            w.set_focus(Some(b));
        }
    });
    let p = popup::open(
        w,
        button,
        PopupDef {
            title: "Assignees".into(),
            size: SIZE,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    );
    st.open.set(p);
    w.set(st.shown, p.is_some());
    set_expanded(w, button, p.is_some());
}

/// The picker's rows (RV40–RV42).
fn picker(w: &mut World, item: ItemId, root: NodeIdx, st: &Rc<Picker>) {
    let col = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(8.0)
            .gap(6.0)
            .clip(),
        kit::popup_visual(),
    );
    let filter = kit::input(w, col, "Filter people", 256);
    w.rows.handlers.entry(filter).or_default().tooltip =
        Some("Filter people; Enter selects, Escape closes".into());
    let sub = w.own_sub();
    w.keep_rows_on_reissue(sub);
    let fields: Arc<[FieldId]> = ["head", "slug"]
        .iter()
        .filter_map(|n| w.schema.id(n))
        .collect();
    let demand = SubDemand {
        live: true,
        window: 0..PEOPLE,
        fields,
        keys_only: false,
    };
    w.effect(move |w| {
        let text = w
            .field_value(filter)
            .map(|(t, _)| t.trim().to_string())
            .unwrap_or_default();
        let q = RecordQuery::People { text: text.into() }.to_query();
        let d = demand.clone();
        w.untrack(|w| w.open_query(item, sub, q, d));
    });
    let head = w.schema.id("head");
    let s2 = st.clone();
    let rows: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let s = s2.clone();
            let person = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.sub_keys(sub)
                    .get(i)
                    .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
            });
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(ROW_H))
                    .pad(4.0),
                Visual::NONE,
            );
            let s3 = s.clone();
            let label = move |w: &mut World| -> Arc<str> {
                let Some(p) = w.read(person) else {
                    return Arc::from("");
                };
                let name = head
                    .map(|f| w.cell(p, f).display())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| Arc::from("Unnamed person"));
                Arc::from(format!(
                    "{} {name}",
                    if s3.shows(w, p) { "[x]" } else { "[ ]" }
                ))
            };
            let s4 = s.clone();
            kit::text_button(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(14.0, kit::INK),
                label,
                move |w| {
                    if let Some(p) = w.untrack(|w| w.read(person)) {
                        s4.toggle(w, p);
                    }
                },
            );
            row
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    ll.max[1] = LIST_HEIGHT;
    let list = w.list(
        col,
        ll,
        Visual::NONE,
        ListDef {
            count: 0,
            row_h: ROW_H,
            estimate: None,
        },
        rows,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("People".into()),
            ..Default::default()
        },
    );
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(12.0, kit::MUTED),
        move |w| {
            let n = w.sub_keys(sub).len();
            match w.store.subs.get(&sub) {
                Some(s) if s.rev == 0 => Arc::from("Loading people…"),
                Some(_) if n == 0 => Arc::from("No matching people"),
                _ => Arc::from(""),
            }
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("People status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let message = st.message;
    let m = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(12.0, kit::DANGER),
        move |w| w.get(message).unwrap_or_else(|| Arc::from("")),
    );
    w.semantics(
        m,
        Semantics {
            role: Role::Label,
            name: Some("Assignees message".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.sub_keys(sub).len() as u32;
        w.untrack(|w| w.set_list_count(list, n));
    });
    let s5 = st.clone();
    kit::on_submit(w, filter, move |w| {
        let first = w
            .sub_keys(sub)
            .first()
            .map(|k| w.sub_record(sub, *k).unwrap_or(*k));
        if let Some(p) = first {
            s5.toggle(w, p);
            w.set_field_text(filter, "");
        }
    });
    let s6 = st.clone();
    popup::escape_closes(w, root, Rc::new(move |w: &mut World| s6.close(w)));
    w.set_focus(Some(filter));
}
