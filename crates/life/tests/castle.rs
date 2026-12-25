mod common;

use common::{FakeClock, T0, mono_ns, ops, pass, receipt, row, setup, snapshot};
use lince_content::bus::{ListOp, Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::place::{Arrangement, CardPoint};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use lince_life::castle::geometry::Cursor;
use lince_life::castle::{Cards, CastleDef, RECORD_SELECTED};
use lince_life::civil::{HOUR, MINUTE};
use lince_life::queries::{LifeQuery, parse};
use lince_life::{Kind, Life};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SUB: u32 = 70;
const TIMER: u32 = 71;

fn place(d: &mut StageDouble, life: &Life, def: CastleDef) {
    d.w()
        .add_item(1, "Time Castle", life.builder(Kind::TimeCastle(def)));
    d.place(1, [0.0, 0.0], [420.0, 420.0], Lod::Live);
    d.pump();
    d.attach();
}

fn fixed() -> (StageDouble, Life, FakeClock) {
    let (mut d, life, clock) = setup();
    place(
        &mut d,
        &life,
        CastleDef {
            cursor: Cursor::Fixed,
            ..CastleDef::new(SUB, TIMER, "UTC")
        },
    );
    (d, life, clock)
}

fn castle() -> (StageDouble, Life, FakeClock) {
    let (mut d, life, clock) = setup();
    place(&mut d, &life, CastleDef::new(SUB, TIMER, "UTC"));
    (d, life, clock)
}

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
    row(
        key,
        &[
            ("origin", Value::Text("status".into())),
            ("schedule_status", Value::Text(code.into())),
        ],
    )
}

fn last_query(d: &StageDouble) -> Option<LifeQuery> {
    d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Subscribe {
            sub: SUB, query, ..
        } => parse(query),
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
    snapshot(
        d,
        SUB,
        1,
        vec![
            entry(1, "Stand-up", -10, Some(5)),
            entry(2, "Review", 20, Some(30)),
            entry(3, "Lunch", 90, Some(120)),
            status(9, "ready"),
        ],
    );
    d.pump();
}

fn lines(d: &StageDouble) -> usize {
    d.prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Line as u32)
        .count()
}

#[test]
fn the_query_covers_the_past_aperture_and_the_next_with_five_minute_slack() {
    let (mut d, _life, clock) = castle();
    assert_eq!(
        last_query(&d),
        Some(LifeQuery::Schedule {
            from_ms: T0 - HOUR,
            until_ms: T0 + HOUR + 10 * MINUTE,
            zone: "UTC".into(),
            organ: "".into(),
            order: "".into(),
            source: "".into()
        })
    );
    the_day(&mut d);
    let n0 = d.c.w.store.out.len();
    pass(&mut d, &clock, 5 * MINUTE);
    assert_eq!(
        last_query(&d).map(|q| match q {
            LifeQuery::Schedule { from_ms, .. } => from_ms,
            _ => 0,
        }),
        Some(T0 - HOUR + 5 * MINUTE)
    );
    assert!(d.c.w.store.out.len() > n0, "the new window was asked for");
    let up = texts(&mut d, Role::ListItem);
    assert!(
        up.iter().any(|t| t.contains("Review")),
        "the entries stay while the new window loads: {up:?}"
    );
}

#[test]
fn bands_the_hand_and_the_upcoming_list_follow_the_rows() {
    let (mut d, _life, _clock) = castle();
    let empty = lines(&d);
    assert_eq!(empty, 2 * 121 + 60 + 1 + 106, "{empty}");
    the_day(&mut d);
    assert!(lines(&d) > empty + 20, "{} lines", lines(&d));
    let up = texts(&mut d, Role::Label);
    assert!(up.iter().any(|t| t == "09:50 – 10:05 · 5m 00s"), "{up:?}");
    assert!(up.iter().any(|t| t == "10:20 – 10:30 · 20m 00s"), "{up:?}");
    assert!(
        !up.iter().any(|t| t.starts_with("11:30")),
        "beyond the aperture: not listed"
    );
    assert!(up.iter().any(|t| t == "10:00"), "the digital time: {up:?}");
    assert!(up.iter().any(|t| t == "Future simulation ready"), "{up:?}");
    let said =
        d.c.w
            .rows
            .semantics
            .iter()
            .filter(|(n, _)| d.c.w.rows.is_live(**n))
            .map(|(_, s)| s)
            .filter_map(|s| s.name.clone())
            .find(|n| n.contains("scheduled"))
            .expect("the face is described");
    assert_eq!(
        &*said,
        "2 scheduled; Stand-up 09:50 – 10:05; Review 10:20 – 10:30"
    );
}

