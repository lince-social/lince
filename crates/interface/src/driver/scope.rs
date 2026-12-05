//! The Laboratory's scope bench (Workspace stage 117): instruments on the native network solver
//! (`lince-network-instruments`), advanced by the event kernel's one master.
//!
//! Stage 071's fixtures, each a bench of its own: a 5 V divider of two 1 kΩ arms read by an ideal
//! probe and by a 10 kΩ meter, whose loading enters the circuit; and the 5 V, 1 kΩ, 1 µF RC charging
//! from 0 V, captured on its rising edge through 2.5 V by both probes, 8 samples before and 40
//! after, every 50 µs of simulation time. The master is driven frame by frame as a display at
//! 60 Hz and at 144 Hz does, showing 1 ms of simulation time per second; both runs are compared
//! with the analytic references. The panel's lines are the readings, the trigger times, the two
//! cursors and the ideal probe's trace.

use lince_kernel::{Master, Value};
use lince_network_instruments::solver::{Element, Group, Model, groups};
use lince_network_instruments::{Bench, Capture, Edge, Probe, Setup, Trigger};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Scope bench";

const AUTHORITY: u64 = 117;
const METER_OHMS: f64 = 10_000.;
const METER_ELEMENT: u64 = 100;
/// The capture's sample period: 50 µs of simulation time.
const PERIOD: u64 = 50_000;
const PRE: usize = 8;
const POST: usize = 40;
/// The display shows 1 ms of simulation time per second.
const SIMULATED_NS_PER_SECOND: u64 = 1_000_000;
/// The two display rates.
const RATES: [u64; 2] = [60, 144];
/// Simulation time each run covers.
const UNTIL: u64 = 4_000_000;
/// Where cursor B rests after the trigger.
const CURSOR_B: i64 = 1_000_000;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}

fn resistor(id: u64, a: u64, b: u64, ohms: f64) -> Element {
    element(id, a, b, Model::Resistor { ohms })
}

fn supply() -> Element {
    element(0, 1, 0, Model::Voltage { volts: 5. })
}

fn divider() -> Vec<Element> {
    vec![supply(), resistor(1, 1, 2, 1000.), resistor(2, 2, 0, 1000.)]
}

