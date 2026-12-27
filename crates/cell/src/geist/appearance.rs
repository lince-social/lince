use nucleus::geist::{Action, Domain, Draft};
use serde_json::Value;

fn operation(action: &Action) -> Option<&str> {
    if action.call.owner != "desktop" {
        return None;
    }
    action.call.member.strip_prefix("appearance/")
}

pub(super) fn paints(draft: &Draft) -> bool {
    draft.actions.iter().any(|a| operation(a) == Some("paint"))
}

pub(super) fn validate(draft: &Draft, actor: Option<&str>) -> Result<(), String> {
    for action in &draft.actions {
        let Some(name) = operation(action) else {
            continue;
        };
        if actor.is_some() || !draft.fiotes.is_empty() || engine::operation_origin::is_fiote() {
            return Err("A local operator must grant the appearance binding.".into());
        }
        let path = match name {
            "paint" => "/value",
            "profile" if draft.actions.len() == 1 => "/scheme",
            "profile-token" if draft.actions.len() == 1 && action.slots.is_empty() => continue,
            "profile" | "profile-token" => {
                return Err("Use a separate fixed binding to change the local profile.".into());
            }
            _ => return Err("Choose a supported appearance operation.".into()),
        };
        if action.slots.iter().any(|(key,slot)|key != path ||
            !matches!(&slot.domain,Domain::Choice(items) if !items.is_empty() && items.len()<=17))
        {
            return Err("Only discrete approved appearance values can vary.".into());
        }
    }
    Ok(())
}

pub(super) fn choices(action: &Action, guard: &Value) -> Result<(), String> {
    let Some(name) = operation(action) else {
        return Ok(());
    };
    for slot in action.slots.values() {
        let Domain::Choice(items) = &slot.domain else {
            return Err("Use a color or scheme palette.".into());
        };
        let allowed = match name {
            "paint" => guard["paint"]["choices"].as_array(),
            "profile" => guard["schemes"].as_array(),
            _ => None,
        }
        .ok_or("The appearance owner changed.")?;
        if items
            .iter()
            .any(|item| !(name == "paint" && item.is_null()) && !allowed.contains(item))
        {
            return Err("An appearance choice is outside the approved palette.".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn draft() -> Draft {
        serde_json::from_value(json!({
            "name":"Task color","reads":{},"runtime":"rule","budget_ms":10000,
            "actions":[{"call":{"owner":"desktop","version":1,"member":"appearance/paint",
                "subject":"pinned","part":["SandBackground"],
                "args":{"input":"overdue","workspace":"ws","value":"#113355"}},
                "slots":{"/value":{"value":{"literal":"#113355"},"domain":{"choice":["#113355",null]}}}}]
        })).unwrap()
    }

    #[test]
    fn only_a_local_operator_can_bind_a_named_input_to_a_fixed_color_property() {
        let draft = draft();
        assert!(validate(&draft, None).is_ok());
        assert!(paints(&draft));
        let action = &draft.actions[0];
        assert!(choices(action, &json!({"paint":{"choices":["#113355"]}})).is_ok());
        assert!(choices(action, &json!({"paint":{"choices":["#662211"]}})).is_err());
        assert!(validate(&draft, Some("remote")).is_err());
        let mut grant = draft.clone();
        grant.fiotes.push("thread".into());
        assert!(validate(&grant, None).is_err());
        for key in ["/input", "/workspace", "/part", "/value/0"] {
            let mut changed = draft.clone();
            let slots = &mut changed.actions[0].slots;
            let slot = slots.remove("/value").unwrap();
            slots.insert(key.into(), slot);
            assert!(validate(&changed, None).is_err());
        }
        let mut profile = draft.clone();
        profile.actions[0].call.member = "appearance/profile".into();
        profile.actions[0].slots.clear();
        assert!(validate(&profile, None).is_ok());
        profile.actions.push(action.clone());
        assert!(validate(&profile, None).is_err());
    }
}
