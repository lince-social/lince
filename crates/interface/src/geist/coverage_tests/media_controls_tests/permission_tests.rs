use super::*;
use std::cell::{Cell, RefCell};

const ALLOW: &str = "Allow this media operation once";
const REVOKE: &str = "Revoke pending permission";
const EDITOR: ItemId = ITEM + 1;

async fn send(stage:&mut StageDouble, engine:&engine::Engine, message:Value) -> Value {
    let future = engine.geist(None,serde_json::from_value(message).unwrap());
    tokio::pin!(future);
    tokio::time::timeout(Duration::from_secs(20),async {
        loop {
            tokio::select! {
                response = &mut future => break response.unwrap(),
                _ = tokio::time::sleep(Duration::from_millis(1)) => { stage.pump(); }
            }
        }
    }).await.unwrap()
}

fn nondelegable(stage:&mut StageDouble) {
    let allow = stage.find(Role::Button,ALLOW).unwrap();
    let revoke = stage.find(Role::Button,REVOKE).unwrap();
    let w = stage.w();
    let row = w.rows.parent[allow as usize];
    assert_eq!(w.rows.parent[revoke as usize],row);
    assert_eq!(w.rows.part_keys.get(&row).unwrap().as_ref(),"geist-authority");
    // Discover the exact stale addresses a client could have saved before
    // this row became protected. Restore protection before any dispatch.
    let protection = w.rows.part_keys.remove(&row).unwrap();
    let stale = control::catalog(w,EDITOR).unwrap();
    w.rows.part_keys.insert(row,protection);
    let visible = control::catalog(w,EDITOR).unwrap();
    for node in [allow,revoke] {
        assert!(visible.iter().all(|p| p.node!=node));
        let old = stale.iter().find(|p| p.node==node).unwrap();
        for (name,args) in [
            ("activate",Value::Null),("press",json!({"point":[1,1]})),("focus",Value::Null),
            ("submit",Value::Null),("key",json!({"symbol":65293})),("key",json!({"symbol":32})),
            ("set",json!({"fraction":[0,0]})),("hold",json!({"point":[0,0],"travel":[0,0]})),
            ("replace",json!({"text":"allow"})),("insert",json!({"text":"allow"})),
            ("text",json!({"text":"allow"})),("paste",json!({"mime":"text/plain","bytes":[1]})),
            ("hover",json!({"inside":true})),("wheel",json!({"steps":[1,0]})),
            ("drop",json!({"target":null,"world":[1,1],"output":0})),
        ] {
            let call = Call {subject:subject(w,EDITOR).unwrap(), part:old.path.clone(), ..desktop(name,args)};
            assert!(handle(w,Intent::Check(call.clone()),true).is_err());
            assert!(handle(w,apply(&call,Value::Null),true).is_err());
        }
        let event = Call {subject:subject(w,EDITOR).unwrap(),part:old.path.clone(),
            ..desktop("event",Value::Null)};
        assert!(handle(w,Intent::Read(event),true).is_err());
    }
}

