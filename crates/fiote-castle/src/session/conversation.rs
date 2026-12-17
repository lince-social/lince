//! The conversation page (Fiote.md, Conversation): the thread's title, editable in place, its
//! Record under it and the "…" menu; then the thread itself (Boards' single-thread view), with the
//! To line above its message field, the strip that asks above its composer and who is writing
//! under its last message.
use super::*;
use lince_content::{
    reactive::Memo,
    style::Align,
    vocab::{PopupSide, layer},
    world::FieldBinding,
};
use lince_controls::popup::{self, PopupDef};

/// The shown thread's row in the sidebar's list, when it is there.
fn row(p: &Panel, w: &World) -> Option<Row> {
    let thread = p.thread.borrow().clone();
    w.peek(p.rows)?.iter().find(|r| r.thread == thread).cloned()
}

/// The conversation of the shown thread under `body`.
pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, narrow: Memo<bool>) {
    let col = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad_xy(16., 8.)
            .gap(8.),
        Visual::NONE,
    );
    let header = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let compact = p.compact.get();
    let drawer = w.node(header, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(narrow) && !compact {
            w.untrack(|w| sidebar::drawer_button(&panel, w, drawer, "Threads"));
        }
    });
    let heading = w.node(
        header,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.),
        Visual::NONE,
    );
    let view = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        Visual::NONE,
    );
    let thread = p.thread.borrow().clone();
    if thread.is_empty() {
        title(w, heading, "No thread open");
        caption(w, view, "Choose a thread, or start one with New thread.");
        return;
    }
    let Some(page) = w.ext::<ThreadPage>() else {
        title(w, heading, "Conversation");
        caption(w, view, "Conversations are not available here.");
        return;
    };
    let record = {
        let source = p.source.borrow().clone();
        if source.is_empty() {
            p.record.borrow().clone()
        } else {
            source
        }
    };
    let panel = p.clone();
    let left: Rc<dyn Fn(&mut World)> = Rc::new(move |w: &mut World| {
        panel.thread.borrow_mut().clear();
        w.notify(panel.target_changed.id);
        panel.open_page(w, Page::NewThread);
    });
    let Some(handle) = (page.show)(w, view, p.item, &record, &thread, left) else {
        title(w, heading, "Conversation");
        caption(w, view, "This thread is not available in this Cell.");
        return;
    };
    p.handle.replace(Some(handle.clone()));
    let panel = p.clone();
    w.on_cleanup(move |_| {
        panel.handle.take();
    });
    let field = match w.schema.id("head") {
        Some(head) => {
            let field = w.field(
                heading,
                LayoutStyle::default().w(Sizing::Fill(1.)).pad(2.),
                Visual::NONE,
                look::text(look::TITLE, look::INK),
                FieldBinding::Cell {
                    record: handle.thread,
                    field: head,
                },
                false,
            );
            if let Some(fs) = w.fields.get_mut(&field) {
                fs.field.max_chars = 256;
            }
            w.semantics(
                field,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Thread title".into()),
                    ..Default::default()
                },
            );
            Some(field)
        }
        None => {
            title(w, heading, "Conversation");
            None
        }
    };
    let shown = row(p, w);
    if let Some(r) = shown.as_ref().filter(|r| r.source.is_some()) {
        let source = r.source.clone().unwrap_or_default();
        let name = if r.source_title.is_empty() {
            "Open its Record"
        } else {
            r.source_title.as_str()
        };
        let (page, open, item) = (page.clone(), handle.open.clone(), p.item);
        let n = look::text_button(w, heading, name, move |w| {
            if let Some(id) = (page.record)(w, item, &source) {
                open(w, id);
            }
        });
        w.rows.handlers.entry(n).or_default().tooltip = Some("Open the thread's Record".into());
    }
    // A live call and the workspace access the thread holds, under the title.
    let marks = w.node(
        heading,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(12.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    (handle.live_call)(w, marks);
    access_mark(p, w, marks, &thread);
    if compact {
        let panel = p.clone();
        let n = plain(w, header, "⤢", move |w| place(&panel, w, false));
        w.semantics(
            n,
            Semantics {
                role: Role::Button,
                name: Some("Open in the Fiote Castle".into()),
                ..Default::default()
            },
        );
    }
    let panel = p.clone();
    let anchor = Rc::new(Cell::new(lince_content::rows::NIL));
    let at = anchor.clone();
    let more = plain(w, header, "…", move |w| menu(&panel, w, at.get(), field));
    anchor.set(more);
    w.semantics(
        more,
        Semantics {
            role: Role::Button,
            name: Some("Thread menu".into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
    // A new thread's first message goes once its thread is shown, by the ordinary send.
    let first = p.first.borrow().clone();
    if let Some((_, text)) = first.filter(|(id, _)| *id == thread) {
        p.first.take();
        (handle.submit)(w, &text);
        (handle.focus)(w);
    } else if p.focus.replace(false) {
        (handle.focus)(w);
    }
}

/// Places the shown thread on the canvas: as the compact Sand of one thread, or in a Castle.
fn place(p: &Rc<Panel>, w: &mut World, compact: bool) {
    let Some(placing) = w.ext::<Placing>() else {
        w.set(p.status, "Placing is not available here".into());
        return;
    };
    let (record, thread) = p.target();
    let source = p.source.borrow().clone();
    (placing.0)(
        w,
        p.item,
        Place {
            record,
            thread,
            source,
            compact,
        },
    );
}

/// The "…" menu: Rename, Pin, Open task, Call, Place on canvas, Thread details, Delete thread.
fn menu(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx, title: Option<NodeIdx>) {
    let open: Rc<Cell<Option<ItemId>>> = Rc::default();
    let shown = row(p, w);
    let panel = p.clone();
    let id = open.clone();
    let build: Builder = Rc::new(move |w: &mut World, _, root| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(4.)
                .clip(),
            look::floating_visual(),
        );
        let close = {
            let id = id.clone();
            move |w: &mut World| {
                if let Some(popup) = id.get() {
                    popup::close(w, popup);
                }
            }
        };
        let p = panel.clone();
        let (c, field) = (close.clone(), title);
        plain(w, col, "Rename", move |w| {
            c(w);
            if let Some(field) = field.filter(|f| w.rows.is_live(*f)) {
                w.set_focus(Some(field));
            }
        });
        let pinned = shown.as_ref().is_some_and(|r| r.pinned);
        let (q, c) = (p.clone(), close.clone());
        plain(w, col, if pinned { "Unpin" } else { "Pin" }, move |w| {
            c(w);
            let thread = q.thread.borrow().clone();
            q.mark(w, &thread, Some(!pinned));
        });
        if let Some(task) = shown.as_ref().and_then(|r| r.task.clone()) {
            let (q, c) = (p.clone(), close.clone());
            plain(w, col, "Open task", move |w| {
                c(w);
                let handle = q.handle.borrow().clone();
                if let (Some(page), Some(handle)) = (w.ext::<ThreadPage>(), handle)
                    && let Some(id) = (page.record)(w, q.item, &task)
                {
                    (handle.open)(w, id);
                }
            });
        }
        let (q, c) = (p.clone(), close.clone());
        plain(w, col, "Call", move |w| {
            c(w);
            call(&q, w, anchor);
        });
        if !p.compact.get() {
            let (q, c) = (p.clone(), close.clone());
            plain(w, col, "Place on canvas", move |w| {
                c(w);
                place(&q, w, true);
            });
        }
        let (q, c) = (p.clone(), close.clone());
        plain(w, col, "Thread details", move |w| {
            c(w);
            q.open_page(w, Page::Details);
        });
        let (q, c) = (p.clone(), close.clone());
        plain(w, col, "Delete thread", move |w| {
            c(w);
            let handle = q.handle.borrow().clone();
            if let Some(handle) = handle {
                (handle.delete)(w);
            }
        });
        popup::escape_closes(w, col, Rc::new(close));
    });
    let set = move |w: &mut World, open: bool| {
        if w.rows.is_live(anchor) {
            w.semantics(
                anchor,
                Semantics {
                    role: Role::Button,
                    name: Some("Thread menu".into()),
                    expanded: Some(open),
                    ..Default::default()
                },
            );
        }
    };
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        set(w, false);
        if w.rows.is_live(anchor) {
            w.set_focus(Some(anchor));
        }
    });
    let popup = popup::open(
        w,
        anchor,
        PopupDef {
            title: "Thread menu".into(),
            size: [220., 290.],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    );
    open.set(popup);
    set(w, popup.is_some());
}

/// The thread's call controls in a popover.
fn call(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx) {
    let Some(handle) = p.handle.borrow().clone() else {
        return;
    };
    let build: Builder = Rc::new(move |w: &mut World, _, root| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.)
                .clip(),
            look::floating_visual(),
        );
        (handle.call)(w, col);
    });
    popup::open(
        w,
        anchor,
        PopupDef {
            title: "Call".into(),
            size: [320., 220.],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        None,
    );
}