#[test]
fn the_time_upcoming_list_and_memento_share_the_face_centre_after_loading() {
    let (mut d, _life, _clock) = castle();
    let controls = "Memento mori. Clock controls";
    assert!(d.find(Role::Button, controls).is_some());
    the_day(&mut d);
    for _ in 0..2 {
        d.attach();
        let rect = |role, name| d.node_rect(d.find(role, name).unwrap()).unwrap();
        let time = rect(Role::Label, "time");
        let upcoming = rect(Role::List, "upcoming");
        let skull = rect(Role::Button, controls);
        for [x, _, width, _] in [time, upcoming, skull] {
            assert!((x + width * 0.5 - 210.0).abs() < 1.0);
        }
        assert!(time[1] + time[3] < upcoming[1]);
        assert!(upcoming[1] + upcoming[3] < skull[1]);
        assert!((0.5 * (time[1] + skull[1] + skull[3]) - 210.0).abs() < 1.0);
        d.click(Role::Button, controls).unwrap();
        d.pump();
        d.attach();
        d.click(Role::Button, "Hide clock controls").unwrap();
        d.pump();
    }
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
    assert!(
        runs <= 8,
        "one tick re-ran {runs} computations: the moments' memos and the two countdowns"
    );
    assert_eq!(lines(&d), before, "the face is not redrawn by a tick");
    assert_eq!(life.clock().ticks(), 1);
    d.demand(1, Lod::Summary);
    d.w().release_item(1);
    d.pump();
    pass(&mut d, &clock, 3000);
    pass(&mut d, &clock, 3000);
    assert!(!life.clock().armed(), "nothing shows the time: no timer");
}

type Told = (u32, ([f32; 2], f64, u64, f32, bool), u32);

fn spins(d: &StageDouble) -> Vec<Told> {
    let mut v: Vec<Told> = d.items[&1]
        .nodes
        .iter()
        .filter_map(|(slot, n)| n.spin.map(|s| (*slot, s, n.spins_told)))
        .collect();
    v.sort_by_key(|t| t.0);
    v
}

fn heard(d: &mut StageDouble) -> Rc<RefCell<Vec<u64>>> {
    let heard: Rc<RefCell<Vec<u64>>> = Rc::default();
    let h2 = heard.clone();
    let name = d.w().rt.event_name(RECORD_SELECTED);
    d.w().listen(name, move |_, m| {
        h2.borrow_mut()
            .extend(m.payload.downcast_ref::<u64>().copied())
    });
    heard
}

fn at(degrees: f64, radius: f32) -> [f32; 2] {
    let a = degrees.to_radians();
    [
        210.0 + radius * a.sin() as f32,
        210.0 - radius * a.cos() as f32,
    ]
}

#[test]
fn a_running_band_stays_drawn_while_the_hand_moves() {
    let (mut d, _life, clock) = castle();
    the_day(&mut d);
    let before = lines(&d);
    for _ in 0..6 {
        pass(&mut d, &clock, 1000);
    }
    assert!(
        lines(&d) + 1 >= before,
        "{} lines, {before} before",
        lines(&d)
    );
    let heard = heard(&mut d);
    assert!(d.click_at(at(12.0, 174.0)));
    d.pump();
    assert_eq!(*heard.borrow(), [1001]);
}

