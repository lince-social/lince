//! Terrain (`02e` §11.2 "Terrain", `05g` §13): `height(x, y) = Σ effects` in closed form, tiles of
//! 512 units built by workers only while something demands them, four densities chosen so the
//! error on screen stays small, and the ground plane giving way to tiles where they exist.
//!
//! Effects are the product's "floor topology effects" (`nucleus::terrain::TopologyEffect`,
//! DECISIONS.md W-33): a preset or a formula over the unit disk, scaled by an amplitude, stretched
//! by two radii, turned by a heading and faded by `(1 − r²)^falloff` to zero at the rim.
//!
//! Detail: one 65 × 65 vertex grid per tile (8 units apart). Level k draws every 2^k-th vertex.
//! Neighbouring tiles differ by at most one level, and a finer tile's edge next to a coarser one
//! skips its odd edge vertices: the stitched index sets below, shared by every tile, make the
//! surface crack-free with no skirts (DECISIONS.md W-30).

use crate::camera::Camera;
use crate::gpu::{HOLE_WINDOW, HOLE_WORDS, Vertex};
use crate::math::{DVec3, Vec3, oct_encode, pack_rgba8};
use crate::mesh::{MeshId, Meshes};
use crate::world::{Object, ObjectId, ObjectKind, Pose, World};
use std::collections::HashMap;
use std::sync::Arc;

/// Side of a tile, units (the product's).
pub const TILE_SIZE: f64 = 512.0;
/// Vertices per side of a tile's grid.
pub const GRID: usize = 65;
/// Quads per side at level 0.
pub const QUADS: usize = GRID - 1;
/// Units between neighbouring vertices at level 0.
pub const STEP: f64 = TILE_SIZE / QUADS as f64;
/// Detail levels.
pub const LEVELS: usize = 4;
/// Most tiles a workspace may have (the product's limit).
pub const MAX_TILES: usize = 4096;
/// A tile no view or body has asked for in this long is released (`02e` §11.4: 2 s).
pub const RELEASE_AFTER_S: f64 = 2.0;

/// What an effect's shape is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Hill,
    Valley,
    Slope,
    Ring,
    Formula,
}

/// A compiled formula over the unit disk: `f(x, y)`, with `r = √(x² + y²)` available to it. The
/// Program compiles the product's formula text with the backend's evaluator
/// (`nucleus::terrain::Formula`) and hands it over as this (DECISIONS.md W-34).
pub type HeightFn = Arc<dyn Fn(f64, f64) -> f64 + Send + Sync>;

/// One terrain effect.
#[derive(Clone)]
pub struct Effect {
    pub centre: [f64; 2],
    /// Heading, radians.
    pub rotation: f64,
    pub preset: Preset,
    /// Height at the centre, units (|a| ≤ 100,000).
    pub amplitude: f64,
    /// Radii along the effect's two axes, units (32–100,000).
    pub extent: [f64; 2],
    /// Exponent of the rim fade (2–16).
    pub falloff: f64,
    pub formula: Option<HeightFn>,
    pub enabled: bool,
}

impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Effect")
            .field("centre", &self.centre)
            .field("rotation", &self.rotation)
            .field("preset", &self.preset)
            .field("amplitude", &self.amplitude)
            .field("extent", &self.extent)
            .field("falloff", &self.falloff)
            .field("formula", &self.formula.is_some())
            .field("enabled", &self.enabled)
            .finish()
    }
}

impl Effect {
    /// A preset effect with the product's default falloff.
    pub fn preset(preset: Preset, centre: [f64; 2], amplitude: f64, extent: [f64; 2]) -> Effect {
        Effect {
            centre,
            rotation: 0.0,
            preset,
            amplitude,
            extent,
            falloff: 3.0,
            formula: None,
            enabled: true,
        }
    }

    /// The radius of the disk outside which the effect is zero.
    pub fn reach(&self) -> f64 {
        self.extent[0].max(self.extent[1])
    }

    /// Height contribution at world `(x, y)`: the product's rule.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        if !self.enabled || self.amplitude == 0.0 {
            return 0.0;
        }
        let (lx, ly) = (x - self.centre[0], y - self.centre[1]);
        let (s, c) = self.rotation.sin_cos();
        let u = (c * lx + s * ly) / self.extent[0];
        let v = (-s * lx + c * ly) / self.extent[1];
        let r2 = u * u + v * v;
        if r2 >= 1.0 {
            return 0.0;
        }
        let f = match self.preset {
            Preset::Hill => 1.0,
            Preset::Valley => -1.0,
            Preset::Slope => u,
            Preset::Ring => {
                let r = r2.sqrt();
                (-((r - 0.6) / 0.15).powi(2)).exp()
            }
            Preset::Formula => self.formula.as_ref().map_or(0.0, |f| f(u, v)),
        };
        let h = self.amplitude * f * (1.0 - r2).powf(self.falloff);
        if h.is_finite() {
            h.clamp(-1.0e6, 1.0e6)
        } else {
            0.0
        }
    }
}

/// The terrain of a workspace: the sum of its effects.
#[derive(Clone, Debug, Default)]
pub struct Field {
    pub effects: Vec<Effect>,
}

impl Field {
    pub fn height(&self, x: f64, y: f64) -> f64 {
        self.effects.iter().map(|e| e.height(x, y)).sum()
    }

