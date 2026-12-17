//! Stage 12's synthetic checks: `power_path`, the ideal divider, the energy row, the 30–70 %
//! rise and `lamp_energy`.

use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::power::{
    Accounting, Consumer, Estimate, Path, PathGraph, Phase, PhaseKind, Question, Round, Segment,
    Timing, energy, lamp_energy, rise_30_70, series_divider, timeline, timing_margin,
};
use lince_ailuros_project::{ProjectId, RevisionId};

fn at(path: &str) -> ObjectRef {
    ObjectRef {
        project: ProjectId("head".to_string()),
        occurrence: Vec::new(),
        discipline: Discipline::Electronics,
        key: ObjectKey::Source {
            path: path.to_string(),
        },
    }
}

fn revision() -> RevisionId {
    RevisionId("bench-1".to_string())
}

/// Within 0.1 %, as the Record requires of every value in its table.
fn close(found: f64, expected: f64) {
    let bound = expected.abs() * 0.001;
    assert!(
        (found - expected).abs() <= bound,
        "{found} is not within 0.1 % of {expected}"
    );
}

/// A 5 V source, a round trip split into a supply and a return segment, and one 2 A load.
fn loop_of(supply_ohms: f64, return_ohms: f64) -> PathGraph {
    let mut graph = PathGraph::new(5.0);
    graph.push_supply(Segment {
        at: at("bench/supply.jumper"),
        revision: revision(),
        ohms: supply_ohms,
        source: Estimate::Estimated,
    });
    graph.push_return(Segment {
        at: at("bench/return.jumper"),
        revision: revision(),
        ohms: return_ohms,
        source: Estimate::Estimated,
    });
    graph.push_consumer(Consumer {
        at: at("assembly/head"),
        amps: 2.0,
        min_volts: Some(4.70),
    });
    graph
}

/// `power_path`: 0.20 Ω gives 4.60 V and 0.80 W, 0.10 Ω gives 4.80 V and 0.40 W, removing the
/// return gives an incomplete circuit with the prior prediction preserved, and replacing an
/// estimate removes its old resistance from both calculations.
#[test]
fn power_path() {
    let load = at("assembly/head");

    // Branches are separate elements before solving: one resistance per modelled segment.
    let mut path = Path::new(loop_of(0.10, 0.10));
    let elements = path.graph.elements().expect("the loop closes");
    assert_eq!(
        elements.len(),
        4,
        "one source, one supply resistor, one return resistor, one load"
    );

    let Round::Complete(trip) = path.retrace(&load) else {
        panic!("the round trip closes");
    };
    close(trip.loop_ohms, 0.20);
    close(trip.current_a, 2.0);
    close(trip.load_volts, 4.60);
    close(trip.loop_watts, 0.80);
    let margin = trip.worst_margin.clone().expect("the load states a limit");
    close(margin.limit_v, 4.70);
    close(margin.margin_v, -0.10);
    assert_eq!(
        path.verdict(),
        lince_ailuros_project::check::Status::Failed,
        "4.60 V is below the trial 4.70 V limit"
    );
    assert_eq!(trip.simultaneous, vec![load.clone()]);
    assert_eq!(trip.revisions.len(), 1, "every element names its revision");

    // The replacement conductor.
    let mut better = Path::new(loop_of(0.05, 0.05));
    let Round::Complete(trip) = better.retrace(&load) else {
        panic!("the round trip closes");
    };
    close(trip.loop_ohms, 0.10);
    close(trip.load_volts, 4.80);
    close(trip.loop_watts, 0.40);
    close(trip.worst_margin.as_ref().expect("a limit").margin_v, 0.10);
    assert_eq!(
        better.verdict(),
        lince_ailuros_project::check::Status::Passed,
        "4.80 V is above the trial limit"
    );

    // Removing the return leaves an incomplete circuit and no fresh verdict; the prior
    // prediction is preserved exactly.
    let before = path.prior().cloned().expect("a prediction was made");
    path.graph.open_return();
    let round = path.retrace(&load);
    assert_eq!(
        round,
        Round::Incomplete {
            missing: load.clone()
        },
        "a supply that never comes back is not a circuit"
    );
    assert_eq!(
        path.prior(),
        Some(&before),
        "the prior prediction is preserved untouched"
    );
    assert_eq!(
        path.verdict(),
        lince_ailuros_project::check::Status::Inconclusive,
        "the verdict is withheld until the return is repaired"
    );
    assert!(
        path.graph.elements().is_err(),
        "and nothing is handed to the solver"
    );

    // Replacing an estimate removes its old resistance from BOTH calculations.
    let mut graph = loop_of(0.10, 0.10);
    let replaced = graph
        .replace(
            &at("bench/supply.jumper"),
            Segment::measured(at("bench/supply.measured"), RevisionId("card-2".to_string()), 0.05),
        )
        .expect("the segment is there");
    close(replaced.removed_from_voltage.ohms, 0.10);
    close(replaced.removed_from_heat.ohms, 0.10);
    assert_eq!(replaced.removed_from_voltage.source, Estimate::Estimated);
    assert_eq!(replaced.removed_from_heat.source, Estimate::Estimated);
    assert_eq!(replaced.added.source, Estimate::Measured);
    assert!(
        !graph.segments.contains_key(&at("bench/supply.jumper")),
        "the old estimate is gone from the accounting entirely"
    );

    let Round::Complete(after) = trace_once(&graph, &load) else {
        panic!("the round trip still closes");
    };
    close(after.loop_ohms, 0.15);
    close(after.load_volts, 4.70);
    close(after.loop_watts, 0.60);
}

