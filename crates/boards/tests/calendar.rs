//! The calendar (C1–C80) through the stage double and the test protocol. Its rows are fed as the
//! backend's answer to its date-range query.

mod common;

use common::{patch, row, snapshot};
use lince_boards::calendar::{AreaRef, CalendarDef, DATE_SELECTED, END_BEFORE_START};
use lince_boards::date::days_from_civil;
use lince_boards::{Boards, Kind};
use lince_content::bus::{Body, Envelope, Request, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_wire::{Mods, NodeRef, PointerKind, PointerSource, UiEvent};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SUB: u32 = 80;

fn nov(d: u32) -> i32 {
    days_from_civil(2026, 11, d)
}

fn tasks() -> AreaRef {
    AreaRef {
        name: "Tasks".into(),
        query: "tasks".into(),
    }
}

fn place(d: &mut StageDouble, b: &Boards, area: Option<AreaRef>) {
    b.set_today(d.w(), nov(24));
    b.set_areas(d.w(), vec![tasks()]);
    let mut def = CalendarDef::new(SUB);
    def.area = area;
    d.w()
        .add_item(1, "Calendar", b.builder(Kind::Calendar(def)));
    d.place(1, [0.0, 0.0], [840.0, 680.0], Lod::Live);
    d.pump();
    d.attach();
}

fn subscribed_to(d: &StageDouble, q: &str) -> bool {
    d.c.w
        .store
        .out
        .iter()
        .any(|r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == q))
}

/// The text a control shows (the month and year buttons keep their names).
fn shows(d: &StageDouble, name: &str) -> String {
    d.find(Role::Button, name)
        .and_then(|n| d.c.w.text_of(n))
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn count(d: &StageDouble, role: Role, name: &str) -> usize {
    d.c.access
        .as_ref()
        .map_or(0, |a| a.find_all(role, name).len())
}

fn dated(r: u64, head: &str, start: Option<i32>, due: Option<i32>) -> lince_content::bus::Row {
    let mut v = vec![("head", Value::Text(head.into()))];
    if let Some(s) = start {
        v.push(("start_date", Value::Date(s)));
    }
    if let Some(s) = due {
        v.push(("due_date", Value::Date(s)));
    }
    row(r, &v)
}

#[test]
fn a_month_of_42_cells_with_todays_mark_and_the_header() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, None);
    for n in [
        "Previous year",
        "Choose year",
        "Next year",
        "Previous month",
        "Choose month",
        "Next month",
    ] {
        d.wait(Wait::Visible(Role::Button, n.into()), 3).unwrap();
    }
    assert_eq!(
        (shows(&d, "Choose month"), shows(&d, "Choose year")),
        ("November".into(), "2026".into())
    );
    d.wait(Wait::Visible(Role::Label, "Mon".into()), 3).unwrap();
    let days = (1..=30)
        .filter(|k| {
            d.find(Role::Button, &format!("Select 2026-11-{k:02}"))
                .is_some()
        })
        .count();
    assert_eq!(days, 30);
    let first = d
        .node_rect(d.find(Role::Button, "Select 2026-11-01").unwrap())
        .unwrap();
    let second = d
        .node_rect(d.find(Role::Button, "Select 2026-11-02").unwrap())
        .unwrap();
    assert!(
        second[1] > first[1] + 10.0,
        "the 1st is a Sunday: the 2nd starts the next row"
    );
    d.wait(Wait::Visible(Role::Button, "Select 2026-11-24".into()), 3)
        .unwrap();
    let today = d.find(Role::Button, "Select 2026-11-24").unwrap();
    assert_eq!(d.c.w.text_of(today).as_deref(), Some("24 •"));
    assert_eq!(d.readable(today).verdict, Ok(()));
    assert!(
        !d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Subscribe { sub: SUB, .. }))
    );
    d.wait(Wait::Absent(Role::Label, "status".into()), 3)
        .unwrap();
    b.set_today(d.w(), nov(25));
    d.pump();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Select 2026-11-25").unwrap())
            .as_deref(),
        Some("25 •")
    );
}