#[test]
fn a_fixed_cursors_dial_is_turned_by_the_stage_and_never_drawn_again_for_the_time() {
    let (mut d, _life, clock) = fixed();
    the_day(&mut d);
    let told = spins(&d);
    let dials: Vec<&Told> = told.iter().filter(|t| !t.1.4).collect();
    assert_eq!(dials.len(), 1, "{told:?}");
    let (_, (pivot, rate, epoch, radius, _), _) = *dials[0];
    assert_eq!(pivot, [210.0, 210.0]);
    assert!(
        (rate + std::f64::consts::TAU / 3600.0).abs() < 1e-12,
        "{rate}"
    );
    assert_eq!(epoch, mono_ns(T0), "drawn for 10:00");
    assert!(
        (168.0..200.0).contains(&radius),
        "to the outermost band: {radius}"
    );
    let labels: Vec<&Told> = told.iter().filter(|t| t.1.4).collect();
    assert_eq!(labels.len(), 12, "{told:?}");
    for (_, (p, r, e, rad, _), _) in &labels {
        assert!(
            (p[0] - 210.0).abs() < 0.01 && (p[1] - 210.0).abs() < 0.01,
            "{p:?}"
        );
        assert_eq!((*r, *e, *rad), (rate, epoch, radius));
    }
    let r0 = d.c.w.rt.stats.runs;
    for _ in 0..4 {
        pass(&mut d, &clock, 1000);
    }
    let runs = d.c.w.rt.stats.runs - r0;
    assert_eq!(spins(&d), told, "nothing is told again as time passes");
    assert!(
        runs <= 4 * 8 + 2 * 4,
        "four ticks re-ran {runs} computations: the moments, the countdowns and the seam's two steps"
    );
    let up = texts(&mut d, Role::Label);
    assert!(up.iter().any(|t| t == "09:50 – 10:05 · 4m 56s"), "{up:?}");
    pass(&mut d, &clock, 2 * MINUTE - 4_000);
    assert_eq!(
        spins(&d),
        told,
        "no boundary and no major tick passed: still the same turn"
    );
    let heard = heard(&mut d);
    d.click_at(at(175.0, 174.0));
    d.pump();
    assert!(
        heard.borrow().is_empty(),
        "where it was drawn, not where it is: nothing"
    );
    assert!(d.click_at(at(138.0, 174.0)));
    d.pump();
    assert_eq!(*heard.borrow(), [1002], "TC57 on a turned dial");
    pass(&mut d, &clock, 3 * MINUTE);
    let told = spins(&d);
    let dial = told.iter().find(|t| !t.1.4).expect("the dial's turn");
    assert_eq!(dial.1.2, mono_ns(T0 + 5 * MINUTE));
    assert_eq!(told.iter().filter(|t| t.1.4).count(), 12);
}

#[test]
fn a_wall_clock_that_steps_retells_the_turn() {
    let (mut d, life, clock) = fixed();
    the_day(&mut d);
    let epoch = |d: &StageDouble| {
        spins(d)
            .iter()
            .find(|t| !t.1.4)
            .map(|t| t.1.2)
            .expect("the dial's turn")
    };
    assert_eq!(epoch(&d), mono_ns(T0));
    let c2 = clock.clone();
    life.clock()
        .set_mono(Rc::new(move |_| mono_ns(c2.now() - MINUTE)));
    pass(&mut d, &clock, MINUTE + 2_000);
    assert_eq!(
        epoch(&d),
        mono_ns(T0 - MINUTE),
        "10:00 on the wall clock was a minute earlier on the monotonic one"
    );
}

#[test]
fn a_press_near_a_band_selects_its_record_and_emits_record_selected() {
    let (mut d, _life, _clock) = castle();
    the_day(&mut d);
    let heard: Rc<RefCell<Vec<u64>>> = Rc::default();
    let h2 = heard.clone();
    let name = d.w().rt.event_name(RECORD_SELECTED);
    d.w().listen(name, move |_, m| {
        h2.borrow_mut()
            .extend(m.payload.downcast_ref::<u64>().copied())
    });
    let a = 150f64.to_radians();
    let p = [
        210.0 + 174.0 * a.sin() as f32,
        210.0 - 174.0 * a.cos() as f32,
    ];
    assert!(
        d.click_at([p[0] + 3.0, p[1] + 3.0]),
        "the press reached the clock"
    );
    d.pump();
    assert_eq!(*heard.borrow(), [1002], "TC57–TC58");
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
    let id = d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Mutate {
            id,
            record: 1001,
            value: Value::Int(0),
            ..
        } => Some(*id),
        _ => None,
    });
    let id = id.expect("its Record's quantity 0 was sent");
    let up = texts(&mut d, Role::Label);
    assert!(
        !up.iter().any(|t| t.starts_with("09:50")),
        "hidden at once: {up:?}"
    );
    receipt(&mut d, 2, id, Some("Wait for pending edits to sync"));
    d.pump();
    let up = texts(&mut d, Role::Label);
    assert!(
        up.iter().any(|t| t.starts_with("09:50")),
        "back after the refusal: {up:?}"
    );
    assert!(
        up.iter().any(|t| t == "Wait for pending edits to sync"),
        "with its reason"
    );
}

