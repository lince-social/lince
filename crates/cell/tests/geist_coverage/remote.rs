//! Two synthetic Cells in one process. Forward the genuine encoded public
//! request only to the paired Engine. No endpoint is opened on the host.
use super::*;
use nucleus::social::{self,PublicRequest};
use nucleus::trust_analysis::{Condition,Filter,remote::Command as Remote};
use std::sync::atomic::{AtomicUsize,Ordering};

struct Link {
    server:Arc<Engine>,
    sender:String,
    endpoint:String,
    requests:AtomicUsize,
}

#[async_trait::async_trait]
impl engine::social::Network for Link {
    async fn request(&self,destination:&str,request:PublicRequest)->Result<Value,engine::EngineError> {
        assert_eq!(destination,self.endpoint);
        self.requests.fetch_add(1,Ordering::SeqCst);
        self.server.social_public_frame(&self.sender,destination,&serde_json::to_vec(&request).unwrap(),
            nucleus::execution::now().timestamp()).await
    }
}

async fn peer(viewer:&Engine,person:&Person,host:&Engine)->(String,String) {
    viewer.adopt_introduction(&host.introduction().await.unwrap(),1).await.unwrap();
    let organ=store::organs::local(&host.store.pool).await.unwrap().unwrap().uid;
    let roster=host.roster_of(&organ).await.unwrap().unwrap();
    let endpoint=roster.roster.cells[0].node_id.clone();
    let pool=&viewer.store.pool;
    store::organs::set_trust(pool,&organ,"known").await.unwrap();
    store::organs::set_node_id(pool,&organ,Some(&endpoint)).await.unwrap();
    store::replica::make_own_root(pool,&organ).await.unwrap();
    store::visibility::grant(pool,"actor",Some(&person.uid),&organ).await.unwrap();
    viewer.adopt_roster(&roster).await.unwrap();
    for request in [
        social::Command::ConfigureAsk{enabled:true},
        social::Command::SetAskContact{choice:social::ask::ContactConsent{
            organ:organ.clone(),ask:true,answer:true,forward:false,
        }},
    ] {
        viewer.social_command(request,None,nucleus::execution::now()).await.unwrap();
    }
    (organ,endpoint)
}

fn audience()->Filter {
    Filter{include:vec![Condition::default()],exclude:vec![]}
}

async fn public_contact(server:&Engine,person:&Person,issuer:&str,peer:&str)->(String,serving::Artifact) {
    let draft=ContactDraft{
        issuer:Identity::Organ(issuer.into()),contact:Identity::Organ(peer.into()),
        audience:Audience::Public,lifetime_seconds:3600,expected_revision:0,
        withdrawn:false,key_id:String::new(),public_key:String::new(),
    };
    let preview=server.act(trust(person,Trust::PreviewContact{draft}),None).await.unwrap().data.unwrap();
    let publish=trust(person,Trust::PublishContact{
        review:serde_json::from_value(preview["trust"]["review"].clone()).unwrap(),
        expected_review:serde_json::from_value(preview["trust"]["hash"].clone()).unwrap(),
    });
    let record=server.act(publish,None).await.unwrap().created.unwrap();
    let loaded=server.act(trust(person,Trust::InspectContact{record:record.clone(),as_organ:true}),None)
        .await.unwrap().data.unwrap();
    let artifact=serving::Artifact::Contact(
        serde_json::from_value(loaded["trust"]["document"].clone()).unwrap());
    (record,artifact)
}

