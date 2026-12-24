//! The date picker of a Record's date fields (C58–C69): a "▦" button beside a start or due date
//! field opens a 360 × 400 month popup above everything it overlaps (a popup of the shared
//! controls, pinned by the Stage below the field or above it without room), with the calendar's
//! header and year and month choosers, the two fields' buttons, the Record's period highlighted,
//! and day buttons that write the edited field.
//!
//! **Changed from the earlier date picker** (PARITY C): a day click writes the field with `World::mutate`, so
//! the date shows at once in the field and in every calendar, saves may overlap and the two
//! "Wait…" refusals go; a refusal brings the old date back, its reason in the popup (C65, C66).
//! The popup and its field form one boundary: no event leaves it (C67 changed). It is not a canvas
//! item (C69). Hosts reach it through the Program (`set_ext`, as the assertion editor, B-45).
//!
//! The backend places a date on the field: a date written to a field that holds a timestamp keeps
//! its local time on the new day (the adapter's rule, DECISIONS B-52).
//!
//! **A day for its host** ([`date_choice`], B-61): the same popup for a field whose Record does not
//! exist yet (Records' creation form): it opens on the day the host gives, gives the day clicked
//! back to the host and closes; nothing is written.

use crate::calendar;
use crate::date::{
    civil_from_days, days_from_civil, days_in_month, iso, month_index, month_of_index, weekday,
};
use crate::kit;
use lince_content::bus::{FieldId, RecordId, Value};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{PopupSide, layer};
use lince_content::world::World;
use lince_controls::{
    look,
    popup::{self, PopupDef},
};
use std::rc::Rc;
use std::sync::Arc;

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const END_BEFORE_START: &str = "End is before start";
pub const START_AFTER_END: &str = "Start is after end";

/// Which date field a picker edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateEnd {
    Start,
    Due,
}

impl DateEnd {
    fn word(self) -> &'static str {
        match self {
            DateEnd::Start => "Start",
            DateEnd::Due => "End",
        }
    }
}

/// What a field holds: a day, nothing, or text that is not a date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Empty,
    Day(i32),
    Invalid,
}

fn held(w: &mut World, record: RecordId, f: Option<FieldId>) -> Held {
    match f.map(|f| w.cell(record, f)) {
        Some(Value::Date(d)) => Held::Day(d),
        Some(Value::None) | None => Held::Empty,
        Some(Value::Text(t)) if t.is_empty() => Held::Empty,
        Some(Value::Text(t)) => {
            crate::date::parse_iso(t.get(..10).unwrap_or("")).map_or(Held::Invalid, Held::Day)
        }
        Some(_) => Held::Invalid,
    }
}

/// The day a host keeps, read when the popup opens and while it shows.
pub type Current = Rc<dyn Fn(&mut World) -> Option<i32>>;
/// What a host does with the day clicked (days since 1970-01-01).
pub type Chosen = Rc<dyn Fn(&mut World, i32)>;

/// What a picker edits: a Record's date fields, or a day its host keeps.
#[derive(Clone)]
enum Target {
    Record {
        record: RecordId,
        start: Option<FieldId>,
        due: Option<FieldId>,
    },
    Host {
        current: Current,
        chosen: Chosen,
    },
}

/// One picker's state, made when it opens.
struct Picker {
    target: Target,
    which: Signal<DateEnd>,
    /// The shown month, as a month index.
    month: Signal<i32>,
    /// "month", "year" or neither (C62's choosers).
    chooser: Signal<Option<bool>>,
    note: Signal<Arc<str>>,
    saving: Signal<bool>,
    today: i32,
    /// A host's day choice closes this popup.
    item: lince_content::vocab::ItemId,
}

impl Picker {
    /// What field `end` holds (a host keeps one day, shown as the start).
    fn held(&self, w: &mut World, end: DateEnd) -> Held {
        match &self.target {
            Target::Record { record, start, due } => held(
                w,
                *record,
                if end == DateEnd::Start { *start } else { *due },
            ),
            Target::Host { current, .. } => match (end, current(w)) {
                (DateEnd::Start, Some(d)) => Held::Day(d),
                _ => Held::Empty,
            },
        }
    }
}

