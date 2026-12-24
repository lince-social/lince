//! The probe half of [`13-circuits`](../../../institute/trails/final/ailuros/13-circuits.lingua): probes
//! placed on named terminals, one meter inserted once, ideal observation compared with a meter of
//! known input resistance, the interval rule of
//! [`Behavior`](../../../institute/trails/final/ailuros/Behavior.lingua), and the stimuli, model
//! choices, simulation clock, tolerances and results stored with the circuit revision.
//!
//! The circuit is the divider: 5 V across two 1 kΩ arms, SENSE at J1.2, RET at J1.3.

use lince_network_instruments::experiment::{Assertion, Experiment, Refusal};
use lince_network_instruments::probe::Bound;
use lince_network_instruments::solver::{Element, Group, Model, Node, groups};
use lince_network_instruments::{
    Agreement, Bench, Clock, Interval, Loading, Placed, Placement, Probe, Quantity, Reading,
    Revision, Uncertainty, Unresolved, Verdict, agrees, compare_loading, loading_elements, place,
};

const AUTHORITY: u64 = 119;
/// The meter's input resistance, and the element its loading enters the circuit as.
const METER_OHMS: f64 = 1_000.;
const METER_ELEMENT: u64 = 100;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}

fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}

fn divider() -> Vec<Element> {
    vec![
        element(0, 1, 0, Model::Voltage { volts: 5. }),
        element(1, 1, 2, r(1000.)),
        element(2, 2, 0, r(1000.)),
    ]
}

fn group() -> Group {
    groups(AUTHORITY, 1, &divider(), &[0]).unwrap().remove(0)
}

