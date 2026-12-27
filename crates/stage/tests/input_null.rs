use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{HitProbe, PointerCtl, ProgramEv};
use lince_stage::surfaces::TreeSurface;
use lince_wire::{
    ContentEnds, CursorShape, FocusChange, FocusRequest, HitMap, HitRegion, ItemId, ItemUpdate,
    NodeRef, PointerKind, Txn, UiEvent, button, hit_flags,
};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

fn start() -> (StageHandle, ContentEnds, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, item) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("item")
    })
    .expect("stage");
    (stage, content, item)
}

fn send_txn(content: &mut ContentEnds, turn: u64, covers: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn {
        turn,
        covers_input: covers,
        ..Default::default()
    });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

fn map(g: u32) -> Arc<HitMap> {
    Arc::new(HitMap::new(vec![
        HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(1),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        ),
        HitRegion::rect(
            [20.0, 20.0, 60.0, 30.0],
            NodeRef(7),
            g,
            hit_flags::CLICK | hit_flags::FOCUSABLE,
            CursorShape::Pointer,
        ),
    ]))
}

fn events(
    content: &mut ContentEnds,
    timeout: Duration,
    mut stop: impl FnMut(&UiEvent) -> bool,
) -> Vec<UiEvent> {
    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            let done = stop(&e);
            out.push(e);
            if done {
                return out;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    out
}

fn hit_probe(stage: &mut StageHandle, item: ItemId) -> HitProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    rx.recv_timeout(PATIENCE).expect("probe")
}

fn wait(stage: &mut StageHandle, what: &str, mut pred: impl FnMut(&mut StageHandle) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if pred(stage) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}");
}

fn flips(stage: &StageHandle) -> u64 {
    stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed)
}

fn on_screen(stage: &mut StageHandle, item: ItemId, turn: u64) {
    wait(stage, "the map reached the screen", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        hit_probe(s, item).flipped_turn[0] >= turn
    });
}

fn flipped_after(stage: &mut StageHandle) {
    hit_probe(stage, 0);
    let f0 = flips(stage);
    wait(stage, "a frame composed after it flipped", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        flips(s) >= f0 + 2
    });
}

fn heard(stage: &mut StageHandle, content: &mut ContentEnds) -> Vec<UiEvent> {
    hit_probe(stage, 0);
    hit_probe(stage, 0);
    let mut out = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        out.push(e);
    }
    out
}

fn presentable(stage: &mut StageHandle, on: bool) {
    stage.send(StageCtl::Host(lince_stage::host::HostEvent::Presentable {
        output: 0,
        presentable: on,
    }));
}

#[test]
fn a_press_reaches_the_control_under_the_pointer_with_its_generation_and_focuses_the_item() {
    let (mut stage, mut content, item) = start();
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(map(3)),
            ..Default::default()
        })
    });
    wait(&mut stage, "the map arrives", |s| {
        hit_probe(s, item).maps.len() == 1
    });
    on_screen(&mut stage, item, 1);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [330.0, 220.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [331.0, 220.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Release { .. },
                ..
            }
        )
    });
    assert!(
        ev.iter()
            .any(|e| matches!(e, UiEvent::Focus { item: i, gained: true, .. } if *i == item)),
        "click-to-focus: {ev:?}"
    );
    let press = ev.iter().find_map(|e| match e {
        UiEvent::Pointer {
            item: i,
            node,
            bind_gen,
            kind: PointerKind::Press { button: b, .. },
            local,
            ..
        } => Some((*i, *node, *bind_gen, *b, *local)),
        _ => None,
    });
    let (i, node, g, b, local) = press.expect("a press");
    assert_eq!((i, node, g, b), (item, NodeRef(7), 3, button::LEFT));
    assert!(
        (local[0] - 30.0).abs() < 0.01 && (local[1] - 30.0).abs() < 0.01,
        "local {local:?}"
    );
    let release = ev.iter().find_map(|e| match e {
        UiEvent::Pointer {
            node,
            bind_gen,
            kind: PointerKind::Release { .. },
            ..
        } => Some((*node, *bind_gen)),
        _ => None,
    });
    assert_eq!(
        release,
        Some((NodeRef(7), 3)),
        "the release follows the press (implicit grab)"
    );
    assert_eq!(hit_probe(&mut stage, item).focus_item, Some(item));
    stage.stop().expect("clean stop");
}

