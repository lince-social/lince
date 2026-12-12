//! Derive the operation inventory from the exact enums consumed by the client.
//! The wire payload of a rendered button stays in the UI. A caller addresses
//! the operation it represents, never a Bevy entity or an arbitrary Action.

use std::{collections::BTreeSet, sync::OnceLock};

use serde_json::{Value, json};

use super::error;
use crate::app::Intent;

fn members(schema: &Value, prefix: &str, entries: &mut BTreeSet<String>) {
    for field in ["enum", "required"] {
        if let Some(keys) = schema[field].as_array() {
            for key in keys.iter().filter_map(Value::as_str) {
                entries.insert(format!("{prefix}{key}"));
            }
        }
    }
    if let Some(key) = schema["const"].as_str() {
        entries.insert(format!("{prefix}{key}"));
    }
    for kind in ["oneOf", "anyOf"] {
        for case in schema[kind].as_array().into_iter().flatten() {
            members(case, prefix, entries);
        }
    }
}

fn schemas() -> &'static Value {
    static SCHEMAS: OnceLock<Value> = OnceLock::new();
    SCHEMAS.get_or_init(|| {
        json!({
            "app":schemars::schema_for!(Intent),
            "map":schemars::schema_for!(crate::map::Intent),
            "knowledge":schemars::schema_for!(crate::knowledge::Intent),
            "workflows":schemars::schema_for!(crate::workflows::Intent),
            "transport":schemars::schema_for!(crate::transport::Intent)
        })
    })
}

pub(super) fn catalog() -> &'static BTreeSet<String> {
    static MEMBERS: OnceLock<BTreeSet<String>> = OnceLock::new();
    MEMBERS.get_or_init(|| {
        let mut entries = BTreeSet::new();
        let schemas = schemas();
        members(&schemas["app"], "", &mut entries);
        for (name, schema) in [
            ("map", &schemas["map"]),
            ("knowledge", &schemas["knowledge"]),
            ("workflow", &schemas["workflows"]),
            ("transport", &schemas["transport"]),
            ("geist", &json!(schemars::schema_for!(super::Editor))),
        ] {
            entries.remove(name);
            members(schema, &format!("{name}."), &mut entries);
        }
        entries.extend(
            [
                "screen",
                "field",
                "focus",
                "scroll",
                "activate",
                "map.camera",
                "map.pick",
                "map.area",
                "map.zoom-at",
            ]
            .map(str::to_owned),
        );
        entries
    })
}

pub(super) fn describe(member: Option<String>) -> Result<Value, String> {
    let Some(member) = member else {
        return Ok(json!({"owner":"mobile","version":1,"members":catalog(),"schemas":schemas()}));
    };
    if !catalog().contains(&member) {
        return Err("Unknown mobile operation".into());
    }
    let args = match member.as_str() {
        "field" => json!({"value":"string"}),
        "scroll" => json!({"pages":"number in [-10,10]"}),
        "map.pick" => json!({"longitude":"number in [-180,180]","latitude":"number in [-85,85]"}),
        "map.pan" => json!({"delta":"[horizontal,vertical] in pixels"}),
        "map.zoom" => json!({"amount":"number in [-20,20]"}),
        "map.zoom-at" => {
            json!({"anchor":"[x,y] in [0,1] from top left","amount":"number in [-20,20]"})
        }
        "map.area" => json!({"start":"[latitude,longitude]","end":"[latitude,longitude]"}),
        "open" => json!({"page":schemars::schema_for!(crate::navigation::Page)}),
        "move" => json!({"column":"integer"}),
        _ => Value::Null,
    };
    let read = matches!(
        member.as_str(),
        "field" | "screen" | "map.camera" | "scroll" | "focus"
    );
    let manual = operator_only(&member);
    Ok(json!({
        "version":1,"owner":"mobile","member":member,
        "arguments":args,"read":read,"manual":manual,
        "command": !manual && !matches!(member.as_str(),"screen"|"map.camera"),
        "subject":"Use the native subject from Discover. Its original arguments are retained by the screen.",
        "guard":"session, screen, modal, user edits and current availability",
        "review":review(&member)
    }))
}

pub(super) fn operator_only(member: &str) -> bool {
    // These are the human authorizations themselves. Exposing a confirmation
    // as a proposed action would let a model approve its own output.
    member.starts_with("geist.") || matches!(member, "login" | "assign-local-role" | "confirm")
}

pub(super) fn review(member: &str) -> bool {
    !matches!(
        member,
        "menu"
            | "back"
            | "open"
            | "sort"
            | "refresh"
            | "toggle-negative"
            | "more"
            | "previous"
            | "focus"
            | "scroll"
            | "kanban-column"
            | "column-settings"
            | "view-settings"
            | "close-picker"
            | "close-location"
            | "close-visibility"
            | "map.pan"
            | "map.zoom"
            | "map.pick"
            | "map.area"
            | "map.zoom-at"
            | "map.pick-center"
            | "map.world"
            | "map.locations"
            | "map.list-page"
            | "map.theme"
            | "map.layer"
            | "map.credits"
            | "transport.enter"
            | "transport.back"
            | "transport.panel"
            | "transport.page"
            | "workflow.step"
            | "workflow.result-page"
            | "knowledge.page"
            | "nothing"
    )
}

fn key(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .or_else(|| value.as_object()?.keys().next().map(String::as_str))
        .ok_or_else(|| "Unknown mobile operation shape".into())
}

pub(super) fn describe_intent(intent: &Intent) -> Result<(String, String), String> {
    let mut value = serde_json::to_value(intent).map_err(error)?;
    let mut member = key(&value)?.to_string();
    if matches!(
        intent,
        Intent::Workflow(_)
            | Intent::Map(_)
            | Intent::Knowledge(_)
            | Intent::Transport(_)
            | Intent::Geist(_)
    ) {
        member = format!("{member}.{}", key(&value[&member])?);
    }
    // A request nonce may be regenerated by rendering an otherwise identical
    // mutation. The native button retains the real nonce for dispatch.
    for action in ["act", "ask"] {
        if let Some(request) = value.get_mut(action).and_then(Value::as_object_mut) {
            request.remove("request_id");
            if let Some(id) = request.get_mut("request").and_then(|v| v.get_mut("id"))
                && id.as_str().is_some_and(|s| s.starts_with("op_"))
            {
                *id = Value::Null;
            }
        }
    }
    Ok((member, super::digest(&value)?))
}
