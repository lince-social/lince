//! Dormant cards' titles, drawn by the Stage (render's DR-63; shell's DS-59 source,
//! `Placements::summary_title`). A row that a view draws at Summary or Live while Content has built
//! nothing for it (start-up, a cold workspace, panning onto unbuilt cards) shows a *stand-in
//! summary* — its box in its summary colour and its stored title — until Content's own summary
//! replaces it.
//!
//! - **Shaping** is the raster worker's (`text::titles`: the worker holds the fonts, the Stage
//!   never shapes). The Stage asks for each distinct title once, in [`TITLE_SET`] requests of up to
//!   [`TITLES_PER_REQUEST`], and keeps the answers ([`SHAPES_KEPT`], least recently used first
//!   out) with their glyphs already given slots of its own.
//! - **The Stage's glyphs** live in its own part of the append-only tables: the top
//!   [`STAGE_GLYPHS`] glyph slots and [`STAGE_FONT_INSTS`] font instances, in the Stage's face
//!   namespace ([`STAGE_FACE_BASE`]` + f`), so their raster sets never share rows with Content's.
//!   Their curves are asked for when they are defined, as Content's are (T2).
//! - **A stand-in** is one range of the Stage's arena: the box (the proxy's `Rect`), then one glyph
//!   prim per glyph with an outline, all `ROOT_DIRECT` on the row's root. The glyphs carry the
//!   Stage's `SCREEN_SIZED` prim flag: logical px from the box's top-left, at the UI label size
//!   and inset of a Summary chunk (C3), drawn from the view's label context, clipped by a clip of
//!   the Stage's over the box (one slot per box size, shared by every stand-in of that size).
//! - **The draw list** draws a row's stand-in as one command where it would draw its proxy at
//!   Summary or Live, so stacking stays exact. Stand-ins are made when a list is rebuilt (only
//!   then can a row become eligible) and let go when no list draws them. Content's first summary
//!   for a row rebuilds the lists that show it, which then draw Content's and drop the stand-in.

use super::{Stage, TextMode};
use crate::geom::Rect;
use crate::host::Host;
use crate::scene::alloc::ArenaRange;
use crate::scene::chunk::GlyphUses;
use crate::scene::types::{
    ClipGpu, FontInstGpu, GlyphInfo, Kind, NONE, Prim, StyleId, prim_flags, root_flags,
    stage_prim_flags,
};
use crate::shell::placements::{ContentRef, Row};
use crate::shell::view::{Lod, VisRow};
use crate::text::exact::{GlyphMeta, STAGE_FACE_BASE, TITLE_SET};
use crate::text::font::FaceId;
use crate::text::raster::{RasterRequest, ShapedTitle, TitleReq};
#[cfg(feature = "measure")]
use crate::time::now_ns;
use lince_wire::TableWriter;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// The UI label size of a summary, logical px per em (C3; Content's summaries use the same).
pub const LABEL_PX: f32 = 11.0;
/// The label's pen origin from the box's top-left, logical px (C3, as Content's summaries).
pub const LABEL_PAD: [f32; 2] = [4.0, 2.0];
/// Glyph slots of the Stage's own: the top of the glyph-info table.
pub const STAGE_GLYPHS: u32 = 2048;
/// Font instances of the Stage's own: the top of the font-instance table.
pub const STAGE_FONT_INSTS: u32 = 8;
/// Titles per shaping request: the first answers come back while later titles are shaped.
pub const TITLES_PER_REQUEST: usize = 64;
/// Glyphs drawn of one title at most: a label is one line, cut by its box.
pub const MAX_TITLE_GLYPHS: usize = 256;
/// Shaped titles kept; past it the least recently used quarter goes.
pub const SHAPES_KEPT: usize = 4096;
/// The title's colour on a dark box and on a light one (opaque, so premultiplied as written).
const TEXT_LIGHT: u32 = 0xFFEE_E6E2;
const TEXT_DARK: u32 = 0xFF28_201C;

/// A title the worker shaped, its glyphs given slots of the Stage's own.
#[derive(Debug)]
struct Shape {
    /// (glyph slot, font instance, pen x, pen y): logical px from the label's origin; glyphs with
    /// an outline only.
    glyphs: Box<[(u32, u32, f32, f32)]>,
    /// Its font instances and glyph slots, for the text ensure.
    uses: Arc<GlyphUses>,
    used: u64,
    /// The advance width of the line, logical px (an overlay label is centred by it, DR-101).
    width: f32,
}

