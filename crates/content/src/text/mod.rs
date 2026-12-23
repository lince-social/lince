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

pub mod area;
pub mod field;
pub mod keys;
pub mod late;
mod select;
pub mod session;
pub mod undo;
#[cfg(test)]
pub(crate) mod whole;

use crate::style::TextStyle;
use lince_wire::gpu::{MAX_FONT_INST, NONE};
use lince_wire::{FontDef, FontInstGpu, GlyphDef, GlyphInfo, TableWriter};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{
    FontContext, FontFamily, FontStyle, FontWeight, Layout, LayoutContext, LineHeight,
    PositionedLayoutItem, StyleProperty,
};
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
    let font = swash::FontRef::from_index(&data, index as usize)
        .ok_or_else(|| "not a font file".to_string())?;
    let units_per_em = font.metrics(&[]).units_per_em;
    if units_per_em == 0 {
        return Err("font without units per em".into());
    }
    Ok(Face {
        data,
        index,
        units_per_em,
    })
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
    /// Colour runs over `glyphs`: `(first, end, colour)`, ascending, from the spans the text was
    /// laid out with; a glyph outside every run has the style's colour.
    pub colours: Vec<(u32, u32, u32)>,
}

/// Colour spans over a text: byte ranges, ascending and not overlapping, each with its colour
/// (`0xAARRGGBB`); text outside every span has the style's colour.
pub type Spans = Arc<[(std::ops::Range<usize>, u32)]>;

/// Byte ranges of a text set in another face of its family: bold, italic or both
/// ([`face_bits`]); a family without that face shows them in its own (C-101).
pub type Faces = Arc<[(std::ops::Range<usize>, u8)]>;

/// What a [`Faces`] range asks for.
pub mod face_bits {
    pub const BOLD: u8 = 1;
    pub const ITALIC: u8 = 2;
}

/// The face bits at byte `b` (ranges may overlap: bold over italic is both).
pub fn faces_at(faces: &[(std::ops::Range<usize>, u8)], b: usize) -> u8 {
    faces
        .iter()
        .filter(|(r, _)| r.contains(&b))
        .fold(0, |a, (_, f)| a | f)
}

/// The colour of the span holding byte `b`, if one does.
pub fn colour_at(spans: &[(std::ops::Range<usize>, u32)], b: usize) -> Option<u32> {
    let i = spans.partition_point(|(r, _)| r.start <= b);
    (i > 0 && b < spans[i - 1].0.end).then(|| spans[i - 1].1)
}

/// Adds glyphs `first..end` in `colour` to `runs`, joined to the last run when they continue it.
fn push_run(runs: &mut Vec<(u32, u32, u32)>, first: u32, end: u32, colour: u32) {
    if first >= end {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.1 == first
        && last.2 == colour
    {
        last.1 = end;
        return;
    }
    runs.push((first, end, colour));
}

/// How a line of monospace text is laid out (a code view's line, a terminal's row): on a grid of
/// cells, column ↔ x by arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mono {
    /// Tab stops every this many columns.
    pub tab: u8,
    /// Only columns `window.0..window.1` get glyphs, and x is measured from column `window.0`:
    /// a line longer than 2 KiB is laid out around the columns the view shows (`05b` §7).
    pub window: (u32, u32),
}

impl Default for Mono {
    fn default() -> Self {
        Mono {
            tab: 4,
            window: (0, u32::MAX),
        }
    }
}

/// One cell's glyph in a terminal's [`CellTable`]: its slot, its font instance (a fallback face
/// has its own), where it sits in its cell (logical px from the cell's left; `y` is the
/// baseline), and a dense index for counting the glyphs a row uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellGlyph {
    pub slot: u32,
    pub font: u32,
    pub x: f32,
    pub y: f32,
    pub id: u32,
}

/// A table from (character, style) to the glyph a terminal cell draws (`02c` §7.2 `cell_glyph`,
/// `05b` §8), for one face at one size: a cell costs a lookup, never shaping. ASCII is an array,
/// anything else a hash lookup; a miss shapes the character once (a wide character centred in
/// its two cells, a fallback face's glyph in its cell). A style is bold (1) and italic (2), each
/// with the family's face of that style when the Program loaded it, else the regular face.
#[derive(Clone, Debug)]
pub struct CellTable {
    pub faces: [FaceId; 4],
    pub size: f32,
    /// A cell's width, logical px.
    pub cw: f32,
    /// The baseline from the top of a row, whole logical px.
    pub baseline: f32,
    /// By `char << 2 | style`: index + 1 in `glyphs`; 0 when not looked up yet.
    ascii: Box<[u32; 512]>,
    /// The plain style's ASCII glyphs as the first four words of their glyph prim — the pen's x
    /// in the cell, its y, the glyph slot's bits, the font instance's bits — so the common cell
    /// is one load and one add ([`CellTable::plain_prim`]). The font word is
    /// [`CellTable::UNSEEN`] until looked up, [`CellTable::NOTHING`] for a character that draws
    /// nothing.
    plain: Box<[[f32; 4]; 128]>,
    other: FxHashMap<(char, u8), u32>,
    glyphs: Vec<Option<CellGlyph>>,
    /// Clusters (a character with marks on it) by text, style and cells: their glyphs' range in
    /// `cluster_glyphs`, shaped once.
    clusters: FxHashMap<(Arc<str>, u8), (u32, u32)>,
    cluster_glyphs: Vec<CellGlyph>,
    /// The dense index of each (font instance, glyph slot), so a row lists a glyph once however
    /// many characters or clusters draw it.
    ids: FxHashMap<(u32, u32), u32>,
    /// Per glyph, the row that last used it (a row lists each glyph it uses once).
    seen: Vec<u32>,
    stamp: u32,
}

impl CellTable {
    pub const UNSEEN: u32 = u32::MAX;
    pub const NOTHING: u32 = u32::MAX - 1;

    /// The first four words of the glyph prim of ASCII `ch` in the plain style (no bold, no
    /// italic), its x in the cell: one load from a dense table, looked up the first time; `None`
    /// for a character that draws nothing.
    #[inline]
    pub fn plain_prim(&mut self, text: &mut TextSys, ch: char) -> Option<[f32; 4]> {
        let e = self.plain[(ch as usize) & 127];
        let font = e[3].to_bits();
        if font < Self::NOTHING {
            return Some(e);
        }
        if font == Self::NOTHING {
            return None;
        }
        self.get(text, ch, 0)
            .map(|g| [g.x, g.y, f32::from_bits(g.slot), f32::from_bits(g.font)])
    }

    /// The glyph of `ch` in `style`, `None` for a character that draws nothing.
    #[inline]
    pub fn get(&mut self, text: &mut TextSys, ch: char, style: u8) -> Option<CellGlyph> {
        let style = style & 3;
        let u = ch as u32;
        let idx = if u < 128 {
            self.ascii[(u as usize) << 2 | style as usize]
        } else {
            self.other.get(&(ch, style)).copied().unwrap_or(0)
        };
        if idx != 0 {
            return self.glyphs[idx as usize - 1];
        }
        self.resolve(text, ch, style)
    }

