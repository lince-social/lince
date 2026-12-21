//! The composer (T34–T44, T56–T62, T80, T84): "+" for the message tools, the message field and
//! "↑", Stop while a reply is written, the mention picker above the field, the mentions taken
//! below it, and a status line.
//!
//! The field holds the shown thread's draft: every change is kept at once in [`super::drafts`]
//! (T84), switching threads swaps drafts (T30), and a send clears it. Enter sends and Shift+Enter
//! breaks the line (T36); a send shows the message at once and empties the field, and a refusal
//! returns its text and attached items before anything typed meanwhile (T37, T40 changed).

use super::drafts::Draft;
use super::mentions::{self, Link};
use super::parts::{self, Part};
use super::{OP_SEND, Sending, St, unsubscribe};
use crate::kit;
use crate::outbox::Action;
use crate::queries::BoardQuery;
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::Mods;
use lince_content::world::{FieldBinding, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The keypad's Enter (T36).
const KP_ENTER: u32 = 0xff8d;
const TOOLTIP: &str = "Message · Enter to send · Shift+Enter for a new line · Type @ to link a Record, person or agent";
const PRIVATE_TOOLTIP: &str = "Private message · Enter to send · Shift+Enter for a new line";

/// The composer's state, kept with the section.
pub(crate) struct Composer {
    pub field: Cell<NodeIdx>,
    pub tools_button: Cell<NodeIdx>,
    /// The mentions taken in the field (T61); `shown_links` mirrors them for the rows.
    pub links: RefCell<Vec<Link>>,
    pub shown_links: Signal<Vec<Link>>,
    /// The field's text as last seen, to follow the links through edits.
    last: RefCell<Arc<str>>,
    /// The attached items (T53).
    pub parts: Signal<Vec<Part>>,
    /// Files being read for attaching: (fetch, name) (T39).
    pub loading: Signal<Vec<(u64, Arc<str>)>>,
    pub literal: Signal<bool>,
    pub tools: Signal<bool>,
    pub note: Signal<Arc<str>>,
    /// The "@word" being completed: its bytes from the "@" to the caret (T56).
    pub mention: Signal<Option<(usize, usize)>>,
    pub pick: Signal<u32>,
    /// The mention search's subscription (Content's own range).
    pub msub: SubId,
    asked: RefCell<Option<String>>,
    /// Where Escape closed the picker: it stays closed for that text and caret (T59).
    dismissed: RefCell<Option<(Arc<str>, usize)>>,
    /// The thread whose draft the field holds.
    holds: Cell<Option<RecordId>>,
    /// When the agent was last told the person is writing (`World::now_ns`), 0 when it was told
    /// they stopped.
    writing: Cell<u64>,
}

impl Composer {
    pub fn new(w: &mut World) -> Composer {
        Composer {
            field: Cell::new(NIL),
            tools_button: Cell::new(NIL),
            links: RefCell::new(Vec::new()),
            shown_links: w.signal(Vec::new()),
            last: RefCell::new(Arc::from("")),
            parts: w.signal(Vec::new()),
            loading: w.signal(Vec::new()),
            literal: w.signal(false),
            tools: w.signal(false),
            note: w.signal(Arc::from("")),
            mention: w.signal(None),
            pick: w.signal(0),
            msub: w.own_sub(),
            asked: RefCell::new(None),
            dismissed: RefCell::new(None),
            holds: Cell::new(None),
            writing: Cell::new(0),
        }
    }

    fn set_links(&self, w: &mut World, links: Vec<Link>) {
        *self.links.borrow_mut() = links.clone();
        w.set(self.shown_links, links);
    }
}

/// The composer under `col`. A thread shown alone has the agent's strip that asks above it and its
/// To line above the message field, and no rule.
pub(super) fn composer(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    if st.single {
        let strip = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
            Visual::NONE,
        );
        let s = st.clone();
        w.effect(move |w| {
            if let Some(agent) = w.get(s.agent) {
                agent.asking(w, strip);
            }
        });
    }
    let picker_slot = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    super::tools::panel(w, col, st);
    if st.single {
        let to = w.node(
            col,
            NodeKind::Box,
            LayoutStyle {
                padding: [0.0, 4.0, 0.0, 0.0],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(4.0)
                    .align(Align::Start, Align::Centre)
            },
            Visual::NONE,
        );
        let s = st.clone();
        w.effect(move |w| {
            if let Some(agent) = w.get(s.agent) {
                agent.recipients(w, to);
            }
        });
        // Who is linked with @ hears this message too: the To line says so.
        let s = st.clone();
        w.effect(move |w| {
            let links = w.get(s.composer.shown_links);
            let Some(agent) = w.get(s.agent) else { return };
            let text = w
                .field_text(s.composer.field.get())
                .unwrap_or("")
                .to_owned();
            let names: Vec<String> = links
                .iter()
                .filter_map(|l| text.get(l.range.clone()))
                .map(|t| t.trim_start_matches('@').to_owned())
                .filter(|n| !n.is_empty())
                .collect();
            w.untrack(|w| agent.mentions(w, names));
        });
    } else {
        w.node(
            col,
            NodeKind::Box,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(1.0)),
            Visual {
                fill: kit::ACCENT,
                ..Visual::NONE
            },
        );
    }
    // In a thread shown alone (Fiote's conversation) the field has the whole line, with + and
    // Send under it (Fiote.md, Composer): To, the text, then + and Send.
    let (row, below) = if st.single {
        let row = w.node(
            col,
            NodeKind::Box,
            LayoutStyle {
                dir: lince_content::style::Dir::Free,
                ..LayoutStyle::default().w(Sizing::Fill(1.0))
            },
            Visual::NONE,
        );
        let below = w.node(
            col,
            NodeKind::Box,
            LayoutStyle {
                padding: [0.0, 4.0, 0.0, 0.0],
                ..LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(4.0)
                    .align(Align::Start, Align::Centre)
            },
            Visual::NONE,
        );
        (row, below)
    } else {
        let row = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(4.0)
                .align(Align::Start, Align::End),
            Visual::NONE,
        );
        (row, row)
    };
    let s = st.clone();
    let open_tools = move |w: &mut World| {
        let open = w.peek(s.composer.tools).unwrap_or(false);
        w.set(s.composer.tools, !open);
    };
    let plus = if st.single {
        single::icon(
            w,
            below,
            lince_controls::icon::Icon::Plus,
            single::ADD,
            open_tools,
        )
    } else {
        super::bare_control(
            w,
            below,
            LayoutStyle::row()
                .fixed(32.0, 32.0)
                .align(Align::Centre, Align::Centre),
            20.0,
            "+",
            open_tools,
        )
    };
    st.composer.tools_button.set(plus);
    let s = st.clone();
    let alone = st.single;
    w.effect(move |w| {
        let open = w.get(s.composer.tools);
        w.semantics(
            plus,
            Semantics {
                role: Role::Button,
                name: Some(if alone { single::ADD } else { "Message tools" }.into()),
                expanded: Some(open),
                ..Default::default()
            },
        );
    });
    // Fiote's field in a thread shown alone: its height and padding, as its Settings'.
    let high = if st.single {
        single::field_height(w, row)
    } else {
        32.0
    };
    let layout = LayoutStyle {
        min: [0.0, high],
        padding: if st.single {
            single::FIELD_PAD
        } else {
            [6.0; 4]
        },
        ..LayoutStyle::default().w(Sizing::Fill(1.0)).clip()
    };
    let field = if st.single {
        lince_controls::look::scrolling_input(
            w,
            row,
            layout,
            single::field_visual(),
            single::field_text(),
            160.0,
        )
    } else {
        w.field(
            row,
            LayoutStyle {
                max: [f32::INFINITY, 160.0],
                ..layout
            },
            Visual::NONE,
            kit::text(16.0, kit::INK),
            FieldBinding::Local,
            true,
        )
    };
    if st.single {
        w.effect(move |w| {
            w.track_theme();
            w.set_layout(field, layout.min_h(single::field_height(w, field)));
        });
        single::placeholder(
            w,
            row,
            field,
            "Message…",
            single::field_text(),
            single::FIELD_PAD,
        );
    }
    w.semantics(
        field,
        Semantics {
            role: Role::TextInput,
            name: Some("Message".into()),
            ..Default::default()
        },
    );
    st.composer.field.set(field);
    w.rows.handlers.entry(field).or_default().keep_selection = true;
    let s = st.clone();
    w.effect(move |w| {
        let private = w.read(s.private);
        if let Some(fs) = w.fields.get_mut(&field) {
            fs.field.max_chars = if private {
                super::PRIVATE_MAX
            } else {
                super::MESSAGE_MAX
            };
        }
        w.rows.handlers.entry(field).or_default().tooltip =
            Some(Arc::from(if private { PRIVATE_TOOLTIP } else { TOOLTIP }));
    });
    let s = st.clone();
    w.rows.handlers.entry(field).or_default().key_mods =
        Some(Rc::new(move |w: &mut World, n, ks, mods, repeat| {
            key(w, &s, n, ks, mods, repeat)
        }));
    if st.single {
        w.node(
            below,
            NodeKind::Box,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
    }
    if st.single {
        // Stop beside Send: the agent's own when it has one, else the thread's.
        let slot = w.node(below, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
        let s = st.clone();
        w.effect(move |w| {
            let agent = w.get(s.agent);
            w.untrack(|w| {
                if !agent.is_some_and(|a| a.stop(w, slot)) {
                    stop(w, slot, &s);
                }
            });
        });
    }
    let s = st.clone();
    let send_button = if st.single {
        let b = single::send(w, below, move |w| send(w, &s));
        // Muted until there is something to send: words or an attached item.
        let s = st.clone();
        single::send_state(w, b, move |w| {
            let typed = w
                .field_value(field)
                .is_some_and(|(t, _)| !t.trim().is_empty());
            typed || !w.get(s.composer.parts).is_empty()
        });
        b
    } else {
        super::bare_control(
            w,
            row,
            kit::pad_xy(
                LayoutStyle {
                    min: [0.0, 30.0],
                    ..LayoutStyle::row()
                },
                7.0,
                5.0,
            ),
            14.0,
            "↑",
            move |w| send(w, &s),
        )
    };
    w.rows
        .handlers
        .entry(send_button)
        .or_default()
        .keep_selection = true;
    w.semantics(
        send_button,
        Semantics {
            role: Role::Button,
            name: Some("Send message".into()),
            ..Default::default()
        },
    );
    if !st.single {
        stop(w, row, st);
    }
    taken(w, col, st);
    let s = st.clone();
    let note = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(12.0, kit::INK),
        move |w| w.get(s.composer.note),
    );
    if st.single {
        let said = st.composer.note;
        single::collapse(w, note, move |w| w.get(said).is_empty());
    }
    w.semantics(
        note,
        Semantics {
            role: Role::Label,
            name: Some("Message status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let shown = w.get(s.shown);
        w.untrack(|w| load(w, &s, shown));
    });
    let s = st.clone();
    w.effect(move |w| {
        let Some((text, caret)) = w.field_value(field) else {
            return;
        };
        w.untrack(|w| changed(w, &s, text, caret));
    });
    let s = st.clone();
    w.effect(move |w| {
        let focus = w.focus_tracked();
        if focus != Some(field) && w.untrack(|w| w.peek(s.composer.mention).flatten().is_some()) {
            w.untrack(|w| close_picker(w, &s));
        }
        if focus != Some(field) {
            w.untrack(|w| writing(w, &s, false));
        }
    });
    picker(w, picker_slot, st);
}

/// Stop, beside the composer while a reply is written (T43, T76 changed): "Stopping…" at once.
fn stop(w: &mut World, row: NodeIdx, st: &Rc<St>) {
    let slot = w.node(row, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let s = st.clone();
    w.effect(move |w| {
        let msgs = s.messages(w);
        let writing = msgs
            .iter()
            .any(|&(_, r)| &*s.text(w, r, s.f.state) == "writing");
        if !writing {
            if w.untrack(|w| w.peek(s.stopping).unwrap_or(false)) {
                w.set(s.stopping, false);
            }
            return;
        }
        let s2 = s.clone();
        kit::bound_button(
            w,
            slot,
            "Stop",
            move |w| {
                if w.get(s2.stopping) {
                    Arc::from("Stopping…")
                } else {
                    Arc::from(kit::tr(kit::Tr::Stop))
                }
            },
            {
                let s3 = s.clone();
                move |w| {
                    if let Some(t) = w.peek(s3.shown).flatten() {
                        if let Some(agent) = w.peek(s3.agent).flatten() {
                            agent.workspace_turn(w, true);
                        }
                        s3.outbox.send(w, Action::Stop { thread: t });
                        w.set(s3.stopping, true);
                    }
                }
            },
        );
    });
}

/// The mentions taken in the field, as links under it (T61): "Open {text}" opens its Record. The
/// field shows plain text (Content's fields carry no styled ranges yet, DECISIONS B-34).
fn taken(w: &mut World, col: NodeIdx, st: &Rc<St>) {
    let row = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let links = w.get(s.composer.shown_links);
        let text = w
            .untrack(|w| w.field_text(s.composer.field.get()).map(str::to_string))
            .unwrap_or_default();
        for l in links {
            let label = text.get(l.range.clone()).unwrap_or("").to_string();
            let s2 = s.clone();
            let b = kit::button(w, row, &label, move |w| s2.open(w, l.record));
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("Open {label}").into()),
                    ..Default::default()
                },
            );
        }
    });
}

