use super::*;

pub(super) fn playback(cases:&mut Cases) {
    let mut d = stage();
    let scope = d.w().kept_scope(ITEM);
    let panel = d.w().within(scope,|w| video::Panel::new(w,ITEM,video::Settings {
        paused:true, file:true, source:"sample".into(), ..Default::default()
    }));
    d.w().add_item(ITEM,"Video",panel.builder());
    mount(&mut d);
    let w = d.w();
    refuse(w,"video","Pause",json!({"Pause":true}));
    let configuration = json!({"Configure":{"signal":"sample","kind":"jpeg","url":null}});
    let id = send(cases,w,"media-request","Configure",configuration);
    done(w,id,None);
    let mut target = json!({"Video":{"source":"other","file":true,
        "paused":false,"muted":true,"position_ms":0}});
    refuse(w,"media-request","Video",target.clone());
    target["Video"]["source"] = json!("sample");
    let id = send(cases,w,"media-request","Video",target);
    let (tx,rx) = mpsc::channel();
    let player = Arc::new(video::Playback {picture:None,command:Box::new(move |action| {
        tx.send(action).unwrap();
        match action { video::Action::Seek(t) => t, _ => 40 }
    })});
    active(w,id,Reply::new(player));
    refuse(w,"video","Seek",json!({"Seek":u64::MAX}));
    for (name,command) in [
        ("Pause",video::Action::Pause(true)),("Mute",video::Action::Mute(false)),
        ("Seek",video::Action::Seek(97)),("Position",video::Action::Position),
    ] {
        let outcome = submit(cases,w,"video",name,json!(command));
        assert_eq!(rx.try_recv().unwrap(),command);
        assert!(rx.try_recv().is_err());
        let saved = w.peek(panel.settings).unwrap();
        assert_eq!(saved.position_ms,if name=="Seek" {97} else {40});
        assert!(saved.paused);
        assert_eq!(saved.muted,name=="Pause");
        assert_eq!(outcome["position_ms"],saved.position_ms);
        assert_eq!(outcome["paused"],saved.paused);
        assert_eq!(outcome["muted"],saved.muted);
    }
    done(w,id,None);
    refuse(w,"video","Position",json!("Position"));
}

pub(super) fn voice(cases:&mut Cases) {
    let mut d = stage();
    d.w().add_item(ITEM,"Editor",Rc::new(|w,_,root| {
        speech::controls(w,ITEM,root,Rc::new(|_,_| Ok(())));
    }));
    mount(&mut d);
    d.click(Role::Button,"Speech settings").unwrap();
    let w = d.w();
    let id = queued(w,panels::PREFIX,&json!({"Speech":"Inspect"}));
    done(w,id,None);
    let id = send(cases,w,"media-request","Speech",json!({"Speech":"Inspect"}));
    done(w,id,None);
    let endpoint = json!({"url":"http://127.0.0.1:1/api","model":"test",
        "allow_cloud":false,"requires_key":false});
    refuse(w,"speech","Configure",json!({"Configure":[endpoint,"unusable"]}));
    refuse(w,"speech","Dictate",json!({"Dictate":{"microphone":null,"endpoint":null}}));
    for (name,args) in [
        ("Inspect",json!("Inspect")),("Mode",json!({"Mode":false})),
        ("Select",json!({"Select":"MoonshineTiny"})),("Install",json!({"Install":null})),
        ("Configure",json!({"Configure":[endpoint,null]})),
    ] {
        let id = send(cases,w,"speech",name,args);
        refuse(w,"speech","Inspect",json!("Inspect"));
        done(w,id,None);
    }
    let id = send(cases,w,"speech","Inputs",json!("Inputs"));
    done(w,id,Some(Reply::new(speech::Inputs(vec!["Test microphone".into()]))));
    d.pump();
    d.click(Role::Button,"Test microphone").unwrap();
    let w = d.w();
    refuse(w,"speech","Dictate",json!({"Dictate":{"microphone":"other","endpoint":null}}));
    let id = send(cases,w,"speech","Dictate",json!({"Dictate":{"microphone":"Test microphone","endpoint":null}}));
    done(w,id,None);
}

pub(super) fn conference(cases:&mut Cases) {
    let mut d = stage();
    let scope = d.w().kept_scope(ITEM);
    let panel = d.w().within(scope,calls::Panel::new);
    let mounted = panel.clone();
    d.w().add_item(ITEM,"Call",Rc::new(move |w,_,root| {
        mounted.register(w,ITEM,Some(Rc::new(|_| Some((12,19)))));
        mounted.show(w,root,false);
    }));
    mount(&mut d);
    let w = d.w();
    let mut run = 0;
    refuse(w,"call","Devices",json!("Devices"));
    for (name,mic,camera,screen) in [
        ("Audio",Some("mic"),None,None),("Video",Some("mic"),Some("cam"),None),
        ("Screen",None,None,Some(4)),("Join",None,None,None),
    ] {
        let mut start = json!({"thread":12,"person":19,"intent":name,
            "inputs":{"microphone":mic,"camera":camera,"screen":screen}});
        let mut invalid = start.clone();
        invalid["inputs"] = Value::Null;
        refuse(w,"call-start",name,invalid);
        start["thread"] = json!(8);
        refuse(w,"call-start",name,start.clone());
        start["thread"] = json!(12);
        submit(cases,w,"call-start",name,start.clone());
        run = queued(w,"media.call ",&start);
        assert_eq!(w.peek(panel.run),Some(Some(run)));
        refuse(w,"call-start",name,start);
        if name!="Join" { done(w,run,None); }
    }
    use calls::Command as C;
    let (tx,rx) = mpsc::channel();
    let tile = "peer/screen";
    let remote = C::Remote {tile:tile.into(),input:calls::RemoteInput::Click {at:[500,500]}};
    let devices = [
        ("Mic",C::Mic(Some("mic".into()))),("Speaker",C::Speaker(Some("out".into()))),
        ("Camera",C::Camera("cam".into())),("Screen",C::Screen(Some(4))),("Application",C::Application(71)),
    ];
    let mut controls = calls::Controls {
        fiotes:None,
        devices:devices.iter().map(|(name,op)|(name.to_string(),op.clone())).collect(),
        tiles:vec![calls::Tile {name:tile.into(),serial:1,source:MediaSource::new([16,16],|| None)}],
        operable:vec![],participants:vec!["Test guest".into()],
        send:Arc::new(move |cmd| tx.send(cmd).is_ok()),
    };
    active(w,run,Reply::new(controls.clone()));
    refuse(w,"call","Remote",json!(remote));
    controls.operable.push(tile.into());
    active(w,run,Reply::new(controls));
    refuse(w,"call","Mic",json!(C::Mic(None)));
    refuse(w,"call","Screen",json!(C::Screen(None)));
    refuse(w,"call","Volume",json!(C::Volume(101)));
    refuse(w,"call","Camera",json!(C::Camera("absent".into())));
    for (name,command) in devices.into_iter().chain([
        ("Devices",C::Devices),("System",C::System),("StopMic",C::StopMic),
        ("StopCamera",C::StopCamera),("StopScreen",C::StopScreen),("StopAudio",C::StopAudio),
        ("Volume",C::Volume(42)),("Pattern",C::Pattern),("Remote",remote),
        ("Leave",C::Leave),("End",C::End),
    ]) {
        submit(cases,w,"call",name,json!(command));
        assert_eq!(rx.try_recv().unwrap(),command);
        assert!(rx.try_recv().is_err());
    }
    done(w,run,None);
    refuse(w,"call","End",json!("End"));
}
