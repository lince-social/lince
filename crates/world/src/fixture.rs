//! The H2 fixture (`04d` §2): a seeded, procedural scene with no downloads, and the scripted
//! fly-through the H2 run uses.
//!
//! A room of six proxies (floor, three walls, a south wall split by a doorway), 30 items as slabs
//! standing along the walls and in rows, three models totalling 300,000 triangles (a statue, a
//! torus knot, a rock — imported through the same path as glTF, so each has its detail chain), 25
//! terrain tiles of hills east of the room, two shadowed lights at 1,024 px (a sun and a lamp in
//! the room), and a cloud of 1.5 million splats — a grove on rolling ground beyond the hills —
//! built into the same octree file as an imported cloud, with view-dependent colour of degree 3
//! (as scanned clouds have).

use crate::collide::Colliders;
use crate::gpu::Vertex;
use crate::math::{DVec3, Quat, Rng, Vec3, oct_encode, pack_rgba8};
use crate::mesh::{Meshes, smooth_normals};
use crate::model::{Instance, ModelAsset};
use crate::splat::build::{BuildOptions, build};
use crate::splat::format::SplatCloud;
use crate::splat::{Gaussian, SH_REST, ShCoeffs};
use crate::terrain::{Effect, Field, Preset, Terrain, build_tile};
use crate::world::{
    Light, LightKind, Material, Object, ObjectId, ObjectKind, Pattern, Pose, World,
};

/// What to build.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct H2Options {
    pub seed: u64,
    /// Splats in the cloud (`04d` §2: 1.5 million).
    pub splats: usize,
    /// Triangles of the three models together (`04d` §2: 300,000).
    pub model_triangles: u32,
    /// Spherical-harmonic degree of the cloud's colour, 0–3.
    pub sh_degree: u8,
}

impl Default for H2Options {
    fn default() -> H2Options {
        H2Options {
            seed: 0x4832,
            splats: 1_500_000,
            model_triangles: 300_000,
            sh_degree: 3,
        }
    }
}

impl H2Options {
    /// A small scene with the same parts, for tests.
    pub fn small() -> H2Options {
        H2Options {
            seed: 0x4832,
            splats: 40_000,
            model_triangles: 9_000,
            sh_degree: 1,
        }
    }
}

/// The built scene.
pub struct H2Scene {
    pub world: World,
    pub meshes: Meshes,
    pub terrain: Terrain,
    pub cloud: SplatCloud,
    pub cloud_pose: Pose,
    /// The cloud's frame in the object table (`SplatChunkGpu::object`).
    pub cloud_object: ObjectId,
    pub models: Vec<(ModelAsset, Instance)>,
    pub proxies: Vec<ObjectId>,
    pub slabs: Vec<ObjectId>,
    pub colliders: Colliders,
    pub path: FlyPath,
}

impl std::fmt::Debug for H2Scene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H2Scene")
            .field("objects", &self.world.len())
            .field("splats", &self.cloud.header.n_splats)
            .field(
                "model_triangles",
                &self.models.iter().map(|m| m.0.triangles).sum::<u32>(),
            )
            .field("terrain_tiles", &self.terrain.resident())
            .finish()
    }
}

/// Where the cloud sits: beyond the hills, east of the room.
pub const CLOUD_CENTRE: DVec3 = DVec3::new(6000.0, 200.0, 0.0);
/// The terrain block: 5 × 5 tiles from this tile key.
pub const TERRAIN_FIRST_TILE: (i32, i32) = (2, -2);

