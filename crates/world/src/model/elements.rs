//! The elements of an imported model (Workspace stage 076, D09.1): the glTF importer rebuilt so
//! that every node and every triangle primitive keeps an identity of its own, its place in the
//! hierarchy and its material's base colour texture. [`super::import`] still flattens the
//! hierarchy and merges primitives per material for the Stage's models; an imported base that is
//! edited as a layer ([`crate::imported`]) comes from here.
//!
//! - **A pinned source** ([`Source`]): the file's BLAKE3 digest, its nodes (glTF index, name,
//!   parent, children, frame) and primitives (node, mesh, index in the mesh, material, geometry),
//!   its materials, textures and images. An image is kept by its own digest and media type: no
//!   pixels are decoded and no image codec is linked.
//! - **Frames**: a node whose frame in the model is rigid with a uniform scale keeps it as a
//!   [`Pose`] in metres, z up; a sheared, mirrored or unevenly scaled node keeps the model's frame
//!   and its geometry is baked into it. Either way a primitive's points in the model are its
//!   node's pose applied to its own points ([`Source::points`]).
//! - **Bounded** (D09.6, architecture M8): [`import_source`] reads bytes only — a GLB, or a glTF
//!   whose buffers and images are data URIs — and never a file, so it runs inside a bounded
//!   worker as the registered method [`METHOD`] ([`method`]). Its answer is [`encode`]d and read
//!   back with [`decode`], which checks every count against the bytes left; the host checks the
//!   digest against the one it computed itself.

use std::collections::BTreeSet;

use lince_scene::doc::{MAX_SCALE_FACTOR, MIN_SCALE, Pose, normalized, rotate};
use lince_scene::model::WorldPos;

use super::{ImportError, MAX_FILE_BYTES, MAX_PACKAGE_BYTES, ModelAsset, base64};
use crate::gpu::Vertex;
use crate::math::{Vec3, linear_to_srgb, mat4_mul_d, oct_encode, pack_rgba8};
use crate::mesh::smooth_normals;
use crate::world::Material;

/// The name of the importer as a worker's registered method (`lince_worker::Method`).
pub const METHOD: &str = "world.import-gltf";
/// The most nodes and primitives one source keeps.
pub const MAX_ELEMENTS: usize = 8_192;
/// The most vertices one source keeps.
pub const MAX_VERTICES: usize = 1 << 22;
/// The deepest node hierarchy read.
const MAX_DEPTH: u32 = 64;
/// The longest name, media type or URI kept, in bytes.
const MAX_TEXT: usize = 1_024;
/// The layout of an encoded source.
const FORMAT: u8 = 1;

/// A BLAKE3 digest.
pub type Digest = [u8; 32];

/// The BLAKE3 digest of `bytes`.
pub fn digest(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}

/// A digest in hexadecimal.
pub fn hex(digest: &Digest) -> String {
    blake3::Hash::from(*digest).to_hex().to_string()
}

/// Which element of a source: a node by its glTF index, or a primitive by its node and its index
/// in the node's mesh. A mesh shared by two nodes gives each node primitives of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementKey {
    Node(u32),
    Primitive { node: u32, primitive: u32 },
}

/// An image of the source, kept by its digest.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub index: u32,
    pub name: Option<String>,
    pub mime: Option<String>,
    /// A file the image names beside the model; `None` when its bytes are inside it.
    pub uri: Option<String>,
    /// Its encoded bytes' length and digest, when they are inside the model.
    pub bytes: u64,
    pub digest: Option<Digest>,
}

/// A texture of the source: an image (and the sampler the file gives it, not kept).
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub index: u32,
    pub name: Option<String>,
    pub image: u32,
}

/// A material's base colour texture and the texture coordinate set it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRef {
    pub texture: u32,
    pub tex_coord: u32,
}

/// A material of the source.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceMaterial {
    pub index: u32,
    pub name: Option<String>,
    /// sRGB, with linear alpha.
    pub colour: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
    pub lit: bool,
    pub base_texture: Option<TextureRef>,
}

/// A triangle primitive of a node: its geometry in the node's frame (metres, z up, the world's
/// winding).
#[derive(Clone, Debug, PartialEq)]
pub struct Primitive {
    /// Its index in its mesh.
    pub index: u32,
    pub mesh: u32,
    pub mesh_name: Option<String>,
    pub material: Option<u32>,
    pub positions: Vec<[f64; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// A node of the source's scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub index: u32,
    pub name: Option<String>,
    pub parent: Option<u32>,
    pub children: Vec<u32>,
    /// Its frame in the model's frame; the identity when its frame is not rigid.
    pub pose: Pose,
    /// Its frame in the model is rigid with a uniform scale (else its geometry is baked).
    pub rigid: bool,
    pub primitives: Vec<Primitive>,
}

/// An imported model with the identity of every element, pinned by the digest of its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub digest: Digest,
    /// The file's length.
    pub bytes: u64,
    /// The scene's root nodes, in order.
    pub roots: Vec<u32>,
    /// The scene's nodes, each before its children.
    pub nodes: Vec<Node>,
    pub materials: Vec<SourceMaterial>,
    pub textures: Vec<Texture>,
    pub images: Vec<Image>,
    /// Primitives not kept: not triangles, or without positions or a whole triangle.
    pub skipped: u32,
}

