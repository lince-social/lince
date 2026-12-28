mod common;

use common::*;
use lince_dynamics::{BodyChange, BodyKind, BodySpec, Outbox, Pose, WorldCmd};

#[test]
fn bodies_in_a_flat_workspace_stay_on_the_plane_and_unturned() {
    let mut w = world();
    for i in 0..6 {
        card(&mut w, i, i as f64 * 150.0, (i % 2) as f64 * 40.0);
    }
    steps(&mut w, 240);
    for i in 0..6 {
        let p = w.pose(i).unwrap();
        assert_eq!(p.pos[2], 0.0, "translation along z is locked");
        assert_eq!(
            p.rot,
            Pose::IDENTITY_ROT,
            "no rotation unless the workspace opts in"
        );
    }
    for i in 0..6 {
        for j in (i + 1)..6 {
            assert!(
                !overlap(pos(&w, i), pos(&w, j), [140.0, 56.0], [140.0, 56.0], 1.0),
                "{i} and {j} still overlap"
            );
        }
    }
}

#[test]
fn members_of_one_group_never_collide() {
    let mut w = world();
    let mut a = BodySpec::card(0.0, 0.0, 280.0, 112.0);
    a.group = Some(7);
    let mut b = BodySpec::card(100.0, 0.0, 280.0, 112.0);
    b.group = Some(7);
    add(&mut w, 1, a);
    add(&mut w, 2, b);
    steps(&mut w, 120);
    assert!(
        (pos(&w, 1)[0] - 0.0).abs() < 1e-6 && (pos(&w, 2)[0] - 100.0).abs() < 1e-6,
        "same group: no contact, nothing moves"
    );
    apply(
        &mut w,
        WorldCmd::SetBody {
            row: 2,
            change: BodyChange::Group(Some(8)),
        },
    );
    steps(&mut w, 240);
    assert!(!overlap(
        pos(&w, 1),
        pos(&w, 2),
        [140.0, 56.0],
        [140.0, 56.0],
        1.0
    ));
}

#[test]
fn a_held_body_follows_the_pointer_and_pushes_what_it_meets() {
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    card(&mut w, 2, 600.0, 0.0);
    hold(&mut w, 1, 0.0, 0.0);
    for k in 1..=60 {
        hold(&mut w, 1, k as f64 * 20.0, 0.0);
        steps(&mut w, 1);
    }
    steps(&mut w, 2);
    assert!(
        (pos(&w, 1)[0] - 1_200.0).abs() < 1e-6,
        "the held card is at the pointer: {:?}",
        pos(&w, 1)
    );
    assert!(
        pos(&w, 2)[0] > 1_200.0 + 280.0 - 5.0,
        "the card in its way was pushed ahead: {:?}",
        pos(&w, 2)
    );
}

#[test]
fn a_resting_world_sleeps_and_costs_nothing() {
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    let mut out = Outbox::default();
    let n = settle(&mut w, 600, &mut out);
    assert!(n < 120, "a card at rest sleeps within a second: {n} steps");
    assert!(w.awake_rows().is_empty());
    assert_eq!(w.is_sleeping(1), Some(true));
}

#[test]
fn a_drag_wakes_only_what_it_touches() {
    let mut w = world();
    for r in 0..5u32 {
        for c in 0..5u32 {
            card(&mut w, 10 + r * 10 + c, c as f64 * 400.0, r as f64 * 250.0);
        }
    }
    card(&mut w, 1, -600.0, 500.0);
    let mut out = Outbox::default();
    settle(&mut w, 600, &mut out);
    assert!(w.at_rest());
    hold(&mut w, 1, -600.0, 500.0);
    let mut ever = std::collections::BTreeSet::new();
    for k in 1..=150 {
        hold(&mut w, 1, -600.0 + k as f64 * 12.0, 500.0);
        steps(&mut w, 1);
        ever.extend(w.awake_rows());
    }
    let middle: Vec<u32> = (0..5).map(|c| 30 + c).collect();
    assert!(
        ever.contains(&30),
        "the first card of the middle row was touched and woke"
    );
    for row in &ever {
        assert!(
            *row == 1 || middle.contains(row),
            "card {row} woke, though nothing touched it"
        );
    }
}

