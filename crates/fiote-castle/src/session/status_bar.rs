use super::*;
use settings::parts;

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Directory,
    Branch,
    Model,
    Effort,
    Activity,
    Speed,
    Plan,
}

const FIELDS: [(Field, &str, &str); 7] = [
    (Field::Activity, "show_activity", "Thread activity"),
    (Field::Directory, "show_directory", "Working directory"),
    (Field::Branch, "show_branch", "Git branch"),
    (Field::Model, "show_model", "Thread model"),
    (Field::Effort, "show_effort", "Reasoning effort"),
    (Field::Speed, "show_tps", "Tokens per second"),
    (Field::Plan, "show_plan", "Plan usage"),
];

fn history(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let panel = p.clone();
    let enabled = w.memo(move |w| {
        w.get(panel.redraw);
        panel
            .data
            .borrow()
            .as_ref()
            .is_some_and(|s| s.visible["plan_usage"]["history"] == true)
    });
    let panel = p.clone();
    let toggle = parts::toggle(
        w,
        body,
        "Keep plan history locally",
        move |w| w.read(enabled),
        move |w| {
            let next = !w.read(enabled);
            let id = w.run(Some(panel.item), None, &format!("{HISTORY}{next}"));
            let p = panel.clone();
            w.on_run_end(id, move |w, state| {
                w.forget_run(id);
                if let RunState::Failed(e) = state
                    && w.rt.signal_alive(p.status.id)
                {
                    w.set(p.status, e.clone());
                }
            });
        },
    );
    parts::guard(w, toggle);
    caption(
        w,
        body,
        "Uses provider reports for this Cell. Turning this off clears the graphs and keeps only the current reading in memory.",
    );
}

pub(super) fn customize(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let preview = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(12., 6.)
            .pad_xy(6., 8.),
        Visual::NONE,
    );
    w.semantics(
        preview,
        Semantics {
            role: Role::Group,
            name: Some("Status bar preview".into()),
            ..Default::default()
        },
    );
    let panel = p.clone();
    w.effect(move |w| {
        let prefs = w.get(panel.defaults);
        let live = panel.before.get() == Page::Conversation;
        let mut values = Vec::new();
        for (field, key, name) in FIELDS {
            if prefs[key] == false {
                continue;
            }
            let value = if live {
                label(&panel, w, field, quota::now(), &mut 0)
            } else {
                String::new()
            };
            values.push(if value.is_empty() {
                look::tr_text(name).into()
            } else {
                concise(&value, 18)
            });
        }
        if prefs["show_context"] != false {
            values.push("%".to_owned())
        }
        w.untrack(|w| {
            for value in &values {
                look::label(w, preview, look::SMALL, SECONDARY, value);
            }
        })
    });
    for (key, label) in FIELDS
        .iter()
        .map(|&(_, key, label)| (key, label))
        .chain([("show_context", "Context meter")])
    {
        let defaults = p.defaults;
        parts::toggle(
            w,
            body,
            label,
            move |w| w.get(defaults)[key] != false,
            move |w| {
                let show = w.peek(defaults).unwrap_or_default()[key] == false;
                settings::threads::set(w, defaults, key, show.into());
            },
        );
    }
    history(p, w, body);
}

pub(super) fn directory(s: &Value) -> &str {
    match text(&s["project"], "directory") {
        "" => text(&s["working_directory"], "effective"),
        path => path,
    }
}

fn active(s: &Value) -> &str {
    [
        text(s, "record"),
        text(&s["session"]["context"], "fiote"),
        text(&s["intake"], "record"),
    ]
    .into_iter()
    .find(|v| !v.is_empty())
    .unwrap_or("")
}

fn native(s: &Value, accounts: &Value) -> (ThreadModel, Value) {
    let id = active(s);
    let choice = array(&s["thread_choices"])
        .iter()
        .find(|c| text(c, "fiote") == id)
        .unwrap_or(&Value::Null);
    let mut current = ThreadModel::resolve(accounts, array(&s["fiotes"]), id, choice);
    if current.model.is_empty() {
        current.model = text(&s["settings"], "model").to_owned();
    }
    if !current.overridden {
        current.reasoning = s["settings"]["reasoning"].as_str().map(str::to_owned);
        current.fast = s["settings"]["fast"] == true;
    }
    let base = json!({"fiote":id, "account":current.account, "model":current.model,
        "reasoning": current.reasoning,"fast":current.fast,"chat_only":choice["chat_only"] == true});
    (current, base)
}

