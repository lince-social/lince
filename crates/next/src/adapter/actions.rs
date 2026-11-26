//! Content's actions that are not Boards' typed ones (`Request::Action`): an explicit allowlist,
//! each mapped to one engine action. Engine Action JSON is never passed through: a composition
//! from a contact is code someone else wrote, and the engine's actions reach far wider than any
//! tool needs.
//!
//! An action is a JSON object naming itself in `action`; any field not listed is refused.
//!
//! | Action | Engine action |
//! | --- | --- |
//! | `{"action":"create-record","kind":"sand","head":…,"body":…}` | `CreateCustomComponent`: the Organ's component library saves a composition document (`body`, named `head`), which the engine checks, as a Sand Record |
//! | `{"action":"create-record","kind":"plain","head":…,"body":…}` | `CreateRecord` of kind Plain |
//! | `{"action":"sand-package","operation":"receive","package":<row id>}` | `SandPackage` `Receive`: the package a row of a contact's catalogue stands for (`packages`), kept private |
//!
//! The receipt names the Record made (`MutationOk::created`), when one is.

use engine::actions::Action;
use serde_json::{Map, Value};

use crate::bus::RecordId;

/// What an allowlisted action becomes.
#[derive(Debug)]
pub enum Mapped {
    /// One engine action.
    Engine(Action),
    /// Receive the package a catalogue row stands for (the adapter knows where it was listed).
    ReceivePackage { package: RecordId },
}

/// What an allowlisted action maps to, or why it is refused; `None` when `json` names no action
/// of this list (Boards' parser may know it).
pub fn parse(json: &str) -> Option<Result<Mapped, String>> {
    let value: Value = serde_json::from_str(json).ok()?;
    let object = value.as_object()?;
    match object.get("action")?.as_str()? {
        "create-record" => Some(create_record(object).map(Mapped::Engine)),
        "sand-package" => Some(sand_package(object)),
        _ => None,
    }
}

fn sand_package(object: &Map<String, Value>) -> Result<Mapped, String> {
    only(object, &["action", "operation", "package"])?;
    match object.get("operation").and_then(Value::as_str) {
        Some("receive") => {
            let package = object.get("package").and_then(Value::as_u64).ok_or("package must be a package row's id")?;
            Ok(Mapped::ReceivePackage { package })
        }
        Some(operation) => Err(format!("packages are not {operation}d by an action")),
        None => Err("operation is missing".into()),
    }
}

/// Refuses fields an action does not have.
fn only(object: &Map<String, Value>, fields: &[&str]) -> Result<(), String> {
    match object.keys().find(|key| !fields.contains(&key.as_str())) {
        Some(key) => Err(format!("this action has no field {key}")),
        None => Ok(()),
    }
}

fn text(object: &Map<String, Value>, field: &str, required: bool) -> Result<String, String> {
    match object.get(field) {
        Some(Value::String(text)) => Ok(text.clone()),
        None if !required => Ok(String::new()),
        Some(_) => Err(format!("{field} must be text")),
        None => Err(format!("{field} is missing")),
    }
}

fn create_record(object: &Map<String, Value>) -> Result<Action, String> {
    only(object, &["action", "kind", "head", "body"])?;
    let head = text(object, "head", true)?;
    let body = text(object, "body", false)?;
    match object.get("kind").and_then(Value::as_str) {
        Some("sand") => Ok(Action::CreateCustomComponent { head, body }),
        Some("plain") => Ok(Action::CreateRecord { slug: None, kind: nucleus::RecordKind::Plain, head, body, quantity: 0.0 }),
        Some(kind) => Err(format!("Records of kind {kind} are not created by an action")),
        None => Err("kind is missing".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_actions_and_kinds_map() {
        let sand = parse(r#"{"action":"create-record","kind":"sand","head":"Counter","body":"{}"}"#);
        assert!(matches!(sand, Some(Ok(Mapped::Engine(Action::CreateCustomComponent { ref head, ref body }))) if head == "Counter" && body == "{}"));
        let plain = parse(r#"{"action":"create-record","kind":"plain","head":"Milk"}"#);
        assert!(matches!(plain, Some(Ok(Mapped::Engine(Action::CreateRecord { kind: nucleus::RecordKind::Plain, ref head, ref body, .. }))) if head == "Milk" && body.is_empty()));
        let receive = parse(r#"{"action":"sand-package","operation":"receive","package":42}"#);
        assert!(matches!(receive, Some(Ok(Mapped::ReceivePackage { package: 42 }))));
        for refused in [
            r#"{"action":"create-record","kind":"rule","head":"x"}"#,
            r#"{"action":"create-record","kind":"organ","head":"x"}"#,
            r#"{"action":"create-record","head":"x"}"#,
            r#"{"action":"create-record","kind":"sand"}"#,
            r#"{"action":"create-record","kind":"sand","head":3}"#,
            r#"{"action":"create-record","kind":"sand","head":"x","slug":"admin"}"#,
            r#"{"action":"create-record","kind":"sand","head":"x","quantity":5}"#,
            r#"{"action":"sand-package","operation":"enable","package":1}"#,
            r#"{"action":"sand-package","operation":"receive"}"#,
            r#"{"action":"sand-package","operation":"receive","package":1,"organ":"r-x"}"#,
            r#"{"action":"sand-package","operation":"receive","package":"r-1"}"#,
        ] {
            assert!(matches!(parse(refused), Some(Err(_))), "{refused}");
        }
        // Not this list's: engine Action JSON, Boards' actions, anything else.
        for other in [
            r#"{"DeleteRecord":{"target":"r-1"}}"#,
            r#"{"type":"create_record","kind":"plain","head":"x"}"#,
            r#"{"assert":{"record":1,"concept":"x"}}"#,
            r#"{"action":"delete-everything"}"#,
            r#"["create-record"]"#,
            "not json",
        ] {
            assert!(parse(other).is_none(), "{other}");
        }
    }
}
