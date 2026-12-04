//! Picking in 3D (the 3D workstream's DW-19) on a Stage with no GPU: a press on a card's face
//! along the camera's ray focuses the card; a wall in front of it hides it (the press is the
//! background's: a look); a press on a model focuses its placement's item. Also measures a pick's
//! cost in H2 and through a dense room (`--ignored`, release, built with `--features measure`).

use lince_scene::{Content, InstanceSpec, Lighting, Pid, Spatial};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::spatial::{CameraProbe, WorldCtl, WorldProbe};
use lince_wire::{ItemId, button};
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::collide::{Colliders, Obb};
use lince_world::math::{DVec3, Quat, Vec3};
use lince_world::mesh::Meshes;
use lince_world::records::WorkspaceRecords;
use lince_world::world::World;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const ASSET: &str = "0123456789abcdef0123456789abcdef";

/// A card standing upright facing south (towards +y), as `[x, y, z, w]`.
fn south() -> [f32; 4] {
    let r = yaw_pitch_orient(0.0, 0.0);
    [r.x, r.y, r.z, r.w]
}

/// One output of 800 × 480; view 0 shows workspace C in 3D over a World of no objects whose
/// colliders are `colliders`, the camera at (0, 0, 150) looking north at a card standing at
/// (0, −600, 150) facing it.
fn start(colliders: Colliders) -> (StageHandle, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (stage, _grants, card) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let c = s.add_workspace();
        let v = s.add_view(0, c);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                c,
                Pose {
                    pos: [0.0, -600.0, 150.0],
                    rot: south(),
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
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 0.0, 150.0),
                    0.0,
                    0.0,
                    1.05,
                    0.5,
                    800.0 / 480.0,
                ),
            )),
        );
        card
    })
    .expect("stage");
    (stage, card)
}

fn focus(stage: &mut StageHandle, item: ItemId) -> Option<ItemId> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    rx.recv_timeout(PATIENCE)
        .expect("the Stage answers")
        .focus_item
}

fn camera_probe(stage: &mut StageHandle) -> CameraProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Camera {
        view: 0,
        reset: false,
        reply: tx,
    }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

fn press(stage: &mut StageHandle, pos: [f64; 2]) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
}

/// Waits until the view lists its faces (its first spatial frame).
fn first_frame(stage: &StageHandle) {
    assert!(
        stage.wait_until(PATIENCE, |s| s.frames[0]
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0),
        "a frame"
    );
}

#[test]
fn a_press_on_a_face_focuses_its_card_and_a_wall_in_front_hides_it() {
    let (mut stage, card) = start(Colliders::default());
    first_frame(&stage);
    press(&mut stage, [400.0, 240.0]);
    let deadline = Instant::now() + PATIENCE;
    while focus(&mut stage, card) != Some(card) {
        assert!(Instant::now() < deadline, "the press focused the card");
        std::thread::sleep(Duration::from_millis(2));
    }
    let p = camera_probe(&mut stage);
    assert!(p.picks > 0, "picks counted: {p:?}");
    #[cfg(feature = "measure")]
    assert!(p.pick_ns_max > 0, "picks measured: {p:?}");
    stage.stop().expect("clean stop");

    let mut wall = Colliders::default();
    wall.add_box(Obb {
        centre: DVec3::new(0.0, -300.0, 150.0),
        rot: Quat::IDENTITY,
        half: Vec3::new(500.0, 10.0, 500.0),
    });
    wall.version = 1;
    let (mut stage, card) = start(wall);
    first_frame(&stage);
    press(&mut stage, [400.0, 240.0]);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(focus(&mut stage, card), None, "the wall hides the card");
    assert!(camera_probe(&mut stage).picks > 0);
    stage.stop().expect("clean stop");
}

/// A one-triangle glTF (double-sided), its buffer in a data URI.
fn triangle_gltf() -> Vec<u8> {
    let mut bin = Vec::new();
    for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&v.to_le_bytes());
    }
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut enc = String::new();
    for c in bin.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            enc.push(if k <= c.len() {
                T[((n >> (18 - 6 * k)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
        "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.2,0.4,0.6,1.0]}},"doubleSided":true}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],
        "bufferViews":[{{"buffer":0,"byteLength":36}}],
        "buffers":[{{"byteLength":36,"uri":"data:application/octet-stream;base64,{enc}"}}]}}"#
    )
    .into_bytes()
}

fn world_probe(stage: &mut StageHandle, world: usize) -> WorldProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
    rx.recv_timeout(PATIENCE).expect("probe")
}

