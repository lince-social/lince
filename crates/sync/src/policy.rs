//! Structured edits and the JSON field share one draft. No public policy is
//! changed until the caller submits that exact draft to the authority.
use super::*;
use serde_json::json;
pub fn controls(w: &mut W, root: Node, raw: Node, workspace: bool, status: Signal<Arc<str>>) {
    let selector = field(w, root, "Record selector", r#"{"all":[]}"#, 16384);
    let index = field(w, root, "Grant number (starting at 1)", "1", 4);
    let props: Vec<_> = [
        "head", "body", "quantity", "kind", "slug", "unit", "place", "organ",
    ]
    .into_iter()
    .map(|key| (key, toggle(w, root, key, false)))
    .collect();
    let operation = w.signal("update".to_string());
    choice(
        w,
        root,
        ["create", "update", "delete", "restore"]
            .into_iter()
            .map(|s| (s.into(), s.into()))
            .collect(),
        operation,
    );
    let extension = field(w, root, "Extension namespace", "", 128);
    let key = field(w, root, "Extension field", "", 128);
    let assertion = field(
        w,
        root,
        "Assertion permission",
        r#"{"predicate_uid":"","target":"any_readable_record","role":"ordinary","properties":[]}"#,
        8192,
    );
    for label in [
        "Set read selector",
        "Add operation grant",
        "Change grant selector",
        "Set grant properties",
        "Add extension property",
        "Allow assertion addition",
        "Allow assertion removal",
        "Remove grant",
    ] {
        let props = props.clone();
        button(w, root, label, move |w| {
            let update = || -> Result<Value, String> {
                let mut doc: Value =
                    serde_json::from_str(&value(w, raw)).map_err(|e| e.to_string())?;
                let policy = if workspace {
                    doc.get_mut("ceiling").ok_or("Policy ceiling is missing")?
                } else {
                    &mut doc
                };
                let idx = value(w, index)
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1));
                let parse_selector = || {
                    serde_json::from_str::<Value>(&value(w, selector)).map_err(|e| e.to_string())
                };
                if label == "Set read selector" {
                    policy["read"] = parse_selector()?;
                    return Ok(doc);
                }
                let grants = policy["grants"]
                    .as_array_mut()
                    .ok_or("Policy grants must be a list")?;
                if label == "Add operation grant" {
                    if grants.len() >= 128 {
                        return Err("At most 128 grants".into());
                    }
                    let properties: Vec<_> = props
                        .iter()
                        .filter(|(_, s)| w.peek(*s) == Some(true))
                        .map(|(s, _)| *s)
                        .collect();
                    grants.push(json!({"operation":w.peek(operation),"selector":parse_selector()?,"properties":properties,"assertions_add":[],"assertions_remove":[]}));
                    return Ok(doc);
                }
                let i = idx
                    .filter(|i| *i < grants.len())
                    .ok_or("Choose a grant number from the draft")?;
                match label {
                    "Remove grant" => {
                        grants.remove(i);
                    }
                    "Change grant selector" => grants[i]["selector"] = parse_selector()?,
                    "Set grant properties" => {
                        let p: Vec<_> = props
                            .iter()
                            .filter(|(_, s)| w.peek(*s) == Some(true))
                            .map(|(s, _)| *s)
                            .collect();
                        grants[i]["properties"] = json!(p);
                    }
                    "Add extension property" => {
                        let namespace = value(w, extension);
                        let field = value(w, key);
                        if namespace.is_empty() || field.is_empty() {
                            return Err("Choose a namespace and field".into());
                        }
                        grants[i]["properties"]
                            .as_array_mut()
                            .ok_or("Invalid properties")?
                            .push(json!({"extension":{"namespace":namespace,"field":field}}));
                    }
                    _ => {
                        let a: Value = serde_json::from_str(&value(w, assertion))
                            .map_err(|e| e.to_string())?;
                        let k = if label == "Allow assertion addition" {
                            "assertions_add"
                        } else {
                            "assertions_remove"
                        };
                        grants[i][k]
                            .as_array_mut()
                            .ok_or("Invalid assertion grants")?
                            .push(a);
                    }
                }
                Ok(doc)
            };
            match update() {
                Ok(v) => w.set_field_text(raw, &pretty(&v)),
                Err(e) => w.set(status, e.into()),
            }
        });
    }
    if workspace {
        for (caption, key) in [
            ("Viewers", "viewers"),
            ("Editors", "editors"),
            ("Reviewers", "reviewers"),
        ] {
            let everyone = toggle(
                w,
                root,
                &format!("Everyone may participate as {caption}"),
                false,
            );
            let actors = field(w, root, &format!("{caption} Actors"), "", 4096);
            let roles = field(w, root, &format!("{caption} Roles"), "", 4096);
            button(w, root, &format!("Set {caption}"), move |w| {
                if let Ok(mut v) = serde_json::from_str::<Value>(&value(w, raw)) {
                    let all = w.get(everyone);
                    let list = |n| {
                        value(w, n)
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    };
                    let parsed = list(roles)
                        .iter()
                        .map(|r| r.parse::<i64>())
                        .collect::<Result<Vec<_>, _>>();
                    let Ok(roles) = parsed else {
                        w.set(status, "Choose numeric Role IDs".into());
                        return;
                    };
                    v[key] = json!({"everyone":all,"actors":list(actors),"roles":roles});
                    w.set_field_text(raw, &pretty(&v));
                }
            });
        }
    }
}
