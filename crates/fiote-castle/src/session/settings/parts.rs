use crate::session::{PREFIX, Panel, Status, WATCH, Watch};
use lince_content::{
    reactive::{Memo, RtExt, Signal},
    rows::{NIL, NodeIdx, NodeKind, Role, Semantics, dirty},
    runs::RunState,
    style::{Align, Dir, LayoutStyle, Sizing, TextStyle, Visual},
    text::keys::keysym,
    vocab::{ItemId, Mods, PopupSide, layer},
    world::{Builder, World},
};
use lince_controls::{
    dropdown, look,
    popup::{self, PopupDef},
    theme::Token,
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub(in crate::session) const SECONDARY: u32 = crate::session::SECONDARY;
pub(in crate::session) const PLACEHOLDER: u32 = look::mixed(Token::SandBackground, Token::Ink, 10);
pub(in crate::session) const HAIRLINE: u32 = look::mixed(Token::SandBackground, Token::Ink, 3);
pub(in crate::session) const EDGE: u32 = look::CONTROL_EDGE;
const HOVER: u32 = look::HOVER;
const TRACK_OFF: u32 = look::mixed(Token::SandBackground, Token::Ink, 9);
const TRACK_ON: u32 = look::mixed(Token::SandBackground, Token::Ink, 13);
const CAPTION: f32 = 112.;
const CAPTION_GAP: f32 = 8.;
pub(in crate::session) const FIELD_PAD: f32 = 10.;
pub(in crate::session) const FIELD_PAD_Y: f32 = 6.;
pub(in crate::session) const VALUE_H: f32 = 34.;
const TEXT_TOP: f32 = 8.;
const NARROW: f32 = 420.;
const SECTION: f32 = 16.;
const INSET: f32 = 8.;
const STATE_GAP: f32 = 16.;

thread_local! {
    static BORN_AFTER: RefCell<std::collections::HashMap<NodeIdx, NodeIdx>> =
        RefCell::default();
}

const FIELD: Visual = look::CONTROL;

const REST: Visual = Visual {
    fill: 0,
    border: 0.,
    border_colour: 0,
    radius: look::RADIUS,
    shadow: None,
};

const HOVERED: Visual = Visual {
    fill: HOVER,
    ..REST
};

fn popover_visual() -> Visual {
    Visual {
        fill: look::SURFACE,
        border: look::LINE,
        border_colour: EDGE,
        radius: look::RADIUS,
        shadow: None,
    }
}

pub(in crate::session) type Reply = Result<Arc<Status>, Arc<str>>;

pub(in crate::session) fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

pub(in crate::session) fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub(in crate::session) fn clock(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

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
    let (generation, at) = (p.generation, w.peek(p.generation));
    w.on_run_end(id, move |w, state| {
        w.forget_run(id);
        if at != w.peek(generation) {
            return;
        }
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
            Some(RunState::Done(Some(reply)))
                if reply.get::<crate::session::MissingTarget>().is_some() =>
            {
                on(w, Err(crate::session::MISSING_FIOTE.into()));
            }
            Some(RunState::Failed(e)) => on(w, Err(e)),
            _ => (),
        });
    });
    w.on_cleanup(move |w| w.forget_run(id));
}

pub(in crate::session) fn guard(w: &mut World, n: NodeIdx) -> NodeIdx {
    w.part_key(n, "geist-authority");
    n
}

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
            .scroll_y(),
        Visual::NONE,
    )
}

pub(in crate::session) fn title(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    look::heading(w, parent, s)
}

pub(in crate::session) fn head(w: &mut World, parent: NodeIdx) -> NodeIdx {
    look::column(w, parent, 8.)
}

pub(in crate::session) fn title_line(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    let line = look::row(w, parent, 8.);
    let font = w.theme_of(w.rows.item[parent as usize]).font();
    let high = (look::TITLE * font * look::LINE_HEIGHT).ceil();
    w.set_layout(
        line,
        LayoutStyle {
            max: [f32::INFINITY, high],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .gap(8.)
                .align(Align::Start, Align::Centre)
        },
    );
    let name = title(w, line, s);
    w.set_layout(name, LayoutStyle::default().w(Sizing::Fill(1.)));
    line
}

