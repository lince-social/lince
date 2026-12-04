//! The world list (C9.2): frustum culling of objects and terrain tiles, mesh detail by projected
//! error, front-to-back order, indexed indirect draws — and the triangle counts per tier that the
//! governor's prediction needs before it chooses a tier (C9.3).
//!
//! Two steps, because the tier is chosen between them: [`cull`] finds the visible objects, sorts
//! them and counts triangles for every tier; [`Culled::commands`] then writes the draws for the
//! chosen tier. Linear in the number of objects, with the hot loop over columns of `f64` centres
//! and `f32` radii (no tree is maintained, so a moving object costs nothing beyond its row).
//! Target (C9.2): ≤ 60 µs for 10,000 spheres.

use crate::camera::{Camera, Frustum};
use crate::gpu::DrawIndexed;
use crate::math::DVec3;
use crate::mesh::{MeshId, Meshes};
use crate::world::{BIT_CASTS, BIT_DRAWN, BIT_TERRAIN, World};
use std::collections::HashMap;

/// World resolution scale `s` of each spatial tier (C9.3, `SPATIAL_TIERS`).
pub const TIER_SCALES: [f32; TIERS] = [1.0, 0.85, 0.70, 0.60, 0.50];
/// Number of spatial tiers.
pub const TIERS: usize = 5;
/// Detail tolerance: a level is used while its error projects to at most this many pixels of the
/// world layer (at the tier's scale).
pub const TOLERANCE_PX: f32 = 1.0;

/// What [`cull`] found.
#[derive(Clone, Debug, Default)]
pub struct Culled {
    /// Visible object slots, nearest first, with the level chosen for each tier.
    entries: Vec<Entry>,
    /// Triangles drawn at each tier after detail selection (C9.3 `triangles`).
    pub triangles: [u64; TIERS],
    /// Visible objects (terrain tiles included).
    pub visible: u32,
    /// Σ of the visible bounding spheres' projected areas at tier 0, pixels, each capped at a
    /// sphere filling the view: with the view's area, the governor's overdraw estimate (C9.3).
    pub covered_px: f64,
    /// Objects tested.
    pub tested: u32,
    /// Visible terrain tiles: key and position in `entries`.
    terrain: Vec<((i32, i32), u32)>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Entry {
    slot: u32,
    mesh: MeshId,
    levels: [u8; TIERS],
}

/// Reusable buffers of the hot loop.
#[derive(Clone, Debug, Default)]
pub struct Scratch {
    margin: Vec<f32>,
    keys: Vec<u64>,
}

/// Which objects a list wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// The opaque pass: every drawn object.
    Opaque,
    /// A shadow map: casters only.
    Shadow,
}

/// What a list is made for: the frustum, the view origin its planes are relative to, and the
/// detail parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListView {
    pub frustum: Frustum,
    pub origin: DVec3,
    pub detail: Detail,
}

impl ListView {
    /// The opaque pass of a perspective camera rendering `height_px` rows at tier 0.
    pub fn perspective(cam: &Camera, height_px: f32) -> ListView {
        ListView {
            frustum: cam.frustum(),
            origin: cam.pos,
            detail: Detail::perspective(cam, height_px),
        }
    }
}

