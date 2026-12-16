//! Reconcile source declarations against the native wire schemas. A missing
//! client is visible in the denominator. A schema match is never a test pass.
use super::*;
use engine::geist::Intent;
use std::{collections::BTreeSet, sync::OnceLock};
mod index;
pub(super) mod mixed;
pub(super) use index::page;
mod dynamic;
pub(super) use dynamic::{dynamic, idle, operator};
include!("coverage/families.rs");
mod report;
mod outcomes;
mod route;
mod shape;
mod sync_panel;
#[cfg(all(geist_owner_audit, debug_assertions))]
pub(super) mod evidence;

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
    macro_rules! schema {
        ($(($family:literal, $path:literal, $symbol:literal, $ty:ty, $op:literal, $at:literal),)*) => {
            match name {
                $(concat!("engine.", $family) => return Ok(Some(json!(schemars::schema_for!($ty)))),)*
                _ => {}
            }
        };
    }
    nested_actions!(schema);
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
        "aggregates" => json!(schemars::schema_for!(protein::AggregateOp)),
        "grouping" => json!(schemars::schema_for!(protein::GroupBy)),
        "link-endpoints" => json!(schemars::schema_for!(protein::LinkEndpoint)),
        "link-directions" => json!(schemars::schema_for!(protein::LinkDirection)),
        "date-fields" => json!(schemars::schema_for!(protein::WorkDateField)),
        "date-comparisons" => json!(schemars::schema_for!(protein::DateComparison)),
        "expressions" => json!(schemars::schema_for!(nucleus::geist::Expr)),
        "state-boundaries" => json!(schemars::schema_for!(nucleus::geist::graph::StateBoundary)),
        "graph-channels" => json!(schemars::schema_for!(nucleus::geist::graph::Channel)),
        "graph-sources" => json!(schemars::schema_for!(nucleus::geist::graph::Source)),
        "processors" => json!(schemars::schema_for!(nucleus::geist::graph::Processor)),
        "conversions" => json!(schemars::schema_for!(nucleus::geist::graph::Conversion)),
        "lifetimes" => json!(schemars::schema_for!(nucleus::geist::graph::Lifetime)),
        "delivery" => json!(schemars::schema_for!(nucleus::geist::stream::Delivery)),
        "overflow" => json!(schemars::schema_for!(nucleus::geist::stream::Overflow)),
        "media-formats" => json!(schemars::schema_for!(nucleus::geist::stream::Format)),
        "media-pixels" => json!(schemars::schema_for!(nucleus::geist::stream::Pixel)),
        "media-samples" => json!(schemars::schema_for!(nucleus::geist::stream::Sample)),
        "media-progress" => json!(schemars::schema_for!(nucleus::geist::stream::replies::Progress)),
        "owner-modes" => json!(schemars::schema_for!(nucleus::geist::extension::Kind)),
        "karma-inputs" => json!(schemars::schema_for!(nucleus::karma::GeistInput)),
        "karma-actions" => json!(schemars::schema_for!(nucleus::karma::GeistOperation)),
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
    if sync_panel::families().contains(&name) { return Ok("desktop"); }
    if inventory()[name]["parent"]["family"] == "engine" { return Ok("engine"); }
    if inventory()[name]["parent"]["family"] == "services" { return Ok("services"); }
    Ok(match name {
        "media-adapters" | "media-instructions" | "media-patches" | "media-events" | "area-events" | "selection" => "desktop",
        "presentation" | "document" | "workspace" | "settings" | "controls" | "component" | "files" | "display"
        | "properties" | "shortcuts" | "items" | "builders" | "bench" | "media" | "desktop-reads" | "desktop-events" | "motions" | "group-selectors" => "desktop",
        "organ" | "castle" | "placement" | "transfer-simulation" | "mesh" => "desktop",
        "studio" | "controller" | "controller-file" | "controller-service" => "desktop",
        "desktop-preferences" | "desktop-opening" | "desktop-mode" | "desktop-session" => "desktop",
        "board-arrangement" | "topology" | "area-drawing" => "desktop",
        "insight"|"insight-control"|"insight-panel"|"insight-update" => "desktop",
        "space-configuration"|"space-map"|"space-navigation"|"space-view"
        |"simulation-native"|"simulation-command"|"fiote-voice"=>"desktop",
        "media-request" | "speech" | "video" | "call" | "call-start" => "desktop",
        "design" | "desk" | "imported" | "simulation" | "simulation-edits" | "simulation-reads" => "design",
        "form-ops" | "form-triggers" | "form-effects" | "port-conversions" | "port-causality" => "laboratory",
        "protein" | "orders" | "predicates" => "protein",
        "geist" | "runtimes" | "expressions" | "domains" | "graph-sources" | "processors"
        | "conversions" | "lifetimes" | "delivery" | "overflow" | "media-formats" | "media-pixels"
        | "media-samples" | "graph-channels" | "state-boundaries" | "media-progress" | "owner-modes" => "geist",
        "jobs" | "methods" | "model" | "site" | "site-edits" | "studies" | "engineering"
        | "engineering-edits" | "ecad-prototype" | "ecad-fork" | "experiments" | "laboratory-members" => "laboratory",
        "aggregates" | "grouping" | "link-endpoints" | "link-directions" | "date-fields" | "date-comparisons" => "protein",
        "services" | "replies" => "services",
        "engine" | "canvas" | "mutation" | "scene" | "canvas-settings" | "canvas-components"
        | "scene-operations" | "karma" | "triggers" | "inputs" | "karma-inputs" | "karma-actions" => "engine",
        _ => return Err(format!("Unclassified native family {name}")),
    })
}

