use super::*;
use std::collections::BTreeMap;

/// Generate only a bounded validation probe. Never execute a generated
/// command, subscription, file operation or external service request.
pub(super) fn example(root: &Value, shape: &Value, depth: usize, budget: &mut usize) -> Option<Value> {
    if depth > 16 || *budget == 0 { return None; }
    *budget -= 1;
    if let Some(r) = shape["$ref"].as_str() {
        match r.rsplit('/').next()? {
            "TimestampMs" => return Some(json!("2026-01-01T12:00:00.000Z")),
            "TimeZoneId" => return Some(json!("UTC")),
            "CivilDateTime" => return Some(json!("2026-01-01T12:00:00.000")),
            "CivilTime" => return Some(json!("12:00:00.000")),
            "CanonicalHash" => return Some(json!(format!("sha256:{}","1".repeat(64)))),
            "DecimalValue" | "DecimalValueWire" => return Some(json!(nucleus::DecimalValue::from_integer(1))),
            _ => {}
        }
        return example(root,root.pointer(r.strip_prefix('#')?)?,depth+1,budget);
    }
    if let Some(value) = shape.get("const").or_else(|| shape["enum"].get(0))
        .or_else(|| shape.get("default")) {
        return Some(value.clone());
    }
    for key in ["oneOf","anyOf"] {
        if let Some(values) = shape[key].as_array() {
            return values.iter().find_map(|v| example(root,v,depth+1,budget));
        }
    }
    let ty = shape["type"].as_str().or_else(|| shape["type"].get(0)?.as_str());
    Some(match ty {
        Some("null") => Value::Null,
        Some("boolean") => json!(false),
        Some("integer" | "number") => json!(1),
        Some("string") => json!(match shape["format"].as_str() {
            Some("date-time") => "2000-01-01T00:00:00Z",
            Some("date") => "2000-01-01",
            _ => "1",
        }),
        Some("array") => {
            let mut values = Vec::new();
            let count = shape["minItems"].as_u64().unwrap_or_default();
            if count > 64 { return None; }
            for index in 0..count as usize {
                let v = shape["prefixItems"].get(index).unwrap_or(&shape["items"]);
                values.push(example(root,v,depth+1,budget)?);
            }
            Value::Array(values)
        }
        _ => {
            let mut values = json!({});
            for key in shape["required"].as_array().into_iter().flatten() {
                let key = key.as_str()?;
                values[key] = example(root, &shape["properties"][key],depth+1,budget)?;
            }
            values
        }
    })
}

#[derive(Default)]
pub(super) struct Coverage {
    schemas: BTreeMap<String, Value>,
}

impl Coverage {
    pub(super) async fn check(&mut self, engine: &Engine, entry: &Value) -> Value {
        let family = entry["family"].as_str().unwrap();
        if family != "engine" { return Value::Null; }
        let name = entry["declaration"].as_str().unwrap();
        if !self.schemas.contains_key(name) {
            let Ok(schema) = send(engine,json!({"do":"describe","owner":"engine","member":name})).await else {
                return json!({"gap":"Action schema unavailable"});
            };
            self.schemas.insert(name.to_owned(), schema);
        }
        let schema = &self.schemas[name];
        let mut budget = 2048;
        let Some(mut args) = example(schema,&schema["schema"],0,&mut budget) else {
            return json!({"gap":"No bounded sample"});
        };
        if args["action"] != name { return json!({"gap":"Action signature changed"}); }
        args.as_object_mut().unwrap().remove("action");
        let mut call = json!({"do":"offer","write":true,
            "call":{"owner":"engine","member":name,"version":1,"args":args}});
        let positive = send(engine,call.clone()).await.is_ok_and(|v|
            v["mode"]=="action" && v["call"]["member"]==name && v["review"].is_boolean());
        call["call"]["version"] = json!(2);
        let refusal = send(engine,call).await.is_err();
        json!({"kind":"owner Check only","positive":positive,"refusal":refusal,"applied":false})
    }
}

async fn quantity(engine: &Engine, id: &str) -> f64 {
    store::records::quantity(&engine.store.pool,id).await.unwrap().unwrap().to_f64()
}

