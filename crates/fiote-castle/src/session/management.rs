//! Managing a Fiote: the old "Manage Fiote" view, four accordions in the old order — "Profile and
//! connection" (open at first), "Runs and assigned work", "Parent and instructions" and "Manage
//! roster" — each a full-width button over its part, indented 10, 6 between parts. A section's
//! state is kept per panel while it lives (the old `ExpandedSections`); a closed section builds
//! nothing.
use super::*;

/// The old Manage page's spacing: 6 between parts, a section's part 10 in.
const GAP: f32 = 6.;
const INDENT: f32 = 10.;
/// The old labels' sizes: a line of the page, and the instructions' heading.
const LINE: f32 = 14.;
const HEADING: f32 = 16.;

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, status: &Arc<Status>) {
    if p.record.borrow().is_empty() {
        caption(w, body, "Select a Fiote to manage.");
        return;
    }
    let page = w.node(
        body,
        NodeKind::Box,
        look::column_layout().gap(GAP),
        Visual::NONE,
    );
    accordion(p, w, page, status, "Profile and connection", true, profile);
    accordion(p, w, page, status, "Runs and assigned work", false, runs);
    accordion(
        p,
        w,
        page,
        status,
        "Parent and instructions",
        false,
        instructions,
    );
    accordion(p, w, page, status, "Manage roster", false, roster);
}

/// A wrapping row of the old Manage page's buttons: 6 between buttons, 4 between lines.
fn controls(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap().w(Sizing::Fill(1.)).gaps(GAP, 4.).align(
            lince_content::style::Align::Start,
            lince_content::style::Align::Centre,
        ),
        Visual::NONE,
    )
}

fn line(w: &mut World, body: NodeIdx, size: f32, s: &str) {
    if !s.is_empty() {
        look::paragraph(w, body, size, look::INK, s);
    }
}

/// The old accordion: its button, and under it, while open, its part (a column 10 in).
fn accordion(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    status: &Arc<Status>,
    label: &'static str,
    default_open: bool,
    fill: impl Fn(&Rc<Panel>, &mut World, NodeIdx, &Arc<Status>) + 'static,
) {
    let initial = p
        .sections
        .borrow()
        .get(label)
        .copied()
        .unwrap_or(default_open);
    let group = w.node(
        parent,
        NodeKind::Box,
        look::column_layout().gap(GAP),
        Visual::NONE,
    );
    let open = w.signal(initial);
    let panel = p.clone();
    let toggle = look::button(w, group, label, move |w| {
        let now = !w.peek(open).unwrap_or(false);
        panel.sections.borrow_mut().insert(label, now);
        w.set(open, now);
    });
    let (panel, status) = (p.clone(), status.clone());
    w.effect(move |w| {
        let on = w.get(open);
        w.untrack(|w| {
            w.semantics(
                toggle,
                Semantics {
                    role: Role::Button,
                    name: Some(label.into()),
                    expanded: Some(on),
                    ..Default::default()
                },
            );
            if on {
                let part = w.node(
                    group,
                    NodeKind::Box,
                    LayoutStyle {
                        padding: [INDENT, 0., 0., 0.],
                        ..look::column_layout().gap(GAP)
                    },
                    Visual::NONE,
                );
                fill(&panel, w, part, &status);
            }
        });
    });
}

