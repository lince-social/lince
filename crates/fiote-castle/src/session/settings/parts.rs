//! The parts the settings pages are made of (Fiote.md "Parts" and "Look"): a page that scrolls,
//! a section (a 16 px title, no box), a setting line (a 112 px caption column, the value beside
//! it, or under it when the page is narrow), a row (one button at most), a switch, a picker, a
//! download row and an empty state. Secondary ink is Ink mixed into the Surface; edges only on
//! fields, popovers and the main button; the accent marks the chosen row, focus and the main
//! button.
use crate::session::{PREFIX, Panel, Status, WATCH, Watch};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics},
    runs::RunState,
    style::{Align, LayoutStyle, Sizing, Visual},
    text::keys::keysym,
    vocab::{ItemId, Mods, PopupSide, layer},
    world::{Builder, World},
};
use lince_controls::{
    look,
    popup::{self, PopupDef},
    theme::Token,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// Secondary ink: the frame's, Ink mixed into the Castle's ground.
pub(in crate::session) const SECONDARY: u32 = crate::session::SECONDARY;
/// A hairline: the Castle's ground moved a little toward Ink.
pub(in crate::session) const HAIRLINE: u32 = look::mixed(Token::SandBackground, Token::Ink, 3);
/// The caption column of a setting line.
const CAPTION: f32 = 112.;
/// A value narrower than this goes under its caption (a page under about 420 px).
const VALUE_MIN: f32 = 260.;
/// A section title.
const SECTION: f32 = 16.;

/// A field's edge: a hairline, the control roundness.
const FIELD: Visual = Visual {
    fill: 0,
    border: look::EDGE,
    border_colour: HAIRLINE,
    radius: look::RADIUS,
    shadow: None,
};

pub(in crate::session) type Reply = Result<Arc<Status>, Arc<str>>;

pub(in crate::session) fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

pub(in crate::session) fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// An RFC 3339 time as the hour and minute here, or nothing.
pub(in crate::session) fn clock(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Sends one Fiote request of this panel's item and hands its answer to `done`. It never
/// replaces what the dashboard shows: the caller keeps what it needs.
pub(in crate::session) fn ask(
    p: &Panel,
    w: &mut World,
    name: &str,
    fields: Value,
    done: impl FnOnce(&mut World, Reply) + 'static,
) {
    let request = if fields.is_null() {
        Value::String(name.into())
    } else {
        json!({ (name): fields })
    };
    let spec = format!("{PREFIX}{request}");
    if spec.len() > 524_288 {
        done(w, Err("This Fiote request exceeds 512 KiB".into()));
        return;
    }
    let id = w.run(Some(p.item), None, &spec);
    w.on_run_end(id, move |w, state| {
        w.forget_run(id);
        let reply = match state {
            RunState::Done(Some(reply)) => reply
                .get::<Arc<Status>>()
                .cloned()
                .ok_or_else(|| Arc::from("The Fiote sent no answer")),
            RunState::Failed(e) => Err(e.clone()),
            _ => Err(Arc::from("Fiote request stopped")),
        };
        done(w, reply);
    });
}

/// Observes one Fiote while the calling scope lives: every new status goes to `on`. `full`
/// asks for everything its settings page shows; otherwise the dashboard of every Fiote.
pub(in crate::session) fn watch(
    p: &Panel,
    w: &mut World,
    record: &str,
    full: bool,
    on: impl Fn(&mut World, Reply) + 'static,
) {
    let query = Watch {
        record: record.into(),
        thread: String::new(),
        full,
    };
    let Ok(query) = serde_json::to_string(&query) else {
        return;
    };
    let id = w.run(Some(p.item), None, &format!("{WATCH}{query}"));
    w.effect(move |w| {
        let state = w.run_state(id);
        w.untrack(|w| match state {
            Some(RunState::Running(progress)) => {
                if let Some(status) = progress
                    .partial
                    .as_ref()
                    .and_then(|r| r.get::<Arc<Status>>())
                {
                    on(w, Ok(status.clone()));
                }
            }
            Some(RunState::Failed(e)) => on(w, Err(e)),
            _ => (),
        });
    });
    w.on_cleanup(move |w| w.forget_run(id));
}

/// Marks `n` as a control that changes accounts, keys, settings, recipients, permissions,
/// private answers, tokens or microphones.
pub(in crate::session) fn guard(w: &mut World, n: NodeIdx) -> NodeIdx {
    w.part_key(n, "geist-authority");
    n
}

/// The page body: scrolls, 16 px around, 24 between sections.
pub(in crate::session) fn scroll(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(16.)
            .gap(24.)
            .align(Align::Stretch, Align::Start)
            .scroll_y()
            .clip(),
        Visual::NONE,
    )
}

/// A page title, 20 px.
pub(in crate::session) fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::heading(w, parent, s)
}

