use super::parts::{
    Row, action, array, ask, back, buttons, clock, closed_named, confirm, empty, field, head,
    hinted, hinted_with, in_list, line, list_keys, main_buttons, note, only_when, primary, row,
    secret, section, status, text, title, title_line, typed, wanted, watch, words,
    words_and_buttons,
};
use super::{
    ADD, Login, Providers, account_label, connected, names, profile, refresh, said, service,
    settings_of, target,
};
use crate::session::{Browser, Panel, agent};
use lince_content::{
    reactive::{Memo, RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

pub(super) fn show(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    refresh(p, w);
    super::fiotes::dashboard(p, w);
    let panel = p.clone();
    w.effect(move |w| {
        let which = w.get(panel.settings.providers);
        let owner = panel.clone();
        let generation = owner.settings.provider_action.get();
        w.on_cleanup(move |w| {
            let st = &owner.settings;
            if st.provider_action.get() != generation
                && w.peek(st.providers) != Some(Providers::List)
            {
                w.set(st.note, "".into());
            }
            st.begin_provider_action();
        });
        w.untrack(|w| {
            let body = look::column(w, page, look::PANEL_GAP);
            match which {
                Providers::List => list(&panel, w, body),
                Providers::Connect => connect(&panel, w, body),
                Providers::More => more(&panel, w, body),
                Providers::Program => program(&panel, w, body),
                Providers::Account(id) => account(&panel, w, body, &id),
            }
        });
    });
}

fn state(a: &Value) -> String {
    match text(a, "state") {
        "found" => "Found here".into(),
        "pending" => "Finish in your browser".into(),
        "sign-in-again" if text(a, "route") == "harness" => "Sign-in required".into(),
        "sign-in-again" => "Signed out".into(),
        "plan-unavailable" => "Signed in, plan not available".into(),
        "unreachable" => "Not reachable".into(),
        "answered" => match clock(text(a, "checked_at")).as_str() {
            "" => "Answered a test".into(),
            at => format!("Answered a test, {at}"),
        },
        "ready" if text(a, "route") == "harness" && text(a, "checked_at").is_empty() => {
            "Not checked".into()
        }
        "ready" => match text(a, "auth_kind") {
            "browser" => "Signed in".into(),
            "none" => "No key needed".into(),
            "api_key" => "Key saved".into(),
            _ => "Ready".into(),
        },
        other => other.into(),
    }
}

fn users(p: &Panel, w: &mut World, a: &Value) -> Vec<String> {
    let names = names(p, w);
    array(&a["used_by"])
        .iter()
        .filter_map(Value::as_str)
        .map(|r| names.get(r).cloned().unwrap_or_else(|| r.to_owned()))
        .collect()
}

fn owner(p: &Panel, w: &mut World, a: &Value) -> String {
    if let Some(record) = a["connection_record"].as_str() {
        return record.to_owned();
    }
    array(&a["used_by"])
        .iter()
        .filter_map(Value::as_str)
        .next()
        .map(str::to_owned)
        .unwrap_or_else(|| target(p, w))
}

fn model_count(count: usize) -> String {
    let unit = if count == 1 { "model" } else { "models" };
    format!("{count} {unit}")
}

fn detail(p: &Panel, w: &mut World, a: &Value) -> String {
    let used = users(p, w, a);
    let mut parts = Vec::new();
    if text(a, "provider") != "chatgpt" {
        parts.push(text(a, "hint").to_owned());
    } else if let Some(count) = a["models"].as_array().map(Vec::len).filter(|n| *n > 0) {
        parts.push(model_count(count));
    }
    if !used.is_empty() {
        parts.push(format!("used by {}", used.join(", ")));
    }
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}

fn step(p: &Rc<Panel>, w: &mut World, slot: NodeIdx, a: &Value) {
    let a = a.clone();
    let panel = p.clone();
    let now = text(&a, "state").to_owned();
    match now.as_str() {
        "found" => {
            action(w, slot, "Use it", move |w| use_account(&panel, w, &a));
        }
        "pending" => {
            if w.peek(panel.settings.login).flatten().is_none() {
                let record = owner(p, w, &a);
                action(w, slot, "Cancel", move |w| cancel(&panel, w, &record));
            }
        }
        "sign-in-again" if text(&a, "route") == "harness" => {
            let id = text(&a, "id").to_owned();
            action(w, slot, "Sign in", move |w| {
                panel
                    .settings
                    .open_provider(w, Providers::Account(id.clone()));
            });
        }
        "sign-in-again"
            if text(&a, "provider") != "chatgpt" && text(&a, "auth_kind") != "browser" =>
        {
            let id = text(&a, "id").to_owned();
            action(w, slot, "Manage", move |w| {
                panel
                    .settings
                    .open_provider(w, Providers::Account(id.clone()));
            });
        }
        "sign-in-again" | "plan-unavailable" => {
            action(w, slot, "Sign in again", move |w| sign_in(&panel, w, &a));
        }
        "unreachable" => {
            action(w, slot, "Check", move |w| operation(&panel, w, &a, "check"));
        }
        _ => (),
    }
}

fn list(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let top = head(w, body);
    let line = title_line(w, top, "Providers");
    let panel = p.clone();
    let add = primary(w, line, "Add", move |w| {
        panel.settings.for_fiote.replace(None);
        panel.settings.open_provider(w, Providers::Connect)
    });
    wanted(p, w, ADD, add);
    status(w, top, "Providers status", p.settings.note);
    pending_actions(p, w, top);
    let rest = look::column(w, body, 24.);
    let accounts = p.settings.accounts;
    let all = w.memo(move |w| (*w.get(accounts)).clone());
    let panel = p.clone();
    w.effect(move |w| {
        let all = w.read(all);
        w.untrack(|w| rows(&panel, w, rest, &all));
    });
}

fn rows(p: &Rc<Panel>, w: &mut World, body: NodeIdx, all: &Value) {
    if all.is_null() {
        note(w, body, "Looking for providers…");
        return;
    }
    let (found, mine): (Vec<&Value>, Vec<&Value>) = array(&all["accounts"])
        .iter()
        .partition(|a| text(a, "state") == "found");
    let open = |p: &Rc<Panel>| {
        let panel = p.clone();
        move |id: String| -> Rc<dyn Fn(&mut World)> {
            let panel = panel.clone();
            Rc::new(move |w: &mut World| {
                panel
                    .settings
                    .open_provider(w, Providers::Account(id.clone()))
            })
        }
    };
    if mine.is_empty() && found.is_empty() {
        empty(w, body, "No provider is connected yet.");
        return;
    }
    let rows = super::parts::list(w, body);
    let opener = open(p);
    let mut keys = Vec::new();
    for a in &mine {
        let shown = Row {
            title: account_label(a),
            detail: detail(p, w, a),
            state: state(a),
            ..Default::default()
        };
        let id = text(a, "id").to_owned();
        let (r, slot) = row(w, rows, &shown, Some(opener(id.clone())));
        step(p, w, slot, a);
        keys.push((id, r));
    }
    list_keys(p, w, keys);
    if !found.is_empty() {
        let s = section(w, body, "Found on this computer");
        let rows = super::parts::list(w, s);
        for a in &found {
            let (_, slot) = row(
                w,
                rows,
                &Row {
                    title: account_label(a),
                    detail: text(a, "hint").into(),
                    ..Default::default()
                },
                None,
            );
            step(p, w, slot, a);
        }
    }
}

fn resolve(
    p: &Rc<Panel>,
    w: &mut World,
    start: impl FnOnce(&Rc<Panel>, &mut World, String, u64) + 'static,
) {
    let st = &p.settings;
    if st.connecting.get() {
        return;
    }
    let wanted = target(p, w);
    let action = st.begin_provider_action();
    st.connecting.set(true);
    let note = st.note;
    w.set(note, "Saving…".into());
    let panel = p.clone();
    ask(p, w, "Directory", Value::Null, move |w, reply| {
        if !w.rt.signal_alive(note.id) || panel.settings.provider_action.get() != action {
            return;
        }
        let directory = match reply {
            Ok(s) => s,
            Err(e) => {
                panel.settings.connecting.set(false);
                w.set(note, e);
                return;
            }
        };
        let id = if wanted.is_empty() {
            text(&directory.visible, "record")
        } else {
            &wanted
        };
        if id.is_empty()
            || !array(&directory.visible["fiotes"])
                .iter()
                .any(|fiote| text(fiote, "record") == id)
        {
            panel.settings.connecting.set(false);
            w.set(
                note,
                "That Fiote is no longer available. Choose a Fiote and try again.".into(),
            );
            return;
        }
        start(&panel, w, id.to_owned(), action);
    });
}

fn use_account(p: &Rc<Panel>, w: &mut World, a: &Value) {
    let account = text(a, "id").to_owned();
    resolve(p, w, move |p, w, record, action| {
        w.set(p.settings.note, "Saving…".into());
        let panel = p.clone();
        ask(
            p,
            w,
            "UseAccount",
            json!({"record":record,"account":account,"model":""}),
            move |w, reply| connection_result(&panel, w, action, reply),
        );
    });
}

fn cancel(p: &Rc<Panel>, w: &mut World, record: &str) {
    let note = p.settings.note;
    let login = p.settings.login;
    let attempt = w.peek(login).flatten();
    let key = attempt
        .as_ref()
        .filter(|a| a.record == record)
        .map(|a| a.attempt.as_str());
    let panel = p.clone();
    ask(
        p,
        w,
        "BrowserCancel",
        json!({"record":record,"attempt":key}),
        move |w, reply| {
            if w.peek(login).flatten() != attempt {
                return;
            }
            if reply.is_ok() {
                w.set(login, None);
            }
            said(w, note, &reply, "Sign-in cancelled.");
            refresh(&panel, w);
        },
    );
}

fn pending_actions(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let panel = p.clone();
    w.effect(move |w| {
        let Some(Login { record, url, .. }) = w.get(panel.settings.login) else {
            return;
        };
        w.untrack(|w| {
            let row = buttons(w, parent);
            let status = panel.settings.note;
            if let Some(open) = w.ext::<Browser>() {
                let link = url.clone();
                action(w, row, "Open again", move |w| (open.0)(w, &link, status));
            }
            action(w, row, "Copy link", move |w| {
                w.copy_text(&url);
                w.set(
                    status,
                    "Private link copied. Paste it in your browser on this computer.".into(),
                );
            });
            let p = panel.clone();
            action(w, row, "Cancel", move |w| cancel(&p, w, &record));
        });
    });
}

fn browser(p: &Rc<Panel>, w: &mut World, request: &str, fields: Value) {
    let action = p.settings.provider_action.get();
    let panel = p.clone();
    w.set(p.settings.note, "Opening your browser…".into());
    ask(p, w, request, fields, move |w, reply| {
        browser_result(&panel, w, action, reply);
    });
}

fn browser_result(p: &Rc<Panel>, w: &mut World, action: u64, reply: super::parts::Reply) {
    let st = &p.settings;
    let current = w.rt.signal_alive(st.note.id) && st.provider_action.get() == action;
    if current {
        st.connecting.set(false);
    }
    let status = match reply {
        Ok(s) => s,
        Err(e) => {
            if current {
                w.set(st.note, e);
            }
            return;
        }
    };
    let record = text(&status.visible, "record");
    let attempt = text(&status.visible, "login_attempt");
    let url = text(&status.visible, "login_url");
    if !current || record.is_empty() || attempt.is_empty() || url.is_empty() {
        if !record.is_empty() && !attempt.is_empty() {
            ask(
                p,
                w,
                "BrowserCancel",
                json!({"record": record, "attempt":attempt}),
                |_, _| (),
            );
        }
        if current {
            w.set(
                st.note,
                "Sign-in did not return a browser link. Cancel and try again.".into(),
            );
            refresh(p, w);
        }
        return;
    }
    w.set(
        st.login,
        Some(Login {
            record: record.into(),
            attempt: attempt.into(),
            url: url.into(),
        }),
    );
    w.set(st.note, "Finish in your browser.".into());
    if let Some(open) = w.ext::<Browser>() {
        (open.0)(w, url, st.note);
    }
    refresh(p, w);
}

fn sign_in(p: &Rc<Panel>, w: &mut World, a: &Value) {
    if p.settings.connecting.get() {
        return;
    }
    p.settings.begin_provider_action();
    p.settings.connecting.set(true);
    browser(p, w, "Reauthenticate", json!({"account":text(a, "id")}));
}

pub(super) fn model_account(s: &Value) -> String {
    format!(
        "{}:{}:{}:{}",
        text(s, "provider"),
        text(s, "auth_method"),
        text(s, "endpoint"),
        text(s, "account")
    )
}

fn account_of(connection: &Value) -> String {
    match text(connection, "route") {
        "model" => model_account(&connection["settings"]),
        "harness" => format!("harness:{}", text(&connection["config"], "command")),
        other => other.to_owned(),
    }
}

fn saved(
    p: &Rc<Panel>,
    w: &mut World,
    a: &Value,
    then: impl FnOnce(&mut World, String, String, bool) + 'static,
) {
    let record = owner(p, w, a);
    let account = text(a, "id").to_owned();
    let panel = p.clone();
    let action = p.settings.provider_action.get();
    let note = p.settings.note;
    ask(
        p,
        w,
        "Connections",
        json!({"record":record,"request":{"operation":"inspect"}}),
        move |w, reply| {
            let found = reply.and_then(|s| {
                let profiles = &s.visible["connections"]["profiles"];
                let selected = text(profiles, "selected");
                let matching: Vec<&str> = array(&profiles["entries"])
                    .iter()
                    .filter(|e| account_of(&e["connection"]) == account)
                    .map(|e| text(e, "id"))
                    .collect();
                matching
                    .iter()
                    .find(|id| **id == selected)
                    .or(matching.first())
                    .map(|id| ((*id).to_owned(), *id == selected))
                    .ok_or_else(|| Arc::from("No Fiote has saved this account yet. Use it first."))
            });
            match found {
                Ok((id, active)) => then(w, record, id, active),
                Err(e) if panel.settings.provider_action.get() == action => w.set(note, e),
                Err(_) => (),
            }
        },
    );
}

fn operation(p: &Rc<Panel>, w: &mut World, a: &Value, op: &'static str) {
    let note = p.settings.note;
    let panel = p.clone();
    let action = p.settings.begin_provider_action();
    w.set(note, "Waiting for the provider…".into());
    if op == "check" && text(a, "route") == "model" {
        ask(
            p,
            w,
            "RefreshModels",
            json!({"account":text(a,"id")}),
            move |w, reply| {
                if action == panel.settings.provider_action.get() {
                    said(w, note, &reply, "Checked.");
                }
                refresh(&panel, w);
            },
        );
        return;
    }
    saved(p, w, a, move |w, record, id, active| {
        if op != "remove" || !active {
            on_connection(&panel, w, record, id, op, action);
            return;
        }
        let fields = json!({"record":record,"request":{"operation":"deselect"}});
        let asking = panel.clone();
        ask(
            &asking,
            w,
            "Connections",
            fields,
            move |w, reply| match reply {
                Ok(_) => on_connection(&panel, w, record, id, op, action),
                Err(e) if panel.settings.provider_action.get() == action => w.set(note, e),
                Err(_) => (),
            },
        );
    });
}

fn on_connection(
    p: &Rc<Panel>,
    w: &mut World,
    record: String,
    id: String,
    op: &'static str,
    action: u64,
) {
    let note = p.settings.note;
    let panel = p.clone();
    ask(
        p,
        w,
        "Connections",
        json!({"record":record,"request":{"operation":op,"id":id}}),
        move |w, reply| {
            if panel.settings.provider_action.get() != action {
                refresh(&panel, w);
                return;
            }
            let done = match op {
                "check" => "Checked.",
                "test" => "Sent a test message.",
                "logout" => "Logged out.",
                _ => "Removed.",
            };
            let line: Arc<str> = match &reply {
                Ok(_) if op == "remove" => done.into(),
                Ok(s) => match text(&s.visible["connections"]["check"], "detail") {
                    "" => done.into(),
                    detail => detail.into(),
                },
                Err(e) => e.clone(),
            };
            w.set(note, line);
            if op == "remove" && reply.is_ok() {
                w.set(panel.settings.providers, Providers::List);
            }
            refresh(&panel, w);
        },
    );
}

fn replace_key(p: &Rc<Panel>, w: &mut World, body: NodeIdx, acct: Memo<Value>) {
    let keyed = w.memo(move |w| {
        let a = w.read(acct);
        text(&a, "auth_kind") == "api_key"
    });
    let host = look::column(w, body, 8.);
    only_when(w, host, move |w| w.read(keyed));
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(keyed) {
            return;
        }
        w.untrack(|w| {
            let label = account_label(&w.read(acct));
            let value = line(w, host, "Key");
            let key = secret(w, value, &format!("{label} key"));
            let replacement = required_input(
                w,
                key,
                panel.settings.note,
                "Type the new key. An empty key keeps the saved one.".into(),
            );
            let p = panel.clone();
            let row = buttons(w, value);
            action(w, row, "Replace key", move |w| {
                let Some(typed) = replacement(w) else { return };
                let note = p.settings.note;
                w.set_field_text(key, "");
                let a = w.untrack(|w| w.read(acct));
                let account = text(&a, "id").to_owned();
                let asking = p.clone();
                saved(&p, w, &a, move |w, record, id, _| {
                    let after = asking.clone();
                    ask(
                        &asking,
                        w,
                        "Connections",
                        json!({"record":record,"request":{"operation":"replace-key","id":id,
                            "account":account,"api_key":typed}}),
                        move |w, reply| {
                            said(w, note, &reply, "Key replaced.");
                            refresh(&after, w);
                        },
                    );
                });
            });
        });
    });
}

