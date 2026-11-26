//! The terminal grid (`05b` §8, `02c` §7.2 "Terminal").
//!
//! An emulator on its own thread parses a program's output into a [`Grid`] of its own — no lock
//! is held while it parses — and publishes what changed into the terminal's shared screen
//! ([`TermShared::publish`]): the lock is held for the copy of the changed rows only, never while
//! parsing, so Content's take is bounded and never waits behind a flood. It publishes after a
//! piece once Content has taken the last publication, and before it waits for more output, so a
//! flood is copied at most once per frame; and it wakes Content once, until Content has taken it.
//!
//! Every row of the shared screen carries the number of the publication that last wrote it, so a
//! view takes exactly what changed since its own last take and a view made later takes
//! everything. Content takes once per presented frame of an output that shows the terminal at
//! Live: a view with something new asks the Stage for its item's next frame
//! (`ShellRequest::FrameRequest`), which the Stage answers with `UiEvent::Frame` at most once per
//! vblank and holds while no output shows the item at Live; the take is made in the turn of the
//! answer. A view keeps a copy of the screen in the same ring as the shared one, and
//! one row node per ring row: a scroll of the whole screen turns the ring, so the rows Content
//! has move (a transform each, whole pixels) and only the rows that came in are copied and
//! encoded. A row's prims come straight from its cells: one rectangle per run of a background
//! colour, one glyph per cell through a table from (character, style) to a glyph slot
//! ([`crate::text::CellTable`]); no string, no shaping, no text layout. How much a program prints
//! changes how much the emulator parses, never how often the terminal is drawn. A terminal no view
//! shows at Live is still written — the program never blocks — and never taken or encoded.

use crate::reactive::{RtExt, ScopeId};
use crate::rows::{dirty, NodeIdx, NodeKind};
use crate::style::{Dir, LayoutStyle, LayoutStyleId, Sizing, TextStyle, TextStyleId, Visual};
use crate::world::World;
use lince_wire::geom::Rect;
use lince_wire::gpu::{Kind, Prim, StyleId};
use lince_wire::{ItemId, Lod};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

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

impl Default for Cell {
    fn default() -> Cell {
        Cell::blank(0, 0)
    }
}

/// A screen of `rows` rows of `cols` cells: the one an emulator writes, and the shared one it
/// publishes into. Scrolling the whole screen up turns a ring (nothing is copied) and is counted,
/// so whoever takes the changes moves rows rather than drawing them again; a scroll region's rows
/// are copied and drawn again. What changed since the last publication is kept: the rows written
/// (they move with the ring), the lines scrolled, a new size.
#[derive(Clone, Debug)]
pub struct Grid {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    /// Ring index of screen row 0.
    top: u16,
    /// Screen rows written since the last publication.
    dirty: Vec<bool>,
    /// Lines the whole screen scrolled since the last publication.
    scrolled: u32,
    resized: bool,
    /// Something was written, scrolled or resized since the last publication.
    touched: bool,
    /// The cursor as last published.
    sent_cursor: ((u16, u16), bool),
    pub cursor: (u16, u16),
    pub cursor_visible: bool,
    /// The empty cell: the default colours.
    pub blank: Cell,
}