impl Source {
    pub fn node(&self, index: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.index == index)
    }

    pub fn primitive(&self, node: u32, primitive: u32) -> Option<&Primitive> {
        self.node(node)?
            .primitives
            .iter()
            .find(|p| p.index == primitive)
    }

    /// Primitives kept.
    pub fn primitives(&self) -> usize {
        self.nodes.iter().map(|n| n.primitives.len()).sum()
    }

    /// Every element: each node, then its primitives, in the nodes' order.
    pub fn elements(&self) -> Vec<ElementKey> {
        let mut out = Vec::new();
        for node in &self.nodes {
            out.push(ElementKey::Node(node.index));
            for p in &node.primitives {
                out.push(ElementKey::Primitive {
                    node: node.index,
                    primitive: p.index,
                });
            }
        }
        out
    }

    pub fn material_of(&self, primitive: &Primitive) -> Option<&SourceMaterial> {
        let index = primitive.material?;
        self.materials.iter().find(|m| m.index == index)
    }

    /// The base colour texture a primitive shows, and its image.
    pub fn texture_of(&self, primitive: &Primitive) -> Option<(&Texture, &Image)> {
        let r = self.material_of(primitive)?.base_texture?;
        let texture = self.textures.iter().find(|t| t.index == r.texture)?;
        let image = self.images.iter().find(|i| i.index == texture.image)?;
        Some((texture, image))
    }

    /// A primitive's points in the model's frame.
    pub fn points(node: &Node, primitive: &Primitive) -> Vec<[f64; 3]> {
        primitive
            .positions
            .iter()
            .map(|p| node.pose.apply(*p))
            .collect()
    }

    /// The source as a model for the arena, one mesh per primitive (not merged per material),
    /// with the element each mesh is.
    pub fn asset(&self) -> (ModelAsset, Vec<ElementKey>) {
        let mut materials: Vec<Material> = self
            .materials
            .iter()
            .map(|m| Material {
                lit: m.lit,
                colour: m.colour,
                roughness: m.roughness,
                metallic: m.metallic,
                ..Material::default()
            })
            .collect();
        let fallback = materials.len();
        materials.push(Material::lit([0.8, 0.8, 0.8], 0.6));
        let mut parts = Vec::new();
        let mut keys = Vec::new();
        for node in &self.nodes {
            for p in &node.primitives {
                let vertices: Vec<Vertex> = p
                    .positions
                    .iter()
                    .zip(&p.normals)
                    .zip(&p.uvs)
                    .map(|((at, n), uv)| {
                        let at = node.pose.apply(*at);
                        let turned = rotate(node.pose.rotation, n.map(f64::from));
                        Vertex {
                            pos: at.map(|v| v as f32),
                            normal: oct_encode(
                                Vec3::from_array(turned.map(|v| v as f32)).normalize_or_zero(),
                            ),
                            uv: *uv,
                            colour: pack_rgba8([1.0; 4]),
                        }
                    })
                    .collect();
                let material = p
                    .material
                    .and_then(|m| self.materials.iter().position(|s| s.index == m))
                    .unwrap_or(fallback);
                parts.push((vertices, p.indices.clone(), material));
                keys.push(ElementKey::Primitive {
                    node: node.index,
                    primitive: p.index,
                });
            }
        }
        (ModelAsset::from_parts(parts, materials), keys)
    }
}

/// The inverse of a rigid pose with a uniform scale.
pub fn inverse(pose: &Pose) -> Pose {
    let turn = conjugate(pose.rotation);
    let scale = 1.0 / pose.scale;
    let back = rotate(turn, pose.metres()).map(|v| -v * scale);
    Pose {
        at: WorldPos {
            cell: [0; 3],
            offset: back,
        },
        typed: [None; 3],
        rotation: turn,
        scale,
    }
}

