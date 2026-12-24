use super::font::{FaceId, FontDb};
use crate::scene::types::{FontInstGpu, GlyphInfo, MAX_FONT_INST, NONE};
use lince_wire::{MappedError, TableWriter};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{FontContext, FontFamily, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use skrifa::MetadataProvider;
use std::collections::HashMap;
use std::sync::Arc;

pub use lince_wire::{FontDef, GlyphDef};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub face: FaceId,
    pub gid: u16,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ShapedLine {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
    pub height: f32,
}

pub struct Shaper {
    db: Arc<FontDb>,
    fcx: FontContext,
    lcx: LayoutContext<()>,
    layout: Layout<()>,
    families: Vec<String>,
    blobs: Vec<(u64, u32, FaceId)>,
    late: bool,
}

impl std::fmt::Debug for Shaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shaper")
            .field("families", &self.families)
            .finish_non_exhaustive()
    }
}

impl Shaper {
    pub fn new(db: Arc<FontDb>) -> Result<Shaper, String> {
        let mut fcx = FontContext {
            collection: Collection::new(CollectionOptions {
                shared: false,
                system_fonts: false,
            }),
            source_cache: SourceCache::default(),
        };
        let mut families = Vec::new();
        let mut blobs = Vec::new();
        for (id, face) in db.faces.iter().enumerate() {
            let blob: Blob<u8> = Blob::new(face.data.clone());
            let blob_id = blob.id();
            let registered = fcx.collection.register_fonts(blob, None);
            let Some((family_id, _)) = registered.first() else {
                return Err(format!("face {id} could not be registered"));
            };
            let name = fcx
                .collection
                .family_name(*family_id)
                .ok_or_else(|| format!("face {id} has no family name"))?
                .to_owned();
            families.push(name);
            blobs.push((blob_id, face.index, id as FaceId));
        }
        let mut shaper = Shaper {
            db,
            fcx,
            lcx: LayoutContext::new(),
            layout: Layout::new(),
            families,
            blobs,
            late: false,
        };
        shaper.take_late();
        Ok(shaper)
    }

    pub fn take_late(&mut self) -> bool {
        if self.late {
            return false;
        }
        let Some(face) = self.db.late().cloned() else {
            return false;
        };
        self.late = true;
        let id = self.db.late_id();
        if self.families.len() != id as usize {
            return false;
        }
        let blob: Blob<u8> = Blob::new(face.data.clone());
        let blob_id = blob.id();
        let registered = self.fcx.collection.register_fonts(blob, None);
        let Some((family_id, _)) = registered.first() else {
            return false;
        };
        let Some(name) = self
            .fcx
            .collection
            .family_name(*family_id)
            .map(str::to_owned)
        else {
            return false;
        };
        for tag in lince_wire::fonts::LATE_SCRIPTS {
            self.fcx.collection.append_fallbacks(
                parley::fontique::Script::from_bytes(*tag),
                std::iter::once(*family_id),
            );
        }
        self.families.push(name);
        self.blobs.push((blob_id, face.index, id));
        true
    }

    pub fn db(&self) -> &Arc<FontDb> {
        &self.db
    }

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
            let run_face = self
                .blobs
                .iter()
                .find(|b| (b.0, b.1) == key)
                .map_or(face, |b| b.2);
            for g in run.positioned_glyphs() {
                out.glyphs.push(ShapedGlyph {
                    face: run_face,
                    gid: g.id as u16,
                    x: g.x,
                    y: g.y,
                });
            }
        }
    }
}

#[derive(Debug)]
pub struct FontInsts {
    map: HashMap<(FaceId, u32), u32>,
    writer: TableWriter<FontInstGpu>,
    next: u32,
    pub new_defs: Vec<FontDef>,
}

impl FontInsts {
    pub fn new(writer: TableWriter<FontInstGpu>) -> Self {
        let next = writer.range().start;
        FontInsts {
            map: HashMap::new(),
            writer,
            next,
            new_defs: Vec::new(),
        }
    }

    pub fn get(&mut self, db: &FontDb, face: FaceId, size: f32) -> Result<u32, MappedError> {
        if let Some(&id) = self.map.get(&(face, size.to_bits())) {
            return Ok(id);
        }
        let id = self.next;
        if id >= MAX_FONT_INST || !self.writer.range().contains(&id) {
            return Err(MappedError::NotInRange);
        }
        let upem = db.face(face).map_or(1000, |f| f.units_per_em);
        self.writer.write(
            id,
            &FontInstGpu {
                size,
                inv_upem: 1.0 / upem as f32,
                face: face as u32,
                flags: 0,
            },
        )?;
        self.next += 1;
        self.map.insert((face, size.to_bits()), id);
        self.new_defs.push(FontDef {
            font_inst: id,
            face,
            size,
        });
        Ok(id)
    }
}

