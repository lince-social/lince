use super::*;
use crate::articulation::{Articulation, MECHANISM_MAP, mechanism_chain, mechanism_rig};
use lince_wire::stepping::Stepping;
use lince_wire::{DT, TICK_NS};
use std::cell::Cell;

const FRAME: f64 = 1.0 / 60.0;
/// Four seconds at 60 Hz: the panel's fundamental (about 28 rad/s) has settled under 10 1/s of
/// damping by then.
const SETTLE: u64 = 240;

fn rest() -> Vec<[f64; 2]> {
    mechanism_chain().points(&[0.0, 0.0])
}

fn never() -> bool {
    false
}

fn hung(garment: &Garment, tier: Tier, substeps: u32) -> Sim {
    let mut sim = Sim::new(garment, &rest(), tier, substeps).unwrap();
    assert_eq!(
        sim.hang(SETTLE, FRAME, Quota::default(), never).unwrap(),
        None
    );
    sim
}

fn reference_sag(garment: &Garment) -> f64 {
    garment.reference_drop(garment.height).unwrap()
}

#[test]
fn the_closed_form_is_the_hanging_strip_formula() {
    let g = panel(0.);
    // ρ g H² / (2 Y) = 0.2 · 9.81 · 0.16 / 20.
    assert!((reference_sag(&g) - 0.015_696).abs() < 1e-12);
    assert_eq!(g.reference_drop(0.), Some(0.));
    assert_eq!(panel(5.).reference_drop(0.2), None);
    // The lumped masses add up to the panel's mass.
    let total: f64 = (0..g.nodes()).map(|n| g.mass(n)).sum();
    assert!((total - 0.2 * 0.32 * 0.4).abs() < 1e-12);
    assert_eq!(g.springs().len(), 50 + 44);
    assert_eq!(panel(5.).springs().len(), 50 + 44 + 80);
}

#[test]
fn the_interactive_tier_holds_the_frame_budget_and_the_reference() {
    let g = panel(0.);
    let sim = hung(&g, Tier::Interactive, 40);
    let sag = reference_sag(&g);
    let error = sim.reference_error().unwrap();
    assert!(error <= 0.03 * sag, "{error} m against {sag} m");
    assert!((sim.bottom_drop() - sag).abs() <= 0.03 * sag);
    assert!(sim.attachment_error() < 1e-12);
    let work = sim.work();
    assert_eq!(work.frames, SETTLE);
    assert_eq!(work.projections, SETTLE * 40 * 94);
    assert!(work.projections / work.frames <= Quota::default().projections);
    // The frame budget at 60 Hz, measured over the whole run.
    let mean_ms = sim.wall_ns() as f64 / work.frames as f64 / 1e6;
    assert!(mean_ms < 1000.0 / 60.0, "{mean_ms} ms a frame");
}

#[test]
fn the_validated_tier_meets_the_same_reference_tightly() {
    let g = panel(0.);
    let sag = reference_sag(&g);
    for substeps in [1, 2, 4] {
        let sim = hung(&g, Tier::Validated, substeps);
        let error = sim.reference_error().unwrap();
        assert!(error <= 1e-6 + 1e-4 * sag, "{substeps}: {error} m");
        assert!(sim.work().newton > 0);
        assert!(sim.work().cg > 0);
    }
}

#[test]
fn the_time_step_is_swept_on_both_tiers() {
    let g = panel(0.);
    let sag = reference_sag(&g);
    let errors: Vec<f64> = [20, 40, 80]
        .iter()
        .map(|&s| hung(&g, Tier::Interactive, s).reference_error().unwrap())
        .collect();
    for e in &errors {
        assert!(*e <= 0.03 * sag, "{errors:?}");
    }
    assert!(errors[2] <= errors[0], "{errors:?}");
    // The transient differs between steps but the validated drape does not.
    let one = hung(&g, Tier::Validated, 1);
    let four = hung(&g, Tier::Validated, 4);
    let apart = one
        .positions()
        .iter()
        .zip(four.positions())
        .map(|(a, b)| norm(sub(*a, *b)))
        .fold(0., f64::max);
    assert!(apart <= 2e-6 + 2e-4 * sag, "{apart} m");
}

