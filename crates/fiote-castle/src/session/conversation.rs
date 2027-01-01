use super::*;
use lince_content::{reactive::Memo, style::Align, world::FieldBinding};

fn row(p: &Panel, w: &World) -> Option<Row> {
    let thread = p.thread.borrow().clone();
    w.peek(p.rows)?.iter().find(|r| r.thread == thread).cloned()
}

pub(super) fn shell(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad_xy(16., 8.)
            .gap(8.),
        Visual::NONE,
    )
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, narrow: Memo<bool>) {
    let refocus = p.refocus.get();
    if matches!(refocus, Refocus::Menu | Refocus::OpenMenu(_)) {
        p.refocus.set(Refocus::Nothing);
    }
    let col = shell(w, body);
    let header = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .align(Align::Start, Align::Start),
        Visual::NONE,
    );
    let compact = p.compact.get();
    let drawer = sidebar::drawer_slot(w, header);
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(narrow) && !compact {
            w.untrack(|w| sidebar::drawer_button(&panel, w, drawer, "Threads"));
        }
    });
    if !p.thread.borrow().is_empty() {
        to_line(p, w, header);
    }
    let heading = w.node(
        header,
        NodeKind::Box,
        LayoutStyle {
            padding: [0., 0., 8., 0.],
            ..LayoutStyle::column().w(Sizing::Fill(1.)).gap(2.).clip()
        },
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
    no_account(p, w, view);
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
    let status = status_bar::mount(p, w, handle.controls);
    let context = w.node(
        status,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .align(Align::End, Align::Centre),
        Visual::NONE,
    );
    let defaults = p.defaults;
    settings::parts::only_when(w, context, move |w| {
        w.get(defaults)["show_context"] != false
    });
    meter::mount(p, w, context, col, handle.draft_bytes.clone(), None);
    p.handle.replace(Some(handle.clone()));
    let panel = p.clone();
    w.on_cleanup(move |_| {
        panel.handle.take();
    });
    let field = match w.schema.id("head") {
        Some(head) => {
            let field = w.field(
                heading,
                LayoutStyle {
                    padding: [0., 2., 2., 2.],
                    ..LayoutStyle::default().w(Sizing::Fill(1.)).clip()
                },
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
    p.title.borrow_mut().clear();
    if let Some(field) = field {
        let panel = p.clone();
        w.effect(move |w| {
            let shown = w.field_value(field).map(|(t, _)| t.trim().to_owned());
            if let Some(t) = shown.filter(|t| !t.is_empty()) {
                panel.title.replace(t);
            }
        });
    }
    let meta = w.node(
        heading,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.)).gap(8.),
        Visual::NONE,
    );
    let slot = w.node(meta, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let panel = p.clone();
    let access = w.memo(move |w| {
        w.get(panel.redraw);
        let status = panel.data.borrow();
        project_access(&status.as_ref()?.visible)
    });
    let panel = p.clone();
    w.effect(move |w| {
        let Some((label, tip)) = w.read(access) else {
            return;
        };
        let panel = panel.clone();
        w.untrack(|w| {
            let b = w.label(
                meta,
                LayoutStyle::default()
                    .pad_xy(0., 4.)
                    .min_w(look::MIN_TARGET)
                    .min_h(look::MIN_TARGET),
                look::text(look::SMALL, SECONDARY),
                label,
            );
            pressable(w, b, label, move |w| panel.open_page(w, Page::Details));
            w.rows.handlers.entry(b).or_default().tooltip = Some(tip.into());
        });
    });
    let (rows, id) = (p.rows, thread.clone());
    let from = w.memo(move |w| {
        w.get(rows)
            .iter()
            .find(|r| r.thread == id)
            .and_then(|r| r.source.clone().map(|s| (s, r.source_title.clone())))
    });
    let (page, open, item) = (page.clone(), handle.open.clone(), p.item);
    w.effect(move |w| {
        let Some((record, name)) = w.read(from) else {
            return;
        };
        let (page, open) = (page.clone(), open.clone());
        w.untrack(|w| {
            let name = if name.is_empty() {
                "Open its Record"
            } else {
                name.as_str()
            };
            let n = w.label(
                slot,
                LayoutStyle::default()
                    .pad_xy(0., 4.)
                    .min_w(look::MIN_TARGET)
                    .min_h(look::MIN_TARGET),
                look::text(look::SMALL, SECONDARY),
                name,
            );
            pressable(w, n, name, move |w| {
                if let Some(id) = (page.record)(w, item, &record) {
                    open(w, id);
                }
            });
            w.rows.handlers.entry(n).or_default().tooltip = Some("Open the thread's Record".into());
        });
    });
    let marks = w.node(
        heading,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(12.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    (handle.live_call)(w, marks);
    access_mark(p, w, marks, &thread);
    if compact {
        let panel = p.clone();
        open_full(w, header, "Open in Xeno", move |w| place(&panel, w, false));
    }
    let panel = p.clone();
    let anchor = Rc::new(Cell::new((
        lince_content::rows::NIL,
        [lince_content::rows::NIL; 2],
    )));
    let at = anchor.clone();
    let (more, under) = end(w, header, 30., [MENU_W, CALL_W], move |w, slot| {
        more_button(w, slot, "Thread menu", move |w| {
            let (more, under) = at.get();
            menu(&panel, w, more, under.map(PopoverAnchor::Control), field)
        })
    });
    anchor.set((more, under));
    w.semantics(
        more,
        Semantics {
            role: Role::Button,
            name: Some("Thread menu".into()),
            expanded: Some(false),
            ..Default::default()
        },
    );
    if let Refocus::OpenMenu(point) = refocus {
        p.focus.set(false);
        let panel = p.clone();
        let id = w.after(0, move |w| {
            if w.rows.is_live(more) {
                menu(&panel, w, more, [PopoverAnchor::Point(point); 2], field);
            }
        });
        w.on_cleanup(move |w| w.cancel_timer(id));
    } else if refocus == Refocus::Menu {
        w.set_focus(Some(more));
    }
    let first = p.first.borrow().clone();
    if let Some((_, text, files)) = first.filter(|(id, ..)| *id == thread) {
        p.first.take();
        if !files.is_empty() {
            (handle.attach)(w, files);
        }
        (handle.submit)(w, &text);
        (handle.focus)(w);
    } else if p.focus.replace(false) {
        (handle.focus)(w);
    }
}

fn project_access(s: &Value) -> Option<(&'static str, String)> {
    let record = text(s, "record");
    if record.is_empty() || !s["agent"].is_null() {
        return None;
    }
    if array(&s["thread_choices"])
        .iter()
        .any(|c| text(c, "fiote") == record && c["chat_only"] == true)
    {
        return Some((
            "Chat only",
            "Turn off Chat only in Who answers to use tools".into(),
        ));
    }
    let project = &s["project"];
    let (level, directory, scope) = if text(project, "directory").is_empty() {
        let folder = &s["working_directory"];
        ("commands", text(folder, "effective"), text(folder, "scope"))
    } else {
        (
            text(project, "access"),
            text(project, "directory"),
            text(s, "project_scope"),
        )
    };
    if directory.is_empty() {
        return Some((
            "No folder",
            "Choose a project folder in Thread details for files and commands".into(),
        ));
    }
    let level = if project["policy"]["goal"] == "investigate" {
        "read"
    } else {
        level
    };
    let label = match level {
        "commands" if scope == "unrestricted" => "Unrestricted",
        "commands" if scope == "bypass" => "Read siblings",
        "commands" => "Commands enabled",
        "edit" => "Edit files",
        _ => "Read files",
    };
    Some((
        label,
        format!("{label} · {directory} · Open Thread details"),
    ))
}

#[test]
fn access_label_respects_chat_only_and_thread_overrides() {
    let mut s = json!({"record":"a"});
    let label = |s: &Value| project_access(s).unwrap().0;
    assert_eq!(label(&s), "No folder");
    s["working_directory"] = json!({"effective":"/shared"});
    assert_eq!(label(&s), "Commands enabled");
    s["working_directory"]["scope"] = json!("unrestricted");
    assert_eq!(label(&s), "Unrestricted");
    s["project"] = json!({"directory":"/other","access":"commands"});
    assert_eq!(label(&s), "Commands enabled");
    s["project_scope"] = json!("bypass");
    assert_eq!(label(&s), "Read siblings");
    s["project"] = json!({"directory":"/other","access":"read"});
    assert_eq!(label(&s), "Read files");
    s["thread_choices"] = json!([{"fiote":"a","chat_only":true}]);
    assert_eq!(label(&s), "Chat only");
    s["agent"] = json!({});
    assert!(project_access(&s).is_none());
}

fn provider_recipient(s: &Value) -> Option<String> {
    let (people, chosen) = addressable(s);
    let mut failed = people
        .iter()
        .filter(|p| p.fiote() && p.activity == "failed");
    if let Some(first) = failed.next() {
        return failed.next().is_none().then(|| first.id.clone());
    }
    let mut recipients = chosen.iter().filter(|(_, always)| *always);
    let (id, _) = recipients.next()?;
    if recipients.next().is_some() {
        return None;
    }
    if id == AUTOMATIC {
        return s["intake"]["record"].as_str().map(str::to_owned);
    }
    people
        .iter()
        .any(|p| p.fiote() && p.id == *id)
        .then(|| id.clone())
}

fn no_account(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    p.ask_accounts(w);
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)),
        Visual::NONE,
    );
    let (panel, accounts) = (p.clone(), p.accounts);
    w.effect(move |w| {
        let none = w.get(accounts).as_array().is_some_and(Vec::is_empty);
        if !none {
            return;
        }
        let p = panel.clone();
        w.untrack(|w| {
            let moment = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .max_w(720.)
                    .pad_xy(0., 16.)
                    .gap(8.),
                Visual::NONE,
            );
            if !crate::character::portrait(w, moment) {
                faces::face(w, moment, "fiote", "Fiote", "", 0, true, 48.);
            }
            look::paragraph(
                w,
                moment,
                look::BODY,
                look::INK,
                "Connect a provider to talk with Fiote",
            );
            let buttons = w.node(moment, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
            let q = p.clone();
            let connect = main_button(w, buttons, "Connect a provider", move |w| {
                let recipient = q
                    .data
                    .borrow()
                    .as_ref()
                    .and_then(|s| provider_recipient(&s.visible));
                if let Some(id) = recipient {
                    settings::connect_for(&q, w, &id);
                } else {
                    settings::connect(&q, w);
                }
            });
            w.part_key(connect, "geist-authority");
            look::paragraph(
                w,
                moment,
                look::SMALL,
                SECONDARY,
                "You can write to people without one",
            );
        });
    });
}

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

const MENU_W: f32 = 200.;
const CALL_W: f32 = 320.;

fn menu(
    p: &Rc<Panel>,
    w: &mut World,
    anchor: NodeIdx,
    under: [PopoverAnchor; 2],
    title: Option<NodeIdx>,
) {
    let shown = row(p, w);
    let companions = if w.ext::<Manifest>().is_some() && !p.thread.borrow().is_empty() {
        if *p.data_thread.borrow() == *p.thread.borrow() {
            p.data
                .borrow()
                .as_ref()
                .map(|s| companions(&s.visible))
                .unwrap_or_default()
        } else {
            shown
                .iter()
                .flat_map(|r| r.participants.iter())
                .filter(|who| who.fiote())
                .map(|who| (who.id.clone(), who.name.clone()))
                .collect()
        }
    } else {
        Vec::new()
    };
    let lines = 6
        + usize::from(!companions.is_empty())
        + usize::from(shown.as_ref().is_some_and(|r| r.task.is_some()))
        - usize::from(p.compact.get());
    let panel = p.clone();
    let build = move |w: &mut World, root: NodeIdx, close: &Rc<dyn Fn(&mut World)>| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(4.)
                .clip(),
            Visual::NONE,
        );
        let p = panel.clone();
        let (c, field) = (close.clone(), title);
        menu_line(w, col, "Rename", move |w| {
            c(w);
            if let Some(field) = field.filter(|f| w.rows.is_live(*f)) {
                w.set_focus(Some(field));
            }
        });
        let pinned = shown.as_ref().is_some_and(|r| r.pinned);
        let (q, c) = (p.clone(), close.clone());
        menu_line(w, col, if pinned { "Unpin" } else { "Pin" }, move |w| {
            c(w);
            let thread = q.thread.borrow().clone();
            q.mark(w, &thread, Some(!pinned));
        });
        if let Some(task) = shown.as_ref().and_then(|r| r.task.clone()) {
            let (q, c) = (p.clone(), close.clone());
            menu_line(w, col, "Open task", move |w| {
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
        menu_line(w, col, "Call", move |w| {
            c(w);
            call(&q, w, anchor, under[1]);
        });
        if !companions.is_empty() {
            let (q, c, choices) = (p.clone(), close.clone(), companions.clone());
            menu_line(w, col, "Manifest Lynx", move |w| {
                c(w);
                let Some(host) = w.ext::<Manifest>() else {
                    return;
                };
                let place = q.item;
                let thread = q.thread.borrow().clone();
                let source = q.source.borrow().clone();
                let candidates: Vec<_> = choices
                    .iter()
                    .map(|(fiote, name)| Companion {
                        fiote: fiote.clone(),
                        name: name.clone(),
                        thread: thread.clone(),
                        source: source.clone(),
                    })
                    .collect();
                if let [one] = candidates.as_slice() {
                    (host.0)(w, place, one.clone());
                    return;
                }
                let height = menu_height(w, place, candidates.len().min(8));
                popover_at(
                    w,
                    anchor,
                    under[1],
                    "Manifest Lynx",
                    [MENU_W.max(248.), height],
                    move |w, root, close| {
                        let (viewport, col) = scroll_page(w, root);
                        for who in candidates.clone() {
                            let (host, c) = (host.clone(), close.clone());
                            let name = who.name.clone();
                            menu_line(w, col, &name, move |w| {
                                c(w);
                                (host.0)(w, place, who.clone())
                            });
                        }
                        viewport
                    },
                    None,
                );
            });
        }
        if !p.compact.get() {
            let (q, c) = (p.clone(), close.clone());
            menu_line(w, col, "Place on canvas", move |w| {
                c(w);
                place(&q, w, true);
            });
        }
        let (q, c) = (p.clone(), close.clone());
        menu_line(w, col, "Thread details", move |w| {
            c(w);
            q.open_page(w, Page::Details);
        });
        let (q, c) = (p.clone(), close.clone());
        menu_line(w, col, "Delete thread", move |w| {
            c(w);
            let handle = q.handle.borrow().clone();
            if let Some(handle) = handle {
                (handle.delete)(w);
            }
        });
        col
    };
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
    let height = menu_height(w, p.item, lines);
    let popup = popover_at(
        w,
        anchor,
        under[0],
        "Thread menu",
        [MENU_W, height],
        build,
        Some(Rc::new(move |w: &mut World| set(w, false))),
    );
    set(w, popup.is_some());
}

fn companions(s: &Value) -> Vec<(String, String)> {
    let (people, to) = addressable(s);
    let mut seen = BTreeSet::new();
    let mut choices: Vec<_> = people
        .into_iter()
        .filter(|p| {
            p.fiote()
                && !p.id.is_empty()
                && seen.insert(p.id.clone())
                && (to.iter().any(|(id, _)| id == &p.id)
                    || array(&s["participants"])
                        .iter()
                        .any(|v| text(v, "id") == p.id))
        })
        .map(|p| {
            let name = if p.name.trim().is_empty() {
                "Fiote".to_string()
            } else {
                p.name
            };
            (p.id, name)
        })
        .collect();
    if choices.is_empty()
        && let Some(f) = array(&s["fiotes"])
            .iter()
            .find(|f| !text(s, "record").is_empty() && text(f, "record") == text(s, "record"))
    {
        choices.push((text(f, "record").to_owned(), text(f, "title").to_owned()));
    }
    choices
}

#[test]
fn manifest_uses_fiotes_in_this_thread() {
    let status = json!({"participants":[{"id":"human","name":"Ada","kind":"person"},{"id":"agent","name":"Ash","kind":"fiote"}],"fiotes":[{"record":"agent","title":"Ash"},{"record":"elsewhere","title":"Fern"},{"record":"second","title":"Snow"}],"recipients":[{"id":"second"}]});
    assert_eq!(
        companions(&status),
        vec![
            ("agent".into(), "Ash".into()),
            ("second".into(), "Snow".into())
        ]
    );
    assert!(companions(&json!({"participants":[{"id":"human","kind":"person"}]})).is_empty());
}

fn menu_height(w: &World, item: ItemId, lines: usize) -> f32 {
    let theme = w.theme_of(item);
    let (font, pad) = (theme.font(), theme.padding());
    let line = (look::BODY * font * look::LINE_HEIGHT + 2. * look::BUTTON_PAD[1] * pad)
        .max(look::BUTTON_MIN_H);
    line * lines as f32 + 2. * 4. * pad + 2.
}

fn menu_line(w: &mut World, col: NodeIdx, s: &str, f: impl Fn(&mut World) + 'static) -> NodeIdx {
    let n = plain(w, col, s, f);
    w.set_layout(n, look::button_layout().w(Sizing::Fill(1.)));
    n
}

fn call(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx, under: PopoverAnchor) {
    let Some(handle) = p.handle.borrow().clone() else {
        return;
    };
    let build = move |w: &mut World, root: NodeIdx, _: &Rc<dyn Fn(&mut World)>| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.)
                .clip(),
            Visual::NONE,
        );
        (handle.call)(w, col);
        col
    };
    popover_at(w, anchor, under, "Call", [CALL_W, 220.], build, None);
}