    #[cold]
    fn resolve(&mut self, text: &mut TextSys, ch: char, style: u8) -> Option<CellGlyph> {
        let face = self.faces[style as usize];
        let k = self.size / REF_SIZE;
        let mc = text.mono_cell(face, ch);
        let g = if mc.visible {
            match text.glyph_slot(mc.face, mc.gid) {
                Some((slot, true)) => {
                    let font = text.font_inst(mc.face, self.size);
                    (font != NONE).then(|| CellGlyph {
                        slot,
                        font,
                        x: mc.dx * k,
                        y: self.baseline + mc.dy * k,
                        id: self.id_of(font, slot),
                    })
                }
                Some((_, false)) => None,
                None => return None,
            }
        } else {
            None
        };
        self.glyphs.push(g);
        let idx = self.glyphs.len() as u32;
        if (ch as u32) < 128 {
            self.ascii[(ch as usize) << 2 | style as usize] = idx;
            if style == 0 {
                self.plain[ch as usize] = match g {
                    Some(g) => [g.x, g.y, f32::from_bits(g.slot), f32::from_bits(g.font)],
                    None => [0.0, 0.0, 0.0, f32::from_bits(Self::NOTHING)],
                };
            }
        } else {
            self.other.insert((ch, style), idx);
        }
        g
    }

    /// Distinct glyphs (font instance, glyph slot) its characters and clusters draw so far.
    pub fn glyph_count(&self) -> usize {
        self.ids.len()
    }

    /// Pushes every glyph it has met, each once, as (font instance, glyph slot).
    pub fn list_glyphs(&self, out: &mut Vec<(u32, u32)>) {
        out.extend(self.ids.keys().copied());
    }

    /// The dense index of (font instance, glyph slot), made the first time.
    fn id_of(&mut self, font: u32, slot: u32) -> u32 {
        let next = self.ids.len() as u32;
        *self.ids.entry((font, slot)).or_insert(next)
    }

    /// The glyphs of a cluster (a character with marks on it, `05b` §8) in `style`, over `cells`
    /// cells: shaped once by its text (Parley places the marks), centred in its cells, then a
    /// lookup. Returns their range for [`CellTable::cluster_glyph`].
    pub fn cluster(
        &mut self,
        text: &mut TextSys,
        cluster: &Arc<str>,
        style: u8,
        cells: u8,
    ) -> std::ops::Range<usize> {
        let style = (style & 3) | ((cells.clamp(1, 2) - 1) << 2);
        if let Some(&(a, b)) = self.clusters.get(&(cluster.clone(), style)) {
            return a as usize..b as usize;
        }
        let face = self.faces[(style & 3) as usize];
        let k = self.size / REF_SIZE;
        let w = text.word(face, cluster);
        let cw0 = text.word(face, "0").advance;
        let dx = (cw0 * (cells.clamp(1, 2)) as f32 - w.advance) * 0.5;
        let a = self.cluster_glyphs.len() as u32;
        for &(f, gid, gx, gy) in w.glyphs.iter() {
            if let Some((slot, true)) = text.glyph_slot(f, gid) {
                let font = text.font_inst(f, self.size);
                if font != NONE {
                    let id = self.id_of(font, slot);
                    self.cluster_glyphs.push(CellGlyph {
                        slot,
                        font,
                        x: (gx + dx) * k,
                        y: self.baseline + gy * k,
                        id,
                    });
                }
            }
        }
        let b = self.cluster_glyphs.len() as u32;
        self.clusters.insert((cluster.clone(), style), (a, b));
        a as usize..b as usize
    }

    /// Glyph `i` of a range [`CellTable::cluster`] gave.
    #[inline]
    pub fn cluster_glyph(&self, i: usize) -> CellGlyph {
        self.cluster_glyphs[i]
    }

    /// Starts a row's list of glyphs used.
    pub fn begin_uses(&mut self) -> u32 {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen.fill(0);
            self.stamp = 1;
        }
        self.stamp
    }

    /// Whether glyph `id` is used for the first time in the row of `stamp`.
    #[inline]
    pub fn first_use(&mut self, id: u32, stamp: u32) -> bool {
        let i = id as usize;
        if i >= self.seen.len() {
            self.seen.resize(i + 1, 0);
        }
        if self.seen[i] == stamp {
            false
        } else {
            self.seen[i] = stamp;
            true
        }
    }

    /// Characters looked up so far.
    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}

/// One character as a monospace cell, in px at [`REF_SIZE`]: its glyph, where it sits in its
/// cells, and how many cells it takes (2 for a wide character, 0 for a combining mark).
#[derive(Clone, Copy, Debug, PartialEq)]
struct MonoCell {
    face: FaceId,
    gid: u16,
    dx: f32,
    dy: f32,
    cells: u8,
    visible: bool,
}

/// The column after character `c` standing at column `col` (tabs every `tab` columns).
#[inline]
pub fn mono_next(c: char, col: u32, tab: u32) -> u32 {
    if (c as u32) < 0x80 {
        return if c == '\t' {
            (col / tab + 1) * tab
        } else {
            col + 1
        };
    }
    if is_combining(c) {
        col
    } else if is_wide(c) {
        col + 2
    } else {
        col + 1
    }
}

/// The most characters of one line given to assistive technology (C-110): a longer line (a
/// minified file's) is cut there.
pub const MAX_ACCESS_CHARS: usize = 4096;

/// The column of byte `b` of a monospace line (tabs every `tab` columns, wide characters two
/// cells): where a caret at `b` stands. Wide characters are known by the East Asian ranges.
pub fn mono_col(text: &str, b: usize, tab: u8) -> u32 {
    let tab = tab.max(1) as u32;
    let mut col = 0u32;
    for (i, c) in text.char_indices() {
        if i >= b {
            break;
        }
        col = mono_next(c, col, tab);
    }
    col
}

/// The byte of `text` at column `col` (the nearest boundary at or before it): where a press at
/// that column puts the caret.
pub fn mono_byte(text: &str, col: u32, tab: u8) -> usize {
    let tab = tab.max(1) as u32;
    let mut c0 = 0u32;
    for (i, c) in text.char_indices() {
        let next = mono_next(c, c0, tab);
        if col < next && (col as f32) < (c0 as f32 + next as f32) * 0.5 {
            return i;
        }
        c0 = next;
        if col < c0 {
            return i + c.len_utf8();
        }
    }
    text.len()
}

/// A character that takes two cells (CJK, Hangul, full-width forms, most emoji).
pub fn is_wide(c: char) -> bool {
    let u = c as u32;
    (0x1100..=0x115F).contains(&u)
        || (0x2E80..=0x303E).contains(&u)
        || (0x3041..=0x33FF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0x4E00..=0x9FFF).contains(&u)
        || (0xA000..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFE30..=0xFE4F).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
        || (0xFFE0..=0xFFE6).contains(&u)
        || (0x1F300..=0x1F64F).contains(&u)
        || (0x1F900..=0x1F9FF).contains(&u)
        || (0x20000..=0x3FFFD).contains(&u)
}

/// A combining mark: drawn over the cell before it, taking none of its own.
pub fn is_combining(c: char) -> bool {
    let u = c as u32;
    (0x0300..=0x036F).contains(&u)
        || (0x1AB0..=0x1AFF).contains(&u)
        || (0x1DC0..=0x1DFF).contains(&u)
        || (0x20D0..=0x20FF).contains(&u)
        || (0xFE00..=0xFE0F).contains(&u)
        || (0xFE20..=0xFE2F).contains(&u)
        || (0xE0100..=0xE01EF).contains(&u)
        || u == 0x200D
}

/// The most words the cache keeps before it starts again (`05b` §1: a cache, never a store).
pub const MAX_WORDS: usize = 50_000;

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
    /// Words with digits composed from cached pieces.
    pub composed_words: u64,
    /// Monospace lines laid out (code views, terminal rows).
    pub mono_lines: u64,
    pub labels: u64,
    pub paragraphs: u64,
    pub glyphs_defined: u64,
    /// Read-only texts whose characters were given to assistive technology (C-110): 0 while no
    /// client is attached.
    pub access_runs: u64,
}

