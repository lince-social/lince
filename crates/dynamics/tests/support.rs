//! Stage 032: a collision proxy replaced under a resting object (Workspace 08.T03, D07.5, D08.5,
//! R0333). Proxies carry the source revision they were made from and are applied at a step
//! boundary; a late proxy for an earlier source never becomes active; replacing the support
//! beneath a sleeping card wakes it and it comes to rest in contact with the new support; a proxy
//! whose support moved less than the contact tolerance leaves the sleeper asleep where it was.

mod common;

use common::{add, apply};
use lince_dynamics::stepping::DynamicsDomain;
use lince_dynamics::{
    BodyKind, BodySpec, Outbox, Pose, SUPPORT_TOLERANCE, StaticShape, TICK_NS, World, WorldCmd,
    WorldSettings,
};
use lince_wire::stepping::Stepping;
use std::sync::Arc;

const GRAVITY: f64 = -2_000.0;
/// The support's static id.
const SUPPORT: u64 = 1;
/// The card: 100 × 100, its slab 16 deep, so it rests 8 above its support.
const REST: f64 = 8.0;

fn settings() -> WorldSettings {
    WorldSettings {
        spatial: true,
        gravity: [0.0, 0.0, GRAVITY],
        ..WorldSettings::default()
    }
}

/// A slab whose top is at `top`, well above the canvas plane.
fn slab(top: f64) -> StaticShape {
    StaticShape::Box {
        centre: [0.0, 0.0, top - 50.0],
        rot: Pose::IDENTITY_ROT,
        half: [500.0, 500.0, 50.0],
    }
}

/// The same support as a triangle mesh: a square sheet 1,000 wide at height `z`.
fn sheet(z: f64) -> StaticShape {
    StaticShape::Mesh {
        pose: Pose {
            pos: [0.0, 0.0, z],
            rot: Pose::IDENTITY_ROT,
            scale: 1_000.0,
        },
        vertices: Arc::from(vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ]),
        triangles: Arc::from(vec![[0, 1, 2], [0, 2, 3]]),
    }
}

fn card(z: f64) -> BodySpec {
    BodySpec {
        pose: Pose {
            pos: [0.0, 0.0, z],
            rot: Pose::IDENTITY_ROT,
            scale: 1.0,
        },
        size: [100.0, 100.0],
        kind: BodyKind::Dynamic,
        group: None,
        record: None,
        source: None,
        flags: 0,
    }
}

fn support(w: &mut World, revision: u64, shape: StaticShape) {
    apply(
        w,
        WorldCmd::SetSupport {
            id: SUPPORT,
            revision,
            shape: Some(Arc::new(shape)),
        },
    );
}

fn revise(w: &mut World, revision: u64) {
    apply(
        w,
        WorldCmd::ReviseSupport {
            id: SUPPORT,
            revision,
        },
    );
}

/// Steps until the world rests; the steps taken.
fn rest(w: &mut World) -> usize {
    let mut out = Outbox::default();
    let mut n = 0;
    while !w.at_rest() && n < 3_000 {
        w.step(&mut out);
        n += 1;
    }
    assert!(w.at_rest(), "the world comes to rest");
    n
}

fn z(w: &World) -> f64 {
    w.pose(1).expect("the card").pos[2]
}

fn asleep(w: &World) -> bool {
    w.is_sleeping(1) == Some(true)
}

/// A world with the support at revision 1 (top at 200) and the card asleep on it.
fn resting() -> World {
    let mut w = World::new(1, settings());
    support(&mut w, 1, slab(200.0));
    add(&mut w, 1, card(260.0));
    rest(&mut w);
    assert!(asleep(&w), "the card sleeps on its support");
    assert!(
        (z(&w) - 200.0 - REST).abs() < 1.5,
        "in contact with the support's top: {}",
        z(&w)
    );
    w
}

