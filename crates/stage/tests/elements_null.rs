//! Properties any element can take (`05u` #38): pinned to the screen, filling the usable
//! rectangle, a stacking layer, revealed on hover, focus given back on dismiss — on a Stage with no
//! GPU. The test plays Content.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::{CoverRect, ScreenPin, Visible};
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, NodeRef, PointerKind,
    ShellRequest, Txn, UiEvent, button, hit_flags,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// One canvas workspace on an 800 × 480 output, camera at the origin, zoom 1, and three canvas
/// elements, each opaque through one region: a card of 200 × 100 (row 0), a toolbar of 300 × 40
/// (row 1) and a corner of 22 × 22 (row 2). No screen layer exists until something is pinned.
fn start() -> (StageHandle, ContentEnds, [ItemId; 3]) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        let toolbar = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [150.0, 20.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("toolbar");
        let corner = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [11.0, 11.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("corner");
        [card, toolbar, corner]
    })
    .expect("stage");
    let region = |w: f32, h: f32, n: u32| {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, w, h],
            NodeRef(n),
            1,
            hit_flags::CLICK,
            CursorShape::Default,
        )]))
    };
    send(&mut content, 1, |t| {
        t.items.push(ItemUpdate {
            item: items[0],
            hit: Some(region(200.0, 100.0, 1)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: items[1],
            hit: Some(region(300.0, 40.0, 2)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: items[2],
            hit: Some(region(22.0, 22.0, 3)),
            ..Default::default()
        });
    });
    wait("the maps reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[2],
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1)
    });
    (stage, content, items)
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

/// Waits until `item`'s box is `want`, naming the last box seen if it never is.
fn wait_box(stage: &mut StageHandle, item: ItemId, want: ([f64; 2], [f32; 2]), what: &str) {
    let deadline = Instant::now() + PATIENCE;
    let mut last = None;
    while Instant::now() < deadline {
        last = item_box(stage, item);
        if last == Some(want) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}: the box is {last:?}, not {want:?}");
}

/// Waits until view `view` shows `rows`, naming what it shows if it never does.
fn wait_shown(stage: &mut StageHandle, view: u32, mut ok: impl FnMut(&[u32]) -> bool, what: &str) {
    let deadline = Instant::now() + PATIENCE;
    let mut last = Vec::new();
    while Instant::now() < deadline {
        last = shown(stage, view);
        if ok(&last) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}: view {view} shows rows {last:?}");
}

fn item_box(stage: &mut StageHandle, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(PATIENCE).expect("reply")
}

/// The rows view `view` shows, bottom to top.
fn shown(stage: &mut StageHandle, view: u32) -> Vec<u32> {
    stage.send(StageCtl::Redraw { output: 0 });
    stage
        .probe(view)
        .map(|p| p.visible.iter().map(|v| v.0).collect())
        .unwrap_or_default()
}

fn pin(anchor: [f32; 2], offset: [f32; 2]) -> Option<ScreenPin> {
    Some(ScreenPin {
        anchor,
        offset,
        scale: 1.0,
    })
}

#[test]
fn a_pinned_card_keeps_its_corner_of_the_screen_whatever_the_canvas_does_and_unpins_where_it_shows()
{
    let (mut stage, mut content, [card, ..]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: card,
            pin: pin([0.0, 1.0], [16.0, -16.0]),
        })
    });
    wait_box(&mut stage, card, ([116.0, 414.0], [200.0, 100.0]), "pinned");
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [500.0, 500.0],
        zoom: 2.0,
    });
    wait("the camera moved", || {
        stage.probe(0).is_some_and(|p| p.zoom == 2.0)
    });
    assert_eq!(
        item_box(&mut stage, card),
        Some(([116.0, 414.0], [200.0, 100.0]))
    );
    wait("the pin on screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 2)
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [116.0, 414.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [116.0, 414.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let mut evs = Vec::new();
    wait("the press", || {
        while let Some(e) = content.ui_rx.recv() {
            evs.push(e);
        }
        evs.iter().any(|e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if *item == card))
    });
    stage.send(StageCtl::Usable {
        output: 0,
        rect: Some([0.0, 40.0, 800.0, 400.0]),
    });
    wait_box(
        &mut stage,
        card,
        ([116.0, 374.0], [200.0, 100.0]),
        "placed again",
    );
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Pin {
            item: card,
            pin: None,
        })
    });
    wait_box(
        &mut stage,
        card,
        ([358.0, 567.0], [200.0, 100.0]),
        "unpinned",
    );
    stage.stop().expect("clean stop");
}

