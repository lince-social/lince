use super::*;
use lince_content::{
    bus::{FieldId, SubDemand, SubId},
    reactive::Memo,
    style::Align,
    text::keys::keysym,
    vocab::Mods,
};
use lince_controls::icon::Icon;

const KP_ENTER: u32 = 0xff8d;
const AUTOMATIC: &str = "automatic";
const CHOOSE_RECIPIENT: &str = "A saved Fiote is unavailable. Choose who answers before sending.";
const CHOOSE_SOURCE: &str = "The saved Record is unavailable. Choose where to start this thread.";

fn fill(p: &Panel, w: &World) {
    let mut fresh = p.fresh.borrow_mut();
    if fresh.ready {
        return;
    }
    fresh.ready = true;
    let d = w.peek(p.defaults).unwrap_or(Value::Null);
    let ids = |v: &Value| -> Vec<String> {
        array(v)
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (automatic, to) = match text(&d, "include") {
        "list" => (false, ids(&d["include_list"])),
        "nobody" => (false, Vec::new()),
        _ => {
            let here = fresh.source.clone().unwrap_or_default();
            let last = &d["last_to"][here.as_str()];
            if last.is_array() {
                let all = ids(last);
                let automatic = all.iter().any(|x| x == AUTOMATIC);
                (
                    automatic,
                    all.into_iter().filter(|x| x != AUTOMATIC).collect(),
                )
            } else {
                let record = p.record.borrow().clone();
                if record.is_empty() {
                    (true, Vec::new())
                } else {
                    (false, vec![record])
                }
            }
        }
    };
    fresh.automatic = automatic;
    fresh.to = if automatic { Vec::new() } else { to };
    if text(&d, "model") == "last"
        && let Some(last) = d["last_choices"].as_object()
    {
        for (fiote, choice) in last {
            fresh
                .choices
                .entry(fiote.clone())
                .or_insert_with(|| choice.clone());
        }
    }
}

fn remember(p: &Panel, w: &mut World, fresh: &Fresh) {
    let mut d = w.peek(p.defaults).unwrap_or(Value::Null);
    if !d.is_object() {
        d = json!({});
    }
    let mut to: Vec<Value> = fresh.to.iter().map(|id| Value::from(id.as_str())).collect();
    if fresh.automatic {
        to.push(AUTOMATIC.into());
    }
    let here = fresh.source.clone().unwrap_or_default();
    if !d["last_to"].is_object() {
        d["last_to"] = json!({});
    }
    d["last_to"][here.as_str()] = to.into();
    if !d["last_choices"].is_object() {
        d["last_choices"] = json!({});
    }
    for (fiote, choice) in &fresh.choices {
        d["last_choices"][fiote.as_str()] = choice.clone();
    }
    w.set(p.defaults, d);
}

fn fiotes(s: &Value) -> Vec<(String, String)> {
    array(&s["fiotes"])
        .iter()
        .map(|f| (text(f, "record").to_owned(), text(f, "title").to_owned()))
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

fn ready(s: &Value, id: &str) -> Option<bool> {
    array(&s["fiotes"])
        .iter()
        .find(|f| text(f, "record") == id)
        .and_then(|f| f["dashboard"]["ready"].as_bool())
}

pub(super) fn recipient<'a>(fresh: &'a Fresh, status: &'a Value) -> Option<&'a str> {
    if fresh.automatic {
        status["intake"]["record"]
            .as_str()
            .filter(|id| !id.is_empty())
    } else if let [id] = fresh.to.as_slice() {
        (!id.is_empty()).then_some(id)
    } else {
        None
    }
}

pub(super) fn dashboards(p: &Rc<Panel>, w: &mut World, changed: Option<Signal<()>>) {
    let root = w.signal(String::new());
    let panel = p.clone();
    let target = w.memo(move |w| {
        if let Some(changed) = changed {
            w.get(changed);
            w.get(panel.redraw);
            let current = panel.data.borrow();
            let status = current.as_ref().map_or(&Value::Null, |s| &s.visible);
            let fresh = panel.fresh.borrow();
            if let Some(id) = recipient(&fresh, status)
                && (fresh.automatic
                    || array(&status["fiotes"])
                        .iter()
                        .any(|f| text(f, "record") == id))
            {
                return id.to_owned();
            }
        }
        w.get(root)
    });
    let panel = p.clone();
    w.effect(move |w| {
        let record = w.read(target);
        let (asked, dashboards) = (record.clone(), panel.dashboards);
        w.untrack(|w| {
            settings::parts::watch(&panel, w, &record, false, move |w, reply| {
                if matches!(&reply, Err(e) if &**e == MISSING_FIOTE) {
                    w.set(root, String::new());
                    w.set(dashboards, None);
                } else if let Ok(s) = reply {
                    let named = text(&s.visible, "record").to_owned();
                    if asked.is_empty() && !named.is_empty() {
                        w.set(root, named);
                    } else {
                        w.set(dashboards, Some(s));
                    }
                }
            });
        });
    });
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, narrow: Memo<bool>) {
    fill(p, w);
    p.ask_accounts(w);
    let changed = w.signal(());
    dashboards(p, w, Some(changed));
    let page = conversation::shell(w, body);
    let top = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let compact = p.compact.get();
    let drawer = sidebar::drawer_slot(w, top);
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(narrow) && !compact {
            w.untrack(|w| sidebar::drawer_button(&panel, w, drawer, "Threads"));
        }
    });
    let heading = look::column(w, top, look::FOCUS_PAD);
    let initial = p.fresh.borrow().title.clone();
    let title_holder = holder(w, heading);
    let title_field = look::input(
        w,
        title_holder,
        LayoutStyle::default().w(Sizing::Fill(1.)).min_h(30.).clip(),
        "Thread title",
        &initial,
        256,
    );
    w.set_visual(title_field, Visual::NONE);
    placeholder(
        w,
        title_holder,
        title_field,
        look::tr_text("New thread"),
        look::text(look::TITLE, look::INK),
        [0.; 4],
    );
    let panel = p.clone();
    w.effect(move |w| {
        if let Some((value, _)) = w.field_value(title_field) {
            panel.fresh.borrow_mut().title = value.to_string();
        }
    });
    w.part_key(heading, "geist-authority");
    within(p, w, heading, changed);
    let panel = p.clone();
    more_button(w, top, "Thread menu", move |w| {
        let panel = panel.clone();
        popover(
            w,
            title_field,
            look::tr_text("New thread"),
            [245., 200.],
            move |w, root, close| {
                let menu = look::column(w, root, look::FOCUS_PAD);
                let done = close.clone();
                plain(w, menu, "Rename", move |w| {
                    done(w);
                    w.focus_field(title_field);
                });
                let (p, done) = (panel.clone(), close.clone());
                plain(w, menu, "Thread defaults", move |w| {
                    done(w);
                    p.open_page(w, Page::Settings(Section::Threads));
                });
                let (p, done) = (panel.clone(), close.clone());
                plain(w, menu, "Configure Fiotes", move |w| {
                    done(w);
                    p.open_page(w, Page::Settings(Section::Fiotes));
                });
                let disabled = w.signal(true);
                let call = look::guarded_button(w, menu, "Call", disabled, |_| {});
                w.rows.handlers.entry(call).or_default().tooltip =
                    Some("Send a message before starting a call".into());
                menu
            },
            None,
        );
    });
    to_line(p, w, page, changed);
    let timeline = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .clip(),
        Visual::NONE,
    );
    w.semantics(
        timeline,
        Semantics {
            role: Role::Group,
            name: Some("Conversation".into()),
            ..Default::default()
        },
    );
    let controls = w.node(
        page,
        NodeKind::Scroll,
        LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y(),
        Visual::NONE,
    );
    let item = p.item;
    w.effect(move |w| {
        let height = (w.item_size(item)[1] * 0.35).max(72.);
        let mut layout = LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y();
        layout.max[1] = height;
        w.set_layout(controls, layout);
    });
    answers(p, w, controls, changed, narrow);
    let composer = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(4.),
        Visual::NONE,
    );
    let adding = w.signal(false);
    add_panel(p, w, composer, adding, changed);
    let rest = look::stack(w, composer);
    let panel = p.clone();
    let defaults = p.defaults;
    let local = w.memo(move |w| {
        w.get(changed);
        let decides = w.get(defaults)["automatic"] == "local";
        decides && panel.fresh.borrow().automatic
    });
    let panel = p.clone();
    w.effect(move |w| {
        let local = w.read(local);
        w.untrack(|w| {
            if local {
                let private = operator_group(w, rest);
                assistant::mount(&panel, w, private);
            } else {
                message(&panel, w, rest, adding, changed);
            }
        });
    });
}

