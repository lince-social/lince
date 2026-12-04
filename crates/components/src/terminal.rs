//! The terminal (`05b` §8): an emulator of the VT/xterm control sequences a shell and its programs
//! use, on a thread of its own per session. It parses into a screen of its own, holding no lock,
//! and publishes what changed into Content's shared screen (`lince_content::term`) once Content
//! has taken the last publication or before it waits for more output; Content takes the rows that
//! changed once per frame. Keys go back to the program as bytes. The program's output comes from
//! the Backend's command session (a `Session` is fed with it); the session outlives the item, so a
//! program never blocks while no view shows it.
//!
//! The emulator covers what shells, editors and progress output use: printable text (UTF-8, wide
//! characters on two cells, combining marks and zero-width-joined characters on the cell before
//! as one cluster), the C0 controls, cursor movement and saving, erasing, inserting and deleting
//! characters and lines, scroll regions, scrolling, SGR (bold, italic, underline, inverse; 16, 256
//! and 24-bit colours), cursor visibility, the window title, the alternate screen (kept apart
//! from the primary one, which alone feeds the history), erasing the history (`CSI 3 J`). Not
//! covered: mouse reporting, replies to device queries.

use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::term::{Cell, Grid, TermShared, cell_flags};
use lince_content::text::keys::keysym;
use lince_content::text::{is_combining, is_wide};
use lince_content::vocab::{ItemId, Mods};
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// The default colours.
pub const FG: u32 = rgba(220, 222, 228, 255);
/// The screen: black, as the old Terminal's (a literal there; put up for the owner's review).
pub const BG: u32 = rgba(0, 0, 0, 255);

