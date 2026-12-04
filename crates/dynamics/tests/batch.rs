//! Cards placed "after physics steps": a real settle with collisions, without publishing, then
//! one result (`05g` §5, `05u` #32, `05y` §3).

mod common;

use common::*;
use lince_dynamics::{
    AreaSpec, BodySpec, DynContentEvent, DynEvent, Force, ForceKind, ForceLaw, Outbox, RecordSet,
    World, WorldCmd,
};
use std::sync::Arc;

fn batch_world() -> World {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [800.0, 800.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Simple,
        strength: 300.0,
        target: None,
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order(100..200)));
    area(&mut w, 1, a);
    card(&mut w, 1, 0.0, 0.0);
    let mut out = Outbox::default();
    settle(&mut w, 600, &mut out);
    w
}

fn new_cards(n: u32) -> Vec<(u32, BodySpec)> {
    (0..n)
        .map(|i| {
            let mut s = BodySpec::card(
                400.0 + (i % 4) as f64 * 37.0,
                (i / 4) as f64 * 23.0,
                280.0,
                112.0,
            );
            s.record = Some(100 + i as u64);
            (100 + i, s)
        })
        .collect()
}

#[test]
fn a_batch_settles_out_of_sight_and_joins_at_rest_without_overlap() {
    let mut w = batch_world();
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 7,
            bodies: new_cards(20),
            ticks: 600,
        },
    );
    let mut done = Vec::new();
    let mut slices = 0;
    while done.is_empty() {
        done = w.run_batches(8);
        slices += 1;
        assert!(!w.contains(100));
        let mut poses = Vec::new();
        w.drain_changed(&mut poses);
        assert!(
            poses.iter().all(|e| e.0 < 100),
            "no batch card is published before the result"
        );
    }
    assert_eq!(done, vec![7]);
    assert!(slices <= 600 / 8, "{slices} slices");
    let out = apply(&mut w, WorldCmd::ApplyBatch { batch: 7 });
    let placed = out
        .stage
        .iter()
        .find_map(|e| {
            if let DynEvent::Placed { batch: 7, rows } = e {
                Some(rows.clone())
            } else {
                None
            }
        })
        .expect("Placed");
    assert_eq!(placed.len(), 20);
    assert!(
        out.content
            .iter()
            .any(|e| matches!(e, DynContentEvent::BatchPlaced { batch: 7, .. }))
    );
    assert_eq!(
        pos(&w, 1),
        [0.0, 0.0, 0.0],
        "the world's own card was held still"
    );
    let rows: Vec<u32> = (100..120).collect();
    for &a in &rows {
        assert_eq!(w.vel(a).unwrap().lin, [0.0; 3], "joined at rest");
        assert!(
            !overlap(pos(&w, a), pos(&w, 1), [140.0, 56.0], [140.0, 56.0], 2.0),
            "card {a} overlaps the existing card"
        );
        for &b in &rows {
            if a < b {
                assert!(
                    !overlap(pos(&w, a), pos(&w, b), [140.0, 56.0], [140.0, 56.0], 2.0),
                    "cards {a} and {b} overlap: {:?} {:?}",
                    pos(&w, a),
                    pos(&w, b)
                );
            }
        }
    }
    let mean_x: f64 = rows.iter().map(|&r| pos(&w, r)[0]).sum::<f64>() / rows.len() as f64;
    assert!(mean_x < 400.0, "{mean_x}");
}

#[test]
fn a_batch_applied_at_once_gives_the_same_result_as_one_run_in_slices() {
    let mut a = batch_world();
    let mut b = batch_world();
    for w in [&mut a, &mut b] {
        apply(
            w,
            WorldCmd::SettleBatch {
                batch: 1,
                bodies: new_cards(12),
                ticks: 240,
            },
        );
    }
    while a.run_batches(8).is_empty() {}
    apply(&mut a, WorldCmd::ApplyBatch { batch: 1 });
    apply(&mut b, WorldCmd::ApplyBatch { batch: 1 });
    let (mut pa, mut pb) = (Vec::new(), Vec::new());
    a.all_poses(&mut pa);
    b.all_poses(&mut pb);
    assert_eq!(pa.len(), pb.len());
    for (x, y) in pa.iter().zip(&pb) {
        assert_eq!(x.0, y.0);
        assert_eq!(x.1.pos.map(f64::to_bits), y.1.pos.map(f64::to_bits));
    }
}

#[test]
fn a_cancelled_batch_never_joins() {
    let mut w = batch_world();
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 3,
            bodies: new_cards(4),
            ticks: 120,
        },
    );
    w.run_batches(16);
    let out = apply(&mut w, WorldCmd::CancelBatch { batch: 3 });
    assert!(
        out.content
            .iter()
            .any(|e| matches!(e, DynContentEvent::BatchCancelled { batch: 3, .. }))
    );
    let out = apply(&mut w, WorldCmd::ApplyBatch { batch: 3 });
    assert!(out.is_empty() && !w.contains(100) && !w.has_batches());
}

