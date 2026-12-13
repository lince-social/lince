//! Skip a clipped suffix of a screen-sized Summary label. The GPU still does
//! exact per-glyph clipping for every group that could reach the clip.

use super::Tables;
use super::chunk::chunk_flags;
use super::types::{FontInstGpu, GlyphInfo, InnerGpu, Kind, Prim, inner_flags, root_flags};
use crate::shell::view::View;
use bytemuck::Zeroable;
use lince_wire::PlainTable;
use lince_wire::gpu::ArenaRange;
use std::sync::Arc;

const SLOTS: usize = 4096;
const GROUP: usize = 16;
const MAX: usize = 512;

#[derive(Clone, Copy, Default)]
struct Tail {
    range: ArenaRange,
    node: u32,
    clip: u32,
    groups: u32,
    // Last group first. Leftmost and topmost outline coordinates in label units,
    // rounded down independently. Glyph order (including marks and RTL) is arbitrary.
    minima: [[i16; 2]; MAX / GROUP],
}
const _: () = assert!(size_of::<Tail>() <= 160);

pub(crate) struct SummaryTails {
    pub(crate) fonts: Arc<PlainTable>,
    pub(crate) glyphs: Arc<PlainTable>,
    slots: Vec<Tail>,
}

impl SummaryTails {
    pub(crate) fn new(fonts: u32, glyphs: u32) -> Self {
        Self {
            fonts: PlainTable::new::<FontInstGpu>(fonts).0,
            glyphs: PlainTable::new::<GlyphInfo>(glyphs).0,
            slots: Vec::new(),
        }
    }