fn conjugate(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn times(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    if n > 0.0 && n.is_finite() {
        times(a, 1.0 / n)
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// glTF's y up to the world's z up.
fn yz(v: [f64; 3]) -> [f64; 3] {
    [v[0], v[2], v[1]]
}

/// The rotation matrix `r(row, column)` as a unit quaternion `[x, y, z, w]`.
fn quaternion(r: impl Fn(usize, usize) -> f64) -> [f64; 4] {
    let trace = r(0, 0) + r(1, 1) + r(2, 2);
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (r(2, 1) - r(1, 2)) / s,
            (r(0, 2) - r(2, 0)) / s,
            (r(1, 0) - r(0, 1)) / s,
            0.25 * s,
        ]
    } else if r(0, 0) > r(1, 1) && r(0, 0) > r(2, 2) {
        let s = (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).sqrt() * 2.0;
        [
            0.25 * s,
            (r(0, 1) + r(1, 0)) / s,
            (r(0, 2) + r(2, 0)) / s,
            (r(2, 1) - r(1, 2)) / s,
        ]
    } else if r(1, 1) > r(2, 2) {
        let s = (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).sqrt() * 2.0;
        [
            (r(0, 1) + r(1, 0)) / s,
            0.25 * s,
            (r(1, 2) + r(2, 1)) / s,
            (r(0, 2) - r(2, 0)) / s,
        ]
    } else {
        let s = (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).sqrt() * 2.0;
        [
            (r(0, 2) + r(2, 0)) / s,
            (r(1, 2) + r(2, 1)) / s,
            0.25 * s,
            (r(1, 0) - r(0, 1)) / s,
        ]
    };
    normalized(q)
}

/// A node's frame in the model, z up, when its glTF matrix `m` (column-major, y up) is rigid with
/// a uniform positive scale: the axis swap is a reflection on both sides, so it keeps the
/// rotation proper.
fn frame(m: &[[f64; 4]; 4]) -> Option<Pose> {
    let column = |j: usize| yz([m[j][0], m[j][1], m[j][2]]);
    // S·M·S: the second and third columns trade places as well.
    let c = [column(0), column(2), column(1)];
    let t = yz([m[3][0], m[3][1], m[3][2]]);
    let length = |v: [f64; 3]| dot(v, v).sqrt();
    let s = length(c[0]);
    if !s.is_finite() || s < MIN_SCALE || s > MAX_SCALE_FACTOR || !t.iter().all(|v| v.is_finite()) {
        return None;
    }
    let near = 1e-4 * s;
    if (length(c[1]) - s).abs() > near || (length(c[2]) - s).abs() > near {
        return None;
    }
    let square = near * s;
    if dot(c[0], c[1]).abs() > square
        || dot(c[0], c[2]).abs() > square
        || dot(c[1], c[2]).abs() > square
        || dot(c[0], cross(c[1], c[2])) <= 0.0
    {
        return None;
    }
    let rotation = quaternion(|row, col| c[col][row] / s);
    Some(Pose {
        at: WorldPos {
            cell: [0; 3],
            offset: t,
        },
        typed: [None; 3],
        rotation,
        scale: s,
    })
}

fn index(i: usize) -> Result<u32, ImportError> {
    u32::try_from(i).map_err(|_| ImportError("The model has too many elements".into()))
}

/// At most `max` bytes of `s`, cut at a character.
fn clip(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    s[..end].to_string()
}

fn text(s: Option<&str>) -> Option<String> {
    s.map(|s| clip(s, MAX_TEXT))
}

/// The bytes of a `data:` URI; `None` for a URI that names a file.
fn data_uri(uri: &str) -> Result<Option<Vec<u8>>, ImportError> {
    let Some(rest) = uri.strip_prefix("data:") else {
        return Ok(None);
    };
    let payload = rest
        .split_once(";base64,")
        .map(|(_, p)| p)
        .ok_or_else(|| ImportError("Unsupported data URI".into()))?;
    base64(payload)
        .map(Some)
        .ok_or_else(|| ImportError("Bad base64 in a data URI".into()))
}

fn buffers(gltf: &gltf::Gltf, file: u64) -> Result<Vec<Vec<u8>>, ImportError> {
    let mut total = file;
    let mut out = Vec::new();
    for b in gltf.document.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => gltf
                .blob
                .clone()
                .ok_or_else(|| ImportError("GLB without its binary chunk".into()))?,
            gltf::buffer::Source::Uri(uri) => data_uri(uri)?.ok_or_else(|| {
                ImportError(
                    "The model refers to files beside it; import a .glb, or a .gltf with its data inside"
                        .into(),
                )
            })?,
        };
        total = total.saturating_add(data.len() as u64);
        if total > MAX_PACKAGE_BYTES {
            return Err(ImportError("Import resources exceed 256 MiB".into()));
        }
        if data.len() < b.length() {
            return Err(ImportError("A buffer is shorter than declared".into()));
        }
        out.push(data);
    }
    Ok(out)
}

fn read_image(image: &gltf::image::Image<'_>, buffers: &[Vec<u8>]) -> Result<Image, ImportError> {
    let (mime, uri, data) = match image.source() {
        gltf::image::Source::View { view, mime_type } => {
            let buffer = buffers
                .get(view.buffer().index())
                .ok_or_else(|| ImportError("An image's buffer is missing".into()))?;
            let start = view.offset();
            let data = start
                .checked_add(view.length())
                .and_then(|end| buffer.get(start..end))
                .ok_or_else(|| ImportError("An image's view leaves its buffer".into()))?;
            (Some(clip(mime_type, MAX_TEXT)), None, Some(data.to_vec()))
        }
        gltf::image::Source::Uri { uri, mime_type } => {
            let data = data_uri(uri)?;
            let mime = mime_type.map(|m| clip(m, MAX_TEXT)).or_else(|| {
                uri.strip_prefix("data:")
                    .and_then(|rest| rest.split_once(';'))
                    .map(|(m, _)| clip(m, MAX_TEXT))
            });
            let named = if data.is_some() {
                None
            } else {
                Some(clip(uri, MAX_TEXT))
            };
            (mime, named, data)
        }
    };
    Ok(Image {
        index: index(image.index())?,
        name: text(image.name()),
        mime,
        uri,
        bytes: data.as_ref().map_or(0, |d| d.len() as u64),
        digest: data.as_deref().map(digest),
    })
}

fn read_material(m: &gltf::Material<'_>, at: usize) -> Result<SourceMaterial, ImportError> {
    let pbr = m.pbr_metallic_roughness();
    let c = pbr.base_color_factor();
    let base_texture = match pbr.base_color_texture() {
        Some(info) => Some(TextureRef {
            texture: index(info.texture().index())?,
            tex_coord: info.tex_coord(),
        }),
        None => None,
    };
    Ok(SourceMaterial {
        index: index(at)?,
        name: text(m.name()),
        colour: [
            linear_to_srgb(c[0]),
            linear_to_srgb(c[1]),
            linear_to_srgb(c[2]),
            c[3],
        ],
        roughness: pbr.roughness_factor(),
        metallic: pbr.metallic_factor(),
        lit: !m.unlit(),
        base_texture,
    })
}

