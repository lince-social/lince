//! Exercise management in one isolated Cell. The evidence map is keyed by
//! the request actually submitted and populated only after one successful
//! response, an independent state assertion and a refusal at that request.
use super::*;
use std::collections::BTreeMap;

pub(super) type Receipts = BTreeMap<String,Value>;

async fn local_read(engine:&Engine, receipts:&mut Receipts, command:&str) -> Value {
    let request=json!({"do":command});
    let rejected=serde_json::from_value(request.clone()).unwrap();
    assert!(engine.geist(Some("unregistered-principal"),rejected).await.is_err());
    let value=send(engine,request).await.unwrap();
    receipts.insert(command.to_owned(),json!({"kind":"local supervisor reading",
        "digest":nucleus::json::sha256_hex(&value).unwrap(),"refusal":"no authenticated reading grant"}));
    value
}

async fn pair(
    receipts: &mut Receipts,
    engine: &Engine,
    request: Value,
    rejected: Value,
    reason: &str,
    expected: impl FnOnce(&Value) -> bool,
) -> Value {
    // Both commands must parse to real requests. A misspelling or unknown
    // enum discriminator proves nothing about an owner refusal.
    let op = request["do"].as_str().unwrap().to_owned();
    assert_eq!(request["do"], rejected["do"]);
    let invalid: Request = serde_json::from_value(rejected).unwrap();
    assert!(engine.geist(None, invalid).await.is_err(), "unexpected acceptance of {op}");
    let value = send(engine,request).await.unwrap_or_else(|why|panic!("{op} failed: {why}"));
    assert!(expected(&value), "missing management effect for {op}");
    let evidence = json!({"kind":"supervisor response","refusal":reason,
        "digest":nucleus::json::sha256_hex(&value).unwrap()});
    assert!(receipts.insert(op,evidence).is_none());
    value
}

// The management requests and their nested operations are distinct
// entry points. Check the envelope against a fresh private Cell so no
// job, model or site created by another test can satisfy the assertion.
#[cfg(target_os = "linux")]
pub(super) async fn laboratory_request(out: &mut Receipts, member: &str) {
    let (engine, _storage) = host().await;
    let mut receipt = Receipts::new();
    match member {
        "train" => {
            pair(&mut receipt, &engine,
                json!({"do":"train","operation":"List"}),
                json!({"do":"train","operation":"List","provider":"unattached"}),
                "unattached training provider", |r| r == &json!([])).await;
        }
        "model" => {
            let rule = |text:&str| json!({"do":"model","task":{"rule":text,"inputs":1,"outputs":1}});
            let policy = pair(&mut receipt, &engine, rule("0.5*x0"), rule("x1"),
                "input outside the declared model width",
                |r| r["artifact"].as_str().is_some_and(|id| id.len() == 64)).await;
            let exported = send(&engine, json!({"do":"model","task":{"export":policy["artifact"]}}))
                .await.unwrap();
            assert_eq!(exported["model"]["body"]["rule"]["text"], "0.5*x0");
        }
        "site" => {
            let example = pair(&mut receipt, &engine,
                json!({"do":"site","branch":"owner site","operation":{"do":"example"}}),
                json!({"do":"site","branch":"owner site","operation":{"do":"unknown"}}),
                "unknown site operation", |v| v["version"] == 1 && v["world"].is_object()).await;
            let preview = send(&engine, json!({"do":"site","branch":"owner site",
                "operation":{"do":"preview","input":example}})).await.unwrap();
            assert!(preview["parent"].is_null());
            assert_eq!(preview["candidate"].as_str().unwrap().len(),64);
        }
        _ => unreachable!(),
    }
    out.insert(format!("geist/{member}"), receipt.remove(member).unwrap());
}

