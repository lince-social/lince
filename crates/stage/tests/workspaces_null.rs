//! Switching the workspace a view shows (DS-54), the touchpad's vertical swipes (DS-55) and the
//! commands a binding runs (DS-56), from a flat view and from a view in 3D (DS-63), on a Stage with
//! no GPU: the test plays Content.

use lince_stage::geom::IRect;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::HostEvent;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::proto::{StageCtl, ViewProbe};
use lince_stage::stage::{PadGesture, PointerCtl};
use lince_wire::screen::{ScreenPin, command};
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, Lod, Mods, NodeRef,
    PointerKind, ShellRequest, Txn, UiEvent, button, hit_flags,
};
use lince_world::camera::Camera;
use lince_world::math::DVec3;
use lince_world::records::WorkspaceRecords;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// Evdev codes of the keys the tests press.
const KEY_F1: u32 = 59;
const KEY_F2: u32 = 60;
/// Their keysyms.
const XK_F1: u32 = 0xffbe;
const XK_F2: u32 = 0xffbf;

/// Rows, in the order the setup makes them.
const ROW_A: u32 = 0;
const ROW_T: u32 = 1;
const ROW_B: u32 = 2;
const ROW_P: u32 = 3;
/// The output's screen layer (made when the toolbar is pinned) and the strip a slide makes.
const OVERLAY: u32 = 1;
const STRIP: u32 = 2;

/// One output of 800 × 480 at 240 Hz and two canvas workspaces, in the order A, B:
/// - A (shown by canvas view 0, camera at the origin, zoom 1: device = world + (400, 240)): card
///   `a`, 200 × 100 at world (−150, 0), so device 150–350 × 190–290, with a button at device
///   (160–180, 230–250); toolbar `t`, 100 × 30, pinned to the screen's top-left (A's screen layer
///   is view 1);
/// - B (camera saved at (1000, 0), zoom 1): card `b`, 200 × 100 at world (1000, 150), the lower
///   part of what B's camera shows (it is in a strip that shows the bottom of B); panel `p`, 60 × 40,
///   pinned to the screen's top-right.
///
/// `F1` is bound to `OPEN_OVERVIEW` (Content's command) and `F2` to `WORKSPACE_NEXT`.
struct Rig {
    stage: StageHandle,
    content: ContentEnds,
    a: ItemId,
    t: ItemId,
    b: ItemId,
    p: ItemId,
    ws_a: u8,
    ws_b: u8,
}

fn start() -> Rig {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (ws_a, ws_b, a, t, b, p)) =
        spawn_null(NullStageConfig::default(), ends, |s| {
            let ws_a = s.add_workspace();
            let ws_b = s.add_workspace();
            let v = s.add_view(0, ws_a);
            s.set_camera(v, [0.0, 0.0], 1.0);
            let a = s
                .add_item(
                    ws_a,
                    Pose::flat(-150.0, 0.0),
                    [100.0, 50.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("a");
            let t = s
                .add_item(
                    ws_a,
                    Pose::flat(0.0, 0.0),
                    [50.0, 15.0, 0.0],
                    0xFF40_4040,
                    Authority::Authored,
                )
                .expect("t");
            let b = s
                .add_item(
                    ws_b,
                    Pose::flat(1000.0, 150.0),
                    [100.0, 50.0, 0.0],
                    0xFF30_3030,
                    Authority::Authored,
                )
                .expect("b");
            let p = s
                .add_item(
                    ws_b,
                    Pose::flat(0.0, 0.0),
                    [30.0, 20.0, 0.0],
                    0xFF50_5050,
                    Authority::Authored,
                )
                .expect("p");
            s.set_workspace_camera(ws_b, [1000.0, 0.0], 1.0);
            s.set_workspace_order(&[ws_a, ws_b]);
            s.set_binding(Mods(0), XK_F1, Some(command::OPEN_OVERVIEW));
            s.set_binding(Mods(0), XK_F2, Some(command::WORKSPACE_NEXT));
            (ws_a, ws_b, a, t, b, p)
        })
        .expect("stage");
    let card = |n: u32| {
        Arc::new(HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(n),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [10.0, 40.0, 20.0, 20.0],
                NodeRef(n + 1),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            ),
        ]))
    };
    let button_map = |n: u32, w: f32, h: f32| {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, w, h],
            NodeRef(n),
            1,
            hit_flags::CLICK,
            CursorShape::Pointer,
        )]))
    };
    send(&mut content, 1, |tx| {
        tx.shell.push(ShellRequest::Pin {
            item: t,
            pin: Some(ScreenPin::at([10.0, 10.0])),
        });
        tx.shell.push(ShellRequest::Pin {
            item: p,
            pin: Some(ScreenPin {
                anchor: [1.0, 0.0],
                offset: [-10.0, 10.0],
                scale: 1.0,
            }),
        });
        tx.items.push(ItemUpdate {
            item: a,
            hit: Some(card(10)),
            ..Default::default()
        });
        tx.items.push(ItemUpdate {
            item: b,
            hit: Some(card(20)),
            ..Default::default()
        });
        tx.items.push(ItemUpdate {
            item: t,
            hit: Some(button_map(30, 100.0, 30.0)),
            ..Default::default()
        });
        tx.items.push(ItemUpdate {
            item: p,
            hit: Some(button_map(40, 60.0, 40.0)),
            ..Default::default()
        });
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (ptx, prx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: t,
            reply: ptx,
        });
        let probe = prx.recv_timeout(PATIENCE).expect("probe");
        if !probe.maps.is_empty() && probe.flipped_turn.iter().all(|&turn| turn >= 1) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    drain(&mut content);
    Rig {
        stage,
        content,
        a,
        t,
        b,
        p,
        ws_a,
        ws_b,
    }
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

fn drain(content: &mut ContentEnds) -> Vec<UiEvent> {
    let mut out = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        out.push(e);
    }
    out
}

