//! Text (`04c` C6, `02c` Part 7, `04` change 17, `05b`).
//!
//! Three ways text gets laid out, one result type ([`TextLayout`]):
//!
//! - **Labels** (one style, no editing: card fields, captions, list rows, Summary titles) take
//!   the word path of `05b` §1: split at word boundaries, look each word up in a cache keyed by
//!   face and word, shape it once on a miss, break greedily. Shaped words are in font units at
//!   a reference size, so one shaped word serves every size and every view (T1). Text the word
//!   path cannot treat as words (right-to-left or complex scripts) goes to Parley.
//! - **Paragraphs** with several styles go to Parley.
//! - **Editable fields** are Parley's `PlainEditor` ([`field`]): selection, cursor movement,
//!   input-method composition.
//!
//! Content also owns two append-only GPU tables, font instances and glyph info: an entry is
//! written once, before any prim names it, and travels to the Stage in the transaction that
//! first uses it (stage D-31).

pub mod field;
pub mod keys;
pub mod session;

use crate::style::TextStyle;
use lince_wire::gpu::{MAX_FONT_INST, NONE};
use lince_wire::{FontDef, FontInstGpu, GlyphDef, GlyphInfo, TableWriter};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{FontContext, FontFamily, Layout, LayoutContext, LineHeight, PositionedLayoutItem, StyleProperty};
use rustc_hash::FxHashMap;
use std::sync::Arc;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Format, Vector};

/// Index of a face in the [`FontDb`].
pub use lince_wire::FaceId;

/// Size at which words are shaped; positions scale linearly from it (unhinted, T4).
pub const REF_SIZE: f32 = 1024.0;

pub use lince_wire::{Face, FontDb};

/// A face from font bytes (the Program builds the one [`FontDb`] shared with the Stage).
pub fn face_from_bytes(data: Arc<Vec<u8>>, index: u32) -> Result<Face, String> {
    let font = swash::FontRef::from_index(&data, index as usize).ok_or_else(|| "not a font file".to_string())?;
    let units_per_em = font.metrics(&[]).units_per_em;
    if units_per_em == 0 {
        return Err("font without units per em".into());
    }
    Ok(Face { data, index, units_per_em })
}

/// One positioned glyph: logical px from the top-left of the text box; `y` is the baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PGlyph {
    pub face: FaceId,
    pub gid: u16,
    pub x: f32,
    pub y: f32,
}

/// One line of laid-out text.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LineInfo {
    pub top: f32,
    pub height: f32,
    pub baseline: f32,
    pub width: f32,
    pub glyphs: (u32, u32),
}

/// Laid-out text, from any of the three paths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    pub glyphs: Vec<PGlyph>,
    pub lines: Vec<LineInfo>,
    pub width: f32,
    pub height: f32,
    /// Width with no soft break taken: the natural width of the text (`02c` pass 1).
    pub max_content: f32,
    /// Width of the longest unbreakable piece.
    pub min_content: f32,
    /// The width it was broken at (`INFINITY` for none).
    pub wrap: f32,
}

/// A word shaped once, in px at [`REF_SIZE`].
#[derive(Clone, Debug)]
pub struct ShapedWord {
    pub glyphs: Box<[(FaceId, u16, f32, f32)]>,
    pub advance: f32,
}

/// Ascent and descent of a face, in px at [`REF_SIZE`], as Parley measures them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FaceMetrics {
    ascent: f32,
    descent: f32,
}

/// Counters for the turn records and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStats {
    pub word_hits: u64,
    pub word_misses: u64,
    pub labels: u64,
    pub paragraphs: u64,
    pub glyphs_defined: u64,
}

