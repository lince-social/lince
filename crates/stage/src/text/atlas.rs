//! Shelf packing of glyph images into atlas pages (design: `02c` §7.1 "atlas pages: R8,
//! 2048 × 2048, shelf-packed per RasterSet").
//!
//! A shelf is a horizontal strip of one page with a fixed height; images are placed left to
//! right. Shelves belong to a raster set, so that dropping a set frees whole shelves. Shelf
//! heights are rounded up to a multiple of four pixels, which lets glyphs of nearly equal
//! height share a shelf.
//!
//! Pure bookkeeping: no GPU access here. The Stage records the copies.

/// Result of asking for room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Top-left corner of the reserved cell.
    At { page: u32, x: u32, y: u32 },
    /// No room in the existing pages: add a page (if the budget allows) and retry.
    NeedPage,
    /// The image can never fit a page.
    TooLarge,
}

#[derive(Clone, Copy, Debug)]
struct Shelf {
    page: u32,
    y: u32,
    height: u32,
    /// Next free x.
    x: u32,
    owner: u32,
    live: bool,
}

/// Shelf allocator over a growing set of square pages.
#[derive(Clone, Debug)]
pub struct ShelfPacker {
    size: u32,
    /// Next free y per page.
    page_fill: Vec<u32>,
    shelves: Vec<Shelf>,
    /// Texels handed out (for reports).
    used_texels: u64,
}

impl ShelfPacker {
    pub fn new(size: u32, pages: u32) -> Self {
        ShelfPacker { size, page_fill: vec![0; pages as usize], shelves: Vec::new(), used_texels: 0 }
    }

    pub fn pages(&self) -> u32 {
        self.page_fill.len() as u32
    }

    pub fn add_page(&mut self) {
        self.page_fill.push(0);
    }

    pub fn used_texels(&self) -> u64 {
        self.used_texels
    }

    /// Reserves a `w × h` cell for raster set `owner`.
    pub fn alloc(&mut self, owner: u32, w: u32, h: u32) -> Place {
        if w == 0 || h == 0 {
            return Place::At { page: 0, x: 0, y: 0 };
        }
        if w > self.size || h > self.size {
            return Place::TooLarge;
        }
        let height = h.div_ceil(4) * 4;
        // A shelf of this set with the right height and room left.
        if let Some(s) = self.shelves.iter_mut().find(|s| s.live && s.owner == owner && s.height == height && s.x + w <= self.size) {
            let at = Place::At { page: s.page, x: s.x, y: s.y };
            s.x += w;
            self.used_texels += (w * h) as u64;
            return at;
        }
        // A freed shelf of the same height can be taken over.
        if let Some(s) = self.shelves.iter_mut().find(|s| !s.live && s.height == height) {
            s.live = true;
            s.owner = owner;
            s.x = w;
            self.used_texels += (w * h) as u64;
            return Place::At { page: s.page, x: 0, y: s.y };
        }
        // A new shelf on the first page with vertical room.
        for (page, fill) in self.page_fill.iter_mut().enumerate() {
            if *fill + height <= self.size {
                let y = *fill;
                *fill += height;
                self.shelves.push(Shelf { page: page as u32, y, height, x: w, owner, live: true });
                self.used_texels += (w * h) as u64;
                return Place::At { page: page as u32, x: 0, y };
            }
        }
        Place::NeedPage
    }

    /// Frees every shelf of a raster set. The shelves become reusable by any set.
    pub fn free_owner(&mut self, owner: u32) {
        for s in &mut self.shelves {
            if s.live && s.owner == owner {
                s.live = false;
                s.x = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(p: Place) -> (u32, u32, u32) {
        match p {
            Place::At { page, x, y } => (page, x, y),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cells_never_overlap() {
        let mut p = ShelfPacker::new(256, 1);
        let mut cells: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
        let mut state = 12345u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };
        loop {
            let (w, h) = (3 + next() % 14, 5 + next() % 12);
            match p.alloc(next() % 3, w, h) {
                Place::At { page, x, y } => {
                    assert!(x + w <= 256 && y + h <= 256);
                    for &(pg, cx, cy, cw, ch) in &cells {
                        let apart = pg != page || cx + cw <= x || x + w <= cx || cy + ch <= y || y + h <= cy;
                        assert!(apart, "({x},{y},{w},{h}) overlaps ({cx},{cy},{cw},{ch})");
                    }
                    cells.push((page, x, y, w, h));
                }
                Place::NeedPage => break,
                Place::TooLarge => unreachable!(),
            }
        }
        assert!(cells.len() > 100, "a 256² page holds a few hundred small glyphs: {}", cells.len());
    }

    #[test]
    fn shelves_are_per_set_and_per_height() {
        let mut p = ShelfPacker::new(128, 1);
        assert_eq!(at(p.alloc(0, 10, 10)), (0, 0, 0)); // shelf of height 12 for set 0
        assert_eq!(at(p.alloc(0, 10, 11)), (0, 10, 0)); // same height bucket: same shelf
        assert_eq!(at(p.alloc(1, 10, 10)), (0, 0, 12)); // another set: its own shelf
        assert_eq!(at(p.alloc(0, 10, 20)), (0, 0, 24)); // another height: a new shelf
        assert_eq!(at(p.alloc(0, 10, 12)), (0, 20, 0));
    }

    #[test]
    fn a_full_page_asks_for_another_and_freed_shelves_are_reused() {
        let mut p = ShelfPacker::new(32, 1);
        assert_eq!(at(p.alloc(0, 32, 16)), (0, 0, 0));
        assert_eq!(at(p.alloc(0, 32, 16)), (0, 0, 16));
        assert_eq!(p.alloc(0, 8, 16), Place::NeedPage);
        p.add_page();
        assert_eq!(at(p.alloc(0, 8, 16)), (1, 0, 0));
        // Set 0 is dropped: set 7 takes over one of its shelves.
        p.free_owner(0);
        assert_eq!(at(p.alloc(7, 8, 16)), (0, 0, 0));
        assert_eq!(p.alloc(0, 64, 4), Place::TooLarge);
    }
}
