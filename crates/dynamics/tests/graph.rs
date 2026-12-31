mod common;

use common::*;
use lince_dynamics::{
    AreaSpec, BodyChange, BodyKind, BodySpec, GraphLayout, Outbox, Pose, RecordSet, World,
    WorldCmd, body_flags,
};
use std::sync::Arc;

fn layout_area(w: &mut World) {
    let mut a = AreaSpec::rect([0.0, 0.0], [5_000.0, 5_000.0]);
    a.graph = Some(GraphLayout::default());
    area(w, 1, a);
}

fn links(w: &mut World, l: &[(u32, u32)]) {
    apply(
        w,
        WorldCmd::SetLinks {
            links: l.to_vec().into(),
        },
    );
}

fn cool(w: &mut World) -> usize {
    let mut n = 0;
    while w.heat(1).unwrap() > 0.0 && n < 3_000 {
        steps(w, 1);
        n += 1;
    }
    n
}

fn orbit_world(reach: f64) -> World {
    let mut w = world();
    let mut a = AreaSpec::rect([0.; 2], [5_000.; 2]);
    let mut layout = GraphLayout {
        orbit: Some(Default::default()),
        ..Default::default()
    };
    layout.orbit.as_mut().unwrap().wake_reach = reach;
    a.graph = Some(layout);
    a.own_cards_only = true;
    area(&mut w, 1, a);
    for row in 0..100 {
        let x = f64::from(row % 10) * 110. - 495.;
        let y = f64::from(row / 10) * 110. - 495.;
        let mut body = BodySpec::card(x, y, 11., 11.);
        body.source = Some(1);
        add(&mut w, row, body);
    }
    add(&mut w, 100, BodySpec::card(800., 800., 11., 11.));
    links(&mut w, &[(0, 89), (89, 0)]);
    w.settle_commands();
    apply(&mut w, WorldCmd::Settle);
    w
}

#[test]
fn orbit_reordering_the_same_directed_links_does_not_wake_the_graph() {
    let mut w = orbit_world(100.);
    let before = w.restarts();
    let p = pos(&w, 89);
    links(&mut w, &[(89, 0), (0, 89)]);
    steps(&mut w, 2);
    assert_eq!(w.restarts(), before);
    assert_eq!(w.heat(1), Some(0.));
    assert_eq!(pos(&w, 89), p);
}

#[test]
fn orbit_page_settles_over_625_ms_and_does_not_accelerate_other_bodies() {
    let mut w = orbit_world(100.);
    let before = pos(&w, 89);
    apply(&mut w, WorldCmd::RemoveBody { row: 3 });
    apply(
        &mut w,
        WorldCmd::OrbitPage {
            area: 1,
            added: 0,
            duration_ms: 625,
        },
    );
    assert_eq!(pos(&w, 89), before);
    steps(&mut w, 1);
    let first = pos(&w, 89);
    steps(&mut w, 73);
    assert!(w.heat(1).unwrap() > 0.);
    steps(&mut w, 1);
    assert_eq!(w.heat(1), Some(0.));
    assert!(dist2(before, pos(&w, 89)) > dist2(before, first) + 1.);
    assert_eq!(pos(&w, 100), [800., 800., 0.]);

    apply(
        &mut w,
        WorldCmd::OrbitPage {
            area: 1,
            added: 1,
            duration_ms: 0,
        },
    );
    steps(&mut w, 1);
    assert_eq!(w.heat(1), Some(0.));
}

#[test]
fn orbit_drag_can_interrupt_a_page_without_moving_the_grabbed_record_away() {
    let mut w = orbit_world(100.);
    apply(
        &mut w,
        WorldCmd::OrbitPage {
            area: 1,
            added: 1,
            duration_ms: 625,
        },
    );
    steps(&mut w, 17);
    let p = pos(&w, 89);
    hold(&mut w, 89, p[0], p[1]);
    steps(&mut w, 5);
    assert!(dist2(pos(&w, 89), p) < 0.01);
}

