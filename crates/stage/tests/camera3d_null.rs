//! The 3D camera's input (DS-68) on a Stage with no GPU: held fly and turn commands taken only
//! while nothing has the keyboard and the pointer's output shows a canvas in 3D, released whatever
//! the modifiers at the release; a drag on the background of a canvas in 3D as look, the wheel and
//! the touchpad's pinch as wheel steps; added up until the controller takes them; a flat canvas as
//! before. The test plays the controller with `Camera3dCtl::Take`.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::input::camera3d::{CameraInput, Camera3dCtl};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::WorkspacesCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PadGesture, PointerCtl};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, Mods, UiEvent, button};
use lince_world::camera::Camera;
use lince_world::math::DVec3;
use lince_world::records::WorkspaceRecords;
use std::sync::mpsc;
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
        let card = s.add_item(c, Pose::flat(0.0, 0.0), [100.0, 50.0, 10.0], 0xFF30_3030, Authority::Authored).expect("card");
        s.add_item(f, Pose::flat(0.0, 0.0), [100.0, 50.0, 0.0], 0xFF30_3030, Authority::Authored).expect("flat card");
        let world = s.world_install(c, WorkspaceRecords::default());
        s.set_workspace_spatial(c, Some((world, Camera::from_yaw_pitch(DVec3::new(0.0, 1500.0, 1800.0), 0.0, -0.7, 1.05, 0.5, 800.0 / 480.0))));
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
    stage.send(StageCtl::RawKey { code, pressed, t_dev: lince_wire::now_ns() });
}

fn pointer(stage: &mut StageHandle, pos: [f64; 2], kind: PointerCtl) {
    stage.send(StageCtl::Pointer { output: 0, pos, kind });
}

#[test]
fn held_commands_are_the_cameras_only_without_keyboard_focus_and_let_go_at_their_release() {
    let (mut stage, mut content, _c, _f, card) = start();
    pointer(&mut stage, [400.0, 240.0], PointerCtl::Motion);
    // W and D held: forward and right; the take says since when.
    let t0 = lince_wire::now_ns();
    key(&mut stage, KEY_W, true);
    key(&mut stage, KEY_D, true);
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, active), (FORWARD | RIGHT, true));
    assert!(input.since >= t0, "since the first key went down");
    // W let go: right alone; the next take is since the last.
    key(&mut stage, KEY_W, false);
    let (input2, _) = take(&mut stage);
    assert_eq!(input2.held, RIGHT);
    assert!(input2.since > input.since);
    // D let go after Shift went down: the release clears it whatever the modifiers.
    key(&mut stage, KEY_LEFTSHIFT, true);
    key(&mut stage, KEY_D, false);
    key(&mut stage, KEY_LEFTSHIFT, false);
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, active), (0, false));
    // The arrow turns.
    key(&mut stage, KEY_LEFT, true);
    assert_eq!(take(&mut stage).0.held, TURN_LEFT);
    // An element takes the keyboard: what was held lets go, and W is the element's.
    stage.send(StageCtl::Focus { item: card });
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, active), (0, false));
    key(&mut stage, KEY_LEFT, false);
    key(&mut stage, KEY_W, true);
    key(&mut stage, KEY_W, false);
    assert_eq!(take(&mut stage).0.held, 0, "a focused element types its own W");
    let deadline = Instant::now() + PATIENCE;
    let mut heard_w = false;
    while !heard_w {
        while let Some(e) = content.ui_rx.recv() {
            heard_w |= matches!(e, UiEvent::Key { item, keysym: XK_W, .. } if item == card);
        }
        assert!(Instant::now() < deadline, "the element heard W");
        std::thread::sleep(Duration::from_millis(1));
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_drag_on_a_canvas_in_3d_looks_the_wheel_and_a_pinch_are_steps_and_a_flat_canvas_pans_as_before() {
    let (mut stage, _content, _c, f, _card) = start();
    // A drag on the background: look, in device px, cleared by each take.
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Press { button: button::LEFT });
    pointer(&mut stage, [130.0, 410.0], PointerCtl::Motion);
    let (input, active) = take(&mut stage);
    assert_eq!((input.look, active), ([30.0, 10.0], true));
    pointer(&mut stage, [140.0, 410.0], PointerCtl::Motion);
    assert_eq!(take(&mut stage).0.look, [10.0, 0.0]);
    pointer(&mut stage, [140.0, 410.0], PointerCtl::Release { button: button::LEFT });
    let (input, active) = take(&mut stage);
    assert_eq!((input.look, active), ([0.0, 0.0], false), "the drag ended");
    assert_eq!(stage.probe(0).expect("probe").centre, [0.0, 0.0], "the canvas in 3D did not pan");
    // A wheel step down, and a pinch to 1.2: one step towards the user, one away.
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Wheel { steps: [0.0, 1.0] });
    assert_eq!(take(&mut stage).0.wheel, 1.0);
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Gesture(PadGesture::PinchBegin { fingers: 2 }));
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Gesture(PadGesture::PinchUpdate { delta: [0.0, 0.0], scale: 1.2, rotation: 0.0 }));
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Gesture(PadGesture::PinchEnd { cancelled: false }));
    let w = take(&mut stage).0.wheel;
    assert!((w + 1.0).abs() < 1e-5, "{w}");
    assert_eq!(stage.probe(0).expect("probe").zoom, 1.0, "nothing zoomed");
    // On a flat canvas the same drag pans, and the controller has nothing.
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Show { view: 0, workspace: f }));
    pointer(&mut stage, [100.0, 400.0], PointerCtl::Press { button: button::LEFT });
    pointer(&mut stage, [130.0, 410.0], PointerCtl::Motion);
    pointer(&mut stage, [130.0, 410.0], PointerCtl::Release { button: button::LEFT });
    let deadline = Instant::now() + PATIENCE;
    while stage.probe(0).expect("probe").centre == [0.0, 0.0] {
        assert!(Instant::now() < deadline, "the flat canvas panned");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (input, active) = take(&mut stage);
    assert_eq!((input.held, input.look, input.wheel, active), (0, [0.0, 0.0], 0.0, false));
    stage.stop().expect("clean stop");
}
