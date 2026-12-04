//! The code view (`05b` §7, `05ae` B, `02c` §7.2 "Code editor"). Lines of one height in a
//! virtual list, each a monospace line on a grid of cells (column ↔ x is arithmetic, nothing is
//! shaped beyond one character, once) with its colour spans, a caret and a selection. Only the
//! lines in view and a margin exist.
//!
//! The text is the component's: a rope, its undo, its syntax worker. The view asks for a line when the
//! line comes into view, and when the component says it changed ([`World::code_edit`]); so a keystroke
//! inside a line lays out that line only, and colours that arrive from a worker a frame later
//! paint the lines they cover again.

use crate::list::{ListDef, RowBuilder};
use crate::reactive::{RtExt, Signal};
use crate::rows::{NodeIdx, NodeKind, Role, Semantics, TextData, TextSource, dirty};
use crate::style::{LayoutStyle, Sizing, TextStyle, TextStyleId, Visual};
use crate::text::{Mono, Spans};
use crate::world::World;
use lince_wire::{CursorShape, Mods};
use rustc_hash::FxHashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Line `i` of the text: its characters without the line break, and its colour spans (byte
/// ranges of the line).
pub type LineFn = Rc<dyn Fn(&mut World, u32) -> (Arc<str>, Option<Spans>)>;

/// A press on line `line` at column `col` (the nearest cell boundary): (world, view, line, col,
/// clicks, mods). `text::mono_byte` turns the column into a byte of the line.
pub type CodePressFn = Rc<dyn Fn(&mut World, NodeIdx, u32, u32, u8, Mods)>;

/// What a code view shows.
pub struct CodeDef {
    /// Lines in the text.
    pub count: u32,
    /// A monospace face; the line height is `size × line_height`, rounded to whole pixels so rows
    /// move in whole pixels (the text stays on the exact path while it scrolls).
    pub style: TextStyle,
    /// Tab stops every this many columns.
    pub tab: u8,
    pub on_press: Option<CodePressFn>,
}

/// The caret and the selection of a code view, as (line, column).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeMarks {
    pub caret: Option<(u32, u32)>,
    /// The other end of the selection; the caret is one end.
    pub anchor: Option<(u32, u32)>,
}

/// The caret and the selection on one line, in columns: what the line draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineMarks {
    pub caret: Option<u32>,
    /// Selected columns; an end of `u32::MAX` runs to the end of the line and one cell past it
    /// (the line break is selected).
    pub selection: Option<(u32, u32)>,
}

impl CodeMarks {
    /// What line `i` draws of these marks.
    pub fn on_line(&self, i: u32) -> LineMarks {
        let caret = self.caret.filter(|c| c.0 == i).map(|c| c.1);
        let selection = match (self.caret, self.anchor) {
            (Some(a), Some(b)) if a != b => {
                let (s, e) = if a <= b { (a, b) } else { (b, a) };
                if i < s.0 || i > e.0 {
                    None
                } else {
                    let from = if i == s.0 { s.1 } else { 0 };
                    let to = if i == e.0 { e.1 } else { u32::MAX };
                    (from < to).then_some((from, to))
                }
            }
            _ => None,
        };
        LineMarks { caret, selection }
    }
}

/// A code view's state (by its list node, in `World::code_views`).
pub struct CodeView {
    line: LineFn,
    style: TextStyleId,
    pub mono: Mono,
    pub marks: CodeMarks,
    /// Logical px per line.
    pub line_h: f32,
    on_press: Option<CodePressFn>,
    /// Row root → its line's text node and the tick that asks for the line again.
    rows: FxHashMap<NodeIdx, (NodeIdx, Signal<u32>)>,
    /// The width of the line numbers before each line (the old IDE's gutter); 0: none.
    gutter: f32,
}

/// Counters of the code views (the keystroke check counts lines laid out per edit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeStats {
    /// Lines asked of the component (a line coming into view, or changed).
    pub lines_read: u64,
}

impl World {
    /// How code view `view` reads its lines (tests: what a component would draw on a line).
    pub fn code_line_fn(&self, view: NodeIdx) -> Option<LineFn> {
        self.code_views.get(&view).map(|c| c.line.clone())
    }