#[test]
fn layers_stack_pinned_elements_and_fill_covers_the_usable_rectangle() {
    let (mut stage, mut content, [card, toolbar, _corner]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: card,
            pin: pin([0.5, 0.5], [0.0, 0.0]),
        });
        t.shell.push(ShellRequest::Pin {
            item: toolbar,
            pin: pin([0.5, 0.5], [0.0, 0.0]),
        });
        t.shell.push(ShellRequest::Layer {
            item: toolbar,
            layer: 9,
        });
        t.shell.push(ShellRequest::Layer {
            item: card,
            layer: 5,
        });
    });
    wait_shown(&mut stage, 1, |r| r == [0, 1], "stacked by layer");
    assert_eq!(
        shown(&mut stage, 0),
        vec![2],
        "the canvas keeps only what is not pinned"
    );
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Layer {
            item: card,
            layer: 10,
        })
    });
    wait_shown(&mut stage, 1, |r| r == [1, 0], "restacked");
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Fill {
            item: card,
            fill: Some(CoverRect::Usable),
        })
    });
    wait_box(
        &mut stage,
        card,
        ([400.0, 240.0], [800.0, 480.0]),
        "fills the output",
    );
    stage.send(StageCtl::Usable {
        output: 0,
        rect: Some([0.0, 40.0, 800.0, 440.0]),
    });
    wait_box(
        &mut stage,
        card,
        ([400.0, 260.0], [800.0, 440.0]),
        "fills what the bar leaves",
    );
    send(&mut content, 5, |t| {
        t.shell.push(ShellRequest::Fill {
            item: _corner,
            fill: Some(CoverRect::Output),
        })
    });
    wait_box(
        &mut stage,
        _corner,
        ([400.0, 240.0], [800.0, 480.0]),
        "the corner fills the whole output",
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_revealed_toolbar_shows_on_its_trigger_stays_a_moment_and_stays_in_edit_mode_or_with_the_keyboard()
 {
    let (mut stage, mut content, [_card, toolbar, corner]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: corner,
            pin: pin([0.0, 1.0], [0.0, 0.0]),
        });
        t.shell.push(ShellRequest::Pin {
            item: toolbar,
            pin: pin([0.0, 1.0], [30.0, -4.0]),
        });
        t.shell.push(ShellRequest::Reveal {
            item: toolbar,
            trigger: corner,
            hide_ms: 80,
        });
    });
    let has_toolbar = |stage: &mut StageHandle| shown(stage, 1).contains(&1);
    wait_shown(&mut stage, 1, |r| r == [2], "hidden at first");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [11.0, 469.0],
        kind: PointerCtl::Motion,
    });
    wait("revealed", || has_toolbar(&mut stage));
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [180.0, 456.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(150));
    assert!(has_toolbar(&mut stage), "kept while the pointer is over it");
    let left = Instant::now();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 100.0],
        kind: PointerCtl::Motion,
    });
    wait("hidden after the delay", || !has_toolbar(&mut stage));
    assert!(
        left.elapsed() >= Duration::from_millis(80),
        "not before its 80 ms"
    );
    stage.send(StageCtl::EditMode { on: true });
    wait("shown in edit mode", || has_toolbar(&mut stage));
    stage.send(StageCtl::EditMode { on: false });
    wait("hidden out of edit mode", || !has_toolbar(&mut stage));
    stage.send(StageCtl::Focus { item: corner });
    wait("shown with the keyboard on its trigger", || {
        has_toolbar(&mut stage)
    });
    stage.stop().expect("clean stop");
}

/// Elements revealed by one trigger keep each other shown (the Program's toolbar and the bell
/// beside it, P-69; main's one-off): the pointer on one keeps the other past the delay, the
/// keyboard on one keeps the other, and leaving both hides them together after the delay.
#[test]
fn elements_revealed_by_one_trigger_keep_each_other_shown() {
    let (mut stage, mut content, [bell, toolbar, corner]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: corner,
            pin: pin([0.0, 1.0], [0.0, 0.0]),
        });
        t.shell.push(ShellRequest::Pin {
            item: toolbar,
            pin: pin([0.0, 1.0], [30.0, -4.0]),
        });
        t.shell.push(ShellRequest::Pin {
            item: bell,
            pin: pin([0.0, 1.0], [340.0, -4.0]),
        });
        t.shell.push(ShellRequest::Reveal {
            item: toolbar,
            trigger: corner,
            hide_ms: 80,
        });
        t.shell.push(ShellRequest::Reveal {
            item: bell,
            trigger: corner,
            hide_ms: 80,
        });
    });
    let (bell_row, toolbar_row) = (0, 1);
    let both = |stage: &mut StageHandle| {
        let s = shown(stage, 1);
        (s.contains(&toolbar_row), s.contains(&bell_row))
    };
    wait_shown(&mut stage, 1, |r| r == [2], "both hidden at first");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [11.0, 469.0],
        kind: PointerCtl::Motion,
    });
    wait("both revealed by the corner", || {
        both(&mut stage) == (true, true)
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [180.0, 456.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        both(&mut stage),
        (true, true),
        "the pointer on the toolbar keeps the bell"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [440.0, 426.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        both(&mut stage),
        (true, true),
        "the pointer on the bell keeps the toolbar"
    );
    let left = Instant::now();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 100.0],
        kind: PointerCtl::Motion,
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        let now = both(&mut stage);
        assert!(
            now == (true, true) || now == (false, false),
            "they hide together: {now:?}"
        );
        if now == (false, false) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out: hidden after the delay"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        left.elapsed() >= Duration::from_millis(80),
        "not before their 80 ms"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [11.0, 469.0],
        kind: PointerCtl::Motion,
    });
    wait("revealed again", || both(&mut stage) == (true, true));
    stage.send(StageCtl::Focus { item: toolbar });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 100.0],
        kind: PointerCtl::Motion,
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        both(&mut stage),
        (true, true),
        "the keyboard on the toolbar keeps the bell"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn dismiss_gives_the_keyboard_back_to_what_had_it_when_content_moved_it() {
    let (mut stage, mut content, [card, toolbar, _corner]) = start();
    stage.send(StageCtl::Focus { item: card });
    let focus = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE).expect("probe").focus_item
    };
    wait("the card has the keyboard", || {
        focus(&mut stage) == Some(card)
    });
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Visible {
            item: toolbar,
            visible: Visible::Shown(true),
        });
        t.focused = Some(Some(toolbar));
    });
    wait("the toolbar has the keyboard", || {
        focus(&mut stage) == Some(toolbar)
    });
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Dismiss { item: toolbar })
    });
    wait("back to the card", || focus(&mut stage) == Some(card));
    stage.stop().expect("clean stop");
}

