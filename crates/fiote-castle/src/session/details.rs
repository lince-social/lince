use super::*;
use lince_content::{
    style::Align,
    vocab::{FileMode, FileScope},
    world::ShellEvent,
};

const SHOWN: [&str; 17] = [
    "record",
    "agent",
    "agent_session",
    "session",
    "tasks",
    "running",
    "agent_activity",
    "usage",
    "tool_connections",
    "thread_choices",
    "participants",
    "fiotes",
    "settings",
    "recipients",
    "working_directory",
    "project_scope",
    "project",
];

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let (_, page) = scroll_page(w, body);
    w.set_layout(page, look::column_layout().gap(12.));
    let panel = p.clone();
    let back = settings::parts::buttons(w, page);
    plain(w, back, "← Conversation", move |w| {
        panel.open_page(w, Page::Conversation)
    });
    title(w, page, "Thread details");
    let thread = p.thread.borrow().clone();
    if thread.is_empty() {
        caption(w, page, "No thread is open.");
        return;
    }
    p.ask_accounts(w);
    new_thread::dashboards(p, w, None);
    let panel = p.clone();
    let id = thread.clone();
    let shown = w.memo(move |w| {
        w.get(panel.redraw);
        let dashboards = w.get(panel.dashboards);
        let data = panel.data.borrow().clone()?;
        let mut visible = serde_json::Map::new();
        for key in SHOWN {
            visible.insert(key.into(), data.visible[key].clone());
        }
        if let Some(d) = dashboards.filter(|d| d.visible["fiotes"].is_array()) {
            visible.insert("fiotes".into(), d.visible["fiotes"].clone());
        }
        Some(Arc::new(Status {
            visible: Value::Object(visible),
            tokens: data
                .tokens
                .get(&id)
                .map(|t| BTreeMap::from([(id.clone(), t.clone())]))
                .unwrap_or_default(),
        }))
    });
    let content = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(28., 18.)
            .align(Align::Start, Align::Start),
        Visual::NONE,
    );
    let note = p.status;
    look::status(w, page, "Fiote conversation status", move |w| w.get(note));
    let pick: FolderPick = Rc::default();
    folder_granted(p, w, &pick);
    let left = column(w, content);
    let right = column(w, content);
    let part = section(w, left, "Who answers");
    let controls = look::column(w, part, 0.);
    let accounts = p.accounts;
    let speaker_rows = w.memo(move |w| {
        let status = w.read(shown)?;
        let v = &status.visible;
        let accounts = w.get(accounts);
        let rows = speakers(v, &accounts);
        Some((rows, accounts, automatic(v)))
    });
    let panel = p.clone();
    let id = thread.clone();
    w.effect(move |w| {
        let Some((rows, accounts, automatic)) = w.read(speaker_rows) else {
            return;
        };
        w.untrack(|w| {
            if rows.is_empty() {
                caption(
                    w,
                    controls,
                    if automatic {
                        "Lince picks who answers."
                    } else {
                        "No Fiote answers in this thread. Choose one in To."
                    },
                );
            } else {
                choices(&panel, w, controls, &accounts, &id, rows);
            }
        });
    });
    let panel = p.clone();
    w.effect(move |w| {
        let Some(s) = w.read(shown) else {
            return;
        };
        w.untrack(|w| {
            let v = &s.visible;
            let has_record = !text(v, "record").is_empty();
            usage::doing(w, part, v, &thread);
            if has_record {
                if !v["agent"].is_null() {
                    agent::session(&panel, w, part, v);
                }
                let part = section(w, right, "Folders");
                folders(&panel, w, part, v, &pick);
                let part = section(w, left, "Instructions");
                usage::instructions(&panel, w, part, s.clone(), &thread);
            }
            let part = section(w, right, "Use");
            usage::reports(w, part, v);
            if !has_record {
                return;
            }
            let part = section(w, right, "Outside access");
            outside(&panel, w, part, &s, &thread);
        });
    });
}

fn column(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let col = look::form_column(w, parent, 352.);
    let item = w.rows.item[parent as usize];
    w.effect(move |w| {
        let width = (w.item_size(item)[0] - 64.).clamp(0., 352.);
        w.set_layout(col, look::column_layout().min_w(width).gap(20.));
    });
    col
}