/// The text system of the Content thread.
pub struct TextSys {
    pub db: Arc<FontDb>,
    pub(crate) fcx: FontContext,
    pub(crate) lcx: LayoutContext<u32>,
    scratch: Layout<u32>,
    families: Vec<String>,
    blobs: Vec<(u64, u32, FaceId)>,
    metrics: Vec<Option<FaceMetrics>>,
    words: FxHashMap<(FaceId, Box<str>), Arc<ShapedWord>>,
    font_insts: FxHashMap<(FaceId, u32), u32>,
    font_writer: TableWriter<FontInstGpu>,
    font_next: u32,
    glyphs: FxHashMap<(FaceId, u16), (u32, bool)>,
    glyph_writer: TableWriter<GlyphInfo>,
    glyph_next: u32,
    per_face: Vec<u32>,
    scale: ScaleContext,
    coverage: FxHashMap<(FaceId, u16, u32, u8), Option<Arc<Mask>>>,
    pub new_fonts: Vec<FontDef>,
    pub new_glyphs: Vec<GlyphDef>,
    pub stats: TextStats,
}

impl std::fmt::Debug for TextSys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSys").field("families", &self.families).field("words", &self.words.len()).finish_non_exhaustive()
    }
}

/// A glyph's coverage at one device size: the shape the "readable" check needs (`05am` §4).
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// Left and top bearing in device px (top: up from the baseline).
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl TextSys {
    /// Registers every face with Parley. No system fonts: layout must not depend on the machine.
    pub fn new(db: Arc<FontDb>, font_writer: TableWriter<FontInstGpu>, glyph_writer: TableWriter<GlyphInfo>) -> Result<Self, String> {
        let mut fcx = FontContext { collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }), source_cache: SourceCache::default() };
        let mut families = Vec::new();
        let mut blobs = Vec::new();
        for (id, face) in db.faces.iter().enumerate() {
            let blob: Blob<u8> = Blob::new(face.data.clone());
            let blob_id = blob.id();
            let registered = fcx.collection.register_fonts(blob, None);
            let Some((family, _)) = registered.first() else {
                return Err(format!("face {id} could not be registered"));
            };
            families.push(fcx.collection.family_name(*family).ok_or_else(|| format!("face {id} has no family name"))?.to_owned());
            blobs.push((blob_id, face.index, id as FaceId));
        }
        let n = db.faces.len();
        let font_next = font_writer.range().start;
        let glyph_next = glyph_writer.range().start;
        Ok(TextSys {
            db,
            fcx,
            lcx: LayoutContext::new(),
            scratch: Layout::new(),
            families,
            blobs,
            metrics: vec![None; n],
            words: FxHashMap::default(),
            font_insts: FxHashMap::default(),
            font_writer,
            font_next,
            glyphs: FxHashMap::default(),
            glyph_writer,
            glyph_next,
            per_face: vec![0; n],
            scale: ScaleContext::new(),
            coverage: FxHashMap::default(),
            new_fonts: Vec::new(),
            new_glyphs: Vec::new(),
            stats: TextStats::default(),
        })
    }

    /// Family name Parley knows a face by.
    pub fn family(&self, face: FaceId) -> &str {
        self.families.get(face as usize).map_or("", |s| s.as_str())
    }

    fn face_of_run(&self, font: &parley::FontData, fallback: FaceId) -> FaceId {
        let key = (font.data.id(), font.index);
        self.blobs.iter().find(|b| (b.0, b.1) == key).map_or(fallback, |b| b.2)
    }

    /// Words in the cache.
    pub fn cached_words(&self) -> usize {
        self.words.len()
    }

    // ── labels: the word path ────────────────────────────────────────────────────────────────

    fn face_metrics(&mut self, face: FaceId) -> FaceMetrics {
        if let Some(m) = self.metrics.get(face as usize).copied().flatten() {
            return m;
        }
        let fam = self.families.get(face as usize).cloned().unwrap_or_default();
        let mut b = self.lcx.ranged_builder(&mut self.fcx, "x", 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&fam)));
        b.push_default(StyleProperty::FontSize(REF_SIZE));
        b.build_into(&mut self.scratch, "x");
        self.scratch.break_all_lines(None);
        let m = self.scratch.lines().next().map_or(FaceMetrics { ascent: REF_SIZE * 0.8, descent: REF_SIZE * 0.2 }, |l| {
            let lm = l.metrics();
            FaceMetrics { ascent: lm.ascent, descent: lm.descent }
        });
        if let Some(slot) = self.metrics.get_mut(face as usize) {
            *slot = Some(m);
        }
        m
    }

    /// A word shaped once (`05b` §1). Shaped with Parley at [`REF_SIZE`], so fallback faces,
    /// features and kerning inside the word are Parley's own.
    pub fn word(&mut self, face: FaceId, word: &str) -> Arc<ShapedWord> {
        if let Some(w) = self.words.get(&(face, word) as &dyn WordKey) {
            self.stats.word_hits += 1;
            return w.clone();
        }
        self.stats.word_misses += 1;
        let fam = self.families.get(face as usize).cloned().unwrap_or_default();
        let mut b = self.lcx.ranged_builder(&mut self.fcx, word, 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&fam)));
        b.push_default(StyleProperty::FontSize(REF_SIZE));
        b.build_into(&mut self.scratch, word);
        self.scratch.break_all_lines(None);
        let mut glyphs = Vec::new();
        let mut advance = 0.0;
        if let Some(line) = self.scratch.lines().next() {
            advance = line.metrics().advance;
            let baseline = line.metrics().baseline;
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else {
                    continue;
                };
                let rf = self.face_of_run(run.run().font(), face);
                for g in run.positioned_glyphs() {
                    glyphs.push((rf, g.id as u16, g.x, g.y - baseline));
                }
            }
        }
        let w = Arc::new(ShapedWord { glyphs: glyphs.into_boxed_slice(), advance });
        self.words.insert((face, word.into()), w.clone());
        w
    }

    /// Lays out a label: one style, no editing (`05b` §1, `02c` §7.2 "Paragraph creation").
    pub fn label(&mut self, text: &str, style: &TextStyle, wrap: f32) -> TextLayout {
        if !is_word_text(text) {
            return self.paragraph(text, style, wrap, &[]);
        }
        self.stats.labels += 1;
        let k = style.size / REF_SIZE;
        let m = self.face_metrics(style.face);
        let (ascent, descent) = (m.ascent * k, m.descent * k);
        let line_h = style.size * style.line_height;
        let base_off = (line_h - (ascent + descent)) * 0.5 + ascent;
        let space = self.word(style.face, " ").advance * k;
        let mut out = TextLayout { wrap, ..Default::default() };
        let mut top = 0.0f32;
        for hard in text.split('\n') {
            // Pieces: (word, spaces after it). CJK characters are pieces of their own.
            let mut x = 0.0f32;
            let mut line_w = 0.0f32;
            let mut unwrapped = 0.0f32;
            let mut first_glyph = out.glyphs.len() as u32;
            let mut line_has_word = false;
            let mut pending_space = 0.0f32;
            for (word, spaces) in pieces(hard) {
                let sw = if word.is_empty() { None } else { Some(self.word(style.face, word)) };
                let ww = sw.as_ref().map_or(0.0, |w| w.advance * k);
                unwrapped += pending_space + ww;
                // Break before this word if it does not fit after what is on the line.
                if line_has_word && x + pending_space + ww > wrap + 0.01 {
                    out.lines.push(LineInfo { top, height: line_h, baseline: top + base_off, width: line_w, glyphs: (first_glyph, out.glyphs.len() as u32) });
                    top += line_h;
                    x = 0.0;
                    line_w = 0.0;
                    first_glyph = out.glyphs.len() as u32;
                    line_has_word = false;
                    pending_space = 0.0;
                }
                x += pending_space;
                if let Some(sw) = sw {
                    out.min_content = out.min_content.max(ww);
                    let baseline = top + base_off;
                    for &(face, gid, gx, gy) in sw.glyphs.iter() {
                        let px = x + gx * k;
                        // A word wider than the line breaks between glyphs.
                        if line_has_word && px + 0.5 > wrap && x > 0.0 && ww > wrap && px > 0.0 && gx > 0.0 {
                            out.lines.push(LineInfo { top, height: line_h, baseline, width: line_w, glyphs: (first_glyph, out.glyphs.len() as u32) });
                            top += line_h;
                            x -= px;
                            line_w = 0.0;
                            first_glyph = out.glyphs.len() as u32;
                        }
                        let baseline = top + base_off;
                        out.glyphs.push(PGlyph { face, gid, x: x + gx * k, y: baseline + gy * k });
                    }
                    x += ww;
                    line_w = x;
                    line_has_word = true;
                }
                pending_space = spaces as f32 * space;
            }
            out.max_content = out.max_content.max(unwrapped);
            out.lines.push(LineInfo { top, height: line_h, baseline: top + base_off, width: line_w, glyphs: (first_glyph, out.glyphs.len() as u32) });
            top += line_h;
        }
        out.width = out.lines.iter().fold(0.0f32, |a, l| a.max(l.width));
        out.height = top;
        out
    }

    // ── paragraphs: Parley ───────────────────────────────────────────────────────────────────

    /// Lays out text with Parley: several styles, any script. `spans` are byte ranges with
    /// their own colour.
    pub fn paragraph(&mut self, text: &str, style: &TextStyle, wrap: f32, spans: &[(std::ops::Range<usize>, u32)]) -> TextLayout {
        self.stats.paragraphs += 1;
        let fam = self.families.get(style.face as usize).cloned().unwrap_or_default();
        let mut b = self.lcx.ranged_builder(&mut self.fcx, text, 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&fam)));
        b.push_default(StyleProperty::FontSize(style.size));
        b.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(style.line_height)));
        b.push_default(StyleProperty::Brush(style.colour));
        for (r, c) in spans {
            b.push(StyleProperty::Brush(*c), r.clone());
        }
        b.build_into(&mut self.scratch, text);
        let widths = self.scratch.calculate_content_widths();
        self.scratch.break_all_lines(if wrap.is_finite() { Some(wrap) } else { None });
        let mut out = extract(&self.scratch, &self.blobs, style.face);
        out.max_content = widths.max;
        out.min_content = widths.min;
        out.wrap = wrap;
        out
    }

    // ── GPU glyph tables ─────────────────────────────────────────────────────────────────────

    /// The font instance of `face` at `size`, defined on first use.
    pub fn font_inst(&mut self, face: FaceId, size: f32) -> u32 {
        if let Some(&id) = self.font_insts.get(&(face, size.to_bits())) {
            return id;
        }
        let id = self.font_next;
        if id >= MAX_FONT_INST || !self.font_writer.range().contains(&id) {
            return NONE;
        }
        let upem = self.db.face(face).map_or(1000, |f| f.units_per_em);
        if self.font_writer.write(id, &FontInstGpu { size, inv_upem: 1.0 / upem as f32, face: face as u32, flags: 0 }).is_err() {
            return NONE;
        }
        self.font_next += 1;
        self.font_insts.insert((face, size.to_bits()), id);
        self.new_fonts.push(FontDef { font_inst: id, face, size });
        id
    }

    /// The glyph slot of a glyph and whether it has an outline (a space has none and needs no
    /// prim). Its `GlyphInfo` is written before any prim can name it.
    pub fn glyph_slot(&mut self, face: FaceId, gid: u16) -> Option<(u32, bool)> {
        if let Some(&hit) = self.glyphs.get(&(face, gid)) {
            return Some(hit);
        }
        let slot = self.glyph_next;
        if !self.glyph_writer.range().contains(&slot) {
            return None;
        }
        if self.per_face.len() <= face as usize {
            self.per_face.resize(face as usize + 1, 0);
        }
        let g_local = self.per_face[face as usize];
        let bbox = self.glyph_bbox(face, gid);
        self.glyph_writer.write(slot, &GlyphInfo { curves_at: NONE, bands_at: NONE, bbox, g_local }).ok()?;
        self.per_face[face as usize] += 1;
        self.glyph_next += 1;
        let visible = bbox[2] > bbox[0] && bbox[3] > bbox[1];
        self.glyphs.insert((face, gid), (slot, visible));
        self.new_glyphs.push(GlyphDef { slot, face, gid, g_local });
        self.stats.glyphs_defined += 1;
        Some((slot, visible))
    }

    /// The (face, glyph id) of a glyph slot: the reverse of [`TextSys::glyph_slot`].
    pub fn glyph_of_slot(&self, slot: u32) -> Option<(FaceId, u16)> {
        self.glyphs.iter().find(|(_, v)| v.0 == slot).map(|(k, _)| *k)
    }

    /// Face and size of a font instance.
    pub fn font_of_inst(&self, inst: u32) -> Option<(FaceId, f32)> {
        self.font_insts.iter().find(|(_, v)| **v == inst).map(|(k, _)| (k.0, f32::from_bits(k.1)))
    }

    fn glyph_bbox(&mut self, face: FaceId, gid: u16) -> [i16; 4] {
        let Some(f) = self.db.faces.get(face as usize) else {
            return [0; 4];
        };
        let Some(font) = swash::FontRef::from_index(&f.data, f.index as usize) else {
            return [0; 4];
        };
        let mut scaler = self.scale.builder(font).size(f.units_per_em as f32).hint(false).build();
        match scaler.scale_outline(gid) {
            Some(o) => {
                let b = o.bounds();
                let c = |v: f32| v.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                if b.max.x <= b.min.x || b.max.y <= b.min.y {
                    [0; 4]
                } else {
                    [c(b.min.x), c(b.min.y), c(b.max.x), c(b.max.y)]
                }
            }
            None => [0; 4],
        }
    }

    /// Coverage of a glyph at `ppem` device px per em with a horizontal sub-pixel offset
    /// (quarters, as the exact atlas has them), rasterised on the CPU for the "readable" check
    /// (`05am` §4: glyphs shown on the ladder or curve paths are rasterised at the size shown).
    pub fn coverage(&mut self, face: FaceId, gid: u16, ppem: f32, bin: u8) -> Option<Arc<Mask>> {
        let key = (face, gid, (ppem * 64.0).round() as u32, bin & 3);
        if let Some(m) = self.coverage.get(&key) {
            return m.clone();
        }
        let f = self.db.faces.get(face as usize)?;
        let font = swash::FontRef::from_index(&f.data, f.index as usize)?;
        let mut scaler = self.scale.builder(font).size(ppem).hint(true).build();
        let img = Render::new(&[Source::Outline, Source::Bitmap(StrikeWith::BestFit)]).format(Format::Alpha).offset(Vector::new(bin as f32 * 0.25, 0.0)).render(&mut scaler, gid);
        let m = img.map(|img| Arc::new(Mask { left: img.placement.left, top: img.placement.top, width: img.placement.width, height: img.placement.height, alpha: img.data }));
        self.coverage.insert(key, m.clone());
        m
    }

    /// Takes the table entries first used since the last call: they travel with the next
    /// transaction.
    pub fn take_defs(&mut self, fonts: &mut Vec<FontDef>, glyphs: &mut Vec<GlyphDef>) {
        fonts.append(&mut self.new_fonts);
        glyphs.append(&mut self.new_glyphs);
    }
}

