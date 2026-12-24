//! The assertion view, the product's "Assertion Castle" (A1–A45): the Records of a Protein,
//! ordered by the quantity of one chosen assertion, rearranged by the user and renumbered 1, 2, 3….
//!
//! One continuous list where only the rows in view exist (A27 changed); a row is dragged to
//! another place with the pointer (A30–A33, `drag.rs`, on Content's held press) and, with the
//! keyboard on its title, moves with Alt+Up and Alt+Down (A34 changed, DECISIONS B-17).
//! Renumbering writes every number at
//! once, each shown before the backend answers; a refused Record shows its old value again with
//! the reason in its row (A38, A39 changed). The chosen assertion, the manual order and the
//! numbers being saved are view state kept apart from the rows ([`State`]).

use super::{Assertion, cmp_decimal, parse_list};
use crate::kit;
use crate::outbox::{Action, Outbox, Outcome};
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{EventName, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::ItemId;
use lince_content::vocab::Mods;
use lince_content::world::World;
use rustc_hash::FxHashSet;
use std::rc::Rc;
use std::sync::Arc;

/// Emitted by a row's title (A25): the shell opens that Record's full view. Payload: `RecordId`.
pub const OPEN_RECORD: &str = "open-record";
/// Emitted by "Protein" (A7): the shell opens the Protein editor for this view's query.
/// Payload: the view's `ItemId`.
pub const EDIT_QUERY: &str = "edit-query";
/// A new view's query (A6): every Record, at most 100.
pub const DEFAULT_QUERY: &str = "Assertion list";

pub const IDENTITY: &str = "Identity assertions cannot be numbered";
pub const UNITS: &str = "Choose an assertion without units for numbering";
pub const MULTIPLE: &str =
    "A Record has multiple quantities for this assertion; resolve them before numbering";
pub const INVALID: &str = "Invalid assertion quantity";
pub const TWICE: &str = "Protein returned the same Record more than once";
pub const NO_CHOICES: &str = "No assertions without a target or unit in these Records. Add one in a Record Castle, then select it here.";
pub const EMPTY: &str = "No Records. Use Protein to choose the records for this list.";
pub const HINT: &str =
    "Drag Records to arrange them · Renumber saves 1, 2, 3… in the displayed order";
pub const MOVED: &str = "Order changed · Renumber to save";

/// The settings of an assertion view, saved with the workspace (A41).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewDef {
    pub sub: SubId,
    /// Its Protein, as the Program's adapter takes it.
    pub query: Arc<str>,
    /// The chosen assertion: (concept id, name as it was when chosen).
    pub chosen: Option<(Arc<str>, Arc<str>)>,
}

/// The view state kept apart from the rows (it survives the view being released and rebuilt).
pub struct State {
    pub chosen: Signal<Option<(Arc<str>, Arc<str>)>>,
    /// Records in the order the user arranged; the others follow in sorted order (A19).
    pub manual: Signal<Vec<RecordId>>,
    pub chooser: Signal<bool>,
    pub message: Signal<Arc<str>>,
    /// Numbers written and not yet shown by the rows: (Record, action, number).
    numbering: Signal<Vec<(RecordId, u64, Arc<str>)>>,
    /// Records whose number was refused, with the reason.
    refused: Signal<Vec<(RecordId, Arc<str>)>>,
    /// The Protein the view lists now: its saved one, or one the Protein Castle's editor ran for
    /// it since ("query-run", [`State::take_query`]).
    pub query: Signal<Arc<str>>,
    sub: SubId,
}

impl State {
    pub fn new(w: &mut World, scope: ScopeId, def: &ViewDef) -> Rc<State> {
        w.within(scope, |w| {
            Rc::new(State {
                chosen: w.signal(def.chosen.clone()),
                manual: w.signal(Vec::new()),
                chooser: w.signal(false),
                message: w.signal(Arc::from("")),
                numbering: w.signal(Vec::new()),
                refused: w.signal(Vec::new()),
                query: w.signal(def.query.clone()),
                sub: def.sub,
            })
        })
    }

