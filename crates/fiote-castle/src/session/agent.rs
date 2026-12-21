use super::*;

fn config(p: &Panel, w: &World, existing: &Value) -> Result<Value, String> {
    let mut c = if existing.is_object() {
        existing.clone()
    } else {
        json!({})
    };
    let command = p.value(w, "agent.command");
    let directory = p.value(w, "agent.directory");
    if command.trim().is_empty() {
        return Err("Enter the agent executable.".into());
    }
    if !std::path::Path::new(&directory).is_absolute() {
        return Err("Enter the full path to the working folder.".into());
    }
    c["command"] = command.into();
    c["directory"] = directory.into();
    for (key, label, fallback) in OPTIONS {
        let value = p.value(w, &format!("agent.{key}"));
        c[key] = option(key, label, fallback, &value)?;
    }
    c["additional_directories"] = json!(directories::paths(p, w, "agent.additional_directories"));
    Ok(c)
}

const OPTIONS: [(&str, &str, &str); 4] = [
    ("args", "Arguments (JSON array)", "[]"),
    ("environment", "Environment (JSON object)", "{}"),
    ("session_meta", "Session data (JSON object)", "{}"),
    ("options", "Configured options (JSON object)", "{}"),
];

fn option(key: &str, label: &str, fallback: &str, value: &str) -> Result<Value, String> {
    let value = if value.trim().is_empty() {
        fallback
    } else {
        value
    };
    // Errors in the environment must not echo a credential into the status line.
    let parsed = serde_json::from_str::<Value>(value).ok();
    parsed
        .filter(|v| match key {
            "args" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            "environment" => v
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string)),
            "options" => v
                .as_object()
                .is_some_and(|m| m.values().all(|v| v.is_string() || v.is_boolean())),
            _ => v.is_object(),
        })
        .ok_or_else(|| {
            let hint = match key {
                "args" => "Use a list of strings.",
                "environment" => "Use names with string values.",
                "options" => "Use names with string or boolean values.",
                _ => "Use a JSON object.",
            };
            format!("Check {label}. {hint}")
        })
}

#[cfg(test)]
mod program_tests {
    use super::*;

    #[test]
    fn the_saved_program_only_offers_controls_for_its_current_session() {
        let state = Rc::new(std::cell::OnceCell::new());
        let mounted = state.clone();
        let mut stage = test_stage(
            [420., 520.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                let body = settings::parts::scroll(w, root);
                let program = w.signal(Arc::new(Value::Null));
                assert!(mounted.set(program).is_ok());
                w.effect(move |w| {
                    let current = w.get(program);
                    w.untrack(|w| info(&p, w, body, "design", &current));
                });
            }),
        );
        let mut account = json!({
            "agent":{"command":"test-agent"},
            "connections":{"check":{"stage":"authentication","ready":false}},
            "agent_info":{
                "agentCapabilities":{"auth":{"logout":{}}},
                "authMethods":[{"id":"browser","name":"Browser login"}]
            }
        });
        let program = *state.get().unwrap();
        stage.w().set(program, Arc::new(account.clone()));
        stage.pump();
        assert!(stage.find(Role::Button, "Browser login").is_some());
        assert!(stage.find(Role::Button, "Log out of agent").is_none());
        assert!(stage.find(Role::ComboBox, "Model").is_none());
        assert!(
            stage
                .find(Role::Label, "Model is unavailable from this agent.")
                .is_none()
        );

        account["connections"]["check"] = json!({"stage":"session","ready":true});
        account["agent_info"]["configOptions"] = json!([{
            "id":"model","name":"Model","type":"select","currentValue":"small",
            "options":[{"name":"Small","value":"small"},{"name":"Large","value":"large"}]
        }]);
        stage.w().set(program, Arc::new(account.clone()));
        stage.pump();
        assert!(stage.find(Role::Button, "Log out of agent").is_some());
        assert!(stage.find(Role::ComboBox, "Model").is_some());

