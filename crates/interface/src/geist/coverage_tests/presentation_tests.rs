//! Recover the actual shell request emitted by Content. Compare to the
//! independent native wire shape without opening a real application window.
use super::*;
use lince_wire::{Placed, ShellRequest as Shell, screen::{CameraOp,ScreenPin,Visible}};

fn deliver(stage:&mut StageDouble,cases:&mut Cases,family:&str,member:&str,subject:&str,
    args:Value,expected:Shell)
{
    let mut call=desktop(&if family=="selection"{member.to_owned()}else{format!("{family}/{member}")},args);
    call.subject=subject.into();
    let check=handle(stage.w(),Intent::Check(call.clone()),false).unwrap();
    assert!(handle(stage.w(),apply(&call,json!("invalid")),false).is_err());
    stage.pump();
    stage.shell.clear();
    let result=handle(stage.w(),apply(&call,check["guard"].clone()),false).unwrap();
    assert_eq!(result["outcome"]["queued"],true);
    stage.pump();
    let observed=stage.shell.iter().filter(|event|
        std::mem::discriminant(*event)==std::mem::discriminant(&expected)).collect::<Vec<_>>();
    assert_eq!(observed.len(),1,"{member}: {:?}",stage.shell);
    // ShellRequest contains opaque callbacks in other variants, so it does
    // not implement Serialize or PartialEq. Compare the full variant and
    // scalar fields for the strictly data-only requests exercised here.
    let wire=format!("{:?}",observed[0]);
    assert_eq!(wire,format!("{expected:?}"));
    cases.save(family,member,json!({"kind":"Content to Stage","queued":true,
        "receipt":nucleus::json::sha256_hex(&wire).unwrap(),"refusal":"wrong subject guard"}));
}

pub(super) fn exercise(stage:&mut StageDouble,cases:&mut Cases) {
    let w=stage.w();
    let model=workspace::model(w).unwrap();
    let windows=vec![(7,Arc::<str>::from("Example"))];
    windows_changed(w,&windows);
    w.set(model.windows,windows);
    let window=presentation::uid(w,7).unwrap();
    let uid=subject(w,1).unwrap();
    let mut inspect=desktop("window",Value::Null);
    inspect.subject=window.clone();
    let row=handle(w,Intent::Read(inspect.clone()),false).unwrap();
    assert_eq!(row["uid"],window);
    assert_eq!(row["title"],"Example");
    inspect.subject="removed".into();
    assert!(handle(w,Intent::Read(inspect),false).is_err());
    cases.save("desktop-reads","window",json!({"kind":"window identity",
        "receipt":nucleus::json::sha256_hex(&row).unwrap(),"refusal":"window removed"}));
    let state=handle(w,Intent::Read(desktop("workspace",Value::Null)),false).unwrap();
    assert_eq!(state["windows"],json!([row]));
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut empty=StageDouble::new(content,block,[1024.,768.]);
    assert!(handle(empty.w(),Intent::Read(desktop("workspace",Value::Null)),false).is_err());
    cases.save("desktop-reads","workspace",json!({"kind":"published workspace",
        "receipt":nucleus::json::sha256_hex(&state).unwrap(),"refusal":"workspace unavailable"}));
    deliver(stage,cases,"selection","select","",json!([uid]),Shell::Select{items:vec![1]});
    let anchor=[0.25,0.5];
    let offset=[4.,8.];
    for (member,args,expected) in [
        ("activate",Value::Null,Shell::Activate{target:Placed::Item(1)}),
        ("close",Value::Null,Shell::CloseWindows{windows:vec![7]}),
        ("mount",json!({"turn":1}),Shell::MountWindow{window:7,turn:Some(1)}),
        ("tile",json!({"members":[window]}),Shell::JoinTile{members:vec![Placed::Window(7)],into:Placed::Item(1)}),
        ("show",json!({"visible":true}),Shell::Visible{item:1,visible:Visible::Shown(true)}),
        ("pin",json!({"anchor":anchor,"offset":offset,"scale":1.5}),
            Shell::Pin{item:1,pin:Some(ScreenPin{anchor,offset,scale:1.5})}),
        ("unpin",Value::Null,Shell::Pin{item:1,pin:None}),
        ("pin-to-window",json!({"window":window,"anchor":anchor,"offset":offset}),
            Shell::PinToWindow{item:1,window:7,anchor,offset}),
        ("layer",json!({"index":3}),Shell::Layer{item:1,layer:3}),
        ("edit",json!({"on":true}),Shell::SetEditMode(true)),
    ] {
        let key=if matches!(member,"close"|"mount"){&window}else{&uid};
        deliver(stage,cases,"presentation",member,key,args,expected);
    }
    for (member,args,op) in [
        ("recenter",Value::Null,CameraOp::Recenter),
        ("zoom",json!({"factor":1.5}),CameraOp::Zoom(1.5)),
        ("zoom-to",json!({"value":2.}),CameraOp::ZoomTo(2.)),
        ("reset-zoom",Value::Null,CameraOp::ResetZoom),
        ("bring-here",Value::Null,CameraOp::BringHere),
        ("frame",json!({"rect":[3.,4.,55.,64.],"margin":5.,"max_zoom":1.}),
            CameraOp::Frame{rect:[3.,4.,55.,64.],margin:5.,max_zoom:1.}),
    ] {
        deliver(stage,cases,"presentation",member,&uid,args,Shell::Camera{item:1,op});
    }
}