fn option(s: &Value, field: Field) -> Option<&Value> {
    let hints = if field == Field::Model {
        &["model"][..]
    } else {
        &["thought_level", "reasoning", "thinking", "effort"][..]
    };
    array(&s["agent_session"]["state"]["options"])
        .iter()
        .find(|option| {
            ["id", "category", "name"].iter().any(|key| {
                let key = text(option, key).to_lowercase();
                hints.iter().any(|hint| key.contains(hint))
            })
        })
}

fn state(s: &Value, thread: &str) -> &'static str {
    let people = array(&s["participants"]);
    if people.iter().any(|p| p["activity"] == "asked") {
        "Needs input"
    } else if array(&s["running"]).iter().any(|v| v == thread)
        || people
            .iter()
            .any(|p| p["replying"] == true || p["activity"] == "working")
    {
        "Working"
    } else if people.iter().any(|p| p["activity"] == "failed") {
        "Failed"
    } else if people.iter().any(|p| p["activity"] == "waiting") {
        "Waiting"
    } else {
        "Idle"
    }
}

pub(super) fn speed(report: &Value) -> Option<f64> {
    let timing = &report["timing"];
    let count = report["output_tokens"]
        .as_u64()?
        .saturating_sub(report["reasoning_tokens"].as_u64().unwrap_or(0));
    let elapsed = timing["last_text_ms"]
        .as_u64()?
        .checked_sub(timing["first_text_ms"].as_u64()?)?;
    (elapsed > 0 && count > 0).then(|| count as f64 * 1000. / elapsed as f64)
}

fn label(p: &Panel, w: &mut World, field: Field, now: u64, estimate: &mut u64) -> String {
    w.get(p.redraw);
    if *p.data_thread.borrow() != *p.thread.borrow() {
        return String::new();
    }
    let data = p.data.borrow();
    let s = data.as_ref().map_or(&Value::Null, |s| &s.visible);
    let inspecting = w.get(p.inspected_fiote);
    if field != Field::Activity && !inspecting.is_empty() && active(s) != inspecting {
        return String::new();
    }
    match field {
        Field::Directory => {
            if conversation::project_access(s).is_some_and(|(mode, _)| mode == "Chat only") {
                return "Chat only".into();
            }
            let dir = directory(s);
            if dir.is_empty() && active(s).is_empty() {
                return String::new();
            }
            std::path::Path::new(dir)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(if dir.is_empty() { "No folder" } else { dir })
                .into()
        }
        Field::Branch => text(s, "branch").into(),
        Field::Model | Field::Effort => {
            if s["agent"].is_object() {
                if let Some(option) = option(s, field) {
                    let id = text(option, "id");
                    let pending = &s["agent_session"]["pending"][id];
                    let value = if pending.is_null() {
                        &option["currentValue"]
                    } else {
                        pending
                    };
                    return agent::choices(option)
                        .into_iter()
                        .find(|(_, v)| v == value)
                        .map(|(name, _)| name)
                        .unwrap_or_else(|| value.as_str().unwrap_or("Default").into());
                }
                return if field == Field::Model {
                    "Agent model"
                } else {
                    "Effort"
                }
                .into();
            }
            if active(s).is_empty() {
                return String::new();
            }
            let (selected, _) = native(s, w.get(p.accounts).as_ref());
            match field {
                Field::Model if selected.model.is_empty() => "Model".into(),
                Field::Model => selected.model,
                _ => selected.reasoning.unwrap_or_else(|| "Auto".into()),
            }
        }
        Field::Activity => state(s, &p.thread.borrow()).into(),
        Field::Speed => {
            let live = w.get(p.replies);
            let mut replying = array(&s["participants"])
                .iter()
                .filter(|a| a["replying"] == true || a["activity"] == "working");
            let speaker = replying.next();
            let scoped = speaker.map_or(s["recipients"].is_null(), |a| {
                text(a, "id") == active(s) && replying.next().is_none()
            });
            if scoped && live.len() == 1 {
                *estimate = live[0].2.unwrap_or_default();
                if *estimate > 0 {
                    return format!("≈{estimate} t/s");
                }
                return "… t/s".into();
            }
            array(&s["usage"])
                .iter()
                .rev()
                .find(|r| r["scope"] == "request")
                .and_then(speed)
                .map_or_else(
                    || {
                        if *estimate > 0 {
                            format!("≈{estimate} t/s")
                        } else {
                            "— t/s".into()
                        }
                    },
                    |tps| format!("{tps:.1} t/s"),
                )
        }
        Field::Plan => quota::summary(&s["plan_usage"], now),
    }
}

fn concise(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_owned();
    }
    let end = value
        .chars()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    format!("{}…{end}", value.chars().take(max - 6).collect::<String>())
}

