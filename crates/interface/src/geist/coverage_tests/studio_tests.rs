//! Read back typed commands from the native studio coordinator queue.
//! Study and model edits also exercise the actual coordinator in scratch.
use super::*;
use crate::driver::geist::owner::capture_tests::Inbox;
use lince_content::vocab::Lod;
use lince_laboratory::geist::{control::{project::Project, trial}, worker::Subject};
use std::cell::RefCell;

struct Probe<'a> {
    w: &'a mut World,
    inbox: Inbox,
    uid: String,
    cases: &'a mut Cases,
    ticket: u64,
}

fn op(name: &str, args: Value) -> Value {
    if args.is_null() { json!({"op":name}) } else { json!({"op":name,"args":args}) }
}

impl Probe<'_> {
    fn submit(&mut self, family: &str, member: &str, args: Value, run: bool) {
        let expected = match family {
            "studio" => op(member, args.clone()),
            "controller" => op("control", op(member, args.clone())),
            "controller-file" => op("control", op("file", json!([member,args["path"],args["examples"]]))),
            "controller-service" => op("control", op("service", json!([member,args["socket"]]))),
            _ => unreachable!(),
        };
        let call = Call { subject:self.uid.clone(), ..desktop(&format!("{family}/{member}"),args) };
        let offer = handle(self.w,Intent::Check(call.clone()),false).unwrap();
        assert_eq!(offer["review"], true);
        assert!(self.inbox.empty());
        let mut changed = call.clone();
        changed.part.push("different-draft".into());
        assert!(handle(self.w, apply(&changed,offer["guard"].clone()), false).is_err());
        assert!(handle(self.w, apply(&call,json!("unreviewed")), false).is_err());
        assert!(self.inbox.empty());
        let reply = handle(self.w,apply(&call,offer["guard"].clone()),false).unwrap();
        self.ticket += 1;
        assert_eq!(reply["outcome"]["queued"], true);
        assert_eq!(reply["outcome"]["member"], call.member);
        assert_eq!(reply["outcome"]["generation"], self.ticket);
        let applied = self.inbox.receive(self.w,self.ticket,&expected,run);
        assert!(handle(self.w,apply(&call,offer["guard"].clone()),false).is_err());
        assert!(self.inbox.empty());
        self.cases.save(family,member,json!({
            "kind":"mounted studio outbox", "receipt":nucleus::json::sha256_hex(&expected).unwrap(),
            "queued":true, "generation":self.ticket, "review":true, "applied":applied,
            "refusal":"Alternate part, unreviewed and retired generations left the queue empty"
        }));
    }

    fn studies(&mut self) {
        let source = serde_json::to_string(&Subject::Wind).unwrap();
        for (name, args) in [
            ("fork",Value::Null), ("release",Value::Null),
            ("ramp",json!({"start":"0","end":"5","tolerance":"1"})),
            ("observe",Value::Null), ("preview",Value::Null),
            ("pause",Value::Null), ("resume",Value::Null),
            ("select",json!("wind")), ("restrict",Value::Null), ("all",Value::Null),
            ("edit",json!({"search_with":["direct"]})), ("source",json!(source)),
            ("patch",json!(r#"{"study":"wind","torque_only":true}"#)),
            ("set-limits",json!({"trials":"3","steps":"200000","wall":"30000"})),
            ("reset-hand",json!("20")), ("hand",json!({"sign":1,"periods":"2"})),
            ("rewind",json!("1")), ("discard",Value::Null),
            ("control",json!({"op":"overview"})),
        ] {
            self.submit("studio",name,args,true);
        }
        for name in ["run","evidence","compare","matrix","public","next","keep","reopen",
            "replay","undo","missing-tree","trace","use-hand","redeploy","continue","epoch"] {
            self.submit("studio",name,Value::Null,false);
        }
        for (name,args) in [
            ("vote",json!("Tie")), ("inventory",json!("pine")), ("recover",json!("1")),
            ("tune-rule",json!({"stiffness":"2","damping":"1","sense_wind":true})),
            ("fiote",json!({"person":"private","thread":"draft","brief":"Shorten the swing"})),
        ] {
            self.submit("studio",name,args,false);
        }
    }

    fn controllers(&mut self, root: &std::path::Path) {
        let native = Project::new(trial::World::default()).unwrap();
        for name in ["overview","board","hinge","channels","contract","syntax","example-rule",
            "compatibility","inspect","copy","swap","preview","keep","save","restore",
            "import-demos","reset-manual","clear","stop"] {
            self.submit("controller",name,Value::Null,true);
        }
        for (name,args) in [
            ("configure",json!(serde_json::to_string(&native.config).unwrap())),
            ("goal",json!(serde_json::to_string(&native.problem.goal).unwrap())),
            ("bind",json!(serde_json::to_string(native.binding()).unwrap())),
            ("rule",json!("x0")),
        ] {
            self.submit("controller",name,args,true);
        }
        for name in ["selection","attached","remove-last","budget","profile","keep-service",
            "reopen","undo","kept-study","relabel","assess","compare","replay","history",
            "partitions","forecast","cancel-prediction"] {
            self.submit("controller",name,Value::Null,false);
        }
        for (name,args) in [
            ("settings",json!({"widths":"16","batch":"8","epochs":"2","rate":"0.01",
                "episodes":"8","population":"8","seed":"11","classifier":false})),
            ("target",json!({"index":"0","target":"1","horizon":"300","effort":"0.1"})),
            ("examples",json!("1")),
            ("map",json!({"inputs":"0,1","actions":"0","period":"20","hold":"20",
                "strict":true,"gate":false})),
            ("file",json!(["read-world",root.join("scene"),""])),
            ("add",json!(["1","0,0","0.1"])), ("observe",json!(["1","0.1"])),
            ("manual",json!(["1","0.2"])), ("record",json!(true)),
            ("train",json!({"method":"Demonstrations","one":true,"warm":false})),
            ("resume",json!(false)), ("service",json!(["decide",root.join("model.sock")])),
            ("fiote",json!(["private","draft","Propose a gentle rotation"])),
            ("request",json!(root.join("request"))), ("teach-reply",json!("1")),
            ("reply",json!(root.join("reply"))), ("begin-measurements",json!("0")),
            ("measure-step",json!(["1","0.2"])), ("build-world",json!("0")),
        ] {
            self.submit("controller",name,args,false);
        }
    }

    fn exchanges(&mut self, root: &std::path::Path) {
        for operation in ["world", "binding", "rows", "snapshot"] {
            let path = root.join(operation);
            assert!(!path.exists());
            let args = json!({"path":path,"examples":""});
            self.submit("controller-file",&format!("export-{operation}"),args.clone(),true);
            let bytes = std::fs::read(&path).unwrap();
            assert!(!bytes.is_empty());
            self.submit("controller-file",&format!("read-{operation}"),args,true);
            assert_eq!(std::fs::read(&path).unwrap(),bytes);
        }
        for name in ["read-policy","read-package","onnx","legacy","export-policy","export-package",
            "export-trace","export-history","chain","parallel","switch"] {
            let path = root.join(name);
            self.submit("controller-file",name,json!({"path":path,"examples":"[]"}),false);
            assert!(!path.exists());
        }
        for name in ["decide","demonstrate","label","fit"] {
            let socket = root.join("model.sock");
            self.submit("controller-service",name,json!({"socket":socket}),false);
            assert!(!socket.exists());
        }
    }
}

pub(super) fn exercise(cases: &mut Cases) {
    let dir = tempfile::tempdir().unwrap();
    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [640.,480.]);
    install(stage.w());
    let received = Rc::new(RefCell::new(None));
    let target = received.clone();
    let path = dir.path().join("studio");
    stage.w().add_item(1, "Geist", Rc::new(move |w,_,root| {
        target.replace(Some(Inbox::new(w, root, path.clone())));
    }));
    stage.place(1, [0.,0.], [640.,480.], Lod::Live);
    stage.attach();
    let w = stage.w();
    let uid = subject(w,1).unwrap();
    let mut probe = Probe {w,uid:uid.clone(),inbox:received.take().unwrap(),cases,ticket:0};
    probe.studies();
    probe.controllers(dir.path());
    probe.exchanges(dir.path());
    let call = |member: &str, args| Call {subject:uid.clone(), ..desktop(member,args)};
    for invalid in [
        call("studio/control",json!({"op":"service","args":["decide","relative"]})),
        call("controller/file",json!(["export-policy","relative",""])),
        call("controller-service/fit",json!({"socket":"relative"})),
        call("controller-file/onnx",json!({"path":dir.path(),"unreviewed":true})),
        call("controller/absent",Value::Null), call("studio/edit",json!({"publish":true})),
    ] {
        assert!(handle(w,Intent::Check(invalid),false).is_err());
    }
    let request = call("studio/preview",Value::Null);
    let offer = handle(w,Intent::Check(request.clone()),false).unwrap();
    w.remove_item(1);
    assert!(handle(w,apply(&request,offer["guard"].clone()),false).is_err());
}