/// A "▦" button opening the picker of `record`'s dates on the `which` field (C58).
pub fn date_button(w: &mut World, parent: NodeIdx, record: RecordId, which: DateEnd) -> NodeIdx {
    let name = match which {
        DateEnd::Start => "Choose start date",
        DateEnd::Due => "Choose due date",
    };
    let b = calendar::named_button(w, parent, |_| "▦".into(), name, move |_| {});
    w.on_click(
        b,
        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, node| {
            open(w, node, record, which)
        })),
    );
    popup::picker_trigger(w, b);
    b
}

/// Opens the picker for control `anchor` (C59, C60): one per Record row; opening it from either
/// field shows that field's month, or the current month.
pub fn open(w: &mut World, anchor: NodeIdx, record: RecordId, which: DateEnd) {
    let (start, due) = (w.schema.id("start_date"), w.schema.id("due_date"));
    show(w, anchor, Target::Record { record, start, due }, which);
}

/// A "▦" button named `name` that opens the month popup on the day `current` gives (else this
/// month) and gives the day clicked to `chosen`, then closes (B-61): the picker of a field whose
/// Record does not exist yet, reached by its host through the Program as [`date_button`] is.
pub fn date_choice(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    current: Current,
    chosen: Chosen,
) -> NodeIdx {
    let b = calendar::named_button(w, parent, |_| "▦".into(), name, move |_| {});
    w.on_click(
        b,
        lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, node| {
            show(
                w,
                node,
                Target::Host {
                    current: current.clone(),
                    chosen: chosen.clone(),
                },
                DateEnd::Start,
            )
        })),
    );
    popup::picker_trigger(w, b);
    b
}

/// Opens the popup of `target` for control `anchor`, on the edited field's month or this one.
fn show(w: &mut World, anchor: NodeIdx, target: Target, which: DateEnd) {
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 86_400) as i32);
    // Own the signals in this popup's scope. Reopening a calendar should
    // not leave a month, chooser and notice behind for the life of Lince.
    let build: lince_content::world::Builder = Rc::new(move |w, item, root| {
        let p = Rc::new(Picker {
            target: target.clone(),
            which: w.signal(which),
            month: w.signal(0),
            chooser: w.signal(None),
            note: w.signal(Arc::from("")),
            saving: w.signal(false),
            today,
            item,
        });
        let shown = w.untrack(|w| match p.held(w, which) {
            Held::Day(d) => d,
            _ => today,
        });
        let (y, m, _) = civil_from_days(shown);
        w.set(p.month, month_index(y, m));
        content(w, item, root, &p);
    });
    popup::picker(
        w,
        anchor,
        PopupDef {
            title: "Calendar".into(),
            size: [360.0, 400.0],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        None,
    );
}

