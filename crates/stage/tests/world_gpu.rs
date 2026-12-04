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
    Gaussian {
        pos: Vec3::new(x, -400.0, 200.0),
        rot: Quat::IDENTITY,
        scale: Vec3::splat(40.0),
        colour,
        opacity: 1.0,
        sh: ShCoeffs::NONE,
    }
}

#[test]
fn splats_show_over_the_world_and_hide_behind_it_per_pixel() {
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit = meshes.add_unit_box();
    let box_mat = world.add_material(Material {
        lit: false,
        colour: [
            BOX[0] as f32 / 255.0,
            BOX[1] as f32 / 255.0,
            BOX[2] as f32 / 255.0,
            1.0,
        ],
        cast: false,
        ..Material::default()
    });
    let occluder = Pose {
        pos: DVec3::new(75.0, -250.0, 200.0),
        rot: Quat::IDENTITY,
        scale: Vec3::new(75.0, 20.0, 80.0),
    };
    world.add(
        Object {
            kind: ObjectKind::RoomProxy,
            pose: occluder,
            mesh: unit,
            material: box_mat,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let cloud = SplatCloud::from_bytes(&build(
        vec![
            splat(-100.0, [1.0, 0.0, 0.0]),
            splat(100.0, [0.0, 1.0, 0.0]),
        ],
        &BuildOptions::default(),
    ))
    .unwrap();
    let frame = world.add(
        Object {
            kind: ObjectKind::Splats,
            pose: Pose::IDENTITY,
            mesh: MeshId::NONE,
            material: 0,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let cam = Camera::from_yaw_pitch(
        DVec3::new(0.0, 0.0, 200.0),
        0.0,
        0.0,
        1.05,
        0.5,
        W as f32 / H as f32,
    );
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "splats".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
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
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest"
    );
    let img = stage.snapshot(0).unwrap();
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for p in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("world_gpu_splats.ppm"),
        ppm,
    );
    let focal = cam.focal_px(H as f32);
    let (left, right) = (
        (W as f32 / 2.0 - 100.0 * focal / 400.0) as u32,
        (W as f32 / 2.0 + 100.0 * focal / 400.0) as u32,
    );
    let mid = H / 2;
    let red = px(&img, left, mid);
    assert!(
        near(red, [255, 0, 0], 10),
        "the red splat in the open: {red:?}"
    );
    let hidden = px(&img, right, mid);
    assert!(
        near(hidden, BOX, 3),
        "the box hides the green splat: {hidden:?}"
    );
    let edge = px(&img, right - (60.0 * focal / 400.0) as u32, mid);
    assert!(
        edge[1] > edge[0] && edge[1] > edge[2],
        "the green splat beside the box: {edge:?}"
    );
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
    let g = Gaussian {
        pos: Vec3::new(0.0, 0.0, 0.0),
        rot: Quat::IDENTITY,
        scale: Vec3::new(40.0, 40.0, 4.0),
        colour: [1.0, 0.0, 0.0],
        opacity: 1.0,
        sh: ShCoeffs::NONE,
    };
    let cloud = SplatCloud::from_bytes(&build(vec![g], &BuildOptions::default())).unwrap();
    let frame = world.add(
        Object {
            kind: ObjectKind::Splats,
            pose: Pose::at(DVec3::new(500.0, 300.0, 0.0)),
            mesh: MeshId::NONE,
            material: 0,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "flat".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let w = s.add_world(world, meshes);
        let flat = |x: f64| lince_stage::shell::placements::Pose::flat(x, 300.0);
        let authored = lince_stage::shell::placements::Authority::Authored;
        s.add_item(ws, flat(440.0), [40.0, 40.0, 0.0], 0xFF00_FF00, authored)
            .expect("card below");
        let item = s
            .add_item(ws, flat(500.0), [16.0, 16.0, 0.0], 0, authored)
            .expect("the cloud's placement");
        s.add_item(ws, flat(560.0), [40.0, 40.0, 0.0], 0xFFFF_0000, authored)
            .expect("card above");
        let stats = s
            .add_splats(w, cloud, frame)
            .and_then(|k| s.show_splats_flat(view, w, k, item));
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
    assert!(
        stage.wait_until(Duration::from_secs(30), |_| stats
            .refreshes
            .load(Ordering::Relaxed)
            >= 1),
        "the first image arrives"
    );
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest"
    );
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(
        centre[0] > 200 && centre[1] < 60 && centre[2] < 60,
        "the splat at the view's centre: {centre:?}"
    );
    let over_below = px(&img, W / 2 - 30, H / 2);
    assert!(
        over_below[0] > 150 && over_below[0] > over_below[1],
        "the cloud over the card below it: {over_below:?}"
    );
    let under_above = px(&img, W / 2 + 30, H / 2);
    assert!(
        near(under_above, [0, 0, 255], 8),
        "the card above covers the cloud: {under_above:?}"
    );
    let before = stats.refreshes.load(Ordering::Relaxed);
    stage.send(StageCtl::Camera {
        view,
        centre: [600.0, 300.0],
        zoom: 1.0,
    });
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest after the pan"
    );
    let img = stage.snapshot(0).unwrap();
    let moved = px(&img, W / 2 - 100, H / 2);
    assert!(
        moved[0] > 200 && moved[1] < 60 && moved[2] < 60,
        "the splat moved left with the pan: {moved:?}"
    );
    assert_eq!(
        stats.refreshes.load(Ordering::Relaxed),
        before,
        "a pan inside the region re-renders nothing"
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// A glTF grid of `n` × `n` quads, 2 m across, 5 cm above the ground, unlit in `colour`, both
/// sides: (n + 1)² × 2 vertices, every one of them past a fresh world's 1,024.
fn grid_gltf(n: u32, colour: [f32; 3]) -> Vec<u8> {
    let mut bin = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            for v in [
                2.0 * i as f32 / n as f32 - 1.0,
                0.05,
                2.0 * j as f32 / n as f32 - 1.0,
            ] {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let positions = bin.len();
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            for k in [a, a + n + 1, a + 1, a + 1, a + n + 1, a + n + 2] {
                bin.extend_from_slice(&k.to_le_bytes());
            }
        }
    }
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut enc = String::new();
    for c in bin.chunks(3) {
        let v = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            enc.push(if k <= c.len() {
                T[((v >> (18 - 6 * k)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    let (count, indices, total) = ((n + 1) * (n + 1), n * n * 6, bin.len());
    let [r, g, b] = colour;
    format!(
        r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["KHR_materials_unlit"],"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
        "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[{r},{g},{b},1.0]}},"doubleSided":true,"extensions":{{"KHR_materials_unlit":{{}}}}}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"count":{count},"type":"VEC3","min":[-1,0.05,-1],"max":[1,0.05,1]}},
                     {{"bufferView":1,"componentType":5125,"count":{indices},"type":"SCALAR"}}],
        "bufferViews":[{{"buffer":0,"byteLength":{positions}}},{{"buffer":0,"byteOffset":{positions},"byteLength":{ib}}}],
        "buffers":[{{"byteLength":{total},"uri":"data:application/octet-stream;base64,{enc}"}}]}}"#,
        ib = total - positions
    )
    .into_bytes()
}

/// A records World outgrows the buffers its first frame made (DW-12): each imported model lands
/// past them, the buffers grow with the old contents copied on the GPU, no frame fails, and the
/// first model still shows after the second growth.
#[test]
fn a_records_world_grows_its_buffers_as_its_models_land() {
    use lince_scene::{Content, InstanceSpec, Lighting, Pid, Spatial};
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    use lince_world::records::{RecordChange, WorkspaceRecords};
    const RED: &str = "0123456789abcdef0123456789abcde0";
    const GREEN: &str = "0123456789abcdef0123456789abcde1";
    let dir = std::env::temp_dir().join(format!("lince-world-gpu-grow-{}", std::process::id()));
    for (id, colour) in [(RED, [1.0, 0.0, 0.0]), (GREEN, [0.0, 1.0, 0.0])] {
        std::fs::create_dir_all(dir.join(id)).unwrap();
        std::fs::write(dir.join(id).join("source.gltf"), grid_gltf(40, colour)).unwrap();
    }
    let assets = dir.clone();
    let up = [0.0, 0.0, 0.0, 1.0];
    let cam = Camera::from_yaw_pitch(
        DVec3::new(0.0, 0.0, 1000.0),
        0.0,
        -std::f32::consts::FRAC_PI_2,
        1.05,
        0.5,
        W as f32 / H as f32,
    );
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "grow".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        for (n, x) in [(1u128, -300.0), (2, 300.0)] {
            let row = s
                .add_item(
                    ws,
                    RowPose {
                        pos: [x, 0.0, 0.0],
                        rot: up,
                        scale: 1.0,
                    },
                    [1.0, 1.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("row");
            s.set_item_pid(row, Pid(n));
        }
        let records = WorkspaceRecords {
            lighting: Lighting::default(),
            materials: Vec::new(),
            records: Vec::new(),
            slab_materials: Vec::new(),
            assets,
        };
        let world = s.world_install(ws, records);
        s.set_spatial(view, world, cam);
        (world, ws)
    });
    let (mut stage, _grants, (world, ws)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let probe = |stage: &mut lince_stage::proof::device::DeviceStage| -> WorldProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).expect("probe")
    };
    let until = |stage: &mut lince_stage::proof::device::DeviceStage,
                 what: &str,
                 cond: &dyn Fn(&WorldProbe) -> bool|
     -> WorldProbe {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let p = probe(stage);
            if cond(&p) {
                return p;
            }
            assert!(std::time::Instant::now() < deadline, "{what}: {p:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let focal = cam.focal_px(H as f32);
    let at = |x: f64| ((W as f64 / 2.0 + x * focal as f64 / 1000.0) as u32, H / 2);
    let red_px = at(-300.0 + 40.0);
    let green_px = at(300.0 + 40.0);
    let model = |pid: u128, source: &str| {
        let change = RecordChange::Spatial {
            placement: Pid(pid),
            content: Content::Model {
                source: source.into(),
            },
            record: Some(Spatial::Instance(InstanceSpec::default())),
        };
        StageCtl::World(WorldCtl::Change {
            workspace: ws,
            change: Box::new(change),
        })
    };
    until(&mut stage, "the world's buffers", &|p| p.gpu_bytes > 0);
    stage.send(model(1, RED));
    until(&mut stage, "the red model lands", &|p| p.models >= 1);
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest"
    );
    let first = probe(&mut stage);
    let img = stage.snapshot(0).unwrap();
    let red = px(&img, red_px.0, red_px.1);
    assert!(
        red[0] > 200 && red[1] < 60 && red[2] < 60,
        "the red model: {red:?} ({first:?})"
    );
    assert!(
        first.grows >= 1,
        "the red model's vertices did not fit the first frame's buffers: {first:?}"
    );
    assert!(
        first.memory.jobs >= 4 && first.memory.failed == 0,
        "the 3D worker's jobs: {first:?}"
    );
    assert_eq!(
        first.memory.fallbacks, 0,
        "nothing made on the Stage thread: {first:?}"
    );
    stage.send(model(2, GREEN));
    until(&mut stage, "the green model lands", &|p| p.models >= 2);
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest again"
    );
    let second = probe(&mut stage);
    assert!(
        second.grows > first.grows,
        "the second model grew the buffers again: {first:?} → {second:?}"
    );
    assert!(
        second.memory.jobs > first.memory.jobs && second.memory.fallbacks == 0,
        "the second growth on the 3D worker: {second:?}"
    );
    assert!(second.gpu_bytes > first.gpu_bytes);
    let img = stage.snapshot(0).unwrap();
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for p in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("world_gpu_grow.ppm"),
        ppm,
    );
    let red = px(&img, red_px.0, red_px.1);
    assert!(
        red[0] > 200 && red[1] < 60 && red[2] < 60,
        "the red model after the copy into the grown buffers: {red:?}"
    );
    let green = px(&img, green_px.0, green_px.1);
    assert!(
        green[1] > 200 && green[0] < 60 && green[2] < 60,
        "the green model: {green:?}"
    );
    let after = until(&mut stage, "the old buffers dropped", &|p| p.retired == 0);
    let report = stage.stop().unwrap();
    assert_eq!(
        report.counters.frames_skipped, 0,
        "no frame failed ({after:?})"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A binary Gaussian PLY of `n` opaque red splats in a 10 m × 10 m block 1 m deep (Y up, as the
/// product's files), degree-0 colour.
fn red_block_ply(path: &std::path::Path, n: usize) {
    let mut out =
        format!("ply\nformat binary_little_endian 1.0\nelement vertex {n}\n").into_bytes();
    for p in [
        "x", "y", "z", "rot_0", "rot_1", "rot_2", "rot_3", "scale_0", "scale_1", "scale_2",
        "opacity", "f_dc_0", "f_dc_1", "f_dc_2",
    ] {
        out.extend_from_slice(format!("property float {p}\n").as_bytes());
    }
    out.extend_from_slice(b"end_header\n");
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32
    };
    let (on, off) = (0.5 / 0.282_095, -0.5 / 0.282_095);
    for _ in 0..n {
        let s = (0.08 + 0.04 * rnd()).ln();
        for x in [
            rnd() * 10.0 - 5.0,
            rnd(),
            rnd() * 10.0 - 5.0,
            1.0,
            0.0,
            0.0,
            0.0,
            s,
            s,
            s,
            5.0,
            on,
            off,
            off,
        ] {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    std::fs::write(path, out).unwrap();
}

/// This process's GPU memory as the kernel's DRM driver counts it (`drm-total-*` of its render
/// nodes, KiB); `None` without one (lavapipe).
fn drm_total_kib() -> Option<u64> {
    let mut total = None;
    for fd in std::fs::read_dir("/proc/self/fd").ok()?.flatten() {
        if !std::fs::read_link(fd.path()).is_ok_and(|t| t.starts_with("/dev/dri")) {
            continue;
        }
        let info = std::fs::read_to_string(format!(
            "/proc/self/fdinfo/{}",
            fd.file_name().to_string_lossy()
        ))
        .unwrap_or_default();
        for line in info
            .lines()
            .filter(|l| l.starts_with("drm-total-") && !l.contains("stolen"))
        {
            let kib: u64 = line
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            *total.get_or_insert(0) += kib;
        }
    }
    total
}

/// A cloud whose record goes gives its GPU memory back at once, not with its World (DW-13): its
/// arena, colour stream and chunk table and the view's order buffer retire past their frames and
/// are dropped, the splats leave the picture, and no frame fails.
#[test]
fn a_removed_cloud_gives_its_gpu_memory_back() {
    use lince_scene::{Content, InstanceSpec, Lighting, Pid, Spatial};
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    use lince_world::records::{RecordChange, WorkspaceRecords};
    const CLOUD: &str = "0123456789abcdef0123456789abcde2";
    let dir = std::env::temp_dir().join(format!("lince-world-gpu-release-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(CLOUD)).unwrap();
    red_block_ply(&dir.join(CLOUD).join("source.ply"), 100_000);
    let assets = dir.clone();
    let cam = Camera::from_yaw_pitch(
        DVec3::new(0.0, 0.0, 3000.0),
        0.0,
        -std::f32::consts::FRAC_PI_2,
        1.05,
        0.5,
        W as f32 / H as f32,
    );
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "release".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let row = s
            .add_item(
                ws,
                RowPose {
                    pos: [0.0, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                },
                [1.0, 1.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("row");
        s.set_item_pid(row, Pid(1));
        let records = WorkspaceRecords {
            lighting: Lighting::default(),
            materials: Vec::new(),
            records: vec![(
                Pid(1),
                Content::Splat {
                    source: CLOUD.into(),
                },
                Spatial::Instance(InstanceSpec::default()),
            )],
            slab_materials: Vec::new(),
            assets,
        };
        let world = s.world_install(ws, records);
        s.set_spatial(view, world, cam);
        (world, ws)
    });
    let (mut stage, _grants, (world, ws)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let probe = |stage: &mut lince_stage::proof::device::DeviceStage| -> WorldProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).expect("probe")
    };
    let until = |stage: &mut lince_stage::proof::device::DeviceStage,
                 what: &str,
                 cond: &dyn Fn(&WorldProbe) -> bool|
     -> WorldProbe {
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        loop {
            let p = probe(stage);
            if cond(&p) {
                return p;
            }
            assert!(std::time::Instant::now() < deadline, "{what}: {p:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let landed = until(&mut stage, "the cloud lands", &|p| {
        p.clouds == 1 && p.imports_pending == 0
    });
    if landed.splat_frames == 1 && std::env::var("LINCE_STAGE_SPLATS").is_ok_and(|v| v == "off") {
        eprintln!("skipped: LINCE_STAGE_SPLATS=off");
        return;
    }
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(60)),
        "comes to rest"
    );
    let with = until(&mut stage, "the old buffers dropped", &|p| p.retired == 0);
    let drm_with = drm_total_kib();
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(
        centre[0] > 150 && centre[1] < 80,
        "the cloud at the view's centre: {centre:?}"
    );
    let change = RecordChange::Spatial {
        placement: Pid(1),
        content: Content::Splat {
            source: CLOUD.into(),
        },
        record: None,
    };
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(change),
    }));
    let gone = until(&mut stage, "the cloud released", &|p| p.clouds == 0);
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest again"
    );
    let without = until(&mut stage, "the cloud's buffers dropped", &|p| {
        p.retired == 0
    });
    let drm_without = drm_total_kib();
    let freed = with.gpu_bytes - without.gpu_bytes;
    eprintln!(
        "a cloud of 100,000 splats: the world's GPU bytes {} → {} (freed {freed}); the process's drm-total {drm_with:?} → {drm_without:?} KiB; assets {} → {} ({} → {} bytes)",
        with.gpu_bytes,
        without.gpu_bytes,
        with.assets,
        without.assets,
        with.asset_bytes,
        without.asset_bytes
    );
    assert!(
        freed >= 100_000 * 16,
        "the arena alone is 1.6 MB: {with:?} → {without:?}"
    );
    assert_eq!(
        (gone.assets, without.asset_bytes),
        (0, 0),
        "the file dropped"
    );
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(centre[0] < 100, "the splats left the picture: {centre:?}");
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A records World's cloud shows in the flat views of its workspace (DW-23): installed and never
/// shown in 3D, its cached image lies where its placement is, at the placement's stacking rank.
#[test]
fn a_records_world_s_cloud_shows_in_a_flat_view_of_its_workspace() {
    use lince_scene::{Content, InstanceSpec, Lighting, Pid, Spatial};
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    use lince_world::records::WorkspaceRecords;
    const CLOUD: &str = "0123456789abcdef0123456789abcde3";
    let dir = std::env::temp_dir().join(format!(
        "lince-world-gpu-flat-records-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join(CLOUD)).unwrap();
    red_block_ply(&dir.join(CLOUD).join("source.ply"), 50_000);
    let assets = dir.clone();
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "flat-records".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let row = s
            .add_item(
                ws,
                RowPose {
                    pos: [0.0, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                },
                [1.0, 1.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("row");
        s.set_item_pid(row, Pid(1));
        let records = WorkspaceRecords {
            lighting: Lighting::default(),
            materials: Vec::new(),
            records: vec![(
                Pid(1),
                Content::Splat {
                    source: CLOUD.into(),
                },
                Spatial::Instance(InstanceSpec::default()),
            )],
            slab_materials: Vec::new(),
            assets,
        };
        let world = s.world_install(ws, records);
        s.set_camera(view, [0.0, 0.0], 0.25);
        world
    });
    let (mut stage, _grants, _world) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    if std::env::var("LINCE_STAGE_SPLATS").is_ok_and(|v| v == "off") {
        eprintln!("skipped: LINCE_STAGE_SPLATS=off");
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let red = |c: [u8; 3]| c[0] > 150 && c[1] < 80 && c[2] < 80;
    let img = loop {
        let _ = stage.settle(Duration::from_millis(250), Duration::from_secs(10));
        let img = stage.snapshot(0).unwrap();
        if red(px(&img, W / 2, H / 2)) {
            break img;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the cloud's image at the view's centre: {:?}",
            px(&img, W / 2, H / 2)
        );
    };
    for (x, y) in [(4, 4), (W - 4, 4), (4, H - 4), (W - 4, H - 4)] {
        assert!(
            !red(px(&img, x, y)),
            "no cloud at ({x}, {y}): {:?}",
            px(&img, x, y)
        );
    }
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The ground-hole window (W-31, binding 6): where terrain tiles are drawn the ground plane gives
/// way, so a card resting in a valley below the canvas plane shows. Before it was written, the
/// plane at z = 0 covered the valley and everything in it.
#[test]
fn terrain_below_the_canvas_plane_shows_through_the_ground() {
    use lince_scene::{Content, Lighting, Pid, Spatial, TerrainEffectSpec, TerrainPreset};
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    use lince_world::records::WorkspaceRecords;
    let cam = Camera::from_yaw_pitch(
        DVec3::new(0.0, -1200.0, 2500.0),
        0.0,
        -std::f32::consts::FRAC_PI_2,
        1.05,
        0.5,
        W as f32 / H as f32,
    );
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "holes".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let row = s
            .add_item(
                ws,
                RowPose::flat(0.0, -1200.0),
                [32.0, 32.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("valley");
        s.set_item_pid(row, Pid(30));
        s.add_item(
            ws,
            RowPose {
                pos: [0.0, -1200.0, -200.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            [150.0, 150.0, 10.0],
            0xFF00_00FF,
            Authority::Authored,
        )
        .expect("card");
        let valley = TerrainEffectSpec {
            name: "valley".into(),
            enabled: true,
            preset: TerrainPreset::Valley,
            amplitude: 300.0,
            radii: [600.0, 600.0],
            rotation: 0.0,
            falloff: 3.0,
        };
        let records = WorkspaceRecords {
            lighting: Lighting::default(),
            materials: Vec::new(),
            records: vec![(
                Pid(30),
                Content::Native {
                    kind: lince_scene::spatial::TERRAIN_KIND.into(),
                },
                Spatial::Terrain(valley),
            )],
            slab_materials: Vec::new(),
            assets: std::path::PathBuf::from("/nonexistent"),
        };
        let world = s.world_install(ws, records);
        s.set_spatial(view, world, cam);
        world
    });
    let (mut stage, _grants, world) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let probe = |stage: &mut lince_stage::proof::device::DeviceStage| -> WorldProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).expect("probe")
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while probe(&mut stage).tiles == 0 || probe(&mut stage).tiles_stale > 0 {
        assert!(std::time::Instant::now() < deadline, "the valley's tiles");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        stage.settle(Duration::from_millis(300), Duration::from_secs(30)),
        "comes to rest"
    );
    let img = stage.snapshot(0).unwrap();
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for p in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("world_gpu_holes.ppm"),
        ppm,
    );
    let centre = px(&img, W / 2, H / 2);
    assert!(
        centre[0] > 150 && centre[1] < 90 && centre[2] < 90,
        "the card in the valley, below the canvas plane: {centre:?}"
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// Two spatial views of one World far apart (DW-24): each has its own window of ground holes, so
/// the card in the valley under the first view shows through the plane while the second view
/// draws too; and each has shadow maps of its own for two sun lights (the maps grow to four layers
/// once), so that two cameras moving a little no longer redraw each other's maps every frame.
#[test]
fn two_views_of_one_world_keep_their_own_hole_windows_and_shadow_maps() {
    use lince_scene::{
        Content, LightKind, LightSpec, Lighting, Pid, Spatial, TerrainEffectSpec, TerrainPreset,
    };
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    use lince_world::fixture::{FlyPath, Key};
    use lince_world::records::WorkspaceRecords;
    let hover = |x: f64, y: f64, h: f64| FlyPath {
        keys: (0..=8)
            .map(|k| {
                let a = k as f64 / 8.0 * std::f64::consts::TAU;
                Key {
                    t: k as f32 * 2.0,
                    pos: DVec3::new(x + 3.0 * a.sin(), y + 3.0 * a.cos(), h),
                    look: DVec3::new(x, y + 1.0, 0.0),
                }
            })
            .collect(),
    };
    let (a_path, b_path) = (hover(0.0, -1200.0, 1200.0), hover(40_000.0, 0.0, 1200.0));
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let output = |name: &str| HeadlessOutput {
        name: name.into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    };
    let outputs = vec![output("view-a"), output("view-b")];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let (a, b) = (s.add_view(0, ws), s.add_view(1, ws));
        let row = s
            .add_item(
                ws,
                RowPose::flat(0.0, -1200.0),
                [32.0, 32.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("valley");
        s.set_item_pid(row, Pid(30));
        s.add_item(
            ws,
            RowPose {
                pos: [0.0, -1200.0, -200.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            [150.0, 150.0, 10.0],
            0xFF00_00FF,
            Authority::Authored,
        )
        .expect("card");
        let valley = TerrainEffectSpec {
            name: "valley".into(),
            enabled: true,
            preset: TerrainPreset::Valley,
            amplitude: 300.0,
            radii: [600.0, 600.0],
            rotation: 0.0,
            falloff: 3.0,
        };
        let mut records = vec![(
            Pid(30),
            Content::Native {
                kind: lince_scene::spatial::TERRAIN_KIND.into(),
            },
            Spatial::Terrain(valley),
        )];
        for (n, dir) in [(40u128, [0.3f32, 0.2, -1.0]), (41, [-0.2, 0.3, -1.0])] {
            let lamp = s
                .add_item(
                    ws,
                    RowPose::flat(500.0 * n as f64, 0.0),
                    [10.0, 10.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("sun");
            s.set_item_pid(lamp, Pid(n));
            records.push((
                Pid(n),
                Content::Light,
                Spatial::Light(LightSpec {
                    kind: LightKind::Directional,
                    dir,
                    intensity: 2.0,
                    shadow: Some(512),
                    ..LightSpec::default()
                }),
            ));
        }
        let world = s.world_install(
            ws,
            WorkspaceRecords {
                lighting: Lighting::default(),
                materials: Vec::new(),
                records,
                slab_materials: Vec::new(),
                assets: std::path::PathBuf::from("/nonexistent"),
            },
        );
        let aspect = W as f32 / H as f32;
        s.set_spatial(a, world, a_path.camera(0.0, 1.05, aspect));
        s.set_spatial(b, world, b_path.camera(0.0, 1.05, aspect));
        s.fly(a, Some(a_path));
        s.fly(b, Some(b_path));
        world
    });
    let (mut stage, _grants, world) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let probe = |stage: &mut lince_stage::proof::device::DeviceStage| -> WorldProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).expect("probe")
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    loop {
        let p = probe(&mut stage);
        if p.tiles > 0 && p.tiles_stale == 0 && p.shadow_layers == 2 * lince_world::gpu::MAX_SHADOWS
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the valley's tiles and the maps of a second view: {p:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_secs(2));
    let before = probe(&mut stage).shadow_redraws;
    let t0 = std::time::Instant::now();
    std::thread::sleep(Duration::from_secs(2));
    let redraws = probe(&mut stage).shadow_redraws - before;
    eprintln!(
        "two views moving: {redraws} shadow maps drawn in {:.1} s",
        t0.elapsed().as_secs_f64()
    );
    assert!(
        redraws <= 4,
        "each view keeps its own maps: {redraws} redraws in 2 s"
    );
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(
        centre[0] > 150 && centre[1] < 90 && centre[2] < 90,
        "view A sees the card in the valley through its own holes: {centre:?}"
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

#[cfg(feature = "measure")]
/// The heavy room's assets under `dir`: a 97,682-triangle model (asset `model`) and a
/// 300,000-splat cloud (asset `cloud`).
fn heavy_room_assets(dir: &std::path::Path, model: &str, cloud: &str) {
    for id in [model, cloud] {
        std::fs::create_dir_all(dir.join(id)).unwrap();
    }
    std::fs::write(
        dir.join(model).join("source.gltf"),
        grid_gltf(221, [0.6, 0.6, 0.6]),
    )
    .unwrap();
    red_block_ply(&dir.join(cloud).join("source.ply"), 300_000);
}

#[cfg(feature = "measure")]
/// The room bench's heavier contents in workspace `ws`: 300 cards with slabs, 8 lights (2 with
/// shadows), 16 materials, 3 terrain effects, the model of [`heavy_room_assets`] placed twice and
/// its cloud. Their rows are added with their pids; the records are returned for `world_install`.
fn heavy_room(
    s: &mut lince_stage::stage::Stage<lince_stage::host::headless::HeadlessHost>,
    ws: u8,
    dir: &std::path::Path,
    model: &str,
    cloud: &str,
) -> lince_world::records::WorkspaceRecords {
    use lince_scene::{
        Content, InstanceSpec, LightSpec, Lighting, MaterialSpec, Pid, Spatial, TerrainEffectSpec,
        TerrainPreset,
    };
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    let up = [0.0, 0.0, 0.0, 1.0];
    let mut records = Vec::new();
    for n in 0..300u128 {
        let (x, y) = (
            (n % 20) as f64 * 300.0 - 3000.0,
            (n / 20) as f64 * 200.0 - 1500.0,
        );
        let card = s
            .add_item(
                ws,
                RowPose {
                    pos: [x, y, 15.0],
                    rot: up,
                    scale: 1.0,
                },
                [140.0, 90.0, 10.0],
                0xFF80_6040 | (n as u32 & 0x3F),
                Authority::Authored,
            )
            .expect("card");
        s.set_item_pid(card, Pid(1_000 + n));
    }
    for n in 0..8u128 {
        let lamp = s
            .add_item(
                ws,
                RowPose {
                    pos: [n as f64 * 700.0 - 2800.0, 0.0, 600.0],
                    rot: up,
                    scale: 1.0,
                },
                [10.0, 10.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("lamp");
        s.set_item_pid(lamp, Pid(100 + n));
        records.push((
            Pid(100 + n),
            Content::Light,
            Spatial::Light(LightSpec {
                shadow: (n < 2).then_some(1024),
                ..LightSpec::default()
            }),
        ));
    }
    for (n, x) in [(200u128, -6000.0), (201, 0.0), (202, 6000.0)] {
        let row = s
            .add_item(
                ws,
                RowPose::flat(x, -6000.0),
                [32.0, 32.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("effect");
        s.set_item_pid(row, Pid(n));
        let hill = TerrainEffectSpec {
            name: "hill".into(),
            enabled: true,
            preset: TerrainPreset::Hill,
            amplitude: 200.0,
            radii: [2500.0, 2500.0],
            rotation: 0.0,
            falloff: 3.0,
        };
        records.push((
            Pid(n),
            Content::Native {
                kind: lince_scene::spatial::TERRAIN_KIND.into(),
            },
            Spatial::Terrain(hill),
        ));
    }
    for (n, x) in [(300u128, -1500.0), (301, 1500.0)] {
        let row = s
            .add_item(
                ws,
                RowPose {
                    pos: [x, 2500.0, 0.0],
                    rot: up,
                    scale: 1.0,
                },
                [50.0, 50.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("model");
        s.set_item_pid(row, Pid(n));
        records.push((
            Pid(n),
            Content::Model {
                source: model.into(),
            },
            Spatial::Instance(InstanceSpec {
                scale: 1000.0,
                budget: None,
            }),
        ));
    }
    let row = s
        .add_item(
            ws,
            RowPose {
                pos: [0.0, -3500.0, 0.0],
                rot: up,
                scale: 1.0,
            },
            [50.0, 50.0, 0.0],
            0,
            Authority::Authored,
        )
        .expect("cloud");
    s.set_item_pid(row, Pid(400));
    records.push((
        Pid(400),
        Content::Splat {
            source: cloud.into(),
        },
        Spatial::Instance(InstanceSpec::default()),
    ));
    let materials = (0..16u128)
        .map(|n| MaterialSpec::new(Pid(500 + n), Pid(1)))
        .collect();
    lince_world::records::WorkspaceRecords {
        lighting: Lighting::default(),
        materials,
        records,
        slab_materials: Vec::new(),
        assets: dir.to_path_buf(),
    }
}

#[cfg(feature = "measure")]
/// A circle of 7,000 units around the heavy room, 3,000 up, looking at its middle, once in 40 s.
fn heavy_room_orbit() -> lince_world::fixture::FlyPath {
    use lince_world::fixture::{FlyPath, Key};
    FlyPath {
        keys: (0..=8)
            .map(|k| {
                let a = k as f64 / 8.0 * std::f64::consts::TAU;
                Key {
                    t: k as f32 * 5.0,
                    pos: DVec3::new(7000.0 * a.sin(), 7000.0 * a.cos(), 3000.0),
                    look: DVec3::new(0.0, 0.0, 0.0),
                }
            })
            .collect(),
    }
}

/// The room bench's heavier contents on the GPU (the 3D workstream's queue): 300 cards with slabs,
/// 8 lights (2 with shadows), 16 materials, 3 terrain effects, a 97,682-triangle model placed
/// twice and a 300,000-splat cloud, installed while the camera circles the room at 1920 × 1080 and
/// 60 Hz, so that every landing (the imports, the terrain tiles) falls among frames that are due:
/// the frames from the install until 3 s after the last import landed, the late ones with their
/// compose CPU and GPU time, the longest landing on the Stage thread. A measurement (`--ignored`):
/// lavapipe first, then the GPU.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_a_heavy_room_landing() {
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    const MODEL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab";
    const CLOUD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbc";
    let dir = std::env::temp_dir().join(format!("lince-world-gpu-room-{}", std::process::id()));
    heavy_room_assets(&dir, MODEL, CLOUD);
    let assets = dir.clone();
    let orbit = heavy_room_orbit();
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "room".into(),
        width: 1920,
        height: 1080,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let t_install = lince_wire::now_ns();
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let records = heavy_room(s, ws, &assets, MODEL, CLOUD);
        let world = s.world_install(ws, records);
        s.set_spatial(view, world, orbit.camera(0.0, 1.05, 1920.0 / 1080.0));
        s.fly(view, Some(orbit));
        world
    });
    let (mut stage, _grants, world) = match started {
        Ok(s) => s,
        Err(e) => {
            eprintln!("skipped: no Vulkan device ({e})");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
    };
    let probe = |stage: &mut lince_stage::proof::device::DeviceStage| -> WorldProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_default()
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let landed = loop {
        let p = probe(&mut stage);
        if p.models == 2 && p.clouds == 1 && p.imports_pending == 0 && p.tiles > 0 {
            break lince_wire::now_ns();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the room landed: {p:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    std::thread::sleep(Duration::from_secs(3));
    let t_end = lince_wire::now_ns();
    let p = probe(&mut stage);
    let report = stage.stop().unwrap();
    let frames: Vec<_> = report.frames[0]
        .iter()
        .filter(|f| f.t_latch >= t_install && f.t_latch < t_end)
        .collect();
    let late: Vec<_> = frames.iter().filter(|f| f.late).collect();
    println!("  install at {t_install} ns (absolute, as LINCE_STAGE_WORLD_LOG=1's lines)");
    let mut run = 0;
    let mut longest = 0;
    for f in &frames {
        run = if f.late { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let q = |mut v: Vec<f64>, x: f64| {
        v.sort_by(f64::total_cmp);
        v.get(((v.len() as f64 - 1.0) * x).round().max(0.0) as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let cpu: Vec<f64> = frames.iter().map(|f| f.cpu_ns as f64 * 1e-6).collect();
    let gpu: Vec<f64> = frames
        .iter()
        .map(|f| f.gpu_total_ns as f64 * 1e-6)
        .collect();
    println!(
        "heavy room: {} frames from the install to 3 s after the last import ({:.2} s, the imports landed after {:.2} s), {} late, longest run {}; compose CPU p50 {:.3} / p99 {:.3} / max {:.3} ms; GPU p50 {:.2} / p99 {:.2} / max {:.2} ms",
        frames.len(),
        (t_end - t_install) as f64 * 1e-9,
        (landed - t_install) as f64 * 1e-9,
        late.len(),
        longest,
        q(cpu.clone(), 0.5),
        q(cpu.clone(), 0.99),
        q(cpu, 1.0),
        q(gpu.clone(), 0.5),
        q(gpu.clone(), 0.99),
        q(gpu, 1.0)
    );
    let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * 1e-6;
    for f in frames.iter().filter(|f| f.late || f.cpu_ns > 4_000_000) {
        println!(
            "  {} at {:.3} s: compose CPU {:.3} ms (build {:.3}, record {:.3}, submit {:.3}), {:.2} MB uploaded, GPU {:.2} ms (copies and world {:.2}, output {:.2}), {:?}",
            if f.late { "late" } else { "heavy" },
            (f.t_latch - t_install) as f64 * 1e-9,
            f.cpu_ns as f64 * 1e-6,
            ms(f.t_latch, f.t_built),
            ms(f.t_built, f.t_recorded),
            ms(f.t_recorded, f.t_submitted),
            f.n.upload_bytes as f64 / 1e6,
            f.gpu_total_ns as f64 * 1e-6,
            f.gpu_ns[0] as f64 * 1e-6,
            f.gpu_ns[1] as f64 * 1e-6,
            f.why
        );
    }
    println!(
        "  on the Stage thread, longest: an import or tile landing {:.3} ms, making the world's buffers {:.3} ms, records pass {:.3} ms, colliders {:.3} ms, statics {:.3} ms; longest import on the worker {:.0} ms; {} tiles, {} buffer growths, {:.1} MB on the GPU",
        p.landing_ns_max as f64 * 1e-6,
        p.buffers_ns_max as f64 * 1e-6,
        p.frame_ns_max as f64 * 1e-6,
        p.colliders_ns_max as f64 * 1e-6,
        p.statics_ns_max as f64 * 1e-6,
        p.longest_import_ns as f64 * 1e-6,
        p.tiles,
        p.grows,
        p.gpu_bytes as f64 / 1e6
    );
    let m = p.memory;
    println!(
        "  the 3D worker (DW-26): {} jobs, {:.1} MB, the longest {:.2} ms; outputs held back {} times, the longest wait {:.2} ms; {} made on the Stage thread, {} failed, {} stale",
        m.jobs,
        m.bytes as f64 / 1e6,
        m.longest_ns as f64 * 1e-6,
        m.deferred,
        m.waited_ns_max as f64 * 1e-6,
        m.fallbacks,
        m.failed,
        m.stale
    );
    assert_eq!(report.counters.frames_skipped, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A switch into a 3D workspace on the GPU (DW-26): the view shows a flat workspace of 300 cards
/// while the heavy room's World, installed in another workspace, takes its imports (no view shows
/// it, so it holds no GPU memory); then the view switches to it and its camera circles the room,
/// moved one step a period from this thread as the 3D camera's input moves it. The frames from the
/// switch to 4 s after it: how long after the switch the first 3D frame latched and was presented,
/// its compose CPU (build, record, submit) and GPU time; the late frames, the longest run of them;
/// the 3D worker's figures. A measurement (`--ignored`): lavapipe first, then the GPU with the hang
/// watcher.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_a_switch_into_a_3d_workspace() {
    use lince_stage::shell::placements::{Authority, Pose as RowPose};
    use lince_stage::shell::workspaces::WorkspacesCtl;
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    const MODEL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaad";
    const CLOUD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbe";
    let dir = std::env::temp_dir().join(format!("lince-world-gpu-switch-{}", std::process::id()));
    heavy_room_assets(&dir, MODEL, CLOUD);
    let assets = dir.clone();
    let orbit = heavy_room_orbit();
    let aspect = 1920.0 / 1080.0;
    let start = orbit.camera(0.0, 1.05, aspect);
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "switch".into(),
        width: 1920,
        height: 1080,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let flat = s.add_workspace();
        let view = s.add_view(0, flat);
        for n in 0..300u32 {
            let (x, y) = (
                (n % 20) as f64 * 160.0 - 1600.0,
                (n / 20) as f64 * 110.0 - 800.0,
            );
            s.add_item(
                flat,
                RowPose::flat(x, y),
                [70.0, 45.0, 0.0],
                0xFF40_6080 | (n & 0x3F),
                Authority::Authored,
            )
            .expect("card");
        }
        let room = s.add_workspace();
        let records = heavy_room(s, room, &assets, MODEL, CLOUD);
        let world = s.world_install(room, records);
        s.set_workspace_spatial(room, Some((world, start)));
        (view, room, world)
    });
    let (mut stage, _grants, (view, room, world)) = match started {
        Ok(s) => s,
        Err(e) => {
            eprintln!("skipped: no Vulkan device ({e})");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
    };
    let probe = |stage: &mut lince_stage::proof::device::DeviceStage| -> WorldProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_default()
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        let p = probe(&mut stage);
        if p.models == 2 && p.clouds == 1 && p.imports_pending == 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the room's imports landed: {p:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_secs(1));
    let before = probe(&mut stage);
    let t_switch = lince_wire::now_ns();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view,
        workspace: room,
    }));
    let t0 = std::time::Instant::now();
    let mut step = 0u32;
    while t0.elapsed() < Duration::from_secs(4) {
        step += 1;
        let next = Duration::from_nanos(16_666_667 * step as u64);
        if let Some(wait) = next.checked_sub(t0.elapsed()) {
            std::thread::sleep(wait);
        }
        let camera = orbit.camera(t0.elapsed().as_secs_f32(), 1.05, aspect);
        stage.send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
            view,
            camera,
        }));
    }
    let t_end = lince_wire::now_ns();
    let p = probe(&mut stage);
    let report = stage.stop().unwrap();
    let frames: Vec<_> = report.frames[0]
        .iter()
        .filter(|f| f.t_latch >= t_switch && f.t_latch < t_end)
        .collect();
    let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * 1e-6;
    match frames.first() {
        Some(f) => println!(
            "switch: the first 3D frame latched {:.1} ms after the switch and was presented {:.1} ms after it ({}); compose CPU {:.3} ms (build {:.3}, record {:.3}, submit {:.3}), GPU {:.2} ms (copies and world {:.2}, output {:.2}), {:.2} MB uploaded",
            ms(t_switch, f.t_latch),
            ms(t_switch, f.t_presented.max(f.t_flip)),
            if f.late { "late" } else { "on time" },
            f.cpu_ns as f64 * 1e-6,
            ms(f.t_latch, f.t_built),
            ms(f.t_built, f.t_recorded),
            ms(f.t_recorded, f.t_submitted),
            f.gpu_total_ns as f64 * 1e-6,
            f.gpu_ns[0] as f64 * 1e-6,
            f.gpu_ns[1] as f64 * 1e-6,
            f.n.upload_bytes as f64 / 1e6
        ),
        None => println!("switch: no frame after the switch"),
    }
    let late: Vec<_> = frames.iter().filter(|f| f.late).collect();
    let mut run = 0;
    let mut longest = 0;
    for f in &frames {
        run = if f.late { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let q = |mut v: Vec<f64>, x: f64| {
        v.sort_by(f64::total_cmp);
        v.get(((v.len() as f64 - 1.0) * x).round().max(0.0) as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let cpu: Vec<f64> = frames.iter().map(|f| f.cpu_ns as f64 * 1e-6).collect();
    let gpu: Vec<f64> = frames
        .iter()
        .map(|f| f.gpu_total_ns as f64 * 1e-6)
        .collect();
    println!(
        "switch: {} frames in the 4 s after it, {} late, longest run {}; compose CPU p50 {:.3} / p99 {:.3} / max {:.3} ms; GPU p50 {:.2} / p99 {:.2} / max {:.2} ms",
        frames.len(),
        late.len(),
        longest,
        q(cpu.clone(), 0.5),
        q(cpu.clone(), 0.99),
        q(cpu, 1.0),
        q(gpu.clone(), 0.5),
        q(gpu.clone(), 0.99),
        q(gpu, 1.0)
    );
    for f in frames.iter().filter(|f| f.late || f.cpu_ns > 4_000_000) {
        println!(
            "  {} at {:.3} s: compose CPU {:.3} ms (build {:.3}, record {:.3}, submit {:.3}), {:.2} MB uploaded, GPU {:.2} ms (copies and world {:.2}, output {:.2}), {:?}",
            if f.late { "late" } else { "heavy" },
            (f.t_latch - t_switch) as f64 * 1e-9,
            f.cpu_ns as f64 * 1e-6,
            ms(f.t_latch, f.t_built),
            ms(f.t_built, f.t_recorded),
            ms(f.t_recorded, f.t_submitted),
            f.n.upload_bytes as f64 / 1e6,
            f.gpu_total_ns as f64 * 1e-6,
            f.gpu_ns[0] as f64 * 1e-6,
            f.gpu_ns[1] as f64 * 1e-6,
            f.why
        );
    }
    let m = p.memory;
    println!(
        "  the 3D worker (DW-26): {} jobs, {:.1} MB, the longest {:.2} ms; outputs held back {} times, the longest wait {:.2} ms; {} made on the Stage thread, {} failed, {} stale; before the switch the World held {:.1} MB on the GPU, after {:.1} MB, {} tiles, {} growths",
        m.jobs,
        m.bytes as f64 / 1e6,
        m.longest_ns as f64 * 1e-6,
        m.deferred,
        m.waited_ns_max as f64 * 1e-6,
        m.fallbacks,
        m.failed,
        m.stale,
        before.gpu_bytes as f64 / 1e6,
        p.gpu_bytes as f64 / 1e6,
        p.tiles,
        p.grows
    );
    assert_eq!(report.counters.frames_skipped, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the effects have done (F5, DW-28).
fn effects_probe(
    stage: &mut lince_stage::proof::device::DeviceStage,
) -> lince_stage::stage::spatial::EffectsProbe {
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::WorldCtl;
    let (tx, rx) = std::sync::mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Effects { reply: tx }));
    rx.recv_timeout(Duration::from_secs(10))
        .expect("the Stage answers")
}

/// F5 (DW-28, `04c` C8): an effect on a card in a flat view. A program that never reads its time
/// draws one image over the card's box — `shade` at each pixel's centre — and the output rests; an
/// edit that reads its time keeps drawing images, each in a slice of its own after a frame or
/// alone, none past its 2 ms worst case. Lavapipe with validation and GPU-assisted validation
/// first, then the GPU under the hang watcher.
#[test]
fn an_effect_on_a_card_draws_its_image_and_rests_unless_it_moves() {
    use lince_stage::shell::placements::{Authority, Pose};
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{Cadence, WorldCtl};
    use std::sync::atomic::Ordering;
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "effect".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let still = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, uv.y, 0.25, 1.0);\n}\n";
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF80_8080,
                Authority::Authored,
            )
            .expect("card");
        s.set_camera(view, [0.0, 0.0], 1.0);
        let stats = s
            .show_effect(view, item, still, Cadence::EveryFrame, None)
            .expect("shown");
        (view, item, stats)
    });
    let (mut stage, _grants, (view, item, stats)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert!(
        stage.wait_until(Duration::from_secs(60), |_| stats
            .images
            .load(Ordering::Relaxed)
            >= 1),
        "the first image: {:?}",
        effects_probe(&mut stage)
    );
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest"
    );
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(
        near(centre, [128, 128, 64], 6),
        "shade at the card's centre: {centre:?}"
    );
    let left = px(&img, 150, H / 2);
    assert!(
        near(left, [13, 128, 64], 8),
        "uv.x small at its left: {left:?}"
    );
    let outside = px(&img, 100, H / 2);
    assert!(
        !near(outside, [13, 128, 64], 20),
        "nothing of it past the card: {outside:?}"
    );
    let before = effects_probe(&mut stage);
    std::thread::sleep(Duration::from_millis(500));
    let after = effects_probe(&mut stage);
    assert_eq!(
        stats.images.load(Ordering::Relaxed),
        1,
        "a still program draws once"
    );
    assert_eq!(
        after.after_frame + after.alone,
        before.after_frame + before.alone,
        "no slice at rest"
    );
    assert!(
        after.after_frame + after.alone >= 1 && !after.unavailable,
        "{after:?}"
    );
    let moving = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, 0.5 + 0.5 * sin(t * 6.0), 0.25, 1.0);\n}\n";
    stage.send(StageCtl::World(WorldCtl::EffectSource {
        view,
        item,
        source: moving.into(),
    }));
    assert!(
        stage.wait_until(Duration::from_secs(60), |_| stats
            .images
            .load(Ordering::Relaxed)
            >= 8),
        "images keep coming: {:?}",
        effects_probe(&mut stage)
    );
    let p = effects_probe(&mut stage);
    assert!(p.worst_ns_max <= 2_000_000 && p.gpu_ns_sum > 0, "{p:?}");
    assert_eq!(stats.animated.load(Ordering::Relaxed), 1);
    println!(
        "effect: {p:?}; images {}, slices {}, tiles {}",
        stats.images.load(Ordering::Relaxed),
        stats.slices.load(Ordering::Relaxed),
        stats.tiles.load(Ordering::Relaxed)
    );
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// F5's albedo mode (DW-31, `04c` C8): an effect shown as a world material is drawn into a ring a
/// world texture slot names, and the world pass samples it as the material's base colour — a box
/// whose unlit material is `shade(uv) = (uv.x, 0.25, 0.75)` shows that colour at its face's centre;
/// hidden again, the box shows its own colour. Lavapipe with validation first, then the GPU.
#[test]
fn an_albedo_effect_colours_a_world_material() {
    use lince_stage::stage::spatial::Cadence;
    use std::sync::atomic::Ordering;
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit = meshes.add_unit_box();
    let mat = world.add_material(Material {
        lit: false,
        colour: [1.0, 1.0, 1.0, 1.0],
        cast: false,
        ..Material::default()
    });
    let pose = Pose {
        pos: DVec3::new(0.0, -300.0, 200.0),
        rot: Quat::IDENTITY,
        scale: Vec3::new(120.0, 20.0, 120.0),
    };
    world.add(
        Object {
            kind: ObjectKind::RoomProxy,
            pose,
            mesh: unit,
            material: mat,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let cam = Camera::from_yaw_pitch(
        DVec3::new(0.0, 0.0, 200.0),
        0.0,
        0.0,
        1.05,
        0.5,
        W as f32 / H as f32,
    );
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(content);
    let outputs = vec![HeadlessOutput {
        name: "albedo".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let source = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, 0.25, 0.75, 1.0);\n}\n";
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let w = s.add_world(world, meshes);
        s.set_spatial(view, w, cam);
        (
            w,
            s.show_effect_on_material(w, mat, source, Cadence::Frozen, None),
        )
    });
    let (mut stage, _grants, (_w, stats)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let stats = stats.expect("shown");
    assert!(
        stage.wait_until(Duration::from_secs(60), |_| stats
            .images
            .load(Ordering::Relaxed)
            >= 1),
        "the first image: {:?}",
        effects_probe(&mut stage)
    );
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "comes to rest"
    );
    let img = stage.snapshot(0).unwrap();
    let centre = px(&img, W / 2, H / 2);
    assert!(
        near(centre, [128, 64, 191], 14),
        "the effect as the box's colour at its face's centre: {centre:?}"
    );
    let p = effects_probe(&mut stage);
    assert!(p.worst_ns_max <= 2_000_000, "{p:?}");
    println!("albedo: {p:?}");
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}
