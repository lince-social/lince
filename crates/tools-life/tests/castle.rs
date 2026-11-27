//! The Time Castle on the stage double (parity TC): its query and window, the face's layers and
//! what moves each second, the upcoming list, selection, completion, the controls.

mod common;

use common::{pass, receipt, row, setup, snapshot, FakeClock, T0};
use lince_content::bus::{Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use lince_tools_life::castle::{CastleDef, RECORD_SELECTED};
use lince_tools_life::civil::{HOUR, MINUTE};
use lince_tools_life::queries::{parse, LifeQuery};
use lince_tools_life::{Kind, Life};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SUB: u32 = 70;
const TIMER: u32 = 71;

fn place(d: &mut StageDouble, life: &Life, def: CastleDef) {
    d.w().add_item(1, "Time Castle", life.builder(Kind::TimeCastle(def)));
    d.place(1, [0.0, 0.0], [420.0, 420.0], Lod::Live);
    d.pump();
    d.attach();
}

fn castle() -> (StageDouble, Life, FakeClock) {
    let (mut d, life, clock) = setup();
    place(&mut d, &life, CastleDef::new(SUB, TIMER, "UTC"));
    (d, life, clock)
}

/// A timed entry of Record `record + 1000`, from `from` to `until` minutes after 10:00.
fn entry(key: u64, title: &str, from: i64, until: Option<i64>) -> Row {
    let mut v = vec![
        ("head", Value::Text(title.into())),
        ("origin", Value::Text("manual".into())),
        ("schedule_category", Value::Text("timed".into())),
        ("from_ms", Value::Int(T0 + from * MINUTE)),
        ("source_record", Value::Ids(Arc::from(vec![key + 1000]))),
        ("quantity", Value::Int(-1)),
    ];
    if let Some(u) = until {
        v.push(("until_ms", Value::Int(T0 + u * MINUTE)));
    }
    row(key, &v)
}

fn status(key: u64, code: &str) -> Row {
    row(key, &[("origin", Value::Text("status".into())), ("schedule_status", Value::Text(code.into()))])
}

fn last_query(d: &StageDouble) -> Option<LifeQuery> {
    d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Subscribe { sub: SUB, query, .. } => parse(query),
        _ => None,
    })
}

fn texts(d: &mut StageDouble, role: Role) -> Vec<String> {
    d.attach();
    let mut v: Vec<String> = Vec::new();
    for (n, s) in d.c.w.rows.semantics.iter() {
        if s.role == role
            && d.c.w.rows.is_live(*n)
            && let Some(t) = d.c.w.text_of(*n)
        {
            v.push(t.to_string());
        }
    }
    v
}

fn the_day(d: &mut StageDouble) {
    // 09:50–10:05 runs; 10:20–10:30 is ahead; 11:30–12:00 is beyond the aperture; a status row.
    snapshot(d, SUB, 1, vec![entry(1, "Stand-up", -10, Some(5)), entry(2, "Review", 20, Some(30)), entry(3, "Lunch", 90, Some(120)), status(9, "ready")]);
    d.pump();
}

fn lines(d: &StageDouble) -> usize {
    d.prims(1).iter().filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Line as u32).count()
}

#[test]
fn the_query_covers_the_past_aperture_and_the_next_with_five_minute_slack() {
    let (mut d, _life, clock) = castle();
    // TC18: from one aperture back (past tasks on), rounded down to five minutes, to the aperture
    // ahead and the slide's slack.
    assert_eq!(last_query(&d), Some(LifeQuery::Schedule { from_ms: T0 - HOUR, until_ms: T0 + HOUR + 10 * MINUTE, zone: "UTC".into(), order: "".into(), source: "".into() }));
    the_day(&mut d);
    // TC29 changed: five minutes on, the window slides and the entries stay while it loads.
    let n0 = d.c.w.store.out.len();
    pass(&mut d, &clock, 5 * MINUTE);
    assert_eq!(last_query(&d).map(|q| match q { LifeQuery::Schedule { from_ms, .. } => from_ms, _ => 0 }), Some(T0 - HOUR + 5 * MINUTE));
    assert!(d.c.w.store.out.len() > n0, "the new window was asked for");
    let up = texts(&mut d, Role::ListItem);
    assert!(up.iter().any(|t| t.contains("Review")), "the entries stay while the new window loads: {up:?}");
}

