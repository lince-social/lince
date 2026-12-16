//! Synthetic profiles and signing keys, local memory stores and an offline
//! trust query. Record exactly which subcommand was read or declined.
use super::*;
use engine::trust::Signer;
use management::Receipts;
use nucleus::{
    identity::{Command as Key, PersonKey},
    transfer::{matching, outcome::NeedSelection, receipt::{self, Command as Receipt}},
    trust_analysis::{
        Identity, claims, commands::{Command as Trust, ContactDraft}, contacts::Audience,
        custody, paths, query::Query, remote, serving,
    },
};
use transfers::fixture::{self, Person};
#[path = "trust.rs"]
pub(super) mod nested;

fn trust(person:&Person, request:Trust)->Action {
    Action::TrustAnalysis {person:Some(person.uid.clone()),request_id:nucleus::new_uid("r"),request}
}

fn identity(request:Key)->Action {
    Action::Identity {request}
}

fn fields(action:&Action)->(String,String,Value) {
    let mut args=json!(action);
    let member=args["request"]["kind"].as_str().unwrap().to_owned();
    let name=args.as_object_mut().unwrap().remove("action").unwrap();
    (name.as_str().unwrap().to_owned(),member,args)
}

fn record(out:&mut Receipts,name:&str,member:&str,receipt:Value) {
    out.entry(format!("engine/{name}")).or_insert_with(||receipt.clone());
    assert!(out.insert(format!("engine.{name}/{member}"),receipt).is_none());
}

async fn observe(engine:&Engine,out:&mut Receipts,action:Action,kind:&str)->Value {
    assert!(action.observes_state());
    let (name,member,args)=fields(&action);
    let key=match name.as_str() {
        "trust-analysis"=>"trust",
        "identity"=>"identity",
        _=>unreachable!(),
    };
    let mut call=json!({"owner":"engine","version":1,"member":name,"subject":"","part":[],"args":args});
    let request=json!({"do":"read","call":call});
    assert!(engine.geist(Some("absent-login"),serde_json::from_value(request.clone()).unwrap()).await.is_err());
    let observed=send(engine,request).await.unwrap_or_else(|e|panic!("{name}/{member} {e}"));
    assert!(observed["created"].is_null());
    let value=&observed["data"][key];
    assert_eq!(value["kind"],kind,"{name}/{member}");
    call["args"]["action"]=json!("set-quantity");
    assert!(send(engine,json!({"do":"read","call":call})).await.is_err());
    record(out,&name,&member,json!({"kind":"private native observation",
        "refusal":"unregistered actor and write substituted at a read address",
        "digest":nucleus::json::sha256_hex(&observed).unwrap()}));
    value.clone()
}

async fn decline(engine:&Engine,out:&mut Receipts,action:Action) {
    assert!(!action.observes_state() && action.requires_behavior_review());
    let (name,member,args)=fields(&action);
    let call=json!({"owner":"engine","version":1,"member":name,"subject":"","part":[],"args":args});
    let refusal=send(engine,json!({"do":"read","call":call})).await.unwrap_err();
    assert!(refusal.contains("A write cannot supply an observation"),"{name}/{member} {refusal}");
    let receipt=review::run_action(engine,&name,action,args).await
        .unwrap_or_else(|e|panic!("{name}/{member} {e}"));
    assert_eq!(receipt["decision"],"declined");
    record(out,&name,&member,receipt);
}

async fn authorize(engine:&Engine,person:&Person) {
    let pool=&engine.store.pool;
    let role=store::auth::ensure_role(pool,"Private profile reviewer").await.unwrap();
    for (resource,operation) in [
        ("record","read"),("record","create"),("record","update"),("record","delete"),
        ("organ","update"),("transfer","read"),("transfer","update"),("fact","read"),
    ] {
        let permission=store::auth::ensure_permission(pool,resource,operation).await.unwrap();
        store::auth::grant(pool,role,permission).await.unwrap();
    }
    store::auth::create_credential(pool,&person.uid,&person.uid,"fixture",role).await.unwrap();
    engine.set_signer(person.signer.clone()).await.unwrap();
}

