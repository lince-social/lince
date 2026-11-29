//! The calendar (C1–C80): a month of 42 day cells, with year and month choosers, the wheel moving
//! by months, a period chosen by day clicks, and the Records of a chosen Protein Area placed on
//! their days.
//!
//! **Data.** The calendar runs its own live query ([`query`]): the linked Area's query restricted
//! to the shown month in the calendar's time zone; the backend places timestamps on their local
//! dates, so rows carry `start_date` and `due_date` as days, plus `origin` ("projection" for a
//! Karma forecast, whose `source_record` is the Record it came from) and the projected `amount`.
//! One Record's date changing is one patch: it moves one entry between two cells and nothing else
//! is rebuilt (`05aj` §3). Navigating or changing the zone changes the query's range.
//!
//! **Changed from the earlier calendar** (PARITY C): each day cell lists all its entries in a list that
//! scrolls inside the cell (no month-wide pages); the calendar never changes the Area's settings;
//! today's mark moves when the Program's day changes; closing the calendar is the shell's.

use crate::date::{civil_from_days, days_from_civil, days_in_month, iso, month_index, month_of_index, weekday};
use crate::kit;
use lince_content::bus::{FieldId, RecordId, Request, RowKey, SubDemand, SubId, Value};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{EventName, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use rustc_hash::FxHashMap;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Emitted by every accepted day click (C47), with the day as "YYYY-MM-DD" (`Arc<str>`).
pub const DATE_SELECTED: &str = "Date selected";
/// The operation the tutorial sees when an entry opens its Record (C78).
pub const OP_OPEN_DATED: &str = "open a dated Record";
/// The fields a calendar row carries.
pub const FIELDS: [&str; 6] = ["head", "start_date", "due_date", "origin", "amount", "source_record"];
pub const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const START_AFTER_END: &str = "Start is after end";
pub const END_BEFORE_START: &str = "End is before start";
/// The first and last months the calendar shows (C37).
pub const FIRST: (i32, u32) = (1, 1);
pub const LAST: (i32, u32) = (9999, 12);

/// A Protein Area the calendar can link (C54): its name and its query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AreaRef {
    pub name: Arc<str>,
    pub query: Arc<str>,
}

/// The calendar's settings, saved with the workspace (C74).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarDef {
    pub sub: SubId,
    pub area: Option<AreaRef>,
    /// An exact IANA name; a new calendar uses "UTC" (C51).
    pub zone: Arc<str>,
    /// The month shown; `None`: the current month (C42).
    pub month: Option<(i32, u32)>,
    pub start: Option<i32>,
    pub end: Option<i32>,
    /// Day clicks set the end, not the start (C44).
    pub setting_end: bool,
}

impl CalendarDef {
    pub fn new(sub: SubId) -> CalendarDef {
        CalendarDef { sub, area: None, zone: "UTC".into(), month: None, start: None, end: None, setting_end: false }
    }
}

/// The live query of a calendar: the Area's query restricted to the month that starts on day
/// `first` and ends before day `next`, in `zone`.
pub fn query(area: &str, zone: &str, first: i32, next: i32) -> Arc<str> {
    crate::queries::BoardQuery::Calendar { from: first, until: next, zone: zone.into(), area: area.into() }.to_query()
}

/// Which chooser replaces the grid (C11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chooser {
    None,
    /// Twelve years from this one.
    Year(i32),
    Month,
    Zone,
    Protein,
}

/// The calendar's view state, kept apart from its rows (`PerItem`).
pub struct State {
    pub month: Signal<i32>,
    pub start: Signal<Option<i32>>,
    pub end: Signal<Option<i32>>,
    pub setting_end: Signal<bool>,
    pub area: Signal<Option<AreaRef>>,
    pub zone: Signal<Arc<str>>,
    chooser: Signal<Chooser>,
    error: Signal<Arc<str>>,
    /// The last zone a query loaded with: a refused zone returns to it (C50).
    zone_ok: std::cell::RefCell<Arc<str>>,
    /// Wheel steps not yet a whole month (C38).
    wheel: Cell<f32>,
}

