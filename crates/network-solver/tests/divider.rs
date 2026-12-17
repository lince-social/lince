//! The divider checks: `loaded_probe`, `divider_tolerance` and `bridge_from_blank`.
//!
//! **Sign convention.** [`Group::amps`] returns the branch current from terminal `a` to terminal
//! `b` *inside* the element. For a source wired `a = VIN`, `b = RET`, that is the current into
//! its positive terminal, which is negative while it delivers. The current delivered is its
//! negation, so every expectation below states which of the two it means.

use lince_network_solver::{Element, Group, Model, groups};

const VIN: u64 = 1;
const SENSE: u64 = 2;
const RET: u64 = 0;
const SUPPLY: u64 = 0;
const R1: u64 = 1;
const R2: u64 = 2;
const RMETER: u64 = 3;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}
fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

/// The three board nets, VIN–SENSE–RET, with an ideal 5 V source across them.
fn board(above: f64, below: f64) -> Group {
    groups(
        13,
        1,
        &[
            element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
            element(R1, VIN, SENSE, r(above)),
            element(R2, SENSE, RET, r(below)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0)
}

#[test]
fn loaded_probe_recovers_the_ideal_reading_without_changing_the_nets() {
    let mut g = board(1000., 1000.);
    let board_nets: Vec<(u64, u64, u64)> = g.elements().iter().map(|e| (e.id, e.a, e.b)).collect();

    // Ideal probe: 2.500000 V, and −2.500000 mA into the source's positive terminal.
    close(g.volts(SENSE).unwrap(), 2.500_000, 1e-3);
    close(g.amps(SUPPLY).unwrap(), -0.002_500_000, 1e-6);
    assert!(
        g.amps(SUPPLY).unwrap() < 0.,
        "the report into the positive terminal is negative while the source delivers"
    );
    close(-g.amps(SUPPLY).unwrap(), 0.002_500_000, 1e-6);

    // A 1 kΩ meter puts R2 in parallel with itself: 500 Ω, 5/3 V and −10/3 mA.
    g.insert(g.revision(), element(RMETER, SENSE, RET, r(1000.)))
        .unwrap();
    close(1000. * 1000. / 2000., 500., 1e-12);
    close(g.volts(SENSE).unwrap(), 5. / 3., 1e-3);
    close(g.amps(SUPPLY).unwrap(), -10. / 3. * 1e-3, 1e-6);

    // Removing the meter recovers the first result, and the three board nets are untouched.
    g.remove(g.revision(), RMETER).unwrap();
    close(g.volts(SENSE).unwrap(), 2.500_000, 1e-3);
    close(g.amps(SUPPLY).unwrap(), -0.002_500_000, 1e-6);
    let after: Vec<(u64, u64, u64)> = g.elements().iter().map(|e| (e.id, e.a, e.b)).collect();
    assert_eq!(after, board_nets, "the topology itself must be unchanged");
    for net in [VIN, SENSE, RET] {
        assert!(g.has_node(net), "net {net} must still be part of the group");
    }
}

#[test]
fn divider_tolerance_bounds_come_from_the_four_corners() {
    // Three quantities kept apart: the component spread, the measurement uncertainty of a
    // reading, and the solver's own numerical tolerance. Only the last one is applied to the
    // analytic comparison below.
    let component_spread = 0.01; // ±1 % on each 1 kΩ endpoint
    let measurement_uncertainty = 0.002; // ±2 mV on a stated reading
    let numerical_tolerance = 0.001; // 1 mV on the solver against the analytic value

    // All four combinations of endpoints. For a monotone divider these are worst-case bounds;
    // a random sweep inside the spread cannot establish them, only sample them.
    let endpoints = [990., 1010.];
    close(endpoints[0], 1000. * (1. - component_spread), 1e-9);
    close(endpoints[1], 1000. * (1. + component_spread), 1e-9);
    let corners = [
        (1010., 990., 2.475),
        (990., 1010., 2.525),
        (1010., 1010., 2.500),
        (990., 990., 2.500),
    ];
    let mut lower = f64::INFINITY;
    let mut upper = f64::NEG_INFINITY;
    for (above, below) in endpoints
        .into_iter()
        .flat_map(|a| endpoints.into_iter().map(move |b| (a, b)))
    {
        let volts = board(above, below).volts(SENSE).unwrap();
        close(volts, 5. * below / (above + below), numerical_tolerance);
        lower = lower.min(volts);
        upper = upper.max(volts);
    }
    close(lower, 2.475, numerical_tolerance);
    close(upper, 2.525, numerical_tolerance);
    for (above, below, expected) in corners {
        close(
            board(above, below).volts(SENSE).unwrap(),
            expected,
            numerical_tolerance,
        );
    }

    // A reading is a stated interval against those bounds: inside, outside, or straddling the
    // boundary and leaving the decision open.
    let verdict = |reading: f64| -> &'static str {
        let (low, high) = (
            reading - measurement_uncertainty,
            reading + measurement_uncertainty,
        );
        if low >= lower && high <= upper {
            "inside"
        } else if high < lower || low > upper {
            "outside"
        } else {
            "open"
        }
    };
    assert_eq!(verdict(2.510), "inside");
    assert_eq!(verdict(2.530), "outside");
    assert_eq!(verdict(2.525), "open");
}

#[test]
fn bridge_from_blank_cannot_be_two_isolated_dividers() {
    const A: u64 = 1;
    const B: u64 = 2;
    const EMPTY: u64 = 9;
    const LEFT_UPPER: u64 = 1;
    const LEFT_LOWER: u64 = 2;
    const RIGHT_UPPER: u64 = 3;
    const RIGHT_LOWER: u64 = 4;
    const BRIDGE: u64 = 5;
    const RAIL: u64 = 3;

    // An ideal 6 V source; 2 kΩ above A with 3 kΩ below it, and 3 kΩ above B with 2 kΩ below.
    let network = |ohms: [f64; 5], bridge_to: Option<u64>| {
        let mut parts = vec![
            element(SUPPLY, RAIL, RET, Model::Voltage { volts: 6. }),
            element(LEFT_UPPER, RAIL, A, r(ohms[0])),
            element(LEFT_LOWER, A, RET, r(ohms[1])),
            element(RIGHT_UPPER, RAIL, B, r(ohms[2])),
            element(RIGHT_LOWER, B, RET, r(ohms[3])),
        ];
        if let Some(far) = bridge_to {
            parts.push(element(BRIDGE, A, far, r(ohms[4])));
        }
        groups(13, 1, &parts, &[RET]).unwrap().remove(0)
    };
    let nominal = [2000., 3000., 3000., 2000., 6000.];

    // No bridge: two independent dividers.
    let open = network(nominal, None);
    close(open.volts(A).unwrap(), 3.6, 1e-3);
    close(open.volts(B).unwrap(), 2.4, 1e-3);

    // Each unloaded side has a 1.2 kΩ source resistance; the 1.2 V difference divides by
    // 1.2 kΩ + 6 kΩ + 1.2 kΩ = 8.4 kΩ.
    close(2000. * 3000. / 5000., 1200., 1e-9);
    let bridged = network(nominal, Some(B));
    close(bridged.volts(A).unwrap(), 24. / 7., 1e-3);
    close(bridged.volts(B).unwrap(), 18. / 7., 1e-3);
    close(bridged.amps(BRIDGE).unwrap(), 1.2 / 8400., 1e-6);
    close(bridged.amps(BRIDGE).unwrap(), 1e-3 / 7., 1e-6);

    // One end moved to an empty row: the bridge carries nothing and both sides recover.
    let moved = network(nominal, Some(EMPTY));
    close(moved.volts(A).unwrap(), 3.6, 1e-3);
    close(moved.volts(B).unwrap(), 2.4, 1e-3);
    close(moved.amps(BRIDGE).unwrap(), 0., 1e-6);

    // Seeded variation of the five positive resistances, with the two open voltages and source
    // resistances recomputed independently. The first failing input is retained.
    let mut seed = 0x5156_1BF1_u64;
    let mut next = || {
        // A deterministic 64-bit xorshift, so the sweep is the same on every machine.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        0.5 + 1.5 * ((seed >> 11) as f64 / (1_u64 << 53) as f64)
    };
    let mut first_failure: Option<String> = None;
    for _ in 0..64 {
        let ohms = [
            nominal[0] * next(),
            nominal[1] * next(),
            nominal[2] * next(),
            nominal[3] * next(),
            nominal[4] * next(),
        ];
        assert!(ohms.iter().all(|&v| v > 0.));
        let open_a = 6. * ohms[1] / (ohms[0] + ohms[1]);
        let open_b = 6. * ohms[3] / (ohms[2] + ohms[3]);
        let source_a = ohms[0] * ohms[1] / (ohms[0] + ohms[1]);
        let source_b = ohms[2] * ohms[3] / (ohms[2] + ohms[3]);
        let amps = (open_a - open_b) / (source_a + ohms[4] + source_b);
        let expected = (open_a - source_a * amps, open_b + source_b * amps, amps);
        let g = network(ohms, Some(B));
        let got = (
            g.volts(A).unwrap(),
            g.volts(B).unwrap(),
            g.amps(BRIDGE).unwrap(),
        );
        let failure = if (got.0 - expected.0).abs() > 1e-3 {
            Some(format!("A reads {} against {}", got.0, expected.0))
        } else if (got.1 - expected.1).abs() > 1e-3 {
            Some(format!("B reads {} against {}", got.1, expected.1))
        } else if (got.2 - expected.2).abs() > 1e-6 {
            Some(format!(
                "the bridge carries {} against {}",
                got.2, expected.2
            ))
        } else {
            None
        };
        if let Some(why) = failure
            && first_failure.is_none()
        {
            first_failure = Some(format!("{ohms:?}: {why}"));
        }
    }
    if let Some(why) = first_failure {
        panic!("{why}");
    }
}