    /// The surface normal at `(x, y)` (by central differences over `h` units), unit length,
    /// pointing up.
    pub fn normal(&self, x: f64, y: f64, h: f64) -> Vec3 {
        let dx = (self.height(x + h, y) - self.height(x - h, y)) / (2.0 * h);
        let dy = (self.height(x, y + h) - self.height(x, y - h)) / (2.0 * h);
        Vec3::new(-dx as f32, -dy as f32, 1.0).normalize_or_zero()
    }

    /// Every tile some effect reaches, at most [`MAX_TILES`], nearest to the effects' centres
    /// first.
    pub fn tiles(&self) -> Vec<(i32, i32)> {
        let mut set = std::collections::BTreeSet::new();
        for e in self
            .effects
            .iter()
            .filter(|e| e.enabled && e.amplitude != 0.0)
        {
            if !effect_tiles(e, &mut set) {
                break;
            }
        }
        set.into_iter().collect()
    }
}

/// For each tile of `keys`, the most its heights can reach either way: the sum of the amplitudes of
/// the effects that reach it (a preset's shape stays within its amplitude; a formula's height is
/// only clamped, so it counts 100,000), at most 100,000.
fn height_bounds(field: &Field, keys: &[(i32, i32)]) -> Vec<f64> {
    let live: Vec<&Effect> = field
        .effects
        .iter()
        .filter(|e| e.enabled && e.amplitude != 0.0)
        .collect();
    keys.iter()
        .map(|&(tx, ty)| {
            let (ax, ay) = (tx as f64 * TILE_SIZE, ty as f64 * TILE_SIZE);
            let reaches = |e: &&&Effect| {
                let (nx, ny) = (
                    e.centre[0].clamp(ax, ax + TILE_SIZE),
                    e.centre[1].clamp(ay, ay + TILE_SIZE),
                );
                (nx - e.centre[0]).powi(2) + (ny - e.centre[1]).powi(2) < e.reach().powi(2)
            };
            live.iter()
                .filter(reaches)
                .map(|e| {
                    if e.preset == Preset::Formula {
                        1.0e5
                    } else {
                        e.amplitude.abs()
                    }
                })
                .sum::<f64>()
                .min(1.0e5)
        })
        .collect()
}

/// Adds the tiles effect `e` reaches to `set`; `false` once the set holds [`MAX_TILES`].
fn effect_tiles(e: &Effect, set: &mut std::collections::BTreeSet<(i32, i32)>) -> bool {
    let r = e.reach();
    let (x0, x1) = (
        ((e.centre[0] - r) / TILE_SIZE).floor() as i32,
        ((e.centre[0] + r) / TILE_SIZE).floor() as i32,
    );
    let (y0, y1) = (
        ((e.centre[1] - r) / TILE_SIZE).floor() as i32,
        ((e.centre[1] + r) / TILE_SIZE).floor() as i32,
    );
    for ty in y0..=y1 {
        for tx in x0..=x1 {
            let (ax, ay) = (tx as f64 * TILE_SIZE, ty as f64 * TILE_SIZE);
            let nx = e.centre[0].clamp(ax, ax + TILE_SIZE);
            let ny = e.centre[1].clamp(ay, ay + TILE_SIZE);
            if (nx - e.centre[0]).powi(2) + (ny - e.centre[1]).powi(2) < r * r {
                set.insert((tx, ty));
            }
            if set.len() >= MAX_TILES {
                return false;
            }
        }
    }
    true
}

/// Whether two effects shape the ground alike (a formula by its identity).
fn same_effect(a: &Effect, b: &Effect) -> bool {
    let formula = match (&a.formula, &b.formula) {
        (None, None) => true,
        (Some(f), Some(g)) => Arc::ptr_eq(f, g),
        _ => false,
    };
    formula
        && a.centre == b.centre
        && a.rotation == b.rotation
        && a.preset == b.preset
        && a.amplitude == b.amplitude
        && a.extent == b.extent
        && a.falloff == b.falloff
        && a.enabled == b.enabled
}

/// The tiles whose heights may differ between fields `old` and `new` (W-69): those an effect that
/// is in one and not the other reaches — at its old place and at its new — the effects compared as
/// multisets, so their order does not matter.
pub fn changed_tiles(old: &Field, new: &Field) -> std::collections::BTreeSet<(i32, i32)> {
    let live = |f: &Field| {
        f.effects
            .iter()
            .filter(|e| e.enabled && e.amplitude != 0.0)
            .cloned()
            .collect::<Vec<Effect>>()
    };
    let (old, mut new) = (live(old), live(new));
    let mut changed = Vec::new();
    for e in old {
        match new.iter().position(|n| same_effect(&e, n)) {
            Some(i) => {
                new.swap_remove(i);
            }
            None => changed.push(e),
        }
    }
    changed.extend(new);
    let mut set = std::collections::BTreeSet::new();
    for e in &changed {
        effect_tiles(e, &mut set);
    }
    set
}

/// The origin (north-west corner) of a tile.
pub fn tile_origin(key: (i32, i32)) -> DVec3 {
    DVec3::new(key.0 as f64 * TILE_SIZE, key.1 as f64 * TILE_SIZE, 0.0)
}

/// A built tile: heights for collision and the vertices of its mesh.
#[derive(Clone, Debug)]
pub struct Tile {
    pub key: (i32, i32),
    /// `GRID × GRID` heights, row by row (y), units: its vertices' z, shared with the Stage's
    /// static collider (DW-15).
    pub heights: Arc<[f32]>,
    pub min: f32,
    pub max: f32,
    pub vertices: Vec<Vertex>,
    /// Error of each level against the full grid, units.
    pub errors: [f32; LEVELS],
}

