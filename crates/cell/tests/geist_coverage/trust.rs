//! Subcommands behind Trust Analysis have their own permissions. Only
//! evidence for a concrete payload may satisfy its nested declaration.
use super::*;
use base64::{Engine as _,engine::general_purpose::STANDARD};
use nucleus::trust_analysis::claims::{
    commands::Command as Claim, recipes::{self,commands::Command as Recipe},
};
#[path="remote.rs"]
pub(crate) mod peers;

pub(crate) async fn delivery(out:&mut Receipts) {
    use nucleus::transfer::receipt_delivery::{Source,Request,Command};
    let (engine,_dir,person)=local().await;
    let recipient=fixture::person(&engine,"private.recipient").await;
    let record=fixture::plain(&engine,"private.source",1.).await;
    let thread=engine.act(Action::CreateThread{
        target:recipient.uid.clone(),head:"Private receipt".into()},None).await.unwrap().created.unwrap();
    // Review resolves every target at proposal time. A syntactically valid
    // UID without a corresponding Message is refused before the decision.
    let message=engine.act(Action::CreateMessage{
        thread:thread.clone(),body:"Private delivery proposal".into(),content:Vec::new(),
        author:None,state:nucleus::MessageState::Finished,parent:None,references:Vec::new(),
    },None).await.unwrap().created.unwrap();
    let source=Source::Document{record,expected_version:1};
    let request=Request{source:source.clone(),thread,recipients:vec![recipient.uid],
        expires_at:nucleus::execution::now().timestamp()+3600};
    let projection=nucleus::karma::canonical_hash("lince.coverage.proposed-delivery.v1",&request).unwrap();
    // All TransferReceipt calls require review at the Engine owner,
    // including these nested commands. Do not deliver to any recipient.
    for command in [
        Command::Inbox{before:None},
        Command::Options{source},
        Command::Preview{request:request.clone()},
        Command::Send{request,reviewed_at:nucleus::execution::now().timestamp(),
            expected_projection:projection.clone()},
        Command::Inspect{message:message.clone()},
        Command::Import{message:message.clone(),expected_projection:projection},
        Command::Cancel{message:message.clone()},
        Command::Retry{message},
    ] {
        let action=Action::TransferReceipt{
            person:Some(person.uid.clone()),request_id:nucleus::new_uid("r"),
            request:Receipt::Delivery{request:command},
        };
        let (name,parent,args)=fields(&action);
        assert_eq!(parent,"delivery");
        let member=args["request"]["request"]["kind"].as_str().unwrap().to_owned();
        let proof=Box::pin(review::run_action(&engine,&name,action,args)).await
            .unwrap_or_else(|reason|panic!("Receipt delivery {member}: {reason}"));
        assert_eq!(proof["applied"],false);
        assert_eq!(proof["decision"],"declined");
        assert!(out.insert(format!("engine.receipt-delivery/{member}"),proof).is_none());
    }
}

async fn local() -> (Arc<Engine>,tempfile::TempDir,Person) {
    let (engine,dir)=host().await;
    let organ=store::organs::ensure_local(&engine.store.pool,"http://private.test").await.unwrap();
    let cell=store::cells::local(&engine.store.pool).await.unwrap().unwrap();
    let root_path=dir.path().join("private-root");
    let root=Signer::load_or_create(&root_path,&organ.uid,engine::roster::ROOT_KEY_ID).unwrap();
    engine.set_root_key_path(root_path);
    engine.publish_root_key(&root).await.unwrap();
    let signer=Signer::generate(&organ.uid,&engine::roster::cell_key_id(&cell.uid));
    engine.set_organ_signer(signer.clone()).await.unwrap();
    let key=signer.public_key_b64();
    let node_id=STANDARD.decode(&key).unwrap().iter().map(|byte|format!("{byte:02x}")).collect();
    engine.publish_roster(&root,vec![engine::roster::CellEntry{
        cell_uid:cell.uid,node_id,label:"Isolated publisher".into(),
        operational_key:key,sealing_key:None,front_door:false,
        capabilities:engine::roster::full_capabilities(),
    }]).await.unwrap();
    let person=fixture::person(&engine,"private.writer").await;
    authorize(&engine,&person).await;
    (engine,dir,person)
}

fn retain(out:&mut Receipts,args:&Value,evidence:Value) {
    let request=&args["request"];
    let group=request["kind"].as_str().unwrap();
    let op=request["request"]["kind"].as_str().unwrap();
    let family=match group {
        "claims"|"serving"|"remote"|"custody"=>format!("engine.trust-{group}"),
        _=>panic!("Missing Trust Analysis subcommand {group}"),
    };
    let key=format!("{family}/{op}");
    if op=="recipes" {
        out.entry(key).or_insert_with(||evidence.clone());
        let nested=request["request"]["request"]["kind"].as_str().unwrap();
        assert!(out.insert(format!("engine.trust-recipes/{nested}"),evidence).is_none());
    } else {
        assert!(out.insert(key,evidence).is_none());
    }
}

