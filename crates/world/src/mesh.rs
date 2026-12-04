//! Meshes in one shared vertex and index arena (C9.1), each with a chain of detail levels.
//!
//! The arena is the CPU side of two GPU buffers the Stage owns: [`Vertex`] records pulled by
//! `vertex_index`, and `u32` indices. A mesh is a vertex range and, per level, an index range;
//! levels may share their vertices (a simplified level indexes a subset of the full level's
//! vertices) or bring their own (`vertex_offset` per level). The Stage uploads new ranges through
//! its staged copies under the per-frame budget (C7); a mesh is drawn once its last range has
//! been handed over, since copies at the head of a frame precede that frame's passes (G3).

use crate::gpu::Vertex;
use crate::math::{Vec3, oct_encode, pack_rgba8};
use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;

/// Detail levels a mesh can carry.
pub const MAX_LEVELS: usize = 4;

/// A mesh's handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u32);

impl MeshId {
    pub const NONE: MeshId = MeshId(u32::MAX);
}

impl Default for MeshId {
    fn default() -> MeshId {
        MeshId::NONE
    }
}

/// A bounding sphere in the mesh's own coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sphere {
    pub centre: Vec3,
    pub radius: f32,
}

impl Sphere {
    /// A sphere around points: the centre of their box, the largest distance from it.
    pub fn around(points: impl Iterator<Item = Vec3> + Clone) -> Sphere {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in points.clone() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        if lo.x > hi.x {
            return Sphere::default();
        }
        let centre = (lo + hi) * 0.5;
        let radius = points
            .map(|p| (p - centre).length_squared())
            .fold(0.0, f32::max)
            .sqrt();
        Sphere { centre, radius }
    }
}

/// One detail level: an indexed draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshLevel {
    pub first_index: u32,
    pub index_count: u32,
    pub vertex_offset: i32,
    /// Largest distance between this level's surface and the full mesh, in the mesh's units.
    pub error: f32,
}

/// A mesh in the arena.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub levels: [MeshLevel; MAX_LEVELS],
    pub n_levels: u8,
    pub bounds: Sphere,
    pub vertices: Range<u32>,
    pub indices: Range<u32>,
    /// Every range has been handed to the Stage: the mesh may be drawn.
    pub ready: bool,
    /// A terrain tile: one 65 × 65 vertex grid drawn with the shared stitched index sets
    /// ([`Meshes::terrain_indices`]); `levels[k].error` holds level k's error.
    pub terrain: bool,
}

impl Mesh {
    pub fn level(&self, k: usize) -> &MeshLevel {
        &self.levels[k.min(self.n_levels.saturating_sub(1) as usize)]
    }

    /// The coarsest level whose error, seen at `dist` with `px_per_unit_at_unit_distance` pixels per
    /// unit at unit distance, stays within `tolerance_px`; `scale` is the object's largest scale.
    #[inline]
    pub fn pick(&self, dist: f32, focal_px: f32, scale: f32, tolerance_px: f32) -> usize {
        let limit = tolerance_px * dist / (focal_px * scale.max(1e-6));
        let mut k = 0;
        while k + 1 < self.n_levels as usize && self.levels[k + 1].error <= limit {
            k += 1;
        }
        k
    }
}

/// A mesh before it enters the arena.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Per level: its index range within `indices`, its first vertex within `vertices` (levels
    /// that share vertices give the same), and its error.
    pub levels: Vec<LevelData>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LevelData {
    pub indices: (u32, u32),
    pub first_vertex: u32,
    pub error: f32,
}

impl MeshData {
    /// One level over all of `vertices` and `indices`.
    pub fn single(vertices: Vec<Vertex>, indices: Vec<u32>) -> MeshData {
        let n = indices.len() as u32;
        MeshData {
            vertices,
            indices,
            levels: vec![LevelData {
                indices: (0, n),
                first_vertex: 0,
                error: 0.0,
            }],
        }
    }

    pub fn triangles(&self, level: usize) -> u32 {
        self.levels.get(level).map_or(0, |l| l.indices.1 / 3)
    }

