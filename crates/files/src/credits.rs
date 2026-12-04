//! "Licenses and credits" of the Command Castle and of a run's "Terminal" panel (the old
//! `sand_panel::credits` with the old `terminal::CREDITS`): a button that shows or hides, 240
//! high, one bordered card per library (its name and "+"; pressed, "−" and its authors and
//! licence under it). The cards are built only while shown.

use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK};

/// A library: its name, its authors, its licence's text.
pub type Credit = (&'static str, &'static str, &'static str);

/// What the old Command Castle credited (the Terminal's list): the pseudo-terminal a run is
/// started on and the face its output is drawn in. The old list also named libghostty and Wasmi,
/// its emulator then, which the new run view does not use (as the new Terminal's list).
pub const CREDITS: &[Credit] = &[
    (
        "portable-pty",
        "Wez Furlong and contributors",
        include_str!("../../components/licenses/portable-pty.txt"),
    ),
    (
        "DejaVu Sans Mono",
        "Bitstream and DejaVu contributors",
        include_str!("../../../institute/assets/fonts/DejaVuSans/LICENSE"),
    ),
];

/// The old cards' sizes: names 16 px, licences 14 px, the list 240 high while shown.
const NAME: f32 = 16.0;
const TEXT: f32 = 14.0;
const HEIGHT: f32 = 240.0;

/// A column of no gap for a row of buttons and, under it, the credits: hidden, the credits take
/// no room and add no gap, as the old hidden list (`Display::None`) did.
pub fn block(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(parent, NodeKind::Box, block_layout(false), Visual::NONE)
}

fn block_layout(open: bool) -> LayoutStyle {
    LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .gap(if open { look::COLUMN_GAP } else { 0.0 })
}

/// "Licenses and credits" in `controls`: the cards show at the end of `block` (made by
/// [`block`]), 240 high, 8 below what comes before them there.
pub fn credits(w: &mut World, block: NodeIdx, controls: NodeIdx, entries: &'static [Credit]) {
    let open = w.signal(false);
    look::button(w, controls, look::tr(look::Tr::Licenses), move |w| {
        let next = !w.peek(open).unwrap_or(false);
        w.set(open, next);
    });
    let shown = |on: bool| {
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(if on { HEIGHT } else { 0.0 }))
            .gap(look::PANEL_GAP)
            .scroll_y()
    };
    let area = w.node(block, NodeKind::Scroll, shown(false), Visual::NONE);
    w.effect(move |w| {
        let on = w.get(open);
        w.untrack(|w| {
            w.set_layout(area, shown(on));
            w.set_layout(block, block_layout(on));
            if !on {
                return;
            }
            for &(name, author, licence) in entries {
                let section = w.node(
                    area,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .gap(look::PANEL_GAP),
                    Visual::NONE,
                );
                let card = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .pad(look::PANEL_PAD)
                        .gap(look::PANEL_GAP)
                        .align(Align::Start, Align::Centre),
                    Visual {
                        fill: look::PANEL,
                        ..look::button_visual()
                    },
                );
                w.label(
                    card,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(NAME, INK),
                    name,
                );
                let expanded = w.signal(false);
                w.bound_label(
                    card,
                    LayoutStyle::default(),
                    look::text(NAME, INK),
                    move |w| {
                        if w.get(expanded) {
                            "−".into()
                        } else {
                            "+".into()
                        }
                    },
                );
                look::make_button(w, card, Some(name.into()), move |w| {
                    let next = !w.peek(expanded).unwrap_or(false);
                    w.set(expanded, next);
                });
                let body = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad_xy(look::BUTTON_PAD[0], 4.0),
                    Visual::NONE,
                );
                w.effect(move |w| {
                    if w.get(expanded) {
                        w.untrack(|w| {
                            look::paragraph(w, body, TEXT, INK, &format!("{author}\n\n{licence}"));
                        });
                    }
                });
            }
        });
    });
}
