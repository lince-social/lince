//! A workspace slide from a canvas in 3D on the GPU (DS-63): the canvas keeps its size and its 3D
//! camera and its whole rectangle moves with the fingers, past the output's edge, so its world
//! layer is shown again where it moved; the neighbour comes in flat in the part it uncovered. A
//! cancelled slide springs back; a committed one shows the neighbour flat, and the slide back
//! shows the workspace in 3D again.
//!
//! One output of 480 × 270 at 60 Hz; three workspaces in the order A, C, B: A and B flat and
//! empty, C spatial over a World with one unlit slab straight ahead of its camera, shown by the
//! canvas in 3D. Needs a Vulkan device; without one the test reports that and passes. Run it on
//! lavapipe with GPU-assisted validation first (`crates/stage/scripts/lavapipe.sh test`), and on the
//! real GPU only under the hang watcher.

use lince_stage::geom::IRect;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PadGesture, PointerCtl, StageConfig};
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Quat, Vec3};
use lince_world::mesh::Meshes;
use lince_world::world::{Material, Object, ObjectKind, Pose, World};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const W: u32 = 480;
const H: u32 = 270;
const SLAB: [u8; 3] = [230, 40, 200];
/// The slab's size: 120 × 80 units, 8 deep, 150 units ahead of the camera.
const SLAB_SIZE: [f32; 3] = [120.0, 80.0, 8.0];
const DISTANCE: f64 = 150.0;
const PATIENCE: Duration = Duration::from_secs(60);

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// Writes an output's image as a PPM beside the test's other outputs, for a look when it fails.
fn dump(name: &str, img: &[u8]) {
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("slide_gpu_{name}.ppm")), ppm);
}

/// The camera `DISTANCE` units north of the slab's centre (0, 0, 100), looking south at it.
fn camera() -> Camera {
    Camera::from_yaw_pitch(DVec3::new(0.0, -DISTANCE, 100.0), std::f32::consts::PI, 0.0, 1.05, 0.5, W as f32 / H as f32)
}

fn ws_probe(stage: &mut DeviceStage) -> WorkspacesProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

fn gesture(stage: &mut DeviceStage, g: PadGesture) {
    stage.send(StageCtl::Pointer { output: 0, pos: [240.0, 135.0], kind: PointerCtl::Gesture(g) });
}

/// Three fingers moved `dy` logical px (in steps of 30), held there.
fn slide(stage: &mut DeviceStage, dy: f32) {
    gesture(stage, PadGesture::SwipeBegin { fingers: 3 });
    let steps = (dy.abs() / 30.0).round() as usize;
    for _ in 0..steps {
        gesture(stage, PadGesture::SwipeUpdate { delta: [0.0, 30.0 * dy.signum()] });
    }
}

