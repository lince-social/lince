//! Spatial worlds on rapier: piles of cards that come to rest in parts (DECISIONS.md D-49). A
//! card still for half a second sleeps on its own, as a fixed body, until a body moving faster
//! than the sleep test allows comes within reach of it, or a command touches it or what it
//! rests on.

mod common;

use common::{add, apply, steps};
use lince_dynamics::{
    BodyKind, BodySpec, Outbox, Pose, StaticShape, Tuning, World, WorldCmd, WorldSettings,
};
use std::sync::Arc;

const GRAVITY: f64 = -9_810.0;

fn spatial(lone: bool) -> World {
    let mut w = World::new(
        1,
        WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, GRAVITY],
            damping: 0.5,
            ..WorldSettings::default()
        },
    );
    w.set_tuning(Tuning {
        lone_sleep: lone,
        ..Tuning::default()
    });
    apply(
        &mut w,
        WorldCmd::SetStatic {
            id: 1,
            shape: Some(Arc::new(StaticShape::Box {
                centre: [0.0, 0.0, -50.0],
                rot: Pose::IDENTITY_ROT,
                half: [2_000.0, 2_000.0, 50.0],
            })),
        },
    );
    w
}

/// A card lying flat with its centre at `(x, y, z)`; its slab is 16 deep.
fn flat(w: &mut World, row: u32, x: f64, y: f64, z: f64, size: [f64; 2]) {
    add(
        w,
        row,
        BodySpec {
            pose: Pose {
                pos: [x, y, z],
                rot: Pose::IDENTITY_ROT,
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

fn asleep(w: &World, row: u32) -> bool {
    w.is_sleeping(row) == Some(true)
}

/// Steps until the world rests; the steps taken, at most `max`.
fn settle(w: &mut World, max: usize) -> usize {
    let mut out = Outbox::default();
    for k in 0..max {
        if w.at_rest() {
            return k;
        }
        w.step(&mut out);
    }
    max
}

fn hold(w: &mut World, row: u32, pos: [f64; 3]) {
    apply(
        w,
        WorldCmd::Hold {
            row,
            target: Pose {
                pos,
                rot: Pose::IDENTITY_ROT,
                scale: 1.0,
            },
        },
    );
}

/// A stack of three cards on the floor, the top one held and moved in a small circle: the
/// bottom card, two contacts away from it, sleeps; with whole islands it never does.
fn stack_with_a_restless_top(lone: bool) -> (bool, bool) {
    let mut w = spatial(lone);
    flat(&mut w, 1, 0.0, 0.0, 8.0, [200.0, 100.0]);
    flat(&mut w, 2, 0.0, 0.0, 24.0, [200.0, 100.0]);
    flat(&mut w, 3, 0.0, 0.0, 40.0, [100.0, 60.0]);
    steps(&mut w, 60);
    let mut slept_by_1_5 = false;
    let mut asleep_at_end = false;
    for k in 0..360 {
        let (a, top) = (k as f64 * 0.05, z(&w, 3));
        hold(&mut w, 3, [30.0 * a.cos() - 30.0, 30.0 * a.sin(), top]);
        steps(&mut w, 1);
        if k == 180 {
            slept_by_1_5 = asleep(&w, 1);
        }
        asleep_at_end = asleep(&w, 1);
    }
    (slept_by_1_5, asleep_at_end)
}

#[test]
fn a_card_at_rest_sleeps_on_its_own_beside_a_restless_one() {
    assert_eq!(
        stack_with_a_restless_top(true),
        (true, true),
        "the bottom card sleeps while the top one moves"
    );
    assert_eq!(
        stack_with_a_restless_top(false),
        (false, false),
        "with whole islands the moving top keeps it awake"
    );
}

#[test]
fn a_sleeper_wakes_before_a_falling_card_reaches_it() {
    let mut w = spatial(true);
    flat(&mut w, 1, 0.0, 0.0, 8.0, [200.0, 100.0]);
    assert!(
        settle(&mut w, 600) < 600 && asleep(&w, 1),
        "the card rests and sleeps"
    );
    flat(&mut w, 2, 0.0, 0.0, 300.0, [200.0, 100.0]);
    let mut out = Outbox::default();
    let gap = |w: &World| (z(w, 2) - 8.0) - (z(w, 1) + 8.0);
    let mut touched = false;
    for _ in 0..240 {
        let far = gap(&w) > 50.0;
        w.step(&mut out);
        if far {
            assert!(
                asleep(&w, 1),
                "asleep while the falling card is far: gap {}",
                gap(&w)
            );
        }
        if !touched && gap(&w) <= 0.5 {
            touched = true;
            assert!(
                !asleep(&w, 1),
                "awake in the step the falling card reaches it"
            );
        }
    }
    assert!(touched, "the falling card reached it");
    assert!(settle(&mut w, 1_200) < 1_200, "both rest again");
    assert!(
        (z(&w, 2) - 24.0).abs() < 1.5,
        "the falling card lies on it: {}",
        z(&w, 2)
    );
    assert!(asleep(&w, 1) && asleep(&w, 2));
}

#[test]
fn a_sleeper_falls_when_what_it_rests_on_goes() {
    let mut w = spatial(true);
    flat(&mut w, 1, 0.0, 0.0, 8.0, [200.0, 100.0]);
    flat(&mut w, 2, 0.0, 0.0, 24.0, [200.0, 100.0]);
    assert!(
        settle(&mut w, 1_200) < 1_200 && asleep(&w, 1) && asleep(&w, 2),
        "the stack rests"
    );
    assert!((z(&w, 2) - 24.0).abs() < 1.5);
    apply(&mut w, WorldCmd::RemoveBody { row: 1 });
    assert!(!asleep(&w, 2), "what rested on it wakes");
    steps(&mut w, 120);
    assert!(
        (z(&w, 2) - 8.0).abs() < 1.5,
        "and falls to the floor: {}",
        z(&w, 2)
    );
}

#[test]
fn a_held_card_pushes_sleepers_instead_of_passing_through_them() {
    let mut w = spatial(true);
    flat(&mut w, 1, 0.0, 0.0, 8.0, [200.0, 100.0]);
    flat(&mut w, 2, -400.0, 0.0, 8.0, [100.0, 100.0]);
    assert!(settle(&mut w, 1_200) < 1_200 && asleep(&w, 1), "both rest");
    for k in 1..=120 {
        hold(&mut w, 2, [-400.0 + k as f64 * 7.0, 0.0, 9.0]);
        steps(&mut w, 1);
    }
    let x1 = w.pose(1).expect("card").pos[0];
    assert!(
        x1 > 490.0 + 100.0 - 30.0,
        "the sleeper was pushed ahead of the held card: x {x1}"
    );
}

#[test]
fn a_dropped_pile_comes_to_rest_and_rests_in_parts_while_it_settles() {
    let mut w = spatial(true);
    for (id, c, h) in [
        (2u64, [650.0, 0.0, 200.0], [50.0f32, 700.0, 200.0]),
        (3, [-650.0, 0.0, 200.0], [50.0, 700.0, 200.0]),
        (4, [0.0, 650.0, 200.0], [700.0, 50.0, 200.0]),
        (5, [0.0, -650.0, 200.0], [700.0, 50.0, 200.0]),
    ] {
        apply(
            &mut w,
            WorldCmd::SetStatic {
                id,
                shape: Some(Arc::new(StaticShape::Box {
                    centre: c,
                    rot: Pose::IDENTITY_ROT,
                    half: h,
                })),
            },
        );
    }
    let mut s = 0x5eed_u64;
    let mut rnd = || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((s >> 11) as f64) / ((1u64 << 53) as f64)
    };
    for i in 0..60u32 {
        let (x, y) = ((rnd() - 0.5) * 900.0, (rnd() - 0.5) * 900.0);
        let q = [
            rnd() as f32 - 0.5,
            rnd() as f32 - 0.5,
            rnd() as f32 - 0.5,
            1.0,
        ];
        add(
            &mut w,
            i,
            BodySpec {
                pose: Pose {
                    pos: [x, y, 100.0 + f64::from(i) * 30.0],
                    rot: q,
                    scale: 1.0,
                },
                size: [160.0 + rnd() * 160.0, 80.0 + rnd() * 120.0],
                kind: BodyKind::Dynamic,
                group: None,
                record: None,
                source: None,
                flags: 0,
            },
        );
    }
    let mut out = Outbox::default();
    let mut some_asleep_while_others_move = false;
    for _ in 0..(120 * 30) {
        if w.at_rest() {
            break;
        }
        w.step(&mut out);
        let sleeping = (0..60).filter(|&r| asleep(&w, r)).count();
        some_asleep_while_others_move |= sleeping > 0 && sleeping < 60;
    }
    assert!(w.at_rest(), "the pile rests within 30 s");
    assert!(
        some_asleep_while_others_move,
        "parts of it slept while the rest settled"
    );
    assert!(
        (0..60).all(|r| z(&w, r) > -1.0),
        "none fell through the floor"
    );
}

#[test]
fn lone_sleep_is_deterministic() {
    let run = || {
        let mut w = spatial(true);
        for i in 0..12u32 {
            flat(
                &mut w,
                i,
                (i % 4) as f64 * 120.0 - 180.0,
                (i / 4) as f64 * 90.0,
                40.0 + f64::from(i) * 40.0,
                [140.0, 80.0],
            );
        }
        steps(&mut w, 240);
        for k in 0..120 {
            hold(&mut w, 0, [-300.0 + k as f64 * 5.0, 0.0, 30.0]);
            steps(&mut w, 1);
        }
        apply(
            &mut w,
            WorldCmd::Release {
                row: 0,
                vel: None,
                cancel: false,
            },
        );
        steps(&mut w, 240);
        let mut all = Vec::new();
        w.all_poses(&mut all);
        all
    };
    assert_eq!(run(), run());
}

#[test]
fn rebuilding_the_engine_keeps_lone_sleepers_asleep() {
    let mut w = spatial(true);
    flat(&mut w, 1, 0.0, 0.0, 8.0, [200.0, 100.0]);
    assert!(settle(&mut w, 600) < 600 && asleep(&w, 1));
    let s = w.settings().clone();
    apply(
        &mut w,
        WorldCmd::Settings(WorldSettings {
            rotation: !s.rotation,
            ..s
        }),
    );
    assert!(asleep(&w, 1), "still asleep after the rebuild");
    assert!(settle(&mut w, 10) <= 1, "and at rest at the first step");
    assert!((z(&w, 1) - 8.0).abs() < 1.5);
}

#[test]
fn cards_dropped_on_a_height_grid_come_to_rest() {
    let (cols, rows, step) = (41u32, 41u32, 50.0);
    let heights: Vec<f32> = (0..rows)
        .flat_map(|y| {
            (0..cols).map(move |x| {
                (120.0 + 120.0 * (x as f64 * step / 300.0).sin() * (y as f64 * step / 250.0).cos())
                    as f32
            })
        })
        .collect();
    for (k, (x, y)) in [
        (-2_382.0, -1_664.0),
        (-2_716.0, -2_658.0),
        (-1_872.0, -2_054.0),
        (-1_500.0, -1_500.0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut w = spatial(true);
        apply(
            &mut w,
            WorldCmd::SetStatic {
                id: 9,
                shape: Some(Arc::new(StaticShape::Heights {
                    origin: [-2_900.0, -2_900.0, 0.0],
                    step,
                    columns: cols,
                    rows,
                    heights: Arc::from(heights.clone()),
                })),
            },
        );
        let tilt = if k % 2 == 0 { 0.0f32 } else { 0.3 };
        let (s, c) = ((tilt * 0.5).sin(), (tilt * 0.5).cos());
        add(
            &mut w,
            1,
            BodySpec {
                pose: Pose {
                    pos: [x, y, 400.0],
                    rot: [s, 0.0, 0.0, c],
                    scale: 1.0,
                },
                size: [240.0, 140.0],
                kind: BodyKind::Dynamic,
                group: None,
                record: None,
                source: None,
                flags: 0,
            },
        );
        let n = settle(&mut w, 120 * 5);
        assert!(
            n < 120 * 5,
            "the card dropped at ({x}, {y}) rests within 5 s"
        );
        let p = w.pose(1).expect("pose").pos;
        assert!(p[2] > 0.0 && p[2] < 260.0, "on the grid: {p:?}");
    }
}

#[test]
fn a_card_growing_where_it_cannot_push_still_grows_and_the_world_rests() {
    let mut w = spatial(true);
    let spec = |x: f64, wide: f64, kind: BodyKind| BodySpec {
        pose: Pose {
            pos: [x, 0.0, 8.0],
            rot: Pose::IDENTITY_ROT,
            scale: 1.0,
        },
        size: [wide, 112.0],
        kind,
        group: None,
        record: None,
        source: None,
        flags: 0,
    };
    add(&mut w, 1, spec(0.0, 280.0, BodyKind::Dynamic));
    add(&mut w, 2, spec(-301.0, 300.0, BodyKind::Pinned));
    add(&mut w, 3, spec(301.0, 300.0, BodyKind::Pinned));
    assert!(settle(&mut w, 600) < 600, "all rest");
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [680.0, 112.0],
        },
    );
    assert!(settle(&mut w, 120 * 20) < 120 * 20, "rests within 20 s");
    assert_eq!(
        w.collider_half(1).expect("half")[0],
        340.0,
        "grown to its size"
    );
}

#[test]
fn a_card_growing_on_rapier_pushes_what_it_grows_into() {
    for (spatial_world, pinned) in [(false, true), (false, false), (true, true), (true, false)] {
        {
            let mut w = if spatial_world {
                spatial(true)
            } else {
                World::new(
                    1,
                    WorldSettings {
                        rotation: true,
                        ..WorldSettings::default()
                    },
                )
            };
            let z0 = if spatial_world { 8.0 } else { 0.0 };
            let spec = |x: f64, kind: BodyKind| BodySpec {
                pose: Pose {
                    pos: [x, 0.0, z0],
                    rot: Pose::IDENTITY_ROT,
                    scale: 1.0,
                },
                size: [280.0, 112.0],
                kind,
                group: None,
                record: None,
                source: None,
                flags: 0,
            };
            add(
                &mut w,
                1,
                spec(
                    0.0,
                    if pinned {
                        BodyKind::Pinned
                    } else {
                        BodyKind::Dynamic
                    },
                ),
            );
            add(&mut w, 2, spec(281.0, BodyKind::Dynamic));
            assert!(settle(&mut w, 600) < 600, "both rest");
            apply(
                &mut w,
                WorldCmd::Resize {
                    row: 1,
                    size: [680.0, 112.0],
                },
            );
            let mut deepest = 0.0f64;
            for _ in 0..if spatial_world { 360 } else { 240 } {
                steps(&mut w, 1);
                let (x1, x2) = (
                    w.pose(1).expect("pose").pos[0],
                    w.pose(2).expect("pose").pos[0],
                );
                let (h1, h2) = (
                    w.collider_half(1).expect("half"),
                    w.collider_half(2).expect("half"),
                );
                deepest = deepest.max(h1[0] + h2[0] - (x2 - x1));
            }
            let (x1, x2) = (
                w.pose(1).expect("pose").pos[0],
                w.pose(2).expect("pose").pos[0],
            );
            assert!(
                deepest < if spatial_world { 15.0 } else { 30.0 },
                "spatial {spatial_world} pinned {pinned}: never deep in its neighbour ({deepest:.1})"
            );
            assert!(
                x2 - x1 >= 340.0 + 140.0 - 1.0,
                "spatial {spatial_world} pinned {pinned}: pushed clear: {x1:.1} / {x2:.1}"
            );
        }
    }
}

/// A spatial world whose floor is a box 20 thick lying on the canvas plane, under which the ground
/// gives way (D-52): nothing but the floor holds a card up.
fn on_a_thin_floor(ccd: bool) -> World {
    let mut w = World::new(
        1,
        WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, GRAVITY],
            damping: 0.5,
            max_drag_speed: 1.0e6,
            ..WorldSettings::default()
        },
    );
    w.set_tuning(Tuning {
        ccd,
        ..Tuning::default()
    });
    apply(
        &mut w,
        WorldCmd::SetStatic {
            id: 1,
            shape: Some(Arc::new(StaticShape::Box {
                centre: [0.0, 0.0, -10.0],
                rot: Pose::IDENTITY_ROT,
                half: [2_000.0, 2_000.0, 10.0],
            })),
        },
    );
    w
}