#[test]
fn context_click_opens_a_menu_but_a_right_drag_moves_the_item() {
    let (mut stage, mut content, item) = start();
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0., 0., 200., 100.],
                NodeRef(7),
                3,
                hit_flags::CLICK | hit_flags::DRAG | hit_flags::CONTEXT,
                CursorShape::Text,
            )]))),
            ..Default::default()
        })
    });
    on_screen(&mut stage, item, 1);
    let right = |stage: &mut StageHandle, end: [f64; 2]| {
        for (pos, kind) in [
            (
                [400., 240.],
                PointerCtl::Press {
                    button: button::RIGHT,
                },
            ),
            (end, PointerCtl::Motion),
            (
                end,
                PointerCtl::Release {
                    button: button::RIGHT,
                },
            ),
        ] {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            });
        }
    };
    right(&mut stage, [401., 240.]);
    let is_menu = |ev: &UiEvent| {
        matches!(ev, UiEvent::Pointer {
        item: target, node: NodeRef(7), bind_gen: 3, kind: PointerKind::Context, ..
    } if *target == item)
    };
    let clicks = events(&mut content, PATIENCE, is_menu);
    assert!(clicks.iter().any(is_menu), "{clicks:?}");
    assert!(!clicks.iter().any(|e| matches!(
        e,
        UiEvent::Pointer {
            kind: PointerKind::Press { .. },
            ..
        }
    )));
    right(&mut stage, [430., 250.]);
    wait(&mut stage, "right drag moves the item", |stage| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).unwrap().unwrap().0 == [30., 10.]
    });
    assert!(!heard(&mut stage, &mut content).iter().any(is_menu));
    stage.stop().expect("clean stop");
}

#[test]
fn a_card_click_opens_it_and_a_left_drag_only_moves_it() {
    let (mut stage, mut content, item) = start();
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0., 0., 200., 100.],
                NodeRef(7),
                3,
                hit_flags::CLICK | hit_flags::DRAG | hit_flags::MOVE_ON_DRAG,
                CursorShape::Text,
            )]))),
            ..Default::default()
        })
    });
    on_screen(&mut stage, item, 1);
    let left = |stage: &mut StageHandle, end: [f64; 2]| {
        for (pos, kind) in [
            (
                [400., 240.],
                PointerCtl::Press {
                    button: button::LEFT,
                },
            ),
            (end, PointerCtl::Motion),
            (
                end,
                PointerCtl::Release {
                    button: button::LEFT,
                },
            ),
        ] {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            });
        }
    };
    left(&mut stage, [401., 240.]);
    let clicked = |event: &UiEvent| {
        matches!(event, UiEvent::Pointer {
        item: target, node: NodeRef(7), bind_gen: 3, kind: PointerKind::Release { button: button::LEFT }, ..
    } if *target == item)
    };
    assert!(events(&mut content, PATIENCE, clicked).iter().any(clicked));
    left(&mut stage, [430., 250.]);
    wait(&mut stage, "drag moves the card", |stage| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).unwrap().unwrap().0 == [30., 10.]
    });
    assert!(!heard(&mut stage, &mut content).iter().any(clicked));
    stage.stop().expect("clean stop");
}

