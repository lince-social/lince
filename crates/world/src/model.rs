//! Models (`02e` §11.2 "Models", `05af` step 3): glTF 2.0 / GLB imported on a background worker into
//! the shared vertex and index arena's format, one mesh per material with a chain of detail levels,
//! and a triangle BVH for collision and picking. Residency follows demand: the Stage adds a
//! model's meshes to the arena only while a view needs it.
//!
//! Units and axes: glTF is metres, Y up, right-handed, counter-clockwise front faces. Meshes keep
//! metres (an instance's pose scales them; the product's default import scale is 100 units per
//! metre: DECISIONS.md W-51) and are converted to the world's z-up axes, which reverses the winding
//! (W-04, W-42).

use crate::bvh::TriBvh;
use crate::gpu::Vertex;
use crate::math::{Vec3, linear_to_srgb, oct_decode, oct_encode, pack_rgba8};
use crate::mesh::{LevelData, MeshData, MeshId, Meshes, Sphere, smooth_normals};
use crate::world::{Material, Object, ObjectId, ObjectKind, Pose, World};
use std::path::Path;
use std::sync::Arc;

/// The importer that keeps every element (stage 076, D09.1): nodes, primitives and textures.
pub mod elements;

/// Largest model file accepted (the product's limit), and with its resources.
pub const MAX_FILE_BYTES: u64 = 128 << 20;
pub const MAX_PACKAGE_BYTES: u64 = 256 << 20;
/// Detail levels built per mesh.
pub const LEVELS: usize = 4;
/// Meshes are not simplified below this many triangles.
pub const MIN_TRIANGLES: usize = 96;

/// A model that cannot be imported, with the reason shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

/// One mesh of a model: its levels and the index of its material in [`ModelAsset::materials`].
#[derive(Clone, Debug)]
pub struct ModelMesh {
    /// Shared with every world's arena it enters, which holds it without a copy (W-74).
    pub data: Arc<MeshData>,
    /// Its bounds, computed at import so that a landing does not walk its vertices.
    pub bounds: Sphere,
    pub material: usize,
    /// Its static collider's arcs, made at import (`MeshData::collision_arcs`, the Stage's DW-15),
    /// at the level an instance of the records' default scale asks for (100 units a metre, W-51);
    /// another scale's level: [`ModelMesh::collision_for`].
    pub collision: Option<crate::mesh::CollisionArcs>,
    /// Each level's arcs, made the first time an instance's scale asks for that level, then shared
    /// by the asset's clones (the default scale's level holds `collision` from import).
    physics: Arc<[std::sync::OnceLock<Option<crate::mesh::CollisionArcs>>]>,
}

impl ModelMesh {
    /// Its static collider's arcs under an instance of scale `scale`: the level whose error, times
    /// the scale, stays within [`crate::mesh::PHYSICS_ERROR`] world units (DW-16;
    /// `MeshData::physics_level`), made once per level (main's one-off for World, 27 November).
    pub fn collision_for(&self, scale: f32) -> Option<crate::mesh::CollisionArcs> {
        let k = self.data.physics_level(scale);
        self.physics
            .get(k)?
            .get_or_init(|| self.data.level_arcs(k))
            .clone()
    }
}

/// An imported model, ready to enter the arena.
#[derive(Clone, Debug)]
pub struct ModelAsset {
    pub meshes: Vec<ModelMesh>,
    pub materials: Vec<Material>,
    pub bounds: Sphere,
    pub collider: Arc<TriBvh>,
    /// Triangles at full detail.
    pub triangles: u32,
}

/// A model's meshes and objects in a world.
#[derive(Clone, Debug, Default)]
pub struct Instance {
    pub meshes: Vec<MeshId>,
    pub objects: Vec<ObjectId>,
}

/// A model's meshes and material rows in one world, shared by its instances.
#[derive(Clone, Debug, Default)]
pub struct Entered {
    pub meshes: Vec<MeshId>,
    pub materials: Vec<u16>,
}