/// The field now holds the draft of `thread` (T30, T84).
fn load(w: &mut World, st: &Rc<St>, thread: Option<RecordId>) {
    let c = &st.composer;
    if c.holds.get() == thread {
        return;
    }
    c.holds.set(thread);
    let d = thread.map(|t| st.drafts.get(t)).unwrap_or_default();
    *c.last.borrow_mut() = d.text.clone();
    c.set_links(w, d.links);
    w.set(c.parts, d.parts);
    w.set(c.note, Arc::from(""));
    close_picker(w, st);
    kit::set_field_text(w, c.field.get(), &d.text);
}

/// Keeps the shown thread's draft as it stands (T84); a refusal shows in the status line.
pub(super) fn save(w: &mut World, st: &Rc<St>) {
    let c = &st.composer;
    let Some(thread) = c.holds.get() else { return };
    let text = c.last.borrow().clone();
    let draft = Draft {
        text,
        links: c.links.borrow().clone(),
        parts: w.peek(c.parts).unwrap_or_default(),
    };
    match st.drafts.put(w, thread, draft) {
        Ok(()) => {
            let note = w.peek(c.note).unwrap_or_else(|| Arc::from(""));
            if &*note == super::drafts::TOO_MANY || &*note == super::drafts::TOO_LONG {
                w.set(c.note, Arc::from(""));
            }
        }
        Err(m) => w.set(c.note, Arc::from(m)),
    }
}

