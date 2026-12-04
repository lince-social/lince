//! The session's host events on a Stage with no GPU (the KMS host's P-1 … P-10, DS-20): outputs
//! that cannot present or change their mode, the session going inactive, tablet tools, and the
//! cursor the Stage drives. The test plays the host through `StageCtl::Host`.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::{CursorImage, CursorUpdate, HostEvent};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, NodeRef, PointerKind,
    PointerSource, Txn, UiEvent, button, hit_flags,
};
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// A card of 200 × 100 at the world origin (device (300, 190)–(500, 290) on the 800 × 480
/// output): a button over its left half (node 7, pointer cursor) and a drawing surface over its
/// right half (node 8, samples batched).
fn start(
    setup: impl FnOnce(&mut lince_stage::stage::Stage<lince_stage::host::null::NullHost>)
    + Send
    + 'static,
) -> (StageHandle, ContentEnds, ItemId) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, card) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        setup(s);
        card
    })
    .expect("stage");
    let map = Arc::new(HitMap::new(vec![
        HitRegion::rect(
            [0.0, 0.0, 100.0, 100.0],
            NodeRef(7),
            1,
            hit_flags::CLICK,
            CursorShape::Pointer,
        ),
        HitRegion::rect(
            [100.0, 0.0, 100.0, 100.0],
            NodeRef(8),
            1,
            hit_flags::WANTS_SAMPLES,
            CursorShape::Crosshair,
        ),
    ]));
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: card,
        hit: Some(map),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    wait("the map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1)
    });
    (stage, content, card)
}

fn wait(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if pred() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}");
}

fn drain(content: &mut ContentEnds, into: &mut Vec<UiEvent>) {
    while let Some(e) = content.ui_rx.recv() {
        into.push(e);
    }
}

fn frames(stage: &StageHandle) -> u64 {
    stage.status.frames[0].load(Ordering::Relaxed)
}

#[test]
fn an_output_that_cannot_present_composes_nothing_and_wakes_nothing_until_it_can() {
    let (mut stage, _content, _card) = start(|_| {});
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "idle");
    stage.send(StageCtl::Host(HostEvent::Presentable {
        output: 0,
        presentable: false,
    }));
    std::thread::sleep(Duration::from_millis(10));
    let (f0, w0) = (frames(&stage), stage.stats.wakes.load(Ordering::Relaxed));
    stage.send(StageCtl::Redraw { output: 0 });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(frames(&stage), f0, "nothing composed");
    let wakes = stage.stats.wakes.load(Ordering::Relaxed) - w0;
    assert!(wakes < 10, "the Stage slept: {wakes} wake-ups");
    stage.send(StageCtl::Host(HostEvent::Presentable {
        output: 0,
        presentable: true,
    }));
    wait("a frame", || frames(&stage) > f0);
    stage.stop().expect("clean stop");
}

#[test]
fn a_changed_output_takes_its_new_mode_and_scale() {
    let (mut stage, _content, _card) = start(|s| {
        let mut d = s.output_descs()[0].clone();
        d.width = 1000;
        d.height = 600;
        d.period_ns = 16_666_667;
        d.scale = 1.25;
        s.host_mut().set_output(0, d);
    });
    stage.send(StageCtl::Host(HostEvent::OutputChanged { output: 0 }));
    let outputs = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Outputs { reply: tx });
        rx.recv_timeout(PATIENCE).expect("outputs")
    };
    wait("the new mode", || {
        let d = &outputs(&mut stage)[0];
        (d.width, d.height, d.period_ns, d.scale) == (1000, 600, 16_666_667, 1.25)
    });
    let f0 = frames(&stage);
    wait("redrawn", || frames(&stage) > f0);
    stage.stop().expect("clean stop");
}

