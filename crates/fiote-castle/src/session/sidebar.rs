//! The sidebar (Fiote.md, Frame): Search and New thread on one line, then the threads that need
//! the person, the pinned ones and the recent ones, and Settings at the bottom. In Settings it is
//! the way back to the thread and the sections. Rows are list rows: only the visible ones are
//! built, and each one draws again only when its own thread changed.
use super::*;
use lince_content::{
    list::{ListDef, RowBuilder},
    reactive::Memo,
    style::Align,
    text::{face_bits, keys::keysym},
    vocab::Mods,
};
use lince_controls::icon::Icon;

/// How many threads the sidebar asks for at once.
const LIMIT: usize = 200;
/// A thread row's height: two lines beside a 24 px face (Fiote.md, Parts: Row).
const ROW_H: f32 = 44.;

/// One line of the threads' list.
#[derive(Clone, PartialEq)]
enum Entry {
    Heading(Arc<str>),
    Thread(Row),
}

/// What the sidebar's run answered: its rows, unless the pointer is over the list and they would
/// move under it; then they wait until it leaves.
struct Arrival {
    hovered: Cell<bool>,
    waiting: RefCell<Option<Rc<Vec<Row>>>>,
    /// The query the shown rows answer, as sent.
    answers: RefCell<String>,
}

fn order(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.thread.as_str()).collect()
}

/// Whether arriving rows wait for the pointer to leave the list: only a new answer to the query
/// the shown rows answer, when the pointer is over them and they would move under it. The answer
/// to a changed query (a filter set or cleared, a search) shows at once: the person asked for
/// it; so does any answer while nothing is listed.
fn held(hovered: bool, same_query: bool, now: &[Row], next: &[Row]) -> bool {
    hovered && same_query && !now.is_empty() && order(now) != order(next)
}

/// Takes a `ThreadList` status that answers `query`, the query as sent.
fn take(p: &Rc<Panel>, w: &mut World, arrival: &Arrival, query: &str, s: &Value) {
    let list = &s["thread_list"];
    if list.is_null() {
        return;
    }
    p.know_me(w, list);
    let mut rows: Vec<Row> = serde_json::from_value(list["rows"].clone()).unwrap_or_default();
    // A pin sent and not yet in this answer still shows; one the answer has is done.
    p.pins.borrow_mut().retain(|thread, pinned| {
        match rows.iter_mut().find(|r| r.thread == *thread) {
            Some(r) if r.pinned != *pinned => {
                r.pinned = *pinned;
                true
            }
            _ => false,
        }
    });
    let total = list["total"].as_u64().unwrap_or(rows.len() as u64) as usize;
    w.set(p.total, total);
    let proteins: Vec<(String, String)> = array(&list["proteins"])
        .iter()
        .map(|v| (text(v, "id").to_owned(), text(v, "title").to_owned()))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    w.set(p.proteins, Rc::new(proteins));
    w.set(p.listed, true);
    let rows = Rc::new(rows);
    let now = w.peek(p.rows).unwrap_or_default();
    let same_query = *arrival.answers.borrow() == query;
    if held(arrival.hovered.get(), same_query, &now, &rows) {
        arrival.waiting.replace(Some(rows));
        return;
    }
    // What waited answered this query or an older one: these rows replace it.
    arrival.waiting.take();
    if !same_query {
        arrival.answers.replace(query.to_owned());
    }
    // The shown thread got new messages while it is open: they are read.
    let shown = p.thread.borrow().clone();
    if w.peek(p.page) == Some(Page::Conversation)
        && let Some(row) = rows.iter().find(|r| r.thread == shown)
    {
        if row.unread && *p.marking.borrow() != shown {
            p.mark(w, &shown, None);
        } else if !row.unread {
            p.marking.borrow_mut().clear();
        }
    }
    w.set(p.rows, rows);
}

/// When `at` (RFC 3339) was: the time today, the weekday this week, else the day and month.
fn when(at: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(at) else {
        return String::new();
    };
    let t = t.with_timezone(&chrono::Local);
    let now = chrono::Local::now();
    if t.date_naive() == now.date_naive() {
        t.format("%H:%M").to_string()
    } else if (now - t).num_days() < 7 {
        t.format("%a").to_string()
    } else {
        t.format("%-d %b").to_string()
    }
}

fn activity_line(r: &Row, at: &str) -> String {
    if let Some(talk) = r.talking() {
        talk
    } else if r.words.is_empty() {
        r.source_title.clone()
    } else if r.activity() == "stopped" && r.words.strip_prefix("Stopped · ") == Some(at) {
        // The title line already shows this minute. Keep a different stop
        // time, including when the title shows a weekday instead.
        "Stopped".into()
    } else {
        r.said()
    }
}