/// Lets the word cache be probed with a borrowed `(face, &str)`.
trait WordKey {
    fn key(&self) -> (FaceId, &str);
}

impl WordKey for (FaceId, Box<str>) {
    fn key(&self) -> (FaceId, &str) {
        (self.0, &self.1)
    }
}

impl WordKey for (FaceId, &str) {
    fn key(&self) -> (FaceId, &str) {
        (self.0, self.1)
    }
}

impl<'a> std::borrow::Borrow<dyn WordKey + 'a> for (FaceId, Box<str>) {
    fn borrow(&self) -> &(dyn WordKey + 'a) {
        self
    }
}

impl PartialEq for dyn WordKey + '_ {
    fn eq(&self, o: &Self) -> bool {
        self.key() == o.key()
    }
}

impl Eq for dyn WordKey + '_ {}

impl std::hash::Hash for dyn WordKey + '_ {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.key().hash(h);
    }
}

/// Positioned glyphs and lines of a Parley layout.
pub(crate) fn extract(layout: &Layout<u32>, blobs: &[(u64, u32, FaceId)], face: FaceId) -> TextLayout {
    let mut out = TextLayout::default();
    for line in layout.lines() {
        let lm = line.metrics();
        let first = out.glyphs.len() as u32;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let font = run.run().font();
            let key = (font.data.id(), font.index);
            let rf = blobs.iter().find(|b| (b.0, b.1) == key).map_or(face, |b| b.2);
            for g in run.positioned_glyphs() {
                out.glyphs.push(PGlyph { face: rf, gid: g.id as u16, x: g.x, y: g.y });
            }
        }
        let width = lm.advance - lm.trailing_whitespace;
        out.lines.push(LineInfo { top: lm.block_min_coord, height: lm.line_height, baseline: lm.baseline, width, glyphs: (first, out.glyphs.len() as u32) });
        out.width = out.width.max(width);
    }
    out.height = layout.height();
    out
}

