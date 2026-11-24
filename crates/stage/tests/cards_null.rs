//! Cards the Stage places for an owner (`05y` §2–§4) on a Stage with no GPU: the test plays
//! Content, spawning result rows and reporting a natural size.

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::{Arrangement, ItemId, ItemUpdate, NO_GROUP, ShellRequest, SpawnMode, SpawnRow, Txn, UiEvent};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn spawned_rows_become_cards_in_a_grid_and_a_growing_card_pushes_the_line_below() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    // The owner: 800 × 600 with its top-left corner at the world origin.
    let (mut stage, _grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        s.add_item(ws, Pose::flat(400.0, 300.0), [400.0, 300.0, 0.0], 0xFF10_1010, Authority::Authored).expect("owner")
    })
    .expect("stage");
    let row = |key: u64, order: u32| SpawnRow { key, record: key, order, group: [NO_GROUP, NO_GROUP], size: [200.0, 60.0], title: "card".into(), colour: 0xFF30_3030 };
    let mut txn = Box::new(Txn { turn: 1, ..Default::default() });
    txn.shell.push(ShellRequest::Arrange { owner, arrangement: Arrangement::grid(2, 200.0, 16.0) });
    txn.shell.push(ShellRequest::Spawn { owner, batch: 7, rows: vec![row(10, 0), row(11, 1), row(12, 2)], mode: SpawnMode::AtSource });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut items: Vec<(u64, ItemId)> = Vec::new();
    while Instant::now() < deadline && items.is_empty() {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Spawned { owner: o, batch: 7, items: it } = e {
                assert_eq!(o, owner);
                items = it;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(items.iter().map(|i| i.0).collect::<Vec<_>>(), vec![10, 11, 12], "one card per row, in order");
    let mut item_box = |item: ItemId| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("a placement")
    };
    let (c0, s0) = item_box(items[0].1);
    let (c1, _) = item_box(items[1].1);
    let (c2, _) = item_box(items[2].1);
    assert_eq!((c0, s0), ([112.0, 42.0], [200.0, 60.0]), "order 0 at the inset");
    assert_eq!(c1, [12.0 + 216.0 + 100.0, 42.0]);
    assert_eq!(c2, [112.0, 12.0 + 60.0 + 16.0 + 30.0]);
    // Card 11 reports a natural height of 120: the second line slides 60 down.
    let mut txn = Box::new(Txn { turn: 2, ..Default::default() });
    txn.items.push(ItemUpdate { item: items[1].1, natural: Some([200.0, 120.0]), ..Default::default() });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut moved = c2;
    while Instant::now() < deadline && moved == c2 {
        moved = item_box(items[2].1).0;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(moved[1] - c2[1], 60.0, "the line below slid by the growth");
    stage.stop().expect("clean stop");
}

#[test]
fn spawn_is_idempotent_per_owner_and_key_and_returns_a_bound_member() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    // The owner, and a member placement the Program made from its saved scene for row key 42.
    let (mut stage, _grants, (owner, member)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        let owner = s.add_item(ws, Pose::flat(400.0, 300.0), [400.0, 300.0, 0.0], 0xFF10_1010, Authority::Authored).expect("owner");
        let member = s.add_item(ws, Pose::flat(650.0, 500.0), [100.0, 30.0, 0.0], 0xFF30_3030, Authority::Authored).expect("member");
        s.bind_member(owner, 42, member);
        (owner, member)
    })
    .expect("stage");
    let row = |key: u64, order: u32| SpawnRow { key, record: key, order, group: [NO_GROUP, NO_GROUP], size: [200.0, 60.0], title: "card".into(), colour: 0xFF30_3030 };
    let spawn = |content: &mut lince_wire::ContentEnds, batch: u32| -> Vec<(u64, ItemId)> {
        let mut txn = Box::new(Txn { turn: batch as u64, ..Default::default() });
        txn.shell.push(ShellRequest::Spawn { owner, batch, rows: vec![row(41, 0), row(42, 1)], mode: SpawnMode::AtSource });
        content.txn_tx.send(txn);
        content.txn_tx.flush();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            while let Some(e) = content.ui_rx.recv() {
                if let UiEvent::Spawned { batch: b, items, .. } = e
                    && b == batch
                {
                    return items;
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no Spawned for batch {batch}");
    };
    let first = spawn(&mut content, 1);
    assert_eq!(first[1], (42, member), "the bound member is the row's card");
    let again = spawn(&mut content, 2);
    assert_eq!(first, again, "a repeated batch creates nothing new");
    // The member stays where the user left it; the derived card is arranged.
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item: member, reply: tx });
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("box").0, [650.0, 500.0]);
    stage.stop().expect("clean stop");
}
