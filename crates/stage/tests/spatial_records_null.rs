//! A spatial workspace's World built from its saved records on the null host (DW-9, the World's
//! W-67): the Program places the items with their pids and calls `world_install`; the cards get
//! their slabs from their rows, the lamp its light at its row, the model is imported on the worker
//! and lands, the hill's tiles are built on demand as a view looks at them, the colliders follow;
//! a moved row moves its light, a changed record changes only itself, and `world_remove` empties
//! the World. Also measures the install on the Stage thread and the import on the worker.

use lince_scene::{
    Content, InstanceSpec, LightSpec, Lighting, MaterialSpec, Pid, Spatial, TerrainEffectSpec,
    TerrainPreset,
};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
use lince_world::camera::Camera;
use lince_world::math::DVec3;
use lince_world::records::{RecordChange, WorkspaceRecords};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const ASSET: &str = "00112233445566778899aabbccddeeff";
const UP: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A one-triangle glTF with its buffer in a data URI (as the World crate's model tests).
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

fn assets_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lince-records-null-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(ASSET)).expect("asset folder");
    std::fs::write(dir.join(ASSET).join("source.gltf"), triangle_gltf()).expect("asset");
    dir
}

fn probe(stage: &mut StageHandle, world: usize) -> WorldProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Probe { world, reply: tx }));
    rx.recv_timeout(Duration::from_secs(5)).expect("probe")
}

fn wait(
    stage: &mut StageHandle,
    world: usize,
    what: &str,
    pred: impl Fn(&WorldProbe) -> bool,
) -> WorldProbe {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let p = probe(stage, world);
        if pred(&p) {
            return p;
        }
        assert!(Instant::now() < deadline, "{what}: {p:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hill() -> TerrainEffectSpec {
    TerrainEffectSpec {
        name: "hill".into(),
        enabled: true,
        preset: TerrainPreset::Hill,
        amplitude: 200.0,
        radii: [600.0, 600.0],
        rotation: 0.0,
        falloff: 3.0,
    }
}

#[test]
fn a_room_installs_from_its_records_and_follows_their_changes() {
    let dir = assets_dir();
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let assets = dir.clone();
    let (mut stage, _grants, (world, lamp, ws)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            for (n, x) in [(1u128, 0.0), (2, 400.0), (3, 800.0)] {
                let card = s
                    .add_item(
                        ws,
                        Pose {
                            pos: [x, 0.0, 20.0],
                            rot: UP,
                            scale: 1.0,
                        },
                        [140.0, 90.0, 10.0],
                        0xFFC0_4020,
                        Authority::Authored,
                    )
                    .expect("card");
                s.set_item_pid(card, Pid(n));
            }
            let lamp = s
                .add_item(
                    ws,
                    Pose {
                        pos: [100.0, 100.0, 300.0],
                        rot: UP,
                        scale: 1.0,
                    },
                    [10.0, 10.0, 5.0],
                    0,
                    Authority::Authored,
                )
                .expect("lamp");
            s.set_item_pid(lamp, Pid(20));
            let model = s
                .add_item(
                    ws,
                    Pose {
                        pos: [-500.0, 0.0, 0.0],
                        rot: UP,
                        scale: 1.0,
                    },
                    [50.0, 50.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("model");
            s.set_item_pid(model, Pid(40));
            let hill_row = s
                .add_item(
                    ws,
                    Pose::flat(0.0, -1200.0),
                    [32.0, 32.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("hill");
            s.set_item_pid(hill_row, Pid(30));
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: vec![MaterialSpec::new(Pid(10), Pid(1))],
                records: vec![
                    (
                        Pid(20),
                        Content::Light,
                        Spatial::Light(LightSpec {
                            shadow: Some(512),
                            ..LightSpec::default()
                        }),
                    ),
                    (
                        Pid(40),
                        Content::Model {
                            source: ASSET.into(),
                        },
                        Spatial::Instance(InstanceSpec::default()),
                    ),
                    (
                        Pid(30),
                        Content::Native {
                            kind: lince_scene::spatial::TERRAIN_KIND.into(),
                        },
                        Spatial::Terrain(hill()),
                    ),
                ],
                slab_materials: vec![(Pid(2), Pid(10))],
                assets,
            };
            let world = s.world_install(ws, records);
            s.set_spatial(
                view,
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 1500.0, 1800.0),
                    0.0,
                    -0.7,
                    1.05,
                    0.5,
                    16.0 / 9.0,
                ),
            );
            (world, lamp, ws)
        })
        .expect("stage");

    let p = probe(&mut stage, world);
    assert_eq!(
        p.slabs, 3,
        "a slab for each card, none for the lamp, the model or the hill"
    );
    assert_eq!(p.lights, vec![[100.0, 100.0, 300.0]]);
    assert!(
        p.materials >= 3,
        "the ground, the slabs' default, the workspace's material (and the model's, once it lands): {}",
        p.materials
    );
    println!(
        "install on the Stage thread: {:.3} ms",
        p.install_ns as f64 * 1e-6
    );
    assert!(
        p.install_ns < 50_000_000,
        "an install is not a stall: {} ns",
        p.install_ns
    );

    let t0 = Instant::now();
    let p = wait(&mut stage, world, "the model lands", |p| {
        p.models == 1 && p.imports_pending == 0
    });
    println!(
        "model imported and landed in {:.1} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let p2 = wait(&mut stage, world, "the hill's tiles", |p| p.tiles > 0);
    assert!(
        p.collider_boxes >= 3 || p2.collider_boxes >= 3,
        "the slabs collide"
    );
    let p = wait(&mut stage, world, "the model's BVH in the colliders", |p| {
        p.collider_meshes == 1 && p.colliders_version >= 1
    });
    assert_eq!(p.slabs, 3);
    let materials = p.materials;

    stage.send(StageCtl::Move {
        item: lamp,
        x: 200.0,
        y: 100.0,
    });
    wait(&mut stage, world, "the light follows its row", |p| {
        p.lights == vec![[200.0, 100.0, 300.0]]
    });

    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(RecordChange::Spatial {
            placement: Pid(40),
            content: Content::Model {
                source: ASSET.into(),
            },
            record: None,
        }),
    }));
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(RecordChange::Lighting(Lighting {
            ambient: [0.3, 0.3, 0.3],
            exposure_ev100: 6.0,
        })),
    }));
    let p = wait(
        &mut stage,
        world,
        "the model goes, the lighting changes",
        |p| p.models == 0 && p.ambient == [0.3, 0.3, 0.3],
    );
    assert_eq!(
        (p.slabs, p.lights.len(), p.materials),
        (3, 1, materials),
        "nothing else changed"
    );
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(RecordChange::Spatial {
            placement: Pid(20),
            content: Content::Light,
            record: None,
        }),
    }));
    wait(&mut stage, world, "the lamp's row becomes a card", |p| {
        p.lights.is_empty() && p.slabs == 4
    });

    stage.send(StageCtl::World(WorldCtl::Remove { workspace: ws }));
    let p = wait(&mut stage, world, "the World emptied", |p| p.slabs == 0);
    assert!(p.lights.is_empty());
    stage.stop().expect("stop");
    let _ = std::fs::remove_dir_all(dir);
}