/// The recipient that lets the hierarchy choose who answers.
const AUTOMATIC: &str = "automatic";

/// Who a recipient is: its name, whether a Fiote, and its face.
#[derive(Clone, PartialEq)]
struct Addressed {
    person: Person,
    always: bool,
}

/// Every Fiote and person the thread can address, with how each is addressed now.
fn addressable(s: &Value) -> (Vec<Person>, Vec<(String, bool)>) {
    // Automatic: the hierarchy chooses who answers, inside the thread.
    let mut people = vec![Person {
        id: AUTOMATIC.into(),
        name: "Automatic".into(),
        kind: AUTOMATIC.into(),
        ..Person::default()
    }];
    people.extend(
        array(&s["participants"])
            .iter()
            .filter_map(|v| serde_json::from_value::<Person>(v.clone()).ok())
            .filter(|p| p.id != AUTOMATIC),
    );
    for f in array(&s["fiotes"]) {
        let id = text(f, "record");
        if !id.is_empty() && !people.iter().any(|p| p.id == id) {
            people.push(Person {
                id: id.into(),
                name: text(f, "title").into(),
                kind: "fiote".into(),
                ..Person::default()
            });
        }
    }
    let chosen = array(&s["recipients"])
        .iter()
        .map(|r| (text(r, "id").to_owned(), text(r, "mode") != "mentioned"))
        .collect();
    (people, chosen)
}