pub(in crate::session) fn only_when(
    w: &mut World,
    n: NodeIdx,
    mut shown: impl FnMut(&mut World) -> bool + 'static,
) {
    let parent = w.rows.parent[n as usize];
    let first = w.rows.prev[n as usize];
    BORN_AFTER.with(|b| b.borrow_mut().insert(n, first));
    w.on_cleanup(move |_| {
        BORN_AFTER.with(|b| b.borrow_mut().remove(&n));
    });
    w.effect(move |w| {
        let show = shown(w);
        w.untrack(|w| {
            if !w.rows.is_live(n) || !w.rows.is_live(parent) {
                return;
            }
            let inside = w.rows.parent[n as usize] == parent;
            if show == inside {
                return;
            }
            if show {
                let mut after = first;
                while after != NIL && w.rows.parent[after as usize] != parent {
                    after = BORN_AFTER
                        .with(|b| b.borrow().get(&after).copied())
                        .unwrap_or(NIL);
                }
                let before = if after == NIL {
                    w.rows.first[parent as usize]
                } else {
                    w.rows.next[after as usize]
                };
                w.rows.insert_before(parent, n, before);
            } else {
                w.rows.detach(n);
            }
            w.rows.mark(n, dirty::PLACE);
            w.rows.mark(parent, dirty::STRUCT | dirty::MEASURE);
            if w.owners.contains_key(&n) {
                w.moved_owners.insert(n);
            }
            w.sem_dirty.insert(parent);
            w.sem_dirty.insert(n);
            let b = w.rows.content_boundary(parent);
            w.paint_dirty.insert(b);
            let item = w.rows.item[parent as usize];
            w.layout_dirty.insert(item);
            w.hit_dirty.insert(item);
        });
    });
}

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
        look::section_heading(w, body, name);
    }
    body
}

pub(in crate::session) fn closed(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    closed_named(w, parent, name, name, build)
}

pub(in crate::session) fn closed_named(
    w: &mut World,
    parent: NodeIdx,
    shown: &str,
    name: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    closed_with(w, parent, shown, name, |_| "".into(), build)
}

pub(in crate::session) fn closed_row(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    closed_as(w, parent, name, name, true, |_| "".into(), build)
}

pub(in crate::session) fn closed_with(
    w: &mut World,
    parent: NodeIdx,
    shown: &str,
    name: &str,
    answer: impl FnMut(&mut World) -> Arc<str> + 'static,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    closed_as(w, parent, shown, name, false, answer, build)
}

