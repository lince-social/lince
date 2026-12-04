//! The rows every section is made of: the section's frame (its heading, what is saved now, the
//! switch that shows its editor, its status line), a text field and a switch bound to a draft,
//! and the row that saves or discards it.

use crate::model::{Section, Setting};
use crate::state::{Form, Kept, Shared};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::{FieldBinding, World};
use lince_controls::look::{self, INK};
use std::rc::Rc;
use std::sync::Arc;

/// A wrapped note in the quiet colour.
pub fn note(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::paragraph(w, parent, look::BODY, INK, s)
}

/// A text button that reads `caption` and is named `name`: a short word in a row of a list
/// ("Edit"), named after the row it belongs to ("Edit rule Terminals").
pub fn button(
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().pad(4.0),
        look::text(look::BODY, look::ACCENT),
        caption,
    );
    look::make_button(w, n, Some(name.into()), f);
    n
}

/// An accordion of the Customization page, as the old one: a header the page's width (the panel
/// colour, its accent line at the control border, square, padding 8) with its 18 px title and
/// "+" or "−" at the right; under it, while `open`, the rows `body` builds, 8 apart and 8 in from
/// the left. Returns the accordion's column.
pub fn accordion(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    open: Signal<bool>,
    body: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    use lince_content::rows::NodeKind;
    use lince_content::style::{Align, Visual};
    const TEXT: f32 = 18.0;
    let col = look::column(w, parent, look::COLUMN_GAP);
    let header = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .pad(8.0)
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual {
            fill: look::SURFACE,
            radius: 0.0,
            ..look::button_visual()
        },
    );
    w.label(
        header,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(TEXT, INK),
        title,
    );
    w.bound_label(
        header,
        LayoutStyle::default(),
        look::text(TEXT, INK),
        move |w| Arc::from(if w.get(open) { "−" } else { "+" }),
    );
    let name: Arc<str> = title.into();
    look::make_button(w, header, Some(name.clone()), move |w| {
        let on = w.peek(open).unwrap_or(false);
        w.set(open, !on);
    });
    w.effect(move |w| {
        let on = w.get(open);
        w.semantics(
            header,
            Semantics {
                role: Role::Button,
                name: Some(name.clone()),
                expanded: Some(on),
                ..Default::default()
            },
        );
    });
    let mut l = look::column_layout().gap(look::COLUMN_GAP);
    l.padding[0] = 8.0;
    let slot = w.node(col, NodeKind::Box, l, Visual::NONE);
    w.effect(move |w| {
        if w.get(open) {
            w.untrack(|w| body(w, slot));
        }
    });
    col
}

/// A section: its heading, `summary` (what is saved now, kept current), a switch that shows or
/// hides its editor, the editor's rows from `body` while it shows, and its status line.
pub fn section(
    w: &mut World,
    parent: NodeIdx,
    sh: &Rc<Shared>,
    s: Section,
    summary: impl FnMut(&mut World) -> Arc<str> + 'static,
    body: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    let col = look::column(w, parent, 6.0);
    look::heading(w, col, s.title());
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::BODY,
        INK,
        &format!("Active {}", s.what()),
        summary,
    );
    let open = sh.open[s.index()];
    let (edit, hide): (Arc<str>, Arc<str>) = (
        format!("Edit {}", s.what()).into(),
        format!("Hide {}", s.what()).into(),
    );
    look::toggle(
        w,
        col,
        move |w| {
            if w.get(open) {
                hide.clone()
            } else {
                edit.clone()
            }
        },
        move |w| {
            let on = w.peek(open).unwrap_or(false);
            w.set(open, !on);
        },
    );
    let slot = look::column(w, col, 6.0);
    w.effect(move |w| {
        if w.get(open) {
            w.untrack(|w| body(w, slot));
        }
    });
    let status = sh.status[s.index()];
    look::status(w, col, &format!("Status of {}", s.what()), move |w| {
        w.get(status)
    });
    col
}

/// Keeps field `f` and the draft's text `sig` in step: what is typed is the draft's, and a draft
/// put back from outside (`reset` moved) shows in the field.
fn bind(w: &mut World, f: NodeIdx, sig: Signal<String>, reset: Signal<u32>) {
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(f) else {
            return;
        };
        if w.peek(sig).is_none_or(|kept| kept != *text) {
            w.set(sig, text.to_string());
        }
    });
    w.effect(move |w| {
        let _ = w.get(reset);
        let text = w.peek(sig).unwrap_or_default();
        let differs = w.field_text(f) != Some(text.as_str());
        if differs {
            w.set_field_text(f, &text);
        }
    });
}

