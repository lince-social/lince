//! The colour picker (parity CP): a swatch over a checkerboard and a hex field, both always shown,
//! and a picker that opens as a popup from the swatch: a saturation–value square, a hue strip and
//! one slider per channel (Red, Green, Blue, and Opacity for a picker with transparency).
//!
//! The hex field, the square, the strip and the sliders share one colour: a change in any of them
//! shows in the others at once, and the picker's value changes only when the colour really
//! changes (never twice for one change). Invalid hex text keeps the last valid colour and says how
//! to write one. A picker without transparency keeps every colour opaque.
//!
//! **Interim** (tools-workspace DECISIONS.md EL-08): the square and the strip are single primitives computed on the
//! GPU in the design (`05k`); until Content's paint for them is committed they are drawn as
//! rows of cells, each of which a press can choose.

use crate::slider::{self, SliderDef};
use crate::look::{self, DANGER, MUTED, SMALL};
use crate::screen::{Layer, Side};
use crate::popup::{self, PopupDef};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Columns and rows of the saturation–value square (interim cells).
pub const SQUARE: [usize; 2] = [16, 12];
/// Cells of the hue strip (interim).
pub const STRIP: usize = 24;
/// The longest hex text the field takes.
pub const MAX_HEX: usize = 24;
const CHANNELS: [&str; 4] = ["Red", "Green", "Blue", "Opacity"];

/// Reads `#RGB`, `#RRGGBB` or `#RRGGBBAA` (the `#` optional, surrounding space ignored); a picker
/// without transparency takes only opaque colours.
pub fn parse_hex(text: &str, alpha: bool) -> Option<[u8; 4]> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if !matches!(t.len(), 3 | 6 | 8) || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut c = [255u8; 4];
    let count = if t.len() == 8 { 4 } else { 3 };
    for (i, ch) in c.iter_mut().enumerate().take(count) {
        *ch = if t.len() == 3 { u8::from_str_radix(&t[i..i + 1], 16).ok()? * 17 } else { u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).ok()? };
    }
    (alpha || c[3] == 255).then_some(c)
}

/// `#RRGGBB` for an opaque colour, `#RRGGBBAA` otherwise, in capitals.
pub fn format_hex(c: [u8; 4]) -> String {
    if c[3] == 255 { format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]) } else { format!("#{:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2], c[3]) }
}

/// What invalid hex text says.
pub fn hex_hint(alpha: bool) -> &'static str {
    if alpha { "Use #RGB, #RRGGBB or #RRGGBBAA." } else { "Use an opaque color: #RGB or #RRGGBB." }
}

/// Hue (0–360), saturation and value (0–1) of an RGB colour.
pub fn to_hsv(c: [u8; 4]) -> [f32; 3] {
    let [r, g, b] = [c[0], c[1], c[2]].map(|x| x as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, if max == 0.0 { 0.0 } else { d / max }, max]
}