/// The 16 base colours, then the 6 × 6 × 6 cube and 24 greys of xterm's 256.
pub fn palette() -> [u32; 256] {
    const BASE: [(u8, u8, u8); 16] = [
        (40, 42, 54),
        (220, 50, 47),
        (80, 160, 60),
        (200, 160, 40),
        (38, 120, 210),
        (180, 80, 180),
        (40, 160, 160),
        (200, 202, 208),
        (98, 100, 110),
        (240, 90, 80),
        (120, 200, 100),
        (240, 200, 80),
        (100, 160, 240),
        (220, 130, 220),
        (90, 200, 200),
        (250, 250, 252),
    ];
    let mut p = [0u32; 256];
    for (i, (r, g, b)) in BASE.iter().enumerate() {
        p[i] = rgba(*r, *g, *b, 255);
    }
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    for i in 0..216 {
        p[16 + i] = rgba(STEPS[i / 36], STEPS[(i / 6) % 6], STEPS[i % 6], 255);
    }
    for i in 0..24 {
        let v = (8 + 10 * i) as u8;
        p[232 + i] = rgba(v, v, v, 255);
    }
    p
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Colour {
    Default,
    Index(u8),
    Rgb(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Csi,
    Osc,
    OscEscape,
    /// A charset designation's one byte follows.
    Charset,
}

/// A VT/xterm emulator writing a [`Grid`].
pub struct Vt {
    state: State,
    params: Vec<u32>,
    param: Option<u32>,
    private: bool,
    osc: Vec<u8>,
    utf8: [u8; 4],
    utf8_len: usize,
    utf8_need: usize,
    fg: Colour,
    bg: Colour,
    flags: u8,
    inverse: bool,
    row: u16,
    col: u16,
    saved: (u16, u16),
    wrap_next: bool,
    /// The scroll region: rows `top..bottom`.
    top: u16,
    bottom: u16,
    palette: [u32; 256],
    pub title: String,
    /// The primary screen while the alternate one shows: its columns and cells.
    alt: Option<(u16, Vec<Cell>)>,
    /// The last character attached was a zero-width joiner: the next one joins its cluster.
    join_next: bool,
}

impl Default for Vt {
    fn default() -> Self {
        Vt::new()
    }
}

impl Vt {
    pub fn new() -> Vt {
        Vt {
            state: State::Ground,
            params: Vec::new(),
            param: None,
            private: false,
            osc: Vec::new(),
            utf8: [0; 4],
            utf8_len: 0,
            utf8_need: 0,
            fg: Colour::Default,
            bg: Colour::Default,
            flags: 0,
            inverse: false,
            row: 0,
            col: 0,
            saved: (0, 0),
            wrap_next: false,
            top: 0,
            bottom: u16::MAX,
            palette: palette(),
            title: String::new(),
            alt: None,
            join_next: false,
        }
    }

    fn colour(&self, c: Colour, default: u32, bold: bool) -> u32 {
        match c {
            Colour::Default => default,
            Colour::Index(i) if bold && i < 8 => self.palette[i as usize + 8],
            Colour::Index(i) => self.palette[i as usize],
            Colour::Rgb(c) => c,
        }
    }

    /// The cell the pen writes.
    fn pen(&self, g: &Grid, ch: char) -> Cell {
        let bold = self.flags & cell_flags::BOLD != 0;
        let mut fg = self.colour(self.fg, g.blank.fg, bold);
        let mut bg = self.colour(self.bg, g.blank.bg, false);
        if self.inverse {
            std::mem::swap(&mut fg, &mut bg);
        }
        Cell {
            ch,
            fg,
            bg,
            flags: self.flags & (cell_flags::BOLD | cell_flags::UNDERLINE | cell_flags::ITALIC),
        }
    }

    /// An empty cell in the pen's background (what erasing leaves).
    fn erased(&self, g: &Grid) -> Cell {
        let mut c = g.blank;
        if self.bg != Colour::Default || self.inverse {
            c.bg = self.pen(g, ' ').bg;
        }
        c
    }

    fn bottom(&self, g: &Grid) -> u16 {
        self.bottom.min(g.rows())
    }

    /// The screen took a new size and `shift` rows left at its top ([`Grid::resize`]): the
    /// cursor moves with the rows, and it and the scroll region stay inside the screen.
    pub fn fit(&mut self, g: &Grid, shift: u16) {
        self.row = self.row.saturating_sub(shift);
        self.saved.0 = self.saved.0.saturating_sub(shift);
        self.row = self.row.min(g.rows() - 1);
        self.col = self.col.min(g.cols() - 1);
        self.saved = (
            self.saved.0.min(g.rows() - 1),
            self.saved.1.min(g.cols() - 1),
        );
        self.wrap_next = false;
        if self.top >= g.rows() {
            self.top = 0;
            self.bottom = u16::MAX;
        }
    }

    /// Feeds the program's output.
    pub fn feed(&mut self, g: &mut Grid, bytes: &[u8]) {
        for &b in bytes {
            self.byte(g, b);
        }
        g.cursor = (self.row.min(g.rows() - 1), self.col.min(g.cols() - 1));
    }

    fn byte(&mut self, g: &mut Grid, b: u8) {
        match self.state {
            State::Ground => self.ground(g, b),
            State::Escape => self.escape(g, b),
            State::Csi => self.csi(g, b),
            State::Osc => match b {
                0x07 => self.osc_end(),
                0x1b => self.state = State::OscEscape,
                _ if self.osc.len() < 4096 => self.osc.push(b),
                _ => {}
            },
            State::OscEscape => {
                self.osc_end();
                if b != b'\\' {
                    self.escape(g, b);
                }
            }
            State::Charset => self.state = State::Ground,
        }
    }

    fn ground(&mut self, g: &mut Grid, b: u8) {
        if self.utf8_need > 0 {
            if b & 0xC0 == 0x80 {
                self.utf8[self.utf8_len] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_need {
                    let ch = std::str::from_utf8(&self.utf8[..self.utf8_len])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('\u{fffd}');
                    self.utf8_need = 0;
                    self.print(g, ch);
                }
                return;
            }
            self.utf8_need = 0;
            self.print(g, '\u{fffd}');
        }
        if b < 0x20 || b == 0x7f {
            self.join_next = false;
        }
        match b {
            0x1b => {
                self.state = State::Escape;
            }
            0x07 => {}
            0x08 => {
                self.col = self.col.saturating_sub(1);
                self.wrap_next = false;
            }
            0x09 => {
                self.col = ((self.col / 8 + 1) * 8).min(g.cols() - 1);
                self.wrap_next = false;
            }
            0x0a..=0x0c => self.linefeed(g),
            0x0d => {
                self.col = 0;
                self.wrap_next = false;
            }
            0x00..=0x1f | 0x7f => {}
            0x20..=0x7e => self.print(g, b as char),
            _ => {
                let need = if b & 0xE0 == 0xC0 {
                    2
                } else if b & 0xF0 == 0xE0 {
                    3
                } else if b & 0xF8 == 0xF0 {
                    4
                } else {
                    0
                };
                if need == 0 {
                    self.print(g, '\u{fffd}');
                } else {
                    self.utf8[0] = b;
                    self.utf8_len = 1;
                    self.utf8_need = need;
                }
            }
        }
    }

    fn print(&mut self, g: &mut Grid, ch: char) {
        if is_combining(ch) || std::mem::take(&mut self.join_next) {
            self.attach(g, ch);
            return;
        }
        let w: u16 = if is_wide(ch) { 2 } else { 1 };
        let cols = g.cols();
        if self.wrap_next || self.col + w > cols {
            self.col = 0;
            self.wrap_next = false;
            self.linefeed(g);
        }
        let mut cell = self.pen(g, ch);
        if w == 2 {
            cell.flags |= cell_flags::WIDE;
            g.set(self.row, self.col, cell);
            g.set(
                self.row,
                self.col + 1,
                Cell {
                    ch: ' ',
                    flags: cell_flags::SPACER,
                    ..cell
                },
            );
        } else {
            g.set(self.row, self.col, cell);
        }
        self.col += w;
        if self.col >= cols {
            self.col = cols - 1;
            self.wrap_next = true;
        }
    }

    /// Adds `ch` to the cluster of the cell before the cursor (the cursor's own while a wrap is
    /// pending: it stands on the last character), shaped once as a whole by each view.
    fn attach(&mut self, g: &mut Grid, ch: char) {
        let (row, mut col) = if self.wrap_next {
            (self.row, self.col)
        } else {
            match self.col.checked_sub(1) {
                Some(c) => (self.row, c),
                None => return,
            }
        };
        let mut cell = g.cell(row, col);
        if cell.flags & cell_flags::SPACER != 0 && col > 0 {
            col -= 1;
            cell = g.cell(row, col);
        }
        let mut text = String::new();
        match (cell.flags & cell_flags::CLUSTER != 0)
            .then(|| g.cluster_text(cell.ch))
            .flatten()
        {
            Some(t) => text.push_str(t),
            None => text.push(cell.ch),
        }
        text.push(ch);
        if let Some(c) = g.cluster(&text) {
            cell.ch = c;
            cell.flags |= cell_flags::CLUSTER;
            g.set(row, col, cell);
        }
        self.join_next = ch == '\u{200D}';
    }

    /// The alternate screen shows: the primary one is kept apart, and nothing scrolled on the
    /// alternate one goes into the history.
    fn enter_alt(&mut self, g: &mut Grid, save_cursor: bool) {
        if self.alt.is_some() {
            return;
        }
        if save_cursor {
            self.saved = (self.row, self.col);
        }
        self.alt = Some((g.cols(), g.snapshot()));
        g.keep_history = false;
        for r in 0..g.rows() {
            g.clear(r, 0..g.cols());
        }
    }

    /// Back to the primary screen as it was.
    fn leave_alt(&mut self, g: &mut Grid, restore_cursor: bool) {
        let Some((cols, cells)) = self.alt.take() else {
            return;
        };
        g.restore(cols, &cells);
        g.keep_history = true;
        if restore_cursor {
            (self.row, self.col) = self.saved;
            self.row = self.row.min(g.rows() - 1);
            self.col = self.col.min(g.cols() - 1);
        }
    }

    fn linefeed(&mut self, g: &mut Grid) {
        let bottom = self.bottom(g);
        if self.row + 1 == bottom {
            if self.top == 0 && bottom == g.rows() {
                g.scroll_up(1);
            } else {
                g.scroll_region_up(self.top..bottom, 1);
            }
        } else if self.row + 1 < g.rows() {
            self.row += 1;
        }
    }

    fn reverse_index(&mut self, g: &mut Grid) {
        if self.row == self.top {
            let bottom = self.bottom(g);
            g.scroll_region_down(self.top..bottom, 1);
        } else {
            self.row = self.row.saturating_sub(1);
        }
    }

    fn escape(&mut self, g: &mut Grid, b: u8) {
        self.state = State::Ground;
        match b {
            b'[' => {
                self.state = State::Csi;
                self.params.clear();
                self.param = None;
                self.private = false;
            }
            b']' => {
                self.state = State::Osc;
                self.osc.clear();
            }
            b'(' | b')' | b'*' | b'+' => self.state = State::Charset,
            b'7' => self.saved = (self.row, self.col),
            b'8' => (self.row, self.col) = self.saved,
            b'D' => self.linefeed(g),
            b'E' => {
                self.col = 0;
                self.linefeed(g);
            }
            b'M' => self.reverse_index(g),
            b'c' => {
                let p = self.palette;
                *self = Vt::new();
                self.palette = p;
                g.keep_history = true;
                for r in 0..g.rows() {
                    g.clear(r, 0..g.cols());
                }
            }
            _ => {}
        }
    }

    fn osc_end(&mut self) {
        self.state = State::Ground;
        let s = String::from_utf8_lossy(&self.osc).into_owned();
        if let Some(t) = s.strip_prefix("0;").or_else(|| s.strip_prefix("2;")) {
            self.title = t.chars().take(256).collect();
        }
    }

    fn csi(&mut self, g: &mut Grid, b: u8) {
        match b {
            b'0'..=b'9' => {
                let d = (b - b'0') as u32;
                self.param = Some(
                    self.param
                        .unwrap_or(0)
                        .saturating_mul(10)
                        .saturating_add(d)
                        .min(65_535),
                );
            }
            b';' | b':' => {
                self.params.push(self.param.take().unwrap_or(0));
            }
            b'?' | b'>' | b'=' => self.private = true,
            0x20..=0x2f => {}
            0x40..=0x7e => {
                if let Some(p) = self.param.take() {
                    self.params.push(p);
                }
                self.state = State::Ground;
                let params = std::mem::take(&mut self.params);
                self.dispatch(g, b, &params);
                self.params = params;
            }
            0x18 | 0x1a => self.state = State::Ground,
            _ => {}
        }
    }

    fn dispatch(&mut self, g: &mut Grid, f: u8, p: &[u32]) {
        let n = |i: usize| {
            p.get(i)
                .copied()
                .filter(|v| *v > 0)
                .unwrap_or(1)
                .min(65_535) as u16
        };
        let (rows, cols) = (g.rows(), g.cols());
        if self.private {
            if f == b'h' || f == b'l' {
                let on = f == b'h';
                for &m in p {
                    match m {
                        25 => g.cursor_visible = on,
                        47 | 1047 | 1049 if on => self.enter_alt(g, m == 1049),
                        47 | 1047 | 1049 => self.leave_alt(g, m == 1049),
                        _ => {}
                    }
                }
            }
            return;
        }
        self.wrap_next = false;
        match f {
            b'A' => {
                self.row = self.row.saturating_sub(n(0)).max(if self.row >= self.top {
                    self.top
                } else {
                    0
                })
            }
            b'B' | b'e' => {
                self.row = (self.row + n(0))
                    .min(self.bottom(g).max(self.row + 1) - 1)
                    .min(rows - 1)
            }
            b'C' | b'a' => self.col = (self.col + n(0)).min(cols - 1),
            b'D' => self.col = self.col.saturating_sub(n(0)),
            b'E' => {
                self.row = (self.row + n(0)).min(rows - 1);
                self.col = 0;
            }
            b'F' => {
                self.row = self.row.saturating_sub(n(0));
                self.col = 0;
            }
            b'G' | b'`' => self.col = (n(0) - 1).min(cols - 1),
            b'd' => self.row = (n(0) - 1).min(rows - 1),
            b'H' | b'f' => {
                self.row = (n(0) - 1).min(rows - 1);
                self.col = (n(1) - 1).min(cols - 1);
            }
            b'J' => {
                let e = self.erased(g);
                let mode = p.first().copied().unwrap_or(0);
                let (r, c) = (self.row, self.col);
                let erase_row = |g: &mut Grid, row: u16, from: u16, to: u16| {
                    for col in from..to.min(g.cols()) {
                        g.set(row, col, e);
                    }
                };
                match mode {
                    0 => {
                        erase_row(g, r, c, cols);
                        for row in r + 1..rows {
                            erase_row(g, row, 0, cols);
                        }
                    }
                    1 => {
                        for row in 0..r {
                            erase_row(g, row, 0, cols);
                        }
                        erase_row(g, r, 0, c + 1);
                    }
                    3 => g.clear_history(),
                    _ => {
                        for row in 0..rows {
                            erase_row(g, row, 0, cols);
                        }
                    }
                }
            }
            b'K' => {
                let e = self.erased(g);
                let (from, to) = match p.first().copied().unwrap_or(0) {
                    0 => (self.col, cols),
                    1 => (0, self.col + 1),
                    _ => (0, cols),
                };
                for col in from..to.min(cols) {
                    g.set(self.row, col, e);
                }
            }
            b'X' => {
                let e = self.erased(g);
                for col in self.col..(self.col + n(0)).min(cols) {
                    g.set(self.row, col, e);
                }
            }
            b'P' => {
                let e = self.erased(g);
                let k = n(0) as usize;
                let row = g.row_mut(self.row);
                let c = self.col as usize;
                let len = row.len();
                if c < len {
                    let k = k.min(len - c);
                    row.copy_within(c + k.., c);
                    row[len - k..].fill(e);
                }
            }
            b'@' => {
                let e = self.erased(g);
                let k = n(0) as usize;
                let row = g.row_mut(self.row);
                let c = self.col as usize;
                let len = row.len();
                if c < len {
                    let k = k.min(len - c);
                    row.copy_within(c..len - k, c + k);
                    row[c..c + k].fill(e);
                }
            }
            b'L' => {
                let bottom = self.bottom(g);
                if self.row >= self.top && self.row < bottom {
                    g.scroll_region_down(self.row..bottom, n(0));
                }
            }
            b'M' => {
                let bottom = self.bottom(g);
                if self.row >= self.top && self.row < bottom {
                    g.scroll_region_up(self.row..bottom, n(0));
                }
            }
            b'S' => {
                let bottom = self.bottom(g);
                if self.top == 0 && bottom == rows {
                    g.scroll_up(n(0));
                } else {
                    g.scroll_region_up(self.top..bottom, n(0));
                }
            }
            b'T' => {
                let bottom = self.bottom(g);
                g.scroll_region_down(self.top..bottom, n(0));
            }
            b'r' => {
                let top = p.first().copied().filter(|v| *v > 0).unwrap_or(1) as u16 - 1;
                let bottom = p
                    .get(1)
                    .copied()
                    .filter(|v| *v > 0)
                    .map_or(rows, |v| (v as u16).min(rows));
                if top + 1 < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.row = 0;
                    self.col = 0;
                }
            }
            b's' => self.saved = (self.row, self.col),
            b'u' => (self.row, self.col) = self.saved,
            b'm' => self.sgr(p),
            _ => {}
        }
    }

    fn sgr(&mut self, p: &[u32]) {
        if p.is_empty() {
            return self.sgr(&[0]);
        }
        let mut i = 0;
        while i < p.len() {
            let v = p[i];
            match v {
                0 => {
                    self.fg = Colour::Default;
                    self.bg = Colour::Default;
                    self.flags = 0;
                    self.inverse = false;
                }
                1 => self.flags |= cell_flags::BOLD,
                3 => self.flags |= cell_flags::ITALIC,
                4 => self.flags |= cell_flags::UNDERLINE,
                7 => self.inverse = true,
                22 => self.flags &= !cell_flags::BOLD,
                23 => self.flags &= !cell_flags::ITALIC,
                24 => self.flags &= !cell_flags::UNDERLINE,
                27 => self.inverse = false,
                30..=37 => self.fg = Colour::Index((v - 30) as u8),
                39 => self.fg = Colour::Default,
                40..=47 => self.bg = Colour::Index((v - 40) as u8),
                49 => self.bg = Colour::Default,
                90..=97 => self.fg = Colour::Index((v - 90 + 8) as u8),
                100..=107 => self.bg = Colour::Index((v - 100 + 8) as u8),
                38 | 48 => {
                    let c = match p.get(i + 1) {
                        Some(5) => {
                            i += 2;
                            p.get(i).map(|n| Colour::Index(*n as u8))
                        }
                        Some(2) => {
                            let c = (p.get(i + 2), p.get(i + 3), p.get(i + 4));
                            i += 4;
                            match c {
                                (Some(r), Some(g), Some(b)) => {
                                    Some(Colour::Rgb(rgba(*r as u8, *g as u8, *b as u8, 255)))
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some(c) = c {
                        if v == 38 {
                            self.fg = c;
                        } else {
                            self.bg = c;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// The most bytes of the program's output in flight between the reader and the emulator: past
/// it, [`SessionIo::write_output`] blocks, the pseudo-terminal's kernel buffer fills and the
/// program itself waits (backpressure, never an unbounded queue).
pub const MAX_IN_FLIGHT: usize = 256 * 1024;

/// The most bytes parsed before the emulator looks whether Content took its last publication
/// (`02c` §7.2's 16 KiB slices): what Content takes at a frame is at most one piece behind.
pub const CHUNK: usize = 16 * 1024;

/// The most bytes of keys and pastes a session holds for its program (a paste is at most 1 MiB).
pub const MAX_INPUT: usize = 1 << 20;

/// What the thread that writes the program's input wakes for ([`SessionIo::wait_input`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// Keys typed and text pasted, in order.
    Input(Vec<u8>),
    /// The terminal's size in cells changed: tell the pseudo-terminal.
    Resize { cols: u16, rows: u16 },
    /// The session was closed (its item closed for good): end the program.
    Close,
    /// Nothing within the wait's time.
    Timeout,
}

#[derive(Default)]
struct Output {
    chunks: std::collections::VecDeque<Vec<u8>>,
    bytes: usize,
    closed: bool,
    /// A new size for the emulator's screen, applied after what is queued before it.
    resize: Option<(u16, u16)>,
}

/// What the emulator takes in one go: everything queued, and a new size.
struct Batch {
    chunks: Vec<Vec<u8>>,
    resize: Option<(u16, u16)>,
}

#[derive(Default)]
struct Input {
    bytes: Vec<u8>,
    resize: Option<(u16, u16)>,
    closed: bool,
}

/// The thread-safe side of a session, what the Backend's adapter holds: the program's output
/// goes in (bounded), its input, size changes and close come out (with a wake), its exit status
/// goes in. `Send + Sync`; the meeting point needs no bus messages.
#[derive(Default)]
pub struct SessionIo {
    output: Mutex<Output>,
    output_room: std::sync::Condvar,
    output_ready: std::sync::Condvar,
    input: Mutex<Input>,
    input_ready: std::sync::Condvar,
    exit: Mutex<Option<i32>>,
}

impl std::fmt::Debug for SessionIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionIo").finish_non_exhaustive()
    }
}

impl SessionIo {
    /// The program's output (the adapter's reader thread): queued for the emulator, blocking while
    /// more than [`MAX_IN_FLIGHT`] bytes wait. False once the session is closed.
    pub fn write_output(&self, bytes: &[u8]) -> bool {
        let Ok(mut o) = self.output.lock() else {
            return false;
        };
        while !o.closed && o.bytes > 0 && o.bytes + bytes.len() > MAX_IN_FLIGHT {
            o = match self.output_room.wait(o) {
                Ok(o) => o,
                Err(_) => return false,
            };
        }
        if o.closed {
            return false;
        }
        o.bytes += bytes.len();
        for piece in bytes.chunks(CHUNK) {
            o.chunks.push_back(piece.to_vec());
        }
        self.output_ready.notify_one();
        true
    }

    /// The emulator's side: everything queued and a new size, waiting for some; `None` once
    /// closed and empty.
    fn take_output(&self) -> Option<Batch> {
        let mut o = self.output.lock().ok()?;
        while o.chunks.is_empty() && o.resize.is_none() {
            if o.closed {
                return None;
            }
            o = self.output_ready.wait(o).ok()?;
        }
        let chunks: Vec<Vec<u8>> = o.chunks.drain(..).collect();
        let resize = o.resize.take();
        o.bytes = 0;
        self.output_room.notify_all();
        Some(Batch { chunks, resize })
    }

    /// Whether nothing waits for the emulator (it publishes before it waits).
    fn output_idle(&self) -> bool {
        self.output
            .lock()
            .map_or(true, |o| o.chunks.is_empty() && o.resize.is_none())
    }

    /// The emulator's screen takes a new size, after what is queued.
    fn resize_screen(&self, cols: u16, rows: u16) {
        if let Ok(mut o) = self.output.lock() {
            o.resize = Some((cols, rows));
            self.output_ready.notify_one();
        }
    }

    /// Waits for the program's next input, a size change or close (the adapter's writer thread):
    /// no polling, so a key reaches the program as soon as it is typed.
    pub fn wait_input(&self, timeout: Option<std::time::Duration>) -> SessionEvent {
        let Ok(mut i) = self.input.lock() else {
            return SessionEvent::Close;
        };
        let deadline = timeout.map(|t| std::time::Instant::now() + t);
        loop {
            if i.closed {
                return SessionEvent::Close;
            }
            if let Some((cols, rows)) = i.resize.take() {
                return SessionEvent::Resize { cols, rows };
            }
            if !i.bytes.is_empty() {
                return SessionEvent::Input(std::mem::take(&mut i.bytes));
            }
            i = match deadline {
                None => match self.input_ready.wait(i) {
                    Ok(i) => i,
                    Err(_) => return SessionEvent::Close,
                },
                Some(d) => {
                    let left = d.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return SessionEvent::Timeout;
                    }
                    match self.input_ready.wait_timeout(i, left) {
                        Ok((i, _)) => i,
                        Err(_) => return SessionEvent::Close,
                    }
                }
            };
        }
    }

    /// Bytes for the program, without waiting (what `wait_input` would return as `Input`).
    pub fn take_input(&self) -> Vec<u8> {
        self.input
            .lock()
            .map(|mut i| std::mem::take(&mut i.bytes))
            .unwrap_or_default()
    }

    /// Bytes for the program, as a key typed in the terminal sends them (the key handler, and
    /// tests of key-to-echo latency through the real path). Dropped once the session is closed.
    pub fn send_input(&self, bytes: &[u8]) {
        if let Ok(mut i) = self.input.lock()
            && !i.closed
            && i.bytes.len() + bytes.len() <= MAX_INPUT
        {
            i.bytes.extend_from_slice(bytes);
            self.input_ready.notify_all();
        }
    }

    fn resize(&self, cols: u16, rows: u16) {
        if let Ok(mut i) = self.input.lock() {
            i.resize = Some((cols, rows));
            self.input_ready.notify_all();
        }
    }

    /// Nothing more will come or go: the writer wakes with `Close`, the reader's next write returns
    /// false, the emulator thread stops once it has parsed what was queued (an exit notice
    /// included). The session and its items stay, showing the last screen; removing an item is
    /// the Program's (`SessionStore::close`). After a program exits the adapter calls
    /// [`SessionIo::exited`] and then this.
    pub fn close(&self) {
        if let Ok(mut i) = self.input.lock() {
            i.closed = true;
            self.input_ready.notify_all();
        }
        if let Ok(mut o) = self.output.lock() {
            o.closed = true;
            self.output_ready.notify_all();
            self.output_room.notify_all();
        }
    }

    /// The program ended with `code` (the adapter, when the child exits): the terminal shows it
    /// after the program's last output.
    pub fn exited(&self, code: i32) {
        if let Ok(mut e) = self.exit.lock() {
            *e = Some(code);
        }
        let _ = self.write_output(
            format!("\r\n\x1b[2m[process exited with code {code}]\x1b[0m").as_bytes(),
        );
    }

    /// The program's exit status, once it ended.
    pub fn exit_code(&self) -> Option<i32> {
        self.exit.lock().ok().and_then(|e| *e)
    }
}

/// A program's terminal session: its shared screen, the emulator thread that parses into a screen
/// of its own and publishes into it, and its [`SessionIo`], the meeting point with the program's
/// pseudo-terminal. It outlives the items that show it.
pub struct Session {
    pub shared: Arc<TermShared>,
    io: Arc<SessionIo>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

impl Session {
    /// A session of `cols` × `rows` with its emulator thread.
    pub fn new(cols: u16, rows: u16) -> Session {
        let shared = TermShared::new(Grid::new(cols, rows, Cell::blank(FG, BG)));
        let io = Arc::new(SessionIo::default());
        let (s2, io2) = (shared.clone(), io.clone());
        let _ = std::thread::Builder::new()
            .name("terminal-emulator".into())
            .spawn(move || {
                let mut vt = Vt::new();
                let mut grid = Grid::new(cols, rows, Cell::blank(FG, BG));
                while let Some(batch) = io2.take_output() {
                    if let Some((c, r)) = batch.resize {
                        let shift = grid.resize(c, r);
                        vt.fit(&grid, shift);
                    }
                    for piece in &batch.chunks {
                        vt.feed(&mut grid, piece);
                        if s2.taken() {
                            s2.publish(&mut grid);
                        }
                    }
                    if grid.changed() && io2.output_idle() {
                        s2.publish(&mut grid);
                    }
                }
                s2.publish(&mut grid);
            });
        Session { shared, io }
    }

    /// The thread-safe side, for the Backend's adapter.
    pub fn io(&self) -> Arc<SessionIo> {
        self.io.clone()
    }

    /// The program's output (tests, and a feeder on this thread); blocks past
    /// [`MAX_IN_FLIGHT`].
    pub fn feed(&self, bytes: &[u8]) {
        let _ = self.io.write_output(bytes);
    }

    /// Bytes for the program (keys typed, text pasted).
    pub fn take_input(&self) -> Vec<u8> {
        self.io.take_input()
    }

    /// A new size in cells: the emulator's screen takes it (after what is queued) and the program
    /// is told.
    pub fn resize(&self, cols: u16, rows: u16) {
        self.io.resize_screen(cols, rows);
        self.io.resize(cols, rows);
    }

    /// The program's exit status, once it ended.
    pub fn exit_code(&self) -> Option<i32> {
        self.io.exit_code()
    }

    /// Bytes for the program, as a key typed in the terminal sends them.
    pub fn send(&self, bytes: &[u8]) {
        self.io.send_input(bytes);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.io.close();
    }
}

/// What a terminal item shows (plain data).
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalDef {
    /// The session: items with the same key show one program.
    pub session: Arc<str>,
    pub cols: u16,
    pub rows: u16,
    /// A monospace face.
    pub face: u16,
    pub size: f32,
}

/// What hears of a session made (`SessionStore::set_on_open`): its key, the definition that
/// opened it, and its thread-safe side, to hand to the Backend's adapter.
pub type OnOpen = Box<dyn Fn(&str, &TerminalDef, Arc<SessionIo>)>;

/// The sessions, by key (one per Content thread, in `Components`).
#[derive(Default)]
pub struct SessionStore {
    sessions: RefCell<FxHashMap<Arc<str>, Rc<Session>>>,
    on_open: RefCell<Option<OnOpen>>,
}

impl std::fmt::Debug for SessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionStore")
            .field("sessions", &self.sessions.borrow().len())
            .finish()
    }
}

impl SessionStore {
    /// The session of `def`'s key, made the first time; a session made calls the on-open hook.
    pub fn open(&self, def: &TerminalDef) -> Rc<Session> {
        if let Some(s) = self.sessions.borrow().get(&def.session) {
            return s.clone();
        }
        let s = Rc::new(Session::new(def.cols, def.rows));
        self.sessions
            .borrow_mut()
            .insert(def.session.clone(), s.clone());
        if let Some(f) = self.on_open.borrow().as_ref() {
            f(&def.session, def, s.io());
        }
        s
    }

    /// Called on the Content thread when `open` makes a session (not when it finds one): the
    /// Program hands its `SessionIo` to the Backend's adapter, which starts the program. Nothing
    /// polls.
    pub fn set_on_open(&self, f: OnOpen) {
        *self.on_open.borrow_mut() = Some(f);
    }

    pub fn session(&self, key: &str) -> Option<Rc<Session>> {
        self.sessions.borrow().get(key).cloned()
    }

    /// Ends a session: the program is told to end and its emulator thread stops.
    pub fn close(&self, key: &str) {
        if let Some(s) = self.sessions.borrow_mut().remove(key) {
            s.io.close();
        }
    }
}

/// The bytes a key sends to the program (xterm's), or `None` for a key it does not take.
pub fn key_bytes(ks: u32, mods: Mods) -> Option<Vec<u8>> {
    let ctrl = mods.has(Mods::CTRL);
    let seq: &[u8] = match ks {
        keysym::RETURN => b"\r",
        keysym::BACKSPACE => b"\x7f",
        keysym::TAB => b"\t",
        keysym::ESCAPE => b"\x1b",
        keysym::UP => b"\x1b[A",
        keysym::DOWN => b"\x1b[B",
        keysym::RIGHT => b"\x1b[C",
        keysym::LEFT => b"\x1b[D",
        keysym::HOME => b"\x1b[H",
        keysym::END => b"\x1b[F",
        keysym::PAGE_UP => b"\x1b[5~",
        keysym::PAGE_DOWN => b"\x1b[6~",
        keysym::DELETE => b"\x1b[3~",
        k if ctrl && (0x61..=0x7a).contains(&k) => return Some(vec![(k - 0x60) as u8]),
        _ => return None,
    };
    Some(seq.to_vec())
}

/// Lines the history scrolls by with Shift+Page Up and Shift+Page Down (the product's step).
pub const SCROLL_LINES: i32 = 10;

/// The builder of a terminal over `session`, in `face` (monospace) at `size`.
pub fn terminal(session: Rc<Session>, face: u16, size: f32) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        grid(w, item, root, &session, face, size);
    })
}

/// The Terminal Castle, as the old one (`terminal.rs` at `51684cbe`): the panel's frame titled
/// "Terminal"; its buttons (Open shell, Close, Copy screen, Paste, Scroll up, Scroll down); the
/// terminal; the line under it. "Open shell" starts the shell again once it has ended or was
/// closed; "Close" ends it.
pub fn terminal_castle(store: Rc<SessionStore>, def: TerminalDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let body = crate::parts::frame(w, root, "Terminal");
        let bar = crate::parts::row(w, body);
        let generation = w.signal(0u32);
        let view: Rc<std::cell::Cell<Option<NodeIdx>>> = Rc::default();
        let (s, d) = (store.clone(), def.clone());
        crate::parts::button(w, bar, "Open shell", move |w| {
            let ended = s
                .session(&d.session)
                .is_none_or(|x| x.exit_code().is_some());
            if ended {
                s.close(&d.session);
                s.open(&d);
                let g = w.peek(generation).unwrap_or(0);
                w.set(generation, g.wrapping_add(1));
            }
        });
        let (s, key) = (store.clone(), def.session.clone());
        crate::parts::button(w, bar, "Close", move |w| {
            if s.session(&key).is_some() {
                s.close(&key);
                let g = w.peek(generation).unwrap_or(0);
                w.set(generation, g.wrapping_add(1));
            }
        });
        let (s, key) = (store.clone(), def.session.clone());
        crate::parts::button(w, bar, "Copy screen", move |w| {
            if let Some(x) = s.session(&key) {
                let text = x.shared.read(|g| {
                    (0..g.rows())
                        .map(|r| g.row_text(r))
                        .collect::<Vec<_>>()
                        .join("\n")
                });
                w.copy_text(text.trim_end());
            }
        });
        crate::parts::button(w, bar, "Paste", move |w| w.paste(item));
        for (name, lines) in [("Scroll up", -SCROLL_LINES), ("Scroll down", SCROLL_LINES)] {
            let v = view.clone();
            crate::parts::button(w, bar, name, move |w| {
                if let Some(n) = v.get() {
                    w.term_scroll_lines(n, lines);
                }
            });
        }
        let holder = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual {
                fill: BG,
                ..Visual::NONE
            },
        );
        let (s, d, v) = (store.clone(), def.clone(), view.clone());
        w.effect(move |w| {
            let _ = w.get(generation);
            let (s, d, v) = (s.clone(), d.clone(), v.clone());
            w.untrack(move |w| match s.session(&d.session) {
                Some(session) => v.set(Some(grid(w, item, holder, &session, d.face, d.size))),
                None => v.set(None),
            });
        });
        crate::parts::label(
            w,
            body,
            crate::parts::STATUS,
            "Open a local shell. Click the terminal to type.",
        );
        crate::parts::credits(w, bar, body, CREDITS);
    })
}

/// What the Terminal credits, as the old one did: the pseudo-terminal its shell runs on and the
/// face its glyphs are drawn in. (The old one also credited libghostty and Wasmi, its emulator
/// then; this terminal's emulator is its own.)
pub const CREDITS: &[crate::parts::Credit] = &[
    (
        "portable-pty",
        "Wez Furlong and contributors",
        include_str!("../licenses/portable-pty.txt"),
    ),
    (
        "DejaVu Sans Mono",
        "Bitstream and DejaVu contributors",
        include_str!("../../../institute/assets/fonts/DejaVuSans/LICENSE"),
    ),
];

/// The terminal's grid under `parent`, over `session`: its view, which takes the keyboard.
fn grid(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    session: &Rc<Session>,
    face: u16,
    size: f32,
) -> NodeIdx {
    let session = session.clone();
    {
        let root = parent;
        let style = TextStyle {
            face,
            size,
            line_height: 1.2,
            colour: FG,
        };
        let view = w.terminal(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(4.0),
            Visual {
                fill: BG,
                ..Visual::NONE
            },
            session.shared.clone(),
            style,
        );
        w.report_operation(item, "inspect a terminal");
        let s = session.clone();
        w.terminal_on_size(view, Rc::new(move |cols, rows| s.resize(cols, rows)));
        let h = w.rows.handlers.entry(view).or_default();
        h.focusable = true;
        let s = session.clone();
        h.key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
            if mods.has(Mods::CTRL)
                && mods.has(Mods::SHIFT)
                && (ks == 0x43 || ks == keysym::LOWER_C)
            {
                let text = s.shared.read(|g| {
                    (0..g.rows())
                        .map(|r| g.row_text(r))
                        .collect::<Vec<_>>()
                        .join("\n")
                });
                w.copy_text(text.trim_end());
                return true;
            }
            if mods.has(Mods::SHIFT)
                && !mods.has(Mods::CTRL)
                && (ks == keysym::PAGE_UP || ks == keysym::PAGE_DOWN)
            {
                w.term_scroll_lines(
                    view,
                    if ks == keysym::PAGE_UP {
                        -SCROLL_LINES
                    } else {
                        SCROLL_LINES
                    },
                );
                return true;
            }
            if mods.has(Mods::CTRL)
                && mods.has(Mods::SHIFT)
                && (ks == 0x56 || ks == keysym::LOWER_V)
            {
                w.paste(item);
                return true;
            }
            if mods.has(Mods::CTRL) && ks == keysym::TAB {
                w.set_focus(None);
                return true;
            }
            match key_bytes(ks, mods) {
                Some(b) => {
                    w.term_follow(view);
                    s.send(&b);
                    true
                }
                None => false,
            }
        }));
        let s = session.clone();
        h.text = Some(Rc::new(move |w: &mut World, _n, text: &str| {
            w.term_follow(view);
            s.send(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
            true
        }));
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(g: &Grid) -> Vec<String> {
        (0..g.rows()).map(|r| g.row_text(r)).collect()
    }

    #[test]
    fn text_line_breaks_and_scrolling() {
        let mut g = Grid::new(10, 3, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!(screen(&g), vec!["two", "three", "four"]);
        vt.feed(&mut g, b"\r\n0123456789ab");
        assert_eq!(screen(&g), vec!["four", "0123456789", "ab"]);
    }

    #[test]
    fn colours_cursor_movement_and_erasing() {
        let mut g = Grid::new(20, 4, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(
            &mut g,
            b"\x1b[31mred\x1b[0m plain \x1b[1;32mbold green\x1b[38;2;10;20;30mrgb",
        );
        let p = palette();
        assert_eq!(g.cell(0, 0).fg, p[1]);
        assert_eq!(g.cell(0, 4).fg, FG);
        assert_eq!(g.cell(0, 10).fg, p[10], "bold makes green bright");
        assert_eq!(
            g.cell(1, 0).fg,
            rgba(10, 20, 30, 255),
            "24-bit colour on the wrapped line"
        );
        vt.feed(&mut g, b"\x1b[2J\x1b[3;5Hx\x1b[1;1H\x1b[7my");
        assert_eq!(g.cell(2, 4).ch, 'x');
        assert_eq!(
            g.cell(0, 0).bg,
            rgba(10, 20, 30, 255),
            "inverse swaps the colours"
        );
        assert_eq!(g.cell(0, 0).fg, BG);
        vt.feed(&mut g, b"\x1b[3;1H\x1b[K");
        assert_eq!(screen(&g)[2], "");
        assert_eq!(g.cursor, (2, 0));
    }

    /// A session made calls the on-open hook once, with its key and its thread-safe side.
    #[test]
    fn opening_a_session_tells_the_program_once() {
        let store = SessionStore::default();
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let h2 = heard.clone();
        store.set_on_open(Box::new(
            move |key: &str, def: &TerminalDef, io: Arc<SessionIo>| {
                h2.borrow_mut()
                    .push(format!("{key} {}x{}", def.cols, def.rows));
                assert!(io.exit_code().is_none());
            },
        ));
        let def = TerminalDef {
            session: "shell".into(),
            cols: 80,
            rows: 24,
            face: 0,
            size: 14.0,
        };
        let a = store.open(&def);
        let b = store.open(&def);
        assert!(Rc::ptr_eq(&a, &b), "the same session for the same key");
        assert_eq!(*heard.borrow(), vec!["shell 80x24".to_string()]);
    }

    /// The meeting point with the program: output bounded in flight, keys, size and close woken.
    #[test]
    fn a_session_bounds_its_output_and_wakes_its_writer() {
        let s = Session::new(20, 4);
        let io = s.io();
        let w = io.clone();
        let writer = std::thread::spawn(move || {
            let mut got = Vec::new();
            loop {
                match w.wait_input(Some(std::time::Duration::from_secs(5))) {
                    SessionEvent::Close | SessionEvent::Timeout => break,
                    e => got.push(e),
                }
            }
            got
        });
        s.send(b"ls\r");
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.resize(30, 5);
        std::thread::sleep(std::time::Duration::from_millis(20));
        for _ in 0..64 {
            assert!(io.write_output(&[b'x'; 16 * 1024]));
            assert!(io.output.lock().unwrap().bytes <= MAX_IN_FLIGHT);
        }
        io.exited(3);
        assert_eq!(s.exit_code(), Some(3));
        io.close();
        let got = writer.join().unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(
            got.contains(&SessionEvent::Input(b"ls\r".to_vec()))
                && got.contains(&SessionEvent::Resize { cols: 30, rows: 5 }),
            "{got:?}"
        );
        assert!(!io.write_output(b"after"), "closed");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.shared.read(|g| (g.cols(), g.rows())) != (30, 5)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.shared.read(|g| (g.cols(), g.rows())), (30, 5));
    }

    /// A combining mark joins the cell before it into one cluster; so does a character after a
    /// zero-width joiner; the cursor does not move for either.
    #[test]
    fn marks_and_joined_characters_make_one_cluster() {
        let mut g = Grid::new(10, 2, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, "e\u{301}x".as_bytes());
        assert_ne!(g.cell(0, 0).flags & cell_flags::CLUSTER, 0);
        assert_eq!(g.cluster_text(g.cell(0, 0).ch), Some("e\u{301}"));
        assert_eq!(g.row_text(0), "e\u{301}x");
        assert_eq!(g.cursor, (0, 2));
        vt.feed(&mut g, "\r\n\u{1F469}\u{200D}\u{1F4BB}z".as_bytes());
        assert_eq!(
            g.cluster_text(g.cell(1, 0).ch),
            Some("\u{1F469}\u{200D}\u{1F4BB}")
        );
        assert_ne!(g.cell(1, 0).flags & cell_flags::WIDE, 0);
        assert_eq!(g.cell(1, 2).ch, 'z');
        let mut g = Grid::new(3, 2, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, "abc\u{308}".as_bytes());
        assert_eq!(g.row_text(0), "abc\u{308}");
        assert_eq!(g.cursor, (0, 2));
    }

    /// The alternate screen is kept apart: what scrolls on it never reaches the history, and
    /// leaving it brings the primary screen back as it was.
    #[test]
    fn the_alternate_screen_is_kept_apart_and_feeds_no_history() {
        let mut g = Grid::new(10, 3, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!(g.history_pending(), 1, "one line scrolled off");
        vt.feed(&mut g, b"\x1b[?1049h");
        assert_eq!(screen(&g), vec!["", "", ""]);
        vt.feed(&mut g, b"a\r\nb\r\nc\r\nd\r\ne");
        assert_eq!(g.history_pending(), 1, "nothing from the alternate screen");
        vt.feed(&mut g, b"\x1b[?1049l");
        assert_eq!(screen(&g), vec!["two", "three", "four"]);
        assert_eq!(g.cursor, (2, 4), "the cursor where it was");
        let shared = TermShared::new(Grid::new(10, 3, Cell::blank(FG, BG)));
        shared.publish(&mut g);
        assert_eq!(shared.history_len().0, 1);
        vt.feed(&mut g, b"\x1b[3J");
        shared.publish(&mut g);
        assert_eq!(shared.history_len().0, 0);
        assert_eq!(screen(&g), vec!["two", "three", "four"], "the screen stays");
    }

    /// A screen that loses rows keeps the cursor's row: rows leave at the top, into the history.
    #[test]
    fn a_shorter_screen_keeps_the_cursors_row() {
        let mut g = Grid::new(10, 5, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"a\r\nb\r\nc\r\nd\r\nprompt$ ");
        let shift = g.resize(10, 3);
        vt.fit(&g, shift);
        assert_eq!(shift, 2);
        assert_eq!(screen(&g), vec!["c", "d", "prompt$"]);
        assert_eq!(g.cursor, (2, 8));
        assert_eq!(
            g.history_pending(),
            2,
            "the rows that left went into the history"
        );
        vt.feed(&mut g, b"x");
        assert_eq!(
            g.row_text(2),
            "prompt$ x",
            "the emulator writes where the cursor is"
        );
    }

    #[test]
    fn wide_characters_and_scroll_regions() {
        let mut g = Grid::new(10, 5, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, "日本x".as_bytes());
        assert_eq!(g.cell(0, 0).flags & cell_flags::WIDE, cell_flags::WIDE);
        assert_eq!(g.cell(0, 1).flags & cell_flags::SPACER, cell_flags::SPACER);
        assert_eq!(g.cell(0, 4).ch, 'x');
        let mut g = Grid::new(10, 5, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"top\r\n\x1b[2;4r\x1b[2;1Ha\r\nb\r\nc\r\nd");
        assert_eq!(screen(&g), vec!["top", "b", "c", "d", ""]);
    }
}
