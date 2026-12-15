//! Signed private Cell and saved Karma rules. Preserve named inputs,
//! scheduled lifetime and access decisions across owner invocation.
use super::*;
use management::Receipts;
use nucleus::{DecimalValue,karma::rule_field::RuleFieldInput};

#[path = "../../../engine/tests/support/karma.rs"]
mod fixture;

async fn signed()->(Arc<Engine>,tempfile::TempDir) {
    let engine=Arc::new(fixture::engine().await);
    let uid=store::cells::local(&engine.store.pool).await.unwrap().unwrap().uid;
    let dir=tempfile::tempdir().unwrap();
    cell::geist::install(&engine,uid,dir.path().to_owned()).unwrap();
    (engine,dir)
}

async fn record(engine:&Engine,slug:&str)->String {
    engine.act(Action::CreateRecord{slug:Some(slug.into()),kind:nucleus::RecordKind::Plain,
        head:slug.into(),body:String::new(),quantity:0.},None).await.unwrap().created.unwrap()
}
async fn enabled(engine:&Engine,mut draft:Value)->Value {
    draft["budget_ms"]=json!(30000);
    draft["reads"]=json!({});
    let saved=send(engine,json!({"do":"install","draft":draft})).await.unwrap();
    let id=&saved["binding"];
    send(engine,json!({"do":"change","binding":id,"change":"enable"})).await.unwrap();
    id.clone()
}
fn request(id:&Value,expression:&str,op:&str,review:bool)->Value {
    json!({"do":"rule","binding":id,"condition":expression,"threshold":">=2",
        "target":"destination","operation":op,"review":review,
        "ticket":nucleus::new_uid("request"),"inputs":{}})
}
async fn refused(engine:&Engine,bad:Value) {
    let typed:Request=serde_json::from_value(bad).unwrap();
    assert!(engine.geist(None,typed).await.is_err());
}
async fn fire(engine:&Engine,uid:&str)->String {
    engine.append_user(uid,2.).await.unwrap();
    let outcomes=engine.run_due_effects().await.unwrap();
    assert_eq!(outcomes.len(),1,"{outcomes:?}");
    assert!(outcomes[0].ok,"{}",outcomes[0].result);
    assert_eq!(outcomes[0].kind,"geist");
    assert!(outcomes[0].result.starts_with("karma:sha256:"));
    outcomes[0].result.clone()
}
fn retain(out:&mut Receipts,key:&str,value:&Value,refusal:&str) {
    let proof=json!({"kind":"saved Karma rule","digest":nucleus::json::sha256_hex(value).unwrap(),
        "refusal":refusal});
    assert!(out.insert(key.into(),proof).is_none());
}

pub(super) async fn inputs(out:&mut Receipts) {
    let (engine,_dir)=signed().await;
    let stock=record(&engine,"inventory").await;
    record(&engine,"destination").await;
    let id=enabled(&engine,json!({"name":"Named inputs","runtime":"rule",
        "result":{"read":"/event/inputs"}})).await;
    let mut rule=request(&id,"@inventory + 1","decide",false);
    rule["inputs"]=json!({"stock":{"from":"reading","function":"quantity","reference":"inventory"},
        "total":{"from":"carry"},"label":{"from":"literal","value":{"kind":"text","value":"units"}}});
    for name in ["stock","total","label"] {
        let mut wrong=rule.clone();
        wrong["inputs"]=json!({"invalid/key":rule["inputs"][name]});
        wrong["ticket"]=json!(nucleus::new_uid("request"));
        refused(&engine,wrong).await;
    }
    let mut invalid=rule.clone();
    invalid["target"]=json!("not a record");
    refused(&engine,invalid).await;
    let saved=send(&engine,rule).await.unwrap();
    assert_eq!(saved["allowed"],true);
    let ticket=fire(&engine,&stock).await;
    let result=send(&engine,json!({"do":"replay","binding":id,"ticket":ticket})).await.unwrap();
    let inputs=&result["trace"]["decision"]["result"];
    assert_eq!(inputs["stock"]["value"],json!(DecimalValue::from_integer(2)));
    assert_eq!(inputs["total"]["value"],json!(DecimalValue::from_integer(3)));
    assert_eq!(inputs["label"]["value"],"units");
    assert!(engine.run_due_effects().await.unwrap().is_empty());
    for (key,name) in [("reading","stock"),("carry","total"),("literal","label")] {
        retain(out,&format!("karma-inputs/{key}"),&inputs[name],"input name with forbidden path separator");
    }
    retain(out,"geist/rule",&saved,"invalid target");
    let mut expired=json!({"do":"link-rule","binding":id,"rule":saved["rule"],
        "revision":saved["revision"],"allow":true});
    expired["revision"]=json!(saved["revision"].as_i64().unwrap()+1);
    refused(&engine,expired).await;
    let revoke=send(&engine,json!({"do":"link-rule","binding":id,"rule":saved["rule"],
        "revision":saved["revision"],"allow":false})).await.unwrap();
    assert_eq!(revoke["allowed"],false);
    retain(out,"geist/link-rule",&revoke,"stale Rule revision");
    engine.append_user(&stock,1.).await.unwrap();
    let denied=engine.run_due_effects().await.unwrap();
    assert!(denied.iter().all(|entry|!entry.ok));
    assert_eq!(send(&engine,json!({"do":"history","binding":id})).await.unwrap()
        .as_array().unwrap().len(),1);
    retain(out,"karma-actions/decide",&result,"revoked rule cannot issue a second decision");
}

