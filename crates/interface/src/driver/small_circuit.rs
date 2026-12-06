//! The Laboratory's small circuit bench (Workspace stage 071): the stage's divider and RC
//! references (`institute/fixtures/workspace/stage071`) solved by the native network core
//! (`lince_network_solver`), one solve group per connected circuit, authority 71.
//!
//! The references are pinned here as in the fixture decks: an unloaded divider (5 V, two 1 kΩ
//! arms) against Vout = Vin × R2 / (R1 + R2), and an unloaded RC step (5 V, 1 kΩ, 1 µF, from 0 V)
//! against 5 × (1 − e^(−t/τ)) with τ = R × C, within 0.5 mV, its rising 2.5 V threshold at τ ln 2
//! within 200 ns. The external evaluator (ngspice) is not run in the program: the references are
//! the closed forms. The return is removed, a run is cancelled and a stale result rejected; the
//! settled divider runs 60 simulated seconds without an integration step; a snapshot, a resistor
//! edit and a restore give back the same state; and the RC group's unknowns, retained bytes and
//! CPU per simulated millisecond are recorded.

use std::time::Instant;

use lince_network_solver::{Crossing, Element, Error, Group, Model, Node, Threshold, groups};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Small circuit";

const AUTHORITY: u64 = 71;
const VIN: f64 = 5.0;
const R1: f64 = 1_000.0;
const R2: f64 = 1_000.0;
const C: f64 = 1e-6;

fn element(id: u64, a: Node, b: Node, model: Model) -> Element {
    Element { id, a, b, model }
}

fn supply() -> Element {
    element(0, 1, 0, Model::Voltage { volts: VIN })
}

fn resistor(id: u64, a: Node, b: Node, ohms: f64) -> Element {
    element(id, a, b, Model::Resistor { ohms })
}

fn circuit(parts: &[Element]) -> Result<Group, Error> {
    groups(AUTHORITY, 1, parts, &[0])?
        .into_iter()
        .next()
        .ok_or(Error::MissingReference(0))
}

fn rc() -> Result<Group, Error> {
    circuit(&[
        supply(),
        resistor(1, 1, 2, R1),
        element(
            2,
            2,
            0,
            Model::Capacitor {
                farads: C,
                initial_volts: 0.0,
            },
        ),
    ])
}

/// This thread's CPU time, ns (Linux), else the wall clock's.
fn cpu_ns(start: Instant) -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|n| n.parse().ok()))
        .unwrap_or_else(|| start.elapsed().as_nanos() as u64)
}

/// "Small circuit": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    match run(&mut out) {
        Ok(true) => (
            "Small circuit: the divider and the RC step agree with their references; the open return, a cancelled run and a stale result are told apart; the settled circuit takes no step; the restored snapshot matches"
                .to_string(),
            out,
        ),
        Ok(false) => (
            "Small circuit: outside its checks (see the lines)".to_string(),
            out,
        ),
        Err(e) => (format!("Small circuit: the solver refused: {e:?}"), out),
    }
}

