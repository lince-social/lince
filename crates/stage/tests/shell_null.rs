use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{NO_WINDOW, PointerConstraint, PointerCtl, ProgramEv, TouchPhase};
use lince_stage::surfaces::TreeSurface;
use lince_wire::screen::{CoverRect, PopupSide, Visible, layer};
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, NodeRef, PointerKind,
    ShellRequest, Txn, UiEvent, WindowId, button, hit_flags,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

fn start() -> (StageHandle, ContentEnds, WindowId, [ItemId; 4]) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, |s| {
        let canvas = s.add_workspace();
        let screen = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_overlay_view(0, screen);
        let card = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        let panel = s
            .add_item(
                screen,
                Pose::flat(100.0, 100.0),
                [50.0, 50.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("panel");
        let popup = s
            .add_item(
                screen,
                Pose::flat(0.0, 0.0),
                [10.0, 10.0, 0.0],
                0xFF50_5050,
                Authority::Authored,
            )
            .expect("popup");
        let cover = s
            .add_item(
                screen,
                Pose::flat(0.0, 0.0),
                [10.0, 10.0, 0.0],
                0xFF60_6060,
                Authority::Authored,
            )
            .expect("cover");
        [card, panel, popup, cover]
    })
    .expect("stage");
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
    let region = |w: f32, h: f32| {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, w, h],
            NodeRef(1),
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
        item: items[0],
        hit: Some(region(200.0, 100.0)),
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: items[1],
        hit: Some(region(100.0, 100.0)),
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: items[2],
        hit: Some(Arc::new(HitMap::empty())),
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: items[3],
        hit: Some(Arc::new(HitMap::empty())),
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
    (stage, content, window, items)
}

fn program(stage: &StageHandle) -> Vec<(WindowId, ProgramEv)> {
    stage
        .status
        .program_input
        .lock()
        .expect("input")
        .iter()
        .map(|p| (p.window, p.ev.clone()))
        .collect()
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

fn item_box(stage: &mut StageHandle, item: ItemId) -> ([f64; 2], [f32; 2]) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(PATIENCE).expect("reply").expect("box")
}