#[test]
fn a_release_keeps_the_drag_velocity_and_escape_returns_the_card() {
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    hold(&mut w, 1, 0.0, 0.0);
    for k in 1..=30 {
        hold(&mut w, 1, k as f64 * 20.0, 0.0);
        steps(&mut w, 1);
    }
    apply(
        &mut w,
        WorldCmd::Release {
            row: 1,
            vel: None,
            cancel: false,
        },
    );
    let v = w.vel(1).unwrap().lin[0];
    assert!((v - 2_400.0).abs() < 1.0, "thrown at the drag's speed: {v}");
    let mut out = Outbox::default();
    settle(&mut w, 2_000, &mut out);
    let x = pos(&w, 1)[0];
    assert!(x > 600.0 + 500.0 && x < 600.0 + 700.0, "{x}");

    let start = pos(&w, 1);
    hold(&mut w, 1, start[0], start[1]);
    for k in 1..=20 {
        hold(&mut w, 1, start[0], start[1] + k as f64 * 30.0);
        steps(&mut w, 1);
    }
    apply(
        &mut w,
        WorldCmd::Release {
            row: 1,
            vel: None,
            cancel: true,
        },
    );
    assert_eq!(pos(&w, 1), start);
    assert_eq!(w.vel(1).unwrap().lin, [0.0; 3]);
}

#[test]
fn a_stationary_drop_uses_the_final_target_even_before_the_next_physics_step() {
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    hold(&mut w, 1, 40.0, 10.0);
    steps(&mut w, 1);
    hold(&mut w, 1, 85.0, 24.0);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 1,
            vel: Some([0.0; 3]),
            cancel: false,
        },
    );
    steps(&mut w, 30);
    assert_eq!(pos(&w, 1), [85.0, 24.0, 0.0]);
    assert_eq!(w.vel(1).unwrap().lin, [0.0; 3]);
}

#[test]
fn a_pointer_that_stopped_drops_the_card_without_a_throw() {
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    hold(&mut w, 1, 0.0, 0.0);
    for k in 1..=10 {
        hold(&mut w, 1, k as f64 * 20.0, 0.0);
        steps(&mut w, 1);
    }
    steps(&mut w, 10);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 1,
            vel: None,
            cancel: false,
        },
    );
    assert_eq!(w.vel(1).unwrap().lin, [0.0; 3]);
}

#[test]
fn a_collider_grows_at_a_bounded_speed_and_shrinks_at_once() {
    use lince_dynamics::world::GROW_SPEED;
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    assert_eq!(w.collider_half(1), Some([140.0, 56.0]));
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [400.0, 300.0],
        },
    );
    let per_step = GROW_SPEED / 120.0;
    steps(&mut w, 1);
    assert_eq!(
        w.collider_half(1),
        Some([140.0 + per_step, 56.0 + per_step])
    );
    let n = (94.0 / per_step).ceil() as usize;
    steps(&mut w, n - 2);
    assert!(w.collider_half(1).unwrap()[1] < 150.0, "still growing");
    steps(&mut w, 1);
    assert_eq!(
        w.collider_half(1),
        Some([200.0, 150.0]),
        "grown after {n} steps"
    );
    let mut out = Outbox::default();
    assert!(settle(&mut w, 240, &mut out) < 240, "then it rests");
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [100.0, 50.0],
        },
    );
    steps(&mut w, 1);
    assert_eq!(w.collider_half(1), Some([50.0, 25.0]));
}

