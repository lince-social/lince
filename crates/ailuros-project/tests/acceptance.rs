//! Stage 20's `acceptance_intervals`, stage 21's `storage_schedule`, the three-outcome
//! agreement interval and stage 17's double-counted thermal input.

use lince_ailuros_project::acceptance::{Change, Criterion, Limit, Method, evaluate};
use lince_ailuros_project::check::Status;
use lince_ailuros_project::coupled::balance;
use lince_ailuros_project::ledger::{Interval, Ledger, Movement};
use lince_ailuros_project::objects::Quantity;
use lince_ailuros_project::study::{
    Agreement, Change as StudyChange, DividerCheck, Observation, Prediction, Withheld,
    compare_interval, invalidates, withhold,
};
use lince_ailuros_project::{ProjectId, RevisionId};

fn millimetres(value: f64) -> Quantity {
    Quantity {
        value,
        unit: "m".to_string(),
        text: format!("{} mm", value * 1000.0),
    }
}

fn reading(at: &str, value_mm: f64, uncertainty_mm: f64) -> Observation {
    Observation {
        instrument: "registration jig".to_string(),
        configuration: "20 °C, matched surface, 3 averages".to_string(),
        uncertainty: millimetres(uncertainty_mm / 1000.0),
        at: at.to_string(),
        value: millimetres(value_mm / 1000.0),
    }
}

fn criterion(id: &str) -> Criterion {
    Criterion {
        requirement: "R-registration".to_string(),
        id: id.to_string(),
        quantity: "registration error".to_string(),
        unit: "m".to_string(),
        // A synthetic 2.0 mm maximum.
        limit: Limit::AtMost(0.002),
        conditions: "indoor course, nominal payload, matched surface".to_string(),
        method: Method::Test,
        set_before_trial: true,
    }
}

/// `acceptance_intervals`: the Record's three registration examples plus a missing sample give
/// pass, fail, inconclusive and unrun respectively.
#[test]
fn acceptance_intervals() {
    let project = ProjectId("head".to_string());
    let revision = RevisionId("accept-1".to_string());
    let criteria = [
        criterion("registration-desk"),
        criterion("registration-mobile"),
        criterion("registration-repaired"),
        criterion("registration-projection"),
    ];
    let observations = [
        // 1.6 ± 0.2 mm → [1.4, 1.8] mm, entirely at or below 2.0 mm.
        reading("registration-desk@pod-left-0007", 1.6, 0.2),
        // 2.3 ± 0.2 mm → [2.1, 2.5] mm, its lower endpoint above 2.0 mm.
        reading("registration-mobile@pod-left-0007", 2.3, 0.2),
        // 1.9 ± 0.2 mm → [1.7, 2.1] mm, straddling 2.0 mm.
        reading("registration-repaired@pod-right-0011", 1.9, 0.2),
        // and nothing at all for the projection branch.
    ];

    let verdicts = evaluate(&project, &revision, &criteria, &observations);
    assert_eq!(verdicts.len(), 4);
    assert_eq!(verdicts[0].status, Status::Passed, "1.6 ± 0.2 mm passes");
    assert_eq!(verdicts[1].status, Status::Failed, "2.3 ± 0.2 mm fails");
    assert_eq!(
        verdicts[2].status,
        Status::Inconclusive,
        "1.9 ± 0.2 mm straddles the limit"
    );
    assert_eq!(
        verdicts[3].status,
        Status::Unrun,
        "a missing sample leaves the claim open"
    );

    // Prediction, observation and verdict stay distinct, and each verdict names its unit.
    assert!(
        verdicts.iter().all(|v| v.prediction.is_none()),
        "no prediction is invented from an observation"
    );
    assert!(verdicts[0].observation.is_some());
    assert!(
        verdicts[3].observation.is_none(),
        "an unrun claim rests on nothing"
    );
    assert_eq!(
        verdicts[0].unit_under_test.as_deref(),
        Some("pod-left-0007")
    );
    assert_eq!(
        verdicts[2].unit_under_test.as_deref(),
        Some("pod-right-0011"),
        "the other pod keeps its own history"
    );
    assert!(verdicts[3].unit_under_test.is_none());
    assert_eq!(verdicts[0].revision, revision);

    // A reading in another unit blocks the comparison instead of converting it silently.
    let wrong_unit = Observation {
        value: Quantity {
            value: 1.6,
            unit: "mm".to_string(),
            text: "1.6 mm".to_string(),
        },
        ..reading("registration-desk", 1.6, 0.2)
    };
    assert_eq!(
        evaluate(&project, &revision, &criteria[..1], &[wrong_unit])[0].status,
        Status::Blocked
    );

    // Changing the limit in a new revision retains the original verdict and identifies the new
    // comparison.
    let relaxed = Criterion {
        limit: Limit::AtMost(0.0025),
        ..criterion("registration-mobile")
    };
    let next = RevisionId("accept-2".to_string());
    let relimited = verdicts[1].relimit(&relaxed, &next);
    assert_eq!(
        relimited.original.status,
        Status::Failed,
        "the original verdict stands against the limit it was taken under"
    );
    assert_eq!(relimited.original.revision, revision);
    assert_eq!(
        relimited.new_comparison.as_deref(),
        Some("registration-mobile@accept-2"),
        "and the new comparison is identified"
    );
    assert!(relimited.reason.contains("accept-2"));
    assert!(
        verdicts[0]
            .relimit(&relaxed, &next)
            .new_comparison
            .is_none(),
        "a limit set on another criterion asks nothing of this verdict"
    );

    // The typed changes are exhaustive for what this module supports.
    let change = Change::SetLimit {
        criterion: "registration-mobile".to_string(),
        from: Limit::AtMost(0.002),
        to: Limit::AtMost(0.0025),
        revision: next,
    };
    assert!(matches!(change, Change::SetLimit { .. }));

    // A lower limit reverses the inequalities.
    let floor = Limit::AtLeast(0.002);
    assert_eq!(floor.decide((0.0021, 0.0025)), Status::Passed);
    assert_eq!(floor.decide((0.0015, 0.0019)), Status::Failed);
    assert_eq!(floor.decide((0.0017, 0.0021)), Status::Inconclusive);
}