/// Everything Content has heard once the Stage answers a probe sent now: the events of all the
/// input sent before it, which the Stage handles in order.
fn barrier(stage: &mut StageHandle, content: &mut ContentEnds) -> Vec<UiEvent> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    drain(content)
}

/// Everything Content has heard once the Stage has applied more than `before` transactions.
fn applied(stage: &mut StageHandle, content: &mut ContentEnds, before: u64) -> Vec<UiEvent> {
    let deadline = Instant::now() + PATIENCE;
    while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) <= before {
        assert!(Instant::now() < deadline, "the transaction was applied");
        std::thread::sleep(Duration::from_millis(1));
    }
    barrier(stage, content)
}

fn txns(stage: &StageHandle) -> u64 {
    stage.status.txns.load(std::sync::atomic::Ordering::Relaxed)
}

/// Every event until one `pick` accepts, within the ceiling — with whatever came in the same
/// batch after it (a loaded machine delivers the events of several turns at once; dropping the
/// rest would lose them).
fn until(
    content: &mut ContentEnds,
    what: &str,
    mut pick: impl FnMut(&UiEvent) -> bool,
) -> Vec<UiEvent> {
    let deadline = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        let batch = drain(content);
        let done = batch.iter().any(&mut pick);
        seen.extend(batch);
        if done {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out waiting for {what}; heard {seen:?}");
}

fn shown(content: &mut ContentEnds, ws: u8) -> Vec<UiEvent> {
    until(
        content,
        "the workspace shown",
        |e| matches!(e, UiEvent::WorkspaceShown { output: 0, workspace } if *workspace == ws),
    )
}

fn selection(content: &mut ContentEnds) -> Vec<ItemId> {
    let heard = until(content, "a selection", |e| {
        matches!(e, UiEvent::Selection { .. })
    });
    heard
        .iter()
        .rev()
        .find_map(|e| {
            if let UiEvent::Selection { items, .. } = e {
                Some(items.clone())
            } else {
                None
            }
        })
        .expect("a selection")
}

fn show(stage: &mut StageHandle, view: u32, workspace: u8) {
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view,
        workspace,
    }));
}

