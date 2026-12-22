//! The parts the settings pages are made of (Fiote.md "Parts" and "Look"): a page that scrolls,
//! a section (a 16 px title, no box), a setting line (a 112 px caption column, the value beside
//! it, or under it when the page is narrow), a row (one button at most), a switch, a picker, a
//! download row and an empty state. Secondary ink is Ink mixed into the Surface; edges only on
//! fields, popovers and the main button; the accent marks the chosen row's bar, keyboard focus
//! (the World's focus ring) and the main button. These are Fiote's own: other Castles keep the
//! shared look of `lince_controls`.
use crate::session::{MARKER, MARKER_GLYPH, PREFIX, Panel, Status, WATCH, Watch};
use lince_content::{
    reactive::{Memo, RtExt, Signal},
    rows::{NIL, NodeIdx, NodeKind, Role, Semantics, dirty},
    runs::RunState,
    style::{Align, Dir, LayoutStyle, Sizing, Visual},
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
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// Secondary ink: the frame's, Ink mixed into the Castle's ground.
pub(in crate::session) const SECONDARY: u32 = crate::session::SECONDARY;
/// A field's placeholder: two thirds of the way to Ink, well apart from typed text (Ink) so an
/// empty field never reads as filled, and still 3:1 on the page. Against the ground / against
/// typed text: dark 8.3 / 2.2, light 6.1 / 3.0, Comfy Pink 3.7 / 2.4, moss 6.1 / 1.9.
pub(in crate::session) const PLACEHOLDER: u32 = look::mixed(Token::SandBackground, Token::Ink, 10);
/// A hairline: the Castle's ground moved a little toward Ink.
pub(in crate::session) const HAIRLINE: u32 = look::mixed(Token::SandBackground, Token::Ink, 3);
/// A field's edge at rest, the one strength for every field of the Castle (Settings and the
/// conversation's): neutral, the ground three fifths of the way to Ink, so it keeps 3:1 on the
/// page in every preset (Comfy Pink's is the lowest, 3.1). Keyboard focus adds the accent ring.
pub(in crate::session) const EDGE: u32 = look::mixed(Token::SandBackground, Token::Ink, 9);
/// What a row or a secondary button takes under the pointer: neutral, never the accent.
const HOVER: u32 = look::mixed(Token::SandBackground, Token::Ink, 2);
/// A switch's track while it is off: as strong as a field's edge, 3:1 on the page.
const TRACK_OFF: u32 = EDGE;
/// While it is on: near Ink, not the accent, which marks only the selected row, keyboard focus
/// and the page's main button.
const TRACK_ON: u32 = look::mixed(Token::SandBackground, Token::Ink, 13);
/// The caption column of a setting line, the gap after the caption included.
const CAPTION: f32 = 112.;
/// Between a caption and its value.
const CAPTION_GAP: f32 = 8.;
/// A field's text from its left and right edges, as the composer's message.
pub(in crate::session) const FIELD_PAD: f32 = 10.;
/// A field's text from its top and bottom edges: with 20 px of text and its edges, 34.
pub(in crate::session) const FIELD_PAD_Y: f32 = 6.;
/// A value's control height: every field, picker and short list of Settings is this high at
/// the default text size, and a line of words beside buttons too, so their text shares the
/// caption's line.
pub(in crate::session) const VALUE_H: f32 = 34.;
/// Where a value control's text starts below its top: 7 of padding and a 1 px edge.
const TEXT_TOP: f32 = 8.;
/// Below this width a page puts each value under its caption (Fiote.md, Width).
const NARROW: f32 = 420.;
/// A section title.
const SECTION: f32 = 16.;
/// How far a row's or a secondary button's box reaches past the text column on each side: its
/// words line up with the page's, its hover fills the whole target.
const INSET: f32 = 8.;
/// Between the words of a row and its state.
const STATE_GAP: f32 = 16.;

thread_local! {
    /// Each line [`only_when`] keeps, and the sibling it was made after.
    static BORN_AFTER: RefCell<std::collections::HashMap<NodeIdx, NodeIdx>> =
        RefCell::default();
}

/// A field's edge: neutral, the control roundness.
const FIELD: Visual = Visual {
    fill: 0,
    border: look::EDGE,
    border_colour: EDGE,
    radius: look::RADIUS,
    shadow: None,
};

/// A secondary button or a row at rest: no edge, no fill.
const REST: Visual = Visual {
    fill: 0,
    border: 0.,
    border_colour: 0,
    radius: look::RADIUS,
    shadow: None,
};

/// The same under the pointer: a neutral fill.
const HOVERED: Visual = Visual { fill: HOVER, ..REST };

/// A popover: the page's own surface, a neutral line, the control roundness.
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

/// The top of a page: the way back, the title and the lines that say what the page is doing,
/// 8 apart, so what follows starts one section's space under them.
pub(in crate::session) fn head(w: &mut World, parent: NodeIdx) -> NodeIdx {
    look::column(w, parent, 8.)
}

/// A title on the left and, on its line at the right, what the caller adds to the returned row
/// after the title (the page's Add). The line is as tall as the title alone, at the theme's text
/// size, and the taller Add is centred on it: the title sits where it does on pages with none.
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

/// Keeps `n` among its parent's children only while `shown` says so: a line with nothing to say
/// takes no space and adds no gap. Hidden, it waits out of the tree; shown again, it goes back
/// where it was.
pub(in crate::session) fn only_when(
    w: &mut World,
    n: NodeIdx,
    mut shown: impl FnMut(&mut World) -> bool + 'static,
) {
    let parent = w.rows.parent[n as usize];
    // What came before it when it was made: it goes back after the nearest of those still
    // shown, so lines hidden and shown in any order keep the order they were made in.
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
            // Assistive technology hears the parent's children change.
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
    closed_with(w, parent, shown, name, |_| "".into(), build)
}

/// [`closed`] as one row of a list (a license, "38 more not installed"): its title at the
/// rows' size, not a section's.
pub(in crate::session) fn closed_row(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    build: impl Fn(&mut World, NodeIdx) + 'static,
) -> NodeIdx {
    closed_as(w, parent, name, name, true, |_| "".into(), build)
}

/// [`closed_named`] that shows its current answer beside its title while it is closed ("Closed
/// sections show their current answer").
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
    // As a section, its target reaches 4 above and below its title, drawn back so the title
    // keeps a section title's place: 24 after what comes before, like any section. As a row of
    // a list, it is a whole row: at least 30 high, so rows of them are on a 30 px pitch.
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
    let shown: Arc<str> = shown.into();
    w.bound_label(
        head,
        LayoutStyle::default(),
        look::text(size, look::INK),
        move |w| format!("{shown} {}", if w.get(open) { "▾" } else { "›" }).into(),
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
            // Closed, the body is empty and takes no space; open, it starts 8 under the title.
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

/// A setting line: the caption in the 112 px column and the value beside it; on a page under
/// 420 px the value goes under its caption. Returns the value's column.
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
    // The caption's text starts where a value control's does (its padding and edge), at any
    // text size, so the two share a line.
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

/// Gives words drawn with a plain label a role and those words as their name, so assistive
/// technology and the cases read them.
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

/// Words kept current, named by what they say now ("1 of 3 recorded").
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

/// What is typed in a search field, trimmed and in lower case. Only typing changes it: a press
/// on a row it filters moves the focus out of the field, and the rows must stay the same nodes
/// until the release chooses.
pub(in crate::session) fn typed(w: &mut World, search: NodeIdx) -> Memo<String> {
    w.memo(move |w| {
        w.field_value(search)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default()
    })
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

/// A line kept current, in secondary ink, announced politely, named `name`; it takes no space
/// while it has nothing to say.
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

/// What the last save said about these fields, beside them: when it applies ("Saved. Applies
/// from the next reply."). It takes no space until a save says so.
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

/// Keeps what a save said about `field`, for [`beside`].
pub(in crate::session) fn tell(p: &Panel, w: &mut World, field: &'static str, said: &str) {
    let mut all = (*w.peek(p.settings.beside).unwrap_or_default()).clone();
    all.insert(field, said.into());
    w.set(p.settings.beside, Arc::new(all));
}

/// A row whose first child starts [`INSET`] before the text column: a secondary button's or a
/// row's padding then puts its words on the column.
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

/// A row of buttons, each as wide as its words; the first one's words on the text column.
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

/// [`buttons`] that end a section: the row's bottom is drawn back to its words, so the next
/// section starts as far under them as under any words (a 30 px button adds its own space).
pub(in crate::session) fn last_buttons(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let row = buttons(w, parent);
    let below = drawn_back(w, parent, look::BUTTON_PAD[1]);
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

/// The bottom padding, as authored (the theme's padding ratio scales it), that draws a box back
/// from the bottom of a line of 14 px words in a target at least 30 high with `pad_y` above and
/// below them, to the words' own bottom, in the item of node `at`.
fn drawn_back(w: &World, at: NodeIdx, pad_y: f32) -> f32 {
    let theme = w.theme_of(w.rows.item[at as usize]);
    let (font, pad) = (theme.font(), theme.padding());
    let words = look::BODY * font * look::LINE_HEIGHT;
    let target = (words + 2. * pad_y * pad).max(look::BUTTON_MIN_H);
    -(target - words) / 2. / pad.max(0.01)
}

/// A row that starts with words and ends with buttons, the buttons as wide as their words.
/// A row that starts with a main button: its edge, not its words, lines up with the page's
/// text, so it is not drawn back as [`buttons`] are.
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

/// The words and the buttons are two groups, 16 apart; the line is as high as a value's
/// control, so its words sit on the caption's line. Put its buttons in [`trailing`]: words that
/// fill the line push them to its end.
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

/// Where a value's own words go when buttons follow under them: the words start on the
/// caption's line, and the buttons belong to them, 4 below.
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

/// The buttons at the end of [`words_and_buttons`]: as wide as their words, drawn back so the
/// first one's words keep the 16 after the words before it.
pub(in crate::session) fn trailing(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            padding: [-INSET, 0., 0., 0.],
            ..LayoutStyle::row().gap(4.).align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    )
}

/// A Settings field's box: the width of its parent, its text 10 from the sides, [`value_height`]
/// high with one line.
pub(in crate::session) fn field_layout(w: &World, at: NodeIdx) -> LayoutStyle {
    LayoutStyle {
        padding: [FIELD_PAD, FIELD_PAD_Y, FIELD_PAD, FIELD_PAD_Y],
        ..LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .min_h(value_height(w, at))
    }
}

/// The one height of every value's control in the item of node `at` (a field, a picker, a
/// combo, and a line of words beside buttons): a field's line of 16 px text with its padding and
/// edge at the theme's text size and padding, and never under [`VALUE_H`]. 34 at the default
/// sizes. The conversation's To, In and Message use it too, so one preset has one height.
pub(in crate::session) fn value_height(w: &World, at: NodeIdx) -> f32 {
    let theme = w.theme_of(w.rows.item[at as usize]);
    let (font, pad) = (theme.font(), theme.padding());
    let line = look::INPUT * font * look::INPUT_LINE_HEIGHT;
    (line + 2. * (FIELD_PAD_Y * pad + theme.length(look::EDGE)))
        .max(VALUE_H)
        .ceil()
}

/// A picker's or combo's box: a field's padding and [`value_height`], its words and marker on
/// one line.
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

/// A secondary button: no edge, a neutral fill under the pointer, the accent ring only on
/// keyboard focus. Put it in [`buttons`] (a column would stretch it to its width).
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
    w.set_visual(n, REST);
    look::hover_visual(w, n, REST, HOVERED);
    look::make_button(w, n, Some(label.into()), f);
    n
}

/// [`action`] whose accessible name, `name`, says what its short words act on ("Record" named
/// "Record wake example"). `name` contains `label`.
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

/// The way back to `to`: "← To", named "Back to to", on a line of its own.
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
    // A page opened from a row or a button that went with its list: the keyboard goes to the
    // way back.
    let item = w.rows.item[n as usize];
    if w.focus.is_none() && w.stage_focus == Some(item) {
        w.set_focus(Some(n));
    }
    n
}

/// The page's main button, at most one on a page: the accent edge. Put it in [`buttons`] or on
/// the title's line.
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
    confirm_as(w, parent, label, false, f)
}