fn within(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, changed: Signal<()>) {
    let line = captioned(w, parent, "In");
    let mut places: Vec<(Option<String>, String)> = vec![(None, own_threads(p))];
    let rows = w.peek(p.rows).unwrap_or_default();
    let origin = p.origin.borrow().clone();
    let selected = p.fresh.borrow().source.clone();
    let origin = if origin.is_empty() {
        selected.clone().unwrap_or_default()
    } else {
        origin
    };
    let mut asked = None;
    if !origin.is_empty() {
        let known = rows
            .iter()
            .find(|r| r.source.as_deref() == Some(origin.as_str()))
            .map(|r| r.source_title.clone())
            .filter(|t| !t.is_empty());
        if known.is_none() {
            asked = head_of(p, w, &origin);
        }
        let name = known.unwrap_or_else(|| "The Record you came from".into());
        places.push((Some(origin.clone()), name));
    }
    for r in rows.iter() {
        if let Some(source) = &r.source
            && !places.iter().any(|(id, _)| id.as_ref() == Some(source))
        {
            let name = if r.source_title.is_empty() {
                source.clone()
            } else {
                r.source_title.clone()
            };
            places.push((Some(source.clone()), name));
        }
    }
    let names: Vec<Arc<str>> = places.iter().map(|(_, n)| Arc::from(n.as_str())).collect();
    if let Some((sub, _)) = asked {
        let panel = p.clone();
        w.effect(move |w| {
            w.get(changed);
            let missing = source_missing(w, sub);
            let mut fresh = panel.fresh.borrow_mut();
            let invalid = fresh.source.as_deref() == Some(origin.as_str()) && missing;
            if invalid != fresh.missing_source {
                fresh.missing_source = invalid;
                if invalid {
                    w.set(panel.status, CHOOSE_SOURCE.into());
                } else if w.peek(panel.status).as_deref() == Some(CHOOSE_SOURCE) {
                    w.set(panel.status, "".into());
                }
            }
        });
    }
    let (panel, chosen, own) = (p.clone(), places.clone(), p.clone());
    let at = {
        let source = p.fresh.borrow().source.clone();
        places.iter().position(|(id, _)| *id == source).unwrap_or(0)
    };
    let picked = w.signal(at);
    let combo = lince_controls::dropdown(
        w,
        line,
        lince_controls::DropdownDef {
            name: "In",
            placeholder: "The Fiote's own threads",
        },
        move |w| {
            let mut names = names.clone();
            w.get(own.redraw);
            w.get(changed);
            names[0] = Arc::from(own_threads(&own));
            if let Some((sub, head)) = asked
                && let Some(at) = names.get_mut(1)
            {
                if source_missing(w, sub) {
                    *at = "Unavailable Record".into();
                } else if let Some(title) = head_text(w, sub, head) {
                    *at = title;
                }
            }
            names
        },
        move |w| Some(w.get(picked)),
        move |w, i| {
            if let Some((id, _)) = chosen.get(i) {
                panel.fresh.borrow_mut().source = id.clone();
                w.set(picked, i);
                w.notify(changed.id);
            }
        },
    );
    quiet_combo(w, combo);
}

fn own_threads(p: &Panel) -> String {
    let fresh = p.fresh.borrow();
    p.data
        .borrow()
        .as_ref()
        .and_then(|s| {
            let fiotes = array(&s.visible["fiotes"]);
            let first = if fresh.automatic {
                Some(&s.visible["intake"])
            } else {
                fresh
                    .to
                    .iter()
                    .find_map(|id| fiotes.iter().find(|f| text(f, "record") == id))
            };
            first.map(|f| text(f, "title").to_owned())
        })
        .filter(|t| !t.is_empty())
        .map_or_else(
            || "The Fiote's own threads".to_owned(),
            |t| format!("{t}'s own threads"),
        )
}

fn head_of(p: &Panel, w: &mut World, uid: &str) -> Option<(SubId, FieldId)> {
    let head = w.schema.id("head")?;
    let sub = w.own_sub();
    let query = json!({"source":"record","where":[{"all":[{"uid_eq":uid}]}],"order":[],"limit":1})
        .to_string();
    w.open_query(
        p.item,
        sub,
        Arc::from(query),
        SubDemand {
            live: true,
            window: 0..1,
            fields: Arc::from([head]),
            keys_only: false,
        },
    );
    w.on_cleanup(move |w| w.unsubscribe(sub));
    Some((sub, head))
}

fn source_missing(w: &mut World, sub: SubId) -> bool {
    w.sub_keys(sub).is_empty()
        && w.store.subs.get(&sub).is_some_and(|s| {
            s.rev > 0 && !s.catching_up && !s.paused && !s.reissued && s.closed.is_none()
        })
}

fn head_text(w: &mut World, sub: SubId, head: FieldId) -> Option<Arc<str>> {
    let keys = w.sub_keys(sub);
    let record = w.sub_record(sub, *keys.first()?)?;
    let title = w.cell(record, head).display();
    (!title.trim().is_empty()).then_some(title)
}

fn addressed(p: &Panel, roster: &[(String, String)]) -> (bool, Vec<(String, String)>) {
    let fresh = p.fresh.borrow();
    let chosen = roster
        .iter()
        .filter(|(id, _)| !fresh.automatic && fresh.to.contains(id))
        .cloned()
        .collect();
    (fresh.automatic, chosen)
}

