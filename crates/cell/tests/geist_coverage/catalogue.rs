//! Native vocabulary, Castle package and Demeter evidence. The package
//! crosses two isolated stores. No published content or profile is loaded.
use super::*;
use management::Receipts;
use nucleus::vocabulary::Command;

async fn create(engine:&Engine,request:Command)->engine::actions::ActionOutcome {
    engine.act(Action::Vocabulary{request},None).await.unwrap()
}

async fn inspect(engine:&Engine,out:&mut Receipts,request:Command) {
    let args=json!({"request":request});
    let command=args["request"]["command"].as_str().unwrap().to_owned();
    let proof=review::run_action(engine,"vocabulary",Action::Vocabulary{request},args)
        .await.unwrap_or_else(|reason|panic!("{command}: {reason}"));
    assert_eq!(proof["kind"],"paired native reading");
    assert!(out.insert(format!("engine.vocabulary/{command}"),proof).is_none());
}

async fn meanings(engine:&Engine)->(String,String) {
    let organ=store::organs::local(&engine.store.pool).await.unwrap().unwrap().uid;
    let vocabulary=create(engine,Command::CreateVocabulary{name:"Private quantities".into(),organ})
        .await.created.unwrap();
    let concept=create(engine,Command::CreateConcept{vocabulary:vocabulary.clone(),name:"portion".into(),
        language:"en".into(),definition:"One private portion".into(),derived_from:None}).await.created.unwrap();
    (vocabulary,concept)
}

pub(super) async fn vocabulary(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let (_,concept)=meanings(&engine).await;
    for request in [
        Command::BindQuery{query:json!({"source":"record","where":[{"concept_in":"portion"}]}).to_string()},
        Command::InspectMeaning{concept:concept.clone(),offset:0},
        Command::InspectMeasurement{concept:concept.clone(),unit:None},
        Command::InspectFeature{feature:"assignment".into()},
        Command::PreviewFeature{feature:"assignment".into(),concept,enabled:true,write:true},
    ] {
        inspect(&engine,out,request).await;
    }
}

pub(super) async fn publication(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let (vocabulary,concept)=meanings(&engine).await;
    let expected_revision=store::linguas::get(&engine.store.pool,&vocabulary).await.unwrap().unwrap().revision;
    let published=create(&engine,Command::Publish{vocabulary:vocabulary.clone(),expected_revision}).await;
    let package=published.data.unwrap()["publication"].to_string();
    inspect(&engine,out,Command::InspectPublication{publication:published.created.unwrap()}).await;
    let (destination,_other_home)=host().await;
    inspect(&destination,out,Command::PreviewPackage{package:package.clone()}).await;
    let organ=store::organs::local(&destination.store.pool).await.unwrap().unwrap().uid;
    create(&destination,Command::AdoptPackage{package,organ}).await;
    create(&engine,Command::AddTerm{concept,name:"porção".into(),language:"pt".into(),
        preferred:true,personal:false}).await;
    let translations=create(&engine,Command::ExportTranslations{vocabulary}).await.data.unwrap();
    inspect(&destination,out,Command::PreviewTranslations{package:translations["translations"].to_string()}).await;
}

pub(super) async fn sand(out:&mut Receipts) {
    use nucleus::sand_package::{Command as Sand,Kind,License,Response};
    let (engine,_home)=host().await;
    let organ=store::organs::local(&engine.store.pool).await.unwrap().unwrap().uid;
    engine.set_organ_signer(engine::trust::Signer::generate(&organ,"private-package")).await.unwrap();
    let body=json!({"format":nucleus::component::composition::FORMAT,
        "castle":{"name":"Card","parts":[{"label":"Private"}]}}).to_string();
    let record=engine.act(Action::CreateCustomComponent{head:"Card".into(),body},None).await.unwrap().created.unwrap();
    let save=Sand::Save{record,kind:Kind::Castle,licenses:vec![License{name:"Fixture".into(),
        text:"Private test content".into()}],credits:vec!["Fixture author".into()]};
    let result=engine.act(Action::SandPackage{request:save},None).await.unwrap().data.unwrap();
    let Response::Saved{identity}=serde_json::from_value::<Response>(result).unwrap()
        else {panic!("Package identity missing")};
    let request=Sand::Inspect{organ:None,identity};
    let args=json!({"request":request});
    let proof=review::run_action(&engine,"sand-package",Action::SandPackage{request},args).await.unwrap();
    assert_eq!(proof["kind"],"paired native reading");
    out.insert("engine.sand-package/inspect".into(),proof);
}

