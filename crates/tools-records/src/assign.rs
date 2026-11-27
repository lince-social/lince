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

use crate::actions::RecordAction;
use crate::kit;
use crate::queries::{RecordQuery, PEOPLE};
use lince_content::bus::{FieldId, RecordId, SubDemand, Value};
use lince_content::list::ListDef;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{layer, ItemId, PopupSide};
use lince_content::world::{Builder, World};
use lince_controls::popup::{self, PopupDef};
use rustc_hash::FxHashMap;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The picker's box (RV40): 320 px wide, at most 340 tall.
pub const SIZE: [f32; 2] = [320.0, 340.0];
/// The people list's height (RV40: at most 280).
pub const LIST_HEIGHT: f32 = 280.0;
const ROW_H: f32 = 28.0;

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
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(t) else { return Vec::new() };
    items
        .iter()
        .map(|a| Assignee {
            id: a.get("id").and_then(serde_json::Value::as_u64),
            name: a.get("head").and_then(|h| h.as_str()).filter(|h| !h.trim().is_empty()).unwrap_or("Unnamed person").to_string(),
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
    /// The last refusal (RV42), shown in the picker.
    message: Signal<Option<Arc<str>>>,
}

impl Picker {
    /// Whether `person` shows as assigned: the change on its way, else the Record.
    fn shows(&self, w: &mut World, person: RecordId) -> bool {
        if let Some(on) = w.get(self.pending).get(&person) {
            return *on;
        }
        assigned(&w.cell(self.record, self.field)).iter().any(|a| a.id == Some(person))
    }

    /// Assigns or unassigns `person` at once; one change per person at a time.
    fn toggle(self: &Rc<Self>, w: &mut World, person: RecordId) {
        if w.peek(self.pending).is_some_and(|p| p.contains_key(&person)) {
            return;
        }
        let on = !w.untrack(|w| self.shows(w, person));
        let mut p = w.peek(self.pending).unwrap_or_default();
        p.insert(person, on);
        w.set_always(self.pending, p);
        w.set(self.message, None);
        let id = w.action(Some(self.record), &RecordAction::Assign { record: self.record, person, on }.json());
        let me = self.clone();
        w.on_receipt(id, move |w, result| {
            if let Err(reason) = result {
                // The row goes back as the Record has it; the reason shows in the picker.
                let mut p = w.peek(me.pending).unwrap_or_default();
                p.remove(&person);
                w.set_always(me.pending, p);
                w.set(me.message, Some(reason));
            }
        });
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
    let st = Rc::new(Picker { record, field, button: Cell::new(parent), open: Cell::new(None), shown, pending: w.signal(FxHashMap::default()), message: w.signal(None) });
    // Changes the Record now shows are no longer pending.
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
        let names: Vec<String> = assigned(&w.cell(record, field)).into_iter().map(|a| a.name).collect();
        let _ = &s3;
        Arc::from(if names.is_empty() { "Assignees ▾".to_string() } else { format!("{} ▾", names.join(", ")) })
    };
    let s4 = st.clone();
    let b = kit::text_button(w, parent, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), kit::text(14.0, kit::INK), label, move |w| {
        if s4.open.get().is_some_and(popup::is_open) {
            s4.close(w);
        } else {
            open(w, &s4);
        }
    });
    w.set_visual(b, kit::field_visual());
    st.button.set(b);
    w.semantics(b, Semantics { role: Role::ComboBox, name: Some("Assignees".into()), expanded: Some(false), ..Default::default() });
    let s5 = st.clone();
    w.on_cleanup(move |w| s5.close(w));
    b
}

fn set_expanded(w: &mut World, button: NodeIdx, open: bool) {
    w.semantics(button, Semantics { role: Role::ComboBox, name: Some("Assignees".into()), expanded: Some(open), ..Default::default() });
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
            // The keyboard goes back to the button (RV43).
            w.set_focus(Some(b));
        }
    });
    let p = popup::open(w, button, PopupDef { title: "Assignees".into(), size: SIZE, side: PopupSide::Below, layer: layer::MENU }, build, Some(on_close));
    st.open.set(p);
    w.set(st.shown, p.is_some());
    set_expanded(w, button, p.is_some());
}