impl Grid {
    pub fn new(cols: u16, rows: u16, blank: Cell) -> Grid {
        let (cols, rows) = (cols.clamp(1, MAX_SIDE), rows.clamp(1, MAX_SIDE));
        Grid { cols, rows, cells: vec![blank; cols as usize * rows as usize], top: 0, dirty: vec![true; rows as usize], scrolled: 0, resized: true, touched: true, sent_cursor: ((u16::MAX, u16::MAX), false), cursor: (0, 0), cursor_visible: true, blank }
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    #[inline]
    fn start(&self, row: u16) -> usize {
        ((self.top as usize + row as usize) % self.rows as usize) * self.cols as usize
    }

    /// Screen row `row`.
    pub fn row(&self, row: u16) -> &[Cell] {
        let s = self.start(row.min(self.rows - 1));
        &self.cells[s..s + self.cols as usize]
    }

    /// Screen row `row`, to write; it is published again.
    pub fn row_mut(&mut self, row: u16) -> &mut [Cell] {
        let row = row.min(self.rows - 1);
        self.dirty[row as usize] = true;
        self.touched = true;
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
        let (a, b) = (cols.start.min(n) as usize, cols.end.min(n) as usize);
        if a < b {
            self.row_mut(row)[a..b].fill(blank);
        }
    }

    /// The whole screen moves up `n` rows; `n` empty rows come in at the bottom. The ring turns:
    /// no row is copied.
    pub fn scroll_up(&mut self, n: u16) {
        if n == 0 {
            return;
        }
        let rows = self.rows as usize;
        let cols = self.cols as usize;
        let k = (n as usize).min(rows);
        // The rows that leave at the top come back, empty, at the bottom.
        for r in 0..k {
            let s = self.start(r as u16);
            let blank = self.blank;
            self.cells[s..s + cols].fill(blank);
        }
        self.top = ((self.top as usize + n as usize) % rows) as u16;
        self.dirty.rotate_left(k % rows);
        for d in &mut self.dirty[rows - k..] {
            *d = true;
        }
        self.scrolled = self.scrolled.saturating_add(n as u32);
        self.touched = true;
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
                self.copy_row(r + n, r);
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
                self.copy_row(r - n, r);
            } else {
                self.clear(r, 0..self.cols);
            }
        }
    }

    /// Copies screen row `from` over screen row `to`.
    fn copy_row(&mut self, from: u16, to: u16) {
        let (s, d) = (self.start(from), self.start(to));
        let cols = self.cols as usize;
        self.cells.copy_within(s..s + cols, d);
        self.dirty[to as usize] = true;
        self.touched = true;
    }

    /// A new size: what fits is kept from the top-left; everything is published again.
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

    /// Everything is published again.
    pub fn mark_all(&mut self) {
        self.dirty.iter_mut().for_each(|d| *d = true);
        self.touched = true;
    }

    /// Whether anything changed since the last publication (the cursor included).
    pub fn changed(&self) -> bool {
        self.touched || (self.cursor, self.cursor_visible) != self.sent_cursor
    }

    /// Takes `src`'s changes since its last publication into this grid and clears them in `src`:
    /// its scroll turns this ring the same way, its written rows are copied, a new size copies
    /// everything. The cost is the rows that changed.
    fn take_changes_from(&mut self, src: &mut Grid) {
        let cursor = (src.cursor, src.cursor_visible);
        if src.resized || src.cols != self.cols || src.rows != self.rows {
            self.cols = src.cols;
            self.rows = src.rows;
            self.cells.clear();
            for r in 0..src.rows {
                self.cells.extend_from_slice(src.row(r));
            }
            self.top = 0;
            self.dirty.clear();
            self.dirty.resize(src.rows as usize, true);
            self.scrolled = 0;
            self.resized = true;
        } else {
            if src.scrolled > 0 {
                // A screen that scrolled by more than its height came in whole (every row is
                // marked); the ring still turns by what scrolled.
                let rows = self.rows as u32;
                let n = if src.scrolled >= rows { rows + src.scrolled % rows } else { src.scrolled };
                self.scroll_up(n as u16);
            }
            let cols = self.cols as usize;
            for r in 0..src.rows {
                if src.dirty[r as usize] {
                    let (s, d) = (src.start(r), self.start(r));
                    self.cells[d..d + cols].copy_from_slice(&src.cells[s..s + cols]);
                    self.dirty[r as usize] = true;
                }
            }
        }
        self.cursor = src.cursor;
        self.cursor_visible = src.cursor_visible;
        self.blank = src.blank;
        self.touched = true;
        src.dirty.fill(false);
        src.scrolled = 0;
        src.resized = false;
        src.touched = false;
        src.sent_cursor = cursor;
    }
}

/// The shared screen and, per ring row, the publication that last wrote it.
#[derive(Debug)]
struct Published {
    grid: Grid,
    seqs: Vec<u64>,
    seq: u64,
    /// The publication that last changed the size.
    size_seq: u64,
}

impl Published {
    /// Stamps what the grid changed since the last stamp with a new publication; `None` when
    /// nothing changed.
    fn stamp(&mut self) -> Option<u64> {
        let g = &mut self.grid;
        if !g.changed() {
            return None;
        }
        self.seq += 1;
        if g.resized || self.seqs.len() != g.rows as usize {
            self.seqs.clear();
            self.seqs.resize(g.rows as usize, self.seq);
            self.size_seq = self.seq;
        } else {
            for r in 0..g.rows {
                if g.dirty[r as usize] {
                    self.seqs[(g.top as usize + r as usize) % g.rows as usize] = self.seq;
                }
            }
        }
        g.dirty.fill(false);
        g.scrolled = 0;
        g.resized = false;
        g.touched = false;
        g.sent_cursor = (g.cursor, g.cursor_visible);
        Some(self.seq)
    }
}