fn account(p: &Rc<Panel>, w: &mut World, body: NodeIdx, id: &str) {
    agent::begin_form(p, w);
    w.set(p.settings.beside, Arc::new(BTreeMap::new()));
    let top = head(w, body);
    let (panel, opener) = (p.clone(), id.to_owned());
    back(w, top, "Providers", move |w| {
        panel.settings.want.replace(Some(opener.clone()));
        panel.settings.open_provider(w, Providers::List)
    });
    let accounts = p.settings.accounts;
    let key = id.to_owned();
    let acct: Memo<Value> = w.memo(move |w| {
        let all = w.get(accounts);
        array(&all["accounts"])
            .iter()
            .find(|a| text(a, "id") == key)
            .cloned()
            .unwrap_or(Value::Null)
    });
    let heading = look::column(w, top, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        let a = w.read(acct);
        w.untrack(|w| header(&panel, w, heading, &a));
    });
    status(w, top, "Account status", p.settings.note);
    pending_actions(p, w, top);
    models(p, w, body, acct);
    let actions = section(w, body, "");
    let controls = w.memo(move |w| management_inputs(&w.read(acct)));
    let panel = p.clone();
    w.effect(move |w| {
        let a = w.read(controls);
        w.untrack(|w| manage(&panel, w, actions, &a));
    });
    let display = w.untrack(|w| w.read(acct));
    if text(&display, "route") == "model" {
        let section = section(w, body, "Account name on this computer");
        let input = field(w, section, "Account name", text(&display, "nickname"), 48);
        let actions = buttons(w, section);
        let panel = p.clone();
        action(w, actions, "Save account name", move |w| {
            let name = look::field_text(w, input);
            preference(
                &panel,
                w,
                "AccountName",
                json!({"account":text(&display,"id"),"name":name}),
                "Account name saved.",
            );
        });
    }
    replace_key(p, w, body, acct);
    let program = w.signal(Arc::new(Value::Null));
    let panel = p.clone();
    let harness = w.memo(move |w| {
        let a = w.read(acct);
        (text(&a, "route") == "harness").then(|| owner(&panel, w, &a))
    });
    let signing = look::column(w, body, 8.);
    only_when(w, signing, move |w| w.read(harness).is_some());
    let panel = p.clone();
    w.effect(move |w| {
        let Some(record) = w.read(harness) else {
            return;
        };
        w.untrack(|w| agent_program(&panel, w, signing, &record, program));
    });
    let panel = p.clone();
    closed_named(
        w,
        body,
        "Advanced",
        "Advanced for this account",
        move |w, details| {
            advanced(w, details, acct);
            program_fields(&panel, w, body, harness, program);
        },
    );
}

