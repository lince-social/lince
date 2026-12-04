//! The colour picker (parity CP): a swatch over a checkerboard and a hex field, both always shown,
//! and a picker that opens as a popup from the swatch: a saturation–value square, a hue strip and
//! one slider per channel (Red, Green, Blue, and Opacity for a picker with transparency).
//!
//! The hex field, the square, the strip and the sliders share one colour: a change in any of them
//! shows in the others at once, and the picker's value changes only when the colour really
//! changes (never twice for one change). Invalid hex text keeps the last valid colour and says how
//! to write one. A picker without transparency keeps every colour opaque.
//!
//! The square and the strip are single primitives the GPU computes (`05k`; `Paint::PickerHsv`,
//! `Paint::PickerHue`), and each is one value region the Stage drags (stage DS-33): a press puts
//! the colour under the pointer, the Stage moves the ring (or the strip's marker) itself in the
//! frame the pointer moves, and Content takes the new fractions at most once per turn
//! (lince-workspace DECISIONS.md EL-08).

use crate::look::{self, DANGER, MUTED, SMALL};
use crate::popup::{self, PopupDef};
use crate::slider::{self, SliderDef};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::text::keys::keysym;
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{Builder, Paint, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The picker popup's width; the square and the strip span it inside its 8 px padding.
pub const PICKER_W: f32 = 300.0;
/// The saturation–value square, and the hue strip's height.
pub const SQUARE: [f32; 2] = [PICKER_W - 16.0, 156.0];
pub const STRIP_H: f32 = 20.0;
/// The square's ring and the strip's marker, which the Stage moves while dragging.
pub const RING: f32 = 12.0;
pub const MARKER: f32 = 4.0;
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
        *ch = if t.len() == 3 {
            u8::from_str_radix(&t[i..i + 1], 16).ok()? * 17
        } else {
            u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).ok()?
        };
    }
    (alpha || c[3] == 255).then_some(c)
}

/// `#RRGGBB` for an opaque colour, `#RRGGBBAA` otherwise, in capitals.
pub fn format_hex(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2], c[3])
    }
}

/// What invalid hex text says.
pub fn hex_hint(alpha: bool) -> &'static str {
    if alpha {
        "Use #RGB, #RRGGBB or #RRGGBBAA."
    } else {
        "Use an opaque color: #RGB or #RRGGBB."
    }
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

/// The two ends of channel `i`'s track for colour `c` (CP4): the colour with that channel at 0
/// and at 255, the other channels as they are — opaque for the colour channels, so the opacity
/// track alone shows transparency. Premultiplied literals.
fn channel_ends(mut c: [u8; 4], i: usize) -> (u32, u32) {
    if i < 3 {
        c[3] = 255;
    }
    let i = i.min(3);
    c[i] = 0;
    let from = rgba(c[0], c[1], c[2], c[3]);
    c[i] = 255;
    (from, rgba(c[0], c[1], c[2], c[3]))
}

/// A channel's slider value: 0–255, or 0–100 % for opacity.
fn channel_value(c: [u8; 4], i: usize) -> f64 {
    if i == 3 {
        f64::from(c[3]) * 100.0 / 255.0
    } else {
        f64::from(c[i])
    }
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
    /// The hex text last read or written, so a change of the field is told from a change made here.
    seen: RefCell<String>,
    /// The colour last shown here, so a value set from outside is told from one set here.
    current: Cell<[u8; 4]>,
}

impl State {
    /// The colour changed here (a slider, a value from outside): every view follows, and so does
    /// the hex text.
    fn set(&self, w: &mut World, c: [u8; 4]) {
        self.apply(w, c, true);
    }

    /// The colour changed in the square or the strip, whose hue is exact: it is kept as it is,
    /// not read back from the rounded colour (a drag would drift).
    fn set_keeping_hue(&self, w: &mut World, c: [u8; 4]) {
        self.apply(w, c, false);
    }

