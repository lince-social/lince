//! Native Laboratory observations, also available before mounting a bench.
//! Programs lower to the kernel's checked arena. Only the kernel orders
//! arrivals, executes effects and decides which port mappings are legal.
//! Every request owns a fresh activity so a refusal publishes no partial run.
use lince_kernel::{
    self as kernel, Activity, Budget, End, Form, What,
    form::{Effect, Op, Trigger}, ports as bench,
};
use lince_network_solver::domains::Domain;
use lince_wire::stepping::{Causality, Port, Stepping, Ty, Value as Sample};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::{BTreeMap,BTreeSet},sync::Arc};

const MAX_EVENTS:u32=1_024;
const HORIZON:u64=3_600_000_000_000;

pub fn describe() -> Value {
    use lince_kernel::{PortId,Time,form::{NodeIx,StateIx,TimerIx},ports::Conversion};
    let program = crate::geist_owner_arguments!(struct Program {
        name:String,ports:Vec<PortSpec>,state:Vec<State>,timers:u16,nodes:Vec<Node>,
        reactions:Vec<Reaction>,samples:Vec<Arrival>,until_ns:u64,
    });
    let link = crate::geist_owner_arguments!(struct Link {
        from:Endpoint,to:Endpoint,allow_scale:bool,delay_ns:u64,sample:Option<Value>,
        terminals:Option<[[f64;2];2]>,
    });
    let effects = crate::geist_owner_arguments!(Effect {
        "arm" => Arm {timer:TimerIx,after:NodeIx},
        "emit" => Emit {port:PortId,value:NodeIx,delay:Time},
    });
    let effects = crate::geist_owner_arguments!(tuple Effect {
        "set" => Set(slot:StateIx,node:NodeIx),
        "cancel" => Cancel(timer:TimerIx),
    } in effects);
    let triggers = crate::geist_owner_arguments!(tuple Trigger {
        "input" => Input(port:PortId),
        "timer" => Timer(timer:TimerIx),
    } in json!({}));
    let conversions = crate::geist_owner_arguments!(tuple Conversion {
        "scale" => Scale(factor:f64),
    } in json!({}));
    let operations = {
        use lince_wire::stepping::Value;
        crate::geist_owner_arguments!(tuple Op {
            "const" => Const(value:Value,ty:Ty),
            "input" => Input(port:PortId),
            "state" => State(slot:StateIx),
            "add" => Add(left:NodeIx,right:NodeIx),
            "sub" => Sub(left:NodeIx,right:NodeIx),
            "mul" => Mul(left:NodeIx,right:NodeIx),
            "div" => Div(left:NodeIx,right:NodeIx),
            "neg" => Neg(node:NodeIx),
            "lt" => Lt(left:NodeIx,right:NodeIx),
            "le" => Le(left:NodeIx,right:NodeIx),
            "eq" => Eq(left:NodeIx,right:NodeIx),
            "ne" => Ne(left:NodeIx,right:NodeIx),
            "and" => And(left:NodeIx,right:NodeIx),
            "or" => Or(left:NodeIx,right:NodeIx),
            "not" => Not(node:NodeIx),
            "select" => Select(condition:NodeIx,yes:NodeIx,no:NodeIx),
            "real" => Real(node:NodeIx),
        } in json!({}))
    };
    let form=json!({"name":"Timed carriage position",
        "ports":[
            {"name":"position","causality":"input","ty":{"real":{"unit":"mm"}}},
            {"name":"gain","causality":"parameter","ty":{"real":{"unit":"1"}},"value":2.0},
            {"name":"target","causality":"output","ty":{"real":{"unit":"m"}}}],
        "state":[{"name":"last","ty":{"real":{"unit":"m"}},"initial":0.0}],"timers":1,
        "nodes":[{"input":0},{"input":1},{"mul":[0,1]},
            {"const":[5,{"real":{"unit":"ms"}}]},{"state":0}],
        "reactions":[{"trigger":"start","effects":[{"cancel":0}]},
            {"trigger":{"input":0},"effects":[{"set":[0,2]},{"arm":{"timer":0,"after":3}}]},
            {"trigger":{"timer":0},"effects":[{"emit":{"port":2,"value":4,"delay":1000}}]}],
        "samples":[{"at_ns":1000,"port":0,"value":100}],"until_ns":5_002_000});
    let ports=json!({"from":{"name":"distance","ty":{"real":{"unit":"m"}}},
        "to":{"name":"target","ty":{"real":{"unit":"mm"}}},"allow_scale":true,"sample":0.2});
    json!({"version":1,"mode":"observation","required_permission":"record:read",
        "arguments":{"members":{"form":program,"ports":link},"form-effects":effects,
            "form-ops":operations,"form-triggers":triggers,"port-conversions":conversions},
        "subject":"empty","part":[],"recovery":"Fresh isolated run for each observation",
        "form-ops":["const","input","state","add","sub","mul","div","neg","lt","le","eq","ne",
            "and","or","not","select","real"],
        "form-triggers":["start","input","timer"],
        "form-effects":["set","emit","arm","cancel"],
        "port-conversions":["same","scale","node"],"port-causality":["input","output","parameter"],
        "form":{"example":form,"indices":"Port, slot, timer and node identifiers start at zero",
            "ty":["bool","int",{"real":{"unit":"kernel symbol or 1","frame":"optional u32"}}],
            "operands":{"const":["value","ty"],"input":"port","state":"slot","unary":"node",
                "binary":["left node","right node"],"select":["condition","true node","false node"]},
            "reactions":{"trigger":["start",{"input":"port"},{"timer":"timer"}],
                "guard":"optional boolean node","effects":[{"set":["slot","node"]},
                {"emit":{"port":"output","value":"node","delay":"ns"}},
                {"arm":{"timer":"timer","after":"duration node"}},{"cancel":"timer"}]},
            "clock":"At zero, arrivals precede start. Later samples at a timer deadline follow that timer. Samples with the same time keep input order.",
            "values":"Samples and results use their declared unit. Internal values use SI. Outputs are delivered values. Pending deliveries do not update outputs.",
            "limits":{"ports":64,"state":64,"timers":32,"nodes":512,"reactions":64,"effects":128,
                "samples":256,"events":MAX_EVENTS,"microsteps":64,"until_ns":HORIZON}},
        "ports":{"example":ports,"ty":["bool","int",{"real":{"unit":"kernel symbol"}},
            {"stream":{"format":"exact format identifier"}},{"terminal":{"domain":"physical domain"}}],
            "domains":["electrical","thermal","rotation","translation","hydraulic","stock"],
            "sample":"Optional signal value in the writer's unit. Stream checks only compare formats.",
            "terminals":"Optional pair of [across, through] values in SI. Equal across, opposite through.",
            "delay_ns":"Optional connection delay, signal and stream only",
            "allow_scale":"Reader accepts explicit scaling of compatible signals"}})
}

