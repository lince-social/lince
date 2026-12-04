//! Dormant cards' titles, shaped on the raster worker (render's dormant-titles design, its first
//! piece; shell's DS-59 source, `Placements::summary_title`). The Stage never shapes: a title it
//! draws itself is shaped where the fonts are, once per (title, face, size), and kept in a bounded
//! cache of shaped titles, the least recently used going first.

use super::font::{FaceId, FontDb};
use super::raster::{ShapedTitle, TitleGlyph, TitleReq};
use super::shape::{ShapedLine, Shaper, glyph_bbox};
use std::collections::HashMap;
use std::sync::Arc;

/// Shaped titles kept. Past this, the least recently used quarter goes at once (amortised O(1)).
pub const TITLE_CACHE: usize = 4096;

/// Shapes titles for the raster worker.
pub struct TitleShaper {
    db: Arc<FontDb>,
    /// Made at the first title: a worker that never shapes one never builds Parley's contexts.
    shaper: Option<Shaper>,
    line: ShapedLine,
    /// (text, face, size bits) → the shaped title and its last use.
    cache: HashMap<(Arc<str>, FaceId, u32), (ShapedTitle, u64)>,
    tick: u64,
    /// Titles shaped (the cache's misses).
    pub shaped: u64,
    /// The database's late face (the CJK face, `lince_wire::fonts`) was seen set.
    late: bool,
}

impl std::fmt::Debug for TitleShaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TitleShaper")
            .field("cached", &self.cache.len())
            .field("shaped", &self.shaped)
            .finish_non_exhaustive()
    }
}

impl TitleShaper {
    pub fn new(db: Arc<FontDb>) -> TitleShaper {
        TitleShaper {
            db,
            shaper: None,
            line: ShapedLine::default(),
            cache: HashMap::new(),
            tick: 0,
            shaped: 0,
            late: false,
        }
    }

    /// Titles kept now.
    pub fn cached(&self) -> usize {
        self.cache.len()
    }

    /// A title shaped on one line: its glyphs (face, id, pen position, bounding box in font units)
    /// and width. From the cache when it was shaped before.
    pub fn shape(&mut self, req: &TitleReq) -> ShapedTitle {
        self.tick += 1;
        if !self.late && self.db.late().is_some() {
            self.late = true;
            if let Some(shaper) = &mut self.shaper {
                shaper.take_late();
            }
            self.cache
                .retain(|key, _| !lince_wire::fonts::needs_late_face(&key.0));
        }
        let key = (req.text.clone(), req.face, req.size.to_bits());
        if let Some((title, used)) = self.cache.get_mut(&key) {
            *used = self.tick;
            return title.clone();
        }
        let shaper = match &mut self.shaper {
            Some(s) => s,
            None => match Shaper::new(self.db.clone()) {
                Ok(s) => self.shaper.insert(s),
                Err(_) => {
                    return ShapedTitle {
                        text: req.text.clone(),
                        size: req.size,
                        ..Default::default()
                    };
                }
            },
        };
        shaper.shape_line(&req.text, req.face, req.size, &mut self.line);
        let glyphs: Vec<TitleGlyph> = self
            .line
            .glyphs
            .iter()
            .map(|g| TitleGlyph {
                face: g.face,
                gid: g.gid,
                x: g.x,
                y: g.y,
                bbox: glyph_bbox(&self.db, g.face, g.gid),
            })
            .collect();
        let mut upem: Vec<(FaceId, u16)> = Vec::new();
        for g in &glyphs {
            if !upem.iter().any(|u| u.0 == g.face) {
                upem.push((
                    g.face,
                    self.db.face(g.face).map_or(1000, |f| f.units_per_em),
                ));
            }
        }
        let title = ShapedTitle {
            text: req.text.clone(),
            size: req.size,
            glyphs,
            width: self.line.width,
            upem,
        };
        self.shaped += 1;
        if self.cache.len() >= TITLE_CACHE {
            self.evict();
        }
        self.cache.insert(key, (title.clone(), self.tick));
        title
    }

    /// Lets the least recently used quarter of the cache go.
    fn evict(&mut self) {
        let mut ticks: Vec<u64> = self.cache.values().map(|v| v.1).collect();
        let k = ticks.len() / 4;
        let (_, &mut cut, _) = ticks.select_nth_unstable(k);
        self.cache.retain(|_, v| v.1 > cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::font::ui_font_db;

    fn req(text: &str, size: f32) -> TitleReq {
        TitleReq {
            text: text.into(),
            face: 0,
            size,
        }
    }

    #[test]
    fn a_title_is_shaped_once_on_one_line_and_kept() {
        let mut s = TitleShaper::new(ui_font_db().expect("the UI fonts"));
        let a = s.shape(&req("Groceries", 14.0));
        assert_eq!(a.glyphs.len(), 9, "{a:?}");
        assert!(a.width > 0.0);
        assert!(
            a.glyphs.windows(2).all(|w| w[1].x > w[0].x),
            "pen positions advance along the line"
        );
        assert!(
            a.glyphs
                .iter()
                .all(|g| g.bbox[2] > g.bbox[0] && g.bbox[3] > g.bbox[1]),
            "every letter has an outline"
        );
        assert_eq!(
            a.upem,
            vec![(0, 2000)],
            "the one face's units per em (Lato's)"
        );
        let b = s.shape(&req("Groceries", 14.0));
        assert_eq!((a, s.shaped), (b, 1), "shaped once, then from the cache");
        let c = s.shape(&req("Groceries", 20.0));
        assert_eq!(s.shaped, 2, "another size is another title");
        assert!(c.width > s.shape(&req("Groceries", 14.0)).width);
    }

    #[test]
    fn the_cache_stays_within_its_bound_and_keeps_what_was_used_lately() {
        let mut s = TitleShaper::new(ui_font_db().expect("the UI fonts"));
        let t0 = std::time::Instant::now();
        for i in 0..TITLE_CACHE + 500 {
            s.shape(&req(&format!("Card {i}"), 14.0));
            s.shape(&req("Kept", 14.0));
        }
        let per = t0.elapsed().as_secs_f64() * 1e6 / (TITLE_CACHE + 500) as f64;
        eprintln!(
            "{} titles shaped, {} kept, {per:.1} µs a title (debug build)",
            s.shaped,
            s.cached()
        );
        assert!(s.cached() <= TITLE_CACHE);
        let shaped = s.shaped;
        s.shape(&req("Kept", 14.0));
        assert_eq!(s.shaped, shaped, "the title used lately was kept");
    }
}