async fn inspect(engine:&Engine, name:&str) -> Result<Value,String> {
    let mut call = json!({"do":"read","call":{"owner":"engine","member":name,"version":1}});
    let reading = send(engine,call.clone()).await.map_err(|_| "Owner needs a connected service")?;
    if reading["data"].is_null() {
        return Err("No readable payload in this host profile".into());
    }
    assert!(reading["created"].is_null());
    call["call"]["args"] = json!({"action":"set-quantity","value":9});
    assert!(send(engine,call).await.is_err());
    Ok(json!({"kind":"native reading","refusal":"write substituted at a read address",
        "digest":nucleus::json::sha256_hex(&reading["data"]).unwrap()}))
}

async fn projection(engine:&Engine, uid:&str, family:&str, member:&str) -> Result<Value,String> {
    let amount = store::records::quantity(&engine.store.pool,uid)
        .await.unwrap().unwrap().to_string();
    let (args, invalid) = match (family,member) {
        ("aggregates","sum" | "count") | ("grouping","kind" | "total" | "concept") => {
            let (op,by) = if family=="aggregates" { (member,"total") } else { ("sum",member) };
            (json!({"aggregate":{"op":op,"by":by}}),json!({"aggregate":{"op":"unknown","by":by}}))
        }
        ("predicates", key) => {
            let same = json!({"uid_eq":uid});
            let value = match key {
                "all" | "any" => json!([same]),
                "not" => json!({"uid_eq":"different-uid"}),
                "uid_eq" => json!(uid),
                "quantity_gt" => json!("0"),
                "quantity_lt" => json!("100"),
                "quantity_lte" | "quantity_gte" | "quantity_eq" => json!(amount),
                "kind_eq" => json!("plain"),
                "text_contains" => json!("Receipt"),
                _ => return Err("The predicate needs a separate source fixture".into()),
            };
            (json!({"where":[{(key):value}]}),json!({"where":[{(key):false}]}))
        }
        _ => return Err("No isolated projection fixture for this member".into()),
    };
    let mut request = json!({"do":"read","call":{"owner":"protein","version":1,
        "member":"record","subject":uid,"args":args}});
    let rows = send(engine,request.clone()).await.map_err(|e|format!("fixture failed: {e}"))?;
    assert_eq!(rows.as_array().unwrap().len(),1);
    if family=="predicates" {
        assert_eq!(rows[0]["uid"],uid);
    } else {
        assert_eq!(rows[0]["count"],1);
        if member=="count" { assert!(rows[0].get("value").is_none()); }
        else { assert_eq!(rows[0]["value"],amount); }
        if member=="kind" { assert_eq!(rows[0]["group"],"plain"); }
        if member=="total" { assert_eq!(rows[0]["group"],"(total)"); }
    }
    request["call"]["args"] = invalid;
    assert!(send(engine,request).await.is_err());
    Ok(json!({"kind":"bounded record projection","rows":1,
        "refusal":"malformed aggregate or predicate",
        "digest":nucleus::json::sha256_hex(&rows).unwrap()}))
}

async fn set_quantity(
    engine: &Engine, uid: &str, name: &str, args: Value, expected: f64,
) -> Result<Value,String> {
    let before = quantity(engine,uid).await;
    let call = json!({"owner":"engine","member":name,"subject":uid,"version":1,"args":args});
    let offer = send(engine,json!({"do":"offer","call":call,"write":true})).await?;
    assert_eq!(offer["call"]["member"], name);
    let mut invalid = call.clone();
    invalid["args"]["target"] = json!("wrong");
    assert!(send(engine,json!({"do":"offer","call":invalid,"write":true})).await.is_err());
    let draft = json!({"name":format!("Private {name}"),"runtime":"rule","budget_ms":30000,
        "reads":{}, "actions":[{"call":call,"slots":{}}]});
    let id = send(engine,json!({"do":"install","draft":draft})).await?["binding"].clone();
    send(engine,json!({"do":"change","binding":id,"change":"enable"})).await?;
    let invoke = json!({"do":"invoke","binding":id,"ticket":"owner","review":true});
    let pending = send(engine,invoke.clone()).await?;
    assert_eq!(pending["status"],"proposed");
    assert_eq!(quantity(engine,uid).await,before);
    let review = json!({"do":"review","binding":id,"ticket":"owner","accept":true});
    let receipt = send(engine,review.clone()).await?;
    assert_eq!(receipt["status"],"committed");
    assert_eq!(quantity(engine,uid).await,expected);
    assert_eq!(send(engine,invoke).await?,receipt);
    assert!(send(engine,review).await.is_err());
    assert_eq!(quantity(engine,uid).await,expected);
    let replay = send(engine,json!({"do":"replay","binding":id,"ticket":"owner"})).await?;
    assert_eq!(replay["matches"],true);
    send(engine,json!({"do":"change","binding":id,"change":"release"})).await?;
    Ok(json!({"before":before,"expected":expected,"measured":quantity(engine,uid).await,
        "receipt":nucleus::json::sha256_hex(&receipt).unwrap(),"replay":replay["matches"],
        "refusal":"subject substitution and repeated review"}))
}