/// A row's accessible name (Fiote.md, Activity at a glance): its title, what happens now in words
/// (or its Record when nothing does), a new reply, and when: "Plan · Research asks you · 10:42".
/// Words, not only bold and the faces' marks.
fn spoken(r: &Row, title: &str, second: &str, at: &str) -> String {
    let needs = needs_you(r.activity());
    let mut parts: Vec<&str> = vec![title];
    if needs && r.words.is_empty() {
        parts.push("Needs you");
    }
    if !second.is_empty() {
        parts.push(second);
    }
    if r.unread && !needs {
        parts.push("New reply");
    }
    if !at.is_empty() {
        parts.push(at);
    }
    parts.join(" · ")
}

/// The lines of the list: the threads that need the person (only when some do), the pinned
/// ones, then the rest, under their Records' titles when grouped.
fn entries(rows: &[Row], group: bool) -> Vec<Entry> {
    let out = grouped(rows, group);
    // A side thread goes right under the thread it was delegated from, when that one is listed.
    let listed = |id: &str| {
        out.iter()
            .any(|e| matches!(e, Entry::Thread(r) if r.thread == id))
    };
    let (side, mut main): (Vec<Entry>, Vec<Entry>) = out.iter().cloned().partition(|e| {
        matches!(e, Entry::Thread(r) if r.parent_thread.as_deref().is_some_and(|p| p != r.thread && listed(p)))
    });
    let mut at = 0;
    while at < main.len() {
        if let Entry::Thread(parent) = &main[at] {
            let id = parent.thread.clone();
            let under: Vec<Entry> = side
                .iter()
                .filter(|e| {
                    matches!(e, Entry::Thread(r) if r.parent_thread.as_deref() == Some(id.as_str()))
                })
                .cloned()
                .collect();
            let n = under.len();
            main.splice(at + 1..at + 1, under);
            at += n;
        }
        at += 1;
    }
    main
}

/// [`entries`] before side threads move under their parents.
fn grouped(rows: &[Row], group: bool) -> Vec<Entry> {
    let needs: Vec<&Row> = rows.iter().filter(|r| needs_you(r.activity())).collect();
    let pinned: Vec<&Row> = rows
        .iter()
        .filter(|r| r.pinned && !needs_you(r.activity()))
        .collect();
    let mut recent: Vec<&Row> = rows
        .iter()
        .filter(|r| !r.pinned && !needs_you(r.activity()))
        .collect();
    let mut out = Vec::new();
    for (name, list) in [("Needs you", &needs), ("Pinned", &pinned)] {
        if !list.is_empty() {
            out.push(Entry::Heading(name.into()));
            out.extend(list.iter().map(|r| Entry::Thread((*r).clone())));
        }
    }
    if recent.is_empty() {
        return out;
    }
    if !group {
        out.push(Entry::Heading("Recent".into()));
        out.extend(recent.into_iter().map(|r| Entry::Thread(r.clone())));
        return out;
    }
    recent.sort_by(|a, b| a.source_title.cmp(&b.source_title));
    let mut last: Option<&str> = None;
    for r in recent {
        if last != Some(r.source_title.as_str()) {
            let name = if r.source_title.is_empty() {
                "Fiote threads"
            } else {
                r.source_title.as_str()
            };
            out.push(Entry::Heading(name.into()));
            last = Some(r.source_title.as_str());
        }
        out.push(Entry::Thread(r.clone()));
    }
    out
}