fn to_line(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, changed: Signal<()>) {
    let row = picker_line(w, parent);
    w.part_key(row, "geist-authority");
    let people_slot = look::row(w, row, look::INPUT_PAD);
    let line = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(30., 30.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    recipient_toggle(p, w, line, move |w, closed| {
        picker(&panel, w, line, changed, closed)
    });
    w.rows.handlers.entry(line).or_default().tooltip = Some("Choose who answers".into());
    let panel = p.clone();
    w.effect(move |w| {
        w.get(changed);
        w.get(panel.redraw);
        let data = panel.data.borrow().clone();
        let roster = data.map(|s| fiotes(&s.visible)).unwrap_or_default();
        w.untrack(|w| {
            let (automatic, chosen) = addressed(&panel, &roster);
            let people: Vec<Person> = chosen
                .iter()
                .map(|(id, name)| Person {
                    id: id.clone(),
                    name: name.clone(),
                    kind: "fiote".into(),
                    ..Person::default()
                })
                .collect();
            if !people.is_empty() {
                faces::stack(&panel, w, people_slot, &people, 20., 14., look::SAND_FILL);
            }
            let said = if automatic {
                "Automatic".to_owned()
            } else if chosen.len() < panel.fresh.borrow().to.len() {
                "Choose who answers".to_owned()
            } else if chosen.is_empty() {
                "No Fiote will answer".to_owned()
            } else {
                chosen
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if !automatic && !people.is_empty() {
                for person in &people {
                    let label = w.label(
                        people_slot,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::SMALL, look::INK),
                        &person.name,
                    );
                    panel.actor_link(w, label, &person.id, &person.name, true);
                }
            } else {
                w.label(
                    people_slot,
                    LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                    look::text(look::SMALL, look::INK),
                    &said,
                );
            }
            picker_marker(w, line);
            let open = w.rows.semantics.get(&line).and_then(|s| s.expanded);
            w.semantics(
                line,
                Semantics {
                    role: Role::Button,
                    name: Some("To".into()),
                    value: Some(said.into()),
                    expanded: Some(open.unwrap_or(false)),
                    ..Default::default()
                },
            );
        });
    });
}

const CHOICE_HEIGHT: f32 = 34.;

fn picker(
    p: &Rc<Panel>,
    w: &mut World,
    anchor: NodeIdx,
    changed: Signal<()>,
    closed: lince_controls::popup::OnClose,
) -> Option<ItemId> {
    let panel = p.clone();
    let count = p
        .data
        .borrow()
        .as_ref()
        .map_or(0, |s| fiotes(&s.visible).len());
    let build = move |w: &mut World, root: NodeIdx, _: &Rc<dyn Fn(&mut World)>| {
        let col = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .pad(look::FOCUS_PAD)
                .scroll_y(),
            Visual::NONE,
        );
        let body = operator_group(w, col);
        let p = panel.clone();
        let again: Rc<RefCell<Option<String>>> = Rc::default();
        let drawn: Rc<RefCell<Vec<(NodeIdx, String)>>> = Rc::default();
        let choices = w.memo(move |w| {
            w.get(p.redraw);
            let mut roster = vec![(AUTOMATIC.to_owned(), "Automatic".to_owned())];
            if let Some(data) = p.data.borrow().as_ref() {
                roster.extend(fiotes(&data.visible));
            }
            roster
        });
        let p = panel.clone();
        w.effect(move |w| {
            let lines = w.read(choices);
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
                let mut restore = None;
                for (id, name) in lines {
                    let n = choice(&p, w, body, &id, &name, changed);
                    if wanted.as_deref() == Some(id.as_str()) {
                        restore = Some(n);
                    }
                    drawn.borrow_mut().push((n, id));
                }
                if wanted.is_some()
                    && let Some(n) = restore.or_else(|| drawn.borrow().first().map(|v| v.0))
                {
                    w.set_focus(Some(n));
                    w.reveal_after_layout(n);
                }
            });
        });
        col
    };
    let owner = w.rows.item[anchor as usize];
    let width = w.item_size(owner)[0].clamp(160., 320.);
    let theme = w.theme_of(owner);
    let pad = theme.padding();
    let row = (look::BODY * look::LINE_HEIGHT * theme.font() + 4. * pad).max(CHOICE_HEIGHT);
    let frame = 2. * (look::LINE + look::FOCUS_PAD * pad);
    let lead = look::SMALL * look::LINE_HEIGHT * theme.font();
    let height = (frame + lead + row + count as f32 * (look::COLUMN_GAP * theme.spacing() + row))
        .ceil()
        .min(360.);
    popover(w, anchor, "To", [width, height], build, Some(closed))
}

fn choice(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    id: &str,
    name: &str,
    changed: Signal<()>,
) -> NodeIdx {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .min_h(CHOICE_HEIGHT)
            .pad_xy(6., 2.)
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    if id == AUTOMATIC {
        w.node(
            line,
            NodeKind::Box,
            LayoutStyle::default().fixed(20., 20.),
            Visual::NONE,
        );
    } else {
        let face = faces::face(w, line, id, name, "", 0, true, 20.);
        p.actor_link(w, face, id, name, true);
    }
    let words = look::column(w, line, 0.);
    let actor = w.label(
        words,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        name,
    );
    p.actor_link(w, actor, id, name, true);
    let mark = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(28., 28.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let toggle = if id == AUTOMATIC { line } else { mark };
    let key = id.to_owned();
    let dashboards = p.dashboards;
    let state = w.memo(move |w| {
        if key == AUTOMATIC {
            "Lince picks who answers"
        } else if w
            .get(dashboards)
            .as_ref()
            .and_then(|s| ready(&s.visible, &key))
            == Some(false)
        {
            "Can't answer yet"
        } else {
            ""
        }
    });
    w.effect(move |w| {
        let note = w.read(state);
        if !note.is_empty() {
            w.label(
                words,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::SMALL, SECONDARY),
                note,
            );
        }
    });
    let panel = p.clone();
    let key = id.to_owned();
    pressable(w, toggle, name, move |w| {
        let mut fresh = panel.fresh.borrow_mut();
        if key == AUTOMATIC {
            fresh.automatic = !fresh.automatic;
            fresh.to.clear();
        } else {
            if let Some(data) = panel.data.borrow().as_ref() {
                let roster = array(&data.visible["fiotes"]);
                fresh
                    .to
                    .retain(|id| roster.iter().any(|f| text(f, "record") == id));
            }
            fresh.automatic = false;
            if let Some(i) = fresh.to.iter().position(|x| *x == key) {
                fresh.to.remove(i);
            } else {
                fresh.to.push(key.clone());
            }
        }
        drop(fresh);
        if w.peek(panel.status).as_deref() == Some(CHOOSE_RECIPIENT) {
            w.set(panel.status, "".into());
        }
        w.notify(changed.id);
    });
    let panel = p.clone();
    let key = id.to_owned();
    let name = name.to_owned();
    w.effect(move |w| {
        w.get(changed);
        let state = w.read(state);
        let fresh = panel.fresh.borrow();
        let on = if key == AUTOMATIC {
            fresh.automatic
        } else {
            !fresh.automatic && fresh.to.contains(&key)
        };
        lince_controls::icon::glyph(
            w,
            mark,
            if on { Icon::Check } else { Icon::Plus },
            16.,
            look::INK,
        );
        w.semantics(
            toggle,
            Semantics {
                role: Role::Button,
                name: Some(name.as_str().into()),
                value: (!state.is_empty()).then(|| state.into()),
                checked: Some(on),
                ..Default::default()
            },
        );
    });
    toggle
}

#[derive(Clone, PartialEq)]
enum Repair {
    Fiote {
        id: String,
        name: String,
        lacks: Lacks,
    },
    Nobody {
        first: String,
        no_account: bool,
    },
}

fn automatic_repair(p: &Panel, w: &mut World) -> Option<Repair> {
    let accounts = w.get(p.accounts);
    let no_account = accounts.as_array()?.is_empty();
    let dashboards = w.get(p.dashboards);
    let status = dashboards.as_ref().map(|s| &s.visible);
    w.get(p.redraw);
    let data = p.data.borrow();
    let current = data.as_ref().map(|s| &s.visible);
    let ready = |id: &str| status.and_then(|s| ready(s, id));
    let intake = [status, current]
        .into_iter()
        .flatten()
        .map(|s| &s["intake"])
        .find(|i| !text(i, "record").is_empty());
    if let Some(intake) = intake {
        let id = text(intake, "record");
        let off = intake["enabled"] == false;
        let lacks = status
            .and_then(|s| Lacks::of(s, id, no_account))
            .or_else(|| {
                (ready(id).is_none() && (no_account || off)).then_some(Lacks {
                    off,
                    provider: no_account,
                    model: false,
                })
            })?;
        let name = match text(intake, "title") {
            "" => "Lince Fiote",
            title => title,
        };
        return Some(Repair::Fiote {
            id: id.into(),
            name: name.into(),
            lacks,
        });
    }
    let roster = current.map(fiotes).unwrap_or_default();
    (no_account || (!roster.is_empty() && roster.iter().all(|(id, _)| ready(id) == Some(false))))
        .then(|| Repair::Nobody {
            first: roster
                .into_iter()
                .next()
                .map(|(id, _)| id)
                .unwrap_or_default(),
            no_account,
        })
}