impl ModelAsset {
    /// Builds a model from parts already in world axes and winding: detail chains, bounds and the
    /// collider. Used by the importer and by procedural content.
    pub fn from_parts(
        parts: Vec<(Vec<Vertex>, Vec<u32>, usize)>,
        materials: Vec<Material>,
    ) -> ModelAsset {
        let mut meshes = Vec::new();
        let mut tris = Vec::new();
        let mut points = Vec::new();
        for (vertices, indices, material) in parts {
            if indices.len() < 3 {
                continue;
            }
            let positions: Vec<Vec3> = vertices.iter().map(|v| Vec3::from_array(v.pos)).collect();
            for t in indices.as_chunks::<3>().0 {
                tris.push([
                    positions[t[0] as usize],
                    positions[t[1] as usize],
                    positions[t[2] as usize],
                ]);
            }
            points.extend_from_slice(&positions);
            let chain = crate::simplify::lod_chain(&positions, &indices, LEVELS, MIN_TRIANGLES);
            let mut all = Vec::new();
            let mut levels = Vec::new();
            for l in chain {
                levels.push(LevelData {
                    indices: (all.len() as u32, l.indices.len() as u32),
                    first_vertex: 0,
                    error: l.error,
                });
                all.extend_from_slice(&l.indices);
            }
            let data = MeshData {
                vertices,
                indices: all,
                levels,
            };
            let k = data.physics_level(lince_scene::InstanceSpec::default().scale);
            let collision = data.level_arcs(k);
            let physics: Arc<[std::sync::OnceLock<Option<crate::mesh::CollisionArcs>>]> =
                (0..data.levels.len())
                    .map(|_| std::sync::OnceLock::new())
                    .collect();
            if let Some(level) = physics.get(k) {
                let _ = level.set(collision.clone());
            }
            let bounds = Sphere::around(positions.iter().copied());
            meshes.push(ModelMesh {
                data: Arc::new(data),
                bounds,
                material,
                collision,
                physics,
            });
        }
        let triangles = tris.len() as u32;
        ModelAsset {
            meshes,
            materials,
            bounds: Sphere::around(points.into_iter()),
            collider: Arc::new(TriBvh::build(tris)),
            triangles,
        }
    }

    /// Puts the model into the arena and the world under `pose`: its materials become rows, each
    /// mesh an object.
    pub fn instantiate(&self, world: &mut World, meshes: &mut Meshes, pose: Pose) -> Instance {
        let entered = self.enter(world, meshes);
        let objects = self.instance(&entered, world, meshes, pose);
        Instance {
            meshes: entered.meshes,
            objects,
        }
    }

    /// Puts the model's meshes into the arena and its materials into the world, once per world:
    /// its instances share them (W-67).
    pub fn enter(&self, world: &mut World, meshes: &mut Meshes) -> Entered {
        self.enter_with(meshes, |m| world.add_material(m))
    }

    /// As [`ModelAsset::enter`], each material row's slot from `material` (a caller that frees and
    /// reuses slots, W-68).
    pub fn enter_with(
        &self,
        meshes: &mut Meshes,
        mut material: impl FnMut(Material) -> u16,
    ) -> Entered {
        let mut materials: Vec<u16> = self.materials.iter().map(|m| material(*m)).collect();
        if materials.is_empty() {
            materials.push(material(Material::lit([0.8, 0.8, 0.8], 0.6)));
        }
        Entered {
            meshes: self
                .meshes
                .iter()
                .map(|m| meshes.add_shared(&m.data, m.bounds))
                .collect(),
            materials,
        }
    }