/// The threads' sidebar under `side`.
pub(super) fn threads(p: &Rc<Panel>, w: &mut World, side: NodeIdx) {
    let top = w.node(
        side,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let query = p.query;
    let initial = w.peek(query).unwrap_or_default().search;
    let holder = holder(w, top);
    let pad = FIELD_PAD;
    let layout = settings::parts::field_layout(w, holder);
    let search = look::input(w, holder, layout, "Search", &initial, 256);
    follow_height(w, search, layout);
    w.set_visual(
        search,
        Visual {
            border_colour: SIDE_EDGE,
            ..field_look()
        },
    );
    placeholder(w, holder, search, "Search", look::input_text(), pad);
    w.rows.handlers.entry(search).or_default().tooltip = Some("Search threads · Ctrl+F".into());
    p.search.set(search);
    if p.refocus.get() == Refocus::Search {
        p.refocus.set(Refocus::Nothing);
        w.set_focus(Some(search));
    }
    let panel = p.clone();
    let new = icon_plain(w, top, Icon::Plus, "New thread", move |w| panel.open_new(w));
    w.rows.handlers.entry(new).or_default().tooltip = Some("New thread · Ctrl+N".into());
    w.effect(move |w| {
        let typed = w
            .field_value(search)
            .map(|(t, _)| t.trim().to_owned())
            .unwrap_or_default();
        w.untrack(|w| {
            let mut q = w.peek(query).unwrap_or_default();
            if q.search != typed {
                q.search = typed;
                w.set(query, q);
            }
        });
    });
    filters(p, w, side, search);
    let arrival = Rc::new(Arrival {
        hovered: Cell::new(false),
        waiting: RefCell::new(None),
        answers: RefCell::new(String::new()),
    });
    run(p, w, &arrival);
    list(p, w, side, &arrival);
    let panel = p.clone();
    plain(w, side, "Settings", move |w| {
        let section = panel.section.get();
        panel.open_page(w, Page::Settings(section));
    });
}

/// The run that keeps the rows current while the sidebar lives.
fn run(p: &Rc<Panel>, w: &mut World, arrival: &Rc<Arrival>) {
    let panel = p.clone();
    let arrival = arrival.clone();
    let shown = p.shown(w);
    w.effect(move |w| {
        let mut query = Query {
            limit: LIMIT,
            offset: 0,
            ..w.get(panel.query)
        };
        // Hidden, the list asks for nothing; shown again, it reads once more.
        if !w.read(shown) {
            return;
        }
        // This workspace: the Records placed where the person is now, read each time it asks.
        if query.workspace.is_some() {
            query.workspace = Some(w.untrack(workspace_records));
        }
        let Ok(body) = serde_json::to_string(&query) else {
            return;
        };
        let id = w.run(Some(panel.item), None, &format!("{THREADS}{body}"));
        // Each query has its own run, and only this run's answers are taken: an answer to a
        // query left behind never lands. Rows held for an older query are dropped.
        if *arrival.answers.borrow() != body {
            arrival.waiting.take();
        }
        let (p, arrival) = (panel.clone(), arrival.clone());
        w.effect(move |w| {
            let state = w.run_state(id);
            w.untrack(|w| match state {
                Some(RunState::Running(progress)) => {
                    if let Some(status) = progress
                        .partial
                        .as_ref()
                        .and_then(|r| r.get::<Arc<Status>>())
                    {
                        let status = status.clone();
                        take(&p, w, &arrival, &body, &status.visible);
                    }
                }
                Some(RunState::Failed(e)) => w.set(p.status, e),
                _ => (),
            });
        });
        w.on_cleanup(move |w| w.forget_run(id));
    });
}

/// How the keyboard moves in the list: its lines, the list, and the thread whose row is the
/// list's one place in the Tab order (the cursor while it is listed, else the first).
struct Nav {
    lines: Memo<Vec<Entry>>,
    list: Cell<NodeIdx>,
    stop: Memo<String>,
}

/// The threads of `lines`, with their lines' indices.
fn listed(lines: &[Entry]) -> Vec<(usize, &str)> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e {
            Entry::Thread(r) => Some((i, r.thread.as_str())),
            Entry::Heading(_) => None,
        })
        .collect()
}

/// Moves the keyboard `by` threads from thread `from` (Up, Down, Home, End): to its row when
/// it is built, else once it is, the list scrolled to it.
fn step(p: &Rc<Panel>, w: &mut World, nav: &Nav, from: &str, by: isize) -> bool {
    let lines = w.untrack(|w| w.read(nav.lines));
    let threads = listed(&lines);
    let Some(at) = threads.iter().position(|(_, t)| *t == from) else {
        return false;
    };
    let to = (at as isize + by).clamp(0, threads.len() as isize - 1) as usize;
    let (index, id) = threads[to];
    w.set(p.cursor, id.to_owned());
    w.list_scroll_to(nav.list.get(), index as u32);
    let built = p.built.borrow().get(id).copied();
    match built.filter(|n| w.rows.is_live(*n)) {
        Some(n) => w.set_focus(Some(n)),
        None => {
            p.want_row.replace(Some(id.to_owned()));
        }
    }
    true
}

