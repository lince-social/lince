//! Inner nodes as a tree: what Content describes, and what the Stage writes into `inners`
//! (design: `04c` C2.1 "`InnerGpu.xf`: 2×3 affine, node-local → item-local, composed with
//! enclosing inner nodes", C2.3; `02c` §6.2 scroll authority).
//!
//! Content gives each node a local transform and a parent; the Stage keeps the tree, composes
//! every node's transform, opacity and motion flags with its ancestors' and writes the result
//! into the node's `InnerGpu`. A node that is the content of a Stage-owned scroller has its
//! translation reduced by the scroll offset, so a scroll is one change here and a recomposition
//! of that node's subtree: O(descendants), a few dozen rows. Nothing is re-encoded.

use crate::scene::types::{InnerGpu, NONE, inner_flags};

/// The identity transform `[c0.x, c0.y, c1.x, c1.y, t.x, t.y]`.
pub const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a ∘ b`: first `b`, then `a`.
#[inline]
pub fn compose(a: &[f32; 6], b: &[f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

/// Maps a point through a transform.
#[inline]
pub fn apply(xf: &[f32; 6], p: [f32; 2]) -> [f32; 2] {
    [
        xf[0] * p[0] + xf[2] * p[1] + xf[4],
        xf[1] * p[0] + xf[3] * p[1] + xf[5],
    ]
}

/// The inverse transform, if it exists.
#[inline]
pub fn invert(xf: &[f32; 6]) -> Option<[f32; 6]> {
    let det = xf[0] * xf[3] - xf[2] * xf[1];
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let (a, b, c, d) = (xf[3] * inv, -xf[1] * inv, -xf[2] * inv, xf[0] * inv);
    Some([
        a,
        b,
        c,
        d,
        -(a * xf[4] + c * xf[5]),
        -(b * xf[4] + d * xf[5]),
    ])
}

/// Flags a node passes on to its descendants.
const INHERITED: u32 =
    inner_flags::HIDDEN | inner_flags::SCALED | inner_flags::ROTATED | inner_flags::SCALING;

/// `ROTATED` and `SCALED` as a node's own transform has them, whoever wrote it (Content's add, a
/// turn, an ease): the vertex stage draws a glyph of a node without them as exact text, an
/// upright raster on whole device px, so a turned node's text would be drawn upright at turned
/// pens. Under a millionth (a turn of 0, a whole turn's rounding) counts as none.
fn shape_flags(l: &[f32; 6]) -> u32 {
    const EPS: f32 = 1e-6;
    let rotated = l[1].abs() > EPS || l[2].abs() > EPS;
    let scaled = (l[0].hypot(l[1]) - 1.0).abs() > EPS || (l[2].hypot(l[3]) - 1.0).abs() > EPS;
    (if rotated { inner_flags::ROTATED } else { 0 }) | if scaled { inner_flags::SCALED } else { 0 }
}

/// A Stage-owned scroller whose content is one node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroller {
    /// x, y, w, h in the parent node's space.
    pub viewport: [f32; 4],
    /// Size of the scrollable content.
    pub content: [f32; 2],
    /// Where content chunks exist, in content space.
    pub painted: [f32; 4],
    /// Current offset, clamped to `[0, content − viewport]`.
    pub offset: [f32; 2],
    pub stick_end: bool,
    /// Wheel motion smaller than one device pixel, kept per axis.
    wheel_remainder: [f32; 2],
}

impl Scroller {
    /// Largest offset per axis.
    pub fn max_offset(&self) -> [f32; 2] {
        [
            (self.content[0] - self.viewport[2]).max(0.0),
            (self.content[1] - self.viewport[3]).max(0.0),
        ]
    }

    /// Clamps an offset into range.
    pub fn clamp(&self, o: [f32; 2]) -> [f32; 2] {
        let m = self.max_offset();
        [o[0].clamp(0.0, m[0]), o[1].clamp(0.0, m[1])]
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Node {
    /// Owning item; `u32::MAX` for a free slot.
    item: u32,
    root: u32,
    parent: u32,
    local: [f32; 6],
    flags: u32,
    opacity: f32,
    children: Vec<u32>,
    scroll: Option<Scroller>,
}

/// The inner nodes of every item, by slot.
#[derive(Debug, Default)]
pub struct NodeTree {
    nodes: Vec<Option<Node>>,
}

impl NodeTree {
    fn get(&self, slot: u32) -> Option<&Node> {
        self.nodes.get(slot as usize).and_then(|n| n.as_ref())
    }

    fn get_mut(&mut self, slot: u32) -> Option<&mut Node> {
        self.nodes.get_mut(slot as usize).and_then(|n| n.as_mut())
    }

    pub fn contains(&self, slot: u32) -> bool {
        self.get(slot).is_some()
    }

    /// The parent of a node (0: the item's own space).
    pub fn parent_of(&self, slot: u32) -> Option<u32> {
        self.get(slot)
            .map(|n| if n.parent == NONE { 0 } else { n.parent })
    }

    /// The nearest node from `slot` outward (itself first) that is a Stage-owned scroller
    /// which can still move along `axis` (0: x, 1: y) in the direction of `delta`.
    pub fn scroller_for(&self, mut slot: u32, axis: usize, delta: f32) -> Option<u32> {
        let mut guard = 0;
        while slot != 0 && slot != NONE && guard < 64 {
            let n = self.get(slot)?;
            if let Some(s) = n.scroll {
                let max = s.max_offset()[axis];
                let at = s.offset[axis] + s.wheel_remainder[axis];
                if (delta > 0.0 && at < max) || (delta < 0.0 && at > 0.0) {
                    return Some(slot);
                }
            }
            slot = n.parent;
            guard += 1;
        }
        None
    }

    /// The item a node belongs to.
    pub fn item_of(&self, slot: u32) -> Option<u32> {
        self.get(slot).map(|n| n.item)
    }

    /// Adds a node of `item` (whose root slot is `root`) under `parent` (`NONE`: the item's own
    /// space). A parent that does not exist, or belongs to another item, is taken as `NONE`.
    /// Writes the composed values of the node through `write`.
    #[allow(clippy::too_many_arguments, reason = "a node is these seven numbers")]
    pub fn add(
        &mut self,
        slot: u32,
        item: u32,
        root: u32,
        parent: u32,
        local: [f32; 6],
        flags: u32,
        opacity: f32,
        write: &mut impl FnMut(u32, InnerGpu),
    ) {
        if self.contains(slot) {
            self.remove(slot);
        }
        let parent =
            if parent != NONE && parent != slot && self.get(parent).is_some_and(|p| p.item == item)
            {
                parent
            } else {
                NONE
            };
        let i = slot as usize;
        if self.nodes.len() <= i {
            self.nodes.resize(i + 1, None);
        }
        self.nodes[i] = Some(Node {
            item,
            root,
            parent,
            local,
            flags,
            opacity,
            children: Vec::new(),
            scroll: None,
        });
        if parent != NONE
            && let Some(p) = self.get_mut(parent)
        {
            p.children.push(slot);
        }
        self.recompose(slot, write);
    }

    /// Removes a node. Its children, if any are left, move to the item's own space.
    pub fn remove(&mut self, slot: u32) {
        let Some(node) = self.nodes.get_mut(slot as usize).and_then(Option::take) else {
            return;
        };
        if node.parent != NONE
            && let Some(p) = self.get_mut(node.parent)
        {
            p.children.retain(|&c| c != slot);
        }
        for c in node.children {
            if let Some(child) = self.get_mut(c) {
                child.parent = NONE;
            }
        }
    }

    pub fn set_local(&mut self, slot: u32, local: [f32; 6], write: &mut impl FnMut(u32, InnerGpu)) {
        if let Some(n) = self.get_mut(slot) {
            n.local = local;
            self.recompose(slot, write);
        }
    }

    pub fn set_opacity(&mut self, slot: u32, opacity: f32, write: &mut impl FnMut(u32, InnerGpu)) {
        if let Some(n) = self.get_mut(slot) {
            n.opacity = opacity;
            self.recompose(slot, write);
        }
    }

    /// Makes `slot` a scroller's content, or updates its viewport and content size. The offset
    /// is kept, clamped to the new range.
    pub fn set_scroller(
        &mut self,
        slot: u32,
        viewport: [f32; 4],
        content: [f32; 2],
        write: &mut impl FnMut(u32, InnerGpu),
    ) {
        let Some(n) = self.get_mut(slot) else {
            return;
        };
        let mut s = n.scroll.unwrap_or(Scroller {
            viewport,
            content,
            painted: [0.0, 0.0, content[0], content[1]],
            offset: [0.0; 2],
            stick_end: false,
            wheel_remainder: [0.0; 2],
        });
        // Sample before replacing the extent. A wheel/scrollbar move away from
        // the end suspends following until the reader returns there.
        let follow = s.stick_end && s.offset[1] >= s.max_offset()[1];
        if s.viewport != viewport || s.content != content {
            s.wheel_remainder = [0.0; 2];
        }
        s.viewport = viewport;
        s.content = content;
        s.offset = s.clamp(if follow { s.max_offset() } else { s.offset });
        n.scroll = Some(s);
        self.recompose(slot, write);
    }

    pub fn scroller(&self, slot: u32) -> Option<Scroller> {
        self.get(slot).and_then(|n| n.scroll)
    }

    /// Moves the viewport by the input delta. On a screen layer, move the content,
    /// its clips and hit regions by the same whole number of device pixels.
    pub fn scroll_by(
        &mut self,
        slot: u32,
        axis: usize,
        delta: f32,
        pixel_scale: Option<f32>,
        write: &mut impl FnMut(u32, InnerGpu),
    ) -> Option<[f32; 2]> {
        // The offset is in the parent's coordinate system. Leave transformed
        // scroll parents continuous, as for a scroller on a zoomable canvas.
        let parent = self.get(slot)?.parent;
        let transformed = inner_flags::SCALED | inner_flags::ROTATED | inner_flags::SCALING;
        let pixel_scale = pixel_scale.filter(|_| self.composed_flags(parent) & transformed == 0);
        let s = self.get_mut(slot)?.scroll.as_mut()?;
        let before = s.offset[axis];
        let max = s.max_offset()[axis];
        let (offset, remainder) = match pixel_scale {
            Some(scale) => {
                let target = (before + s.wheel_remainder[axis] + delta).clamp(0.0, max);
                // A fractional last pixel still reaches the exact scroll limit.
                let drawn = if target == max {
                    max
                } else {
                    ((target * scale).round() / scale).min(max)
                };
                (drawn, target - drawn)
            }
            None => ((before + delta).clamp(0.0, max), 0.0),
        };
        s.wheel_remainder[axis] = remainder;
        if offset == before {
            return None;
        }
        s.offset[axis] = offset;
        let after = s.offset;
        self.recompose(slot, write);
        Some(after)
    }

    /// Changes a scroller with `f`; recomposes the subtree if the offset moved. Returns the new
    /// offset when it changed.
    pub fn update_scroller(
        &mut self,
        slot: u32,
        f: impl FnOnce(&mut Scroller),
        write: &mut impl FnMut(u32, InnerGpu),
    ) -> Option<[f32; 2]> {
        let n = self.get_mut(slot)?;
        let s = n.scroll.as_mut()?;
        let before = s.offset;
        f(s);
        s.offset = s.clamp(s.offset);
        let after = s.offset;
        if after != before {
            for axis in 0..2 {
                if after[axis] != before[axis] {
                    s.wheel_remainder[axis] = 0.0;
                }
            }
            self.recompose(slot, write);
            Some(after)
        } else {
            None
        }
    }

    /// The composed transform node-local → item-local of `slot`, with scroll offsets applied.
    pub fn composed(&self, slot: u32) -> Option<[f32; 6]> {
        let n = self.get(slot)?;
        let own = effective_local(n);
        Some(match n.parent {
            NONE => own,
            p => compose(&self.composed(p)?, &own),
        })
    }

    /// Recomposes `slot` and its descendants and writes them.
    fn recompose(&mut self, slot: u32, write: &mut impl FnMut(u32, InnerGpu)) {
        let mut stack = vec![slot];
        while let Some(s) = stack.pop() {
            let Some(n) = self.get(s) else {
                continue;
            };
            let (parent_xf, parent_flags, parent_opacity) = match n.parent {
                NONE => (IDENTITY, 0, 1.0),
                p => match self.get(p) {
                    Some(_) => (
                        self.composed(p).unwrap_or(IDENTITY),
                        self.composed_flags(p),
                        self.composed_opacity(p),
                    ),
                    None => (IDENTITY, 0, 1.0),
                },
            };
            let xf = compose(&parent_xf, &effective_local(n));
            let flags = n.flags | shape_flags(&n.local) | (parent_flags & INHERITED);
            let opacity = n.opacity * parent_opacity;
            write(
                s,
                InnerGpu {
                    xf,
                    opacity,
                    flags,
                    root: n.root,
                    _pad: 0,
                },
            );
            stack.extend_from_slice(&n.children);
        }
    }

    fn composed_flags(&self, slot: u32) -> u32 {
        let Some(n) = self.get(slot) else {
            return 0;
        };
        n.flags
            | shape_flags(&n.local)
            | if n.parent == NONE {
                0
            } else {
                self.composed_flags(n.parent) & INHERITED
            }
    }

    fn composed_opacity(&self, slot: u32) -> f32 {
        let Some(n) = self.get(slot) else {
            return 1.0;
        };
        n.opacity
            * if n.parent == NONE {
                1.0
            } else {
                self.composed_opacity(n.parent)
            }
    }
}

/// A node's local transform with its scroll offset taken out of the translation.
fn effective_local(n: &Node) -> [f32; 6] {
    let mut l = n.local;
    if let Some(s) = n.scroll {
        l[4] -= s.offset[0];
        l[5] -= s.offset[1];
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect() -> (Vec<(u32, InnerGpu)>, impl FnMut(u32, InnerGpu)) {
        (Vec::new(), |_, _| {})
    }

    fn translate(x: f32, y: f32) -> [f32; 6] {
        [1.0, 0.0, 0.0, 1.0, x, y]
    }

    #[test]
    fn composition_and_inversion() {
        let a = [2.0, 0.0, 0.0, 2.0, 10.0, 5.0];
        let b = translate(3.0, 4.0);
        assert_eq!(
            apply(&compose(&a, &b), [1.0, 1.0]),
            apply(&a, apply(&b, [1.0, 1.0]))
        );
        let inv = invert(&a).unwrap();
        let p = apply(&inv, apply(&a, [7.0, -3.0]));
        assert!((p[0] - 7.0).abs() < 1e-5 && (p[1] + 3.0).abs() < 1e-5);
        assert!(invert(&[0.0; 6]).is_none());
        let _ = collect();
    }

    #[test]
    fn children_compose_with_their_parents_and_follow_them() {
        let mut t = NodeTree::default();
        let mut written: Vec<(u32, InnerGpu)> = Vec::new();
        let mut w = |s: u32, v: InnerGpu| written.push((s, v));
        t.add(300, 7, 42, NONE, translate(10.0, 20.0), 0, 0.5, &mut w);
        t.add(
            301,
            7,
            42,
            300,
            translate(1.0, 2.0),
            inner_flags::SCREEN_SIZED,
            0.5,
            &mut w,
        );
        let last = |written: &Vec<(u32, InnerGpu)>, s: u32| {
            written.iter().rev().find(|(k, _)| *k == s).unwrap().1
        };
        assert_eq!(last(&written, 301).xf, translate(11.0, 22.0));
        assert_eq!(last(&written, 301).opacity, 0.25);
        assert_eq!(last(&written, 301).root, 42);
        written.clear();
        let mut w = |s: u32, v: InnerGpu| written.push((s, v));
        t.set_local(300, translate(0.0, 0.0), &mut w);
        assert_eq!(
            written.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
            vec![300, 301]
        );
        assert_eq!(last(&written, 301).xf, translate(1.0, 2.0));
        let mut written2: Vec<(u32, InnerGpu)> = Vec::new();
        let mut w2 = |s: u32, v: InnerGpu| written2.push((s, v));
        t.add(302, 7, 42, 301, IDENTITY, 0, 1.0, &mut w2);
        assert_eq!(
            written2.last().unwrap().1.flags & inner_flags::SCREEN_SIZED,
            0
        );
        let mut w3 = |_: u32, _: InnerGpu| {};
        t.add(
            303,
            7,
            42,
            NONE,
            IDENTITY,
            inner_flags::SCALED,
            1.0,
            &mut w3,
        );
        let mut written4: Vec<(u32, InnerGpu)> = Vec::new();
        let mut w4 = |s: u32, v: InnerGpu| written4.push((s, v));
        t.add(304, 7, 42, 303, IDENTITY, 0, 1.0, &mut w4);
        assert_ne!(written4.last().unwrap().1.flags & inner_flags::SCALED, 0);
    }

    #[test]
    fn a_turned_or_scaled_transform_marks_the_node_and_its_children() {
        let mut t = NodeTree::default();
        let flags = std::cell::RefCell::new([0u32; 2]);
        let shape = inner_flags::ROTATED | inner_flags::SCALED;
        let mut w = |s: u32, v: InnerGpu| flags.borrow_mut()[(s - 300) as usize] = v.flags & shape;
        t.add(300, 7, 42, NONE, translate(10.0, 20.0), 0, 1.0, &mut w);
        t.add(301, 7, 42, 300, translate(1.0, 2.0), 0, 1.0, &mut w);
        assert_eq!(*flags.borrow(), [0, 0]);
        t.set_local(300, [0.0, 1.0, -1.0, 0.0, 10.0, 20.0], &mut w);
        assert_eq!(*flags.borrow(), [inner_flags::ROTATED; 2]);
        t.set_local(300, [2.0, 0.0, 0.0, 2.0, 10.0, 20.0], &mut w);
        assert_eq!(*flags.borrow(), [inner_flags::SCALED; 2]);
        t.set_local(300, translate(10.0, 20.0), &mut w);
        assert_eq!(*flags.borrow(), [0, 0]);
    }

    #[test]
    fn a_parent_of_another_item_is_ignored_and_removal_detaches_children() {
        let mut t = NodeTree::default();
        let mut w = |_: u32, _: InnerGpu| {};
        t.add(300, 1, 10, NONE, translate(5.0, 0.0), 0, 1.0, &mut w);
        t.add(301, 2, 11, 300, IDENTITY, 0, 1.0, &mut w);
        assert_eq!(
            t.composed(301),
            Some(IDENTITY),
            "another item's node is not a parent"
        );
        t.add(302, 1, 10, 300, IDENTITY, 0, 1.0, &mut w);
        assert_eq!(t.composed(302), Some(translate(5.0, 0.0)));
        t.remove(300);
        assert_eq!(t.composed(302), Some(IDENTITY));
        assert!(!t.contains(300));
    }

    #[test]
    fn live_list_follows_only_while_the_reader_is_at_the_end() {
        let mut t = NodeTree::default();
        let mut write = |_: u32, _: InnerGpu| {};
        t.add(300, 1, 10, NONE, IDENTITY, 0, 1.0, &mut write);
        let view = [0., 0., 320., 200.];
        t.set_scroller(300, view, [320., 200.], &mut write);
        t.update_scroller(300, |s| s.stick_end = true, &mut write);
        t.set_scroller(300, view, [320., 400.], &mut write);
        assert_eq!(t.scroller(300).unwrap().offset[1], 200.);
        t.scroll_by(300, 1, -12., None, &mut write);
        for height in [410., 450., 800.] {
            t.set_scroller(300, view, [320., height], &mut write);
            assert_eq!(t.scroller(300).unwrap().offset[1], 188.);
        }
        t.scroll_by(300, 1, 1000., None, &mut write);
        t.set_scroller(300, view, [320., 900.], &mut write);
        assert_eq!(t.scroller(300).unwrap().offset[1], 700.);
    }

    #[test]
    fn fractional_panel_input_accumulates_on_the_device_pixel_grid() {
        let mut t = NodeTree::default();
        let mut write = |_: u32, _: InnerGpu| {};
        t.add(300, 1, 10, NONE, IDENTITY, 0, 1.0, &mut write);
        t.set_scroller(300, [0.0, 0.0, 40.0, 40.0], [40.0, 50.5], &mut write);
        let scale = Some(1.25);
        // A quarter device pixel each time, including a reversal at the top.
        assert_eq!(t.scroll_by(300, 1, 0.2, scale, &mut write), None);
        assert_eq!(t.scroller_for(300, 1, -0.2), Some(300));
        assert_eq!(t.scroll_by(300, 1, -0.2, scale, &mut write), None);
        for step in 1..=12 {
            t.scroll_by(300, 1, 0.2, scale, &mut write);
            let pixels = (step as f32 * 0.25).round();
            assert_eq!(t.composed(300).unwrap()[5] * 1.25, -pixels);
        }
        assert_eq!(
            t.scroll_by(300, 1, 100.0, scale, &mut write),
            Some([0.0, 10.5])
        );
        assert_eq!(t.scroller_for(300, 1, 0.2), None);
    }

    #[test]
    fn a_scroller_offset_moves_its_content_and_is_clamped() {
        let mut t = NodeTree::default();
        let mut w = |_: u32, _: InnerGpu| {};
        t.add(300, 1, 10, NONE, translate(0.0, 48.0), 0, 1.0, &mut w);
        t.add(301, 1, 10, 300, translate(0.0, 200.0), 0, 1.0, &mut w);
        t.set_scroller(300, [0.0, 48.0, 320.0, 400.0], [320.0, 1000.0], &mut w);
        let moved = t.update_scroller(300, |s| s.offset[1] += 150.0, &mut w);
        assert_eq!(moved, Some([0.0, 150.0]));
        assert_eq!(t.composed(301), Some(translate(0.0, 48.0 + 200.0 - 150.0)));
        assert_eq!(
            t.update_scroller(300, |s| s.offset[1] += 10_000.0, &mut w),
            Some([0.0, 600.0])
        );
        assert_eq!(
            t.update_scroller(300, |s| s.offset[1] += 1.0, &mut w),
            None,
            "already at the end"
        );
        t.set_scroller(300, [0.0, 48.0, 320.0, 400.0], [320.0, 500.0], &mut w);
        assert_eq!(t.scroller(300).unwrap().offset, [0.0, 100.0]);
    }
}