pub(super) async fn exercise() -> Receipts {
    let (engine, _storage) = host().await;
    let mut receipts = Receipts::new();
    let coverage=local_read(&engine,&mut receipts,"coverage").await;
    assert!(coverage["declared"].as_u64().is_some_and(|count|count>0));
    assert_eq!(coverage["families"]["engine"]["owner"],"engine");
    let uid = engine.act(Action::CreateRecord {
        slug: None, kind: nucleus::RecordKind::Plain, head: "Private edit".into(),
        body: String::new(), quantity: 3.0,
    },None).await.unwrap().created.unwrap();
    let quantity = async || store::records::quantity(&engine.store.pool,&uid)
        .await.unwrap().unwrap().to_f64();
    let read = json!({"owner":"protein","subject":uid,"member":"record","version":1});
    let write = json!({"owner":"engine","subject":uid,"member":"set-quantity","version":1,
        "args":{"value":6.0}});
    let draft = json!({"name":"Correction receipt","budget_ms":30000,"runtime":"rule",
        "reads":{"before":read}, "actions":[{"call":write,"slots":{}}],
        "result":{"exists":"/reads/before/0"}});
    let mut invalid = draft.clone();
    invalid["actions"][0]["call"]["version"] = json!(2);
    let mut stale = read.clone();
    stale["version"] = json!(2);
    pair(&mut receipts, &engine,
        json!({"do":"describe","owner":"native","member":"engine"}),
        json!({"do":"describe","owner":"native","member":"nonexistent-family"}),
        "unknown declaration",|r|r["fields"]["set-quantity"].is_object()).await;
    pair(&mut receipts, &engine,
        json!({"do":"discover","owner":"native","query":{"family":"engine","member":"set-quantity"}}),
        json!({"do":"discover","owner":"native","query":{"inventory":"stale"}}),
        "stale inventory",|r|r["entries"][0]["declaration"]=="set-quantity").await;
    pair(&mut receipts,&engine,json!({"do":"read","call":read}),
        json!({"do":"read","call":stale}), "unsupported revision",|r|r[0]["uid"]==uid).await;
    pair(&mut receipts,&engine,json!({"do":"offer","call":write,"write":true}),
        json!({"do":"offer","call":invalid["actions"][0]["call"],"write":true}),
        "unsupported revision",|r|r["mode"]=="action" && r["call"]["member"]=="set-quantity"
             && r["call"]["subject"]==uid && r["call"]["args"]["value"]==6.0).await;
    pair(&mut receipts,&engine,json!({"do":"validate","draft":draft}),
        json!({"do":"validate","draft":invalid}), "changed owner version",
        |r|r["reads"]["before"][0]["uid"]==uid && !r["signature"].is_null()).await;
    pair(&mut receipts,&engine,json!({"do":"preview","draft":draft}),
        json!({"do":"preview","draft":invalid}), "changed owner version",
        |r|r["decision"]["result"]==true).await;
    // Export a direct rule into a graph while keeping the original effect
    // inert. A live source exists but must not be consulted in rehearsal.
    let mapping = json!({"inputs":{},"outputs":{},"state":{},"disclose":false,"retain":false});
    let mut direct = draft.clone();
    direct["runtime"] = json!({"graph":nucleus::geist::graph::Graph::direct()});
    let migrated = pair(&mut receipts,&engine,
        json!({"do":"migrate","draft":draft,"mapping":mapping}),
        json!({"do":"migrate","draft":direct,"mapping":mapping}),"already migrated",
        |r|r["enabled"]==false && r["applied"]==false &&
            r["draft"]["runtime"]["graph"]["parent"].is_string()).await;
    let graph = &migrated["draft"];
    let mut scope=graph.clone();
    scope["runtime"]["graph"]["roles"]=json!({
        "source":{"owner":"protein","kind":"record","members":[uid],"maximum":1,"reads":["before"]},
        "destination":{"owner":"engine","kind":"record","members":[uid],"maximum":1,"actions":[0]}
    });
    let replacement=nucleus::new_uid("r");
    pair(&mut receipts,&engine,
        json!({"do":"retarget","draft":scope,"role":"destination","members":[replacement]}),
        json!({"do":"retarget","draft":scope,"role":"destination","members":[uid,replacement]}),
        "new population exceeds the declared role",
        |r|r["enabled"]==false && r["draft"]["reads"]["before"]["subject"]==uid
            && r["draft"]["actions"][0]["call"]["subject"]==replacement).await;
    let plan = &migrated["plan"];
    let mut malformed=graph.clone();
    malformed["runtime"]["graph"]["exports"]["ready"]["node"]=json!("absent");
    pair(&mut receipts,&engine,json!({"do":"plan","draft":graph}),
        json!({"do":"plan","draft":malformed}),"export from a missing node",
        |r|r==plan && r["live_access"]==false).await;
    pair(&mut receipts,&engine,
        json!({"do":"import-binding","document":graph.to_string()}),
        json!({"do":"import-binding","document":draft.to_string()}),"legacy document requires migration",
        |r|r["enabled"]==false && r["plan"]==*plan && r["draft"]==*graph).await;
    let snapshot = json!({"reads":{"before":[]},"event":null,"memory":{},"replies":{},
        "clock":"captured","epoch":"1","now_ns":"0"});
    let mut foreign = snapshot.clone();
    foreign["reads"]["unknown"] = json!(true);
    pair(&mut receipts,&engine,json!({"do":"rehearse","draft":graph,"snapshot":snapshot}),
        json!({"do":"rehearse","draft":graph,"snapshot":foreign}),"undeclared recording",
        |r|r["applied"]==false && r["external_calls"]==0 && r["decision"]["result"]==false
            && r["outputs"]["ready"]==true).await;
    let saved = pair(&mut receipts,&engine,json!({"do":"install","draft":draft}),
        json!({"do":"install","draft":invalid}), "changed owner version",
        |r|r["status"]=="inert" && r["binding"]["revision"]==1).await;
    let id = &saved["binding"];
    let list=local_read(&engine,&mut receipts,"list").await;
    assert_eq!(list.as_array().unwrap().len(),1);
    assert_eq!(list[0]["binding"],*id);
    let mut alternate = id.clone();
    alternate["revision"] = json!(2);
    assert_eq!(quantity().await,3.);
    pair(&mut receipts,&engine,json!({"do":"find","query":"CORRECTION","status":"inert"}),
        json!({"do":"find","query":"x".repeat(257)}),"overlong search",
        |r|r.as_array().is_some_and(|a|a.len()==1 && a[0]["binding"]==*id)).await;
    pair(&mut receipts,&engine,json!({"do":"uses","binding":id}),
        json!({"do":"uses","binding":alternate}),"unknown revision",
        |r|r["binding"]==*id && r["rules"]==json!([])).await;
    let invoke = json!({"do":"invoke","binding":id,"ticket":"request","review":true});
    assert!(send(&engine,invoke.clone()).await.is_err());
    pair(&mut receipts,&engine,json!({"do":"change","binding":id,"change":"enable"}),
        json!({"do":"change","binding":alternate,"change":"enable"}),"unknown revision",
        |r|r["binding"]==*id && r["status"]=="enabled").await;
    pair(&mut receipts,&engine,invoke.clone(),
        json!({"do":"invoke","binding":id,"ticket":"event:reserved","review":true}),
        "reserved ticket",|r|r["status"]=="proposed").await;
    assert_eq!(quantity().await,3.);
    let reviewed = pair(&mut receipts,&engine,
        json!({"do":"review","binding":id,"ticket":"request","accept":true}),
        json!({"do":"review","binding":id,"ticket":"different","accept":true}),
        "wrong ticket",|r|r["status"]=="committed").await;
    assert_eq!(quantity().await,6.);
    assert_eq!(send(&engine,invoke).await.unwrap(),reviewed);
    pair(&mut receipts,&engine,json!({"do":"inspect","binding":id}),
        json!({"do":"inspect","binding":alternate}), "unknown revision",
        |r|r["sequence"]==1 && r["binding"]==*id).await;
    pair(&mut receipts,&engine,json!({"do":"history","binding":id}),
        json!({"do":"history","binding":alternate}), "unknown revision",
        |r|r.as_array().is_some_and(|a| a.len()==1 && a[0]["status"]=="committed")).await;
    pair(&mut receipts,&engine,json!({"do":"replay","binding":id,"ticket":"request"}),
        json!({"do":"replay","binding":id,"ticket":"different"}), "unknown ticket",
        |r|r["matches"]==true && r["external_calls"]==0).await;
    let mut replacement = draft.clone();
    replacement["budget_ms"] = json!(20000);
    let plan = pair(&mut receipts,&engine,json!({"do":"revision-plan","binding":id,"draft":replacement}),
        json!({"do":"revision-plan","binding":alternate,"draft":replacement}), "unknown revision",
        |r|r["changed"]["deadline"]==true && r["approval"].is_string() && r["starts_enabled"]==false).await;
    pair(&mut receipts,&engine,json!({"do":"switch","binding":id,"draft":replacement,"approval":plan["approval"]}),
        json!({"do":"switch","binding":id,"draft":replacement,"approval":"stale"}),"stale approval",
        |r|r["status"]=="inert" && r["binding"]==alternate).await;
    assert_eq!(quantity().await,6.);
    #[cfg(unix)]
    {
        let person=engine.act(Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Person,
            head:"Local provider principal".into(),body:String::new(),quantity:1.},None).await.unwrap().created.unwrap();
        let path=_storage.path().join("provider.sock");
        let _listener=tokio::net::UnixListener::bind(&path).unwrap();
        for (command,principal) in [("provider",Value::Null),("provider-for",json!(person))] {
            let mut request=json!({"do":command,"name":"private","socket":path});
            if principal.is_string() {request["person"]=principal.clone();}
            let mut rejected=request.clone();
            if principal.is_string() {rejected["person"]=json!(uid);}
            else {rejected["socket"]=json!("relative.sock");}
            pair(&mut receipts,&engine,request.clone(),rejected,
                if principal.is_string() {"plain record cannot receive a provider"} else {"relative socket"},
                |v|v["attached"]==true && v["provider"]=="private" && v["person"]==principal).await;
            request["socket"]=Value::Null;
            let retired=send(&engine,request).await.unwrap();
            assert_eq!(retired["attached"],false);
            assert_eq!(retired["person"],principal);
        }
    }
    receipts
}
