//! The terminal grid (`05b` §8, `02c` §7.2 "Terminal").
//!
//! An emulator on its own thread writes a grid of cells (a character, its colours, its
//! attributes) under a lock and tells Content that something changed — once, until Content has
//! read it ([`TermShared::write`]). Content, in a turn and at most once per frame interval, takes
//! the rows that changed and how far the screen scrolled: a scroll moves the rows that exist (a
//! new order, so a property write each) and only the rows that came in are laid out and encoded.
//! A row is one monospace line (a table lookup per cell, no shaping) with its background runs,
//! underlines and the cursor. How much a program prints changes how much the emulator parses,
//! never how often the terminal is drawn. A terminal no view shows is still written — the program
//! never blocks — and never encoded.

use crate::reactive::{RtExt, ScopeId};
use crate::rows::{dirty, NodeIdx, NodeKind, TextData, TextSource};
use crate::style::{Dir, LayoutStyle, Sizing, TextStyle, TextStyleId, Visual};
use crate::text::{Mono, Spans};
use crate::world::World;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A cell's attributes.
pub mod cell_flags {
    pub const BOLD: u8 = 1;
    pub const UNDERLINE: u8 = 2;
    pub const ITALIC: u8 = 4;
    /// The first cell of a wide character (`text::is_wide`); the next is its spacer.
    pub const WIDE: u8 = 8;
    /// The second cell of a wide character: it draws nothing of its own.
    pub const SPACER: u8 = 16;
}

/// The most rows and columns a terminal grid has.
pub const MAX_SIDE: u16 = 1024;

/// The shortest time between two reads of one terminal: what an emulator writes faster is folded
/// into the next read (a flood is drawn at the monitor's rate, not the program's).
pub const TERM_FRAME_NS: u64 = 8_000_000;

/// One cell of a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub flags: u8,
}

impl Cell {
    pub const fn blank(fg: u32, bg: u32) -> Cell {
        Cell { ch: ' ', fg, bg, flags: 0 }
    }
}

/// The screen an emulator writes: `rows` rows of `cols` cells. Scrolling the whole screen up turns
/// a ring (nothing is copied) and is counted, so Content moves its rows rather than drawing them
/// again; a scroll region's rows are copied and drawn again.
#[derive(Clone, Debug)]
pub struct Grid {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    /// Ring index of screen row 0.
    top: u16,
    dirty: Vec<bool>,
    scrolled: u32,
    resized: bool,
    pub cursor: (u16, u16),
    pub cursor_visible: bool,
    /// The empty cell: the default colours.
    pub blank: Cell,
}

