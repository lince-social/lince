//! Encoding and publication (`02d` §8.2 "Encoding", "Publication"; `04c` C2.1–C2.3, C3
//! "Summary chunk", C12.3; `05a` §3).
//!
//! Rows become 32-byte primitives written straight into the arena blocks the Stage granted, in
//! ranges no chunk references yet (G1). Each chunk owner (an item root, a list row, a field, a
//! scroll container's content) is one chunk, in the coordinates of its own inner node, so moving
//! it is a transform write and never a re-encode. The transaction then names the new ranges, the
//! inner nodes and clips, the hit map that matches the chunks (N1), and the binding generations
//! a press must still match (C12.3). Old ranges and slots come back from the Stage only after the
//! last frame that drew them (G5).

use crate::layout::text_layout;
use crate::rows::{NIL, NodeIdx, NodeKind};
use crate::style::{Overflow, Visual};
use crate::world::{Owner, World};
use lince_wire::gpu::{BLOCK_PRIMS, NONE};
use lince_wire::hit::NO_PARENT;
use lince_wire::txn::ChunkBand;
use lince_wire::{
    ArenaRange, ArenaWriter, BlockGrant, ChunkPatch, CursorShape, GlyphUses, HitMap, HitRegion,
    HitShape, ItemId, ItemUpdate, Kind, NodeRef, PlainBlock, Prim, PropPatch, Rect, ShellRequest,
    StyleId, Txn, chunk_flags, hit_flags, inner_flags, slots,
};
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Size classes of small ranges: powers of two from `2^MIN_CLASS` to `2^MAX_CLASS` prims.
const MIN_CLASS: u32 = 4;
const MAX_CLASS: u32 = 13;
const CLASSES: usize = (MAX_CLASS - MIN_CLASS + 1) as usize;
/// The prims a class carves at once when its list is empty (at least one slot).
const SLAB_PRIMS: u32 = 16_384;

/// The size class of a range of `count` prims, `None` above the largest class.
#[inline]
fn class_of(count: u32) -> Option<usize> {
    if count > 1 << MAX_CLASS {
        return None;
    }
    let bits = 32 - (count.max(1) - 1).leading_zeros();
    Some(bits.max(MIN_CLASS) as usize - MIN_CLASS as usize)
}

#[inline]
fn class_size(c: usize) -> u32 {
    1 << (c as u32 + MIN_CLASS)
}

/// Allocator of prim ranges in Content's blocks (stage D-06: the bookkeeping lives on the CPU,
/// never in the write-only mapped memory). A chunk is written anew at every change and its old
/// range comes back a frame later, so ranges are taken and given back all the time (a terminal
/// flood: one per row per frame): ranges up to 8,192 prims take a slot of their size class,
/// rounded up to a power of two, from a free list (constant time each way; a class with no free
/// slot carves a slab from the map); larger ranges are best fit from a map by size, merged with
/// their neighbours when they come back. When the map has no room, the free slots go back into
/// it, merged, before another block is asked for (C-85).
#[derive(Debug, Default)]
pub struct RangeAlloc {
    by_addr: BTreeMap<(u16, u32), u32>,
    by_size: BTreeSet<(u32, u16, u32)>,
    /// Free slots of each size class.
    classes: [Vec<(u16, u32)>; CLASSES],
    /// Prims in the map and in free slots.
    free_prims: u64,
}

impl RangeAlloc {
    pub fn add_block(&mut self, block: u16, capacity: u32) {
        self.insert(block, 0, capacity);
    }

    pub fn free_prims(&self) -> u64 {
        self.free_prims
    }

    /// The prims a range of `count` holds while it is out: its class's slot, or itself.
    pub fn held(count: u32) -> u32 {
        match (count, class_of(count)) {
            (0, _) => 0,
            (_, Some(c)) => class_size(c),
            (n, None) => n,
        }
    }

    fn insert(&mut self, block: u16, first: u32, count: u32) {
        self.by_addr.insert((block, first), count);
        self.by_size.insert((count, block, first));
        self.free_prims += count as u64;
    }

    fn remove(&mut self, block: u16, first: u32, count: u32) {
        self.by_addr.remove(&(block, first));
        self.by_size.remove(&(count, block, first));
        self.free_prims -= count as u64;
    }

    pub fn alloc(&mut self, count: u32) -> Option<ArenaRange> {
        if count == 0 {
            return Some(ArenaRange::EMPTY);
        }
        let Some(c) = class_of(count) else {
            return self.alloc_exact(count).or_else(|| {
                self.reclaim();
                self.alloc_exact(count)
            });
        };
        let size = class_size(c);
        if let Some((block, first)) = self.classes[c].pop() {
            self.free_prims -= size as u64;
            return Some(ArenaRange {
                block,
                first,
                count,
            });
        }
        let slots = (SLAB_PRIMS / size).max(1);
        let slab = self
            .alloc_exact(size * slots)
            .map(|r| (r, slots))
            .or_else(|| self.alloc_exact(size).map(|r| (r, 1)))
            .or_else(|| {
                self.reclaim();
                self.alloc_exact(size).map(|r| (r, 1))
            })?;
        let (r, n) = slab;
        for k in (1..n).rev() {
            self.classes[c].push((r.block, r.first + k * size));
            self.free_prims += size as u64;
        }
        Some(ArenaRange {
            block: r.block,
            first: r.first,
            count,
        })
    }

    /// Best fit from the map, exactly `count` prims.
    fn alloc_exact(&mut self, count: u32) -> Option<ArenaRange> {
        let &(len, block, first) = self.by_size.range((count, 0, 0)..).next()?;
        self.remove(block, first, len);
        if len > count {
            self.insert(block, first + count, len - count);
        }
        Some(ArenaRange {
            block,
            first,
            count,
        })
    }

    /// Every free slot goes back into the map, merged with its neighbours.
    fn reclaim(&mut self) {
        for c in 0..CLASSES {
            let size = class_size(c);
            for (block, first) in std::mem::take(&mut self.classes[c]) {
                self.free_prims -= size as u64;
                self.free_exact(ArenaRange {
                    block,
                    first,
                    count: size,
                });
            }
        }
    }

    /// Returns a range the Stage gave back (G5).
    pub fn free(&mut self, r: ArenaRange) {
        if r.count == 0 {
            return;
        }
        match class_of(r.count) {
            Some(c) => {
                self.classes[c].push((r.block, r.first));
                self.free_prims += class_size(c) as u64;
            }
            None => self.free_exact(r),
        }
    }

    /// Gives `r` back to the map, merged with free neighbours.
    fn free_exact(&mut self, r: ArenaRange) {
        let (mut first, mut count) = (r.first, r.count);
        if let Some((&(b, f), &c)) = self.by_addr.range(..(r.block, r.first)).next_back()
            && b == r.block
            && f + c == r.first
        {
            self.remove(b, f, c);
            first = f;
            count += c;
        }
        if let Some(&c) = self.by_addr.get(&(r.block, r.first + r.count)) {
            self.remove(r.block, r.first + r.count, c);
            count += c;
        }
        self.insert(r.block, first, count);
    }
}

/// A clip a node with `overflow: Clip` or a scroll viewport owns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipRec {
    pub slot: u32,
    pub node: u32,
    pub rect: [f32; 4],
    /// The clip around it, which the Stage cuts it by too (0: none).
    pub parent: u32,
}

/// Counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncodeStats {
    pub chunks: u64,
    pub prims: u64,
    pub bytes: u64,
    pub blocks_requested: u64,
}

/// Content's writer of GPU memory and allocator of slots.
#[derive(Debug)]
pub struct Encoder {
    pub arena: ArenaWriter,
    pub alloc: RangeAlloc,
    inner_next: u32,
    inner_free: Vec<u32>,
    clip_next: u32,
    clip_free: Vec<u32>,
    pub clips: FxHashMap<NodeIdx, ClipRec>,
    scratch: Vec<Prim>,
    uses: Vec<(u32, u32)>,
    block_requested: bool,
    // An item can have more live chunks than fit in its first grant.
    // Only a grant reawakens these owners, and only if their slots still match.
    waiting: FxHashMap<NodeIdx, u32>,
    waiting_summaries: BTreeSet<ItemId>,
    pub stats: EncodeStats,
}

impl Encoder {
    /// An encoder over the block the Stage granted at start.
    pub fn new(index: u16, grant: BlockGrant) -> Self {
        let mut arena = ArenaWriter::new();
        let cap = grant.capacity();
        arena.attach(index, grant);
        let mut alloc = RangeAlloc::default();
        alloc.add_block(index, cap);
        Encoder {
            arena,
            alloc,
            inner_next: slots::INNER,
            inner_free: Vec::new(),
            clip_next: slots::CLIP,
            clip_free: Vec::new(),
            clips: FxHashMap::default(),
            scratch: Vec::with_capacity(1024),
            uses: Vec::with_capacity(256),
            block_requested: false,
            waiting: FxHashMap::default(),
            waiting_summaries: BTreeSet::new(),
            stats: EncodeStats::default(),
        }
    }

    /// An encoder over one block of plain memory (no GPU), with the reader the harness checks
    /// published content through.
    pub fn headless() -> (Encoder, Arc<PlainBlock>) {
        let (block, grant) = PlainBlock::new(BLOCK_PRIMS);
        (Encoder::new(0, grant), block)
    }

    /// A further block from the Stage (`UiEvent::Block`).
    pub fn add_block(&mut self, index: u16, grant: BlockGrant) {
        let cap = grant.capacity();
        self.arena.attach(index, grant);
        self.alloc.add_block(index, cap);
        self.block_requested = false;
    }

    pub fn alloc_inner(&mut self) -> u32 {
        self.inner_free.pop().unwrap_or_else(|| {
            self.inner_next += 1;
            self.inner_next - 1
        })
    }

