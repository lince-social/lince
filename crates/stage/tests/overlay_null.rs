//! Overlay views on a Stage with no GPU: a screen layer over the canvas view of the same output
//! (one world unit per logical px from the output's top-left), through which the pointer falls
//! wherever it shows no item.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, NodeRef, PointerKind, Txn,
    UiEvent, button, hit_flags,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// The canvas (view 0, workspace 0, camera at the origin) with a card of 200 × 100 at the origin
/// (device (300, 190)–(500, 290)); the screen layer (view 1, workspace 1) with a bell of 80 × 40
/// whose top-left is at logical (20, 10).
fn start() -> (StageHandle, ContentEnds, ItemId, ItemId) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (card, bell)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let canvas = s.add_workspace();
        let screen = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let overlay = s.add_overlay_view(0, screen);
        assert_eq!(overlay, 1);
        let card = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        let bell = s
            .add_item(
                screen,
                Pose::flat(60.0, 30.0),
                [40.0, 20.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("bell");
        (card, bell)
    })
    .expect("stage");
    let body = |w: f32, h: f32, node: u32| {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, w, h],
            NodeRef(node),
            1,
            hit_flags::CLICK,
            CursorShape::Default,
        )]))
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: card,
        hit: Some(body(200.0, 100.0, 1)),
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: bell,
        hit: Some(body(80.0, 40.0, 2)),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: bell,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    (stage, content, card, bell)
}

fn press(stage: &mut StageHandle, pos: [f64; 2], btn: u32) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Press { button: btn },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Release { button: btn },
    });
}

fn next_press(content: &mut ContentEnds) -> Option<(ItemId, NodeRef, [f32; 2])> {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Pointer {
                item,
                node,
                kind: PointerKind::Press { .. },
                local,
                ..
            } = e
            {
                return Some((item, node, local));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[test]
fn an_overlay_shows_its_workspace_in_logical_px_from_the_outputs_top_left() {
    let (mut stage, _content, _card, _bell) = start();
    let p = stage.probe(1).expect("probe");
    assert_eq!(
        (p.centre, p.zoom),
        ([400.0, 240.0], 1.0),
        "800 × 480 at scale 1: the centre is half the output"
    );
    assert_eq!(p.visible.len(), 1, "the bell");
    stage.stop().expect("clean stop");
}

#[test]
fn the_pointer_takes_the_overlays_items_and_falls_through_everywhere_else() {
    let (mut stage, mut content, card, bell) = start();
    press(&mut stage, [60.0, 30.0], button::LEFT);
    assert_eq!(
        next_press(&mut content),
        Some((bell, NodeRef(2), [40.0, 20.0]))
    );
    press(&mut stage, [400.0, 240.0], button::LEFT);
    assert_eq!(
        next_press(&mut content),
        Some((card, NodeRef(1), [100.0, 50.0]))
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 400.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [650.0, 380.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [650.0, 380.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline && stage.probe(0).expect("probe").centre != [50.0, 20.0] {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        stage.probe(0).expect("probe").centre,
        [50.0, 20.0],
        "the canvas panned"
    );
    assert_eq!(
        stage.probe(1).expect("probe").centre,
        [400.0, 240.0],
        "the overlay stays"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 400.0],
        kind: PointerCtl::Wheel { steps: [0.0, -1.0] },
    });
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline && stage.probe(0).expect("probe").zoom == 1.0 {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!((stage.probe(0).expect("probe").zoom - 1.2).abs() < 1e-9);
    assert_eq!(stage.probe(1).expect("probe").zoom, 1.0);
    stage.stop().expect("clean stop");
}

#[test]
fn an_overlay_item_moves_in_the_overlays_own_space() {
    let (mut stage, _content, _card, bell) = start();
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom: 0.5,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [60.0, 30.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [90.0, 30.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [90.0, 30.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    let deadline = Instant::now() + PATIENCE;
    let mut at = [0.0, 0.0];
    while Instant::now() < deadline {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox {
            item: bell,
            reply: tx,
        });
        at = rx.recv_timeout(PATIENCE).expect("reply").expect("box").0;
        if at == [90.0, 30.0] {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(at, [90.0, 30.0]);
    stage.stop().expect("clean stop");
}