/// Steps until the world rests (at most `max` steps); the lowest the card went.
fn settle_watching(w: &mut World, row: u32, max: usize) -> f64 {
    let mut out = Outbox::default();
    let mut lowest = z(w, row);
    for _ in 0..max {
        if w.at_rest() {
            break;
        }
        w.step(&mut out);
        lowest = lowest.min(z(w, row));
    }
    lowest
}

/// D-57: a card thrown down at 200,000 units/s — 1,667 units a step, 83 times the floor's
/// thickness — ends on the floor, with rapier's sweep of fast cards against fixed colliders and
/// without it, when the safety net puts it back; it never falls away.
#[test]
fn a_card_through_a_thin_floor_at_any_speed_ends_on_it() {
    for ccd in [true, false] {
        let mut w = on_a_thin_floor(ccd);
        flat(&mut w, 1, 0.0, 0.0, 400.0, [200.0, 100.0]);
        hold(&mut w, 1, [0.0, 0.0, 400.0]);
        apply(
            &mut w,
            WorldCmd::Release {
                row: 1,
                vel: Some([0.0, 0.0, -200_000.0]),
                cancel: false,
            },
        );
        let lowest = settle_watching(&mut w, 1, 1_200);
        assert!(w.at_rest(), "ccd {ccd}");
        assert!(
            (z(&w, 1) - 8.0).abs() < 2.0,
            "on the floor (ccd {ccd}): z {}",
            z(&w, 1)
        );
        assert!(
            lowest > -2_000.0,
            "caught at once (ccd {ccd}): it went down to {lowest}"
        );
        if !ccd {
            assert!(w.lifted() >= 1, "without the sweep the net put it back");
        }
    }
}

