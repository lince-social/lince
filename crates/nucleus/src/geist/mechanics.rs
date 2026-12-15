//! Destination types of native bench actions. These constraints are shared
//! by offline drafts, active decisions and the mounted desktop. The slot
//! never supplies the identity, unit or limits of a physical actuator.
use super::{Action, Domain, Expr, Runtime};
use serde_json::Value;

enum Quantity {
    Scalar(&'static str),
    Vector(&'static str),
    Time,
    Edit,
    Effort,
    Position,
    Rate,
    Rail,
    Candidate,
}

fn cue(op:&str, target:bool)->Option<Quantity> {
    use Quantity::*;
    match op {
        "move_object/angle_rad"=>return Some(Scalar("rad")),
        "move_object/duration_ns"=>return Some(Time),
        "target/duration_ns" if target=>return Some(Time),
        "target/position" if target=>return Some(Position),
        "target/velocity" if target=>return Some(Rate),
        _=>{}
    }
    for (field,unit) in [("move_object/coordinates_m","m"),("move_object/axis","1"),
            ("add_momentum/impulse_ns","N·s"),("add_momentum/offset_m","m")] {
        match op.strip_prefix(field) {
            Some("")=>return Some(Vector(unit)),
            Some("/0"|"/1"|"/2")=>return Some(Scalar(unit)),
            _=>{}
        }
    }
    None
}

fn at(index:&str)->bool { index.parse::<usize>().is_ok_and(|i|i.to_string()==index) }

fn path_type(member:&str,path:&str)->Option<Quantity> {
    use Quantity::*;
    match member {
        "bench/keep"|"bench/release" if path=="/candidate"=>Some(Candidate),
        "bench/target" if path=="/position_m"=>Some(Rail),
        "bench/target" if path=="/duration_ns"=>Some(Time),
        "bench/group"=>cue(path.strip_prefix("/effect/")?,false),
        "bench/preview"|"bench/motion"=>{
            if member=="bench/preview" {
                for (key,quantity) in [("/drive/",Effort),("/edits/",Edit)] {
                    if path.strip_prefix(key).and_then(|s|s.strip_suffix("/value")).is_some_and(at) {
                        return Some(quantity);
                    }
                }
            }
            let (index,op)=path.strip_prefix("/settings/program/cues/")?.split_once("/operation/")?;
            if !at(index) { return None; }
            cue(op,true)
        }
        _=>None,
    }
}

pub fn operand(member:&str,path:&str)->bool { path_type(member,path).is_some() }

fn numeric(domain:&Domain)->Option<(&str,f64,f64)> {
    match domain {
        Domain::Number{unit,min,max}=>Some((unit,*min,*max)),
        Domain::Integer{min,max} if min.unsigned_abs()<1<<53 && max.unsigned_abs()<1<<53=>
            Some(("1",*min as f64,*max as f64)),
        Domain::Unsigned{min,max} if *max<1<<53=>Some(("1",*min as f64,*max as f64)),
        _=>None,
    }
}

fn mounted(path:&str,domain:&Domain,q:&Quantity,guard:Option<&Value>)->bool {
    use Quantity::*;
    let domain=match (domain,q) {
        (Domain::Nullable(d),Position)=>d.as_ref(),
        _=>domain,
    };
    let Some((unit,min,max))=numeric(domain) else {return false};
    let compatible=match q {
        Effort=>matches!(unit,"N"|"N·m"|"N·s"|"N·m·s"),
        Rate=>matches!(unit,"m/s"|"rad/s"),
        Position=>matches!(unit,"m"|"rad"),
        Rail=>unit=="m",
        Edit=>true,
        _=>false,
    };
    if !compatible { return false; }
    // Until a selection is mounted the compatible family is known, but
    // which exact port and range apply depends on that particular joint.
    let Some(guard)=guard else {return true};
    let dest=&guard["channels"][path];
    let Some((lo,hi))=dest["min"].as_f64().zip(dest["max"].as_f64()) else {return false};
    dest["unit"]==unit && min>=lo && max<=hi && match dest["kind"].as_str() {
        Some("Real")=>true,
        Some("Integer"|"Boolean")=>matches!(domain,Domain::Unsigned{..}|Domain::Integer{..}),
        _=>false,
    }
}

fn fits(path:&str,domain:&Domain,q:&Quantity,guard:Option<&Value>)->bool {
    use Quantity::*;
    match q {
        Candidate=>matches!(domain,Domain::Text{..}|Domain::Choice(_)|Domain::Reference{..}),
        Time=>match domain {
            Domain::Unsigned{min,max}=>*min>0 && *max<=86_400_000_000_000,
            Domain::Integer{min,max}=>*min>0 && *max<=86_400_000_000_000,
            Domain::Number{unit,min,max}=>unit=="ns" && *min>=1.0 && *max<=86_400_000_000_000.,
            _=>false,
        },
        Scalar(unit)=>numeric(domain).is_some_and(|(declared,_,_)|declared==*unit),
        Vector(unit)=>{
            let element=match domain {
                Domain::Tensor{shape,element} if shape.as_slice()==[3]=>element,
                Domain::List{max:3,element}=>element,
                _=>return false,
            };
            numeric(element).is_some_and(|(declared,_,_)|declared==*unit)
        }
        _=>mounted(path,domain,q,guard),
    }
}

/// Recheck the actual owner guard after expression evaluation. Empty slot
/// maps remain ordinary native actions, including pre-graph installations.
pub fn validate(action:&Action, guard:Option<&Value>)->Result<(),String> {
    if action.call.owner!="desktop" || !action.call.member.starts_with("bench/") { return Ok(()); }
    for (path,slot) in &action.slots {
        let q=path_type(&action.call.member,path)
            .ok_or_else(||format!("Choose a fixed selection, part, axis and authority on {}{path}",action.call.member))?;
        if !fits(path,&slot.domain,&q,guard) {
            return Err(format!("Match the receiving shape, unit and bounds of {}{path}",action.call.member));
        }
    }
    Ok(())
}

/// Integer duration slots have no generic unit field. A typed producer
/// must still declare nanoseconds. Framed directions require the target
/// space explicitly selected on their own cue, including vector components.
pub(super) fn validate_sources(action:&Action,runtime:&Runtime)->Result<(),String> {
    if action.call.owner!="desktop" {return Ok(());}
    let Runtime::Graph(graph)=runtime else {return Ok(())};
    for (path,slot) in &action.slots {
        let Some(q)=path_type(&action.call.member,path) else { continue; };
        let Expr::Read(pointer)=&slot.value else { continue; };
        let Some(export)=pointer.strip_prefix("/model/") else { continue; };
        let name=export.split('/').next().unwrap_or_default().replace("~1","/").replace("~0","~");
        let Some(port)=graph.exports.get(&name) else { continue; };
        let Some(field)=graph.nodes.get(&port.node).and_then(|n|n.outputs.get(&port.port)) else { continue; };
        if matches!(q,Quantity::Time) && field.unit.as_deref()!=Some("ns") {
            return Err(format!("Convert the duration to nanoseconds before writing {path}"));
        }
        if let Some(frame)=field.frame.as_deref() {
            for vector in ["/coordinates_m","/axis","/impulse_ns","/offset_m"] {
                if let Some((operation,_))=path.rsplit_once(vector) {
                    let space=action.call.args.pointer(operation).and_then(|v|v["space"].as_str()).unwrap_or("world");
                    if space!=frame { return Err(format!("Convert the vector to the {space} frame before writing {path}")); }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::geist::Draft;

    #[test]
    fn motion_units_follow_the_mounted_axis_and_refuse_address_and_domain_swaps() {
        let control=|member:&str,path:&str,unit:&str| ->Action {
            serde_json::from_value(json!({"call":{"owner":"desktop","member":member,
                "version":1,"subject":"motor","args":{"drive":[{"port":0,"value":0.1}]}},
                "slots":{(path):{"domain":{"number":{"min":0,"max":1,"unit":unit}},
                "value":{"read":"/event/sample"}}}})).unwrap()
        };
        let draft=|action:Action| ->Draft {
            serde_json::from_value(json!({"name":"Motion units","reads":{},"runtime":"rule",
                "actions":[action],"budget_ms":1000})).unwrap()
        };
        let torque=control("bench/preview","/drive/0/value","N·m");
        draft(torque.clone()).validate().unwrap();
        let guard=json!({"channels":{"/drive/0/value":{"unit":"N·m","kind":"Real","min":-2,"max":2}}});
        validate(&torque,Some(&guard)).unwrap();
        for unit in ["N","N·s","N·m·s","1"] {
            assert!(validate(&control("bench/preview","/drive/0/value",unit),Some(&guard)).is_err());
        }
        assert!(validate(&torque,Some(&Value::Null)).is_err());
        let mut limited=guard;
        limited["channels"]["/drive/0/value"]["max"]=json!(0.5);
        assert!(validate(&torque,Some(&limited)).is_err());
        assert!(draft(control("bench/preview","/drive/0/port","1")).validate().is_err());
        for (path,unit,bad) in [
            ("add_momentum/impulse_ns/0","N·s","N"),
            ("move_object/coordinates_m/0","m","rad"),
            ("move_object/axis/1","1","m"),
            ("move_object/angle_rad","rad","1"),
            ("target/velocity","rad/s","rad"),
            ("target/position","m","m/s"),
        ] {
            let p=format!("/settings/program/cues/0/operation/{path}");
            validate(&control("bench/motion",&p,unit),None).unwrap();
            assert!(validate(&control("bench/motion",&p,bad),None).is_err());
        }
        let path="/effect/move_object/coordinates_m";
        let mut vector=control("bench/group",path,"m");
        assert!(validate(&vector,None).is_err());
        vector.slots.get_mut(path).unwrap().domain=Domain::Tensor{
            shape:vec![3],element:Box::new(Domain::Number{min:-1.,max:1.,unit:"m".into()})};
        validate(&vector,None).unwrap();
        let mut legacy=torque;
        legacy.slots.clear();
        validate(&legacy,Some(&Value::Null)).unwrap();
    }
}