fn section(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let part = look::column(w, parent, 8.);
    let heading = look::row(w, part, 6.);
    look::label(w, heading, look::SUBTITLE, look::INK, name);
    let hint = match name {
        "Who answers" => {
            "Model and thinking choices here apply only to this thread. Chat only disables tools."
        }
        "Instructions" => {
            "These instructions were saved with this thread. Select a source to edit its Fiote."
        }
        "Folders" => {
            "A project folder overrides the Fiote folder for this thread. Commands run offline unless you grant an exception."
        }
        "Outside access" => {
            "A connected app can use this thread’s enabled tools, including approved folder and canvas access. Only share a token with a trusted app."
        }
        _ => "Token counts and costs are reported by the provider when available.",
    };
    let info = w.node(
        heading,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(22., 22.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    lince_controls::icon::glyph(w, info, lince_controls::icon::Icon::Info, 14., SECONDARY);
    look::tip(w, info, hint, true);
    w.node(
        heading,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fixed(1.)),
        Visual {
            fill: look::DIVIDER,
            ..Visual::NONE
        },
    );
    part
}

fn setting(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(8., 4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let label = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fixed(86.)),
        Visual::NONE,
    );
    look::paragraph(w, label, look::SMALL, SECONDARY, name);
    look::form_column(w, row, 132.)
}

fn automatic(s: &Value) -> bool {
    array(&s["recipients"])
        .iter()
        .any(|r| r["id"] == "automatic")
}