/// Culls `world` for a view: a camera's opaque pass or a light's shadow map.
pub fn cull(
    world: &World,
    meshes: &Meshes,
    view: &ListView,
    purpose: Purpose,
    scratch: &mut Scratch,
    out: &mut Culled,
) {
    let (frustum, origin, detail) = (&view.frustum, view.origin, view.detail);
    let c = &world.columns;
    let n = c.cx.len();
    out.entries.clear();
    out.terrain.clear();
    out.triangles = [0; TIERS];
    out.covered_px = 0.0;
    out.tested = n as u32;
    let s = scratch;
    s.margin.resize(n, 0.0);
    let world_origin = c.origin.unwrap_or(origin);
    let shift = origin - world_origin;
    let mut planes = [[0.0f32, 0.0, 0.0, f32::MAX]; 6];
    for (p, q) in planes.iter_mut().zip(&frustum.planes[..frustum.n]) {
        let w =
            q[3] as f64 - (q[0] as f64 * shift.x + q[1] as f64 * shift.y + q[2] as f64 * shift.z);
        *p = [q[0], q[1], q[2], w as f32];
    }
    for ((((m, &x), &y), &z), &r) in s
        .margin
        .iter_mut()
        .zip(&c.fx[..n])
        .zip(&c.fy[..n])
        .zip(&c.fz[..n])
        .zip(&c.fr[..n])
    {
        let mut d = f32::MAX;
        for p in &planes {
            let e = p[0] * x + p[1] * y + p[2] * z + p[3];
            d = if e < d { e } else { d };
        }
        *m = d + r;
    }
    let (ox, oy, oz) = (origin.x, origin.y, origin.z);
    let want = match purpose {
        Purpose::Opaque => BIT_DRAWN,
        Purpose::Shadow => BIT_DRAWN | BIT_CASTS,
    };
    s.keys.clear();
    for (i, (&m, &bits)) in s.margin.iter().zip(&c.bits[..n]).enumerate() {
        if m >= 0.0 && bits & want == want {
            let (rx, ry, rz) = (
                (c.cx[i] - ox) as f32,
                (c.cy[i] - oy) as f32,
                (c.cz[i] - oz) as f32,
            );
            let d = ((rx * rx + ry * ry + rz * rz).sqrt() - c.radius[i]).max(0.0);
            s.keys.push(((d.to_bits() as u64) << 32) | i as u64);
        }
    }
    s.keys.sort_unstable();
    let inv_scales = detail.scales.map(|s| 1.0 / s.max(1e-6));
    for &k in &s.keys {
        let slot = (k & 0xFFFF_FFFF) as u32;
        let i = slot as usize;
        let mesh_id = c.mesh[i];
        let Some(mesh) = meshes.get(mesh_id) else {
            continue;
        };
        if !mesh.ready || (mesh.terrain && meshes.terrain_indices.is_none()) {
            continue;
        }
        let dist = f32::from_bits((k >> 32) as u32).max(detail.near);
        let r_px = (c.radius[i] * detail.focal_px / (dist + c.radius[i])).min(detail.focal_px);
        out.covered_px += (std::f32::consts::PI * r_px * r_px) as f64;
        let base = TOLERANCE_PX * dist / (detail.focal_px * c.scale[i].max(1e-6));
        let mut levels = [0u8; TIERS];
        let mut level = 0usize;
        let n_levels = mesh.n_levels as usize;
        for (t, l) in levels.iter_mut().enumerate() {
            let limit = base * inv_scales[t];
            while level + 1 < n_levels && mesh.levels[level + 1].error <= limit {
                level += 1;
            }
            *l = level as u8;
            let tris = if mesh.terrain {
                crate::terrain::level_triangles(level)
            } else {
                mesh.levels[level].index_count / 3
            };
            out.triangles[t] += tris as u64;
        }
        if c.bits[i] & BIT_TERRAIN != 0
            && let Some((_, o)) = world.get(crate::world::ObjectId(slot)).map(|o| ((), o))
            && let crate::world::ObjectKind::Terrain { key } = o.kind
        {
            out.terrain.push((key, out.entries.len() as u32));
        }
        out.entries.push(Entry {
            slot,
            mesh: mesh_id,
            levels,
        });
    }
    out.visible = out.entries.len() as u32;
}

/// The detail parameters of a list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detail {
    /// Pixels per unit at unit distance (perspective), or pixels per unit (orthographic, with
    /// `ortho`), at tier 0.
    pub focal_px: f32,
    /// Resolution scale per tier.
    pub scales: [f32; TIERS],
    /// Smallest distance used for detail (the near plane).
    pub near: f32,
}

impl Detail {
    /// For a perspective camera rendering `height_px` rows at tier 0.
    pub fn perspective(cam: &Camera, height_px: f32) -> Detail {
        Detail {
            focal_px: cam.focal_px(height_px),
            scales: TIER_SCALES,
            near: cam.near,
        }
    }

