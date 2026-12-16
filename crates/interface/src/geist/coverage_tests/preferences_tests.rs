//! Mount the same editors, retain their exact native Change and stop before
//! it can edit the owner's settings, start a program or control a session.
use super::*;
use lince_content::{rows::Role,vocab::Lod};
use lince_desktop_settings::{
    Desktop as Editor, commands as rows, model::{self,Change,Setting as NativeSetting},
    opening::model as rules,
};
use std::cell::{Cell,RefCell};

const ITEM:ItemId=73;
const PREPARE:&str="Prepare for one behavior review";
const PREF:&str="desktop-preferences";
const OPEN:&str="desktop-opening";
const SESSION:&str="desktop-session";

struct Desk {
    stage:StageDouble,
    page:Editor,
    changes:Rc<RefCell<Vec<Change>>>,
    _root:tempfile::TempDir,
}

impl Desk {
    fn new()->Self {
        let root=tempfile::tempdir().unwrap();
        let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage=StageDouble::new(content,block,[1400.,1500.]);
        install_store(stage.w(),root.path());
        let changes=Rc::new(RefCell::new(Vec::new()));
        let out=changes.clone();
        let page=Editor::install(stage.w(),Rc::new(move |_,change|out.borrow_mut().push(change)));
        preferences::install(stage.w(),&page);
        Self{stage,page,changes,_root:root}
    }

    fn submit(&mut self,cases:&mut Cases,family:&str,member:&str,args:Value,expected:Option<Change>) {
        let w=self.stage.w();
        let call=desktop(&format!("{family}/{member}"),args);
        if family==SESSION || matches!(member,"probe"|"reapply"|"tablet"|"forget-tablet"|"display") {
            assert!(handle(w,Intent::Check(call.clone()),false).is_err());
        }
        let check=handle(w,Intent::Check(call.clone()),true)
            .unwrap_or_else(|e|panic!("{} check: {e}",call.member));
        assert_eq!(check["review"],true);
        let guard=check["guard"].clone();
        assert!(guard.is_string());
        let mut forged=call.clone();
        forged.args["op"]=json!(member);
        assert!(handle(w,apply(&forged,guard.clone()),true).is_err());
        let mut expired=apply(&call,guard.clone());
        if let Intent::Apply{expires_at_ms,..}=&mut expired {*expires_at_ms=0;}
        assert!(handle(w,expired,true).is_err());
        assert!(handle(w,apply(&call,json!("other")),true).is_err());
        assert!(self.changes.borrow().is_empty());
        let reply=handle(w,apply(&call,guard.clone()),true).unwrap();
        assert!(handle(w,apply(&call,guard),true).is_err());
        assert_eq!(reply["outcome"]["member"],call.member);
        assert_eq!(reply["outcome"]["queued"],true);
        assert_eq!(self.changes.take(),expected.into_iter().collect::<Vec<_>>());
        assert!(!serde_json::to_string(&(&call,&reply,&check)).unwrap().contains("local-only"));
        cases.save(family,member,json!({
            "kind":"native desktop settings request","queued":true,"review":true,
            "receipt":nucleus::json::sha256_hex(&(&call,&reply)).unwrap(),
            "refusal":"An altered operation, expired decision and replay left the native queue unchanged"
        }));
    }

    fn bad(&mut self,family:&str,member:&str,args:Value) {
        let call=desktop(&format!("{family}/{member}"),args);
        assert!(handle(self.stage.w(),Intent::Check(call),true).is_err(),"{family}/{member}");
        assert!(self.changes.borrow().is_empty());
    }
}

