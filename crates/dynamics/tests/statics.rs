//! Static colliders of spatial worlds from World's model (DECISIONS.md D-35): room proxies and
//! slabs as boxes, models as meshes, terrain as height grids.

mod common;

use common::{add, apply, steps};
use lince_dynamics::{BodyKind, BodySpec, Pose, StaticShape, World, WorldCmd, WorldSettings};
use std::sync::Arc;

const GRAVITY: f64 = -2_000.0;

fn spatial() -> World {
    World::new(
        1,
        WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, GRAVITY],
            ..WorldSettings::default()
        },
    )
}

/// A card lying flat at `(x, y, z)`; its slab is 16 deep, so it rests 8 above a surface.
fn drop_card(w: &mut World, row: u32, x: f64, y: f64, z: f64, size: [f64; 2]) {
    add(
        w,
        row,
        BodySpec {
            pose: Pose {
                pos: [x, y, z],
                rot: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            size,
            kind: BodyKind::Dynamic,
            group: None,
            record: None,
            source: None,
            flags: 0,
        },
    );
}

fn z(w: &World, row: u32) -> f64 {
    w.pose(row).expect("body").pos[2]
}

fn set(w: &mut World, id: u64, shape: Option<StaticShape>) {
    apply(
        w,
        WorldCmd::SetStatic {
            id,
            shape: shape.map(Arc::new),
        },
    );
}

#[test]
fn a_card_rests_on_a_room_proxy_and_falls_once_it_is_gone() {
    let mut w = spatial();
    set(
        &mut w,
        1,
        Some(StaticShape::Box {
            centre: [0.0, 0.0, 150.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            half: [500.0, 500.0, 50.0],
        }),
    );
    drop_card(&mut w, 1, 0.0, 0.0, 400.0, [280.0, 112.0]);
    steps(&mut w, 240);
    assert!(
        (z(&w, 1) - 208.0).abs() < 1.5,
        "on the box's top: {}",
        z(&w, 1)
    );
    set(&mut w, 1, None);
    steps(&mut w, 240);
    assert!(
        (z(&w, 1) - 8.0).abs() < 1.5,
        "falls to the ground once the box is gone: {}",
        z(&w, 1)
    );
    assert_eq!(w.static_counts(), (0, 0));
}

#[test]
fn spatial_worlds_stand_on_the_canvas_plane_which_gives_way_to_height_grids() {
    let valley: Vec<f32> = (0..9)
        .flat_map(|j| {
            (0..9).map(move |i| {
                if (2..=6).contains(&i) && (2..=6).contains(&j) {
                    -100.0
                } else {
                    0.0
                }
            })
        })
        .collect();
    for ground in [true, false] {
        let mut w = spatial();
        w.set_tuning(lince_dynamics::Tuning {
            spatial_ground: ground,
            ..lince_dynamics::Tuning::default()
        });
        set(
            &mut w,
            1,
            Some(StaticShape::Heights {
                origin: [1_000.0, 1_000.0, 0.0],
                step: 100.0,
                columns: 9,
                rows: 9,
                heights: Arc::from(valley.clone()),
            }),
        );
        drop_card(&mut w, 1, -3_000.0, 2_000.0, 300.0, [280.0, 112.0]);
        drop_card(&mut w, 2, 1_400.0, 1_400.0, 300.0, [100.0, 100.0]);
        steps(&mut w, 360);
        if ground {
            assert!((z(&w, 1) - 8.0).abs() < 1.5, "on the plane: {}", z(&w, 1));
            assert!(
                (z(&w, 2) + 92.0).abs() < 1.5,
                "in the valley, below the plane: {}",
                z(&w, 2)
            );
        } else {
            assert!(
                z(&w, 1) < -1_000.0,
                "without the ground it falls: {}",
                z(&w, 1)
            );
        }
    }
}

#[test]
fn a_floor_on_the_plane_takes_the_grounds_place_under_it() {
    for (top, pairs) in [(0.0, 1), (40.0, 1)] {
        let mut w = spatial();
        set(
            &mut w,
            1,
            Some(StaticShape::Box {
                centre: [0.0, 0.0, top - 10.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                half: [800.0, 600.0, 10.0],
            }),
        );
        drop_card(&mut w, 1, 0.0, 0.0, top + 9.0, [280.0, 112.0]);
        steps(&mut w, 6);
        let c = w.census().expect("rapier runs spatial worlds");
        assert_eq!(c.boxes.pairs, pairs, "top at {top}: {c:?}");
        assert!(
            (z(&w, 1) - top - 8.0).abs() < 1.5,
            "on the floor: {}",
            z(&w, 1)
        );
    }
    let mut w = spatial();
    set(
        &mut w,
        1,
        Some(StaticShape::Box {
            centre: [0.0, 0.0, -10.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            half: [800.0, 600.0, 10.0],
        }),
    );
    drop_card(&mut w, 1, 2_000.0, 0.0, 100.0, [280.0, 112.0]);
    steps(&mut w, 240);
    assert!(
        (z(&w, 1) - 8.0).abs() < 1.5,
        "on the plane beside the floor: {}",
        z(&w, 1)
    );
}

#[test]
fn a_grid_that_comes_under_cards_lifts_the_buried_ones_onto_it() {
    let mut w = spatial();
    drop_card(&mut w, 1, 0.0, 0.0, 8.0, [200.0, 100.0]);
    drop_card(&mut w, 2, 0.0, 200.0, 600.0, [100.0, 100.0]);
    steps(&mut w, 120);
    assert!((z(&w, 1) - 8.0).abs() < 1.5, "on the plane: {}", z(&w, 1));
    let mesa: Vec<f32> = (0..9)
        .flat_map(|j| {
            (0..9).map(move |i| {
                if (1..=7).contains(&i) && (1..=7).contains(&j) {
                    200.0
                } else {
                    0.0
                }
            })
        })
        .collect();
    let high = z(&w, 2);
    set(
        &mut w,
        1,
        Some(StaticShape::Heights {
            origin: [-400.0, -400.0, 0.0],
            step: 100.0,
            columns: 9,
            rows: 9,
            heights: Arc::from(mesa),
        }),
    );
    assert!(
        (z(&w, 1) - 208.0).abs() < 0.5,
        "lifted onto the surface: {}",
        z(&w, 1)
    );
    assert_eq!(z(&w, 2), high, "the falling card is not moved");
    steps(&mut w, 240);
    assert!(
        (z(&w, 1) - 208.0).abs() < 1.5,
        "and rests there: {}",
        z(&w, 1)
    );
    assert!(
        (z(&w, 2) - 208.0).abs() < 1.5,
        "the other lands on it: {}",
        z(&w, 2)
    );
}

#[test]
fn a_simplified_grid_holds_cards_within_its_tolerance() {
    let hill =
        |x: f64, y: f64| 300.0 * (1.0 - ((x * x + y * y) / (600.0 * 600.0)).min(1.0)).powf(2.5);
    let heights: Vec<f32> = (0..65)
        .flat_map(|j| {
            (0..65).map(move |i| hill(i as f64 * 8.0 - 256.0, j as f64 * 8.0 - 256.0) as f32)
        })
        .collect();
    let rest = |tolerance: f64| {
        let mut w = spatial();
        w.set_tuning(lince_dynamics::Tuning {
            grid_tolerance: tolerance,
            ..lince_dynamics::Tuning::default()
        });
        set(
            &mut w,
            1,
            Some(StaticShape::Heights {
                origin: [-256.0, -256.0, 0.0],
                step: 8.0,
                columns: 65,
                rows: 65,
                heights: Arc::from(heights.clone()),
            }),
        );
        drop_card(&mut w, 1, 0.0, 0.0, 500.0, [100.0, 60.0]);
        steps(&mut w, 360);
        z(&w, 1)
    };
    assert!(
        lince_dynamics::engine::grid_stride(65, 65, &heights, 2.0) >= 4,
        "a smooth hill needs far fewer heights"
    );
    let (full, coarse) = (rest(0.0), rest(2.0));
    assert!((full - 308.0).abs() < 2.0, "on the hill's top: {full}");
    assert!(
        (coarse - full).abs() <= 2.5,
        "within the tolerance: {coarse} against {full}"
    );
}

#[test]
fn a_turned_proxy_is_a_turned_box() {
    let mut w = spatial();
    let q = std::f32::consts::FRAC_1_SQRT_2;
    set(
        &mut w,
        1,
        Some(StaticShape::Box {
            centre: [0.0, 0.0, 0.0],
            rot: [q, 0.0, 0.0, q],
            half: [300.0, 200.0, 20.0],
        }),
    );
    drop_card(&mut w, 1, 0.0, 0.0, 600.0, [100.0, 100.0]);
    steps(&mut w, 240);
    assert!(
        (z(&w, 1) - 208.0).abs() < 1.5,
        "on the wall's top edge: {}",
        z(&w, 1)
    );
}

#[test]
fn terrain_holds_cards_at_its_height_rows_running_along_y() {
    let mut w = spatial();
    let heights: Vec<f32> = (0..3).flat_map(|j| [100.0 * j as f32; 3]).collect();
    set(
        &mut w,
        7,
        Some(StaticShape::Heights {
            origin: [-400.0, -400.0, 0.0],
            step: 400.0,
            columns: 3,
            rows: 3,
            heights: Arc::from(heights),
        }),
    );
    drop_card(&mut w, 1, 0.0, 300.0, 500.0, [40.0, 40.0]);
    drop_card(&mut w, 2, 0.0, -300.0, 500.0, [40.0, 40.0]);
    steps(&mut w, 360);
    let (hi, lo) = (z(&w, 1), z(&w, 2));
    assert!((hi - 183.0).abs() < 12.0, "high side: {hi}");
    assert!((lo - 33.0).abs() < 12.0, "low side: {lo}");
}

#[test]
fn a_model_mesh_holds_cards_under_its_pose() {
    let mut w = spatial();
    let vertices: Vec<[f32; 3]> = vec![
        [-0.5, -0.5, 0.0],
        [0.5, -0.5, 0.0],
        [0.5, 0.5, 0.0],
        [-0.5, 0.5, 0.0],
    ];
    let triangles: Vec<[u32; 3]> = vec![[0, 1, 2], [0, 2, 3]];
    let pose = Pose {
        pos: [0.0, 0.0, 100.0],
        rot: [0.0, 0.0, 0.0, 1.0],
        scale: 600.0,
    };
    set(
        &mut w,
        3,
        Some(StaticShape::Mesh {
            pose,
            vertices: Arc::from(vertices),
            triangles: Arc::from(triangles),
        }),
    );
    drop_card(&mut w, 1, 0.0, 0.0, 300.0, [200.0, 100.0]);
    steps(&mut w, 240);
    assert!((z(&w, 1) - 108.0).abs() < 2.0, "on the mesh: {}", z(&w, 1));
}

#[test]
#[cfg_attr(
    not(feature = "plane"),
    ignore = "without the planar engine a flat world runs on rapier, which runs its statics"
)]
fn flat_worlds_keep_statics_without_running_them_and_bad_shapes_are_refused() {
    let mut w = World::new(1, WorldSettings::default());
    set(
        &mut w,
        1,
        Some(StaticShape::Box {
            centre: [0.0, 0.0, 0.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            half: [100.0, 100.0, 10.0],
        }),
    );
    set(
        &mut w,
        2,
        Some(StaticShape::Heights {
            origin: [0.0; 3],
            step: 8.0,
            columns: 3,
            rows: 3,
            heights: Arc::from(vec![0.0; 8]),
        }),
    );
    assert_eq!(
        w.static_counts(),
        (1, 0),
        "kept, not run; the short grid refused"
    );
    apply(
        &mut w,
        WorldCmd::Settings(WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, GRAVITY],
            ..WorldSettings::default()
        }),
    );
    assert_eq!(
        w.static_counts(),
        (1, 1),
        "a world that becomes spatial runs them"
    );
}

#[test]
fn a_new_static_wakes_what_rests_where_it_appears_only() {
    let mut w = spatial();
    set(
        &mut w,
        1,
        Some(StaticShape::Box {
            centre: [0.0, 0.0, -50.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            half: [2_000.0, 2_000.0, 50.0],
        }),
    );
    drop_card(&mut w, 1, -1_000.0, 0.0, 30.0, [100.0, 100.0]);
    drop_card(&mut w, 2, 1_000.0, 0.0, 30.0, [100.0, 100.0]);
    let mut out = lince_dynamics::Outbox::default();
    let mut n = 0;
    while !w.at_rest() && n < 2_000 {
        w.step(&mut out);
        n += 1;
    }
    assert!(w.at_rest(), "both rest on the floor");
    set(
        &mut w,
        2,
        Some(StaticShape::Box {
            centre: [-1_000.0, 0.0, 2.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            half: [100.0, 100.0, 4.0],
        }),
    );
    assert!(!w.at_rest());
    let before = w.pose(2).expect("card 2").pos;
    steps(&mut w, 240);
    assert!(
        (z(&w, 1) - 14.0).abs() < 1.5,
        "lifted onto the platform: {}",
        z(&w, 1)
    );
    assert_eq!(w.pose(2).expect("card 2").pos, before, "untouched");
}
