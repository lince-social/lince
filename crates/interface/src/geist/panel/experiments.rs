//! Numeric experiments and the independent native solvers share the same
//! bounded study worker and reviewed Rule action.
use super::*;
mod actuator;
use lince_laboratory::geist::{
    engineering::document::METHOD,
    runtime::{VisitPlan, Will},
    scenarios::{bridge, chair, portable},
};

fn request(w: &World, form: NodeIdx) -> Result<Value, String> {
    let data = parse(w, form)?;
    Ok(json!({"method":METHOD.name, "input":{"json":{"operation":"experiment","study":data}},
        "parameters":"", "inline_json":true}))
}

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor, uid: Option<&str>) {
    accordion(w,p,"geist-kernel","Timed inputs and physical ports",move |w,p| {
        let examples=lince_laboratory::geist::logic::describe();
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "The form runs privately on the simulation clock. The example doubles a reading in millimetres and delivers metres after a timer and an output delay. Inspect the result at /reads/form/outputs/target. The port example tests a connection and returns /reads/ports/sample in the receiving unit.");
        for (member,label) in [("form","Timed form"),("ports","Port connection")] {
            let args=input(w,p,label,&examples[member]["example"].to_string());
            let row=look::wrap_row(w,p);
            let call=move|w:&World|->Result<Value,String> {
                Ok(json!({"owner":"laboratory","member":member,"version":1,"args":parse(w,args)?}))
            };
            e.command(w,row,"Read offer",move|w|Ok(json!({"do":"offer","call":call(w)?})));
            e.command(w,row,"Evaluate",move|w|Ok(json!({"do":"read","call":call(w)?})));
            look::button(w,row,"Add reading",move|w|e.update(w,|w,draft| {
                let readings=draft["reads"].as_object_mut().ok_or("Use a draft with named readings")?;
                if readings.contains_key(member) {
                    return Err(format!("Rename the existing {member} reading first"));
                }
                readings.insert(member.into(),call(w)?);
                Ok(())
            }));
        }
    });
    let bench = uid.unwrap_or_default().to_owned();
    accordion(w, p, "geist-motion-axis", "Mechanical inputs and playback",
        move |w, p| actuator::controls(w, p, e, bench.clone()));
    accordion(w, p, "geist-occupied-site", "Occupied site and saved visit",
        move |w, p| occupied(w, p, e));
    let placement=uid.unwrap_or_default().to_owned();
    accordion(w,p,"geist-area-crossing","Area entry and exit",move |w,p| {
        use crate::geist::area;
        look::paragraph(w,p,look::SMALL,look::MUTED,
            "Choose the Area and one local placement. Only a committed crossing starts the rule. A drag preview, an initial occupant or a member excluded by the Area never triggers it. The event payload supplies member, inside, tick and generation.");
        let area=input(w,p,"Area placement UID",&placement);
        let member=input(w,p,"Member placement UID","");
        let which=w.signal(0usize);
        lince_controls::select(w,p,"Boundary",vec![Arc::from("Entered"),Arc::from("Left")],which);
        let source=move|w:&World| -> Result<Call,String> {
            let pair=|n|Pid::from_ulid(look::field_text(w,n).trim())
                .ok_or("Choose a local placement UID");
            let (a,b)=(pair(area)?,pair(member)?);
            if a==b { return Err("Choose another placement as the member".into()); }
            Ok(area::source(a.ulid(),b.ulid()))
        };
        let row=look::wrap_row(w,p);
        e.command(w,row,"Read membership",move|w|Ok(json!({"do":"read","call":source(w)?})));
        look::button(w,row,"Use crossing in draft",move|w| {
            e.update(w,|w,d| {
                let name=area::EVENTS.get(w.peek(which).unwrap_or(0)).ok_or("Choose a boundary")?;
                area::trigger(d,source(w)?,name)
            });
        });
    });
    let subject = uid.unwrap_or_default().to_string();
    accordion(w, p, "geist-area-group", "Area membership and group motion", move |w, p| {
        look::paragraph(w, p, look::SMALL, look::MUTED,
            "Select a local bench and inspect the current membership. Live follows committed changes. Snapshot freezes the initial members. Use listed, inside, both or either with explicit exclusions. The same grant must cover every member of a group motion.");
        let target = input(w, p, "Group bench UID", &subject);
        let group = input(w, p, "Area and group selectors", &json!({
            "group":{"id":"room","mode":"live","by":"occurrence","capacity":64,
                "definitions":{"seats":{"any":[{"named":"Chair"},{"named":"Stool"}]}},
                "listed":{"group":"seats"},"excluded":"none","remember_ms":2000},
            "selection":"*","settings":{"area":{"scope":"Both","centre_m":[0,0,0],
                "half_m":[3,3,3],"margin_m":0.02}}
        }).to_string());
        let effect = input(w, p, "Movement for every eligible occurrence", &json!({
            "move_object":{"relative":true,"space":"world","coordinates_m":[0,0,0.1],
                "axis":[0,0,1],"angle_rad":0,"duration_ns":500000000}
        }).to_string());
        let row = look::wrap_row(w, p);
        let select = move |w: &World| -> Result<Value, String> {
            let subject = look::field_text(w,target);
            if subject.trim().is_empty() { return Err("Enter the local bench UID".into()); }
            Ok(json!({"owner":"desktop","subject":subject.trim(),"version":1,
                "member":"bench/group","args":parse(w,group)?}))
        };
        e.command(w, row, "Inspect group", move |w| Ok(json!({"do":"read","call":select(w)?})));
        look::button(w, row, "Filter by Records", move |w| {
            match parse(w,group) {
                Ok(mut data) if data["group"].is_object() => {
                    data["subscription"] = json!({"query":{"source":"record","where":[]},"capacity":256});
                    data["group"]["listed"] = json!("query");
                    put(w,group,&data);
                    e.say(w,"Edit the Protein predicates, then inspect the complete membership");
                }
                _ => e.say(w, "Choose a group before adding a query"),
            }
        });
        look::button(w, row, "Add group reading", move |w| {
            e.update(w, |w, draft| {
                if draft.get("reads").is_none() { draft["reads"] = json!({}); }
                let reads = draft["reads"].as_object_mut().ok_or("Use named readings")?;
                reads.insert("group".into(), select(w)?);
                Ok(())
            });
        });
        look::button(w, row, "Add group action", move |w| {
            e.update(w, |w, draft| {
                let mut call = select(w)?;
                if !call["args"].is_object() { return Err("Use the group argument object".into()); }
                call["args"]["effect"] = parse(w,effect)?;
                if draft.get("actions").is_none() { draft["actions"] = json!([]); }
                draft["actions"].as_array_mut().ok_or("Use a list of actions")?
                    .push(json!({"call":call,"review":true}));
                Ok(())
            });
        });
    });
    accordion(w, p, "geist-evidence", "Compare motion and control", move |w, p| {
        look::paragraph(w, p, look::SMALL, look::MUTED,
            "Choose an editable input. The comparison uses the same inputs for assisted and ordinary motion. Inspect the unassisted run before choosing a design.");
        let contact = json!({"contact":{"design":chair::Design::default(),"response":"MovingMass",
            "pushes":[{"floor":"Timber","force_n":20,"height_m":0.6},
                {"floor":"Tile","force_n":-20,"height_m":0.9},
                {"floor":"Tile","force_n":30,"height_m":0.9}]}});
        let form = input(w, p, "Experiment JSON", &contact.to_string());
        let row = look::wrap_row(w, p);
        let boards = (1..=3).map(|id| json!({"id":id,"incarnation":1,
            "board":{"mass_kg":0.2,"height_m":0.9,"speed_m_s":0.0}})).collect::<Vec<_>>();
        let members = (1..=3).map(|id| json!({"id":id,"xy_m":[f64::from(id)-1.5,0],
            "listed":id != 2,"excluded":id == 3,"grant":"Granted"})).collect::<Vec<_>>();
        let group = json!({"area":{"mode":"Inside","half_m":[1,1,1],"margin_m":0.02,
            "remember_ms":1000,"action_budget":8,"bodies":boards,"boundaries":[
                {"at_ms":0,"elapsed_ms":0,"centre_m":[0,0,1],"members":members,"ask":[
                    {"id":1,"target_m":1,"deliver":2,"valid_ms":40,"wall_budget_ms":50},
                    {"id":2,"target_m":1,"deliver":0,"valid_ms":20,"wall_budget_ms":50}]},
                {"at_ms":10,"elapsed_ms":5,"centre_m":[0.8,0,1],"members":members},
                {"at_ms":20,"elapsed_ms":10,"centre_m":[0,0,1],"members":members}
            ]}});
        for (label, data) in [
            ("Moving Area", group),
            ("Contact loads", contact),
            ("Repair with stock", json!({"repair":{"outriggers":2,"rubber_feet":4,"stiffeners":2}})),
            ("Shared room", json!({"signals":{"plan":VisitPlan::for_will(Will::Communicating),
                "wills":["Shy","Playful","Careful","Communicating"]}})),
            ("Moving load", json!({"crossing":{"stream":bridge::Stream::default(),"policy":"Central",
                "offsets_m":[0.0,0.15],"removed":[]}})),
            ("Local coordination", json!({"crossing":{"stream":bridge::Stream::default(),
                "policy":{"Neighbours":{"delay_ticks":2,"drop_sender":3}},
                "offsets_m":[0.0,0.15],"removed":[3]}})),
        ] {
            look::button(w, row, label, move |w| put(w, form, &data));
        }
        if let Ok(drawings) = portable::drawings() {
            let row = look::wrap_row(w, p);
            for drawing in drawings {
                let label = drawing.name.clone();
                let data = json!({"drawing":drawing});
                look::button(w, row, &label, move |w| put(w, form, &data));
            }
        }
        let row = look::wrap_row(w, p);
        e.command(w, row, "Compare experiment", move |w| {
            Ok(json!({"do":"model","task":{"study":request(w,form)?}}))
        });
        look::button(w, row, "Transfer first role", move |w| {
            let result = parse(w, form).and_then(|data| {
                let drawing: portable::Drawing = serde_json::from_value(data["drawing"].clone())
                    .map_err(|_| "Choose a numeric drawing first")?;
                let source = drawing.resolve()?;
                let first = source.variants.first().ok_or("Add a variant first")?;
                let role = first.roles.first().ok_or("Add a role first")?;
                let mut destination = source.clone();
                destination.start.schema.identity.push_str("/copy");
                destination.name.push_str(" copy");
                Ok(json!({"transfer":{"source":source,"destination":destination,
                    "variant":first.name,"role":role.name,"destination_variant":first.name,
                    "destination_role":role.name,"observe":role.observe,"control":role.control,
                    "accepted_assumptions":null}}))
            });
            match result {
                Ok(data) => put(w, form, &data),
                Err(msg) => e.say(w, msg),
            }
        });
        look::button(w, row, "Add experiment action", move |w| {
            e.update(w, |w, d| {
                if d.get("actions").is_none() { d["actions"] = json!([]); }
                d["actions"].as_array_mut().ok_or("Use an action list")?.push(json!({
                    "call":{"owner":"laboratory","member":"study","version":1,"args":request(w,form)?},
                    "review":true
                }));
                Ok(())
            });
        });
        look::paragraph(w, p, look::SMALL, look::MUTED,
            "Transfer creates an editable copy. Choose the destination role and map existing readings and controls in source order. Changes to units or period require a fresh binding. A private comparison grants no authority.");
    });
}