fn run(out: &mut Vec<String>) -> Result<bool, Error> {
    let mut ok = true;

    // The divider against Vout = Vin × R2 / (R1 + R2).
    let mut divider = circuit(&[supply(), resistor(1, 1, 2, R1), resistor(2, 2, 0, R2)])?;
    let reference = VIN * R2 / (R1 + R2);
    let (vout, amps) = (divider.volts(2)?, divider.amps(0)?);
    let agree = (vout - reference).abs() < 1e-10 && (amps + VIN / (R1 + R2)).abs() < 1e-12;
    ok &= agree;
    out.push(format!(
        "Divider 5 V, 1 kΩ / 1 kΩ · circuit {AUTHORITY}·1 · Vout {vout:.9} V (Vin × R2 / (R1 + R2) = {reference} V) · supply {:.6} mA · {}",
        amps * 1e3,
        if agree {
            "within 1e-10 V and 1e-12 A"
        } else {
            "outside the tolerance"
        }
    ));

    // The return removed: the lower arm open.
    let open = circuit(&[supply(), resistor(1, 1, 2, R1)])?;
    let (vopen, aopen) = (open.volts(2)?, open.amps(0)?);
    ok &= (vopen - VIN).abs() < 1e-10 && aopen.abs() < 1e-12;
    out.push(format!(
        "Return removed · Vout {vopen:.6} V · supply {:.6} mA",
        aopen * 1e3
    ));
    let floating = groups(AUTHORITY, 1, &[resistor(1, 1, 2, R1)], &[]);
    ok &= matches!(floating, Err(Error::MissingReference(_)));
    out.push(format!(
        "A circuit without its return node: {}",
        match floating {
            Err(Error::MissingReference(node)) => format!("refused, node {node} has no reference"),
            Err(e) => format!("refused, {e:?}"),
            Ok(_) => "accepted".to_string(),
        }
    ));

    // The RC step against 5 × (1 − e^(−t/τ)), and its 2.5 V threshold at τ ln 2.
    let tau_ns = R1 * C * 1e9;
    let mut g = rc()?;
    let initial = g.get_state();
    let event = g.advance(
        g.revision(),
        1_000_000,
        Some(Threshold {
            node: 2,
            volts: 2.5,
        }),
        || false,
    )?;
    let expected_ns = tau_ns * 2_f64.ln();
    let crossed = event.crossing == Some(Crossing::Rising)
        && (event.reached_ns as f64 - expected_ns).abs() < 200.0;
    ok &= crossed;
    out.push(format!(
        "RC 5 V, 1 kΩ, 1 µF from 0 V · rising 2.5 V at {} ns (τ ln 2 = {expected_ns:.0} ns, within 200 ns: {})",
        event.reached_ns,
        if crossed { "yes" } else { "no" }
    ));
    g.set_state(&initial)?;
    for t in [1_000_000u64, 5_000_000] {
        g.advance_to(t)?;
        let v = g.volts(2)?;
        let reference = VIN * (1.0 - (-(t as f64) / tau_ns).exp());
        let within = (v - reference).abs() < 0.0005;
        ok &= within;
        out.push(format!(
            "RC at {} ms · {v:.6} V (reference {reference:.6} V) · {}",
            t / 1_000_000,
            if within {
                "within 0.5 mV"
            } else {
                "outside 0.5 mV"
            }
        ));
    }

    // A cancelled run keeps the state; a result for an older revision is rejected.
    let before = g.get_state();
    let checks = std::cell::Cell::new(0);
    let cancelled = g.advance(g.revision(), 9_000_000, None, || {
        checks.set(checks.get() + 1);
        checks.get() == 3
    });
    let kept = g.get_state() == before;
    ok &= cancelled == Err(Error::Cancelled) && kept;
    out.push(format!(
        "A run to 9 ms cancelled: {} · state {}",
        if cancelled == Err(Error::Cancelled) {
            "cancelled"
        } else {
            "not cancelled"
        },
        if kept { "unchanged" } else { "changed" }
    ));
    let old = g.revision();
    g.edit(old, 1, Model::Resistor { ohms: 800.0 })?;
    let stale = g.advance(old, 6_000_000, None, || false);
    ok &= stale == Err(Error::Stale);
    out.push(format!(
        "A result asked for revision {old} after the resistor's edit (revision {}): {}",
        g.revision(),
        if stale == Err(Error::Stale) {
            "rejected as stale"
        } else {
            "accepted"
        }
    ));

    // The settled divider left running: no integration step in 60 simulated seconds.
    let quiet = divider.quiescent();
    let settled = divider.advance_to(60_000_000_000)?;
    ok &= quiet && settled.steps == 0;
    out.push(format!(
        "Settled divider left running 60 s · {} integration steps · {}",
        settled.steps,
        if quiet { "asleep" } else { "awake" }
    ));

    // A snapshot, a resistor changed, the snapshot restored: the same state.
    let mut g = rc()?;
    g.advance_to(5_000_000)?;
    let snapshot = g.get_state();
    let revision = g.revision();
    g.edit(revision, 1, Model::Resistor { ohms: 2_000.0 })?;
    g.advance_to(7_000_000)?;
    let changed = g.get_state().fingerprint() != snapshot.fingerprint();
    g.set_state(&snapshot)?;
    let restored = g.get_state();
    let same = restored == snapshot && restored.fingerprint() == snapshot.fingerprint();
    ok &= changed && same;
    out.push(format!(
        "Snapshot at 5 ms {:016x} · resistor 1 kΩ → 2 kΩ, run to 7 ms · restored {:016x} · {}",
        snapshot.fingerprint(),
        restored.fingerprint(),
        if same {
            "the state matches"
        } else {
            "the state differs"
        }
    ));

    // The RC group's resources.
    let mut g = rc()?;
    let saved = g.get_state();
    let start = Instant::now();
    let mut cpu = 0u64;
    for _ in 0..20 {
        g.set_state(&saved)?;
        let t0 = cpu_ns(start);
        g.advance_to(1_000_000)?;
        cpu += cpu_ns(start).saturating_sub(t0);
    }
    out.push(format!(
        "RC group · {} unknowns · {} retained bytes · {} ns CPU per simulated ms",
        g.unknowns(),
        g.retained_bytes(),
        cpu / 20
    ));
    Ok(ok)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = super::bench();
        assert!(
            status.starts_with("Small circuit: the divider and the RC step agree"),
            "{status}\n{}",
            lines.join("\n")
        );
    }
}
