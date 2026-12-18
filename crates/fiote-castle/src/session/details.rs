//! Thread details (Fiote.md, Pages): who answers here with which model and thinking, the
//! instructions, what the thread used, its folders and its outside access. It changes this thread
//! only; Settings holds what every thread starts from.
use super::*;
use lince_content::style::Align;

/// The parts of a thread's status this page shows: it draws again only when one changes.
const SHOWN: [&str; 13] = [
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
];

/// The details page of the shown thread under `body`.
pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let page = scroll_page(w, body);
    let top = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    plain(w, top, "← Conversation", move |w| {
        panel.open_page(w, Page::Conversation)
    });
    title(w, top, "Thread details");
    let thread = p.thread.borrow().clone();
    if thread.is_empty() {
        caption(w, page, "No thread is open.");
        return;
    }
    p.ask_accounts(w);
    let note = p.status;
    look::status(w, page, "Fiote conversation status", move |w| w.get(note));
    let panel = p.clone();
    let id = thread.clone();
    let shown = w.memo(move |w| {
        w.get(panel.redraw);
        let data = panel.data.borrow().clone()?;
        let mut visible = serde_json::Map::new();
        for key in SHOWN {
            visible.insert(key.into(), data.visible[key].clone());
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
    let content = look::stack(w, page);
    let panel = p.clone();
    w.effect(move |w| {
        let Some(s) = w.read(shown) else {
            return;
        };
        let accounts = w.get(accounts);
        w.untrack(|w| {
            let part = section(w, content, "Who answers");
            choices(&panel, w, part, &s.visible, &accounts, &thread);
            if !s.visible["agent"].is_null() {
                agent::session(&panel, w, part, &s.visible);
            }
            let part = section(w, content, "Instructions and use");
            usage::details(&panel, w, part, &s.visible, &thread);
            let part = section(w, content, "Outside access");
            outside(&panel, w, part, &s, &thread);
        });
    });
}

/// A titled part of the page.
fn section(w: &mut World, parent: NodeIdx, name: &str) -> NodeIdx {
    let part = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.),
        Visual::NONE,
    );
    w.label(
        part,
        LayoutStyle::default(),
        look::text(look::INPUT, look::INK),
        name,
    );
    part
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

/// Each Fiote of the thread with its account, model and thinking here; choosing another model
/// or thinking changes this thread from its next reply.
fn choices(p: &Rc<Panel>, w: &mut World, part: NodeIdx, s: &Value, accounts: &Value, thread: &str) {
    let chosen = array(&s["thread_choices"]);
    if chosen.is_empty() {
        caption(w, part, "Each Fiote here answers with its own model.");
        return;
    }
    let body = operator_group(w, part);
    for choice in chosen {
        let fiote = text(choice, "fiote");
        let name = array(&s["participants"])
            .iter()
            .find(|v| text(v, "id") == fiote)
            .map(|v| text(v, "name"))
            .or_else(|| {
                array(&s["fiotes"])
                    .iter()
                    .find(|f| text(f, "record") == fiote)
                    .map(|f| text(f, "title"))
            })
            .unwrap_or(fiote);
        let model = text(choice, "model");
        let thinking = choice["reasoning"].as_str().unwrap_or("Automatic");
        let speed = if choice["fast"] == true {
            " · Fast"
        } else {
            ""
        };
        let line = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.))
                .gap(8.)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        faces::face(w, line, fiote, name, "", 0, true, 20.);
        w.label(
            line,
            LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
            look::text(look::BODY, look::INK),
            &format!(
                "{name} · {} · {thinking}{speed}",
                if model.is_empty() { "its model" } else { model }
            ),
        );
        // Back to what the Fiote's own settings say: an empty choice.
        if !model.is_empty() || !text(choice, "account").is_empty() {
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
        let offered = models(accounts);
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
        lince_controls::dropdown(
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
        lince_controls::dropdown(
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
    }
}

/// The thread's outside access: open or close its tools for outside clients, and copy their
/// connection or private token.
pub(super) fn outside(p: &Rc<Panel>, w: &mut World, body: NodeIdx, data: &Status, thread: &str) {
    for (label, cmd) in [
        ("Open conversation tools", "OpenTools"),
        ("Close conversation tools", "CloseTools"),
    ] {
        p.send_button(w, body, label, cmd, p.fields(json!({"thread":thread})));
    }
    if let Some(connection) = array(&data.visible["tool_connections"])
        .iter()
        .find(|c| text(c, "thread") == thread)
    {
        caption(w, body, text(connection, "url"));
        if let Some(token) = data.tokens.get(thread) {
            let token = token.clone();
            let url = text(connection, "url").to_owned();
            let secret = token.clone();
            p.operator_button(w, body, "Copy MCP connection", move |_, w| {
                let config = json!({"type":"http","name":"lince","url":url,
                    "headers":[{"name":"Authorization","value":format!("Bearer {secret}")}]});
                w.copy_text(&config.to_string());
            });
            p.operator_button(w, body, "Copy private tool token", move |_, w| {
                w.copy_text(&token)
            });
        }
    }
}
