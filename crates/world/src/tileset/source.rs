//! Revisioned local source layers (05.T04a's shared-source part, on a flat local root): a supplied
//! height grid or a supplied mesh, published as a layer with its representation tree, and
//! authored patches that change the layer without touching its source.
//!
//! - **Revisions.** A layer starts at revision 1; each patch makes the next revision and the
//!   sources' generation moves on. A tile's own revision is the latest patch that reaches its box
//!   or normal samples ([`Layer::tile_revision`]), so an earlier product stays current for each tile a patch
//!   misses — a local edit invalidates its tiles, not the layer.
//! - **Preservation.** The supplied heights and triangles are never rewritten: a layer's height is
//!   its grid plus its patches, evaluated where a product samples it.
//! - **Bounds.** A patch widens the tiling's vertical range before any product shows it, so a
//!   raised hill is never culled by the bound of the unmodified ground (R0487).

use super::id::{Subdivision, TileId};
use super::tree::{Aabb, Refine, Tileset};
use crate::math::{DVec3, Vec3};
use crate::mesh::MeshData;
use std::sync::Arc;

/// Samples along each side of a height product: 32 × 32 quads.
pub const HEIGHT_GRID: usize = 33;
/// Triangles above which a mesh tile divides.
pub const LEAF_TRIANGLES: usize = 2048;
/// The deepest level a mesh tiling reaches.
pub const MESH_LEVELS: u8 = 8;
/// A mesh tiling's root error as a fraction of its box's side.
pub const MESH_ROOT_ERROR: f64 = 1.0 / 64.0;
/// Levels per subtree of the tilings made here.
const SUBTREE_LEVELS: u8 = 4;

/// A supplied grid of heights, row by row from its low corner (`x` along a row, `y` across rows),
/// in the layer's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct HeightGrid {
    /// Distance between samples.
    pub spacing: f64,
    /// Samples along x and along y.
    pub size: [usize; 2],
    pub heights: Arc<[f32]>,
}

impl HeightGrid {
    /// A grid, if its sizes agree and every height is finite.
    pub fn new(spacing: f64, size: [usize; 2], heights: Vec<f32>) -> Option<HeightGrid> {
        let ok = spacing.is_finite()
            && spacing > 0.0
            && size[0] >= 2
            && size[1] >= 2
            && heights.len() == size[0] * size[1]
            && heights.iter().all(|h| h.is_finite());
        ok.then(|| HeightGrid {
            spacing,
            size,
            heights: heights.into(),
        })
    }

    /// The covered rectangle `[x0, y0, x1, y1]`.
    pub fn extent(&self) -> [f64; 4] {
        [
            0.0,
            0.0,
            (self.size[0] - 1) as f64 * self.spacing,
            (self.size[1] - 1) as f64 * self.spacing,
        ]
    }

    pub fn at(&self, i: usize, j: usize) -> f32 {
        let i = i.min(self.size[0] - 1);
        let j = j.min(self.size[1] - 1);
        self.heights[j * self.size[0] + i]
    }

    /// The height at `(x, y)`, bilinear between samples, clamped to the grid.
    pub fn sample(&self, x: f64, y: f64) -> f64 {
        let fx = (x / self.spacing).clamp(0.0, (self.size[0] - 1) as f64);
        let fy = (y / self.spacing).clamp(0.0, (self.size[1] - 1) as f64);
        let (i, j) = (fx.floor() as usize, fy.floor() as usize);
        let (tx, ty) = (fx - i as f64, fy - j as f64);
        let h = |a: usize, b: usize| self.at(a, b) as f64;
        let top = h(i, j) * (1.0 - tx) + h(i + 1, j) * tx;
        let bottom = h(i, j + 1) * (1.0 - tx) + h(i + 1, j + 1) * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// The lowest and highest heights.
    pub fn range(&self) -> (f32, f32) {
        self.heights
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)))
    }
}

/// An authored change of a height layer: a smooth bump (or dip) of `height` at `centre`, fading to
/// nothing at `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    /// The layer revision the patch made.
    pub revision: u64,
    pub centre: [f64; 2],
    pub radius: f64,
    pub height: f64,
}