fn click(stage: &mut StageHandle, btn: u32, pos: [f64; 2]) {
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

fn key(stage: &mut StageHandle, code: u32) {
    stage.send(StageCtl::RawKey {
        code,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::RawKey {
        code,
        pressed: false,
        t_dev: lince_wire::now_ns(),
    });
}

/// A touchpad gesture at device time `t_dev`, as a host reports it: the fingers' speed is taken
/// from the device's times, so how late a loaded machine lets the Stage handle the events cannot
/// turn a slow swipe into a flick, or a flick into a slow swipe.
fn gesture_at(stage: &mut StageHandle, g: PadGesture, t_dev: u64) {
    stage.send(StageCtl::Host(HostEvent::Pointer {
        output: 0,
        pos: [400.0, 300.0],
        kind: PointerCtl::Gesture(g),
        t_dev,
    }));
}

/// A gesture whose speed does not matter, at the time it is sent.
fn gesture(stage: &mut StageHandle, g: PadGesture) {
    gesture_at(stage, g, lince_wire::now_ns());
}

/// A device clock for a gesture's events: a second in the past, so every event of the gesture is
/// stamped before the Stage handles it, as a device stamps it.
fn device_clock() -> u64 {
    lince_wire::now_ns().saturating_sub(1_000_000_000)
}

const MS: u64 = 1_000_000;

/// What `view` draws once a frame composed after everything sent before.
fn probe(stage: &mut StageHandle, view: u32) -> ViewProbe {
    let frames = stage.probe(view).expect("probe").frames;
    stage.send(StageCtl::Redraw { output: 0 });
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = stage.probe(view).expect("probe");
        if p.frames > frames {
            return p;
        }
        assert!(Instant::now() < deadline, "a frame was composed");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn rows(p: &ViewProbe) -> Vec<u32> {
    p.visible.iter().map(|v| v.0).collect()
}

/// The newest level Content heard asked for `item`, if any.
fn last_demand(heard: &[UiEvent], item: ItemId) -> Option<Lod> {
    heard.iter().rev().find_map(|e| match e {
        UiEvent::Demand { item: i, level, .. } if *i == item => Some(*level),
        _ => None,
    })
}

#[test]
fn a_switched_view_shows_the_other_workspace_with_its_camera_and_content_hears_the_new_demand() {
    let mut r = start();
    show(&mut r.stage, 0, r.ws_b);
    let mut heard = shown(&mut r.content, r.ws_b);
    let p0 = probe(&mut r.stage, 0);
    assert_eq!(
        (p0.centre, p0.zoom),
        ([1000.0, 0.0], 1.0),
        "B's saved camera"
    );
    assert!(
        rows(&p0).contains(&ROW_B) && !rows(&p0).contains(&ROW_A),
        "{:?}",
        p0.visible
    );
    let p1 = probe(&mut r.stage, OVERLAY);
    assert!(
        rows(&p1).contains(&ROW_P) && !rows(&p1).contains(&ROW_T),
        "{:?}",
        p1.visible
    );
    heard.extend(barrier(&mut r.stage, &mut r.content));
    assert!(
        last_demand(&heard, r.b).is_some_and(|l| l >= Lod::Summary),
        "B's card is asked for: {heard:?}"
    );
    assert!(
        last_demand(&heard, r.p).is_some_and(|l| l >= Lod::Summary),
        "B's panel is asked for"
    );
    assert_eq!(
        last_demand(&heard, r.a),
        Some(Lod::Hidden),
        "A's card is no longer asked for"
    );
    assert_eq!(
        last_demand(&heard, r.t),
        Some(Lod::Hidden),
        "nor A's toolbar"
    );
    r.stage.send(StageCtl::Camera {
        view: 0,
        centre: [1100.0, 50.0],
        zoom: 1.0,
    });
    show(&mut r.stage, 0, r.ws_a);
    let heard = shown(&mut r.content, r.ws_a);
    let p0 = probe(&mut r.stage, 0);
    assert_eq!((p0.centre, p0.zoom), ([0.0, 0.0], 1.0), "A's camera, kept");
    assert!(rows(&p0).contains(&ROW_A) && !rows(&p0).contains(&ROW_B));
    let p1 = probe(&mut r.stage, OVERLAY);
    assert!(
        rows(&p1).contains(&ROW_T) && !rows(&p1).contains(&ROW_P),
        "A's toolbar again: {:?}",
        p1.visible
    );
    let mut heard = heard;
    heard.extend(barrier(&mut r.stage, &mut r.content));
    assert!(last_demand(&heard, r.a).is_some_and(|l| l >= Lod::Summary));
    assert_eq!(last_demand(&heard, r.b), Some(Lod::Hidden));
    show(&mut r.stage, 0, r.ws_b);
    shown(&mut r.content, r.ws_b);
    assert_eq!(
        probe(&mut r.stage, 0).centre,
        [1100.0, 50.0],
        "B where it was left"
    );
    show(&mut r.stage, 0, r.ws_b);
    show(&mut r.stage, 0, 2);
    assert!(
        !barrier(&mut r.stage, &mut r.content)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. }))
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn what_no_view_shows_lets_go_of_the_focus_and_the_selection_and_takes_no_press() {
    let mut r = start();
    r.stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut r.stage, button::RIGHT, [250.0, 240.0]);
    r.stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(selection(&mut r.content), vec![r.a]);
    r.stage.send(StageCtl::Focus { item: r.a });
    barrier(&mut r.stage, &mut r.content);
    show(&mut r.stage, 0, r.ws_b);
    click(&mut r.stage, button::LEFT, [170.0, 240.0]);
    let mut heard = shown(&mut r.content, r.ws_b);
    heard.extend(barrier(&mut r.stage, &mut r.content));
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, UiEvent::Focus { item, gained: false, .. } if *item == r.a)),
        "{heard:?}"
    );
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, UiEvent::Selection { items, .. } if items.is_empty())),
        "{heard:?}"
    );
    assert!(
        !heard
            .iter()
            .any(|e| matches!(e, UiEvent::Pointer { item, .. } if *item == r.a)),
        "{heard:?}"
    );
    probe(&mut r.stage, 0);
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    click(&mut r.stage, button::LEFT, [320.0, 390.0]);
    until(
        &mut r.content,
        "B's press",
        |e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if *item == r.b),
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn the_commands_move_through_the_users_order_and_a_binding_runs_contents_commands() {
    let mut r = start();
    send(&mut r.content, 2, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_NEXT,
        })
    });
    shown(&mut r.content, r.ws_b);
    let before = txns(&r.stage);
    send(&mut r.content, 3, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_NEXT,
        })
    });
    assert!(
        !applied(&mut r.stage, &mut r.content, before)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. }))
    );
    send(&mut r.content, 4, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_PREVIOUS,
        })
    });
    shown(&mut r.content, r.ws_a);
    send(&mut r.content, 5, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::select_workspace(1),
        })
    });
    shown(&mut r.content, r.ws_b);
    let before = txns(&r.stage);
    send(&mut r.content, 6, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::select_workspace(7),
        })
    });
    assert!(
        !applied(&mut r.stage, &mut r.content, before)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. }))
    );
    send(&mut r.content, 7, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::select_workspace(0),
        })
    });
    shown(&mut r.content, r.ws_a);
    key(&mut r.stage, KEY_F2);
    shown(&mut r.content, r.ws_b);
    key(&mut r.stage, KEY_F1);
    until(
        &mut r.content,
        "Content's command",
        |e| matches!(e, UiEvent::Command { item: None, command, .. } if *command == command::OPEN_OVERVIEW),
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn three_fingers_down_slide_the_next_workspace_in_and_commit_past_a_quarter() {
    let mut r = start();
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 });
    for _ in 0..5 {
        gesture(&mut r.stage, PadGesture::SwipeUpdate { delta: [0.0, 30.0] });
    }
    let p0 = probe(&mut r.stage, 0);
    assert_eq!(
        p0.centre,
        [0.0, -75.0],
        "A's view of its own canvas, 150 px lower"
    );
    let strip = probe(&mut r.stage, STRIP);
    assert_eq!(strip.centre, [1000.0, 165.0], "B's bottom 150 px");
    assert!(rows(&strip).contains(&ROW_B), "{:?}", strip.visible);
    assert!(
        !barrier(&mut r.stage, &mut r.content)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. })),
        "nothing is switched while the fingers move"
    );
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: false });
    shown(&mut r.content, r.ws_b);
    let p0 = probe(&mut r.stage, 0);
    assert_eq!((p0.centre, p0.zoom), ([1000.0, 0.0], 1.0));
    assert!(rows(&p0).contains(&ROW_B), "{:?}", p0.visible);
    assert!(
        r.stage.settle(Duration::from_millis(20), PATIENCE),
        "at rest once the slide is done"
    );
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 });
    for _ in 0..5 {
        gesture(
            &mut r.stage,
            PadGesture::SwipeUpdate {
                delta: [0.0, -30.0],
            },
        );
    }
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: false });
    shown(&mut r.content, r.ws_a);
    assert_eq!(probe(&mut r.stage, 0).centre, [0.0, 0.0]);
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_short_slow_swipe_springs_back_and_withdraws_what_it_showed_and_a_flick_commits() {
    let mut r = start();
    let t = device_clock();
    gesture_at(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 }, t);
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeUpdate { delta: [0.0, 20.0] },
        t + 10 * MS,
    );
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeUpdate { delta: [0.0, 40.0] },
        t + 160 * MS,
    );
    assert!(
        rows(&probe(&mut r.stage, STRIP)).contains(&ROW_B),
        "B's card shows in the strip"
    );
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeEnd { cancelled: false },
        t + 310 * MS,
    );
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = probe(&mut r.stage, 0);
        if p.centre == [0.0, 0.0]
            && rows(&p).contains(&ROW_A)
            && r.stage.settle(Duration::from_millis(20), PATIENCE)
        {
            break;
        }
        assert!(Instant::now() < deadline, "the canvas came back");
    }
    let heard = barrier(&mut r.stage, &mut r.content);
    assert!(
        !heard
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. })),
        "{heard:?}"
    );
    assert!(
        last_demand(&heard, r.b).is_none_or(|l| l == Lod::Hidden),
        "what the strip showed is no longer asked for: {heard:?}"
    );
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 });
    for _ in 0..6 {
        gesture(&mut r.stage, PadGesture::SwipeUpdate { delta: [0.0, 30.0] });
    }
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: true });
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    assert!(
        !barrier(&mut r.stage, &mut r.content)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. }))
    );
    assert_eq!(probe(&mut r.stage, 0).centre, [0.0, 0.0]);
    let t = device_clock();
    gesture_at(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 }, t);
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeUpdate { delta: [0.0, 30.0] },
        t + 10 * MS,
    );
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeUpdate { delta: [0.0, 30.0] },
        t + 20 * MS,
    );
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeEnd { cancelled: false },
        t + 25 * MS,
    );
    shown(&mut r.content, r.ws_b);
    r.stage.stop().expect("clean stop");
}