#[derive(Debug)]
pub struct GlyphDir {
    map: HashMap<(FaceId, u16), (u32, bool)>,
    writer: TableWriter<GlyphInfo>,
    next: u32,
    per_face: Vec<u32>,
    pub new_defs: Vec<GlyphDef>,
}

impl GlyphDir {
    pub fn new(writer: TableWriter<GlyphInfo>) -> Self {
        let next = writer.range().start;
        GlyphDir {
            map: HashMap::new(),
            writer,
            next,
            per_face: Vec::new(),
            new_defs: Vec::new(),
        }
    }

    pub fn get(&mut self, db: &FontDb, face: FaceId, gid: u16) -> Result<(u32, bool), MappedError> {
        if let Some(&hit) = self.map.get(&(face, gid)) {
            return Ok(hit);
        }
        let slot = self.next;
        if !self.writer.range().contains(&slot) {
            return Err(MappedError::NotInRange);
        }
        if self.per_face.len() <= face as usize {
            self.per_face.resize(face as usize + 1, 0);
        }
        let g_local = self.per_face[face as usize];
        let bbox = glyph_bbox(db, face, gid);
        self.writer.write(
            slot,
            &GlyphInfo {
                curves_at: NONE,
                bands_at: NONE,
                bbox,
                g_local,
            },
        )?;
        self.per_face[face as usize] += 1;
        self.next += 1;
        let visible = bbox[2] > bbox[0] && bbox[3] > bbox[1];
        self.map.insert((face, gid), (slot, visible));
        self.new_defs.push(GlyphDef {
            slot,
            face,
            gid,
            g_local,
        });
        Ok((slot, visible))
    }

    pub fn len(&self) -> u32 {
        self.next - self.writer.range().start
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub(crate) fn glyph_bbox(db: &FontDb, face: FaceId, gid: u16) -> [i16; 4] {
    let Some(f) = db.face(face) else {
        return [0; 4];
    };
    let Ok(font) = skrifa::FontRef::from_index(&f.data, f.index) else {
        return [0; 4];
    };
    let metrics = font.glyph_metrics(
        skrifa::instance::Size::unscaled(),
        skrifa::instance::LocationRef::default(),
    );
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
        let db = crate::text::font::ui_font_db().unwrap();
        let mut shaper = Shaper::new(db).unwrap();
        let mut line = ShapedLine::default();
        shaper.shape_line("Record 0417", 0, 11.0, &mut line);
        assert_eq!(
            line.glyphs.len(),
            11,
            "one glyph per character for this Latin text"
        );
        for w in line.glyphs.windows(2) {
            assert!(w[1].x > w[0].x);
            assert_eq!(w[0].y, w[1].y);
        }
        assert!(
            line.glyphs[0].y > 6.0 && line.glyphs[0].y < 14.0,
            "baseline of an 11 px line: {}",
            line.glyphs[0].y
        );
        assert!(line.width > 40.0 && line.width < 80.0, "{}", line.width);
        let mut big = ShapedLine::default();
        shaper.shape_line("Record 0417", 0, 22.0, &mut big);
        assert!((big.width - 2.0 * line.width).abs() < 0.5);
    }

    #[test]
    fn empty_text_shapes_to_nothing() {
        let db = crate::text::font::ui_font_db().unwrap();
        let mut shaper = Shaper::new(db).unwrap();
        let mut line = ShapedLine::default();
        shaper.shape_line("", 0, 11.0, &mut line);
        assert!(line.glyphs.is_empty());
    }

    #[test]
    fn glyph_boxes_are_in_font_units() {
        let db = crate::text::font::ui_font_db().unwrap();
        let face = db.face(0).unwrap();
        let gid = swash::FontRef::from_index(&face.data, 0)
            .unwrap()
            .charmap()
            .map('H');
        let b = glyph_bbox(&db, 0, gid);
        let upem = face.units_per_em as i16;
        assert!(b[2] > b[0] && b[3] > b[1]);
        assert!(
            b[3] > upem / 2 && b[3] < upem,
            "cap height in font units: {b:?}"
        );
    }
}
