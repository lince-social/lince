//! `bench_scope` and `bench_limits` from [the Workbench Record](../../../institute/trails/ailuros/Workbench.lingua),
//! on the instrument half: the trigger, the cursors, the events and the display reduction.
//!
//! The circuit is stage 071's RC edge — an initially discharged 1 µF capacitor charged through
//! 1 kΩ from a 5 V step — whose half-supply crossing is `R·C·ln 2` = 0.693147 ms, and stage
//! 071's divider for the pulse. Everything asserted here is read from solver samples: the
//! display rate and the reduction are asked for afterwards and change nothing.

use lince_kernel::{Master, Stepping};
use lince_network_instruments::solver::{Element, Group, Model, groups};
use lince_network_instruments::{
    Bench, Capture, Circuit, Class, Damage, Edge, Event, EventKind, Fault, Kind, Part, PartModel,
    Phase, Policy, Probe, ProbeId, Rated, Rating, Reduction, Setup, SetupError, Trigger, Verdict,
    Watch, evaluate,
};

const AUTHORITY: u64 = 117;
/// The capture's sample period for the edge: 50 µs of simulation time.
const PERIOD: u64 = 50_000;
/// The display shows 1 ms of simulation time per second.
const SIMULATED_NS_PER_SECOND: u64 = 1_000_000;
/// `R·C·ln 2` for 1 kΩ and 1 µF: when the step reaches half supply.
const HALF_SUPPLY_NS: f64 = 693_147.18;
/// `R·C·ln(7/3)` for 1 kΩ and 1 µF: the 30 % to 70 % rise of the same step.
const RISE_NS: f64 = 847_297.86;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}

fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}

fn supply() -> Element {
    element(0, 1, 0, Model::Voltage { volts: 5. })
}

fn divider() -> Vec<Element> {
    vec![
        supply(),
        element(1, 1, 2, r(1000.)),
        element(2, 2, 0, r(1000.)),
    ]
}

fn rc() -> Vec<Element> {
    vec![
        supply(),
        element(1, 1, 2, r(1000.)),
        element(
            2,
            2,
            0,
            Model::Capacitor {
                farads: 1e-6,
                initial_volts: 0.,
            },
        ),
    ]
}

/// 5 V straight across a 1 kΩ test part: 25 mW.
fn test_part() -> Vec<Element> {
    vec![supply(), element(1, 1, 0, r(1000.))]
}