#[test]
fn four_fingers_down_open_overview_and_up_close_it() {
    let mut r = start();
    let is = |c: u32| move |e: &UiEvent| matches!(e, UiEvent::Command { item: None, command, .. } if *command == c);
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 4 });
    for _ in 0..4 {
        gesture(&mut r.stage, PadGesture::SwipeUpdate { delta: [0.0, 40.0] });
    }
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: false });
    until(
        &mut r.content,
        "Overview opened",
        is(command::OPEN_OVERVIEW),
    );
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 4 });
    for _ in 0..4 {
        gesture(
            &mut r.stage,
            PadGesture::SwipeUpdate {
                delta: [0.0, -40.0],
            },
        );
    }
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: false });
    until(
        &mut r.content,
        "Overview closed",
        is(command::CLOSE_OVERVIEW),
    );
    let t = device_clock();
    gesture_at(&mut r.stage, PadGesture::SwipeBegin { fingers: 4 }, t);
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeUpdate { delta: [0.0, 20.0] },
        t + 10 * MS,
    );
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeUpdate { delta: [0.0, 20.0] },
        t + 160 * MS,
    );
    gesture_at(
        &mut r.stage,
        PadGesture::SwipeEnd { cancelled: false },
        t + 310 * MS,
    );
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 4 });
    gesture(
        &mut r.stage,
        PadGesture::SwipeUpdate {
            delta: [0.0, 200.0],
        },
    );
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: true });
    let heard = barrier(&mut r.stage, &mut r.content);
    assert!(
        !heard
            .iter()
            .any(|e| matches!(e, UiEvent::Command { .. } | UiEvent::WorkspaceShown { .. })),
        "{heard:?}"
    );
    r.stage.stop().expect("clean stop");
}