fn trace_once(graph: &PathGraph, load: &ObjectRef) -> Round {
    lince_ailuros_project::power::trace(load, graph)
}

/// The ideal divider row: 5 V across two 1 kΩ resistors with an ideal probe gives 2.5 mA,
/// 6.25 mW per resistor and 12.5 mW supplied.
#[test]
fn ideal_divider_row() {
    let divider = series_divider(5.0, 1000.0, 1000.0).expect("two positive resistances");
    close(divider.amps, 0.0025);
    close(divider.sense_v, 2.5);
    close(divider.upper_w, 0.00625);
    close(divider.lower_w, 0.00625);
    close(divider.supplied_w, 0.0125);
    close(divider.upper_w + divider.lower_w, divider.supplied_w);
}

/// The energy row: 2 W for 15 minutes then 6 W for 45 minutes is 5 Wh, which is 18 kJ.
#[test]
fn energy_row() {
    let joules = energy(&[(2.0, 15.0 * 60.0), (6.0, 45.0 * 60.0)]);
    close(joules.value, 18_000.0);
    close(joules.value / 3600.0, 5.0);
    assert_eq!(joules.unit, "J");
}

/// A timeline over boot, sensing, communication, motion, idle and shutdown, with two
/// simultaneous starts and a degraded pack.
#[test]
fn timeline_peak_and_runtime() {
    let phases = [
        Phase {
            kind: PhaseKind::Boot,
            name: "boot".to_string(),
            seconds: 2.0,
            amps: 0.30,
            rail_v: 4.90,
            simultaneous_start: false,
            assumptions: vec!["cold start inrush ignored".to_string()],
        },
        Phase {
            kind: PhaseKind::Sensing,
            name: "sensing".to_string(),
            seconds: 60.0,
            amps: 0.10,
            rail_v: 4.95,
            simultaneous_start: false,
            assumptions: Vec::new(),
        },
        Phase {
            kind: PhaseKind::Communication,
            name: "radio".to_string(),
            seconds: 5.0,
            amps: 0.20,
            rail_v: 4.92,
            simultaneous_start: false,
            assumptions: Vec::new(),
        },
        Phase {
            kind: PhaseKind::Motion,
            name: "pod-left".to_string(),
            seconds: 10.0,
            amps: 0.80,
            rail_v: 4.70,
            simultaneous_start: true,
            assumptions: vec!["both pods start together".to_string()],
        },
        Phase {
            kind: PhaseKind::Motion,
            name: "pod-right".to_string(),
            seconds: 10.0,
            amps: 0.90,
            rail_v: 4.60,
            simultaneous_start: true,
            assumptions: vec!["degraded pack at 20 % loss".to_string()],
        },
        Phase {
            kind: PhaseKind::Idle,
            name: "idle".to_string(),
            seconds: 120.0,
            amps: 0.01,
            rail_v: 4.99,
            simultaneous_start: false,
            assumptions: Vec::new(),
        },
        Phase {
            kind: PhaseKind::Shutdown,
            name: "shutdown".to_string(),
            seconds: 1.0,
            amps: 0.05,
            rail_v: 4.98,
            simultaneous_start: false,
            assumptions: Vec::new(),
        },
    ];
    let budget = timeline(&phases);
    close(budget.peak_a, 1.70);
    close(budget.min_rail_v, 4.60);
    close(budget.seconds, 208.0);
    assert!(budget.runtime_s.is_none(), "no capacity is stated yet");

    let dominant = budget.dominant();
    assert!(
        dominant.contains(&"both pods start together".to_string()),
        "the simultaneous start dominates the peak: {dominant:?}"
    );
    assert!(
        dominant.contains(&"degraded pack at 20 % loss".to_string()),
        "and the degraded pack sets the lowest rail: {dominant:?}"
    );

    let with_pack = timeline(&phases).with_capacity(20_000.0, 0.20);
    let runtime = with_pack.runtime_s.expect("a stated capacity gives a runtime");
    assert!(runtime > 0.0, "a worn pack still runs for a while");
    assert!(
        runtime < timeline(&phases).with_capacity(20_000.0, 0.0).runtime_s.expect("new pack"),
        "a degraded pack runs for less time than a new one"
    );
}

