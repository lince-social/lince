//! Run one authorized count change for each native source, then deliver
//! the same payload against a stale incarnation through the actual Cell.
use super::*;
use engine::geist::Emitter;
use lince_content::{NativeEvent,NativeEvents,vocab::Lod,world::ShellEvent};
use lince_wire::{ValuePhase,dynamics::AreaChange};
use lince_workspace::areas::{Areas,Outline,Spec};

mod identity {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/support/karma.rs"));
}

async fn pump<T>(stage:&mut StageDouble,request:impl std::future::Future<Output=T>)->T {
    tokio::pin!(request);
    tokio::time::timeout(Duration::from_secs(20),async {
        loop {
            tokio::select! {
                response=&mut request=>return response,
                _=tokio::time::sleep(Duration::from_millis(1))=>{stage.pump();}
            }
        }
    }).await.expect("Cell response with an active Content mailbox")
}

async fn listen(stage:&mut StageDouble,engine:&engine::Engine,source:&Call,name:&str,subject:&str) {
    let mut draft=json!({"name":format!("Count {name}"),"runtime":"rule","reads":{},
        "actions":[{"call":{"owner":"engine","member":"add-quantity","version":1,
            "subject":subject,"args":{"delta":1.0}}}],"budget_ms":10000});
    if source.member=="area-event" {
        area::trigger(&mut draft,source.clone(),name).unwrap();
    } else {
        let mut graph=json!(nucleus::geist::graph::Graph::direct());
        let mut fields=json!({});
        if name=="value" {
            let axis=json!({"number":{"min":0,"max":1,"unit":"fraction"}});
            fields=json!({"x":axis,"y":axis,"phase":{"text":{"bytes":16}}});
        }
        draft["reads"]["button"]=json!(source);
        graph["trigger"]=json!({"source":"button","event":name,"max_age_ms":5000,"fields":fields});
        draft["runtime"]=json!({"graph":graph});
    }
    let install=serde_json::from_value(json!({"do":"install","draft":draft})).unwrap();
    let saved=pump(stage,engine.geist(None,install)).await.unwrap();
    let enable=serde_json::from_value(json!({"do":"change","binding":saved["binding"],"change":"enable"})).unwrap();
    pump(stage,engine.geist(None,enable)).await.unwrap();
}

