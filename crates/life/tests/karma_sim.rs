//! The Karma Castle's Simulation panel on the stage double (parity K86–K97): the unsaved rules run
//! as one run the user can Stop (Content's C-122) — Stop shown in the same turn, progress costing
//! its own text and bar, the report as typed data, a changed draft ending the run in flight, and a
//! finished result marked "Earlier draft or data" when what it ran on changed.

mod common;

use common::{patch, row, setup, snapshot};
use lince_content::bus::{Body, Envelope, Progress, Receipt, Reply, Request, Value};
use lince_content::harness::StageDouble;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_life::karma::sim::{self, SimForm};
use lince_life::karma::{self, KarmaDef};
use lince_life::runs::{LifeRun, SimReport, SimRequest, SimStop, SimValue};
use lince_life::{Kind, Life};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SUB: u32 = 80;
const NO_RULES: &str = "Use 1–32 proposed Rules and a bounded set of inputs and readings";
const SIMULATING: &str = "Simulating the captured unsaved Rules…";

fn castle_with(sim: SimForm) -> (StageDouble, Life) {
    let (mut d, life, _clock) = setup();
    d.w().add_item(
        1,
        "Karma",
        life.builder(Kind::Karma(KarmaDef {
            sub: SUB,
            sim,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], [980.0, 620.0], Lod::Live);
    d.pump();
    let rule = |id: u64, name: &str, slug: &str, cond: &str| {
        row(
            id,
            &[
                ("name", Value::Text(name.into())),
                ("slug", Value::Text(slug.into())),
                ("revision", Value::Int(id as i64)),
                ("rule_state", Value::Text("active".into())),
                ("karma_condition", Value::Text(cond.into())),
                ("karma_threshold", Value::Text(">0".into())),
                ("karma_consequence", Value::Text("@savings".into())),
            ],
        )
    };
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            rule(11, "Weekly pay", "pay", "@balance * freq(@weekly)"),
            rule(12, "Rent", "rent", "@rent"),
        ],
    );
    d.pump();
    d.attach();
    (d, life)
}

/// A castle with its Simulation panel open.
fn castle() -> (StageDouble, Life) {
    let (mut d, life) = castle_with(SimForm::default());
    press(&mut d, "Simulation");
    (d, life)
}

/// Presses a button; one in the panels' area, which scrolls (K4), is brought into view with the
/// wheel first (the panel's buttons sit under its form, as the old panel's).
fn press(d: &mut StageDouble, name: &str) {
    let below = [490.0, karma::SIZE[1] * 0.5];
    let mut last = String::new();
    for dy in std::iter::once(0.0)
        .chain(std::iter::repeat_n(96.0, 30))
        .chain(std::iter::repeat_n(-96.0, 60))
    {
        if dy != 0.0 {
            d.wheel(below, dy);
            d.pump();
        }
        d.attach();
        match d.click(Role::Button, name) {
            Ok(_) => {
                d.pump();
                d.attach();
                return;
            }
            Err(e) => last = e.to_string(),
        }
    }
    panic!("{name}: {last}");
}

/// Opens the editor over a rule's cell and types `text` in it.
fn edit(d: &mut StageDouble, cell: &str, text: &str) {
    press(d, cell);
    retype(d, text);
}

/// Types `text` in the open editor.
fn retype(d: &mut StageDouble, text: &str) {
    d.attach();
    let ed = d
        .find(Role::TextInput, "Edit")
        .expect("an editor over the cell");
    d.w().set_field_text(ed, text);
    d.pump();
}