async fn person_keys(engine:&Engine,out:&mut Receipts,peer:&Person) {
    let subject=peer.uid.clone();
    let current=observe(engine,out,identity(Key::PersonKeys{subject:subject.clone()}),"person_keys").await;
    assert_eq!(current["subject"],subject);
    let key=PersonKey{subject,key_id:peer.signer.key_id.clone(),public_key:peer.signer.public_key_b64()};
    let preview=observe(engine,out,identity(Key::PreviewPersonKey{key:key.clone()}),"person_key_preview").await;
    assert_eq!(preview["key"],json!(key));
    decline(engine,out,identity(Key::AcceptPersonKey{
        key,expected_profile_revision:preview["profile_revision"].as_i64().unwrap(),
        expected_review:serde_json::from_value(preview["review_hash"].clone()).unwrap(),
    })).await;
}

async fn roots(engine:&Engine,out:&mut Receipts,local:&str) {
    let (source,home)=host().await;
    let subject=store::organs::ensure_local(&source.store.pool,"http://private.test").await.unwrap().uid;
    let root=Signer::generate(&subject,engine::roster::ROOT_KEY_ID);
    source.publish_root_key(&root).await.unwrap();
    let path=home.path().join("fixture-key");
    std::fs::write(&path,root.secret_bytes()).unwrap();
    source.set_root_key_path(path);
    let export=observe(&source,out,identity(Key::ExportOrganRoot{subject:subject.clone()}),"organ_root_proof").await;
    assert_eq!(export["proof"]["public_key"],root.public_key_b64());
    // A different, previously recognized key on the reviewing Cell is
    // required before it can compare the exported replacement.
    let mut tx=store::write_tx(&engine.store.pool).await.unwrap();
    store::records::create_with_uid_on(&mut tx,&subject,store::records::NewRecord{
        slug:None,kind:nucleus::RecordKind::Organ,head:"Private peer",body:"",
        quantity:store::exact::zero(),
    },local,None).await.unwrap();
    tx.commit().await.unwrap();
    let old=Signer::generate(&subject,engine::roster::ROOT_KEY_ID);
    engine::trust::adopt_key(&engine.store,&subject,engine::roster::ROOT_KEY_ID,&old.public_key_b64()).await.unwrap();
    let current=observe(engine,out,identity(Key::OrganRoots{subject:subject.clone()}),"organ_roots").await;
    assert_eq!(current["subject"],subject);
    let document=export["document"].as_str().unwrap().to_owned();
    let preview=observe(engine,out,identity(Key::PreviewOrganRoot{subject,document}),"organ_root_preview").await;
    assert_eq!(preview["review"]["proof"],export["proof"]);
    assert_ne!(preview["new_fingerprint"],preview["previous_fingerprint"]);
    decline(engine,out,identity(Key::AcceptOrganRoot{
        request_id:nucleus::new_uid("r"),
        review:serde_json::from_value(preview["review"].clone()).unwrap(),
        expected_review:serde_json::from_value(preview["review_hash"].clone()).unwrap(),
    })).await;
}

