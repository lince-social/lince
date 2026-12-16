//! Compare named fields from owner schemas, including local references.
//! Compile-checked native worker signatures have a separate count. They
//! cannot attest to JSON codecs or a successful runtime invocation.
use super::*;

#[derive(Clone,Default,serde::Serialize)]
pub(super) struct Review {
    pub names: Vec<String>,
    pub checked_fields: usize,
    pub native_signatures: usize,
    pub named_references: usize,
    pub json_values: usize,
    pub codec_signatures: usize,
    pub pending: Fields<Vec<String>>,
    pub unresolved_fields: usize,
    pub incompatible: Fields<Vec<String>>,
}

fn canonical(ty:&str)->String {
    ty.chars().filter(|c| !c.is_whitespace()).collect()
}

fn underlying(ty: &str) -> &str {
    let mut v = ty;
    while let Some(inner) = ["Option<","Box<","Arc<","Rc<"].into_iter()
        .find_map(|prefix|v.strip_prefix(prefix)?.strip_suffix('>')) {
        v = inner;
    }
    v
}

fn primitive(ty:&str) -> Option<&'static str> {
    let v = underlying(ty);
    Some(match v {
        "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize" => "integer",
        "String" | "str" | "char" | "PathBuf" => "string",
        "bool" => "boolean",
        "f32" | "f64" => "number",
        _ if v.starts_with("Vec<") || v.starts_with('[') => "array",
        _ if v.starts_with("BTreeMap<") || v.starts_with("HashMap<")
            || v.starts_with("std::collections::BTreeMap<") => "object",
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

// Compare the name of a local definition as well as its existence. A
// matching title alone is insufficient and a name comparison does not
// claim that every field inside another owner has the correct codec.
fn reference(root: &Value, spec: &Value, ty: &str) -> bool {
    let mut name = underlying(ty);
    let mut field = spec;
    for _ in 0..16 {
        if let Some(path) = field.get("$ref").and_then(Value::as_str) {
            if name == "Self" {
                return path == "#" && root.is_object();
            }
            let Some(key) = path.strip_prefix("#/$defs/").or_else(|| path.strip_prefix("#/definitions/")) else {
                return false;
            };
            if key.contains('/') || name.rsplit("::").next() != Some(key) {
                return false;
            }
            // Follow aliases only to check that their final definition
            // exists. Cyclic alias chains are unresolved, not positive.
            return resolve(root, field).is_some_and(|v| v.as_object().is_some_and(|map| !map.is_empty()));
        }
        if let Some(arms) = ["anyOf", "oneOf", "allOf"].into_iter()
            .find_map(|k| field.get(k).and_then(Value::as_array))
        {
            let mut non_null = arms.iter().filter(|v| v["type"] != "null");
            let Some(only) = non_null.next() else { return false };
            if non_null.next().is_some() { return false; }
            field = only;
            continue;
        }
        if let Some(value) = name.strip_prefix("Fields<").and_then(|s| s.strip_suffix('>'))
            && explicit_type(field) == Some("object")
            && let Some(shape) = field.get("additionalProperties")
        {
            name = underlying(value);
            field = shape;
            continue;
        }
        break;
    }
    false
}

// Repeated names such as Action and Command acquire document-local numeric
// suffixes. Require both the local reference and the exact member set of
// its source type, including aliases imported as a different Rust name.
fn nested_reference(root:&Value, spec:&Value, declaration:&str, target:&Value) -> bool {
    let mut field=spec;
    for _ in 0..16 {
        let Some(arms)=["anyOf","oneOf","allOf"].into_iter()
            .find_map(|k|field.get(k).and_then(Value::as_array)) else {break;};
        let mut values=arms.iter().filter(|v|v["type"]!="null");
        let Some(only)=values.next() else {return false;};
        if values.next().is_some() {return false;}
        field=only;
    }
    let Some(path)=field["$ref"].as_str() else {return false;};
    let Some(symbol)=target["symbol"].as_str() else {return false;};
    if path=="#" {
        if target["source"]!=declaration {return false;}
    } else {
        let Some(key)=path.strip_prefix("#/$defs/").or_else(||path.strip_prefix("#/definitions/"))
            else {return false;};
        let Some(suffix)=key.strip_prefix(symbol) else {return false;};
        if !suffix.is_empty() && !suffix.parse::<u32>().is_ok_and(|n|n>=2 && n.to_string()==suffix) {
            return false;
        }
    }
    let Some(definition)=resolve(root,field) else {return false;};
    let (expected,mut actual)=if let Some(keys)=target["variants"].as_array() {
        (keys,variants(definition,target["tag"].as_str().unwrap_or_default()))
    } else if let Some(keys)=target["properties"].as_array() {
        let Some(fields)=definition["properties"].as_object() else {return false;};
        if explicit_type(definition)!=Some("object") {return false;}
        (keys,fields.keys().cloned().collect())
    } else {return false;};
    let mut required=expected.iter().filter_map(Value::as_str).collect::<Vec<_>>();
    if required.len()!=expected.len() || required.is_empty() {return false;}
    required.sort_unstable();
    actual.sort_unstable();
    actual==required
}

// Only the unconstrained JSON value schema (possibly annotated) matches
// serde_json::Value. A missing declaration or a typed object does not.
fn free_json(ty: &str, shape: &Value) -> bool {
    matches!(underlying(ty), "Value" | "serde_json::Value")
        && (shape.as_bool() == Some(true) || shape.as_object().is_some_and(|o| o.keys().all(|k|
            matches!(k.as_str(), "title" | "description" | "default" | "examples" | "deprecated"))))
}

fn decimal_wire(shape:&Value)->bool {
    let Some(required)=shape["required"].as_array() else { return false; };
    let fields=&shape["properties"];
    explicit_type(shape)==Some("object") && shape["additionalProperties"]==false
        && required.len()==2 && required.contains(&json!("scale")) && required.contains(&json!("value"))
        && fields.as_object().is_some_and(|fields|fields.len()==2)
        && explicit_type(&fields["scale"])==Some("integer")
        && explicit_type(&fields["value"])==Some("string")
}

// These declarations explicitly select a different wire type. Never infer
// a codec from the shape the client happened to return.
fn wire_alias(ty:&str,field:&Value,source:&str) -> Option<&'static str> {
    match (underlying(ty),field["codec"].as_str()) {
        ("DecimalValue",Some("decimal_operand")) if source=="protein-authority/src/query/predicate.rs::Predicate" => Some("string"),
        ("CanonicalHash",None) => Some("string"),
        ("nucleus::karma::CivilDateTime",None) if source=="engine/src/actions.rs::Action" => Some("string"),
        ("DurationMs",None) if source=="karma/src/program/ast/operation.rs::NodeOperation" => Some("integer"),
        ("DocumentId",None) if source=="nucleus/src/canvas/scene/operation.rs::Request" => Some("string"),
        ("ItemId",None) if source=="workspace/src/model.rs::Op" => Some("integer"),
        ("u128",None) if source=="component-hosts/src/lib.rs::PlacementEdit" &&
            field["serde"].as_array().is_some_and(|attrs|attrs.iter().any(|a|
                a.as_str().is_some_and(|s|s.contains("deserialize_with") && s.contains("\"placement_key\"")))) =>
            Some("string"),
        _=>None,
    }
}

// Keep the outstanding type visible without copying sample values,
// defaults or remote descriptions into the diagnostic.
fn wire_hint(spec:Option<&Value>,actual:Option<&str>)->String {
    let Some(mut field)=spec else { return String::new(); };
    for _ in 0..8 {
        if let Some(name)=field["$ref"].as_str().and_then(|s|s.strip_prefix("#/$defs/"))
            && name.len()<=112 && name.bytes().all(|c|c.is_ascii_alphanumeric() || b"_-.:".contains(&c)) {
            return format!(" (local reference {name})");
        }
        if let Some(arms)=field["anyOf"].as_array().or_else(||field["oneOf"].as_array()) {
            let mut variants=arms.iter().filter(|v|v["type"]!="null");
            if let Some(arm)=variants.next() && variants.next().is_none() { field=arm; continue; }
            return format!(" (union of {} arms)",arms.len());
        }
        break;
    }
    match actual {
        Some(t @ ("integer"|"number"|"boolean"|"object"|"array"|"string"))=>format!(" (wire {t})"),
        _=>" (unspecified wire type)".into(),
    }
}

pub(super) fn review(row:&Value, descriptor:&Value) -> Review {
    let tag = row["tag"].as_str().unwrap_or_default();
    let mut result = Review { names: variants(descriptor,tag), ..Review::default() };
    let declarations = descriptor.get("owner_variants").unwrap_or(descriptor);
    if descriptor.get("owner_variants").is_some() {
        // A handwritten list cannot stand in for a missing wire variant.
        let schema_names=variants(declarations,tag);
        for id in result.names.iter().chain(&schema_names) {
            if schema_names.iter().filter(|v|*v==id).count()!=1
                || result.names.iter().filter(|v|*v==id).count()!=1 {
                result.incompatible.entry(id.clone()).or_insert_with(||
                    vec!["The advertised member and payload schema disagree".into()]);
            }
        }
    }
    for (id, fields) in row["fields"].as_object().into_iter().flatten() {
        let info = &row["metadata"][id];
        let positional = info["form"] == "tuple";
        if !positional && info["form"] != "named" { continue; }
        // Some owners route several standalone struct schemas. Resolve
        // their local references in the selected schema, never a sibling.
        let standalone=descriptor["owner_schemas"].get(id);
        let schema=standalone.unwrap_or(declarations);
        let mut payload=standalone.or_else(||member(schema,tag,id));
        if standalone.is_some() && !schema.is_object() {
            result.incompatible.entry(id.clone()).or_default()
                .push("Missing operation schema".into());
        }
        if let Some(content) = row["content"].as_str() {
            payload=payload.and_then(|v|resolve(schema,v)).and_then(|v|v["properties"].get(content));
        }
        // A one-element Rust variant is a serde newtype, even when its
        // argument is an array. Keep its original reference for comparison.
        // Larger tuples use positional schemas in 2020-12 or draft 7.
        let wire=payload.and_then(|v|resolve(schema,v));
        let arity=fields.as_object().map_or(0, |f|f.len());
        let positions=wire.and_then(|v|v["prefixItems"].as_array().or_else(||v["items"].as_array()));
        let signatures=schema.get("owner_arguments").and_then(Value::as_object);
        let declaration=signatures.and_then(|s|s.get(id)).and_then(Value::as_object);
        if positional && arity > 1 && signatures.is_none() && let Some(body)=wire
            && (positions.is_some_and(|args| args.len() != arity)
                || ["minItems","maxItems"].into_iter().any(|k|
                    body[k].as_u64().is_some_and(|count|count != arity as u64))
                || explicit_type(body).is_some_and(|kind|kind != "array")) {
            result.incompatible.entry(id.clone()).or_default()
                .push(format!("Expected {arity} positional arguments"));
        }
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
            let spec=if !positional {
                wire.and_then(|v|v["properties"].get(name))
            } else if arity == 1 {
                payload
            } else {
                positions.and_then(|args|args.get(name.parse::<usize>().ok()?))
            };
            let resolved=spec.and_then(|v|resolve(schema,v));
            let actual=resolved.and_then(explicit_type);
            let source=row["declaration"].as_str().unwrap_or_default();
            if let Some(kind)=wire_alias(&ty,data,source) {
                if actual==Some(kind) { result.codec_signatures+=1; }
                else { result.incompatible.entry(id.clone()).or_default()
                    .push(format!("Field {name} requires {kind} for {ty}")); }
                continue;
            }
            if !codec && matches!(underlying(&ty),"DecimalValue"|"nucleus::DecimalValue"|"crate::DecimalValue") {
                if resolved.is_some_and(decimal_wire) { result.codec_signatures+=1; }
                else { result.incompatible.entry(id.clone()).or_default()
                    .push(format!("Field {name} requires the exact decimal scale and value")); }
                continue;
            }
            if !codec && let Some(target)=row["nested_shapes"].get(&ty) {
                if spec.is_some_and(|v|nested_reference(schema,v,source,target)) {
                    result.named_references+=1;
                } else {
                    result.incompatible.entry(id.clone()).or_default()
                        .push(format!("Field {name} must reference {}",target["source"]));
                }
                continue;
            }
            if !codec && expected.is_none() && spec.is_some_and(|v| reference(schema, v, &ty)) {
                result.named_references += 1;
                continue;
            }
            if !codec && resolved.is_some_and(|shape| free_json(&ty, shape)) {
                result.json_values += 1;
                continue;
            }
            if matches!(data["codec"].as_str(), Some("super::graph::counter" | "nucleus::geist::graph::counter"))
                && ty == "u64" {
                if actual == Some("string") {
                    result.codec_signatures += 1;
                } else {
                    result.incompatible.entry(id.clone()).or_default()
                        .push(format!("Field {name} requires a string for the canonical counter"));
                }
                continue;
            }
            match (expected,actual) {
                (Some(a),Some(b)) => {
                    result.checked_fields+=1;
                    if a!=b {
                        result.incompatible.entry(id.clone()).or_default()
                            .push(format!("Field {name} expects {a}, received {b}"));
                    }
                }
                (Some(_),None) if !positional && spec.is_none() && wire.is_some_and(|v|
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
                    let detail=wire_hint(spec,actual);
                    result.pending.entry(id.clone()).or_default().push(format!("{name} ({ty}) {reason}{detail}"));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_frame_arguments_match_the_independent_catalogue() {
        let source = transport::protocol::frame_arguments();
        for family in ["services","replies"] {
            let row=&inventory()[family];
            let expected=row["fields"].as_object().unwrap();
            let fields=source[family].as_object().unwrap();
            let names=fields.keys().collect::<BTreeSet<_>>();
            assert_eq!(names,expected.keys().collect::<BTreeSet<_>>());
            let mut schema=json!({"enum":names,"owner_arguments":fields});
            let check=review(row,&schema);
            assert!(check.incompatible.is_empty(),"{family} {:?}",check.incompatible);
            assert_eq!(check.unresolved_fields,0);
            assert_eq!(check.native_signatures, expected.values().map(|v|
                v.as_object().unwrap().len()).sum::<usize>());
            let member=if family=="services" {"act"} else {"action_ok"};
            schema["owner_arguments"][member]["id"]=json!("u64");
            let wrong=review(row,&schema);
            assert!(wrong.incompatible.contains_key(member));
        }
    }

    #[test]
    fn positional_variants_keep_newtype_shape_order_and_arity() {
        let row=json!({"tag":"op","content":"args",
            "metadata":{"point":{"form":"tuple"},"pair":{"form":"tuple"},"samples":{"form":"tuple"}},
            "fields":{"point":{"0":"Box<Point>"},"pair":{"0":"bool","1":"u32"},"samples":{"0":"Vec<f64>"}}});
        let mut schema=json!({"$defs":{"Point":{"type":"object"}},"oneOf":[
            {"properties":{"op":{"const":"point"},"args":{"$ref":"#/$defs/Point"}}},
            {"properties":{"op":{"const":"pair"},"args":{"type":"array","minItems":2,"maxItems":2,
                "prefixItems":[{"type":"boolean"},{"type":"integer"}]}}},
            {"properties":{"op":{"const":"samples"},"args":{"type":"array","items":{"type":"number"}}}}
        ]});
        let valid=review(&row,&schema);
        assert_eq!(valid.named_references,1);
        assert_eq!(valid.checked_fields,3);
        assert_eq!(valid.unresolved_fields,0);
        assert!(valid.incompatible.is_empty());
        let pair=&mut schema["oneOf"][1]["properties"]["args"];
        *pair=json!({"type":"array","items":[{"type":"integer"},{"type":"boolean"}]});
        assert_eq!(review(&row,&schema).incompatible["pair"].len(),2);
        schema["oneOf"][1]["properties"]["args"]["items"]=json!([{"type":"boolean"}]);
        assert!(review(&row,&schema).incompatible["pair"].iter().any(|m|m.contains("positional")));
    }

    #[test]
    fn positional_external_tag_and_owner_signatures_must_match_the_payload() {
        let row=json!({"metadata":{"Set":{"form":"tuple"}},"fields":{"Set":{"0":"u32","1":"bool"}}});
        let wire=json!({"oneOf":[{"properties":{"Set":{"type":"array",
            "items":[{"type":"integer"},{"type":"boolean"}]}}}]});
        let check=review(&row,&wire);
        assert_eq!(check.checked_fields,2);
        assert!(check.incompatible.is_empty());
        let mut owner=json!({"enum":["Set"],"owner_arguments":{"Set":{"0":"u32","1":"bool"}}});
        assert_eq!(review(&row,&owner).native_signatures,2);
        owner["owner_arguments"]["Set"]=json!({"0":"u32","2":"bool"});
        assert_eq!(review(&row,&owner).incompatible["Set"].len(),2);
    }

    #[test]
    fn references_resolve_the_declared_name_and_refuse_ambiguity() {
        let root = json!({"$defs":{
            "Point":{"type":"object","properties":{"x":{"type":"number"}}},
            "Other":{"type":"object"},
            "Alias":{"$ref":"#/$defs/Alias"}
        }});
        let point = json!({"$ref":"#/$defs/Point"});
        assert!(reference(&root, &point, "Box<crate::Point>"));
        assert!(reference(&root, &json!({"anyOf":[point,{"type":"null"}]}), "Option<Point>"));
        assert!(reference(&root, &json!({"type":"object","additionalProperties":point}), "Fields<Point>"));
        assert!(!reference(&root, &point, "Other"));
        assert!(!reference(&root, &json!({"$ref":"#/$defs/Lost"}), "Lost"));
        assert!(!reference(&root, &json!({"$ref":"#/$defs/Alias"}), "Alias"));
        assert!(!reference(&root, &json!({"anyOf":[point,{"type":"string"}]}), "Point"));
        assert!(!reference(&root, &json!({"title":"Point"}), "Point"));
        assert!(!reference(&root, &json!({"$ref":"some-file.json#/$defs/Point"}), "Point"));
        assert!(free_json("serde_json::Value", &json!(true)));
        assert!(free_json("Option<Value>", &json!({"default":null})));
        assert!(!free_json("Value", &json!({"type":"object"})));
        assert!(!free_json("Point", &json!({})));
    }

    #[test]
    fn numbered_local_references_must_match_the_correct_owner() {
        let row=json!({"declaration":"owner.rs::Action","tag":"op",
            "fields":{"trust":{"request":"ClaimCommand"}},
            "metadata":{"trust":{"form":"named","fields":{"request":{}}}},
            "nested_shapes":{"ClaimCommand":{"source":"claim.rs::Command",
                "symbol":"Command","tag":"kind","variants":["preview","publish"]}}});
        let mut schema=json!({"$defs":{
            "Command":{"oneOf":[{"properties":{"kind":{"const":"other"}}}]},
            "Command2":{"oneOf":[{"properties":{"kind":{"const":"publish"}}},
                {"properties":{"kind":{"const":"preview"}}}]}
        },"properties":{"op":{"const":"trust"},"request":{"$ref":"#/$defs/Command2"}}});
        assert_eq!(review(&row,&schema).named_references,1);
        for wrong in ["#/$defs/Command","#/$defs/Command3","#","external.json#/$defs/Command2"] {
            schema["properties"]["request"]["$ref"]=json!(wrong);
            assert!(review(&row,&schema).incompatible.contains_key("trust"));
        }
        schema["properties"]["request"]["$ref"]=json!("#/$defs/Command2");
        schema["$defs"]["Command2"]["oneOf"][0]["properties"]["kind"]["const"]=json!("preview");
        assert!(review(&row,&schema).incompatible.contains_key("trust"));
        let target=json!({"source":"ask.rs::Consent","symbol":"Consent","properties":["ask","answer"]});
        let root=json!({"$defs":{"Consent":{"type":"object","properties":{"ask":{},"receive":{}}},
            "Consent2":{"type":"object","properties":{"ask":{},"answer":{}}}}});
        assert!(nested_reference(&root,&json!({"$ref":"#/$defs/Consent2"}),"other",&target));
        assert!(!nested_reference(&root,&json!({"$ref":"#/$defs/Consent"}),"other",&target));
    }

    #[test]
    fn typed_counters_decimal_and_opaque_ids_reject_wrong_wire_shapes() {
        let decimal=json!(schemars::schema_for!(nucleus::DecimalValue));
        let wire=resolve(&decimal,&decimal).unwrap();
        assert!(decimal_wire(wire),"{wire}");
        for (key,value) in [("value","integer"),("scale","string")] {
            let mut changed=wire.clone();
            changed["properties"][key]["type"]=json!(value);
            assert!(!decimal_wire(&changed));
        }
        let row=json!({"fields":{"hash":{"digest":"CanonicalHash"}},
            "metadata":{"hash":{"form":"named","fields":{"digest":{}}}}});
        let mut schema=json!({"oneOf":[{"properties":{"hash":{"type":"object",
            "properties":{"digest":{"type":"string"}}}}}]});
        assert_eq!(review(&row,&schema).codec_signatures,1);
        schema["oneOf"][0]["properties"]["hash"]["properties"]["digest"]["type"]=json!("integer");
        assert!(review(&row,&schema).incompatible.contains_key("hash"));
        assert_eq!(wire_hint(Some(&json!({"default":"private","description":"private"})),None),
            " (unspecified wire type)");
    }

    #[test]
    fn clip_duration_schema_and_codec_are_both_canonical_decimal_strings() {
        use nucleus::geist::stream::Format;
        let comparison = fixed("media-formats").unwrap().unwrap();
        assert_eq!(comparison.codec_signatures, 1);
        let mut clip = json!({"kind":"clip","codec":"test","bytes":4,"duration_ns":u64::MAX.to_string()});
        let parsed: Format = serde_json::from_value(clip.clone()).unwrap();
        assert_eq!(json!(parsed), clip);
        for invalid in [json!(1), json!("01"), json!("+1"), json!("18446744073709551616")] {
            clip["duration_ns"] = invalid;
            assert!(serde_json::from_value::<Format>(clip.clone()).is_err());
        }
    }
}