fn occupied(w: &mut World, p: NodeIdx, e: Editor) {
    use crate::geist::design::occupied_args;
    use lince_laboratory::geist::site::{Study, project, synthetic_views};
    look::paragraph(w, p, look::SMALL, look::MUTED,
        "Use a new branch for the first feasible layout and its furnished room. The editable example uses generated survey data. Proxy sizes are in metres by stock lot. Keeping the trial writes the placement, imported stock and replay together.");
    let branch = input(w, p, "Occupied branch", "room study");
    let args = input(w, p, "Brief, survey and furnishing sizes", &occupied_args().to_string());
    let lot = input(w, p, "Imported lot or part ID", "1000004");
    let call = move |w: &World, member: &str, args: Value| -> Result<Value, String> {
        let name = look::field_text(w, branch);
        if name.trim().is_empty() || name.trim() != name {
            return Err("Enter the branch without surrounding spaces".into());
        }
        Ok(json!({"owner":"design","subject":name,"version":1,"member":member,"args":args}))
    };
    let row = look::wrap_row(w, p);
    look::button(w, row, "Reset sample", move |w| put(w, args, &occupied_args()));
    look::button(w, row, "Use generated views", move |w| {
        let mut data = occupied_args();
        let s = Study::default();
        data["occupied"]["observation"] = json!(project::Observation {
            pin: s.capture, now_ns:s.now_ns, max_age_ns:s.max_age_ns, match_radius_m:0.1,
            source: project::Source::Views { registration:s.registration, views:synthetic_views() },
        });
        put(w, args, &data);
        e.say(w, "The calibrated example is ready for review. Geometry will come from the views.");
    });
    look::button(w, row, "Use surveyed study", move |w| {
        let Some(reply) = w.peek(e.reply) else { return };
        let study = reply["state"]["receipts"].as_array().and_then(|r| r.last())
            .map(|r| &r["outcome"]["Study"]).filter(|s| s.is_object())
            .or_else(|| reply.get("Study").filter(|s| s.is_object()));
        let Some(study) = study else {
            e.say(w,"Choose a site trial whose last operation derives a study from its survey.");
            return;
        };
        let Ok(mut data) = parse(w,args) else { e.say(w, "Check the occupied draft."); return; };
        let Some(room) = data.get_mut("occupied").and_then(Value::as_object_mut) else {
            e.say(w,"Start an occupied draft first.");
            return;
        };
        room.remove("observation");
        room.insert("study".into(), study.clone());
        put(w,args,&data);
        e.say(w, "Review the imported study and its timber grades before adopting a layout.");
    });
    super::design::review_room(w, p, e, branch, args, lot);
    let row = look::wrap_row(w, p);
    for (label, view) in [
        ("Compare visits", "comparison"), ("Resume checkpoint", "resume"),
        ("Public summary", "viewer"), ("Private site package", "package"),
    ] {
        e.command(w, row, label, move |w| {
            Ok(json!({"do":"read","call":call(w,"project",json!({"visit":view}))?}))
        });
    }
    e.command(w, row, "More samples", move |w| {
        let reply = w.peek(e.reply).ok_or("Compare the visits first")?;
        let offset = reply["visit"]["next"].as_u64().ok_or("No further samples")?;
        let args = json!({"visit":"comparison","offset":offset,"head":reply["head"]});
        Ok(json!({"do":"read","call":call(w,"project",args)?}))
    });
    let row = look::wrap_row(w,p);
    for (label, member, field) in [("Inspect stock","project","lot"),("Inspect placement","project","part")] {
        e.command(w, row, label, move |w| {
            let id = look::field_text(w,lot).trim().parse::<u64>().map_err(|_| "Choose a lot number")?;
            Ok(json!({"do":"read","call":call(w,member,json!({(field):id}))?}))
        });
    }
    e.command(w, row, "Open saved scene", move |w| {
        Ok(json!({"do":"read","call":call(w,"scene",json!({}))?}))
    });
    let fork = input(w,p,"New private site branch","offline room study");
    let ledger = input(w,p,"New stock branch number","938");
    e.command(w,p,"Preview offline branch",move |w| {
        let reply = w.peek(e.reply).ok_or("Choose Private site package first")?;
        if reply["format"] != "native" || !reply["data"].is_object() {
            return Err("Choose Private site package first".into());
        }
        let next = look::field_text(w,fork);
        if next.trim().is_empty() || next.trim() == look::field_text(w,branch) {
            return Err("Give the offline branch a new name".into());
        }
        let id = look::field_text(w,ledger).trim().parse::<u64>().map_err(|_| "Choose a new stock branch number")?;
        Ok(json!({"do":"site","branch":next.trim(),"operation":{"do":"draft",
            "package":reply["data"],"ledger_branch":id}}))
    });
    look::paragraph(w, p, look::SMALL, look::MUTED,
        "Compare visits pairs assisted and ordinary readings at each sample time. Resume repeats the saved checkpoint in a fresh worker. Only Public summary omits site identities, measurements and stock. The private package can seed an offline site branch.");
}