/// One row's stand-in summary.
#[derive(Debug)]
struct StandIn {
    title: Arc<str>,
    /// The box it was encoded for, units, and its fill.
    size: [f32; 2],
    colour: u32,
    range: ArenaRange,
    clip_key: (u32, u32),
    uses: Arc<GlyphUses>,
    /// Views whose current list draws it.
    refs: u32,
    /// The label contexts its text was ensured at: once each (the sets keep their glyphs).
    ensured: Vec<u32>,
}

/// The stand-ins by row: a slot per row of the placement table (at most `ROW_CAPACITY`), so a
/// lookup is an index, not a hash.
#[derive(Debug, Default)]
struct StandIns {
    by_row: Vec<Option<StandIn>>,
    len: usize,
}

impl StandIns {
    fn get(&self, row: &Row) -> Option<&StandIn> {
        self.by_row.get(*row as usize)?.as_ref()
    }

    fn get_mut(&mut self, row: &Row) -> Option<&mut StandIn> {
        self.by_row.get_mut(*row as usize)?.as_mut()
    }

    fn contains_key(&self, row: &Row) -> bool {
        self.get(row).is_some()
    }

    fn remove(&mut self, row: &Row) -> Option<StandIn> {
        let s = self.by_row.get_mut(*row as usize)?.take();
        self.len -= usize::from(s.is_some());
        s
    }

    fn insert(&mut self, row: Row, s: StandIn) {
        let i = row as usize;
        if self.by_row.len() <= i {
            self.by_row.resize_with(i + 1, || None);
        }
        self.len += usize::from(self.by_row[i].is_none());
        self.by_row[i] = Some(s);
    }

    fn len(&self) -> usize {
        self.len
    }
}

/// The Stage's dormant titles: its glyph tables, the shaped titles and the stand-ins.
#[derive(Debug)]
pub(crate) struct Titles {
    fonts: TableWriter<FontInstGpu>,
    glyphs: TableWriter<GlyphInfo>,
    /// (database face, size bits) → font instance.
    font_of: HashMap<(FaceId, u32), u32>,
    /// (database face, glyph id) → (glyph slot, whether it has an outline).
    slot_of: HashMap<(FaceId, u16), (u32, bool)>,
    next_font: u32,
    next_glyph: u32,
    /// Glyphs defined per database face: the next dense index.
    per_face: Vec<u32>,
    shapes: HashMap<Arc<str>, Shape>,
    /// Titles asked of the worker and not answered, with the rows that wait for them.
    asked: HashMap<Arc<str>, Vec<Row>>,
    to_ask: Vec<Arc<str>>,
    standins: StandIns,
    /// The rows each view's current list draws as stand-ins.
    by_view: Vec<Vec<Row>>,
    /// Clips over boxes, by size bits: (slot, stand-ins using it).
    clips: HashMap<(u32, u32), (u32, u32)>,
    /// Stand-ins made by the current rebuild, freed after it when no list draws them.
    fresh: Vec<Row>,
    /// Scratch for the rows a rebuild draws.
    drawn: Vec<Row>,
    tick: u64,
    /// The root slots of the workspaces' overlays (render's DR-101): their labels are shaped here.
    pub(crate) overlay_roots: crate::scene::overlay::RootPool,
}

impl Titles {
    /// The Stage's parts of the font-instance and glyph-info tables.
    pub(crate) fn new(fonts: TableWriter<FontInstGpu>, glyphs: TableWriter<GlyphInfo>) -> Titles {
        let (next_font, next_glyph) = (fonts.range().start, glyphs.range().start);
        Titles {
            fonts,
            glyphs,
            font_of: HashMap::new(),
            slot_of: HashMap::new(),
            next_font,
            next_glyph,
            per_face: Vec::new(),
            shapes: HashMap::new(),
            asked: HashMap::new(),
            to_ask: Vec::new(),
            standins: StandIns::default(),
            by_view: Vec::new(),
            clips: HashMap::new(),
            fresh: Vec::new(),
            drawn: Vec::new(),
            tick: 0,
            overlay_roots: crate::scene::overlay::RootPool::default(),
        }
    }

