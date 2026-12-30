use super::*;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Operation {
    Configure {
        mode: Option<String>,
        pose: Option<String>,
        hold_seconds: Option<[f32; 2]>,
        glance_seconds: Option<[f32; 2]>,
        weights: Option<[u8; 3]>,
        radius: Option<f32>,
        paw: Option<bool>,
        mind: Option<bool>,
        objects: Option<Vec<[f32; 2]>>,
    },
    Act {
        action: String,
        target: Option<[f32; 2]>,
        object: Option<u8>,
    },
}

pub(super) fn describe() -> Json {
    json!({
        "version":1,"reads":["state"],"fiote_binding":serde_json::from_str::<Json>(include_str!("fiote.json")).expect("lynx rule"),"operations":schemars::schema_for!(Operation),
        "lynx_address":{
            "subject":"Discover owner lynx and choose a lynx UID. Use that UID as subject with empty part and version 1. Fiotes can direct only a lynx set to Directed by the operator.",
            "state":"Read state for the held pose or transition, glance, pending action, rules, next decision and play objects by index.",
            "modes":Mode::ALL.iter().map(|v|v.name()).collect::<Vec<_>>(),
            "poses":Posture::ALL.iter().map(|v|v.name()).collect::<Vec<_>>(),
            "defaults":encode(Rules::default()),
            "configure":"Send just the fields to change. Home stays within radius. Roam is unanchored. Quiet alternates sit and lie. Static holds pose. Directed waits for commands. Ordered intervals are seconds. Weights [stay, walk, interact] total 100. Set objects to an array of up to four [x,y] starting positions in metres, at least 65 cm and at most 12 m from home and 20 cm apart.",
            "actions":Action::ALL.iter().map(|v|v.name()).collect::<Vec<_>>(),
            "act":"Use action alone, except move takes target [x,y] in local metres. The lynx starts at [0,0] facing negative y. Push, pull, mind_push and mind_pull accept an optional zero-based object index, otherwise they select the nearest play object. The latest request waits for safe footing."
        }
    })
}

pub(super) fn encode(rules: Rules) -> Json {
    json!({"mode":rules.mode.name(),"pose":rules.pose.name(),
        "hold_seconds":rules.hold_seconds,"glance_seconds":rules.glance_seconds,
        "weights":rules.weights,"radius":rules.radius,"paw":rules.paw,"mind":rules.mind,"objects":rules.objects.positions()})
}

fn operation(op: &str, args: &Json) -> Result<Operation, String> {
    let mut fields = args
        .as_object()
        .ok_or("Use named fields for the lynx")?
        .clone();
    if fields.is_empty() || fields.contains_key("op") || fields.values().any(Json::is_null) {
        return Err("Choose the member and supply only the fields you want to set".into());
    }
    fields.insert("op".into(), json!(op));
    serde_json::from_value(Json::Object(fields)).map_err(|e| e.to_string())
}

fn merge(previous: Rules, op: Operation) -> Result<Rules, String> {
    let Operation::Configure {
        mode,
        pose,
        hold_seconds,
        glance_seconds,
        weights,
        radius,
        paw,
        mind,
        objects,
    } = op
    else {
        return Err("Expected a lynx configuration".into());
    };
    Rules {
        mode: mode
            .map(|s| s.parse())
            .transpose()?
            .unwrap_or(previous.mode),
        pose: pose
            .map(|s| s.parse())
            .transpose()?
            .unwrap_or(previous.pose),
        hold_seconds: hold_seconds.unwrap_or(previous.hold_seconds),
        glance_seconds: glance_seconds.unwrap_or(previous.glance_seconds),
        weights: weights.unwrap_or(previous.weights),
        radius: radius.unwrap_or(previous.radius),
        paw: paw.unwrap_or(previous.paw),
        mind: mind.unwrap_or(previous.mind),
        objects: objects
            .as_deref()
            .map(Objects::new)
            .transpose()?
            .unwrap_or(previous.objects),
    }
    .validate()
    .map_err(str::to_owned)
}

pub(super) fn restore(settings: &[(Text, Value)]) -> Result<Rules, String> {
    let Some((_, value)) = settings.iter().find(|(k, _)| k.as_ref() == KEY) else {
        return Ok(Rules::default());
    };
    let Value::Text(saved) = value else {
        return Err("Lynx behavior must be JSON text".into());
    };
    if saved.is_empty() {
        return Ok(Rules::default());
    }
    let fields = serde_json::from_str(saved).map_err(|e| e.to_string())?;
    merge(Rules::default(), operation("configure", &fields)?)
}

pub(super) fn parse(op: &str, args: &Json, lynx: &Lynx) -> Result<Change, String> {
    match operation(op, args)? {
        config @ Operation::Configure { .. } => Ok(Change::Configure(merge(lynx.rules(), config)?)),
        Operation::Act {
            action,
            target,
            object,
        } => {
            let cmd = Command {
                action: action.parse()?,
                target,
                object,
            };
            lynx.check(cmd)?;
            Ok(Change::Act(cmd))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behavior_round_trips_and_rejects_malformed_profiles() {
        let input = json!({"mode":"static","pose":"lie","radius":6.5,"objects":[[-0.09,-0.72],[1.2,0.2]],"weights":[90,6,4],"paw":false,"mind":true,"hold_seconds":[52,137],"glance_seconds":[14,39]});
        let expected = merge(Rules::default(), operation("configure", &input).unwrap()).unwrap();
        let state = vec![(KEY.into(), Value::Text(encode(expected).to_string().into()))];
        assert_eq!(restore(&state).unwrap(), expected);
        assert_eq!(expected.pose, Posture::Lie);
        for bad in [
            json!({}),
            json!({"mode":"orbit"}),
            json!({"pose":null}),
            json!({"angle":1}),
            json!({"weights":[100,1,9]}),
            json!({"hold_seconds":[21,20]}),
            json!({"radius":0}),
            json!({"objects":[[1,1],[1.1,1]]}),
            json!({"objects":[[0,0]]}),
            json!({"op":"act","action":"sit"}),
        ] {
            assert!(parse("configure", &bad, &Lynx::default()).is_err(), "{bad}");
        }
    }
}