impl State {
    pub fn new(w: &mut World, def: &CalendarDef, today: i32) -> State {
        let (y, m, _) = civil_from_days(today);
        let month = def.month.map_or(month_index(y, m), |(y, m)| month_index(y, m));
        State {
            month: w.signal(month),
            start: w.signal(def.start),
            end: w.signal(def.end),
            setting_end: w.signal(def.setting_end),
            area: w.signal(def.area.clone()),
            zone: w.signal(def.zone.clone()),
            chooser: w.signal(Chooser::None),
            error: w.signal(Arc::from("")),
            zone_ok: std::cell::RefCell::new(def.zone.clone()),
            wheel: Cell::new(0.0),
        }
    }

    /// The settings to save (C74): the month, the period, which end is set, the Area, the zone.
    pub fn saved(&self, w: &World, sub: SubId) -> CalendarDef {
        let m = w.peek(self.month).unwrap_or(0);
        CalendarDef { sub, area: w.peek(self.area).flatten(), zone: w.peek(self.zone).unwrap_or_else(|| "UTC".into()), month: Some(month_of_index(m)), start: w.peek(self.start).flatten(), end: w.peek(self.end).flatten(), setting_end: w.peek(self.setting_end).unwrap_or(false) }
    }
}

/// What the calendar shares with the rest of the boards: today (the Program's local date) and
/// the Protein Areas of the canvas and workspace (the Program's).
pub struct Env {
    pub today: Signal<i32>,
    pub areas: Signal<Vec<AreaRef>>,
}

#[derive(Clone, Copy)]
struct F {
    head: Option<FieldId>,
    start: Option<FieldId>,
    due: Option<FieldId>,
    origin: Option<FieldId>,
    amount: Option<FieldId>,
    source: Option<FieldId>,
}

/// An entry of a day: its row, the Record it opens, its label and its name.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    key: RowKey,
    /// The row's place in the answer: entries of a day keep the answer's order (C33).
    pos: u32,
    opens: RecordId,
    label: Arc<str>,
    name: Arc<str>,
}

struct Cal {
    st: Rc<State>,
    env: Rc<Env>,
    sub: SubId,
    /// Each of the 42 cells' entries: set only when they change, so a date moving between two
    /// days runs those two cells and no other (`05aj` §3).
    cells: Vec<Signal<Vec<Entry>>>,
    date_selected: EventName,
    open_record: EventName,
    scope: lince_content::reactive::ScopeId,
}

fn first_day(month: i32) -> (i32, i32) {
    let (y, m) = month_of_index(month);
    let first = days_from_civil(y, m, 1);
    (first, first + days_in_month(y, m) as i32)
}

/// The day shown in cell `i` (0–41) of `month`, if any: weeks start on Monday (C5, C6).
fn day_of_cell(month: i32, i: u32) -> Option<i32> {
    let (first, next) = first_day(month);
    let d = first - weekday(first) as i32 + i as i32;
    (first..next).contains(&d).then_some(d)
}

fn text(w: &mut World, r: RecordId, f: Option<FieldId>) -> Option<Arc<str>> {
    f.map(|f| w.cell(r, f).display()).filter(|s| !s.is_empty())
}

fn day(w: &mut World, r: RecordId, f: Option<FieldId>) -> Result<Option<i32>, ()> {
    match f.map(|f| w.cell(r, f)) {
        None | Some(Value::None) => Ok(None),
        Some(Value::Date(d)) => Ok(Some(d)),
        Some(Value::Text(t)) => crate::date::parse_iso(&t).map(Some).ok_or(()),
        Some(_) => Err(()),
    }
}

/// What one row contributes: the days of the shown month it is on, and its entry (C16–C19,
/// C29–C31). `None`: not drawn (no date, an unreadable one, a start after the due date) or
/// outside the month.
fn contribution(w: &mut World, f: F, r: RecordId, key: RowKey, month: i32) -> Option<(Vec<i32>, Entry)> {
    let (first, next) = first_day(month);
    let origin = text(w, r, f.origin);
    if origin.as_deref() == Some("status") {
        return None;
    }
    let (Ok(a), Ok(b)) = (day(w, r, f.start), day(w, r, f.due)) else { return None };
    let (from, to) = match (a, b) {
        (Some(a), Some(b)) if a <= b => (a, b),
        (Some(a), None) | (None, Some(a)) => (a, a),
        _ => return None,
    };
    if to < first || from >= next {
        return None;
    }
    let title = text(w, r, f.head).unwrap_or_else(|| Arc::from(format!("#{r}")));
    let projected = origin.as_deref() == Some("projection");
    let opens = if projected { f.source.and_then(|sf| if let Value::Ids(ids) = w.cell(r, sf) { ids.first().copied() } else { None }).unwrap_or(r) } else { r };
    let label: Arc<str> = if projected { format!("{title} · {} projected", text(w, r, f.amount).unwrap_or_default()).into() } else { title.clone() };
    let last = if projected { "Projected from Karma; may change when your data changes." } else { "Scheduled work" };
    let name: Arc<str> = format!("{title}\n{} – {}\n{last}", iso(from), iso(to)).into();
    Some(((from.max(first)..=to.min(next - 1)).collect(), Entry { key, pos: 0, opens, label, name }))
}