/// Builds the H2 scene. Deterministic for a seed.
pub fn h2(opts: &H2Options) -> H2Scene {
    let mut rng = Rng::new(opts.seed);
    let mut world = World::new();
    let mut meshes = Meshes::default();
    let unit_box = meshes.add_unit_box();
    world.set_material(
        world.ground_material,
        Material {
            lit: true,
            colour: [0.32, 0.36, 0.30, 1.0],
            roughness: 0.9,
            pattern: Pattern::Ground {
                spacing: 32.0,
                thickness_px: 1.0,
                reach: 1.0,
            },
            pattern_colour: [0.45, 0.5, 0.44, 1.0],
            ..Material::ground()
        },
    );
    world.ambient = [0.14, 0.15, 0.17];
    let floor_mat = world.add_material(Material {
        pattern: Pattern::Grain,
        pattern_colour: [0.35, 0.25, 0.18, 1.0],
        repeat: [2.0, 2.0],
        ..Material::lit([0.55, 0.42, 0.30], 0.7)
    });
    let wall_mat = world.add_material(Material::lit([0.78, 0.77, 0.74], 0.85));
    let mut proxies = Vec::new();
    let add_box = |world: &mut World,
                   meshes: &Meshes,
                   centre: DVec3,
                   size: Vec3,
                   material: u16,
                   kind: ObjectKind| {
        world.add(
            Object {
                kind,
                pose: Pose {
                    pos: centre,
                    rot: Quat::IDENTITY,
                    scale: size,
                },
                mesh: unit_box,
                material,
                tint: u32::MAX,
                flags: 0,
                hidden: false,
            },
            meshes,
        )
    };
    let (rw, rd, rh, t) = (1600.0, 1200.0, 400.0, 20.0);
    proxies.push(add_box(
        &mut world,
        &meshes,
        DVec3::new(0.0, 0.0, -t * 0.5),
        Vec3::new(rw as f32, rd as f32, t as f32),
        floor_mat,
        ObjectKind::RoomProxy,
    ));
    proxies.push(add_box(
        &mut world,
        &meshes,
        DVec3::new(0.0, -rd * 0.5, rh * 0.5),
        Vec3::new(rw as f32, t as f32, rh as f32),
        wall_mat,
        ObjectKind::RoomProxy,
    ));
    proxies.push(add_box(
        &mut world,
        &meshes,
        DVec3::new(rw * 0.5, 0.0, rh * 0.5),
        Vec3::new(t as f32, rd as f32, rh as f32),
        wall_mat,
        ObjectKind::RoomProxy,
    ));
    proxies.push(add_box(
        &mut world,
        &meshes,
        DVec3::new(-rw * 0.5, 0.0, rh * 0.5),
        Vec3::new(t as f32, rd as f32, rh as f32),
        wall_mat,
        ObjectKind::RoomProxy,
    ));
    let door = 300.0;
    let side = (rw - door) * 0.5;
    proxies.push(add_box(
        &mut world,
        &meshes,
        DVec3::new(-(door * 0.5 + side * 0.5), rd * 0.5, rh * 0.5),
        Vec3::new(side as f32, t as f32, rh as f32),
        wall_mat,
        ObjectKind::RoomProxy,
    ));
    proxies.push(add_box(
        &mut world,
        &meshes,
        DVec3::new(door * 0.5 + side * 0.5, rd * 0.5, rh * 0.5),
        Vec3::new(side as f32, t as f32, rh as f32),
        wall_mat,
        ObjectKind::RoomProxy,
    ));
    let slab_mat = world.add_material(Material::lit([1.0, 1.0, 1.0], 0.6));
    let palette = [
        0x2A2A_2EFFu32,
        0x3B5BA5FF,
        0xC8553DFF,
        0x588157FF,
        0xE9C46AFF,
        0x6D597AFF,
        0x2A9D8FFF,
        0xF4A261FF,
    ];
    let mut slabs = Vec::new();
    let (w, h, depth) = (280.0f32, 180.0f32, 8.0f32);
    let place_card =
        |world: &mut World, meshes: &Meshes, face_centre: DVec3, facing: Vec3, rng: &mut Rng| {
            let out = facing.normalize_or_zero();
            let right = Vec3::new(-out.y, out.x, 0.0) * -1.0;
            let down = -Vec3::Z;
            let rot = Quat::from_basis(right, down, right.cross(down));
            debug_assert!((rot.rotate(Vec3::Z) - out).length() < 1e-4);
            let pos = face_centre - (out * (depth * 0.5)).as_dvec3();
            let tint = palette[rng.below(palette.len() as u32) as usize];
            world.add(
                Object {
                    kind: ObjectKind::Slab,
                    pose: Pose {
                        pos,
                        rot,
                        scale: Vec3::new(w, h, depth),
                    },
                    mesh: unit_box,
                    material: slab_mat,
                    tint: tint.swap_bytes(),
                    flags: 0,
                    hidden: false,
                },
                meshes,
            )
        };
    for k in 0..6 {
        let x = -625.0 + k as f64 * 250.0;
        slabs.push(place_card(
            &mut world,
            &meshes,
            DVec3::new(x, -rd * 0.5 + t * 0.5 + 1.0, 200.0),
            Vec3::Y,
            &mut rng,
        ));
    }
    for k in 0..4 {
        let y = -420.0 + k as f64 * 280.0;
        slabs.push(place_card(
            &mut world,
            &meshes,
            DVec3::new(rw * 0.5 - t * 0.5 - 1.0, y, 200.0),
            -Vec3::X,
            &mut rng,
        ));
        slabs.push(place_card(
            &mut world,
            &meshes,
            DVec3::new(-rw * 0.5 + t * 0.5 + 1.0, y, 200.0),
            Vec3::X,
            &mut rng,
        ));
    }
    for k in 0..4 {
        let x = if k < 2 {
            -550.0 + k as f64 * 260.0
        } else {
            290.0 + (k - 2) as f64 * 260.0
        };
        slabs.push(place_card(
            &mut world,
            &meshes,
            DVec3::new(x, rd * 0.5 - t * 0.5 - 1.0, 200.0),
            -Vec3::Y,
            &mut rng,
        ));
    }
    for row in 0..2 {
        for k in 0..6 {
            let x = [-1000.0, -700.0, -400.0, 400.0, 700.0, 1000.0][k];
            let pos = DVec3::new(x, rd * 0.5 + 500.0 + row as f64 * 400.0, 95.0);
            slabs.push(place_card(
                &mut world,
                &meshes,
                pos,
                Vec3::new(rng.range(-0.3, 0.3), -1.0, 0.0),
                &mut rng,
            ));
        }
    }
    let budget = opts.model_triangles.max(600);
    let shares = [0.4f32, 0.33, 0.27];
    let statue = statue_mesh((budget as f32 * shares[0]) as u32, &mut rng);
    let knot = knot_mesh((budget as f32 * shares[1]) as u32);
    let rock = rock_mesh((budget as f32 * shares[2]) as u32, &mut rng);
    let mut models = Vec::new();
    for (parts, material, pose) in [
        (
            statue,
            Material {
                metallic: 0.6,
                ..Material::lit([0.75, 0.72, 0.68], 0.35)
            },
            Pose::at(DVec3::new(0.0, 0.0, 0.0)),
        ),
        (
            knot,
            Material {
                metallic: 0.9,
                ..Material::lit([0.83, 0.68, 0.35], 0.25)
            },
            Pose::at(DVec3::new(600.0, 2300.0, 200.0)),
        ),
        (
            rock,
            Material::lit([0.5, 0.48, 0.45], 0.95),
            Pose::at(DVec3::new(2300.0, -200.0, 0.0)),
        ),
    ] {
        let asset = ModelAsset::from_parts(vec![(parts.0, parts.1, 0)], vec![material]);
        let inst = asset.instantiate(&mut world, &mut meshes, pose);
        models.push((asset, inst));
    }
    let (tx, ty) = TERRAIN_FIRST_TILE;
    let block = 5.0 * crate::terrain::TILE_SIZE;
    let centre = [
        tx as f64 * crate::terrain::TILE_SIZE + block * 0.5,
        ty as f64 * crate::terrain::TILE_SIZE + block * 0.5,
    ];
    let field = Field {
        effects: vec![
            Effect {
                falloff: 2.5,
                ..Effect::preset(
                    Preset::Hill,
                    centre,
                    320.0,
                    [block * 0.5 - 1.0, block * 0.5 - 1.0],
                )
            },
            Effect {
                rotation: 0.6,
                ..Effect::preset(
                    Preset::Ring,
                    [centre[0] - 200.0, centre[1] + 150.0],
                    120.0,
                    [900.0, 700.0],
                )
            },
            Effect::preset(
                Preset::Valley,
                [centre[0] + 500.0, centre[1] - 450.0],
                160.0,
                [450.0, 450.0],
            ),
        ],
    };
    let mut terrain = Terrain::new(field.clone(), world.ground_material);
    for key in field.tiles() {
        let tile = build_tile(&field, key);
        terrain.insert(tile, &mut world, &mut meshes, 0.0);
    }
    let rock_z = terrain.height(2300.0, -200.0);
    if let Some(&obj) = models[2].1.objects.first()
        && let Some(o) = world.get(obj).copied()
    {
        world.set_pose(
            obj,
            Pose {
                pos: DVec3::new(2300.0, -200.0, rock_z),
                ..o.pose
            },
            &meshes,
        );
    }
    let mut sun = Light::directional(Vec3::new(0.45, 0.25, -0.86), [1.0, 0.96, 0.9], 150.0);
    sun.shadow = Some(1024);
    world.set_light(0, Some(sun));
    let mut lamp = Light::point(
        DVec3::new(0.0, 0.0, 360.0),
        [1.0, 0.85, 0.7],
        8000.0,
        1600.0,
    );
    lamp.shadow = Some(1024);
    world.set_light(1, Some(lamp));
    world.set_light(
        2,
        Some(Light {
            kind: LightKind::Point,
            ..Light::point(
                DVec3::new(4500.0, 800.0, 300.0),
                [0.6, 0.7, 1.0],
                20000.0,
                3000.0,
            )
        }),
    );
    let gaussians = grove(opts.splats, opts.sh_degree, &mut rng);
    let cloud = SplatCloud::from_bytes(&build(gaussians, &BuildOptions::default()))
        .unwrap_or_else(|e| panic!("the fixture's cloud: {e}"));
    let cloud_pose = Pose::at(CLOUD_CENTRE);
    let cloud_object = world.add(
        Object {
            kind: ObjectKind::Splats,
            pose: cloud_pose,
            mesh: crate::mesh::MeshId::NONE,
            material: 0,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        },
        &meshes,
    );
    let mut colliders = Colliders::from_world(&world, &meshes, Some(field));
    for (asset, inst) in &models {
        if let Some(&obj) = inst.objects.first()
            && let Some(o) = world.get(obj)
        {
            colliders.add_mesh(asset.collider.clone(), o.pose);
        }
    }
    H2Scene {
        world,
        meshes,
        terrain,
        cloud,
        cloud_pose,
        cloud_object,
        models,
        proxies,
        slabs,
        colliders,
        path: FlyPath::h2(),
    }
}

