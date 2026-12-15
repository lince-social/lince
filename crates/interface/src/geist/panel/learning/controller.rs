//! Choose order independently of the owner's channel order. Preview uses the
//! frozen feature schema. The worker verifies it against the selected world.
use super::*;
use lince_laboratory::geist::control::{Channel, Kind, store::Snapshot, trial};
use nucleus::geist::graph::Graph;

fn field(channel:&Channel) -> Result<Value,String> {
    let domain=match channel.kind {
        Kind::Real => json!({"number":{"min":channel.min,"max":channel.max,"unit":channel.unit}}),
        Kind::Integer => json!({"integer":{"min":channel.min as i64,"max":channel.max as i64}}),
        Kind::Boolean => return Err("Use a declared numerical projection for switches".into()),
    };
    Ok(json!({"meaning":channel.name,"domain":domain,"unit":channel.unit,"delivery":"value"}))
}

fn direct(s:&Snapshot, names:Vec<String>, actions:Vec<String>, artifact:&str)->Result<Value,String>{
    s.validate()?;
    if names.is_empty() || actions.is_empty() || artifact.is_empty() {return Err("Choose a model and its ordered ports".into());}
    let mut reads=json!({});
    let mut outputs=json!({});
    let mut exports=json!({});
    for name in &names {
        let channel=s.schema.inputs.iter().find(|c| c.name==*name).ok_or_else(||format!("No observation {name}"))?;
        let path=format!("/observations/{}",name.replace('~',"~0").replace('/',"~1"));
        reads[name]=json!({"source":{"from":"event","path":path},"field":field(channel)?});
    }
    for name in &actions {
        let ch=s.schema.outputs.iter().find(|c|c.name==*name).ok_or_else(||format!("No command {name}"))?;
        outputs[name]=field(ch)?;
        exports[name]=json!({"node":"policy","port":name});
    }
    let mut graph=json!(Graph::direct());
    graph["retain"]=json!(false);
    graph["exports"]=exports;
    graph["nodes"]=json!({"policy":{"version":1,"inputs":reads,"outputs":outputs,"processor":{
        "kind":"model","artifact":artifact,"inputs":names,"outputs":actions}}});
    let draft=json!({"name":"Feature controller","reads":{},"runtime":{"graph":graph},
        "budget_ms":5000,"result":{"read":format!("/model/{}",actions[0])}});
    let parsed:nucleus::geist::Draft=serde_json::from_value(draft.clone()).map_err(|e|e.to_string())?;
    parsed.validate()?;
    Ok(draft)
}

pub(super) fn controls(w:&mut World,p:NodeIdx,e:Editor,snapshot:NodeIdx) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Use the channels of a feature and an artifact from the library. The input and output lists are in training order. Review the generated connections and add conversions before preparing the controller.");
    let inputs=input(w,p,"Model input order",r#"["angle","rate"]"#);
    let outputs=input(w,p,"Model output order",r#"["torque"]"#);
    let row=look::wrap_row(w,p);
    look::button(w,row,"Use hinge",move|w|match trial::World::default().snapshot() {
        Ok(value)=>put(w,snapshot,&json!(value)),
        Err(reason)=>e.say(w,reason),
    });
    look::button(w,row,"Create controller draft",move|w|e.update(w,|w,d|{
        let s=serde_json::from_value(parse(w,snapshot)?).map_err(|e|e.to_string())?;
        let names=serde_json::from_value(parse(w,inputs)?).map_err(|e|e.to_string())?;
        let actions=serde_json::from_value(parse(w,outputs)?).map_err(|e|e.to_string())?;
        *d=direct(&s,names,actions,&look::field_text(w,e.model))?;
        Ok(())
    }));
    let node=input(w,p,"Local model node","policy");
    let routes=input(w,p,"Command to result name",r#"{"torque":"torque"}"#);
    let gate=input(w,p,"Optional release, pass or apply output","");
    let period=input(w,p,"Decision interval in ns","20000000");
    let hold=input(w,p,"Command duration in ns","20000000");
    let world=input(w,p,"Private comparison world",&json!(trial::World::default()).to_string());
    let objective=input(w,p,"Comparison objective",r#"{"horizon":500}"#);
    let row=look::wrap_row(w,p);
    for (label,compare) in [("Preview on feature",false),("Compare in private world",true)] {
        e.command(w,row,label,move|w|{
            let feature=parse(w,snapshot)?;
            let name=look::field_text(w,gate);
            let scene=if compare {parse(w,world)?} else {json!({"Selection":feature})};
            Ok(json!({"do":"model","task":{"controller":{
                "node":look::field_text(w,node),"draft":parse(w,e.draft)?,"schema":feature["schema"],
                "outputs":parse(w,routes)?,"gate":(!name.is_empty()).then_some(name),
                "period_ns":parse(w,period)?,"hold_ns":parse(w,hold)?,"world":scene,
                "objective":if compare {parse(w,objective)?} else {Value::Null}
            }}}))
        });
    }
}