fn graph_world() -> World {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [600.0, 400.0]);
    a.graph = Some(lince_dynamics::GraphLayout::default());
    a.own_cards_only = true;
    a.reach = lince_dynamics::Reach::Unlimited;
    area(&mut w, 7, a);
    w
}

fn seeded(n: u32) -> Vec<(u32, BodySpec)> {
    let c = (3.0 * 304.0 * 136.0 / std::f64::consts::PI).sqrt();
    (0..n)
        .map(|i| {
            let (r, a) = (
                c * (i as f64 + 0.5).sqrt(),
                i as f64 * 2.399_963_229_728_653,
            );
            let mut s = BodySpec::card(r * a.cos(), r * a.sin(), 280.0, 112.0);
            s.source = Some(7);
            (200 + i, s)
        })
        .collect()
}

fn run_to_end(w: &mut World, batch: u32) {
    while w.run_batches(64).is_empty() {}
    apply(w, WorldCmd::ApplyBatch { batch });
}

#[test]
#[cfg_attr(
    not(feature = "plane"),
    ignore = "rapier undoes one body's sleep inside an awake island, so on rapier the batch's cards join awake and the world rests after half a second (61 steps; found in round 5, from D-46; HANDOFF, open questions)"
)]
fn a_graph_batch_joins_cold_and_asleep_so_nothing_moves_after_it_is_shown() {
    let mut w = graph_world();
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 1,
            bodies: seeded(60),
            ticks: 120,
        },
    );
    apply(
        &mut w,
        WorldCmd::SetLinks {
            links: (0..59)
                .map(|i| (200 + i, 201 + i))
                .collect::<Vec<_>>()
                .into(),
        },
    );
    run_to_end(&mut w, 1);
    let report = w.last_batch().expect("the batch's report").clone();
    assert!(report.settled, "{report:?}");
    assert!(report.steps < 120, "it ended once still: {report:?}");
    assert!(
        (200..260).all(|r| w.is_sleeping(r) == Some(true)),
        "its cards join asleep"
    );
    let shown: Vec<[f64; 3]> = (200..260).map(|r| pos(&w, r)).collect();
    let mut out = Outbox::default();
    let n = settle(&mut w, 600, &mut out);
    assert!(
        n <= 1,
        "at rest at the first step after joining ({n} steps)"
    );
    assert_eq!(w.heat(7), Some(0.0), "the batch's heat, not a restart");
    let moved = (200..260)
        .zip(&shown)
        .map(|(r, p)| ((pos(&w, r)[0] - p[0]).powi(2) + (pos(&w, r)[1] - p[1]).powi(2)).sqrt())
        .fold(0.0f64, f64::max);
    assert!(
        moved < 2.0,
        "the shown cards stay where they appeared (moved up to {moved:.2})"
    );
}

/// The Stage sends a batch's links right after the batch (`cards.rs`: `SettleBatch`, then
/// `send_links`); they used to stay out of the batch's scratch world, so every batch was laid
/// out without its links. Now they reach a batch still settling: the same layout as links known
/// before the batch, and linked cards end closer than without links (D-46).
#[test]
fn links_sent_right_after_a_batch_reach_it_and_its_cards_are_laid_out_with_them() {
    let links: Vec<(u32, u32)> = (0..59u32)
        .filter(|i| i % 10 != 9)
        .map(|i| (200 + i, 201 + i))
        .collect();
    let run = |when: u8| {
        let mut w = graph_world();
        if when == 0 {
            apply(
                &mut w,
                WorldCmd::SetLinks {
                    links: links.clone().into(),
                },
            );
        }
        apply(
            &mut w,
            WorldCmd::SettleBatch {
                batch: 1,
                bodies: seeded(60),
                ticks: 120,
            },
        );
        if when == 1 {
            apply(
                &mut w,
                WorldCmd::SetLinks {
                    links: links.clone().into(),
                },
            );
        }
        run_to_end(&mut w, 1);
        (200..260).map(|r| pos(&w, r)).collect::<Vec<_>>()
    };
    let (before, after, none) = (run(0), run(1), run(2));
    for (k, (a, b)) in before.iter().zip(&after).enumerate() {
        assert_eq!(
            a.map(f64::to_bits),
            b.map(f64::to_bits),
            "card {}: links before or right after the batch lay it out alike",
            200 + k
        );
    }
    let mean_link = |p: &[[f64; 3]]| {
        links
            .iter()
            .map(|&(a, b)| dist2(p[(a - 200) as usize], p[(b - 200) as usize]))
            .sum::<f64>()
            / links.len() as f64
    };
    let (with, without) = (mean_link(&after), mean_link(&none));
    eprintln!("linked cards {with:.0} apart on average with the links, {without:.0} without");
    assert!(
        with < 0.7 * without,
        "with the links {with:.0}, without {without:.0}"
    );
}