    /// What physics takes of this mesh (the Stage's static colliders, DW-15), made where the mesh
    /// is made (a worker): its vertices' positions and the triangles of its coarsest level whose
    /// measured error is at most `max_error` (mesh units; the finest level when none is, DW-16),
    /// indices local to the mesh — a triangle with an index outside the mesh dropped, as the
    /// Stage's statics build them from the arena. A coarser level keeps only the vertices it uses.
    /// `None` without a triangle.
    pub fn collision_arcs(&self, max_error: f32) -> Option<CollisionArcs> {
        self.level_arcs(
            self.levels
                .iter()
                .rposition(|l| l.error <= max_error)
                .unwrap_or(0),
        )
    }

    /// The level physics takes of this mesh under an instance of scale `scale` (DW-16): the
    /// coarsest whose error, in mesh units, times the scale is at most [`PHYSICS_ERROR`] world
    /// units; the finest when none is, or when the scale is not a positive number (main's one-off
    /// for World, 27 November: a fixed 0.02 mesh units gave a model built in world units at scale 1
    /// its finest level).
    pub fn physics_level(&self, scale: f32) -> usize {
        if !(scale.is_finite() && scale > 0.0) {
            return 0;
        }
        self.levels
            .iter()
            .rposition(|l| l.error * scale <= PHYSICS_ERROR)
            .unwrap_or(0)
    }

    /// As [`MeshData::collision_arcs`], for level `k`; `None` for a level the mesh does not have.
    pub fn level_arcs(&self, k: usize) -> Option<CollisionArcs> {
        let l = self.levels.get(k)?;
        let idx = self
            .indices
            .get(l.indices.0 as usize..l.indices.0 as usize + l.indices.1 as usize)?;
        let n = self.vertices.len() as u64;
        let local = |i: u32| -> Option<u32> {
            let v = u64::from(i) + u64::from(l.first_vertex);
            (v < n).then_some(v as u32)
        };
        let triangles: Vec<[u32; 3]> = idx
            .as_chunks::<3>()
            .0
            .iter()
            .filter_map(|t| Some([local(t[0])?, local(t[1])?, local(t[2])?]))
            .collect();
        if triangles.is_empty() {
            return None;
        }
        if k == 0 {
            let vertices: Vec<[f32; 3]> = self.vertices.iter().map(|v| v.pos).collect();
            return Some((Arc::from(vertices), Arc::from(triangles)));
        }
        let mut remap = vec![u32::MAX; self.vertices.len()];
        let mut vertices: Vec<[f32; 3]> = Vec::new();
        let triangles: Vec<[u32; 3]> = triangles
            .iter()
            .map(|t| {
                t.map(|i| {
                    if remap[i as usize] == u32::MAX {
                        remap[i as usize] = vertices.len() as u32;
                        vertices.push(self.vertices[i as usize].pos);
                    }
                    remap[i as usize]
                })
            })
            .collect();
        Some((Arc::from(vertices), Arc::from(triangles)))
    }
}

/// The error a model mesh's physics level may have, metres: 2 units at the product's 100 units a
/// metre (W-51; the Stage's DW-16, agreed with Dynamics). A level's error is in its mesh's units:
/// [`MeshData::physics_level`] takes the instance's scale into account instead.
pub const PHYSICS_ERROR_M: f32 = 0.02;

/// The error a model mesh's physics level may have, world units (DW-16): a card's contacts tell
/// nothing finer.
pub const PHYSICS_ERROR: f32 = 2.0;

/// A mesh's vertices' positions and its triangles, shared (`MeshData::collision_arcs`).
pub type CollisionArcs = (Arc<[[f32; 3]]>, Arc<[[u32; 3]]>);

/// Which arena buffer an upload targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buffer {
    Vertices,
    Indices,
}

/// A range of arena elements the Stage must copy to its buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub buffer: Buffer,
    /// Elements (vertices or indices), not bytes.
    pub range: Range<u32>,
}

impl Upload {
    pub fn bytes(&self) -> usize {
        let n = (self.range.end - self.range.start) as usize;
        match self.buffer {
            Buffer::Vertices => n * size_of::<Vertex>(),
            Buffer::Indices => n * 4,
        }
    }
}

/// The elements behind one range of an [`Arena`], shared with whatever made them — an imported
/// model's mesh, a terrain tile — so that entering the arena copies nothing (W-74): the Stage's
/// copy into its staging ring reads them where they are.
pub trait Elements<T>: Send + Sync {
    fn elements(&self) -> &[T];
}