/// `storage_schedule`: the same 4 Wh offered before and after a noon demand gives two different
/// closing states, and a 6 Wh morning offer leaves 2 Wh unused.
#[test]
fn storage_schedule() {
    const NOON: u64 = 12 * 3600;
    const CLOSE: u64 = 24 * 3600;
    // 1 Wh initially, a 5 Wh capacity, zero losses, no other loads.
    let bounds = (0.0, 5.0);
    let opening = 1.0;

    // Morning dock: the offer arrives before the demand.
    let morning = Ledger {
        intervals: vec![
            Interval::offer(0, NOON, 4.0),
            Interval::demand(NOON, NOON + 1, 4.0),
        ],
        ..Ledger::new("pack-0003", "desk")
    };
    morning.validate().expect("the spans are in order");
    let settled = morning.settle(opening, bounds);
    assert_eq!(settled.closing_wh, 1.0, "4 Wh delivered, 1 Wh left");
    assert_eq!(settled.unmet_wh, 0.0);
    assert_eq!(settled.excess_wh, 0.0);
    assert_eq!(morning.served_wh(opening, bounds), 4.0);
    assert!(
        settled.balances(opening, 4.0, 4.0, 0.0, 1e-9),
        "opening plus input equals closing plus served plus losses plus unused"
    );

    // Evening dock: the same 4 Wh arrives after the demand. Unserved work expires at noon.
    let evening = Ledger {
        intervals: vec![
            Interval::demand(NOON, NOON + 1, 4.0),
            Interval::offer(NOON + 1, CLOSE, 4.0),
        ],
        ..Ledger::new("pack-0003", "desk")
    };
    evening.validate().expect("the spans are in order");
    let settled = evening.settle(opening, bounds);
    assert_eq!(settled.closing_wh, 4.0, "only 1 Wh was there to serve");
    assert_eq!(settled.unmet_wh, 3.0, "and 3 Wh went unserved");
    assert_eq!(settled.excess_wh, 0.0);
    assert_eq!(evening.served_wh(opening, bounds), 1.0);
    assert!(
        settled.balances(opening, 4.0, 1.0, 0.0, 1e-9),
        "this row balances too"
    );

    // The same energy, offered in a different order, leaves a different state.
    assert_ne!(
        morning.settle(opening, bounds).closing_wh,
        evening.settle(opening, bounds).closing_wh
    );

    // 6 Wh in the morning: the capacity is reached, so 2 Wh cannot be stored.
    let generous = Ledger {
        intervals: vec![
            Interval::offer(0, NOON, 6.0),
            Interval::demand(NOON, NOON + 1, 4.0),
        ],
        ..Ledger::new("pack-0003", "desk")
    };
    let settled = generous.settle(opening, bounds);
    assert_eq!(settled.excess_wh, 2.0, "2 Wh unused");
    assert_eq!(settled.closing_wh, 1.0, "1 Wh left at close");
    assert_eq!(settled.unmet_wh, 0.0);
    assert!(
        settled.balances(opening, 6.0, 4.0, 0.0, 1e-9),
        "unused energy is reconciled, not dropped"
    );

    // Intervals split at state changes and at the storage bounds.
    assert_eq!(settled.splits, vec![0, 8 * 3600, NOON]);

    // Losses are accounted once, on the offered side.
    let lossy = Ledger {
        intervals: vec![Interval {
            from_s: 0,
            to_s: NOON,
            offered_wh: 4.0,
            demanded_wh: 0.0,
            losses_wh: 0.5,
        }],
        ..Ledger::new("pack-0003", "desk")
    };
    assert_eq!(
        lossy.settle(opening, bounds).closing_wh,
        4.5,
        "1 Wh plus 4 Wh offered less 0.5 Wh lost"
    );

    // Simulation leaves stock unchanged: only confirmed movements are ever acted on.
    let study = Ledger {
        movements: vec![
            Movement {
                item: "energy pack".to_string(),
                quantity: 1.0,
                unit: "each".to_string(),
                installation: "desk".to_string(),
                unit_serial: Some("pack-0003".to_string()),
                at_s: NOON,
                confirmed: false,
            },
            Movement {
                item: "energy pack".to_string(),
                quantity: 1.0,
                unit: "each".to_string(),
                installation: "desk".to_string(),
                unit_serial: Some("pack-0004".to_string()),
                at_s: CLOSE,
                confirmed: true,
            },
        ],
        ..Ledger::new("pack-0003", "desk")
    };
    let confirmed = study.confirmed_movements();
    assert_eq!(confirmed.len(), 1, "a proposed exchange moves nothing");
    assert_eq!(confirmed[0].unit_serial.as_deref(), Some("pack-0004"));
}