/// The text system of the Content thread.
pub struct TextSys {
    pub db: Arc<FontDb>,
    pub(crate) fcx: FontContext,
    pub(crate) lcx: LayoutContext<u32>,
    scratch: Layout<u32>,
    families: Vec<String>,
    /// Each face's weight and whether it is italic, as registered: shaping names them so Parley
    /// takes exactly that face of its family.
    attrs: Vec<(f32, bool)>,
    /// The face of a family for (face, [`face_bits`]), found once.
    styled: FxHashMap<(FaceId, u8), FaceId>,
    blobs: Vec<(u64, u32, FaceId)>,
    metrics: Vec<Option<FaceMetrics>>,
    words: FxHashMap<(FaceId, Box<str>), Arc<ShapedWord>>,
    /// Characters as monospace cells (the code view and the terminal), at [`REF_SIZE`].
    cells: FxHashMap<(FaceId, char), MonoCell>,
    font_insts: FxHashMap<(FaceId, u32), u32>,
    font_writer: TableWriter<FontInstGpu>,
    font_next: u32,
    glyphs: FxHashMap<(FaceId, u16), (u32, bool)>,
    glyph_writer: TableWriter<GlyphInfo>,
    glyph_next: u32,
    /// Farthest vertical outline from the baseline, in em, over all published slots.
    pub(crate) vertical_em: f32,
    per_face: Vec<u32>,
    scale: ScaleContext,
    coverage: FxHashMap<(FaceId, u16, u32, u8), Option<Arc<Mask>>>,
    pub new_fonts: Vec<FontDef>,
    pub new_glyphs: Vec<GlyphDef>,
    pub stats: TextStats,
    /// The face that comes while running (the CJK face): its loader and whether it was taken
    /// ([`late`]).
    late: late::Late,
}

impl std::fmt::Debug for TextSys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSys")
            .field("families", &self.families)
            .field("words", &self.words.len())
            .finish_non_exhaustive()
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

/// Families Parley falls back to when a run's face lacks a glyph, with the scripts each stands
/// in for: the symbol faces for Latin, common, inherited and Han text, the CJK face for
/// its scripts. Only the families the font database holds are named: a database without them
/// shapes as before. Added by the Program workstream (round 15, its P-93).
const FALLBACK_FAMILIES: &[(&str, &[[u8; 4]])] = &[
    (
        "Noto Sans Symbols2",
        &[*b"Latn", *b"Zyyy", *b"Zinh", *b"Hani"],
    ),
    ("DejaVu Sans", &[*b"Latn", *b"Zyyy", *b"Zinh", *b"Hani"]),
    ("Noto Emoji", &[*b"Latn", *b"Zyyy", *b"Zinh", *b"Hani"]),
    (
        "Noto Sans Mono CJK JP",
        &[
            *b"Hani", *b"Hira", *b"Kana", *b"Hang", *b"Bopo", *b"Zyyy", *b"Zinh",
        ],
    ),
];

