//! Following one load through the machine: `drive_rail` and `drive_detail`.
//!
//! The steady drive is solved in the *same* electrical group as its supply path — the winding
//! resistance in series with the opposing back EMF — so the rail and the load settle together.
//! The terminal voltage is never sent to a separate activity that feeds current straight back.

use lince_network_solver::{
    Error,
    equivalent::Output,
    motor::{Availability, Boundary, Coupling, Drive, Location, Question, Reading, Wiring},
    policy::budget::{Decision, Pin, Policy},
    transition::Fidelity,
};

/// At or above this synthetic threshold an ideal observer at the motor terminals reports the
/// rail available.
const THRESHOLD: f64 = 4.65;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

/// The published row for one imposed speed: EMF, current, rail, loop heat, winding heat,
/// mechanical output, source power and availability.
struct Row {
    radians_per_s: f64,
    back_emf_v: f64,
    amps: f64,
    rail_volts: f64,
    loop_watts: f64,
    winding_watts: f64,
    mechanical_watts: f64,
    source_watts: f64,
    available: Availability,
}

const ROWS: [Row; 2] = [
    Row {
        radians_per_s: 100.,
        back_emf_v: 2.,
        amps: 1.5,
        rail_volts: 4.70,
        loop_watts: 0.45,
        winding_watts: 4.05,
        mechanical_watts: 3.00,
        source_watts: 7.50,
        available: Availability::Available,
    },
    Row {
        radians_per_s: 50.,
        back_emf_v: 1.,
        amps: 2.0,
        rail_volts: 4.60,
        loop_watts: 0.80,
        winding_watts: 7.20,
        mechanical_watts: 2.00,
        source_watts: 10.00,
        available: Availability::Unavailable,
    },
];

/// Check one reading against a published row. 1 mA, 1 mV and 1 mW, with a power-balance
/// residual no greater than 1 mW.
fn check(reading: Reading, row: &Row) {
    close(reading.radians_per_s, row.radians_per_s, 1e-9);
    close(reading.back_emf_v, row.back_emf_v, 1e-3);
    close(reading.amps, row.amps, 1e-3);
    close(reading.rail_volts, row.rail_volts, 1e-3);
    close(reading.loop_watts, row.loop_watts, 1e-3);
    close(reading.winding_watts, row.winding_watts, 1e-3);
    close(reading.mechanical_watts, row.mechanical_watts, 1e-3);
    close(reading.source_watts, row.source_watts, 1e-3);
    // The stand absorbs the shaft work and no stored energy changes, so the balance closes.
    close(reading.residual_watts, 0., 1e-3);
    // The torque constant is the back-EMF constant in SI: 0.020 N·m/A.
    close(reading.torque_nm, 0.020 * row.amps, 1e-3);
}