fn answers(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, changed: Signal<()>, narrow: Memo<bool>) {
    let item = p.item;
    let stacked = w.memo(move |w| {
        let sidebar = if w.read(narrow) { 0. } else { SIDEBAR };
        w.item_size(item)[0] - sidebar < 600.
    });
    let lines = look::stack(w, parent);
    w.part_key(lines, "geist-authority");
    let panel = p.clone();
    let automatic = w.memo(move |w| {
        w.get(changed);
        panel.fresh.borrow().automatic.then(|| {
            (
                w.get(panel.defaults)["automatic"] == "local",
                automatic_repair(&panel, w),
            )
        })
    });
    let panel = p.clone();
    w.effect(move |w| {
        if let Some((local, repair)) = w.read(automatic) {
            w.untrack(|w| {
                look::label(
                    w,
                    lines,
                    look::BODY,
                    SECONDARY,
                    if local {
                        "A local model picks who answers"
                    } else {
                        "Lince picks who answers"
                    },
                );
                match repair {
                    Some(Repair::Fiote { id, name, lacks }) => {
                        cannot_answer(&panel, w, lines, &id, &name, lacks)
                    }
                    Some(Repair::Nobody { first, no_account }) => {
                        nobody_answers(&panel, w, lines, &first, no_account)
                    }
                    None => {}
                }
            });
            return;
        }
        let accounts = w.get(panel.accounts);
        let dashboards = w.get(panel.dashboards);
        w.get(changed);
        w.get(panel.redraw);
        let data = panel.data.borrow().clone();
        let roster = data
            .as_ref()
            .map(|s| fiotes(&s.visible))
            .unwrap_or_default();
        let fresh = panel.fresh.borrow().clone();
        let all = model_offers(&accounts);
        let stacked = w.read(stacked);
        let no_account = accounts.as_array().is_some_and(Vec::is_empty);
        w.untrack(|w| {
            for id in &fresh.to {
                let name = roster
                    .iter()
                    .find(|(r, _)| r == id)
                    .map_or(id.as_str(), |(_, n)| n.as_str())
                    .to_owned();
                let one = look::column(w, lines, 4.);
                let line = w.node(
                    one,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .gap(8.)
                        .min_h(30.)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                let photo = faces::face(w, line, id, &name, "", 0, true, 20.);
                panel.actor_link(w, photo, id, &name, true);
                let speaker = w.node(
                    line,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(if stacked {
                            Sizing::Fill(1.)
                        } else {
                            Sizing::Fixed(124.)
                        })
                        .clip(),
                    Visual::NONE,
                );
                words(
                    w,
                    speaker,
                    LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                    look::text(look::BODY, look::INK),
                    &name,
                );
                panel.actor_link(w, speaker, id, &name, true);
                let choice = fresh.choices.get(id);
                let saved = dashboards
                    .as_ref()
                    .map(|s| array(&s.visible["fiotes"]))
                    .unwrap_or_default();
                let selected =
                    ThreadModel::resolve(&accounts, saved, id, choice.unwrap_or(&Value::Null));
                let at = selected.index(&all);
                let thinking = selected.reasoning.as_deref();
                if thinking.is_some() || at.is_some_and(|i| !all[i].levels.is_empty()) {
                    words(
                        w,
                        speaker,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::SMALL, SECONDARY),
                        &format!("{} thinking", thinking.unwrap_or("Automatic")),
                    );
                }
                let model_row = if stacked { one } else { line };
                if all.is_empty() && !array(&accounts).iter().any(|a| text(a, "route") == "model") {
                    words(
                        w,
                        model_row,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::BODY, SECONDARY),
                        if selected.model.is_empty() {
                            "Its model"
                        } else {
                            &selected.model
                        },
                    );
                } else {
                    let (q, fiote) = (panel.clone(), id.clone());
                    thread_model_picker(
                        &panel,
                        w,
                        model_row,
                        &name,
                        &selected,
                        &all,
                        move |w, offer| {
                            q.fresh.borrow_mut().choices.insert(
                                fiote.clone(),
                                json!({"fiote":fiote,"account":offer.account,"model":offer.model,
                                "reasoning":null,"fast":false}),
                            );
                            w.notify(changed.id);
                        },
                    );
                }
                if let Some(model)=at.map(|index|&all[index]) && (!model.levels.is_empty()||model.fast){
                    let options=look::row(w,one,look::COLUMN_GAP);
                    let base=json!({"fiote":id,"account":model.account,"model":model.model,"reasoning":selected.reasoning,"fast":selected.fast});
                    let update=|key:&'static str|{
                        let (q,fiote,base)=(panel.clone(),id.clone(),base.clone());
                        move|w:&mut World,value:Value|{
                            let mut choice=base.clone();
                            choice[key]=value;
                            q.fresh.borrow_mut().choices.insert(fiote.clone(),choice);
                            w.notify(changed.id);
                        }
                    };
                    if !model.levels.is_empty(){
                        let levels=model.levels.clone();
                        let names=std::iter::once(Arc::<str>::from("Automatic")).chain(levels.iter().map(|s|Arc::from(s.as_str()))).collect::<Vec<_>>();
                        let index=levels.iter().position(|s|Some(s.as_str())==thinking).map_or(0,|i|i+1);
                        let choose=update("reasoning");
                        settings::parts::combo(w,options,"Reasoning effort","Automatic",move |_|names.clone(),move |_|Some(index),move|w,i|choose(w,json!(i.checked_sub(1).and_then(|j|levels.get(j)))));
                    }
                    if model.fast{
                        let speed=update("fast");
                        let fast=selected.fast;
                        plain(w,options,if fast{"Use standard speed"}else{"Use fast replies"},move|w|speed(w,json!(!fast)));
                    }
                }
                let chat_only = fresh.chat_only.contains(id);
                if !chat_only {
                    let (q,uid)=(panel.clone(),id.clone());
                    let location=dashboards.as_ref().filter(|s|text(&s.visible,"record")==id).map(|s|status_bar::directory(&s.visible)).filter(|s|!s.is_empty()).unwrap_or("Fiote folder and access");
                    let directory=plain(w,one,location,move|w|settings::open_fiote(&q,w,&uid));
                    w.rows.handlers.entry(directory).or_default().tooltip=Some("Review the working folder and tools for this Fiote".into());
                }
                if chat_only || uses_model(&accounts, id) {
                    let (q, fiote) = (panel.clone(), id.clone());
                    chat_only_button(w, line, &name, chat_only, move |w| {
                        let mut draft = q.fresh.borrow_mut();
                        if chat_only {
                            draft.chat_only.remove(&fiote);
                        } else {
                            draft.chat_only.insert(fiote.clone());
                        }
                        drop(draft);
                        w.notify(changed.id);
                    });
                }
                if let Some(c) = choice.filter(|c| !text(c, "model").is_empty()) {
                    let (account, model) =
                        (text(c, "account").to_owned(), text(c, "model").to_owned());
                    let fiote = id.clone();
                    panel.operator_button(
                        w,
                        one,
                        &format!("Use for {name} from now on"),
                        move |p, w| {
                            p.quiet(
                                w,
                                "UseAccount",
                                json!({"record":fiote,"account":account,"model":model}),
                                |p, w, s| {
                                    if let Some(s) = s {
                                        let saved = match text(s, "saved") {
                                            "" => "Saved",
                                            saved => saved,
                                        };
                                        w.set(p.status, saved.into());
                                    }
                                },
                            );
                        },
                    );
                }
                if let Some(lacks) = dashboards
                    .as_ref()
                    .and_then(|s| Lacks::of(&s.visible, id, no_account))
                {
                    cannot_answer(&panel, w, one, id, &name, lacks);
                }
            }
        });
    });
}

