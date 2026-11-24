//! Shaping and the glyph directory, Content side (design: `04` change 17, `02c` §7.1).
//!
//! Content shapes text with Parley, turns glyphs into glyph prims, and owns two append-only GPU
//! tables: font instances and glyph info. An entry is written once, before any prim that
//! refers to it is published; the Stage learns of new entries through the transaction that
//! first uses them (`FontDef`, `GlyphDef`), so it can ask workers for rasters without ever
//! touching font data.

use super::font::{FaceId, FontDb};
use crate::gpu::{GpuError, GpuResult, MappedTableWriter};
use crate::scene::types::{FontInstGpu, GlyphInfo, MAX_FONT_INST, NONE};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{FontContext, FontFamily, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use skrifa::MetadataProvider;
use std::collections::HashMap;
use std::sync::Arc;

/// A font instance the Stage must learn about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontDef {
    pub font_inst: u32,
    pub face: FaceId,
    pub size: f32,
}

/// A glyph slot the Stage must learn about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphDef {
    pub slot: u32,
    pub face: FaceId,
    pub gid: u16,
    pub g_local: u32,
}

/// One positioned glyph of a shaped line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub face: FaceId,
    pub gid: u16,
    /// Pen position relative to the line's left edge and top, in logical px: x of the origin,
    /// y of the baseline.
    pub x: f32,
    pub y: f32,
}

/// A shaped single line.
#[derive(Clone, Debug, Default)]
pub struct ShapedLine {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
    pub height: f32,
}

/// Parley contexts and the mapping from its fonts back to our faces.
pub struct Shaper {
    db: Arc<FontDb>,
    fcx: FontContext,
    lcx: LayoutContext<()>,
    layout: Layout<()>,
    /// Family name of each face, as registered.
    families: Vec<String>,
    /// (blob id, index in file) → face.
    blobs: Vec<(u64, u32, FaceId)>,
}

impl std::fmt::Debug for Shaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shaper").field("families", &self.families).finish_non_exhaustive()
    }
}

impl Shaper {
    /// Registers every face of the database with Parley. No system fonts: layout must not
    /// depend on the machine.
    pub fn new(db: Arc<FontDb>) -> Result<Shaper, String> {
        let mut fcx = FontContext { collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }), source_cache: SourceCache::default() };
        let mut families = Vec::new();
        let mut blobs = Vec::new();
        for (id, face) in db.faces.iter().enumerate() {
            let blob: Blob<u8> = Blob::new(face.data.clone());
            let blob_id = blob.id();
            let registered = fcx.collection.register_fonts(blob, None);
            let Some((family_id, _)) = registered.first() else {
                return Err(format!("face {id} could not be registered"));
            };
            let name = fcx.collection.family_name(*family_id).ok_or_else(|| format!("face {id} has no family name"))?.to_owned();
            families.push(name);
            blobs.push((blob_id, face.index, id as FaceId));
        }
        Ok(Shaper { db, fcx, lcx: LayoutContext::new(), layout: Layout::new(), families, blobs })
    }

    pub fn db(&self) -> &Arc<FontDb> {
        &self.db
    }

    /// Shapes `text` on one line with face `face` at `size` logical px. No wrapping and no
    /// ellipsis: a label is truncated by its clip (C3).
    pub fn shape_line(&mut self, text: &str, face: FaceId, size: f32, out: &mut ShapedLine) {
        out.glyphs.clear();
        out.width = 0.0;
        out.height = 0.0;
        let Some(family) = self.families.get(face as usize) else {
            return;
        };
        let mut builder = self.lcx.ranged_builder(&mut self.fcx, text, 1.0, false);
        builder.push_default(StyleProperty::FontFamily(FontFamily::named(family)));
        builder.push_default(StyleProperty::FontSize(size));
        builder.build_into(&mut self.layout, text);
        self.layout.break_all_lines(None);
        out.width = self.layout.full_width();
        out.height = self.layout.height();
        let Some(line) = self.layout.lines().next() else {
            return;
        };
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let font = run.run().font();
            let key = (font.data.id(), font.index);
            let run_face = self.blobs.iter().find(|b| (b.0, b.1) == key).map_or(face, |b| b.2);
            for g in run.positioned_glyphs() {
                out.glyphs.push(ShapedGlyph { face: run_face, gid: g.id as u16, x: g.x, y: g.y });
            }
        }
    }
}

/// Font instances: (face, logical size) → `FontInstGpu` slot. Append-only.
#[derive(Debug)]
pub struct FontInsts {
    map: HashMap<(FaceId, u32), u32>,
    writer: MappedTableWriter<FontInstGpu>,
    next: u32,
    /// Definitions not yet sent to the Stage.
    pub new_defs: Vec<FontDef>,
}

impl FontInsts {
    pub fn new(writer: MappedTableWriter<FontInstGpu>) -> Self {
        let next = writer.range().start;
        FontInsts { map: HashMap::new(), writer, next, new_defs: Vec::new() }
    }