/// A grid of `n × n` quads as a glTF with its buffer beside it (`source.bin`): 2 n² triangles.
fn grid_gltf(dir: &std::path::Path, n: u32) {
    let mut bin = Vec::new();
    for y in 0..=n {
        for x in 0..=n {
            let (fx, fy) = (x as f32 / n as f32, y as f32 / n as f32);
            let h = (fx * 9.0).sin() * (fy * 7.0).cos() * 0.05;
            for v in [fx, h, fy] {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let vbytes = bin.len();
    for y in 0..n {
        for x in 0..n {
            let i = y * (n + 1) + x;
            for v in [i, i + n + 1, i + 1, i + 1, i + n + 1, i + n + 2] {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let ibytes = bin.len() - vbytes;
    std::fs::write(dir.join("source.bin"), &bin).expect("bin");
    let verts = (n + 1) * (n + 1);
    let gltf = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
        "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
        "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.6,0.6,0.6,1.0]}}}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"count":{verts},"type":"VEC3","min":[0,-0.05,0],"max":[1,0.05,1]}},
                     {{"bufferView":1,"componentType":5125,"count":{},"type":"SCALAR"}}],
        "bufferViews":[{{"buffer":0,"byteLength":{vbytes}}},{{"buffer":0,"byteOffset":{vbytes},"byteLength":{ibytes}}}],
        "buffers":[{{"byteLength":{},"uri":"source.bin"}}]}}"#,
        n * n * 6,
        bin.len()
    );
    std::fs::write(dir.join("source.gltf"), gltf).expect("gltf");
}

/// A binary Gaussian PLY of `n` splats spread over a 40 m block (degree-0 colour).
fn cloud_ply(dir: &std::path::Path, n: usize) {
    let mut out =
        format!("ply\nformat binary_little_endian 1.0\nelement vertex {n}\n").into_bytes();
    for p in [
        "x", "y", "z", "rot_0", "rot_1", "rot_2", "rot_3", "scale_0", "scale_1", "scale_2",
        "opacity", "f_dc_0", "f_dc_1", "f_dc_2",
    ] {
        out.extend_from_slice(format!("property float {p}\n").as_bytes());
    }
    out.extend_from_slice(b"end_header\n");
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f32 / (1u64 << 53) as f32
    };
    for _ in 0..n {
        let v = [
            rnd() * 40.0 - 20.0,
            rnd() * 4.0,
            rnd() * 40.0 - 20.0,
            1.0,
            0.0,
            0.0,
            0.0,
            -3.0 + rnd(),
            -3.0 + rnd(),
            -3.0 + rnd(),
            1.5,
            rnd() - 0.5,
            rnd() - 0.5,
            rnd() - 0.5,
        ];
        for x in v {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    std::fs::write(dir.join("source.ply"), out).expect("ply");
}

/// What installing a room costs (the coordinator's ask, 26 November): the install on the Stage
/// thread, the spatial frames after it, and the imports on the worker. A release build with the
/// `measure` feature: `cargo test --release -p lince-stage --features measure --test
/// spatial_records_null -- --ignored --nocapture`.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_installing_a_room() {
    const MODEL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const CLOUD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let dir = std::env::temp_dir().join(format!("lince-records-room-{}", std::process::id()));
    for id in [MODEL, CLOUD] {
        std::fs::create_dir_all(dir.join(id)).expect("asset folder");
    }
    grid_gltf(&dir.join(MODEL), 221);
    cloud_ply(&dir.join(CLOUD), 300_000);
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let assets = dir.clone();
    let (mut stage, _grants, (world, ws)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let mut records = Vec::new();
            for n in 0..300u128 {
                let (x, y) = (
                    (n % 20) as f64 * 300.0 - 3000.0,
                    (n / 20) as f64 * 200.0 - 1500.0,
                );
                let card = s
                    .add_item(
                        ws,
                        Pose {
                            pos: [x, y, 15.0],
                            rot: UP,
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
                        Pose {
                            pos: [n as f64 * 700.0 - 2800.0, 0.0, 600.0],
                            rot: UP,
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
                        Pose::flat(x, -6000.0),
                        [32.0, 32.0, 0.0],
                        0,
                        Authority::Authored,
                    )
                    .expect("effect");
                s.set_item_pid(row, Pid(n));
                records.push((
                    Pid(n),
                    Content::Native {
                        kind: lince_scene::spatial::TERRAIN_KIND.into(),
                    },
                    Spatial::Terrain(TerrainEffectSpec {
                        radii: [2500.0, 2500.0],
                        ..hill()
                    }),
                ));
            }
            for (n, x) in [(300u128, -1500.0), (301, 1500.0)] {
                let row = s
                    .add_item(
                        ws,
                        Pose {
                            pos: [x, 2500.0, 0.0],
                            rot: UP,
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
                        source: MODEL.into(),
                    },
                    Spatial::Instance(InstanceSpec {
                        scale: 10.0,
                        budget: None,
                    }),
                ));
            }
            let cloud = s
                .add_item(
                    ws,
                    Pose {
                        pos: [0.0, -3500.0, 0.0],
                        rot: UP,
                        scale: 1.0,
                    },
                    [50.0, 50.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("cloud");
            s.set_item_pid(cloud, Pid(400));
            records.push((
                Pid(400),
                Content::Splat {
                    source: CLOUD.into(),
                },
                Spatial::Instance(InstanceSpec::default()),
            ));
            let materials = (0..16u128)
                .map(|n| MaterialSpec::new(Pid(500 + n), Pid(1)))
                .collect();
            let world = s.world_install(
                ws,
                WorkspaceRecords {
                    lighting: Lighting::default(),
                    materials,
                    records,
                    slab_materials: Vec::new(),
                    assets,
                },
            );
            s.set_spatial(
                view,
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 6000.0, 4000.0),
                    0.0,
                    -0.5,
                    1.05,
                    0.5,
                    16.0 / 9.0,
                ),
            );
            (world, ws)
        })
        .expect("stage");
    let t0 = Instant::now();
    wait(&mut stage, world, "the room whole", |p| {
        p.models == 2 && p.clouds == 1 && p.imports_pending == 0 && p.tiles > 0
    });
    let whole = t0.elapsed();
    let p = wait(&mut stage, world, "the colliders", |p| {
        p.collider_meshes == 2 && p.colliders_version >= 1
    });
    println!(
        "room: {} slabs, {} lights, {} materials, {} tiles, 2 models of 97,682 triangles, a 300,000-splat cloud\n  install on the Stage thread {:.3} ms; records frame last {:.3} ms, longest {:.3} ms\n  longest import on the worker {:.1} ms; the room whole {:.0} ms after install",
        p.slabs,
        p.lights.len(),
        p.materials,
        p.tiles,
        p.install_ns as f64 * 1e-6,
        p.frame_ns as f64 * 1e-6,
        p.frame_ns_max as f64 * 1e-6,
        p.longest_import_ns as f64 * 1e-6,
        whole.as_secs_f64() * 1e3
    );
    let t = Instant::now();
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(RecordChange::Spatial {
            placement: Pid(103),
            content: Content::Light,
            record: Some(Spatial::Light(LightSpec {
                intensity: 12_000.0,
                ..LightSpec::default()
            })),
        }),
    }));
    let p = probe(&mut stage, world);
    println!(
        "  a light's change round trip {:.3} ms ({} lights)",
        t.elapsed().as_secs_f64() * 1e3,
        p.lights.len()
    );
    println!(
        "  on the Stage thread, longest: colliders' build {:.3} ms, Dynamics' statics sync {:.3} ms, an import or tile landing {:.3} ms",
        p.colliders_ns_max as f64 * 1e-6,
        p.statics_ns_max as f64 * 1e-6,
        p.landing_ns_max as f64 * 1e-6
    );
    stage.stop().expect("stop");
    let _ = std::fs::remove_dir_all(dir);
}