fn agent_program(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    record: &str,
    program: Signal<Arc<Value>>,
) {
    w.set(program, Arc::new(Value::Null));
    let note = p.settings.note;
    watch(p, w, record, true, move |w, reply| match reply {
        Ok(s) => w.set(program, Arc::new(s.visible.clone())),
        Err(e) => w.set(note, e),
    });
    let info = look::column(w, parent, 8.);
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let s = w.get(program);
        w.untrack(|w| agent::info(&panel, w, info, &rec, &s));
    });
    agent::terminal(w, parent, program);
}

fn header(p: &Rc<Panel>, w: &mut World, head: NodeIdx, a: &Value) {
    if a.is_null() {
        title(w, head, "Account");
        note(w, head, "This account is no longer listed.");
        return;
    }
    title(w, head, &account_label(a));
    let state_row = words_and_buttons(w, head);
    let mut shown = state(a);
    let at = clock(text(a, "checked_at"));
    if !at.is_empty() && text(a, "state") != "answered" {
        shown = format!("{shown} · last checked {at}");
    }
    let n = w.label(
        state_row,
        lince_content::style::LayoutStyle::default(),
        look::text(look::BODY, super::parts::SECONDARY),
        &shown,
    );
    super::parts::readable(w, n, &shown);
    let panel = p.clone();
    let account = a.clone();
    let steps = super::parts::trailing(w, state_row);
    action(w, steps, "Check", move |w| {
        operation(&panel, w, &account, "check")
    });
    let detail: Arc<str> = text(a, "detail").into();
    if !detail.is_empty() {
        let n = look::paragraph(w, head, look::SMALL, super::parts::SECONDARY, &detail);
        let live = p.settings.note;
        only_when(w, n, move |w| w.get(live) != detail);
    }
}