/// The three-outcome interval rule of a prediction against a reading: 2.510 V is inside,
/// 2.530 V is outside and 2.525 V straddles 2.475..=2.525 V.
#[test]
fn agreement_has_three_outcomes() {
    // 2.5 V nominal with a ±0.025 V component spread and no numerical error worth naming.
    let prediction = Prediction {
        nominal: Quantity {
            value: 2.5,
            unit: "V".to_string(),
            text: "2.500 V".to_string(),
        },
        component_spread: 0.025,
        numerical_error: 0.0,
    };
    assert_eq!(prediction.interval(), (2.475, 2.525));

    let volts = |value: f64, uncertainty: f64| Observation {
        instrument: "bench meter".to_string(),
        configuration: "10 V range, 1 MΩ input".to_string(),
        uncertainty: Quantity {
            value: uncertainty,
            unit: "V".to_string(),
            text: format!("± {uncertainty} V"),
        },
        at: "sense".to_string(),
        value: Quantity {
            value,
            unit: "V".to_string(),
            text: format!("{value} V"),
        },
    };

    assert_eq!(
        compare_interval(&prediction, &volts(2.510, 0.002)),
        Agreement::Inside,
        "[2.508, 2.512] lies inside the prediction"
    );
    assert_eq!(
        compare_interval(&prediction, &volts(2.530, 0.002)),
        Agreement::Outside,
        "[2.528, 2.532] does not meet it"
    );
    assert_eq!(
        compare_interval(&prediction, &volts(2.525, 0.002)),
        Agreement::Straddles,
        "[2.523, 2.527] overlaps without containment, so the decision stays open"
    );

    // The three error sources stay separate: a looser solver widens the interval on its own.
    let numerical = Prediction {
        numerical_error: 0.005,
        ..prediction.clone()
    };
    assert_eq!(numerical.interval(), (2.47, 2.53));
    assert_eq!(
        compare_interval(&numerical, &volts(2.530, 0.002)),
        Agreement::Straddles,
        "the same reading, a different reason"
    );
}

/// A double-counted thermal input produces an explicit balance failure.
#[test]
fn balance_rejects_a_double_counted_thermal_input() {
    // The synthetic one-second run: 5 V and 2 A at the source, 4.6 V at the load, a 0.2 Ω loop.
    assert!(
        balance(10.0, 9.2, 0.8, 0.001).is_ok(),
        "10 J supplied, 9.2 J delivered, 0.8 J dissipated, residual within 0.001 J"
    );

    // The loop loss entered once as a loss and again as a heat input.
    let imbalance = balance(10.0, 9.2, 1.6, 0.001)
        .expect_err("a double count must surface, not disappear into the residual");
    assert!((imbalance.residual_j + 0.8).abs() <= 1e-9);
    assert!(
        imbalance.double_counted,
        "more energy leaves the boundary than enters it"
    );
    assert!(
        imbalance.reason().contains("twice"),
        "and the report says so: {}",
        imbalance.reason()
    );

    // A shortfall is a failure too, and is not called a double count.
    let short = balance(10.0, 9.2, 0.0, 0.001).expect_err("0.8 J is unaccounted");
    assert!(!short.double_counted);
    assert!((short.residual_j - 0.8).abs() <= 1e-9);
}