    /// A slot that was allocated but never sent: reusable at once.
    pub fn unused_inner(&mut self, slot: u32) {
        self.inner_free.push(slot);
    }

    /// A slot the Stage gave back (G5).
    pub fn free_inner(&mut self, slot: u32) {
        self.inner_free.push(slot);
    }

    pub fn alloc_clip(&mut self) -> u32 {
        self.clip_free.pop().unwrap_or_else(|| {
            self.clip_next += 1;
            self.clip_next - 1
        })
    }

    pub fn free_clip(&mut self, slot: u32) {
        self.clip_free.push(slot);
    }

    /// Writes `prims` into a fresh range. `None` when no block has room: the Stage is asked for
    /// one (once) and the owner stays dirty.
    fn write(&mut self, shell: &mut Vec<ShellRequest>, prims: &[Prim]) -> Option<ArenaRange> {
        let Some(r) = self.alloc.alloc(prims.len() as u32) else {
            if !self.block_requested {
                self.block_requested = true;
                self.stats.blocks_requested += 1;
                shell.push(ShellRequest::NeedBlock);
            }
            return None;
        };
        if r.count > 0 && self.arena.write(r.block, r.first, prims).is_err() {
            self.alloc.free(r);
            return None;
        }
        self.stats.chunks += 1;
        self.stats.prims += prims.len() as u64;
        self.stats.bytes += size_of_val(prims) as u64;
        Some(r)
    }
}

/// Resume a blocked publication, including owners that have received no
/// new events since the failed allocation. A recycled row is a different owner.
pub(crate) fn grant_block(w: &mut World, index: u16, grant: BlockGrant) {
    w.enc.add_block(index, grant);
    for (node, slot) in w.enc.waiting.drain() {
        if w.owners.get(&node).is_some_and(|o| o.slot == slot) {
            w.paint_dirty.insert(node);
        }
    }
    for item in std::mem::take(&mut w.enc.waiting_summaries) {
        if let Some(it) = w.items.get_mut(&item) {
            it.summary_dirty = true;
            w.items_dirty.insert(item);
        }
    }
}

/// Text may be several boxes below a selected row. Stop at the first
/// painted background, without guessing a contrast over an image or wash.
pub(crate) fn backdrop(w: &World, mut n: NodeIdx) -> u32 {
    while n != NIL {
        let i = n as usize;
        let fill = w.styles.v(w.rows.vstyle[i]).fill;
        if w.paints.contains_key(&n) || crate::over_effect::drops_fill(w, n) {
            return 0;
        }
        if fill != 0 {
            return fill;
        }
        n = w.rows.parent[i];
    }
    0
}

/// Selection highlight and caret colours of fields: the theme's accent (references, resolved
/// where a prim takes them).
const SELECTION: u32 = crate::theme::faded(crate::theme::colour(crate::theme::slot::ACCENT), 90);
pub(crate) const CARET: u32 = crate::theme::colour(crate::theme::slot::ACCENT);

/// The glyph list of a chunk, grouped by font instance (C6.5).
fn glyph_uses(uses: &mut Vec<(u32, u32)>) -> Option<GlyphUses> {
    if uses.is_empty() {
        return None;
    }
    glyph_uses_sorted(uses)
}

/// The glyph list of a chunk whose glyphs were listed once each (a terminal row): grouped by font
/// instance in the order first used, without sorting (most rows use one font instance).
fn glyph_uses_unique(uses: &[(u32, u32)]) -> Option<GlyphUses> {
    let first = uses.first()?.0;
    if uses.iter().all(|u| u.0 == first) {
        return Some(Box::new([(first, uses.iter().map(|u| u.1).collect())]));
    }
    let mut fonts: Vec<u32> = Vec::new();
    for u in uses {
        if !fonts.contains(&u.0) {
            fonts.push(u.0);
        }
    }
    Some(
        fonts
            .into_iter()
            .map(|f| (f, uses.iter().filter(|u| u.0 == f).map(|u| u.1).collect()))
            .collect(),
    )
}

fn glyph_uses_sorted(uses: &mut Vec<(u32, u32)>) -> Option<GlyphUses> {
    uses.sort_unstable();
    uses.dedup();
    let mut out: Vec<(u32, Box<[u32]>)> = Vec::new();
    let mut i = 0;
    while i < uses.len() {
        let fi = uses[i].0;
        let j = uses[i..]
            .iter()
            .position(|u| u.0 != fi)
            .map_or(uses.len(), |k| i + k);
        out.push((fi, uses[i..j].iter().map(|u| u.1).collect()));
        i = j;
    }
    Some(out.into_boxed_slice())
}

struct Emit {
    prims: Vec<Prim>,
    uses: Vec<(u32, u32)>,
    /// Each glyph is listed once in `uses` (a terminal row's).
    uses_unique: bool,
    bounds: Rect,
    has_text: bool,
    largest_font: f32,
    /// No prim is a picture (a terminal row's): the chunk's flags need no look at its prims.
    no_images: bool,
    /// Device px per logical px of the item: boxes and baselines land on whole device px.
    snap: f32,
}

/// `v` on the nearest whole device px, `s` device px per logical px (0: as it is).
#[inline]
fn snap(v: f32, s: f32) -> f32 {
    if s > 0.0 { (v * s).round() / s } else { v }
}

/// A box at `pos`, `b` wide and high, with its edges on whole device px: each edge rounded on
/// its own, so boxes that touch still touch (the old layout's rounding).
#[inline]
fn snap_box(pos: [f32; 2], w: f32, h: f32, s: f32) -> ([f32; 2], f32, f32) {
    let (x0, y0) = (snap(pos[0], s), snap(pos[1], s));
    ([x0, y0], snap(pos[0] + w, s) - x0, snap(pos[1] + h, s) - y0)
}

/// Device px per logical px of `item`.
fn snap_of(w: &World, item: ItemId) -> f32 {
    w.items.get(&item).map_or(1.0, |it| it.px_per_logical)
}

impl Emit {
    fn push(&mut self, p: Prim, r: Rect) {
        self.prims.push(p);
        self.bounds = self.bounds.union(&r);
    }
}