    /// The view takes `query` as its Protein (A7: the Protein Castle's editor ran it for this
    /// view): its subscription is issued again with it when it is open, with the demand it had,
    /// and the Program saves it as the view's (A41). A view not shown now opens with it.
    pub fn take_query(&self, w: &mut World, query: Arc<str>) {
        if w.peek(self.query).as_deref() == Some(&*query) {
            return;
        }
        w.set(self.query, query.clone());
        if let Some(demand) = w.store.subs.get(&self.sub).map(|s| s.demand.clone()) {
            w.subscribe(self.sub, query, demand);
        }
    }
}

/// A listed Record: its title and the chosen assertion's value (or nothing).
#[derive(Clone, Debug, PartialEq)]
struct Line {
    record: RecordId,
    title: Arc<str>,
    value: Option<Arc<str>>,
}

/// A listed Record: its row, its id, its title and its assertions (`None`: unreadable).
type Listed = (RowKey, RecordId, Arc<str>, Option<Vec<Assertion>>);

struct View {
    st: Rc<State>,
    outbox: Rc<Outbox>,
    /// Every listed Record with its assertions (`None`: unreadable), in the Protein's order.
    listed: Memo<Vec<Listed>>,
    /// The displayed order, or what blocks it.
    order: Memo<Result<Vec<Line>, &'static str>>,
    open_record: EventName,
    edit_query: EventName,
    /// Records the last renumbering wrote.
    total: std::cell::Cell<usize>,
    /// The row being dragged to another place (A30–A33).
    drag: Rc<super::drag::RowDrag>,
    drag_hooks: std::cell::OnceCell<Rc<super::drag::Hooks>>,
}

/// The distinct numberable assertions among the listed Records, by name then id (A12, A13).
fn choices(listed: &[Listed]) -> Vec<(Arc<str>, Arc<str>)> {
    let mut seen: FxHashSet<(String, String)> = FxHashSet::default();
    for (_, _, _, a) in listed {
        for x in a.iter().flatten() {
            if x.numberable() && x.predicate_id.starts_with("c_") && x.predicate.len() <= 1024 {
                seen.insert((x.predicate.clone(), x.predicate_id.clone()));
            }
        }
    }
    let mut v: Vec<(String, String)> = seen.into_iter().collect();
    v.sort();
    v.into_iter()
        .map(|(n, i)| (Arc::from(i), Arc::from(n)))
        .collect()
}