async fn committed(stage:&mut StageDouble,previous:Value) -> Value {
    tokio::time::timeout(Duration::from_secs(15),async {
        loop {
            stage.pump();
            let latest=events::latest(stage.w());
            if latest!=previous {
                assert_eq!(latest[0]["status"],"committed","{latest}");
                assert_eq!(latest[0]["effects"],1);
                return latest;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }).await.expect("Mounted event was not delivered")
}

async fn reject(stage:&mut StageDouble,engine:&engine::Engine,emitter:&Emitter,source:&Call,
    name:&str,payload:Value) -> Value {
    let mut stale=handle(stage.w(),Intent::Read(source.clone()),false).unwrap();
    stale["incarnation"]=json!("retired");
    let stale=emitter.capture(source.clone(),stale,name,payload).unwrap();
    let declined=pump(stage,emitter.deliver(engine,stale)).await.unwrap();
    assert!(declined[0]["refused"].is_string(),"{declined}");
    declined
}

async fn count(engine:&engine::Engine,uid:&str,expected:i128) {
    let result=::store::facts::level(&engine.store.pool,uid).await.unwrap();
    assert_eq!(result,nucleus::DecimalValue::from_integer(expected));
}

pub(super) async fn exercise(cases:&mut Cases) {
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[1024.,768.]);
    install(stage.w());
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(identity::engine().await);
    let local=::store::cells::local(&engine.store.pool).await.unwrap().unwrap();
    cell::geist::install(&engine,local.uid,root.path().into()).unwrap();
    let uid=engine.act(engine::actions::Action::CreateRecord {
        slug:None,kind:nucleus::RecordKind::Plain,head:"Count".into(),body:String::new(),quantity:0.,
    },None).await.unwrap().created.unwrap();
    let backend=crate::scene_doc::network::Backend::default();
    backend.attach(tokio::runtime::Handle::current(),&cell::CellRuntime {
        speech:None,commands:Default::default(),engine:engine.clone(),
        store:engine.store.clone(),lanes:Default::default(),wire:Default::default(),
        information:None,fiote:None,
    });
    crate::driver::furnish_room::live::install(stage.w(),backend,root.path());
    let lease=attach(&engine,stage.w().poster(),false).unwrap();
    let emitter=lease.emitter();
    let areas=Areas::of(stage.w());
    area::install(stage.w());
    let region=Pid::generate();
    let member=Pid::generate();
    for (id,pid,name) in [(1,region,"Room"),(2,member,"Chair")] {
        stage.w().add_item(id,name,Rc::new(|_,_,_|{}));
        crate::areas::placed(stage.w(),id,pid);
        stage.place(id,[100.*id as f32,10.],[80.,80.],Lod::Live);
    }
    let spec=Spec::new(Outline::Square);
    areas.insert(stage.w(),1,0,spec.clone());
    stage.w().areas(1,vec![crate::areas::def(&spec,[80.,80.],None)]);
    stage.w().add_item(3,"Event source",Rc::new(|w,_,root|{
        let node=lince_controls::look::button(w,root,"Trigger",|_|{});
        w.part_key(node,"trigger");
        w.rows.handlers.get_mut(&node).unwrap().value=Some((Default::default(),Rc::new(|_,_,_,_|{})));
    }));
    stage.place(3,[400.,10.],[120.,90.],Lod::Live);
    stage.attach();
    stage.pump();
    let id=stage.w().area_id(1,0).unwrap();
    let area_call=area::source(region.ulid(),member.ulid());
    let initial=area::read(stage.w(),&area_call).unwrap();
    assert_eq!(initial["generation"],"0");
    let mut missing=area_call.clone();
    missing.part.clear();
    assert!(area::read(stage.w(),&missing).is_err());
    cases.save("desktop-reads","area-event",json!({"kind":"local membership",
        "generation":initial["generation"],"refusal":"no member selected"}));
    let mut trigger=desktop("event",Value::Null);
    trigger.subject=subject(stage.w(),3).unwrap();
    trigger.part=vec!["key/trigger".into()];
    let node=control::resolve(stage.w(),&trigger).unwrap().node;
    for name in ["activated","pressed","released","cancelled","value"] {
        Box::pin(listen(&mut stage,&engine,&trigger,name,&uid)).await;
    }
    for name in area::EVENTS { Box::pin(listen(&mut stage,&engine,&area_call,name,&uid)).await; }
    let mut total=0;
    for (name,event) in [
        ("activated",NativeEvent::Activated),("pressed",NativeEvent::Pressed),
        ("released",NativeEvent::Released),("pressed",NativeEvent::Pressed),
        ("cancelled",NativeEvent::Cancelled),("value",NativeEvent::Value([0.25,0.5],ValuePhase::Move)),
    ] {
        let previous=events::latest(stage.w());
        let w=stage.w();
        w.pressed=(name=="pressed").then_some((3,node));
        let notification=w.ext::<NativeEvents>().unwrap();
        (notification.0)(w,node,event);
        let observed=committed(&mut stage,previous).await;
        let payload=if name=="value" {json!({"x":0.25,"y":0.5,"phase":"Move"})}else{json!({})};
        let rejected=Box::pin(reject(&mut stage,&engine,&emitter,&trigger,name,payload)).await;
        total+=1;
        count(&engine,&uid,total).await;
        if name!="pressed" || total==2 {
            cases.save("desktop-events",name,json!({"kind":"Content event","count":total,
                "digest":nucleus::json::sha256_hex(&observed).unwrap(),"refusal":rejected[0]["refused"]}));
        }
    }
    for (tick,inside,name) in [(1,true,"entered"),(2,false,"left")] {
        let previous=events::latest(stage.w());
        let mut change=AreaChange{tick,..Default::default()};
        if inside {change.entered=Box::new([id]);} else {change.left=Box::new([id]);}
        stage.w().shell_event(&ShellEvent::AreaCrossing{item:2,change});
        let observed=committed(&mut stage,previous).await;
        let current=area::read(stage.w(),&area_call).unwrap();
        assert_eq!(current["inside"],inside);
        let payload=json!({"member":member.ulid(),"inside":inside,
            "generation":current["generation"],"tick":tick.to_string()});
        let rejected=Box::pin(reject(&mut stage,&engine,&emitter,&area_call,name,payload)).await;
        total+=1;
        count(&engine,&uid,total).await;
        cases.save("area-events",name,json!({"kind":"committed crossing","count":total,
            "digest":nucleus::json::sha256_hex(&observed).unwrap(),"refusal":rejected[0]["refused"]}));
    }
}