fn settings(d:&mut Desk,cases:&mut Cases) {
    let screen=model::DisplayRow{name:"Display".into(),choice:Default::default(),live:Some((1920,1080,60000,1.))};
    d.page.set_displays(d.stage.w(),vec![screen]);
    let device=model::Tablet{device:"pad".into(),output:None,calibration:None,buttons:vec![]};
    d.page.set_tablets(d.stage.w(),vec![device]);
    d.bad(PREF,"pointer",json!({"acceleration":1.5}));
    d.bad(PREF,"keyboard",json!({"layout":"/invalid","variant":"","options":"","repeat_rate":10,"repeat_delay_ms":450}));
    d.bad(PREF,"overview",json!({"hover_delay_ms":90,"edge_scroll":30}));
    d.bad(PREF,"gestures",json!({"enabled":true,"sensitivity":100,"threshold":4096}));
    d.bad(PREF,"forget-tablet",json!({"device":"absent"}));
    d.bad(PREF,"tablet",json!({"device":"pad","buttons":[[331,332],[331,333]]}));
    d.bad(PREF,"display",json!({"name":"Display","scale":0.1}));
    d.bad(PREF,"display",json!({"name":"Removed","scale":1.5}));
    let call=desktop("desktop-preferences/focus",json!({"click":true,"pointer_follow":true,"warp":false}));
    let guard=handle(d.stage.w(),Intent::Check(call.clone()),true).unwrap()["guard"].clone();
    d.stage.w().set(d.page.shared().focus.form.flags[1],1);
    assert!(handle(d.stage.w(),apply(&call,guard),true).is_err());
    let settings=[
        ("focus",call.args,Change::Focus(model::Focus{click:true,pointer_follow:true,warp:false})),
        ("keyboard",json!({"layout":"us","variant":"","options":"","repeat_rate":24,"repeat_delay_ms":400}),
            Change::Keyboard(model::Keyboard{layout:"us".into(),variant:"".into(),options:"".into(),repeat_rate:24,repeat_delay_ms:400})),
        ("pointer",json!({"natural_scroll":false,"tap":true,"acceleration":0.5}),
            Change::Pointer(model::Pointer{tap:Some(true),natural_scroll:Some(false),left_handed:None,acceleration:Some(0.5)})),
        ("overview",json!({"hover_delay_ms":225,"edge_scroll":20}),
            Change::Overview(model::Overview{hover_delay_ms:225,edge_scroll:20})),
        ("gestures",json!({"enabled":true,"sensitivity":150,"threshold":80}),
            Change::Gestures(model::Gestures{enabled:true,sensitivity:150,threshold:80})),
        ("tablet",json!({"device":"pad","output":"Display","buttons":[[331,332]]}),
            Change::Tablet(model::Tablet{device:"pad".into(),output:Some("Display".into()),calibration:None,buttons:vec![(331,332)]})),
        ("forget-tablet",json!({"device":"pad"}),Change::ForgetTablet("pad".into())),
        ("display",json!({"name":"Display","position":[1280,0],"magnification":1.25}),
            Change::Display{name:"Display".into(),choice:model::DisplayChoice{position:Some([1280,0]),
                magnification:Some(1.25),..Default::default()}}),
        ("reload",Value::Null,Change::Reload),
    ];
    for (name,args,change) in settings {d.submit(cases,PREF,name,args,Some(change));}
}

fn command(cases:&mut Cases,external:bool) {
    let mut d=Desk::new();
    let shared=d.page.shared().clone();
    let old=model::Command{program:"".into(),directory:"".into(),arguments:vec![],allow_when_locked:false};
    let (id,member,editing,section)=if external {
        d.page.set_external(d.stage.w(),vec![model::ExternalRow{id:"volume-up".into(),label:"Volume".into(),
            lockable:true,built_in:false,command:old}]);
        ("volume-up","external",shared.editing_external,model::Section::External)
    } else {
        d.page.set_programs(d.stage.w(),vec![model::ProgramRow{id:"terminal".into(),label:"Terminal".into(),
            fallback:"Empty".into(),command:old}]);
        ("terminal","program",shared.editing_program,model::Section::Programs)
    };
    let value=model::Command{program:"local-only".into(),directory:"".into(),
        arguments:vec!["one argument".into()],allow_when_locked:false};
    let draft=if external {shared.external.get(id)} else {shared.programs.get(id)}.unwrap();
    draft.form.load(d.stage.w(),&value.draft());
    d.stage.w().set(shared.open[section.index()],true);
    d.stage.w().set(editing,id.into());
    d.stage.w().add_item(ITEM,"Preferences",Rc::new(move |w,_,root|{
        if external {rows::external(w,root,&shared);} else {rows::programs(w,root,&shared);}
    }));
    d.stage.place(ITEM,[0.,0.],[1360.,1440.],Lod::Live);
    d.stage.attach();
    d.stage.pump();
    let prepare=d.stage.find(Role::Button,PREPARE).unwrap();
    assert!(control::catalog(d.stage.w(),ITEM).unwrap().iter().all(|p|p.node!=prepare));
    let args=json!({"id":id});
    d.bad(PREF,member,args.clone());
    d.stage.click(Role::Button,PREPARE).unwrap();
    d.bad(PREF,member,json!({"id":id,"program":"replace"}));
    let call=desktop(&format!("{PREF}/{member}"),args.clone());
    let check=handle(d.stage.w(),Intent::Check(call.clone()),true).unwrap();
    let status=handle(d.stage.w(),Intent::Read(desktop("workspace",Value::Null)),true).unwrap();
    assert!(!status.to_string().contains("local-only"));
    d.stage.w().set(draft.form.texts[0],"altered".into());
    assert!(handle(d.stage.w(),apply(&call,check["guard"].clone()),true).is_err());
    draft.form.load(d.stage.w(),&value.draft());
    d.stage.pump();
    d.stage.click(Role::Button,PREPARE).unwrap();
    assert!(handle(d.stage.w(),apply(&call,check["guard"].clone()),true).is_err());
    let native=if external {Change::External{id:id.into(),command:value}} else {Change::Program{id:id.into(),command:value}};
    d.submit(cases,PREF,member,args.clone(),Some(native));
    d.bad(PREF,member,args);
}