/// The Program leaves 3D on a view to switch its workspace, and comes back: `set_flat` drops the
/// view's spatial state and keeps the World. (Since shell's DS-63 `set_view_workspace` leaves 3D
/// itself, the World and the camera kept, and shows a spatial workspace in 3D again.)
#[test]
fn a_spatial_view_goes_flat_switches_and_comes_back() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (stage, _grants, steps) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let other = s.add_workspace();
        let view = s.add_view(0, ws);
        let card = s
            .add_item(
                ws,
                Pose {
                    pos: [0.0, 0.0, 20.0],
                    rot: UP,
                    scale: 1.0,
                },
                [140.0, 90.0, 10.0],
                0xFFC0_4020,
                Authority::Authored,
            )
            .expect("card");
        s.set_item_pid(card, Pid(1));
        let world = s.world_install(ws, WorkspaceRecords::default());
        let camera = Camera::from_yaw_pitch(
            DVec3::new(0.0, 800.0, 600.0),
            0.0,
            -0.6,
            1.05,
            0.5,
            16.0 / 9.0,
        );
        s.set_spatial(view, world, camera);
        let mut steps = vec![
            s.is_spatial(view),
            s.spatial_camera(view) == Some(camera),
            s.set_view_workspace(view, other) && !s.is_spatial(view),
        ];
        s.set_flat(view);
        steps.extend([
            !s.is_spatial(view),
            s.spatial_camera(view).is_none(),
            s.set_view_workspace(view, other),
            s.set_view_workspace(view, ws),
        ]);
        s.set_spatial(view, world, camera);
        steps.extend([
            s.is_spatial(view),
            s.world_probe(world).is_some_and(|p| p.slabs == 1),
        ]);
        steps
    })
    .expect("stage");
    assert_eq!(
        steps,
        vec![true; 9],
        "spatial, its camera, switched away flat; flat, no camera, switched away and back; spatial again over the same World"
    );
    stage.stop().expect("stop");
}