/// The old Name and System prompt at the top of "Profile and connection": 14 px captions over
/// editors of the managed Fiote's Record (its title, one line; its body, five lines with new
/// lines), written to the Record as they are typed (the old `record_binding`).
fn identity(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let (Some(head), Some(text_field)) = (w.schema.id("head"), w.schema.id("body")) else {
        return;
    };
    let uid = p.record.borrow().clone();
    let sub = p.profile_sub.get().unwrap_or_else(|| {
        let s = w.own_sub();
        p.profile_sub.set(Some(s));
        s
    });
    let query = json!({ "source": "record", "where": [{ "all": [{ "uid_eq": uid }] }], "order": [], "limit": 1 }).to_string();
    w.open_query(
        p.item,
        sub,
        Arc::from(query),
        lince_content::bus::SubDemand {
            live: true,
            window: 0..1,
            fields: Arc::from([head, text_field]),
            keys_only: false,
        },
    );
    let host = w.node(
        body,
        NodeKind::Box,
        look::column_layout().gap(GAP),
        Visual::NONE,
    );
    w.effect(move |w| {
        let keys = w.sub_keys(sub);
        let Some(record) = keys.first().and_then(|k| w.sub_record(sub, *k)) else {
            return;
        };
        w.untrack(|w| {
            for (field, label, multiline) in
                [(head, "Name", false), (text_field, "System prompt", true)]
            {
                look::label(w, host, LINE, look::INK, label);
                let l = LayoutStyle::default()
                    .w(Sizing::Fill(1.))
                    .pad(look::INPUT_PAD);
                let (parent, visual) = if multiline {
                    let frame = w.node(
                        host,
                        NodeKind::Scroll,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.))
                            .h(Sizing::Fixed(
                                SYSTEM_LINES * look::INPUT * look::INPUT_LINE_HEIGHT
                                    + 2. * look::INPUT_PAD,
                            ))
                            .scroll_y(),
                        look::field_visual(),
                    );
                    (frame, Visual::NONE)
                } else {
                    (host, look::field_visual())
                };
                let f = w.field(
                    parent,
                    l,
                    visual,
                    look::input_text(),
                    lince_content::world::FieldBinding::Cell { record, field },
                    multiline,
                );
                w.semantics(
                    f,
                    Semantics {
                        role: Role::TextInput,
                        name: Some(label.into()),
                        ..Default::default()
                    },
                );
            }
        });
    });
}

/// The System prompt editor's visible lines (the old `visible_lines`).
const SYSTEM_LINES: f32 = 5.;