/// The To line: who the next message addresses, with their faces; it opens the picker.
pub(super) fn to_line(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let panel = p.clone();
    let addressed = w.memo(move |w| {
        w.get(panel.redraw);
        let mentioned = w.get(panel.mentioned);
        let data = panel.data.borrow().clone();
        let Some(s) = data else {
            return (Vec::new(), Vec::new());
        };
        let (people, chosen) = addressable(&s.visible);
        let to: Vec<Addressed> = chosen
            .into_iter()
            .filter_map(|(id, always)| {
                let person = people.iter().find(|p| p.id == id).cloned()?;
                Some(Addressed { person, always })
            })
            .collect();
        // Who is linked with @ in the message hears it too, this time.
        let extra: Vec<Person> = people
            .iter()
            .filter(|p| p.id != AUTOMATIC)
            .filter(|p| mentioned.iter().any(|m| m.eq_ignore_ascii_case(&p.name)))
            .filter(|p| !to.iter().any(|a| a.always && a.person.id == p.id))
            .cloned()
            .collect();
        (to, extra)
    });
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(6.)
            .min_h(30.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    look::make_button(w, line, Some("To".into()), move |w| picker(&panel, w, line));
    w.rows.handlers.entry(line).or_default().tooltip =
        Some("Choose who answers your messages here".into());
    let panel = p.clone();
    w.effect(move |w| {
        let (to, extra) = w.read(addressed);
        w.untrack(|w| {
            w.label(
                line,
                LayoutStyle::default(),
                look::text(look::SMALL, SECONDARY),
                "To",
            );
            let mut people: Vec<Person> = to
                .iter()
                .filter(|a| a.always)
                .map(|a| a.person.clone())
                .collect();
            people.extend(extra.iter().cloned());
            if !people.is_empty() {
                faces::stack(&panel, w, line, &people, 20., 14., look::SAND_FILL);
            }
            let names: Vec<&str> = people.iter().map(|p| p.name.as_str()).collect();
            let said = if names.is_empty() {
                "No Fiote will answer".to_owned()
            } else if extra.is_empty() {
                names.join(", ")
            } else {
                format!("{} this time", names.join(", "))
            };
            w.label(
                line,
                LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                look::text(look::SMALL, look::INK),
                &said,
            );
            w.semantics(
                line,
                Semantics {
                    role: Role::Button,
                    name: Some("To".into()),
                    value: Some(said.into()),
                    ..Default::default()
                },
            );
        });
    });
}

/// The picker of who answers the person's messages in this thread: Always or When mentioned,
/// for each Fiote and person here. It changes only the person's own recipients.
fn picker(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx) {
    let thread = p.thread.borrow().clone();
    if thread.is_empty() {
        return;
    }
    let panel = p.clone();
    let build: Builder = Rc::new(move |w: &mut World, _, root| {
        let col = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.)
                .scroll_y(),
            look::floating_visual(),
        );
        // Recipients are the person's own: the picker is theirs.
        let body = operator_group(w, col);
        look::paragraph(
            w,
            body,
            look::SMALL,
            SECONDARY,
            "Only for your messages. Others here choose their own.",
        );
        let p = panel.clone();
        let thread = thread.clone();
        w.effect(move |w| {
            w.get(p.redraw);
            let data = p.data.borrow().clone();
            let Some(s) = data else { return };
            let (people, chosen) = addressable(&s.visible);
            w.untrack(|w| {
                for person in people {
                    let mode = chosen
                        .iter()
                        .find(|(id, _)| *id == person.id)
                        .map(|(_, always)| *always);
                    let line = w.node(
                        body,
                        NodeKind::Box,
                        LayoutStyle::row()
                            .w(Sizing::Fill(1.))
                            .gap(6.)
                            .align(Align::Start, Align::Centre),
                        Visual::NONE,
                    );
                    faces::face(
                        w,
                        line,
                        &person.id,
                        &person.name,
                        &person.initials,
                        person.tint,
                        person.fiote(),
                        20.,
                    );
                    w.label(
                        line,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::BODY, look::INK),
                        &person.name,
                    );
                    let modes: &[(&str, bool)] = if person.id == AUTOMATIC {
                        &[("Always", true)]
                    } else {
                        &[("Always", true), ("When mentioned", false)]
                    };
                    for &(label, always) in modes {
                        let on = mode == Some(always);
                        let (q, id, thread) = (p.clone(), person.id.clone(), thread.clone());
                        let chosen = chosen.clone();
                        let n = plain(w, line, label, move |w| {
                            let mut next: Vec<Value> = chosen
                                .iter()
                                .filter(|(other, _)| *other != id)
                                .map(|(other, a)| {
                                    json!({"id":other,"mode":if *a {"always"} else {"mentioned"}})
                                })
                                .collect();
                            if !on {
                                next.push(
                                    json!({"id":id,"mode":if always {"always"} else {"mentioned"}}),
                                );
                            }
                            q.call(w, "Recipients", json!({"thread":thread,"recipients":next}));
                        });
                        w.semantics(
                            n,
                            Semantics {
                                role: Role::Button,
                                name: Some(format!("{label} · {}", person.name).into()),
                                checked: Some(on),
                                ..Default::default()
                            },
                        );
                    }
                }
            });
        });
    });
    popup::open(
        w,
        anchor,
        PopupDef {
            title: "To".into(),
            size: [360., 320.],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        None,
    );
}

