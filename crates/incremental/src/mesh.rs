//! A triangle mesh with stable face ids, read from a stage 01 glTF fixture, and its first
//! operators, each returning the map from old faces to new ones (INC.T03, R0148).
//!
//! A face's id is not its index: a reordering moves faces in the buffers and keeps every id, so
//! a selection of ids is untouched by it. Ids are never reused within one mesh's lineage.

use std::fmt;

use crate::correspond::ElementMap;
use crate::placements::Aabb;

/// Triangles over shared positions, each with a stable id.
#[derive(Clone, PartialEq, Debug)]
pub struct Mesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// One stable id per triangle.
    pub face_ids: Vec<u32>,
    /// The next id no face of this lineage has had.
    pub next_id: u32,
}

/// An operator's result with its element map.
#[derive(Clone, PartialEq, Debug)]
pub struct Mapped<T> {
    pub result: T,
    pub map: ElementMap,
}

/// Why a glTF binary could not be read as a mesh.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GlbError(pub &'static str);

impl fmt::Display for GlbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for GlbError {}

const GLB_MAGIC: u32 = 0x4654_6C67;
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;
const FLOAT: u64 = 5126;
const UNSIGNED_BYTE: u64 = 5121;
const UNSIGNED_SHORT: u64 = 5123;
const UNSIGNED_INT: u64 = 5125;
const ENCODING: &[u8; 5] = b"LMSH1";

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn le_f32(bytes: &[u8], at: usize) -> Option<f32> {
    le_u32(bytes, at).map(f32::from_bits)
}

fn le_f64(bytes: &[u8], at: usize) -> Option<f64> {
    let slice = bytes.get(at..at.checked_add(8)?)?;
    Some(f64::from_le_bytes(slice.try_into().ok()?))
}

/// Where an accessor's elements start in the binary chunk, how far apart they are and how many.
struct Accessor {
    start: usize,
    stride: usize,
    count: usize,
    component: u64,
}