/// "Profile and connection": the Fiote's Name and System prompt, the provider and its model, the
/// sign-in, the working directory.
fn profile(p: &Rc<Panel>, w: &mut World, body: NodeIdx, status: &Arc<Status>) {
    identity(p, w, body);
    let navigation = body;
    let body = operator_group(w, body);
    let s = &status.visible;
    let settings = &s["settings"];
    look::label(w, body, HEADING, look::INK, "Provider and model");
    let row = controls(w, body);
    for provider in array(&s["providers"]) {
        let id = text(provider, "id").to_owned();
        let endpoint = text(provider, "endpoint").to_owned();
        let mut selected = settings.clone();
        selected["provider"] = id.into();
        selected["endpoint"] = endpoint.into();
        if let Some(method) = array(&provider["auth_methods"]).first() {
            selected["auth_method"] = method["id"].clone();
        }
        p.send_button(
            w,
            row,
            text(provider, "label"),
            "Configure",
            p.fields(json!({"settings":selected,"api_key":null})),
        );
    }
    for (key, label, max) in [
        ("model", "Model", 256),
        ("endpoint", "Provider URL", 4096),
        ("auth_method", "Authentication method", 256),
        ("account", "Account", 512),
        ("reasoning", "Reasoning effort", 128),
    ] {
        p.input(w, body, key, label, text(settings, key), false, max);
    }
    p.input(w, body, "api_key", "API key", "", true, 8192);
    let cfg = settings.clone();
    p.button(w, body, "Save provider settings", move |p, w| {
        let mut cfg = cfg.clone();
        for key in ["model", "endpoint", "account", "auth_method"] {
            cfg[key] = p.value(w, key).into();
        }
        let reasoning = p.value(w, "reasoning");
        cfg["reasoning"] = if reasoning.is_empty() {
            Value::Null
        } else {
            reasoning.into()
        };
        let key = p.value(w, "api_key");
        p.call(
            w,
            "Configure",
            p.fields(json!({"settings":cfg,"api_key":(!key.is_empty()).then_some(key)})),
        );
    });
    let row = controls(w, body);
    for (key, label) in [("enabled", "Enabled"), ("fast", "Fast mode")] {
        let mut cfg = settings.clone();
        let on = cfg[key].as_bool().unwrap_or(false);
        cfg[key] = (!on).into();
        p.send_button(
            w,
            row,
            &format!("{label} {}", if on { "on" } else { "off" }),
            "Configure",
            p.fields(json!({"settings":cfg,"api_key":null})),
        );
    }
    p.input(
        w,
        body,
        "budget",
        "Retained context bytes (empty for default)",
        &settings["context_budget_bytes"]
            .as_u64()
            .map(|v| v.to_string())
            .unwrap_or_default(),
        false,
        20,
    );
    let cfg = settings.clone();
    p.button(w, body, "Save context limit", move |p, w| {
        let mut cfg = cfg.clone();
        let text = p.value(w, "budget");
        cfg["context_budget_bytes"] = if text.trim().is_empty() {
            Value::Null
        } else if let Ok(value) = text.trim().parse::<u64>() {
            value.into()
        } else {
            w.set(p.status, "Use a whole number of bytes".into());
            return;
        };
        p.call(
            w,
            "Configure",
            p.fields(json!({"settings":cfg,"api_key":null})),
        );
    });
    let row = controls(w, body);
    p.send_button(
        w,
        row,
        "Start browser login",
        "BrowserStart",
        p.fields(json!({"settings":settings})),
    );
    if s["login_pending"].as_bool() == Some(true) {
        p.send_button(
            w,
            row,
            "Check browser login",
            "BrowserPoll",
            p.fields(json!({})),
        );
        p.send_button(
            w,
            row,
            "Cancel browser login",
            "BrowserCancel",
            p.fields(json!({})),
        );
    }
    if let Some(url) = s["login_url"].as_str() {
        p.browser(w, body, "Open browser login", url);
        let url = url.to_owned();
        p.button(w, body, "Copy login URL", move |_, w| w.copy_text(&url));
    }
    for message in array(&s["provider_diagnostics"]) {
        if let Some(message) = message.as_str() {
            caption(w, body, message);
        }
    }
    p.button(w, navigation, "AI connections", |p, w| {
        w.set(p.page, Page::Connections)
    });
    let directory = &s["working_directory"];
    let effective = text(directory, "effective");
    let source = text(directory, "source");
    if !effective.is_empty() {
        let summary = if source.is_empty() {
            format!("Working directory: {effective}")
        } else {
            format!("Working directory: {effective} · {source}")
        };
        line(w, body, LINE, &summary);
    }
    p.input(
        w,
        body,
        "directory",
        "Working directory override · blank inherits",
        text(directory, "configured"),
        false,
        4096,
    );
    caption(w, body, text(directory, "error"));
    let row = controls(w, body);
    p.button(w, row, "Save working directory", |p, w| {
        p.call(
            w,
            "WorkingDirectory",
            p.fields(json!({"directory":p.value(w,"directory")})),
        )
    });
    let clear = if s["behavior"]["prompt_parent"].is_string() {
        "Use parent directory"
    } else {
        "Clear working directory"
    };
    p.button(w, row, clear, |p, w| {
        if let Some(edit) = p.drafts.borrow_mut().get_mut("directory") {
            if let Some(field) = edit.live {
                w.set_field_text(field, "");
            }
            edit.text.clear();
        }
        p.call(w, "WorkingDirectory", p.fields(json!({"directory":""})));
    });
}