/// What moves in the shown thread now: who works, writes or waits; Fiotes answering each other;
/// replies that failed.
#[derive(Clone, Default, PartialEq)]
struct Moving {
    said: String,
    /// The Fiotes replying now: (record, name).
    replying: Vec<(String, String)>,
    /// The Fiotes whose reply failed: (record, name).
    failed: Vec<(String, String)>,
}

fn moving(s: &Value, talk: Option<String>) -> Moving {
    let people: Vec<Person> = array(&s["participants"])
        .iter()
        .filter_map(|v| serde_json::from_value::<Person>(v.clone()).ok())
        .collect();
    let names = |activity: &str| -> Vec<&str> {
        people
            .iter()
            .filter(|p| p.activity == activity)
            .map(|p| p.name.as_str())
            .collect()
    };
    let line = |names: Vec<&str>, one: &str, many: &str| match names.as_slice() {
        [] => None,
        [only] => Some(format!("{only} {one}")),
        [a, b] => Some(format!("{a} and {b} {many}")),
        [a, rest @ ..] => Some(format!("{a} and {} others {many}", rest.len())),
    };
    let said = talk
        .into_iter()
        .chain(
            [
                line(names("writing"), "is writing…", "are writing…"),
                line(names("working"), "is working…", "are working…"),
                line(names("waiting"), "is waiting…", "are waiting…"),
            ]
            .into_iter()
            .flatten(),
        )
        .collect::<Vec<_>>()
        .join(" · ");
    let of = |activity: &[&str]| -> Vec<(String, String)> {
        people
            .iter()
            .filter(|p| p.fiote() && activity.contains(&p.activity.as_str()))
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect()
    };
    Moving {
        said,
        replying: of(&["working", "writing", "waiting"]),
        failed: of(&["failed"]),
    }
}

