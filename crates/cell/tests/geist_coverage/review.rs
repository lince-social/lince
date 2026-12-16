//! A restricted Action's delegated effect is a proposal. Require the
//! *actual* Action and the live owner to agree about that restriction.
//! Observe the submitted payload, the pending operator decision and the
//! durable denial. Never approve a generated payload or run it as a command.
use super::*;

fn defining<'a>(schema: &'a Value, mut shape: &'a Value) -> Option<&'a Value> {
    for _ in 0..16 {
        let Some(reference) = shape["$ref"].as_str() else { return Some(shape); };
        shape = schema.pointer(reference.strip_prefix('#')?)?;
    }
    None
}

// Build *this* nested variant under the declared parent. Checking a
// parent's first possible sample cannot attest to any of its siblings.
fn nested(schema:&Value, args:&mut Value, path:&str, selectors:&Value, tag:&str, member:&str) -> Option<()> {
    let mut shape = &schema["schema"];
    let mut slot = args;
    let mut cursor=String::new();
    for field in path.strip_prefix('/')?.split('/') {
        shape = defining(schema, shape)?;
        if let Some((key,select))=selectors.as_object().and_then(|map|map.iter().find(|(key,_)|
            key.rsplit_once('/').is_some_and(|(prefix,_)|prefix==cursor))) {
            let (_,discriminator)=key.rsplit_once('/')?;
            shape=shape.get("oneOf").or_else(||shape.get("anyOf"))?.as_array()?.iter()
                .find(|v|v["properties"][discriminator]["const"]==*select
                    || v["properties"][discriminator]["enum"][0]==*select)?;
            *slot=cases::example(schema,shape,0,&mut 2048)?;
        }
        if field == "*" {
            shape = shape.get("items")?;
            *slot = json!([null]);
            slot = &mut slot[0];
        } else {
            shape = shape.get("properties")?.get(field)?;
            slot = slot.as_object_mut()?.entry(field).or_insert(Value::Null);
        }
        cursor.push('/');
        cursor.push_str(field);
    }
    let body = defining(schema, shape)?;
    let variant = body.get("oneOf").or_else(||body.get("anyOf"))?.as_array()?.iter()
        .find(|v| v["properties"][tag]["const"] == member
            || v["properties"][tag]["enum"][0] == member)?;
    *slot = cases::example(schema,variant,0,&mut 2048)?;
    (slot[tag] == member).then_some(())
}

pub(super) struct Principal {
    person:String,
    organ:String,
    key:nucleus::identity::PersonKey,
}

impl Principal {
    pub(super) async fn create(engine:&Engine)->Self {
        let pool=&engine.store.pool;
        let organ=store::organs::ensure_local(pool,"http://coverage.test").await.unwrap().uid;
        let person=engine.act(Action::CreateRecord{slug:Some("private-reviewer".into()),
            kind:nucleus::RecordKind::Person,head:"Private reviewer".into(),
            body:String::new(),quantity:1.},None).await.unwrap().created.unwrap();
        store::auth::ensure_role(pool,"fixture").await.unwrap();
        store::auth::ensure_permission(pool,"record","read").await.unwrap();
        let key_id="fixture".to_owned();
        let signer=engine::trust::Signer::generate(&person,&key_id);
        let key=nucleus::identity::PersonKey{subject:person.clone(),key_id,public_key:signer.public_key_b64()};
        Self{person,organ,key}
    }