#[test]
fn orbit_drag_wakes_every_record_and_cools_at_the_web_rate() {
    let mut w = orbit_world(100.);
    let far = pos(&w, 99);
    for i in 1..=36 {
        hold(&mut w, 0, -495. + 5. * f64::from(i), -495.);
        steps(&mut w, 2);
    }
    let (_, heat, count) = w.heats().next().unwrap();
    assert_eq!(count, 100);
    assert!((heat - 0.2 * (1. - 0.92_f64.powi(36))).abs() < 1e-12);
    assert!(dist2(far, pos(&w, 99)) > 1.);
    assert_eq!(pos(&w, 100), [800., 800., 0.]);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 0,
            vel: None,
            cancel: false,
        },
    );
    assert_eq!(cool(&mut w), 126);
    settle(&mut w, 240, &mut Outbox::default());
    assert!(w.at_rest());
    assert!(w.awake_rows().is_empty());
    assert_eq!(w.extra_damping(99), Some(0.));
}

#[test]
fn orbit_reduced_reach_keeps_neighbours_and_direct_links_awake() {
    let mut w = orbit_world(0.);
    let far = pos(&w, 99);
    let linked = pos(&w, 89);
    let near = pos(&w, 1);
    hold(&mut w, 0, -500., -510.);
    steps(&mut w, 10);
    assert_eq!(w.heats().next().unwrap().2, 9);
    assert_eq!(pos(&w, 99), far);
    assert_ne!(pos(&w, 89), linked);
    assert_ne!(pos(&w, 1), near);
}

#[test]
fn linked_cards_end_closer_than_unlinked_ones_and_never_overlap() {
    let mut w = world();
    layout_area(&mut w);
    card(&mut w, 1, -900.0, 0.0);
    card(&mut w, 2, 900.0, 300.0);
    card(&mut w, 3, 0.0, -800.0);
    links(&mut w, &[(1, 2)]);
    let mut out = Outbox::default();
    settle(&mut w, 4_000, &mut out);
    assert!(w.at_rest());
    let (a, b, c) = (pos(&w, 1), pos(&w, 2), pos(&w, 3));
    assert!(
        dist2(a, b) < dist2(a, c) && dist2(a, b) < dist2(b, c),
        "{a:?} {b:?} {c:?}"
    );
    for (p, q) in [(a, b), (a, c), (b, c)] {
        assert!(
            !overlap(p, q, [140.0, 56.0], [140.0, 56.0], 0.0),
            "cards overlap: {p:?} {q:?}"
        );
    }
}

#[test]
fn the_layout_cools_in_about_ten_seconds_and_then_the_world_rests() {
    let mut w = world();
    layout_area(&mut w);
    for i in 0..20u32 {
        card(
            &mut w,
            i,
            (i % 5) as f64 * 350.0 - 700.0,
            (i / 5) as f64 * 200.0 - 400.0,
        );
    }
    links(&mut w, &(0..19u32).map(|i| (i, i + 1)).collect::<Vec<_>>());
    steps(&mut w, 1);
    assert_eq!(
        w.heat(1),
        Some(1.0 * (-0.48f64 / 120.0).exp()),
        "warm from the start: members joined"
    );
    let n = cool(&mut w);
    assert!(
        (n as f64 / 120.0 - 9.59).abs() < 0.05,
        "cooled after {} s",
        n as f64 / 120.0
    );
    let mut out = Outbox::default();
    let more = settle(&mut w, 600, &mut out);
    assert!(
        more < 240,
        "at rest within two seconds of cooling: {more} steps"
    );
    let before = w.tick();
    assert!(w.awake_rows().is_empty());
    assert_eq!(w.tick(), before);
}

