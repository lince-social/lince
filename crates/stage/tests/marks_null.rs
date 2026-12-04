//! The marks stream on a Stage with no GPU (render's DR-56 on shell's DS-49): each selected row's
//! outline is a `Rect` drawn through the row's own root, the live rectangle's through a root of the
//! Stage's placed at its corner, all in one command of the ring form. The test plays Content.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::scene::streams::{OUTLINE_STYLE, RECT_ROOT_BASE};
use lince_stage::scene::types::{
    CmdClass, Kind, RING_STRIP_FIRST, RING_STRIP_VERTICES, prim_flags,
};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, Mods, NodeRef, Txn, UiEvent,
    button, hit_flags,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait: generous, because the machine is loaded; a passing run never waits
/// for it.
const PATIENCE: Duration = Duration::from_secs(30);

const KEY_ESC: u32 = 1;

/// View 0 on the origin at zoom 1 (device = world + (400, 240)): card A (row 0) of 200 × 100 at
/// world (−150, 0), device 150–350 × 190–290, and card B (row 1) at (150, 0), device 450–650.
fn start() -> (StageHandle, ContentEnds, [ItemId; 2], u8) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (items, ws)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let a = s
            .add_item(
                ws,
                Pose::flat(-150.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("a");
        let b = s
            .add_item(
                ws,
                Pose::flat(150.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("b");
        ([a, b], ws)
    })
    .expect("stage");
    let card = |n: u32| {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(n),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        )]))
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: items[0],
        hit: Some(card(10)),
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: items[1],
        hit: Some(card(20)),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[1],
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    (stage, content, items, ws)
}

fn selection(content: &mut ContentEnds) -> Vec<ItemId> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Selection { items, .. } = e {
                return items;
            }
        }
        assert!(Instant::now() < deadline, "a selection");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The ring-form commands of view 0's list and the outline prims it draws, once the Stage has
/// handled everything sent before and composed a frame after it.
fn rings(
    stage: &mut StageHandle,
) -> (
    Vec<lince_stage::scene::types::DrawCmd>,
    Vec<lince_wire::Prim>,
) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    let before = stage.probe(0).expect("view 0").frames;
    stage.send(StageCtl::Redraw { output: 0 });
    let deadline = Instant::now() + PATIENCE;
    let p = loop {
        let p = stage.probe(0).expect("view 0");
        if p.frames > before {
            break p;
        }
        assert!(Instant::now() < deadline, "a frame after the input");
        std::thread::sleep(Duration::from_millis(1));
    };
    let cmds = p
        .commands
        .iter()
        .copied()
        .filter(|c| c.class() == CmdClass::Rings)
        .collect();
    let prims = p
        .prims
        .iter()
        .copied()
        .filter(|q| q.style_id() == OUTLINE_STYLE)
        .collect();
    (cmds, prims)
}

#[test]
fn the_selection_is_drawn_as_rings_through_its_rows_and_the_live_rectangle_through_its_own_root() {
    let (mut stage, mut content, [a, b], ws) = start();
    let (cmds, prims) = rings(&mut stage);
    assert!(
        cmds.is_empty() && prims.is_empty(),
        "nothing selected, nothing drawn"
    );

    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [250.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [250.0, 240.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    assert_eq!(selection(&mut content), vec![a]);
    let (cmds, prims) = rings(&mut stage);
    assert_eq!(cmds.len(), 1, "one command for the whole stream");
    assert_eq!(
        (
            cmds[0].vertex_count,
            cmds[0].first_vertex,
            cmds[0].instance_count
        ),
        (RING_STRIP_VERTICES, RING_STRIP_FIRST, 1)
    );
    assert_eq!(prims.len(), 1);
    assert_eq!(
        (prims[0].node, prims[0].a, prims[0].kind_bits()),
        (0, [0.0, 0.0, 200.0, 100.0], Kind::Rect as u32)
    );
    assert_ne!(
        prims[0].flags() & prim_flags::ROOT_DIRECT,
        0,
        "through the row's own root: it follows the row"
    );

    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 150.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Motion,
    });
    let (cmds, prims) = rings(&mut stage);
    assert_eq!(cmds.iter().map(|c| c.instance_count).sum::<u32>(), 3);
    assert_eq!(prims.len(), 3);
    let mut rows: Vec<u32> = prims[..2].iter().map(|q| q.node).collect();
    rows.sort_unstable();
    assert_eq!(rows, vec![0, 1]);
    assert_eq!(
        (prims[2].node, prims[2].a),
        (RECT_ROOT_BASE + ws as u32, [0.0, 0.0, 600.0, 180.0]),
        "the rectangle, from its corner"
    );

    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let mut got = selection(&mut content);
    got.sort_unstable();
    let mut want = vec![a, b];
    want.sort_unstable();
    assert_eq!(got, want);
    let (_, prims) = rings(&mut stage);
    assert_eq!(prims.len(), 2);

    stage.send(StageCtl::RawKey {
        code: KEY_ESC,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::RawKey {
        code: KEY_ESC,
        pressed: false,
        t_dev: lince_wire::now_ns(),
    });
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    let (cmds, prims) = rings(&mut stage);
    assert!(cmds.is_empty() && prims.is_empty());
    stage.stop().expect("clean stop");
}