#[test]
fn going_inactive_cancels_a_press_and_ends_a_move_where_it_is() {
    let (mut stage, mut content, card) = start(|_| {});
    let mut evs = Vec::new();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Host(HostEvent::Session { active: false }));
    wait("the cancel", || {
        drain(&mut content, &mut evs);
        evs.iter().any(|e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Cancel, .. } if *item == card))
    });
    stage.send(StageCtl::Host(HostEvent::Session { active: true }));
    stage.send(StageCtl::EditMode { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [420.0, 250.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Host(HostEvent::Session { active: false }));
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 400.0],
        kind: PointerCtl::Motion,
    });
    let item_box = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE).expect("reply").expect("box")
    };
    wait("moved by the drag only", || {
        item_box(&mut stage).0 == [20.0, 10.0]
    });
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(
        item_box(&mut stage).0,
        [20.0, 10.0],
        "the move ended with the session"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_tablet_tip_presses_with_its_pen_and_a_drawing_surface_gets_its_samples_batched() {
    let (mut stage, mut content, card) = start(|_| {});
    let tablet = |tip: Option<bool>, proximity: Option<bool>, pos: [f64; 2], pressure: f32| {
        HostEvent::Tablet {
            output: 0,
            tool: 0x1234,
            proximity,
            tip,
            pos,
            pressure,
            tilt: [10.0, -5.0],
            rotation: 0.0,
            t_dev: lince_wire::now_ns(),
        }
    };
    stage.send(StageCtl::Host(tablet(
        None,
        Some(true),
        [350.0, 240.0],
        0.0,
    )));
    stage.send(StageCtl::Host(tablet(
        Some(true),
        None,
        [350.0, 240.0],
        0.6,
    )));
    stage.send(StageCtl::Host(tablet(
        Some(false),
        None,
        [350.0, 240.0],
        0.0,
    )));
    let mut evs = Vec::new();
    wait("press and release", || {
        drain(&mut content, &mut evs);
        evs.iter().any(|e| {
            matches!(
                e,
                UiEvent::Pointer {
                    kind: PointerKind::Release { .. },
                    ..
                }
            )
        })
    });
    let press = evs.iter().find_map(|e| match e {
        UiEvent::Pointer {
            item,
            node,
            source,
            kind: PointerKind::Press { .. },
            pen,
            local,
            ..
        } if *item == card => Some((*node, *source, *pen, *local)),
        _ => None,
    });
    let (node, source, pen, local) = press.expect("a press");
    assert_eq!(node, NodeRef(7));
    assert!(matches!(source, PointerSource::Tablet(_)));
    let pen = pen.expect("its pen sample");
    assert_eq!(
        (pen.pressure, pen.tilt, pen.pos),
        (0.6, [10.0, -5.0], local)
    );
    evs.clear();
    stage.send(StageCtl::Host(tablet(
        Some(true),
        None,
        [420.0, 240.0],
        0.5,
    )));
    for k in 1..=5 {
        stage.send(StageCtl::Host(tablet(
            None,
            None,
            [420.0 + k as f64, 240.0],
            0.5,
        )));
    }
    stage.send(StageCtl::Host(tablet(
        Some(false),
        Some(false),
        [425.0, 240.0],
        0.0,
    )));
    wait("the batch", || {
        drain(&mut content, &mut evs);
        evs.iter().any(|e| {
            matches!(
                e,
                UiEvent::Pointer {
                    kind: PointerKind::Release { .. },
                    ..
                }
            )
        })
    });
    let batched: usize = evs
        .iter()
        .map(|e| {
            if let UiEvent::PenSamples {
                item,
                node: NodeRef(8),
                samples,
            } = e
            {
                assert_eq!(*item, card);
                samples.len()
            } else {
                0
            }
        })
        .sum();
    assert_eq!(batched, 5, "every sample, none coalesced: {evs:?}");
    assert!(
        !evs.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Motion,
                node: NodeRef(8),
                ..
            }
        )),
        "no motion events besides the batch"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn the_cursor_follows_the_pointer_with_the_image_of_the_shape_under_it() {
    let image = |w: u32| CursorImage {
        width: w,
        height: w,
        hotspot: [1, 1],
        argb: Arc::from(vec![0xFF00_0000u32; (w * w) as usize]),
    };
    let (arrow, hand) = (image(24), image(32));
    let (a, h) = (arrow.clone(), hand.clone());
    let (mut stage, _content, _card) = start(move |s| {
        s.set_cursor_image(CursorShape::Default, Some(a));
        s.set_cursor_image(CursorShape::Pointer, Some(h));
    });
    let cursor = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Cursor {
            output: 0,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE).expect("cursor")
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(
        cursor(&mut stage),
        CursorUpdate::Image {
            width: 24,
            height: 24,
            hotspot: [1, 1],
            argb: arrow.argb.clone(),
            x: 100.0,
            y: 100.0
        }
    );
    assert_eq!(cursor(&mut stage), CursorUpdate::Unchanged, "given once");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [110.0, 105.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(
        cursor(&mut stage),
        CursorUpdate::Move { x: 110.0, y: 105.0 }
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 240.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(
        cursor(&mut stage),
        CursorUpdate::Image {
            width: 32,
            height: 32,
            hotspot: [1, 1],
            argb: hand.argb.clone(),
            x: 350.0,
            y: 240.0
        }
    );
    stage.send(StageCtl::Host(HostEvent::Session { active: false }));
    std::thread::sleep(Duration::from_millis(10));
    assert_eq!(cursor(&mut stage), CursorUpdate::Hide);
    stage.stop().expect("clean stop");
}