/// The text or the caret changed.
fn changed(w: &mut World, st: &Rc<St>, text: Arc<str>, caret: usize) {
    let c = &st.composer;
    let old = c.last.replace(text.clone());
    if *old != *text {
        let mut links = c.links.borrow().clone();
        mentions::reconcile(&mut links, &old, &text);
        if links != *c.links.borrow() {
            c.set_links(w, links);
        }
        save(w, st);
        let typing = !text.trim().is_empty() && w.focus.map(|f| f.1) == Some(c.field.get());
        writing(w, st, typing);
    }
    follow(w, st, &text, caret);
}

/// How often the agent hears that the person is still writing.
const WRITING_EVERY_NS: u64 = 3_000_000_000;

/// Tells the agent the person writes (at most every 3 s) or stopped (once).
fn writing(w: &mut World, st: &Rc<St>, on: bool) {
    let c = &st.composer;
    let last = c.writing.get();
    let now = w.now_ns.max(1);
    if on && last != 0 && now.saturating_sub(last) < WRITING_EVERY_NS {
        return;
    }
    if !on && last == 0 {
        return;
    }
    let Some(agent) = w.peek(st.agent).flatten() else {
        return;
    };
    c.writing.set(if on { now } else { 0 });
    agent.writing(w, on);
}