/// "Runs and assigned work": delegated work, the run actions, the activations, whether assigned
/// work starts by itself, and the assigned work — each list behind its own closed accordion.
fn runs(p: &Rc<Panel>, w: &mut World, body: NodeIdx, status: &Arc<Status>) {
    accordion(
        p,
        w,
        body,
        status,
        "Show delegated work",
        false,
        |p, w, body, status| {
            for delegated in array(&status.visible["handoffs"]) {
                line(
                    w,
                    body,
                    13.,
                    &format!(
                        "{} · to {} · {}\n{}",
                        text(delegated, "request_id"),
                        text(delegated, "target"),
                        text(delegated, "state"),
                        text(delegated, "detail")
                    ),
                );
                let thread = text(delegated, "thread");
                if !thread.is_empty() {
                    let row = controls(w, body);
                    p.conversation_button(
                        w,
                        row,
                        "Open delegated conversation",
                        text(delegated, "target"),
                        thread,
                    );
                    p.send_button(
                        w,
                        row,
                        "Stop delegated Fiote",
                        "StopChild",
                        p.fields(json!({"thread":thread})),
                    );
                }
            }
        },
    );
    let row = controls(w, body);
    p.send_button(
        w,
        row,
        "Run now",
        "Activate",
        p.fields(json!({"value":"1","request_id":""})),
    );
    p.send_button(
        w,
        row,
        "Refresh activations",
        "Inspect",
        p.fields(json!({})),
    );
    p.confirm(
        w,
        row,
        "Stop current and pending runs",
        "CancelActivations",
        p.fields(json!({})),
    );
    accordion(
        p,
        w,
        body,
        status,
        "Show activations",
        false,
        |p, w, body, status| {
            let record = p.record.borrow().clone();
            for activation in array(&status.visible["activations"]) {
                let cause = &activation["cause"];
                let cause = cause.as_str().map_or_else(
                    || {
                        if cause.is_null() {
                            String::new()
                        } else {
                            cause.to_string()
                        }
                    },
                    str::to_owned,
                );
                line(
                    w,
                    body,
                    13.,
                    &format!(
                        "{} · value {} · {}\n{}\n{}",
                        text(activation, "request_id"),
                        text(activation, "value"),
                        text(activation, "state"),
                        text(activation, "detail"),
                        cause
                    ),
                );
                p.conversation_button(
                    w,
                    body,
                    "Open activation thread",
                    &record,
                    text(activation, "thread"),
                );
            }
        },
    );
    let run = status.visible["behavior"]["run_assigned"]
        .as_bool()
        .unwrap_or(false);
    let parent = status.visible["behavior"]["prompt_parent"].clone();
    p.send_button(
        w,
        body,
        if run {
            "Assigned work: starts automatically"
        } else {
            "Assigned work: automatic start is off"
        },
        "Behavior",
        p.fields(json!({"prompt_parent":parent,"run_assigned":!run})),
    );
    accordion(
        p,
        w,
        body,
        status,
        "Show assigned work",
        false,
        |p, w, body, status| {
            let record = p.record.borrow().clone();
            for task in array(&status.visible["tasks"]) {
                line(
                    w,
                    body,
                    LINE,
                    &format!(
                        "{} · {}\n{}",
                        text(task, "title"),
                        text(task, "state"),
                        text(task, "detail")
                    ),
                );
                let thread = text(task, "thread");
                let row = controls(w, body);
                p.conversation_button(w, row, "Open task thread", &record, thread);
                if matches!(text(task, "state"), "failed" | "interrupted" | "finished") {
                    p.send_button(
                        w,
                        row,
                        "Retry task after inspecting changes",
                        "RetryAssignment",
                        p.fields(json!({"thread":thread})),
                    );
                } else if !thread.is_empty() {
                    p.send_button(w, row, "Stop task", "Stop", json!({"thread":thread}));
                }
            }
        },
    );
    let s = &status.visible;
    for thread in array(&s["running"]).iter().filter_map(Value::as_str) {
        p.send_button(
            w,
            body,
            &format!("Stop child {thread}"),
            "StopChild",
            p.fields(json!({"thread":thread})),
        );
    }
    for conn in array(&s["tool_connections"]) {
        let thread = text(conn, "thread");
        caption(w, body, text(conn, "url"));
        if let Some(secret) = status.tokens.get(thread) {
            let token = secret.clone();
            p.operator_button(w, body, "Copy tool token", move |_, w| w.copy_text(&token));
        }
    }
}

