//! Two generated identities in a private Cell. A successful preview must
//! name the occurrence that was signed and leave the stock untouched.
use super::*;
use engine::actions::{TransferOccurrenceClaimRole,TransferReservePoint};
use management::Receipts;
use nucleus::transfer::AgreementType;
use protein::Predicate;
#[path = "../../../engine/tests/support/mod.rs"]
pub(super) mod fixture;

fn read(member:&str,predicates:Vec<Predicate>)->Value {
    json!({"do":"read","call":{"owner":"protein","version":1,"member":member,
        "args":{"where":predicates}}})
}

fn save(out:&mut Receipts,key:&str,readback:&Value,refusal:&str) {
    assert!(out.insert(key.into(),json!({"kind":"signed transfer projection","refusal":refusal,
        "digest":nucleus::json::sha256_hex(readback).unwrap()})).is_none());
}

async fn filter(engine:&Engine,out:&mut Receipts,uid:&str,yes:Predicate,no:Predicate) {
    let predicate=json!(yes);
    let key=predicate.as_object().unwrap().keys().next().unwrap();
    let mut page=read("transfer",vec![yes]);
    page["call"]["args"]["limit"]=json!(1);
    let rows=send(engine,page).await.unwrap();
    assert_eq!(rows.as_array().unwrap().len(),2,"{key} needs viewer context and the matching Transfer");
    assert_eq!(rows[0]["kind"],"transfer_context");
    assert_eq!(rows[1]["kind"],"transfer");
    assert_eq!(rows[1]["uid"],uid,"{key}");
    let excluded=send(engine,read("transfer",vec![no])).await.unwrap();
    assert_eq!(excluded.as_array().unwrap().len(),1,"{key} should exclude the Transfer");
    assert_eq!(excluded[0]["kind"],"transfer_context");
    let mut malformed=read("transfer",vec![]);
    malformed["call"]["args"]["where"]=json!([{(key):false}]);
    assert!(send(engine,malformed).await.is_err());
    save(out,&format!("predicates/{key}"),&rows,"opposite bound excludes the transfer and invalid operand is refused");
}

async fn seed(engine:&Engine,terms:bool)->(fixture::TransferFixture,fixture::Person,fixture::Person,String,String) {
    store::organs::ensure_local(&engine.store.pool,"http://transfer.test").await.unwrap();
    let item=fixture::plain(engine,"private-stock",10.).await;
    let giver=fixture::person(engine,"private-sender").await;
    let receiver=fixture::person(engine,"private-recipient").await;
    let unit=store::concepts::ensure(&engine.store.pool,"private-unit").await.unwrap();
    let mut promises=vec![fixture::promise("give",&item,&giver,-5.),fixture::promise("receive",&item,&receiver,5.)];
    if terms {
        for promise in &mut promises {
            promise.unit=Some(unit.clone());
            promise.window_end=Some("2099-01-01T00:00:00Z".into());
        }
    }
    let draft=fixture::create_transfer(engine,&giver,std::slice::from_ref(&receiver),promises,
        fixture::DraftOptions{slug:"private-transfer",agreement:AgreementType::Full,
            reserve_default:TransferReservePoint::Active,require_confirmation:true}).await;
    (draft,giver,receiver,item,unit)
}

pub(super) async fn terms(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let (draft,_,_,_,unit)=seed(&engine,true).await;
    let before="2098-01-01T00:00:00Z".to_string();
    let after="2100-01-01T00:00:00Z".to_string();
    for (yes,no) in [
        (Predicate::UnitEq(unit),Predicate::UnitEq("absent".into())),
        (Predicate::WindowEndBefore(after.clone()),Predicate::WindowEndBefore(before.clone())),
        (Predicate::WindowEndAfter(before),Predicate::WindowEndAfter(after)),
    ] {
        filter(&engine,out,&draft.transfer,yes,no).await;
    }
}