/// A resident tile's vertices, which the mesh arena holds without a copy (W-74).
struct TileVertices(Arc<Tile>);

impl crate::mesh::Elements<Vertex> for TileVertices {
    fn elements(&self) -> &[Vertex] {
        &self.0.vertices
    }
}

impl Tile {
    /// Height inside the tile at tile-local `(x, y)` by bilinear interpolation of the grid.
    pub fn height_at(&self, x: f64, y: f64) -> f32 {
        let gx = (x / STEP).clamp(0.0, QUADS as f64 - 1e-9);
        let gy = (y / STEP).clamp(0.0, QUADS as f64 - 1e-9);
        let (i, j) = (gx.floor() as usize, gy.floor() as usize);
        let (fx, fy) = ((gx - i as f64) as f32, (gy - j as f64) as f32);
        let h = |i: usize, j: usize| self.heights[j * GRID + i];
        let top = h(i, j) * (1.0 - fx) + h(i + 1, j) * fx;
        let bottom = h(i, j + 1) * (1.0 - fx) + h(i + 1, j + 1) * fx;
        top * (1.0 - fy) + bottom * fy
    }
}

/// A tile's heights alone (`GRID × GRID`, row by row, units): what physics stands on (the Stage's
/// DW-16), the same values [`build_tile`] gives its vertices, without the mesh. A job for a worker.
pub fn tile_heights(field: &Field, key: (i32, i32)) -> Arc<[f32]> {
    let o = tile_origin(key);
    let mut heights = Vec::with_capacity(GRID * GRID);
    for j in 0..GRID {
        for i in 0..GRID {
            heights.push(field.height(o.x + i as f64 * STEP, o.y + j as f64 * STEP) as f32);
        }
    }
    heights.into()
}

/// Builds a tile: a job for a worker lane. Heights are evaluated in world coordinates, so tiles
/// that share an edge have identical edge vertices.
pub fn build_tile(field: &Field, key: (i32, i32)) -> Tile {
    let o = tile_origin(key);
    let b = GRID + 2;
    let mut ext = vec![0.0f64; b * b];
    for j in 0..b {
        for i in 0..b {
            let x = o.x + (i as f64 - 1.0) * STEP;
            let y = o.y + (j as f64 - 1.0) * STEP;
            ext[j * b + i] = field.height(x, y);
        }
    }
    let mut heights = vec![0.0f32; GRID * GRID];
    let mut vertices = Vec::with_capacity(GRID * GRID);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for j in 0..GRID {
        for i in 0..GRID {
            let h = ext[(j + 1) * b + i + 1];
            let dx = (ext[(j + 1) * b + i + 2] - ext[(j + 1) * b + i]) / (2.0 * STEP);
            let dy = (ext[(j + 2) * b + i + 1] - ext[j * b + i + 1]) / (2.0 * STEP);
            let n = Vec3::new(-dx as f32, -dy as f32, 1.0).normalize_or_zero();
            let hf = h as f32;
            heights[j * GRID + i] = hf;
            lo = lo.min(hf);
            hi = hi.max(hf);
            let pos = [(i as f64 * STEP) as f32, (j as f64 * STEP) as f32, hf];
            vertices.push(Vertex {
                pos,
                normal: oct_encode(n),
                uv: [i as f32 / QUADS as f32, j as f32 / QUADS as f32],
                colour: pack_rgba8([1.0; 4]),
            });
        }
    }
    let mut errors = [0.0f32; LEVELS];
    for k in 1..LEVELS {
        let s = 1usize << k;
        let mut worst = 0.0f32;
        for j in 0..GRID {
            for i in 0..GRID {
                let (i0, j0) = ((i / s) * s, (j / s) * s);
                let (i1, j1) = ((i0 + s).min(QUADS), (j0 + s).min(QUADS));
                let fx = (i - i0) as f32 / s as f32;
                let fy = (j - j0) as f32 / s as f32;
                let h = |a: usize, c: usize| heights[c * GRID + a];
                let interp = (h(i0, j0) * (1.0 - fx) + h(i1, j0) * fx) * (1.0 - fy)
                    + (h(i0, j1) * (1.0 - fx) + h(i1, j1) * fx) * fy;
                worst = worst.max((interp - heights[j * GRID + i]).abs());
            }
        }
        errors[k] = worst.max(errors[k - 1]);
    }
    if lo > hi {
        (lo, hi) = (0.0, 0.0);
    }
    Tile {
        key,
        heights: heights.into(),
        min: lo,
        max: hi,
        vertices,
        errors,
    }
}

/// Triangles of a level (the same for every edge mask).
pub fn level_triangles(level: usize) -> u32 {
    let q = (QUADS >> level.min(LEVELS - 1)) as u32;
    2 * q * q
}

/// Indices the shared index sets hold at most (every level's full grid under each of the 16 edge
/// masks; a mask that skips edge vertices holds fewer): what a world's index buffer reserves for
/// them before they are built.
pub const STITCHED_INDICES_MAX: usize = {
    let mut n = 0;
    let mut level = 0;
    while level < LEVELS {
        let q = QUADS >> level;
        n += 16 * q * q * 6;
        level += 1;
    }
    n
};