#[test]
fn drive_rail() {
    let drive = Drive::default();
    assert_eq!(drive.supply_volts, 5.);
    assert_eq!(drive.loop_ohms, 0.20);
    assert_eq!(drive.winding_ohms, 1.80);
    assert_eq!(drive.volts_per_radian_per_s, 0.020);
    assert_eq!(drive.newton_metres_per_amp, 0.020);

    let mut stand = drive
        .on_stand(
            Wiring::bench(),
            Boundary::ImposedSpeed {
                radians_per_s: ROWS[0].radians_per_s,
            },
        )
        .unwrap();
    // The winding and its supply path are one group: the rail and the load settle together.
    assert!(stand.group().unknowns() > 0);

    for row in &ROWS {
        stand.set_speed(row.radians_per_s).unwrap();
        let reading = stand.reading().unwrap();
        check(reading, row);
        // `I = (5 − EMF) / (0.20 + 1.80)` computed independently.
        close(reading.amps, (5. - row.back_emf_v) / 2., 1e-3);
        close(reading.rail_volts, 5. - 0.20 * reading.amps, 1e-3);
        // An ideal observer at the terminals draws no current.
        let before = stand.reading().unwrap().amps;
        let (availability, warning) = stand.observe(THRESHOLD).unwrap();
        assert_eq!(availability, row.available);
        close(stand.reading().unwrap().amps, before, 0.);
        match (row.available, warning) {
            (Availability::Available, None) => {}
            (Availability::Unavailable, Some(warning)) => {
                // The warning leads to its waveform, current, loop resistance and shaft state.
                close(warning.rail_volts, row.rail_volts, 1e-3);
                close(warning.threshold_volts, THRESHOLD, 0.);
                close(warning.amps, row.amps, 1e-3);
                close(warning.loop_ohms, 0.20, 1e-12);
                assert_eq!(
                    warning.shaft,
                    Boundary::ImposedSpeed {
                        radians_per_s: row.radians_per_s
                    }
                );
                assert_eq!(warning.waveform.len(), 1);
                close(warning.waveform[0].1, row.rail_volts, 1e-3);
            }
            (expected, got) => panic!("{expected:?} came with {got:?}"),
        }
        // Each loss goes to its own location, exactly once, so nothing is double-counted.
        let losses = stand.losses();
        assert_eq!(losses.len(), 2);
        assert_eq!(losses[0].0, Location::SupplyLoop);
        assert_eq!(losses[1].0, Location::Winding);
        close(losses[0].1, row.loop_watts, 1e-3);
        close(losses[1].1, row.winding_watts, 1e-3);
        close(
            losses.iter().map(|(_, w)| w).sum::<f64>(),
            row.loop_watts + row.winding_watts,
            1e-3,
        );
    }

    // The replacement conductor at the slower speed: 0.10 Ω gives `4 / 1.90` A and about
    // 4.78947 V, and availability is restored.
    stand.set_speed(50.).unwrap();
    let constant_prediction = stand.reading().unwrap().amps;
    close(constant_prediction, 2.0, 1e-3);
    stand.set_loop_ohms(0.10).unwrap();
    let after = stand.reading().unwrap();
    close(after.amps, 4. / 1.90, 1e-3);
    close(after.rail_volts, 4.789_47, 1e-3);
    close(after.rail_volts, 5. - 0.10 * after.amps, 1e-3);
    close(after.residual_watts, 0., 1e-3);
    assert_eq!(stand.observe(THRESHOLD).unwrap().0, Availability::Available);
    // Reusing the constant 2 A prediction would give 4.80 V and miss the motor's response.
    assert!(
        (after.amps - constant_prediction).abs() > 1e-3,
        "the current must be recomputed, not reused: {} A",
        after.amps
    );
    assert!((after.rail_volts - 4.80).abs() > 1e-3);

    // An instantaneous directed loop between two activities is refused, and the shared group is
    // admitted. A hidden one-tick delay would change the experiment.
    assert_eq!(Coupling::SharedGroup.admit(), Ok(()));
    assert_eq!(Coupling::ExchangeInterval { ns: 25 }.admit(), Ok(()));
    assert!(matches!(
        Coupling::ExchangeInterval { ns: 0 }.admit(),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        Coupling::ZeroDelaySignalLoop.admit(),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn drive_detail() {
    let drive = Drive::default();
    for row in &ROWS {
        // The resolved drive first, for the reference.
        let resolved = drive
            .on_stand(
                Wiring::bench(),
                Boundary::ImposedSpeed {
                    radians_per_s: row.radians_per_s,
                },
            )
            .unwrap();
        let reference = resolved.reading().unwrap();
        check(reference, row);
        assert_eq!(resolved.observe(THRESHOLD).unwrap().0, row.available);
        let resolved_unknowns = resolved.group().unknowns();
        assert!(resolved_unknowns > 0);
        // The winding solver is genuinely unloaded, not merely ignored: it is dropped here and
        // the reduced model that answers below owns no group at all.
        drop(resolved);

        let reduced = drive.reduced(row.radians_per_s).unwrap();
        assert_eq!(reduced.solver_unknowns(), 0);

        // The actual terminal voltage is the input; the current, torque and separate heat
        // contributions come back.
        let draw = reduced.at_terminal(row.rail_volts).unwrap();
        close(draw.amps, row.amps, 1e-3);
        close(draw.torque_nm, 0.020 * row.amps, 1e-3);
        close(draw.winding_watts, row.winding_watts, 1e-3);
        close(draw.mechanical_watts, row.mechanical_watts, 1e-3);

        // It reproduces the rail, the observer state and the power balance within the same
        // bounds as the resolved drive.
        let substitute = reduced.on_supply(5., 0.20).unwrap();
        check(substitute, row);
        close(substitute.rail_volts, reference.rail_volts, 1e-3);
        close(substitute.amps, reference.amps, 1e-3);
        close(substitute.source_watts, reference.source_watts, 1e-3);
        assert_eq!(reduced.observe(5., 0.20, THRESHOLD).unwrap(), row.available);
        // Each loss once, at its own location.
        let losses = reduced.losses(5., 0.20).unwrap();
        assert_eq!(
            losses.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
            [Location::SupplyLoop, Location::Winding]
        );
        close(losses[0].1, row.loop_watts, 1e-3);
        close(losses[1].1, row.winding_watts, 1e-3);
    }

    // The 0.10 Ω conductor change, repeated on the reduced model.
    let reduced = drive.reduced(50.).unwrap();
    let changed = reduced.on_supply(5., 0.10).unwrap();
    let amps = 4. / 1.90;
    close(changed.amps, amps, 1e-3);
    close(changed.rail_volts, 5. - 0.10 * amps, 1e-3);
    close(changed.loop_watts, 0.10 * amps * amps, 1e-3);
    close(changed.winding_watts, 1.80 * amps * amps, 1e-3);
    close(changed.mechanical_watts, 0.020 * amps * 50., 1e-3);
    close(changed.source_watts, 5. * amps, 1e-3);
    close(changed.residual_watts, 0., 1e-3);
    assert_eq!(
        reduced.observe(5., 0.10, THRESHOLD).unwrap(),
        Availability::Available
    );

    // The steady substitute answers the steady questions and refuses a startup transient with
    // its reason; the resolved stand, also steady, refuses it for the same reason.
    for question in [Question::SteadyRail, Question::Torque, Question::Losses] {
        assert_eq!(reduced.admits(question), Ok(()));
    }
    let refusal = reduced.admits(Question::Startup).unwrap_err();
    assert!(
        refusal.contains("startup transient") && refusal.contains("resolved drive"),
        "{refusal}"
    );
    let stand = drive
        .on_stand(
            Wiring::bench(),
            Boundary::ImposedSpeed { radians_per_s: 50. },
        )
        .unwrap();
    assert!(stand.admits(Question::Startup).is_err());

    // The refusal is routed through the same policy the rest of simulation detail uses: the
    // demanded transient is a required output, so detail is required immediately. A pin to the
    // reduced model is a conflict the caller must resolve, never a silent downgrade.
    let mut policy = Policy::prepared(0);
    for at in [0, 1_000_000, 5_000_000] {
        policy.observe(at, 90);
    }
    assert_eq!(policy.level(), Fidelity::Reduced);
    if reduced.admits(Question::Startup).is_err() {
        assert_eq!(policy.require(Output::InternalNode), Decision::Detail);
    }
    assert_eq!(policy.level(), Fidelity::Detailed);
    let mut pinned = Policy::prepared(0);
    pinned.pin = Pin::Reduced;
    assert_eq!(
        pinned.require(Output::InternalNode),
        Decision::Defer { reason: "pinned" }
    );
}
