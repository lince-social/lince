//! The old interface's shared controls, as the components' panels were made of them
//! (`controls.rs` and `sand_panel.rs` at `51684cbe`): a panel's
//! frame and title, a caption over a one-line field, a button, a wrapping row. Sizes are written
//! at the default theme's values; Content scales gaps, paddings and type by the theme's metric
//! tokens. Text inside a Sand or a Castle is in its Sand text.

use crate::look;
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::world::{FieldBinding, World};
use std::rc::Rc;

/// Text: inside a Sand or a Castle it resolves to its Sand text, as the old `text_token` rule.
pub const INK: u32 = look::INK;
/// A panel's title (20 px), a button's caption (14), a field's caption (13), a status line (12),
/// a field's text (16 on a 20 px line).
pub const TITLE: f32 = 20.0;
pub const BODY: f32 = 14.0;
pub const CAPTION: f32 = 13.0;
pub const STATUS: f32 = 12.0;
pub const INPUT: f32 = 16.0;
const INPUT_LINE: f32 = 1.25;
/// A panel's padding and gap (`sand_panel::frame`: 10 and 8); a column's gap (8); a row's gaps
/// (8 on a line, 6 between lines).
pub const PANEL_PAD: f32 = 10.0;
pub const GAP: f32 = 8.0;
pub const ROW_GAP: [f32; 2] = [8.0, 6.0];
/// A button's padding (8 × 5) and least height (30); a field's padding (4).
pub const BUTTON_PAD: [f32; 2] = [8.0, 5.0];
pub const BUTTON_MIN_H: f32 = 30.0;
pub const FIELD_PAD: f32 = 4.0;

/// Text at `size` in the Sand text, on the old line height.
pub fn text(size: f32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.2,
        colour: INK,
    }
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

/// A wrapping row (`controls::row`).
pub fn row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(ROW_GAP[0], ROW_GAP[1])
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

/// A label at `size`.
pub fn label(w: &mut World, parent: NodeIdx, size: f32, s: &str) -> NodeIdx {
    w.label(parent, LayoutStyle::default(), text(size), s)
}

/// A button (`sand_panel::button`): its caption at 14 px in the accent border.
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

/// A button's layout: padded 8 across and, down, so that one line of its caption makes it 30
/// high (the old 5 and least height 30). The button is its caption's own node.
pub fn button_style() -> LayoutStyle {
    let down = ((BUTTON_MIN_H - BODY * 1.2) * 0.5).max(BUTTON_PAD[1]);
    LayoutStyle::default().pad_xy(BUTTON_PAD[0], down)
}

/// Node `n` as a button named `name` (empty: named by its text): a click, the keyboard (Tab
/// reaches it).
pub fn make_button(w: &mut World, n: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) {
    w.on_click(n, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(n).or_default().focusable = true;
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: (!name.is_empty()).then(|| name.to_string().into()),
            ..Default::default()
        },
    );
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

/// A caption over a one-line field (`sand_panel::field`); returns the field, named by its
/// caption.
pub fn field(w: &mut World, parent: NodeIdx, caption: &str, name: &str) -> NodeIdx {
    label(w, parent, CAPTION, caption);
    let f = w.field(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(FIELD_PAD),
        look::field_visual(),
        TextStyle {
            line_height: INPUT_LINE,
            ..text(INPUT)
        },
        FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.to_string().into()),
            ..Default::default()
        },
    );
    f
}