fn send(content: &mut ContentEnds, turn: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

#[test]
fn a_programs_drag_reports_its_targets_and_where_it_lands_and_escape_cancels_the_next() {
    let (mut stage, mut content, window, [card, panel, ..]) = start();
    stage.send(StageCtl::ProgramDrag { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 240.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait("the release", || {
        program(&stage)
            .iter()
            .any(|(_, e)| matches!(e, ProgramEv::DragRelease { .. }))
    });
    let evs = program(&stage);
    assert!(evs.iter().any(|(w, e)| *w == window && matches!(e, ProgramEv::DragMotion { over: Some(o), local, .. } if *o == window && *local == [50.0, 50.0])), "{evs:?}");
    assert!(evs.iter().any(|(w, e)| *w == NO_WINDOW && matches!(e, ProgramEv::DragRelease { over: None, world, output: 0, button: button::LEFT, item: Some(i), .. } if *world == [-300.0, -140.0] && *i == panel)), "released over the panel: {evs:?}");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    let deadline = Instant::now() + PATIENCE;
    let mut pressed = false;
    while Instant::now() < deadline && !pressed {
        while let Some(e) = content.ui_rx.recv() {
            pressed |= matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if item == card);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(pressed, "native presses work after the drag");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::ProgramDrag { on: true });
    stage.send(StageCtl::RawKey {
        code: 1,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    wait("the cancel", || {
        program(&stage)
            .iter()
            .any(|(_, e)| matches!(e, ProgramEv::DragCancel { .. }))
    });
    stage.send(StageCtl::ProgramDrag { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait("the release over the card", || {
        program(&stage).iter().any(|(_, e)| matches!(e, ProgramEv::DragRelease { over: None, item: Some(i), .. } if *i == card))
    });
    stage.stop().expect("clean stop");
}

#[test]
fn a_locked_pointer_stays_still_and_the_window_gets_relative_motion_and_touch_points_are_its_own() {
    let (mut stage, _content, window, _items) = start();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 240.0],
        kind: PointerCtl::Motion,
    });
    wait("the window has the pointer", || {
        program(&stage)
            .iter()
            .any(|(_, e)| matches!(e, ProgramEv::Motion { .. }))
    });
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(PointerConstraint::Lock),
    });
    let before = program(&stage)
        .iter()
        .filter(|(_, e)| matches!(e, ProgramEv::Motion { .. }))
        .count();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [720.0, 250.0],
        kind: PointerCtl::Relative {
            delta: [20.0, 10.0],
            unaccel: [10.0, 5.0],
        },
    });
    wait("relative motion", || {
        program(&stage).iter().any(|(w, e)| {
            *w == window
                && matches!(
                    e,
                    ProgramEv::RelativeMotion {
                        delta: [20.0, 10.0],
                        unaccel: [10.0, 5.0],
                        ..
                    }
                )
        })
    });
    assert_eq!(
        program(&stage)
            .iter()
            .filter(|(_, e)| matches!(e, ProgramEv::Motion { .. }))
            .count(),
        before,
        "the cursor stays put: no motion"
    );
    stage.send(StageCtl::Touch {
        output: 0,
        id: 7,
        phase: TouchPhase::Down,
        pos: [660.0, 200.0],
    });
    stage.send(StageCtl::Touch {
        output: 0,
        id: 7,
        phase: TouchPhase::Motion,
        pos: [670.0, 210.0],
    });
    stage.send(StageCtl::Touch {
        output: 0,
        id: 7,
        phase: TouchPhase::Up,
        pos: [670.0, 210.0],
    });
    stage.send(StageCtl::TouchFrame);
    wait("the touch frame", || {
        program(&stage)
            .iter()
            .any(|(_, e)| matches!(e, ProgramEv::TouchFrame { .. }))
    });
    let touches: Vec<(TouchPhase, [f32; 2])> = program(&stage)
        .into_iter()
        .filter_map(|(_, e)| {
            if let ProgramEv::Touch {
                id: 7,
                phase,
                local,
                ..
            } = e
            {
                Some((phase, local))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        touches,
        vec![
            (TouchPhase::Down, [10.0, 10.0]),
            (TouchPhase::Motion, [20.0, 20.0]),
            (TouchPhase::Up, [20.0, 20.0])
        ]
    );
    stage.stop().expect("clean stop");
}

#[test]
fn shell_items_cover_the_usable_rectangle_follow_edit_mode_stack_by_layer_and_anchor_popups() {
    let (mut stage, mut content, _window, [card, panel, popup, cover]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Cover {
            item: cover,
            output: 0,
            rect: CoverRect::Output,
            layer: layer::PANEL,
        })
    });
    wait("covered", || {
        item_box(&mut stage, cover) == ([400.0, 240.0], [800.0, 480.0])
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let mut evs = Vec::new();
    wait("the card's press", || {
        while let Some(e) = content.ui_rx.recv() {
            evs.push(e);
        }
        evs.iter().any(|e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if *item == card))
    });
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Visible {
            item: panel,
            visible: Visible::EditMode,
        })
    });
    let visible = |stage: &mut StageHandle| stage.probe(1).expect("probe").visible.len();
    wait("panel hidden", || visible(&mut stage) == 2);
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::SetEditMode {
            workspace: 0,
            on: true,
        })
    });
    wait("panel shown", || visible(&mut stage) == 3);
    let mut mode = false;
    wait("the mode event", || {
        while let Some(e) = content.ui_rx.recv() {
            mode |= matches!(e, UiEvent::Mode { edit: true, .. });
        }
        mode
    });
    send(&mut content, 5, |t| {
        t.shell.push(ShellRequest::Popup {
            popup,
            anchor: panel,
            slot: 0,
            rect: [0.0, 0.0, 100.0, 100.0],
            size: [160.0, 80.0],
            side: PopupSide::Below,
            layer: layer::MENU,
        })
    });
    wait("placed", || {
        item_box(&mut stage, popup) == ([50.0 + 80.0, 154.0 + 40.0], [160.0, 80.0])
    });
    wait("stacked by layer", || {
        stage.send(StageCtl::Redraw { output: 0 });
        stage
            .probe(1)
            .expect("probe")
            .visible
            .iter()
            .map(|v| v.0)
            .collect::<Vec<u32>>()
            == vec![1, 3, 2]
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    let mut dismissed = false;
    wait("dismissed", || {
        while let Some(e) = content.ui_rx.recv() {
            dismissed |= matches!(e, UiEvent::PopupDismissed { popup: p } if p == popup);
        }
        dismissed
    });
    stage.stop().expect("clean stop");
}

#[test]
fn a_modal_item_takes_the_keys_and_dismiss_gives_focus_back() {
    let (mut stage, mut content, _window, [card, panel, ..]) = start();
    stage.send(StageCtl::Focus { item: card });
    let applied = stage.status.txns.load(std::sync::atomic::Ordering::Relaxed);
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Visible {
            item: panel,
            visible: Visible::Shown(true),
        });
        t.shell.push(ShellRequest::Modal {
            item: panel,
            on: true,
        });
    });
    wait("the modal applied", || {
        stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) > applied
    });
    stage.send(StageCtl::Key {
        code: 'q' as u32,
        t_dev: lince_wire::now_ns(),
    });
    let mut to = None;
    wait("the key", || {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Key { item, .. } = e {
                to = Some(item);
            }
        }
        to.is_some()
    });
    assert_eq!(to, Some(panel), "the modal takes it, not the focus");
    stage.send(StageCtl::Focus { item: panel });
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Dismiss { item: panel })
    });
    wait("focus back", || {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE).expect("probe").focus_item == Some(card)
    });
    stage.stop().expect("clean stop");
}

