//! Providers (Fiote.md "Providers"): every account in one list, each with its state in the
//! shared words and at most one button, the next step; Connect a provider; one account's page.
use super::parts::{
    Row, action, array, ask, back, buttons, clock, closed, closed_named, confirm, empty, field,
    line, list_keys, note, primary, row, scroll, secret, section, status, text, title, wanted,
    watch, words,
};
use super::{
    ADD, Providers, account_label, connected, names, profile, refresh, said, settings_of, target,
};
use crate::session::{Browser, Panel, agent};
use lince_content::{
    reactive::{Memo, RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, sync::Arc};

pub(super) fn show(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    let body = scroll(w, page);
    refresh(p, w);
    let panel = p.clone();
    w.effect(move |w| {
        let which = w.get(panel.settings.providers);
        w.untrack(|w| match which {
            Providers::List => list(&panel, w, body),
            Providers::Connect => connect(&panel, w, body),
            Providers::Account(id) => account(&panel, w, body, &id),
        });
    });
}

/// An account's state in the shared words.
fn state(a: &Value) -> String {
    match text(a, "state") {
        "found" => "Found here".into(),
        "pending" => "Finish in your browser".into(),
        "sign-in-again" => "Sign in again".into(),
        "plan-unavailable" => "Signed in, plan not available".into(),
        "unreachable" => "Not reachable".into(),
        "answered" => match clock(text(a, "checked_at")).as_str() {
            "" => "Answered a test".into(),
            at => format!("Answered a test, {at}"),
        },
        "ready" => match (text(a, "route"), text(a, "auth_method")) {
            ("harness" | "external", _) => "Ready".into(),
            (_, "browser") => "Signed in".into(),
            (_, "none") => "No key needed".into(),
            _ => "Key saved".into(),
        },
        other => other.into(),
    }
}

/// The Fiotes that use an account, by name.
fn users(p: &Panel, w: &mut World, a: &Value) -> Vec<String> {
    let names = names(p, w);
    array(&a["used_by"])
        .iter()
        .filter_map(Value::as_str)
        .map(|r| names.get(r).cloned().unwrap_or_else(|| r.to_owned()))
        .collect()
}

/// The Fiote an account's requests go through: the first that uses it, else the one in use.
fn owner(p: &Panel, w: &mut World, a: &Value) -> String {
    array(&a["used_by"])
        .iter()
        .filter_map(Value::as_str)
        .next()
        .map(str::to_owned)
        .unwrap_or_else(|| target(p, w))
}

fn detail(p: &Panel, w: &mut World, a: &Value) -> String {
    let used = users(p, w, a);
    let mut parts = vec![text(a, "hint").to_owned()];
    if !used.is_empty() {
        parts.push(format!("used by {}", used.join(", ")));
    }
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}

/// The one button an account row has: its next step, none when it is healthy.
fn step(p: &Rc<Panel>, w: &mut World, slot: NodeIdx, a: &Value) {
    let a = a.clone();
    let panel = p.clone();
    let now = text(&a, "state").to_owned();
    match now.as_str() {
        "found" => {
            primary(w, slot, "Use it", move |w| use_account(&panel, w, &a));
        }
        "pending" => {
            action(w, slot, "Cancel", move |w| cancel(&panel, w, &a));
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
    let panel = p.clone();
    let accounts = p.settings.accounts;
    w.effect(move |w| {
        let all = w.get(accounts);
        w.untrack(|w| rows(&panel, w, body, &all));
    });
}

fn rows(p: &Rc<Panel>, w: &mut World, body: NodeIdx, all: &Value) {
    let head = look::row(w, body, 8.);
    let name = title(w, head, "Providers");
    w.set_layout(
        name,
        lince_content::style::LayoutStyle::default().w(lince_content::style::Sizing::Fill(1.)),
    );
    status(w, body, "Providers status", p.settings.note);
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
                w.set(panel.settings.providers, Providers::Account(id.clone()))
            })
        }
    };
    if mine.is_empty() && found.is_empty() {
        let slot = empty(w, body, "No provider is connected yet.");
        let panel = p.clone();
        let add = primary(w, slot, "Add", move |w| {
            w.set(panel.settings.providers, Providers::Connect)
        });
        wanted(p, w, ADD, add);
        return;
    }
    let panel = p.clone();
    let add = action(w, head, "Add", move |w| {
        w.set(panel.settings.providers, Providers::Connect)
    });
    wanted(p, w, ADD, add);
    let list = look::column(w, body, 2.);
    let opener = open(p);
    let mut keys = Vec::new();
    for a in &mine {
        let shown = Row {
            title: account_label(a).into(),
            detail: detail(p, w, a),
            state: state(a),
            ..Default::default()
        };
        let id = text(a, "id").to_owned();
        let r = row(w, list, &shown, Some(opener(id.clone())));
        step(p, w, r, a);
        keys.push((id, r));
    }
    list_keys(p, w, keys);
    if !found.is_empty() {
        let s = section(w, body, "Found on this computer");
        for a in &found {
            let r = row(
                w,
                s,
                &Row {
                    title: account_label(a).into(),
                    detail: text(a, "hint").into(),
                    ..Default::default()
                },
                None,
            );
            step(p, w, r, a);
        }
    }
}