/// The text of the label named `name` ("" when it is not shown).
fn label(d: &mut StageDouble, name: &str) -> String {
    d.attach();
    d.find(Role::Label, name)
        .and_then(|n| d.c.w.text_of(n))
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn has(d: &mut StageDouble, role: Role, name: &str) -> bool {
    d.attach();
    d.find(role, name).is_some()
}

/// The Simulations asked for so far.
fn runs(d: &StageDouble) -> Vec<(u64, SimRequest)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Run {
                id,
                record: None,
                spec,
            } => match LifeRun::parse(spec) {
                Some(LifeRun::Simulate(s)) => Some((*id, s)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The Simulations stopped so far (an editor's suggestions are questions of their own, stopped
/// when a newer text asks again: they are not counted here).
fn stops(d: &StageDouble) -> Vec<u64> {
    let simulations: Vec<u64> = runs(d).into_iter().map(|r| r.0).collect();
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| {
            if let Request::Stop { id } = r {
                Some(*id)
            } else {
                None
            }
        })
        .filter(|id| simulations.contains(id))
        .collect()
}

fn answer(d: &mut StageDouble, body: Body) {
    d.c.bus.push_back(Envelope { stamp: 9, body });
    d.pump();
}

fn report() -> SimReport {
    SimReport {
        stop: SimStop::End,
        stopped_at_ms: 1_795_860_000_000,
        evaluations: 12,
        incomplete: false,
        current: true,
        values: vec![SimValue::Quantity {
            name: "Savings".into(),
            value: Some("40".into()),
        }],
        failure: None,
        cycles: Vec::new(),
        unsupported: Vec::new(),
    }
}

fn done(d: &mut StageDouble, id: u64, r: SimReport) {
    answer(
        d,
        Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(Reply::new(r))),
        }),
    );
}

const HEADLINE: &str = "Reached the chosen end at 2026-11-28 10:00:00 UTC · 12 evaluations";

#[test]
fn the_unsaved_rules_run_and_the_report_arrives_as_data() {
    let (mut d, _life) = castle();
    assert!(has(&mut d, Role::Label, "Simulate unsaved Rules"), "K86");
    for caption in sim::CAPTIONS {
        assert!(has(&mut d, Role::TextInput, caption), "K86: {caption}");
    }
    press(&mut d, "Run unsaved Rules");
    assert_eq!(label(&mut d, "Simulation status"), NO_RULES);
    assert!(runs(&d).is_empty());
    edit(&mut d, "Edit condition for Weekly pay", "@balance * 2");
    press(&mut d, "Run unsaved Rules");
    let sent = runs(&d);
    assert_eq!(sent.len(), 1);
    let (id, request) = sent[0].clone();
    assert_eq!(request.proposals.len(), 1);
    let p = &request.proposals[0];
    assert_eq!(
        (p.rule, p.revision, &*p.name, &*p.slug),
        (Some(11), Some(11), "Weekly pay", "pay")
    );
    assert_eq!(
        (&*p.condition, &*p.threshold, &*p.consequence),
        ("@balance * 2", ">0", "@savings")
    );
    assert_eq!(
        (
            request.span_ms,
            request.evaluations,
            request.wall_ms,
            &*request.inputs
        ),
        (86_400_000, 100_000, Some(60_000), "[]")
    );
    assert_eq!(label(&mut d, "Simulation status"), SIMULATING);
    assert!(has(&mut d, Role::Button, "Stop") && !has(&mut d, Role::Button, "Run unsaved Rules"));
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Progress {
            id,
            progress: Progress {
                done: 30,
                total: 100,
                note: Some("day 3".into()),
                partial: None,
            },
        },
    });
    let n = common::runs(&mut d);
    assert!(n <= 4, "a progress report ran {n} computations");
    assert_eq!(
        label(&mut d, "Simulation progress"),
        "30 of 100 evaluations · day 3"
    );
    done(&mut d, id, report());
    assert_eq!(label(&mut d, "Simulation result"), HEADLINE);
    assert!(has(&mut d, Role::Label, "Savings = 40"), "K92");
    assert!(has(&mut d, Role::Button, "Run unsaved Rules") && !has(&mut d, Role::Button, "Stop"));
    assert_eq!(label(&mut d, "Simulation status"), "");
    assert!(
        !has(&mut d, Role::Label, "Simulation progress"),
        "no progress row once it ended"
    );
    assert!(
        d.c.w
            .ops
            .done
            .iter()
            .any(|(item, op)| *item == 1 && &**op == sim::OP_SIMULATE)
    );
}