fn finish(
    positions: Vec<Vec3>,
    mut indices: Vec<u32>,
    outward: impl Fn(Vec3) -> Vec3,
    colour: impl Fn(Vec3, Vec3) -> [f32; 4],
) -> (Vec<Vertex>, Vec<u32>) {
    for t in indices.as_chunks_mut::<3>().0 {
        let (a, b, c) = (
            positions[t[0] as usize],
            positions[t[1] as usize],
            positions[t[2] as usize],
        );
        let n = (b - a).cross(c - a);
        let m = (a + b + c) * (1.0 / 3.0);
        if n.dot(outward(m)) < 0.0 {
            t.swap(1, 2);
        }
    }
    let normals = smooth_normals(&positions, &indices);
    let vertices = positions
        .iter()
        .zip(&normals)
        .enumerate()
        .map(|(i, (p, n))| Vertex {
            pos: p.to_array(),
            normal: oct_encode(*n),
            uv: [(i % 97) as f32 / 97.0, (i / 97 % 97) as f32 / 97.0],
            colour: pack_rgba8(colour(*p, *n)),
        })
        .collect();
    (vertices, indices)
}

/// A closed surface over (θ, φ) with one vertex per pole, about `triangles` triangles.
fn closed_surface(triangles: u32, f: impl Fn(f32, f32) -> Vec3) -> (Vec<Vec3>, Vec<u32>) {
    let rings = ((triangles as f32 / 4.0).sqrt().round() as u32).max(4);
    let segments = (triangles / (2 * rings)).max(6);
    let mut p = vec![f(0.0, 0.0)];
    for i in 1..rings {
        let th = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..segments {
            p.push(f(th, std::f32::consts::TAU * j as f32 / segments as f32));
        }
    }
    p.push(f(std::f32::consts::PI, 0.0));
    let south = p.len() as u32 - 1;
    let ring = |i: u32, j: u32| 1 + (i - 1) * segments + j % segments;
    let mut idx = Vec::with_capacity((2 * rings * segments * 3) as usize);
    for j in 0..segments {
        idx.extend_from_slice(&[0, ring(1, j), ring(1, j + 1)]);
        idx.extend_from_slice(&[south, ring(rings - 1, j + 1), ring(rings - 1, j)]);
    }
    for i in 1..rings - 1 {
        for j in 0..segments {
            let (a, b, c, d) = (
                ring(i, j),
                ring(i, j + 1),
                ring(i + 1, j + 1),
                ring(i + 1, j),
            );
            idx.extend_from_slice(&[a, d, c, a, c, b]);
        }
    }
    (p, idx)
}