    fn bind(&self,name:&str,args:&mut Value) {
        match name {
            "update-user" | "delete-user" => args["user"]=json!(self.person),
            "assign-role" => {
                args["user"]=json!(self.person);
                args["role"]=json!("fixture");
            }
            "grant-permission" | "revoke-permission" => {
                args["role"]=json!("fixture");
                args["permission"]=json!("record:read");
            }
            "grant-visibility" => {
                args["subject_kind"]=json!("public");
                args["subject"]=Value::Null;
            }
            "identity" => match args["request"]["kind"].as_str() {
                Some("person_keys")=>args["request"]["subject"]=json!(self.person),
                Some("preview_person_key" | "accept_person_key")=>args["request"]["key"]=json!(self.key),
                Some("organ_roots" | "export_organ_root" | "preview_organ_root")=>
                    args["request"]["subject"]=json!(self.organ),
                _=>{}
            },
            "trust-analysis"=>args["person"]=json!(self.person),
            "workspace"=>args["request"]["client"]=json!(engine::workspace_sync::Client::default()),
            "preview-karma-habit"=>args["input"]=json!(engine::karma_habits::Input::default()),
            "preview-karma-schedule-dates"=>{
                args["timezone"]=json!("UTC");
                args["date"]=json!("2026-05-18T12:00:00.000");
            }
            _=>{}
        }
    }
}

fn seed(value: &mut Value, uid: &str) {
    match value {
        Value::Object(map) => for (key, part) in map {
            if part == "1" && matches!(key.as_str(), "target" | "record" | "record_uid" |
                "authority_record" | "subject" | "object" | "transfer" | "child" |
                "receipt" | "need" | "local_record" | "thread" | "message" | "draft" |
                "conversation" | "root" | "organ" | "person") {
                *part = json!(uid);
            } else if part == "1" && matches!(key.as_str(), "candidate_hash"|"revision_hash"|"expected_review") {
                *part = json!(format!("sha256:{}","1".repeat(64)));
            } else if part == "1" && (key.ends_with("_hash") || key.ends_with("_digest")) {
                *part = json!("1".repeat(64));
            } else {
                seed(part, uid);
            }
        },
        Value::Array(parts) => for part in parts { seed(part,uid); },
        _ => {}
    }
}

pub(super) async fn exercise(
    engine: &Engine, uid: &str, principal:&Principal, entry: &Value, tag: Option<&str>,
) -> Result<Value, String> {
    let member = entry["declaration"].as_str().unwrap();
    let parent = &entry["action_path"];
    let name = parent["member"].as_str().unwrap_or(member);
    let schema = send(engine,json!({"do":"describe","owner":"engine","member":name})).await?;
    let mut args = cases::example(&schema,&schema["schema"],0,&mut 2048)
        .ok_or("No bounded sample for the enclosing Action")?;
    if let Some(path) = parent["path"].as_str() {
        nested(&schema,&mut args,path,&parent["selectors"],tag.ok_or("Missing nested tag")?,member)
            .ok_or("No bounded sample for the nested variant")?;
    }
    seed(&mut args,uid);
    principal.bind(name,&mut args);
    let action: Action = serde_json::from_value(args.clone())
        .map_err(|e|format!("Typed Action needs a specific fixture: {e}"))?;
    let wire = serde_json::to_value(&action).map_err(|e|e.to_string())?;
    if let Some(path) = parent["path"].as_str() {
        for (pointer,expected) in parent["selectors"].as_object().into_iter().flatten() {
            if wire.pointer(pointer)!=Some(expected) {
                return Err(format!("Wrong enclosing command at {pointer}"));
            }
        }
        let selected = path.replace("/*","/0");
        if wire.pointer(&selected).and_then(|v| v.get(tag?)).and_then(Value::as_str) != Some(member) {
            return Err("Selected subcommand did not round trip".into());
        }
    }
    if wire["action"] != name || args.as_object_mut().unwrap().remove("action") != Some(json!(name)) {
        return Err("Action discriminator changed".into());
    }
    run_action(engine,name,action,args).await
}

