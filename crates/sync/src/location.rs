//! Private references and source credentials live only inside the mounted panel.
use super::*;
use serde_json::json;
#[derive(Clone)]
pub enum Command {
    Place {
        record: String,
        lat: f64,
        lon: f64,
    },
    Live(Value),
    FollowController {
        record: String,
        person: String,
    },
    Saved(Value),
    Resolve {
        reference: String,
        person: String,
    },
    Reference {
        reference: String,
        person: String,
    },
    Authenticate {
        node: String,
        record: String,
        person: String,
        expected: Option<String>,
        username: String,
        password: String,
    },
    Publish {
        person: String,
        record: String,
        session: String,
        sequence: u64,
        lat: f64,
        lon: f64,
    },
}
pub(super) fn mount(panel: &Rc<Panel>, w: &mut W, root: Node) {
    record_panel(panel, w, root, "", "", "");
}
pub fn record_panel(
    panel: &Rc<Panel>,
    w: &mut W,
    root: Node,
    initial_record: &str,
    initial_person: &str,
    initial_transfer: &str,
) {
    controls(
        panel,
        w,
        root,
        initial_record,
        initial_person,
        initial_transfer,
        "",
    );
}

pub fn received(panel: &Rc<Panel>, w: &mut W, root: Node, reference: &str) {
    controls(panel, w, root, "", "", "", reference);
}

