//! The text atlas and the curve table, Stage side (design: `04c` C6.2, C6.5; `02c` §7.1).
//!
//! ```text
//! exact_base[ctx · MAX_FONT_INST + font_inst] : u32  → base of the exact set, or NONE
//! ladder_base[face · 8 + bucket]              : u32  → base of the ladder set, or NONE
//! raster_entries[base + g_local · bins + bin] : RasterEntry      (bins: 4 exact, 1 ladder)
//! curve_base[glyph slot]                      : u32  → first word of the glyph's curves, or NONE
//! curves[...]                                 : the words of `text::curves`
//! ```
//!
//! An *exact context* is one device scale at which text rests: one per distinct at-rest scale
//! of a flat view, and one per output for scale = `px_per_logical` (labels). A *raster set* is
//! the images of one face at one device size: an exact set (hinted, four sub-pixel bins) is
//! shared by every context that needs that size; a ladder set (unhinted, one bin) holds one of
//! the eight size buckets of a face and is shared by every view. Curves are built once per glyph
//! slot, when Content defines it, so the curve path can draw any glyph (invariant T2).
//!
//! The Stage never rasters. `ensure` and `ensure_ladder` (C6.5 `ensure_text`) find the glyphs a
//! chunk uses that a set lacks and emit requests for a worker; `take_uploads` turns finished
//! rasters into atlas copies and staged entry writes, and finished curves into staged table
//! writes, inside a frame. Until an entry is valid the shader does not draw from it.

use super::atlas::{Place, ShelfPacker};
use super::font::FaceId;
use super::raster::{GlyphReq, RasterDone, RasterRequest};
use crate::gpu::bindings::ATLAS_SIZE;
use crate::gpu::{AtlasUpload, GpuResult};
use crate::scene::chunk::GlyphUses;
use crate::scene::table::{StagingSink, Table};
use crate::scene::types::{EXACT_BINS, MAX_FONT_INST, NONE, RasterEntry};
use crate::shell::placements::Row;
use std::collections::{HashMap, VecDeque};

/// Device sizes the exact atlas serves, in px per em. Below: illegible, culled by the shader.
/// Above: a glyph image would be large; that range belongs to the curve path.
pub const EXACT_PPEM_MIN: f32 = 3.5;
pub const EXACT_PPEM_MAX: f32 = 64.0;
/// A store miniature's least text size, device px per em (`prim.wgsl`'s `PREVIEW_MIN_PPEM`).
pub const PREVIEW_MIN_PPEM: f32 = 1.0;
/// Atlas pages the exact and ladder sets may use (budget: 16 + 8 MiB).
pub const EXACT_MAX_PAGES: u32 = 6;
/// Device px per em of the eight ladder buckets: `64 · 2^(−(7 − j)/2)` (C6.2).
pub const LADDER_PPEM: [f32; 8] = [
    5.656_854, 8.0, 11.313_708, 16.0, 22.627_417, 32.0, 45.254_834, 64.0,
];
/// Requests that carry only curves name this set.
pub const CURVE_SET: u32 = u32::MAX - 1;
/// Requests that carry only titles to shape (the Stage's summaries of dormant cards) name this
/// set; their answers never reach the atlas.
pub const TITLE_SET: u32 = u32::MAX - 2;
/// The faces of the Stage's own glyphs and font instances are numbered from here (the dormant
/// titles' namespace, render's DR-63): `STAGE_FACE_BASE + f` is face `f` of the font database.
/// Raster sets are keyed by face and rows are dense per face and per definer, so the Stage's
/// glyphs never share a set (or a ladder cell) with Content's. Content's faces stay below it.
pub const STAGE_FACE_BASE: FaceId = 256;

/// The face of the font database a face of the atlas names: the Stage's namespace maps back.
#[inline]
pub fn db_face(face: FaceId) -> FaceId {
    if face >= STAGE_FACE_BASE {
        face - STAGE_FACE_BASE
    } else {
        face
    }
}

/// The ladder bucket the shader picks for a device size: `clamp(round(2 · log2(ppem / 5.66)), 0, 7)`.
#[inline]
pub fn ladder_bucket(ppem: f32) -> u8 {
    (2.0 * (ppem / LADDER_PPEM[0]).log2())
        .round()
        .clamp(0.0, 7.0) as u8
}
/// One-off uploads per frame (02f §14.2).
pub const UPLOAD_BUDGET_BYTES: u32 = 4 << 20;
/// Exact contexts kept; past it the one no view has had for longest takes the new scale (its
/// `exact_base` cells cleared first: render's DR-64).
pub const MAX_CTXS: usize = 64;

/// What the Stage knows about a font instance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMeta {
    pub face: FaceId,
    /// Logical px per em.
    pub size: f32,
}

/// What the Stage knows about a glyph slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphMeta {
    pub face: FaceId,
    pub gid: u16,
    pub g_local: u32,
}

#[derive(Debug)]
struct RasterSet {
    face: FaceId,
    ppem_64: u32,
    /// Images per glyph: 4 sub-pixel bins for an exact set, 1 for a ladder set.
    bins: u32,
    /// The bucket of a ladder set; `None` for an exact set.
    bucket: Option<u8>,
    /// First slot in `raster_entries`.
    base: u32,
    /// Glyph rows; each row is `bins` entries.
    cap: u32,
    /// By `g_local`: uploaded and valid.
    present: Vec<u64>,
    /// By `g_local`: requested from a worker, or waiting to be uploaded.
    requested: Vec<u64>,
    /// `exact_base` cells that point at this set: (context, font instance).
    users: Vec<(u32, u32)>,
    /// Requests for this set that are in flight or waiting to be uploaded.
    in_flight: u32,
    /// Placements that drew a chunk while one of its glyphs was still on its way: damaged when
    /// the set's next batch lands, so the glyph appears (whichever request carries it).
    waiting: RowSet,
    /// Evicted (DR-64): no cell names it, its room is retiring or free, its slot may be taken.
    dead: bool,
}

/// What waits for the frames that may still read it before it is free (DR-64).
#[derive(Clone, Copy, Debug)]
enum Retiring {
    /// An evicted set: its shelves, its entry region and its slot.
    Set(u32),
    /// The entry region a growing set left: (base, length).
    Region(u32, u32),
}

/// What the atlas holds now, for reports and measurements (DR-64).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtlasMemory {
    /// Atlas pages (`ATLAS_SIZE`² R8 each), and the texels images hold on them.
    pub pages: u32,
    pub used_texels: u64,
    /// Entries of `raster_entries` handed out (16 bytes each), exact contexts (`MAX_FONT_INST`
    /// cells of `exact_base` each), exact and ladder sets alive.
    pub entries: u32,
    pub ctxs: u32,
    pub exact_sets: u32,
    pub ladder_sets: u32,
    pub evictions: u64,
}

/// Placements, each once: in the order they came, with a bit per row, so adding one is O(1)
/// however many wait (a thousand cards waiting on the same glyphs at start-up).
#[derive(Debug, Default)]
struct RowSet {
    list: Vec<Row>,
    bits: Vec<u64>,
}

impl RowSet {
    /// Adds `row`; `false` when it was there.
    fn insert(&mut self, row: Row) -> bool {
        if bit(&self.bits, row) {
            return false;
        }
        set_bit(&mut self.bits, row);
        self.list.push(row);
        true
    }

    fn clear(&mut self) {
        for &r in &self.list {
            if let Some(w) = self.bits.get_mut((r >> 6) as usize) {
                *w &= !(1u64 << (r & 63));
            }
        }
        self.list.clear();
    }
}

/// The exact set to evict when the atlas is full (DR-64): the one used least recently — by no
/// context a view has now (`ctx_live` below `tick`), with nothing on its way. Ladder sets are never
/// evicted (a face has eight). Over the atlas's fields, so it can be asked while a batch is held.
fn pick_victim(sets: &[RasterSet], ctx_live: &[u64], tick: u64) -> Option<usize> {
    let mut best: Option<(u64, usize)> = None;
    for (i, s) in sets.iter().enumerate() {
        if s.dead || s.bucket.is_some() || s.in_flight > 0 {
            continue;
        }
        let last = s
            .users
            .iter()
            .map(|&(c, _)| ctx_live.get(c as usize).copied().unwrap_or(0))
            .max()
            .unwrap_or(0);
        if last >= tick {
            continue;
        }
        if best.is_none_or(|(b, _)| last < b) {
            best = Some((last, i));
        }
    }
    best.map(|(_, i)| i)
}