#[derive(Clone)]
enum Tools {
    Draft(Signal<()>, Signal<bool>),
    Live(details::FolderPick, Signal<u64>),
}

fn selector(
    p: &Rc<Panel>,
    w: &mut World,
    button: NodeIdx,
    list: &[Person],
    selected: &Person,
    tools: Tools,
) {
    let (panel, list, current) = (p.clone(), list.to_vec(), selected.id.clone());
    let height = (list.len() as f32 * 38.
        + if matches!(tools, Tools::Draft(..)) {
            64.
        } else {
            214.
        })
    .min(400.);
    popover(
        w,
        button,
        "Fiote settings",
        [276., height],
        move |w, root, close| {
            let (viewport, col) = scroll_page(w, root);
            for person in &list {
                let (id, q, done) = (person.id.clone(), panel.clone(), close.clone());
                let chosen = id == current;
                let pick = look::row(w, col, 7.);
                let layout = look::button_size(LayoutStyle::row())
                    .w(Sizing::Fill(1.))
                    .gap(8.)
                    .min_h(34.);
                w.set_layout(pick, layout.align(Align::Start, Align::Centre));
                let face = faces::of(w, pick, person, 21.);
                w.rows.handlers.remove(&face);
                w.label(
                    pick,
                    LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                    look::text(look::BODY, look::INK),
                    &person.name,
                );
                if chosen {
                    lince_controls::icon::glyph(
                        w,
                        pick,
                        lince_controls::icon::Icon::Check,
                        15.,
                        SECONDARY,
                    );
                }
                let draft = match &tools {
                    Tools::Draft(changed, _) => Some(*changed),
                    _ => None,
                };
                let name: Arc<str> = format!("Configure {}", person.name).into();
                look::make_button(w, pick, Some(name.clone()), move |w| {
                    done(w);
                    if let Some(changed) = draft {
                        q.fresh.borrow_mut().focused_fiote = id.clone();
                        w.notify(changed.id);
                    } else {
                        w.set(q.inspected_fiote, id.clone());
                    }
                });
                look::flat_button(w, pick, if chosen { CONTROL } else { 0 });
                w.semantics(
                    pick,
                    Semantics {
                        role: Role::Button,
                        name: Some(name),
                        selected: Some(chosen),
                        ..Default::default()
                    },
                );
            }
            match &tools {
                Tools::Draft(_, options) => {
                    let (done, options) = (close.clone(), *options);
                    option_button(w, col, "Reply options", move |w| {
                        done(w);
                        let show = !w.peek(options).unwrap_or(false);
                        w.set(options, show)
                    });
                }
                Tools::Live(pick, clock) => {
                    let data = panel.data.borrow().clone();
                    let s = data.as_ref().map_or(&Value::Null, |s| &s.visible);
                    if active(s) == current {
                        for (field, _, name) in FIELDS {
                            if matches!(field, Field::Activity | Field::Speed)
                                || (field == Field::Branch && text(s, "branch").is_empty())
                                || (field == Field::Plan
                                    && quota::summary(&s["plan_usage"], quota::now()).is_empty())
                            {
                                continue;
                            }
                            let (q, pick, clock, done, expected) = (
                                panel.clone(),
                                pick.clone(),
                                *clock,
                                close.clone(),
                                current.clone(),
                            );
                            option_button(w, col, name, move |w| {
                                done(w);
                                if w.rows.is_live(button)
                                    && q.data
                                        .borrow()
                                        .as_ref()
                                        .is_some_and(|s| active(&s.visible) == expected)
                                {
                                    open(&q, w, button, field, name, &pick, clock);
                                }
                            });
                        }
                    }
                }
            }
            viewport
        },
        None,
    );
}