impl TextSys {
    /// Registers every face with Parley. No system fonts: layout must not depend on the machine.
    pub fn new(
        db: Arc<FontDb>,
        font_writer: TableWriter<FontInstGpu>,
        glyph_writer: TableWriter<GlyphInfo>,
    ) -> Result<Self, String> {
        let mut fcx = FontContext {
            collection: Collection::new(CollectionOptions {
                shared: false,
                system_fonts: false,
            }),
            source_cache: SourceCache::default(),
        };
        let mut families = Vec::new();
        let mut attrs = Vec::new();
        let mut blobs = Vec::new();
        for (id, face) in db.faces.iter().enumerate() {
            let blob: Blob<u8> = Blob::new(face.data.clone());
            let blob_id = blob.id();
            let registered = fcx.collection.register_fonts(blob, None);
            let Some((family, infos)) = registered.first() else {
                return Err(format!("face {id} could not be registered"));
            };
            families.push(
                fcx.collection
                    .family_name(*family)
                    .ok_or_else(|| format!("face {id} has no family name"))?
                    .to_owned(),
            );
            let info = infos
                .iter()
                .find(|i| i.index() == face.index)
                .or(infos.first());
            attrs.push(info.map_or((400.0, false), |i| {
                (i.weight().value(), !matches!(i.style(), FontStyle::Normal))
            }));
            blobs.push((blob_id, face.index, id as FaceId));
        }
        // Parley selects GenericFamily::Emoji for whole emoji clusters (including
        // skin tones and ZWJ sequences), independent of the surrounding script.
        if let Some(emoji) = fcx.collection.family_id("Noto Emoji") {
            fcx.collection
                .set_generic_families(parley::fontique::GenericFamily::Emoji, [emoji].into_iter());
        }
        for (family, tags) in FALLBACK_FAMILIES {
            if let Some(id) = fcx.collection.family_id(family) {
                for tag in *tags {
                    fcx.collection.append_fallbacks(
                        parley::fontique::Script::from_bytes(*tag),
                        std::iter::once(id),
                    );
                }
            }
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
            attrs,
            styled: FxHashMap::default(),
            blobs,
            metrics: vec![None; n],
            words: FxHashMap::default(),
            cells: FxHashMap::default(),
            font_insts: FxHashMap::default(),
            font_writer,
            font_next,
            glyphs: FxHashMap::default(),
            glyph_writer,
            glyph_next,
            vertical_em: 0.0,
            per_face: vec![0; n],
            scale: ScaleContext::new(),
            coverage: FxHashMap::default(),
            new_fonts: Vec::new(),
            new_glyphs: Vec::new(),
            stats: TextStats::default(),
            late: late::Late::default(),
        })
    }

    /// Family name Parley knows a face by.
    pub fn family(&self, face: FaceId) -> &str {
        self.families.get(face as usize).map_or("", |s| s.as_str())
    }

    /// The face of `face`'s family that [`face_bits`] `bits` ask for: bold (weight 600 and up),
    /// italic, or both; without the exact face, bold is kept before italic; without either, the
    /// face itself (C-101). Found once per (face, bits).
    pub fn styled_face(&mut self, face: FaceId, bits: u8) -> FaceId {
        let bits = bits & (face_bits::BOLD | face_bits::ITALIC);
        if bits == 0 {
            return face;
        }
        if let Some(&f) = self.styled.get(&(face, bits)) {
            return f;
        }
        let find = |bold: bool, italic: bool| -> Option<FaceId> {
            let fam = self.families.get(face as usize)?;
            let base = self.attrs.get(face as usize).map_or(400.0, |a| a.0);
            let want = if bold { base.max(700.0) } else { base };
            (0..self.families.len())
                .filter(|&i| {
                    &self.families[i] == fam
                        && self.attrs[i].1 == italic
                        && (self.attrs[i].0 >= 600.0) == (bold || base >= 600.0)
                })
                .min_by(|&a, &b| {
                    (self.attrs[a].0 - want)
                        .abs()
                        .total_cmp(&(self.attrs[b].0 - want).abs())
                })
                .map(|i| i as FaceId)
        };
        let (bold, italic) = (bits & face_bits::BOLD != 0, bits & face_bits::ITALIC != 0);
        let f = find(bold, italic)
            .or_else(|| {
                if bold && italic {
                    find(true, false).or_else(|| find(false, true))
                } else {
                    None
                }
            })
            .unwrap_or(face);
        self.styled.insert((face, bits), f);
        f
    }

    /// The style properties that make Parley take exactly `face`: its family, weight and slant.
    fn face_props(&self, face: FaceId) -> (String, FontWeight, FontStyle) {
        let fam = self
            .families
            .get(face as usize)
            .cloned()
            .unwrap_or_default();
        let (w, italic) = self
            .attrs
            .get(face as usize)
            .copied()
            .unwrap_or((400.0, false));
        (
            fam,
            FontWeight::new(w),
            if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
        )
    }

    fn face_of_run(&self, font: &parley::FontData, fallback: FaceId) -> FaceId {
        let key = (font.data.id(), font.index);
        self.blobs
            .iter()
            .find(|b| (b.0, b.1) == key)
            .map_or(fallback, |b| b.2)
    }

    /// Words in the cache.
    pub fn cached_words(&self) -> usize {
        self.words.len()
    }

    fn face_metrics(&mut self, face: FaceId) -> FaceMetrics {
        if let Some(m) = self.metrics.get(face as usize).copied().flatten() {
            return m;
        }
        let (fam, weight, slant) = self.face_props(face);
        let mut b = self.lcx.ranged_builder(&mut self.fcx, "x", 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&fam)));
        b.push_default(StyleProperty::FontWeight(weight));
        b.push_default(StyleProperty::FontStyle(slant));
        b.push_default(StyleProperty::FontSize(REF_SIZE));
        b.build_into(&mut self.scratch, "x");
        self.scratch.break_all_lines(None);
        let m = self.scratch.lines().next().map_or(
            FaceMetrics {
                ascent: REF_SIZE * 0.8,
                descent: REF_SIZE * 0.2,
            },
            |l| {
                let lm = l.metrics();
                FaceMetrics {
                    ascent: lm.ascent,
                    descent: lm.descent,
                }
            },
        );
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
        self.note_late(word);
        if self.words.len() >= MAX_WORDS {
            self.words.clear();
        }
        let (fam, weight, slant) = self.face_props(face);
        let mut b = self.lcx.ranged_builder(&mut self.fcx, word, 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&fam)));
        b.push_default(StyleProperty::FontWeight(weight));
        b.push_default(StyleProperty::FontStyle(slant));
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
        let w = Arc::new(ShapedWord {
            glyphs: glyphs.into_boxed_slice(),
            advance,
        });
        self.words.insert((face, word.into()), w.clone());
        w
    }

    /// A word as the label path places it. A word with digits (a number, a file name, an id,
    /// a date) is composed from cached pieces: each digit, and the runs between digits, so a
    /// list of ever-new numbers shapes nothing new after its first rows (kerning across those
    /// joins is the price). Other words are shaped whole.
    fn placed_word(&mut self, face: FaceId, word: &str) -> Arc<ShapedWord> {
        if !word.bytes().any(|b| b.is_ascii_digit()) || word.len() < 2 {
            return self.word(face, word);
        }
        self.stats.composed_words += 1;
        self.compose(face, word, &[]).0
    }

    /// A word set from pieces shaped one by one and placed side by side: cut before and after
    /// every digit and at `cuts` (byte offsets inside the word: where a colour changes).
    /// Returns the word and, per piece, its first byte and its first glyph.
    fn compose(
        &mut self,
        face: FaceId,
        word: &str,
        cuts: &[usize],
    ) -> (Arc<ShapedWord>, smallvec::SmallVec<[(u32, u32); 8]>) {
        self.compose_faced(word, cuts, &[(0, face)])
    }

    /// As [`TextSys::compose`], each piece shaped in the face of the last of `faces` (byte offset
    /// inside the word, face) that starts at or before it; a face changes only at a cut.
    fn compose_faced(
        &mut self,
        word: &str,
        cuts: &[usize],
        faces: &[(usize, FaceId)],
    ) -> (Arc<ShapedWord>, smallvec::SmallVec<[(u32, u32); 8]>) {
        let mut at: smallvec::SmallVec<[usize; 16]> = cuts.iter().copied().collect();
        for (i, b) in word.bytes().enumerate() {
            if b.is_ascii_digit() {
                at.push(i);
                at.push(i + 1);
            }
        }
        at.retain(|c| *c > 0 && *c < word.len() && word.is_char_boundary(*c));
        at.sort_unstable();
        at.dedup();
        let mut glyphs = Vec::new();
        let mut pieces = smallvec::SmallVec::new();
        let mut x = 0.0f32;
        let mut start = 0;
        for end in at.into_iter().chain(std::iter::once(word.len())) {
            pieces.push((start as u32, glyphs.len() as u32));
            let face = faces
                .iter()
                .rev()
                .find(|(s, _)| *s <= start)
                .or(faces.first())
                .map_or(0, |f| f.1);
            let w = self.word(face, &word[start..end]);
            glyphs.extend(w.glyphs.iter().map(|&(f, g, gx, gy)| (f, g, x + gx, gy)));
            x += w.advance;
            start = end;
        }
        (
            Arc::new(ShapedWord {
                glyphs: glyphs.into_boxed_slice(),
                advance: x,
            }),
            pieces,
        )
    }

    /// The width of one monospace cell of `face` at `size` (the advance of its "0").
    pub fn cell_width(&mut self, face: FaceId, size: f32) -> f32 {
        self.word(face, "0").advance * size / REF_SIZE
    }

    /// An empty [`CellTable`] for terminal rows of `line_h` logical px in `style`: the baseline
    /// in whole px, centred in the row as a monospace line's.
    pub fn cell_table(&mut self, style: &TextStyle, line_h: f32) -> CellTable {
        let k = style.size / REF_SIZE;
        let m = self.face_metrics(style.face);
        let (ascent, descent) = (m.ascent * k, m.descent * k);
        let baseline = ((line_h - (ascent + descent)) * 0.5 + ascent).round();
        let cw = self.word(style.face, "0").advance * k;
        let f = style.face;
        let faces = [
            f,
            self.styled_face(f, face_bits::BOLD),
            self.styled_face(f, face_bits::ITALIC),
            self.styled_face(f, face_bits::BOLD | face_bits::ITALIC),
        ];
        CellTable {
            faces,
            size: style.size,
            cw,
            baseline,
            ascii: Box::new([0; 512]),
            plain: Box::new([[0.0, 0.0, 0.0, f32::from_bits(CellTable::UNSEEN)]; 128]),
            other: FxHashMap::default(),
            glyphs: Vec::new(),
            clusters: FxHashMap::default(),
            cluster_glyphs: Vec::new(),
            ids: FxHashMap::default(),
            seen: Vec::new(),
            stamp: 0,
        }
    }

    fn mono_cell(&mut self, face: FaceId, c: char) -> MonoCell {
        if let Some(m) = self.cells.get(&(face, c)) {
            return *m;
        }
        let cw = self.word(face, "0").advance;
        let mut buf = [0u8; 4];
        let w = self.word(face, c.encode_utf8(&mut buf));
        let cells = mono_next(c, 0, 1) as u8;
        let m = match w.glyphs.first() {
            Some(&(f, gid, gx, gy)) => MonoCell {
                face: f,
                gid,
                dx: gx + (cw * cells.max(1) as f32 - w.advance) * 0.5,
                dy: gy,
                cells,
                visible: true,
            },
            None => MonoCell {
                face,
                gid: 0,
                dx: 0.0,
                dy: 0.0,
                cells,
                visible: false,
            },
        };
        self.cells.insert((face, c), m);
        m
    }

    /// Lays out one line of monospace text on a grid of cells (a code view's line, a terminal's
    /// row, `05b` §7–8): a character takes one cell, a wide one two, a tab runs to the next
    /// stop, a combining mark sits on the cell before it. Nothing is shaped beyond one
    /// character at a time, once; column ↔ x is arithmetic. `spans` colour bytes of the line.
    pub fn mono_line(
        &mut self,
        text: &str,
        style: &TextStyle,
        spans: &[(std::ops::Range<usize>, u32)],
        mono: Mono,
    ) -> TextLayout {
        self.stats.mono_lines += 1;
        let k = style.size / REF_SIZE;
        let m = self.face_metrics(style.face);
        let (ascent, descent) = (m.ascent * k, m.descent * k);
        let line_h = style.size * style.line_height;
        let baseline = (line_h - (ascent + descent)) * 0.5 + ascent;
        let cw = self.word(style.face, "0").advance * k;
        let tab = mono.tab.max(1) as u32;
        let (w0, w1) = mono.window;
        let mut out = TextLayout {
            wrap: f32::INFINITY,
            ..Default::default()
        };
        let mut col = 0u32;
        let mut last_col = 0u32;
        for (b, c) in text.char_indices() {
            if col >= w1 {
                break;
            }
            let next = mono_next(c, col, tab);
            if c == ' ' || c == '\t' {
                col = next;
                continue;
            }
            let at = if next == col { last_col } else { col };
            let span = (next - col).max(1);
            if at + span > w0 && at < w1 {
                let cell = self.mono_cell(style.face, c);
                if cell.visible {
                    let x = (at as f32 - w0 as f32) * cw + cell.dx * k;
                    let g = out.glyphs.len() as u32;
                    out.glyphs.push(PGlyph {
                        face: cell.face,
                        gid: cell.gid,
                        x,
                        y: baseline + cell.dy * k,
                    });
                    if !spans.is_empty()
                        && let Some(colour) = colour_at(spans, b)
                    {
                        push_run(&mut out.colours, g, g + 1, colour);
                    }
                }
            }
            if next > col {
                last_col = col;
                col = next;
            }
        }
        let width = (col.min(w1).saturating_sub(w0)) as f32 * cw;
        out.lines.push(LineInfo {
            top: 0.0,
            height: line_h,
            baseline,
            width,
            glyphs: (0, out.glyphs.len() as u32),
        });
        out.width = width;
        out.height = line_h;
        out.max_content = width;
        out.min_content = width;
        out
    }

    /// Lays out a label: one style, no editing (`05b` §1, `02c` §7.2 "Paragraph creation").
    pub fn label(&mut self, text: &str, style: &TextStyle, wrap: f32) -> TextLayout {
        self.label_spans(text, style, wrap, &[])
    }

    /// Lays out a label whose `spans` have colours of their own (syntax colours, a link, a
    /// match): the word path still, a word that changes colour inside set from its pieces.
    pub fn label_spans(
        &mut self,
        text: &str,
        style: &TextStyle,
        wrap: f32,
        spans: &[(std::ops::Range<usize>, u32)],
    ) -> TextLayout {
        self.label_styled(text, style, wrap, spans, &[])
    }

    /// As [`TextSys::label_spans`], with ranges in other faces of the family ([`Faces`]): a word
    /// shaped in its face, a word whose face changes inside it set from its pieces (C-101).
    pub fn label_styled(
        &mut self,
        text: &str,
        style: &TextStyle,
        wrap: f32,
        spans: &[(std::ops::Range<usize>, u32)],
        faces: &[(std::ops::Range<usize>, u8)],
    ) -> TextLayout {
        if !is_word_text(text) {
            return self.paragraph_styled(text, style, wrap, spans, faces);
        }
        self.stats.labels += 1;
        let k = style.size / REF_SIZE;
        let m = self.face_metrics(style.face);
        let (ascent, descent) = (m.ascent * k, m.descent * k);
        let line_h = style.size * style.line_height;
        let base_off = (line_h - (ascent + descent)) * 0.5 + ascent;
        let space = self.word(style.face, " ").advance * k;
        let mut out = TextLayout {
            wrap,
            ..Default::default()
        };
        let mut top = 0.0f32;
        for hard in text.split('\n') {
            let mut x = 0.0f32;
            let mut line_w = 0.0f32;
            let mut unwrapped = 0.0f32;
            let mut first_glyph = out.glyphs.len() as u32;
            let mut line_has_word = false;
            let mut pending_space = 0.0f32;
            for (word, spaces) in pieces(hard) {
                let off = word.as_ptr() as usize - text.as_ptr() as usize;
                let mut parts: smallvec::SmallVec<[(u32, u32); 8]> = smallvec::SmallVec::new();
                let sw = if word.is_empty() {
                    None
                } else if !spans.is_empty() || !faces.is_empty() {
                    let inside = |c: &usize| *c > off && *c < off + word.len();
                    let mut cuts: smallvec::SmallVec<[usize; 4]> = spans
                        .iter()
                        .flat_map(|(r, _)| [r.start, r.end])
                        .filter(inside)
                        .map(|c| c - off)
                        .collect();
                    let face_cuts: smallvec::SmallVec<[usize; 4]> = faces
                        .iter()
                        .flat_map(|(r, _)| [r.start, r.end])
                        .filter(inside)
                        .map(|c| c - off)
                        .collect();
                    let first = self.styled_face(style.face, faces_at(faces, off));
                    if cuts.is_empty() && face_cuts.is_empty() {
                        Some(self.placed_word(first, word))
                    } else {
                        let mut at: smallvec::SmallVec<[(usize, FaceId); 4]> =
                            smallvec::smallvec![(0, first)];
                        for &c in &face_cuts {
                            at.push((c, self.styled_face(style.face, faces_at(faces, off + c))));
                        }
                        at.sort_unstable_by_key(|a| a.0);
                        cuts.extend(face_cuts);
                        let (w, p) = self.compose_faced(word, &cuts, &at);
                        parts = p;
                        Some(w)
                    }
                } else {
                    Some(self.placed_word(style.face, word))
                };
                let ww = sw.as_ref().map_or(0.0, |w| w.advance * k);
                unwrapped += pending_space + ww;
                if line_has_word && x + pending_space + ww > wrap + 0.01 {
                    out.lines.push(LineInfo {
                        top,
                        height: line_h,
                        baseline: top + base_off,
                        width: line_w,
                        glyphs: (first_glyph, out.glyphs.len() as u32),
                    });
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
                    let g0 = out.glyphs.len() as u32;
                    let g1 = g0 + sw.glyphs.len() as u32;
                    if !spans.is_empty() {
                        if parts.is_empty() {
                            if let Some(c) = colour_at(spans, off) {
                                push_run(&mut out.colours, g0, g1, c);
                            }
                        } else {
                            for (k, &(b, g)) in parts.iter().enumerate() {
                                let end = parts.get(k + 1).map_or(g1, |p| g0 + p.1);
                                if let Some(c) = colour_at(spans, off + b as usize) {
                                    push_run(&mut out.colours, g0 + g, end, c);
                                }
                            }
                        }
                    }
                    let baseline = top + base_off;
                    for &(face, gid, gx, gy) in sw.glyphs.iter() {
                        let px = x + gx * k;
                        if line_has_word
                            && px + 0.5 > wrap
                            && x > 0.0
                            && ww > wrap
                            && px > 0.0
                            && gx > 0.0
                        {
                            out.lines.push(LineInfo {
                                top,
                                height: line_h,
                                baseline,
                                width: line_w,
                                glyphs: (first_glyph, out.glyphs.len() as u32),
                            });
                            top += line_h;
                            x -= px;
                            line_w = 0.0;
                            first_glyph = out.glyphs.len() as u32;
                        }
                        let baseline = top + base_off;
                        out.glyphs.push(PGlyph {
                            face,
                            gid,
                            x: x + gx * k,
                            y: baseline + gy * k,
                        });
                    }
                    x += ww;
                    line_w = x;
                    line_has_word = true;
                }
                pending_space = spaces as f32 * space;
            }
            out.max_content = out.max_content.max(unwrapped);
            out.lines.push(LineInfo {
                top,
                height: line_h,
                baseline: top + base_off,
                width: line_w,
                glyphs: (first_glyph, out.glyphs.len() as u32),
            });
            top += line_h;
        }
        out.width = out.lines.iter().fold(0.0f32, |a, l| a.max(l.width));
        out.height = top;
        out
    }

    /// Lays out text with Parley: several styles, any script. `spans` are byte ranges with
    /// their own colour.
    pub fn paragraph(
        &mut self,
        text: &str,
        style: &TextStyle,
        wrap: f32,
        spans: &[(std::ops::Range<usize>, u32)],
    ) -> TextLayout {
        self.paragraph_styled(text, style, wrap, spans, &[])
    }

    /// As [`TextSys::paragraph`], with ranges in other faces of the family: Parley takes the
    /// family's face of that weight and slant.
    pub fn paragraph_styled(
        &mut self,
        text: &str,
        style: &TextStyle,
        wrap: f32,
        spans: &[(std::ops::Range<usize>, u32)],
        faces: &[(std::ops::Range<usize>, u8)],
    ) -> TextLayout {
        self.stats.paragraphs += 1;
        self.parley_into_scratch(text, style, spans, faces);
        let widths = self.scratch.calculate_content_widths();
        self.scratch
            .break_all_lines(if wrap.is_finite() { Some(wrap) } else { None });
        let mut out = extract(&self.scratch, &self.blobs, style.face, style.colour);
        out.max_content = widths.max;
        out.min_content = widths.min;
        out.wrap = wrap;
        out
    }

    /// The characters of a read-only text for assistive technology (C-110): Parley lays it out
    /// as it is shown — its style and faces, broken at the width it was — and each span of one
    /// style becomes a `TextRun` child of `parent` with every character's length, position and
    /// width and where its words start, placed from `origin` (the text box's top-left in the
    /// item's space). Called only while a client is attached (`02f` X2).
    #[allow(
        clippy::too_many_arguments,
        reason = "the text as it is laid out, and where its runs go"
    )]
    pub fn access_runs(
        &mut self,
        text: &str,
        style: &TextStyle,
        wrap: f32,
        faces: &[(std::ops::Range<usize>, u8)],
        update: &mut accesskit::TreeUpdate,
        parent: &mut accesskit::Node,
        next_id: impl FnMut() -> accesskit::NodeId,
        origin: [f32; 2],
    ) {
        self.stats.access_runs += 1;
        self.parley_into_scratch(text, style, &[], faces);
        self.scratch
            .break_all_lines(if wrap.is_finite() { Some(wrap) } else { None });
        let mut acc = parley::LayoutAccessibility::default();
        acc.build_nodes(
            text,
            &self.scratch,
            update,
            parent,
            next_id,
            f64::from(origin[0]),
            f64::from(origin[1]),
            |_, _| {},
        );
    }

    /// The byte of `text` whose character is drawn at point `p` (logical px from the text box's
    /// top-left), with the text laid out as it is shown — its style and faces, broken at `wrap`
    /// —; none where no character is drawn (past a line's end, under the last line). For a press
    /// on read-only text (a link inside a paragraph): Parley lays the text out again, as
    /// [`TextSys::access_runs`] does, so a label keeps nothing for it and the layout paths are
    /// untouched.
    pub fn byte_at(
        &mut self,
        text: &str,
        style: &TextStyle,
        wrap: f32,
        faces: &[(std::ops::Range<usize>, u8)],
        p: [f32; 2],
    ) -> Option<usize> {
        if text.is_empty() || p[0] < 0.0 || p[1] < 0.0 {
            return None;
        }
        self.parley_into_scratch(text, style, &[], faces);
        self.scratch
            .break_all_lines(if wrap.is_finite() { Some(wrap) } else { None });
        if p[1] >= self.scratch.height() {
            return None;
        }
        let (cluster, _) = parley::Cluster::from_point_exact(&self.scratch, p[0], p[1])?;
        Some(cluster.text_range().start)
    }

    /// The characters of a monospace line for assistive technology (C-110), where
    /// [`TextSys::mono_line`] puts them on the cell grid — a character one cell, a wide one two, a
    /// tab to the next stop, a combining mark on the cell before it — as `TextRun` children of
    /// `parent` of at most 255 characters each, from `origin` (the line box's top-left), the
    /// window's first column at x 0. A word starts at a letter, digit or `_` after anything else.
    /// At most [`MAX_ACCESS_CHARS`] characters of a line are given.
    #[allow(
        clippy::too_many_arguments,
        reason = "the line as it is laid out, and where its runs go"
    )]
    pub fn mono_access_runs(
        &mut self,
        text: &str,
        style: &TextStyle,
        mono: Mono,
        update: &mut accesskit::TreeUpdate,
        parent: &mut accesskit::Node,
        mut next_id: impl FnMut() -> accesskit::NodeId,
        origin: [f32; 2],
    ) {
        self.stats.access_runs += 1;
        let k = style.size / REF_SIZE;
        let cw = self.word(style.face, "0").advance * k;
        let line_h = style.size * style.line_height;
        let tab = mono.tab.max(1) as u32;
        let w0 = mono.window.0 as f32;
        let mut chars: Vec<(usize, u8, f32, f32, bool)> =
            Vec::with_capacity(text.len().min(MAX_ACCESS_CHARS));
        let (mut col, mut last_col, mut in_word) = (0u32, 0u32, false);
        for (b, c) in text.char_indices().take(MAX_ACCESS_CHARS) {
            let next = mono_next(c, col, tab);
            let (at, span) = if next == col {
                (last_col, 0)
            } else {
                (col, next - col)
            };
            let word = c.is_alphanumeric() || c == '_';
            chars.push((
                b,
                c.len_utf8() as u8,
                (at as f32 - w0) * cw,
                span as f32 * cw,
                word && !in_word,
            ));
            in_word = word;
            if next > col {
                last_col = col;
                col = next;
            }
        }
        let mut prev: Option<accesskit::NodeId> = None;
        let mut runs: Vec<(accesskit::NodeId, accesskit::Node)> = Vec::new();
        for chunk in chars.chunks(255) {
            let (Some(first), Some(last)) = (chunk.first(), chunk.last()) else {
                continue;
            };
            let id = next_id();
            let mut node = accesskit::Node::new(accesskit::Role::TextRun);
            let x0 = first.2;
            node.set_bounds(accesskit::Rect {
                x0: f64::from(origin[0] + x0),
                y0: f64::from(origin[1]),
                x1: f64::from(origin[0] + (last.2 + last.3).max(x0)),
                y1: f64::from(origin[1] + line_h),
            });
            node.set_text_direction(accesskit::TextDirection::LeftToRight);
            node.set_value(&text[first.0..last.0 + last.1 as usize]);
            node.set_character_lengths(chunk.iter().map(|c| c.1).collect::<Vec<u8>>());
            node.set_character_positions(chunk.iter().map(|c| c.2 - x0).collect::<Vec<f32>>());
            node.set_character_widths(chunk.iter().map(|c| c.3).collect::<Vec<f32>>());
            node.set_word_starts(
                chunk
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.4)
                    .map(|(i, _)| i as u8)
                    .collect::<Vec<u8>>(),
            );
            if let Some(p) = prev {
                node.set_previous_on_line(p);
                if let Some((_, pn)) = runs.last_mut() {
                    pn.set_next_on_line(id);
                }
            }
            prev = Some(id);
            runs.push((id, node));
        }
        for (id, node) in runs {
            parent.push_child(id);
            update.nodes.push((id, node));
        }
    }

    /// Builds `text` with Parley into the scratch layout, unbroken: the family of `style.face`,
    /// its size, line height and colour, `spans`' colours and `faces`' weights and slants.
    fn parley_into_scratch(
        &mut self,
        text: &str,
        style: &TextStyle,
        spans: &[(std::ops::Range<usize>, u32)],
        faces: &[(std::ops::Range<usize>, u8)],
    ) {
        self.note_late(text);
        let fam = self
            .families
            .get(style.face as usize)
            .cloned()
            .unwrap_or_default();
        let mut b = self.lcx.ranged_builder(&mut self.fcx, text, 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&fam)));
        b.push_default(StyleProperty::FontSize(style.size));
        b.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
            style.line_height,
        )));
        b.push_default(StyleProperty::Brush(style.colour));
        for (r, c) in spans {
            b.push(StyleProperty::Brush(*c), r.clone());
        }
        for (r, f) in faces {
            if f & face_bits::BOLD != 0 {
                b.push(StyleProperty::FontWeight(FontWeight::BOLD), r.clone());
            }
            if f & face_bits::ITALIC != 0 {
                b.push(StyleProperty::FontStyle(FontStyle::Italic), r.clone());
            }
        }
        b.build_into(&mut self.scratch, text);
    }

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
        if self
            .font_writer
            .write(
                id,
                &FontInstGpu {
                    size,
                    inv_upem: 1.0 / upem as f32,
                    face: face as u32,
                    flags: 0,
                },
            )
            .is_err()
        {
            return NONE;
        }
        self.font_next += 1;
        self.font_insts.insert((face, size.to_bits()), id);
        self.new_fonts.push(FontDef {
            font_inst: id,
            face,
            size,
        });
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
        self.glyph_writer
            .write(
                slot,
                &GlyphInfo {
                    curves_at: NONE,
                    bands_at: NONE,
                    bbox,
                    g_local,
                },
            )
            .ok()?;
        self.per_face[face as usize] += 1;
        self.glyph_next += 1;
        let upem = self.db.face(face).map_or(1000, |f| f.units_per_em);
        let extent = f32::from(bbox[1]).abs().max(f32::from(bbox[3]).abs());
        self.vertical_em = self.vertical_em.max(extent / f32::from(upem));
        let visible = bbox[2] > bbox[0] && bbox[3] > bbox[1];
        self.glyphs.insert((face, gid), (slot, visible));
        self.new_glyphs.push(GlyphDef {
            slot,
            face,
            gid,
            g_local,
        });
        self.stats.glyphs_defined += 1;
        Some((slot, visible))
    }

    /// The (face, glyph id) of a glyph slot: the reverse of [`TextSys::glyph_slot`].
    pub fn glyph_of_slot(&self, slot: u32) -> Option<(FaceId, u16)> {
        self.glyphs
            .iter()
            .find(|(_, v)| v.0 == slot)
            .map(|(k, _)| *k)
    }

    /// Face and size of a font instance.
    pub fn font_of_inst(&self, inst: u32) -> Option<(FaceId, f32)> {
        self.font_insts
            .iter()
            .find(|(_, v)| **v == inst)
            .map(|(k, _)| (k.0, f32::from_bits(k.1)))
    }

    fn glyph_bbox(&mut self, face: FaceId, gid: u16) -> [i16; 4] {
        let Some(f) = self.db.face(face) else {
            return [0; 4];
        };
        let Some(font) = swash::FontRef::from_index(&f.data, f.index as usize) else {
            return [0; 4];
        };
        let mut scaler = self
            .scale
            .builder(font)
            .size(f.units_per_em as f32)
            .hint(false)
            .build();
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
        let f = self.db.face(face)?;
        let font = swash::FontRef::from_index(&f.data, f.index as usize)?;
        let mut scaler = self.scale.builder(font).size(ppem).hint(true).build();
        let img = Render::new(&[Source::Outline, Source::Bitmap(StrikeWith::BestFit)])
            .format(Format::Alpha)
            .offset(Vector::new(bin as f32 * 0.25, 0.0))
            .render(&mut scaler, gid);
        let m = img.map(|img| {
            Arc::new(Mask {
                left: img.placement.left,
                top: img.placement.top,
                width: img.placement.width,
                height: img.placement.height,
                alpha: img.data,
            })
        });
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
pub(crate) fn extract(
    layout: &Layout<u32>,
    blobs: &[(u64, u32, FaceId)],
    face: FaceId,
    colour: u32,
) -> TextLayout {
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
            let rf = blobs
                .iter()
                .find(|b| (b.0, b.1) == key)
                .map_or(face, |b| b.2);
            let g0 = out.glyphs.len() as u32;
            for g in run.positioned_glyphs() {
                out.glyphs.push(PGlyph {
                    face: rf,
                    gid: g.id as u16,
                    x: g.x,
                    y: g.y,
                });
            }
            let brush = run.style().brush;
            if brush != colour {
                push_run(&mut out.colours, g0, out.glyphs.len() as u32, brush);
            }
        }
        let width = lm.advance - lm.trailing_whitespace;
        out.lines.push(LineInfo {
            top: lm.block_min_coord,
            height: lm.line_height,
            baseline: lm.baseline,
            width,
            glyphs: (first, out.glyphs.len() as u32),
        });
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
            || ((0x2000..0x2C00).contains(&u)
                && !(0x200E..=0x200F).contains(&u)
                && !(0x202A..=0x202E).contains(&u)
                && !(0x2066..=0x2069).contains(&u))
            || (0x3000..0xA000).contains(&u)
            || (0xAC00..0xD7B0).contains(&u)
            || (0xF900..0xFB00).contains(&u)
            || (0xFF00..0xFFF0).contains(&u)
    })
}

