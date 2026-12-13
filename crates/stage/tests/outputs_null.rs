//! The outputs that show a program window and the scale its program should draw at
//! (`SurfaceEvent::WindowOutputs`, DR-48): told when they change, the largest scale of those
//! outputs, the scale kept while the window is on none. Runs the real Stage loop on the null host.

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
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

#[test]
fn a_shared_workspace_fills_the_requested_display_while_it_shows_there() {
    use lince_stage::shell::placements::Authority;
    use lince_wire::screen::CoverRect;

    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput::reference_l(), HeadlessOutput::reference_e()],
        ..Default::default()
    };
    let (ends, _content, _dynamics) = lince_wire::channels().expect("channels");
    let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let other = s.add_workspace();
        s.add_view(0, ws);
        let external = s.add_view(1, ws);
        let item = s
            .add_item(
                ws,
                Pose::flat(0., 0.),
                [20., 20., 0.],
                0,
                Authority::Authored,
            )
            .expect("item");
        let row = s.item_row(item).expect("row");
        s.fill_row_on(row, Some(CoverRect::Output), Some(1));
        assert_eq!(
            s.shell().placements.half_ext[row as usize],
            [960., 540., 0.]
        );
        assert!(s.set_view_workspace(external, other));
        assert_eq!(
            s.shell().placements.half_ext[row as usize],
            [683., 384., 0.]
        );
        assert!(s.set_view_workspace(external, ws));
        assert_eq!(
            s.shell().placements.half_ext[row as usize],
            [960., 540., 0.]
        );
    })
    .expect("stage");
    stage.stop().expect("clean stop");
}

/// Two outputs of 800 × 480 at scales 1 and 1.5, both showing workspace 0 (views 0 and 1).
fn start() -> StageHandle {
    let output = |name: &str, scale: f32| HeadlessOutput {
        name: name.into(),
        width: 800,
        height: 480,
        period_ns: 4_166_667,
        scale,
        phase_offset_ns: 0,
    };
    let cfg = NullStageConfig {
        outputs: vec![output("A", 1.0), output("B", 1.5)],
        ..Default::default()
    };
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        for o in 0..2 {
            let v = s.add_view(o, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
        }
    })
    .expect("stage");
    stage
}

/// The `WindowOutputs` the Stage told, in order.
fn told(stage: &StageHandle) -> Vec<(u32, u32, u32)> {
    stage
        .status
        .surface_events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match *e {
            SurfaceEvent::WindowOutputs {
                window,
                outputs,
                scale_120,
            } => Some((window, outputs, scale_120)),
            _ => None,
        })
        .collect()
}

fn wait_told(stage: &StageHandle, what: &str, want: (u32, u32, u32)) {
    let deadline = Instant::now() + PATIENCE;
    while told(stage).last() != Some(&want) {
        assert!(Instant::now() < deadline, "{what}: told {:?}", told(stage));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_window_is_told_the_outputs_that_show_it_and_their_largest_scale() {
    let mut stage = start();
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [400.0, 300.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [400.0, 300.0],
        }],
        reply: tx,
    }));
    let w = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    wait_told(&stage, "both outputs", (w, 0b11, 180));
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [50_000.0, 0.0],
        zoom: 1.0,
    });
    wait_told(&stage, "output A alone", (w, 0b01, 120));
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [50_000.0, 0.0],
        zoom: 1.0,
    });
    wait_told(&stage, "no output", (w, 0, 120));
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [0.0, 0.0],
        zoom: 1.0,
    });
    wait_told(&stage, "output B alone", (w, 0b10, 180));
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    let n = told(&stage).len();
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [10.0, 0.0],
        zoom: 1.0,
    });
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    assert_eq!(
        told(&stage).len(),
        n,
        "a pan that keeps it on the same outputs tells nothing: {:?}",
        told(&stage)
    );
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [0.0, 0.0],
        zoom: 2.0,
    });
    wait_told(&stage, "twice the projected pixel density", (w, 0b10, 360));
    stage.stop().expect("clean stop");
}