/// D-57: a card under a floor, under a height grid or inside the ground — put there by a command,
/// or pushed through by a pile — is put back on top of what lies at its place, and rests there.
#[test]
fn a_card_under_the_ground_is_put_back_on_top() {
    let mut w = on_a_thin_floor(true);
    flat(&mut w, 1, 300.0, 0.0, -60.0, [200.0, 100.0]);
    settle_watching(&mut w, 1, 600);
    assert!(w.at_rest());
    assert!((z(&w, 1) - 8.0).abs() < 2.0, "on the floor: z {}", z(&w, 1));
    assert_eq!(w.lifted(), 1);
    let mut w = on_a_thin_floor(true);
    flat(&mut w, 1, 0.0, 0.0, 8.0, [300.0, 200.0]);
    flat(&mut w, 2, 0.0, 0.0, -300.0, [200.0, 100.0]);
    settle_watching(&mut w, 2, 600);
    assert!(w.at_rest());
    assert!(
        (z(&w, 2) - 24.0).abs() < 2.0,
        "on the other card: z {}",
        z(&w, 2)
    );
    assert!((z(&w, 1) - 8.0).abs() < 2.0, "which stays: z {}", z(&w, 1));
    let mut w = World::new(
        1,
        WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, GRAVITY],
            damping: 0.5,
            ..WorldSettings::default()
        },
    );
    let heights: Vec<f32> = (0..9)
        .flat_map(|_| (0..9).map(|i| 40.0 + 10.0 * i as f32))
        .collect();
    apply(
        &mut w,
        WorldCmd::SetStatic {
            id: 2,
            shape: Some(Arc::new(StaticShape::Heights {
                origin: [-400.0, -400.0, 0.0],
                step: 100.0,
                columns: 9,
                rows: 9,
                heights: heights.into(),
            })),
        },
    );
    flat(&mut w, 1, 0.0, 0.0, -500.0, [120.0, 80.0]);
    let lowest = settle_watching(&mut w, 1, 1_200);
    assert!(lowest > -1_000.0, "caught at once: {lowest}");
    let at = w.pose(1).expect("card").pos;
    assert!(
        at[2] > 40.0 + 10.0 * (at[0] + 400.0) / 100.0,
        "on the grid at x {}: z {}",
        at[0],
        at[2]
    );
    assert!(w.lifted() >= 1);
    let mut w = World::new(
        1,
        WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, GRAVITY],
            damping: 0.5,
            ..WorldSettings::default()
        },
    );
    flat(&mut w, 1, 0.0, 0.0, -300.0, [200.0, 100.0]);
    settle_watching(&mut w, 1, 600);
    assert!(w.at_rest());
    assert!(
        (z(&w, 1) - 8.0).abs() < 2.0,
        "on the ground: z {}",
        z(&w, 1)
    );
}

/// Workspace stage 023's counters: the bodies the solver moves and the islands they make. A
/// falling pile is awake in one island per touching group; at rest both counts are zero.
#[test]
fn active_bodies_and_islands_are_counted_and_fall_to_zero_at_rest() {
    let mut w = spatial(false);
    flat(&mut w, 1, 0.0, 0.0, 40.0, [200.0, 100.0]);
    flat(&mut w, 2, 0.0, 0.0, 80.0, [200.0, 100.0]);
    flat(&mut w, 3, 1_000.0, 0.0, 40.0, [200.0, 100.0]);
    steps(&mut w, 1);
    assert_eq!(w.active_bodies(), 3, "three cards falling");
    let islands = w.active_islands().expect("rapier keeps islands");
    assert!(
        (2..=3).contains(&islands),
        "the far card alone, the other two apart or touching: {islands}"
    );
    assert!(settle(&mut w, 1_200) < 1_200, "the world comes to rest");
    assert_eq!(w.active_bodies(), 0);
    assert_eq!(w.active_islands(), Some(0));
}