/// The 30 % to 70 % rise through a 1 kΩ pull-up: 84.73 ns at 100 pF, 169.46 ns at 200 pF, both
/// within 1 ns, and an unknown margin once the specification is removed.
#[test]
fn rise_30_70_and_margin() {
    let hundred = rise_30_70(1000.0, 100e-12);
    let two_hundred = rise_30_70(1000.0, 200e-12);
    assert!(
        (hundred - 84.73e-9).abs() <= 1e-9,
        "{hundred} s is not 84.73 ns within 1 ns"
    );
    assert!(
        (two_hundred - 169.46e-9).abs() <= 1e-9,
        "{two_hundred} s is not 169.46 ns within 1 ns"
    );
    close(two_hundred / hundred, 2.0);

    // A trial 120 ns maximum: the first passes, the second fails.
    assert!(matches!(
        timing_margin(hundred, Some(120e-9)),
        Timing::Within { .. }
    ));
    assert!(matches!(
        timing_margin(two_hundred, Some(120e-9)),
        Timing::Exceeded { .. }
    ));
    let Timing::Exceeded { over_s } = timing_margin(two_hundred, Some(120e-9)) else {
        panic!("200 pF exceeds 120 ns");
    };
    assert!((over_s - 49.46e-9).abs() <= 1e-9);

    // Removing the specification gives an unknown margin, not a met one and not a zero.
    assert_eq!(timing_margin(two_hundred, None), Timing::Unknown);
}

/// `lamp_energy`: 25.083333 mJ per cycle, 1.505 J over 60 cycles, and 1.5025 J over the 30 cycles
/// the doubled timing resistance leaves in the same nominal minute.
#[test]
fn lamp_energy_rows() {
    // 5 V, 10 mA for 0.5 s, plus charging 10 µF from 5/3 V to 10/3 V at the source.
    let one = lamp_energy(1, 5.0, 0.010, 0.5, 10e-6, 5.0 / 3.0, 10.0 / 3.0);
    assert!(
        (one.value - 0.025_083_333).abs() <= 1e-6,
        "{} J is not 25.083333 mJ per cycle",
        one.value
    );

    let sixty = lamp_energy(60, 5.0, 0.010, 0.5, 10e-6, 5.0 / 3.0, 10.0 / 3.0);
    assert!(
        (sixty.value - 1.505).abs() <= 1e-3,
        "{} J is not 1.505 J within 1 mJ",
        sixty.value
    );

    // After the material change the period is 2 s, so a nominal minute holds 30 complete cycles
    // with 1 s on each. The LED keeps the same total on time; the capacitor charges half as
    // often.
    let after = lamp_energy(30, 5.0, 0.010, 1.0, 10e-6, 5.0 / 3.0, 10.0 / 3.0);
    assert!(
        (after.value - 1.5025).abs() <= 1e-3,
        "{} J is not 1.5025 J within 1 mJ",
        after.value
    );
    assert!(
        after.value < sixty.value,
        "fewer charge cycles cost less at the source"
    );
}

/// The interval model counts its energy once, removes the old electrical load, and refuses the
/// questions it cannot answer. Zero consumption is never implied by a missing power output.
#[test]
fn an_interval_model_counts_once() {
    let mut accounting = Accounting::new();
    accounting.add_electrical("lamp-01");
    accounting.add_electrical("lamp-01.r2");
    accounting.add_electrical("lamp-02");

    // A missing power output is unavailable, not zero.
    let missing = accounting
        .ask("lamp-01", Question::CycleEnergy)
        .expect_err("nothing is counted yet");
    assert!(
        matches!(missing, lince_ailuros_project::Error::Unavailable { .. }),
        "an unknown consumption is unavailable, never zero"
    );

    let adopted = accounting
        .adopt_interval(
            "lamp-01",
            lamp_energy(60, 5.0, 0.010, 0.5, 10e-6, 5.0 / 3.0, 10.0 / 3.0),
        )
        .expect("the interval model may take over");
    close(adopted.counted_once.value, 1.505);
    assert_eq!(
        adopted.removed_electrical,
        vec!["lamp-01".to_string(), "lamp-01.r2".to_string()],
        "the detailed electrical load leaves the accounting at the same moment"
    );
    assert!(
        accounting.electrical_loads().contains("lamp-02"),
        "another copy keeps its own detailed load"
    );

    assert!(
        accounting.adopt_interval("lamp-01", energy(&[(1.0, 1.0)])).is_err(),
        "the same energy is never counted twice"
    );
    close(
        accounting
            .ask("lamp-01", Question::CycleEnergy)
            .expect("whole cycles are answerable")
            .value,
        1.505,
    );

    for question in [
        Question::Startup,
        Question::InterruptedCycle,
        Question::PeakDemand,
        Question::SharedRail,
    ] {
        let refused = accounting
            .ask("lamp-01", question)
            .expect_err("an interval model cannot answer that");
        assert!(
            matches!(refused, lince_ailuros_project::Error::Unavailable { .. }),
            "{question:?} needs a model for the new question"
        );
    }
}
