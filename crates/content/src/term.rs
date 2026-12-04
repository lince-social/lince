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
//!
//! **History.** Rows that leave the top of the screen (a scroll of the whole primary screen, not
//! of a scroll region and not on the alternate screen) go into the history, at most
//! [`HISTORY_LINES`] lines, each cut after its last cell that draws something and shared, never
//! copied again ([`Line`]). The view is a scroll container the Stage owns (`05k`: "the Stage owns
//! scrolling back"): its content is the history above the screen, and the Stage keeps it at its
//! end while the history grows. History rows exist only while the view is scrolled back, for the
//! lines in and around the viewport; at the end there are none, so a terminal at its prompt or
//! under a flood pays nothing for its history. New lines entering the history, a key and a paste
//! bring the view back to the end.
//!
//! **Size.** The grid follows the view's box: after a layout that changed it, the cells that fit
//! are reported once through [`World::terminal_on_size`], so the component resizes the emulator and
//! tells the program.
//!
//! **Clusters.** A character with combining marks on it (or joined by a zero-width joiner) is a
//! cluster: its cell names the cluster's text in the screen's table ([`Grid::cluster`]), and the
//! view shapes each cluster once, cached by its text ([`crate::text::CellTable::cluster`]).

use crate::reactive::{RtExt, ScopeId};
use crate::rows::{NodeIdx, NodeKind, dirty};
use crate::style::{Dir, LayoutStyle, LayoutStyleId, Sizing, TextStyle, TextStyleId, Visual};
use crate::world::World;
use lince_wire::geom::Rect;
use lince_wire::gpu::{Kind, Prim, StyleId};
use lince_wire::{ItemId, Lod};
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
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
    /// The cell holds a cluster (a character with marks on it): its `ch` names the cluster in the
    /// screen's table ([`super::Grid::cluster`]), not a character.
    pub const CLUSTER: u8 = 32;
}

/// The most rows and columns a terminal grid has.
pub const MAX_SIDE: u16 = 1024;

/// The lines of history a terminal keeps (the product's 10,000).
pub const HISTORY_LINES: usize = 10_000;

/// The most bytes of one cluster (the product's grapheme limit): marks past it are dropped.
pub const MAX_CLUSTER_BYTES: usize = 1024;

/// The most clusters a screen names: they are numbered in a private-use plane (U+100000 up), so
/// a cell stays four bytes of character. Past it, marks are dropped (the character stays).
pub const MAX_CLUSTERS: u32 = 0xFFFE;

const CLUSTER_BASE: u32 = 0x10_0000;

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
        Cell {
            ch: ' ',
            fg,
            bg,
            flags: 0,
        }
    }

    /// Whether the cell draws anything over the default background `bg`.
    #[inline]
    fn draws(&self, bg: u32) -> bool {
        self.bg != bg
            || self.ch > ' '
            || self.flags & (cell_flags::UNDERLINE | cell_flags::CLUSTER) != 0
    }
}

impl Default for Cell {
    fn default() -> Cell {
        Cell::blank(0, 0)
    }
}

/// A line of history: the cells of a row that left the top of the screen, up to its last cell
/// that draws something. Shared by the emulator's screen, the shared screen and every view that
/// shows it: never copied after it is cut.
pub type Line = Arc<[Cell]>;

/// What a row holds, measured when it is published (on the emulator's thread): its cells from
/// `ext` on draw nothing, and whether any cell before has a background other than the default or
/// an underline. A take copies `ext` cells of a row and the encoding looks at no more; a plain row
/// skips the passes for backgrounds and underlines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowMeta {
    pub ext: u16,
    pub bg: bool,
    pub ul: bool,
}

impl RowMeta {
    /// Measures `cells` over the default background `bg`.
    fn of(cells: &[Cell], bg: u32) -> RowMeta {
        let ext = cells.iter().rposition(|c| c.draws(bg)).map_or(0, |i| i + 1);
        let mut m = RowMeta {
            ext: ext as u16,
            bg: false,
            ul: false,
        };
        for c in &cells[..ext] {
            m.bg |= c.bg != bg;
            m.ul |= c.flags & cell_flags::UNDERLINE != 0;
        }
        m
    }
}

/// The text of `cells` as a terminal shows it: spacers skipped, clusters spelled out, control
/// characters as spaces, trailing spaces trimmed.
fn cells_text(cells: &[Cell], clusters: &[Arc<str>]) -> String {
    let mut s = String::with_capacity(cells.len());
    for c in cells {
        if c.flags & cell_flags::SPACER != 0 {
            continue;
        }
        if c.flags & cell_flags::CLUSTER != 0
            && let Some(t) = cluster_index(c.ch).and_then(|i| clusters.get(i))
        {
            s.push_str(t);
        } else {
            s.push(if c.ch < ' ' { ' ' } else { c.ch });
        }
    }
    let n = s.trim_end().len();
    s.truncate(n);
    s
}

/// The index in a screen's cluster table that a cluster cell's `ch` names.
#[inline]
fn cluster_index(ch: char) -> Option<usize> {
    (ch as u32).checked_sub(CLUSTER_BASE).map(|i| i as usize)
}

/// A screen of `rows` rows of `cols` cells: the one an emulator writes, and the shared one it
/// publishes into. Scrolling the whole screen up turns a ring (nothing is copied) and is counted,
/// so whoever takes the changes moves rows rather than drawing them again; a scroll region's rows
/// are copied and drawn again. What changed since the last publication is kept: the rows written
/// (they move with the ring), the lines scrolled, a new size, the lines that went into history.
#[derive(Clone, Debug)]
pub struct Grid {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    /// Ring index of screen row 0.
    top: u16,
    /// Per ring row, what it holds: measured for the rows written when they are published
    /// ([`Grid::measure_dirty`]), copied with them.
    meta: Vec<RowMeta>,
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
    /// Rows that left the top since the last publication, oldest first (at most
    /// [`HISTORY_LINES`]; older ones are counted in `history_lost`).
    history: VecDeque<Line>,
    history_lost: u64,
    /// The history was erased (`CSI 3 J`) since the last publication.
    history_cleared: bool,
    /// Whether rows that leave the top go into the history: off on the alternate screen.
    pub keep_history: bool,
    /// The clusters this screen's cells name, by number; and the numbers by text (the writer's).
    clusters: Vec<Arc<str>>,
    cluster_ids: FxHashMap<Arc<str>, u32>,
}