#[test]
fn a_small_element_is_live_when_readable_pinned_or_on_the_canvas_at_zoom_one() {
    let (mut stage, mut content, [_card, _toolbar, corner]) = start();
    let lod_of = |stage: &mut StageHandle, view: u32, row: u32| {
        stage.send(StageCtl::Redraw { output: 0 });
        stage
            .probe(view)
            .and_then(|p| p.visible.iter().find(|v| v.0 == row).map(|v| v.1))
    };
    wait("live on the canvas", || {
        lod_of(&mut stage, 0, 2) == Some(lince_wire::Lod::Live)
    });
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: corner,
            pin: pin([0.0, 1.0], [0.0, 0.0]),
        })
    });
    wait("live on the screen", || {
        lod_of(&mut stage, 1, 2) == Some(lince_wire::Lod::Live)
    });
    let mut evs = Vec::new();
    wait("Live demand", || {
        while let Some(e) = content.ui_rx.recv() {
            evs.push(e);
        }
        evs.iter().any(|e| matches!(e, UiEvent::Demand { item, level: lince_wire::Lod::Live, .. } if *item == corner))
    });
    assert!(
        stage.settle(Duration::from_millis(30), PATIENCE),
        "the pin reached the screen"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [11.0, 469.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    let deadline = Instant::now() + PATIENCE;
    let mut pressed = false;
    while Instant::now() < deadline && !pressed {
        while let Some(e) = content.ui_rx.recv() {
            evs.push(e);
        }
        pressed = evs.iter().any(|e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if *item == corner));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        pressed,
        "the press reached the corner: {:?} {:?}",
        item_box(&mut stage, corner),
        evs.iter()
            .filter(|e| matches!(e, UiEvent::Pointer { .. } | UiEvent::Focus { .. }))
            .collect::<Vec<_>>()
    );
    stage.stop().expect("clean stop");
}