pub(super) async fn exercise(
    engine: &Engine, uid: &str, family: &str, member: &str,
) -> Result<Value,String> {
    if matches!(family, "form-ops" | "form-effects" | "form-triggers" | "port-conversions" | "port-causality")
        || family=="laboratory-members" && matches!(member,"form"|"ports") {
        return kernel::exercise(engine,family,member).await;
    }
    if family == "engine" {
        if matches!(member,"inspect-canvases" | "inspect-karma-commands" | "roster-status"
            | "mailbox-saved-status" | "mailbox-outbound") {
            return inspect(engine,member).await;
        }
        let before = quantity(engine,uid).await;
        let (args, end) = match member {
            "set-quantity" => (json!({"value":5.5}), 5.5),
            "set-quantity-exact" => (json!({"amount":"7.25"}), 7.25),
            "add-quantity" => (json!({"delta":0.5}), before+0.5),
            "add-quantity-exact" => (json!({"delta":nucleus::DecimalValue::from_integer(2)}), before+2.),
            _ => return Err("No isolated owner effect fixture for this Action".into()),
        };
        return set_quantity(engine,uid,member,args,end).await.map_err(|e| format!("fixture failed: {e}"));
    }
    if matches!(family, "aggregates" | "grouping" | "predicates") {
        return projection(engine,uid,family,member).await;
    }
    if family == "protein" {
        use protein::Predicate;
        let preview = matches!(member, "transfer_settlement_preview" | "transfer_bulk_completion_preview");
        let predicates = match member {
            "timeline" => {
                store::concepts::ensure(&engine.store.pool,"receipt-history").await.unwrap();
                vec![Predicate::ClassifiedIn("receipt-history".into())]
            }
            "schedule" | "calendar" => vec![Predicate::RollingWindow(nucleus::projection::RollingWindow {
                past_days: 1, future_days: 1, timezone:"UTC".into(),
            })],
            "transfer_settlement_preview" => vec![Predicate::UidEq(uid.into()),
                Predicate::QuantityEq(nucleus::DecimalValue::from_integer(1))],
            "transfer_bulk_completion_preview" => vec![Predicate::UidEq(uid.into()),
                Predicate::OccurrenceIn(vec![uid.into()])],
            _ => vec![],
        };
        let mut call = json!({"do":"read","call":{"owner":"protein","version":1,
            "member":member,"args":{"where":predicates}}});
        if !preview { call["call"]["args"]["limit"] = json!(1); }
        if member == "record" { call["call"]["subject"] = json!(uid); }
        let rows = send(engine,call.clone()).await
            .map_err(|e|format!("fixture failed: Protein {member}: {e}"))?;
        let count = rows.as_array().unwrap().len();
        assert!(count <= 1,"Protein {member} returned {count} rows for a one-row request");
        if member == "record" { assert_eq!(count,1); }
        if preview {
            // A real record with no matching transfer must reveal nothing.
            assert_eq!(count,0);
            call["call"]["args"]["limit"] = json!(1);
            assert!(send(engine,call.clone()).await.is_err());
        }
        call["call"]["args"]["limit"] = json!(4097);
        assert!(send(engine,call).await.is_err());
        return Ok(json!({"rows":count,"max":1,"refusal":"oversize page",
            "absence_checked":preview,
            "digest":nucleus::json::sha256_hex(&rows).unwrap()}));
    }
    if family == "laboratory-members" && matches!(member, "library" | "jobs") {
        let mut request = json!({"do":"read","call":{"owner":"laboratory","member":member,"version":1}});
        let result = send(engine,request.clone()).await.map_err(|_|"Private Laboratory worker unavailable")?;
        request["call"]["part"] = json!(["stale"]);
        assert!(send(engine,request).await.is_err());
        return Ok(json!({"digest":nucleus::json::sha256_hex(&result).unwrap(),"refusal":"invalid part"}));
    }
    Err("No operation-specific owner receipt in this isolated Cell".into())
}
