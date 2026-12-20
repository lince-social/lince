//! The headless harness: a stage double, the test protocol, and the "readable" definition
//! (`02f` §16.2, `05h` §9, `05am` §4).
//!
//! **Interim** (DECISIONS.md C-30). The Stage's null host does not yet take pointer, wheel or
//! input-method input from a test; until it does, this double plays the Stage's part with the
//! design's semantics so that switching changes nothing in the protocol: transactions are
//! applied whole; an item keeps its two newest hit maps and a press is tested against the one
//! whose content has flipped (C12.3); a press carries the region's binding generation; scroll
//! offsets are the Stage's, clamped, anchored by `ScrollAdjust`, kept at the end by
//! `ScrollStickEnd`, moved by `ScrollTo`, and reported as `UiEvent::Scroll`; a size the content
//! asks for becomes a new size serial and `Configure`; what a frame stopped drawing comes back
//! through the free ring after the next flip (G5). One flat view at zoom 1: one logical px is one
//! device px.

use crate::access::Access;
use crate::content::Content;
use crate::rows::{NIL, NodeIdx, Role};
use crate::text::keys::keysym;
use crate::world::World;
use lince_wire::gpu::{BLOCK_PRIMS, NONE};
use lince_wire::{
    ArenaRange, BlockGrant, ChunkPatch, FreeMsg, HitMap, HitRegion, ImeEvent, ImeState, InputSeq,
    ItemId, Kind, Lod, Mods, NodeRef, PlainBlock, PointerKind, PointerSource, Prim, PropPatch,
    ShellRequest, Txn, UiEvent, button, hit_flags,
};
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::sync::Arc;

/// A Stage-owned scroll node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollNode {
    pub viewport: [f32; 4],
    pub content: [f32; 2],
    pub offset: f32,
    pub stick_end: bool,
    pub painted: [f32; 4],
}

impl ScrollNode {
    fn max(&self) -> f32 {
        (self.content[1] - self.viewport[3]).max(0.0)
    }
}

/// An inner node as the Stage holds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inner {
    pub parent: u32,
    pub t: [f32; 2],
    pub flags: u32,
    pub scroll: Option<ScrollNode>,
    /// The turn the Stage gives the node (`PropPatch::Spin`, stage DS-94) — its pivot, rate,
    /// epoch, radius and whether it stays upright — until a `SetLocal` ends it, and how many
    /// times one was told.
    pub spin: Option<([f32; 2], f64, lince_wire::Ns, f32, bool)>,
    pub spins_told: u32,
}

/// A placement with native content.
#[derive(Clone, Debug, Default)]
pub struct StageItem {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub serial: u32,
    pub chunks: Vec<ArenaRange>,
    pub summary: Option<ArenaRange>,
    /// The two newest hit maps with the turn that produced them, newest last.
    pub hit: Vec<(Arc<HitMap>, u64)>,
    pub nodes: FxHashMap<u32, Inner>,
    /// Inner node, rectangle in its space, the clip around it.
    pub clips: FxHashMap<u32, (u32, [f32; 4], u32)>,
    pub level: Lod,
    /// The scale the last `Demand` named.
    pub demand_scale: f32,
}

/// Counters of the double.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoubleStats {
    pub txns: u64,
    pub frames: u64,
    pub presses: u64,
    pub scroll_events: u64,
    /// Frames on which a scroll viewport showed content outside its painted range.
    pub blank_frames: u64,
    pub configures: u64,
    /// Frame requests answered (`UiEvent::Frame`).
    pub frames_answered: u64,
}

/// The placements of one owner: row key → (item, order, group).
pub type OwnedRows = FxHashMap<u64, (ItemId, u32, [u32; 2])>;

/// What a wait waits for (`02f` §16.1 `Wait`).
#[derive(Clone, Debug, PartialEq)]
pub enum Wait {
    Visible(Role, String),
    Absent(Role, String),
    Value(Role, String, String),
    Focused(Role, String),
}

/// The Stage's part, without a GPU.
pub struct StageDouble {
    pub c: Content,
    pub blocks: Vec<Arc<PlainBlock>>,
    pub items: FxHashMap<ItemId, StageItem>,
    pub output: [f32; 2],
    seq: InputSeq,
    pub focus: Option<ItemId>,
    queue: VecDeque<UiEvent>,
    flipped_turn: u64,
    applied_turn: u64,
    to_free: Vec<FreeMsg>,
    pub ime: Option<ImeState>,
    pub shell: Vec<ShellRequest>,
    /// The pictures Content sent, by slot: their size and pixels.
    pub images: FxHashMap<u32, ([u32; 2], Arc<[u8]>)>,
    /// The streams media nodes handed over, by slot (`World::media`): a test plays the Stage
    /// with them (`StreamSource::poll`, `latch`).
    pub streams: FxHashMap<u32, lince_wire::media::StreamSource>,
    /// The newest transaction's input acknowledgement.
    pub covered: InputSeq,
    pub stats: DoubleStats,
    /// Every transaction applied, kept when `keep_txns` is set (tests read them), with the
    /// glyph lists of the Live chunks they replaced or inserted, by item.
    pub keep_txns: bool,
    pub txns: Vec<Box<Txn>>,
    pub glyph_lists: Vec<(ItemId, lince_wire::GlyphUses)>,
    /// Time spent in Content (its event handlers, turns and deferred units), not in the double.
    #[cfg(feature = "measure")]
    pub content_ns: u64,
    /// Content's steps, as the real loop runs them between two looks at input: a turn with the
    /// events before it, or a deferred unit with the turn that publishes it (ns each; `05ai` §6,
    /// `05n` §4: at most 0.5 ms). Cleared by whoever reads them.
    #[cfg(feature = "measure")]
    pub steps: Vec<u64>,
    /// Whether `place` says its demand comes from motion (a card a layout or a pan brings in).
    pub moving: bool,
    /// View scale of the double's one flat view (zoom): device px per logical px.
    pub zoom: f32,
    next_item: ItemId,
    /// Placements owned by data-bound views: owner → (key → (item, order, group)).
    pub owned: FxHashMap<ItemId, OwnedRows>,
    pub arrangement: FxHashMap<ItemId, crate::place::Arrangement>,
    /// Placement requests of applied transactions, for the double's arrangement step.
    placements: Vec<ShellRequest>,
    /// Frames asked for (`ShellRequest::FrameRequest`), answered at the double's next frame while
    /// the item is Live, held otherwise.
    pub frame_requests: Vec<ItemId>,
    /// Last update submitted before the next simulated flip of a Live item.
    presentations: FxHashMap<ItemId, u64>,
    /// The display's refresh period for frame answers: at most one answer per period (0: at
    /// every frame of the double).
    pub vblank_ns: u64,
    last_vblank: u64,
    /// The Areas each owner last declared inside itself (`ShellRequest::Areas`).
    pub areas_of: FxHashMap<ItemId, Vec<crate::place::AreaDef>>,
    /// The `HOVER` region under the pointer, as the Stage keeps it.
    pub hovered: Option<(ItemId, NodeRef, u32)>,
    /// What the clipboard offers, by type: a paste gets the first type it asks for that is here,
    /// or an empty answer (C-127).
    pub clipboard: Vec<(Box<str>, Arc<[u8]>)>,
}

