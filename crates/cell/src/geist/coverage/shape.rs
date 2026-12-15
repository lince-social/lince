//! Compare primitives on tagged object fields where both source and wire
//! carry an explicit primitive. A reference, codec or untyped catalogue
//! requires a separate owner case. Lack of a type is never treated as a pass.
use super::*;

#[derive(Clone,Default,serde::Serialize)]
pub(super) struct Review {
    pub names: Vec<String>,
    pub checked_fields: usize,
    pub unresolved_fields: usize,
    pub incompatible: Fields<Vec<String>>,
}

fn primitive(ty:&str) -> Option<&'static str> {
    let mut v = ty;
    while let Some(inner) = v.strip_prefix("Option < ").and_then(|s| s.strip_suffix(" >")) {
        v = inner;
    }
    Some(match v {
        "u8" | "u16" | "u32" | "i8" | "i16" | "i32" => "integer",
        "String" => "string",
        "bool" => "boolean",
        "f32" | "f64" => "number",
        _ => return None,
    })
}

fn member<'a>(schema:&'a Value, tag:&str, name:&str) -> Option<&'a Value> {
    for key in ["oneOf","anyOf","allOf"] {
        for v in schema[key].as_array().into_iter().flatten() {
            if let Some(found) = member(v,tag,name) { return Some(found); }
        }
    }
    if tag.is_empty() { return schema["properties"].get(name); }
    let variant = &schema["properties"][tag];
    (variant["const"] == name || variant["enum"].as_array()
        .is_some_and(|ids| ids.len() == 1 && ids[0] == name)).then_some(schema)
}

fn explicit_type(schema:&Value) -> Option<&str> {
    schema["type"].as_str().or_else(|| {
        let mut kinds = schema["type"].as_array()?.iter().filter_map(Value::as_str).filter(|k| *k!="null");
        let first = kinds.next()?;
        kinds.next().is_none().then_some(first)
    })
}

pub(super) fn review(row:&Value, schema:&Value) -> Review {
    let tag = row["tag"].as_str().unwrap_or_default();
    let mut result = Review { names: variants(schema,tag), ..Review::default() };
    for (id, fields) in row["fields"].as_object().into_iter().flatten() {
        let info = &row["metadata"][id];
        if info["form"] != "named" { continue; }
        let mut wire = member(schema,tag,id);
        if let Some(content) = row["content"].as_str() {
            wire = wire.and_then(|v|v["properties"].get(content));
        }
        for (name, native) in fields.as_object().into_iter().flatten() {
            let data = &info["fields"][name];
            let expected = native.as_str().and_then(primitive)
                .filter(|_| data["codec"].is_null() && data["custom_schema"]!=true);
            let actual = wire.and_then(|v|v["properties"].get(name)).and_then(explicit_type);
            match (expected,actual) {
                (Some(a),Some(b)) => {
                    result.checked_fields+=1;
                    if a!=b {
                        result.incompatible.entry(id.clone()).or_default()
                            .push(format!("Field {name} expects {a}, received {b}"));
                    }
                }
                _=>result.unresolved_fields+=1,
            }
        }
    }
    result
}

// The source catalogue is immutable for this process. Keep the small list
// comparison, not a second full copy of every schemars tree at idle.
pub(super) fn fixed(name:&str) -> Result<Option<Review>,String> {
    static LOCAL: OnceLock<Result<Fields<Review>,String>> = OnceLock::new();
    let entries = LOCAL.get_or_init(|| {
        let mut map = Fields::new();
        for (family,row) in inventory().as_object().ok_or("Missing source families")? {
            if let Some(schema)=direct(family)? { map.insert(family.clone(), review(row,&schema)); }
        }
        Ok(map)
    }).as_ref().map_err(Clone::clone)?;
    Ok(entries.get(name).cloned())
}
