//! The representation tree (D05.1, RP.R1): an implicit tiling with a geometric error per node and
//! availability bitstreams, shaped like 3D Tiles 1.1's implicit tiling.
//!
//! A [`Tileset`] names its subdivision (`subdivisionScheme`), its refinement (`refine`), the
//! root's box (`boundingVolume.box`, here axis-aligned in the layer's frame), the root's
//! `geometricError`, `subtreeLevels` and `availableLevels`. Which tiles exist is stored as
//! [`Subtree`]s, each with the three bitstreams of a 3D Tiles subtree in its bit order (tile,
//! content and child-subtree availability; bit `i` is bit `i % 8` of byte `i / 8`; tiles ordered
//! by level, then Morton index). A node's geometric error is the root's halved at each level, as
//! implicit tiling defines it, unless a per-node value was stored (the `TILE_GEOMETRIC_ERROR`
//! metadata semantic).
//!
//! Supported subset: axis-aligned boxes only (no region or sphere volumes), one content per tile,
//! no metadata other than the geometric error, and no tileset JSON reader yet — the fields above are
//! the ones such a reader fills.

use super::id::{Subdivision, TileId};
use crate::math::{DVec3, Vec3};
use std::collections::HashMap;

/// How a node's children relate to it when the view asks for more detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refine {
    /// The children replace the node (terrain): while some children are missing the node is drawn
    /// with the quadrants they would cover masked.
    Replace,
    /// The children are drawn beside the node (buildings added to a ground).
    Add,
}

impl Refine {
    /// The word 3D Tiles uses.
    pub const fn word(self) -> &'static str {
        match self {
            Refine::Replace => "REPLACE",
            Refine::Add => "ADD",
        }
    }
}

/// An axis-aligned box in a layer's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: DVec3,
    pub max: DVec3,
}

impl Aabb {
    pub fn new(min: DVec3, max: DVec3) -> Aabb {
        Aabb {
            min: min.min(max),
            max: min.max(max),
        }
    }

    pub fn centre(&self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    pub fn size(&self) -> DVec3 {
        self.max - self.min
    }

    /// Half the diagonal: the radius of the sphere around the box.
    pub fn radius(&self) -> f64 {
        self.size().length() * 0.5
    }

    /// The point of the box nearest to `p`.
    pub fn nearest(&self, p: DVec3) -> DVec3 {
        p.max(self.min).min(self.max)
    }

    /// The distance from `p` to the box (0 inside).
    pub fn distance(&self, p: DVec3) -> f64 {
        (self.nearest(p) - p).length()
    }

    pub fn intersects(&self, o: &Aabb) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
            && self.min.z <= o.max.z
            && o.min.z <= self.max.z
    }

    /// Whether `p` is inside, counting the low faces and not the high ones (so that a point on a
    /// shared face belongs to one tile only), except on the root's own high faces (`closed`).
    pub fn holds(&self, p: Vec3, closed: [bool; 3]) -> bool {
        let p = p.as_dvec3();
        let axis =
            |v: f64, lo: f64, hi: f64, closed: bool| v >= lo && (v < hi || (closed && v <= hi));
        axis(p.x, self.min.x, self.max.x, closed[0])
            && axis(p.y, self.min.y, self.max.y, closed[1])
            && axis(p.z, self.min.z, self.max.z, closed[2])
    }

    /// The box grown to hold `o`.
    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: self.min.min(o.min),
            max: self.max.max(o.max),
        }
    }
}

/// A bitstream in 3D Tiles order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bits {
    bytes: Vec<u8>,
    len: usize,
}

impl Bits {
    /// `len` bits, all clear.
    pub fn zeros(len: usize) -> Bits {
        Bits {
            bytes: vec![0; len.div_ceil(8)],
            len,
        }
    }

    /// `len` bits read from `bytes`; `None` when `bytes` is too short.
    pub fn from_bytes(bytes: &[u8], len: usize) -> Option<Bits> {
        let need = len.div_ceil(8);
        (bytes.len() >= need).then(|| Bits {
            bytes: bytes[..need].to_vec(),
            len,
        })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, i: usize) -> bool {
        i < self.len && (self.bytes[i / 8] >> (i % 8)) & 1 == 1
    }

    pub fn set(&mut self, i: usize, on: bool) {
        if i >= self.len {
            return;
        }
        let bit = 1u8 << (i % 8);
        if on {
            self.bytes[i / 8] |= bit;
        } else {
            self.bytes[i / 8] &= !bit;
        }
    }

    /// Set bits.
    pub fn count(&self) -> usize {
        self.bytes.iter().map(|b| b.count_ones() as usize).sum()
    }