impl<T: Send + Sync> Elements<T> for Vec<T> {
    fn elements(&self) -> &[T] {
        self
    }
}

/// A mesh's vertices, held by the mesh data an import made ([`Meshes::add_shared`]).
struct MeshVertices(Arc<MeshData>);

impl Elements<Vertex> for MeshVertices {
    fn elements(&self) -> &[Vertex] {
        &self.0.vertices
    }
}

/// A mesh's indices, held by the mesh data an import made.
struct MeshIndices(Arc<MeshData>);

impl Elements<u32> for MeshIndices {
    fn elements(&self) -> &[u32] {
        &self.0.indices
    }
}

/// The element ranges of one GPU buffer: global indices (the buffer's offsets) that never move
/// (DW-15), each range the elements of one push, held where they were made (W-74). Freed ranges
/// are reused first fit; past them the arena grows at its end.
///
/// DW-15 kept the elements themselves, in chunks that never reallocated, so a landing still copied
/// its model's 3.6 MB into them on the Stage thread (2.0–3.2 ms): now a range holds the import's
/// own vertices and indices (or a terrain tile's), and entering the arena copies nothing.
pub struct Arena<T> {
    /// Ranges given out, by first element: their length and their elements.
    held: BTreeMap<u32, Held<T>>,
    free: FreeList,
    /// One past the last element ever given out: what a GPU copy of the arena must hold.
    end: u32,
}

struct Held<T> {
    len: u32,
    data: Arc<dyn Elements<T>>,
}

impl<T> Clone for Held<T> {
    fn clone(&self) -> Held<T> {
        Held {
            len: self.len,
            data: self.data.clone(),
        }
    }
}

impl<T> Default for Arena<T> {
    fn default() -> Arena<T> {
        Arena {
            held: BTreeMap::new(),
            free: FreeList::default(),
            end: 0,
        }
    }
}

impl<T> Clone for Arena<T> {
    fn clone(&self) -> Arena<T> {
        Arena {
            held: self.held.clone(),
            free: self.free.clone(),
            end: self.end,
        }
    }
}

impl<T> std::fmt::Debug for Arena<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arena")
            .field("ranges", &self.held.len())
            .field("free", &self.free.free.len())
            .field("end", &self.end)
            .finish()
    }
}

impl<T: Copy + Send + Sync + 'static> Arena<T> {
    /// Elements up to the end of the last range ever given out: what a GPU copy must hold.
    pub fn len(&self) -> usize {
        self.end as usize
    }

    pub fn is_empty(&self) -> bool {
        self.end == 0
    }

    /// The elements of global range `r`, if they lie in one range a push gave (every range
    /// `push` gave does, and every part of one).
    pub fn get(&self, r: std::ops::Range<usize>) -> Option<&[T]> {
        let start = u32::try_from(r.start).ok()?;
        let (&base, held) = self.held.range(..=start).next_back()?;
        let (a, b) = (r.start - base as usize, r.end.checked_sub(base as usize)?);
        if b > held.len as usize {
            return None;
        }
        held.data.elements().get(a..b)
    }

    /// Copies `data` in (small meshes; an import's own are shared, [`Arena::push_shared`]). Its
    /// first element's global index.
    pub fn push(&mut self, data: &[T]) -> u32 {
        if data.is_empty() {
            return self.end;
        }
        self.push_shared(Arc::new(data.to_vec()))
    }

    /// Takes `data` in without copying it: into a freed range, or at the end. Its first element's
    /// global index.
    pub fn push_shared(&mut self, data: Arc<dyn Elements<T>>) -> u32 {
        let n = data.elements().len();
        if n == 0 {
            return self.end;
        }
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        let start = match self.free.alloc(n) {
            Some(start) => start,
            None => {
                let start = self.end;
                self.end = self.end.saturating_add(n);
                start
            }
        };
        self.held.insert(start, Held { len: n, data });
        start
    }

    /// Gives back global range `r` (one `push` gave): its elements are dropped (with the last
    /// holder of shared ones) and the range is reused.
    pub fn release(&mut self, r: Range<u32>) {
        if self
            .held
            .get(&r.start)
            .is_some_and(|h| h.len == r.end.saturating_sub(r.start))
        {
            self.held.remove(&r.start);
            self.free.release(r);
        }
    }
}

