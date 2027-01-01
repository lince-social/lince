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

pub const LABEL_PX: f32 = 11.0;
pub const LABEL_PAD: [f32; 2] = [4.0, 2.0];
pub const STAGE_GLYPHS: u32 = 2048;
pub const STAGE_FONT_INSTS: u32 = 8;
pub const TITLES_PER_REQUEST: usize = 64;
pub const MAX_TITLE_GLYPHS: usize = 256;
pub const SHAPES_KEPT: usize = 4096;
const TEXT_LIGHT: u32 = 0xFFEE_E6E2;
const TEXT_DARK: u32 = 0xFF28_201C;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TitleKey {
    text: Arc<str>,
    size_bits: u32,
}

impl TitleKey {
    fn new(text: Arc<str>, size: f32) -> Self {
        Self {
            text,
            size_bits: size.to_bits(),
        }
    }
}

#[derive(Debug, Default)]
struct TitleRequests {
    rows: HashMap<TitleKey, Vec<Row>>,
    pending: Vec<TitleReq>,
}

impl TitleRequests {
    fn queue(&mut self, key: TitleKey, row: Option<Row>) {
        let rows = self.rows.entry(key).or_insert_with_key(|key| {
            self.pending.push(TitleReq {
                text: key.text.clone(),
                face: 0,
                size: f32::from_bits(key.size_bits),
            });
            Vec::new()
        });
        if let Some(row) = row
            && rows.last() != Some(&row)
        {
            rows.push(row);
        }
    }
}

#[derive(Debug)]
struct Shape {
    glyphs: Box<[(u32, u32, f32, f32)]>,
    uses: Arc<GlyphUses>,
    used: u64,
    width: f32,
}

#[derive(Debug)]
struct StandIn {
    title: Arc<str>,
    size: [f32; 2],
    colour: u32,
    range: ArenaRange,
    clip_key: (u32, u32),
    uses: Arc<GlyphUses>,
    refs: u32,
    ensured: Vec<u32>,
}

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

#[derive(Debug)]
pub(crate) struct Titles {
    fonts: TableWriter<FontInstGpu>,
    glyphs: TableWriter<GlyphInfo>,
    font_of: HashMap<(FaceId, u32), u32>,
    slot_of: HashMap<(FaceId, u16), (u32, bool)>,
    next_font: u32,
    next_glyph: u32,
    per_face: Vec<u32>,
    shapes: HashMap<TitleKey, Shape>,
    requests: TitleRequests,
    standins: StandIns,
    by_view: Vec<Vec<Row>>,
    clips: HashMap<(u32, u32), (u32, u32)>,
    fresh: Vec<Row>,
    drawn: Vec<Row>,
    tick: u64,
    pub(crate) overlay_roots: crate::scene::overlay::RootPool,
}

