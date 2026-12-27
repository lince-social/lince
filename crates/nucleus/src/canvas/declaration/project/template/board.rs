use super::*;

fn local(value: &Value) -> bool {
    match value {
        Value::String(s) => {
            !crate::valid_uid(s, "r")
                && !s.starts_with("file:")
                && !s.trim_start().starts_with(['{', '['])
        }
        Value::Array(list) => list.iter().all(local),
        Value::Object(map) => map.iter().all(|(key, v)| match key.as_str() {
            "source" if !map.contains_key("columns") => {
                v.is_null() || v == "Local" || v == "record"
            }
            "assign" | "unassign" => v.as_array().is_some_and(Vec::is_empty),
            "organ"
            | "uid"
            | "uid_eq"
            | "uid_in"
            | "slug_eq"
            | "record_uid"
            | "file_origin"
            | "creation_assertions"
            | "create_everywhere"
            | "sound" => false,
            _ => !crate::valid_uid(key, "r") && local(v),
        }),
        _ => true,
    }
}

pub(super) fn prepare(data: &mut Value) -> Result<(), String> {
    if data.as_object().is_some_and(|o| o.is_empty()) {
        return Ok(());
    }
    let areas = data
        .get_mut("areas")
        .and_then(Value::as_array_mut)
        .ok_or("Missing Kanban Areas.")?;
    for area in areas {
        let settings = area
            .get_mut("settings")
            .and_then(Value::as_object_mut)
            .ok_or("Missing Kanban settings.")?;
        settings.insert("activate".into(), json!(false));
        let cfg = settings
            .get_mut("configuration")
            .and_then(Value::as_object_mut)
            .ok_or("Missing Kanban Area configuration.")?;
        if let Some(source) = cfg.get_mut("protein").and_then(Value::as_object_mut) {
            source.remove("draft");
        }
        if cfg.contains_key("changes") {
            cfg.insert("changes_enabled".into(), json!(false));
        }
        if let Some(overrides) = cfg.get("overrides")
            && ["enter", "leave"]
                .iter()
                .any(|k| overrides.get(*k).is_some())
        {
            return Err("Resolve column crossing overrides with the Kanban owner.".into());
        }
    }
    if !local(data) {
        return Err("Resolve local Kanban resources and assignments before exporting.".into());
    }
    fields::board_fields(data, false)?;
    Ok(())
}

pub(super) fn portable(data: &Value) -> bool {
    let mut expected = data.clone();
    prepare(&mut expected).is_ok() && expected == *data
}