/// A terminal's shared screen: an emulator thread publishes into it, Content takes from it.
#[derive(Debug)]
pub struct TermShared {
    screen: Mutex<Published>,
    /// The newest publication's number, read without the lock.
    seq: AtomicU64,
    /// A publication Content has not taken yet. Set under the lock by a publication, cleared under
    /// it by a take: the emulator publishes after a piece only when it is clear, and wakes
    /// Content only when it was.
    fresh: AtomicBool,
    wake: OnceLock<Arc<lince_wire::Wake>>,
}

/// What a view took: whether the screen came whole (a new size or the first take), the ring's
/// top before, the cursor before.
struct Took {
    whole: bool,
    old_top: u16,
    old_cursor: Option<(u16, u16)>,
}

/// Why a view took nothing.
enum NoTake {
    /// Nothing was published since its last take.
    Nothing,
    /// The emulator is publishing right now: Content does not wait, it takes at the next frame.
    Busy,
}

fn locked(m: &Mutex<Published>) -> MutexGuard<'_, Published> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

impl TermShared {
    pub fn new(grid: Grid) -> Arc<TermShared> {
        let rows = grid.rows as usize;
        let mut p = Published { grid, seqs: vec![1; rows], seq: 1, size_seq: 1 };
        p.grid.dirty.fill(false);
        p.grid.scrolled = 0;
        p.grid.resized = false;
        p.grid.touched = false;
        p.grid.sent_cursor = (p.grid.cursor, p.grid.cursor_visible);
        Arc::new(TermShared { screen: Mutex::new(p), seq: AtomicU64::new(1), fresh: AtomicBool::new(false), wake: OnceLock::new() })
    }

    /// Publishes what `grid`, the emulator's own screen, changed since its last publication (the
    /// emulator's side). The lock is held for the copy of the changed rows only; Content is woken
    /// once, until it has taken what was published.
    pub fn publish(&self, grid: &mut Grid) {
        if !grid.changed() {
            return;
        }
        let was_fresh = {
            let mut p = locked(&self.screen);
            p.grid.take_changes_from(grid);
            match p.stamp() {
                Some(seq) => {
                    self.seq.store(seq, Ordering::Release);
                    self.fresh.swap(true, Ordering::AcqRel)
                }
                None => true,
            }
        };
        if !was_fresh && let Some(w) = self.wake.get() {
            w.notify();
        }
    }

    /// Whether Content has taken the newest publication: the emulator publishes again after its
    /// next piece.
    pub fn taken(&self) -> bool {
        !self.fresh.load(Ordering::Acquire)
    }