impl Grid {
    pub fn new(cols: u16, rows: u16, blank: Cell) -> Grid {
        let (cols, rows) = (cols.clamp(1, MAX_SIDE), rows.clamp(1, MAX_SIDE));
        Grid { cols, rows, cells: vec![blank; cols as usize * rows as usize], top: 0, dirty: vec![true; rows as usize], scrolled: 0, resized: true, cursor: (0, 0), cursor_visible: true, blank }
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    fn start(&self, row: u16) -> usize {
        ((self.top as usize + row as usize) % self.rows as usize) * self.cols as usize
    }

    /// Screen row `row`.
    pub fn row(&self, row: u16) -> &[Cell] {
        let s = self.start(row.min(self.rows - 1));
        &self.cells[s..s + self.cols as usize]
    }

    /// Screen row `row`, to write; it is drawn again.
    pub fn row_mut(&mut self, row: u16) -> &mut [Cell] {
        let row = row.min(self.rows - 1);
        self.dirty[row as usize] = true;
        let s = self.start(row);
        let cols = self.cols as usize;
        &mut self.cells[s..s + cols]
    }

    pub fn cell(&self, row: u16, col: u16) -> Cell {
        self.row(row)[col.min(self.cols - 1) as usize]
    }

    pub fn set(&mut self, row: u16, col: u16, cell: Cell) {
        if row < self.rows && col < self.cols {
            self.row_mut(row)[col as usize] = cell;
        }
    }

    /// Blanks columns `cols` of screen row `row`.
    pub fn clear(&mut self, row: u16, cols: Range<u16>) {
        if row >= self.rows {
            return;
        }
        let blank = self.blank;
        let n = self.cols;
        let r = self.row_mut(row);
        for c in cols.start.min(n)..cols.end.min(n) {
            r[c as usize] = blank;
        }
    }

    /// The whole screen moves up `n` rows; `n` empty rows come in at the bottom.
    pub fn scroll_up(&mut self, n: u16) {
        let n = n.min(self.rows);
        let cols = self.cols as usize;
        for _ in 0..n {
            let s = self.start(0);
            self.cells[s..s + cols].fill(self.blank);
            self.top = (self.top + 1) % self.rows;
            self.dirty.rotate_left(1);
            if let Some(d) = self.dirty.last_mut() {
                *d = true;
            }
        }
        self.scrolled += n as u32;
    }

    /// Rows `region` move up `n` rows (a scroll region, or the screen when it is the whole
    /// screen); empty rows come in at its bottom.
    pub fn scroll_region_up(&mut self, region: Range<u16>, n: u16) {
        let (a, b) = (region.start.min(self.rows), region.end.min(self.rows));
        if a == 0 && b == self.rows {
            return self.scroll_up(n);
        }
        let n = n.min(b.saturating_sub(a));
        for r in a..b {
            if r + n < b {
                let src: Vec<Cell> = self.row(r + n).to_vec();
                self.row_mut(r).copy_from_slice(&src);
            } else {
                self.clear(r, 0..self.cols);
            }
        }
    }

    /// Rows `region` move down `n` rows; empty rows come in at its top.
    pub fn scroll_region_down(&mut self, region: Range<u16>, n: u16) {
        let (a, b) = (region.start.min(self.rows), region.end.min(self.rows));
        let n = n.min(b.saturating_sub(a));
        for r in (a..b).rev() {
            if r >= a + n {
                let src: Vec<Cell> = self.row(r - n).to_vec();
                self.row_mut(r).copy_from_slice(&src);
            } else {
                self.clear(r, 0..self.cols);
            }
        }
    }

    /// A new size: what fits is kept from the top-left; everything is drawn again.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.clamp(1, MAX_SIDE), rows.clamp(1, MAX_SIDE));
        if cols == self.cols && rows == self.rows {
            return;
        }
        let mut g = Grid::new(cols, rows, self.blank);
        for r in 0..rows.min(self.rows) {
            let src = self.row(r);
            let n = cols.min(self.cols) as usize;
            g.row_mut(r)[..n].copy_from_slice(&src[..n]);
        }
        g.cursor = (self.cursor.0.min(rows - 1), self.cursor.1.min(cols - 1));
        g.cursor_visible = self.cursor_visible;
        *self = g;
    }

    /// Everything is drawn again (a view came, a theme changed).
    pub fn mark_all(&mut self) {
        self.dirty.iter_mut().for_each(|d| *d = true);
    }
}

/// What Content takes from a grid in a turn.
struct Taken {
    rows: Vec<(u16, Vec<Cell>)>,
    scrolled: u32,
    cursor: Option<(u16, u16)>,
    size: (u16, u16),
    blank: Cell,
}

/// A grid an emulator thread writes and Content reads.
#[derive(Debug)]
pub struct TermShared {
    grid: Mutex<Grid>,
    changed: AtomicBool,
    wake: Mutex<Option<Arc<lince_wire::Wake>>>,
}

impl TermShared {
    pub fn new(grid: Grid) -> Arc<TermShared> {
        Arc::new(TermShared { grid: Mutex::new(grid), changed: AtomicBool::new(true), wake: Mutex::new(None) })
    }

    /// Writes the grid (the emulator's side), then tells Content — once, until it has read it.
    pub fn write<R>(&self, f: impl FnOnce(&mut Grid) -> R) -> R {
        let r = match self.grid.lock() {
            Ok(mut g) => f(&mut g),
            Err(p) => f(&mut p.into_inner()),
        };
        if !self.changed.swap(true, Ordering::AcqRel)
            && let Ok(w) = self.wake.lock()
            && let Some(w) = w.as_ref()
        {
            w.notify();
        }
        r
    }