pub(super) async fn predicates(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let (draft,sender,_,item,_)=seed(&engine,false).await;
    let revision=draft.revision;
    assert!(revision>0);
    for (yes,no) in [
        (Predicate::RevisionEq(revision),Predicate::RevisionEq(revision+1)),
        (Predicate::RevisionLt(revision+1),Predicate::RevisionLt(revision)),
        (Predicate::RevisionLte(revision),Predicate::RevisionLte(revision-1)),
        (Predicate::RevisionGt(revision-1),Predicate::RevisionGt(revision)),
        (Predicate::RevisionGte(revision),Predicate::RevisionGte(revision+1)),
        (Predicate::PersonEq(sender.uid.clone()),Predicate::PersonEq("absent".into())),
        (Predicate::RecordEq(item),Predicate::RecordEq(sender.uid.clone())),
        (Predicate::StatusIn(vec!["proposed".into()]),Predicate::StatusIn(vec!["agreed".into()])),
        (Predicate::ViewerRoleIn(vec!["local".into()]),Predicate::ViewerRoleIn(vec!["observer".into()])),
        (Predicate::InvitationStateIn(vec!["accepted".into()]),Predicate::InvitationStateIn(vec!["pending".into()])),
    ] {
        filter(&engine,out,&draft.transfer,yes,no).await;
    }
}

pub(super) async fn previews(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let (draft,sender,receiver,item,_)=seed(&engine,false).await;
    fixture::agree(&engine,&draft,&sender,"send").await;
    fixture::agree(&engine,&draft,&receiver,"receive").await;
    let occurrence=fixture::activate(&engine,&draft,&sender,"give","send-start").await;
    let before=store::records::quantity(&engine.store.pool,&item).await.unwrap().unwrap();
    let command=read("transfer_settlement_preview",vec![Predicate::UidEq(occurrence.clone()),
        Predicate::QuantityEq(nucleus::DecimalValue::from_integer(1))]);
    fixture::claim(&engine,&occurrence,&sender,TransferOccurrenceClaimRole::Delivery,"send-delivery").await;
    assert_eq!(send(&engine,command.clone()).await.unwrap(),json!([]),"one claim cannot settle");
    fixture::claim(&engine,&occurrence,&receiver,TransferOccurrenceClaimRole::Receipt,"receive-claim").await;
    engine.set_signer(sender.signer.clone()).await.unwrap();
    let settled=send(&engine,command.clone()).await.unwrap();
    assert_eq!(settled[0]["occurrence"],occurrence);
    assert_eq!(settled[0]["person"],sender.uid);
    assert_eq!(settled[0]["status"],"ready");
    let mut invalid=command.clone();
    invalid["call"]["args"]["limit"]=json!(1);
    assert!(send(&engine,invalid).await.is_err());
    engine.set_signer(receiver.signer.clone()).await.unwrap();
    assert_eq!(send(&engine,command).await.unwrap(),json!([]));
    engine.set_signer(sender.signer.clone()).await.unwrap();
    save(out,"protein/transfer_settlement_preview",&settled,"pagination refused and unrelated signer cannot see settlement");
    let bulk=|ids|read("transfer_bulk_completion_preview",vec![Predicate::UidEq(draft.transfer.clone()),
        Predicate::OccurrenceIn(ids)]);
    let selected=send(&engine,bulk(vec![occurrence])).await.unwrap();
    assert_eq!(selected[0]["root"],draft.transfer);
    assert_eq!(selected[0]["item_count"],1);
    assert!(send(&engine,bulk(Vec::new())).await.is_err());
    assert_eq!(store::records::quantity(&engine.store.pool,&item).await.unwrap().unwrap(),before);
    for key in ["protein/transfer_bulk_completion_preview","predicates/occurrence_in"] {
        save(out,key,&selected,"empty occurrence selection");
    }
    let inspect=|transfer:&str|json!({"do":"read","call":{"owner":"engine","member":"inspect-transfer-karma",
        "version":1,"args":{"transfer":transfer,"person":sender.uid}}});
    let state=send(&engine,inspect(&draft.transfer)).await.unwrap();
    assert_eq!(state["data"]["transfer"],draft.transfer);
    assert!(send(&engine,inspect("absent")).await.is_err());
    save(out,"engine/inspect-transfer-karma",&state,"absent transfer");
    filter(&engine,out,&draft.transfer,Predicate::StateIn(vec!["active".into()]),Predicate::StateIn(vec!["kept".into()])).await;
}
