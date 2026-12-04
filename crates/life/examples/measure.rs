//! Content time per event for the Time Castle and the Karma Castle (`05ah` step 6), on the stage
//! double: no GPU, Content's time only (its handlers, turns and deferred units; the double's own
//! work is excluded).
//!
//! A 420 × 420 clock with a day's schedule (40 entries over the window, 12 of them within the
//! aperture and 8 that ended within the last hour, shown as points at the hand), its cards
//! floating as a new clock's do (18 cards), and these events, each repeated; the median, the
//! 90th percentile and the maximum are printed with the most computations one event ran:
//!
//! - a tick with the moving cursor (the countdowns' text; the seam — the hand, the band ends at
//!   it and the points of the cards that go with the cursor — about every 1.7 s, in the tail);
//! - a tick with the cursor fixed at the top: the Stage turns the dial, so the tick is the same
//!   work (LF-29; it redrew the dial's ticks, bands and labels about every 1.7 s before);
//! - both again with "Cards: on hover" (no floating cards), which shows the cards' share;
//! - one entry's time changing (a field patch: its band and its card's point move);
//! - the schedule's answer arriving whole (40 entries);
//! - a press that selects a band ("Record selected");
//! - opening and closing the controls;
//! - a hover card shown (the pointer coming over a band) and gone.
//!
//! Then a 980 × 620 Karma Castle with 40 rules and its Simulation panel:
//!
//! - a keystroke in a rule's editor (one memo per visible row; no cell is re-made);
//! - opening the Simulation panel;
//! - "Run unsaved Rules" (the request built and sent);
//! - a progress report (its text and its bar);
//! - "Stop" (shown in the same turn);
//! - a report of 12 lines landing;
//! - the draft changing under a shown result (marked "Earlier draft or data");
//! - a field's readings: the hint shown after the dwell (three readings asked), a value arriving
//!   (its own line), the pointer leaving (the readings stopped).
//!
//! `cargo run -p lince-life --profile fast --features measure --example measure`

#[path = "../tests/common/mod.rs"]
mod common;

