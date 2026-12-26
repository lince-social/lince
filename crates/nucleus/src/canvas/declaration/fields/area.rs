use super::{super::project::safety::private, for_file};
use serde_json::{Value, json};

const FIELDS: &[(&str, &str)] = &[
    ("area.name", "name"),
    ("area.force", "force"),
    ("area.target", "target"),
    ("area.sort", "sort"),
    ("area.scale", "scale"),
    ("area.immunity", "immunity"),
    ("area.filter", "filter"),
    ("area.changes.enter", "enter"),
    ("area.changes.leave", "leave"),
    ("area.changes.off", "changes_off"),
    ("area.creation.assertions", "creation_assertions"),
    ("area.creation.everywhere", "create_everywhere"),
    ("area.background", "background"),
    ("area.sound.enabled", "sound_enabled"),
    ("area.sound.volume", "sound_volume"),
];

const NATIVE: &[&str] = &["name", "target", "immunity", "scale", "filter"];

fn project(value: &Value, to_file: bool, board: bool) -> Result<Value, String> {
    let mut data = serde_json::Map::new();
    for (key, v) in value.as_object().ok_or("Expected an Area object.")? {
        let mapped = FIELDS.iter().find_map(|(scene, file)| {
            if to_file {
                (*scene == key).then_some(*file)
            } else {
                (*file == key).then_some(*scene)
            }
        });
        let name = if let Some(name) = mapped {
            name.to_owned()
        } else if board && to_file && NATIVE.contains(&key.as_str()) {
            format!("column_{key}")
        } else if board
            && !to_file
            && key
                .strip_prefix("column_")
                .is_some_and(|k| NATIVE.contains(&k))
        {
            key["column_".len()..].to_owned()
        } else if board && key == if to_file { "scene_area" } else { "overrides" } {
            if to_file { "overrides" } else { "scene_area" }.to_owned()
        } else if matches!(
            key.as_str(),
            "shape" | "reach" | "depth" | "right_edge_outside"
        ) || board
            && matches!(
                key.as_str(),
                "attraction_enabled"
                    | "change_filter"
                    | "changes"
                    | "changes_enabled"
                    | "color"
                    | "direction"
                    | "force_mode"
                    | "include_right_edge"
                    | "opacity"
                    | "protein"
                    | "sorting"
                    | "strength"
            )
        {
            key.clone()
        } else {
            return Err("Resolve the private or unsupported Area property with its owner.".into());
        };
        let projected = match (to_file, name.as_str()) {
            (true, "overrides") | (false, "scene_area") => project(v, to_file, false)?,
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
        if data.insert(name, projected).is_some() {
            return Err("Duplicate Area property.".into());
        }
    }
    let data = Value::Object(data);
    if private(&data) {
        return Err("Keep private Area resources with their owner.".into());
    }
    Ok(data)
}

pub fn area_fields(value: &Value, to_file: bool) -> Result<Value, String> {
    project(value, to_file, false)
}

fn source(config: &mut Value) -> Result<(), String> {
    for key in ["protein", "filter", "change_filter"] {
        let Some(source) = config.get_mut(key) else {
            continue;
        };
        if source
            .get("source")
            .is_some_and(|v| !v.is_null() && v != "Local")
        {
            return Err("Reconnect remote Kanban inputs with their owner.".into());
        }
        if let Some(query) = source.get_mut("draft").and_then(|d| d.get_mut("query")) {
            if let Some(text) = query.as_str().filter(|s| s.trim_start().starts_with('{')) {
                *query = serde_json::from_str(text).map_err(|_| "Invalid Kanban query.")?;
            }
            if query.is_object() && (query["source"] != "record" || query.get("organ").is_some()) {
                return Err("Use local Record queries for Kanban Areas.".into());
            }
        }
    }
    Ok(())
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
        if settings
            .keys()
            .any(|k| !matches!(k.as_str(), "configuration" | "activate"))
            || settings.get("activate").is_some_and(|v| !v.is_boolean())
        {
            return Err("Unsupported Kanban Area setting.".into());
        }
        let value = settings
            .get_mut("configuration")
            .ok_or("Missing Kanban Area configuration.")?;
        if to_file {
            let mut cfg = for_file("configuration", value)?;
            source(&mut cfg)?;
            *value = project(&cfg, true, true)?;
        } else {
            let mut cfg = project(value, false, true)?;
            source(&mut cfg)?;
            if cfg.get("changes").is_some() {
                cfg["changes_enabled"] = json!(false);
            }
            if let Some(overrides) = cfg.get_mut("scene_area")
                && [
                    "area.changes.enter",
                    "area.changes.leave",
                    "area.changes.off",
                ]
                .iter()
                .any(|key| overrides.get(*key).is_some())
            {
                overrides["area.changes.off"] = json!(true);
            }
            if private(&cfg) {
                return Err("Remove private data from the Kanban settings.".into());
            }
            *value = json!(cfg.to_string());
            settings.insert("activate".into(), Value::Bool(false));
        }
    }
    Ok(data)
}