fn answering(s: &Value) -> Vec<(String, String)> {
    let record = text(s, "record");
    let routed = !record.is_empty() || automatic(s);
    let known = |id: &str| -> Option<String> {
        array(&s["fiotes"])
            .iter()
            .find(|f| text(f, "record") == id)
            .map(|f| text(f, "title").to_owned())
    };
    let mut found: Vec<(String, Option<String>)> = Vec::new();
    for v in array(&s["participants"]) {
        if text(v, "kind") == "fiote"
            && (routed || (v["activity"] == "failed" && v["failure"]["repair"] == "choose-model"))
        {
            found.push((text(v, "id").to_owned(), Some(text(v, "name").to_owned())));
        }
    }
    for r in array(&s["recipients"]) {
        let id = text(r, "id");
        if let Some(name) = known(id) {
            found.push((id.to_owned(), Some(name)));
        }
    }
    if routed {
        for c in array(&s["thread_choices"]) {
            let id = text(c, "fiote");
            found.push((id.to_owned(), known(id)));
        }
    }
    if found.is_empty() {
        found.push((record.to_owned(), known(record)));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (id, name) in found {
        if !id.is_empty() && !out.iter().any(|(x, _)| *x == id) {
            let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
            out.push((id, name));
        }
    }
    out
}

#[test]
fn reset_button_survives_a_late_dashboard_but_tracks_real_choice_changes() {
    let host = Rc::new(std::cell::OnceCell::new());
    let mounted = host.clone();
    let status = |choice: Value| {
        Arc::new(Status {
            visible: json!({
                "fiotes":[{"record":"design","title":"Design"}],
                "recipients":[{"id":"design"}],
                "thread_choices":[choice]
            }),
            tokens: BTreeMap::new(),
        })
    };
    let mut stage = test_stage(
        [720., 540.],
        Rc::new(move |w, item, root| {
            let p = Panel::new(w, item, "design", "thread", "");
            p.data.replace(Some(status(json!({
                "fiote":"design","account":"work","model":"fast","chat_only":true
            }))));
            w.set(
                p.accounts,
                Rc::new(json!([{
                    "id":"work","route":"model","used_by":["design"],"models":[{"id":"fast"}]
                }])),
            );
            show(&p, w, root);
            assert!(mounted.set(p).is_ok());
        }),
    );
    let p = host.get().unwrap();
    let button = "Use Fiote's settings again";
    let reset = stage.find(Role::Button, button).unwrap();
    let [x, y, width, height] = stage.node_rect(reset).unwrap();
    let point = [x + width / 2., y + height / 2.];
    let before = stage.hit(point).unwrap();
    let dashboard = Arc::new(Status {
        visible: json!({"fiotes":[{"record":"design","title":"Design",
            "dashboard":{"ready":true,"enabled":true,"model":"careful"}}]}),
        tokens: BTreeMap::new(),
    });
    stage.w().set(p.dashboards, Some(dashboard));
    stage.pump();
    let after = stage.hit(point).unwrap();
    assert_eq!((before.1, before.2), (after.1, after.2));
    stage.click(Role::Button, button).unwrap();
    p.data
        .replace(Some(status(json!({"fiote":"design","chat_only":true}))));
    stage.w().notify(p.redraw.id);
    stage.pump();
    assert!(stage.find(Role::Button, button).is_none());
}

#[test]
fn automatic_repairs_the_actual_speaker_without_assigning_a_thread_owner() {
    let mut status = json!({
        "record": "",
        "recipients": [{"id":"automatic","mode":"always"}],
        "fiotes": [{"record":"other","title":"Other"},{"record":"a","title":"Design"}],
        "participants": [{"kind":"person","id":"person"}, {"kind":"fiote","id":"a",
            "name":"Design","activity":"failed","failure":{"repair":"choose-model"}}]
    });
    let design = vec![("a".into(), "Design".into())];
    assert_eq!(answering(&status), design);
    status["thread_choices"] = json!([{"fiote":"a","model":"replacement"}]);
    assert_eq!(answering(&status), design);
    status["recipients"] = json!([]);
    assert_eq!(answering(&status), design);
    status["participants"][1]["activity"] = json!("rest");
    assert!(answering(&status).is_empty());
    status["recipients"] = json!([{"id":"automatic"}]);
    status["participants"] = json!([]);
    assert_eq!(answering(&status), design);
    status["thread_choices"] = json!([]);
    assert!(answering(&status).is_empty());
}

pub(super) type FolderPick = Rc<RefCell<Option<(String, Option<String>)>>>;

fn choose_folder(
    p: &Rc<Panel>,
    w: &mut World,
    pick: &FolderPick,
    record: &str,
    thread: Option<String>,
) {
    if pick.borrow().is_some()
        || p.directory_pick.borrow().is_some()
        || p.entry.pick.get().is_some()
    {
        w.set(p.status, "Finish choosing the other file first.".into());
        return;
    }
    pick.replace(Some((record.to_owned(), thread)));
    w.pick_file(p.item, FileMode::Read, FileScope::Folder, false);
}

pub(super) fn folder_granted(p: &Rc<Panel>, w: &mut World, pick: &FolderPick) {
    let (panel, pick) = (p.clone(), pick.clone());
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted { item, grants } if *item == panel.item => {
            let Some((record, thread)) = pick.borrow_mut().take() else {
                return;
            };
            let Some(g) = grants.first() else {
                return;
            };
            let name = g.name.replace(['\r', '\n', '[', ']'], " ");
            let chosen = format!("{name} [{}]", g.source);
            if let Some(thread) = thread {
                panel.call(
                    w,
                    "ThreadProject",
                    json!({"record":record,"thread":thread,"directory":chosen,"access":"commands"}),
                );
                return;
            }
            panel.quiet(
                w,
                "WorkingDirectory",
                json!({"record":record,"directory":chosen}),
                |p, w, reply| {
                    if reply.is_some() {
                        w.notify(p.redraw.id);
                    }
                },
            );
        }
        ShellEvent::FileRefused { item, reason }
            if *item == panel.item && pick.borrow_mut().take().is_some() =>
        {
            w.set(panel.status, reason.to_string().into());
        }
        _ => (),
    }));
}

#[test]
fn choosing_a_project_grants_commands_to_the_selected_thread() {
    use lince_content::{bus::Request, vocab::FileGrant};

    let mut stage = test_stage(
        [760., 540.],
        Rc::new(|w, item, root| {
            w.set_file_picker(Rc::new(|_, ask| {
                assert_eq!(ask.scope, FileScope::Folder);
                Some(2)
            }));
            let p = Panel::new(w, item, "dev", "thread", "");
            let pick = FolderPick::default();
            folder_granted(&p, w, &pick);
            folders(&p, w, root, &json!({"record":"dev"}), &pick);
        }),
    );
    stage.click(Role::Button, "Choose project folder").unwrap();
    let w = stage.w();
    w.shell_event(&ShellEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: "file:0123456789abcdef0123456789abcdef".into(),
            name: "repo".into(),
            mode: FileMode::Read,
            scope: FileScope::Folder,
        }],
    });
    let Some(Request::Run { spec, .. }) = w.store.out.last() else {
        panic!("Expected a thread project request");
    };
    let request: Value = serde_json::from_str(spec.strip_prefix(PREFIX).unwrap()).unwrap();
    assert_eq!(
        request["ThreadProject"],
        json!({"record":"dev","thread":"thread","access":"commands",
            "directory":"repo [file:0123456789abcdef0123456789abcdef]"})
    );
}