fn group(parts: &[Element]) -> Group {
    groups(AUTHORITY, 1, parts, &[0]).unwrap().remove(0)
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

fn edge_setup(channel: ProbeId) -> Setup {
    Setup {
        channels: vec![channel],
        source: channel,
        trigger: Trigger::Edge {
            edge: Edge::Rising,
            level: 2.5,
        },
        period_ns: PERIOD,
        pre: 8,
        post: 40,
        window_ns: 5_000_000,
    }
}

/// Records every sample from the first one: a level every reading meets.
fn from_the_start(channel: ProbeId, period_ns: u64, post: usize) -> Setup {
    Setup {
        channels: vec![channel],
        source: channel,
        trigger: Trigger::Level {
            above: true,
            level: f64::MIN,
        },
        period_ns,
        pre: 0,
        post,
        window_ns: period_ns,
    }
}

/// Drives the master frame by frame as a display at `hz` does, until `until`.
fn frames(m: &mut Master, hz: u64, until: u64) {
    let frame = SIMULATED_NS_PER_SECOND.div_ceil(hz);
    let mut t = 0;
    while t < until {
        t = (t + frame).min(until);
        m.advance_to(t);
    }
}

/// The RC edge captured through one ideal probe, driven at `hz` frames of display.
fn rc_edge(hz: u64) -> Bench {
    let mut bench = Bench::new("RC edge", group(&rc()));
    let probe = bench.attach(Probe::ideal("Output", 2, 0)).unwrap();
    bench.arm(edge_setup(probe)).unwrap();
    let mut m = Master::new();
    let id = m.add(Box::new(bench));
    frames(&mut m, hz, 4_000_000);
    Bench::from_snapshot("RC edge", &m.snapshots()[id as usize]).expect("the bench back")
}

#[test]
fn bench_scope_recovers_the_half_supply_crossing_at_two_display_rates() {
    let mut triggers = Vec::new();
    for hz in [60, 144] {
        let bench = rc_edge(hz);
        let capture = bench.capture().expect("a capture");
        assert_eq!(capture.phase(), Phase::Done);
        let trigger = capture.trigger_ns().expect("triggered");
        // The Record's 0.693147 ms within 1 µs, at either display rate.
        close(trigger as f64, HALF_SUPPLY_NS, 1_000.);
        close(capture.trigger_sample().unwrap().values[0], 2.5, 1e-4);
        triggers.push(trigger);
    }
    // The two display rates recover the same instant, not merely two close ones.
    assert_eq!(triggers[0], triggers[1]);
}

#[test]
fn two_display_reductions_give_the_same_events_the_same_readout_and_the_same_measurement() {
    let bench = rc_edge(60);
    let capture = bench.capture().expect("a capture");
    let before = (
        capture.events(),
        capture.readout(0, 1_000_000),
        capture.measure(0, (0, 1_000_000)),
        capture.trigger_ns(),
    );

    let coarse = capture.drawn(0, Reduction { target_points: 5 }).unwrap();
    let fine = capture
        .drawn(
            0,
            Reduction {
                target_points: 4_096,
            },
        )
        .unwrap();
    let after = (
        capture.events(),
        capture.readout(0, 1_000_000),
        capture.measure(0, (0, 1_000_000)),
        capture.trigger_ns(),
    );
    assert_eq!(before, after, "reduction changed a reading or an event");

    // The two traces are different drawings of one record.
    assert_eq!(coarse.points.len(), 5);
    assert_eq!(fine.points.len(), capture.len());
    assert!(coarse.decimated && !fine.decimated);
    assert_eq!(coarse.gaps, fine.gaps);
    assert_eq!(
        coarse.sample_interval_ns, fine.sample_interval_ns,
        "the recorded interval is not a display choice"
    );
    assert!(coarse.clipped.is_empty() && fine.clipped.is_empty());

    // Compressing keeps the extremes: the coarse envelope is the fine one's.
    let peak = |points: &[lince_network_instruments::Point]| {
        points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
                (a.0.min(p.min), a.1.max(p.max))
            })
    };
    assert_eq!(peak(&coarse.points), peak(&fine.points));

    // The trigger is at the trigger, both times, and the cursors still read the solver's data.
    let readout = capture.readout(0, 1_000_000).expect("two cursors");
    assert_eq!(readout.a.time_ns, capture.trigger_ns().unwrap());
    assert_eq!(readout.dt_ns, 1_000_000);
    assert!(readout.dv[0] > 0.);
}

#[test]
fn the_rise_time_is_the_thirty_to_seventy_per_cent_transition() {
    // Ten time constants at 10 µs: 0 % is the window's own minimum, 100 % its maximum.
    let mut bench = Bench::new("RC rise", group(&rc()));
    let probe = bench.attach(Probe::ideal("Output", 2, 0)).unwrap();
    bench.arm(from_the_start(probe, 10_000, 1_000)).unwrap();
    bench.advance_to(10_000_000);
    let capture = bench.capture().expect("a capture");
    assert_eq!(capture.phase(), Phase::Done);

    let measured = capture.measure(probe, (0, 10_000_000)).expect("a window");
    close(measured.min, 0., 1e-9);
    close(measured.max, 5. * (1. - (-10f64).exp()), 1e-3);
    close(measured.peak_to_peak, measured.max - measured.min, 1e-12);
    assert_eq!(measured.unit, "V");
    // `R·C·ln(7/3)` within two sample periods; nothing here reports a 10 %–90 % figure.
    let rise = measured.rise_ns.expect("a rise");
    close(rise as f64, RISE_NS, 20_000.);
    assert_eq!(measured.fall_ns, None, "a rise alone is not also a fall");
}

