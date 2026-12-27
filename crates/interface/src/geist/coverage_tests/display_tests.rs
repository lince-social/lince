use super::*;
use crate::desktop_settings::StageSide;
use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::stage::displays::ARRANGEMENT_TRIAL_NS;
use lince_wire::time::test_clock::VirtualClock;

fn read(stage:&mut dyn StageSide) -> Value {
    display::invoke(stage,Intent::Read(desktop("display",Value::Null)),true).unwrap().0
}

fn settings(stage:&mut dyn StageSide,cases:&mut Cases,family:&str,name:&str,args:Value)->Value {
    let call=desktop(&format!("{family}/{name}"),args);
    assert!(display::handles(&Intent::Check(call.clone())));
    assert!(display::invoke(stage,Intent::Check(call.clone()),false).is_err());
    let before=read(stage);
    let checked=display::invoke(stage,Intent::Check(call.clone()),true).unwrap().0;
    assert_eq!(read(stage),before);
    assert_eq!(checked["review"],!matches!(name,"list"|"mode"|"arrangement"));
    let stale=display::invoke(stage,apply(&call,json!("expired")),true).err().unwrap();
    assert_eq!(read(stage),before);
    let (reply,changed)=display::invoke(stage,apply(&call,checked["guard"].clone()),true).unwrap();
    assert_eq!(changed.is_some(),name=="arrangement");
    cases.save(family,name,json!({"kind":"Stage mode on opt-in virtual outputs","refusal":stale,
        "receipt":reply["outcome"],"review":checked["review"]}));
    reply["outcome"].clone()
}

fn mode_trial(stage:&mut dyn StageSide,call:&Call)->Value {
    let check=display::invoke(stage,Intent::Check(call.clone()),true).unwrap().0;
    let trial=display::invoke(stage,apply(call,check["guard"].clone()),true).unwrap().0;
    let preview=read(stage)["mode_preview"].clone();
    assert!(preview.is_string());
    assert_eq!(trial["outcome"]["preview"],preview);
    preview
}

fn run(stage:&mut dyn StageSide, member:&str, args:Value, cases:&mut Cases) -> Value {
    let call = desktop(&format!("display/{member}"),args);
    assert!(display::handles(&Intent::Check(call.clone())));
    let before = read(stage);
    let (offer,none) = display::invoke(stage,Intent::Check(call.clone()),true).unwrap();
    assert!(none.is_none());
    assert_eq!(read(stage),before);
    assert_eq!(offer["review"],matches!(member,"preview"|"keep"|"revert"));
    let stale = display::invoke(stage,apply(&call,json!("retired")),true).err().unwrap();
    assert_eq!(read(stage),before);
    let (confirmed,effect) = display::invoke(stage,apply(&call,offer["guard"].clone()),true).unwrap();
    assert!(effect.is_some());
    if !cases.receipts.contains_key(&("display".into(),member.into())) {
        cases.save("display",member,json!({"kind":"Stage arrangement on virtual outputs",
            "refusal":stale,"review":offer["review"],"receipt":confirmed["outcome"]}));
    }
    confirmed["outcome"].clone()
}