/// A section: a 16 px title and what follows it, no box.
pub(in crate::session) fn section(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let body = look::column(w, parent, 8.);
    w.semantics(
        body,
        Semantics {
            role: Role::Group,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    if !name.is_empty() {
        look::label(w, body, SECTION, look::INK, name);
    }
    body
}

/// A section that starts closed: its title opens it, and `build` fills it while it is open.
pub(in crate::session) fn closed(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    closed_named(w, parent, name, name, build)
}

/// [`closed`] whose title reads `shown` and whose accessible name is `name`, which contains
/// `shown`: a page's own "Advanced" stays apart from the Advanced section of Settings.
pub(in crate::session) fn closed_named(
    w: &mut World,
    parent: NodeIdx,
    shown: &str,
    name: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    let outer = look::column(w, parent, 8.);
    let open = w.signal(false);
    let shown: Arc<str> = shown.into();
    let head = w.bound_label(
        outer,
        look::button_layout(),
        look::text(SECTION, look::INK),
        move |w| format!("{shown} {}", if w.get(open) { "▾" } else { "›" }).into(),
    );
    let rest = Visual {
        radius: look::RADIUS,
        ..Visual::NONE
    };
    look::hover_visual(
        w,
        head,
        rest,
        Visual {
            fill: look::HOVER_TINT,
            ..rest
        },
    );
    look::make_button(w, head, Some(name.into()), move |w| {
        let now = !w.peek(open).unwrap_or_default();
        w.set(open, now);
    });
    let body = look::column(w, outer, 8.);
    let label: Arc<str> = name.into();
    w.effect(move |w| {
        let shown = w.get(open);
        w.untrack(|w| {
            w.semantics(
                head,
                Semantics {
                    role: Role::Button,
                    name: Some(label.clone()),
                    expanded: Some(shown),
                    ..Default::default()
                },
            );
            if shown {
                build(w, body);
            }
        });
    });
    body
}

/// A setting line: the caption in a 112 px column and the value beside it; on a narrow page
/// the value goes under its caption. Returns the value's column.
pub(in crate::session) fn line(w: &mut World, parent: NodeIdx, caption: &str) -> NodeIdx {
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(16., 4.)
            .align(Align::Start, Align::Start),
        Visual::NONE,
    );
    let cap = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fixed(CAPTION))
            .min_h(look::BUTTON_MIN_H)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    look::label(w, cap, look::BODY, SECONDARY, caption);
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .min_w(VALUE_MIN)
            .gap(4.)
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    )
}

/// Secondary text, 13 px.
pub(in crate::session) fn note(w: &mut World, parent: NodeIdx, s: &str) {
    if !s.is_empty() {
        look::paragraph(w, parent, look::SMALL, SECONDARY, s);
    }
}

/// Body text, 14 px.
pub(in crate::session) fn words(w: &mut World, parent: NodeIdx, s: &str) {
    if !s.is_empty() {
        look::paragraph(w, parent, look::BODY, look::INK, s);
    }
}

/// A line kept current, announced politely, named `name`.
pub(in crate::session) fn status(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    note: Signal<Arc<str>>,
) -> NodeIdx {
    look::status(w, parent, name, move |w| w.get(note))
}