fn controls(
    panel: &Rc<Panel>,
    w: &mut W,
    root: Node,
    initial_record: &str,
    initial_person: &str,
    initial_transfer: &str,
    reference: &str,
) {
    title(w, root, "Record location");
    let initial_transfer = initial_transfer.to_owned();
    let uid = field(w, root, "Record", initial_record, 128);
    let who = field(w, root, "Acting Person", initial_person, 128);
    let context = w.signal(Value::Null);
    let place = w.signal(Value::Null);
    let observed = w.signal(Value::Null);
    let target = w.signal(Value::Null);
    let ref_input = secret(w, root, "Private location reference");
    w.set_field_text(ref_input, reference);
    let p = panel.clone();
    button(w, root, "Open location reference", move |w| {
        let reference = value(w, ref_input);
        let person = value(w, who);
        w.set_field_text(ref_input, "");
        w.set(context, Value::Null);
        w.set(place, Value::Null);
        w.set(observed, Value::Null);
        w.set(target, Value::Null);
        p.call(
            w,
            Request::Location(Command::Resolve { reference, person }),
            move |w, v| w.set(target, v.clone()),
        );
    });
    let p = panel.clone();
    w.effect(move |w| {
        let t = w.get(target);
        if t.is_null() {
            return;
        }
        let record = string(&t, "record").to_owned();
        let authority = string(&t, "authority").to_owned();
        let person = string(&t, "person").to_owned();
        let reference = string(&t, "reference").to_owned();
        let retry = w.signal(0_u32);
        let user = field(w, root, "Observer username", "", 256);
        let pass = secret(w, root, "Observer password");
        let p2 = p.clone();
        let expected = t["recipient"].as_str().map(str::to_owned);
        let node = authority.clone();
        let rec = record.clone();
        let who = person.clone();
        button(w, root, "Authenticate observer", move |w| {
            let username = value(w, user);
            let password = value(w, pass);
            w.set_field_text(pass, "");
            p2.call(
                w,
                Request::Location(Command::Authenticate {
                    node: node.clone(),
                    record: rec.clone(),
                    person: who.clone(),
                    expected: expected.clone(),
                    username,
                    password,
                }),
                move |w, _| {
                    let generation = w.get(retry);
                    w.set(retry, generation.wrapping_add(1));
                },
            );
        });
        let watcher = p.clone();
        let who = person.clone();
        let raw = reference.clone();
        w.effect(move |w| {
            w.get(retry);
            w.set(observed, Value::Null);
            watcher.follow(
                w,
                Request::Location(Command::Reference {
                    reference: raw.clone(),
                    person: who.clone(),
                }),
                move |w, v| w.set(observed, v.clone()),
            );
        });
        let invitation = t["recipient"].as_str().map(|_| reference);
        button(w, root, "View location on map", move |w| {
            if let Some(h) = w.ext::<lince_component_hosts::OpenMap>() {
                (h.0)(
                    w,
                    lince_component_hosts::MapTarget {
                        records: vec![record.clone()],
                        person: person.clone(),
                        authority: Some(authority.clone()),
                        invitation: invitation.clone(),
                    },
                );
            }
        });
    });
    w.effect(move |w| {
        let v = w.get(observed);
        if !v.is_null() {
            info(w, root, &v);
        }
    });
    let p = panel.clone();
    button(w, root, "Load location controls", move |w| {
        let record = value(w, uid);
        let person = value(w, who);
        w.set(target, Value::Null);
        w.set(context, Value::Null);
        w.set(observed, Value::Null);
        w.set(place, Value::Null);
        p.call(
            w,
            Request::Location(Command::Live(
                json!({"operation":"context","record_uid":record,"person":person}),
            )),
            move |w, v| w.set(context, v.clone()),
        );
    });
    let p = panel.clone();
    button(w, root, "Load saved place", move |w| {
        let record = value(w, uid);
        w.set(place, Value::Null);
        p.call(
            w,
            Request::Location(Command::Saved(json!({"command":"inspect","record":record}))),
            move |w, v| w.set(place, v.clone()),
        );
    });
    let p = panel.clone();
    w.effect(move|w|{let v=w.get(place);if v.is_null(){return;}
        let l=v.get("location").unwrap_or(&v);let record=string(l,"record_uid").to_owned();let revision=l["revision"].as_i64().unwrap_or(0);
        info(w,root,&l["selected"]);
        let lat=field(w,root,"Saved latitude",&l["selected"]["latitude"].as_f64().map(|v|v.to_string()).unwrap_or_default(),32);
        let lon=field(w,root,"Saved longitude",&l["selected"]["longitude"].as_f64().map(|v|v.to_string()).unwrap_or_default(),32);
        let p2=p.clone();let r=record.clone();
        button(w,root,"Set saved place",move|w|{let (Ok(lat),Ok(lon))=(value(w,lat).parse::<f64>(),value(w,lon).parse::<f64>())else{w.set(p2.status,"Enter latitude and longitude".into());return;};
            p2.call(w,Request::Location(Command::Place{record:r.clone(),lat,lon}),move|w,v|w.set(place,v.clone()));
        });
        let search=field(w,root,"Find an address Record","",256);let suggestions=w.signal(Vec::<Value>::new());let p2=p.clone();
        button(w,root,"Search addresses",move|w|{let text=value(w,search);p2.call(w,Request::Location(Command::Saved(json!({"command":"search","text":text}))),move|w,v|if w.rt.signal_alive(suggestions.id){w.set(suggestions,rows(v,"addresses").to_vec());});});
        let id=record.clone();let p2=p.clone();w.effect(move|w|{for a in w.get(suggestions){let id=id.clone();let p=p2.clone();let address=string(&a,"record_uid").to_owned();button(w,root,string(&a,"head"),move|w|p.call(w,Request::Location(Command::Saved(json!({"command":"bind","record":id,"address":address}))),move|w,v|w.set(place,v.clone())));}});
        for a in rows(l,"candidates").iter().cloned().chain(std::iter::once(Value::Null)){
            let assertion=a["assertion_uid"].clone();let id=record.clone();let p=p.clone();button(w,root,a["head"].as_str().unwrap_or("Clear explicit place"),move|w|p.call(w,Request::Location(Command::Saved(json!({"command":"select","record":id,"assertion":assertion,"expected_revision":revision}))),move|w,v|w.set(place,v.clone())));
        }
    });
    let p = panel.clone();
    w.effect(move|w|{let ctx=w.get(context);if ctx.is_null(){return;}let view=&ctx["view"];let settings=&ctx["settings"];
        let record=string(view,"record_uid").to_owned();let actor=if value(w,who).is_empty(){settings["controller_uid"].as_str().or_else(||rows(&ctx,"people").first().and_then(|p|p["uid"].as_str())).unwrap_or("").to_owned()}else{value(w,who)};
        let live=w.signal(Value::Null);p.follow(w,Request::Location(Command::FollowController{record:record.clone(),person:actor.clone()}),move|w,v|w.set(live,v.clone()));
        w.effect(move|w|{let report=w.get(live);info(w,root,&report);});let session=string(view,"session_uid").to_owned();let source=w.signal(settings["source_node_id"].as_str().unwrap_or(string(&ctx,"current_node_id")).to_owned());
        choice(w,root,rows(&ctx,"devices").iter().filter_map(|d|Some((d["node_id"].as_str()?.into(),string(d,"label").into()))).collect(),source);
        let mode=w.signal(settings["source_kind"].as_str().unwrap_or("manual").to_owned());choice(w,root,vec![("manual".into(),"Manual".into()),("device".into(),"Device".into())],mode);
        let duration=field(w,root,"Session duration in seconds",&settings["duration_seconds"].as_u64().unwrap_or(3600).to_string(),12);
        let transfer=field(w,root,"Associated transfer",settings["transfer_uid"].as_str().unwrap_or(&initial_transfer),128);
        let recipients:Vec<_>=rows(&ctx,"people").iter().map(|a|{let id=string(a,"uid");(id.to_owned(),toggle(w,root,string(a,"label"),rows(settings,"recipients").iter().any(|v|v==id)))}).collect();
        for (label,op) in [("Save sharing settings","configure"),("Hand over source","handover")]{
            let people=recipients.clone();let ctx=ctx.clone();let r=record.clone();let actor=actor.clone();let sess=session.clone();let p=p.clone();let reviewed=w.signal(Value::Null);button(w,root,label,move|w|{
                let node=w.get(source);let secs=value(w,duration).parse::<u32>();let Ok(secs)=secs else{w.set(p.status,"Enter a duration in seconds".into());return;};
                let cell=rows(&ctx,"devices").iter().find(|d|d["node_id"]==node).and_then(|d|d["uid"].as_str()).unwrap_or(string(&ctx,"current_cell_uid"));
                let people:Vec<_>=people.iter().filter(|(_,on)|w.get(*on)).map(|(id,_)|id).collect();let mut cmd=json!({"operation":op,"settings":{"record_uid":r,"controller_uid":actor,"source_cell_uid":cell,"source_node_id":node,"source_kind":w.get(mode),"duration_seconds":secs,"recipients":people,"transfer_uid":Some(value(w,transfer)).filter(|s|!s.is_empty())}});if op=="handover"{cmd["expected_session_uid"]=json!(sess);}
                if op=="handover"&&w.get(reviewed)!=cmd{w.set(reviewed,cmd);w.set(p.status,"Review the source and recipients, then choose Hand over source again".into());return;}
                w.set(reviewed,Value::Null);let refresh=p.clone();let who=actor.clone();let record=r.clone();p.call(w,Request::Location(Command::Live(cmd)),move|w,_|{
                    refresh.call(w,Request::Location(Command::Live(json!({"operation":"context","record_uid":record,"person":who}))),move|w,v|w.set(context,v.clone()));
                });
            });
        }
        for (label,cmd) in [("Start session",json!({"operation":"start","record_uid":record,"person":actor})),("Approve source",json!({"operation":"approve","record_uid":record,"person":actor,"expected_session_uid":session})),("Stop session",json!({"operation":"stop","record_uid":record,"person":actor})),("Stop all my sessions",json!({"operation":"stop_all","person":actor}))]{
            let p=p.clone();let r=record.clone();let a=actor.clone();button(w,root,label,move|w|{let refresh=p.clone();let r=r.clone();let a=a.clone();p.call(w,Request::Location(Command::Live(cmd.clone())),move|w,_|refresh.call(w,Request::Location(Command::Live(json!({"operation":"context","record_uid":r,"person":a}))),move|w,v|w.set(context,v.clone())));});
        }
        if !session.is_empty(){let lat=field(w,root,"Latitude","",32);let lon=field(w,root,"Longitude","",32);let id=record.clone();let actor=actor.clone();let p=p.clone();
            button(w,root,"Publish manual position",move|w|{if let (Ok(lat),Ok(lon))=(value(w,lat).parse(),value(w,lon).parse()){let seq=w.peek(live).and_then(|v|v["next_sequence"].as_u64()).unwrap_or(1);p.send(w,Request::Location(Command::Publish{person:actor.clone(),record:id.clone(),session:session.clone(),sequence:seq,lat,lon}));}});
        }
        let username=field(w,root,"Source username","",256);let password=secret(w,root,"Source password");
        let id=record.clone();let p2=p.clone();let a=actor.clone();button(w,root,"Authenticate source",move|w|{let cmd=Command::Authenticate{node:w.get(source),record:id.clone(),person:a.clone(),expected:None,username:value(w,username),password:value(w,password)};w.set_field_text(password,"");p2.send(w,Request::Location(cmd));});
        let recipient=field(w,root,"Invitation recipient","",128);let conversation=field(w,root,"Recipient conversation","",128);let radius=field(w,root,"Approximate radius in metres (empty for exact)","",10);let review=w.signal(Value::Null);
        let p2=p.clone();let a=actor.clone();let id=record.clone();button(w,root,"Prepare private invitation",move|w|{
            let recipient=value(w,recipient);let raw=value(w,radius);let radius=if raw.trim().is_empty(){None}else if let Ok(r)=raw.parse::<u32>(){Some(r)}else{w.set(p2.status,"Enter a whole radius in metres".into());return;};
            let Ok(secs)=value(w,duration).parse::<u32>()else{return;};let conversation=value(w,conversation);w.set(review,Value::Null);
            p2.call(w,Request::Location(Command::Live(json!({"operation":"prepare_invitation","record_uid":id,"person":a,"recipient":recipient,"duration_seconds":secs,"radius_metres":radius}))),move|w,v|{
                if w.rt.signal_alive(review.id){w.set(review,json!({"answer":v,"conversation":conversation}));}
            });
        });
        let p2=p.clone();w.effect(move|w|{let r=w.get(review);if r.is_null(){return;}let invitation=&r["answer"]["invitation"];let scope=&invitation["grant"];let millis=r["answer"]["remaining_millis"].as_u64().unwrap_or(0);if millis==0{return;}
            let conv=string(&r,"conversation").to_owned();note(w,root,&format!("Recipient {} · conversation {} · radius {} · {} seconds remaining",string(scope,"recipient"),conv,scope["radius_metres"],millis/1000));
            let req=json!({"operation":"send_invitation","person":actor,"conversation":conv,"invitation":invitation});let p=p2.clone();let wanted=string(scope,"recipient").to_owned();let expected_radius=scope["radius_metres"].as_u64();let addressed=string(&r,"conversation").to_owned();
            button(w,root,"Send reviewed invitation",move|w|{
                let raw=value(w,radius);let radius=if raw.is_empty(){None}else if let Ok(n)=raw.parse::<u64>(){Some(n)}else{w.set(review,Value::Null);return;};
                if value(w,recipient)!=wanted||value(w,conversation)!=addressed||radius!=expected_radius{w.set(review,Value::Null);w.set(p.status,"Prepare the changed invitation again".into());return;}
                p.call(w,Request::Location(Command::Live(req.clone())),move|w,_|w.set(review,Value::Null));
            });
            if let Some(raw)=r["answer"]["reference"].as_str(){let raw=raw.to_owned();button(w,root,"Copy private reference",move|w|w.copy_text(&raw));}
            let token=r.clone();w.after(millis.saturating_mul(1_000_000),move|w|if w.peek(review).as_ref()==Some(&token){w.set(review,Value::Null);});
        });
    });
}