    /// One instance under `pose`: an object per mesh, on what [`ModelAsset::enter`] put in.
    pub fn instance(
        &self,
        entered: &Entered,
        world: &mut World,
        meshes: &Meshes,
        pose: Pose,
    ) -> Vec<ObjectId> {
        self.meshes
            .iter()
            .zip(&entered.meshes)
            .map(|(m, &mesh)| {
                let material = entered.materials.get(m.material).copied().unwrap_or(0);
                world.add(
                    Object {
                        kind: ObjectKind::Model,
                        pose,
                        mesh,
                        material,
                        tint: u32::MAX,
                        flags: 0,
                        hidden: false,
                    },
                    meshes,
                )
            })
            .collect()
    }
}

/// Decodes the base64 of a `data:` URI.
fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// The 4 × 4 product of column-major matrices.
fn mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    crate::math::mat4_mul(a, b)
}

/// Y up (glTF) to the world's z up.
fn swap_yz(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, v.y)
}

/// Imports a glTF (JSON with resources beside it under `base`) or GLB document.
pub fn import(bytes: &[u8], base: Option<&Path>) -> Result<ModelAsset, ImportError> {
    let gltf = gltf::Gltf::from_slice(bytes)
        .map_err(|e| ImportError(format!("Not a glTF 2.0 model: {e}")))?;
    let doc = &gltf.document;
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    let mut total = bytes.len() as u64;
    for b in doc.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => gltf
                .blob
                .clone()
                .ok_or_else(|| ImportError("GLB without its binary chunk".into()))?,
            gltf::buffer::Source::Uri(uri) => {
                if let Some(rest) = uri.strip_prefix("data:") {
                    let payload = rest
                        .split_once(";base64,")
                        .map(|(_, p)| p)
                        .ok_or_else(|| ImportError("Unsupported data URI".into()))?;
                    base64(payload).ok_or_else(|| ImportError("Bad base64 in a data URI".into()))?
                } else {
                    let base = base.ok_or_else(|| {
                        ImportError("The model refers to files; import it from its folder".into())
                    })?;
                    let path = base.join(uri);
                    let canon = path
                        .canonicalize()
                        .map_err(|e| ImportError(format!("{uri}: {e}")))?;
                    let canon_base = base
                        .canonicalize()
                        .map_err(|e| ImportError(e.to_string()))?;
                    if !canon.starts_with(&canon_base) {
                        return Err(ImportError("Resource leaves the import directory".into()));
                    }
                    std::fs::read(canon).map_err(|e| ImportError(format!("{uri}: {e}")))?
                }
            }
        };
        total += data.len() as u64;
        if total > MAX_PACKAGE_BYTES {
            return Err(ImportError("Import resources exceed 256 MiB".into()));
        }
        if data.len() < b.length() {
            return Err(ImportError("A buffer is shorter than declared".into()));
        }
        buffers.push(data);
    }
    let mut materials: Vec<Material> = doc
        .materials()
        .map(|m| {
            let pbr = m.pbr_metallic_roughness();
            let c = pbr.base_color_factor();
            let e = m.emissive_factor();
            let strength = m.emissive_strength().unwrap_or(1.0);
            let lum = (e[0] * 0.2126 + e[1] * 0.7152 + e[2] * 0.0722) * strength;
            let base_lum = (c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722).max(1e-3);
            Material {
                lit: !m.unlit(),
                colour: [
                    linear_to_srgb(c[0]),
                    linear_to_srgb(c[1]),
                    linear_to_srgb(c[2]),
                    c[3],
                ],
                roughness: pbr.roughness_factor(),
                metallic: pbr.metallic_factor(),
                emissive: (lum / base_lum).min(32.0),
                cutout: m.alpha_mode() == gltf::material::AlphaMode::Mask,
                ..Material::default()
            }
        })
        .collect();
    let default_material = materials.len();
    materials.push(Material::lit([0.8, 0.8, 0.8], 0.6));
    let double_sided: Vec<bool> = doc.materials().map(|m| m.double_sided()).collect();
    let mut per_material: Vec<(Vec<Vertex>, Vec<u32>)> =
        vec![(Vec::new(), Vec::new()); materials.len()];
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or_else(|| ImportError("The model has no scene".into()))?;
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut stack: Vec<(gltf::Node, [[f32; 4]; 4], u32)> =
        scene.nodes().map(|n| (n, identity, 0)).collect();
    while let Some((node, parent, depth)) = stack.pop() {
        if depth > 64 {
            return Err(ImportError("The node hierarchy is too deep".into()));
        }
        let m = mul(&parent, &node.transform().matrix());
        for child in node.children() {
            stack.push((child, m, depth + 1));
        }
        let Some(mesh) = node.mesh() else { continue };
        let c0 = Vec3::new(m[0][0], m[0][1], m[0][2]);
        let c1 = Vec3::new(m[1][0], m[1][1], m[1][2]);
        let c2 = Vec3::new(m[2][0], m[2][1], m[2][2]);
        let det = c0.dot(c1.cross(c2));
        let (n0, n1, n2) = (c1.cross(c2), c2.cross(c0), c0.cross(c1));
        for prim in mesh.primitives() {
            if prim.mode() != gltf::mesh::Mode::Triangles {
                continue;
            }
            let reader = prim.reader(|b| buffers.get(b.index()).map(|v| v.as_slice()));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            let positions: Vec<Vec3> = positions
                .map(|p| {
                    let v =
                        c0 * p[0] + c1 * p[1] + c2 * p[2] + Vec3::new(m[3][0], m[3][1], m[3][2]);
                    swap_yz(v)
                })
                .collect();
            let normals: Option<Vec<Vec3>> = reader.read_normals().map(|it| {
                it.map(|n| {
                    let v =
                        (n0 * n[0] + n1 * n[1] + n2 * n[2]) * if det < 0.0 { -1.0 } else { 1.0 };
                    swap_yz(v).normalize_or_zero()
                })
                .collect()
            });
            let uvs: Option<Vec<[f32; 2]>> =
                reader.read_tex_coords(0).map(|t| t.into_f32().collect());
            let colours: Option<Vec<[f32; 4]>> =
                reader.read_colors(0).map(|c| c.into_rgba_f32().collect());
            let mut indices: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            indices.truncate(indices.len() / 3 * 3);
            if indices.iter().any(|&i| i as usize >= positions.len()) {
                return Err(ImportError("An index points past its vertices".into()));
            }
            if det >= 0.0 {
                for t in indices.as_chunks_mut::<3>().0 {
                    t.swap(1, 2);
                }
            }
            let normals = normals.unwrap_or_else(|| smooth_normals(&positions, &indices));
            let mat = prim.material().index().unwrap_or(default_material);
            let (verts, idx) = &mut per_material[mat];
            let base = verts.len() as u32;
            for (i, p) in positions.iter().enumerate() {
                let c = colours.as_ref().map_or([1.0; 4], |c| {
                    let v = c[i];
                    [
                        linear_to_srgb(v[0]),
                        linear_to_srgb(v[1]),
                        linear_to_srgb(v[2]),
                        v[3],
                    ]
                });
                verts.push(Vertex {
                    pos: p.to_array(),
                    normal: oct_encode(normals[i]),
                    uv: uvs.as_ref().map_or([0.0; 2], |u| u[i]),
                    colour: pack_rgba8(c),
                });
            }
            idx.extend(indices.iter().map(|i| i + base));
            if double_sided.get(mat).copied().unwrap_or(false) {
                let back = verts.len() as u32;
                let copies: Vec<Vertex> = verts[base as usize..back as usize]
                    .iter()
                    .map(|v| Vertex {
                        normal: oct_encode(-oct_decode(v.normal)),
                        ..*v
                    })
                    .collect();
                verts.extend(copies);
                let reversed: Vec<u32> = indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|t| [t[0] + back, t[2] + back, t[1] + back])
                    .collect();
                idx.extend(reversed);
            }
        }
    }
    let parts: Vec<(Vec<Vertex>, Vec<u32>, usize)> = per_material
        .into_iter()
        .enumerate()
        .filter(|(_, (_, i))| !i.is_empty())
        .map(|(m, (v, i))| (v, i, m))
        .collect();
    if parts.is_empty() {
        return Err(ImportError("The model has no triangles".into()));
    }
    Ok(ModelAsset::from_parts(parts, materials))
}

