//! Cards the Stage places for an owner (`05y` §2–§4) on a Stage with no GPU: the test plays
//! Content, spawning result rows and reporting a natural size.

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    Arrangement, ItemId, ItemUpdate, NO_GROUP, ShellRequest, SpawnMode, SpawnRow, Txn, UiEvent,
};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn spawned_rows_become_cards_in_a_grid_and_a_growing_card_pushes_the_line_below() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(400.0, 300.0),
            [400.0, 300.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    let row = |key: u64, order: u32| SpawnRow {
        key,
        record: key,
        order,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::grid(2, 200.0, 16.0),
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 7,
        rows: vec![row(10, 0), row(11, 1), row(12, 2)],
        mode: SpawnMode::AtSource,
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    let mut items: Vec<(u64, ItemId)> = Vec::new();
    while Instant::now() < deadline && items.is_empty() {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Spawned {
                owner: o,
                batch: 7,
                items: it,
            } = e
            {
                assert_eq!(o, owner);
                items = it;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        items.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![10, 11, 12],
        "one card per row, in order"
    );
    let mut item_box = |item: ItemId| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE)
            .expect("reply")
            .expect("a placement")
    };
    let (c0, s0) = item_box(items[0].1);
    let (c1, _) = item_box(items[1].1);
    let (c2, _) = item_box(items[2].1);
    assert_eq!(
        (c0, s0),
        ([112.0, 42.0], [200.0, 60.0]),
        "order 0 at the inset"
    );
    assert_eq!(c1, [12.0 + 216.0 + 100.0, 42.0]);
    assert_eq!(c2, [112.0, 12.0 + 60.0 + 16.0 + 30.0]);
    let mut txn = Box::new(Txn {
        turn: 2,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: items[1].1,
        natural: Some([200.0, 120.0]),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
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
    let (mut stage, _grants, (owner, member)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        let owner = s
            .add_item(
                ws,
                Pose::flat(400.0, 300.0),
                [400.0, 300.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .expect("owner");
        let member = s
            .add_item(
                ws,
                Pose::flat(650.0, 500.0),
                [100.0, 30.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("member");
        s.bind_member(owner, 42, member);
        (owner, member)
    })
    .expect("stage");
    let row = |key: u64, order: u32| SpawnRow {
        key,
        record: key,
        order,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    };
    let spawn = |content: &mut lince_wire::ContentEnds, batch: u32| -> Vec<(u64, ItemId)> {
        let mut txn = Box::new(Txn {
            turn: batch as u64,
            ..Default::default()
        });
        txn.shell.push(ShellRequest::Spawn {
            owner,
            batch,
            rows: vec![row(41, 0), row(42, 1)],
            mode: SpawnMode::AtSource,
        });
        content.txn_tx.send(txn);
        content.txn_tx.flush();
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            while let Some(e) = content.ui_rx.recv() {
                if let UiEvent::Spawned {
                    batch: b, items, ..
                } = e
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
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox {
        item: member,
        reply: tx,
    });
    assert_eq!(
        rx.recv_timeout(PATIENCE).expect("reply").expect("box").0,
        [650.0, 500.0]
    );
    stage.stop().expect("clean stop");
}

use lince_scene::{Batch, BatchSink, Content, Pid, PlacementValue, SceneOp, WorldPos, ZAt};
use lince_stage::stage::PointerCtl;
use lince_wire::button;

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// A sink the test reads: batches cross back on a channel.
struct ChanSink(mpsc::Sender<Batch>);

impl BatchSink for ChanSink {
    fn push(&mut self, batch: Batch) {
        let _ = self.0.send(batch);
    }
    fn pump(&mut self) -> bool {
        true
    }
}

const WS: Pid = Pid(0x100);
const OWNER: Pid = Pid(0x200);
const NOTE: Pid = Pid(0x300);

/// An owner of 800 × 600 with its top-left at the origin (saved), and a saved note of 200 × 100
/// centred at (1,000, 300); the view shows device = world (camera at (400, 300) on 800 × 480).
fn saved_stage() -> (
    lince_stage::harness::StageHandle,
    lince_wire::ContentEnds,
    ItemId,
    ItemId,
    mpsc::Receiver<Batch>,
) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (tx, rx) = mpsc::channel();
    let (stage, _grants, (owner, note)) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        let owner = s
            .add_item(
                ws,
                Pose::flat(400.0, 300.0),
                [400.0, 300.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .expect("owner");
        let note = s
            .add_item(
                ws,
                Pose::flat(1_000.0, 300.0),
                [100.0, 50.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("note");
        s.set_batch_sink(Box::new(ChanSink(tx)));
        s.set_workspace_pid(ws, WS);
        s.set_item_pid(owner, OWNER);
        s.set_item_pid(note, NOTE);
        (owner, note)
    })
    .expect("stage");
    (stage, content, owner, note, rx)
}

/// A drag with `btn` from device `from` by `d`.
/// Waits until a frame composed after every control message sent before (the camera) has
/// flipped: a press acts on what the screen shows (C12.3). Two flips after a probe's round trip,
/// frames forced meanwhile; `settle` is no barrier for a message just sent (DS-64).
fn camera_shown(stage: &mut lince_stage::harness::StageHandle) {
    stage.probe(0).expect("the Stage answers");
    let flips = |s: &lince_stage::harness::StageHandle| {
        s.status.flips[0].load(std::sync::atomic::Ordering::Relaxed)
    };
    let f0 = flips(stage);
    let deadline = Instant::now() + PATIENCE;
    while flips(stage) < f0 + 2 {
        assert!(Instant::now() < deadline, "the camera reached the screen");
        stage.send(StageCtl::Redraw { output: 0 });
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn drag(stage: &mut lince_stage::harness::StageHandle, btn: u32, from: [f64; 2], d: [f64; 2]) {
    let to = [from[0] + d[0], from[1] + d[1]];
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: from,
        kind: PointerCtl::Press { button: btn },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: to,
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: to,
        kind: PointerCtl::Release { button: btn },
    });
}

fn next_batch(rx: &mpsc::Receiver<Batch>) -> Batch {
    rx.recv_timeout(PATIENCE).expect("a batch")
}

/// Content gives `item` a body region over its whole box (items are transparent without one),
/// and the test waits until a frame has shown it.
fn body_region(
    stage: &mut lince_stage::harness::StageHandle,
    content: &mut lince_wire::ContentEnds,
    turn: u64,
    item: ItemId,
    size: [f32; 2],
) {
    use lince_wire::{CursorShape, HitMap, HitRegion, NodeRef, hit_flags};
    let map = std::sync::Arc::new(HitMap::new(vec![HitRegion::rect(
        [0.0, 0.0, size[0], size[1]],
        NodeRef(1),
        1,
        hit_flags::DRAG,
        CursorShape::Default,
    )]));
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item,
        hit: Some(map),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe { item, reply: tx });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= turn) {
            return;
        }
        assert!(Instant::now() < deadline, "the map reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_move_of_a_saved_placement_is_one_batch_with_its_new_position_and_a_click_saves_nothing() {
    let (mut stage, mut content, _owner, note, rx) = saved_stage();
    body_region(&mut stage, &mut content, 1, note, [200.0, 100.0]);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [900.0, 300.0],
        zoom: 1.0,
    });
    camera_shown(&mut stage);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [500.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [500.0, 240.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    drag(&mut stage, button::RIGHT, [500.0, 240.0], [50.0, -20.0]);
    let b = next_batch(&rx);
    assert_ne!(b.group, 0, "undoable");
    assert_eq!(
        b.ops,
        vec![SceneOp::SetPlacement {
            pid: NOTE,
            value: PlacementValue::Pos(WorldPos::from_units([1_050.0, 280.0, 0.0]))
        }],
        "the click before it saved nothing"
    );
    drag(&mut stage, button::RIGHT, [550.0, 220.0], [10.0, 0.0]);
    let b2 = next_batch(&rx);
    assert_ne!(b2.group, b.group, "one group per gesture");
    stage.stop().expect("clean stop");
}

#[test]
fn a_resize_saves_the_natural_size_then_the_position() {
    let (mut stage, mut content, _owner, note, rx) = saved_stage();
    body_region(&mut stage, &mut content, 1, note, [200.0, 100.0]);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [900.0, 300.0],
        zoom: 1.0,
    });
    camera_shown(&mut stage);
    stage.send(StageCtl::EditMode { on: true });
    drag(&mut stage, button::LEFT, [596.0, 240.0], [40.0, 0.0]);
    let b = next_batch(&rx);
    assert_eq!(
        b.ops,
        vec![
            SceneOp::SetPlacement {
                pid: NOTE,
                value: PlacementValue::Natural([240.0, 100.0])
            },
            SceneOp::SetPlacement {
                pid: NOTE,
                value: PlacementValue::Pos(WorldPos::from_units([1_020.0, 300.0, 0.0]))
            },
        ],
        "the left edge stays put"
    );
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let p = stage.probe(0).expect("probe");
        let widths: Vec<f32> = p
            .prims
            .iter()
            .filter(|q| q.node == 1 && q.style & 0x1f == lince_wire::Kind::Rect as u32)
            .map(|q| q.a[2])
            .collect();
        if widths.contains(&240.0) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the proxy was drawn at its new width: {widths:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_pinned_element_saves_its_pin_with_its_anchor_kept_and_never_its_position() {
    let (mut stage, mut content, _owner, note, rx) = saved_stage();
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Pin {
        item: note,
        pin: Some(lince_wire::screen::ScreenPin {
            anchor: [1.0, 1.0],
            offset: [-16.0, -16.0],
            scale: 1.0,
        }),
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    body_region(&mut stage, &mut content, 2, note, [200.0, 100.0]);
    assert!(
        stage.settle(Duration::from_millis(20), PATIENCE),
        "pinned and shown"
    );
    drag(&mut stage, button::RIGHT, [684.0, 414.0], [-100.0, -50.0]);
    let pin = |offset: [f32; 2]| {
        PlacementValue::Pin(Some(lince_scene::Pin {
            anchor: [1.0, 1.0],
            offset,
            scale: 1.0,
        }))
    };
    assert_eq!(
        next_batch(&rx).ops,
        vec![SceneOp::SetPlacement {
            pid: NOTE,
            value: pin([-116.0, -66.0])
        }]
    );
    stage.send(StageCtl::EditMode { on: true });
    drag(&mut stage, button::LEFT, [680.0, 364.0], [40.0, 0.0]);
    assert_eq!(
        next_batch(&rx).ops,
        vec![
            SceneOp::SetPlacement {
                pid: NOTE,
                value: PlacementValue::Natural([240.0, 100.0])
            },
            SceneOp::SetPlacement {
                pid: NOTE,
                value: pin([-76.0, -66.0])
            }
        ]
    );
    stage.stop().expect("clean stop");
}

#[test]
fn spawned_comes_before_the_cards_configure_and_a_derived_cards_first_change_saves_its_member() {
    let (mut stage, mut content, owner, note, rx) = saved_stage();
    let row = |key: u64, order: u32| SpawnRow {
        key,
        record: key,
        order,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: format!("card {key}").into(),
        colour: lince_wire::premul_rgba8(0x30, 0x40, 0x50, 0xFF),
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::grid(2, 200.0, 16.0),
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 3,
        rows: vec![row(10, 0), row(11, 1)],
        mode: SpawnMode::AtSource,
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    let mut seen: Vec<UiEvent> = Vec::new();
    while Instant::now() < deadline
        && seen
            .iter()
            .filter(|e| matches!(e, UiEvent::Configure { .. }))
            .count()
            < 2
    {
        while let Some(e) = content.ui_rx.recv() {
            if matches!(e, UiEvent::Spawned { .. })
                || matches!(e, UiEvent::Configure { item, .. } if item != owner && item != note)
            {
                seen.push(e);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let Some(UiEvent::Spawned { items, .. }) = seen.first() else {
        panic!("Spawned first: {seen:?}");
    };
    let items = items.clone();
    for (k, e) in seen[1..].iter().enumerate() {
        assert!(
            matches!(e, UiEvent::Configure { item, size, .. } if *item == items[k].1 && *size == [200.0, 60.0]),
            "{seen:?}"
        );
    }
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [400.0, 240.0],
        zoom: 1.0,
    });
    camera_shown(&mut stage);
    body_region(&mut stage, &mut content, 2, items[0].1, [200.0, 60.0]);
    drag(&mut stage, button::RIGHT, [112.0, 42.0], [0.0, 100.0]);
    let b = next_batch(&rx);
    let [SceneOp::AddPlacement(np)] = b.ops.as_slice() else {
        panic!("one AddPlacement: {b:?}");
    };
    let p = &np.placement;
    assert_eq!(
        p.content,
        Content::Member {
            owner: OWNER,
            key: 10,
            record: "".into()
        }
    );
    assert_eq!(
        (p.workspace, p.pos, p.natural),
        (WS, WorldPos::from_units([112.0, 142.0, 0.0]), [200.0, 60.0])
    );
    assert_eq!(&*p.summary.title, "card 10");
    assert_eq!(p.summary.colour, 0x3040_50FF);
    assert_eq!(
        np.at,
        ZAt::Above(NOTE),
        "just above the nearest saved placement below it"
    );
    let member = p.pid;
    drag(&mut stage, button::RIGHT, [112.0, 142.0], [30.0, 0.0]);
    let b2 = next_batch(&rx);
    assert_eq!(
        b2.ops,
        vec![SceneOp::SetPlacement {
            pid: member,
            value: PlacementValue::Pos(WorldPos::from_units([142.0, 142.0, 0.0]))
        }]
    );
    let applied = stage.status.txns.load(std::sync::atomic::Ordering::Relaxed);
    let mut txn = Box::new(Txn {
        turn: 3,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Reorder {
        owner,
        rows: vec![(10, 1, [NO_GROUP, NO_GROUP]), (11, 0, [NO_GROUP, NO_GROUP])],
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) <= applied {
        assert!(Instant::now() < deadline, "the reorder was applied");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (tx, rxb) = mpsc::channel();
    stage.send(StageCtl::ItemBox {
        item: items[0].1,
        reply: tx,
    });
    assert_eq!(
        rxb.recv_timeout(PATIENCE).expect("reply").expect("box").0,
        [142.0, 142.0],
        "a member stays where the user put it"
    );
    stage.stop().expect("clean stop");
}

/// The Area a Record's card takes among `n` (the Stage's stable choice, DS-57): SplitMix64 of its
/// key, modulo the Areas in the owner's order.
fn area_index(record: u64, n: u64) -> usize {
    let mut z = record.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) % n) as usize
}

#[test]
fn in_areas_cards_of_a_grid_owner_lie_in_their_areas_by_its_arithmetic_and_keep_them_across_reflows()
 {
    use lince_wire::AreaDef;
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(400.0, 300.0),
            [400.0, 300.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    let left = AreaDef {
        key: 1,
        rect: [0.0, 0.0, 400.0, 600.0],
        ..Default::default()
    };
    let right = AreaDef {
        key: 2,
        rect: [400.0, 0.0, 400.0, 600.0],
        ..Default::default()
    };
    let row = |key: u64, order: u32| SpawnRow {
        key,
        record: key,
        order,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::grid(1, 200.0, 16.0),
    });
    txn.shell.push(ShellRequest::Areas {
        owner,
        areas: vec![left.clone(), right],
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 3,
        rows: (0..8).map(|k| row(100 + k, k as u32)).collect(),
        mode: SpawnMode::InAreas { areas: vec![] },
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    let mut items: Vec<(u64, ItemId)> = Vec::new();
    while Instant::now() < deadline && items.is_empty() {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Spawned {
                batch: 3,
                items: it,
                ..
            } = e
            {
                items = it;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(items.len(), 8);
    let mut item_box = |item: ItemId| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE)
            .expect("reply")
            .expect("a placement")
            .0
    };
    let expect = |orders: &dyn Fn(u64) -> u32, areas: &[[f32; 4]]| -> Vec<[f64; 2]> {
        items
            .iter()
            .map(|&(key, _)| {
                let a = area_index(key, areas.len() as u64);
                let before = items
                    .iter()
                    .filter(|&&(k, _)| {
                        area_index(k, areas.len() as u64) == a && orders(k) < orders(key)
                    })
                    .count();
                [
                    f64::from(areas[a][0]) + 112.0,
                    12.0 + 30.0 + before as f64 * 76.0,
                ]
            })
            .collect()
    };
    let both = [[0.0, 0.0, 400.0, 600.0], [400.0, 0.0, 400.0, 600.0]];
    let at: Vec<[f64; 2]> = items.iter().map(|&(_, item)| item_box(item)).collect();
    assert_eq!(at, expect(&|k| (k - 100) as u32, &both));
    assert!(
        at.iter().any(|c| c[0] < 400.0) && at.iter().any(|c| c[0] > 400.0),
        "both Areas hold cards: {at:?}"
    );
    let mut txn = Box::new(Txn {
        turn: 2,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Reorder {
        owner,
        rows: items
            .iter()
            .map(|&(key, _)| (key, (107 - key) as u32, [NO_GROUP, NO_GROUP]))
            .collect(),
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let want = expect(&|k| (107 - k) as u32, &both);
    let deadline = Instant::now() + PATIENCE;
    while items
        .iter()
        .map(|&(_, item)| item_box(item))
        .collect::<Vec<_>>()
        != want
    {
        assert!(Instant::now() < deadline, "the reorder was placed");
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut txn = Box::new(Txn {
        turn: 3,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Areas {
        owner,
        areas: vec![left],
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let want = expect(&|k| (107 - k) as u32, &[[0.0, 0.0, 400.0, 600.0]]);
    let deadline = Instant::now() + PATIENCE;
    while items
        .iter()
        .map(|&(_, item)| item_box(item))
        .collect::<Vec<_>>()
        != want
    {
        assert!(
            Instant::now() < deadline,
            "the cards joined the remaining Area"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_despawned_cards_row_is_given_back_and_the_next_card_takes_it() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(400.0, 300.0),
            [400.0, 300.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    let row = |key: u64, order: u32| SpawnRow {
        key,
        record: key,
        order,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    };
    let applied = |stage: &mut lince_stage::harness::StageHandle, before: u64| {
        let deadline = Instant::now() + PATIENCE;
        while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) <= before {
            assert!(Instant::now() < deadline, "applied");
            std::thread::sleep(Duration::from_millis(1));
        }
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    };
    let spawned = |content: &mut lince_wire::ContentEnds, batch: u32| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = content.ui_rx.recv() {
                if let UiEvent::Spawned {
                    batch: b, items, ..
                } = e
                    && b == batch
                {
                    return items;
                }
            }
            assert!(Instant::now() < deadline, "spawned");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let rows_shown = |stage: &mut lince_stage::harness::StageHandle| {
        let frames = stage.probe(0).expect("probe").frames;
        stage.send(StageCtl::Redraw { output: 0 });
        let deadline = Instant::now() + PATIENCE;
        loop {
            let p = stage.probe(0).expect("probe");
            if p.frames > frames {
                let mut rows: Vec<u32> = p.visible.iter().map(|v| v.0).collect();
                rows.sort_unstable();
                return rows;
            }
            assert!(Instant::now() < deadline, "a frame");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 1,
        rows: vec![row(10, 0), row(11, 1), row(12, 2)],
        mode: SpawnMode::AtSource,
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let items = spawned(&mut content, 1);
    let before = rows_shown(&mut stage);
    assert_eq!(before, vec![0, 1, 2, 3], "the owner and three cards");
    let t = stage.status.txns.load(std::sync::atomic::Ordering::Relaxed);
    let mut txn = Box::new(Txn {
        turn: 2,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Despawn {
        owner,
        keys: vec![11],
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    applied(&mut stage, t);
    let deadline = Instant::now() + PATIENCE;
    loop {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox {
            item: items[1].1,
            reply: tx,
        });
        if rx.recv_timeout(PATIENCE).expect("reply").is_none() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the despawned card has no placement any more"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(rows_shown(&mut stage), vec![0, 1, 3]);
    let mut txn = Box::new(Txn {
        turn: 3,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 2,
        rows: vec![row(13, 3)],
        mode: SpawnMode::AtSource,
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let fresh = spawned(&mut content, 2);
    assert_ne!(fresh[0].1, items[1].1, "a new item");
    assert_eq!(rows_shown(&mut stage), before, "it took row 2");
    stage.stop().expect("clean stop");
}