/// Prims of one node at `pos` in the space of inner node `slot`, clipped by `clip`.
fn emit_node(
    w: &mut World,
    n: NodeIdx,
    pos: [f32; 2],
    slot: u32,
    clip: u32,
    own_box: bool,
    out: &mut Emit,
) {
    let i = n as usize;
    let laid = w.rows.lbox[i];
    let (pos, sw, sh) = snap_box(pos, laid.w, laid.h, out.snap);
    let b = crate::rows::LayoutBox {
        w: sw,
        h: sh,
        ..laid
    };
    let base = w.rows.vstyle[i];
    let style = if w.rows.kind[i] == NodeKind::Editable {
        w.field_visual(n, base)
    } else {
        base
    };
    let v = *w.styles.v(style);
    let (rect_style, shadow_style) = w.styles.visual_gpu[style.0 as usize];
    let r = Rect::from_xywh(pos[0], pos[1], b.w, b.h);
    if own_box && v.draws() {
        if let Some((p, _)) = v.shadow {
            let grow = p[0].abs().max(p[1].abs()) + 3.0 * p[2] + p[3];
            out.push(
                Prim::rect(
                    Kind::Shadow,
                    [pos[0], pos[1], b.w, b.h],
                    0,
                    0,
                    shadow_style,
                    slot,
                    clip,
                ),
                Rect::from_xywh(
                    pos[0] - grow,
                    pos[1] - grow,
                    b.w + 2.0 * grow,
                    b.h + 2.0 * grow,
                ),
            );
        }
        match w.paints.get(&n).copied() {
            Some(crate::world::Paint::PickerHsv { hue }) => out.push(
                Prim::rect(
                    Kind::PickerHsv,
                    [pos[0], pos[1], b.w, b.h],
                    picker_word(Some(hue)),
                    0,
                    rect_style,
                    slot,
                    clip,
                ),
                r,
            ),
            Some(crate::world::Paint::PickerHue) => out.push(
                Prim::rect(
                    Kind::PickerHue,
                    [pos[0], pos[1], b.w, b.h],
                    picker_word(None),
                    0,
                    rect_style,
                    slot,
                    clip,
                ),
                r,
            ),
            Some(crate::world::Paint::Gradient { from, to, angle }) => {
                let xywh = [pos[0], pos[1], b.w, b.h];
                if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::GRADIENT)
                    || !angle.is_finite()
                {
                    if to >> 24 != 0 {
                        out.push(
                            Prim::rect(Kind::Rect, xywh, to, 0, rect_style, slot, clip),
                            r,
                        );
                    }
                } else {
                    let (under, over, along) = if from >> 24 == 255 || to >> 24 == 0 {
                        (to, from, angle)
                    } else {
                        (from, to, angle + std::f32::consts::PI)
                    };
                    if under >> 24 != 0 {
                        out.push(
                            Prim::rect(Kind::Rect, xywh, under, 0, rect_style, slot, clip),
                            r,
                        );
                    }
                    if over >> 24 != 0 {
                        let fade = w.styles.gpu_style(lince_wire::Style {
                            radii: [v.radius; 4],
                            params: [along, 0.0],
                            ..Default::default()
                        });
                        out.push(
                            Prim::rect(Kind::Gradient, xywh, over, 0, fade, slot, clip),
                            r,
                        );
                    }
                }
            }
            _ => {
                if (v.fill >> 24 != 0 || v.border > 0.0) && !crate::over_effect::drops_fill(w, n) {
                    let flags = if v.opaque() {
                        lince_wire::prim_flags::OPAQUE
                    } else {
                        0
                    };
                    out.push(
                        Prim::rect(
                            Kind::Rect,
                            [pos[0], pos[1], b.w, b.h],
                            v.fill,
                            flags,
                            rect_style,
                            slot,
                            clip,
                        ),
                        r,
                    );
                }
            }
        }
    }
    if own_box && w.images.nodes.contains_key(&n) {
        let l = w.layout_of(n);
        let inner = [pos[0] + l.padding[0], pos[1] + l.padding[1]];
        let size = [
            (b.w - l.padding[0] - l.padding[2]).max(0.0),
            (b.h - l.padding[1] - l.padding[3]).max(0.0),
        ];
        for p in w.image_prims(n, inner, size, slot, clip) {
            out.push(p, Rect::from_xywh(p.a[0], p.a[1], p.a[2], p.a[3]));
        }
    }
    if own_box && !w.media.nodes.is_empty() && w.media.nodes.contains_key(&n) {
        let l = w.layout_of(n);
        let inner = [pos[0] + l.padding[0], pos[1] + l.padding[1]];
        let size = [
            (b.w - l.padding[0] - l.padding[2]).max(0.0),
            (b.h - l.padding[1] - l.padding[3]).max(0.0),
        ];
        for p in w.media_prims(n, inner, size, slot, clip) {
            out.push(p, Rect::from_xywh(p.a[0], p.a[1], p.a[2], p.a[3]));
        }
    }
    if own_box && let Some(strokes) = w.strokes.get(&n).cloned() {
        for s in strokes.iter() {
            let style = w.styles.gpu_style(lince_wire::Style {
                params: [s.width, 0.0],
                ..Default::default()
            });
            let (a, b) = (
                [pos[0] + s.a[0], pos[1] + s.a[1]],
                [pos[0] + s.b[0], pos[1] + s.b[1]],
            );
            let g = s.width * 0.5 + 1.0;
            let r = Rect::from_xywh(
                a[0].min(b[0]) - g,
                a[1].min(b[1]) - g,
                (a[0] - b[0]).abs() + 2.0 * g,
                (a[1] - b[1]).abs() + 2.0 * g,
            );
            out.push(
                Prim::line(
                    a,
                    b,
                    w.theme_of(w.rows.item[i]).colour(s.colour),
                    0,
                    style,
                    slot,
                    clip,
                ),
                r,
            );
        }
    }
    if own_box && w.pressed_button(n) {
        // Paint inside the button, behind the label. No change to its hit box,
        // border width or ordinary visual survives a release or cancellation.
        let scope = w.styles.scope_of(w.rows.item[i]);
        let tint = w.styles.intern_visual_in(scope, Visual {
            fill: crate::theme::faded(crate::theme::colour(crate::theme::slot::ACCENT), 72),
            radius: w.styles.v_src(base).radius,
            ..Visual::NONE
        });
        let (style, _) = w.styles.visual_gpu[tint.0 as usize];
        out.push(
            Prim::rect(Kind::Rect, [pos[0], pos[1], b.w, b.h], 0, 0, style, slot, clip),
            r,
        );
    }
    if own_box
        && let Some((item, _)) = w.focus.filter(|f| f.1 == n)
        && w.shows_ring_when_focused(n)
    {
        let g = w.ring_extent(n);
        let scope = w.styles.scope_of(item);
        let theme = w.styles.theme(scope);
        let radius = theme.length(v.radius);
        let behind = backdrop(w, w.rows.parent[i]);
        let ring = Visual {
            radius: if radius > 0.0 { radius + g } else { 0.0 },
            border_colour: theme.readable_on(
                w.focus_ring.border_colour,
                if behind == 0 { v.fill } else { behind },
            ),
            ..w.focus_ring
        };
        let id = w.styles.intern_visual_in(scope, ring);
        let (ring_style, _) = w.styles.visual_gpu[id.0 as usize];
        let rr = Rect::from_xywh(pos[0] - g, pos[1] - g, b.w + 2.0 * g, b.h + 2.0 * g);
        out.push(
            Prim::rect(
                Kind::Rect,
                [pos[0] - g, pos[1] - g, b.w + 2.0 * g, b.h + 2.0 * g],
                0,
                0,
                ring_style,
                slot,
                clip,
            ),
            rr,
        );
    }
    let l = w.layout_of(n);
    match w.rows.kind[i] {
        NodeKind::Text => {
            let Some(ts) = w.rows.text_style(n) else {
                return;
            };
            let mut st = *w.styles.t(ts);
            let scope = w.styles.scope_of(w.rows.item[i]);
            if crate::theme::is_reference(w.styles.t_src(ts).colour) {
                st.colour = w.styles.theme(scope).readable_on(st.colour, backdrop(w, n));
            }
            if let Some((p, r)) =
                crate::over_effect::scrim(w, n, [pos[0], pos[1], b.w, b.h], slot, clip)
            {
                out.push(p, r);
            }
            let inner_w = (laid.w - l.padding[0] - l.padding[2]).max(0.0);
            let tl = text_layout(w, n, inner_w);
            let o = [pos[0] + l.padding[0], pos[1] + l.padding[1]];
            if let Some(bytes) = w.rows.handlers.get(&n).and_then(|h| h.selected.clone())
                && let Some(data) = w.rows.text.get(&n)
                && data.text.get(bytes.clone()).is_some()
            {
                for [x, y, width, height] in w.text.selection_boxes(data, &st, bytes) {
                    let r = [o[0] + x, o[1] + y, width, height];
                    out.push(
                        Prim::rect(
                            Kind::Rect,
                            r,
                            w.styles.theme(scope).colour(SELECTION),
                            0,
                            StyleId(0),
                            slot,
                            clip,
                        ),
                        Rect::from_xywh(r[0], r[1], r[2], r[3]),
                    );
                }
            }
            let marks = w
                .line_marks
                .get(&n)
                .copied()
                .zip(w.rows.text.get(&n).and_then(|t| t.mono));
            let cw = if marks.is_some() {
                w.text.cell_width(st.face, st.size)
            } else {
                0.0
            };
            let line_h = tl
                .lines
                .first()
                .map_or(st.size * st.line_height, |l| l.height);
            if let Some((m, mono)) = marks
                && let Some((from, to)) = m.selection
            {
                let x0 = from.saturating_sub(mono.window.0) as f32 * cw;
                let x1 = if to == u32::MAX {
                    tl.width + cw
                } else {
                    to.saturating_sub(mono.window.0) as f32 * cw
                };
                if x1 > x0 {
                    let r = [o[0] + x0, o[1], x1 - x0, line_h];
                    out.push(
                        Prim::rect(
                            Kind::Rect,
                            r,
                            w.styles.theme(scope).colour(SELECTION),
                            0,
                            StyleId(0),
                            slot,
                            clip,
                        ),
                        Rect::from_xywh(r[0], r[1], r[2], r[3]),
                    );
                }
            }
            out.largest_font = out.largest_font.max(st.size);
            let mut inst = FontInsts::new(st.size);
            let mut runs = ColourRuns::new(&tl.colours, st.colour);
            let local = w.styles.theme(scope);
            for (k, g) in tl.glyphs.iter().enumerate() {
                let colour = local.colour(runs.at(k as u32));
                if colour == 0 {
                    continue;
                }
                let Some((gs, visible)) = w.text.glyph_slot(g.face, g.gid) else {
                    continue;
                };
                let fi = inst.of(&mut w.text, g.face);
                if !visible || fi == NONE {
                    continue;
                }
                let gp = [o[0] + g.x, snap(o[1] + g.y, out.snap)];
                out.push(
                    Prim::glyph(gp, gs, fi, colour, slot, clip),
                    Rect::from_xywh(gp[0], gp[1] - st.size, st.size, st.size * 1.3),
                );
                out.uses.push((fi, gs));
            }
            out.has_text |= !tl.glyphs.is_empty();
            if let Some((m, mono)) = marks
                && let Some(c) = m.caret
                && c >= mono.window.0
            {
                let r = [
                    o[0] + (c - mono.window.0) as f32 * cw - 0.75,
                    o[1],
                    1.5,
                    line_h,
                ];
                out.push(
                    Prim::rect(
                        Kind::Rect,
                        r,
                        w.styles.theme(scope).readable_on(CARET, backdrop(w, n)),
                        0,
                        StyleId(0),
                        slot,
                        clip,
                    ),
                    Rect::from_xywh(r[0], r[1], r[2], r[3]),
                );
            }
        }
        NodeKind::Editable => {
            // An unwrapped line may be wider than its field. Keep the caret in view without
            // moving the border or changing the layout. The inner clip must still inherit
            // the scroll viewport. Fitting lines need no extra clip or table entry.
            let line = {
                let World { fields, text, .. } = &mut *w;
                let Some(fs) = fields.get_mut(&n) else {
                    return;
                };
                fs.rows.is_none().then(|| {
                    let layout = fs.field.layout(text);
                    let width = (b.w - l.padding[0] - l.padding[2]).max(0.0);
                    let limit = (width - 1.5).max(0.0);
                    let mut reach = layout.width.max(layout.max_content);
                    fs.line_scroll = if fs.field.focused
                        && let Some(c) = fs.field.caret(text)
                    {
                        reach = reach.max(c[0]);
                        let last = (reach - limit).max(0.0);
                        fs.line_scroll.min(last).min(c[0]).max(c[0] - limit).max(0.0)
                    } else {
                        0.0
                    };
                    (layout, reach > limit)
                })
            };
            let clip = if matches!(line, Some((_, true))) {
                node_clip(w, n, pos, slot, w.rows.item[i], clip)
            } else {
                clip
            };
            let scope = w.styles.scope_of(w.rows.item[i]);
            let bg = backdrop(w, n);
            let theme = w.styles.theme(scope);
            let (selection, caret) = (theme.colour(SELECTION), theme.readable_on(CARET, bg));
            let World {
                fields,
                text,
                remote_cursors,
                styles,
                ..
            } = &mut *w;
            let Some(fs) = fields.get_mut(&n) else {
                return;
            };
            let o = [pos[0] + l.padding[0] - fs.line_scroll, pos[1] + l.padding[1]];
            let remote: &[crate::remote_cursors::RemoteCursor] = match fs.binding {
                crate::world::FieldBinding::Cell { record, field } => {
                    remote_cursors.of(record, field)
                }
                crate::world::FieldBinding::Local => &[],
            };
            if let Some(view) = &fs.rows {
                let (first, last) = view.range();
                if fs.field.focused && first <= last {
                    for s in fs.field.area_mut().selection_drawn(first, last) {
                        let r = [o[0] + s[0], o[1] + s[1], s[2] - s[0], s[3] - s[1]];
                        out.push(
                            Prim::rect(Kind::Rect, r, selection, 0, StyleId(0), slot, clip),
                            Rect::from_xywh(r[0], r[1], r[2], r[3]),
                        );
                    }
                }
                if !remote.is_empty() && first <= last {
                    for (s, colour) in
                        crate::remote_cursors::drawn(remote, fs.field.area_mut(), first, last)
                    {
                        let r = [o[0] + s[0], o[1] + s[1], s[2], s[3]];
                        out.push(
                            Prim::rect(
                                Kind::Rect,
                                r,
                                styles.theme(scope).colour(colour),
                                0,
                                StyleId(0),
                                slot,
                                clip,
                            ),
                            Rect::from_xywh(r[0], r[1], r[2], r[3]),
                        );
                    }
                }
                return;
            }
            let Some((tl, _)) = line else { return };
            let mut st = fs.field.style;
            st.colour = styles.theme(scope).readable_on(st.colour, bg);
            if fs.field.focused {
                for s in fs.field.selection(text) {
                    out.push(
                        Prim::rect(
                            Kind::Rect,
                            [o[0] + s[0], o[1] + s[1], s[2] - s[0], s[3] - s[1]],
                            selection,
                            0,
                            StyleId(0),
                            slot,
                            clip,
                        ),
                        Rect::from_xywh(o[0] + s[0], o[1] + s[1], s[2] - s[0], s[3] - s[1]),
                    );
                }
            }
            if !remote.is_empty() {
                let last = fs.field.area().para_count().saturating_sub(1);
                for (s, colour) in
                    crate::remote_cursors::drawn(remote, fs.field.area_mut(), 0, last)
                {
                    let r = [o[0] + s[0], o[1] + s[1], s[2], s[3]];
                    out.push(
                        Prim::rect(
                            Kind::Rect,
                            r,
                            styles.theme(scope).colour(colour),
                            0,
                            StyleId(0),
                            slot,
                            clip,
                        ),
                        Rect::from_xywh(r[0], r[1], r[2], r[3]),
                    );
                }
            }
            out.largest_font = out.largest_font.max(st.size);
            let mut inst = FontInsts::new(st.size);
            for g in &tl.glyphs {
                let Some((gs, visible)) = text.glyph_slot(g.face, g.gid) else {
                    continue;
                };
                let fi = inst.of(text, g.face);
                if !visible || fi == NONE {
                    continue;
                }
                let gp = [o[0] + g.x, snap(o[1] + g.y, out.snap)];
                out.prims
                    .push(Prim::glyph(gp, gs, fi, st.colour, slot, clip));
                out.bounds = out.bounds.union(&Rect::from_xywh(
                    gp[0],
                    gp[1] - st.size,
                    st.size,
                    st.size * 1.3,
                ));
                out.uses.push((fi, gs));
            }
            out.has_text |= !tl.glyphs.is_empty();
            for r in fs.field.preedit(text) {
                let u = [o[0] + r[0], o[1] + r[3] - 1.5, r[2] - r[0], 1.5];
                out.prims.push(Prim::rect(
                    Kind::Rect,
                    u,
                    st.colour,
                    0,
                    StyleId(0),
                    slot,
                    clip,
                ));
                out.bounds = out.bounds.union(&Rect::from_xywh(u[0], u[1], u[2], u[3]));
            }
            if fs.field.focused
                && let Some(c) = fs.field.caret(text)
            {
                let cr = [
                    o[0] + c[0],
                    o[1] + c[1],
                    (c[2] - c[0]).max(1.5),
                    c[3] - c[1],
                ];
                out.prims
                    .push(Prim::rect(Kind::Rect, cr, caret, 0, StyleId(0), slot, clip));
                out.bounds = out
                    .bounds
                    .union(&Rect::from_xywh(cr[0], cr[1], cr[2], cr[3]));
            }
        }
        NodeKind::Para => {
            let field = w.rows.parent[i];
            let bg = backdrop(w, field);
            let scope = w.styles.scope_of(w.rows.item[i]);
            let World {
                fields,
                text,
                styles,
                ..
            } = &mut *w;
            let Some(fs) = fields.get_mut(&field) else {
                return;
            };
            let Some(k) = fs.rows.as_ref().and_then(|v| v.para_of(n)) else {
                return;
            };
            let mut st = fs.field.style;
            st.colour = styles.theme(scope).readable_on(st.colour, bg);
            let a = fs.field.area();
            if !a.laid(k) {
                return;
            }
            let mut glyphs: smallvec::SmallVec<[(lince_wire::FaceId, u16, f32, f32); 96]> =
                smallvec::SmallVec::new();
            a.glyphs(text, k, |face, gid, x, y| glyphs.push((face, gid, x, y)));
            out.largest_font = out.largest_font.max(st.size);
            let mut inst = FontInsts::new(st.size);
            for &(face, gid, x, y) in &glyphs {
                let Some((gs, visible)) = text.glyph_slot(face, gid) else {
                    continue;
                };
                let fi = inst.of(text, face);
                if !visible || fi == NONE {
                    continue;
                }
                let gp = [pos[0] + x, pos[1] + y];
                out.prims
                    .push(Prim::glyph(gp, gs, fi, st.colour, slot, clip));
                out.bounds = out.bounds.union(&Rect::from_xywh(
                    gp[0],
                    gp[1] - st.size,
                    st.size,
                    st.size * 1.3,
                ));
                out.uses.push((fi, gs));
            }
            out.has_text |= !glyphs.is_empty();
            let mut under: Vec<[f32; 4]> = Vec::new();
            a.preedit_in_para(k, &mut under);
            for r in under {
                let u = [pos[0] + r[0], pos[1] + r[3] - 1.5, r[2] - r[0], 1.5];
                out.prims.push(Prim::rect(
                    Kind::Rect,
                    u,
                    st.colour,
                    0,
                    StyleId(0),
                    slot,
                    clip,
                ));
                out.bounds = out.bounds.union(&Rect::from_xywh(u[0], u[1], u[2], u[3]));
            }
        }
        _ => {}
    }
}

