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
    assert_eq!(text,("New title".to_owned(),"First".to_owned()));
    save(out,"engine/edit-record-text",&direct,&json!(text));
    let snapshot=engine.collab_snapshot(&uid).await.unwrap();
    let mut doc=TextReplica::from_snapshot(&snapshot).unwrap();
    doc.splice(TextField::Body,5,0," revision").unwrap();
    let changed=execute(&engine,change(&uid,Mutation::Text {
        update_base64:doc.take_update().unwrap().unwrap(),
    })).await;
    let text=engine.doc_text(&uid).await.unwrap();
    assert_eq!(text,("New title".to_owned(),"First revision".to_owned()));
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
    let key = "engine.record-change/work_log";
    save(out,key,&json!([appended,removed]),&history);
    for (member, effect, observed) in [
        ("WorkLog", &appended, &history),
        ("DeleteWorkLog", &removed, &stopped),
    ] {
        out.get_mut(key).unwrap()["operations"][member] = json!({
            "digest":nucleus::json::sha256_hex(&json!([member,effect,observed["logs"]])).unwrap(),
            "refusal":"unknown journal field and second approval refused"
        });
    }
}

/// The two Board gestures share an Engine request. Exercise each payload
/// in a private, non-replicated thread and verify the ordered stored parts.
pub(super) async fn messages(out: &mut Receipts) {
    use nucleus::message::MessagePart;
    let (engine, _home) = host().await;
    let target = create(&engine).await;
    let pool = &engine.store.pool;
    let created = execute(&engine, Action::CreateThread {
        target, head: "Private notes".into(),
    }).await;
    let thread = created["created"].as_str().unwrap();
    let row = store::records::get(pool, thread).await.unwrap().unwrap();
    assert_eq!(row.head, "Private notes");
    save(out, "engine/create-thread", &created, &json!(row.head));

    let mut arms = json!({});
    let mut ids = Vec::new();
    for (member, body, content) in [
        ("CreateMessage", "Plain note", Vec::new()),
        ("PostMessage", "Attached note", vec![MessagePart::Text { text: "Detail".into() }]),
    ] {
        let result = execute(&engine, Action::CreateMessage {
            thread: thread.into(), body: body.into(), content: content.clone(),
            author: None, state: nucleus::MessageState::Finished, parent: None, references: Vec::new(),
        }).await;
        let uid = result["created"].as_str().unwrap();
        let message = store::records::get(pool, uid).await.unwrap().unwrap();
        assert_eq!(message.body, body);
        let parts = store::message_content::load(pool, uid).await.unwrap();
        assert_eq!(parts, content);
        let links = store::assertions::for_subjects(pool, &[uid.to_owned()]).await.unwrap();
        assert!(links.iter().any(|a| a.object_uid.as_deref() == Some(thread)));
        arms[member] = json!({
            "digest": nucleus::json::sha256_hex(&json!([member, result, message.body, parts])).unwrap(),
            "refusal": "undeclared argument and replayed approval refused",
        });
        ids.push(uid.to_owned());
    }
    assert_ne!(ids[0], ids[1]);
    save(out, "engine/create-message", &json!(ids), &arms);
    out.get_mut("engine/create-message").unwrap()["operations"] = arms;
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

pub(super) async fn draft(out:&mut Receipts) {
    let (engine,_home)=host().await;
    create(&engine).await;
    let draft=engine::record_creation::Draft {
        head:"Field notes".into(),body:"Private text".into(),
        slug:Some("field-notes".into()),quantity:"3.125".into(),..Default::default()
    };
    let uid=draft.uid.clone();
    let created=execute(&engine,Action::CreateRecordDraft {draft}).await;
    assert_eq!(created["created"],uid);
    let row=store::records::get(&engine.store.pool,&uid).await.unwrap().unwrap();
    assert_eq!(row.head,"Field notes");
    assert_eq!(row.body,"Private text");
    assert_eq!(row.quantity.to_string(),"3.125");
    save(out,"engine/create-record-draft",&created,&json!([row.uid,row.slug,row.quantity]));
    let shape=json!({"status":"verified","position":3});
    let changed=execute(&engine,Action::SetExtension {
        target:uid.clone(),namespace:"private.fixture".into(),fds:shape.clone(),
    }).await;
    let actual=store::records::get_extension(&engine.store.pool,&uid,"private.fixture").await.unwrap().unwrap();
    assert_eq!(actual,shape);
    save(out,"engine/set-extension",&changed,&actual);
}

pub(super) async fn component(out:&mut Receipts) {
    use nucleus::component::{ComponentState,Composition,Document,Part};
    let (engine,_home)=host().await;
    create(&engine).await;
    let name="Private composition";
    let body=Document::encode(Composition {
        name:name.into(),origin:None,parts:vec![Part {
            id:"content".into(),settings:Default::default(),events:Vec::new(),position:[0,0],size:[160,64],
            component:ComponentState::Text {text:"Readback".into()},
        }],
    }).unwrap();
    let created=execute(&engine,Action::CreateCustomComponent {head:name.into(),body:body.clone()}).await;
    let uid=created["created"].as_str().unwrap();
    let row=store::records::get(&engine.store.pool,uid).await.unwrap().unwrap();
    assert_eq!(row.head,name);
    assert_eq!(row.body,body);
    assert_eq!(Document::decode(&row.body).unwrap().composition.parts.len(),1);
    save(out,"engine/create-custom-component",&created,&json!([row.uid,row.body]));
}

pub(super) async fn extensions(out:&mut Receipts) {
    use nucleus::record_extension::{Field,FieldKind,Request as Extension,Schema,SCHEMA_NAMESPACE,VALUES_NAMESPACE};
    let (engine,_home)=host().await;
    let uid=create(&engine).await;
    let pool=&engine.store.pool;
    let read=|target:Option<&str>,request:&Extension|json!({"do":"read","call":{
        "owner":"engine","version":1,"member":"record-extensions","args":{"target":target,"request":request},
    }});
    let mut schema=Schema {name:"Private form".into(),fields:vec![Field {
        id:"note".into(),name:"Note".into(),kind:FieldKind::Text,archived:false,choices:vec![],
    }]};
    let request=Extension::Create {id:nucleus::new_uid("op"),schema:schema.clone()};
    assert!(send(&engine,read(None,&request)).await.is_err());
    let created=execute(&engine,Action::RecordExtensions {target:None,request}).await;
    let id=created["created"].as_str().unwrap();
    let current=store::records::get_extension(pool,id,SCHEMA_NAMESPACE).await.unwrap().unwrap();
    assert_eq!(current["revision"],1);
    assert_eq!(current["schema"],json!(schema));
    save(out,"engine.record-extensions/create",&created,&current);

    schema.fields[0].name="Annotation".into();
    let request=Extension::Save {id:nucleus::new_uid("op"),expected_revision:1,schema:schema.clone()};
    assert!(send(&engine,read(Some(id),&request)).await.is_err());
    let saved=execute(&engine,Action::RecordExtensions {target:Some(id.into()),request}).await;
    let current=store::records::get_extension(pool,id,SCHEMA_NAMESPACE).await.unwrap().unwrap();
    assert_eq!(current["revision"],2);
    assert_eq!(current["schema"],json!(schema));
    save(out,"engine.record-extensions/save",&saved,&current);

    let request=Extension::Apply {
        id:nucleus::new_uid("op"),schema:id.into(),expected_revision:0,expected_schema_revision:2,
        values:[("note".into(),json!("Verified"))].into(),remove:false,
    };
    assert!(send(&engine,read(Some(&uid),&request)).await.is_err());
    assert!(store::records::get_extension(pool,&uid,VALUES_NAMESPACE).await.unwrap().is_none());
    let applied=execute(&engine,Action::RecordExtensions {target:Some(uid.clone()),request}).await;
    let extension=store::records::get_extension(pool,&uid,VALUES_NAMESPACE).await.unwrap().unwrap();
    save(out,"engine.record-extensions/apply",&applied,&extension);

    let request=Extension::Inspect {catalog:false,schemas:vec![id.into()]};
    let inspect=read(Some(&uid),&request);
    let action=Action::RecordExtensions {target:Some(uid.clone()),request};
    assert!(action.observes_state());
    assert!(!action.requires_behavior_review());
    assert!(engine.authorize_action(&action,Some("absent-login")).await.is_err());
    assert!(engine.geist(Some("absent-login"),serde_json::from_value(inspect.clone()).unwrap()).await.is_err());
    let observed=send(&engine,inspect).await.unwrap();
    let data=&observed["data"];
    assert_eq!(data["record"],uid);
    assert_eq!(data["schemas"][0]["uid"],id);
    assert_eq!(data["schemas"][0]["revision"],2);
    assert_eq!(data["values"][id]["fields"]["note"],"Verified");
    assert_eq!(data["values"][id]["revision"],1);
    assert_eq!(store::records::get_extension(pool,&uid,VALUES_NAMESPACE).await.unwrap().unwrap(),extension);
    let proof=json!({"kind":"authorized record extension reading",
        "readback":nucleus::json::sha256_hex(data).unwrap(),
        "refusal":"missing actor permission, Create, Save and Apply refused at the read address",
    });
    for key in ["engine/record-extensions","engine.record-extensions/inspect"] {
        out.insert(key.into(),proof.clone());
    }
}
pub(super) async fn commands(out:&mut Receipts) {
    use nucleus::command::Command;
    let (engine,_home)=host().await;
    signed_cell::authorize(&engine).await;
    for (kind,configuration) in [
        ("shell",Command::Shell{script:"printf '7'".into()}),
        ("process",Command::Process{program:"/usr/bin/printf".into(),arguments:vec!["7".into()]}),
    ] {
        let action=Action::SaveKarmaCommand{target:None,expected_revision:None,
            slug:format!("saved.{kind}"),head:format!("Private {kind}"),
            configuration:configuration.clone(),host:None,unlimited:false};
        let result=Box::pin(records::execute(&engine,action)).await;
        let uid=result["created"].as_str().unwrap();
        let saved=store::records::get_extension(&engine.store.pool,uid,"lince.command")
            .await.unwrap().unwrap();
        assert_eq!(saved["configuration"],json!(configuration));
        assert_eq!(saved["revision"],1);
        assert_eq!(saved["unlimited"],false);
        save(out,&format!("engine.command-configuration/{kind}"),&result,&saved);
        if kind=="shell" { save(out,"engine/save-karma-command",&result,&saved); }
    }
}
