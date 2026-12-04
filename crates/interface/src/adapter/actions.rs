//! Content's actions that are not Boards' typed ones (`Request::Action`): an explicit allowlist,
//! each mapped to one engine action. Engine Action JSON is never passed through: a composition
//! from a contact is code someone else wrote, and the engine's actions reach far wider than any
//! component needs.
//!
//! An action is a JSON object naming itself in `action`; any field not listed is refused.
//!
//! | Action | Engine action |
//! | --- | --- |
//! | `{"action":"create-record","kind":"sand","head":…,"body":…}` | `CreateCustomComponent`: the Organ's component library saves a composition document (`body`, named `head`), which the engine checks, as a Sand Record |
//! | `{"action":"create-record","kind":"plain","head":…,"body":…}` | `CreateRecord` of kind Plain |
//! | `{"action":"sand-package","operation":"receive","package":<row id>}` | `SandPackage` `Receive`: the package a row of a contact's catalogue stands for (`packages`), kept private |
//! | `{"action":"sand-package","operation":"save","kind":"sand"/"castle","license":…,"license_text":…,"credits":[…]}` on a Record | `SandPackage` `Save`: the Record, a component of this Organ's library, as a private package with that licence and those credits |
//! | `{"action":"save-opening","namespace":…,"extension":{…}}` on a Record | `SetExtension` of an opening rule or a window's opening overrides, whole (`opening::Save`) |
//! | `{"action":"save-effect","program":…,"text":…,"base":<revision>,"effect":…,"replace":…}` on a Record | `SetExtension` of `lince.wgsl`: the Record's stored effect with that one program replaced (`effects::Save`; F5's editor) |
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
    /// Save the action's Record (a component of this Organ's library) as a private package of
    /// this kind with these licences and credits.
    SavePackage {
        kind: nucleus::sand_package::Kind,
        licenses: Vec<nucleus::sand_package::License>,
        credits: Vec<String>,
    },
    /// Save one program of the action's Record's effect (the adapter reads the stored extension).
    SaveEffect(super::effects::Save),
    /// Store an opening rule, or a window's opening overrides, on the action's Record.
    SaveOpening(super::opening::Save),
}

/// What an allowlisted action maps to, or why it is refused; `None` when `json` names no action
/// of this list (Boards' parser may know it).
pub fn parse(json: &str) -> Option<Result<Mapped, String>> {
    let value: Value = serde_json::from_str(json).ok()?;
    let object = value.as_object()?;
    match object.get("action")?.as_str()? {
        "create-record" => Some(create_record(object).map(Mapped::Engine)),
        "sand-package" => Some(sand_package(object)),
        "save-effect" => Some(save_effect(object).map(Mapped::SaveEffect)),
        "save-opening" => Some(save_opening(object).map(Mapped::SaveOpening)),
        _ => None,
    }
}

fn sand_package(object: &Map<String, Value>) -> Result<Mapped, String> {
    if object.get("operation").and_then(Value::as_str) == Some("save") {
        only(
            object,
            &[
                "action",
                "operation",
                "kind",
                "license",
                "license_text",
                "credits",
            ],
        )?;
        let kind = match object.get("kind").and_then(Value::as_str) {
            Some("sand") => nucleus::sand_package::Kind::Sand,
            Some("castle") => nucleus::sand_package::Kind::Castle,
            _ => return Err("kind must be sand or castle".into()),
        };
        let credits = match object.get("credits") {
            None => Vec::new(),
            Some(Value::Array(lines)) => lines
                .iter()
                .map(|l| l.as_str().map(str::to_owned).ok_or("credits must be text"))
                .collect::<Result<_, _>>()?,
            Some(_) => return Err("credits must be a list of text".into()),
        };
        let licenses = vec![nucleus::sand_package::License {
            name: text(object, "license", true)?,
            text: text(object, "license_text", true)?,
        }];
        return Ok(Mapped::SavePackage {
            kind,
            licenses,
            credits,
        });
    }
    only(object, &["action", "operation", "package"])?;
    match object.get("operation").and_then(Value::as_str) {
        Some("receive") => {
            let package = object
                .get("package")
                .and_then(Value::as_u64)
                .ok_or("package must be a package row's id")?;
            Ok(Mapped::ReceivePackage { package })
        }
        Some(operation) => Err(format!("packages are not {operation}d by an action")),
        None => Err("operation is missing".into()),
    }
}

