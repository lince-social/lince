//! Editing helpers for the shared draft. All routes remain inspectable as
//! owner calls. Only Save followed by Enable creates a live subscription.
use super::*;
mod mapping;
use nucleus::geist::graph::Graph;

fn choose(w:&mut World, p:NodeIdx, label:&str, choices:&[&str]) -> Signal<usize> {
    let selected = w.signal(0usize);
    lince_controls::select(w,p,label,choices.iter().copied().map(Arc::from).collect(),selected);
    selected
}

fn graph(d:&mut Value) -> Result<&mut Value,String> {
    if d["runtime"] == "rule" {
        if d["initial"].as_object().is_some_and(|m|!m.is_empty()) {
            return Err("Map the saved state types before converting this rule".into());
        }
        let mut g = Graph::direct();
        g.retain = !d["wake"].is_null() || d["actions"].as_array()
            .is_some_and(|a|a.iter().any(|a|a["review"]==true));
        g.parent = Some(nucleus::json::sha256_hex(d).map_err(|e|e.to_string())?);
        d["runtime"] = json!({"graph":g});
    }
    if !d["runtime"]["graph"].is_object() {
        return Err("Create a direct connection first. Keep the existing model revision for replay".into());
    }
    Ok(&mut d["runtime"]["graph"])
}

fn positive(w:&World, field:NodeIdx, min:f64, max:f64) -> Result<f64,String> {
    look::field_text(w,field).trim().parse::<f64>().ok()
        .filter(|v|v.is_finite() && (min..=max).contains(v)).ok_or_else(||format!("Choose {min} to {max}"))
}

fn target(w:&World, field:NodeIdx) -> Result<String,String> {
    let c = parse(w,field)?;
    c["subject"].as_str().filter(|s|!s.is_empty()).map(str::to_owned)
        .ok_or("Choose a target under Discovered features".into())
}

fn motion_controls(w:&mut World,p:NodeIdx,e:Editor,call:NodeIdx) {
    use crate::geist::motion::{Field, program};
    let op = choose(w,p,"Action",&["Move object","Add momentum","Triangle with one full turn"]);
    let selection = input(w,p,"Occurrence on the bench","chair");
    accordion(w,p,"geist-carriage","Position along rail and drive target",move|w,p|{
        let axis = choose(w,p,"Local rail axis",&["X","Y","Z"]);
        let arm = input(w,p,"Rearm strictly below, metres","0.30");
        let threshold = input(w,p,"Cross at or above, metres","0.80");
        let dest = input(w,p,"Requested position, metres","0.20");
        let duration = input(w,p,"Drive duration, seconds","2");
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Attach the motor on the bench. Read the committed position and travel limits before choosing a target. The detector needs two valid positions and keeps its state for up to 6,000 changes. Each request goes to the drive on the chosen occurrence.");
        e.command(w,p,"Read position and travel limits",move|w|Ok(json!({"do":"read","call":{
            "owner":"desktop","version":1,"member":"bench/position","subject":target(w,call)?,
            "args":{"selection":look::field_text(w,selection),"axis":w.peek(axis).unwrap_or_default()}}})));
        look::button(w,p,"Replace draft with crossing control",move|w|e.update(w,|w,d|{
            let ns=(positive(w,duration,0.001,60.)?*1e9).round() as u64;
            let plan=nucleus::geist::graph::carriage(target(w,call)?,look::field_text(w,selection),
                w.peek(axis).unwrap_or_default() as u8,positive(w,dest,-1e6,1e6)?,ns,
                positive(w,threshold,-1e6,1e6)?, positive(w,arm,-1e6,1e6)?)?;
            *d=serde_json::to_value(plan).map_err(|e|e.to_string())?;
            Ok(())
        }));
    });
    let position = ["X in metres","Y in metres","Z in metres"].map(|name|
        input(w,p,name,if name.starts_with('Z') {"1"} else {"0"}));
    let turn = input(w,p,"Rotation about up in degrees, maximum ±360","120");
    let duration = input(w,p,"Duration in seconds, maximum 60","4");
    let impulse = input(w,p,"Upward impulse in N·s, maximum 12","12");
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Choose a bench under Discovered features. Movement runs in a private trial. The jump assumes a 12 kg body at rest on a floor. Start the triangle at (0, 0, 1) m. Each leg takes four seconds.");
    look::button(w,p,"Add motion to this behavior",move|w| {
        e.update(w,|w,d|{
            let name = target(w,call)?;
            let role = look::field_text(w,selection);
            let kind = w.peek(op).unwrap_or_default();
            let args = program(kind,role,|field| look::field_text(w,match field {
                Field::Position(axis) => position[axis],
                Field::Turn => turn,
                Field::Duration => duration,
                Field::Impulse => impulse,
            }))?;
            let action = json!({"call":{"owner":"desktop","member":"bench/motion",
                "version":1,"subject":name,"args":args}});
            d["actions"].as_array_mut().ok_or("Use ordered actions")?.push(action);
            Ok(())
        });
    });
    look::button(w,p,"Use the selected slider for impulse",move|w|{
        e.update(w,|w,d|{
            let mut slider = parse(w,call)?;
            if slider["part"].as_array().is_none_or(Vec::is_empty) {
                return Err("Choose a slider in a mounted control".into());
            }
            slider["member"] = json!("control");
            slider["args"] = Value::Null;
            let path = "/settings/program/cues/0/operation/add_momentum/impulse_ns/2";
            let a = d["actions"].as_array_mut().and_then(|a|a.last_mut()).ok_or("Add an impulse first")?;
            if a["call"]["args"].pointer(path).is_none() { return Err("Choose an impulse".into()); }
            a["slots"][path] = json!({"domain":{"number":{"min":0,"max":12,"unit":"N·s"}},
                "value":{"read":"/reads/slider/range/0"}});
            d["reads"]["slider"] = slider;
            Ok(())
        });
    });
}

