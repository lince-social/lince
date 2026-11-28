use super::*;

fn config(p: &Panel, w: &World, existing: &Value) -> Result<Value, String> {
    let mut c = if existing.is_object() {
        existing.clone()
    } else {
        json!({})
    };
    c["command"] = p.value(w, "agent.command").into();
    c["directory"] = p.value(w, "agent.directory").into();
    for (key, fallback) in [
        ("args", "[]"),
        ("environment", "{}"),
        ("additional_directories", "[]"),
        ("session_meta", "{}"),
        ("options", "{}"),
    ] {
        let value = p.value(w, &format!("agent.{key}"));
        c[key] = serde_json::from_str(if value.trim().is_empty() {
            fallback
        } else {
            &value
        })
        .map_err(|e| format!("{key}: {e}"))?;
    }
    Ok(c)
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value) {
    if p.record.borrow().is_empty() {
        caption(w, body, "Select a Fiote to configure its agent.");
        return;
    }
    let current = &s["agent"];
    for (key, label) in [
        ("command", "Agent executable"),
        ("directory", "Agent working directory"),
    ] {
        p.input(
            w,
            body,
            &format!("agent.{key}"),
            label,
            text(current, key),
            false,
            4096,
        );
    }
    for (key, label, default) in [
        ("args", "Arguments (JSON array)", "[]"),
        ("environment", "Environment (JSON object)", "{}"),
        (
            "additional_directories",
            "Additional directories (JSON array)",
            "[]",
        ),
        ("session_meta", "Session metadata (JSON object)", "{}"),
        ("options", "Configured options (JSON object)", "{}"),
    ] {
        let value = if current[key].is_null() {
            default.into()
        } else {
            current[key].to_string()
        };
        p.input(
            w,
            body,
            &format!("agent.{key}"),
            label,
            &value,
            key == "environment",
            32768,
        );
    }
    let row = look::row(w, body, 4.);
    for (label, cmd) in [
        ("Check agent", "AgentCheck"),
        ("Discover agent", "AgentDiscover"),
        ("Save agent", "AgentConfigure"),
        ("Load agent options", "AgentOptions"),
    ] {
        let current = current.clone();
        p.button(w, row, label, move |p, w| match config(p, w, &current) {
            Ok(cfg) => p.call(w, cmd, p.fields(json!({"config":cfg}))),
            Err(e) => w.set(p.status, e.into()),
        });
    }
    let agent = &s["agent_info"];
    for key in ["name", "setupError", "loginResult"] {
        caption(w, body, text(agent, key));
    }
    if let Some(url) = agent["loginUrl"].as_str() {
        p.browser(w, body, "Open agent sign-in", url);
        let url = url.to_owned();
        p.button(w, body, "Copy agent sign-in link", move |_, w| {
            w.copy_text(&url)
        });
    }
    let check = &agent["connectionCheck"];
    if check.is_object() {
        caption(
            w,
            body,
            if check["ready"] == true {
                "Session ready"
            } else {
                "Connection needs attention"
            },
        );
        for key in ["agent", "login", "model", "session", "detail"] {
            caption(w, body, text(check, key));
        }
    }
    let prior = current.clone();
    p.button(
        w,
        body,
        "Reset choices to agent defaults",
        move |p, w| match config(p, w, &prior) {
            Ok(mut c) => {
                c["options"] = json!({});
                p.call(w, "AgentOptions", p.fields(json!({"config":c})));
            }
            Err(e) => w.set(p.status, e.into()),
        },
    );
    for method in array(&agent["authMethods"])
        .iter()
        .chain(array(&agent["auth_methods"]))
    {
        p.send_button(
            w,
            body,
            text(method, "name"),
            "AgentAuthenticate",
            p.fields(json!({"method":text(method,"id")})),
        );
    }
    p.send_button(
        w,
        body,
        "Cancel agent login",
        "AgentCancelLogin",
        p.fields(json!({})),
    );
    p.confirm(
        w,
        body,
        "Log out of agent",
        "AgentLogout",
        p.fields(json!({})),
    );
    let offered = &agent["configOptions"];
    options(p, w, body, offered, None);
    for (label, hints) in [
        ("Provider", &["provider"][..]),
        ("Model", &["model"][..]),
        (
            "Thinking level",
            &["thought_level", "thinking", "reasoning", "effort"][..],
        ),
        (
            "Fast / normal",
            &["speed", "fast", "service_tier", "service tier"][..],
        ),
    ] {
        if !array(offered).iter().any(|o| {
            !choices(o).is_empty()
                && hints.iter().any(|hint| {
                    ["id", "name", "category"]
                        .into_iter()
                        .any(|k| text(o, k).to_lowercase().contains(hint))
                })
        }) {
            caption(w, body, &format!("{label} is unavailable from this agent."));
        }
    }
    session(p, w, body, s);
    for activity in array(&s["agent_activity"]) {
        caption(w, body, text(activity, "title"));
        let permission = &activity["permission"];
        if permission.is_null() {
            continue;
        }
        caption(w, body, text(permission, "details"));
        for opt in array(&permission["options"]) {
            p.send_button(w,body,text(opt,"label"),"AgentPermission",p.fields(json!({"thread":activity["thread"],"request":permission["id"],"option":opt["id"]})));
        }
        p.send_button(
            w,
            body,
            "Dismiss permission request",
            "AgentPermission",
            p.fields(json!({"thread":activity["thread"],"request":permission["id"],"option":null})),
        );
    }
}