#[test]
fn a_mid_run_restore_keeps_the_trigger_the_channel_and_the_circuit() {
    let mut bench = Bench::new("RC edge", group(&rc()));
    let probe = bench.attach(Probe::ideal("Output", 2, 0)).unwrap();
    bench.arm(edge_setup(probe)).unwrap();
    bench.advance_to(1_000_000);

    let circuit = bench.get_state();
    let display = bench.capture_checkpoint().expect("a capture");
    let trigger = display.trigger_ns().expect("triggered");
    close(trigger as f64, HALF_SUPPLY_NS, 1_000.);
    assert_eq!(display.channels(), &[probe]);
    assert_eq!(display.trigger(), edge_setup(probe).trigger);
    assert_eq!(display.circuit(), Some(bench.circuit()));
    assert_eq!(display.time_ns(), 1_000_000);

    bench.advance_to(4_000_000);
    let finished = bench.capture().cloned().expect("a capture");
    assert_eq!(finished.phase(), Phase::Done);

    // The display alone cannot be pasted onto a circuit that has moved on.
    assert_eq!(
        bench.restore_capture(&display),
        Err(Fault::Setup(SetupError::OtherTime))
    );

    // A mid-run restore: the circuit first, then the display it was taken with.
    bench.set_state(&circuit).unwrap();
    bench.restore_capture(&display).unwrap();
    let back = bench.capture().expect("a capture");
    assert_eq!(back.trigger_ns(), Some(trigger));
    assert_eq!(back.setup().channels, [probe]);
    assert_eq!(back.circuit(), Some(bench.circuit()));
    assert_eq!(bench.group().time_ns(), 1_000_000);
    assert_eq!(
        bench.probe(probe).map(|p| p.name.clone()),
        Some("Output".to_string())
    );

    // From there the run reaches the same record again.
    bench.advance_to(4_000_000);
    assert_eq!(bench.capture(), Some(&finished));
}

#[test]
fn a_record_of_another_circuit_is_refused_rather_than_accepted() {
    let mut bench = Bench::new("RC edge", group(&rc()));
    let probe = bench.attach(Probe::ideal("Output", 2, 0)).unwrap();
    bench.arm(edge_setup(probe)).unwrap();
    bench.advance_to(1_000_000);
    let display = bench.capture_checkpoint().expect("a capture");

    // The same RC with a meter on it is another circuit: one more element.
    let mut loaded = Bench::new("RC edge, meter", group(&rc()));
    let there = loaded.attach(Probe::ideal("Output", 2, 0)).unwrap();
    loaded
        .attach(Probe::meter("Meter", 2, 0, 1_000., 100))
        .unwrap();
    loaded.arm(edge_setup(there)).unwrap();
    loaded.advance_to(1_000_000);
    assert_ne!(loaded.circuit(), bench.circuit());
    assert_eq!(
        loaded.restore_capture(&display),
        Err(Fault::Setup(SetupError::OtherCircuit))
    );

    // The same refusal at the capture itself, with nothing of the record touched.
    let mut theirs = loaded.capture().cloned().expect("a capture");
    let was = theirs.clone();
    assert_eq!(theirs.restore(&display), Err(SetupError::OtherCircuit));
    assert_eq!(theirs, was);
}

