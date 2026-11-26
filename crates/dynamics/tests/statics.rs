//! Static colliders of spatial worlds from World's model (DECISIONS.md D-35): room proxies and
//! slabs as boxes, models as meshes, terrain as height grids.

mod common;

use common::{add, apply, steps};
use lince_dynamics::{BodyKind, BodySpec, Pose, StaticShape, World, WorldCmd, WorldSettings};
use std::sync::Arc;

const GRAVITY: f64 = -2_000.0;

fn spatial() -> World {
    World::new(1, WorldSettings { spatial: true, gravity: [0.0, 0.0, GRAVITY], ..WorldSettings::default() })
}

/// A card lying flat at `(x, y, z)`; its slab is 16 deep, so it rests 8 above a surface.
fn drop_card(w: &mut World, row: u32, x: f64, y: f64, z: f64, size: [f64; 2]) {
    add(w, row, BodySpec { pose: Pose { pos: [x, y, z], rot: [0.0, 0.0, 0.0, 1.0], scale: 1.0 }, size, kind: BodyKind::Dynamic, group: None, record: None, source: None, flags: 0 });
}

fn z(w: &World, row: u32) -> f64 {
    w.pose(row).expect("body").pos[2]
}

fn set(w: &mut World, id: u64, shape: Option<StaticShape>) {
    apply(w, WorldCmd::SetStatic { id, shape: shape.map(Arc::new) });
}

#[test]
fn a_card_rests_on_a_room_proxy_and_falls_once_it_is_gone() {
    let mut w = spatial();
    set(&mut w, 1, Some(StaticShape::Box { centre: [0.0, 0.0, -50.0], rot: [0.0, 0.0, 0.0, 1.0], half: [500.0, 500.0, 50.0] }));
    drop_card(&mut w, 1, 0.0, 0.0, 200.0, [280.0, 112.0]);
    steps(&mut w, 240);
    assert!((z(&w, 1) - 8.0).abs() < 1.5, "on the box's top: {}", z(&w, 1));
    set(&mut w, 1, None);
    steps(&mut w, 30);
    assert!(z(&w, 1) < -20.0, "falls once the box is gone: {}", z(&w, 1));
    assert_eq!(w.static_counts(), (0, 0));
}

#[test]
fn a_turned_proxy_is_a_turned_box() {
    let mut w = spatial();
    // A wall: a box turned a quarter about x stands 400 high (its y extent becomes z).
    let q = std::f32::consts::FRAC_1_SQRT_2;
    set(&mut w, 1, Some(StaticShape::Box { centre: [0.0, 0.0, 0.0], rot: [q, 0.0, 0.0, q], half: [300.0, 200.0, 20.0] }));
    drop_card(&mut w, 1, 0.0, 0.0, 600.0, [100.0, 100.0]);
    steps(&mut w, 240);
    assert!((z(&w, 1) - 208.0).abs() < 1.5, "on the wall's top edge: {}", z(&w, 1));
}

#[test]
fn terrain_holds_cards_at_its_height_rows_running_along_y() {
    let mut w = spatial();
    // A tile from (−400, −400) of 3 × 3 heights 400 apart, rising 100 per row along +y.
    let heights: Vec<f32> = (0..3).flat_map(|j| [100.0 * j as f32; 3]).collect();
    set(&mut w, 7, Some(StaticShape::Heights { origin: [-400.0, -400.0, 0.0], step: 400.0, columns: 3, rows: 3, heights: Arc::from(heights) }));
    drop_card(&mut w, 1, 0.0, 300.0, 500.0, [40.0, 40.0]);
    drop_card(&mut w, 2, 0.0, -300.0, 500.0, [40.0, 40.0]);
    steps(&mut w, 360);
    // The surface at y is (y + 400) / 4: 175 at y = 300, 25 at y = −300.
    let (hi, lo) = (z(&w, 1), z(&w, 2));
    assert!((hi - 183.0).abs() < 12.0, "high side: {hi}");
    assert!((lo - 33.0).abs() < 12.0, "low side: {lo}");
}

#[test]
fn a_model_mesh_holds_cards_under_its_pose() {
    let mut w = spatial();
    // A unit quad of two triangles, scaled 600 and lifted to z = 100.
    let vertices: Vec<[f32; 3]> = vec![[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.5, 0.5, 0.0], [-0.5, 0.5, 0.0]];
    let triangles: Vec<[u32; 3]> = vec![[0, 1, 2], [0, 2, 3]];
    let pose = Pose { pos: [0.0, 0.0, 100.0], rot: [0.0, 0.0, 0.0, 1.0], scale: 600.0 };
    set(&mut w, 3, Some(StaticShape::Mesh { pose, vertices: Arc::from(vertices), triangles: Arc::from(triangles) }));
    drop_card(&mut w, 1, 0.0, 0.0, 300.0, [200.0, 100.0]);
    steps(&mut w, 240);
    assert!((z(&w, 1) - 108.0).abs() < 2.0, "on the mesh: {}", z(&w, 1));
}

#[test]
#[cfg_attr(not(feature = "plane"), ignore = "without the planar engine a flat world runs on rapier, which runs its statics")]
fn flat_worlds_keep_statics_without_running_them_and_bad_shapes_are_refused() {
    let mut w = World::new(1, WorldSettings::default());
    set(&mut w, 1, Some(StaticShape::Box { centre: [0.0, 0.0, 0.0], rot: [0.0, 0.0, 0.0, 1.0], half: [100.0, 100.0, 10.0] }));
    set(&mut w, 2, Some(StaticShape::Heights { origin: [0.0; 3], step: 8.0, columns: 3, rows: 3, heights: Arc::from(vec![0.0; 8]) }));
    assert_eq!(w.static_counts(), (1, 0), "kept, not run; the short grid refused");
    apply(&mut w, WorldCmd::Settings(WorldSettings { spatial: true, gravity: [0.0, 0.0, GRAVITY], ..WorldSettings::default() }));
    assert_eq!(w.static_counts(), (1, 1), "a world that becomes spatial runs them");
}

#[test]
fn a_new_static_wakes_what_rests_where_it_appears_only() {
    let mut w = spatial();
    set(&mut w, 1, Some(StaticShape::Box { centre: [0.0, 0.0, -50.0], rot: [0.0, 0.0, 0.0, 1.0], half: [2_000.0, 2_000.0, 50.0] }));
    drop_card(&mut w, 1, -1_000.0, 0.0, 30.0, [100.0, 100.0]);
    drop_card(&mut w, 2, 1_000.0, 0.0, 30.0, [100.0, 100.0]);
    let mut out = lince_dynamics::Outbox::default();
    let mut n = 0;
    while !w.at_rest() && n < 2_000 {
        w.step(&mut out);
        n += 1;
    }
    assert!(w.at_rest(), "both rest on the floor");
    // A low platform appears under card 1 only (its top 6 above the floor, its centre below the
    // card's): card 1 wakes and is lifted onto it; card 2 sleeps on.
    set(&mut w, 2, Some(StaticShape::Box { centre: [-1_000.0, 0.0, 2.0], rot: [0.0, 0.0, 0.0, 1.0], half: [100.0, 100.0, 4.0] }));
    assert!(!w.at_rest());
    let before = w.pose(2).expect("card 2").pos;
    steps(&mut w, 240);
    assert!((z(&w, 1) - 14.0).abs() < 1.5, "lifted onto the platform: {}", z(&w, 1));
    assert_eq!(w.pose(2).expect("card 2").pos, before, "untouched");
}
