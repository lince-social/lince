//! The 3D workstream's passes on the GPU (DECISIONS.md DW-1, `04c` C9.2): splats drawn into
//! `over` and blended over the world by OverBlit, each fragment tested against the world's depth.
//!
//! One world with two opaque splats 400 units in front of the camera: the red one in the open,
//! the green one behind a blue box. The red one shows at its colour; the box hides the green one
//! (the over pass discards fragments behind the world layer's depth).
//!
//! Needs a Vulkan device; without one the test reports that and passes.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::spawn_headless;
use lince_stage::stage::StageConfig;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Quat, Vec3};
use lince_world::mesh::{MeshId, Meshes};
use lince_world::splat::build::{BuildOptions, build};
use lince_world::splat::format::SplatCloud;
use lince_world::splat::{Gaussian, ShCoeffs};
use lince_world::world::{Material, Object, ObjectKind, Pose, World};
use std::time::Duration;

const W: u32 = 480;
const H: u32 = 270;
const BOX: [u8; 3] = [50, 90, 220];

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

fn splat(x: f32, colour: [f32; 3]) -> Gaussian {
    Gaussian { pos: Vec3::new(x, -400.0, 200.0), rot: Quat::IDENTITY, scale: Vec3::splat(40.0), colour, opacity: 1.0, sh: ShCoeffs::NONE }
}

