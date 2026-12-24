use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, INK};

pub type Credit = (&'static str, &'static str, &'static str);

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

const NAME: f32 = 16.0;
const TEXT: f32 = 14.0;
const HEIGHT: f32 = 240.0;

pub fn block(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(parent, NodeKind::Box, block_layout(false), Visual::NONE)
}

fn block_layout(open: bool) -> LayoutStyle {
    LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .gap(if open { look::COLUMN_GAP } else { 0.0 })
}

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
