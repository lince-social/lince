//! Drive the Content handler selected by a discovered part. Only events
//! received by the mounted callbacks or actual field state count here.
use super::*;
use lince_content::{drag::{DragEnd,DragOffer},held::Held,rows::Action,vocab::Lod};
use lince_controls::look;
use std::cell::RefCell;

fn control(member:&str,part:&str,owner:&str,args:Value) -> Call {
    let mut call=desktop(member,args);
    call.subject=owner.into();
    call.part=vec![format!("key/{part}")];
    call
}

fn guarded(w:&mut World,call:&Call) -> Value {
    let check=handle(w,Intent::Check(call.clone()),false).unwrap();
    let mut absent=call.clone();
    absent.part=vec!["key/retired".into()];
    assert!(handle(w,Intent::Check(absent),false).is_err());
    assert!(handle(w,apply(call,json!("expired")),false).is_err());
    let reply=handle(w,apply(call,check["guard"].clone()),false).unwrap();
    assert_eq!(reply["outcome"]["applied"],true);
    reply["outcome"]["readback"].clone()
}

fn observe(cases:&mut Cases,family:&str,member:&str,observed:&Value,refusal:&str) {
    cases.save(family,member,json!({"kind":"mounted Content","refusal":refusal,
        "digest":nucleus::json::sha256_hex(observed).unwrap()}));
}