#[test]
fn stop_shows_in_the_same_turn_and_a_forgotten_runs_answer_is_dropped() {
    let (mut d, _life) = castle();
    edit(&mut d, "Edit threshold for Rent", ">=10");
    press(&mut d, "Run unsaved Rules");
    let id = runs(&d)[0].0;
    press(&mut d, "Stop");
    assert_eq!(label(&mut d, "Simulation status"), "Stopping…");
    assert!(has(&mut d, Role::Button, "Stopping…"));
    press(&mut d, "Stopping…");
    assert_eq!(stops(&d), vec![id]);
    answer(
        &mut d,
        Body::Receipt(Receipt::Stopped { id, partial: None }),
    );
    assert_eq!(label(&mut d, "Simulation result"), "Stopped by request");
    assert!(has(&mut d, Role::Button, "Run unsaved Rules"));
    assert!(
        d.c.w.ops.done.is_empty(),
        "K97: a stopped run confirms nothing"
    );
    press(&mut d, "Run unsaved Rules");
    let newer = runs(&d)[1].0;
    let dropped = d.c.w.store.runs.stats.dropped;
    done(&mut d, id, report());
    assert_eq!(d.c.w.store.runs.stats.dropped, dropped + 1);
    assert_eq!(label(&mut d, "Simulation status"), SIMULATING);
    answer(
        &mut d,
        Body::Receipt(Receipt::Done {
            id: newer,
            result: Err("conflict: This host has not installed the Simulation service".into()),
        }),
    );
    assert_eq!(
        label(&mut d, "Simulation result"),
        "This host has not installed the Simulation service"
    );
    press(&mut d, "Run unsaved Rules");
    let third = runs(&d)[2].0;
    answer(
        &mut d,
        Body::Receipt(Receipt::Done {
            id: third,
            result: Ok(None),
        }),
    );
    assert_eq!(
        label(&mut d, "Simulation result"),
        "Simulation returned no report"
    );
}

#[test]
fn a_changed_draft_ends_the_run_in_flight_and_marks_an_earlier_result() {
    let (mut d, _life) = castle();
    edit(&mut d, "Edit condition for Weekly pay", "@balance * 2");
    press(&mut d, "Run unsaved Rules");
    let first = runs(&d)[0].0;
    retype(&mut d, "@balance * 3");
    assert_eq!(stops(&d), vec![first]);
    assert_eq!(d.w().run_state(first), None);
    assert_eq!(
        label(&mut d, "Simulation status"),
        "Stopped: the unsaved Rules or the form changed. Run again."
    );
    assert!(has(&mut d, Role::Button, "Run unsaved Rules"));
    press(&mut d, "Run unsaved Rules");
    let second = runs(&d)[1].0;
    done(&mut d, second, report());
    assert_eq!(label(&mut d, "Simulation result"), HEADLINE);
    retype(&mut d, "@balance * 4");
    assert_eq!(
        label(&mut d, "Simulation result"),
        format!("Earlier draft or data · {HEADLINE}")
    );
    assert_eq!(stops(&d), vec![first], "an ended run is not stopped");
    retype(&mut d, "@balance * 3");
    assert_eq!(
        label(&mut d, "Simulation result"),
        HEADLINE,
        "the same draft again"
    );
    d.attach();
    let span = d.find(Role::TextInput, sim::CAPTIONS[0]).expect("the span");
    d.w().set_field_text(span, "2d");
    d.pump();
    assert_eq!(
        label(&mut d, "Simulation result"),
        format!("Earlier draft or data · {HEADLINE}")
    );
    d.w().set_field_text(span, "1d");
    d.pump();
    assert_eq!(label(&mut d, "Simulation result"), HEADLINE);
    patch(
        &mut d,
        SUB,
        1,
        2,
        12,
        "karma_condition",
        Value::Text("@rent * 2".into()),
    );
    d.pump();
    assert_eq!(
        label(&mut d, "Simulation result"),
        format!("Earlier draft or data · {HEADLINE}")
    );
    press(&mut d, "Run unsaved Rules");
    let third = runs(&d)[2].0;
    patch(
        &mut d,
        SUB,
        2,
        2,
        12,
        "karma_condition",
        Value::Text("@rent * 3".into()),
    );
    d.pump();
    assert!(
        d.w().run_state(third).is_some_and(|s| s.running()),
        "the Cell's own changes never end a run"
    );
    let confirmed = d.c.w.ops.done.len();
    assert_eq!(confirmed, 1, "the second run was current when it ended");
    done(
        &mut d,
        third,
        SimReport {
            current: false,
            ..report()
        },
    );
    assert_eq!(
        label(&mut d, "Simulation result"),
        format!("Earlier draft or data · {HEADLINE}")
    );
    assert_eq!(
        d.c.w.ops.done.len(),
        confirmed,
        "K97: only a current run confirms"
    );
}