/// What the last save said about these fields, beside them: when it applies ("Saved. Applies
/// from the next reply."). Empty until a save says so.
pub(in crate::session) fn beside(
    p: &Panel,
    w: &mut World,
    parent: NodeIdx,
    names: &'static [&'static str],
) {
    let said = p.settings.beside;
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::SMALL, SECONDARY),
        move |w| {
            let all = w.get(said);
            names
                .iter()
                .find_map(|name| all.get(name).cloned())
                .unwrap_or_else(|| "".into())
        },
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
}

/// Keeps what a save said about `field`, for [`beside`].
pub(in crate::session) fn tell(p: &Panel, w: &mut World, field: &'static str, said: &str) {
    let mut all = (*w.peek(p.settings.beside).unwrap_or_default()).clone();
    all.insert(field, said.into());
    w.set(p.settings.beside, Arc::new(all));
}

/// A row of buttons.
pub(in crate::session) fn buttons(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(8., 6.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

/// A secondary button: no edge until the pointer is over it.
pub(in crate::session) fn action(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.label(
        parent,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        label,
    );
    let rest = Visual {
        radius: look::RADIUS,
        ..Visual::NONE
    };
    w.set_visual(n, rest);
    look::hover_visual(
        w,
        n,
        rest,
        Visual {
            fill: look::HOVER_TINT,
            ..rest
        },
    );
    look::make_button(w, n, Some(label.into()), f);
    n
}

/// The way back to `to`: "← To", named "Back to to".
pub(in crate::session) fn back(
    w: &mut World,
    parent: NodeIdx,
    to: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = action(w, parent, &format!("← {to}"), f);
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: Some(format!("Back to {}", to.to_lowercase()).into()),
            ..Default::default()
        },
    );
    // A page opened from a row or a button that went with its list: the keyboard goes to the
    // way back.
    let item = w.rows.item[n as usize];
    if w.focus.is_none() && w.stage_focus == Some(item) {
        w.set_focus(Some(n));
    }
    n
}

/// The page's main button: the accent edge.
pub(in crate::session) fn primary(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    look::button(w, parent, label, f)
}

/// A button pressed twice: the first press asks "Confirm …", the second acts.
pub(in crate::session) fn confirm(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let armed = w.signal(false);
    let shown: Arc<str> = label.into();
    let n = w.bound_label(
        parent,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        move |w| {
            if w.get(armed) {
                format!("Confirm {shown}").into()
            } else {
                shown.clone()
            }
        },
    );
    let rest = Visual {
        radius: look::RADIUS,
        ..Visual::NONE
    };
    w.set_visual(n, rest);
    look::hover_visual(
        w,
        n,
        rest,
        Visual {
            fill: look::HOVER_TINT,
            ..rest
        },
    );
    look::make_button(w, n, None, move |w| {
        if w.peek(armed).unwrap_or_default() {
            w.set(armed, false);
            f(w);
        } else {
            w.set(armed, true);
        }
    });
    n
}

/// A switch named `name`: "On" or "Off", announced as a check box.
pub(in crate::session) fn switch(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    on: impl FnMut(&mut World) -> bool + 'static,
    flip: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.)
            .min_h(look::BUTTON_MIN_H)
            .pad_xy(4., 0.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let track = w.node(
        b,
        NodeKind::Box,
        LayoutStyle::row().fixed(34., 20.).pad(3.),
        Visual::NONE,
    );
    w.node(
        track,
        NodeKind::Box,
        LayoutStyle::default().fixed(14., 14.),
        Visual {
            fill: look::SURFACE,
            radius: 7.,
            ..Visual::NONE
        },
    );
    let on = w.memo(on);
    w.bound_label(
        b,
        LayoutStyle::default(),
        look::text(look::BODY, look::INK),
        move |w| Arc::from(if w.read(on) { "On" } else { "Off" }),
    );
    look::make_button(w, b, Some(name.into()), flip);
    let name: Arc<str> = name.into();
    w.effect(move |w| {
        let checked = w.read(on);
        w.untrack(|w| {
            w.set_layout(
                track,
                LayoutStyle::row().fixed(34., 20.).pad(3.).align(
                    if checked { Align::End } else { Align::Start },
                    Align::Centre,
                ),
            );
            w.set_visual(
                track,
                Visual {
                    fill: if checked { look::ACCENT } else { HAIRLINE },
                    radius: 10.,
                    ..Visual::NONE
                },
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::CheckBox,
                    name: Some(name.clone()),
                    checked: Some(checked),
                    ..Default::default()
                },
            );
        });
    });
    b
}

