//! Panel composition. Sizes are authored once at the default theme's scale.

use crate::look;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::World;
pub use lince_controls::look::{
    BODY, BUTTON_MIN_H, BUTTON_PAD, COLUMN_GAP as GAP, INK, INPUT, INPUT_PAD as FIELD_PAD,
    PANEL_PAD, ROW_GAP, SMALL as CAPTION, STATUS, TITLE,
};

pub fn text(size: f32) -> TextStyle {
    lince_controls::look::text(size, INK)
}

/// A panel Castle's frame on `root` (`sand_panel::frame`): padded 10, 8 between its parts, its
/// title at 20 px; returns the body, a column that takes the rest.
pub fn frame(w: &mut World, root: NodeIdx, title: &str) -> NodeIdx {
    let f = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(PANEL_PAD)
            .gap(GAP)
            .clip(),
        look::card_visual(),
    );
    let t = w.label(f, LayoutStyle::default(), text(TITLE), title);
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    w.node(
        f,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(GAP),
        Visual::NONE,
    )
}

pub use lince_controls::look::wrap_row as row;

/// A label at `size`.
pub fn label(w: &mut World, parent: NodeIdx, size: f32, s: &str) -> NodeIdx {
    w.label(parent, LayoutStyle::default(), text(size), s)
}

/// A button named by its caption.
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    named_button(w, parent, caption, caption, f)
}

/// [`button`] with an accessible name apart from its caption (the names tests and lessons look
/// for stay English while the caption is in the interface's language).
pub fn named_button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.label(parent, button_style(), text(BODY), caption);
    w.set_visual(b, look::button_visual());
    make_button(w, b, name, f);
    b
}

/// A button whose caption follows `caption`.
pub fn bound_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    caption: impl FnMut(&mut World) -> std::sync::Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.bound_label(parent, button_style(), text(BODY), caption);
    w.set_visual(b, look::button_visual());
    make_button(w, b, name, f);
    b
}

pub use lince_controls::look::button_layout as button_style;

/// Node `n` as a button named `name` (empty: named by its text): a click, the keyboard (Tab
/// reaches it).
pub fn make_button(w: &mut World, n: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) {
    lince_controls::look::make_button(w, n, (!name.is_empty()).then(|| name.into()), f);
}

/// A library a Castle credits: its name, its authors, its licence's text.
pub type Credit = (&'static str, &'static str, &'static str);

/// The old credits' sizes: names 16 px, licences 14 px, the list 240 high while shown.
const CREDIT_NAME: f32 = 16.0;
const CREDIT_TEXT: f32 = 14.0;
const CREDITS_HEIGHT: f32 = 240.0;

/// "Licenses and credits" (`sand_panel::credits`): a button in `controls` that shows or hides,
/// at the end of `parent` and 240 high, one bordered card per library (its name and "+";
/// pressed, "−" and its authors and licence under it). Built only while shown.
pub fn credits(w: &mut World, controls: NodeIdx, parent: NodeIdx, entries: &'static [Credit]) {
    let open = w.signal(false);
    button(w, controls, "Licenses and credits", move |w| {
        let next = !w.peek(open).unwrap_or(false);
        w.set(open, next);
    });
    let shown = |on: bool| {
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(if on { CREDITS_HEIGHT } else { 0.0 }))
            .gap(GAP)
            .scroll_y()
    };
    let area = w.node(parent, NodeKind::Scroll, shown(false), Visual::NONE);
    w.effect(move |w| {
        let on = w.get(open);
        w.untrack(|w| {
            w.set_layout(area, shown(on));
            if !on {
                return;
            }
            for &(name, author, licence) in entries {
                let section = w.node(
                    area,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).gap(GAP),
                    Visual::NONE,
                );
                let card = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .pad(PANEL_PAD)
                        .gap(GAP)
                        .align(Align::Start, Align::Centre),
                    Visual {
                        fill: look::PANEL,
                        ..look::button_visual()
                    },
                );
                w.label(
                    card,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    text(CREDIT_NAME),
                    name,
                );
                let expanded = w.signal(false);
                w.bound_label(card, LayoutStyle::default(), text(CREDIT_NAME), move |w| {
                    if w.get(expanded) {
                        "−".into()
                    } else {
                        "+".into()
                    }
                });
                make_button(w, card, name, move |w| {
                    let next = !w.peek(expanded).unwrap_or(false);
                    w.set(expanded, next);
                });
                let body = w.node(
                    section,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad_xy(BUTTON_PAD[0], 4.0),
                    Visual::NONE,
                );
                w.effect(move |w| {
                    if w.get(expanded) {
                        w.untrack(|w| {
                            w.label(
                                body,
                                LayoutStyle::default().w(Sizing::Fill(1.0)),
                                text(CREDIT_TEXT),
                                &format!("{author}\n\n{licence}"),
                            );
                        });
                    }
                });
            }
        });
    });
}

/// The visible caption can be translated while the field keeps its name.
pub fn field(w: &mut World, parent: NodeIdx, caption: &str, name: &str) -> NodeIdx {
    lince_controls::look::paragraph(w, parent, CAPTION, INK, caption);
    lince_controls::look::local_input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.0)), name)
}