#[test]
fn the_edit_panel_takes_the_left_of_the_work_rectangle_and_camera_follow_centres_in_the_rest() {
    let (mut stage, mut content, _window, [card, ..]) = start();
    let centre = |stage: &mut StageHandle| stage.probe(0).expect("probe").centre;
    let near = |c: [f64; 2], x: f64, y: f64| (c[0] - x).abs() < 0.6 && (c[1] - y).abs() < 0.6;
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::SetEditMode {
            workspace: 0,
            on: true,
        })
    });
    wait("edit mode released the previous focus", || {
        while let Some(ev) = content.ui_rx.recv() {
            if matches!(ev, UiEvent::Mode { edit: true, .. }) {
                return true;
            }
        }
        false
    });
    stage.send(StageCtl::FocusFollow { item: card });
    wait("centred right of the panel", || {
        near(centre(&mut stage), -210.0, 0.0)
    });
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::SetEditMode {
            workspace: 0,
            on: false,
        })
    });
    wait("centred", || near(centre(&mut stage), 0.0, 0.0));
    stage.send(StageCtl::Usable {
        output: 0,
        rect: Some([0.0, 40.0, 800.0, 440.0]),
    });
    wait("centred below the bar", || {
        near(centre(&mut stage), 0.0, -20.0)
    });
    stage.send(StageCtl::EditMode { on: true });
    stage.send(StageCtl::FocusFollow { item: card });
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom: 2.0,
    });
    wait(
        "centred right of the panel and below the bar at zoom 2",
        || near(centre(&mut stage), -105.0, -10.0),
    );
    stage.send(StageCtl::Usable {
        output: 0,
        rect: Some([0.0, 40.0, 360.0, 440.0]),
    });
    wait("centred in the view", || near(centre(&mut stage), 0.0, 0.0));
    stage.stop().expect("clean stop");
}

fn item_block(content: &mut ContentEnds, seen: &mut Vec<UiEvent>) -> (ItemId, u32) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::ItemBlock { first, count } = e {
                return (first, count);
            }
            seen.push(e);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no item block; got {seen:?}");
}

fn try_item_box(stage: &mut StageHandle, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(PATIENCE).expect("reply")
}