/// Sets the cell of day `d` of `month`, if it shows one, to that day's entries.
fn publish_day(w: &mut World, cells: &[Signal<Vec<Entry>>], by_day: &std::cell::RefCell<FxHashMap<i32, Vec<Entry>>>, month: i32, d: i32) {
    let (first, _) = first_day(month);
    let i = d - (first - weekday(first) as i32);
    if (0..42).contains(&i) && day_of_cell(month, i as u32) == Some(d) {
        let e = by_day.borrow().get(&d).cloned().unwrap_or_default();
        w.set(cells[i as usize], e);
    }
}

/// The calendar's rows under the item's root.
pub fn calendar(w: &mut World, root: NodeIdx, def: &CalendarDef, st: Rc<State>, env: Rc<Env>) {
    let f = F { head: w.schema.id("head"), start: w.schema.id("start_date"), due: w.schema.id("due_date"), origin: w.schema.id("origin"), amount: w.schema.id("amount"), source: w.schema.id("source_record") };
    let sub = def.sub;
    // The query follows the Area, the zone and the month (C53).
    let s = st.clone();
    let asked: Rc<std::cell::RefCell<Option<Arc<str>>>> = Rc::default();
    w.effect(move |w| {
        let (area, zone, month) = (w.get(s.area), w.get(s.zone), w.get(s.month));
        let q = area.map(|a| {
            let (first, next) = first_day(month);
            query(&a.query, &zone, first, next)
        });
        w.untrack(|w| {
            if *asked.borrow() == q {
                return;
            }
            if asked.borrow().is_some() || w.store.subs.contains_key(&sub) {
                w.store.out.push(Request::Unsubscribe { sub });
                w.store.subs.remove(&sub);
            }
            if let Some(q) = &q {
                let ids: Vec<FieldId> = FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
                w.subscribe(sub, q.clone(), SubDemand { live: true, window: 0..u32::MAX, fields: ids.into(), keys_only: false });
            }
            *asked.borrow_mut() = q;
        });
    });
    // A refused zone returns to the last one that loaded, with the backend's reason (C50).
    let s = st.clone();
    w.effect(move |w| {
        let _ = w.sub_keys(sub);
        let zone = w.get(s.zone);
        let (closed, rev) = w.store.subs.get(&sub).map_or((None, 0), |x| (x.closed.clone(), x.rev));
        w.untrack(|w| {
            if let Some(reason) = closed {
                let ok = s.zone_ok.borrow().clone();
                if zone != ok {
                    w.set(s.error, reason);
                    w.set(s.zone, ok);
                }
            } else if rev > 0 {
                *s.zone_ok.borrow_mut() = zone;
            }
        });
    });
    // Entries per day, kept by per-Record contributions (`05aj` §3): each row has a computation
    // of its own that reads only its cells and the month, and updates only the days it enters or
    // leaves; a cell's signal is set only when its entries change. A date change costs the Records
    // it touches, not the rows of the month.
    let cells: Vec<Signal<Vec<Entry>>> = (0..42).map(|_| w.signal(Vec::new())).collect();
    let by_day: Rc<std::cell::RefCell<FxHashMap<i32, Vec<Entry>>>> = Rc::default();
    let order = w.memo(move |w| w.sub_keys(sub).into_iter().enumerate().map(|(i, k)| (k, i as u32)).collect::<FxHashMap<RowKey, u32>>());
    let host = w.current_scope();
    let rows: Rc<std::cell::RefCell<FxHashMap<RowKey, lince_content::reactive::ScopeId>>> = Rc::default();
    let (s, cs, bd, rs) = (st.clone(), cells.clone(), by_day.clone(), rows.clone());
    w.effect(move |w| {
        let ord = w.read(order);
        w.untrack(|w| {
            // Rows that left: their scopes go and their entries with them.
            let gone: Vec<RowKey> = rs.borrow().keys().copied().filter(|k| !ord.contains_key(k)).collect();
            for k in gone {
                if let Some(scope) = rs.borrow_mut().remove(&k) {
                    w.dispose(scope);
                }
                let month = w.peek(s.month).unwrap_or(0);
                let touched: Vec<i32> = bd.borrow().iter().filter(|(_, v)| v.iter().any(|e| e.key == k)).map(|(d, _)| *d).collect();
                for d in touched {
                    bd.borrow_mut().entry(d).or_default().retain(|e| e.key != k);
                    publish_day(w, &cs, &bd, month, d);
                }
            }
            // Rows that came: a computation each.
            let new: Vec<RowKey> = ord.keys().copied().filter(|k| !rs.borrow().contains_key(k)).collect();
            for k in new {
                let scope = w.new_scope_in(host);
                rs.borrow_mut().insert(k, scope);
                let (s2, cs2, bd2) = (s.clone(), cs.clone(), bd.clone());
                let mut had: Vec<i32> = Vec::new();
                w.within(scope, |w| {
                    w.effect(move |w| {
                        let month = w.get(s2.month);
                        let r = w.store.subs.get(&sub).and_then(|x| x.records.get(&k).copied()).unwrap_or(k);
                        let now = contribution(w, f, r, k, month);
                        let pos = w.untrack(|w| w.read(order)).get(&k).copied().unwrap_or(u32::MAX);
                        w.untrack(|w| {
                            let days: Vec<i32> = now.as_ref().map_or_else(Vec::new, |(d, _)| d.clone());
                            for d in had.iter().filter(|d| !days.contains(d)).copied().collect::<Vec<_>>() {
                                bd2.borrow_mut().entry(d).or_default().retain(|e| e.key != k);
                                publish_day(w, &cs2, &bd2, month, d);
                            }
                            if let Some((days, e)) = &now {
                                for &d in days {
                                    let mut map = bd2.borrow_mut();
                                    let v = map.entry(d).or_default();
                                    v.retain(|x| x.key != k);
                                    let at = v.iter().position(|x| x.pos > pos).unwrap_or(v.len());
                                    v.insert(at, Entry { pos, ..e.clone() });
                                    drop(map);
                                    publish_day(w, &cs2, &bd2, month, d);
                                }
                            }
                            had = now.map(|(d, _)| d).unwrap_or_default();
                        });
                    });
                });
            }
        });
    });
    // A new month shows its own cells: every cell is published again.
    let (s, cs, bd) = (st.clone(), cells.clone(), by_day.clone());
    w.effect(move |w| {
        let month = w.get(s.month);
        w.untrack(|w| {
            bd.borrow_mut().retain(|d, _| (first_day(month).0 - 7..first_day(month).1 + 7).contains(d));
            for (i, sig) in cs.iter().enumerate() {
                let e = day_of_cell(month, i as u32).and_then(|d| bd.borrow().get(&d).cloned()).unwrap_or_default();
                w.set(*sig, e);
            }
        });
    });
    let cal = Rc::new(Cal { st, env, sub, cells, date_selected: w.rt.event_name(DATE_SELECTED), open_record: w.rt.event_name(crate::assertions::view::OPEN_RECORD), scope: w.current_scope() });
    let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0).gap(6.0).clip(), Visual { fill: kit::SURFACE, border: 1.0, border_colour: kit::ACCENT, radius: 6.0, shadow: None });
    header(w, col, &cal);
    period_row(w, col, &cal);
    let c = cal.clone();
    kit::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), 14.0, kit::DANGER, "error", move |w| w.get(c.st.error));
    body(w, col, &cal);
}