#[test]
fn every_cause_of_r49_restarts_the_layout_and_others_do_not() {
    let mut w = world();
    layout_area(&mut w);
    let mut s = BodySpec::card(0.0, 0.0, 280.0, 112.0);
    s.record = Some(5);
    add(&mut w, 1, s);
    card(&mut w, 2, 600.0, 0.0);
    card(&mut w, 3, -600.0, 0.0);
    steps(&mut w, 1);
    let cold = |w: &mut World| {
        cool(w);
        assert_eq!(w.heat(1), Some(0.0));
    };
    let causes: Vec<(&str, WorldCmd)> = vec![
        (
            "a link appears",
            WorldCmd::SetLinks {
                links: vec![(1, 2)].into(),
            },
        ),
        (
            "a link disappears",
            WorldCmd::SetLinks {
                links: vec![].into(),
            },
        ),
        (
            "a card moved by the user",
            WorldCmd::Move {
                row: 2,
                pose: Pose::flat(900.0, 100.0),
            },
        ),
        (
            "a card resized",
            WorldCmd::Resize {
                row: 3,
                size: [400.0, 200.0],
            },
        ),
        (
            "a card's Record changes",
            WorldCmd::SetBody {
                row: 1,
                change: BodyChange::Record(Some(6)),
            },
        ),
        (
            "a card joins",
            WorldCmd::AddBody {
                row: 4,
                spec: BodySpec::card(0.0, 900.0, 280.0, 112.0),
            },
        ),
        ("a card leaves", WorldCmd::RemoveBody { row: 4 }),
        (
            "a card is held",
            WorldCmd::Hold {
                row: 3,
                target: Pose::flat(-700.0, 0.0),
            },
        ),
        (
            "the held card is released",
            WorldCmd::Release {
                row: 3,
                vel: Some([0.0; 3]),
                cancel: false,
            },
        ),
    ];
    for (why, cmd) in causes {
        cold(&mut w);
        apply(&mut w, cmd);
        steps(&mut w, 1);
        assert!(w.heat(1).unwrap() > 0.95, "{why}: heat {:?}", w.heat(1));
    }
    for (why, f) in [("a setting changes", 0), ("the Area moves", 1)] {
        cold(&mut w);
        let mut a = AreaSpec::rect([0.0, 0.0], [5_000.0, 5_000.0]);
        a.graph = Some(GraphLayout::default());
        if f == 0 {
            a.graph = Some(GraphLayout {
                repulsion: 4_000.0,
                ..GraphLayout::default()
            });
        } else {
            a.centre = [50.0, 0.0];
        }
        area(&mut w, 1, a);
        steps(&mut w, 1);
        assert!(w.heat(1).unwrap() > 0.99, "{why}");
    }
    cold(&mut w);
    area(&mut w, 9, AreaSpec::rect([20_000.0, 0.0], [10.0, 10.0]));
    steps(&mut w, 1);
    assert_eq!(w.heat(1), Some(0.0));
}

#[test]
fn held_and_pinned_cards_give_forces_and_receive_none() {
    let mut w = world();
    layout_area(&mut w);
    let mut p = BodySpec::card(0.0, 0.0, 280.0, 112.0);
    p.kind = BodyKind::Pinned;
    add(&mut w, 1, p);
    card(&mut w, 2, 340.0, 0.0);
    card(&mut w, 3, -2_000.0, 0.0);
    apply(
        &mut w,
        WorldCmd::Hold {
            row: 3,
            target: Pose::flat(-2_000.0, 0.0),
        },
    );
    steps(&mut w, 300);
    assert_eq!(pos(&w, 1), [0.0, 0.0, 0.0], "pinned: fixed");
    assert_eq!(
        pos(&w, 3),
        [-2_000.0, 0.0, 0.0],
        "held: exactly where the pointer holds it"
    );
    assert!(
        pos(&w, 2)[0] > 340.0 + 50.0,
        "the free card was pushed away by the pinned one: {:?}",
        pos(&w, 2)
    );
}