/// First-fit free list over element ranges.
#[derive(Clone, Debug, Default)]
struct FreeList {
    free: Vec<Range<u32>>,
}

impl FreeList {
    fn alloc(&mut self, n: u32) -> Option<u32> {
        let i = self.free.iter().position(|r| r.end - r.start >= n)?;
        let start = self.free[i].start;
        self.free[i].start += n;
        if self.free[i].is_empty() {
            self.free.remove(i);
        }
        Some(start)
    }

    fn release(&mut self, r: Range<u32>) {
        if r.is_empty() {
            return;
        }
        let at = self.free.partition_point(|x| x.start < r.start);
        self.free.insert(at, r);
        if at + 1 < self.free.len() && self.free[at].end == self.free[at + 1].start {
            self.free[at].end = self.free[at + 1].end;
            self.free.remove(at + 1);
        }
        if at > 0 && self.free[at - 1].end == self.free[at].start {
            self.free[at - 1].end = self.free[at].end;
            self.free.remove(at);
        }
    }
}

/// The registry of meshes and the CPU side of the arena.
#[derive(Clone, Debug, Default)]
pub struct Meshes {
    meshes: Vec<Option<Mesh>>,
    free_ids: Vec<u32>,
    pub vertices: Arena<Vertex>,
    pub indices: Arena<u32>,
    pending: VecDeque<(MeshId, Upload)>,
    /// The stitched index sets of terrain tiles, once built: per level and edge mask, a range of
    /// `indices` over a 65 × 65 grid ([`crate::terrain`]).
    pub terrain_indices: Option<Box<[[Range<u32>; 16]; 4]>>,
    retiring: Vec<(u64, MeshId)>,
}

impl Meshes {
    pub fn get(&self, id: MeshId) -> Option<&Mesh> {
        self.meshes.get(id.0 as usize).and_then(|m| m.as_ref())
    }