/// Opens, moves or closes the mention picker for the word at the caret (T56).
fn follow(w: &mut World, st: &Rc<St>, text: &Arc<str>, caret: usize) {
    let c = &st.composer;
    let field = c.field.get();
    let focused = w.focus.map(|f| f.1) == Some(field);
    let composing = w.fields.get(&field).is_some_and(|f| f.field.is_composing());
    let private = w.untrack(|w| w.read(st.private));
    if !focused || composing || private {
        close_picker(w, st);
        return;
    }
    if c.dismissed
        .borrow()
        .as_ref()
        .is_some_and(|(t, k)| t == text && *k == caret)
    {
        return;
    }
    c.dismissed.borrow_mut().take();
    let at = mentions::query_at(text, caret, &c.links.borrow());
    let Some(range) = at else {
        close_picker(w, st);
        return;
    };
    let word: String = text[range.start + 1..range.end].to_string();
    if c.asked.borrow().as_deref() != Some(word.as_str()) {
        unsubscribe(w, c.msub);
        let fields: Vec<FieldId> = [st.f.slug, st.f.head].into_iter().flatten().collect();
        w.subscribe(
            c.msub,
            BoardQuery::Mentions {
                text: word.as_str().into(),
            }
            .to_query(),
            SubDemand {
                live: true,
                window: 0..mentions::OPTIONS,
                fields: fields.into(),
                keys_only: false,
            },
        );
        *c.asked.borrow_mut() = Some(word);
        w.set(c.pick, 0);
    }
    w.set(c.mention, Some((range.start, range.end)));
}

fn close_picker(w: &mut World, st: &St) {
    let c = &st.composer;
    c.asked.borrow_mut().take();
    if w.peek(c.mention).flatten().is_some() {
        w.set(c.mention, None);
    }
    unsubscribe(w, c.msub);
}

/// The options of the mention search: (Record, short name, title).
fn options(w: &mut World, st: &St) -> Vec<(RecordId, Arc<str>, Arc<str>)> {
    let sub = st.composer.msub;
    let keys: Vec<RowKey> = w
        .sub_keys(sub)
        .into_iter()
        .take(mentions::OPTIONS as usize)
        .collect();
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter()
        .map(|k| {
            let r = recs.get(&k).copied().unwrap_or(k);
            (r, st.text(w, r, st.f.slug), st.text(w, r, st.f.head))
        })
        .collect()
}