fn facts(m: &Value) -> String {
    if m["manual"] == true {
        return "Entered manually · availability unverified".into();
    }
    let mut out = Vec::new();
    let (name, id) = (text(m, "name"), text(m, "id"));
    if !name.is_empty() && !id.is_empty() && name != id {
        out.push(id.to_owned());
    }
    match text(m, "tools") {
        "supported" => out.push("can use the workspace".into()),
        "unsupported" => out.push("cannot use the workspace".into()),
        _ => (),
    }
    let levels: Vec<&str> = array(&m["reasoning"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if !levels.is_empty() {
        out.push(format!("thinking {}", levels.join(", ")));
    }
    if m["fast"] == true {
        out.push("fast available".into());
    }
    if let Some(bytes) = m["context_bytes"].as_u64() {
        out.push(format!("context ≈{} tokens", bytes / 3));
    }
    out.join(" · ")
}

fn preference(p: &Rc<Panel>, w: &mut World, request: &str, fields: Value, message: &'static str) {
    let panel = p.clone();
    let action = p.settings.begin_provider_action();
    w.set(p.settings.note, "Saving…".into());
    ask(p, w, request, fields, move |w, reply| {
        if let Ok(s) = &reply {
            super::update_accounts(&panel, w, &s.visible["accounts"]);
        }
        if action == panel.settings.provider_action.get() {
            said(w, panel.settings.note, &reply, message);
        }
    });
}

fn models(p: &Rc<Panel>, w: &mut World, body: NodeIdx, acct: Memo<Value>) {
    let s = section(w, body, "Models");
    only_when(w, s, move |w| text(&w.read(acct), "route") == "model");
    let search = hinted(w, s, "Search models", "Search models", 256);
    let catalog = look::column(w, s, 4.);
    w.effect(move |w| {
        let a = w.read(acct);
        w.untrack(|w| {
            let at = clock(text(&a, "catalog_at"));
            if !at.is_empty() {
                let state = if a["catalog_stale"] == true {
                    "Showing the last saved list"
                } else {
                    "Updated"
                };
                let count = model_count(array(&a["models"]).len());
                note(w, catalog, &format!("{count} · {state} {at}"));
            }
        });
    });
    let list = super::parts::list(w, s);
    let panel = p.clone();
    let query = typed(w, search);
    w.effect(move |w| {
        let a = w.read(acct);
        let query = w.read(query);
        w.untrack(|w| model_rows(&panel, w, list, &a, &query));
    });
    let failed = w.memo(move |w| {
        let a = w.read(acct);
        text(&a, "route") == "model" && array(&a["models"]).is_empty()
    });
    let manual = look::column(w, s, 8.);
    only_when(w, manual, move |w| !w.read(failed));
    let panel = p.clone();
    let typed_id = hinted(w, manual, "Unlisted model ID", "Unlisted model ID", 256);
    let actions = buttons(w, manual);
    action(w, actions, "Add model ID", move |w| {
        let model = look::field_text(w, typed_id);
        let a = w.untrack(|w| w.read(acct));
        preference(
            &panel,
            w,
            "ManualModel",
            json!({"account":text(&a,"id"),"model":model}),
            "ID added. Choose it in the model picker. Availability is unverified.",
        );
    });
    let rescue = look::column(w, s, 8.);
    only_when(w, rescue, move |w| w.read(failed));
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(failed) {
            return;
        }
        w.untrack(|w| {
            note(
                w,
                rescue,
                "Try again or enter a model identifier. You can then choose it in Thread details or Settings → Fiotes.",
            );
            let row = buttons(w, rescue);
            let p = panel.clone();
            action(w, row, "Try again", move |w| {
                let a = w.untrack(|w| w.read(acct));
                operation(&p, w, &a, "check");
            });
            let account = w.read(acct);
            let typed = field(w, rescue, "Model identifier", text(&account, "default_model"), 256);
            let p = panel.clone();
            action(w, row, "Type an identifier", move |w| {
                w.set_focus(Some(typed));
                let model = look::field_text(w, typed);
                if model.is_empty() {
                    return;
                }
                let a = w.untrack(|w| w.read(acct));
                mark(&p, w, &a, &model, None, true);
            });
        });
    });
}