#[test]
fn in_edit_mode_a_pinned_elements_button_takes_its_press_and_its_body_moves_it() {
    let (mut stage, mut content, [_card, toolbar, _corner]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: toolbar,
            pin: pin([0.0, 1.0], [30.0, -4.0]),
        });
        let map = HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 300.0, 40.0],
                NodeRef(20),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [100.0, 10.0, 40.0, 20.0],
                NodeRef(21),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            ),
        ]);
        t.items.push(ItemUpdate {
            item: toolbar,
            hit: Some(Arc::new(map)),
            ..Default::default()
        });
    });
    wait_box(
        &mut stage,
        toolbar,
        ([180.0, 456.0], [300.0, 40.0]),
        "pinned",
    );
    wait("the new map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: toolbar,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 2)
    });
    stage.send(StageCtl::EditMode { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [150.0, 456.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [150.0, 456.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let mut evs = Vec::new();
    wait("the button's press", || {
        while let Some(e) = content.ui_rx.recv() {
            evs.push(e);
        }
        evs.iter().any(|e| matches!(e, UiEvent::Pointer { item, node: NodeRef(21), kind: PointerKind::Press { .. }, .. } if *item == toolbar))
    });
    assert_eq!(
        item_box(&mut stage, toolbar),
        Some(([180.0, 456.0], [300.0, 40.0])),
        "the button's press moved nothing"
    );
    evs.clear();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [250.0, 456.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [150.0, 256.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [150.0, 256.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait_box(
        &mut stage,
        toolbar,
        ([80.0, 256.0], [300.0, 40.0]),
        "moved by its body",
    );
    while let Some(e) = content.ui_rx.recv() {
        evs.push(e);
    }
    assert!(
        !evs.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Press { .. },
                ..
            }
        )),
        "the move's press stayed with the Stage: {evs:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_tooltip_region_tells_content_on_hover_and_its_tooltip_sits_above_the_control_until_a_press() {
    let (mut stage, mut content, [card, _toolbar, tip]) = start();
    send(&mut content, 2, |t| {
        let map = HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [20.0, 20.0, 40.0, 20.0],
                NodeRef(9),
                3,
                hit_flags::CLICK | hit_flags::TOOLTIP,
                CursorShape::Pointer,
            ),
        ]);
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(map)),
            ..Default::default()
        });
    });
    wait("the map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 2)
    });
    let mut evs = Vec::new();
    let mut tips = |content: &mut ContentEnds, want: usize| {
        wait("tooltip events", || {
            while let Some(e) = content.ui_rx.recv() {
                evs.push(e);
            }
            evs.iter()
                .filter(|e| matches!(e, UiEvent::Tooltip { .. }))
                .count()
                >= want
        });
        evs.iter()
            .filter_map(|e| match e {
                UiEvent::Tooltip { item, node, on, .. } => Some((*item, *node, *on)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [340.0, 215.0],
        kind: PointerCtl::Motion,
    });
    assert_eq!(tips(&mut content, 1), vec![(card, NodeRef(9), true)]);
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Tooltip {
            item: tip,
            anchor: card,
            node: NodeRef(9),
            slot: 0,
            rect: [20.0, 20.0, 40.0, 20.0],
            size: [100.0, 30.0],
            anchored: false,
        })
    });
    wait_box(
        &mut stage,
        tip,
        ([340.0, 187.0], [100.0, 30.0]),
        "above the control",
    );
    wait_shown(
        &mut stage,
        1,
        |r| r.contains(&2),
        "shown in the screen layer",
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 400.0],
        kind: PointerCtl::Motion,
    });
    assert_eq!(
        tips(&mut content, 2).last(),
        Some(&(card, NodeRef(9), false))
    );
    wait_shown(
        &mut stage,
        1,
        |r| !r.contains(&2),
        "hidden when the pointer left",
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [340.0, 215.0],
        kind: PointerCtl::Motion,
    });
    assert_eq!(
        tips(&mut content, 3).last(),
        Some(&(card, NodeRef(9), true))
    );
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Tooltip {
            item: tip,
            anchor: card,
            node: NodeRef(9),
            slot: 0,
            rect: [20.0, 20.0, 40.0, 20.0],
            size: [100.0, 30.0],
            anchored: false,
        })
    });
    wait_shown(&mut stage, 1, |r| r.contains(&2), "shown again");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [340.0, 215.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [340.0, 215.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    assert_eq!(
        tips(&mut content, 4).last(),
        Some(&(card, NodeRef(9), false))
    );
    wait_shown(&mut stage, 1, |r| !r.contains(&2), "hidden by the press");
    stage.stop().expect("clean stop");
}

/// The sizes of the boxes of the tutorial's dim colour that view `view` draws, sorted.
fn dims(stage: &mut StageHandle, view: u32) -> Vec<[f32; 2]> {
    stage.send(StageCtl::Redraw { output: 0 });
    let mut v: Vec<[f32; 2]> = stage
        .probe(view)
        .map(|p| {
            let shown: Vec<u32> = p
                .visible
                .iter()
                .filter(|v| v.1 != lince_wire::Lod::Hidden)
                .map(|v| v.0)
                .collect();
            p.prims
                .iter()
                .filter(|q| {
                    q.colour == lince_wire::screen::HIGHLIGHT_DIM && shown.contains(&q.node)
                })
                .map(|q| [q.a[2], q.a[3]])
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| a.partial_cmp(b).expect("sizes"));
    v
}

/// Waits until view `view` draws dim boxes of these sizes (sorted).
fn wait_dims(stage: &mut StageHandle, view: u32, want: &[[f32; 2]], what: &str) {
    let deadline = Instant::now() + PATIENCE;
    let mut last = Vec::new();
    while Instant::now() < deadline {
        last = dims(stage, view);
        if last == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}: the dim boxes are {last:?}, not {want:?}");
}

#[test]
fn the_tutorials_cut_out_dims_the_output_around_the_control_follows_it_and_goes_with_it() {
    let (mut stage, mut content, [card, ..]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Highlight {
            target: Some((card, 0, [20.0, 10.0, 60.0, 30.0])),
        })
    });
    let mut want = vec![[800.0, 200.0], [800.0, 250.0], [320.0, 30.0], [420.0, 30.0]];
    want.sort_by(|a, b| a.partial_cmp(b).expect("sizes"));
    wait_dims(&mut stage, 1, &want, "dimmed around the control");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [310.0, 280.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [310.0, 280.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    wait("the press reached the card under the dim", || {
        let mut got = false;
        while let Some(e) = content.ui_rx.recv() {
            got |= matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if item == card);
        }
        got
    });
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [50.0, 20.0],
        zoom: 1.0,
    });
    let mut want = vec![[800.0, 180.0], [800.0, 270.0], [270.0, 30.0], [470.0, 30.0]];
    want.sort_by(|a, b| a.partial_cmp(b).expect("sizes"));
    wait_dims(&mut stage, 1, &want, "followed the pan");
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Visible {
            item: card,
            visible: Visible::Shown(false),
        })
    });
    wait_dims(
        &mut stage,
        1,
        &[],
        "no dim while nothing of the control shows",
    );
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Visible {
            item: card,
            visible: Visible::Shown(true),
        })
    });
    wait_dims(&mut stage, 1, &want, "back with its control");
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [450.0, 20.0],
        zoom: 1.0,
    });
    wait_dims(
        &mut stage,
        1,
        &[],
        "no dim while the control is off the output",
    );
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [360.0, 20.0],
        zoom: 1.0,
    });
    let mut want = vec![[800.0, 180.0], [800.0, 270.0], [780.0, 30.0]];
    want.sort_by(|a, b| a.partial_cmp(b).expect("sizes"));
    wait_dims(
        &mut stage,
        1,
        &want,
        "cut to what shows, nothing at the left of it",
    );
    send(&mut content, 5, |t| {
        t.shell.push(ShellRequest::Highlight { target: None })
    });
    wait_dims(&mut stage, 1, &[], "taken away");
    stage.stop().expect("clean stop");
}

