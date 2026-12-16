//! Use the service owner attached to a private command Cell. Observe typed
//! replies, subscription state and native events without connecting peers,
//! starting a provider or accessing the owner’s shell.
use super::*;
use management::Receipts;
use nucleus::geist::{Call,Revision};
#[path = "assistants.rs"]
mod assistants;
#[path = "calls.rs"]
mod calls;
#[path = "documents.rs"]
mod documents;
#[path = "service_hosts.rs"]
mod hosts;
#[path = "session.rs"]
mod live;
#[cfg(target_os = "linux")]
#[path = "login.rs"]
pub(super) mod login;
#[cfg(target_os = "linux")]
#[path = "terminal.rs"]
pub(super) mod pty;

fn call(stream:&str,member:&str,args:Value)->Call {
    Call {owner:"services".into(),subject:stream.into(),part:vec![],version:1,member:member.into(),args}
}

fn binding(stream:&str)->Revision {
    Revision{uid:format!("fixture-{stream}"),revision:1}
}

fn apply(call:&Call,guard:Value)->Intent {
    Intent::Apply {call:call.clone(),guard,ticket:nucleus::new_uid("ticket"),
        binding:binding(&call.subject),expires_at_ms:i64::MAX}
}

fn evidence(out:&mut Receipts,family:&str,member:&str,observed:&Value) {
    out.entry(format!("{family}/{member}")).or_insert_with(||json!({
        "kind":"native transport","digest":nucleus::json::sha256_hex(observed).unwrap(),
        "refusal":"member substitution before dispatch and retired stream generation"
    }));
}

async fn request(owner:&dyn Owner,out:&mut Receipts,stream:&str,member:&str,args:Value)->Value {
    let call=call(stream,member,args);
    let checked=owner.handle(None,Intent::Check(call.clone())).await.unwrap();
    if member=="command" {
        assert_eq!(checked["review"],true);
        assert!(owner.handle(Some("guest"),Intent::Check(call.clone())).await.is_err());
        assert!(owner.handle(Some("guest"),apply(&call,checked["guard"].clone())).await.is_err());
        let mut invalid=call.clone();
        invalid.args["request"]["extra"]=json!("undeclared");
        assert!(owner.handle(None,Intent::Check(invalid)).await.is_err());
    }
    let mut invalid=call.clone();
    invalid.args["type"]=json!("act");
    assert!(owner.handle(None,Intent::Check(invalid)).await.is_err());
    let mut extra=call.clone();
    extra.args["undeclared_argument"]=json!(true);
    assert!(owner.handle(None,Intent::Check(extra)).await.is_err());
    assert!(owner.handle(None,apply(&call,json!("retired"))).await.is_err());
    let result=owner.handle(None,apply(&call,checked["guard"].clone())).await
        .unwrap_or_else(|reason|panic!("Service {member}: {reason}"));
    let rows=&result["messages"];
    for row in rows.as_array().into_iter().flatten() {
        let kind=row["type"].as_str().unwrap();
        assert_ne!(kind,"error","{member}: {row}");
        evidence(out,"replies",kind,row);
    }
    evidence(out,"services",member,&result);
    if member=="command" {
        let operation=call.args["request"]["operation"].as_str().unwrap();
        let expected=match operation {
            "run"=>"started","history"=>"history","read"=>"output",
            "input"|"resize"|"stop"=>"ok",_=>panic!("Unexpected command request"),
        };
        assert_eq!(rows["id"],call.args["id"]);
        assert_eq!(rows["result"]["result"],expected);
        out.entry(format!("services.command/{operation}")).or_insert_with(||json!({
            "kind":"private Command service",
            "digest":nucleus::json::sha256_hex(&(&call.args,&result)).unwrap(),
            "refusal":"remote actor refused at check and apply, undeclared argument and retired stream"
        }));
    }
    let operation = match member {
        "call" => {
            let command=&call.args["operation"];
            Some(command.as_str().or_else(||command.as_object()?.keys().next().map(String::as_str))
                .expect("Missing call operation"))
        }
        "description_asset" => Some(match call.args["request"]["operation"].as_str() {
            Some("put") => "Put", Some("get") => "Get",
            _ => panic!("Unrecognized asset request"),
        }),
        _ => None,
    };
    if let Some(arm)=operation {
        let proof=out.get_mut(&format!("services/{member}")).unwrap();
        proof["operations"][arm]=json!({
            "digest":nucleus::json::sha256_hex(&json!([arm,rows])).unwrap(),
            "refusal":"member substitution and retired stream generation"
        });
    }
    rows.clone()
}