/// A one-line field the width of its parent, with a hairline edge.
pub(in crate::session) fn field(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    initial: &str,
    max: usize,
) -> NodeIdx {
    let f = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        name,
        initial,
        max,
    );
    w.set_visual(f, FIELD);
    f
}

/// A field whose text is never shown, read aloud or kept.
pub(in crate::session) fn secret(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let f = field(w, parent, name, "", 8192);
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.secret = true;
    }
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            secret: true,
            ..Default::default()
        },
    );
    f
}

/// An empty state: one sentence; the caller adds its one button to what this returns.
pub(in crate::session) fn empty(w: &mut World, parent: NodeIdx, sentence: &str) -> NodeIdx {
    let body = look::column(w, parent, 8.);
    look::paragraph(w, body, look::BODY, SECONDARY, sentence);
    buttons(w, body)
}

/// What a row shows.
#[derive(Default)]
pub(in crate::session) struct Row {
    pub title: String,
    pub detail: String,
    pub state: String,
    /// The face to show: an id, and whether it is a Fiote's. Its initials and tint come from
    /// the id and the title.
    pub face: Option<(String, bool)>,
    pub indent: f32,
    pub selected: bool,
}

/// A row: a face, a title over a secondary line, its state, and at most one button, which the
/// caller puts in the returned slot. With `open`, a press anywhere else on it opens it.
pub(in crate::session) fn row(
    w: &mut World,
    parent: NodeIdx,
    r: &Row,
    open: Option<Rc<dyn Fn(&mut World)>>,
) -> NodeIdx {
    let height = if r.detail.is_empty() { 32. } else { 44. };
    let n = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [8. + r.indent, 4., 8., 4.],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .min_h(height)
                .gap(8.)
                .align(Align::Start, Align::Centre)
        },
        Visual {
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
    if r.selected {
        w.node(
            n,
            NodeKind::Box,
            LayoutStyle::default()
                .w(Sizing::Fixed(3.))
                .h(Sizing::Fixed(height - 12.)),
            Visual {
                fill: look::ACCENT,
                radius: 1.5,
                ..Visual::NONE
            },
        );
    }
    if let Some((id, fiote)) = &r.face {
        crate::session::faces::face(
            w,
            n,
            id,
            &r.title,
            "",
            0,
            *fiote,
            if r.detail.is_empty() { 24. } else { 32. },
        );
    }
    let texts = w.node(
        n,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.),
        Visual::NONE,
    );
    w.label(
        texts,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        &r.title,
    );
    if !r.detail.is_empty() {
        w.label(
            texts,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::SMALL, SECONDARY),
            &r.detail,
        );
    }
    if !r.state.is_empty() {
        w.label(
            n,
            LayoutStyle::default(),
            look::text(look::SMALL, SECONDARY),
            &r.state,
        );
    }
    if let Some(open) = open {
        let rest = Visual {
            radius: look::RADIUS,
            ..Visual::NONE
        };
        look::hover_visual(
            w,
            n,
            rest,
            Visual {
                fill: look::HOVER_TINT,
                ..rest
            },
        );
        look::make_button(w, n, Some(r.title.as_str().into()), move |w| open(w));
        if r.selected {
            w.semantics(
                n,
                Semantics {
                    role: Role::Button,
                    name: Some(r.title.as_str().into()),
                    selected: Some(true),
                    ..Default::default()
                },
            );
        }
    }
    n
}

