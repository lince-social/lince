//! Only the detached native queue runs here. Its receiver is this fixture,
//! with no updater, executable, network worker or exit hook.
use super::*;
use ::store::{records,sync_activity};
use cell::information::{Availability,Information,InformationChannel,UpdateCommand,UpdatePhase,UpdateStatus};
use engine::actions::Action;
use lince_content::{rows::Role,vocab::Lod};
use lince_insight::information::{self,State};
use std::cell::Cell;

fn save(cases:&mut Cases,call:&Call,receipt:&Value,refusal:&str) {
    let (family,member)=call.member.split_once('/').unwrap();
    cases.save(family,member,json!({"kind":"private Insight owner",
        "digest":nucleus::json::sha256_hex(&(call,receipt)).unwrap(),"refusal":refusal}));
}

async fn perform(owner:&dyn Owner,cases:&mut Cases,call:Call) {
    let check=Intent::Check(call.clone());
    assert!(owner.handle(Some("guest"),check.clone()).await.is_err());
    let offer=owner.handle(None,check).await.unwrap();
    assert_eq!(offer["review"],true);
    let current=apply(&call,offer["guard"].clone());
    assert!(owner.handle(Some("guest"),current.clone()).await.is_err());
    assert!(owner.handle(None,apply(&call,Value::Null)).await.is_err());
    let result=owner.handle(None,current.clone()).await.unwrap();
    assert_eq!(result["outcome"]["applied"],true);
    assert_eq!(result["outcome"]["member"],call.member);
    assert!(owner.handle(None,current).await.is_err());
    save(cases,&call,&result,"guest, substituted guard and repeated approval");
}

async fn records_and_history(cases:&mut Cases) {
    use nucleus::sync::{Activity,Direction,Instance,Outcome,Summary,Update};
    let engine=Arc::new(engine::Engine::open_memory().await.unwrap());
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[800.,600.]);
    let _lease=attach(&engine,stage.w().poster(),false).unwrap();
    let service=engine.behaviors.owner("desktop").unwrap();
    let owner=service.as_ref();
    let pool=&engine.store.pool;
    let uid=engine.act(Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Plain,
        head:"Private source".into(),body:String::new(),quantity:1.},None)
        .await.unwrap().created.unwrap();
    let controls=|amount:&str| json!({
        "quantities":[{"label":"Set amount","value":amount}],
        "actions":[{"label":"Apply amount","action":Action::SetQuantityExact{
            target:uid.clone(),amount:"7.25".into()}},
            {"label":"Rejected","action":Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Plain,
                head:"Unexpected".into(),body:String::new(),quantity:0.}}]
    });
    records::set_extension(pool,&uid,"lince.controls",&controls("2.5")).await.unwrap();
    let quantity=desktop("insight-control/quantity",json!({"record":uid,"index":0}));
    let stale=owner.handle(None,Intent::Check(quantity.clone())).await.unwrap();
    records::set_extension(pool,&uid,"lince.controls",&controls("4.5")).await.unwrap();
    assert!(owner.handle(None,apply(&quantity,stale["guard"].clone())).await.is_err());
    for (op,args) in [
        ("action",json!({"record":uid,"index":1})),
        ("quantity",json!({"record":uid,"index":0,"value":1})),
        ("quantity",json!({"record":uid,"index":2})),
    ] {
        assert!(owner.handle(None,Intent::Check(desktop(&format!("insight-control/{op}"),args))).await.is_err());
    }
    let amount=||async{records::get(pool,&uid).await.unwrap().unwrap().quantity.to_f64()};
    assert_eq!(amount().await,1.);
    perform(owner,cases,quantity).await;
    assert_eq!(amount().await,4.5);
    perform(owner,cases,desktop("insight-control/action",json!({"record":uid,"index":0}))).await;
    assert_eq!(amount().await,7.25);
    perform(owner,cases,desktop("insight/record-control",
        json!({"selection":{"op":"quantity","record":uid,"index":0}}))).await;
    assert_eq!(amount().await,4.5);
    let before=sync_activity::retention(pool).await.unwrap();
    assert!(owner.handle(None,Intent::Check(desktop("insight/sync-keep",json!({"days":0})))).await.is_err());
    perform(owner,cases,desktop("insight/sync-history",json!({"on":true}))).await;
    assert_eq!(sync_activity::retention(pool).await.unwrap(),nucleus::sync::Retention{enabled:true,..before});
    perform(owner,cases,desktop("insight/sync-keep",json!({"days":1}))).await;
    let retention=nucleus::sync::Retention{enabled:true,seconds:86_400,..before};
    assert_eq!(sync_activity::retention(pool).await.unwrap(),retention);
    let activity=Activity{instance:Instance::interface("local","records"),
        direction:Direction::Outgoing,update:Update::Full};
    let summary=Summary::new(Outcome::Refreshed,1);
    let now=nucleus::execution::now().timestamp();
    sync_activity::append(pool,&activity,&summary,now).await.unwrap();
    let clear=desktop("insight/sync-clear",json!({}));
    let stale=owner.handle(None,Intent::Check(clear.clone())).await.unwrap();
    sync_activity::append(pool,&activity,&summary,now).await.unwrap();
    assert!(owner.handle(None,apply(&clear,stale["guard"].clone())).await.is_err());
    assert_eq!(sync_activity::recent(pool,None,now).await.unwrap().len(),2);
    perform(owner,cases,clear).await;
    assert!(sync_activity::recent(pool,None,now).await.unwrap().is_empty());
    assert_eq!(sync_activity::retention(pool).await.unwrap(),retention);
}

