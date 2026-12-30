use super::{Projection, Section, api, field, key, owner, projection, schema, section, version};
use crate::canvas::declaration::Item;
use serde_json::{Value, json};

pub fn safe_link(address: &str) -> bool {
    address.is_empty()
        || (!address.chars().any(|c| c.is_control() || c.is_whitespace())
            && url::Url::parse(address).is_ok_and(|url| {
                matches!(url.scheme(), "https" | "http")
                    && url.host().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            }))
}

fn text_areas(value: &Value) -> bool {
    let Some(areas) = value.as_array().filter(|a| a.len() <= 128) else {
        return false;
    };
    areas.iter().all(|area| {
        area.get("text")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.contains('\0') && s.chars().count() <= 4096)
            && area.as_object().is_some_and(|fields| {
                fields.iter().all(|(key, value)| match key.as_str() {
                    "text" => true,
                    "editable" | "wrap" => value.is_boolean(),
                    "overflow" => matches!(value.as_str(), Some("grow" | "scroll")),
                    "size" => value.as_f64().is_some_and(|v| (4.0..=256.0).contains(&v)),
                    "rect" => {
                        value.is_null()
                            || value.as_array().is_some_and(|rect| {
                                rect.len() == 4
                                    && rect.iter().enumerate().all(|(i, n)| {
                                        n.as_f64().is_some_and(|v| {
                                            let min = if i < 2 { 0. } else { 1. };
                                            (min..=100_000.).contains(&v)
                                        })
                                    })
                            })
                    }
                    _ => false,
                })
            })
    })
}

fn calendar_area(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    let query = &value["query"];
    fields.len() == 2
        && value["name"].as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
        })
        && query["source"] == "record"
        && query.get("organ").is_none()
        && query.to_string().len() <= 128
        && !super::super::project::safety::private(value)
}

pub fn simulation(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.iter().all(|(key, value)| match key.as_str() {
            "scenario" | "count" | "through" | "set_name" => value.as_str().is_some_and(|s| {
                s.len() <= 256 && !s.chars().any(char::is_control) && !s.contains("file:")
            }),
            "current_database" => value == false,
            "selected_cell" => value == "a",
            "source" | "output" => value == "Private",
            "run" | "saved_set" => value.is_null(),
            "record" => value == "",
            "assumptions" => value.as_array().is_some_and(Vec::is_empty),
            _ => false,
        })
    })
}

pub fn accepts(key: &str, setting: &api::Setting, value: &Value) -> bool {
    setting.accepts(value)
        && match key {
            "lynx.behavior" => value.as_str().is_some_and(|s| s.is_empty() ||
                serde_json::from_str::<Value>(s).is_ok_and(|v| v.as_object().is_some_and(|fields| {
                    fields.keys().all(|key| matches!(key.as_str(),"mode"|"pose"|"hold_seconds"|"glance_seconds"|"weights"|"radius"|"paw"|"mind"|"objects"))
                        && !super::super::project::safety::private(&v)
                }))),
            "sand.areas" => value
                .as_str()
                .and_then(|raw| serde_json::from_str(raw).ok())
                .as_ref()
                .is_some_and(text_areas),
            "calendar.area" => value
                .as_str()
                .and_then(|raw| serde_json::from_str(raw).ok())
                .as_ref()
                .is_some_and(calendar_area),
            "ide.autosave" => matches!(value.as_i64(), Some(0 | 2 | 5)),
            "calendar.zone" | "castle.zone" => value
                .as_str()
                .is_some_and(|s| s.parse::<crate::schedule::Tz>().is_ok()),
            "sand.name" | "sand.event" | "sand.toggles" | "page" => value
                .as_str()
                .is_some_and(|s| !s.chars().any(char::is_control)),
            "link.url" => value.as_str().is_some_and(safe_link),
            _ => true,
        }
}

pub fn for_file(key: &str, value: &Value) -> Result<Value, String> {
    let value = decoded(key, value)?;
    if key == "sand.areas" && !text_areas(&value) {
        return Err("Invalid Sand text area.".into());
    }
    if super::super::project::safety::private(&value) {
        return Err("This field contains private credentials or a file grant.".into());
    }
    Ok(value)
}

