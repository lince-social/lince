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

pub mod cell_flags {
    pub const BOLD: u8 = 1;
    pub const UNDERLINE: u8 = 2;
    pub const ITALIC: u8 = 4;
    pub const WIDE: u8 = 8;
    pub const SPACER: u8 = 16;
    pub const CLUSTER: u8 = 32;
}

pub const MAX_SIDE: u16 = 1024;

pub const HISTORY_LINES: usize = 10_000;

pub const MAX_CLUSTER_BYTES: usize = 1024;

pub const MAX_CLUSTERS: u32 = 0xFFFE;

const CLUSTER_BASE: u32 = 0x10_0000;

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

pub type Line = Arc<[Cell]>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowMeta {
    pub ext: u16,
    pub bg: bool,
    pub ul: bool,
}

impl RowMeta {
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

#[inline]
fn cluster_index(ch: char) -> Option<usize> {
    (ch as u32).checked_sub(CLUSTER_BASE).map(|i| i as usize)
}

#[derive(Clone, Debug)]
pub struct Grid {
    cols: u16,
    rows: u16,
    cells: Vec<Cell>,
    top: u16,
    meta: Vec<RowMeta>,
    dirty: Vec<bool>,
    scrolled: u32,
    resized: bool,
    touched: bool,
    sent_cursor: ((u16, u16), bool),
    pub cursor: (u16, u16),
    pub cursor_visible: bool,
    pub blank: Cell,
    history: VecDeque<Line>,
    history_lost: u64,
    history_cleared: bool,
    pub keep_history: bool,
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

    pub fn row(&self, row: u16) -> &[Cell] {
        let s = self.start(row.min(self.rows - 1));
        &self.cells[s..s + self.cols as usize]
    }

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

    pub fn row_text(&self, row: u16) -> String {
        cells_text(self.row(row), &self.clusters)
    }

    fn line_of(&self, row: u16) -> Line {
        let cells = self.row(row);
        let end = cells
            .iter()
            .rposition(|c| c.draws(self.blank.bg))
            .map_or(0, |i| i + 1);
        Arc::from(&cells[..end])
    }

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

    pub fn scroll_up(&mut self, n: u16) {
        if n == 0 {
            return;
        }
        self.push_history(n);
        self.turn(n);
    }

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

    fn copy_row(&mut self, from: u16, to: u16) {
        let (s, d) = (self.start(from), self.start(to));
        let cols = self.cols as usize;
        self.cells.copy_within(s..s + cols, d);
        self.dirty[to as usize] = true;
        self.touched = true;
    }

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

    pub fn snapshot(&self) -> Vec<Cell> {
        (0..self.rows)
            .flat_map(|r| self.row(r).iter().copied())
            .collect()
    }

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

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_cleared = true;
        self.touched = true;
    }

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

    pub fn cluster_text(&self, ch: char) -> Option<&str> {
        cluster_index(ch)
            .and_then(|i| self.clusters.get(i))
            .map(|t| &**t)
    }

    pub fn history_pending(&self) -> usize {
        self.history.len()
    }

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

    pub fn row_meta(&self, row: u16) -> RowMeta {
        self.meta[self.start(row.min(self.rows - 1)) / self.cols as usize]
    }

    pub fn mark_all(&mut self) {
        self.dirty.iter_mut().for_each(|d| *d = true);
        self.touched = true;
    }

    pub fn changed(&self) -> bool {
        self.touched || (self.cursor, self.cursor_visible) != self.sent_cursor
    }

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

#[derive(Debug)]
struct Published {
    grid: Grid,
    seqs: Vec<u64>,
    seq: u64,
    size_seq: u64,
    history: VecDeque<Line>,
    hist_end: u64,
}

impl Published {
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

#[derive(Debug)]
pub struct TermShared {
    screen: Mutex<Published>,
    seq: AtomicU64,
    fresh: AtomicBool,
    wake: OnceLock<Arc<lince_wire::Wake>>,
}

struct Took {
    fresh: bool,
    whole: bool,
    old_top: u16,
    old_cursor: Option<(u16, u16)>,
    old_hist: (u64, u32),
    hist: bool,
}

enum NoTake {
    Nothing,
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

    pub fn taken(&self) -> bool {
        !self.fresh.load(Ordering::Acquire)
    }