impl Titles {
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
            requests: TitleRequests::default(),
            standins: StandIns::default(),
            by_view: Vec::new(),
            clips: HashMap::new(),
            fresh: Vec::new(),
            drawn: Vec::new(),
            tick: 0,
            overlay_roots: crate::scene::overlay::RootPool::default(),
        }
    }

    #[allow(
        clippy::type_complexity,
        reason = "the shaped glyphs, the width and the glyphs it uses"
    )]
    pub(crate) fn shaped(
        &mut self,
        text: &Arc<str>,
        scale: f32,
    ) -> Option<(&[(u32, u32, f32, f32)], f32, Arc<GlyphUses>)> {
        let key = TitleKey::new(text.clone(), LABEL_PX * scale);
        let Some(shape) = self.shapes.get_mut(&key) else {
            self.requests.queue(key, None);
            return None;
        };
        self.tick += 1;
        shape.used = self.tick;
        Some((&shape.glyphs[..], shape.width, shape.uses.clone()))
    }

    pub(crate) fn standin(&self, row: Row) -> Option<(ArenaRange, Rect)> {
        self.standins
            .get(&row)
            .map(|s| (s.range, Rect::from_xywh(0.0, 0.0, s.size[0], s.size[1])))
    }

    pub(crate) fn take_drawn(&mut self) -> Vec<Row> {
        let mut v = std::mem::take(&mut self.drawn);
        v.clear();
        v
    }
}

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
    fn wants_standin(&self, vi: u32, v: VisRow) -> bool {
        if v.occluded || v.lod < Lod::Summary {
            return false;
        }
        let row = v.row as usize;
        if self.shell.placements.flags[row] & crate::shell::placements::pl_flags::ORBIT != 0 {
            return false;
        }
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
            let key = TitleKey::new(title, LABEL_PX);
            if self.titles.shapes.contains_key(&key) {
                self.encode_standin(v.row, &key);
            } else {
                self.titles.requests.queue(key, Some(v.row));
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

    pub(super) fn ask_titles(&mut self) {
        let pending = &mut self.titles.requests.pending;
        if pending.is_empty() {
            return;
        }
        while !pending.is_empty() {
            let n = pending.len().min(TITLES_PER_REQUEST);
            let titles = pending.drain(..n).collect();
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

    pub(crate) fn titles_shaped(&mut self, shaped: Vec<ShapedTitle>) {
        #[cfg(feature = "measure")]
        let t0 = now_ns();
        self.text.titles_done(shaped.len());
        let mut new_slots = Vec::new();
        for t in shaped {
            let shape = self.resolve_title(&t, &mut new_slots);
            let key = TitleKey::new(t.text, t.size);
            if let Some(mut rows) = self.titles.requests.rows.remove(&key) {
                rows.sort_unstable();
                rows.dedup();
                for row in rows {
                    self.dirty_lists_of(row);
                    let b = self.row_text_bounds(row);
                    self.damage_row(row, &b);
                }
            }
            self.titles.shapes.insert(key, shape);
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

    fn evict_shapes(&mut self) {
        if self.titles.shapes.len() <= SHAPES_KEPT {
            return;
        }
        let mut used: Vec<u64> = self.titles.shapes.values().map(|s| s.used).collect();
        let k = used.len() / 4;
        let (_, &mut cut, _) = used.select_nth_unstable(k);
        self.titles.shapes.retain(|_, s| s.used > cut);
    }

    fn encode_standin(&mut self, row: Row, title: &TitleKey) -> bool {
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
                title: title.text.clone(),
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

    fn retire_standin(&mut self, s: StandIn) {
        self.retire_stage_range(s.range);
        self.release_clip(s.clip_key);
    }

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
    fn a_record_and_link_with_the_same_name_request_each_size_once() {
        use lince_wire::mapped::PlainTable;

        let mut titles = Titles::new(PlainTable::new(8).1, PlainTable::new(32).1);
        let text: Arc<str> = "contains".into();
        for scale in [0.8, 1., 1., 0.8] {
            assert!(titles.shaped(&text, scale).is_none());
        }
        let pending = &titles.requests.pending;
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].size, 8.8);
        assert_eq!(pending[1].size, 11.);
        titles.shapes.insert(
            TitleKey::new(text.clone(), LABEL_PX),
            Shape {
                glyphs: Box::default(),
                uses: Arc::default(),
                used: 0,
                width: 40.,
            },
        );
        assert_eq!(titles.shaped(&text, 1.).unwrap().1, 40.);
        assert!(titles.shaped(&text, 0.8).is_none());
    }

    #[test]
    fn the_title_is_light_on_a_dark_box_and_dark_on_a_light_one() {
        assert_eq!(text_colour(0xFF30_3030), TEXT_LIGHT);
        assert_eq!(text_colour(0xFFF0_F0F0), TEXT_DARK);
        assert_eq!(text_colour(0x8080_8080), TEXT_DARK);
        assert_eq!(text_colour(0), TEXT_LIGHT);
    }
}
