//! Bench instruments and the terminal equivalents: `divider_equivalent`, `lamp_equivalent`,
//! `bench_source`, `sampled_gate`, `bench_limits` and `diode_curve`.
//!
//! Nodes are VIN = 1, SENSE = 2 and RET = 0 throughout, with ANODE = 3 and THERM = 4 where the
//! lamp and the thermal ladder need them. Positive supply current is the current the source
//! delivers, so the solver report into its positive terminal is reversed.

use lince_network_solver::{
    Element, Error, Group, Model, Monitor,
    equivalent::{self, Measured, Output, Work},
    groups,
    transition::Fidelity,
};
use std::collections::BTreeSet;

const VIN: u64 = 1;
const SENSE: u64 = 2;
const RET: u64 = 0;
/// The lamp's LED anode, and the one node of the thermal ladder the heat check puts up.
const ANODE: u64 = 3;
const THERM: u64 = 4;
const SUPPLY: u64 = 0;
const UPPER: u64 = 1;
const LOWER: u64 = 2;
const METER: u64 = 10;
const LOAD: u64 = 11;
/// The lamp's own elements: the driver at VIN, the feedback leg VIN–SENSE–RET that makes the
/// oscillation, and the LED branch VIN–ANODE–RET.
const DRIVER: u64 = 0;
const FEEDBACK: u64 = 1;
const TIMING: u64 = 2;
const SERIES: u64 = 3;
const LED: u64 = 4;
/// The heat element of the thermal check, and the thermal resistance it drives.
const HEAT: u64 = 5;
const LADDER: u64 = 6;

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