pub(crate) async fn inspect(out:&mut Receipts) {
    let (node,_node_dir,viewer)=local().await;
    let (host,_host_dir,owner)=local().await;
    let (issuer,endpoint)=peer(&node,&viewer,&host).await;
    let (reader,sender)=peer(&host,&owner,&node).await;
    let (record,artifact)=public_contact(&host,&owner,&issuer,&reader).await;
    let serve=|request|trust(&owner,Trust::Serving{request});
    let requested=serving::Request{
        source:serving::Source{record,kind:serving::SourceKind::Contact},
        scope:serving::Scope::Fixed,as_organ:true,audience:audience(),lifetime_seconds:1800,
    };
    let offer=host.act(serve(serving::Command::Preview{request:requested}),None)
        .await.unwrap().data.unwrap();
    host.act(serve(serving::Command::Publish{
        review:Box::new(serde_json::from_value(offer["trust"]["review"].clone()).unwrap()),
        expected_review:serde_json::from_value(offer["trust"]["hash"].clone()).unwrap(),
    }),None).await.unwrap();
    let link=Arc::new(Link{server:host,sender,endpoint,requests:AtomicUsize::new(0)});
    node.attach_social_network(link.clone());
    let action=|request|trust(&viewer,Trust::Remote{request});
    let request=action(Remote::Preview{draft:remote::Draft{
        query:Query::for_subject(Identity::Organ(issuer)),as_organ:false,
        linked_claims:vec![],include_contacts:true,receipt_sources:vec![],contact_subjects:vec![],
    }});
    propose(&node,out,&request).await;
    let review=node.act(request,None).await.unwrap().data.unwrap();
    assert_eq!(review["trust"]["kind"],"remote_review");
    let start=action(Remote::Start{
        review:Box::new(serde_json::from_value(review["trust"]["review"].clone()).unwrap()),
        expected_review:serde_json::from_value(review["trust"]["hash"].clone()).unwrap(),
    });
    propose(&node,out,&start).await;
    assert_eq!(link.requests.load(Ordering::SeqCst),0);
    let started=node.act(start,None).await.unwrap().data.unwrap();
    let job=started["trust"]["job"].as_str().unwrap().to_owned();
    node.refresh_trust_requests_once().await.unwrap();
    assert!(link.requests.load(Ordering::SeqCst)>0);
    let progress=read(&node,out,action(Remote::Poll{job:job.clone()}),"remote_progress").await;
    let hash=artifact.hash().unwrap();
    assert!(progress["artifacts"].as_array().unwrap().iter().any(|v|v["hash"]==json!(hash)),
        "No retained artifact in {:?}",progress["endpoints"]);
    let inspected=read(&node,out,action(Remote::Inspect{job:job.clone(),artifact:hash}),
        "remote_artifact").await;
    assert_eq!(inspected["artifact"],json!(artifact));
    let checked=read(&node,out,action(Remote::Verify{job:job.clone()}),"remote_verified").await;
    assert_eq!(checked["job"],job);
    propose(&node,out,&action(Remote::Cancel{job:job.clone()})).await;
    let forget=action(Remote::Forget{job:job.clone()});
    propose(&node,out,&forget).await;
    node.act(forget,None).await.unwrap();
    assert!(node.act(action(Remote::Poll{job}),None).await.is_err());
}

pub(crate) async fn custody_original(out:&mut Receipts) {
    let (node,_node_dir,viewer)=local().await;
    let (host,_host_dir,owner)=local().await;
    let (issuer,_)=peer(&node,&viewer,&host).await;
    let (reader,_)=peer(&host,&owner,&node).await;
    let (_,artifact)=public_contact(&host,&owner,&issuer,&reader).await;
    let signer=host.root_signer().await.unwrap().unwrap();
    let receiver=node.root_signer().await.unwrap().unwrap();
    let now=nucleus::execution::now().timestamp();
    let policy=custody::Policy{enabled:true,senders:audience(),readers:audience(),..Default::default()};
    node.act(trust(&viewer,Trust::Custody{request:custody::Command::SetPolicy{
        policy,expected_version:0,
    }}),None).await.unwrap();
    let mut offer=custody::Offer{
        nonce:nucleus::new_uid("cust"),sender:issuer,custodian:reader,artifact:artifact.hash().unwrap(),
        source_kind:artifact.kind(),bytes:artifact.bytes().unwrap().len().try_into().unwrap(),
        retained_until:now+600,deliver_by:now+120,readers:audience(),redistribute:true,
        key_id:signer.key_id.clone(),public_key:signer.public_key_b64(),signature:String::new(),
    };
    offer.signature=signer.sign_bytes(&offer.signing_bytes().unwrap());
    let mut ack=custody::Acknowledgment{
        offer:offer.hash().unwrap(),artifact:offer.artifact.clone(),sender:offer.sender.clone(),
        custodian:offer.custodian.clone(),bytes:offer.bytes,retained_until:offer.retained_until,
        stored_at:now,key_id:receiver.key_id.clone(),public_key:receiver.public_key_b64(),signature:String::new(),
    };
    ack.signature=receiver.sign_bytes(&ack.signing_bytes().unwrap());
    let mut tx=store::write_tx(&node.store.pool).await.unwrap();
    let saved=store::evidence_custody::retain_on(&mut tx,store::evidence_custody::Retain{
        person:&viewer.uid,expected_policy:1,offer:&offer,artifact:&artifact,acknowledgment:&ack,now,
    },|hash|Some(receiver.sign_hash(hash))).await.unwrap();
    assert_eq!(saved,ack);
    tx.commit().await.unwrap();
    let record:String=store::sqlx::query_scalar(
        "SELECT record_uid FROM evidence_custody_commitment WHERE offer_hash=?")
        .bind(ack.offer.as_str()).fetch_one(&node.store.pool).await.unwrap();
    let action=trust(&viewer,Trust::Custody{request:custody::Command::InspectOriginal{record}});
    let seen=read(&node,out,action,"custody_original").await;
    assert_eq!(seen["hash"],json!(offer.artifact));
    assert_eq!(seen["artifact"],json!(artifact));
}