#[test]
fn records_sit_on_their_days_and_a_date_change_moves_one_entry() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, Some(tasks()));
    assert!(subscribed_to(
        &d,
        "calendar from 2026-11-01 until 2026-12-01 in UTC: tasks"
    ));
    let projected = row(
        4,
        &[
            ("head", Value::Text("Report".into())),
            ("start_date", Value::Date(nov(12))),
            ("due_date", Value::Date(nov(12))),
            ("origin", Value::Text("projection".into())),
            ("amount", Value::Text("2".into())),
            ("source_record", Value::Ids(Arc::from(vec![1u64]))),
        ],
    );
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            dated(1, "Buy milk", Some(nov(4)), Some(nov(5))),
            dated(2, "Call", None, Some(nov(10))),
            dated(3, "Undated", None, None),
            projected,
        ],
    );
    d.pump();
    assert_eq!(count(&d, Role::Button, "Buy milk"), 2);
    assert_eq!(count(&d, Role::Button, "Call"), 1);
    assert_eq!(
        count(&d, Role::Button, "Undated"),
        0,
        "no date: not drawn (C17)"
    );
    d.wait(
        Wait::Visible(Role::Button, "Report · 2 projected".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Live · 4 Records · UTC".into(),
        ),
        3,
    )
    .unwrap();
    patch(&mut d, SUB, 1, 4, 2, "due_date", Value::Date(nov(11)));
    let runs = common::runs(&mut d);
    let call = d.find(Role::Button, "Call").unwrap();
    let eleventh = d
        .node_rect(d.find(Role::List, "Entries of 2026-11-11").unwrap())
        .unwrap();
    let r = d.node_rect(call).unwrap();
    assert!(
        r[0] + 1.0 >= eleventh[0] && r[0] < eleventh[0] + eleventh[2] && r[1] + 1.0 >= eleventh[1],
        "Call is in the 11th's cell: {r:?} in {eleventh:?}"
    );
    assert!(
        runs <= 10,
        "a date change ran {runs} computations: the day map, the two cells' entries, and their rows"
    );
}

#[test]
fn entries_open_their_record_and_projections_their_source() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, Some(tasks()));
    let opened: Rc<RefCell<Vec<u64>>> = Rc::default();
    let o2 = opened.clone();
    let name = d.w().rt.event_name("open-record");
    d.w().listen(name, move |_, m| {
        o2.borrow_mut()
            .extend(m.payload.downcast_ref::<u64>().copied())
    });
    let projected = row(
        4,
        &[
            ("head", Value::Text("Report".into())),
            ("due_date", Value::Date(nov(12))),
            ("origin", Value::Text("projection".into())),
            ("amount", Value::Text("2".into())),
            ("source_record", Value::Ids(Arc::from(vec![9u64]))),
        ],
    );
    snapshot(
        &mut d,
        SUB,
        1,
        vec![dated(2, "Call", None, Some(nov(10))), projected],
    );
    d.pump();
    d.click(Role::Button, "Call").unwrap();
    d.click(Role::Button, "Report · 2 projected").unwrap();
    assert_eq!(*opened.borrow(), [2, 9]);
}

#[test]
fn navigating_moves_the_range_and_stops_at_the_ends() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, Some(tasks()));
    d.click(Role::Button, "Next month").unwrap();
    assert_eq!(shows(&d, "Choose month"), "December");
    assert!(subscribed_to(
        &d,
        "calendar from 2026-12-01 until 2027-01-01 in UTC: tasks"
    ));
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Unsubscribe { sub: SUB })),
        "the older range is cancelled"
    );
    d.click(Role::Button, "Previous year").unwrap();
    assert_eq!(shows(&d, "Choose year"), "2025");
    d.click(Role::Button, "Choose month").unwrap();
    d.wait(Wait::Visible(Role::Button, "March".into()), 3)
        .unwrap();
    assert!(
        d.find(Role::Button, "Select 2025-12-01").is_none(),
        "the chooser replaces the grid (C11)"
    );
    d.click(Role::Button, "March").unwrap();
    d.wait(Wait::Visible(Role::Button, "Select 2025-03-31".into()), 3)
        .unwrap();
    d.click(Role::Button, "Choose year").unwrap();
    d.wait(Wait::Visible(Role::Button, "2036".into()), 3)
        .unwrap();
    d.click(Role::Button, "Later years").unwrap();
    d.click(Role::Button, "2040").unwrap();
    d.wait(Wait::Visible(Role::Button, "Select 2040-03-01".into()), 3)
        .unwrap();
    let item = b.calendar(d.w(), 1, &CalendarDef::new(SUB));
    d.w()
        .set(item.month, lince_boards::date::month_index(9999, 5));
    d.pump();
    d.click(Role::Button, "Next year").unwrap();
    assert_eq!(
        (shows(&d, "Choose month"), shows(&d, "Choose year")),
        ("December".into(), "9999".into())
    );
}

