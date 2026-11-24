//! The Todo (`05ah`), with the design's changes (`05u` #31, `05f` §8): one continuous list in
//! which only the rows in view exist, and edits shown at once (a completed task leaves the list
//! at once; a refusal brings it back with its reason).

use crate::card::{self, MUTED};
use lince_content::bus::{RecordId, RowKey, SubDemand, SubId, Value};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{Builder, FieldBinding, World};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The focus queue when no Protein is named (`05ah` #8).
pub const FOCUS_QUEUE: &str = "focus queue: plain Records with quantity below zero, prerequisites first, then by creation";

/// The Todo's settings, saved with the workspace (`05ah` #34).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TodoDef {
    pub sub: SubId,
    pub protein: Arc<str>,
    pub show_ids: bool,
}

/// View state kept apart from the rows (`05ah` step 2).
struct State {
    selected: Signal<u32>,
    show_ids: Signal<bool>,
    status: Signal<Arc<str>>,
    /// Remembered completions: (Record, quantity before), at most 100.
    completions: RefCell<Vec<(RecordId, Value)>>,
    open: Memo<Vec<(RowKey, RecordId)>>,
}

fn title_of(w: &mut World, r: RecordId) -> Arc<str> {
    for f in ["head", "slug"] {
        if let Some(id) = w.schema.id(f) {
            let v = w.cell(r, id);
            if !matches!(v, Value::None) && !v.display().is_empty() {
                return v.display();
            }
        }
    }
    format!("#{r}").into()
}

fn complete(w: &mut World, st: &State, index: u32) {
    let Some(q) = w.schema.id("quantity") else {
        w.set(st.status, "The selected Protein must include quantity to complete tasks".into());
        return;
    };
    let open = w.read(st.open);
    let Some(&(_, r)) = open.get(index as usize) else {
        w.set(st.status, "Select a task first".into());
        return;
    };
    let before = w.store.peek(r, q);
    match before {
        Value::Int(0) => {
            w.set(st.status, "This task is already complete".into());
            return;
        }
        Value::Int(_) | Value::Float(_) => {}
        _ => {
            w.set(st.status, "Task quantity is invalid".into());
            return;
        }
    }
    // Shown at once: the row leaves the list now; the receipt confirms or brings it back.
    w.mutate(r, q, Value::Int(0));
    let mut c = st.completions.borrow_mut();
    c.push((r, before));
    if c.len() > 100 {
        c.remove(0);
    }
    w.set(st.status, "Saved".into());
}

