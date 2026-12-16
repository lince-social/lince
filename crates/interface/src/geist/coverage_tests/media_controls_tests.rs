//! Mounted panels send real typed requests to the native outbox. A detached
//! consumer supplies generated replies. No adapter, account or device exists.
use super::*;
use lince_content::{
    bus::{Body,Envelope,Progress,Receipt,Reply,Request as Bus},
    media::MediaSource,rows::Role,vocab::Lod,
};
use lince_media_components::{self as panels, calls, speech, video};
use std::sync::mpsc;
mod calls_tests;
mod permission_tests;

const ITEM:ItemId = 71;

fn stage() -> StageDouble {
    let (content,block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content,block,[1200.,1400.]);
    install(d.w());
    d
}

fn mount(d:&mut StageDouble) {
    d.place(ITEM,[0.,0.],[1100.,1340.],Lod::Live);
    d.attach();
    d.pump();
}

fn done(w:&mut World,id:u64,reply:Option<Reply>) {
    w.apply_envelope(&Envelope {stamp:0,body:Body::Receipt(Receipt::Done{id,result:Ok(reply)})});
    w.flush();
}

fn active(w:&mut World,id:u64,reply:Reply) {
    w.apply_envelope(&Envelope {stamp:0,body:Body::Progress{id,
        progress:Progress{partial:Some(reply),..Default::default()}}});
    w.flush();
}

fn queued(w:&mut World,prefix:&str,expected:&Value) -> u64 {
    let mut runs = w.store.out.drain(..).filter_map(|r| match r {
        Bus::Run {id,spec,..} => Some((id,spec)), _ => None,
    });
    let (id,spec) = runs.next().expect("Missing native run");
    assert!(runs.next().is_none(),"Duplicate media operation");
    let body:Value = serde_json::from_str(spec.strip_prefix(prefix).unwrap()).unwrap();
    assert_eq!(&body,expected);
    id
}

fn operation(w:&World,family:&str,name:&str,args:Value) -> Call {
    Call {subject:subject(w,ITEM).unwrap(),..desktop(&format!("{family}/{name}"),args)}
}

fn refuse(w:&mut World,family:&str,name:&str,args:Value) {
    let call = operation(w,family,name,args);
    assert!(handle(w,Intent::Check(call),true).is_err(),"{family}/{name}");
}

fn submit(cases:&mut Cases,w:&mut World,family:&str,name:&str,args:Value) -> Value {
    let call = operation(w,family,name,args);
    let before = w.store.out.len();
    let checked = handle(w,Intent::Check(call.clone()),true)
        .unwrap_or_else(|e| panic!("{} application rejected. {e}",call.member));
    assert_eq!(checked["review"],true);
    let guard = &checked["guard"];
    let mut changed = call.clone();
    changed.args = json!({"Unknown":false});
    assert!(handle(w,apply(&changed,guard.clone()),true).is_err());
    assert!(handle(w,apply(&call,json!("superseded")),true).is_err());
    if checked["live_permission"]==true {
        let binding = Revision {uid:"mounted".into(),revision:1};
        assert!(handle(w,Intent::Check(call.clone()),false).is_err());
        assert!(handle(w,apply(&call,guard.clone()),true).is_err());
        let proposal = json!({"binding":binding,"ticket":"pending","status":"proposed",
            "expires_at_ms":i64::MAX,"guards":[guard],"decision":{"actions":[[call,true]]},
            "children":[{"key":"private","payload":nucleus::json::sha256_hex(&call).unwrap()}]});
        assert!(media_controls::permit(w,&call,binding.clone(),"other-ticket".into(),&proposal).is_err());
        assert!(handle(w,apply(&call,guard.clone()),true).is_err());
        media_controls::permit(w,&call,binding.clone(),"pending".into(),&proposal).unwrap();
        media_controls::revoke(w);
        assert!(handle(w,apply(&call,guard.clone()),true).is_err());
        media_controls::permit(w,&call,binding,"pending".into(),&proposal).unwrap();
    }
    assert_eq!(w.store.out.len(),before);
    let reply = handle(w,apply(&call,guard.clone()),true).unwrap();
    assert!(handle(w,apply(&call,guard.clone()),true).is_err());
    let outcome = &reply["outcome"];
    assert_eq!(outcome["queued"],true);
    assert_eq!(outcome["member"],call.member);
    assert!(outcome["revision"].as_u64().unwrap()>0);
    cases.save(family,name,json!({
        "kind":"mounted media control", "receipt":nucleus::json::sha256_hex(&(call,outcome)).unwrap(),
        "queued":true,"review":true,"live_permission":checked["live_permission"],
        "refusal":"Changed arguments, unreviewed or stale revisions left the native queue unchanged"
    }));
    outcome.clone()
}