fn model_rows(p: &Rc<Panel>, w: &mut World, list: NodeIdx, a: &Value, query: &str) {
    let favorites: Vec<&str> = array(&a["favorites"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let default = text(a, "default_model");
    let manual: Vec<Value> = array(&a["manual_models"])
        .iter()
        .map(|id| json!({"id":id, "name":id, "manual":true}))
        .collect();
    let mut all: Vec<&Value> = array(&a["models"])
        .iter()
        .chain(manual.iter())
        .filter(|m| {
            query.is_empty()
                || text(m, "name").to_lowercase().contains(query)
                || text(m, "id").to_lowercase().contains(query)
        })
        .collect();
    all.sort_by_key(|m| !favorites.contains(&text(m, "id")));
    if all.is_empty() && !array(&a["models"]).is_empty() {
        let said = in_list(w, list);
        note(
            w,
            said,
            "No model matches. Refresh the list or add an ID below.",
        );
        let (panel, account) = (p.clone(), a.clone());
        action(w, said, "Refresh models", move |w| {
            operation(&panel, w, &account, "check")
        });
    }
    for m in all {
        let id = text(m, "id").to_owned();
        let name = match text(m, "name") {
            "" => id.clone(),
            name => name.to_owned(),
        };
        let favorite = favorites.contains(&id.as_str());
        let chosen = id == default;
        let (panel, account, model) = (p.clone(), a.clone(), id.clone());
        let (r, slot) = row(
            w,
            list,
            &Row {
                title: name.clone(),
                detail: facts(m),
                state: if chosen {
                    "Used for new Fiotes".into()
                } else {
                    String::new()
                },
                selected: chosen,
                ..Default::default()
            },
            Some(Rc::new(move |w: &mut World| {
                mark(&panel, w, &account, &model, None, true)
            })),
        );
        look::tip(w, r, "Use for new Fiotes", false);
        let (panel, account) = (p.clone(), a.clone());
        let star = action(
            w,
            slot,
            if favorite { "Unfavorite" } else { "Favorite" },
            move |w| mark(&panel, w, &account, &id, Some(!favorite), false),
        );
        w.semantics(
            star,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::CheckBox,
                name: Some(format!("Favorite {name}").into()),
                checked: Some(favorite),
                ..Default::default()
            },
        );
    }
}

fn mark(
    p: &Rc<Panel>,
    w: &mut World,
    a: &Value,
    model: &str,
    favorite: Option<bool>,
    default: bool,
) {
    let note = p.settings.note;
    let panel = p.clone();
    ask(
        p,
        w,
        "AccountModel",
        json!({"account":text(a,"id"),"model":model,"favorite":favorite,"default":default}),
        move |w, reply| match reply {
            Ok(s) => {
                super::update_accounts(&panel, w, &s.visible["accounts"]);
                if default {
                    w.set(note, "New Fiotes use this model.".into());
                }
            }
            Err(e) => w.set(note, e),
        },
    );
}

fn management_inputs(a: &Value) -> Value {
    if a.is_null() {
        return Value::Null;
    }
    let mut inputs = json!({});
    for key in [
        "id",
        "connection_record",
        "used_by",
        "route",
        "provider",
        "auth_method",
        "endpoint",
    ] {
        inputs[key] = a[key].clone();
    }
    inputs
}

#[test]
fn checking_an_account_keeps_its_actions_until_the_target_changes() {
    let mut account = json!({
        "id":"brisk", "used_by":["design"], "route":"model", "provider":"custom",
        "auth_method":"none", "endpoint":"http://localhost", "state":"ready"
    });
    let before = management_inputs(&account);
    account["checked_at"] = json!("2026-12-20T23:15:30Z");
    account["detail"] = json!("The endpoint listed the model.");
    account["models"] = json!([{"name":"Scripted Brisk"}]);
    assert_eq!(management_inputs(&account), before);
    account["state"] = json!("answered");
    assert_eq!(state(&account).split(',').next(), Some("Answered a test"));
    assert_eq!(management_inputs(&account), before);
    for key in [
        "id",
        "used_by",
        "route",
        "provider",
        "auth_method",
        "endpoint",
    ] {
        let mut changed = account.clone();
        changed[key] = Value::Null;
        assert_ne!(management_inputs(&changed), before, "{key}");
    }
    assert_eq!(management_inputs(&Value::Null), Value::Null);

    account["used_by"] = json!([]);
    account["connection_record"] = json!("original");
    let idle = management_inputs(&account);
    assert_eq!(idle["connection_record"], "original");
    account["connection_record"] = json!("another");
    assert_ne!(management_inputs(&account), idle);
}

fn manage(p: &Rc<Panel>, w: &mut World, body: NodeIdx, a: &Value) {
    if a.is_null() {
        return;
    }
    let used = users(p, w, a);
    if text(a, "route") == "model" {
        let row = buttons(w, body);
        let (panel, account) = (p.clone(), a.clone());
        action(w, row, "Send a test message", move |w| {
            operation(&panel, w, &account, "test")
        });
        note(
            w,
            body,
            "Sends one short message with this account. Your provider may count it.",
        );
    }
    note(
        w,
        body,
        &if used.is_empty() {
            "No Fiote uses this account.".to_owned()
        } else {
            format!("Used by {}.", used.join(", "))
        },
    );
    let row = buttons(w, body);
    if text(a, "provider") == "chatgpt" {
        let (panel, account) = (p.clone(), a.clone());
        action(w, row, "Sign in again", move |w| {
            sign_in(&panel, w, &account)
        });
        let (panel, account) = (p.clone(), a.clone());
        action(w, row, "Log out", move |w| {
            operation(&panel, w, &account, "logout")
        });
    }
    let (panel, account) = (p.clone(), a.clone());
    confirm(w, row, "Remove", move |w| {
        operation(&panel, w, &account, "remove")
    });
}

fn advanced(w: &mut World, body: NodeIdx, acct: Memo<Value>) {
    let known = look::column(w, body, 4.);
    w.effect(move |w| {
        let a = w.read(acct);
        w.untrack(|w| {
            for (caption, key) in [
                ("Endpoint", "endpoint"),
                ("Sign-in method", "auth_label"),
                ("Account", "id"),
            ] {
                let value = line(w, known, caption);
                words(w, value, text(&a, key));
            }
        });
    });
}

fn program_fields(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    harness: Memo<Option<String>>,
    program: Signal<Arc<Value>>,
) {
    let config = w.memo(move |w| w.get(program)["agent"].clone());
    let started = w.memo(move |w| !w.get(program).is_null());
    let panel = p.clone();
    w.effect(move |w| {
        let Some(owner) = w.read(harness) else {
            return;
        };
        if !w.read(started) {
            return;
        }
        let current = w.read(config);
        w.untrack(|w| agent::program(&panel, w, body, &owner, &current));
    });
}

fn connect(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let top = head(w, body);
    let panel = p.clone();
    back(w, top, "Providers", move |w| {
        panel.settings.want.replace(Some(ADD.to_owned()));
        panel.settings.open_provider(w, Providers::List)
    });
    title(w, top, "Connect a provider");
    status(w, top, "Connect status", p.settings.note);
    let found = look::column(w, body, 8.);
    let accounts = p.settings.accounts;
    let here = w.memo(move |w| {
        array(&w.get(accounts)["accounts"])
            .iter()
            .filter(|a| text(a, "state") == "found")
            .cloned()
            .collect::<Vec<Value>>()
    });
    only_when(w, found, move |w| !w.read(here).is_empty());
    let panel = p.clone();
    w.effect(move |w| {
        let here = w.read(here);
        w.untrack(|w| {
            if here.is_empty() {
                return;
            }
            let s = section(w, found, "Found on this computer");
            let rows = super::parts::list(w, s);
            for a in &here {
                let (_, slot) = row(
                    w,
                    rows,
                    &Row {
                        title: account_label(a),
                        detail: text(a, "hint").into(),
                        ..Default::default()
                    },
                    None,
                );
                step(&panel, w, slot, a);
            }
        });
    });
    let chosen = w.signal(None::<Value>);
    let choosing = w.memo(move |w| w.get(chosen).is_none());
    chatgpt(p, w, body, choosing);
    services(p, w, body, chosen);
    let panel = p.clone();
    let row = buttons(w, body);
    let open = action(w, row, MORE, move |w| {
        panel.settings.open_provider(w, Providers::More);
    });
    wanted(p, w, MORE, open);
}

fn chatgpt(p: &Rc<Panel>, w: &mut World, body: NodeIdx, choosing: Memo<bool>) {
    let s = section(w, body, "");
    pending_actions(p, w, s);
    let login = p.settings.login;
    let panel = p.clone();
    w.effect(move |w| {
        if w.get(login).is_some() {
            return;
        }
        let main = w.read(choosing);
        w.untrack(|w| {
            let p = panel.clone();
            let start = move |w: &mut World| {
                resolve(&p, w, |p, w, record, _| {
                    let mut settings = settings_of(p, w, &record);
                    let all = w.peek(p.settings.accounts).unwrap_or_default();
                    let endpoint = array(&all["providers"])
                        .iter()
                        .find(|d| text(d, "id") == "chatgpt")
                        .map(|d| d["endpoint"].clone())
                        .unwrap_or_else(|| "".into());
                    settings["provider"] = "chatgpt".into();
                    settings["auth_method"] = "browser".into();
                    settings["endpoint"] = endpoint;
                    settings["model"] = "".into();
                    settings["account"] = "".into();
                    browser(
                        p,
                        w,
                        "BrowserStart",
                        json!({"record":record,"settings":settings}),
                    );
                });
            };
            if main {
                let row = main_buttons(w, s);
                primary(w, row, "Continue with ChatGPT", start);
            } else {
                let row = buttons(w, s);
                action(w, row, "Continue with ChatGPT", start);
            }
        });
    });
}

fn searchable(d: &Value) -> bool {
    text(d, "id") != "chatgpt"
        && array(&d["auth_methods"])
            .iter()
            .any(|m| text(m, "kind") != "browser")
}

const SHOWN: usize = 8;

fn required_input(
    w: &mut World,
    field: NodeIdx,
    note: Signal<Arc<str>>,
    missing: Arc<str>,
) -> impl Fn(&mut World) -> Option<String> + 'static {
    let edited = w.fields[&field].changed;
    let hint = missing.clone();
    w.effect(move |w| {
        w.track_signal(edited);
        if w.peek(note).as_deref() == Some(hint.as_ref())
            && w.field_text(field).is_some_and(|s| !s.trim().is_empty())
        {
            w.set(note, "".into());
        }
    });
    move |w| {
        let value = look::field_text(w, field);
        if value.trim().is_empty() {
            w.set(note, missing.clone());
            w.focus_field(field);
            None
        } else {
            Some(value)
        }
    }
}

