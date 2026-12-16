use super::*;

fn control(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, label: &str, request: Value) {
    p.send_button(
        w,
        parent,
        label,
        "Connections",
        p.fields(json!({"request":request})),
    );
}
fn edit(p: &Panel, w: &mut World, seed: Value) {
    p.drafts
        .borrow_mut()
        .retain(|k, _| !k.starts_with("profile."));
    p.connection.replace(Some(seed));
    w.notify(p.redraw.id);
}
fn input(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, key: &str, label: &str, v: &Value) {
    let initial = v.as_str().map(ToOwned::to_owned).unwrap_or_else(|| {
        if v.is_null() {
            String::new()
        } else {
            v.to_string()
        }
    });
    p.input(
        w,
        parent,
        &format!("profile.{key}"),
        label,
        &initial,
        false,
        32768,
    );
}
fn editor(p: &Rc<Panel>, w: &mut World, body: NodeIdx, profile: &Value) {
    let body = operator_group(w, body);
    input(p, w, body, "id", "Connection ID", &profile["id"]);
    input(p, w, body, "name", "Connection name", &profile["name"]);
    let c = &profile["connection"];
    let route = text(c, "route");
    match route {
        "harness" => {
            for (key, label) in [
                ("command", "Executable"),
                ("args", "Arguments (JSON array)"),
                ("directory", "Working directory"),
                ("environment", "Environment (JSON object)"),
            ] {
                input(p, w, body, key, label, &c["config"][key]);
            }
        }
        "model" => {
            for (key, label) in [
                ("provider", "Provider"),
                ("auth_method", "Authentication method"),
                ("endpoint", "Endpoint URL"),
                ("model", "Model"),
                ("directory", "Working directory"),
            ] {
                input(p, w, body, key, label, &c["settings"][key]);
            }
        }
        _ => caption(w, body, "Connect tools from an external host."),
    }
    let seed = profile.clone();
    p.button(w, body, "Save connection profile", move |p, w| {
        let result = (|| -> Result<Value, String> {
            let mut profile = seed.clone();
            let field = |key: &str| p.value(w, &format!("profile.{key}"));
            profile["id"] = field("id").into();
            profile["name"] = field("name").into();
            let c = &mut profile["connection"];
            match text(c, "route") {
                "harness" => {
                    for k in ["command", "directory"] {
                        c["config"][k] = field(k).into();
                    }
                    for k in ["args", "environment"] {
                        c["config"][k] =
                            serde_json::from_str(&field(k)).map_err(|e| format!("{k}: {e}"))?;
                    }
                }
                "model" => {
                    for k in ["provider", "auth_method", "endpoint", "model", "directory"] {
                        c["settings"][k] = field(k).into();
                    }
                    c["settings"]["enabled"] = true.into();
                }
                _ => (),
            }
            Ok(profile)
        })();
        match result {
            Ok(profile) => p.call(
                w,
                "Connections",
                p.fields(json!({"request":{"operation":"save","profile":profile}})),
            ),
            Err(e) => w.set(p.status, e.into()),
        }
    });
    p.button(w, body, "Close connection editor", |p, w| {
        p.connection.take();
        w.notify(p.redraw.id);
    });
}
fn native_models(p: &Rc<Panel>, w: &mut World, body: NodeIdx, settings: &Value, check: &Value) {
    let configure = |w: &mut World, label: &str, value: Value| {
        p.send_button(
            w,
            body,
            label,
            "Configure",
            p.fields(json!({"settings":value,"api_key":null})),
        );
    };
    for model in array(&check["settings"]["models"]) {
        let id = text(model, "id");
        if id.is_empty() {
            continue;
        }
        let mut chosen = settings.clone();
        chosen["model"] = id.into();
        chosen["context_budget_bytes"] = model["context_budget_bytes"].clone();
        chosen["reasoning"] = Value::Null;
        chosen["fast"] = false.into();
        configure(w, &format!("Use model · {id}"), chosen);
        if settings["model"] != id {
            continue;
        }
        for level in array(&model["reasoning"]).iter().filter_map(Value::as_str) {
            let mut chosen = settings.clone();
            chosen["reasoning"] = level.into();
            configure(w, &format!("Thinking · {level}"), chosen);
        }
        if !array(&model["reasoning"]).is_empty() {
            let mut chosen = settings.clone();
            chosen["reasoning"] = Value::Null;
            configure(w, "Use model default thinking", chosen);
        }
        if model["fast"] == true {
            let mut chosen = settings.clone();
            let fast = settings["fast"] != true;
            chosen["fast"] = fast.into();
            configure(
                w,
                if fast {
                    "Enable fast responses"
                } else {
                    "Use normal speed"
                },
                chosen,
            );
        }
    }
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value) {
    if p.record.borrow().is_empty() {
        caption(w, body, "Select a Fiote first.");
        return;
    }
    let c = &s["connections"];
    let bar = look::row(w, body, 4.);
    for (label, request) in [
        ("Refresh", json!({"operation":"inspect"})),
        (
            "Discover connections",
            json!({"operation":"discover","refresh_registry":false}),
        ),
        (
            "Refresh registry",
            json!({"operation":"discover","refresh_registry":true}),
        ),
        ("Disconnect", json!({"operation":"deselect"})),
    ] {
        control(p, w, bar, label, request);
    }
    let current = &s["settings"];
    p.button(w, body, "Session settings and authentication", |p, w| {
        w.set(p.page, Page::Agent)
    });
    for provider in array(&s["providers"]) {
        for method in array(&provider["auth_methods"]) {
            let mut settings = current.clone();
            settings["provider"] = provider["id"].clone();
            settings["auth_method"] = method["id"].clone();
            settings["endpoint"] = provider["endpoint"].clone();
            let label = format!("{} · {}", text(provider, "label"), text(method, "label"));
            if method["kind"] == "browser" {
                p.send_button(
                    w,
                    body,
                    &label,
                    "BrowserStart",
                    p.fields(json!({"settings":settings})),
                );
            } else {
                let profile = json!({"id":"","name":provider["label"],"connection":{"route":"model","settings":settings}});
                p.button(w, body, &label, move |p, w| edit(p, w, profile.clone()));
            }
        }
    }
    if s["login_pending"] == true {
        p.button(w, body, "Continue account sign-in", |p, w| {
            w.set(p.page, Page::Manage)
        });
    }
    let bar = look::row(w, body, 4.);
    for (label, seed) in [
        (
            "Add agent",
            json!({"route":"harness","config":{"command":"","args":[],"environment":{},"directory":"","additional_directories":[],"options":{},"session_meta":{}}}),
        ),
        ("Add model API", json!({"route":"model","settings":current})),
        ("Add external host", json!({"route":"external"})),
    ] {
        p.button(w, bar, label, move |p, w| {
            edit(p, w, json!({"id":"","name":"","connection":seed}))
        });
    }
    let editing = p.connection.borrow().clone();
    if let Some(seed) = editing {
        editor(p, w, body, &seed);
    }
    p.input(
        w,
        body,
        "connection.key",
        "Connection credential",
        "",
        true,
        8192,
    );
    for profile in array(&c["profiles"]["entries"]) {
        let id = text(profile, "id").to_owned();
        let selected = c["profiles"]["selected"] == id;
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{}{}",
                text(profile, "name"),
                if selected { " · connected" } else { "" }
            ),
        );
        let bar = look::row(w, body, 4.);
        if selected && profile["connection"]["route"] == "model" {
            let saved = &profile["connection"]["settings"];
            if c["check"]["profile"] == id {
                native_models(p, w, body, saved, &c["check"]);
            }
            if saved["provider"] == "chatgpt" {
                p.send_button(
                    w,
                    body,
                    "Sign in again",
                    "BrowserStart",
                    p.fields(json!({"settings":saved})),
                );
            }
        }
        if selected && profile["connection"]["route"] == "external" {
            caption(
                w,
                body,
                "Open conversation tools to copy the scoped MCP connection for your external client.",
            );
        }
        let seed = profile.clone();
        p.button(w, bar, "Edit", move |p, w| edit(p, w, seed.clone()));
        let connection = id.clone();
        p.operator_button(w,bar,"Connect",move|p,w|{
            let key=p.value(w,"connection.key");p.call(w,"Connections",p.fields(json!({"request":{"operation":"select","id":connection,"api_key":(!key.is_empty()).then_some(key)}})));
        });
        for (label, op) in [
            ("Check", "check"),
            ("Test response", "test"),
            ("Log out", "logout"),
        ] {
            control(p, w, bar, label, json!({"operation":op,"id":id}));
        }
        p.confirm(
            w,
            bar,
            &format!("Remove {id}"),
            "Connections",
            p.fields(json!({"request":{"operation":"remove","id":id}})),
        );
    }
    let check = &c["check"];
    if check.is_object() {
        caption(
            w,
            body,
            &format!(
                "{} · {}",
                if check["ready"] == true {
                    "Ready"
                } else {
                    "Needs attention"
                },
                text(check, "stage")
            ),
        );
    }
    caption(w, body, text(check, "detail"));
    if let Some(caps) = check["capabilities"].as_object() {
        for (k, v) in caps {
            caption(
                w,
                body,
                &format!("{k} · {}", v.as_str().unwrap_or("unknown")),
            );
        }
    }
    let discovery = &c["discovery"];
    caption(w, body, text(discovery, "detail"));
    for agent in array(&discovery["candidates"]) {
        caption(
            w,
            body,
            &format!("{} · {}", text(agent, "name"), text(agent, "detail")),
        );
        if let Some(install) = agent["installation"]
            .as_str()
            .filter(|s| !s.starts_with("npm ") && !s.starts_with("npx "))
        {
            let install = install.to_owned();
            p.button(w, body, "Copy installation instructions", move |_, w| {
                w.copy_text(&install)
            });
        }
        if agent["config"].is_object() && agent["availability"] != "runtime-unsupported" {
            let profile = json!({"id":agent["id"],"name":agent["name"],"connection":{"route":"harness","config":agent["config"]}});
            p.button(w, body, "Use discovered agent", move |p, w| {
                edit(p, w, profile.clone())
            });
        }
    }
    for diagnostic in array(&s["provider_diagnostics"])
        .iter()
        .filter_map(Value::as_str)
    {
        caption(w, body, diagnostic);
    }
}
