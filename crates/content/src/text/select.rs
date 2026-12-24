//! Opt-in drag selection across read-only labels. Editable fields, links,
//! controls and custom drag targets keep their own input policies.

use super::TextSys;
use crate::{held::Held, reactive::RtExt, rows::NodeIdx, world::World};
use lince_wire::{CursorShape, Mods};
use parley::{Affinity, Cursor, Selection};
use std::{cell::Cell, ops::Range, rc::Rc};

impl TextSys {
    fn for_selection(&mut self, data: &crate::rows::TextData, style: &crate::style::TextStyle) {
        self.parley_into_scratch(
            &data.text,
            style,
            &[],
            data.faces.as_deref().unwrap_or_default(),
        );
        self.scratch.break_all_lines(
            data.layout
                .as_ref()
                .map(|l| l.wrap)
                .filter(|x| x.is_finite()),
        );
    }

    pub(crate) fn selection_boxes(
        &mut self,
        data: &crate::rows::TextData,
        style: &crate::style::TextStyle,
        bytes: Range<usize>,
    ) -> Vec<[f32; 4]> {
        self.for_selection(data, style);
        let a = Cursor::from_byte_index(&self.scratch, bytes.start, Affinity::Downstream);
        let b = Cursor::from_byte_index(&self.scratch, bytes.end, Affinity::Upstream);
        let mut boxes = Vec::new();
        Selection::new(a, b).geometry_with(&self.scratch, |r, _| {
            boxes.push([
                r.x0 as f32,
                r.y0 as f32,
                (r.x1 - r.x0) as f32,
                (r.y1 - r.y0) as f32,
            ]);
        });
        boxes
    }
}

impl World {
    /// Make a column of rendered text copyable. The fallback gives the original
    /// source for a click followed by Ctrl+C, including any Markdown syntax.
    /// Register each block with selectable_block as it is materialised.
    pub fn copyable_text(&mut self, group: NodeIdx, fallback: impl Fn(&mut World) + 'static) {
        // A single readout can be both the group and the selectable label.
        // Leave existing controls and their shortcuts intact.
        if self.fields.contains_key(&group)
            || self.rows.semantics.get(&group).is_some_and(|s| s.secret)
            || self.rows.text.contains_key(&group) && !self.can_select_text(group)
        {
            return;
        }
        let handler = self.rows.handlers.entry(group).or_default();
        let previous = handler.key_mods.take();
        handler.key_mods = Some(Rc::new(move |w, n, key, mods, repeat| {
            // Ignore lock state when matching Ctrl+C on desktop keyboards.
            if !matches!(key, 0x63 | 0x43)
                || !mods.has(Mods::CTRL)
                || mods.0 & (Mods::ALT | Mods::SHIFT | Mods::SUPER) != 0
                || w.rows.semantics.get(&group).is_some_and(|s| s.secret)
            {
                return previous
                    .as_ref()
                    .is_some_and(|f| f(w, n, key, mods, repeat));
            }
            let mut selected = String::new();
            for n in w.selectable_labels(group) {
                if let Some(range) = w.rows.handlers[&n].selected.as_ref()
                    && let Some(part) = w.rows.text[&n].text.get(range.clone())
                {
                    if !selected.is_empty() {
                        selected.push('\n');
                    }
                    selected.push_str(part);
                }
            }
            if selected.is_empty() {
                fallback(w);
            } else {
                w.copy_text(&selected);
            }
            true
        }));
        let focused = self.memo(move |w| w.focus_tracked() == Some(group));
        self.effect(move |w| {
            if !w.read(focused) {
                w.untrack(|w| w.clear_label_selection(group));
            }
        });
    }

    fn can_select_text(&self, n: NodeIdx) -> bool {
        !self.fields.contains_key(&n)
            && !self
                .rows
                .semantics
                .get(&n)
                .is_some_and(|s| s.secret || s.disabled)
            && !self
                .rows
                .text
                .get(&n)
                .is_some_and(|data| data.mono.is_some())
            && !self.rows.handlers.get(&n).is_some_and(|h| {
                h.click.is_some()
                    || h.press.is_some()
                    || h.held.is_some()
                    || h.drag
                    || h.drag_out.is_some()
                    || h.preview_drag.is_some()
                    || h.focusable
            })
    }