/// The clip slot a node with `overflow: Clip` applies to its descendants (its box, in its owner's
/// space, cut by `parent`, the clip around the node), made or moved as needed; a new clip around
/// it only re-parents the record.
fn node_clip(
    w: &mut World,
    n: NodeIdx,
    pos: [f32; 2],
    slot: u32,
    item: ItemId,
    parent: u32,
) -> u32 {
    let b = w.rows.lbox[n as usize];
    let (pos, bw, bh) = snap_box(pos, b.w, b.h, snap_of(w, item));
    let rect = [pos[0], pos[1], bw, bh];
    match w.enc.clips.get(&n).copied() {
        Some(c) if c.rect == rect && c.node == slot && c.parent == parent => c.slot,
        old => {
            let same = old.filter(|c| c.rect == rect && c.node == slot);
            let s = same.map_or_else(|| w.enc.alloc_clip(), |c| c.slot);
            let radius = w.styles.v(w.rows.vstyle[n as usize]).radius;
            if let Some(it) = w.items.get_mut(&item) {
                if let Some(o) = old.filter(|_| same.is_none()) {
                    it.props.push(PropPatch::RemoveClip { slot: o.slot });
                }
                it.props.push(PropPatch::AddClip {
                    slot: s,
                    node: slot,
                    rect,
                    radii: [radius; 4],
                    parent,
                });
                w.items_dirty.insert(item);
            }
            w.enc.clips.insert(
                n,
                ClipRec {
                    slot: s,
                    node: slot,
                    rect,
                    parent,
                },
            );
            s
        }
    }
}

/// Encodes one chunk owner: its own box (unless it is a scroll container, whose box belongs to
/// the chunk around it) and its descendants, stopping at nested owners.
fn encode_owner(w: &mut World, owner: NodeIdx) -> Emit {
    let item = w.rows.item[owner as usize];
    let mut out = Emit {
        prims: std::mem::take(&mut w.enc.scratch),
        uses: std::mem::take(&mut w.enc.uses),
        uses_unique: false,
        bounds: Rect::EMPTY,
        has_text: false,
        largest_font: 0.0,
        no_images: false,
        snap: snap_of(w, item),
    };
    out.prims.clear();
    out.uses.clear();
    let slot = w.rows.inner[owner as usize];
    let scroll = matches!(
        w.rows.kind[owner as usize],
        NodeKind::Scroll | NodeKind::List
    );
    let base_clip = w.owners.get(&owner).map_or(0, |o| o.clip);
    if let Some(&row) = w.term_rows.get(&owner) {
        let r = crate::term::emit_row(w, row, slot, base_clip, &mut out.prims, &mut out.uses);
        out.bounds = r.bounds;
        out.has_text = r.glyphs;
        if let Some(h) = r.relist {
            w.paint_dirty.insert(h);
        }
        out.uses_unique = true;
        out.no_images = true;
        w.stats.chunks_encoded += 1;
        w.stats.prims_encoded += out.prims.len() as u64;
        return out;
    }
    if !scroll {
        emit_node(w, owner, [0.0, 0.0], slot, base_clip, true, &mut out);
    }
    let own_clip =
        if !scroll && w.styles.l(w.rows.lstyle[owner as usize]).overflow[0] == Overflow::Clip {
            node_clip(w, owner, [0.0, 0.0], slot, item, base_clip)
        } else {
            base_clip
        };
    let mut stack: Vec<(NodeIdx, [f32; 2], u32)> = Vec::with_capacity(32);
    let at = stack.len();
    stack.extend(w.rows.children(owner).map(|c| {
        let b = w.rows.lbox[c as usize];
        (c, [b.x, b.y], own_clip)
    }));
    stack[at..].reverse();
    while let Some((n, pos, clip)) = stack.pop() {
        let nested = w.owners.contains_key(&n);
        let is_scroll = matches!(w.rows.kind[n as usize], NodeKind::Scroll | NodeKind::List);
        if nested && !is_scroll {
            continue;
        }
        emit_node(w, n, pos, slot, clip, true, &mut out);
        if is_scroll {
            continue;
        }
        let clip = if w.styles.l(w.rows.lstyle[n as usize]).overflow[0] == Overflow::Clip {
            node_clip(w, n, pos, slot, item, clip)
        } else {
            clip
        };
        let at = stack.len();
        stack.extend(w.rows.children(n).map(|c| {
            let b = w.rows.lbox[c as usize];
            (c, [pos[0] + b.x, pos[1] + b.y], clip)
        }));
        stack[at..].reverse();
    }
    w.stats.chunks_encoded += 1;
    w.stats.prims_encoded += out.prims.len() as u64;
    out
}