#[test]
fn the_wheel_moves_by_months_and_fine_steps_add_up() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, None);
    let month = d.find(Role::Group, "Month").unwrap();
    let generation = d.c.w.rows.ver[month as usize];
    let wheel = |d: &mut StageDouble, steps: f32| {
        d.send(UiEvent::Pointer {
            seq: 900,
            source: PointerSource::Mouse,
            item: 1,
            node: NodeRef(month),
            bind_gen: generation,
            kind: PointerKind::Wheel {
                delta: [0.0, steps * 24.0],
                steps: [0.0, steps],
            },
            local: [400.0, 400.0],
            mods: Mods(0),
            pen: None,
            time: 0,
        });
        d.pump();
    };
    wheel(&mut d, 1.0);
    assert_eq!(shows(&d, "Choose month"), "December");
    wheel(&mut d, 0.4);
    wheel(&mut d, 0.4);
    assert_eq!(
        shows(&d, "Choose month"),
        "December",
        "0.8 of a step: not yet"
    );
    wheel(&mut d, 0.4);
    assert_eq!(shows(&d, "Choose month"), "January");
    wheel(&mut d, -30.0);
    assert_eq!(
        (shows(&d, "Choose month"), shows(&d, "Choose year")),
        ("January".into(), "2026".into()),
        "at most 12 months per event"
    );
}

#[test]
fn day_clicks_choose_the_period_and_emit_date_selected() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, None);
    let heard: Rc<RefCell<Vec<String>>> = Rc::default();
    let h2 = heard.clone();
    let name = d.w().rt.event_name(DATE_SELECTED);
    d.w().listen(name, move |_, m| {
        h2.borrow_mut()
            .extend(m.payload.downcast_ref::<Arc<str>>().map(|s| s.to_string()))
    });
    d.click(Role::Button, "Select 2026-11-10").unwrap();
    d.wait(Wait::Visible(Role::Button, "Select Start date".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Select Start date").unwrap())
            .as_deref(),
        Some("Start: 2026-11-10")
    );
    d.click(Role::Button, "Select End date").unwrap();
    d.click(Role::Button, "Select 2026-11-05").unwrap();
    d.wait(
        Wait::Value(Role::Label, "error".into(), END_BEFORE_START.into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Select 2026-11-20").unwrap();
    d.wait(Wait::Absent(Role::Label, "error".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Select End date").unwrap())
            .as_deref(),
        Some("End: 2026-11-20")
    );
    d.click(Role::Button, "Select 2026-11-20").unwrap();
    assert_eq!(*heard.borrow(), ["2026-11-10", "2026-11-20", "2026-11-20"]);
    d.click(Role::Button, "Clear selected period").unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Select Start date").unwrap())
            .as_deref(),
        Some("Start: yyyy-mm-dd")
    );
    let st = b.calendar(d.w(), 1, &CalendarDef::new(SUB));
    assert_eq!(st.saved(&d.c.w, SUB).end, None);
}

#[test]
fn a_refused_zone_returns_to_the_last_one_and_the_area_can_be_unlinked() {
    let (mut d, b) = common::setup();
    place(&mut d, &b, Some(tasks()));
    snapshot(&mut d, SUB, 1, vec![]);
    d.pump();
    d.click(Role::Button, "Choose the timezone for projected dates")
        .unwrap();
    d.click(Role::TextInput, "Timezone").unwrap();
    let f = d.find(Role::TextInput, "Timezone").unwrap();
    d.w().set_field_text(f, "");
    d.text("utc");
    d.click(Role::Button, "Use this timezone").unwrap();
    assert!(subscribed_to(
        &d,
        "calendar from 2026-11-01 until 2026-12-01 in utc: tasks"
    ));
    d.c.bus.push_back(Envelope {
        stamp: 9,
        body: Body::Closed {
            sub: SUB,
            reason: "unknown Calendar timezone".into(),
        },
    });
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "error".into(),
            "unknown Calendar timezone".into(),
        ),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(
            Role::Button,
            "Choose the timezone for projected dates".into(),
        ),
        3,
    )
    .unwrap();
    assert_eq!(
        d.c.w
            .text_of(
                d.find(Role::Button, "Choose the timezone for projected dates")
                    .unwrap()
            )
            .as_deref(),
        Some("UTC")
    );
    d.click(Role::Button, "Choose a Protein Spawn Area")
        .unwrap();
    d.click(Role::Button, "Disconnect Protein Area").unwrap();
    d.wait(Wait::Absent(Role::Label, "status".into()), 3)
        .unwrap();
    d.click(Role::Button, "Choose a Protein Spawn Area")
        .unwrap();
    d.click(Role::Button, "Tasks").unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Connecting · 0 Records · UTC".into(),
        ),
        3,
    )
    .unwrap();
    b.set_areas(d.w(), Vec::new());
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Protein Area unavailable".into(),
        ),
        3,
    )
    .unwrap();
}