fn statue_mesh(triangles: u32, rng: &mut Rng) -> (Vec<Vertex>, Vec<u32>) {
    let (k1, k2) = (rng.range(4.0, 6.0), rng.range(2.0, 4.0));
    let (p, idx) = closed_surface(triangles, |th, ph| {
        let r = 70.0
            * (1.0
                + 0.18 * (k1 * th).sin() * (k2 * ph).cos()
                + 0.06 * (13.0 * th + 7.0 * ph).sin());
        let waist = 1.0 - 0.35 * (th * 2.0).sin().powi(8);
        Vec3::new(
            r * waist * th.sin() * ph.cos(),
            r * waist * th.sin() * ph.sin(),
            120.0 + 115.0 * -th.cos(),
        )
    });
    finish(
        p,
        idx,
        |m| Vec3::new(m.x, m.y, m.z - 120.0),
        |pos, _| {
            let s = 0.75 + 0.1 * (pos.z * 0.05).sin();
            [s, s * 0.97, s * 0.92, 1.0]
        },
    )
}

fn rock_mesh(triangles: u32, rng: &mut Rng) -> (Vec<Vertex>, Vec<u32>) {
    let phases: Vec<f32> = (0..6)
        .map(|_| rng.range(0.0, std::f32::consts::TAU))
        .collect();
    let (p, idx) = closed_surface(triangles, |th, ph| {
        let mut r = 150.0;
        for (o, ph0) in phases.iter().enumerate() {
            let f = 2.0 + o as f32 * 1.7;
            r += 22.0 / (1.0 + o as f32) * ((f * th + ph0).sin() * (f * ph + ph0 * 0.5).cos());
        }
        Vec3::new(
            r * th.sin() * ph.cos(),
            r * 0.8 * th.sin() * ph.sin(),
            r * 0.6 * th.cos() + 40.0,
        )
    });
    finish(
        p,
        idx,
        |m| Vec3::new(m.x, m.y, m.z - 40.0),
        |pos, n| {
            let g = 0.45 + 0.08 * (pos.x * 0.07).sin() + 0.1 * n.z;
            [g, g * 0.97, g * 0.93, 1.0]
        },
    )
}