fn step_month(w: &mut World, cal: &Cal, by: i32) {
    let m = w.peek(cal.st.month).unwrap_or(0);
    let to = (m + by).clamp(month_index(FIRST.0, FIRST.1), month_index(LAST.0, LAST.1));
    if to != m {
        w.set(cal.st.month, to);
        w.set(cal.st.chooser, Chooser::None);
    }
}

fn named_button(w: &mut World, parent: NodeIdx, label: impl FnMut(&mut World) -> Arc<str> + 'static, name: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    kit::bound_button(w, parent, name, label, f)
}

/// "‹ {year} › ‹ {month} ›" (C2, C36, C37, C39, C40).
fn header(w: &mut World, col: NodeIdx, cal: &Rc<Cal>) {
    let row = kit::row(w, col, 6.0);
    let c = cal.clone();
    named_button(w, row, |_| "‹".into(), "Previous year", move |w| step_month(w, &c, -12));
    let c = cal.clone();
    let c2 = cal.clone();
    named_button(w, row, move |w| month_of_index(w.get(c.st.month)).0.to_string().into(), "Choose year", move |w| {
        let y = month_of_index(w.peek(c2.st.month).unwrap_or(0)).0;
        toggle(w, &c2, Chooser::Year(y.min(9988)));
    });
    let c = cal.clone();
    named_button(w, row, |_| "›".into(), "Next year", move |w| step_month(w, &c, 12));
    let c = cal.clone();
    named_button(w, row, |_| "‹".into(), "Previous month", move |w| step_month(w, &c, -1));
    let c = cal.clone();
    let c2 = cal.clone();
    named_button(w, row, move |w| MONTHS[(month_of_index(w.get(c.st.month)).1 - 1) as usize].into(), "Choose month", move |w| toggle(w, &c2, Chooser::Month));
    let c = cal.clone();
    named_button(w, row, |_| "›".into(), "Next month", move |w| step_month(w, &c, 1));
}