fn when(w:&mut World,p:NodeIdx,e:Editor,call:NodeIdx,selected:Option<String>) {
    let gesture = choose(w,p,"When",&["Activated","Pressed","Released","Value changed","Media pulse","Cancelled"]);
    let row = look::wrap_row(w,p);
    for (label, from_selection) in [("Use this Square",true),("Use chosen control",false)] {
        let selected = selected.clone();
        look::button(w,row,label,move|w| {
            e.update(w,|w,d|{
                let mut source = if from_selection {
                    json!({"owner":"desktop","subject":selected.as_deref().ok_or("Select a Square first")?,
                        "part":["key/square.activate"],"version":1})
                } else { parse(w,call)? };
                let i = w.peek(gesture).unwrap_or_default();
                let event = ["activated","pressed","released","value","pulse","cancelled"][i];
                source["member"] = json!("event");
                source["args"] = Value::Null;
                if i==4 { source["part"]=json!(["media"]); }
                if source["owner"]!="desktop" || source["part"].as_array().is_none_or(Vec::is_empty) {
                    return Err("Choose a live control or a Square".into());
                }
                if !d["wake"].is_null() { return Err("Remove the existing timer before choosing an event".into()); }
                let fields = match event {
                    "value" => json!({"x":{"number":{"min":0,"max":1,"unit":"1"}},
                        "y":{"number":{"min":0,"max":1,"unit":"1"}},"phase":{"choice":["Begin","Move","End"]}}),
                    "pulse" => json!({"score":{"number":{"min":0,"max":1,"unit":"1"}},
                        "index":{"unsigned":{"min":0,"max":4294967295u64}},
                        "sequence":{"text":{"bytes":20}},"end_ns":{"text":{"bytes":20}},"final":"boolean"}),
                    _ => json!({}),
                };
                let max_age_ms = d["budget_ms"].as_u64().unwrap_or(1000).min(1000);
                graph(d)?["trigger"] = json!({"source":"gesture","event":event,
                    "max_age_ms":max_age_ms,"fields":fields});
                d["reads"]["gesture"] = source;
                if d["reads"]["selection"]["subject"] == d["reads"]["gesture"]["subject"] {
                    if let Some(reads) = d["reads"].as_object_mut() { reads.remove("selection"); }
                }
                d["result"] = json!({"read":"/model/ready"});
                Ok(())
            });
        });
    }
    look::button(w,row,"Run motion only while pressed",move|w|{
        e.update(w,|_,d|{
            if graph(d)?["trigger"]["event"]!="pressed"
                || !d["actions"].as_array().is_some_and(|actions|actions.len()==1 &&
                    matches!(actions[0]["call"]["member"].as_str(),Some("bench/motion"|"bench/target"))) {
                return Err("Choose Pressed, then add one private motion or rail target".into());
            }
            graph(d)?["groups"]=json!([{"key":"held-motion","actions":[0],"atomic":true,
                "lifetime":"held","retry_unapplied":false}]);
            Ok(())
        });
    });
    look::button(w,row,"End at the planned duration",move|w|{
        e.update(w,|_,d|{
            let g=graph(d)?;
            if g["groups"][0]["lifetime"]!="held" {
                return Err("Choose a held motion first".into());
            }
            g["groups"]=json!([]);
            Ok(())
        });
    });
    look::button(w,row,"Remove event source",move|w|{
        e.update(w,|_,d|{
            let g=graph(d)?;
            g["trigger"]=Value::Null;
            if g["groups"][0]["lifetime"]=="held" {g["groups"]=json!([]);}
            if let Some(reads)=d["reads"].as_object_mut() { reads.remove("gesture"); }
            Ok(())
        });
    });
    look::button(w,row,"Latest gesture receipt",move|w|{
        let value = super::super::events::latest(w);
        if value.is_null() { e.say(w,"No accepted gestures in this session"); }
        else { let (value,text)=pages(value); w.set(e.reply,value); w.set(e.formatted,text); w.set(e.page,0); }
    });
}

