//! The Laboratory's circuit heat bench (Workspace stage 162): the bounded B44 device's losses
//! mapped onto its lumped thermal ladder, solved in the circuit's own M6 group
//! (`lince_network_solver::electrothermal`), beside the exact piecewise-exponential reference.
//!
//! The lamp load changes from 24 Ω to 12 Ω at 20 s of a 40 s run in 20 ms frames. The bench shows
//! the device's temperature and heat against the reference at both loads, the electrical and the
//! thermal energy balances, the published method card, an authored glow that adds no heat, a
//! cancelled run, a run stopped by its step quota, a device stopped at its rated limit, and a
//! replay to the same checkpoint.

use lince_network_solver::electrothermal::{
    self, Device, Event, Glow, METHOD, Protocol, Quota, Run, Stop,
};
use std::cell::Cell;

/// The panel's button that runs the bench.
pub const BENCH: &str = "Circuit heat";

/// When the load changes and when the run ends (ns).
const STEP_NS: u64 = 20_000_000_000;
const END_NS: u64 = 40_000_000_000;

fn seconds(ns: u64) -> f64 {
    ns as f64 * 1e-9
}

fn stopped_at(run: &Run) -> Option<u64> {
    match run.stopped {
        Some(Stop::Cancelled { at_ns } | Stop::Quota { at_ns } | Stop::OutOfRange { at_ns }) => {
            Some(at_ns)
        }
        None => None,
    }
}

fn verdict(holds: bool) -> &'static str {
    if holds {
        "within the bound"
    } else {
        "outside the bound"
    }
}

