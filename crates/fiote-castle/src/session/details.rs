//! Thread details (Fiote.md, Pages): who answers here with which model and thinking, the
//! instructions, what the thread used, its folders and its outside access. It changes this thread
//! only; Settings holds what every thread starts from.
use super::*;
use lince_content::{
    style::Align,
    vocab::{FileMode, FileScope},
    world::ShellEvent,
};

/// The parts of a thread's status this page shows: it draws again only when one changes.
const SHOWN: [&str; 16] = [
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
    "project",
];

/// The details page of the shown thread under `body`: five short sections (Fiote.md, Thread
/// details). A thread no Fiote answers shows who answers and its use, and none of a Fiote's.
pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let page = scroll_page(w, body);
    // The way back on its own line above the title, as on Settings' pages.
    let panel = p.clone();
    // Its words on the text column, as Settings' buttons.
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
    // Each Fiote's own model, for those this thread has no choice for.
    new_thread::dashboards(p, w);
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
        Some(Status {
            visible: Value::Object(visible),
            tokens: data
                .tokens
                .get(&id)
                .map(|t| BTreeMap::from([(id.clone(), t.clone())]))
                .unwrap_or_default(),
        })
    });
    let content = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(24.),
        Visual::NONE,
    );
    // Under the sections: an empty status line keeps no room between the title and them.
    let note = p.status;
    look::status(w, page, "Fiote conversation status", move |w| w.get(note));
    let pick: FolderPick = Rc::default();
    folder_granted(p, w, &pick);
    // A dashboard or usage update can arrive between press and release. Only
    // rebuild the model controls when the choices they display actually change.
    let part = section(w, content, "Who answers");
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
            // A model choice belongs to a speaker in the thread. Folders,
            // instructions and outside access require a specific Record.
            if has_record {
                if !v["agent"].is_null() {
                    agent::session(&panel, w, part, v);
                }
                let part = section(w, content, "Folders");
                folders(&panel, w, part, v, &pick);
                let part = section(w, content, "Instructions");
                usage::instructions(&panel, w, part, v, &thread);
            }
            let part = section(w, content, "Use");
            usage::report(w, part, v);
            if !has_record {
                return;
            }
            let part = section(w, content, "Outside access");
            outside(&panel, w, part, &s, &thread);
        });
    });
}

/// A section: its 16 px title over its rows.
fn section(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let part = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.),
        Visual::NONE,
    );
    let n = w.label(
        part,
        LayoutStyle::default(),
        look::text(look::INPUT, look::INK),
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
    part
}

fn automatic(s: &Value) -> bool {
    array(&s["recipients"])
        .iter()
        .any(|r| r["id"] == "automatic")
}

/// Automatic can have an actual speaker without a standing Fiote. Use
/// the participants and choices from this thread, never today's default.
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

/// The folder the Folders section is choosing for, while the file picker is open.
type FolderPick = Rc<RefCell<Option<(String, Option<String>)>>>;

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

