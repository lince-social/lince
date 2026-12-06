//! The Laboratory's attached garment bench (Workspace stage 177): a knit panel hung from the B41
//! mechanism's upper link (`lince_dynamics::garment`), first on the interactive XPBD tier within
//! its frame budget, then on the validated implicit tier, both against the closed-form drape.
//!
//! The bench sweeps the interactive tier's substeps and compares the two tiers where shear makes
//! the closed form inapplicable. It drops the panel onto a floor, swings the mapped link through
//! the stage-142 articulation, reopens the saved garment and replays it, cancels a run, and
//! refuses a frame over its projection budget.

use lince_dynamics::articulation::{Articulation, MECHANISM_MAP, mechanism_chain, mechanism_rig};
use lince_dynamics::garment::{
    Collider, Garment, METHOD, PENALTY, Quota, Refusal, Sim, Stop, Tier, panel,
};
use lince_dynamics::{DT, TICK_NS};
use lince_wire::stepping::Stepping;
use std::cell::Cell;

/// The panel's button that runs the bench.
pub const BENCH: &str = "Attached garment";

const FRAME: f64 = 1.0 / 60.0;
const SETTLE: u64 = 240;

fn mm(m: f64) -> String {
    format!("{:.3} mm", m * 1e3)
}

fn hung(g: &Garment, rest: &[[f64; 2]], tier: Tier, substeps: u32) -> Result<Sim, Refusal> {
    let mut sim = Sim::new(g, rest, tier, substeps)?;
    sim.hang(SETTLE, FRAME, Quota::default(), || false)?;
    Ok(sim)
}

fn apart(a: &Sim, b: &Sim) -> f64 {
    a.positions()
        .iter()
        .zip(b.positions())
        .map(|(p, q)| {
            ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
        })
        .fold(0., f64::max)
}