/// "Use it": the Fiote in use takes this account and a model it offers.
fn use_account(p: &Rc<Panel>, w: &mut World, a: &Value) {
    let record = target(p, w);
    let note = p.settings.note;
    if record.is_empty() {
        w.set(note, "Add a Fiote first, then connect it.".into());
        return;
    }
    // No model: the Cell keeps the Fiote's own when the account offers it, else takes the
    // account's default or its first.
    w.set(note, "Saving…".into());
    let panel = p.clone();
    ask(
        p,
        w,
        "UseAccount",
        json!({"record":record,"account":text(a,"id"),"model":""}),
        move |w, reply| {
            said(w, note, &reply, "Connected.");
            refresh(&panel, w);
            if reply.is_ok_and(|s| text(&s.visible, "saved").starts_with("Saved")) {
                connected(&panel, w);
            }
        },
    );
}

fn cancel(p: &Rc<Panel>, w: &mut World, a: &Value) {
    let record = owner(p, w, a);
    let note = p.settings.note;
    let login = p.settings.login;
    let panel = p.clone();
    ask(
        p,
        w,
        "BrowserCancel",
        json!({"record":record}),
        move |w, reply| {
            w.set(login, None);
            said(w, note, &reply, "Sign-in cancelled.");
            refresh(&panel, w);
        },
    );
}

/// Starts a browser sign-in for `record` with `settings` and opens the page to finish it.
fn browser(p: &Rc<Panel>, w: &mut World, record: String, settings: Value) {
    let note = p.settings.note;
    if record.is_empty() {
        w.set(note, "Add a Fiote first, then connect it.".into());
        return;
    }
    let login = p.settings.login;
    let panel = p.clone();
    w.set(note, "Opening your browser…".into());
    ask(
        p,
        w,
        "BrowserStart",
        json!({"record":record,"settings":settings}),
        move |w, reply| match reply {
            Ok(s) => {
                let url = text(&s.visible, "login_url").to_owned();
                w.set(login, Some((record, url.clone())));
                w.set(note, "Finish in your browser.".into());
                if let Some(open) = w.ext::<Browser>()
                    && !url.is_empty()
                {
                    (open.0)(w, &url, note);
                }
                refresh(&panel, w);
            }
            Err(e) => w.set(note, e),
        },
    );
}

fn sign_in(p: &Rc<Panel>, w: &mut World, a: &Value) {
    let record = owner(p, w, a);
    let mut settings = settings_of(p, w, &record);
    for key in ["provider", "auth_method", "endpoint"] {
        settings[key] = a[key].clone();
    }
    browser(p, w, record, settings);
}

/// A Connections operation on an account: check, test, logout or remove.
/// The account a saved connection uses, as the Cell joins accounts: the credential slot of a
/// model, the executable of an agent program.
fn account_of(connection: &Value) -> String {
    match text(connection, "route") {
        "model" => {
            let s = &connection["settings"];
            format!(
                "{}:{}:{}:{}",
                text(s, "provider"),
                text(s, "auth_method"),
                text(s, "endpoint"),
                text(s, "account")
            )
        }
        "harness" => format!("harness:{}", text(&connection["config"], "command")),
        other => other.to_owned(),
    }
}

/// Finds the saved connection of account `a` in the Fiote that uses it, then hands `then` that
/// Fiote, the connection's id and whether it is the Fiote's connection now.
fn saved(
    p: &Rc<Panel>,
    w: &mut World,
    a: &Value,
    then: impl FnOnce(&mut World, String, String, bool) + 'static,
) {
    let record = owner(p, w, a);
    let account = text(a, "id").to_owned();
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
                Err(e) => w.set(note, e),
            }
        },
    );
}