async fn subscriptions(owner:&dyn Owner,out:&mut Receipts,uid:&str) {
    let protein=json!({"source":"record","where":[{"uid_eq":uid}],"fields":["uid","head","quantity"]});
    let ask=|name:&str,args:Value| {
        let mut args=args;
        args["id"]=json!("feed");
        call("feed",name,args)
    };
    let records=request(owner,out,"feed","subscribe",json!({"id":"plain","protein":protein})).await;
    assert_eq!(records[0]["type"],"snapshot");
    assert_eq!(records[0]["rows"][0]["uid"],uid);
    let watched=request(owner,out,"feed","watch",json!({"id":"feed","protein":protein})).await;
    assert_eq!(watched[0]["type"],"row_snapshot");
    let snapshot=&watched[0]["snapshot"];
    assert_eq!(snapshot["total"],1);
    assert_eq!(snapshot["rows"][0]["id"],uid);
    let confirmed=request(owner,out,"feed","acknowledge",json!({"id":"feed","revision":snapshot["revision"]})).await;
    assert_eq!(confirmed,json!([]));
    let arranged=request(owner,out,"feed","arrange",json!({"id":"feed",
        "arrange":{"horizontal":{"property":"quantity"}}})).await;
    assert!(arranged.as_array().is_some_and(|a|!a.is_empty()));
    request(owner,out,"feed","demand",json!({"id":"feed","demand":{"keys_only":true}})).await;
    let replayed=request(owner,out,"feed","resync",json!({"id":"feed"})).await;
    assert_eq!(replayed[0]["type"],"row_snapshot");
    let changed=&replayed[0]["snapshot"];
    assert_eq!(changed["total"],1);
    assert_eq!(changed["keys"],snapshot["keys"]);
    assert!(changed["groups"].is_object());
    assert_eq!(changed["rows"],json!([]));
    let close=request(owner,out,"feed","unsubscribe",json!({"id":"feed"})).await;
    assert_eq!(close,json!([]));
    let gone=ask("resync",json!({}));
    let guard=owner.handle(None,Intent::Check(gone.clone())).await.unwrap();
    assert!(owner.handle(None,apply(&gone,guard["guard"].clone())).await.is_err());
}