    /// The shaped line `text` (an overlay label, DR-101): its glyphs as (glyph slot, font instance,
    /// pen x, pen y) in logical px from the line's top-left, its advance width, and its glyph uses
    /// for the text ensure. `None` until the worker has shaped it ([`Titles::want`]).
    #[allow(
        clippy::type_complexity,
        reason = "the shaped glyphs, the width and the glyphs it uses"
    )]
    pub(crate) fn shaped(
        &mut self,
        text: &Arc<str>,
    ) -> Option<(&[(u32, u32, f32, f32)], f32, Arc<GlyphUses>)> {
        self.tick += 1;
        let tick = self.tick;
        let shape = self.shapes.get_mut(text)?;
        shape.used = tick;
        Some((&shape.glyphs[..], shape.width, shape.uses.clone()))
    }

    /// Queues `text` for the worker unless it is shaped or asked already; no row waits for it
    /// (the overlay hears every answer). `Stage::ask_titles` sends the queue.
    pub(crate) fn want(&mut self, text: &Arc<str>) {
        if !self.shapes.contains_key(text) && !self.asked.contains_key(text) {
            self.asked.insert(text.clone(), Vec::new());
            self.to_ask.push(text.clone());
        }
    }

    /// What a list draws for `row` instead of its proxy: its stand-in's prims and bounds.
    pub(crate) fn standin(&self, row: Row) -> Option<(ArenaRange, Rect)> {
        self.standins
            .get(&row)
            .map(|s| (s.range, Rect::from_xywh(0.0, 0.0, s.size[0], s.size[1])))
    }

    /// Takes the scratch vector for the rows a rebuild draws.
    pub(crate) fn take_drawn(&mut self) -> Vec<Row> {
        let mut v = std::mem::take(&mut self.drawn);
        v.clear();
        v
    }
}

/// The title's colour on a box of fill `fill` (premultiplied RGBA8): light on a dark box, dark
/// on a light one.
fn text_colour(fill: u32) -> u32 {
    let (r, g, b, a) = (
        fill & 255,
        (fill >> 8) & 255,
        (fill >> 16) & 255,
        fill >> 24,
    );
    if a == 0 {
        return TEXT_LIGHT;
    }
    let k = 255.0 / a as f32;
    let luma = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) * k;
    if luma > 150.0 { TEXT_DARK } else { TEXT_LIGHT }
}

impl<H: Host> Stage<H> {
    /// Whether view `vi` draws `v` as a stand-in: at Summary or Live, with a stored title that is
    /// not empty, where its list would draw its proxy (no summary chunk, no Live chunks, no
    /// picture of the Stage's own).
    fn wants_standin(&self, vi: u32, v: VisRow) -> bool {
        if v.occluded || v.lod < Lod::Summary {
            return false;
        }
        let row = v.row as usize;
        let proxy = match self.shell.placements.content[row] {
            ContentRef::Native(i) => {
                self.items
                    .get(i as usize)
                    .is_none_or(|it| it.drawn_level(v.lod) == Lod::Proxy)
                    && super::spatial::flat_prims(&self.spatial, vi, v.row).is_none()
            }
            ContentRef::None => true,
            ContentRef::Window(_) => false,
        };
        proxy
            && self
                .shell
                .placements
                .summary_title
                .get(row)
                .is_some_and(|t| t.as_ref().is_some_and(|t| !t.is_empty()))
    }

    /// Whether row `row`'s stand-in shows its title, box and colour now.
    fn standin_current(&self, row: Row) -> bool {
        let i = row as usize;
        let pl = &self.shell.placements;
        let (Some(s), Some(Some(title))) =
            (self.titles.standins.get(&row), pl.summary_title.get(i))
        else {
            return false;
        };
        let h = pl.half_ext[i];
        (Arc::ptr_eq(&s.title, title) || s.title == *title)
            && s.size == [2.0 * h[0], 2.0 * h[1]]
            && s.colour == pl.summary_colour[i]
    }

