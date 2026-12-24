//! Performance, meter response. Drive the same track and load as the visible
//! trial, faster than the display can redraw. Wall time here is controlled.
//! This is evidence of event ordering under load, never of GPU latency.
use super::super::live::tests::{apply as edit, divider, sense, values};
use super::*;
use lince_ailuros_project::session::{Edit, Session, sha256_hex};
use std::cell::Cell;
use std::rc::Rc;

fn loaded_track() -> (Session, Live) {
    // Use the divider's three labelled terminals as the potentiometer. The
    // two fixed resistors must be absent, including their parallel conductance.
    const SHEET: &str = "electronics/divider.kicad_sch";
    let mut session = divider();
    let (path, model) = crate::driver::ailuros_project::test_linear_track();
    let digest = sha256_hex(&model);
    let sheet = std::str::from_utf8(session.bytes_of(SHEET).unwrap()).unwrap();
    let first_r = sheet
        .find(r#"  (symbol (lib_id "Ailuros:R_Test")"#)
        .unwrap();
    let wires = sheet[first_r..].find("  (wire ").unwrap();
    let header = sheet[..first_r].replace(
        r#"(property "Value" "J1_Test""#,
        &format!(
            r#"(property "Ailuros Model" "{path}#1" (at 30.48 50.8 0) (hide yes))
    (property "Ailuros Model Pins" "1=VIN,2=SENSE,3=RET" (at 30.48 50.8 0) (hide yes))
    (property "Ailuros Model Digest" "{digest}" (at 30.48 50.8 0) (hide yes))
    (property "Value" "10k""#
        ),
    );
    let bytes = (header + &sheet[first_r + wires..]).into_bytes();
    edit(
        &mut session,
        Edit::Batch(vec![
            Edit::Source { path, bytes: model },
            Edit::Source {
                path: SHEET.to_owned(),
                bytes,
            },
        ]),
    );
    let mut live = Live::build(&session, Which::AsDrawn, &values()).unwrap();
    live.observe(sense(&live, &session), Some(10_000.)).unwrap();
    (session, live)
}

#[test]
fn loaded_meter_burst_keeps_every_turn_and_the_timed_release() {
    const MS: u64 = 1_000_000;
    const KNOB: &str = "J1 position";
    let (_session, live) = loaded_track();
    let wall = Rc::new(Cell::new(0u64));
    let cost = Rc::new(Cell::new(0u64));
    let (clock, each) = (wall.clone(), cost.clone());
    let mut run = Run::new(Box::new(move || {
        let t = clock.get();
        clock.set(t + each.get());
        t
    }));
    let reading = || live.meter().unwrap().unwrap();
    run.follow(&live, false);
    assert_eq!(run.setting(KNOB), Some(Value::Real(0.5)));
    assert!((reading() - 2.).abs() < 1e-9);

    // Overload the solver with a release due partway through the gesture.
    // One slice costs 3 ms against a budget of 8 ms per catch-up.
    wall.set(MS);
    let (press, release) = run
        .momentary(SUPPLY_SETPOINT, Some(Value::Real(4.)), 4_200_000)
        .unwrap();
    assert_eq!(release.time, 5_200_000);
    run.shown();
    run.begin(KNOB);
    wall.set(1_000 * MS);
    cost.set(3 * MS);
    let mut applied = Vec::new();
    let mut observations = Vec::new();
    let mut held = 0;
    for change in 0..100 {
        let target = wall.get();
        let position = if change % 2 == 0 { 0.25 } else { 0.75 };
        let value = Value::Real(position);
        let accepted = run.apply(KNOB, value, POINTER).unwrap();
        assert_eq!((accepted.stamp.time, accepted.value), (run.now(), value));
        assert_eq!(run.setting(KNOB), Some(value));
        applied.push(accepted);
        let pending = run.authority.pending().map(|(s, _)| s).collect::<Vec<_>>();
        let supply = if run.now() < release.time {
            assert_eq!(pending, [release]);
            held += 1;
            4.
        } else {
            assert!(pending.is_empty());
            5.
        };
        // Independent loaded divider: lower half in parallel with the meter.
        let lower = 10_000. * position / (1. + position);
        let want = supply * lower / (lower + 10_000. * (1. - position));
        let volts = reading();
        assert!(
            (volts - want).abs() < 1e-9,
            "turn {change}: {volts} vs {want}"
        );
        assert_eq!(run.backlog(), target - run.now());
        // The two halves share a group. Count one solve for each turn,
        // plus the supply press and its release once the clock reaches it.
        let solves = wired(&run.wiring).control_solves;
        assert_eq!(solves, change + 2 + u64::from(pending.is_empty()));
        let oldest = pending.first().map(|s| wall.get().saturating_sub(s.time));
        if change % 10 == 9 {
            run.shown();
        }
        let age = wall.get() - run.shown.unwrap();
        assert!(
            run.timing()
                .contains(&format!("reading shown {} old", ms(age)))
        );
        observations.push(serde_json::json!({
            "turn":change+1, "position":position, "volts":volts,
            "applied_ns":run.now(), "backlog_ns":run.backlog(),
            "control_solves":solves,
            "oldest_pending_ns":oldest, "displayed_age_ns":age,
        }));
    }
    assert!(
        (1..100).contains(&held),
        "release must occur inside the burst"
    );
    assert_eq!(run.end().unwrap().samples, applied);
    cost.set(0);
    run.catch_up().unwrap();
    assert_eq!((run.now(), run.backlog()), (wall.get(), 0));
    assert_eq!(run.authority.pending().count(), 0);
    let journal: Vec<_> = run.authority.journal().cloned().collect();
    assert_eq!(journal.len(), 102);
    assert_eq!(wired(&run.wiring).control_solves, 102);
    assert_eq!(journal[0], press);
    assert_eq!(journal[1..1 + held], applied[..held]);
    assert_eq!(journal[1 + held].stamp, release);
    assert_eq!(journal[1 + held].value, Value::Real(5.));
    assert_eq!(journal[2 + held..], applied[held..]);
    assert!((reading() - 60. / 19.).abs() < 1e-9);
    println!("meter-burst {}", serde_json::Value::Array(observations));
}
