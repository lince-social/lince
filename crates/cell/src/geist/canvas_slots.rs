use nucleus::{
    canvas::{Mutation, Request},
    geist::{Action, Call, Domain},
};

pub(super) fn validate(call: &Call) -> Result<(), String> {
    let request: Request =
        serde_json::from_value(call.args["request"].clone()).map_err(super::error)?;
    if request.is_mutation()
        && !call.args["canvas"]
            .as_str()
            .is_some_and(|uid| nucleus::valid_uid(uid, "canvas"))
    {
        return Err("Choose a fixed Canvas UID for a saved mutation".into());
    }
    if let Request::Mutate { mutation, .. } = request
        && mutation
            .operations()
            .iter()
            .any(|op| matches!(op, Mutation::OwnerEdit { .. } | Mutation::Batch { .. }))
    {
        return Err("Use the registered local editor for this operation".into());
    }
    Ok(())
}

pub(super) fn permits(call: &Call, path: &str, domain: &Domain) -> bool {
    let number = |expected: &str| matches!(domain,Domain::Number{unit,..} if unit==expected);
    if path == "/request/query/edit/operation/metres" {
        return number("m");
    }
    let Some(keys) = path.strip_prefix("/request/mutation/") else {
        return false;
    };
    let mut operation = &call.args["request"]["mutation"];
    let mut keys = keys.split('/');
    let mut field = keys.next();
    let index = |part: &str| part.parse::<usize>().ok().filter(|n| n.to_string() == part);
    if field == Some("mutations") {
        let Some(n) = keys.next().and_then(index) else {
            return false;
        };
        operation = &operation["mutations"][n];
        field = keys.next();
    }
    let choice = matches!(domain, Domain::Choice(_));
    match (operation["operation"].as_str(), field) {
        (Some("move" | "duplicate"), Some("position")) | (Some("resize"), Some("size")) => {
            matches!(keys.next(), Some("0" | "1")) && keys.next().is_none() && number("px")
        }
        (Some("set-theme" | "set-token"), Some("value")) => choice && keys.next().is_none(),
        (Some("set-setting"), Some("value")) => keys.next().is_none(),
        (Some("patch"), Some("changes")) => {
            let Some(n) = keys.next().and_then(index) else {
                return false;
            };
            operation["changes"][n]["change"] == "set-token"
                && choice
                && keys.next() == Some("value")
                && keys.next().is_none()
        }
        _ => false,
    }
}

pub(super) fn component(action: &Action) -> Result<(), String> {
    if action.call.owner != "desktop" || !action.call.member.starts_with("component/") {
        return Ok(());
    }
    let property = &action.call.args["property"]["op"];
    for (path, slot) in &action.slots {
        let valid = match (action.call.member.as_str(), path.as_str()) {
            ("component/set", "/property/args/value") => {
                property == "token" && matches!(slot.domain, Domain::Choice(_))
            }
            ("component/set", "/property/args") => {
                matches!(property.as_str(), Some("row" | "show" | "wrap"))
                    && matches!(slot.domain, Domain::Boolean)
            }
            ("component/set", "/property/args/width" | "/property/args/height") => {
                property == "dimensions" && matches!(slot.domain, Domain::Choice(_))
            }
            ("component/apply", "/text") | ("component/save", "/name") => {
                matches!(slot.domain, Domain::Text { .. } | Domain::Choice(_))
            }
            _ => false,
        };
        if !valid {
            return Err("Choose a fixed component property, destination and review scope".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_bounded_values_of_fixed_batch_members_can_vary() {
        let call:Call=serde_json::from_value(json!({"owner":"engine","member":"canvas","version":1,"args":{
            "canvas":nucleus::new_uid("canvas"),"request":{"operation":"mutate","request_id":nucleus::new_uid("request"),
            "expected_revision":0,"mutation":{"operation":"batch","mutations":[
                {"operation":"move","placement":nucleus::new_uid("placement"),"workspace":1,"position":[0,0]},
                {"operation":"set-token","workspace":1,"token":"Accent","value":"#153254"},
                {"operation":"patch","placement":nucleus::new_uid("placement"),"changes":[
                    {"change":"set-token","part":"face","token":"background","value":null}
                ]}
            ]}}
        }})).unwrap();
        validate(&call).unwrap();
        let choice = Domain::Choice(vec![json!("#145550")]);
        let measure = |unit: &str| Domain::Number {
            min: -20.,
            max: 30.,
            unit: unit.into(),
        };
        let allows = |suffix: &str, domain: &Domain| {
            permits(
                &call,
                &format!("/request/mutation/mutations/{suffix}"),
                domain,
            )
        };
        assert!(allows("0/position/1", &measure("px")));
        assert!(!allows("0/position/1", &measure("m")));
        assert!(allows("1/value", &choice));
        assert!(allows("2/changes/0/value", &choice));
        for path in [
            "0/position/1/sub",
            "00/position/1",
            "0/placement",
            "1/token",
            "1/workspace",
            "1/position/1",
            "2/changes/0/part",
            "2/changes/1/value",
            "2/changes/0/value/0",
        ] {
            assert!(
                !allows(path, &measure("px")) && !allows(path, &choice),
                "{path}"
            );
        }
        let mut forged = call.clone();
        let op = json!(Mutation::OwnerEdit {
            workspace: 1,
            owner: nucleus::canvas::Editor::Topology,
            digest: [0; 32]
        });
        forged.args["request"]["mutation"]["mutations"][0] = op.clone();
        assert!(validate(&forged).is_err());
        forged.args["request"]["mutation"] = op;
        assert!(validate(&forged).is_err());
    }

    #[test]
    fn a_component_slot_cannot_replace_the_property_or_bind_live_inputs() {
        let mut action:Action=serde_json::from_value(json!({"call":{
            "owner":"desktop","member":"component/set","version":1,"subject":"fixed","part":["face"],
            "args":{"property":{"op":"token","args":{"token":"SandBackground","value":"#145550"}}}
        },"slots":{"/property/args/value":{"value":{"literal":"#145550"},"domain":{"choice":["#145550","#AABBCC"]}}}})).unwrap();
        assert!(component(&action).is_ok());
        let slot = action.slots.remove("/property/args/value").unwrap();
        for path in [
            "/property",
            "/property/op",
            "/property/args",
            "/property/args/token",
            "/part",
        ] {
            action.slots.insert(path.into(), slot.clone());
            assert!(component(&action).is_err());
            action.slots.clear();
        }
        action.call.args["property"]["op"] = json!("bind-paint");
        action.slots.insert("/property/args/value".into(), slot);
        assert!(component(&action).is_err());
    }
}