impl Patch {
    pub fn at(&self, x: f64, y: f64) -> f64 {
        let (dx, dy) = (x - self.centre[0], y - self.centre[1]);
        let r2 = (dx * dx + dy * dy) / (self.radius * self.radius);
        if r2 >= 1.0 {
            0.0
        } else {
            self.height * (1.0 - r2) * (1.0 - r2)
        }
    }

    /// The patch's box in the layer's frame, over all heights.
    pub fn reach(&self) -> Aabb {
        Aabb::new(
            DVec3::new(
                self.centre[0] - self.radius,
                self.centre[1] - self.radius,
                f64::MIN,
            ),
            DVec3::new(
                self.centre[0] + self.radius,
                self.centre[1] + self.radius,
                f64::MAX,
            ),
        )
    }

    // A child samples no farther outside its parent than the parent's own
    // grid spacing. Prune by that distance, even if this level misses the bump.
    fn near(&self, b: &Aabb) -> bool {
        let step = b.size() / (HEIGHT_GRID - 1) as f64;
        let margin = DVec3::new(step.x, step.y, 0.);
        self.reach()
            .intersects(&Aabb::new(b.min - margin, b.max + margin))
    }

    // build::height_product and height_textures take centred differences.
    // Only the outer row/column can sample outside the tile, at a full step
    // from a vertex or half a step from the edge for a texel centre.
    fn affects(&self, b: &Aabb) -> bool {
        if self.reach().intersects(b) {
            return true;
        }
        if !self.near(b) {
            return false;
        }
        let edge = |side: usize, offset: f64| {
            let dx = (b.max.x - b.min.x) / side as f64;
            let dy = (b.max.y - b.min.y) / side as f64;
            let x = |i: usize| b.min.x + dx * (i as f64 + offset);
            let y = |i: usize| b.min.y + dy * (i as f64 + offset);
            let last = if offset == 0. { side } else { side - 1 };
            (0..=last).any(|i| {
                self.at(x(0) - dx, y(i)) != 0.
                    || self.at(x(last) + dx, y(i)) != 0.
                    || self.at(x(i), y(0) - dy) != 0.
                    || self.at(x(i), y(last) + dy) != 0.
            })
        };
        edge(HEIGHT_GRID - 1, 0.) || edge(super::build::TEXTURE_SIDE as usize, 0.5)
    }

    fn affected_tiles(&self, tileset: &Tileset) -> Vec<TileId> {
        let mut out = Vec::new();
        let mut stack = vec![tileset.root()];
        while let Some(tile) = stack.pop() {
            let b = tileset.bounds_of(tile);
            if self.near(&b) {
                if self.affects(&b) {
                    out.push(tile);
                }
                stack.extend(tileset.available_children(tile));
            }
        }
        out.sort_by_key(|t| (t.level(), t.morton()));
        out
    }
}

/// A supplied triangle mesh, in the layer's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshSource {
    pub positions: Arc<[Vec3]>,
    pub normals: Arc<[Vec3]>,
    pub uvs: Arc<[[f32; 2]]>,
    pub indices: Arc<[u32]>,
}

impl MeshSource {
    /// A mesh, if its arrays agree, it has a triangle and every index names a vertex.
    pub fn new(
        positions: Vec<Vec3>,
        normals: Vec<Vec3>,
        uvs: Vec<[f32; 2]>,
        indices: Vec<u32>,
    ) -> Option<MeshSource> {
        let n = positions.len();
        let ok = n > 0
            && normals.len() == n
            && uvs.len() == n
            && indices.len() >= 3
            && indices.len() % 3 == 0
            && indices.iter().all(|&i| (i as usize) < n)
            && positions.iter().all(|p| p.is_finite());
        ok.then(|| MeshSource {
            positions: positions.into(),
            normals: normals.into(),
            uvs: uvs.into(),
            indices: indices.into(),
        })
    }

