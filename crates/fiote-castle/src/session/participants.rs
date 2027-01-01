use super::*;
use lince_content::text::keys::keysym;
use lince_controls::icon::{self, Icon};

const AUTO: &str = "automatic";
const WIDTH: f32 = 276.;

pub(super) fn close(p: &Panel, w: &mut World) {
    w.set(p.people_open, false);
    let n = p.people_button.get();
    if w.rows.is_live(n) {
        w.set_focus(Some(n))
    }
}

pub(super) fn split(
    p: &Rc<Panel>,
    w: &mut World,
    root: NodeIdx,
    draft: Option<Signal<()>>,
) -> NodeIdx {
    let normal = LayoutStyle::column()
        .w(Sizing::Fill(1.))
        .h(Sizing::Fill(1.))
        .clip();
    let gone = LayoutStyle::default().fixed(0., 0.).clip();
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .clip(),
        Visual::NONE,
    );
    let thread = w.node(frame, NodeKind::Box, normal, Visual::NONE);
    let line = w.node(
        frame,
        NodeKind::Box,
        gone,
        Visual {
            fill: look::DIVIDER,
            ..Visual::NONE
        },
    );
    let side = w.node(frame, NodeKind::Box, gone, Visual::NONE);
    w.part_key(side, "geist-authority");
    let (open, item) = (p.people_open, p.item);
    w.effect(move |w| {
        let visible = w.get(open);
        let narrow = w.item_size(item)[0] < 600.;
        let full = visible && narrow;
        w.set_layout(thread, if full { gone } else { normal });
        w.set_layout(
            line,
            if visible && !narrow {
                normal.w(Sizing::Fixed(1.))
            } else {
                gone
            },
        );
        w.set_layout(
            side,
            if visible {
                normal
                    .w(if narrow {
                        Sizing::Fill(1.)
                    } else {
                        Sizing::Fixed(WIDTH)
                    })
                    .gap(10.)
                    .pad(10.)
            } else {
                gone
            },
        );
    });
    let panel = p.clone();
    let directory = p.directory;
    w.effect(move |w| {
        if w.get(open) {
            w.untrack(|w| {
                sidebar(&panel, w, side, draft);
            });
        }
    });
    let access = lince_sync::Panel::new(w, item, lince_sync::Page::Access);
    access.watch(w, lince_sync::Page::Access, move |w, data| {
        let actors = array(data)
            .iter()
            .filter(|r| r["kind"] == "user" && r["active"] != false)
            .filter_map(|r| {
                let id = text(r, "id");
                let name = [text(r, "name"), text(r, "person_head"), text(r, "username")]
                    .into_iter()
                    .find(|s| !s.is_empty())?;
                (!id.is_empty()).then(|| Person {
                    id: id.into(),
                    name: name.into(),
                    organ: text(r, "organ").into(),
                    picture: r["picture"].as_str().map(str::to_owned),
                    kind: if r["fiote"] == true {
                        "fiote"
                    } else {
                        "person"
                    }
                    .into(),
                    ..Default::default()
                })
            })
            .collect();
        w.set(directory, Rc::new(actors));
    });
    w.on_cleanup(move |w| {
        if w.rt.signal_alive(open.id) {
            w.set(open, false);
            w.set(directory, Rc::default());
        }
    });
    thread
}

fn selected(p: &Panel, status: &Value, draft: bool) -> Vec<(String, bool)> {
    if draft {
        let f = p.fresh.borrow();
        if f.automatic {
            return vec![(AUTO.into(), true)];
        }
        f.to.iter()
            .map(|id| (id.clone(), !f.mentioned.contains(id)))
            .collect()
    } else {
        array(&status["recipients"])
            .iter()
            .map(|r| (text(r, "id").to_owned(), text(r, "mode") != "mentioned"))
            .collect()
    }
}