fn bit(v: &[u64], i: u32) -> bool {
    v.get((i >> 6) as usize)
        .is_some_and(|w| w & (1u64 << (i & 63)) != 0)
}

fn set_bit(v: &mut Vec<u64>, i: u32) {
    let w = (i >> 6) as usize;
    if v.len() <= w {
        v.resize(w + 1, 0);
    }
    v[w] |= 1u64 << (i & 63);
}

/// Counters for reports.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExactStats {
    pub requests: u64,
    pub glyphs_requested: u64,
    pub images_uploaded: u64,
    pub bytes_uploaded: u64,
    #[cfg(feature = "measure")]
    pub worker_ns: u64,
    pub sets: u32,
    pub ladder_sets: u32,
    pub curves_built: u64,
    pub curve_words: u64,
    /// The Stage's summaries of dormant cards (render's DR-63): requests of titles to shape,
    /// titles shaped, stand-in summaries encoded, their prims, the Stage's own glyph slots
    /// defined, and glyphs or stand-ins refused (no slot left, or no arena room).
    pub title_requests: u64,
    pub titles_shaped: u64,
    pub standins_encoded: u64,
    pub standin_prims: u64,
    pub stage_glyphs: u32,
    pub standins_refused: u64,
    /// The Stage thread's time in that work (preparing stand-ins before a list is rebuilt, taking
    /// stock after it, defining a shaped title's glyphs), the list rebuilds that prepared, and the
    /// worker's time shaping titles (the times with the `measure` feature only).
    #[cfg(feature = "measure")]
    pub standin_ns: u64,
    pub standin_passes: u64,
    #[cfg(feature = "measure")]
    pub title_worker_ns: u64,
    /// Exact sets evicted (DR-64), glyph images not placed for want of room (none to evict), and
    /// exact contexts given a new scale.
    pub evictions: u64,
    pub atlas_refused: u64,
    pub ctxs_recycled: u64,
}

/// Raster contexts, raster sets and the atlas packing.
#[derive(Debug)]
pub struct ExactAtlas {
    fonts: Vec<Option<FontMeta>>,
    glyphs: Vec<Option<GlyphMeta>>,
    /// Scale bits of each context.
    ctxs: Vec<u32>,
    sets: Vec<RasterSet>,
    /// (face, ppem × 64, ladder) → set.
    by_key: HashMap<(FaceId, u32, bool), u32>,
    /// By glyph slot: curves requested from a worker, or built.
    curves_requested: Vec<u64>,
    /// By glyph slot: curves built and staged (or the glyph has no outline).
    curves_present: Vec<u64>,
    /// Next free word of the curve table.
    curves_next: u32,
    /// Placements that drew while a glyph's curves were on their way.
    curve_waiting: RowSet,
    /// The placements one `take_uploads` damages, each once.
    damaged_seen: RowSet,
    /// Next free slot in `raster_entries`.
    entries_next: u32,
    packer: ShelfPacker,
    /// Finished rasters not yet uploaded, with the index of the next image to place.
    pending: VecDeque<(RasterDone, usize)>,
    /// Requests sent to workers and not yet answered.
    pub in_flight: u32,
    pub stats: ExactStats,
    /// The atlas's page budget, and whether a full atlas evicts (DR-64; off: the rule before).
    max_pages: u32,
    evict: bool,
    /// The tick at which each context was last a view's ([`ExactAtlas::begin_frame`]), and the
    /// current tick.
    ctx_live: Vec<u64>,
    tick: u64,
    /// The newest frame submitted, as of [`ExactAtlas::begin_frame`].
    last_submitted: u64,
    /// Evicted sets and left regions, until the frames that may read them have completed.
    retiring: VecDeque<(u64, Retiring)>,
    /// Entry regions free to take again: (base, length).
    free_regions: Vec<(u32, u32)>,
    /// Slots of evicted sets a new set may take.
    free_sets: Vec<u32>,
    /// Contexts given a new scale whose `exact_base` cells must read NONE before a frame draws
    /// with them (cleared by the next `ensure` or `take_uploads`, whichever comes first).
    clear_ctx: Vec<u32>,
}

impl Default for ExactAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl ExactAtlas {
    pub fn new() -> Self {
        Self::with_budget(EXACT_MAX_PAGES, true)
    }

    /// An atlas of at most `max_pages` pages that evicts when full (`evict`; off, a glyph with no
    /// room stays undrawn, the rule before DR-64).
    pub fn with_budget(max_pages: u32, evict: bool) -> Self {
        ExactAtlas {
            fonts: Vec::new(),
            glyphs: Vec::new(),
            ctxs: Vec::new(),
            sets: Vec::new(),
            by_key: HashMap::new(),
            curves_requested: Vec::new(),
            curves_present: Vec::new(),
            curves_next: 0,
            curve_waiting: RowSet::default(),
            damaged_seen: RowSet::default(),
            entries_next: 0,
            packer: ShelfPacker::new(ATLAS_SIZE, 1),
            pending: VecDeque::new(),
            in_flight: 0,
            stats: ExactStats::default(),
            max_pages: max_pages.clamp(1, EXACT_MAX_PAGES.max(1)),
            evict,
            ctx_live: Vec::new(),
            tick: 0,
            last_submitted: 0,
            retiring: VecDeque::new(),
            free_regions: Vec::new(),
            free_sets: Vec::new(),
            clear_ctx: Vec::new(),
        }
    }

    /// The tick at which context `c` was last a view's.
    fn live_at(&self, c: u32) -> u64 {
        self.ctx_live.get(c as usize).copied().unwrap_or(0)
    }

    /// Context `c` is a view's now.
    fn stamp_ctx(&mut self, c: u32) {
        let i = c as usize;
        if self.ctx_live.len() <= i {
            self.ctx_live.resize(i + 1, 0);
        }
        self.ctx_live[i] = self.tick;
    }

    /// Before a frame is composed (DR-64): `live` are the contexts views draw with now, whose sets
    /// are not evicted while they are; what was evicted before frame `completed` completed is
    /// free; an eviction from here on waits for frame `last_submitted`.
    pub fn begin_frame(&mut self, live: &[u32], last_submitted: u64, completed: u64) {
        self.tick += 1;
        for &c in live {
            if c != NONE {
                self.stamp_ctx(c);
            }
        }
        self.last_submitted = last_submitted;
        while let Some(&(serial, r)) = self.retiring.front() {
            if serial > completed {
                break;
            }
            self.retiring.pop_front();
            match r {
                Retiring::Set(id) => {
                    self.packer.free_owner(id);
                    let s = &self.sets[id as usize];
                    self.free_regions.push((s.base, s.cap * s.bins));
                    self.free_sets.push(id);
                }
                Retiring::Region(base, len) => self.free_regions.push((base, len)),
            }
        }
    }

    /// The cells of contexts given a new scale read NONE (before any frame draws with them).
    fn clear_recycled(&mut self, exact_base: &mut Table<u32>) {
        for c in self.clear_ctx.drain(..) {
            for fi in 0..MAX_FONT_INST {
                let cell = c * MAX_FONT_INST + fi;
                if exact_base.get(cell) != NONE {
                    exact_base.write(cell, NONE);
                }
            }
        }
    }

    /// What the atlas holds now.
    pub fn memory(&self) -> AtlasMemory {
        let alive = |ladder: bool| {
            self.sets
                .iter()
                .filter(|s| !s.dead && s.bucket.is_some() == ladder)
                .count() as u32
        };
        AtlasMemory {
            pages: self.packer.pages(),
            used_texels: self.packer.used_texels(),
            entries: self.entries_next,
            ctxs: self.ctxs.len() as u32,
            exact_sets: alive(false),
            ladder_sets: alive(true),
            evictions: self.stats.evictions,
        }
    }

