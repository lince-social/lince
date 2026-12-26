use super::*;
use crate::areas::{CHANGES_OFF, ENTER, LEAVE};
use engine::area_transition::RecordChanges;
use lince_workspace::areas::changes::{Crossing, Part};

fn declaration(value: &Value) -> Option<RecordChanges> {
    let Value::List(parts) = value else {
        return None;
    };
    if parts.len() > Part::ALL.len() {
        return None;
    }
    let mut c = Crossing::default();
    for (part, value) in Part::ALL.iter().zip(parts.iter()) {
        let Value::Text(text) = value else {
            return None;
        };
        part.set(&mut c, text);
    }
    if !c.valid() || c.is_empty() {
        return None;
    }
    let changes = RecordChanges {
        quantity: (!c.quantity.is_empty()).then_some(c.quantity),
        assert: c.assert,
        retract: c.retract,
        assign: c.assign,
        unassign: c.unassign,
    };
    eligible(&changes).then_some(changes)
}

fn eligible(changes: &RecordChanges) -> bool {
    changes.validate()
        && !changes.is_empty()
        && changes.assign.is_empty()
        && changes.unassign.is_empty()
        && changes.assert.iter().chain(&changes.retract).all(|s| {
            !nucleus::valid_uid(s, "r")
                && !s.chars().any(char::is_control)
                && s.trim() == s
                && !s.contains("file:")
        })
}

pub(in crate::canvas_host) fn project(scene: &Scene, pid: Pid, cfg: &mut Json) -> bool {
    let mut complete = true;
    for (key, value) in scene.settings_of(pid) {
        match key.as_ref() {
            ENTER | LEAVE => match declaration(value) {
                Some(changes) => {
                    let name = if key.as_ref() == ENTER {
                        "enter"
                    } else {
                        "leave"
                    };
                    cfg[name] = json!(changes);
                }
                None => complete = false,
            },
            CHANGES_OFF => match value {
                Value::Bool(disabled) => cfg["changes_off"] = json!(disabled),
                _ => complete = false,
            },
            crate::areas::ORIGIN
            | crate::areas::ASSERTIONS
            | crate::areas::EVERYWHERE
            | crate::areas::MEMBERS
            | crate::areas::IMMUNE
            | crate::areas::FOLLOWS
            | crate::areas::FOLLOW_ITEM
            | crate::areas::FOLLOW_OFFSET
            | "area.sound.enter"
            | "area.sound.leave" => complete = false,
            _ => (),
        }
    }
    complete
}

pub(crate) fn review(value: &Json) -> Result<Crossing, String> {
    let changes: RecordChanges =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid Area crossing.")?;
    if !eligible(&changes) {
        return Err("Choose local Assertion names and a valid quantity. Resolve assignments with the Area owner.".into());
    }
    let crossing = Crossing {
        quantity: changes.quantity.unwrap_or_default(),
        assert: changes.assert,
        retract: changes.retract,
        assign: vec![],
        unassign: vec![],
    };
    if !crossing.valid() {
        return Err("The Area owner cannot restore this crossing.".into());
    }
    Ok(crossing)
}

pub(super) fn decode(value: &Json) -> Result<Value, String> {
    let crossing = review(value)?;
    let parts = Part::ALL.map(|part| Value::Text(part.text(&crossing).into()));
    Ok(Value::List(parts.into()))
}