fn closed_as(
    w: &mut World,
    parent: NodeIdx,
    shown: &str,
    name: &str,
    as_row: bool,
    mut answer: impl FnMut(&mut World) -> Arc<str> + 'static,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    let (size, pull, high) = if as_row {
        (look::BODY, 0., look::BUTTON_MIN_H)
    } else {
        (SECTION, -4., 0.)
    };
    let outer = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [0., pull, 0., pull],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .align(Align::Stretch, Align::Start)
        },
        Visual::NONE,
    );
    let open = w.signal(false);
    let flush = inset(w, outer);
    let head = w.node(
        flush,
        NodeKind::Box,
        LayoutStyle::row()
            .pad_xy(INSET, 4.)
            .min_h(high)
            .gap(8.)
            .align(Align::Start, Align::Centre),
        REST,
    );
    lince_controls::icon::disclosure(w, head, open, SECONDARY);
    w.label(
        head,
        LayoutStyle::default(),
        look::text(size, look::INK),
        shown,
    );
    live_words(w, head, look::SMALL, SECONDARY, move |w| {
        if w.get(open) { "".into() } else { answer(w) }
    });
    look::hover_visual(w, head, REST, HOVERED);
    look::make_button(w, head, Some(name.into()), move |w| {
        let now = !w.peek(open).unwrap_or_default();
        w.set(open, now);
    });
    let body = look::column(w, outer, 8.);
    let label: Arc<str> = name.into();
    w.effect(move |w| {
        let shown = w.get(open);
        w.untrack(|w| {
            w.set_layout(
                body,
                LayoutStyle {
                    padding: [0., if shown { 8. } else { 0. }, 0., 0.],
                    ..LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .gap(8.)
                        .align(Align::Stretch, Align::Start)
                },
            );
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

pub(in crate::session) fn line(w: &mut World, parent: NodeIdx, caption: &str) -> NodeIdx {
    let item = w.rows.item[parent as usize];
    let narrow = w.item_size(item)[0] < NARROW;
    let row = w.node(
        parent,
        NodeKind::Box,
        if narrow {
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .gap(4.)
                .align(Align::Stretch, Align::Start)
        } else {
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .gap(CAPTION_GAP)
                .align(Align::Start, Align::Start)
        },
        Visual::NONE,
    );
    let cap = w.node(
        row,
        NodeKind::Box,
        LayoutStyle {
            padding: [0., if narrow { 0. } else { TEXT_TOP }, 0., 0.],
            ..LayoutStyle::default().w(if narrow {
                Sizing::Fill(1.)
            } else {
                Sizing::Fixed(CAPTION - CAPTION_GAP)
            })
        },
        Visual::NONE,
    );
    look::paragraph(w, cap, look::BODY, SECONDARY, caption);
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .gap(4.)
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    )
}

pub(in crate::session) fn readable(w: &mut World, n: NodeIdx, s: &str) -> NodeIdx {
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

pub(in crate::session) fn live_words(
    w: &mut World,
    parent: NodeIdx,
    size: f32,
    colour: u32,
    words: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let now = w.memo(words);
    let n = w.bound_label(
        parent,
        LayoutStyle::default(),
        look::text(size, colour),
        move |w| w.read(now),
    );
    w.effect(move |w| {
        let said = w.read(now);
        w.untrack(|w| {
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: (!said.is_empty()).then_some(said),
                    ..Default::default()
                },
            );
        });
    });
    n
}

pub(in crate::session) fn typed(w: &mut World, search: NodeIdx) -> Memo<String> {
    w.memo(move |w| {
        w.field_value(search)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default()
    })
}

pub(in crate::session) fn note(w: &mut World, parent: NodeIdx, s: &str) {
    if !s.is_empty() {
        look::paragraph(w, parent, look::SMALL, SECONDARY, s);
    }
}

pub(in crate::session) fn words(w: &mut World, parent: NodeIdx, s: &str) {
    if !s.is_empty() {
        look::paragraph(w, parent, look::BODY, look::INK, s);
    }
}

pub(in crate::session) fn folder_path(
    w: &mut World,
    parent: NodeIdx,
    path: &str,
    style: TextStyle,
) {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap().w(Sizing::Fill(1.)).clip(),
        Visual::NONE,
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some(path.into()),
            ..Default::default()
        },
    );
    for mut part in path.split_inclusive(['/', '\\']) {
        while !part.is_empty() {
            let end = part.char_indices().nth(10).map_or(part.len(), |(i, _)| i);
            let trimmed = part[..end].trim_end().len();
            let (chunk, rest) = part.split_at(if trimmed == 0 { end } else { trimmed });
            w.label(line, LayoutStyle::default(), style, chunk);
            part = rest;
        }
    }
}

pub(in crate::session) fn status(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    note: Signal<Arc<str>>,
) -> NodeIdx {
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::SMALL, SECONDARY),
        move |w| w.get(note),
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    only_when(w, n, move |w| !w.get(note).is_empty());
    n
}

pub(in crate::session) fn beside(
    p: &Panel,
    w: &mut World,
    parent: NodeIdx,
    names: &'static [&'static str],
) {
    let said = p.settings.beside;
    let now = w.memo(move |w| {
        let all = w.get(said);
        names
            .iter()
            .find_map(|name| all.get(name).cloned())
            .unwrap_or_else(|| "".into())
    });
    let n = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::SMALL, SECONDARY),
        move |w| w.read(now),
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    only_when(w, n, move |w| !w.read(now).is_empty());
}

pub(in crate::session) fn tell(p: &Panel, w: &mut World, field: &'static str, said: &str) {
    let mut all = (*w.peek(p.settings.beside).unwrap_or_default()).clone();
    all.insert(field, said.into());
    w.set(p.settings.beside, Arc::new(all));
}

fn inset(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [-INSET, 0., 0., 0.],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    )
}

pub(in crate::session) fn buttons(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [-INSET, 0., 0., 0.],
            ..LayoutStyle::wrap()
                .w(Sizing::Fill(1.))
                .gaps(4., 6.)
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    )
}

pub(in crate::session) fn last_buttons(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let row = buttons(w, parent);
    let below = drawn_back(w, parent, look::BUTTON_PAD[1], look::EDGE);
    w.set_layout(
        row,
        LayoutStyle {
            padding: [-INSET, 0., 0., below],
            ..LayoutStyle::wrap()
                .w(Sizing::Fill(1.))
                .gaps(4., 6.)
                .align(Align::Start, Align::Centre)
        },
    );
    row
}