#[test]
fn folder_permissions_require_distinct_confirmation_for_each_exception() {
    use lince_content::bus::Request;
    for (label, scope) in [
        ("Read sibling folders", "bypass"),
        ("Unrestricted access", "unrestricted"),
    ] {
        let mut stage = test_stage(
            [800., 700.],
            Rc::new(|w, item, root| {
                let panel = Panel::new(w, item, "dev", "thread", "");
                settings::folder_permissions(
                    &panel,
                    w,
                    root,
                    "dev",
                    Some("thread"),
                    "/home/dev/repo",
                    "folder",
                    false,
                );
            }),
        );
        stage.click(Role::Button, label).unwrap();
        assert!(
            !stage
                .w()
                .store
                .out
                .iter()
                .any(|r| matches!(r, Request::Run {spec,..} if spec.contains("ProjectAccess")))
        );
        stage
            .click(Role::Button, &format!("Confirm {label}"))
            .unwrap();
        let Some(Request::Run { spec, .. }) = stage.w().store.out.last() else {
            panic!("Expected a permission request")
        };
        let request: Value = serde_json::from_str(spec.strip_prefix(PREFIX).unwrap()).unwrap();
        assert_eq!(
            request["ProjectAccess"],
            json!({"record":"dev","thread":"thread","directory":"/home/dev/repo","scope":scope,"confirmed":true})
        );
    }
}

fn project_policy(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    record: &str,
    thread: &str,
    project: &Value,
) {
    let goals = [
        ("requested", "Follow my request"),
        ("investigate", "Investigate · read project files only"),
        ("implement", "Implement and review the changes"),
        ("verify", "Implement, check and repair"),
        ("complete", "Complete through authorized delivery"),
    ];
    let limits = [
        ("standard", "Standard · 128 requests · 1,000,000 tokens"),
        ("focused", "Focused · 48 requests · 250,000 tokens"),
        ("short", "Short · 12 requests · 50,000 tokens"),
    ];
    let policy = &project["policy"];
    let goal = goals
        .iter()
        .position(|(value, _)| *value == text(policy, "goal"))
        .unwrap_or_default();
    let limit = limits
        .iter()
        .position(|(value, _)| *value == text(policy, "budget"))
        .unwrap_or_default();
    let (record, thread, panel) = (record.to_owned(), thread.to_owned(), p.clone());
    settings::parts::closed(w, parent, "Coding preferences", move |w, parent| {
        let body = operator_group(w, parent);
        let target = w.signal(goal);
        let budget = w.signal(limit);
        let goal_row = setting(w, body, "Goal");
        lince_controls::select(
            w,
            goal_row,
            "Coding goal",
            goals.iter().map(|v| Arc::from(v.1)).collect(),
            target,
        );
        let budget_row = setting(w, body, "Budget");
        lince_controls::select(
            w,
            budget_row,
            "Reply budget",
            limits.iter().map(|v| Arc::from(v.1)).collect(),
            budget,
        );
        look::tip(
            w,
            budget_row,
            "Usage may be delayed. Summaries count toward the limit. This budget does not guarantee a price.",
            true,
        );
        let (id, fiote) = (thread.clone(), record.clone());
        panel.operator_button(w, body, "Save coding preferences", move |p, w| {
            let (Some(a), Some(b)) = (w.peek(target), w.peek(budget)) else {
                return;
            };
            p.call(
                w,
                "ThreadProject",
                json!({
                    "thread":id,"record":fiote,"directory":"","access":"policy",
                    "policy":{"goal":goals[a].0,"budget":limits[b].0}
                }),
            );
        });
    });
}

