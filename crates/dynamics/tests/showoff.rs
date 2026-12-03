//! The Showoff workspace's physics playground as the old interface ran it
//! (release rolling-271-1, commit 51684cbe): three 144 × 96 pebbles pulled into a circle Area 500
//! across (Attract, simple law, strength 180, reach following the circle), damping 4, colliding
//! and settling. The old positions are measured from the old captures (world units).

mod common;

use common::*;
use lince_dynamics::{AreaSpec, BodySpec, Force, ForceKind, ForceLaw, Outbox, Reach, RecordSet, World, WorldSettings};
use lince_wire::dynamics::Shape;
use std::sync::Arc;

const DT: f64 = 1.0 / 120.0;

fn playground(at: [[f64; 2]; 3]) -> World {
    let mut w = World::new(1, WorldSettings::default());
    let mut a = AreaSpec::rect([620.0, 350.0], [250.0, 250.0]);
    a.shape = Shape::Ellipse { half: [250.0, 250.0] };
    a.reach = Reach::Shape { radius: 0.0 };
    a.forces.push(Force { kind: ForceKind::Attract, law: ForceLaw::Simple, strength: 180.0, target: None });
    a.selector = Some(Arc::new(RecordSet::from_query_order([1, 2, 3])));
    area(&mut w, 1, a);
    for (i, p) in at.iter().enumerate() {
        let mut s = BodySpec::card(p[0], p[1], 144.0, 96.0);
        s.record = Some(i as u64 + 1);
        add(&mut w, i as u32 + 1, s);
    }
    w
}

/// Steps until `t` seconds have passed since `from`; the new time.
fn run(w: &mut World, from: f64, t: f64) -> f64 {
    let mut out = Outbox::default();
    let mut now = from;
    while now < t - 1e-9 {
        w.step(&mut out);
        now += DT;
    }
    now
}

fn near(w: &World, row: u32, old: [f64; 2], within: f64) {
    let p = pos(w, row);
    assert!(dist2(p, [old[0], old[1], 0.0]) <= within, "pebble {row} at {p:?}, the old one at {old:?}");
}

#[test]
fn the_pebbles_settle_in_the_old_cluster_and_rest() {
    // Placed where the old showoff placed them; the old 45 % capture (`03-overview-45-percent`)
    // shows them settled at (548, 318), (690, 326), (599, 421): two side by side, one under.
    let mut w = playground([[435.0, 270.0], [800.0, 300.0], [590.0, 475.0]]);
    let t = run(&mut w, 0.0, 2.0);
    // Still on their way after two seconds, as the old overdamped pull (≈ 5 s time constant).
    assert!(!w.at_rest());
    assert!(pos(&w, 1)[0] < 520.0 && pos(&w, 2)[0] > 720.0, "{:?} {:?}", pos(&w, 1), pos(&w, 2));
    run(&mut w, t, 15.0);
    assert!(w.at_rest(), "at rest within 15 s");
    near(&w, 1, [548.0, 318.0], 12.0);
    near(&w, 2, [690.0, 326.0], 12.0);
    near(&w, 3, [599.0, 421.0], 12.0);
}

#[test]
fn a_pebble_dropped_inside_the_edge_nudges_the_others_toward_the_centre() {
    // The old `09-drop-inside-area-edge` frames: Physics 1 dropped just inside the circle's lower
    // left edge, under Physics 3; the three end in a stack around the centre.
    let mut w = playground([[478.0, 513.0], [683.0, 304.0], [598.0, 416.0]]);
    run(&mut w, 0.0, 40.0);
    assert!(w.at_rest());
    // Up and to the right, along Physics 3's lower edge, as the old one went.
    let p1 = pos(&w, 1);
    assert!(p1[0] > 520.0 && p1[0] < 600.0 && p1[1] > 420.0 && p1[1] < 500.0, "{p1:?}");
    // Nothing overlaps; the stack's middle is near the Area's centre.
    let h = [72.0, 48.0];
    for (a, b) in [(1, 2), (1, 3), (2, 3)] {
        assert!(!overlap(pos(&w, a), pos(&w, b), h, h, 1.0), "{a} and {b} overlap");
    }
    near(&w, 3, [620.0, 350.0], 40.0);
}

#[test]
fn a_pebble_dropped_outside_the_circle_stays_where_it_is_dropped() {
    // The old `05-edit-drag-out` frames: outside the Area's reach no force acts.
    let mut w = playground([[1_313.0, -560.0], [690.0, 326.0], [599.0, 421.0]]);
    run(&mut w, 0.0, 5.0);
    assert_eq!(pos(&w, 1), [1_313.0, -560.0, 0.0]);
}
