//! Exercise approved edits on disposable records. A positive receipt needs
//! native readback, a refused variant and proof that review cannot replay.
use super::*;
use engine::record_change::{Mutation, Request as Edit};
use management::Receipts;
use records::execute;
use transport::text_replica::{TextField, TextReplica};

async fn create(engine:&Engine) -> String {
    let organ = store::organs::ensure_local(&engine.store.pool, "http://fixture.test").await.unwrap();
    engine.set_signer(engine::trust::Signer::generate(&organ.uid, "fixture")).await.unwrap();
    engine.act(Action::CreateRecord {
        slug:None, kind:nucleus::RecordKind::Plain, head:"Private edits".into(), body:String::new(), quantity:3.,
    },None).await.unwrap().created.unwrap()
}

fn save(out:&mut Receipts, key:&str, effect:&Value, observed:&Value) {
    assert!(out.insert(key.into(),json!({
        "kind":"approved private record change",
        "receipt":nucleus::json::sha256_hex(effect).unwrap(),
        "readback":nucleus::json::sha256_hex(observed).unwrap(),
        "refusal":"unknown argument and replayed approval",
    })).is_none());
}

fn change(uid:&str, mutation:Mutation) -> Action {
    Action::ChangeRecord {request: Edit {id:nucleus::new_uid("op"),record_uid:uid.into(),mutation}}
}

pub(super) async fn scalar(out:&mut Receipts) {
    let (engine,_home) = host().await;
    let pool=&engine.store.pool;
    let uid = create(&engine).await;
    let changed = execute(&engine, Action::SetSlug {
        target:uid.clone(),slug:Some("editable-record".into()),
    }).await;
    let resolved = store::records::resolve_uid(pool,"editable-record").await.unwrap().unwrap();
    assert_eq!(resolved,uid);
    save(out,"engine/set-slug",&changed,&json!(resolved));
    let unit = store::concepts::ensure(pool,"private-metre").await.unwrap();
    let changed = execute(&engine,Action::SetUnit {target:uid.clone(),unit:Some(unit.clone())}).await;
    let row = store::records::get(pool,&uid).await.unwrap().unwrap();
    assert_eq!(row.unit_uid.as_ref(),Some(&unit));
    save(out,"engine/set-unit",&changed,&json!(row.unit_uid));
    for (name, command, value) in [
        ("deactivate", Action::Deactivate {target:uid.clone()}, 0.),
        ("activate", Action::Activate {target:uid.clone()}, 1.),
    ] {
        let changed=execute(&engine,command).await;
        let quantity=store::records::quantity(pool,&uid).await.unwrap().unwrap().to_f64();
        assert_eq!(quantity,value);
        save(out,&format!("engine/{name}"),&changed,&json!(quantity));
    }
    let changed=execute(&engine,Action::DeleteRecord {target:uid.clone()}).await;
    assert!(store::records::get(pool,&uid).await.unwrap().is_none());
    assert!(store::records::resolve_uid(pool,"editable-record").await.unwrap().is_none());
    save(out,"engine/delete-record",&changed,&json!({"deleted":uid}));
}

pub(super) async fn text(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let uid=create(&engine).await;
    let direct=execute(&engine,Action::EditRecordText {
        target:uid.clone(),head:Some("New title".into()),body:Some("First".into()),
    }).await;
    let text=engine.doc_text(&uid).await.unwrap();
    assert_eq!(text,("New title".into(),"First".into()));
    save(out,"engine/edit-record-text",&direct,&json!(text));
    let snapshot=engine.collab_snapshot(&uid).await.unwrap();
    let mut doc=TextReplica::from_snapshot(&snapshot).unwrap();
    doc.splice(TextField::Body,5,0," revision").unwrap();
    let changed=execute(&engine,change(&uid,Mutation::Text {
        update_base64:doc.take_update().unwrap().unwrap(),
    })).await;
    let text=engine.doc_text(&uid).await.unwrap();
    assert_eq!(text,("New title".into(),"First revision".into()));
    save(out,"engine.record-change/text",&changed,&json!(text));
}

pub(super) async fn work(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let uid=create(&engine).await;
    let work=||store::records::get_extension(&engine.store.pool,&uid,"work");
    let changed=execute(&engine,change(&uid,Mutation::WorkMetadata {
        value:json!({"start":"2026-04-08","due":"2026-04-10","estimate_min":30,"logs":[]}),
    })).await;
    let fields=work().await.unwrap().unwrap();
    assert_eq!(fields["start"],"2026-04-08");
    assert_eq!(fields["due"],"2026-04-10");
    assert_eq!(fields["estimate_min"].as_f64(),Some(30.));
    save(out,"engine.record-change/work_metadata",&changed,&fields);
    let start=execute(&engine,change(&uid,Mutation::Timer {running:true})).await;
    let active=work().await.unwrap().unwrap();
    assert_eq!(active["logs"].as_array().unwrap().len(),1);
    let first=&active["logs"][0];
    assert!(first["start"].is_string() && first["end"].is_null());
    let stop=execute(&engine,change(&uid,Mutation::Timer {running:false})).await;
    let stopped=work().await.unwrap().unwrap();
    assert_eq!(stopped["logs"][0]["start"],first["start"]);
    assert!(stopped["logs"][0]["end"].is_string());
    save(out,"engine.record-change/timer",&json!([start,stop]),&stopped);
    let log=|value|change(&uid,Mutation::WorkLog {log_id:"work.log:before".into(),value});
    let entry=json!({"start":"2026-04-08T09:00:00Z","end":"2026-04-08T09:05:00Z"});
    let appended=execute(&engine,log(Some(entry.clone()))).await;
    let history=work().await.unwrap().unwrap();
    assert_eq!(history["logs"].as_array().unwrap().len(),2);
    assert!(history["logs"].as_array().unwrap().contains(&entry));
    let removed=execute(&engine,log(None)).await;
    assert_eq!(work().await.unwrap().unwrap()["logs"],stopped["logs"]);
    save(out,"engine.record-change/work_log",&json!([appended,removed]),&history);
}

pub(super) async fn assertions(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let uid=create(&engine).await;
    let pool=&engine.store.pool;
    let predicate=store::concepts::ensure(pool,"private-position").await.unwrap();
    let initial=execute(&engine,change(&uid,Mutation::Assertion {
        predicate:predicate.clone(),object:None,quantity:Some("10".into()),unit:None,
    })).await;
    let assertion=initial["created"].as_str().unwrap();
    let changed=execute(&engine,change(&uid,Mutation::NumberAssertion {predicate,position:1})).await;
    assert_eq!(changed["created"],assertion);
    let rows=store::assertions::for_subjects(pool,std::slice::from_ref(&uid)).await.unwrap();
    let row=rows.iter().find(|r|r.uid==assertion).unwrap();
    let value=row.quantity.as_ref().unwrap().to_string();
    assert_eq!(value,"1");
    save(out,"engine.record-change/number_assertion",&changed,&json!([row.uid,value]));
    let changed=execute(&engine,change(&uid,Mutation::RetractAssertion {assertion:assertion.into()})).await;
    let rows=store::assertions::for_subjects(pool,std::slice::from_ref(&uid)).await.unwrap();
    assert!(rows.iter().all(|r|r.uid!=assertion));
    save(out,"engine.record-change/retract_assertion",&changed,&json!({"removed":assertion}));
}
