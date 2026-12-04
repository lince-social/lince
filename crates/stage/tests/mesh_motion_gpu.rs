//! `mesh-motion` (render's DR-117): a mesh effect that moves with the time drawn again by the GPU
//! through a headless Stage with the gate open — its picture in one of Content's image slots, and
//! its body in a records World, each moving from frame to frame with only its time changed, and
//! nothing drawn for a body the camera does not see.
//!
//! The gate is opened for the process (`LINCE_UNVALIDATED_GPU=1`) before anything reads it. Needs
//! a Vulkan device; without one each test reports that and passes. Lavapipe with validation and
//! GPU-assisted validation first, then the GPU, one test at a time.

use lince_scene::{Lighting, Pid};
use lince_stage::host::headless::{HeadlessHost, HeadlessOutput};
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::appearance::AppearanceSettings;
use lince_stage::stage::{Stage, StageConfig};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::{
    ChunkPatch, ContentEnds, ContentGrants, ItemId, ItemUpdate, PropPatch, Rect, ShellRequest,
    StyleId, Txn,
};
use lince_world::camera::Camera;
use lince_world::effect::mesh::gpu::{Target, recipe};
use lince_world::effect::mesh::{Inputs, Recipe, Shape, build};
use lince_world::math::DVec3;
use lince_world::records::WorkspaceRecords;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const W: u32 = 480;
const H: u32 = 270;
const PATIENCE: Duration = Duration::from_secs(60);
const BLUE: [u8; 3] = [32, 64, 200];

const PRELUDE: &[(&str, &str)] = &[
    (
        "struct ShaderInputs",
        "struct ShaderInputs { size: vec2<f32>, time: f32, delta: f32, mouse: vec4<f32>, quantity: f32, quantity_present: u32, task_state: u32, effect_strength: f32, motion_allowed: u32, progress: f32, progress_present: u32, padding: u32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32> };",
    ),
    (
        "struct MeshVertex",
        "struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
    ),
    (
        "struct MeshPoint",
        "struct MeshPoint { local_position: vec3<f32>, world_position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
    ),
];
/// The Showoff Square's deformation and colour (`driver/showoff.rs`): bands that move with the time.
const DEFORM: &str = "fn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { let amount = clamp(inputs.quantity * f32(inputs.quantity_present) * 0.02, -0.2, 0.2); let wave = 0.04 * sin(vertex.position.y * 12.0 + inputs.time * 2.0) * f32(inputs.motion_allowed); return MeshVertex(vertex.position + vertex.normal * (amount + wave), vertex.normal, vertex.uv); }";
const SHADE: &str = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { let bands = 0.5 + 0.5 * sin(point.local_position.y * 22.0 + inputs.time * f32(inputs.motion_allowed) * 4.0); let color = mix(vec3<f32>(0.08, 0.55, 0.9), vec3<f32>(0.7, 0.25, 0.95), bands); return vec4<f32>(color, 1.0); }";

fn gate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: set once, before any thread of the test reads the environment.
    ONCE.call_once(|| unsafe { std::env::set_var(lince_wire::unvalidated::ENV, "1") });
    assert!(lince_wire::unvalidated::on(), "the gate opens");
}

fn sphere() -> Recipe<'static> {
    Recipe {
        shape: Shape::Sphere,
        generate: None,
        deform: Some((DEFORM, 0.24)),
        shade: Some(SHADE),
        prelude: PRELUDE,
    }
}

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 8))
        .count()
}

fn dump(name: &str, img: &[u8]) {
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("mesh_motion_gpu_{name}.ppm")),
        ppm,
    );
}

struct Content {
    ends: ContentEnds,
    grants: ContentGrants,
    next: u32,
    turn: u64,
}

impl Content {
    fn chunk(&mut self, item: ItemId, prims: &[Prim], size: [f32; 2], flags: u32) -> ItemUpdate {
        self.grants
            .block
            .write(self.next, prims)
            .expect("room in the block");
        let range = ArenaRange {
            block: self.grants.block_index,
            first: self.next,
            count: prims.len() as u32,
        };
        self.next += prims.len() as u32;
        ItemUpdate {
            item,
            chunks: vec![ChunkPatch::Insert {
                at: 0,
                range,
                bounds: Rect::from_xywh(0.0, 0.0, size[0], size[1]),
                flags,
                glyph_uses: None,
            }],
            props: vec![PropPatch::Add {
                slot: slots::INNER,
                parent: NONE,
                xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                flags: 0,
                opacity: 1.0,
            }],
            size_serial: 1,
            ..Default::default()
        }
    }