fn roster(
    p: &Panel,
    w: &mut World,
    draft: Option<Signal<()>>,
) -> (Vec<Person>, Vec<(String, bool)>) {
    w.get(p.redraw);
    if let Some(changed) = draft {
        w.get(changed);
    }
    let data = p.data.borrow();
    let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
    let me = w.get(p.me);
    let mut people = vec![Person {
        id: AUTO.into(),
        name: look::tr_text("Automatic").into(),
        kind: AUTO.into(),
        ..Default::default()
    }];
    let dashboard = w.get(p.dashboards);
    let extra = dashboard.as_ref().map_or(&Value::Null, |s| &s.visible);
    for f in array(&status["fiotes"])
        .iter()
        .chain(array(&extra["fiotes"]))
    {
        let id = text(f, "record");
        if !id.is_empty() && id != me && !people.iter().any(|a| a.id == id) {
            people.push(Person {
                id: id.into(),
                name: text(f, "title").into(),
                picture: f["picture"].as_str().map(str::to_owned),
                kind: "fiote".into(),
                ..Default::default()
            })
        }
    }
    for actor in w.get(p.directory).iter().filter(|a| a.id != me) {
        if let Some(existing) = people.iter_mut().find(|r| r.id == actor.id) {
            existing.organ = actor.organ.clone();
            if actor.picture.is_some() {
                existing.picture.clone_from(&actor.picture);
            }
        } else {
            people.push(actor.clone())
        }
    }
    if draft.is_none() {
        for row in array(&status["participants"]) {
            if let Ok(mut person) = serde_json::from_value::<Person>(row.clone())
                && !person.id.is_empty()
                && person.id != me
            {
                if let Some(existing) = people.iter_mut().find(|a| a.id == person.id) {
                    person.organ = existing.organ.clone();
                    if person.picture.is_none() {
                        person.picture.clone_from(&existing.picture);
                    }
                    *existing = person;
                } else {
                    people.push(person)
                }
            }
        }
    }
    let mut chosen = selected(p, status, draft.is_some());
    let mut seen = BTreeSet::new();
    chosen.retain(|(id, _)| !id.is_empty() && *id != me && seen.insert(id.clone()));
    for (id, _) in &chosen {
        if !people.iter().any(|person| &person.id == id) {
            people.push(Person {
                id: id.clone(),
                name: "Unavailable Actor".into(),
                kind: "unavailable".into(),
                ..Default::default()
            });
        }
    }
    (people, chosen)
}

pub(super) fn automatic_id(s: &Value) -> &str {
    [
        text(&s["session"]["context"], "fiote"),
        text(&s["intake"], "record"),
    ]
    .into_iter()
    .find(|id| !id.is_empty())
    .unwrap_or_default()
}

pub(super) fn fiotes(p: &Panel, w: &mut World, draft: Option<Signal<()>>) -> Vec<Person> {
    let (people, chosen) = roster(p, w, draft);
    let data = p.data.borrow();
    let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
    let automatic = automatic_id(status);
    if draft.is_none() && status["recipients"].is_null() && !text(status, "record").is_empty() {
        let id = text(status, "record");
        return vec![
            people
                .iter()
                .find(|a| a.id == id)
                .cloned()
                .unwrap_or_else(|| Person {
                    id: id.into(),
                    name: id.into(),
                    kind: "fiote".into(),
                    ..Default::default()
                }),
        ];
    }
    chosen
        .iter()
        .filter_map(|(id, _)| {
            let key = if id == AUTO { automatic } else { id.as_str() };
            people.iter().find(|a| a.fiote() && a.id == key).cloned()
        })
        .collect()
}