    /// The finest level of an arena mesh (an imported model's mesh, for instance).
    pub fn from_mesh_data(data: &MeshData) -> Option<MeshSource> {
        let level = data.levels.first()?;
        let (first, count) = (level.indices.0 as usize, level.indices.1 as usize);
        let base = level.first_vertex;
        let indices: Vec<u32> = data
            .indices
            .get(first..first + count)?
            .iter()
            .map(|&i| i + base)
            .collect();
        MeshSource::new(
            data.vertices
                .iter()
                .map(|v| Vec3::from_array(v.pos))
                .collect(),
            data.vertices
                .iter()
                .map(|v| crate::math::oct_decode(v.normal))
                .collect(),
            data.vertices.iter().map(|v| v.uv).collect(),
            indices,
        )
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// The centre of triangle `t`.
    pub fn centroid(&self, t: usize) -> Vec3 {
        let i = &self.indices[t * 3..t * 3 + 3];
        (self.positions[i[0] as usize]
            + self.positions[i[1] as usize]
            + self.positions[i[2] as usize])
            * (1.0 / 3.0)
    }

    /// The box around the mesh.
    pub fn bounds(&self) -> Aabb {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in self.positions.iter() {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        Aabb::new(lo.as_dvec3(), hi.as_dvec3())
    }
}

/// What a layer holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Data {
    Height(HeightGrid),
    Mesh(MeshSource),
}

/// A layer's id within its sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LayerId(pub u32);

/// One published layer. Cheap to clone: a job takes its own copy, so a later patch never changes
/// what a running job reads.
#[derive(Clone, Debug)]
pub struct Layer {
    pub id: LayerId,
    pub name: Arc<str>,
    /// Where the layer's frame stands in the world.
    pub origin: DVec3,
    pub data: Arc<Data>,
    pub patches: Arc<[Patch]>,
    pub revision: u64,
    pub tileset: Arc<Tileset>,
}

impl Layer {
    fn displacement(&self, x: f64, y: f64) -> f64 {
        self.patches.iter().map(|p| p.at(x, y)).sum()
    }

    /// A height layer's height at `(x, y)`: its grid plus its patches.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        match &*self.data {
            Data::Height(g) => g.sample(x, y) + self.displacement(x, y),
            Data::Mesh(_) => 0.0,
        }
    }

    /// The last patch reaching the tile's box or its normal samples, else 1.
    pub fn tile_revision(&self, tile: TileId) -> u64 {
        let b = self.tileset.bounds_of(tile);
        self.patches
            .iter()
            .filter(|p| p.affects(&b))
            .map(|p| p.revision)
            .max()
            .unwrap_or(1)
    }

    /// Whether a product made at `revision` still shows `tile` as the layer is now.
    pub fn current(&self, tile: TileId, revision: u64) -> bool {
        revision >= self.tile_revision(tile)
    }
}

/// What publishing or patching refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceError(pub String);

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SourceError {}

/// The published layers of one local root.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    layers: Vec<Layer>,
    generation: u64,
    next: u32,
}

impl Sources {
    pub fn new() -> Sources {
        Sources::default()
    }

    /// Moves on with every publish, patch and removal.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    /// Publishes `data` as a layer standing at `origin`, with its representation tree.
    pub fn publish(
        &mut self,
        name: &str,
        origin: DVec3,
        data: Data,
    ) -> Result<LayerId, SourceError> {
        let id = LayerId(self.next);
        let mut layer = Layer {
            id,
            name: Arc::from(name),
            origin,
            data: Arc::new(data),
            patches: Arc::from(Vec::new()),
            revision: 1,
            tileset: Arc::new(Tileset::new(
                Subdivision::Quadtree,
                Refine::Replace,
                Aabb::new(DVec3::ZERO, DVec3::ZERO),
                0.0,
                SUBTREE_LEVELS,
                1,
            )),
        };
        let tileset = match &*layer.data {
            Data::Height(g) => height_tileset(&layer, g),
            Data::Mesh(m) => mesh_tileset(m),
        };
        if tileset.count() == 0 {
            return Err(SourceError("The source has nothing to show.".into()));
        }
        layer.tileset = Arc::new(tileset);
        self.next += 1;
        self.generation += 1;
        self.layers.push(layer);
        Ok(id)
    }