fn drawn_back(w: &World, at: NodeIdx, pad_y: f32, border: f32) -> f32 {
    let theme = w.theme_of(w.rows.item[at as usize]);
    let (font, pad) = (theme.font(), theme.padding());
    let words = look::BODY * font * look::LINE_HEIGHT;
    let target = (words + 2. * (pad_y * pad + theme.length(border))).max(look::BUTTON_MIN_H);
    -(target - words) / 2. / pad.max(0.01)
}

pub(in crate::session) fn main_buttons(w: &mut World, parent: NodeIdx) -> NodeIdx {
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

pub(in crate::session) fn words_and_buttons(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let high = value_height(w, parent);
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(16.)
            .min_h(high)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

pub(in crate::session) fn on_caption_line(w: &mut World, value: NodeIdx) -> NodeIdx {
    w.node(
        value,
        NodeKind::Box,
        LayoutStyle {
            padding: [0., TEXT_TOP, 0., 0.],
            ..LayoutStyle::default().w(Sizing::Fill(1.))
        },
        Visual::NONE,
    )
}

pub(in crate::session) fn trailing(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [-INSET, 0., 0., 0.],
            ..LayoutStyle::row()
                .gap(4.)
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    )
}

pub(in crate::session) fn field_layout(w: &World, at: NodeIdx) -> LayoutStyle {
    LayoutStyle {
        padding: [FIELD_PAD, FIELD_PAD_Y, FIELD_PAD, FIELD_PAD_Y],
        ..LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .min_h(value_height(w, at))
    }
}

pub(in crate::session) fn value_height(w: &World, at: NodeIdx) -> f32 {
    let theme = w.theme_of(w.rows.item[at as usize]);
    let (font, pad) = (theme.font(), theme.padding());
    let line = look::INPUT * font * look::INPUT_LINE_HEIGHT;
    (line + 2. * (FIELD_PAD_Y * pad + theme.length(look::EDGE)))
        .max(VALUE_H)
        .ceil()
}

pub(in crate::session) fn value_box(w: &World, at: NodeIdx) -> LayoutStyle {
    LayoutStyle {
        padding: [FIELD_PAD, FIELD_PAD_Y, FIELD_PAD, FIELD_PAD_Y],
        ..LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .min_h(value_height(w, at))
            .gap(8.)
            .align(Align::Start, Align::Centre)
    }
}

fn action_style(w: &mut World, n: NodeIdx, primary: bool) {
    let rest = Visual {
        fill: if primary {
            look::mixed(Token::SandBackground, Token::Accent, 4)
        } else {
            crate::session::CONTROL
        },
        border_colour: if primary {
            look::mixed(Token::SandBackground, Token::Accent, 7)
        } else {
            EDGE
        },
        ..look::button_visual()
    };
    w.set_visual(n, rest);
    look::hover_visual(
        w,
        n,
        rest,
        Visual {
            fill: look::CONTROL_EDGE,
            ..rest
        },
    );
}

pub(in crate::session) fn action(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = look::button(w, parent, label, f);
    action_style(w, n, false);
    n
}

pub(in crate::session) fn action_named(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = action(w, parent, label, f);
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    n
}

pub(in crate::session) fn back(
    w: &mut World,
    parent: NodeIdx,
    to: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let row = buttons(w, parent);
    let n = action(w, row, &format!("← {to}"), f);
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: Some(format!("Back to {}", to.to_lowercase()).into()),
            ..Default::default()
        },
    );
    let item = w.rows.item[n as usize];
    if w.focus.is_none() && w.stage_focus == Some(item) {
        w.set_focus(Some(n));
    }
    n
}

pub(in crate::session) fn primary(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let n = look::button(w, parent, label, f);
    action_style(w, n, true);
    n
}

pub(in crate::session) fn confirm(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    confirm_as(w, parent, label, false, f)
}

pub(in crate::session) fn confirm_main(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    confirm_as(w, parent, label, true, f)
}