    /// The bitstream as stored in a subtree's buffer.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// What reading a subtree refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeError(pub String);

impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TreeError {}

/// One subtree: `subtree_levels` levels below (and including) its root, with its three
/// availability bitstreams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subtree {
    pub root: TileId,
    pub tiles: Bits,
    pub content: Bits,
    pub children: Bits,
}

/// Tiles in a subtree of `levels` levels: `(N^levels − 1) / (N − 1)`.
pub fn subtree_tiles(sub: Subdivision, levels: u8) -> usize {
    let n = sub.branching() as usize;
    (n.pow(levels as u32) - 1) / (n - 1)
}

impl Subtree {
    /// An empty subtree rooted at `root`.
    pub fn empty(root: TileId, levels: u8) -> Subtree {
        let sub = root.subdivision();
        Subtree {
            root,
            tiles: Bits::zeros(subtree_tiles(sub, levels)),
            content: Bits::zeros(subtree_tiles(sub, levels)),
            children: Bits::zeros((sub.branching() as usize).pow(levels as u32)),
        }
    }

    /// A subtree read from 3D Tiles bitstreams (each at least as long as the subtree needs).
    pub fn from_bitstreams(
        root: TileId,
        levels: u8,
        tiles: &[u8],
        content: &[u8],
        children: &[u8],
    ) -> Result<Subtree, TreeError> {
        let sub = root.subdivision();
        let n_tiles = subtree_tiles(sub, levels);
        let n_children = (sub.branching() as usize).pow(levels as u32);
        let short = |what: &str| TreeError(format!("The {what} availability is too short."));
        let s = Subtree {
            root,
            tiles: Bits::from_bytes(tiles, n_tiles).ok_or_else(|| short("tile"))?,
            content: Bits::from_bytes(content, n_tiles).ok_or_else(|| short("content"))?,
            children: Bits::from_bytes(children, n_children)
                .ok_or_else(|| short("child subtree"))?,
        };
        if !s.tiles.get(0) && (s.tiles.count() > 0 || s.children.count() > 0) {
            return Err(TreeError(
                "A subtree lists tiles below a root it does not have.".into(),
            ));
        }
        Ok(s)
    }
}

/// An implicit tiling and what is available of it.
#[derive(Clone, Debug)]
pub struct Tileset {
    pub subdivision: Subdivision,
    pub refine: Refine,
    /// The root's box in the layer's frame.
    pub bounds: Aabb,
    /// The root's geometric error, in the layer's units.
    pub geometric_error: f64,
    /// Levels per subtree.
    pub subtree_levels: u8,
    /// Levels that may be available.
    pub available_levels: u8,
    subtrees: HashMap<TileId, Subtree>,
    errors: HashMap<TileId, f32>,
    available: usize,
}

impl Tileset {
    /// A tiling with nothing available. `subtree_levels` is clamped to 1–8 (quadtree) or 1–5
    /// (octree), `available_levels` to the ids' range.
    pub fn new(
        subdivision: Subdivision,
        refine: Refine,
        bounds: Aabb,
        geometric_error: f64,
        subtree_levels: u8,
        available_levels: u8,
    ) -> Tileset {
        let most = match subdivision {
            Subdivision::Quadtree => 8,
            Subdivision::Octree => 5,
        };
        Tileset {
            subdivision,
            refine,
            bounds,
            geometric_error: geometric_error.max(0.0),
            subtree_levels: subtree_levels.clamp(1, most),
            available_levels: available_levels.clamp(1, subdivision.max_level() + 1),
            subtrees: HashMap::new(),
            errors: HashMap::new(),
            available: 0,
        }
    }

    pub fn root(&self) -> TileId {
        TileId::root(self.subdivision)
    }

    /// The subtree holding `id`, and `id`'s bit within it.
    fn place(&self, id: TileId) -> (TileId, usize) {
        let levels = self.subtree_levels;
        let base = id.level() / levels * levels;
        let root = id.ancestor_at(base).unwrap_or(id);
        let local = id.level() - base;
        let n = self.subdivision.branching() as usize;
        let dims = self.subdivision.dims();
        let morton = (id.morton() & ((1u64 << (dims * local as u32)) - 1)) as usize;
        (root, (n.pow(local as u32) - 1) / (n - 1) + morton)
    }

    /// Adds a subtree read from bitstreams (replacing one with the same root).
    pub fn insert_subtree(&mut self, s: Subtree) -> Result<(), TreeError> {
        if s.root.subdivision() != self.subdivision || s.root.level() % self.subtree_levels != 0 {
            return Err(TreeError(
                "The subtree's root is not on a subtree level of this tiling.".into(),
            ));
        }
        let expected = subtree_tiles(self.subdivision, self.subtree_levels);
        if s.tiles.len() != expected {
            return Err(TreeError(
                "The subtree's levels differ from the tiling's.".into(),
            ));
        }
        let added = s.tiles.count();
        if let Some(old) = self.subtrees.insert(s.root, s) {
            self.available -= old.tiles.count();
        }
        self.available += added;
        Ok(())
    }