/// Imports a `.gltf` or `.glb` file.
pub fn import_file(path: &Path) -> Result<ModelAsset, ImportError> {
    let meta = std::fs::metadata(path).map_err(|e| ImportError(e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(ImportError("Import file exceeds 128 MiB".into()));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext != "gltf" && ext != "glb" {
        return Err(ImportError("Choose a .gltf or .glb file".into()));
    }
    let bytes = std::fs::read(path).map_err(|e| ImportError(e.to_string()))?;
    import(&bytes, path.parent())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-triangle glTF with its buffer in a data URI: positions (0,0,0), (1,0,0), (0,1,0)
    /// facing +z in glTF (counter-clockwise seen from +z).
    fn triangle_gltf(double_sided: bool, node_scale: f32) -> Vec<u8> {
        let mut bin = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        let enc = {
            const T: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut s = String::new();
            for c in bin.chunks(3) {
                let n = (c[0] as u32) << 16
                    | (*c.get(1).unwrap_or(&0) as u32) << 8
                    | *c.get(2).unwrap_or(&0) as u32;
                for k in 0..4 {
                    if k <= c.len() {
                        s.push(T[((n >> (18 - 6 * k)) & 63) as usize] as char);
                    } else {
                        s.push('=');
                    }
                }
            }
            s
        };
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"mesh":0,"scale":[{node_scale},1,1]}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.2,0.4,0.6,1.0],"metallicFactor":0.0,"roughnessFactor":0.5}},"doubleSided":{double_sided}}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}}],
            "buffers":[{{"byteLength":36,"uri":"data:application/octet-stream;base64,{enc}"}}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn a_gltf_triangle_lands_in_world_axes_facing_the_same_way() {
        let m = import(&triangle_gltf(false, 1.0), None).unwrap();
        assert_eq!(m.triangles, 1);
        assert_eq!(m.meshes.len(), 1);
        let d = &m.meshes[0].data;
        let p: Vec<Vec3> = d.indices[..3]
            .iter()
            .map(|&i| Vec3::from_array(d.vertices[i as usize].pos))
            .collect();
        assert!(p.contains(&Vec3::new(0.0, 0.0, 1.0)));
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        assert!(
            n.y > 0.0,
            "the front still faces glTF +z, now world +y: {n:?}"
        );
        let stored = oct_decode(d.vertices[d.indices[0] as usize].normal);
        assert!(
            stored.dot(n.normalize_or_zero()) > 0.99,
            "computed normals follow the winding"
        );
        assert!((m.materials[0].colour[0] - linear_to_srgb(0.2)).abs() < 1e-5);
        assert!(m.materials[0].lit);
    }

    #[test]
    fn mirrored_nodes_and_double_sided_materials() {
        let m = import(&triangle_gltf(false, -1.0), None).unwrap();
        let d = &m.meshes[0].data;
        let p: Vec<Vec3> = d.indices[..3]
            .iter()
            .map(|&i| Vec3::from_array(d.vertices[i as usize].pos))
            .collect();
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        assert!(
            n.y > 0.0,
            "a mirror keeps the front where the file's winding puts it: {n:?}"
        );
        let both = import(&triangle_gltf(true, 1.0), None).unwrap();
        assert_eq!(
            both.meshes[0].data.indices.len() / 3,
            2,
            "a back face is added"
        );
        assert!(import(b"{}", None).is_err());
    }

    #[test]
    fn instances_enter_the_arena_and_the_world() {
        let (p, idx) = crate::simplify::tests::sphere(30, 60, 1.0);
        let n = crate::mesh::smooth_normals(&p, &idx);
        let verts: Vec<Vertex> = p
            .iter()
            .zip(&n)
            .map(|(p, n)| crate::mesh::vertex(*p, *n, [0.0; 2], [1.0; 4]))
            .collect();
        let asset = ModelAsset::from_parts(
            vec![(verts, idx, 0)],
            vec![Material::lit([0.7, 0.6, 0.5], 0.4)],
        );
        assert!(asset.meshes[0].data.levels.len() >= 3, "a detail chain");
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let inst = asset.instantiate(
            &mut world,
            &mut meshes,
            Pose {
                scale: Vec3::splat(100.0),
                ..Pose::IDENTITY
            },
        );
        assert_eq!(inst.objects.len(), 1);
        let mesh = meshes.get(inst.meshes[0]).unwrap();
        assert!(mesh.n_levels >= 3);
        assert!(
            mesh.levels[1].error > 0.0 && mesh.levels[1].index_count < mesh.levels[0].index_count
        );
        assert!(
            (world.columns.radius[inst.objects[0].0 as usize] - 100.0).abs() < 1.0,
            "the pose scales the bounds"
        );
        assert!(
            asset
                .collider
                .nearest(Vec3::new(2.0, 0.0, 0.0), 5.0)
                .unwrap()
                .distance
                > 0.9
        );
    }

    /// DW-16 (main's one-off for World, 27 November): physics takes the coarsest level within 2
    /// world units after the instance's scale. The same sphere built in world units (radius 100,
    /// placed at scale 1, as the H2 fixture's models) and in metres (radius 1, at the records' 100
    /// units a metre) is 200 units across either way, and physics takes the same level of both — a
    /// fixed 0.02 mesh units gave the first its finest level.
    #[test]
    fn a_models_physics_level_is_chosen_in_world_units_after_its_instances_scale() {
        let model = |radius: f32| {
            let (p, idx) = crate::simplify::tests::sphere(30, 60, radius);
            let n = crate::mesh::smooth_normals(&p, &idx);
            let verts: Vec<Vertex> = p
                .iter()
                .zip(&n)
                .map(|(p, n)| crate::mesh::vertex(*p, *n, [0.0; 2], [1.0; 4]))
                .collect();
            ModelAsset::from_parts(
                vec![(verts, idx, 0)],
                vec![Material::lit([0.7, 0.6, 0.5], 0.4)],
            )
        };
        let (units, metres) = (model(100.0), model(1.0));
        let (u, m) = (&units.meshes[0], &metres.meshes[0]);
        let triangles = |arcs: Option<crate::mesh::CollisionArcs>| arcs.map_or(0, |a| a.1.len());
        let k = u.data.physics_level(1.0);
        assert_eq!(
            k,
            m.data.physics_level(100.0),
            "the same size in the world, the same level"
        );
        assert!(k > 0, "coarser than the finest");
        let levels = &u.data.levels;
        assert!(
            levels[k].error <= crate::mesh::PHYSICS_ERROR
                && levels
                    .get(k + 1)
                    .is_none_or(|l| l.error > crate::mesh::PHYSICS_ERROR),
            "the coarsest within 2 units: {:?}",
            levels.iter().map(|l| l.error).collect::<Vec<_>>()
        );
        assert_eq!(
            triangles(u.collision_for(1.0)),
            triangles(m.collision_for(100.0))
        );
        assert_eq!(
            triangles(u.collision_for(1.0)),
            u.data.triangles(k) as usize
        );
        assert_eq!(
            triangles(m.collision.clone()),
            triangles(m.collision_for(100.0))
        );
        assert_eq!(
            triangles(u.data.collision_arcs(crate::mesh::PHYSICS_ERROR_M)),
            u.data.triangles(0) as usize
        );
        assert!(u.data.physics_level(100.0) < k);
        assert_eq!(
            (u.data.physics_level(0.0), u.data.physics_level(f32::NAN)),
            (0, 0)
        );
    }
}
