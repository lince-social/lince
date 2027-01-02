use super::*;
use lince_content::{
    bus::{Body,Envelope,Progress,Receipt,Reply,Request as Bus},rows::Role,vocab::Lod,
};
use lince_sync::{self as ui,Page,Request as Native};
use std::{cell::Cell,collections::BTreeSet};
mod commands;
use commands::{Trial,unpack};

const ITEM:ItemId=72;

fn mounted(page:Page,dir:&std::path::Path)->(StageDouble,Rc<ui::Panel>) {
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d=StageDouble::new(content,block,[1200.,1400.]);
    install_store(d.w(),dir);
    if page==Page::Directory {
        let ws=Pid::generate();
        let mut scene=lince_scene::Scene::new();
        scene.apply(&lince_scene::SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace{
            workspace:lince_scene::Workspace::new(ws,"Local",0),settings:vec![],
        }))).unwrap();
        let mut feed=crate::workspace::Feed::from_scene(
            &scene,ws,crate::commands::table(),dir.join("interface.lingua"),
        );
        feed.placed(ws,0,Default::default());
        let (_inbox,adder)=crate::adding::Ext::new(None,0,ws,None).unwrap();
        let placing=d.w().ext::<Placing>().unwrap();
        let _run=crate::workspace::install(d.w(),&placing.workspace,feed,adder);
        crate::sync::pin_canvas(d.w(),ws);
    }
    let scope=d.w().kept_scope(ITEM);
    let panel=d.w().within(scope,|w|ui::Panel::new(w,ITEM,page));
    panel.show_preparation.set(true);
    d.w().add_item(ITEM,"Sharing",panel.builder(page==Page::Directory));
    d.place(ITEM,[0.,0.],[1100.,1340.],Lod::Live);
    d.attach();
    d.pump();
    let arm=d.find(Role::Button,"Prepare next action").unwrap();
    let w=d.w();
    assert!(control::catalog(w,ITEM).unwrap().iter().all(|part|part.node!=arm));
    for row in w.store.out.drain(..) {
        if let Bus::Run{id,spec,..}=row && let Some(request)=crate::sync::take(&spec,id,None) {
            assert!(matches!(request.unwrap(),Native::Watch(_)));
        }
    }
    assert!(panel.pending.get().is_none());
    (d,panel)
}

fn operation(w:&World,trial:&Trial)->Call {
    Call{subject:subject(w,ITEM).unwrap(),..desktop(&format!("{}/{}",trial.family,trial.member),trial.args.clone())}
}

fn prepare(d:&mut StageDouble,panel:&Rc<ui::Panel>,request:Native,stream:bool)->Rc<Cell<bool>> {
    d.click(Role::Button,"Prepare next action").unwrap();
    let received=Rc::new(Cell::new(false));
    let result=received.clone();
    let callback=move |_:&mut World,value:&Value| {
        assert_eq!(value["fixture"],true);
        assert!(!result.replace(true),"Delivered a private result twice");
    };
    let w=d.w();
    let scope=w.items[&ITEM].scope.unwrap();
    w.within(scope,|w| {
        if stream {panel.follow(w,request,callback);} else {panel.call(w,request,callback);}
    });
    assert!(w.peek(panel.status).unwrap().starts_with("Prepared "));
    assert!(panel.pending.get().is_none());
    assert!(!w.store.out.iter().any(|row|matches!(row,Bus::Run{..})));
    received
}

fn take(w:&mut World)->(u64,Native) {
    let source=w.cell_source(ITEM).cloned();
    let mut runs=w.store.out.drain(..).filter_map(|row| match row {
        Bus::Run{id,spec,..}=>Some((id,spec)),_=>None,
    });
    let (id,spec)=runs.next().expect("Missing Sync request");
    assert!(runs.next().is_none(),"Duplicate native request");
    assert!(spec.starts_with("sync.private ") && !spec.contains("private-fixture"));
    assert!(crate::sync::take(&spec,id+1,source.as_ref()).unwrap().is_err());
    assert!(crate::sync::take(&spec,id,Some(&Arc::from("wrong-cell"))).unwrap().is_err());
    let actual=crate::sync::take(&spec,id,source.as_ref()).unwrap().unwrap();
    assert!(crate::sync::take(&spec,id,source.as_ref()).unwrap().is_err());
    (id,actual)
}

