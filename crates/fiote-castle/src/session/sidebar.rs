use super::*;
use lince_content::{
    drag::DRAG_TRAVEL,
    held::Held,
    list::{ListDef, RowBuilder},
    reactive::Memo,
    style::Align,
    text::{face_bits, keys::keysym},
    vocab::Mods,
};
use lince_controls::icon::Icon;

const LIMIT: usize = 200;
const ROW_H: f32 = 52.;

#[derive(Clone, PartialEq)]
enum Entry {
    Section {
        path: GroupPath,
        name: String,
        count: usize,
        expanded: bool,
    },
    Heading(Arc<str>),
    Thread(Row),
}

struct Arrival {
    hovered: Cell<bool>,
    moving: Cell<bool>,
    waiting: RefCell<Option<Rc<Vec<Row>>>>,
    answers: RefCell<String>,
}

fn order(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.thread.as_str()).collect()
}

fn held(hovered: bool, same_query: bool, now: &[Row], next: &[Row]) -> bool {
    hovered && same_query && !now.is_empty() && order(now) != order(next)
}

fn take(p: &Rc<Panel>, w: &mut World, arrival: &Arrival, query: &str, s: &Value) {
    let list = &s["thread_list"];
    if list.is_null() {
        return;
    }
    p.know_me(w, list);
    let mut rows: Vec<Row> = serde_json::from_value(list["rows"].clone()).unwrap_or_default();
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
    if !arrival.moving.get() && held(arrival.hovered.get(), same_query, &now, &rows) {
        arrival.waiting.replace(Some(rows));
        return;
    }
    arrival.waiting.take();
    if !same_query {
        arrival.answers.replace(query.to_owned());
    }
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
        "Stopped".into()
    } else {
        r.said()
    }
}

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

const GROUPS: [(i8, &str); 3] = [(-1, "Working"), (1, "Ready"), (0, "Checked")];

fn quantity(row: &Row) -> i8 {
    match row.quantity.parse::<f64>() {
        Ok(n) if n < 0. => -1,
        Ok(0.) => 0,
        _ => 1,
    }
}

pub(super) type GroupPath = Vec<(String, String)>;

const DIMENSIONS: [&str; 3] = ["Organ", "Actor", "State"];

fn groups(defaults: &Value) -> Vec<&'static str> {
    let Some(selected) = defaults["groups"].as_array() else {
        return vec!["State"];
    };
    let mut levels = Vec::new();
    for key in selected {
        if let Some(&name) = DIMENSIONS.iter().find(|&&name| key == name)
            && !levels.contains(&name)
            && !(name == "Organ" && levels.contains(&"Actor"))
        {
            levels.push(name);
        }
    }
    levels
}

fn entries(rows: &[Row], levels: &[&str], collapsed: &BTreeSet<GroupPath>) -> Vec<Entry> {
    fn add(
        out: &mut Vec<Entry>,
        rows: &[&Row],
        levels: &[&str],
        path: &mut GroupPath,
        collapsed: &BTreeSet<GroupPath>,
    ) {
        let Some((&level, rest)) = levels.split_first() else {
            out.extend(related(rows));
            return;
        };
        let mut parts: Vec<(String, String, Vec<&Row>)> = Vec::new();
        if level == "State" {
            for (sign, name) in GROUPS {
                parts.push((
                    sign.to_string(),
                    name.into(),
                    rows.iter()
                        .copied()
                        .filter(|r| quantity(r) == sign)
                        .collect(),
                ));
            }
        } else {
            for &r in rows {
                let (key, name, fallback) = if level == "Actor" {
                    (&r.actor, &r.actor_name, "Unaddressed")
                } else {
                    (&r.organ, &r.organ_name, "Unknown Organ")
                };
                if let Some((_, _, list)) = parts.iter_mut().find(|(id, _, _)| id == key) {
                    list.push(r)
                } else {
                    let label = if !name.is_empty() {
                        name
                    } else if !key.is_empty() {
                        key
                    } else {
                        fallback
                    };
                    parts.push((key.clone(), label.to_string(), vec![r]));
                }
            }
        }
        for (id, name, list) in parts {
            if list.is_empty() && (!path.is_empty() || !rest.is_empty()) {
                continue;
            }
            path.push((level.to_owned(), id));
            let expanded = !collapsed.contains(path);
            out.push(Entry::Section {
                path: path.clone(),
                name,
                count: list.len(),
                expanded,
            });
            if expanded {
                add(out, &list, rest, path, collapsed)
            }
            path.pop();
        }
    }
    let mut out = vec![];
    add(
        &mut out,
        &rows.iter().collect::<Vec<_>>(),
        levels,
        &mut vec![],
        collapsed,
    );
    out
}