async fn contacts(engine:&Engine,out:&mut Receipts,reader:&Person,peer:&Person) {
    let draft=ContactDraft{
        issuer:Identity::Person(reader.uid.clone()),contact:Identity::Person(peer.uid.clone()),
        audience:Audience::Public,lifetime_seconds:3600,expected_revision:0,withdrawn:false,
        key_id:String::new(),public_key:String::new(),
    };
    let preview=observe(engine,out,trust(reader,Trust::PreviewContact{draft}),"contact_review").await;
    let mut publish=trust(reader,Trust::PublishContact{
        review:serde_json::from_value(preview["review"].clone()).unwrap(),
        expected_review:serde_json::from_value(preview["hash"].clone()).unwrap(),
    });
    engine::trust_analysis::prepare_contact_action(&mut publish,&reader.signer).unwrap();
    decline(engine,out,publish.clone()).await;
    // Seed a separate native local record for the reads. No declined
    // ticket is resumed, and neither the document nor the key is transmitted.
    let record=engine.act(publish,Some(reader.uid.clone())).await.unwrap().created.unwrap();
    let inspected=observe(engine,out,trust(reader,Trust::InspectContact{
        record:record.clone(),as_organ:false,
    }),"contact_document").await;
    assert_eq!(inspected["record"],record);
    let exported=observe(engine,out,trust(reader,Trust::ExportContact{record,as_organ:false}),
        "contact_document").await;
    let document:Value=serde_json::from_str(exported["export"].as_str().unwrap()).unwrap();
    assert_eq!(document,inspected["document"]);
    let list=observe(engine,out,trust(reader,Trust::ListContacts{before:None,as_organ:false}),
        "contact_list").await;
    assert_eq!(list["entries"].as_array().unwrap().len(),1);
    let policy=paths::Policy::for_anchor(Identity::Person(reader.uid.clone()));
    let paths=observe(engine,out,trust(reader,Trust::ContactPaths{policy,as_organ:false}),
        "contact_paths").await;
    assert!(paths["result"].is_object());
}

async fn queries(engine:&Engine,out:&mut Receipts,reader:&Person,peer:&Person) {
    let query=Query::for_subject(Identity::Person(peer.uid.clone()));
    let save=trust(reader,Trust::SaveQuery{name:"Private query".into(),query:query.clone()});
    decline(engine,out,save.clone()).await;
    let record=engine.act(save,Some(reader.uid.clone())).await.unwrap().created.unwrap();
    let loaded=observe(engine,out,trust(reader,Trust::LoadQuery{record}),"saved_query").await;
    assert_eq!(loaded["query"],json!(query));
    let list=observe(engine,out,trust(reader,Trust::ListQueries{before:None}),"query_list").await;
    assert_eq!(list["entries"].as_array().unwrap().len(),1);
    let analysis=observe(engine,out,trust(reader,Trust::AnalyzeQuery{query:query.clone(),as_organ:false}),
        "query_analysis").await;
    assert_eq!(analysis["query"],json!(query));
    assert!(analysis["analysis"].is_object());
}

async fn access(engine:&Engine,out:&mut Receipts,reader:&Person,peer:&Person) {
    let query=Query::for_subject(Identity::Person(peer.uid.clone()));
    let draft=remote::Draft{
        query,as_organ:false,linked_claims:vec![],include_contacts:true,
        receipt_sources:vec![],contact_subjects:vec![],
    };
    assert!(!draft.questions().unwrap().is_empty());
    // A preview reserves a review slot. It must be refused as a read
    // even though a reader is allowed to ask for a review.
    let preview=trust(reader,Trust::Remote{request:remote::Command::Preview{draft}});
    assert_eq!(preview.behavior_permission(),Some("record:read"));
    decline(engine,out,preview).await;
    let served=observe(engine,out,trust(reader,Trust::Serving{
        request:serving::Command::List{before:None},
    }),"serving_list").await;
    assert_eq!(served["entries"],json!([]));
    let state=observe(engine,out,trust(reader,Trust::Custody{
        request:custody::Command::InspectPolicy,
    }),"custody_policy").await;
    assert_eq!(state["state"]["version"],0);
    let claims=observe(engine,out,trust(reader,Trust::Claims{
        request:claims::commands::Command::List{
            subject:Identity::Person(peer.uid.clone()),before:None,as_organ:false,
        },
    }),"claim_list").await;
    assert_eq!(claims["entries"],json!([]));
}