    /// Adds a patch and returns affected tiles coarsest first. Only a patch
    /// reaching a tile's box can change its geometric error.
    pub fn patch(
        &mut self,
        id: LayerId,
        centre: [f64; 2],
        radius: f64,
        height: f64,
    ) -> Result<Vec<TileId>, SourceError> {
        if !(radius.is_finite()
            && radius > 0.0
            && height.is_finite()
            && centre.iter().all(|c| c.is_finite()))
        {
            return Err(SourceError(
                "The patch's centre, radius or height is not usable.".into(),
            ));
        }
        let layer = self
            .layers
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or_else(|| SourceError("The layer is not published.".into()))?;
        if !matches!(&*layer.data, Data::Height(_)) {
            return Err(SourceError("Only a height layer takes a patch.".into()));
        }
        let revision = layer.revision + 1;
        let patch = Patch {
            revision,
            centre,
            radius,
            height,
        };
        let mut patches: Vec<Patch> = layer.patches.to_vec();
        patches.push(patch);
        layer.patches = Arc::from(patches);
        layer.revision = revision;
        let touched = patch.affected_tiles(&layer.tileset);
        // Widen the vertical range first (R0487), then measure the touched tiles again.
        let mut tileset = (*layer.tileset).clone();
        let (lo, hi) = (tileset.bounds.min.z, tileset.bounds.max.z);
        let (lo, hi) = (lo.min(lo + height.min(0.0)), hi.max(hi + height.max(0.0)));
        tileset.bounds = Aabb::new(
            DVec3::new(tileset.bounds.min.x, tileset.bounds.min.y, lo),
            DVec3::new(tileset.bounds.max.x, tileset.bounds.max.y, hi),
        );
        for &t in &touched {
            let b = tileset.bounds_of(t);
            if patch.reach().intersects(&b) {
                tileset.set_error(t, height_error(layer, &b));
            }
        }
        tileset.geometric_error = tileset.geometric_error(tileset.root());
        layer.tileset = Arc::new(tileset);
        self.generation += 1;
        Ok(touched)
    }

    /// Removes a layer.
    pub fn remove(&mut self, id: LayerId) -> bool {
        let before = self.layers.len();
        self.layers.retain(|l| l.id != id);
        let removed = self.layers.len() != before;
        if removed {
            self.generation += 1;
        }
        removed
    }
}

/// The heights a height product of box `b` samples: `HEIGHT_GRID²`, row by row.
pub fn height_samples(layer: &Layer, b: &Aabb) -> Vec<f64> {
    let n = HEIGHT_GRID;
    let mut out = Vec::with_capacity(n * n);
    for j in 0..n {
        let y = b.min.y + (b.max.y - b.min.y) * j as f64 / (n - 1) as f64;
        for i in 0..n {
            let x = b.min.x + (b.max.x - b.min.x) * i as f64 / (n - 1) as f64;
            out.push(layer.height(x, y));
        }
    }
    out
}