fn click_scrolled(d: &mut StageDouble, name: &str) {
    for dy in std::iter::repeat_n(96.0, 20).chain(std::iter::repeat_n(-96.0, 40)) {
        d.attach();
        if d.click(Role::Button, name).is_ok() {
            return;
        }
        d.wheel([210.0, 300.0], dy);
        d.pump();
    }
    panic!("{name:?} never came into view");
}

#[test]
fn spoken_titles_pass_the_selected_voice_and_volume_and_respect_mute() {
    use lince_life::castle::cues::{Speech, Voice};
    let (mut d, life, _) = castle();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let log = heard.clone();
    life.set_speech(Speech {
        voices: Rc::new(|w, answer| {
            answer(
                w,
                Ok(vec![
                    Voice {
                        id: "one".into(),
                        name: "First".into(),
                    },
                    Voice {
                        id: "two".into(),
                        name: "Second".into(),
                    },
                ]),
            )
        }),
        speak: Rc::new(move |_, _, voice, gain| {
            log.borrow_mut().push((voice.to_string(), gain));
            Err("Test output unavailable".into())
        }),
    });
    the_day(&mut d);
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    d.click(Role::Tab, "Sound").unwrap();
    click_scrolled(&mut d, "Speak title");
    click_scrolled(&mut d, "Next voice");
    click_scrolled(&mut d, "Next voice");
    click_scrolled(&mut d, "Volume −");
    click_scrolled(&mut d, "Test sound");
    assert_eq!(heard.borrow().as_slice(), [("two".to_string(), 50)]);
    for _ in 0..5 {
        click_scrolled(&mut d, "Volume −");
    }
    click_scrolled(&mut d, "Test sound");
    assert_eq!(heard.borrow().len(), 1);
    let sound = life.castle_settings(&d.c.w, 1).unwrap().sound;
    assert_eq!((&*sound.voice, sound.volume), ("two", 0));
}

#[test]
fn switching_to_an_organ_removes_the_local_schedule_before_the_answer() {
    let (mut d, life, _) = castle();
    the_day(&mut d);
    assert!(!d.w().sub_keys(SUB).is_empty());
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    let source = d
        .find(Role::TextInput, "Cell Organ UID (empty for local)")
        .unwrap();
    d.w().set_field_text(source, "organ-b");
    click_scrolled(&mut d, "Apply settings");
    d.pump();
    assert_eq!(&*life.castle_settings(&d.c.w, 1).unwrap().organ, "organ-b");
    assert!(
        matches!(last_query(&d), Some(LifeQuery::Schedule { organ, .. }) if &*organ == "organ-b")
    );
    assert!(d.w().sub_keys(SUB).is_empty());
}