async fn read(engine:&Engine,out:&mut Receipts,action:Action,kind:&str)->Value {
    assert!(action.observes_state());
    let (name,_,args)=fields(&action);
    let request=json!({"do":"read","call":{
        "owner":"engine","member":name,"version":1,"args":args}});
    let foreign=serde_json::from_value(request.clone()).unwrap();
    assert!(engine.geist(Some("absent-login"),foreign).await.is_err());
    let mut changed=request.clone();
    changed["call"]["args"]["request"]["request"]["kind"]=json!("undeclared");
    assert!(send(engine,changed).await.is_err());
    let result=send(engine,request).await.unwrap_or_else(|e|panic!("Read {kind}: {e}"));
    assert!(result["created"].is_null());
    let value=&result["data"]["trust"];
    assert_eq!(value["kind"],kind);
    retain(out,&args,json!({
        "kind":"private nested trust observation",
        "refusal":"unknown actor and substituted nested command",
        "digest":nucleus::json::sha256_hex(&(&args,&result)).unwrap(),
    }));
    value.clone()
}

async fn propose(engine:&Engine,out:&mut Receipts,action:&Action) {
    assert!(!action.observes_state() && action.requires_behavior_review());
    let (name,_,args)=fields(action);
    let receipt=Box::pin(review::run_action(engine,&name,action.clone(),args.clone())).await.unwrap();
    assert_eq!(receipt["decision"],"declined");
    retain(out,&args,receipt);
}

fn draft(person:&Person,inputs:&Query)->claims::commands::Draft {
    claims::commands::Draft{
        category:Default::default(),issuer:Identity::Person(person.uid.clone()),claim:None,
        title:"Isolated contribution".into(),
        descriptor:claims::Descriptor{
            subject:inputs.subject.clone(),role:inputs.role,
            measurement:receipt::Measurement{
                meaning:nucleus::vocabulary::reference::MeaningReference{
                    vocabulary_uid:nucleus::new_uid("g"),concept_uid:nucleus::new_uid("c"),
                    revision:1,definition_hash:"a".repeat(64),
                },unit:None,object_commitment:None,
            },
            level:nucleus::trust_analysis::query::EvidenceLevel::NeedLinkedReceiver,
            metric:claims::Metric::Quantity,counterparty_basis:inputs.counterparty_basis,
            from:None,until:None,
        },
        comparator:claims::Comparator::AtLeast,amount:"7".into(),as_of:None,
        lifetime_seconds:3600,expected_revision:0,withdrawn:false,
        audience:Audience::Public,key_id:person.signer.key_id.clone(),
        public_key:person.signer.public_key_b64(),
    }
}

pub(crate) async fn recipes(out:&mut Receipts) {
    let (engine,_dir,person)=local().await;
    let mut inputs=Query::for_subject(Identity::Person(person.uid.clone()));
    inputs.rely_on_all_visible=true;
    let mut claim=draft(&person,&inputs);
    claim.amount.clear();
    let action=|request|trust(&person,Trust::Claims{request:Claim::Recipes{request}});
    let draft=recipes::commands::Draft{
        claim,recipe:None,expected_revision:0,inputs,permit_seconds:86400,
        refresh_seconds:60,start_enabled:true,
    };
    let preview=read(&engine,out,action(Recipe::Preview{draft}),"recipe_review").await;
    let mut review:recipes::commands::Review=serde_json::from_value(preview["review"].clone()).unwrap();
    engine::trust_analysis::sign_recipe_permit(&mut review.recipe.permit,&person.signer).unwrap();
    let save=action(Recipe::Save{review,
        expected_review:serde_json::from_value(preview["hash"].clone()).unwrap()});
    propose(&engine,out,&save).await;
    // A separate, explicitly signed owner request seeds the read fixture.
    // Never reuse the decision ticket that was refused.
    let record=engine.act(save,Some(person.uid.clone())).await.unwrap().created.unwrap();
    let inspect=read(&engine,out,action(Recipe::Inspect{record:record.clone()}),"recipe_document").await;
    assert!(inspect.is_object());
    let list=read(&engine,out,action(Recipe::List{before:None}),"recipe_list").await;
    assert_eq!(list["entries"].as_array().unwrap().len(),1);
    propose(&engine,out,&action(Recipe::Recompute{record:record.clone()})).await;
    propose(&engine,out,&action(Recipe::Control{record,expected_revision:1,mode:recipes::Mode::Paused})).await;
}

