use super::{Projection, Section, api, field, key, owner, projection, schema, section, version};
use crate::canvas::declaration::Item;
use serde_json::{Value, json};
use std::collections::BTreeMap;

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

pub fn accepts(key: &str, setting: &api::Setting, value: &Value) -> bool {
    setting.accepts(value)
        && match key {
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
    if item.state.contains_key("text") && item.state.contains_key("areas") {
        return Err(format!("Item {} declares text twice.", item.id));
    }
    Ok(())
}

pub fn area_fields(value: &Value, to_file: bool) -> Result<Value, String> {
    let mut data = BTreeMap::new();
    for (key, v) in value.as_object().ok_or("Expected an Area object.")? {
        let name = if to_file {
            key.strip_prefix("area.").unwrap_or(key).to_owned()
        } else if matches!(
            key.as_str(),
            "name" | "force" | "target" | "sort" | "scale" | "immunity" | "filter"
        ) {
            format!("area.{key}")
        } else {
            key.clone()
        };
        let v = match (to_file, name.as_str()) {
            (true, "filter") => {
                if let Some(raw) = v.as_str().filter(|s| s.trim_start().starts_with('{')) {
                    serde_json::from_str(raw).map_err(|_| "Invalid Area filter.")?
                } else {
                    v.clone()
                }
            }
            (false, "area.filter") if v.is_object() => json!(v.to_string()),
            _ => v.clone(),
        };
        if data.insert(name, v).is_some() {
            return Err("Duplicate Area property.".into());
        }
    }
    Ok(Value::Object(data.into_iter().collect()))
}

pub fn board_fields(value: &Value, to_file: bool) -> Result<Value, String> {
    let mut data = value.clone();
    if data.as_object().is_some_and(|o| o.is_empty()) {
        return Ok(data);
    }
    let regions = data
        .get_mut("areas")
        .and_then(Value::as_array_mut)
        .ok_or("Missing Kanban Areas.")?;
    for region in regions {
        let settings = region
            .get_mut("settings")
            .and_then(Value::as_object_mut)
            .ok_or("Missing Kanban settings.")?;
        let value = settings
            .get_mut("configuration")
            .ok_or("Missing Kanban Area configuration.")?;
        if to_file {
            let cfg = for_file("configuration", value)?;
            if cfg
                .get("protein")
                .and_then(|p| p.get("source"))
                .is_some_and(|v| v != "Local")
            {
                return Err("Remote Kanban inputs require their owner.".into());
            }
            *value = area_fields(&cfg, true)?;
        } else {
            if value
                .get("protein")
                .and_then(|p| p.get("source"))
                .is_some_and(|v| v != "Local")
            {
                return Err("Reconnect Kanban inputs with their owner.".into());
            }
            *value = json!(area_fields(value, false)?.to_string());
            settings.insert("activate".into(), Value::Bool(false));
        }
    }
    Ok(data)
}