fn confirm_as(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    main: bool,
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
    action_style(w, n, main);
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

pub(in crate::session) fn switch(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    on: impl FnMut(&mut World) -> bool + 'static,
    flip: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    switch_as(w, parent, name, None, on, flip)
}

pub(in crate::session) fn toggle(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    on: impl FnMut(&mut World) -> bool + 'static,
    flip: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let row = buttons(w, parent);
    switch_as(w, row, name, Some(name), on, flip)
}

pub(in crate::session) fn switch_as(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    words: Option<&str>,
    on: impl FnMut(&mut World) -> bool + 'static,
    flip: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.)
            .min_h(look::BUTTON_MIN_H)
            .pad_xy(if words.is_some() { INSET } else { 4. }, 0.)
            .align(Align::Start, Align::Centre),
        REST,
    );
    look::hover_visual(w, b, REST, HOVERED);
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
    match words {
        Some(words) => {
            w.label(
                b,
                LayoutStyle::default(),
                look::text(look::BODY, look::INK),
                words,
            );
        }
        None => {
            w.bound_label(
                b,
                LayoutStyle::default(),
                look::text(look::BODY, look::INK),
                move |w| Arc::from(if w.read(on) { "On" } else { "Off" }),
            );
        }
    }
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
                    fill: if checked { TRACK_ON } else { TRACK_OFF },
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

pub(in crate::session) fn field(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    initial: &str,
    max: usize,
) -> NodeIdx {
    let layout = field_layout(w, parent);
    let f = look::input(w, parent, layout, name, initial, max);
    crate::session::follow_height(w, f, layout);
    w.set_visual(f, FIELD);
    f
}

pub(in crate::session) fn hinted(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    hint: &str,
    max: usize,
) -> NodeIdx {
    let hint: Arc<str> = hint.into();
    hinted_with(w, parent, name, max, move |_| hint.clone())
}

pub(in crate::session) fn hinted_with(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    max: usize,
    mut hint: impl FnMut(&mut World) -> Arc<str> + 'static,
) -> NodeIdx {
    let over = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default().w(Sizing::Fill(1.))
        },
        Visual::NONE,
    );
    let f = field(w, over, name, "", max);
    let edge = [FIELD_PAD + 1., FIELD_PAD_Y + 1.];
    w.bound_label(
        over,
        LayoutStyle {
            free_pos: edge,
            ..LayoutStyle::default()
        },
        look::text(look::INPUT, PLACEHOLDER),
        move |w| {
            let typed = w.field_value(f).is_some_and(|(t, _)| !t.is_empty());
            if typed { "".into() } else { hint(w) }
        },
    );
    f
}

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

pub(in crate::session) fn empty(w: &mut World, parent: NodeIdx, sentence: &str) -> NodeIdx {
    let body = look::column(w, parent, 8.);
    look::paragraph(w, body, look::BODY, SECONDARY, sentence);
    body
}

#[derive(Default)]
pub(in crate::session) struct Row {
    pub title: String,
    pub detail: String,
    pub state: String,
    pub face: Option<(String, bool)>,
    pub indent: f32,
    pub selected: bool,
}

pub(in crate::session) fn list(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [-INSET, 0., -INSET, 0.],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .gap(0.)
                .align(Align::Stretch, Align::Start)
        },
        Visual::NONE,
    )
}

pub(in crate::session) fn in_list(w: &mut World, list: NodeIdx) -> NodeIdx {
    in_list_as(w, list, 0., 0.)
}

pub(in crate::session) fn list_end(w: &mut World, list: NodeIdx) -> NodeIdx {
    let below = drawn_back(w, list, 4., 0.);
    in_list_as(w, list, 8., below)
}

fn in_list_as(w: &mut World, list: NodeIdx, above: f32, below: f32) -> NodeIdx {
    w.node(
        list,
        NodeKind::Box,
        LayoutStyle {
            padding: [INSET, above, INSET, below],
            ..LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .gap(8.)
                .align(Align::Stretch, Align::Start)
        },
        Visual::NONE,
    )
}

pub(in crate::session) fn row(
    w: &mut World,
    parent: NodeIdx,
    r: &Row,
    open: Option<Rc<dyn Fn(&mut World)>>,
) -> (NodeIdx, NodeIdx) {
    let n = row_target(w, parent, &r.title, r.selected, open);
    (n, row_contents(w, n, r))
}