    /// A region of `len` entries for a set, every entry invalid: one another set left, or new
    /// room at the end of the table.
    fn take_region(&mut self, len: u32, entries: &mut Table<RasterEntry>) -> u32 {
        if let Some(i) = self.free_regions.iter().position(|&(_, l)| l == len) {
            let (base, _) = self.free_regions.swap_remove(i);
            for k in 0..len {
                entries.write(base + k, RasterEntry::default());
            }
            return base;
        }
        let base = self.entries_next;
        self.entries_next += len;
        cover_region(entries, base, len);
        base
    }

    /// The atlas is full (DR-64, C6.2's least-recently-used by set): set `i` ([`pick_victim`]) is
    /// evicted. Its cells read NONE at once (its text takes the ladder or the curves until a
    /// context needs it again); its room is free once the frames that may sample it have
    /// completed.
    fn evict_set(&mut self, i: usize, exact_base: &mut Table<u32>) {
        let s = &mut self.sets[i];
        for &(ctx, fi) in &s.users {
            let cell = ctx * MAX_FONT_INST + fi;
            if exact_base.get(cell) == s.base {
                exact_base.write(cell, NONE);
            }
        }
        s.users.clear();
        s.present.clear();
        s.requested.clear();
        s.waiting.clear();
        s.dead = true;
        let key = (s.face, s.ppem_64, false);
        self.by_key.remove(&key);
        self.retiring
            .push_back((self.last_submitted, Retiring::Set(i as u32)));
        self.stats.evictions += 1;
    }

    /// Records a font instance Content defined (append-only: once).
    pub fn define_font(&mut self, font_inst: u32, face: FaceId, size: f32) {
        let i = font_inst as usize;
        if self.fonts.len() <= i {
            self.fonts.resize(i + 1, None);
        }
        self.fonts[i] = Some(FontMeta { face, size });
    }

    /// Records a glyph slot Content defined (append-only: once).
    pub fn define_glyph(&mut self, slot: u32, meta: GlyphMeta) {
        let i = slot as usize;
        if self.glyphs.len() <= i {
            self.glyphs.resize(i + 1, None);
        }
        self.glyphs[i] = Some(meta);
    }

    /// The context for a device scale, created on first use; a view has it now. Past
    /// [`MAX_CTXS`] the context no view has had for longest takes the new scale: its sets lose it
    /// as a user and its cells are cleared before any frame draws with it (DR-64).
    pub fn ctx_for_scale(&mut self, scale: f32) -> u32 {
        let bits = scale.to_bits();
        if let Some(i) = self.ctxs.iter().position(|&b| b == bits) {
            self.stamp_ctx(i as u32);
            return i as u32;
        }
        if self.evict && self.ctxs.len() >= MAX_CTXS {
            let tick = self.tick;
            if let Some(c) = (0..self.ctxs.len() as u32)
                .filter(|&c| self.live_at(c) < tick)
                .min_by_key(|&c| self.live_at(c))
            {
                self.ctxs[c as usize] = bits;
                for s in &mut self.sets {
                    s.users.retain(|u| u.0 != c);
                }
                self.clear_ctx.push(c);
                self.stats.ctxs_recycled += 1;
                self.stamp_ctx(c);
                return c;
            }
        }
        self.ctxs.push(bits);
        let c = (self.ctxs.len() - 1) as u32;
        self.stamp_ctx(c);
        c
    }

    pub fn ctx_scale(&self, ctx: u32) -> f32 {
        self.ctxs
            .get(ctx as usize)
            .map_or(1.0, |&b| f32::from_bits(b))
    }