/// A 3D camera looking north-down from `x` units east, with the null output's aspect.
fn cam(x: f64) -> Camera {
    Camera::from_yaw_pitch(
        DVec3::new(x, 1500.0, 1800.0),
        0.0,
        -0.7,
        1.05,
        0.5,
        800.0 / 480.0,
    )
}

/// One output of 800 × 480 and two canvas workspaces in the order A, C: A flat (a card at world
/// (−150, 0)); C spatial over an empty World (a card at the origin), shown by canvas view 0 in 3D
/// through `cam(0)`, its saved 3D camera.
struct Rig3d {
    stage: StageHandle,
    content: ContentEnds,
    ws_a: u8,
    ws_c: u8,
    world: usize,
}

fn start_3d() -> Rig3d {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, (ws_a, ws_c, world)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws_a = s.add_workspace();
        let ws_c = s.add_workspace();
        let v = s.add_view(0, ws_c);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws_a,
            Pose::flat(-150.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("a");
        s.add_item(
            ws_c,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 10.0],
            0xFF30_3030,
            Authority::Authored,
        )
        .expect("c");
        let world = s.world_install(ws_c, WorkspaceRecords::default());
        s.set_workspace_spatial(ws_c, Some((world, cam(0.0))));
        s.set_workspace_order(&[ws_a, ws_c]);
        (ws_a, ws_c, world)
    })
    .expect("stage");
    let mut stage = stage;
    shown(&mut content, ws_c);
    let _ = barrier(&mut stage, &mut content);
    Rig3d {
        stage,
        content,
        ws_a,
        ws_c,
        world,
    }
}

