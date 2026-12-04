//! The 3D camera's controller (the 3D workstream's DW-18, on the shell's DS-68 input) on a Stage
//! with no GPU: held fly keys move the camera and its sphere slides along a wall; edit mode flies
//! through; a start inside geometry with nowhere free opens edit mode with the product's message,
//! once; a look drag turns at 0.005 rad per px; a focus that follows docks the camera in front of
//! the face, after which the output rests (before, a follow on a 3D view kept it composing every
//! vblank), and a look drag lets the follow go.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::spatial::{CameraProbe, WorldCtl};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ItemId, Mods, UiEvent, button};
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::collide::{CAMERA_RADIUS, Colliders, NO_CLEAR_POSITION, Obb};
use lince_world::math::{DVec3, Quat, Vec3};
use lince_world::mesh::Meshes;
use lince_world::terrain::Field;
use lince_world::world::World;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

/// Evdev codes and keysyms of the keys the tests press.
const KEY_W: u32 = 17;
const KEY_A: u32 = 30;
const XK_W: u32 = 0x77;
const XK_A: u32 = 0x61;

/// The colliders of the first tests: the ground, and a wall whose south face is at y = −190.
fn wall() -> Colliders {
    let mut c = Colliders {
        ground: Some(Field::default()),
        ..Colliders::default()
    };
    c.add_box(Obb {
        centre: DVec3::new(0.0, -200.0, 100.0),
        rot: Quat::IDENTITY,
        half: Vec3::new(1000.0, 10.0, 500.0),
    });
    c.version = 1;
    c
}

/// A solid block of boxes 40 units apart, ±420 units around (0, 0, 1000): a camera inside can
/// neither be pushed out nor find one of C9.6's candidates.
fn block() -> Colliders {
    let mut c = Colliders::default();
    for i in -10..=10 {
        for j in -10..=10 {
            for k in -10..=10 {
                c.add_box(Obb {
                    centre: DVec3::new(i as f64 * 40.0, j as f64 * 40.0, 1000.0 + k as f64 * 40.0),
                    rot: Quat::IDENTITY,
                    half: Vec3::splat(20.0),
                });
            }
        }
    }
    c.version = 1;
    c
}

/// One output of 800 × 480; canvas view 0 shows workspace C in 3D over a World of no objects
/// whose camera colliders are `colliders`, through a camera at `pos` looking north; a card
/// stands upright at (0, −600, 150) facing south. `W` and `A` fly forward and left.
fn start(colliders: Colliders, pos: DVec3) -> (StageHandle, ContentEnds, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, card) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let c = s.add_workspace();
        let v = s.add_view(0, c);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let r = yaw_pitch_orient(0.0, 0.0);
        let card = s
            .add_item(
                c,
                Pose {
                    pos: [0.0, -600.0, 150.0],
                    rot: [r.x, r.y, r.z, r.w],
                    scale: 1.0,
                },
                [100.0, 50.0, 10.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("card");
        let world = s.add_world(World::new(), Meshes::default());
        s.set_colliders(world, Arc::new(colliders));
        s.set_workspace_spatial(
            c,
            Some((
                world,
                Camera::from_yaw_pitch(pos, 0.0, 0.0, 1.05, 0.5, 800.0 / 480.0),
            )),
        );
        s.set_binding(Mods(0), XK_W, Some(command::CAMERA_FORWARD));
        s.set_binding(Mods(0), XK_A, Some(command::CAMERA_LEFT));
        card
    })
    .expect("stage");
    (stage, content, card)
}

fn probe(stage: &mut StageHandle) -> CameraProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Camera {
        view: 0,
        reset: false,
        reply: tx,
    }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