fn error(e:impl std::fmt::Display)->String { e.to_string() }
fn name(s:&str)->Result<(),String> {
    if s.trim().is_empty() || s.len()>96 || s.trim()!=s || s.chars().any(char::is_control) {
        return Err("Choose a name with one to 96 bytes and no control characters".into());
    }
    Ok(())
}

fn number(v:f64)->Result<f64,String> {
    if v.is_finite() { Ok(v) } else { Err("A finite value in the declared unit is required".into()) }
}

#[derive(Deserialize)]
#[serde(rename_all="snake_case",deny_unknown_fields)]
enum Scalar {
    Bool, Int, Real { unit:String, #[serde(default)] frame:u32 },
}

impl Scalar {
    fn shape(&self) -> Result<(Ty,f64),String> {
        match self {
            Self::Bool=>Ok((Ty::Bool,1.0)),
            Self::Int=>Ok((Ty::Int,1.0)),
            Self::Real{unit,frame}=>{
                let (dim,scale)=kernel::units::unit(unit).ok_or("Unknown kernel unit")?;
                Ok((Ty::Real{dim,frame:*frame},scale))
            }
        }
    }

    fn decode(&self,value:&Value)->Result<Sample,String> {
        Ok(match self {
            Self::Bool=>Sample::Bool(value.as_bool().ok_or("Expected a boolean")?),
            Self::Int=>Sample::Int(value.as_i64().ok_or("Expected an exact signed integer")?),
            Self::Real{..}=>Sample::Real(number(value.as_f64().ok_or("Expected a number")?*self.shape()?.1)?),
        })
    }