    /// The instance of `face` at `size`, defined on first use.
    pub fn get(&mut self, db: &FontDb, face: FaceId, size: f32) -> GpuResult<u32> {
        if let Some(&id) = self.map.get(&(face, size.to_bits())) {
            return Ok(id);
        }
        let id = self.next;
        if id >= MAX_FONT_INST || !self.writer.range().contains(&id) {
            return Err(GpuError::Exhausted("font instances"));
        }
        let upem = db.face(face).map_or(1000, |f| f.units_per_em);
        self.writer.write(id, &FontInstGpu { size, inv_upem: 1.0 / upem as f32, face: face as u32, flags: 0 })?;
        self.next += 1;
        self.map.insert((face, size.to_bits()), id);
        self.new_defs.push(FontDef { font_inst: id, face, size });
        Ok(id)
    }
}

/// The glyph directory: (face, glyph id) → glyph slot, with a dense per-face index. Append-only.
#[derive(Debug)]
pub struct GlyphDir {
    /// (face, glyph id) → (slot, whether the glyph has an outline).
    map: HashMap<(FaceId, u16), (u32, bool)>,
    writer: MappedTableWriter<GlyphInfo>,
    next: u32,
    /// Glyphs used so far per face: the next `g_local`.
    per_face: Vec<u32>,
    /// Definitions not yet sent to the Stage.
    pub new_defs: Vec<GlyphDef>,
}

impl GlyphDir {
    pub fn new(writer: MappedTableWriter<GlyphInfo>) -> Self {
        let next = writer.range().start;
        GlyphDir { map: HashMap::new(), writer, next, per_face: Vec::new(), new_defs: Vec::new() }
    }

    /// The slot of a glyph, defined on first use: writes its `GlyphInfo` (bounding box in font
    /// units, dense index) before any prim can name it. Also says whether the glyph has an
    /// outline at all (a space has none and needs no prim).
    pub fn get(&mut self, db: &FontDb, face: FaceId, gid: u16) -> GpuResult<(u32, bool)> {
        if let Some(&hit) = self.map.get(&(face, gid)) {
            return Ok(hit);
        }
        let slot = self.next;
        if !self.writer.range().contains(&slot) {
            return Err(GpuError::Exhausted("glyph slots"));
        }
        if self.per_face.len() <= face as usize {
            self.per_face.resize(face as usize + 1, 0);
        }
        let g_local = self.per_face[face as usize];
        let bbox = glyph_bbox(db, face, gid);
        self.writer.write(slot, &GlyphInfo { curves_at: NONE, bands_at: NONE, bbox, g_local })?;
        self.per_face[face as usize] += 1;
        self.next += 1;
        let visible = bbox[2] > bbox[0] && bbox[3] > bbox[1];
        self.map.insert((face, gid), (slot, visible));
        self.new_defs.push(GlyphDef { slot, face, gid, g_local });
        Ok((slot, visible))
    }

    pub fn len(&self) -> u32 {
        self.next - self.writer.range().start
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Bounding box of a glyph in font units: x0, y0, x1, y1. Zero for glyphs without an outline.
fn glyph_bbox(db: &FontDb, face: FaceId, gid: u16) -> [i16; 4] {
    let Some(f) = db.face(face) else {
        return [0; 4];
    };
    let Ok(font) = skrifa::FontRef::from_index(&f.data, f.index) else {
        return [0; 4];
    };
    let metrics = font.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default());
    match metrics.bounds(skrifa::GlyphId::new(gid as u32)) {
        Some(b) => {
            let c = |v: f32| v.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            [c(b.x_min), c(b.y_min), c(b.x_max), c(b.y_max)]
        }
        None => [0; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_a_title_on_one_line() {
        let db = FontDb::with_ui_face().unwrap();
        let mut shaper = Shaper::new(db).unwrap();
        let mut line = ShapedLine::default();
        shaper.shape_line("Record 0417", 0, 11.0, &mut line);
        assert_eq!(line.glyphs.len(), 11, "one glyph per character for this Latin text");
        // Pen positions increase and sit on one baseline.
        for w in line.glyphs.windows(2) {
            assert!(w[1].x > w[0].x);
            assert_eq!(w[0].y, w[1].y);
        }
        assert!(line.glyphs[0].y > 6.0 && line.glyphs[0].y < 14.0, "baseline of an 11 px line: {}", line.glyphs[0].y);
        assert!(line.width > 40.0 && line.width < 80.0, "{}", line.width);
        // Twice the size, twice the advances: shaping is linear in size.
        let mut big = ShapedLine::default();
        shaper.shape_line("Record 0417", 0, 22.0, &mut big);
        assert!((big.width - 2.0 * line.width).abs() < 0.5);
    }

    #[test]
    fn empty_text_shapes_to_nothing() {
        let db = FontDb::with_ui_face().unwrap();
        let mut shaper = Shaper::new(db).unwrap();
        let mut line = ShapedLine::default();
        shaper.shape_line("", 0, 11.0, &mut line);
        assert!(line.glyphs.is_empty());
    }

    #[test]
    fn glyph_boxes_are_in_font_units() {
        let db = FontDb::with_ui_face().unwrap();
        let face = db.face(0).unwrap();
        let gid = swash::FontRef::from_index(&face.data, 0).unwrap().charmap().map('H');
        let b = glyph_bbox(&db, 0, gid);
        let upem = face.units_per_em as i16;
        assert!(b[2] > b[0] && b[3] > b[1]);
        assert!(b[3] > upem / 2 && b[3] < upem, "cap height in font units: {b:?}");
    }
}