/// DW-23: a records World's cloud shows in the flat views of its workspace at its placement's row
/// (C9.5's cached image), goes when the view shows another workspace and comes back with it, and
/// goes with its record.
#[test]
fn a_records_world_s_cloud_shows_in_its_flat_views() {
    const CLOUD: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let dir = std::env::temp_dir().join(format!("lince-records-flat-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(CLOUD)).expect("asset folder");
    cloud_ply(&dir.join(CLOUD), 5_000);
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let assets = dir.clone();
    let (mut stage, _grants, (world, ws, other, view, row)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let other = s.add_workspace();
            let view = s.add_view(0, ws);
            let item = s
                .add_item(
                    ws,
                    Pose {
                        pos: [300.0, 200.0, 0.0],
                        rot: UP,
                        scale: 1.0,
                    },
                    [1.0, 1.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("row");
            s.set_item_pid(item, Pid(2));
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: Vec::new(),
                records: vec![(
                    Pid(2),
                    Content::Splat {
                        source: CLOUD.into(),
                    },
                    Spatial::Instance(InstanceSpec::default()),
                )],
                slab_materials: Vec::new(),
                assets,
            };
            let world = s.world_install(ws, records);
            (world, ws, other, view, s.item_row(item).expect("its row"))
        })
        .expect("stage");
    let p = wait(
        &mut stage,
        world,
        "the cloud lands and shows in the flat view",
        |p| p.clouds == 1 && !p.flat_layers.is_empty(),
    );
    assert_eq!(
        p.flat_layers,
        vec![(view, 0, row)],
        "one layer, at the placement's row"
    );
    let switch = |stage: &mut StageHandle, to: u8| {
        stage.send(StageCtl::Workspaces(
            lince_stage::shell::workspaces::WorkspacesCtl::Show {
                view,
                workspace: to,
            },
        ))
    };
    switch(&mut stage, other);
    wait(
        &mut stage,
        world,
        "another workspace shown: the layer goes",
        |p| p.flat_layers.is_empty(),
    );
    switch(&mut stage, ws);
    wait(&mut stage, world, "back: the layer again", |p| {
        p.flat_layers == vec![(view, 0, row)]
    });
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(RecordChange::Spatial {
            placement: Pid(2),
            content: Content::Splat {
                source: CLOUD.into(),
            },
            record: None,
        }),
    }));
    wait(
        &mut stage,
        world,
        "the record cleared: the layer goes with the cloud",
        |p| p.clouds == 0 && p.flat_layers.is_empty(),
    );
    stage.stop().expect("stop");
    let _ = std::fs::remove_dir_all(dir);
}