#[test]
fn the_wheel_zooms_by_1_2_per_step_around_the_pointer_over_the_background() {
    let (mut stage, _content, _item) = start();
    let p0 = stage.probe(0).expect("probe");
    assert_eq!((p0.centre, p0.zoom), ([0.0, 0.0], 1.0));
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 100.0],
        kind: PointerCtl::Wheel { steps: [0.0, -1.0] },
    });
    wait(&mut stage, "zoomed", |s| {
        s.probe(0).is_some_and(|p| (p.zoom - 1.2).abs() < 1e-9)
    });
    let p = stage.probe(0).expect("probe");
    let world = [
        p.centre[0] + (700.0 - 400.0) / p.zoom,
        p.centre[1] + (100.0 - 240.0) / p.zoom,
    ];
    assert!(
        (world[0] - 300.0).abs() < 1e-6 && (world[1] + 140.0).abs() < 1e-6,
        "{world:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_press_on_the_background_pans_from_the_press() {
    let (mut stage, _content, _item) = start();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [150.0, 120.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [150.0, 120.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait(&mut stage, "panned", |s| {
        s.probe(0)
            .is_some_and(|p| (p.centre[0] + 50.0).abs() < 1e-6 && (p.centre[1] + 20.0).abs() < 1e-6)
    });
    stage.stop().expect("clean stop");
}

#[test]
fn keys_content_passed_on_after_handing_focus_to_a_program_reach_the_program_in_order() {
    let (mut stage, mut content, item) = start();
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(300.0, 0.0),
        size: [100.0, 100.0],
        tree: vec![TreeSurface {
            surface: 4,
            offset: [0.0, 0.0],
            size: [100.0, 100.0],
        }],
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("window");
    stage.send(StageCtl::Focus { item });
    for ch in ['a', 'b', 'c'] {
        stage.send(StageCtl::Key {
            code: ch as u32,
            t_dev: lince_wire::now_ns(),
        });
    }
    let ev = events(
        &mut content,
        PATIENCE,
        |e| matches!(e, UiEvent::Key { text: Some(t), .. } if &**t == "c"),
    );
    let seqs: Vec<u64> = ev
        .iter()
        .filter_map(|e| {
            if let UiEvent::Key { seq, .. } = e {
                Some(*seq)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(seqs.len(), 3, "{ev:?}");
    send_txn(&mut content, 1, seqs[2], |t| {
        t.focus_change = Some(FocusChange {
            to: FocusRequest::Window(window),
            at_seq: seqs[0],
        })
    });
    let deadline = Instant::now() + PATIENCE;
    let mut got = Vec::new();
    while Instant::now() < deadline && got.len() < 2 {
        got = stage
            .status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .filter_map(|p| {
                if let ProgramEv::Key { text, .. } = &p.ev {
                    text.clone()
                } else {
                    None
                }
            })
            .collect();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        got,
        vec![Box::<str>::from("b"), Box::<str>::from("c")],
        "re-sent to the program, in order"
    );
    assert_eq!(hit_probe(&mut stage, item).focus_window, Some(window));
    stage.send(StageCtl::Key {
        code: 'd' as u32,
        t_dev: lince_wire::now_ns(),
    });
    wait(&mut stage, "d to the program", |s| {
        s.status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .any(|p| matches!(&p.ev, ProgramEv::Key { text: Some(t), .. } if &**t == "d"))
    });
    send_txn(&mut content, 2, seqs[2], |t| t.focused = Some(Some(item)));
    wait(&mut stage, "the program yields focus to content", |s| {
        s.status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .any(|p| p.window == window && matches!(p.ev, ProgramEv::Focus { gained: false, .. }))
    });
    let focus: Vec<_> = stage
        .status
        .program_input
        .lock()
        .expect("input")
        .iter()
        .filter_map(|p| match p.ev {
            ProgramEv::Focus { gained, .. } if p.window == window => Some(gained),
            _ => None,
        })
        .collect();
    assert_eq!(focus, [true, false]);
    assert_eq!(hit_probe(&mut stage, item).focus_item, Some(item));
    stage.stop().expect("clean stop");
}

#[test]
fn focus_with_follow_slides_the_camera_to_the_item() {
    use lince_wire::time::test_clock::VirtualClock;
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let clock = VirtualClock::new();
    let cfg = NullStageConfig {
        clock: Some(clock.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, _grants, far) = spawn_null(cfg, ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("item");
        s.add_item(
            ws,
            Pose::flat(600.0, 300.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("item")
    })
    .expect("stage");
    stage.send(StageCtl::FocusFollow { item: far });
    let period = NullStageConfig::default().outputs[0].period_ns;
    let (mut on_the_way, mut last) = (0, [0.0, 0.0]);
    for _ in 0..480 {
        assert!(stage.step_clock(period), "the Stage answers");
        let centre = stage.probe(0).expect("probe").centre;
        assert!(
            centre[0] <= 600.0 + 0.6 && centre[1] <= 300.0 + 0.6,
            "no overshoot: {centre:?}"
        );
        assert!(
            centre[0] >= last[0] && centre[1] >= last[1],
            "never back: {centre:?} after {last:?}"
        );
        if centre != last && centre[0] > 10.0 && centre[0] < 590.0 {
            on_the_way += 1;
        }
        last = centre;
        if (centre[0] - 600.0).abs() < 0.6 && (centre[1] - 300.0).abs() < 0.6 {
            break;
        }
    }
    assert!(
        on_the_way >= 60,
        "sliding, not jumping: {on_the_way} frames between the start and the item (last {last:?})"
    );
    assert!(
        (last[0] - 600.0).abs() < 0.6 && (last[1] - 300.0).abs() < 0.6,
        "arrived: {last:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn an_items_empty_interior_lets_presses_through_to_the_background_and_its_regions_take_them() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, area) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [300.0, 200.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("area")
    })
    .expect("stage");
    let title = Arc::new(HitMap::new(vec![HitRegion::rect(
        [0.0, 0.0, 600.0, 40.0],
        NodeRef(9),
        2,
        hit_flags::CLICK,
        CursorShape::Default,
    )]));
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item: area,
            hit: Some(title),
            ..Default::default()
        })
    });
    wait(&mut stage, "the map arrives", |s| {
        hit_probe(s, area).maps.len() == 1
    });
    on_screen(&mut stage, area, 1);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 300.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [430.0, 300.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [430.0, 300.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait(&mut stage, "panned", |s| {
        s.probe(0)
            .is_some_and(|p| (p.centre[0] + 30.0).abs() < 1e-6)
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 60.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 60.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Release { .. },
                ..
            }
        )
    });
    assert!(
        ev.iter().any(|e| matches!(e, UiEvent::Pointer { item, node: NodeRef(9), bind_gen: 2, kind: PointerKind::Press { .. }, .. } if *item == area)),
        "the title region takes the press: {ev:?}"
    );
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                node: NodeRef(0),
                ..
            }
        )),
        "no press reached the interior"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_wheel_over_a_lists_empty_tail_scrolls_the_list_and_presses_pass_through_its_scroll_region() {
    use lince_wire::PropPatch;
    let (mut stage, mut content, item) = start();
    let map = Arc::new(HitMap::new(vec![
        HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(1),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        ),
        HitRegion {
            node: 300,
            ..HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(50),
                1,
                hit_flags::SCROLL_Y,
                CursorShape::Default,
            )
        },
        HitRegion {
            node: 300,
            ..HitRegion::rect(
                [0.0, 0.0, 200.0, 30.0],
                NodeRef(51),
                4,
                hit_flags::CLICK,
                CursorShape::Pointer,
            )
        },
    ]));
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            props: vec![
                PropPatch::Add {
                    slot: 300,
                    parent: 0,
                    xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    flags: 0,
                    opacity: 1.0,
                },
                PropPatch::Scroll {
                    slot: 300,
                    viewport: [0.0, 0.0, 200.0, 100.0],
                    content: [200.0, 400.0],
                },
            ],
            hit: Some(map),
            ..Default::default()
        })
    });
    wait(&mut stage, "the map arrives", |s| {
        hit_probe(s, item).maps.len() == 1
    });
    on_screen(&mut stage, item, 1);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 270.0],
        kind: PointerCtl::Wheel { steps: [0.0, 1.0] },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(e, UiEvent::Scroll { .. })
    });
    assert!(
        ev.iter()
            .any(|e| matches!(e, UiEvent::Scroll { slot: 300, offset, .. } if offset[1] == 24.0)),
        "the list scrolled 24 px: {ev:?}"
    );
    assert_eq!(stage.probe(0).expect("probe").zoom, 1.0, "never a zoom");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 270.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Press { .. },
                ..
            }
        )
    });
    assert!(
        ev.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                node: NodeRef(1),
                kind: PointerKind::Press { .. },
                ..
            }
        )),
        "the body took the press: {ev:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_wheel_over_a_region_that_asks_for_it_reaches_content_with_its_node_and_never_zooms() {
    let (mut stage, mut content, item) = start();
    let map = Arc::new(HitMap::new(vec![
        HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(1),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        ),
        HitRegion::rect(
            [20.0, 20.0, 160.0, 60.0],
            NodeRef(12),
            5,
            hit_flags::CLICK | hit_flags::WHEEL,
            CursorShape::Default,
        ),
    ]));
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(map),
            ..Default::default()
        })
    });
    wait(&mut stage, "the map arrives", |s| {
        hit_probe(s, item).maps.len() == 1
    });
    on_screen(&mut stage, item, 1);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Wheel { steps: [0.0, -1.0] },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Wheel { .. },
                ..
            }
        )
    });
    let wheel = ev.iter().find_map(|e| match e {
        UiEvent::Pointer {
            item: i,
            node,
            bind_gen,
            kind: PointerKind::Wheel { delta, steps },
            local,
            ..
        } => Some((*i, *node, *bind_gen, *delta, *steps, *local)),
        _ => None,
    });
    assert_eq!(
        wheel,
        Some((
            item,
            NodeRef(12),
            5,
            [0.0, -24.0],
            [0.0, -1.0],
            [100.0, 50.0]
        )),
        "{ev:?}"
    );
    assert_eq!(stage.probe(0).expect("probe").zoom, 1.0, "never a zoom");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [310.0, 200.0],
        kind: PointerCtl::Wheel { steps: [0.0, -1.0] },
    });
    let ev = heard(&mut stage, &mut content);
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Wheel { .. },
                ..
            }
        )),
        "{ev:?}"
    );
    assert_eq!(stage.probe(0).expect("probe").zoom, 1.0);
    stage.stop().expect("clean stop");
}