/// What reading the nodes counts against the bounds.
#[derive(Default)]
struct Tally {
    vertices: usize,
    elements: usize,
    skipped: u32,
}

/// The triangle primitives of `mesh` on a node whose glTF matrix is `m` and whose frame is
/// `pose`: each baked into the model's frame as the importer always did, then brought into the
/// node's frame.
fn read_mesh(
    mesh: &gltf::Mesh<'_>,
    m: &[[f64; 4]; 4],
    pose: &Pose,
    buffers: &[Vec<u8>],
    tally: &mut Tally,
) -> Result<Vec<Primitive>, ImportError> {
    let c0 = [m[0][0], m[0][1], m[0][2]];
    let c1 = [m[1][0], m[1][1], m[1][2]];
    let c2 = [m[2][0], m[2][1], m[2][2]];
    let t = [m[3][0], m[3][1], m[3][2]];
    let det = dot(c0, cross(c1, c2));
    let (n0, n1, n2) = (cross(c1, c2), cross(c2, c0), cross(c0, c1));
    let sign = if det < 0.0 { -1.0 } else { 1.0 };
    let back = inverse(pose);
    let turn_back = conjugate(pose.rotation);
    let mut out = Vec::new();
    for prim in mesh.primitives() {
        if prim.mode() != gltf::mesh::Mode::Triangles {
            tally.skipped = tally.skipped.saturating_add(1);
            continue;
        }
        let reader = prim.reader(|b| buffers.get(b.index()).map(|v| v.as_slice()));
        let Some(read) = reader.read_positions() else {
            tally.skipped = tally.skipped.saturating_add(1);
            continue;
        };
        let baked: Vec<[f64; 3]> = read
            .map(|p| {
                let p = p.map(f64::from);
                yz(add(
                    add(add(times(c0, p[0]), times(c1, p[1])), times(c2, p[2])),
                    t,
                ))
            })
            .collect();
        tally.vertices = tally.vertices.saturating_add(baked.len());
        if tally.vertices > MAX_VERTICES {
            return Err(ImportError(
                "The model has more than 4,194,304 vertices".into(),
            ));
        }
        let mut indices: Vec<u32> = match reader.read_indices() {
            Some(i) => i.into_u32().collect(),
            None => (0..index(baked.len())?).collect(),
        };
        indices.truncate(indices.len() / 3 * 3);
        if indices.len() < 3 {
            tally.skipped = tally.skipped.saturating_add(1);
            continue;
        }
        if indices.iter().any(|&i| i as usize >= baked.len()) {
            return Err(ImportError("An index points past its vertices".into()));
        }
        if det >= 0.0 {
            for triangle in indices.chunks_exact_mut(3) {
                triangle.swap(1, 2);
            }
        }
        let normals: Vec<[f64; 3]> = match reader.read_normals() {
            Some(read) => read
                .map(|n| {
                    let n = n.map(f64::from);
                    unit(yz(times(
                        add(add(times(n0, n[0]), times(n1, n[1])), times(n2, n[2])),
                        sign,
                    )))
                })
                .collect(),
            None => {
                let points: Vec<Vec3> = baked
                    .iter()
                    .map(|p| Vec3::from_array(p.map(|v| v as f32)))
                    .collect();
                smooth_normals(&points, &indices)
                    .into_iter()
                    .map(|n| n.to_array().map(f64::from))
                    .collect()
            }
        };
        if normals.len() != baked.len() {
            return Err(ImportError(
                "A primitive's normals do not match its points".into(),
            ));
        }
        let mut uvs: Vec<[f32; 2]> = reader
            .read_tex_coords(0)
            .map(|t| t.into_f32().collect())
            .unwrap_or_default();
        uvs.resize(baked.len(), [0.0; 2]);
        tally.elements = tally.elements.saturating_add(1);
        if tally.elements > MAX_ELEMENTS {
            return Err(ImportError(
                "The model has more than 8,192 nodes and primitives".into(),
            ));
        }
        out.push(Primitive {
            index: index(prim.index())?,
            mesh: index(mesh.index())?,
            mesh_name: text(mesh.name()),
            material: prim.material().index().map(index).transpose()?,
            positions: baked.iter().map(|p| back.apply(*p)).collect(),
            normals: normals
                .iter()
                .map(|n| rotate(turn_back, *n).map(|v| v as f32))
                .collect(),
            uvs,
            indices,
        });
    }
    Ok(out)
}