/// DW-13 and the World's W-68: a cloud or a model whose record goes gives its memory back at once,
/// not with its World — the cloud's residency and its hold on the file, the model's meshes and
/// material rows, and the imported asset itself once nothing holds it.
#[test]
fn a_removed_cloud_and_model_give_their_memory_back() {
    const MODEL: &str = "cccccccccccccccccccccccccccccccc";
    const CLOUD: &str = "dddddddddddddddddddddddddddddddd";
    let dir = std::env::temp_dir().join(format!("lince-records-release-{}", std::process::id()));
    for id in [MODEL, CLOUD] {
        std::fs::create_dir_all(dir.join(id)).expect("asset folder");
    }
    grid_gltf(&dir.join(MODEL), 20);
    cloud_ply(&dir.join(CLOUD), 20_000);
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let assets = dir.clone();
    let (mut stage, _grants, (world, ws)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            for (n, x) in [(1u128, -400.0), (2, 400.0)] {
                let row = s
                    .add_item(
                        ws,
                        Pose {
                            pos: [x, 0.0, 0.0],
                            rot: UP,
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
                records: vec![
                    (
                        Pid(1),
                        Content::Model {
                            source: MODEL.into(),
                        },
                        Spatial::Instance(InstanceSpec::default()),
                    ),
                    (
                        Pid(2),
                        Content::Splat {
                            source: CLOUD.into(),
                        },
                        Spatial::Instance(InstanceSpec::default()),
                    ),
                ],
                slab_materials: Vec::new(),
                assets,
            };
            let world = s.world_install(ws, records);
            s.set_spatial(
                view,
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 0.0, 2000.0),
                    0.0,
                    -1.5,
                    1.05,
                    0.5,
                    16.0 / 9.0,
                ),
            );
            (world, ws)
        })
        .expect("stage");
    let both = wait(&mut stage, world, "the model and the cloud land", |p| {
        p.models == 1 && p.clouds == 1 && p.imports_pending == 0
    });
    assert_eq!(both.assets, 2, "{both:?}");
    let clear = |pid: u128, content: Content| {
        StageCtl::World(WorldCtl::Change {
            workspace: ws,
            change: Box::new(RecordChange::Spatial {
                placement: Pid(pid),
                content,
                record: None,
            }),
        })
    };
    stage.send(clear(
        2,
        Content::Splat {
            source: CLOUD.into(),
        },
    ));
    let p = wait(&mut stage, world, "the cloud released", |p| {
        p.clouds == 0 && p.assets == 1
    });
    assert!(p.asset_bytes < both.asset_bytes, "{both:?} → {p:?}");
    assert_eq!((p.models, p.splat_frames), (1, 0));
    stage.send(clear(
        1,
        Content::Model {
            source: MODEL.into(),
        },
    ));
    let p = wait(&mut stage, world, "the model released", |p| {
        p.models == 0 && p.assets == 0
    });
    assert_eq!(p.asset_bytes, 0);
    wait(&mut stage, world, "the model's collider gone", |p| {
        p.collider_meshes == 0
    });
    stage.stop().expect("stop");
    let _ = std::fs::remove_dir_all(dir);
}