/// The rows of one list as one keyboard stop, like the sidebar's threads: Tab reaches the row
/// that last had the keyboard, else the first; Up and Down move between the rows, Home and End
/// to the first and the last. A row built again (its list changed) keeps the keyboard it had,
/// and the row a page was opened from takes it back when the list is shown again.
pub(in crate::session) fn list_keys(p: &Rc<Panel>, w: &mut World, rows: Vec<(String, NodeIdx)>) {
    if rows.is_empty() {
        return;
    }
    let rows: Rc<[(String, NodeIdx)]> = Rc::from(rows);
    let stop = {
        let last = p.settings.stop.borrow();
        rows.iter().position(|(key, _)| *key == *last).unwrap_or(0)
    };
    for (i, (key, n)) in rows.iter().enumerate() {
        let (panel, all) = (p.clone(), rows.clone());
        let handlers = w.rows.handlers.entry(*n).or_default();
        handlers.focusable = i == stop;
        handlers.key_mods = Some(Rc::new(
            move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, _: bool| {
                if !crate::session::bare(mods) {
                    return false;
                }
                let last = all.len() - 1;
                let to = match ks {
                    keysym::DOWN => (i + 1).min(last),
                    keysym::UP => i.saturating_sub(1),
                    keysym::HOME => 0,
                    keysym::END => last,
                    _ => return false,
                };
                take(&panel, w, &all, to);
                true
            },
        ));
        let (panel, key, n) = (p.clone(), key.clone(), *n);
        w.on_cleanup(move |w| {
            if w.focus.map(|f| f.1) == Some(n) {
                panel.settings.want.replace(Some(key.clone()));
            }
        });
    }
    let want = p.settings.want.borrow().clone();
    if let Some(to) = want.and_then(|key| rows.iter().position(|(k, _)| *k == key)) {
        p.settings.want.take();
        take(p, w, &rows, to);
    }
}

/// Row `to` of a list becomes its keyboard stop and takes the keyboard.
fn take(p: &Panel, w: &mut World, rows: &[(String, NodeIdx)], to: usize) {
    for (i, (_, n)) in rows.iter().enumerate() {
        w.rows.handlers.entry(*n).or_default().focusable = i == to;
    }
    p.settings.stop.replace(rows[to].0.clone());
    w.set_focus(Some(rows[to].1));
}

/// Control `n` takes the keyboard when it is the one a page going back wants (`key`).
pub(in crate::session) fn wanted(p: &Panel, w: &mut World, key: &str, n: NodeIdx) {
    if p.settings.want.borrow().as_deref() == Some(key) {
        p.settings.want.take();
        w.set_focus(Some(n));
    }
}

/// One choice of a picker.
#[derive(Clone, PartialEq, Default)]
pub(in crate::session) struct Choice {
    pub key: String,
    pub name: String,
    pub detail: String,
    pub current: bool,
}

pub(in crate::session) type Choices = Rc<dyn Fn(&mut World) -> Vec<Choice>>;
pub(in crate::session) type Chosen = Rc<dyn Fn(&mut World, &Choice)>;