fn toggle(w: &mut World, cal: &Cal, to: Chooser) {
    let now = w.peek(cal.st.chooser).unwrap_or(Chooser::None);
    let same = std::mem::discriminant(&now) == std::mem::discriminant(&to);
    w.set(cal.st.chooser, if same { Chooser::None } else { to });
}

/// "Start: …", "End: …", "×", "Protein", the zone (C4, C44–C46, C49, C54).
fn period_row(w: &mut World, col: NodeIdx, cal: &Rc<Cal>) {
    let row = kit::row(w, col, 6.0);
    for (end, label, name) in [(false, "Start", "Select Start date"), (true, "End", "Select End date")] {
        let c = cal.clone();
        let c2 = cal.clone();
        let b = named_button(
            w,
            row,
            move |w| {
                let d = if end { w.get(c.st.end) } else { w.get(c.st.start) };
                format!("{label}: {}", d.map_or_else(|| "yyyy-mm-dd".to_string(), iso)).into()
            },
            name,
            move |w| w.set(c2.st.setting_end, end),
        );
        let c = cal.clone();
        w.effect(move |w| {
            let chosen = w.get(c.st.setting_end) == end;
            w.set_visual(b, if chosen { Visual { fill: kit::SELECTED, radius: 4.0, ..Visual::NONE } } else { Visual::NONE });
        });
    }
    let c = cal.clone();
    named_button(w, row, |_| "×".into(), "Clear selected period", move |w| {
        w.set(c.st.start, None);
        w.set(c.st.end, None);
    });
    let c = cal.clone();
    named_button(w, row, |_| "Protein".into(), "Choose a Protein Spawn Area", move |w| toggle(w, &c, Chooser::Protein));
    let c = cal.clone();
    let c2 = cal.clone();
    named_button(w, row, move |w| w.get(c.st.zone), "Choose the timezone for projected dates", move |w| toggle(w, &c2, Chooser::Zone));
}

/// A day click (C45, C47): sets the chosen end, refused when it would cross the other end; each
/// accepted click emits "Date selected".
fn select_day(w: &mut World, cal: &Cal, d: i32) {
    let (start, end, setting_end) = (w.peek(cal.st.start).flatten(), w.peek(cal.st.end).flatten(), w.peek(cal.st.setting_end).unwrap_or(false));
    if setting_end {
        if start.is_some_and(|s| d < s) {
            w.set(cal.st.error, Arc::from(END_BEFORE_START));
            return;
        }
        w.set(cal.st.end, Some(d));
    } else {
        if end.is_some_and(|e| d > e) {
            w.set(cal.st.error, Arc::from(START_AFTER_END));
            return;
        }
        w.set(cal.st.start, Some(d));
    }
    w.set(cal.st.error, Arc::from(""));
    w.emit(cal.scope, cal.date_selected, Rc::new(Arc::<str>::from(iso(d))));
}