fn save_effect(object: &Map<String, Value>) -> Result<super::effects::Save, String> {
    only(
        object,
        &["action", "effect", "program", "text", "base", "replace"],
    )?;
    let effect = match object.get("effect") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        Some(_) => return Err("effect must be text".into()),
    };
    let base = match object.get("base") {
        None | Some(Value::Null) => None,
        Some(revision) => Some(revision.as_u64().ok_or("base must be a text's revision")?),
    };
    let replace = match object.get("replace") {
        None => false,
        Some(Value::Bool(replace)) => *replace,
        Some(_) => return Err("replace must be true or false".into()),
    };
    Ok(super::effects::Save {
        effect,
        program: text(object, "program", true)?,
        text: text(object, "text", true)?,
        base,
        replace,
    })
}

fn save_opening(object: &Map<String, Value>) -> Result<super::opening::Save, String> {
    only(object, &["action", "namespace", "extension"])?;
    let namespace = object
        .get("namespace")
        .and_then(Value::as_str)
        .and_then(super::opening::namespace)
        .ok_or("namespace must be an opening extension's")?;
    let extension = object
        .get("extension")
        .filter(|e| e.is_object())
        .cloned()
        .ok_or("extension must be an object")?;
    Ok(super::opening::Save {
        namespace,
        extension,
    })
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
        Some("plain") => Ok(Action::CreateRecord {
            slug: None,
            kind: nucleus::RecordKind::Plain,
            head,
            body,
            quantity: 0.0,
        }),
        Some(kind) => Err(format!(
            "Records of kind {kind} are not created by an action"
        )),
        None => Err("kind is missing".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_actions_and_kinds_map() {
        let sand =
            parse(r#"{"action":"create-record","kind":"sand","head":"Counter","body":"{}"}"#);
        assert!(
            matches!(sand, Some(Ok(Mapped::Engine(Action::CreateCustomComponent { ref head, ref body }))) if head == "Counter" && body == "{}")
        );
        let plain = parse(r#"{"action":"create-record","kind":"plain","head":"Milk"}"#);
        assert!(
            matches!(plain, Some(Ok(Mapped::Engine(Action::CreateRecord { kind: nucleus::RecordKind::Plain, ref head, ref body, .. }))) if head == "Milk" && body.is_empty())
        );
        let receive = parse(r#"{"action":"sand-package","operation":"receive","package":42}"#);
        assert!(matches!(
            receive,
            Some(Ok(Mapped::ReceivePackage { package: 42 }))
        ));
        let save = parse(&lince_components::organ::package_action(
            "castle",
            "MIT",
            "Permission is granted.",
            &["Ana".into()],
        ));
        assert!(
            matches!(save, Some(Ok(Mapped::SavePackage { kind: nucleus::sand_package::Kind::Castle, ref licenses, ref credits }))
            if licenses[0].name == "MIT" && licenses[0].text == "Permission is granted." && credits == &["Ana".to_string()])
        );
        assert!(matches!(
            parse(
                r#"{"action":"sand-package","operation":"save","kind":"tool","license":"","license_text":""}"#
            ),
            Some(Err(_))
        ));
        let effect = parse(
            r#"{"action":"save-effect","program":"high","text":"fn shade() {}","base":18446744073709551615}"#,
        );
        assert!(
            matches!(effect, Some(Ok(Mapped::SaveEffect(ref s))) if *s == crate::adapter::effects::Save { effect: None, program: "high".into(), text: "fn shade() {}".into(), base: Some(u64::MAX), replace: false })
        );
        let first = parse(
            r#"{"action":"save-effect","effect":"main","program":"main","text":"","base":null,"replace":true}"#,
        );
        assert!(
            matches!(first, Some(Ok(Mapped::SaveEffect(ref s))) if s.effect.as_deref() == Some("main") && s.base.is_none() && s.replace)
        );
        for save in [
            crate::adapter::effects::Save {
                effect: None,
                program: "low".into(),
                text: "fn shade() {}\n// \"quoted\"".into(),
                base: Some(0xcbf2_9ce4_8422_2325),
                replace: false,
            },
            crate::adapter::effects::Save {
                effect: Some("glow".into()),
                program: "main".into(),
                text: String::new(),
                base: None,
                replace: true,
            },
        ] {
            assert!(
                matches!(parse(&save.action()), Some(Ok(Mapped::SaveEffect(ref s))) if *s == save),
                "{save:?}"
            );
        }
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
            r#"{"action":"save-effect","text":"x"}"#,
            r#"{"action":"save-effect","program":"high"}"#,
            r#"{"action":"save-effect","program":"high","text":"x","base":"7"}"#,
            r#"{"action":"save-effect","program":"high","text":"x","base":-1}"#,
            r#"{"action":"save-effect","program":"high","text":"x","replace":1}"#,
            r#"{"action":"save-effect","program":"high","text":"x","mode":"volume"}"#,
        ] {
            assert!(matches!(parse(refused), Some(Err(_))), "{refused}");
        }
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