    pub fn selectable_block(&mut self, group: NodeIdx, n: NodeIdx) {
        if !self.can_select_text(n) {
            return;
        }
        if self.rows.text.contains_key(&n) {
            let handler = self.rows.handlers.entry(n).or_default();
            handler.cursor = CursorShape::Text;
            handler.selectable = Some(group);
            let start = Cell::new([0.; 2]);
            self.on_held(
                n,
                Rc::new(move |w, n, event| match event {
                    Held::Begin { point } => {
                        w.set_focus(Some(group));
                        w.clear_label_selection(group);
                        start.set(point);
                    }
                    Held::Move { travel } => w.select_labels(group, n, start.get(), travel),
                    Held::End { released: false } => w.clear_label_selection(group),
                    _ => {}
                }),
            );
        } else {
            for child in self.rows.children(n).collect::<Vec<_>>() {
                self.selectable_block(group, child);
            }
        }
    }

    fn selectable_labels(&self, group: NodeIdx) -> Vec<NodeIdx> {
        fn collect(w: &World, group: NodeIdx, n: NodeIdx, out: &mut Vec<NodeIdx>) {
            if w.rows
                .handlers
                .get(&n)
                .is_some_and(|h| h.selectable == Some(group))
            {
                out.push(n);
            }
            if let Some(list) = w.lists.get(&n) {
                for root in list.ordered_roots() {
                    collect(w, group, root, out);
                }
            } else {
                for child in w.rows.children(n) {
                    collect(w, group, child, out);
                }
            }
        }
        let mut labels = Vec::new();
        collect(self, group, group, &mut labels);
        labels
    }

    fn clear_label_selection(&mut self, group: NodeIdx) {
        for n in self.selectable_labels(group) {
            self.mark_label(n, None);
        }
    }

    fn mark_label(&mut self, n: NodeIdx, bytes: Option<Range<usize>>) {
        if let Some(h) = self.rows.handlers.get_mut(&n)
            && h.selected != bytes
        {
            h.selected = bytes;
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    fn label_cursor(&mut self, n: NodeIdx, point: [f32; 2]) -> usize {
        let padding = self.layout_of(n).padding;
        let data = &self.rows.text[&n];
        self.text.for_selection(data, self.styles.t(data.style));
        Cursor::from_point(
            &self.text.scratch,
            point[0] - padding[0],
            point[1] - padding[1],
        )
        .index()
    }

    fn select_labels(&mut self, group: NodeIdx, n: NodeIdx, point: [f32; 2], travel: [f32; 2]) {
        let labels = self.selectable_labels(group);
        let Some(anchor) = labels.iter().position(|&id| id == n) else {
            return;
        };
        let [x, y] = self.pos_in(n, group);
        let (x, y) = (x + point[0] + travel[0], y + point[1] + travel[1]);
        let distance = |id| {
            let [a, b] = self.pos_in(id, group);
            let size = self.rows.lbox[id as usize];
            (y - y.clamp(b, b + size.h)).abs() * 10000. + (x - x.clamp(a, a + size.w)).abs()
        };
        let Some((end, &last)) = labels
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(**a).total_cmp(&distance(**b)))
        else {
            return;
        };
        let [a, b] = self.pos_in(last, group);
        let from = (anchor, self.label_cursor(n, point));
        let to = (end, self.label_cursor(last, [x - a, y - b]));
        let (from, to) = (from.min(to), from.max(to));
        for (i, id) in labels.into_iter().enumerate() {
            let lo = if i == from.0 { from.1 } else { 0 };
            let hi = if i == to.0 {
                to.1
            } else {
                self.rows.text[&id].text.len()
            };
            self.mark_label(id, (i >= from.0 && i <= to.0 && lo < hi).then_some(lo..hi));
        }
    }
}