    /// Makes `id` available (and its ancestors, as implicit tiling requires), with content or
    /// not, and optionally its own geometric error.
    pub fn mark(&mut self, id: TileId, content: bool, error: Option<f32>) {
        if id.subdivision() != self.subdivision || id.level() >= self.available_levels {
            return;
        }
        if let Some(e) = error {
            self.errors.insert(id, e.max(0.0));
        }
        let mut cur = Some(id);
        let mut first = true;
        while let Some(t) = cur {
            let (root, bit) = self.place(t);
            let levels = self.subtree_levels;
            let s = self
                .subtrees
                .entry(root)
                .or_insert_with(|| Subtree::empty(root, levels));
            let was = s.tiles.get(bit);
            if !was {
                s.tiles.set(bit, true);
                self.available += 1;
            }
            if first && content {
                s.content.set(bit, true);
            }
            first = false;
            if was && t != id {
                break;
            }
            // A subtree's root: mark it among its parent subtree's children.
            if t == root
                && let Some(parent) = t.parent()
            {
                let (proot, _) = self.place(parent);
                let n = self.subdivision.branching() as usize;
                let dims = self.subdivision.dims();
                let depth = t.level() - proot.level();
                let bit = (t.morton() & ((1u64 << (dims * depth as u32)) - 1)) as usize;
                let levels = self.subtree_levels;
                let ps = self
                    .subtrees
                    .entry(proot)
                    .or_insert_with(|| Subtree::empty(proot, levels));
                debug_assert!(bit < n.pow(levels as u32));
                ps.children.set(bit, true);
            }
            cur = t.parent();
        }
    }

    /// Stores a node's own geometric error (after a source change re-measured it).
    pub fn set_error(&mut self, id: TileId, error: f32) {
        self.errors.insert(id, error.max(0.0));
    }

    pub fn available(&self, id: TileId) -> bool {
        if id.subdivision() != self.subdivision || id.level() >= self.available_levels {
            return false;
        }
        let (root, bit) = self.place(id);
        self.subtrees.get(&root).is_some_and(|s| s.tiles.get(bit))
    }

    pub fn has_content(&self, id: TileId) -> bool {
        if !self.available(id) {
            return false;
        }
        let (root, bit) = self.place(id);
        self.subtrees.get(&root).is_some_and(|s| s.content.get(bit))
    }

    /// Available tiles.
    pub fn count(&self) -> usize {
        self.available
    }

    /// The subtrees, by root.
    pub fn subtrees(&self) -> impl Iterator<Item = &Subtree> {
        self.subtrees.values()
    }

    /// A node's geometric error: its own, or the root's halved at each level.
    pub fn geometric_error(&self, id: TileId) -> f64 {
        match self.errors.get(&id) {
            Some(&e) => e as f64,
            None => self.geometric_error / (1u64 << id.level().min(62)) as f64,
        }
    }

    /// A node's box: the root's divided along x and y (quadtree) or x, y and z (octree).
    pub fn bounds_of(&self, id: TileId) -> Aabb {
        let side = (1u64 << id.level()) as f64;
        let c = id.coords();
        let size = self.bounds.size();
        let lo = |axis: usize, i: u32| match axis {
            0 => self.bounds.min.x + size.x * i as f64 / side,
            1 => self.bounds.min.y + size.y * i as f64 / side,
            _ => self.bounds.min.z + size.z * i as f64 / side,
        };
        let (z0, z1) = match self.subdivision {
            Subdivision::Quadtree => (self.bounds.min.z, self.bounds.max.z),
            Subdivision::Octree => (lo(2, c[2]), lo(2, c[2] + 1)),
        };
        Aabb {
            min: DVec3::new(lo(0, c[0]), lo(1, c[1]), z0),
            max: DVec3::new(lo(0, c[0] + 1), lo(1, c[1] + 1), z1),
        }
    }

    /// Which of a node's faces are the root's own high faces (points on them belong to the node).
    pub fn closed_faces(&self, id: TileId) -> [bool; 3] {
        let last = (1u64 << id.level()) - 1;
        let c = id.coords();
        [
            c[0] as u64 == last,
            c[1] as u64 == last,
            self.subdivision == Subdivision::Quadtree || c[2] as u64 == last,
        ]
    }