    pub fn pages(&self) -> u32 {
        self.packer.pages()
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Everything requested has been rastered and uploaded.
    pub fn is_quiet(&self) -> bool {
        self.pending.is_empty() && self.in_flight == 0
    }

    fn set_for(
        &mut self,
        face: FaceId,
        ppem_64: u32,
        bucket: Option<u8>,
        min_rows: u32,
        entries: &mut Table<RasterEntry>,
    ) -> u32 {
        if let Some(&id) = self.by_key.get(&(face, ppem_64, bucket.is_some())) {
            return id;
        }
        let bins = if bucket.is_some() { 1 } else { EXACT_BINS };
        let cap = (min_rows.max(128) * 2).next_power_of_two();
        let base = self.take_region(cap * bins, entries);
        let set = RasterSet {
            face,
            ppem_64,
            bins,
            bucket,
            base,
            cap,
            present: Vec::new(),
            requested: Vec::new(),
            users: Vec::new(),
            in_flight: 0,
            waiting: RowSet::default(),
            dead: false,
        };
        if bucket.is_some() {
            self.stats.ladder_sets += 1;
        } else {
            self.stats.sets += 1;
        }
        let id = match self.free_sets.pop() {
            Some(id) => {
                self.sets[id as usize] = set;
                id
            }
            None => {
                self.sets.push(set);
                (self.sets.len() - 1) as u32
            }
        };
        self.by_key.insert((face, ppem_64, bucket.is_some()), id);
        id
    }

    /// Moves a set to a larger entry region so that row `g_local` fits. Existing entries are
    /// copied; every `exact_base` cell that names the set is re-pointed. The old region is not
    /// reused: entry indices are plentiful and sets grow rarely.
    fn grow_set(
        &mut self,
        id: u32,
        g_local: u32,
        bases: &mut Table<u32>,
        entries: &mut Table<RasterEntry>,
    ) {
        let bins = self.sets[id as usize].bins;
        let new_cap = ((g_local + 1) * 2).next_power_of_two();
        let new_base = self.take_region(new_cap * bins, entries);
        let (old_base, old_len) = (
            self.sets[id as usize].base,
            self.sets[id as usize].cap * bins,
        );
        self.retiring
            .push_back((self.last_submitted, Retiring::Region(old_base, old_len)));
        let set = &mut self.sets[id as usize];
        for k in 0..set.cap * bins {
            let e = entries.get(set.base + k);
            if e.valid != 0 {
                entries.write(new_base + k, e);
            }
        }
        set.base = new_base;
        set.cap = new_cap;
        match set.bucket {
            Some(j) => bases.write(set.face as u32 * 8 + j as u32, new_base),
            None => {
                for &(ctx, fi) in &set.users {
                    bases.write(ctx * MAX_FONT_INST + fi, new_base);
                }
            }
        }
    }

    /// C6.5 `ensure_text` for one chunk in one context: points `exact_base` at the sets the
    /// chunk's font instances need, and requests the glyphs those sets lack. O(unique glyphs
    /// of the chunk). `row` is the placement that waits for them.
    pub fn ensure(
        &mut self,
        ctx: u32,
        uses: &GlyphUses,
        row: Row,
        exact_base: &mut Table<u32>,
        entries: &mut Table<RasterEntry>,
        out: &mut Vec<RasterRequest>,
    ) {
        if !self.clear_ctx.is_empty() {
            self.clear_recycled(exact_base);
        }
        let scale = self.ctx_scale(ctx);
        for (font_inst, slots) in uses.iter() {
            let Some(Some(font)) = self.fonts.get(*font_inst as usize).copied() else {
                continue;
            };
            if *font_inst >= MAX_FONT_INST {
                continue;
            }
            let ppem = font.size * scale;
            if !(EXACT_PPEM_MIN..=EXACT_PPEM_MAX).contains(&ppem) {
                continue;
            }
            let ppem_64 = (ppem * 64.0).round() as u32;
            let rows_hint = slots
                .iter()
                .filter_map(|&s| self.glyphs.get(s as usize).copied().flatten())
                .map(|g| g.g_local + 1)
                .max()
                .unwrap_or(0);
            let id = self.set_for(font.face, ppem_64, None, rows_hint, entries);
            let cell = ctx * MAX_FONT_INST + font_inst;
            if exact_base.get(cell) != self.sets[id as usize].base {
                exact_base.write(cell, self.sets[id as usize].base);
            }
            if !self.sets[id as usize].users.contains(&(ctx, *font_inst)) {
                self.sets[id as usize].users.push((ctx, *font_inst));
            }
            let mut req: Option<RasterRequest> = None;
            for &slot in slots.iter() {
                let Some(Some(g)) = self.glyphs.get(slot as usize).copied() else {
                    continue;
                };
                if g.face != font.face {
                    continue;
                }
                if g.g_local >= self.sets[id as usize].cap {
                    self.grow_set(id, g.g_local, exact_base, entries);
                }
                let set = &mut self.sets[id as usize];
                if bit(&set.present, g.g_local) {
                    continue;
                }
                if bit(&set.requested, g.g_local) {
                    set.waiting.insert(row);
                    continue;
                }
                set_bit(&mut set.requested, g.g_local);
                req.get_or_insert_with(|| RasterRequest {
                    set: id,
                    face: db_face(font.face),
                    ppem_64,
                    bins: EXACT_BINS as u8,
                    hinted: true,
                    rows: vec![row],
                    ..Default::default()
                })
                .glyphs
                .push(GlyphReq {
                    gid: g.gid,
                    g_local: g.g_local,
                });
            }
            if let Some(r) = req {
                self.stats.requests += 1;
                self.stats.glyphs_requested += r.glyphs.len() as u64;
                self.in_flight += 1;
                self.sets[id as usize].in_flight += 1;
                out.push(r);
            }
        }
    }

    /// C6.5 `ensure_text`, kind Ladder, for one chunk whose text is drawn at `scale` device px
    /// per logical px: points `ladder_base` at the bucket sets of its font instances and requests
    /// the glyphs they lack, unhinted with one bin. O(unique glyphs of the chunk).
    pub fn ensure_ladder(
        &mut self,
        scale: f32,
        uses: &GlyphUses,
        row: Row,
        ladder_base: &mut Table<u32>,
        entries: &mut Table<RasterEntry>,
        out: &mut Vec<RasterRequest>,
    ) {
        self.ensure_ladder_from(EXACT_PPEM_MIN, scale, uses, row, ladder_base, entries, out);
    }

    /// [`ExactAtlas::ensure_ladder`] for text down to `least` device px per em (a store
    /// miniature's, `prim.wgsl`'s `PREVIEW_TEXT`): what is under the smallest bucket takes it.
    #[allow(
        clippy::too_many_arguments,
        reason = "the text's run, its sizes and the least size the ladder serves"
    )]
    pub fn ensure_ladder_from(
        &mut self,
        least: f32,
        scale: f32,
        uses: &GlyphUses,
        row: Row,
        ladder_base: &mut Table<u32>,
        entries: &mut Table<RasterEntry>,
        out: &mut Vec<RasterRequest>,
    ) {
        for (font_inst, slots) in uses.iter() {
            let Some(Some(font)) = self.fonts.get(*font_inst as usize).copied() else {
                continue;
            };
            let ppem = font.size * scale;
            if !(least..=EXACT_PPEM_MAX * 1.2).contains(&ppem) {
                continue;
            }
            let j = ladder_bucket(ppem);
            let ppem_64 = (LADDER_PPEM[j as usize] * 64.0).round() as u32;
            let rows_hint = slots
                .iter()
                .filter_map(|&s| self.glyphs.get(s as usize).copied().flatten())
                .map(|g| g.g_local + 1)
                .max()
                .unwrap_or(0);
            let id = self.set_for(font.face, ppem_64, Some(j), rows_hint, entries);
            let cell = font.face as u32 * 8 + j as u32;
            if ladder_base.get(cell) != self.sets[id as usize].base {
                ladder_base.write(cell, self.sets[id as usize].base);
            }
            let mut req: Option<RasterRequest> = None;
            for &slot in slots.iter() {
                let Some(Some(g)) = self.glyphs.get(slot as usize).copied() else {
                    continue;
                };
                if g.face != font.face {
                    continue;
                }
                if g.g_local >= self.sets[id as usize].cap {
                    self.grow_set(id, g.g_local, ladder_base, entries);
                }
                let set = &mut self.sets[id as usize];
                if bit(&set.present, g.g_local) {
                    continue;
                }
                if bit(&set.requested, g.g_local) {
                    set.waiting.insert(row);
                    continue;
                }
                set_bit(&mut set.requested, g.g_local);
                req.get_or_insert_with(|| RasterRequest {
                    set: id,
                    face: db_face(font.face),
                    ppem_64,
                    bins: 1,
                    hinted: false,
                    rows: vec![row],
                    ..Default::default()
                })
                .glyphs
                .push(GlyphReq {
                    gid: g.gid,
                    g_local: g.g_local,
                });
            }
            if let Some(r) = req {
                self.stats.requests += 1;
                self.stats.glyphs_requested += r.glyphs.len() as u64;
                self.in_flight += 1;
                self.sets[id as usize].in_flight += 1;
                out.push(r);
            }
        }
    }

    /// Requests the curves of glyph slots that have none yet, one request per face. Called when
    /// Content defines glyphs.
    pub fn ensure_curves(&mut self, slots: &[u32], out: &mut Vec<RasterRequest>) {
        let mut by_face: Vec<RasterRequest> = Vec::new();
        for &slot in slots {
            let Some(Some(g)) = self.glyphs.get(slot as usize).copied() else {
                continue;
            };
            if bit(&self.curves_requested, slot) {
                continue;
            }
            set_bit(&mut self.curves_requested, slot);
            let face = db_face(g.face);
            let req = match by_face.iter_mut().position(|r| r.face == face) {
                Some(i) => &mut by_face[i],
                None => {
                    by_face.push(RasterRequest {
                        set: CURVE_SET,
                        face,
                        ..Default::default()
                    });
                    by_face.last_mut().unwrap_or_else(|| unreachable!())
                }
            };
            req.curves.push((slot, g.gid));
        }
        for r in by_face {
            self.in_flight += 1;
            out.push(r);
        }
    }

    /// A request of titles to shape went to a worker ([`TITLE_SET`]): the text is not quiet until
    /// its answer is back.
    pub fn titles_sent(&mut self) {
        self.in_flight += 1;
        self.stats.title_requests += 1;
    }

    /// The answer to a request of titles came back.
    pub fn titles_done(&mut self, shaped: usize) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.stats.titles_shaped += shaped as u64;
    }

    /// Whether the curves of a glyph slot are built (or it has no outline).
    pub fn has_curves(&self, slot: u32) -> bool {
        bit(&self.curves_present, slot)
    }

    /// A placement drew a glyph whose curves are still on their way: damaged when they land.
    pub fn wait_for_curves(&mut self, row: Row) {
        self.curve_waiting.insert(row);
    }

    /// A worker finished a request.
    pub fn raster_done(&mut self, done: RasterDone) {
        self.in_flight = self.in_flight.saturating_sub(1);
        #[cfg(feature = "measure")]
        {
            self.stats.worker_ns += done.worker_ns;
        }
        self.pending.push_back((done, 0));
    }

    /// Inside a frame: places finished rasters in the atlas, copies their bytes into staging,
    /// and writes their entries (staged like every table write, so the entries and the texels
    /// they name reach the GPU in the same frame). Stops at `budget` bytes; the rest waits for
    /// the next frame.
    ///
    /// Appends the copies to `uploads` and the placements to damage to `damaged`. Returns the
    /// number of atlas pages the uploads need; the caller grows the GPU atlas to that many
    /// before recording the copies.
    pub fn take_uploads(
        &mut self,
        sink: &mut impl StagingSink,
        tables: TextTables<'_>,
        budget: u32,
        uploads: &mut Vec<AtlasUpload>,
        damaged: &mut Vec<Row>,
    ) -> GpuResult<u32> {
        for &r in damaged.iter() {
            self.damaged_seen.insert(r);
        }
        let result = self.take_uploads_inner(sink, tables, budget, uploads, damaged);
        self.damaged_seen.clear();
        result
    }

    /// [`ExactAtlas::take_uploads`] once `damaged_seen` holds what `damaged` held.
    fn take_uploads_inner(
        &mut self,
        sink: &mut impl StagingSink,
        tables: TextTables<'_>,
        budget: u32,
        uploads: &mut Vec<AtlasUpload>,
        damaged: &mut Vec<Row>,
    ) -> GpuResult<u32> {
        let TextTables {
            exact_base,
            entries,
            curve_base,
            curves,
        } = tables;
        if !self.clear_ctx.is_empty() {
            self.clear_recycled(exact_base);
        }
        let mut spent = 0u32;
        let mut victim = None;
        'batches: while let Some((done, cursor)) = self.pending.front_mut() {
            for (slot, words) in done.curves.drain(..) {
                if !words.is_empty() {
                    let at = self.curves_next;
                    for (k, &w) in words.iter().enumerate() {
                        curves.write(at + k as u32, w);
                    }
                    curve_base.write(slot, at);
                    self.curves_next += words.len() as u32;
                    self.stats.curve_words += words.len() as u64;
                }
                set_bit(&mut self.curves_present, slot);
                self.stats.curves_built += 1;
            }
            let set_id = done.set;
            if set_id == CURVE_SET {
                for &r in done.rows.iter().chain(self.curve_waiting.list.iter()) {
                    if self.damaged_seen.insert(r) {
                        damaged.push(r);
                    }
                }
                self.curve_waiting.clear();
                self.pending.pop_front();
                continue;
            }
            let bins = self.sets[set_id as usize].bins;
            while *cursor < done.images.len() {
                let group_end = (*cursor + bins as usize).min(done.images.len());
                let group_bytes: u32 = done.images[*cursor..group_end]
                    .iter()
                    .map(|i| (i.w as u32 + 2) * (i.h as u32 + 2))
                    .sum();
                if spent > 0 && spent + group_bytes > budget {
                    break 'batches;
                }
                let g_local = done.images[*cursor].g_local;
                for img in &done.images[*cursor..group_end] {
                    let (w, h) = (img.w as u32, img.h as u32);
                    let slot =
                        self.sets[set_id as usize].base + img.g_local * bins + img.bin as u32;
                    if w == 0 || h == 0 {
                        entries.write(
                            slot,
                            RasterEntry {
                                page_xy: 0,
                                wh: [0, 0],
                                bearing: [0, 0],
                                valid: 1,
                                _pad: 0,
                            },
                        );
                        continue;
                    }
                    let (cw, ch) = (w + 2, h + 2);
                    let place = loop {
                        match self.packer.alloc(set_id, cw, ch) {
                            Place::NeedPage if self.packer.pages() < self.max_pages => {
                                self.packer.add_page()
                            }
                            other => break other,
                        }
                    };
                    let Place::At { page, x, y } = place else {
                        if place == Place::NeedPage && self.evict {
                            if let Some(v) = pick_victim(&self.sets, &self.ctx_live, self.tick) {
                                victim = Some(v);
                                break 'batches;
                            }
                            if self
                                .retiring
                                .iter()
                                .any(|(_, r)| matches!(r, Retiring::Set(_)))
                            {
                                break 'batches;
                            }
                        }
                        self.stats.atlas_refused += 1;
                        continue;
                    };
                    let (src, bytes) = sink.alloc_bytes(cw * ch, 4)?;
                    bytes.fill(0);
                    let data =
                        &done.data[img.offset as usize..img.offset as usize + (w * h) as usize];
                    for r in 0..h as usize {
                        let dst = (r + 1) * cw as usize + 1;
                        bytes[dst..dst + w as usize]
                            .copy_from_slice(&data[r * w as usize..(r + 1) * w as usize]);
                    }
                    uploads.push(AtlasUpload {
                        src,
                        page,
                        x,
                        y,
                        w: cw,
                        h: ch,
                    });
                    entries.write(
                        slot,
                        RasterEntry {
                            page_xy: RasterEntry::pack_page_xy(page, x + 1, y + 1),
                            wh: [img.w, img.h],
                            bearing: [img.left, img.top],
                            valid: 1,
                            _pad: 0,
                        },
                    );
                    self.stats.images_uploaded += 1;
                    self.stats.bytes_uploaded += (cw * ch) as u64;
                }
                set_bit(&mut self.sets[set_id as usize].present, g_local);
                spent += group_bytes;
                *cursor = group_end;
            }
            let set = &mut self.sets[set_id as usize];
            set.in_flight = set.in_flight.saturating_sub(1);
            for &r in done.rows.iter().chain(set.waiting.list.iter()) {
                if self.damaged_seen.insert(r) {
                    damaged.push(r);
                }
            }
            if set.in_flight == 0 {
                set.waiting.clear();
            }
            self.pending.pop_front();
        }
        if let Some(v) = victim {
            self.evict_set(v, exact_base);
        }
        Ok(self.packer.pages())
    }

    /// The raster sets that exist: (face, device px per em × 64, glyph rows), for reports.
    pub fn sets(&self) -> Vec<(FaceId, u32, u32)> {
        self.sets
            .iter()
            .map(|s| (s.face, s.ppem_64, s.cap))
            .collect()
    }

    /// Base of the exact set of a face at a device size, for tests and reports.
    pub fn set_base(&self, face: FaceId, ppem_64: u32) -> Option<u32> {
        self.by_key
            .get(&(face, ppem_64, false))
            .map(|&id| self.sets[id as usize].base)
    }

    /// Base of the ladder set of a face and bucket, for tests and reports.
    pub fn ladder_set_base(&self, face: FaceId, bucket: u8) -> Option<u32> {
        let ppem_64 = (LADDER_PPEM[bucket as usize] * 64.0).round() as u32;
        self.by_key
            .get(&(face, ppem_64, true))
            .map(|&id| self.sets[id as usize].base)
    }
}

