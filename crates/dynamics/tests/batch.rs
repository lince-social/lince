//! Cards placed "after physics steps": a real settle with collisions, without publishing, then
//! one result (`05g` §5, `05u` #32, `05y` §3).

mod common;

use common::*;
use lince_dynamics::{AreaSpec, BodySpec, DynContentEvent, DynEvent, Force, ForceKind, ForceLaw, Outbox, RecordSet, World, WorldCmd};
use std::sync::Arc;

fn batch_world() -> World {
    let mut w = world();
    let mut a = AreaSpec::rect([0.0, 0.0], [800.0, 800.0]);
    a.forces.push(Force { kind: ForceKind::Attract, law: ForceLaw::Simple, strength: 300.0, target: None });
    a.selector = Some(Arc::new(RecordSet::from_query_order(100..200)));
    area(&mut w, 1, a);
    // An existing card at the target: the new ones settle around it.
    card(&mut w, 1, 0.0, 0.0);
    let mut out = Outbox::default();
    settle(&mut w, 600, &mut out);
    w
}

fn new_cards(n: u32) -> Vec<(u32, BodySpec)> {
    // All spawned at the source, a little apart.
    (0..n)
        .map(|i| {
            let mut s = BodySpec::card(400.0 + (i % 4) as f64 * 37.0, (i / 4) as f64 * 23.0, 280.0, 112.0);
            s.record = Some(100 + i as u64);
            (100 + i, s)
        })
        .collect()
}

#[test]
fn a_batch_settles_out_of_sight_and_joins_at_rest_without_overlap() {
    let mut w = batch_world();
    apply(&mut w, WorldCmd::SettleBatch { batch: 7, bodies: new_cards(20), ticks: 600 });
    // Nothing is published while it runs: the cards are not in the world.
    let mut done = Vec::new();
    let mut slices = 0;
    while done.is_empty() {
        done = w.run_batches(8);
        slices += 1;
        assert!(!w.contains(100));
        let mut poses = Vec::new();
        w.drain_changed(&mut poses);
        assert!(poses.iter().all(|e| e.0 < 100), "no batch card is published before the result");
    }
    assert_eq!(done, vec![7]);
    assert_eq!(slices, 600 / 8);
    let out = apply(&mut w, WorldCmd::ApplyBatch { batch: 7 });
    let placed = out.stage.iter().find_map(|e| if let DynEvent::Placed { batch: 7, rows } = e { Some(rows.clone()) } else { None }).expect("Placed");
    assert_eq!(placed.len(), 20);
    assert!(out.content.iter().any(|e| matches!(e, DynContentEvent::BatchPlaced { batch: 7, .. })));
    assert_eq!(pos(&w, 1), [0.0, 0.0, 0.0], "the world's own card was held still");
    let rows: Vec<u32> = (100..120).collect();
    for &a in &rows {
        assert_eq!(w.vel(a).unwrap().lin, [0.0; 3], "joined at rest");
        assert!(!overlap(pos(&w, a), pos(&w, 1), [140.0, 56.0], [140.0, 56.0], 2.0), "card {a} overlaps the existing card");
        for &b in &rows {
            if a < b {
                assert!(!overlap(pos(&w, a), pos(&w, b), [140.0, 56.0], [140.0, 56.0], 2.0), "cards {a} and {b} overlap");
            }
        }
    }
    // They were carried toward the target by the Area.
    let mean_x: f64 = rows.iter().map(|&r| pos(&w, r)[0]).sum::<f64>() / rows.len() as f64;
    assert!(mean_x < 400.0, "{mean_x}");
}

#[test]
fn a_batch_applied_at_once_gives_the_same_result_as_one_run_in_slices() {
    let mut a = batch_world();
    let mut b = batch_world();
    for w in [&mut a, &mut b] {
        apply(w, WorldCmd::SettleBatch { batch: 1, bodies: new_cards(12), ticks: 240 });
    }
    while a.run_batches(8).is_empty() {}
    apply(&mut a, WorldCmd::ApplyBatch { batch: 1 });
    // Replay applies the batch without the thread's slices.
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
    apply(&mut w, WorldCmd::SettleBatch { batch: 3, bodies: new_cards(4), ticks: 120 });
    w.run_batches(16);
    let out = apply(&mut w, WorldCmd::CancelBatch { batch: 3 });
    assert!(out.content.iter().any(|e| matches!(e, DynContentEvent::BatchCancelled { batch: 3, .. })));
    let out = apply(&mut w, WorldCmd::ApplyBatch { batch: 3 });
    assert!(out.is_empty() && !w.contains(100) && !w.has_batches());
}