#[test]
fn the_form_is_kept_while_the_panel_is_closed_and_saved_with_the_castle() {
    let (mut d, life) = castle();
    let inputs = r#"[{"kind":"quantity","after_ms":0,"record":"instinct-note","value":{"scale":0,"value":"-2"}}]"#;
    for (i, text) in [
        (0, "1m"),
        (1, "100"),
        (2, "5s"),
        (3, "@instinct-note"),
        (4, inputs),
    ] {
        let f = d
            .find(Role::TextInput, sim::CAPTIONS[i])
            .expect("a form field");
        d.w().set_field_text(f, text);
    }
    d.pump();
    press(&mut d, "Simulation");
    assert!(
        !has(&mut d, Role::TextInput, sim::CAPTIONS[0])
            && !has(&mut d, Role::Button, "Run unsaved Rules")
    );
    let saved = life
        .karma_settings(d.w(), 1)
        .expect("the castle's settings")
        .sim;
    assert_eq!(
        saved.texts.each_ref().map(|t| &**t),
        ["1m", "100", "5s", "@instinct-note", inputs, ""],
        "K135"
    );
    press(&mut d, "Simulation");
    let f = d
        .find(Role::TextInput, sim::CAPTIONS[2])
        .expect("the real span");
    assert_eq!(d.c.w.field_text(f), Some("5s"));
    press(&mut d, "Create a rule");
    for (name, text) in [
        ("Name", "Meet a practice Need"),
        ("Slug", "practice-rule"),
        ("Condition", "@instinct-note"),
        ("Threshold", "<0"),
        ("Consequence", "@instinct-note = 0"),
    ] {
        let f = d
            .find(Role::TextInput, name)
            .unwrap_or_else(|| panic!("{name}"));
        d.w().set_field_text(f, text);
    }
    d.pump();
    press(&mut d, "Run unsaved Rules");
    let request = runs(&d).pop().expect("a run").1;
    assert_eq!(
        (request.span_ms, request.evaluations, request.wall_ms),
        (60_000, 100, Some(5_000))
    );
    assert_eq!(request.records, vec![Arc::<str>::from("instinct-note")]);
    assert_eq!(&*request.inputs, inputs);
    let p = &request.proposals[0];
    assert_eq!(
        (p.rule, &*p.name, &*p.slug, &*p.threshold),
        (None, "Meet a practice Need", "practice-rule", "<0")
    );
    let (mut d2, _life2) = castle_with(saved);
    press(&mut d2, "Simulation");
    let f = d2
        .find(Role::TextInput, sim::CAPTIONS[1])
        .expect("the evaluations");
    assert_eq!(d2.c.w.field_text(f), Some("100"));
}