fn lines() -> Result<(String, Vec<String>), String> {
    let fail = |e: Refusal| e.to_string();
    let rest = mechanism_chain().points(&[0.0, 0.0]);
    let g = panel(0.);
    let sag = g
        .reference_drop(g.height)
        .ok_or("the closed form does not apply")?;
    let fast = hung(&g, &rest, Tier::Interactive, 40).map_err(fail)?;
    let slow = hung(&g, &rest, Tier::Validated, 1).map_err(fail)?;
    let fast_error = fast.reference_error().ok_or("no reference")?;
    let slow_error = slow.reference_error().ok_or("no reference")?;
    let work = fast.work();
    let frame_ms = fast.wall_ns() as f64 / work.frames.max(1) as f64 / 1e6;
    let budget = frame_ms < 1000.0 / 60.0;
    let interactive_ok = fast_error <= 0.03 * sag;
    let validated_ok = slow_error <= 1e-6 + 1e-4 * sag;

    let mut out = vec![
        format!(
            "Method {}/{} · reference: closed-form hanging drape ρg(Hy − y²/2)/Y",
            METHOD.id, METHOD.version
        ),
        format!(
            "Panel · {} × {} nodes on the mechanism's upper link · 0.2 kg/m² · 10 N/m warp and weft · damping 10 1/s",
            g.columns, g.rows
        ),
        format!(
            "Interactive · 40 substeps · bottom drop {} (reference {}) · worst node {} off",
            mm(fast.bottom_drop()),
            mm(sag),
            mm(fast_error)
        ),
        format!(
            "Interactive budget · {} projections a frame (limit {}) · {frame_ms:.3} ms a frame",
            work.projections / work.frames.max(1),
            Quota::default().projections
        ),
        format!(
            "Validated · bottom drop {} · worst node {:.6} mm off · {} Newton, {} CG iterations",
            mm(slow.bottom_drop()),
            slow_error * 1e3,
            slow.work().newton,
            slow.work().cg
        ),
    ];
    let mut sweep = Vec::new();
    for substeps in [20, 80] {
        let sim = hung(&g, &rest, Tier::Interactive, substeps).map_err(fail)?;
        sweep.push(sim.reference_error().ok_or("no reference")?);
    }
    out.push(format!(
        "Time step · 20, 40, 80 substeps: worst node {}, {}, {} off",
        mm(sweep[0]),
        mm(fast_error),
        mm(sweep[1])
    ));
    let sheared = panel(10.);
    let a = hung(&sheared, &rest, Tier::Interactive, 40).map_err(fail)?;
    let b = hung(&sheared, &rest, Tier::Validated, 1).map_err(fail)?;
    out.push(format!(
        "Shear 10 N/m · the tiers {} apart (bound {}) · drop {}",
        mm(apart(&a, &b)),
        mm(0.05 * sag),
        mm(b.bottom_drop())
    ));
    let mut floored = panel(0.);
    floored.colliders.push(Collider::Floor { height: -0.405 });
    let a = hung(&floored, &rest, Tier::Interactive, 40).map_err(fail)?;
    let b = hung(&floored, &rest, Tier::Validated, 1).map_err(fail)?;
    out.push(format!(
        "Floor 5 mm under · penetration {:.3} µm interactive, {:.3} µm validated (penalty {PENALTY} N/m)",
        a.penetration() * 1e6,
        b.penetration() * 1e6
    ));

    let mut chain = Articulation::new(
        "mechanism",
        mechanism_chain(),
        &mechanism_rig(),
        &MECHANISM_MAP,
    )
    .map_err(|e| e.to_string())?;
    let swung = panel(5.);
    let mut sim = Sim::new(&swung, &chain.points(), Tier::Interactive, 40).map_err(fail)?;
    let (mut worst_hold, mut worst_strain) = (0_f64, 0_f64);
    for frame in 1..=90_u64 {
        let t = frame.saturating_mul(2).saturating_mul(TICK_NS);
        let s = t as f64 * 1e-9;
        let bend = -10.0 * (1.0 - (std::f64::consts::TAU * s).cos());
        chain
            .set_rig_targets(&[bend, 0.0], &[0.0, 0.0])
            .map_err(|e| format!("{e:?}"))?;
        chain.advance_to(t);
        sim.frame(&chain.points(), 2.0 * DT, Quota::default())
            .map_err(fail)?;
        worst_hold = worst_hold.max(sim.attachment_error());
        worst_strain = worst_strain.max(sim.max_strain());
    }
    out.push(format!(
        "Swinging the link 20° · attachment error {:.3} µm · largest strain {worst_strain:.3}",
        worst_hold * 1e6
    ));

    let text = swung.save();
    let reopened = Garment::open(&text).map_err(fail)?;
    let first = hung(&swung, &rest, Tier::Interactive, 20).map_err(fail)?;
    let again = hung(&reopened, &rest, Tier::Interactive, 20).map_err(fail)?;
    let replayed = reopened == swung && first.fingerprint() == again.fingerprint();
    out.push(if replayed {
        "Reopened · the same garment, the same drape".to_string()
    } else {
        "Reopened · the garment or its drape differs".to_string()
    });

    let mut cancelled = Sim::new(&swung, &rest, Tier::Interactive, 40).map_err(fail)?;
    let asked = Cell::new(0_u32);
    let stop = cancelled
        .hang(SETTLE, FRAME, Quota::default(), || {
            asked.set(asked.get().saturating_add(1));
            asked.get() > 10
        })
        .map_err(fail)?;
    out.push(match stop {
        Some(Stop::Cancelled { frame }) => {
            format!("Cancelled · at frame {frame} · the reached state is kept")
        }
        None => "Cancelled · the run was not stopped".to_string(),
    });
    let tight = Quota {
        projections: 1000,
        ..Quota::default()
    };
    out.push(match cancelled.frame(&rest, FRAME, tight) {
        Err(e) => format!("Quota · 1000 projections a frame refused: {e}"),
        Ok(()) => "Quota · the frame over its budget ran".to_string(),
    });
    out.push(format!("Unsupported · {}", METHOD.unsupported.join(" · ")));
    out.push(format!("Error bounds · {}", METHOD.error));
    out.push(format!("Resources · {}", METHOD.resources));

    let status = format!(
        "{BENCH}: interactive tier {} the reference ({:.2} % of the {} drop), validated {} ({:.4} %); {}; {}",
        if interactive_ok { "within" } else { "outside" },
        fast_error / sag * 100.,
        mm(sag),
        if validated_ok { "within" } else { "outside" },
        slow_error / sag * 100.,
        if budget {
            "inside the frame budget"
        } else {
            "over the frame budget"
        },
        if replayed {
            "reopened and replayed"
        } else {
            "reopening differs"
        }
    );
    Ok((status, out))
}

/// "Attached garment": the status line and the lines under it.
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
    fn the_bench_hangs_both_tiers_within_the_reference() {
        let (status, lines) = bench();
        assert!(
            status.starts_with("Attached garment: interactive tier within the reference ("),
            "{status}"
        );
        assert!(status.contains(", validated within ("), "{status}");
        assert!(
            status.ends_with("; inside the frame budget; reopened and replayed"),
            "{status}"
        );
        let begins = |prefix: &str| lines.iter().any(|l| l.starts_with(prefix));
        assert!(begins("Method garment-warp-weft/1 · "));
        assert!(begins(
            "Panel · 5 × 11 nodes on the mechanism's upper link · "
        ));
        assert!(begins("Interactive · 40 substeps · bottom drop "));
        assert!(begins(
            "Interactive budget · 3760 projections a frame (limit 16384) · "
        ));
        assert!(begins("Validated · bottom drop "));
        assert!(begins("Time step · 20, 40, 80 substeps: "));
        assert!(begins("Shear 10 N/m · the tiers "));
        assert!(begins("Floor 5 mm under · penetration "));
        assert!(begins("Swinging the link 20° · attachment error "));
        assert!(lines.contains(&"Reopened · the same garment, the same drape".to_string()));
        assert!(lines.contains(&"Cancelled · at frame 10 · the reached state is kept".to_string()));
        assert!(begins("Quota · 1000 projections a frame refused: "));
    }
}
