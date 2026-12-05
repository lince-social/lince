//! Stage 117's completion checks on the divider and RC fixtures of stage 071, with analytic
//! references: an ideal probe and a 10 kΩ meter on a 5 V divider of two 1 kΩ arms, and a
//! triggered capture of the 5 V, 1 kΩ, 1 µF RC edge through both, driven by the event kernel's
//! master frame by frame at two display rates.

use lince_kernel::{Master, SECOND, Stepping, Value, drive};
use lince_network_instruments::solver::{Element, Group, Model, groups};
use lince_network_instruments::{
    Bench, Edge, Fault, MAX_VALUES, Phase, Probe, Setup, SetupError, Trigger,
};

const AUTHORITY: u64 = 117;
/// The meter's input resistance.
const METER_OHMS: f64 = 10_000.;
/// The element the meter's loading enters the circuit as.
const METER_ELEMENT: u64 = 100;
/// The capture's sample period: 50 µs of simulation time.
const PERIOD: u64 = 50_000;
/// The display shows 1 ms of simulation time per second.
const SIMULATED_NS_PER_SECOND: u64 = 1_000_000;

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

fn group(parts: &[Element]) -> Group {
    groups(AUTHORITY, 1, parts, &[0]).unwrap().remove(0)
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

fn meter() -> Probe {
    Probe::meter("Meter", 2, 0, METER_OHMS, METER_ELEMENT)
}

/// The loaded divider's output: the lower arm in parallel with the meter, 50/21 V.
fn loaded_divider_volts() -> f64 {
    let lower = 1000. * METER_OHMS / (1000. + METER_OHMS);
    5. * lower / (1000. + lower)
}

/// The RC's Thévenin source and time constant seen by the capacitor, with or without the meter.
fn rc_thevenin(loaded: bool) -> (f64, f64) {
    if loaded {
        let volts = 5. * METER_OHMS / (1000. + METER_OHMS);
        let ohms = 1000. * METER_OHMS / (1000. + METER_OHMS);
        (volts, ohms * 1e-6)
    } else {
        (5., 1e-3)
    }
}

/// The capacitor's voltage at `t_ns`.
fn rc_volts(loaded: bool, t_ns: u64) -> f64 {
    let (source, tau) = rc_thevenin(loaded);
    source * (1. - (-(t_ns as f64) * 1e-9 / tau).exp())
}

/// When the capacitor rises through `level`.
fn rc_crossing_ns(loaded: bool, level: f64) -> f64 {
    let (source, tau) = rc_thevenin(loaded);
    tau * (source / (source - level)).ln() * 1e9
}

fn edge_setup(channels: Vec<usize>, source: usize) -> Setup {
    Setup {
        channels,
        source,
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

/// Drives the master frame by frame as a display at `hz` does, until `until`.
fn frames(m: &mut Master, hz: u64, until: u64) {
    let frame = SIMULATED_NS_PER_SECOND.div_ceil(hz);
    let mut t = 0;
    while t < until {
        t = (t + frame).min(until);
        m.advance_to(t);
    }
}

fn real(v: Option<Value>) -> f64 {
    v.and_then(Value::as_real).expect("a reading")
}

#[test]
fn an_ideal_probe_leaves_the_divider_as_it_is_and_a_meter_changes_it_only_by_its_loading() {
    let mut bench = Bench::new("Divider", group(&divider()));
    let before = bench.group().get_state();
    let ideal = bench.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    assert_eq!(bench.group().get_state(), before);
    assert_eq!(bench.read(ideal).unwrap(), bench.group().volts(2).unwrap());
    close(bench.read(ideal).unwrap(), 2.5, 1e-10);
    let supply = bench.attach(Probe::current("Supply", 0)).unwrap();
    close(bench.read(supply).unwrap(), -0.0025, 1e-12);
    assert_eq!(bench.group().get_state(), before);

    let meter = bench.attach(meter()).unwrap();
    assert_eq!(bench.group().revision(), 2);
    let mut loaded = divider();
    loaded.push(element(METER_ELEMENT, 2, 0, r(METER_OHMS)));
    let reference = groups(AUTHORITY, 2, &loaded, &[0]).unwrap().remove(0);
    assert_eq!(bench.group().get_state(), reference.get_state());
    close(bench.read(meter).unwrap(), loaded_divider_volts(), 1e-10);
    close(bench.read(meter).unwrap(), 50. / 21., 1e-10);
    close(bench.read(ideal).unwrap(), 50. / 21., 1e-10);
    close(2.5 - bench.read(meter).unwrap(), 2.5 - 50. / 21., 1e-10);

    bench.detach(meter).unwrap();
    assert_eq!(bench.group().elements(), divider());
    close(bench.read(ideal).unwrap(), 2.5, 1e-10);
    assert_eq!(bench.read(meter), Err(Fault::UnknownProbe));
}

#[test]
fn probes_outside_the_circuit_are_refused() {
    let mut bench = Bench::new("Divider", group(&divider()));
    assert!(matches!(
        bench.attach(Probe::ideal("Nowhere", 9, 0)),
        Err(Fault::Solver(_))
    ));
    assert!(matches!(
        bench.attach(Probe::meter("Shorted", 2, 2, METER_OHMS, METER_ELEMENT)),
        Err(Fault::Solver(_))
    ));
    assert!(matches!(
        bench.attach(Probe::meter("Taken id", 2, 0, METER_OHMS, 1)),
        Err(Fault::Solver(_))
    ));
    assert_eq!(bench.group().elements(), divider());
}

/// What one display rate gives: the divider through both probes and the RC edge through both.
struct Measured {
    ideal: f64,
    loaded: f64,
    unloaded_rc: Bench,
    loaded_rc: Bench,
}

fn measure(hz: u64) -> Measured {
    let mut m = Master::new();
    let mut a = Bench::new("Divider, ideal probe", group(&divider()));
    a.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    let mut b = Bench::new("Divider, meter", group(&divider()));
    b.attach(meter()).unwrap();
    let mut c = Bench::new("RC, ideal probe", group(&rc()));
    let probe = c.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    let current = c.attach(Probe::current("Resistor current", 1)).unwrap();
    c.arm(edge_setup(vec![probe, current], probe)).unwrap();
    let mut d = Bench::new("RC, meter", group(&rc()));
    let probe = d.attach(meter()).unwrap();
    let current = d.attach(Probe::current("Resistor current", 1)).unwrap();
    d.arm(edge_setup(vec![probe, current], probe)).unwrap();
    let ids = [a, b, c, d].map(|bench| m.add(Box::new(bench)));
    frames(&mut m, hz, 4_000_000);
    assert_eq!(
        m.next_due(),
        None,
        "nothing is due once the captures are done"
    );
    let snapshots = m.snapshots();
    let bench = |i: usize| Bench::from_snapshot("RC", &snapshots[ids[i] as usize]).unwrap();
    Measured {
        ideal: real(m.domain(ids[0]).unwrap().output(0)),
        loaded: real(m.domain(ids[1]).unwrap().output(0)),
        unloaded_rc: bench(2),
        loaded_rc: bench(3),
    }
}

fn check_capture(bench: &Bench, loaded: bool) -> u64 {
    let c = bench.capture().expect("a capture");
    assert_eq!(c.phase(), Phase::Done);
    let trigger = c.trigger_ns().expect("triggered");
    close(trigger as f64, rc_crossing_ns(loaded, 2.5), 300.);
    assert_eq!(c.elapsed_ns(), Some(trigger));
    assert_eq!(c.len(), 8 + 1 + 40);
    let samples = c.samples();
    let before: Vec<u64> = samples[..8].iter().map(|s| s.time_ns).collect();
    let last = trigger / PERIOD;
    let expected: Vec<u64> = (last - 7..=last).map(|k| k * PERIOD).collect();
    assert_eq!(before, expected);
    for (k, s) in samples[8..].iter().enumerate() {
        assert_eq!(s.time_ns, trigger + k as u64 * PERIOD);
    }
    for s in &samples {
        let volts = rc_volts(loaded, s.time_ns);
        close(s.values[0], volts, 0.0005);
        // The resistor's current: the supply minus the capacitor's voltage across 1 kΩ.
        close(s.values[1], (5. - s.values[0]) / 1000., 1e-9);
    }
    close(c.trigger_sample().unwrap().values[0], 2.5, 1e-4);
    let readout = c.readout(0, 1_000_000).unwrap();
    assert_eq!(readout.a.time_ns, trigger);
    assert_eq!(readout.dt_ns, 1_000_000);
    let rise = rc_volts(loaded, trigger + 1_000_000) - rc_volts(loaded, trigger);
    close(readout.dv[0], rise, 0.001);
    close(readout.dv[1], -rise / 1000., 1e-6);
    assert_eq!(
        c.cursor(-100_000).unwrap().time_ns,
        ((trigger - 100_000 + PERIOD / 2) / PERIOD) * PERIOD
    );
    trigger
}

#[test]
fn completion_check_divider_and_rc_edge_with_both_probes_at_two_display_rates() {
    let mut triggers = Vec::new();
    for hz in [60, 144] {
        let run = measure(hz);
        close(run.ideal, 2.5, 1e-10);
        close(run.loaded, 50. / 21., 1e-10);
        close(run.ideal - run.loaded, 2.5 - loaded_divider_volts(), 1e-10);
        let unloaded = check_capture(&run.unloaded_rc, false);
        let loaded = check_capture(&run.loaded_rc, true);
        close(
            (loaded - unloaded) as f64,
            rc_crossing_ns(true, 2.5) - rc_crossing_ns(false, 2.5),
            500.,
        );
        triggers.push((unloaded, loaded));
    }
    let (sixty, one_forty_four) = (triggers[0], triggers[1]);
    close(sixty.0 as f64, one_forty_four.0 as f64, 200.);
    close(sixty.1 as f64, one_forty_four.1 as f64, 200.);
}

#[test]
fn an_edge_on_a_current_is_seen_on_the_samples() {
    let mut bench = Bench::new("RC", group(&rc()));
    let i = bench.attach(Probe::current("Resistor current", 1)).unwrap();
    bench
        .arm(Setup {
            channels: vec![i],
            source: i,
            trigger: Trigger::Edge {
                edge: Edge::Falling,
                level: 0.0025,
            },
            period_ns: PERIOD,
            pre: 2,
            post: 2,
            window_ns: 5_000_000,
        })
        .unwrap();
    bench.advance_to(2_000_000);
    let c = bench.capture().unwrap();
    assert_eq!(c.phase(), Phase::Done);
    assert_eq!(c.trigger_ns(), Some(700_000));
    let times: Vec<u64> = c.samples().iter().map(|s| s.time_ns).collect();
    assert_eq!(times, [600_000, 650_000, 700_000, 750_000, 800_000]);
}

#[test]
fn nothing_wakes_while_nothing_is_captured_and_a_capture_is_bounded() {
    let mut idle = Bench::new("RC", group(&rc()));
    idle.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    let mut m = Master::new();
    m.add(Box::new(idle));
    assert_eq!(m.next_due(), None);
    assert_eq!(drive(&mut m, 60 * SECOND), 0);

    // A level the RC never reaches: eleven samples in its 1 ms window, the ring keeps four.
    let mut waiting = Bench::new("RC", group(&rc()));
    let p = waiting.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    waiting
        .arm(Setup {
            channels: vec![p],
            source: p,
            trigger: Trigger::Level {
                above: true,
                level: 6.,
            },
            period_ns: 100_000,
            pre: 4,
            post: 4,
            window_ns: 1_000_000,
        })
        .unwrap();
    assert_eq!(waiting.detach(p), Err(Fault::InUse));
    let mut m = Master::new();
    let id = m.add(Box::new(waiting));
    assert_eq!(drive(&mut m, 60 * SECOND), 11);
    assert_eq!(m.next_due(), None);
    let waited = Bench::from_snapshot("RC", &m.snapshots()[id as usize]).unwrap();
    let c = waited.capture().unwrap();
    assert_eq!(c.phase(), Phase::TimedOut);
    assert_eq!(c.trigger_ns(), None);
    let times: Vec<u64> = c.samples().iter().map(|s| s.time_ns).collect();
    assert_eq!(times, [700_000, 800_000, 900_000, 1_000_000]);

    let mut bench = Bench::new("RC", group(&rc()));
    let p = bench.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    let mut huge = edge_setup(vec![p], p);
    huge.pre = MAX_VALUES;
    assert_eq!(bench.arm(huge), Err(Fault::Setup(SetupError::TooLarge)));
    let mut still = edge_setup(vec![p], p);
    still.period_ns = 0;
    assert_eq!(bench.arm(still), Err(Fault::Setup(SetupError::Invalid)));
    assert_eq!(bench.arm(edge_setup(vec![p], 7)), Err(Fault::UnknownProbe));
    assert!(bench.capture().is_none());
}

#[test]
fn a_restored_bench_replays_its_capture_and_takes_a_later_meter_out() {
    let mut bench = Bench::new("RC", group(&rc()));
    let p = bench.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    let early = bench.get_state();
    bench.arm(edge_setup(vec![p], p)).unwrap();
    bench.advance_to(400_000);
    let mid = bench.get_state();
    bench.advance_to(4_000_000);
    let first = bench.state_hash();
    let capture = bench.capture().cloned().unwrap();
    assert_eq!(capture.phase(), Phase::Done);
    bench.set_state(&mid).unwrap();
    bench.advance_to(4_000_000);
    assert_eq!(bench.state_hash(), first);
    assert_eq!(bench.capture(), Some(&capture));

    // A meter attached after `early` leaves the circuit when `early` is restored.
    bench.attach(meter()).unwrap();
    assert_eq!(bench.group().elements().len(), 4);
    bench.set_state(&early).unwrap();
    assert_eq!(bench.group().elements(), rc());
    assert_eq!(bench.group().time_ns(), 0);
    assert!(bench.capture().is_none());
    assert!(bench.probe(1).is_none());
    assert_eq!(bench.ports().len(), 2);
}

#[test]
fn a_meter_attached_while_charging_keeps_the_capacitor_voltage() {
    let mut bench = Bench::new("RC", group(&rc()));
    let ideal = bench.attach(Probe::ideal("Ideal", 2, 0)).unwrap();
    bench.advance_to(1_000_000);
    let charged = bench.read(ideal).unwrap();
    close(charged, rc_volts(false, 1_000_000), 0.0005);
    bench.attach(meter()).unwrap();
    assert_eq!(bench.group().time_ns(), 1_000_000);
    // The capacitor's voltage is state: the meter changes its future, not its value now.
    close(bench.read(ideal).unwrap(), charged, 1e-9);
    bench.advance_to(2_000_000);
    let (source, tau) = rc_thevenin(true);
    let expected = source + (charged - source) * (-1e-3 / tau).exp();
    close(bench.read(ideal).unwrap(), expected, 0.0005);
}