use common::{T0, pass, row, setup, snapshot};
use lince_content::bus::{Body, Envelope, Progress, Receipt, Reply, Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_life::Kind;
use lince_life::castle::CastleDef;
use lince_life::castle::geometry::Cursor;
use lince_life::civil::MINUTE;
use lince_life::karma::KarmaDef;
use lince_life::runs::{
    LifeRun, Reading, SimCycle, SimCycleKind, SimFailure, SimReport, SimStop, SimValue, SimWitness,
};
use std::sync::Arc;

const SUB: u32 = 70;

fn entry(key: u64, from: i64, until: i64) -> Row {
    row(
        key,
        &[
            ("head", Value::Text(format!("Task {key}").into())),
            ("origin", Value::Text("manual".into())),
            ("schedule_category", Value::Text("timed".into())),
            ("from_ms", Value::Int(T0 + from * MINUTE)),
            ("until_ms", Value::Int(T0 + until * MINUTE)),
            ("source_record", Value::Ids(Arc::from(vec![key + 1000]))),
            ("quantity", Value::Int(-1)),
        ],
    )
}

/// 40 entries: 12 within the next hour (some overlapping), the rest before and after.
fn day() -> Vec<Row> {
    let mut v = Vec::new();
    for i in 0..40u64 {
        let from = -60 + i as i64 * 7;
        v.push(entry(i + 1, from, from + 5 + (i as i64 % 3) * 6));
    }
    v
}

/// How many times the clock's cards' points were sent to the Stage.
fn anchors(d: &StageDouble) -> usize {
    d.shell
        .iter()
        .filter(|r| matches!(r, lince_wire::ShellRequest::CardAnchors { owner: 1, .. }))
        .count()
}

fn timed(d: &mut StageDouble, f: impl FnOnce(&mut StageDouble)) -> (f64, u64) {
    let (c0, r0) = (d.content_ns, d.c.w.rt.stats.runs);
    f(d);
    ((d.content_ns - c0) as f64 / 1e3, d.c.w.rt.stats.runs - r0)
}

fn report(name: &str, v: &mut [(f64, u64)]) {
    if v.is_empty() {
        return println!("{name}: no events");
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = v.len();
    let runs = v.iter().map(|x| x.1).max().unwrap_or(0);
    let (p10, p90) = (v[n / 10].0, v[(n * 9 / 10).min(n - 1)].0);
    println!(
        "{name}: median {:.1} µs, p10 {p10:.1} µs, p90 {p90:.1} µs, max {:.1} µs over {n} events; at most {runs} computations",
        v[n / 2].0,
        v[n - 1].0
    );
}

fn main() {
    let (mut d, life, clock) = setup();
    let mut def = CastleDef::new(SUB, SUB + 1, "UTC");
    def.past_tasks = true;
    d.w()
        .add_item(1, "Time Castle", life.builder(Kind::TimeCastle(def)));
    d.place(1, [0.0, 0.0], [420.0, 420.0], Lod::Live);
    d.pump();
    let mut answers = Vec::new();
    for rev in 1..=21u64 {
        let mut rows = day();
        if rev % 2 == 0 {
            for r in rows.iter_mut() {
                for (f, v) in r.values.iter_mut() {
                    if *f == common::field("from_ms")
                        && let Value::Int(t) = v
                    {
                        *t += MINUTE;
                    }
                }
            }
        }
        answers.push(timed(&mut d, |d| {
            snapshot(d, SUB, rev, rows);
            d.pump();
        }));
    }
    report("the schedule's answer (40 entries)", &mut answers[1..]);
    let ticks_of = |d: &mut StageDouble| {
        clock.set(T0 + 20_000);
        pass(d, &clock, 0);
        let mut v = Vec::new();
        for _ in 0..120 {
            v.push(timed(d, |d| pass(d, &clock, 1000)));
        }
        v
    };
    let mut ticks = ticks_of(&mut d);
    report(
        "a tick, moving cursor (the countdowns; the seam in the tail)",
        &mut ticks,
    );
    let mut patches = Vec::new();
    for (rev, i) in (21u64..).zip(0..40i64) {
        patches.push(timed(&mut d, |d| {
            common::patch(
                d,
                SUB,
                rev,
                40,
                5,
                "from_ms",
                Value::Int(T0 + (10 + i % 5) * MINUTE),
            );
            d.pump();
        }));
    }
    report("one entry's time changing (its band moves)", &mut patches);
    d.attach();
    let mut presses = Vec::new();
    let a = std::f64::consts::TAU * 5.5 / 60.0;
    let p = [
        210.0 + 174.0 * a.sin() as f32,
        210.0 - 174.0 * a.cos() as f32,
    ];
    for _ in 0..40 {
        presses.push(timed(&mut d, |d| {
            d.click_at(p);
            d.pump();
        }));
    }
    report(
        "a press near a band (selection and its event)",
        &mut presses,
    );
    let mut opens = Vec::new();
    for _ in 0..20 {
        d.attach();
        opens.push(timed(&mut d, |d| {
            d.click(Role::Button, "Memento mori. Clock controls")
                .unwrap();
            d.pump();
        }));
        d.attach();
        let _ = d.click(Role::Button, "Hide clock controls");
        d.pump();
    }
    report("opening the controls (the Clock tab)", &mut opens);
    {
        let k = life.castle_settings(&d.c.w, 1).expect("settings");
        assert_eq!(k.cursor, Cursor::Moving);
    }
    let setting = |d: &mut StageDouble, name: &str| {
        d.attach();
        d.click(Role::Button, "Memento mori. Clock controls")
            .unwrap();
        d.pump();
        d.attach();
        d.click(Role::Button, name)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        d.pump();
        d.attach();
        let _ = d.click(Role::Button, "Hide clock controls");
        d.pump();
    };
    let told = |d: &StageDouble| {
        d.items[&1]
            .nodes
            .values()
            .map(|n| n.spins_told)
            .sum::<u32>()
    };
    setting(&mut d, "Cursor stays at top");
    setting(&mut d, "Cursor moves");
    let mut again = ticks_of(&mut d);
    report("a tick, moving cursor, again", &mut again);
    setting(&mut d, "Cursor stays at top");
    clock.set(T0 + 20_000);
    pass(&mut d, &clock, 0);
    let (t0, anchors0) = (told(&d), anchors(&d));
    let mut fixed = ticks_of(&mut d);
    report(
        "a tick, fixed cursor (the Stage turns the dial; the seam in the tail)",
        &mut fixed,
    );
    println!(
        "in those 120 s: {} turns told to the Stage, the cards' points sent {} times; {} cards",
        told(&d) - t0,
        anchors(&d) - anchors0,
        d.owned.get(&1).map_or(0, |m| m.len())
    );
    setting(&mut d, "Cards: floating");
    let mut fixed_bare = ticks_of(&mut d);
    report("a tick, fixed cursor, cards on hover", &mut fixed_bare);
    setting(&mut d, "Cursor moves");
    let mut moving_bare = ticks_of(&mut d);
    report("a tick, moving cursor, cards on hover", &mut moving_bare);
    let over = {
        let a = std::f64::consts::TAU * 0.5;
        [
            210.0 + 174.0 * a.sin() as f32,
            210.0 - 174.0 * a.cos() as f32,
        ]
    };
    let (mut shown, mut gone) = (Vec::new(), Vec::new());
    for _ in 0..40 {
        d.hover(None);
        d.w().run_timers(u64::MAX);
        d.pump();
        shown.push(timed(&mut d, |d| d.hover(Some(over))));
        gone.push(timed(&mut d, |d| d.hover(Some([20.0, 20.0]))));
    }
    report("a hover card shown (the pointer over a band)", &mut shown);
    report(
        "the pointer leaving the band (the card goes 250 ms later)",
        &mut gone,
    );
    d.hover(None);
    d.w().run_timers(u64::MAX);
    d.pump();
    println!("ticks run by the shared second: {}", life.clock().ticks());
    karma();
}

const RULES: u32 = 80;

fn press(d: &mut StageDouble, name: &str) {
    d.attach();
    d.click(Role::Button, name)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    d.pump();
}

/// The newest run asked for.
fn run_id(d: &StageDouble) -> u64 {
    d.c.w
        .store
        .out
        .iter()
        .rev()
        .find_map(|r| {
            if let Request::Run { id, .. } = r {
                Some(*id)
            } else {
                None
            }
        })
        .expect("a run")
}

fn sim_report() -> SimReport {
    SimReport {
        stop: SimStop::Restriction,
        stopped_at_ms: T0 + 3_600_000,
        evaluations: 4_812,
        incomplete: true,
        current: true,
        values: (0..8)
            .map(|i| SimValue::Quantity {
                name: format!("Account {i}").into(),
                value: Some(format!("{}", 40 * i).into()),
            })
            .collect(),
        failure: Some(SimFailure {
            check: "Never negative".into(),
            at_ms: 3_600_000,
            witness: SimWitness::Quantity {
                record: "Account 3".into(),
                expected: "0".into(),
                found: "-5".into(),
            },
        }),
        cycles: vec![
            SimCycle {
                kind: SimCycleKind::Feedback,
                rules: vec!["Rule 1".into(), "Rule 2".into()],
            },
            SimCycle {
                kind: SimCycleKind::Recurring,
                rules: vec!["Rule 3".into()],
            },
        ],
        unsupported: vec!["A resulting action failed".into()],
    }
}

/// The Karma Castle: 40 rules, an open edit, and the Simulation panel's events.
fn karma() {
    let (mut d, life, _clock) = setup();
    d.w().add_item(
        1,
        "Karma",
        life.builder(Kind::Karma(KarmaDef {
            sub: RULES,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], [980.0, 620.0], Lod::Live);
    d.pump();
    let rules: Vec<Row> = (1..=40u64)
        .map(|i| {
            row(
                i,
                &[
                    ("name", Value::Text(format!("Rule {i}").into())),
                    ("slug", Value::Text(format!("rule-{i}").into())),
                    ("revision", Value::Int(i as i64)),
                    ("rule_state", Value::Text("active".into())),
                    (
                        "karma_condition",
                        Value::Text(
                            format!("@balance * freq(@weekly) + sum(@account-{i}, 30d)").into(),
                        ),
                    ),
                    ("karma_threshold", Value::Text(">0".into())),
                    (
                        "karma_consequence",
                        Value::Text(format!("@savings-{i}").into()),
                    ),
                ],
            )
        })
        .collect();
    snapshot(&mut d, RULES, 1, rules);
    d.pump();
    press(&mut d, "Edit condition for Rule 1");
    d.attach();
    let editor = d.find(Role::TextInput, "Edit").expect("the editor");
    let mut keys = Vec::new();
    for i in 0..60 {
        keys.push(timed(&mut d, |d| {
            d.w().set_field_text(editor, &format!("@balance * {i}"));
            d.pump();
        }));
    }
    report(
        "Karma: a keystroke in a rule's editor (40 rules)",
        &mut keys,
    );
    let mut opens = Vec::new();
    for _ in 0..20 {
        d.attach();
        opens.push(timed(&mut d, |d| {
            d.click(Role::Button, "Simulation").unwrap();
            d.pump();
        }));
        press(&mut d, "Simulation");
    }
    report("Karma: opening the Simulation panel", &mut opens);
    press(&mut d, "Simulation");
    let (mut starts, mut progress, mut stops, mut stopped, mut lands, mut stale) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    for round in 0..20u64 {
        d.attach();
        starts.push(timed(&mut d, |d| {
            d.click(Role::Button, "Run unsaved Rules").unwrap();
            d.pump();
        }));
        let id = run_id(&d);
        for step in 1..=10u64 {
            progress.push(timed(&mut d, |d| {
                d.c.bus.push_back(Envelope {
                    stamp: 2,
                    body: Body::Progress {
                        id,
                        progress: Progress {
                            done: step * 480,
                            total: 100_000,
                            note: Some(format!("day {step}").into()),
                            partial: None,
                        },
                    },
                });
                d.pump();
            }));
        }
        if round % 2 == 0 {
            d.attach();
            stops.push(timed(&mut d, |d| {
                d.click(Role::Button, "Stop").unwrap();
                d.pump();
            }));
            stopped.push(timed(&mut d, |d| {
                d.c.bus.push_back(Envelope {
                    stamp: 3,
                    body: Body::Receipt(Receipt::Stopped { id, partial: None }),
                });
                d.pump();
            }));
        } else {
            lands.push(timed(&mut d, |d| {
                d.c.bus.push_back(Envelope {
                    stamp: 3,
                    body: Body::Receipt(Receipt::Done {
                        id,
                        result: Ok(Some(Reply::new(sim_report()))),
                    }),
                });
                d.pump();
            }));
            for text in ["@balance * 77", "@balance * 59"] {
                stale.push(timed(&mut d, |d| {
                    d.w().set_field_text(editor, text);
                    d.pump();
                }));
            }
        }
    }
    report(
        "Karma: Run unsaved Rules (the request built and sent)",
        &mut starts,
    );
    report(
        "Karma: a progress report (its text and its bar)",
        &mut progress,
    );
    report("Karma: Stop (Stopping… in the same turn)", &mut stops);
    report("Karma: the Program's Stopped answer", &mut stopped);
    report("Karma: a report of 12 lines landing", &mut lands);
    report(
        "Karma: the draft changing under a shown result (marked, then unmarked)",
        &mut stale,
    );
    d.attach();
    let cell = d
        .find(Role::Button, "Edit condition for Rule 2")
        .expect("Rule 2's condition");
    let r = d.node_rect(cell).expect("its box");
    let over = [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
    let (mut shows, mut values, mut leaves) = (Vec::new(), Vec::new(), Vec::new());
    for round in 0..20u64 {
        d.hover(Some(over));
        let t0 = std::time::Instant::now();
        d.w().run_timers(u64::MAX);
        let asked = t0.elapsed().as_secs_f64() * 1e6;
        let (turn, ran) = timed(&mut d, |d| {
            d.pump();
        });
        shows.push((asked + turn, ran));
        let ids: Vec<u64> =
            d.c.w
                .store
                .out
                .iter()
                .rev()
                .filter_map(|r| match r {
                    Request::Run { id, spec, .. }
                        if matches!(LifeRun::parse(spec), Some(LifeRun::Reading { .. })) =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
                .take(3)
                .collect();
        assert_eq!(ids.len(), 3, "three readings asked");
        for step in 0..5u64 {
            for &id in &ids {
                values.push(timed(&mut d, |d| {
                    let value = Reading {
                        value: Some(format!("{}", round * 10 + step).into()),
                    };
                    d.c.bus.push_back(Envelope {
                        stamp: 4,
                        body: Body::Progress {
                            id,
                            progress: Progress {
                                partial: Some(Reply::new(value)),
                                ..Progress::default()
                            },
                        },
                    });
                    d.pump();
                }));
            }
        }
        leaves.push(timed(&mut d, |d| d.hover(None)));
    }
    report(
        "Karma: a field's hint shown (three readings asked)",
        &mut shows,
    );
    report(
        "Karma: a reading's value arriving (its own line)",
        &mut values,
    );
    report(
        "Karma: the pointer leaving a hint (its readings stopped)",
        &mut leaves,
    );
}