    pub fn len(&self) -> usize {
        self.meshes.iter().filter(|m| m.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Puts a mesh into the arena, copying it (small meshes; an import's go in shared,
    /// [`Meshes::add_shared`]), and queues its upload.
    pub fn add(&mut self, data: &MeshData) -> MeshId {
        let v0 = self.vertices.push(&data.vertices);
        let i0 = self.indices.push(&data.indices);
        let bounds = Sphere::around(data.vertices.iter().map(|v| Vec3::from_array(v.pos)));
        self.enter(data, v0, i0, bounds)
    }

    /// Puts a mesh an import made into the arena without copying it (W-74): the arena holds the
    /// import's own vertices and indices, and `bounds` were computed where it was made, so a
    /// landing on the Stage thread neither copies nor walks the mesh. Queues its upload.
    pub fn add_shared(&mut self, data: &Arc<MeshData>, bounds: Sphere) -> MeshId {
        let v0 = self
            .vertices
            .push_shared(Arc::new(MeshVertices(data.clone())));
        let i0 = self
            .indices
            .push_shared(Arc::new(MeshIndices(data.clone())));
        self.enter(data, v0, i0, bounds)
    }

    /// The mesh whose vertices start at `v0` and indices at `i0` in the arena: its levels, its
    /// handle, its uploads queued.
    fn enter(&mut self, data: &MeshData, v0: u32, i0: u32, bounds: Sphere) -> MeshId {
        let nv = data.vertices.len() as u32;
        let ni = data.indices.len() as u32;
        let mut levels = [MeshLevel::default(); MAX_LEVELS];
        for (k, l) in data.levels.iter().take(MAX_LEVELS).enumerate() {
            levels[k] = MeshLevel {
                first_index: i0 + l.indices.0,
                index_count: l.indices.1,
                vertex_offset: (v0 + l.first_vertex) as i32,
                error: l.error,
            };
        }
        let mesh = Mesh {
            levels,
            n_levels: data.levels.len().clamp(1, MAX_LEVELS) as u8,
            bounds,
            vertices: v0..v0 + nv,
            indices: i0..i0 + ni,
            ready: false,
            terrain: false,
        };
        let id = self.insert(mesh);
        if nv > 0 {
            self.pending.push_back((
                id,
                Upload {
                    buffer: Buffer::Vertices,
                    range: v0..v0 + nv,
                },
            ));
        }
        if ni > 0 {
            self.pending.push_back((
                id,
                Upload {
                    buffer: Buffer::Indices,
                    range: i0..i0 + ni,
                },
            ));
        }
        if nv == 0
            && ni == 0
            && let Some(m) = self.meshes[id.0 as usize].as_mut()
        {
            m.ready = true;
        }
        id
    }

    /// A terrain tile: vertices only, copied; its levels' errors. Draws use
    /// [`Meshes::terrain_indices`].
    pub fn add_terrain(&mut self, vertices: &[Vertex], errors: [f32; 4]) -> MeshId {
        self.add_terrain_shared(Arc::new(vertices.to_vec()), errors)
    }

    /// A terrain tile whose vertices the arena holds where they are, without a copy (W-74: the
    /// tile the terrain keeps); its levels' errors.
    pub fn add_terrain_shared(
        &mut self,
        vertices: Arc<dyn Elements<Vertex>>,
        errors: [f32; 4],
    ) -> MeshId {
        let bounds = Sphere::around(vertices.elements().iter().map(|v| Vec3::from_array(v.pos)));
        let nv = vertices.elements().len() as u32;
        let v0 = self.vertices.push_shared(vertices);
        let mut levels = [MeshLevel::default(); MAX_LEVELS];
        for (k, e) in errors.iter().enumerate() {
            levels[k] = MeshLevel {
                first_index: 0,
                index_count: 0,
                vertex_offset: v0 as i32,
                error: *e,
            };
        }
        let mesh = Mesh {
            levels,
            n_levels: 4,
            bounds,
            vertices: v0..v0 + nv,
            indices: 0..0,
            ready: false,
            terrain: true,
        };
        let id = self.insert(mesh);
        self.pending.push_back((
            id,
            Upload {
                buffer: Buffer::Vertices,
                range: v0..v0 + nv,
            },
        ));
        id
    }

    /// Installs the shared stitched index sets of terrain tiles (once).
    pub fn ensure_terrain_indices(&mut self) {
        if self.terrain_indices.is_some() {
            return;
        }
        let sets = crate::terrain::stitched_index_sets_shared();
        let mut table: [[Range<u32>; 16]; 4] = Default::default();
        for (level, masks) in sets.iter().enumerate() {
            for (mask, list) in masks.iter().enumerate() {
                let n = list.len() as u32;
                let i0 = self.indices.push_shared(list.clone());
                self.pending.push_back((
                    MeshId::NONE,
                    Upload {
                        buffer: Buffer::Indices,
                        range: i0..i0 + n,
                    },
                ));
                table[level][mask] = i0..i0 + n;
            }
        }
        self.terrain_indices = Some(Box::new(table));
    }

    fn insert(&mut self, mesh: Mesh) -> MeshId {
        match self.free_ids.pop() {
            Some(i) => {
                self.meshes[i as usize] = Some(mesh);
                MeshId(i)
            }
            None => {
                self.meshes.push(Some(mesh));
                MeshId(self.meshes.len() as u32 - 1)
            }
        }
    }

    /// Releases a mesh at frame `serial`; its ranges are reused after
    /// [`Meshes::frames_completed`] passes that frame (G5).
    pub fn remove(&mut self, id: MeshId, serial: u64) {
        if self.get(id).is_some() {
            self.pending.retain(|(m, _)| *m != id);
            self.retiring.push((serial, id));
        }
    }

    pub fn frames_completed(&mut self, serial: u64) {
        let mut done = Vec::new();
        self.retiring.retain(|&(s, id)| {
            if s <= serial {
                done.push(id);
                false
            } else {
                true
            }
        });
        for id in done {
            if let Some(m) = self.meshes.get_mut(id.0 as usize).and_then(Option::take) {
                self.vertices.release(m.vertices);
                self.indices.release(m.indices);
                self.free_ids.push(id.0);
            }
        }
    }

    /// Hands the Stage at most `budget` bytes of pending uploads, whole ranges first-come; a range
    /// larger than the budget is split. Meshes whose last range is handed over become ready.
    pub fn take_uploads(&mut self, budget: usize) -> Vec<Upload> {
        let mut out = Vec::new();
        let mut left = budget;
        while let Some((id, up)) = self.pending.front().cloned() {
            if left == 0 {
                break;
            }
            let elem = match up.buffer {
                Buffer::Vertices => size_of::<Vertex>(),
                Buffer::Indices => 4,
            };
            let n = (up.range.end - up.range.start) as usize;
            let fit = (left / elem).min(n);
            if fit == 0 {
                break;
            }
            let part = Upload {
                buffer: up.buffer,
                range: up.range.start..up.range.start + fit as u32,
            };
            left -= fit * elem;
            out.push(part);
            if fit == n {
                self.pending.pop_front();
                if !self.pending.iter().any(|(m, _)| *m == id)
                    && let Some(Some(m)) = self.meshes.get_mut(id.0 as usize)
                {
                    m.ready = true;
                }
            } else if let Some(front) = self.pending.front_mut() {
                front.1.range.start += fit as u32;
            }
        }
        out
    }

    /// Bytes not yet handed to the Stage.
    pub fn pending_bytes(&self) -> usize {
        self.pending.iter().map(|(_, u)| u.bytes()).sum()
    }

    pub fn vertex_bytes(&self, r: &Range<u32>) -> &[u8] {
        bytemuck::cast_slice(
            self.vertices
                .get(r.start as usize..r.end as usize)
                .unwrap_or(&[]),
        )
    }

    pub fn index_bytes(&self, r: &Range<u32>) -> &[u8] {
        bytemuck::cast_slice(
            self.indices
                .get(r.start as usize..r.end as usize)
                .unwrap_or(&[]),
        )
    }

    /// The unit box, centred on the origin, flat-shaded: slabs and room proxies scale it.
    pub fn add_unit_box(&mut self) -> MeshId {
        self.add(&unit_box())
    }
}

/// A vertex from its parts.
pub fn vertex(pos: Vec3, normal: Vec3, uv: [f32; 2], colour: [f32; 4]) -> Vertex {
    Vertex {
        pos: pos.to_array(),
        normal: oct_encode(normal),
        uv,
        colour: pack_rgba8(colour),
    }
}

/// A box from −0.5 to 0.5 on every axis: 24 vertices, 12 triangles, front faces outward by the
/// winding rule of DECISIONS.md W-04 (`(b − a) × (c − a)` points out).
pub fn unit_box() -> MeshData {
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (-Vec3::X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (-Vec3::Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (-Vec3::Z, Vec3::Y, Vec3::X),
    ];
    for (n, u, v) in faces {
        let base = vertices.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = n * 0.5 + u * (0.5 * a) + v * (0.5 * b);
            vertices.push(vertex(p, n, [(a + 1.0) * 0.5, (b + 1.0) * 0.5], [1.0; 4]));
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    MeshData::single(vertices, indices)
}

/// Normals of a triangle mesh, area-weighted, by the winding rule.
pub fn smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let (a, b, c) = (
            positions[t[0] as usize],
            positions[t[1] as usize],
            positions[t[2] as usize],
        );
        let f = (b - a).cross(c - a);
        for &i in t {
            n[i as usize] += f;
        }
    }
    n.iter().map(|v| v.normalize_or_zero()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_box_faces_point_outward() {
        let b = unit_box();
        assert_eq!(b.indices.len(), 36);
        for t in b.indices.as_chunks::<3>().0 {
            let p: Vec<Vec3> = t
                .iter()
                .map(|&i| Vec3::from_array(b.vertices[i as usize].pos))
                .collect();
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let centre = (p[0] + p[1] + p[2]) * (1.0 / 3.0);
            assert!(n.dot(centre) > 0.0, "triangle {t:?} faces inward");
            let stored = crate::math::oct_decode(b.vertices[t[0] as usize].normal);
            assert!(stored.dot(n.normalize_or_zero()) > 0.999);
        }
    }

    #[test]
    fn arena_reuses_ranges_after_completion_and_uploads_within_budget() {
        let mut m = Meshes::default();
        let a = m.add_unit_box();
        let b = m.add_unit_box();
        assert!(!m.get(a).unwrap().ready);
        let ups = m.take_uploads(24 * 28 + 10);
        assert_eq!(
            ups.len(),
            2,
            "the vertices of a, then a part of its indices"
        );
        assert_eq!(ups[0].bytes(), 24 * 28);
        assert!(
            !m.get(a).unwrap().ready,
            "a's indices are not all handed over"
        );
        let _ = m.take_uploads(1 << 20);
        assert!(m.get(a).unwrap().ready && m.get(b).unwrap().ready);
        assert_eq!(m.pending_bytes(), 0);
        let va = m.get(a).unwrap().vertices.clone();
        m.remove(a, 5);
        let c = m.add_unit_box();
        assert_ne!(
            m.get(c).unwrap().vertices,
            va,
            "not reused before completion"
        );
        m.frames_completed(5);
        let d = m.add_unit_box();
        assert_eq!(m.get(d).unwrap().vertices, va, "reused after completion");
    }

    #[test]
    fn a_shared_mesh_enters_the_arena_without_a_copy() {
        let mut m = Meshes::default();
        m.add_unit_box();
        let data = Arc::new(unit_box());
        let bounds = Sphere::around(data.vertices.iter().map(|v| Vec3::from_array(v.pos)));
        let id = m.add_shared(&data, bounds);
        let mesh = m.get(id).unwrap().clone();
        assert_eq!(mesh.bounds, bounds);
        let verts = m
            .vertices
            .get(mesh.vertices.start as usize..mesh.vertices.end as usize)
            .unwrap();
        let idx = m
            .indices
            .get(mesh.indices.start as usize..mesh.indices.end as usize)
            .unwrap();
        assert_eq!(
            verts.as_ptr(),
            data.vertices.as_ptr(),
            "the arena holds the import's own vertices"
        );
        assert_eq!(idx.as_ptr(), data.indices.as_ptr(), "and its own indices");
        assert_eq!(
            m.vertex_bytes(&mesh.vertices),
            bytemuck::cast_slice::<Vertex, u8>(&data.vertices)
        );
        assert_eq!(Arc::strong_count(&data), 3);
        let _ = m.take_uploads(1 << 20);
        m.remove(id, 7);
        assert_eq!(
            Arc::strong_count(&data),
            3,
            "held until its last frame completed"
        );
        m.frames_completed(7);
        assert_eq!(Arc::strong_count(&data), 1, "given back");
    }

    #[test]
    fn arena_ranges_are_reused_first_fit_and_read_only_within_one_range() {
        let mut a: Arena<u32> = Arena::default();
        let r0 = a.push(&[1, 2, 3, 4]);
        let r1 = a.push(&[5, 6]);
        let r2 = a.push_shared(Arc::new(vec![7, 8, 9]));
        assert_eq!((r0, r1, r2, a.len()), (0, 4, 6, 9));
        assert_eq!(a.get(1..3), Some(&[2, 3][..]), "a part of one range");
        assert_eq!(a.get(3..5), None, "never across two ranges");
        assert_eq!(a.get(6..9), Some(&[7, 8, 9][..]));
        a.release(0..3);
        assert_eq!(
            a.get(0..4),
            Some(&[1, 2, 3, 4][..]),
            "a range released by another length stays"
        );
        a.release(0..4);
        assert_eq!(a.get(0..1), None);
        assert_eq!(a.push(&[10, 11, 12]), 0, "first fit in the freed range");
        assert_eq!(a.push(&[13]), 3, "and its rest");
        assert_eq!(a.push(&[14, 15]), 9, "then the end");
        assert_eq!(a.len(), 11);
        assert_eq!(a.push(&[]), 11, "nothing takes no range");
    }

    #[test]
    fn level_pick_follows_projected_error() {
        let mut mesh = Mesh {
            levels: [MeshLevel::default(); MAX_LEVELS],
            n_levels: 4,
            bounds: Sphere::default(),
            vertices: 0..0,
            indices: 0..0,
            ready: true,
            terrain: false,
        };
        for (k, e) in [0.0, 1.0, 4.0, 16.0].iter().enumerate() {
            mesh.levels[k].error = *e;
        }
        assert_eq!(mesh.pick(100.0, 1000.0, 1.0, 1.0), 0);
        assert_eq!(mesh.pick(1000.0, 1000.0, 1.0, 1.0), 1);
        assert_eq!(mesh.pick(5000.0, 1000.0, 1.0, 1.0), 2);
        assert_eq!(mesh.pick(1.0e6, 1000.0, 1.0, 1.0), 3);
        assert_eq!(mesh.pick(1000.0, 1000.0, 2.0, 1.0), 0);
    }
}