fn permissions(
    p: &Rc<Panel>,
    w: &mut World,
    part: NodeIdx,
    record: &str,
    thread: Option<&str>,
    directory: &str,
    scope: &str,
) {
    if matches!(scope, "bypass" | "unrestricted") {
        settings::folder_permissions(p, w, part, record, thread, directory, scope, false);
        return;
    }
    let panel = p.clone();
    let thread = thread.map(str::to_owned);
    let (id, directory, scope) = (record.to_owned(), directory.to_owned(), scope.to_owned());
    settings::parts::closed_row(w, part, "Folder permissions", move |w, body| {
        settings::folder_permissions(
            &panel,
            w,
            body,
            &id,
            thread.as_deref(),
            &directory,
            &scope,
            false,
        );
    });
}

pub(super) fn folders(p: &Rc<Panel>, w: &mut World, part: NodeIdx, s: &Value, pick: &FolderPick) {
    if s["agent"].is_null() {
        let record = text(s, "record").to_owned();
        let thread = p.thread.borrow().clone();
        let project = &s["project"];
        let current = text(project, "access");
        let access = match current {
            "read" => "Read files",
            "edit" => "Read and edit files",
            "commands" => "Read, edit and run commands",
            _ => "Use Fiote folder",
        };
        let path = text(project, "directory");
        if array(&s["thread_choices"])
            .iter()
            .any(|c| text(c, "fiote") == record && c["chat_only"] == true)
        {
            caption(w, part, "Chat only is on. Folder tools are disabled.");
        } else if !path.is_empty() {
            settings::parts::folder_path(
                w,
                part,
                &format!("This thread · {path} · {access}"),
                look::text(look::SMALL, look::MUTED),
            );
        }
        look::paragraph(
            w,
            part,
            look::BODY,
            look::WARNING,
            "Choosing a folder allows edits and offline commands.",
        );
        let project_controls = setting(w, part, "This thread");
        let row = look::wrap_row(w, project_controls);
        let (fiote, id, selected) = (record.clone(), thread.clone(), pick.clone());
        p.operator_button(w, row, "Choose project folder", move |p, w| {
            choose_folder(p, w, &selected, &fiote, Some(id.clone()));
        });
        if !path.is_empty() {
            for (level, label) in [
                ("read", "Read files"),
                ("edit", "Edit files"),
                ("commands", "Allow commands"),
                ("inherit", "Use Fiote folder"),
            ] {
                if level == current {
                    continue;
                }
                let (record, thread) = (record.clone(), thread.clone());
                p.operator_button(w, row, label, move |p, w| {
                    p.call(
                        w,
                        "ThreadProject",
                        json!({"record":record,"thread":thread,"directory":"","access":level}),
                    );
                });
            }

            if current == "commands" && text(&project["policy"], "goal") != "investigate" {
                permissions(
                    p,
                    w,
                    part,
                    &record,
                    Some(&thread),
                    path,
                    text(s, "project_scope"),
                );
            }
            project_policy(p, w, part, &record, &thread, project);
        }
    }
    let part = setting(w, part, "Fiote folder");
    let wd = &s["working_directory"];
    let effective = text(wd, "effective");
    if effective.is_empty() {
        words(
            w,
            part,
            LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
            look::text(look::BODY, look::INK),
            "No working folder",
        );
    } else {
        settings::parts::folder_path(
            w,
            part,
            &settings::folder_label(s),
            look::text(look::BODY, look::INK),
        );
    }
    let record = text(s, "record").to_owned();
    if !record.is_empty() {
        let row = if text(wd, "error").is_empty() {
            settings::parts::last_buttons(w, part)
        } else {
            settings::parts::buttons(w, part)
        };
        let (fiote, pick) = (record.clone(), pick.clone());
        p.operator_button(w, row, "Browse", move |p, w| {
            choose_folder(p, w, &pick, &fiote, None);
        });
        if !effective.is_empty() && text(&s["project"], "directory").is_empty() {
            permissions(p, w, part, &record, None, effective, text(wd, "scope"));
        }
        if !text(wd, "configured").is_empty() {
            p.operator_button(w, row, "Remove", move |p, w| {
                p.quiet(
                    w,
                    "WorkingDirectory",
                    json!({"record":record,"directory":""}),
                    |p, w, reply| {
                        if reply.is_some() {
                            w.notify(p.redraw.id);
                        }
                    },
                );
            });
        }
    }
    caption(w, part, text(wd, "error"));
    agent::folders(p, w, part, s);
}