fn send(cases:&mut Cases,w:&mut World,family:&str,name:&str,args:Value) -> u64 {
    submit(cases,w,family,name,args.clone());
    let expected = if family=="speech" { json!({"Speech":args}) } else { args };
    queued(w,panels::PREFIX,&expected)
}

fn recorder(cases:&mut Cases) {
    let mut d = stage();
    let path = "recordings/tone.wav";
    let scope = d.w().kept_scope(ITEM);
    let panel = d.w().within(scope,|w| panels::recorder::Panel::new(w,ITEM,Default::default()));
    d.w().add_item(ITEM,"Recorder",panel.builder());
    mount(&mut d);
    let w = d.w();
    let library = || Some(Reply::new(panels::Library {
        paths:vec![path.into()],selected:Some(path.into()),message:"Recordings refreshed".into(),
    }));
    let id = queued(w,panels::PREFIX,&json!("Library"));
    done(w,id,library());
    let family = "media-request";
    let id = send(cases,w,family,"Library",json!("Library"));
    done(w,id,library());
    assert_eq!(w.peek(panel.settings).unwrap().selected,path);
    refuse(w,family,"Record",json!({"Record":{"name":"test"}}));
    let id = send(cases,w,family,"Record",json!({"Record":{"name":"tone","microphone":"test mic"}}));
    refuse(w,family,"Record",json!({"Record":{"name":"two","microphone":"test mic"}}));
    done(w,id,library());
    refuse(w,family,"Preview",json!({"Preview":{"path":path,"effects":null,"gain":2}}));
    let id = send(cases,w,family,"Preview",json!({"Preview":{"path":path,"effects":null,"gain":0.5}}));
    done(w,id,None);
    let effect = json!({"enabled":true,"distortion":"Fuzz","drive":0.5,"tone":0.5,
        "crush":0.5,"mix":0.25,"level":0.5});
    refuse(w,family,"Apply",json!({"Apply":{"path":"recordings/else.wav","effects":effect}}));
    let id = send(cases,w,family,"Apply",json!({"Apply":{"path":path,"effects":effect}}));
    done(w,id,library());
}

fn capture(cases:&mut Cases) {
    let mut d = stage();
    let dir = tempfile::tempdir().unwrap();
    let w = d.w();
    install_store(w,dir.path());
    let (_inbox,adder) = crate::adding::Ext::new(None,0,Pid::generate(),None).unwrap();
    let placing = w.ext::<Placing>().unwrap();
    w.set_ext(Rc::new(Placing {
        workspace:placing.workspace.clone(), components:placing.components.clone(),
        adder:Some(adder),canvas:Default::default(),view:0,sands:Default::default(),
    }));
    crate::media::hand::declare(w,ITEM,"Hand camera");
    mount(&mut d);
    let w = d.w();
    w.store.out.clear();
    let id = send(cases,w,"media-request","Cameras",json!("Cameras"));
    done(w,id,Some(Reply::new(vec![(0u32,"Test camera".to_owned())])));
    refuse(w,"media-request","Camera",json!({"Camera":5}));
    let id = send(cases,w,"media-request","Camera",json!({"Camera":0}));
    done(w,id,None);
}

fn resource(cases:&mut Cases) {
    let mut d = stage();
    let data = json!({"uri":"https://example.invalid/one.png","media_type":"image/png"}).to_string();
    let shown = data.clone();
    d.w().add_item(ITEM,"Image",Rc::new(move |w,_,root| crate::media::embedded::show(w,root,&shown)));
    mount(&mut d);
    let w = d.w();
    let id = queued(w,panels::PREFIX,&json!({"Resource":{"json":data,"download":false}}));
    done(w,id,None);
    refuse(w,"media-request","Resource",json!({"Resource":{"json":"{}","download":true}}));
    let id = send(cases,w,"media-request","Resource",json!({"Resource":{"json":data,"download":true}}));
    done(w,id,None);
}

pub(super) fn exercise(cases:&mut Cases) {
    recorder(cases);
    capture(cases);
    resource(cases);
    calls_tests::playback(cases);
    calls_tests::voice(cases);
    calls_tests::conference(cases);
}