const AUTOMATIC: &str = "automatic";

#[derive(Clone, PartialEq)]
struct Addressed {
    person: Person,
    always: bool,
}

fn addressable(s: &Value) -> (Vec<Person>, Vec<(String, bool)>) {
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
        let mut to: Vec<Addressed> = chosen
            .into_iter()
            .filter_map(|(id, always)| {
                let person = people.iter().find(|p| p.id == id).cloned()?;
                Some(Addressed { person, always })
            })
            .collect();
        let mut extra: Vec<Person> = people
            .iter()
            .filter(|p| p.id != AUTOMATIC)
            .filter(|p| mentioned.iter().any(|m| m.eq_ignore_ascii_case(&p.name)))
            .filter(|p| !to.iter().any(|a| a.always && a.person.id == p.id))
            .cloned()
            .collect();
        for person in to.iter_mut().map(|a| &mut a.person).chain(&mut extra) {
            if array(&s.visible["thread_choices"])
                .iter()
                .any(|choice| text(choice, "fiote") == person.id && choice["chat_only"] == true)
            {
                person.name.push_str(" · ");
                person.name.push_str(look::tr(look::Tr::FioteChatOnly));
            }
        }
        (to, extra)
    });
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(2.)
            .pad_xy(4., 2.)
            .min_w(look::MIN_TARGET)
            .min_h(look::BUTTON_MIN_H)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    look::hover_visual(
        w,
        line,
        Visual::NONE,
        Visual {
            fill: HOVER,
            ..Visual::NONE
        },
    );
    let panel = p.clone();
    recipient_toggle(p, w, line, move |w, close| picker(&panel, w, line, close));
    w.rows.handlers.entry(line).or_default().tooltip =
        Some("Choose who answers your messages here".into());
    let panel = p.clone();
    w.effect(move |w| {
        let (to, extra) = w.read(addressed);
        w.untrack(|w| {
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
            if people.len() <= 3 {
                w.label(
                    line,
                    LayoutStyle::default(),
                    look::text(look::BODY, look::INK),
                    "+",
                );
            }
            w.rows.handlers.entry(line).or_default().tooltip =
                Some(format!("To · {said} · Choose who answers").into());
            w.semantics(
                line,
                Semantics {
                    role: Role::Button,
                    name: Some("To".into()),
                    value: Some(said.into()),
                    expanded: Some(
                        w.rows
                            .semantics
                            .get(&line)
                            .and_then(|s| s.expanded)
                            .unwrap_or(false),
                    ),
                    ..Default::default()
                },
            );
        });
    });
}

