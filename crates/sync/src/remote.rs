//! A remote Protein keeps its authenticated feed until the panel closes or the
//! user changes hosts. Losing the session immediately removes its private rows.
use super::*;
use workspace::Command;

pub fn mount(w: &mut World, parent: Node, draft: &Value) {
    let item = w.rows.item[parent as usize];
    let panel = Panel::new(w, item, Page::Workspace);
    let query = draft.clone();
    let open = w.signal(false);
    button(w, parent, "Read Protein on another Organ", move |w| {
        w.set(open, true)
    });
    w.effect(move |w| {
        if !w.get(open) {
            return;
        }
        let host = field(w, parent, "Host Organ", "", 128);
        let username = field(w, parent, "Username", "", 256);
        let pass = secret(w, parent, "Password");
        let chosen = w.signal(String::new());
        let ready = w.signal(false);
        let result = w.signal(Value::Null);
        let p = panel.clone();
        button(w, parent, "Connect or reconnect", move |w| {
            w.set(result, Value::Null);
            w.set(ready, false);
            let host = value(w, host);
            if host.is_empty() {
                w.set(p.status, "Choose a remote Organ".into());
                return;
            }
            w.set(chosen, host.clone());
            p.call(
                w,
                Request::Workspace(Command::Connect {
                    host,
                    catalogue: false,
                }),
                move |w, v| w.set(ready, v["login_required"] != true),
            );
        });
        let p = panel.clone();
        button(w, parent, "Log in", move |w| {
            let host = w.get(chosen);
            let username = value(w, username);
            let password = value(w, pass);
            w.set_field_text(pass, "");
            p.call(
                w,
                Request::Workspace(Command::Login {
                    host,
                    username,
                    password,
                    catalogue: false,
                }),
                move |w, _| w.set(ready, true),
            );
        });
        let p = panel.clone();
        button(w, parent, "Sign out", move |w| {
            w.set(ready, false);
            w.set(result, Value::Null);
            let host = w.get(chosen);
            p.send(w, Request::Workspace(Command::Logout { host }));
        });
        let p = panel.clone();
        let q = query.clone();
        w.effect(move |w| {
            let host = w.get(chosen);
            if host.is_empty() {
                return;
            }
            if !w.get(ready) {
                note(w, parent, "Protein locked · log in");
                return;
            }
            p.follow(
                w,
                Request::Workspace(Command::FollowProtein {
                    host,
                    query: q.clone(),
                }),
                move |w, v| w.set(result, v.clone()),
            );
        });
        w.effect(move |w| {
            for row in w.get(result).as_array().into_iter().flatten() {
                info(w, parent, row);
            }
        });
        let status = panel.status;
        look::status(w, parent, "Connection", move |w| w.get(status));
        button(w, parent, "Close remote Protein", move |w| {
            w.set(open, false)
        });
    });
}

/// The host comes from the saved Area's source. Credentials and its live rows
/// stay within the Cell's mounted panel and signed Organ connection.
pub fn connection(
    w: &mut W,
    parent: Node,
    panel: &Rc<Panel>,
    host: &str,
    refresh: Signal<Option<u64>>,
) {
    if host.trim().is_empty() {
        note(w, parent, "Choose an Organ Record for the board source.");
        return;
    }
    note(w, parent, &format!("Source Organ · {host}"));
    let user = field(w, parent, "Username", "", 256);
    let password = secret(w, parent, "Password");
    let sequence = w.signal(0u64);
    for login in [false, true] {
        let p = panel.clone();
        let host = host.to_owned();
        button(
            w,
            parent,
            if login {
                "Sign in to source Organ"
            } else {
                "Connect to source Organ"
            },
            move |w| {
                if p.pending.get().is_some() {
                    return;
                }
                let next = w.peek(sequence).unwrap_or(0).wrapping_add(1);
                w.set(sequence, next);
                w.set(refresh, None);
                let request = if login {
                    let credential = value(w, password);
                    w.set_field_text(password, "");
                    Command::Login {
                        host: host.clone(),
                        username: value(w, user),
                        password: credential,
                        catalogue: false,
                    }
                } else {
                    Command::Connect {
                        host: host.clone(),
                        catalogue: false,
                    }
                };
                p.call(w, Request::Workspace(request), move |w, response| {
                    if response["login_required"] != true {
                        w.set(refresh, Some(next));
                    }
                });
            },
        );
    }
    let p = panel.clone();
    let host = host.to_owned();
    button(w, parent, "Sign out of source Organ", move |w| {
        if p.pending.get().is_some() {
            return;
        }
        w.set(refresh, None);
        p.send(
            w,
            Request::Workspace(Command::Logout { host: host.clone() }),
        );
    });
    let status = panel.status;
    look::status(w, parent, "Organ", move |w| w.get(status));
}

/// The server validates the signed action. A completion receipt and a new live
/// publication are independent; only the publication changes the displayed row.
pub fn record(
    w: &mut W,
    parent: Node,
    p: &Rc<Panel>,
    host: &str,
    lease: &str,
    row: &Value,
    bindings: &Value,
) {
    let Some(uid) = row["uid"].as_str() else {
        return;
    };
    info(w, parent, row);
    for binding in bindings.as_array().into_iter().flatten() {
        let Some(key) = binding["property"].as_str() else {
            continue;
        };
        if binding["editable"] != true
            || !matches!(
                key,
                "head" | "body" | "slug" | "quantity" | "start_date" | "due_date" | "estimate_min"
            )
        {
            continue;
        }
        let Some(base) = row.get(key) else { continue };
        let initial = match base {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            v => v.to_string(),
        };
        let input = field(w, parent, key, &initial, 65536);
        let (p, host, lease, uid, key, base) = (
            p.clone(),
            host.to_owned(),
            lease.to_owned(),
            uid.to_owned(),
            key.to_owned(),
            lince_presentation_models::records::baseline(row, key),
        );
        button(
            w,
            parent,
            &format!("Save {key} on source Organ"),
            move |w| {
                let request = Command::EditBoardField {
                    host: host.clone(),
                    lease: lease.clone(),
                    uid: uid.clone(),
                    field: key.clone(),
                    baseline: base.clone(),
                    value: value(w, input),
                };
                p.send(w, Request::Workspace(request));
            },
        );
    }
}