#[test]
fn with_shear_the_tiers_agree_with_each_other() {
    let sheared = panel(10.);
    let shear_free = reference_sag(&panel(0.));
    let fast = hung(&sheared, Tier::Interactive, 40);
    let slow = hung(&sheared, Tier::Validated, 1);
    assert_eq!(fast.reference_error(), None);
    let apart = fast
        .positions()
        .iter()
        .zip(slow.positions())
        .map(|(a, b)| norm(sub(*a, *b)))
        .fold(0., f64::max);
    assert!(apart <= 0.05 * shear_free, "{apart} m");
    // Shear stiffens the panel: it hangs less far than without.
    assert!(slow.bottom_drop() < shear_free);
    assert!(slow.bottom_drop() > 0.5 * shear_free);
}

#[test]
fn contacts_hold_on_both_tiers() {
    let free_sag = reference_sag(&panel(0.));
    let weight = 0.2 * 0.32 * 0.4 * GRAVITY;
    // A floor 5 mm under the resting bottom edge, which would drop 15.7 mm free; then a ball
    // under the middle of the bottom edge, its top 10 mm under it.
    let floor = Collider::Floor { height: -0.405 };
    let ball = Collider::Sphere {
        center: [0.16, -0.46, 0.],
        radius: 0.05,
    };
    for collider in [floor, ball] {
        let mut g = panel(0.);
        g.colliders = vec![collider];
        assert_eq!(g.reference_drop(0.1), None);
        let middle = g.nodes() - 1 - g.columns / 2;
        let fast = hung(&g, Tier::Interactive, 40);
        assert!(fast.penetration() < 1e-6, "{} m", fast.penetration());
        let slow = hung(&g, Tier::Validated, 1);
        assert!(
            slow.penetration() <= weight / PENALTY,
            "{} m",
            slow.penetration()
        );
        for sim in [&fast, &slow] {
            assert!(sim.positions().iter().flatten().all(|v| v.is_finite()));
            // The collider carries the middle of the bottom edge: it no longer drops freely.
            let drop = g.rest(middle)[1] - sim.positions()[middle][1];
            assert!(drop < 0.8 * free_sag, "{collider:?}: {drop} m");
        }
    }
}

#[test]
fn the_garment_follows_the_mapped_rig() {
    let mut chain = Articulation::new(
        "mechanism",
        mechanism_chain(),
        &mechanism_rig(),
        &MECHANISM_MAP,
    )
    .unwrap();
    let g = panel(5.);
    let mut sim = Sim::new(&g, &chain.points(), Tier::Interactive, 40).unwrap();
    for frame in 1..=90_u64 {
        let t = frame * 2 * TICK_NS;
        let s = t as f64 * 1e-9;
        let bend = -10.0 * (1.0 - (std::f64::consts::TAU * s).cos());
        chain.set_rig_targets(&[bend, 0.0], &[0.0, 0.0]).unwrap();
        chain.advance_to(t);
        sim.frame(&chain.points(), 2.0 * DT, Quota::default())
            .unwrap();
        assert!(sim.attachment_error() < 1e-9, "frame {frame}");
        assert!(sim.positions().iter().flatten().all(|v| v.is_finite()));
        assert!(
            sim.max_strain() < 0.5,
            "frame {frame}: {}",
            sim.max_strain()
        );
    }
    // At 1.5 s the link stands 20° down: the attached corner at its far end has gone down too.
    let corner = sim.positions()[g.columns - 1];
    assert!((corner[1] - g.rest(g.columns - 1)[1]).abs() > 1e-3);
}