fn state()->Information {
    Information{version:"test".into(),revision:"old".into(),directory:Default::default(),
        executable:Default::default(),address:None,last_updated:None,last_checked:None,
        automatic:false,server:false,checks_enabled:true,phase:UpdatePhase::Idle,
        update:Some(UpdateStatus{availability:Availability::Available,version:"test".into(),
            revision:"offered".into(),channel:"fixture".into(),asset_name:None,asset_url:None,
            asset_sha256:None,can_self_apply:true,self_apply_note:"Test only".into()}),
        note:String::new(),error:None}
}

const ITEM:ItemId=476;
const PERMIT:&str="One-time update permission";
const CHECK:&str="Allow one check for updates";
const INSTALL:&str="Allow one installation of the shown update";
const AUTOMATIC:&str="Allow automatic updates and installation";
const RESTART:&str="Allow Geist to save and restart once";

fn mount(snapshot:Information,session:bool)->(StageDouble,
    tokio::sync::watch::Sender<Information>,tokio::sync::mpsc::Receiver<cell::information::UpdateRequest>) {
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[1024.,768.]);
    let (sender,receiver)=tokio::sync::watch::channel(snapshot.clone());
    let (channel,queue)=InformationChannel::channel(receiver);
    install(stage.w());
    super::super::insight::install(stage.w(),channel,session);
    stage.w().add_item(ITEM,"Private Information",Rc::new(move|w,_,root|{
        let state=Rc::new(State::new(w));
        state.set_park(w,session);
        let current=Rc::new(crate::adapter::insight::info(&snapshot));
        let info=w.memo(move |_|Some(current.clone()));
        information::update_controls(w,&state,root,info);
    }));
    stage.place(ITEM,[0.,0.],[820.,700.],Lod::Live);
    stage.attach();
    stage.pump();
    (stage,sender,queue)
}

fn protected(stage:&mut StageDouble,label:&str) {
    let node=stage.find(Role::Button,label).unwrap();
    let w=stage.w();
    let mut root=node;
    while w.rows.part_keys.get(&root).is_none_or(|key|key.as_ref()!="geist-authority") {
        let parent=w.rows.parent[root as usize];
        assert_ne!(parent,root);
        root=parent;
    }
    let authority=w.rows.part_keys.remove(&root).unwrap();
    let stale=control::catalog(w,ITEM).unwrap();
    w.rows.part_keys.insert(root,authority);
    assert!(control::catalog(w,ITEM).unwrap().iter().all(|part|part.node!=node));
    let path=&stale.iter().find(|part|part.node==node).unwrap().path;
    for (kind,args) in [("activate",Value::Null),("press",json!({"point":[0,0]})),
        ("key",json!({"symbol":65293})),("focus",Value::Null)] {
        let call=Call{subject:subject(w,ITEM).unwrap(),part:path.clone(),..desktop(kind,args)};
        assert!(handle(w,Intent::Check(call.clone()),false).is_err());
        assert!(handle(w,apply(&call,Value::Null),false).is_err());
    }
}