    /// Reads the grid.
    pub fn read<R>(&self, f: impl FnOnce(&Grid) -> R) -> R {
        match self.grid.lock() {
            Ok(g) => f(&g),
            Err(p) => f(&p.into_inner()),
        }
    }

    /// Whether something was written since Content last read it.
    pub fn changed(&self) -> bool {
        self.changed.load(Ordering::Acquire)
    }

    fn take(&self) -> Option<Taken> {
        if !self.changed.swap(false, Ordering::AcqRel) {
            return None;
        }
        let mut g = match self.grid.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let mut rows = Vec::new();
        for r in 0..g.rows {
            if g.dirty[r as usize] {
                rows.push((r, g.row(r).to_vec()));
                g.dirty[r as usize] = false;
            }
        }
        let t = Taken { rows, scrolled: if g.resized { 0 } else { g.scrolled }, cursor: g.cursor_visible.then_some(g.cursor), size: (g.cols, g.rows), blank: g.blank };
        g.scrolled = 0;
        g.resized = false;
        Some(t)
    }
}

/// What a monospace line draws besides its glyphs (a terminal row's backgrounds, underlines and
/// cursor), by column; in `World::mono_decor`, by text node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MonoDecor {
    /// (first column, end column, colour), under the glyphs.
    pub backgrounds: Vec<(u32, u32, u32)>,
    /// (first column, end column, colour), over them.
    pub underlines: Vec<(u32, u32, u32)>,
    /// A block over this column.
    pub cursor: Option<(u32, u32)>,
}

/// A terminal's view (by its node, in `World::terms`).
pub struct TermView {
    shared: Arc<TermShared>,
    style: TextStyleId,
    line_h: f32,
    /// A row's width: the grid's columns in cells.
    row_w: f32,
    /// The scope the rows are made in (each row in a scope of its own under it).
    scope: ScopeId,
    /// Row nodes, their text nodes and their scopes, in screen order.
    rows: Vec<(NodeIdx, NodeIdx, ScopeId)>,
    cursor: Option<(u16, u16)>,
    last_take: u64,
}

impl TermView {
    /// Rows it shows.
    pub fn rows_len(&self) -> usize {
        self.rows.len()
    }

    /// The grid it shows.
    pub fn shared(&self) -> &Arc<TermShared> {
        &self.shared
    }
}

/// Counters of the terminals (the flood check counts rows encoded per read).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TermStats {
    pub reads: u64,
    pub rows_filled: u64,
    pub rows_moved: u64,
}

/// Screen row `k` of a terminal: its place in the view.
fn row_style(row_w: f32, line_h: f32, k: usize) -> LayoutStyle {
    let mut l = LayoutStyle::row().w(Sizing::Fixed(row_w.max(1.0))).h(Sizing::Fixed(line_h));
    l.free_pos = [0.0, k as f32 * line_h];
    l
}

/// A terminal row as a line: its text, its colours, its decorations.
fn row_line(cells: &[Cell], blank: Cell, cursor: Option<u16>) -> (Arc<str>, Option<Spans>, MonoDecor) {
    let mut s = String::with_capacity(cells.len());
    let mut spans: Vec<(Range<usize>, u32)> = Vec::new();
    let mut decor = MonoDecor::default();
    let push = |v: &mut Vec<(u32, u32, u32)>, a: u32, b: u32, c: u32| match v.last_mut() {
        Some(l) if l.1 == a && l.2 == c => l.1 = b,
        _ => v.push((a, b, c)),
    };
    for (col, cell) in cells.iter().enumerate() {
        if cell.flags & cell_flags::SPACER != 0 {
            continue;
        }
        let col = col as u32;
        let w = if cell.flags & cell_flags::WIDE != 0 { 2 } else { 1 };
        let b0 = s.len();
        s.push(if cell.ch == '\0' || cell.ch.is_control() { ' ' } else { cell.ch });
        if cell.fg != blank.fg && cell.ch != ' ' {
            match spans.last_mut() {
                Some((r, c)) if r.end == b0 && *c == cell.fg => r.end = s.len(),
                _ => spans.push((b0..s.len(), cell.fg)),
            }
        }
        if cell.bg != blank.bg {
            push(&mut decor.backgrounds, col, col + w, cell.bg);
        }
        if cell.flags & cell_flags::UNDERLINE != 0 {
            push(&mut decor.underlines, col, col + w, cell.fg);
        }
    }
    if let Some(c) = cursor {
        decor.cursor = Some((c as u32, blank.fg));
    }
    // Trailing blanks draw nothing.
    let trimmed = s.trim_end_matches(' ').len();
    s.truncate(trimmed);
    (Arc::from(s), (!spans.is_empty()).then(|| Arc::from(spans)), decor)
}

