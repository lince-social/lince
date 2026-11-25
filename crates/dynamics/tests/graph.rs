//! The relation view's graph layout through a world (`04c` C13, `05g` §6, R24–R27, R49).

mod common;

use common::*;
use lince_dynamics::{AreaSpec, BodyChange, BodyKind, BodySpec, GraphLayout, Outbox, Pose, RecordSet, World, WorldCmd, body_flags};
use std::sync::Arc;

fn layout_area(w: &mut World) {
    let mut a = AreaSpec::rect([0.0, 0.0], [5_000.0, 5_000.0]);
    a.graph = Some(GraphLayout::default());
    area(w, 1, a);
}

fn links(w: &mut World, l: &[(u32, u32)]) {
    apply(w, WorldCmd::SetLinks { links: l.to_vec().into() });
}

fn cool(w: &mut World) -> usize {
    let mut n = 0;
    while w.heat(1).unwrap() > 0.0 && n < 3_000 {
        steps(w, 1);
        n += 1;
    }
    n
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
    assert!(dist2(a, b) < dist2(a, c) && dist2(a, b) < dist2(b, c), "{a:?} {b:?} {c:?}");
    for (p, q) in [(a, b), (a, c), (b, c)] {
        assert!(!overlap(p, q, [140.0, 56.0], [140.0, 56.0], 0.0), "cards overlap: {p:?} {q:?}");
    }
}

#[test]
fn the_layout_cools_in_about_ten_seconds_and_then_the_world_rests() {
    let mut w = world();
    layout_area(&mut w);
    for i in 0..20u32 {
        card(&mut w, i, (i % 5) as f64 * 350.0 - 700.0, (i / 5) as f64 * 200.0 - 400.0);
    }
    links(&mut w, &(0..19u32).map(|i| (i, i + 1)).collect::<Vec<_>>());
    steps(&mut w, 1);
    assert_eq!(w.heat(1), Some(1.0 * (-0.48f64 / 120.0).exp()), "warm from the start: members joined");
    let n = cool(&mut w);
    assert!((n as f64 / 120.0 - 9.59).abs() < 0.05, "cooled after {} s", n as f64 / 120.0);
    let mut out = Outbox::default();
    let more = settle(&mut w, 600, &mut out);
    assert!(more < 240, "at rest within two seconds of cooling: {more} steps");
    let before = w.tick();
    // A rested world does nothing: no awake body.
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
        ("a link appears", WorldCmd::SetLinks { links: vec![(1, 2)].into() }),
        ("a link disappears", WorldCmd::SetLinks { links: vec![].into() }),
        ("a card moved by the user", WorldCmd::Move { row: 2, pose: Pose::flat(900.0, 100.0) }),
        ("a card resized", WorldCmd::Resize { row: 3, size: [400.0, 200.0] }),
        ("a card's Record changes", WorldCmd::SetBody { row: 1, change: BodyChange::Record(Some(6)) }),
        ("a card joins", WorldCmd::AddBody { row: 4, spec: BodySpec::card(0.0, 900.0, 280.0, 112.0) }),
        ("a card leaves", WorldCmd::RemoveBody { row: 4 }),
        ("a card is held", WorldCmd::Hold { row: 3, target: Pose::flat(-700.0, 0.0) }),
        ("the held card is released", WorldCmd::Release { row: 3, vel: Some([0.0; 3]), cancel: false }),
    ];
    for (why, cmd) in causes {
        cold(&mut w);
        apply(&mut w, cmd);
        steps(&mut w, 1);
        // A drag's warmth fades within a second (D-38): 0.96 after one step.
        assert!(w.heat(1).unwrap() > 0.95, "{why}: heat {:?}", w.heat(1));
    }
    // A setting changes; the Area moves.
    for (why, f) in [("a setting changes", 0), ("the Area moves", 1)] {
        cold(&mut w);
        let mut a = AreaSpec::rect([0.0, 0.0], [5_000.0, 5_000.0]);
        a.graph = Some(GraphLayout::default());
        if f == 0 {
            a.graph = Some(GraphLayout { repulsion: 4_000.0, ..GraphLayout::default() });
        } else {
            a.centre = [50.0, 0.0];
        }
        area(&mut w, 1, a);
        steps(&mut w, 1);
        assert!(w.heat(1).unwrap() > 0.99, "{why}");
    }
    // An unrelated Area appearing elsewhere changes no member: the layout stays cold.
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
    apply(&mut w, WorldCmd::Hold { row: 3, target: Pose::flat(-2_000.0, 0.0) });
    steps(&mut w, 300);
    assert_eq!(pos(&w, 1), [0.0, 0.0, 0.0], "pinned: fixed");
    assert_eq!(pos(&w, 3), [-2_000.0, 0.0, 0.0], "held: exactly where the pointer holds it");
    assert!(pos(&w, 2)[0] > 340.0 + 50.0, "the free card was pushed away by the pinned one: {:?}", pos(&w, 2));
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
    // Card 1 opens: 280 → 680 wide.
    apply(&mut w, WorldCmd::Resize { row: 1, size: [680.0, 112.0] });
    settle(&mut w, 4_000, &mut out);
    let after = gap(&w, 680.0);
    assert!(before > 0.0 && (after - before).abs() < 0.25 * before, "edge gap {before:.1} → {after:.1}: distances are between edges (R25)");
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
        (10, mk(Some(1), None, 0)),                       // matches
        (11, mk(Some(99), None, 0)),                      // not in the filter
        (12, mk(Some(2), Some(9), 0)),                    // the source's group
        (13, mk(Some(3), None, body_flags::NOT_IN_LAYOUT)), // a room member fixed in place
        (14, mk(Some(4), None, body_flags::AREA_EXEMPT)), // temporary
        (15, mk(Some(5), Some(3), 0)),                    // another group: fine
    ];
    for (i, (row, s)) in specs.into_iter().enumerate() {
        let mut s = s;
        s.pose = Pose::flat(i as f64 * 300.0, 0.0);
        add(&mut w, row, s);
    }
    steps(&mut w, 1);
    assert_eq!(w.graph_members(1), Some(&[10u32, 15][..]));
    // Only its own cards when the Area has a Protein.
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
    apply(&mut w, WorldCmd::Resize { row: 1, size: [280.0, 112.0] });
    steps(&mut w, 1);
    assert_eq!(w.heat(1), Some(0.0), "the same size restarts nothing");
    apply(&mut w, WorldCmd::Resize { row: 1, size: [280.0, 160.0] });
    let after = w.restarts();
    assert_eq!(after[Restart::Size as usize] - before[Restart::Size as usize], 1);
    assert_eq!(after.iter().sum::<u64>() - before.iter().sum::<u64>(), 1, "one restart, by size");
    assert_eq!(w.heat(1), Some(1.0));
}