#[test]
fn content_declares_an_element_with_a_granted_id_and_its_content_lands_with_it() {
    let (mut stage, mut content, _window, _items) = start();
    let mut seen = Vec::new();
    let (first, count) = item_block(&mut content, &mut seen);
    assert_eq!(count, 64);
    assert_eq!(
        try_item_box(&mut stage, first),
        None,
        "granted ids have no placement until declared"
    );
    let button = Arc::new(HitMap::new(vec![HitRegion::rect(
        [0.0, 0.0, 120.0, 40.0],
        NodeRef(9),
        4,
        hit_flags::CLICK,
        CursorShape::Pointer,
    )]));
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Declare {
            item: first,
            workspace: 1,
            pose: Pose::flat(300.0, 200.0),
            size: [120.0, 40.0],
            layer: layer::MENU,
        });
        t.items.push(ItemUpdate {
            item: first,
            size_serial: 1,
            hit: Some(button.clone()),
            ..Default::default()
        });
    });
    wait("placed", || {
        try_item_box(&mut stage, first) == Some(([300.0, 200.0], [120.0, 40.0]))
    });
    wait("its map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: first,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 2)
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [300.0, 200.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [300.0, 200.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait("the press", || {
        while let Some(e) = content.ui_rx.recv() {
            seen.push(e);
        }
        seen.iter().any(|e| matches!(e, UiEvent::Pointer { item, node: NodeRef(9), bind_gen: 4, kind: PointerKind::Press { .. }, .. } if *item == first))
    });
    send(&mut content, 3, |t| {
        for k in 1..=32 {
            t.shell.push(ShellRequest::Declare {
                item: first + k,
                workspace: 1,
                pose: Pose::flat(10.0, 10.0),
                size: [4.0, 4.0],
                layer: 0,
            });
        }
    });
    let (second, n) = item_block(&mut content, &mut seen);
    assert!(
        second >= first + 64 && n == 64,
        "a fresh block: {second} {n}"
    );
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Declare {
            item: second + 1000,
            workspace: 1,
            pose: Pose::flat(50.0, 50.0),
            size: [10.0, 10.0],
            layer: 0,
        });
        t.shell.push(ShellRequest::Declare {
            item: first,
            workspace: 1,
            pose: Pose::flat(500.0, 100.0),
            size: [100.0, 50.0],
            layer: layer::MENU,
        });
    });
    wait("placed anew", || {
        try_item_box(&mut stage, first) == Some(([500.0, 100.0], [100.0, 50.0]))
    });
    assert_eq!(try_item_box(&mut stage, second + 1000), None);
    stage.stop().expect("clean stop");
}