#[test]
fn splats_show_over_the_world_and_hide_behind_it_per_pixel() {
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit = meshes.add_unit_box();
    let box_mat = world.add_material(Material { lit: false, colour: [BOX[0] as f32 / 255.0, BOX[1] as f32 / 255.0, BOX[2] as f32 / 255.0, 1.0], cast: false, ..Material::default() });
    // Between the camera and the green splat's centre and right side: on screen it spans 0.15 to
    // 0.45 focal lengths right of the middle, the splat's centre lies at 0.25.
    let occluder = Pose { pos: DVec3::new(75.0, -250.0, 200.0), rot: Quat::IDENTITY, scale: Vec3::new(75.0, 20.0, 80.0) };
    world.add(Object { kind: ObjectKind::RoomProxy, pose: occluder, mesh: unit, material: box_mat, tint: u32::MAX, flags: 0, hidden: false }, &meshes);
    let cloud = SplatCloud::from_bytes(&build(vec![splat(-100.0, [1.0, 0.0, 0.0]), splat(100.0, [0.0, 1.0, 0.0])], &BuildOptions::default())).unwrap();
    let frame = world.add(Object { kind: ObjectKind::Splats, pose: Pose::IDENTITY, mesh: MeshId::NONE, material: 0, tint: u32::MAX, flags: 0, hidden: false }, &meshes);
    // Looking north (−y) at the splats' height.
    let cam = Camera::from_yaw_pitch(DVec3::new(0.0, 0.0, 200.0), 0.0, 0.0, 1.05, 0.5, W as f32 / H as f32);
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput { name: "splats".into(), width: W, height: H, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let w = s.add_world(world, meshes);
        let k = s.add_splats(w, cloud, frame);
        s.set_spatial(view, w, cam);
        k
    });
    let (mut stage, _grants, k) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    if k.is_none() {
        eprintln!("skipped: LINCE_STAGE_SPLATS=off");
        return;
    }
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)), "comes to rest");
    let img = stage.snapshot(0).unwrap();
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for p in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let _ = std::fs::write(std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("world_gpu_splats.ppm"), ppm);
    // Where each splat's centre projects: x = W/2 ± 100 units at 400 units.
    let focal = cam.focal_px(H as f32);
    let (left, right) = ((W as f32 / 2.0 - 100.0 * focal / 400.0) as u32, (W as f32 / 2.0 + 100.0 * focal / 400.0) as u32);
    let mid = H / 2;
    let red = px(&img, left, mid);
    assert!(near(red, [255, 0, 0], 10), "the red splat in the open: {red:?}");
    let hidden = px(&img, right, mid);
    assert!(near(hidden, BOX, 3), "the box hides the green splat: {hidden:?}");
    // Left of the box, 60 units (1.5 σ) from its centre, the green splat shows.
    let edge = px(&img, right - (60.0 * focal / 400.0) as u32, mid);
    assert!(edge[1] > edge[0] && edge[1] > edge[2], "the green splat beside the box: {edge:?}");
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// A cloud in a flat view (DW-3, C9.5): its cached image shows the splat where the cloud lies, at
/// its placement's stacking rank (DW-11: over the card below it, under the card above it), and a
/// pan moves the image without a refresh.
#[test]
fn a_flat_view_shows_a_cloud_as_a_cached_image_and_pans_it_without_a_refresh() {
    use lince_stage::stage::proto::StageCtl;
    use std::sync::atomic::Ordering;
    let mut world = World::new();
    let meshes = Meshes::default();
    // One red splat at the cloud's origin, 40 units across (σ), lying on the canvas.
    let g = Gaussian { pos: Vec3::new(0.0, 0.0, 0.0), rot: Quat::IDENTITY, scale: Vec3::new(40.0, 40.0, 4.0), colour: [1.0, 0.0, 0.0], opacity: 1.0, sh: ShCoeffs::NONE };
    let cloud = SplatCloud::from_bytes(&build(vec![g], &BuildOptions::default())).unwrap();
    let frame = world.add(Object { kind: ObjectKind::Splats, pose: Pose::at(DVec3::new(500.0, 300.0, 0.0)), mesh: MeshId::NONE, material: 0, tint: u32::MAX, flags: 0, hidden: false }, &meshes);
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput { name: "flat".into(), width: W, height: H, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let w = s.add_world(world, meshes);
        // A green card below the cloud's placement and a blue one above it, each over a side of the
        // splat.
        let flat = |x: f64| lince_stage::shell::placements::Pose::flat(x, 300.0);
        let authored = lince_stage::shell::placements::Authority::Authored;
        s.add_item(ws, flat(440.0), [40.0, 40.0, 0.0], 0xFF00_FF00, authored).expect("card below");
        let item = s.add_item(ws, flat(500.0), [16.0, 16.0, 0.0], 0, authored).expect("the cloud's placement");
        s.add_item(ws, flat(560.0), [40.0, 40.0, 0.0], 0xFFFF_0000, authored).expect("card above");
        let stats = s.add_splats(w, cloud, frame).and_then(|k| s.show_splats_flat(view, w, k, item));
        s.set_camera(view, [500.0, 300.0], 1.0);
        (view, stats)
    });
    let (mut stage, _grants, (view, stats)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let Some(stats) = stats else {
        eprintln!("skipped: LINCE_STAGE_SPLATS=off");
        return;
    };
    assert!(stage.wait_until(Duration::from_secs(30), |_| stats.refreshes.load(Ordering::Relaxed) >= 1), "the first image arrives");
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)), "comes to rest");
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(centre[0] > 200 && centre[1] < 60 && centre[2] < 60, "the splat at the view's centre: {centre:?}");
    // 30 units left of the splat's centre (0.75 σ), over the green card below: the splat covers it.
    let over_below = px(&img, W / 2 - 30, H / 2);
    assert!(over_below[0] > 150 && over_below[0] > over_below[1], "the cloud over the card below it: {over_below:?}");
    // 30 units right, over the blue card above: the card covers the splat.
    let under_above = px(&img, W / 2 + 30, H / 2);
    assert!(near(under_above, [0, 0, 255], 8), "the card above covers the cloud: {under_above:?}");
    // Pan by 100 px (zoom 1): the image moves with the camera, nothing is re-rendered. (A first
    // refresh may have shown an empty cut while the cloud's root was on its way: count from here.)
    let before = stats.refreshes.load(Ordering::Relaxed);
    stage.send(StageCtl::Camera { view, centre: [600.0, 300.0], zoom: 1.0 });
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)), "comes to rest after the pan");
    let img = stage.snapshot(0).unwrap();
    let moved = px(&img, W / 2 - 100, H / 2);
    assert!(moved[0] > 200 && moved[1] < 60 && moved[2] < 60, "the splat moved left with the pan: {moved:?}");
    assert_eq!(stats.refreshes.load(Ordering::Relaxed), before, "a pan inside the region re-renders nothing");
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