#[test]
fn bands_the_hand_and_the_upcoming_list_follow_the_rows() {
    let (mut d, _life, _clock) = castle();
    let empty = lines(&d);
    // The dial alone: two circles of 3° steps and 60 ticks, the hand, and the skull of the
    // memento mori (78 strokes).
    assert_eq!(empty, 2 * 121 + 60 + 1 + 78, "{empty}");
    the_day(&mut d);
    // TC32: Review's arc (10 minutes, 60°) ahead; Stand-up's from now to 10:05 at the seam.
    assert!(lines(&d) > empty + 20, "{} lines", lines(&d));
    // TC49: what runs now, then what starts within the aperture, with the time left.
    let up = texts(&mut d, Role::Label);
    assert!(up.iter().any(|t| t == "09:50 – 10:05 · 5m 00s"), "{up:?}");
    assert!(up.iter().any(|t| t == "10:20 – 10:30 · 20m 00s"), "{up:?}");
    assert!(!up.iter().any(|t| t.starts_with("11:30")), "beyond the aperture: not listed");
    // TC8, TC91.
    assert!(up.iter().any(|t| t == "10:00"), "the digital time: {up:?}");
    assert!(up.iter().any(|t| t == "Future simulation ready"), "{up:?}");
    // A screen reader hears the bands (the face is drawn).
    let said = d.c.w.rows.semantics.iter().filter(|(n, _)| d.c.w.rows.is_live(**n)).map(|(_, s)| s).filter_map(|s| s.name.clone()).find(|n| n.contains("scheduled")).expect("the face is described");
    assert_eq!(&*said, "2 scheduled; Stand-up 09:50 – 10:05; Review 10:20 – 10:30");
}

#[test]
fn a_tick_costs_the_countdowns_and_nothing_else() {
    let (mut d, life, clock) = castle();
    the_day(&mut d);
    let before = lines(&d);
    let r0 = d.c.w.rt.stats.runs;
    pass(&mut d, &clock, 1000);
    let runs = d.c.w.rt.stats.runs - r0;
    let up = texts(&mut d, Role::Label);
    assert!(up.iter().any(|t| t == "09:50 – 10:05 · 4m 59s"), "{up:?}");
    assert!(runs <= 8, "one tick re-ran {runs} computations: the moments' memos and the two countdowns");
    assert_eq!(lines(&d), before, "the face is not redrawn by a tick");
    assert_eq!(life.clock().ticks(), 1);
    // Released (too small to read or hidden, after Content's 2 s grace), the clock stops: nothing
    // runs.
    d.demand(1, Lod::Summary);
    d.w().release_item(1);
    d.pump();
    pass(&mut d, &clock, 3000);
    pass(&mut d, &clock, 3000);
    assert!(!life.clock().armed(), "nothing shows the time: no timer");
}

#[test]
fn a_press_near_a_band_selects_its_record_and_emits_record_selected() {
    let (mut d, _life, _clock) = castle();
    the_day(&mut d);
    let heard: Rc<RefCell<Vec<u64>>> = Rc::default();
    let h2 = heard.clone();
    let name = d.w().rt.event_name(RECORD_SELECTED);
    d.w().listen(name, move |_, m| h2.borrow_mut().extend(m.payload.downcast_ref::<u64>().copied()));
    // Review at 10:25, 150° round the dial, in the first lane (radius 168 + 6).
    let a = 150f64.to_radians();
    let p = [210.0 + 174.0 * a.sin() as f32, 210.0 - 174.0 * a.cos() as f32];
    assert!(d.click_at([p[0] + 3.0, p[1] + 3.0]), "the press reached the clock");
    d.pump();
    assert_eq!(*heard.borrow(), [1002], "TC57–TC58");
    // A press far from any band selects nothing.
    d.click_at([20.0, 20.0]);
    d.pump();
    assert_eq!(heard.borrow().len(), 1);
}