#[test]
fn an_element_declared_beside_another_is_made_in_that_ones_workspace() {
    let (mut stage, mut content, _window, [card, ..]) = start();
    let mut seen = Vec::new();
    let (first, _) = item_block(&mut content, &mut seen);
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::DeclareBeside {
            item: first,
            beside: card,
            workspace: 9,
            pose: Pose::flat(40.0, 30.0),
            size: [80.0, 60.0],
            layer: layer::TUTORIAL,
        });
        t.shell.push(ShellRequest::DeclareBeside {
            item: first + 1,
            beside: 100_000,
            workspace: 9,
            pose: Pose::flat(10.0, 10.0),
            size: [4.0, 4.0],
            layer: 0,
        });
        t.shell.push(ShellRequest::DeclareBeside {
            item: first + 2,
            beside: 100_000,
            workspace: 1,
            pose: Pose::flat(10.0, 10.0),
            size: [4.0, 4.0],
            layer: 0,
        });
    });
    wait("placed beside the card", || {
        try_item_box(&mut stage, first) == Some(([40.0, 30.0], [80.0, 60.0]))
    });
    wait("placed in the fallback workspace", || {
        try_item_box(&mut stage, first + 2) == Some(([10.0, 10.0], [4.0, 4.0]))
    });
    assert_eq!(
        try_item_box(&mut stage, first + 1),
        None,
        "no placement beside, no workspace: ignored"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn the_corner_controls_camera_actions_set_the_camera_at_once_and_gather_the_canvas() {
    use lince_wire::screen::CameraOp;
    let (mut stage, mut content, window, [card, panel, ..]) = start();
    let mut seen = Vec::new();
    let zoom_heard = |content: &mut ContentEnds, seen: &mut Vec<UiEvent>, z: f64| {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            while let Some(e) = content.ui_rx.recv() {
                seen.push(e);
            }
            if seen.iter().any(|e| matches!(e, UiEvent::CanvasView { workspace: 0, output: 0, zoom, tiled: false } if (*zoom - z).abs() < 1e-9)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    };
    let camera = |stage: &mut StageHandle| {
        let p = stage.probe(0).expect("probe");
        (p.centre, p.zoom)
    };
    assert!(
        zoom_heard(&mut content, &mut seen, 1.0),
        "the zoom at start: {seen:?}"
    );
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [500.0, 300.0],
        zoom: 1.0,
    });
    wait("the camera moved", || {
        camera(&mut stage) == ([500.0, 300.0], 1.0)
    });
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Camera {
            item: card,
            op: CameraOp::Zoom(1.2),
        })
    });
    wait("zoomed in, keeping the centre", || {
        camera(&mut stage) == ([500.0, 300.0], 1.2)
    });
    assert!(zoom_heard(&mut content, &mut seen, 1.2));
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Camera {
            item: panel,
            op: CameraOp::ZoomTo(0.8),
        })
    });
    wait("80 %", || camera(&mut stage).1 == 0.8);
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Camera {
            item: card,
            op: CameraOp::Zoom(1000.0),
        })
    });
    wait("kept at 300 %", || camera(&mut stage).1 == 3.0);
    send(&mut content, 5, |t| {
        t.shell.push(ShellRequest::Camera {
            item: card,
            op: CameraOp::ResetZoom,
        })
    });
    wait("100 %", || camera(&mut stage).1 == 1.0);
    send(&mut content, 6, |t| {
        t.shell.push(ShellRequest::Camera {
            item: card,
            op: CameraOp::ZoomTo(0.5),
        });
        t.shell.push(ShellRequest::Camera {
            item: panel,
            op: CameraOp::Recenter,
        });
    });
    wait("recentred", || camera(&mut stage) == ([0.0, 0.0], 0.5));
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [1000.0, 1000.0],
        zoom: 0.5,
    });
    wait("the camera moved", || {
        camera(&mut stage) == ([1000.0, 1000.0], 0.5)
    });
    send(&mut content, 7, |t| {
        t.shell.push(ShellRequest::Camera {
            item: panel,
            op: CameraOp::BringHere,
        })
    });
    wait("the card brought", || {
        let [x, y] = item_box(&mut stage, card).0;
        x == 1000.0 && (y - 1000.0).abs() == 62.0
    });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::Probe {
        surface: 4,
        reply: tx,
    }));
    let _ = rx.recv_timeout(PATIENCE);
    assert_eq!(
        camera(&mut stage),
        ([1000.0, 1000.0], 0.5),
        "the camera does not move"
    );
    let _ = window;
    stage.stop().expect("clean stop");
}