fn cannot_answer(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    id: &str,
    name: &str,
    lacks: Lacks,
) {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let said = lacks.said(name);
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
            name: Some(format!("{name} can't answer").into()),
            value: Some(said.into()),
            ..Default::default()
        },
    );
    lacks.repairs(p, w, line, id, name, false);
}

fn nobody_answers(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, first: &str, no_account: bool) {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let said = if no_account {
        "No Fiote can answer · Needs a provider"
    } else {
        "No Fiote can answer · Needs a model"
    };
    let n = w.label(
        line,
        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
        look::text(look::SMALL, SECONDARY),
        said,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some("No Fiote can answer".into()),
            value: Some(said.into()),
            ..Default::default()
        },
    );
    let (q, record) = (p.clone(), first.to_owned());
    let b = if no_account {
        plain(w, line, "Connect a provider", move |w| {
            settings::connect_for(&q, w, &record)
        })
    } else {
        plain(w, line, "Choose a model", move |w| {
            settings::open_fiote(&q, w, &record)
        })
    };
    w.part_key(b, "geist-authority");
}

fn message(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    adding: Signal<bool>,
    changed: Signal<()>,
) {
    let status = look::row(w, parent, look::COLUMN_GAP);
    let panel = p.clone();
    icon_plain(w, status, Icon::General, "Customize status bar", move |w| {
        panel.open_page(w, Page::Settings(Section::Threads))
    });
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
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(4.)
            .align(Align::Start, Align::End),
        Visual::NONE,
    );
    plus(w, row, adding);
    let holder = holder(w, row);
    let style = look::text(look::INPUT, look::INK);
    let pad = FIELD_PAD;
    let layout = LayoutStyle {
        padding: pad,
        ..LayoutStyle::default().w(Sizing::Fill(1.)).clip()
    };
    let field = look::scrolling_input(w, holder, layout, field_look(), style, 160.);
    follow_height(w, field, layout);
    placeholder(w, holder, field, "Message…", style, pad);
    w.semantics(
        field,
        Semantics {
            role: Role::TextInput,
            name: Some("Message".into()),
            ..Default::default()
        },
    );
    p.message.set(field);
    meter::mount(
        p,
        w,
        context,
        parent,
        Rc::new(move |w| {
            let Some(field) = w.fields.get(&field) else {
                return 0;
            };
            let (changed, bytes) = (field.changed, field.field.text().len());
            w.track_signal(changed);
            bytes
        }),
        Some(changed),
    );
    let draft = p.fresh.borrow().text.clone();
    if !draft.is_empty() {
        w.set_field_text(field, &draft);
    }
    let pending = w.signal(None::<(String, Fresh)>);
    let panel = p.clone();
    let submit = move |w: &mut World| {
        let typed = w.field_text(field).unwrap_or_default().trim().to_owned();
        if typed.is_empty() && panel.fresh.borrow().files.is_empty() {
            w.set(panel.status, "Write the first message".into());
            return;
        }
        w.set(pending, Some((typed, panel.fresh.borrow().clone())));
    };
    let panel = p.clone();
    let busy = p.starting.clone();
    w.effect(move |w| {
        let Some((typed, fresh)) = w.get(pending) else {
            return;
        };
        let accounts = w.get(panel.accounts);
        let dashboards = w.get(panel.dashboards);
        if !fresh.automatic && !fresh.to.is_empty() {
            w.get(panel.redraw);
            let data = panel.data.borrow();
            let Some(roster) = data
                .as_ref()
                .or(dashboards.as_ref())
                .and_then(|s| s.visible["fiotes"].as_array())
            else {
                return;
            };
            if fresh
                .to
                .iter()
                .any(|id| !roster.iter().any(|f| text(f, "record") == id))
            {
                w.set(pending, None);
                w.set(panel.status, CHOOSE_RECIPIENT.into());
                return;
            }
        }
        if fresh.missing_source {
            w.set(pending, None);
            w.set(panel.status, CHOOSE_SOURCE.into());
            return;
        }
        let next = first_message(&fresh, &accounts, dashboards.as_ref().map(|s| &s.visible));
        if next == FirstMessage::Checking {
            return;
        }
        w.untrack(|w| {
            w.set(pending, None);
            if busy.get()
                || w.peek(panel.page) != Some(Page::NewThread)
                || panel.message.get() != field
                || *panel.fresh.borrow() != fresh
                || w.field_text(field).unwrap_or_default().trim() != typed
            {
                return;
            }
            if let FirstMessage::Connect(id) = next {
                settings::connect_for(&panel, w, &id);
            } else {
                send(&panel, w, field, &busy, fresh, typed);
            }
        });
    });
    let enter = submit.clone();
    w.rows.handlers.entry(field).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
            if !matches!(ks, keysym::RETURN | KP_ENTER) || mods.has(Mods::SHIFT) {
                return false;
            }
            if repeat || w.fields.get(&field).is_some_and(|f| f.field.is_composing()) {
                return true;
            }
            enter(w);
            true
        },
    ));
    let files = p.clone();
    send_icon(
        w,
        row,
        "Send",
        move |w| {
            w.get(changed);
            !files.fresh.borrow().files.is_empty()
                || w.field_value(field)
                    .is_some_and(|(t, _)| !t.trim().is_empty())
        },
        submit,
    );
    let panel = p.clone();
    let generation = w.peek(p.generation);
    w.on_cleanup(move |w| {
        if generation == w.peek(panel.generation)
            && let Some(text) = w.field_text(field)
        {
            panel.fresh.borrow_mut().text = text.to_owned();
        }
    });
    let search = p.search.get();
    if p.refocus.get() != Refocus::Search && w.focus.map(|f| f.1) != Some(search) {
        w.focus_field(field);
    }
}

fn plus(w: &mut World, row: NodeIdx, adding: Signal<bool>) {
    let plus = icon_plain(w, row, Icon::Plus, ADD, move |w| {
        let open = w.peek(adding).unwrap_or(false);
        w.set(adding, !open);
    });
    w.effect(move |w| {
        let open = w.get(adding);
        w.semantics(
            plus,
            Semantics {
                role: Role::Button,
                name: Some(ADD.into()),
                expanded: Some(open),
                ..Default::default()
            },
        );
    });
    w.on_cleanup(move |w| {
        if w.rt.signal_alive(adding.id) {
            w.set(adding, false);
        }
    });
}