fn reordered(levels: &[&'static str], from: usize, to: usize) -> Option<Vec<&'static str>> {
    if from >= levels.len() || to >= levels.len() || from == to {
        return None;
    }
    let mut changed = levels.to_vec();
    let moved = changed.remove(from);
    changed.insert(to, moved);
    (groups(&json!({"groups":changed})) == changed).then_some(changed)
}

fn level_button(
    w: &mut World,
    row: NodeIdx,
    mark: Icon,
    label: String,
    defaults: Signal<Value>,
    next: Option<Vec<&'static str>>,
) {
    let enabled = next.is_some();
    let n = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(26., 28.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    lince_controls::icon::glyph(
        w,
        n,
        mark,
        16.,
        if enabled {
            look::MUTED
        } else {
            look::faded(look::MUTED, 104)
        },
    );
    if let Some(next) = next {
        look::make_button(w, n, Some(label.clone().into()), move |w| {
            settings::threads::set(w, defaults, "groups", json!(next))
        });
        look::hover_visual(
            w,
            n,
            Visual::NONE,
            Visual {
                fill: look::SELECTED,
                radius: look::RADIUS,
                ..Visual::NONE
            },
        );
    }
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: Some(label.into()),
            disabled: !enabled,
            ..Default::default()
        },
    );
}

fn level_rows(w: &mut World, body: NodeIdx, defaults: Signal<Value>, levels: &[&'static str]) {
    let rows: Rc<RefCell<Vec<NodeIdx>>> = Rc::default();
    let target = w.signal(None::<usize>);
    for (i, name) in levels.iter().enumerate() {
        let name = look::tr_text(name);
        let row = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .pad_xy(6., 3.)
                .gap(3.)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        rows.borrow_mut().push(row);
        let hover = w.signal(false);
        w.on_hover(row, move |w, _, on| w.set(hover, on));
        w.effect(move |w| {
            let here = w.get(target) == Some(i);
            let over = w.get(hover);
            w.set_visual(
                row,
                Visual {
                    fill: if here || over {
                        look::SELECTED
                    } else {
                        look::HOVER
                    },
                    border: look::LINE,
                    border_colour: if here { look::FOCUS } else { look::DIVIDER },
                    radius: look::RADIUS,
                    ..Visual::NONE
                },
            );
        });
        lince_controls::icon::glyph(w, row, Icon::Grip, 14., look::MUTED);
        w.label(
            row,
            LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
            look::text(look::BODY, SECONDARY),
            name,
        );
        level_button(
            w,
            row,
            Icon::ChevronUp,
            format!("Move {name} up"),
            defaults,
            reordered(levels, i, i.saturating_sub(1)),
        );
        level_button(
            w,
            row,
            Icon::ChevronDown,
            format!("Move {name} down"),
            defaults,
            reordered(levels, i, i + 1),
        );
        let mut removed = levels.to_vec();
        removed.remove(i);
        level_button(
            w,
            row,
            Icon::Close,
            format!("Remove {name}"),
            defaults,
            Some(removed),
        );
        let (rows, levels) = (rows.clone(), levels.to_vec());
        let start = Cell::new([0.; 2]);
        w.on_held(
            row,
            Rc::new(move |w, n, event| match event {
                Held::Begin { point } => {
                    if let Some((r, _)) = w.layout_bounds(n) {
                        start.set([r[0] + point[0], r[1] + point[1]])
                    }
                }
                Held::Move { travel } => {
                    if travel[1].abs() < DRAG_TRAVEL {
                        w.set(target, None);
                        return;
                    }
                    let [x, y] = start.get();
                    let (x, y) = (x + travel[0], y + travel[1]);
                    let at = rows.borrow().iter().position(|node| {
                        w.layout_bounds(*node)
                            .is_some_and(|([a, b, width, height], _)| {
                                x >= a && x < a + width && y >= b && y < b + height
                            })
                    });
                    w.set(target, at.filter(|&to| reordered(&levels, i, to).is_some()));
                }
                Held::End { released } => {
                    let next = w
                        .peek(target)
                        .flatten()
                        .and_then(|to| reordered(&levels, i, to));
                    w.set(target, None);
                    if released && let Some(next) = next {
                        settings::threads::set(w, defaults, "groups", json!(next))
                    }
                }
            }),
        );
    }
}

fn search_action(w: &mut World, button: NodeIdx) {
    look::flat_button(w, button, look::CONTROL_FILL);
    w.effect(move |w| {
        w.track_theme();
        let side = settings::parts::value_height(w, button)
            + 4. * w.theme_of(w.rows.item[button as usize]).padding();
        w.set_layout(
            button,
            LayoutStyle::row()
                .fixed(side, side)
                .align(Align::Centre, Align::Centre),
        );
    });
}

fn grouping(p: &Panel, w: &mut World, parent: NodeIdx) {
    let defaults = p.defaults;
    let anchor = Rc::new(Cell::new(parent));
    let toggle = anchor.clone();
    let b = icon_plain(
        w,
        parent,
        Icon::Layers,
        look::tr_text("Group threads"),
        move |w| {
            popover(
                w,
                toggle.get(),
                look::tr_text("Group threads"),
                [248., 246.],
                move |w, root, _| {
                    let body = w.node(
                        root,
                        NodeKind::Box,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.))
                            .pad_xy(12., 10.)
                            .gap(6.),
                        Visual {
                            fill: look::CONTROL_FILL,
                            border_colour: look::DIVIDER,
                            ..popover_look()
                        },
                    );
                    let head = look::row(w, body, 6.);
                    w.label(
                        head,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::BODY, SECONDARY),
                        look::tr_text("Group by"),
                    );
                    let clear = icon_plain(
                        w,
                        head,
                        Icon::Eraser,
                        look::tr_text("Clear grouping"),
                        move |w| settings::threads::set(w, defaults, "groups", json!([])),
                    );
                    let rows = look::column(w, body, 6.);
                    w.effect(move |w| {
                        let levels = groups(&w.get(defaults));
                        w.untrack(|w| {
                            if let Some(sem) = w.rows.semantics.get_mut(&clear) {
                                sem.disabled = levels.is_empty();
                                w.sem_dirty.insert(clear);
                            }
                            level_rows(w, rows, defaults, &levels);
                            if !levels.is_empty() && levels.len() < DIMENSIONS.len() {
                                w.node(
                                    rows,
                                    NodeKind::Box,
                                    LayoutStyle::default()
                                        .w(Sizing::Fill(1.))
                                        .h(Sizing::Fixed(1.)),
                                    Visual {
                                        fill: look::DIVIDER,
                                        ..Visual::NONE
                                    },
                                );
                            }
                            for name in DIMENSIONS {
                                if levels.contains(&name) {
                                    continue;
                                }
                                let disabled = name == "Organ" && levels.contains(&"Actor");
                                let mut next = levels.clone();
                                next.push(name);
                                let name = look::tr_text(name);
                                let base = Visual {
                                    fill: look::HOVER,
                                    border: look::LINE,
                                    border_colour: look::DIVIDER,
                                    radius: look::RADIUS,
                                    ..Visual::NONE
                                };
                                let add = w.node(
                                    rows,
                                    NodeKind::Box,
                                    LayoutStyle::row()
                                        .w(Sizing::Fill(1.))
                                        .pad_xy(10., 7.)
                                        .align(Align::Start, Align::Centre),
                                    base,
                                );
                                let colour = if disabled {
                                    look::faded(look::MUTED, 104)
                                } else {
                                    SECONDARY
                                };
                                w.label(
                                    add,
                                    LayoutStyle::default().w(Sizing::Fill(1.)),
                                    look::text(look::BODY, colour),
                                    name,
                                );
                                lince_controls::icon::glyph(w, add, Icon::Plus, 16., colour);
                                if disabled {
                                    look::tip(
                                        w,
                                        add,
                                        look::tr_text("Organ must precede Actor"),
                                        false,
                                    );
                                } else {
                                    look::make_button(w, add, None, move |w| {
                                        settings::threads::set(w, defaults, "groups", json!(next))
                                    });
                                    look::hover_visual(
                                        w,
                                        add,
                                        base,
                                        Visual {
                                            fill: look::SELECTED,
                                            ..base
                                        },
                                    );
                                }
                                w.semantics(
                                    add,
                                    Semantics {
                                        role: Role::Button,
                                        name: Some(format!("+ {name}").into()),
                                        disabled,
                                        ..Default::default()
                                    },
                                );
                            }
                        })
                    });
                    body
                },
                None,
            );
        },
    );
    anchor.set(b);
    search_action(w, b);
    w.rows.handlers.entry(b).or_default().tooltip = Some(look::tr_text("Group threads").into());
}