fn decoded(key: &str, value: &Value) -> Result<Value, String> {
    match projection(key) {
        Projection::Scalar => Ok(value.clone()),
        Projection::Protein
            if value.as_str().is_some_and(|s| {
                s.is_empty() || crate::valid_uid(s, "r") || crate::valid_slug(s)
            }) =>
        {
            Ok(value.clone())
        }
        Projection::Protein | Projection::Structured => {
            let parsed: Value = serde_json::from_str(
                value
                    .as_str()
                    .ok_or("Expected structured component data.")?,
            )
            .map_err(|_| "Invalid structured component data.")?;
            if !parsed.is_object() && !parsed.is_array() {
                return Err("Expected a structured field.".into());
            }
            if projection(key) == Projection::Protein
                && (parsed["source"] != "record" || parsed.get("organ").is_some())
            {
                return Err("This query requires its original owner.".into());
            }
            Ok(parsed)
        }
    }
}

pub fn for_canvas(key: &str, value: &Value) -> Result<Value, String> {
    match projection(key) {
        Projection::Scalar => Ok(value.clone()),
        Projection::Protein => {
            if let Some(s) = value.as_str() {
                if s.is_empty() || crate::valid_uid(s, "r") || crate::valid_slug(s) {
                    return Ok(value.clone());
                }
                return Err("Use a saved Protein or a structured Record query.".into());
            }
            if value["source"] != "record" || value.get("organ").is_some() {
                return Err("Use a local Record query.".into());
            }
            Ok(json!(value.to_string()))
        }
        Projection::Structured if key == "sand.areas" && !text_areas(value) => {
            Err("Invalid Sand text area.".into())
        }
        Projection::Structured if value.is_object() || value.is_array() => {
            Ok(json!(value.to_string()))
        }
        Projection::Structured => Err("Expected structured component data.".into()),
    }
}

pub fn validate_item(item: &Item) -> Result<(), String> {
    if item.schema == 0 {
        return Err(format!("Item {} needs a positive schema version.", item.id));
    }
    let Some(kind) = owner(&item.kind).filter(|_| item.schema == version()) else {
        return Ok(());
    };
    if item.config.is_empty() && item.state.is_empty() {
        return Ok(());
    }
    let fields = schema(kind);
    for (values, state) in [(&item.config, false), (&item.state, true)] {
        for (name, value) in values {
            if state
                && name == "text"
                && matches!(
                    item.kind.as_str(),
                    "note" | "text-sand" | "editable-sand" | "square"
                )
            {
                if !value
                    .as_str()
                    .is_some_and(|s| !s.contains('\0') && s.chars().count() <= 4096)
                {
                    return Err(format!("Item {} has invalid text.", item.id));
                }
                continue;
            }
            let failed = || format!("Invalid {} field {} on item {}.", item.kind, name, item.id);
            let key = key(&item.kind, name).ok_or_else(failed)?;
            if (section(key) == Section::State) != state || field(key) != name {
                return Err(failed());
            }
            let wire = for_canvas(key, value).map_err(|_| failed())?;
            if !fields.get(key).is_some_and(|s| accepts(key, s, &wire)) {
                return Err(failed());
            }
        }
    }
    if kind == "boards.calendar"
        && item.state.contains_key("year") != item.state.contains_key("month")
    {
        return Err(format!(
            "Calendar {} needs a year and month together.",
            item.id
        ));
    }
    if kind == "boards.calendar"
        && let (Some(start), Some(end)) = (
            item.state.get("start").and_then(Value::as_i64),
            item.state.get("end").and_then(Value::as_i64),
        )
        && start > end
    {
        return Err(format!("Calendar {} starts after its end date.", item.id));
    }
    if kind == "spaces.simulation" && item.state.get("data").is_some_and(|v| !simulation(v)) {
        return Err(format!(
            "Review private Simulation inputs in {} with its owner.",
            item.id
        ));
    }
    if item.state.contains_key("text") && item.state.contains_key("areas") {
        return Err(format!("Item {} declares text twice.", item.id));
    }
    Ok(())
}