#[test]
fn the_saved_attachment_reopens_and_replays() {
    let mut g = panel(5.);
    g.colliders.push(Collider::Floor { height: -0.6 });
    let text = g.save();
    let reopened = Garment::open(&text).unwrap();
    assert_eq!(reopened, g);
    assert_eq!(reopened.save(), text);
    let a = hung(&g, Tier::Interactive, 20);
    let b = hung(&reopened, Tier::Interactive, 20);
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_eq!(a.positions(), b.positions());
    assert!(matches!(
        Garment::open("cloth/1 x"),
        Err(Refusal::Format { line: 1, .. })
    ));
    let broken = text.replace("material 0.2", "material zero");
    assert!(matches!(
        Garment::open(&broken),
        Err(Refusal::Format { line: 4, .. })
    ));
    let unknown = format!("{text}weave 3\n");
    assert!(matches!(
        Garment::open(&unknown),
        Err(Refusal::Format { .. })
    ));
}

#[test]
fn a_bad_map_or_material_is_refused() {
    let rest = rest();
    let mut g = panel(0.);
    g.attachments[2].along = 0.3;
    assert!(matches!(
        Sim::new(&g, &rest, Tier::Interactive, 40),
        Err(Refusal::Attachment { node: 2, .. })
    ));
    let mut g = panel(0.);
    g.attachments[1].link = 7;
    assert!(matches!(
        Sim::new(&g, &rest, Tier::Interactive, 40),
        Err(Refusal::Attachment { node: 1, .. })
    ));
    let mut g = panel(0.);
    g.attachments[3].node = 2;
    assert!(matches!(
        Sim::new(&g, &rest, Tier::Interactive, 40),
        Err(Refusal::Attachment { node: 2, .. })
    ));
    let mut g = panel(0.);
    g.attachments.clear();
    assert!(Sim::new(&g, &rest, Tier::Interactive, 40).is_err());
    let mut g = panel(0.);
    g.material.density = -1.;
    assert!(matches!(
        Sim::new(&g, &rest, Tier::Interactive, 40),
        Err(Refusal::Material(_))
    ));
    let mut g = panel(0.);
    g.columns = 40;
    assert!(matches!(
        Sim::new(&g, &rest, Tier::Interactive, 40),
        Err(Refusal::Grid(_))
    ));
    // A pose of another chain is refused and leaves the garment where it was.
    let mut sim = Sim::new(&panel(0.), &rest, Tier::Interactive, 40).unwrap();
    let before = sim.fingerprint();
    assert!(sim.frame(&rest[..2], FRAME, Quota::default()).is_err());
    assert_eq!(sim.fingerprint(), before);
}

#[test]
fn cancellation_and_quota_keep_the_reached_state() {
    let g = panel(5.);
    let mut sim = Sim::new(&g, &rest(), Tier::Interactive, 40).unwrap();
    let asked = Cell::new(0_u32);
    let stop = sim
        .hang(SETTLE, FRAME, Quota::default(), || {
            asked.set(asked.get() + 1);
            asked.get() > 10
        })
        .unwrap();
    assert_eq!(stop, Some(Stop::Cancelled { frame: 10 }));
    assert_eq!(sim.work().frames, 10);
    let reached = sim.fingerprint();
    // Continuing from the reached state is the same as never stopping.
    let mut whole = Sim::new(&g, &rest(), Tier::Interactive, 40).unwrap();
    whole.hang(10, FRAME, Quota::default(), never).unwrap();
    assert_eq!(whole.fingerprint(), reached);
    // Over budget: projections a frame, frames a run, Newton iterations a step.
    let tight = Quota {
        projections: 1000,
        ..Quota::default()
    };
    assert_eq!(
        sim.frame(&rest(), FRAME, tight),
        Err(Refusal::Quota("constraint projections a frame"))
    );
    assert_eq!(sim.fingerprint(), reached);
    let short = Quota {
        frames: 5,
        ..Quota::default()
    };
    assert!(matches!(
        sim.hang(6, FRAME, short, never),
        Err(Refusal::Quota(_))
    ));
    let mut slow = Sim::new(&g, &rest(), Tier::Validated, 1).unwrap();
    let starved = Quota {
        newton: 1,
        ..Quota::default()
    };
    assert_eq!(
        slow.frame(&rest(), FRAME, starved),
        Err(Refusal::NonConverged)
    );
    assert_eq!(slow.work().frames, 0);
    assert!(Sim::new(&g, &rest(), Tier::Interactive, 0).is_err());
}
