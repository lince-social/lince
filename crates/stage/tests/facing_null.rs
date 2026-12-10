//! A program's panel seen from behind (Workspace stage 026, D07.9): while a spatial view's camera
//! is behind a window's panel its program gets no frame callbacks, so it stops drawing; a callback
//! it asked for meanwhile goes out once the camera is in front again. The panel's facing changes
//! with the camera alone — the set of faces the view shows and their levels stay the same — so
//! it must be noted without a rebuilt list. Runs the real Stage loop on the null host.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::shell::placements::Pose;
use lince_stage::shell::workspaces::WorkspacesCtl;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format,
};
use lince_world::camera::Camera;
use lince_world::collide::Colliders;
use lince_world::math::DVec3;
use lince_world::mesh::Meshes;
use lince_world::world::World;
use std::os::fd::OwnedFd;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const SURFACE: u64 = 7;
const FOV: f32 = 1.05;
const ASPECT: f32 = 800.0 / 480.0;

/// A camera 600 units above the canvas (`z > 0`) looking almost straight down at the window's
/// front, or as far below it looking almost straight up at its back.
fn camera(front: bool) -> Camera {
    if front {
        Camera::from_yaw_pitch(DVec3::new(0.0, 0.0, 600.0), 0.0, -1.4, FOV, 0.5, ASPECT)
    } else {
        Camera::from_yaw_pitch(DVec3::new(0.0, 0.0, -600.0), 0.0, 1.4, FOV, 0.5, ASPECT)
    }
}

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

/// One output of 800 × 480 showing workspace 0 in 3D through the camera in front of the panel,
/// and a 400 × 300 window mapped flat at the canvas origin, its surface showing a buffer.
fn start() -> StageHandle {
    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput {
            name: "A".into(),
            width: 800,
            height: 480,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        }],
        ..Default::default()
    };
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let world = s.add_world(World::new(), Meshes::default());
        s.set_colliders(
            world,
            Arc::new(Colliders {
                version: 1,
                ..Colliders::default()
            }),
        );
        s.set_workspace_spatial(ws, Some((world, camera(true))));
    })
    .expect("stage");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
        buffer: 1,
        desc: DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: 400,
            height: 300,
            modifier: drm_format::MOD_LINEAR,
            y_inverted: false,
            planes: vec![DmabufPlane {
                fd: eventfd(),
                offset: 0,
                stride: 1600,
            }],
        },
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("imported");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [400.0, 300.0],
        tree: vec![TreeSurface {
            surface: SURFACE,
            offset: [0.0, 0.0],
            size: [400.0, 300.0],
        }],
        reply: tx,
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    stage
}

/// A commit asking for a frame callback; the first attaches the buffer.
fn ask_frame(stage: &mut StageHandle, serial: u64) {
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: SURFACE,
        commit: Commit {
            serial,
            attach: if serial == 1 {
                Attach::Buffer(1)
            } else {
                Attach::Unchanged
            },
            damage: vec![[0, 0, 400, 300]],
            wants_frame: true,
            ..Default::default()
        },
    }));
}

fn callbacks(stage: &StageHandle) -> usize {
    stage
        .status
        .surface_events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| {
            matches!(
                e,
                SurfaceEvent::FrameDone {
                    surface: SURFACE,
                    ..
                }
            )
        })
        .count()
}

fn wait_callbacks(stage: &StageHandle, what: &str, n: usize) {
    let deadline = Instant::now() + PATIENCE;
    while callbacks(stage) < n {
        assert!(
            Instant::now() < deadline,
            "{what}: {} callbacks",
            callbacks(stage)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn turn(stage: &mut StageHandle, front: bool) {
    stage.send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
        view: 0,
        camera: camera(front),
    }));
}

#[test]
fn a_panel_seen_from_behind_gets_no_frame_callbacks_until_the_camera_is_in_front_again() {
    let mut stage = start();
    ask_frame(&mut stage, 1);
    wait_callbacks(&stage, "a callback while the camera faces the panel", 1);
    ask_frame(&mut stage, 2);
    wait_callbacks(&stage, "every callback asked for in front", 2);

    turn(&mut stage, false);
    assert!(stage.settle(Duration::from_millis(50), PATIENCE), "at rest");
    let before = callbacks(&stage);
    ask_frame(&mut stage, 3);
    std::thread::sleep(Duration::from_millis(400));
    assert!(stage.settle(Duration::from_millis(50), PATIENCE), "at rest");
    assert_eq!(
        callbacks(&stage),
        before,
        "no callback while the camera sees the panel's back"
    );

    turn(&mut stage, true);
    wait_callbacks(
        &stage,
        "the callback asked for behind goes out in front",
        before + 1,
    );
    stage.stop().expect("clean stop");
}