pub(super) fn controls(w:&mut World,p:NodeIdx,e:Editor,call:NodeIdx,uid:Option<&str>) {
    let selected = uid.map(str::to_owned);
    accordion(w,p,"geist-connections","Behavior connections",move|w,p|{
        look::paragraph(w,p,look::BODY,look::INK,
            "Choose the event first. Then pick a target under Discovered features. Use Activated for one action per click, key or accessible activation. A value change can supply an argument without triggering the action.");
        when(w,p,e,call,selected.clone());
        accordion(w,p,"geist-live-media","Allow a live media operation",move|w,p|{
            look::paragraph(w,p,look::BODY,look::INK,
                "Review the pending ticket and its exact call in Discovered features. Check the devices, recipients and destinations. Permission applies once to this binding revision and ticket for 60 seconds. Approve the ticket separately. Stop capture from the mounted panel.");
            let row = look::wrap_row(w,p);
            w.part_key(row,"geist-authority");
            look::button(w,row,"Allow this media operation once",move|w| {
                let allow = |w: &mut World| -> Result<(),String> {
                    let call = serde_json::from_value(parse(w,call)?).map_err(|e|e.to_string())?;
                    let binding = serde_json::from_value(parse(w,e.binding)?).map_err(|e|e.to_string())?;
                    let ticket = look::field_text(w,e.ticket);
                    crate::geist::media_controls::permit(w,&call,binding,ticket)
                };
                let message = allow(w).err().unwrap_or_else(|| "Allowed once for 60 seconds. Approve the reviewed ticket to run.".into());
                e.say(w,message);
            });
            look::button(w,row,"Revoke pending permission",move|w| {
                crate::geist::media_controls::revoke(w);
                e.say(w,"Pending media permission cleared.");
            });
        });
        accordion(w,p,"geist-owner-trigger","Events from registered features",move|w,p|{
            let event=input(w,p,"Event name","");
            let age=input(w,p,"Maximum event age in milliseconds","500");
            look::paragraph(w,p,look::SMALL,look::MUTED,
                "Choose an event under Discovered features. Read the names offered by this subject, enter one name and load its fields. The trigger shares the source's permissions.");
            let row=look::wrap_row(w,p);
            e.command(w,row,"Read available events",move|w|Ok(json!({"do":"read","call":parse(w,call)?})));
            e.command(w,row,"Load event fields",move|w|{
                let c=parse(w,call)?;
                Ok(json!({"do":"describe","owner":c["owner"],"member":c["member"]}))
            });
            look::button(w,p,"Use this event",move|w|e.update(w,|w,d|{
                let reply=w.peek(e.reply).ok_or("Load the event fields first")?;
                let member=&reply["contract"];
                let c=parse(w,call)?;
                if member["kind"]!="event" || c["member"]!=member["member"] ||
                    !member["output"]["domain"]["object"].is_object() {
                    return Err("Load the event fields for the selected feature".into());
                }
                if !d["wake"].is_null() {return Err("Choose one trigger. Remove the timer first".into());}
                let name=look::field_text(w,event);
                if name.is_empty() {return Err("Choose one available event".into());}
                graph(d)?["trigger"]=json!({"source":"gesture","event":name,"max_age_ms":parse(w,age)?,
                    "fields":member["output"]["domain"]["object"]});
                d["reads"]["gesture"]=c;
                d["result"]=json!({"read":"/model/ready"});
                Ok(())
            }));
        });
        accordion(w,p,"geist-destinations","Connections, roles and action order",move|w,p|mapping::controls(w,p,e,call));
        if let Some(uid) = selected.clone() {
            let row = look::wrap_row(w,p);
            for (label,member) in [("Generated mirror","media/start"),("Hide feed","media/hide"),
                ("Show feed","media/show"),("Stop feed","media/stop")] {
                let uid = uid.clone();
                look::button(w,row,label,move|w| e.update(w,|_,d| {
                    let args = if member=="media/start" { json!({"instruction":"mirror","frames":600}) } else { Value::Null };
                    d["actions"].as_array_mut().ok_or("Use ordered destinations")?.push(json!({"call":{
                        "owner":"desktop","member":member,"subject":uid,"version":1,"args":args}}));
                    Ok(())
                }));
            }
            accordion(w,p,"geist-input-media","Authorized video and sound",move|w,p|{
                w.part_key(p,"geist-authority");
                let role=input(w,p,"Named source granted to this Square","local-video");
                let text=input(w,p,"Instruction","mirror");
                let adapter=choose(w,p,"Returned fields",&["Caption and score","Label and confidence percent"]);
                let frames=input(w,p,"Maximum frames","600");
                let width=input(w,p,"Width","320");
                let height=input(w,p,"Height","180");
                let lifetime=input(w,p,"Maximum age in milliseconds","50");
                look::paragraph(w,p,look::SMALL,look::MUTED,
                    "The source owner grants one start for these settings, including the worker, photo, sound and instruction. Sharing scores with Rules needs separate approval.");
                let settings=move|w:&World|->Result<super::super::media::Spec,String>{
                    let source=look::field_text(w,role);
                    if source.is_empty(){return Err("Choose a granted input".into());}
                    let command=look::field_text(w,text);
                    let instruction=match command.as_str() {
                        "mirror"|"copy"=>json!(command),
                        _=>json!({"text":command}),
                    };
                    let spec=super::super::media::Spec {
                        source:Some(source),instruction:serde_json::from_value(instruction).map_err(|e|e.to_string())?,
                        processor:if w.peek(adapter)==Some(1) {super::super::media::Adapter::Percent}
                            else {super::super::media::Adapter::Reference},
                        size:[parse(w,width)?.as_u64().and_then(|x|x.try_into().ok()).ok_or("Use a whole width")?,
                              parse(w,height)?.as_u64().and_then(|x|x.try_into().ok()).ok_or("Use a whole height")?],
                        frames:parse(w,frames)?.as_u64().and_then(|x|x.try_into().ok()).ok_or("Use whole frames")?,
                        max_age_ms:parse(w,lifetime)?.as_u64().and_then(|x|x.try_into().ok()).ok_or("Use a whole age")?,
                        ..Default::default()
                    };
                    spec.validate()?;
                    Ok(spec)
                };
                super::super::media::permission::controls(w,p,uid.clone(),settings);
                let square=uid.clone();
                look::button(w,p,"Add media session",move|w|e.update(w,|w,d|{
                    let spec=settings(w)?;
                    d["actions"].as_array_mut().ok_or("Use ordered destinations")?.push(json!({"call":{
                        "owner":"desktop","member":"media/start","subject":square,"version":1,"args":spec}}));
                    Ok(())
                }));
            });
        }
        e.command(w,p,"Browse targets",|_|Ok(json!({"do":"discover","owner":"desktop","query":{}})));
        accordion(w,p,"geist-motion","Object motion",move|w,p| motion_controls(w,p,e,call));
        accordion(w,p,"geist-conversions","From, convert and send",move|w,p| conversions(w,p,e));
        accordion(w,p,"geist-automation","Karma and Commands",move|w,p| automation(w,p,e));
        let row=look::wrap_row(w,p);
        e.command(w,row,"Inspect connections",move|w| Ok(json!({"do":"plan","draft":parse(w,e.draft)?})));
        e.command(w,row,"Import binding",move|w| Ok(json!({"do":"import-binding","document":look::field_text(w,e.draft)})));
        let fields=input(w,p,"Legacy input, output and state descriptions","{}");
        e.command(w,p,"Prepare version 2 draft",move|w|Ok(json!({"do":"migrate","draft":parse(w,e.draft)?,
            "mapping":parse(w,fields)?})));
        let samples = input(w,p,"Recorded readings and replies","{}");
        e.command(w,p,"Rehearse without live calls",move|w|{
            let mut snapshot=parse(w,samples)?;
            if !snapshot.is_object() { return Err("Use named sample fields".into()); }
            snapshot["event"]=parse(w,e.event)?;
            Ok(json!({"do":"rehearse","draft":parse(w,e.draft)?,"snapshot":snapshot}))
        });
        let row=look::wrap_row(w,p);
        e.command(w,row,"Save for this use",move|w|Ok(json!({"do":"install","draft":parse(w,e.draft)?})));
        e.command(w,row,"Compare with saved revision",move|w|Ok(json!({"do":"revision-plan",
            "binding":parse(w,e.binding)?,"draft":parse(w,e.draft)?})));
        e.command(w,row,"Update shared definition",move|w|{
            let reply=w.peek(e.reply).ok_or("Compare the proposed revision first")?;
            let approval=reply["approval"].as_str().ok_or("Compare the proposed revision first")?;
            Ok(json!({"do":"switch","draft":parse(w,e.draft)?,"binding":parse(w,e.binding)?,"approval":approval}))
        });
        look::button(w,row,"Allow saved history",move|w| e.update(w,|_,d|{ graph(d)?["retain"]=json!(true); Ok(()) }));
        look::button(w,row,"Keep only receipts",move|w| e.update(w,|_,d|{ graph(d)?["retain"]=json!(false); Ok(()) }));
    });
}