pub(super) async fn signal(out:&mut Receipts) {
    let (engine,_dir)=signed().await;
    let stock=record(&engine,"inventory").await;
    let target=record(&engine,"projection").await;
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    let field=json!({"domain":{"decimal":{"min":DecimalValue::from_integer(0),
        "max":DecimalValue::from_integer(100)}},"meaning":"Stock","unit":"1","delivery":"value"});
    graph["retain"]=json!(true);
    graph["nodes"]["stock"]=json!({"version":1,"processor":{"kind":"convert","conversion":{"kind":"identity"}},
        "inputs":{"frozen":{"source":{"from":"event","path":"/inputs/stock/value"},"field":field}},
        "outputs":{"value":field}});
    graph["exports"]["estimate"]=json!({"node":"stock","port":"value"});
    let id=enabled(&engine,json!({"name":"Observed stock","runtime":{"graph":graph},
        "result":{"read":"/model/estimate"}})).await;
    let source=|ttl:u32|json!({"do":"output-signal","binding":id,"slug":"estimate","head":"Estimate",
        "ttl_ms":ttl,"arguments":{"stock":{"from":"reading","function":"quantity","reference":"inventory"}}});
    refused(&engine,source(0)).await;
    let created=send(&engine,source(30000)).await.unwrap();
    assert!(created["signal"].is_string());
    let fields=["@inventory + query_geist(@estimate)",">=2","@projection"]
        .map(|s|RuleFieldInput::Text{source:s.into()});
    let uid=engine.act(Action::SaveKarmaRule{identity:None,rule:None,expected_revision:None,fields,
        request_id:nucleus::new_uid("request")},None).await.unwrap().created.unwrap();
    let rev=store::recurrence::get(&engine.store.pool,&uid).await.unwrap().unwrap().revision;
    send(&engine,json!({"do":"link-rule","binding":id,"rule":uid,"revision":rev,"allow":true})).await.unwrap();
    let ticket=fire(&engine,&stock).await;
    let result=send(&engine,json!({"do":"replay","binding":id,"ticket":ticket})).await.unwrap();
    assert_eq!(result["trace"]["decision"]["result"],json!(DecimalValue::from_integer(2)));
    assert_eq!(store::facts::level(&engine.store.pool,&target).await.unwrap(),DecimalValue::from_integer(4));
    retain(out,"geist/output-signal",&json!([created,result]),"zero time-to-live");
}

pub(super) async fn schedule(out:&mut Receipts) {
    let (engine,_dir)=signed().await;
    let enter=record(&engine,"arrival").await;
    let leave=record(&engine,"departure").await;
    record(&engine,"destination").await;
    let id=enabled(&engine,json!({"name":"Bounded schedule","runtime":"rule",
        "result":{"read":"/event/index"},"wake":{"period_ms":1000,"limit":2,"on_start":true}})).await;
    let inspect=||json!({"do":"inspect","binding":id});
    assert!(send(&engine,inspect()).await.unwrap()["activation"].is_null());
    for (name,condition,uid) in [("start","@arrival",&enter),("stop","@departure",&leave)] {
        let mut wrong=request(&id,condition,name,false);
        wrong["target"]=json!("invalid target");
        refused(&engine,wrong).await;
        assert_eq!(send(&engine,request(&id,condition,name,false)).await.unwrap()["allowed"],true);
        let ticket=fire(&engine,uid).await;
        let replay=send(&engine,json!({"do":"replay","binding":id,"ticket":ticket})).await.unwrap();
        let state=send(&engine,inspect()).await.unwrap();
        assert_eq!(replay["matches"],true);
        assert_eq!(replay["trace"]["effects"][0]["operation"],name);
        if name=="start" {
            assert_eq!(state["activation"]["wake"]["limit"],2);
            assert_eq!(state["activation"]["consumed"],0);
        } else {
            assert!(state["activation"].is_null());
        }
        retain(out,&format!("karma-actions/{name}"),&replay,"invalid target for scheduled operation");
    }
}

#[cfg(target_os="linux")]
pub(super) async fn laboratory(out:&mut Receipts) {
    for (op,member,args) in [
        ("experiment","model",json!({"rule":"x0 * 0.5","inputs":1,"outputs":1})),
        ("train","train",json!({"CreateSettling":{"seed":7,"epochs":1,"lifetime":"View"}})),
    ] {
        let (engine,_dir)=signed().await;
        let stock=record(&engine,"inventory").await;
        record(&engine,"destination").await;
        let id=enabled(&engine,json!({"name":"Reviewed job","runtime":"rule",
            "actions":[{"call":{"owner":"laboratory","version":1,"member":member,"args":args},"slots":{}}]})).await;
        let rule=request(&id,"@inventory",op,true);
        assert_eq!(send(&engine,rule).await.unwrap()["allowed"],true);
        let ticket=fire(&engine,&stock).await;
        let review=json!({"do":"review","binding":id,"ticket":ticket,"accept":true});
        let checked=send(&engine,json!({"do":"inspect","binding":id})).await.unwrap();
        assert_eq!(checked["pending"],ticket);
        let result=send(&engine,review.clone()).await.unwrap();
        assert_eq!(result["status"],"committed");
        let effect=&result["effects"][0];
        if op=="experiment" {
            assert_eq!(effect["artifact"].as_str().unwrap().len(),64);
            assert!(effect["result"]["Policy"]["model"].is_object());
        } else {
            assert_eq!(effect["method"],"Settling");
            assert_eq!(effect["status"],"Draft");
        }
        refused(&engine,review).await;
        retain(out,&format!("karma-actions/{op}"),&result,"review cannot be repeated");
    }
}