const IDENTITY4: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Imports a glTF or GLB document from its bytes alone, keeping every element (see the module).
pub fn import_source(bytes: &[u8]) -> Result<Source, ImportError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ImportError("Import file exceeds 128 MiB".into()));
    }
    let gltf = gltf::Gltf::from_slice(bytes)
        .map_err(|e| ImportError(format!("Not a glTF 2.0 model: {e}")))?;
    let buffers = buffers(&gltf, bytes.len() as u64)?;
    let doc = &gltf.document;
    let images = doc
        .images()
        .map(|image| read_image(&image, &buffers))
        .collect::<Result<Vec<_>, _>>()?;
    let mut textures = Vec::new();
    for t in doc.textures() {
        textures.push(Texture {
            index: index(t.index())?,
            name: text(t.name()),
            image: index(t.source().index())?,
        });
    }
    let mut materials = Vec::new();
    for m in doc.materials() {
        if let Some(at) = m.index() {
            materials.push(read_material(&m, at)?);
        }
    }
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .ok_or_else(|| ImportError("The model has no scene".into()))?;
    let mut tally = Tally::default();
    let mut seen = BTreeSet::new();
    let mut roots = Vec::new();
    let mut nodes = Vec::new();
    let mut stack: Vec<(gltf::Node<'_>, [[f64; 4]; 4], Option<u32>, u32)> = scene
        .nodes()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|n| (n, IDENTITY4, None, 0))
        .collect();
    while let Some((node, above, parent, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(ImportError("The node hierarchy is too deep".into()));
        }
        let id = index(node.index())?;
        if !seen.insert(id) {
            return Err(ImportError("A node appears twice in the hierarchy".into()));
        }
        tally.elements = tally.elements.saturating_add(1);
        if tally.elements > MAX_ELEMENTS {
            return Err(ImportError(
                "The model has more than 8,192 nodes and primitives".into(),
            ));
        }
        let own = node.transform().matrix().map(|c| c.map(f64::from));
        let matrix = mat4_mul_d(&above, &own);
        let children: Vec<gltf::Node<'_>> = node.children().collect();
        let child_ids = children
            .iter()
            .map(|c| index(c.index()))
            .collect::<Result<Vec<_>, _>>()?;
        for child in children.into_iter().rev() {
            stack.push((child, matrix, Some(id), depth.saturating_add(1)));
        }
        if parent.is_none() {
            roots.push(id);
        }
        let (pose, rigid) = match frame(&matrix) {
            Some(pose) => (pose, true),
            None => (Pose::IDENTITY, false),
        };
        let primitives = match node.mesh() {
            Some(mesh) => read_mesh(&mesh, &matrix, &pose, &buffers, &mut tally)?,
            None => Vec::new(),
        };
        nodes.push(Node {
            index: id,
            name: text(node.name()),
            parent,
            children: child_ids,
            pose,
            rigid,
            primitives,
        });
    }
    if tally.vertices == 0 {
        return Err(ImportError("The model has no triangles".into()));
    }
    Ok(Source {
        digest: digest(bytes),
        bytes: bytes.len() as u64,
        roots,
        nodes,
        materials,
        textures,
        images,
        skipped: tally.skipped,
    })
}

/// The importer as a worker's registered method: the model's bytes in, its encoded [`Source`]
/// out. It needs no file, socket or other process.
pub fn method(input: &[u8], _parameters: &[u8]) -> Result<Vec<u8>, String> {
    let source = import_source(input).map_err(|e| e.0)?;
    Ok(encode(&source))
}

struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn count(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn text(&mut self, s: &str) {
        self.count(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
    fn opt_text(&mut self, s: &Option<String>) {
        match s {
            None => self.u8(0),
            Some(s) => {
                self.u8(1);
                self.text(s);
            }
        }
    }
    fn opt_u32(&mut self, v: Option<u32>) {
        match v {
            None => self.u8(0),
            Some(v) => {
                self.u8(1);
                self.u32(v);
            }
        }
    }
    fn pose(&mut self, p: &Pose) {
        for v in p.metres() {
            self.f64(v);
        }
        for v in p.rotation {
            self.f64(v);
        }
        self.f64(p.scale);
    }
}

/// The source in the worker's answer.
pub fn encode(source: &Source) -> Vec<u8> {
    let mut w = Out(Vec::new());
    w.u8(FORMAT);
    w.0.extend_from_slice(&source.digest);
    w.u64(source.bytes);
    w.u32(source.skipped);
    w.count(source.roots.len());
    for r in &source.roots {
        w.u32(*r);
    }
    w.count(source.images.len());
    for i in &source.images {
        w.u32(i.index);
        w.opt_text(&i.name);
        w.opt_text(&i.mime);
        w.opt_text(&i.uri);
        w.u64(i.bytes);
        match &i.digest {
            None => w.u8(0),
            Some(d) => {
                w.u8(1);
                w.0.extend_from_slice(d);
            }
        }
    }
    w.count(source.textures.len());
    for t in &source.textures {
        w.u32(t.index);
        w.opt_text(&t.name);
        w.u32(t.image);
    }
    w.count(source.materials.len());
    for m in &source.materials {
        w.u32(m.index);
        w.opt_text(&m.name);
        for v in m.colour {
            w.f32(v);
        }
        w.f32(m.roughness);
        w.f32(m.metallic);
        w.u8(u8::from(m.lit));
        match m.base_texture {
            None => w.u8(0),
            Some(r) => {
                w.u8(1);
                w.u32(r.texture);
                w.u32(r.tex_coord);
            }
        }
    }
    w.count(source.nodes.len());
    for n in &source.nodes {
        w.u32(n.index);
        w.opt_text(&n.name);
        w.opt_u32(n.parent);
        w.count(n.children.len());
        for c in &n.children {
            w.u32(*c);
        }
        w.pose(&n.pose);
        w.u8(u8::from(n.rigid));
        w.count(n.primitives.len());
        for p in &n.primitives {
            w.u32(p.index);
            w.u32(p.mesh);
            w.opt_text(&p.mesh_name);
            w.opt_u32(p.material);
            w.count(p.positions.len());
            for v in p.positions.iter().flatten() {
                w.f64(*v);
            }
            w.count(p.normals.len());
            for v in p.normals.iter().flatten() {
                w.f32(*v);
            }
            w.count(p.uvs.len());
            for v in p.uvs.iter().flatten() {
                w.f32(*v);
            }
            w.count(p.indices.len());
            for i in &p.indices {
                w.u32(*i);
            }
        }
    }
    w.0
}

struct In<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let bytes: &'a [u8] = self.bytes;
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= bytes.len())
            .ok_or("the answer ends early")?;
        let out = &bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.array::<1>()?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_le_bytes(self.array()?))
    }
    fn flag(&mut self) -> Result<bool, String> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("the answer has a bad flag".into()),
        }
    }
    /// A count of items of at least `item` bytes each, which the bytes left can hold.
    fn count(&mut self, item: usize) -> Result<usize, String> {
        let n = self.u32()? as usize;
        if n.saturating_mul(item.max(1)) > self.bytes.len().saturating_sub(self.at) {
            return Err("a count exceeds the answer".into());
        }
        Ok(n)
    }
    fn text(&mut self) -> Result<String, String> {
        let n = self.count(1)?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "a name is not UTF-8".to_string())
    }
    fn opt_text(&mut self) -> Result<Option<String>, String> {
        if self.flag()? {
            self.text().map(Some)
        } else {
            Ok(None)
        }
    }
    fn opt_u32(&mut self) -> Result<Option<u32>, String> {
        if self.flag()? {
            self.u32().map(Some)
        } else {
            Ok(None)
        }
    }
    fn pose(&mut self) -> Result<Pose, String> {
        let offset = [self.f64()?, self.f64()?, self.f64()?];
        let rotation = [self.f64()?, self.f64()?, self.f64()?, self.f64()?];
        let scale = self.f64()?;
        let pose = Pose {
            at: WorldPos {
                cell: [0; 3],
                offset,
            },
            typed: [None; 3],
            rotation,
            scale,
        };
        if pose.valid() {
            Ok(pose)
        } else {
            Err("a node's frame is not a valid pose".into())
        }
    }
}