/// The World's W-69 on the Stage: a terrain effect's change rebuilds only the tiles it reaches,
/// on the worker; the old tiles stay drawn until theirs land (the tile count never drops), and the
/// other effect's tiles are not touched.
#[test]
fn a_terrain_change_rebuilds_only_the_tiles_it_reaches() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let hill_at = |x: f64| TerrainEffectSpec {
        name: format!("hill {x}").into(),
        ..hill()
    };
    let (mut stage, _grants, (world, ws)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let mut records = Vec::new();
            for (n, x) in [(30u128, -2000.0), (31, 2000.0)] {
                let row = s
                    .add_item(
                        ws,
                        Pose::flat(x, 0.0),
                        [32.0, 32.0, 0.0],
                        0,
                        Authority::Authored,
                    )
                    .expect("hill");
                s.set_item_pid(row, Pid(n));
                records.push((
                    Pid(n),
                    Content::Native {
                        kind: lince_scene::spatial::TERRAIN_KIND.into(),
                    },
                    Spatial::Terrain(hill_at(x)),
                ));
            }
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: Vec::new(),
                records,
                slab_materials: Vec::new(),
                assets: PathBuf::from("/nonexistent"),
            };
            let world = s.world_install(ws, records);
            s.set_spatial(
                view,
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 0.0, 6000.0),
                    0.0,
                    -1.55,
                    1.05,
                    0.5,
                    16.0 / 9.0,
                ),
            );
            (world, ws)
        })
        .expect("stage");
    let per_hill = lince_world::terrain::Field {
        effects: vec![lince_world::records::effect(
            &hill_at(2000.0),
            [2000.0, 0.0],
        )],
    }
    .tiles()
    .len();
    let built = wait(&mut stage, world, "both hills' tiles", |p| {
        p.tiles == 2 * per_hill && p.tiles_stale == 0
    });
    assert_eq!(built.tiles_built as usize, built.tiles, "{built:?}");
    let higher = TerrainEffectSpec {
        amplitude: 400.0,
        ..hill_at(2000.0)
    };
    let change = RecordChange::Spatial {
        placement: Pid(31),
        content: Content::Native {
            kind: lince_scene::spatial::TERRAIN_KIND.into(),
        },
        record: Some(Spatial::Terrain(higher)),
    };
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(change),
    }));
    let deadline = Instant::now() + Duration::from_secs(60);
    let done = loop {
        let p = probe(&mut stage, world);
        assert_eq!(
            p.tiles, built.tiles,
            "a stale tile stays drawn until its rebuild lands: {p:?}"
        );
        if p.tiles_restaled > 0 && p.tiles_stale == 0 {
            break p;
        }
        assert!(Instant::now() < deadline, "the east hill rebuilt: {p:?}");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(
        done.tiles_restaled as usize, per_hill,
        "only the east hill's tiles: {done:?}"
    );
    assert_eq!(
        done.tiles_built as usize,
        built.tiles + per_hill,
        "each rebuilt once: {done:?}"
    );
    stage.stop().expect("stop");
}