#[test]
fn space_completes_the_active_entry_at_once_and_a_refusal_brings_it_back() {
    let (mut d, _life, _clock) = castle();
    the_day(&mut d);
    d.click_at([20.0, 20.0]);
    d.pump();
    d.press(keysym::SPACE);
    d.pump();
    // TC54 changed: Stand-up (the active row) leaves at once.
    let id = d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Mutate { id, record: 1001, value: Value::Int(0), .. } => Some(*id),
        _ => None,
    });
    let id = id.expect("its Record's quantity 0 was sent");
    let up = texts(&mut d, Role::Label);
    assert!(!up.iter().any(|t| t.starts_with("09:50")), "hidden at once: {up:?}");
    receipt(&mut d, 2, id, Some("Wait for pending edits to sync"));
    d.pump();
    let up = texts(&mut d, Role::Label);
    assert!(up.iter().any(|t| t.starts_with("09:50")), "back after the refusal: {up:?}");
    assert!(up.iter().any(|t| t == "Wait for pending edits to sync"), "with its reason");
}

#[test]
fn the_controls_validate_and_apply_settings() {
    let (mut d, life, _clock) = castle();
    the_day(&mut d);
    d.click(Role::Button, "Memento mori. Clock controls").unwrap();
    d.pump();
    d.attach();
    assert!(d.find(Role::Tab, "Clock").is_some(), "TC66: the tabs");
    let ap = d.find(Role::TextInput, "Aperture (minutes)").expect("the aperture field");
    d.w().set_field_text(ap, "0");
    d.click(Role::Button, "Apply settings").unwrap();
    d.pump();
    assert!(texts(&mut d, Role::Label).iter().any(|t| t == "Enter positive minutes within 366 days"));
    d.w().set_field_text(ap, "120");
    d.click(Role::Button, "Apply settings").unwrap();
    d.pump();
    assert!(texts(&mut d, Role::Label).iter().any(|t| t == "Clock settings saved"));
    assert_eq!(life.castle_settings(&d.c.w, 1).map(|s| s.aperture_ms), Some(2 * HOUR), "TC71, TC94");
    // The mode applies at once and is saved (TC72).
    d.click(Role::Button, "Untwist").unwrap();
    d.pump();
    assert_eq!(life.castle_settings(&d.c.w, 1).map(|s| s.mode), Some(lince_tools_life::castle::geometry::Mode::Straight));
    // Escape closes the controls (TC56).
    d.press(keysym::ESCAPE);
    d.pump();
    d.attach();
    assert!(d.find(Role::Tab, "Clock").is_none());
}

#[test]
fn the_standalone_stopwatch_runs_and_is_saved() {
    let (mut d, life, clock) = castle();
    d.click(Role::Button, "Memento mori. Clock controls").unwrap();
    d.pump();
    d.attach();
    d.click(Role::Tab, "Stopwatch").unwrap();
    d.pump();
    d.attach();
    let all = texts(&mut d, Role::Label);
    assert!(all.iter().any(|t| t == "Standalone stopwatch"), "WT7: {all:?}");
    assert!(all.iter().any(|t| t == "Total 00:00:00"), "{all:?}");
    d.click(Role::Button, "Start").unwrap();
    d.pump();
    pass(&mut d, &clock, 3000);
    let all = texts(&mut d, Role::Label);
    assert!(all.iter().any(|t| t == "Total 00:00:03"), "WT4–WT5: {all:?}");
    d.click(Role::Button, "Start").unwrap();
    d.pump();
    let saved = life.castle_settings(&d.c.w, 1).expect("settings").timer;
    assert_eq!(saved.logs.len(), 1, "WT8");
    assert!(saved.logs[0].end.is_some(), "paused: the interval is closed");
    assert!(texts(&mut d, Role::Label).iter().any(|t| t == "Saved locally"));
}