/// The list of threads: headings and rows, only the visible ones built.
fn list(p: &Rc<Panel>, w: &mut World, side: NodeIdx, arrival: &Rc<Arrival>) {
    let (rows, query) = (p.rows, p.query);
    // A local desktop decision is visible only to this computer. Keep its
    // indication out of the shared thread state and hold moves on hover.
    let item = p.item;
    let hovered = w.signal(false);
    let requests = w.signal(Vec::new());
    if let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>() {
        w.effect(move |w| {
            if !w.get(hovered) {
                let next = (grants.pending)(w, item);
                w.set(requests, next);
            }
        });
    }
    let lines = w.memo(move |w| {
        let group = w.get(query).group;
        let mut rows = w.get(rows);
        // Mark every face, leaving the oldest request's name on the row
        // to match the decision currently offered above the message.
        for (thread, record) in w.get(requests).into_iter().rev() {
            if let Some(row) = Rc::make_mut(&mut rows)
                .iter_mut()
                .find(|r| r.thread == thread)
                && let Some(who) = row.participants.iter_mut().find(|p| p.id == record)
            {
                who.activity = "asked".into();
                row.words = format!("{} asks for access", who.name);
            }
        }
        entries(&rows, group)
    });
    let cursor = p.cursor;
    let stop = w.memo(move |w| {
        let cursor = w.get(cursor);
        let lines = w.read(lines);
        let threads = listed(&lines);
        if threads.iter().any(|(_, t)| *t == cursor) {
            cursor
        } else {
            threads
                .first()
                .map(|(_, t)| (*t).to_owned())
                .unwrap_or_default()
        }
    });
    let nav = Rc::new(Nav {
        lines,
        list: Cell::new(lince_content::rows::NIL),
        stop,
    });
    let (panel, keys) = (p.clone(), nav.clone());
    let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
        let entry = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.read(lines).get(i).cloned()
        });
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.)),
            Visual::NONE,
        );
        let (p, nav) = (panel.clone(), keys.clone());
        w.effect(move |w| {
            let Some(entry) = w.read(entry) else { return };
            w.untrack(|w| match entry {
                Entry::Heading(name) => heading(w, row, &name),
                Entry::Thread(r) => thread(&p, w, row, &r, &nav),
            });
        });
        row
    });
    let list = w.list(
        side,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        Visual::NONE,
        ListDef {
            count: 0,
            row_h: ROW_H,
            estimate: None,
        },
        build,
    );
    nav.list.set(list);
    let loaded = p.listed;
    w.effect(move |w| {
        let lines = w.read(lines);
        let n = lines.len() as u32;
        let threads = listed(&lines).len();
        // Until the list's first answer it does not claim to be empty.
        let said = if w.get(loaded) {
            format!("{threads} thread{}", if threads == 1 { "" } else { "s" })
        } else {
            "Loading threads".to_owned()
        };
        w.untrack(|w| {
            w.set_list_count(list, n);
            w.semantics(
                list,
                Semantics {
                    role: Role::List,
                    name: Some("Threads".into()),
                    value: Some(said.into()),
                    ..Default::default()
                },
            );
        });
    });
    let (p, arrival) = (p.clone(), arrival.clone());
    w.on_hover(list, move |w, _, over| {
        arrival.hovered.set(over);
        w.set(hovered, over);
        if !over && let Some(rows) = arrival.waiting.take() {
            w.set(p.rows, rows);
        }
    });
}

/// A section's name over its rows (Needs you, Pinned, Recent, a Record's title).
fn heading(w: &mut World, row: NodeIdx, name: &str) {
    let n = w.label(
        row,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .pad_xy(4., 8.)
            .min_h(28.),
        look::text(look::SMALL, SECONDARY),
        name,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(name.into()),
            ..Default::default()
        },
    );
}