#[test]
fn the_controls_validate_and_apply_settings() {
    let (mut d, life, _clock) = castle();
    the_day(&mut d);
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    assert!(d.find(Role::Tab, "Clock").is_some(), "TC66: the tabs");
    let ap = d
        .find(Role::TextInput, "Aperture (minutes)")
        .expect("the aperture field");
    d.w().set_field_text(ap, "0");
    click_scrolled(&mut d, "Apply settings");
    d.pump();
    assert!(
        texts(&mut d, Role::Label)
            .iter()
            .any(|t| t == "Enter positive minutes within 366 days")
    );
    d.w().set_field_text(ap, "120");
    click_scrolled(&mut d, "Apply settings");
    d.pump();
    assert!(
        texts(&mut d, Role::Label)
            .iter()
            .any(|t| t == "Clock settings saved")
    );
    assert_eq!(
        life.castle_settings(&d.c.w, 1).map(|s| s.aperture_ms),
        Some(2 * HOUR),
        "TC71, TC94"
    );
    click_scrolled(&mut d, "Untwist / Coil");
    d.pump();
    assert_eq!(
        life.castle_settings(&d.c.w, 1).map(|s| s.mode),
        Some(lince_life::castle::geometry::Mode::Straight)
    );
    d.press(keysym::ESCAPE);
    d.pump();
    d.attach();
    assert!(d.find(Role::Tab, "Clock").is_none());
}

#[test]
fn the_standalone_stopwatch_runs_and_is_saved() {
    let (mut d, life, clock) = castle();
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    d.click(Role::Tab, "Stopwatch").unwrap();
    d.pump();
    d.attach();
    let all = texts(&mut d, Role::Label);
    assert!(
        all.iter().any(|t| t == "Standalone stopwatch"),
        "WT7: {all:?}"
    );
    assert!(all.iter().any(|t| t == "Total 00:00:00"), "{all:?}");
    d.click(Role::Button, "Start").unwrap();
    d.pump();
    pass(&mut d, &clock, 3000);
    let all = texts(&mut d, Role::Label);
    assert!(
        all.iter().any(|t| t == "Total 00:00:03"),
        "WT4–WT5: {all:?}"
    );
    d.click(Role::Button, "Start").unwrap();
    d.pump();
    let saved = life.castle_settings(&d.c.w, 1).expect("settings").timer;
    assert_eq!(saved.logs.len(), 1, "WT8");
    assert!(
        saved.logs[0].end.is_some(),
        "paused: the interval is closed"
    );
    assert!(
        texts(&mut d, Role::Label)
            .iter()
            .any(|t| t == "Saved locally")
    );
}

fn anchors(d: &StageDouble) -> (Vec<CardPoint>, usize) {
    let sent: Vec<&Vec<CardPoint>> = d
        .shell
        .iter()
        .filter_map(|r| match r {
            lince_wire::ShellRequest::CardAnchors { owner: 1, points } => Some(points),
            _ => None,
        })
        .collect();
    (
        sent.last().map(|p| (*p).clone()).unwrap_or_default(),
        sent.len(),
    )
}

fn near(p: [f32; 2], q: [f32; 2]) -> bool {
    (p[0] - q[0]).abs() < 0.05 && (p[1] - q[1]).abs() < 0.05
}

fn cards(d: &StageDouble) -> Vec<u64> {
    let mut v: Vec<u64> = d
        .owned
        .get(&1)
        .map(|m| m.keys().copied().collect())
        .unwrap_or_default();
    v.sort_unstable();
    v
}