    /// Before view `vi`'s list is rebuilt: each row it will draw as a stand-in has one that shows
    /// its title, box and colour now (encoded from the shaped title), or waits for its title's
    /// shape, which is asked of the worker once. O(visible rows); a row whose stand-in is current
    /// costs one lookup by row.
    pub(crate) fn prepare_standins(&mut self, vi: u32) {
        #[cfg(feature = "measure")]
        let t0 = now_ns();
        for k in 0..self.shell.views[vi as usize].visible.len() {
            let v = self.shell.views[vi as usize].visible[k];
            if !self.wants_standin(vi, v) || self.standin_current(v.row) {
                continue;
            }
            let Some(Some(title)) = self
                .shell
                .placements
                .summary_title
                .get(v.row as usize)
                .cloned()
            else {
                continue;
            };
            if self.titles.shapes.contains_key(&title) {
                self.encode_standin(v.row, &title);
            } else {
                match self.titles.asked.get_mut(&title) {
                    Some(rows) => {
                        if rows.last() != Some(&v.row) {
                            rows.push(v.row);
                        }
                    }
                    None => {
                        self.titles.asked.insert(title.clone(), vec![v.row]);
                        self.titles.to_ask.push(title);
                    }
                }
            }
        }
        self.ask_titles();
        self.text.stats.standin_passes += 1;
        #[cfg(feature = "measure")]
        {
            self.text.stats.standin_ns += now_ns() - t0;
        }
        self.publish_standin_stats();
    }

    /// The live counters of the stand-in work, in the shared status.
    fn publish_standin_stats(&self) {
        #[cfg(feature = "measure")]
        self.status
            .standin_ns
            .store(self.text.stats.standin_ns, Ordering::Relaxed);
        self.status
            .standin_passes
            .store(self.text.stats.standin_passes, Ordering::Relaxed);
        self.status
            .standins
            .store(self.titles.standins.len() as u64, Ordering::Relaxed);
    }

    /// Sends the titles not asked yet to the raster worker, [`TITLES_PER_REQUEST`] a request.
    pub(super) fn ask_titles(&mut self) {
        if self.titles.to_ask.is_empty() {
            return;
        }
        while !self.titles.to_ask.is_empty() {
            let n = self.titles.to_ask.len().min(TITLES_PER_REQUEST);
            let titles = self
                .titles
                .to_ask
                .drain(..n)
                .map(|text| TitleReq {
                    text,
                    face: 0,
                    size: LABEL_PX,
                })
                .collect();
            self.links.raster_tx.send(RasterRequest {
                set: TITLE_SET,
                titles,
                ..Default::default()
            });
            self.status.raster_requests.fetch_add(1, Ordering::Relaxed);
            self.text.titles_sent();
        }
        self.status.text_quiet.store(false, Ordering::Relaxed);
    }

    /// The worker's answer to a request of titles: each title's glyphs get slots of the Stage's
    /// own (their curves asked for), and the rows that waited for it have their lists rebuilt and
    /// their boxes drawn again, now with the title.
    pub(crate) fn titles_shaped(&mut self, shaped: Vec<ShapedTitle>) {
        #[cfg(feature = "measure")]
        let t0 = now_ns();
        self.text.titles_done(shaped.len());
        let mut new_slots = Vec::new();
        for t in shaped {
            let shape = self.resolve_title(&t, &mut new_slots);
            self.titles.shapes.insert(t.text.clone(), shape);
            if let Some(mut rows) = self.titles.asked.remove(&t.text) {
                rows.sort_unstable();
                rows.dedup();
                for row in rows {
                    self.dirty_lists_of(row);
                    let b = self.row_text_bounds(row);
                    self.damage_row(row, &b);
                }
            }
        }
        if !new_slots.is_empty() {
            self.text
                .ensure_curves(&new_slots, &mut self.raster_scratch);
            self.send_raster_requests();
        }
        self.evict_shapes();
        self.overlay_texts_shaped();
        #[cfg(feature = "measure")]
        {
            self.text.stats.standin_ns += now_ns() - t0;
        }
        self.publish_standin_stats();
    }