#[test]
fn content_hides_a_tooltip_and_it_comes_back_only_after_the_pointer_left_and_returned() {
    let (mut stage, mut content, [card, _toolbar, tip]) = start();
    send(&mut content, 2, |t| {
        let map = HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [20.0, 20.0, 40.0, 20.0],
                NodeRef(9),
                3,
                hit_flags::CLICK | hit_flags::TOOLTIP,
                CursorShape::Pointer,
            ),
            HitRegion::rect(
                [100.0, 20.0, 40.0, 20.0],
                NodeRef(10),
                3,
                hit_flags::CLICK | hit_flags::TOOLTIP,
                CursorShape::Pointer,
            ),
        ]);
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(map)),
            ..Default::default()
        });
    });
    wait("the map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 2)
    });
    let mut evs = Vec::new();
    let mut tips = |content: &mut ContentEnds, want: usize| {
        wait("tooltip events", || {
            while let Some(e) = content.ui_rx.recv() {
                evs.push(e);
            }
            evs.iter()
                .filter(|e| matches!(e, UiEvent::Tooltip { .. }))
                .count()
                >= want
        });
        evs.iter()
            .filter_map(|e| match e {
                UiEvent::Tooltip { node, on, .. } => Some((node.0, *on)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [340.0, 215.0],
        kind: PointerCtl::Motion,
    });
    assert_eq!(tips(&mut content, 1), vec![(9, true)]);
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Tooltip {
            item: tip,
            anchor: card,
            node: NodeRef(9),
            slot: 0,
            rect: [20.0, 20.0, 40.0, 20.0],
            size: [100.0, 30.0],
            anchored: false,
        })
    });
    wait_shown(&mut stage, 1, |r| r.contains(&2), "shown");
    send(&mut content, 4, |t| t.shell.push(ShellRequest::HideTooltip));
    wait_shown(&mut stage, 1, |r| !r.contains(&2), "hidden");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [345.0, 216.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [420.0, 215.0],
        kind: PointerCtl::Motion,
    });
    assert_eq!(
        tips(&mut content, 2),
        vec![(9, true), (10, true)],
        "nothing for the hidden tooltip's control"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [340.0, 215.0],
        kind: PointerCtl::Motion,
    });
    assert_eq!(
        tips(&mut content, 4),
        vec![(9, true), (10, true), (10, false), (9, true)],
        "the return asks again"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn content_dragged_out_of_the_canvas_drives_a_drag_and_ends_with_where_it_landed() {
    use lince_stage::stage::{NO_WINDOW, ProgramEv};
    use lince_wire::{DragActions, DragBytes, DragData, DropAt};
    let (mut stage, mut content, [card, ..]) = start();
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [320.0, 200.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    wait("the press reached Content", || {
        let mut got = false;
        while let Some(e) = content.ui_rx.recv() {
            got |= matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if item == card);
        }
        got
    });
    let offer = vec![DragData {
        mime: "text/plain;charset=utf-8".into(),
        data: DragBytes::Bytes(Arc::from(&b"hello"[..])),
    }];
    let actions = DragActions {
        copy: true,
        move_: false,
    };
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::DragOut {
            item: card,
            node: NodeRef(1),
            offer: offer.clone(),
            actions,
        })
    });
    wait("applied", || {
        stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) >= 2
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [500.0, 300.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 400.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 400.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let mut kinds = Vec::new();
    wait("the drag's release", || {
        let p = stage.status.program_input.lock().expect("input");
        kinds = p
            .iter()
            .map(|i| match &i.ev {
                ProgramEv::CanvasDrag {
                    offer: o,
                    actions: a,
                    ..
                } => {
                    assert_eq!((i.window, &o[..], *a), (NO_WINDOW, &offer[..], actions));
                    "offer"
                }
                ProgramEv::DragMotion { .. } => "motion",
                ProgramEv::DragRelease { over: None, .. } => "release",
                _ => "other",
            })
            .collect::<Vec<_>>();
        kinds.contains(&"release")
    });
    kinds.dedup();
    assert_eq!(kinds, ["offer", "motion", "release"]);
    let mut seen = Vec::new();
    wait("the drag's end", || {
        while let Some(e) = content.ui_rx.recv() {
            match e {
                UiEvent::Pointer {
                    item,
                    kind: PointerKind::Cancel,
                    ..
                } if item == card => seen.push("cancel".to_string()),
                UiEvent::DragOutEnded { item, dropped } => {
                    assert_eq!(
                        (item, dropped),
                        (
                            card,
                            Some(DropAt {
                                over_item: None,
                                world: [200.0, 160.0],
                                output: 0
                            })
                        )
                    );
                    seen.push("ended".to_string());
                }
                _ => {}
            }
        }
        seen.len() == 2
    });
    assert_eq!(seen, ["cancel", "ended"]);
    stage.status.program_input.lock().expect("input").clear();
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::DragOut {
            item: card,
            node: NodeRef(1),
            offer: offer.clone(),
            actions,
        })
    });
    wait("applied", || {
        stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) >= 3
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [610.0, 400.0],
        kind: PointerCtl::Motion,
    });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe {
        item: card,
        reply: tx,
    });
    rx.recv_timeout(PATIENCE).expect("probe");
    assert!(
        !stage
            .status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .any(|i| matches!(
                i.ev,
                ProgramEv::CanvasDrag { .. } | ProgramEv::DragMotion { .. }
            )),
        "no drag without a press held"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_pinned_box_stays_inside_the_usable_rectangle_and_content_hears_the_size_it_gets() {
    let (mut stage, mut content, [_card, toolbar, _corner]) = start();
    let configured = |content: &mut ContentEnds, evs: &mut Vec<UiEvent>, want: [f32; 2]| {
        wait("the configure", || {
            while let Some(e) = content.ui_rx.recv() {
                evs.push(e);
            }
            evs.iter().any(|e| matches!(e, UiEvent::Configure { item, size, .. } if *item == toolbar && *size == want))
        });
    };
    let mut evs = Vec::new();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: toolbar,
            pin: pin([0.5, 1.0], [0.0, -16.0]),
        })
    });
    wait_box(
        &mut stage,
        toolbar,
        ([400.0, 444.0], [300.0, 40.0]),
        "pinned",
    );
    stage.send(StageCtl::Usable {
        output: 0,
        rect: Some([100.0, 0.0, 200.0, 480.0]),
    });
    wait_box(
        &mut stage,
        toolbar,
        ([200.0, 444.0], [200.0, 40.0]),
        "clamped",
    );
    configured(&mut content, &mut evs, [200.0, 40.0]);
    stage.send(StageCtl::Usable {
        output: 0,
        rect: None,
    });
    wait_box(
        &mut stage,
        toolbar,
        ([400.0, 444.0], [300.0, 40.0]),
        "its own size again",
    );
    configured(&mut content, &mut evs, [300.0, 40.0]);
    stage.stop().expect("clean stop");
}