#[test]
fn opening_a_card_keeps_the_gap_to_its_linked_neighbour() {
    let mut w = world();
    layout_area(&mut w);
    card(&mut w, 1, -300.0, 0.0);
    card(&mut w, 2, 300.0, 0.0);
    links(&mut w, &[(1, 2)]);
    let mut out = Outbox::default();
    settle(&mut w, 4_000, &mut out);
    let gap = |w: &World, wa: f64| (pos(w, 2)[0] - pos(w, 1)[0]).abs() - wa / 2.0 - 140.0;
    let before = gap(&w, 280.0);
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [680.0, 112.0],
        },
    );
    settle(&mut w, 4_000, &mut out);
    let after = gap(&w, 680.0);
    assert!(
        before > 0.0 && (after - before).abs() < 0.25 * before,
        "edge gap {before:.1} → {after:.1}: distances are between edges (R25)"
    );
}

#[test]
fn who_takes_part_in_a_layout() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [5_000.0, 5_000.0]);
    a.graph = Some(GraphLayout::default());
    a.selector = Some(Arc::new(RecordSet::from_query_order([1, 2, 3, 4, 5])));
    a.source_group = Some(9);
    area(&mut w, 1, a);
    let mk = |rec: Option<u64>, group: Option<u32>, flags: u32| {
        let mut s = BodySpec::card(0.0, 0.0, 100.0, 50.0);
        s.record = rec;
        s.group = group;
        s.flags = flags;
        s
    };
    let specs = [
        (10, mk(Some(1), None, 0)),
        (11, mk(Some(99), None, 0)),
        (12, mk(Some(2), Some(9), 0)),
        (13, mk(Some(3), None, body_flags::NOT_IN_LAYOUT)),
        (14, mk(Some(4), None, body_flags::AREA_EXEMPT)),
        (15, mk(Some(5), Some(3), 0)),
    ];
    for (i, (row, s)) in specs.into_iter().enumerate() {
        let mut s = s;
        s.pose = Pose::flat(i as f64 * 300.0, 0.0);
        add(&mut w, row, s);
    }
    steps(&mut w, 1);
    assert_eq!(w.graph_members(1), Some(&[10u32, 15][..]));
    let mut a = AreaSpec::rect([0.0, 0.0], [5_000.0, 5_000.0]);
    a.graph = Some(GraphLayout::default());
    a.own_cards_only = true;
    area(&mut w, 1, a);
    let mut own = BodySpec::card(2_000.0, 0.0, 100.0, 50.0);
    own.source = Some(1);
    add(&mut w, 20, own);
    steps(&mut w, 1);
    assert_eq!(w.graph_members(1), Some(&[20u32][..]));
}

#[test]
fn restarts_are_counted_by_cause_and_the_same_size_is_no_change() {
    use lince_dynamics::Restart;
    let mut w = world();
    layout_area(&mut w);
    card(&mut w, 1, 0.0, 0.0);
    card(&mut w, 2, 600.0, 0.0);
    steps(&mut w, 1);
    cool(&mut w);
    let before = w.restarts();
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [280.0, 112.0],
        },
    );
    steps(&mut w, 1);
    assert_eq!(w.heat(1), Some(0.0), "the same size restarts nothing");
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [280.0, 160.0],
        },
    );
    let after = w.restarts();
    assert_eq!(
        after[Restart::Size as usize] - before[Restart::Size as usize],
        1
    );
    assert_eq!(
        after.iter().sum::<u64>() - before.iter().sum::<u64>(),
        1,
        "one restart, by size"
    );
    assert_eq!(w.heat(1), Some(1.0));
}