/// Where a window's popups may go (`Stage::window_popup_area`, the Compositor's popup
/// constraint): the output's usable rectangle in the window's own logical px, following the
/// canvas's zoom.
#[test]
fn a_windows_popup_area_is_the_output_in_its_own_px() {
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
    let (stage, _grants, areas) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let tree = [TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [400.0, 300.0],
        }];
        let w = s
            .map_window(ws, Pose::flat(0.0, 0.0), [400.0, 300.0], &tree)
            .expect("a window");
        let at_1 = s.window_popup_area(w);
        s.set_camera(v, [0.0, 0.0], 2.0);
        let at_2 = s.window_popup_area(w);
        (at_1, at_2)
    })
    .expect("stage");
    // The window's box spans (-200, -150)..(200, 150) on the canvas: at zoom 1 its top-left
    // corner is at (200, 90) on the 800 × 480 output; at zoom 2 at (0, -60), two output px a
    // window px.
    assert_eq!(areas.0, Some([-200.0, -90.0, 800.0, 480.0]), "at zoom 1");
    assert_eq!(areas.1, Some([0.0, 30.0, 400.0, 240.0]), "at zoom 2");
    stage.stop().expect("clean stop");
}

/// Look north from in front of the mount, south from behind it.
fn eye(x: f64, y: f64) -> Camera {
    let yaw = if y > 0.0 { 0.0 } else { std::f32::consts::PI };
    Camera::from_yaw_pitch(DVec3::new(x, y, 150.0), yaw, 0.0, 1.05, 0.5, 800.0 / 480.0)
}

fn wait_offers(stage: &StageHandle, flat: u32, mounted: u32, flat_scale: u32, mounted_scale: u32) {
    assert!(
        stage.wait_until(PATIENCE, |_| {
            let events = told(stage);
            let last = |window| events.iter().rev().find(|e| e.0 == window).copied();
            last(flat) == Some((flat, 0b01, flat_scale))
                && last(mounted) == Some((mounted, 0b10, mounted_scale))
        }),
        "expected flat {flat_scale}, mounted {mounted_scale} in 120ths, got {:?}",
        told(stage)
    );
}