    pub fn generation(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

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

    pub fn read<R>(&self, f: impl FnOnce(&Grid) -> R) -> R {
        f(&locked(&self.screen).grid)
    }

    pub fn history_len(&self) -> (usize, u64) {
        let p = locked(&self.screen);
        (p.history.len(), p.hist_end)
    }

    pub fn history_text(&self, back: usize) -> Option<String> {
        let p = locked(&self.screen);
        let n = p.history.len();
        let line = p.history.get(n.checked_sub(back)?)?;
        Some(cells_text(line, &p.grid.clusters))
    }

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

#[derive(Clone, Debug, Default)]
struct Mirror {
    cols: u16,
    rows: u16,
    top: u16,
    cells: Vec<Cell>,
    meta: Vec<RowMeta>,
    seq: u64,
    blank: Cell,
    cursor: Option<(u16, u16)>,
    clusters: Vec<Arc<str>>,
    hist_end: u64,
    hist_len: u32,
    hist_lo: u64,
    hist: Vec<Line>,
}

impl Mirror {
    #[inline]
    fn screen_row(&self, s: u16) -> u16 {
        ((s as u32 + self.rows as u32 - self.top as u32) % self.rows.max(1) as u32) as u16
    }

    #[inline]
    fn slot(&self, r: u16) -> u16 {
        ((self.top as u32 + r as u32) % self.rows.max(1) as u32) as u16
    }

    #[inline]
    fn hist_base(&self) -> u64 {
        self.hist_end - self.hist_len as u64
    }

    fn hist_line(&self, n: u64) -> Option<&Line> {
        n.checked_sub(self.hist_lo)
            .and_then(|i| self.hist.get(i as usize))
    }
}

pub type TermSizeFn = Rc<dyn Fn(u16, u16)>;

pub struct TermView {
    shared: Arc<TermShared>,
    item: ItemId,
    style: TextStyleId,
    line_h: f32,
    cw: f32,
    scope: ScopeId,
    hist_scope: ScopeId,
    screen: NodeIdx,
    rows: Vec<NodeIdx>,
    holder: NodeIdx,
    listed: usize,
    row_style: LayoutStyleId,
    mirror: Mirror,
    asked: bool,
    frame: bool,
    hist_rows: Vec<(u64, NodeIdx)>,
    hist_pool: Vec<NodeIdx>,
    hist_want: Option<Range<u64>>,
    hist_span: Range<u64>,
    offset: f32,
    at_end: bool,
    fit: (u16, u16),
    on_size: Option<TermSizeFn>,
}

impl TermView {
    pub fn rows_len(&self) -> usize {
        self.rows.len()
    }

    pub fn shared(&self) -> &Arc<TermShared> {
        &self.shared
    }

    pub fn at_end(&self) -> bool {
        self.at_end
    }

    pub fn history_rows(&self) -> usize {
        self.hist_rows.len()
    }

    pub fn fit(&self) -> (u16, u16) {
        self.fit
    }

    pub fn line_h(&self) -> f32 {
        self.line_h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSrc {
    Screen(u16),
    History(u64),
    Idle,
    Glyphs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermRow {
    pub view: NodeIdx,
    pub src: RowSrc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TermStats {
    pub reads: u64,
    pub rows_filled: u64,
    pub rows_moved: u64,
    pub busy: u64,
    pub hist_rows_filled: u64,
    pub resizes: u64,
}

fn fade(c: u32, a: u32) -> u32 {
    let m = |x: u32| ((x & 0xFF) * a + 127) / 255;
    m(c) | (m(c >> 8) << 8) | (m(c >> 16) << 16) | (m(c >> 24) << 24)
}

fn wants_frame(items: &FxHashMap<ItemId, crate::world::Item>, t: &TermView) -> bool {
    (t.shared.generation() > t.mirror.seq || t.hist_want.is_some())
        && items.get(&t.item).is_some_and(|i| i.demand == Lod::Live)
}

impl World {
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

    pub fn terminal_on_size(&mut self, view: NodeIdx, f: TermSizeFn) {
        if let Some(t) = self.terms.get_mut(&view) {
            t.on_size = Some(f);
            t.fit = (0, 0);
            let item = t.item;
            self.layout_dirty.insert(item);
            self.rows.mark(view, dirty::CHILD);
        }
    }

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

    pub(crate) fn terms_due(&self) -> bool {
        self.terms
            .values()
            .any(|t| (t.frame || !t.asked) && wants_frame(&self.items, t))
    }

    pub(crate) fn term_frame(&mut self, item: ItemId) {
        for t in self.terms.values_mut().filter(|t| t.item == item) {
            t.frame = true;
            t.asked = false;
        }
    }

    pub(crate) fn term_shown(&mut self, item: ItemId) {
        for t in self.terms.values_mut().filter(|t| t.item == item) {
            t.asked = false;
        }
    }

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

    pub fn term_history_row_text(&self, view: NodeIdx, n: u64) -> Option<Arc<str>> {
        let t = self.terms.get(&view)?;
        t.hist_rows.iter().find(|r| r.0 == n)?;
        Some(Arc::from(cells_text(
            t.mirror.hist_line(n)?,
            &t.mirror.clusters,
        )))
    }

    pub fn term_history_rows(&self, view: NodeIdx) -> Vec<u64> {
        let mut v: Vec<u64> = self
            .terms
            .get(&view)
            .map(|t| t.hist_rows.iter().map(|r| r.0).collect())
            .unwrap_or_default();
        v.sort_unstable();
        v
    }

    pub fn term_row_node(&self, view: NodeIdx, row: u16) -> Option<NodeIdx> {
        let t = self.terms.get(&view)?;
        if row >= t.mirror.rows {
            return None;
        }
        t.rows.get(t.mirror.slot(row) as usize).copied()
    }
}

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