/// The builder of a Todo item.
pub fn todo(def: TodoDef) -> Builder {
    Rc::new(move |w: &mut World, _item, root| {
        let sub = def.sub;
        let (q, head) = (w.schema.id("quantity"), w.schema.id("head"));
        if !w.store.subs.contains_key(&sub) {
            let fields: Vec<_> = ["head", "slug", "body", "quantity"].iter().filter_map(|f| w.schema.id(f)).collect();
            let query: Arc<str> = if def.protein.is_empty() { FOCUS_QUEUE.into() } else { def.protein.clone() };
            w.subscribe(sub, query, SubDemand { live: true, window: 0..u32::MAX, fields: fields.into(), keys_only: false });
        }
        // Open tasks: the result without the rows completed here (the overlay shows quantity 0 at
        // once, so the row takes no space before the query confirms it).
        let open = w.memo(move |w| {
            let keys = w.sub_keys(sub);
            let recs = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
            keys.into_iter()
                .map(|k| (k, recs.get(&k).copied().unwrap_or(k)))
                .filter(|&(_, r)| q.is_none_or(|q| w.cell(r, q) != Value::Int(0)))
                .collect::<Vec<_>>()
        });
        let st = Rc::new(State { selected: w.signal(0u32), show_ids: w.signal(def.show_ids), status: w.signal(Arc::<str>::from("Connecting to the focus queue…")), completions: RefCell::new(Vec::new()), open });
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(6.0), Visual { fill: rgba(246, 247, 250, 255), radius: 8.0, ..Visual::NONE });
        let title = w.label(col, LayoutStyle::default(), card::text(15.0, card::INK), "Todo focus");
        w.semantics(title, Semantics { role: Role::Label, ..Default::default() });
        // The Protein field and its buttons.
        let prow = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0), Visual::NONE);
        let pf = w.field(prow, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), Visual { fill: rgba(255, 255, 255, 255), border: 1.0, border_colour: rgba(170, 176, 190, 255), radius: 4.0, shadow: None }, card::text(13.0, card::INK), FieldBinding::Local, false);
        w.semantics(pf, Semantics { role: Role::TextInput, name: Some("Saved Protein name, slug or uid (blank uses the focus queue)".into()), ..Default::default() });
        if let Some(fs) = w.fields.get_mut(&pf) {
            fs.field.max_chars = 1024;
        }
        for label in ["Use Protein", "Refresh"] {
            let s2 = st.clone();
            let b = w.label(prow, LayoutStyle::default().pad(4.0), card::text(13.0, card::ACCENT), label);
            w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| {
                w.set(s2.status, "Loading tasks…".into());
                w.set(s2.selected, 0);
                w.store.out.push(lince_content::bus::Request::Resync { sub });
            })));
            w.semantics(b, Semantics { role: Role::Button, name: Some(label.into()), ..Default::default() });
        }
        // Ids toggle and undo.
        let trow = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(12.0), Visual::NONE);
        let s3 = st.clone();
        let ids = w.bound_label(trow, LayoutStyle::default().pad(3.0), card::text(12.0, card::ACCENT), move |w| if w.get(s3.show_ids) { "Show ids: on".into() } else { "Show ids: off".into() });
        let s4 = st.clone();
        w.on_click(ids, Action::Fn(Rc::new(move |w: &mut World, _| {
            let v = w.peek(s4.show_ids).unwrap_or(false);
            w.set(s4.show_ids, !v);
        })));
        w.semantics(ids, Semantics { role: Role::Button, name: Some("Show ids".into()), ..Default::default() });
        let s5 = st.clone();
        let undo = w.label(trow, LayoutStyle::default().pad(3.0), card::text(12.0, card::ACCENT), "Undo completion");
        w.on_click(undo, Action::Fn(Rc::new(move |w: &mut World, _| {
            let last = s5.completions.borrow_mut().pop();
            match (last, q) {
                (Some((r, before)), Some(q)) => {
                    w.mutate(r, q, before);
                    w.set(s5.status, "Saved".into());
                }
                _ => w.set(s5.status, "There is no completion to undo".into()),
            }
        })));
        w.semantics(undo, Semantics { role: Role::Button, name: Some("Undo completion".into()), ..Default::default() });
        // Status: before the first result, while loading, live.
        let s6 = st.clone();
        let status = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), card::text(12.0, MUTED), move |w| {
            let n = w.read(s6.open).len();
            let loaded = w.store.subs.get(&sub).is_some_and(|s| s.rev > 0);
            let msg = w.get(s6.status);
            if !loaded {
                "Waiting for tasks…".into()
            } else if n == 0 {
                "Nothing needs doing.".into()
            } else if &*msg == "Connecting to the focus queue…" || &*msg == "Loading tasks…" {
                "Live · j/k or arrows select; Enter or Space completes".into()
            } else {
                msg
            }
        });
        w.semantics(status, Semantics { role: Role::Label, name: Some("status".into()), ..Default::default() });
        // One continuous list: only the rows in view exist (`05u` #31).
        let s7 = st.clone();
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let s = s7.clone();
            let row = w.owner_node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(28.0)).gap(8.0).pad(4.0), Visual::NONE);
            let s8 = s.clone();
            // The selected row has the surface background.
            w.effect(move |w| {
                let sel = w.get(s8.selected) == w.get(index);
                w.set_visual(row, if sel { Visual { fill: rgba(220, 228, 245, 255), radius: 4.0, ..Visual::NONE } } else { Visual::NONE });
            });
            let done = w.label(row, LayoutStyle::default().pad(2.0), card::text(12.0, card::ACCENT), "Done");
            let s9 = s.clone();
            w.on_click(done, Action::Fn(Rc::new(move |w: &mut World, _| {
                let i = w.peek(index).unwrap_or(0);
                complete(w, &s9, i);
            })));
            w.semantics(done, Semantics { role: Role::Button, name: Some("Done".into()), ..Default::default() });
            let s10 = s.clone();
            let t = w.bound_label(row, LayoutStyle::default().w(Sizing::Fill(1.0)), card::text(13.0, card::INK), move |w| {
                let i = w.get(index) as usize;
                match w.read(s10.open).get(i) {
                    Some(&(_, r)) => title_of(w, r),
                    None => "".into(),
                }
            });
            let s11 = s.clone();
            w.on_click(t, Action::Fn(Rc::new(move |w: &mut World, _| {
                let i = w.peek(index).unwrap_or(0);
                w.set(s11.selected, i);
            })));
            w.semantics(t, Semantics { role: Role::Button, ..Default::default() });
            let s12 = s.clone();
            w.bound_label(row, LayoutStyle::default().w(Sizing::Fixed(110.0)), card::text(11.0, MUTED), move |w| {
                let i = w.get(index) as usize;
                let Some(&(_, r)) = w.read(s12.open).get(i) else { return "".into() };
                if w.get(s12.show_ids) {
                    format!("#{r}").into()
                } else {
                    format!("quantity {}", q.map(|q| w.cell(r, q).display()).unwrap_or_default()).into()
                }
            });
            w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
            row
        });
        let list = w.list(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: rgba(255, 255, 255, 255), radius: 4.0, ..Visual::NONE }, ListDef { count: 0, row_h: 28.0, estimate: None }, build);
        w.semantics(list, Semantics { role: Role::List, name: Some("tasks".into()), ..Default::default() });
        // The list's length follows the open tasks; the selection keeps its place (`05ah` #24).
        let s13 = st.clone();
        w.effect(move |w| {
            let n = w.read(s13.open).len() as u32;
            w.set_list_count(list, n);
            let sel = w.untrack(|w| w.peek(s13.selected).unwrap_or(0));
            if n > 0 && sel >= n {
                w.set(s13.selected, n - 1);
            }
        });
        // Keys on the focused list: j/Down, k/Up select; Space/Enter complete, not their repeat.
        let s14 = st.clone();
        let h = w.rows.handlers.entry(list).or_default();
        h.focusable = true;
        h.key = Some(Rc::new(move |w: &mut World, _n, ks, repeat| {
            let n = w.untrack(|w| w.read(s14.open).len() as u32);
            let sel = w.peek(s14.selected).unwrap_or(0);
            match ks {
                0x6a | keysym::DOWN => w.set(s14.selected, (sel + 1).min(n.saturating_sub(1))),
                0x6b | keysym::UP => w.set(s14.selected, sel.saturating_sub(1)),
                keysym::SPACE | keysym::RETURN if !repeat => complete(w, &s14, sel),
                keysym::SPACE | keysym::RETURN => {}
                _ => return false,
            }
            let s = w.peek(s14.selected).unwrap_or(0);
            w.list_scroll_to(list, s);
            true
        }));
        // New task.
        let nrow = w.node(col, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0), Visual::NONE);
        let nf = w.field(nrow, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0), Visual { fill: rgba(255, 255, 255, 255), border: 1.0, border_colour: rgba(170, 176, 190, 255), radius: 4.0, shadow: None }, card::text(13.0, card::INK), FieldBinding::Local, false);
        w.semantics(nf, Semantics { role: Role::TextInput, name: Some("New task".into()), ..Default::default() });
        let s15 = st.clone();
        let add: lince_content::rows::ActionClosure = Rc::new(move |w: &mut World, _| {
            let text = w.fields.get(&nf).map(|f| f.field.text().trim().to_string()).unwrap_or_default();
            let n = text.chars().count();
            if n == 0 || n > 4096 {
                w.set(s15.status, "Enter a task of 1–4096 characters".into());
                return;
            }
            let mut values = Vec::new();
            if let Some(h) = head {
                values.push((h, Value::Text(text.into())));
            }
            if let Some(q) = q {
                values.push((q, Value::Int(-1)));
            }
            w.create_record(values);
            w.set(s15.status, "Saved".into());
        });
        if let Some(fs) = w.fields.get_mut(&nf) {
            fs.on_submit = Some(Action::Fn(add.clone()));
        }
        let b = w.label(nrow, LayoutStyle::default().pad(4.0), card::text(13.0, card::ACCENT), "Add task");
        w.on_click(b, Action::Fn(add));
        w.semantics(b, Semantics { role: Role::Button, name: Some("Add task".into()), ..Default::default() });
    })
}
