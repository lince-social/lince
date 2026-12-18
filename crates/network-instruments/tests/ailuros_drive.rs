//! A control on the common simulation clock (Workbench "Schedule controls on the common
//! simulation clock", Ailuros 17 "Keep one clock authority").
//!
//! The divider — 5 V across two 1 kΩ arms, SENSE on node 2 — stands on one clock authority as a
//! bench. The R2 knob and the supply setpoint are driven inputs of the bench. Each value lands at
//! its exact stamp: SENSE reads 5 × 1000 / 2000 = 2.5 V a nanosecond before the knob turns, then
//! 5 × 2000 / 3000 = 10/3 V at the knob's instant, then 3 × 2000 / 3000 = 2 V once the setpoint
//! drops to 3 V. Divider arithmetic by hand, not the solver's own numbers.

use lince_kernel::master::{Authority, ClockError};
use lince_kernel::{Stamp, StepError, Stepping, Value};
use lince_network_instruments::solver::{Element, Group, Model, groups};
use lince_network_instruments::{Bench, Fault, Probe, Setting};

const SUPPLY: u64 = 0;
const R1: u64 = 1;
const R2: u64 = 2;
const STORE: u64 = 3;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}

fn divider() -> Group {
    groups(
        17,
        1,
        &[
            element(SUPPLY, 1, 0, Model::Voltage { volts: 5. }),
            element(R1, 1, 2, Model::Resistor { ohms: 1000. }),
            element(R2, 2, 0, Model::Resistor { ohms: 1000. }),
            // A charged capacitor behind its own resistor: no control sets it, and the ideal
            // supply holds node 1 whatever it draws.
            element(4, 1, 3, Model::Resistor { ohms: 1000. }),
            element(
                STORE,
                3,
                0,
                Model::Capacitor {
                    farads: 1e-9,
                    initial_volts: 5.,
                },
            ),
        ],
        &[0],
    )
    .unwrap()
    .remove(0)
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

fn sense(run: &Authority, bench: u32, probe: u16) -> f64 {
    run.master()
        .domain(bench)
        .and_then(|d| d.output(probe))
        .and_then(Value::as_real)
        .expect("a reading")
}

#[test]
fn a_driven_input_lands_at_its_exact_stamp_on_the_common_clock() {
    let mut bench = Bench::new("Divider", divider());
    let probe = bench.attach(Probe::ideal("SENSE", 2, 0)).unwrap();
    let knob = bench.drive(R2, "R2 knob").expect("R2 is a resistor");
    let setpoint = bench.drive(SUPPLY, "Supply setpoint").expect("a source");
    // A probe keeps its id as its port; each control takes a place of its own.
    assert_eq!((probe, knob, setpoint), (0, 1, 2));
    assert_eq!(bench.driven(knob).map(|d| d.setting), Some(Setting::Ohms));
    // Only an element with a value a control sets can be driven.
    assert_eq!(bench.drive(STORE, "C"), Err(Fault::Undrivable(STORE)));
    assert_eq!(bench.drive(99, "nothing"), Err(Fault::Undrivable(99)));

    let mut run = Authority::new("divider bench");
    let d = run.add(Box::new(bench), "divider-rev-1");
    let hand = run.source("R2 knob");
    let panel = run.source("supply panel");
    let turned = run
        .schedule(1_000_000, hand, d, knob, Value::Real(2000.), "R2 knob turn")
        .expect("turn");
    let dropped = run
        .schedule(2_000_000, panel, d, setpoint, Value::Real(3.), "setpoint")
        .expect("setpoint");
    // A probe is an output and the knob takes ohms, not a switch state.
    assert!(matches!(
        run.schedule(1_500_000, hand, d, probe as u16, Value::Real(1.), "probe"),
        Err(ClockError::Port {
            error: StepError::NotAnInput(0),
            ..
        })
    ));
    assert!(matches!(
        run.schedule(1_500_000, hand, d, knob, Value::Bool(true), "kind"),
        Err(ClockError::Port {
            error: StepError::WrongType { .. },
            ..
        })
    ));
    let before = run.checkpoint();

    run.advance_to(999_999).expect("before the turn");
    close(sense(&run, d, 0), 2.5, 1e-6);
    let at = run.advance_to(1_000_000).expect("the turn");
    assert_eq!(at.delivered, vec![turned]);
    assert_eq!(turned, Stamp::new(1_000_000, 0, hand));
    assert_eq!(run.master().domain(d).map(|b| b.now()), Some(1_000_000));
    close(sense(&run, d, 0), 10. / 3., 1e-6);
    run.advance_to(2_000_000).expect("the setpoint");
    close(sense(&run, d, 0), 2., 1e-6);
    let journal: Vec<_> = run.journal().cloned().collect();
    assert_eq!(
        journal.iter().map(|a| a.stamp).collect::<Vec<_>>(),
        vec![turned, dropped]
    );
    assert_eq!(journal[0].occurrence, "R2 knob turn");
    assert_eq!(journal[1].source, "supply panel");

    // A resistance that is not positive is refused at its stamp and leaves the circuit as it was.
    run.schedule(2_500_000, hand, d, knob, Value::Real(-5.), "bad turn")
        .expect("a real for a real port");
    assert!(matches!(
        run.advance_to(3_000_000),
        Err(ClockError::Settle { at, .. }) if at.time == 2_500_000
    ));
    close(sense(&run, d, 0), 2., 1e-6);
    run.advance_to(3_000_000)
        .expect("the refused turn is not tried again");
    close(sense(&run, d, 0), 2., 1e-6);

    // Back to the start: the journal replays the same two controls to the same reading.
    run.restore(&before).expect("restore");
    run.advance_to(2_000_000).expect("replay");
    assert_eq!(run.journal().cloned().collect::<Vec<_>>(), journal);
    close(sense(&run, d, 0), 2., 1e-6);
}