pub(super) fn row_target(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    selected: bool,
    open: Option<Rc<dyn Fn(&mut World)>>,
) -> NodeIdx {
    let n = w.node(parent, NodeKind::Box, LayoutStyle::row(), REST);
    if let Some(open) = open {
        look::hover_visual(w, n, REST, HOVERED);
        look::make_button(w, n, Some(title.into()), move |w| open(w));
        if selected {
            w.semantics(
                n,
                Semantics {
                    role: Role::Button,
                    name: Some(title.into()),
                    selected: Some(true),
                    ..Default::default()
                },
            );
        }
    }
    n
}

pub(super) fn row_contents(w: &mut World, n: NodeIdx, r: &Row) -> NodeIdx {
    let height = if r.detail.is_empty() { 32. } else { 44. };
    w.set_layout(
        n,
        LayoutStyle {
            padding: [0., 1., INSET, 1.],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .min_h(height)
                .align(Align::Start, Align::Centre)
        },
    );
    w.node(
        n,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fixed(3.))
            .h(Sizing::Fixed(height - 12.)),
        Visual {
            fill: if r.selected { look::ACCENT } else { 0 },
            radius: 1.5,
            ..Visual::NONE
        },
    );
    let slot = w.node(
        n,
        NodeKind::Box,
        LayoutStyle {
            padding: [INSET - 3. + r.indent, 0., 0., 0.],
            ..LayoutStyle::row().w(Sizing::Fill(1.)).gap(8.).align(
                Align::Start,
                if r.detail.is_empty() {
                    Align::Centre
                } else {
                    Align::Start
                },
            )
        },
        Visual::NONE,
    );
    if let Some((id, fiote)) = &r.face {
        let size = if r.detail.is_empty() { 24. } else { 32. };
        crate::session::faces::face(w, slot, id, &r.title, "", 0, *fiote, size);
    }
    let top = if r.detail.is_empty() { 0. } else { 5. };
    let texts = w.node(
        slot,
        NodeKind::Box,
        LayoutStyle {
            padding: [0., top, 0., 0.],
            ..LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.)
        },
        Visual::NONE,
    );
    w.label(
        texts,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        &r.title,
    );
    if !r.detail.is_empty() {
        let n = w.label(
            texts,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::SMALL, SECONDARY),
            &r.detail,
        );
        readable(w, n, &r.detail);
    }
    if !r.state.is_empty() {
        let n = w.label(
            slot,
            LayoutStyle {
                padding: [STATE_GAP - 8., if top > 0. { top + 1. } else { 0. }, 0., 0.],
                ..LayoutStyle::default()
            },
            look::text(look::SMALL, SECONDARY),
            &r.state,
        );
        readable(w, n, &r.state);
    }
    slot
}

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

fn take(p: &Panel, w: &mut World, rows: &[(String, NodeIdx)], to: usize) {
    for (i, (_, n)) in rows.iter().enumerate() {
        w.rows.handlers.entry(*n).or_default().focusable = i == to;
    }
    p.settings.stop.replace(rows[to].0.clone());
    w.set_focus(Some(rows[to].1));
}

pub(in crate::session) fn wanted(p: &Panel, w: &mut World, key: &str, n: NodeIdx) {
    if p.settings.want.borrow().as_deref() == Some(key) {
        p.settings.want.take();
        w.set_focus(Some(n));
    }
}

#[derive(Clone, PartialEq, Default)]
pub(in crate::session) struct Choice {
    pub key: String,
    pub name: String,
    pub detail: String,
    pub current: bool,
}

pub(in crate::session) type Choices = Rc<dyn Fn(&mut World) -> Vec<Choice>>;
pub(in crate::session) type Chosen = Rc<dyn Fn(&mut World, &Choice)>;

pub(in crate::session) fn picker(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    shown: impl FnMut(&mut World) -> Arc<str> + 'static,
    choices: Choices,
    chosen: Chosen,
) -> NodeIdx {
    picker_as(w, parent, name, shown, choices, chosen, Source::Fixed)
}

pub(in crate::session) fn picker_following(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    shown: impl FnMut(&mut World) -> Arc<str> + 'static,
    choices: Choices,
    chosen: Chosen,
    follow: Rc<dyn Fn(&mut World)>,
) -> NodeIdx {
    picker_as(
        w,
        parent,
        name,
        shown,
        choices,
        chosen,
        Source::Following(follow),
    )
}

#[derive(Clone)]
enum Source {
    Fixed,
    Following(Rc<dyn Fn(&mut World)>),
    Models(Rc<Panel>),
}