        account["agent_info"]["agentCapabilities"] = json!({});
        stage.w().set(program, Arc::new(account.clone()));
        stage.pump();
        assert!(stage.find(Role::Button, "Log out of agent").is_none());
        account["agent_info"] = Value::Null;
        stage.w().set(program, Arc::new(account));
        stage.pump();
        assert!(stage.find(Role::Button, "Browser login").is_none());
        assert!(stage.find(Role::ComboBox, "Model").is_none());
    }

    #[test]
    fn closing_agent_options_keeps_the_entered_values_in_the_form() {
        let mut stage = test_stage(
            [420., 520.],
            Rc::new(|w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                let body = settings::parts::scroll(w, root);
                new_program(&p, w, body, "design");
            }),
        );
        let toggle = |stage: &mut lince_content::harness::StageDouble| {
            stage.click(Role::Button, "Agent options").unwrap();
            stage.pump();
        };
        let args = "Arguments (JSON array)";
        let env = "Environment (JSON object)";
        assert!(stage.find(Role::TextInput, args).is_none());
        toggle(&mut stage);
        let a = stage.find(Role::TextInput, args).unwrap();
        let e = stage.find(Role::TextInput, env).unwrap();
        assert!(stage.w().rows.semantics[&e].secret);
        stage.w().set_field_text(a, r#"["--mode","preview"]"#);
        stage.w().set_field_text(e, r#"{"MODE":"preview"}"#);
        stage.pump();
        toggle(&mut stage);
        assert!(stage.find(Role::TextInput, args).is_none());
        assert!(stage.find(Role::TextInput, env).is_none());
        toggle(&mut stage);
        let a = stage.find(Role::TextInput, args).unwrap();
        let e = stage.find(Role::TextInput, env).unwrap();
        assert_eq!(stage.w().field_text(a), Some(r#"["--mode","preview"]"#));
        assert_eq!(stage.w().field_text(e), Some(r#"{"MODE":"preview"}"#));
        assert!(stage.w().rows.semantics[&e].secret);
    }

    #[test]
    fn a_new_program_needs_no_json_and_accepts_typed_options() {
        for ((key, label, fallback), valid, invalid) in [
            (
                OPTIONS[0],
                json!(["--mode", "edit safely"]),
                json!("--mode edit"),
            ),
            (
                OPTIONS[1],
                json!({"MODE":"editor"}),
                json!({"PRIVATE":"redact", "BAD":2}),
            ),
            (OPTIONS[2], json!({"extra":[true, 1]}), json!([])),
            (
                OPTIONS[3],
                json!({"model":"small", "fast":true}),
                json!({"x":3}),
            ),
        ] {
            assert_eq!(
                option(key, label, fallback, " ").unwrap().to_string(),
                fallback
            );
            assert_eq!(
                option(key, label, fallback, &valid.to_string()).unwrap(),
                valid
            );
            for malformed in [invalid.to_string(), "{redact".to_owned()] {
                let error = option(key, label, fallback, &malformed).unwrap_err();
                assert!(error.contains(label) && !error.contains("redact"));
            }
        }
    }
}

/// Sends an agent request for Fiote `record`; the settings line says what it answered. What a
/// save of the program said (when it applies) also shows beside its fields.
fn send(p: &Rc<Panel>, w: &mut World, name: &str, fields: Value) {
    let note = p.settings.note();
    let saving = name == "AgentConfigure";
    let discovering = name == "AgentDiscover";
    let changes_access = matches!(
        name,
        "AgentAuthenticate" | "AgentLogout" | "AgentCancelLogin"
    );
    let panel = p.clone();
    let action = p.settings.begin_provider_action();
    w.set(note, "Waiting for the agent program…".into());
    settings::parts::ask(p, w, name, fields, move |w, reply| {
        if panel.settings.provider_action.get() != action {
            return;
        }
        let line: Arc<str> = match &reply {
            Ok(s) => match (
                text(&s.visible["agent_info"], "setupError"),
                text(&s.visible, "saved"),
            ) {
                ("", "") if discovering => {
                    "The agent responded. Choose Save agent to connect it.".into()
                }
                ("", "") if changes_access => "".into(),
                ("", "") => "Done.".into(),
                ("", saved) => {
                    if saving && saved.starts_with("Saved") {
                        settings::parts::tell(&panel, w, "Agent program", saved);
                    }
                    saved.into()
                }
                (error, _) => error.into(),
            },
            Err(e) => e.clone(),
        };
        w.set(note, line);
        if changes_access && reply.is_ok() {
            settings::refresh(&panel, w);
        }
    });
}

/// The private login terminal, in place while the agent program signs in through one: its keys
/// go straight to the Cell that opened it, never into a thread.
pub(super) fn terminal(w: &mut World, parent: NodeIdx, program: Signal<Arc<Value>>) {
    let login = w.memo(move |w| {
        let s = w.get(program);
        let id = s["agent_info"]["terminalLogin"].as_str()?;
        Some((text(&s, "record").to_owned(), id.to_owned()))
    });
    w.effect(move |w| {
        let Some((record, id)) = w.read(login) else {
            return;
        };
        w.untrack(|w| {
            let group = operator_group(w, parent);
            match w.ext::<lince_component_hosts::FioteLoginTerminal>() {
                Some(terminal) => (terminal.0)(w, group, &record, &id),
                None => caption(w, group, "Private agent login terminal unavailable"),
            }
        });
    });
}

fn extra_fields(p: &Rc<Panel>, w: &mut World, page: NodeIdx, current: &Value) {
    let body = operator_group(w, page);
    for (key, label, default) in OPTIONS {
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
    let folders = operator_group(w, page);
    directories::show(
        p,
        w,
        folders,
        "agent.additional_directories",
        &current["additional_directories"],
    );
}

fn clear_program(p: &Panel) {
    p.drafts
        .borrow_mut()
        .retain(|key, _| !key.starts_with("agent."));
    p.directory_grants
        .borrow_mut()
        .retain(|(key, _), _| key != "agent.additional_directories");
    if p.directory_pick
        .borrow()
        .as_ref()
        .is_some_and(|(_, _, key)| key == "agent.additional_directories")
    {
        p.directory_pick.take();
    }
}

pub(super) fn begin_form(p: &Rc<Panel>, w: &mut World) {
    // The account editor uses the same field names. Never carry arguments,
    // secrets or folder grants between that editor and a new executable.
    clear_program(p);
    let panel = p.clone();
    w.on_cleanup(move |_| clear_program(&panel));
}

pub(super) fn new_program(p: &Rc<Panel>, w: &mut World, body: NodeIdx, record: &str) {
    begin_form(p, w);
    program(p, w, body, record, &Value::Null);
    let (panel, form) = (p.clone(), p.clone());
    settings::parts::closed_with(
        w,
        body,
        "Agent options",
        "Agent options",
        move |w| {
            let changed = OPTIONS.iter().any(|(key, _, default)| {
                let value = panel.value(w, &format!("agent.{key}"));
                !value.trim().is_empty() && value.trim() != *default
            }) || !panel
                .value(w, "agent.additional_directories")
                .trim()
                .is_empty();
            if changed {
                "Custom options".into()
            } else {
                "Arguments, environment and folders".into()
            }
        },
        move |w, _| extra_fields(&form, w, body, &Value::Null),
    );
}

/// The required fields and actions stay together even in a short Castle.
pub(super) fn program(p: &Rc<Panel>, w: &mut World, page: NodeIdx, record: &str, current: &Value) {
    let body = operator_group(w, page);
    for (key, label) in [("command", "Agent executable"), ("directory", "Folder")] {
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
    let row = look::wrap_row(w, body);
    let note = p.settings.note();
    if !current.is_object() {
        let owner = record.to_owned();
        p.button(w, row, "Discover agent", move |p, w| {
            match config(p, w, &Value::Null) {
                Ok(cfg) => send(p, w, "AgentDiscover", json!({"record":owner,"config":cfg})),
                Err(e) => w.set(note, e.into()),
            }
        });
        let (panel, record) = (p.clone(), record.to_owned());
        // The form's one main action (Fiote.md, Look): the others have no edge.
        main_button(w, row, "Save agent", move |w| {
            let p = &panel;
            match config(p, w, &Value::Null) {
                Ok(cfg) => {
                    let name = std::path::Path::new(text(&cfg, "command"))
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|n| !n.is_empty())
                        .unwrap_or("Agent program")
                        .to_owned();
                    settings::profile(
                        p,
                        w,
                        &record,
                        json!({"id":"agent-program","name":name,"connection":{"route":"harness","config":cfg}}),
                    );
                }
                Err(e) => w.set(note, e.into()),
            }
        });
        return;
    }
    let (prior, checked) = (current.clone(), record.to_owned());
    p.button(w, row, "Check agent", move |p, w| {
        match config(p, w, &prior) {
            Ok(cfg) => send(p, w, "AgentCheck", json!({"record":checked,"config":cfg})),
            Err(e) => w.set(note, e.into()),
        }
    });
    let (panel, prior, saved) = (p.clone(), current.clone(), record.to_owned());
    main_button(w, row, "Save agent", move |w| {
        match config(&panel, w, &prior) {
            Ok(cfg) => send(
                &panel,
                w,
                "AgentConfigure",
                json!({"record":saved,"config":cfg}),
            ),
            Err(e) => w.set(note, e.into()),
        }
    });
    let (prior, record) = (current.clone(), record.to_owned());
    p.button(
        w,
        row,
        "Reset choices to agent defaults",
        move |p, w| match config(p, w, &prior) {
            Ok(mut c) => {
                c["options"] = json!({});
                send(p, w, "AgentOptions", json!({"record":record,"config":c}));
            }
            Err(e) => w.set(note, e.into()),
        },
    );
    caption(w, body, "A saved program is used from the next reply.");
    settings::parts::beside(p, w, body, &["Agent program"]);
    extra_fields(p, w, page, current);
}

/// What an agent program says about itself: its sign-in, its check, its choices.
pub(super) fn info(p: &Rc<Panel>, w: &mut World, body: NodeIdx, record: &str, s: &Value) {
    let body = operator_group(w, body);
    let agent = &s["agent_info"];
    if !agent.is_object() {
        if s["agent"].is_object() {
            caption(
                w,
                body,
                "Choose Check to load sign-in methods and settings.",
            );
        }
        return;
    }
    let signing_in = agent["loginPending"] == true;
    for key in ["name", "setupError", "loginResult"] {
        caption(w, body, text(agent, key));
    }
    if signing_in && let Some(url) = agent["loginUrl"].as_str() {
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
    let row = look::wrap_row(w, body);
    let fields = json!({"record":record});
    if signing_in {
        p.button(w, row, "Cancel agent login", move |p, w| {
            send(p, w, "AgentCancelLogin", fields.clone())
        });
    } else {
        for method in array(&agent["authMethods"])
            .iter()
            .chain(array(&agent["auth_methods"]))
        {
            let auth = json!({"record":record,"method":text(method,"id")});
            p.button(w, row, text(method, "name"), move |p, w| {
                send(p, w, "AgentAuthenticate", auth.clone())
            });
        }
        let access = &s["connections"]["check"];
        let needs_login = access["stage"] == "authentication" && access["ready"] == false;
        if !needs_login && agent["agentCapabilities"]["auth"]["logout"].is_object() {
            let panel = p.clone();
            settings::parts::confirm(w, row, "Log out of agent", move |w| {
                send(&panel, w, "AgentLogout", fields.clone())
            });
        }
    }
    let offered = &agent["configOptions"];
    if !offered.is_array() {
        return;
    }
    options(p, w, body, offered, None, record);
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
}

pub(super) fn session(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value) {
    let body = operator_group(w, body);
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
        // One way back for every kind of Fiote (Fiote.md, Thread details: Who answers).
        p.send_button(
            w,
            body,
            "Use Fiote's settings again",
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
        let record = p.record.borrow().clone();
        options(
            p,
            w,
            body,
            &session["state"]["options"],
            Some(thread),
            &record,
        );
    }
}

/// The folders an agent program's session of the shown thread may read beside its working folder,
/// with Browse and Remove (a line deleted), when the agent takes them (Thread details: Folders).
pub(super) fn folders(p: &Rc<Panel>, w: &mut World, body: NodeIdx, s: &Value) {
    let session = &s["agent_session"];
    let thread = text(session, "thread");
    if thread.is_empty()
        || *p.thread.borrow() != thread
        || session["connected"] != true
        || session["supports_directories"].as_bool() != Some(true)
    {
        return;
    }
    let body = operator_group(w, body);
    directories::show(p, w, body, "session.directories", &session["directories"]);
    let thread = thread.to_owned();
    p.button(w, body, "Save session directories", move |p, w| {
        let directories = directories::paths(p, w, "session.directories");
        p.call(
            w,
            "SessionDirectories",
            json!({"thread":thread,"directories":directories}),
        );
    });
}

fn options(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    options: &Value,
    thread: Option<&str>,
    record: &str,
) {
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
        let record = record.to_owned();
        let combo = lince_controls::dropdown::dropdown(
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
                    send(
                        &p,
                        w,
                        "AgentSetOption",
                        json!({"record":record,"option":id,"value":value}),
                    );
                }
            },
        );
        quiet_combo(w, combo);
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