#[test]
fn a_local_cause_warms_only_the_cards_around_it_and_a_global_one_all() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [100_000.0, 100_000.0]);
    a.graph = Some(GraphLayout::default());
    area(&mut w, 1, a);
    for i in 0..5u32 {
        card(&mut w, 1 + i, f64::from(i) * 400.0, 0.0);
        card(&mut w, 11 + i, 30_000.0 + f64::from(i) * 400.0, 0.0);
    }
    let mut out = Outbox::default();
    steps(&mut w, 1);
    assert_eq!(
        w.heats().next().map(|h| h.2),
        Some(10),
        "the first members warm all"
    );
    settle(&mut w, 4_000, &mut out);
    assert!(w.at_rest());
    let far: Vec<[f64; 3]> = (11..16).map(|r| pos(&w, r)).collect();
    let near: Vec<[f64; 3]> = (1..6).map(|r| pos(&w, r)).collect();
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 3,
            size: [280.0, 240.0],
        },
    );
    let (_, max, warm) = w.heats().next().expect("the layout");
    assert_eq!(max, 1.0);
    assert!(
        (2..=5).contains(&warm),
        "only cards around card 3 ({warm} warm)"
    );
    steps(&mut w, 240);
    assert_eq!(
        (11..16).map(|r| pos(&w, r)).collect::<Vec<_>>(),
        far,
        "the far row did not move"
    );
    assert!(
        (1..6).zip(&near).any(|(r, p)| pos(&w, r) != *p),
        "the near row made room"
    );
    settle(&mut w, 4_000, &mut out);
    apply(
        &mut w,
        WorldCmd::Hold {
            row: 13,
            target: Pose::flat(far[2][0] + 50.0, far[2][1]),
        },
    );
    apply(
        &mut w,
        WorldCmd::Release {
            row: 13,
            vel: Some([0.0; 3]),
            cancel: false,
        },
    );
    assert_eq!(w.heat(1), Some(1.0));
    steps(&mut w, 125);
    assert_eq!(w.heat(1), Some(0.0), "gone within a second");
    settle(&mut w, 4_000, &mut out);
    links(&mut w, &[(1, 11)]);
    steps(&mut w, 1);
    assert_eq!(w.heats().next().map(|h| h.2), Some(10));
}

fn overlapping(w: &World, rows: &[u32], slop: f64) -> Vec<(u32, u32, f64)> {
    let mut v = Vec::new();
    for (i, &a) in rows.iter().enumerate() {
        for &b in &rows[i + 1..] {
            let (pa, pb) = (pos(w, a), pos(w, b));
            let (ha, hb) = (w.collider_half(a).unwrap(), w.collider_half(b).unwrap());
            let (ox, oy) = (
                ha[0] + hb[0] - (pa[0] - pb[0]).abs(),
                ha[1] + hb[1] - (pa[1] - pb[1]).abs(),
            );
            if ox > slop && oy > slop {
                v.push((a, b, ox.min(oy)));
            }
        }
    }
    v
}

fn speed(w: &World, row: u32) -> f64 {
    let v = w.vel(row).unwrap().lin;
    f64::from(v[0]).hypot(f64::from(v[1]))
}