#[test]
fn a_new_support_wakes_the_sleeper_onto_it_and_a_late_proxy_is_refused() {
    let mut w = resting();
    let before = w.pose(1).expect("the card").pos;

    // The source is edited twice: the support lowered to 150, then to 100. Until a valid proxy
    // comes, the one in use stays and the card sleeps on it.
    revise(&mut w, 2);
    revise(&mut w, 3);
    let s = w.support(SUPPORT).expect("the support");
    assert_eq!((s.source, s.active), (3, Some(1)));
    rest(&mut w);
    assert!(asleep(&w));
    assert_eq!(
        w.pose(1).expect("the card").pos,
        before,
        "kept where it was"
    );

    // The proxy for revision 2 comes late, after revision 3 was accepted: refused.
    support(&mut w, 2, slab(150.0));
    let r = &w.support_reports()[0];
    assert!(!r.accepted && r.woke.is_empty() && r.kept.is_empty());
    let s = w.support(SUPPORT).expect("the support");
    assert_eq!((s.active, s.refused), (Some(1), 1), "never active");
    assert!(asleep(&w), "the late proxy wakes nothing");
    rest(&mut w);
    assert_eq!(
        w.pose(1).expect("the card").pos,
        before,
        "the old support still holds the card"
    );

    // The proxy for revision 3: applied at the boundary, the card wakes.
    support(&mut w, 3, slab(100.0));
    let r = w.support_reports().last().expect("a report").clone();
    assert!(r.accepted, "{r:?}");
    assert_eq!(r.woke, vec![1], "the sleeper woke");
    assert!(r.moved >= SUPPORT_TOLERANCE, "{r:?}");
    assert!(!asleep(&w), "awake before the next step");
    assert_eq!(w.support(SUPPORT).expect("the support").active, Some(3));

    // It falls, comes into contact with the new support, and sleeps again there.
    let steps = rest(&mut w);
    assert!(steps > 10, "it fell: {steps} steps");
    assert!(asleep(&w), "asleep again");
    let p = w.pose(1).expect("the card").pos;
    assert!(
        (p[2] - 100.0 - REST).abs() < 1.5,
        "in contact with the new support's top: {}",
        p[2]
    );
    assert!(
        p[0].abs() < 2.0 && p[1].abs() < 2.0,
        "fell straight down: {p:?}"
    );
    let v = w.vel(1).expect("the card");
    assert!(v.lin.iter().all(|c| *c == 0.0), "at rest: {v:?}");

    // Later still, the proxy for revision 2 again: refused, nothing moves.
    let settled = w.pose(1).expect("the card").pos;
    support(&mut w, 2, slab(150.0));
    assert_eq!(w.support(SUPPORT).expect("the support").refused, 2);
    assert_eq!(w.support(SUPPORT).expect("the support").active, Some(3));
    assert!(asleep(&w));
    rest(&mut w);
    assert_eq!(w.pose(1).expect("the card").pos, settled);
}

#[test]
fn a_proxy_whose_support_moved_less_than_the_contact_tolerance_leaves_the_sleeper_asleep() {
    let mut w = resting();
    let before = w.pose(1).expect("the card").pos;

    // Rebaked 0.2 higher, then as a mesh 0.3 below that, then as the first slab again 0.1
    // higher: each within the tolerance of the proxy it replaces.
    for (revision, shape, moved) in [
        (2, slab(200.2), 0.2),
        (3, sheet(199.9), 0.3),
        (4, slab(200.0), 0.1),
    ] {
        support(&mut w, revision, shape);
        let r = w.support_reports().last().expect("a report").clone();
        assert!(r.accepted, "{r:?}");
        assert!(r.woke.is_empty(), "revision {revision} woke {:?}", r.woke);
        assert_eq!(r.kept, vec![1], "revision {revision}");
        assert!(
            (r.moved - moved).abs() < 1e-3 && r.moved < SUPPORT_TOLERANCE,
            "revision {revision}: moved {}",
            r.moved
        );
        assert!(asleep(&w), "revision {revision}: still asleep");
        let mut out = Outbox::default();
        for _ in 0..120 {
            w.step(&mut out);
        }
        assert!(
            asleep(&w) && w.at_rest(),
            "revision {revision}: a second later"
        );
        assert_eq!(
            w.pose(1).expect("the card").pos,
            before,
            "revision {revision}: not moved"
        );
    }
    assert_eq!(w.support(SUPPORT).expect("the support").active, Some(4));

    // Beyond the tolerance (raised by 3) the sleeper wakes and rests on the raised top.
    support(&mut w, 5, slab(203.0));
    let r = w.support_reports().last().expect("a report").clone();
    assert_eq!(r.woke, vec![1], "{r:?}");
    rest(&mut w);
    assert!(asleep(&w));
    assert!(
        (z(&w) - 203.0 - REST).abs() < 1.5,
        "pushed out onto the raised top: {}",
        z(&w)
    );
}

#[test]
fn the_support_switches_at_a_kernel_step_boundary() {
    let tick = |k: u64| k * TICK_NS;
    let mut d = DynamicsDomain::new("Dynamics", 1, settings());
    d.push(WorldCmd::SetSupport {
        id: SUPPORT,
        revision: 1,
        shape: Some(Arc::new(slab(200.0))),
    });
    d.push(WorldCmd::AddBody {
        row: 1,
        spec: card(260.0),
    });
    d.advance_to(tick(1_200));
    assert_eq!(d.next_due(), None, "at rest: nothing is due");
    assert!(asleep(d.world()));
    let now = d.now();
    assert_eq!(now, tick(1_200));

    // A proxy queued between steps waits for the next boundary.
    d.push(WorldCmd::SetSupport {
        id: SUPPORT,
        revision: 2,
        shape: Some(Arc::new(slab(120.0))),
    });
    assert_eq!(d.next_due(), Some(tick(1_201)), "the swap makes a step due");
    d.advance_to(now + TICK_NS / 2);
    assert_eq!(
        d.world().support(SUPPORT).expect("the support").active,
        Some(1),
        "not between boundaries"
    );
    assert!(asleep(d.world()));
    d.advance_to(tick(1_201));
    let w = d.world();
    assert_eq!(w.support(SUPPORT).expect("the support").active, Some(2));
    let r = w.support_reports().last().expect("a report");
    assert_eq!(r.tick, w.tick() - 1, "applied before the boundary's step");
    assert_eq!(r.woke, vec![1]);
    assert!(!asleep(w), "awake after the boundary's step");

    d.advance_to(tick(2_400));
    assert!(asleep(d.world()));
    assert!(
        (z(d.world()) - 120.0 - REST).abs() < 1.5,
        "on the new support: {}",
        z(d.world())
    );
}