#[test]
fn a_card_that_grows_pushes_its_sleeping_neighbours_aside_without_landing_on_them() {
    let mut w = world();
    let mut p = BodySpec::card(0.0, 0.0, 280.0, 112.0);
    p.kind = BodyKind::Pinned;
    add(&mut w, 1, p);
    card(&mut w, 2, 281.0, 0.0);
    card(&mut w, 3, 0.0, 2_000.0);
    card(&mut w, 4, 281.0, 2_000.0);
    let mut out = Outbox::default();
    settle(&mut w, 600, &mut out);
    assert!(w.is_sleeping(2).unwrap() && w.is_sleeping(4).unwrap());
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [680.0, 112.0],
        },
    );
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 3,
            size: [680.0, 112.0],
        },
    );
    let mut deepest = 0.0f64;
    for _ in 0..240 {
        steps(&mut w, 1);
        for (a, b) in [(1, 2), (3, 4)] {
            let (pa, pb) = (pos(&w, a), pos(&w, b));
            let (ha, hb) = (w.collider_half(a).unwrap(), w.collider_half(b).unwrap());
            deepest = deepest.max(ha[0] + hb[0] - (pb[0] - pa[0]).abs());
        }
    }
    let most = if cfg!(feature = "plane") { 4.0 } else { 16.0 };
    assert!(
        deepest < most,
        "the growing card never lands on its neighbour (deepest overlap {deepest:.2})"
    );
    assert_eq!(pos(&w, 1), [0.0, 0.0, 0.0], "pinned: it did not move");
    assert!(
        pos(&w, 2)[0] >= 340.0 + 140.0 - 1.0,
        "pushed by the pinned card: {:?}",
        pos(&w, 2)
    );
    assert!(
        pos(&w, 4)[0] - pos(&w, 3)[0] >= 480.0 - 1.0,
        "pushed by the free card: {:?} {:?}",
        pos(&w, 3),
        pos(&w, 4)
    );
    assert!(settle(&mut w, 600, &mut out) < 600, "then they rest");
}

#[test]
fn a_pinned_card_stops_what_hits_it_and_never_moves() {
    let mut w = world();
    let mut p = BodySpec::card(500.0, 0.0, 280.0, 112.0);
    p.kind = BodyKind::Pinned;
    add(&mut w, 1, p);
    card(&mut w, 2, 0.0, 0.0);
    apply(
        &mut w,
        WorldCmd::Hold {
            row: 2,
            target: Pose::flat(0.0, 0.0),
        },
    );
    hold(&mut w, 2, 20.0, 0.0);
    steps(&mut w, 1);
    hold(&mut w, 2, 40.0, 0.0);
    steps(&mut w, 1);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 2,
            vel: Some([2_000.0, 0.0, 0.0]),
            cancel: false,
        },
    );
    steps(&mut w, 240);
    assert_eq!(pos(&w, 1), [500.0, 0.0, 0.0]);
    assert!(
        pos(&w, 2)[0] <= 500.0 - 280.0 + 2.0,
        "stopped by the pinned card: {:?}",
        pos(&w, 2)
    );
}

#[test]
fn removing_a_body_leaves_the_others_alone() {
    let mut w = world();
    card(&mut w, 1, 0.0, 0.0);
    card(&mut w, 2, 200.0, 0.0);
    steps(&mut w, 5);
    apply(&mut w, WorldCmd::RemoveBody { row: 1 });
    assert!(!w.contains(1));
    let mut poses = Vec::new();
    w.drain_changed(&mut poses);
    assert!(
        poses.iter().all(|e| e.0 != 1),
        "a removed row is never published"
    );
    steps(&mut w, 60);
    assert!(w.contains(2));
}

#[test]
fn a_push_through_sleeping_cards_wakes_them_instead_of_crushing_and_throwing_one() {
    let mut w = world();
    for i in 0..8u32 {
        card(&mut w, 10 + i, f64::from(i) * 281.0, 0.0);
        card(&mut w, 20 + i, f64::from(i) * 281.0 + 140.0, 113.0);
    }
    let mut out = Outbox::default();
    settle(&mut w, 600, &mut out);
    assert!(w.is_sleeping(13).unwrap());
    card(&mut w, 1, -600.0, 56.0);
    hold(&mut w, 1, -600.0, 56.0);
    let mut top = 0.0f32;
    for k in 1..=240 {
        hold(&mut w, 1, -600.0 + f64::from(k) * 5.0, 56.0);
        steps(&mut w, 1);
        for r in (10..18).chain(20..28) {
            let v = w.vel(r).unwrap().lin;
            top = top.max(v[0].hypot(v[1]));
        }
    }
    assert!(top < 1_500.0, "a pushed card reached {top:.0} units/s");
    assert!(
        pos(&w, 17)[0] > 7.0 * 281.0 + 50.0,
        "the push reached the end of the row: {:?}",
        pos(&w, 17)
    );
}