pub(in crate::session) fn model_picker(
    panel: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    shown: impl FnMut(&mut World) -> Arc<str> + 'static,
    choices: Choices,
    chosen: Chosen,
) -> NodeIdx {
    picker_as(
        w,
        parent,
        name,
        shown,
        choices,
        chosen,
        Source::Models(panel.clone()),
    )
}

fn picker_as(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    shown: impl FnMut(&mut World) -> Arc<str> + 'static,
    choices: Choices,
    chosen: Chosen,
    follow: Source,
) -> NodeIdx {
    let boxed = value_box(w, parent);
    let toggle = w.node(parent, NodeKind::Box, boxed, FIELD);
    crate::session::follow_height(w, toggle, boxed);
    let shown = w.memo(shown);
    let line = crate::session::line_slot(w, toggle, look::BODY);
    w.bound_label(
        line,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        move |w| w.read(shown),
    );
    crate::session::picker_marker(w, toggle);
    let title: Arc<str> = name.into();
    let opener: Rc<dyn Fn(&mut World)> = Rc::new(move |w: &mut World| {
        show_picker(
            w,
            toggle,
            title.clone(),
            choices.clone(),
            chosen.clone(),
            follow.clone(),
        );
    });
    OPENERS.with(|o| o.borrow_mut().insert(toggle, opener.clone()));
    w.on_cleanup(move |_| {
        OPENERS.with(|o| o.borrow_mut().remove(&toggle));
    });
    look::make_button(w, toggle, Some(name.into()), move |w| opener(w));
    dropdown::bind_combo_box(w, toggle, name, shown);
    popup::picker_trigger(w, toggle);
    toggle
}

pub(in crate::session) fn model_menu(
    p: &Rc<Panel>,
    w: &mut World,
    toggle: NodeIdx,
    choices: Choices,
    chosen: Chosen,
) {
    show_picker(
        w,
        toggle,
        "Model".into(),
        choices,
        chosen,
        Source::Models(p.clone()),
    );
}

fn show_picker(
    w: &mut World,
    toggle: NodeIdx,
    title: Arc<str>,
    choices: Choices,
    chosen: Chosen,
    follow: Source,
) {
    let all = choices(w);
    let width = w.rows.lbox[toggle as usize].w.max(280.);
    let height = if matches!(&follow, Source::Models(_)) {
        all.len().clamp(3, 7) as f32 * 46. + 106.
    } else {
        all.len().clamp(1, 8) as f32 * 46. + 56.
    };
    let (list, pick) = (choices.clone(), chosen.clone());
    let name = title.clone();
    let models = match &follow {
        Source::Models(panel) => Some(panel.clone()),
        _ => None,
    };
    let source = follow.clone();
    let build: Builder = Rc::new(move |w: &mut World, item, root| {
        menu(
            w,
            item,
            root,
            toggle,
            &name,
            list.clone(),
            pick.clone(),
            source.clone(),
        )
    });
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        if let Some(panel) = &models {
            panel.settings.model_menu.set(false);
            if let Some(all) = w.peek(panel.settings.accounts) {
                w.set(panel.accounts, Rc::new(all["accounts"].clone()));
            }
        }
    });
    let id = popup::picker(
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
    if let Source::Models(panel) = &follow {
        panel.settings.model_menu.set(id.is_some());
    }
}

thread_local! {
    static OPENERS: RefCell<std::collections::HashMap<NodeIdx, Rc<dyn Fn(&mut World)>>> = RefCell::default();
}