fn rc() -> Vec<Element> {
    vec![
        supply(),
        resistor(1, 1, 2, 1000.),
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

fn group(parts: &[Element]) -> Result<Group, String> {
    groups(AUTHORITY, 1, parts, &[0])
        .map_err(|e| format!("the circuit was refused: {e:?}"))?
        .into_iter()
        .next()
        .ok_or_else(|| "the circuit is empty".to_string())
}

fn meter() -> Probe {
    Probe::meter("10 kΩ meter", 2, 0, METER_OHMS, METER_ELEMENT)
}

/// The capacitor's Thévenin source and time constant, with or without the meter.
fn thevenin(loaded: bool) -> (f64, f64) {
    if loaded {
        let parallel = 1000. * METER_OHMS / (1000. + METER_OHMS);
        (5. * METER_OHMS / (1000. + METER_OHMS), parallel * 1e-6)
    } else {
        (5., 1e-3)
    }
}

/// The analytic time of the rising edge through 2.5 V.
fn reference_edge_ns(loaded: bool) -> f64 {
    let (source, tau) = thevenin(loaded);
    tau * (source / (source - 2.5)).ln() * 1e9
}

/// The analytic loaded divider: the lower arm in parallel with the meter.
fn reference_loaded() -> f64 {
    let lower = 1000. * METER_OHMS / (1000. + METER_OHMS);
    5. * lower / (1000. + lower)
}

/// What one display rate gives.
struct Run {
    ideal: f64,
    loaded: f64,
    edge: Capture,
    loaded_edge: Capture,
}

fn rc_bench(name: &str, probe: Probe) -> Result<Bench, String> {
    let mut bench = Bench::new(name, group(&rc())?);
    let p = bench.attach(probe).map_err(|e| e.to_string())?;
    let setup = Setup {
        channels: vec![p],
        source: p,
        trigger: Trigger::Edge {
            edge: Edge::Rising,
            level: 2.5,
        },
        period_ns: PERIOD,
        pre: PRE,
        post: POST,
        window_ns: UNTIL,
    };
    bench.arm(setup).map_err(|e| e.to_string())?;
    Ok(bench)
}

fn run(hz: u64) -> Result<Run, String> {
    let mut ideal = Bench::new("Divider, ideal probe", group(&divider())?);
    ideal
        .attach(Probe::ideal("Ideal probe", 2, 0))
        .map_err(|e| e.to_string())?;
    let mut loaded = Bench::new("Divider, meter", group(&divider())?);
    loaded.attach(meter()).map_err(|e| e.to_string())?;
    let benches = [
        ideal,
        loaded,
        rc_bench("RC, ideal probe", Probe::ideal("Ideal probe", 2, 0))?,
        rc_bench("RC, meter", meter())?,
    ];
    let mut m = Master::new();
    let ids = benches.map(|b| m.add(Box::new(b)));
    let frame = SIMULATED_NS_PER_SECOND.div_ceil(hz);
    let mut t = 0;
    while t < UNTIL {
        t = (t + frame).min(UNTIL);
        m.advance_to(t);
    }
    let reading = |i: usize| {
        m.domain(ids[i])
            .and_then(|d| d.output(0))
            .and_then(Value::as_real)
            .ok_or_else(|| "a probe has no reading".to_string())
    };
    let snapshots = m.snapshots();
    let capture = |i: usize| {
        snapshots
            .get(ids[i] as usize)
            .and_then(|s| Bench::from_snapshot("RC", s))
            .and_then(|b| b.capture().cloned())
            .ok_or_else(|| "a capture is missing".to_string())
    };
    Ok(Run {
        ideal: reading(0)?,
        loaded: reading(1)?,
        edge: capture(2)?,
        loaded_edge: capture(3)?,
    })
}

/// Whether a run agrees with the references: the readings to a microvolt, the edges to 300 ns,
/// and every sample to half a millivolt.
fn agrees(run: &Run) -> bool {
    let samples = |c: &Capture, loaded: bool| {
        let (source, tau) = thevenin(loaded);
        c.samples().iter().all(|s| {
            let v = source * (1. - (-(s.time_ns as f64) * 1e-9 / tau).exp());
            (s.values[0] - v).abs() < 0.0005
        })
    };
    let edge = |c: &Capture, loaded: bool| {
        c.trigger_ns()
            .is_some_and(|t| (t as f64 - reference_edge_ns(loaded)).abs() < 300.)
            && c.len() == PRE + 1 + POST
            && samples(c, loaded)
    };
    (run.ideal - 2.5).abs() < 1e-6
        && (run.loaded - reference_loaded()).abs() < 1e-6
        && edge(&run.edge, false)
        && edge(&run.loaded_edge, true)
}

fn ms(ns: u64) -> String {
    format!("{:.3} ms", ns as f64 / 1e6)
}

/// "Scope bench": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let runs: Result<Vec<Run>, String> = RATES.iter().map(|&hz| run(hz)).collect();
    let runs = match runs {
        Ok(runs) => runs,
        Err(why) => return (format!("{BENCH}: {why}"), Vec::new()),
    };
    let first = &runs[0];
    let (Some(edge), Some(loaded_edge)) = (first.edge.trigger_ns(), first.loaded_edge.trigger_ns())
    else {
        return (format!("{BENCH}: no edge was captured"), Vec::new());
    };
    let outside: Vec<String> = RATES
        .iter()
        .zip(&runs)
        .filter(|(_, run)| !agrees(run))
        .map(|(hz, _)| format!("{hz} Hz"))
        .collect();
    let verdict = if outside.is_empty() {
        format!("the same at {} Hz and {} Hz", RATES[0], RATES[1])
    } else {
        format!("outside the references at {}", outside.join(" and "))
    };
    let mut out = vec![
        format!(
            "Divider · 5 V, two 1 kΩ arms · ideal probe {:.3} V",
            first.ideal
        ),
        format!(
            "Divider · 10 kΩ meter {:.3} V · loading {:.3} V",
            first.loaded,
            first.loaded - first.ideal
        ),
        "RC · 5 V, 1 kΩ, 1 µF from 0 V · rising edge through 2.5 V".to_string(),
        format!(
            "Ideal probe · triggered at {} (reference {:.3} ms)",
            ms(edge),
            reference_edge_ns(false) / 1e6
        ),
        format!(
            "10 kΩ meter · triggered at {} (reference {:.3} ms) · {} later",
            ms(loaded_edge),
            reference_edge_ns(true) / 1e6,
            ms(loaded_edge.saturating_sub(edge))
        ),
        format!(
            "Capture · {PRE} samples before, {POST} after, every {} µs of simulation time",
            PERIOD / 1000
        ),
    ];
    if let Some(r) = first.edge.readout(0, CURSOR_B) {
        out.push(format!(
            "Cursor A · {} · {:.3} V",
            ms(r.a.time_ns),
            r.a.values[0]
        ));
        out.push(format!(
            "Cursor B · {} · {:.3} V",
            ms(r.b.time_ns),
            r.b.values[0]
        ));
        out.push(format!(
            "Δt {} · ΔV {:.3} V",
            ms(u64::try_from(r.dt_ns).unwrap_or(0)),
            r.dv[0]
        ));
    }
    out.push(format!(
        "{} and {} Hz displays: {verdict}",
        RATES[0], RATES[1]
    ));
    for s in first.edge.samples() {
        out.push(format!("{} · {:.4} V", ms(s.time_ns), s.values[0]));
    }
    let status = format!(
        "{BENCH}: {:.3} V ideal, {:.3} V through the meter; edge at {}, {} loaded; {verdict}",
        first.ideal,
        first.loaded,
        ms(edge),
        ms(loaded_edge)
    );
    (status, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_reads_both_probes_and_both_edges_at_two_display_rates() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Scope bench: 2.500 V ideal, 2.381 V through the meter; edge at 0.693 ms, 0.726 ms loaded; the same at 60 Hz and 144 Hz"
        );
        assert!(lines.contains(&"Divider · 10 kΩ meter 2.381 V · loading -0.119 V".to_string()));
        assert!(lines.contains(&"Cursor A · 0.693 ms · 2.500 V".to_string()));
        assert!(lines.contains(&"Δt 1.000 ms · ΔV 1.580 V".to_string()));
    }
}