#[test]
fn a_resize_or_removal_of_a_card_still_in_a_batch_reaches_the_batch() {
    let mut w = graph_world();
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 1,
            bodies: seeded(10),
            ticks: 60,
        },
    );
    w.run_batches(16);
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 203,
            size: [280.0, 200.0],
        },
    );
    apply(&mut w, WorldCmd::RemoveBody { row: 205 });
    run_to_end(&mut w, 1);
    assert!(!w.contains(205), "the card that left does not join");
    assert!(w.contains(204));
    let p = pos(&w, 203);
    for r in (200..210).filter(|&r| r != 203 && r != 205) {
        let q = pos(&w, r);
        assert!(
            !overlap(p, q, [140.0, 100.0], [140.0, 56.0], 2.0),
            "card {r} overlaps the resized card"
        );
    }
}

#[test]
fn a_restart_in_the_tick_a_batch_joins_reaches_its_cards() {
    let mut w = graph_world();
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 1,
            bodies: seeded(30),
            ticks: 120,
        },
    );
    run_to_end(&mut w, 1);
    assert_eq!(w.heat(7), Some(0.0), "joined cold");
    apply(
        &mut w,
        WorldCmd::Resize {
            row: 200,
            size: [280.0, 200.0],
        },
    );
    let (_, max, warm) = w.heats().next().expect("the layout");
    assert!(
        max == 1.0 && warm > 1,
        "the resized card's neighbours warm ({warm})"
    );
    let mut out = Outbox::default();
    settle(&mut w, 2_000, &mut out);
    assert!(w.at_rest());

    let mut w = graph_world();
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 1,
            bodies: seeded(30),
            ticks: 120,
        },
    );
    run_to_end(&mut w, 1);
    let mut a = AreaSpec::rect([0.0, 0.0], [600.0, 400.0]);
    a.graph = Some(lince_dynamics::GraphLayout {
        repulsion: 4_000.0,
        ..lince_dynamics::GraphLayout::default()
    });
    a.own_cards_only = true;
    a.reach = lince_dynamics::Reach::Unlimited;
    area(&mut w, 7, a);
    let (_, max, warm) = w.heats().next().expect("the layout");
    assert!(
        max == 1.0 && warm == 30,
        "a setting change warms every card ({warm})"
    );
}

/// A batch of 200 linked cards from the Stage's spiral seeds, joined and rested; then the layout
/// restarted as a whole (a setting nudged, as a card or a link added would do). Returns the
/// cards' mean move until they rest again, and the steps the batch's work took to rest after it
/// joined.
fn moved_by_a_later_restart(prelayout: bool) -> (f64, usize) {
    let mut w = graph_world();
    if !prelayout {
        let mut t = w.tuning();
        t.prelayout_iterations = 0;
        w.set_tuning(t);
    }
    apply(
        &mut w,
        WorldCmd::SettleBatch {
            batch: 1,
            bodies: seeded(200),
            ticks: 120,
        },
    );
    let mut l: Vec<(u32, u32)> = (0..200u32)
        .filter(|i| i % 10 != 9)
        .map(|i| (200 + i, 201 + i))
        .collect();
    l.extend((0..19u32).map(|c| (200 + c * 10, 210 + c * 10)));
    apply(&mut w, WorldCmd::SetLinks { links: l.into() });
    run_to_end(&mut w, 1);
    let mut out = Outbox::default();
    let first = settle(&mut w, 1_200, &mut out);
    let before: Vec<[f64; 3]> = (200..400).map(|r| pos(&w, r)).collect();
    let mut a = AreaSpec::rect([0.0, 0.0], [600.0, 400.0]);
    a.graph = Some(lince_dynamics::GraphLayout {
        cooling: 0.479,
        ..lince_dynamics::GraphLayout::default()
    });
    a.own_cards_only = true;
    a.reach = lince_dynamics::Reach::Unlimited;
    area(&mut w, 7, a);
    settle(&mut w, 6_000, &mut out);
    assert!(w.at_rest());
    let moved = (200..400)
        .zip(&before)
        .map(|(r, b)| dist2(pos(&w, r), *b))
        .sum::<f64>()
        / 200.0;
    (moved, first)
}

#[test]
fn a_graph_batch_lands_near_its_balance_so_a_later_restart_moves_it_little() {
    let (with, first) = moved_by_a_later_restart(true);
    let (without, _) = moved_by_a_later_restart(false);
    eprintln!(
        "a later restart moved the cards {with:.1} units on average with the pre-layout, {without:.1} without"
    );
    assert!(
        with < 0.5 * without,
        "with the pre-layout {with:.1}, without {without:.1}"
    );
    assert!(
        first < 120,
        "still at rest within a second of joining ({first} steps)"
    );
}
