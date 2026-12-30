use super::{
    Panel,
    parts::{
        action, array, buttons, closed, closed_with, confirm, confirm_main, field, head, line,
        main_buttons, note, only_when, scroll, section, status, text, title, toggle, words,
    },
};
use crate::session::{MCP, McpReply};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    runs::RunState,
    vocab::ItemId,
    world::World,
};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc, sync::Arc};

struct Page {
    item: ItemId,
    clients: Signal<Arc<Value>>,
    message: Signal<Arc<str>>,
    busy: Cell<bool>,
}

fn pairing_error(request: &Value, clients: &Value) -> Option<Arc<str>> {
    let client = clients
        .as_array()?
        .iter()
        .find(|client| match request["op"].as_str() {
            Some("add") => request["name"]
                .as_str()
                .is_some_and(|name| client["name"] == name.trim()),
            Some("enable" | "update") => client["id"] == request["id"],
            _ => false,
        })?;
    if client["enabled"] != true || client["listening"] == true {
        return None;
    }
    let reason = client["error"]
        .as_str()
        .unwrap_or("The MCP listener stopped.");
    Some(
        format!("Pairing saved, but unavailable. {reason} Open the agent and choose Reconnect.")
            .into(),
    )
}

impl Page {
    fn request(self: &Rc<Self>, w: &mut World, request: Value, success: &'static str) {
        if self.busy.replace(true) {
            return;
        }
        w.set(self.message, "Working…".into());
        let page = self.clone();
        let id = w.run(Some(self.item), None, &format!("{MCP}{request}"));
        w.on_run_end(id, move |w, state| {
            w.forget_run(id);
            page.busy.set(false);
            if !w.rt.signal_alive(page.clients.id) {
                return;
            }
            let message = match state {
                RunState::Done(Some(reply)) => match reply.get::<McpReply>() {
                    Some(data) => {
                        if let Some(private) = &data.clipboard {
                            w.copy_text(private);
                        } else {
                            w.set(page.clients, Arc::new(data.clients.clone()));
                        }
                        pairing_error(&request, &data.clients).unwrap_or_else(|| Arc::from(success))
                    }
                    None => Arc::from("The Cell sent no MCP settings."),
                },
                RunState::Failed(error) => error.clone(),
                _ => Arc::from("MCP settings request stopped."),
            };
            w.set(page.message, message);
        });
    }

    fn refresh(self: &Rc<Self>, w: &mut World) {
        self.request(w, json!({"op":"list"}), "");
    }
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let page = Rc::new(Page {
        item: p.item,
        clients: w.signal(Arc::new(Value::Null)),
        message: w.signal("".into()),
        busy: Cell::new(false),
    });
    let body = scroll(w, parent);
    let top = head(w, body);
    title(w, top, "MCP");
    note(
        w,
        top,
        "Pair a local agent with this Cell across restarts. To allow workspace requests, choose All Records, Read Records and Change Records. Review requests in a local Fiote conversation.",
    );
    let row = buttons(w, top);
    let refresh = page.clone();
    action(w, row, "Refresh activity", move |w| refresh.refresh(w));
    status(w, top, "MCP status", page.message);
    page.refresh(w);
    w.effect(move |w| {
        let clients = w.get(page.clients);
        w.untrack(|w| {
            let Some(clients) = clients.as_array() else {
                return;
            };
            let add = page.clone();
            closed(w, body, "Pair an agent", move |w, parent| {
                form(w, parent, &add, &Value::Null)
            });
            let list = section(w, body, "Paired agents");
            if clients.is_empty() {
                note(w, list, "No agents are paired with this Cell.");
            }
            for client in clients {
                let count = client["activity"]["connections"].as_u64().unwrap_or(0);
                let badge: Arc<str> = if client["enabled"] != true {
                    "Disconnected".into()
                } else if client["listening"] != true {
                    "Unavailable".into()
                } else if count == 0 {
                    "Ready".into()
                } else {
                    format!("Connected · {count}").into()
                };
                let name = text(client, "name");
                let entry = client.clone();
                let page = page.clone();
                closed_with(
                    w,
                    list,
                    name,
                    &format!("MCP agent {name}"),
                    move |_| badge.clone(),
                    move |w, parent| details(w, parent, &page, &entry),
                );
            }
        });
    });
}