impl StageDouble {
    pub fn new(c: Content, block: Arc<PlainBlock>, output: [f32; 2]) -> Self {
        StageDouble {
            c,
            blocks: vec![block],
            items: FxHashMap::default(),
            output,
            seq: 0,
            focus: None,
            queue: VecDeque::new(),
            flipped_turn: 0,
            applied_turn: 0,
            to_free: Vec::new(),
            ime: None,
            shell: Vec::new(),
            images: FxHashMap::default(),
            streams: FxHashMap::default(),
            covered: 0,
            stats: DoubleStats::default(),
            keep_txns: false,
            txns: Vec::new(),
            glyph_lists: Vec::new(),
            #[cfg(feature = "measure")]
            content_ns: 0,
            #[cfg(feature = "measure")]
            steps: Vec::new(),
            moving: false,
            zoom: 1.0,
            next_item: 100_000,
            owned: FxHashMap::default(),
            arrangement: FxHashMap::default(),
            placements: Vec::new(),
            frame_requests: Vec::new(),
            presentations: FxHashMap::default(),
            vblank_ns: 0,
            last_vblank: 0,
            areas_of: FxHashMap::default(),
            hovered: None,
            clipboard: Vec::new(),
        }
    }

    pub fn w(&mut self) -> &mut World {
        &mut self.c.w
    }

    /// Places a native item: the Stage configures it and the views ask for it Live.
    pub fn place(&mut self, item: ItemId, pos: [f32; 2], size: [f32; 2], level: Lod) {
        self.items.insert(
            item,
            StageItem {
                pos,
                size,
                serial: 1,
                level,
                demand_scale: 1.0,
                ..Default::default()
            },
        );
        self.queue.push_back(UiEvent::Configure {
            item,
            size_serial: 1,
            size,
            px_per_logical: 1.0,
        });
        self.queue.push_back(UiEvent::Demand {
            item,
            level,
            scale: 1.0,
            moving: self.moving,
        });
    }

    /// A user resize: a new size serial (`05e` §6).
    pub fn resize(&mut self, item: ItemId, size: [f32; 2]) {
        if let Some(it) = self.items.get_mut(&item) {
            it.size = size;
            it.serial += 1;
            self.queue.push_back(UiEvent::Configure {
                item,
                size_serial: it.serial,
                size,
                px_per_logical: 1.0,
            });
            self.stats.configures += 1;
        }
    }

    /// Changes what the views ask of an item.
    pub fn demand(&mut self, item: ItemId, level: Lod) {
        if let Some(it) = self.items.get_mut(&item) {
            it.level = level;
        }
        self.queue.push_back(UiEvent::Demand {
            item,
            level,
            scale: 1.0,
            moving: false,
        });
    }

    pub fn send(&mut self, ev: UiEvent) {
        self.queue.push_back(ev);
    }

    fn next_seq(&mut self) -> InputSeq {
        self.seq += 1;
        self.seq
    }

    #[cfg(feature = "measure")]
    fn step_ended(&mut self, t0: u64) {
        let step = lince_wire::now_ns() - t0;
        self.content_ns += step;
        self.steps.push(step);
    }

    /// Runs Content until it is quiet: its turns, its deferred units, and a frame after each
    /// transaction. Returns the number of transactions applied.
    pub fn pump(&mut self) -> usize {
        let mut n = 0;
        #[cfg(feature = "measure")]
        if self.steps.len() > 1 << 16 {
            self.steps.drain(..1 << 15);
        }
        for _ in 0..10_000 {
            #[cfg(feature = "measure")]
            let t0 = lince_wire::now_ns();
            while let Some(ev) = self.queue.pop_front() {
                self.c.handle(ev);
            }
            let t = self.c.turn();
            #[cfg(feature = "measure")]
            self.step_ended(t0);
            if let Some(t) = t {
                self.apply(t);
                n += 1;
            }
            self.place_requests();
            let mut more = false;
            while self.queue.is_empty() && self.c.deferred_due() {
                #[cfg(feature = "measure")]
                let t0 = lince_wire::now_ns();
                more = self.c.unit();
                let t = self.c.turn();
                #[cfg(feature = "measure")]
                self.step_ended(t0);
                if let Some(t) = t {
                    self.apply(t);
                    n += 1;
                }
                self.place_requests();
            }
            self.frame();
            if self.queue.is_empty() && !more && !self.c.has_work() {
                break;
            }
        }
        n
    }