async fn suppliers(engine:&Engine,out:&mut Receipts,reader:&Person,peer:&Person) {
    let pool=&engine.store.pool;
    let need=engine.act(Action::CreateRecord{
        slug:Some("reader.need".into()),kind:nucleus::RecordKind::Plain,
        head:"Private meal request".into(),body:String::new(),quantity:-10.,
    },Some(reader.uid.clone())).await.unwrap().created.unwrap();
    let vocabulary=store::linguas::create(pool,"Meals",None,"private").await.unwrap();
    let meal=store::concepts::create_in(pool,&vocabulary,"meal",&[]).await.unwrap();
    let portion=store::concepts::create_in(pool,&vocabulary,"portion",&[]).await.unwrap();
    let assertion=store::assertions::assert(pool,store::assertions::NewAssertion{
        subject_uid:&need,predicate_uid:&meal,object_uid:None,
        role:store::assertions::AssertionRole::Ordinary,
        quantity:Some(store::exact::integer(10)),unit_uid:Some(&portion),asserted_by:Some(&reader.uid),
    }).await.unwrap();
    let revision=store::record_revisions::get_on(&mut *pool.acquire().await.unwrap(),&need).await.unwrap().revision;
    let selection=NeedSelection{
        need:need.clone(),expected_need_revision:revision,assertion,
        vocabulary:vocabulary.clone(),unit_vocabulary:Some(vocabulary),
    };
    let request=matching::Request{
        need:selection,offers:vec![],sources:Query::for_subject(Identity::Person(peer.uid.clone())),
        minimum_experience:"0".into(),from:None,until:None,within_metres:None,
    };
    let rows=observe(engine,out,trust(reader,Trust::MatchSuppliers{request}),"supplier_candidates").await;
    assert_eq!(rows["need"]["need"],need);
    assert_eq!(rows["candidates"],json!([]));
}

async fn receipts(engine:&Engine,out:&mut Receipts,person:&Person,organ:&str) {
    let transfer=|request|Action::TransferReceipt{
        person:Some(person.uid.clone()),request_id:nucleus::new_uid("r"),request,
    };
    let record=fixture::plain(engine,"private.receipt",1.).await;
    let scope=nucleus::karma::canonical_hash("lince.fixture.receipt.v1",&record).unwrap();
    let now=nucleus::execution::now().timestamp();
    let mut approval=receipt::PersonApproval{
        scope:scope.clone(),role:receipt::ApprovalRole::Giver,person:person.uid.clone(),
        issued_at:now,key_id:person.signer.key_id.clone(),signature:String::new(),
    };
    approval.signature=person.signer.sign_bytes(&approval.signing_bytes().unwrap());
    decline(engine,out,transfer(Receipt::ApprovePerson{
        record:record.clone(),expected_version:1,approval,private_transfer:None,
    })).await;
    decline(engine,out,transfer(Receipt::History{
        origin:organ.into(),occurrence:scope.clone(),before:None,
    })).await;
    decline(engine,out,transfer(Receipt::PublishEvent{
        request:receipt::EventRequest{
            record:record.clone(),expected_version:1,authority_record:record.clone(),
            source:receipt::EventSource::Snapshot{record},
        },reviewed_at:now,expected_projection:scope,
    })).await;
}

pub(super) async fn exercise(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let local=store::organs::ensure_local(&engine.store.pool,"http://review.test").await.unwrap().uid;
    let reader=fixture::person(&engine,"private.reader").await;
    let peer=fixture::person(&engine,"private.peer").await;
    authorize(&engine,&reader).await;
    let mut failures=Vec::new();
    isolate(&mut failures,"person keys",person_keys(&engine,out,&peer)).await;
    isolate(&mut failures,"organ roots",roots(&engine,out,&local)).await;
    isolate(&mut failures,"contacts",contacts(&engine,out,&reader,&peer)).await;
    isolate(&mut failures,"queries",queries(&engine,out,&reader,&peer)).await;
    isolate(&mut failures,"trust access",access(&engine,out,&reader,&peer)).await;
    isolate(&mut failures,"supplier matching",suppliers(&engine,out,&reader,&peer)).await;
    isolate(&mut failures,"transfer receipts",receipts(&engine,out,&reader,&local)).await;
    assert!(failures.is_empty(),"Identity failures {failures:?}");
}
