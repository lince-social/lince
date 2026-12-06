//! Which decoded products a view keeps (R0490, R0491, R0502, R0504): products of tiles drawn, of
//! their ancestors (so a parent is ready the moment the view backs away) and of pinned tiles (the
//! covering roots) stay; a product unused for `grace_frames` becomes obsolete and is released.
//! A result made from an older revision than its tile's current one is stale and never
//! published; a resident product of an older revision stays drawable while its replacement is
//! made, so an edit never leaves a hole.

use super::id::TileId;
use super::payload::Product;
use super::select::Selection;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// One kept product.
#[derive(Clone, Debug)]
pub struct Resident {
    pub product: Arc<Product>,
    /// The frame it was last drawn (or an ancestor of a drawn tile).
    pub last_used: u64,
}

/// What [`Products::insert`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inserted {
    Added,
    /// A product of an older revision was replaced.
    Replaced,
    /// The result was older than its tile's current revision: dropped.
    Stale,
    /// Over the byte capacity with nothing obsolete to release: dropped.
    Full,
}

/// Counters since the products were made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResidencyStats {
    pub added: u64,
    pub replaced: u64,
    pub released: u64,
    pub stale_dropped: u64,
    pub full_dropped: u64,
    pub peak_bytes: usize,
    pub peak_count: usize,
}

/// A view's kept products, within a fixed byte capacity.
#[derive(Clone, Debug)]
pub struct Products {
    resident: HashMap<TileId, Resident>,
    pinned: HashSet<TileId>,
    /// Frames a product may go unused before it is obsolete.
    pub grace_frames: u64,
    /// The capacity in decoded bytes.
    pub capacity: usize,
    bytes: usize,
    pub stats: ResidencyStats,
}

impl Products {
    pub fn new(grace_frames: u64, capacity: usize) -> Products {
        Products {
            resident: HashMap::new(),
            pinned: HashSet::new(),
            grace_frames,
            capacity,
            bytes: 0,
            stats: ResidencyStats::default(),
        }
    }

    /// Keeps `tile` whatever the view does (a covering root).
    pub fn pin(&mut self, tile: TileId) {
        self.pinned.insert(tile);
    }

    pub fn usable(&self, tile: TileId) -> bool {
        self.resident.contains_key(&tile)
    }

    pub fn get(&self, tile: TileId) -> Option<&Resident> {
        self.resident.get(&tile)
    }

    /// The revision of the kept product of `tile`.
    pub fn revision(&self, tile: TileId) -> Option<u64> {
        self.resident.get(&tile).map(|r| r.product.revision)
    }

    pub fn len(&self) -> usize {
        self.resident.len()
    }

    pub fn is_empty(&self) -> bool {
        self.resident.is_empty()
    }