/// "Parent and instructions": the parent Fiote and its choice, then the instructions new sessions
/// pin (ancestor first), and the open conversation's pinned ones.
fn instructions(p: &Rc<Panel>, w: &mut World, body: NodeIdx, status: &Arc<Status>) {
    let s = &status.visible;
    let record = p.record.borrow().clone();
    let parent = text(&s["behavior"], "prompt_parent");
    let title = array(&s["fiotes"])
        .iter()
        .find(|f| !parent.is_empty() && text(f, "record") == parent)
        .map_or("None", |f| text(f, "title"));
    line(w, body, LINE, &format!("Parent Fiote: {title}"));
    accordion(
        p,
        w,
        body,
        status,
        "Change parent Fiote",
        false,
        |p, w, body, status| {
            let run = status.visible["behavior"]["run_assigned"]
                .as_bool()
                .unwrap_or(false);
            p.send_button(
                w,
                body,
                "No parent Fiote",
                "Behavior",
                p.fields(json!({"run_assigned":run,"prompt_parent":null})),
            );
            let row = controls(w, body);
            let current = p.record.borrow().clone();
            for choice in array(&status.visible["fiotes"])
                .iter()
                .filter(|f| text(f, "record") != current)
            {
                p.send_button(
                    w,
                    row,
                    text(choice, "title"),
                    "Behavior",
                    p.fields(json!({"run_assigned":run,"prompt_parent":choice["record"]})),
                );
            }
        },
    );
    look::label(
        w,
        body,
        HEADING,
        look::INK,
        "Instructions for new sessions · ancestor first",
    );
    line(
        w,
        body,
        LINE,
        "Sessions pin these descriptions. After editing a prompt, apply it to an idle thread or start a new thread. Compaction reloads the pinned instructions.",
    );
    accordion(
        p,
        w,
        body,
        status,
        "View effective instructions",
        false,
        |_, w, body, status| {
            let s = &status.visible;
            line(w, body, LINE, text(s, "instruction_error"));
            for src in array(&s["instructions"]) {
                let revision = text(src, "revision");
                let revision = &revision[..revision.len().min(12)];
                line(
                    w,
                    body,
                    LINE,
                    &format!("{} · {revision}\n{}", text(src, "title"), text(src, "body")),
                );
            }
        },
    );
    let pinned = &s["session"];
    if pinned["changed"] == true {
        caption(
            w,
            body,
            "The pinned instructions have changed since this conversation started.",
        );
    }
    for source in array(&pinned["sources"]) {
        caption(
            w,
            body,
            &format!("{} · {}", text(source, "title"), text(source, "revision")),
        );
        caption(w, body, text(source, "body"));
    }
    let thread = p.thread.borrow().clone();
    if !thread.is_empty() && !record.is_empty() {
        let row = controls(w, body);
        for (label, cmd) in [
            ("Refresh thread instructions", "RefreshInstructions"),
            ("Open thread tools", "OpenTools"),
            ("Close thread tools", "CloseTools"),
        ] {
            p.send_button(w, row, label, cmd, p.fields(json!({"thread":thread})));
        }
        p.confirm(
            w,
            row,
            "Reset session",
            "SessionReset",
            json!({"thread":thread}),
        );
    }
}

/// "Manage roster": asking Fiote, every Fiote of the roster, a new one, deleting this one.
fn roster(p: &Rc<Panel>, w: &mut World, body: NodeIdx, status: &Arc<Status>) {
    p.button(w, body, "Ask Fiote", |p, w| w.set(p.page, Page::Assistant));
    let row = controls(w, body);
    for choice in array(&status.visible["fiotes"]) {
        let id = text(choice, "record").to_owned();
        p.button(w, row, text(choice, "title"), move |p, w| p.choose(w, &id));
    }
    p.input(w, body, "create", "New Fiote name", "", false, 256);
    p.button(w, body, "Create Fiote", |p, w| {
        let name = p.value(w, "create");
        let name = if name.trim().is_empty() {
            "New Fiote"
        } else {
            name.trim()
        };
        p.call(w, "Create", json!({ "head": name }));
    });
    p.confirm(w, body, "Delete Fiote…", "Delete", p.fields(json!({})));
}
