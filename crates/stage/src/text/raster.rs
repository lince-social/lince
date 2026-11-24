//! Exact rasters: hinted glyph images at the exact device size, four horizontal sub-pixel bins
//! (design: `04c` C6.1 EXACT, C6.5 "job (worker)").
//!
//! Runs on a worker. Hinting is vertical only with linear (unhinted) advances — skrifa's smooth
//! mode with a horizontal LCD layout and preserved linear metrics, through swash — so a glyph
//! snaps to pixel rows while layout advances stay identical on every output (invariant T4).

use super::font::{FaceId, FontDb};
use crate::scene::types::EXACT_BINS;
use crate::shell::placements::Row;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Vector};

/// One glyph to raster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphReq {
    /// Glyph id in its face.
    pub gid: u16,
    /// Dense index among the used glyphs of the face: the row of the raster set.
    pub g_local: u32,
}

/// A batch of glyphs missing from one raster set.
#[derive(Clone, Debug)]
pub struct RasterRequest {
    pub set: u32,
    pub face: FaceId,
    /// Device pixels per em × 64.
    pub ppem_64: u32,
    pub glyphs: Vec<GlyphReq>,
    /// Placements whose chunks wait for these glyphs: damaged when the rasters land.
    pub rows: Vec<Row>,
}

/// One rastered image: coverage of one glyph at one sub-pixel bin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterImage {
    pub g_local: u32,
    pub bin: u8,
    pub w: u16,
    pub h: u16,
    /// Pixels from the pen position to the left edge of the image.
    pub left: i16,
    /// Pixels from the baseline up to the top edge of the image.
    pub top: i16,
    /// Offset of the `w × h` coverage bytes in `RasterDone::data`.
    pub offset: u32,
}

/// The result of one request.
#[derive(Clone, Debug, Default)]
pub struct RasterDone {
    pub set: u32,
    pub images: Vec<RasterImage>,
    /// R8 coverage, images back to back.
    pub data: Vec<u8>,
    pub rows: Vec<Row>,
    /// Worker time spent.
    pub worker_ns: u64,
}

/// Rasteriser state of one worker: scaler caches.
pub struct Rasterizer {
    ctx: ScaleContext,
}

impl std::fmt::Debug for Rasterizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rasterizer").finish_non_exhaustive()
    }
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    pub fn new() -> Self {
        Rasterizer { ctx: ScaleContext::new() }
    }

    /// Rasters every glyph of the request at its four bins. Glyphs without an outline (space)
    /// yield empty images, so the set still learns that they are present.
    pub fn raster(&mut self, db: &FontDb, req: &RasterRequest) -> RasterDone {
        let t0 = crate::time::now_ns();
        let mut done = RasterDone { set: req.set, images: Vec::with_capacity(req.glyphs.len() * EXACT_BINS as usize), data: Vec::new(), rows: req.rows.clone(), worker_ns: 0 };
        let Some(face) = db.face(req.face) else {
            return done;
        };
        let Some(font) = swash::FontRef::from_index(&face.data, face.index as usize) else {
            return done;
        };
        let ppem = req.ppem_64 as f32 / 64.0;
        let mut scaler = self.ctx.builder(font).size(ppem).hint(true).build();
        let sources = [Source::Outline];
        for g in &req.glyphs {
            for bin in 0..EXACT_BINS as u8 {
                let mut render = Render::new(&sources);
                render.format(Format::Alpha).offset(Vector::new(bin as f32 / EXACT_BINS as f32, 0.0));
                let offset = done.data.len() as u32;
                let mut img = RasterImage { g_local: g.g_local, bin, w: 0, h: 0, left: 0, top: 0, offset };
                if let Some(image) = render.render(&mut scaler, g.gid) {
                    let p = image.placement;
                    if p.width > 0 && p.height > 0 && p.width <= 512 && p.height <= 512 && image.data.len() >= (p.width * p.height) as usize {
                        img.w = p.width as u16;
                        img.h = p.height as u16;
                        img.left = p.left as i16;
                        img.top = p.top as i16;
                        done.data.extend_from_slice(&image.data[..(p.width * p.height) as usize]);
                    }
                }
                done.images.push(img);
            }
        }
        done.worker_ns = crate::time::now_ns() - t0;
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gid_of(db: &FontDb, ch: char) -> u16 {
        let face = db.face(0).unwrap();
        swash::FontRef::from_index(&face.data, 0).unwrap().charmap().map(ch)
    }

    #[test]
    fn four_bins_per_glyph_with_plausible_sizes() {
        let db = crate::text::font::ui_font_db().unwrap();
        let mut r = Rasterizer::new();
        let req = RasterRequest { set: 0, face: 0, ppem_64: 11 * 64, glyphs: vec![GlyphReq { gid: gid_of(&db, 'H'), g_local: 0 }, GlyphReq { gid: gid_of(&db, ' '), g_local: 1 }], rows: vec![] };
        let done = r.raster(&db, &req);
        assert_eq!(done.images.len(), 8);
        for img in &done.images[..4] {
            assert!((4..=12).contains(&img.w) && (6..=11).contains(&img.h), "H at 11 px: {img:?}");
            assert!(img.top >= 6 && img.top <= 10, "top bearing of a capital: {img:?}");
            let bytes = &done.data[img.offset as usize..img.offset as usize + img.w as usize * img.h as usize];
            assert!(bytes.iter().any(|&b| b > 200), "solid stems");
        }
        for img in &done.images[4..] {
            assert_eq!((img.w, img.h), (0, 0), "a space has no image");
        }
    }

    #[test]
    fn bins_shift_the_image_and_the_raster_is_deterministic() {
        let db = crate::text::font::ui_font_db().unwrap();
        let req = RasterRequest { set: 0, face: 0, ppem_64: 11 * 64, glyphs: vec![GlyphReq { gid: gid_of(&db, 'l'), g_local: 0 }], rows: vec![] };
        let a = Rasterizer::new().raster(&db, &req);
        let b = Rasterizer::new().raster(&db, &req);
        assert_eq!(a.images, b.images);
        assert_eq!(a.data, b.data);
        // A vertical stem at four horizontal offsets: the coverage differs between bins.
        let slice = |i: usize| {
            let img = a.images[i];
            a.data[img.offset as usize..img.offset as usize + img.w as usize * img.h as usize].to_vec()
        };
        assert!(slice(0) != slice(2) || a.images[0].left != a.images[2].left || a.images[0].w != a.images[2].w);
    }

    #[test]
    fn hinting_keeps_stems_on_pixel_rows() {
        // With vertical hinting, the top row of a flat-topped capital is fully covered or
        // nearly so, rather than a half-covered row.
        let db = crate::text::font::ui_font_db().unwrap();
        let req = RasterRequest { set: 0, face: 0, ppem_64: 12 * 64, glyphs: vec![GlyphReq { gid: gid_of(&db, 'T'), g_local: 0 }], rows: vec![] };
        let done = Rasterizer::new().raster(&db, &req);
        let img = done.images[0];
        let row0 = &done.data[img.offset as usize..img.offset as usize + img.w as usize];
        let max = row0.iter().copied().max().unwrap_or(0);
        assert!(max >= 160, "top bar of T lands on a pixel row: max coverage {max}");
    }
}