#[test]
fn a_press_on_a_model_focuses_its_placement() {
    let dir: PathBuf = std::env::temp_dir().join(format!("lince-pick-null-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(ASSET)).expect("asset folder");
    std::fs::write(dir.join(ASSET).join("source.gltf"), triangle_gltf()).expect("asset");
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let assets = dir.clone();
    let (mut stage, _grants, (world, item)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let item = s
                .add_item(
                    ws,
                    Pose {
                        pos: [0.0, -600.0, 0.0],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        scale: 1.0,
                    },
                    [50.0, 50.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("model");
            s.set_item_pid(item, Pid(77));
            let records = vec![(
                Pid(77),
                Content::Model {
                    source: ASSET.into(),
                },
                Spatial::Instance(InstanceSpec::default()),
            )];
            let world = s.world_install(
                ws,
                WorkspaceRecords {
                    lighting: Lighting::default(),
                    materials: Vec::new(),
                    records,
                    slab_materials: Vec::new(),
                    assets,
                },
            );
            s.set_spatial(
                view,
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(30.0, 0.0, 30.0),
                    0.0,
                    0.0,
                    1.05,
                    0.5,
                    800.0 / 480.0,
                ),
            );
            (world, item)
        })
        .expect("stage");
    let deadline = Instant::now() + PATIENCE;
    while world_probe(&mut stage, world).collider_meshes != 1 {
        assert!(Instant::now() < deadline, "the model landed and collides");
        std::thread::sleep(Duration::from_millis(5));
    }
    press(&mut stage, [400.0, 240.0]);
    let deadline = Instant::now() + PATIENCE;
    while focus(&mut stage, item) != Some(item) {
        assert!(
            Instant::now() < deadline,
            "the press focused the model's placement"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
    let _ = std::fs::remove_dir_all(dir);
}

/// What a pick costs: in H2 (its 30 faces, 36 boxes, 3 models and terrain), along the fly path, and
/// through a dense room of 1,000 cards with slabs, all in view: each pointer motion is a hover pick,
/// paced 3 ms apart (motions queued together make one hit test). Release, with `measure`:
/// `cargo test --release -p lince-stage --features measure --test spatial_pick_null -- --ignored
/// --nocapture`.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_picking() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, path) = spawn_null(NullStageConfig::default(), ends, |s| {
        let b = lince_stage::proof::h2::build(s, 0, &lince_world::fixture::H2Options::small());
        b.path
    })
    .expect("stage");
    first_frame(&stage);
    let mut rng = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f64 / (1u64 << 53) as f64
    };
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Camera {
        view: 0,
        reset: true,
        reply: tx,
    }));
    let before = rx.recv_timeout(PATIENCE).expect("probe").picks;
    for k in 0..20 {
        let cam = path.camera(k as f32 * 3.0, lince_stage::proof::h2::FOV_Y, 800.0 / 480.0);
        stage.send(StageCtl::Workspaces(
            lince_stage::shell::workspaces::WorkspacesCtl::SpatialCamera {
                view: 0,
                camera: cam,
            },
        ));
        std::thread::sleep(Duration::from_millis(20));
        for _ in 0..20 {
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [next() * 800.0, next() * 480.0],
                kind: PointerCtl::Motion,
            });
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    let p = camera_probe(&mut stage);
    println!(
        "H2: {} picks, mean {:.2} µs, longest {:.2} µs",
        p.picks - before.min(p.picks),
        p.pick_ns_mean as f64 * 1e-3,
        p.pick_ns_max as f64 * 1e-3
    );
    stage.stop().expect("clean stop");

    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, world) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        for n in 0..1000u32 {
            let (i, j, k) = (n % 10, (n / 10) % 10, n / 100);
            let pos = [
                i as f64 * 220.0 - 990.0,
                -(k as f64) * 300.0,
                j as f64 * 130.0 + 100.0,
            ];
            s.add_item(
                ws,
                Pose {
                    pos,
                    rot: south(),
                    scale: 1.0,
                },
                [100.0, 50.0, 10.0],
                0xFF80_6040,
                Authority::Authored,
            )
            .expect("card");
        }
        let world = s.world_install(ws, WorkspaceRecords::default());
        s.set_spatial(
            view,
            world,
            Camera::from_yaw_pitch(
                DVec3::new(0.0, 1500.0, 700.0),
                0.0,
                -0.1,
                1.05,
                0.5,
                800.0 / 480.0,
            ),
        );
        world
    })
    .expect("stage");
    let deadline = Instant::now() + PATIENCE;
    while world_probe(&mut stage, world).collider_boxes < 1000 {
        assert!(Instant::now() < deadline, "the slabs collide");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Camera {
        view: 0,
        reset: true,
        reply: tx,
    }));
    let _ = rx.recv_timeout(PATIENCE);
    for _ in 0..400 {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [next() * 800.0, next() * 480.0],
            kind: PointerCtl::Motion,
        });
        std::thread::sleep(Duration::from_millis(3));
    }
    std::thread::sleep(Duration::from_millis(300));
    let p = camera_probe(&mut stage);
    let faces = stage.probe(0).map_or(0, |v| v.visible.len());
    println!(
        "dense room (1,000 cards with slabs, {faces} faces in view): {} picks, mean {:.2} µs, longest {:.2} µs",
        p.picks,
        p.pick_ns_mean as f64 * 1e-3,
        p.pick_ns_max as f64 * 1e-3
    );
    stage.stop().expect("clean stop");
}
