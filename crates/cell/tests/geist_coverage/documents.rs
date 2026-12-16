//! Two live service streams share a private document. Verify event delivery,
//! journal admission and completion independently from the local command.
use super::*;
use base64::{Engine as _,engine::general_purpose::STANDARD};
use engine::record_change::{Mutation,Request as Edit};
use transport::text_replica::{TextField,TextReplica};

pub(super) async fn event(owner:&dyn Owner,out:&mut Receipts,stream:&str,kind:&str,id:Option<&str>)->Value {
    let query=call(stream,"events",json!({"after":0}));
    let event=tokio::time::timeout(std::time::Duration::from_secs(5),async {
        loop {
            let answer=owner.handle(None,Intent::Read(query.clone())).await.unwrap();
            assert_eq!(answer["gap"],false);
            for row in answer["rows"].as_array().unwrap() {
                let entry=&row["event"];
                if entry["type"]==kind && id.is_none_or(|expected|entry["id"]==expected)
                    && (kind!="collab_cursors" || entry["cursors"].as_array().is_some_and(|rows|!rows.is_empty())) {
                    return entry.clone();
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }).await.unwrap_or_else(|_|panic!("Missing {kind} on {stream}"));
    let other=owner.handle(Some("foreign-reader"),Intent::Read(query)).await.unwrap();
    assert_eq!(other["rows"],json!([]));
    out.entry(format!("replies/{kind}")).or_insert_with(||json!({"kind":"native subscription event",
        "digest":nucleus::json::sha256_hex(&event).unwrap(),
        "refusal":"different principal cannot read this subscription"}));
    event
}

pub(super) async fn attachments(owner:&dyn Owner,out:&mut Receipts,uid:&str) {
    let data=STANDARD.encode(serde_json::to_vec(&nucleus::drawing::Drawing::default()).unwrap());
    let upload=request(owner,out,"assets","description_asset",json!({"id":"put","request":{
        "operation":"put","kind":"drawing","record":uid,"data_base64":data}})).await;
    let stored=&upload[0]["response"];
    assert_eq!(stored["result"],"stored");
    let digest=stored["asset"].as_str().unwrap();
    assert_eq!(digest.len(),64);
    let download=request(owner,out,"assets","description_asset",json!({"id":"get","request":{
        "operation":"get","record":uid,"asset":digest}})).await;
    assert_eq!(download[0]["response"],json!({"result":"data","kind":"drawing","data_base64":data}));
}

pub(super) async fn exercise(engine:&Engine,owner:&dyn Owner,out:&mut Receipts,uid:&str) {
    let view=Action::SaveProtein{slug:"views.service-private".into(),head:"Live record".into(),
        ast:json!({"source":"record","where":[{"all":[{"uid_eq":uid}]}],"fields":["uid","body"]})};
    engine.act(view,None).await.unwrap();
    let opened=request(owner,out,"reader","subscribe_saved",json!({"id":"view","name":"views.service-private"})).await;
    assert_eq!(opened[0]["type"],"snapshot");
    assert_eq!(opened[0]["rows"][0]["uid"],uid);
    let mut snapshot=String::new();
    for stream in ["reader","writer"] {
        let joined=request(owner,out,stream,"collab_join",json!({"id":"join","record_uid":uid})).await;
        let state=&joined[0];
        assert_eq!(state["type"],"collab_state");
        assert_eq!(state["record_uid"],uid);
        assert!(state["writable"].as_array().unwrap().iter().any(|v|v=="body"));
        snapshot=state["snapshot_base64"].as_str().unwrap().to_owned();
    }
    let mut doc=TextReplica::from_snapshot(&snapshot).unwrap();
    let position=json!({"record_uid":uid,"property":"body","anchor":"alpha","focus":"beta"});
    assert_eq!(request(owner,out,"writer","collab_presence",position).await,json!([]));
    let cursors=event(owner,out,"reader","collab_cursors",None).await;
    assert_eq!(cursors["record_uid"],uid);
    assert!(cursors["cursors"].as_array().unwrap().iter().any(|v|v["anchor"]=="alpha" && v["focus"]=="beta"));
    doc.splice(TextField::Body,0,0,"editable").unwrap();
    let update=doc.take_update().unwrap().unwrap();
    let ack=request(owner,out,"writer","collab_update",json!({"id":"body","record_uid":uid,
        "update_base64":update})).await;
    assert_eq!(ack[0]["type"],"collab_ack");
    assert_eq!(ack[0]["record_uid"],uid);
    assert_eq!(engine.doc_text(uid).await.unwrap().1,"editable");
    let changed=event(owner,out,"reader","collab_change",None).await;
    assert_eq!(changed["record_uid"],uid);
    assert!(!changed["update_base64"].as_str().unwrap().is_empty());
    let refreshed=event(owner,out,"reader","update",Some("view")).await;
    assert_eq!(refreshed["rows"][0]["body"],"editable");

    doc.splice(TextField::Body,8,0," again").unwrap();
    let id=nucleus::new_uid("op");
    let edit=Edit{id:id.clone(),record_uid:uid.into(),mutation:Mutation::Text{
        update_base64:doc.take_update().unwrap().unwrap()}};
    let args=json!({"request":edit});
    let denied=call("writer","edit",args.clone());
    assert!(owner.handle(Some("foreign-writer"),Intent::Check(denied)).await.is_err());
    let durable=request(owner,out,"writer","edit",args).await;
    assert_eq!(durable[0]["type"],"journaled");
    assert_eq!(durable[0]["id"],id);
    event(owner,out,"writer","action_ok",Some(&id)).await;
    assert_eq!(engine.doc_text(uid).await.unwrap().1,"editable again");
    for stream in ["reader","writer"] {
        assert_eq!(request(owner,out,stream,"collab_leave",json!({"record_uid":uid})).await,json!([]));
    }
}