fn add_panel(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    adding: Signal<bool>,
    changed: Signal<()>,
) {
    let files = look::column(w, parent, look::INPUT_PAD);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(changed);
        let attachments = panel.fresh.borrow().files.clone();
        w.untrack(|w| {
            for (i, file) in attachments.iter().enumerate() {
                let p = panel.clone();
                plain(w, files, &format!("{} · Remove", &file.name), move |w| {
                    let mut fresh = p.fresh.borrow_mut();
                    if i < fresh.files.len() {
                        fresh.files.remove(i);
                    }
                    drop(fresh);
                    w.notify(changed.id);
                });
            }
        })
    });
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)),
        Visual::NONE,
    );
    let panel = p.clone();
    w.effect(move |w| {
        if !w.get(adding) {
            return;
        }
        let p = panel.clone();
        w.untrack(|w| {
            let col = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)).pad(8.).gap(8.),
                popover_look(),
            );
            w.semantics(
                col,
                Semantics {
                    role: Role::Group,
                    name: Some(ADD.into()),
                    ..Default::default()
                },
            );
            if let Some(host) = w.ext::<lince_component_hosts::Dictation>() {
                let q = p.clone();
                (host.0)(
                    w,
                    p.item,
                    col,
                    Rc::new(
                        move |w: &mut World, transcript: &str| -> Result<(), Arc<str>> {
                            let field = q.message.get();
                            let original =
                                w.field_text(field).ok_or("The draft is closed")?.to_owned();
                            let separator =
                                if original.is_empty() || original.ends_with(char::is_whitespace) {
                                    ""
                                } else {
                                    " "
                                };
                            w.set_field_text(field, &format!("{original}{separator}{transcript}"));
                            Ok(())
                        },
                    ),
                );
            }
            let panel = p.clone();
            lince_sync::picker(
                w,
                col,
                "Attach file",
                p.item,
                lince_content::vocab::FileMode::Read,
                lince_content::vocab::FileScope::File,
                move |w, grant, name| {
                    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
                    if name.is_empty()
                        || name.chars().any(char::is_control)
                        || matches!(name, "." | "..")
                    {
                        w.set(panel.status, "Choose a named file.".into());
                        return;
                    }
                    let panel = panel.clone();
                    let name: Arc<str> = name.into();
                    let id = w.fetch(grant, 4194305);
                    w.set(panel.status, "Reading file…".into());
                    let status = panel.status;
                    w.on_cleanup(move |w| {
                        w.cancel_fetch(id);
                        if w.peek(status).as_deref() == Some("Reading file…") {
                            w.set(status, "".into());
                        }
                    });
                    w.effect(move |w| {
                        if let Some(result) = w.fetched(id) {
                            w.untrack(|w| {
                                w.cancel_fetch(id);
                                let mut fresh = panel.fresh.borrow_mut();
                                match result {
                                    Err(reason) => w.set(panel.status, reason),
                                    Ok(bytes)
                                        if fresh.files.len() >= 16
                                            || fresh
                                                .files
                                                .iter()
                                                .map(|f| f.bytes.len())
                                                .sum::<usize>()
                                                + bytes.len()
                                                > 4194304 =>
                                    {
                                        w.set(
                                            panel.status,
                                            "Use at most 16 files totaling 4 MiB.".into(),
                                        )
                                    }
                                    Ok(bytes) => {
                                        fresh.files.push(lince_component_hosts::ThreadFile {
                                            name: name.clone(),
                                            bytes,
                                        });
                                        drop(fresh);
                                        w.notify(changed.id);
                                        w.set(panel.status, "".into());
                                        w.set(adding, false);
                                    }
                                }
                            });
                        }
                    });
                },
            );
            p.message_tools(w, col);
            look::paragraph(
                w,
                col,
                look::SMALL,
                SECONDARY,
                "Steps and questions go in once the thread starts.",
            );
        });
    });
}

const ADD: &str = "Add to message";

#[derive(Debug, PartialEq)]
enum FirstMessage {
    Checking,
    Connect(String),
    Send,
}

fn first_message(fresh: &Fresh, accounts: &Value, dashboard: Option<&Value>) -> FirstMessage {
    if (!fresh.automatic && fresh.to.len() != 1)
        || accounts.as_array().is_some_and(|a| !a.is_empty())
    {
        return FirstMessage::Send;
    }
    let Some(s) = dashboard else {
        return FirstMessage::Checking;
    };
    let id = if fresh.automatic {
        text(&s["intake"], "record")
    } else {
        &fresh.to[0]
    };
    if ready(s, id) == Some(true)
        || (!fresh.automatic && !array(&s["fiotes"]).iter().any(|f| text(f, "record") == id))
    {
        return FirstMessage::Send;
    }
    if !accounts.is_array() {
        return FirstMessage::Checking;
    }
    FirstMessage::Connect(id.to_owned())
}

fn thread_choices(fresh: &Fresh) -> Vec<Value> {
    fresh
        .to
        .iter()
        .filter_map(|id| {
            let choice = fresh.choices.get(id).cloned();
            if !fresh.chat_only.contains(id) {
                return choice;
            }
            let mut choice = choice.unwrap_or_else(|| json!({"fiote":id}));
            choice["chat_only"] = true.into();
            Some(choice)
        })
        .collect()
}

fn send(
    p: &Rc<Panel>,
    w: &mut World,
    field: NodeIdx,
    busy: &Rc<Cell<bool>>,
    fresh: Fresh,
    typed: String,
) {
    busy.set(true);
    let mut recipients: Vec<Value> = fresh
        .to
        .iter()
        .map(|id| json!({"id":id,"mode":"always"}))
        .collect();
    if fresh.automatic {
        recipients = vec![json!({"id":AUTOMATIC,"mode":"always"})];
    }
    let title = if fresh.title.trim().is_empty() {
        if typed.is_empty() {
            fresh
                .files
                .first()
                .map(|f| f.name.to_string())
                .unwrap_or_default()
        } else {
            first_words(&typed)
        }
    } else {
        fresh.title.trim().to_owned()
    };
    let choices = thread_choices(&fresh);
    w.set(p.status, "Starting the thread…".into());
    let busy = busy.clone();
    let source = fresh.source.clone();
    let key = json!({"source":source,"recipients":recipients,"title":fresh.title.trim(),"choices":choices});
    let previous = p.created.take();
    if let Some((prior, source, thread)) = previous
        && prior == key
    {
        busy.set(false);
        return deliver(p, w, field, fresh, typed, &source, &thread);
    }
    p.quiet(
        w,
        "NewThread",
        json!({"source":source,"title":title,"recipients":recipients,"choices":choices}),
        move |p, w, s| {
            busy.set(false);
            let Some(s) = s else { return };
            let Some(thread) = s["opened_thread"].as_str().filter(|t| !t.is_empty()) else {
                w.set(p.status, "The thread was not started".into());
                return;
            };
            if w.peek(p.page) != Some(Page::NewThread)
                || p.message.get() != field
                || *p.fresh.borrow() != fresh
                || w.field_text(field).unwrap_or_default().trim() != typed
            {
                p.created
                    .replace(Some((key, text(s, "opened_source").into(), thread.into())));
                w.set(
                    p.status,
                    "The thread was created. Review your draft before sending.".into(),
                );
                return;
            }
            deliver(p, w, field, fresh, typed, text(s, "opened_source"), thread);
        },
    );
}