    /// A shaped title in slots of the Stage's own: its font instances and glyphs defined on first
    /// use; a glyph without an outline is left out, and so is one with no slot left.
    fn resolve_title(&mut self, t: &ShapedTitle, new_slots: &mut Vec<u32>) -> Shape {
        let mut glyphs = Vec::with_capacity(t.glyphs.len().min(MAX_TITLE_GLYPHS));
        let mut uses: Vec<(u32, Vec<u32>)> = Vec::new();
        for g in t.glyphs.iter().take(MAX_TITLE_GLYPHS) {
            let upem = t.upem.iter().find(|u| u.0 == g.face).map_or(1000, |u| u.1);
            let Some(fi) = self.stage_font(g.face, t.size, upem) else {
                continue;
            };
            let Some((slot, visible)) = self.stage_glyph(g.face, g.gid, g.bbox, new_slots) else {
                continue;
            };
            if !visible {
                continue;
            }
            glyphs.push((slot, fi, g.x, g.y));
            match uses.iter_mut().find(|u| u.0 == fi) {
                Some(u) => {
                    if !u.1.contains(&slot) {
                        u.1.push(slot);
                    }
                }
                None => uses.push((fi, vec![slot])),
            }
        }
        self.titles.tick += 1;
        let uses: GlyphUses = uses
            .into_iter()
            .map(|(fi, s)| (fi, s.into_boxed_slice()))
            .collect();
        Shape {
            glyphs: glyphs.into_boxed_slice(),
            uses: Arc::new(uses),
            used: self.titles.tick,
            width: if t.width.is_finite() {
                t.width.max(0.0)
            } else {
                0.0
            },
        }
    }

    /// The Stage's font instance of database face `face` at `size` logical px, defined on first
    /// use in its part of the table and in the atlas (in the Stage's face namespace).
    fn stage_font(&mut self, face: FaceId, size: f32, upem: u16) -> Option<u32> {
        let key = (face, size.to_bits());
        if let Some(&fi) = self.titles.font_of.get(&key) {
            return Some(fi);
        }
        let fi = self.titles.next_font;
        let atlas_face = STAGE_FACE_BASE.checked_add(face)?;
        if !self.titles.fonts.range().contains(&fi) {
            self.text.stats.standins_refused += 1;
            return None;
        }
        self.titles
            .fonts
            .write(
                fi,
                &FontInstGpu {
                    size,
                    inv_upem: 1.0 / f32::from(upem.max(1)),
                    face: u32::from(atlas_face),
                    flags: 0,
                },
            )
            .ok()?;
        self.titles.next_font += 1;
        self.titles.font_of.insert(key, fi);
        self.text.define_font(fi, atlas_face, size);
        Some(fi)
    }

    /// The Stage's glyph slot of glyph `gid` of database face `face`, defined on first use (its
    /// box and dense index in the table, its meta in the atlas). A glyph with an outline joins
    /// `new_slots`, whose curves are asked for.
    fn stage_glyph(
        &mut self,
        face: FaceId,
        gid: u16,
        bbox: [i16; 4],
        new_slots: &mut Vec<u32>,
    ) -> Option<(u32, bool)> {
        if let Some(&hit) = self.titles.slot_of.get(&(face, gid)) {
            return Some(hit);
        }
        let slot = self.titles.next_glyph;
        let atlas_face = STAGE_FACE_BASE.checked_add(face)?;
        if !self.titles.glyphs.range().contains(&slot) {
            self.text.stats.standins_refused += 1;
            return None;
        }
        let f = face as usize;
        if self.titles.per_face.len() <= f {
            self.titles.per_face.resize(f + 1, 0);
        }
        let g_local = self.titles.per_face[f];
        self.titles
            .glyphs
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
        self.titles.per_face[f] += 1;
        self.titles.next_glyph += 1;
        let visible = bbox[2] > bbox[0] && bbox[3] > bbox[1];
        self.titles.slot_of.insert((face, gid), (slot, visible));
        self.text.define_glyph(
            slot,
            GlyphMeta {
                face: atlas_face,
                gid,
                g_local,
            },
        );
        self.text.stats.stage_glyphs += 1;
        if visible {
            new_slots.push(slot);
        }
        Some((slot, visible))
    }

    /// Lets the least recently used quarter of the shaped titles go once there are more than
    /// [`SHAPES_KEPT`]. A stand-in keeps its prims; one encoded again later asks for its title
    /// again.
    fn evict_shapes(&mut self) {
        if self.titles.shapes.len() <= SHAPES_KEPT {
            return;
        }
        let mut used: Vec<u64> = self.titles.shapes.values().map(|s| s.used).collect();
        let k = used.len() / 4;
        let (_, &mut cut, _) = used.select_nth_unstable(k);
        self.titles.shapes.retain(|_, s| s.used > cut);
    }