pub(super) fn exercise(_w:&mut World, cases:&mut Cases) {
    let (ends,_content,_dynamics) = lince_wire::channels().unwrap();
    let clock = VirtualClock::new();
    let mut config = NullStageConfig { clock:Some(clock.clone()),..Default::default() };
    let mut second = config.outputs[0].clone();
    second.name = "B".into();
    config.outputs.push(second);
    let (stage,_grants,receipts) = spawn_null(config,ends,move |stage| {
        let mut receipts = Cases::default();
        let args = json!({"heads":[{"name":"B","scale":1.5,"position":[800,0]}]});
        let request = desktop("display/preview",args.clone());
        assert!(display::invoke(stage,Intent::Check(request.clone()),true).is_err());
        stage.host_mut().simulate_display_controls();
        assert!(display::invoke(stage,Intent::Check(request.clone()),false).is_err());
        let initial = read(stage);
        assert_eq!(initial["heads"].as_array().unwrap().len(),2);
        assert!(initial["preview"].is_null());
        let mut bad_read = desktop("display",Value::Null);
        bad_read.version = 2;
        assert!(display::invoke(stage,Intent::Read(bad_read),true).is_err());
        receipts.save("desktop-reads","display",json!({"kind":"Stage display readback",
            "count":2,"refusal":"unsupported reading revision"}));
        for invalid in [
            json!({"heads":[{"name":"A"}]}),
            json!({"heads":[{"name":"N","enabled":false},{"name":"B","enabled":false}]}),
            json!({"heads":[{"name":"B"},{"name":"B"}]}),
            json!({"heads":[{"name":"B","scale":0.1}]}),
            json!({"heads":[{"name":"B","quarter_turns":4}]}),
            json!({"heads":[{"name":"B","mode":"invalid"}]}),
            json!({"heads":[{"name":"B","position":[0,0],"automatic_position":true}]})
        ] {
            let test = desktop("display/test",invalid);
            assert!(display::invoke(stage,Intent::Check(test),true).is_err());
            assert_eq!(read(stage),initial);
        }
        let alias=settings(stage,&mut receipts,"desktop-preferences","arrangement",
            json!({"action":{"op":"test","heads":[{"name":"B","scale":1.5,"position":[800,0]}]}}));
        assert_eq!(alias["changes"],2);
        let list=settings(stage,&mut receipts,"desktop-mode","list",json!({"name":"B"}));
        assert_eq!(list["modes"].as_array().unwrap().len(),2);
        let alias=settings(stage,&mut receipts,"desktop-preferences","mode",json!({"ask":{"op":"list","name":"B"}}));
        assert_eq!(alias,list);
        let args_mode=json!({"name":"B","mode":"800x480@30"});
        let ask=desktop("desktop-mode/try",args_mode.clone());
        let tried=settings(stage,&mut receipts,"desktop-mode","try",args_mode);
        assert_eq!(read(stage)["mode_output"],"B");
        assert_eq!(tried["mode"]["refresh_mhz"],30000);
        assert!(stage.modes("B").unwrap().iter().any(|m|m.current && m.refresh_mhz==30000));
        let key=json!({"name":"B","preview":tried["preview"]});
        let keep=desktop("desktop-mode/keep",key.clone());
        let offer=display::invoke(stage,Intent::Check(keep.clone()),true).unwrap().0;
        let wrong=desktop("desktop-mode/keep",json!({"name":"N","preview":tried["preview"]}));
        assert!(display::invoke(stage,Intent::Check(wrong),true).is_err());
        let undone=settings(stage,&mut receipts,"desktop-mode","revert",key);
        assert_eq!(undone["reverted"],true);
        assert_eq!(read(stage),initial);
        let next=mode_trial(stage,&ask);
        assert_ne!(next,tried["preview"]);
        assert!(display::invoke(stage,apply(&keep,offer["guard"].clone()),true).is_err());
        clock.advance(lince_stage::stage::input::MODE_TRIAL_NS);
        assert!(read(stage)["mode_preview"].is_null());
        assert!(!stage.keep_mode());
        assert_eq!(read(stage),initial);
        mode_trial(stage,&ask);
        stage.host_mut().refuse_next_display_change();
        assert!(stage.revert_mode().is_err());
        assert!(!stage.keep_mode());
        assert!(stage.revert_mode().unwrap());
        assert_eq!(read(stage),initial);
        let identify = run(stage,"identify",Value::Null,&mut receipts);
        assert!(identify["labels_requested"].is_u64());
        let test = run(stage,"test",args.clone(),&mut receipts);
        assert_eq!(test["changes"],2);
        assert_eq!(read(stage),initial);
        let trial = run(stage,"preview",args.clone(),&mut receipts);
        assert_eq!(read(stage)["heads"][1]["scale"],1.5);
        assert_eq!(read(stage)["heads"][1]["position"],json!([800,0]));
        let key = json!({"preview":trial["preview"]});
        assert!(trial["preview"].is_string());
        let keep = desktop("display/keep",key.clone());
        let offer = display::invoke(stage,Intent::Check(keep.clone()),true).unwrap().0;
        let delayed = apply(&keep,offer["guard"].clone());
        run(stage,"revert",key.clone(),&mut receipts);
        assert_eq!(read(stage),initial);

        let repeat = run(stage,"preview",args.clone(),&mut receipts);
        assert_ne!(repeat["preview"],trial["preview"]);
        assert!(display::invoke(stage,delayed,true).is_err());
        clock.advance(ARRANGEMENT_TRIAL_NS);
        assert!(read(stage)["preview"].is_null());
        assert!(!stage.keep_arrangement());
        assert_eq!(read(stage),initial);

        run(stage,"preview",args.clone(),&mut receipts);
        stage.host_mut().refuse_next_display_change();
        assert!(stage.revert_arrangement().is_err());
        assert!(!stage.keep_arrangement());
        assert!(stage.revert_arrangement().unwrap());
        assert_eq!(read(stage),initial);
        let final_trial = run(stage,"preview",args,&mut receipts);
        let kept = run(stage,"keep",json!({"preview":final_trial["preview"]}),&mut receipts);
        assert_eq!(kept["kept"],true);
        assert!(read(stage)["preview"].is_null());
        assert_eq!(read(stage)["heads"][1]["scale"],1.5);
        assert!(!stage.revert_arrangement().unwrap());
        let preview=mode_trial(stage,&ask);
        let kept=settings(stage,&mut receipts,"desktop-mode","keep",json!({"name":"B","preview":preview}));
        assert_eq!(kept["kept"],true);
        assert!(read(stage)["mode_preview"].is_null());
        assert!(stage.modes("B").unwrap().iter().any(|m|m.current && m.refresh_mhz==30000));
        receipts.receipts
    }).unwrap();
    stage.stop().unwrap();
    for ((family,member),receipt) in receipts { cases.save(&family,&member,receipt); }
}

#[test]
fn geist_previews_magnification_and_preserves_it_when_only_scale_changes() {
    let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |stage| {
        stage.host_mut().simulate_display_controls();
        let mut cases = Cases::default();
        let magnify = json!({"heads":[{"name":"N","magnification":1.25}]});
        let trial = run(stage, "preview", magnify, &mut cases);
        assert_eq!(read(stage)["heads"][0]["magnification"], 1.25);
        let key = json!({"preview":trial["preview"]});
        run(stage, "keep", key, &mut cases);
        let kept = read(stage);
        let scale = json!({"heads":[{"name":"N","scale":1.5}]});
        let trial = run(stage, "preview", scale, &mut cases);
        assert_eq!(trial["changes"], 1);
        assert_eq!(read(stage)["heads"][0]["magnification"], 1.25);
        let key = json!({"preview":trial["preview"]});
        run(stage, "revert", key, &mut cases);
        assert_eq!(read(stage), kept);
    })
    .unwrap();
    stage.stop().unwrap();
}