/// The displayed order (A16–A21): the Protein's order, or ascending by the chosen assertion's
/// exact quantity (without it last, ties in the Protein's order), with the manual order on top.
fn ordered(
    listed: &[Listed],
    chosen: Option<&Arc<str>>,
    manual: &[RecordId],
) -> Result<Vec<Line>, &'static str> {
    let mut seen: FxHashSet<RecordId> = FxHashSet::default();
    if listed.iter().any(|(_, r, _, _)| !seen.insert(*r)) {
        return Err(TWICE);
    }
    let mut lines: Vec<Line> = Vec::with_capacity(listed.len());
    for (_, r, title, a) in listed {
        let mut value = None;
        if let Some(id) = chosen {
            let mine: Vec<&Assertion> = a
                .iter()
                .flatten()
                .filter(|x| *x.predicate_id == **id && x.object.is_none() && x.uri.is_none())
                .collect();
            if mine.iter().any(|x| x.role == "identity") {
                return Err(IDENTITY);
            }
            if mine.iter().any(|x| x.unit.is_some()) {
                return Err(UNITS);
            }
            let q: Vec<&String> = mine.iter().filter_map(|x| x.quantity.as_ref()).collect();
            if q.len() > 1 {
                return Err(MULTIPLE);
            }
            if let Some(q) = q.first() {
                if !super::syntax::is_decimal(q) {
                    return Err(INVALID);
                }
                value = Some(Arc::from(q.as_str()));
            }
        }
        lines.push(Line {
            record: *r,
            title: title.clone(),
            value,
        });
    }
    if chosen.is_some() {
        lines.sort_by(|a, b| match (&a.value, &b.value) {
            (Some(x), Some(y)) => cmp_decimal(x, y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
    }
    if !manual.is_empty() {
        let mut first: Vec<Line> = Vec::new();
        for r in manual {
            if let Some(i) = lines.iter().position(|l| l.record == *r) {
                first.push(lines.remove(i));
            }
        }
        first.extend(lines);
        lines = first;
    }
    Ok(lines)
}

/// The assertion view's rows under the item's root.
pub fn view(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    def: &ViewDef,
    st: Rc<State>,
    outbox: Rc<Outbox>,
) {
    w.report_operation(item, "open the Record views");
    let sub = def.sub;
    let (head, asserts): (Option<FieldId>, Option<FieldId>) =
        (w.schema.id("head"), w.schema.id("assertions"));
    if !w.store.subs.contains_key(&sub) {
        let ids: Vec<FieldId> = [head, asserts].into_iter().flatten().collect();
        let query = w.peek(st.query).unwrap_or_else(|| def.query.clone());
        w.subscribe(
            sub,
            query,
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: ids.into(),
                keys_only: false,
            },
        );
    }
    let listed = w.memo(move |w| {
        let keys = w.sub_keys(sub);
        let recs = w
            .store
            .subs
            .get(&sub)
            .map(|s| s.records.clone())
            .unwrap_or_default();
        keys.into_iter()
            .map(|k| {
                let r = recs.get(&k).copied().unwrap_or(k);
                let title = head
                    .map(|f| w.cell(r, f).display())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| Arc::from(format!("#{r}")));
                let a = asserts.and_then(|f| match w.cell(r, f) {
                    lince_content::bus::Value::Text(t) => parse_list(&t),
                    lince_content::bus::Value::None => Some(Vec::new()),
                    _ => None,
                });
                (k, r, title, a)
            })
            .collect::<Vec<_>>()
    });
    let s = st.clone();
    let order = w.memo(move |w| {
        let l = w.read(listed);
        let chosen = w.get(s.chosen);
        let manual = w.get(s.manual);
        ordered(&l, chosen.as_ref().map(|c| &c.0), &manual)
    });
    let drag = Rc::new(super::drag::RowDrag::new(w));
    let v = Rc::new(View {
        st,
        outbox,
        listed,
        order,
        open_record: w.rt.event_name(OPEN_RECORD),
        edit_query: w.rt.event_name(EDIT_QUERY),
        total: std::cell::Cell::new(0),
        drag,
        drag_hooks: std::cell::OnceCell::new(),
    });
    {
        let (count, allowed, moved) = (Rc::downgrade(&v), Rc::downgrade(&v), Rc::downgrade(&v));
        let _ = v.drag_hooks.set(Rc::new(super::drag::Hooks {
            count: Rc::new(move |w: &mut World| {
                count
                    .upgrade()
                    .map_or(0, |v| w.untrack(|w| w.read(v.order)).map_or(0, |l| l.len()))
            }),
            allowed: Rc::new(move |w: &mut World| {
                allowed
                    .upgrade()
                    .is_some_and(|v| w.peek(v.st.numbering).is_none_or(|n| n.is_empty()))
            }),
            moved: Rc::new(move |w: &mut World, from: usize, to: usize| {
                if let Some(v) = moved.upgrade() {
                    place_row(w, &v, from, to);
                }
            }),
        }));
    }
    let col = kit::frame(w, root);
    let head = kit::header(w, col);
    kit::title(w, head, "Assertion Castle");
    let from = w.current_scope();
    let v2 = v.clone();
    kit::button(w, head, "Protein", move |w| {
        w.emit(from, v2.edit_query, Rc::new(item))
    });
    status(w, col, &v, sub);
    let body = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .clip(),
        Visual {
            fill: kit::CANVAS,
            ..Visual::NONE
        },
    );
    let controls = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let bar = w.node(
        controls,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(8.0, 0.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let v2 = v.clone();
    kit::bound_button(
        w,
        bar,
        "Choose assertion",
        move |w| match w.get(v2.st.chosen) {
            Some((_, name)) => format!("#{name} ▾").into(),
            None => "Choose assertion".into(),
        },
        {
            let v3 = v.clone();
            move |w| {
                let o = w.peek(v3.st.chooser).unwrap_or(false);
                w.set(v3.st.chooser, !o);
            }
        },
    );
    renumber_button(w, bar, &v);
    kit::label(w, controls, kit::STATUS, kit::INK, HINT);
    chooser(w, body, &v);
    list(w, body, &v);
    receipts(w, &v);
}

fn status(w: &mut World, col: NodeIdx, v: &Rc<View>, sub: SubId) {
    let v = v.clone();
    kit::status(w, col, move |w| {
        if let Err(e) = w.read(v.order) {
            return e.into();
        }
        let m = w.get(v.st.message);
        if !m.is_empty() {
            return m;
        }
        let n = w.read(v.listed).len();
        let state = match w.store.subs.get(&sub) {
            Some(s) if s.closed.is_some() => "Connection closed",
            Some(s) if s.rev > 0 => "Live",
            _ => "Connecting",
        };
        let _ = w.sub_keys(sub);
        format!("{state} · {n} Records").into()
    });
}

/// The chooser (A12–A15), open while asked for.
fn chooser(w: &mut World, col: NodeIdx, v: &Rc<View>) {
    let slot = w.node(
        col,
        NodeKind::Scroll,
        LayoutStyle {
            max: [f32::INFINITY, 180.0],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gap(6.0)
                .scroll_y()
        },
        Visual::NONE,
    );
    let v = v.clone();
    w.effect(move |w| {
        if !w.get(v.st.chooser) {
            return;
        }
        let c = choices(&w.read(v.listed));
        if c.is_empty() {
            kit::label(w, slot, kit::BODY, kit::INK, NO_CHOICES);
            return;
        }
        for (id, name) in c {
            let v2 = v.clone();
            kit::button(w, slot, &format!("#{name}"), move |w| {
                w.set(v2.st.chosen, Some((id.clone(), name.clone())));
                w.set(v2.st.chooser, false);
                w.set(v2.st.manual, Vec::new());
                w.set(v2.st.message, Arc::from(""));
            });
        }
    });
}

/// "Renumber N Records" (A35, A36): every number at once, each an edit shown at once.
fn renumber_button(w: &mut World, bar: NodeIdx, v: &Rc<View>) {
    let slot = w.node(bar, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let v = v.clone();
    w.effect(move |w| {
        let Some((id, _)) = w.get(v.st.chosen) else {
            return;
        };
        let Ok(lines) = w.read(v.order) else { return };
        if lines.is_empty() {
            return;
        }
        let n = lines.len();
        let v2 = v.clone();
        kit::button(w, slot, &format!("Renumber {n} Records"), move |w| {
            let Ok(lines) = w.untrack(|w| w.read(v2.order)) else {
                return;
            };
            let mut numbering = w.peek(v2.st.numbering).unwrap_or_default();
            numbering.clear();
            for (i, l) in lines.iter().enumerate() {
                let position = i as u32 + 1;
                let a = v2.outbox.send(
                    w,
                    Action::Number {
                        record: l.record,
                        concept: id.clone(),
                        position,
                    },
                );
                numbering.push((l.record, a, Arc::from(position.to_string())));
            }
            w.set(v2.st.numbering, numbering);
            v2.total.set(lines.len());
            w.set(v2.st.refused, Vec::new());
            w.set(
                v2.st.message,
                Arc::from(format!("Renumbered {} Records", lines.len())),
            );
        });
    });
}

/// Numbers stay shown until the rows show them; a refused one goes back to the Record's value,
/// its reason in its row, and the status counts the refusals.
fn receipts(w: &mut World, v: &Rc<View>) {
    let v = v.clone();
    w.effect(move |w| {
        let numbering = w.get(v.st.numbering);
        if numbering.is_empty() {
            return;
        }
        let lines = w.read(v.order).unwrap_or_default();
        let mut keep = Vec::new();
        let mut refused = w.untrack(|w| w.peek(v.st.refused)).unwrap_or_default();
        let before = refused.len();
        for (r, a, n) in numbering.iter().cloned() {
            let shown = lines.iter().any(|l| {
                l.record == r
                    && l.value
                        .as_deref()
                        .is_some_and(|x| cmp_decimal(x, &n).is_eq())
            });
            match v.outbox.outcome(w, a) {
                Some(Outcome::Refused(m)) => {
                    refused.push((r, m));
                }
                Some(Outcome::Accepted(_)) if shown => {}
                _ => keep.push((r, a, n)),
            }
        }
        if keep.len() != numbering.len() {
            w.set(v.st.numbering, keep);
        }
        if refused.len() != before {
            let total = v.total.get();
            w.set(
                v.st.message,
                Arc::from(format!(
                    "{} of {total} renumbered · {} refused",
                    total.saturating_sub(refused.len()),
                    refused.len()
                )),
            );
            w.set(v.st.refused, refused);
        }
    });
}

/// The rows: one continuous list (A22–A26, A27 changed).
fn list(w: &mut World, col: NodeIdx, v: &Rc<View>) {
    let slot = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let v = v.clone();
    let empty = {
        let v = v.clone();
        w.memo(move |w| w.read(v.order).map_or(true, |l| l.is_empty()))
    };
    w.effect(move |w| {
        if w.read(empty) {
            kit::label(w, slot, kit::BODY, kit::INK, EMPTY);
            return;
        }
        let n = w.untrack(|w| w.read(v.order).map_or(0, |l| l.len() as u32));
        let v2 = v.clone();
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            row(w, list, index, &v2)
        });
        let list = w.list(
            slot,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
            ListDef {
                count: n,
                row_h: super::drag::ROW_H,
                estimate: None,
            },
            build,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("Records".into()),
                ..Default::default()
            },
        );
        let v3 = v.clone();
        w.effect(move |w| {
            let n = w.read(v3.order).map_or(0, |l| l.len() as u32);
            w.set_list_count(list, n);
        });
    });
}

