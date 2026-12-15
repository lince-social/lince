//! Account and role edits touch generated records in an in-memory Cell.
//! No usable credential or account data is written into a reviewed draft.
use super::*;
use management::Receipts;

async fn change(engine:&Engine,out:&mut Receipts,command:Action) {
    let name=json!(command)["action"].as_str().unwrap().to_string();
    if name!="grant-visibility" {
        let denied=engine::operation_origin::fiote("guest","thread",engine.act(command.clone(),None)).await;
        assert!(denied.is_err(),"A Fiote origin may not change {name}");
    }
    let effect=records::execute(engine,command).await;
    let proof=json!({"kind":"private operator approval","digest":nucleus::json::sha256_hex(&effect).unwrap(),
        "refusal":"extra action field and replayed approval"});
    assert!(out.insert(format!("engine/{name}"),proof).is_none());
}

pub(super) async fn permissions(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let pool=&engine.store.pool;
    let role="private-reader";
    store::auth::ensure_role(pool,role).await.unwrap();
    store::auth::ensure_permission(pool,"record","read").await.unwrap();
    let current=||store::auth::role_permission_keys(pool,role);
    assert!(current().await.unwrap().is_empty());
    change(&engine,out,Action::GrantPermission{role:role.into(),permission:"record:read".into()}).await;
    assert_eq!(current().await.unwrap(),["record:read"]);
    change(&engine,out,Action::RevokePermission{role:role.into(),permission:"record:read".into()}).await;
    assert!(current().await.unwrap().is_empty());
}

pub(super) async fn people(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let pool=&engine.store.pool;
    let first=store::auth::ensure_role(pool,"temporary").await.unwrap();
    let second=store::auth::ensure_role(pool,"archive").await.unwrap();
    let uid=store::auth::create_person_login(pool,"Guest","guest","not-a-login",first).await.unwrap();
    let user=||store::auth::user_by_uid(pool,&uid);
    assert_eq!(user().await.unwrap().unwrap().role_id,first);
    change(&engine,out,Action::AssignRole{user:uid.clone(),role:"archive".into()}).await;
    assert_eq!(user().await.unwrap().unwrap().role_id,second);
    change(&engine,out,Action::UpdateUser{user:uid.clone(),username:"visitor".into(),
        name:"Private visitor".into(),password:String::new()}).await;
    let updated=user().await.unwrap().unwrap();
    assert_eq!(updated.username,"visitor");
    assert_eq!(updated.name,"Private visitor");
    change(&engine,out,Action::DeleteUser{user:uid.clone()}).await;
    assert!(!store::auth::has_credential(pool,&uid).await.unwrap());
    assert!(user().await.unwrap().is_none());
}

pub(super) async fn visibility(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let pool=&engine.store.pool;
    let organ=store::organs::local(pool).await.unwrap().unwrap().uid;
    engine.set_signer(engine::trust::Signer::generate(&organ,"private")).await.unwrap();
    let record=transfers::fixture::plain(&engine,"unpublished",1.).await;
    let public=async || store::visibility::rules_for_target(pool,&record).await.unwrap()
        .iter().filter(|row|row.subject_kind=="public" && row.subject_uid.is_none()).count();
    assert_eq!(public().await,0);
    change(&engine,out,Action::GrantVisibility{target:record.clone(),subject_kind:"public".into(),
        subject:None}).await;
    assert_eq!(public().await,1);
}