#[test]
fn gathering_keeps_grouped_castles_together_on_the_selected_display() {
    use lince_wire::screen::CameraOp;

    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let mut cfg = NullStageConfig::default();
    let mut second = cfg.outputs[0].clone();
    second.name = "Second".into();
    cfg.outputs.push(second);
    let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        let first = s.add_workspace();
        let second = s.add_workspace();
        s.add_view(0, first);
        let view = s.add_view(1, second);
        s.set_camera(view, [700.0, 900.0], 0.5);
        let mut add = |ws, x| {
            let item = s
                .add_item(
                    ws,
                    Pose::flat(x, 100.0),
                    [60.0, 40.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.item_row(item).unwrap()
        };
        let untouched = add(first, 40.0);
        let a = add(second, 30.0);
        let b = add(second, 50.0);
        let loose = add(second, 80.0);
        s.group_rows(&[a, b], None);
        s.camera_op(1, CameraOp::BringHere);
        let pos = |r: u32| s.shell().placements.resolved[r as usize].pos;
        assert_eq!(pos(untouched), [40.0, 100.0, 0.0]);
        assert_eq!(pos(a)[0], 690.0);
        assert_eq!(pos(b)[0], 710.0);
        assert_eq!(pos(a)[1], pos(b)[1]);
        assert_eq!((pos(a)[1] - pos(loose)[1]).abs(), 104.0);
        assert_eq!((pos(a)[1] + pos(loose)[1]) * 0.5, 900.0);
    })
    .unwrap();
    stage.stop().unwrap();
}

#[test]
fn fingers_on_the_canvas_pan_and_pinch_it_and_three_fingers_across_pan_it_too() {
    use lince_stage::stage::PadGesture;
    let (mut stage, mut content, _window, [card, ..]) = start();
    let touch = |stage: &mut StageHandle, id: u32, phase: TouchPhase, pos: [f64; 2]| {
        stage.send(StageCtl::Touch {
            output: 0,
            id,
            phase,
            pos,
        })
    };
    let camera = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
        let p = stage.probe(0).expect("view 0");
        (p.centre, p.zoom)
    };
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
    touch(&mut stage, 1, TouchPhase::Down, [100.0, 400.0]);
    touch(&mut stage, 1, TouchPhase::Motion, [150.0, 420.0]);
    touch(&mut stage, 1, TouchPhase::Up, [150.0, 420.0]);
    let (centre, zoom) = camera(&mut stage);
    assert!(
        near(centre, [-50.0, -20.0]) && zoom == 1.0,
        "panned with the finger: {centre:?} {zoom}"
    );
    touch(&mut stage, 2, TouchPhase::Down, [300.0, 400.0]);
    touch(&mut stage, 3, TouchPhase::Down, [500.0, 400.0]);
    touch(&mut stage, 2, TouchPhase::Motion, [250.0, 400.0]);
    touch(&mut stage, 3, TouchPhase::Motion, [550.0, 400.0]);
    touch(&mut stage, 2, TouchPhase::Up, [250.0, 400.0]);
    touch(&mut stage, 3, TouchPhase::Up, [550.0, 400.0]);
    let (centre, zoom) = camera(&mut stage);
    assert!(
        (zoom - 1.5).abs() < 1e-9 && near(centre, [-50.0, 140.0 - 160.0 / 1.5]),
        "pinched: {centre:?} {zoom}"
    );
    let gesture = |stage: &mut StageHandle, g: PadGesture| {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [100.0, 400.0],
            kind: PointerCtl::Gesture(g),
        })
    };
    gesture(&mut stage, PadGesture::SwipeBegin { fingers: 3 });
    gesture(&mut stage, PadGesture::SwipeUpdate { delta: [10.0, 0.0] });
    let (undecided, _) = camera(&mut stage);
    assert!(
        near(undecided, centre),
        "undecided under 12 units: nothing moves"
    );
    gesture(&mut stage, PadGesture::SwipeUpdate { delta: [10.0, 0.0] });
    gesture(&mut stage, PadGesture::SwipeUpdate { delta: [5.0, 1.0] });
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: false });
    let (swiped, _) = camera(&mut stage);
    assert!(
        near(swiped, [centre[0] - 25.0 / 1.5, centre[1]]),
        "followed the fingers across: {swiped:?}"
    );
    touch(&mut stage, 4, TouchPhase::Down, [400.0, 240.0]);
    touch(&mut stage, 4, TouchPhase::Up, [400.0, 240.0]);
    let deadline = Instant::now() + PATIENCE;
    let mut pressed = false;
    while !pressed {
        assert!(Instant::now() < deadline, "the card's press");
        while let Some(e) = content.ui_rx.recv() {
            pressed |= matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if item == card);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    stage.stop().expect("clean stop");
}