fn number(unit:&str) -> Value {
    json!({"domain":{"number":{"min":-1e12,"max":1e12,"unit":unit}},
        "unit":unit,"meaning":"Reading","delivery":"value"})
}

fn decimal_domain()->Value {
    json!({"decimal":{"min":{"scale":0,"value":"-1000000000000"},
        "max":{"scale":0,"value":"1000000000000"}}})
}

fn ms_to_ns(w:&World, field:NodeIdx)->Result<String,String>{
    Ok(((positive(w,field,0.,86_400_000.)?*1e6).round() as u64).to_string())
}

fn conversions(w:&mut World,p:NodeIdx,e:Editor) {
    let source = choose(w,p,"From",&["Named reading","Input event","Earlier output","Text instruction"]);
    let from = input(w,p,"Reading, output or instruction","input");
    let field = input(w,p,"Selected field, empty for the whole value","");
    let connection = input(w,p,"Connection name","score");
    let unit = input(w,p,"Unit","1");
    let convert = choose(w,p,"Convert",&["Number","Decimal text","Yes or no to 1 or 0",
        "Vector length","Root mean square","Count","Text","Local model","Service","Persistent worker",
        "Hinge radians to clockwise degrees from top","Hinge speed to clockwise degrees per second","Clockwise torque to local",
        "Number to exact Karma value","Read number from JSON reply","Encode as JSON text","List component","Mean",
        "Convert Karma decimal to number"]);
    let factor=input(w,p,"Scale numerator","1");
    let divisor=input(w,p,"Scale denominator","1");
    let precision=input(w,p,"Decimal places, 0 to 18","3");
    let round=choose(w,p,"Decimal loss",&["Half even","Exact only","Half up","Toward zero","Away from zero"]);
    let pointer=input(w,p,"Field path within JSON reply","/value");
    let component=input(w,p,"Component index starting at zero","0");
    let wire=choose(w,p,"Service input for a new reading",&["Number","Text","Yes or no","Number list"]);
    let answer=choose(w,p,"Service response",&["Number","Text","Yes or no","Number list"]);
    let max_age=input(w,p,"Timed input only, maximum age in milliseconds","");
    let max_skew=input(w,p,"Maximum skew in milliseconds","10");
    let max_window=input(w,p,"Maximum sample span in milliseconds","100");
    let worker_revision=input(w,p,"Provider revision","1");
    let service=choose(w,p,"Service contract",&["General","Stateless and read only"]);
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "For a model or service choose the artifact or provider in the library first. A service receives the selected reading. For a Karma result choose a decimal conversion. Timed inputs use the captured Unix interval and the current activation epoch.");
    look::button(w,p,"Connect to result",move|w|{
        e.update(w,|w,d|{
            let name=look::field_text(w,connection);
            let reading=look::field_text(w,from);
            let path=look::field_text(w,field);
            let label=look::field_text(w,unit);
            let mode=w.peek(convert).unwrap_or_default();
            let g=graph(d)?;
            let mut raw=number(&label);
            let mut out=raw.clone();
            let origin_kind=w.peek(source).unwrap_or_default();
            let origin=match origin_kind {
                0=>json!({"from":"read","name":reading,"path":path}),
                1=>json!({"from":"event","path":path}),
                2=>{
                    let node=g["exports"][&reading]["node"].as_str().ok_or("Choose an earlier connection")?;
                    let port=g["exports"][&reading]["port"].as_str().ok_or("Choose an output")?;
                    raw=g["nodes"][node]["outputs"][port].clone();
                    json!({"from":"output","node":node,"port":port})
                }
                _=>{
                    raw["domain"]=json!({"text":{"bytes":65536}});
                    json!({"from":"literal","value":reading})
                }
            };
            let vector=json!({"list":{"max":65536,"element":number(&label)["domain"]}});
            let mut processor=match mode {
                0=>{out=raw.clone(); json!({"kind":"identity"})}
                1 | 13=>{
                    if mode==1 && origin_kind<2 { raw["domain"]=json!({"text":{"bytes":128}}); }
                    out["meaning"]=raw["meaning"].clone();
                    out["frame"]=raw["frame"].clone();
                    out["domain"]=decimal_domain();
                    let rounding=match w.peek(round).unwrap_or_default(){
                        0=>Some("half-even"),1=>None,2=>Some("half-up"),3=>Some("toward-zero"),
                        _=>Some("away-from-zero"),
                    };
                    json!({"kind":"decimal","numerator":parse(w,factor)?,"denominator":parse(w,divisor)?,
                        "scale":parse(w,precision)?,"rounding":rounding})
                }
                14=>{
                    if origin_kind<2 {raw["domain"]=json!({"text":{"bytes":65536}});}
                    json!({"kind":"parse-json","path":look::field_text(w,pointer)})
                }
                15=>{
                    out["domain"]=json!({"text":{"bytes":65536}});
                    json!({"kind":"json-text"})
                }
                16|17=>{
                    if origin_kind<2 { raw["domain"]=vector; }
                    if mode==16 {
                        if let Some(item)=raw["domain"]["list"].get("element")
                            .or(raw["domain"]["tensor"].get("element")) {
                            out["domain"]=item.clone();
                        }
                        json!({"kind":"component","index":parse(w,component)?})
                    } else {json!({"kind":"mean"})}
                }
                18=>{
                    if origin_kind<2 {raw["domain"]=decimal_domain();}
                    out["meaning"]=raw["meaning"].clone();
                    out["frame"]=raw["frame"].clone();
                    json!({"kind":"real","scale":1.0,"offset":0.0})
                }
                2=>{ if origin_kind<2 {raw["domain"]=json!("boolean");} json!({"kind":"flag"}) }
                3..=5=>{
                    if origin_kind<2 { raw["domain"]=vector; }
                    json!({"kind":match mode {3=>"norm",4=>"root-mean-square",_=>"count"}})
                }
                6=>{
                    if origin_kind<2 { raw["domain"]=json!({"text":{"bytes":65536}}); }
                    out=raw.clone();
                    json!({"kind":"identity"})
                }
                10=>{
                    raw=number("rad");
                    out=number("deg");
                    raw["frame"]=json!("bottom-ccw");
                    out["frame"]=json!("top-cw");
                    json!({"kind":"wrap","scale":-180.0/std::f64::consts::PI,"offset":180.,
                        "period":360.,"lower":-180.})
                }
                11 | 12=>{
                    let speed=mode==11;
                    raw=number(if speed {"rad/s"} else {"N·m"});
                    out=number(if speed {"deg/s"} else {"N·m"});
                    json!({"kind":"real","scale":if speed {-180.0/std::f64::consts::PI} else {-1.0},"offset":0.})
                }
                7=>json!({"kind":"model","artifact":look::field_text(w,e.model),"inputs":["input"],"outputs":["output"]}),
                _=>{
                    let contract=|kind:usize|match kind{
                        1=>json!({"text":{"bytes":65536}}),2=>json!("boolean"),
                        3=>vector.clone(),_=>number(&label)["domain"].clone(),
                    };
                    if origin_kind<2 {raw["domain"]=contract(w.peek(wire).unwrap_or_default());}
                    out["domain"]=contract(w.peek(answer).unwrap_or_default());
                    json!({"kind":"provider","name":look::field_text(w,e.model),
                        "revision":look::field_text(w,worker_revision),"persistent":mode==9,
                        "read_only":w.peek(service)==Some(1)})
                }
            };
            if mode<7 || mode>=10 { processor=json!({"kind":"convert","conversion":processor}); }
            if name=="activation" || name.is_empty() { return Err("Choose a connection name".into()); }
            let mut edge=json!({"source":origin,"field":raw,"disclose":matches!(mode,8|9)});
            if !look::field_text(w,max_age).is_empty() {
                let ns=|field|ms_to_ns(w,field);
                edge["timing"]=json!({"clock":"unix","max_age_ns":ns(max_age)?,
                    "max_span_ns":ns(max_window)?,"skew_ns":ns(max_skew)?});
            }
            g["nodes"][&name]=json!({"processor":processor,"version":1,
                "inputs":{"input":edge},
                "outputs":{"output":out}});
            g["exports"][&name]=json!({"node":name,"port":"output"});
            d["result"]=json!({"read":format!("/model/{name}")});
            Ok(())
        });
    });
    let to=input(w,p,"To argument of last action","/settings/program/cues/0/operation/add_momentum/impulse_ns/2");
    let threshold=input(w,p,"Optional minimum score","");
    look::button(w,p,"Connect to argument",move|w|e.update(w,|w,d|{
        let name=look::field_text(w,connection);
        let g=&d["runtime"]["graph"];
        let node=g["exports"][&name]["node"].as_str().ok_or("Choose a connection")?;
        let port=g["exports"][&name]["port"].as_str().ok_or("Choose a result field")?;
        let domain=g["nodes"][node]["outputs"][port]["domain"].clone();
        let action=d["actions"].as_array_mut().and_then(|a|a.last_mut()).ok_or("Choose an action")?;
        let path=look::field_text(w,to);
        let value=json!({"read":format!("/model/{name}")});
        if !path.is_empty() {
            if action["call"]["args"].pointer(&path).is_none(){return Err("Choose an existing argument".into());}
            let existing=&action["slots"][&path]["domain"];
            let domain=if existing.is_null() {domain} else {existing.clone()};
            action["slots"][path]=json!({"domain":domain,"value":value});
        }
        if !look::field_text(w,threshold).trim().is_empty() {
            let lower=positive(w,threshold,-1e12,1e12)?;
            action["when"]=json!({"not":{"less":[value,{"literal":lower}]}});
        }
        Ok(())
    }));
}