fn accessor(json: &serde_json::Value, index: u64, size: usize) -> Result<Accessor, GlbError> {
    let accessor = &json["accessors"][index as usize];
    let count = accessor["count"]
        .as_u64()
        .ok_or(GlbError("an accessor has no count"))? as usize;
    let component = accessor["componentType"]
        .as_u64()
        .ok_or(GlbError("an accessor has no component type"))?;
    let view_index = accessor["bufferView"]
        .as_u64()
        .ok_or(GlbError("an accessor has no buffer view"))?;
    let view = &json["bufferViews"][view_index as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = view["byteStride"].as_u64().map_or(size, |s| s as usize);
    Ok(Accessor {
        start,
        stride,
        count,
        component,
    })
}

impl Mesh {
    /// A mesh whose faces have the ids `0..n`.
    pub fn new(positions: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> Mesh {
        let count = u32::try_from(triangles.len()).unwrap_or(u32::MAX);
        Mesh {
            positions,
            triangles,
            face_ids: (0..count).collect(),
            next_id: count,
        }
    }

    /// The first primitive of the first mesh of a glTF binary, in its own local units: node
    /// transforms are not applied.
    pub fn from_glb(bytes: &[u8]) -> Result<Mesh, GlbError> {
        if le_u32(bytes, 0) != Some(GLB_MAGIC) || le_u32(bytes, 4) != Some(2) {
            return Err(GlbError("not a glTF 2 binary"));
        }
        let json_len = le_u32(bytes, 12).ok_or(GlbError("no JSON chunk"))? as usize;
        if le_u32(bytes, 16) != Some(CHUNK_JSON) {
            return Err(GlbError("the first chunk is not JSON"));
        }
        let json_bytes = bytes
            .get(20..20 + json_len)
            .ok_or(GlbError("the JSON chunk is cut short"))?;
        let json: serde_json::Value = serde_json::from_slice(json_bytes)
            .map_err(|_| GlbError("the JSON chunk is not JSON"))?;
        let bin_at = 20 + json_len;
        let bin_len = le_u32(bytes, bin_at).ok_or(GlbError("no binary chunk"))? as usize;
        if le_u32(bytes, bin_at + 4) != Some(CHUNK_BIN) {
            return Err(GlbError("the second chunk is not binary"));
        }
        let bin = bytes
            .get(bin_at + 8..bin_at + 8 + bin_len)
            .ok_or(GlbError("the binary chunk is cut short"))?;

        let primitive = &json["meshes"][0]["primitives"][0];
        let position_index = primitive["attributes"]["POSITION"]
            .as_u64()
            .ok_or(GlbError("the primitive has no positions"))?;
        let positions = accessor(&json, position_index, 12)?;
        if positions.component != FLOAT {
            return Err(GlbError("positions are not 32-bit floats"));
        }
        let mut points = Vec::with_capacity(positions.count);
        for i in 0..positions.count {
            let at = positions.start + i * positions.stride;
            let point = [le_f32(bin, at), le_f32(bin, at + 4), le_f32(bin, at + 8)];
            let [Some(x), Some(y), Some(z)] = point else {
                return Err(GlbError("a position lies outside the binary chunk"));
            };
            points.push([f64::from(x), f64::from(y), f64::from(z)]);
        }

        let index_index = primitive["indices"]
            .as_u64()
            .ok_or(GlbError("the primitive has no indices"))?;
        let probe = accessor(&json, index_index, 4)?;
        let size = match probe.component {
            UNSIGNED_BYTE => 1,
            UNSIGNED_SHORT => 2,
            UNSIGNED_INT => 4,
            _ => return Err(GlbError("indices are not unsigned integers")),
        };
        let indices = accessor(&json, index_index, size)?;
        let mut flat = Vec::with_capacity(indices.count);
        for i in 0..indices.count {
            let at = indices.start + i * indices.stride;
            let index = match size {
                1 => bin.get(at).map(|b| u32::from(*b)),
                2 => bin
                    .get(at..at + 2)
                    .map(|b| u32::from(u16::from_le_bytes([b[0], b[1]]))),
                _ => le_u32(bin, at),
            };
            let index = index.ok_or(GlbError("an index lies outside the binary chunk"))?;
            if index as usize >= points.len() {
                return Err(GlbError("an index names no position"));
            }
            flat.push(index);
        }
        let (triangles, rest) = flat.as_chunks::<3>();
        if !rest.is_empty() {
            return Err(GlbError("the index count is not a multiple of three"));
        }
        let triangles = triangles.to_vec();
        Ok(Mesh::new(points, triangles))
    }

    /// Where the face with stable id `id` is in the buffers.
    pub fn face(&self, id: u32) -> Option<usize> {
        self.face_ids.iter().position(|&f| f == id)
    }

    pub fn bounds(&self) -> Aabb {
        let mut out = Aabb::EMPTY;
        for p in &self.positions {
            out = out.union(&Aabb { min: *p, max: *p });
        }
        out
    }

    /// The stored bytes: a tag, the counts, then positions, triangles and ids, little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            ENCODING.len() + 12 + self.positions.len() * 24 + self.triangles.len() * 16,
        );
        out.extend_from_slice(ENCODING);
        out.extend_from_slice(&(self.positions.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.triangles.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.next_id.to_le_bytes());
        for p in &self.positions {
            for c in p {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        for (t, id) in self.triangles.iter().zip(&self.face_ids) {
            for v in t {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&id.to_le_bytes());
        }
        out
    }

    /// Reads [`Mesh::encode`]'s bytes back.
    pub fn decode(bytes: &[u8]) -> Option<Mesh> {
        if bytes.get(..ENCODING.len())? != ENCODING {
            return None;
        }
        let mut at = ENCODING.len();
        let vertices = le_u32(bytes, at)? as usize;
        let faces = le_u32(bytes, at + 4)? as usize;
        let next_id = le_u32(bytes, at + 8)?;
        at += 12;
        let mut positions = Vec::with_capacity(vertices.min(bytes.len() / 24));
        for _ in 0..vertices {
            positions.push([
                le_f64(bytes, at)?,
                le_f64(bytes, at + 8)?,
                le_f64(bytes, at + 16)?,
            ]);
            at += 24;
        }
        let mut triangles = Vec::with_capacity(faces.min(bytes.len() / 16));
        let mut face_ids = Vec::with_capacity(triangles.capacity());
        for _ in 0..faces {
            triangles.push([
                le_u32(bytes, at)?,
                le_u32(bytes, at + 4)?,
                le_u32(bytes, at + 8)?,
            ]);
            face_ids.push(le_u32(bytes, at + 12)?);
            at += 16;
        }
        (at == bytes.len()).then_some(Mesh {
            positions,
            triangles,
            face_ids,
            next_id,
        })
    }
}

/// Puts the faces in the order `order` gives (a permutation of face indices). Every id survives:
/// the map is the identity. `None` when `order` is not a permutation.
pub fn reorder_faces(mesh: &Mesh, order: &[usize]) -> Option<Mapped<Mesh>> {
    let n = mesh.triangles.len();
    let mut seen = vec![false; n];
    for &i in order {
        if i >= n || std::mem::replace(&mut seen[i], true) {
            return None;
        }
    }
    if order.len() != n {
        return None;
    }
    let result = Mesh {
        positions: mesh.positions.clone(),
        triangles: order.iter().map(|&i| mesh.triangles[i]).collect(),
        face_ids: order.iter().map(|&i| mesh.face_ids[i]).collect(),
        next_id: mesh.next_id,
    };
    Some(Mapped {
        map: ElementMap::identity(mesh.face_ids.iter().copied()),
        result,
    })
}

/// Splits the face `id` into three around its centroid. The three pieces get new ids; every
/// other face keeps its own. `None` when no face has that id.
pub fn split_face(mesh: &Mesh, id: u32) -> Option<Mapped<Mesh>> {
    let at = mesh.face(id)?;
    let [a, b, c] = mesh.triangles[at];
    let corners = [a, b, c].map(|v| mesh.positions[v as usize]);
    let centroid = std::array::from_fn(|k| (corners[0][k] + corners[1][k] + corners[2][k]) / 3.0);
    let mut result = mesh.clone();
    let middle = u32::try_from(result.positions.len()).ok()?;
    result.positions.push(centroid);
    let pieces = [mesh.next_id, mesh.next_id + 1, mesh.next_id + 2];
    result.next_id = mesh.next_id + 3;
    result.triangles[at] = [a, b, middle];
    result.face_ids[at] = pieces[0];
    result.triangles.extend([[b, c, middle], [c, a, middle]]);
    result.face_ids.extend([pieces[1], pieces[2]]);

    let mut map = ElementMap::new();
    for &face in &mesh.face_ids {
        if face == id {
            map.split(face, &pieces);
        } else {
            map.keep(face);
        }
    }
    Some(Mapped { result, map })
}
