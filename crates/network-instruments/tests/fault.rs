//! Stage 118's completion checks: diagnosing a circuit fault on small fixtures with analytic
//! references. Wiring, model, solver, rating and damage findings are told apart and linked to
//! their terminals, limits and damage state. On a fused load, the return is removed and restored,
//! a declared rating is exceeded for less and for more than its dwell, the run pauses on the
//! fault, and checkpoint restore, power cycle, restart and reset each have their declared effect.

use lince_kernel::{Master, SECOND, Stepping, drive};
use lince_network_instruments::solver::{Error, Model};
use lince_network_instruments::{
    Bound, Circuit, Class, Damage, End, Kind, Part, PartModel, Policy, Rated, Rating, Reading,
    Reason, Severity, Terminal, Watch, diagnose,
};

const SUPPLY: u64 = 0;
const FUSE: u64 = 1;
const LOAD: u64 = 2;
const BYPASS: u64 = 3;
/// The fuse's rating: 10 mA for 1 ms.
const FUSE_AMPS: f64 = 0.010;
const DWELL: u64 = 1_000_000;
const OFF_OHMS: f64 = 1e9;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

fn near(actual: u64, expected: f64, tolerance: f64) {
    close(actual as f64, expected, tolerance);
}

fn parallel(a: f64, b: f64) -> f64 {
    a * b / (a + b)
}

fn circuit(parts: Vec<Part>) -> Circuit {
    Circuit {
        authority: 118,
        parts,
        references: vec![0],
    }
}

fn supply(volts: f64) -> Part {
    Part::native(SUPPLY, "Supply", 1, 0, Model::Voltage { volts })
}

fn resistor(id: u64, name: &str, a: u64, b: u64, ohms: f64) -> Part {
    Part::native(id, name, a, b, Model::Resistor { ohms })
}

fn fuse_model(closed: bool) -> Model {
    Model::Switch {
        closed,
        on_ohms: 1.,
        off_ohms: OFF_OHMS,
    }
}

fn bypass(closed: bool) -> PartModel {
    PartModel::Native(Model::Switch {
        closed,
        on_ohms: 200.,
        off_ohms: OFF_OHMS,
    })
}

/// A 5 V supply, a 1 Ω fuse rated 10 mA for 1 ms whose defined damage state is "blown" (open),
/// a 1 kΩ load as the return, and a 200 Ω bypass switch across the load, open.
fn fused() -> Circuit {
    let fuse = Part::native(FUSE, "Fuse", 1, 2, fuse_model(true)).rated(Rating {
        rated: Rated::Current,
        limit: FUSE_AMPS,
        dwell_ns: DWELL,
        damage: Some(Damage {
            name: "blown".to_string(),
            model: fuse_model(false),
            imposed: true,
        }),
    });
    let PartModel::Native(open) = bypass(false) else {
        unreachable!("the bypass is native")
    };
    circuit(vec![
        supply(5.),
        fuse,
        resistor(LOAD, "Load", 2, 0, 1000.),
        Part::native(BYPASS, "Bypass", 2, 0, open),
    ])
}

/// The fuse current with the bypass open and closed, and with the fuse blown.
fn normal() -> f64 {
    5. / (1. + parallel(1000., OFF_OHMS))
}
fn overload() -> f64 {
    5. / (1. + parallel(1000., 200.))
}
fn blown_overloaded() -> f64 {
    5. / (OFF_OHMS + parallel(1000., 200.))
}

fn amps(w: &Watch, id: u64) -> f64 {
    w.reading(id)
        .and_then(|r| r.amps.valid())
        .expect("a valid current")
}

fn volts(w: &Watch, id: u64) -> f64 {
    w.reading(id)
        .and_then(|r| r.volts.valid())
        .expect("a valid voltage")
}

fn exceeded(kind: &Kind) -> (u64, Option<u64>, Option<u64>) {
    match kind {
        Kind::RatingExceeded {
            onset_ns,
            cleared_ns,
            fault_ns,
            ..
        } => (*onset_ns, *cleared_ns, *fault_ns),
        other => panic!("not a rating finding: {other:?}"),
    }
}