fn line_at(w: &mut World, v: &View, index: Signal<u32>) -> Option<(usize, Line)> {
    let i = w.get(index) as usize;
    w.read(v.order)
        .ok()
        .and_then(|l| l.get(i).cloned())
        .map(|l| (i, l))
}

/// Moves the row at `i` by `by` places: the displayed order becomes the manual order (A31).
fn move_row(w: &mut World, v: &View, i: usize, by: isize) {
    let Ok(lines) = w.untrack(|w| w.read(v.order)) else {
        return;
    };
    let j = i as isize + by;
    if j < 0 || j as usize >= lines.len() {
        return;
    }
    let mut order: Vec<RecordId> = lines.iter().map(|l| l.record).collect();
    order.swap(i, j as usize);
    w.set(v.st.manual, order);
    w.set(v.st.message, Arc::from(MOVED));
}

/// Takes the row at `from` out and puts it at place `to` of the others (a drop, A31): the
/// displayed order becomes the manual order.
fn place_row(w: &mut World, v: &View, from: usize, to: usize) {
    let Ok(lines) = w.untrack(|w| w.read(v.order)) else {
        return;
    };
    if from >= lines.len() || from == to {
        return;
    }
    let mut order: Vec<RecordId> = lines.iter().map(|l| l.record).collect();
    let record = order.remove(from);
    order.insert(to.min(order.len()), record);
    w.set(v.st.manual, order);
    w.set(v.st.message, Arc::from(MOVED));
}

