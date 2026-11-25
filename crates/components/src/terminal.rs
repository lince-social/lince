//! The terminal (`05b` §8): an emulator of the VT/xterm control sequences a shell and its programs
//! use, on a thread of its own per session, writing Content's terminal grid
//! (`lince_content::term`); Content reads the rows that changed at most once per frame. Keys go
//! back to the program as bytes. The program's output comes from the Backend's command session
//! (a `Session` is fed with it); the session outlives the item, so a program never blocks while
//! no view shows it.
//!
//! The emulator covers what shells, editors and progress output use: printable text (UTF-8, wide
//! characters on two cells), the C0 controls, cursor movement and saving, erasing, inserting and
//! deleting characters and lines, scroll regions, scrolling, SGR (bold, italic, underline,
//! inverse; 16, 256 and 24-bit colours), cursor visibility, the window title. Not covered: the
//! alternate screen's separate buffer (it is cleared instead), mouse reporting, replies to
//! device queries.

use lince_content::rows::NodeIdx;
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::term::{cell_flags, Cell, Grid, TermShared};
use lince_content::text::keys::keysym;
use lince_content::text::{is_combining, is_wide};
use lince_content::vocab::{ItemId, Mods};
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex};

/// The default colours.
pub const FG: u32 = rgba(220, 222, 228, 255);
pub const BG: u32 = rgba(24, 26, 32, 255);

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
}

impl Default for Vt {
    fn default() -> Self {
        Vt::new()
    }
}

impl Vt {
    pub fn new() -> Vt {
        Vt { state: State::Ground, params: Vec::new(), param: None, private: false, osc: Vec::new(), utf8: [0; 4], utf8_len: 0, utf8_need: 0, fg: Colour::Default, bg: Colour::Default, flags: 0, inverse: false, row: 0, col: 0, saved: (0, 0), wrap_next: false, top: 0, bottom: u16::MAX, palette: palette(), title: String::new() }
    }