#[test]
fn completion_check_remove_a_return_exceed_a_rating_restore_and_reset() {
    let policy = Policy {
        check_ns: 10_000,
        pause_on: vec![Class::Damage],
    };
    let mut w = Watch::new("Fused load", fused(), policy);
    assert!(w.design().is_empty(), "{:?}", w.design());
    close(amps(&w, FUSE), normal(), 1e-9);
    assert_eq!(w.next_due(), None, "a resistive circuit at rest is not due");

    // Remove the return: the supply drives no current, and the finding says where.
    let load = w.remove(LOAD).unwrap();
    assert_eq!(w.design().len(), 1, "{:?}", w.design());
    let open = &w.design()[0];
    assert_eq!(open.kind, Kind::OpenLoop);
    assert_eq!(open.class(), Class::Wiring);
    assert_eq!(open.severity(), Severity::Warning);
    assert_eq!(open.parts, vec![SUPPLY]);
    assert_eq!(
        open.terminals,
        vec![
            Terminal {
                part: SUPPLY,
                end: End::A,
                net: 1
            },
            Terminal {
                part: SUPPLY,
                end: End::B,
                net: 0
            },
        ]
    );
    close(amps(&w, FUSE), 5. / (1. + OFF_OHMS), 1e-12);
    // Restore it.
    w.insert(load).unwrap();
    assert!(w.design().is_empty(), "{:?}", w.design());
    close(amps(&w, FUSE), normal(), 1e-9);

    // Exceed the rating for 600 µs, shorter than its 1 ms dwell: no fault.
    w.advance_to(1_000_000);
    w.edit(BYPASS, bypass(true)).unwrap();
    close(amps(&w, FUSE), overload(), 1e-9);
    assert_eq!(w.log().len(), 1);
    assert_eq!(w.log()[0].class(), Class::Rating);
    assert_eq!(exceeded(&w.log()[0].kind), (1_000_000, None, None));
    assert_eq!(w.next_due(), Some(2_000_000), "due at the dwell's end");
    w.advance_to(1_600_000);
    w.edit(BYPASS, bypass(false)).unwrap();
    assert_eq!(
        exceeded(&w.log()[0].kind),
        (1_000_000, Some(1_600_000), None)
    );
    assert_eq!(w.log()[0].severity(), Severity::Warning);
    assert!(!w.faulted());
    assert_eq!(w.next_due(), None);

    // Exceed it for its dwell: the fault is at exactly onset plus dwell, the fuse takes its
    // damage state, and the run pauses there.
    w.advance_to(3_000_000);
    w.edit(BYPASS, bypass(true)).unwrap();
    w.advance_to(3_500_000);
    let checkpoint = w.checkpoint();
    w.advance_to(10_000_000);
    assert_eq!(w.now(), 4_000_000);
    assert_eq!(w.log().len(), 3, "{:?}", w.log());
    let fault = &w.log()[1];
    assert_eq!(exceeded(&fault.kind), (3_000_000, None, Some(4_000_000)));
    assert_eq!(fault.severity(), Severity::Error);
    assert_eq!(fault.parts, vec![FUSE]);
    assert_eq!(fault.limits.len(), 1);
    assert_eq!(fault.limits[0].bound, Bound::AtMost(FUSE_AMPS));
    assert_eq!(fault.limits[0].dwell_ns, Some(DWELL));
    close(fault.limits[0].observed.unwrap(), overload(), 1e-9);
    assert_eq!(
        fault.damage.as_ref().map(|d| d.name.as_str()),
        Some("blown")
    );
    let damaged = &w.log()[2];
    assert_eq!(damaged.kind, Kind::Damaged);
    assert_eq!(damaged.class(), Class::Damage);
    assert_eq!(damaged.at_ns, Some(4_000_000));
    assert!(damaged.damage.as_ref().is_some_and(|d| d.imposed));
    assert!(
        damaged.text.contains("imposed failure rule"),
        "{}",
        damaged.text
    );
    assert_eq!(w.paused().map(|f| f.kind.clone()), Some(Kind::Damaged));
    assert_eq!(w.damaged(FUSE).map(|d| d.name.as_str()), Some("blown"));
    close(amps(&w, FUSE), blown_overloaded(), 1e-12);
    assert!(w.faulted());
    assert_eq!(w.output(0), Some(lince_kernel::Value::Bool(true)));
    // Paused: the state stays inspectable and nothing advances or is due.
    let paused = w.state_hash();
    w.advance_to(20_000_000);
    assert_eq!(w.now(), 4_000_000);
    assert_eq!(w.next_due(), None);

    // Restore the checkpoint: before the fault, with the fuse whole; the fault comes again at
    // the same time with the same state.
    w.restore(&checkpoint).unwrap();
    assert_eq!(w.now(), 3_500_000);
    assert!(w.damaged(FUSE).is_none());
    assert!(w.paused().is_none());
    close(amps(&w, FUSE), overload(), 1e-9);
    w.advance_to(10_000_000);
    assert_eq!(w.now(), 4_000_000);
    assert_eq!(w.state_hash(), paused);

    // Power cycle: the sources are off for 500 µs; the fuse stays blown and the rating latched.
    w.resume();
    w.power_cycle(500_000);
    assert!(!w.powered());
    close(volts(&w, SUPPLY), 0., 1e-12);
    close(amps(&w, FUSE), 0., 1e-12);
    w.advance_to(4_500_000);
    assert!(w.powered());
    close(volts(&w, SUPPLY), 5., 1e-12);
    assert!(w.damaged(FUSE).is_some());
    close(amps(&w, FUSE), blown_overloaded(), 1e-12);
    assert_eq!(w.log().len(), 3);
    assert!(w.faulted());

    // Restart: a new run at time 0; the run's findings are cleared but the fuse stays blown.
    w.restart();
    assert_eq!(w.now(), 0);
    assert!(w.log().is_empty());
    assert!(w.damaged(FUSE).is_some());
    close(amps(&w, FUSE), blown_overloaded(), 1e-12);

    // Reset the fault with the bypass still closed: the fuse is whole, the overload is back and
    // its dwell starts again, so it blows again 1 ms later.
    w.reset();
    assert!(w.damaged(FUSE).is_none());
    close(amps(&w, FUSE), overload(), 1e-9);
    assert_eq!(exceeded(&w.log()[0].kind), (0, None, None));
    w.advance_to(10_000_000);
    assert_eq!(w.now(), 1_000_000);
    assert_eq!(w.paused().map(|f| f.kind.clone()), Some(Kind::Damaged));

    // Repair the source of the fault, then reset: the load current again, nothing latched,
    // nothing due, and a minute at rest costs no work.
    w.resume();
    w.edit(BYPASS, bypass(false)).unwrap();
    assert!(
        w.damaged(FUSE).is_some(),
        "a circuit edit does not repair damage"
    );
    w.reset();
    assert!(!w.faulted());
    close(amps(&w, FUSE), normal(), 1e-9);
    assert_eq!(w.next_due(), None);
    let minute = w.advance_to(60 * SECOND);
    assert_eq!(minute.reached, 60 * SECOND);
    assert_eq!(minute.work, 0);
}