/// Where the search stands (T57): "" once options arrived.
fn search_state(w: &mut World, st: &St) -> Option<&'static str> {
    let sub = st.composer.msub;
    w.sub_keys(sub);
    let s = w.store.subs.get(&sub)?;
    Some(if s.closed.is_some() {
        "Record search is disconnected."
    } else if s.rev == 0 {
        "Searching Records…"
    } else if s.keys.is_empty() {
        "No matching Records"
    } else {
        ""
    })
}

/// The picker (T57, T58): "@{short name, else id} · {title}" per option, the selected one marked
/// "› " on an accent border; a click takes any.
fn picker(w: &mut World, slot: NodeIdx, st: &Rc<St>) {
    let s = st.clone();
    w.effect(move |w| {
        if w.get(s.composer.mention).is_none() {
            return;
        }
        let list = w.node(
            slot,
            NodeKind::Box,
            LayoutStyle {
                max: [f32::INFINITY, 260.0],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .pad(4.0)
                    .gap(2.0)
                    .clip()
            },
            Visual {
                fill: kit::BACKGROUND,
                border: 1.0,
                border_colour: kit::ACCENT,
                radius: 0.0,
                shadow: None,
            },
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("Record picker".into()),
                ..Default::default()
            },
        );
        let state = search_state(w, &s).unwrap_or("Searching Records…");
        if !state.is_empty() {
            let n = kit::label(w, list, 12.0, kit::INK, state);
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Record search".into()),
                    value: Some(state.into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
        }
        let pick = w.get(s.composer.pick) as usize;
        for (i, (r, slug, head)) in options(w, &s).into_iter().enumerate() {
            let name = format!(
                "@{} · {head}",
                if slug.is_empty() {
                    r.to_string()
                } else {
                    slug.to_string()
                }
            );
            let shown = if i == pick {
                format!("› {name}")
            } else {
                name.clone()
            };
            let s2 = s.clone();
            let b = kit::button(w, list, &shown, move |w| take(w, &s2, i));
            // A press keeps the keyboard in the message: taking it would close the suggestions
            // before the release reaches the choice (the keyboard picks from the field).
            w.rows.handlers.entry(b).or_default().focusable = false;
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(name.into()),
                    selected: Some(i == pick),
                    ..Default::default()
                },
            );
            w.set_visual(b, Visual::NONE);
        }
    });
}

/// Takes option `i` (T60): the word (and one space after it) becomes "@name ", the caret goes
/// after it, the field keeps the keyboard, nothing is sent.
fn take(w: &mut World, st: &Rc<St>, i: usize) {
    let c = &st.composer;
    let Some((start, caret)) = w.peek(c.mention).flatten() else {
        return;
    };
    let Some((record, slug, head)) = w.untrack(|w| options(w, st)).into_iter().nth(i) else {
        return;
    };
    let field = c.field.get();
    let text: String = w.field_text(field).unwrap_or("").to_string();
    let mut end = caret.min(text.len());
    end += text[end..]
        .chars()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '-' || *ch == '_')
        .map(char::len_utf8)
        .sum::<usize>();
    if text[end..].starts_with(' ') {
        end += 1;
    }
    let label = mentions::inserted(&slug, &head, record);
    let insert = format!("{label} ");
    let new_text = format!("{}{insert}{}", &text[..start], &text[end..]);
    let delta = insert.len() as isize - (end - start) as isize;
    let mut links: Vec<Link> = c
        .links
        .borrow()
        .iter()
        .filter(|l| l.range.end <= start || l.range.start >= end)
        .cloned()
        .collect();
    for l in links.iter_mut().filter(|l| l.range.start >= end) {
        l.range =
            (l.range.start as isize + delta) as usize..(l.range.end as isize + delta) as usize;
    }
    links.push(Link {
        range: start..start + label.len(),
        record,
    });
    links.sort_by_key(|l| l.range.start);
    *c.last.borrow_mut() = Arc::from(new_text.as_str());
    c.set_links(w, links);
    {
        let World {
            fields, text: sys, ..
        } = &mut *w;
        if let Some(fs) = fields.get_mut(&field) {
            let _ = fs.field.apply_splice(sys, start, end - start, &insert);
        }
    }
    *c.dismissed.borrow_mut() = Some((Arc::from(new_text.as_str()), start + insert.len()));
    close_picker(w, st);
    w.field_changed(field);
    save(w, st);
}