/// A picker: shows the current choice; pressing it opens a popover with a search field and the
/// choices, the current one marked. Arrows move, Enter chooses, Escape closes and gives the
/// keyboard back.
pub(in crate::session) fn picker(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    shown: impl FnMut(&mut World) -> Arc<str> + 'static,
    choices: Choices,
    chosen: Chosen,
) -> NodeIdx {
    let toggle = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [10., 5., 10., 5.],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .min_h(look::BUTTON_MIN_H)
                .gap(8.)
                .align(Align::Start, Align::Centre)
        },
        FIELD,
    );
    w.bound_label(
        toggle,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        shown,
    );
    w.label(
        toggle,
        LayoutStyle::default(),
        look::text(look::BODY, look::ACCENT),
        "▾",
    );
    let open: Rc<Cell<Option<ItemId>>> = Rc::default();
    let title: Arc<str> = name.into();
    let slot = open.clone();
    look::make_button(w, toggle, Some(name.into()), move |w| {
        if let Some(id) = slot.take() {
            popup::close(w, id);
            return;
        }
        let all = choices(w);
        let width = w.rows.lbox[toggle as usize].w.max(280.);
        let height = all.len().clamp(1, 8) as f32 * 46. + 56.;
        let (list, pick) = (choices.clone(), chosen.clone());
        let name = title.clone();
        let build: Builder = Rc::new(move |w: &mut World, item, root| {
            menu(w, item, root, toggle, &name, list.clone(), pick.clone())
        });
        let closed = slot.clone();
        let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
            closed.set(None);
            expanded(w, toggle, false);
        });
        let id = popup::open(
            w,
            toggle,
            PopupDef {
                title: format!("{title} choices"),
                size: [width, height],
                side: PopupSide::Below,
                layer: layer::MENU,
            },
            build,
            Some(on_close),
        );
        slot.set(id);
        expanded(w, toggle, id.is_some());
    });
    w.semantics(
        toggle,
        Semantics {
            role: Role::ComboBox,
            name: Some(name.into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
    toggle
}

fn expanded(w: &mut World, toggle: NodeIdx, open: bool) {
    if let Some(sem) = w.rows.semantics.get_mut(&toggle) {
        sem.expanded = Some(open);
        w.sem_dirty.insert(toggle);
    }
}

fn menu(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    toggle: NodeIdx,
    name: &str,
    choices: Choices,
    chosen: Chosen,
) {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(4.)
            .gap(4.)
            .align(Align::Stretch, Align::Start),
        look::floating_visual(),
    );
    look::block_input(w, frame);
    let search = field(w, frame, &format!("Search {name}"), "", 256);
    let list = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(2.)
            .align(Align::Stretch, Align::Start)
            .scroll_y(),
        Visual::NONE,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(format!("{name} choices").into()),
            ..Default::default()
        },
    );
    let rows: Rc<RefCell<Vec<(NodeIdx, Choice)>>> = Rc::default();
    let pick = {
        let chosen = chosen.clone();
        Rc::new(move |w: &mut World, choice: &Choice| {
            popup::close(w, item);
            w.set_focus(Some(toggle));
            chosen(w, choice);
        })
    };
    let shown = rows.clone();
    let choose = pick.clone();
    w.effect(move |w| {
        let query = w
            .field_value(search)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default();
        w.untrack(|w| {
            let all = choices(w);
            let mut made = Vec::new();
            for choice in all.into_iter().filter(|c| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.detail.to_lowercase().contains(&query)
                    || c.key.to_lowercase().contains(&query)
            }) {
                let n = w.node(
                    list,
                    NodeKind::Box,
                    LayoutStyle {
                        padding: [8., 4., 8., 4.],
                        ..LayoutStyle::row()
                            .w(Sizing::Fill(1.))
                            .min_h(if choice.detail.is_empty() { 32. } else { 44. })
                            .gap(8.)
                            .align(Align::Start, Align::Centre)
                    },
                    Visual::NONE,
                );
                w.node(
                    n,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fixed(3.))
                        .h(Sizing::Fixed(20.)),
                    Visual {
                        fill: if choice.current { look::ACCENT } else { 0 },
                        radius: 1.5,
                        ..Visual::NONE
                    },
                );
                let texts = w.node(
                    n,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.),
                    Visual::NONE,
                );
                w.label(
                    texts,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::BODY, look::INK),
                    &choice.name,
                );
                if !choice.detail.is_empty() {
                    w.label(
                        texts,
                        LayoutStyle::default().w(Sizing::Fill(1.)),
                        look::text(look::SMALL, SECONDARY),
                        &choice.detail,
                    );
                }
                let rest = Visual {
                    radius: look::RADIUS,
                    ..Visual::NONE
                };
                look::hover_visual(
                    w,
                    n,
                    rest,
                    Visual {
                        fill: look::HOVER_TINT,
                        ..rest
                    },
                );
                let c = choice.clone();
                let act = choose.clone();
                look::make_button(w, n, Some(choice.name.as_str().into()), move |w| act(w, &c));
                w.semantics(
                    n,
                    Semantics {
                        role: Role::ListItem,
                        name: Some(choice.name.as_str().into()),
                        selected: Some(choice.current),
                        ..Default::default()
                    },
                );
                made.push((n, choice));
            }
            if made.is_empty() {
                look::label(w, list, look::BODY, SECONDARY, "Nothing matches");
            }
            let count = made.len();
            for (i, (n, _)) in made.iter().enumerate() {
                let rows = shown.clone();
                look::on_key(w, *n, move |w, _, ks, _| {
                    let target = match ks {
                        keysym::DOWN if i + 1 < count => i + 1,
                        keysym::UP if i > 0 => i - 1,
                        keysym::UP => return focus_search(w, search),
                        _ => return false,
                    };
                    if let Some((n, _)) = rows.borrow().get(target) {
                        w.set_focus(Some(*n));
                    }
                    true
                });
            }
            shown.replace(made);
        });
    });
    let first = rows.clone();
    let choose = pick.clone();
    look::on_submit(w, search, move |w| {
        let choice = first.borrow().first().map(|(_, c)| c.clone());
        if let Some(choice) = choice {
            choose(w, &choice);
        }
    });
    let first = rows.clone();
    look::on_key(w, search, move |w, _, ks, _| {
        if ks != keysym::DOWN {
            return false;
        }
        if let Some((n, _)) = first.borrow().first() {
            w.set_focus(Some(*n));
        }
        true
    });
    popup::escape_closes(
        w,
        frame,
        Rc::new(move |w: &mut World| {
            popup::close(w, item);
            w.set_focus(Some(toggle));
        }),
    );
    w.set_focus(Some(search));
}