#[test]
fn limits_come_from_a_simulation_castle_by_named_events() {
    let (mut d, _life) = castle();
    let opened = Rc::new(RefCell::new(Vec::new()));
    let o2 = opened.clone();
    let open = d.w().rt.event_name(sim::OPEN_SIMULATION);
    d.w().listen(open, move |_, m| {
        o2.borrow_mut()
            .extend(m.payload.downcast_ref::<u32>().copied())
    });
    press(&mut d, "Open Simulation");
    assert_eq!(*opened.borrow(), vec![1]);
    press(&mut d, "Use Simulation checks and limits");
    assert_eq!(
        label(&mut d, "Simulation status"),
        "Open one Simulation Castle in this workspace to choose its checks and limits"
    );
    let wanted = d.w().rt.event_name(sim::SIMULATION_LIMITS_WANTED);
    let limits = d.w().rt.event_name(sim::SIMULATION_LIMITS);
    let castles = Rc::new(RefCell::new(1u32));
    let c2 = castles.clone();
    d.w().listen(wanted, move |w, m| {
        let Some(token) = m.payload.downcast_ref::<u64>().copied() else { return };
        for _ in 0..*c2.borrow() {
            let answer: Arc<str> = format!(r#"{{"for":{token},"span_ms":172800000,"evaluations":5000,"wall_ms":null,"checks":[{{"id":"c1"}}],"checks_start_ms":7,"steps":20000,"evidence_bytes":4096}}"#).into();
            w.emit(m.origin, limits, Rc::new(answer));
        }
    });
    press(&mut d, "Use Simulation checks and limits");
    assert_eq!(
        label(&mut d, "Simulation status"),
        "Simulation checks and limits selected for this draft"
    );
    let text = |d: &mut StageDouble, i: usize| {
        let f = d
            .find(Role::TextInput, sim::CAPTIONS[i])
            .expect("a form field");
        d.c.w.field_text(f).map(str::to_string)
    };
    assert_eq!(
        [text(&mut d, 0), text(&mut d, 1), text(&mut d, 2)],
        [
            Some("172800000".into()),
            Some("5000".into()),
            Some(String::new())
        ]
    );
    edit(&mut d, "Edit condition for Weekly pay", "@balance * 2");
    press(&mut d, "Run unsaved Rules");
    let request = runs(&d).pop().expect("a run").1;
    assert_eq!(
        (request.span_ms, request.evaluations, request.wall_ms),
        (172_800_000, 5_000, None)
    );
    assert_eq!(
        request.copied.as_deref(),
        Some(r#"{"checks":[{"id":"c1"}],"checks_start_ms":7,"steps":20000,"evidence_bytes":4096}"#)
    );
    *castles.borrow_mut() = 2;
    let span = d.find(Role::TextInput, sim::CAPTIONS[0]).expect("the span");
    d.w().set_field_text(span, "3d");
    d.pump();
    press(&mut d, "Use Simulation checks and limits");
    assert_eq!(
        label(&mut d, "Simulation status"),
        "Open one Simulation Castle in this workspace to choose its checks and limits"
    );
    assert_eq!(text(&mut d, 0), Some("3d".into()));
}

/// The name of the control that has the keyboard.
fn focused(d: &StageDouble) -> String {
    let w = &d.c.w;
    let Some((_, n)) = w.focus else {
        return String::new();
    };
    w.rows
        .semantics
        .get(&n)
        .and_then(|s| s.name.clone())
        .or_else(|| w.text_of(n))
        .map(|t| t.to_string())
        .unwrap_or_default()
}

#[test]
fn the_keyboard_reaches_the_panel_its_run_and_its_stop() {
    const TAB: u32 = 0xff09;
    const ENTER: u32 = 0xff0d;
    let (mut d, _life) = castle_with(SimForm::default());
    d.focus = Some(1);
    let walk = |d: &mut StageDouble, keys: &[u32]| -> Vec<String> {
        keys.iter()
            .map(|k| {
                d.press(*k);
                focused(d)
            })
            .collect()
    };
    assert_eq!(
        walk(&mut d, &[TAB, TAB, TAB, TAB, TAB, ENTER]),
        [
            "Create a rule",
            "Scheduled changes",
            "Commands",
            "Ailuros",
            "Simulation",
            "Simulation"
        ]
    );
    assert!(has(&mut d, Role::Label, "Simulate unsaved Rules"));
    let seen = walk(
        &mut d,
        &[TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, ENTER],
    );
    assert_eq!(
        seen,
        [
            "Filter rules",
            "Select all rules",
            "About Condition",
            "About Threshold",
            "About Consequence",
            "Select Weekly pay",
            "Edit name for Weekly pay",
            "Edit slug for Weekly pay",
            "Edit condition for Weekly pay",
            "Edit"
        ]
    );
    d.press('2' as u32);
    let mut to_run = Vec::new();
    for _ in 0..40 {
        d.press(TAB);
        to_run.push(focused(&d));
        if to_run.last().is_some_and(|n| n == "Run unsaved Rules") {
            break;
        }
    }
    assert_eq!(to_run.len(), 17, "{to_run:?}");
    d.press(ENTER);
    assert_eq!(runs(&d).len(), 1);
    assert_eq!(focused(&d), "Stop", "the same button, now Stop");
    d.press(ENTER);
    assert_eq!(stops(&d).len(), 1);
    assert_eq!(label(&mut d, "Simulation status"), "Stopping…");
}