#[test]
fn the_master_wakes_once_for_a_fault_and_never_at_rest() {
    let policy = Policy {
        check_ns: 10_000,
        pause_on: vec![Class::Damage],
    };
    let mut m = Master::new();
    m.add(Box::new(Watch::new("Fused load", fused(), policy.clone())));
    assert_eq!(drive(&mut m, 60 * SECOND), 0);

    let mut overloaded = fused();
    overloaded.parts[BYPASS as usize].model = bypass(true);
    let mut m = Master::new();
    let id = m.add(Box::new(Watch::new("Overloaded", overloaded, policy)));
    assert_eq!(drive(&mut m, 60 * SECOND), 1);
    let snapshots = m.snapshots();
    let w = Watch::from_snapshot("Overloaded", &snapshots[id as usize]).unwrap();
    assert_eq!(w.now(), DWELL);
    assert_eq!(w.paused().map(|f| f.kind.clone()), Some(Kind::Damaged));
    assert_eq!(w.damaged(FUSE).map(|d| d.name.as_str()), Some("blown"));
}

/// The 5 V, 1 kΩ, 1 µF RC from 0 V: the resistor rated 3 mA for 1 ms, the capacitor 4 V for
/// 200 µs, with no damage state defined.
fn rated_rc() -> Circuit {
    circuit(vec![
        supply(5.),
        resistor(1, "R", 1, 2, 1000.).rated(Rating {
            rated: Rated::Current,
            limit: 0.003,
            dwell_ns: 1_000_000,
            damage: None,
        }),
        Part::native(
            2,
            "C",
            2,
            0,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        )
        .rated(Rating {
            rated: Rated::Voltage,
            limit: 4.,
            dwell_ns: 200_000,
            damage: None,
        }),
    ])
}