fn content(w: &mut World, item: lince_content::vocab::ItemId, root: NodeIdx, p: &Rc<Picker>) {
    let col = w.node(
        root,
        NodeKind::Scroll,
        look::column_layout()
            .h(Sizing::Fill(1.0))
            .pad(look::CASTLE_PAD)
            .gap(look::CASTLE_GAP)
            .scroll_y(),
        kit::card_visual(),
    );
    w.semantics(
        col,
        Semantics {
            role: Role::Dialog,
            name: Some("Calendar".into()),
            ..Default::default()
        },
    );
    look::block_input(w, col);
    let head = calendar::button_row(w, col);
    let step = |by: i32, p: &Rc<Picker>| {
        let p = p.clone();
        move |w: &mut World| {
            let m = w.peek(p.month).unwrap_or(0);
            let lo = month_index(1, 1);
            let hi = month_index(9999, 12);
            w.set(p.month, (m + by).clamp(lo, hi));
            w.set(p.chooser, None);
        }
    };
    named(w, head, "‹", "Previous year", step(-12, p));
    let p2 = p.clone();
    calendar::named_button(
        w,
        head,
        move |w| {
            civil_from_days(days_from_month(w.get(p2.month)))
                .0
                .to_string()
                .into()
        },
        "Choose year",
        {
            let p3 = p.clone();
            move |w| {
                let c = w.peek(p3.chooser).flatten();
                w.set(
                    p3.chooser,
                    if c == Some(false) { None } else { Some(false) },
                );
            }
        },
    );
    named(w, head, "›", "Next year", step(12, p));
    named(w, head, "‹", "Previous month", step(-1, p));
    let p2 = p.clone();
    calendar::named_button(
        w,
        head,
        move |w| MONTHS[(civil_from_days(days_from_month(w.get(p2.month))).1 - 1) as usize].into(),
        "Choose month",
        {
            let p3 = p.clone();
            move |w| {
                let c = w.peek(p3.chooser).flatten();
                w.set(p3.chooser, if c == Some(true) { None } else { Some(true) });
            }
        },
    );
    named(w, head, "›", "Next month", step(1, p));
    named(w, head, "×", "Close calendar", move |w| {
        popup::close(w, item)
    });
    let fields = calendar::button_row(w, col);
    let ends: &[DateEnd] = if matches!(p.target, Target::Record { .. }) {
        &[DateEnd::Start, DateEnd::Due]
    } else {
        &[]
    };
    for &end in ends {
        let p2 = p.clone();
        let b = calendar::named_button(
            w,
            fields,
            move |w| {
                let shown = match p2.held(w, end) {
                    Held::Day(d) => iso(d),
                    Held::Empty => "yyyy-mm-dd".into(),
                    Held::Invalid => "Invalid date".into(),
                };
                format!("{}: {shown}", end.word()).into()
            },
            &format!("Choose {} date", end.word()),
            {
                let p3 = p.clone();
                move |w| w.set(p3.which, end)
            },
        );
        let p4 = p.clone();
        w.effect(move |w| {
            let on = w.get(p4.which) == end;
            lince_controls::look::set_button_selected(w, b, on);
        });
    }
    let p2 = p.clone();
    look::report(w, col, "Calendar notice", move |w| w.get(p2.note));
    let body = look::column(w, col, look::CASTLE_GAP);
    let p2 = p.clone();
    w.effect(move |w| match w.get(p2.chooser) {
        Some(true) => months(w, body, &p2),
        Some(false) => years(w, body, &p2),
        None => grid(w, body, &p2),
    });
    popup::escape_closes(w, col, Rc::new(move |w: &mut World| popup::close(w, item)));
}

fn days_from_month(m: i32) -> i32 {
    let (y, mo) = month_of_index(m);
    days_from_civil(y, mo, 1)
}

fn named(
    w: &mut World,
    parent: NodeIdx,
    label: &'static str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) {
    calendar::named_button(w, parent, move |_| label.into(), name, f);
}

/// The month chooser (C39).
fn months(w: &mut World, body: NodeIdx, p: &Rc<Picker>) {
    let row = calendar::button_row(w, body);
    for (i, name) in MONTHS.iter().enumerate() {
        let p2 = p.clone();
        named(w, row, name, name, move |w| {
            let (y, _) = month_of_index(w.peek(p2.month).unwrap_or(0));
            w.set(p2.month, month_index(y, i as u32 + 1));
            w.set(p2.chooser, None);
        });
    }
}

/// The year chooser (C40): 12 years from the shown one, within 1–9999.
fn years(w: &mut World, body: NodeIdx, p: &Rc<Picker>) {
    let row = calendar::button_row(w, body);
    let (y0, m) = month_of_index(w.untrack(|w| w.peek(p.month)).unwrap_or(0));
    let first = y0.clamp(1, 9988);
    for y in first..first + 12 {
        let p2 = p.clone();
        let label = y.to_string();
        calendar::named_button(
            w,
            row,
            move |_| label.as_str().into(),
            &y.to_string(),
            move |w| {
                w.set(p2.month, month_index(y, m));
                w.set(p2.chooser, None);
            },
        );
    }
}