fn save(out:&mut Receipts,name:&str,result:&Value) {
    out.insert(format!("engine.demeter/{name}"),json!({"kind":"approved Demeter operation",
        "digest":nucleus::json::sha256_hex(result).unwrap(),"refusal":"extra argument and repeated approval"}));
}

pub(super) async fn food(out:&mut Receipts) {
    use engine::demeter::{Command as Nutrition,OfferDraft};
    use nucleus::{demeter::{Profile,ReferenceGroup},optimization::decimal};
    let (engine,_home)=host().await;
    let organ=store::organs::local(&engine.store.pool).await.unwrap().unwrap().uid;
    engine.set_signer(engine::trust::Signer::generate(&organ,"local")).await.unwrap();
    let mut entries=Vec::new();
    for (name,namespace,fds) in [
        ("private-food","nutrition",json!({"basis_g":100,"nutrients":{"energy_kcal":100,"protein_g":10}})),
        ("private-reference","demeter.reference",json!({
            "nutrient":"protein_g","unit":"g","kind":"rda","scope":"total","source_url":"https://example.test",
            "cases":[{"sex":"male","age_min":19,"age_max":120}],"per_kg":"1"})),
    ] {
        let target=engine.act(Action::CreateRecord{slug:Some(name.into()),head:name.into(),
            kind:nucleus::RecordKind::Plain,body:String::new(),quantity:0.},None).await.unwrap().created.unwrap();
        engine.act(Action::SetExtension{target:target.clone(),namespace:namespace.into(),fds},None).await.unwrap();
        entries.push(target);
    }
    let profile=Profile{age:26,group:ReferenceGroup::Male,height_cm:decimal(170.).unwrap(),
        weight_kg:decimal(70.).unwrap(),activity_factor:decimal(1.2).unwrap(),energy_override_kcal:None};
    let reply=records::execute(&engine,Action::Demeter{request:Nutrition::Recommend{
        profile,references:vec![entries[1].clone()]}}).await;
    let bounds=&reply["data"]["requirements"]["bounds"][0];
    assert_eq!(bounds["nutrient"],"protein_g");
    assert_eq!(bounds["bounds"]["lower"],json!(decimal(70.).unwrap()));
    save(out,"recommend",&reply);
    let terms=engine.act(Action::Demeter{request:Nutrition::Vocabulary{currency:"brl".into()}},None)
        .await.unwrap().data.unwrap();
    let id=nucleus::new_uid("r");
    let draft=OfferDraft{id:id.clone(),food:entries[0].clone(),currency:terms["currency"].as_str().unwrap().into(),
        price_predicate:terms["price_predicate"].as_str().unwrap().into(),price:decimal(2.).unwrap(),
        package_g:decimal(100.).unwrap(),usable_yield:decimal(1.).unwrap(),vendor:"Fixture".into(),
        observed_on:"2026-10-25".into(),source_url:String::new(),available_on:"2026-10-25".into(),
        valid_until:None,max_packages:None};
    let reply=records::execute(&engine,Action::Demeter{request:Nutrition::SaveOffer{offer:draft}}).await;
    assert_eq!(reply["data"]["offer"],id);
    assert!(store::records::get(&engine.store.pool,&id).await.unwrap().is_some());
    save(out,"save_offer",&reply);
}
