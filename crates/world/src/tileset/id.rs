#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Subdivision {
    Quadtree,
    Octree,
}

impl Subdivision {
    pub const fn dims(self) -> u32 {
        match self {
            Subdivision::Quadtree => 2,
            Subdivision::Octree => 3,
        }
    }

    pub const fn branching(self) -> u32 {
        1 << self.dims()
    }

    pub const fn max_level(self) -> u8 {
        match self {
            Subdivision::Quadtree => 29,
            Subdivision::Octree => 19,
        }
    }

    pub const fn scheme(self) -> &'static str {
        match self {
            Subdivision::Quadtree => "QUADTREE",
            Subdivision::Octree => "OCTREE",
        }
    }
}

const OCTREE_BIT: u64 = 1 << 63;
const LEVEL_SHIFT: u32 = 58;
const MORTON_MASK: u64 = (1 << LEVEL_SHIFT) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId(u64);

impl TileId {
    pub const fn root(sub: Subdivision) -> TileId {
        match sub {
            Subdivision::Quadtree => TileId(0),
            Subdivision::Octree => TileId(OCTREE_BIT),
        }
    }

    pub fn new(sub: Subdivision, level: u8, morton: u64) -> Option<TileId> {
        if level > sub.max_level() || morton >> (sub.dims() * level as u32) != 0 {
            return None;
        }
        let flag = match sub {
            Subdivision::Quadtree => 0,
            Subdivision::Octree => OCTREE_BIT,
        };
        Some(TileId(flag | ((level as u64) << LEVEL_SHIFT) | morton))
    }

    pub fn from_coords(sub: Subdivision, level: u8, c: [u32; 3]) -> Option<TileId> {
        if level > sub.max_level() {
            return None;
        }
        let side = 1u64 << level;
        let n = sub.dims() as usize;
        if c[..n].iter().any(|&v| v as u64 >= side) {
            return None;
        }
        let mut morton = 0u64;
        for bit in 0..level as u32 {
            for (axis, &v) in c[..n].iter().enumerate() {
                morton |= (((v >> bit) & 1) as u64) << (bit * n as u32 + axis as u32);
            }
        }
        TileId::new(sub, level, morton)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub fn from_bits(bits: u64) -> Option<TileId> {
        let sub = if bits & OCTREE_BIT != 0 {
            Subdivision::Octree
        } else {
            Subdivision::Quadtree
        };
        TileId::new(sub, ((bits >> LEVEL_SHIFT) & 31) as u8, bits & MORTON_MASK)
    }

    pub const fn subdivision(self) -> Subdivision {
        if self.0 & OCTREE_BIT != 0 {
            Subdivision::Octree
        } else {
            Subdivision::Quadtree
        }
    }

    pub const fn level(self) -> u8 {
        ((self.0 >> LEVEL_SHIFT) & 31) as u8
    }

    pub const fn morton(self) -> u64 {
        self.0 & MORTON_MASK
    }

    pub fn coords(self) -> [u32; 3] {
        let n = self.subdivision().dims();
        let m = self.morton();
        let mut c = [0u32; 3];
        for bit in 0..self.level() as u32 {
            for (axis, v) in c.iter_mut().enumerate().take(n as usize) {
                *v |= (((m >> (bit * n + axis as u32)) & 1) as u32) << bit;
            }
        }
        c
    }

    pub fn parent(self) -> Option<TileId> {
        let level = self.level();
        if level == 0 {
            return None;
        }
        let sub = self.subdivision();
        TileId::new(sub, level - 1, self.morton() >> sub.dims())
    }

    pub fn child_index(self) -> u32 {
        if self.level() == 0 {
            return 0;
        }
        (self.morton() & (self.subdivision().branching() as u64 - 1)) as u32
    }

    pub fn child(self, i: u32) -> Option<TileId> {
        let sub = self.subdivision();
        if i >= sub.branching() {
            return None;
        }
        TileId::new(
            sub,
            self.level().checked_add(1)?,
            (self.morton() << sub.dims()) | i as u64,
        )
    }

    pub fn children(self) -> impl Iterator<Item = TileId> {
        (0..self.subdivision().branching()).filter_map(move |i| self.child(i))
    }

    pub fn ancestor_at(self, level: u8) -> Option<TileId> {
        let own = self.level();
        if level > own {
            return None;
        }
        let sub = self.subdivision();
        TileId::new(
            sub,
            level,
            self.morton() >> (sub.dims() * (own - level) as u32),
        )
    }

    pub fn contains(self, other: TileId) -> bool {
        self.subdivision() == other.subdivision() && other.ancestor_at(self.level()) == Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_coordinates_words_and_parents() {
        for sub in [Subdivision::Quadtree, Subdivision::Octree] {
            let id = TileId::from_coords(sub, 5, [7, 19, 30]).unwrap();
            let c = id.coords();
            assert_eq!(c[0], 7);
            assert_eq!(c[1], 19);
            if sub == Subdivision::Octree {
                assert_eq!(c[2], 30);
            } else {
                assert_eq!(c[2], 0);
            }
            assert_eq!(TileId::from_bits(id.bits()), Some(id));
            assert_eq!(id.subdivision(), sub);
            let parent = id.parent().unwrap();
            assert_eq!(parent.level(), 4);
            assert_eq!(parent.child(id.child_index()), Some(id));
            assert!(parent.contains(id));
            assert!(TileId::root(sub).contains(id));
            assert!(!id.contains(parent));
            assert_eq!(id.ancestor_at(0), Some(TileId::root(sub)));
            assert_eq!(id.children().count() as u32, sub.branching());
            for child in id.children() {
                assert_eq!(child.parent(), Some(id));
            }
        }
    }

    #[test]
    fn morton_order_puts_x_in_the_lowest_bit() {
        let q = Subdivision::Quadtree;
        assert_eq!(TileId::from_coords(q, 1, [1, 0, 0]).unwrap().morton(), 1);
        assert_eq!(TileId::from_coords(q, 1, [0, 1, 0]).unwrap().morton(), 2);
        let o = Subdivision::Octree;
        assert_eq!(TileId::from_coords(o, 1, [0, 0, 1]).unwrap().morton(), 4);
        assert!(TileId::new(q, 1, 4).is_none());
        assert!(TileId::new(q, 30, 0).is_none());
        assert!(TileId::new(o, 19, (1 << 57) - 1).is_some());
        assert!(TileId::from_coords(q, 2, [4, 0, 0]).is_none());
    }
}
