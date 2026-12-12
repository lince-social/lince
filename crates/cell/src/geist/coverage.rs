//! Reconcile source declarations against the native wire schemas. A missing
//! client is visible in the denominator. A schema match is never a test pass.
use super::*;
use engine::geist::Intent;
use std::{collections::BTreeSet, sync::OnceLock};

pub(super) fn inventory() -> &'static Value {
    static SOURCE: OnceLock<Value> = OnceLock::new();
    SOURCE.get_or_init(|| {
        serde_json::from_str(include_str!(concat!(
            env!("OUT_DIR"),
            "/geist-operations.json"
        )))
        .expect("generated native operation inventory")
    })
}

fn variants(schema: &Value, tag: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut stack = vec![schema];
    while let Some(node) = stack.pop() {
        if let Some(name) = node["const"].as_str() {
            result.insert(name.to_owned());
        }
        if let Some(names) = node["enum"].as_array() {
            result.extend(names.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        if let Some(props) = node["properties"].as_object() {
            if let Some(key) = props.get(tag) {
                stack.push(key);
            } else if props.len() == 1 {
                result.extend(props.keys().cloned());
            }
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            if let Some(children) = node[key].as_array() {
                stack.extend(children);
            }
        }
    }
    result
}

fn direct(name: &str) -> Result<Option<Value>, String> {
    Ok(Some(match name {
        "engine" | "geist" => owners::schema(name)?.clone(),
        "protein" => json!(schemars::schema_for!(protein::Source)),
        "canvas" => json!(schemars::schema_for!(nucleus::canvas::Request)),
        "mutation" => json!(schemars::schema_for!(nucleus::canvas::Mutation)),
        "scene" => json!(schemars::schema_for!(
            nucleus::canvas::scene::operation::Request
        )),
        "karma" => json!(schemars::schema_for!(nucleus::karma::NodeOperation)),
        _ => return Ok(None),
    }))
}

fn client(name: &str) -> &str {
    match name {
        "presentation" | "document" | "workspace" | "settings" | "controls" | "component"
        | "properties" => "desktop",
        "jobs" | "methods" | "model" | "site" => "laboratory",
        "services" | "replies" => "services",
        n if n.starts_with("mobile/") => "mobile",
        _ => "engine",
    }
}

fn exposed(name: &str, owner: &Value) -> Option<Value> {
    let v = match name {
        "settings" => &owner["workspace"]["$defs"]["Setting"],
        "properties" => &owner["component"]["$defs"]["Property"],
        "jobs" | "methods" | "model" => return Some(json!({"enum":owner["commands"][name]})),
        "site" => return Some(json!({"enum":owner["site"]["operations"]})),
        "services" | "replies" => return Some(json!({"enum":owner[name]})),
        n if n.starts_with("mobile/") => &owner["schemas"][&n[7..]],
        _ => &owner[name],
    };
    (!v.is_null()).then(|| v.clone())
}

pub(super) async fn report(engine: &Engine, actor: Option<&str>) -> Result<Value, String> {
    let mut deployments = Fields::new();
    let mut offered = Fields::new();
    for name in ["desktop", "mobile", "services", "laboratory"] {
        let reply = if name == "laboratory" {
            lab::describe(None)
        } else if let Ok(owner) = engine.behaviors.owner(name) {
            owner.handle(actor, Intent::Describe(None)).await
        } else {
            Err("Client is not attached".to_string())
        };
        match reply {
            Ok(v) => {
                deployments.insert(name.to_owned(), json!("available"));
                offered.insert(name.to_owned(), v);
            }
            Err(e) => {
                deployments.insert(name.to_owned(), json!({"unavailable":e}));
            }
        }
    }
    let mut families = Fields::new();
    let mut declared = 0usize;
    let mut described = 0usize;
    let mut gaps = 0usize;
    for (name, row) in inventory().as_object().ok_or("Invalid inventory")? {
        let expected = row["fields"]
            .as_object()
            .ok_or("Missing fields")?
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        declared += expected.len();
        let owner = client(name);
        let schema = direct(name)?.or_else(|| offered.get(owner).and_then(|v| exposed(name, v)));
        let unavailable = schema.is_none() && !offered.contains_key(owner);
        let actual = schema
            .as_ref()
            .map(|s| variants(s, row["tag"].as_str().unwrap_or("")))
            .unwrap_or_default();
        let missing = expected.difference(&actual).collect::<Vec<_>>();
        described += expected.len() - missing.len();
        if !unavailable {
            gaps += missing.len();
        }
        let status = if unavailable {
            "unavailable"
        } else if missing.is_empty() {
            "described"
        } else {
            "missing"
        };
        families.insert(name.clone(),json!({"owner":owner,"source":row["declaration"],"version":1,
            "declared":expected,"unmatched":missing,"status":status,"additional":actual.difference(&expected).collect::<Vec<_>>()}));
    }
    let extensions = owners::visible_owners(engine, actor).await;
    Ok(
        json!({"version":1,"declared":declared,"described":described,"missing":gaps,
        "unavailable":declared-described-gaps,"execution":"unmeasured","deployments":deployments,
        "families":families,"attached":extensions}),
    )
}