#[derive(Clone, PartialEq)]
struct Speaker {
    fiote: String,
    name: String,
    stored: Value,
    selected: ThreadModel,
    lacks: Option<Lacks>,
}

fn speakers(s: &Value, accounts: &Value) -> Vec<Speaker> {
    let no_account = accounts.as_array().is_some_and(Vec::is_empty);
    answering(s)
        .into_iter()
        .map(|(fiote, name)| {
            let stored = array(&s["thread_choices"])
                .iter()
                .find(|c| text(c, "fiote") == fiote)
                .cloned()
                .unwrap_or_else(|| json!({"fiote":fiote}));
            Speaker {
                selected: ThreadModel::resolve(accounts, array(&s["fiotes"]), &fiote, &stored),
                lacks: Lacks::of(s, &fiote, no_account),
                fiote,
                name,
                stored,
            }
        })
        .collect()
}

pub(super) fn choose_model(
    q: &Rc<Panel>,
    w: &mut World,
    thread_id: &str,
    base: Value,
    offer: &ModelOffer,
) {
    let mut choice = base;
    choice["account"] = offer.account.clone().into();
    choice["model"] = offer.model.clone().into();
    if !offer.fast {
        choice["fast"] = false.into();
    }
    let keep = choice["reasoning"]
        .as_str()
        .is_some_and(|r| offer.levels.iter().any(|l| l == r));
    if !keep && !choice["reasoning"].is_null() {
        choice["reasoning"] = Value::Null;
        w.set(q.status, "Thinking is now Automatic".into());
    }
    q.call(
        w,
        "ThreadChoose",
        json!({"thread":thread_id,"choice":choice}),
    );
}