pub(super) fn exercise(cases:&mut Cases) {
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[1024.,768.]);
    install(stage.w());
    let captured=Rc::new(RefCell::new(Vec::<Value>::new()));
    let registered=captured.clone();
    let id=stage.w().register_action(Rc::new(move |_,_,args| registered.borrow_mut().push(json!(args))));
    let events=captured.clone();
    stage.w().add_item(1,"Instrument",Rc::new(move |w,_,root|{
        let log=events.clone();
        let node=look::button(w,root,"Instrument",move |_|log.borrow_mut().push(json!("activate")));
        w.part_key(node,"button");
        for (key,action) in [("registered",id),("lost",u32::MAX)] {
            let target=look::button(w,root,key,|_|panic!("Expected the registered callback"));
            w.on_click(target,Action::Id(action,[8,5]));
            w.part_key(target,key);
        }
        let field=look::input(w,root,Default::default(),"Entry","",32);
        w.part_key(field,"entry");
        let log=events.clone();
        w.fields.get_mut(&field).unwrap().on_submit=Some(Action::Fn(Rc::new(move |_,_|{
            log.borrow_mut().push(json!("submit"));
        })));
        let log=events.clone();
        w.on_paste(field,&["application/test"],move |_,_,mime,data|{
            log.borrow_mut().push(json!([mime,data.as_ref()]));
        });
        let log=events.clone();
        w.drag_out(node,Rc::new(|_,_|Some(DragOffer::text("private"))),Some(Rc::new(move |_,_,end|{
            let DragEnd::Canvas(at)=end else {panic!("Missing canvas drop")};
            log.borrow_mut().push(json!([at.output,at.world]));
        })));
        let log=events.clone();
        w.on_held(node,Rc::new(move |_,_,event|{
            log.borrow_mut().push(match event {
                Held::Begin{point}=>json!(point),Held::Move{travel}=>json!(travel),Held::End{released}=>json!(released),
            });
        }));
        let h=w.rows.handlers.get_mut(&node).unwrap();
        let log=events.clone();
        h.text=Some(Rc::new(move |_,_,text|{log.borrow_mut().push(json!(text));true}));
        let log=events.clone();
        h.key=Some(Rc::new(move |_,_,key,repeat|{log.borrow_mut().push(json!([key,repeat]));true}));
        let log=events.clone();
        h.press=Some(Rc::new(move |_,_,at,clicks,_|log.borrow_mut().push(json!([at,clicks]))));
        let log=events.clone();
        h.wheel=Some(Rc::new(move |_,_,steps|log.borrow_mut().push(json!(steps))));
        let log=events.clone();
        h.hover=Some(Rc::new(move |_,_,inside|log.borrow_mut().push(json!(inside))));
        let log=events.clone();
        h.value=Some((Default::default(),Rc::new(move |_,_,v,phase|
            log.borrow_mut().push(json!([v,format!("{phase:?}")])))));
    }));
    stage.place(1,[0.,0.],[480.,380.],Lod::Live);
    stage.attach();
    let w=stage.w();
    let uid=subject(w,1).unwrap();
    let mut reading=desktop("item",Value::Null);
    reading.subject=uid.clone();
    let item=handle(w,Intent::Read(reading.clone()),false).unwrap();
    assert_eq!(item["uid"],uid);
    assert_eq!(item["mounted"],true);
    reading.subject="retired".into();
    assert!(handle(w,Intent::Read(reading),false).is_err());
    observe(cases,"desktop-reads","item",&item,"retired item");
    let mut event=control("event","button",&uid,Value::Null);
    let source=handle(w,Intent::Read(event.clone()),false).unwrap();
    assert_eq!(source["events"],json!(["activated","pressed","released","cancelled","value"]));
    event.part.clear();
    assert!(handle(w,Intent::Read(event),false).is_err());
    observe(cases,"desktop-reads","event",&source,"missing event source part");
    let mut inspect=control("control","entry",&uid,Value::Null);
    let field=handle(w,Intent::Read(inspect.clone()),false).unwrap();
    assert_eq!(field["name"],"Entry");
    inspect.version=2;
    assert!(handle(w,Intent::Read(inspect),false).is_err());
    observe(cases,"desktop-reads","control",&field,"incompatible part version");
    for (member,args,expected) in [
        ("focus",Value::Null,json!(true)),
        ("replace",json!({"text":"a"}),json!("a")),
        ("insert",json!({"text":"b"}),json!("ab")),
    ] {
        let call=control(member,"entry",&uid,args);
        let state=guarded(w,&call);
        assert_eq!(state[if member=="focus"{"focused"}else{"value"}],expected);
        observe(cases,"controls",member,&state,"retired part and changed guard");
    }
    captured.borrow_mut().clear();
    for (member,args,expected) in [
        ("activate",Value::Null,json!(["activate"])),
        ("submit",Value::Null,json!(["submit"])),
        ("press",json!({"point":[5,7],"clicks":2}),json!([[[5.,7.],2]])),
        ("hover",json!({"inside":true}),json!([true])),
        ("text",json!({"text":"value"}),json!(["value"])),
        ("key",json!({"symbol":65}),json!([[65,false]])),
        ("paste",json!({"mime":"application/test","bytes":[17,23]}),json!([["application/test",[17,23]]])),
        ("wheel",json!({"steps":[1,-2]}),json!([[1.,-2.]])),
        ("set",json!({"fraction":[0.25,0.5]}),json!([[[0.25,0.5],"Begin"],[[0.25,0.5],"Move"],[[0.25,0.5],"End"]])),
        ("hold",json!({"point":[2,4],"travel":[7,9]}),json!([[2.,4.],[7.,9.],true])),
        ("drop",json!({"world":[25,35],"output":0}),json!([[0,[25.,35.]]])),
    ] {
        let part=if matches!(member,"submit"|"paste"){"entry"}else{"button"};
        let call=control(member,part,&uid,args);
        guarded(w,&call);
        let delivered=json!(captured.take());
        assert_eq!(delivered,expected,"Wrong native callback for {member}");
        if member=="activate" {
            guarded(w,&control("activate","registered",&uid,Value::Null));
            let registered=json!(captured.take());
            assert_eq!(registered,json!([[8,5]]));
            let lost=control("activate","lost",&uid,Value::Null);
            let checked=handle(w,Intent::Check(lost.clone()),false).unwrap();
            assert!(handle(w,apply(&lost,checked["guard"].clone()),false).is_err());
            assert!(captured.borrow().is_empty());
            cases.save("controls",member,json!({"kind":"mounted Content",
                "digest":nucleus::json::sha256_hex(&json!([delivered,registered])).unwrap(),
                "refusal":"unknown registration and changed guard",
                "operations":{
                    "Fn":{"digest":nucleus::json::sha256_hex(&delivered).unwrap(),"refusal":"retired part and changed guard"},
                    "Id":{"digest":nucleus::json::sha256_hex(&registered).unwrap(),"refusal":"unknown registration and changed guard"}
                }
            }));
        } else {
            observe(cases,"controls",member,&delivered,"retired part and changed guard");
        }
    }
}
