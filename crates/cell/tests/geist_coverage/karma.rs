//! Signed private Cell and saved Karma rules. Preserve named inputs,
//! scheduled lifetime and access decisions across owner invocation.
use super::*;
use management::Receipts;
use nucleus::{DecimalValue,karma::rule_field::RuleFieldInput};

use super::transfers::fixture::karma as fixture;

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

pub(super) async fn routing(out:&mut Receipts) {
    use store::karma::programs::{CreateProgramInput,ProgramMutationCommit};
    use nucleus::karma::{GeistBinding,GeistOperation};
    let (engine,_dir)=signed().await;
    let target=record(&engine,"destination").await;
    let created=engine.create_karma_program(CreateProgramInput{request_id:nucleus::new_uid("req"),
        program:program::manual(),actor_person_uid:None,owner_person_uid:None},chrono::Utc::now()).await.unwrap();
    let ProgramMutationCommit::Committed{handle,..}=created else {panic!("No program revision")};
    let program=handle.record_uid;
    let trigger=|uid:&str|json!({"do":"trigger","program":uid,"ticket":"single-occurrence"});
    refused(&engine,trigger(&program)).await;
    let action=Action::ActivateKarmaProgram{request_id:nucleus::new_uid("req"),program_uid:program.clone(),
        expected_handle_revision:handle.handle_revision,revision_hash:handle.head_revision_hash};
    let activated=records::execute(&engine,action).await;
    let current=store::karma::programs::get_handle(&engine.store.pool,&program).await.unwrap().unwrap();
    assert!(current.handle_revision>handle.handle_revision);
    retain(out,"engine/activate-karma-program",&activated,"unknown field and repeated approval");
    let binding=enabled(&engine,json!({"name":"Program destination","runtime":"rule","karma":[program],
        "result":{"read":"/event/inputs"}})).await;
    let reference=GeistBinding{uid:binding["uid"].as_str().unwrap().into(),revision:binding["revision"].as_u64().unwrap(),
        operation:GeistOperation::Decide,budget_ms:30000,review:true,signal:None,inputs:Default::default(),epoch:None};
    let connect=|name:&str|json!({"do":"connect","program":program,"template":name,"target":target,"binding":reference});
    refused(&engine,connect("absent")).await;
    let attached=send(&engine,connect("private.move")).await.unwrap();
    assert_eq!(attached["target"],target);
    let event=send(&engine,trigger(&program)).await.unwrap();
    assert!(event.is_string());
    assert_eq!(send(&engine,trigger(&program)).await.unwrap(),event);
    for _ in 0..16 {
        engine.advance_karma_time(chrono::Utc::now()).await.unwrap();
        if !store::karma::runs::has_pending_occurrences(&engine.store.pool).await.unwrap() {break;}
    }
    assert!(!store::karma::runs::has_pending_occurrences(&engine.store.pool).await.unwrap());
    let effects=engine.run_due_effects().await.unwrap();
    assert_eq!(effects.len(),1,"{effects:?}");
    assert!(effects[0].ok,"{}",effects[0].result);
    assert_eq!(effects[0].kind,"geist");
    let replay=send(&engine,json!({"do":"replay","binding":binding,"ticket":effects[0].result})).await.unwrap();
    assert_eq!(replay["matches"],true);
    retain(out,"geist/connect",&json!([attached,replay]),"unknown Act template");
    retain(out,"geist/trigger",&json!([event,replay]),"inactive program and duplicate ticket");
}

pub(super) async fn quantity_preview(out:&mut Receipts) {
    use engine::karma_preview::{Input,Limits,ProposedRule,Request as Preview};
    let (engine,_dir)=signed().await;
    let target=record(&engine,"inventory").await;
    record(&engine,"destination").await;
    // PreviewKarmaReading contains the evaluation instant. Compare both
    // complete payloads against the same clock and unchanged zero balance.
    let clock=nucleus::execution::Execution::new([19;32],
        nucleus::execution::now().timestamp_millis()).unwrap();
    let source="@inventory + 1";
    let sample=clock.scope(review::run_action(&engine,"preview-karma-reading",
        Action::PreviewKarmaReading{source:source.into()},json!({"source":source}))).await.unwrap();
    assert_eq!(store::records::quantity(&engine.store.pool,&target).await.unwrap().unwrap(),store::exact::zero());
    out.insert("engine/preview-karma-reading".into(),sample);
    let fields=["@inventory + 1","always","@destination"]
        .map(|s|RuleFieldInput::Text{source:s.into()});
    let mut request=Preview{
        proposals:vec![ProposedRule{identity:None,rule:None,expected_revision:None,fields}],
        limits:Limits{horizon_ms:1000,rule_evaluations:50,..Default::default()},
        inputs:vec![Input::Quantity{after_ms:1,record:"inventory".into(),value:store::exact::one()}],
        records:vec!["inventory".into()],quantity_basis:Default::default(),checks:Vec::new(),
        saved_checks:None,checks_start_ms:None,checking:Default::default(),
    };
    request.validate().unwrap();
    let args=json!({"request":request});
    let approval=review::run_action(&engine,"preview-karma-proposal",Action::PreviewKarmaProposal{request:request.clone()},args).await.unwrap();
    assert_eq!(approval["decision"],"declined");
    assert_eq!(store::records::quantity(&engine.store.pool,&target).await.unwrap().unwrap(),store::exact::zero());
    request.proposals.clear();
    assert!(request.validate().is_err());
    out.insert("engine.rule-preview/quantity".into(),approval);
}
