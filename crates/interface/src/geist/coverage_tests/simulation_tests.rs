//! The attached Design owner creates private Cells and its own isolated
//! loopback peer. An edit of a Record here must stay off the host Cell.
use super::*;

fn local(name:&str,args:Value)->Call {
    Call { owner:"design".into(),subject:"private".into(),version:1,part:vec![],
        member:format!("simulation/{name}"),args }
}

fn save(cases:&mut Cases,member:&str,receipt:&Value,refusal:&str) {
    let (family,member)=match member {
        "proposal"=>("simulation-reads","simulation/proposal"),
        s if s.starts_with("edit/")=>("simulation-edits",&s[5..]),
        s=>("simulation",s),
    };
    cases.save(family,member,json!({"kind":"private Design cell","refusal":refusal,
        "receipt":nucleus::json::sha256_hex(receipt).unwrap()}));
}

async fn read(owner:&dyn Owner,member:&str,args:Value)->Value {
    let mut substituted=args.clone();
    substituted["kind"]=json!("status");
    assert!(owner.handle(None,Intent::Read(local(member,substituted))).await.is_err());
    let source=Intent::Read(local(member,args));
    assert!(owner.handle(Some("guest"),source.clone()).await.is_err());
    owner.handle(None,source).await.unwrap()
}

async fn perform(owner:&dyn Owner,cases:&mut Cases,member:&str,args:Value,outcome:&str)->Value {
    let mut substituted=args.clone();
    substituted["kind"]=json!("stop");
    assert!(owner.handle(None,Intent::Check(local(member,substituted))).await.is_err());
    let call=local(member,args);
    let offer=owner.handle(None,Intent::Check(call.clone())).await.unwrap();
    assert_eq!(offer["review"],true);
    let submit=|guard:Value|Intent::Apply{call:call.clone(),guard,ticket:member.into(),
        binding:Revision{uid:"private".into(),revision:1},expires_at_ms:i64::MAX};
    assert!(owner.handle(None,submit(json!("superseded"))).await.is_err());
    let valid=submit(offer["guard"].clone());
    let receipt=owner.handle(None,valid.clone()).await.unwrap();
    assert_eq!(receipt["kind"],outcome);
    assert_eq!(receipt["replayed"],false);
    let repeated=owner.handle(None,valid).await.unwrap();
    assert_eq!(repeated["replayed"],true);
    assert_eq!(receipt["step"],repeated["step"]);
    save(cases,member,&receipt,"changed owner guard");
    receipt
}

pub(super) async fn exercise(engine:&engine::Engine,cases:&mut Cases) {
    let attached=engine.behaviors.owner("design").unwrap();
    let owner=attached.as_ref();
    let description=owner.handle(None,Intent::Describe(Some("simulation/action".into()))).await.unwrap();
    let signatures=&description["simulation"]["signatures"];
    assert_eq!(signatures["simulation"]["action"],json!({"action":"Action"}));
    assert_eq!(signatures["simulation-edits"]["property"],json!({"mutation":"Mutation","record":"String"}));
    assert_eq!(signatures["simulation-reads"]["simulation/proposal"],json!({"record":"String"}));
    let status=read(owner,"status",json!({})).await;
    assert_eq!(status["kind"],"closed");
    let create=perform(owner,cases,"action",json!({"action":{"action":"create-record",
        "kind":"plain","head":"Study","body":"","quantity":1.0}}),"accepted").await;
    let id=create["created"].as_str().unwrap();
    assert!(nucleus::valid_uid(id,"r"));
    let record=json!({"record":id});
    let opened=read(owner,"status",json!({})).await;
    assert_eq!(opened["kind"],"ready");
    save(cases,"status",&opened,"guest access");
    let original=read(owner,"quantity",record.clone()).await;
    perform(owner,cases,"edit/text",json!({"record":id,"head":"Updated"}),"accepted").await;
    let changed=read(owner,"proposal",record.clone()).await;
    assert_eq!(changed["proposal"]["records"][0]["head"],"Study");
    assert_eq!(changed["current"]["head"],"Updated");
    save(cases,"proposal",&changed,"guest access");
    perform(owner,cases,"edit/property",json!({"record":id,"mutation":{"kind":"quantity","value":"3.25"}}),"accepted").await;
    let quantity=read(owner,"quantity",record.clone()).await;
    assert_ne!(quantity["value"],original["value"]);
    let value:nucleus::DecimalValue=serde_json::from_value(quantity["value"].clone()).unwrap();
    assert_eq!(value.to_f64(),3.25);
    save(cases,"quantity",&quantity,"guest access");
    perform(owner,cases,"edit/work",json!({"record":id,"value":{"estimate_min":30}}),"accepted").await;
    let work=read(owner,"proposal",record).await;
    assert_eq!(work["current"]["work"]["estimate_min"].as_f64(),Some(30.));
    perform(owner,cases,"pair",json!({"code":"companion"}),"paired").await;
    perform(owner,cases,"sync",json!({}),"synced").await;
    perform(owner,cases,"stop",json!({}),"stopped").await;
    assert_eq!(read(owner,"status",json!({})).await["kind"],"closed");
    assert!(::store::records::get(&engine.store.pool,id).await.unwrap().is_none());
}
