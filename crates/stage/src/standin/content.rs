//! Stand-in for the Content thread.
//!
//! The real Content thread runs components, layout and text. This stand-in does the part the
//! Stage can observe, the way the design says the real one will (`02a` §1.2 "Content loop",
//! `02d` §8.2 "Encoding" and "Publication", `04c` C2.3, C3 "Summary chunk"):
//!
//! - it blocks on its mailbox and runs in turns, input first;
//! - on Summary demand it builds a summary chunk — one frame `Rect` under the item's identity
//!   inner node and the title as glyph prims under a `SCREEN_SIZED` inner node — shaping the
//!   title once and caching the shape;
//! - it encodes prims straight into its mapped arena block, into ranges no chunk references
//!   yet, and publishes them with a transaction that states the newest input it covers;
//! - it allocates its own arena ranges and inner slots and gets them back through the free
//!   ring once the frames that drew them have completed;
//! - work that is not input (building summaries on demand) runs in deferred units of at most
//!   0.5 ms, with a check for pending input between units.
//!
//! A key event appends a character to the focused item's title and re-encodes that one label:
//! the typing path of the proof. A press on an item (its summary carries one region over its box)
//! toggles its frame's colour, a pressed look, and re-encodes its summary: the press path.

use crate::geom::Rect;
use crate::gpu::ArenaWriter;
#[cfg(feature = "measure")]
use crate::measure::{Ring, TurnCounts, TurnRec};
use crate::scene::alloc::{ArenaRange, RangeAlloc};
use crate::scene::chunk::{GlyphUses, chunk_flags};
use crate::scene::types::{InnerGpu, Kind, Prim, Style, StyleId, inner_flags};
use crate::scene::{STAGE_CLIP_SLOTS, STAGE_INNER_SLOTS};
use crate::shell::view::Lod;
use crate::stage::proto::{
    ChunkPatch, FreeMsg, ItemId, ItemUpdate, PropPatch, ShellRequest, Txn, UiEvent,
};
use crate::sync::ThreadStats;
use crate::text::font::FontDb;
use crate::text::shape::{FontInsts, GlyphDir, ShapedLine, Shaper};
use crate::time::now_ns;
use lince_wire::InputSeq;
use lince_wire::{ContentEnds, ContentGrants};
use std::collections::VecDeque;
use std::sync::Arc;

/// Longest deferred unit (02a §1.2 step 8).
const UNIT_NS: u64 = 500_000;

/// What the stand-in knows about an item before the first event.
#[derive(Clone, Debug)]
pub struct ItemSeed {
    pub item: ItemId,
    pub title: String,
    /// Fill of the frame, premultiplied literal.
    pub frame_colour: u32,
}

/// Look of the summary level.
#[derive(Clone, Copy, Debug)]
pub struct SummaryLook {
    /// UI label size in logical px.
    pub label_px: f32,
    /// Label origin from the box's top-left, in logical px.
    pub label_pad: [f32; 2],
    pub text_colour: u32,
    pub border_colour: u32,
    /// Corner radius and border width of the frame, in item-local units.
    pub radius: f32,
    pub border: f32,
    /// Drop shadow under the frame: offset x, offset y, sigma, spread in item-local units, and
    /// its colour. Off by default: the Summary level of the design has none.
    pub shadow: Option<([f32; 4], u32)>,
    /// Lines of body text under the title, clipped by the box: a text-dense scene for the text
    /// measurements (none in the design's Summary level).
    pub body_lines: u32,
    /// Distance between lines, logical px.
    pub line_px: f32,
    /// Every card shows a picture under its title: (distinct pictures, side in px). Card `k`
    /// shows picture `k mod distinct`, each sent once (`ShellRequest::Image`) when a card first
    /// needs it: the many-images scenario. None in the design's Summary level.
    pub pictures: Option<(u32, u32)>,
    /// The title and body drawn as Live text is: scaled with the view under an ordinary inner
    /// node, not `SCREEN_SIZED` (the measurement of Live text's paths, render's DR-50). None in the
    /// design's Summary level.
    pub live_text: bool,
}