fn related(rows: &[&Row]) -> Vec<Entry> {
    let out = grouped(rows);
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

fn grouped(rows: &[&Row]) -> Vec<Entry> {
    let needs: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| needs_you(r.activity()))
        .collect();
    let pinned: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| r.pinned && !needs_you(r.activity()))
        .collect();
    let recent: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| !r.pinned && !needs_you(r.activity()))
        .collect();
    let mut out = Vec::new();
    for (name, list) in [("Needs you", &needs), ("Pinned", &pinned)] {
        if !list.is_empty() {
            out.push(Entry::Heading(name.into()));
            out.extend(list.iter().map(|r| Entry::Thread((*r).clone())));
        }
    }
    out.extend(recent.into_iter().map(|r| Entry::Thread(r.clone())));
    out
}

pub(super) fn search(w: &mut World, parent: NodeIdx, name: &str, initial: &str) -> NodeIdx {
    let line = look::field_row(w, parent);
    lince_controls::icon::glyph(w, line, Icon::Search, 14., SECONDARY);
    let input = search_input(w, line, name, initial);
    clear_search(w, line, input);
    input
}

fn search_input(w: &mut World, line: NodeIdx, name: &str, initial: &str) -> NodeIdx {
    let slot = holder(w, line);
    let layout = settings::parts::field_layout(w, slot);
    let search = look::input(w, slot, layout, look::tr_text(name), initial, 2048);
    follow_height(w, search, layout);
    w.set_visual(search, Visual::NONE);
    search
}