#[test]
fn the_wheel_ends_on_the_topmost_opaque_item_and_never_scrolls_a_list_below_it() {
    use lince_wire::PropPatch;
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (list, card)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let list = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("list");
        let card = s
            .add_item(
                ws,
                Pose::flat(100.0, 0.0),
                [100.0, 25.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        (list, card)
    })
    .expect("stage");
    let list_map = Arc::new(HitMap::new(vec![HitRegion {
        node: 300,
        ..HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(50),
            1,
            hit_flags::SCROLL_Y,
            CursorShape::Default,
        )
    }]));
    let card_map = Arc::new(HitMap::new(vec![HitRegion::rect(
        [0.0, 0.0, 200.0, 50.0],
        NodeRef(1),
        1,
        hit_flags::DRAG,
        CursorShape::Default,
    )]));
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item: list,
            props: vec![
                PropPatch::Add {
                    slot: 300,
                    parent: 0,
                    xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    flags: 0,
                    opacity: 1.0,
                },
                PropPatch::Scroll {
                    slot: 300,
                    viewport: [0.0, 0.0, 200.0, 100.0],
                    content: [200.0, 400.0],
                },
            ],
            hit: Some(list_map),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(card_map),
            ..Default::default()
        });
    });
    wait(&mut stage, "the maps arrive", |s| {
        hit_probe(s, card).maps.len() == 1 && hit_probe(s, list).maps.len() == 1
    });
    on_screen(&mut stage, card, 1);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [450.0, 240.0],
        kind: PointerCtl::Wheel { steps: [0.0, 1.0] },
    });
    let ev = heard(&mut stage, &mut content);
    assert!(
        !ev.iter().any(|e| matches!(e, UiEvent::Scroll { .. })),
        "the card is on top: {ev:?}"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 240.0],
        kind: PointerCtl::Wheel { steps: [0.0, 1.0] },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(e, UiEvent::Scroll { .. })
    });
    assert!(
        ev.iter()
            .any(|e| matches!(e, UiEvent::Scroll { slot: 300, .. })),
        "{ev:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn content_moves_the_stages_focus_to_another_item_and_the_next_keys_follow() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (panel, bell)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let panel = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("panel");
        let bell = s
            .add_item(
                ws,
                Pose::flat(300.0, 0.0),
                [20.0, 20.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("bell");
        (panel, bell)
    })
    .expect("stage");
    stage.send(StageCtl::Focus { item: panel });
    wait(&mut stage, "the panel has focus", |s| {
        hit_probe(s, panel).focus_item == Some(panel)
    });
    send_txn(&mut content, 1, 0, |t| t.focused = Some(Some(bell)));
    wait(&mut stage, "the bell has focus", |s| {
        hit_probe(s, bell).focus_item == Some(bell)
    });
    stage.send(StageCtl::Key {
        code: 'x' as u32,
        t_dev: lince_wire::now_ns(),
    });
    let ev = events(&mut content, PATIENCE, |e| matches!(e, UiEvent::Key { .. }));
    assert!(
        ev.iter()
            .any(|e| matches!(e, UiEvent::Key { item, .. } if *item == bell)),
        "the key is addressed to the bell: {ev:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_press_right_after_the_wheel_acts_on_the_row_the_screen_still_shows() {
    use lince_stage::host::headless::HeadlessOutput;
    use lince_wire::PropPatch;
    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput {
            name: "slow".into(),
            width: 800,
            height: 480,
            period_ns: 100_000_000,
            scale: 1.0,
            phase_offset_ns: 0,
        }],
        ..NullStageConfig::default()
    };
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, item) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("item")
    })
    .expect("stage");
    let mut regions = vec![HitRegion {
        node: 300,
        ..HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(50),
            1,
            hit_flags::SCROLL_Y,
            CursorShape::Default,
        )
    }];
    for k in 0..20u32 {
        regions.push(HitRegion {
            node: 300,
            ..HitRegion::rect(
                [0.0, 30.0 * k as f32, 200.0, 30.0],
                NodeRef(100 + k),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            )
        });
    }
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            props: vec![
                PropPatch::Add {
                    slot: 300,
                    parent: 0,
                    xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    flags: 0,
                    opacity: 1.0,
                },
                PropPatch::Scroll {
                    slot: 300,
                    viewport: [0.0, 0.0, 200.0, 100.0],
                    content: [200.0, 600.0],
                },
            ],
            hit: Some(Arc::new(HitMap::new(regions))),
            ..Default::default()
        })
    });
    wait(&mut stage, "the list reached the screen", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        let p = hit_probe(s, item);
        !p.maps.is_empty() && p.flipped_turn[0] >= 1
    });
    assert!(stage.settle(Duration::from_millis(250), PATIENCE), "idle");
    let pressed = |content: &mut ContentEnds| {
        let ev = events(content, PATIENCE, |e| {
            matches!(
                e,
                UiEvent::Pointer {
                    kind: PointerKind::Press { .. },
                    ..
                }
            )
        });
        ev.iter().find_map(|e| {
            if let UiEvent::Pointer {
                node,
                kind: PointerKind::Press { .. },
                ..
            } = e
            {
                Some(*node)
            } else {
                None
            }
        })
    };
    presentable(&mut stage, false);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 205.0],
        kind: PointerCtl::Wheel { steps: [0.0, 1.0] },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 205.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    assert_eq!(
        pressed(&mut content),
        Some(NodeRef(100)),
        "the row the screen showed"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 205.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    presentable(&mut stage, true);
    flipped_after(&mut stage);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 205.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    assert_eq!(
        pressed(&mut content),
        Some(NodeRef(101)),
        "now the screen shows row 1 there"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_press_right_after_the_camera_moves_acts_on_what_the_flipped_frame_showed() {
    use lince_stage::host::headless::HeadlessOutput;
    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput {
            name: "slow".into(),
            width: 800,
            height: 480,
            period_ns: 100_000_000,
            scale: 1.0,
            phase_offset_ns: 0,
        }],
        ..NullStageConfig::default()
    };
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (near, far)) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let near = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("item");
        let far = s
            .add_item(
                ws,
                Pose::flat(2000.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("item");
        (near, far)
    })
    .expect("stage");
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item: near,
            hit: Some(map(1)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: far,
            hit: Some(map(1)),
            ..Default::default()
        });
    });
    wait(&mut stage, "the maps reached the screen", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        hit_probe(s, near).flipped_turn[0] >= 1
    });
    assert!(stage.settle(Duration::from_millis(250), PATIENCE), "idle");
    let pressed = |content: &mut ContentEnds| {
        let ev = events(content, PATIENCE, |e| {
            matches!(
                e,
                UiEvent::Pointer {
                    kind: PointerKind::Press { .. },
                    ..
                }
            )
        });
        ev.iter().find_map(|e| {
            if let UiEvent::Pointer {
                item,
                node,
                kind: PointerKind::Press { .. },
                ..
            } = e
            {
                Some((*item, *node))
            } else {
                None
            }
        })
    };
    presentable(&mut stage, false);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [2000.0, 0.0],
        zoom: 1.0,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [330.0, 215.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    assert_eq!(
        pressed(&mut content),
        Some((near, NodeRef(7))),
        "what the screen showed"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [330.0, 215.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    presentable(&mut stage, true);
    flipped_after(&mut stage);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [330.0, 215.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    assert_eq!(
        pressed(&mut content),
        Some((far, NodeRef(7))),
        "now the far card is there"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_row_scrolled_out_of_its_viewport_is_never_hit_and_the_press_falls_through() {
    use lince_wire::PropPatch;
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (c, a)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let c = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 100.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("c");
        let a = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 100.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("a");
        (c, a)
    })
    .expect("stage");
    let clip = lince_wire::slots::CLIP;
    let mut regions = vec![HitRegion {
        node: 300,
        ..HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(50),
            1,
            hit_flags::SCROLL_Y,
            CursorShape::Default,
        )
    }];
    for k in 0..20u32 {
        regions.push(HitRegion {
            node: 300,
            clip,
            parent: 0,
            ..HitRegion::rect(
                [0.0, 30.0 * k as f32, 200.0, 30.0],
                NodeRef(100 + k),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            )
        });
    }
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item: c,
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0.0, 0.0, 200.0, 200.0],
                NodeRef(99),
                1,
                hit_flags::CLICK,
                CursorShape::Default,
            )]))),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: a,
            props: vec![
                PropPatch::Add {
                    slot: 300,
                    parent: 0,
                    xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    flags: 0,
                    opacity: 1.0,
                },
                PropPatch::Scroll {
                    slot: 300,
                    viewport: [0.0, 0.0, 200.0, 100.0],
                    content: [200.0, 600.0],
                },
                PropPatch::AddClip {
                    slot: clip,
                    node: 0,
                    rect: [0.0, 0.0, 200.0, 100.0],
                    radii: [0.0; 4],
                    parent: 0,
                },
            ],
            hit: Some(Arc::new(HitMap::new(regions))),
            ..Default::default()
        });
    });
    wait(&mut stage, "the maps reached the screen", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        let p = hit_probe(s, a);
        !p.maps.is_empty() && p.flipped_turn[0] >= 1
    });
    let pressed = |stage: &mut StageHandle, content: &mut ContentEnds, pos: [f64; 2]| {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Press {
                button: button::LEFT,
            },
        });
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Release {
                button: button::LEFT,
            },
        });
        let ev = events(content, PATIENCE, |e| {
            matches!(
                e,
                UiEvent::Pointer {
                    kind: PointerKind::Press { .. },
                    ..
                }
            )
        });
        ev.iter().find_map(|e| {
            if let UiEvent::Pointer {
                item,
                node,
                kind: PointerKind::Press { .. },
                ..
            } = e
            {
                Some((*item, *node))
            } else {
                None
            }
        })
    };
    assert_eq!(
        pressed(&mut stage, &mut content, [400.0, 190.0]),
        Some((a, NodeRef(101)))
    );
    assert_eq!(
        pressed(&mut stage, &mut content, [400.0, 290.0]),
        Some((c, NodeRef(99)))
    );
    stage.stop().expect("clean stop");
}