fn ask_frame(stage: &mut StageHandle, serial: u64, attach: Attach) {
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 2,
        commit: Commit {
            serial,
            attach,
            damage: vec![[0, 0, 448, 336]],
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
        .filter(|e| matches!(e, SurfaceEvent::FrameDone { surface: 2, .. }))
        .count()
}

fn stage_cpu_ns(stage: &StageHandle) -> Option<u64> {
    let tid = stage.stats.tid.load(Relaxed);
    std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat"))
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Workspace 026. Mount fits 70% of the output height, so a 336 px high panel
/// starts at exactly one device pixel per logical pixel. Turning 45° around
/// local Y leaves that vertical scale intact along the centre line.
#[test]
fn a_mounted_window_tracks_flat_scale_on_approach_and_sleeps_when_turned_away() {
    let mut cfg = NullStageConfig::default();
    let mut second = cfg.outputs[0].clone();
    second.name = "Room".into();
    cfg.outputs.push(second);
    let (ends, _content, _dynamics) = lince_wire::channels().expect("channels");
    let (mut stage, _grants, (canvas, room, flat, mounted)) = spawn_null(cfg, ends, |s| {
        let a = s.add_workspace();
        let canvas = s.add_view(0, a);
        // Keep even the 8× end of the sweep within the flat camera's zoom range.
        s.set_camera(canvas, [0.0; 2], 0.25);
        let b = s.add_workspace();
        let room = s.add_view(1, b);
        s.set_camera(room, [0.0; 2], 1.0);
        let world = s.add_world(World::new(), Meshes::default());
        s.set_colliders(
            world,
            Arc::new(Colliders {
                version: 1,
                ..Default::default()
            }),
        );
        s.set_workspace_spatial(b, Some((world, eye(0.0, 150.0))));
        let size = [448.0, 336.0];
        let tree = |surface| {
            [TreeSurface {
                surface,
                offset: [0.0; 2],
                size,
            }]
        };
        let pose = Pose {
            scale: 4.0,
            ..Pose::flat(0.0, 0.0)
        };
        let flat = s.map_window(a, pose, size, &tree(1)).expect("flat");
        let mounted = s
            .map_window(b, Pose::flat(0.0, 0.0), size, &tree(2))
            .expect("mounted");
        s.mount_window(mounted, Some(3));
        s.import_dmabuf(
            1,
            &DmabufDesc {
                fourcc: drm_format::ARGB8888,
                width: 448,
                height: 336,
                modifier: drm_format::MOD_LINEAR,
                y_inverted: false,
                planes: vec![DmabufPlane {
                    fd: rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC)
                        .expect("eventfd"),
                    offset: 0,
                    stride: 448 * 4,
                }],
            },
        )
        .expect("null host buffer");
        (canvas, room, flat, mounted)
    })
    .expect("stage");
    let look = |stage: &mut StageHandle, x, y| {
        stage.send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
            view: room,
            camera: eye(x, y),
        }));
    };
    wait_offers(&stage, flat, mounted, 120, 120);
    for step in -24..=24 {
        let scale = (f64::from(step) / 8.0).exp2();
        stage.send(StageCtl::Camera {
            view: canvas,
            centre: [0.0; 2],
            zoom: scale / 4.0,
        });
        look(&mut stage, 0.0, 150.0 / scale);
        let expected = (120.0 * scale).round() as u32;
        wait_offers(&stage, flat, mounted, expected, expected);
    }
    // At a lateral offset of 120 the horizontal stretch is (1 + 120/150)/√2.
    // It now dominates and rounds to 2^(3/8), or 156 in 120ths.
    look(&mut stage, 120.0, 150.0);
    wait_offers(&stage, flat, mounted, 960, 156);
    ask_frame(&mut stage, 1, Attach::Buffer(1));
    assert!(
        stage.wait_until(PATIENCE, |_| callbacks(&stage) == 1),
        "front callback"
    );
    let front_callbacks = callbacks(&stage);

    look(&mut stage, 0.0, -150.0);
    wait_offers(&stage, flat, mounted, 960, 120);
    ask_frame(&mut stage, 2, Attach::Unchanged);
    stage.probe(room).expect("stage processed the commit");
    // Allow the flat zoom and spatial motion to settle before sampling idle time.
    assert!(
        stage.settle(Duration::from_millis(200), PATIENCE),
        "back at rest"
    );
    let offers = told(&stage);
    let frames = stage.status.frames[1].load(Relaxed);
    let wakes = stage.stats.wakes.load(Relaxed);
    let cpu = stage_cpu_ns(&stage);
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(100));
    let ns = stage_cpu_ns(&stage)
        .zip(cpu)
        .map(|(end, start)| end.saturating_sub(start));
    let wakes = stage.stats.wakes.load(Relaxed) - wakes;
    let redraws = stage.status.frames[1].load(Relaxed) - frames;
    let back_callbacks = callbacks(&stage);
    eprintln!("offers (window, output mask, 120ths) {offers:?}");
    eprintln!(
        "back over {:?}: Stage CPU {ns:?} ns, {wakes} wakes, {redraws} redraws",
        start.elapsed()
    );
    assert_eq!(redraws, 0, "no redraw behind");
    assert!(wakes <= 2, "the Stage slept: {wakes} wakes");
    assert_eq!(back_callbacks, 1, "callback held behind");

    look(&mut stage, 0.0, 150.0);
    assert!(
        stage.wait_until(PATIENCE, |_| callbacks(&stage) == 2),
        "held callback delivered"
    );
    assert!(
        stage.settle(Duration::from_millis(50), PATIENCE),
        "front at rest"
    );
    let returned = callbacks(&stage);
    eprintln!(
        "callbacks at front, back and return: {front_callbacks}, {back_callbacks}, {returned}"
    );
    assert_eq!(returned, 2, "held callback delivered once");
    assert_eq!(
        told(&stage),
        offers,
        "same scale and output after turning back"
    );
    stage.stop().expect("clean stop");
}