pub(in crate::session) fn open_picker(w: &mut World, toggle: NodeIdx) {
    let opener = OPENERS.with(|o| o.borrow().get(&toggle).cloned());
    if let Some(open) = opener {
        w.set_focus(Some(toggle));
        open(w);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a popover's place, its list and what follows it"
)]
fn menu(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    toggle: NodeIdx,
    name: &str,
    choices: Choices,
    chosen: Chosen,
    follow: Source,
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
        popover_visual(),
    );
    look::block_input(w, frame);
    let search_name = format!("Search {name}");
    let search = if matches!(&follow, Source::Models(_)) {
        hinted(w, frame, &search_name, "Search by name, ID or account", 256)
    } else {
        field(w, frame, &search_name, "", 256)
    };
    if let Source::Models(panel) = &follow {
        guard(w, frame);
        let buttons = buttons(w, frame);
        let refresh = panel.clone();
        action(w, buttons, "Refresh models", move |w| {
            super::refresh_models(&refresh, w, true);
            w.set_focus(Some(search));
        });
        let manage = panel.clone();
        action(w, buttons, "Providers", move |w| {
            popup::close(w, item);
            manage.open_page(
                w,
                crate::session::Page::Settings(crate::session::Section::Providers),
            );
        });
        let info = panel.settings.catalog_note;
        status(w, frame, "Model discovery", info);
        super::refresh_models(panel, w, false);
    }
    let list = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(2.)
            .pad(look::FOCUS_PAD)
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
    let focused_key = Rc::new(RefCell::new(None::<String>));
    let remembered = focused_key.clone();
    let current_rows = rows.clone();
    w.effect(move |w| {
        let Some(n) = w.focus_tracked() else { return };
        let key = current_rows
            .borrow()
            .iter()
            .find(|(node, _)| *node == n)
            .map(|(_, choice)| choice.key.clone());
        remembered.replace(key);
    });
    let choose = pick.clone();
    let query = typed(w, search);
    w.effect(move |w| {
        let query = w.read(query);
        match &follow {
            Source::Fixed => (),
            Source::Following(f) => f(w),
            Source::Models(panel) => {
                let _ = w.get(panel.settings.accounts);
            }
        }
        w.untrack(|w| {
            let all = choices(w);
            let had_choices = !all.is_empty();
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
                let current = choice.current;
                look::choice(w, n, move |_| current, |_| false, |_, _| {});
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
                let message = match &follow {
                    Source::Models(p) => {
                        let accounts = w.get(p.settings.accounts);
                        super::empty_models(array(&accounts["accounts"]), had_choices)
                    }
                    _ => "Nothing matches",
                };
                look::paragraph(w, list, look::SMALL, SECONDARY, message);
            }
            let count = made.len();
            for (i, (n, _)) in made.iter().enumerate() {
                let rows = shown.clone();
                look::on_key(w, *n, move |w, _, ks, _| {
                    let target = match ks {
                        keysym::HOME => 0,
                        keysym::END => count - 1,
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
            let resume = if w.focus.is_none() {
                focused_key.borrow().as_ref().map(|key| {
                    made.iter()
                        .find(|(_, choice)| &choice.key == key)
                        .map_or(search, |(n, _)| *n)
                })
            } else {
                None
            };
            shown.replace(made);
            if let Some(n) = resume {
                w.set_focus(Some(n));
                w.reveal_after_layout(n);
            }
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

pub(in crate::session) fn combo(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    placeholder: &str,
    choices: impl FnMut(&mut World) -> Vec<Arc<str>> + 'static,
    selected: impl FnMut(&mut World) -> Option<usize> + 'static,
    on_choose: impl Fn(&mut World, usize) + 'static,
) -> NodeIdx {
    let toggle = dropdown::dropdown(
        w,
        parent,
        dropdown::DropdownDef { name, placeholder },
        choices,
        selected,
        on_choose,
    );
    crate::session::quiet_combo(w, toggle);
    toggle
}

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

pub(in crate::session) fn download(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    state: impl FnMut(&mut World) -> (Arc<str>, Step) + 'static,
    act: impl Fn(&mut World, Step) + 'static,
    import: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let shown: Arc<str> = name.into();
    download_titled(w, parent, name, move |_| shown.clone(), state, act, import)
}

pub(in crate::session) fn download_titled(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    title: impl FnMut(&mut World) -> Arc<str> + 'static,
    state: impl FnMut(&mut World) -> (Arc<str>, Step) + 'static,
    act: impl Fn(&mut World, Step) + 'static,
    import: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let whole = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .gap(0.)
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    );
    let n = w.node(
        whole,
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
    live_words(w, texts, look::BODY, look::INK, title);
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
    action_style(w, b, false);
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
    let import = Rc::new(import);
    let model = name.to_owned();
    closed_as(
        w,
        whole,
        "Import a folder instead",
        &format!("Import {name} from a folder"),
        true,
        |_| "".into(),
        move |w, body| {
            let row = buttons(w, body);
            let import = import.clone();
            let i = action_named(
                w,
                row,
                "Choose folder",
                &format!("Import {model}"),
                move |w| import(w),
            );
            guard(w, i);
        },
    );
    whole
}