fn update_requests(cases:&mut Cases) {
    let (mut stage,state_tx,mut queue)=mount(state(),false);
    protected(&mut stage,PERMIT);
    stage.click(Role::Button,PERMIT).unwrap();
    stage.pump();
    for label in [CHECK,INSTALL,AUTOMATIC] {protected(&mut stage,label);}
    let check=desktop("insight-update/check",json!({}));
    stage.click(Role::Button,CHECK).unwrap();
    let stale=handle(stage.w(),Intent::Check(check.clone()),false).unwrap();
    stage.click(Role::Button,"Cancel update permission").unwrap();
    assert!(handle(stage.w(),apply(&check,stale["guard"].clone()),false).is_err());
    stage.click(Role::Button,CHECK).unwrap();
    let stale=handle(stage.w(),Intent::Check(check.clone()),false).unwrap();
    let mut changed=state();
    changed.update.as_mut().unwrap().revision="replacement".into();
    state_tx.send_replace(changed.clone());
    assert!(handle(stage.w(),apply(&check,stale["guard"].clone()),false).is_err());
    assert!(queue.try_recv().is_err());
    state_tx.send_replace(state());
    stage.click(Role::Button,"Cancel update permission").unwrap();
    for (name,label,expected) in [
        ("insight/check-updates",CHECK,UpdateCommand::Check),
        ("insight/automatic-updates",AUTOMATIC,UpdateCommand::Automatic(true)),
        ("insight/download-update",INSTALL,UpdateCommand::DownloadAndRestart),
        ("insight-panel/check",CHECK,UpdateCommand::Check),
        ("insight-panel/automatic",AUTOMATIC,UpdateCommand::Automatic(true)),
        ("insight-panel/download",INSTALL,UpdateCommand::DownloadAndRestart),
        ("insight-update/check",CHECK,UpdateCommand::Check),
        ("insight-update/automatic",AUTOMATIC,UpdateCommand::Automatic(true)),
        ("insight-update/download-and-restart",INSTALL,UpdateCommand::DownloadAndRestart),
    ] {
        let args=if label==AUTOMATIC {json!({"on":true})} else {json!({})};
        let call=desktop(name,args);
        assert!(handle(stage.w(),Intent::Check(call.clone()),false).is_err());
        stage.click(Role::Button,label).unwrap();
        let other=if label==CHECK {"insight/download-update"} else {"insight/check-updates"};
        assert!(handle(stage.w(),Intent::Check(desktop(other,json!({}))),false).is_err());
        let checked=handle(stage.w(),Intent::Check(call.clone()),false).unwrap();
        assert_eq!(checked["review"],true);
        assert!(handle(stage.w(),apply(&call,Value::Null),false).is_err());
        assert!(queue.try_recv().is_err());
        let dispatch=apply(&call,checked["guard"].clone());
        let reply=handle(stage.w(),dispatch.clone(),false).unwrap();
        assert_eq!(reply["outcome"]["queued"],true);
        assert_eq!(queue.try_recv().unwrap().accept(&state()),Some(expected));
        assert!(handle(stage.w(),dispatch,false).is_err());
        assert!(queue.try_recv().is_err());
        save(cases,&call,&reply,"no operator permission, different operation, wrong guard and repeated decision");
    }
    // State can also change after the acceptance and before the worker acts.
    stage.click(Role::Button,CHECK).unwrap();
    let checked=handle(stage.w(),Intent::Check(check.clone()),false).unwrap();
    handle(stage.w(),apply(&check,checked["guard"].clone()),false).unwrap();
    assert_eq!(queue.try_recv().unwrap().accept(&changed),None);
}

fn restart_and_markers(cases:&mut Cases) {
    let mut installed=state();
    installed.phase=UpdatePhase::ReadyToRestart;
    let (mut stage,_state,mut queue)=mount(installed,false);
    let requested=Rc::new(Cell::new(0));
    let count=requested.clone();
    let event=stage.w().rt.event_name(information::RESTART_FOR_UPDATE);
    stage.w().listen(event,move |_,_|count.set(count.get()+1));
    stage.click(Role::Button,PERMIT).unwrap();
    stage.pump();
    for label in ["Save and restart",RESTART] {protected(&mut stage,label);}
    let restart=desktop("insight-panel/restart",json!({}));
    assert!(handle(stage.w(),Intent::Check(restart.clone()),false).is_err());
    stage.click(Role::Button,RESTART).unwrap();
    let checked=handle(stage.w(),Intent::Check(restart.clone()),false).unwrap();
    let dispatch=apply(&restart,checked["guard"].clone());
    assert!(handle(stage.w(),dispatch.clone(),true).is_err());
    let reply=handle(stage.w(),dispatch.clone(),false).unwrap();
    assert_eq!(reply["outcome"]["restart_requested"],true);
    assert!(handle(stage.w(),dispatch,false).is_err());
    stage.pump();
    assert_eq!(requested.get(),1);
    assert!(queue.try_recv().is_err());
    save(cases,&restart,&reply,"unprepared, Park and replay refused, synthetic restart listener only");
    let mut disabled=state();
    disabled.checks_enabled=false;
    let (mut stage,_state,mut queue)=mount(disabled,true);
    for member in ["insight-panel/park-waits","insight-panel/checks-disabled"] {
        let marker=desktop(member,json!({}));
        let reply=handle(stage.w(),Intent::Read(marker.clone()),true).unwrap();
        assert_eq!(reply["visible"],true);
        assert!(handle(stage.w(),Intent::Check(marker.clone()),true).is_err());
        assert!(handle(stage.w(),apply(&marker,Value::Null),true).is_err());
        save(cases,&marker,&reply,"display only, Check and Apply rejected");
    }
    assert!(queue.try_recv().is_err());
}

pub(super) async fn exercise(cases:&mut Cases) {
    records_and_history(cases).await;
    update_requests(cases);
    restart_and_markers(cases);
}
