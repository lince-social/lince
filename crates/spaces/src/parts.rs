//! The few parts the Space Castles add to the shared panel kit (`lince_controls::look`): a
//! button that shows it is the chosen one, the buttons a few Castles drew at their own size, and
//! the libraries' credits.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;

/// A panel's caption and label size.
pub const CAPTION: f32 = look::SMALL;

/// The kit's button; the chosen one of a set takes a light accent fill.
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    text: &str,
    selected: bool,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = look::button(w, parent, text, f);
    if selected {
        w.set_visual(b, visual(true));
    }
    b
}

/// The kit's button with its own label size, padding (across, down) and least height (a few
/// panels drew theirs at their own size).
#[allow(clippy::too_many_arguments)]
pub fn styled_button(
    w: &mut World,
    parent: NodeIdx,
    text: &str,
    selected: bool,
    size: f32,
    padding: [f32; 2],
    least: f32,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default()
            .pad_xy(padding[0], padding[1])
            .min_h(least),
        look::text(size, look::INK),
        text,
    );
    w.set_visual(n, visual(selected));
    look::make_button(w, n, Some(text.into()), f);
    n
}

/// A Castle's button (the Castles' feeds and Simulation's): the kit's button, 8 × 4 padding.
pub fn castle_button(
    w: &mut World,
    parent: NodeIdx,
    text: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    styled_button(
        w,
        parent,
        text,
        false,
        look::BODY,
        [look::BUTTON_PAD[0], 4.],
        look::BUTTON_MIN_H,
        f,
    )
}

/// A button's look, chosen or not.
pub fn visual(selected: bool) -> Visual {
    Visual {
        fill: if selected {
            look::faded(look::ACCENT, 72)
        } else {
            0
        },
        ..look::button_visual()
    }
}

/// The kit's captioned field; returns the input.
pub fn field(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    value: &str,
    max_chars: usize,
) -> NodeIdx {
    look::field(w, parent, caption, value, max_chars)
}

/// The kit's panel frame for a Sand that had a Sand type (its outer frame takes the Sand's
/// background, border and roundness); returns the body.
pub fn sand_frame(w: &mut World, parent: NodeIdx, title: &str) -> NodeIdx {
    let body = look::frame(w, parent, title);
    let frame = w.rows.parent[body as usize];
    w.set_visual(frame, look::sand_visual());
    body
}

/// The kit's wrapping row.
pub fn row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    look::wrap_row(w, parent)
}

/// "Licenses" in `controls`, which shows the libraries' credits under it in `parent`: up to 240
/// high, scrolling, one card per library (its name; pressed, its authors and licence).
pub fn credits(w: &mut World, controls: NodeIdx, parent: NodeIdx, entries: Credits) {
    let open = credits_button(w, controls);
    credits_area(w, parent, open, entries);
}

/// The libraries a Castle names: name, authors, licence.
pub type Credits = &'static [(&'static str, &'static str, &'static str)];

/// The "Licenses" button; its signal says whether the credits show.
pub fn credits_button(w: &mut World, controls: NodeIdx) -> Signal<bool> {
    let open = w.signal(false);
    let toggle = look::button(w, controls, look::tr(look::Tr::Licenses), move |w| {
        let next = !w.get(open);
        w.set(open, next);
    });
    w.effect(move |w| {
        let shown = w.get(open);
        w.untrack(|w| w.set_visual(toggle, visual(shown)));
    });
    open
}

/// The credits, while `open`: built the first time they show.
pub fn credits_area(w: &mut World, parent: NodeIdx, open: Signal<bool>, entries: Credits) {
    let mut l = LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y().gap(8.);
    l.max[1] = 240.;
    let area = w.node(parent, NodeKind::Scroll, l.clone(), Visual::NONE);
    w.effect(move |w| {
        let shown = w.get(open);
        let mut now = l.clone();
        now.padding[1] = if shown { 8. } else { 0. };
        w.untrack(|w| w.set_layout(area, now));
        if !shown {
            return;
        }
        w.untrack(|w| {
            for &(name, author, licence) in entries {
                let section = w.node(
                    area,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.),
                    Visual::NONE,
                );
                let l = LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .pad(10.)
                    .gap(8.)
                    .align(Align::Start, Align::Centre);
                let card = w.node(
                    section,
                    NodeKind::Box,
                    l,
                    Visual {
                        fill: look::PANEL,
                        ..look::button_visual()
                    },
                );
                w.label(
                    card,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::LEAD, look::INK),
                    name,
                );
                let expanded = w.signal(false);
                w.bound_label(
                    card,
                    LayoutStyle::default(),
                    look::text(look::LEAD, look::INK),
                    move |w| {
                        if w.get(expanded) {
                            "−".into()
                        } else {
                            "+".into()
                        }
                    },
                );
                look::make_button(w, card, Some(name.into()), move |w| {
                    let next = !w.get(expanded);
                    w.set(expanded, next);
                });
                let body = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.)),
                    Visual::NONE,
                );
                w.effect(move |w| {
                    if w.get(expanded) {
                        w.untrack(|w| {
                            look::paragraph(
                                w,
                                body,
                                look::BODY,
                                look::INK,
                                &format!("{author}\n\n{licence}"),
                            )
                        });
                    }
                });
            }
        });
    });
}
