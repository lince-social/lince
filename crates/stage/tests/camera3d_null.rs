//! The 3D camera's input (DS-68, DS-75) on a Stage with no GPU: held fly and turn commands taken
//! only while no text field has the keyboard (nothing has it, or an element `Tab` reached) and the
//! pointer's output shows a canvas in 3D, released whatever the modifiers at the release; a drag
//! on the background of a canvas in 3D as look, the wheel and the touchpad's pinch as wheel steps;
//! added up until the controller takes them; a flat canvas as before. The test plays the
//! controller with `Camera3dCtl::Take`.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::input::camera3d::{Camera3dCtl, CameraInput};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::WorkspacesCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{HitProbe, PadGesture, PointerCtl};
use lince_wire::screen::command;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ImeState, ItemUpdate, Mods, NodeRef, TabOut, Txn,
    UiEvent, button, hit_flags,
};
use lince_world::camera::Camera;
use lince_world::math::DVec3;
use lince_world::records::WorkspaceRecords;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

/// Evdev codes and keysyms of the keys the test presses.
const KEY_W: u32 = 17;
const KEY_D: u32 = 32;
const KEY_LEFT: u32 = 105;
const KEY_LEFTSHIFT: u32 = 42;
const XK_W: u32 = 0x77;
const XK_D: u32 = 0x64;
const XK_LEFT: u32 = 0xff51;

/// The held bit of a camera command.
const fn bit(cmd: u32) -> u16 {
    match command::camera_bit(cmd) {
        Some(b) => b,
        None => 0,
    }
}

const FORWARD: u16 = bit(command::CAMERA_FORWARD);
const RIGHT: u16 = bit(command::CAMERA_RIGHT);
const TURN_LEFT: u16 = bit(command::CAMERA_TURN_LEFT);

/// One output of 800 × 480; canvas view 0 shows workspace C in 3D over an empty World; workspace
/// F is flat, with a card. `W`, `D` and the left arrow are bound to fly forward, right and turn
/// left.
fn start() -> (StageHandle, ContentEnds, u8, u8, u32) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, (c, f, card)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let c = s.add_workspace();
        let f = s.add_workspace();
        let v = s.add_view(0, c);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                c,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 10.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("card");
        s.add_item(
            f,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF30_3030,
            Authority::Authored,
        )
        .expect("flat card");
        let world = s.world_install(c, WorkspaceRecords::default());
        s.set_workspace_spatial(
            c,
            Some((
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 1500.0, 1800.0),
                    0.0,
                    -0.7,
                    1.05,
                    0.5,
                    800.0 / 480.0,
                ),
            )),
        );
        s.set_binding(Mods(0), XK_W, Some(command::CAMERA_FORWARD));
        s.set_binding(Mods(0), XK_D, Some(command::CAMERA_RIGHT));
        s.set_binding(Mods(0), XK_LEFT, Some(command::CAMERA_TURN_LEFT));
        (c, f, card)
    })
    .expect("stage");
    (stage, content, c, f, card)
}

/// What the controller takes now, and whether input was held before the take.
fn take(stage: &mut StageHandle) -> (CameraInput, bool) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Camera3d(Camera3dCtl::Take { view: 0, reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

fn key(stage: &mut StageHandle, code: u32, pressed: bool) {
    stage.send(StageCtl::RawKey {
        code,
        pressed,
        t_dev: lince_wire::now_ns(),
    });
}

fn pointer(stage: &mut StageHandle, pos: [f64; 2], kind: PointerCtl) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind,
    });
}