    /// For an orthographic view at `px_per_unit`: distance is irrelevant, so the level is the one
    /// whose error stays under a pixel (expressed as a perspective at unit distance).
    pub fn orthographic(px_per_unit: f32) -> Detail {
        Detail {
            focal_px: px_per_unit,
            scales: [1.0; TIERS],
            near: 1.0,
        }
    }
}

/// Culls for the opaque pass of a perspective camera.
pub fn cull_view(
    world: &World,
    meshes: &Meshes,
    cam: &Camera,
    height_px: f32,
    scratch: &mut Scratch,
    out: &mut Culled,
) {
    cull(
        world,
        meshes,
        &ListView::perspective(cam, height_px),
        Purpose::Opaque,
        scratch,
        out,
    );
}

impl Culled {
    /// Whether a visible object draws mesh `mesh` (a mesh effect's body that moves: the Stage
    /// draws its vertices again only while it is seen).
    pub fn shows_mesh(&self, mesh: MeshId) -> bool {
        self.entries.iter().any(|e| e.mesh == mesh)
    }

    /// The draws for `tier`, nearest first. Terrain tiles take the level chosen for them, raised
    /// where needed so that neighbours differ by at most one level, and the stitched index set
    /// that matches their coarser neighbours' edges (no cracks, no skirts: DECISIONS.md W-30).
    pub fn commands(&self, tier: usize, meshes: &Meshes, out: &mut Vec<DrawIndexed>) {
        let tier = tier.min(TIERS - 1);
        out.clear();
        let terrain_levels = self.terrain_levels(tier);
        for (pos, e) in self.entries.iter().enumerate() {
            let Some(mesh) = meshes.get(e.mesh) else {
                continue;
            };
            if mesh.terrain {
                let Some(table) = meshes.terrain_indices.as_ref() else {
                    continue;
                };
                let Some(&(level, mask)) = terrain_levels.get(&(pos as u32)) else {
                    continue;
                };
                let r = &table[level as usize][mask as usize];
                out.push(DrawIndexed {
                    index_count: r.end - r.start,
                    instance_count: 1,
                    first_index: r.start,
                    vertex_offset: mesh.levels[0].vertex_offset,
                    first_instance: e.slot,
                });
            } else {
                let l = mesh.level(e.levels[tier] as usize);
                if l.index_count == 0 {
                    continue;
                }
                out.push(DrawIndexed {
                    index_count: l.index_count,
                    instance_count: 1,
                    first_index: l.first_index,
                    vertex_offset: l.vertex_offset,
                    first_instance: e.slot,
                });
            }
        }
    }