fn revision() -> Revision {
    Revision {
        name: "Divider".to_string(),
        revision: 1,
        reference: 0,
        elements: divider(),
    }
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

/// The builder's terminal map: what the schematic calls a contact against the compiled node.
fn node_of(terminal: &str) -> Option<Node> {
    match terminal {
        "J1.1" => Some(1),
        "J1.2" => Some(2),
        "J1.3" | "RET" => Some(0),
        _ => None,
    }
}

/// The same map for branches: which element a terminal's branch belongs to.
fn element_of(terminal: &str) -> Option<u64> {
    match terminal {
        "J1.1" => Some(0),
        "J1.2" => Some(1),
        _ => None,
    }
}

fn meter_placement(name: &str) -> Placement {
    Placement {
        name: name.to_string(),
        plus: "J1.2".to_string(),
        minus: Some("RET".to_string()),
        loading: Loading::Input {
            ohms: METER_OHMS,
            element: METER_ELEMENT,
        },
        quantity: Quantity::Voltage { plus: 0, minus: 0 },
    }
}

#[test]
fn ideal_observation_and_a_known_input_resistance_are_compared_side_by_side() {
    let group = group();
    let before = group.get_state();
    let observed = compare_loading(&group, 2, 0, METER_OHMS, METER_ELEMENT).unwrap();

    // The Record's two numbers: 2.500000 V ideal, 5/3 V through a 1 kΩ meter.
    close(observed.ideal, 2.5, 1e-9);
    close(observed.loaded, 5. / 3., 1e-9);
    assert_eq!(observed.load_ohms, METER_OHMS);
    assert_eq!(observed.unit, "V");
    // The instrument's own effect is the difference, beside the reading and not inside it.
    close(observed.effect(), observed.loaded - observed.ideal, 0.);
    close(observed.effect(), 5. / 3. - 2.5, 1e-9);

    // Asking the question did not change the circuit.
    assert_eq!(group.get_state(), before);
    assert_eq!(group.elements(), divider());
}

#[test]
fn removing_the_load_recovers_the_ideal_reading_with_the_element_set_unchanged() {
    let mut bench = Bench::new("Divider", group());
    let ideal = bench.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    close(bench.read(ideal).unwrap(), 2.5, 1e-9);

    let meter = bench
        .attach(Probe::meter("Meter", 2, 0, METER_OHMS, METER_ELEMENT))
        .unwrap();
    close(bench.read(meter).unwrap(), 5. / 3., 1e-9);
    close(bench.read(ideal).unwrap(), 5. / 3., 1e-9);
    assert_eq!(bench.group().elements().len(), 4);

    bench.detach(meter).unwrap();
    close(bench.read(ideal).unwrap(), 2.5, 1e-9);
    assert_eq!(bench.group().elements(), divider());
}

#[test]
fn two_displays_of_one_meter_insert_one_resistor() {
    let probes = vec![
        meter_placement("Meter on the panel"),
        meter_placement("Meter on the scope"),
    ];
    let probes = place(&probes, &node_of, &element_of).expect("both resolve");
    assert_eq!(probes.len(), 2);
    for probe in &probes {
        assert_eq!(probe.quantity, Quantity::Voltage { plus: 2, minus: 0 });
    }

    // Two displays, one instrument: one element, so one load on the circuit.
    let elements = loading_elements(&probes);
    assert_eq!(
        elements,
        [element(METER_ELEMENT, 2, 0, r(METER_OHMS))],
        "a second display inserted a second resistor"
    );

    let mut group = group();
    for e in elements {
        group.insert(group.revision(), e).unwrap();
    }
    assert_eq!(group.elements().len(), 4);
    close(group.volts(2).unwrap(), 5. / 3., 1e-9);
}

#[test]
fn a_probe_is_placed_on_terminals_and_a_lost_terminal_leaves_it_unbound() {
    let group = group();
    let placement = Placement {
        name: "SENSE".to_string(),
        plus: "J1.2".to_string(),
        minus: Some("RET".to_string()),
        loading: Loading::Ideal,
        quantity: Quantity::Voltage { plus: 0, minus: 0 },
    };
    let mut placed = Placed::new(placement.clone(), &node_of, &element_of, 0);
    assert_eq!(placed.bound, Bound::To(2));
    assert!(placed.is_bound());
    assert_eq!(placed.read(&group), Reading::Valid(group.volts(2).unwrap()));
    close(placed.read(&group).valid().unwrap(), 2.5, 1e-9);

    // The builder moved a wire and J1.2 is gone: unbound from that instant, with the reason.
    placed.unbind("J1.2", 7_000_000);
    assert_eq!(
        placed.bound,
        Bound::Unbound {
            terminal: "J1.2".to_string(),
            since_ns: 7_000_000,
        }
    );
    assert!(!placed.is_bound());
    assert_eq!(placed.probe(), None);
    // Never the last value shown as a current one, and never zero.
    assert_eq!(placed.read(&group), Reading::Unavailable);
    assert_eq!(placed.read(&group).valid(), None);
    assert_ne!(placed.read(&group), Reading::Valid(0.));
    assert_ne!(placed.read(&group), Reading::Valid(2.5));

    // Reconnected, it reads again.
    placed.rebind(&node_of, &element_of, 8_000_000).unwrap();
    assert_eq!(placed.bound, Bound::To(2));
    close(placed.read(&group).valid().unwrap(), 2.5, 1e-9);

    // A terminal the builder's map never had is refused by its name, not by a node number.
    let nowhere = Placement {
        name: "Stray".to_string(),
        plus: "J1.9".to_string(),
        ..placement
    };
    assert_eq!(
        place(&[nowhere.clone()], &node_of, &element_of),
        Err(Unresolved {
            placement: "Stray".to_string(),
            terminal: "J1.9".to_string(),
        })
    );
    let stray = Placed::new(nowhere, &node_of, &element_of, 9_000_000);
    assert_eq!(
        stray.bound,
        Bound::Unbound {
            terminal: "J1.9".to_string(),
            since_ns: 9_000_000,
        }
    );
    assert_eq!(stray.read(&group), Reading::Unavailable);
}

#[test]
fn a_current_placement_names_the_terminal_whose_branch_it_inspects() {
    let group = group();
    let placement = Placement {
        name: "Supply current".to_string(),
        plus: "J1.1".to_string(),
        minus: None,
        loading: Loading::Ideal,
        quantity: Quantity::Current { element: 999 },
    };
    let placed = Placed::new(placement, &node_of, &element_of, 0);
    assert_eq!(placed.bound, Bound::To(1));
    assert_eq!(
        placed.probe().map(|p| p.quantity),
        Some(Quantity::Current { element: 0 })
    );
    // −2.5 mA into the positive terminal of the 5 V source.
    close(placed.read(&group).valid().unwrap(), -0.0025, 1e-9);
    assert_eq!(placed.probe().map(Probe::unit), Some("A"));
}

#[test]
fn a_reading_and_a_prediction_are_both_intervals() {
    // The divider's worst-case bounds from ±1 % arms, as `divider_tolerance` states them.
    let prediction = Interval {
        low: 2.475,
        high: 2.525,
    };
    assert_eq!(agrees(prediction, 2.510, 0.002), Agreement::Inside);
    assert_eq!(agrees(prediction, 2.530, 0.002), Agreement::Outside);
    assert_eq!(agrees(prediction, 2.525, 0.002), Agreement::Straddles);

    // A straddling reading decides nothing: it is neither a pass nor a fail.
    assert!(Agreement::Inside.decided() && Agreement::Outside.decided());
    assert!(!Agreement::Straddles.decided());
    assert_eq!(Agreement::Straddles.word(), "straddles");

    // Three inputs, kept apart. Added together they would withhold a decision the
    // measurement alone makes.
    let stated = Uncertainty {
        spread: prediction,
        measurement: 0.002,
        numerical: 0.002,
    };
    assert_eq!(stated.agreement(2.522), Agreement::Inside);
    assert_eq!(agrees(prediction, 2.522, 0.004), Agreement::Straddles);
    // The solver's tolerance belongs to the analytic comparison and to nothing else.
    assert!(stated.analytic(2.4989, 2.5));
    assert!(!stated.analytic(2.4969, 2.5));
    assert_eq!(prediction.width(), 2.525 - 2.475);
    assert!(prediction.holds(Interval::around(2.5, 0.024)));
    assert!(!prediction.holds(Interval::around(2.5, 0.026)));
    assert!(prediction.meets(Interval::around(2.5, 0.026)));
}

fn stored_experiment() -> Experiment {
    let circuit = revision();
    let mut e = Experiment::new("Loaded probe", &circuit, 10_000, 100_000);
    e.probes.push(Probe::ideal("SENSE", 2, 0));
    e.assertions.push(Assertion::At {
        probe: 0,
        time_ns: 100_000,
        expected: 2.5,
    });
    e.clock = Clock {
        origin_ns: 1_000_000,
        resolution_ns: 1_000,
    };
    e.model_choices
        .insert("R1".to_string(), "ailuros.behavior/1@3".to_string());
    e.model_choices
        .insert("R2".to_string(), "spice-passive/1@7".to_string());
    e
}

#[test]
fn the_stimuli_model_choices_clock_tolerances_and_results_are_stored_with_the_revision() {
    let circuit = revision();
    let mut e = stored_experiment();
    let results = e.run(&circuit).unwrap();
    assert_eq!(results.circuit, circuit.id());
    assert_eq!(results.runs.len(), 1);
    assert_eq!(results.runs[0].verdicts.len(), 1);
    assert!(results.runs[0].verdicts[0].passed());
    assert_eq!(results.runs[0].verdicts[0].withheld(), None);
    close(
        results.runs[0].value(0, 100_000).expect("a reading"),
        2.5,
        1e-9,
    );
    e.record(&results);

    // Saved with the new keys and read back exactly.
    let text = e.save();
    assert!(text.contains("clock 1000000 1000\n"));
    assert!(text.contains("model R1 ailuros.behavior/1@3\n"));
    assert!(text.contains("model R2 spice-passive/1@7\n"));
    assert_eq!(Experiment::open(&text), Ok(e.clone()));
    assert_eq!(e.clock.shared_ns(0), 1_000_000);
    assert!(e.clock.on_tick(10_000) && !e.clock.on_tick(10_500));

    // A document saved before the clock and the model choices were stored still opens: the
    // clock defaults to the kernel's nanosecond from zero and no model choice is invented.
    let older: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with("clock ") && !l.starts_with("model "))
        .collect();
    let opened = Experiment::open(&older.join("\n")).expect("an older document");
    assert_eq!(opened.clock, Clock::default());
    assert!(opened.model_choices.is_empty());
    assert_eq!(opened.period_ns, e.period_ns);
    assert_eq!(opened.circuit, e.circuit);
    assert_eq!(opened.recorded, e.recorded);
    assert_eq!(
        Experiment {
            clock: e.clock,
            model_choices: e.model_choices.clone(),
            ..opened
        },
        e
    );
}