/// The weekdays, the grid and the footer, or the open chooser in their place (C11).
fn body(w: &mut World, col: NodeIdx, cal: &Rc<Cal>) {
    let slot = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    w.semantics(slot, Semantics { role: Role::Group, name: Some("Month".into()), ..Default::default() });
    // The wheel moves by months (C38): one step one month, fine steps add up, at most 12.
    let c = cal.clone();
    w.rows.handlers.entry(slot).or_default().wheel = Some(Rc::new(move |w: &mut World, _n, steps: [f32; 2]| {
        let acc = c.st.wheel.get() + steps[1];
        let whole = acc.trunc().clamp(-12.0, 12.0);
        c.st.wheel.set(acc - acc.trunc());
        if whole != 0.0 {
            step_month(w, &c, whole as i32);
        }
    }));
    let c = cal.clone();
    w.effect(move |w| match w.get(c.st.chooser) {
        Chooser::None => grid(w, slot, &c),
        other => chooser(w, slot, &c, other),
    });
}

fn grid(w: &mut World, slot: NodeIdx, cal: &Rc<Cal>) {
    let week = kit::row(w, slot, 0.0);
    for d in WEEKDAYS {
        let n = w.label(week, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(12.0, kit::MUTED), d);
        w.semantics(n, Semantics { role: Role::Label, name: Some(d.into()), ..Default::default() });
    }
    let rows = w.node(slot, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE);
    for r in 0..6u32 {
        let line = w.node(rows, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE);
        for k in 0..7u32 {
            cell(w, line, cal, r * 7 + k);
        }
    }
    footer(w, slot, cal);
}

/// A day cell (C26–C33): the day as a button ("24 •" for today), and its entries in a list that
/// scrolls inside the cell (C34 changed). Cells outside the month are empty.
fn cell(w: &mut World, line: NodeIdx, cal: &Rc<Cal>, i: u32) {
    let c = cal.clone();
    let d_of = move |w: &mut World| day_of_cell(w.get(c.st.month), i);
    let cell = w.node(line, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(2.0).gap(2.0).clip(), Visual { border: 1.0, border_colour: kit::BORDER, ..Visual::NONE });
    let c = cal.clone();
    let d2 = d_of.clone();
    w.effect(move |w| {
        let d = d2(w);
        let (s, e) = (w.get(c.st.start), w.get(c.st.end));
        let inside = match (d, s, e) {
            (Some(d), Some(s), Some(e)) => s <= d && d <= e,
            (Some(d), Some(x), None) | (Some(d), None, Some(x)) => d == x,
            _ => false,
        };
        w.set_visual(cell, Visual { fill: if inside { kit::SELECTED } else { 0 }, border: 1.0, border_colour: kit::BORDER, ..Visual::NONE });
    });
    let c = cal.clone();
    let d3 = d_of.clone();
    w.effect(move |w| {
        let Some(d) = d3(w) else { return };
        let today = w.get(c.env.today);
        let (_, _, dd) = civil_from_days(d);
        let label = if d == today { format!("{dd} •") } else { dd.to_string() };
        let c2 = c.clone();
        let b = w.label(cell, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(14.0, kit::INK), &label);
        w.on_click(b, lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| select_day(w, &c2, d))));
        w.rows.handlers.entry(b).or_default().focusable = true;
        w.semantics(b, Semantics { role: Role::Button, name: Some(format!("Select {}", iso(d)).into()), ..Default::default() });
        // The day's entries (C28–C33), one list per day: only the entries in view exist.
        let entries = c.cells[i as usize];
        let n = w.untrack(|w| w.get(entries).len() as u32);
        let c4 = c.clone();
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            let c5 = c4.clone();
            let get = move |w: &mut World| -> Option<Entry> {
                let i = w.get(index) as usize;
                w.with(entries, |v| v.get(i).cloned())
            };
            let row = w.owner_node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(20.0)), Visual::NONE);
            let g = get;
            kit::text_button(w, row, LayoutStyle::default().w(Sizing::Fill(1.0)), kit::text(13.0, kit::ACCENT), move |w| g(w).map_or_else(|| Arc::from(""), |e| e.label), move |w| {
                if let Some(e) = w.untrack(|w| get(w)) {
                    // C78: opening a dated Record is an operation the tutorial sees.
                    if !w.operation_allowed(OP_OPEN_DATED) {
                        return;
                    }
                    w.emit(c5.scope, c5.open_record, Rc::new(e.opens));
                    let item = w.rows.item[row as usize];
                    w.report_operation(item, OP_OPEN_DATED);
                }
            });
            row
        });
        let list = w.list(cell, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual::NONE, ListDef { count: n, row_h: 20.0, estimate: None }, build);
        w.semantics(list, Semantics { role: Role::List, name: Some(format!("Entries of {}", iso(d)).into()), ..Default::default() });
        w.effect(move |w| {
            let n = w.with(entries, |v| v.len() as u32);
            w.set_list_count(list, n);
        });
    });
}