impl World {
    /// A terminal under `parent` that shows `shared`'s grid, in `style` (a monospace face; its
    /// colour is the default foreground, `v.fill` the default background). One row node per grid
    /// row, each a monospace line; the emulator's writes wake Content.
    pub fn terminal(&mut self, parent: NodeIdx, l: LayoutStyle, v: Visual, shared: Arc<TermShared>, style: TextStyle) -> NodeIdx {
        // Rows stand at their own positions, so a scroll moves them without a new order.
        let view = self.owner_node(parent, NodeKind::Box, LayoutStyle { dir: Dir::Free, ..l }, v);
        if let (Some(w), Ok(mut slot)) = (self.wake.clone(), shared.wake.lock()) {
            *slot = Some(w);
        }
        let line_h = (style.size * style.line_height).round().max(1.0);
        let ts = self.styles.intern_text(style);
        let here = self.current_scope();
        let scope = self.new_scope_in(here);
        let row_w = shared.read(|g| g.cols()) as f32 * self.text.cell_width(style.face, style.size);
        self.terms.insert(view, TermView { shared: shared.clone(), style: ts, line_h, row_w, scope, rows: Vec::new(), cursor: None, last_take: 0 });
        let rows = shared.read(|g| g.rows());
        self.term_rows(view, rows);
        // Everything is drawn the first time.
        shared.write(|g| g.mark_all());
        view
    }

    /// Makes `n` row nodes for a terminal view.
    fn term_rows(&mut self, view: NodeIdx, n: u16) {
        let Some((style, line_h, row_w, scope)) = self.terms.get(&view).map(|t| (t.style, t.line_h, t.row_w, t.scope)) else {
            return;
        };
        if !self.rt.scope_alive(scope) {
            return;
        }
        let mut rows = self.terms.get_mut(&view).map(|t| std::mem::take(&mut t.rows)).unwrap_or_default();
        while rows.len() < n as usize {
            let rs = self.new_scope_in(scope);
            let k = rows.len();
            let (row, text) = self.within(rs, |w| {
                let row = w.owner_node(view, NodeKind::Box, row_style(row_w, line_h, k), Visual::NONE);
                let text = w.node(row, NodeKind::Text, LayoutStyle::default(), Visual::NONE);
                w.rows.text.insert(text, TextData { text: Arc::from(""), style, source: TextSource::Bound, layout: None, version: 0, spans: None, mono: Some(Mono { tab: 8, window: (0, u32::MAX) }) });
                (row, text)
            });
            rows.push((row, text, rs));
        }
        while rows.len() > n as usize {
            if let Some((_, _, rs)) = rows.pop() {
                self.dispose(rs);
            }
        }
        if let Some(t) = self.terms.get_mut(&view) {
            t.rows = rows;
        }
    }

    /// Whether a terminal has writes to read now.
    pub(crate) fn terms_due(&self) -> bool {
        let now = lince_wire::now_ns();
        self.terms.values().any(|t| t.shared.changed() && now.saturating_sub(t.last_take) >= self.term_frame_ns)
    }

    /// When the next terminal read is due, if one has writes waiting.
    pub(crate) fn terms_next(&self) -> Option<u64> {
        self.terms.values().filter(|t| t.shared.changed()).map(|t| t.last_take + self.term_frame_ns).min()
    }