/// One thread: its faces, title and time, and one line of words or its Record's title; the
/// shown one has a slim accent bar at its left edge. A thread that needs the person or has a new
/// reply has its title in bold.
fn thread(p: &Rc<Panel>, w: &mut World, row: NodeIdx, r: &Row, nav: &Rc<Nav>) {
    // A side thread sits indented under the thread it was delegated from.
    let indent = if r.parent_thread.is_some() { 16. } else { 0. };
    let line = w.node(
        row,
        NodeKind::Box,
        LayoutStyle {
            padding: [indent, 0., 8., 0.],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fixed(ROW_H))
                .gap(8.)
                .align(Align::Start, Align::Centre)
        },
        Visual::NONE,
    );
    let bar = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fixed(2.))
            .h(Sizing::Fill(1.)),
        Visual::NONE,
    );
    // Not the person themself, unless they are alone here.
    let me = w.peek(p.me).unwrap_or_default();
    let others: Vec<Person> = r
        .participants
        .iter()
        .filter(|x| me.is_empty() || x.id != me)
        .cloned()
        .collect();
    let shown = if others.is_empty() {
        &r.participants
    } else {
        &others
    };
    let faces = faces::stack(p, w, line, shown, 24., 14., SIDE);
    let words = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.).clip(),
        Visual::NONE,
    );
    let first = w.node(
        words,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let attention = r.unread || needs_you(r.activity());
    if attention {
        w.node(
            first,
            NodeKind::Box,
            LayoutStyle::default().fixed(6., 6.),
            Visual {
                fill: look::ACCENT,
                radius: 3.,
                ..Visual::NONE
            },
        );
    }
    let title = if r.title.is_empty() {
        "Untitled thread"
    } else {
        r.title.as_str()
    };
    // A wrapped title used to push the activity (or source) out of the
    // 44 px row. Keep both labels to one line, with the full text still
    // available in the accessible name and tooltip.
    // A clip applies to descendants, so put it on the line, not the text.
    let one_line = |w: &mut World, parent, size: f32, colour, text: &str| {
        let layout = LayoutStyle::column().w(Sizing::Fill(1.)).clip();
        let slot = w.node(parent, NodeKind::Box, layout, Visual::NONE);
        let item = p.item;
        w.effect(move |w| {
            w.track_theme();
            let height = size * w.theme_of(item).font() * look::LINE_HEIGHT;
            w.set_layout(slot, layout.h(Sizing::Fixed(height.ceil())));
        });
        w.label(
            slot,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(size, colour),
            text,
        )
    };
    let name = one_line(w, first, look::BODY, look::INK, title);
    if attention {
        w.set_text_faces(name, Some(Arc::from([(0..title.len(), face_bits::BOLD)])));
    }
    let at = when(&r.last_activity);
    w.label(
        first,
        LayoutStyle::default(),
        look::text(look::SMALL, SECONDARY),
        &at,
    );
    let second = activity_line(r, &at);
    one_line(w, words, look::SMALL, SECONDARY, &second);
    let (source, id) = (r.source.clone().unwrap_or_default(), r.thread.clone());
    let panel = p.clone();
    look::make_button(w, line, Some(title.into()), move |w| {
        panel.open_thread(w, &source, &id);
    });
    // Under the pointer the row takes a neutral tint, and the faces' ring takes it too.
    w.on_hover(line, move |w, n, over| {
        let ground = if over { ROW_HOVER } else { SIDE };
        w.set_visual(
            n,
            Visual {
                fill: if over { ROW_HOVER } else { 0 },
                ..Visual::NONE
            },
        );
        faces::reground(w, faces, ground);
    });
    // Hover or focus shows the last message.
    let tip: Arc<str> = if r.preview.is_empty() {
        title.into()
    } else {
        format!("{title} · {}", r.preview).into()
    };
    w.rows.handlers.entry(line).or_default().tooltip = Some(tip);
    let said: Arc<str> = spoken(r, title, &second, &at).into();
    let preview: Option<Arc<str>> = (!r.preview.is_empty()).then(|| r.preview.as_str().into());
    // Up and Down move between threads, Home and End to the first and last; Enter opens.
    let (panel, keys, id) = (p.clone(), nav.clone(), r.thread.clone());
    w.rows.handlers.entry(line).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, _: bool| {
            if !bare(mods) {
                return false;
            }
            let by = match ks {
                keysym::DOWN => 1,
                keysym::UP => -1,
                keysym::HOME => isize::MIN / 2,
                keysym::END => isize::MAX / 2,
                _ => return false,
            };
            step(&panel, w, &keys, &id, by)
        },
    ));
    let id = r.thread.clone();
    p.built.borrow_mut().insert(id.clone(), line);
    if p.want_row.borrow().as_deref() == Some(id.as_str()) {
        p.want_row.take();
        w.set_focus(Some(line));
    }
    // A row built again (its thread changed or moved) keeps the keyboard it had.
    let panel = p.clone();
    w.on_cleanup(move |w| {
        let mut built = panel.built.borrow_mut();
        if built.get(&id) == Some(&line) {
            built.remove(&id);
        }
        if w.focus.map(|f| f.1) == Some(line) {
            match built.get(&id).copied() {
                Some(other) => {
                    drop(built);
                    w.set_focus(Some(other));
                }
                None => {
                    panel.want_row.replace(Some(id.clone()));
                }
            }
        }
    });
    let (panel, id, stop) = (p.clone(), r.thread.clone(), nav.stop);
    w.effect(move |w| {
        w.get(panel.conversation);
        // The shown thread keeps its bar on its own details.
        let shown = matches!(w.get(panel.page), Page::Conversation | Page::Details)
            && *panel.thread.borrow() == id;
        let tab = w.read(stop) == id;
        w.untrack(|w| {
            w.rows.handlers.entry(line).or_default().focusable = tab;
            w.set_visual(
                bar,
                Visual {
                    fill: if shown { look::ACCENT } else { 0 },
                    ..Visual::NONE
                },
            );
            w.semantics(
                line,
                Semantics {
                    role: Role::Button,
                    name: Some(said.clone()),
                    value: preview.clone(),
                    selected: Some(shown),
                    ..Default::default()
                },
            );
        });
    });
}