fn clear_search(w: &mut World, parent: NodeIdx, field: NodeIdx) {
    let slot = w.node(parent, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    w.effect(move |w| {
        if w.field_value(field).is_some_and(|(t, _)| !t.is_empty()) {
            w.untrack(|w| {
                let clear = icon_plain(
                    w,
                    slot,
                    Icon::Close,
                    look::tr_text("Clear search"),
                    move |w| {
                        w.set_field_text(field, "");
                        w.focus_field(field);
                    },
                );
                look::field_action(w, clear);
            });
        }
    });
}

pub(super) fn threads(p: &Rc<Panel>, w: &mut World, side: NodeIdx) {
    let top = look::row(w, side, 6.);
    let query = p.query;
    let initial = w.peek(query).unwrap_or_default().search;
    let search = search(w, top, "Search", &initial);
    w.rows.handlers.entry(search).or_default().tooltip = Some("Search threads · Ctrl+F".into());
    p.search.set(search);
    if p.refocus.get() == Refocus::Search {
        p.refocus.set(Refocus::Nothing);
        w.set_focus(Some(search));
    }
    let panel = p.clone();
    grouping(p, w, top);
    let new = icon_plain(w, top, Icon::Plus, look::tr_text("New thread"), move |w| {
        panel.open_new(w)
    });
    search_action(w, new);
    w.rows.handlers.entry(new).or_default().tooltip =
        Some(format!("{} · Ctrl+N", look::tr_text("New thread")).into());
    w.effect(move |w| {
        let typed = w
            .field_value(search)
            .map(|(t, _)| t.trim().to_owned())
            .unwrap_or_default();
        w.untrack(|w| {
            let mut q = w.peek(query).unwrap_or_default();
            if q.search != typed {
                q.offset = 0;
                q.search = typed;
                w.set(query, q);
            }
        });
    });
    filters(p, w, side, search);
    let arrival = Rc::new(Arrival {
        hovered: Cell::new(false),
        moving: Cell::new(false),
        waiting: RefCell::new(None),
        answers: RefCell::new(String::new()),
    });
    run(p, w, &arrival);
    list(p, w, side, &arrival);
    let pages = look::row(w, side, look::COLUMN_GAP);
    let total = p.total;
    w.effect(move |w| {
        let count = w.get(total);
        let at = w.get(query).offset;
        if at > 0 && at >= count {
            let mut next = w.get(query);
            next.offset = count.saturating_sub(1) / LIMIT * LIMIT;
            w.set(query, next);
            return;
        }
        if count <= LIMIT {
            return;
        }
        w.untrack(|w| {
            for (label, target) in [
                ("Previous", at.checked_sub(LIMIT)),
                ("Next", (at + LIMIT < count).then_some(at + LIMIT)),
            ] {
                if let Some(offset) = target {
                    plain(w, pages, label, move |w| {
                        let mut q = w.peek(query).unwrap_or_default();
                        q.offset = offset;
                        w.set(query, q);
                    });
                }
            }
            caption(
                w,
                pages,
                &format!("{}/{}", at / LIMIT + 1, count.div_ceil(LIMIT)),
            );
        })
    });
    let foot = look::row(w, side, 6.);
    super::iris::account(p, w, foot);
    let panel = p.clone();
    let cog = icon_plain(
        w,
        foot,
        Icon::Settings,
        look::tr_text("Settings"),
        move |w| {
            settings::root(&panel, w, Section::General);
            panel.open_page(w, Page::Settings(Section::General));
        },
    );
    w.rows.handlers.entry(cog).or_default().tooltip = Some("Configuration".into());
}

fn run(p: &Rc<Panel>, w: &mut World, arrival: &Rc<Arrival>) {
    let panel = p.clone();
    let arrival = arrival.clone();
    let shown = p.shown(w);
    w.effect(move |w| {
        let mut query = Query {
            limit: LIMIT,
            ..w.get(panel.query)
        };
        if !w.read(shown) {
            return;
        }
        if query.workspace.is_some() {
            query.workspace = Some(w.untrack(workspace_records));
        }
        let Ok(body) = serde_json::to_string(&query) else {
            return;
        };
        let id = w.run(Some(panel.item), None, &format!("{THREADS}{body}"));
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

struct Nav {
    lines: Memo<Vec<Entry>>,
    list: Cell<NodeIdx>,
    stop: Memo<String>,
    target: Signal<Option<usize>>,
    arrival: Rc<Arrival>,
}

fn listed(lines: &[Entry]) -> Vec<(usize, &str)> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e {
            Entry::Thread(r) => Some((i, r.thread.as_str())),
            Entry::Heading(_) | Entry::Section { .. } => None,
        })
        .collect()
}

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

fn list(p: &Rc<Panel>, w: &mut World, side: NodeIdx, arrival: &Rc<Arrival>) {
    let (rows, defaults) = (p.rows, p.defaults);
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
    let collapsed = p.collapsed_threads;
    let lines = w.memo(move |w| {
        let levels = groups(&w.get(defaults));
        let mut rows = w.get(rows);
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
        entries(&rows, &levels, &w.get(collapsed))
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
        target: w.signal(None),
        arrival: arrival.clone(),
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
        let target = nav.target;
        w.effect(move |w| {
            let into = w.get(target) == Some(w.get(index) as usize);
            w.set_visual(
                row,
                if into {
                    Visual {
                        fill: ROW_HOVER,
                        border: 1.,
                        border_colour: look::ACCENT,
                        radius: look::RADIUS,
                        ..Visual::NONE
                    }
                } else {
                    Visual::NONE
                },
            );
        });
        w.effect(move |w| {
            let Some(entry) = w.read(entry) else { return };
            w.untrack(|w| match entry {
                Entry::Section {
                    path,
                    name,
                    count,
                    expanded,
                } => section(&p, w, row, path, &name, count, expanded),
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

fn section(
    p: &Rc<Panel>,
    w: &mut World,
    row: NodeIdx,
    path: GroupPath,
    name: &str,
    count: usize,
    expanded: bool,
) {
    let button = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(ROW_H))
            .pad_xy(4. + (path.len() - 1) as f32 * 12., 0.)
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    lince_controls::icon::chevron(w, button, expanded, SECONDARY);
    let title = w.label(
        button,
        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
        look::text(look::SMALL, SECONDARY),
        name,
    );
    if let Some((dimension, actor)) = path.last()
        && dimension == "Actor"
        && !actor.is_empty()
    {
        p.actor_link(w, title, actor, name, false);
    }
    w.label(
        button,
        LayoutStyle::default(),
        look::text(look::SMALL, SECONDARY),
        &count.to_string(),
    );
    let verb = if expanded { "Hide" } else { "Show" };
    let label = format!("{verb} {name} threads");
    let collapsed = p.collapsed_threads;
    pressable(w, button, &label, move |w| {
        let mut next = w.peek(collapsed).unwrap_or_default();
        if !next.remove(&path) {
            next.insert(path.clone());
        }
        w.set(collapsed, next);
    });
    w.semantics(
        button,
        Semantics {
            role: Role::Button,
            name: Some(label.into()),
            value: Some(count.to_string().into()),
            expanded: Some(expanded),
            ..Default::default()
        },
    );
}

fn move_thread(
    p: &Rc<Panel>,
    w: &mut World,
    nav: &Nav,
    thread: &str,
    sign: i8,
    order: Vec<String>,
) {
    let arrival = nav.arrival.clone();
    if arrival.moving.replace(true) {
        return;
    }
    arrival.waiting.take();
    p.quiet(
        w,
        "ThreadMove",
        json!({"thread":thread, "quantity":sign, "order":order}),
        move |_, _, _| {
            arrival.moving.set(false);
            arrival.answers.take();
        },
    );
}

fn check_button(
    p: &Rc<Panel>,
    w: &mut World,
    card: NodeIdx,
    r: &Row,
    title: &str,
    nav: &Rc<Nav>,
) -> NodeIdx {
    let checked = quantity(r) == 0;
    let verb = if checked { "Uncheck" } else { "Check" };
    let label = format!("{verb} {title}");
    let button = w.node(
        card,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(32., 32.)
            .pad(6.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    lince_controls::icon::glyph(
        w,
        button,
        if checked { Icon::Reset } else { Icon::Check },
        16.,
        if r.running { SIDE_EDGE } else { SECONDARY },
    );
    if !r.running {
        let (panel, nav, id) = (p.clone(), nav.clone(), r.thread.clone());
        look::make_button(w, button, Some(label.clone().into()), move |w| {
            move_thread(&panel, w, &nav, &id, i8::from(checked), Vec::new());
        });
    }
    w.semantics(
        button,
        Semantics {
            role: Role::Button,
            name: Some(label.into()),
            checked: Some(checked),
            disabled: r.running,
            ..Default::default()
        },
    );
    button
}

fn destination(
    rows: &[Row],
    lines: &[Entry],
    id: &str,
    into: usize,
    after: bool,
) -> Option<(i8, Vec<String>)> {
    let target = lines.get(into)?;
    let sign = match target {
        Entry::Thread(r) => quantity(r),
        Entry::Section { path, .. } => path.iter().find(|(k, _)| k == "State")?.1.parse().ok()?,
        Entry::Heading(_) => return None,
    };
    let mut order: Vec<_> = rows
        .iter()
        .filter(|r| r.thread != id && quantity(r) == sign)
        .map(|r| r.thread.clone())
        .collect();
    let index = match target {
        Entry::Thread(r) => order.iter().position(|other| *other == r.thread)? + usize::from(after),
        _ => 0,
    };
    order.insert(index, id.to_owned());
    Some((sign, order))
}

fn dragging(p: &Rc<Panel>, w: &mut World, line: NodeIdx, r: &Row, nav: &Rc<Nav>) {
    let (p, nav, id) = (p.clone(), nav.clone(), r.thread.clone());
    let start = Cell::new([0.; 2]);
    let moving = Cell::new(false);
    let after = Cell::new(false);
    w.on_held(
        line,
        Rc::new(move |w, node, held| match held {
            Held::Begin { point } => {
                if let Some((b, _)) = w.layout_bounds(node) {
                    start.set([b[0] + point[0], b[1] + point[1]]);
                }
            }
            Held::Move { travel } => {
                if !moving.get() {
                    if travel[0].hypot(travel[1]) < DRAG_TRAVEL {
                        return;
                    }
                    w.cancel_press();
                    moving.set(true);
                }
                let list = nav.list.get();
                let Some((b, clip)) = w.layout_bounds(list) else {
                    return;
                };
                let pos = start.get();
                let x = pos[0] + travel[0];
                let y = pos[1] + travel[1];
                let offset = w.lists.get(&list).map_or(0., |l| l.offset);
                let row = (y - b[1] + offset) / ROW_H;
                let inside =
                    x >= clip[0] && x < clip[0] + clip[2] && y >= clip[1] && y < clip[1] + clip[3];
                after.set(row.fract() >= 0.5);
                w.set(nav.target, inside.then_some(row.floor() as usize));
            }
            Held::End { released } => {
                let target = w.peek(nav.target).flatten();
                w.set(nav.target, None);
                if !moving.replace(false) || !released {
                    return;
                }
                let Some(into) = target else { return };
                let rows = w.peek(p.rows).unwrap_or_default();
                let lines = w.untrack(|w| w.read(nav.lines));
                if let Some((sign, order)) = destination(&rows, &lines, &id, into, after.get()) {
                    move_thread(&p, w, &nav, &id, sign, order);
                }
            }
        }),
    );
}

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

fn thread(p: &Rc<Panel>, w: &mut World, row: NodeIdx, r: &Row, nav: &Rc<Nav>) {
    let indent = if r.parent_thread.is_some() { 16. } else { 0. };
    let card = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(ROW_H))
            .pad_xy(5., 4.)
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let line = w.node(
        card,
        NodeKind::Box,
        LayoutStyle {
            padding: [indent, 2., 4., 2.],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .gap(6.)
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
    let faces = faces::stack(Some(p), w, line, shown, 24., 14., SIDE);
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
    let one_line = |w: &mut World, parent, size: f32, colour, text: &str| {
        let slot = line_slot(w, parent, size);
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
    let detail = w.node(
        words,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let at = when(&r.last_activity);
    let second = activity_line(r, &at);
    let byline = one_line(w, detail, look::SMALL, SECONDARY, &second);
    if let Some((at, person)) = shown
        .iter()
        .enumerate()
        .find(|(_, actor)| actor.name == second)
    {
        if at < faces::STACK_LIMIT {
            p.actor_name(w, byline, person);
        } else {
            p.actor_link(w, byline, &person.id, &person.name, person.fiote());
        }
    }
    w.label(
        detail,
        LayoutStyle::default(),
        look::text(look::SMALL, SECONDARY),
        &at,
    );
    let (source, id) = (r.source.clone().unwrap_or_default(), r.thread.clone());
    let panel = p.clone();
    let open = Rc::new(move |w: &mut World| panel.open_thread(w, &source, &id));
    let select = open.clone();
    w.on_click(
        card,
        lince_content::rows::Action::Fn(Rc::new(move |w, _| select(w))),
    );
    look::make_button(w, line, Some(title.into()), move |w| open(w));
    let (panel, source, id) = (
        p.clone(),
        r.source.clone().unwrap_or_default(),
        r.thread.clone(),
    );
    w.rows.handlers.entry(card).or_default().context = Some(Rc::new(move |w, target, point| {
        let Some(([x, y, ..], [left, top, width, height])) = w.layout_bounds(target) else {
            return;
        };
        let at = match point {
            Some([dx, dy]) => [x + dx, y + dy],
            None => [left + width * 0.5, top + height],
        };
        panel.refocus.set(Refocus::OpenMenu(at));
        panel.open_thread(w, &source, &id);
    }));
    dragging(p, w, line, r, nav);
    let check = check_button(p, w, card, r, title, nav);
    let can_check = !r.running;
    let hover = look::hover_group(w, card);
    let said: Arc<str> = spoken(r, title, &second, &at).into();
    let preview: Option<Arc<str>> = (!r.preview.is_empty()).then(|| r.preview.as_str().into());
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
        let shown = matches!(w.get(panel.page), Page::Conversation | Page::Details)
            && *panel.thread.borrow() == id;
        let tab = w.read(stop) == id;
        let fill = look::choice_fill(shown, w.get(hover));
        w.untrack(|w| {
            w.set_visual(
                card,
                Visual {
                    fill,
                    radius: look::RADIUS,
                    ..Visual::NONE
                },
            );
            faces::reground(w, faces, if fill == 0 { SIDE } else { fill });
            w.rows.handlers.entry(line).or_default().focusable = tab;
            w.rows.handlers.entry(check).or_default().focusable = tab && can_check;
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
            for (name, flip) in [(
                "Open work",
                (|q: &mut Query| q.open_work = !q.open_work) as fn(&mut Query),
            )] {
                let n = plain(w, line, name, move |w| {
                    let mut q = w.peek(query).unwrap_or_default();
                    flip(&mut q);
                    q.offset = 0;
                    w.set(query, q);
                });
                w.effect(move |w| {
                    let q = w.get(query);
                    let on = q.open_work;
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
            let filters = look::column(w, slot, 4.);
            for record in [true, false] {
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
                    w.set(query, Query::default());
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
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.target_changed);
        let rows = w.get(panel.rows);
        let name = match panel.before.get() {
            Page::NewThread | Page::Settings(_) => look::tr_text("New thread").to_owned(),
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
    let tools = look::column(w, nav, look::COLUMN_GAP);
    let panel = p.clone();
    w.effect(move |w| {
        let state = panel.general;
        let roles = panel.settings.roles;
        let (name, filter, add) = match w.get(panel.page) {
            Page::Settings(Section::General) => {
                let add = state.add_label(w);
                if state.overview_open(w) {
                    ("Search Organs", state.search, add)
                } else if state.actors_open(w) {
                    ("Search Actors", state.actor_search, add)
                } else {
                    return;
                }
            }
            Page::Settings(Section::Roles) => (
                "Search Roles",
                roles.search,
                w.get(roles.create).then_some("New Role"),
            ),
            Page::Settings(Section::Providers | Section::Voice) => {
                ("Search AI", panel.settings.filter, None)
            }
            Page::Settings(Section::Threads) => ("Search settings", panel.settings.filter, None),
            Page::Settings(Section::Advanced) => ("Search Advanced", panel.settings.filter, None),
            _ => return,
        };
        w.untrack(|w| {
            let line = look::row(w, tools, 6.);
            let initial = w.peek(filter).unwrap_or_default();
            let search = search(w, line, name, &initial);
            w.effect(move |w| {
                if let Some((query, _)) = w.field_value(search) {
                    w.set(filter, query.to_string());
                }
            });
            if let Some(label) = add {
                let panel = panel.clone();
                let anchor = Rc::new(Cell::new(line));
                let button = anchor.clone();
                let b = icon_plain(w, line, Icon::Plus, look::tr_text(label), move |w| {
                    if label == "Add Actor" {
                        settings::actor_menu(&panel, w, button.get());
                        return;
                    }
                    if label == "New Role" {
                        roles.new_role(w);
                    } else {
                        state.add(w);
                    }
                    w.set(panel.drawer, false);
                });
                search_action(w, b);
                anchor.set(b);
                if label == "Add Actor" {
                    lince_controls::popup::picker_trigger(w, b);
                }
            }
        })
    });
    let mut buttons = vec![back];
    for (section, name) in settings::SECTIONS {
        let name = look::tr_text(name);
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
            settings::root(&panel, w, section);
            panel.open_page(w, Page::Settings(section))
        });
        let hover = look::hover_group(w, n);
        let page = p.page;
        w.effect(move |w| {
            let open = matches!(w.get(page),Page::Settings(s) if settings::parent(s)==section);
            let fill = look::choice_fill(open, w.get(hover));
            w.untrack(|w| {
                w.set_visual(
                    n,
                    Visual {
                        fill,
                        radius: look::RADIUS,
                        ..Visual::NONE
                    },
                );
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
        let voice = matches!(
            w.get(page),
            Page::Settings(Section::Voice | Section::Providers)
        );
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

pub(super) fn drawer_button(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, name: &str) {
    let drawer = p.drawer;
    let n = icon_plain(w, parent, Icon::Sidebar, name, move |w| w.set(drawer, true));
    p.drawer_button.set(n);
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

pub(super) fn drawer_slot(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

pub(super) fn drawer_bar(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    narrow: Memo<bool>,
) -> NodeIdx {
    let layout = LayoutStyle::row()
        .w(Sizing::Fill(1.))
        .pad_xy(8., 4.)
        .align(Align::Start, Align::Centre);
    let empty = LayoutStyle::default().fixed(0., 0.).clip();
    let bar = w.node(parent, NodeKind::Box, empty, Visual::NONE);
    let panel = p.clone();
    w.effect(move |w| {
        let visible = w.read(narrow);
        w.untrack(|w| {
            w.set_layout(bar, if visible { layout } else { empty });
            if visible {
                drawer_button(&panel, w, bar, look::tr_text("Sections"));
            }
        });
    });
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        Visual::NONE,
    )
}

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

    #[test]
    fn moving_levels_cannot_put_organ_under_actor() {
        let levels = ["Organ", "State", "Actor"];
        assert_eq!(
            reordered(&levels, 1, 0),
            Some(vec!["State", "Organ", "Actor"])
        );
        assert_eq!(reordered(&levels, 2, 0), None);
        assert_eq!(reordered(&levels, 0, 2), None);
        assert_eq!(reordered(&levels, 0, 3), None);
    }

    #[test]
    fn group_paths_are_ordered_distinct_and_keyed_by_identity() {
        let mut sample = rows(&["one", "two", "three"]);
        for (i, r) in sample.iter_mut().enumerate() {
            r.actor = format!("actor{i}");
            r.actor_name = "Same name".into();
            r.organ = if i == 2 { "other" } else { "here" }.into();
            r.organ_name = "Same label".into();
            r.quantity = "1".into();
        }
        for dims in [
            vec![],
            vec!["Organ", "State"],
            vec!["State", "Actor"],
            vec!["Organ", "Actor", "State"],
            vec!["Organ", "State", "Actor"],
        ] {
            let lines = entries(&sample, &dims, &BTreeSet::new());
            assert_eq!(listed(&lines).len(), 3);
            if !dims.is_empty() {
                let grouped = lines
                    .iter()
                    .filter_map(|e| {
                        if let Entry::Section { path, .. } = e {
                            Some(path)
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>();
                assert_eq!(grouped.iter().map(|p| p.len()).max(), Some(dims.len()));
                let path = grouped
                    .iter()
                    .find(|path| path.len() == dims.len())
                    .unwrap();
                let closed = entries(&sample, &dims, &BTreeSet::from([(**path).clone()]));
                assert_eq!(
                    listed(&closed).len(),
                    if dims.contains(&"Actor") { 2 } else { 1 }
                );
            }
        }
        assert_eq!(
            groups(&json!({"groups":["Actor","Actor","State","unknown","Organ"]})),
            ["Actor", "State"]
        );
        assert_eq!(groups(&json!({"groups":[]})), Vec::<&str>::new());
    }

    #[test]
    fn quantities_drive_sections_and_dragging_reorders_without_changing_other_threads() {
        let mut rows = rows(&["first", "second", "checked", "working"]);
        rows[0].quantity = "4.2".into();
        rows[1].quantity = "1".into();
        rows[2].quantity = "0.00".into();
        rows[3].quantity = "-1".into();
        rows[3].parent_thread = Some("first".into());
        let lines = entries(&rows, &["State"], &BTreeSet::new());
        assert_eq!(
            listed(&lines),
            [(1, "working"), (3, "first"), (4, "second"), (6, "checked")]
        );
        assert_eq!(
            destination(&rows, &lines, "first", 4, true),
            Some((1, vec!["second".into(), "first".into()]))
        );
        assert_eq!(destination(&rows, &lines, "first", 3, true), None);
        let hidden = entries(
            &rows,
            &["State"],
            &BTreeSet::from([vec![("State".into(), "0".into())]]),
        );
        assert_eq!(
            listed(&hidden),
            [(1, "working"), (3, "first"), (4, "second")]
        );
        assert_eq!(
            destination(&rows, &hidden, "second", 5, false),
            Some((0, vec!["second".into(), "checked".into()]))
        );
    }

    fn sidebar() -> lince_content::harness::StageDouble {
        let mut stage = test_stage(
            [280., 520.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                let mut visible = rows(&["thread"]);
                visible[0].title = "Plan".into();
                visible[0].quantity = "1".into();
                w.set(panel.rows, Rc::new(visible));
                w.set(panel.listed, true);
                let side = w.node(
                    root,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.))
                        .h(Sizing::Fill(1.)),
                    Visual::NONE,
                );
                threads(&panel, w, side);
            }),
        );
        stage.pump();
        stage
    }

    fn movements(w: &World) -> Vec<Value> {
        use lince_content::bus::Request;
        w.store
            .out
            .iter()
            .filter_map(|request| {
                let Request::Run { spec, .. } = request else {
                    return None;
                };
                let value = serde_json::from_str::<Value>(spec.strip_prefix(PREFIX)?).ok()?;
                value.get("ThreadMove").cloned()
            })
            .collect()
    }

    #[test]
    fn an_actor_heading_opens_the_profile_without_collapsing_its_threads() {
        let slot = Rc::new(RefCell::new(None));
        let open = slot.clone();
        let mut stage = test_stage(
            [280., 520.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                let mut visible = rows(&["thread"]);
                visible[0].actor = "person".into();
                visible[0].actor_name = "Ana".into();
                visible[0].title = "Plan".into();
                w.set(panel.rows, Rc::new(visible));
                w.set(panel.listed, true);
                w.set(panel.defaults, json!({"groups":["Actor"]}));
                let side = look::column(w, root, look::COLUMN_GAP);
                w.set_layout(side, look::column_layout().h(Sizing::Fill(1.)));
                threads(&panel, w, side);
                *open.borrow_mut() = Some(panel);
            }),
        );
        stage.pump();
        let panel = slot.borrow().clone().unwrap();
        stage.click(Role::Button, "Open profile for Ana").unwrap();
        assert!(stage.w().peek(panel.collapsed_threads).unwrap().is_empty());
        assert_eq!(
            stage.w().peek(panel.page),
            Some(Page::Settings(Section::General))
        );
    }

    #[test]
    fn hovering_any_part_of_a_thread_including_the_check_highlights_the_whole_card() {
        let mut stage = sidebar();
        let line = stage.find(Role::Button, "Plan").unwrap();
        let check = stage.find(Role::Button, "Check Plan").unwrap();
        let card = stage.c.w.rows.parent[check as usize];
        let [left, top, width, height] = stage.node_rect(card).unwrap();
        let [cx, cy, cw, ch] = stage.node_rect(check).unwrap();
        assert!(cx + cw <= left + width - 4.);
        for node in [card, line, check] {
            assert!(stage.c.w.rows.handlers[&node].tooltip.is_none());
        }
        let fill = |w: &World| w.styles.v(w.rows.vstyle[card as usize]).fill;
        for point in [
            [left + 2., top + height / 2.],
            [left + 52., top + 15.],
            [cx - 5., cy + ch / 2.],
            [cx + cw / 2., cy + ch / 2.],
        ] {
            stage.hover(Some(point));
            assert_eq!(
                fill(stage.w()),
                stage.w().theme_of(1).colour(look::HOVER),
                "{point:?}"
            );
        }
        stage.hover(None);
        assert_eq!(fill(stage.w()), 0);
        stage.click(Role::Button, "Plan").unwrap();
        stage.hover(Some([cx + cw / 2., cy + ch / 2.]));
        assert_eq!(
            fill(stage.w()),
            stage.w().theme_of(1).colour(look::SELECTED)
        );
    }

    #[test]
    fn a_thread_can_be_checked_from_its_card_and_groups_can_be_closed() {
        let mut stage = sidebar();
        stage.click(Role::Button, "Hide Ready threads").unwrap();
        assert!(stage.find(Role::Button, "Plan").is_none());
        stage.click(Role::Button, "Show Ready threads").unwrap();
        stage.click(Role::Button, "Check Plan").unwrap();
        assert_eq!(
            movements(stage.w()),
            [json!({"thread":"thread","quantity":0,"order":[]})]
        );
    }

    #[test]
    fn dragging_to_an_empty_heading_only_commits_on_release() {
        let mut stage = sidebar();
        let line = stage.find(Role::Button, "Plan").unwrap();
        let over = stage.find(Role::Button, "Hide Working threads").unwrap();
        let from = stage.node_rect(line).unwrap();
        let to = stage.node_rect(over).unwrap();
        let handler = stage.w().rows.handlers[&line].held.clone().unwrap();
        for released in [false, true] {
            handler(stage.w(), line, Held::Begin { point: [40., 22.] });
            handler(
                stage.w(),
                line,
                Held::Move {
                    travel: [0., to[1] - from[1]],
                },
            );
            stage.pump();
            assert!(movements(stage.w()).is_empty());
            handler(stage.w(), line, Held::End { released });
            stage.pump();
        }
        assert_eq!(
            movements(stage.w()),
            [json!({"thread":"thread","quantity":-1,"order":["thread"]})]
        );
    }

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