fn choices(
    p: &Rc<Panel>,
    w: &mut World,
    part: NodeIdx,
    accounts: &Value,
    thread: &str,
    rows: Vec<Speaker>,
) {
    let body = operator_group(w, part);
    for Speaker {
        fiote,
        name,
        stored,
        selected,
        lacks,
    } in rows
    {
        let (fiote, name) = (fiote.as_str(), name.as_str());
        let chat_only = stored["chat_only"] == true;
        let can_choose_chat = chat_only || uses_model(accounts, fiote);
        let one = look::column(w, body, 8.);
        let top = w.node(
            one,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .gap(8.)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        faces::face(w, top, fiote, name, "", 0, true, 20.);
        words(
            w,
            top,
            LayoutStyle::default(),
            look::text(look::BODY, look::INK),
            name,
        );
        if let Some(reason) = &lacks {
            caption(w, one, &reason.state());
        }
        let offered = model_offers(accounts);
        let has_models =
            !offered.is_empty() || array(accounts).iter().any(|a| text(a, "route") == "model");
        let has_actions = selected.overridden || can_choose_chat || has_models;
        if let Some(lacks) = lacks {
            let row = if !has_actions {
                settings::parts::last_buttons(w, one)
            } else {
                settings::parts::buttons(w, one)
            };
            lacks.repairs(p, w, row, fiote, name, false);
        }
        if !has_actions {
            continue;
        }
        let line = w.node(
            one,
            NodeKind::Box,
            LayoutStyle::wrap()
                .w(Sizing::Fill(1.))
                .gaps(8., 4.)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        if selected.overridden {
            let (q, thread_id, fiote) = (p.clone(), thread.to_owned(), fiote.to_owned());
            plain(w, line, "Use Fiote's settings again", move |w| {
                q.call(
                    w,
                    "ThreadChoose",
                    json!({"thread":thread_id,"choice":{"fiote":fiote,"chat_only":chat_only}}),
                );
            });
        }
        if can_choose_chat {
            let (q, thread_id, base) = (p.clone(), thread.to_owned(), stored.clone());
            chat_only_button(w, line, name, chat_only, move |w| {
                let mut choice = base.clone();
                choice["chat_only"] = (!chat_only).into();
                q.call(
                    w,
                    "ThreadChoose",
                    json!({"thread":thread_id,"choice":choice}),
                );
            });
        }
        if array(accounts).iter().any(|a| {
            text(a, "id") == selected.account
                && text(a, "route") == "model"
                && array(&a["models"]).is_empty()
        }) {
            let (panel, id) = (p.clone(), fiote.to_owned());
            let button = plain(w, line, "Check provider", move |w| {
                settings::open_account_of(&panel, w, &id);
            });
            w.part_key(button, "geist-authority");
        }
        if !has_models {
            continue;
        }
        let choice = json!({
            "fiote":fiote, "account":selected.account, "model":selected.model,
            "reasoning":selected.reasoning, "fast":selected.fast, "chat_only":chat_only
        });
        let base = choice.clone();
        let current = selected.index(&offered);
        let (q, thread_id) = (p.clone(), thread.to_owned());
        let model_row = setting(w, one, "Model");
        thread_model_picker(
            p,
            w,
            model_row,
            name,
            &selected,
            &offered,
            move |w, offer| {
                choose_model(&q, w, &thread_id, base.clone(), offer);
            },
        );
        let now = current.and_then(|i| offered.get(i)).cloned();
        if let Some(offer) = now.as_ref().filter(|o| o.fast) {
            let on = choice["fast"] == true;
            let (q, thread_id, base) = (p.clone(), thread.to_owned(), choice.clone());
            let n = plain(w, line, "Fast", move |w| {
                let mut choice = base.clone();
                choice["fast"] = (!on).into();
                q.call(
                    w,
                    "ThreadChoose",
                    json!({"thread":thread_id,"choice":choice}),
                );
            });
            w.semantics(
                n,
                Semantics {
                    role: Role::Button,
                    name: Some(format!("Fast replies for {name} · {}", offer.title()).into()),
                    checked: Some(on),
                    ..Default::default()
                },
            );
        }
        let levels: Vec<String> = now.map(|o| o.levels).unwrap_or_default();
        if levels.is_empty() {
            continue;
        }
        let shown: Vec<Arc<str>> = std::iter::once(Arc::from("Automatic"))
            .chain(levels.iter().map(|l| Arc::from(l.as_str())))
            .collect();
        let at = choice["reasoning"]
            .as_str()
            .and_then(|r| levels.iter().position(|l| l == r))
            .map_or(0, |i| i + 1);
        let (q, thread_id, base) = (p.clone(), thread.to_owned(), choice.clone());
        let thinking = setting(w, one, "Thinking");
        let combo = lince_controls::dropdown(
            w,
            thinking,
            lince_controls::DropdownDef {
                name: &format!("Thinking for {name}"),
                placeholder: "Automatic",
            },
            move |_| shown.clone(),
            move |_| Some(at),
            move |w, i| {
                let mut choice = base.clone();
                choice["reasoning"] = i
                    .checked_sub(1)
                    .and_then(|i| levels.get(i))
                    .map_or(Value::Null, |l| l.clone().into());
                q.call(
                    w,
                    "ThreadChoose",
                    json!({"thread":thread_id,"choice":choice}),
                );
            },
        );
        quiet_combo(w, combo);
    }
}

pub(super) fn outside(p: &Rc<Panel>, w: &mut World, body: NodeIdx, data: &Status, thread: &str) {
    let connection = array(&data.visible["tool_connections"])
        .iter()
        .find(|c| text(c, "thread") == thread);
    let Some(connection) = connection else {
        caption(w, body, "Connected apps can use this thread’s tools.");
        let row = settings::parts::buttons(w, body);
        p.send_button(
            w,
            row,
            "Open a connection for another app",
            "OpenTools",
            p.fields(json!({"thread":thread})),
        );
        return;
    };
    caption(w, body, &format!("Open · {}", text(connection, "url")));
    let row = look::wrap_row(w, body);
    if let Some(token) = data.tokens.get(thread) {
        let token = token.clone();
        let url = text(connection, "url").to_owned();
        let secret = token.clone();
        p.operator_button(w, row, "Copy connection", move |_, w| {
            let config = json!({"type":"http","name":"lince","url":url,
                "headers":[{"name":"Authorization","value":format!("Bearer {secret}")}]});
            w.copy_text(&config.to_string());
        });
        p.operator_button(w, row, "Copy private token", move |_, w| {
            w.copy_text(&token)
        });
    }
    p.send_button(
        w,
        row,
        "Close the connection",
        "CloseTools",
        p.fields(json!({"thread":thread})),
    );
}
