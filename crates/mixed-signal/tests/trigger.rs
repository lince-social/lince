//! The blinking lamp's trigger as a mixed-signal capability beside the electrical primitives
//! (Behavior, "Add the blinking lamp trigger as a separate mixed-signal capability"): stored in an
//! `ailuros.behavior/1` definition, expanded with the sheet's own R1, C1, R2 and LED, and run.
//!
//! The expectations are independent of this code: `τ ln 2` per half-cycle, Kirchhoff at the LED
//! (5 V − 300 Ω × 10 mA = 2 V, where the diode carries exactly 10 mA), Ohm's law on the sampled
//! receiver's load, and the sampled sequence 13 states (low, high, high, low, low).
use lince_mixed_signal::behavior::{
    self, Analysis, Definition, Error, Inputs, Limits, OccurrenceKey, parse,
};
use lince_mixed_signal::trigger::{
    self, BLINK_PORTS, Bound, Cause, Input, KIND, Level, Next, Polarity, Spec, Trigger, blink,
    blink_definition, led, lit,
};
use lince_network_solver::{Element, ElementId, Group, Model, Node, groups};
use serde_json::{Value, json};

const RET: Node = 0;
const Q: Node = 1;
const SENSE: Node = 2;
const ANODE: Node = 3;
const VCC: Node = 4;

const BATTERY: ElementId = 0;
const R1: ElementId = 1;
const C1: ElementId = 2;
const R2: ElementId = 3;
const LED: ElementId = 4;

const NOMINAL_R1: f64 = 72_134.752;
const MS: u64 = 1_000_000;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

/// One occurrence of `definition` on the trigger's ports [`BLINK_PORTS`] = VCC, RET, SENSE, Q,
/// solved in one group with `parts`, whose element ids end below `first`.
fn solve(definition: &Definition, parts: Vec<Element>, first: ElementId) -> (Group, Bound) {
    let key = OccurrenceKey {
        occurrence: "U1".to_owned(),
        ports: vec![VCC, RET, SENSE, Q],
        first_private_node: 5,
        first_element: first,
    };
    let inputs = Inputs::new(definition, 1, Analysis::Transient);
    let expansion = definition.expand(&key, &inputs).unwrap();
    assert!(expansion.refusals.is_empty(), "{:?}", expansion.refusals);
    let bound = expansion.trigger.clone().expect("the trigger is expanded");
    assert_eq!((bound.drive, bound.mirror), (first, first + 1));
    let mut all = parts;
    all.extend(expansion.elements);
    let mut solved = groups(13, 1, &all, &[RET]).unwrap();
    assert_eq!(solved.len(), 1, "the trigger and its network are one solver group");
    (solved.remove(0), bound)
}

/// The lamp of `Blink.lingua`: a 5 V battery, R1 from Q to SENSE, C1 at 5/3 V, R2 and the
/// synthetic LED from Q to RET.
fn lamp(definition: &Definition) -> (Group, Bound) {
    let parts = vec![
        Element {
            id: BATTERY,
            a: VCC,
            b: RET,
            model: Model::Voltage { volts: 5. },
        },
        Element {
            id: R1,
            a: Q,
            b: SENSE,
            model: Model::Resistor { ohms: NOMINAL_R1 },
        },
        Element {
            id: C1,
            a: SENSE,
            b: RET,
            model: Model::Capacitor {
                farads: 10e-6,
                initial_volts: 5. / 3.,
            },
        },
        Element {
            id: R2,
            a: Q,
            b: ANODE,
            model: Model::Resistor { ohms: 300. },
        },
        Element {
            id: LED,
            a: ANODE,
            b: RET,
            model: led(),
        },
    ];
    solve(definition, parts, 5)
}

/// While Q is high: 5 V at Q, 2 V across the LED at 10 mA and lit, and the battery delivering
/// R1's and R2's currents exactly once, through the trigger's own supply draw.
fn check_high(g: &Group, t: &Trigger) {
    assert_eq!(t.output(), Some(Level::High));
    close(g.volts(Q).unwrap(), 5., 1e-9);
    close(g.volts(ANODE).unwrap(), 2., 1e-3);
    close(g.amps(LED).unwrap(), 0.010, 1e-6);
    assert!(lit(g.amps(LED).unwrap()), "the LED indicator is lit");
    let delivered = g.amps(R1).unwrap() + g.amps(R2).unwrap();
    close(t.drawn_amps(g).unwrap(), delivered, 1e-9);
    close(-g.amps(BATTERY).unwrap(), delivered, 1e-9);
}

/// While Q is low: Q at RET, the LED dark and the battery delivering nothing.
fn check_low(g: &Group, t: &Trigger) {
    assert_eq!(t.output(), Some(Level::Low));
    close(g.volts(Q).unwrap(), 0., 1e-9);
    close(g.amps(LED).unwrap(), 0., 1e-6);
    assert!(!lit(g.amps(LED).unwrap()), "the LED indicator is dark");
    close(t.drawn_amps(g).unwrap(), 0., 1e-9);
    close(g.amps(BATTERY).unwrap(), 0., 1e-9);
}