#[test]
fn onsets_and_clearings_on_a_transient_are_located_to_the_analytic_times() {
    let mut w = Watch::new("Rated RC", rated_rc(), Policy::default());
    // The inrush starts at 5 mA, above the resistor's 3 mA.
    assert_eq!(w.log().len(), 1);
    assert_eq!(exceeded(&w.log()[0].kind), (0, None, None));
    w.advance_to(3_000_000);
    assert_eq!(w.log().len(), 2, "{:?}", w.log());
    // The current falls through 3 mA at τ ln(5/3), before its 1 ms dwell: cleared, no fault.
    let (onset, cleared, fault) = exceeded(&w.log()[0].kind);
    assert_eq!(onset, 0);
    near(cleared.unwrap(), 1e6 * (5_f64 / 3.).ln(), 2_000.);
    assert_eq!(fault, None);
    // The capacitor rises through 4 V at τ ln 5 and stays above: the fault is exactly 200 µs on.
    let (onset, cleared, fault) = exceeded(&w.log()[1].kind);
    near(onset, 1e6 * 5_f64.ln(), 2_000.);
    assert_eq!(cleared, None);
    assert_eq!(fault, Some(onset + 200_000));
    assert_eq!(w.log()[1].parts, vec![2]);
    assert!(w.log()[1].damage.is_none(), "no damage state was defined");
    // A rating with no damage state latches a fault and changes nothing in the circuit.
    assert!(w.faulted());
    assert!(w.damaged(2).is_none());
    close(volts(&w, 2), 5. * (1. - (-3_f64).exp()), 0.0005);
}

#[test]
fn wiring_model_and_solver_findings_are_told_apart_and_linked() {
    // Two ideal sources across one net: a shorted source, then the solver's singular matrix,
    // linked to the same terminals.
    let shorted = circuit(vec![
        supply(5.),
        Part::native(1, "Second supply", 1, 0, Model::Voltage { volts: 3. }),
        resistor(2, "R", 1, 0, 1000.),
    ]);
    let found = diagnose(&shorted);
    let classes: Vec<Class> = found.iter().map(|f| f.class()).collect();
    assert_eq!(classes, vec![Class::Wiring, Class::Solver], "{found:?}");
    assert_eq!(found[0].kind, Kind::ShortedSource);
    assert_eq!(found[0].parts, vec![0, 1]);
    assert_eq!(found[1].kind, Kind::SolverFailure(Reason::Singular));
    assert_eq!(found[1].terminals, found[0].terminals);
    assert!(
        found[1].text.contains("shorted source"),
        "{}",
        found[1].text
    );

    // A transistor: an unsupported model, not solved and never replaced by an ideal element.
    let transistor = circuit(vec![
        supply(5.),
        resistor(1, "R", 1, 2, 1000.),
        Part::other(2, "Q1", 2, 0, "NPN transistor"),
    ]);
    let w = Watch::new("Transistor", transistor, Policy::default());
    assert_eq!(w.design().len(), 1, "{:?}", w.design());
    assert_eq!(w.design()[0].kind, Kind::UnsupportedModel);
    assert_eq!(w.design()[0].class(), Class::Model);
    assert_eq!(w.design()[0].nets, vec![0, 2]);
    assert_eq!(w.reading(1).unwrap().amps, Reading::Unavailable);

    // A negative resistance: out of its model's domain, with the bound and the value.
    let negative = circuit(vec![supply(5.), resistor(1, "R", 1, 0, -5.)]);
    let found = diagnose(&negative);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, Kind::OutOfDomain);
    assert_eq!(found[0].limits[0].quantity, "resistance");
    assert_eq!(found[0].limits[0].bound, Bound::Above(0.));
    assert_eq!(found[0].limits[0].observed, Some(-5.));

    // A current source in series with an inductor: two cut sets of current constraints, and the
    // solver's singular matrix linked to both.
    let cut = circuit(vec![
        Part::native(0, "Source", 1, 0, Model::Current { amps: 0.001 }),
        Part::native(
            1,
            "L",
            1,
            2,
            Model::Inductor {
                henries: 1e-3,
                initial_amps: 0.,
            },
        ),
        resistor(2, "R", 2, 0, 1000.),
    ]);
    let found = diagnose(&cut);
    let kinds: Vec<Kind> = found.iter().map(|f| f.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            Kind::CurrentCutset,
            Kind::CurrentCutset,
            Kind::SolverFailure(Reason::Singular)
        ],
        "{found:?}"
    );
    assert_eq!(found[2].parts, vec![0, 1]);

    // No reference at all.
    let mut floating = circuit(vec![supply(5.), resistor(1, "R", 1, 0, 1000.)]);
    floating.references.clear();
    let found = diagnose(&floating);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, Kind::MissingReference);
    assert_eq!(found[0].nets, vec![0, 1]);

    // An open end and a net between two capacitors: warnings, and the circuit still solves.
    let loose = circuit(vec![
        supply(5.),
        resistor(1, "R1", 1, 2, 1000.),
        resistor(2, "R2", 2, 0, 1000.),
        resistor(3, "R3", 2, 3, 1000.),
        Part::native(
            4,
            "C1",
            2,
            4,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        ),
        Part::native(
            5,
            "C2",
            4,
            0,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        ),
    ]);
    let w = Watch::new("Loose", loose, Policy::default());
    let kinds: Vec<Kind> = w.design().iter().map(|f| f.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![Kind::FloatingNet(4), Kind::DanglingNet(3)],
        "{:?}",
        w.design()
    );
    assert!(w.design().iter().all(|f| f.severity() == Severity::Warning));
    assert_eq!(
        w.design()[1].terminals,
        vec![Terminal {
            part: 3,
            end: End::B,
            net: 3
        }]
    );
    assert!(w.reading(3).unwrap().amps.valid().is_some());
}