/// The Record's `divider-op.json` reads and writes back byte for byte.
#[test]
fn divider_check_round_trips() {
    const DECK: &str = r#"{
  "schema": "ailuros.divider-check/1",
  "id": "divider-op",
  "analysis": "operating-point",
  "deck": "experiments/divider.cir",
  "expected": {"sense_V": 2.5, "source_A": -0.0025},
  "absolute_tolerance": {"sense_V": 0.001, "source_A": 0.000001}
}
"#;
    let check = DividerCheck::read(DECK.as_bytes()).expect("the Record's recipe reads");
    assert_eq!(check.id, "divider-op");
    assert_eq!(check.analysis, "operating-point");
    assert_eq!(check.deck, "experiments/divider.cir");
    assert_eq!(check.expected["sense_V"], 2.5);
    assert_eq!(check.expected["source_A"], -0.0025);
    assert_eq!(check.absolute_tolerance["sense_V"], 0.001);
    assert_eq!(check.absolute_tolerance["source_A"], 0.000001);
    assert_eq!(
        String::from_utf8(check.write()).expect("UTF-8"),
        DECK,
        "the canonical write reproduces the Record's bytes"
    );

    // The ideal probe row agrees; the 1 kΩ meter row does not, because it is a different run.
    let ideal = std::collections::BTreeMap::from([
        ("sense_V".to_string(), 2.5),
        ("source_A".to_string(), -0.0025),
    ]);
    assert!(check.agrees(&ideal).expect("both readings are present"));
    let loaded = std::collections::BTreeMap::from([
        ("sense_V".to_string(), 5.0 / 3.0),
        ("source_A".to_string(), -10.0 / 3000.0),
    ]);
    assert!(!check.agrees(&loaded).expect("both readings are present"));
    assert!(
        check
            .agrees(&std::collections::BTreeMap::from([(
                "sense_V".to_string(),
                2.5
            )]))
            .is_err(),
        "a missing reading is refused, never passed over"
    );
}

/// Invalidation follows what a result actually read, and a pass is withheld rather than inferred.
#[test]
fn invalidation_and_withheld_passes() {
    let project = ProjectId("head".to_string());
    let circuit = lince_ailuros_project::objects::ObjectRef {
        project: project.clone(),
        occurrence: Vec::new(),
        discipline: lince_ailuros_project::objects::Discipline::Experiments,
        key: lince_ailuros_project::objects::ObjectKey::Result {
            experiment: "divider-op".to_string(),
            digest: "abc".to_string(),
        },
    };
    let thermal = lince_ailuros_project::objects::ObjectRef {
        key: lince_ailuros_project::objects::ObjectKey::Result {
            experiment: "plate-heat".to_string(),
            digest: "def".to_string(),
        },
        ..circuit.clone()
    };
    let at = lince_ailuros_project::objects::ObjectRef {
        discipline: lince_ailuros_project::objects::Discipline::Mechanical,
        key: lince_ailuros_project::objects::ObjectKey::Source {
            path: "mechanical/plate.json".to_string(),
        },
        ..circuit.clone()
    };

    // A purely mechanical cutout change leaves an ideal electrical result current, while the
    // physical model that read the geometry needs a new run.
    let cutout = invalidates(&StudyChange::Geometry {
        at: at.clone(),
        mechanical_only: true,
        ideal_electrical: vec![circuit.clone()],
        read_geometry: vec![thermal.clone()],
    });
    assert_eq!(cutout.current, vec![circuit.clone()]);
    assert_eq!(cutout.needs_run, vec![thermal.clone()]);
    assert!(cutout.stale.is_empty());

    // A resistance edit invalidates the generated circuit result.
    let resistance = invalidates(&StudyChange::Value {
        at: at.clone(),
        from: Quantity {
            value: 1000.0,
            unit: "Ω".to_string(),
            text: "1 kΩ".to_string(),
        },
        to: Quantity {
            value: 2000.0,
            unit: "Ω".to_string(),
            text: "2 kΩ".to_string(),
        },
        results: vec![circuit.clone()],
    });
    assert_eq!(resistance.stale, vec![circuit.clone()]);
    assert!(resistance.current.is_empty());

    // A topology edit does the same.
    assert_eq!(
        invalidates(&StudyChange::Topology {
            at: at.clone(),
            results: vec![circuit.clone()],
        })
        .stale,
        vec![circuit.clone()]
    );

    // A pass is withheld in three different ways, and none of them is a failure.
    assert_eq!(
        withhold(Withheld::WorkerFailed("ngspice exited 1".to_string())),
        Status::Inconclusive
    );
    assert_eq!(withhold(Withheld::MissingInput(at)), Status::Blocked);
    assert_eq!(
        withhold(Withheld::NeverRun {
            trial: "registration-mobile".to_string()
        }),
        Status::Unrun
    );
    assert_eq!(withhold(Withheld::Cancelled), Status::Inconclusive);
}