    /// Reads what the emulators wrote: rows that scrolled move, rows that changed are filled.
    pub(crate) fn terms_poll(&mut self) {
        if self.terms.is_empty() {
            return;
        }
        let now = lince_wire::now_ns();
        let mut views: Vec<NodeIdx> = self.terms.keys().copied().collect();
        views.sort_unstable();
        for view in views {
            let Some(taken) = self.terms.get(&view).filter(|t| now.saturating_sub(t.last_take) >= self.term_frame_ns).and_then(|t| t.shared.take()) else {
                continue;
            };
            self.term_stats.reads += 1;
            let Some(t) = self.terms.get_mut(&view) else {
                continue;
            };
            t.last_take = now;
            let old_cursor = t.cursor;
            t.cursor = taken.cursor;
            let have = t.rows.len() as u16;
            if have != taken.size.1 {
                self.term_rows(view, taken.size.1);
            }
            // The screen scrolled: the rows at the top go to the bottom, in a new order; they are
            // filled with what came in (the grid marked those rows).
            let n = (taken.scrolled % taken.size.1.max(1) as u32) as usize;
            if n > 0
                && let Some(t) = self.terms.get_mut(&view)
            {
                t.rows.rotate_left(n);
                let (row_w, line_h) = (t.row_w, t.line_h);
                let rows: Vec<NodeIdx> = t.rows.iter().map(|r| r.0).collect();
                // Each row to its new screen row: a new position, so a new transform only.
                for (k, row) in rows.into_iter().enumerate() {
                    let lid = self.styles.intern_layout(row_style(row_w, line_h, k));
                    self.rows.lstyle[row as usize] = lid;
                    self.rows.mark(row, dirty::PLACE);
                }
                self.rows.mark(view, dirty::PLACE | dirty::MEASURE);
                let item = self.rows.item[view as usize];
                self.layout_dirty.insert(item);
                self.term_stats.rows_moved += taken.size.1 as u64 - n as u64;
            }
            let Some(rows) = self.terms.get(&view).map(|t| t.rows.clone()) else {
                continue;
            };
            let mut filled: Vec<u16> = Vec::new();
            for (r, cells) in &taken.rows {
                let Some(&(_, text, _)) = rows.get(*r as usize) else {
                    continue;
                };
                let cur = taken.cursor.filter(|c| c.0 == *r).map(|c| c.1);
                let (s, spans, decor) = row_line(cells, taken.blank, cur);
                self.set_rich_text(text, s, spans);
                self.set_mono_decor(text, decor);
                self.term_stats.rows_filled += 1;
                filled.push(*r);
            }
            // The cursor left a row nothing wrote: that row loses its block.
            if let Some((r, _)) = old_cursor
                && old_cursor != taken.cursor
                && !filled.contains(&r)
                && let Some(&(_, text, _)) = rows.get(r as usize)
            {
                let mut d = self.mono_decor.get(&text).cloned().unwrap_or_default();
                d.cursor = None;
                self.set_mono_decor(text, d);
            }
            if let Some((r, c)) = taken.cursor
                && Some((r, c)) != old_cursor
                && !filled.contains(&r)
                && let Some(&(_, text, _)) = rows.get(r as usize)
            {
                let mut d = self.mono_decor.get(&text).cloned().unwrap_or_default();
                d.cursor = Some((c as u32, taken.blank.fg));
                self.set_mono_decor(text, d);
            }
        }
    }

    fn set_mono_decor(&mut self, text: NodeIdx, d: MonoDecor) {
        if self.mono_decor.get(&text) == Some(&d) {
            return;
        }
        if d == MonoDecor::default() {
            self.mono_decor.remove(&text);
        } else {
            self.mono_decor.insert(text, d);
        }
        self.paint_dirty.insert(self.rows.boundary[text as usize]);
    }

    /// The text a terminal shows on screen row `row` (tests, the accessibility tree).
    pub fn term_row_text(&self, view: NodeIdx, row: u16) -> Option<Arc<str>> {
        let t = self.terms.get(&view)?;
        let &(_, text, _) = t.rows.get(row as usize)?;
        self.rows.text.get(&text).map(|t| t.text.clone())
    }

    /// The row node that shows screen row `row`.
    pub fn term_row_node(&self, view: NodeIdx, row: u16) -> Option<NodeIdx> {
        self.terms.get(&view)?.rows.get(row as usize).map(|r| r.0)
    }
}