#[test]
fn every_band_has_a_card_beside_a_point_of_the_dial() {
    let (mut d, _life, clock) = castle();
    the_day(&mut d);
    assert_eq!(cards(&d), [1, 2]);
    let Some(Arrangement::Anchored(layout)) = d.arrangement.get(&1).cloned() else {
        panic!("the cards are anchored: {:?}", d.arrangement.get(&1))
    };
    assert_ne!(layout.node, 0, "in the dial's own node");
    assert_eq!(
        (
            layout.centre,
            layout.clearance,
            layout.reach,
            layout.gap,
            layout.slide
        ),
        ([210.0, 210.0], 18.0, 30.0, 8.0, true)
    );
    assert!(
        (layout.radius - 176.0).abs() < 0.01,
        "the rim and its first lane: {}",
        layout.radius
    );
    assert!(layout.string.is_some(), "TC40: strings");
    let (points, sent) = anchors(&d);
    assert_eq!(points.iter().map(|p| p.key).collect::<Vec<_>>(), [1, 2]);
    assert!(
        near(points[0].at, at(30.0, 174.0)) && near(points[1].at, at(150.0, 174.0)),
        "{points:?}"
    );
    assert_eq!(points[0].colour >> 24, (255.0f32 * 0.45).round() as u32);
    d.attach();
    assert!(d.find(Role::Button, "Stand-up 09:50 – 10:05").is_some());
    assert!(d.find(Role::Button, "Review 10:20 – 10:30").is_some());
    let glyphs: Vec<usize> = cards(&d)
        .iter()
        .map(|k| d.glyph_count(d.owned[&1][k].0))
        .collect();
    assert!(
        glyphs.iter().all(|g| *g > 8),
        "the cards are built: {glyphs:?}"
    );
    let look = lince_life::castle::face::Look::themed(&mut d.c.w, 1);
    for key in cards(&d) {
        let item = d.owned[&1][&key].0;
        let size = d.items[&item].size;
        assert!(
            (60.0..150.0).contains(&size[0]) && (40.0..47.0).contains(&size[1]),
            "card {key}, its own size and not the one it was spawned with: {size:?}"
        );
        let bars = d
            .prims(item)
            .iter()
            .filter(|(p, _)| {
                p.kind_bits() == lince_wire::Kind::Rect as u32 && p.a[2] == 2.0 && p.a[3] > 20.0
            })
            .count();
        assert_eq!(bars, 1, "card {key}: a 2 px bar as tall as its text");
    }
    let first = d.owned[&1][&2].0;
    assert!(
        d.prims(first)
            .iter()
            .any(|(p, _)| p.kind_bits() == lince_wire::Kind::Rect as u32
                && p.colour == lince_life::castle::face::band_colour(&look, 1, false, false)),
        "Review's bar has its band's colour"
    );
    d.keep_txns = true;
    for _ in 0..6 {
        pass(&mut d, &clock, 1000);
    }
    assert_eq!(anchors(&d).1, sent, "no point moved: nothing sent");
    let card_items: Vec<u32> = d.owned[&1].values().map(|c| c.0).collect();
    assert!(
        d.txns
            .iter()
            .all(|t| t.items.iter().all(|u| !card_items.contains(&u.item))),
        "six seconds changed nothing of a card"
    );
    let heard = heard(&mut d);
    d.click(Role::Button, "Review 10:20 – 10:30").unwrap();
    d.pump();
    assert_eq!(*heard.borrow(), [1002]);
    let (now_points, _) = anchors(&d);
    assert!(near(now_points[1].at, points[1].at) && now_points[1].colour != points[1].colour);
    ops(&mut d, SUB, 1, 2, 3, vec![ListOp::Remove { at: 1 }]);
    d.pump();
    assert_eq!(cards(&d), [1]);
    assert_eq!(anchors(&d).0.iter().map(|p| p.key).collect::<Vec<_>>(), [1]);
}

#[test]
fn cards_follow_the_setting_the_mode_and_the_clock() {
    let (mut d, life, _clock) = castle();
    the_day(&mut d);
    assert_eq!(cards(&d), [1, 2]);
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    d.click(Role::Button, "Cards: floating").unwrap();
    d.pump();
    assert!(cards(&d).is_empty(), "on hover: no floating cards");
    d.attach();
    d.click(Role::Button, "Cards: on hover").unwrap();
    d.pump();
    assert_eq!(cards(&d), [1, 2], "floating again");
    d.attach();
    click_scrolled(&mut d, "Untwist / Coil");
    d.pump();
    assert!(cards(&d).is_empty(), "TC45");
    d.attach();
    click_scrolled(&mut d, "Untwist / Coil");
    d.pump();
    assert_eq!(cards(&d), [1, 2]);
    life.close(d.w(), 1);
    d.pump();
    assert!(cards(&d).is_empty(), "TC46");
}