fn knot_mesh(triangles: u32) -> (Vec<Vertex>, Vec<u32>) {
    let around = ((triangles as f32 / 10.0).sqrt().round() as u32).max(6);
    let along = (triangles / (2 * around)).max(12);
    let curve = |t: f32| {
        let (p, q) = (2.0, 3.0);
        let r = 2.0 + (q * t).cos();
        Vec3::new(r * (p * t).cos(), r * (p * t).sin(), (q * t).sin()) * 45.0
    };
    let mut pos = Vec::with_capacity((along * around) as usize);
    let mut centres = Vec::with_capacity(along as usize);
    for i in 0..along {
        let t = std::f32::consts::TAU * i as f32 / along as f32;
        let c = curve(t);
        let tangent = (curve(t + 1e-3) - curve(t - 1e-3)).normalize_or_zero();
        let n = tangent.cross(Vec3::Z).normalize_or_zero();
        let b = tangent.cross(n);
        centres.push(c);
        for j in 0..around {
            let v = std::f32::consts::TAU * j as f32 / around as f32;
            pos.push(c + (n * v.cos() + b * v.sin()) * 18.0);
        }
    }
    let mut idx = Vec::with_capacity((along * around * 6) as usize);
    for i in 0..along {
        for j in 0..around {
            let a = i * around + j;
            let b = i * around + (j + 1) % around;
            let c = ((i + 1) % along) * around + (j + 1) % around;
            let d = ((i + 1) % along) * around + j;
            idx.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    let ring_of = |m: Vec3| {
        centres
            .iter()
            .copied()
            .min_by(|x, y| {
                (*x - m)
                    .length_squared()
                    .total_cmp(&(*y - m).length_squared())
            })
            .unwrap_or(Vec3::ZERO)
    };
    finish(
        pos,
        idx,
        |m| m - ring_of(m),
        |_, n| [0.85 + 0.1 * n.z, 0.7, 0.4, 1.0],
    )
}

fn sh_for(degree: u8, rng: &mut Rng, sheen: f32) -> ShCoeffs {
    if degree == 0 {
        return ShCoeffs::NONE;
    }
    let mut v = [0.0f32; SH_REST];
    for (j, x) in v.iter_mut().enumerate().take(ShCoeffs::count(degree)) {
        let k = j / 3 + 1;
        *x = rng.normal() * sheen / k as f32;
    }
    ShCoeffs::from_f32(degree, &v)
}

fn align_z(n: Vec3, spin: f32) -> Quat {
    let n = n.normalize_or_zero();
    let axis = Vec3::Z.cross(n);
    let s = axis.length();
    let base = if s < 1e-6 {
        if n.z >= 0.0 {
            Quat::IDENTITY
        } else {
            Quat::from_axis_angle(Vec3::X, std::f32::consts::PI)
        }
    } else {
        Quat::from_axis_angle(axis * (1.0 / s), n.z.clamp(-1.0, 1.0).acos())
    };
    base * Quat::from_axis_angle(Vec3::Z, spin)
}

/// `n` Gaussians of a grove on rolling ground, centred on the origin, about 4,400 × 3,400 units.
/// Splat sizes are a scan's: at 1.5 million splats the ground cover's spacing is about 4 units and
/// its splats 1.6–4.4 units across (σ), so a frame sees on the order of 100–200 px per splat at
/// full resolution, as the design's figures assume (`02e` §11.3, `04d` §2.1; DECISIONS.md W-62).
pub fn grove(n: usize, sh_degree: u8, rng: &mut Rng) -> Vec<Gaussian> {
    let mut out = Vec::with_capacity(n);
    let height = |x: f32, y: f32| {
        40.0 * (x / 380.0).sin() * (y / 470.0).cos() + 15.0 * (x / 97.0 + y / 131.0).sin()
    };
    let normal = |x: f32, y: f32| {
        let dx = (height(x + 1.0, y) - height(x - 1.0, y)) * 0.5;
        let dy = (height(x, y + 1.0) - height(x, y - 1.0)) * 0.5;
        Vec3::new(-dx, -dy, 1.0).normalize_or_zero()
    };
    let (half_x, half_y) = (2200.0f32, 1700.0f32);
    let n_ground = n * 55 / 100;
    let n_rocks = n * 10 / 100;
    let n_trees = n - n_ground - n_rocks;
    for _ in 0..n_ground {
        let (x, y) = (rng.range(-half_x, half_x), rng.range(-half_y, half_y));
        let z = height(x, y);
        let g = rng.f32();
        out.push(Gaussian {
            pos: Vec3::new(x, y, z + rng.normal() * 0.8),
            rot: align_z(normal(x, y), rng.range(0.0, std::f32::consts::TAU)),
            scale: Vec3::new(
                rng.range(1.6, 4.4),
                rng.range(1.6, 4.4),
                rng.range(0.25, 0.65),
            ),
            colour: [0.22 + 0.25 * g, 0.38 + 0.2 * rng.f32(), 0.16 + 0.12 * g],
            opacity: rng.range(0.55, 1.0),
            sh: sh_for(sh_degree, rng, 0.05),
        });
    }
    let trees = (n_trees / 9000).clamp(4, 400);
    let per_tree = n_trees / trees;
    for k in 0..trees {
        let (x, y) = (
            rng.range(-half_x * 0.92, half_x * 0.92),
            rng.range(-half_y * 0.92, half_y * 0.92),
        );
        let base = height(x, y);
        let tall = rng.range(450.0, 900.0);
        let crown = rng.range(160.0, 320.0);
        let count = if k + 1 == trees {
            n_trees - per_tree * (trees - 1)
        } else {
            per_tree
        };
        let trunk = count / 25;
        for i in 0..trunk {
            let t = i as f32 / trunk.max(1) as f32;
            out.push(Gaussian {
                pos: Vec3::new(
                    x + rng.normal() * 6.0,
                    y + rng.normal() * 6.0,
                    base + t * tall * 0.7,
                ),
                rot: Quat::from_axis_angle(Vec3::Z, rng.range(0.0, std::f32::consts::TAU)),
                scale: Vec3::new(
                    rng.range(2.0, 3.6),
                    rng.range(2.0, 3.6),
                    rng.range(7.0, 16.0),
                ),
                colour: [0.33 + 0.1 * rng.f32(), 0.24 + 0.06 * rng.f32(), 0.16],
                opacity: rng.range(0.7, 1.0),
                sh: sh_for(sh_degree, rng, 0.03),
            });
        }
        let shade = rng.f32();
        for _ in trunk..count {
            let d = Vec3::new(rng.normal(), rng.normal(), rng.normal() * 0.8).normalize_or_zero()
                * (crown * rng.f32().sqrt());
            let g = rng.f32();
            out.push(Gaussian {
                pos: Vec3::new(x, y, base + tall * 0.75) + d,
                rot: rng.quat(),
                scale: Vec3::new(
                    rng.range(1.6, 5.6),
                    rng.range(1.6, 5.6),
                    rng.range(0.8, 2.4),
                ),
                colour: [0.12 + 0.15 * g * shade, 0.32 + 0.3 * g, 0.1 + 0.1 * shade],
                opacity: rng.range(0.4, 0.95),
                sh: sh_for(sh_degree, rng, 0.08),
            });
        }
    }
    let clusters = (n_rocks / 4000).clamp(2, 200);
    for k in 0..clusters {
        let (cx, cy) = (rng.range(-half_x, half_x), rng.range(-half_y, half_y));
        let count = if k + 1 == clusters {
            n_rocks - (n_rocks / clusters) * (clusters - 1)
        } else {
            n_rocks / clusters
        };
        let size = rng.range(40.0, 140.0);
        for _ in 0..count {
            let d = Vec3::new(rng.normal(), rng.normal(), rng.normal().abs() * 0.6)
                .normalize_or_zero()
                * size
                * (0.8 + 0.2 * rng.f32());
            let g = 0.4 + 0.25 * rng.f32();
            out.push(Gaussian {
                pos: Vec3::new(cx + d.x, cy + d.y, height(cx, cy) + d.z),
                rot: align_z(d, rng.range(0.0, std::f32::consts::TAU)),
                scale: Vec3::new(
                    rng.range(1.2, 3.6),
                    rng.range(1.2, 3.6),
                    rng.range(0.2, 0.8),
                ),
                colour: [g, g * 0.98, g * 0.94],
                opacity: rng.range(0.7, 1.0),
                sh: sh_for(sh_degree, rng, 0.12),
            });
        }
    }
    out
}

/// One key of the path: time, position, and the point looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub t: f32,
    pub pos: DVec3,
    pub look: DVec3,
}

/// A scripted camera path: Catmull–Rom through positions and through looked-at points.
#[derive(Clone, Debug, PartialEq)]
pub struct FlyPath {
    pub keys: Vec<Key>,
}

impl FlyPath {
    /// The H2 fly-through, 60 s: down from above the room, in through the doorway, round the
    /// statue with fast turns, out and east over the hills, into the grove looking around quickly,
    /// and back up to see it all.
    pub fn h2() -> FlyPath {
        let k = |t: f32, p: [f64; 3], l: [f64; 3]| Key {
            t,
            pos: DVec3::new(p[0], p[1], p[2]),
            look: DVec3::new(l[0], l[1], l[2]),
        };
        let c = CLOUD_CENTRE;
        FlyPath {
            keys: vec![
                k(0.0, [-2600.0, 3400.0, 2200.0], [0.0, 0.0, 100.0]),
                k(4.0, [-1200.0, 2600.0, 900.0], [0.0, 600.0, 150.0]),
                k(8.0, [0.0, 1500.0, 180.0], [0.0, 0.0, 150.0]),
                k(10.0, [0.0, 700.0, 170.0], [0.0, -200.0, 150.0]),
                k(12.0, [350.0, 250.0, 170.0], [0.0, 0.0, 130.0]),
                k(13.5, [250.0, -350.0, 170.0], [0.0, 0.0, 130.0]),
                k(15.0, [-350.0, -250.0, 190.0], [0.0, 0.0, 120.0]),
                k(16.5, [-300.0, 300.0, 170.0], [0.0, 0.0, 120.0]),
                k(18.0, [0.0, 450.0, 170.0], [600.0, 2300.0, 160.0]),
                k(20.0, [0.0, 1100.0, 200.0], [1500.0, 1200.0, 200.0]),
                k(23.0, [1200.0, 900.0, 450.0], [2300.0, -200.0, 200.0]),
                k(26.0, [2300.0, 400.0, 650.0], [3600.0, 0.0, 200.0]),
                k(29.0, [3300.0, -400.0, 700.0], [c.x, c.y, 200.0]),
                k(
                    31.0,
                    [4100.0, 0.0, 500.0],
                    [c.x - 600.0, c.y + 1200.0, 150.0],
                ),
                k(
                    33.0,
                    [4300.0, 300.0, 450.0],
                    [c.x + 400.0, c.y - 1200.0, 150.0],
                ),
                k(
                    35.0,
                    [4600.0, 100.0, 400.0],
                    [c.x + 1500.0, c.y + 300.0, 250.0],
                ),
                k(38.0, [5300.0, 250.0, 320.0], [c.x + 600.0, c.y, 500.0]),
                k(
                    41.0,
                    [5900.0, 150.0, 280.0],
                    [c.x + 1800.0, c.y - 400.0, 400.0],
                ),
                k(
                    44.0,
                    [6400.0, -300.0, 350.0],
                    [c.x - 1500.0, c.y + 300.0, 300.0],
                ),
                k(47.0, [6900.0, 300.0, 600.0], [c.x, c.y, 0.0]),
                k(51.0, [6200.0, 1800.0, 1500.0], [c.x, c.y, 0.0]),
                k(55.0, [3500.0, 3500.0, 2600.0], [2500.0, 0.0, 0.0]),
                k(60.0, [-1500.0, 4200.0, 2600.0], [2000.0, 0.0, 0.0]),
            ],
        }
    }

    pub fn duration(&self) -> f32 {
        self.keys.last().map_or(0.0, |k| k.t)
    }

    fn segment(&self, t: f32) -> (usize, f32) {
        let t = t.clamp(0.0, self.duration());
        let i = self
            .keys
            .windows(2)
            .position(|w| t <= w[1].t)
            .unwrap_or(self.keys.len().saturating_sub(2));
        let (a, b) = (self.keys[i].t, self.keys[i + 1].t);
        (i, if b > a { (t - a) / (b - a) } else { 0.0 })
    }

    fn catmull(p0: DVec3, p1: DVec3, p2: DVec3, p3: DVec3, u: f64) -> DVec3 {
        let (u2, u3) = (u * u, u * u * u);
        (p1 * 2.0
            + (p2 - p0) * u
            + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * u2
            + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * u3)
            * 0.5
    }

    /// Position and looked-at point at time `t` (seconds).
    pub fn at(&self, t: f32) -> (DVec3, DVec3) {
        let (i, u) = self.segment(t);
        let n = self.keys.len();
        let g = |k: isize| self.keys[k.clamp(0, n as isize - 1) as usize];
        let (k0, k1, k2, k3) = (
            g(i as isize - 1),
            g(i as isize),
            g(i as isize + 1),
            g(i as isize + 2),
        );
        (
            Self::catmull(k0.pos, k1.pos, k2.pos, k3.pos, u as f64),
            Self::catmull(k0.look, k1.look, k2.look, k3.look, u as f64),
        )
    }

    /// The camera at time `t`: heading and elevation towards the looked-at point.
    pub fn camera(&self, t: f32, fov_y: f32, aspect: f32) -> crate::camera::Camera {
        let (pos, look) = self.at(t);
        let d = (look - pos).as_vec3().normalize_or_zero();
        let yaw = d.x.atan2(-d.y);
        let pitch = d.z.clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
        crate::camera::Camera::from_yaw_pitch(pos, yaw, pitch, fov_y, 0.5, aspect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cull::{Culled, Scratch, TIERS, cull_view};
    use crate::splat::cut::{CutParams, SortTrigger, cut};

    #[test]
    fn the_small_h2_scene_has_every_part() {
        let s = h2(&H2Options::small());
        assert_eq!(s.proxies.len(), 6);
        assert_eq!(s.slabs.len(), 30);
        assert_eq!(s.models.len(), 3);
        let tris: u32 = s.models.iter().map(|m| m.0.triangles).sum();
        assert!(tris > 8_000 && tris < 10_500, "{tris}");
        assert_eq!(s.terrain.resident(), 25, "five by five tiles");
        assert_eq!(s.cloud.header.n_splats, 40_000);
        assert_eq!(s.cloud.header.sh_degree, 1);
        let shadowed = s
            .world
            .lights()
            .iter()
            .flatten()
            .filter(|l| l.shadow == Some(1024))
            .count();
        assert_eq!(shadowed, 2);
        let again = h2(&H2Options::small());
        assert_eq!(again.cloud.bytes(), s.cloud.bytes());
        assert_eq!(again.world.objects.rows(), s.world.objects.rows());
    }

    #[test]
    fn the_path_stays_out_of_walls_and_sees_the_scene() {
        let mut s = h2(&H2Options::small());
        let _ = s.meshes.take_uploads(usize::MAX);
        let path = &s.path;
        assert_eq!(path.duration(), 60.0);
        let mut culled = Culled::default();
        let mut scratch = Scratch::default();
        let mut trigger = SortTrigger::default();
        let mut sorts = 0;
        let mut max_turn = 0.0f32;
        let mut prev = path.camera(0.0, 1.0, 16.0 / 9.0);
        let mut saw_splats = 0;
        for f in 0..=3600 {
            let t = f as f32 / 60.0;
            let cam = path.camera(t, 1.0, 16.0 / 9.0);
            assert!(s.colliders.is_clear(cam.pos, 1.0), "t = {t}: {:?}", cam.pos);
            max_turn = max_turn.max(cam.angle_to(&prev) * 60.0);
            prev = cam;
            if f % 30 == 0 {
                cull_view(&s.world, &s.meshes, &cam, 1080.0, &mut scratch, &mut culled);
                let splats = cut(
                    &s.cloud,
                    &s.cloud_pose,
                    &CutParams::new(cam, 1080.0, 20_000, 2),
                    |_| true,
                )
                .n;
                assert!(culled.visible > 0 || splats > 0, "t = {t}: nothing in view");
            }
            if trigger.due(&cam) {
                let k = cut(
                    &s.cloud,
                    &s.cloud_pose,
                    &CutParams::new(cam, 1080.0, 20_000, 2),
                    |_| true,
                );
                trigger.started(&cam, k.depth_ref.max(100.0));
                sorts += 1;
                if k.n > 0 {
                    saw_splats += 1;
                }
            }
        }
        assert!(max_turn > 1.0, "fast turns: {max_turn} rad/s");
        assert!(sorts > 60, "the cloud is re-sorted often: {sorts}");
        assert!(saw_splats > 30);
        let _ = TIERS;
    }
}