fn finish_stream(w:&mut World,id:u64) {
    let data=Reply::new(ui::Data(Arc::new(json!({"fixture":true}))));
    w.apply_envelope(&Envelope{stamp:0,body:Body::Progress{id,
        progress:Progress{partial:Some(data),..Default::default()}}});
    w.flush();
    let release=|revision|Intent::Release(Revision{uid:"mounted".into(),revision});
    assert_eq!(handle(w,release(2),true).unwrap()["released_sync"],0);
    assert!(w.run_state(id).is_some());
    assert_eq!(handle(w,release(1),true).unwrap()["released_sync"],1);
    assert_eq!(handle(w,release(1),true).unwrap()["released_sync"],0);
    assert!(w.run_state(id).is_none());
    assert_eq!(w.store.out.iter().filter(|r|matches!(r,Bus::Stop{id:n} if *n==id)).count(),1);
}

async fn submit(engine:&Arc<engine::Engine>,cases:&mut Cases,d:&mut StageDouble,panel:&Rc<ui::Panel>,mut trial:Trial) {
    let call=operation(d.w(),&trial);
    if trial.family=="sync-workspace" && matches!(trial.member,"Component"|"EditBoardField"|"Operation") {
        let denied=if trial.member=="Operation" {
            Native::Workspace(ui::workspace::Command::Operation{host:"host".into(),
                op:json!({"operation":"delete","workspace":nucleus::new_uid("workspace"),"expected_revision":1})})
        } else {
            trial.private.take().unwrap()
        };
        d.click(Role::Button,"Prepare next action").unwrap();
        let w=d.w();
        let scope=w.items[&ITEM].scope.unwrap();
        w.within(scope,|w|panel.call(w,denied,|_,_|panic!("Unverified hosted edit was delivered")));
        assert!(w.peek(panel.status).unwrap().starts_with("Submit shared workspace changes"));
        assert!(handle(w,Intent::Check(call.clone()),true).is_err());
        assert!(panel.pending.get().is_none());
        assert!(!w.store.out.iter().any(|row|matches!(row,Bus::Run{..})));
        if trial.member!="Operation" {
            cases.save(trial.family,trial.member,json!({
                "kind":"mounted Sync panel","queued":false,
                "refusal":"The destination host cannot verify the initiating binding."
            }));
            return;
        }
    }
    let receipt=trial.private.take().map(|request| {
        assert!(handle(d.w(),Intent::Check(call.clone()),true).is_err());
        let flag=prepare(d,panel,request,trial.stream);
        let w=d.w();
        w.store.cell_sources.insert(ITEM,"moved".into());
        assert!(handle(w,Intent::Check(call.clone()),true).is_err());
        w.store.cell_sources.remove(&ITEM);
        if trial.family!="sync-request" {
            let broad=Call{member:format!("sync-request/{}",trial.wrapper),..call.clone()};
            assert!(handle(w,Intent::Check(broad),true).is_err());
        }
        flag
    });
    let w=d.w();
    if matches!(trial.member,"Cameras"|"ScanCamera") {
        assert!(handle(w,Intent::Check(call.clone()),false).is_err());
    }
    let practice=trial.member=="PracticeFile";
    if practice {
        assert!(handle(w,Intent::Check(call.clone()),true).is_err());
        w.store.cell_sources.insert(ITEM,"practice".into());
    }
    let checked=handle(w,Intent::Check(call.clone()),true)
        .unwrap_or_else(|e|panic!("{} check: {e}",call.member));
    assert_eq!(checked["review"],true);
    let guard=checked["guard"].clone();
    assert!(guard.is_string());
    if call.member=="sync-workspace/Capture" || call.member=="sync-workspace/CompareSelection"
        || call.member=="sync-request/Workspace" && call.args["command"]=="Capture" {
        let mut changed=call.clone();
        let args=if trial.family=="sync-request" {&mut changed.args["args"]} else {&mut changed.args};
        args["expected"]=json!(12345);
        assert!(handle(w,Intent::Check(changed),true).is_err());
        let selection=workspace::model(w).unwrap().selection;
        let original=w.peek(selection).unwrap_or_default();
        w.set(selection,vec![ITEM+1]);
        assert!(handle(w,apply(&call,guard.clone()),true).is_err());
        w.set(selection,original);
    }
    let mut changed=call.clone();
    changed.args["unexpected"]=json!(1);
    assert!(handle(w,apply(&changed,guard.clone()),true).is_err());
    assert!(handle(w,apply(&call,json!("superseded")),true).is_err());
    let mut expired=apply(&call,guard.clone());
    if let Intent::Apply{expires_at_ms,..}=&mut expired {*expires_at_ms=0;}
    assert!(handle(w,expired,true).is_err());
    assert!(!w.store.out.iter().any(|r|matches!(r,Bus::Run{..})));
    let reply=handle(w,apply(&call,guard.clone()),true).unwrap();
    assert!(handle(w,apply(&call,guard),true).is_err());
    let outcome=&reply["outcome"];
    assert_eq!(outcome["queued"],true);
    assert_eq!(outcome["stream"],trial.stream);
    assert_eq!(outcome["member"],call.member);
    assert!(!serde_json::to_string(&(&call,&checked,&reply)).unwrap().contains("private-fixture"));
    let (id,native)=take(w);
    if let Native::Workspace(ui::workspace::Command::Capture{expected,..}
        |ui::workspace::Command::CompareSelection{expected,..})=&native {
        assert_eq!(expected.as_ref(),Some(&crate::sync::expected(w,true).unwrap()));
    }
    let mut actual_reply=None;
    if matches!(&native,Native::Transfer(ui::transfer::Command::Compose{..})) {
        let runtime=cell::CellRuntime{engine:engine.clone(),store:engine.store.clone(),speech:None,
            lanes:Default::default(),wire:Default::default(),commands:Default::default(),information:None,fiote:None};
        let Native::Transfer(op)=&native else { unreachable!() };
        let result=crate::adapter::sync::compose_for_test(runtime,id,Native::Transfer(op.clone())).await;
        let form=&result.get::<ui::ResultData>().unwrap().value;
        assert_eq!(form["step"],0);
        assert_eq!(form["data"]["creator"],"fixture-author");
        assert_eq!(form["data"]["promises"].as_array().unwrap().len(),2);
        actual_reply=Some(result);
    }
    let observed=unpack(native);
    let direct=if trial.family=="sync-request" && observed.family!="sync-request" {
        observed.wrapped().unwrap()
    } else {observed};
    assert_eq!((direct.family,direct.member,direct.args,direct.stream),
        (trial.family,trial.member,trial.args,trial.stream),"{}",call.member);
    let composed=actual_reply.is_some();
    if trial.stream {
        finish_stream(w,id);
        if receipt.is_none() {assert_eq!(&*w.peek(panel.status).unwrap(),"Sharing update received");}
    } else {
        assert_eq!(panel.pending.get(),Some(id));
        let answer=actual_reply.unwrap_or_else(||Reply::new(ui::ResultData {
            value:json!({"fixture":true}),message:"Fixture completed".into(),
        }));
        w.apply_envelope(&Envelope{stamp:0,body:Body::Receipt(Receipt::Done{id,result:Ok(Some(answer))})});
        w.flush();
        assert!(panel.pending.get().is_none());
        assert_eq!(&*w.peek(panel.status).unwrap(),if composed {"Request completed"} else {"Fixture completed"});
    }
    if let Some(flag)=receipt {assert!(flag.get());}
    if practice {w.store.cell_sources.remove(&ITEM);}
    assert!(handle(w,apply(&call,checked["guard"].clone()),true).is_err());
    cases.save(trial.family,trial.member,json!({
        "kind":"mounted Sync panel", "receipt":nucleus::json::sha256_hex(&(&call,outcome)).unwrap(),
        "queued":true,"review":true,"stream":trial.stream,"native_transfer_draft":composed,
        "refusal":"Altered or expired review, replay and wrong-Cell retrieval were refused"
    }));
}

pub(super) async fn exercise(engine:&Arc<engine::Engine>,cases:&mut Cases) {
    let root=tempfile::tempdir().unwrap();
    let mut wrappers=BTreeSet::new();
    for (page,requests) in commands::pages() {
        let (mut stage,panel)=mounted(page,root.path());
        for req in requests {
            let trial=unpack(req);
            if let Some(wrapper)=trial.wrapped() && wrappers.insert(wrapper.member) {
                submit(engine,cases,&mut stage,&panel,wrapper).await;
            }
            submit(engine,cases,&mut stage,&panel,trial).await;
        }
        stage.w().release_item(ITEM);
    }
    let schema=sync::describe();
    let mut count=0;
    for (family,members) in schema["sync_arguments"].as_object().unwrap() {
        for member in members.as_object().unwrap().keys() {
            assert!(cases.receipts.contains_key(&(family.clone(),member.clone())),"Missing {family}/{member}");
            count+=1;
        }
    }
    assert_eq!(count,68);
}