#[test]
fn a_drag_over_a_program_shows_its_answer_and_content_hears_the_move_it_finished() {
    use lince_stage::host::{CursorImage, CursorUpdate};
    use lince_stage::stage::proto::SurfaceCtl;
    use lince_stage::surfaces::TreeSurface;
    use lince_wire::{DragActions, DragBytes, DragData, DropAction};
    let image = |w: u32| CursorImage {
        width: w,
        height: w,
        hotspot: [1, 1],
        argb: Arc::from(vec![0xFF00_0000u32; (w * w) as usize]),
    };
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, card) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        for (shape, w) in [
            (CursorShape::Default, 24),
            (CursorShape::Grabbing, 20),
            (CursorShape::Move, 22),
            (CursorShape::NotAllowed, 26),
        ] {
            s.set_cursor_image(shape, Some(image(w)));
        }
        s.add_item(
            canvas,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("card")
    })
    .expect("stage");
    send(&mut content, 1, |t| {
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::CLICK,
                CursorShape::Default,
            )]))),
            ..Default::default()
        })
    });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(250.0, -150.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    wait("the card's map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1)
    });
    let cursor = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Cursor {
            output: 0,
            reply: tx,
        });
        match rx.recv_timeout(PATIENCE).expect("cursor") {
            CursorUpdate::Image { width, .. } => width,
            _ => 0,
        }
    };
    let motion = |stage: &mut StageHandle, pos: [f64; 2]| {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Motion,
        })
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [320.0, 200.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    wait("the press reached Content", || {
        let mut got = false;
        while let Some(e) = content.ui_rx.recv() {
            got |= matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if item == card);
        }
        got
    });
    let offer = vec![DragData {
        mime: "text/plain;charset=utf-8".into(),
        data: DragBytes::Bytes(Arc::from(&b"Buy milk"[..])),
    }];
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::DragOut {
            item: card,
            node: NodeRef(1),
            offer,
            actions: DragActions {
                copy: true,
                move_: true,
            },
        })
    });
    wait("applied", || {
        stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) >= 2
    });
    motion(&mut stage, [330.0, 210.0]);
    assert_eq!(cursor(&mut stage), 20, "over the canvas: the grabbing hand");
    motion(&mut stage, [600.0, 80.0]);
    assert_eq!(
        cursor(&mut stage),
        0,
        "no answer yet: still the grabbing hand"
    );
    stage.send(StageCtl::CanvasDragTarget { action: None });
    assert_eq!(cursor(&mut stage), 26, "refused: not allowed");
    stage.send(StageCtl::CanvasDragTarget {
        action: Some(DropAction::Move),
    });
    assert_eq!(cursor(&mut stage), 22, "a move");
    motion(&mut stage, [400.0, 300.0]);
    assert_eq!(cursor(&mut stage), 20);
    motion(&mut stage, [610.0, 90.0]);
    assert_eq!(cursor(&mut stage), 0);
    stage.send(StageCtl::CanvasDragTarget {
        action: Some(DropAction::Move),
    });
    assert_eq!(cursor(&mut stage), 22);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [610.0, 90.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    assert_eq!(cursor(&mut stage), 24, "the drag is over");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    let mut early = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        early.push(e);
    }
    assert!(
        !early.iter().any(|e| matches!(
            e,
            UiEvent::DragOutEnded { .. } | UiEvent::DragOutFinished { .. }
        )),
        "{early:?}"
    );
    stage.send(StageCtl::CanvasDragTarget { action: None });
    assert_eq!(cursor(&mut stage), 0);
    stage.send(StageCtl::CanvasDragFinished {
        action: Some(DropAction::Move),
    });
    stage.send(StageCtl::CanvasDragFinished { action: None });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    let mut finished = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        if let UiEvent::DragOutFinished { item, action } = e {
            finished.push((item, action));
        }
    }
    assert_eq!(finished, [(card, Some(DropAction::Move))]);
    stage.stop().expect("clean stop");
}