#[test]
fn an_item_without_a_hit_map_is_opaque_over_its_box_but_lets_the_wheel_zoom() {
    let (mut stage, mut content, item) = start();
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "idle");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [450.0, 240.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [450.0, 240.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Press { .. },
                ..
            }
        )
    });
    assert!(ev.iter().any(|e| matches!(e, UiEvent::Pointer { item: i, node: NodeRef(0), kind: PointerKind::Press { .. }, .. } if *i == item)), "the body took it: {ev:?}");
    assert_eq!(stage.probe(0).expect("probe").centre, [0.0, 0.0], "no pan");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [430.0, 250.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [430.0, 250.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    let item_box = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("reply").expect("box")
    };
    wait(&mut stage, "moved", |s| item_box(s).0 == [30.0, 10.0]);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [430.0, 250.0],
        kind: PointerCtl::Wheel { steps: [0.0, -1.0] },
    });
    wait(&mut stage, "zoomed", |s| {
        (s.probe(0).expect("probe").zoom - 1.2).abs() < 1e-9
    });
    stage.stop().expect("clean stop");
}

#[test]
fn below_live_an_item_is_its_body_where_its_map_takes_the_pointer_and_over_its_box_when_the_map_is_empty()
 {
    let (mut stage, mut content, item) = start();
    let presses = |stage: &mut StageHandle, content: &mut ContentEnds| {
        heard(stage, content)
            .into_iter()
            .filter_map(|e| match e {
                UiEvent::Pointer {
                    item: i,
                    node,
                    kind: PointerKind::Press { .. },
                    ..
                } => Some((i, node)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let click = |stage: &mut StageHandle, pos: [f64; 2]| {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Press {
                button: button::LEFT,
            },
        });
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Release {
                button: button::LEFT,
            },
        });
    };
    let shown = |stage: &mut StageHandle, turn: u64| {
        wait(stage, "the map reached the screen", |s| {
            s.send(StageCtl::Redraw { output: 0 });
            hit_probe(s, item).flipped_turn[0] >= turn
        });
    };
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(map(3)),
            ..Default::default()
        })
    });
    shown(&mut stage, 1);
    click(&mut stage, [350.0, 225.0]);
    assert_eq!(presses(&mut stage, &mut content), vec![(item, NodeRef(7))]);
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom: 0.3,
    });
    flipped_after(&mut stage);
    click(&mut stage, [385.0, 235.0]);
    assert_eq!(presses(&mut stage, &mut content), vec![(item, NodeRef(0))]);
    send_txn(&mut content, 2, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(Arc::new(HitMap::empty())),
            ..Default::default()
        })
    });
    shown(&mut stage, 2);
    click(&mut stage, [400.0, 240.0]);
    assert_eq!(presses(&mut stage, &mut content), vec![(item, NodeRef(0))]);
    let band =
        |r: [f32; 4]| HitRegion::rect(r, NodeRef(1), 1, hit_flags::DRAG, CursorShape::Default);
    let frame = HitMap::new(vec![
        band([0.0, 0.0, 200.0, 10.0]),
        band([0.0, 90.0, 200.0, 10.0]),
        band([0.0, 10.0, 10.0, 80.0]),
        band([190.0, 10.0, 10.0, 80.0]),
    ]);
    send_txn(&mut content, 3, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(Arc::new(frame)),
            ..Default::default()
        })
    });
    shown(&mut stage, 3);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [440.0, 240.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [440.0, 240.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait(&mut stage, "panned through the frame's interior", |s| {
        s.probe(0).expect("probe").centre[0] < -50.0
    });
    assert_eq!(
        presses(&mut stage, &mut content),
        vec![],
        "the interior took no press"
    );
    flipped_after(&mut stage);
    click(&mut stage, [411.5, 240.0]);
    assert_eq!(
        presses(&mut stage, &mut content).len(),
        1,
        "the band is the body"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_value_control_follows_the_pointer_and_content_hears_begin_moves_and_end() {
    use lince_wire::{ValuePhase, ValueTrack};
    let (mut stage, mut content, item) = start();
    let track = ValueTrack {
        target: NodeRef(5),
        axes: [true, false],
        thumb: 0,
        at0: [0.0, 0.0],
        at1: [150.0, 0.0],
        steps: [0, 0],
    };
    let map = HitMap::with_values(
        vec![
            HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [20.0, 40.0, 160.0, 20.0],
                NodeRef(5),
                4,
                hit_flags::VALUE | hit_flags::FOCUSABLE,
                CursorShape::Pointer,
            ),
        ],
        vec![track],
    );
    send_txn(&mut content, 1, 0, |t| {
        t.items.push(ItemUpdate {
            item,
            hit: Some(Arc::new(map)),
            ..Default::default()
        })
    });
    wait(&mut stage, "the map reached the screen", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        hit_probe(s, item).flipped_turn[0] >= 1
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [360.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(e, UiEvent::Value { .. })
    });
    let values = |ev: &[UiEvent]| {
        ev.iter()
            .filter_map(|e| match e {
                UiEvent::Value {
                    item: i,
                    node,
                    bind_gen,
                    fraction,
                    phase,
                } if *i == item => Some((*node, *bind_gen, *fraction, *phase)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        values(&ev),
        vec![(NodeRef(5), 4, [0.25, 0.0], ValuePhase::Begin)]
    );
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Press { .. },
                ..
            }
        )),
        "the press is the Stage's: {ev:?}"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [440.0, 260.0],
        kind: PointerCtl::Motion,
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Value {
                phase: ValuePhase::Move,
                ..
            }
        )
    });
    assert_eq!(
        values(&ev),
        vec![(NodeRef(5), 4, [0.75, 0.0], ValuePhase::Move)]
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 260.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 260.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let ev = events(&mut content, PATIENCE, |e| {
        matches!(
            e,
            UiEvent::Value {
                phase: ValuePhase::End,
                ..
            }
        )
    });
    let v = values(&ev);
    assert_eq!(
        v.last(),
        Some(&(NodeRef(5), 4, [1.0, 0.0], ValuePhase::End)),
        "ends at the track's end: {v:?}"
    );
    assert!(v.iter().all(|x| x.2[0] <= 1.0));
    stage.stop().expect("clean stop");
}