/// One row (A22–A25), as the product's: "↕", "N.", the title as a button (opens the Record),
/// the chosen assertion's value (the number being saved, while it is) and a refusal's reason, 8 px
/// apart, centred, 36 px tall, 6 px above the next row. A press held on the row or on its title
/// drags it to another place (A30–A33, `drag.rs`); with the keyboard on its title, Alt+Up and
/// Alt+Down move it (A34 changed).
fn row(w: &mut World, list: NodeIdx, index: Signal<u32>, v: &Rc<View>) -> NodeIdx {
    let r = w.owner_node(
        list,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(super::drag::ROW_H)),
        Visual::NONE,
    );
    let line = w.node(
        r,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(super::drag::ROW_H - super::drag::ROW_GAP))
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    kit::label(w, line, kit::BODY, kit::INK, "↕");
    let v2 = v.clone();
    w.bound_label(
        line,
        LayoutStyle::default(),
        kit::text(kit::BODY, kit::INK),
        move |w| {
            line_at(w, &v2, index)
                .map_or_else(|| Arc::from(""), |(i, _)| Arc::from(format!("{}.", i + 1)))
        },
    );
    let v2 = v.clone();
    let from = w.current_scope();
    let v3 = v.clone();
    let title = kit::text_button(
        w,
        line,
        LayoutStyle::default(),
        kit::text(kit::BODY, kit::INK),
        move |w| line_at(w, &v2, index).map_or_else(|| Arc::from(""), |(_, l)| l.title),
        move |w| {
            if v3.drag.swallowed() {
                return;
            }
            if let Some((_, l)) = w.untrack(|w| line_at(w, &v3, index)) {
                w.emit(from, v3.open_record, Rc::new(l.record));
            }
        },
    );
    let v2 = v.clone();
    w.rows.handlers.entry(title).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _n, ks, mods: Mods, _repeat| {
            let by = match ks {
                keysym::UP if mods.has(Mods::ALT) => -1,
                keysym::DOWN if mods.has(Mods::ALT) => 1,
                _ => return false,
            };
            if w.peek(v2.st.numbering).is_some_and(|n| !n.is_empty()) {
                return true;
            }
            let i = w.peek(index).unwrap_or(0) as usize;
            move_row(w, &v2, i, by);
            true
        },
    ));
    let v2 = v.clone();
    let val = w.bound_label(
        line,
        LayoutStyle::default(),
        kit::text(kit::BODY, kit::INK),
        move |w| {
            let Some((name, (_, l))) = w.get(v2.st.chosen).map(|c| c.1).zip(line_at(w, &v2, index))
            else {
                return Arc::from("");
            };
            let numbering = w.get(v2.st.numbering);
            let shown = numbering
                .iter()
                .find(|(r, _, _)| *r == l.record)
                .map(|x| x.2.clone())
                .or(l.value);
            match shown {
                Some(q) => format!("#{name}: {q}").into(),
                None => format!("#{name}: —").into(),
            }
        },
    );
    w.semantics(
        val,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    let v2 = v.clone();
    let why = w.bound_label(
        line,
        LayoutStyle::default(),
        kit::text(kit::STATUS, kit::DANGER),
        move |w| {
            let Some((_, l)) = line_at(w, &v2, index) else {
                return Arc::from("");
            };
            w.get(v2.st.refused)
                .into_iter()
                .find(|(r, _)| *r == l.record)
                .map_or_else(|| Arc::from(""), |(_, m)| m)
        },
    );
    w.semantics(
        why,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    w.semantics(
        r,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    if let Some(hooks) = v.drag_hooks.get() {
        super::drag::install(w, r, &[r, title], index, &v.drag, hooks);
    }
    r
}