fn opening(d:&mut Desk,cases:&mut Cases) {
    use rules::Ask;
    let current=|revision|rules::Rules{listed:vec![rules::RuleRow{
        uid:"rule".into(),title:"Synthetic opening".into(),
        state:rules::RuleState::Rule{revision,rule:rules::Rule::starting(0,"Example")},
    }],unlisted:vec![]};
    d.page.set_opening_rules(d.stage.w(),current(4));
    d.bad(OPEN,"save-order",json!({"order":["rule","rule"]}));
    d.bad(OPEN,"open-record",json!({"uid":"missing"}));
    d.bad(OPEN,"probe",Value::Null);
    d.bad(OPEN,"save",json!({"name":"Bad","enabled":true,"base":0,"match_all":true,"conditions":[]}));
    let call=desktop("desktop-opening/enable",json!({"uid":"rule","enabled":false}));
    let before=handle(d.stage.w(),Intent::Check(call.clone()),true).unwrap();
    d.page.set_opening_rules(d.stage.w(),current(5));
    assert!(handle(d.stage.w(),apply(&call,before["guard"].clone()),true).is_err());
    let w=d.stage.w();
    let model=workspace::model(w).unwrap();
    let windows=vec![(7,"Sample".into())];
    presentation::windows_changed(w,&windows);
    w.set(model.windows,windows);
    w.set(model.selection_windows,vec![7]);
    let asks=[
        ("save-order",json!({"order":["rule"]}),Ask::SaveOrder(vec!["rule".into()])),
        ("reload-order",Value::Null,Ask::ReloadOrder),
        ("refresh",Value::Null,Ask::Refresh),
        ("enable",call.args,Ask::Enable{uid:"rule".into(),enabled:false}),
        ("open-record",json!({"uid":"rule"}),Ask::OpenRecord("rule".into())),
        ("probe",Value::Null,Ask::Probe),
        ("reapply",Value::Null,Ask::Reapply),
        ("choices",Value::Null,Ask::Choices),
        ("save",json!({"uid":"rule","name":"Test","enabled":true,"match_all":true,"conditions":[[0,"Sample"]],"base":5}),
            Ask::Save{uid:Some("rule".into()),name:"Test".into(),base:5,rule:rules::Rule::starting(0,"Sample")}),
    ];
    for (name,args,ask) in asks {d.submit(cases,OPEN,name,args,Some(Change::Opening(ask)));}
    d.submit(cases,PREF,"opening",json!({"ask":{"op":"choices"}}),Some(Change::Opening(Ask::Choices)));
}

fn session(d:&mut Desk,cases:&mut Cases) {
    use crate::media::capture;
    let revocations=Rc::new(Cell::new(0));
    let recorded=revocations.clone();
    let status=d.stage.w().signal(Arc::from("One helper"));
    d.stage.w().set_ext(Rc::new(lince_component_hosts::ParkAutomation{
        status,revoke:Rc::new(move ||recorded.set(recorded.get()+1)),
    }));
    let call=desktop("desktop-session/revoke-automation",Value::Null);
    let before=handle(d.stage.w(),Intent::Check(call.clone()),true).unwrap();
    d.stage.w().set(status,"Two helpers".into());
    assert!(handle(d.stage.w(),apply(&call,before["guard"].clone()),true).is_err());
    assert_eq!(revocations.get(),0);
    d.submit(cases,SESSION,"revoke-automation",Value::Null,None);
    assert_eq!(revocations.get(),1);
    capture::install(d.stage.w());
    let args=json!({"session":12,"client":4});
    d.bad(SESSION,"stop-capture",args.clone());
    let target=capture::Session{id:12,client:4,label:"local-only".into()};
    capture::publish(d.stage.w(),vec![target.clone()]);
    let status=preferences::read(d.stage.w());
    assert_eq!(status["captures"],json!([args]));
    assert!(!status.to_string().contains("local-only"));
    let stopped=Rc::new(RefCell::new(Vec::new()));
    let out=stopped.clone();
    d.stage.w().set_ext(Rc::new(capture::Stop(Rc::new(move |_,job|{
        out.borrow_mut().push(job.stopped().expect("Only a native Stop is allowed"));Ok(())
    }))));
    let call=desktop("desktop-session/stop-capture",args.clone());
    let check=handle(d.stage.w(),Intent::Check(call.clone()),true).unwrap();
    capture::publish(d.stage.w(),vec![capture::Session{client:5,..target.clone()}]);
    assert!(handle(d.stage.w(),apply(&call,check["guard"].clone()),true).is_err());
    assert!(stopped.borrow().is_empty());
    capture::publish(d.stage.w(),vec![target.clone()]);
    d.submit(cases,SESSION,"stop-capture",args,None);
    assert_eq!(stopped.take(),vec![target]);
}

pub(super) fn exercise(cases:&mut Cases) {
    let mut d=Desk::new();
    settings(&mut d,cases);
    opening(&mut d,cases);
    session(&mut d,cases);
    command(cases,false);
    command(cases,true);
}