/// Check, test, log out or remove: on the account's saved connection. Removing the connection a
/// Fiote uses disconnects that Fiote first.
fn operation(p: &Rc<Panel>, w: &mut World, a: &Value, op: &'static str) {
    let note = p.settings.note;
    let panel = p.clone();
    w.set(note, "Waiting for the provider…".into());
    saved(p, w, a, move |w, record, id, active| {
        if op != "remove" || !active {
            on_connection(&panel, w, record, id, op);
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
                Ok(_) => on_connection(&panel, w, record, id, op),
                Err(e) => w.set(note, e),
            },
        );
    });
}

/// Sends `op` on saved connection `id` of Fiote `record` and says what it answered.
fn on_connection(p: &Rc<Panel>, w: &mut World, record: String, id: String, op: &'static str) {
    let note = p.settings.note;
    let panel = p.clone();
    ask(
        p,
        w,
        "Connections",
        json!({"record":record,"request":{"operation":op,"id":id}}),
        move |w, reply| {
            let done = match op {
                "check" => "Checked.",
                "test" => "Sent a test message.",
                "logout" => "Logged out.",
                _ => "Removed.",
            };
            let line: Arc<str> = match &reply {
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

/// Replace key: the account's saved connection takes a new key. An empty key keeps the saved
/// one.
fn replace_key(p: &Rc<Panel>, w: &mut World, body: NodeIdx, acct: Memo<Value>) {
    let keyed = w.memo(move |w| {
        let a = w.read(acct);
        text(&a, "route") == "model" && !matches!(text(&a, "auth_method"), "" | "browser" | "none")
    });
    let host = look::column(w, body, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(keyed) {
            return;
        }
        w.untrack(|w| {
            let label = account_label(&w.read(acct)).to_owned();
            let value = line(w, host, "Key");
            let key = secret(w, value, &format!("{label} key"));
            let p = panel.clone();
            action(w, value, "Replace key", move |w| {
                let typed = look::field_text(w, key);
                let note = p.settings.note;
                if typed.is_empty() {
                    w.set(note, "Type the new key. An empty key keeps the saved one.".into());
                    return;
                }
                w.set_field_text(key, "");
                let a = w.untrack(|w| w.read(acct));
                let asking = p.clone();
                saved(&p, w, &a, move |w, record, id, _| {
                    let after = asking.clone();
                    ask(
                        &asking,
                        w,
                        "Connections",
                        json!({"record":record,"request":{"operation":"select","id":id,"api_key":typed}}),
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
    w.set(p.settings.beside, Arc::new(BTreeMap::new()));
    let (panel, opener) = (p.clone(), id.to_owned());
    back(w, body, "Providers", move |w| {
        // The list gives the keyboard back to this account's row.
        panel.settings.want.replace(Some(opener.clone()));
        w.set(panel.settings.providers, Providers::List)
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
    let head = look::column(w, body, 4.);
    let panel = p.clone();
    w.effect(move |w| {
        let a = w.read(acct);
        w.untrack(|w| header(&panel, w, head, &a));
    });
    status(w, body, "Account status", p.settings.note);
    models(p, w, body, acct);
    let actions = section(w, body, "");
    let panel = p.clone();
    w.effect(move |w| {
        let a = w.read(acct);
        w.untrack(|w| manage(&panel, w, actions, &a));
    });
    replace_key(p, w, body, acct);
    // An agent program: its sign-in, check and choices, with its private terminal in place.
    let program = w.signal(Arc::new(Value::Null));
    let panel = p.clone();
    let harness = w.memo(move |w| {
        let a = w.read(acct);
        (text(&a, "route") == "harness").then(|| owner(&panel, w, &a))
    });
    let signing = look::column(w, body, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        let Some(record) = w.read(harness) else {
            return;
        };
        w.untrack(|w| agent_program(&panel, w, signing, &record, program));
    });
    let panel = p.clone();
    closed_named(w, body, "Advanced", "Advanced for this account", move |w, body| {
        advanced(&panel, w, body, acct, harness, program)
    });
}

/// An agent program's sign-in, check and choices; its choices load as the page opens.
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
    let stored = w.memo(move |w| w.get(program)["agent"].clone());
    let (panel, rec, loaded) = (p.clone(), record.to_owned(), Cell::new(false));
    w.effect(move |w| {
        let current = w.read(stored);
        if current.is_object() && !loaded.replace(true) {
            w.untrack(|w| agent::load(&panel, w, &rec, &current));
        }
    });
}

fn header(p: &Rc<Panel>, w: &mut World, head: NodeIdx, a: &Value) {
    if a.is_null() {
        title(w, head, "Account");
        note(w, head, "This account is no longer listed.");
        return;
    }
    title(w, head, account_label(a));
    let state_row = look::row(w, head, 8.);
    let mut shown = state(a);
    let at = clock(text(a, "checked_at"));
    if !at.is_empty() && text(a, "state") != "answered" {
        shown = format!("{shown} · last checked {at}");
    }
    words(w, state_row, &shown);
    let panel = p.clone();
    let account = a.clone();
    action(w, state_row, "Check", move |w| {
        operation(&panel, w, &account, "check")
    });
    note(w, head, text(a, "detail"));
}

/// What a model is known to do.
fn facts(m: &Value) -> String {
    let mut out = vec![text(m, "id").to_owned()];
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
        out.push(format!("context {} KiB", bytes / 1024));
    }
    out.join(" · ")
}

fn models(p: &Rc<Panel>, w: &mut World, body: NodeIdx, acct: Memo<Value>) {
    let s = section(w, body, "Models");
    let search = field(w, s, "Search models", "", 256);
    let list = look::column(w, s, 2.);
    let panel = p.clone();
    w.effect(move |w| {
        let a = w.read(acct);
        let query = w
            .field_value(search)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default();
        w.untrack(|w| model_rows(&panel, w, list, &a, &query));
    });
    let failed = w.memo(move |w| {
        let a = w.read(acct);
        // An agent program chooses its own models; a provider account lists them.
        text(&a, "route") == "model" && array(&a["models"]).is_empty()
    });
    let rescue = look::column(w, s, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(failed) {
            return;
        }
        w.untrack(|w| {
            note(
                w,
                rescue,
                "The models could not be listed. The Fiotes keep the model they use.",
            );
            let row = buttons(w, rescue);
            let p = panel.clone();
            action(w, row, "Try again", move |w| {
                let a = w.untrack(|w| w.read(acct));
                operation(&p, w, &a, "check");
            });
            let typed = field(w, rescue, "Model identifier", "", 256);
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
    let mut all: Vec<&Value> = array(&a["models"])
        .iter()
        .filter(|m| {
            query.is_empty()
                || text(m, "name").to_lowercase().contains(query)
                || text(m, "id").to_lowercase().contains(query)
        })
        .collect();
    all.sort_by_key(|m| !favorites.contains(&text(m, "id")));
    if all.is_empty() && !array(&a["models"]).is_empty() {
        note(w, list, "No model matches.");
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
        let r = row(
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
            r,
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

/// Marks a model of an account as a favorite, or as the one new Fiotes use.
fn mark(
    p: &Rc<Panel>,
    w: &mut World,
    a: &Value,
    model: &str,
    favorite: Option<bool>,
    default: bool,
) {
    let note = p.settings.note;
    let accounts = p.settings.accounts;
    ask(
        p,
        w,
        "AccountModel",
        json!({"account":text(a,"id"),"model":model,"favorite":favorite,"default":default}),
        move |w, reply| match reply {
            Ok(s) => {
                let mut all = w.peek(accounts).map(|v| (*v).clone()).unwrap_or_default();
                all["accounts"] = s.visible["accounts"].clone();
                w.set(accounts, Arc::new(all));
                if default {
                    w.set(note, "New Fiotes use this model.".into());
                }
            }
            Err(e) => w.set(note, e),
        },
    );
}

/// Test, sign in again, log out, remove: each names the Fiotes it affects first.
fn manage(p: &Rc<Panel>, w: &mut World, body: NodeIdx, a: &Value) {
    if a.is_null() {
        return;
    }
    let used = users(p, w, a);
    let row = buttons(w, body);
    let (panel, account) = (p.clone(), a.clone());
    action(w, row, "Send a test message", move |w| {
        operation(&panel, w, &account, "test")
    });
    note(
        w,
        body,
        "Sends one short message with this account; your provider may count it.",
    );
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
    if text(a, "auth_method") == "browser" || text(a, "provider") == "chatgpt" {
        let (panel, account) = (p.clone(), a.clone());
        action(w, row, "Sign in again", move |w| {
            sign_in(&panel, w, &account)
        });
    }
    if text(a, "route") == "model" {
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

fn advanced(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    acct: Memo<Value>,
    harness: Memo<Option<String>>,
    program: Signal<Arc<Value>>,
) {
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
    // An agent program's own fields, once its stored program is known.
    let form = look::column(w, body, 8.);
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
        w.untrack(|w| agent::program(&panel, w, form, &owner, &current));
    });
}

/// Connect a provider: what was found here first, then ChatGPT, then a key, then more ways.
fn connect(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let panel = p.clone();
    back(w, body, "Providers", move |w| {
        // The list gives the keyboard back to its Add.
        panel.settings.want.replace(Some(ADD.to_owned()));
        w.set(panel.settings.providers, Providers::List)
    });
    title(w, body, "Connect a provider");
    status(w, body, "Connect status", p.settings.note);
    let found = look::column(w, body, 2.);
    let accounts = p.settings.accounts;
    let panel = p.clone();
    w.effect(move |w| {
        let all = w.get(accounts);
        w.untrack(|w| {
            let here: Vec<&Value> = array(&all["accounts"])
                .iter()
                .filter(|a| text(a, "state") == "found")
                .collect();
            if here.is_empty() {
                return;
            }
            let s = section(w, found, "Found on this computer");
            for a in here {
                let r = row(
                    w,
                    s,
                    &Row {
                        title: account_label(a).into(),
                        detail: text(a, "hint").into(),
                        ..Default::default()
                    },
                    None,
                );
                step(&panel, w, r, a);
            }
        });
    });
    chatgpt(p, w, body);
    keys(p, w, body);
    let panel = p.clone();
    closed(w, body, "More ways", move |w, body| more(&panel, w, body));
}

fn chatgpt(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "");
    let login = p.settings.login;
    let panel = p.clone();
    w.effect(move |w| {
        let pending = w.get(login);
        w.untrack(|w| {
            let Some((record, url)) = pending else {
                let p = panel.clone();
                primary(w, s, "Continue with ChatGPT", move |w| {
                    let record = target(&p, w);
                    let mut settings = settings_of(&p, w, &record);
                    let all = w.untrack(|w| w.get(p.settings.accounts));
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
                    browser(&p, w, record, settings);
                });
                return;
            };
            words(w, s, "Finish in your browser");
            note(w, s, "This page notices by itself when you have signed in.");
            let row = buttons(w, s);
            if let Some(open) = w.ext::<Browser>() {
                let (link, note) = (url.clone(), panel.settings.note);
                action(w, row, "Open again", move |w| (open.0)(w, &link, note));
            }
            let link = url.clone();
            action(w, row, "Copy link", move |w| w.copy_text(&link));
            let p = panel.clone();
            action(w, row, "Cancel", move |w| {
                cancel(&p, w, &json!({"used_by":[record.clone()]}))
            });
        });
    });
}

/// The providers that take a key (or need none), searchable; choosing one asks only what it
/// needs.
fn keys(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "With a key");
    let search = field(w, s, "Search providers", "", 256);
    let list = look::column(w, s, 2.);
    let chosen = w.signal(None::<Value>);
    let accounts = p.settings.accounts;
    w.effect(move |w| {
        let all = w.get(accounts);
        let query = w
            .field_value(search)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default();
        let picked = w.get(chosen);
        w.untrack(|w| {
            for d in array(&all["providers"]).iter().filter(|d| {
                text(d, "id") != "chatgpt"
                    && array(&d["auth_methods"])
                        .iter()
                        .any(|m| text(m, "kind") != "browser")
                    && (query.is_empty() || text(d, "label").to_lowercase().contains(&query))
            }) {
                let pick = d.clone();
                row(
                    w,
                    list,
                    &Row {
                        title: text(d, "label").into(),
                        selected: picked.as_ref().is_some_and(|c| c["id"] == d["id"]),
                        ..Default::default()
                    },
                    Some(Rc::new(move |w: &mut World| {
                        w.set(chosen, Some(pick.clone()))
                    })),
                );
            }
        });
    });
    let form = look::column(w, s, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        let Some(d) = w.get(chosen) else { return };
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
            let key = (text(&method, "kind") == "api_key").then(|| {
                let value = line(w, form, "Key");
                secret(w, value, &format!("{} key", text(&d, "label")))
            });
            let p = panel.clone();
            let endpoint = d["endpoint"].clone();
            primary(w, form, "Connect", move |w| {
                let typed = key.map(|k| look::field_text(w, k)).unwrap_or_default();
                if let Some(k) = key {
                    w.set_field_text(k, "");
                }
                connect_with(
                    &p,
                    w,
                    text(&d, "id"),
                    text(&method, "id"),
                    endpoint.clone(),
                    typed,
                );
            });
        });
    });
}

/// Saves a provider for the Fiote in use, then picks a model its account offers.
fn connect_with(
    p: &Rc<Panel>,
    w: &mut World,
    provider: &str,
    method: &str,
    endpoint: Value,
    key: String,
) {
    let record = target(p, w);
    let note = p.settings.note;
    if record.is_empty() {
        w.set(note, "Add a Fiote first, then connect it.".into());
        return;
    }
    let mut settings = settings_of(p, w, &record);
    settings["enabled"] = false.into();
    settings["provider"] = provider.into();
    settings["auth_method"] = method.into();
    settings["endpoint"] = endpoint;
    settings["model"] = "".into();
    settings["account"] = "".into();
    settings["reasoning"] = Value::Null;
    settings["fast"] = false.into();
    let api_key = (!key.is_empty()).then_some(key);
    w.set(note, "Saving…".into());
    let panel = p.clone();
    let provider = provider.to_owned();
    ask(
        p,
        w,
        "Configure",
        json!({"record":record,"settings":settings,"api_key":api_key}),
        move |w, reply| {
            if let Err(e) = reply {
                w.set(note, e);
                return;
            }
            let p = panel.clone();
            ask(&panel, w, "Accounts", Value::Null, move |w, reply| {
                let s = match reply {
                    Ok(s) => s,
                    Err(e) => {
                        w.set(note, e);
                        return;
                    }
                };
                let all = s.visible.clone();
                w.set(p.settings.accounts, Arc::new(all.clone()));
                let account = array(&all["accounts"])
                    .iter()
                    .find(|a| {
                        text(a, "provider") == provider
                            && array(&a["used_by"]).iter().any(|r| r == record.as_str())
                    })
                    .cloned();
                match account {
                    Some(a) if !array(&a["models"]).is_empty() => use_account(&p, w, &a),
                    _ => w.set(
                        note,
                        "Saved. Choose a model on the Fiote's page to turn it on.".into(),
                    ),
                }
            });
        },
    );
}

/// More ways: a custom endpoint, another agent program, an outside app.
fn more(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Custom endpoint");
    let value = line(w, s, "Endpoint");
    let endpoint = field(w, value, "Endpoint", "", 4096);
    let value = line(w, s, "Key");
    let key = secret(w, value, "Endpoint key");
    note(w, s, "Leave the key empty when the endpoint needs none.");
    let panel = p.clone();
    primary(w, s, "Connect endpoint", move |w| {
        let all = w.untrack(|w| w.get(panel.settings.accounts));
        let typed = look::field_text(w, key);
        w.set_field_text(key, "");
        let url = look::field_text(w, endpoint);
        // The first provider that takes a custom endpoint, with or without a key.
        let Some((provider, method)) = array(&all["providers"]).iter().find_map(|d| {
            let wanted = if typed.is_empty() { "none" } else { "api_key" };
            array(&d["auth_methods"])
                .iter()
                .find(|m| text(m, "kind") == wanted && text(d, "id") != "chatgpt")
                .map(|m| (text(d, "id").to_owned(), text(m, "id").to_owned()))
        }) else {
            w.set(
                panel.settings.note,
                "No provider here takes a custom endpoint.".into(),
            );
            return;
        };
        connect_with(&panel, w, &provider, &method, url.into(), typed);
    });
    // The agent programs found here, each with Use it or its install steps.
    super::advanced::programs(p, w, body);
    let s = section(w, body, "Another agent program");
    note(
        w,
        s,
        "An agent program on this computer answers for the Fiote, with its own sign-in.",
    );
    let record = w.untrack(|w| target(p, w));
    agent::program(p, w, s, &record, &Value::Null);
    let s = section(w, body, "Outside app");
    note(
        w,
        s,
        "An outside app works with a thread through the link and token in that thread's details.",
    );
    let panel = p.clone();
    action(w, s, "Use an outside app", move |w| {
        let record = target(&panel, w);
        profile(
            &panel,
            w,
            &record,
            json!({"id":"outside-app","name":"Outside app","connection":{"route":"external"}}),
        );
    });
}
