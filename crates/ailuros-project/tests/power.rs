//! Stage 12's synthetic checks: `power_path`, the ideal divider, the energy row, the 30–70 %
//! rise and `lamp_energy`.

use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::power::{
    Accounting, Basis, Consumer, Estimate, Path, PathGraph, Phase, PhaseKind, Question, Round,
    Segment, Timing, energy, lamp_energy, rise_30_70, series_divider, timeline, timing_margin,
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

    // Repairing the return gives a fresh verdict from a fresh solve.
    path.graph.push_return(Segment {
        at: at("bench/return.repaired"),
        revision: RevisionId("bench-2".to_string()),
        ohms: 0.02,
        source: Estimate::Estimated,
    });
    let Round::Complete(repaired) = path.retrace(&load) else {
        panic!("the repaired loop closes");
    };
    // 0.10 Ω out and 0.02 Ω back at 2 A: 5 − 2 × 0.12 = 4.76 V, 2² × 0.12 = 0.48 W.
    close(repaired.loop_ohms, 0.12);
    close(repaired.load_volts, 4.76);
    close(repaired.loop_watts, 0.48);
    assert_eq!(
        path.prior(),
        Some(&repaired),
        "the new prediction replaces the old"
    );
    assert_eq!(
        path.verdict(),
        lince_ailuros_project::check::Status::Passed,
        "4.76 V is above the 4.70 V limit, so the repaired loop passes"
    );

    // Replacing an estimate removes its old resistance from BOTH calculations.
    let mut graph = loop_of(0.10, 0.10);
    let replaced = graph
        .replace(
            &at("bench/supply.jumper"),
            Segment::measured(
                at("bench/supply.measured"),
                RevisionId("card-2".to_string()),
                0.05,
            ),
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

    // The energy of each task, at the rail it sees: V × I × t from the table above.
    for (task, joules) in [
        ("boot", 2.94),
        ("sensing", 29.7),
        ("radio", 4.92),
        ("pod-left", 37.6),
        ("pod-right", 41.4),
        ("idle", 5.988),
        ("shutdown", 0.249),
    ] {
        close(budget.per_task_j[task], joules);
    }
    close(budget.energy_j, 122.797);

    // The runtime over the declared ranges: loads 0.8× to 1.2×, 18 kJ to 22 kJ usable, and the
    // degraded pack at the short end. 122.797 J over 208 s is 0.590370 W on average.
    let [shortest, longest] = budget
        .runtime_over([0.8, 1.2], [18_000.0, 22_000.0], 0.20)
        .expect("declared ranges give a runtime range");
    close(shortest, 20_326.229);
    close(longest, 46_580.943);
    assert!(
        budget
            .runtime_over([1.2, 0.8], [18_000.0, 22_000.0], 0.2)
            .is_none(),
        "a reversed range is not a range"
    );

    let with_pack = timeline(&phases).with_capacity(20_000.0, 0.20);
    let runtime = with_pack
        .runtime_s
        .expect("a stated capacity gives a runtime");
    assert!(runtime > 0.0, "a worn pack still runs for a while");
    assert!(
        runtime
            < timeline(&phases)
                .with_capacity(20_000.0, 0.0)
                .runtime_s
                .expect("new pack"),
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
        accounting
            .adopt_interval("lamp-01", energy(&[(1.0, 1.0)]))
            .is_err(),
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

// --- the detailed lamp, integrated independently -----------------------------------------------

/// The lamp as a circuit (07 and 13): an inverting trigger whose output drives R1 into C1 and R2
/// into the LED, switching at 10/3 V and 5/3 V. Nodes: Q = 1 the output, SENSE = 2 the capacitor,
/// ANODE = 3 the LED anode, RET = 0. The driver is the only high-side path, so its delivered
/// current is the whole source current.
mod detailed {
    use lince_network_solver::{Element, Group, Model, Monitor, groups};

    const Q: u64 = 1;
    const SENSE: u64 = 2;
    const ANODE: u64 = 3;
    const DRIVER: u64 = 0;
    const R1: u64 = 1;
    pub const RAIL: f64 = 5.0;
    const UPPER: f64 = 10.0 / 3.0;
    const LOWER: f64 = 5.0 / 3.0;
    /// Half a second per half-cycle: τ ln 2 = 0.5 s with 10 µF.
    pub const NOMINAL_R1: f64 = 72_134.752;

    fn lamp(r1_ohms: f64) -> Group {
        let parts = [
            Element {
                id: DRIVER,
                a: Q,
                b: 0,
                model: Model::Voltage { volts: RAIL },
            },
            Element {
                id: R1,
                a: Q,
                b: SENSE,
                model: Model::Resistor { ohms: r1_ohms },
            },
            Element {
                id: 2,
                a: SENSE,
                b: 0,
                model: Model::Capacitor {
                    farads: 10e-6,
                    initial_volts: LOWER,
                },
            },
            Element {
                id: 3,
                a: Q,
                b: ANODE,
                model: Model::Resistor { ohms: 300.0 },
            },
            Element {
                id: 4,
                a: ANODE,
                b: 0,
                model: Model::Diode {
                    saturation_amps: 0.01 / (20_f64.exp() - 1.0),
                    thermal_volts: 0.10,
                },
            },
        ];
        groups(13, 1, &parts, &[0])
            .expect("the lamp solves")
            .remove(0)
    }

    /// The source power at this instant: the driver's voltage times the current it delivers.
    fn power(g: &Group, volts: f64) -> f64 {
        volts * -g.amps(DRIVER).expect("the driver is a branch")
    }

    /// Run `cycles` complete cycles from the start of a high phase and integrate the source
    /// power over them, trapezoid by trapezoid on `frame_ns` frames that also stop at every
    /// threshold crossing. Returns the energy in joules and the mean period in seconds.
    pub fn source_energy(r1_ohms: f64, cycles: usize, frame_ns: u64) -> (f64, f64) {
        let mut g = lamp(r1_ohms);
        let mut volts = RAIL;
        let mut joules = 0.0;
        let mut edges = 0;
        let mut before = power(&g, volts);
        let mut last_edge_ns = 0;
        while edges < 2 * cycles {
            let monitors = [
                Monitor::rising(SENSE, UPPER),
                Monitor::falling(SENSE, LOWER),
            ];
            let from = g.time_ns();
            let target = (from / frame_ns + 1) * frame_ns;
            let reached = g
                .advance_edges(target, &monitors)
                .expect("the lamp advances")
                .reached_ns;
            let after = power(&g, volts);
            joules += 0.5 * (before + after) * (reached - from) as f64 * 1e-9;
            if !g.last_fired().is_empty() {
                volts = if volts > 0.0 { 0.0 } else { RAIL };
                g.edit(g.revision(), DRIVER, Model::Voltage { volts })
                    .expect("the trigger switches");
                edges += 1;
                last_edge_ns = reached;
            }
            before = power(&g, volts);
        }
        (joules, last_edge_ns as f64 * 1e-9 / cycles as f64)
    }
}

/// `lamp_energy`, compared with the detailed circuit: the source current integrated over the
/// same 60 complete cycles, independently of the closed form, agrees within 1 mJ.
#[test]
fn lamp_energy_against_the_integrated_source_current() {
    let (detailed, period) = detailed::source_energy(detailed::NOMINAL_R1, 60, 5_000_000);
    assert!(
        (period - 1.0).abs() <= 1e-3,
        "a 1 s period, found {period} s"
    );
    let interval = lamp_energy(60, 5.0, 0.010, 0.5, 10e-6, 5.0 / 3.0, 10.0 / 3.0);
    assert!(
        (detailed - interval.value).abs() <= 1e-3,
        "integrated {detailed} J against the interval model's {} J",
        interval.value
    );
    assert!(
        (detailed - 1.505).abs() <= 1e-3,
        "{detailed} J is not 1.505 J"
    );
}

/// 12-power after the material change: the earlier estimate expires even though the lamp still
/// looks the same, refuses to be reused until rechecked, and the rechecked estimate — a 2 s
/// period, the same charge per cycle, 30 complete cycles in the nominal minute — is 1.5025 J,
/// which the detailed circuit with the changed resistance confirms.
#[test]
fn a_material_change_expires_the_lamp_estimate_until_it_is_rechecked() {
    let before = RevisionId("materials-1".to_string());
    let after = RevisionId("materials-2".to_string());
    let charge_j = detailed::RAIL * 10e-6 * (10.0 / 3.0 - 5.0 / 3.0);
    let mut accounting = Accounting::new();
    accounting.add_electrical("lamp-01");
    accounting
        .adopt_interval_on(
            "lamp-01",
            lamp_energy(60, 5.0, 0.010, 0.5, 10e-6, 5.0 / 3.0, 10.0 / 3.0),
            Basis {
                material: before.clone(),
                period_s: 1.0,
                charge_j,
            },
        )
        .expect("the checked estimate takes over");

    // The material changes; the lamp looks the same, and the estimate expires anyway.
    assert_eq!(
        accounting.material_changed(&after),
        vec!["lamp-01".to_string()]
    );
    match accounting.ask("lamp-01", Question::CycleEnergy) {
        Err(lince_ailuros_project::Error::Unavailable { reason, .. }) => {
            assert!(reason.contains("recheck its period"), "{reason}");
        }
        other => panic!("an expired estimate is unavailable, got {other:?}"),
    }
    // The old estimate cannot simply be adopted again.
    assert!(
        accounting
            .adopt_interval_on(
                "lamp-01",
                lamp_energy(60, 5.0, 0.010, 0.5, 10e-6, 5.0 / 3.0, 10.0 / 3.0),
                Basis {
                    material: before,
                    period_s: 1.0,
                    charge_j,
                },
            )
            .is_err(),
        "an estimate checked against the old material is refused"
    );

    // The recheck: the detailed circuit with the changed resistance gives the new period.
    let (detailed, period) = detailed::source_energy(2.0 * detailed::NOMINAL_R1, 30, 5_000_000);
    assert!(
        (period - 2.0).abs() <= 2e-3,
        "a 2 s period, found {period} s"
    );
    let rechecked = lamp_energy(30, 5.0, 0.010, period / 2.0, 10e-6, 5.0 / 3.0, 10.0 / 3.0);
    assert!(
        (rechecked.value - 1.5025).abs() <= 1e-3,
        "{} J is not 1.5025 J",
        rechecked.value
    );
    assert!(
        (detailed - rechecked.value).abs() <= 1e-3,
        "integrated {detailed} J against {} J",
        rechecked.value
    );
    accounting
        .adopt_interval_on(
            "lamp-01",
            rechecked,
            Basis {
                material: after.clone(),
                period_s: period,
                charge_j,
            },
        )
        .expect("the rechecked estimate takes over");
    close(
        accounting
            .ask("lamp-01", Question::CycleEnergy)
            .expect("answerable again")
            .value,
        1.5025,
    );
    assert_eq!(
        accounting.basis("lamp-01").map(|b| &b.material),
        Some(&after)
    );
}