    fn colour(&self, c: Colour, default: u32, bold: bool) -> u32 {
        match c {
            Colour::Default => default,
            // Bold makes the eight base colours bright.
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
        Cell { ch, fg, bg, flags: self.flags & (cell_flags::BOLD | cell_flags::UNDERLINE | cell_flags::ITALIC) }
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
                    let ch = std::str::from_utf8(&self.utf8[..self.utf8_len]).ok().and_then(|s| s.chars().next()).unwrap_or('\u{fffd}');
                    self.utf8_need = 0;
                    self.print(g, ch);
                }
                return;
            }
            // A broken sequence: a replacement character, then this byte afresh.
            self.utf8_need = 0;
            self.print(g, '\u{fffd}');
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
        if is_combining(ch) {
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
            g.set(self.row, self.col + 1, Cell { ch: ' ', flags: cell_flags::SPACER, ..cell });
        } else {
            g.set(self.row, self.col, cell);
        }
        self.col += w;
        if self.col >= cols {
            self.col = cols - 1;
            self.wrap_next = true;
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
                self.param = Some(self.param.unwrap_or(0).saturating_mul(10).saturating_add(d).min(65_535));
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
        let n = |i: usize| p.get(i).copied().filter(|v| *v > 0).unwrap_or(1).min(65_535) as u16;
        let (rows, cols) = (g.rows(), g.cols());
        if self.private {
            if f == b'h' || f == b'l' {
                let on = f == b'h';
                for &m in p {
                    match m {
                        25 => g.cursor_visible = on,
                        // The alternate screen: cleared rather than kept apart.
                        47 | 1047 | 1049 => {
                            for r in 0..rows {
                                g.clear(r, 0..cols);
                            }
                            if m == 1049 && on {
                                self.saved = (self.row, self.col);
                            } else if m == 1049 {
                                (self.row, self.col) = self.saved;
                            }
                        }
                        _ => {}
                    }
                }
            }
            return;
        }
        self.wrap_next = false;
        match f {
            b'A' => self.row = self.row.saturating_sub(n(0)).max(if self.row >= self.top { self.top } else { 0 }),
            b'B' | b'e' => self.row = (self.row + n(0)).min(self.bottom(g).max(self.row + 1) - 1).min(rows - 1),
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
                let bottom = p.get(1).copied().filter(|v| *v > 0).map_or(rows, |v| (v as u16).min(rows));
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
                                (Some(r), Some(g), Some(b)) => Some(Colour::Rgb(rgba(*r as u8, *g as u8, *b as u8, 255))),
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

/// A program's terminal session: its grid, the emulator thread that writes it, and the bytes the
/// program has yet to receive (keys). It outlives the items that show it.
pub struct Session {
    pub shared: Arc<TermShared>,
    feed: mpsc::Sender<Vec<u8>>,
    input: Arc<Mutex<Vec<u8>>>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

/// The most bytes of keys and pastes a session holds for its program (a paste is at most 1 MiB).
pub const MAX_INPUT: usize = 1 << 20;

impl Session {
    /// A session of `cols` × `rows` with its emulator thread.
    pub fn new(cols: u16, rows: u16) -> Session {
        let shared = TermShared::new(Grid::new(cols, rows, Cell::blank(FG, BG)));
        let (feed, rx) = mpsc::channel::<Vec<u8>>();
        let s2 = shared.clone();
        let _ = std::thread::Builder::new().name("terminal-emulator".into()).spawn(move || {
            let mut vt = Vt::new();
            while let Ok(first) = rx.recv() {
                // What came meanwhile is parsed under one lock.
                let mut more: Vec<Vec<u8>> = vec![first];
                while let Ok(b) = rx.try_recv() {
                    more.push(b);
                }
                s2.write(|g| {
                    for b in &more {
                        vt.feed(g, b);
                    }
                });
            }
        });
        Session { shared, feed, input: Arc::new(Mutex::new(Vec::new())) }
    }

    /// The program's output, to be parsed on the emulator thread.
    pub fn feed(&self, bytes: Vec<u8>) {
        let _ = self.feed.send(bytes);
    }

    /// A sender of the program's output, for the thread that reads it (the Backend's session).
    pub fn feeder(&self) -> mpsc::Sender<Vec<u8>> {
        self.feed.clone()
    }

    /// Bytes for the program (keys typed, text pasted), taken by whoever writes its input.
    pub fn take_input(&self) -> Vec<u8> {
        self.input.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
    }

    fn send(&self, bytes: &[u8]) {
        if let Ok(mut v) = self.input.lock()
            && v.len() + bytes.len() <= MAX_INPUT
        {
            v.extend_from_slice(bytes);
        }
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

/// The sessions, by key (one per Content thread, in `Tools`).
#[derive(Default)]
pub struct SessionStore {
    sessions: RefCell<FxHashMap<Arc<str>, Rc<Session>>>,
}

impl std::fmt::Debug for SessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionStore").field("sessions", &self.sessions.borrow().len()).finish()
    }
}

impl SessionStore {
    pub fn open(&self, def: &TerminalDef) -> Rc<Session> {
        self.sessions.borrow_mut().entry(def.session.clone()).or_insert_with(|| Rc::new(Session::new(def.cols, def.rows))).clone()
    }

    pub fn session(&self, key: &str) -> Option<Rc<Session>> {
        self.sessions.borrow().get(key).cloned()
    }

    /// Ends a session: its emulator thread stops.
    pub fn close(&self, key: &str) {
        self.sessions.borrow_mut().remove(key);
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
        // Ctrl with a letter: its control character.
        k if ctrl && (0x61..=0x7a).contains(&k) => return Some(vec![(k - 0x60) as u8]),
        _ => return None,
    };
    Some(seq.to_vec())
}

/// The builder of a terminal over `session`, in `face` (monospace) at `size`.
pub fn terminal(session: Rc<Session>, face: u16, size: f32) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let style = TextStyle { face, size, line_height: 1.3, colour: FG };
        let view = w.terminal(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(4.0), Visual { fill: BG, ..Visual::NONE }, session.shared.clone(), style);
        let h = w.rows.handlers.entry(view).or_default();
        h.focusable = true;
        let s = session.clone();
        h.key_mods = Some(Rc::new(move |w: &mut World, _n, ks, mods, _repeat| {
            // Ctrl+Shift+C copies the screen; Ctrl+Shift+V pastes; Ctrl+Tab gives the keyboard
            // back (the terminal is a focus trap with a documented exit).
            if mods.has(Mods::CTRL) && mods.has(Mods::SHIFT) && (ks == 0x43 || ks == keysym::LOWER_C) {
                let text = s.shared.read(|g| (0..g.rows()).map(|r| g.row(r).iter().filter(|c| c.flags & cell_flags::SPACER == 0).map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n"));
                w.copy_text(text.trim_end());
                return true;
            }
            if mods.has(Mods::CTRL) && mods.has(Mods::SHIFT) && (ks == 0x56 || ks == keysym::LOWER_V) {
                w.paste(item);
                return true;
            }
            if mods.has(Mods::CTRL) && ks == keysym::TAB {
                w.set_focus(None);
                return true;
            }
            match key_bytes(ks, mods) {
                Some(b) => {
                    s.send(&b);
                    true
                }
                None => false,
            }
        }));
        let s = session.clone();
        h.text = Some(Rc::new(move |_w: &mut World, _n, text: &str| {
            // Pasted line breaks reach the program as carriage returns.
            s.send(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
            true
        }));
        let _ = item;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(g: &Grid) -> Vec<String> {
        (0..g.rows()).map(|r| g.row(r).iter().filter(|c| c.flags & cell_flags::SPACER == 0).map(|c| c.ch).collect::<String>().trim_end().to_string()).collect()
    }

    #[test]
    fn text_line_breaks_and_scrolling() {
        let mut g = Grid::new(10, 3, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!(screen(&g), vec!["two", "three", "four"]);
        // A line longer than the screen wraps.
        vt.feed(&mut g, b"\r\n0123456789ab");
        assert_eq!(screen(&g), vec!["four", "0123456789", "ab"]);
    }

    #[test]
    fn colours_cursor_movement_and_erasing() {
        let mut g = Grid::new(20, 4, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"\x1b[31mred\x1b[0m plain \x1b[1;32mbold green\x1b[38;2;10;20;30mrgb");
        let p = palette();
        assert_eq!(g.cell(0, 0).fg, p[1]);
        assert_eq!(g.cell(0, 4).fg, FG);
        assert_eq!(g.cell(0, 10).fg, p[10], "bold makes green bright");
        assert_eq!(g.cell(1, 0).fg, rgba(10, 20, 30, 255), "24-bit colour on the wrapped line");
        vt.feed(&mut g, b"\x1b[2J\x1b[3;5Hx\x1b[1;1H\x1b[7my");
        assert_eq!(g.cell(2, 4).ch, 'x');
        assert_eq!(g.cell(0, 0).bg, rgba(10, 20, 30, 255), "inverse swaps the colours");
        assert_eq!(g.cell(0, 0).fg, BG);
        vt.feed(&mut g, b"\x1b[3;1H\x1b[K");
        assert_eq!(screen(&g)[2], "");
        assert_eq!(g.cursor, (2, 0));
    }

    #[test]
    fn wide_characters_and_scroll_regions() {
        let mut g = Grid::new(10, 5, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, "日本x".as_bytes());
        assert_eq!(g.cell(0, 0).flags & cell_flags::WIDE, cell_flags::WIDE);
        assert_eq!(g.cell(0, 1).flags & cell_flags::SPACER, cell_flags::SPACER);
        assert_eq!(g.cell(0, 4).ch, 'x');
        // A scroll region of rows 2–4 (setting it sends the cursor home): a line feed at its
        // bottom scrolls only the region.
        let mut g = Grid::new(10, 5, Cell::blank(FG, BG));
        let mut vt = Vt::new();
        vt.feed(&mut g, b"top\r\n\x1b[2;4r\x1b[2;1Ha\r\nb\r\nc\r\nd");
        assert_eq!(screen(&g), vec!["top", "b", "c", "d", ""]);
    }
}