    fn push(&mut self, items: Vec<ItemUpdate>, shell: Vec<ShellRequest>) {
        self.turn += 1;
        self.ends.txn_tx.send(Box::new(Txn {
            turn: self.turn,
            items,
            shell,
            ..Default::default()
        }));
        self.ends.txn_tx.flush();
    }
}

fn start<R: Send + 'static>(
    names: &[&str],
    setup: impl FnOnce(&mut Stage<HeadlessHost>) -> R + Send + 'static,
) -> Option<(DeviceStage, Content, R)> {
    gate();
    let (stage_ends, ends, dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(dynamics);
    let outputs = names
        .iter()
        .map(|n| HeadlessOutput {
            name: (*n).into(),
            width: W,
            height: H,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        })
        .collect();
    match spawn_headless(outputs, StageConfig::default(), stage_ends, setup) {
        Ok((stage, grants, r)) => Some((
            stage,
            Content {
                ends,
                grants,
                next: 0,
                turn: 0,
            },
            r,
        )),
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn stop(stage: DeviceStage) {
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

/// A picture's recipe for a box of `size` px, through the old preview's camera (from
/// `(1.4, 0.9, 1.7)` at five times the mesh's extent, a vertical field of view of 45°).
fn picture(size: [f32; 2]) -> String {
    let d = 5.0 * 0.74 / (1.4f32 * 1.4 + 0.81 + 1.7 * 1.7).sqrt();
    let fy = 1.0 / (std::f32::consts::PI / 8.0).tan();
    let inputs = Inputs {
        size,
        motion: true,
        ..Inputs::default()
    };
    recipe(
        &sphere(),
        &inputs,
        Target::Picture {
            eye: [1.4 * d, 0.9 * d, 1.7 * d],
            focal: [fy * size[1] / size[0], fy],
        },
    )
}

/// A moving mesh's picture in one of Content's image slots: drawn over the placeholder where the
/// mesh is (the placeholder shows around it), and drawn again with the time — two frames half a
/// second apart differ inside the slot and not outside it.
#[test]
fn a_moving_mesh_picture_shows_in_its_slot_and_moves() {
    let Some((mut stage, mut content, item)) = start(&["picture"], |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_camera(view, [0.0, 0.0], 1.0);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 0.0,
            ..AppearanceSettings::default()
        })
        .unwrap();
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 60.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let slot = slots::SURFACE + 3;
    let blue = premul_rgba8(BLUE[0], BLUE[1], BLUE[2], 255);
    let prims = [
        Prim::rect(
            Kind::Rect,
            [0.0, 0.0, 200.0, 120.0],
            blue,
            0,
            StyleId(0),
            slots::INNER,
            0,
        ),
        Prim::surface(
            Kind::Image,
            [40.0, 20.0, 120.0, 80.0],
            slot,
            0xFFFF_FFFF,
            0,
            slots::INNER,
            0,
        ),
    ];
    let upd = content.chunk(item, &prims, [200.0, 120.0], chunk_flags::HAS_IMAGE);
    let preview = ShellRequest::EffectPreview {
        slot,
        item,
        source: picture([120.0, 80.0]).into(),
        steps: 0,
        size: [120.0, 80.0],
        frozen: false,
        report: None,
    };
    content.push(vec![upd], vec![preview]);
    let (cx, cy) = (W / 2, H / 2);
    let deadline = Instant::now() + PATIENCE;
    let first = loop {
        std::thread::sleep(Duration::from_millis(100));
        let img = stage
            .snapshot(0)
            .expect("the headless host reads its image back");
        if !near(px(&img, cx, cy), BLUE, 3) || Instant::now() > deadline {
            break img;
        }
    };
    dump("picture_a", &first);
    let centre = px(&first, cx, cy);
    assert!(
        !near(centre, BLUE, 3) && centre[2] > 100,
        "the mesh in the slot: {centre:?}"
    );
    assert!(
        near(px(&first, cx - 55, cy), BLUE, 3),
        "clear beside the mesh: {:?}",
        px(&first, cx - 55, cy)
    );
    std::thread::sleep(Duration::from_millis(500));
    let second = stage.snapshot(0).expect("read back");
    dump("picture_b", &second);
    let moved = differing(&first, &second);
    assert!(
        moved > 50,
        "the picture moves with the time: {moved} pixels differ"
    );
    let outside = [(cx - 90, cy), (cx + 90, cy - 50), (cx, cy + 55)];
    assert!(
        outside
            .iter()
            .all(|&(x, y)| px(&first, x, y) == px(&second, x, y)),
        "outside the slot"
    );
    content.push(vec![], vec![ShellRequest::DropImage { slot }]);
    std::thread::sleep(Duration::from_millis(200));
    stop(stage);
}

/// A moving body in a records World: drawn again at a moving mesh's rate by the view that sees it
/// (two frames half a second apart differ, the stats count frames that drew it), and never for the
/// world whose camera looks away from its own body.
#[test]
fn a_moving_body_is_drawn_again_only_where_it_is_seen() {
    let dir = std::env::temp_dir().join(format!("lince-mesh-motion-gpu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some((mut stage, _content, (taken, worlds, stats))) = start(&["seen", "away"], move |s| {
        let towards = Camera::from_yaw_pitch(
            DVec3::new(0.0, -300.0, 30.0),
            std::f32::consts::PI,
            -0.05,
            1.0,
            0.5,
            W as f32 / H as f32,
        );
        let away = Camera::from_yaw_pitch(
            DVec3::new(0.0, -300.0, 30.0),
            0.0,
            -0.05,
            1.0,
            0.5,
            W as f32 / H as f32,
        );
        let inputs = Inputs {
            size: [120.0, 80.0],
            motion: true,
            ..Inputs::default()
        };
        let mut g = build(&sphere(), &inputs).expect("the sphere builds");
        g.motion = Some(Arc::from(recipe(&sphere(), &inputs, Target::Body)));
        let mut taken = true;
        let mut worlds = Vec::new();
        for (output, camera) in [(0usize, towards), (1, away)] {
            let ws = s.add_workspace();
            let view = s.add_view(output, ws);
            let card = s
                .add_item(
                    ws,
                    Pose {
                        pos: [0.0, 0.0, 40.0],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        scale: 1.0,
                    },
                    [120.0, 80.0, 40.0],
                    0xFFC0_4020,
                    Authority::Authored,
                )
                .unwrap();
            s.set_item_pid(card, Pid(1));
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: vec![],
                records: vec![],
                slab_materials: vec![],
                assets: dir.clone(),
            };
            let world = s.world_install(ws, records);
            s.set_spatial(view, world, camera);
            taken &= s.set_effect_mesh(ws, Pid(1), Some(&g));
            worlds.push(world);
        }
        (taken, worlds, s.mesh_motion_stats())
    }) else {
        return;
    };
    assert!(taken, "both meshes are taken");
    assert!(
        stage.wait_until(PATIENCE, |_| stats.ready.load(Ordering::Relaxed) >= 2
            || stats.failed.load(Ordering::Relaxed) > 0),
        "the bodies' pipelines"
    );
    assert_eq!(stats.failed.load(Ordering::Relaxed), 0, "no recipe failed");
    assert!(
        stage.wait_until(PATIENCE, |_| stats.frames.load(Ordering::Relaxed) >= 3),
        "frames draw the seen body again"
    );
    let first = stage.snapshot(0).expect("read back");
    dump("body_a", &first);
    let frames = stats.frames.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(500));
    let second = stage.snapshot(0).expect("read back");
    dump("body_b", &second);
    let later = stats.frames.load(Ordering::Relaxed);
    assert!(
        (frames + 2..=frames + 10).contains(&later),
        "about ten frames a second draw it again: {frames} then {later}"
    );
    let moved = differing(&first, &second);
    assert!(
        moved > 30,
        "the body moves with the time: {moved} pixels differ"
    );
    assert_eq!(
        stats.worlds.load(Ordering::Relaxed),
        1 << worlds[0].min(63),
        "only the seen world's body is drawn again (worlds {worlds:?})"
    );
    assert_eq!(
        stats.drawn.load(Ordering::Relaxed),
        stats.frames.load(Ordering::Relaxed),
        "one body a frame"
    );
    stop(stage);
}
