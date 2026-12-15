//! Two synthetic local participants and a private loopback endpoint.
//! Tracks are signalling metadata only. No capture device or media is used.
use super::*;
use engine::calls::{Identity,Operation,Signal,Snapshot,Tracks};

async fn exercise_call(
    owner:&dyn Owner,out:&mut Receipts,thread:&str,person:&str,stream:&str,operation:Operation,
)->(String,Snapshot) {
    let args=json!({"id":"session","thread":thread,"person":person,"operation":operation});
    let page=request(owner,out,stream,"call",args).await;
    assert_eq!(page[0]["type"],"call");
    (page[0]["device"].as_str().unwrap().into(),serde_json::from_value(page[0]["snapshot"].clone()).unwrap())
}

pub(super) async fn exercise(engine:&Arc<Engine>,owner:&dyn Owner,out:&mut Receipts) {
    let scratch=tempfile::tempdir().unwrap();
    let secret=engine::wire::node_secret(&scratch.path().join("node")).unwrap();
    let wire=Arc::new(engine::wire::Wire::bind_loopback(engine.clone(),secret).await.unwrap());
    wire.serve_enrolment();
    let pool=&engine.store.pool;
    let organ=store::organs::local(pool).await.unwrap().unwrap().uid;
    let create=|kind,head|store::records::NewRecord{slug:None,kind,head,body:"",quantity:store::exact::one()};
    let thread=store::records::create(pool,create(nucleus::RecordKind::Thread,"Private call"))
        .await.unwrap().uid;
    let role=store::auth::ensure_role(pool,"private-call").await.unwrap();
    let permission=store::auth::ensure_permission(pool,"record","read").await.unwrap();
    store::auth::grant(pool,role,permission).await.unwrap();
    store::role_policies::set(pool,role,&json!({"read":{"all":[]},"grants":[]}),0).await.unwrap();
    let mut people=Vec::new();
    for label in ["Host","Participant"] {
        let uid=store::records::create(pool,create(nucleus::RecordKind::Person,label)).await.unwrap().uid;
        store::auth::compare_and_set_role(pool,&uid,Some(role),0).await.unwrap();
        store::visibility::grant(pool,"actor",Some(&uid),&thread).await.unwrap();
        people.push(uid);
    }
    let data=request(owner,out,"host","call_context",json!({"id":"context","thread":thread})).await;
    assert_eq!(data[0]["context"]["root"],thread);
    let host=&people[0];
    let guest=&people[1];
    let (_,empty)=exercise_call(owner,out,&thread,host,"host",Operation::Inspect).await;
    assert!(empty.call.is_none());
    let (_,started)=exercise_call(owner,out,&thread,host,"host",Operation::Start).await;
    let key=started.call.unwrap();
    let (device,joined)=exercise_call(owner,out,&thread,guest,"guest",Operation::Join{call:key.clone()}).await;
    assert_eq!(joined.participants.len(),2);
    let to=Identity{organ,person:guest.clone(),device};
    let (_,changed)=exercise_call(owner,out,&thread,host,"host",Operation::Tracks{call:key.clone(),
        tracks:Tracks{microphone:true,..Default::default()}}).await;
    assert!(changed.participants.iter().any(|p|&p.identity.person==host && p.tracks.microphone));
    exercise_call(owner,out,&thread,host,"host",Operation::Signal{call:key.clone(),to,
        signal:Signal::Offer("synthetic".into())}).await;
    let (_,observed)=exercise_call(owner,out,&thread,guest,"guest",Operation::Poll{call:key.clone()}).await;
    assert!(observed.signals.iter().any(|packet|&packet.from.person==host
        && matches!(&packet.signal,Signal::Offer(s) if s=="synthetic")));
    let denied=call("guest","call",json!({"id":"refuse","thread":thread,"person":guest,
        "operation":Operation::End{call:key.clone()}}));
    let check=owner.handle(None,Intent::Check(denied.clone())).await.unwrap();
    assert!(owner.handle(None,apply(&denied,check["guard"].clone())).await.is_err());
    exercise_call(owner,out,&thread,guest,"guest",Operation::Leave{call:key.clone()}).await;
    let (_,single)=exercise_call(owner,out,&thread,host,"host",Operation::Poll{call:key.clone()}).await;
    assert_eq!(single.participants.len(),1);
    let (_,ended)=exercise_call(owner,out,&thread,host,"host",Operation::End{call:key}).await;
    assert!(ended.call.is_none());
    wire.shutdown().await;
}