/// "{state} · {N} Records · {zone}" with an Area linked (C9, C22, C23); "Protein Area
/// unavailable" when the linked Area is gone (C10); nothing without an Area (C56).
fn footer(w: &mut World, slot: NodeIdx, cal: &Rc<Cal>) {
    let c = cal.clone();
    kit::status(w, slot, move |w| {
        let Some(area) = w.get(c.st.area) else { return Arc::from("") };
        if !w.get(c.env.areas).iter().any(|a| a.query == area.query) {
            return "Protein Area unavailable".into();
        }
        let keys = w.sub_keys(c.sub);
        let zone = w.get(c.st.zone);
        let (rev, closed) = w.store.subs.get(&c.sub).map_or((0, None), |s| (s.rev, s.closed.clone()));
        let state: Arc<str> = match closed {
            Some(r) => r,
            None if rev == 0 => "Connecting".into(),
            None => "Live".into(),
        };
        format!("{state} · {} Records · {zone}", keys.len()).into()
    });
}

/// The open chooser (C39, C40, C49, C54) with "×" ("Close selector").
fn chooser(w: &mut World, slot: NodeIdx, cal: &Rc<Cal>, which: Chooser) {
    let col = w.node(slot, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
    match which {
        Chooser::Month => {
            for (k, name) in MONTHS.iter().enumerate() {
                let c = cal.clone();
                kit::button(w, col, name, move |w| {
                    let y = month_of_index(w.peek(c.st.month).unwrap_or(0)).0;
                    w.set(c.st.month, month_index(y, k as u32 + 1));
                    w.set(c.st.chooser, Chooser::None);
                });
            }
        }
        Chooser::Year(from) => {
            let nav = kit::row(w, col, 6.0);
            let c = cal.clone();
            named_button(w, nav, |_| "‹".into(), "Earlier years", move |w| w.set(c.st.chooser, Chooser::Year((from - 12).max(1))));
            let c = cal.clone();
            named_button(w, nav, |_| "›".into(), "Later years", move |w| w.set(c.st.chooser, Chooser::Year((from + 12).min(9988))));
            for y in from..(from + 12).min(10_000) {
                let c = cal.clone();
                kit::button(w, col, &y.to_string(), move |w| {
                    let m = month_of_index(w.peek(c.st.month).unwrap_or(0)).1;
                    w.set(c.st.month, month_index(y, m));
                    w.set(c.st.chooser, Chooser::None);
                });
            }
        }
        Chooser::Zone => {
            kit::label(w, col, 13.0, kit::INK, "Timezone, for example America/Sao_Paulo or UTC");
            let row = kit::row(w, col, 6.0);
            let f = kit::input(w, row, "Timezone", 64);
            let zone = w.peek(cal.st.zone).unwrap_or_else(|| "UTC".into());
            w.set_field_text(f, &zone);
            let c = cal.clone();
            let apply = move |w: &mut World| {
                let z = kit::field_text(w, f);
                if !z.is_empty() {
                    w.set(c.st.zone, Arc::from(z));
                    w.set(c.st.error, Arc::from(""));
                }
                w.set(c.st.chooser, Chooser::None);
            };
            let a2 = apply.clone();
            kit::on_submit(w, f, a2);
            named_button(w, row, |_| kit::tr(kit::Tr::Apply).into(), "Use this timezone", apply);
        }
        Chooser::Protein => {
            let c = cal.clone();
            named_button(w, col, |_| "None".into(), "Disconnect Protein Area", move |w| {
                w.set(c.st.area, None);
                w.set(c.st.chooser, Chooser::None);
            });
            let c = cal.clone();
            let list = w.node(col, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0), Visual::NONE);
            w.effect(move |w| {
                for a in w.get(c.env.areas) {
                    let c2 = c.clone();
                    let name = a.name.clone();
                    kit::button(w, list, &name, move |w| {
                        w.set(c2.st.area, Some(a.clone()));
                        w.set(c2.st.chooser, Chooser::None);
                    });
                }
            });
        }
        Chooser::None => {}
    }
    let c = cal.clone();
    named_button(w, col, |_| "×".into(), "Close selector", move |w| w.set(c.st.chooser, Chooser::None));
}