fn camera(stage: &mut StageHandle) -> Camera {
    probe(stage).camera.expect("a spatial view")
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

/// Holds `code` for `ms` milliseconds, the pointer over the canvas.
fn hold(stage: &mut StageHandle, codes: &[u32], ms: u64) {
    pointer(stage, [400.0, 240.0], PointerCtl::Motion);
    for &c in codes {
        key(stage, c, true);
    }
    std::thread::sleep(Duration::from_millis(ms));
    for &c in codes {
        key(stage, c, false);
    }
}

/// Waits until `pred` holds for the camera.
fn wait_camera(stage: &mut StageHandle, what: &str, pred: impl Fn(&Camera) -> bool) -> Camera {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let c = camera(stage);
        if pred(&c) {
            return c;
        }
        assert!(Instant::now() < deadline, "{what}: {c:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn fly_keys_move_the_camera_and_its_sphere_slides_along_a_wall_edit_mode_flies_through() {
    let (mut stage, _content, _card) = start(wall(), DVec3::new(0.0, 0.0, 100.0));
    hold(&mut stage, &[KEY_W], 900);
    let c = wait_camera(&mut stage, "at the wall", |c| c.pos.y < -150.0);
    assert!(
        (c.pos.y - (-190.0 + CAMERA_RADIUS as f64)).abs() < 0.05,
        "a radius short of the wall: {:?}",
        c.pos
    );
    assert!(
        c.pos.x.abs() < 1e-3 && (c.pos.z - 100.0).abs() < 1e-3,
        "straight ahead: {:?}",
        c.pos
    );
    let p = probe(&mut stage);
    assert!(p.moved > 0 && p.slid > 0 && p.worked >= p.moved, "{p:?}");
    #[cfg(feature = "measure")]
    assert!(p.ns_p50 > 0 && p.ns_max >= p.ns_p99 as u64, "timed: {p:?}");
    let t = Instant::now();
    hold(&mut stage, &[KEY_W, KEY_A], 300);
    let s = t.elapsed().as_secs_f64();
    let c = wait_camera(&mut stage, "slid west", |c| c.pos.x < -20.0);
    assert!(
        (c.pos.y - (-182.0)).abs() < 0.05,
        "still at the wall: {:?}",
        c.pos
    );
    assert!(
        -c.pos.x <= 400.0 * (s + 0.06),
        "never faster than 400 units a second: {:?} in {s} s",
        c.pos
    );
    stage.send(StageCtl::EditMode { on: true });
    hold(&mut stage, &[KEY_W], 400);
    wait_camera(&mut stage, "through the wall", |c| c.pos.y < -230.0);
    stage.stop().expect("clean stop");
}

/// C9.6's check before edit mode ends (`WorldCtl::MayLeaveEdit`, which shell's
/// `set_edit_mode(false)` asks first): a camera inside a wall moves to the first free candidate and
/// edit mode may end; a camera inside a solid block, with no candidate free, keeps edit mode and
/// Content hears the product's message; a clear camera stays where it is.
#[test]
fn leaving_edit_mode_moves_a_camera_out_of_geometry_or_stays_with_the_products_message() {
    let ask = |stage: &mut StageHandle| -> bool {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::MayLeaveEdit { reply: tx }));
        rx.recv_timeout(PATIENCE).expect("the Stage answers")
    };
    let (mut stage, _content, _card) = start(wall(), DVec3::new(0.0, -200.0, 100.0));
    assert!(ask(&mut stage), "a free candidate: edit mode may end");
    let c = camera(&mut stage);
    assert!(
        wall().is_clear(c.pos, CAMERA_RADIUS),
        "moved clear: {:?}",
        c.pos
    );
    assert!(
        c.pos.y > -190.0 + CAMERA_RADIUS as f64 - 1e-6
            && c.pos.y <= -200.0 + 16.0 * 2.0 * CAMERA_RADIUS as f64,
        "behind it along the view: {:?}",
        c.pos
    );
    assert!(ask(&mut stage));
    assert_eq!(camera(&mut stage).pos, c.pos);
    stage.stop().expect("clean stop");
    let (mut stage, mut content, _card) = start(block(), DVec3::new(3.0, -5.0, 1002.0));
    let before = camera(&mut stage);
    assert!(!ask(&mut stage), "no free candidate: edit mode stays");
    assert_eq!(camera(&mut stage).pos, before.pos, "the camera stays");
    let deadline = Instant::now() + PATIENCE;
    let mut heard = false;
    while !heard {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::CommandRefused { reason, .. } = e {
                assert_eq!(&*reason, NO_CLEAR_POSITION);
                heard = true;
            }
        }
        assert!(Instant::now() < deadline, "the product's message");
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}

/// DW-25 through shell's `set_edit_mode` (DS-80): turning edit mode off with the camera inside a
/// wall moves it clear and normal mode follows; inside a solid block edit mode stays on and Content
/// hears the product's message instead of the mode's change.
#[test]
fn edit_mode_off_tests_the_camera_first() {
    fn events(content: &mut ContentEnds, mut done: impl FnMut(&UiEvent) -> bool) -> Vec<UiEvent> {
        let (deadline, mut seen) = (Instant::now() + PATIENCE, Vec::new());
        loop {
            while let Some(e) = content.ui_rx.recv() {
                let stop = done(&e);
                seen.push(e);
                if stop {
                    return seen;
                }
            }
            assert!(Instant::now() < deadline, "no such event: {seen:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let (mut stage, mut content, _card) = start(wall(), DVec3::new(0.0, -200.0, 100.0));
    stage.send(StageCtl::EditMode { on: true });
    events(&mut content, |e| matches!(e, UiEvent::Mode { edit: true }));
    stage.send(StageCtl::EditMode { on: false });
    events(&mut content, |e| matches!(e, UiEvent::Mode { edit: false }));
    let c = camera(&mut stage);
    assert!(
        wall().is_clear(c.pos, CAMERA_RADIUS),
        "moved clear before normal mode: {:?}",
        c.pos
    );
    stage.stop().expect("clean stop");
    let (mut stage, mut content, _card) = start(block(), DVec3::new(3.0, -5.0, 1002.0));
    stage.send(StageCtl::EditMode { on: true });
    events(&mut content, |e| matches!(e, UiEvent::Mode { edit: true }));
    stage.send(StageCtl::EditMode { on: false });
    let seen = events(&mut content, |e| {
        matches!(e, UiEvent::CommandRefused { .. })
    });
    assert!(seen.iter().any(
        |e| matches!(e, UiEvent::CommandRefused { reason, .. } if &**reason == NO_CLEAR_POSITION)
    ));
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, UiEvent::Mode { edit: false })),
        "edit mode stays: {seen:?}"
    );
    hold(&mut stage, &[KEY_W], 300);
    wait_camera(&mut stage, "flies in edit mode", |c| c.pos.y < -10.0);
    stage.stop().expect("clean stop");
}

