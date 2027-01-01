use super::{Answer, Duration, Value, json};

fn draft(controls: &[Value]) -> bool {
    controls
        .iter()
        .any(|c| c["name"] == "Local contact name" && c["value"] == "Luna")
        && ["Nearby", "Add contact"].iter().all(|page| {
            controls.iter().any(|c| {
                c["navigate"] == *page
                    && c["canvas_part"].is_string()
                    && c["clipped_bounds"].is_array()
                    && c["style"]["padding"].is_array()
            })
        })
}

fn example(result: &Value) -> Option<(&Value, &Value)> {
    let pieces = result["pieces"].as_array()?;
    let member = |id: &str| {
        pieces
            .iter()
            .find(|p| p["id"] == id && p["group"] == "example")
    };
    let detail = member("detail")?;
    let button = member("detail_button")?;
    (button["target"] == "detail").then_some((detail, button))
}

pub(super) fn answer(body: &Value, revise: bool) -> Answer {
    let Some(messages) = body["messages"].as_array() else {
        return Answer::Fail;
    };
    let mut tools = messages
        .iter()
        .rev()
        .take_while(|m| m["role"] != "user")
        .filter(|m| m["role"] == "tool");
    let inspect = || Answer::Workspace("inspect", json!({"op":"inspect","subject":"Organ pairing in Xeno"}));
    let Some(last) = tools.next() else {
        return inspect();
    };
    let text = last["content"].as_str().unwrap_or_default();
    let response: Value = serde_json::from_str(text).unwrap_or_default();
    if response["ok"] != true
        || text.contains("Unrelated draft")
        || text.contains("disposable-secret")
    {
        return Answer::Fail;
    }
    let result = &response["result"];
    let controls = result["controls"].as_array().map_or(&[][..], Vec::as_slice);
    let revision = &result["revision"];
    let visit = |page: &str| Answer::Workspace("navigate", json!({"op":"navigate","page":page}));
    let step = 1 + tools.clone().count();
    if revise && matches!(step, 2 | 4) {
        let Some(before) = tools.last().and_then(|m| m["content"].as_str()) else {
            return Answer::Fail;
        };
        let before: Value = serde_json::from_str(before).unwrap_or_default();
        let Some(current) = example(result) else {
            return Answer::Fail;
        };
        if Some(current) != example(&before["result"]) {
            return Answer::Fail;
        }
    }
    match (revise, step) {
        (false, 1) if draft(controls) => visit("Nearby"),
        (false, 2) if result["controls"]["visited"] == "Nearby" => inspect(),
        (false, 3)
            if !controls.is_empty()
                && !controls.iter().any(|c| c["name"] == "Local contact name") =>
        {
            visit("Add contact")
        }
        (false, 4) if result["controls"]["visited"] == "Add contact" => inspect(),
        (false, 5) if draft(controls) => Answer::Workspace(
            "sketch",
            json!({
                "op":"edit","revision":revision,"pieces":[
                    {"kind":"note","id":"first","text":"Explain the code","group":"notes"},
                    {"kind":"note","id":"second","text":"Keep camera optional","group":"notes"},
                    {"kind":"text","id":"detail","text":"Camera preview example","button":"Scan example","group":"example"}
                ]
            }),
        ),
        (false, 6) if result["verified"] == true => {
            Answer::Reply(vec!["The Organ sketch is ready.".into()], Duration::ZERO)
        }
        (true, 1)
            if draft(controls)
                && result["pieces"].as_array().is_some_and(|pieces| {
                    pieces.iter().any(|p| {
                        p["id"] == "first"
                            && p["text"] == "Keep my wording"
                            && p["edited_since_write"] == true
                    })
                }) =>
        {
            Answer::Workspace(
                "revise",
                json!({
                    "op":"edit","revision":revision,"pieces":[{"id":"second","text":"Offer a manual code"}]
                }),
            )
        }
        (true, 2) if result["verified"] == true => Answer::Workspace(
            "save",
            json!({
                "op":"save","group":"example","name":"Scan sample","revision":revision
            }),
        ),
        (true, 3) if result["name"] == "Scan sample" && result["count"] == 2 => Answer::Workspace(
            "copy",
            json!({
                "op":"add","group":"example","name":"Scan sample","revision":revision
            }),
        ),
        (true, 4) if result["verified"] == true => {
            Answer::Reply(vec!["I copied the Scan example.".into()], Duration::ZERO)
        }
        _ => Answer::Fail,
    }
}