/// What every view shows and every workspace keeps, once everything sent before is handled.
fn ws_probe(stage: &mut StageHandle) -> WorkspacesProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

/// View `v`'s World and 3D camera position, while it is in 3D.
fn in_3d(p: &WorkspacesProbe, v: u32) -> Option<(usize, DVec3)> {
    p.views[v as usize].2.map(|(w, c)| (w, c.pos))
}

const FULL: IRect = IRect {
    x0: 0,
    y0: 0,
    x1: 800,
    y1: 480,
};

#[test]
fn a_canvas_in_3d_leaves_it_for_a_flat_workspace_and_comes_back_through_the_camera_it_was_left_at()
{
    let mut r = start_3d();
    let p = ws_probe(&mut r.stage);
    assert_eq!(p.views[0].0, r.ws_c);
    let (world, c) = p.views[0].2.expect("C shows in 3D");
    assert_eq!(
        (world, c.pos, c.aspect),
        (r.world, cam(0.0).pos, 800.0 / 480.0)
    );
    r.stage
        .send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
            view: 0,
            camera: cam(250.0),
        }));
    assert_eq!(
        in_3d(&ws_probe(&mut r.stage), 0),
        Some((r.world, cam(250.0).pos))
    );
    send(&mut r.content, 1, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_PREVIOUS,
        })
    });
    shown(&mut r.content, r.ws_a);
    let p = ws_probe(&mut r.stage);
    assert_eq!((p.views[0].0, in_3d(&p, 0)), (r.ws_a, None), "A shows flat");
    assert_eq!(
        p.kept[r.ws_c as usize].map(|(w, c)| (w, c.pos)),
        Some((r.world, cam(250.0).pos)),
        "C keeps the camera it was left at"
    );
    send(&mut r.content, 2, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_NEXT,
        })
    });
    shown(&mut r.content, r.ws_c);
    assert_eq!(
        in_3d(&ws_probe(&mut r.stage), 0),
        Some((r.world, cam(250.0).pos))
    );
    show(&mut r.stage, 0, r.ws_a);
    shown(&mut r.content, r.ws_a);
    assert_eq!(in_3d(&ws_probe(&mut r.stage), 0), None);
    show(&mut r.stage, 0, r.ws_c);
    shown(&mut r.content, r.ws_c);
    assert_eq!(
        in_3d(&ws_probe(&mut r.stage), 0),
        Some((r.world, cam(250.0).pos))
    );
    r.stage.send(StageCtl::Workspaces(WorkspacesCtl::Spatial {
        workspace: r.ws_c,
        spatial: Some((r.world, cam(-400.0))),
    }));
    assert_eq!(
        in_3d(&ws_probe(&mut r.stage), 0),
        Some((r.world, cam(-400.0).pos))
    );
    r.stage.send(StageCtl::Workspaces(WorkspacesCtl::Spatial {
        workspace: r.ws_c,
        spatial: None,
    }));
    assert_eq!(in_3d(&ws_probe(&mut r.stage), 0), None);
    show(&mut r.stage, 0, r.ws_a);
    shown(&mut r.content, r.ws_a);
    show(&mut r.stage, 0, r.ws_c);
    shown(&mut r.content, r.ws_c);
    let p = ws_probe(&mut r.stage);
    assert_eq!((in_3d(&p, 0), p.kept[r.ws_c as usize]), (None, None));
    r.stage.stop().expect("clean stop");
}