#[test]
fn held_commands_are_the_cameras_unless_a_field_has_the_keyboard_and_let_go_at_their_release() {
    let (mut stage, mut content, _c, _f, card) = start();
    pointer(&mut stage, [400.0, 240.0], PointerCtl::Motion);
    let t0 = lince_wire::now_ns();
    key(&mut stage, KEY_W, true);
    key(&mut stage, KEY_D, true);
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, active), (FORWARD | RIGHT, true));
    assert!(input.since >= t0, "since the first key went down");
    key(&mut stage, KEY_W, false);
    let (input2, _) = take(&mut stage);
    assert_eq!(input2.held, RIGHT);
    // Not strictly later: a frame may have taken at its present time, ahead of this take's now.
    assert!(input2.since >= input.since);
    key(&mut stage, KEY_LEFTSHIFT, true);
    key(&mut stage, KEY_D, false);
    key(&mut stage, KEY_LEFTSHIFT, false);
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, active), (0, false));
    key(&mut stage, KEY_LEFT, true);
    assert_eq!(take(&mut stage).0.held, TURN_LEFT);
    stage.send(StageCtl::Focus { item: card });
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, active), (0, false));
    key(&mut stage, KEY_LEFT, false);
    field_focused(&mut stage, &mut content, card, true);
    key(&mut stage, KEY_W, true);
    key(&mut stage, KEY_W, false);
    assert_eq!(
        take(&mut stage).0.held,
        0,
        "a focused field types its own W"
    );
    wait_heard_w(&mut content, card);
    stage.stop().expect("clean stop");
}

/// Content reports that a text field of `item` has the keyboard (`Txn::ime`: its input-method
/// state), or that none has; returns once the Stage holds it.
fn field_focused(stage: &mut StageHandle, content: &mut ContentEnds, item: u32, on: bool) {
    let ime = on.then(|| ImeState {
        item,
        node: 0,
        caret: [4.0, 4.0, 1.0, 16.0],
        surrounding: Some(("".into(), 0, 0)),
        multiline: false,
        secret: false,
    });
    content.txn_tx.send(Box::new(Txn {
        turn: 1,
        ime: Some(ime.clone()),
        ..Default::default()
    }));
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    while hit_probe(stage, item).ime != ime {
        assert!(
            Instant::now() < deadline,
            "the Stage took the input-method state"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn hit_probe(stage: &mut StageHandle, item: u32) -> HitProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    rx.recv_timeout(PATIENCE).expect("probe")
}

/// Waits until Content heard the W key addressed to `item`.
fn wait_heard_w(content: &mut ContentEnds, item: u32) {
    let deadline = Instant::now() + PATIENCE;
    let mut heard_w = false;
    while !heard_w {
        while let Some(e) = content.ui_rx.recv() {
            heard_w |= matches!(e, UiEvent::Key { item: i, keysym: XK_W, .. } if i == item);
        }
        assert!(Instant::now() < deadline, "the element heard W");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `Tab` reaches a card on a canvas in 3D and the camera docks at it (DS-58, DW-18): `W` flies,
/// as the 3D agent found it did not (the card took it). A text field of the card focused keeps its
/// `W`; once no field has the keyboard, `W` flies again (DS-75).
#[test]
fn after_tab_reaches_a_card_in_3d_w_flies_and_a_focused_field_keeps_its_w() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (a, b)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let c = s.add_workspace();
        let v = s.add_view(0, c);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let a = s
            .add_item(
                c,
                Pose::flat(-500.0, 0.0),
                [400.0, 300.0, 10.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("a");
        let b = s
            .add_item(
                c,
                Pose::flat(500.0, 0.0),
                [400.0, 300.0, 10.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("b");
        let world = s.world_install(c, WorkspaceRecords::default());
        s.set_workspace_spatial(
            c,
            Some((
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 1500.0, 1800.0),
                    0.0,
                    -0.7,
                    1.05,
                    0.5,
                    800.0 / 480.0,
                ),
            )),
        );
        s.set_binding(Mods(0), XK_W, Some(command::CAMERA_FORWARD));
        (a, b)
    })
    .expect("stage");
    let focusable = || {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 800.0, 600.0],
            NodeRef(1),
            1,
            hit_flags::CLICK | hit_flags::FOCUSABLE,
            CursorShape::Default,
        )]))
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: a,
        hit: Some(focusable()),
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item: b,
        hit: Some(focusable()),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    pointer(&mut stage, [400.0, 240.0], PointerCtl::Motion);
    let deadline = Instant::now() + PATIENCE;
    stage.send(StageCtl::Focus { item: a });
    loop {
        let tab = Box::new(Txn {
            turn: 2,
            tab_out: Some(TabOut {
                item: a,
                back: false,
                seq: 0,
            }),
            ..Default::default()
        });
        content.txn_tx.send(tab);
        content.txn_tx.flush();
        std::thread::sleep(Duration::from_millis(5));
        if hit_probe(&mut stage, b).focus_item == Some(b) {
            break;
        }
        assert!(Instant::now() < deadline, "Tab reached B");
        stage.send(StageCtl::Focus { item: a });
    }
    key(&mut stage, KEY_W, true);
    let (input, active) = take(&mut stage);
    assert_eq!(
        (input.held, active),
        (FORWARD, true),
        "W flies with a card focused"
    );
    key(&mut stage, KEY_W, false);
    assert_eq!(take(&mut stage).0.held, 0, "let go at its release");
    hit_probe(&mut stage, b);
    while let Some(e) = content.ui_rx.recv() {
        assert!(
            !matches!(e, UiEvent::Key { keysym: XK_W, .. }),
            "the card heard no W: {e:?}"
        );
    }
    field_focused(&mut stage, &mut content, b, true);
    key(&mut stage, KEY_W, true);
    key(&mut stage, KEY_W, false);
    assert_eq!(take(&mut stage).0.held, 0, "a focused field keeps its W");
    wait_heard_w(&mut content, b);
    field_focused(&mut stage, &mut content, b, false);
    key(&mut stage, KEY_W, true);
    assert_eq!(take(&mut stage).0.held, FORWARD, "W flies again");
    key(&mut stage, KEY_W, false);
    stage.stop().expect("clean stop");
}