#[test]
fn content_dragged_out_onto_a_program_window_is_the_programs_drop_and_a_refused_drag_ends_at_once()
{
    use lince_stage::stage::ProgramEv;
    use lince_stage::stage::proto::SurfaceCtl;
    use lince_stage::surfaces::TreeSurface;
    use lince_wire::{DragActions, DragBytes, DragData};
    let (mut stage, mut content, [card, ..]) = start();
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(250.0, -150.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    let offer = vec![DragData {
        mime: "text/plain;charset=utf-8".into(),
        data: DragBytes::Bytes(Arc::from(&b"Buy milk"[..])),
    }];
    let actions = DragActions {
        copy: true,
        move_: false,
    };
    let mut turn = 1;
    let mut drag_out = |stage: &mut StageHandle, content: &mut ContentEnds| {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [320.0, 200.0],
            kind: PointerCtl::Press {
                button: button::LEFT,
            },
        });
        wait("the press reached Content", || {
            let mut got = false;
            while let Some(e) = content.ui_rx.recv() {
                got |= matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if item == card);
            }
            got
        });
        turn += 1;
        send(content, turn, |t| {
            t.shell.push(ShellRequest::DragOut {
                item: card,
                node: NodeRef(1),
                offer: offer.clone(),
                actions,
            })
        });
        wait("applied", || {
            stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) >= turn
        });
    };
    let ended = |content: &mut ContentEnds| {
        let mut end = None;
        wait("the drag's end", || {
            while let Some(e) = content.ui_rx.recv() {
                if let UiEvent::DragOutEnded { item, dropped } = e {
                    end = Some((item, dropped));
                }
            }
            end.is_some()
        });
        end.expect("ended")
    };
    drag_out(&mut stage, &mut content);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 80.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [650.0, 90.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let mut got = Vec::new();
    wait("the release over the window", || {
        let p = stage.status.program_input.lock().expect("input");
        got = p
            .iter()
            .filter_map(|i| match i.ev {
                ProgramEv::DragMotion { over, local, .. } => {
                    Some(("motion", i.window, over, local))
                }
                ProgramEv::DragRelease { over, local, .. } => {
                    Some(("release", i.window, over, local))
                }
                _ => None,
            })
            .collect();
        got.iter().any(|g| g.0 == "release")
    });
    assert_eq!(
        got,
        [
            ("motion", window, Some(window), [50.0, 40.0]),
            ("release", window, Some(window), [100.0, 50.0])
        ]
    );
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    let mut early = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        early.push(e);
    }
    assert!(
        !early.iter().any(|e| matches!(
            e,
            UiEvent::DragOutEnded { .. } | UiEvent::DragOutFinished { .. }
        )),
        "nothing before the program finishes: {early:?}"
    );
    stage.send(StageCtl::CanvasDragFinished {
        action: Some(lince_wire::DropAction::Copy),
    });
    let mut finished = None;
    wait("the program finished", || {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::DragOutFinished { item, action } = e {
                finished = Some((item, action));
            }
        }
        finished.is_some()
    });
    assert_eq!(
        finished,
        Some((card, Some(lince_wire::DropAction::Copy))),
        "a drop on a program is the program's"
    );
    stage.status.program_input.lock().expect("input").clear();
    drag_out(&mut stage, &mut content);
    stage.send(StageCtl::ProgramDrag { on: false });
    assert_eq!(ended(&mut content), (card, None));
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [610.0, 90.0],
        kind: PointerCtl::Motion,
    });
    wait("the window has the pointer again", || {
        stage
            .status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .any(|i| i.window == window && matches!(i.ev, ProgramEv::Motion { .. }))
    });
    assert!(
        !stage
            .status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .any(|i| matches!(i.ev, ProgramEv::DragMotion { .. })),
        "no drag after the refusal"
    );
    stage.stop().expect("clean stop");
}

