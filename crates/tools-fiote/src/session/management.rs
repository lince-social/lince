use super::*;

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, status: &Status) {
    let s = &status.visible;
    if p.record.borrow().is_empty() {
        caption(w, body, "Select a Fiote to manage.");
        return;
    }
    let settings = &s["settings"];
    look::label(w, body, 16., look::INK, "Provider and model");
    let row = look::row(w, body, 4.);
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
    let row = look::row(w, body, 4.);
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
    let row = look::row(w, body, 4.);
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
    let directory = &s["working_directory"];
    p.input(
        w,
        body,
        "directory",
        "Working directory",
        text(directory, "configured"),
        false,
        4096,
    );
    p.button(w, body, "Save directory", |p, w| {
        p.call(
            w,
            "WorkingDirectory",
            p.fields(json!({"directory":p.value(w,"directory")})),
        )
    });
    for key in ["effective", "source", "error"] {
        caption(w, body, text(directory, key));
    }
    let behavior = &s["behavior"];
    p.input(
        w,
        body,
        "parent",
        "Parent instruction Record",
        text(behavior, "prompt_parent"),
        false,
        256,
    );
    let run = behavior["run_assigned"].as_bool().unwrap_or(false);
    for (label, enabled) in [
        ("Save parent instructions", run),
        (
            if run {
                "Pause assigned work"
            } else {
                "Run assigned work"
            },
            !run,
        ),
    ] {
        p.button(w,body,label,move|p,w|{let parent=p.value(w,"parent");p.call(w,"Behavior",p.fields(json!({"prompt_parent":(!parent.is_empty()).then_some(parent),"run_assigned":enabled})));});
    }
    let record = p.record.borrow().clone();
    p.send_button(
        w,
        body,
        "Run now",
        "Activate",
        p.fields(json!({"value":"1","request_id":""})),
    );
    p.send_button(
        w,
        body,
        "Refresh activations",
        "Inspect",
        p.fields(json!({})),
    );
    p.confirm(
        w,
        body,
        "Stop current and pending runs",
        "CancelActivations",
        p.fields(json!({})),
    );
    for activation in array(&s["activations"]) {
        caption(
            w,
            body,
            &format!(
                "{} · {} · {} · {}",
                text(activation, "request_id"),
                text(activation, "value"),
                text(activation, "state"),
                text(activation, "detail")
            ),
        );
        caption(w, body, text(activation, "cause"));
        p.conversation_button(
            w,
            body,
            "Open activation thread",
            &record,
            text(activation, "thread"),
        );
    }
    for delegated in array(&s["handoffs"]) {
        caption(
            w,
            body,
            &format!(
                "{} · {} · {}",
                text(delegated, "target"),
                text(delegated, "state"),
                text(delegated, "detail")
            ),
        );
        let thread = text(delegated, "thread");
        p.conversation_button(
            w,
            body,
            "Open delegated conversation",
            text(delegated, "target"),
            thread,
        );
        if !thread.is_empty() {
            p.send_button(
                w,
                body,
                "Stop delegated Fiote",
                "StopChild",
                p.fields(json!({"thread":thread})),
            );
        }
    }
    for parent in array(&s["fiotes"])
        .iter()
        .filter(|f| text(f, "record") != record)
    {
        p.send_button(
            w,
            body,
            &format!("Use instructions from {}", text(parent, "title")),
            "Behavior",
            p.fields(json!({"run_assigned":run,"prompt_parent":parent["record"]})),
        );
    }
    for task in array(&s["tasks"]) {
        look::label(w, body, look::BODY, look::INK, text(task, "title"));
        caption(w, body, text(task, "detail"));
        let thread = text(task, "thread");
        caption(w, body, text(task, "state"));
        p.conversation_button(w, body, "Open task thread", &record, thread);
        p.send_button(
            w,
            body,
            "Retry assignment",
            "RetryAssignment",
            p.fields(json!({"thread":thread})),
        );
        p.send_button(w, body, "Stop task", "Stop", json!({"thread":thread}));
    }
    let thread = p.thread.borrow().clone();
    if !thread.is_empty() {
        for (label, cmd) in [
            ("Refresh thread instructions", "RefreshInstructions"),
            ("Open thread tools", "OpenTools"),
            ("Close thread tools", "CloseTools"),
        ] {
            p.send_button(w, body, label, cmd, p.fields(json!({"thread":thread})));
        }
        p.confirm(
            w,
            body,
            "Reset session",
            "SessionReset",
            json!({"thread":thread}),
        );
    }
    for src in array(&s["instructions"]) {
        look::label(w, body, look::BODY, look::INK, text(src, "title"));
        caption(w, body, text(src, "body"));
    }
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
    caption(w, body, text(s, "instruction_error"));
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
            p.button(w, body, "Copy tool token", move |_, w| w.copy_text(&token));
        }
    }
    p.confirm(w, body, "Delete Fiote", "Delete", p.fields(json!({})));
}