fn focus_search(w: &mut World, search: NodeIdx) -> bool {
    w.set_focus(Some(search));
    true
}

/// What a model's download row offers now.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::session) enum Step {
    Download,
    Cancel,
    Check,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::Download => "Download",
            Step::Cancel => "Cancel",
            Step::Check => "Check",
        }
    }
}

/// A local model's row: its name, its size and state, one of Download, Cancel or Check, and
/// Import. `state` says the words and the step; `act` takes the step. Each button is named with
/// the model ("Download English voice").
pub(in crate::session) fn download(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    state: impl FnMut(&mut World) -> (Arc<str>, Step) + 'static,
    act: impl Fn(&mut World, Step) + 'static,
    import: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(8., 4.)
            .min_h(44.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let texts = w.node(
        n,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .min_w(160.)
            .gap(2.),
        Visual::NONE,
    );
    w.label(
        texts,
        LayoutStyle::default(),
        look::text(look::BODY, look::INK),
        name,
    );
    let now = w.memo(state);
    let words = w.bound_label(
        texts,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::SMALL, SECONDARY),
        move |w| w.read(now).0,
    );
    w.semantics(
        words,
        Semantics {
            role: Role::Label,
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let b = w.bound_label(
        n,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        move |w| w.read(now).1.label().into(),
    );
    w.set_visual(b, look::button_visual());
    look::make_button(w, b, None, move |w| {
        let step = w.untrack(|w| w.read(now)).1;
        act(w, step);
    });
    let model: Arc<str> = name.into();
    w.effect(move |w| {
        let step = w.read(now).1;
        w.untrack(|w| {
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("{} {model}", step.label()).into()),
                    ..Default::default()
                },
            )
        });
    });
    guard(w, b);
    let i = action(w, n, "Import", move |w| import(w));
    w.semantics(
        i,
        Semantics {
            role: Role::Button,
            name: Some(format!("Import {name}").into()),
            ..Default::default()
        },
    );
    guard(w, i);
    n
}