/// DW-16: physics stands on every tile the field reaches, whatever the view looks at — heights
/// built on the worker, sent to Dynamics in place of the drawn tiles — and a field change rebuilds
/// the tiles it reaches and brings Dynamics to them even though no drawn tile changed.
#[test]
fn physics_stands_on_every_tile_the_field_reaches() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, (world, ws)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let row = s
                .add_item(
                    ws,
                    Pose::flat(0.0, -1200.0),
                    [32.0, 32.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("hill");
            s.set_item_pid(row, Pid(30));
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: Vec::new(),
                records: vec![(
                    Pid(30),
                    Content::Native {
                        kind: lince_scene::spatial::TERRAIN_KIND.into(),
                    },
                    Spatial::Terrain(hill()),
                )],
                slab_materials: Vec::new(),
                assets: PathBuf::from("/nonexistent"),
            };
            let world = s.world_install(ws, records);
            s.set_spatial(
                view,
                world,
                Camera::from_yaw_pitch(
                    DVec3::new(0.0, 3000.0, 600.0),
                    std::f32::consts::PI,
                    -0.3,
                    1.05,
                    0.5,
                    16.0 / 9.0,
                ),
            );
            (world, ws)
        })
        .expect("stage");
    let reach = lince_world::terrain::Field {
        effects: vec![lince_world::records::effect(&hill(), [0.0, -1200.0])],
    }
    .tiles()
    .len();
    wait(&mut stage, world, "physics' tiles", |p| {
        p.physics_tiles == reach && p.statics == reach && p.statics_version == p.colliders_version
    });
    let p = wait(&mut stage, world, "the drawn tiles released", |p| {
        p.tiles == 0 && p.statics_version == p.colliders_version
    });
    assert_eq!(
        (p.physics_tiles, p.statics),
        (reach, reach),
        "physics keeps every tile: {p:?}"
    );
    let higher = TerrainEffectSpec {
        amplitude: 450.0,
        ..hill()
    };
    let change = RecordChange::Spatial {
        placement: Pid(30),
        content: Content::Native {
            kind: lince_scene::spatial::TERRAIN_KIND.into(),
        },
        record: Some(Spatial::Terrain(higher)),
    };
    stage.send(StageCtl::World(WorldCtl::Change {
        workspace: ws,
        change: Box::new(change),
    }));
    let after = wait(&mut stage, world, "physics' tiles rebuilt", |q| {
        q.colliders_version > p.colliders_version
            && q.physics_stale == 0
            && q.statics_version == q.colliders_version
    });
    assert_eq!(
        (after.physics_tiles, after.statics, after.tiles),
        (reach, reach, 0),
        "{after:?}"
    );
    stage.stop().expect("stop");
}

/// What a records World does at rest with terrain behind its camera (the World's W-71): drawn tiles
/// built and colliders' versions over 30 s with nothing moving. `LINCE_STAGE_TILE_BOUNDS=loose`
/// gives the culling before W-71. A release build:
/// `cargo test --release --test spatial_records_null measure_tiles_at_rest -- --ignored --nocapture`.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_tiles_at_rest() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, world) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        let row = s
            .add_item(
                ws,
                Pose::flat(0.0, -1200.0),
                [32.0, 32.0, 0.0],
                0,
                Authority::Authored,
            )
            .expect("hill");
        s.set_item_pid(row, Pid(30));
        let records = WorkspaceRecords {
            lighting: Lighting::default(),
            materials: Vec::new(),
            records: vec![(
                Pid(30),
                Content::Native {
                    kind: lince_scene::spatial::TERRAIN_KIND.into(),
                },
                Spatial::Terrain(hill()),
            )],
            slab_materials: Vec::new(),
            assets: PathBuf::from("/nonexistent"),
        };
        let world = s.world_install(ws, records);
        s.set_spatial(
            view,
            world,
            Camera::from_yaw_pitch(
                DVec3::new(0.0, 3000.0, 600.0),
                std::f32::consts::PI,
                -0.3,
                1.05,
                0.5,
                16.0 / 9.0,
            ),
        );
        world
    })
    .expect("stage");
    std::thread::sleep(Duration::from_secs(3));
    let a = probe(&mut stage, world);
    std::thread::sleep(Duration::from_secs(30));
    let b = probe(&mut stage, world);
    println!(
        "at rest, terrain behind the camera ({}): over 30 s, {} drawn tiles built, {} colliders' versions; drawn tiles now {}, physics' {}",
        std::env::var("LINCE_STAGE_TILE_BOUNDS").unwrap_or_else(|_| "bounded".into()),
        b.tiles_built - a.tiles_built,
        b.colliders_version - a.colliders_version,
        b.tiles,
        b.physics_tiles
    );
    stage.stop().expect("stop");
}