#[test]
fn an_opened_cards_neighbours_make_room_and_return_when_it_closes() {
    let mut w = world();
    layout_area(&mut w);
    card(&mut w, 1, 0.0, 0.0);
    card(&mut w, 2, 450.0, 0.0);
    card(&mut w, 3, -450.0, 0.0);
    card(&mut w, 4, 0.0, 250.0);
    card(&mut w, 5, 0.0, -250.0);
    links(&mut w, &[(1, 2), (1, 3), (1, 4), (1, 5)]);
    let rows = [1, 2, 3, 4, 5];
    let mut out = Outbox::default();
    settle(&mut w, 4_000, &mut out);
    assert!(w.at_rest());
    let rest: Vec<[f64; 3]> = rows.iter().map(|&r| pos(&w, r)).collect();
    let gap = |w: &World, r: u32| {
        let (a, b) = (pos(w, 1), pos(w, r));
        let (ha, hb) = (w.collider_half(1).unwrap(), w.collider_half(r).unwrap());
        ((a[0] - b[0]).abs() - ha[0] - hb[0]).max((a[1] - b[1]).abs() - ha[1] - hb[1])
    };
    let before: Vec<f64> = rows[1..].iter().map(|&r| gap(&w, r)).collect();
    assert!(
        before.iter().all(|&g| g > 20.0),
        "spaced at rest: {before:?}"
    );

    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [680.0, 400.0],
        },
    );
    let mut deepest = 0.0f64;
    let mut n = 0;
    while !w.at_rest() && n < 4_000 {
        steps(&mut w, 1);
        deepest = overlapping(&w, &rows, 0.0)
            .iter()
            .fold(deepest, |m, e| m.max(e.2));
        n += 1;
    }
    assert!(
        w.at_rest() && (n as f64) < 3.5 * 120.0,
        "the opened card's neighbours rest within 3.5 s ({n} steps)"
    );
    assert!(
        deepest < 6.0,
        "no card lands on another while it opens (deepest {deepest:.1})"
    );
    let opened: Vec<f64> = rows[1..].iter().map(|&r| gap(&w, r)).collect();
    for (k, (&b, &o)) in before.iter().zip(&opened).enumerate() {
        assert!(
            o > 0.5 * b,
            "neighbour {} made room: edge gap {b:.1} → {o:.1}",
            rows[k + 1]
        );
    }
    assert!(
        overlapping(&w, &rows, 0.5).is_empty(),
        "nothing overlaps at rest"
    );

    apply(
        &mut w,
        WorldCmd::Resize {
            row: 1,
            size: [280.0, 112.0],
        },
    );
    settle(&mut w, 4_000, &mut out);
    assert!(w.at_rest());
    assert!(
        overlapping(&w, &rows, 0.5).is_empty(),
        "nothing overlaps after closing"
    );
    for (k, &r) in rows.iter().enumerate() {
        let d = dist2(pos(&w, r), rest[k]);
        assert!(d < 80.0, "card {r} came back near its place: {d:.1} away");
    }
}

#[test]
fn the_layout_never_drives_a_card_past_the_speed_cap_and_a_throw_is_not_limited() {
    use lince_dynamics::world::{LAYOUT_MAX_ACC, LAYOUT_MAX_SPEED};
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [100_000.0, 100_000.0]);
    a.graph = Some(GraphLayout::default());
    area(&mut w, 1, a);
    card(&mut w, 1, -6_000.0, 0.0);
    card(&mut w, 2, 6_000.0, 0.0);
    card(&mut w, 3, 0.0, 9_000.0);
    links(&mut w, &[(1, 2)]);
    steps(&mut w, 1);
    assert!(
        speed(&w, 1) <= LAYOUT_MAX_ACC / 120.0 + 1e-6,
        "eased in, not kicked: {}",
        speed(&w, 1)
    );
    let mut top = 0.0f64;
    for _ in 0..600 {
        steps(&mut w, 1);
        top = (1..=3).map(|r| speed(&w, r)).fold(top, f64::max);
    }
    assert!(
        top <= LAYOUT_MAX_SPEED + 1e-6,
        "layout-driven speed {top:.1} above the cap"
    );
    assert!(
        top > 0.9 * LAYOUT_MAX_SPEED,
        "the far cards do travel at about the cap: {top:.1}"
    );
    let p = pos(&w, 3);
    hold(&mut w, 3, p[0], p[1]);
    steps(&mut w, 1);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 3,
            vel: Some([3_000.0, 0.0, 0.0]),
            cancel: false,
        },
    );
    steps(&mut w, 1);
    let s = speed(&w, 3);
    assert!(s > 2_800.0, "the throw is the user's: {s:.1}");
}