/// The shared index sets: per level and per edge mask (bit 0 north, 1 east, 2 south, 3 west:
/// that edge meets a coarser neighbour), a triangle list over the 65 × 65 grid with front faces
/// up by the winding rule.
pub fn stitched_index_sets() -> Vec<Vec<Vec<u32>>> {
    (0..LEVELS)
        .map(|level| {
            (0..16u8)
                .map(|mask| index_set(level, if level + 1 < LEVELS { mask } else { 0 }))
                .collect()
        })
        .collect()
}

/// The shared index sets of [`stitched_index_sets`], built once per process and shared by every
/// World's arena without a copy (W-74): about 2 MB that a World's first tile landing built and
/// copied on the Stage thread (1–1.5 ms). The tile jobs build them first, on their worker.
pub fn stitched_index_sets_shared() -> &'static [[Arc<Vec<u32>>; 16]; LEVELS] {
    static SETS: std::sync::OnceLock<[[Arc<Vec<u32>>; 16]; LEVELS]> = std::sync::OnceLock::new();
    SETS.get_or_init(|| {
        std::array::from_fn(|level| {
            std::array::from_fn(|mask| {
                Arc::new(index_set(
                    level,
                    if level + 1 < LEVELS { mask as u8 } else { 0 },
                ))
            })
        })
    })
}