/// Keys on the field before its own editing (T36, T59, T45).
fn key(w: &mut World, st: &Rc<St>, field: NodeIdx, ks: u32, mods: Mods, repeat: bool) -> bool {
    let c = &st.composer;
    let open = w.peek(c.mention).flatten().is_some();
    match ks {
        keysym::RETURN | KP_ENTER => {
            if open {
                let n = w.untrack(|w| options(w, st)).len();
                if n > 0 {
                    take(w, st, w.peek(c.pick).unwrap_or(0) as usize);
                    return true;
                }
                let state = w.untrack(|w| search_state(w, st));
                if state.is_some_and(|s| s == "Searching Records…") {
                    return true;
                }
                close_picker(w, st);
            }
            if mods.has(Mods::CTRL) || mods.has(Mods::ALT) || mods.has(Mods::SUPER) {
                return true;
            }
            if mods.has(Mods::SHIFT) {
                return false;
            }
            if repeat || w.fields.get(&field).is_some_and(|f| f.field.is_composing()) {
                return true;
            }
            send(w, st);
            true
        }
        keysym::DOWN | keysym::UP if open => {
            let n = w.untrack(|w| options(w, st)).len() as u32;
            if n > 0 {
                let p = w.peek(c.pick).unwrap_or(0);
                w.set(
                    c.pick,
                    if ks == keysym::DOWN {
                        (p + 1) % n
                    } else {
                        (p + n - 1) % n
                    },
                );
            }
            true
        }
        keysym::ESCAPE if open => {
            let (text, caret) = w
                .untrack(|w| w.field_value(field))
                .unwrap_or_else(|| (Arc::from(""), 0));
            *c.dismissed.borrow_mut() = Some((text, caret));
            close_picker(w, st);
            true
        }
        keysym::ESCAPE if w.peek(c.tools).unwrap_or(false) => {
            w.set(c.tools, false);
            w.set_focus(Some(c.tools_button.get()));
            true
        }
        _ => false,
    }
}

/// Send (T37–T41 changed, T62, T65): the message shows at once as "Sending…" and the field
/// empties; a blank message with nothing attached is not sent.
pub(super) fn send(w: &mut World, st: &Rc<St>) {
    let c = &st.composer;
    let field = c.field.get();
    let text: Arc<str> = w
        .field_text(field)
        .map(Arc::from)
        .unwrap_or_else(|| Arc::from(""));
    let Some(thread) = w.peek(st.shown).flatten() else {
        return;
    };
    let attached = w.peek(c.parts).unwrap_or_default();
    if text.trim().is_empty() && attached.is_empty() {
        return;
    }
    if !w.peek(c.loading).unwrap_or_default().is_empty() {
        w.set(
            c.note,
            Arc::from("Wait for the selected files to finish loading."),
        );
        return;
    }
    if !w.operation_allowed(OP_SEND) {
        w.set(c.note, Arc::from("Sending is not available in this step"));
        return;
    }
    let command = text.trim();
    if matches!(command, "/login" | "/connect" | "/stop-all")
        && attached.is_empty()
        && !w.peek(c.literal).unwrap_or(false)
        && let Some(agent) = w.peek(st.agent).flatten()
    {
        writing(w, st, false);
        if command == "/stop-all" {
            agent.stop_all(w);
        } else {
            agent.connect(w);
        }
        kit::set_field_text(w, field, "");
        return;
    }
    let links = c.links.borrow().clone();
    if links.len() > mentions::MAX_MENTIONS {
        w.set(c.note, Arc::from("Use at most 16 mentions in one message."));
        return;
    }
    let literal = w.peek(c.literal).unwrap_or(false) && !w.untrack(|w| w.read(st.private));
    let mut all = attached.clone();
    if literal {
        all.insert(0, Part::Text(text.clone()));
    }
    if let Err(m) = parts::check(&all) {
        w.set(c.note, Arc::from(m));
        return;
    }
    let action = if links.is_empty() && all.is_empty() {
        Action::CreateMessage {
            thread,
            body: text.clone(),
        }
    } else {
        let mentions = if literal {
            Vec::new()
        } else {
            links
                .iter()
                .map(|l| (l.range.start as u32, l.range.end as u32, l.record))
                .collect()
        };
        Action::PostMessage {
            thread,
            body: if literal { Arc::from("") } else { text.clone() },
            mentions,
            parts: all.iter().map(Part::sent).collect(),
            literal,
        }
    };
    if let Some(agent) = w.peek(st.agent).flatten() {
        agent.workspace_turn(w, false);
    }
    writing(w, st, false);
    let id = st.outbox.send(w, action);
    let mut v = w.peek(st.sending).unwrap_or_default();
    v.push(Sending {
        id,
        thread,
        draft: Draft {
            text,
            links,
            parts: attached,
        },
    });
    w.set(st.sending, v);
    *c.last.borrow_mut() = Arc::from("");
    c.set_links(w, Vec::new());
    w.set(c.parts, Vec::new());
    let _ = st.drafts.put(w, thread, Draft::default());
    close_picker(w, st);
    kit::set_field_text(w, field, "");
    w.set(c.note, Arc::from(""));
    w.report_operation(st.item, OP_SEND);
}