#[test]
fn a_blocked_start_opens_edit_mode_with_the_products_message_once() {
    let (mut stage, mut content, _card) = start(block(), DVec3::new(3.0, -5.0, 1002.0));
    hold(&mut stage, &[KEY_W], 300);
    let deadline = Instant::now() + PATIENCE;
    let (mut edit, mut refused) = (false, 0);
    while !(edit && refused > 0) {
        while let Some(e) = content.ui_rx.recv() {
            match e {
                UiEvent::Mode { edit: true } => edit = true,
                UiEvent::CommandRefused { command: c, reason } if c == command::CAMERA_FORWARD => {
                    assert_eq!(&*reason, NO_CLEAR_POSITION);
                    refused += 1;
                }
                _ => {}
            }
        }
        assert!(
            Instant::now() < deadline,
            "edit mode opened ({edit}) with the message ({refused})"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let c = wait_camera(&mut stage, "flies in edit mode", |c| c.pos.y < -10.0);
    assert!(c.pos.y < -10.0);
    let p = probe(&mut stage);
    assert_eq!(p.blocked_starts, 1, "{p:?}");
    std::thread::sleep(Duration::from_millis(50));
    while let Some(e) = content.ui_rx.recv() {
        assert!(
            !matches!(e, UiEvent::CommandRefused { .. }),
            "the message once: {e:?}"
        );
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_look_drag_turns_the_camera_at_0_005_radians_a_px() {
    let (mut stage, _content, _card) = start(wall(), DVec3::new(0.0, 0.0, 100.0));
    pointer(
        &mut stage,
        [100.0, 300.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    pointer(&mut stage, [200.0, 300.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [200.0, 300.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let c = wait_camera(&mut stage, "turned", |c| c.right().y > 0.1);
    let yaw = c.right().y.atan2(c.right().x);
    assert!(
        (yaw - 0.5).abs() < 1e-4 && c.forward().z.abs() < 1e-5,
        "{yaw} {:?}",
        c.forward()
    );
    assert_eq!(
        c.pos,
        DVec3::new(0.0, 0.0, 100.0),
        "looking does not move it"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_focus_that_follows_docks_the_camera_in_front_of_the_face_and_the_output_rests_after() {
    let (mut stage, _content, card) = start(wall(), DVec3::new(300.0, 400.0, 600.0));
    assert!(
        stage.settle(Duration::from_millis(200), PATIENCE),
        "at rest before"
    );
    stage.send(StageCtl::FocusFollow { item: card });
    assert!(
        stage.settle(Duration::from_millis(300), PATIENCE),
        "the output rests once the camera docked"
    );
    let p = probe(&mut stage);
    let c = p.camera.expect("camera");
    assert!(p.following, "{p:?}");
    let t = (1.05f64 * 0.5).tan();
    let d = (100.0 / (t * 800.0 / 480.0)).max(50.0 / t) / 0.8;
    assert!(
        (c.pos - DVec3::new(0.0, -600.0 + d, 150.0)).length() < 0.05,
        "docked: {:?}, d {d}",
        c.pos
    );
    assert!(
        (c.forward() - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-3
            && (c.down() - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-3,
        "{:?} {:?}",
        c.forward(),
        c.down()
    );
    let frames = stage.status.frames[0].load(std::sync::atomic::Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        stage.status.frames[0].load(std::sync::atomic::Ordering::Relaxed),
        frames,
        "no frame at rest"
    );
    pointer(
        &mut stage,
        [10.0, 10.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    pointer(&mut stage, [20.0, 10.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [20.0, 10.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let deadline = Instant::now() + PATIENCE;
    while probe(&mut stage).following {
        assert!(Instant::now() < deadline, "the follow let go");
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}