fn services(p: &Rc<Panel>, w: &mut World, body: NodeIdx, chosen: Signal<Option<Value>>) {
    let s = section(w, body, "Services and local models");
    let accounts = p.settings.accounts;
    let count = w.memo(move |w| {
        array(&w.get(accounts)["providers"])
            .iter()
            .filter(|d| searchable(d))
            .count()
    });
    let search = hinted_with(w, s, "Search providers", 256, move |w| {
        match w.read(count) {
            0 => "Search providers".into(),
            n => format!("Search {n} providers, including Ollama").into(),
        }
    });
    let list = super::parts::list(w, s);
    let query = typed(w, search);
    w.effect(move |w| {
        w.read(query);
        w.set(chosen, None);
    });
    only_when(w, list, move |w| !w.read(query).is_empty());
    let results = w.memo(move |w| {
        let query = w.read(query);
        if query.is_empty() {
            return Vec::new();
        }
        array(&w.get(accounts)["providers"])
            .iter()
            .filter(|d| {
                searchable(d)
                    && (service(text(d, "label")).to_lowercase().contains(&query)
                        || text(d, "id").to_lowercase().contains(&query))
            })
            .cloned()
            .collect::<Vec<Value>>()
    });
    look::on_submit(w, search, move |w| {
        let query = w.read(query);
        let matches = w.read(results);
        let pick = if let [only] = matches.as_slice() {
            Some(only)
        } else {
            let mut exact = matches.iter().filter(|d| {
                service(text(d, "label")).to_lowercase() == query
                    || text(d, "id").to_lowercase() == query
            });
            exact.next().filter(|_| exact.next().is_none())
        };
        if let Some(pick) = pick {
            w.set(chosen, Some(pick.clone()));
        }
    });
    w.effect(move |w| {
        let matches = w.read(results);
        let query = w.read(query);
        let picked = w.get(chosen);
        w.untrack(|w| {
            if query.is_empty() {
                return;
            }
            if matches.is_empty() {
                let said = in_list(w, list);
                note(
                    w,
                    said,
                    "No service matches. More ways has a custom endpoint.",
                );
            }
            for d in matches.iter().take(SHOWN) {
                let pick = d.clone();
                row(
                    w,
                    list,
                    &Row {
                        title: service(text(d, "label")),
                        selected: picked.as_ref().is_some_and(|c| c["id"] == d["id"]),
                        ..Default::default()
                    },
                    Some(Rc::new(move |w: &mut World| {
                        w.set(chosen, Some(pick.clone()))
                    })),
                );
            }
            if matches.len() > SHOWN {
                let said = in_list(w, list);
                note(
                    w,
                    said,
                    &format!("{} more. Type more of the name.", matches.len() - SHOWN),
                );
            }
        });
    });
    let form = look::column(w, s, 8.);
    only_when(w, form, move |w| w.get(chosen).is_some());
    let panel = p.clone();
    w.effect(move |w| {
        let Some(d) = w.get(chosen) else { return };
        let owner = panel.clone();
        w.on_cleanup(move |w| {
            let st = &owner.settings;
            if w.peek(st.providers) == Some(Providers::Connect) {
                st.begin_provider_action();
                w.set(st.note, "".into());
            }
        });
        w.untrack(|w| {
            let method = array(&d["auth_methods"])
                .iter()
                .find(|m| text(m, "kind") == "api_key")
                .or_else(|| {
                    array(&d["auth_methods"])
                        .iter()
                        .find(|m| text(m, "kind") == "none")
                })
                .cloned()
                .unwrap_or(Value::Null);
            let name = service(text(&d, "label"));
            let key = (text(&method, "kind") == "api_key").then(|| {
                let value = look::column(w, form, 4.);
                let label = format!("{name} key");
                words(w, value, &label);
                secret(w, value, &label)
            });
            let address = (text(&d, "id") == "ollama").then(|| {
                let value = look::column(w, form, 4.);
                words(w, value, "Ollama server");
                let server = field(w, value, "Ollama server", text(&d, "endpoint"), 4096);
                note(
                    w,
                    form,
                    "Use the server address without /v1. No key needed.",
                );
                server
            });
            let read_key = key.map(|k| {
                required_input(
                    w,
                    k,
                    panel.settings.note,
                    format!("Enter your {name} key to connect.").into(),
                )
            });
            let p = panel.clone();
            let row = main_buttons(w, form);
            let connect = Rc::new(move |w: &mut World| {
                if p.settings.connecting.get() {
                    return;
                }
                let typed = if let Some((k, read)) = key.zip(read_key.as_ref()) {
                    let Some(typed) = read(w) else { return };
                    w.set_field_text(k, "");
                    typed
                } else {
                    String::new()
                };
                let endpoint = address
                    .map(|server| Value::from(look::field_text(w, server)))
                    .unwrap_or_else(|| d["endpoint"].clone());
                connect_with(&p, w, text(&d, "id"), text(&method, "id"), endpoint, typed);
            });
            if let Some(input) = key.or(address) {
                let submit = connect.clone();
                look::on_submit(w, input, move |w| submit(w));
                if w.stage_focus == Some(panel.item) {
                    w.focus_field(input);
                }
            }
            primary(w, row, "Connect", move |w| connect(w));
        });
    });
}

