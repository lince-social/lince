//! Assertions use independent ledger entries, assigned local ownership and
//! explicit manual dates. A predicate must include and exclude real rows.
use super::*;
use engine::record_change::{Mutation,Request as Edit,WorkField};
use management::Receipts;
use protein::Predicate;

fn query(source:&str,filters:Vec<Predicate>)->Value {
    json!({"do":"read","call":{"owner":"protein","version":1,"member":source,
        "args":{"where":filters,"limit":1}}})
}

fn proof(out:&mut Receipts,key:&str,rows:&Value,reason:&str) {
    assert!(out.insert(key.into(),json!({"kind":"private projection",
        "digest":nucleus::json::sha256_hex(rows).unwrap(),"refusal":reason})).is_none());
}

async fn record(engine:&Engine,name:&str)->String {
    engine.act(Action::CreateRecord{slug:Some(name.into()),kind:nucleus::RecordKind::Plain,
        head:name.into(),body:String::new(),quantity:0.},None).await.unwrap().created.unwrap()
}

async fn filter(engine:&Engine,out:&mut Receipts,source:&str,uid:&str,yes:Predicate,no:Predicate) {
    let target=||if source=="record"{Predicate::UidEq(uid.into())}else{Predicate::RecordEq(uid.into())};
    let property=json!(yes);
    let key=property.as_object().unwrap().keys().next().unwrap();
    let rows=send(engine,query(source,vec![target(),yes])).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(),1,"Missing {key} observation");
    assert_eq!(rows[0][if source=="record"{"uid"}else{"record"}],uid,"{key}");
    assert_eq!(send(engine,query(source,vec![target(),no])).await.unwrap(),json!([]),"{key}");
    let mut wrong=query(source,vec![]);
    wrong["call"]["args"]["where"]=json!([{(key):false}]);
    assert!(send(engine,wrong).await.is_err());
    proof(out,&format!("predicates/{key}"),&rows,"nonmatching operand excludes the record and invalid operand is refused");
}

pub(super) async fn places(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let organ=store::organs::ensure_local(&engine.store.pool,"http://private.test").await.unwrap().uid;
    let here=record(&engine,"anchor").await;
    let id=record(&engine,"nearby").await;
    for (item,lat) in [(&here,0.),(&id,0.0009)] {
        engine.act(Action::SetPlace{target:item.clone(),lat,lon:0.,address:None},None).await.unwrap();
    }
    for (yes,no) in [
        (Predicate::Near{of:here.clone(),meters:120.},Predicate::Near{of:here,meters:50.}),
        (Predicate::OrganEq(organ.clone()),Predicate::OrganEq("absent".into())),
        (Predicate::OrganIn(vec![organ]),Predicate::OrganIn(vec!["absent".into()])),
        (Predicate::FileOriginEq("personal".into()),Predicate::FileOriginEq("different".into())),
    ] {
        filter(&engine,out,"record",&id,yes,no).await;
    }
}

pub(super) async fn ledger(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let pool=&engine.store.pool;
    store::organs::ensure_local(pool,"http://private.test").await.unwrap();
    let record=store::records::create(pool,store::records::NewRecord{
        slug:Some("measurement"),kind:nucleus::RecordKind::Plain,head:"Measurement",body:"",
        quantity:store::exact::zero(),
    }).await.unwrap().uid;
    let label=store::concepts::ensure(pool,"private-change").await.unwrap();
    let time="2026-03-06T12:00:00Z";
    engine.act(Action::CaptureEntry{target:record.clone(),amount:"2.25".into(),concept:Some("private-change".into()),
        note:None,at:Some(time.into()),request_id:None},None).await.unwrap();
    let fact=store::facts::ledger_since(pool,None,100,false).await.unwrap().into_iter()
        .find(|row|row.record_uid==record && row.delta.to_f64()==2.25).unwrap();
    let cause=fact.cause.kind.as_str().to_owned();
    let before="2026-03-06T11:00:00Z".to_owned();
    let after="2026-03-06T13:00:00Z".to_owned();
    for (yes,no) in [
        (Predicate::AtSince(before.clone()),Predicate::AtSince(after.clone())),
        (Predicate::AtBefore(after.clone()),Predicate::AtBefore(before.clone())),
        (Predicate::ClassifiedIn("private-change".into()),Predicate::ClassifiedIn("absent".into())),
        (Predicate::CauseKindEq(cause.clone()),Predicate::CauseKindEq("absent".into())),
    ] {
        filter(&engine,out,"fact",&record,yes,no).await;
    }
    for (key,expected) in [("cause_kind",cause.as_str()),("classification",label.as_str()),
            ("day","2026-03-06"),("month","2026-03")] {
        let mut request=query("fact",vec![Predicate::RecordEq(record.clone()),
            Predicate::AtSince(before.clone()),Predicate::AtBefore(after.clone())]);
        request["call"]["args"]["aggregate"]=json!({"by":key,"op":"sum"});
        let rows=send(&engine,request.clone()).await.unwrap();
        assert_eq!(rows[0]["group"],expected);
        assert_eq!(rows[0]["count"],1);
        assert_eq!(rows[0]["net"],"2.25");
        request["call"]["args"]["aggregate"]["by"]=json!("invalid");
        assert!(send(&engine,request).await.is_err());
        proof(out,&format!("grouping/{key}"),&rows,"unknown grouping");
    }
}

pub(super) async fn calendar(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let organ=store::organs::ensure_local(&engine.store.pool,"http://private.test").await.unwrap().uid;
    engine.set_signer(engine::trust::Signer::generate(&organ,"local")).await.unwrap();
    let uid=record(&engine,"manual").await;
    let now=nucleus::execution::now();
    let due=now.format("%Y-%m-%d").to_string();
    engine.act(Action::ChangeRecord{request:Edit{id:nucleus::new_uid("change"),record_uid:uid.clone(),
        mutation:Mutation::Work{field:WorkField::Due,value:json!(due)}}},None).await.unwrap();
    let rolling=nucleus::projection::RollingWindow{past_days:1,future_days:2,timezone:"UTC".into()};
    let fixed=rolling.resolve(now.timestamp_millis()).unwrap();
    for (key,window) in [("rolling_window",Predicate::RollingWindow(rolling)),
                         ("projection_window",Predicate::ProjectionWindow(fixed))] {
        let rows=send(&engine,query("calendar",vec![window.clone()])).await.unwrap();
        assert_eq!(rows.as_array().unwrap().len(),2,"Missing manual entry or forecast status for {key}");
        assert_eq!(rows[0]["uid"],uid);
        assert_eq!(rows[0]["due_date"],due);
        assert_eq!(rows[1]["kind"],"projection-status");
        assert!(send(&engine,query("calendar",vec![window.clone(),window])).await.is_err());
        proof(out,&format!("predicates/{key}"),&rows,"a second projection window was refused");
    }
}