fn picker(
    p: &Rc<Panel>,
    w: &mut World,
    anchor: NodeIdx,
    closed: lince_controls::popup::OnClose,
) -> Option<ItemId> {
    let thread = p.thread.borrow().clone();
    if thread.is_empty() {
        return None;
    }
    let panel = p.clone();
    let build = move |w: &mut World, root: NodeIdx, _: &Rc<dyn Fn(&mut World)>| {
        let col = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.)
                .scroll_y(),
            Visual::NONE,
        );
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
        let again: Rc<RefCell<Option<String>>> = Rc::default();
        let drawn: Rc<RefCell<Vec<(NodeIdx, String)>>> = Rc::default();
        let roster = w.memo(move |w| {
            w.get(p.redraw);
            p.data.borrow().as_ref().map(|s| addressable(&s.visible))
        });
        let p = panel.clone();
        w.effect(move |w| {
            let Some((people, chosen)) = w.read(roster) else {
                return;
            };
            let (again, drawn) = (again.clone(), drawn.clone());
            w.untrack(|w| {
                let wanted = again.borrow_mut().take();
                let (keep, list) = (again.clone(), drawn.clone());
                w.on_cleanup(move |w| {
                    let focus = w.focus.map(|f| f.1);
                    let mut list = list.borrow_mut();
                    if let Some((_, key)) = list.iter().find(|(n, _)| Some(*n) == focus) {
                        keep.replace(Some(key.clone()));
                    }
                    list.clear();
                });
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
                    let photo = faces::of(w, line, &person, 20.);
                    p.actor_link(w, photo, &person.id, &person.name, person.fiote());
                    let name = words(
                        w,
                        line,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::BODY, look::INK),
                        &person.name,
                    );
                    p.actor_link(w, name, &person.id, &person.name, person.fiote());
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
                        let key = format!("{}\u{1f}{label}", person.id);
                        if wanted.as_deref() == Some(key.as_str()) {
                            w.set_focus(Some(n));
                        }
                        drawn.borrow_mut().push((n, key));
                    }
                }
            });
        });
        col
    };
    popover(w, anchor, "To", [360., 320.], build, Some(closed))
}