#[test]
fn a_local_cause_warms_only_the_cards_around_it_and_a_global_one_all() {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [100_000.0, 100_000.0]);
    a.graph = Some(GraphLayout::default());
    area(&mut w, 1, a);
    // Two rows of five cards, 30,000 units apart.
    for i in 0..5u32 {
        card(&mut w, 1 + i, f64::from(i) * 400.0, 0.0);
        card(&mut w, 11 + i, 30_000.0 + f64::from(i) * 400.0, 0.0);
    }
    let mut out = Outbox::default();
    steps(&mut w, 1);
    assert_eq!(w.heats().next().map(|h| h.2), Some(10), "the first members warm all");
    settle(&mut w, 4_000, &mut out);
    assert!(w.at_rest());
    let far: Vec<[f64; 3]> = (11..16).map(|r| pos(&w, r)).collect();
    let near: Vec<[f64; 3]> = (1..6).map(|r| pos(&w, r)).collect();
    // Card 3 grows: its own row warms; the far row stays cold, asleep, where it was.
    apply(&mut w, WorldCmd::Resize { row: 3, size: [280.0, 240.0] });
    let (_, max, warm) = w.heats().next().expect("the layout");
    assert_eq!(max, 1.0);
    assert!((2..=5).contains(&warm), "only cards around card 3 ({warm} warm)");
    steps(&mut w, 240);
    assert_eq!((11..16).map(|r| pos(&w, r)).collect::<Vec<_>>(), far, "the far row did not move");
    assert!((1..6).zip(&near).any(|(r, p)| pos(&w, r) != *p), "the near row made room");
    settle(&mut w, 4_000, &mut out);
    // A drag's warmth fades within a second (D-38).
    apply(&mut w, WorldCmd::Hold { row: 13, target: Pose::flat(far[2][0] + 50.0, far[2][1]) });
    apply(&mut w, WorldCmd::Release { row: 13, vel: Some([0.0; 3]), cancel: false });
    assert_eq!(w.heat(1), Some(1.0));
    steps(&mut w, 125);
    assert_eq!(w.heat(1), Some(0.0), "gone within a second");
    settle(&mut w, 4_000, &mut out);
    // A link is a global cause: every member warms.
    links(&mut w, &[(1, 11)]);
    steps(&mut w, 1);
    assert_eq!(w.heats().next().map(|h| h.2), Some(10));
}