/// The month (C62, C64): weekdays, then 6 weeks of day buttons; the Record's period highlighted.
fn grid(w: &mut World, body: NodeIdx, p: &Rc<Picker>) {
    let days = kit::row(w, body, 0.0);
    for d in WEEKDAYS {
        w.label(
            days,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            kit::text(kit::STATUS, kit::INK),
            d,
        );
    }
    let month = w.get(p.month);
    let first = days_from_month(month);
    let (y, m) = month_of_index(month);
    let n = days_in_month(y, m) as i32;
    let lead = weekday(first) as i32;
    let (start, due) = (p.held(w, DateEnd::Start), p.held(w, DateEnd::Due));
    let (lo, hi) = match (start, due) {
        (Held::Day(a), Held::Day(b)) => (a, b),
        (Held::Day(a), _) => (a, a),
        (_, Held::Day(b)) => (b, b),
        _ => (i32::MAX, i32::MIN),
    };
    for week in 0..6 {
        let line = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .min_h(look::BUTTON_MIN_H)
                .align(Align::Start, Align::Stretch),
            Visual::NONE,
        );
        for wd in 0..7 {
            let i = week * 7 + wd - lead;
            let inside = i >= 0 && i < n && (lo..=hi).contains(&(first + i));
            let cell = w.node(
                line,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual {
                    fill: if inside { kit::SELECTED } else { 0 },
                    border: 1.0,
                    border_colour: calendar::SAND_BORDER,
                    ..Visual::NONE
                },
            );
            if i < 0 || i >= n {
                continue;
            }
            let d = first + i;
            let mark = if d == p.today {
                format!("{} •", i + 1)
            } else {
                (i + 1).to_string()
            };
            let p2 = p.clone();
            let b = w.node(
                cell,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .min_h(look::BUTTON_MIN_H)
                    .align(Align::Centre, Align::Centre),
                look::option_visual(inside),
            );
            w.label(
                b,
                LayoutStyle::default(),
                kit::text(look::BODY, kit::INK),
                &mark,
            );
            lince_controls::look::make_button(
                w,
                b,
                Some(format!("Select {}", iso(d)).into()),
                move |w| choose(w, &p2, d),
            );
            look::set_button_selected(w, b, inside);
            let saving = p.saving;
            w.effect(move |w| {
                let pending = w.get(saving);
                if let Some(sem) = w.rows.semantics.get_mut(&b) {
                    sem.disabled = pending;
                    w.sem_dirty.insert(b);
                }
            });
        }
    }
}

/// A day click (C65, C66 changed): the edited field takes the day at once; a start after the end
/// or an end before the start is refused, in the popup.
fn choose(w: &mut World, p: &Rc<Picker>, d: i32) {
    let (record, start, due) = match &p.target {
        Target::Record { record, start, due } => (*record, *start, *due),
        Target::Host { chosen, .. } => {
            let chosen = chosen.clone();
            popup::close(w, p.item);
            return chosen(w, d);
        }
    };
    if w.peek(p.saving) != Some(false) {
        return;
    }
    let which = w.peek(p.which).unwrap_or(DateEnd::Start);
    let (this, other) = match which {
        DateEnd::Start => (start, due),
        DateEnd::Due => (due, start),
    };
    let Some(f) = this else { return };
    let other_day = match w.untrack(|w| held(w, record, other)) {
        Held::Day(x) => Some(x),
        _ => None,
    };
    match (which, other_day) {
        (DateEnd::Start, Some(end)) if d > end => return w.set(p.note, Arc::from(START_AFTER_END)),
        (DateEnd::Due, Some(start)) if d < start => {
            return w.set(p.note, Arc::from(END_BEFORE_START));
        }
        _ => {}
    }
    w.set(p.saving, true);
    w.set(p.note, Arc::from(look::tr(look::Tr::Saving)));
    let id = w.mutate(record, f, Value::Date(d));
    let note = p.note;
    let saving = p.saving;
    w.on_receipt(id, move |w, result| {
        if w.peek(saving).is_none() {
            return;
        }
        w.set(saving, false);
        let message = match result {
            Ok(()) => format!("Saved {} {}", which.word(), iso(d)),
            Err(e) => format!("Could not save {}. {e}", which.word()),
        };
        w.set(note, message.into());
    });
}