#[derive(Clone, Default, PartialEq)]
struct Moving {
    said: String,
    replying: Vec<(String, String)>,
    failed: Vec<((String, String), Failure)>,
}

fn moving(s: &Value, talk: Option<String>, asking: &[String]) -> Moving {
    let people: Vec<Person> = array(&s["participants"])
        .iter()
        .filter_map(|v| serde_json::from_value::<Person>(v.clone()).ok())
        .collect();
    let names = |activity: &str| -> Vec<&str> {
        people
            .iter()
            .filter(|p| p.activity == activity && !asking.contains(&p.id))
            .map(|p| p.name.as_str())
            .collect()
    };
    let line = |names: Vec<&str>, one: &str, many: &str| match names.as_slice() {
        [] => None,
        [only] => Some(format!("{only} {one}")),
        [a, b] => Some(format!("{a} and {b} {many}")),
        [a, rest @ ..] => Some(format!("{a} and {} others {many}", rest.len())),
    };
    let mut waited: Vec<String> = people
        .iter()
        .filter(|p| p.fiote() && p.waited_for())
        .map(|p| p.name.clone())
        .collect();
    for entry in array(&s["waiting"]) {
        let id = text(entry, "fiote");
        let name = match text(entry, "name") {
            "" => people
                .iter()
                .find(|p| p.id == id)
                .map_or(id, |p| p.name.as_str()),
            name => name,
        };
        if !name.is_empty() && !waited.iter().any(|n| n == name) {
            waited.push(name.to_owned());
        }
    }
    let waits = (!waited.is_empty()).then(|| format!("Waits for {}", waited.join(", ")));
    let said = talk
        .into_iter()
        .chain(
            [
                line(names("writing"), "is writing…", "are writing…"),
                line(names("working"), "is working…", "are working…"),
                waits,
            ]
            .into_iter()
            .flatten(),
        )
        .collect::<Vec<_>>()
        .join(" · ");
    Moving {
        said,
        replying: people
            .iter()
            .filter(|p| {
                p.fiote()
                    && (p.replying
                        || matches!(p.activity.as_str(), "working" | "writing" | "waiting"))
            })
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect(),
        failed: people
            .iter()
            .filter(|p| p.fiote() && p.activity == "failed")
            .map(|p| {
                (
                    (p.id.clone(), p.name.clone()),
                    p.failure.clone().unwrap_or_default(),
                )
            })
            .collect(),
    }
}