/// The picker's rows (RV40–RV42).
fn picker(w: &mut World, item: ItemId, root: NodeIdx, st: &Rc<Picker>) {
    let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0).gap(6.0).clip(), Visual { fill: kit::SURFACE, border: 1.0, border_colour: kit::BORDER, radius: 6.0, shadow: None });
    let filter = kit::input(w, col, "Filter people", 256);
    w.rows.handlers.entry(filter).or_default().tooltip = Some("Filter people; Enter selects, Escape closes".into());
    // The people, a windowed query owned by the picker, re-issued as the filter changes.
    let sub = w.own_sub();
    let fields: Arc<[FieldId]> = ["head", "slug"].iter().filter_map(|n| w.schema.id(n)).collect();
    let demand = SubDemand { live: true, window: 0..PEOPLE, fields, keys_only: false };
    w.effect(move |w| {
        let text = w.field_value(filter).map(|(t, _)| t.trim().to_string()).unwrap_or_default();
        let q = RecordQuery::People { text: text.into() }.to_query();
        let d = demand.clone();
        w.untrack(|w| w.open_query(item, sub, q, d));
    });
    let head = w.schema.id("head");
    let s2 = st.clone();
    let rows: lince_content::list::RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let s = s2.clone();
        let person = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.sub_keys(sub).get(i).map(|k| w.sub_record(sub, *k).unwrap_or(*k))
        });
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(ROW_H)).pad(4.0), Visual::NONE);
        let s3 = s.clone();
        let label = move |w: &mut World| -> Arc<str> {
            let Some(p) = w.read(person) else { return Arc::from("") };
            let name = head.map(|f| w.cell(p, f).display()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| Arc::from("Unnamed person"));
            Arc::from(format!("{} {name}", if s3.shows(w, p) { "[x]" } else { "[ ]" }))
        };
        let s4 = s.clone();
        kit::text_button(w, row, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(14.0, kit::INK), label, move |w| {
            if let Some(p) = w.untrack(|w| w.read(person)) {
                s4.toggle(w, p);
            }
        });
        row
    });
    // The list takes what is left, at most 280 px (RV40); the status and a refusal under it.
    let mut ll = LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0));
    ll.max[1] = LIST_HEIGHT;
    let list = w.list(col, ll, Visual::NONE, ListDef { count: 0, row_h: ROW_H, estimate: None }, rows);
    w.semantics(list, Semantics { role: Role::List, name: Some("People".into()), ..Default::default() });
    let status = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(12.0, kit::MUTED), move |w| {
        let n = w.sub_keys(sub).len();
        match w.store.subs.get(&sub) {
            Some(s) if s.rev == 0 => Arc::from("Loading people…"),
            Some(_) if n == 0 => Arc::from("No matching people"),
            _ => Arc::from(""),
        }
    });
    w.semantics(status, Semantics { role: Role::Label, name: Some("People status".into()), live: Some(lince_content::rows::Live::Polite), ..Default::default() });
    let message = st.message;
    let m = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(12.0, kit::DANGER), move |w| w.get(message).unwrap_or_else(|| Arc::from("")));
    w.semantics(m, Semantics { role: Role::Label, name: Some("Assignees message".into()), live: Some(lince_content::rows::Live::Polite), ..Default::default() });
    w.effect(move |w| {
        let n = w.sub_keys(sub).len() as u32;
        w.untrack(|w| w.set_list_count(list, n));
    });
    // Enter takes the first person; the filter empties and keeps the keyboard (RV42).
    let s5 = st.clone();
    kit::on_submit(w, filter, move |w| {
        let first = w.sub_keys(sub).first().map(|k| w.sub_record(sub, *k).unwrap_or(*k));
        if let Some(p) = first {
            s5.toggle(w, p);
            w.set_field_text(filter, "");
        }
    });
    let s6 = st.clone();
    popup::escape_closes(w, root, Rc::new(move |w: &mut World| s6.close(w)));
    w.set_focus(Some(filter));
}