fn deliver(
    p: &Rc<Panel>,
    w: &mut World,
    field: NodeIdx,
    fresh: Fresh,
    typed: String,
    source: &str,
    thread: &str,
) {
    remember(p, w, &fresh);
    {
        let mut fresh = p.fresh.borrow_mut();
        fresh.title.clear();
        fresh.files.clear();
        fresh.text.clear();
        fresh.choices.clear();
        fresh.chat_only.clear();
        fresh.ready = false;
    }
    if w.rows.is_live(field) {
        w.set_field_text(field, "");
    }
    p.first
        .replace(Some((thread.to_owned(), typed, fresh.files)));
    w.set(p.status, "".into());
    p.open_thread(w, source, thread);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_saved_recipient_blocks_pending_sends_until_the_user_chooses_again() {
        use lince_content::bus::{Body, Envelope, Receipt, Reply, Request};
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = test_stage(
            [640., 520.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "", "", "draft");
                let defaults = json!({"include":"list","include_list":["missing"]});
                p.restore(w, "", "", false, &defaults.to_string());
                p.fresh.borrow_mut().text = "Unsent note".into();
                fill(&p, w);
                let changed = w.signal(());
                choice(&p, w, root, "current", "Current Fiote", changed);
                let adding = w.signal(false);
                message(&p, w, root, adding, changed);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        let sent = |w: &World| {
            w.store
                .out
                .iter()
                .filter_map(|request| {
                    let Request::Run { spec, .. } = request else {
                        return None;
                    };
                    let value: Value = serde_json::from_str(spec.strip_prefix(PREFIX)?).ok()?;
                    value.get("NewThread").cloned()
                })
                .collect::<Vec<_>>()
        };
        stage
            .w()
            .set(p.accounts, Rc::new(json!([{"id":"connected"}])));
        stage.pump();
        stage.press(keysym::RETURN);
        stage.pump();
        assert!(sent(stage.w()).is_empty());
        p.accept(stage.w(), Arc::new(Status {
            visible: json!({"record":"current","fiotes":[{"record":"current","title":"Current Fiote"}]}),
            tokens: BTreeMap::new(),
        }));
        stage.pump();
        assert!(sent(stage.w()).is_empty());
        assert_eq!(stage.w().peek(p.status).as_deref(), Some(CHOOSE_RECIPIENT));
        assert_eq!(stage.w().field_text(p.message.get()), Some("Unsent note"));
        stage.click(Role::Button, "Current Fiote").unwrap();
        stage.pump();
        assert!(sent(stage.w()).is_empty());
        stage.w().focus_field(p.message.get());
        stage.press(keysym::RETURN);
        stage.pump();
        let requests = sent(stage.w());
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0]["recipients"],
            json!([{"id":"current","mode":"always"}])
        );
        let id = stage
            .w()
            .store
            .out
            .iter()
            .find_map(|request| {
                let Request::Run { id, spec, .. } = request else {
                    return None;
                };
                spec.contains("\"NewThread\"").then_some(*id)
            })
            .unwrap();
        stage.w().set_field_text(p.message.get(), "Edited draft");
        stage.w().apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Ok(Some(Reply::new(Arc::new(Status {
                    visible: json!({"opened_thread": "created"}),
                    tokens: BTreeMap::new(),
                })))),
            }),
        });
        stage.pump();
        assert_eq!(stage.w().field_text(p.message.get()), Some("Edited draft"));
        assert!(p.first.borrow().is_none());
        assert!(p.thread.borrow().is_empty());
        stage.w().focus_field(p.message.get());
        stage.press(keysym::RETURN);
        stage.pump();
        assert_eq!(sent(stage.w()).len(), 1);
        assert_eq!(&*p.thread.borrow(), "created");
        assert_eq!(p.first.borrow().as_ref().unwrap().1, "Edited draft");
    }

    #[test]
    fn enter_after_saving_a_standalone_agent_waits_for_its_new_dashboard() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let status = |ready: bool| {
            Arc::new(Status {
                visible: json!({
                    "intake":{"record":"design"},
                    "fiotes":[{"record":"design","dashboard":{"ready":ready}}]
                }),
                tokens: BTreeMap::new(),
            })
        };
        let mut stage = test_stage(
            [420., 520.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                p.fresh.replace(Fresh {
                    ready: true,
                    automatic: true,
                    text: "Hello".into(),
                    ..Default::default()
                });
                p.open_account(w);
                w.set(p.accounts, Rc::new(json!([])));
                w.set(p.dashboards, Some(status(false)));
                p.open_page(w, Page::NewThread);
                assert!(w.peek(p.accounts).unwrap().is_null());
                let narrow = w.memo(|_| true);
                show(&p, w, root, narrow);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        stage.w().set(p.accounts, Rc::new(json!([])));
        stage.pump();
        stage.press(keysym::RETURN);
        stage.pump();
        assert_eq!(stage.w().peek(p.page), Some(Page::NewThread));
        assert_eq!(stage.w().field_text(p.message.get()), Some("Hello"));
        assert_ne!(
            stage.w().peek(p.status).as_deref(),
            Some("Starting the thread…")
        );
        stage.w().set(p.dashboards, Some(status(true)));
        stage.pump();
        assert_eq!(
            stage.w().peek(p.status).as_deref(),
            Some("Starting the thread…")
        );
    }

    #[test]
    fn the_setup_button_survives_status_arriving_while_the_person_clicks() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let status = |ready: bool| {
            Arc::new(Status {
                visible: json!({
                    "intake":{"record":"design","title":"Design","enabled":false},
                    "fiotes":[{"record":"design","dashboard":{"enabled":ready,"ready":ready}}]
                }),
                tokens: BTreeMap::new(),
            })
        };
        let mut stage = test_stage(
            [640., 380.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                p.fresh.borrow_mut().automatic = true;
                p.data.replace(Some(status(false)));
                w.set(p.accounts, Rc::new(json!([])));
                let changed = w.signal(());
                let narrow = w.memo(|_| false);
                answers(&p, w, root, changed, narrow);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        let button = "Connect a provider for Design";
        let n = stage.find(Role::Button, button).unwrap();
        let [x, y, width, height] = stage.node_rect(n).unwrap();
        let point = [x + width / 2., y + height / 2.];
        let before = stage.hit(point).unwrap();
        stage.w().set(p.dashboards, Some(status(false)));
        stage.w().notify(p.redraw.id);
        stage.pump();
        let after = stage.hit(point).unwrap();
        assert_eq!((before.1, before.2), (after.1, after.2));
        stage.click(Role::Button, button).unwrap();
        assert_eq!(
            stage.w().peek(p.page),
            Some(Page::Settings(Section::Providers))
        );
        stage.w().set(p.dashboards, Some(status(true)));
        stage.pump();
        assert!(stage.find(Role::Button, button).is_none());
    }

    #[test]
    fn the_last_new_thread_recipient_is_fully_clickable_without_scrolling() {
        let mut stage = test_stage(
            [640., 380.],
            Rc::new(|w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                p.data.replace(Some(Arc::new(Status {
                    visible: json!({"fiotes":[
                        {"record":"design","title":"Design"},
                        {"record":"review","title":"Review"}
                    ]}),
                    tokens: BTreeMap::new(),
                })));
                let changed = w.signal(());
                to_line(&p, w, root, changed);
            }),
        );
        stage.click(Role::Button, "To").unwrap();
        let last = stage.find(Role::Button, "Review").unwrap();
        let popup = stage.w().rows.item[last as usize];
        let size = stage.w().item_size(popup);
        let item = stage.items.get_mut(&popup).unwrap();
        item.pos = [0., 50.];
        item.size = size;
        item.level = lince_content::vocab::Lod::Live;
        let [x, y, width, height] = stage.node_rect(last).unwrap();
        stage.click_at([x + width / 2., y + height - 1.]);
        assert_eq!(stage.w().rows.semantics[&last].checked, Some(true));
    }

    #[test]
    fn narrow_recipient_list_reveals_the_last_target_and_returns_to_the_trigger() {
        use lince_content::text::keys::keysym;
        let mut stage = test_stage(
            [230., 420.],
            Rc::new(|w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                let roster = (0..18)
                    .map(|i| {
                        json!({
                            "record":format!("design-{i}"), "title":format!("Reviewer {i:02}")
                        })
                    })
                    .collect::<Vec<_>>();
                p.data.replace(Some(Arc::new(Status {
                    visible: json!({"fiotes":roster}),
                    tokens: BTreeMap::new(),
                })));
                let changed = w.signal(());
                to_line(&p, w, root, changed);
            }),
        );
        stage.click(Role::Button, "To").unwrap();
        let last = stage.find(Role::Button, "Reviewer 17").unwrap();
        let popup = stage.w().rows.item[last as usize];
        let size = stage.w().item_size(popup);
        let item = stage.items.get_mut(&popup).unwrap();
        item.pos = [0., 40.];
        item.size = size;
        item.level = lince_content::vocab::Lod::Live;
        stage.press(keysym::END);
        stage.pump();
        assert_eq!(stage.w().focus.map(|f| f.1), Some(last));
        let [x, y, width, height] = stage.node_rect(last).unwrap();
        assert!(height > 0. && y + height <= 40. + size[1] + 1.);
        stage.click_at([x + width / 2., y + height - 1.]);
        assert_eq!(stage.w().rows.semantics[&last].checked, Some(true));
        stage.press(keysym::ESCAPE);
        stage.pump();
        assert!(stage.find(Role::Button, "Reviewer 17").is_none());
        stage.click(Role::Button, "To").unwrap();
        stage.click(Role::Button, "To").unwrap();
        assert!(stage.find(Role::Button, "Reviewer 17").is_none());
    }

    #[test]
    fn model_addresses_stay_inside_the_closed_field_after_a_resize() {
        use lince_content::style::Overflow;
        let mut stage = test_stage(
            [388., 300.],
            Rc::new(|w, _, root| {
                settings::parts::picker(
                    w,
                    root,
                    "Model for Design",
                    |_| {
                        model_caption(
                            "Scripted Careful",
                            "Custom endpoint · 127.0.0.1:39341/v1/blue",
                        )
                    },
                    Rc::new(|_| Vec::new()),
                    Rc::new(|_, _| {}),
                );
            }),
        );
        let combo = stage.find(Role::ComboBox, "Model for Design").unwrap();
        let line = stage.w().rows.children(combo).next().unwrap();
        let label = stage.w().rows.children(line).next().unwrap();
        let height = stage.w().rows.lbox[combo as usize].h;
        let layout = stage.w().rows.text[&label].layout.clone().unwrap();
        assert_eq!(layout.lines.len(), 1);
        stage.resize(1, [160., 300.]);
        stage.pump();
        let w = stage.w();
        assert_eq!(w.rows.lbox[combo as usize].h, height);
        assert_eq!(w.layout_of(line).overflow, [Overflow::Clip; 2]);
        assert!(w.rows.lbox[line as usize].h <= layout.height.ceil());
        assert!(w.rows.text[&label].layout.as_ref().unwrap().lines.len() > 1);
        assert_eq!(
            w.rows.semantics[&combo].value.as_deref(),
            Some("Scripted Careful · 127.0.0.1:39341/v1/blue")
        );
    }

    #[test]
    fn selected_models_keep_the_distinguishing_part_of_an_endpoint_in_view() {
        let accounts = json!([{
            "id":"blue",
            "provider_label":"Custom endpoint · 127.0.0.1:1234/v1/blue",
            "models":[{"id":"careful-2","name":"Scripted Careful"}]
        }]);
        let offers = model_offers(&accounts);
        let offer = &offers[0];
        assert_eq!(
            model_caption(&offer.name, &offer.service).as_ref(),
            "Scripted Careful · 127.0.0.1:1234/v1/blue"
        );
        assert_eq!(
            offer.title(),
            "Scripted Careful · Custom endpoint · 127.0.0.1:1234/v1/blue"
        );
        assert_eq!(
            model_caption("Local", "Ollama · localhost").as_ref(),
            "Local · Ollama · localhost"
        );
    }

    #[test]
    fn the_model_picker_keeps_favorites_first_and_searchable_by_id_on_each_account() {
        let accounts = json!([
            {"id":"a","provider_label":"Blue","models":[{"id":"small"},{"id":"large","name":"Careful"}],
             "favorites":["large"]},
            {"id":"b","provider_label":"Green","models":[{"id":"large","name":"Careful"}]},
            {"id":"c","state":"pending","models":[{"id":"waiting"}]}
        ]);
        let choices = model_choices(&model_offers(&accounts), "b", "large");
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[0].name, "Careful · Blue");
        assert_eq!(choices[0].detail, "large");
        assert!(!choices[0].current);
        assert_eq!(choices[1].detail, "small");
        assert_eq!(choices[2].name, "Careful · Green");
        assert!(choices[2].current);
        assert_ne!(choices[0].key, choices[2].key);
    }

    #[test]
    fn saved_accounts_keep_their_identity_in_discovery_and_expired_rows_cannot_be_chosen() {
        let accounts = json!([
            {"id":"one","route":"model","provider":"chatgpt","nickname":"Work","hint":"a…@example.org",
             "models":[{"id":"fresh","name":"Provider name","reasoning":["future"]}], "manual_models":["custom"]},
            {"id":"two","state":"sign-in-again","models":[{"id":"old"}]}
        ]);
        let offers = model_offers(&accounts);
        assert_eq!(offers.len(), 2);
        let listed = offers.iter().find(|o| o.model == "fresh").unwrap();
        assert_eq!(
            listed.title(),
            "Provider name · ChatGPT · Work · a…@example.org"
        );
        assert_eq!(listed.levels, ["future"]);
        assert!(
            offers
                .iter()
                .any(|o| o.model == "custom" && o.title().contains("unverified"))
        );
    }

    #[test]
    fn the_same_model_on_two_accounts_follows_the_speaker_only_after_reset() {
        let accounts = json!([
            {"id":"blue","models":[{"id":"same"}]},
            {"id":"green","models":[{"id":"same"}],"used_by":["design"]}
        ]);
        let roster = json!([{"record":"design",
            "dashboard":{"model":"same","reasoning":"high","fast":true}}]);
        let models = model_offers(&accounts);
        let pinned = json!({"account":"blue","model":"same","chat_only":true});
        let model = ThreadModel::resolve(&accounts, array(&roster), "design", &pinned);
        assert!(model.overridden);
        assert_eq!(model.index(&models), Some(0));
        assert_eq!(model.index(&models[1..]), None);
        assert_eq!(model.placeholder(), "Choose a model");
        assert_eq!(model.reasoning, None);
        assert!(!model.fast);

        let chat = json!({"fiote":"design","chat_only":true});
        let model = ThreadModel::resolve(&accounts, array(&roster), "design", &chat);
        assert!(!model.overridden);
        assert_eq!(model.index(&models), Some(1));
        assert_eq!(model.reasoning.as_deref(), Some("high"));
        assert!(model.fast);
    }

    #[test]
    fn chat_only_applies_to_the_selected_speaker_and_leaves_saved_models_alone() {
        let mut draft = Fresh {
            to: vec!["design".into(), "review".into()],
            chat_only: BTreeSet::from(["design".into(), "removed".into()]),
            ..Fresh::default()
        };
        assert_eq!(
            thread_choices(&draft),
            vec![json!({"fiote":"design","chat_only":true})]
        );
        let model = json!({"fiote":"design","model":"brisk"});
        draft.choices.insert("design".into(), model.clone());
        assert_eq!(
            thread_choices(&draft),
            vec![json!({"fiote":"design","model":"brisk","chat_only":true})]
        );
        assert_eq!(draft.choices["design"], model);
        draft.chat_only.clear();
        assert_eq!(thread_choices(&draft), vec![model]);
    }

    #[test]
    fn first_message_waits_for_the_account_and_the_actual_speaker() {
        use FirstMessage::*;
        let dashboard = json!({
            "intake": {"record":"intake"},
            "fiotes": [
                {"record":"design","dashboard":{"ready":false}},
                {"record":"intake","dashboard":{"ready":false}},
                {"record":"local","dashboard":{"ready":true}}
            ]
        });
        let mut draft = Fresh {
            automatic: true,
            ..Fresh::default()
        };
        let empty = json!([]);
        let selected = Some(&dashboard);
        assert_eq!(first_message(&draft, &empty, None), Checking);
        assert_eq!(first_message(&draft, &Value::Null, selected), Checking);
        assert_eq!(
            first_message(&draft, &empty, selected),
            Connect("intake".into())
        );
        assert_eq!(
            first_message(&draft, &json!([{"id":"account"}]), selected),
            Send
        );

        draft.automatic = false;
        draft.to = vec!["design".into()];
        assert_eq!(
            first_message(&draft, &empty, selected),
            Connect("design".into())
        );
        for targets in [
            vec!["local"],
            vec!["person"],
            vec!["person", "design"],
            vec![],
        ] {
            draft.to = targets.into_iter().map(String::from).collect();
            assert_eq!(first_message(&draft, &empty, selected), Send);
        }
    }
}