    /// A code view under `parent`: `def.count` lines, each read through `line` when it comes into
    /// view and laid out on a grid of cells in `def.style` (a monospace face). Returns the view, a
    /// list node: a component edits through it by giving it focus, a key handler and a text handler
    /// (`rows::Handlers`), and tells it what changed with [`World::code_edit`].
    pub fn code_view(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        def: CodeDef,
        line: LineFn,
    ) -> NodeIdx {
        let line_h = (def.style.size * def.style.line_height).round().max(1.0);
        let ts = self.styles.intern_text_fixed(def.style);
        let mono = Mono {
            tab: def.tab.max(1),
            window: (0, u32::MAX),
        };
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(line_h)),
                Visual::NONE,
            );
            let gutter = w.code_views.get(&list).map_or(0.0, |c| c.gutter);
            let number = (gutter > 0.0).then(|| {
                let n = w.node(
                    row,
                    NodeKind::Text,
                    LayoutStyle::default().w(Sizing::Fixed(gutter)),
                    Visual::NONE,
                );
                w.rows.text.insert(
                    n,
                    TextData {
                        text: Arc::from(""),
                        style: ts,
                        source: TextSource::Bound,
                        layout: None,
                        version: 0,
                        spans: None,
                        faces: None,
                        mono: None,
                    },
                );
                n
            });
            let text = w.node(row, NodeKind::Text, LayoutStyle::default(), Visual::NONE);
            let mono = w.code_views.get(&list).map_or(mono, |c| c.mono);
            w.rows.text.insert(
                text,
                TextData {
                    text: Arc::from(""),
                    style: ts,
                    source: TextSource::Bound,
                    layout: None,
                    version: 0,
                    spans: None,
                    faces: None,
                    mono: Some(mono),
                },
            );
            w.rows.semantics.insert(
                text,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let tick = w.signal(0u32);
            if let Some(c) = w.code_views.get_mut(&list) {
                c.rows.insert(row, (text, tick));
            }
            let h = w.rows.handlers.entry(row).or_default();
            h.cursor = CursorShape::Text;
            h.press = Some(Rc::new(
                move |w: &mut World, row: NodeIdx, p: [f32; 2], clicks: u8, mods: Mods| {
                    w.code_press(list, row, p, clicks, mods)
                },
            ));
            w.effect(move |w| {
                let i = w.get(index);
                let _ = w.get(tick);
                w.untrack(|w| w.code_fill(list, text, i));
            });
            if let Some(n) = number {
                w.effect(move |w| {
                    let i = w.get(index);
                    w.untrack(|w| w.set_text(n, Arc::from((i + 1).to_string())));
                });
            }
            row
        });
        let list = self.list(
            parent,
            l,
            v,
            ListDef {
                count: def.count,
                row_h: line_h,
                estimate: None,
            },
            build,
        );
        self.code_views.insert(
            list,
            CodeView {
                line,
                style: ts,
                mono,
                marks: CodeMarks::default(),
                line_h,
                on_press: def.on_press,
                rows: FxHashMap::default(),
                gutter: 0.0,
            },
        );
        list
    }

    /// Gives code view `view` a gutter `width` px wide with each line's number (the old IDE's);
    /// call it when the view is made, before its rows are laid out.
    pub fn code_gutter(&mut self, view: NodeIdx, width: f32) {
        if let Some(c) = self.code_views.get_mut(&view) {
            c.gutter = width.max(0.0);
        }
    }

    /// Lines `first..first + removed` of a code view's text were replaced by `inserted` lines,
    /// and it has `count` lines now. The lines that show and changed are read again: one line for
    /// a keystroke inside a line; every line from `first` on when lines came or went (they moved).
    /// Colours from a worker for lines `a..b`: `code_edit(view, a, b - a, b - a, count)`.
    pub fn code_edit(
        &mut self,
        view: NodeIdx,
        first: u32,
        removed: u32,
        inserted: u32,
        count: u32,
    ) {
        if removed != inserted {
            self.list_splice(view, first, removed, inserted);
            self.set_list_count(view, count);
            return;
        }
        self.set_list_count(view, count);
        for (_, tick) in self.code_rows_in(view, first, first.saturating_add(inserted)) {
            let v = self.peek(tick).unwrap_or(0);
            self.set(tick, v.wrapping_add(1));
        }
    }

    /// Moves a code view's caret and selection; the lines whose marks change are drawn again.
    pub fn code_set_marks(&mut self, view: NodeIdx, marks: CodeMarks) {
        let Some(c) = self.code_views.get_mut(&view) else {
            return;
        };
        if c.marks == marks {
            return;
        }
        c.marks = marks;
        for (i, text, _) in self.code_rows(view) {
            self.set_line_marks(text, marks.on_line(i));
        }
    }

    /// The columns a code view shows from `first` on, `cols` of them: a long line is laid out only
    /// there (`05b` §7: a line of 50,000 characters costs its window, not its length).
    pub fn code_columns(&mut self, view: NodeIdx, first: u32, cols: u32) {
        let window = (first, first.saturating_add(cols).saturating_add(1));
        let Some(c) = self.code_views.get_mut(&view) else {
            return;
        };
        if c.mono.window == window {
            return;
        }
        c.mono.window = window;
        let mono = c.mono;
        for (_, text, _) in self.code_rows(view) {
            if let Some(td) = self.rows.text.get_mut(&text) {
                td.mono = Some(mono);
                td.layout = None;
                td.version = td.version.wrapping_add(1);
            }
            let item = self.rows.item[text as usize];
            self.rows.mark(text, dirty::MEASURE);
            self.layout_dirty.insert(item);
            self.paint_dirty.insert(self.rows.boundary[text as usize]);
        }
    }

    /// Moves the columns a code view shows so column `col` of a line shows, with `margin` columns
    /// to spare on either side (the caret at the end of a long line, Home, End): the first column
    /// and the count follow the view's width (C-87). Returns whether the columns moved.
    pub fn code_reveal_col(&mut self, view: NodeIdx, col: u32, margin: u32) -> bool {
        let Some(c) = self.code_views.get(&view) else {
            return false;
        };
        let st = *self.styles.t(c.style);
        let (first, end) = c.mono.window;
        let cw = self.text.cell_width(st.face, st.size).max(1.0);
        let b = self.rows.lbox[view as usize];
        let l = self.layout_of(view);
        let cols = (((b.w - l.padding[0] - l.padding[2]).max(cw)) / cw)
            .floor()
            .max(1.0) as u32;
        let margin = margin.min(cols / 3);
        let shown = if end == u32::MAX {
            cols
        } else {
            end.saturating_sub(first).saturating_sub(1).max(1)
        };
        let mut next = first;
        if col < first.saturating_add(margin) {
            next = col.saturating_sub(margin);
        } else if col.saturating_add(margin) >= first.saturating_add(cols) {
            next = col
                .saturating_add(margin)
                .saturating_add(1)
                .saturating_sub(cols);
        }
        if next == first && (shown == cols || end == u32::MAX) {
            return false;
        }
        self.code_columns(view, next, cols);
        next != first
    }

    /// The first column a code view shows.
    pub fn code_first_col(&self, view: NodeIdx) -> u32 {
        self.code_views.get(&view).map_or(0, |c| c.mono.window.0)
    }

    /// Scrolls a code view so line `i` shows.
    pub fn code_reveal(&mut self, view: NodeIdx, i: u32) {
        let Some(l) = self.lists.get(&view) else {
            return;
        };
        let h = self.code_views.get(&view).map_or(l.row_h, |c| c.line_h);
        let (top, bottom) = (l.offset, l.offset + self.rows.lbox[view as usize].h);
        let y = i as f32 * h;
        if y < top || y + h > bottom {
            self.list_scroll_to(view, i);
        }
    }

    /// The line a row of a code view shows.
    pub fn code_line_of(&self, view: NodeIdx, row: NodeIdx) -> Option<u32> {
        self.lists
            .get(&view)?
            .rows
            .iter()
            .find(|(_, r)| r.root == row)
            .map(|(i, _)| *i)
    }

    /// The rows that exist (line, text node, tick), in line order.
    fn code_rows(&self, view: NodeIdx) -> Vec<(u32, NodeIdx, Signal<u32>)> {
        let (Some(l), Some(c)) = (self.lists.get(&view), self.code_views.get(&view)) else {
            return Vec::new();
        };
        let mut v: Vec<(u32, NodeIdx, Signal<u32>)> = l
            .rows
            .iter()
            .filter_map(|(i, r)| c.rows.get(&r.root).map(|&(t, s)| (*i, t, s)))
            .collect();
        v.sort_unstable_by_key(|r| r.0);
        v
    }

    fn code_rows_in(&self, view: NodeIdx, first: u32, end: u32) -> Vec<(NodeIdx, Signal<u32>)> {
        self.code_rows(view)
            .into_iter()
            .filter(|r| r.0 >= first && r.0 < end)
            .map(|r| (r.1, r.2))
            .collect()
    }

    /// Fills a row's text node with line `i`: its text, its colours, its marks.
    fn code_fill(&mut self, view: NodeIdx, text: NodeIdx, i: u32) {
        let Some((f, mono, marks)) = self
            .code_views
            .get(&view)
            .map(|c| (c.line.clone(), c.mono, c.marks))
        else {
            return;
        };
        let (t, s) = if i < self.lists.get(&view).map_or(0, |l| l.count) {
            f(self, i)
        } else {
            (Arc::from(""), None)
        };
        self.code_stats.lines_read += 1;
        if let Some(td) = self.rows.text.get_mut(&text)
            && td.mono != Some(mono)
        {
            td.mono = Some(mono);
            td.layout = None;
        }
        self.set_rich_text(text, t, s);
        self.set_line_marks(text, marks.on_line(i));
    }

    fn set_line_marks(&mut self, text: NodeIdx, m: LineMarks) {
        let old = self.line_marks.get(&text).copied().unwrap_or_default();
        if old == m {
            return;
        }
        if m == LineMarks::default() {
            self.line_marks.remove(&text);
        } else {
            self.line_marks.insert(text, m);
        }
        self.paint_dirty.insert(self.rows.boundary[text as usize]);
    }

    fn code_press(&mut self, view: NodeIdx, row: NodeIdx, p: [f32; 2], clicks: u8, mods: Mods) {
        let Some(line) = self.code_line_of(view, row) else {
            return;
        };
        let Some((f, style, w0, gutter)) = self
            .code_views
            .get(&view)
            .and_then(|c| Some((c.on_press.clone()?, c.style, c.mono.window.0, c.gutter)))
        else {
            return;
        };
        let st = *self.styles.t(style);
        let cw = self.text.cell_width(st.face, st.size).max(1e-3);
        let col = w0 + ((p[0] - gutter).max(0.0) / cw).round() as u32;
        f(self, view, line, col, clicks, mods);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_over_lines_marks_each_line_between() {
        let m = CodeMarks {
            caret: Some((3, 2)),
            anchor: Some((1, 5)),
        };
        assert_eq!(m.on_line(0), LineMarks::default());
        assert_eq!(
            m.on_line(1),
            LineMarks {
                caret: None,
                selection: Some((5, u32::MAX))
            }
        );
        assert_eq!(
            m.on_line(2),
            LineMarks {
                caret: None,
                selection: Some((0, u32::MAX))
            }
        );
        assert_eq!(
            m.on_line(3),
            LineMarks {
                caret: Some(2),
                selection: Some((0, 2))
            }
        );
        let c = CodeMarks {
            caret: Some((4, 0)),
            anchor: None,
        };
        assert_eq!(
            c.on_line(4),
            LineMarks {
                caret: Some(0),
                selection: None
            }
        );
        let e = CodeMarks {
            caret: Some((2, 0)),
            anchor: Some((1, 3)),
        };
        assert_eq!(
            e.on_line(2),
            LineMarks {
                caret: Some(0),
                selection: None
            }
        );
    }
}