#[test]
fn decimation_keeps_a_spike_the_solver_recorded() {
    // A 20 V pulse on the divider's supply: 10 V at SENSE for 0.2 ms of a 3 ms record.
    let mut bench = Bench::new("Pulse", group(&divider()));
    let probe = bench.attach(Probe::ideal("SENSE", 2, 0)).unwrap();
    bench
        .arm(Setup {
            channels: vec![probe],
            source: probe,
            trigger: Trigger::Edge {
                edge: Edge::Rising,
                level: 5.,
            },
            period_ns: 100_000,
            pre: 20,
            post: 20,
            window_ns: 5_000_000,
        })
        .unwrap();
    bench.advance_to(1_000_000);
    bench.edit(0, Model::Voltage { volts: 20. }).unwrap();
    bench.advance_to(1_300_000);
    bench.edit(0, Model::Voltage { volts: 5. }).unwrap();
    bench.advance_to(4_000_000);

    let capture = bench.capture().expect("a capture");
    assert_eq!(capture.phase(), Phase::Done);
    assert_eq!(capture.trigger_ns(), Some(1_100_000));
    let spike: Vec<u64> = capture
        .samples()
        .iter()
        .filter(|s| s.values[0] > 5.)
        .map(|s| s.time_ns)
        .collect();
    assert_eq!(spike, [1_100_000, 1_200_000, 1_300_000]);

    // Four points over the whole record: the spike is inside a bucket and still drawn.
    let coarse = capture
        .drawn(probe, Reduction { target_points: 4 })
        .unwrap();
    assert!(coarse.decimated);
    assert_eq!(coarse.points.len(), 4);
    let drawn_peak = coarse
        .points
        .iter()
        .fold(f64::NEG_INFINITY, |a, p| a.max(p.max));
    close(drawn_peak, 10., 1e-9);

    // And the crossing is still an event of the record, at either rate.
    let events = capture.events();
    let fine = capture
        .drawn(
            probe,
            Reduction {
                target_points: 2_048,
            },
        )
        .unwrap();
    assert!(!fine.decimated);
    assert_eq!(events, capture.events());
    assert!(events.contains(&Event {
        at_ns: 1_100_000,
        kind: EventKind::Crossing {
            level: 5.,
            edge: Edge::Rising,
        },
    }));
    assert!(events.contains(&Event {
        at_ns: 1_400_000,
        kind: EventKind::Crossing {
            level: 5.,
            edge: Edge::Falling,
        },
    }));
    assert!(events.contains(&Event {
        at_ns: 1_100_000,
        kind: EventKind::Trigger,
    }));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Gap | EventKind::Clipped))
    );
}

/// The 1 kΩ test part with a synthetic power rating, and the supply beside it.
fn rated_circuit(limit_watts: f64, dwell_ns: u64, damage: Option<Damage>) -> Circuit {
    let part = Part::native(1, "Test part", 1, 0, r(1000.)).rated(Rating {
        rated: Rated::Power,
        limit: limit_watts,
        dwell_ns,
        damage,
    });
    Circuit {
        authority: AUTHORITY,
        parts: vec![
            Part::native(0, "Supply", 1, 0, Model::Voltage { volts: 5. }),
            part,
        ],
        references: vec![0],
    }
}