#[test]
fn an_experiment_off_its_clock_is_refused_before_it_runs() {
    let circuit = revision();
    let mut without = stored_experiment();
    without.clock.resolution_ns = 0;
    assert!(matches!(without.check(&circuit), Err(Refusal::Invalid(_))));

    let mut off_tick = stored_experiment();
    off_tick.clock.resolution_ns = 3_000;
    assert!(matches!(off_tick.check(&circuit), Err(Refusal::Invalid(_))));

    // On its own ticks it runs, and the plan is one candidate of eleven samples.
    let plan = stored_experiment().check(&circuit).unwrap();
    assert_eq!(plan.candidates, [None]);
    assert_eq!(plan.samples, 11);
    assert_eq!(plan.values, 11);
}

#[test]
fn an_unsupported_observation_withholds_the_pass_instead_of_failing_it() {
    let circuit = revision();
    let mut e = stored_experiment();
    // A probe on a net the circuit does not have: the question cannot be answered here.
    e.probes.push(Probe::ideal("Nowhere", 9, 0));
    e.assertions.push(Assertion::At {
        probe: 1,
        time_ns: 100_000,
        expected: 2.5,
    });
    let results = e.run(&circuit).unwrap();
    let verdicts = &results.runs[0].verdicts;
    assert_eq!(verdicts[0].word(), "pass");
    assert_eq!(verdicts[1], Verdict::Unsupported);
    assert!(
        !verdicts[1].failed(),
        "an unanswerable question is not a failure"
    );
    assert_eq!(
        verdicts[1].withheld(),
        Some("the circuit cannot answer this observation")
    );
    // The four withheld reasons never collapse into one another.
    let reasons: Vec<Option<&'static str>> = [
        Verdict::Pass(2.5),
        Verdict::Fail(2.5),
        Verdict::Missing,
        Verdict::Incomplete,
        Verdict::Unsupported,
    ]
    .iter()
    .map(|v| v.withheld())
    .collect();
    assert_eq!(reasons[0], None);
    let mut told: Vec<&'static str> = reasons[1..].iter().map(|r| r.unwrap()).collect();
    told.sort_unstable();
    told.dedup();
    assert_eq!(told.len(), 4);
}