#[test]
fn three_fingers_slide_a_canvas_in_3d_whole_and_it_comes_back_in_3d() {
    let mut r = start_3d();
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 });
    for _ in 0..5 {
        gesture(
            &mut r.stage,
            PadGesture::SwipeUpdate {
                delta: [0.0, -30.0],
            },
        );
    }
    let p = ws_probe(&mut r.stage);
    assert_eq!(p.views[0].1, IRect::new(0, -150, 800, 330));
    assert_eq!(in_3d(&p, 0), Some((r.world, cam(0.0).pos)));
    let strip = p.outputs[0]
        .iter()
        .copied()
        .find(|&v| v != 0)
        .expect("the strip is on the output");
    assert_eq!(
        (
            p.views[strip as usize].0,
            p.views[strip as usize].1,
            in_3d(&p, strip)
        ),
        (r.ws_a, IRect::new(0, 330, 800, 480), None)
    );
    assert!(
        !barrier(&mut r.stage, &mut r.content)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. })),
        "nothing is switched while the fingers move"
    );
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: false });
    shown(&mut r.content, r.ws_a);
    let p = ws_probe(&mut r.stage);
    assert_eq!((p.views[0].1, in_3d(&p, 0)), (FULL, None));
    assert_eq!(
        p.kept[r.ws_c as usize].map(|(_, c)| c.pos),
        Some(cam(0.0).pos)
    );
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 });
    for _ in 0..5 {
        gesture(&mut r.stage, PadGesture::SwipeUpdate { delta: [0.0, 30.0] });
    }
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: false });
    shown(&mut r.content, r.ws_c);
    let p = ws_probe(&mut r.stage);
    assert_eq!(
        (p.views[0].1, in_3d(&p, 0)),
        (FULL, Some((r.world, cam(0.0).pos)))
    );
    gesture(&mut r.stage, PadGesture::SwipeBegin { fingers: 3 });
    for _ in 0..5 {
        gesture(
            &mut r.stage,
            PadGesture::SwipeUpdate {
                delta: [0.0, -30.0],
            },
        );
    }
    gesture(&mut r.stage, PadGesture::SwipeEnd { cancelled: true });
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = ws_probe(&mut r.stage);
        if p.views[0].1 == FULL && p.outputs[0] == [0] {
            assert_eq!(
                (p.views[0].0, in_3d(&p, 0)),
                (r.ws_c, Some((r.world, cam(0.0).pos)))
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the slide sprang back: {:?}",
            p.views[0]
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        !barrier(&mut r.stage, &mut r.content)
            .iter()
            .any(|e| matches!(e, UiEvent::WorkspaceShown { .. }))
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_hidden_workspaces_streams_go_back_two_seconds_after_it_leaves_the_view_and_come_again_with_it()
{
    use lince_stage::scene::types::StyleId;
    use lince_stage::shell::EdgeRec;
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (heavy, light)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let heavy = s.add_workspace();
        let light = s.add_workspace();
        let v = s.add_view(0, heavy);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let rows: Vec<u32> = (0..1000)
            .map(|k| {
                let item = s
                    .add_item(
                        heavy,
                        Pose::flat((k % 40) as f64 * 250.0, (k / 40) as f64 * 150.0),
                        [100.0, 50.0, 0.0],
                        0xFF20_2020,
                        Authority::Authored,
                    )
                    .expect("card");
                s.item_row(item).expect("its row")
            })
            .collect();
        let link = |a: u32, b: u32| EdgeRec {
            a: rows[a as usize],
            b: rows[b as usize],
            style: StyleId(0),
            colour: 0xFF80_8080,
            flags: 0,
        };
        let mut edges: Vec<EdgeRec> = (0..1000u32)
            .filter(|k| k % 40 != 39)
            .map(|k| link(k, k + 1))
            .collect();
        edges.extend(
            (0..1000u32)
                .filter(|k| k + 40 < 1000)
                .map(|k| link(k, k + 40)),
        );
        edges.extend(
            (0..1000u32 - 40)
                .take(2000 - edges.len())
                .map(|k| link(k, k + 41)),
        );
        assert_eq!(edges.len(), 2000);
        s.set_edges(heavy, edges);
        s.add_item(
            light,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF30_3030,
            Authority::Authored,
        )
        .expect("light card");
        s.set_workspace_order(&[heavy, light]);
        (heavy, light)
    })
    .expect("stage");
    shown(&mut content, heavy);
    probe(&mut stage, 0);
    let before = ws_probe(&mut stage);
    assert_eq!(
        before.streams[heavy as usize][..2],
        [1000, 2000],
        "{:?}",
        before.streams
    );
    show(&mut stage, 0, light);
    shown(&mut content, light);
    probe(&mut stage, 0);
    let after = ws_probe(&mut stage);
    assert_eq!(
        after.stream_prims(heavy),
        before.stream_prims(heavy),
        "kept at the switch"
    );
    assert!(after.stream_prims(light) >= 1);
    let deadline = Instant::now() + PATIENCE;
    let released = loop {
        let p = ws_probe(&mut stage);
        if p.released >= 1 {
            break p;
        }
        assert!(Instant::now() < deadline, "the hidden streams went");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(released.streams[heavy as usize], [0, 0, 0]);
    assert_eq!(
        released.stream_prims(light),
        after.stream_prims(light),
        "the shown workspace keeps its streams"
    );
    assert!(
        released.arena_free >= after.arena_free + 3000,
        "the arena has them back: {} → {} free prims",
        after.arena_free,
        released.arena_free
    );
    println!(
        "a hidden heavy workspace's streams: {} prims ({} KiB) held until 2 s after the switch, then released; arena free {} → {} prims",
        before.stream_prims(heavy),
        before.stream_prims(heavy) as u64 * 32 / 1024,
        after.arena_free,
        released.arena_free
    );
    show(&mut stage, 0, heavy);
    shown(&mut content, heavy);
    let p0 = probe(&mut stage, 0);
    assert_eq!(
        ws_probe(&mut stage).streams[heavy as usize][..2],
        [1000, 2000]
    );
    assert!(!p0.commands.is_empty(), "drawn again");
    show(&mut stage, 0, light);
    show(&mut stage, 0, heavy);
    shown(&mut content, heavy);
    let p = ws_probe(&mut stage);
    assert_eq!(
        p.released, released.released,
        "nothing released while it was shown again"
    );
    assert_eq!(p.streams[heavy as usize][..2], [1000, 2000]);
    stage.stop().expect("clean stop");
}

#[test]
fn each_output_keeps_its_own_history_and_back_returns_to_the_last_one_shown() {
    let mut r = start();
    show(&mut r.stage, 0, r.ws_b);
    shown(&mut r.content, r.ws_b);
    assert_eq!(ws_probe(&mut r.stage).history[0], vec![r.ws_a]);
    send(&mut r.content, 2, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_BACK,
        })
    });
    shown(&mut r.content, r.ws_a);
    assert_eq!(ws_probe(&mut r.stage).history[0], vec![r.ws_b]);
    send(&mut r.content, 3, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_BACK,
        })
    });
    shown(&mut r.content, r.ws_b);
    r.stage.send(StageCtl::Workspaces(WorkspacesCtl::History {
        output: 0,
        history: vec![r.ws_a, 2, r.ws_b, r.ws_a],
    }));
    let p = ws_probe(&mut r.stage);
    assert_eq!(p.history[0], vec![r.ws_a]);
    send(&mut r.content, 4, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::WORKSPACE_BACK,
        })
    });
    shown(&mut r.content, r.ws_a);
    r.stage.stop().expect("clean stop");
}