    /// The newest publication's number.
    pub fn generation(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    /// Writes the shared screen directly and publishes what `f` changed, for a producer with no
    /// screen of its own (tests): the lock is held while `f` runs. The emulator parses into a grid
    /// of its own and [`TermShared::publish`]es it.
    pub fn write<R>(&self, f: impl FnOnce(&mut Grid) -> R) -> R {
        let (r, was_fresh) = {
            let mut p = locked(&self.screen);
            let r = f(&mut p.grid);
            let was_fresh = match p.stamp() {
                Some(seq) => {
                    self.seq.store(seq, Ordering::Release);
                    self.fresh.swap(true, Ordering::AcqRel)
                }
                None => true,
            };
            (r, was_fresh)
        };
        if !was_fresh && let Some(w) = self.wake.get() {
            w.notify();
        }
        r
    }

    /// Reads the shared screen (a copy of the screen, a test watching it).
    pub fn read<R>(&self, f: impl FnOnce(&Grid) -> R) -> R {
        f(&locked(&self.screen).grid)
    }

    /// Copies what changed since `m`'s last take into `m` (Content's side), under the lock: the
    /// rows written since (by ring row, into the same ring row of `m`; their ring rows are pushed
    /// on `changed`), the ring's top, the cursor; the whole screen when the size changed. Never
    /// waits: while the emulator holds the lock for a publication, it takes nothing (`Busy`).
    fn take(&self, m: &mut Mirror, changed: &mut Vec<u16>) -> Result<Took, NoTake> {
        changed.clear();
        let p = match self.screen.try_lock() {
            Ok(p) => p,
            Err(TryLockError::WouldBlock) => return Err(NoTake::Busy),
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        self.fresh.store(false, Ordering::Release);
        if p.seq <= m.seq {
            return Err(NoTake::Nothing);
        }
        let g = &p.grid;
        let cols = g.cols as usize;
        let whole = p.size_seq > m.seq || (g.cols, g.rows) != (m.cols, m.rows);
        let took = Took { whole, old_top: m.top, old_cursor: m.cursor };
        if whole {
            m.cols = g.cols;
            m.rows = g.rows;
            m.cells.clone_from(&g.cells);
            changed.extend(0..g.rows);
        } else {
            for (s, &seq) in p.seqs.iter().enumerate() {
                if seq > m.seq {
                    m.cells[s * cols..(s + 1) * cols].copy_from_slice(&g.cells[s * cols..(s + 1) * cols]);
                    changed.push(s as u16);
                }
            }
        }
        m.top = g.top;
        m.seq = p.seq;
        m.blank = g.blank;
        m.cursor = g.cursor_visible.then_some(g.cursor);
        Ok(took)
    }
}

/// A view's copy of the screen, in the same ring as the shared one: ring row `s` of the copy is
/// drawn by the view's row node `s`.
#[derive(Clone, Debug, Default)]
struct Mirror {
    cols: u16,
    rows: u16,
    top: u16,
    cells: Vec<Cell>,
    seq: u64,
    blank: Cell,
    cursor: Option<(u16, u16)>,
}

impl Mirror {
    /// The screen row ring row `s` shows.
    #[inline]
    fn screen_row(&self, s: u16) -> u16 {
        ((s as u32 + self.rows as u32 - self.top as u32) % self.rows.max(1) as u32) as u16
    }

    /// The ring row of screen row `r`.
    #[inline]
    fn slot(&self, r: u16) -> u16 {
        ((self.top as u32 + r as u32) % self.rows.max(1) as u32) as u16
    }
}

/// A terminal's view (by its node, in `World::terms`).
pub struct TermView {
    shared: Arc<TermShared>,
    item: ItemId,
    style: TextStyleId,
    line_h: f32,
    cw: f32,
    /// The scope the row nodes are made in.
    scope: ScopeId,
    /// One row node per ring row of the copy.
    rows: Vec<NodeIdx>,
    /// The layout of each screen row's place, interned once per size.
    places: Vec<LayoutStyleId>,
    mirror: Mirror,
    /// A frame was asked of the Stage and not answered yet.
    asked: bool,
    /// The Stage's frame came: take in this turn.
    frame: bool,
}

impl TermView {
    /// Rows it shows.
    pub fn rows_len(&self) -> usize {
        self.rows.len()
    }

    /// The screen it shows.
    pub fn shared(&self) -> &Arc<TermShared> {
        &self.shared
    }
}

/// A terminal row node: the view it belongs to and the ring row of the view's copy it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermRow {
    pub view: NodeIdx,
    pub slot: u16,
}

/// Counters of the terminals (the flood check counts rows encoded per take).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TermStats {
    pub reads: u64,
    pub rows_filled: u64,
    pub rows_moved: u64,
    /// Takes skipped because the emulator was publishing at that moment (Content never waits).
    pub busy: u64,
}

/// The place of screen row `k` in a view.
fn row_place(row_w: f32, line_h: f32, k: usize) -> LayoutStyle {
    let mut l = LayoutStyle::row().w(Sizing::Fixed(row_w.max(1.0))).h(Sizing::Fixed(line_h));
    l.free_pos = [0.0, k as f32 * line_h];
    l
}

/// The colour `c` at alpha `a` (premultiplied).
fn fade(c: u32, a: u32) -> u32 {
    let m = |x: u32| ((x & 0xFF) * a + 127) / 255;
    m(c) | (m(c >> 8) << 8) | (m(c >> 16) << 16) | (m(c >> 24) << 24)
}

/// Whether view `t` has something new to take and its item is shown at Live.
fn wants_frame(items: &rustc_hash::FxHashMap<ItemId, crate::world::Item>, t: &TermView) -> bool {
    t.shared.generation() > t.mirror.seq && items.get(&t.item).is_some_and(|i| i.demand == Lod::Live)
}