fn index_set(level: usize, mask: u8) -> Vec<u32> {
    let s = 1usize << level;
    let q = QUADS / s;
    let idx = |i: usize, j: usize| (j * GRID + i) as u32;
    let mut out = Vec::with_capacity(6 * q * q);
    let tri = |a: (usize, usize), b: (usize, usize), c: (usize, usize), out: &mut Vec<u32>| {
        let cross = (b.0 as i64 - a.0 as i64) * (c.1 as i64 - a.1 as i64)
            - (b.1 as i64 - a.1 as i64) * (c.0 as i64 - a.0 as i64);
        if cross == 0 {
            return;
        }
        if cross > 0 {
            out.extend_from_slice(&[idx(a.0, a.1), idx(b.0, b.1), idx(c.0, c.1)]);
        } else {
            out.extend_from_slice(&[idx(a.0, a.1), idx(c.0, c.1), idx(b.0, b.1)]);
        }
    };
    if q <= 2 {
        for qj in 0..q {
            for qi in 0..q {
                let (i, j) = (qi * s, qj * s);
                tri((i, j), (i + s, j), (i + s, j + s), &mut out);
                tri((i, j), (i + s, j + s), (i, j + s), &mut out);
            }
        }
        return out;
    }
    for qj in 1..q - 1 {
        for qi in 1..q - 1 {
            let (i, j) = (qi * s, qj * s);
            tri((i, j), (i + s, j), (i + s, j + s), &mut out);
            tri((i, j), (i + s, j + s), (i, j + s), &mut out);
        }
    }
    let n = QUADS;
    type Edge = ((usize, usize), (i64, i64), (i64, i64));
    let edges: [Edge; 4] = [
        ((0, 0), (1, 0), (0, 1)),
        ((n, 0), (0, 1), (-1, 0)),
        ((n, n), (-1, 0), (0, -1)),
        ((0, n), (0, -1), (1, 0)),
    ];
    for (e, (start, dir, inward)) in edges.iter().enumerate() {
        let stride = if mask & (1 << e) != 0 { 2 * s } else { s };
        let at = |t: usize, depth: usize| -> (usize, usize) {
            let x = start.0 as i64 + dir.0 * t as i64 + inward.0 * depth as i64;
            let y = start.1 as i64 + dir.1 * t as i64 + inward.1 * depth as i64;
            (x as usize, y as usize)
        };
        let outer: Vec<usize> = (0..=n).step_by(stride).collect();
        let inner: Vec<usize> = (s..=n - s).step_by(s).collect();
        let (mut a, mut b) = (0usize, 0usize);
        while a + 1 < outer.len() || b + 1 < inner.len() {
            let advance_outer = if a + 1 >= outer.len() {
                false
            } else if b + 1 >= inner.len() {
                true
            } else {
                outer[a + 1] <= inner[b + 1]
            };
            if advance_outer {
                tri(
                    at(outer[a], 0),
                    at(outer[a + 1], 0),
                    at(inner[b], s),
                    &mut out,
                );
                a += 1;
            } else {
                tri(
                    at(outer[a], 0),
                    at(inner[b + 1], s),
                    at(inner[b], s),
                    &mut out,
                );
                b += 1;
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
struct Resident {
    object: ObjectId,
    mesh: MeshId,
    tile: Arc<Tile>,
    last_demand: f64,
    /// The field version it was built from.
    version: u64,
}

/// The tiles of one workspace: which exist, which are wanted, which can go.
#[derive(Clone, Debug, Default)]
pub struct Terrain {
    pub field: Field,
    candidates: Vec<(i32, i32)>,
    /// The most each candidate's heights can reach either way, units (the sum of its effects'
    /// amplitudes): what an unbuilt tile is culled with.
    bounds: Vec<f64>,
    resident: HashMap<(i32, i32), Resident>,
    /// Bumped when the field changes: tiles built from an older field are rebuilt.
    pub version: u64,
    pub material: u16,
    /// The field version at which each tile was last reached by a changed effect (W-69): a tile
    /// built from an older field is stale there. Kept for candidates only.
    changed_at: HashMap<(i32, i32), u64>,
    /// Culls unbuilt tiles with ±100,000 units, as before W-71 (before-and-after runs only).
    pub loose_bounds: bool,
}

impl Terrain {
    pub fn new(field: Field, material: u16) -> Terrain {
        let candidates = field.tiles();
        let bounds = height_bounds(&field, &candidates);
        Terrain {
            field,
            candidates,
            bounds,
            resident: HashMap::new(),
            version: 1,
            material,
            changed_at: HashMap::new(),
            loose_bounds: false,
        }
    }

    /// Replaces the field (W-69). Only the tiles an effect that changed reaches — added, removed or
    /// edited, at its old place and its new — are stale; they stay drawn until their rebuilt tiles
    /// land ([`Terrain::demand_view`] asks for them again, [`Terrain::replace`] swaps them in).
    /// Tiles no effect reaches any more go at once (released at frame `serial`). Returns how many
    /// resident tiles became stale.
    pub fn set_field(
        &mut self,
        field: Field,
        world: &mut World,
        meshes: &mut Meshes,
        serial: u64,
    ) -> usize {
        let reached = changed_tiles(&self.field, &field);
        self.candidates = field.tiles();
        self.bounds = height_bounds(&field, &self.candidates);
        self.field = field;
        self.version += 1;
        for &k in &reached {
            self.changed_at.insert(k, self.version);
        }
        let candidates: std::collections::HashSet<(i32, i32)> =
            self.candidates.iter().copied().collect();
        self.changed_at.retain(|k, _| candidates.contains(k));
        let gone: Vec<_> = self
            .resident
            .keys()
            .filter(|k| !candidates.contains(k))
            .copied()
            .collect();
        for k in gone {
            self.release(k, world, meshes, serial);
        }
        self.resident
            .iter()
            .filter(|(k, r)| !self.accepts(**k, r.version))
            .count()
    }

    /// Whether a tile built from field `version` is current for `key`: no effect reaching it has
    /// changed since.
    pub fn accepts(&self, key: (i32, i32), version: u64) -> bool {
        self.changed_at.get(&key).is_none_or(|&c| c <= version)
    }

    /// Resident tiles built from a field that has since changed under them (W-69).
    pub fn stale(&self) -> usize {
        self.resident
            .iter()
            .filter(|(k, r)| !self.accepts(**k, r.version))
            .count()
    }

    /// Tiles a spatial view's frustum wants at time `now` (seconds) that are not built yet, or are
    /// stale (W-69): the jobs to start, nearest first. Marks the resident ones as demanded.
    pub fn demand_view(&mut self, cam: &Camera, now: f64) -> Vec<(i32, i32)> {
        let f = cam.frustum();
        let mut missing = Vec::new();
        for (&key, &bound) in self.candidates.iter().zip(&self.bounds) {
            let o = tile_origin(key);
            let bound = if self.loose_bounds { 1.0e5 } else { bound };
            let (lo, hi) = self
                .resident
                .get(&key)
                .map_or((-bound, bound), |r| (r.tile.min as f64, r.tile.max as f64));
            let centre = DVec3::new(
                o.x + TILE_SIZE * 0.5,
                o.y + TILE_SIZE * 0.5,
                (lo + hi) * 0.5,
            );
            let half_z = ((hi - lo) * 0.5).min(1.0e5);
            let radius = (2.0 * (TILE_SIZE * 0.5).powi(2) + half_z * half_z).sqrt() as f32;
            if f.sphere((centre - cam.pos).as_vec3(), radius) {
                let stale = self
                    .resident
                    .get(&key)
                    .is_some_and(|r| self.changed_at.get(&key).is_some_and(|&c| c > r.version));
                match self.resident.get_mut(&key) {
                    Some(r) => {
                        r.last_demand = now;
                        if stale {
                            missing.push(key);
                        }
                    }
                    None => missing.push(key),
                }
            }
        }
        missing.sort_by(|a, b| {
            let d = |k: &(i32, i32)| {
                (tile_origin(*k) + DVec3::new(256.0, 256.0, 0.0) - cam.pos).length_squared()
            };
            d(a).total_cmp(&d(b))
        });
        missing
    }

    /// A body above `(x, y)` wants the tile under it (`02e` §11.2: also for collision).
    pub fn demand_point(&mut self, x: f64, y: f64, now: f64) -> Option<(i32, i32)> {
        let key = (
            (x / TILE_SIZE).floor() as i32,
            (y / TILE_SIZE).floor() as i32,
        );
        if !self.candidates.contains(&key) {
            return None;
        }
        match self.resident.get_mut(&key) {
            Some(r) => {
                r.last_demand = now;
                None
            }
            None => Some(key),
        }
    }

    /// A finished job built from the current field, for a key with no tile yet: the tile enters
    /// the arena and the world.
    pub fn insert(
        &mut self,
        tile: Tile,
        world: &mut World,
        meshes: &mut Meshes,
        now: f64,
    ) -> ObjectId {
        let version = self.version;
        self.enter(tile, version, world, meshes, now)
    }

    /// A tile built from field `version` lands (W-69): it enters if it is current for its key and
    /// some effect still reaches it, replacing the tile drawn there (released at frame `serial`)
    /// unless that one is as new. Whether it entered.
    pub fn replace(
        &mut self,
        tile: Tile,
        version: u64,
        world: &mut World,
        meshes: &mut Meshes,
        now: f64,
        serial: u64,
    ) -> bool {
        let key = tile.key;
        if !self.accepts(key, version)
            || !self.candidates.contains(&key)
            || self
                .resident
                .get(&key)
                .is_some_and(|r| r.version >= version)
        {
            return false;
        }
        self.release(key, world, meshes, serial);
        self.enter(tile, version, world, meshes, now);
        true
    }

    fn enter(
        &mut self,
        tile: Tile,
        version: u64,
        world: &mut World,
        meshes: &mut Meshes,
        now: f64,
    ) -> ObjectId {
        meshes.ensure_terrain_indices();
        let key = tile.key;
        let tile = Arc::new(tile);
        let mesh = meshes.add_terrain_shared(Arc::new(TileVertices(tile.clone())), tile.errors);
        let obj = Object {
            kind: ObjectKind::Terrain { key },
            pose: Pose::at(tile_origin(key)),
            mesh,
            material: self.material,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        };
        let object = world.add(obj, meshes);
        self.resident.insert(
            key,
            Resident {
                object,
                mesh,
                tile,
                last_demand: now,
                version,
            },
        );
        object
    }

    /// Releases tiles nobody asked for in [`RELEASE_AFTER_S`].
    pub fn release_unused(
        &mut self,
        now: f64,
        world: &mut World,
        meshes: &mut Meshes,
        serial: u64,
    ) -> usize {
        let old: Vec<_> = self
            .resident
            .iter()
            .filter(|(_, r)| now - r.last_demand > RELEASE_AFTER_S)
            .map(|(k, _)| *k)
            .collect();
        for k in &old {
            self.release(*k, world, meshes, serial);
        }
        old.len()
    }

    fn release(&mut self, key: (i32, i32), world: &mut World, meshes: &mut Meshes, serial: u64) {
        if let Some(r) = self.resident.remove(&key) {
            world.remove(r.object, serial);
            meshes.remove(r.mesh, serial);
        }
    }

    pub fn resident(&self) -> usize {
        self.resident.len()
    }

    /// Every tile some effect reaches ([`Field::tiles`] of the field): what physics stands on
    /// whatever the views look at (the Stage's DW-16).
    pub fn candidates(&self) -> &[(i32, i32)] {
        &self.candidates
    }

    /// Each resident tile's mesh and tile (the Stage seeds its static colliders from them, DW-15).
    pub fn tile_meshes(&self) -> impl Iterator<Item = (MeshId, &Arc<Tile>)> + '_ {
        self.resident.values().map(|r| (r.mesh, &r.tile))
    }

    pub fn tile(&self, key: (i32, i32)) -> Option<&Arc<Tile>> {
        self.resident.get(&key).map(|r| &r.tile)
    }

    /// Height under `(x, y)`: from the built tile if there is one (what is drawn), else the field.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        let key = (
            (x / TILE_SIZE).floor() as i32,
            (y / TILE_SIZE).floor() as i32,
        );
        match self.resident.get(&key) {
            Some(r) => {
                let o = tile_origin(key);
                r.tile.height_at(x - o.x, y - o.y) as f64
            }
            None => self.field.height(x, y),
        }
    }

    /// The ground-hole window around the camera: one bit per built tile, and the uniform
    /// parameters (`WorldViewGpu::holes`).
    pub fn holes(&self, cam_pos: DVec3) -> ([u32; HOLE_WORDS], [f32; 4]) {
        let half = HOLE_WINDOW / 2;
        let ct = (
            (cam_pos.x / TILE_SIZE).floor() as i32,
            (cam_pos.y / TILE_SIZE).floor() as i32,
        );
        let corner = (ct.0 - half, ct.1 - half);
        let mut bits = [0u32; HOLE_WORDS];
        for key in self.resident.keys() {
            let (x, y) = (key.0 - corner.0, key.1 - corner.1);
            if (0..HOLE_WINDOW).contains(&x) && (0..HOLE_WINDOW).contains(&y) {
                let bit = (y * HOLE_WINDOW + x) as usize;
                bits[bit >> 5] |= 1 << (bit & 31);
            }
        }
        let params = [
            (cam_pos.x - corner.0 as f64 * TILE_SIZE) as f32,
            (cam_pos.y - corner.1 as f64 * TILE_SIZE) as f32,
            0.0,
            TILE_SIZE as f32,
        ];
        (bits, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_follow_the_product_rule() {
        let hill = Effect::preset(Preset::Hill, [0.0, 0.0], 100.0, [500.0, 500.0]);
        let valley = Effect {
            preset: Preset::Valley,
            ..hill.clone()
        };
        for p in [
            [0.0, 0.0],
            [250.0, 100.0],
            [499.0, 0.0],
            [500.0, 0.0],
            [800.0, 0.0],
        ] {
            assert_eq!(hill.height(p[0], p[1]) + valley.height(p[0], p[1]), 0.0);
        }
        assert!((hill.height(0.0, 0.0) - 100.0).abs() < 1e-9);
        assert!(hill.height(499.0, 0.0) < 0.001, "smooth at the rim");
        assert_eq!(hill.height(600.0, 0.0), 0.0);
        let ring = Effect::preset(Preset::Ring, [0.0, 0.0], 50.0, [1000.0, 1000.0]);
        assert!(
            ring.height(600.0, 0.0) > ring.height(0.0, 0.0),
            "a ring peaks at r = 0.6"
        );
        let f: HeightFn = Arc::new(|x, y| (x * 3.0).sin() * y);
        let formula = Effect {
            preset: Preset::Formula,
            formula: Some(f),
            ..hill.clone()
        };
        assert!(formula.height(100.0, 200.0).abs() > 0.0);
        let turned = Effect {
            rotation: std::f64::consts::FRAC_PI_2,
            preset: Preset::Slope,
            ..hill
        };
        assert!(turned.height(0.0, 200.0) > 0.0 && turned.height(200.0, 0.0).abs() < 1e-9);
    }

    #[test]
    fn tiles_cover_exactly_the_reach_of_effects() {
        let field = Field {
            effects: vec![Effect::preset(
                Preset::Hill,
                [1280.0, 1280.0],
                200.0,
                [1280.0, 1280.0],
            )],
        };
        let tiles = field.tiles();
        assert!(tiles.contains(&(2, 2)));
        assert!(
            !tiles.contains(&(-1, -1)),
            "the far corner of (−1, −1) is outside the disk"
        );
        let mut rng = crate::math::Rng::new(4);
        for _ in 0..5000 {
            let (x, y) = (
                rng.range(-500.0, 3100.0) as f64,
                rng.range(-500.0, 3100.0) as f64,
            );
            if field.height(x, y) != 0.0 {
                let key = (
                    (x / TILE_SIZE).floor() as i32,
                    (y / TILE_SIZE).floor() as i32,
                );
                assert!(tiles.contains(&key), "{x} {y}");
            }
        }
    }

    #[test]
    fn neighbouring_tiles_share_their_edges_exactly() {
        let field = Field {
            effects: vec![
                Effect::preset(Preset::Hill, [512.0, 300.0], 150.0, [700.0, 500.0]),
                Effect {
                    rotation: 0.4,
                    ..Effect::preset(Preset::Ring, [900.0, 900.0], 80.0, [600.0, 900.0])
                },
            ],
        };
        let a = build_tile(&field, (0, 0));
        let b = build_tile(&field, (1, 0));
        let c = build_tile(&field, (0, 1));
        for j in 0..GRID {
            assert_eq!(
                a.heights[j * GRID + QUADS],
                b.heights[j * GRID],
                "east edge row {j}"
            );
            assert_eq!(
                a.vertices[j * GRID + QUADS].normal,
                b.vertices[j * GRID].normal
            );
        }
        for i in 0..GRID {
            assert_eq!(
                a.heights[QUADS * GRID + i],
                c.heights[i],
                "south edge column {i}"
            );
        }
        assert!(a.errors.windows(2).all(|e| e[0] <= e[1]), "{:?}", a.errors);
        assert!(a.max > a.min);
        assert!(
            (a.height_at(8.0 * 10.0, 8.0 * 20.0) as f64 - field.height(80.0, 160.0)).abs() < 1e-3
        );
    }

    /// Every index set covers the tile exactly once (area 64² in grid units), winds up, and a
    /// stitched edge uses only the vertices of the next coarser level.
    #[test]
    fn stitched_sets_tile_the_square_without_cracks() {
        let sets = stitched_index_sets();
        for (level, masks) in sets.iter().enumerate() {
            for (mask, list) in masks.iter().enumerate() {
                assert_eq!(list.len() % 3, 0);
                let mut area = 0i64;
                for t in list.as_chunks::<3>().0 {
                    let p: Vec<(i64, i64)> = t
                        .iter()
                        .map(|&v| ((v as usize % GRID) as i64, (v as usize / GRID) as i64))
                        .collect();
                    let cross = (p[1].0 - p[0].0) * (p[2].1 - p[0].1)
                        - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
                    assert!(
                        cross > 0,
                        "level {level} mask {mask}: triangle {p:?} winds down"
                    );
                    area += cross;
                }
                assert_eq!(
                    area,
                    2 * (QUADS * QUADS) as i64,
                    "level {level} mask {mask}"
                );
                assert_eq!(
                    list.len() as u32 / 3,
                    if level + 1 < LEVELS && mask != 0 {
                        list.len() as u32 / 3
                    } else {
                        level_triangles(level)
                    }
                );
                if level + 1 < LEVELS {
                    let coarse = 2usize << level;
                    for t in list {
                        let (x, y) = (*t as usize % GRID, *t as usize / GRID);
                        if mask & 1 != 0 && y == 0 {
                            assert_eq!(x % coarse, 0, "north edge vertex {x}");
                        }
                        if mask & 2 != 0 && x == QUADS {
                            assert_eq!(y % coarse, 0, "east edge vertex {y}");
                        }
                        if mask & 4 != 0 && y == QUADS {
                            assert_eq!(x % coarse, 0);
                        }
                        if mask & 8 != 0 && x == 0 {
                            assert_eq!(y % coarse, 0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tiles_come_by_demand_and_go_when_unused() {
        let field = Field {
            effects: vec![Effect::preset(
                Preset::Hill,
                [1280.0, 1280.0],
                200.0,
                [1280.0, 1280.0],
            )],
        };
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let mut t = Terrain::new(field, world.ground_material);
        let cam =
            Camera::from_yaw_pitch(DVec3::new(1280.0, 4000.0, 600.0), 0.0, -0.2, 1.0, 0.5, 1.6);
        let wanted = t.demand_view(&cam, 0.0);
        assert!(!wanted.is_empty());
        for key in wanted.iter().take(3) {
            let tile = build_tile(&t.field, *key);
            t.insert(tile, &mut world, &mut meshes, 0.0);
        }
        assert_eq!(t.resident(), 3);
        let again = t.demand_view(&cam, 1.0);
        assert_eq!(
            again.len(),
            wanted.len() - 3,
            "built tiles are not asked for again"
        );
        let (bits, params) = t.holes(cam.pos);
        assert_eq!(bits.iter().map(|w| w.count_ones()).sum::<u32>(), 3);
        assert_eq!(params[2], 0.0, "the first slot");
        assert_eq!(
            t.release_unused(2.5, &mut world, &mut meshes, 7),
            0,
            "demanded at 1.0"
        );
        assert_eq!(t.release_unused(3.5, &mut world, &mut meshes, 7), 3);
        assert_eq!(t.resident(), 0);
    }

    /// W-74: a tile's vertices enter the mesh arena where the terrain keeps them, not copied, and
    /// leave it with the tile.
    #[test]
    fn a_tile_s_vertices_are_moved_into_the_arena_not_copied() {
        let field = Field {
            effects: vec![Effect::preset(
                Preset::Hill,
                [1280.0, 1280.0],
                200.0,
                [1280.0, 1280.0],
            )],
        };
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let mut t = Terrain::new(field, world.ground_material);
        let key = t.field.tiles()[0];
        let object = t.insert(build_tile(&t.field, key), &mut world, &mut meshes, 0.0);
        let tile = t.tile(key).expect("resident").clone();
        let mesh = meshes
            .get(world.get(object).expect("object").mesh)
            .expect("mesh")
            .clone();
        let held = meshes
            .vertices
            .get(mesh.vertices.start as usize..mesh.vertices.end as usize)
            .expect("in the arena");
        assert_eq!(
            held.as_ptr(),
            tile.vertices.as_ptr(),
            "the tile's own vertices"
        );
        assert_eq!(held.len(), GRID * GRID);
        assert_eq!(
            Arc::strong_count(&tile),
            3,
            "the terrain, the arena and this test"
        );
        assert_eq!(t.release_unused(10.0, &mut world, &mut meshes, 3), 1);
        meshes.frames_completed(3);
        assert_eq!(Arc::strong_count(&tile), 1, "both let go");
    }

    /// W-69: a changed effect re-tiles only the tiles it reaches (at its old place and its new);
    /// the stale tiles stay drawn until their rebuilt ones land, and a tile built from the old
    /// field is refused where the change reached.
    #[test]
    fn a_changed_effect_retiles_only_the_tiles_it_reaches() {
        let a = Effect::preset(Preset::Hill, [256.0, 256.0], 200.0, [600.0, 600.0]);
        let b = Effect::preset(Preset::Valley, [20_000.0, 256.0], 150.0, [600.0, 600.0]);
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let mut t = Terrain::new(
            Field {
                effects: vec![a.clone(), b.clone()],
            },
            world.ground_material,
        );
        let all = t.field.tiles();
        for &k in &all {
            let tile = build_tile(&t.field, k);
            t.insert(tile, &mut world, &mut meshes, 0.0);
        }
        let (of_a, of_b) = (
            Field {
                effects: vec![a.clone()],
            }
            .tiles(),
            Field {
                effects: vec![b.clone()],
            }
            .tiles(),
        );
        assert_eq!(of_a.len() + of_b.len(), all.len());
        assert_eq!(
            t.set_field(
                Field {
                    effects: vec![b.clone(), a.clone()]
                },
                &mut world,
                &mut meshes,
                1
            ),
            0
        );
        let higher = Effect {
            amplitude: 300.0,
            ..a.clone()
        };
        let v_old = t.version;
        let stale = t.set_field(
            Field {
                effects: vec![higher.clone(), b.clone()],
            },
            &mut world,
            &mut meshes,
            2,
        );
        assert_eq!(
            (stale, t.stale(), t.resident()),
            (of_a.len(), of_a.len(), all.len())
        );
        assert!(
            of_b.iter().all(|&k| t.accepts(k, v_old)) && of_a.iter().all(|&k| !t.accepts(k, v_old))
        );
        let cam = Camera::from_yaw_pitch(
            DVec3::new(10_000.0, 30_000.0, 30_000.0),
            0.0,
            -0.75,
            1.4,
            0.5,
            2.0,
        );
        let mut wanted = t.demand_view(&cam, 1.0);
        wanted.sort();
        assert_eq!(wanted, of_a);
        let k = of_a[0];
        assert!(!t.replace(
            build_tile(
                &Field {
                    effects: vec![a.clone(), b.clone()]
                },
                k
            ),
            v_old,
            &mut world,
            &mut meshes,
            1.0,
            3
        ));
        let before = t.tile(k).map(|x| x.max).unwrap();
        assert!(t.replace(
            build_tile(&t.field.clone(), k),
            t.version,
            &mut world,
            &mut meshes,
            1.0,
            3
        ));
        assert!(
            t.tile(k).map(|x| x.max).unwrap() > before,
            "the higher hill"
        );
        assert_eq!((t.stale(), t.resident()), (of_a.len() - 1, all.len()));
        let moved = Effect {
            centre: [40_000.0, 256.0],
            ..b.clone()
        };
        t.set_field(
            Field {
                effects: vec![higher, moved.clone()],
            },
            &mut world,
            &mut meshes,
            4,
        );
        assert_eq!(t.resident(), of_a.len());
        assert!(of_b.iter().all(|k| t.tile(*k).is_none()));
        assert!(
            !t.replace(
                build_tile(&Field { effects: vec![b] }, of_b[0]),
                t.version,
                &mut world,
                &mut meshes,
                2.0,
                5
            ),
            "no effect reaches it any more"
        );
        let of_moved = Field {
            effects: vec![moved],
        }
        .tiles();
        assert!(
            of_moved
                .iter()
                .all(|&k| t.tile(k).is_none() && t.accepts(k, t.version))
        );
    }
}