fn is_cjk(c: char) -> bool {
    let u = c as u32;
    (0x3000..0xA000).contains(&u)
        || (0xAC00..0xD7B0).contains(&u)
        || (0xF900..0xFB00).contains(&u)
        || (0xFF00..0xFFF0).contains(&u)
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
        let spaces = after
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .count();
        rest = &after[spaces..];
        Some((word, spaces))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lince_wire::PlainTable;

    // The prebuilt harness may run on another host. Keep every face
    // with the tests, including the fonts used for styled runs.
    macro_rules! lato {
        ($face:literal) => {
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../institute/assets/fonts/Lato/Lato-",
                $face,
                ".ttf"
            ))
        };
    }

    pub const LATO: &[u8] = lato!("Regular");

    pub fn text_sys() -> TextSys {
        let mut db = FontDb::default();
        db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
        let (_, fonts) = PlainTable::new::<FontInstGpu>(256);
        let (_, glyphs) = PlainTable::new::<GlyphInfo>(16384);
        TextSys::new(Arc::new(db), fonts, glyphs).unwrap()
    }

    fn style(size: f32) -> TextStyle {
        TextStyle {
            face: 0,
            size,
            line_height: 1.25,
            colour: 0xFFFF_FFFF,
        }
    }

    /// Lato's regular, bold, italic and bold italic faces, as faces 0–3.
    fn family_sys() -> TextSys {
        let mut db = FontDb::default();
        for face in [LATO, lato!("Bold"), lato!("Italic"), lato!("BoldItalic")] {
            db.push(face_from_bytes(Arc::new(face.to_vec()), 0).unwrap());
        }
        let (_, fonts) = PlainTable::new::<FontInstGpu>(256);
        let (_, glyphs) = PlainTable::new::<GlyphInfo>(16384);
        TextSys::new(Arc::new(db), fonts, glyphs).unwrap()
    }

    /// Bold and italic ranges are set in the family's own faces (C-101): a whole word in its
    /// face, a face changing inside a word from its pieces, on the word path and on Parley's; a
    /// family without the face keeps its own.
    #[test]
    fn faces_set_bold_and_italic_in_the_familys_faces() {
        use face_bits::{BOLD, ITALIC};
        let mut t = family_sys();
        assert_eq!(
            (
                t.styled_face(0, BOLD),
                t.styled_face(0, ITALIC),
                t.styled_face(0, BOLD | ITALIC)
            ),
            (1, 2, 3)
        );
        let st = style(14.0);
        let text = "plain bold soft both";
        let faces = [(6..10, BOLD), (11..15, ITALIC), (16..20, BOLD | ITALIC)];
        let l = t.label_styled(text, &st, f32::INFINITY, &[], &faces);
        let per_word: Vec<Vec<FaceId>> = [(0, 5), (5, 9), (9, 13), (13, 17)]
            .iter()
            .map(|&(a, b)| l.glyphs[a..b].iter().map(|g| g.face).collect())
            .collect();
        assert_eq!(
            per_word,
            vec![vec![0; 5], vec![1; 4], vec![2; 4], vec![3; 4]],
            "each word in its face"
        );
        let (bold, regular) = (
            t.label_styled("bold", &st, f32::INFINITY, &[], &[(0..4, BOLD)])
                .width,
            t.label("bold", &st, f32::INFINITY).width,
        );
        assert!(
            bold > regular + 0.5,
            "bold letters are wider: {bold} vs {regular}"
        );
        let w = t.label_styled("unbelievable", &st, f32::INFINITY, &[], &[(4..12, BOLD)]);
        let faces_of: Vec<FaceId> = w.glyphs.iter().map(|g| g.face).collect();
        assert_eq!(faces_of, [vec![0; 4], vec![1; 8]].concat());
        assert!(
            w.glyphs.windows(2).all(|p| p[1].x > p[0].x),
            "the pieces stand side by side"
        );
        let p = t.paragraph_styled("plain\tbold", &st, f32::INFINITY, &[], &[(6..10, BOLD)]);
        assert!(
            p.glyphs.iter().any(|g| g.face == 1) && p.glyphs.iter().any(|g| g.face == 0),
            "{:?}",
            p.glyphs.iter().map(|g| g.face).collect::<Vec<_>>()
        );
        assert_eq!(t.cell_table(&st, 18.0).faces, [0, 1, 2, 3]);
        let mut one = text_sys();
        assert_eq!(one.styled_face(0, BOLD), 0);
        let l = one.label_styled(text, &st, f32::INFINITY, &[], &faces);
        assert!(l.glyphs.iter().all(|g| g.face == 0));
    }

    /// Colour spans reach the glyphs they cover, on the word path (a change of colour inside a
    /// word sets the word from its pieces) and on Parley's path.
    #[test]
    fn spans_colour_the_glyphs_they_cover() {
        let mut t = text_sys();
        let st = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: 0xFF00_0000,
        };
        let (red, blue, green) = (0xFFFF_0000u32, 0xFF00_00FFu32, 0xFF00_FF00u32);
        let text = "fn main() {}";
        let spans = [(0..2, red), (3..7, blue)];
        let l = t.label_spans(text, &st, f32::INFINITY, &spans);
        assert_eq!(l.glyphs.len(), 10);
        assert_eq!(l.colours, vec![(0, 2, red), (2, 6, blue)]);
        let plain = t.label(text, &st, f32::INFINITY);
        assert!(
            (plain.width - l.width).abs() < 0.5,
            "the same width: {} {}",
            plain.width,
            l.width
        );
        assert!(plain.colours.is_empty());
        let w = t.label_spans("main", &st, f32::INFINITY, &[(1..3, green)]);
        assert_eq!(w.colours, vec![(1, 3, green)]);
        let p = t.paragraph(text, &st, f32::INFINITY, &spans);
        let len = |c: u32| {
            p.colours
                .iter()
                .filter(|r| r.2 == c)
                .map(|r| r.1 - r.0)
                .sum::<u32>()
        };
        assert_eq!((len(red), len(blue)), (2, 4), "{:?}", p.colours);
    }

    /// A list of ever-new numbers shapes nothing new once its digits are known, and lays out as
    /// wide as the digits it is made of.
    #[test]
    fn words_with_digits_are_composed_from_cached_pieces() {
        let mut t = text_sys();
        let st = TextStyle {
            face: 0,
            size: 14.0,
            line_height: 1.3,
            colour: 0xFF00_0000,
        };
        let warm = t.label("file_0123456789.txt", &st, f32::INFINITY);
        let misses = t.stats.word_misses;
        for n in 0..200 {
            t.label(&format!("file_{n:05}.txt"), &st, f32::INFINITY);
        }
        assert_eq!(
            t.stats.word_misses, misses,
            "no new word shaped for new numbers"
        );
        assert!(t.stats.composed_words >= 200);
        let one = t.label("1", &st, f32::INFINITY).width;
        let eleven = t.label("11", &st, f32::INFINITY).width;
        assert!(
            (eleven - 2.0 * one).abs() < 0.01,
            "digits side by side: {one} {eleven}"
        );
        assert!(warm.width > 0.0);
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
        let before = t.stats.word_misses;
        let big = t.label("Buy milk", &style(28.0), f32::INFINITY);
        assert_eq!(t.stats.word_misses, before);
        assert!((big.max_content - 2.0 * a.max_content).abs() < 0.01);
    }

    #[test]
    fn the_word_path_agrees_with_parley() {
        let mut t = text_sys();
        for text in [
            "Buy oat milk",
            "Call the plumber about the kitchen sink",
            "Record 0417 — quantity −1",
            "a  b",
        ] {
            for wrap in [f32::INFINITY, 120.0, 60.0] {
                let s = style(14.0);
                let w = t.label(text, &s, wrap);
                let p = t.paragraph(text, &s, wrap, &[]);
                let space = t.word(0, " ").glyphs[0].1;
                let pg: Vec<PGlyph> = p
                    .glyphs
                    .iter()
                    .copied()
                    .filter(|g| g.gid != space)
                    .collect();
                assert_eq!(w.lines.len(), p.lines.len(), "{text:?} at {wrap}");
                assert_eq!(w.glyphs.len(), pg.len(), "{text:?} at {wrap}");
                for (a, b) in w.glyphs.iter().zip(&pg) {
                    assert_eq!(a.gid, b.gid);
                    assert!(
                        (a.x - b.x).abs() < 0.05 && (a.y - b.y).abs() < 0.05,
                        "{text:?} at {wrap}: {a:?} vs {b:?}"
                    );
                }
                assert!(
                    (w.height - p.height).abs() < 0.05,
                    "{text:?}: {} vs {}",
                    w.height,
                    p.height
                );
                assert!(
                    (w.max_content - p.max_content).abs() < 0.05,
                    "{text:?}: {} vs {}",
                    w.max_content,
                    p.max_content
                );
            }
        }
    }

    #[test]
    fn a_point_finds_the_byte_drawn_there() {
        let mut sys = text_sys();
        let st = style(16.0);
        let text = "see the plan here";
        let lay = sys.label(text, &st, f32::INFINITY);
        let y = lay.lines[0].top + lay.lines[0].height * 0.5;
        assert_eq!(
            sys.byte_at(text, &st, f32::INFINITY, &[], [1.0, y]),
            Some(0)
        );
        assert_eq!(
            sys.byte_at(text, &st, f32::INFINITY, &[], [lay.width - 1.0, y]),
            Some(text.len() - 1)
        );
        let mid = sys
            .byte_at(text, &st, f32::INFINITY, &[], [lay.width * 0.5, y])
            .expect("a character in the middle");
        assert!(mid > 0 && mid < text.len() - 1);
        assert_eq!(
            sys.byte_at(text, &st, f32::INFINITY, &[], [lay.width + 20.0, y]),
            None
        );
        assert_eq!(
            sys.byte_at(text, &st, f32::INFINITY, &[], [1.0, lay.height + 5.0]),
            None
        );
        assert_eq!(sys.byte_at(text, &st, f32::INFINITY, &[], [-1.0, y]), None);
        assert_eq!(sys.byte_at("", &st, f32::INFINITY, &[], [1.0, 1.0]), None);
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