#[test]
fn a_drag_on_a_canvas_in_3d_looks_the_wheel_and_a_pinch_are_steps_and_a_flat_canvas_pans_as_before()
{
    let (mut stage, _content, _c, f, _card) = start();
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    pointer(&mut stage, [130.0, 410.0], PointerCtl::Motion);
    let (input, active) = take(&mut stage);
    assert_eq!((input.look, active), ([30.0, 10.0], true));
    pointer(&mut stage, [140.0, 410.0], PointerCtl::Motion);
    assert_eq!(take(&mut stage).0.look, [10.0, 0.0]);
    pointer(
        &mut stage,
        [140.0, 410.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let (input, active) = take(&mut stage);
    assert_eq!((input.look, active), ([0.0, 0.0], false), "the drag ended");
    assert_eq!(
        stage.probe(0).expect("probe").centre,
        [0.0, 0.0],
        "the canvas in 3D did not pan"
    );
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Wheel { steps: [0.0, 1.0] },
    );
    assert_eq!(take(&mut stage).0.wheel, 1.0);
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Gesture(PadGesture::PinchBegin { fingers: 2 }),
    );
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Gesture(PadGesture::PinchUpdate {
            delta: [0.0, 0.0],
            scale: 1.2,
            rotation: 0.0,
        }),
    );
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Gesture(PadGesture::PinchEnd { cancelled: false }),
    );
    let w = take(&mut stage).0.wheel;
    assert!((w + 1.0).abs() < 1e-5, "{w}");
    assert_eq!(stage.probe(0).expect("probe").zoom, 1.0, "nothing zoomed");
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view: 0,
        workspace: f,
    }));
    pointer(
        &mut stage,
        [100.0, 400.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    pointer(&mut stage, [130.0, 410.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [130.0, 410.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let deadline = Instant::now() + PATIENCE;
    while stage.probe(0).expect("probe").centre == [0.0, 0.0] {
        assert!(Instant::now() < deadline, "the flat canvas panned");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (input, active) = take(&mut stage);
    assert_eq!(
        (input.held, input.look, input.wheel, active),
        (0, [0.0, 0.0], 0.0, false)
    );
    stage.stop().expect("clean stop");
}