    fn apply(&self, w: &mut World, c: [u8; 4], hue_from_colour: bool) {
        let c = if self.alpha {
            c
        } else {
            [c[0], c[1], c[2], 255]
        };
        let [h, s, _] = to_hsv(c);
        if hue_from_colour && s > 0.0 {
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
        self.current.set(c);
        w.set(self.value, c);
    }
}

/// A colour picker titled `title` showing and setting `value` (straight-alpha sRGB8); with
/// `alpha` false every colour is opaque. Returns the swatch.
pub fn colour_picker(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    value: Signal<[u8; 4]>,
    alpha: bool,
) -> NodeIdx {
    let mut c = w.untrack(|w| w.get(value));
    if !alpha && c[3] != 255 {
        c[3] = 255;
        w.set(value, c);
    }
    let channels = (0..if alpha { 4 } else { 3 })
        .map(|i| w.signal(channel_value(c, i)))
        .collect();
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
        seen: RefCell::new(format_hex(c)),
        current: Cell::new(c),
    });
    let group = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            min: [260.0, 0.0],
            ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0)
        },
        Visual::NONE,
    );
    let header = w.node(
        group,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let swatch = w.node(
        header,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(48.0, 32.0),
        Visual {
            border: 1.0,
            border_colour: look::ACCENT,
            ..Visual::NONE
        },
    );
    let board = w.node(
        swatch,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Grid { cols: 4 },
            ..LayoutStyle::default()
        }
        .fixed(48.0, 32.0),
        Visual::NONE,
    );
    for i in 0..8usize {
        let light = (i + i / 4) % 2 == 0;
        w.node(
            board,
            NodeKind::Box,
            LayoutStyle::default().fixed(12.0, 16.0),
            Visual {
                fill: if light {
                    rgba(220, 220, 220, 255)
                } else {
                    rgba(100, 100, 100, 255)
                },
                ..Visual::NONE
            },
        );
    }
    let preview = w.node(
        swatch,
        NodeKind::Box,
        LayoutStyle::default().fixed(48.0, 32.0),
        Visual::NONE,
    );
    w.effect(move |w| {
        let c = w.get(value);
        w.set_visual(
            preview,
            Visual {
                fill: rgba(c[0], c[1], c[2], c[3]),
                border: 1.0,
                border_colour: look::ACCENT,
                ..Visual::NONE
            },
        );
    });
    st.swatch.set(swatch);
    let s = st.clone();
    look::make_button(
        w,
        swatch,
        Some(format!("Choose {title} color").into()),
        move |w| {
            if s.open.get().is_some() {
                close(w, &s)
            } else {
                open(w, &s)
            }
        },
    );
    let s = st.clone();
    look::on_key(w, swatch, move |w, _n, ks, _r| {
        if ks == keysym::ESCAPE && s.open.get().is_some() {
            close(w, &s);
            return true;
        }
        false
    });
    let hex = look::input(
        w,
        header,
        LayoutStyle::default().w(Sizing::Fixed(160.0)).pad(4.0),
        &format!("{title} color, hex value"),
        &format_hex(c),
        MAX_HEX,
    );
    st.hex.set(hex);
    let error = st.error;
    let err = w.bound_label(
        group,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| w.get(error),
    );
    w.semantics(
        err,
        Semantics {
            role: Role::Label,
            name: Some(format!("{title} color error").into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(hex) else {
            return;
        };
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
                    s.current.set(c);
                    w.set(s.value, c);
                }
                None => w.set(s.error, Arc::from(hex_hint(s.alpha))),
            }
        });
    });
    let s = st.clone();
    w.effect(move |w| {
        let c = w.get(s.value);
        if c != s.current.get() {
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
    let size = [
        PICKER_W,
        16.0 + SQUARE[1] + 8.0 + STRIP_H + 8.0 + rows * (18.0 + 36.0 + 8.0),
    ];
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, _item, root| picker(w, root, &s));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |_w: &mut World| s.open.set(None));
    let title = format!("{} color picker", st.title);
    let p = popup::open(
        w,
        swatch,
        PopupDef {
            title,
            size,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    );
    st.open.set(p);
}

fn close(w: &mut World, st: &State) {
    if let Some(p) = st.open.get() {
        popup::close(w, p);
    }
}

/// The picker's rows, built in the popup's item.
fn picker(w: &mut World, root: NodeIdx, st: &Rc<State>) {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(8.0)
            .gap(8.0),
        look::floating_visual(),
    );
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
    let square = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(SQUARE[0], SQUARE[1]),
        Visual {
            fill: rgba(255, 255, 255, 255),
            ..Visual::NONE
        },
    );
    w.semantics(
        square,
        Semantics {
            role: Role::Group,
            name: Some(format!("{} saturation and value", st.title).into()),
            ..Default::default()
        },
    );
    let ring = w.owner_node(
        square,
        NodeKind::Box,
        LayoutStyle::default().fixed(RING, RING),
        Visual {
            fill: 0,
            border: 2.0,
            border_colour: rgba(255, 255, 255, 255),
            radius: RING * 0.5,
            shadow: Some(([0.0, 0.0, 2.0, 0.0], rgba(0, 0, 0, 160))),
        },
    );
    let s = st.clone();
    let on_square: ValueHandler = Rc::new(move |w: &mut World, _n, f: [f32; 2], _phase| {
        let h = w.peek(s.hue).unwrap_or(0.0);
        let a = w.peek(s.value).map_or(255, |c| c[3]);
        let c = from_hsv(h, f[0], 1.0 - f[1], a);
        if w.peek(s.value) != Some(c) {
            s.set_keeping_hue(w, c);
        }
    });
    w.rows.handlers.entry(square).or_default().value = Some((
        ValueSpec {
            axes: [true, true],
            steps: [0, 0],
            thumb: Some(ring),
        },
        on_square,
    ));
    let hue = st.hue;
    let value = st.value;
    w.effect(move |w| {
        let h = w.get(hue);
        w.set_paint(square, Paint::PickerHsv { hue: h });
    });
    w.effect(move |w| {
        let [_, sat, val] = to_hsv(w.get(value));
        let at = [sat * (SQUARE[0] - RING), (1.0 - val) * (SQUARE[1] - RING)];
        w.set_layout(
            ring,
            LayoutStyle {
                free_pos: at,
                ..LayoutStyle::default().fixed(RING, RING)
            },
        );
    });
    let strip = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(SQUARE[0], STRIP_H),
        Visual {
            fill: rgba(255, 255, 255, 255),
            ..Visual::NONE
        },
    );
    w.set_paint(strip, Paint::PickerHue);
    w.semantics(
        strip,
        Semantics {
            role: Role::Group,
            name: Some(format!("{} hue", st.title).into()),
            ..Default::default()
        },
    );
    let marker = w.owner_node(
        strip,
        NodeKind::Box,
        LayoutStyle::default().fixed(MARKER, STRIP_H),
        Visual {
            fill: rgba(255, 255, 255, 255),
            border: 1.0,
            border_colour: rgba(0, 0, 0, 200),
            radius: 1.0,
            shadow: None,
        },
    );
    let s = st.clone();
    let on_strip: ValueHandler = Rc::new(move |w: &mut World, _n, f: [f32; 2], _phase| {
        let h = (f[0] * 360.0).clamp(0.0, 359.99);
        let cur = w.peek(s.value).unwrap_or([0, 0, 0, 255]);
        let [_, sat, val] = to_hsv(cur);
        let (sat, val) = if sat == 0.0 {
            (1.0, val.max(0.5))
        } else {
            (sat, val)
        };
        w.set(s.hue, h);
        let c = from_hsv(h, sat, val, cur[3]);
        if w.peek(s.value) != Some(c) {
            s.set_keeping_hue(w, c);
        }
    });
    w.rows.handlers.entry(strip).or_default().value = Some((
        ValueSpec {
            axes: [true, false],
            steps: [0, 0],
            thumb: Some(marker),
        },
        on_strip,
    ));
    w.effect(move |w| {
        let h = w.get(hue);
        let at = [h.rem_euclid(360.0) / 360.0 * (SQUARE[0] - MARKER), 0.0];
        w.set_layout(
            marker,
            LayoutStyle {
                free_pos: at,
                ..LayoutStyle::default().fixed(MARKER, STRIP_H)
            },
        );
    });
    let item = w.rows.item[square as usize];
    w.hit_dirty.insert(item);
    let s = st.clone();
    for (i, name) in CHANNELS.iter().enumerate().take(st.channels.len()) {
        look::label(w, frame, SMALL, MUTED, name);
        let def = if i == 3 {
            SliderDef::new(0.0, 100.0, 1.0, 0, "%")
        } else {
            SliderDef::new(0.0, 255.0, 1.0, 0, "")
        };
        let ch = st.channels[i];
        let track = slider::slider(w, frame, &format!("{} {name}", st.title), def, ch);
        if let Some(track) = track.filter(|_| {
            lince_content::vocab::unvalidated::allows(
                lince_content::vocab::unvalidated::path::GRADIENT,
            )
        }) {
            w.set_visual(
                track,
                Visual {
                    fill: look::TRACK,
                    ..Visual::NONE
                },
            );
            let s = st.clone();
            w.effect(move |w| {
                let (from, to) = channel_ends(w.get(s.value), i);
                w.set_paint(
                    track,
                    Paint::Gradient {
                        from,
                        to,
                        angle: 0.0,
                    },
                );
            });
        }
        let s = st.clone();
        let mut first = true;
        w.effect(move |w| {
            let v = w.get(ch);
            if std::mem::take(&mut first) {
                return;
            }
            w.untrack(|w| {
                let mut c = w.peek(s.value).unwrap_or([0, 0, 0, 255]);
                let b = if i == 3 {
                    (v * 255.0 / 100.0).round() as u8
                } else {
                    v.round().clamp(0.0, 255.0) as u8
                };
                if c[i] != b {
                    c[i] = b;
                    s.set(w, c);
                }
            });
        });
    }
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
        assert_eq!(parse_hex("#123456FF", false), Some([0x12, 0x34, 0x56, 255]));
        assert_eq!(format_hex([200, 100, 86, 0]), "#C8645600");
        assert_eq!(format_hex([0x12, 0x34, 0xFF, 255]), "#1234FF");
    }

    #[test]
    fn hsv_round_trips() {
        for c in [
            [255, 0, 0, 255],
            [18, 52, 86, 255],
            [200, 100, 86, 128],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
        ] {
            let [h, s, v] = to_hsv(c);
            assert_eq!(from_hsv(h, s, v, c[3]), c, "{c:?}");
        }
    }
}