pub(super) fn trigger(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, draft: Option<Signal<()>>) {
    let open = p.people_open;
    let button = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .min_h(32.)
            .pad_xy(5., 2.)
            .gap(5.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    w.part_key(button, "geist-authority");
    p.people_button.set(button);
    look::make_button(
        w,
        button,
        Some(look::tr_text("Participants").into()),
        move |w| {
            let next = !w.peek(open).unwrap_or(false);
            w.set(open, next);
        },
    );
    look::flat_button(w, button, 0);
    let panel = p.clone();
    let summary = w.memo(move |w| {
        let (people, chosen) = roster(&panel, w, draft);
        let automatic = panel
            .data
            .borrow()
            .as_ref()
            .map(|s| automatic_id(&s.visible).to_owned())
            .unwrap_or_default();
        let mut portraits = chosen
            .iter()
            .filter_map(|(id, _)| {
                let actor = if id == AUTO { &automatic } else { id };
                people.iter().find(|a| &a.id == actor).cloned()
            })
            .collect::<Vec<_>>();
        let mut names = portraits.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        if portraits.is_empty() && chosen.iter().any(|(id, _)| id == AUTO) {
            names.push(look::tr_text("Automatic").to_owned());
        }
        let mut extra = false;
        if draft.is_none() {
            for a in w.get(panel.mentioned) {
                if let Some(person) = people
                    .iter()
                    .find(|person| person.name.eq_ignore_ascii_case(&a))
                    && !portraits.iter().any(|p| p.id == person.id)
                {
                    portraits.push(person.clone());
                    names.push(a);
                    extra = true;
                }
            }
        }
        if draft.is_none()
            && let Some(data) = panel.data.borrow().as_ref()
        {
            for ((id, _), name) in chosen.iter().zip(names.iter_mut()) {
                if array(&data.visible["thread_choices"])
                    .iter()
                    .any(|c| text(c, "fiote") == id && c["chat_only"] == true)
                {
                    name.push_str(" · ");
                    name.push_str(look::tr(look::Tr::FioteChatOnly));
                }
            }
        }
        let said = if names.is_empty() {
            look::tr_text("Add participants").to_owned()
        } else if extra {
            format!("{} this time", names.join(", "))
        } else {
            names.join(", ")
        };
        let automatic = chosen.iter().any(|(id, _)| id == AUTO);
        (said, portraits, automatic)
    });
    w.effect(move |w| {
        let (said, portraits, automatic) = w.read(summary);
        let expanded = w.get(open);
        w.untrack(|w| {
            if portraits.is_empty() {
                icon::glyph(w, button, Icon::Plus, 17., look::MUTED);
            } else {
                faces::stack(None, w, button, &portraits, 25., 18., SIDE);
            }
            look::tip(w, button, &said, false);
            w.semantics(
                button,
                Semantics {
                    role: Role::Button,
                    name: Some(look::tr_text("Participants").into()),
                    value: Some(if automatic {
                        look::tr_text("Automatic").into()
                    } else {
                        said.into()
                    }),
                    expanded: Some(expanded),
                    ..Default::default()
                },
            );
        })
    });
}

fn update(p: &Rc<Panel>, w: &mut World, draft: Option<Signal<()>>, id: &str, mode: Option<bool>) {
    w.set(p.blocked, None);
    if let Some(changed) = draft {
        let mut f = p.fresh.borrow_mut();
        if id == AUTO {
            f.automatic = mode.is_some();
            f.to.clear();
            f.mentioned.clear()
        } else {
            f.automatic = false;
            f.mentioned.remove(id);
            match mode {
                None => f.to.retain(|key| key != id),
                Some(always) => {
                    if !f.to.iter().any(|key| key == id) {
                        f.to.push(id.to_owned())
                    }
                    if !always {
                        f.mentioned.insert(id.to_owned());
                    }
                }
            }
        }
        if !f.to.contains(&f.focused_fiote) {
            f.focused_fiote.clear();
        }
        drop(f);
        if w.peek(p.status).as_deref() == Some(new_thread::CHOOSE_RECIPIENT) {
            w.set(p.status, "".into());
        }
        w.notify(changed.id);
    } else {
        let thread = p.thread.borrow().clone();
        if thread.is_empty() || *p.data_thread.borrow() != thread {
            return;
        }
        let mut chosen = {
            let data = p.data.borrow();
            let Some(data) = data.as_ref() else { return };
            selected(p, &data.visible, false)
        };
        if mode.is_some() {
            chosen.retain(|(key, _)| if id == AUTO { key == AUTO } else { key != AUTO });
        }
        if let Some(always) = mode {
            if let Some(current) = chosen.iter_mut().find(|(key, _)| key == id) {
                current.1 = always
            } else {
                chosen.push((id.into(), always))
            }
        } else {
            chosen.retain(|(key, _)| key != id)
        }
        let recipients = chosen
            .into_iter()
            .map(|(id, always)| json!({"id":id,"mode":if always{"always"}else{"mentioned"}}))
            .collect::<Vec<_>>();
        p.call(
            w,
            "Recipients",
            json!({"thread":thread,"recipients":recipients}),
        );
    }
}

fn sidebar(p: &Rc<Panel>, w: &mut World, side: NodeIdx, draft: Option<Signal<()>>) {
    let head = look::row(w, side, 4.);
    let label = look::heading(w, head, look::tr_text("Participants"));
    w.set_layout(label, LayoutStyle::default().w(Sizing::Fill(1.)));
    let panel = p.clone();
    icon_plain(w, head, Icon::Close, "Close participants", move |w| {
        close(&panel, w)
    });
    let query = sidebar::search(w, side, "Search Actors", "");
    let list = w.node(
        side,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .scroll_y()
            .gap(5.)
            .pad(2.),
        Visual::NONE,
    );
    let names = w.signal(BTreeMap::<String, String>::new());
    let sync = lince_sync::Panel::new(w, p.item, lince_sync::Page::Organs);
    sync.watch(w, lince_sync::Page::Organs, move |w, v| {
        w.set(
            names,
            array(&v["organs"])
                .iter()
                .map(|o| {
                    (
                        text(o, "uid").to_owned(),
                        if o["slug"] == "local-organ" {
                            "Lince".to_owned()
                        } else {
                            text(o, "head").to_owned()
                        },
                    )
                })
                .collect(),
        )
    });
    let panel = p.clone();
    let people = w.memo(move |w| roster(&panel, w, draft));
    let panel = p.clone();
    let again = Rc::new(RefCell::new(None::<String>));
    let search = w.memo(move |w| {
        w.field_value(query)
            .map_or_else(String::new, |(s, _)| s.trim().to_lowercase())
    });
    w.effect(move |w| {
        let (mut all, chosen) = w.read(people);
        let organs = w.get(names);
        let term = w.read(search);
        w.untrack(|w| {
            let org = |person: &Person| {
                organs.get(&person.organ).cloned().unwrap_or_else(|| {
                    if person.organ.is_empty() {
                        "Lince".into()
                    } else {
                        "Other Organ".into()
                    }
                })
            };
            let rank = |a: &Person| {
                if a.id == AUTO {
                    0
                } else if chosen.iter().any(|(id, _)| id == &a.id) {
                    1
                } else {
                    2
                }
            };
            all.sort_by_cached_key(|a| {
                (
                    rank(a),
                    org(a),
                    a.organ.clone(),
                    !a.fiote(),
                    a.name.to_lowercase(),
                )
            });
            let mut group = String::new();
            let mut adding = false;
            let mut actions = Vec::new();
            let mut restore = None;
            for a in &all {
                let mut organ = org(a);
                if !a.organ.is_empty() && organs.values().filter(|v| **v == organ).count() > 1 {
                    organ = format!("{organ} · {}", a.organ);
                }
                if !term.is_empty() && !format!("{} {organ}", a.name).to_lowercase().contains(&term)
                {
                    continue;
                }
                if rank(a) == 2 && !adding {
                    adding = true;
                    w.label(
                        list,
                        LayoutStyle::default().pad_xy(3., 5.),
                        look::text(look::SMALL, SECONDARY),
                        look::tr_text("Add participants"),
                    );
                    group.clear();
                }
                let new_group = match rank(a) {
                    0 => String::new(),
                    1 => "In this thread".into(),
                    _ => organ.clone(),
                };
                if group != new_group {
                    group = new_group;
                    look::label(w, list, look::SMALL, SECONDARY, look::tr_text(&group));
                }
                let mode = chosen.iter().find(|(id, _)| id == &a.id).map(|(_, on)| *on);
                let n = entry(&panel, w, list, draft, a, mode);
                if again.borrow().as_deref() == Some(a.id.as_str()) {
                    restore = Some(n)
                }
                actions.push((n, a.id.clone()));
            }
            if actions.is_empty() {
                caption(w, list, "No matching Actors")
            }
            let mut keys = vec![query];
            keys.extend(actions.iter().map(|(n, _)| *n));
            for (i, n) in keys.iter().enumerate() {
                let next = keys[(i + 1) % keys.len()];
                let prev = keys[(i + keys.len() - 1) % keys.len()];
                let last = *keys.last().unwrap();
                let first = *keys.get(1).unwrap_or(&query);
                look::on_key(w, *n, move |w, _, ks, _| {
                    let at = match ks {
                        keysym::DOWN => next,
                        keysym::UP => prev,
                        keysym::HOME if i != 0 => first,
                        keysym::END if i != 0 => last,
                        _ => return false,
                    };
                    w.set_focus(Some(at));
                    w.reveal_after_layout(at);
                    true
                });
            }
            if let Some(n) = restore {
                w.set_focus(Some(n));
                w.reveal_after_layout(n)
            }
            let again = again.clone();
            w.on_cleanup(move |w| {
                again.replace(
                    actions
                        .iter()
                        .find(|(n, _)| Some(*n) == w.focus.map(|f| f.1))
                        .map(|(_, id)| id.clone()),
                );
            });
        });
    });
    let panel = p.clone();
    lince_controls::popup::escape_closes(w, side, Rc::new(move |w| close(&panel, w)));
    w.focus_field(query);
}

pub(super) fn entry(
    p: &Rc<Panel>,
    w: &mut World,
    list: NodeIdx,
    draft: Option<Signal<()>>,
    a: &Person,
    mode: Option<bool>,
) -> NodeIdx {
    let row = w.node(
        list,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .pad_xy(6., 4.)
            .gap(6.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    if a.id == AUTO {
        let on = mode.is_some();
        w.label(
            row,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::BODY, SECONDARY),
            &a.name,
        );
        look::label(
            w,
            row,
            look::SMALL,
            look::MUTED,
            look::tr_text(if on { "On" } else { "Off" }),
        );
        let panel = p.clone();
        look::make_button(w, row, Some(a.name.clone().into()), move |w| {
            update(&panel, w, draft, AUTO, (!on).then_some(true))
        });
        w.semantics(
            row,
            Semantics {
                role: Role::Button,
                name: Some(a.name.clone().into()),
                checked: Some(on),
                ..Default::default()
            },
        );
        look::flat_button(w, row, if on { CONTROL } else { 0 });
        look::tip(
            w,
            row,
            look::tr_text(
                "Lince chooses which Fiote replies. Set this in Configuration → Threads.",
            ),
            false,
        );
        return row;
    }
    let face = faces::of(w, row, a, 26.);
    if a.kind != "unavailable" {
        p.actor_link(w, face, &a.id, &a.name, a.fiote());
    }
    let info = look::column(w, row, 2.);
    let label = w.label(
        info,
        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
        look::text(look::BODY, look::INK),
        &a.name,
    );
    p.actor_name(w, label, a);
    if let Some(always) = mode
        && a.fiote()
    {
        let (panel, id) = (p.clone(), a.id.clone());
        let name = if always { "Always" } else { "When mentioned" };
        let control = w.node(
            info,
            NodeKind::Box,
            LayoutStyle::row()
                .min_h(20.)
                .gap(5.)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        look::label(w, control, look::STATUS, look::MUTED, look::tr_text(name));
        icon::glyph(w, control, Icon::ChevronDown, 12., look::MUTED);
        look::make_button(
            w,
            control,
            Some(format!("{name} · {}", a.name).into()),
            move |w| update(&panel, w, draft, &id, Some(!always)),
        );
        look::field_action(w, control);
    }
    let (panel, id) = (p.clone(), a.id.clone());
    let toggle = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(30., 30.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    icon::glyph(
        w,
        toggle,
        if mode.is_some() {
            Icon::Minus
        } else {
            Icon::Plus
        },
        17.,
        look::MUTED,
    );
    look::make_button(w, toggle, Some(a.name.clone().into()), move |w| {
        update(&panel, w, draft, &id, mode.is_none().then_some(true))
    });
    w.semantics(
        toggle,
        Semantics {
            role: Role::Button,
            name: Some(a.name.clone().into()),
            checked: Some(mode.is_some()),
            value: Some(
                if mode.is_some() {
                    "Remove participant"
                } else {
                    "Add participant"
                }
                .into(),
            ),
            ..Default::default()
        },
    );
    let hover = look::hover_group(w, row);
    w.effect(move |w| {
        let over = w.get(hover);
        w.set_visual(
            row,
            Visual {
                fill: if over {
                    HOVER
                } else if mode.is_some() {
                    CONTROL
                } else {
                    0
                },
                radius: look::RADIUS,
                ..Visual::NONE
            },
        );
    });
    toggle
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::bus::Request;

    #[test]
    fn draft_participants_support_search_multiple_organs_and_reply_modes_without_starting_a_thread()
    {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = test_stage(
            [880., 660.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "", "", "draft");
                let changed = w.signal(());
                let page = split(&p, w, root, Some(changed));
                trigger(&p, w, page, Some(changed));
                p.fresh.borrow_mut().automatic = true;
                p.fresh.borrow_mut().text = "keep writing".into();
                p.data.replace(Some(Arc::new(Status {
                    visible: json!({"fiotes":[{"record":"design","title":"Design"}]}),
                    tokens: BTreeMap::new(),
                })));
                w.set(
                    p.directory,
                    Rc::new(vec![Person {
                        id: "ana".into(),
                        name: "Ana".into(),
                        organ: "other".into(),
                        kind: "person".into(),
                        ..Default::default()
                    }]),
                );
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        stage.click(Role::Button, "Participants").unwrap();
        stage.click(Role::Button, "Design").unwrap();
        stage.click(Role::Button, "Always · Design").unwrap();
        let query = stage.find(Role::TextInput, "Search Actors").unwrap();
        stage.w().set_field_text(query, "ana");
        stage.pump();
        assert!(stage.find(Role::Button, "Design").is_none());
        assert!(stage.find(Role::Button, "Open profile for Ana").is_some());
        stage.click(Role::Button, "Ana").unwrap();
        assert_eq!(
            selected(p, &Value::Null, true),
            vec![("design".to_owned(), false), ("ana".to_owned(), true)]
        );
        stage.click(Role::Button, "Close participants").unwrap();
        stage.click(Role::Button, "Participants").unwrap();
        stage.click(Role::Button, "Design").unwrap();
        assert_eq!(
            selected(p, &Value::Null, true),
            vec![("ana".to_owned(), true)]
        );
        assert!(p.fresh.borrow().mentioned.is_empty());
        stage.press(keysym::ESCAPE);
        assert_eq!(stage.w().focus.map(|v| v.1), Some(p.people_button.get()));
        assert_eq!(p.fresh.borrow().text, "keep writing");
        assert!(!stage.w().store.out.iter().any(|r|matches!(r,Request::Run{spec,..} if spec.contains("NewThread")||spec.contains("Recipients"))));
    }

    #[test]
    fn changing_people_in_a_live_thread_targets_only_the_current_thread() {
        for (name, expected) in [
            ("Design", json!([])),
            (
                "Always · Design",
                json!([{"id":"design","mode":"mentioned"}]),
            ),
            ("Automatic", json!([{"id":"automatic","mode":"always"}])),
            (
                "Editor",
                json!([{"id":"design","mode":"always"},{"id":"editor","mode":"always"}]),
            ),
        ] {
            let mut stage = test_stage(
                [880., 660.],
                Rc::new(|w, item, root| {
                    let p = Panel::new(w, item, "design", "thread-1", "");
                    p.data_thread.replace("thread-1".into());
                    p.data.replace(Some(Arc::new(Status{visible:json!({"recipients":[{"id":"design","mode":"always"}],"fiotes":[{"record":"design","title":"Design"},{"record":"editor","title":"Editor"}]}),tokens:BTreeMap::new()})));
                    let page = split(&p, w, root, None);
                    trigger(&p, w, page, None);
                }),
            );
            stage.click(Role::Button, "Participants").unwrap();
            stage.click(Role::Button, name).unwrap();
            let sent = stage
                .w()
                .store
                .out
                .iter()
                .filter_map(|req| {
                    let Request::Run { spec, .. } = req else {
                        return None;
                    };
                    let data: Value = serde_json::from_str(spec.strip_prefix(PREFIX)?).ok()?;
                    data.get("Recipients").cloned()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                sent,
                vec![json!({"thread":"thread-1","recipients":expected})]
            );
        }
    }
}