impl World {
    /// A terminal under `parent` that shows `shared`'s screen, in `style` (a monospace face; its
    /// colour is the default foreground, `v.fill` the default background). One row node per grid
    /// row, made at the first take; the emulator's publications wake Content.
    pub fn terminal(&mut self, parent: NodeIdx, l: LayoutStyle, v: Visual, shared: Arc<TermShared>, style: TextStyle) -> NodeIdx {
        // Rows stand at their own positions, so a scroll moves them without a new order.
        let view = self.owner_node(parent, NodeKind::Box, LayoutStyle { dir: Dir::Free, ..l }, v);
        if let Some(w) = &self.wake {
            let _ = shared.wake.set(w.clone());
        }
        let line_h = (style.size * style.line_height).round().max(1.0);
        let ts = self.styles.intern_text(style);
        let cw = self.text.cell_width(style.face, style.size);
        if !self.term_tables.contains_key(&ts) {
            let table = self.text.cell_table(&style, line_h);
            self.term_tables.insert(ts, table);
        }
        let here = self.current_scope();
        let scope = self.new_scope_in(here);
        let item = self.rows.item[view as usize];
        self.terms.insert(view, TermView { shared, item, style: ts, line_h, cw, scope, rows: Vec::new(), places: Vec::new(), mirror: Mirror::default(), asked: false, frame: false });
        view
    }

    /// Makes the row nodes of a view again, one per ring row of its copy, each at its screen
    /// row: the screen came whole (the first take, a new size).
    fn term_rows(&mut self, view: NodeIdx) {
        let Some(t) = self.terms.get(&view) else {
            return;
        };
        let (scope, line_h, cw) = (t.scope, t.line_h, t.cw);
        let (cols, rows) = (t.mirror.cols, t.mirror.rows);
        if !self.rt.scope_alive(scope) {
            return;
        }
        self.clear_scope(scope);
        let row_w = cols as f32 * cw;
        let places: Vec<LayoutStyleId> = (0..rows as usize).map(|k| self.styles.intern_layout(row_place(row_w, line_h, k))).collect();
        let mirror_rows: Vec<u16> = {
            let m = &self.terms[&view].mirror;
            (0..rows).map(|s| m.screen_row(s)).collect()
        };
        let nodes: Vec<NodeIdx> = self.within(scope, |w| {
            (0..rows)
                .map(|s| {
                    let n = w.owner_node(view, NodeKind::Box, row_place(row_w, line_h, mirror_rows[s as usize] as usize), Visual::NONE);
                    w.term_rows.insert(n, TermRow { view, slot: s });
                    n
                })
                .collect()
        });
        if let Some(t) = self.terms.get_mut(&view) {
            t.rows = nodes;
            t.places = places;
        }
    }

    /// Whether a turn has terminal work: a view with something new whose frame has come, or
    /// that has not asked for one yet. (A publication's wake can land while Content is busy and
    /// is then not delivered: the loop's check before parking must see it.)
    pub(crate) fn terms_due(&self) -> bool {
        self.terms.values().any(|t| (t.frame || !t.asked) && wants_frame(&self.items, t))
    }

    /// The Stage presented a frame of an output that shows `item`: its views take in this turn.
    pub(crate) fn term_frame(&mut self, item: ItemId) {
        for t in self.terms.values_mut().filter(|t| t.item == item) {
            t.frame = true;
            t.asked = false;
        }
    }

    /// `item` is shown at Live again: a frame asked for before is asked for again (the Stage
    /// drops a request for an item it has no placement for).
    pub(crate) fn term_shown(&mut self, item: ItemId) {
        for t in self.terms.values_mut().filter(|t| t.item == item) {
            t.asked = false;
        }
    }

    /// Takes what the emulators published for every view whose frame has come, and asks the
    /// Stage for the next frame of every Live view with something new: rows the ring turned
    /// move, rows written are copied and drawn again. A terminal with nothing new costs nothing.
    pub(crate) fn terms_poll(&mut self) {
        if self.terms.is_empty() {
            return;
        }
        let mut due: Vec<NodeIdx> = Vec::new();
        let mut ask: Vec<ItemId> = Vec::new();
        for (&view, t) in self.terms.iter_mut() {
            let framed = std::mem::take(&mut t.frame);
            if !wants_frame(&self.items, t) {
                continue;
            }
            if framed {
                due.push(view);
            } else if !t.asked {
                t.asked = true;
                ask.push(t.item);
            }
        }
        ask.sort_unstable();
        ask.dedup();
        for item in ask {
            self.shell.push(lince_wire::ShellRequest::FrameRequest { item });
        }
        due.sort_unstable();
        for view in due {
            self.term_take(view);
        }
    }

