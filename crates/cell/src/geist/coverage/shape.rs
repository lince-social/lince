//! Compare named fields from owner schemas, including local references.
//! Compile-checked native worker signatures have a separate count. They
//! cannot attest to JSON codecs or a successful runtime invocation.
use super::*;

#[derive(Clone,Default,serde::Serialize)]
pub(super) struct Review {
    pub names: Vec<String>,
    pub checked_fields: usize,
    pub native_signatures: usize,
    pub pending: Fields<Vec<String>>,
    pub unresolved_fields: usize,
    pub incompatible: Fields<Vec<String>>,
}

fn canonical(ty:&str)->String {
    ty.chars().filter(|c| !c.is_whitespace()).collect()
}

fn primitive(ty:&str) -> Option<&'static str> {
    let mut v = ty;
    while let Some(inner) = ["Option<","Box<","Arc<","Rc<"].into_iter()
        .find_map(|prefix|v.strip_prefix(prefix)?.strip_suffix('>')) {
        v = inner;
    }
    Some(match v {
        "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize" => "integer",
        "String" | "str" | "char" => "string",
        "bool" => "boolean",
        "f32" | "f64" => "number",
        _ if v.starts_with("Vec<") || v.starts_with('[') => "array",
        _ if v.starts_with("BTreeMap<") || v.starts_with("HashMap<") => "object",
        _ => return None,
    })
}

// Only local references are allowed. A cyclic or unresolved reference
// remains in the work list. Do not accept one arm of a genuine union.
fn resolve<'a>(root:&'a Value,mut shape:&'a Value)->Option<&'a Value> {
    for _ in 0..16 {
        if let Some(path)=shape.get("$ref").and_then(Value::as_str) {
            shape=root.pointer(path.strip_prefix('#')?)?;
            continue;
        }
        let Some(arms)=["oneOf","anyOf","allOf"].into_iter()
            .find_map(|key|shape.get(key).and_then(Value::as_array)) else {return Some(shape)};
        let mut values=arms.iter().filter(|v|v["type"]!="null");
        let only=values.next()?;
        if values.next().is_some(){return Some(shape);}
        shape=only;
    }
    None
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
        let mut wire=member(schema,tag,id).and_then(|v|resolve(schema,v));
        if let Some(content) = row["content"].as_str() {
            wire=wire.and_then(|v|v["properties"].get(content)).and_then(|v|resolve(schema,v));
        }
        let signatures=schema.get("owner_arguments").and_then(Value::as_object);
        let declaration=signatures.and_then(|s|s.get(id)).and_then(Value::as_object);
        if let Some(declaration)=declaration {
            for name in declaration.keys().filter(|name|fields.get(*name).is_none()) {
                result.incompatible.entry(id.clone()).or_default()
                    .push(format!("Unexpected owner argument {name}"));
            }
        }
        for (name, native) in fields.as_object().into_iter().flatten() {
            let data = &info["fields"][name];
            let ty=canonical(native.as_str().unwrap_or_default());
            if signatures.is_some() {
                let actual=declaration.and_then(|fields|fields.get(name)).and_then(Value::as_str);
                if actual.map(canonical).as_deref()==Some(ty.as_str()) {
                    result.native_signatures+=1;
                } else {
                    result.incompatible.entry(id.clone()).or_default()
                        .push(format!("Field {name} expects {ty}, owner declares {actual:?}"));
                }
                continue;
            }
            let codec=!data["codec"].is_null() || data["custom_schema"]==true;
            let expected=primitive(&ty).filter(|_|!codec);
            let spec=wire.and_then(|v|v["properties"].get(name));
            let actual=spec.and_then(|v|resolve(schema,v)).and_then(explicit_type);
            match (expected,actual) {
                (Some(a),Some(b)) => {
                    result.checked_fields+=1;
                    if a!=b {
                        result.incompatible.entry(id.clone()).or_default()
                            .push(format!("Field {name} expects {a}, received {b}"));
                    }
                }
                (Some(_),None) if spec.is_none() && wire.is_some_and(|v|
                    v["additionalProperties"]==false && v["properties"].is_object()) => {
                    result.incompatible.entry(id.clone()).or_default()
                        .push(format!("Closed owner schema lacks field {name}"));
                }
                _=>{
                    let reason=if codec {"field codec"}
                        else if wire.is_none() {"member names only"}
                        else if spec.is_none() {"missing field declaration"}
                        else if expected.is_none() {"structured or aliased type"}
                        else {"no unambiguous wire type"};
                    result.pending.entry(id.clone()).or_default().push(format!("{name} ({ty}) {reason}"));
                    result.unresolved_fields+=1;
                }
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