/// Owners of an item in paint order: an owner's chunk comes before those nested in it.
fn owner_order(w: &World, root: NodeIdx) -> Vec<NodeIdx> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if w.owners.contains_key(&n) {
            out.push(n);
        }
        let at = stack.len();
        stack.extend(w.rows.children(n));
        stack[at..].reverse();
    }
    out
}

/// Inner-node props of an owner that is new or moved: its parent slot, its translation, and for
/// a scroll container its Stage-owned scroll node and viewport clip.
fn owner_props(w: &mut World, owner: NodeIdx, item: ItemId, props: &mut Vec<PropPatch>) {
    let root = w.items.get(&item).map_or(NIL, |i| i.root);
    let space = if owner == root {
        NIL
    } else {
        w.space_of(owner)
    };
    let parent_slot = if space == NIL {
        NONE
    } else {
        w.rows.inner[space as usize]
    };
    let pos = if space == NIL {
        [0.0, 0.0]
    } else {
        w.pos_in(owner, space)
    };
    let b = w.rows.lbox[owner as usize];
    let exact = pos;
    let moving = w
        .owners
        .get(&owner)
        .is_some_and(|o| o.spin.is_some() || o.ease.is_some());
    let (pos, bw, bh) = if moving {
        (pos, b.w, b.h)
    } else {
        snap_box(pos, b.w, b.h, snap_of(w, item))
    };
    let b = crate::rows::LayoutBox { w: bw, h: bh, ..b };
    let scroll = matches!(
        w.rows.kind[owner as usize],
        NodeKind::Scroll | NodeKind::List
    );
    let Some(o) = w.owners.get(&owner).cloned() else {
        return;
    };
    let xf = [1.0, 0.0, 0.0, 1.0, pos[0], pos[1]];
    let mut o2: Owner = o.clone();
    let moved = o.xf != pos || o.parent_slot != parent_slot;
    if !o.added {
        props.push(PropPatch::Add {
            slot: o.slot,
            parent: parent_slot,
            xf,
            flags: 0,
            opacity: 1.0,
        });
        o2.added = true;
    } else if moved && o.spin.is_none() {
        props.push(PropPatch::SetLocal { slot: o.slot, xf });
    }
    match o.spin {
        Some(s) if !o.added || moved || o.spin_sent != Some(s) => {
            props.push(PropPatch::Spin {
                slot: o.slot,
                xf,
                pivot: [exact[0] + s.pivot[0], exact[1] + s.pivot[1]],
                rate: s.rate,
                epoch: s.epoch,
                radius: s.radius,
                step_px: s.step_px,
                upright: s.upright,
            });
            o2.spin_sent = Some(s);
        }
        None if o.spin_sent.is_some() => {
            if !moved {
                props.push(PropPatch::SetLocal { slot: o.slot, xf });
            }
            o2.spin_sent = None;
        }
        _ => {}
    }
    match o.ease.filter(|_| o.spin.is_none()) {
        Some(e) if !o.added || moved || o.ease_sent != Some(e) => {
            let at = |a: [f32; 6]| [a[0], a[1], a[2], a[3], a[4] + pos[0], a[5] + pos[1]];
            props.push(PropPatch::Ease {
                slot: o.slot,
                from: at(e.from),
                to: at(e.to),
                opacity: e.opacity,
                omega: e.omega,
                epoch: e.epoch,
                reach: e.reach,
            });
            o2.ease_sent = Some(e);
        }
        None if o.ease_sent.is_some() => {
            if o.spin.is_none() {
                props.push(PropPatch::SetLocal { slot: o.slot, xf });
            }
            props.push(PropPatch::SetOpacity {
                slot: o.slot,
                opacity: 1.0,
            });
            o2.ease_sent = None;
        }
        _ => {}
    }
    o2.xf = pos;
    o2.parent_slot = parent_slot;
    if scroll {
        let viewport = [pos[0], pos[1], b.w, b.h];
        let content = match o.scroll {
            Some((_, c)) if !w.lists.contains_key(&owner) && !w.scroll_extents.remove(&owner) => c,
            _ => crate::list::content_size(w, owner),
        };
        if o.scroll != Some((viewport, content)) {
            props.push(PropPatch::Scroll {
                slot: o.slot,
                viewport,
                content,
            });
            o2.scroll = Some((viewport, content));
        }
        if o.clip == 0 || o.clip_rect != viewport {
            if o.clip != 0 {
                props.push(PropPatch::RemoveClip { slot: o.clip });
            }
            let c = w.enc.alloc_clip();
            props.push(PropPatch::AddClip {
                slot: c,
                node: if parent_slot == NONE { 0 } else { parent_slot },
                rect: viewport,
                radii: [0.0; 4],
                parent: o.clip_parent,
            });
            o2.clip = c;
            o2.clip_rect = viewport;
            w.paint_dirty.insert(owner);
            for c in crate::list::row_roots(w, owner) {
                w.paint_dirty.insert(c);
            }
        }
    }
    w.owners.insert(owner, o2);
}

/// The clip a nested owner inherits: the nearest one above it, a scroll container's viewport or
/// a box that clips what it holds (`overflow: Clip`, its clip made when its owner's chunk was
/// encoded, before this one's).
fn inherited_clip(w: &World, owner: NodeIdx) -> u32 {
    let mut n = w.rows.parent[owner as usize];
    while n != NIL {
        if matches!(w.rows.kind[n as usize], NodeKind::Scroll | NodeKind::List) {
            if let Some(o) = w.owners.get(&n) {
                return o.clip;
            }
        } else if let Some(c) = w.enc.clips.get(&n)
            && w.styles.l(w.rows.lstyle[n as usize]).overflow[0] == Overflow::Clip
        {
            return c.slot;
        }
        n = w.rows.parent[n as usize];
    }
    0
}