    fn term_take(&mut self, view: NodeIdx) {
        let Some(t) = self.terms.get_mut(&view) else {
            return;
        };
        let mut changed = std::mem::take(&mut self.term_changed);
        let shared = t.shared.clone();
        let took = match shared.take(&mut t.mirror, &mut changed) {
            Ok(took) => took,
            Err(no) => {
                if let NoTake::Busy = no {
                    // Asked for again: the next frame takes it.
                    t.asked = false;
                    self.term_stats.busy += 1;
                }
                self.term_changed = changed;
                return;
            }
        };
        self.term_stats.reads += 1;
        self.term_stats.rows_filled += changed.len() as u64;
        if took.whole {
            self.term_rows(view);
            self.term_changed = changed;
            return;
        }
        let t = &self.terms[&view];
        let m = &t.mirror;
        let item = t.item;
        let rows = m.rows;
        if m.top != took.old_top {
            if changed.len() == rows as usize {
                // Every row came in (a flood): no row moves; each stays where it is and draws the
                // ring row now there, since all are drawn again anyway.
                let delta = ((m.top as u32 + rows as u32 - took.old_top as u32) % rows.max(1) as u32) as usize;
                if let Some(t) = self.terms.get_mut(&view) {
                    t.rows.rotate_right(delta);
                    for (s, n) in t.rows.iter().enumerate() {
                        if let Some(r) = self.term_rows.get_mut(n) {
                            r.slot = s as u16;
                        }
                    }
                }
            } else {
                // The ring turned: every row goes to its new screen row (a new transform, no
                // encoding).
                let moves: Vec<(NodeIdx, LayoutStyleId)> = (0..rows).map(|s| (t.rows[s as usize], t.places[m.screen_row(s) as usize])).collect();
                for (n, place) in moves {
                    self.rows.lstyle[n as usize] = place;
                    self.rows.mark(n, dirty::PLACE);
                }
                self.layout_dirty.insert(item);
                self.term_stats.rows_moved += (rows as usize - changed.len()) as u64;
            }
        }
        let t = &self.terms[&view];
        let m = &t.mirror;
        for &s in &changed {
            self.paint_dirty.insert(t.rows[s as usize]);
        }
        // The cursor's block is drawn by the row it is on: the row it left and the row it came to
        // are drawn again (the ring turning under a cursor that stays moves it too).
        let new_cursor = m.cursor.map(|(r, _)| m.slot(r));
        let old_cursor = took.old_cursor.map(|(r, _)| ((took.old_top as u32 + r as u32) % rows.max(1) as u32) as u16);
        if took.old_cursor != m.cursor || new_cursor != old_cursor {
            for s in [old_cursor, new_cursor].into_iter().flatten() {
                if let Some(&n) = t.rows.get(s as usize) {
                    self.paint_dirty.insert(n);
                }
            }
        }
        self.term_changed = changed;
    }

    /// The text a terminal shows on screen row `row` (tests, copying).
    pub fn term_row_text(&self, view: NodeIdx, row: u16) -> Option<Arc<str>> {
        let m = &self.terms.get(&view)?.mirror;
        if row >= m.rows {
            return None;
        }
        let s = m.slot(row) as usize * m.cols as usize;
        let text: String = m.cells[s..s + m.cols as usize].iter().filter(|c| c.flags & cell_flags::SPACER == 0).map(|c| if c.ch < ' ' { ' ' } else { c.ch }).collect();
        Some(Arc::from(text.trim_end()))
    }

    /// The row node that shows screen row `row`.
    pub fn term_row_node(&self, view: NodeIdx, row: u16) -> Option<NodeIdx> {
        let t = self.terms.get(&view)?;
        if row >= t.mirror.rows {
            return None;
        }
        t.rows.get(t.mirror.slot(row) as usize).copied()
    }
}

