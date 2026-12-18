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
const SHOWN: [&str; 15] = [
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
    let accounts = p.accounts;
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
    let panel = p.clone();
    w.effect(move |w| {
        let Some(s) = w.read(shown) else {
            return;
        };
        let accounts = w.get(accounts);
        w.untrack(|w| {
            let v = &s.visible;
            let fiotes = answering(v);
            let part = section(w, content, "Who answers");
            usage::doing(w, part, v, &thread);
            if fiotes.is_empty() {
                caption(
                    w,
                    part,
                    "No Fiote answers in this thread. Choose one in To.",
                );
            } else {
                choices(&panel, w, part, v, &accounts, &thread, &fiotes);
                if !v["agent"].is_null() {
                    agent::session(&panel, w, part, v);
                }
                let part = section(w, content, "Instructions");
                usage::instructions(&panel, w, part, v, &thread);
            }
            let part = section(w, content, "Use");
            usage::report(w, part, v);
            if fiotes.is_empty() {
                return;
            }
            let part = section(w, content, "Folders");
            folders(&panel, w, part, v, &pick);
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

/// The Fiotes that answer in this thread: (record, name). Its participants that are Fiotes, its
/// recipients that are, and those with a choice here; none when the thread has no Fiote (its
/// status names no record).
fn answering(s: &Value) -> Vec<(String, String)> {
    // A thread no Fiote answers reports no record (InspectThread), whoever answered before.
    let record = text(s, "record");
    if record.is_empty() {
        return Vec::new();
    }
    let known = |id: &str| -> Option<String> {
        array(&s["fiotes"])
            .iter()
            .find(|f| text(f, "record") == id)
            .map(|f| text(f, "title").to_owned())
    };
    let mut found: Vec<(String, Option<String>)> = Vec::new();
    for v in array(&s["participants"]) {
        if text(v, "kind") == "fiote" {
            found.push((text(v, "id").to_owned(), Some(text(v, "name").to_owned())));
        }
    }
    for r in array(&s["recipients"]) {
        let id = text(r, "id");
        if let Some(name) = known(id) {
            found.push((id.to_owned(), Some(name)));
        }
    }
    for c in array(&s["thread_choices"]) {
        let id = text(c, "fiote");
        found.push((id.to_owned(), known(id)));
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

/// The folder the Folders section is choosing for, while the file picker is open.
type FolderPick = Rc<RefCell<Option<String>>>;

/// What the picker grants while Thread details is open: the chosen folder becomes the Fiote's
/// working folder, sent as "name [file:…]", which the adapter resolves to the granted path.
fn folder_granted(p: &Rc<Panel>, w: &mut World, pick: &FolderPick) {
    let (panel, pick) = (p.clone(), pick.clone());
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted { item, grants } if *item == panel.item => {
            let Some(record) = pick.borrow_mut().take() else {
                return;
            };
            let Some(g) = grants.first() else {
                return;
            };
            let name = g.name.replace(['\r', '\n', '[', ']'], " ");
            let chosen = format!("{name} [{}]", g.source);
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

/// **Folders**: the working folder and where it comes from, then **Browse** (the file picker;
/// from the next reply, in every thread of the Fiote) and **Remove** for the Fiote's own folder.
fn folders(p: &Rc<Panel>, w: &mut World, part: NodeIdx, s: &Value, pick: &FolderPick) {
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
            if pick.borrow().is_some()
                || p.directory_pick.borrow().is_some()
                || p.entry.pick.get().is_some()
            {
                w.set(p.status, "Finish choosing the other file first.".into());
                return;
            }
            pick.replace(Some(fiote.clone()));
            w.pick_file(p.item, FileMode::Read, FileScope::Folder, false);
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

/// The models of account `id` among this computer's accounts.
/// A model an account offers here.
#[derive(Clone)]
struct Offer {
    account: String,
    model: String,
    name: String,
    levels: Vec<String>,
    fast: bool,
}

/// Every model this computer's accounts offer.
fn models(accounts: &Value) -> Vec<Offer> {
    let mut out = Vec::new();
    for a in array(accounts) {
        for m in array(&a["models"]) {
            let model = text(m, "id").to_owned();
            let name = match text(m, "name") {
                "" => model.clone(),
                name => name.to_owned(),
            };
            out.push(Offer {
                account: text(a, "id").to_owned(),
                name: format!("{name} · {}", text(a, "provider_label")),
                levels: array(&m["reasoning"])
                    .iter()
                    .filter_map(|r| r.as_str().map(str::to_owned))
                    .collect(),
                fast: m["fast"] == true,
                model,
            });
        }
    }
    out
}

/// Each Fiote that answers here with its model, thinking and speed in this thread (Fiote.md,
/// Thread details: Who answers); choosing another model, thinking or speed changes this thread
/// from its next reply, and **Use Fiote's settings again** goes back to the Fiote's own.
fn choices(
    p: &Rc<Panel>,
    w: &mut World,
    part: NodeIdx,
    s: &Value,
    accounts: &Value,
    thread: &str,
    fiotes: &[(String, String)],
) {
    let body = operator_group(w, part);
    for (fiote, name) in fiotes {
        let (fiote, name) = (fiote.as_str(), name.as_str());
        let stored = array(&s["thread_choices"])
            .iter()
            .find(|c| text(c, "fiote") == fiote)
            .cloned();
        // The thread keeps a choice of its own for this Fiote (stored when it began).
        let own_choice = stored.is_some();
        let choice = stored.unwrap_or_else(
            || json!({"fiote":fiote,"account":"","model":"","reasoning":null,"fast":false}),
        );
        let choice = &choice;
        let model = text(choice, "model");
        // Without a choice here, the model its own settings name, when the status says.
        let own = array(&s["fiotes"])
            .iter()
            .find(|f| text(f, "record") == fiote)
            .map(|f| text(&f["dashboard"], "model"))
            .unwrap_or("");
        let shown_model = match (model, own) {
            ("", "") => "Its own model",
            ("", own) => own,
            (model, _) => model,
        };
        let thinking = choice["reasoning"].as_str().unwrap_or("Automatic");
        let speed = if choice["fast"] == true {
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
        let no_account = accounts.as_array().is_some_and(Vec::is_empty);
        let lacks = Lacks::of(s, fiote, no_account);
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
        let offered = models(accounts);
        // Its repair on the text column, as Browse's.
        if let Some(lacks) = lacks {
            let row = if !own_choice && offered.is_empty() {
                settings::parts::last_buttons(w, one)
            } else {
                settings::parts::buttons(w, one)
            };
            lacks.repairs(p, w, row, fiote, name, false);
        }
        // Only when it holds something: an empty line would still take the column's gap.
        if !own_choice && offered.is_empty() {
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
        // Back to what the Fiote's own settings say: an empty choice.
        if own_choice {
            let (q, thread_id, fiote) = (p.clone(), thread.to_owned(), fiote.to_owned());
            plain(w, line, "Use Fiote's settings again", move |w| {
                q.call(
                    w,
                    "ThreadChoose",
                    json!({"thread":thread_id,"choice":{"fiote":fiote,"account":"","model":"",
                        "reasoning":null,"fast":false}}),
                );
            });
        }
        if offered.is_empty() {
            continue;
        }
        let base = choice.clone();
        let current = offered
            .iter()
            .position(|o| o.model == model && o.account == text(choice, "account"))
            .or_else(|| offered.iter().position(|o| o.model == model));
        let names: Vec<Arc<str>> = offered.iter().map(|o| Arc::from(o.name.as_str())).collect();
        let (q, thread_id, list) = (p.clone(), thread.to_owned(), offered.clone());
        let combo = lince_controls::dropdown(
            w,
            line,
            lince_controls::DropdownDef {
                name: &format!("Model for {name}"),
                placeholder: "Its model",
            },
            move |_| names.clone(),
            move |_| current,
            move |w, i| {
                let Some(offer) = list.get(i) else {
                    return;
                };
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
            },
        );
        quiet_combo(w, combo);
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
                    name: Some(format!("Fast replies for {name} · {}", offer.name).into()),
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