impl Default for SummaryLook {
    fn default() -> Self {
        use crate::scene::types::premul_rgba8;
        SummaryLook {
            label_px: 11.0,
            label_pad: [4.0, 2.0],
            text_colour: premul_rgba8(226, 230, 238, 255),
            border_colour: premul_rgba8(96, 108, 132, 255),
            radius: 8.0,
            border: 2.0,
            shadow: None,
            body_lines: 0,
            line_px: 13.0,
            pictures: None,
            live_text: false,
        }
    }
}

/// Everything the Content thread is started with.
#[derive(Debug)]
pub struct ContentInit {
    pub grants: ContentGrants,
    pub items: Vec<ItemSeed>,
    pub look: SummaryLook,
    pub fonts: Arc<FontDb>,
}

/// The Content thread's ends of its rings.
pub type ContentLinks = ContentEnds;

/// What the thread returns when it stops.
#[derive(Debug)]
pub struct ContentReport {
    #[cfg(feature = "measure")]
    pub turns: Vec<TurnRec>,
    pub turn_total: u64,
    pub summaries_built: u64,
    pub prims_encoded: u64,
    pub bytes_written: u64,
    pub glyph_slots: u32,
    pub free_prims: u64,
}

struct Item {
    title: String,
    frame_colour: u32,
    size: [f32; 2],
    demand: Lod,
    /// Slots allocated at the first build: identity inner node, label inner node, and the clip
    /// that confines the label to the box.
    inner: Option<(u32, u32, u32)>,
    shape: ShapedLine,
    shape_valid: bool,
    /// The body line, shaped once (only with `body_lines`).
    body: ShapedLine,
    has_summary: bool,
    /// With `live_text`: the item has a Live chunk (the summary's prims again, so the Stage
    /// ensures its text at the view's exact context, not the label's: render's DR-75).
    has_live: bool,
    queued: bool,
}

struct Content {
    links: ContentLinks,
    stats: Arc<ThreadStats>,
    look: SummaryLook,
    fonts: Arc<FontDb>,
    shaper: Shaper,
    font_insts: FontInsts,
    glyphs: GlyphDir,
    writer: ArenaWriter,
    alloc: RangeAlloc,
    frame_style: StyleId,
    shadow_style: Option<StyleId>,
    items: Vec<Item>,
    inner_next: u32,
    inner_free: Vec<u32>,
    clip_next: u32,
    clip_free: Vec<u32>,
    /// Items whose summary is to be built in deferred units.
    deferred: VecDeque<ItemId>,
    /// Emptied transactions returned by the Stage. The boxes themselves are what is recycled:
    /// a transaction travels through the rings as a `Box<Txn>`.
    #[allow(clippy::vec_box, reason = "the boxes themselves are what is recycled")]
    txn_pool: Vec<Box<Txn>>,
    txn: Box<Txn>,
    scratch: Vec<Prim>,
    slots_scratch: Vec<u32>,
    turn: u64,
    covers_input: InputSeq,
    published_input: InputSeq,
    block_requested: bool,
    #[cfg(feature = "measure")]
    records: Ring<TurnRec>,
    #[cfg(feature = "measure")]
    counts: TurnCounts,
    summaries_built: u64,
    prims_encoded: u64,
    bytes_written: u64,
    /// Pictures already sent, by index (with `look.pictures`).
    pictures_sent: Vec<bool>,
    stop: bool,
}