/// The prims of a terminal row, straight from its cells (`02c` §7.2): one rectangle per run of a
/// background colour other than the default, one glyph per cell through the view's
/// [`crate::text::CellTable`], underlines, the cursor's block. In the row's own space. Pushes the
/// glyphs used on `uses`; returns the bounds and whether a glyph was drawn.
pub(crate) fn emit_row(w: &mut World, row: TermRow, node: u32, clip: u32, prims: &mut Vec<Prim>, uses: &mut Vec<(u32, u32)>) -> (Rect, bool) {
    let World { terms, term_tables, text, styles, .. } = w;
    let Some(t) = terms.get(&row.view) else {
        return (Rect::EMPTY, false);
    };
    let m = &t.mirror;
    if row.slot >= m.rows {
        return (Rect::EMPTY, false);
    }
    let st = *styles.t(t.style);
    let Some(table) = term_tables.get_mut(&t.style) else {
        return (Rect::EMPTY, false);
    };
    let cols = m.cols as usize;
    let s = row.slot as usize * cols;
    let cells = &m.cells[s..s + cols];
    let (cw, lh, base) = (t.cw, t.line_h, table.baseline);
    let blank = m.blank;
    let rect = |prims: &mut Vec<Prim>, a: usize, b: usize, y: f32, h: f32, colour: u32| {
        prims.push(Prim::rect(Kind::Rect, [a as f32 * cw, y, (b - a) as f32 * cw, h], colour, 0, StyleId(0), node, clip));
    };
    // Past the last cell that draws something, nothing is drawn (most rows are short).
    let end = cells.iter().rposition(|c| c.bg != blank.bg || c.ch > ' ' || c.flags & cell_flags::UNDERLINE != 0).map_or(0, |i| i + 1);
    let cells = &cells[..end];
    // Backgrounds, under everything else: one rectangle per run of a colour.
    let mut run: Option<(usize, u32)> = None;
    for (c, cell) in cells.iter().enumerate() {
        let bg = (cell.bg != blank.bg).then_some(cell.bg);
        match (run, bg) {
            (Some((_, rc)), Some(b)) if rc == b => {}
            (Some((a, rc)), _) => {
                rect(prims, a, c, 0.0, lh, rc);
                run = bg.map(|b| (c, b));
            }
            (None, Some(b)) => run = Some((c, b)),
            (None, None) => {}
        }
    }
    if let Some((a, rc)) = run {
        rect(prims, a, end, 0.0, lh, rc);
    }
    // One glyph per cell.
    let stamp = table.begin_uses();
    let mut glyphs = false;
    let mut underlined = false;
    for (c, cell) in cells.iter().enumerate() {
        underlined |= cell.flags & cell_flags::UNDERLINE != 0;
        if cell.ch <= ' ' || cell.flags & cell_flags::SPACER != 0 {
            continue;
        }
        let style = (cell.flags & cell_flags::BOLD != 0) as u8 | (((cell.flags & cell_flags::ITALIC != 0) as u8) << 1);
        let Some(g) = table.get(text, cell.ch, style) else {
            continue;
        };
        prims.push(Prim::glyph([c as f32 * cw + g.x, g.y], g.slot, g.font, cell.fg, node, clip));
        if table.first_use(g.id, stamp) {
            uses.push((g.font, g.slot));
        }
        glyphs = true;
    }
    // Underlines, over the glyphs.
    if underlined {
        let th = (st.size * 0.07).max(1.0);
        let mut run: Option<(usize, u32)> = None;
        for (c, cell) in cells.iter().enumerate() {
            let u = (cell.flags & cell_flags::UNDERLINE != 0).then_some(cell.fg);
            match (run, u) {
                (Some((_, rc)), Some(f)) if rc == f => {}
                (Some((a, rc)), _) => {
                    rect(prims, a, c, base + th, th, rc);
                    run = u.map(|f| (c, f));
                }
                (None, Some(f)) => run = Some((c, f)),
                (None, None) => {}
            }
        }
        if let Some((a, rc)) = run {
            rect(prims, a, end, base + th, th, rc);
        }
    }
    let cells = &m.cells[s..s + cols];
    // The cursor: a block of the foreground at half strength over its cell.
    if let Some((r, c)) = m.cursor
        && m.slot(r) == row.slot
    {
        let c = (c as usize).min(cols.saturating_sub(1));
        let wide = cells.get(c).is_some_and(|x| x.flags & cell_flags::WIDE != 0);
        rect(prims, c, c + if wide { 2 } else { 1 }, 0.0, lh, fade(blank.fg, 128));
    }
    let top = (base - st.size).min(0.0);
    let bottom = lh.max(base + st.size * 0.3);
    (Rect::from_xywh(0.0, top, cols as f32 * cw + cw, bottom - top), glyphs)
}