pub(crate) async fn custody(out:&mut Receipts) {
    let (engine,_dir,person)=local().await;
    let action=|request|trust(&person,Trust::Custody{request});
    use custody::Command as C;
    let policy=read(&engine,out,action(C::InspectPolicy),"custody_policy").await;
    assert_eq!(policy["state"]["version"],0);
    let outbox=read(&engine,out,action(C::Outbox{before:None}),"custody_outbox").await;
    assert_eq!(outbox["rows"],json!([]));
    let inventory=read(&engine,out,action(C::Inventory{before:None}),"custody_inventory").await;
    assert_eq!(inventory["rows"],json!([]));
    propose(&engine,out,&action(C::Cleanup)).await;
    propose(&engine,out,&action(C::SetPolicy{
        policy:serde_json::from_value(policy["state"]["policy"].clone()).unwrap(),expected_version:0,
    })).await;
    let hash=nucleus::karma::canonical_hash("lince.custody.offer.v1",&person.uid).unwrap();
    propose(&engine,out,&action(C::CancelDelivery{record:nucleus::new_uid("r"),expected_offer:hash})).await;
}

async fn published(engine:&Engine,out:&mut Receipts,person:&Person)->(String,String) {
    let mut sources=Query::for_subject(Identity::Person(person.uid.clone()));
    sources.rely_on_all_visible=true;
    let action=|request|trust(person,Trust::Claims{request});
    let draft=draft(person,&sources);
    let preview=read(engine,out,action(Claim::Preview{draft}),"claim_review").await;
    let mut review:claims::commands::Review=serde_json::from_value(preview["review"].clone()).unwrap();
    engine::trust_analysis::sign_claim_document(&mut review.document,&person.signer).unwrap();
    let document=serde_json::to_string(&review.document).unwrap();
    let publish=action(Claim::Publish{review,
        expected_review:serde_json::from_value(preview["hash"].clone()).unwrap()});
    propose(engine,out,&publish).await;
    let record=engine.act(publish,Some(person.uid.clone())).await.unwrap().created.unwrap();
    (record,document)
}

pub(crate) async fn claims(out:&mut Receipts) {
    let (engine,_dir,person)=local().await;
    let (record,document)=published(&engine,out,&person).await;
    let subject=Identity::Person(person.uid.clone());
    let mut sources=Query::for_subject(subject.clone());
    sources.rely_on_all_visible=true;
    let action=|request|trust(&person,Trust::Claims{request});
    let list=read(&engine,out,action(Claim::List{subject,before:None,as_organ:false}),"claim_list").await;
    assert_eq!(list["entries"].as_array().unwrap().len(),1);
    let inspected=read(&engine,out,action(Claim::Inspect{record:record.clone(),as_organ:false}),"claim_document").await;
    let exported=read(&engine,out,action(Claim::Export{record:record.clone(),as_organ:false}),"claim_document").await;
    assert_eq!(inspected["record"],record);
    assert_eq!(exported["document"],inspected["document"]);
    let snapshot=read(&engine,out,action(Claim::InspectDocument{document:document.clone(),as_organ:false}),"claim_document").await;
    assert_eq!(snapshot["document"],inspected["document"]);
    let check=read(&engine,out,action(Claim::Check{record,sources:sources.clone(),as_organ:false}),"claim_check").await;
    let checked=read(&engine,out,action(Claim::CheckDocument{
        document:document.clone(),sources,as_organ:false}),"claim_check").await;
    assert!(check["support"].is_object());
    assert_eq!(check["support"]["state"],checked["support"]["state"]);
    propose(&engine,out,&action(Claim::Import{document,as_organ:false})).await;
}

pub(crate) async fn serving(out:&mut Receipts) {
    let (engine,_dir,person)=local().await;
    let (record,_)=published(&engine,&mut Receipts::new(),&person).await;
    let action=|request|trust(&person,Trust::Serving{request});
    let request=serving::Request{
        source:serving::Source{record,kind:serving::SourceKind::Claim},
        scope:serving::Scope::Fixed,as_organ:false,
        audience:nucleus::trust_analysis::Filter{
            include:vec![nucleus::trust_analysis::Condition::default()],exclude:vec![],
        },lifetime_seconds:3600,
    };
    let preview=read(&engine,out,action(serving::Command::Preview{request}),"serving_preview").await;
    let publish=action(serving::Command::Publish{
        review:Box::new(serde_json::from_value(preview["review"].clone()).unwrap()),
        expected_review:serde_json::from_value(preview["hash"].clone()).unwrap(),
    });
    propose(&engine,out,&publish).await;
    let record=engine.act(publish,Some(person.uid.clone())).await.unwrap().created.unwrap();
    let list=read(&engine,out,action(serving::Command::List{before:None}),"serving_list").await;
    assert_eq!(list["entries"].as_array().unwrap().len(),1);
    let inspect=read(&engine,out,action(serving::Command::Inspect{record:record.clone()}),"serving_inspection").await;
    assert_eq!(inspect["record"],record);
    assert_eq!(inspect["current"],true);
}