fn automation(w:&mut World,p:NodeIdx,e:Editor) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "A Rule can invoke this revision. signal(@name) reads a saved sample. signal_available(@name) tests freshness. query_geist(@name) asks a read-only behavior for a fresh value.");
    let channel=input(w,p,"Program event channel","button");
    let event=choose(w,p,"Publish when",&["Owner event arrives","Timer reaches a boundary","Training completes"]);
    look::button(w,p,"Connect this event to Karma Programs",move|w|e.update(w,|w,d|{
        let kind = ["owner", "boundary", "job"].get(w.peek(event).unwrap_or_default())
            .ok_or("Choose a Program event")?;
        graph(d)?["channel"]=json!({"kind":kind,
            "name":look::field_text(w,channel)});
        Ok(())
    }));
    let condition=input(w,p,"Condition","");
    let threshold=input(w,p,"Threshold","!=0");
    accordion(w,p,"geist-signals","Offer an operand to Karma",move|w,p|{
        let slug=input(w,p,"Signal slug","forecast");
        let title=input(w,p,"Signal name","Forecast");
        let output=input(w,p,"Named output to publish","score");
        let unit=input(w,p,"Unit UID, empty for dimensionless","");
        let ttl=input(w,p,"Maximum age in milliseconds","5000");
        let confidence=input(w,p,"Minimum confidence in parts per million","0");
        let prefix=input(w,p,"Earlier Condition reading to share, optional","");
        let function=input(w,p,"Reading function for that operand","quantity");
        let input_name=input(w,p,"Name in the fresh calculation","stock");
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "For example, in @stock * query_geist(@estimate) send the earlier quantity as stock. The calculation can read /event/inputs/stock/value. Missing or skipped readings stop the calculation.");
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Use a saved stateless calculation for fresh readings. A published output is prepared for the next revision. Connect all outputs before updating and enabling that revision. Each Rule using a fresh reading needs its own grant.");
        for (label,publish) in [("Create fresh reading",false),("Create Signal and connect output",true)] {
            e.command(w,p,label,move|w|{
                let unit=look::field_text(w,unit);
                let mut req=json!({"do":"output-signal","binding":parse(w,e.binding)?,
                    "slug":look::field_text(w,slug),"head":look::field_text(w,title),
                    "unit":(!unit.trim().is_empty()).then_some(unit),
                    "ttl_ms":parse(w,ttl)?,"minimum_confidence_ppm":parse(w,confidence)?});
                if publish {
                    req["draft"]=parse(w,e.draft)?;
                    req["output"]=json!(look::field_text(w,output));
                } else {
                    let source=look::field_text(w,prefix);
                    if !source.is_empty() {
                        let key=look::field_text(w,input_name);
                        req["arguments"][key]=json!({"from":"reading","function":look::field_text(w,function),
                            "reference":source.trim_start_matches('@'),"window_seconds":null});
                    }
                }
                Ok(req)
            });
        }
        look::button(w,p,"Insert returned operand into Condition",move|w|{
            if let Some(reply)=w.peek(e.reply) && let Some(expr)=reply["condition"].as_str() {
                let previous=look::field_text(w,condition);
                w.set_field_text(condition,&format!("{previous}{expr}"));
            } else { e.say(w,"Create an operand first"); }
        });
    });
    let target=input(w,p,"Target Record","");
    let op=choose(w,p,"Consequence",&["Decide once","Start","Stop","Train","Experiment"]);
    let mode=choose(w,p,"Approval",&["Review each proposal","Apply within granted limits"]);
    let carried=input(w,p,"Name for the carried value","result");
    let extra = input(w,p,"Additional named arguments","{}");
    let observed = input(w,p,"Optional name for a Condition reading","");
    let reference = input(w,p,"Reading slug or UID","");
    let function = input(w,p,"Reading function","quantity");
    let window = input(w,p,"Optional window in seconds","");
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Only readings used by this occurrence are available. The behavior receives each typed value under /event/inputs/name. A skipped branch supplies no value.");
    e.command(w,p,"Create and link Rule",move|w|{
        let operation=["decide","start","stop","train","experiment"][w.peek(op).unwrap_or_default()];
        let mut inputs=parse(w,extra)?;
        if !inputs.is_object() { return Err("Supply a list of named arguments as an object".into()); }
        let name=look::field_text(w,carried);
        if !name.is_empty() {
            if inputs.get(&name).is_some() { return Err("Duplicate carried argument".into()); }
            inputs[name]=json!({"from":"carry"});
        }
        let name=look::field_text(w,observed);
        if !name.is_empty() {
            if inputs.get(&name).is_some() { return Err("Duplicate reading argument".into()); }
            let seconds=look::field_text(w,window);
            let duration=if seconds.is_empty() {None} else {Some(seconds.parse::<i64>().map_err(|_|"Choose integer seconds")?)};
            inputs[name]=json!({"from":"reading","function":look::field_text(w,function),
                "reference":look::field_text(w,reference).trim_start_matches('@'),"window_seconds":duration});
        }
        Ok(json!({"do":"rule","binding":parse(w,e.binding)?,"condition":look::field_text(w,condition),
            "threshold":look::field_text(w,threshold),"target":look::field_text(w,target),"operation":operation,
            "review":w.peek(mode)==Some(0),"inputs":inputs,"ticket":Pid::generate().ulid()}))
    });
    e.command(w,p,"Show linked Rules",move|w| Ok(json!({"do":"uses","binding":parse(w,e.binding)?})));
    let rule=input(w,p,"Existing Rule","");
    let revision=input(w,p,"Rule revision","1");
    let row=look::wrap_row(w,p);
    for (label,allow) in [("Allow Rule",true),("Withdraw Rule",false)] {
        e.command(w,row,label,move|w|Ok(json!({"do":"link-rule","binding":parse(w,e.binding)?,
            "rule":look::field_text(w,rule),"revision":parse(w,revision)?,"allow":allow})));
    }
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Commands run with your system access. Choose a trusted program that reads one version 2 request on standard input. Only the selected fields are sent.");
    e.command(w,p,"Inspect saved Commands",|_|Ok(json!({"do":"read","call":{
        "owner":"engine","member":"inspect-karma-commands","version":1}})));
    let choice=w.signal(None::<usize>);
    dropdown(w,p,DropdownDef{name:"Command",placeholder:"Choose a saved Command"},move|w|{
        let reply=w.get(e.reply);
        reply["data"]["commands"].as_array().into_iter().flatten()
            .map(|c|Arc::from(c["head"].as_str().unwrap_or("Saved Command"))).collect()
    },move|w|w.get(choice),move|w,i|{w.set(choice,Some(i));});
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "The selected program runs with your operating system access. It receives only the selected reading on standard input. Review the program, arguments and host in the response. The program must support the version 2 request and reply format.");
    let reading=input(w,p,"Disclose this numeric reading","input");
    look::button(w,p,"Use pinned Command",move|w|e.update(w,|w,d|{
        let data=w.peek(e.reply).ok_or("Inspect Commands first")?;
        let selected=w.peek(choice).flatten().ok_or("Choose a saved Command")?;
        let command=&data["data"]["commands"][selected];
        if !command["host"].is_string() { return Err("Choose a Command pinned to this Cell".into()); }
        let g=graph(d)?;
        g["nodes"]["command"]=json!({"version":1,"processor":{"kind":"command","uid":command["uid"],
            "revision":command["revision"],"host":command["host"]},
            "inputs":{"input":{"field":number("1"),"disclose":true,
                "source":{"from":"read","name":look::field_text(w,reading),"path":""}}},
            "outputs":{"output":number("1")}});
        g["exports"]["answer"]=json!({"node":"command","port":"output"});
        d["result"]=json!({"read":"/model/answer"});
        Ok(())
    }));
}