/// What moves in the shown thread, under its last message: who is writing or working, Fiotes
/// answering each other, with Stop; a reply that failed, with Ask again.
pub(super) fn activity(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let panel = p.clone();
    let now = w.memo(move |w| {
        w.get(panel.redraw);
        w.get(panel.rows);
        let talk = row(&panel, w).and_then(|r| r.talking());
        let data = panel.data.borrow().clone();
        data.map(|s| moving(&s.visible, talk)).unwrap_or_default()
    });
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .max_w(720.)
            .gap(4.),
        Visual::NONE,
    );
    let top = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let n = w.bound_label(
        top,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::SMALL, SECONDARY),
        move |w| w.read(now).said.into(),
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("Who is writing".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let replying = w.memo(move |w| w.read(now).replying);
    let stop = w.node(top, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let panel = p.clone();
    w.effect(move |w| {
        let replying = w.read(replying);
        if replying.is_empty() {
            return;
        }
        let p = panel.clone();
        w.untrack(|w| {
            let anchor = Rc::new(Cell::new(lince_content::rows::NIL));
            let at = anchor.clone();
            let n = plain(w, stop, "Stop", move |w| {
                if let [(id, _)] = replying.as_slice() {
                    stop_fiote(&p, w, id);
                } else {
                    stop_list(&p, w, at.get(), replying.clone());
                }
            });
            anchor.set(n);
        });
    });
    let failed = w.memo(move |w| w.read(now).failed);
    let panel = p.clone();
    w.effect(move |w| {
        let failed = w.read(failed);
        w.untrack(|w| {
            for (id, name) in failed {
                let line = w.node(
                    col,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .gap(8.)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                w.label(
                    line,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::SMALL, look::DANGER),
                    &format!("{name} couldn't answer"),
                );
                let (p, thread) = (panel.clone(), panel.thread.borrow().clone());
                let n = plain(w, line, "Ask again", move |w| {
                    p.quiet(
                        w,
                        "AskAgain",
                        json!({"thread":thread,"fiote":id}),
                        |p, w, reply| {
                            if reply.is_some() {
                                w.notify(p.redraw.id);
                            }
                        },
                    );
                });
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Button,
                        name: Some(format!("Ask {name} again").into()),
                        ..Default::default()
                    },
                );
            }
        });
    });
}