fn bar(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, tools: Tools) -> (NodeIdx, NodeIdx) {
    let draft = match &tools {
        Tools::Draft(changed, _) => Some(*changed),
        _ => None,
    };
    let row = look::row(w, parent, 4.);
    w.semantics(
        row,
        Semantics {
            role: Role::Group,
            name: Some("Status bar".into()),
            ..Default::default()
        },
    );
    let left = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let right = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(4., 4.)
            .align(Align::End, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    let people = w.memo(move |w| {
        let people = participants::fiotes(&panel, w, draft);
        let data = panel.data.borrow();
        let s = data.as_ref().map_or(&Value::Null, |s| &s.visible);
        let current = if draft.is_some() {
            new_thread::recipient(&panel.fresh.borrow(), s)
                .unwrap_or_default()
                .to_owned()
        } else {
            let target = w.get(panel.inspected_fiote);
            if target.is_empty() {
                active(s).into()
            } else {
                target
            }
        };
        (people, current)
    });
    let panel = p.clone();
    parts::only_when(w, right, move |w| {
        let (actors, _) = w.read(people);
        !actors.is_empty()
            || (draft.is_some() && panel.fresh.borrow().automatic && panel.data.borrow().is_none())
    });
    let slot = w.node(right, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let panel = p.clone();
    w.effect(move |w| {
        let (actors, current) = w.read(people);
        let Some(actor) = actors
            .iter()
            .find(|a| a.id == current)
            .or_else(|| actors.first())
        else {
            return;
        };
        let panel = panel.clone();
        w.untrack(|w| {
            let button = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::row()
                    .min_h(26.)
                    .pad_xy(4., 2.)
                    .gap(4.)
                    .align(Align::Centre, Align::Centre),
                Visual::NONE,
            );
            let face = faces::of(w, button, actor, 19.);
            w.rows.handlers.remove(&face);
            look::label(w, button, look::SMALL, SECONDARY, &concise(&actor.name, 16));
            picker_marker(w, button);
            let name = actor.name.clone();
            let (actors, actor, tools) = (actors.clone(), actor.clone(), tools.clone());
            look::make_button(w, button, Some("Fiote settings".into()), move |w| {
                selector(&panel, w, button, &actors, &actor, tools.clone());
            });
            look::flat_button(w, button, 0);
            w.semantics(
                button,
                Semantics {
                    role: Role::Button,
                    name: Some("Fiote settings".into()),
                    value: Some(name.into()),
                    ..Default::default()
                },
            );
        });
    });
    (left, right)
}

pub(super) fn draft(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    changed: Signal<()>,
    options: Signal<bool>,
    choose_record: Signal<bool>,
) -> NodeIdx {
    let (left, row) = bar(p, w, parent, Tools::Draft(changed, options));
    let link = plain(w, left, "Link a Record", move |w| {
        w.set(choose_record, true)
    });
    let panel = p.clone();
    parts::only_when(w, link, move |w| {
        w.get(changed);
        !w.get(choose_record) && panel.fresh.borrow().source.is_none()
    });
    let area = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::wrap()
            .gaps(4., 4.)
            .align(Align::End, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    let values = w.memo(move |w| {
        w.get(changed);
        w.get(panel.redraw);
        let preferences = w.get(panel.defaults);
        let data = panel.data.borrow();
        let dashboard = w.get(panel.dashboards);
        let status = data.as_ref().map_or(&Value::Null, |s| &s.visible);
        let f = panel.fresh.borrow();
        let id = new_thread::recipient(&f, status).unwrap_or_default();
        let info = dashboard
            .iter()
            .chain(data.iter())
            .find(|s| !id.is_empty() && text(&s.visible, "record") == id)
            .map_or(&Value::Null, |s| &s.visible);
        let fiotes = dashboard
            .as_ref()
            .map_or_else(|| array(&status["fiotes"]), |s| array(&s.visible["fiotes"]));
        let account = w.get(panel.accounts);
        let selected = ThreadModel::resolve(
            &account,
            fiotes,
            id,
            f.choices.get(id).unwrap_or(&Value::Null),
        );
        let mut values = Vec::new();
        for (field, key, label) in FIELDS {
            if preferences[key] == false {
                continue;
            }
            let value = match field {
                Field::Directory if f.chat_only.contains(id) => String::new(),
                Field::Directory => std::path::Path::new(
                    f.folders
                        .get(id)
                        .map_or_else(|| directory(info), |v| v.split(" [").next().unwrap_or(v)),
                )
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("No folder")
                .to_owned(),
                Field::Branch => text(info, "branch").into(),
                Field::Model if f.chat_only.contains(id) => {
                    look::tr(look::Tr::FioteChatOnly).into()
                }
                Field::Model if !selected.model.is_empty() => selected.model.clone(),
                Field::Model => info["settings"]["model"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Model")
                    .into(),
                Field::Effort => selected.reasoning.clone().unwrap_or_else(|| "Auto".into()),
                Field::Plan => quota::summary(&info["plan_usage"], quota::now()),
                Field::Activity | Field::Speed => String::new(),
            };
            if !value.is_empty() {
                values.push((label, concise(&value, 20)))
            }
        }
        values
    });
    w.effect(move |w| {
        let values = w.read(values);
        w.untrack(|w| {
            for (name, value) in &values {
                let button = w.label(
                    area,
                    LayoutStyle::default().min_h(26.).pad_xy(5., 4.),
                    look::text(look::SMALL, SECONDARY),
                    value,
                );
                look::make_button(w, button, Some((*name).into()), move |w| {
                    let show = !w.peek(options).unwrap_or(false);
                    w.set(options, show);
                });
                look::flat_button(w, button, 0);
                look::tip(w, button, name, false);
            }
        });
    });
    row
}

pub(super) fn mount(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) -> (NodeIdx, NodeIdx) {
    let pick = details::FolderPick::default();
    details::folder_granted(p, w, &pick);
    let clock = w.signal(quota::now());
    let (left, row) = bar(p, w, parent, Tools::Live(pick.clone(), clock));
    let source = w.node(
        left,
        NodeKind::Box,
        LayoutStyle::row().max_w(135.).clip(),
        Visual::NONE,
    );
    let shown = p.shown(w);
    let mut buttons = Vec::with_capacity(FIELDS.len());
    for (field, key, name) in FIELDS {
        let panel = p.clone();
        let mut estimate = 0;
        let mut owner = String::new();
        let value = w.memo(move |w| {
            if w.get(panel.defaults)[key] == false {
                return String::new();
            }
            let now = if field == Field::Plan {
                if !w.read(shown) {
                    return String::new();
                }
                w.get(clock);
                quota::now()
            } else {
                0
            };
            if field == Field::Speed {
                w.get(panel.redraw);
                let data = panel.data.borrow();
                let id = data.as_ref().map_or("", |s| active(&s.visible));
                if id != owner {
                    owner = id.into();
                    estimate = 0;
                }
            }
            label(&panel, w, field, now, &mut estimate)
        });
        let button = w.node(
            if field == Field::Activity { left } else { row },
            NodeKind::Box,
            LayoutStyle::row()
                .min_h(26.)
                .gap(3.)
                .pad_xy(6., 2.)
                .align(Align::Centre, Align::Centre),
            Visual::NONE,
        );
        buttons.push((button, value));
        let tone = SECONDARY;
        w.bound_label(
            button,
            LayoutStyle::default(),
            look::text(look::SMALL, tone),
            move |w| {
                let max = if field == Field::Plan { 48 } else { 16 };
                concise(&w.read(value), max).into()
            },
        );
        if matches!(
            field,
            Field::Directory | Field::Branch | Field::Model | Field::Effort
        ) {
            picker_marker(w, button);
        }
        let (panel, pick) = (p.clone(), pick.clone());
        look::make_button(w, button, Some(name.into()), move |w| {
            open(&panel, w, button, field, name, &pick, clock);
        });
        look::hover_visual(
            w,
            button,
            Visual::NONE,
            Visual {
                fill: HOVER,
                radius: look::RADIUS,
                ..Visual::NONE
            },
        );
        let panel = p.clone();
        w.effect(move |w| {
            let current = w.read(value);
            if field == Field::Plan && !current.is_empty() {
                let id = w.after(60_000_000_000, move |w| w.set(clock, quota::now()));
                w.on_cleanup(move |w| w.cancel_timer(id));
                w.get(clock);
            }
            let hint = if field == Field::Plan {
                "Remaining / even pace"
            } else {
                name
            };
            let access = if field == Field::Directory {
                let data = panel.data.borrow();
                data.as_ref()
                    .and_then(|s| conversation::project_access(&s.visible))
                    .map(|(_, tip)| tip)
            } else {
                None
            };
            w.rows.handlers.entry(button).or_default().tooltip =
                Some(format!("{} · {current}", access.as_deref().unwrap_or(hint)).into());
            w.semantics(
                button,
                Semantics {
                    role: Role::Button,
                    name: Some(name.into()),
                    value: Some(current.into()),
                    ..Default::default()
                },
            );
        });
    }
    for (button, value) in buttons.into_iter().rev() {
        parts::only_when(w, button, move |w| !w.read(value).is_empty());
    }
    (source, row)
}

fn open(
    p: &Rc<Panel>,
    w: &mut World,
    anchor: NodeIdx,
    field: Field,
    name: &'static str,
    pick: &details::FolderPick,
    clock: Signal<u64>,
) {
    let thread = p.thread.borrow().clone();
    if field == Field::Model
        && let Some(data) = p.data.borrow().clone()
        && !data.visible["agent"].is_object()
        && !active(&data.visible).is_empty()
    {
        let (current, base) = native(&data.visible, w.get(p.accounts).as_ref());
        let accounts = p.settings.accounts;
        let panel = p.clone();
        parts::model_menu(
            p,
            w,
            anchor,
            Rc::new(move |w| {
                model_choices(
                    &model_offers(&w.get(accounts)["accounts"]),
                    &current.account,
                    &current.model,
                )
            }),
            Rc::new(move |w, item| {
                let offers = model_offers(&w.get(accounts)["accounts"]);
                if let Some((account, model)) = item.key.split_once('\n')
                    && let Some(offer) = offers
                        .iter()
                        .find(|o| o.account == account && o.model == model)
                    && *panel.thread.borrow() == thread
                    && panel
                        .data
                        .borrow()
                        .as_ref()
                        .is_some_and(|s| active(&s.visible) == text(&base, "fiote"))
                {
                    details::choose_model(&panel, w, &thread, base.clone(), offer);
                }
            }),
        );
        return;
    }
    let (panel, pick) = (p.clone(), pick.clone());
    let size = match field {
        Field::Directory => [420., 380.],
        Field::Plan => [340., 388.],
        Field::Speed => [360., 310.],
        Field::Activity => [300., 210.],
        _ => [320., 286.],
    };
    popover(
        w,
        anchor,
        name,
        size,
        move |w, root, close| {
            let (viewport, col) = scroll_page(w, root);
            title(w, col, name);
            let (p, pick, thread, close) =
                (panel.clone(), pick.clone(), thread.clone(), close.clone());
            w.effect(move |w| {
                w.get(p.redraw);
                let Some(data) = p.data.borrow().clone() else {
                    return;
                };
                if *p.thread.borrow() != thread {
                    return;
                }
                let now = if field == Field::Plan {
                    w.get(clock);
                    quota::now()
                } else {
                    0
                };
                w.untrack(|w| {
                    let s = &data.visible;
                    match field {
                        Field::Directory if !text(s, "record").is_empty() => {
                            details::folders(&p, w, col, s, &pick)
                        }
                        Field::Directory => {
                            caption(w, col, "Choose a Fiote in Participants first.")
                        }
                        Field::Model | Field::Effort => {
                            choices(&p, w, col, s, field, &thread, &close)
                        }
                        Field::Branch => branches(&p, w, col, s, &thread, &close),
                        Field::Activity => {
                            caption(w, col, state(s, &thread));
                            usage::doing(w, col, s, &thread);
                            for person in array(&s["participants"])
                                .iter()
                                .filter(|v| v["kind"] == "fiote")
                            {
                                caption(
                                    w,
                                    col,
                                    &format!(
                                        "{} · {}",
                                        text(person, "name"),
                                        text(person, "activity")
                                    ),
                                );
                            }
                            if state(s, &thread) == "Working" {
                                let (q, id, c) = (p.clone(), thread.clone(), close.clone());
                                option_button(w, col, "Stop reply", move |w| {
                                    c(w);
                                    q.call(w, "Stop", json!({"thread":id}));
                                });
                            }
                            let (q, c) = (p.clone(), close.clone());
                            option_button(w, col, "Thread details", move |w| {
                                c(w);
                                q.open_page(w, Page::Details);
                            });
                            if !active(s).is_empty() {
                                let (q, c, id) = (p.clone(), close.clone(), active(s).to_owned());
                                option_button(w, col, "Canvas and tool settings", move |w| {
                                    c(w);
                                    settings::open_fiote(&q, w, &id);
                                });
                            }
                        }
                        Field::Speed => {
                            caption(
                                w,
                                col,
                                "≈ marks a speed estimate from streamed text. \
                            When available, completed speed uses reported output minus reasoning \
                            tokens, from first to last text.",
                            );
                            usage::reports(w, col, s);
                        }
                        Field::Plan => {
                            quota::show(w, col, &s["plan_usage"], now);
                            history(&p, w, col);
                        }
                    }
                });
            });
            viewport
        },
        None,
    );
}

fn choices(
    p: &Rc<Panel>,
    w: &mut World,
    col: NodeIdx,
    s: &Value,
    field: Field,
    thread: &str,
    close: &Rc<dyn Fn(&mut World)>,
) {
    let body = operator_group(w, col);
    if s["agent"].is_object() {
        if let Some(option) = option(s, field).filter(|_| s["agent_session"]["connected"] == true) {
            for (label, value) in agent::choices(option) {
                let (q, id, c, key) = (
                    p.clone(),
                    thread.to_owned(),
                    close.clone(),
                    option["id"].clone(),
                );
                let record = active(s).to_owned();
                option_button(w, body, &label, move |w| {
                    c(w);
                    q.call(
                        w,
                        "SessionSetOption",
                        json!({"thread":id,"record":record,"option":key,"value":value}),
                    );
                });
            }
        } else {
            caption(w, body, "The agent has not offered this setting.");
            p.send_button(
                w,
                body,
                "Load conversation choices · no tokens",
                "SessionOptions",
                json!({"thread":thread,"record":active(s)}),
            );
        }
        return;
    }
    let accounts = w.get(p.accounts);
    let (selected, base) = native(s, &accounts);
    let offered = model_offers(&accounts);
    let Some(model) = selected.index(&offered).map(|index| &offered[index]) else {
        caption(w, body, "Choose a model with reasoning controls.");
        return;
    };
    caption(w, body, &model.title());
    if model.levels.is_empty() {
        caption(w, body, "This model does not offer reasoning levels.");
    } else {
        for level in std::iter::once(None).chain(model.levels.iter().map(Some)) {
            let (q, id, c, mut choice) =
                (p.clone(), thread.to_owned(), close.clone(), base.clone());
            choice["reasoning"] = json!(level);
            plain(
                w,
                body,
                level.map_or("Automatic", String::as_str),
                move |w| {
                    c(w);
                    q.call(w, "ThreadChoose", json!({"thread":id,"choice":choice}));
                },
            );
        }
    }
    if model.fast {
        let (q, id, c) = (p.clone(), thread.to_owned(), close.clone());
        let mut choice = base;
        choice["fast"] = (!selected.fast).into();
        plain(
            w,
            body,
            if selected.fast {
                "Use standard speed"
            } else {
                "Use fast replies"
            },
            move |w| {
                c(w);
                q.call(w, "ThreadChoose", json!({"thread":id,"choice":choice}));
            },
        );
    }
}

fn branches(
    p: &Rc<Panel>,
    w: &mut World,
    col: NodeIdx,
    s: &Value,
    thread: &str,
    close: &Rc<dyn Fn(&mut World)>,
) {
    let request = Branches {
        fiote: active(s).into(),
        thread: thread.into(),
        directory: directory(s).into(),
        current: text(s, "branch").into(),
        switch: None,
    };
    let body = operator_group(w, col);
    caption(
        w,
        body,
        &format!("{} · {}", request.current, request.directory),
    );
    let copy = request.current.clone();
    option_button(w, body, "Copy branch name", move |w| w.copy_text(&copy));
    let listing = w.run(
        Some(p.item),
        None,
        &format!("{BRANCHES}{}", serde_json::to_string(&request).unwrap()),
    );
    let panel = p.clone();
    let close = close.clone();
    w.effect(move |w| match w.run_state(listing) {
        Some(RunState::Done(Some(reply))) => {
            if let Some(names) = reply.get::<Vec<String>>() {
                for name in names.iter().filter(|name| **name != request.current) {
                    let mut switch = request.clone();
                    switch.switch = Some(name.clone());
                    let (p, c) = (panel.clone(), close.clone());
                    parts::confirm(w, body, &format!("Switch to {name}"), move |w| {
                        c(w);
                        let id = w.run(
                            Some(p.item),
                            None,
                            &format!("{BRANCHES}{}", serde_json::to_string(&switch).unwrap()),
                        );
                        let q = p.clone();
                        w.on_run_end(id, move |w, result| {
                            w.forget_run(id);
                            if !w.rt.signal_alive(q.status.id) {
                                return;
                            }
                            if let RunState::Failed(e) = result {
                                w.set(q.status, e.clone());
                            } else {
                                q.inspect(w);
                            }
                        });
                    });
                }
            }
        }
        Some(RunState::Failed(e)) => caption(w, body, &e),
        _ => caption(w, body, "Reading branches…"),
    });
    w.on_cleanup(move |w| w.forget_run(listing));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_fields_follow_castle_preferences_and_only_show_available_reports() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = test_stage(
            [540., 740.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "a", "");
                let col = look::stack(w, root);
                mount(&panel, w, col);
                customize(&panel, w, col);
                assert!(mounted.set(panel).is_ok());
            }),
        );
        let panel = host.get().unwrap();
        let visible = json!({
            "record":"design","project":{"directory":"/home/user/notes"},
            "settings":{"model":"atlas","reasoning":"high"},
            "running":["a"],"branch":"main",
            "usage":[{"scope":"request","output_tokens":20,
                      "timing":{"first_text_ms":5,"last_text_ms":1005}}]
        });
        panel.data.replace(Some(Arc::new(Status {
            visible,
            tokens: Default::default(),
        })));
        stage.w().notify(panel.redraw.id);
        stage.pump();
        let positions = FIELDS[..6]
            .iter()
            .map(|(_, _, name)| {
                let node = stage.find(Role::Button, name).unwrap();
                let [x, y, ..] = stage.node_rect(node).unwrap();
                (y, x)
            })
            .collect::<Vec<_>>();
        assert!(positions.is_sorted(), "{positions:?}");
        for (name, value) in [
            ("Thread model", "atlas"),
            ("Working directory", "notes"),
            ("Git branch", "main"),
            ("Thread activity", "Working"),
            ("Tokens per second", "20.0 t/s"),
            ("Reasoning effort", "high"),
        ] {
            let button = stage.find(Role::Button, name).unwrap();
            assert!(
                stage.w().rows.handlers[&button]
                    .tooltip
                    .as_deref()
                    .unwrap()
                    .ends_with(value)
            );
        }
        assert!(stage.find(Role::Button, "Plan usage").is_none());
        stage.click(Role::CheckBox, "Tokens per second").unwrap();
        assert_eq!(stage.w().peek(panel.defaults).unwrap()["show_tps"], false);
        assert!(stage.find(Role::Button, "Tokens per second").is_none());
        stage.click(Role::CheckBox, "Tokens per second").unwrap();
        assert!(stage.find(Role::Button, "Tokens per second").is_some());
        stage.w().set(
            panel.replies,
            Rc::new(vec![("msg".into(), "draft".into(), Some(13))]),
        );
        stage.pump();
        let speed = stage.find(Role::Button, "Tokens per second").unwrap();
        assert!(
            stage.w().rows.handlers[&speed]
                .tooltip
                .as_deref()
                .unwrap()
                .ends_with("≈13 t/s")
        );
    }

    #[test]
    fn switching_inspection_hides_stale_controls_and_does_not_edit_participants() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = test_stage(
            [430., 440.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "a", "thread", "");
                mount(&p, w, root);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        let snapshot = |id: &str, recipients: Value| {
            Arc::new(Status {
                visible: json!({"record":id,"fiotes":[{"record":"a","title":"One"},{"record":"b","title":"Two"}],
                "participants":[{"id":"person","kind":"person","name":"Ana"}],
                "settings":{"model":format!("model-{id}")},"recipients":recipients}),
                tokens: Default::default(),
            })
        };
        let to = json!([{"id":"person"},{"id":"a"},{"id":"b","mode":"mentioned"}]);
        p.accept(stage.w(), snapshot("a", to.clone()));
        stage.pump();
        assert!(stage.find(Role::Button, "Fiote settings").is_some());
        assert!(stage.find(Role::Button, "Thread model").is_some());
        stage.w().set(p.inspected_fiote, "b".into());
        stage.pump();
        assert!(stage.find(Role::Button, "Thread model").is_none());
        p.accept(stage.w(), snapshot("b", to.clone()));
        stage.pump();
        let button = stage.find(Role::Button, "Thread model").unwrap();
        assert!(
            stage.w().rows.handlers[&button]
                .tooltip
                .as_deref()
                .unwrap()
                .ends_with("model-b")
        );
        assert_eq!(p.data.borrow().as_ref().unwrap().visible["recipients"], to);
        p.accept(stage.w(), snapshot("", json!([{"id":"person"}])));
        stage.pump();
        assert_eq!(stage.w().peek(p.inspected_fiote).as_deref(), Some(""));
        assert!(stage.find(Role::Button, "Fiote settings").is_none());
        assert!(stage.find(Role::Button, "Thread model").is_none());
        assert!(stage.find(Role::Button, "Thread activity").is_some());
    }

    #[test]
    fn status_configuration_is_exclusive_to_thread_settings() {
        let stage = test_stage(
            [540., 740.],
            Rc::new(|w, item, root| {
                let panel = Panel::new(w, item, "design", "a", "");
                mount(&panel, w, root);
            }),
        );
        assert!(stage.find(Role::Button, "Customize status bar").is_none());
    }

    #[test]
    fn tps_excludes_reasoning_and_requires_a_measured_interval() {
        let mut report = json!({"output_tokens":120,"reasoning_tokens":20,"timing":{"first_text_ms":10,"last_text_ms":2010}});
        assert_eq!(speed(&report), Some(50.));
        report["timing"]["last_text_ms"] = json!(10);
        assert_eq!(speed(&report), None);
    }

    #[test]
    fn thread_choices_take_precedence_and_preserve_chat_only() {
        let s = json!({"record":"a","settings":{"model":"original","reasoning":"low"},"thread_choices":[
            {"fiote":"a","account":"work","model":"other","reasoning":"high","chat_only":true}
        ]});
        let (current, base) = native(&s, &Value::Null);
        assert_eq!(current.model, "other");
        assert_eq!(current.reasoning.as_deref(), Some("high"));
        assert_eq!(base["chat_only"], true);
    }
}