    // One bounded read of the immutable, transaction-published range. As with
    // image slots, no primitive is read in the drawing loop.
    pub(crate) fn publish(
        &mut self,
        item: u32,
        range: ArenaRange,
        flags: u32,
        read: impl FnOnce(&mut [Prim]) -> bool,
    ) {
        let slot = item as usize % SLOTS;
        if let Some(old) = self.slots.get_mut(slot) {
            old.groups = 0;
        }
        if !(32..=MAX as u32).contains(&range.count)
            || flags & (chunk_flags::HAS_TEXT | chunk_flags::OVER_EFFECT) != chunk_flags::HAS_TEXT
        {
            return;
        }
        let mut buf = [Prim::zeroed(); MAX];
        let prims = &mut buf[..range.count as usize];
        if !read(prims) {
            return;
        }
        let last = prims[prims.len() - 1];
        if last.clip == 0 {
            return;
        }
        let mut tail = Tail {
            range,
            node: last.node,
            clip: last.clip,
            ..Tail::default()
        };
        'groups: for group in prims.rchunks_exact(GROUP) {
            let mut min = [f32::INFINITY; 2];
            for p in group {
                if p.node != tail.node
                    || p.clip != tail.clip
                    || p.kind_bits() != Kind::Glyph as u32
                    || p.flags() != 0
                {
                    break 'groups;
                }
                let [x, y, glyph, font] = p.a;
                let Some(fi) = self.fonts.read::<FontInstGpu>(font.to_bits()) else {
                    break 'groups;
                };
                let Some(gi) = self.glyphs.read::<GlyphInfo>(glyph.to_bits()) else {
                    break 'groups;
                };
                let u = fi.size * fi.inv_upem;
                let [x0, y0, x1, y1] = gi.bbox;
                if !(u > 0.0
                    && u <= 1.0
                    && x0 < x1
                    && y0 < y1
                    && x.abs() <= 16384.0
                    && y.abs() <= 16384.0)
                {
                    break 'groups;
                }
                min[0] = min[0].min(x + f32::from(x0) * u);
                min[1] = min[1].min(y - f32::from(y1) * u);
            }
            if min.iter().any(|v| *v < f32::from(i16::MIN)) {
                break;
            }
            tail.minima[tail.groups as usize] = min.map(|v| v.floor() as i16);
            tail.groups += 1;
        }
        if tail.groups != 0 {
            if self.slots.is_empty() {
                self.slots.resize(SLOTS, Tail::default());
            }
            self.slots[slot] = tail;
        }
    }

    // Caller has verified a flat axis-aligned pan, an unscaled static row
    // and the current Summary range. Recheck mutable transforms and the clip.
    pub(crate) fn kept(
        &self,
        item: u32,
        row: u32,
        range: ArenaRange,
        tables: &Tables,
        view: &View,
    ) -> u32 {
        let Some(tail) = self.slots.get(item as usize % SLOTS) else {
            return range.count;
        };
        if tail.groups == 0 || tail.range != range {
            return range.count;
        }
        let root = tables.roots.get(row);
        let label = tables.inners.get(tail.node);
        let clip = tables.clips.get(tail.clip);
        let frame = tables.inners.get(clip.node);
        let [x, y, w, h] = clip.rect;
        let s = view.px_per_logical;
        let ppu = view.px_per_unit() as f32;
        if root.flags & !root_flags::CAPTURE_OK != 0
            || root.m0[..2] != [1.0, 0.0]
            || root.m1[..2] != [0.0, 1.0]
            || label.root != row
            || label.flags != inner_flags::SCREEN_SIZED
            || label.xf[..4] != InnerGpu::IDENTITY_XF[..4]
            || frame.root != row
            || frame.flags != 0
            || frame.xf != InnerGpu::IDENTITY_XF
            || clip.node == tail.node
            || x != 0.0
            || y != 0.0
            || !(w > 0.0
                && h > 0.0
                && w.max(h) * ppu <= 65536.0
                && label.xf[4].abs() <= 1024.0
                && label.xf[5].abs() <= 1024.0
                && (0.25..=8.0).contains(&s)
                && (1.0 / 256.0..=64.0).contains(&ppu))
        {
            return range.count;
        }
        // Same snapped origin in both frames. prim.wgsl::glyph_outside_clip
        // expands ink by 2 px and the clip by 0.5 px. Keep 4 px to cover
        // both plus float rounding in the bounded device coordinates above.
        let mut count = range.count;
        for &[left, top] in &tail.minima[..tail.groups as usize] {
            if (f32::from(left) + label.xf[4]) * s > w * ppu + 4.0
                || (f32::from(top) + label.xf[5]) * s > h * ppu + 4.0
            {
                count -= GROUP as u32;
            } else {
                break;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::IRect;
    use crate::scene::types::{ClipGpu, RootGpu};

    const RANGE: ArenaRange = ArenaRange {
        block: 1,
        first: 64,
        count: 49,
    };

    fn fixture() -> (SummaryTails, Tables, View, [Prim; 49]) {
        let (fonts, mut fw) = PlainTable::new::<FontInstGpu>(1);
        let (glyphs, mut gw) = PlainTable::new::<GlyphInfo>(1);
        fw.write(
            0,
            &FontInstGpu {
                size: 8.0,
                inv_upem: 1.0 / 1024.0,
                ..Default::default()
            },
        )
        .unwrap();
        // Ink reaches two logical pixels left of the pen and eight above.
        gw.write(
            0,
            &GlyphInfo {
                bbox: [-256, -128, 512, 1024],
                ..Default::default()
            },
        )
        .unwrap();
        let cache = SummaryTails {
            fonts,
            glyphs,
            slots: Vec::new(),
        };
        let mut tables = Tables::new();
        let mut root = RootGpu::default();
        root.m0[0] = 1.0;
        root.m1[1] = 1.0;
        tables.roots.write(0, root);
        tables.inners.write(1, InnerGpu::identity(0));
        tables.inners.write(
            2,
            InnerGpu {
                flags: inner_flags::SCREEN_SIZED,
                ..InnerGpu::identity(0)
            },
        );
        tables.clips.write(
            1,
            ClipGpu {
                node: 1,
                rect: [0.0, 0.0, 28.0, 12.0],
                ..Default::default()
            },
        );
        let mut view = View::new(0, 0, IRect::from_size(800, 600), 1.0);
        view.camera.zoom = 1.0;
        let mut prims = [Prim::glyph([5.0, 10.0], 0, 0, !0, 2, 1); 49];
        prims[0] = Prim::zeroed(); // frame
        for p in &mut prims[17..33] {
            p.a[0] = 35.0;
        }
        for p in &mut prims[33..] {
            p.a[1] = 25.0;
        }
        (cache, tables, view, prims)
    }

    fn publish(cache: &mut SummaryTails, prims: &[Prim]) {
        cache.publish(7, RANGE, chunk_flags::HAS_TEXT, |out| {
            out.copy_from_slice(prims);
            true
        });
    }

    #[test]
    fn clips_horizontal_and_vertical_suffixes_and_rechecks_live_clip_and_scale() {
        let (mut cache, mut tables, mut view, prims) = fixture();
        publish(&mut cache, &prims);
        let kept = |tables: &Tables, view: &View| cache.kept(7, 0, RANGE, tables, view);
        assert_eq!(kept(&tables, &view), 17);
        view.camera.zoom = 2.0;
        assert_eq!(kept(&tables, &view), 49);
        view.camera.zoom = 1.0;
        let mut clip = tables.clips.get(1);
        clip.rect[2] += 1.0; // exact guard contact on the right
        tables.clips.write(1, clip);
        assert_eq!(kept(&tables, &view), 33);
        clip.rect[3] += 1.0; // exact guard contact below
        tables.clips.write(1, clip);
        assert_eq!(kept(&tables, &view), 49);
    }

    #[test]
    fn one_returning_mark_or_a_different_clip_keeps_the_prefix() {
        let (mut cache, tables, view, mut prims) = fixture();
        prims[21].a[0] = 34.0;
        publish(&mut cache, &prims);
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 33);
        prims[38].clip = 3;
        publish(&mut cache, &prims);
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 49);
    }

    #[test]
    fn stale_ranges_changed_transforms_and_unreadable_data_keep_all_prims() {
        let (mut cache, mut tables, view, mut prims) = fixture();
        publish(&mut cache, &prims);
        let other = ArenaRange {
            first: 128,
            ..RANGE
        };
        assert_eq!(cache.kept(7, 0, other, &tables, &view), 49);
        let label = tables.inners.get(2);
        tables.inners.write(2, InnerGpu::identity(0));
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 49);
        tables.inners.write(2, label);
        let mut frame = tables.inners.get(1);
        frame.xf[4] = 20.0;
        tables.inners.write(1, frame);
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 49);
        tables.inners.write(1, InnerGpu::identity(0));
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 17);
        cache.publish(7, RANGE, chunk_flags::HAS_TEXT, |_| false);
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 49);
        prims[47].a[2] = f32::from_bits(1); // no such glyph
        publish(&mut cache, &prims);
        assert_eq!(cache.kept(7, 0, RANGE, &tables, &view), 49);
    }
}