#[test]
fn past_cards_move_with_the_hand_between_text_ticks_without_new_anchors() {
    let (mut d, _life, clock) = castle();
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            entry(2, "Review", 20, Some(30)),
            entry(4, "Notes", -30, Some(-5)),
        ],
    );
    d.pump();
    assert_eq!(cards(&d), [2, 4]);
    d.attach();
    assert!(
        d.find(Role::Button, "Notes 09:30 – 09:55 · past").is_some(),
        "TC39"
    );
    let (first, sent) = anchors(&d);
    assert!(
        near(first[1].at, at(0.0, 174.0)),
        "at the hand, 10:00: {:?}",
        first[1].at
    );
    let turns = spins(&d);
    assert_eq!(turns.len(), 1, "the moving cursor turns in the Stage");
    let (slot, (_, rate, epoch, _, _), _) = turns[0];
    assert_eq!(first[1].node, Some(slot));
    assert_ne!(
        first[0].node,
        Some(slot),
        "scheduled work stays on the dial"
    );
    assert!((rate - std::f64::consts::TAU / 3600.0).abs() < 1e-12);
    assert_eq!(epoch, mono_ns(T0));
    for _ in 0..12 {
        pass(&mut d, &clock, 1000);
    }
    assert_eq!(anchors(&d), (first, sent));
    assert_eq!(spins(&d), turns);
}

#[test]
fn an_instant_event_moves_to_the_cursor_as_soon_as_it_is_past() {
    let (mut d, _life, clock) = castle();
    snapshot(&mut d, SUB, 1, vec![entry(1, "Reminder", 0, None)]);
    d.pump();
    let cursor = spins(&d)[0].0;
    assert_ne!(anchors(&d).0[0].node, Some(cursor));
    pass(&mut d, &clock, 1000);
    let (past, _) = anchors(&d);
    assert_eq!(past[0].node, Some(cursor));
    d.attach();
    assert!(d.find(Role::Button, "Reminder 10:00 · past").is_some());
}

#[test]
fn a_turned_dial_carries_its_cards_with_no_message() {
    let (mut d, _life, clock) = fixed();
    the_day(&mut d);
    assert_eq!(cards(&d), [1, 2]);
    let Some(Arrangement::Anchored(layout)) = d.arrangement.get(&1).cloned() else {
        panic!("anchored")
    };
    let dial = spins(&d)
        .iter()
        .find(|t| !t.1.4)
        .map(|t| t.0)
        .expect("the dial's turn");
    assert_eq!(
        layout.node, dial,
        "the points are in the node the Stage turns"
    );
    let (points, sent) = anchors(&d);
    assert!(
        near(points[0].at, at(30.0, 174.0)) && near(points[1].at, at(150.0, 174.0)),
        "{points:?}"
    );
    for _ in 0..12 {
        pass(&mut d, &clock, 10_000);
    }
    assert_eq!(anchors(&d).1, sent, "the cards go round with the dial");
}

fn lines_in(d: &StageDouble, colour: u32) -> usize {
    d.prims(1)
        .iter()
        .filter(|(p, _)| p.kind_bits() == lince_wire::Kind::Line as u32 && p.colour == colour)
        .count()
}

#[test]
fn the_controls_button_is_tinted_until_the_future_simulation_is_ready() {
    let (mut d, _life, _clock) = castle();
    let look = lince_life::castle::face::Look::themed(&mut d.c.w, 1);
    let ink = lince_controls::theme::literal(&mut d.c.w, lince_controls::look::INK);
    assert_eq!(
        (lines_in(&d, look.present), lines_in(&d, ink)),
        (106 + 1, 0)
    );
    snapshot(
        &mut d,
        SUB,
        1,
        vec![entry(2, "Review", 20, Some(30)), status(9, "updating")],
    );
    d.pump();
    assert_eq!(lines_in(&d, ink), 0, "updating: still tinted");
    snapshot(
        &mut d,
        SUB,
        2,
        vec![entry(2, "Review", 20, Some(30)), status(9, "ready")],
    );
    d.pump();
    assert_eq!((lines_in(&d, look.present), lines_in(&d, ink)), (1, 106));
}