/// The largest difference, at the source's own samples inside `b` (and its corners), between the
/// layer's height and what a height product of `b` shows between its samples: the product's
/// geometric error.
pub fn height_error(layer: &Layer, b: &Aabb) -> f32 {
    let Data::Height(g) = &*layer.data else {
        return 0.0;
    };
    let grid = height_samples(layer, b);
    let n = HEIGHT_GRID;
    let (w, h) = (b.max.x - b.min.x, b.max.y - b.min.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    let s = g.spacing;
    let i0 = (b.min.x / s).ceil().max(0.0) as usize;
    let i1 = ((b.max.x / s).floor().max(0.0) as usize).min(g.size[0] - 1);
    let j0 = (b.min.y / s).ceil().max(0.0) as usize;
    let j1 = ((b.max.y / s).floor().max(0.0) as usize).min(g.size[1] - 1);
    // The same product-grid interpolation weights recur down each column
    // and across each row. Keep the original operation order for both axes.
    let axis = |k: usize, min: f64, span: f64| {
        let p = k as f64 * s;
        let f = ((p - min) / span * (n - 1) as f64).clamp(0., (n - 1) as f64);
        let cell = (f.floor() as usize).min(n - 2);
        (p, cell, f - cell as f64, p / s == k as f64)
    };
    let columns: Vec<_> = (i0..=i1).map(|i| axis(i, b.min.x, w)).collect();
    let mut worst = 0.0f64;
    for j in j0..=j1 {
        let (y, row, ty, exact_y) = axis(j, b.min.y, h);
        let top = &grid[row * n..][..n];
        let bottom = &grid[(row + 1) * n..][..n];
        for (i, &(x, col, tx, exact_x)) in (i0..=i1).zip(&columns) {
            // At an exact source node bilinear sampling returns the original
            // height. Non-binary spacings can round just off that node.
            let source = if exact_x && exact_y {
                g.at(i, j) as f64
            } else {
                g.sample(x, y)
            };
            let a = top[col] * (1. - tx) + top[col + 1] * tx;
            let b = bottom[col] * (1. - tx) + bottom[col + 1] * tx;
            let shown = a * (1. - ty) + b * ty;
            worst = worst.max((source + layer.displacement(x, y) - shown).abs());
        }
    }
    worst as f32
}

/// A height layer's quadtree: every tile down to the level whose samples are as close as the
/// grid's, each with its measured error.
fn height_tileset(layer: &Layer, g: &HeightGrid) -> Tileset {
    let e = g.extent();
    let (lo, hi) = g.range();
    let side = (e[2] - e[0]).max(e[3] - e[1]);
    let mut levels = 1u8;
    while side / (1u64 << (levels - 1)) as f64 / (HEIGHT_GRID - 1) as f64 > g.spacing
        && levels <= Subdivision::Quadtree.max_level()
    {
        levels += 1;
    }
    let bounds = Aabb::new(
        DVec3::new(e[0], e[1], lo as f64),
        DVec3::new(e[2], e[3], hi as f64),
    );
    let mut t = Tileset::new(
        Subdivision::Quadtree,
        Refine::Replace,
        bounds,
        0.0,
        SUBTREE_LEVELS,
        levels,
    );
    let mut stack = vec![t.root()];
    while let Some(id) = stack.pop() {
        let b = t.bounds_of(id);
        t.mark(id, true, Some(height_error(layer, &b)));
        if id.level() + 1 < levels {
            stack.extend(id.children());
        }
    }
    t.geometric_error = t.geometric_error(t.root());
    t
}

/// A mesh layer's octree over a cube around the mesh: a tile divides while it holds more than
/// [`LEAF_TRIANGLES`] triangle centres; leaves show the mesh exactly (error 0), other tiles take the
/// implicit error, halving from [`MESH_ROOT_ERROR`] of the cube's side.
fn mesh_tileset(m: &MeshSource) -> Tileset {
    let b = m.bounds();
    let c = b.centre();
    let half = b.size().max_element().max(1e-3) * 0.5;
    let cube = Aabb::new(c - DVec3::splat(half), c + DVec3::splat(half));
    let mut t = Tileset::new(
        Subdivision::Octree,
        Refine::Replace,
        cube,
        2.0 * half * MESH_ROOT_ERROR,
        SUBTREE_LEVELS.min(5),
        MESH_LEVELS,
    );
    let centroids: Vec<Vec3> = (0..m.triangles()).map(|i| m.centroid(i)).collect();
    let mut stack = vec![(t.root(), (0..centroids.len() as u32).collect::<Vec<u32>>())];
    while let Some((id, tris)) = stack.pop() {
        let leaf = tris.len() <= LEAF_TRIANGLES || id.level() + 1 >= MESH_LEVELS;
        t.mark(id, true, leaf.then_some(0.0));
        if leaf {
            continue;
        }
        let mut parts: Vec<Vec<u32>> = vec![Vec::new(); 8];
        for child in id.children() {
            let cb = t.bounds_of(child);
            let closed = t.closed_faces(child);
            parts[child.child_index() as usize] = tris
                .iter()
                .copied()
                .filter(|&k| cb.holds(centroids[k as usize], closed))
                .collect();
        }
        for (child, list) in id.children().zip(parts) {
            if !list.is_empty() {
                stack.push((child, list));
            }
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tileset::{build::build, scenario};

    fn ramp(n: usize) -> HeightGrid {
        let heights = (0..n * n)
            .map(|k| {
                let (i, j) = ((k % n) as f32, (k / n) as f32);
                (i * 0.3).sin() * 4.0 + j * 0.05
            })
            .collect();
        HeightGrid::new(2.0, [n, n], heights).unwrap()
    }

    // Scalar reference: evaluate both bilinear surfaces anew at every source node.
    fn reference_error(layer: &Layer, b: &Aabb) -> f32 {
        let Data::Height(g) = &*layer.data else {
            unreachable!()
        };
        let grid = height_samples(layer, b);
        let n = HEIGHT_GRID;
        let s = g.spacing;
        let mut worst = 0.0_f64;
        for j in (b.min.y / s).ceil() as usize..=((b.max.y / s).floor() as usize).min(g.size[1] - 1)
        {
            let y = j as f64 * s;
            for i in
                (b.min.x / s).ceil() as usize..=((b.max.x / s).floor() as usize).min(g.size[0] - 1)
            {
                let x = i as f64 * s;
                let fx = ((x - b.min.x) / (b.max.x - b.min.x) * (n - 1) as f64)
                    .clamp(0., (n - 1) as f64);
                let fy = ((y - b.min.y) / (b.max.y - b.min.y) * (n - 1) as f64)
                    .clamp(0., (n - 1) as f64);
                let (cx, cy) = (
                    (fx.floor() as usize).min(n - 2),
                    (fy.floor() as usize).min(n - 2),
                );
                let (tx, ty) = (fx - cx as f64, fy - cy as f64);
                let p = cy * n + cx;
                let top = grid[p] * (1. - tx) + grid[p + 1] * tx;
                let bottom = grid[p + n] * (1. - tx) + grid[p + n + 1] * tx;
                let shown = top * (1. - ty) + bottom * ty;
                worst = worst.max((layer.height(x, y) - shown).abs());
            }
        }
        worst as f32
    }

    #[test]
    fn edited_errors_match_full_resampling_on_exact_and_fractional_grids() {
        let mut fractional = ramp(66);
        fractional.spacing = 0.1;
        for grid in [scenario::ground(), fractional] {
            let mut sources = Sources::new();
            let extent = grid.extent()[2];
            let id = sources
                .publish("ground", DVec3::ZERO, Data::Height(grid.clone()))
                .unwrap();
            let original = sources.layer(id).unwrap().tileset.bounds;
            let centre = [extent * 0.585; 2];
            let radius = extent * 40. / 512.;
            let touched = sources.patch(id, centre, radius, 12.).unwrap();
            let layer = sources.layer(id).unwrap();
            if grid.size == [257, 257] {
                assert_eq!(layer.tileset.touching(&layer.patches[0].reach()).len(), 7);
                assert_eq!(touched.len(), 11);
            }
            assert_eq!(layer.tileset.bounds.max.z, original.max.z + 12.);
            sources.patch(id, centre, radius * 0.5, -7.).unwrap();
            let layer = sources.layer(id).unwrap();
            let t = &layer.tileset;
            assert_eq!(t.bounds.min.z, original.min.z - 7.);
            assert_eq!(t.bounds.max.z, original.max.z + 12.);
            assert_eq!(
                layer.height(centre[0], centre[1]),
                grid.sample(centre[0], centre[1]) + 5.
            );
            for tile in t.touching(&t.bounds) {
                let b = t.bounds_of(tile);
                assert_eq!(
                    t.geometric_error(tile),
                    f64::from(reference_error(layer, &b)),
                    "{tile:?}"
                );
            }
        }
    }

    #[test]
    fn a_patch_outside_a_tile_invalidates_only_its_sampled_edge_normals() {
        let grid = HeightGrid::new(1., [65, 65], vec![0.; 65 * 65]).unwrap();
        let mut sources = Sources::new();
        let id = sources
            .publish("flat", DVec3::ZERO, Data::Height(grid))
            .unwrap();
        let root = sources.layer(id).unwrap().tileset.root();
        let left = root.child(0).unwrap();
        let right = root.child(1).unwrap();
        let old = build(sources.layer(id).unwrap(), left).unwrap();
        // The rightmost vertex at x=32 takes its derivative at x=31 and 33.
        let touched = sources.patch(id, [33., 16.], 0.25, 8.).unwrap();
        assert_eq!(touched, [root, left, right]);
        let layer = sources.layer(id).unwrap();
        assert!(!layer.current(left, old.revision));
        let updated = build(layer, left).unwrap();
        assert_eq!(old.bounds, updated.bounds);
        assert_eq!(old.error, updated.error);
        let edge = 16 * HEIGHT_GRID + 32;
        for (i, (a, b)) in old.vertices.iter().zip(&updated.vertices).enumerate() {
            assert_eq!(a.pos, b.pos);
            assert_eq!(a.normal != b.normal, i == edge);
        }
        assert_eq!(old.textures[1], updated.textures[1]);
        // The last texel centre samples x=32.5, between vertex samples.
        let touched = sources.patch(id, [32.5, 16.5], 0.25, 8.).unwrap();
        assert_eq!(touched, [root, left, right]);
        let layer = sources.layer(id).unwrap();
        let textured = build(layer, left).unwrap();
        assert_eq!(updated.vertices, textured.vertices);
        assert_ne!(updated.textures[1], textured.textures[1]);
        assert_eq!(layer.tile_revision(left), 3);
        // Inside the neighbour's margin, but between all its normal samples.
        let touched = sources.patch(id, [32.25, 16.25], 0.1, 8.).unwrap();
        assert_eq!(touched, [root, right]);
        assert!(sources.layer(id).unwrap().current(left, textured.revision));
    }

    #[test]
    fn a_height_layer_tiles_down_to_its_spacing_and_errors_shrink_with_depth() {
        let mut s = Sources::new();
        let id = s
            .publish("ground", DVec3::ZERO, Data::Height(ramp(129)))
            .unwrap();
        let l = s.layer(id).unwrap();
        let t = &l.tileset;
        // 256 units across, 32 quads a product: 8, 4 and 2 units between samples.
        assert_eq!(t.available_levels, 3);
        assert_eq!(t.count(), 1 + 4 + 16);
        let root = t.root();
        let child = root.child(0).unwrap();
        let leaf = child.child(0).unwrap();
        assert!(t.geometric_error(root) > t.geometric_error(leaf));
        assert!(
            t.geometric_error(leaf) < 1e-3,
            "{}",
            t.geometric_error(leaf)
        );
        assert_eq!(s.generation(), 1);
    }

    #[test]
    fn a_patch_makes_a_revision_for_the_tiles_it_reaches_only_and_widens_the_bounds() {
        let mut s = Sources::new();
        let id = s
            .publish("ground", DVec3::ZERO, Data::Height(ramp(129)))
            .unwrap();
        let top = s.layer(id).unwrap().tileset.bounds.max.z;
        let touched = s.patch(id, [20.0, 20.0], 10.0, 30.0).unwrap();
        let l = s.layer(id).unwrap();
        assert_eq!(l.revision, 2);
        assert_eq!(s.generation(), 2);
        assert!(l.tileset.bounds.max.z >= top + 29.9);
        let root = l.tileset.root();
        assert!(touched.contains(&root));
        let near = TileId::from_coords(Subdivision::Quadtree, 2, [0, 0, 0]).unwrap();
        let far = TileId::from_coords(Subdivision::Quadtree, 2, [3, 3, 0]).unwrap();
        assert!(touched.contains(&near));
        assert!(!touched.contains(&far));
        assert_eq!(l.tile_revision(near), 2);
        assert_eq!(l.tile_revision(far), 1);
        assert!(l.current(far, 1));
        assert!(!l.current(near, 1));
        // The source is kept: the grid itself did not change.
        let Data::Height(g) = &*l.data else {
            panic!("a height layer");
        };
        assert_eq!(g.heights[0], ramp(129).heights[0]);
        assert!((l.height(20.0, 20.0) - g.sample(20.0, 20.0) - 30.0).abs() < 1e-9);
        assert!(s.patch(id, [0.0, 0.0], -1.0, 1.0).is_err());
    }
}