    /// A node's available children, in Morton order.
    pub fn available_children(&self, id: TileId) -> impl Iterator<Item = TileId> + '_ {
        id.children().filter(move |c| self.available(*c))
    }

    /// Whether a node has an available child.
    pub fn has_children(&self, id: TileId) -> bool {
        self.available_children(id).next().is_some()
    }

    /// The available tiles whose boxes meet `b`, coarsest first.
    pub fn touching(&self, b: &Aabb) -> Vec<TileId> {
        let mut out = Vec::new();
        let mut stack = vec![self.root()];
        while let Some(t) = stack.pop() {
            if !self.available(t) || !self.bounds_of(t).intersects(b) {
                continue;
            }
            out.push(t);
            stack.extend(t.children());
        }
        out.sort_by_key(|t| (t.level(), t.morton()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(sub: Subdivision, refine: Refine) -> Tileset {
        Tileset::new(
            sub,
            refine,
            Aabb::new(DVec3::ZERO, DVec3::new(64.0, 64.0, 64.0)),
            16.0,
            2,
            6,
        )
    }

    #[test]
    fn marking_a_deep_tile_makes_its_ancestors_and_their_subtrees_available() {
        let mut t = unit(Subdivision::Quadtree, Refine::Replace);
        let deep = TileId::from_coords(Subdivision::Quadtree, 4, [9, 3, 0]).unwrap();
        t.mark(deep, true, None);
        assert_eq!(t.count(), 5);
        for level in 0..=4 {
            assert!(t.available(deep.ancestor_at(level).unwrap()));
        }
        assert!(t.has_content(deep));
        assert!(!t.has_content(deep.parent().unwrap()));
        assert!(
            !t.available(
                deep.parent()
                    .unwrap()
                    .child((deep.child_index() + 1) % 4)
                    .unwrap()
            )
        );
        // Level 4 begins its own subtree (two levels each): its root is listed as a child subtree
        // of the level-2 subtree.
        let s2 = t.subtrees().find(|s| s.root.level() == 2).unwrap();
        assert_eq!(s2.children.count(), 1);
        assert_eq!(t.subtrees().count(), 3);
    }

    #[test]
    fn geometric_error_halves_per_level_unless_a_node_has_its_own() {
        let mut t = unit(Subdivision::Octree, Refine::Add);
        let a = TileId::from_coords(Subdivision::Octree, 3, [1, 2, 3]).unwrap();
        assert_eq!(t.geometric_error(t.root()), 16.0);
        assert_eq!(t.geometric_error(a), 2.0);
        t.mark(a, true, Some(0.5));
        assert_eq!(t.geometric_error(a), 0.5);
        let b = t.bounds_of(a);
        assert_eq!(b.min, DVec3::new(8.0, 16.0, 24.0));
        assert_eq!(b.max, DVec3::new(16.0, 24.0, 32.0));
    }

    #[test]
    fn subtrees_read_from_bitstreams_answer_availability() {
        let sub = Subdivision::Quadtree;
        // Two levels: the root and its four children; children 0 and 3 available, child 3 with
        // content, no child subtrees.
        let tiles = [0b0001_0011u8];
        let content = [0b0001_0001u8];
        let children = [0u8; 2];
        let s =
            Subtree::from_bitstreams(TileId::root(sub), 2, &tiles, &content, &children).unwrap();
        let mut t = unit(sub, Refine::Replace);
        t.insert_subtree(s).unwrap();
        let root = t.root();
        assert!(t.available(root.child(0).unwrap()));
        assert!(!t.available(root.child(1).unwrap()));
        assert!(t.available(root.child(3).unwrap()));
        assert!(t.has_content(root.child(3).unwrap()));
        assert!(!t.has_content(root.child(0).unwrap()));
        assert_eq!(t.available_children(root).count(), 2);
        assert!(Subtree::from_bitstreams(root, 2, &[], &content, &children).is_err());
        assert!(Subtree::from_bitstreams(root, 2, &[0b10], &content, &children).is_err());
    }

    #[test]
    fn a_point_on_a_shared_face_belongs_to_one_tile() {
        let t = unit(Subdivision::Quadtree, Refine::Replace);
        let p = Vec3::new(32.0, 10.0, 5.0);
        let owners: Vec<TileId> = t
            .root()
            .children()
            .filter(|c| t.bounds_of(*c).holds(p, t.closed_faces(*c)))
            .collect();
        assert_eq!(owners.len(), 1);
        let edge = Vec3::new(64.0, 64.0, 64.0);
        let owners = t
            .root()
            .children()
            .filter(|c| t.bounds_of(*c).holds(edge, t.closed_faces(*c)))
            .count();
        assert_eq!(owners, 1);
    }
}
