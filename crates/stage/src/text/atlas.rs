//! Shelf packing of glyph images into atlas pages (design: `02c` §7.1 "atlas pages: R8,
//! 2048 × 2048, shelf-packed per RasterSet").
//!
//! A shelf is a horizontal strip of one page with a fixed height; images are placed left to
//! right. Shelves belong to a raster set, so that dropping a set frees whole shelves. Shelf
//! heights are rounded up to a multiple of four pixels, which lets glyphs of nearly equal
//! height share a shelf.
//!
//! A freed shelf is taken by any set whose glyphs fit its height, at the height they need (the
//! rest of it stays free); free shelves that touch on a page become one, and a free shelf at the
//! top of a page's filled part gives its rows back to the page (render's DR-64: evicted sets'
//! room serves the sizes that come after, whatever their height).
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
    /// Texels handed out on it.
    used: u32,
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
        ShelfPacker {
            size,
            page_fill: vec![0; pages as usize],
            shelves: Vec::new(),
            used_texels: 0,
        }
    }

    pub fn pages(&self) -> u32 {
        self.page_fill.len() as u32
    }

    pub fn add_page(&mut self) {
        self.page_fill.push(0);
    }

    /// Texels held by live shelves' images now.
    pub fn used_texels(&self) -> u64 {
        self.used_texels
    }

    /// Rows of every page held by shelves, live or free, and by nothing (for reports): the
    /// texels a new set could take without an eviction are the free shelves' and the unfilled
    /// rows'.
    pub fn free_texels(&self) -> u64 {
        let unfilled: u64 = self
            .page_fill
            .iter()
            .map(|&f| u64::from(self.size - f) * u64::from(self.size))
            .sum();
        let free_shelves: u64 = self
            .shelves
            .iter()
            .filter(|s| !s.live)
            .map(|s| u64::from(s.height) * u64::from(self.size))
            .sum();
        unfilled + free_shelves
    }

    /// Reserves a `w × h` cell for raster set `owner`.
    pub fn alloc(&mut self, owner: u32, w: u32, h: u32) -> Place {
        if w == 0 || h == 0 {
            return Place::At {
                page: 0,
                x: 0,
                y: 0,
            };
        }
        if w > self.size || h > self.size {
            return Place::TooLarge;
        }
        let height = h.div_ceil(4) * 4;
        let texels = w * h;
        if let Some(s) = self
            .shelves
            .iter_mut()
            .find(|s| s.live && s.owner == owner && s.height == height && s.x + w <= self.size)
        {
            let at = Place::At {
                page: s.page,
                x: s.x,
                y: s.y,
            };
            s.x += w;
            s.used += texels;
            self.used_texels += u64::from(texels);
            return at;
        }
        if let Some(i) = self
            .shelves
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.live && s.height >= height)
            .min_by_key(|(_, s)| s.height)
            .map(|(i, _)| i)
        {
            let s = self.shelves[i];
            if s.height > height {
                self.shelves.push(Shelf {
                    page: s.page,
                    y: s.y + height,
                    height: s.height - height,
                    x: 0,
                    owner: 0,
                    live: false,
                    used: 0,
                });
            }
            self.shelves[i] = Shelf {
                page: s.page,
                y: s.y,
                height,
                x: w,
                owner,
                live: true,
                used: texels,
            };
            self.used_texels += u64::from(texels);
            return Place::At {
                page: s.page,
                x: 0,
                y: s.y,
            };
        }
        for (page, fill) in self.page_fill.iter_mut().enumerate() {
            if *fill + height <= self.size {
                let y = *fill;
                *fill += height;
                self.shelves.push(Shelf {
                    page: page as u32,
                    y,
                    height,
                    x: w,
                    owner,
                    live: true,
                    used: texels,
                });
                self.used_texels += u64::from(texels);
                return Place::At {
                    page: page as u32,
                    x: 0,
                    y,
                };
            }
        }
        Place::NeedPage
    }

    /// Frees every shelf of a raster set. Its rows become free for any set: free shelves that
    /// touch on a page are merged, and one at the top of a page's filled part returns to it.
    pub fn free_owner(&mut self, owner: u32) {
        let mut any = false;
        for s in &mut self.shelves {
            if s.live && s.owner == owner {
                s.live = false;
                s.x = 0;
                self.used_texels -= u64::from(s.used);
                s.used = 0;
                any = true;
            }
        }
        if any {
            self.coalesce();
        }
    }

    /// Merges free shelves that touch on a page, and gives a page's topmost free shelf back to
    /// its unfilled part. O(shelves log shelves), only when a set is freed.
    fn coalesce(&mut self) {
        self.shelves.sort_unstable_by_key(|s| (s.page, s.y));
        let mut out: Vec<Shelf> = Vec::with_capacity(self.shelves.len());
        for s in self.shelves.drain(..) {
            if let Some(last) = out.last_mut()
                && !last.live
                && !s.live
                && last.page == s.page
                && last.y + last.height == s.y
            {
                last.height += s.height;
                continue;
            }
            out.push(s);
        }
        let mut i = out.len();
        while i > 0 {
            i -= 1;
            let s = out[i];
            if !s.live && s.y + s.height == self.page_fill[s.page as usize] {
                self.page_fill[s.page as usize] = s.y;
                out.remove(i);
            }
        }
        self.shelves = out;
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
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };
        loop {
            let (w, h) = (3 + next() % 14, 5 + next() % 12);
            match p.alloc(next() % 3, w, h) {
                Place::At { page, x, y } => {
                    assert!(x + w <= 256 && y + h <= 256);
                    for &(pg, cx, cy, cw, ch) in &cells {
                        let apart = pg != page
                            || cx + cw <= x
                            || x + w <= cx
                            || cy + ch <= y
                            || y + h <= cy;
                        assert!(apart, "({x},{y},{w},{h}) overlaps ({cx},{cy},{cw},{ch})");
                    }
                    cells.push((page, x, y, w, h));
                }
                Place::NeedPage => break,
                Place::TooLarge => unreachable!(),
            }
        }
        assert!(
            cells.len() > 100,
            "a 256² page holds a few hundred small glyphs: {}",
            cells.len()
        );
    }

    #[test]
    fn shelves_are_per_set_and_per_height() {
        let mut p = ShelfPacker::new(128, 1);
        assert_eq!(at(p.alloc(0, 10, 10)), (0, 0, 0));
        assert_eq!(at(p.alloc(0, 10, 11)), (0, 10, 0));
        assert_eq!(at(p.alloc(1, 10, 10)), (0, 0, 12));
        assert_eq!(at(p.alloc(0, 10, 20)), (0, 0, 24));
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
        p.free_owner(0);
        assert_eq!(at(p.alloc(7, 8, 16)), (0, 0, 0));
        assert_eq!(p.alloc(0, 64, 4), Place::TooLarge);
    }

    #[test]
    fn a_freed_shelf_serves_a_shorter_height_and_keeps_the_rest_free() {
        let mut p = ShelfPacker::new(64, 1);
        assert_eq!(at(p.alloc(0, 10, 32)), (0, 0, 0));
        assert_eq!(at(p.alloc(1, 10, 8)), (0, 0, 32));
        p.free_owner(0);
        assert_eq!(at(p.alloc(2, 10, 12)), (0, 0, 0));
        assert_eq!(at(p.alloc(3, 10, 20)), (0, 0, 12));
        assert_eq!(p.used_texels(), (10 * 8 + 10 * 12 + 10 * 20) as u64);
    }

    #[test]
    fn freed_neighbours_merge_and_the_top_returns_to_the_page() {
        let mut p = ShelfPacker::new(64, 1);
        at(p.alloc(0, 10, 16));
        at(p.alloc(1, 10, 16));
        at(p.alloc(2, 10, 16));
        p.free_owner(0);
        p.free_owner(1);
        assert_eq!(at(p.alloc(3, 10, 28)), (0, 0, 0));
        p.free_owner(2);
        assert_eq!(at(p.alloc(4, 10, 32)), (0, 0, 28));
        assert_eq!(p.free_texels(), 4 * 64, "the 4 rows past 60, nothing else");
        assert_eq!(p.used_texels(), (10 * 28 + 10 * 32) as u64);
    }

    #[test]
    fn evicting_and_refilling_many_times_never_loses_room() {
        let mut p = ShelfPacker::new(256, 1);
        let mut live: Vec<u32> = Vec::new();
        for owner in 0..400u32 {
            let h = 6 + (owner * 7) % 37;
            loop {
                match p.alloc(owner, 200, h) {
                    Place::At { .. } => break,
                    Place::NeedPage => {
                        let oldest = live.remove(0);
                        p.free_owner(oldest);
                    }
                    Place::TooLarge => unreachable!(),
                }
            }
            live.push(owner);
        }
        assert_eq!(p.pages(), 1);
        assert!(
            live.len() >= 4,
            "several sets share the page: {}",
            live.len()
        );
    }
}