fn connect_with(
    p: &Rc<Panel>,
    w: &mut World,
    provider: &str,
    method: &str,
    endpoint: Value,
    key: String,
) {
    let api_key = (!key.is_empty()).then_some(key);
    let endpoint = match endpoint {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let (provider, method) = (provider.to_owned(), method.to_owned());
    resolve(p, w, move |p, w, record, action| {
        w.set(p.settings.note, "Saving…".into());
        let panel = p.clone();
        ask(
            p,
            w,
            "Connect",
            json!({"record":record,"provider":provider,"auth_method":method,
                "endpoint":endpoint,"api_key":api_key}),
            move |w, reply| connection_result(&panel, w, action, reply),
        );
    });
}

fn connection_result(p: &Rc<Panel>, w: &mut World, action: u64, reply: super::parts::Reply) {
    if let Ok(s) = &reply {
        super::update_accounts(p, w, &s.visible["accounts"]);
    }
    refresh(p, w);
    if p.settings.provider_action.get() != action {
        return;
    }
    p.settings.connecting.set(false);
    said(w, p.settings.note, &reply, "Connected.");
    if reply.is_ok_and(|s| text(&s.visible, "saved").starts_with("Saved")) {
        connected(p, w);
    }
}

const MORE: &str = "More ways";
const PROGRAM: &str = "Another agent program";

pub(super) fn back_to_connect(p: &Panel, w: &mut World) {
    p.settings.want.replace(Some(MORE.into()));
    p.settings.open_provider(w, Providers::Connect);
}

pub(super) fn back_to_more(p: &Panel, w: &mut World) {
    p.settings.want.replace(Some(PROGRAM.into()));
    p.settings.open_provider(w, Providers::More);
}

fn more(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let top = head(w, body);
    let panel = p.clone();
    back(w, top, "Connect a provider", move |w| {
        back_to_connect(&panel, w)
    });
    title(w, top, MORE);
    status(w, top, "Connect status", p.settings.note);
    let s = section(w, body, "Custom endpoint");
    let value = line(w, s, "Endpoint");
    let endpoint = field(w, value, "Endpoint", "", 4096);
    let value = line(w, s, "Key");
    let key = secret(w, value, "Endpoint key");
    note(
        w,
        s,
        "Use the OpenAI-compatible base URL, including /v1 if required. Leave the key empty when the endpoint needs none.",
    );
    let read_url = required_input(
        w,
        endpoint,
        p.settings.note,
        "Enter the endpoint URL first.".into(),
    );
    let panel = p.clone();
    let row = buttons(w, s);
    action(w, row, "Connect endpoint", move |w| {
        if panel.settings.connecting.get() {
            return;
        }
        let Some(url) = read_url(w) else { return };
        let all = w.untrack(|w| w.get(panel.settings.accounts));
        let typed = look::field_text(w, key);
        w.set_field_text(key, "");
        let Some((provider, method)) = array(&all["providers"]).iter().find_map(|d| {
            if text(d, "id") != "openai" {
                return None;
            }
            let wanted = if typed.is_empty() { "none" } else { "api_key" };
            array(&d["auth_methods"])
                .iter()
                .find(|m| text(m, "kind") == wanted)
                .map(|m| (text(d, "id").to_owned(), text(m, "id").to_owned()))
        }) else {
            w.set(
                panel.settings.note,
                "The OpenAI-compatible connection is unavailable.".into(),
            );
            return;
        };
        connect_with(&panel, w, &provider, &method, url.into(), typed);
    });
    let panel = p.clone();
    let row = buttons(w, body);
    let open = action(w, row, PROGRAM, move |w| {
        panel.settings.open_provider(w, Providers::Program);
    });
    wanted(p, w, PROGRAM, open);
    let s = section(w, body, "Outside app");
    note(
        w,
        s,
        "An outside app works with a thread through the link and token in that thread's details.",
    );
    let panel = p.clone();
    let row = buttons(w, s);
    action(w, row, "Use an outside app", move |w| {
        let record = target(&panel, w);
        profile(
            &panel,
            w,
            &record,
            json!({"id":"outside-app","name":"Outside app","connection":{"route":"external"}}),
        );
    });
    super::advanced::programs(p, w, body);
}

fn program(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let top = head(w, body);
    let panel = p.clone();
    back(w, top, MORE, move |w| back_to_more(&panel, w));
    title(w, top, PROGRAM);
    note(
        w,
        top,
        "Choose an ACP agent you trust. It runs on this computer with its own sign-in. Enter the full path to its working folder.",
    );
    status(w, top, "Agent status", p.settings.note);
    let record = target(p, w);
    agent::new_program(p, w, body, &record);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::test_stage;
    use lince_content::rows::Role;

    fn service_stage(size: [f32; 2]) -> (lince_content::harness::StageDouble, Rc<Panel>) {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let stage =
            test_stage(
                size,
                Rc::new(move |w, item, root| {
                    let p = Panel::new(w, item, "design", "", "");
                    w.set(p.settings.providers, Providers::Connect);
                    w.set(p.settings.accounts, Arc::new(json!({"providers":[
                    {"id":"ollama","label":"Ollama","auth_methods":[{"kind":"none"}]},
                    {"id":"cloud","label":"Ollama Cloud","auth_methods":[{"kind":"api_key"}]}
                ]})));
                    show(&p, w, root);
                    assert!(mounted.set(p).is_ok());
                }),
            );
        (stage, host.get().unwrap().clone())
    }

    fn calls(w: &World) -> Vec<(lince_content::bus::MutationId, Value)> {
        w.store
            .out
            .iter()
            .filter_map(|request| {
                let lince_content::bus::Request::Run { spec, id, .. } = request else {
                    return None;
                };
                let request =
                    serde_json::from_str(spec.strip_prefix(crate::session::PREFIX)?).ok()?;
                Some((*id, request))
            })
            .collect()
    }

    fn answer(w: &mut World, id: lince_content::bus::MutationId, visible: Value) {
        use lince_content::bus::{Body, Envelope, Receipt, Reply};
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Ok(Some(Reply::new(Arc::new(crate::session::Status {
                    visible,
                    tokens: BTreeMap::new(),
                })))),
            }),
        });
    }

    #[test]
    fn immediate_chatgpt_sign_in_waits_for_a_live_target_and_never_retargets_a_missing_fiote() {
        for wanted in ["", "gone", "design"] {
            let (mut stage, panel) = service_stage([880., 660.]);
            panel.record.borrow_mut().clear();
            if !wanted.is_empty() {
                panel.settings.for_fiote.replace(Some(wanted.into()));
            }
            stage.click(Role::Button, "Continue with ChatGPT").unwrap();
            stage.click(Role::Button, "Continue with ChatGPT").unwrap();
            let asks = calls(stage.w());
            assert!(!asks.iter().any(|(_, r)| r.get("BrowserStart").is_some()));
            let mut requests = asks.iter().filter(|(_, r)| r == "Directory");
            let (id, _) = requests.next().unwrap();
            assert!(requests.next().is_none());
            answer(
                stage.w(),
                *id,
                json!({"record":"root","fiotes":[{"record":"design"},{"record":"root"}]}),
            );
            stage.pump();
            let asks = calls(stage.w());
            let starts = asks
                .iter()
                .filter_map(|(_, r)| r.get("BrowserStart"))
                .collect::<Vec<_>>();
            if wanted == "gone" {
                assert!(starts.is_empty());
                assert!(!panel.settings.connecting.get());
                assert!(
                    stage
                        .w()
                        .peek(panel.settings.note)
                        .unwrap()
                        .contains("no longer available")
                );
            } else {
                assert_eq!(starts.len(), 1);
                assert_eq!(
                    starts[0]["record"],
                    if wanted.is_empty() { "root" } else { wanted }
                );
                assert_eq!(starts[0]["settings"]["provider"], "chatgpt");
            }
        }
    }

    #[test]
    fn leaving_connect_during_discovery_does_not_start_sign_in() {
        let (mut stage, panel) = service_stage([880., 660.]);
        stage.click(Role::Button, "Continue with ChatGPT").unwrap();
        let (id, _) = calls(stage.w())
            .into_iter()
            .find(|(_, r)| r == "Directory")
            .unwrap();
        stage.w().set(panel.settings.providers, Providers::List);
        stage.pump();
        answer(
            stage.w(),
            id,
            json!({"record":"design","fiotes":[{"record":"design"}]}),
        );
        stage.pump();
        assert!(
            !calls(stage.w())
                .iter()
                .any(|(_, r)| r.get("BrowserStart").is_some())
        );
    }

    #[test]
    fn dismissed_login_cancels_only_the_abandoned_attempt_without_opening_its_link() {
        let (mut stage, panel) = service_stage([880., 660.]);
        stage.w().set_ext(Rc::new(Browser(Rc::new(|_, _, _| {
            panic!("stale sign-in opened")
        }))));
        stage.click(Role::Button, "Continue with ChatGPT").unwrap();
        let (id, _) = calls(stage.w())
            .into_iter()
            .find(|(_, r)| r == "Directory")
            .unwrap();
        answer(
            stage.w(),
            id,
            json!({"record":"design","fiotes":[{"record":"design"}]}),
        );
        stage.pump();
        let (id, _) = calls(stage.w())
            .into_iter()
            .find(|(_, r)| r.get("BrowserStart").is_some())
            .unwrap();
        stage.w().set(panel.settings.providers, Providers::List);
        stage.pump();
        stage.w().set(
            panel.settings.login,
            Some(Login {
                record: "design".into(),
                attempt: "new".into(),
                url: "https://example.invalid/new".into(),
            }),
        );
        stage.w().set(panel.settings.note, "New sign-in".into());
        answer(
            stage.w(),
            id,
            json!({"record":"design","login_url":"https://example.invalid/old","login_attempt":"old","login_pending":true}),
        );
        stage.pump();
        let cancellations = calls(stage.w())
            .into_iter()
            .filter(|(_, r)| r.get("BrowserCancel").is_some())
            .collect::<Vec<_>>();
        assert_eq!(cancellations.len(), 1);
        assert_eq!(
            cancellations[0].1,
            json!({"BrowserCancel":{"record":"design","attempt":"old"}})
        );
        assert_eq!(
            stage
                .w()
                .peek(panel.settings.login)
                .flatten()
                .unwrap()
                .attempt,
            "new"
        );
        assert_eq!(
            stage.w().peek(panel.settings.note).as_deref(),
            Some("New sign-in")
        );
    }

    #[test]
    fn pending_sign_in_can_be_reopened_or_copied_only_while_active() {
        let (mut stage, panel) = service_stage([680., 520.]);
        let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
        let calls = opened.clone();
        stage.w().set_ext(Rc::new(Browser(Rc::new(move |_, url, _| {
            calls.borrow_mut().push(url.to_owned());
        }))));
        stage.w().set(panel.settings.providers, Providers::List);
        stage.pump();
        assert!(stage.find(Role::Button, "Copy link").is_none());

        let link = "https://example.invalid/login?state=test&step=1";
        let login = panel.settings.login;
        stage.w().set(
            login,
            Some(Login {
                record: "design".into(),
                attempt: "attempt-a".into(),
                url: link.into(),
            }),
        );
        stage.pump();
        for label in ["Add", "Open again", "Copy link"] {
            let n = stage.find(Role::Button, label).unwrap();
            let w = &stage.c.w;
            let visual = w.styles.v(w.rows.vstyle[n as usize]);
            assert_ne!(
                visual.fill, 0,
                "{label} needs a visible background before hover"
            );
            assert_ne!(visual.border, 0., "{label} needs an edge");
        }
        stage.click(Role::Button, "Open again").unwrap();
        stage.pump();
        assert_eq!(opened.borrow().as_slice(), [link]);
        stage.click(Role::Button, "Copy link").unwrap();
        stage.pump();
        assert!(stage.w().selections.values().any(|s| s.as_ref() == link));
        assert!(stage.find(Role::Button, "Cancel").is_some());

        stage.w().set(login, None);
        stage.pump();
        for action in ["Open again", "Copy link", "Cancel"] {
            assert!(stage.find(Role::Button, action).is_none(), "{action}");
        }
    }

    #[test]
    fn a_short_form_discards_a_submitted_key_and_accepts_a_retry() {
        let (mut stage, panel) = service_stage([420., 520.]);
        let search = stage.find(Role::TextInput, "Search providers").unwrap();
        stage.click(Role::TextInput, "Search providers").unwrap();
        stage.w().set_field_text(search, "cloud");
        stage.pump();
        stage.press(lince_content::text::keys::keysym::RETURN);
        stage.pump();
        let key = stage.find(Role::TextInput, "Ollama Cloud key").unwrap();
        assert_eq!(stage.w().focus.map(|f| f.1), Some(key));
        assert!(stage.w().rows.semantics[&key].secret);
        assert!(!panel.settings.connecting.get());
        for blank in ["", "   "] {
            stage.w().set_field_text(key, blank);
            stage.press(lince_content::text::keys::keysym::RETURN);
            stage.pump();
            assert!(!panel.settings.connecting.get());
            assert_eq!(stage.w().focus.map(|f| f.1), Some(key));
            assert_eq!(
                stage.w().peek(panel.settings.note).as_deref(),
                Some("Enter your Ollama Cloud key to connect.")
            );
        }
        stage.w().set_field_text(key, "first-draft");
        stage.pump();
        assert_eq!(stage.w().peek(panel.settings.note).as_deref(), Some(""));
        assert_eq!(stage.w().focus.map(|f| f.1), Some(key));
        stage.press(lince_content::text::keys::keysym::RETURN);
        stage.pump();
        assert_eq!(stage.w().field_text(key), Some(""));
        let action = panel.settings.provider_action.get();
        assert!(panel.settings.connecting.get());
        connection_result(&panel, stage.w(), action, Err("Check your key.".into()));
        stage.pump();
        assert!(!panel.settings.connecting.get());
        stage.w().set_field_text(key, "second-draft");
        stage.pump();
        assert_eq!(
            stage.w().peek(panel.settings.note).as_deref(),
            Some("Check your key.")
        );
        stage.click(Role::Button, "Connect").unwrap();
        stage.pump();
        assert_ne!(panel.settings.provider_action.get(), action);
        assert!(panel.settings.connecting.get());
        assert_eq!(stage.w().field_text(key), Some(""));
    }

    #[test]
    fn a_late_connection_cannot_replace_the_next_service_or_its_input() {
        let (mut stage, panel) = service_stage([880., 660.]);
        let search = stage.find(Role::TextInput, "Search providers").unwrap();
        stage.click(Role::TextInput, "Search providers").unwrap();
        stage.w().set_field_text(search, "ollam");
        stage.pump();
        stage.press(lince_content::text::keys::keysym::RETURN);
        stage.pump();
        assert!(stage.find(Role::TextInput, "Ollama server").is_none());
        assert!(stage.find(Role::TextInput, "Ollama Cloud key").is_none());
        stage.w().set_field_text(search, "ollama");
        stage.pump();
        stage.press(lince_content::text::keys::keysym::RETURN);
        stage.pump();
        let server = stage.find(Role::TextInput, "Ollama server").unwrap();
        assert_eq!(stage.w().focus.map(|f| f.1), Some(server));
        assert!(stage.find(Role::Label, "Ollama server").is_some());
        let connect = stage.find(Role::Button, "Connect").unwrap();
        let browser = stage.find(Role::Button, "Continue with ChatGPT").unwrap();
        let w = stage.w();
        let theme = w.theme_of(w.rows.item[connect as usize]);
        let primary = w.styles.v(w.rows.vstyle[connect as usize]);
        let secondary = w.styles.v(w.rows.vstyle[browser as usize]);
        assert!(primary.border > 0. && secondary.border > 0.);
        use lince_controls::theme::Token;
        let tint =
            |strength| theme.colour(look::mixed(Token::SandBackground, Token::Accent, strength));
        assert_eq!(primary.fill, tint(4));
        assert_eq!(primary.border_colour, tint(7));
        assert_eq!(secondary.fill, theme.colour(crate::session::CONTROL));
        assert_eq!(
            secondary.border_colour,
            theme.colour(crate::session::QUIET_EDGE)
        );
        assert_ne!(secondary.border_colour, primary.border_colour);
        stage.press(lince_content::text::keys::keysym::RETURN);
        stage.pump();
        let action = panel.settings.provider_action.get();
        assert!(panel.settings.connecting.get());
        stage.press(lince_content::text::keys::keysym::RETURN);
        stage.click(Role::Button, "Connect").unwrap();
        stage.pump();
        assert_eq!(panel.settings.provider_action.get(), action);
        let status = stage.find(Role::Label, "Connect status").unwrap();
        assert_eq!(stage.w().rows.text[&status].text.as_ref(), "Saving…");
        stage.click(Role::Button, "Ollama Cloud").unwrap();
        stage.pump();
        let key = stage.find(Role::TextInput, "Ollama Cloud key").unwrap();
        assert!(!panel.settings.connecting.get());
        assert_eq!(stage.w().focus.map(|f| f.1), Some(key));
        assert!(stage.find(Role::Label, "Ollama Cloud key").is_some());
        assert!(stage.find(Role::Label, "Ollama server").is_none());
        stage.w().set_field_text(key, "draft");
        let saved = crate::session::Status {
            visible: json!({"saved":"Saved.","accounts":[{"id":"local"}]}),
            tokens: BTreeMap::new(),
        };
        for reply in [Err("No models".into()), Ok(Arc::new(saved))] {
            connection_result(&panel, stage.w(), action, reply);
            stage.pump();
            assert_eq!(stage.w().rows.text[&status].text.as_ref(), "");
            assert_eq!(
                stage.w().rows.parent[status as usize],
                lince_content::rows::NIL
            );
            assert_eq!(stage.w().field_text(key), Some("draft"));
        }
        assert_eq!(stage.w().peek(panel.accounts).unwrap()[0]["id"], "local");
        stage.click(Role::Button, "Ollama").unwrap();
        stage.pump();
        stage.click(Role::Button, "Ollama Cloud").unwrap();
        stage.pump();
        let reopened = stage.find(Role::TextInput, "Ollama Cloud key").unwrap();
        assert_eq!(stage.w().field_text(reopened), Some(""));
    }

    #[test]
    fn a_short_castle_can_reach_the_agent_form_and_leave_it_without_sharing_drafts() {
        let (mut stage, panel) = service_stage([420., 520.]);
        stage.w().set(panel.settings.providers, Providers::More);
        stage.pump();
        let enter = |stage: &mut lince_content::harness::StageDouble| {
            stage.click(Role::Button, PROGRAM).unwrap();
            stage.pump();
            assert_eq!(stage.w().peek(panel.settings.note).as_deref(), Some(""));
            let executable = stage.find(Role::TextInput, "Agent executable").unwrap();
            assert_eq!(stage.w().field_text(executable), Some(""));
            executable
        };
        stage.click(Role::Button, "Connect endpoint").unwrap();
        stage.pump();
        let status = stage.find(Role::Label, "Connect status").unwrap();
        assert_eq!(
            stage.w().rows.text[&status].text.as_ref(),
            "Enter the endpoint URL first."
        );
        let endpoint = stage.find(Role::TextInput, "Endpoint").unwrap();
        assert_eq!(stage.w().focus.map(|f| f.1), Some(endpoint));
        stage
            .w()
            .set_field_text(endpoint, "http://127.0.0.1:11434/v1");
        stage.pump();
        assert_eq!(
            stage.w().rows.parent[status as usize],
            lince_content::rows::NIL
        );
        assert_eq!(stage.w().focus.map(|f| f.1), Some(endpoint));
        stage.w().set_field_text(endpoint, "");
        stage.click(Role::Button, "Connect endpoint").unwrap();
        stage.pump();
        assert_eq!(
            stage.w().rows.text[&status].text.as_ref(),
            "Enter the endpoint URL first."
        );
        let executable = enter(&mut stage);
        stage.click(Role::Button, "Save agent").unwrap();
        stage.pump();
        let status = stage.find(Role::Label, "Agent status").unwrap();
        assert_eq!(
            stage.w().rows.text[&status].text.as_ref(),
            "Enter the agent executable."
        );
        stage.w().set_field_text(executable, "temporary");
        stage.click(Role::Button, "Back to more ways").unwrap();
        stage.pump();
        assert_eq!(stage.w().peek(panel.settings.note).as_deref(), Some(""));
        let opener = stage.find(Role::Button, PROGRAM).unwrap();
        assert_eq!(stage.w().focus.map(|f| f.1), Some(opener));
        assert!(stage.find(Role::TextInput, "Agent executable").is_none());
        stage.press(lince_content::text::keys::keysym::RETURN);
        let executable = stage.find(Role::TextInput, "Agent executable").unwrap();
        assert_eq!(stage.w().field_text(executable), Some(""));
    }
}