/// 12 ms of the test part's voltage every 500 µs, with the supply taken to 0 V at `off_ns`.
fn across_the_part(off_ns: Option<u64>) -> Bench {
    let mut bench = Bench::new("Test part", group(&test_part()));
    let probe = bench.attach(Probe::ideal("Across", 1, 0)).unwrap();
    bench.arm(from_the_start(probe, 500_000, 24)).unwrap();
    if let Some(at) = off_ns {
        bench.advance_to(at);
        bench.edit(0, Model::Voltage { volts: 0. }).unwrap();
    }
    bench.advance_to(12_000_000);
    bench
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
fn bench_limits_trips_at_the_dwell_and_never_trips_for_a_shorter_pulse() {
    let bench = across_the_part(None);
    let capture = bench.capture().expect("a capture");
    assert_eq!(capture.phase(), Phase::Done);
    // 5 V across 1 kΩ is 25 mW, from the solver and from the record alike.
    close(bench.group().watts(1).unwrap(), 0.025, 1e-12);
    close(capture.samples()[0].values[0], 5., 1e-12);

    let circuit = rated_circuit(0.02, 10_000_000, None);
    let found = evaluate(capture, &circuit, &|id| (id == 1).then_some(0));
    assert_eq!(found.len(), 1, "one breach, nothing else");
    assert_eq!(found[0].class(), Class::Rating);
    assert_eq!(exceeded(&found[0].kind), (0, None, Some(10_000_000)));
    close(
        found[0].limits[0].observed.expect("the peak seen"),
        0.025,
        1e-9,
    );
    assert_eq!(found[0].limits[0].dwell_ns, Some(10_000_000));
    assert!(found[0].damage.is_none());

    // The same part, above the same limit for 9 ms: back within it before the dwell is out.
    let pulsed = across_the_part(Some(9_000_000));
    let record = pulsed.capture().expect("a capture");
    let found = evaluate(record, &circuit, &|id| (id == 1).then_some(0));
    assert_eq!(found.len(), 1);
    let (onset, cleared, fault) = exceeded(&found[0].kind);
    assert_eq!((onset, fault), (0, None), "a 9 ms pulse never trips");
    assert_eq!(cleared, Some(9_500_000));
    close(record.samples().last().unwrap().values[0], 0., 1e-12);
}

#[test]
fn a_breach_reports_a_limit_and_leaves_every_sample_and_the_conduction_as_they_were() {
    let bench = across_the_part(None);
    let capture = bench.capture().expect("a capture");
    let conduction = bench.group().get_state();
    let samples: Vec<Vec<u64>> = capture
        .samples()
        .iter()
        .map(|s| s.values.iter().map(|v| v.to_bits()).collect())
        .collect();
    let record = capture.clone();

    // A damage state the author wrote is a second finding of a second class: a prediction.
    let damage = Damage {
        name: "open".to_string(),
        model: r(1e12),
        imposed: true,
    };
    let circuit = rated_circuit(0.02, 10_000_000, Some(damage.clone()));
    let found = evaluate(capture, &circuit, &|id| (id == 1).then_some(0));
    assert_eq!(
        found.iter().map(|f| f.class()).collect::<Vec<_>>(),
        [Class::Rating, Class::Damage]
    );
    assert_eq!(found[1].kind, Kind::Damaged);
    assert_eq!(found[1].damage.as_ref(), Some(&damage));
    assert_eq!(found[1].at_ns, Some(10_000_000));
    assert_ne!(found[0].kind, found[1].kind);

    // Nothing moved: not one sample, not one element, not the solved state.
    let after: Vec<Vec<u64>> = capture
        .samples()
        .iter()
        .map(|s| s.values.iter().map(|v| v.to_bits()).collect())
        .collect();
    assert_eq!(samples, after, "a breach rewrote a recorded sample");
    assert_eq!(capture, &record);
    assert_eq!(bench.group().get_state(), conduction);
    assert_eq!(bench.group().elements(), test_part());
    close(bench.group().watts(1).unwrap(), 0.025, 1e-12);
}

#[test]
fn a_rating_with_no_channel_is_withheld_and_an_unsupported_model_is_not_a_failure() {
    let bench = across_the_part(None);
    let capture = bench.capture().expect("a capture");

    // No channel carries the part's voltage: neither met nor exceeded.
    let circuit = rated_circuit(0.02, 10_000_000, None);
    let found = evaluate(capture, &circuit, &|_| None);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].kind,
        Kind::Unobserved {
            rated: Rated::Power
        }
    );
    assert_eq!(found[0].class(), Class::Rating);
    assert_eq!(found[0].limits[0].observed, None);

    // A model the native solver has no equations for withholds the decision as well, as a
    // finding about the model — never as a failing part.
    let mut other = rated_circuit(0.02, 10_000_000, None);
    other.parts[1].model = PartModel::Other {
        kind: "vendor subcircuit".to_string(),
    };
    let found = evaluate(capture, &other, &|id| (id == 1).then_some(0));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, Kind::UnsupportedModel);
    assert_eq!(found[0].class(), Class::Model);

    let verdict = Verdict::of_model(&other.parts[1].model).expect("a withheld verdict");
    assert_eq!(verdict, Verdict::Unsupported);
    assert!(!verdict.failed() && !verdict.passed());
    assert_eq!(
        verdict.withheld(),
        Some("the circuit cannot answer this observation")
    );
    assert_eq!(Verdict::of_model(&other.parts[0].model), None);
}

/// A capture can be read for events and drawn without the bench that made it.
#[test]
fn a_capture_read_from_a_snapshot_keeps_its_events_and_its_circuit() {
    let bench = rc_edge(144);
    let capture: Capture = bench.capture().cloned().expect("a capture");
    assert_eq!(capture.circuit(), Some(bench.circuit()));
    assert_eq!(capture.at_ns(), bench.group().time_ns());
    assert_eq!(capture.unit(0), "V");
    assert!(capture.events().contains(&Event {
        at_ns: capture.trigger_ns().unwrap(),
        kind: EventKind::Trigger,
    }));
}