    /// Decoded bytes kept.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The kept tiles.
    pub fn tiles(&self) -> impl Iterator<Item = TileId> + '_ {
        self.resident.keys().copied()
    }

    /// Kept tiles per level, from level 0.
    pub fn by_level(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for t in self.resident.keys() {
            let l = t.level() as usize;
            if out.len() <= l {
                out.resize(l + 1, 0);
            }
            out[l] += 1;
        }
        out
    }

    /// Marks what `sel` draws or keeps, and their ancestors, as used at `frame`.
    pub fn touch(&mut self, sel: &Selection, frame: u64) {
        let used = sel
            .draws
            .iter()
            .map(|d| d.tile)
            .chain(sel.keeps.iter().copied());
        for tile in used {
            let mut t = Some(tile);
            while let Some(id) = t {
                if let Some(r) = self.resident.get_mut(&id) {
                    if r.last_used == frame && id != tile {
                        break;
                    }
                    r.last_used = frame;
                }
                t = id.parent();
            }
        }
    }

    /// Keeps a finished product; `current` says whether its revision is still its tile's.
    pub fn insert(&mut self, product: Arc<Product>, current: bool, frame: u64) -> Inserted {
        if !current {
            self.stats.stale_dropped += 1;
            return Inserted::Stale;
        }
        let tile = product.tile;
        let add = product.decoded_bytes();
        let held = |p: &Products| {
            p.resident
                .get(&tile)
                .map_or(0, |r| r.product.decoded_bytes())
        };
        if self.bytes - held(self) + add > self.capacity {
            self.release_unused(frame);
            if self.bytes - held(self) + add > self.capacity {
                self.stats.full_dropped += 1;
                return Inserted::Full;
            }
        }
        let replaced = self.resident.insert(
            tile,
            Resident {
                product,
                last_used: frame,
            },
        );
        if let Some(r) = &replaced {
            self.bytes -= r.product.decoded_bytes();
        }
        self.bytes += add;
        self.stats.peak_bytes = self.stats.peak_bytes.max(self.bytes);
        self.stats.peak_count = self.stats.peak_count.max(self.resident.len());
        if replaced.is_some() {
            self.stats.replaced += 1;
            Inserted::Replaced
        } else {
            self.stats.added += 1;
            Inserted::Added
        }
    }

    /// Releases the products unused for more than `grace_frames` (pinned ones stay). Which.
    pub fn release_unused(&mut self, frame: u64) -> Vec<TileId> {
        let grace = self.grace_frames;
        let gone: Vec<TileId> = self
            .resident
            .iter()
            .filter(|(t, r)| !self.pinned.contains(t) && r.last_used + grace < frame)
            .map(|(t, _)| *t)
            .collect();
        for t in &gone {
            if let Some(r) = self.resident.remove(t) {
                self.bytes -= r.product.decoded_bytes();
                self.stats.released += 1;
            }
        }
        gone
    }

    /// Releases everything (the view closed).
    pub fn clear(&mut self) -> usize {
        let n = self.resident.len();
        self.stats.released += n as u64;
        self.resident.clear();
        self.bytes = 0;
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{DVec3, Vec3};
    use crate::tileset::id::Subdivision;
    use crate::tileset::payload::QuantBox;
    use crate::tileset::select::Draw;

    fn product(tile: TileId, revision: u64) -> Arc<Product> {
        Arc::new(Product {
            layer: 0,
            tile,
            revision,
            bounds: QuantBox {
                origin: DVec3::ZERO,
                extent: Vec3::splat(1.0),
            },
            uv_box: [0.0, 0.0, 1.0, 1.0],
            vertices: vec![Default::default(); 10],
            indices: vec![0; 30],
            parts: Vec::new(),
            error: 0.0,
            textures: Vec::new(),
        })
    }

    #[test]
    fn unused_products_become_obsolete_after_the_grace_but_pinned_and_ancestors_stay() {
        let q = Subdivision::Quadtree;
        let root = TileId::root(q);
        let child = root.child(2).unwrap();
        let grandchild = child.child(1).unwrap();
        let other = root.child(0).unwrap();
        let mut p = Products::new(3, 1 << 20);
        p.pin(root);
        for t in [root, child, grandchild, other] {
            assert_eq!(p.insert(product(t, 1), true, 0), Inserted::Added);
        }
        let sel = Selection {
            draws: vec![Draw {
                tile: grandchild,
                mask: 0,
            }],
            ..Selection::default()
        };
        for frame in 1..=10 {
            p.touch(&sel, frame);
            p.release_unused(frame);
        }
        assert!(p.usable(root) && p.usable(child) && p.usable(grandchild));
        assert!(!p.usable(other));
        assert_eq!(p.by_level(), vec![1, 1, 1]);
        // A kept tile (refined, its children all outside the view) stays like a drawn one.
        assert_eq!(p.insert(product(other, 1), true, 10), Inserted::Added);
        let kept = Selection {
            keeps: vec![other],
            ..Selection::default()
        };
        for frame in 11..=20 {
            p.touch(&kept, frame);
            p.release_unused(frame);
        }
        assert!(p.usable(other) && p.usable(root));
        assert!(!p.usable(child) && !p.usable(grandchild));
        assert_eq!(p.insert(product(child, 1), true, 20), Inserted::Added);
        // Stale results never publish; a newer revision replaces an older one.
        assert_eq!(p.insert(product(child, 0), false, 21), Inserted::Stale);
        assert_eq!(p.insert(product(child, 2), true, 21), Inserted::Replaced);
        assert_eq!(p.revision(child), Some(2));
        assert_eq!(p.stats.stale_dropped, 1);
    }

    #[test]
    fn the_capacity_is_kept_by_releasing_obsolete_products_first() {
        let q = Subdivision::Quadtree;
        let each = product(TileId::root(q), 1).decoded_bytes();
        let mut p = Products::new(0, each * 2);
        let a = TileId::root(q).child(0).unwrap();
        let b = TileId::root(q).child(1).unwrap();
        let c = TileId::root(q).child(2).unwrap();
        assert_eq!(p.insert(product(a, 1), true, 0), Inserted::Added);
        assert_eq!(p.insert(product(b, 1), true, 0), Inserted::Added);
        assert_eq!(p.insert(product(c, 1), true, 0), Inserted::Full);
        // Two frames later both are obsolete: room is made.
        assert_eq!(p.insert(product(c, 1), true, 2), Inserted::Added);
        assert!(p.bytes() <= each * 2);
    }
}
