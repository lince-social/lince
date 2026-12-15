//! A view of the ordinary binding, shared by manual, Karma and model routes.
use super::*;
use nucleus::geist::{Draft,graph::signature};

fn brief(v:&Value)->String {
    match v {
        Value::Null=>"unavailable".into(),
        Value::Array(a) if a.len()>6=>format!("{} values",a.len()),
        Value::Object(m) if m.len()>6=>format!("{} fields",m.len()),
        _=>{
            let mut text=v.to_string();
            if text.len()>128 { text.truncate(text.floor_char_boundary(128)); text.push('…'); }
            text
        }
    }
}

fn describe(source:&Value)->String {
    let s=|name:&str|source[name].as_str().unwrap_or_default();
    match s("from") {
        "read"=>format!("{}{}",s("name"),s("path")),
        "event"=>format!("event{}",s("path")),
        "output"=>format!("{}.{}",s("node"),s("port")),
        "previous"=>format!("previous {}",s("name")),
        "literal"=>brief(&source["value"]),
        _=>"formula".into(),
    }
}

fn transform(w:&mut World, e:Editor, f:impl FnOnce(&mut Draft)->Result<(),String>) {
    e.update(w,|_,d|{
        graph(d)?;
        let mut typed=serde_json::from_value(d.take()).map_err(|err|err.to_string())?;
        f(&mut typed)?;
        *d=serde_json::to_value(typed).map_err(|err|err.to_string())?;
        Ok(())
    });
}