    /// Final terrain levels and edge masks for a tier, keyed by position in `entries`.
    fn terrain_levels(&self, tier: usize) -> HashMap<u32, (u8, u8)> {
        let mut level: HashMap<(i32, i32), u8> = self
            .terrain
            .iter()
            .map(|&(key, pos)| (key, self.entries[pos as usize].levels[tier]))
            .collect();
        for _ in 0..4 {
            let mut changed = false;
            for &(key, _) in &self.terrain {
                let mine = level[&key];
                for d in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let nk = (key.0 + d.0, key.1 + d.1);
                    if let Some(&theirs) = level.get(&nk)
                        && theirs > mine + 1
                    {
                        level.insert(nk, mine + 1);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut out = HashMap::with_capacity(self.terrain.len());
        for &(key, pos) in &self.terrain {
            let mine = level[&key];
            let mut mask = 0u8;
            for (bit, d) in [(0, (0, -1)), (1, (1, 0)), (2, (0, 1)), (3, (-1, 0))] {
                if level
                    .get(&(key.0 + d.0, key.1 + d.1))
                    .is_some_and(|&l| l > mine)
                {
                    mask |= 1 << bit;
                }
            }
            out.insert(pos, (mine, mask));
        }
        out
    }

    /// Visible object slots, nearest first.
    pub fn slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries.iter().map(|e| e.slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::math::{Quat, Rng, Vec3};
    use crate::mesh::{LevelData, MeshData, unit_box};
    use crate::world::{Material, Object, ObjectKind, Pose};

    fn lod_box(meshes: &mut Meshes) -> MeshId {
        let b = unit_box();
        let n = b.indices.len() as u32;
        let mut indices = Vec::new();
        let mut levels = Vec::new();
        for (k, (count, error)) in [(n, 0.0), (24, 2.0), (12, 8.0), (6, 32.0)]
            .iter()
            .enumerate()
        {
            let _ = k;
            levels.push(LevelData {
                indices: (indices.len() as u32, *count),
                first_vertex: 0,
                error: *error,
            });
            indices.extend_from_slice(&b.indices[..*count as usize]);
        }
        let id = meshes.add(&MeshData {
            vertices: b.vertices,
            indices,
            levels,
        });
        let _ = meshes.take_uploads(usize::MAX);
        id
    }

    fn world_of_spheres(n: usize, seed: u64) -> (World, Meshes) {
        let mut meshes = Meshes::default();
        let mesh = lod_box(&mut meshes);
        let mut w = World::new();
        let mat = w.add_material(Material::lit([0.5, 0.5, 0.5], 0.5));
        let mut rng = Rng::new(seed);
        for _ in 0..n {
            let pos = DVec3::new(
                rng.range(-5000.0, 5000.0) as f64,
                rng.range(-5000.0, 5000.0) as f64,
                rng.range(0.0, 500.0) as f64,
            );
            let pose = Pose {
                pos,
                rot: rng.quat(),
                scale: Vec3::splat(rng.range(10.0, 60.0)),
            };
            w.add(
                Object {
                    kind: ObjectKind::Model,
                    pose,
                    mesh,
                    material: mat,
                    tint: u32::MAX,
                    flags: 0,
                    hidden: false,
                },
                &meshes,
            );
        }
        (w, meshes)
    }

    #[test]
    fn culling_keeps_exactly_the_spheres_that_touch_the_frustum() {
        let (w, meshes) = world_of_spheres(3000, 1);
        let cam = Camera::from_yaw_pitch(
            DVec3::new(0.0, 3000.0, 300.0),
            0.2,
            -0.15,
            1.0,
            0.5,
            16.0 / 9.0,
        );
        let mut out = Culled::default();
        cull_view(&w, &meshes, &cam, 1080.0, &mut Scratch::default(), &mut out);
        let f = cam.frustum();
        let mut expected = 0;
        for (id, _) in w.objects() {
            let i = id.0 as usize;
            let c =
                (DVec3::new(w.columns.cx[i], w.columns.cy[i], w.columns.cz[i]) - cam.pos).as_vec3();
            if f.sphere(c, w.columns.radius[i]) {
                expected += 1;
            }
        }
        assert_eq!(out.visible, expected);
        assert!(out.visible > 50 && out.visible < 3000, "{}", out.visible);
        let d: Vec<f32> = out
            .slots()
            .map(|s| {
                let i = s as usize;
                ((DVec3::new(w.columns.cx[i], w.columns.cy[i], w.columns.cz[i]) - cam.pos).length()
                    as f32
                    - w.columns.radius[i])
                    .max(0.0)
            })
            .collect();
        assert!(d.windows(2).all(|p| p[0] <= p[1] + 1e-3));
    }

    #[test]
    fn detail_coarsens_with_distance_and_with_lower_tiers() {
        let (w, meshes) = world_of_spheres(2000, 2);
        let cam = Camera::from_yaw_pitch(
            DVec3::new(0.0, 6000.0, 200.0),
            0.0,
            -0.05,
            1.0,
            0.5,
            16.0 / 9.0,
        );
        let mut out = Culled::default();
        cull_view(&w, &meshes, &cam, 1080.0, &mut Scratch::default(), &mut out);
        assert!(
            out.triangles.windows(2).all(|t| t[0] >= t[1]),
            "{:?}",
            out.triangles
        );
        assert!(out.triangles[0] > out.triangles[4]);
        let far_cover = out.covered_px;
        assert!(far_cover > 0.0);
        let near = Camera::from_yaw_pitch(
            DVec3::new(0.0, 0.0, 300.0),
            0.0,
            -0.05,
            1.0,
            0.5,
            16.0 / 9.0,
        );
        let mut close = Culled::default();
        cull_view(
            &w,
            &meshes,
            &near,
            1080.0,
            &mut Scratch::default(),
            &mut close,
        );
        assert!(
            close.covered_px > far_cover,
            "{} vs {far_cover}",
            close.covered_px
        );
        let mut cmds = Vec::new();
        out.commands(0, &meshes, &mut cmds);
        assert_eq!(cmds.len(), out.visible as usize);
        assert_eq!(
            cmds.iter().map(|c| c.index_count as u64 / 3).sum::<u64>(),
            out.triangles[0]
        );
        assert!(cmds.iter().all(|c| c.instance_count == 1));
        assert!(cmds.first().unwrap().index_count >= cmds.last().unwrap().index_count);
    }

    #[test]
    fn hidden_and_splat_objects_are_never_listed_and_shadow_lists_keep_casters() {
        let mut meshes = Meshes::default();
        let mesh = lod_box(&mut meshes);
        let mut w = World::new();
        let lit = w.add_material(Material::lit([0.5; 3], 0.5));
        let no_cast = w.add_material(Material {
            cast: false,
            ..Material::lit([0.5; 3], 0.5)
        });
        let pose = Pose {
            pos: DVec3::new(0.0, -500.0, 0.0),
            rot: Quat::IDENTITY,
            scale: Vec3::splat(50.0),
        };
        let o = |kind, material, hidden| Object {
            kind,
            pose,
            mesh,
            material,
            tint: u32::MAX,
            flags: 0,
            hidden,
        };
        w.add(o(ObjectKind::Model, lit, false), &meshes);
        w.add(o(ObjectKind::Model, lit, true), &meshes);
        w.add(o(ObjectKind::Splats, lit, false), &meshes);
        w.add(o(ObjectKind::Model, no_cast, false), &meshes);
        let cam = Camera::from_yaw_pitch(DVec3::ZERO, 0.0, 0.0, 1.0, 0.5, 1.0);
        let mut out = Culled::default();
        let mut s = Scratch::default();
        cull_view(&w, &meshes, &cam, 720.0, &mut s, &mut out);
        assert_eq!(out.visible, 2);
        cull(
            &w,
            &meshes,
            &ListView::perspective(&cam, 720.0),
            Purpose::Shadow,
            &mut s,
            &mut out,
        );
        assert_eq!(out.visible, 1);
    }

    /// The winding rule (DECISIONS.md W-04): a triangle whose formula normal faces the camera
    /// winds clockwise in Vulkan framebuffer coordinates, so `PassDesc::front_face_clockwise`.
    #[test]
    fn front_faces_are_clockwise_on_screen() {
        let mut rng = Rng::new(5);
        for _ in 0..200 {
            let cam = Camera::from_yaw_pitch(
                DVec3::ZERO,
                rng.range(-3.0, 3.0),
                rng.range(-1.4, 1.4),
                1.0,
                0.5,
                1.5,
            );
            let centre = cam.forward() * 50.0
                + cam.right() * rng.range(-5.0, 5.0)
                + cam.down() * rng.range(-5.0, 5.0);
            let (u, v) = (cam.right(), cam.down());
            let mut tri = [centre, centre + u * 3.0, centre + v * 3.0];
            let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
            if n.dot(-centre) < 0.0 {
                tri.swap(1, 2);
            }
            let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
            assert!(n.dot(-centre) > 0.0, "faces the camera by the formula");
            let (w, h) = (1920.0, 1280.0);
            let fb: Vec<[f32; 2]> = tri
                .iter()
                .map(|p| {
                    let ndc = cam.project(*p).unwrap();
                    [(ndc[0] + 1.0) * 0.5 * w, (ndc[1] + 1.0) * 0.5 * h]
                })
                .collect();
            let mut a = 0.0;
            for i in 0..3 {
                let j = (i + 1) % 3;
                a += fb[i][0] * fb[j][1] - fb[j][0] * fb[i][1];
            }
            let area = -0.5 * a;
            assert!(area < 0.0, "front face must be clockwise, area {area}");
        }
        const { assert!(crate::shaders::OPAQUE.front_face_clockwise) };
    }
}