/// Reads a worker's answer back, refusing one cut short, padded, or whose geometry does not hold
/// together.
pub fn decode(answer: &[u8]) -> Result<Source, String> {
    let mut r = In {
        bytes: answer,
        at: 0,
    };
    if r.u8()? != FORMAT {
        return Err("the answer is of another layout".into());
    }
    let digest: Digest = r.array()?;
    let bytes = r.u64()?;
    let skipped = r.u32()?;
    let n = r.count(4)?;
    let mut roots = Vec::with_capacity(n);
    for _ in 0..n {
        roots.push(r.u32()?);
    }
    let n = r.count(16)?;
    let mut images = Vec::with_capacity(n);
    for _ in 0..n {
        let index = r.u32()?;
        let name = r.opt_text()?;
        let mime = r.opt_text()?;
        let uri = r.opt_text()?;
        let length = r.u64()?;
        let digest = if r.flag()? {
            Some(r.array::<32>()?)
        } else {
            None
        };
        images.push(Image {
            index,
            name,
            mime,
            uri,
            bytes: length,
            digest,
        });
    }
    let n = r.count(9)?;
    let mut textures = Vec::with_capacity(n);
    for _ in 0..n {
        let index = r.u32()?;
        let name = r.opt_text()?;
        let image = r.u32()?;
        textures.push(Texture { index, name, image });
    }
    let n = r.count(30)?;
    let mut materials = Vec::with_capacity(n);
    for _ in 0..n {
        let index = r.u32()?;
        let name = r.opt_text()?;
        let colour = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let roughness = r.f32()?;
        let metallic = r.f32()?;
        let lit = r.flag()?;
        let base_texture = if r.flag()? {
            let texture = r.u32()?;
            let tex_coord = r.u32()?;
            Some(TextureRef { texture, tex_coord })
        } else {
            None
        };
        materials.push(SourceMaterial {
            index,
            name,
            colour,
            roughness,
            metallic,
            lit,
            base_texture,
        });
    }
    let n = r.count(80)?;
    let mut nodes = Vec::with_capacity(n);
    for _ in 0..n {
        let index = r.u32()?;
        let name = r.opt_text()?;
        let parent = r.opt_u32()?;
        let k = r.count(4)?;
        let mut children = Vec::with_capacity(k);
        for _ in 0..k {
            children.push(r.u32()?);
        }
        let pose = r.pose()?;
        let rigid = r.flag()?;
        let k = r.count(26)?;
        let mut primitives = Vec::with_capacity(k);
        for _ in 0..k {
            let index = r.u32()?;
            let mesh = r.u32()?;
            let mesh_name = r.opt_text()?;
            let material = r.opt_u32()?;
            let v = r.count(24)?;
            let mut positions = Vec::with_capacity(v);
            for _ in 0..v {
                positions.push([r.f64()?, r.f64()?, r.f64()?]);
            }
            let v = r.count(12)?;
            let mut normals = Vec::with_capacity(v);
            for _ in 0..v {
                normals.push([r.f32()?, r.f32()?, r.f32()?]);
            }
            let v = r.count(8)?;
            let mut uvs = Vec::with_capacity(v);
            for _ in 0..v {
                uvs.push([r.f32()?, r.f32()?]);
            }
            let v = r.count(4)?;
            let mut indices = Vec::with_capacity(v);
            for _ in 0..v {
                indices.push(r.u32()?);
            }
            if normals.len() != positions.len()
                || uvs.len() != positions.len()
                || indices.len() < 3
                || indices.len() % 3 != 0
                || indices.iter().any(|&i| i as usize >= positions.len())
            {
                return Err("a primitive's geometry does not hold together".into());
            }
            primitives.push(Primitive {
                index,
                mesh,
                mesh_name,
                material,
                positions,
                normals,
                uvs,
                indices,
            });
        }
        nodes.push(Node {
            index,
            name,
            parent,
            children,
            pose,
            rigid,
            primitives,
        });
    }
    if r.at != answer.len() {
        return Err("the answer goes on after its end".into());
    }
    let known: BTreeSet<u32> = nodes.iter().map(|n| n.index).collect();
    if known.len() != nodes.len()
        || nodes.iter().any(|n| {
            n.parent.is_some_and(|p| !known.contains(&p))
                || n.children.iter().any(|c| !known.contains(c))
        })
        || roots.iter().any(|r| !known.contains(r))
    {
        return Err("the answer's nodes do not form one hierarchy".into());
    }
    Ok(Source {
        digest,
        bytes,
        roots,
        nodes,
        materials,
        textures,
        images,
        skipped,
    })
}