/// The RGB colour of a hue, saturation and value, with alpha `a`.
pub fn from_hsv(h: f32, s: f32, v: f32, a: u8) -> [u8; 4] {
    let h = h.rem_euclid(360.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let q = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [q(r), q(g), q(b), a]
}

/// A channel's slider value: 0–255, or 0–100 % for opacity.
fn channel_value(c: [u8; 4], i: usize) -> f64 {
    if i == 3 { f64::from(c[3]) * 100.0 / 255.0 } else { f64::from(c[i]) }
}

struct State {
    title: Arc<str>,
    alpha: bool,
    value: Signal<[u8; 4]>,
    /// Kept apart from the colour so a grey keeps the hue it was given.
    hue: Signal<f32>,
    channels: Vec<Signal<f64>>,
    hex: Cell<NodeIdx>,
    error: Signal<Arc<str>>,
    swatch: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
    /// The square's and the strip's cells while the picker is open.
    cells: RefCell<Vec<NodeIdx>>,
    /// The hex text last read or written, so a change of the field is told from a change made here.
    seen: RefCell<String>,
}

impl State {
    /// The colour changed here (square, strip, a slider): every view follows, and so does the hex
    /// text.
    fn set(&self, w: &mut World, c: [u8; 4]) {
        let c = if self.alpha { c } else { [c[0], c[1], c[2], 255] };
        let [h, s, _] = to_hsv(c);
        if s > 0.0 {
            w.set(self.hue, h);
        }
        for (i, ch) in self.channels.iter().enumerate() {
            w.set(*ch, channel_value(c, i));
        }
        let text = format_hex(c);
        let field = self.hex.get();
        if w.rows.is_live(field) && w.field_text(field).map(str::trim) != Some(&text) {
            *self.seen.borrow_mut() = text.clone();
            w.set_field_text(field, &text);
        }
        w.set(self.error, Arc::from(""));
        w.set(self.value, c);
    }
}

/// A colour picker titled `title` showing and setting `value` (straight-alpha sRGB8); with
/// `alpha` false every colour is opaque. Returns the swatch.
pub fn colour_picker(w: &mut World, parent: NodeIdx, title: &str, value: Signal<[u8; 4]>, alpha: bool) -> NodeIdx {
    let mut c = w.untrack(|w| w.get(value));
    if !alpha && c[3] != 255 {
        c[3] = 255;
        w.set(value, c);
    }
    let channels = (0..if alpha { 4 } else { 3 }).map(|i| w.signal(channel_value(c, i))).collect();
    let st = Rc::new(State {
        title: title.into(),
        alpha,
        value,
        hue: w.signal(to_hsv(c)[0]),
        channels,
        hex: Cell::new(lince_content::rows::NIL),
        error: w.signal(Arc::from("")),
        swatch: Cell::new(lince_content::rows::NIL),
        open: Cell::new(None),
        cells: RefCell::new(Vec::new()),
        seen: RefCell::new(format_hex(c)),
    });
    let group = w.node(parent, NodeKind::Box, LayoutStyle { min: [260.0, 0.0], ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0) }, Visual::NONE);
    let header = w.node(group, NodeKind::Box, LayoutStyle::row().gap(8.0).align(Align::Start, Align::Centre), Visual::NONE);
    // The swatch: the colour over a checkerboard of eight squares, so transparency shows.
    let swatch = w.node(header, NodeKind::Box, LayoutStyle { dir: Dir::Free, ..LayoutStyle::default() }.fixed(48.0, 32.0), Visual { border: 1.0, border_colour: look::ACCENT, ..Visual::NONE });
    let board = w.node(swatch, NodeKind::Box, LayoutStyle { dir: Dir::Grid { cols: 4 }, ..LayoutStyle::default() }.fixed(48.0, 32.0), Visual::NONE);
    for i in 0..8usize {
        let light = (i + i / 4) % 2 == 0;
        w.node(board, NodeKind::Box, LayoutStyle::default().fixed(12.0, 16.0), Visual { fill: if light { rgba(220, 220, 220, 255) } else { rgba(100, 100, 100, 255) }, ..Visual::NONE });
    }
    let preview = w.node(swatch, NodeKind::Box, LayoutStyle::default().fixed(48.0, 32.0), Visual::NONE);
    w.effect(move |w| {
        let c = w.get(value);
        w.set_visual(preview, Visual { fill: rgba(c[0], c[1], c[2], c[3]), border: 1.0, border_colour: look::ACCENT, ..Visual::NONE });
    });
    st.swatch.set(swatch);
    let s = st.clone();
    look::make_button(w, swatch, Some(format!("Choose {title} color").into()), move |w| if s.open.get().is_some() { close(w, &s) } else { open(w, &s) });
    let s = st.clone();
    look::on_key(w, swatch, move |w, _n, ks, _r| {
        if ks == keysym::ESCAPE && s.open.get().is_some() {
            close(w, &s);
            return true;
        }
        false
    });
    // The hex field: one line of at most 24 characters.
    let hex = look::input(w, header, LayoutStyle::default().w(Sizing::Fixed(160.0)).pad(4.0), &format!("{title} color, hex value"), &format_hex(c), MAX_HEX);
    st.hex.set(hex);
    let error = st.error;
    let err = w.bound_label(group, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, DANGER), move |w| w.get(error));
    w.semantics(err, Semantics { role: Role::Label, name: Some(format!("{title} color error").into()), ..Default::default() });
    // Text typed in the field: a valid colour is taken at once; invalid text keeps the last one.
    let s = st.clone();
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(hex) else { return };
        w.untrack(|w| {
            if *s.seen.borrow() == *text {
                return;
            }
            *s.seen.borrow_mut() = text.to_string();
            match parse_hex(&text, s.alpha) {
                Some(c) => {
                    let [h, sat, _] = to_hsv(c);
                    if sat > 0.0 {
                        w.set(s.hue, h);
                    }
                    for (i, ch) in s.channels.iter().enumerate() {
                        w.set(*ch, channel_value(c, i));
                    }
                    w.set(s.error, Arc::from(""));
                    w.set(s.value, c);
                }
                None => w.set(s.error, Arc::from(hex_hint(s.alpha))),
            }
        });
    });
    // A value set from outside: everything follows.
    let s = st.clone();
    let mut last = c;
    w.effect(move |w| {
        let c = w.get(s.value);
        if c != last {
            last = c;
            w.untrack(|w| s.set(w, c));
        }
    });
    let s = st.clone();
    w.on_cleanup(move |w| {
        if let Some(p) = s.open.take() {
            popup::close(w, p);
        }
    });
    swatch
}