/// Builds the hit map of an item (`02e` §10.1): one region per node with handlers, in paint
/// order, in the space of its owner's inner node, with the node's binding generation.
fn hit_map(w: &World, item: ItemId, root: NodeIdx) -> HitMap {
    let mut regions: Vec<HitRegion> = Vec::new();
    let mut values: Vec<lince_wire::ValueTrack> = Vec::new();
    let b = w.rows.lbox[root as usize];
    let body = |rect: [f32; 4]| HitRegion {
        rect,
        node: 0,
        clip: 0,
        target: NodeRef(root),
        bind_gen: w.rows.ver[root as usize],
        parent: NO_PARENT,
        shape: HitShape::Rect,
        cursor: CursorShape::Default,
        flags: hit_flags::DRAG,
    };
    match w
        .items
        .get(&item)
        .map_or(crate::world::BodyHit::Whole, |i| i.body)
    {
        crate::world::BodyHit::Whole => regions.push(body([0.0, 0.0, b.w, b.h])),
        crate::world::BodyHit::Band(t) => {
            let t = t.min(b.w * 0.5).min(b.h * 0.5);
            for r in [
                [0.0, 0.0, b.w, t],
                [0.0, b.h - t, b.w, t],
                [0.0, t, t, b.h - 2.0 * t],
                [b.w - t, t, t, b.h - 2.0 * t],
            ] {
                regions.push(body(r));
            }
        }
        crate::world::BodyHit::None => {}
    }
    let mut stack = vec![(root, NO_PARENT, false)];
    while let Some((n, parent, inherited_menu)) = stack.pop() {
        let context = w.rows.handlers.get(&n).is_some_and(|h| h.context.is_some())
            || (inherited_menu && w.rows.kind[n as usize] != NodeKind::Editable);
        if n == root && !w.rows.handlers.get(&n).is_some_and(takes_pointer) {
            let kids: Vec<NodeIdx> = w.rows.children(n).collect();
            for c in kids.into_iter().rev() {
                stack.push((c, parent, context));
            }
            continue;
        }
        let i = n as usize;
        let mut child_parent = parent;
        let kind = w.rows.kind[i];
        let owner = w.rows.boundary[i];
        let space = if n == root { root } else { w.space_of(n) };
        let node_slot = if n == root || space == root {
            0
        } else {
            w.rows.inner[space as usize]
        };
        let pos = if n == root {
            [0.0, 0.0]
        } else {
            w.pos_in(n, space)
        };
        let b = w.rows.lbox[i];
        let clip = if owner == root {
            0
        } else {
            w.owners.get(&owner).map_or(0, |o| o.clip)
        };
        if matches!(kind, NodeKind::Scroll | NodeKind::List) {
            let idx = regions.len().min(u16::MAX as usize - 1) as u16;
            if w.scroll_groups.follows(n) {
            } else if w.scroll_groups.group_of(n).is_some() {
                regions.push(HitRegion {
                    rect: [pos[0], pos[1], b.w, b.h],
                    node: node_slot,
                    clip,
                    target: NodeRef(n),
                    bind_gen: w.rows.ver[i],
                    parent,
                    shape: HitShape::Rect,
                    cursor: CursorShape::Default,
                    flags: hit_flags::WHEEL,
                });
            } else {
                regions.push(HitRegion {
                    rect: [pos[0], pos[1], b.w, b.h],
                    node: w.rows.inner[i],
                    clip,
                    target: NodeRef(n),
                    bind_gen: w.rows.ver[i],
                    parent,
                    shape: HitShape::Rect,
                    cursor: CursorShape::Default,
                    flags: hit_flags::SCROLL_Y | hit_flags::CLIPPED_SCROLL,
                });
            }
            if !w.scroll_groups.follows(n) {
                child_parent = idx;
            }
        }
        if let Some(h) = w.rows.handlers.get(&n) {
            let mut flags = if context { hit_flags::CONTEXT } else { 0 };
            if h.click.is_some() || h.press.is_some() || h.held.is_some() {
                flags |= hit_flags::CLICK;
            }
            if h.focusable {
                flags |= hit_flags::FOCUSABLE;
            } else if h.keep_focus && kind != NodeKind::Editable {
                flags |= hit_flags::KEEP_FOCUS;
            }
            if h.drag || h.drag_out.is_some() || h.preview_drag.is_some() || h.held.is_some() {
                flags |= hit_flags::DRAG;
            }
            if h.edit_body {
                flags |= hit_flags::EDIT_BODY;
            }
            if h.pick && w.files.is_open_picker(item) {
                flags |= hit_flags::PICK;
            }
            if h.keep_selection {
                flags |= hit_flags::KEEP_SELECTION;
            }
            if h.navigates {
                flags |= hit_flags::NAVIGATE;
            }
            if h.wheel.is_some() {
                flags |= hit_flags::WHEEL;
            }
            if h.tooltip.is_some() {
                flags |= hit_flags::TOOLTIP;
            }
            if h.hover.is_some() {
                flags |= hit_flags::HOVER;
            }
            if let Some((spec, _)) = &h.value {
                flags |= hit_flags::VALUE;
                values.push(value_track(w, n, spec));
            }
            if kind == NodeKind::Editable {
                flags |= hit_flags::TEXT;
            }
            let radius = w.styles.v(w.rows.vstyle[i]).radius;
            let shape = if radius > 0.0 {
                HitShape::RRect(radius)
            } else {
                HitShape::Rect
            };
            regions.push(HitRegion {
                rect: [pos[0], pos[1], b.w, b.h],
                node: node_slot,
                clip,
                target: NodeRef(n),
                bind_gen: w.rows.ver[i],
                parent,
                shape,
                cursor: h.cursor,
                flags,
            });
        }
        let kids: Vec<NodeIdx> = w.rows.children(n).collect();
        for c in kids.into_iter().rev() {
            stack.push((c, child_parent, context));
        }
    }
    if !values.is_empty() {
        return HitMap::with_values(regions, values);
    }
    HitMap::new(regions)
}

/// Whether a node's handlers make its region take the pointer (a root with key handlers only
/// keeps the body's region, C-42).
fn takes_pointer(h: &crate::rows::Handlers) -> bool {
    h.context.is_some()
        || h.click.is_some()
        || h.press.is_some()
        || h.focusable
        || h.drag
        || h.wheel.is_some()
        || h.tooltip.is_some()
        || h.value.is_some()
        || h.edit_body
        || h.pick
        || h.drag_out.is_some()
}

/// The colour word of a picker prim (Stage 198a621a): opaque alpha in bits 24–31 and, for the
/// saturation–value square, the hue in turns × 65535 in bits 0–15.
fn picker_word(hue_degrees: Option<f32>) -> u32 {
    let turns = hue_degrees.map_or(0.0, |h| h.rem_euclid(360.0) / 360.0);
    0xFF00_0000 | ((turns * 65535.0).round() as u32 & 0xFFFF)
}

/// A chunk's flags: text, and images, which the Stage indexes to damage the chunks that show a
/// slot when its texture lands, is replaced or is dropped.
fn flags_of(prims: &[Prim], has_text: bool) -> u32 {
    let mut f = if has_text { chunk_flags::HAS_TEXT } else { 0 };
    if prims.iter().any(|p| p.kind_bits() == Kind::Image as u32) {
        f |= chunk_flags::HAS_IMAGE;
    }
    f
}

/// The summary frame's border and corner radius: the old canvas item's frame ("Sand border
/// thickness", "Sand roundness"), as the item's theme gives them.
const SUMMARY_BORDER: f32 = crate::theme::length(crate::theme::slot::BORDER_WIDTH);
const SUMMARY_RADIUS: f32 = crate::theme::length(crate::theme::slot::ROUNDNESS);
/// The band behind a picture card's summary title: its height on the screen (the title's line
/// and padding, in logical px), and its colour: the Sand background, two thirds opaque.
const SUMMARY_BAND_H: f32 = 17.0;
const SUMMARY_BAND: u32 = crate::theme::faded(
    crate::theme::colour(crate::theme::slot::SAND_BACKGROUND),
    170,
);
/// A summary card's frame, border and title: the old canvas item's ("Sand background", "Sand
/// border", "Sand text").
const SUMMARY_FILL: u32 = crate::theme::colour(crate::theme::slot::SAND_BACKGROUND);
const SUMMARY_EDGE: u32 = crate::theme::colour(crate::theme::slot::SAND_BORDER);
const SUMMARY_INK: u32 = crate::theme::colour(crate::theme::slot::SAND_INK);

/// Summary chunk of an item (`04c` C3): one frame `Rect` under the item's identity node and the
/// title as glyph prims under a `SCREEN_SIZED` node, clipped by the box. A picture card's summary
/// shows its picture inside the frame (C-107) — its Live version while one is at hand, else its
/// thumbnail, over its average colour until either has come — with a band of constant height on
/// the screen behind the title, so the title reads on any picture; its clip is then rounded as
/// the frame is.
fn encode_summary(w: &mut World, item: ItemId, up: &mut ItemUpdate) {
    let Some(it) = w.items.get(&item) else {
        return;
    };
    let (title, size, clip_for) = (it.title.clone(), it.size, it.summary_clip);
    let pic = w.images.summaries.get(&item).and_then(|&(k, fit)| {
        w.images
            .entries
            .get(&k)
            .map(|e| (e.slot.or(e.thumb.map(|t| t.0)), e.average, e.natural, fit))
    });
    let props_before = up.props.len();
    let first = it.summary_slots.is_none();
    let (id_slot, label_slot, old_clip) = match it.summary_slots {
        Some(s) => s,
        None => (w.enc.alloc_inner(), w.enc.alloc_inner(), NONE),
    };
    if first {
        up.props.push(PropPatch::Add {
            slot: id_slot,
            parent: NONE,
            xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            flags: 0,
            opacity: 1.0,
        });
        up.props.push(PropPatch::Add {
            slot: label_slot,
            parent: NONE,
            xf: [1.0, 0.0, 0.0, 1.0, 4.0, 2.0],
            flags: inner_flags::SCREEN_SIZED,
            opacity: 1.0,
        });
    }
    let rounded = pic.is_some();
    let clip = if clip_for == Some((size, rounded)) && old_clip != NONE {
        old_clip
    } else {
        let c = w.enc.alloc_clip();
        let radius = w
            .styles
            .theme(w.styles.scope_of(item))
            .length(SUMMARY_RADIUS);
        let radii = if rounded { [radius; 4] } else { [0.0; 4] };
        up.props.push(PropPatch::AddClip {
            slot: c,
            node: id_slot,
            rect: [0.0, 0.0, size[0], size[1]],
            radii,
            parent: 0,
        });
        if old_clip != NONE {
            up.props.push(PropPatch::RemoveClip { slot: old_clip });
        }
        c
    };
    let scope = w.styles.scope_of(item);
    let st = crate::style::TextStyle {
        face: 0,
        size: 11.0,
        line_height: 1.2,
        colour: w.styles.theme(scope).colour(SUMMARY_INK),
    };
    let frame = w.styles.intern_visual_in(
        scope,
        crate::style::Visual {
            fill: SUMMARY_FILL,
            border_colour: SUMMARY_EDGE,
            border: SUMMARY_BORDER,
            radius: SUMMARY_RADIUS,
            shadow: None,
        },
    );
    let (frame_style, _) = w.styles.visual_gpu[frame.0 as usize];
    let layout = w.text.label(&title, &st, f32::INFINITY);
    let mut inst = FontInsts::new(st.size);
    let mut prims = vec![Prim::rect(
        Kind::Rect,
        [0.0, 0.0, size[0], size[1]],
        w.styles.v(frame).fill,
        0,
        frame_style,
        id_slot,
        0,
    )];
    if let Some((slot, average, natural, fit)) = pic {
        let b = SUMMARY_BORDER;
        let inner = [
            b,
            b,
            (size[0] - 2.0 * b).max(1.0),
            (size[1] - 2.0 * b).max(1.0),
        ];
        let rect = match (fit, natural) {
            (crate::image::ImageFit::Contain, Some(nat)) => {
                let k = (inner[2] / nat[0].max(1) as f32).min(inner[3] / nat[1].max(1) as f32);
                let (pw, ph) = (nat[0] as f32 * k, nat[1] as f32 * k);
                [
                    inner[0] + (inner[2] - pw) * 0.5,
                    inner[1] + (inner[3] - ph) * 0.5,
                    pw,
                    ph,
                ]
            }
            _ => inner,
        };
        if average >> 24 != 0 {
            prims.push(Prim::rect(
                Kind::Rect,
                rect,
                average,
                0,
                lince_wire::StyleId(0),
                id_slot,
                clip,
            ));
        }
        if let Some(slot) = slot {
            prims.push(Prim::surface(
                Kind::Image,
                rect,
                slot,
                0xFFFF_FFFF,
                0,
                id_slot,
                clip,
            ));
        }
        prims.push(Prim::rect(
            Kind::Rect,
            [-4.0, -2.0, 1.0e5, SUMMARY_BAND_H],
            w.styles.theme(scope).colour(SUMMARY_BAND),
            0,
            lince_wire::StyleId(0),
            label_slot,
            clip,
        ));
    }
    let mut uses = Vec::new();
    for g in &layout.glyphs {
        if let Some((gs, true)) = w.text.glyph_slot(g.face, g.gid) {
            let fi = inst.of(&mut w.text, g.face);
            if fi == NONE {
                continue;
            }
            prims.push(Prim::glyph([g.x, g.y], gs, fi, st.colour, label_slot, clip));
            uses.push((fi, gs));
        }
    }
    let World { enc, shell, .. } = &mut *w;
    let Some(range) = enc.write(shell, &prims) else {
        // No summary changed, so its old clip must stay live. Return
        // only slots that have never reached the Stage.
        up.props.truncate(props_before);
        if first {
            enc.unused_inner(id_slot);
            enc.unused_inner(label_slot);
        }
        if clip != old_clip {
            enc.free_clip(clip);
        }
        if enc.block_requested && prims.len() <= BLOCK_PRIMS as usize {
            enc.waiting_summaries.insert(item);
        }
        return;
    };
    enc.waiting_summaries.remove(&item);
    let gu = glyph_uses(&mut uses);
    up.chunks.push(ChunkPatch::Summary {
        range,
        bounds: Rect::from_xywh(0.0, 0.0, size[0], size[1]),
        flags: flags_of(&prims, gu.is_some()),
        glyph_uses: gu,
    });
    if let Some(it) = w.items.get_mut(&item) {
        it.summary = Some(range);
        it.summary_slots = Some((id_slot, label_slot, clip));
        it.summary_clip = Some((size, rounded));
        it.summary_dirty = false;
    }
}