impl Grid {
    pub fn new(cols: u16, rows: u16, blank: Cell) -> Grid {
        let (cols, rows) = (cols.clamp(1, MAX_SIDE), rows.clamp(1, MAX_SIDE));
        Grid {
            cols,
            rows,
            cells: vec![blank; cols as usize * rows as usize],
            top: 0,
            meta: vec![RowMeta::default(); rows as usize],
            dirty: vec![true; rows as usize],
            scrolled: 0,
            resized: true,
            touched: true,
            sent_cursor: ((u16::MAX, u16::MAX), false),
            cursor: (0, 0),
            cursor_visible: true,
            blank,
            history: VecDeque::new(),
            history_lost: 0,
            history_cleared: false,
            keep_history: true,
            clusters: Vec::new(),
            cluster_ids: FxHashMap::default(),
        }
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

    /// The text of screen row `row` (spacers skipped, clusters spelled out, trailing spaces cut):
    /// what copying the screen gives.
    pub fn row_text(&self, row: u16) -> String {
        cells_text(self.row(row), &self.clusters)
    }

    /// `row` cut after its last cell that draws something, as a line of history.
    fn line_of(&self, row: u16) -> Line {
        let cells = self.row(row);
        let end = cells
            .iter()
            .rposition(|c| c.draws(self.blank.bg))
            .map_or(0, |i| i + 1);
        Arc::from(&cells[..end])
    }

    /// Screen rows `0..k` go into the history (when it is kept).
    fn push_history(&mut self, k: u16) {
        if !self.keep_history {
            return;
        }
        for r in 0..k.min(self.rows) {
            let line = self.line_of(r);
            self.history.push_back(line);
        }
        while self.history.len() > HISTORY_LINES {
            self.history.pop_front();
            self.history_lost += 1;
        }
    }

    /// The whole screen moves up `n` rows; `n` empty rows come in at the bottom, and the rows that
    /// leave go into the history. The ring turns: no row is copied.
    pub fn scroll_up(&mut self, n: u16) {
        if n == 0 {
            return;
        }
        self.push_history(n);
        self.turn(n);
    }

    /// The ring turns by `n` rows; the rows that leave come back, empty, at the bottom.
    fn turn(&mut self, n: u16) {
        let rows = self.rows as usize;
        let cols = self.cols as usize;
        let k = (n as usize).min(rows);
        for r in 0..k {
            let s = self.start(r as u16);
            let blank = self.blank;
            self.cells[s..s + cols].fill(blank);
            self.meta[s / cols] = RowMeta::default();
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

    /// A new size; everything is published again. The cursor's row stays on screen: when the
    /// screen loses rows below it, rows leave at the top instead (into the history, as a scroll
    /// would). Returns how many rows left at the top, so the emulator moves its cursor with them.
    pub fn resize(&mut self, cols: u16, rows: u16) -> u16 {
        let (cols, rows) = (cols.clamp(1, MAX_SIDE), rows.clamp(1, MAX_SIDE));
        if cols == self.cols && rows == self.rows {
            return 0;
        }
        let shift = (self.cursor.0 + 1).saturating_sub(rows).min(self.rows);
        self.push_history(shift);
        let mut g = Grid::new(cols, rows, self.blank);
        for r in 0..rows.min(self.rows - shift) {
            let src = self.row(r + shift);
            let n = cols.min(self.cols) as usize;
            g.row_mut(r)[..n].copy_from_slice(&src[..n]);
        }
        g.cursor = (
            (self.cursor.0 - shift).min(rows - 1),
            self.cursor.1.min(cols - 1),
        );
        g.cursor_visible = self.cursor_visible;
        g.history = std::mem::take(&mut self.history);
        g.history_lost = self.history_lost;
        g.history_cleared = self.history_cleared;
        g.keep_history = self.keep_history;
        g.clusters = std::mem::take(&mut self.clusters);
        g.cluster_ids = std::mem::take(&mut self.cluster_ids);
        *self = g;
        shift
    }

    /// The screen's cells, row by row from the top (to keep the primary screen while the
    /// alternate one shows).
    pub fn snapshot(&self) -> Vec<Cell> {
        (0..self.rows)
            .flat_map(|r| self.row(r).iter().copied())
            .collect()
    }

    /// Writes back cells a [`Grid::snapshot`] of `cols` columns took, as much as fits.
    pub fn restore(&mut self, cols: u16, cells: &[Cell]) {
        let cols = cols.max(1) as usize;
        for r in 0..self.rows {
            let n = (self.cols as usize).min(cols);
            let src = cells.get(r as usize * cols..r as usize * cols + n);
            let blank = self.blank;
            let row = self.row_mut(r);
            match src {
                Some(src) => {
                    row[..n].copy_from_slice(src);
                    row[n..].fill(blank);
                }
                None => row.fill(blank),
            }
        }
    }

    /// Erases the history (`CSI 3 J`).
    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_cleared = true;
        self.touched = true;
    }

    /// The character a cell names for `text` (a character with marks on it), made the first time;
    /// `None` when the text is too long or the table is full: the caller keeps the character.
    pub fn cluster(&mut self, text: &str) -> Option<char> {
        if let Some(&id) = self.cluster_ids.get(text) {
            return char::from_u32(CLUSTER_BASE + id);
        }
        if text.len() > MAX_CLUSTER_BYTES || self.clusters.len() as u32 >= MAX_CLUSTERS {
            return None;
        }
        let id = self.clusters.len() as u32;
        let t: Arc<str> = Arc::from(text);
        self.clusters.push(t.clone());
        self.cluster_ids.insert(t, id);
        char::from_u32(CLUSTER_BASE + id)
    }

    /// The text a cluster cell's character names.
    pub fn cluster_text(&self, ch: char) -> Option<&str> {
        cluster_index(ch)
            .and_then(|i| self.clusters.get(i))
            .map(|t| &**t)
    }

    /// Lines in the history that this screen has not published yet.
    pub fn history_pending(&self) -> usize {
        self.history.len()
    }

    /// Measures the rows written since the last publication (their [`RowMeta`]): the emulator's
    /// thread pays for it, before the publication's lock, so Content's take copies and encodes
    /// only what draws.
    fn measure_dirty(&mut self) {
        let (cols, rows) = (self.cols as usize, self.rows as usize);
        let bg = self.blank.bg;
        for r in 0..rows {
            if self.dirty[r] {
                let ring = (self.top as usize + r) % rows;
                self.meta[ring] = RowMeta::of(&self.cells[ring * cols..(ring + 1) * cols], bg);
            }
        }
    }

    /// What screen row `row` holds, as last measured.
    pub fn row_meta(&self, row: u16) -> RowMeta {
        self.meta[self.start(row.min(self.rows - 1)) / self.cols as usize]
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
    /// everything, its new clusters are added. The cost is the rows that changed. (The history
    /// goes to the shared side's own, not into this grid.)
    fn take_changes_from(&mut self, src: &mut Grid) {
        let cursor = (src.cursor, src.cursor_visible);
        if src.resized || src.cols != self.cols || src.rows != self.rows {
            self.cols = src.cols;
            self.rows = src.rows;
            self.cells.clear();
            self.meta.clear();
            for r in 0..src.rows {
                self.cells.extend_from_slice(src.row(r));
                self.meta.push(src.row_meta(r));
            }
            self.top = 0;
            self.dirty.clear();
            self.dirty.resize(src.rows as usize, true);
            self.scrolled = 0;
            self.resized = true;
        } else {
            if src.scrolled > 0 {
                let rows = self.rows as u32;
                let n = if src.scrolled >= rows {
                    rows + src.scrolled % rows
                } else {
                    src.scrolled
                };
                self.turn(n as u16);
            }
            let cols = self.cols as usize;
            for r in 0..src.rows {
                if src.dirty[r as usize] {
                    let (s, d) = (src.start(r), self.start(r));
                    self.cells[d..d + cols].copy_from_slice(&src.cells[s..s + cols]);
                    self.meta[d / cols] = src.meta[s / cols];
                    self.dirty[r as usize] = true;
                }
            }
        }
        if src.clusters.len() > self.clusters.len() {
            let from = self.clusters.len();
            self.clusters.extend_from_slice(&src.clusters[from..]);
        }
        self.cursor = src.cursor;
        self.cursor_visible = src.cursor_visible;
        if self.blank != src.blank {
            let all = RowMeta {
                ext: self.cols,
                bg: true,
                ul: true,
            };
            self.meta.iter_mut().for_each(|m| *m = all);
        }
        self.blank = src.blank;
        self.touched = true;
        src.dirty.fill(false);
        src.scrolled = 0;
        src.resized = false;
        src.touched = false;
        src.sent_cursor = cursor;
    }
}

/// The shared screen and, per ring row, the publication that last wrote it; the history.
#[derive(Debug)]
struct Published {
    grid: Grid,
    seqs: Vec<u64>,
    seq: u64,
    /// The publication that last changed the size.
    size_seq: u64,
    /// The history, oldest first, and how many lines ever went into it (a line's number).
    history: VecDeque<Line>,
    hist_end: u64,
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

/// Moves the lines `g` sent into the history since its last publication into `history`, at most
/// [`HISTORY_LINES`] kept; the lines that fall out are pushed on `dropped`, to be freed after the
/// lock is let go.
fn absorb_history(
    history: &mut VecDeque<Line>,
    hist_end: &mut u64,
    g: &mut Grid,
    dropped: &mut Vec<Line>,
) {
    if g.history_cleared {
        g.history_cleared = false;
        dropped.extend(history.drain(..));
    }
    if g.history.is_empty() && g.history_lost == 0 {
        return;
    }
    *hist_end += g.history.len() as u64 + g.history_lost;
    g.history_lost = 0;
    history.append(&mut g.history);
    while history.len() > HISTORY_LINES {
        if let Some(l) = history.pop_front() {
            dropped.push(l);
        }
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

/// What a view took: whether something new was published (`fresh`), whether the screen came
/// whole (a new size or the first take), the ring's top, the cursor and the history before,
/// and whether the history lines it wanted were copied.
struct Took {
    fresh: bool,
    whole: bool,
    old_top: u16,
    old_cursor: Option<(u16, u16)>,
    old_hist: (u64, u32),
    hist: bool,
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
    pub fn new(mut grid: Grid) -> Arc<TermShared> {
        grid.mark_all();
        grid.measure_dirty();
        let rows = grid.rows as usize;
        let (mut history, mut hist_end, mut dropped) = (VecDeque::new(), 0, Vec::new());
        absorb_history(&mut history, &mut hist_end, &mut grid, &mut dropped);
        let mut p = Published {
            grid,
            seqs: vec![1; rows],
            seq: 1,
            size_seq: 1,
            history,
            hist_end,
        };
        p.grid.dirty.fill(false);
        p.grid.scrolled = 0;
        p.grid.resized = false;
        p.grid.touched = false;
        p.grid.sent_cursor = (p.grid.cursor, p.grid.cursor_visible);
        Arc::new(TermShared {
            screen: Mutex::new(p),
            seq: AtomicU64::new(1),
            fresh: AtomicBool::new(false),
            wake: OnceLock::new(),
        })
    }

    /// Publishes what `grid`, the emulator's own screen, changed since its last publication (the
    /// emulator's side), and the lines it sent into the history. The lock is held for the copy of
    /// the changed rows and the move of the new lines only; Content is woken once, until it has
    /// taken what was published.
    pub fn publish(&self, grid: &mut Grid) {
        if !grid.changed() {
            return;
        }
        grid.measure_dirty();
        let mut dropped = Vec::new();
        let was_fresh = {
            let mut p = locked(&self.screen);
            p.grid.take_changes_from(grid);
            let Published {
                history, hist_end, ..
            } = &mut *p;
            absorb_history(history, hist_end, grid, &mut dropped);
            match p.stamp() {
                Some(seq) => {
                    self.seq.store(seq, Ordering::Release);
                    self.fresh.swap(true, Ordering::AcqRel)
                }
                None => true,
            }
        };
        drop(dropped);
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
        let mut dropped = Vec::new();
        let (r, was_fresh) = {
            let mut p = locked(&self.screen);
            let r = f(&mut p.grid);
            p.grid.measure_dirty();
            let Published {
                grid,
                history,
                hist_end,
                ..
            } = &mut *p;
            absorb_history(history, hist_end, grid, &mut dropped);
            let was_fresh = match p.stamp() {
                Some(seq) => {
                    self.seq.store(seq, Ordering::Release);
                    self.fresh.swap(true, Ordering::AcqRel)
                }
                None => true,
            };
            (r, was_fresh)
        };
        drop(dropped);
        if !was_fresh && let Some(w) = self.wake.get() {
            w.notify();
        }
        r
    }

    /// Reads the shared screen (a copy of the screen, a test watching it).
    pub fn read<R>(&self, f: impl FnOnce(&Grid) -> R) -> R {
        f(&locked(&self.screen).grid)
    }

    /// The lines in the history and how many ever went into it.
    pub fn history_len(&self) -> (usize, u64) {
        let p = locked(&self.screen);
        (p.history.len(), p.hist_end)
    }

    /// The text of history line `back` lines above the screen (1 is the newest).
    pub fn history_text(&self, back: usize) -> Option<String> {
        let p = locked(&self.screen);
        let n = p.history.len();
        let line = p.history.get(n.checked_sub(back)?)?;
        Some(cells_text(line, &p.grid.clusters))
    }

    /// Copies what changed since `m`'s last take into `m` (Content's side), under the lock: the
    /// rows written since (by ring row, into the same ring row of `m`; their ring rows are pushed
    /// on `changed`), the ring's top, the cursor, the history's extent, new clusters; the whole
    /// screen when the size changed; and the history lines of `want` (shared, not copied). Never
    /// waits: while the emulator holds the lock for a publication, it takes nothing (`Busy`).
    fn take(
        &self,
        m: &mut Mirror,
        changed: &mut Vec<u16>,
        want: Option<&Range<u64>>,
    ) -> Result<Took, NoTake> {
        changed.clear();
        let p = match self.screen.try_lock() {
            Ok(p) => p,
            Err(TryLockError::WouldBlock) => return Err(NoTake::Busy),
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        self.fresh.store(false, Ordering::Release);
        let mut took = Took {
            fresh: false,
            whole: false,
            old_top: m.top,
            old_cursor: m.cursor,
            old_hist: (m.hist_end, m.hist_len),
            hist: false,
        };
        if let Some(r) = want {
            let len = p.history.len() as u64;
            let base = p.hist_end - len;
            let (lo, hi) = (r.start.max(base), r.end.min(p.hist_end));
            m.hist.clear();
            m.hist_lo = lo;
            if lo < hi {
                m.hist.extend(
                    p.history
                        .range((lo - base) as usize..(hi - base) as usize)
                        .cloned(),
                );
            }
            took.hist = true;
        }
        if p.seq <= m.seq {
            return if took.hist {
                Ok(took)
            } else {
                Err(NoTake::Nothing)
            };
        }
        took.fresh = true;
        let g = &p.grid;
        let cols = g.cols as usize;
        let whole = p.size_seq > m.seq || (g.cols, g.rows) != (m.cols, m.rows);
        took.whole = whole;
        if whole {
            m.cols = g.cols;
            m.rows = g.rows;
            m.cells.clone_from(&g.cells);
            m.meta.clone_from(&g.meta);
            changed.extend(0..g.rows);
        } else {
            for (s, &seq) in p.seqs.iter().enumerate() {
                if seq > m.seq {
                    let new = g.meta[s];
                    let n = (new.ext.max(m.meta[s].ext) as usize).min(cols);
                    m.cells[s * cols..s * cols + n]
                        .copy_from_slice(&g.cells[s * cols..s * cols + n]);
                    m.meta[s] = new;
                    changed.push(s as u16);
                }
            }
        }
        if g.clusters.len() > m.clusters.len() {
            let from = m.clusters.len();
            m.clusters.extend_from_slice(&g.clusters[from..]);
        }
        m.top = g.top;
        m.seq = p.seq;
        m.blank = g.blank;
        m.cursor = g.cursor_visible.then_some(g.cursor);
        m.hist_end = p.hist_end;
        m.hist_len = p.history.len() as u32;
        Ok(took)
    }
}

/// A view's copy of the screen, in the same ring as the shared one: ring row `s` of the copy is
/// drawn by the view's row node `s`. And the history's extent, with the lines the view's history
/// rows show.
#[derive(Clone, Debug, Default)]
struct Mirror {
    cols: u16,
    rows: u16,
    top: u16,
    cells: Vec<Cell>,
    /// Per ring row, what it holds (the shared screen's measure, copied with the row).
    meta: Vec<RowMeta>,
    seq: u64,
    blank: Cell,
    cursor: Option<(u16, u16)>,
    clusters: Vec<Arc<str>>,
    /// How many lines ever went into the history, and how many it keeps: its lines are numbered
    /// `hist_end - hist_len .. hist_end`.
    hist_end: u64,
    hist_len: u32,
    /// The history lines held, numbered from `hist_lo`.
    hist_lo: u64,
    hist: Vec<Line>,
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

    /// The number of the oldest line the history keeps.
    #[inline]
    fn hist_base(&self) -> u64 {
        self.hist_end - self.hist_len as u64
    }

    /// History line `n`, if held.
    fn hist_line(&self, n: u64) -> Option<&Line> {
        n.checked_sub(self.hist_lo)
            .and_then(|i| self.hist.get(i as usize))
    }
}

/// What a terminal's grid size goes to (`World::terminal_on_size`): the columns and rows that fit
/// the view's box.
pub type TermSizeFn = Rc<dyn Fn(u16, u16)>;

/// A terminal's view (by its node, in `World::terms`): a scroll container the Stage owns, whose
/// content is the history (rows only while scrolled back) above the screen.
pub struct TermView {
    shared: Arc<TermShared>,
    item: ItemId,
    style: TextStyleId,
    line_h: f32,
    cw: f32,
    /// The scope the screen's row nodes are made in, and the one of the history rows.
    scope: ScopeId,
    hist_scope: ScopeId,
    /// The box the screen's rows stand in, below the history: moving it is one transform.
    screen: NodeIdx,
    /// One row node per ring row of the copy.
    rows: Vec<NodeIdx>,
    /// The node whose chunk lists the glyphs of the view's cell table (after the rows, so a glyph
    /// a row met first is listed in the same transaction), and how many it listed last.
    holder: NodeIdx,
    listed: usize,
    /// The layout of a row (its size), interned once per size.
    row_style: LayoutStyleId,
    mirror: Mirror,
    /// A frame was asked of the Stage and not answered yet.
    asked: bool,
    /// The Stage's frame came: take in this turn.
    frame: bool,
    /// History rows and the line each shows; rows showing none wait in the pool.
    hist_rows: Vec<(u64, NodeIdx)>,
    hist_pool: Vec<NodeIdx>,
    /// History lines the rows in and around the viewport need, not held yet: copied at the next
    /// frame's take.
    hist_want: Option<Range<u64>>,
    /// The lines the history rows were made for.
    hist_span: Range<u64>,
    /// The Stage's scroll offset (`UiEvent::Scroll`) and whether it is at the end.
    offset: f32,
    at_end: bool,
    /// The grid size the view's box fits, and what hears of a new one.
    fit: (u16, u16),
    on_size: Option<TermSizeFn>,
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

    /// Whether it shows the end (the screen), as the Stage last said.
    pub fn at_end(&self) -> bool {
        self.at_end
    }

    /// History rows that show a line.
    pub fn history_rows(&self) -> usize {
        self.hist_rows.len()
    }

    /// The grid size the view's box fits.
    pub fn fit(&self) -> (u16, u16) {
        self.fit
    }

    /// The height of a line, logical px.
    pub fn line_h(&self) -> f32 {
        self.line_h
    }
}

/// What a terminal row node draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSrc {
    /// The ring row of the view's copy.
    Screen(u16),
    /// The history line of this number.
    History(u64),
    /// Nothing (a history row in the pool).
    Idle,
    /// Nothing drawn: the chunk that lists every glyph of the view's cell table, for the Stage to
    /// have them ready (C-95). The screen's rows list none of their own.
    Glyphs,
}

/// A terminal row node: the view it belongs to and what it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermRow {
    pub view: NodeIdx,
    pub src: RowSrc,
}

/// Counters of the terminals (the flood check counts rows encoded per take).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TermStats {
    pub reads: u64,
    pub rows_filled: u64,
    pub rows_moved: u64,
    /// Takes skipped because the emulator was publishing at that moment (Content never waits).
    pub busy: u64,
    /// History rows pointed at a line (made or taken from the pool).
    pub hist_rows_filled: u64,
    /// Grid sizes reported to the component.
    pub resizes: u64,
}

/// The colour `c` at alpha `a` (premultiplied).
fn fade(c: u32, a: u32) -> u32 {
    let m = |x: u32| ((x & 0xFF) * a + 127) / 255;
    m(c) | (m(c >> 8) << 8) | (m(c >> 16) << 16) | (m(c >> 24) << 24)
}

/// Whether view `t` has something to take (something new, or history lines it wants) and its
/// item is shown at Live.
fn wants_frame(items: &FxHashMap<ItemId, crate::world::Item>, t: &TermView) -> bool {
    (t.shared.generation() > t.mirror.seq || t.hist_want.is_some())
        && items.get(&t.item).is_some_and(|i| i.demand == Lod::Live)
}

impl World {
    /// A terminal under `parent` that shows `shared`'s screen, in `style` (a monospace face; its
    /// colour is the default foreground, `v.fill` the default background). `l` and `v` are its
    /// frame's (padding, background); inside it, the returned node is the view: a scroll
    /// container the Stage owns, its content the history above the screen. One row node per grid
    /// row, made at the first take; the emulator's publications wake Content.
    pub fn terminal(
        &mut self,
        parent: NodeIdx,
        l: LayoutStyle,
        v: Visual,
        shared: Arc<TermShared>,
        style: TextStyle,
    ) -> NodeIdx {
        let frame = self.node(parent, NodeKind::Box, l, v);
        let fill = LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
        let view = self.node(frame, NodeKind::Scroll, fill, Visual::NONE);
        let screen = self.owner_node(view, NodeKind::Box, fill, Visual::NONE);
        if let Some(w) = &self.wake {
            let _ = shared.wake.set(w.clone());
        }
        let line_h = (style.size * style.line_height).round().max(1.0);
        let ts = self.styles.intern_text_fixed(style);
        let cw = self.text.cell_width(style.face, style.size);
        if !self.term_tables.contains_key(&ts) {
            let table = self.text.cell_table(&style, line_h);
            self.term_tables.insert(ts, table);
        }
        let here = self.current_scope();
        let scope = self.new_scope_in(here);
        let hist_scope = self.new_scope_in(here);
        let item = self.rows.item[view as usize];
        let row_style = self
            .styles
            .intern_layout(LayoutStyle::row().fixed(cw, line_h));
        self.term_screens.insert(screen, view);
        self.terms.insert(
            view,
            TermView {
                shared,
                item,
                style: ts,
                line_h,
                cw,
                scope,
                hist_scope,
                screen,
                rows: Vec::new(),
                holder: crate::rows::NIL,
                listed: 0,
                row_style,
                mirror: Mirror::default(),
                asked: false,
                frame: false,
                hist_rows: Vec::new(),
                hist_pool: Vec::new(),
                hist_want: None,
                hist_span: 0..0,
                offset: 0.0,
                at_end: true,
                fit: (0, 0),
                on_size: None,
            },
        );
        self.scroll_stick_end(view, true);
        view
    }

    /// Calls `f` with the columns and rows that fit the view's box, after every layout that
    /// changed them (the component resizes the emulator and tells the program); and once at the next
    /// layout for the size it has now.
    pub fn terminal_on_size(&mut self, view: NodeIdx, f: TermSizeFn) {
        if let Some(t) = self.terms.get_mut(&view) {
            t.on_size = Some(f);
            t.fit = (0, 0);
            let item = t.item;
            self.layout_dirty.insert(item);
            self.rows.mark(view, dirty::CHILD);
        }
    }

    /// Back to the end (the screen): a key typed or text pasted into the terminal, or new lines
    /// in the history while it was scrolled back.
    pub fn term_follow(&mut self, view: NodeIdx) {
        let Some(t) = self.terms.get_mut(&view) else {
            return;
        };
        if t.at_end {
            return;
        }
        t.at_end = true;
        t.hist_want = None;
        self.scroll_stick_end(view, true);
        self.term_pool_all(view);
    }

    /// Scrolls the view `lines` lines (negative: back into the history), as the Stage's
    /// scrolling would (an intent: the Stage moves the offset and says so).
    pub fn term_scroll_lines(&mut self, view: NodeIdx, lines: i32) {
        let Some(t) = self.terms.get(&view) else {
            return;
        };
        let b = self.rows.lbox[view as usize];
        let lh = t.line_h;
        let rect = if lines < 0 {
            [0.0, (t.offset + lines as f32 * lh).max(0.0), b.w, lh]
        } else {
            [
                0.0,
                t.offset + b.h + (lines.max(1) - 1) as f32 * lh,
                b.w,
                lh,
            ]
        };
        self.scroll_tos.insert(view, rect);
        self.moved_owners.insert(view);
    }

    /// Makes the row nodes of a view again, one per ring row of its copy, each at its screen
    /// row: the screen came whole (the first take, a new size). History rows are made again when
    /// next needed.
    fn term_rows(&mut self, view: NodeIdx) {
        let Some(t) = self.terms.get(&view) else {
            return;
        };
        let (scope, hist_scope, screen, line_h, cw) =
            (t.scope, t.hist_scope, t.screen, t.line_h, t.cw);
        let (cols, rows) = (t.mirror.cols, t.mirror.rows);
        if !self.rt.scope_alive(scope) {
            return;
        }
        self.clear_scope(scope);
        self.clear_scope(hist_scope);
        let row_style = self
            .styles
            .intern_layout(LayoutStyle::row().fixed((cols as f32 * cw).max(1.0), line_h));
        let style = *self.styles.l(row_style);
        let (nodes, holder): (Vec<NodeIdx>, NodeIdx) = self.within(scope, |w| {
            let nodes = (0..rows)
                .map(|s| {
                    let n = w.owner_node(screen, NodeKind::Box, style, Visual::NONE);
                    w.term_rows.insert(
                        n,
                        TermRow {
                            view,
                            src: RowSrc::Screen(s),
                        },
                    );
                    n
                })
                .collect();
            let holder = w.owner_node(
                screen,
                NodeKind::Box,
                LayoutStyle::default().fixed(0.0, 0.0),
                Visual::NONE,
            );
            w.term_rows.insert(
                holder,
                TermRow {
                    view,
                    src: RowSrc::Glyphs,
                },
            );
            (nodes, holder)
        });
        if let Some(t) = self.terms.get_mut(&view) {
            t.rows = nodes;
            t.holder = holder;
            t.listed = 0;
            t.row_style = row_style;
            t.hist_rows.clear();
            t.hist_pool.clear();
            t.hist_span = 0..0;
        }
        self.rows.mark(screen, dirty::CHILD);
        self.rows.mark(view, dirty::CHILD);
        self.term_hist(view);
    }

    /// Whether a turn has terminal work: a view with something to take whose frame has come, or
    /// that has not asked for one yet. (A publication's wake can land while Content is busy and
    /// is then not delivered: the loop's check before parking must see it.)
    pub(crate) fn terms_due(&self) -> bool {
        self.terms
            .values()
            .any(|t| (t.frame || !t.asked) && wants_frame(&self.items, t))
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
    /// Stage for the next frame of every Live view with something to take: rows the ring turned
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
            self.shell
                .push(lince_wire::ShellRequest::FrameRequest { item });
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
        let want = t.hist_want.clone();
        let took = match shared.take(&mut t.mirror, &mut changed, want.as_ref()) {
            Ok(took) => took,
            Err(no) => {
                if let NoTake::Busy = no {
                    t.asked = false;
                    self.term_stats.busy += 1;
                }
                self.term_changed = changed;
                return;
            }
        };
        if took.hist {
            t.hist_want = None;
        }
        if !took.fresh {
            self.term_changed = changed;
            self.term_hist(view);
            return;
        }
        self.term_stats.reads += 1;
        self.term_stats.rows_filled += changed.len() as u64;
        let (hist_end, hist_len) = (t.mirror.hist_end, t.mirror.hist_len);
        let grew = hist_end != took.old_hist.0;
        let longer = hist_len != took.old_hist.1;
        let item = t.item;
        if longer {
            self.rows.mark(view, dirty::CHILD);
            self.layout_dirty.insert(item);
        }
        if grew && !self.terms[&view].at_end {
            self.term_follow(view);
        }
        if took.whole {
            self.term_rows(view);
            self.term_changed = changed;
            return;
        }
        let t = &self.terms[&view];
        let m = &t.mirror;
        let rows = m.rows;
        if m.top != took.old_top {
            if changed.len() == rows as usize {
                let delta = ((m.top as u32 + rows as u32 - took.old_top as u32)
                    % rows.max(1) as u32) as usize;
                if let Some(t) = self.terms.get_mut(&view) {
                    t.rows.rotate_right(delta);
                    for (s, n) in t.rows.iter().enumerate() {
                        if let Some(r) = self.term_rows.get_mut(n) {
                            r.src = RowSrc::Screen(s as u16);
                        }
                    }
                }
            } else {
                let screen = t.screen;
                self.rows.mark(screen, dirty::CHILD);
                self.layout_dirty.insert(item);
                self.term_stats.rows_moved += (rows as usize - changed.len()) as u64;
            }
        }
        let t = &self.terms[&view];
        let m = &t.mirror;
        for &s in &changed {
            self.paint_dirty.insert(t.rows[s as usize]);
        }
        let new_cursor = m.cursor.map(|(r, _)| m.slot(r));
        let old_cursor = took
            .old_cursor
            .map(|(r, _)| ((took.old_top as u32 + r as u32) % rows.max(1) as u32) as u16);
        if took.old_cursor != m.cursor || new_cursor != old_cursor {
            for s in [old_cursor, new_cursor].into_iter().flatten() {
                if let Some(&n) = t.rows.get(s as usize) {
                    self.paint_dirty.insert(n);
                }
            }
        }
        self.term_changed = changed;
        if took.hist || (longer && !self.terms[&view].hist_rows.is_empty()) {
            self.term_hist(view);
        }
    }

    /// The Stage scrolled the scroller of content slot `slot` to `y`: if it is a terminal's view,
    /// its history rows follow. Returns whether it was one.
    pub(crate) fn term_scrolled(&mut self, slot: u32, y: f32) -> bool {
        let Some(view) = self
            .terms
            .keys()
            .copied()
            .find(|v| self.rows.inner[*v as usize] == slot)
        else {
            return false;
        };
        let t = self.terms.get_mut(&view).expect("found above");
        t.offset = y;
        let end = t.mirror.hist_len as f32 * t.line_h;
        t.at_end = y >= end - 0.5;
        self.term_hist(view);
        true
    }

    /// History rows for the lines in and around the viewport (one viewport of overscan on each
    /// side) while scrolled back; none at the end. Lines not held yet are asked for at the next
    /// frame's take.
    fn term_hist(&mut self, view: NodeIdx) {
        let Some(t) = self.terms.get(&view) else {
            return;
        };
        let vh = self.rows.lbox[view as usize].h;
        let m = &t.mirror;
        if t.at_end || m.hist_len == 0 || vh <= 0.0 {
            self.term_pool_all(view);
            return;
        }
        let lh = t.line_h;
        let base = m.hist_base();
        let line = |y: f32| base + (y.max(0.0) / lh) as u64;
        let (see_lo, see_hi) = (
            line(t.offset - vh * 0.5),
            line(t.offset + vh * 1.5).min(m.hist_end),
        );
        if t.hist_span.start <= see_lo
            && see_hi <= t.hist_span.end
            && t.hist_want.is_none()
            && (!t.hist_rows.is_empty() || see_lo >= see_hi)
        {
            return;
        }
        let (lo, hi) = (
            line(t.offset - vh),
            (line(t.offset + 2.0 * vh) + 1).min(m.hist_end),
        );
        if lo >= hi {
            self.term_pool_all(view);
            return;
        }
        let held = m.hist_lo <= lo && hi <= m.hist_lo + m.hist.len() as u64;
        if !held {
            if let Some(t) = self.terms.get_mut(&view) {
                t.hist_want = Some(lo..hi);
            }
            return;
        }
        let item = t.item;
        let hist_scope = t.hist_scope;
        let row_style = *self.styles.l(t.row_style);
        let mut kept: Vec<(u64, NodeIdx)> = Vec::new();
        let mut freed: Vec<NodeIdx> = Vec::new();
        for &(n, node) in &t.hist_rows {
            if (lo..hi).contains(&n) {
                kept.push((n, node));
            } else {
                freed.push(node);
            }
        }
        let have: rustc_hash::FxHashSet<u64> = kept.iter().map(|k| k.0).collect();
        let missing: Vec<u64> = (lo..hi).filter(|n| !have.contains(n)).collect();
        for &node in &freed {
            if let Some(r) = self.term_rows.get_mut(&node) {
                r.src = RowSrc::Idle;
            }
            self.paint_dirty.insert(node);
        }
        let mut pool = std::mem::take(&mut self.terms.get_mut(&view).expect("view").hist_pool);
        pool.extend(freed);
        for n in missing {
            let node = match pool.pop() {
                Some(node) => node,
                None => self.within(hist_scope, |w| {
                    w.owner_node(view, NodeKind::Box, row_style, Visual::NONE)
                }),
            };
            self.term_rows.insert(
                node,
                TermRow {
                    view,
                    src: RowSrc::History(n),
                },
            );
            self.paint_dirty.insert(node);
            kept.push((n, node));
            self.term_stats.hist_rows_filled += 1;
        }
        if let Some(t) = self.terms.get_mut(&view) {
            t.hist_rows = kept;
            t.hist_pool = pool;
            t.hist_span = lo..hi;
        }
        self.rows.mark(view, dirty::CHILD);
        self.layout_dirty.insert(item);
    }

    /// Every history row of a view goes to the pool (it draws nothing).
    fn term_pool_all(&mut self, view: NodeIdx) {
        let Some(t) = self.terms.get_mut(&view) else {
            return;
        };
        t.hist_span = 0..0;
        if t.hist_rows.is_empty() {
            return;
        }
        let rows: Vec<(u64, NodeIdx)> = std::mem::take(&mut t.hist_rows);
        for &(_, node) in &rows {
            t.hist_pool.push(node);
        }
        for (_, node) in rows {
            if let Some(r) = self.term_rows.get_mut(&node) {
                r.src = RowSrc::Idle;
            }
            self.paint_dirty.insert(node);
        }
    }

    /// After a layout of `item`: each of its terminal views whose box fits another grid size
    /// reports it (once per size).
    pub(crate) fn terms_sized(&mut self, item: ItemId) {
        let World {
            terms,
            rows,
            term_stats,
            ..
        } = self;
        let mut calls: Vec<(TermSizeFn, u16, u16)> = Vec::new();
        for (&view, t) in terms.iter_mut() {
            if t.item != item {
                continue;
            }
            let b = rows.lbox[view as usize];
            if b.w <= 0.0 || b.h <= 0.0 {
                continue;
            }
            let fit = |len: f32, cell: f32| ((len / cell).floor() as u16).clamp(1, MAX_SIDE);
            let size = (fit(b.w, t.cw), fit(b.h, t.line_h));
            if size != t.fit {
                t.fit = size;
                if let Some(f) = &t.on_size {
                    calls.push((f.clone(), size.0, size.1));
                    term_stats.resizes += 1;
                }
            }
        }
        for (f, cols, rows) in calls {
            f(cols, rows);
        }
    }

    /// The text a terminal shows on screen row `row` (tests, copying).
    pub fn term_row_text(&self, view: NodeIdx, row: u16) -> Option<Arc<str>> {
        let m = &self.terms.get(&view)?.mirror;
        if row >= m.rows {
            return None;
        }
        let s = m.slot(row) as usize * m.cols as usize;
        Some(Arc::from(cells_text(
            &m.cells[s..s + m.cols as usize],
            &m.clusters,
        )))
    }

    /// The text of the history line a history row shows, by its number (tests).
    pub fn term_history_row_text(&self, view: NodeIdx, n: u64) -> Option<Arc<str>> {
        let t = self.terms.get(&view)?;
        t.hist_rows.iter().find(|r| r.0 == n)?;
        Some(Arc::from(cells_text(
            t.mirror.hist_line(n)?,
            &t.mirror.clusters,
        )))
    }

    /// The numbers of the history lines that history rows show, in order (tests).
    pub fn term_history_rows(&self, view: NodeIdx) -> Vec<u64> {
        let mut v: Vec<u64> = self
            .terms
            .get(&view)
            .map(|t| t.hist_rows.iter().map(|r| r.0).collect())
            .unwrap_or_default();
        v.sort_unstable();
        v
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

/// Places the children of a terminal's view (the screen's box below the history, history rows at
/// their lines) or of its screen's box (each ring row at the screen row it shows), with no layout
/// styles per position. Returns whether `n` was one of those.
pub(crate) fn place(w: &mut World, n: NodeIdx) -> bool {
    let (view, is_view) = if w.terms.contains_key(&n) {
        (n, true)
    } else if let Some(&v) = w.term_screens.get(&n) {
        (v, false)
    } else {
        return false;
    };
    let Some(t) = w.terms.get(&view) else {
        return false;
    };
    let lh = t.line_h;
    let m = &t.mirror;
    let mut at: Vec<(NodeIdx, f32)> = Vec::with_capacity(if is_view {
        1 + t.hist_rows.len()
    } else {
        t.rows.len()
    });
    if is_view {
        let base = m.hist_base();
        at.push((t.screen, m.hist_len as f32 * lh));
        at.extend(
            t.hist_rows
                .iter()
                .map(|&(line, node)| (node, line.saturating_sub(base) as f32 * lh)),
        );
    } else {
        at.extend(
            t.rows
                .iter()
                .enumerate()
                .map(|(s, &node)| (node, m.screen_row(s as u16) as f32 * lh)),
        );
    }
    for (c, y) in at {
        if w.rows.is_live(c) {
            crate::layout::set_pos(w, c, 0.0, y);
        }
    }
    let kids: Vec<NodeIdx> = w.rows.children(n).collect();
    for c in kids {
        let r = w.layout_resized.contains(&c);
        crate::layout::place(w, c, r);
    }
    true
}

/// What a terminal row's encoding gave: the bounds of its prims, whether it drew a glyph, and a
/// holder to list the view's glyphs again (a row met a glyph not listed yet).
pub(crate) struct RowOut {
    pub bounds: Rect,
    pub glyphs: bool,
    pub relist: Option<NodeIdx>,
}

impl RowOut {
    const EMPTY: RowOut = RowOut {
        bounds: Rect::EMPTY,
        glyphs: false,
        relist: None,
    };
}

/// The prims of a terminal row, straight from its cells (`02c` §7.2): one rectangle per run of a
/// background colour other than the default, one glyph per cell through the view's
/// [`crate::text::CellTable`] (a cluster's glyphs, shaped once), underlines, the cursor's block.
/// In the row's own space. A screen row looks at the cells its [`RowMeta`] says draw and skips
/// the background and underline passes when it has none; its glyphs are listed by the view's
/// holder (C-95), a history row lists its own on `uses`.
pub(crate) fn emit_row(
    w: &mut World,
    row: TermRow,
    node: u32,
    clip: u32,
    prims: &mut Vec<Prim>,
    uses: &mut Vec<(u32, u32)>,
) -> RowOut {
    let World {
        terms,
        term_tables,
        text,
        styles,
        ..
    } = w;
    let Some(t) = terms.get_mut(&row.view) else {
        return RowOut::EMPTY;
    };
    let Some(table) = term_tables.get_mut(&t.style) else {
        return RowOut::EMPTY;
    };
    let m = &t.mirror;
    let cols = m.cols as usize;
    let (cells, cursor, meta, listing): (&[Cell], Option<usize>, RowMeta, bool) = match row.src {
        RowSrc::Screen(slot) => {
            if slot >= m.rows {
                return RowOut::EMPTY;
            }
            let s = slot as usize * cols;
            let cursor = m
                .cursor
                .filter(|&(r, _)| m.slot(r) == slot)
                .map(|(_, c)| (c as usize).min(cols.saturating_sub(1)));
            (
                &m.cells[s..s + cols],
                cursor,
                m.meta.get(slot as usize).copied().unwrap_or(RowMeta {
                    ext: m.cols,
                    bg: true,
                    ul: true,
                }),
                false,
            )
        }
        RowSrc::History(n) => match m.hist_line(n) {
            Some(line) => {
                let cells = &line[..line.len().min(cols.max(1))];
                (
                    cells,
                    None,
                    RowMeta {
                        ext: cells.len() as u16,
                        bg: true,
                        ul: true,
                    },
                    true,
                )
            }
            None => return RowOut::EMPTY,
        },
        RowSrc::Idle => return RowOut::EMPTY,
        RowSrc::Glyphs => {
            table.list_glyphs(uses);
            t.listed = table.glyph_count();
            return RowOut::EMPTY;
        }
    };
    let st = *styles.t(t.style);
    let (cw, lh, base) = (t.cw, t.line_h, table.baseline);
    let blank = m.blank;
    let rect = |prims: &mut Vec<Prim>, a: usize, b: usize, y: f32, h: f32, colour: u32| {
        prims.push(Prim::rect(
            Kind::Rect,
            [a as f32 * cw, y, (b - a) as f32 * cw, h],
            colour,
            0,
            StyleId(0),
            node,
            clip,
        ));
    };
    let all = cells;
    let end = (meta.ext as usize).min(cells.len());
    let cells = &cells[..end];
    prims.reserve(end + 2);
    if meta.bg {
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
    }
    let stamp = if listing { table.begin_uses() } else { 0 };
    let first = prims.len();
    let glyph_style = Prim::pack_style(Kind::Glyph, 0, 0);
    for (c, cell) in cells.iter().enumerate() {
        if cell.ch <= ' ' {
            continue;
        }
        let x0 = c as f32 * cw;
        if !listing && cell.flags == 0 && (cell.ch as u32) < 128 {
            if let Some(mut a) = table.plain_prim(text, cell.ch) {
                a[0] += x0;
                prims.push(Prim {
                    a,
                    colour: cell.fg,
                    style: glyph_style,
                    node,
                    clip,
                });
            }
            continue;
        }
        if cell.flags & cell_flags::SPACER != 0 {
            continue;
        }
        let style = (cell.flags & cell_flags::BOLD != 0) as u8
            | (((cell.flags & cell_flags::ITALIC != 0) as u8) << 1);
        if cell.flags & cell_flags::CLUSTER != 0 {
            let Some(cluster) = cluster_index(cell.ch).and_then(|i| m.clusters.get(i)) else {
                continue;
            };
            let wide = cell.flags & cell_flags::WIDE != 0;
            for i in table.cluster(text, cluster, style, if wide { 2 } else { 1 }) {
                let g = table.cluster_glyph(i);
                prims.push(Prim::glyph(
                    [x0 + g.x, g.y],
                    g.slot,
                    g.font,
                    cell.fg,
                    node,
                    clip,
                ));
                if listing && table.first_use(g.id, stamp) {
                    uses.push((g.font, g.slot));
                }
            }
            continue;
        }
        let Some(g) = table.get(text, cell.ch, style) else {
            continue;
        };
        prims.push(Prim::glyph(
            [x0 + g.x, g.y],
            g.slot,
            g.font,
            cell.fg,
            node,
            clip,
        ));
        if listing && table.first_use(g.id, stamp) {
            uses.push((g.font, g.slot));
        }
    }
    let glyphs = prims.len() > first;
    if meta.ul {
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
    if let Some(c) = cursor {
        let wide = all.get(c).is_some_and(|x| x.flags & cell_flags::WIDE != 0);
        rect(
            prims,
            c,
            c + if wide { 2 } else { 1 },
            0.0,
            lh,
            fade(blank.fg, 128),
        );
    }
    let top = (base - st.size).min(0.0);
    let bottom = lh.max(base + st.size * 0.3);
    let relist = (!listing && table.glyph_count() > t.listed).then_some(t.holder);
    RowOut {
        bounds: Rect::from_xywh(0.0, top, cols as f32 * cw + cw, bottom - top),
        glyphs,
        relist,
    }
}