pub(super) fn controls(w:&mut World,p:NodeIdx,e:Editor,call:NodeIdx) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Rehearse with a recording to see input, converted output and age. Select a feature to replace a role. The new mapping stays in this draft until you save it.");
    let row=look::wrap_row(w,p);
    look::button(w,row,"Refresh from draft",move|w|match parse(w,e.draft) {
        Ok(d)=>w.set(e.view,Arc::new(d)),
        Err(err)=>e.say(w,err),
    });
    look::button(w,row,"Assign roles by subject",move|w|transform(w,e,Draft::assign_roles));
    let role=input(w,p,"Role name","role-1");
    let members=input(w,p,"Replacement subjects in order, one per line","");
    let rename=input(w,p,"New role name","carriage");
    look::button(w,p,"Rename role",move|w| {
        let (old,new)=(look::field_text(w,role),look::field_text(w,rename));
        transform(w,e,|typed|{
            let nucleus::geist::Runtime::Graph(g)=&mut typed.runtime else {return Err("Choose a graph".into())};
            if g.roles.contains_key(&new) {return Err("Choose an unused role name".into());}
            let r=g.roles.remove(&old).ok_or("Choose a role to rename")?;
            g.roles.insert(new,r);
            typed.validate()
        });
    });
    let row=look::wrap_row(w,p);
    for (label,selected) in [("Use selected subject",true),("Use listed subjects",false)] {
        e.command(w,row,label,move|w|{
            let d=parse(w,e.draft)?;
            let role=look::field_text(w,role);
            let current=&d["runtime"]["graph"]["roles"][&role];
            let members=if selected {
                let c=parse(w,call)?;
                if c["owner"]!=current["owner"] {return Err("Choose a subject from this role's owner".into());}
                vec![target(w,call)?]
            } else {
                look::field_text(w,members).lines().map(|line|line.trim().to_owned()).collect()
            };
            Ok(json!({"do":"retarget","draft":d,"role":role,"members":members}))
        });
    }
    let offset=w.signal(0usize);
    let row=look::wrap_row(w,p);
    for (label,forward) in [("Previous connections",false),("Next connections",true)] {
        look::button(w,row,label,move|w| {
            let n=w.peek(offset).unwrap_or_default();
            w.set(offset,if forward {n.saturating_add(8)} else {n.saturating_sub(8)});
        });
    }
    w.effect(move|w|{
        let d=w.get(e.view);
        let reply=w.get(e.reply);
        let g=&d["runtime"]["graph"];
        let roles=g["roles"].as_object();
        let nodes=g["nodes"].as_object();
        let actions=d["actions"].as_array();
        let count=roles.map_or(0,|x|x.len())+nodes.map_or(0,|x|x.len())+actions.map_or(0,Vec::len);
        let page=w.get(offset).min(count.saturating_sub(1)/8*8);
        let entries=page..(page+8).min(count);
        let current=reply["digest"].as_str().is_some_and(|digest|
            serde_json::from_value::<Draft>((*d).clone()).ok().and_then(|s|signature(&s).ok()).as_deref()==Some(digest));
        let sample=current && reply["samples"].is_object();
        let when=g["trigger"]["event"].as_str().map(str::to_owned).unwrap_or_else(||
            d["wake"]["period_ms"].as_u64().map(|n|format!("every {n} ms"))
                .unwrap_or_else(||"on request".into()));
        look::paragraph(w,p,look::SMALL,look::MUTED,&format!(
            "{count} entries · page {} of {} · {when}",page/8+1,count.div_ceil(8).max(1)));
        let mut index=0usize;
        for (name,r) in roles.into_iter().flatten() {
            index+=1;
            if !entries.contains(&(index-1)) {continue;}
            look::paragraph(w,p,look::SMALL,look::INK,&format!(
                "{} · {} · {} · reads {} · actions {}",name,r["owner"].as_str().unwrap_or(""),
                brief(&r["members"]),brief(&r["reads"]),brief(&r["actions"])));
            let name=name.clone();
            let ids=r["members"].as_array().into_iter().flatten().filter_map(Value::as_str)
                .collect::<Vec<_>>().join("\n");
            look::button(w,p,"Edit this role",move|w|{
                w.set_field_text(role,&name);
                w.set_field_text(members,&ids);
            });
        }
        for (name,n) in nodes.into_iter().flatten() {
            index+=1;
            if !entries.contains(&(index-1)) {continue;}
            let kind=n["processor"]["conversion"]["kind"].as_str()
                .or(n["processor"]["kind"].as_str()).unwrap_or("unknown");
            let from=n["inputs"].as_object().into_iter().flatten().take(8)
                .map(|(field,x)|format!("{field} from {}",describe(&x["source"]))).collect::<Vec<_>>().join(", ");
            let to=n["outputs"].as_object().into_iter().flatten().take(8)
                .map(|(key,x)|format!("{name}.{key} {}",x["unit"].as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ");
            look::paragraph(w,p,look::SMALL,look::INK,&format!("{from} → {kind} → {to} · {when}"));
            if matches!(kind,"provider"|"service-v1"|"structured-v1"|"command") {
                let processor=&n["processor"];
                let target=if kind=="command" {
                    format!("Command {} on {} with system access",processor["uid"].as_str().unwrap_or("?"),
                        processor["host"].as_str().unwrap_or("?"))
                } else {
                    format!("Provider {} · maximum cost {} millionths of a dollar",
                        processor["name"].as_str().or_else(||processor["provider"].as_str()).unwrap_or("?"),
                        processor["max_microusd"].as_u64().unwrap_or(0))
                };
                let retention=if g["retain"]==true {"save history"}else{"keep only receipts"};
                look::paragraph(w,p,look::SMALL,look::INK,&format!("{target} · {retention}"));
                if let Some(sink)=reply["disclosures"].as_array().filter(|_|current)
                    .and_then(|rows|rows.iter().find(|v|v["node"]==name.as_str()))
                    && let Some(inputs)=sink["upstream"].as_array() {
                    let upstream=inputs.iter().filter_map(Value::as_u64)
                        .filter_map(|i|reply["order"][i as usize].as_str()).collect::<Vec<_>>();
                    if !upstream.is_empty() {
                        for chunk in upstream.chunks(8) {
                            look::paragraph(w,p,look::SMALL,look::MUTED,
                                &format!("Depends on {}",chunk.join(", ")));
                        }
                    }
                } else {
                    look::paragraph(w,p,look::SMALL,look::MUTED,
                        "Inspect connections to review upstream data and conditions.");
                }
            }
            if sample {
                let row=&reply["samples"][name];
                let age=row["maximum_age_ns"].as_str().map(|ns|format!(" · oldest {ns} ns"))
                    .unwrap_or_default();
                let info=if row.is_null() {"Skipped in this recording".to_string()} else {
                    format!("{} → {}{age}",brief(&row["before"]),brief(&row["after"]))
                };
                look::paragraph(w,p,look::SMALL,look::MUTED,&info);
            }
        }
        for (i,a) in actions.into_iter().flatten().enumerate() {
            index+=1;
            if !entries.contains(&(index-1)) {continue;}
            let c=&a["call"];
            let gate=if a["when"].is_null() {when.clone()} else {brief(&a["when"])};
            look::paragraph(w,p,look::BODY,look::INK,&format!(
                "{}. {} · {} → {} · {gate}",i+1,c["owner"].as_str().unwrap_or(""),
                c["member"].as_str().unwrap_or(""),c["subject"].as_str().unwrap_or("")));
            for (path,s) in a["slots"].as_object().into_iter().flatten().take(8) {
                look::paragraph(w,p,look::SMALL,look::MUTED,&format!("{} → {path}",brief(&s["value"])));
            }
            let row=look::wrap_row(w,p);
            let current=a.clone();
            for (label,next) in [("Earlier",i.checked_sub(1)),("Later",Some(i+1))] {
                if let Some(to)=next.filter(|n|*n<actions.map_or(0,Vec::len)) {
                    let current=current.clone();
                    look::button(w,row,label,move|w|{
                        if parse(w,e.draft).is_ok_and(|d|d["actions"][i]==current) {
                            transform(w,e,|draft|draft.swap_destinations(i,to));
                        } else {e.say(w,"Refresh the changed draft before moving this action");}
                    });
                }
            }
        }
    });
}