    /// Makes row `row`'s stand-in show `title`, its box and its colour, from the shaped title:
    /// nothing when it already does. A replaced stand-in's range is retired and the lists that
    /// may draw it are rebuilt before they draw again. `false` when it could not be made (no
    /// shape, no clip slot, no arena room): the row keeps its proxy.
    fn encode_standin(&mut self, row: Row, title: &Arc<str>) -> bool {
        let i = row as usize;
        let h = self.shell.placements.half_ext[i];
        let size = [2.0 * h[0], 2.0 * h[1]];
        let colour = self.shell.placements.summary_colour[i];
        self.titles.tick += 1;
        let tick = self.titles.tick;
        let Some(shape) = self.titles.shapes.get_mut(title) else {
            return false;
        };
        shape.used = tick;
        let uses = shape.uses.clone();
        let clip_key = (size[0].to_bits(), size[1].to_bits());
        let clip = match self.titles.clips.get_mut(&clip_key) {
            Some(c) => {
                c.1 += 1;
                c.0
            }
            None => {
                let Some(slot) = self.tables.clips.alloc() else {
                    self.text.stats.standins_refused += 1;
                    return false;
                };
                self.tables.clips.write(
                    slot,
                    ClipGpu {
                        rect: [0.0, 0.0, size[0], size[1]],
                        ..Default::default()
                    },
                );
                self.titles.clips.insert(clip_key, (slot, 1));
                slot
            }
        };
        let text = text_colour(colour);
        let flags = prim_flags::ROOT_DIRECT | stage_prim_flags::SCREEN_SIZED;
        self.scratch_prims.clear();
        self.scratch_prims.push(Prim::rect(
            Kind::Rect,
            [0.0, 0.0, size[0], size[1]],
            colour,
            prim_flags::ROOT_DIRECT,
            StyleId(0),
            row,
            0,
        ));
        if let Some(shape) = self.titles.shapes.get(title) {
            for &(slot, fi, x, y) in shape.glyphs.iter() {
                self.scratch_prims.push(Prim {
                    a: [
                        LABEL_PAD[0] + x,
                        LABEL_PAD[1] + y,
                        f32::from_bits(slot),
                        f32::from_bits(fi),
                    ],
                    colour: text,
                    style: Prim::pack_style(Kind::Glyph, flags, 0),
                    node: row,
                    clip,
                });
            }
        }
        let count = self.scratch_prims.len() as u32;
        let Some(range) = self.arena_alloc.alloc(count) else {
            self.release_clip(clip_key);
            self.text.stats.standins_refused += 1;
            return false;
        };
        if self
            .arena
            .write(range.block, range.first, &self.scratch_prims)
            .is_err()
        {
            self.arena_alloc.free(range);
            self.release_clip(clip_key);
            self.text.stats.standins_refused += 1;
            return false;
        }
        let mut refs = 0;
        if let Some(old) = self.titles.standins.remove(&row) {
            refs = old.refs;
            self.retire_standin(old);
            self.dirty_lists_of(row);
        }
        self.titles.standins.insert(
            row,
            StandIn {
                title: title.clone(),
                size,
                colour,
                range,
                clip_key,
                uses,
                refs,
                ensured: Vec::new(),
            },
        );
        self.titles.fresh.push(row);
        self.text.stats.standins_encoded += 1;
        self.text.stats.standin_prims += u64::from(count);
        true
    }

    /// After view `vi`'s list was rebuilt: `drawn` are the rows it draws as stand-ins. Stand-ins
    /// no list draws any more are let go; a drawn one whose text was not ensured at the view's
    /// label context yet is (and on the ladder while its row glides). O(rows drawn before and
    /// now).
    pub(crate) fn standins_drawn(&mut self, vi: u32, mut drawn: Vec<Row>) {
        #[cfg(feature = "measure")]
        let t0 = now_ns();
        let v = vi as usize;
        drawn.sort_unstable();
        if self.titles.by_view.len() <= v {
            self.titles.by_view.resize_with(v + 1, Vec::new);
        }
        for &row in &drawn {
            if let Some(s) = self.titles.standins.get_mut(&row) {
                s.refs += 1;
            }
        }
        let mut old = std::mem::replace(&mut self.titles.by_view[v], drawn);
        for &row in &old {
            if let Some(s) = self.titles.standins.get_mut(&row) {
                s.refs = s.refs.saturating_sub(1);
                if s.refs == 0
                    && let Some(s) = self.titles.standins.remove(&row)
                {
                    self.retire_standin(s);
                }
            }
        }
        let fresh = std::mem::take(&mut self.titles.fresh);
        for &row in &fresh {
            if self.titles.standins.get(&row).is_some_and(|s| s.refs == 0)
                && let Some(s) = self.titles.standins.remove(&row)
            {
                self.retire_standin(s);
            }
        }
        self.titles.fresh = fresh;
        self.titles.fresh.clear();
        let ctx = self.shell.views[v].label_ctx;
        for k in 0..self.titles.by_view[v].len() {
            let row = self.titles.by_view[v][k];
            if self
                .titles
                .standins
                .get(&row)
                .is_some_and(|s| !s.ensured.contains(&ctx))
            {
                self.ensure_standin_text(vi, row);
            }
        }
        old.clear();
        self.titles.drawn = old;
        #[cfg(feature = "measure")]
        {
            self.text.stats.standin_ns += now_ns() - t0;
        }
        self.publish_standin_stats();
    }