/// Record, participant, open work and grouping, shown once Search has had the keyboard; the
/// active ones as one line that removes them.
fn filters(p: &Rc<Panel>, w: &mut World, side: NodeIdx, search: NodeIdx) {
    let open = w.signal(false);
    let item = p.item;
    w.effect(move |w| {
        let focus = w.focus_tracked();
        w.untrack(|w| match focus {
            Some(n) if n == search => w.set(open, true),
            Some(n) if w.rows.item.get(n as usize) == Some(&item) && !under(w, n, side) => {
                w.set(open, false)
            }
            _ => (),
        });
    });
    // What the filters can choose: every Record and participant seen in the list.
    let known: Rc<RefCell<(BTreeMap<String, String>, BTreeMap<String, String>)>> = Rc::default();
    let rows = p.rows;
    let seen = known.clone();
    w.effect(move |w| {
        let rows = w.get(rows);
        let mut seen = seen.borrow_mut();
        for r in rows.iter() {
            if let Some(source) = &r.source {
                seen.0
                    .entry(source.clone())
                    .or_insert_with(|| r.source_title.clone());
            }
            for person in &r.participants {
                seen.1
                    .entry(person.id.clone())
                    .or_insert_with(|| person.name.clone());
            }
        }
    });
    let slot = w.node(
        side,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(4.),
        Visual::NONE,
    );
    let query = p.query;
    let options = known.clone();
    let proteins = p.proteins;
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        w.untrack(|w| {
            let line = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(4., 4.),
                Visual::NONE,
            );
            for (name, flip) in [
                (
                    "Open work",
                    (|q: &mut Query| q.open_work = !q.open_work) as fn(&mut Query),
                ),
                ("Group by Record", |q: &mut Query| q.group = !q.group),
            ] {
                let n = plain(w, line, name, move |w| {
                    let mut q = w.peek(query).unwrap_or_default();
                    flip(&mut q);
                    w.set(query, q);
                });
                w.effect(move |w| {
                    let q = w.get(query);
                    let on = if name == "Open work" {
                        q.open_work
                    } else {
                        q.group
                    };
                    w.untrack(|w| {
                        w.semantics(
                            n,
                            Semantics {
                                role: Role::Button,
                                name: Some(name.into()),
                                checked: Some(on),
                                ..Default::default()
                            },
                        )
                    });
                });
            }
            // Each filter needs the full sidebar width, including its popup.
            let filters = look::column(w, slot, 4.);
            for record in [true, false] {
                // Record, Protein, participant, then this workspace (Fiote.md, Sidebar).
                if !record {
                    protein(w, filters, query, proteins);
                }
                let (choices, known, chosen) = (options.clone(), options.clone(), options.clone());
                let combo = lince_controls::dropdown(
                    w,
                    filters,
                    lince_controls::DropdownDef {
                        name: if record { "Record" } else { "Participant" },
                        placeholder: if record { "Any Record" } else { "Anyone" },
                    },
                    move |_| {
                        let k = choices.borrow();
                        let map = if record { &k.0 } else { &k.1 };
                        std::iter::once(Arc::from(if record { "Any Record" } else { "Anyone" }))
                            .chain(map.values().map(|v| Arc::from(v.as_str())))
                            .collect()
                    },
                    move |w| {
                        let q = w.get(query);
                        let chosen = if record { q.record } else { q.participant }?;
                        let k = known.borrow();
                        let map = if record { &k.0 } else { &k.1 };
                        map.keys().position(|id| *id == chosen).map(|i| i + 1)
                    },
                    {
                        move |w, i| {
                            let k = chosen.borrow();
                            let map = if record { &k.0 } else { &k.1 };
                            let id = i.checked_sub(1).and_then(|i| map.keys().nth(i)).cloned();
                            drop(k);
                            let mut q = w.peek(query).unwrap_or_default();
                            if record {
                                q.record = id;
                            } else {
                                q.participant = id;
                            }
                            w.set(query, q);
                        }
                    },
                );
                quiet_combo(w, combo);
            }
            this_workspace(w, filters, query);
        });
    });
    let (total, names, loaded) = (p.total, known, p.listed);
    let proteins = p.proteins;
    w.effect(move |w| {
        let q = w.get(query);
        let total = w.get(total);
        // Before the list's first answer nothing is found or missing yet.
        if !w.get(loaded) {
            return;
        }
        let mut active: Vec<String> = Vec::new();
        if q.open_work {
            active.push("Open work".into());
        }
        let k = names.borrow();
        if let Some(r) = &q.record {
            active.push(k.0.get(r).cloned().unwrap_or_else(|| "One Record".into()));
        }
        if let Some(id) = &q.protein {
            let named = w
                .get(proteins)
                .iter()
                .find(|(x, _)| x == id)
                .map(|(_, t)| t.clone());
            active.push(
                named
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "One Protein".into()),
            );
        }
        if let Some(r) = &q.participant {
            active.push(k.1.get(r).cloned().unwrap_or_else(|| "One person".into()));
        }
        if q.workspace.is_some() {
            active.push("This workspace".into());
        }
        drop(k);
        if active.is_empty() && q.search.is_empty() {
            return;
        }
        // Nothing found: says where, with the way out; never the first-use page.
        if total == 0 {
            let said = if active.is_empty() {
                format!("No threads match “{}”", q.search)
            } else {
                format!("No threads in {}", active.join(" · "))
            };
            w.untrack(|w| {
                let line = look::stack(w, slot);
                let n = w.label(
                    line,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::SMALL, SECONDARY),
                    &said,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        name: Some("Threads found".into()),
                        value: Some(said.into()),
                        live: Some(lince_content::rows::Live::Polite),
                        ..Default::default()
                    },
                );
                plain(w, line, "Clear filter", move |w| {
                    let group = w.peek(query).unwrap_or_default().group;
                    w.set(
                        query,
                        Query {
                            group,
                            ..Query::default()
                        },
                    );
                    if w.rows.is_live(search) {
                        w.set_field_text(search, "");
                    }
                });
            });
            return;
        }
        let said = format!(
            "{} · {total} thread{}",
            if active.is_empty() {
                format!("“{}”", q.search)
            } else {
                active.join(" · ")
            },
            if total == 1 { "" } else { "s" }
        );
        w.untrack(|w| {
            let line = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .gap(4.)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            let n = w.label(
                line,
                LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                look::text(look::SMALL, SECONDARY),
                &said,
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Threads found".into()),
                    value: Some(said.into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            let clear = plain(w, line, "×", move |w| {
                let search = w.peek(query).unwrap_or_default().search;
                w.set(
                    query,
                    Query {
                        search,
                        ..Query::default()
                    },
                );
            });
            w.semantics(
                clear,
                Semantics {
                    role: Role::Button,
                    name: Some("Clear filters".into()),
                    ..Default::default()
                },
            );
        });
    });
}

