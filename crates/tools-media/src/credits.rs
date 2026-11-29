//! "Licenses and credits" of the media Castles: the old `sand_panel::credits` — a button that
//! shows, under it and up to 240 high, one card per library (its name and "+"; pressed, its
//! authors and licence in 14 px).
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;

/// A library: its name, its authors, its licence.
pub type Credit = (&'static str, &'static str, &'static str);

/// The Video Castle's libraries, as the old one credited them (its decoder, audio output, hashing,
/// network and pictures).
pub const VIDEO: &[Credit] = &[
    ("FFmpeg", "The FFmpeg developers · https://ffmpeg.org · external media decoder", include_str!("../licenses/ffmpeg-GPLv3.txt")),
    ("CPAL", "The CPAL contributors", include_str!("../licenses/cpal-Apache-2.0.txt")),
    ("BLAKE3", "Jack O'Connor, Samuel Neves and contributors", include_str!("../licenses/blake3-CC0.txt")),
    ("Reqwest", "Sean McArthur and contributors", include_str!("../licenses/reqwest-MIT.txt")),
    ("Tokio", "Tokio contributors", include_str!("../licenses/tokio-MIT.txt")),
    ("Futures", "The Rust Project Developers", include_str!("../licenses/futures-MIT.txt")),
    ("Image", "The image-rs developers", include_str!("../licenses/image-MIT.txt")),
    ("Tokio Tungstenite", "Tokio Tungstenite contributors", include_str!("../licenses/tokio-tungstenite-MIT.txt")),
    ("Tungstenite", "Tungstenite contributors", include_str!("../licenses/tungstenite-MIT.txt")),
];

/// The old cards' sizes: 16 px names, 14 px licences, the area at most 240 high.
const NAME: f32 = 16.;
const TEXT: f32 = 14.;
const HEIGHT: f32 = 240.;

/// "Licenses and credits" in `controls`; the credits show under it in `parent`, built the first
/// time they show.
pub fn credits(w: &mut World, controls: NodeIdx, parent: NodeIdx, entries: &'static [Credit]) {
    let open = w.signal(false);
    look::button(w, controls, look::tr(look::Tr::Licenses), move |w| {
        let next = !w.peek(open).unwrap_or(false);
        w.set(open, next);
    });
    let mut l = LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y().gap(look::PANEL_GAP);
    l.max[1] = HEIGHT;
    let area = w.node(parent, NodeKind::Scroll, l, Visual::NONE);
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        w.untrack(|w| {
            for &(name, author, licence) in entries {
                let section = w.node(area, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.)).gap(look::PANEL_GAP), Visual::NONE);
                let card = w.node(section, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.)).pad(look::PANEL_PAD).gap(look::PANEL_GAP).align(Align::Start, Align::Centre), Visual { fill: look::PANEL, ..look::button_visual() });
                w.label(card, LayoutStyle::default().w(Sizing::Fill(1.)), look::text(NAME, look::INK), name);
                let expanded = w.signal(false);
                w.bound_label(card, LayoutStyle::default(), look::text(NAME, look::INK), move |w| if w.get(expanded) { "−".into() } else { "+".into() });
                look::make_button(w, card, Some(name.into()), move |w| {
                    let next = !w.peek(expanded).unwrap_or(false);
                    w.set(expanded, next);
                });
                let body = w.node(section, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.)).pad_xy(look::BUTTON_PAD[0], 4.), Visual::NONE);
                w.effect(move |w| {
                    if w.get(expanded) {
                        w.untrack(|w| look::paragraph(w, body, TEXT, look::INK, &format!("{author}\n\n{licence}")));
                    }
                });
            }
        });
    });
}