    /// C6.5 `ensure_text` for a stand-in in view `vi`: its glyphs' exact sets at the view's label
    /// context, the ladder's while its row glides (or when the ladder is forced), and a wait for
    /// glyphs whose curves have not landed.
    fn ensure_standin_text(&mut self, vi: u32, row: Row) {
        let view = &self.shell.views[vi as usize];
        let (label_ctx, px_per_logical) = (view.label_ctx, view.px_per_logical);
        let Some(uses) = self.titles.standins.get_mut(&row).map(|s| {
            if !s.ensured.contains(&label_ctx) {
                s.ensured.push(label_ctx);
            }
            s.uses.clone()
        }) else {
            return;
        };
        self.text.ensure(
            label_ctx,
            &uses,
            row,
            &mut self.tables.exact_base,
            &mut self.tables.raster_entries,
            &mut self.raster_scratch,
        );
        let gliding = self.shell.placements.motion_flags[row as usize]
            & (root_flags::GLIDE | root_flags::SCALING)
            != 0;
        if gliding || self.cfg.text_mode == TextMode::Ladder {
            self.text.ensure_ladder(
                px_per_logical,
                &uses,
                row,
                &mut self.tables.ladder_base,
                &mut self.tables.raster_entries,
                &mut self.raster_scratch,
            );
        }
        if uses
            .iter()
            .any(|(_, slots)| slots.iter().any(|&s| !self.text.has_curves(s)))
        {
            self.text.wait_for_curves(row);
        }
    }

    /// A row that started gliding: its stand-in's text takes the ladder in every view that draws
    /// it (C6.4).
    pub(crate) fn standin_glides(&mut self, row: Row) {
        if !self.titles.standins.contains_key(&row) {
            return;
        }
        for v in 0..self.titles.by_view.len() {
            if self.titles.by_view[v].binary_search(&row).is_ok() {
                self.ensure_standin_text(v as u32, row);
            }
        }
    }

    /// A stand-in no list draws any more: its prims retired (G5) and its clip released.
    fn retire_standin(&mut self, s: StandIn) {
        self.retire_stage_range(s.range);
        self.release_clip(s.clip_key);
    }

    /// One stand-in less uses the clip of this box size; the last one frees its slot once the
    /// frames submitted so far have completed.
    fn release_clip(&mut self, key: (u32, u32)) {
        if let Some(c) = self.titles.clips.get_mut(&key) {
            c.1 = c.1.saturating_sub(1);
            if c.1 == 0 {
                let slot = c.0;
                self.titles.clips.remove(&key);
                let last = self.gfx.last_submitted();
                self.tables.clips.free(slot, last);
            }
        }
    }

    /// The lists of every view that shows row `row`'s workspace are rebuilt before they draw
    /// again.
    fn dirty_lists_of(&mut self, row: Row) {
        let wsi = self.shell.placements.workspace[row as usize] as usize;
        if let Some(ws) = self.shell.workspaces.get(wsi) {
            for &v in &ws.shown_by {
                self.shell.views[v as usize].list_dirty = true;
                let o = self.shell.views[v as usize].output as usize;
                self.outputs[o].dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_is_light_on_a_dark_box_and_dark_on_a_light_one() {
        assert_eq!(text_colour(0xFF30_3030), TEXT_LIGHT);
        assert_eq!(text_colour(0xFFF0_F0F0), TEXT_DARK);
        assert_eq!(text_colour(0x8080_8080), TEXT_DARK);
        assert_eq!(text_colour(0), TEXT_LIGHT);
    }
}