/// The way back to the thread, then the sections; the open one has a slim accent bar at its left
/// edge. While Voice is open, the navigation is the operator's (leaving ends a voice session).
pub(super) fn sections(p: &Rc<Panel>, w: &mut World, side: NodeIdx) {
    let nav = look::stack(w, side);
    let panel = p.clone();
    let back = plain(w, nav, "← Thread", move |w| {
        let before = match panel.before.get() {
            Page::Settings(_) => Page::NewThread,
            page => page,
        };
        panel.open_page(w, before);
    });
    // The way back names the thread as its row says once the row arrives, else as its header
    // last showed it.
    let panel = p.clone();
    w.effect(move |w| {
        let rows = w.get(panel.rows);
        let name = match panel.before.get() {
            Page::NewThread | Page::Settings(_) => "New thread".to_owned(),
            _ => {
                let thread = panel.thread.borrow().clone();
                rows.iter()
                    .find(|r| r.thread == thread)
                    .map(|r| r.title.clone())
                    .filter(|t| !t.is_empty())
                    .or_else(|| Some(panel.title.borrow().clone()).filter(|t| !t.is_empty()))
                    .unwrap_or_else(|| "Thread".into())
            }
        };
        let said: Arc<str> = format!("← {name}").into();
        w.untrack(|w| {
            w.set_text(back, said.clone());
            if let Some(sem) = w.rows.semantics.get_mut(&back) {
                sem.name = Some(said);
                w.sem_dirty.insert(back);
            }
        });
    });
    let mut buttons = vec![back];
    for (section, name) in settings::SECTIONS {
        // The whole line is the target (Fiote.md, Look): the button, its hover and its name are
        // the line's, the selected bar inside it.
        let n = w.node(
            nav,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .min_h(32.)
                .pad_xy(0., 2.)
                .gap(8.)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let bar = w.node(
            n,
            NodeKind::Box,
            LayoutStyle::default()
                .w(Sizing::Fixed(2.))
                .h(Sizing::Fixed(24.)),
            Visual::NONE,
        );
        w.label(
            n,
            LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
            look::text(look::BODY, look::INK),
            name,
        );
        let panel = p.clone();
        look::make_button(w, n, Some(name.into()), move |w| {
            // Explicit navigation starts at the list, even after visiting another
            // section. Direct links and Connect's return path still open a detail.
            settings::root(&panel, w, section);
            panel.open_page(w, Page::Settings(section))
        });
        look::hover_visual(
            w,
            n,
            Visual::NONE,
            Visual {
                fill: HOVER,
                radius: look::RADIUS,
                ..Visual::NONE
            },
        );
        let page = p.page;
        w.effect(move |w| {
            let open = w.get(page) == Page::Settings(section);
            w.untrack(|w| {
                w.set_visual(
                    bar,
                    Visual {
                        fill: if open { look::ACCENT } else { 0 },
                        ..Visual::NONE
                    },
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Button,
                        name: Some(name.into()),
                        selected: Some(open),
                        ..Default::default()
                    },
                );
            });
        });
        buttons.push(n);
    }
    arrows(w, &buttons);
    settings::keep_nav(p, w, &buttons);
    let page = p.page;
    w.effect(move |w| {
        let voice = w.get(page) == Page::Settings(Section::Voice);
        w.untrack(|w| {
            for n in &buttons {
                if voice {
                    w.part_key(*n, "geist-authority");
                } else {
                    w.rows.part_keys.remove(n);
                }
            }
        });
    });
}

/// The button beside a page's title that opens the sidebar as a drawer.
pub(super) fn drawer_button(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, name: &str) {
    let drawer = p.drawer;
    let n = icon_plain(w, parent, Icon::Previous, name, move |w| {
        w.set(drawer, true)
    });
    p.drawer_button.set(n);
    // The heading after it starts 8 px on (its row has no gap of its own).
    if w.rows.children(parent).count() == 1 {
        w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::default().fixed(8., 0.),
            Visual::NONE,
        );
    }
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: Some(name.into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
}