pub(super) fn session(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value) {
    let session = &s["agent_session"];
    let thread = text(session, "thread");
    let selected = p.thread.borrow().clone();
    if !selected.is_empty() {
        let thread = &selected;
        p.send_button(
            w,
            body,
            "Load conversation choices · no tokens",
            "SessionOptions",
            json!({"thread":thread}),
        );
    }
    if !thread.is_empty() && *p.thread.borrow() == thread {
        p.send_button(
            w,
            body,
            "Reset conversation choices to Fiote defaults",
            "SessionReset",
            json!({"thread":thread}),
        );
        for (kind, label) in [
            ("image", "Images"),
            ("audio", "Audio"),
            ("embeddedContext", "File contents"),
        ] {
            caption(
                w,
                body,
                &format!(
                    "{label} · {}",
                    if session["prompt_capabilities"][kind] == true {
                        "Advertised by agent"
                    } else {
                        "Unavailable"
                    }
                ),
            );
        }
        if session["connected"] != true {
            caption(
                w,
                body,
                "Agent disconnected. Reload its conversation choices.",
            );
        }
        if let Some(pending) = session["pending"].as_object() {
            for (key, value) in pending {
                caption(w, body, &format!("{key} · next turn {value}"));
            }
        }
        if session["connected"] != true {
            return;
        }
        options(p, w, body, &session["state"]["options"], Some(thread));
        if session["supports_directories"].as_bool() == Some(true) {
            p.input(
                w,
                body,
                "session.directories",
                "Session directories (JSON array)",
                &session["directories"].to_string(),
                false,
                32768,
            );
            let thread = thread.to_owned();
            p.button(
                w,
                body,
                "Save session directories",
                move |p, w| match serde_json::from_str::<Vec<String>>(
                    &p.value(w, "session.directories"),
                ) {
                    Ok(dirs) => p.call(
                        w,
                        "SessionDirectories",
                        json!({"thread":thread,"directories":dirs}),
                    ),
                    Err(e) => w.set(p.status, e.to_string().into()),
                },
            );
        }
    }
}

fn options(p: &Rc<Panel>, w: &mut World, body: NodeIdx, options: &Value, thread: Option<&str>) {
    for option in array(options) {
        look::label(w, body, look::BODY, look::INK, text(option, "name"));
        caption(w, body, text(option, "description"));
        let opts = choices(option);
        if opts.is_empty() {
            continue;
        }
        let selected = opts.iter().position(|(_, v)| v == &option["currentValue"]);
        let labels: Vec<Arc<str>> = opts.iter().map(|(l, _)| Arc::from(l.as_str())).collect();
        let id = option["id"].clone();
        let p = p.clone();
        let thread = thread.map(str::to_owned);
        lince_controls::dropdown::dropdown(
            w,
            body,
            lince_controls::dropdown::DropdownDef {
                name: text(option, "name"),
                placeholder: "Agent default",
            },
            move |_| labels.clone(),
            move |_| selected,
            move |w, i| {
                let Some((_, value)) = opts.get(i) else {
                    return;
                };
                if let Some(thread) = &thread {
                    p.call(
                        w,
                        "SessionSetOption",
                        json!({"thread":thread,"option":id,"value":value}),
                    );
                } else {
                    p.call(
                        w,
                        "AgentSetOption",
                        p.fields(json!({"option":id,"value":value})),
                    );
                }
            },
        );
    }
}
fn select_choices(option: &Value) -> impl Iterator<Item = (Option<&str>, &str, &str)> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| {
            let group = entry["options"].as_array();
            let name = group.map(|_| entry["name"].as_str().unwrap_or("Models"));
            let entries =
                group.map_or_else(|| std::slice::from_ref(entry), |group| group.as_slice());
            entries.iter().filter_map(move |choice| {
                Some((name, choice["name"].as_str()?, choice["value"].as_str()?))
            })
        })
}

fn choices(option: &Value) -> Vec<(String, Value)> {
    if option["type"] == "boolean" {
        return vec![("Off".into(), false.into()), ("On".into(), true.into())];
    }
    if option["type"] != "select" {
        return Vec::new();
    }
    select_choices(option)
        .map(|(group, name, value)| {
            (
                group.map_or_else(|| name.into(), |group| format!("{group} · {name}")),
                value.into(),
            )
        })
        .collect()
}