/// Whether text can take the word path: no right-to-left or complex-script characters, no
/// bidirectional controls. Latin, Greek, Cyrillic, punctuation, symbols, CJK, Hangul.
pub fn is_word_text(text: &str) -> bool {
    text.chars().all(|c| {
        let u = c as u32;
        u < 0x0590
            || (0x1E00..0x2000).contains(&u)
            || ((0x2000..0x2C00).contains(&u) && !(0x200E..=0x200F).contains(&u) && !(0x202A..=0x202E).contains(&u) && !(0x2066..=0x2069).contains(&u))
            || (0x3000..0xA000).contains(&u)
            || (0xAC00..0xD7B0).contains(&u)
            || (0xF900..0xFB00).contains(&u)
            || (0xFF00..0xFFF0).contains(&u)
    })
}

fn is_cjk(c: char) -> bool {
    let u = c as u32;
    (0x3000..0xA000).contains(&u) || (0xAC00..0xD7B0).contains(&u) || (0xF900..0xFB00).contains(&u) || (0xFF00..0xFFF0).contains(&u)
}

/// Splits a hard line into (word, spaces after it). A break opportunity follows every piece:
/// after a run of spaces, and around each CJK character.
fn pieces(line: &str) -> impl Iterator<Item = (&str, usize)> {
    let mut rest = line;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut end = 0;
        let mut it = rest.char_indices().peekable();
        if let Some(&(_, c)) = it.peek()
            && is_cjk(c)
        {
            end = c.len_utf8();
        } else {
            for (i, c) in rest.char_indices() {
                if c == ' ' || c == '\t' || is_cjk(c) {
                    break;
                }
                end = i + c.len_utf8();
            }
        }
        let word = &rest[..end];
        let after = &rest[end..];
        let spaces = after.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        rest = &after[spaces..];
        Some((word, spaces))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lince_wire::PlainTable;

    pub const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

    pub fn text_sys() -> TextSys {
        let mut db = FontDb::default();
        db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
        let (_, fonts) = PlainTable::new::<FontInstGpu>(256);
        let (_, glyphs) = PlainTable::new::<GlyphInfo>(16384);
        TextSys::new(Arc::new(db), fonts, glyphs).unwrap()
    }

    fn style(size: f32) -> TextStyle {
        TextStyle { face: 0, size, line_height: 1.25, colour: 0xFFFF_FFFF }
    }

    #[test]
    fn pieces_split_at_spaces_and_cjk() {
        let p: Vec<_> = pieces("Buy  oat milk").collect();
        assert_eq!(p, vec![("Buy", 2), ("oat", 1), ("milk", 0)]);
        let p: Vec<_> = pieces("日本語 ok").collect();
        assert_eq!(p, vec![("日", 0), ("本", 0), ("語", 1), ("ok", 0)]);
    }

    #[test]
    fn words_are_shaped_once_and_shared() {
        let mut t = text_sys();
        let a = t.label("Buy milk", &style(14.0), f32::INFINITY);
        let misses = t.stats.word_misses;
        let b = t.label("Buy bread", &style(14.0), f32::INFINITY);
        assert_eq!(t.stats.word_misses, misses + 1, "only 'bread' is new");
        assert_eq!(a.glyphs[..3], b.glyphs[..3], "'Buy' is placed the same");
        // The same words at another size shape nothing (T1).
        let before = t.stats.word_misses;
        let big = t.label("Buy milk", &style(28.0), f32::INFINITY);
        assert_eq!(t.stats.word_misses, before);
        assert!((big.max_content - 2.0 * a.max_content).abs() < 0.01);
    }

    #[test]
    fn the_word_path_agrees_with_parley() {
        let mut t = text_sys();
        for text in ["Buy oat milk", "Call the plumber about the kitchen sink", "Record 0417 — quantity −1", "a  b"] {
            for wrap in [f32::INFINITY, 120.0, 60.0] {
                let s = style(14.0);
                let w = t.label(text, &s, wrap);
                let p = t.paragraph(text, &s, wrap, &[]);
                // Parley positions the spaces too; the word path never draws them.
                let space = t.word(0, " ").glyphs[0].1;
                let pg: Vec<PGlyph> = p.glyphs.iter().copied().filter(|g| g.gid != space).collect();
                assert_eq!(w.lines.len(), p.lines.len(), "{text:?} at {wrap}");
                assert_eq!(w.glyphs.len(), pg.len(), "{text:?} at {wrap}");
                for (a, b) in w.glyphs.iter().zip(&pg) {
                    assert_eq!(a.gid, b.gid);
                    assert!((a.x - b.x).abs() < 0.05 && (a.y - b.y).abs() < 0.05, "{text:?} at {wrap}: {a:?} vs {b:?}");
                }
                assert!((w.height - p.height).abs() < 0.05, "{text:?}: {} vs {}", w.height, p.height);
                assert!((w.max_content - p.max_content).abs() < 0.05, "{text:?}: {} vs {}", w.max_content, p.max_content);
            }
        }
    }

    #[test]
    fn complex_text_goes_to_parley() {
        let mut t = text_sys();
        assert!(!is_word_text("שלום"));
        assert!(is_word_text("naïve café 日本"));
        let before = t.stats.paragraphs;
        t.label("שלום world", &style(14.0), f32::INFINITY);
        assert_eq!(t.stats.paragraphs, before + 1);
    }

    #[test]
    fn glyph_tables_define_each_glyph_once() {
        let mut t = text_sys();
        let l = t.label("aa a", &style(12.0), f32::INFINITY);
        let gid = l.glyphs[0].gid;
        let (s1, vis) = t.glyph_slot(0, gid).unwrap();
        let (s2, _) = t.glyph_slot(0, gid).unwrap();
        assert_eq!(s1, s2);
        assert!(vis);
        assert_eq!(t.new_glyphs.len(), 1);
        let f1 = t.font_inst(0, 12.0);
        assert_eq!(t.font_inst(0, 12.0), f1);
        assert_ne!(t.font_inst(0, 14.0), f1);
        assert_eq!(t.new_fonts.len(), 2);
        let m = t.coverage(0, gid, 12.0, 0).unwrap();
        assert!(m.width > 0 && m.alpha.iter().any(|a| *a > 128));
    }
}