/// The file name of the bundled fixture.
pub const FIXTURE_NAME: &str = "kiosk.gltf";

/// Two 1 × 1 PNG images (70 bytes each: 96 base64 characters, two of them padding), as base64.
const TILES_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const SIGN_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(c.get(1).copied().unwrap_or(0)) << 8
            | u32::from(c.get(2).copied().unwrap_or(0));
        for k in 0..4usize {
            if k <= c.len() {
                s.push(char::from(T[((n >> (18 - 6 * k)) & 63) as usize]));
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// The bundled fixture, generated here (no asset is downloaded): a kiosk of five nodes — Kiosk,
/// and below it Roof (two primitives: Tiles, textured, and Painted wood), Counter, Sign (turned a
/// quarter about glTF's up axis, textured with a second image) and, below Roof, Lamp (scaled
/// unevenly, so its geometry is baked). Counter and Lamp share one mesh. Every primitive is the
/// same unit quad, placed by its node. The bytes are the same on every call.
pub fn fixture() -> Vec<u8> {
    let mut buffer = Vec::with_capacity(140);
    for v in [
        0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, // positions
        0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, // normals
        0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, // uvs
    ] {
        buffer.extend_from_slice(&v.to_le_bytes());
    }
    for i in [0u16, 1, 2, 0, 2, 3] {
        buffer.extend_from_slice(&i.to_le_bytes());
    }
    let data = base64_encode(&buffer);
    let attrs = r#""attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"indices":3"#;
    format!(
        r#"{{"asset":{{"version":"2.0","generator":"Lince stage 076 fixture"}},
"scene":0,"scenes":[{{"name":"Kiosk","nodes":[0]}}],
"nodes":[
{{"name":"Kiosk","children":[1,2,3]}},
{{"name":"Roof","mesh":0,"translation":[0,2.5,0],"children":[4]}},
{{"name":"Counter","mesh":1,"translation":[0,0,0.5]}},
{{"name":"Sign","mesh":2,"translation":[0,3,0],"rotation":[0,0.70710677,0,0.70710677]}},
{{"name":"Lamp","mesh":1,"translation":[0.5,-0.5,0.5],"scale":[0.2,1,0.2]}}],
"meshes":[
{{"name":"Roof","primitives":[{{{attrs},"material":0}},{{{attrs},"material":1}}]}},
{{"name":"Post","primitives":[{{{attrs},"material":1}}]}},
{{"name":"Sign board","primitives":[{{{attrs},"material":2}}]}}],
"materials":[
{{"name":"Tiles","pbrMetallicRoughness":{{"baseColorFactor":[0.8,0.3,0.2,1.0],"baseColorTexture":{{"index":0}},"metallicFactor":0.0,"roughnessFactor":0.7}}}},
{{"name":"Painted wood","pbrMetallicRoughness":{{"baseColorFactor":[0.3,0.5,0.3,1.0],"metallicFactor":0.0,"roughnessFactor":0.6}}}},
{{"name":"Sign face","pbrMetallicRoughness":{{"baseColorTexture":{{"index":1}},"metallicFactor":0.0,"roughnessFactor":0.5}}}}],
"textures":[{{"name":"Tiles","source":0}},{{"name":"Sign face","source":1}}],
"images":[{{"name":"tiles.png","uri":"data:image/png;base64,{TILES_PNG}"}},{{"name":"sign.png","uri":"data:image/png;base64,{SIGN_PNG}"}}],
"accessors":[
{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},
{{"bufferView":1,"componentType":5126,"count":4,"type":"VEC3"}},
{{"bufferView":2,"componentType":5126,"count":4,"type":"VEC2"}},
{{"bufferView":3,"componentType":5123,"count":6,"type":"SCALAR"}}],
"bufferViews":[
{{"buffer":0,"byteOffset":0,"byteLength":48,"target":34962}},
{{"buffer":0,"byteOffset":48,"byteLength":48,"target":34962}},
{{"buffer":0,"byteOffset":96,"byteLength":32,"target":34962}},
{{"buffer":0,"byteOffset":128,"byteLength":12,"target":34963}}],
"buffers":[{{"byteLength":140,"uri":"data:application/octet-stream;base64,{data}"}}]}}"#
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    /// Completion check 2 of stage 076, on the importer: every node and primitive of the fixture
    /// keeps an element of its own, with its material's texture; a mesh two nodes share gives each
    /// its own primitive; the identities are the same on a second import.
    #[test]
    fn every_node_and_primitive_keeps_its_own_element_and_texture() {
        let bytes = fixture();
        let source = import_source(&bytes).expect("imported");
        assert_eq!(source.digest, digest(&bytes));
        assert_eq!(source.nodes.len(), 5);
        assert_eq!(source.primitives(), 5);
        assert_eq!(source.roots, vec![0]);
        assert_eq!(source.skipped, 0);
        let order: Vec<u32> = source.nodes.iter().map(|n| n.index).collect();
        assert_eq!(order, vec![0, 1, 4, 2, 3], "each node before its children");
        let elements = source.elements();
        assert_eq!(elements.len(), 10);
        let distinct: BTreeSet<ElementKey> = elements.iter().copied().collect();
        assert_eq!(distinct.len(), 10);
        assert_eq!(import_source(&bytes).expect("again").elements(), elements);

        let roof = source.node(1).expect("roof");
        assert_eq!(roof.name.as_deref(), Some("Roof"));
        assert_eq!(roof.children, vec![4]);
        assert_eq!(roof.primitives.len(), 2);
        let (counter, lamp) = (
            source.primitive(2, 0).expect("counter"),
            source.primitive(4, 0).expect("lamp"),
        );
        assert_eq!(
            (counter.mesh, lamp.mesh),
            (1, 1),
            "one mesh, two primitives"
        );
        assert!(source.node(2).expect("counter").rigid);
        assert!(
            !source.node(4).expect("lamp").rigid,
            "unevenly scaled: baked"
        );

        let tiles = source.primitive(1, 0).expect("tiles");
        let (texture, image) = source.texture_of(tiles).expect("textured");
        assert_eq!(texture.name.as_deref(), Some("Tiles"));
        assert_eq!(image.mime.as_deref(), Some("image/png"));
        // 96 base64 characters with two of padding: 96 / 4 × 3 − 2 = 70 bytes.
        assert_eq!(image.bytes, 70);
        assert!(image.uri.is_none());
        let sign = source.primitive(3, 0).expect("sign");
        let (other, other_image) = source.texture_of(sign).expect("textured");
        assert_eq!(other.name.as_deref(), Some("Sign face"));
        assert_ne!(image.digest, other_image.digest);
        assert!(image.digest.is_some());
        assert!(
            source
                .texture_of(source.primitive(1, 1).expect("trim"))
                .is_none()
        );
        assert_eq!(tiles.uvs.len(), tiles.positions.len());
    }

    /// The frames: a primitive's points in the model are those of the flattening importer, z up;
    /// the turned sign's frame is rigid and its points keep their place.
    #[test]
    fn points_in_the_model_match_the_baked_geometry() {
        let source = import_source(&fixture()).expect("imported");
        let roof = source.node(1).expect("roof");
        assert!(close(roof.pose.metres(), [0.0, 0.0, 2.5]), "glTF y is z");
        let points = Source::points(roof, &roof.primitives[0]);
        // The quad stands in glTF's x–y plane: its corner (1, 1, 0) is world (1, 0, 3.5).
        assert!(
            points.iter().any(|p| close(*p, [1.0, 0.0, 3.5])),
            "{points:?}"
        );
        assert!(points.iter().any(|p| close(*p, [0.0, 0.0, 2.5])));
        let sign = source.node(3).expect("sign");
        assert!(sign.rigid);
        // glTF (1, 0, 0) turned a quarter about +y is (0, 0, -1); at y = 3, that is world
        // (0, -1, 3).
        let points = Source::points(sign, &sign.primitives[0]);
        assert!(
            points.iter().any(|p| close(*p, [0.0, -1.0, 3.0])),
            "{points:?}"
        );
        let lamp = source.node(4).expect("lamp");
        let points = Source::points(lamp, &lamp.primitives[0]);
        // glTF (1, 1, 0) scaled (0.2, 1, 0.2), moved (0.5, 2.0, 0.5): world (0.7, 0.5, 3.0).
        assert!(
            points.iter().any(|p| close(*p, [0.7, 0.5, 3.0])),
            "{points:?}"
        );
        let (asset, keys) = source.asset();
        assert_eq!(asset.meshes.len(), 5, "one mesh per primitive");
        assert_eq!(keys.len(), 5);
        assert_eq!(
            asset.meshes[0].material, 0,
            "Roof · Tiles keeps its material"
        );
    }

    #[test]
    fn the_answer_reads_back_and_a_damaged_one_is_refused() {
        let bytes = fixture();
        let answer = method(&bytes, &[]).expect("answered");
        let source = decode(&answer).expect("read back");
        assert_eq!(source, import_source(&bytes).expect("imported"));
        assert!(decode(&answer[..answer.len() - 1]).is_err());
        let mut padded = answer.clone();
        padded.push(0);
        assert!(decode(&padded).is_err());
        assert!(method(b"{}", &[]).is_err());
        let external = String::from_utf8(bytes)
            .expect("text")
            .replace("data:application/octet-stream;base64,", "kiosk.bin#");
        assert!(
            import_source(external.as_bytes()).is_err(),
            "no file is read"
        );
    }
}