/// The picker grants a folder reference. The adapter resolves it for the thread or the Fiote.
fn folder_granted(p: &Rc<Panel>, w: &mut World, pick: &FolderPick) {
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

/// Policy is separate from the provider's Thinking setting and from the
/// folder grant. Save both draft choices in one request, never a new path.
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
    caption(
        w,
        parent,
        &format!("{} · {}", goals[goal].1, limits[limit].1),
    );
    let (record, thread, panel) = (record.to_owned(), thread.to_owned(), p.clone());
    settings::parts::closed(w, parent, "Coding preferences", move |w, parent| {
        let body = operator_group(w, parent);
        let target = w.signal(goal);
        let budget = w.signal(limit);
        caption(w, body, "How far to take coding tasks");
        lince_controls::select(
            w,
            body,
            "Coding goal",
            goals.iter().map(|v| Arc::from(v.1)).collect(),
            target,
        );
        caption(
            w,
            body,
            "Investigate offers only file reading. Other choices restore the folder permissions shown above. Publishing still requires your authorization.",
        );
        caption(w, body, "Budget per reply");
        lince_controls::select(
            w,
            body,
            "Reply budget",
            limits.iter().map(|v| Arc::from(v.1)).collect(),
            budget,
        );
        caption(
            w,
            body,
            "Summaries share the token budget and can bring total requests to twice the count shown. Usage can be missing or delayed. Limits pause work between requests and cannot guarantee a price.",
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

/// **Folders**: the working folder and where it comes from, then **Browse** (the file picker;
/// from the next reply, in every thread of the Fiote) and **Remove** for the Fiote's own folder.
fn folders(p: &Rc<Panel>, w: &mut World, part: NodeIdx, s: &Value, pick: &FolderPick) {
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
        caption(
            w,
            part,
            &if array(&s["thread_choices"])
                .iter()
                .any(|c| text(c, "fiote") == record && c["chat_only"] == true)
            {
                "Chat only disables all tools. Turn it off under Who answers to use these settings."
                    .to_string()
            } else if path.is_empty() && text(&s["working_directory"], "effective").is_empty() {
                "Only Lince tools are available until you choose a folder.".to_string()
            } else if path.is_empty() {
                "This thread can read, edit and run commands in the Fiote folder.".to_string()
            } else {
                format!("This thread · {path} · {access}")
            },
        );
        caption(
            w,
            part,
            "Choosing a project folder enables edits and commands by default. Commands run as you and can affect files outside the folder.",
        );
        let row = settings::parts::buttons(w, part);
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
            caption(
                w,
                part,
                "Changes apply to the next reply. Lince permissions are separate.",
            );
            project_policy(p, w, part, &record, &thread, project);
        }
        caption(
            w,
            part,
            "Fiote folder · applies across threads and allows commands",
        );
    }
    let wd = &s["working_directory"];
    let effective = text(wd, "effective");
    let source = text(wd, "source");
    let said = match (effective.is_empty(), source.is_empty()) {
        (true, _) => "No working folder".to_owned(),
        (false, true) => format!("Working folder · {effective}"),
        (false, false) => format!("Working folder · {effective} · from {source}"),
    };
    words(
        w,
        part,
        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
        look::text(look::BODY, look::INK),
        &said,
    );
    let record = text(s, "record").to_owned();
    if !record.is_empty() {
        // Its own line under the answer, so the answer sits where the other sections' do.
        // The section's last row when no error follows: drawn back to its words' line.
        let row = if text(wd, "error").is_empty() {
            settings::parts::last_buttons(w, part)
        } else {
            settings::parts::buttons(w, part)
        };
        let (fiote, pick) = (record.clone(), pick.clone());
        p.operator_button(w, row, "Browse", move |p, w| {
            choose_folder(p, w, &pick, &fiote, None);
        });
        // The Fiote's own folder (not one it takes from an ancestor) can go from here.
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

/// Each Fiote that answers here with its model, thinking and speed in this thread (Fiote.md,
/// Thread details: Who answers); choosing another model, thinking or speed changes this thread
/// from its next reply, and **Use Fiote's settings again** goes back to the Fiote's own.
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
        let shown_model = match selected.model.as_str() {
            "" => "Its own model",
            model => model,
        };
        let thinking = selected.reasoning.as_deref().unwrap_or("Automatic");
        let speed = if selected.fast {
            "Fast"
        } else {
            "Standard speed"
        };
        let one = look::column(w, body, 4.);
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
        // A Fiote that can't answer says what it lacks, in Settings' words, not settings it
        // doesn't have (its repairs follow under it).
        let summary = match lacks {
            Some(lacks) => lacks.state(),
            None => format!("{shown_model} · {thinking} thinking · {speed}"),
        };
        let said = w.label(
            top,
            LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
            look::text(look::SMALL, SECONDARY),
            &summary,
        );
        w.semantics(
            said,
            Semantics {
                role: Role::Label,
                name: Some(format!("{name} answers with").into()),
                value: Some(summary.clone().into()),
                ..Default::default()
            },
        );
        let offered = model_offers(accounts);
        let has_models =
            !offered.is_empty() || array(accounts).iter().any(|a| text(a, "route") == "model");
        let has_actions = selected.overridden || can_choose_chat || has_models;
        // Its repair on the text column, as Browse's.
        if let Some(lacks) = lacks {
            let row = if !has_actions {
                settings::parts::last_buttons(w, one)
            } else {
                settings::parts::buttons(w, one)
            };
            lacks.repairs(p, w, row, fiote, name, false);
        }
        // Only when it holds something: an empty line would still take the column's gap.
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
        // Changing models must never implicitly give a speaker tools.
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
        // Only an explicit change to model, thinking or speed keeps these
        // settings in the thread. Reopening this page follows the account.
        let choice = json!({
            "fiote":fiote, "account":selected.account, "model":selected.model,
            "reasoning":selected.reasoning, "fast":selected.fast, "chat_only":chat_only
        });
        let base = choice.clone();
        let current = selected.index(&offered);
        let (q, thread_id) = (p.clone(), thread.to_owned());
        thread_model_picker(p, w, line, name, &selected, &offered, move |w, offer| {
            let mut choice = base.clone();
            choice["account"] = offer.account.clone().into();
            choice["model"] = offer.model.clone().into();
            if !offer.fast {
                choice["fast"] = false.into();
            }
            // Keep the thinking when the new model offers it; otherwise say so.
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
        });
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
        let combo = lince_controls::dropdown(
            w,
            line,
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

/// **Outside access**: open a connection another app can use for this thread, copy it, copy its
/// private token, close it; closing revokes the token. Open shows while it is closed, Close while
/// it is open.
pub(super) fn outside(p: &Rc<Panel>, w: &mut World, body: NodeIdx, data: &Status, thread: &str) {
    let connection = array(&data.visible["tool_connections"])
        .iter()
        .find(|c| text(c, "thread") == thread);
    let Some(connection) = connection else {
        caption(
            w,
            body,
            "Closed. Another app can reach this thread once you open it.",
        );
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