    /// The Stage's side of placements (C-29): items for spawned rows, targets from the
    /// arrangement, demand by what the view can read (C3: Live from content scale 0.45).
    fn place_requests(&mut self) {
        use crate::place::Arrangement;
        let reqs: Vec<ShellRequest> = std::mem::take(&mut self.placements);
        let mut touched: Vec<ItemId> = Vec::new();
        for r in reqs {
            match r {
                ShellRequest::Spawn {
                    owner, batch, rows, ..
                } => {
                    let mut items = Vec::new();
                    for row in rows {
                        let id = self.next_item;
                        self.next_item += 1;
                        self.items.insert(
                            id,
                            StageItem {
                                size: row.size,
                                serial: 1,
                                ..Default::default()
                            },
                        );
                        self.owned
                            .entry(owner)
                            .or_default()
                            .insert(row.key, (id, row.order, row.group));
                        items.push((row.key, id));
                    }
                    self.queue.push_back(UiEvent::Spawned {
                        owner,
                        batch,
                        items,
                    });
                    touched.push(owner);
                }
                ShellRequest::Despawn { owner, keys } => {
                    if let Some(m) = self.owned.get_mut(&owner) {
                        for k in keys {
                            if let Some((id, _, _)) = m.remove(&k) {
                                self.items.remove(&id);
                            }
                        }
                    }
                    touched.push(owner);
                }
                ShellRequest::Reorder { owner, rows } => {
                    if let Some(m) = self.owned.get_mut(&owner) {
                        for (k, o, g) in rows {
                            if let Some(e) = m.get_mut(&k) {
                                e.1 = o;
                                e.2 = g;
                            }
                        }
                    }
                    touched.push(owner);
                }
                ShellRequest::Arrange { owner, arrangement } => {
                    self.arrangement.insert(owner, arrangement);
                    touched.push(owner);
                }
                ShellRequest::Areas { owner, areas } => {
                    self.areas_of.insert(owner, areas.clone());
                    for a in areas {
                        self.queue.push_back(UiEvent::AreaOf {
                            item: owner,
                            key: a.key,
                            world: 1,
                            area: owner * 64 + a.key,
                        });
                    }
                }
                _ => {}
            }
        }
        for owner in touched {
            let origin = self
                .items
                .get(&owner)
                .map_or([0.0, 0.0], |i| [i.pos[0], i.pos[1] + i.size[1] + 16.0]);
            let (cols, width, gap) = match self.arrangement.get(&owner) {
                Some(Arrangement::Grid {
                    columns,
                    card_width,
                    gap,
                    ..
                })
                | Some(Arrangement::Groups {
                    columns,
                    card_width,
                    gap,
                    ..
                }) => (*columns.max(&1) as usize, *card_width, *gap),
                _ => (8, 320.0, 16.0),
            };
            let Some(m) = self.owned.get(&owner) else {
                continue;
            };
            let mut rows: Vec<(u32, ItemId)> = m.values().map(|(id, o, _)| (*o, *id)).collect();
            rows.sort_unstable();
            let mut y = origin[1];
            for line in rows.chunks(cols) {
                let h = line
                    .iter()
                    .map(|(_, id)| self.items.get(id).map_or(0.0, |i| i.size[1]))
                    .fold(48.0, f32::max);
                for (k, (_, id)) in line.iter().enumerate() {
                    if let Some(it) = self.items.get_mut(id) {
                        it.pos = [origin[0] + k as f32 * (width + gap), y];
                    }
                }
                y += h + gap;
            }
            let ids: Vec<ItemId> = rows.iter().map(|r| r.1).collect();
            for id in ids {
                let level = self.level_of(id);
                let (size, cur) = match self.items.get_mut(&id) {
                    Some(it) => {
                        let cur = it.level;
                        it.level = level;
                        (it.size, cur)
                    }
                    None => continue,
                };
                if cur == Lod::Hidden && level != Lod::Hidden {
                    self.queue.push_back(UiEvent::Configure {
                        item: id,
                        size_serial: 1,
                        size,
                        px_per_logical: 1.0,
                    });
                }
                if cur != level {
                    if let Some(it) = self.items.get_mut(&id) {
                        it.demand_scale = self.zoom;
                    }
                    self.queue.push_back(UiEvent::Demand {
                        item: id,
                        level,
                        scale: self.zoom,
                        moving: false,
                    });
                }
            }
        }
    }

    /// The view changed (its zoom, its size): every item's level is worked out again and the
    /// changes are sent as `Demand` (a zoom sweep, measured).
    pub fn relevel(&mut self) {
        let ids: Vec<ItemId> = self.items.keys().copied().collect();
        let zoom = self.zoom;
        for id in ids {
            let level = self.level_of(id);
            let (size, cur, scale) = match self.items.get_mut(&id) {
                Some(it) => {
                    let (cur, scale) = (it.level, it.demand_scale);
                    it.level = level;
                    (it.size, cur, scale)
                }
                None => continue,
            };
            if cur == Lod::Hidden && level != Lod::Hidden {
                self.queue.push_back(UiEvent::Configure {
                    item: id,
                    size_serial: 1,
                    size,
                    px_per_logical: 1.0,
                });
            }
            let rescaled = scale <= 0.0 || (zoom / scale).max(scale / zoom) >= 1.25;
            if cur != level || (level >= Lod::Summary && rescaled) {
                if let Some(it) = self.items.get_mut(&id) {
                    it.demand_scale = zoom;
                }
                self.queue.push_back(UiEvent::Demand {
                    item: id,
                    level,
                    scale: zoom,
                    moving: true,
                });
            }
        }
    }

    /// The level of detail the double's view asks of an item (`04c` C3).
    fn level_of(&self, id: ItemId) -> Lod {
        let Some(it) = self.items.get(&id) else {
            return Lod::Hidden;
        };
        let z = self.zoom;
        let (x0, y0, w, h) = (it.pos[0] * z, it.pos[1] * z, it.size[0] * z, it.size[1] * z);
        if x0 + w < 0.0 || y0 + h < 0.0 || x0 > self.output[0] || y0 > self.output[1] {
            return Lod::Hidden;
        }
        if w < 40.0 || h < 14.0 {
            Lod::Proxy
        } else if z < 0.45 {
            Lod::Summary
        } else {
            Lod::Live
        }
    }

    /// A frame flips: what it stopped drawing comes back to Content (G5).
    fn frame(&mut self) {
        self.flipped_turn = self.applied_turn;
        self.stats.frames += 1;
        for m in self.to_free.drain(..) {
            self.c.free(m);
        }
        let now = lince_wire::now_ns();
        self.presentations.retain(|item, stamp| {
            let Some(it) = self.items.get(item) else { return false };
            if it.level != Lod::Live {
                return true;
            }
            self.queue.push_back(UiEvent::Presented { item: *item, stamp: *stamp, time: now });
            false
        });
        if !self.frame_requests.is_empty() && now >= self.last_vblank.saturating_add(self.vblank_ns)
        {
            self.last_vblank = now;
            let items = &self.items;
            let mut answered = Vec::new();
            self.frame_requests.retain(|i| {
                let live = items.get(i).is_some_and(|it| it.level == Lod::Live);
                if live {
                    answered.push(*i);
                }
                !live
            });
            for item in answered {
                self.stats.frames_answered += 1;
                self.queue.push_back(UiEvent::Frame {
                    item,
                    output: 0,
                    time: now,
                    interval: self.vblank_ns.max(1),
                });
            }
        }
        for it in self.items.values() {
            for n in it.nodes.values() {
                if let Some(s) = n.scroll {
                    let (top, bottom) = (s.offset, s.offset + s.viewport[3]);
                    let (a, b) = (s.painted[1], s.painted[1] + s.painted[3]);
                    if s.painted[3] > 0.0
                        && (top < a - 0.5 || bottom > b + 0.5)
                        && s.content[1] > 0.0
                    {
                        self.stats.blank_frames += 1;
                    }
                }
            }
        }
    }