/// A behavior document carrying `trigger` and no primitive.
fn document(trigger: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": behavior::SCHEMA,
        "id": "schmitt-under-test",
        "revision": "1",
        "interface": KIND,
        "evaluator": lince_mixed_signal::dialect::EVALUATOR,
        "ports": BLINK_PORTS,
        "elements": [],
        "trigger": trigger,
        "analyses": ["transient"],
        "limits": {"drive": "ideal rails"},
        "provenance": {"origin": "test", "validation": "analytic only"},
    }))
    .unwrap()
}

#[test]
fn schmitt_trigger() {
    // The trigger is not a primitive: the registry refuses it, the definition carries it apart.
    assert!(behavior::primitive("schmitt").is_err());
    assert!(behavior::primitive(KIND).is_err());

    // Stored and read back through the behavior reader, the continuous trigger runs the lamp.
    let stored = serde_json::to_value(blink(Input::Continuous)).unwrap();
    let read = parse(&document(stored.clone())).unwrap();
    read.check(&Limits::default()).unwrap();
    let spec = read.trigger.clone().unwrap();
    assert_eq!(
        (spec.polarity, spec.input, spec.initial),
        (Polarity::Inverting, Input::Continuous, Level::High)
    );
    let (mut g, bound) = lamp(&read);
    let mut t = Trigger::attach(bound, &mut g).unwrap();
    assert!(matches!(t.next(), Next::Rising(v) if (v - 10. / 3.).abs() < 1e-12));
    close(g.volts(SENSE).unwrap(), 5. / 3., 1e-9);
    check_high(&g, &t);

    // Twenty edges, each half-cycle τ ln 2 within 1 ms and the total within 2 ms, alternating
    // off and on; each crossing at its own threshold, the opposite one armed next.
    let half = NOMINAL_R1 * 10e-6 * std::f64::consts::LN_2;
    close(half, 0.5, 1e-3);
    let first = t.run_to(&mut g, 2_250 * MS).unwrap();
    assert_eq!(first.edges.len(), 4);
    let (state, checkpoint) = (g.get_state(), t.checkpoint());
    let rest = t.run_to(&mut g, 10_250 * MS).unwrap();
    let edges: Vec<_> = first.edges.iter().chain(&rest.edges).copied().collect();
    assert_eq!(edges.len(), 20);
    let mut previous = 0;
    for (index, edge) in edges.iter().enumerate() {
        let n = index + 1;
        assert_eq!(edge.cause, Cause::Crossing);
        let (output, threshold) = if n % 2 == 1 {
            (Level::Low, 10. / 3.)
        } else {
            (Level::High, 5. / 3.)
        };
        assert_eq!(edge.output, Some(output), "edge {n} alternates off and on");
        close(edge.sense_volts, threshold, 1e-3);
        close((edge.at_ns - previous) as f64 * 1e-9, half, 1e-3);
        previous = edge.at_ns;
    }
    close(previous as f64 * 1e-9, 20. * half, 2e-3);
    check_high(&g, &t);

    // From the checkpoint at 2.25 s the same sixteen edges come back, exactly.
    g.set_state(&state).unwrap();
    t.restore(checkpoint);
    assert_eq!(t.run_to(&mut g, 10_250 * MS).unwrap().edges, rest.edges);

    // Halfway through a low interval (edge 5 at 2.5 s) Q is at RET and the LED is dark.
    g.set_state(&state).unwrap();
    t.restore(checkpoint);
    let low = t.run_to(&mut g, 2_750 * MS).unwrap();
    assert_eq!(low.edges.len(), 1);
    assert!(matches!(t.next(), Next::Falling(v) if (v - 5. / 3.).abs() < 1e-12));
    check_low(&g, &t);

    // The sampled receiver of 13 is a separate test: non-inverting, its own thresholds and
    // clock, starting low, a virtual input with no loading and a 100 Ω load on Q.
    let mut sampled = blink_definition(Input::Sampled {
        period_seconds: 1e-3,
    });
    sampled.trigger = Some(Spec {
        polarity: Polarity::NonInverting,
        rising_volts: 3.0,
        falling_volts: 1.5,
        initial: Level::Low,
        ..blink(Input::Sampled {
            period_seconds: 1e-3,
        })
    });
    sampled.check(&Limits::default()).unwrap();
    const STIMULUS: ElementId = 1;
    const LOAD: ElementId = 2;
    let parts = vec![
        Element {
            id: BATTERY,
            a: VCC,
            b: RET,
            model: Model::Voltage { volts: 5. },
        },
        Element {
            id: STIMULUS,
            a: SENSE,
            b: RET,
            model: Model::Voltage { volts: 0. },
        },
        Element {
            id: LOAD,
            a: Q,
            b: RET,
            model: Model::Resistor { ohms: 100. },
        },
    ];
    let (mut g, bound) = solve(&sampled, parts, 3);
    let mut t = Trigger::attach(bound, &mut g).unwrap();
    assert_eq!(t.output(), Some(Level::Low));
    assert_eq!(t.next(), Next::Sample(MS));
    let expect = |g: &Group, t: &Trigger, level: Level| {
        assert_eq!(t.output(), Some(level));
        let amps = match level {
            Level::High => 5. / 100.,
            Level::Low => 0.,
        };
        close(g.amps(LOAD).unwrap(), amps, 1e-6);
        close(-g.amps(BATTERY).unwrap(), amps, 1e-6);
    };
    let mut before = Level::Low;
    for (k, (volts, level)) in [
        (2.8, Level::Low),
        (3.0, Level::High),
        (2.8, Level::High),
        (1.5, Level::Low),
        (2.8, Level::Low),
    ]
    .into_iter()
    .enumerate()
    {
        let tick = (k as u64 + 1) * MS;
        t.run_to(&mut g, tick - MS / 2).unwrap();
        g.edit(g.revision(), STIMULUS, Model::Voltage { volts })
            .unwrap();
        // Between ticks nothing is read: the new level waits for the sample.
        expect(&g, &t, before);
        let run = t.run_to(&mut g, tick).unwrap();
        for edge in &run.edges {
            assert_eq!((edge.at_ns, edge.cause), (tick, Cause::Sample));
        }
        t.run_to(&mut g, tick + MS / 4).unwrap();
        expect(&g, &t, level);
        before = level;
    }

    // The controller supply removed: no logic level, Q at RET, and a level on the input past
    // the rising threshold is not read as one.
    g.edit(g.revision(), BATTERY, Model::Voltage { volts: 0. })
        .unwrap();
    g.edit(g.revision(), STIMULUS, Model::Voltage { volts: 4. })
        .unwrap();
    let lost = t.run_to(&mut g, 7_250_000).unwrap();
    assert_eq!(lost.edges.len(), 1);
    assert_eq!((lost.edges[0].cause, lost.edges[0].output), (Cause::PowerLost, None));
    assert_eq!((t.output(), t.next()), (None, Next::Power));
    close(g.volts(Q).unwrap(), 0., 1e-9);
    close(g.amps(LOAD).unwrap(), 0., 1e-9);
    // Restored at 7.25 ms, it starts from its declared state and reads the input again one period
    // later.
    g.edit(g.revision(), BATTERY, Model::Voltage { volts: 5. })
        .unwrap();
    let back = t.run_to(&mut g, 7_500_000).unwrap();
    assert_eq!(
        (back.edges[0].cause, back.edges[0].output),
        (Cause::PowerRestored, Some(Level::Low))
    );
    let read_again = t.run_to(&mut g, 8_750_000).unwrap();
    assert_eq!(read_again.edges.len(), 1);
    assert_eq!(
        (read_again.edges[0].at_ns, read_again.edges[0].cause),
        (8_250_000, Cause::Sample)
    );
    expect(&g, &t, Level::High);

    // Threshold order, kind, ports and drive are refused by name before anything runs.
    let refused = |change: &dyn Fn(&mut Value)| -> Result<(), Error> {
        let mut trigger = stored.clone();
        change(&mut trigger);
        parse(&document(trigger))?.check(&Limits::default())
    };
    let reversed = refused(&|x: &mut Value| {
        x["rising_volts"] = json!(1.0);
        x["falling_volts"] = json!(2.0);
    })
    .unwrap_err();
    assert!(reversed.to_string().contains("no hysteresis"), "{reversed}");
    let equal = refused(&|x: &mut Value| {
        let rising = x["rising_volts"].clone();
        x["falling_volts"] = rising;
    })
    .unwrap_err();
    assert!(equal.to_string().contains("no hysteresis"), "{equal}");
    let later = refused(&|x: &mut Value| x["kind"] = json!("schmitt/2")).unwrap_err();
    assert!(later.to_string().contains("kept for inspection"), "{later}");
    assert!(
        parse(&document({
            let mut x = stored.clone();
            x["kind"] = json!("schmitt/2");
            x
        }))
        .is_ok(),
        "an unsupported revision still reads, for inspection"
    );
    assert_eq!(
        refused(&|x: &mut Value| x["sense"] = json!("NOWHERE")).unwrap_err(),
        Error::DanglingPin {
            element: "trigger".to_owned(),
            pin: "NOWHERE".to_owned()
        }
    );
    assert!(refused(&|x: &mut Value| x["drive"] = json!("push-pull")).is_err());
    let never = json!({"sampled": {"period_seconds": 0.0}});
    assert!(refused(&|x: &mut Value| x["input"] = never.clone()).is_err());
    assert!(refused(&|x: &mut Value| x["power"]["minimum_volts"] = json!(-1.0)).is_err());
    // The synthetic LED is the lamp's: exactly 10 mA at 2 V, lit only above 5 mA.
    let Model::Diode {
        saturation_amps,
        thermal_volts,
    } = led()
    else {
        panic!("the LED is the exponential diode");
    };
    close(saturation_amps * (2. / thermal_volts).exp_m1(), 0.010, 1e-15);
    assert!(lit(0.0051) && !lit(trigger::LIT_AMPS) && !lit(0.));
}