/// Where a page's heading puts the drawer's button ([`drawer_button`]): it keeps 8 px after the
/// button, and nothing while it is empty.
pub(super) fn drawer_slot(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

/// A row with the drawer's button over a page; the page goes in what it returns.
pub(super) fn drawer_bar(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let bar = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .pad_xy(8., 4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    drawer_button(p, w, bar, name);
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        Visual::NONE,
    )
}

/// The Protein filter: only threads whose source Record a Protein (an Area's selection) selects;
/// its choices are the Proteins the list's answer names.
fn protein(
    w: &mut World,
    line: NodeIdx,
    query: Signal<Query>,
    proteins: Signal<Rc<Vec<(String, String)>>>,
) {
    let combo = lince_controls::dropdown(
        w,
        line,
        lince_controls::DropdownDef {
            name: "Protein",
            placeholder: "Any Protein",
        },
        move |w| {
            std::iter::once(Arc::from("Any Protein"))
                .chain(w.get(proteins).iter().map(|(_, t)| Arc::from(t.as_str())))
                .collect()
        },
        move |w| {
            let chosen = w.get(query).protein?;
            w.get(proteins)
                .iter()
                .position(|(id, _)| *id == chosen)
                .map(|i| i + 1)
        },
        move |w, i| {
            let list = w.peek(proteins).unwrap_or_default();
            let id = i
                .checked_sub(1)
                .and_then(|i| list.get(i))
                .map(|(id, _)| id.clone());
            let mut q = w.peek(query).unwrap_or_default();
            q.protein = id;
            w.set(query, q);
        },
    );
    quiet_combo(w, combo);
}

/// "This workspace": only threads whose source Record is placed in the workspace the person is
/// in, as the Program lists them when the filter turns on (the Cell cannot see placements).
fn this_workspace(w: &mut World, line: NodeIdx, query: Signal<Query>) {
    if w.ext::<WorkspaceRecords>().is_none() {
        return;
    }
    const NAME: &str = "This workspace";
    let n = plain(w, line, NAME, move |w| {
        let mut q = w.peek(query).unwrap_or_default();
        q.workspace = match q.workspace {
            Some(_) => None,
            None => Some(workspace_records(w)),
        };
        w.set(query, q);
    });
    w.effect(move |w| {
        let on = w.get(query).workspace.is_some();
        w.untrack(|w| {
            w.semantics(
                n,
                Semantics {
                    role: Role::Button,
                    name: Some(NAME.into()),
                    checked: Some(on),
                    ..Default::default()
                },
            )
        });
    });
}

/// The uids of the Records placed in the workspace the person is in, at most [`WORKSPACE_MAX`].
fn workspace_records(w: &mut World) -> Vec<String> {
    let Some(host) = w.ext::<WorkspaceRecords>() else {
        return Vec::new();
    };
    let mut uids = (host.0)(w);
    uids.truncate(WORKSPACE_MAX);
    uids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_thread_only_gives_the_same_time_once() {
        let mut row = Row {
            participants: vec![Person {
                activity: "stopped".into(),
                ..Default::default()
            }],
            words: "Stopped · 10:42".into(),
            ..Default::default()
        };
        let activity = activity_line(&row, "10:42");
        assert_eq!(
            spoken(&row, "Plan", &activity, "10:42"),
            "Plan · Stopped · 10:42"
        );
        assert_eq!(activity_line(&row, "Mon"), "Stopped · 10:42");
        assert_eq!(activity_line(&row, "10:48"), "Stopped · 10:42");
        row.source_title = std::mem::take(&mut row.words);
        assert_eq!(activity_line(&row, "10:42"), "Stopped · 10:42");
    }

    fn rows(threads: &[&str]) -> Vec<Row> {
        threads
            .iter()
            .map(|thread| Row {
                thread: (*thread).into(),
                ..Default::default()
            })
            .collect()
    }

    /// fiote-history: "Open work" found nothing, "Clear filter" asked for every thread with the
    /// pointer over the list. Its answer shows at once; only a reordering of the same query's
    /// rows waits for the pointer to leave.
    #[test]
    fn a_changed_query_or_an_empty_list_takes_its_answer_at_once() {
        let (none, one, two) = (rows(&[]), rows(&["a"]), rows(&["b", "a"]));
        assert!(!held(true, false, &none, &one), "a cleared filter waited");
        assert!(!held(true, true, &none, &one), "an empty list waited");
        assert!(
            !held(true, false, &one, &two),
            "a new query's answer waited"
        );
        assert!(held(true, true, &one, &two));
        assert!(!held(false, true, &one, &two));
        assert!(!held(true, true, &two, &two));
    }
}