#[test]
fn a_failed_solve_keeps_the_last_valid_values_with_their_age() {
    let divider = circuit(vec![
        supply(5.),
        resistor(1, "R1", 1, 2, 1000.),
        resistor(2, "R2", 2, 0, 1000.),
    ]);
    let mut w = Watch::new("Divider", divider, Policy::default());
    w.advance_to(1_000_000);
    close(volts(&w, 2), 2.5, 1e-10);
    w.insert(Part::native(
        3,
        "Second supply",
        1,
        0,
        Model::Voltage { volts: 3. },
    ))
    .unwrap();
    let kinds: Vec<Kind> = w.design().iter().map(|f| f.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![Kind::ShortedSource, Kind::SolverFailure(Reason::Singular)]
    );
    assert_eq!(w.design()[1].at_ns, Some(1_000_000));
    w.advance_to(3_000_000);
    match w.reading(2).unwrap().volts {
        Reading::Stale {
            last,
            at_ns,
            age_ns,
        } => {
            close(last, 2.5, 1e-10);
            assert_eq!((at_ns, age_ns), (1_000_000, 2_000_000));
        }
        other => panic!("not stale: {other:?}"),
    }
    // Repairing the source solves the circuit again.
    w.remove(3).unwrap();
    assert!(w.design().is_empty());
    close(volts(&w, 2), 2.5, 1e-10);
}

#[test]
fn solver_errors_name_their_reasons() {
    assert_eq!(Reason::of(Error::Singular), Reason::Singular);
    assert_eq!(Reason::of(Error::NonConverged), Reason::NotConverged);
    assert_eq!(Reason::of(Error::TimeResolution), Reason::StepTooSmall);
    assert_eq!(Reason::of(Error::ResourceLimit), Reason::TooLarge);
    assert_eq!(
        Reason::of(Error::InvalidModel),
        Reason::Refused(Error::InvalidModel)
    );
    assert!(Reason::NotConverged.explain().contains("Newton"));
    assert!(Reason::Singular.explain().contains("singular matrix"));
}

#[test]
fn no_rating_is_inferred_for_a_part_that_has_none() {
    // 50 mA through an unrated resistor: nothing is raised.
    let mut w = Watch::new(
        "Unrated",
        circuit(vec![supply(5.), resistor(1, "R", 1, 0, 100.)]),
        Policy::default(),
    );
    w.advance_to(SECOND);
    assert!(w.findings().is_empty());
    assert!(!w.faulted());
}