/// A value control's track: the thumb travels the control's padding box; its translations at
/// fraction 0 and 1 are in the thumb's parent's space, as its transform node holds them.
fn value_track(w: &World, n: NodeIdx, spec: &crate::rows::ValueSpec) -> lince_wire::ValueTrack {
    let mut t = lince_wire::ValueTrack {
        target: NodeRef(n),
        axes: spec.axes,
        thumb: 0,
        at0: [0.0; 2],
        at1: [0.0; 2],
        steps: spec.steps,
    };
    if let Some(th) = spec
        .thumb
        .filter(|th| w.rows.is_live(*th) && w.owners.contains_key(th))
    {
        let space = w.space_of(th);
        let track = w.pos_in(n, space);
        let l = w.layout_of(n);
        let (b, tb) = (w.rows.lbox[n as usize], w.rows.lbox[th as usize]);
        let now = w.pos_in(th, space);
        t.thumb = w.rows.inner[th as usize];
        for k in 0..2 {
            let start = track[k] + l.padding[k];
            let len = if k == 0 {
                b.w - l.padding[0] - l.padding[2] - tb.w
            } else {
                b.h - l.padding[1] - l.padding[3] - tb.h
            };
            if spec.axes[k] {
                t.at0[k] = start;
                t.at1[k] = start + len.max(0.0);
            } else {
                t.at0[k] = now[k];
                t.at1[k] = now[k];
            }
        }
    }
    t
}

/// The font instance of each glyph's own face at one size: a fallback face (CJK in a Latin
/// label) has its own units per em, which the instance carries. Remembers the last face, so a
/// run of glyphs of one face costs one lookup.
pub(crate) struct FontInsts {
    size: f32,
    last: Option<(lince_wire::FaceId, u32)>,
}

impl FontInsts {
    pub(crate) fn new(size: f32) -> FontInsts {
        FontInsts { size, last: None }
    }

    pub(crate) fn of(&mut self, text: &mut crate::text::TextSys, face: lince_wire::FaceId) -> u32 {
        match self.last {
            Some((f, fi)) if f == face => fi,
            _ => {
                let fi = text.font_inst(face, self.size);
                self.last = Some((face, fi));
                fi
            }
        }
    }
}

/// Walks a layout's colour runs alongside its glyphs (in order): the colour of glyph `k`.
pub(crate) struct ColourRuns<'a> {
    runs: &'a [(u32, u32, u32)],
    at: usize,
    base: u32,
}