    /// Applies one transaction whole.
    pub fn apply(&mut self, mut txn: Box<Txn>) {
        self.stats.txns += 1;
        self.applied_turn = txn.turn;
        self.covered = self.covered.max(txn.covers_input);
        for up in std::mem::take(&mut txn.items) {
            if !self.items.contains_key(&up.item)
                && up
                    .chunks
                    .iter()
                    .all(|p| matches!(p, ChunkPatch::Remove { .. }))
                && up
                    .props
                    .iter()
                    .all(|p| matches!(p, PropPatch::Remove { .. } | PropPatch::RemoveClip { .. }))
            {
                continue;
            }
            let mut events = Vec::new();
            let it = self.items.entry(up.item).or_default();
            for p in up.chunks {
                match p {
                    ChunkPatch::Summary {
                        range, glyph_uses, ..
                    } => {
                        if let Some(old) = it.summary.replace(range) {
                            self.to_free.push(FreeMsg::Chunk {
                                range: old,
                                glyph_uses: None,
                            });
                        }
                        drop(glyph_uses);
                    }
                    ChunkPatch::Replace {
                        slot,
                        range,
                        glyph_uses,
                        ..
                    } => {
                        if let Some(c) = it.chunks.get_mut(slot as usize) {
                            let old = std::mem::replace(c, range);
                            self.to_free.push(FreeMsg::Chunk {
                                range: old,
                                glyph_uses: None,
                            });
                        }
                        if self.keep_txns
                            && let Some(g) = glyph_uses
                        {
                            self.glyph_lists.push((up.item, g));
                        }
                    }
                    ChunkPatch::Insert {
                        at,
                        range,
                        glyph_uses,
                        ..
                    } => {
                        let at = (at as usize).min(it.chunks.len());
                        it.chunks.insert(at, range);
                        if self.keep_txns
                            && let Some(g) = glyph_uses
                        {
                            self.glyph_lists.push((up.item, g));
                        }
                    }
                    ChunkPatch::Remove { slot } => {
                        if (slot as usize) < it.chunks.len() {
                            let old = it.chunks.remove(slot as usize);
                            self.to_free.push(FreeMsg::Chunk {
                                range: old,
                                glyph_uses: None,
                            });
                        }
                    }
                }
            }
            for p in up.props {
                match p {
                    PropPatch::Add {
                        slot,
                        parent,
                        xf,
                        flags,
                        ..
                    } => {
                        it.nodes.insert(
                            slot,
                            Inner {
                                parent,
                                t: [xf[4], xf[5]],
                                flags,
                                scroll: None,
                                spin: None,
                                spins_told: 0,
                            },
                        );
                    }
                    PropPatch::SetLocal { slot, xf } => {
                        if let Some(n) = it.nodes.get_mut(&slot) {
                            n.t = [xf[4], xf[5]];
                            n.spin = None;
                        }
                    }
                    PropPatch::Spin {
                        slot,
                        xf,
                        pivot,
                        rate,
                        epoch,
                        radius,
                        upright,
                        ..
                    } => {
                        if let Some(n) = it.nodes.get_mut(&slot) {
                            n.t = [xf[4], xf[5]];
                            n.spin = Some((pivot, rate, epoch, radius, upright));
                            n.spins_told += 1;
                        }
                    }
                    PropPatch::Remove { slot } => {
                        it.nodes.remove(&slot);
                        self.to_free.push(FreeMsg::Inner(slot));
                    }
                    PropPatch::AddClip {
                        slot,
                        node,
                        rect,
                        parent,
                        ..
                    } => {
                        it.clips.insert(slot, (node, rect, parent));
                    }
                    PropPatch::RemoveClip { slot } => {
                        it.clips.remove(&slot);
                        self.to_free.push(FreeMsg::Clip(slot));
                    }
                    PropPatch::Scroll {
                        slot,
                        viewport,
                        content,
                    } => {
                        if let Some(n) = it.nodes.get_mut(&slot) {
                            let s = n.scroll.get_or_insert(ScrollNode {
                                viewport,
                                content,
                                offset: 0.0,
                                stick_end: false,
                                painted: [0.0; 4],
                            });
                            let at_end = s.offset >= s.max() - 0.5;
                            s.viewport = viewport;
                            s.content = content;
                            let old = s.offset;
                            if s.stick_end && at_end {
                                s.offset = s.max();
                            }
                            s.offset = s.offset.clamp(0.0, s.max());
                            if s.offset != old {
                                events.push((slot, s.offset));
                            }
                        }
                    }
                    PropPatch::ScrollPainted { slot, rect } => {
                        if let Some(s) = it.nodes.get_mut(&slot).and_then(|n| n.scroll.as_mut()) {
                            s.painted = rect;
                        }
                    }
                    PropPatch::ScrollAdjust { slot, at, delta } => {
                        if let Some(s) = it.nodes.get_mut(&slot).and_then(|n| n.scroll.as_mut())
                            && at < s.offset
                        {
                            s.offset = (s.offset + delta).clamp(0.0, s.max());
                        }
                    }
                    PropPatch::ScrollStickEnd { slot, on } => {
                        if let Some(s) = it.nodes.get_mut(&slot).and_then(|n| n.scroll.as_mut()) {
                            s.stick_end = on;
                            if on {
                                let old = s.offset;
                                s.offset = s.max();
                                if old != s.offset {
                                    events.push((slot, s.offset));
                                }
                            }
                        }
                    }
                    PropPatch::ScrollTo { slot, rect } => {
                        if let Some(s) = it.nodes.get_mut(&slot).and_then(|n| n.scroll.as_mut()) {
                            let old = s.offset;
                            let (y, h, vh) = (rect[1], rect[3], s.viewport[3]);
                            if y < s.offset {
                                s.offset = y;
                            } else if y + h > s.offset + vh {
                                s.offset = y + h - vh;
                            }
                            s.offset = s.offset.clamp(0.0, s.max());
                            if s.offset != old {
                                events.push((slot, s.offset));
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(map) = up.hit {
                it.hit.push((map, txn.turn));
                if it.hit.len() > 2 {
                    let old = it.hit.remove(0);
                    self.to_free.push(FreeMsg::Hit(old.0));
                }
            }
            if let Some(sz) = up.natural
                && sz != it.size
            {
                it.size = sz;
                it.serial += 1;
                self.queue.push_back(UiEvent::Configure {
                    item: up.item,
                    size_serial: it.serial,
                    size: sz,
                    px_per_logical: 1.0,
                });
                self.stats.configures += 1;
            }
            for (slot, offset) in events {
                self.stats.scroll_events += 1;
                self.queue.push_back(UiEvent::Scroll {
                    item: up.item,
                    slot,
                    offset: [0.0, offset],
                });
            }
        }
        if let Some(ime) = txn.ime.take() {
            self.ime = ime;
        }
        if let Some(f) = txn.focused.take() {
            self.focus = f;
        }
        for r in txn.shell.drain(..) {
            match r {
                ShellRequest::Spawn { .. }
                | ShellRequest::Despawn { .. }
                | ShellRequest::Reorder { .. }
                | ShellRequest::Arrange { .. }
                | ShellRequest::SetSummary { .. }
                | ShellRequest::Areas { .. } => self.placements.push(r),
                ShellRequest::Image {
                    slot,
                    width,
                    height,
                    pixels,
                } => {
                    self.images.insert(slot, ([width, height], pixels));
                }
                ShellRequest::DropImage { slot } => {
                    self.images.remove(&slot);
                    self.streams.remove(&slot);
                    self.to_free.push(FreeMsg::Surface(slot));
                }
                ShellRequest::Stream { slot, source } => {
                    self.streams.insert(slot, source);
                }
                ShellRequest::Paste { item, seq, .. } => {
                    let wanted = self.c.w.paste_mimes(seq).unwrap_or_else(|| {
                        crate::world::TEXT_MIMES
                            .iter()
                            .map(|m| Arc::from(*m))
                            .collect()
                    });
                    let found = wanted
                        .iter()
                        .find_map(|m| self.clipboard.iter().find(|(t, _)| **t == **m).cloned());
                    let (mime, data) = found.unwrap_or_else(|| (Box::from(""), Arc::from([])));
                    self.queue.push_back(UiEvent::Paste {
                        seq,
                        item,
                        mime,
                        data,
                    });
                }
                ShellRequest::WatchPresentation { item, stamp } => {
                    self.presentations.insert(item, stamp);
                }
                ShellRequest::FrameRequest { item } => {
                    if !self.frame_requests.contains(&item) {
                        self.frame_requests.push(item);
                    }
                }
                other => self.shell.push(other),
            }
        }
        if self
            .shell
            .iter()
            .any(|r| matches!(r, ShellRequest::NeedBlock))
        {
            self.shell.retain(|r| !matches!(r, ShellRequest::NeedBlock));
            let (block, grant): (Arc<PlainBlock>, BlockGrant) = PlainBlock::new(BLOCK_PRIMS);
            self.blocks.push(block);
            let index = (self.blocks.len() - 1) as u16;
            self.queue.push_back(UiEvent::Block { index, grant });
        }
        if self.keep_txns {
            self.txns.push(txn);
        } else {
            txn.clear();
            self.to_free.push(FreeMsg::Txn(txn));
        }
    }

    /// Origin of inner node `slot` in item space, with the Stage's scroll offsets.
    pub fn node_origin(&self, item: ItemId, slot: u32) -> [f32; 2] {
        let Some(it) = self.items.get(&item) else {
            return [0.0, 0.0];
        };
        let mut p = [0.0f32, 0.0];
        let mut s = slot;
        for _ in 0..64 {
            if s == NONE || s == 0 {
                break;
            }
            let Some(n) = it.nodes.get(&s) else {
                break;
            };
            p[0] += n.t[0];
            p[1] += n.t[1] - n.scroll.map_or(0.0, |sc| sc.offset);
            s = n.parent;
        }
        p
    }

    fn clip_contains(&self, item: ItemId, clip: u32, p_item: [f32; 2]) -> bool {
        let Some(&(node, r, _)) = self.items.get(&item).and_then(|it| it.clips.get(&clip)) else {
            return true;
        };
        let o = self.node_origin(item, node);
        let q = [p_item[0] - o[0], p_item[1] - o[1]];
        q[0] >= r[0] && q[0] < r[0] + r[2] && q[1] >= r[1] && q[1] < r[1] + r[3]
    }

    /// Whether a prim under clip `clip` draws at item point `p_item`, as the Stage draws it: inside
    /// the clip and every clip around it (`PropPatch::AddClip`'s `parent`). A clip the Stage was
    /// never given draws against whatever its table holds there: nothing shows.
    pub fn clip_shows(&self, item: ItemId, clip: u32, p_item: [f32; 2]) -> bool {
        let Some(it) = self.items.get(&item) else {
            return false;
        };
        let mut c = clip;
        for _ in 0..64 {
            if c == 0 {
                return true;
            }
            let Some(&(_, _, parent)) = it.clips.get(&c) else {
                return false;
            };
            if !self.clip_contains(item, c, p_item) {
                return false;
            }
            c = parent;
        }
        false
    }

    /// The hit map a press on `item` is tested against: the newest whose content has flipped.
    fn shown_map(&self, item: ItemId) -> Option<Arc<HitMap>> {
        let it = self.items.get(&item)?;
        it.hit
            .iter()
            .rev()
            .find(|(_, t)| *t <= self.flipped_turn)
            .or(it.hit.first())
            .map(|(m, _)| m.clone())
    }

    /// The pointer moved to `p` (`None`: it left the output): as the Stage does, Content hears
    /// when the `HOVER` region under it changes, once for the region left and once for the one
    /// entered, and nothing for motion inside one.
    pub fn hover(&mut self, p: Option<[f32; 2]>) {
        let now = p
            .and_then(|p| self.hit(p))
            .filter(|h| h.4 & lince_wire::hit_flags::HOVER != 0)
            .map(|(item, node, bind_gen, _, _)| (item, node, bind_gen));
        let was = self.hovered;
        if was.map(|h| (h.0, h.1)) == now.map(|h| (h.0, h.1)) {
            return;
        }
        if let Some((item, node, bind_gen)) = was {
            self.queue.push_back(UiEvent::Hover {
                item,
                node,
                bind_gen,
                on: false,
            });
        }
        if let Some((item, node, bind_gen)) = now {
            self.queue.push_back(UiEvent::Hover {
                item,
                node,
                bind_gen,
                on: true,
            });
        }
        self.hovered = now;
        self.pump();
    }

    /// Hit test at a device point for a press or hover: the topmost item, then its regions
    /// (`02e` §10.2). An item is transparent where it has no region; scroll regions catch the
    /// wheel only, so a press passes through them to the regions below.
    pub fn hit(&self, p: [f32; 2]) -> Option<(ItemId, NodeRef, u32, [f32; 2], u32)> {
        self.hit_for(p, false)
            .map(|(id, r, q)| (id, r.target, r.bind_gen, q, r.flags))
    }

    /// The topmost item under `p` with a region there, for the wheel (scroll regions only) or
    /// for presses and hover (every other region), as the Stage tests it.
    fn hit_for(&self, p: [f32; 2], wheel: bool) -> Option<(ItemId, HitRegion, [f32; 2])> {
        let mut ids: Vec<ItemId> = self.items.keys().copied().collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        for id in ids {
            let it = &self.items[&id];
            let local = [p[0] - it.pos[0], p[1] - it.pos[1]];
            if !(local[0] >= 0.0
                && local[1] >= 0.0
                && local[0] < it.size[0]
                && local[1] < it.size[1])
            {
                continue;
            }
            let Some(map) = self.shown_map(id) else {
                continue;
            };
            if let Some((i, q)) = self.region_at(id, &map, local, wheel) {
                return Some((id, map.regions()[i], q));
            }
        }
        None
    }

    /// The topmost region of `map` under the item-space point `p` (later regions lie above
    /// earlier ones). A scroll region (C-41) names its scroller node and lives in the
    /// scroller's unscrolled viewport space, its parent's; every other region lives in its
    /// node's space and is hit only inside its clip.
    fn region_at(
        &self,
        item: ItemId,
        map: &HitMap,
        p: [f32; 2],
        wheel: bool,
    ) -> Option<(usize, [f32; 2])> {
        let it = self.items.get(&item)?;
        for (i, r) in map.regions().iter().enumerate().rev() {
            if r.flags & hit_flags::PASS != 0 {
                continue;
            }
            let scrolls = r.flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) != 0;
            let takes = if wheel {
                scrolls || r.flags & hit_flags::WHEEL != 0
            } else {
                !scrolls
            };
            if !takes {
                continue;
            }
            let space = if scrolls {
                it.nodes
                    .get(&r.node)
                    .map_or(0, |n| if n.parent == NONE { 0 } else { n.parent })
            } else {
                r.node
            };
            let o = self.node_origin(item, space);
            let q = [p[0] - o[0], p[1] - o[1]];
            if r.contains(q) && (r.clip == 0 || self.clip_contains(item, r.clip, p)) {
                return Some((i, q));
            }
        }
        None
    }

    /// A click at a device point: press and release through the hit test, with the binding
    /// generation of the region the user saw.
    pub fn click_at(&mut self, p: [f32; 2]) -> bool {
        let Some((item, node, bind_gen, local, _)) = self.hit(p) else {
            return false;
        };
        self.focus = Some(item);
        self.stats.presses += 1;
        let s1 = self.next_seq();
        self.queue.push_back(UiEvent::Pointer {
            seq: s1,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind: PointerKind::Press {
                button: button::LEFT,
                clicks: 1,
            },
            local,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
        let s2 = self.next_seq();
        self.queue.push_back(UiEvent::Pointer {
            seq: s2,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind: PointerKind::Release {
                button: button::LEFT,
            },
            local,
            mods: Mods(0),
            pen: None,
            time: 0,
        });
        self.pump();
        true
    }

    /// A key for the focused item, with the text the Stage's keymap gives it.
    pub fn key(&mut self, ks: u32, mods: Mods, text: Option<&str>) {
        let Some(item) = self.focus else {
            return;
        };
        let seq = self.next_seq();
        self.queue.push_back(UiEvent::Key {
            seq,
            item,
            keysym: ks,
            code: ks,
            pressed: true,
            repeat: false,
            mods,
            text: text.map(Into::into),
            time: 0,
        });
    }

    /// Types `s`, one key per character.
    pub fn type_keys(&mut self, s: &str) {
        for ch in s.chars() {
            let ks = if (ch as u32) < 0x100 {
                ch as u32
            } else {
                0x0100_0000 + ch as u32
            };
            self.key(ks, Mods(0), Some(&ch.to_string()));
        }
    }

    /// An input-method event for the focused item.
    pub fn ime(&mut self, ev: ImeEvent) {
        let Some(item) = self.focus else {
            return;
        };
        let seq = self.next_seq();
        self.queue.push_back(UiEvent::Ime {
            seq,
            item,
            ev,
            time: 0,
        });
    }

    /// Wheel over a device point, `dy` px (the Stage's 24 px per line): the topmost region under
    /// it that takes the wheel decides. A region that asked for it (`WHEEL`) sends it to Content;
    /// a scroll region names a scroller node, and from it the nearest scroller outward that can
    /// still move takes the step and Content is told the new offset. At the limit the wheel
    /// stops there; it never zooms. Returns whether a region caught it.
    pub fn wheel(&mut self, p: [f32; 2], dy: f32) -> bool {
        let Some((id, r, q)) = self.hit_for(p, true) else {
            return false;
        };
        if r.flags & (hit_flags::SCROLL_X | hit_flags::SCROLL_Y) == 0 {
            let seq = self.next_seq();
            self.queue.push_back(UiEvent::Pointer {
                seq,
                source: PointerSource::Mouse,
                item: id,
                node: r.target,
                bind_gen: r.bind_gen,
                kind: PointerKind::Wheel {
                    delta: [0.0, dy],
                    steps: [0.0, dy / 24.0],
                },
                local: q,
                mods: Mods(0),
                pen: None,
                time: 0,
            });
            return true;
        }
        let Some(it) = self.items.get_mut(&id) else {
            return false;
        };
        let mut slot = r.node;
        for _ in 0..64 {
            if slot == 0 || slot == NONE {
                break;
            }
            let Some(n) = it.nodes.get_mut(&slot) else {
                break;
            };
            if let Some(s) = n.scroll.as_mut()
                && ((dy > 0.0 && s.offset < s.max()) || (dy < 0.0 && s.offset > 0.0))
            {
                s.offset = (s.offset + dy).clamp(0.0, s.max());
                let off = s.offset;
                self.stats.scroll_events += 1;
                self.queue.push_back(UiEvent::Scroll {
                    item: id,
                    slot,
                    offset: [0.0, off],
                });
                break;
            }
            slot = n.parent;
        }
        true
    }

    /// The Stage's offset of a scroll node.
    pub fn scroll_offset(&self, item: ItemId, slot: u32) -> Option<f32> {
        self.items
            .get(&item)?
            .nodes
            .get(&slot)?
            .scroll
            .map(|s| s.offset)
    }

    fn read(&self, r: ArenaRange) -> Vec<Prim> {
        let mut out = vec![
            Prim {
                a: [0.0; 4],
                colour: 0,
                style: 0,
                node: 0,
                clip: 0
            };
            r.count as usize
        ];
        if let Some(b) = self.blocks.get(r.block as usize) {
            let _ = b.read(r.first, &mut out);
        }
        out
    }

    /// Every prim an item draws at its level, in draw order, with its node's origin in item
    /// space.
    pub fn prims(&self, item: ItemId) -> Vec<(Prim, [f32; 2])> {
        let Some(it) = self.items.get(&item) else {
            return Vec::new();
        };
        let ranges: Vec<ArenaRange> = if it.level == Lod::Live && !it.chunks.is_empty() {
            it.chunks.clone()
        } else {
            it.summary.into_iter().collect()
        };
        let mut out = Vec::new();
        for r in ranges {
            for p in self.read(r) {
                let o = self.node_origin(item, p.node);
                out.push((p, o));
            }
        }
        out
    }

    /// Glyph prims drawn by an item.
    pub fn glyph_count(&self, item: ItemId) -> usize {
        self.prims(item)
            .iter()
            .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32)
            .count()
    }
}

/// Why a text is not readable (`05am` §4: the five failures it rejects by name).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    Missing,
    Transparent,
    Moved,
    Clipped,
    Covered,
}

/// The result of the readable check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Readable {
    pub glyphs: u32,
    pub inked_px: u32,
    pub visible_px: u32,
    pub min_contrast: f32,
    pub verdict: Result<(), Unreadable>,
}

fn lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgba: u32) -> f32 {
    let a = ((rgba >> 24) & 255) as f32 / 255.0;
    let un = |s: u32| {
        if a > 0.0 {
            (((rgba >> s) & 255) as f32 / 255.0 / a).min(1.0)
        } else {
            0.0
        }
    };
    0.2126 * lin(un(0)) + 0.7152 * lin(un(8)) + 0.0722 * lin(un(16))
}

fn contrast(a: u32, b: u32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Canvas background behind items that draw no opaque box.
pub const CANVAS: u32 = crate::style::rgba(30, 33, 40, 255);

impl StageDouble {
    /// Attaches a test session: the accessibility tree with its name index.
    pub fn attach(&mut self) {
        self.attach_as(Access::attach(true));
    }

    /// Attaches the test protocol as a screen reader is: texts get their runs too (C-130).
    pub fn attach_reader(&mut self) {
        self.attach_as(Access::attach_reader());
    }

    fn attach_as(&mut self, access: Access) {
        self.c.access = Some(access);
        let w = &mut self.c.w;
        let all: Vec<NodeIdx> = (0..w.rows.live.len() as u32)
            .filter(|n| w.rows.is_live(*n))
            .collect();
        w.sem_dirty.extend(all);
        self.pump();
    }

    fn access(&self) -> Option<&Access> {
        self.c.access.as_ref()
    }

    /// `find(name, role)`: an index lookup (`02f` §16.2).
    pub fn find(&self, role: Role, name: &str) -> Option<NodeIdx> {
        self.access()?.find(role, name)
    }

    /// The device rectangle of a row: its box through its owner's node, with scroll offsets.
    pub fn node_rect(&self, n: NodeIdx) -> Option<[f32; 4]> {
        let w = &self.c.w;
        if !w.rows.is_live(n) {
            return None;
        }
        let item = w.rows.item[n as usize];
        let it = self.items.get(&item)?;
        let owner = if w.owners.contains_key(&n)
            && !matches!(
                w.rows.kind[n as usize],
                crate::rows::NodeKind::Scroll | crate::rows::NodeKind::List
            ) {
            n
        } else {
            w.rows.boundary[n as usize]
        };
        let root = w.items.get(&item).map_or(NIL, |i| i.root);
        let slot = w.rows.inner[owner as usize];
        let o = if owner == root {
            [0.0, 0.0]
        } else {
            self.node_origin(item, slot)
        };
        let p = if owner == n {
            [0.0, 0.0]
        } else {
            w.pos_in(n, owner)
        };
        let b = w.rows.lbox[n as usize];
        Some([it.pos[0] + o[0] + p[0], it.pos[1] + o[1] + p[1], b.w, b.h])
    }

    /// `Click`: resolves the control by name, takes the centre of its region and synthesises
    /// the press and release through the hit test, so the real routing is exercised.
    pub fn click(&mut self, role: Role, name: &str) -> Result<(), String> {
        let n = self
            .find(role, name)
            .ok_or_else(|| format!("no {role:?} named {name:?}"))?;
        let r = self.node_rect(n).ok_or("the control has no box")?;
        let p = [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
        match self.hit(p) {
            Some((_, target, _, _, _)) if target.0 == n => {}
            Some((_, target, _, _, _)) => {
                return Err(format!("{name:?} is covered by row {}", target.0));
            }
            None => return Err(format!("nothing to press at {p:?}")),
        }
        self.click_at(p);
        Ok(())
    }

    /// `Text`: enters through the input-method commit path (`02e` §10.2).
    pub fn text(&mut self, s: &str) {
        self.ime(ImeEvent::Commit { text: s.into() });
        self.pump();
    }

    /// A key with no modifiers.
    pub fn press(&mut self, ks: u32) {
        self.press_key(ks, Mods(0));
    }

    /// Number of arrows in the newest edge set `owner` published.
    pub fn edges_of(&self, owner: ItemId) -> Option<usize> {
        self.shell.iter().rev().find_map(|r| match r {
            ShellRequest::SetEdges { owner: o, edges } if *o == owner => Some(edges.len()),
            _ => None,
        })
    }

    /// Rules Content sent to Dynamics, as the size of each Area's filter (`None`: no filter).
    pub fn rules_sent(&self) -> Vec<Option<usize>> {
        self.c
            .w
            .dyn_out
            .iter()
            .filter_map(|c| match c {
                lince_wire::DynCmd::SetRules { rules, .. } => Some(
                    rules
                        .as_ref()
                        .and_then(|r| r.filter.as_ref().map(|f| f.len())),
                ),
                _ => None,
            })
            .collect()
    }

    /// `Key`.
    pub fn press_key(&mut self, ks: u32, mods: Mods) {
        let text = match ks {
            keysym::RETURN
            | keysym::TAB
            | keysym::ISO_LEFT_TAB
            | keysym::ESCAPE
            | keysym::BACKSPACE => None,
            k if (0x20..0x7f).contains(&k) && !mods.has(Mods::CTRL) => {
                char::from_u32(k).map(|c| c.to_string())
            }
            _ => None,
        };
        self.key(ks, mods, text.as_deref());
        self.pump();
    }

    fn holds(&self, wait: &Wait) -> bool {
        let Some(a) = self.access() else {
            return false;
        };
        match wait {
            Wait::Visible(role, name) => {
                a.find_all(*role, name).into_iter().any(|n| self.visible(n))
            }
            Wait::Absent(role, name) => a.find_all(*role, name).is_empty(),
            Wait::Value(role, name, v) => a
                .find_all(*role, name)
                .into_iter()
                .any(|n| a.values.get(&n).is_some_and(|x| &**x == v)),
            Wait::Focused(role, name) => a
                .find_all(*role, name)
                .into_iter()
                .any(|n| self.c.w.focus.is_some_and(|f| f.1 == n)),
        }
    }

    /// A row is visible when its item is shown and its box has a non-empty part inside the item,
    /// inside every scroll viewport above it, and on the output.
    pub fn visible(&self, n: NodeIdx) -> bool {
        let Some(r) = self.node_rect(n) else {
            return false;
        };
        let item = self.c.w.rows.item[n as usize];
        let Some(it) = self.items.get(&item) else {
            return false;
        };
        let mut x0 = r[0].max(it.pos[0]).max(0.0);
        let mut y0 = r[1].max(it.pos[1]).max(0.0);
        let mut x1 = (r[0] + r[2])
            .min(it.pos[0] + it.size[0])
            .min(self.output[0]);
        let mut y1 = (r[1] + r[3])
            .min(it.pos[1] + it.size[1])
            .min(self.output[1]);
        let w = &self.c.w;
        let mut p = w.rows.parent[n as usize];
        while p != NIL {
            if w.lists.contains_key(&p)
                && let Some(v) = self.node_rect(p)
            {
                x0 = x0.max(v[0]);
                y0 = y0.max(v[1]);
                x1 = x1.min(v[0] + v[2]);
                y1 = y1.min(v[1] + v[3]);
            }
            p = w.rows.parent[p as usize];
        }
        x1 > x0 && y1 > y0
    }

    /// `Wait`: re-evaluated at the end of turns, with a deadline in turns.
    pub fn wait(&mut self, wait: Wait, turns: u32) -> Result<(), String> {
        for _ in 0..turns.max(1) {
            if self.holds(&wait) {
                return Ok(());
            }
            self.pump();
        }
        if self.holds(&wait) {
            Ok(())
        } else {
            Err(format!("timed out waiting for {wait:?}"))
        }
    }

    /// The "readable" definition (`05am` §4) evaluated on what Content published, with no GPU:
    /// glyph prims inside the control's box, rasterised on the CPU at the size shown; ink against
    /// the nearest opaque prim beneath; pixels inside the output, the clip and not under an
    /// opaque prim drawn later.
    pub fn readable(&mut self, n: NodeIdx) -> Readable {
        let none = Readable {
            glyphs: 0,
            inked_px: 0,
            visible_px: 0,
            min_contrast: 0.0,
            verdict: Err(Unreadable::Missing),
        };
        let Some(r) = self.node_rect(n) else {
            return none;
        };
        let item = self.c.w.rows.item[n as usize];
        let Some(it) = self.items.get(&item) else {
            return none;
        };
        let pos = it.pos;
        let prims = self.prims(item);
        let mut glyphs = 0u32;
        let mut inked = 0u32;
        let mut visible = 0u32;
        let mut unclipped = 0u32;
        let mut min_c = f32::MAX;
        let mut transparent = false;
        let mut elsewhere = 0u32;
        let (rx0, ry0, rx1, ry1) = (r[0], r[1], r[0] + r[2], r[1] + r[3]);
        for (k, (p, o)) in prims.iter().enumerate() {
            if p.kind_bits() != Kind::Glyph as u32 {
                continue;
            }
            let (gx, gy) = (pos[0] + o[0] + p.a[0], pos[1] + o[1] + p.a[1]);
            let (slot, inst) = (p.a[2].to_bits(), p.a[3].to_bits());
            let (Some((face, gid)), Some((_, size))) = (
                self.c.w.text.glyph_of_slot(slot),
                self.c.w.text.font_of_inst(inst),
            ) else {
                continue;
            };
            let inside = gx >= rx0 - 1.0 && gx < rx1 && gy > ry0 && gy - 0.8 * size < ry1;
            if !inside {
                elsewhere += 1;
                continue;
            }
            let bin = ((gx.fract() * 4.0 + 0.5) as u8) & 3;
            let Some(mask) = self.c.w.text.coverage(face, gid, size, bin) else {
                continue;
            };
            glyphs += 1;
            let bg = prims[..k]
                .iter()
                .rev()
                .find(|(q, qo)| {
                    q.kind_bits() == Kind::Rect as u32 && (q.colour >> 24) == 255 && {
                        let (x, y) = (pos[0] + qo[0] + q.a[0], pos[1] + qo[1] + q.a[1]);
                        gx >= x && gx < x + q.a[2] && gy - 1.0 >= y && gy - 1.0 < y + q.a[3]
                    }
                })
                .map_or(CANVAS, |(q, _)| q.colour);
            let c = if p.colour >> 24 == 0 {
                1.0
            } else {
                contrast(p.colour, bg)
            };
            if p.colour >> 24 == 0 {
                transparent = true;
            }
            min_c = min_c.min(c);
            let (x0, y0) = (gx.floor() as i32 + mask.left, gy.round() as i32 - mask.top);
            for yy in 0..mask.height as i32 {
                for xx in 0..mask.width as i32 {
                    if mask.alpha[(yy as u32 * mask.width + xx as u32) as usize] < 64 {
                        continue;
                    }
                    inked += 1;
                    let (px, py) = ((x0 + xx) as f32 + 0.5, (y0 + yy) as f32 + 0.5);
                    if px < 0.0 || py < 0.0 || px >= self.output[0] || py >= self.output[1] {
                        continue;
                    }
                    if !self.clip_shows(item, p.clip, [px - pos[0], py - pos[1]]) {
                        continue;
                    }
                    unclipped += 1;
                    let covered = prims[k + 1..].iter().any(|(q, qo)| {
                        q.kind_bits() == Kind::Rect as u32 && (q.colour >> 24) == 255 && {
                            let (x, y) = (pos[0] + qo[0] + q.a[0], pos[1] + qo[1] + q.a[1]);
                            px >= x && px < x + q.a[2] && py >= y && py < y + q.a[3]
                        }
                    });
                    if !covered {
                        visible += 1;
                    }
                }
            }
        }
        let no_ink = self
            .c
            .w
            .rows
            .text_style(n)
            .is_some_and(|ts| self.c.w.styles.t(ts).colour == 0)
            && self.c.w.text_of(n).is_some_and(|t| !t.trim().is_empty());
        let verdict = if glyphs == 0 && no_ink {
            Err(Unreadable::Transparent)
        } else if glyphs == 0 {
            if elsewhere > 0 && self.c.w.text_of(n).is_some_and(|t| !t.trim().is_empty()) {
                Err(Unreadable::Moved)
            } else {
                Err(Unreadable::Missing)
            }
        } else if transparent || min_c < 3.0 {
            Err(Unreadable::Transparent)
        } else if (unclipped as f32) < 0.75 * inked as f32 {
            Err(Unreadable::Clipped)
        } else if (visible as f32) < 0.75 * inked as f32 {
            Err(Unreadable::Covered)
        } else {
            Ok(())
        };
        Readable {
            glyphs,
            inked_px: inked,
            visible_px: visible,
            min_contrast: if min_c == f32::MAX { 0.0 } else { min_c },
            verdict,
        }
    }
}

/// A headless Content with one block of plain memory and plain tables, over `fonts`.
pub fn headless_content(
    fonts: Arc<lince_wire::FontDb>,
) -> Result<(Content, Arc<PlainBlock>), String> {
    let (block, grant) = PlainBlock::new(BLOCK_PRIMS);
    let (_, styles) = lince_wire::PlainTable::new::<lince_wire::Style>(4096);
    let (_, styles) = styles.split_at(lince_wire::slots::STAGE_STYLES);
    let (_, fonts_w) = lince_wire::PlainTable::new::<lince_wire::FontInstGpu>(256);
    let (_, glyphs) = lince_wire::PlainTable::new::<lince_wire::GlyphInfo>(16_384);
    let grants = lince_wire::ContentGrants {
        block_index: 0,
        block: grant,
        styles,
        font_insts: fonts_w,
        glyph_info: glyphs,
    };
    let mut c = Content::new(grants, fonts)?;
    c.sched.promote_dwell_ns = 0;
    let _ = hit_flags::CLICK;
    Ok((c, block))
}