fn open(w: &mut World, st: &Rc<State>) {
    let swatch = st.swatch.get();
    if !w.rows.is_live(swatch) {
        return;
    }
    let rows = st.channels.len() as f32;
    let size = [300.0, 16.0 + 156.0 + 8.0 + 20.0 + 8.0 + rows * (18.0 + 36.0 + 8.0)];
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, _item, root| picker(w, root, &s));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |_w: &mut World| {
        s.open.set(None);
        s.cells.borrow_mut().clear();
    });
    let title = format!("{} color picker", st.title);
    let p = popup::open(w, swatch, PopupDef { title, size, side: Side::Below, layer: Layer::Pickers }, build, Some(on_close));
    st.open.set(Some(p));
}

fn close(w: &mut World, st: &State) {
    if let Some(p) = st.open.get() {
        popup::close(w, p);
    }
}

/// The picker's rows, built in the popup's item.
fn picker(w: &mut World, root: NodeIdx, st: &Rc<State>) {
    let frame = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0).gap(8.0), look::floating_visual());
    look::block_input(w, frame);
    let s = st.clone();
    look::on_key(w, frame, move |w, _n, ks, _r| {
        if ks == keysym::ESCAPE {
            close(w, &s);
            let sw = s.swatch.get();
            w.set_focus(Some(sw));
            return true;
        }
        false
    });
    // The square: saturation across, value down, at the current hue.
    let square = w.node(frame, NodeKind::Box, LayoutStyle { dir: Dir::Grid { cols: SQUARE[0] as u16 }, ..LayoutStyle::default() }.w(Sizing::Fill(1.0)).h(Sizing::Fixed(156.0)), Visual::NONE);
    w.semantics(square, Semantics { role: Role::Group, name: Some(format!("{} saturation and value", st.title).into()), ..Default::default() });
    let mut cells = Vec::with_capacity(SQUARE[0] * SQUARE[1] + STRIP);
    for row in 0..SQUARE[1] {
        for col in 0..SQUARE[0] {
            let cell = w.node(square, NodeKind::Box, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fixed(156.0 / SQUARE[1] as f32)), Visual::NONE);
            let (sat, val) = (col as f32 / (SQUARE[0] - 1) as f32, 1.0 - row as f32 / (SQUARE[1] - 1) as f32);
            let s = st.clone();
            w.on_click(cell, Action::Fn(Rc::new(move |w: &mut World, _| {
                let h = w.peek(s.hue).unwrap_or(0.0);
                let a = w.peek(s.value).map_or(255, |c| c[3]);
                s.set(w, from_hsv(h, sat, val, a));
            })));
            cells.push(cell);
        }
    }
    let hue = st.hue;
    let sq: Vec<NodeIdx> = cells.clone();
    w.effect(move |w| {
        let h = w.get(hue);
        for (k, &cell) in sq.iter().enumerate() {
            let (col, row) = (k % SQUARE[0], k / SQUARE[0]);
            let c = from_hsv(h, col as f32 / (SQUARE[0] - 1) as f32, 1.0 - row as f32 / (SQUARE[1] - 1) as f32, 255);
            w.set_visual(cell, Visual { fill: rgba(c[0], c[1], c[2], 255), ..Visual::NONE });
        }
    });
    // The hue strip.
    let strip = w.node(frame, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(20.0)), Visual::NONE);
    w.semantics(strip, Semantics { role: Role::Group, name: Some(format!("{} hue", st.title).into()), ..Default::default() });
    for i in 0..STRIP {
        let h = i as f32 * 360.0 / STRIP as f32;
        let c = from_hsv(h, 1.0, 1.0, 255);
        let cell = w.node(strip, NodeKind::Box, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fixed(20.0)), Visual { fill: rgba(c[0], c[1], c[2], 255), ..Visual::NONE });
        let s = st.clone();
        w.on_click(cell, Action::Fn(Rc::new(move |w: &mut World, _| {
            let cur = w.peek(s.value).unwrap_or([0, 0, 0, 255]);
            let [_, sat, val] = to_hsv(cur);
            // A grey has no hue to keep: it takes the hue at full saturation and value.
            let (sat, val) = if sat == 0.0 { (1.0, val.max(0.5)) } else { (sat, val) };
            w.set(s.hue, h);
            s.set(w, from_hsv(h, sat, val, cur[3]));
        })));
        cells.push(cell);
    }
    *st.cells.borrow_mut() = cells;
    let s = st.clone();
    // A slider per channel.
    for (i, name) in CHANNELS.iter().enumerate().take(st.channels.len()) {
        look::label(w, frame, SMALL, MUTED, name);
        let def = if i == 3 { SliderDef::new(0.0, 100.0, 1.0, 0, "%") } else { SliderDef::new(0.0, 255.0, 1.0, 0, "") };
        let ch = st.channels[i];
        slider::slider(w, frame, &format!("{} {name}", st.title), def, ch);
        let s = st.clone();
        let mut first = true;
        w.effect(move |w| {
            let v = w.get(ch);
            if std::mem::take(&mut first) {
                return;
            }
            w.untrack(|w| {
                let mut c = w.peek(s.value).unwrap_or([0, 0, 0, 255]);
                let b = if i == 3 { (v * 255.0 / 100.0).round() as u8 } else { v.round().clamp(0.0, 255.0) as u8 };
                if c[i] != b {
                    c[i] = b;
                    s.set(w, c);
                }
            });
        });
    }
    // Escape from any control of the picker closes it and gives the swatch the keyboard (CP5).
    popup::escape_closes(
        w,
        frame,
        Rc::new(move |w: &mut World| {
            close(w, &s);
            let sw = s.swatch.get();
            w.set_focus(Some(sw));
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_reads_three_six_and_eight_digits_and_writes_capitals() {
        assert_eq!(parse_hex("#aBc", true), Some([170, 187, 204, 255]));
        assert_eq!(parse_hex(" 123456 ", false), Some([0x12, 0x34, 0x56, 255]));
        assert_eq!(parse_hex("#C8645600", true), Some([200, 100, 86, 0]));
        for bad in ["", "#12", "#12ggff", "💜ab", "ééé", "#12345600"] {
            assert_eq!(parse_hex(bad, false), None, "{bad}");
        }
        // An opaque picker takes an eight-digit colour whose alpha is full.
        assert_eq!(parse_hex("#123456FF", false), Some([0x12, 0x34, 0x56, 255]));
        assert_eq!(format_hex([200, 100, 86, 0]), "#C8645600");
        assert_eq!(format_hex([0x12, 0x34, 0xFF, 255]), "#1234FF");
    }

    #[test]
    fn hsv_round_trips() {
        for c in [[255, 0, 0, 255], [18, 52, 86, 255], [200, 100, 86, 128], [0, 0, 0, 255], [255, 255, 255, 255]] {
            let [h, s, v] = to_hsv(c);
            assert_eq!(from_hsv(h, s, v, c[3]), c, "{c:?}");
        }
    }
}