#[test]
fn a_straight_face_peeks_at_the_selected_entry() {
    let (mut d, _life, _clock) = castle();
    the_day(&mut d);
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    click_scrolled(&mut d, "Untwist / Coil");
    d.pump();
    d.press(keysym::ESCAPE);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Group, "Selected event").is_none(),
        "nothing selected: no peek"
    );
    let heard = heard(&mut d);
    assert!(d.click_at([21.0 + 378.0 * 25.0 / 60.0, 216.0]));
    d.pump();
    assert_eq!(*heard.borrow(), [1002]);
    d.attach();
    let panel = d.find(Role::Group, "Selected event").expect("the peek");
    let r = d.node_rect(panel).expect("its box");
    assert!(
        (r[0] - 0.18 * 420.0).abs() < 0.5
            && (r[1] - 0.40 * 420.0).abs() < 0.5
            && (r[2] - 0.64 * 420.0).abs() < 0.5,
        "18 % from the left, 40 % from the top, 64 % wide: {r:?}"
    );
    assert!(r[3] <= 0.45 * 420.0, "at most 45 % high: {r:?}");
    d.click(Role::Button, "Review 10:20 – 10:30").unwrap();
    d.pump();
    assert_eq!(*heard.borrow(), [1002, 1002]);
    d.click(Role::Button, "Close").unwrap();
    d.pump();
    d.attach();
    assert!(d.find(Role::Group, "Selected event").is_none(), "closed");
    assert_eq!(heard.borrow().len(), 2);
    assert!(d.click_at([21.0 + 378.0 * 2.5 / 60.0, 216.0]));
    d.pump();
    d.attach();
    assert_eq!(*heard.borrow(), [1002, 1002, 1001]);
    assert!(
        d.find(Role::Button, "Stand-up 09:50 – 10:05").is_some(),
        "the peek again, on the new selection"
    );
    d.press(keysym::ESCAPE);
    d.pump();
    d.attach();
    assert!(d.find(Role::Group, "Selected event").is_none());
}

fn hover_card(d: &mut StageDouble, name: &str) -> bool {
    d.attach();
    d.find(Role::Group, name).is_some()
}

#[test]
fn on_hover_a_band_shows_its_card_under_the_pointer() {
    let (mut d, life, _clock) = setup();
    place(
        &mut d,
        &life,
        CastleDef {
            cards: Cards::Hover,
            ..CastleDef::new(SUB, TIMER, "UTC")
        },
    );
    the_day(&mut d);
    assert!(cards(&d).is_empty(), "TC44: no card floats");
    d.hover(Some(at(150.0, 182.0)));
    assert!(hover_card(&mut d, "Review 10:20 – 10:30"), "TC44");
    d.hover(Some(at(140.0, 174.0)));
    d.hover(Some([20.0, 20.0]));
    assert!(hover_card(&mut d, "Review 10:20 – 10:30"), "still there");
    d.hover(Some(at(150.0, 174.0)));
    d.w().run_timers(u64::MAX);
    d.pump();
    assert!(
        hover_card(&mut d, "Review 10:20 – 10:30"),
        "it came back in time"
    );
    d.hover(Some([20.0, 20.0]));
    d.w().run_timers(u64::MAX);
    d.pump();
    assert!(
        !hover_card(&mut d, "Review 10:20 – 10:30"),
        "gone 250 ms after the pointer left"
    );
    d.hover(Some(at(12.0, 174.0)));
    assert!(hover_card(&mut d, "Stand-up 09:50 – 10:05"));
    d.hover(Some(at(150.0, 174.0)));
    assert!(
        hover_card(&mut d, "Review 10:20 – 10:30") && !hover_card(&mut d, "Stand-up 09:50 – 10:05")
    );
    let heard = heard(&mut d);
    assert!(d.click_at(at(150.0, 174.0)));
    d.pump();
    assert_eq!(*heard.borrow(), [1002]);
    d.hover(None);
    d.click(Role::Button, "Memento mori. Clock controls")
        .unwrap();
    d.pump();
    d.attach();
    click_scrolled(&mut d, "Untwist / Coil");
    d.pump();
    d.press(keysym::ESCAPE);
    d.pump();
    d.press(keysym::ESCAPE);
    d.pump();
    d.w().run_timers(u64::MAX);
    d.pump();
    assert!(!hover_card(&mut d, "Review 10:20 – 10:30"));
    d.hover(Some([21.0 + 378.0 * 25.0 / 60.0, 216.0]));
    assert!(hover_card(&mut d, "Review 10:20 – 10:30"), "TC45");
}