fn lines() -> Result<(String, Vec<String>), String> {
    let device = Device::default();
    let protocol = electrothermal::load_step();
    let fail = |e: lince_network_solver::Error| format!("the run was refused: {e:?}");
    let run = electrothermal::run(&device, &protocol, Quota::default(), || false).map_err(fail)?;
    let before = run
        .samples
        .iter()
        .find(|s| s.time_ns == STEP_NS)
        .ok_or("no sample at the load step")?;
    let end = run.at(END_NS).ok_or("no sample at the end")?;
    let b = run.balance;
    let bound = 0.01 + 0.001 * run.max_excess_k;
    let glow = Glow {
        on: true,
        lumens: 800.,
    };

    let mut out = vec![
        format!(
            "Method {}/{} · reference: exact piecewise-exponential solution (D15a.5)",
            METHOD.id, METHOD.version
        ),
        format!(
            "One group · {} unknowns · {} frames · {} steps · checkpoint {} B",
            run.unknowns, run.frames, run.steps, run.checkpoint_bytes
        ),
        format!(
            "24 Ω · at 20 s · {:.3} K (reference {:.3} K) · heat {:.3} W (reference {:.3} W)",
            before.kelvin, before.reference_kelvin, before.heat_w, before.reference_heat_w
        ),
        format!(
            "12 Ω · at 40 s · {:.3} K (reference {:.3} K) · heat {:.3} W (reference {:.3} W)",
            end.kelvin, end.reference_kelvin, end.heat_w, end.reference_heat_w
        ),
        format!(
            "Electrical · {:.3} J in = {:.3} J stored + {:.3} J heat · residual {:.4} J",
            b.electrical_in_j,
            b.electrical_stored_j,
            b.heat_mapped_j,
            b.electrical_residual_j()
        ),
        format!(
            "Thermal · {:.3} J heat = {:.3} J stored + {:.3} J lost · residual {:.4} J",
            b.heat_mapped_j,
            b.heat_stored_j,
            b.heat_lost_j,
            b.thermal_residual_j()
        ),
        format!(
            "Heat against the reference · {:.3} J (reference {:.3} J) · tolerance {:.3} J",
            b.heat_mapped_j,
            b.reference_heat_j,
            b.tolerance_j()
        ),
        format!(
            "Largest temperature error {:.4} K · bound {bound:.4} K · {}",
            run.max_error_k,
            verdict(run.within_reference())
        ),
        format!(
            "Glow · {:.0} lm authored · adds {:.0} W · its light unchanged by the load · radiation binding {}",
            glow.light_lumens(),
            glow.heat_w(),
            if glow.bind_radiation().is_err() {
                "refused"
            } else {
                "accepted"
            }
        ),
    ];

    // A shorter run for the bounds below: its load step moved inside it (an event past the
    // end is refused as an invalid protocol).
    let short = Protocol {
        end_ns: 4_000_000_000,
        events: vec![(2_000_000_000, Event::Load(12.))],
        ..protocol.clone()
    };
    let asked = Cell::new(0_u32);
    let cancelled = electrothermal::run(&device, &short, Quota::default(), || {
        asked.set(asked.get().saturating_add(1));
        asked.get() > 40
    })
    .map_err(fail)?;
    out.push(format!(
        "Cancelled · at {:.2} s · balances {}",
        seconds(stopped_at(&cancelled).unwrap_or(cancelled.reached_ns)),
        verdict(cancelled.balance.holds())
    ));
    let quota = Quota {
        steps: 30,
        ..Quota::default()
    };
    let limited = electrothermal::run(&device, &short, quota, || false).map_err(fail)?;
    out.push(format!(
        "Quota of {} steps · stopped at {:.2} s · balances {}",
        quota.steps,
        seconds(stopped_at(&limited).unwrap_or(limited.reached_ns)),
        verdict(limited.balance.holds())
    ));
    let hot = Device {
        film_k_per_w: 100.,
        capacity_j_per_k: 0.1,
        ..device
    };
    let limit = electrothermal::run(&hot, &short, Quota::default(), || false).map_err(fail)?;
    out.push(match limit.stopped {
        Some(Stop::OutOfRange { at_ns }) => format!(
            "Rated limit · a 100 K/W, 0.1 J/K device passes {:.2} K at {:.2} s and stops",
            hot.limit_k,
            seconds(at_ns)
        ),
        _ => "Rated limit · the hot device was not stopped".to_string(),
    });
    let thick = Device {
        biot: 0.2,
        ..device
    };
    out.push(
        match electrothermal::run(&thick, &short, Quota::default(), || false) {
            Err(_) => "Lumped validity · Bi 0.2 is refused (limit 0.1)".to_string(),
            Ok(_) => "Lumped validity · Bi 0.2 was accepted".to_string(),
        },
    );
    let replay =
        electrothermal::run(&device, &protocol, Quota::default(), || false).map_err(fail)?;
    let same = replay == run;
    out.push(if same {
        format!("Replay · the same checkpoint {:016x}", run.fingerprint)
    } else {
        "Replay · the checkpoint differs".to_string()
    });
    out.push(format!("Unsupported · {}", METHOD.unsupported.join(" · ")));
    out.push(format!("Error bounds · {}", METHOD.error));
    out.push(format!("Resources · {}", METHOD.resources));

    let holds = b.holds() && run.within_reference() && run.stopped.is_none();
    let status = format!(
        "{BENCH}: 24 Ω to 12 Ω at 20 s, {:.2} K at 40 s (reference {:.2} K); one group; balances {}; the glow adds no heat{}",
        end.kelvin,
        end.reference_kelvin,
        verdict(holds),
        if same {
            "; replayed"
        } else {
            "; replay differs"
        }
    );
    Ok((status, out))
}

/// "Circuit heat": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    match lines() {
        Ok(shown) => shown,
        Err(why) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_balances_and_replays() {
        let (status, lines) = bench();
        assert!(
            status.starts_with("Circuit heat: 24 Ω to 12 Ω at 20 s, "),
            "{status}"
        );
        assert!(
            status.ends_with(
                "; one group; balances within the bound; the glow adds no heat; replayed"
            ),
            "{status}"
        );
        let begins = |prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
        assert!(begins("Method electrothermal-joule-rc/1 · "));
        assert!(begins("One group · 9 unknowns · 2000 frames · "));
        assert!(begins("24 Ω · at 20 s · "));
        assert!(begins("12 Ω · at 40 s · "));
        assert!(begins("Electrical · "));
        assert!(begins("Thermal · "));
        assert!(lines.iter().any(
            |l| l.starts_with("Largest temperature error ") && l.ends_with("within the bound")
        ));
        assert!(begins("Glow · 800 lm authored · adds 0 W · "));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Cancelled · at ")
                    && l.ends_with("balances within the bound"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Quota of 30 steps · stopped at ")
                    && l.ends_with("balances within the bound"))
        );
        assert!(begins("Rated limit · a 100 K/W, 0.1 J/K device passes "));
        assert!(lines.contains(&"Lumped validity · Bi 0.2 is refused (limit 0.1)".to_string()));
        assert!(begins("Replay · the same checkpoint "));
    }
}