/// Ends one Fiote's reply in the shown thread; the others go on.
fn stop_fiote(p: &Rc<Panel>, w: &mut World, fiote: &str) {
    let thread = p.thread.borrow().clone();
    p.quiet(
        w,
        "StopFiote",
        json!({"thread":thread,"fiote":fiote}),
        |p, w, reply| {
            if reply.is_some() {
                w.set(p.status, "Stopped".into());
            }
        },
    );
}

/// Several replies run: who to stop, or all of them.
fn stop_list(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx, replying: Vec<(String, String)>) {
    let height = 16. + 34. * (replying.len() + 1) as f32;
    let panel = p.clone();
    let build: Builder = Rc::new(move |w: &mut World, _, root| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(4.),
            look::floating_visual(),
        );
        for (id, name) in &replying {
            let (p, id) = (panel.clone(), id.clone());
            plain(w, col, &format!("Stop {name}"), move |w| {
                stop_fiote(&p, w, &id)
            });
        }
        let (p, all) = (panel.clone(), replying.clone());
        plain(w, col, "Stop all", move |w| {
            for (id, _) in &all {
                stop_fiote(&p, w, id);
            }
        });
        if let Some(first) = first_focusable(w, col) {
            w.set_focus(Some(first));
        }
    });
    popup::open(
        w,
        anchor,
        PopupDef {
            title: "Stop".into(),
            size: [240., height.min(320.)],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        None,
    );
}

/// The workspace access the shown thread holds, under its title: a mark that opens its controls
/// (share the sketch view, stop sharing, revoke). Nothing while it holds none.
fn access_mark(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, thread: &str) {
    let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>() else {
        return;
    };
    let (item, id) = (p.item, thread.to_owned());
    let held = w.memo(move |w| {
        (grants.list)(w, item)
            .into_iter()
            .filter(|g| g.thread == id)
            .map(|g| g.allows)
            .collect::<Vec<_>>()
    });
    let slot = w.node(parent, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let (panel, thread) = (p.clone(), thread.to_owned());
    w.effect(move |w| {
        let held = w.read(held);
        if held.is_empty() {
            return;
        }
        let (p, thread) = (panel.clone(), thread.clone());
        w.untrack(|w| {
            let anchor = Rc::new(Cell::new(lince_content::rows::NIL));
            let at = anchor.clone();
            let said = format!("Workspace access · {}", held.join(", "));
            let n = plain(w, slot, &said, move |w| {
                access_popover(&p, w, at.get(), &thread)
            });
            anchor.set(n);
            w.semantics(
                n,
                Semantics {
                    role: Role::Button,
                    name: Some("Workspace access".into()),
                    value: Some(said.into()),
                    ..Default::default()
                },
            );
        });
    });
}

/// The workspace access controls in a popover: what the strip shows, or each grant to revoke.
fn access_popover(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx, thread: &str) {
    let (panel, thread) = (p.clone(), thread.to_owned());
    let build: Builder = Rc::new(move |w: &mut World, _, root| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.),
            look::floating_visual(),
        );
        // Access is the operator's to share or take back.
        let body = operator_group(w, col);
        let controls = panel.access.borrow().clone();
        if let Some(controls) = controls {
            controls(w, body);
            return;
        }
        let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>() else {
            return;
        };
        let item = panel.item;
        for g in (grants.list)(w, item)
            .into_iter()
            .filter(|g| g.thread == thread)
        {
            let line = look::wrap_row(w, body);
            look::label(
                w,
                line,
                look::BODY,
                look::INK,
                &format!("{} · {}", g.target, g.allows),
            );
            let (grants, key) = (grants.clone(), g.key.clone());
            plain(w, line, "Revoke", move |w| (grants.revoke)(w, &key));
        }
    });
    popup::open(
        w,
        anchor,
        PopupDef {
            title: "Workspace access".into(),
            size: [420., 180.],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        None,
    );
}