/// [`confirm`] as the page's main button.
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
    if main {
        w.set_visual(n, look::button_visual());
    } else {
        w.set_visual(n, REST);
        look::hover_visual(w, n, REST, HOVERED);
    }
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
    switch_as(w, parent, name, None, on, flip)
}

/// A switch whose words are its name ("Read replies aloud"), for a switch with no caption.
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

/// `words`: fixed words, or none for "On" or "Off".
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

/// A one-line field the width of its parent, with a quiet neutral edge.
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

/// [`field`] that shows `hint` in secondary ink while it is empty ("Search models").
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

/// [`hinted`] whose hint is kept current ("Search 34 services that take a key").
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
    // Where the field's own text starts: its padding and a one-pixel edge.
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

/// An empty state: one sentence. The page's one button for it is on the title's line, or the
/// caller adds it in [`buttons`] under what this returns.
pub(in crate::session) fn empty(w: &mut World, parent: NodeIdx, sentence: &str) -> NodeIdx {
    let body = look::column(w, parent, 8.);
    look::paragraph(w, body, look::BODY, SECONDARY, sentence);
    body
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

/// A list of [`row`]s: each row reaches [`INSET`] past the text column on both sides, so its
/// words line up with the page's and its whole width is the target.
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

/// Words in a [`list`] that are not a row ("There is no Fiote yet."): on the text column.
pub(in crate::session) fn in_list(w: &mut World, list: NodeIdx) -> NodeIdx {
    in_list_as(w, list, 0., 0.)
}

/// The last entry of a list that is not one of its rows ("38 more not installed", a 30 px line):
/// a group's 8 under the rows, and its bottom drawn back to that line's words, so what follows
/// the list is as far from them as from any words.
pub(in crate::session) fn list_end(w: &mut World, list: NodeIdx) -> NodeIdx {
    let below = drawn_back(w, list, 4.);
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

/// A row in a [`list`]: a face, a title over one secondary line, its state, and at most one
/// button, which the caller puts in the slot this returns with the row. The chosen row has a
/// slim accent bar at its left edge, never a fill. With `open`, a press anywhere else on it
/// opens it.
pub(in crate::session) fn row(
    w: &mut World,
    parent: NodeIdx,
    r: &Row,
    open: Option<Rc<dyn Fn(&mut World)>>,
) -> (NodeIdx, NodeIdx) {
    let n = row_target(w, parent, &r.title, r.selected, open);
    (n, row_contents(w, n, r))
}

/// The interactive part of a row can outlive its changing model and state.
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
    // 32 high with one line, 44 with two (Fiote.md, Row): a button in it fits inside.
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
    // Every row keeps the bar's place, so the chosen one's words do not move.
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
    // With two lines, the state and the button sit on the title's line, not between the two.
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
    // With two lines, the title's text starts where a button's does (its 5 of padding).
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
    picker_as(w, parent, name, shown, choices, chosen, Source::Fixed)
}

/// [`picker`] whose open popover lists its choices again whenever `follow` reads something new
/// (devices found while it is open).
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
    w.label(
        toggle,
        LayoutStyle::default(),
        look::text(MARKER, SECONDARY),
        MARKER_GLYPH,
    );
    let open: Rc<Cell<Option<ItemId>>> = Rc::default();
    let title: Arc<str> = name.into();
    let slot = open.clone();
    let opener: Rc<dyn Fn(&mut World)> = Rc::new(move |w: &mut World| {
        if let Some(id) = slot.take() {
            popup::close(w, id);
            return;
        }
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
        let closed = slot.clone();
        let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
            closed.set(None);
            expanded(w, toggle, false);
            if let Some(panel) = &models {
                panel.settings.model_menu.set(false);
                if let Some(all) = w.peek(panel.settings.accounts) {
                    w.set(panel.accounts, Rc::new(all["accounts"].clone()));
                }
            }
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
        if let Source::Models(panel) = &follow {
            panel.settings.model_menu.set(id.is_some());
        }
        slot.set(id);
        expanded(w, toggle, id.is_some());
    });
    OPENERS.with(|o| o.borrow_mut().insert(toggle, opener.clone()));
    w.on_cleanup(move |_| {
        OPENERS.with(|o| o.borrow_mut().remove(&toggle));
    });
    look::make_button(w, toggle, Some(name.into()), move |w| opener(w));
    w.semantics(
        toggle,
        Semantics {
            role: Role::ComboBox,
            name: Some(name.into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let now = w.read(shown);
        w.untrack(|w| showing(w, toggle, now));
    });
    toggle
}

/// A picker or a short list reports what it shows as its value.
fn showing(w: &mut World, toggle: NodeIdx, value: Arc<str>) {
    if let Some(sem) = w.rows.semantics.get_mut(&toggle) {
        sem.value = Some(value);
        w.sem_dirty.insert(toggle);
    }
}

thread_local! {
    /// What opens each picker shown now, by its control: a next step may open one.
    static OPENERS: RefCell<std::collections::HashMap<NodeIdx, Rc<dyn Fn(&mut World)>>> = RefCell::default();
}

/// Opens the picker whose control is `toggle`, with the caret in its search, as pressing it
/// does. Nothing when it is not shown.
pub(in crate::session) fn open_picker(w: &mut World, toggle: NodeIdx) {
    let opener = OPENERS.with(|o| o.borrow().get(&toggle).cloned());
    if let Some(open) = opener {
        w.set_focus(Some(toggle));
        open(w);
    }
}

fn expanded(w: &mut World, toggle: NodeIdx, open: bool) {
    if let Some(sem) = w.rows.semantics.get_mut(&toggle) {
        sem.expanded = Some(open);
        w.sem_dirty.insert(toggle);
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
    let search = field(w, frame, &format!("Search {name}"), "", 256);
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
    // Only the typed text: a press on a row moves the focus out of the search, and the rows
    // must stay the same nodes until its release chooses.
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
                look::hover_visual(w, n, REST, HOVERED);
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
                        let rows = array(&accounts["accounts"]);
                        if rows.is_empty() {
                            "Connect an account in Providers."
                        } else if rows.iter().all(|a| {
                            matches!(
                                text(a, "state"),
                                "sign-in-again" | "pending" | "plan-unavailable"
                            )
                        }) {
                            "Finish sign-in in Providers."
                        } else if rows.iter().all(|a| array(&a["models"]).is_empty()) {
                            "No catalog yet. Refresh or enter an ID in Providers."
                        } else {
                            "No matching model. Refresh or add an ID in Providers."
                        }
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

/// A short list of fixed choices (the shared dropdown) in Fiote's look: a field's quiet edge
/// and a quiet ▼, the accent only on keyboard focus. Returns its toggle.
pub(in crate::session) fn combo(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    placeholder: &str,
    choices: impl FnMut(&mut World) -> Vec<Arc<str>> + 'static,
    selected: impl FnMut(&mut World) -> Option<usize> + 'static,
    on_choose: impl Fn(&mut World, usize) + 'static,
) -> NodeIdx {
    let (choices, selected) = (w.memo(choices), w.memo(selected));
    let toggle = dropdown::dropdown(
        w,
        parent,
        dropdown::DropdownDef { name, placeholder },
        move |w| w.read(choices),
        move |w| w.read(selected),
        on_choose,
    );
    let placeholder: Arc<str> = placeholder.into();
    w.effect(move |w| {
        let all = w.read(choices);
        let now = match w.read(selected) {
            Some(i) if i < all.len() => all[i].clone(),
            _ => placeholder.clone(),
        };
        w.untrack(|w| showing(w, toggle, now));
    });
    crate::session::quiet_combo(w, toggle);
    toggle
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

/// A local model's row: its name, its size and state, and one of Download, Cancel or Check;
/// under it, importing a folder instead. `state` says the words and the step; `act` takes the
/// step. Each button is named with the model ("Download English voice").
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

/// [`download`] whose row is titled with what is chosen now ("Phonon-2"), its buttons still
/// named with `name`.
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
    w.set_visual(b, REST);
    look::hover_visual(w, b, REST, HOVERED);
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
    // The row's one step is Download, Cancel or Check; importing a folder is the other way,
    // closed under it.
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
            let i = action_named(w, row, "Choose folder", &format!("Import {model}"), move |w| {
                import(w)
            });
            guard(w, i);
        },
    );
    whole
}