fn exposed(name: &str, owner: &Value) -> Option<Value> {
    let v = match name {
        id if sync_panel::families().contains(&id) => return Some(json!({
            "enum":owner[name],"owner_arguments":owner["sync_arguments"][name]})),
        "space-configuration"|"space-map"|"space-navigation"|"space-view"=>return Some(json!({
            "enum":owner[name],"owner_arguments":owner["space_arguments"].get(name)?})),
        "fiote-voice"=>return Some(json!({"enum":owner[name]})),
        "simulation-native"|"simulation-command"=>{
            let key=if name=="simulation-native"{"simulation_operation_schema"}else{"simulation_command_schema"};
            let mut schema=owner.get(key)?.as_object()?.clone();
            schema.insert("owner_arguments".into(),owner["simulation_arguments"].get(name)?.clone());
            return Some(json!({"enum":owner[name],"owner_variants":schema}));
        }
        "call-start" => {
            let names=owner[name]["enum"].as_array()?;
            let mut schemas=json!({});
            for intent in names {
                schemas[intent.as_str()?]=owner["media_controls_address"]["start"].clone();
            }
            return Some(json!({"enum":names,"owner_schemas":schemas}));
        }
        "shortcuts" => {
            return Some(
                json!({"enum":owner["commands"].as_array()?.iter().filter_map(|c|c["member"].as_str()?.strip_prefix("command/")).collect::<Vec<_>>()}),
            );
        }
        "settings" | "properties" => {
            // A nested owner still resolves references in the document
            // that declared it. Setting::Inspect needs the Inspect enum.
            let (group,key)=if name=="settings" {("workspace","Setting")} else {("component","Property")};
            let defs=&owner[group]["$defs"];
            let mut schema=defs.get(key)?.as_object()?.clone();
            schema.insert("$defs".into(),defs.clone());
            return Some(Value::Object(schema));
        }
        "jobs" | "methods" | "model" => return Some(json!({
            "enum":owner["commands"][name], "owner_arguments":owner["commands"]["arguments"][name],
        })),
        "site" | "site-edits" => {
            let key=if name=="site" {"operations"} else {"commands"};
            return Some(json!({"enum":owner["site"][key],"owner_arguments":owner["site"]["arguments"][key]}));
        }
        "media" => return Some(json!({"enum":owner["media"]["actions"],
            "owner_schemas":{"media/start":owner["media"]["start"]}})),
        "media-events" => return Some(json!({"enum":owner["media"]["events"],
            "owner_schemas":{"pulse":owner["media"]["event"]["schema"]}})),
        "area-events" => return Some(json!({"enum":owner["area_events"]})),
        "media-adapters" | "media-instructions" | "media-patches" => &owner["media"][name],
        "desktop-reads" => return Some(json!({"enum":owner["reads"],
            "owner_schemas":{"bench/position":owner["bench"]["position_arguments"]}})),
        "controller-file" | "controller-service" => return Some(json!({"enum":owner[name]})),
        "selection" => return Some(json!({"enum":owner["selection"]})),
        "desktop-events" => return Some(json!({"enum":owner["events"],
            "owner_arguments":owner["event_arguments"]})),
        "group-selectors" => return Some(json!({"enum":owner["bench"]["group"]["selectors"],
            "owner_variants":owner["bench"]["group"]["selector_schema"]})),
        "motions" => return Some(json!({"enum":owner["bench"]["motion"]["operations"],
            "owner_variants":owner["bench"]["motion"]["operation_schema"]})),
        "laboratory-members" => return Some(json!({"enum":owner["members"],
            "owner_arguments":owner["logic"]["arguments"]["members"]})),
        "form-ops" | "form-triggers" | "form-effects" | "port-conversions" | "port-causality" =>
            return Some(json!({"enum":owner["logic"][name],"owner_arguments":owner["logic"]["arguments"][name]})),
        "simulation" | "simulation-edits" | "simulation-reads" => {
            let v = &owner["simulation"];
            let members = v["reads"].as_array()?.iter().chain(v["actions"].as_array()?)
                .filter_map(Value::as_str).filter_map(|value| {
                    let op = value.strip_prefix("simulation/")?;
                    match name {
                        "simulation-edits" => op.strip_prefix("edit/"),
                        "simulation-reads" => (op=="proposal").then_some(value),
                        _ => (op!="proposal" && !op.starts_with("edit/")).then_some(op),
                    }
                }).collect::<Vec<_>>();
            return Some(json!({"enum":members,"owner_arguments":v["signatures"].get(name)?}));
        }
        "engineering" | "engineering-edits" | "ecad-prototype" | "ecad-fork" | "experiments" => {
            let spec = &owner["engineering"];
            let method = spec.get("method")?.as_str()?;
            if !owner["workers"].as_array()?.iter().any(|v| v == method) {
                return None;
            }
            let key = match name {
                "engineering" => "operations",
                "ecad-prototype" => "prototype_commands",
                "ecad-fork" => "fork_edits",
                "experiments" => "experiments",
                _ => "edits",
            };
            return Some(json!({"enum":spec[key],"owner_arguments":spec["arguments"][key]}));
        }
        "design" => return Some(json!({"enum":owner["members"]})),
        "bench" => {
            return Some(
                json!({"enum":owner["bench"]["actions"].as_object()?.keys().collect::<Vec<_>>(),
                    "owner_schemas":{"bench/target":owner["bench"]["target_arguments"]}}),
            );
        }
        "services.command" => return Some(json!({"enum":owner["commands"],
            "owner_arguments":owner["command_parameters"]})),
        family if family.starts_with("services.") => {
            let forms = &owner["requests"][family.strip_prefix("services.")?];
            return Some(json!({"enum":forms.as_object()?.keys().collect::<Vec<_>>(),
                "owner_arguments":forms}));
        }
        "services" | "replies" => {
            let arguments=if name=="services" {"parameters"} else {"reply_parameters"};
            return Some(json!({"enum":owner[name],"owner_arguments":owner[arguments]}));
        }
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
        if let Some(expected) = entry["resolved"].as_str() {
            if value != Some(expected) { invalid.push(expected.to_owned()); }
            native.push(expected.to_owned());
            continue;
        }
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
    unresolved_fields: usize,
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
    for name in ["desktop", "services", "design", "laboratory"] {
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
        let local = shape::fixed(name)?;
        let unavailable = catalog.is_none() && local.is_none();
        let stale = catalog
            .is_some_and(|v| v["version"] != 1 || v.get("owner").is_some_and(|o| o != owner));
        let registry = matches!(name.as_str(), "items" | "builders" | "studies");
        let mut review = local.or_else(||catalog.and_then(|v|exposed(name,v))
            .map(|schema|shape::review(row,&schema))).unwrap_or_default();
        let (required, actual, invalid) = if registry && let Some(v) = catalog {
            registrations(name, v, fields)
        } else {
            (fields.keys().cloned().collect(), std::mem::take(&mut review.names),
                review.incompatible.keys().cloned().collect())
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
                    || review.pending.contains_key(id.as_str())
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
        } else if !expected.is_subset(&ids) {
            "missing"
        } else if !additional.is_empty() {
            "unclassified"
        } else if review.unresolved_fields != 0 {
            "unresolved"
        } else {
            "described"
        };
        for counts in [&mut totals, by_owner.entry(owner.to_owned()).or_default()] {
            counts.declared += required.len();
            counts.duplicate += duplicate.len() + native_duplicate.len();
            counts.invalid += invalid.len();
            counts.unresolved_fields += review.unresolved_fields;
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
            "field_comparison":{"checked":review.checked_fields,"unresolved":review.unresolved_fields,
                "checked_native_signatures":review.native_signatures,
                "checked_named_references":review.named_references,
                "checked_json_values":review.json_values,
                "checked_codec_signatures":review.codec_signatures,
                "pending":review.pending,
                "wrongly_typed":review.incompatible},
            "declared":required,"unmatched":missing,"status":status,"additional":additional,
            "duplicate":duplicate,"native_duplicate":native_duplicate,"invalid":invalid});
        family["evidence"] = json!({
            "proposed":required.len(),
            "described":if unavailable { 0 } else { required.len() - missing.len() },
            "availability":if unavailable { "owner disconnected or not visible" } else { "resolve instance to determine grant" },
            "implemented": "see source handlers",
            "fixture":"unmeasured", "target_scene":"unmeasured",
            "case_sources":"handlers.cases"
        });
        if registry {
            family["independently_resolved"] = json!(fields.values().filter(|v|v["resolved"].is_string()).count());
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
        let Ok((identity, client)) = engine.behaviors.attachment(&name) else {
            continue;
        };
        let description = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.handle(actor, Intent::Describe(None)),
        )
        .await;
        let mut result = match description {
            Ok(Ok(v)) => extension(&name, &v),
            _ if actor.is_some() => continue,
            _ => json!({"status":"unreachable"}),
        };
        if operator(actor).is_ok() {
            match engine.behaviors.declaration(&name, &identity) {
                Ok(Some(declaration)) => {
                    result["registration"] = json!("declared");
                    result["declared"] = json!(declaration.members.len());
                    result["subject_kind"] = json!(declaration.subject_kind);
                    result["deployment"] = json!(declaration.deployment);
                    result["index"] = json!({"do":"discover","owner":"native",
                        "query":{"extension":name,"attachment":identity}});
                }
                Ok(None) => result["registration"] = json!("unreviewed"),
                Err(_) => result["status"] = json!("stale"),
            }
            result["attachment"] = json!(identity);
        }
        extensions.insert(name.clone(), result);
        attached.push(name);
    }
    let unclassified = extensions
        .iter()
        .filter(|(_, e)| e["status"] != "described" || e["registration"] == "unreviewed")
        .map(|(n, _)| n)
        .collect::<Vec<_>>();
    let status = if totals.missing != 0
        || totals.unresolved_fields != 0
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
    let implementation = report::implementation(&families, &extensions, &totals)?;
    let summary = format!(
        "{} of {} source operations described. {} missing, {} unavailable, {} duplicate, {} invalid, {} stale, {} additional. {} unresolved fields. {} unclassified extensions. Runtime behavior is unmeasured.",
        totals.described,
        totals.declared,
        totals.missing,
        totals.unavailable,
        totals.duplicate,
        totals.invalid,
        totals.stale,
        totals.additional,
        totals.unresolved_fields,
        unclassified.len()
    );
    Ok(
        json!({"version":1,"status":status,"summary":summary,"inventory":index::revision(),"declared":totals.declared,"described":totals.described,"missing":totals.missing,
        "unavailable":totals.unavailable,"execution":"unmeasured","deployments":deployments,
        "by_owner":by_owner,"totals":totals,"families":families,"attached":attached,"handlers":handlers(),
        "extensions":extensions,"unclassified":unclassified,"implementation":implementation,
        "connections":{"selection":"Choose an occurrence and inspect Rules and models.",
            "laboratory":"Review the binding and its role mappings in Geist.",
            "fiote":"Resolve the same typed offer in the authorized conversation.",
            "karma":"Choose the pinned behavior and map successful Condition readings.",
            "headless":"Use discover, offer and preview before an approved invocation.",
            "contract":nucleus::geist::graph::FORMAT},
        "evidence":{"source":"compiled inventory","case_verdicts":"external acceptance report",
            "target_scene":"unmeasured","restrictions":"Checked per subject and caller."}}),
    )
}
