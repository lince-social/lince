//! Reconcile source declarations against the native wire schemas. A missing
//! client is visible in the denominator. A schema match is never a test pass.
use super::*;
use engine::geist::Intent;
use std::{collections::BTreeSet, sync::OnceLock};
mod index;
pub(super) use index::page;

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

fn handlers() -> &'static Value {
    static LINKS: OnceLock<Value> = OnceLock::new();
    LINKS.get_or_init(|| {
        serde_json::from_str(include_str!(concat!(
            env!("OUT_DIR"),
            "/geist-handlers.json"
        )))
        .expect("generated owner and lifecycle handlers")
    })
}

// Preserve duplicates through extraction. A set alone cannot distinguish
// an unambiguous offer from two routes claiming the same operation.
fn variants(schema: &Value, tag: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut stack = vec![schema];
    while let Some(node) = stack.pop() {
        if let Some(name) = node["const"].as_str() {
            result.push(name.to_owned());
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
        "scene-operations" => json!(schemars::schema_for!(
            nucleus::canvas::scene::operation::Operation
        )),
        "canvas-settings" => json!(schemars::schema_for!(nucleus::canvas::Setting)),
        "canvas-components" => json!(schemars::schema_for!(nucleus::canvas::Component)),
        "triggers" => json!(schemars::schema_for!(nucleus::karma::TriggerSource)),
        "inputs" => json!(schemars::schema_for!(nucleus::karma::InputSource)),
        "predicates" => json!(schemars::schema_for!(protein::Predicate)),
        "orders" => json!(schemars::schema_for!(protein::Order)),
        "expressions" => json!(schemars::schema_for!(nucleus::geist::Expr)),
        "runtimes" => json!(schemars::schema_for!(Runtime)),
        "domains" => json!(schemars::schema_for!(nucleus::geist::Domain)),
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

fn client(name: &str) -> Result<&'static str, String> {
    Ok(match name {
        "presentation" | "document" | "workspace" | "settings" | "controls" | "component"
        | "properties" | "shortcuts" | "items" | "builders" | "bench" => "desktop",
        "design" => "design",
        "protein" | "orders" | "predicates" => "protein",
        "geist" | "runtimes" | "expressions" | "domains" => "geist",
        "jobs" | "methods" | "model" | "site" | "site-edits" | "studies" | "engineering"
        | "engineering-edits" => "laboratory",
        "services" | "replies" => "services",
        n if n.starts_with("mobile/") => "mobile",
        "engine" | "canvas" | "mutation" | "scene" | "canvas-settings" | "canvas-components"
        | "scene-operations" | "karma" | "triggers" | "inputs" => "engine",
        _ => return Err(format!("Unclassified native family {name}")),
    })
}

fn exposed(name: &str, owner: &Value) -> Option<Value> {
    let v = match name {
        "shortcuts" => {
            return Some(
                json!({"enum":owner["commands"].as_array()?.iter().filter_map(|c|c["member"].as_str()?.strip_prefix("command/")).collect::<Vec<_>>()}),
            );
        }
        "settings" => &owner["workspace"]["$defs"]["Setting"],
        "properties" => &owner["component"]["$defs"]["Property"],
        "jobs" | "methods" | "model" => return Some(json!({"enum":owner["commands"][name]})),
        "site" => return Some(json!({"enum":owner["site"]["operations"]})),
        "site-edits" => return Some(json!({"enum":owner["site"]["commands"]})),
        "engineering" | "engineering-edits" => {
            let spec = &owner["engineering"];
            let method = spec.get("method")?.as_str()?;
            if !owner["workers"].as_array()?.iter().any(|v| v == method) {
                return None;
            }
            let key = if name == "engineering" {
                "operations"
            } else {
                "edits"
            };
            return Some(json!({"enum":spec[key]}));
        }
        "design" => return Some(json!({"enum":owner["members"]})),
        "bench" => {
            return Some(
                json!({"enum":owner["bench"]["actions"].as_object()?.keys().collect::<Vec<_>>()}),
            );
        }
        "mobile/geist" => {
            return Some(
                json!({"enum":owner["members"].as_array()?.iter().filter_map(|v|v.as_str()?.strip_prefix("geist.")).collect::<Vec<_>>()}),
            );
        }
        "services" | "replies" => return Some(json!({"enum":owner[name]})),
        n if n.starts_with("mobile/") => &owner["schemas"][&n[7..]],
        _ => &owner[name],
    };
    (!v.is_null()).then(|| v.clone())
}

fn repeated(names: &[String]) -> BTreeSet<&str> {
    let mut seen = BTreeSet::new();
    names
        .iter()
        .map(String::as_str)
        .filter(|k| !seen.insert(*k))
        .collect()
}

// Keep the required source cardinality even if an attached deployment is
// older, gives a malformed answer or supplies two versions of the same key.
fn registrations(
    name: &str,
    catalog: &Value,
    fields: &serde_json::Map<String, Value>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let inputs = match name {
        #[cfg(target_os = "linux")]
        "studies" => json!(
            lince_laboratory::METHODS
                .iter()
                .map(|m| m.name)
                .collect::<Vec<_>>()
        ),
        #[cfg(not(target_os = "linux"))]
        "studies" => catalog["workers"].clone(),
        _ => catalog["native"][name].clone(),
    };
    let mut invalid = Vec::new();
    let mut native = Vec::with_capacity(fields.len());
    for (source, entry) in fields {
        let value = entry["slot"]
            .as_u64()
            .and_then(|i| inputs.get(i as usize))
            .and_then(Value::as_str)
            .filter(|key| !key.trim().is_empty());
        native.push(
            value
                .unwrap_or_else(|| {
                    invalid.push(source.clone());
                    source.as_str()
                })
                .to_owned(),
        );
    }
    if inputs.as_array().is_some_and(|a| a.len() > fields.len()) {
        invalid.push("Undeclared source slots".into());
    }
    let rows = &catalog[if name == "studies" { "workers" } else { name }];
    let mut actual = Vec::new();
    for (index, row) in rows.as_array().into_iter().flatten().enumerate() {
        let id = match name {
            "items" => row["kind"].as_str(),
            "builders" => row["seed"].as_str(),
            _ => row.as_str(),
        };
        let Some(id) = id.filter(|s| !s.trim().is_empty()) else {
            invalid.push(format!("Invalid registration {index}"));
            continue;
        };
        actual.push(id.to_owned());
        match name {
            "items" => {
                let create = &row["create"];
                if create["args"]["kind"] != id
                    || create["member"] != "workspace/add-item"
                    || create["owner"] != "desktop"
                    || create["version"] != 1
                {
                    invalid.push(id.to_owned());
                }
            }
            "builders" => {
                let complete = ["declare", "restore", "forget"].iter().all(|required| {
                    row["events"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|s| s == *required))
                });
                if !complete {
                    invalid.push(id.to_owned());
                }
            }
            _ => {}
        }
    }
    (native, actual, invalid)
}

#[derive(Default, serde::Serialize)]
struct Counts {
    declared: usize,
    described: usize,
    missing: usize,
    unavailable: usize,
    duplicate: usize,
    invalid: usize,
    additional: usize,
    stale: usize,
}

/// Dynamic deployments cannot replace a native family in the denominator.
/// Count authorized declarations separately. Presence is only evidence of a
/// description, never of a successful action or a grant to invoke one.
fn extension(name: &str, catalog: &Value) -> Value {
    let version = catalog["version"]
        .as_u64()
        .filter(|v| (1..=u32::MAX as u64).contains(v));
    let entries = catalog["members"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let names = entries
        .iter()
        .filter_map(|member| nucleus::geist::Catalogue::address(name, version?, member))
        .map(|call| call.member)
        .collect::<Vec<_>>();
    let duplicate = repeated(&names);
    let valid = version.is_some()
        && catalog.get("owner").is_none_or(|v| v == name)
        && !entries.is_empty()
        && entries.len() == names.len()
        && duplicate.is_empty();
    json!({"version":version,"members":names,"duplicate":duplicate,
        "status":if valid {"described"} else {"unclassified"}})
}

pub(super) async fn report(engine: &Engine, actor: Option<&str>) -> Result<Value, String> {
    let mut deployments = Fields::new();
    let mut offered = Fields::new();
    for name in ["desktop", "mobile", "services", "design", "laboratory"] {
        let reply = if name == "laboratory" {
            #[cfg(target_os = "linux")]
            {
                lab::describe(None)
            }
            #[cfg(not(target_os = "linux"))]
            {
                match engine
                    .geist(
                        actor,
                        Request::Describe {
                            owner: Some(name.to_owned()),
                            member: None,
                        },
                    )
                    .await
                {
                    Ok(v) if v["commands"].is_object() => Ok(v),
                    _ => Err("Private Laboratory worker is disconnected".to_string()),
                }
            }
        } else if let Ok(owner) = engine.behaviors.owner(name) {
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                owner.handle(actor, Intent::Describe(None)),
            )
            .await
            .unwrap_or_else(|_| Err("Client did not respond".into()))
        } else {
            Err("Client is not attached".to_string())
        };
        match reply {
            Ok(v) => {
                deployments.insert(name.to_owned(), json!("available"));
                offered.insert(name.to_owned(), v);
            }
            Err(e) => {
                let reason = if actor.is_none() {
                    e.as_str()
                } else {
                    "No visible deployment"
                };
                deployments.insert(name.to_owned(), json!({"unavailable":reason}));
            }
        }
    }
    let mut families = Fields::new();
    let mut totals = Counts::default();
    let mut by_owner = Fields::<Counts>::new();
    for (name, row) in inventory().as_object().ok_or("Invalid inventory")? {
        let fields = row["fields"]
            .as_object()
            .filter(|o| !o.is_empty())
            .ok_or("Empty family")?;
        let owner = client(name)?;
        if handlers().get(owner).is_none() {
            return Err(format!("No handler links for {owner}"));
        }
        let catalog = offered.get(owner);
        let local = direct(name)?;
        let unavailable = catalog.is_none() && local.is_none();
        let stale = catalog
            .is_some_and(|v| v["version"] != 1 || v.get("owner").is_some_and(|o| o != owner));
        let registry = matches!(name.as_str(), "items" | "builders" | "studies");
        let (required, actual, invalid) = if registry && let Some(v) = catalog {
            registrations(name, v, fields)
        } else {
            let schema = local.or_else(|| catalog.and_then(|v| exposed(name, v)));
            let offered = schema
                .as_ref()
                .map(|s| variants(s, row["tag"].as_str().unwrap_or("")))
                .unwrap_or_default();
            (fields.keys().cloned().collect(), offered, Vec::new())
        };
        let duplicate = repeated(&actual);
        let native_duplicate = repeated(&required);
        let expected: BTreeSet<_> = required.iter().collect();
        let ids: BTreeSet<_> = actual.iter().collect();
        let rejected: BTreeSet<_> = invalid.iter().collect();
        let missing = required
            .iter()
            .filter(|id| {
                stale
                    || !ids.contains(*id)
                    || rejected.contains(*id)
                    || duplicate.contains(id.as_str())
                    || native_duplicate.contains(id.as_str())
            })
            .collect::<Vec<_>>();
        let additional = ids.difference(&expected).collect::<Vec<_>>();
        let status = if unavailable {
            "unavailable"
        } else if stale {
            "stale"
        } else if !duplicate.is_empty() || !native_duplicate.is_empty() {
            "duplicate"
        } else if !invalid.is_empty() {
            "invalid"
        } else if !missing.is_empty() {
            "missing"
        } else if !additional.is_empty() {
            "unclassified"
        } else {
            "described"
        };
        for counts in [&mut totals, by_owner.entry(owner.to_owned()).or_default()] {
            counts.declared += required.len();
            counts.duplicate += duplicate.len() + native_duplicate.len();
            counts.invalid += invalid.len();
            counts.additional += additional.len();
            counts.stale += usize::from(stale) * required.len();
            if unavailable {
                counts.unavailable += required.len();
            } else {
                counts.described += required.len() - missing.len();
                counts.missing += missing.len();
            }
        }
        let mut family = json!({"owner":owner,"source":row["declaration"],"version":1,
            "index":{"do":"discover","owner":"native","query":{"family":name}},
            "declared":required,"unmatched":missing,"status":status,"additional":additional,
            "duplicate":duplicate,"native_duplicate":native_duplicate,"invalid":invalid});
        if registry {
            family["registered"] = json!(actual);
            family["comparison"] = json!("native registration identity");
            family["unmatched_count"] = json!(missing.len());
            family["additional_count"] = json!(additional.len());
        }
        families.insert(name.clone(), family);
    }
    if totals.declared == 0 {
        return Err("Empty source inventory".into());
    }
    let mut extensions = Fields::new();
    let mut attached = Vec::new();
    for name in engine.behaviors.names() {
        if deployments.contains_key(&name) {
            if actor.is_none() || offered.contains_key(&name) {
                attached.push(name);
            }
            continue;
        }
        let Ok(client) = engine.behaviors.owner(&name) else {
            continue;
        };
        let description = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.handle(actor, Intent::Describe(None)),
        )
        .await;
        let result = match description {
            Ok(Ok(v)) => extension(&name, &v),
            _ if actor.is_some() => continue,
            _ => json!({"status":"unreachable"}),
        };
        extensions.insert(name.clone(), result);
        attached.push(name);
    }
    let unclassified = extensions
        .iter()
        .filter(|(_, e)| e["status"] != "described")
        .map(|(n, _)| n)
        .collect::<Vec<_>>();
    let status = if totals.missing != 0
        || totals.invalid != 0
        || totals.duplicate != 0
        || totals.additional != 0
        || !unclassified.is_empty()
    {
        "inconsistent"
    } else if totals.unavailable != 0 {
        "partial"
    } else {
        "described"
    };
    let summary = format!(
        "{} of {} source operations described. {} missing, {} unavailable, {} duplicate, {} invalid, {} stale, {} additional. {} unclassified extensions. Runtime behavior is unmeasured.",
        totals.described,
        totals.declared,
        totals.missing,
        totals.unavailable,
        totals.duplicate,
        totals.invalid,
        totals.stale,
        totals.additional,
        unclassified.len()
    );
    Ok(
        json!({"version":1,"status":status,"summary":summary,"inventory":index::revision(),"declared":totals.declared,"described":totals.described,"missing":totals.missing,
        "unavailable":totals.unavailable,"execution":"unmeasured","deployments":deployments,
        "by_owner":by_owner,"totals":totals,"families":families,"attached":attached,"handlers":handlers(),
        "extensions":extensions,"unclassified":unclassified}),
    )
}