#[test]
#[cfg_attr(
    not(feature = "plane"),
    ignore = "rapier parts overlapping cards through velocity, not split impulse: about 110 units/s after one step"
)]
fn cards_dropped_on_each_other_are_parted_without_being_flung() {
    use lince_dynamics::world::{LAYOUT_MAX_ACC, LAYOUT_MAX_SPEED};
    let mut w = world();
    layout_area(&mut w);
    card(&mut w, 1, 0.0, 0.0);
    card(&mut w, 2, 12.0, 5.0);
    card(&mut w, 3, -8.0, 9.0);
    let rows = [1, 2, 3];
    steps(&mut w, 1);
    let first = rows.iter().map(|&r| speed(&w, r)).fold(0.0, f64::max);
    assert!(
        first <= LAYOUT_MAX_ACC / 120.0 + 1e-6,
        "not at once: {first:.1} units/s after one step"
    );
    let mut top = 0.0f64;
    let mut out = Outbox::default();
    for _ in 0..4_000 {
        if w.at_rest() {
            break;
        }
        w.step(&mut out);
        top = rows.iter().map(|&r| speed(&w, r)).fold(top, f64::max);
    }
    assert!(
        top <= LAYOUT_MAX_SPEED + 1e-6,
        "parted at most at the cap: {top:.1}"
    );
    assert!(
        w.at_rest() && overlapping(&w, &rows, 0.5).is_empty(),
        "parted and at rest"
    );
}

#[test]
fn a_drags_neighbours_brake_as_its_warmth_fades_and_rest_within_two_seconds() {
    let mut w = world();
    layout_area(&mut w);
    for i in 0..25u32 {
        card(
            &mut w,
            i,
            f64::from(i % 5) * 340.0 - 680.0,
            f64::from(i / 5) * 160.0 - 320.0,
        );
    }
    links(&mut w, &(0..24u32).map(|i| (i, i + 1)).collect::<Vec<_>>());
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    let p = pos(&w, 12);
    for k in 0..=120 {
        hold(
            &mut w,
            12,
            p[0] + 5.0 * f64::from(k),
            p[1] + 2.0 * f64::from(k),
        );
        steps(&mut w, 1);
    }
    steps(&mut w, 4);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 12,
            vel: None,
            cancel: false,
        },
    );
    let neighbours: Vec<u32> = (0..25u32).filter(|&r| r != 12).collect();
    steps(&mut w, 60);
    let rising = neighbours
        .iter()
        .filter(|&&r| w.extra_damping(r).unwrap() > 8.0)
        .count();
    assert!(
        rising > 0,
        "half a second after the release the warm neighbours brake harder"
    );
    let n = settle(&mut w, 600, &mut out) + 60;
    assert!(
        w.at_rest() && (n as f64) < 2.0 * 120.0,
        "at rest {:.2} s after the release",
        n as f64 / 120.0
    );
    assert!(
        neighbours.iter().all(|&r| w.extra_damping(r) == Some(0.0)),
        "asleep: the world's damping again"
    );
}

#[test]
fn a_card_held_where_it_lies_stirs_its_neighbours_little_and_they_rest_clear() {
    let mut w = world();
    layout_area(&mut w);
    let mut rows = Vec::new();
    for i in 0..36u32 {
        card(
            &mut w,
            i,
            f64::from(i % 6) * 420.0 - 1_050.0,
            f64::from(i / 6) * 260.0 - 650.0,
        );
        rows.push(i);
    }
    links(&mut w, &(0..35u32).map(|i| (i, i + 1)).collect::<Vec<_>>());
    let mut out = Outbox::default();
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    let before: Vec<[f64; 3]> = rows.iter().map(|&r| pos(&w, r)).collect();
    let p = pos(&w, 14);
    hold(&mut w, 14, p[0], p[1]);
    steps(&mut w, 60);
    apply(
        &mut w,
        WorldCmd::Release {
            row: 14,
            vel: Some([0.0; 3]),
            cancel: false,
        },
    );
    let n = settle(&mut w, 1_200, &mut out);
    assert!(
        w.at_rest() && n < 2 * 120,
        "at rest {:.2} s after the release",
        n as f64 / 120.0
    );
    let moved = rows
        .iter()
        .zip(&before)
        .map(|(&r, b)| dist2(pos(&w, r), *b))
        .fold(0.0f64, f64::max);
    assert!(
        moved < 80.0,
        "a card held where it lay stirs its neighbours little (moved up to {moved:.1})"
    );
    assert!(overlapping(&w, &rows, 0.5).is_empty());
}