pub(super) fn activity(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let panel = p.clone();
    let grants = w.ext::<lince_component_hosts::FioteGrants>();
    let now = w.memo(move |w| {
        w.get(panel.redraw);
        w.get(panel.rows);
        let talk = row(&panel, w).and_then(|r| r.talking());
        let asking: Vec<_> = grants
            .iter()
            .flat_map(|g| (g.pending)(w, panel.item))
            .filter_map(|(thread, record)| (thread == *panel.thread.borrow()).then_some(record))
            .collect();
        let data = panel.data.borrow().clone();
        data.map(|s| moving(&s.visible, talk, &asking))
            .unwrap_or_default()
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
    let failed = w.memo(move |w| w.read(now).failed);
    let panel = p.clone();
    w.effect(move |w| {
        let failed = w.read(failed);
        w.untrack(|w| {
            for ((id, name), failure) in failed {
                let line = w.node(
                    col,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .gap(8.)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                let said = match failure.reason.trim() {
                    "" => format!("{name} couldn't answer"),
                    reason => format!("{name} couldn't answer. {reason}"),
                };
                words(
                    w,
                    line,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::SMALL, look::DANGER),
                    &said,
                );
                if failure.repair == "sign-in" {
                    let (p, fiote) = (panel.clone(), id.clone());
                    let n = plain(w, line, "Sign in again", move |w| {
                        settings::open_account_of(&p, w, &fiote)
                    });
                    w.part_key(n, "geist-authority");
                } else if failure.repair == "choose-model" {
                    let p = panel.clone();
                    let n = plain(w, line, "Choose a model", move |w| {
                        p.open_page(w, Page::Details);
                    });
                    w.part_key(n, "geist-authority");
                }
                let (p, thread) = (panel.clone(), panel.thread.borrow().clone());
                let pending = w.signal(false);
                let n = look::guarded_button(w, line, "Ask again", pending, move |w| {
                    w.set(pending, true);
                    p.quiet(
                        w,
                        "AskAgain",
                        json!({"thread":thread,"fiote":id}),
                        move |p, w, reply| {
                            if w.peek(pending).is_some() {
                                w.set(pending, false);
                            }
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

pub(super) fn stop(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let panel = p.clone();
    let replying = w.memo(move |w| {
        w.get(panel.redraw);
        let data = panel.data.borrow().clone();
        data.map(|s| moving(&s.visible, None, &[]).replying)
            .unwrap_or_default()
    });
    let stop = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().align(Align::Start, Align::Centre),
        Visual::NONE,
    );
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
}

fn stop_fiote(p: &Rc<Panel>, w: &mut World, fiote: &str) {
    let thread = p.thread.borrow().clone();
    p.interrupt_workspace(w, Some((fiote, &thread)));
    p.quiet(
        w,
        "StopFiote",
        json!({"thread":thread,"fiote":fiote}),
        |p, w, reply| {
            if reply.is_some() {
                w.set(p.status, "".into());
            }
        },
    );
}

fn stop_list(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx, replying: Vec<(String, String)>) {
    let height = 16. + 34. * (replying.len() + 1) as f32;
    let panel = p.clone();
    let build = move |w: &mut World, root: NodeIdx, close: &Rc<dyn Fn(&mut World)>| {
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(4.),
            Visual::NONE,
        );
        for (id, name) in &replying {
            let (p, id, c) = (panel.clone(), id.clone(), close.clone());
            menu_line(w, col, &format!("Stop {name}"), move |w| {
                c(w);
                stop_fiote(&p, w, &id)
            });
        }
        let (p, all, c) = (panel.clone(), replying.clone(), close.clone());
        menu_line(w, col, "Stop all", move |w| {
            c(w);
            for (id, _) in &all {
                stop_fiote(&p, w, id);
            }
        });
        col
    };
    popover(w, anchor, "Stop", [240., height.min(320.)], build, None);
}

fn access_mark(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, thread: &str) {
    let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>() else {
        return;
    };
    let show = grants.show_sketch.clone();
    let (item, id) = (p.item, thread.to_owned());
    let held = w.memo(move |w| {
        (grants.list)(w, item)
            .into_iter()
            .filter(|g| g.thread == id)
            .collect::<Vec<_>>()
    });
    let slot = look::wrap_row(w, parent);
    let (panel, thread) = (p.clone(), thread.to_owned());
    w.effect(move |w| {
        let live = w.read(held);
        let summary = match live.as_slice() {
            [] => return,
            [one] => format!("{} {}", one.who, workspace_scope(one)),
            many => {
                let count = many.len();
                let sharing = many.iter().filter(|g| g.shares_view).count();
                let scope = if many.iter().any(|g| g.relation_only) {
                    "have workspace access"
                } else {
                    "can edit sketches"
                };
                if sharing == 0 {
                    format!("{count} Fiotes {scope}")
                } else {
                    format!("{count} Fiotes {scope} · Sharing the view with {sharing}")
                }
            }
        };
        let (p, thread) = (panel.clone(), thread.clone());
        w.untrack(|w| {
            let anchor = Rc::new(Cell::new(lince_content::rows::NIL));
            let at = anchor.clone();
            let said = format!("Workspace access · {summary}");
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
            if let [one] = live.as_slice()
                && one.has_sketch
            {
                let key = one.key.clone();
                let show = show.clone();
                let n = plain(w, slot, look::tr(look::Tr::FioteShowCanvas), move |w| {
                    show(w, item, &key)
                });
                w.part_key(n, "geist-authority");
                w.rows.handlers.entry(n).or_default().keep_selection = true;
                look::tip(w, n, look::tr(look::Tr::FioteShowCanvasHelp), false);
            }
        });
    });
}

fn access_popover(p: &Rc<Panel>, w: &mut World, anchor: NodeIdx, thread: &str) {
    let (panel, thread) = (p.clone(), thread.to_owned());
    let build = move |w: &mut World, root: NodeIdx, close: &Rc<dyn Fn(&mut World)>| {
        let col = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(8.)
                .gap(8.)
                .scroll_y(),
            Visual::NONE,
        );
        let body = operator_group(w, col);
        let Some(grants) = w.ext::<lince_component_hosts::FioteGrants>() else {
            return col;
        };
        let item = panel.item;
        let (p, id, close, live) = (panel.clone(), thread.clone(), close.clone(), grants.clone());
        w.effect(move |w| {
            if !(live.list)(w, item).iter().any(|g| g.thread == id) {
                w.untrack(|w| {
                    close(w);
                    if *p.thread.borrow() == id
                        && let Some(handle) = p.handle.borrow().clone()
                    {
                        (handle.focus)(w);
                    }
                });
            }
        });
        let controls = panel.access.borrow().clone();
        if let Some(controls) = controls {
            controls(w, body);
            return col;
        }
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
                &format!("{} · {} · {}", g.who, g.target, workspace_scope(&g)),
            );
            let (grants, key) = (grants.clone(), g.key.clone());
            plain(w, line, "Revoke", move |w| (grants.revoke)(w, &key));
        }
        col
    };
    popover(w, anchor, "Workspace access", [420., 180.], build, None);
}

#[cfg(test)]
mod tests {
    use super::{moving, provider_recipient};

    #[test]
    fn a_provider_repair_follows_the_reply_even_after_automatic_changes() {
        let mut state = serde_json::json!({
            "intake":{"record":"first"},
            "recipients":[{"id":"automatic","mode":"always"}],
            "participants":[
                {"id":"first","name":"Design","kind":"fiote"},
                {"id":"second","name":"Design","kind":"fiote"},
                {"id":"friend","kind":"person"}
            ]
        });
        assert_eq!(provider_recipient(&state).as_deref(), Some("first"));
        state["recipients"][0]["id"] = "friend".into();
        assert_eq!(provider_recipient(&state), None);
        state["recipients"][0]["id"] = "first".into();
        assert_eq!(provider_recipient(&state).as_deref(), Some("first"));
        state["participants"][1]["activity"] = "failed".into();
        assert_eq!(provider_recipient(&state).as_deref(), Some("second"));
        state["participants"][0]["activity"] = "failed".into();
        assert_eq!(provider_recipient(&state), None);
    }

    #[test]
    fn only_a_live_question_keeps_stop_available() {
        let state = serde_json::json!({"participants": [
            {"id":"a","name":"Design","kind":"fiote","activity":"asked","replying":true},
            {"id":"b","name":"Research","kind":"fiote","activity":"asked"}
        ]});
        let activity = moving(&state, None, &["a".into(), "b".into()]);
        assert_eq!(activity.replying, vec![("a".into(), "Design".into())]);
        assert!(activity.said.is_empty());
    }

    #[test]
    fn a_workspace_decision_leaves_other_speakers_visible_and_both_replies_stoppable() {
        let state = serde_json::json!({"participants": [
            {"id":"a","name":"Design","kind":"fiote","activity":"working"},
            {"id":"b","name":"Research","kind":"fiote","activity":"working"}
        ]});
        let waiting = moving(&state, None, &["a".into()]);
        assert_eq!(waiting.said, "Research is working…");
        assert_eq!(waiting.replying.len(), 2);
        assert!(
            moving(&state, None, &["a".into(), "b".into()])
                .said
                .is_empty()
        );
        assert_eq!(
            moving(&state, None, &[]).said,
            "Design and Research are working…"
        );
    }
}