pub(super) fn karma(w:&mut World,p:NodeIdx,e:Editor,draft:lince_life::karma::BehaviorDraft) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Edit the rule field and place the caret first. Use a named reading in the Condition, or insert a binding after a target such as @chair. Saving the rule and granting its revision are separate steps.");
    let name=input(w,p,"Signal slug or UID","");
    let row=look::wrap_row(w,p);
    for (label,op) in [("Saved sample","signal"),("Fresh calculation","query_geist"),
        ("Available","signal_available")] {
        let add=draft.insert.clone();
        look::button(w,row,label,move|w|{
            let text=look::field_text(w,name);
            let slug=text.trim().trim_start_matches('@');
            if slug.is_empty() || !slug.bytes().all(|b|b.is_ascii_alphanumeric()||b"-._".contains(&b)) {
                return e.say(w,"Choose a Signal slug or UID");
            }
            add(w,0,&format!("{op}(@{slug})"));
        });
    }
    let op=choose(w,p,"Insert a Consequence",&["Decide","Start","Stop","Experiment","Train"]);
    let how=choose(w,p,"Effect policy",&["Wait for my review","Apply authorized actions"]);
    let inputs=input(w,p,"Argument sources",r#"{"result":{"from":"carry"}}"#);
    look::button(w,p,"Insert saved behavior",move|w|{
        let build=||->Result<String,String>{
            let id:nucleus::geist::Revision=serde_json::from_value(parse(w,e.binding)?).map_err(|_|"Choose a saved behavior")?;
            let operation=["decide","start","stop","experiment","train"][w.peek(op).unwrap_or_default()];
            let value=json!({"uid":id.uid,"revision":id.revision,"operation":operation,
                "budget_ms":parse(w,e.draft)?["budget_ms"],"review":w.peek(how)==Some(0),
                "inputs":parse(w,inputs)?});
            let binding:nucleus::karma::GeistBinding=serde_json::from_value(value).map_err(|e|e.to_string())?;
            binding.validate()?;
            Ok(format!(": geist({})",serde_json::to_string(&binding).map_err(|e|e.to_string())?))
        };
        match build() {Ok(t)=>(draft.insert)(w,2,&t),Err(reason)=>e.say(w,reason)}
    });
    let command=draft.command;
    look::status(w,p,"Selected Command",move|w| {
        let item=w.get(command).and_then(|s|serde_json::from_str::<Value>(&s).ok());
        match item {
            None=>Arc::<str>::from("Choose Use in behavior in the Commands panel."),
            Some(v)=>Arc::<str>::from(format!("{} · revision {} · {}",
                v["name"].as_str().unwrap_or("Program"),v["revision"],v["host"].as_str().unwrap_or_default())),
        }
    });
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "The selected Command runs with your system access. Only use a program that accepts the version 2 stdin format. Input comes from the numeric input property of the event.");
    look::button(w,p,"Connect selected Command",move|w|e.update(w,|w,d|{
        let details=w.peek(command).flatten().ok_or("Choose a Command")?;
        let c=nucleus::geist::graph::decode(details.as_bytes())?;
        let g=graph(d)?;
        g["nodes"]["command"]=json!({"version":1,"processor":{"kind":"command","uid":c["uid"],
            "revision":c["revision"],"host":c["host"]},
            "inputs":{"input":{"field":number("1"),"disclose":true,
                "source":{"from":"event","path":"/input"}}},"outputs":{"output":number("1")}});
        g["exports"]["answer"]=json!({"node":"command","port":"output"});
        d["result"]=json!({"read":"/model/answer"});
        Ok(())
    }));
}