/// A `HOVER` region (main's one-off for Content's hover highlight): Content hears the pointer
/// enter it and leave it, once each — nothing for motion inside it, nothing for motion over the
/// item's other regions — and a leave when the pointer leaves the output.
#[test]
fn a_hover_region_tells_content_when_the_pointer_enters_and_leaves_and_nothing_between() {
    let (mut stage, mut content, [card, _toolbar, _tip]) = start();
    send(&mut content, 2, |t| {
        let map = HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [20.0, 20.0, 40.0, 20.0],
                NodeRef(9),
                3,
                hit_flags::CLICK | hit_flags::HOVER,
                CursorShape::Pointer,
            ),
            HitRegion::rect(
                [100.0, 20.0, 40.0, 20.0],
                NodeRef(10),
                4,
                hit_flags::CLICK | hit_flags::HOVER,
                CursorShape::Pointer,
            ),
        ]);
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(map)),
            ..Default::default()
        });
    });
    wait("the map reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 2)
    });
    let mut evs = Vec::new();
    let mut hovers = |content: &mut ContentEnds, want: usize| {
        wait("hover events", || {
            while let Some(e) = content.ui_rx.recv() {
                evs.push(e);
            }
            evs.iter()
                .filter(|e| matches!(e, UiEvent::Hover { .. }))
                .count()
                >= want
        });
        evs.iter()
            .filter_map(|e| match e {
                UiEvent::Hover {
                    item,
                    node,
                    bind_gen,
                    on,
                } => Some((*item, node.0, *bind_gen, *on)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let motion = |stage: &mut StageHandle, pos: [f64; 2]| {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Motion,
        })
    };
    motion(&mut stage, [340.0, 213.0]);
    assert_eq!(hovers(&mut content, 1), vec![(card, 9, 3, true)]);
    for x in [342.0, 345.0, 350.0, 355.0] {
        motion(&mut stage, [x, 214.0]);
    }
    motion(&mut stage, [380.0, 250.0]);
    assert_eq!(
        hovers(&mut content, 2),
        vec![(card, 9, 3, true), (card, 9, 3, false)]
    );
    motion(&mut stage, [420.0, 213.0]);
    assert_eq!(hovers(&mut content, 3)[2..], [(card, 10, 4, true)]);
    motion(&mut stage, [425.0, 214.0]);
    motion(&mut stage, [600.0, 400.0]);
    assert_eq!(
        hovers(&mut content, 4)[2..],
        [(card, 10, 4, true), (card, 10, 4, false)]
    );
    motion(&mut stage, [420.0, 213.0]);
    assert_eq!(hovers(&mut content, 5)[4..], [(card, 10, 4, true)]);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [420.0, 213.0],
        kind: PointerCtl::Leave,
    });
    let all = hovers(&mut content, 6);
    assert_eq!(all[4..], [(card, 10, 4, true), (card, 10, 4, false)]);
    assert_eq!(all.len(), 6, "{all:?}");
    stage.stop().expect("clean stop");
}