async fn lanes(owner:&dyn Owner,out:&mut Receipts) {
    for stream in ["listener","sender"] {
        assert_eq!(request(owner,out,stream,"lane_join",json!({"room":"private"})).await,json!([]));
    }
    request(owner,out,"sender","lane_send",json!({"room":"private","payload":{"sample":43}})).await;
    let events=call("listener","events",json!({"after":0}));
    let mut wrong=events.clone();
    wrong.owner="desktop".into();
    assert!(owner.handle(None,Intent::Read(wrong)).await.is_err());
    let malformed=call("listener","events",json!({"after":-1}));
    assert!(owner.handle(None,Intent::Read(malformed)).await.is_err());
    let mut cursor=0;
    let event=tokio::time::timeout(std::time::Duration::from_secs(3),async {
        loop {
            let page=owner.handle(None,Intent::Read(events.clone())).await.unwrap();
            if let Some(row)=page["rows"].as_array().unwrap().iter().find(|r|r["event"]["type"]=="lane_event") {
                cursor=row["sequence"].as_u64().unwrap();
                break row["event"].clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }).await.expect("Private lane event");
    assert_eq!(event["room"],"private");
    assert_eq!(event["payload"]["sample"],43);
    let foreign=owner.handle(Some("another"),Intent::Read(events)).await.unwrap();
    assert_eq!(foreign["rows"],json!([]));
    let consumed=owner.handle(None,Intent::Read(call("listener","events",json!({"after":cursor})))).await.unwrap();
    assert!(consumed["rows"].as_array().unwrap().iter().all(|r|r["sequence"].as_u64().unwrap()>cursor));
    out.insert("replies/lane_event".into(),json!({"kind":"native event","sequence":cursor,
        "refusal":"other principal cannot read this stream"}));
    for stream in ["listener","sender"] {
        assert_eq!(request(owner,out,stream,"lane_leave",json!({"room":"private"})).await,json!([]));
    }
}

pub(super) async fn exercise(out:&mut Receipts,directory:PathBuf,failures:&mut Vec<String>) {
    std::fs::create_dir(&directory).unwrap();
    let cell=Box::pin(cell::Cell::open_command(cell::CellOptions{
        data_dir:Some(directory.clone()),..Default::default()
    })).await.unwrap();
    let engine=cell.engine();
    let service=engine.behaviors.owner("services").unwrap();
    let owner=service.as_ref();
    let description=owner.handle(None,Intent::Describe(None)).await.unwrap();
    assert_eq!(description["parameters"]["act"]["action"],"Action");
    assert_eq!(description["reply_parameters"]["action_ok"]["facts"],"usize");
    // The standalone Engine has no transport. Compare the declared fields
    // only here, with the real service registry attached to the private Cell.
    let report=engine.geist(None,Request::Coverage).await.unwrap();
    for family in ["services","services.command","services.fiote","services.connections",
        "services.speech","services.voice","replies"] {
        let entry=&report["families"][family];
        let fields=&entry["field_comparison"];
        assert_eq!(entry["status"],"described","{family}: {fields}");
        assert_eq!(fields["unresolved"],0,"{family}: {fields}");
    }
    for invalid in [json!({"after":-1}),json!({"cursor":0}),json!(0)] {
        assert!(owner.handle(None,Intent::Read(call("feed","events",invalid))).await.is_err());
    }
    let history=json!({"id":"check","request":{"operation":"history","command":nucleus::new_uid("r")}});
    let local=call("private","command",history.clone());
    let checked=owner.handle(None,Intent::Check(local.clone())).await.unwrap();
    assert_eq!(checked["review"],true);
    assert!(owner.handle(Some("remote"),Intent::Check(local.clone())).await.is_err());
    let denied=owner.handle(Some("remote"),apply(&local,checked["guard"].clone())).await.unwrap_err();
    assert!(denied.contains("device operator"));
    let mut expired=apply(&local,checked["guard"].clone());
    if let Intent::Apply{expires_at_ms,..}=&mut expired { *expires_at_ms=0; }
    assert!(owner.handle(None,expired).await.is_err());
    let before=owner.handle(None,Intent::Discover(Value::Null)).await.unwrap();
    assert_eq!(before["items"],json!([]));
    let queried=request(owner,out,"private","command",history).await;
    assert_eq!(queried["id"],"check");
    assert_eq!(queried["result"]["result"],"history");
    assert_eq!(queried["result"]["runs"],json!([]));
    let frame = documents::event(owner,out,"private","command",Some("check")).await;
    assert_eq!(queried, json!({"id":frame["id"],"result":frame["response"]}));
    let operation=Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Plain,
        head:"Service owner".into(),body:String::new(),quantity:3.};
    let args=json!({"id":"edit","action":operation});
    let action=call("feed","act",args.clone());
    assert!(owner.handle(Some("absent-login"),apply(&action,Value::Null)).await.is_err());
    let created=request(owner,out,"feed","act",args).await;
    assert_eq!(created[0]["type"],"action_ok");
    let uid=created[0]["created"].as_str().unwrap();
    assert_eq!(store::records::quantity(&engine.store.pool,uid).await.unwrap().unwrap().to_f64(),3.);
    macro_rules! run {
        ($name:ident,$proofs:ident,$step:expr) => {{
            let result=isolate(failures,concat!("services/",stringify!($name)),async {
                let mut $proofs=Receipts::new();
                Box::pin($step).await;
                $proofs
            }).await;
            if let Some(receipts)=result {
                for (name,proof) in receipts { out.entry(name).or_insert(proof); }
            }
        }};
    }
    run!(session,proofs,live::exercise(engine,owner,&mut proofs));
    run!(subscriptions,proofs,subscriptions(owner,&mut proofs,uid));
    run!(workspace,proofs,hosts::workspace(engine,owner,&mut proofs));
    run!(presentation,proofs,hosts::presentation(engine,owner,&mut proofs,uid));
    run!(notifications,proofs,hosts::notifications(engine,owner,&mut proofs,uid));
    run!(assistant,proofs,hosts::assistant(cell.runtime(),&directory,&mut proofs));
    run!(assistant_forms,proofs,assistants::exercise(cell.runtime(),&directory,&mut proofs));
    #[cfg(target_os = "linux")]
    run!(login,proofs,login::exercise(cell.runtime(),&directory,&mut proofs));
    run!(lanes,proofs,lanes(owner,&mut proofs));
    run!(assets,proofs,documents::attachments(owner,&mut proofs,uid));
    run!(documents,proofs,documents::exercise(engine,owner,&mut proofs,uid));
    run!(calls,proofs,calls::exercise(engine,owner,&mut proofs));
    for (name,args) in [
        ("sync_inspect",json!({"id":"inspect"})),
        ("sync_history_policy",json!({"id":"policy","retention":nucleus::sync::Retention::default()})),
        ("sync_forget_history",json!({"id":"discard"})),
    ] {
        let result=request(owner,out,"feed",name,args).await;
        assert_eq!(result[0]["type"],"sync_status");
        assert!(result[0]["overview"].is_object());
    }
    let previous=owner.handle(None,Intent::Check(local.clone())).await.unwrap();
    assert!(previous["guard"].is_string());
    for stream in ["feed","sender","listener","private","assets","reader","writer","host","guest","space"] {
        owner.handle(None,Intent::Release(binding(stream))).await.unwrap();
    }
    assert!(owner.handle(None,apply(&local,previous["guard"].clone())).await.is_err());
    let after=owner.handle(None,Intent::Discover(Value::Null)).await.unwrap();
    assert_eq!(after["items"],json!([]));
    drop(service);
    cell.shutdown().await;
}
