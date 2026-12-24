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
    let t = w.label(
        f,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        text(TITLE),
        title,
    );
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

pub use lince_controls::look::{
    bound_button, button, button_layout as button_style, named_button, named_field as field,
    wrap_row as row,
};

pub fn label(w: &mut World, parent: NodeIdx, size: f32, s: &str) -> NodeIdx {
    lince_controls::look::label(w, parent, size, INK, s)
}

pub fn make_button(w: &mut World, n: NodeIdx, name: &str, f: impl Fn(&mut World) + 'static) {
    lince_controls::look::make_button(w, n, (!name.is_empty()).then(|| name.into()), f);
}

pub type Credit = (&'static str, &'static str, &'static str);

const CREDIT_NAME: f32 = INPUT;
const CREDIT_TEXT: f32 = BODY;
const CREDITS_HEIGHT: f32 = 240.0;

pub fn credits(w: &mut World, controls: NodeIdx, parent: NodeIdx, entries: &'static [Credit]) {
    let open = w.signal(false);
    let toggle = button(w, controls, "Licenses and credits", move |w| {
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
            lince_controls::dropdown::set_expanded(w, toggle, on);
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
                    let opened = w.get(expanded);
                    lince_controls::dropdown::set_expanded(w, card, opened);
                    if opened {
                        w.untrack(|w| {
                            let text = w.label(
                                body,
                                LayoutStyle::default().w(Sizing::Fill(1.0)),
                                text(CREDIT_TEXT),
                                &format!("{author}\n\n{licence}"),
                            );
                            lince_controls::look::copyable_output(w, text);
                        });
                    }
                });
            }
        });
    });
}
