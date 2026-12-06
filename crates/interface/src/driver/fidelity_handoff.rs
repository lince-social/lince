//! The Laboratory's fidelity handoff bench (Workspace stage 074): circuit fidelity changed during
//! a running event (`lince_network_solver::transition`), at an accepted simulation boundary.
//!
//! An RC timer (1 kΩ, 1 µF, 5 V, a deadline at 600 µs) is switched from the detailed network to
//! its reduced first-order model during the pulse and back again, against an uninterrupted
//! detailed reference: the boundary (time, capacitor voltage, pending deadline, revision and
//! writer) is recorded at each handoff, the voltage is the same on both sides of it, a stale
//! boundary and an unaffordable budget are refused, the deadline is delivered once and the end
//! agrees with the reference; the timer is the case with nothing to save. A PWM drive on an RL
//! load is switched to its cycle-averaged model and the integration work saved is reported; a
//! carrier too slow for the averaged model is refused (a pinned model or a restart stays the
//! caller's choice).

use lince_network_solver::Error;
use lince_network_solver::transition::{Boundary, Fidelity, Load, Occurrence};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Fidelity handoff";

const WRITER: u64 = 7;
const REVISION: u64 = 3;

fn boundary(b: &Boundary, unit: &str) -> String {
    format!(
        "t {} µs · storage {:.6} {unit} · deadline {} · revision {} · writer {} · delivered {}",
        b.time_ns / 1_000,
        b.storage,
        b.deadline_ns
            .map_or("none".to_string(), |d| format!("{} µs", d / 1_000)),
        b.revision,
        b.writer,
        b.delivered
    )
}

fn fidelity(f: Fidelity) -> &'static str {
    match f {
        Fidelity::Detailed => "detailed",
        Fidelity::Reduced => "reduced",
    }
}

fn timer() -> Result<Occurrence, Error> {
    Occurrence::new(
        WRITER,
        REVISION,
        1e3,
        5.0,
        Load::Capacitor { farads: 1e-6 },
        0,
        0,
        Some(600_000),
    )
}

fn pwm(ohms: f64, load: Load) -> Result<Occurrence, Error> {
    Occurrence::new(WRITER, REVISION, ohms, 5.0, load, 10_000, 4_000, None)
}

/// "Fidelity handoff": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    match run(&mut out) {
        Ok(Some(saving)) => (
            format!(
                "Fidelity handoff: the timer switched detailed → reduced → detailed during its pulse is continuous and delivers its deadline once; a stale and an unaffordable handoff are refused; the averaged PWM drive saves {saving} integration steps"
            ),
            out,
        ),
        Ok(None) => (
            "Fidelity handoff: outside its checks (see the lines)".to_string(),
            out,
        ),
        Err(e) => (format!("Fidelity handoff: the solver refused: {e:?}"), out),
    }
}

fn run(out: &mut Vec<String>) -> Result<Option<u64>, Error> {
    let mut ok = true;

    // The RC timer, switched during its pulse, against the uninterrupted reference.
    let mut reference = timer()?;
    let mut a = timer()?;
    let mut work = a.advance(300_000)?;
    let first = a.boundary();
    a.transfer(first, Fidelity::Reduced, 1)?;
    let after = a.boundary();
    let continuous = after.storage == first.storage;
    ok &= continuous && a.fidelity() == Fidelity::Reduced;
    out.push(format!(
        "Timer handoff detailed → {} at {}",
        fidelity(a.fidelity()),
        boundary(&first, "V")
    ));
    let stale = a.transfer(first, Fidelity::Detailed, 4);
    ok &= stale == Err(Error::Stale);
    out.push(format!(
        "The same boundary offered again after the handoff: {}",
        if stale == Err(Error::Stale) {
            "refused as stale"
        } else {
            "accepted"
        }
    ));
    work += a.advance(600_000)?;
    let second = a.boundary();
    let unaffordable = a.transfer(second, Fidelity::Detailed, 1);
    ok &= unaffordable == Err(Error::ResourceLimit) && a.fidelity() == Fidelity::Reduced;
    out.push(format!(
        "Back to detailed with a budget of 1 unknown: {} · still {}",
        if unaffordable == Err(Error::ResourceLimit) {
            "refused, over budget"
        } else {
            "accepted"
        },
        fidelity(a.fidelity())
    ));
    a.transfer(second, Fidelity::Detailed, 4)?;
    ok &= a.fidelity() == Fidelity::Detailed && a.boundary().storage == second.storage;
    out.push(format!(
        "Timer handoff reduced → {} at {}",
        fidelity(a.fidelity()),
        boundary(&second, "V")
    ));
    work += a.advance(1_000_000)?;
    let full = reference.advance(1_000_000)?;
    let (end, expected) = (a.boundary(), reference.boundary());
    let agree = (end.storage - expected.storage).abs() < 0.001;
    let once = end.delivered == 1 && expected.delivered == 1;
    ok &= agree && once;
    out.push(format!(
        "At 1 ms · with the handoffs {:.6} V, {} deadline delivered, {work} steps · uninterrupted {:.6} V, {} delivered, {full} steps · {}",
        end.storage,
        end.delivered,
        expected.storage,
        expected.delivered,
        if agree { "within 1 mV" } else { "apart" }
    ));
    out.push(
        "The RC timer is the case with nothing to save: its handoff keeps continuity, not work"
            .to_string(),
    );

    // The PWM drive on an RL load against its cycle-averaged model.
    let rl = Load::Inductor { henries: 0.01 };
    let mut fine = pwm(1.0, rl)?;
    let mut averaged = pwm(1.0, rl)?;
    let mut coarse = averaged.advance(50_000)?;
    let at = averaged.boundary();
    averaged.transfer(at, Fidelity::Reduced, 1)?;
    coarse += averaged.advance(1_000_000)?;
    let detailed = fine.advance(1_000_000)?;
    let apart = (averaged.boundary().storage - fine.boundary().storage).abs();
    let saving = detailed.saturating_sub(coarse);
    let saved = coarse < detailed && apart < 0.006;
    ok &= saved;
    out.push(format!(
        "PWM 5 V, 10 µs period, 40 % on, 1 Ω and 10 mH · averaged from {} · at 1 ms {:.6} A against {:.6} A carrier-resolved · {coarse} steps against {detailed}: {saving} saved",
        boundary(&at, "A"),
        averaged.boundary().storage,
        fine.boundary().storage
    ));

    // A carrier too slow for the averaged model: refused, the detailed model kept.
    let mut slow = pwm(1e3, Load::Capacitor { farads: 1e-7 })?;
    slow.advance(20_000)?;
    let refused = slow.transfer(slow.boundary(), Fidelity::Reduced, 1);
    ok &= refused == Err(Error::IncompatibleState) && slow.fidelity() == Fidelity::Detailed;
    out.push(format!(
        "PWM on an RC load of 1 kΩ and 0.1 µF (a 10 µs period against τ = 0.1 ms): {} · still {}",
        if refused == Err(Error::IncompatibleState) {
            "the averaged model refused, pin the detailed model or restart"
        } else {
            "accepted"
        },
        fidelity(slow.fidelity())
    ));

    Ok(ok.then_some(saving))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = super::bench();
        assert!(
            status.starts_with("Fidelity handoff: the timer switched"),
            "{status}\n{}",
            lines.join("\n")
        );
    }
}