/// A one-line field of the draft with its label before it; the field's name is `label`.
pub fn text(
    w: &mut World,
    parent: NodeIdx,
    form: &Form,
    i: usize,
    label: &str,
    width: f32,
    max: usize,
) -> NodeIdx {
    let row = look::wrap_row(w, parent);
    let Some(&sig) = form.texts.get(i) else {
        return row;
    };
    look::label(w, row, look::BODY, INK, label);
    let initial = w.peek(sig).unwrap_or_default();
    let f = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        label,
        &initial,
        max,
    );
    bind(w, f, sig, form.reset);
    row
}

/// A field of several lines of the draft under its label (a command's arguments, one a line).
pub fn lines(
    w: &mut World,
    parent: NodeIdx,
    form: &Form,
    i: usize,
    label: &str,
    max: usize,
) -> NodeIdx {
    let col = look::column(w, parent, 2.0);
    let Some(&sig) = form.texts.get(i) else {
        return col;
    };
    look::label(w, col, look::BODY, INK, label);
    let f = w.field(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::field_visual(),
        look::text(look::BODY, INK),
        FieldBinding::Local,
        true,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(label.into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max;
    }
    let initial = w.peek(sig).unwrap_or_default();
    if !initial.is_empty() {
        w.set_field_text(f, &initial);
    }
    bind(w, f, sig, form.reset);
    col
}

/// A switch of the draft: a button that reads the caption of its state and moves to the next
/// when pressed. A switch of two says whether it is on.
pub fn flag(
    w: &mut World,
    parent: NodeIdx,
    form: &Form,
    i: usize,
    captions: &'static [&'static str],
) -> NodeIdx {
    let Some(&sig) = form.flags.get(i) else {
        return parent;
    };
    let n = u8::try_from(captions.len()).unwrap_or(u8::MAX).max(1);
    let b = look::toggle(
        w,
        parent,
        move |w| {
            Arc::from(
                captions
                    .get(usize::from(w.get(sig) % n))
                    .copied()
                    .unwrap_or(""),
            )
        },
        move |w| {
            let next = (w.peek(sig).unwrap_or(0) % n + 1) % n;
            w.set(sig, next);
        },
    );
    if n == 2 {
        w.effect(move |w| {
            let on = w.get(sig) % 2 == 1;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    checked: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    b
}

/// A section's own reload, as the old sections had one ("Reload active focus values" and the
/// like): `discard` puts its drafts back to what is saved, its status line is cleared, and both
/// settings files are read again — a draft put back then takes what they hold.
pub fn reload(
    w: &mut World,
    parent: NodeIdx,
    sh: &Rc<Shared>,
    s: Section,
    caption: &str,
    discard: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let sh = sh.clone();
    look::button(w, parent, caption, move |w| {
        discard(w);
        sh.say(w, s, "");
        sh.send(w, crate::model::Change::Reload);
    })
}

/// The row that ends an edit: "Save …" hands the value the draft stands for to `save` (a draft
/// that breaks a rule says so in `status` and stays), "Cancel … changes" puts the saved value
/// back, and a label says whether the draft is saved or changed.
pub fn actions<T: Setting>(
    w: &mut World,
    parent: NodeIdx,
    kept: &Rc<Kept<T>>,
    status: Signal<Arc<str>>,
    what: &str,
    save: impl Fn(&mut World, T) + 'static,
) -> NodeIdx {
    let row = look::wrap_row(w, parent);
    let k = kept.clone();
    look::button(w, row, &format!("Save {what}"), move |w| match k.parse(w) {
        Ok(v) => save(w, v),
        Err(why) => w.set(status, Arc::from(why)),
    });
    let k = kept.clone();
    look::button(w, row, &format!("Cancel {what} changes"), move |w| {
        k.cancel(w);
        w.set(status, Arc::from("Draft discarded."));
    });
    let k = kept.clone();
    look::value_label(
        w,
        row,
        LayoutStyle::default(),
        look::BODY,
        INK,
        &format!("State of {what}"),
        move |w| {
            Arc::from(if k.changed(w) {
                "Changed: not saved yet"
            } else {
                "Saved"
            })
        },
    );
    row
}