/// The value of never-written `exact_base` cells.
pub const EXACT_BASE_FILL: u32 = NONE;

/// The tables a frame's text uploads write.
#[derive(Debug)]
pub struct TextTables<'a> {
    /// The cells an eviction or a recycled context resets (DR-64).
    pub exact_base: &'a mut Table<u32>,
    pub entries: &'a mut Table<RasterEntry>,
    pub curve_base: &'a mut Table<u32>,
    pub curves: &'a mut Table<u32>,
}

/// Makes the entries table cover a set's whole region, as invalid entries. The vertex stage
/// reads the entry of a glyph whose raster has not arrived; past the end of the buffer the
/// bounds policy would clamp the read to the last entry, a valid one of another glyph, and draw
/// the wrong glyph (DECISIONS.md D-59).
fn cover_region(entries: &mut Table<RasterEntry>, base: u32, len: u32) {
    let last = base + len - 1;
    if entries.len() <= last {
        entries.write(last, RasterEntry::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::bindings::TableId;
    use crate::scene::table::VecSink;
    use crate::text::raster::RasterImage;

    fn tables() -> (Table<u32>, Table<RasterEntry>) {
        (
            Table::new(TableId::ExactBase, NONE, 0, 0),
            Table::new(TableId::RasterEntries, RasterEntry::default(), 0, 0),
        )
    }

    fn curve_tables() -> (Table<u32>, Table<u32>) {
        (
            Table::new(TableId::CurveBase, NONE, 0, 0),
            Table::new(TableId::Curves, 0, 0, 0),
        )
    }

    fn text_tables<'a>(
        eb: &'a mut Table<u32>,
        en: &'a mut Table<RasterEntry>,
        c: &'a mut (Table<u32>, Table<u32>),
    ) -> TextTables<'a> {
        TextTables {
            exact_base: eb,
            entries: en,
            curve_base: &mut c.0,
            curves: &mut c.1,
        }
    }

    fn atlas_with_glyphs(n: u32) -> ExactAtlas {
        let mut a = ExactAtlas::new();
        a.define_font(3, 0, 11.0);
        for k in 0..n {
            a.define_glyph(
                100 + k,
                GlyphMeta {
                    face: 0,
                    gid: (40 + k) as u16,
                    g_local: k,
                },
            );
        }
        a
    }

    fn uses(slots: &[u32]) -> GlyphUses {
        vec![(3u32, slots.to_vec().into_boxed_slice())].into_boxed_slice()
    }

    fn fake_done(req: &RasterRequest, w: u16, h: u16) -> RasterDone {
        let mut d = RasterDone {
            set: req.set,
            rows: req.rows.clone(),
            ..Default::default()
        };
        for g in &req.glyphs {
            for bin in 0..4u8 {
                let offset = d.data.len() as u32;
                d.data
                    .extend(std::iter::repeat_n(200 + bin, w as usize * h as usize));
                d.images.push(RasterImage {
                    g_local: g.g_local,
                    bin,
                    w,
                    h,
                    left: 1,
                    top: 8,
                    offset,
                });
            }
        }
        d
    }

    #[test]
    fn ensure_requests_each_missing_glyph_once() {
        let mut a = atlas_with_glyphs(5);
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[100, 101, 102]), 7, &mut eb, &mut en, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].glyphs.iter().map(|g| g.g_local).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(out[0].ppem_64, 11 * 64);
        assert_eq!(out[0].rows, vec![7]);
        let base = a.set_base(0, 11 * 64).unwrap();
        assert_eq!(eb.get(ctx * MAX_FONT_INST + 3), base);
        out.clear();
        a.ensure(ctx, &uses(&[101, 102, 103]), 9, &mut eb, &mut en, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].glyphs,
            vec![GlyphReq {
                gid: 43,
                g_local: 3
            }]
        );
        out.clear();
        a.ensure(ctx, &uses(&[100, 103]), 9, &mut eb, &mut en, &mut out);
        assert!(out.is_empty());
        assert_eq!(a.in_flight, 2);
    }

    #[test]
    fn sizes_outside_the_exact_range_are_not_rastered() {
        let mut a = atlas_with_glyphs(2);
        let (mut eb, mut en) = tables();
        let mut out = Vec::new();
        let tiny = a.ctx_for_scale(0.25);
        let huge = a.ctx_for_scale(8.0);
        a.ensure(tiny, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
        a.ensure(huge, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
        assert!(out.is_empty());
        assert_eq!(eb.get(tiny * MAX_FONT_INST + 3), NONE);
    }

    #[test]
    fn two_contexts_at_one_device_size_share_a_set() {
        let mut a = atlas_with_glyphs(2);
        a.define_font(4, 0, 22.0);
        let (mut eb, mut en) = tables();
        let mut out = Vec::new();
        let one = a.ctx_for_scale(1.0);
        let half = a.ctx_for_scale(0.5);
        a.ensure(one, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
        let u: GlyphUses = vec![(4u32, vec![100u32, 101].into_boxed_slice())].into_boxed_slice();
        a.ensure(half, &u, 0, &mut eb, &mut en, &mut out);
        assert_eq!(
            eb.get(one * MAX_FONT_INST + 3),
            eb.get(half * MAX_FONT_INST + 4)
        );
        assert_eq!(
            out[1].glyphs,
            vec![GlyphReq {
                gid: 41,
                g_local: 1
            }],
            "glyph 0 is already on its way"
        );
    }

    #[test]
    fn uploads_write_entries_and_padded_cells() {
        let mut a = atlas_with_glyphs(2);
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[100, 101]), 7, &mut eb, &mut en, &mut out);
        a.raster_done(fake_done(&out[0], 6, 9));
        assert!(a.has_pending() && a.in_flight == 0);

        let mut sink = VecSink::default();
        let (mut uploads, mut damaged) = (Vec::new(), Vec::new());
        let pages = a
            .take_uploads(
                &mut sink,
                text_tables(&mut eb, &mut en, &mut curve_tables()),
                UPLOAD_BUDGET_BYTES,
                &mut uploads,
                &mut damaged,
            )
            .unwrap();
        assert_eq!(pages, 1);
        assert_eq!(uploads.len(), 8, "two glyphs × four bins");
        assert_eq!(damaged, vec![7]);
        assert!(a.is_quiet());
        let base = a.set_base(0, 11 * 64).unwrap();
        for g_local in 0..2u32 {
            for bin in 0..4u32 {
                let e = en.get(base + g_local * 4 + bin);
                assert_eq!((e.valid, e.wh, e.bearing), (1, [6, 9], [1, 8]));
                let u = uploads[(g_local * 4 + bin) as usize];
                assert_eq!((u.w, u.h), (8, 11));
                assert_eq!(
                    e.page_xy,
                    RasterEntry::pack_page_xy(u.page, u.x + 1, u.y + 1)
                );
                let cell = &sink.0[u.src as usize..u.src as usize + 88];
                assert!(cell[..8].iter().all(|&b| b == 0) && cell[80..].iter().all(|&b| b == 0));
                assert_eq!(cell[8], 0);
                assert_eq!(cell[9], 200 + bin as u8);
                assert_eq!(cell[15], 0);
            }
        }
        for (i, u) in uploads.iter().enumerate() {
            for v in &uploads[i + 1..] {
                assert!(
                    u.page != v.page
                        || u.x + u.w <= v.x
                        || v.x + v.w <= u.x
                        || u.y + u.h <= v.y
                        || v.y + v.h <= u.y
                );
            }
        }
        out.clear();
        a.ensure(ctx, &uses(&[100, 101]), 7, &mut eb, &mut en, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn the_budget_splits_uploads_across_frames_at_glyph_boundaries() {
        let mut a = atlas_with_glyphs(4);
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(
            ctx,
            &uses(&[100, 101, 102, 103]),
            1,
            &mut eb,
            &mut en,
            &mut out,
        );
        a.raster_done(fake_done(&out[0], 6, 9));
        let mut sink = VecSink::default();
        let (mut uploads, mut damaged) = (Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut curve_tables()),
            800,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        assert_eq!(uploads.len(), 8, "two whole glyphs fit 800 bytes");
        assert!(
            damaged.is_empty(),
            "the batch is not finished: no damage yet"
        );
        assert!(a.has_pending());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut curve_tables()),
            800,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        assert_eq!(uploads.len(), 16);
        assert_eq!(damaged, vec![1]);
        assert!(!a.has_pending());
    }

    #[test]
    fn empty_images_become_valid_empty_entries() {
        let mut a = atlas_with_glyphs(1);
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
        a.raster_done(fake_done(&out[0], 0, 0));
        let mut sink = VecSink::default();
        let (mut uploads, mut damaged) = (Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut curve_tables()),
            UPLOAD_BUDGET_BYTES,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        assert!(uploads.is_empty());
        let base = a.set_base(0, 11 * 64).unwrap();
        assert_eq!(en.get(base).valid, 1);
        assert_eq!(en.get(base).wh, [0, 0]);
        out.clear();
        a.ensure(ctx, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
        assert!(out.is_empty(), "a space is not requested twice");
    }

    #[test]
    fn a_new_set_covers_its_whole_region_with_invalid_entries() {
        let mut a = atlas_with_glyphs(3);
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
        let base = a.set_base(0, 11 * 64).unwrap();
        let cap = a.sets()[0].2;
        assert!(en.len() >= base + cap * EXACT_BINS);
        assert_eq!(en.get(base + 2 * EXACT_BINS).valid, 0);
    }

    #[test]
    fn a_placement_that_waits_for_a_glyph_in_flight_is_damaged_when_it_lands() {
        let mut a = atlas_with_glyphs(3);
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[100, 101]), 7, &mut eb, &mut en, &mut out);
        a.ensure(ctx, &uses(&[101]), 9, &mut eb, &mut en, &mut out);
        assert_eq!(out.len(), 1, "no second request for glyph 1");
        a.raster_done(fake_done(&out[0], 5, 7));
        let mut sink = VecSink::default();
        let (mut uploads, mut damaged) = (Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut curve_tables()),
            UPLOAD_BUDGET_BYTES,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        damaged.sort_unstable();
        assert_eq!(
            damaged,
            vec![7, 9],
            "both placements redraw once the glyph is there"
        );
        a.ensure(ctx, &uses(&[100, 101]), 11, &mut eb, &mut en, &mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn ladder_buckets_follow_the_shaders_formula() {
        assert_eq!(ladder_bucket(5.0), 0);
        assert_eq!(
            ladder_bucket(11.0),
            2,
            "the 11 px label takes the 11.31 bucket"
        );
        assert_eq!(ladder_bucket(16.0), 3);
        assert_eq!(ladder_bucket(64.0), 7);
        assert_eq!(ladder_bucket(200.0), 7);
        for k in 0..400 {
            let ppem = 5.66 + k as f32 * 0.146;
            let r = ppem / LADDER_PPEM[ladder_bucket(ppem) as usize];
            assert!((0.83..=1.2).contains(&r), "{ppem}: {r}");
        }
    }

    #[test]
    fn a_ladder_set_is_per_face_and_bucket_with_one_entry_per_glyph() {
        let mut a = atlas_with_glyphs(3);
        let (mut eb, mut en) = tables();
        let mut lb = Table::new(TableId::LadderBase, NONE, 0, 0);
        let mut out = Vec::new();
        a.ensure_ladder(1.0, &uses(&[100, 101]), 4, &mut lb, &mut en, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].bins, out[0].hinted), (1, false));
        assert_eq!(out[0].ppem_64, (LADDER_PPEM[2] * 64.0).round() as u32);
        let base = a.ladder_set_base(0, 2).unwrap();
        assert_eq!(lb.get(2), base, "ladder_base[face · 8 + bucket]");
        out.clear();
        a.ensure_ladder(1.02, &uses(&[100]), 5, &mut lb, &mut en, &mut out);
        assert!(out.is_empty());
        let mut done = RasterDone {
            set: 0,
            rows: vec![4],
            ..Default::default()
        };
        a.ensure_ladder(1.0, &uses(&[102]), 6, &mut lb, &mut en, &mut out);
        let req = out.pop().unwrap();
        done.set = req.set;
        for g in &req.glyphs {
            let offset = done.data.len() as u32;
            done.data.extend(std::iter::repeat_n(9, 12));
            done.images.push(RasterImage {
                g_local: g.g_local,
                bin: 0,
                w: 3,
                h: 4,
                left: 0,
                top: 4,
                offset,
            });
        }
        a.raster_done(done);
        let (mut sink, mut uploads, mut damaged) = (VecSink::default(), Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut curve_tables()),
            UPLOAD_BUDGET_BYTES,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        assert_eq!(uploads.len(), 1);
        assert_eq!(en.get(base + 2).valid, 1, "glyph 2 of the face, one bin");
        let _ = eb.get(0);
        eb.write(0, 0);
    }

    #[test]
    fn curves_are_built_once_per_glyph_and_staged_into_the_table() {
        let mut a = atlas_with_glyphs(2);
        let mut out = Vec::new();
        a.ensure_curves(&[100, 101], &mut out);
        a.ensure_curves(&[100], &mut out);
        assert_eq!(out.len(), 1, "one request per face, each slot once");
        assert_eq!(
            out[0].curves.iter().map(|c| c.0).collect::<Vec<_>>(),
            vec![100, 101]
        );
        assert!(!a.has_curves(100));
        a.wait_for_curves(8);
        let done = RasterDone {
            set: CURVE_SET,
            curves: vec![(100, vec![1, 2, 3, 4]), (101, Vec::new())],
            ..Default::default()
        };
        a.raster_done(done);
        let (mut eb, mut en, mut c) = (
            Table::new(TableId::ExactBase, NONE, 0, 0),
            Table::new(TableId::RasterEntries, RasterEntry::default(), 0, 0),
            curve_tables(),
        );
        let (mut sink, mut uploads, mut damaged) = (VecSink::default(), Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut c),
            UPLOAD_BUDGET_BYTES,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        assert!(a.has_curves(100) && a.has_curves(101));
        assert_eq!(c.0.get(100), 0, "the glyph's first word");
        assert_eq!(c.0.get(101), NONE, "no outline: no curves");
        assert_eq!((c.1.get(0), c.1.get(3)), (1, 4));
        assert_eq!(
            damaged,
            vec![8],
            "a placement waiting for curves is redrawn"
        );
        assert!(a.is_quiet());
    }

    #[test]
    fn the_stages_glyphs_have_sets_of_their_own_and_ask_the_worker_for_the_database_face() {
        let mut a = atlas_with_glyphs(1);
        let stage_face = STAGE_FACE_BASE;
        a.define_font(250, stage_face, 11.0);
        a.define_glyph(
            16_384,
            GlyphMeta {
                face: stage_face,
                gid: 77,
                g_local: 0,
            },
        );
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[100]), 1, &mut eb, &mut en, &mut out);
        let stage_uses: GlyphUses =
            vec![(250u32, vec![16_384u32].into_boxed_slice())].into_boxed_slice();
        a.ensure(ctx, &stage_uses, 2, &mut eb, &mut en, &mut out);
        assert_eq!(out.len(), 2, "one request per set");
        assert_ne!(out[0].set, out[1].set);
        assert_eq!(
            (out[0].face, out[1].face),
            (0, 0),
            "the worker scales the database's face"
        );
        assert_eq!(
            out[1].glyphs,
            vec![GlyphReq {
                gid: 77,
                g_local: 0
            }]
        );
        assert_ne!(a.set_base(0, 11 * 64), a.set_base(stage_face, 11 * 64));
        assert_eq!(
            eb.get(ctx * MAX_FONT_INST + 250),
            a.set_base(stage_face, 11 * 64).unwrap()
        );
        let mut lb = Table::new(TableId::LadderBase, NONE, 0, 0);
        out.clear();
        a.ensure_ladder(1.0, &stage_uses, 2, &mut lb, &mut en, &mut out);
        assert_eq!((out.len(), out[0].face), (1, 0));
        assert_ne!(lb.get(stage_face as u32 * 8 + 2), NONE);
        assert_eq!(lb.get(2), NONE, "face 0's cell untouched");
        out.clear();
        a.ensure_curves(&[100, 16_384], &mut out);
        assert_eq!(out.len(), 1, "one request for the one database face");
        assert_eq!(
            (out[0].face, out[0].curves.clone()),
            (0, vec![(100, 40), (16_384, 77)])
        );
        assert_eq!(db_face(stage_face + 3), 3);
        assert_eq!(db_face(3), 3);
    }

    /// An atlas, its exact bases, entries and curve tables, and the uses of its glyphs.
    type Rig = (
        ExactAtlas,
        Table<u32>,
        Table<RasterEntry>,
        (Table<u32>, Table<u32>),
        GlyphUses,
    );

    /// An atlas of one page and 64 glyphs of 11 px whose four bins of 120 × 120 fill it exactly.
    fn full_page_atlas(evict: bool) -> Rig {
        let mut a = ExactAtlas::with_budget(1, evict);
        a.define_font(3, 0, 11.0);
        for k in 0..64 {
            a.define_glyph(
                100 + k,
                GlyphMeta {
                    face: 0,
                    gid: k as u16 + 3,
                    g_local: k,
                },
            );
        }
        let (eb, en) = tables();
        let slots: Vec<u32> = (100..164).collect();
        (a, eb, en, curve_tables(), uses(&slots))
    }

    /// Ensures `u` at `ctx` and lands the request with 120 × 120 images; returns its rows damaged.
    fn land(
        a: &mut ExactAtlas,
        ctx: u32,
        u: &GlyphUses,
        eb: &mut Table<u32>,
        en: &mut Table<RasterEntry>,
        c: &mut (Table<u32>, Table<u32>),
    ) -> Vec<Row> {
        let mut out = Vec::new();
        a.ensure(ctx, u, 7, eb, en, &mut out);
        for r in &out {
            a.raster_done(fake_done(r, 120, 120));
        }
        let (mut sink, mut uploads, mut damaged) = (VecSink::default(), Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(eb, en, c),
            u32::MAX,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        damaged
    }

    fn uploads_now(
        a: &mut ExactAtlas,
        eb: &mut Table<u32>,
        en: &mut Table<RasterEntry>,
        c: &mut (Table<u32>, Table<u32>),
    ) -> usize {
        let (mut sink, mut uploads, mut damaged) = (VecSink::default(), Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(eb, en, c),
            u32::MAX,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        uploads.len()
    }

    #[test]
    fn a_full_atlas_evicts_the_set_no_view_draws_and_frees_it_once_its_frames_are_done() {
        let (mut a, mut eb, mut en, mut c, u) = full_page_atlas(true);
        let one = a.ctx_for_scale(1.0);
        a.begin_frame(&[one], 0, 0);
        assert_eq!(land(&mut a, one, &u, &mut eb, &mut en, &mut c), vec![7]);
        let old = a.set_base(0, 11 * 64).unwrap();
        assert_eq!((a.pages(), eb.get(one * MAX_FONT_INST + 3)), (1, old));
        let two = a.ctx_for_scale(2.0);
        a.begin_frame(&[two], 1, 0);
        land(&mut a, two, &u, &mut eb, &mut en, &mut c);
        assert_eq!(a.stats.evictions, 1);
        assert_eq!(
            eb.get(one * MAX_FONT_INST + 3),
            NONE,
            "the evicted set is named by no cell"
        );
        assert_eq!(a.set_base(0, 11 * 64), None);
        assert!(a.has_pending(), "the new size waits for the room");
        a.begin_frame(&[two], 2, 0);
        assert_eq!(uploads_now(&mut a, &mut eb, &mut en, &mut c), 0);
        a.begin_frame(&[two], 3, 1);
        assert_eq!(uploads_now(&mut a, &mut eb, &mut en, &mut c), 256);
        let new = a.set_base(0, 22 * 64).unwrap();
        assert_eq!((a.pages(), eb.get(two * MAX_FONT_INST + 3)), (1, new));
        assert_eq!(
            en.get(new + 63 * 4 + 3).valid,
            1,
            "the last glyph's last bin"
        );
        assert!(a.is_quiet());
        let m = a.memory();
        assert_eq!(
            (m.pages, m.exact_sets, m.evictions, m.used_texels),
            (1, 1, 1, 256 * 122 * 122),
            "cells with their one-texel border"
        );
    }

    #[test]
    fn a_set_a_view_draws_now_is_never_evicted() {
        let (mut a, mut eb, mut en, mut c, u) = full_page_atlas(true);
        let one = a.ctx_for_scale(1.0);
        a.begin_frame(&[one], 0, 0);
        land(&mut a, one, &u, &mut eb, &mut en, &mut c);
        let two = a.ctx_for_scale(2.0);
        a.begin_frame(&[one, two], 1, 1);
        land(&mut a, two, &u, &mut eb, &mut en, &mut c);
        assert_eq!(a.stats.evictions, 0);
        assert_eq!(
            a.stats.atlas_refused, 256,
            "each of the 64 glyphs' four images refused once"
        );
        assert_eq!(
            eb.get(one * MAX_FONT_INST + 3),
            a.set_base(0, 11 * 64).unwrap()
        );
        assert!(a.is_quiet(), "a refused glyph does not keep the text busy");
        let (mut b, mut eb, mut en, mut c, u) = full_page_atlas(false);
        let one = b.ctx_for_scale(1.0);
        b.begin_frame(&[one], 0, 0);
        land(&mut b, one, &u, &mut eb, &mut en, &mut c);
        let two = b.ctx_for_scale(2.0);
        b.begin_frame(&[two], 1, 1);
        land(&mut b, two, &u, &mut eb, &mut en, &mut c);
        assert_eq!((b.stats.evictions, b.stats.atlas_refused), (0, 256));
    }

    #[test]
    fn an_evicted_sets_region_serves_the_next_set_with_every_entry_invalid() {
        let (mut a, mut eb, mut en, mut c, u) = full_page_atlas(true);
        let one = a.ctx_for_scale(1.0);
        a.begin_frame(&[one], 0, 0);
        land(&mut a, one, &u, &mut eb, &mut en, &mut c);
        let old = a.set_base(0, 11 * 64).unwrap();
        let entries = a.memory().entries;
        let two = a.ctx_for_scale(2.0);
        a.begin_frame(&[two], 1, 1);
        land(&mut a, two, &u, &mut eb, &mut en, &mut c);
        a.begin_frame(&[two], 2, 2);
        uploads_now(&mut a, &mut eb, &mut en, &mut c);
        let three = a.ctx_for_scale(3.0);
        a.begin_frame(&[three], 3, 3);
        let mut out = Vec::new();
        a.ensure(three, &u, 7, &mut eb, &mut en, &mut out);
        assert_eq!(
            a.set_base(0, 33 * 64),
            Some(old),
            "the left region taken again"
        );
        assert!(
            (0..256).all(|k| en.get(old + k).valid == 0),
            "no entry of scale 1 reads as valid"
        );
        assert_eq!(
            a.memory().entries,
            entries * 2,
            "two regions in all, however many sizes come"
        );
    }

    #[test]
    fn contexts_past_the_cap_take_new_scales_with_their_cells_cleared() {
        let mut a = atlas_with_glyphs(1);
        let (mut eb, mut en) = tables();
        let mut out = Vec::new();
        let mut first = NONE;
        for k in 0..MAX_CTXS {
            let ctx = a.ctx_for_scale(1.0 + k as f32 * 0.01);
            a.begin_frame(&[ctx], k as u64, k as u64);
            a.ensure(ctx, &uses(&[100]), 0, &mut eb, &mut en, &mut out);
            if k == 0 {
                first = ctx;
            }
        }
        assert_ne!(eb.get(first * MAX_FONT_INST + 3), NONE);
        let last = a.ctx_for_scale(1.0 + (MAX_CTXS - 1) as f32 * 0.01);
        a.begin_frame(&[last], 99, 99);
        let fresh = a.ctx_for_scale(5.0);
        assert_eq!(
            (fresh, a.memory().ctxs, a.stats.ctxs_recycled),
            (first, MAX_CTXS as u32, 1)
        );
        assert_eq!(a.ctx_scale(fresh), 5.0);
        let none: GlyphUses = Vec::new().into_boxed_slice();
        a.ensure(fresh, &none, 0, &mut eb, &mut en, &mut out);
        assert_eq!(eb.get(fresh * MAX_FONT_INST + 3), NONE);
    }

    #[test]
    fn a_set_that_outgrows_its_rows_moves_and_keeps_its_entries() {
        let mut a = ExactAtlas::new();
        a.define_font(3, 0, 11.0);
        a.define_glyph(
            1,
            GlyphMeta {
                face: 0,
                gid: 5,
                g_local: 0,
            },
        );
        a.define_glyph(
            2,
            GlyphMeta {
                face: 0,
                gid: 6,
                g_local: 5000,
            },
        );
        let (mut eb, mut en) = tables();
        let ctx = a.ctx_for_scale(1.0);
        let mut out = Vec::new();
        a.ensure(ctx, &uses(&[1]), 0, &mut eb, &mut en, &mut out);
        a.raster_done(fake_done(&out[0], 4, 4));
        let mut sink = VecSink::default();
        let (mut uploads, mut damaged) = (Vec::new(), Vec::new());
        a.take_uploads(
            &mut sink,
            text_tables(&mut eb, &mut en, &mut curve_tables()),
            UPLOAD_BUDGET_BYTES,
            &mut uploads,
            &mut damaged,
        )
        .unwrap();
        let old_base = a.set_base(0, 11 * 64).unwrap();
        let old_entry = en.get(old_base);
        assert_eq!(old_entry.valid, 1);
        out.clear();
        a.ensure(ctx, &uses(&[2]), 0, &mut eb, &mut en, &mut out);
        let new_base = a.set_base(0, 11 * 64).unwrap();
        assert_ne!(new_base, old_base);
        assert_eq!(
            eb.get(ctx * MAX_FONT_INST + 3),
            new_base,
            "exact_base follows the set"
        );
        assert_eq!(en.get(new_base), old_entry, "entries moved with it");
        assert_eq!(
            out[0].glyphs,
            vec![GlyphReq {
                gid: 6,
                g_local: 5000
            }]
        );
    }
}
