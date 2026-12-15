use super::*;
use super::super::Design;
use engine::geist::Owner;
use lince_content::harness::headless_content;
use std::sync::Arc;

mod identity {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/support/karma.rs"));
}

fn call(member:&str,args:Value)->Call {
    Call {
        owner:"design".into(),subject:"practice".into(),version:1,
        member:format!("simulation/{member}"),part:vec![],args,
    }
}

fn apply_intent(binding:&Revision,call:Call,review:&Value,ticket:&str)->Intent {
    Intent::Apply {
        call, binding:binding.clone(), guard:review["guard"].clone(),
        ticket:ticket.into(),expires_at_ms:now()+120_000,
    }
}

async fn perform(owner:&Design,binding:&Revision,call:Call,ticket:&str)->Value {
    let check=owner.handle(None,Intent::Check(call.clone())).await.unwrap();
    assert_eq!(check["review"],true);
    let operation=apply_intent(binding,call,&check,ticket);
    let receipt=owner.handle(None,operation.clone()).await.unwrap();
    assert_eq!(receipt["replayed"],false);
    let replay=owner.handle(None,operation).await.unwrap();
    assert_eq!(replay["replayed"],true);
    assert_eq!(replay["step"],receipt["step"]);
    assert_eq!(replay["created"],receipt["created"]);
    receipt
}

#[test]
fn private_simulation_offers_worker_and_proposal_operations() {
    let (content,_)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let dir=tempfile::tempdir().unwrap();
    let runtime=tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2).thread_stack_size(16<<20).enable_all().build().unwrap();
    runtime.block_on(Box::pin(async {
        let engine=Arc::new(identity::engine().await);
        let owner=Design {
            root:dir.path().to_owned(),engine:Arc::downgrade(&engine),
            poster:content.w.poster(),capacity:Arc::new(tokio::sync::Semaphore::new(1)),
            simulations:Registry::default(),
        };
        let binding=Revision{uid:nucleus::new_uid("geist"),revision:1};
        let description=owner.handle(None,Intent::Describe(Some("simulation/action".into()))).await.unwrap();
        let simulation=&description["simulation"];
        assert_eq!(simulation["reads"],json!(READS));
        assert_eq!(simulation["actions"],json!(ACTIONS));
        let status=Intent::Read(call("status",json!({})));
        assert_eq!(owner.handle(None,status.clone()).await.unwrap()["kind"],"closed");
        let create=call("action",simulation["arguments"]["simulation/action"].clone());
        assert!(owner.handle(Some("visitor"),Intent::Check(create.clone())).await.is_err());
        assert!(owner.handle(None,Intent::Read(create.clone())).await.is_err());
        let offer=owner.handle(None,Intent::Check(create.clone())).await.unwrap();
        let mut wrong=create.clone();
        wrong.args["action"]["head"]=json!("changed");
        assert!(owner.handle(None,apply_intent(&binding,wrong,&offer,"wrong")).await.is_err());
        let mut expired=apply_intent(&binding,create.clone(),&offer,"expired");
        if let Intent::Apply{expires_at_ms,..}=&mut expired {*expires_at_ms=1;}
        assert!(owner.handle(None,expired).await.is_err());
        assert_eq!(owner.handle(None,status.clone()).await.unwrap()["kind"],"closed");

        let created=perform(&owner,&binding,create.clone(),"create").await;
        let id=created["created"].as_str().unwrap();
        assert!(nucleus::valid_uid(id,"r"));
        assert!(store::records::get(&engine.store.pool,id).await.unwrap().is_none());
        let ready=owner.handle(None,status.clone()).await.unwrap();
        assert_eq!(ready["kind"],"ready");
        assert_eq!(ready["pairing"],"companion");
        let read=|member|Intent::Read(call(member,json!({"record":id})));
        let original=owner.handle(None,read("quantity")).await.unwrap();
        let edit=call("edit/text",json!({"record":id,"head":"Revised"}));
        let first=owner.handle(None,Intent::Check(edit.clone())).await.unwrap();
        assert_eq!(first["before"]["head"],"Study");
        let stranger=Revision{uid:nucleus::new_uid("geist"),revision:1};
        assert!(owner.handle(None,apply_intent(&stranger,edit.clone(),&first,"alien")).await.is_err());
        let edited=perform(&owner,&binding,edit.clone(),"text").await;
        assert!(edited["edit"].is_string());
        assert!(owner.handle(None,apply_intent(&binding,edit,&first,"stale")).await.is_err());
        let state=owner.handle(None,read("proposal")).await.unwrap();
        assert_eq!(state["proposal"]["records"][0]["head"],"Study");
        assert_eq!(state["current"]["head"],"Revised");
        assert_eq!(state["proposal"]["changes"][0]["edit"]["kind"],"text");
        let mutation=json!({"kind":"quantity","value":"3.25"});
        perform(&owner,&binding,call("edit/property",json!({"record":id,"mutation":mutation})),"property").await;
        let changed=owner.handle(None,read("quantity")).await.unwrap();
        assert_ne!(changed["value"],original["value"]);
        let work=call("edit/work",json!({"record":id,"value":{"estimate_min":30}}));
        perform(&owner,&binding,work,"work").await;
        let state=owner.handle(None,read("proposal")).await.unwrap();
        assert_eq!(state["current"]["work"]["estimate_min"].as_f64(),Some(30.));
        assert!(owner.handle(None,Intent::Check(call("pair",json!({"code":"outside"})))).await.is_err());
        let paired=perform(&owner,&binding,call("pair",json!({"code":"companion"})),"pair").await;
        assert_eq!(paired["kind"],"paired");
        let sync=perform(&owner,&binding,call("sync",json!({})),"sync").await;
        assert_eq!(sync["kind"],"synced");
        let stopped=perform(&owner,&binding,call("stop",json!({})),"stop").await;
        assert_eq!(stopped["kind"],"stopped");
        assert_eq!(owner.handle(None,status.clone()).await.unwrap()["kind"],"closed");
        assert!(owner.handle(None,apply_intent(&binding,create.clone(),&offer,"older")).await.is_err());
        perform(&owner,&binding,create,"second").await;
        let released=owner.handle(None,Intent::Release(binding)).await.unwrap();
        assert_eq!(released["disposed"],1);
        assert_eq!(owner.handle(None,status).await.unwrap()["kind"],"closed");
        assert!(store::records::get(&engine.store.pool,id).await.unwrap().is_none());
    }));
}