#[tokio::test(flavor="multi_thread",worker_threads=2)]
async fn protected_media_permission_follows_one_current_reviewed_cell_delivery() {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    cell::geist::install(&engine,"private".into(),root.path().into()).unwrap();
    let mut d = stage();
    let _desktop = attach(&engine,d.w().poster(),true).unwrap();
    let request = Rc::new(RefCell::new(None));
    let pressed = Rc::new(Cell::new(0));
    let message = Rc::new(RefCell::new(String::new()));
    let (source,count,status) = (request.clone(),pressed.clone(),message.clone());
    d.w().add_item(EDITOR,"Consent",Rc::new(move |w,_,root| {
        let (source,count) = (source.clone(),count.clone());
        let report = status.clone();
        let note = w.signal(Arc::<str>::from(""));
        w.effect(move |w| *report.borrow_mut() = w.get(note).to_string());
        media_controls::buttons(w,root,move |_| {
            count.set(count.get()+1);
            source.borrow().clone().ok_or_else(|| "Missing private proposal".into())
        },move |w,value| w.set(note,value.into()));
    }));
    d.w().add_item(ITEM,"Speech",Rc::new(|w,_,root|
        speech::controls(w,ITEM,root,Rc::new(|_,_| Ok(())))));
    d.place(EDITOR,[0.,0.],[1050.,120.],Lod::Live);
    d.place(ITEM,[0.,200.],[1050.,1100.],Lod::Live);
    d.attach();
    d.pump();
    nondelegable(&mut d);
    assert_eq!(pressed.get(),0);
    let mut graph = nucleus::geist::graph::Graph::direct();
    graph.retain = true;
    for (index,runtime) in [json!("rule"),json!({"graph":graph})].into_iter().enumerate() {
        let call = operation(d.w(),"speech","Mode",json!({"Mode":false}));
        let saved = send(&mut d,&engine,json!({"do":"install","draft":{
            "name":"Synthetic speech selection","runtime":runtime,"budget_ms":30000,
            "reads":{},"actions":[{"call":call}]}})).await;
        let binding:Revision = serde_json::from_value(saved["binding"].clone()).unwrap();
        send(&mut d,&engine,json!({"do":"change","binding":binding,"change":"enable"})).await;
        let invoke = json!({"do":"invoke","binding":binding,"ticket":"switch"});
        let proposal = send(&mut d,&engine,invoke.clone()).await;
        assert_eq!(proposal["status"],"proposed");
        let key = if index==0 { nucleus::json::sha256_hex(&(&binding,"switch",0usize)).unwrap() }
            else { proposal["children"][0]["key"].as_str().unwrap().to_owned() };
        let checked = handle(d.w(),Intent::Check(call.clone()),true).unwrap();
        let mut altered = call.clone();
        altered.args = json!({"Mode":true});
        let choose = |call:Call,trace:Value| {
            request.replace(Some((call,binding.clone(),"switch".into(),Arc::new(trace))));
        };
        choose(altered,proposal.clone());
        d.click(Role::Button,ALLOW).unwrap();
        assert!(media_controls::consume(d.w(),&checked,&binding,&key).is_err());
        let mut expired = proposal.clone();
        expired["expires_at_ms"] = json!(0);
        choose(call.clone(),expired);
        d.click(Role::Button,ALLOW).unwrap();
        assert!(media_controls::consume(d.w(),&checked,&binding,&key).is_err());
        choose(call.clone(),proposal.clone());
        d.click(Role::Button,ALLOW).unwrap();
        d.pump();
        assert!(message.borrow().starts_with("Allowed once"),"{}",message.borrow());
        d.click(Role::Button,REVOKE).unwrap();
        assert!(media_controls::consume(d.w(),&checked,&binding,&key).is_err());
        d.click(Role::Button,ALLOW).unwrap();
        assert!(!d.w().store.out.iter().any(|r| matches!(r,Bus::Run{..})));
        let review = send(&mut d,&engine,json!({"do":"review","binding":binding,
            "ticket":"switch","accept":true})).await;
        assert_eq!(review["status"],"committed","{review}");
        let id = queued(d.w(),panels::PREFIX,&json!({"Speech":{"Mode":false}}));
        done(d.w(),id,None);
        assert!(media_controls::consume(d.w(),&checked,&binding,&key).is_err());
        assert_eq!(send(&mut d,&engine,invoke).await["sequence"],review["sequence"]);
        assert!(!d.w().store.out.iter().any(|r| matches!(r,Bus::Run{..})));
        // Recreate the same controls under the same placement identity.
        let mut reuse = json!({"do":"invoke","binding":binding,"ticket":"replace"});
        let next = send(&mut d,&engine,reuse.take()).await;
        media_controls::permit(d.w(),&call,binding.clone(),"replace".into(),&next).unwrap();
        d.w().release_item(ITEM);
        d.w().build_item(ITEM);
        let current = handle(d.w(),Intent::Check(call.clone()),true).unwrap();
        assert_ne!(current["guard"],next["guards"][0]);
        assert!(media_controls::permit(d.w(),&call,binding.clone(),"replace".into(),&next).is_err());
        let replacement = if index==0 { nucleus::json::sha256_hex(&(&binding,"replace",0usize)).unwrap() }
            else { next["children"][0]["key"].as_str().unwrap().to_owned() };
        assert!(media_controls::consume(d.w(),&current,&binding,&replacement).is_err());
        send(&mut d,&engine,json!({"do":"review","binding":binding,"ticket":"replace","accept":false})).await;
    }
}