/// The selected divider with its ideal 5 V source inside it, exposing SENSE and RET.
fn divider() -> Group {
    groups(
        13,
        1,
        &[
            element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
            element(UPPER, VIN, SENSE, r(1000.)),
            element(LOWER, SENSE, RET, r(1000.)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0)
}

/// Read SENSE with an ideal probe, with a 1 kΩ meter and with a held-out 2 kΩ load, connecting
/// and removing each one. Returns the three voltages and the current through the 2 kΩ load.
fn readings(g: &mut Group) -> (f64, f64, f64, f64) {
    let ideal = g.volts(SENSE).unwrap();
    g.insert(g.revision(), element(METER, SENSE, RET, r(1000.)))
        .unwrap();
    let metered = g.volts(SENSE).unwrap();
    g.remove(g.revision(), METER).unwrap();
    close(g.volts(SENSE).unwrap(), ideal, 1e-12);
    g.insert(g.revision(), element(LOAD, SENSE, RET, r(2000.)))
        .unwrap();
    let loaded = g.volts(SENSE).unwrap();
    let through = g.amps(LOAD).unwrap();
    g.remove(g.revision(), LOAD).unwrap();
    (ideal, metered, loaded, through)
}

#[test]
fn divider_equivalent() {
    let original = divider();
    let thevenin = equivalent::extract(&original, [SENSE, RET]).unwrap();
    close(thevenin.open_volts, 2.500, 1e-3);
    close(thevenin.ohms, 500., 1e-6);
    assert_eq!(thevenin.terminals, [SENSE, RET]);

    assert_eq!(thevenin.covers.terminals, [SENSE, RET]);
    assert_eq!(thevenin.covers.analyses, ["dc"]);
    assert!(
        thevenin
            .covers
            .conditions
            .contains("no frequency, transient, noise or temperature coverage"),
        "{}",
        thevenin.covers.conditions
    );
    assert!(!thevenin.covers.small_signal);
    assert!(thevenin.covers.operating_point.is_empty());
    assert!(
        thevenin
            .covers
            .conditions
            .contains("linear resistive interior"),
        "{}",
        thevenin.covers.conditions
    );

    assert!(thevenin.supplies(Output::TerminalVoltage));
    assert!(thevenin.supplies(Output::TerminalCurrent));
    assert!(!thevenin.supplies(Output::SourceCurrent));
    assert!(!thevenin.supplies(Output::InternalNode));

    let mut substitute = divider();
    let revision = substitute.revision();
    let inner = BTreeSet::from([SUPPLY, UPPER, LOWER]);
    equivalent::substitute(&mut substitute, revision, &inner, &thevenin).unwrap();
    assert_eq!(substitute.revision(), revision + 1);
    assert_eq!(substitute.elements().len(), 2);
    assert!(!substitute.has_node(VIN));

    let mut plain = divider();
    for (name, group) in [("original", &mut plain), ("substitute", &mut substitute)] {
        let (ideal, metered, loaded, through) = readings(group);
        close(ideal, 2.500, 1e-3);
        close(metered, 5. / 3., 1e-3);
        close(loaded, 2.000, 1e-3);
        close(through, 0.001, 1e-6);
        assert!(metered < ideal, "{name} must react to connecting the meter");
        assert!(loaded < ideal, "{name} must react to the held-out load");
    }

    let open = divider();
    close(-open.amps(SUPPLY).unwrap(), 0.0025, 1e-6);
    let generated = substitute
        .elements()
        .into_iter()
        .find(|e| matches!(e.model, Model::Voltage { .. }))
        .expect("the substitute owns one ideal source");
    close(substitute.amps(generated.id).unwrap(), 0., 1e-6);
    assert!(!thevenin.supplies(Output::SourceCurrent));

    assert_eq!(
        thevenin.select(&[Output::TerminalVoltage, Output::TerminalCurrent]),
        Fidelity::Reduced
    );
    assert_eq!(
        thevenin.select(&[Output::TerminalVoltage, Output::SourceCurrent]),
        Fidelity::Detailed
    );
    assert_eq!(
        thevenin.missing(&[Output::TerminalVoltage, Output::SourceCurrent]),
        [Output::SourceCurrent]
    );
    assert_eq!(thevenin.select(&[Output::InternalNode]), Fidelity::Detailed);

    assert_eq!(thevenin.revision, 1);
    let mut edited = divider();
    let stale = edited.revision();
    edited.edit(stale, LOWER, r(2000.)).unwrap();
    let before = edited.fingerprint();
    assert_eq!(
        equivalent::substitute(&mut edited, stale, &inner, &thevenin),
        Err(Error::StaleRevision {
            expected: stale + 1,
            found: stale,
        })
    );
    let current = edited.revision();
    assert_eq!(
        equivalent::substitute(&mut edited, current, &inner, &thevenin),
        Err(Error::StaleRevision {
            expected: stale + 1,
            found: stale,
        }),
        "old evidence offered at the current revision is still old evidence"
    );
    assert_eq!(edited.fingerprint(), before, "a refusal changes nothing");
    assert_eq!(edited.elements().len(), 3);
    let again = equivalent::extract(&edited, [SENSE, RET]).unwrap();
    close(again.open_volts, 5. * 2000. / 3000., 1e-3);
    close(again.ohms, 1000. * 2000. / 3000., 1e-6);
}

/// A ladder of `sections` series-and-shunt 1 kΩ pairs behind the 5 V source, ending at SENSE.
fn ladder(sections: u64) -> Group {
    let mut parts = vec![element(SUPPLY, 100, RET, Model::Voltage { volts: 5. })];
    for k in 0..sections {
        let (from, to) = (100 + k, if k + 1 == sections { SENSE } else { 101 + k });
        parts.push(element(1000 + 2 * k, from, to, r(1000.)));
        parts.push(element(1001 + 2 * k, to, RET, r(1000.)));
    }
    groups(13, 1, &parts, &[RET]).unwrap().remove(0)
}

#[test]
fn divider_equivalent_measures_work_before_claiming_a_saving() {
    let original = divider();
    let thevenin = equivalent::extract(&original, [SENSE, RET]).unwrap();
    let mut substitute = divider();
    let inner = BTreeSet::from([SUPPLY, UPPER, LOWER]);
    equivalent::substitute(&mut substitute, 1, &inner, &thevenin).unwrap();
    let measured = Measured::of(&original, &substitute);
    assert_eq!(
        measured.original.unknowns, 3,
        "VIN, SENSE and the source current"
    );
    assert_eq!(measured.substitute.unknowns, 3);
    assert_eq!(measured.original.elements, 3);
    assert_eq!(measured.substitute.elements, 2);
    assert_eq!(
        measured.switch, measured.original,
        "one solve of the original's size"
    );
    assert_eq!(
        measured.saving(),
        None,
        "no saving is claimed where the unknowns did not shrink"
    );

    let original = ladder(10);
    let thevenin = equivalent::extract(&original, [SENSE, RET]).unwrap();
    let mut substitute = ladder(10);
    let inner: BTreeSet<u64> = substitute.elements().iter().map(|e| e.id).collect();
    equivalent::substitute(&mut substitute, 1, &inner, &thevenin).unwrap();
    let measured = Measured::of(&original, &substitute);
    assert_eq!(measured.original, Work::of(&original));
    assert_eq!(
        measured.original.unknowns, 12,
        "ten ladder nodes, SENSE and the source current"
    );
    assert_eq!(measured.original.elements, 21);
    let saving = measured.saving().expect("a measured saving");
    assert_eq!(saving.unknowns, 9);
    assert_eq!(saving.elements, 19);
    assert!(saving.retained_bytes > 0);
    let mut plain = ladder(10);
    for (load, ohms) in [(LOAD, 2000.), (METER, 1000.)] {
        for group in [&mut plain, &mut substitute] {
            group
                .insert(group.revision(), element(load, SENSE, RET, r(ohms)))
                .unwrap();
        }
        close(
            substitute.volts(SENSE).unwrap(),
            plain.volts(SENSE).unwrap(),
            1e-3,
        );
        close(
            substitute.amps(load).unwrap(),
            plain.amps(load).unwrap(),
            1e-6,
        );
        for group in [&mut plain, &mut substitute] {
            group.remove(group.revision(), load).unwrap();
        }
    }
}

/// The lamp of `Blink.lingua` with its driver high: a 5 V driver at VIN, the feedback leg
/// VIN–SENSE–RET that makes the oscillation, and the LED branch VIN–ANODE–RET.
///
/// The LED's numbers put the branch at a round operating point: Is·(e²⁰ − 1) = 10 mA at
/// V = 2.000 V, and (5 − 2) V / 300 Ω is that same 10 mA, so the branch solves at exactly
/// 2.000 V and every analytic value below is exact rather than fitted.
fn lamp() -> Group {
    groups(
        13,
        1,
        &[
            element(DRIVER, VIN, RET, Model::Voltage { volts: 5. }),
            element(FEEDBACK, VIN, SENSE, r(72_134.752)),
            element(
                TIMING,
                SENSE,
                RET,
                Model::Capacitor {
                    farads: 10e-6,
                    initial_volts: 5. / 3.,
                },
            ),
            element(SERIES, VIN, ANODE, r(300.)),
            element(
                LED,
                ANODE,
                RET,
                Model::Diode {
                    saturation_amps: 0.01 / (20_f64.exp() - 1.),
                    thermal_volts: 0.10,
                },
            ),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0)
}

/// The terminal current a group delivers into an `ohms` load across ANODE and RET, with the
/// load connected and removed again so the group is left as it was found.
fn terminal_amps(group: &mut Group, ohms: f64) -> f64 {
    group
        .insert(group.revision(), element(LOAD, ANODE, RET, r(ohms)))
        .unwrap();
    let amps = group.amps(LOAD).unwrap();
    group.remove(group.revision(), LOAD).unwrap();
    amps
}

#[test]
fn lamp_equivalent_is_small_signal_and_says_where_it_holds() {
    let original = lamp();
    close(original.volts(ANODE).unwrap(), 2.000, 1e-7);
    close(original.amps(LED).unwrap(), 0.010, 1e-7);

    let thevenin = equivalent::extract(&original, [ANODE, RET]).unwrap();
    let slope_ohms = 0.10 / (0.01 / (20_f64.exp() - 1.) * 20_f64.exp());
    close(slope_ohms, 10.000, 1e-6);
    close(thevenin.open_volts, 2.000, 1e-6);
    close(thevenin.ohms, 300. * slope_ohms / (300. + slope_ohms), 1e-6);
    close(thevenin.ohms, 9.677_419, 1e-6);

    assert!(thevenin.covers.small_signal);
    assert_eq!(
        thevenin
            .covers
            .operating_point
            .keys()
            .copied()
            .collect::<Vec<u64>>(),
        [LED],
        "the diode is the one element that had to be linearised"
    );
    close(thevenin.covers.operating_point[&LED], 2.000, 1e-6);
    assert!(
        thevenin
            .covers
            .conditions
            .contains("valid near that point alone"),
        "{}",
        thevenin.covers.conditions
    );
    assert!(thevenin.supplies(Output::TerminalVoltage));
    assert!(thevenin.supplies(Output::TerminalCurrent));
    assert!(!thevenin.supplies(Output::SourceCurrent));
    assert!(!thevenin.supplies(Output::InternalNode));

    let mut reduced = lamp();
    let revision = reduced.revision();
    let inner = BTreeSet::from([DRIVER, FEEDBACK, TIMING, SERIES, LED]);
    equivalent::substitute(&mut reduced, revision, &inner, &thevenin).unwrap();
    assert_eq!(reduced.elements().len(), 2, "one source and one resistor");
    assert!(!reduced.has_node(SENSE), "the feedback leg left with it");

    let mut measured = lamp();
    for ohms in [100_000., 10_000.] {
        let real = terminal_amps(&mut measured, ohms);
        let model = terminal_amps(&mut reduced, ohms);
        close(model, thevenin.open_volts / (thevenin.ohms + ohms), 1e-12);
        assert!(
            (model - real).abs() <= 1e-4 * real.abs(),
            "a {ohms} Ω load near the point: {model} against {real}"
        );
    }

    let real = terminal_amps(&mut measured, 10.);
    let model = terminal_amps(&mut reduced, 10.);
    close(real, 0.016_129, 1e-5);
    close(model, 2.000 / (thevenin.ohms + 10.), 1e-9);
    close(model, 0.101_639, 1e-5);
    assert!(
        model > 5. * real,
        "far from the point the equivalent must visibly diverge: {model} against {real}"
    );

    close(measured.volts(ANODE).unwrap(), 2.000, 1e-7);
    let again = equivalent::extract(&measured, [ANODE, RET]).unwrap();
    close(again.open_volts, thevenin.open_volts, 1e-7);
    close(again.ohms, thevenin.ohms, 1e-6);
}

#[test]
fn a_cross_domain_heat_source_has_no_two_terminal_equivalent() {
    let g = groups(
        13,
        1,
        &[
            element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
            element(UPPER, VIN, RET, r(1000.)),
            element(HEAT, RET, THERM, Model::Heat { source: UPPER }),
            element(LADDER, THERM, RET, r(2.)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0);
    close(g.watts(UPPER).unwrap(), 0.025, 1e-9);
    close(g.volts(THERM).unwrap(), 0.050, 1e-9);
    let refused = equivalent::extract(&g, [VIN, RET]).expect_err("a heat element is refused");
    match refused {
        Error::Unsupported(why) => assert!(
            why.contains("cross-domain source"),
            "the refusal must name the reason: {why}"
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn bench_source() {
    let bench = |load: Option<f64>| {
        let mut parts = vec![
            element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
            element(UPPER, VIN, SENSE, r(50.)),
        ];
        if let Some(ohms) = load {
            parts.push(element(LOWER, SENSE, RET, r(ohms)));
        }
        groups(13, 1, &parts, &[RET]).unwrap().remove(0)
    };
    let loaded = bench(Some(100.));
    close(loaded.volts(SENSE).unwrap(), 10. / 3., 1e-3);
    close(loaded.amps(LOWER).unwrap(), 1. / 30., 1e-6);
    close(-loaded.amps(SUPPLY).unwrap(), 1. / 30., 1e-6);
    let open = bench(None);
    close(open.volts(SENSE).unwrap(), 5., 1e-3);
    close(open.amps(SUPPLY).unwrap(), 0., 1e-6);

    let shorted = [
        element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
        element(UPPER, VIN, RET, Model::Voltage { volts: 0. }),
    ];
    assert_eq!(groups(13, 1, &shorted, &[RET]).err(), Some(Error::Singular));
    let conflicting: Vec<u64> = shorted
        .iter()
        .filter(|e| (e.a, e.b) == (VIN, RET) && matches!(e.model, Model::Voltage { .. }))
        .map(|e| e.id)
        .collect();
    assert_eq!(conflicting, [SUPPLY, UPPER]);
}

#[test]
fn sampled_gate() {
    let samples = [2.8, 3.0, 2.8, 1.5, 2.8];
    let mut state = false;
    let decoded: Vec<bool> = samples
        .iter()
        .map(|&volts| {
            if volts >= 3.0 {
                state = true;
            } else if volts <= 1.5 {
                state = false;
            }
            state
        })
        .collect();
    assert_eq!(decoded, [false, true, true, false, false]);

    let (on_ohms, off_ohms) = (0.1, 1e12);
    let mut g = groups(
        13,
        1,
        &[
            element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
            element(
                UPPER,
                VIN,
                SENSE,
                Model::Switch {
                    closed: false,
                    on_ohms,
                    off_ohms,
                },
            ),
            element(LOWER, SENSE, RET, r(100.)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0);
    for (tick, &closed) in decoded.iter().enumerate() {
        g.advance_to((tick as u64 + 1) * 1_000_000).unwrap();
        g.edit(
            g.revision(),
            UPPER,
            Model::Switch {
                closed,
                on_ohms,
                off_ohms,
            },
        )
        .unwrap();
        let switch_ohms = if closed { on_ohms } else { off_ohms };
        close(g.amps(LOWER).unwrap(), 5. / (100. + switch_ohms), 1e-6);
    }
}

#[test]
fn bench_limits() {
    let part = || {
        groups(
            13,
            1,
            &[
                element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
                element(UPPER, VIN, RET, r(1000.)),
            ],
            &[RET],
        )
        .unwrap()
        .remove(0)
    };
    let limit = 0.020;
    let dwell = 10_000_000_u64;
    let mut g = part();
    close(g.watts(UPPER).unwrap(), 0.025, 1e-4);
    let conducting = g.amps(UPPER).unwrap();

    let mut held = 0_u64;
    let mut breach = None;
    for tick in 1..=12_u64 {
        let at = tick * 1_000_000;
        g.advance_to(at).unwrap();
        if g.watts(UPPER).unwrap() > limit {
            held += 1_000_000;
        } else {
            held = 0;
        }
        if breach.is_none() && held >= dwell {
            breach = Some(at);
        }
    }
    assert_eq!((breach, None::<&str>), (Some(10_000_000), None));
    close(g.amps(UPPER).unwrap(), conducting, 1e-12);
    close(g.watts(UPPER).unwrap(), 0.025, 1e-4);

    let mut pulsed = part();
    let mut held = 0_u64;
    let mut tripped = None;
    for tick in 1..=20_u64 {
        let at = tick * 1_000_000;
        pulsed.advance_to(at).unwrap();
        if at == 9_000_000 {
            pulsed
                .edit(pulsed.revision(), SUPPLY, Model::Voltage { volts: 0. })
                .unwrap();
        }
        if pulsed.watts(UPPER).unwrap() > limit {
            held += 1_000_000;
        } else {
            held = 0;
        }
        if tripped.is_none() && held >= dwell {
            tripped = Some(at);
        }
    }
    assert_eq!(tripped, None);
}

#[test]
fn diode_curve_signed_current_in_both_orientations() {
    let (saturation_amps, thermal_volts) = (1e-9, 0.025);
    let diode = Model::Diode {
        saturation_amps,
        thermal_volts,
    };
    let published = [
        (-0.10, -9.816_843_611_112_66e-10),
        (0., 0.),
        (0.10, 5.359_815_003_314_423_7e-8),
    ];
    for (volts, expected) in published {
        close(
            saturation_amps * (volts / thermal_volts).exp_m1(),
            expected,
            1e-15,
        );
        let forward = groups(
            13,
            1,
            &[
                element(SUPPLY, VIN, RET, Model::Voltage { volts }),
                element(UPPER, VIN, RET, diode),
            ],
            &[RET],
        )
        .unwrap()
        .remove(0);
        close(forward.amps(UPPER).unwrap(), expected, 1e-12);
        let reversed = groups(
            13,
            1,
            &[
                element(SUPPLY, VIN, RET, Model::Voltage { volts }),
                element(UPPER, RET, VIN, diode),
            ],
            &[RET],
        )
        .unwrap()
        .remove(0);
        close(
            reversed.amps(UPPER).unwrap(),
            saturation_amps * (-volts / thermal_volts).exp_m1(),
            1e-12,
        );
    }
}

#[test]
fn bench_scope() {
    let step = || {
        groups(
            13,
            1,
            &[
                element(SUPPLY, VIN, RET, Model::Voltage { volts: 5. }),
                element(UPPER, VIN, SENSE, r(1000.)),
                element(
                    LOWER,
                    SENSE,
                    RET,
                    Model::Capacitor {
                        farads: 1e-6,
                        initial_volts: 0.,
                    },
                ),
            ],
            &[RET],
        )
        .unwrap()
        .remove(0)
    };

    let solver_events = |g: &mut Group| -> Vec<(u64, f64)> {
        [2.5, 4.0]
            .into_iter()
            .map(|level| {
                g.advance_edges(3_000_000, &[Monitor::rising(SENSE, level)])
                    .unwrap();
                let fired = *g.last_fired().first().expect("the level is reached");
                (fired.at_ns, fired.volts)
            })
            .collect()
    };
    let frames = |g: &mut Group, frame_ns: u64| -> Vec<(u64, f64)> {
        (1..)
            .map(|n| n * frame_ns)
            .take_while(|&at| at <= 3_000_000)
            .map(|at| {
                g.advance_to(at).unwrap();
                (at, g.volts(SENSE).unwrap())
            })
            .collect()
    };

    let mut fast = step();
    let mut slow = step();
    let fast_events = solver_events(&mut fast);
    let slow_events = solver_events(&mut slow);
    assert_eq!(
        fast_events, slow_events,
        "the event order and its stamps are independent of the display rate"
    );
    close(fast_events[0].0 as f64, 693_147., 1000.);
    close(fast_events[1].0 as f64, 1e6 * 5_f64.ln(), 2000.);

    let mut quick = step();
    let mut lazy = step();
    let quick_frames = frames(&mut quick, 100_000);
    let lazy_frames = frames(&mut lazy, 500_000);
    assert_eq!((quick_frames.len(), lazy_frames.len()), (30, 6));
    for &(at, volts) in &lazy_frames {
        let shared = quick_frames
            .iter()
            .find(|(t, _)| *t == at)
            .expect("the slower capture lands on instants the faster one also captured");
        close(volts, shared.1, 1e-3);
        close(volts, 5. * (1. - (-(at as f64) * 1e-9 / 1e-3).exp()), 1e-3);
    }

    let mut g = step();
    g.advance_edges(3_000_000, &[Monitor::rising(SENSE, 2.5)])
        .unwrap();
    let armed = *g.last_fired().first().expect("the trigger fired");
    assert_eq!((armed.node, armed.volts), (SENSE, 2.5));
    let mid = g.get_state();
    g.advance_to(3_000_000).unwrap();
    assert!(
        g.last_fired().is_empty(),
        "an unmonitored advance arms no trigger"
    );
    g.set_state(&mid).unwrap();
    assert_eq!(g.fingerprint(), mid.fingerprint());
    assert_eq!(g.time_ns(), armed.at_ns);
    close(g.volts(SENSE).unwrap(), 2.5, 2e-3);
    g.advance_edges(3_000_000, &[Monitor::rising(SENSE, 4.0)])
        .unwrap();
    let next = *g.last_fired().first().expect("the limit fired");
    assert_eq!((next.node, next.volts), (SENSE, 4.0));
    assert_eq!(
        next.at_ns, fast_events[1].0,
        "the restored run reproduces the event order and its stamps"
    );
    close(fast_events[0].0 as f64 * 1e-9, 1e-3 * 2_f64.ln(), 1e-6);
}

#[test]
fn a_shared_revision_is_not_permission_to_remove_a_different_circuit() {
    let t=equivalent::extract(&divider(),[SENSE,RET]).unwrap();
    let all=BTreeSet::from([SUPPLY,UPPER,LOWER]);
    let mut other=groups(13,1,&[
        element(SUPPLY,VIN,RET,Model::Voltage{volts:5.}),
        element(UPPER,VIN,SENSE,r(1000.)),
        element(LOWER,SENSE,RET,r(2000.)),
    ],&[RET]).unwrap().remove(0);
    let before=other.get_state();
    assert!(equivalent::substitute(&mut other,1,&all,&t).is_err());
    assert_eq!(other.get_state(),before);

    let mut same=divider();
    let before=same.get_state();
    assert!(equivalent::substitute(&mut same,1,&BTreeSet::from([UPPER]),&t).is_err());
    let mut wrong=t.clone();
    wrong.terminals=[VIN,RET];
    assert!(equivalent::substitute(&mut same,1,&all,&wrong).is_err());
    assert_eq!(same.get_state(),before);
}

#[test]
fn a_thermal_consumer_keeps_its_resistor_and_the_same_loss_is_injected_only_once(){
    let t=equivalent::extract(&divider(),[SENSE,RET]).unwrap();
    let all=BTreeSet::from([SUPPLY,UPPER,LOWER]);
    let mut parts=divider().elements();
    parts.extend([element(HEAT,RET,THERM,Model::Heat{source:UPPER}),element(LADDER,THERM,RET,r(100.))]);
    let mut hot=groups(13,1,&parts,&[RET]).unwrap().remove(0);
    let before=hot.get_state();
    close(hot.watts(HEAT).unwrap(),0.00625,1e-10);
    close(hot.volts(THERM).unwrap(),0.625,1e-8);
    assert!(equivalent::substitute(&mut hot,1,&all,&t).is_err());
    let twice=element(12,RET,THERM,Model::Heat{source:UPPER});
    assert!(hot.insert(1,twice).is_err());
    assert_eq!(hot.get_state(),before);
    parts.push(twice);
    assert!(groups(13,1,&parts,&[RET]).is_err());
}