/// The lamp of `Blink.lingua` while its trigger output Q is high: Q = 1 at the 5 V rail, R1 to
/// the 10 µF capacitor at SENSE = 2 starting at 5/3 V, and R2 = 300 Ω to the LED anode = 3, whose
/// exponential diode (0.10 V, `0.01 / (exp(20) − 1)` A) stands at 2 V and 10 mA. R2 dissipates
/// (5 − 2)² / 300 = 30 mW. R2 carries a synthetic continuous power rating of `limit_watts` for
/// 10 ms and no damage state: a rating check alone predicts no temperature and no failure.
fn rated_lamp(limit_watts: f64) -> Circuit {
    const R2: u64 = 3;
    Circuit {
        authority: AUTHORITY,
        parts: vec![
            Part::native(0, "Battery", 1, 0, Model::Voltage { volts: 5. }),
            Part::native(1, "R1", 1, 2, r(72_134.752)),
            Part::native(
                2,
                "C1",
                2,
                0,
                Model::Capacitor {
                    farads: 10e-6,
                    initial_volts: 5. / 3.,
                },
            ),
            Part::native(R2, "R2", 1, 3, r(300.)).rated(Rating {
                rated: Rated::Power,
                limit: limit_watts,
                dwell_ns: 10_000_000,
                damage: None,
            }),
            Part::native(
                4,
                "LED",
                3,
                0,
                Model::Diode {
                    saturation_amps: 0.01 / (20_f64.exp() - 1.),
                    thermal_volts: 0.10,
                },
            ),
        ],
        references: vec![0],
    }
}

#[test]
fn blink_limits_breach_at_ten_milliseconds_then_hold_at_a_doubled_rating() {
    const R2: u64 = 3;
    let policy = Policy {
        check_ns: 100_000,
        pause_on: Vec::new(),
    };
    // 25 mW for 10 ms against 30 mW from the first instant: a breach at exactly 10 ms.
    let mut tight = Watch::new("Blinking lamp", rated_lamp(0.025), policy.clone());
    assert!(tight.design().is_empty(), "{:?}", tight.design());
    let watts = tight.reading(R2).expect("R2 is read");
    let (volts, amps) = (watts.volts.valid().unwrap(), watts.amps.valid().unwrap());
    close(volts * amps, 0.030, 1e-4);
    tight.advance_to(20_000_000);
    assert_eq!(tight.log().len(), 1, "{:?}", tight.log());
    let breach = &tight.log()[0];
    assert_eq!(breach.class(), Class::Rating);
    assert_eq!(breach.parts, vec![R2]);
    assert_eq!(exceeded(&breach.kind), (0, None, Some(10_000_000)));
    assert_eq!(breach.limits[0].dwell_ns, Some(10_000_000));
    close(
        breach.limits[0].observed.expect("the peak seen"),
        0.030,
        1e-4,
    );
    assert!(breach.damage.is_none(), "no damage state was authored");
    assert!(tight.faulted());
    let first = tight.log().to_vec();

    // Change only the test rating to 50 mW and repeat from reset: a new run at time 0 on the
    // same circuit, which never breaches.
    let relaxed = rated_lamp(0.050);
    let mut changed = rated_lamp(0.025);
    changed.parts[R2 as usize].ratings[0].limit = 0.050;
    assert_eq!(changed, relaxed, "the rating is the only difference");
    let mut loose = Watch::new("Blinking lamp", relaxed, policy);
    loose.restart();
    assert_eq!(loose.now(), 0);
    loose.advance_to(20_000_000);
    assert!(
        loose
            .log()
            .iter()
            .all(|f| !matches!(f.kind, Kind::RatingExceeded { .. })),
        "{:?}",
        loose.log()
    );
    assert!(!loose.faulted());
    let held = loose.reading(R2).expect("R2 is read");
    close(
        held.volts.valid().unwrap() * held.amps.valid().unwrap(),
        0.030,
        1e-4,
    );

    // Both results are kept: the second run left the first one's record as it was.
    assert_eq!(tight.log(), first.as_slice());
    assert!(tight.faulted());
}