/// A refused send (T37 changed): its text and attached items come back before what was typed
/// meanwhile, with "Not sent: {reason}"; into the thread's draft when another thread is shown.
pub(super) fn returned(w: &mut World, st: &Rc<St>, x: &Sending, reason: &str) {
    let c = &st.composer;
    let note = Arc::from(format!("Not sent: {reason}"));
    let current = if c.holds.get() == Some(x.thread) {
        Draft {
            text: c.last.borrow().clone(),
            links: c.links.borrow().clone(),
            parts: w.peek(c.parts).unwrap_or_default(),
        }
    } else {
        st.drafts.get(x.thread)
    };
    let joined = join(&x.draft, &current);
    if c.holds.get() == Some(x.thread) {
        *c.last.borrow_mut() = joined.text.clone();
        c.set_links(w, joined.links.clone());
        w.set(c.parts, joined.parts.clone());
        kit::set_field_text(w, c.field.get(), &joined.text);
    }
    let _ = st.drafts.put(w, x.thread, joined);
    w.set(c.note, note);
}

/// A returned draft followed by what was typed meanwhile (a space between).
fn join(back: &Draft, typed: &Draft) -> Draft {
    if typed.is_empty() {
        return back.clone();
    }
    let sep = if back.text.is_empty() || typed.text.is_empty() {
        ""
    } else {
        " "
    };
    let shift = back.text.len() + sep.len();
    let mut links = back.links.clone();
    links.extend(typed.links.iter().map(|l| Link {
        range: l.range.start + shift..l.range.end + shift,
        record: l.record,
    }));
    let mut parts = back.parts.clone();
    parts.extend(typed.parts.iter().cloned());
    Draft {
        text: Arc::from(format!("{}{sep}{}", back.text, typed.text)),
        links,
        parts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_returned_draft_goes_before_what_was_typed_and_keeps_its_links() {
        let back = Draft {
            text: "Hi @ana".into(),
            links: vec![Link {
                range: 3..7,
                record: 1,
            }],
            parts: vec![Part::Text("x".into())],
        };
        let typed = Draft {
            text: "@bo ok".into(),
            links: vec![Link {
                range: 0..3,
                record: 2,
            }],
            parts: Vec::new(),
        };
        let j = join(&back, &typed);
        assert_eq!(&*j.text, "Hi @ana @bo ok");
        assert_eq!(
            j.links,
            [
                Link {
                    range: 3..7,
                    record: 1
                },
                Link {
                    range: 8..11,
                    record: 2
                }
            ]
        );
        assert_eq!(j.parts.len(), 1);
        assert_eq!(join(&back, &Draft::default()), back);
    }
}

/// The composer's parts in a thread shown alone (Fiote's conversation, Fiote.md: Composer and
/// Look): a field with a quiet edge and "Message…" until something is typed, + and Send as
/// icons of at least 30 px, Send the one accent; nothing takes room while it is empty.
pub(super) mod single {
    use lince_content::reactive::RtExt;
    use lince_content::rows::{NodeIdx, NodeKind};
    use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
    use lince_content::world::World;
    use lince_controls::icon::{self, Icon};
    use lince_controls::look;
    use lince_controls::theme::Token;
    use std::sync::Arc;

    /// The name of **+**.
    pub const ADD: &str = "Add to message";
    /// The message field's padding (Fiote's fields): 10 at the sides, 6 above and below.
    pub const FIELD_PAD: [f32; 4] = [10.0, 6.0, 10.0, 6.0];
    /// Secondary ink: the Sand background thirteen fifteenths of the way to Ink (Fiote's).
    const SECONDARY: u32 = look::mixed(Token::SandBackground, Token::Ink, 13);
    /// A placeholder's ink (Fiote's Settings' `PLACEHOLDER`): two thirds of the way to Ink, apart
    /// from typed text and still 3:1 on the page.
    const PLACEHOLDER: u32 = look::mixed(Token::SandBackground, Token::Ink, 10);
    /// A field's edge at rest (Fiote's, 3:1 on the page): the keyboard's focus ring is the accent.
    const QUIET_EDGE: u32 = look::mixed(Token::SandBackground, Token::Ink, 9);
    /// Under the pointer: a neutral tint, never the accent.
    const HOVER: u32 = look::mixed(Token::SandBackground, Token::Ink, 2);
    /// Send with nothing to send: a neutral ground under its secondary arrow.
    const IDLE_SEND: u32 = look::mixed(Token::SandBackground, Token::Ink, 3);

    /// The message field's look: a quiet hairline and the controls' roundness.
    /// The one height of Fiote's one-line fields in the item of node `at` (Settings'
    /// `value_height`): a line of 16 px field text with its padding and edge at the theme's
    /// text size and padding, never under 34. 34 at the default sizes.
    pub fn field_height(w: &World, at: NodeIdx) -> f32 {
        let theme = w.theme_of(w.rows.item[at as usize]);
        let (font, pad) = (theme.font(), theme.padding());
        let line = look::INPUT * font * look::INPUT_LINE_HEIGHT;
        (line + 2.0 * (FIELD_PAD[1] * pad + theme.length(look::EDGE)))
            .max(34.0)
            .ceil()
    }

    /// The message's text: 16 px on the shared line height, as Fiote's own fields, so the field is
    /// exactly its 34 px at the base text size.
    pub fn field_text() -> TextStyle {
        TextStyle {
            line_height: look::LINE_HEIGHT,
            ..crate::kit::text(16.0, crate::kit::INK)
        }
    }

    pub fn field_visual() -> Visual {
        Visual {
            fill: 0,
            border: look::EDGE,
            border_colour: QUIET_EDGE,
            radius: look::RADIUS,
            shadow: None,
        }
    }

    /// Field `field`'s placeholder, `said` in placeholder ink where its text starts while it is
    /// empty. It sits above the field's scroll area, matches the padding and
    /// edge width and lets a press reach the field.
    pub fn placeholder(
        w: &mut World,
        holder: NodeIdx,
        field: NodeIdx,
        said: &str,
        style: TextStyle,
        pad: [f32; 4],
    ) {
        let said: Arc<str> = said.into();
        let hint = w.bound_label(
            holder,
            LayoutStyle {
                padding: pad,
                ..LayoutStyle::default().w(Sizing::Fill(1.0)).clip()
            },
            TextStyle {
                colour: PLACEHOLDER,
                ..style
            },
            move |w| {
                if w.field_value(field).is_none_or(|(t, _)| t.is_empty()) {
                    said.clone()
                } else {
                    Arc::from("")
                }
            },
        );
        w.set_visual(
            hint,
            Visual {
                border: look::EDGE,
                ..Visual::NONE
            },
        );
    }

    /// An icon button with no edge: `icon` 18 px in a 30 px square, named and tooltipped `name`.
    pub fn icon(
        w: &mut World,
        parent: NodeIdx,
        icon: Icon,
        name: &str,
        f: impl Fn(&mut World) + 'static,
    ) -> NodeIdx {
        let b = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::row()
                .fixed(30.0, 30.0)
                .align(Align::Centre, Align::Centre),
            Visual::NONE,
        );
        icon::glyph(w, b, icon, 18.0, look::INK);
        look::make_button(w, b, Some(name.into()), f);
        look::tip(w, b, name, false);
        look::hover_visual(
            w,
            b,
            Visual::NONE,
            Visual {
                fill: HOVER,
                radius: look::RADIUS,
                ..Visual::NONE
            },
        );
        b
    }

    /// Send: "↑" on the accent, a 30 px circle, the composer's one main button.
    pub fn send(w: &mut World, parent: NodeIdx, f: impl Fn(&mut World) + 'static) -> NodeIdx {
        let b = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::row()
                .fixed(30.0, 30.0)
                .align(Align::Centre, Align::Centre),
            Visual {
                fill: look::ACCENT,
                radius: 15.0,
                ..Visual::NONE
            },
        );
        look::make_button(w, b, Some("Send".into()), f);
        look::tip(w, b, "Send · Enter", false);
        b
    }

    /// Send `b`'s look as `ready` says (tracked): the accent with something to send, else a
    /// muted circle with a secondary arrow, which reads as having nothing to do.
    pub fn send_state(w: &mut World, b: NodeIdx, ready: impl Fn(&mut World) -> bool + 'static) {
        let ready = w.memo(ready);
        w.effect(move |w| {
            let on = w.read(ready);
            w.set_visual(
                b,
                Visual {
                    fill: if on { look::ACCENT } else { IDLE_SEND },
                    radius: 15.0,
                    ..Visual::NONE
                },
            );
            w.untrack(|w| {
                w.label(
                    b,
                    LayoutStyle::default(),
                    TextStyle {
                        face: 0,
                        size: 18.0,
                        line_height: 1.0,
                        colour: if on { look::SURFACE } else { SECONDARY },
                    },
                    "↑",
                );
            });
        });
    }

    /// Node `n` takes no room while `empty` says so.
    pub fn collapse(w: &mut World, n: NodeIdx, empty: impl Fn(&mut World) -> bool + 'static) {
        w.effect(move |w| {
            let gone = empty(w);
            w.untrack(|w| {
                let l = LayoutStyle::default().w(Sizing::Fill(1.0));
                w.set_layout(
                    n,
                    if gone {
                        l.h(Sizing::Fixed(0.0)).clip()
                    } else {
                        l
                    },
                );
            });
        });
    }
}