pub(super) async fn run_action(engine:&Engine,name:&str,action:Action,args:Value)->Result<Value,String> {
    let mut payload=args.clone();
    let Some(fields)=payload.as_object_mut() else {return Err("Expected action fields".into());};
    if fields.insert("action".into(),json!(name)).is_some() {
        return Err("Unexpected action discriminator in arguments".into());
    }
    let native:Action=serde_json::from_value(payload).map_err(|e|e.to_string())?;
    if json!(native)!=json!(action) {return Err("Arguments disagree with native action".into());}
    let call = json!({"owner":"engine","version":1,"member":name,"subject":"","part":[],"args":args});
    if action.observes_state() {
        return read(engine, action, call).await;
    }
    if !action.requires_behavior_review() {
        return Err("Direct Action requires an isolated apply and readback fixture".into());
    }
    // Denied through the engine policy with the same native arguments.
    assert!(engine.authorize_action(&action,Some("absent-login")).await.is_err());
    let offer = send(engine,json!({"do":"offer","write":true,"call":call})).await?;
    assert_eq!(offer["mode"], "action");
    assert_eq!(offer["call"], call);
    assert_eq!(offer["review"], true);
    let mut changed = call.clone();
    changed["args"]["action"] = json!("wrong-action");
    assert!(send(engine,json!({"do":"offer","write":true,"call":changed})).await.is_err());
    let draft = json!({"name":"Private review","budget_ms":30000,"runtime":"rule",
        "reads":{},"actions":[{"call":call,"slots":{}}]});
    let id = send(engine,json!({"do":"install","draft":draft})).await?["binding"].clone();
    let change = |mode:&str|json!({"do":"change","binding":id,"change":mode});
    send(engine,change("enable")).await?;
    let pending = send(engine,json!({"do":"invoke","binding":id,"ticket":"private","review":true})).await?;
    assert_eq!(pending["status"],"proposed");
    assert_eq!(pending["decision"]["actions"],json!([[call,true]]));
    assert_eq!(pending["effects"],json!([]));
    let inspect = json!({"do":"inspect","binding":id});
    assert_eq!(send(engine,inspect.clone()).await?["pending"],"private");
    let review = json!({"do":"review","binding":id,"ticket":"private","accept":false});
    let declined = send(engine,review.clone()).await?;
    assert_eq!(declined["status"],"declined");
    assert!(send(engine,review).await.is_err());
    assert!(send(engine,inspect).await?["pending"].is_null());
    let history = send(engine,json!({"do":"history","binding":id})).await?;
    assert_eq!(history.as_array().unwrap().len(),1);
    assert_eq!(history[0]["ticket"],"private");
    assert_eq!(history[0]["status"],"declined");
    assert_eq!(history[0]["effects"],0);
    send(engine,change("release")).await?;
    Ok(json!({"kind":"operator proposal","required_by_owner":true,
        "authority":"private operator", "applied":false,"decision":declined["status"],
        "refusal":"unregistered actor, changed Action and second review",
        "receipt":nucleus::json::sha256_hex(&(&pending,&history)).unwrap(),
        "payload":nucleus::json::sha256_hex(&call).unwrap()}))
}

// Only owner-defined observations are eligible for this comparison. The
// native reference must return a payload without creating a new subject.
pub(super) async fn read(engine:&Engine, action:Action, call:Value) -> Result<Value,String> {
    let native = engine.act(action,None).await.map_err(|e|format!("Read fixture: {e}"))?;
    let reference = json!(native.data);
    if call["member"]=="preview-karma-reading" {
        assert_eq!(reference["source"],"@inventory + 1");
        assert_eq!(reference["value"],"1");
        assert_eq!(reference["at"],nucleus::execution::now().to_rfc3339());
        assert!(native.facts.is_empty());
    }
    if reference.is_null() || native.created.is_some() {
        return Err("Missing native read reference".into());
    }
    let observed = send(engine,json!({"do":"read","call":call})).await?;
    if observed["data"] != reference || !observed["created"].is_null() {
        return Err("Read differs from native result. Pin a deterministic source".into());
    }
    let mut changed = call;
    changed["args"]["action"] = json!("set-quantity");
    assert!(send(engine,json!({"do":"read","call":changed})).await.is_err());
    Ok(json!({"kind":"paired native reading","digest":nucleus::json::sha256_hex(&reference).unwrap(),
        "refusal":"write substituted at a read address"}))
}