impl<'a> ColourRuns<'a> {
    pub(crate) fn new(runs: &'a [(u32, u32, u32)], base: u32) -> ColourRuns<'a> {
        ColourRuns { runs, at: 0, base }
    }

    pub(crate) fn at(&mut self, k: u32) -> u32 {
        while self.at < self.runs.len() && self.runs[self.at].1 <= k {
            self.at += 1;
        }
        match self.runs.get(self.at) {
            Some(&(first, _, c)) if first <= k => c,
            _ => self.base,
        }
    }
}

/// Publishes everything that changed into `txn`: per item, chunk swaps, props, the hit map, the
/// size serial and the natural size (`05e` §1 steps 6–7).
pub fn publish(w: &mut World, txn: &mut Txn) {
    txn.items.append(&mut w.gone);
    let mut items: Vec<ItemId> = Vec::new();
    let add = |items: &mut Vec<ItemId>, i: ItemId| items.push(i);
    for &o in &w.paint_dirty {
        if w.rows.is_live(o) {
            add(&mut items, w.rows.item[o as usize]);
        }
    }
    for &o in &w.moved_owners {
        if w.rows.is_live(o) {
            add(&mut items, w.rows.item[o as usize]);
        }
    }
    for &i in &w.hit_dirty {
        add(&mut items, i);
    }
    let marked: Vec<ItemId> = w.items_dirty.drain().collect();
    for i in marked {
        if w.items
            .get(&i)
            .is_some_and(|it| it.serial_dirty || !it.props.is_empty() || it.summary_dirty)
        {
            add(&mut items, i);
        }
    }
    items.sort_unstable();
    items.dedup();
    for item in items {
        let mut up = ItemUpdate {
            item,
            ..Default::default()
        };
        publish_item(w, item, &mut up);
        let empty = up.chunks.is_empty()
            && up.props.is_empty()
            && up.hit.is_none()
            && up.natural.is_none()
            && up.opaque.is_none();
        if let Some(it) = w.items.get_mut(&item)
            && it.natural != it.natural_sent
        {
            up.natural = it.natural;
            it.natural_sent = it.natural;
        }
        let empty = empty && up.natural.is_none();
        if !empty || w.items.get(&item).is_some_and(|i| i.serial_dirty) {
            if let Some(it) = w.items.get_mut(&item) {
                up.size_serial = it.size_serial;
                it.serial_dirty = false;
            }
            txn.items.push(up);
        }
    }
    w.paint_dirty.clear();
    w.moved_owners.clear();
    w.hit_dirty.clear();
}

/// Compute this once from Content's immutable primitives. The Stage can then
/// recheck the moving node and its viewport without reading the GPU arena.
/// Text layout boxes are estimates. Include the outlines above and below
/// every actual pen, even for fallback faces and combining marks.
fn chunk_band(slot: u32, range: ArenaRange, prims: &[Prim], reach: f32) -> Option<ChunkBand> {
    let first = prims.first()?;
    if first.clip == 0 || prims.len() < 16 {
        return None;
    }
    let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in prims {
        if p.clip != first.clip || p.node != first.node || p.flags() != 0 {
            return None;
        }
        let y = p.a[1];
        let (lo, hi) = if p.kind_bits() == Kind::Glyph as u32 && reach > 0.0 {
            (y - reach, y + reach)
        } else if p.kind_bits() == Kind::Rect as u32 && p.a[3] >= 0.0 {
            (y, y + p.a[3])
        } else {
            return None;
        };
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        top = top.min(lo);
        bottom = bottom.max(hi);
    }
    Some(ChunkBand {
        slot,
        range,
        node: first.node,
        clip: first.clip,
        top,
        bottom,
    })
}

fn publish_item(w: &mut World, item: ItemId, up: &mut ItemUpdate) {
    let Some(it) = w.items.get_mut(&item) else {
        return;
    };
    up.props.append(&mut it.props);
    let root = it.root;
    let wants_summary = it.summary_dirty
        || (it.summary.is_none() && it.demand >= lince_wire::Lod::Summary && it.size[0] > 0.0);
    if wants_summary {
        encode_summary(w, item, up);
    }
    let Some(it) = w.items.get(&item) else {
        return;
    };
    let old_order = it.chunks.clone();
    if root == NIL {
        for slot in (0..old_order.len()).rev() {
            up.chunks.push(ChunkPatch::Remove { slot: slot as u32 });
        }
        if !old_order.is_empty() {
            up.hit = Some(Arc::new(HitMap::empty()));
        }
        if let Some(it) = w.items.get_mut(&item) {
            it.chunks.clear();
        }
        return;
    }
    let order = owner_order(w, root);
    for &o in &order {
        let o_rec = w.owners.get(&o).cloned().unwrap_or_default();
        let scroll = matches!(w.rows.kind[o as usize], NodeKind::Scroll | NodeKind::List);
        if !o_rec.added || w.moved_owners.contains(&o) || scroll {
            owner_props(w, o, item, &mut up.props);
        }
        if scroll {
            let slot = w.rows.inner[o as usize];
            crate::list::take_scroll_props(w, o, slot, &mut up.props);
        }
    }
    let same = order == old_order;
    let (new_set, old_set): (
        rustc_hash::FxHashSet<NodeIdx>,
        rustc_hash::FxHashSet<NodeIdx>,
    ) = if same {
        Default::default()
    } else {
        (
            order.iter().copied().collect(),
            old_order.iter().copied().collect(),
        )
    };
    let reordered = !same && {
        let kept: Vec<NodeIdx> = old_order
            .iter()
            .copied()
            .filter(|o| new_set.contains(o))
            .collect();
        let new_kept: Vec<NodeIdx> = order
            .iter()
            .copied()
            .filter(|o| old_set.contains(o))
            .collect();
        kept != new_kept
    };
    let mut chunks = Vec::new();
    if reordered {
        for slot in (0..old_order.len()).rev() {
            chunks.push(ChunkPatch::Remove { slot: slot as u32 });
        }
    } else if !same {
        for (slot, o) in old_order.iter().enumerate().rev() {
            if !new_set.contains(o) {
                chunks.push(ChunkPatch::Remove { slot: slot as u32 });
            }
        }
    }
    let mut replaces = Vec::new();
    for (at, &o) in order.iter().enumerate() {
        if !matches!(w.rows.kind[o as usize], NodeKind::Scroll | NodeKind::List) {
            let c = inherited_clip(w, o);
            if let Some(rec) = w.owners.get_mut(&o)
                && rec.clip != c
            {
                rec.clip = c;
                w.paint_dirty.insert(o);
                w.hit_dirty.insert(item);
            }
        } else {
            let c = inherited_clip(w, o);
            if let Some(rec) = w.owners.get_mut(&o)
                && rec.clip != 0
                && rec.clip_parent != c
            {
                rec.clip_parent = c;
                let node = if rec.parent_slot == NONE {
                    0
                } else {
                    rec.parent_slot
                };
                let up = PropPatch::AddClip {
                    slot: rec.clip,
                    node,
                    rect: rec.clip_rect,
                    radii: [0.0; 4],
                    parent: c,
                };
                if let Some(it) = w.items.get_mut(&item) {
                    it.props.push(up);
                }
            }
        }
        let is_new = reordered || (!same && !old_set.contains(&o));
        let dirty = w.paint_dirty.contains(&o);
        if !is_new && !dirty {
            continue;
        }
        let e = encode_owner(w, o);
        let flags = (if e.no_images {
            if e.has_text { chunk_flags::HAS_TEXT } else { 0 }
        } else {
            flags_of(&e.prims, e.has_text)
        }) | crate::over_effect::chunk_flag(w, item);
        let mut uses = e.uses;
        let gu = if e.uses_unique {
            glyph_uses_unique(&uses)
        } else {
            glyph_uses(&mut uses)
        };
        let range = {
            let World { enc, shell, .. } = &mut *w;
            enc.write(shell, &e.prims)
        };
        w.enc.scratch = e.prims;
        w.enc.uses = uses;
        let Some(range) = range else {
            w.styles.gpu_defer();
            if w.enc.block_requested && w.enc.scratch.len() <= BLOCK_PRIMS as usize {
                w.enc.waiting.insert(o, w.rows.inner[o as usize]);
            }
            // Slot numbers in every following patch refer to the final
            // order. Reserve a missing insert now or later patches can
            // replace another owner's chunk and leak its old primitives.
            if is_new {
                chunks.push(ChunkPatch::Insert {
                    at: at as u32,
                    range: ArenaRange::EMPTY,
                    bounds: Rect::EMPTY,
                    flags: 0,
                    glyph_uses: None,
                });
                if let Some(rec) = w.owners.get_mut(&o) {
                    rec.chunk = None;
                }
            } else if w.owners.get(&o).is_some_and(|rec| rec.chunk.is_none()) {
                // A row index may be reused before publication. Its old
                // contents no longer have a valid transform or clip.
                replaces.push(ChunkPatch::Replace {
                    slot: at as u32,
                    range: ArenaRange::EMPTY,
                    bounds: Rect::EMPTY,
                    flags: 0,
                    glyph_uses: None,
                });
            }
            continue;
        };
        w.enc.waiting.remove(&o);
        if !e.no_images
            && flags & chunk_flags::OVER_EFFECT == 0
            && let Some(band) = chunk_band(
                at as u32,
                range,
                &w.enc.scratch,
                e.largest_font * w.text.vertical_em,
            )
        {
            up.bands.push(band);
        }
        let bounds = if e.bounds.is_empty() {
            Rect::from_xywh(0.0, 0.0, 0.0, 0.0)
        } else {
            e.bounds
        };
        let old = w
            .owners
            .get_mut(&o)
            .and_then(|rec| rec.chunk.replace(range));
        if let Some(old) = old.filter(|_| !is_new && w.styles.gpu_retiring()) {
            w.styles.gpu_witness(old);
        }
        if is_new {
            chunks.push(ChunkPatch::Insert {
                at: at as u32,
                range,
                bounds,
                flags,
                glyph_uses: gu,
            });
        } else {
            replaces.push(ChunkPatch::Replace {
                slot: at as u32,
                range,
                bounds,
                flags,
                glyph_uses: gu,
            });
        }
        w.paint_dirty.remove(&o);
    }
    chunks.extend(replaces);
    up.chunks.extend(chunks);
    if let Some(it) = w.items.get_mut(&item) {
        up.props.append(&mut it.props);
    }
    if w.hit_dirty.contains(&item) || reordered || order != old_order {
        up.hit = Some(Arc::new(hit_map(w, item, root)));
        w.stats.hit_maps += 1;
    }
    if let Some(it) = w.items.get_mut(&item) {
        it.chunks = order;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_band_includes_outline_overhang_and_rejects_mixed_geometry() {
        let glyph = Prim::glyph([0., 25.], 2, 4, 0, 5, 7);
        let mut ps = [glyph; 16];
        let r = ArenaRange {
            block: 1,
            first: 25,
            count: 16,
        };
        ps[1].a[1] = -22.;
        ps[2] = Prim::rect(Kind::Rect, [0., 50., 8., 10.], 0, 0, StyleId(0), 5, 7);
        let b = chunk_band(3, r, &ps, 30.).unwrap();
        assert_eq!((b.slot, b.range, b.node, b.clip), (3, r, 5, 7));
        assert_eq!((b.top, b.bottom), (-52., 60.));
        for p in [
            Prim { node: 8, ..glyph },
            Prim { clip: 9, ..glyph },
            Prim {
                style: Prim::pack_style(Kind::Shadow, 0, 0),
                ..glyph
            },
            Prim {
                style: Prim::pack_style(Kind::Glyph, lince_wire::gpu::prim_flags::ROOT_DIRECT, 0),
                ..glyph
            },
            Prim {
                a: [0., f32::NAN, 0., 0.],
                ..glyph
            },
        ] {
            ps[15] = p;
            assert!(chunk_band(3, r, &ps, 30.).is_none());
        }
        assert!(chunk_band(3, r, &[Prim { clip: 0, ..glyph }; 16], 30.).is_none());
        assert!(chunk_band(3, r, &[glyph; 16], 0.).is_none());
    }

    #[test]
    fn ranges_never_overlap_under_churn() {
        let mut a = RangeAlloc::default();
        a.add_block(0, 4096);
        a.add_block(1, 4096);
        let mut live: Vec<ArenaRange> = Vec::new();
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..4000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            if !s.is_multiple_of(3) || live.is_empty() {
                if let Some(r) = a.alloc(1 + (s % 200) as u32) {
                    assert!(live.iter().all(|o| o.block != r.block
                        || o.first + o.count <= r.first
                        || r.first + r.count <= o.first));
                    live.push(r);
                }
            } else {
                let i = (s % live.len() as u64) as usize;
                a.free(live.swap_remove(i));
            }
        }
        let used: u64 = live.iter().map(|r| RangeAlloc::held(r.count) as u64).sum();
        assert_eq!(a.free_prims() + used, 8192);
        for r in live.drain(..) {
            a.free(r);
        }
        a.reclaim();
        assert_eq!(a.free_prims(), 8192);
        assert_eq!(a.by_addr.len(), 2, "merged back into one range per block");
    }

    /// Small ranges come from their class's free list, constant time; a range given back is the
    /// next one of its class handed out.
    #[test]
    fn small_ranges_reuse_their_class() {
        let mut a = RangeAlloc::default();
        a.add_block(0, 1 << 17);
        let r = a.alloc(70).unwrap();
        assert_eq!(RangeAlloc::held(70), 128);
        a.free(r);
        let r2 = a.alloc(100).unwrap();
        assert_eq!(
            (r2.block, r2.first, r2.count),
            (r.block, r.first, 100),
            "the same slot"
        );
        let rs: Vec<ArenaRange> = (0..200).map(|_| a.alloc(128).unwrap()).collect();
        for (i, x) in rs.iter().enumerate() {
            for y in &rs[i + 1..] {
                assert!(x.first + 128 <= y.first || y.first + 128 <= x.first);
            }
        }
        let big = a.alloc(10_000).unwrap();
        assert_eq!(big.count, 10_000);
        assert_eq!(RangeAlloc::held(10_000), 10_000);
    }

    /// When the map has no room, the free slots go back into it, merged, and the range fits.
    #[test]
    fn free_slots_are_reclaimed_before_failing() {
        let mut a = RangeAlloc::default();
        a.add_block(0, 4096);
        let small: Vec<ArenaRange> = (0..64).map(|_| a.alloc(60).unwrap()).collect();
        assert!(a.alloc(4096).is_none(), "full");
        for r in small {
            a.free(r);
        }
        assert!(a.alloc(4096).is_some(), "the slots went back and merged");
    }

    #[test]
    fn glyph_uses_group_by_font_instance() {
        let mut u = vec![(2, 7), (1, 3), (2, 7), (1, 9), (2, 4)];
        let g = glyph_uses(&mut u).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].0, &*g[0].1), (1, &[3, 9][..]));
        assert_eq!((g[1].0, &*g[1].1), (2, &[4, 7][..]));
    }
}