    fn encode(&self,value:Sample)->Result<Value,String> {
        let (ty,scale)=self.shape()?;
        if !value.fits(ty) { return Err("The kernel returned a value of a different type".into()); }
        Ok(match value {
            Sample::Bool(b)=>json!(b),
            Sample::Int(n)=>json!(n),
            Sample::Real(v)=>json!(number(v/scale)?),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all="snake_case")]
enum Direction { Input, Output, Parameter }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PortSpec {
    name:String,
    ty:Scalar,
    causality:Direction,
    #[serde(default)]
    value:Option<Value>,
}

impl PortSpec {
    fn lower(&self) -> Result<Port,String> {
        let ty=self.ty.shape()?.0;
        if self.value.is_some()!=matches!(self.causality,Direction::Parameter) {
            return Err("Only parameters take a fixed value, and each needs one".into());
        }
        Ok(match self.causality {
            Direction::Input=>Port::input(&self.name,ty),
            Direction::Output=>Port::output(&self.name,ty),
            Direction::Parameter=>Port::parameter(&self.name,ty),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct State { name:String, ty:Scalar, initial:Value }

#[derive(Deserialize)]
#[serde(rename_all="snake_case",deny_unknown_fields)]
enum Node {
    Const(Value,Scalar),Input(u16),State(u16),Add(u32,u32),Sub(u32,u32),Mul(u32,u32),
    Div(u32,u32),Neg(u32),Lt(u32,u32),Le(u32,u32),Eq(u32,u32),Ne(u32,u32),And(u32,u32),
    Or(u32,u32),Not(u32),Select(u32,u32,u32),Real(u32),
}

impl Node {
    fn lower(self)->Result<Op,String> {
        Ok(match self {
            Self::Const(v,t)=>Op::Const(t.decode(&v)?,t.shape()?.0),
            Self::Input(n)=>Op::Input(n),Self::State(n)=>Op::State(n),
            Self::Add(a,b)=>Op::Add(a,b),Self::Sub(a,b)=>Op::Sub(a,b),Self::Mul(a,b)=>Op::Mul(a,b),
            Self::Div(a,b)=>Op::Div(a,b),Self::Neg(a)=>Op::Neg(a),
            Self::Lt(a,b)=>Op::Lt(a,b),Self::Le(a,b)=>Op::Le(a,b),
            Self::Eq(a,b)=>Op::Eq(a,b),Self::Ne(a,b)=>Op::Ne(a,b),
            Self::And(a,b)=>Op::And(a,b),Self::Or(a,b)=>Op::Or(a,b),Self::Not(a)=>Op::Not(a),
            Self::Select(c,a,b)=>Op::Select(c,a,b),Self::Real(a)=>Op::Real(a),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all="snake_case",deny_unknown_fields)]
enum When { Start, Input(u16), Timer(u16) }

#[derive(Deserialize)]
#[serde(rename_all="snake_case",deny_unknown_fields)]
enum Change {
    Set(u16,u32), Emit{port:u16,value:u32,#[serde(default)] delay:u64},
    Arm{timer:u16,after:u32}, Cancel(u16),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reaction { trigger:When, guard:Option<u32>, effects:Vec<Change> }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arrival { at_ns:u64, port:u16, value:Value }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    name:String,
    ports:Vec<PortSpec>,
    #[serde(default)] state:Vec<State>,
    #[serde(default)] timers:u16,
    nodes:Vec<Node>,
    reactions:Vec<Reaction>,
    #[serde(default)] samples:Vec<Arrival>,
    until_ns:u64,
}

fn advance(activity:&mut Activity, to:u64, remaining:&mut u32)->Result<(),String> {
    activity.set_budget(Budget{per_instant:64,per_advance:*remaining});
    let advanced=activity.try_run_to(to)?;
    *remaining=remaining.checked_sub(advanced.work).ok_or("Activity work overflow")?;
    if advanced.reached!=to || activity.next_due().is_some_and(|t|t<=to) {
        return Err("The requested instant exceeds the event budget".into());
    }
    Ok(())
}

pub fn form(input:Program)->Result<Value,String> {
    name(&input.name)?;
    if input.ports.len()>64 || input.state.len()>64 || input.timers>32 || input.nodes.len()>512
        || input.reactions.len()>64 || input.reactions.iter().map(|r|r.effects.len()).sum::<usize>()>128
        || input.samples.len()>256 || input.until_ns>HORIZON {
        return Err("The form exceeds the published Laboratory limits".into());
    }
    let mut native=Form::new(&input.name);
    let mut names=BTreeSet::new();
    for port in &input.ports {
        name(&port.name)?;
        if !names.insert(&port.name) { return Err("Choose distinct port names".into()); }
        native.port(port.lower()?);
    }
    for state in &input.state {
        name(&state.name)?;
        if !names.insert(&state.name) { return Err("Choose distinct port and state names".into()); }
        native.slot(&state.name,state.ty.shape()?.0,state.ty.decode(&state.initial)?);
    }
    native.timers=input.timers;
    for op in input.nodes { native.push(op.lower()?); }
    for reaction in input.reactions {
        let trigger=match reaction.trigger {
            When::Start=>Trigger::Start,When::Input(p)=>Trigger::Input(p),When::Timer(t)=>Trigger::Timer(t),
        };
        let mut effects=Vec::with_capacity(reaction.effects.len());
        for change in reaction.effects {
            effects.push(match change {
                Change::Set(s,v)=>Effect::Set(s,v),
                Change::Emit{port,value,delay} if delay<=HORIZON=>Effect::Emit{port,value,delay},
                Change::Emit{..}=>return Err("The emission delay exceeds one hour".into()),
                Change::Arm{timer,after}=>Effect::Arm{timer,after},
                Change::Cancel(t)=>Effect::Cancel(t),
            });
        }
        native.react(trigger,reaction.guard,effects);
    }
    let checked=Arc::new(kernel::check(native).map_err(error)?);
    let mut activity=Activity::new(&input.name,MAX_EVENTS as usize);
    let actor=activity.add("form",1,checked.clone()).map_err(error)?;
    let mut sink=Form::new("Delivered outputs");
    let mut delivered=Vec::new();
    for (i,port) in checked.form().ports.iter().enumerate() {
        let end=End{node:actor,port:i as u16};
        activity.expose(end,&port.name).map_err(error)?;
        match port.causality {
            Causality::Input=>(),
            Causality::Parameter=>{
                let spec=&input.ports[i];
                activity.initialize_parameter(end,spec.ty.decode(spec.value.as_ref().ok_or("Missing parameter")?)?)?;
            }
            Causality::Output=>{
                sink.port(Port::input(&port.name,port.ty));
                delivered.push(end);
            }
        }
    }
    // A writer's current value changes immediately. A separate receiver
    // observes the emitted value only after the requested delivery delay.
    let receiver=activity.add("receiver",2,Arc::new(kernel::check(sink).map_err(error)?)).map_err(error)?;
    for (i,&from) in delivered.iter().enumerate() {
        activity.connect(from,End{node:receiver,port:i as u16},0).map_err(error)?;
    }
    let mut remaining=MAX_EVENTS;
    for sample in input.samples {
        if sample.at_ns<activity.now() || sample.at_ns>input.until_ns {
            return Err("Supply ordered sample times within the run".into());
        }
        if sample.at_ns!=activity.now() { advance(&mut activity,sample.at_ns,&mut remaining)?; }
        let port=input.ports.get(sample.port as usize).ok_or("Unknown arrival port")?;
        activity.set_input(sample.port,port.ty.decode(&sample.value)?).map_err(error)?;
    }
    advance(&mut activity,input.until_ns,&mut remaining)?;
    let mut outputs=BTreeMap::new();
    let mut arrivals=Vec::new();
    for e in activity.trace().iter().filter(|e| e.node==receiver) {
        if let What::Input{port,value}=e.what {
            let target=&input.ports[delivered[port as usize].port as usize];
            let value=target.ty.encode(value)?;
            arrivals.push(json!({"port":target.name,"value":value,"at_ns":e.stamp.time,
                "microstep":e.stamp.micro,"occurrence":e.id,"cause":e.cause}));
            outputs.insert(&target.name,value);
        }
    }
    let mut state=BTreeMap::new();
    for (slot,&sample) in input.state.iter().zip(activity.state_of(actor)) {
        state.insert(&slot.name,slot.ty.encode(sample)?);
    }
    let ports=activity.ports().iter().enumerate().map(|(index,p)|json!({
        "id":index,"name":p.name,"type":p.ty.to_string(),
        "causality":match p.causality {
            Causality::Input=>"input",Causality::Output=>"output",Causality::Parameter=>"parameter"
        }
    })).collect::<Vec<_>>();
    Ok(json!({"ports":ports,"outputs":outputs,"arrivals":arrivals,"state":state,
        "at_ns":activity.now(),"next_ns":activity.next_due(),"work":MAX_EVENTS-remaining,
        "feedthrough":checked.feedthrough()}))
}

#[derive(Deserialize)]
#[serde(rename_all="snake_case",deny_unknown_fields)]
enum Channel {
    Bool, Int, Real{unit:String}, Stream{format:String}, Terminal{domain:String},
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Endpoint { name:String, ty:Channel }

impl Endpoint {
    fn port(&self, input:bool)->Result<bench::Port,String> {
        name(&self.name)?;
        let scalar=match &self.ty {
            Channel::Bool=>bench::Data::Bool,
            Channel::Int=>bench::Data::Int,
            Channel::Real{unit}=>bench::Data::real(unit),
            Channel::Stream{format}=>{
                name(format)?;
                return Ok(if input {bench::Port::stream_in(0,&self.name,format)}
                    else {bench::Port::stream_out(0,&self.name,format)});
            }
            Channel::Terminal{domain}=>{
                let physical=Domain::ALL.iter().copied().find(|&d|d!=Domain::Signal
                    && format!("{d:?}").to_lowercase()==*domain).ok_or("Choose a physical domain")?;
                return Ok(bench::Port::terminal(0,&self.name,physical));
            }
        };
        Ok(if input {bench::Port::input(0,&self.name,scalar)}
            else {bench::Port::output(0,&self.name,scalar)})
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    from:Endpoint, to:Endpoint,
    #[serde(default)] allow_scale:bool,
    #[serde(default)] delay_ns:u64,
    sample:Option<Value>,
    terminals:Option<[[f64;2];2]>,
}

pub fn ports(link:Link)->Result<Value,String> {
    let mut board=bench::Bench::new();
    if link.delay_ns>HORIZON { return Err("Use a connection delay of at most one hour".into()); }
    if link.allow_scale && !matches!(link.to.ty,Channel::Real{..}) {
        return Err("Only a real signal can accept unit scaling".into());
    }
    if link.delay_ns!=0 && matches!(link.from.ty,Channel::Terminal{..}) {
        return Err("A shared physical node cannot have a connection delay".into());
    }
    let mut attach=|device:&str,port:bench::Port|->Result<bench::End,String> {
        let interface=bench::Interface::new(device,vec![port.required()],&[]).map_err(error)?;
        let device=board.add(device,Arc::new(interface)).map_err(error)?;
        Ok(bench::End {device,port:0})
    };
    let from=attach("source",link.from.port(false)?)?;
    let input=link.to.port(true)?;
    let to=attach("target",if link.allow_scale {input.scaled()} else {input})?;
    let proposal=board.check(from,to,link.delay_ns).map_err(error)?;
    board.accept(&proposal).map_err(error)?;
    let (conversion,scale)=match proposal.connection.conversion {
        bench::Conversion::Same=>("same",1.0),
        bench::Conversion::Scale(f)=>("scale",number(f)?),
        bench::Conversion::Node=>("node",1.0),
    };
    let sample=match (link.sample,&link.from.ty) {
        (None,_)=>None,
        (Some(v),Channel::Int) if v.is_i64()=>Some(v),
        (Some(v),Channel::Bool) if v.is_boolean()=>Some(v),
        (Some(v),Channel::Real{..})=>Some(json!(number(v.as_f64().ok_or("Expected a signal number")?*scale)?)),
        _=>return Err("Supply a sample only for a signal, in its declared type".into()),
    };
    let node=if let Some([[va,ia],[vb,ib]])=link.terminals {
        let nodes=board.nodes();
        let [node]=nodes.as_slice() else { return Err("Only physical nodes have across and through values".into()); };
        if !node.holds(&BTreeMap::from([(from,(va,ia)),(to,(vb,ib))]),1e-9) {
            return Err("Across values must agree and incoming through values must sum to zero".into());
        }
        Some(board.node_line(node))
    } else { None };
    let ports=board.query(&bench::Select::All).into_iter().map(|row|json!({
        "name":row.name,"kind":row.kind,"direction":row.direction.to_string(),
        "across":row.across,"through":row.through,"mapping":row.mapping.to_string(),
        "connections":row.connections
    })).collect::<Vec<_>>();
    Ok(json!({"conversion":conversion,"scale":(conversion=="scale").then_some(scale),"sample":sample,
        "verified_node":node,"delay_ns":proposal.connection.delay,"summary":proposal.summary,
        "convention":proposal.convention,"ports":ports}))
}