fn change(client: &Value, op: &str) -> Value {
    json!({"op":op,"id":client["id"],"revision":client["revision"]})
}

fn details(w: &mut World, parent: NodeIdx, page: &Rc<Page>, client: &Value) {
    note(w, parent, text(client, "error"));
    if client["listening"] == true {
        note(
            w,
            parent,
            "Copy TOML for Codex or JSON for a client that uses mcpServers. Keep the configuration private. The client needs lince on its PATH and this Cell open. Both formats include this session’s runtime directory. Copy again if it changes.",
        );
        let row = buttons(w, parent);
        for (label, toml) in [("Copy TOML", true), ("Copy JSON", false)] {
            let mut copy = change(client, "copy");
            copy["toml"] = toml.into();
            let page = page.clone();
            action(w, row, label, move |w| {
                page.request(w, copy.clone(), "Private configuration copied.")
            });
        }
    } else {
        note(
            w,
            parent,
            "Reconnect before copying a private configuration.",
        );
    }
    let entry = client.clone();
    let edit = page.clone();
    closed(w, parent, "Edit access", move |w, parent| {
        form(w, parent, &edit, &entry)
    });
    let events = client["activity"]["events"].clone();
    closed(w, parent, "Activity", move |w, parent| {
        note(
            w,
            parent,
            "Up to 32 recent events in this Cell session. Refresh activity to update.",
        );
        for event in array(&events) {
            let at = event[0]
                .as_i64()
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|dt| {
                    dt.with_timezone(&chrono::Local)
                        .format("%d %b %H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default();
            let operation = event[1].as_str().unwrap_or_default();
            let result = if event[2] == true { "" } else { " · Failed" };
            words(w, parent, &format!("{at} · {operation}{result}"));
        }
    });
    note(
        w,
        parent,
        "Disconnect ends access until you reconnect. Revoke removes the key. Saved rules and running Commands continue.",
    );
    let row = buttons(w, parent);
    let enabled = client["enabled"] == true && client["listening"] == true;
    let mut enable = change(client, "enable");
    enable["enabled"] = (!enabled).into();
    let control = page.clone();
    action(
        w,
        row,
        if enabled { "Disconnect" } else { "Reconnect" },
        move |w| {
            control.request(
                w,
                enable.clone(),
                if enabled {
                    "Agent disconnected."
                } else {
                    "Pairing enabled."
                },
            );
        },
    );
    let revoke = change(client, "revoke");
    let page = page.clone();
    confirm(w, row, "Revoke", move |w| {
        page.request(w, revoke.clone(), "Pairing revoked.")
    });
}

fn permission(w: &mut World, parent: NodeIdx, name: &str, initial: bool) -> Signal<bool> {
    let value = w.signal(initial);
    toggle(
        w,
        parent,
        name,
        move |w| w.get(value),
        move |w| {
            let next = !w.get(value);
            w.set(value, next);
        },
    );
    value
}

fn record_scope(all: bool, selection: &str) -> Option<Vec<String>> {
    (!all).then(|| {
        selection
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    })
}

fn form(w: &mut World, parent: NodeIdx, page: &Rc<Page>, client: &Value) {
    let new = client.is_null();
    let settings = &client["permissions"];
    let slot = line(w, parent, "Name");
    let name = field(w, slot, "Agent name", text(client, "name"), 64);
    let all = permission(
        w,
        parent,
        "All Records",
        !new && settings["records"].is_null(),
    );
    let selected = section(w, parent, "");
    note(
        w,
        selected,
        "Enter up to 64 Record IDs or slugs, separated by commas. Selected Records allow basic reads and edits to text and quantity.",
    );
    let initial = array(&settings["records"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let records = field(w, selected, "Selected Records", &initial, 4096);
    only_when(w, selected, move |w| !w.get(all));
    let read = permission(w, parent, "Read Records", new || settings["read"] == true);
    let write = permission(w, parent, "Change Records", settings["write"] == true);
    let desktop = section(w, parent, "");
    let workspace = permission(
        w,
        desktop,
        "Access the active workspace",
        settings["workspace"] == true,
    );
    note(
        w,
        desktop,
        "The agent can ask to inspect and edit the desktop, place Store items and save sketches. Review requests in Lince. For project tools and delegation, open a connection from a Fiote thread.",
    );
    only_when(w, desktop, move |w| {
        w.get(all) && w.get(read) && w.get(write)
    });
    let automation = section(w, parent, "");
    note(
        w,
        automation,
        "Karma and Commands can affect other Records. Execution lets this agent run programs on a Command’s host, including through schedules. Editing existing Commands or shared Frequencies also requires execution access.",
    );
    let karma = permission(
        w,
        automation,
        "Manage Karma and Frequencies",
        settings["karma"] == true,
    );
    let manage = permission(
        w,
        automation,
        "Manage Commands",
        settings["manage_commands"] == true,
    );
    let execute = permission(
        w,
        automation,
        "Execute Commands",
        settings["execute_commands"] == true,
    );
    only_when(w, automation, move |w| w.get(all));
    if !new {
        note(
            w,
            parent,
            "Saving closes active connections. Restart the client connection to use the new permissions.",
        );
    }
    status(w, parent, "Access status", page.message);
    let row = main_buttons(w, parent);
    let page = page.clone();
    let request = if new {
        json!({"op":"add"})
    } else {
        change(client, "update")
    };
    confirm_main(
        w,
        row,
        if new { "Pair agent" } else { "Save access" },
        move |w| {
            let mut request = request.clone();
            let all = w.get(all);
            let selection = record_scope(all, w.field_text(records).unwrap_or_default());
            request["name"] = w.field_text(name).unwrap_or_default().into();
            request["permissions"] = json!({
                "records":selection, "read":w.get(read), "write":w.get(write),
                "workspace":all && w.get(read) && w.get(write) && w.get(workspace),
                "karma":all && w.get(karma), "manage_commands":all && w.get(manage),
                "execute_commands":all && w.get(execute)
            });
            page.request(
                w,
                request,
                if new {
                    "Agent paired. Open its row to copy the configuration."
                } else {
                    "Access saved."
                },
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_records_never_expand_to_all_when_the_field_is_empty() {
        assert_eq!(record_scope(false, " , "), Some(Vec::new()));
        assert_eq!(
            record_scope(false, "@status, @build   @cases"),
            Some(vec![
                "@status".to_string(),
                "@build".to_string(),
                "@cases".to_string()
            ])
        );
        assert_eq!(record_scope(true, "@ignored"), None);
    }

    #[test]
    fn failed_listener_shows_why_and_offers_reconnection_only_for_the_affected_agent() {
        let mut clients = json!([{"id":"pair","name":"Editor","enabled":true,"listening":false,"error":"Socket busy"}]);
        let add = json!({"op":"add","name":" Editor "});
        let retry = json!({"op":"enable","id":"pair","enabled":true});
        assert!(
            pairing_error(&add, &clients)
                .unwrap()
                .contains("Socket busy")
        );
        assert!(
            pairing_error(&retry, &clients)
                .unwrap()
                .contains("Reconnect")
        );
        assert!(pairing_error(&json!({"op":"add","name":"Other"}), &clients).is_none());
        clients[0]["listening"] = true.into();
        assert!(pairing_error(&retry, &clients).is_none());
    }

    #[test]
    fn edits_and_copies_carry_the_revision_of_the_displayed_pairing() {
        let client = json!({"id":"pair","revision":7,"name":"Editor","activity":{"events":[]}});
        for op in ["update", "enable", "copy", "revoke"] {
            assert_eq!(
                change(&client, op),
                json!({"id":"pair","revision":7,"op":op})
            );
        }
    }
}