/// Runs the Content stand-in until `UiEvent::Stop`.
pub fn run(
    init: ContentInit,
    links: ContentLinks,
    stats: Arc<ThreadStats>,
) -> Result<ContentReport, String> {
    stats.register();
    let ContentInit {
        grants,
        items,
        look,
        fonts,
    } = init;
    let ContentGrants {
        block_index,
        block,
        mut styles,
        font_insts,
        glyph_info,
    } = grants;
    let mut writer = ArenaWriter::new();
    let first_prims = block.capacity();
    writer.attach(block_index, block);
    let mut alloc = RangeAlloc::new();
    alloc.add_block_of(block_index, first_prims);
    let frame_style = StyleId(styles.range().start);
    styles
        .write(
            frame_style.0,
            &Style {
                radii: [look.radius; 4],
                border: [look.border; 4],
                colour2: look.border_colour,
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
    let shadow_style = match look.shadow {
        Some((params, colour)) => {
            let id = StyleId(frame_style.0 + 1);
            styles
                .write(
                    id.0,
                    &Style {
                        radii: [look.radius; 4],
                        border: params,
                        colour2: colour,
                        ..Default::default()
                    },
                )
                .map_err(|e| e.to_string())?;
            Some(id)
        }
        None => None,
    };

    let max_item = items.iter().map(|s| s.item as usize + 1).max().unwrap_or(0);
    let mut table: Vec<Item> = (0..max_item)
        .map(|_| Item {
            title: String::new(),
            frame_colour: 0,
            size: [0.0, 0.0],
            demand: Lod::Hidden,
            inner: None,
            shape: ShapedLine::default(),
            shape_valid: false,
            body: ShapedLine::default(),
            has_summary: false,
            has_live: false,
            queued: false,
        })
        .collect();
    for seed in items {
        let it = &mut table[seed.item as usize];
        it.title = seed.title;
        it.frame_colour = seed.frame_colour;
    }

    let mut c = Content {
        links,
        stats,
        look,
        shaper: Shaper::new(fonts.clone())?,
        fonts,
        font_insts: FontInsts::new(font_insts),
        glyphs: GlyphDir::new(glyph_info),
        writer,
        alloc,
        frame_style,
        shadow_style,
        items: table,
        inner_next: STAGE_INNER_SLOTS,
        inner_free: Vec::new(),
        clip_next: STAGE_CLIP_SLOTS,
        clip_free: Vec::new(),
        deferred: VecDeque::new(),
        txn_pool: Vec::new(),
        txn: Box::default(),
        scratch: Vec::with_capacity(256),
        slots_scratch: Vec::with_capacity(64),
        turn: 0,
        covers_input: 0,
        published_input: 0,
        block_requested: false,
        #[cfg(feature = "measure")]
        records: Ring::new(4096),
        #[cfg(feature = "measure")]
        counts: TurnCounts::default(),
        summaries_built: 0,
        prims_encoded: 0,
        bytes_written: 0,
        pictures_sent: vec![false; look.pictures.map_or(0, |p| p.0 as usize)],
        stop: false,
    };
    c.run();
    Ok(ContentReport {
        #[cfg(feature = "measure")]
        turns: c.records.to_vec(),
        #[cfg(feature = "measure")]
        turn_total: c.records.total(),
        #[cfg(not(feature = "measure"))]
        turn_total: c.turn,
        summaries_built: c.summaries_built,
        prims_encoded: c.prims_encoded,
        bytes_written: c.bytes_written,
        glyph_slots: c.glyphs.len(),
        free_prims: c.alloc.free_prims(),
    })
}

impl Content {
    fn run(&mut self) {
        #[cfg(feature = "measure")]
        let turn = self.links.heartbeat.label("turn");
        while !self.stop {
            self.links.wake.arm();
            if self.links.ui_rx.is_empty() && self.deferred.is_empty() {
                #[cfg(feature = "measure")]
                self.links.heartbeat.end();
                if self.links.txn_tx.spilled() > 0 {
                    std::thread::park_timeout(std::time::Duration::from_millis(1));
                } else {
                    std::thread::park();
                }
                self.stats.woke();
            }
            self.links.wake.disarm();
            #[cfg(feature = "measure")]
            self.links.heartbeat.begin(turn, now_ns());
            self.turn();
        }
        #[cfg(feature = "measure")]
        self.links.heartbeat.end();
    }

    /// One turn (02a §1.2): input first, then encode, then commit, then deferred units.
    fn turn(&mut self) {
        self.turn += 1;
        #[cfg(feature = "measure")]
        {
            self.counts = TurnCounts::default();
        }
        #[cfg(feature = "measure")]
        let t_begin = now_ns();
        self.links.txn_tx.flush();
        self.drain_free();

        while let Some(ev) = self.links.ui_rx.recv() {
            #[cfg(feature = "measure")]
            {
                self.counts.events += 1;
            }
            self.handle(ev);
            if self.stop {
                return;
            }
        }
        #[cfg(feature = "measure")]
        let (t_handlers, t_paint) = (now_ns(), now_ns());
        self.commit();
        #[cfg(feature = "measure")]
        let t_commit = now_ns();

        while self.links.ui_rx.is_empty() && !self.deferred.is_empty() {
            self.unit();
            self.commit();
        }
        #[cfg(feature = "measure")]
        self.records.push(TurnRec {
            turn: self.turn,
            covers_input: self.covers_input,
            t_begin,
            t_handlers,
            t_layout: t_handlers,
            t_paint,
            t_commit,
            n: self.counts,
        });
        self.stats.worked();
    }

    fn drain_free(&mut self) {
        while let Some(msg) = self.links.free_rx.recv() {
            match msg {
                FreeMsg::Chunk {
                    range,
                    glyph_uses: _,
                } => self.alloc.free(range),
                FreeMsg::Inner(slot) => self.inner_free.push(slot),
                FreeMsg::Clip(slot) => self.clip_free.push(slot),
                FreeMsg::Txn(txn) if self.txn_pool.len() < 8 => self.txn_pool.push(txn),
                _ => {}
            }
        }
    }

    fn handle(&mut self, ev: UiEvent) {
        match ev {
            UiEvent::Configure { item, size, .. } => {
                if let Some(it) = self.items.get_mut(item as usize) {
                    it.size = size;
                }
            }
            UiEvent::Demand { item, level, .. } => {
                if let Some(it) = self.items.get_mut(item as usize) {
                    it.demand = level;
                    let wants_live = self.look.live_text && level >= Lod::Live && !it.has_live;
                    if level >= Lod::Summary && (!it.has_summary || wants_live) && !it.queued {
                        it.queued = true;
                        self.deferred.push_back(item);
                    }
                }
            }
            UiEvent::Key {
                seq,
                item,
                pressed,
                text,
                ..
            } => {
                self.covers_input = self.covers_input.max(seq);
                if !pressed {
                    return;
                }
                let Some(it) = self.items.get_mut(item as usize) else {
                    return;
                };
                let Some(text) = text else {
                    return;
                };
                if it.title.chars().count() + text.chars().count() > 24 {
                    it.title.clear();
                }
                it.title.push_str(&text);
                it.shape_valid = false;
                if it.has_summary || it.demand >= Lod::Summary {
                    self.build_summary(item);
                }
            }
            UiEvent::Pointer {
                seq,
                item,
                kind: lince_wire::PointerKind::Press { .. },
                ..
            } => {
                self.covers_input = self.covers_input.max(seq);
                let Some(it) = self.items.get_mut(item as usize) else {
                    return;
                };
                it.frame_colour ^= 0x0030_3030;
                if it.has_summary || it.demand >= Lod::Summary {
                    self.build_summary(item);
                }
            }
            UiEvent::Pointer { seq, .. } => self.covers_input = self.covers_input.max(seq),
            UiEvent::Block { index, grant } => {
                let prims = grant.capacity();
                self.writer.attach(index, grant);
                self.alloc.add_block_of(index, prims);
                self.block_requested = false;
            }
            UiEvent::Stop => self.stop = true,
            _ => {}
        }
    }

    /// One deferred unit: summaries of queued items until 0.5 ms have passed.
    fn unit(&mut self) {
        let t0 = now_ns();
        #[cfg(feature = "measure")]
        {
            self.counts.deferred_units += 1;
        }
        while let Some(item) = self.deferred.front().copied() {
            if !self.build_summary(item) {
                return;
            }
            self.deferred.pop_front();
            if let Some(it) = self.items.get_mut(item as usize) {
                it.queued = false;
            }
            if now_ns() - t0 >= UNIT_NS {
                break;
            }
        }
    }

    fn alloc_inner(&mut self) -> u32 {
        self.inner_free.pop().unwrap_or_else(|| {
            self.inner_next += 1;
            self.inner_next - 1
        })
    }

    /// Builds (or rebuilds) the summary chunk of an item (C3): the frame under the item's
    /// identity inner node and the title, shaped once at the UI label size on one line, as
    /// glyph prims under a `SCREEN_SIZED` inner node. Returns `false` when the arena is full.
    fn build_summary(&mut self, item: ItemId) -> bool {
        let look = self.look;
        let Ok(font_inst) = self.font_insts.get(&self.fonts, 0, look.label_px) else {
            return true;
        };
        let (identity, label, clip, first_build) = match self.items[item as usize].inner {
            Some((a, b, c)) => (a, b, c, false),
            None => {
                let a = self.alloc_inner();
                let b = self.alloc_inner();
                let c = self.clip_free.pop().unwrap_or_else(|| {
                    self.clip_next += 1;
                    self.clip_next - 1
                });
                self.items[item as usize].inner = Some((a, b, c));
                (a, b, c, true)
            }
        };
        let it = &mut self.items[item as usize];
        if !it.shape_valid {
            self.shaper
                .shape_line(&it.title, 0, look.label_px, &mut it.shape);
            it.shape_valid = true;
            #[cfg(feature = "measure")]
            {
                self.counts.glyphs_shaped += it.shape.glyphs.len() as u32;
            }
            if look.body_lines > 0 {
                let words: Vec<&str> = it.title.split(' ').collect();
                let body = format!(
                    "{} · {} · {} · {}",
                    words.last().unwrap_or(&""),
                    it.title,
                    words.first().unwrap_or(&""),
                    it.title.to_uppercase()
                );
                self.shaper
                    .shape_line(&body, 0, look.label_px, &mut it.body);
            }
        }
        let size = it.size;

        self.scratch.clear();
        self.slots_scratch.clear();
        if let Some(style) = self.shadow_style {
            self.scratch.push(Prim::rect(
                Kind::Shadow,
                [0.0, 0.0, size[0], size[1]],
                0,
                0,
                style,
                identity,
                0,
            ));
        }
        self.scratch.push(Prim::rect(
            Kind::Rect,
            [0.0, 0.0, size[0], size[1]],
            it.frame_colour,
            0,
            self.frame_style,
            identity,
            0,
        ));
        let mut chunk_flags_extra = 0;
        if let Some((n, side)) = look.pictures
            && n > 0
        {
            let k = item % n;
            let slot = lince_wire::gpu::slots::SURFACE + k;
            let (x, y) = (6.0f32.min(size[0] * 0.1), 24.0f32.min(size[1] * 0.3));
            self.scratch.push(Prim::surface(
                Kind::Image,
                [
                    x,
                    y,
                    (size[0] - 2.0 * x).max(1.0),
                    (size[1] - y - x).max(1.0),
                ],
                slot,
                0xFFFF_FFFF,
                0,
                identity,
                0,
            ));
            chunk_flags_extra = chunk_flags::HAS_IMAGE;
            if !self.pictures_sent[k as usize] {
                self.pictures_sent[k as usize] = true;
                self.txn.shell.push(ShellRequest::Image {
                    slot,
                    width: side,
                    height: side,
                    pixels: picture(k, side),
                });
            }
        }
        let it = &self.items[item as usize];
        for g in &it.shape.glyphs {
            let Ok((slot, visible)) = self.glyphs.get(&self.fonts, g.face, g.gid) else {
                continue;
            };
            if !visible {
                continue;
            }
            self.scratch.push(Prim::glyph(
                [g.x, g.y],
                slot,
                font_inst,
                look.text_colour,
                label,
                clip,
            ));
            if !self.slots_scratch.contains(&slot) {
                self.slots_scratch.push(slot);
            }
        }
        for line in 1..=look.body_lines {
            let dy = line as f32 * look.line_px;
            for g in &it.body.glyphs {
                let Ok((slot, visible)) = self.glyphs.get(&self.fonts, g.face, g.gid) else {
                    continue;
                };
                if !visible {
                    continue;
                }
                self.scratch.push(Prim::glyph(
                    [g.x, g.y + dy],
                    slot,
                    font_inst,
                    look.text_colour,
                    label,
                    clip,
                ));
                if !self.slots_scratch.contains(&slot) {
                    self.slots_scratch.push(slot);
                }
            }
        }
        let Some(range) = self.alloc.alloc(self.scratch.len() as u32) else {
            if !self.block_requested {
                self.block_requested = true;
                self.txn.shell.push(ShellRequest::NeedBlock);
            }
            return false;
        };
        if self
            .writer
            .write(range.block, range.first, &self.scratch)
            .is_err()
        {
            self.alloc.free(range);
            return true;
        }
        let live = if look.live_text && self.items[item as usize].demand >= Lod::Live {
            match self.alloc.alloc(self.scratch.len() as u32) {
                Some(r) if self.writer.write(r.block, r.first, &self.scratch).is_ok() => Some(r),
                Some(r) => {
                    self.alloc.free(r);
                    None
                }
                None => None,
            }
        } else {
            None
        };
        self.publish(
            item,
            range,
            first_build.then_some((identity, label, clip)),
            size,
            font_inst,
            chunk_flags_extra,
        );
        if let Some(r) = live {
            let had = self.items[item as usize].has_live;
            let glyph_uses: Option<GlyphUses> = if self.slots_scratch.is_empty() {
                None
            } else {
                Some(
                    vec![(font_inst, self.slots_scratch.clone().into_boxed_slice())]
                        .into_boxed_slice(),
                )
            };
            let bounds = Rect::from_xywh(0.0, 0.0, size[0], size[1]);
            let flags = chunk_flags::HAS_TEXT | chunk_flags_extra;
            let patch = if had {
                ChunkPatch::Replace {
                    slot: 0,
                    range: r,
                    bounds,
                    flags,
                    glyph_uses,
                }
            } else {
                ChunkPatch::Insert {
                    at: 0,
                    range: r,
                    bounds,
                    flags,
                    glyph_uses,
                }
            };
            if let Some(update) = self.txn.items.last_mut() {
                update.chunks.push(patch);
            }
            self.items[item as usize].has_live = true;
        }
        let it = &mut self.items[item as usize];
        it.has_summary = true;
        self.summaries_built += 1;
        #[cfg(feature = "measure")]
        {
            self.counts.items_encoded += 1;
            self.counts.prims_encoded += self.scratch.len() as u32;
            self.counts.bytes_written += self.scratch.len() as u32 * size_of::<Prim>() as u32;
        }
        self.prims_encoded += self.scratch.len() as u64;
        self.bytes_written += self.scratch.len() as u64 * size_of::<Prim>() as u64;
        true
    }

    /// Adds the item's update to the open transaction.
    fn publish(
        &mut self,
        item: ItemId,
        range: ArenaRange,
        new_slots: Option<(u32, u32, u32)>,
        size: [f32; 2],
        font_inst: u32,
        extra_flags: u32,
    ) {
        let look = self.look;
        let mut props = Vec::new();
        if let Some((identity, label, clip)) = new_slots {
            props.push(PropPatch::Add {
                slot: identity,
                parent: lince_wire::gpu::NONE,
                xf: InnerGpu::IDENTITY_XF,
                flags: 0,
                opacity: 1.0,
            });
            let flags = if look.live_text {
                0
            } else {
                inner_flags::SCREEN_SIZED
            };
            props.push(PropPatch::Add {
                slot: label,
                parent: lince_wire::gpu::NONE,
                xf: [1.0, 0.0, 0.0, 1.0, look.label_pad[0], look.label_pad[1]],
                flags,
                opacity: 1.0,
            });
            props.push(PropPatch::AddClip {
                slot: clip,
                node: identity,
                rect: [0.0, 0.0, size[0], size[1]],
                radii: [0.0; 4],
                parent: 0,
            });
        }
        let glyph_uses: Option<GlyphUses> = if self.slots_scratch.is_empty() {
            None
        } else {
            Some(
                vec![(font_inst, self.slots_scratch.clone().into_boxed_slice())].into_boxed_slice(),
            )
        };
        let bounds = match look.shadow {
            Some((p, _)) => {
                let grow = p[0].abs().max(p[1].abs()) + 3.0 * p[2] + p[3];
                Rect::from_xywh(-grow, -grow, size[0] + 2.0 * grow, size[1] + 2.0 * grow)
            }
            None => Rect::from_xywh(0.0, 0.0, size[0], size[1]),
        };
        let hit = Some(Arc::new(lince_wire::HitMap::new(vec![
            lince_wire::HitRegion::rect(
                [0.0, 0.0, size[0], size[1]],
                lince_wire::NodeRef(1),
                1,
                lince_wire::hit_flags::CLICK,
                lince_wire::CursorShape::Pointer,
            ),
        ])));
        self.txn.items.push(ItemUpdate {
            item,
            chunks: vec![ChunkPatch::Summary {
                range,
                bounds,
                flags: chunk_flags::HAS_TEXT | extra_flags,
                glyph_uses,
            }],
            props,
            hit,
            ..Default::default()
        });
    }

    /// Pushes the open transaction if it holds anything.
    fn commit(&mut self) {
        if self.txn.is_empty() && self.covers_input <= self.published_input {
            return;
        }
        self.published_input = self.covers_input;
        self.txn.font_defs.append(&mut self.font_insts.new_defs);
        self.txn.glyph_defs.append(&mut self.glyphs.new_defs);
        self.txn.turn = self.turn;
        self.txn.covers_input = self.covers_input;
        let next = self.txn_pool.pop().unwrap_or_default();
        let txn = std::mem::replace(&mut self.txn, next);
        self.links.txn_tx.send(txn);
    }
}

/// Picture `k` of the many-images scenario: a soft radial gradient in its own hue with fine
/// diagonal stripes, so that minification has detail to filter. Opaque sRGB8 RGBA rows.
fn picture(k: u32, side: u32) -> Arc<[u8]> {
    let side = side.max(1);
    let hue = (k as f32 * 0.618_034).fract();
    let base = |t: f32| -> f32 { ((t * std::f32::consts::TAU).cos() * 0.5 + 0.5).clamp(0.0, 1.0) };
    let rgb = [base(hue), base(hue + 1.0 / 3.0), base(hue + 2.0 / 3.0)];
    let mut v = Vec::with_capacity((side * side * 4) as usize);
    let c = side as f32 * 0.5;
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = ((x as f32 - c) / c, (y as f32 - c) / c);
            let r = (dx * dx + dy * dy).sqrt().min(1.0);
            let stripe = if (x + y) / 3 % 2 == 0 { 1.0 } else { 0.82 };
            let l = (1.0 - 0.6 * r) * stripe;
            v.extend_from_slice(&[
                (rgb[0] * l * 255.0) as u8,
                (rgb[1] * l * 255.0) as u8,
                (rgb[2] * l * 255.0) as u8,
                255,
            ]);
        }
    }
    v.into()
}