/// The spectrum of a solved capture, not of a synthetic tone: a 0–5 V, 1 kHz square wave into
/// 1 kΩ and 0.1 µF, sampled 64 times a period once the filter is in its periodic state. Each
/// bin is checked against the discrete transform of the analytic waveform, and the odd
/// harmonics against the Fourier series through the filter's own response.
#[test]
fn a_square_wave_through_an_rc_has_the_spectrum_of_its_analytic_waveform() {
    use lince_network_instruments::spectrum::{Window, analyse};
    const HALF: u64 = 500_000;
    const SAMPLE: u64 = 15_625;
    const N: usize = 1024;
    let tau = 1000. * 0.1e-6;
    let mut bench = Bench::new(
        "square into RC",
        group(&[
            element(0, 1, 0, Model::Voltage { volts: 0. }),
            element(1, 1, 2, r(1000.)),
            element(
                2,
                2,
                0,
                Model::Capacitor {
                    farads: 0.1e-6,
                    initial_volts: 0.,
                },
            ),
        ]),
    );
    let probe = bench.attach(Probe::ideal("Output", 2, 0)).unwrap();
    let mut level = 0.;
    let mut toggle = |bench: &mut Bench, at: u64| {
        Stepping::advance_to(bench, at);
        level = 5. - level;
        bench.edit(0, Model::Voltage { volts: level }).unwrap();
    };
    // Twenty periods settle the filter to within exp(−100) of its periodic state.
    for k in 0..40 {
        toggle(&mut bench, k * HALF);
    }
    let start = 40 * HALF;
    Stepping::advance_to(&mut bench, start);
    bench.arm(from_the_start(probe, SAMPLE, N - 1)).unwrap();
    for k in 40..73 {
        toggle(&mut bench, k * HALF);
    }
    let capture = bench.capture().expect("a capture");
    assert_eq!(capture.phase(), Phase::Done);
    assert_eq!(capture.len(), N);
    let spectrum = analyse(capture, probe, Window::Rectangular, || false).unwrap();
    assert_eq!(spectrum.rate, 64_000.);
    assert_eq!(spectrum.start_ns, start);

    // The periodic state: high from each rising edge, starting at 5/(1+a) after the low half.
    let a = (-(HALF as f64) * 1e-9 / tau).exp();
    let (top, bottom) = (5. / (1. + a), 5. * a / (1. + a));
    let analytic = |ns: u64| {
        let into = ((ns - start) % (2 * HALF)) as f64 * 1e-9;
        if into < HALF as f64 * 1e-9 {
            5. + (bottom - 5.) * (-into / tau).exp()
        } else {
            top * (-(into - HALF as f64 * 1e-9) / tau).exp()
        }
    };
    let dft = |bin: usize| {
        let (mut re, mut im) = (0., 0.);
        for n in 0..N {
            let phase = std::f64::consts::TAU * (bin * n) as f64 / N as f64;
            let v = analytic(start + n as u64 * SAMPLE);
            re += v * phase.cos();
            im -= v * phase.sin();
        }
        let factor = if bin == 0 { 1. } else { 2. };
        factor * re.hypot(im) / N as f64
    };
    close(spectrum.amplitudes[0], 2.5, 1e-4);
    for bin in [0, 16, 32, 48, 80, 112] {
        close(spectrum.amplitudes[bin], dft(bin), 1e-3);
    }
    // 1 kHz is bin 16. Odd harmonics follow 10/(kπ) through |H| = 1/√(1 + (f/fc)²); even ones
    // vanish. Aliases of the harmonics above 32 kHz stay under 1 % of the first and the third.
    let corner = 1. / (std::f64::consts::TAU * tau);
    for k in [1_usize, 3] {
        let f = 1000. * k as f64;
        let series = 10. / (k as f64 * std::f64::consts::PI) / (1. + (f / corner).powi(2)).sqrt();
        let seen = spectrum.amplitudes[16 * k];
        assert!(
            (seen / series - 1.).abs() < 1e-2,
            "harmonic {k}: {seen} V against {series} V"
        );
    }
    for k in [2_usize, 4] {
        assert!(spectrum.amplitudes[16 * k] < 1e-3, "harmonic {k}");
    }
}