/// Waits until `pred` holds of what the views show, then for rest.
fn until(stage: &mut DeviceStage, what: &str, pred: impl Fn(&WorkspacesProbe) -> bool) -> WorkspacesProbe {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = ws_probe(stage);
        if pred(&p) {
            assert!(stage.settle(Duration::from_millis(250), PATIENCE), "{what}: comes to rest");
            return p;
        }
        assert!(Instant::now() < deadline, "{what}: {:?}", p.views);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_canvas_in_3d_slides_whole_and_springs_back_or_switches() {
    // The slab faces north, toward the camera: local x right (west, for a viewer facing south),
    // local y down, local z out of its face.
    let right = Vec3::new(-1.0, 0.0, 0.0);
    let down = Vec3::new(0.0, 0.0, -1.0);
    let rot = Quat::from_basis(right, down, right.cross(down));
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit = meshes.add_unit_box();
    let mat = world.add_material(Material { lit: false, colour: [SLAB[0] as f32 / 255.0, SLAB[1] as f32 / 255.0, SLAB[2] as f32 / 255.0, 1.0], cast: false, ..Material::default() });
    let pose = Pose { pos: DVec3::new(0.0, SLAB_SIZE[2] as f64 * 0.5, 100.0), rot, scale: Vec3::new(SLAB_SIZE[0], SLAB_SIZE[1], SLAB_SIZE[2]) };
    world.add(Object { kind: ObjectKind::Slab, pose, mesh: unit, material: mat, tint: u32::MAX, flags: 0, hidden: false }, &meshes);

    let (ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput { name: "slide".into(), width: W, height: H, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 }];
    let started = spawn_headless(outputs, StageConfig::default(), ends, move |s| {
        let ws_a = s.add_workspace();
        let ws_c = s.add_workspace();
        let ws_b = s.add_workspace();
        s.add_view(0, ws_c);
        let w = s.add_world(world, meshes);
        s.set_workspace_spatial(ws_c, Some((w, camera())));
        s.set_workspace_order(&[ws_a, ws_c, ws_b]);
        (ws_a, ws_c, ws_b)
    });
    let (mut stage, _grants, (ws_a, ws_c, ws_b)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let full = IRect::from_size(W, H);
    let (cx, cy) = (W / 2, H / 2);
    until(&mut stage, "C in 3D", |p| p.views[0].0 == ws_c && p.views[0].2.is_some());
    let img = stage.snapshot(0).unwrap();
    dump("still", &img);
    assert!(near(px(&img, cx, cy), SLAB, 2), "the slab ahead: {:?}", px(&img, cx, cy));

    // Fingers 60 px up: the canvas's rectangle 60 px higher, its top 60 px past the edge; the
    // slab 60 px higher; A flat in the 60 px below.
    slide(&mut stage, -60.0);
    until(&mut stage, "60 px up", |p| p.views[0].1 == IRect::new(0, -60, W as i32, H as i32 - 60));
    let img = stage.snapshot(0).unwrap();
    dump("up", &img);
    assert!(near(px(&img, cx, cy - 60), SLAB, 2), "the slab moved with the canvas: {:?}", px(&img, cx, cy - 60));
    assert!(!near(px(&img, cx, H - 20), SLAB, 40), "A comes in below: {:?}", px(&img, cx, H - 20));
    // Cancelled: back on the whole output, in 3D, the slab ahead again.
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: true });
    let p = until(&mut stage, "sprung back", |p| p.views[0].1 == full && p.outputs[0] == [0]);
    assert!(p.views[0].2.is_some(), "still in 3D");
    let img = stage.snapshot(0).unwrap();
    assert!(near(px(&img, cx, cy), SLAB, 2), "the slab ahead again: {:?}", px(&img, cx, cy));

    // Fingers 60 px down: B comes in from above, the canvas's bottom 60 px past the edge.
    slide(&mut stage, 60.0);
    until(&mut stage, "60 px down", |p| p.views[0].1 == IRect::new(0, 60, W as i32, H as i32 + 60));
    let img = stage.snapshot(0).unwrap();
    dump("down", &img);
    assert!(near(px(&img, cx, cy + 60), SLAB, 2), "the slab moved with the canvas: {:?}", px(&img, cx, cy + 60));
    assert!(!near(px(&img, cx, 20), SLAB, 40), "B comes in above: {:?}", px(&img, cx, 20));
    // Lifted past a quarter: B, flat, on the whole output; no slab.
    for _ in 0..2 {
        gesture(&mut stage, PadGesture::SwipeUpdate { delta: [0.0, 30.0] });
    }
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: false });
    let p = until(&mut stage, "B shown", |p| p.views[0].0 == ws_b && p.views[0].1 == full && p.outputs[0] == [0]);
    assert!(p.views[0].2.is_none(), "B is flat");
    let img = stage.snapshot(0).unwrap();
    dump("b", &img);
    assert!(!near(px(&img, cx, cy), SLAB, 40), "B shows no slab: {:?}", px(&img, cx, cy));

    // Fingers up from B bring C back from below, in 3D through its camera.
    slide(&mut stage, -150.0);
    gesture(&mut stage, PadGesture::SwipeEnd { cancelled: false });
    let p = until(&mut stage, "C again", |p| p.views[0].0 == ws_c && p.views[0].1 == full && p.views[0].2.is_some() && p.outputs[0] == [0]);
    assert_eq!(p.views[0].2.map(|(_, c)| c.pos), Some(camera().pos));
    let img = stage.snapshot(0).unwrap();
    dump("c", &img);
    assert!(near(px(&img, cx, cy), SLAB, 2), "the slab ahead: {:?}", px(&img, cx, cy));
    let _ = ws_a;
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
