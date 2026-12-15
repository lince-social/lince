//! Build an editable, inert behavior from a verified model card. Field order
//! is only a property of the kernel. Public edges stay named and typed. No
//! project rows, example events, destinations or permissions are installed.
use super::{Card,Mapping,Private,archive,digest,error};
use lince_laboratory::geist::control::{Channel,Decode,Kind,Observation,Route,Sense};
use nucleus::geist::{
    Domain,Draft,Expr,Fields,Runtime,stream::Delivery,
    graph::{Conversion,Field,Graph,Input,Node,Port,Processor,Source},
};
use serde_json::{Value,json};

fn token(name:&str)->String { name.replace('~',"~0").replace('/',"~1") }

fn number(name:&str,unit:&str,lo:f64,hi:f64)->Field {
    Field {
        meaning:name.chars().take(256).collect(),unit:Some(unit.into()),frame:None,
        delivery:Delivery::Value,domain:Domain::Number{min:lo,max:hi,unit:unit.into()},
    }
}

fn field(channel:&Channel)->Field {
    let mut f=number(&channel.name,&channel.unit,channel.min,channel.max);
    if channel.kind!=Kind::Real {
        f.domain=Domain::Integer{min:channel.min as i64,max:channel.max as i64};
    }
    f
}

fn input(field:Field,source:Source)->Input {
    Input {source,field,optional:false,fallback:None,timing:None,queue:None,disclose:false}
}

fn output(graph:&Graph,port:&Port)->Input {
    input(graph.nodes[&port.node].outputs[&port.port].clone(),
        Source::Output{node:port.node.clone(),port:port.port.clone()})
}

fn attach(g:&mut Graph,name:&str,n:Node)->Result<(),String>{
    if g.nodes.insert(name.into(),n).is_some() {
        return Err(format!("Rename the reserved processor {name} in the training encoder"));
    }
    Ok(())
}

fn event(path:&str,channel:&Channel)->Input {
    let key=token(&channel.name);
    input(field(channel),Source::Event{path:format!("/{path}/{key}")})
}

fn sample(template:&mut Value,group:&str,ch:&Channel) {
    let x=0f64.clamp(ch.min,ch.max);
    template[group][&ch.name]=if ch.kind==Kind::Real {json!(x)} else {json!(x as i64)};
}

fn edge(g:&mut Graph,m:&Mapping,s:&Sense,i:usize,template:&mut Value,encoded:bool)->Result<Input,String>{
    let mut edge=match s.source {
        Observation::Constant(x)=>input(number("Constant","1",x,x),Source::Literal{value:json!(x)}),
        Observation::Seconds=>{
            template["seconds"]=json!(0.);
            input(number("Elapsed","s",0.,u64::MAX as f64*1e-9),Source::Event{path:"/seconds".into()})
        }
        Observation::Available(port)=>{
            let ch=&m.schema.inputs[port];
            if encoded {return Err("Include optional input availability in the saved encoder before reuse".into());}
            sample(template,"observations",ch);
            let key=token(&ch.name);
            input(number("Availability","1",0.,1.),Source::Formula{expr:Expr::If(
                Box::new(Expr::Exists(format!("/event/observations/{key}"))),
                Box::new(Expr::Literal(json!(1.))),Box::new(Expr::Literal(json!(0.))),
            )})
        }
        Observation::Port(port)|Observation::Optional{port,..}=>{
            let ch=&m.schema.inputs[port];
            let mut edge=if encoded {
                let p=g.exports.get(&ch.name).ok_or_else(||format!("Missing encoder column {}",ch.name))?;
                output(g,p)
            } else {
                sample(template,"observations",ch);
                event("observations",ch)
            };
            if let Observation::Optional{fallback,..}=s.source {
                edge.optional=true;
                edge.fallback=Some(if matches!(edge.field.domain,Domain::Integer{..}) {
                    json!(fallback as i64)
                } else {json!(fallback)});
            }
            edge
        }
    };
    if s.scale==1. && s.offset==0. && s.wrap.is_none() {return Ok(edge);}
    let mut converted=number(&edge.field.meaning,"1",-f64::MAX,f64::MAX);
    let conversion=if let Some(period)=s.wrap {
        if !encoded {edge.field.frame=Some("owner".into());}
        converted.frame=Some("policy".into());
        Conversion::Wrap{scale:s.scale,offset:s.offset,period,lower:-period/2.}
    } else {
        converted.frame=edge.field.frame.clone();
        Conversion::Real{scale:s.scale,offset:s.offset}
    };
    let node=format!("coordinate{i}");
    attach(g,&node,Node{
        version:1,guard:None,processor:Processor::Convert{conversion},
        inputs:Fields::from([("before".into(),edge)]),
        outputs:Fields::from([("after".into(),converted.clone())]),
    })?;
    Ok(input(converted,Source::Output{node,port:"after".into()}))
}

fn forecast_edges(g:&mut Graph,m:&Mapping,template:&mut Value)->Result<(Vec<Input>,Source),String>{
    let forecast=m.forecast.as_ref().ok_or("Missing predictor interface")?;
    if m.schema.digest()?!=forecast.generation || !m.binding.actions.is_empty() {
        return Err("Prediction requires the original schema and zero command routes".into());
    }
    let mut inputs=vec![];
    for (group,channels) in [
        ("observations",&m.schema.inputs),("applied",&m.schema.outputs),("events",&forecast.events)
    ] {
        for ch in channels {
            sample(template,group,ch);
            inputs.push(event(group,ch));
        }
    }
    let generation:String=forecast.generation.iter().map(|v|format!("{v:02x}")).collect();
    let mut required=Fields::from([("generation".to_owned(),generation)]);
    if let Some(period)=forecast.period_ns {
        required.insert("period_ns".into(),period.to_string());
    } else {
        template["duration_s"]=json!(0.02);
        inputs.push(input(number("Elapsed interval","s",1e-9,86400.),
            Source::Event{path:"/duration_s".into()}));
    }
    let mut checks=Fields::new();
    let mut matched=Vec::new();
    for (key,expected) in required {
        template[&key]=json!(expected);
        let field=Field{domain:Domain::Choice(vec![json!(expected)]),meaning:key.clone(),
            unit:None,frame:None,delivery:Delivery::Value};
        checks.insert(key.clone(),input(field,Source::Event{path:format!("/{key}")}));
        matched.push(Expr::Equal(Box::new(Expr::Read(format!("/event/{key}"))),Box::new(Expr::Literal(json!(expected)))));
    }
    let valid=Field{domain:Domain::Boolean,meaning:"Measured generation and clock".into(),
        unit:None,frame:None,delivery:Delivery::Value};
    attach(g,"source",Node {
        version:1,inputs:checks,guard:None,
        outputs:Fields::from([("valid".into(),valid)]),
        processor:Processor::Compute{fields:Fields::from([("valid".into(),Expr::All(matched))])},
    })?;
    Ok((inputs,Source::Output{node:"source".into(),port:"valid".into()}))
}

fn read(i:usize)->Box<Expr> {Box::new(Expr::Read(format!("/event/y{i}")))}
fn literal(x:f64)->Box<Expr> {Box::new(Expr::Literal(json!(x)))}

fn command(r:&Route,kind:Kind)->Result<Expr,String>{
    let mut result=read(r.output);
    if let Decode::ArgMax(n)=r.decode {
        if n>16 {return Err("Use the native decoder for more than sixteen alternatives".into());}
        result=literal((n-1) as f64);
        // First maximum wins. A later logit must be strictly larger.
        for rank in (0..n-1).rev() {
            let comparisons=(0..n).filter(|&i|i!=rank).map(|i|Expr::Not(Box::new(
                Expr::Less(read(r.output+rank),read(r.output+i))
            ))).collect();
            result=Box::new(Expr::If(Box::new(Expr::All(comparisons)),literal(rank as f64),result));
        }
    }
    if r.scale!=1. {result=Box::new(Expr::Mul(result,literal(r.scale)));}
    if r.offset!=0. {result=Box::new(Expr::Add(result,literal(r.offset)));}
    let result=match r.decode {
        Decode::Clamp=>Expr::Clamp(result,r.min,r.max),
        Decode::Round=>return Ok(Expr::Round(Box::new(Expr::Clamp(result,r.min,r.max)))),
        Decode::Threshold(t)=>return Ok(Expr::If(Box::new(Expr::Less(result,literal(t))),
            Box::new(Expr::Literal(json!(0))),Box::new(Expr::Literal(json!(1))))),
        _=>*result,
    };
    if kind==Kind::Real {return Ok(result);}
    let rounded=Expr::Round(Box::new(result.clone()));
    // Exact and clamped integer destinations reject fractions. A null
    // result is intentionally outside the integer field and fails closed.
    let delta=Expr::Sub(Box::new(result),Box::new(rounded.clone()));
    Ok(Expr::If(Box::new(Expr::Equal(Box::new(delta),literal(0.))),Box::new(rounded),
        Box::new(Expr::Literal(Value::Null))))
}

fn results(g:&mut Graph,m:&Mapping,node:&str)->Result<(),String>{
    let mut exports=Fields::new();
    let mut formulas=Fields::new();
    let mut commands=Fields::new();
    let mut operands=Fields::new();
    for (index,r) in m.binding.actions.iter().enumerate() {
        let ch=&m.schema.outputs[r.port];
        let name=format!("command{index}");
        let mut target=number(&ch.name,&ch.unit,r.min,r.max);
        if ch.kind!=Kind::Real {
            target.domain=Domain::Integer{min:r.min as i64,max:r.max as i64};
        }
        let port=format!("y{}",r.output);
        if matches!(r.decode,Decode::Exact) && r.scale==1. && r.offset==0.
            && m.binding.actions.iter().all(|other| {
                other.port==r.port || r.output<other.output || r.output>=other.output+
                    (if let Decode::ArgMax(n)=other.decode {n}else{1})
            })
        {
            g.nodes.get_mut(node).ok_or("Missing policy")?.outputs.insert(port.clone(),target);
            exports.insert(name,Port{node:node.into(),port});
            continue;
        }
        let count=if let Decode::ArgMax(n)=r.decode {n}else{1};
        for i in r.output..r.output+count {
            let port=format!("y{i}");
            operands.insert(port.clone(),output(g,&Port{node:node.into(),port}));
        }
        formulas.insert(name.clone(),command(r,ch.kind)?);
        commands.insert(name.clone(),target);
        exports.insert(name.clone(),Port{node:"decode".into(),port:name});
    }
    if !formulas.is_empty() {
        attach(g,"decode",Node{
            version:1,guard:None,inputs:operands,outputs:commands,
            processor:Processor::Compute{fields:formulas},
        })?;
    }
    if let Some(i)=m.binding.gate {
        exports.insert("gate".into(),Port{node:node.into(),port:format!("y{i}")});
    }
    if m.binding.actions.is_empty() {
        for i in 0..m.binding.outputs {
            let alias=if m.forecast.is_some() {format!("next{i}")}else{format!("result{i}")};
            exports.insert(alias,Port{node:node.into(),port:format!("y{i}")});
        }
    }
    g.exports=exports;
    Ok(())
}

pub(super) fn draft(store:&Private,card:&Card)->Result<Value,String>{
    let m=card.mapping.as_ref().ok_or("Map this model to a feature first")?;
    m.binding.validate(&m.schema)?;
    if m.binding.senses.len()>256 || m.binding.outputs>256 {
        return Err("Use a native controller for more than 256 scalar inputs or outputs".into());
    }
    let mut draft:Draft=if let Some(revision)=m.encoder.as_ref().filter(|_|m.job.is_some()) {
        if revision.len()!=64 || !revision.bytes().all(|c|c.is_ascii_hexdigit()) {
            return Err("Invalid training encoder identity".into());
        }
        let path=store.0.join("recordings").join("encoders").join(revision);
        let original:Draft=archive::load(&path)?.ok_or("The training encoder is unavailable")?;
        original.validate()?;
        if &digest(&original)?!=revision || !original.actions.is_empty() || original.wake.is_some()
            || !original.memory.is_empty() || !original.initial.is_empty() {
            return Err("Use the original private, stateless training encoder".into());
        }
        original
    }else{
        serde_json::from_value(json!({"name":"Local policy","reads":{},"budget_ms":5000,
            "runtime":{"graph":Graph::direct()}})).map_err(error)?
    };
    draft.karma.clear();
    draft.fiotes.clear();
    draft.confidence_ppm=None;
    let Runtime::Graph(g)=&mut draft.runtime else {return Err("Missing encoder graph".into())};
    let encoded=m.encoder.is_some() && m.job.is_some();
    if encoded {
        if !g.signals.is_empty() || g.channel.is_some() || g.trigger.is_some() || !g.state.is_empty()
            || g.nodes.values().any(|n|!matches!(n.processor,Processor::Compute{..}|Processor::Convert{..}))
        {return Err("Only private stateless conversion graphs can supply recorded coordinates".into());}
    } else {g.nodes.clear();}
    g.limits.calls=1;
    g.limits.max_microusd=0;
    let mut event=json!({});
    let (inputs,guard)=if m.forecast.is_some() {
        draft.name="Predict next state".into();
        let (inputs,guard)=forecast_edges(g,m,&mut event)?;
        (inputs,Some(guard))
    }else{
        let edges=m.binding.senses.iter().enumerate().map(|(i,s)|
            edge(g,m,s,i,&mut event,encoded)
        ).collect::<Result<Vec<_>,_>>()?;
        (edges,None)
    };
    if inputs.len()!=m.binding.senses.len()
        || card.shape.is_some_and(|s|s!=(inputs.len(),m.binding.outputs))
    {return Err("The model and feature projections disagree".into());}
    let mut outputs=Fields::new();
    for i in 0..m.binding.outputs {
        let value=if m.forecast.is_some() {
            let c=m.schema.inputs.get(i).ok_or("Unknown forecast field")?;
            number(&c.name,&c.unit,c.min,c.max)
        }else{
            number(&format!("Model output {i}"),"1",-f64::MAX,f64::MAX)
        };
        outputs.insert(format!("y{i}"),value);
    }
    let kernel=if m.forecast.is_some() {"predictor"}else{"policy"};
    let keys=(0..inputs.len()).map(|i|format!("x{i}")).collect::<Vec<_>>();
    let result_keys=(0..outputs.len()).map(|i|format!("y{i}")).collect();
    attach(g,kernel,Node{
        version:1,guard,outputs,inputs:keys.iter().cloned().zip(inputs).collect(),
        processor:Processor::Model{artifact:card.artifact.clone(),inputs:keys,outputs:result_keys},
    })?;
    results(g,m,kernel)?;
    let fields=g.exports.keys().map(|key|(key.clone(),Expr::Read(format!("/model/{key}")))).collect();
    draft.result=Some(Expr::Record(fields));
    let routes=m.binding.actions.iter().enumerate().map(|(i,r)|
        (m.schema.outputs[r.port].name.clone(),format!("command{i}"))
    ).collect::<Fields<_>>();
    draft.validate()?;
    Ok(json!({
        "draft":draft, "node":kernel, "event":event, "uses_encoder":encoded,
        "projections":routes, "prediction":m.forecast.is_some(),
        "gate":m.binding.gate.map(|_|"gate"),"inert":true,
        "period_ns":m.forecast.as_ref().map_or(Some(m.binding.period_ns),|f|f.period_ns),
        "hold_ns":m.binding.hold_ns,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_laboratory::geist::control::{Binding,Schema,forecast};
    use nucleus::geist::Frame;

    fn mapping()->Mapping {
        let schema=Schema{
            identity:"test/arm".into(),revision:77,
            inputs:vec![Channel::real("angle","rad",-4.,4.)],
            outputs:vec![Channel::real("torque","N·m",-1.,1.)],
        };
        Mapping{job:Some("test".into()),forecast:None,transfer:None,encoder:None,
            binding:Binding::direct(&schema,20_000_000),schema}
    }
    fn card(m:Mapping)->Card {
        Card{version:1,artifact:"a".repeat(64),family:"rule".into(),
            shape:Some((m.binding.senses.len(),m.binding.outputs)),mapping:Some(m)}
    }

    #[test]
    fn saved_behavior_reuses_training_coordinates_and_bounds_the_decoded_proposal(){
        let root=tempfile::tempdir().unwrap();
        let store=Private(root.path().into());
        let mut m=mapping();
        m.binding.senses[0].scale=-2.;
        m.binding.actions[0].decode=Decode::Clamp;
        let package=draft(&store,&card(m)).unwrap();
        let d:Draft=serde_json::from_value(package["draft"].clone()).unwrap();
        assert!(d.actions.is_empty() && d.karma.is_empty() && d.fiotes.is_empty());
        let Runtime::Graph(g)=&d.runtime else {panic!()};
        let plan=g.prepare(&d).unwrap();
        let frame=Frame::new(Fields::new(),json!({"observations":{"angle":0.5}}),Fields::new());
        let mut trial=plan.start(&frame,"owner",1,0);
        let (index,input)=trial.next_call().unwrap().unwrap();
        assert_eq!(input["x0"],-1.);
        trial.supply(index,Fields::from([("y0".into(),json!(2.))])).unwrap();
        assert!(trial.next_call().unwrap().is_none());
        assert_eq!(trial.finish().unwrap()["command0"],1.);
    }

    #[test]
    fn predictor_uses_applied_values_and_refuses_stale_or_missing_event_inputs(){
        let root=tempfile::tempdir().unwrap();
        let store=Private(root.path().into());
        let mut m=mapping();
        m.binding.actions.clear();
        for _ in 0..3 {m.binding.senses.push(Sense{source:Observation::Constant(22.),..Sense::port(0)});}
        m.forecast=Some(forecast::Interface{
            generation:m.schema.digest().unwrap(),period_ns:None,
            events:vec![Channel::real("gust","N·m",-1.,1.)],
        });
        let package=draft(&store,&card(m)).unwrap();
        let d:Draft=serde_json::from_value(package["draft"].clone()).unwrap();
        assert!(d.actions.is_empty() && package["prediction"]==true);
        let Runtime::Graph(g)=&d.runtime else {panic!()};
        let plan=g.prepare(&d).unwrap();
        let mut event=package["event"].clone();
        event["applied"]["torque"]=json!(0.375);
        event["events"]["gust"]=json!(-0.25);
        event["duration_s"]=json!(0.016);
        let frame=Frame::new(Fields::new(),event.clone(),Fields::new());
        let mut eval=plan.start(&frame,"simulation",1,0);
        let (index,input)=eval.next_call().unwrap().unwrap();
        assert_eq!(input["x1"],0.375);
        assert_eq!(input["x2"],-0.25);
        assert_eq!(input["x3"],0.016);
        eval.supply(index,Fields::from([("y0".into(),json!(0.125))])).unwrap();
        assert!(eval.next_call().unwrap().is_none());
        assert_eq!(eval.finish().unwrap()["next0"],0.125);
        for key in ["generation","duration_s","applied","events"] {
            let mut stale=event.clone();
            stale[key]=Value::Null;
            let input=Frame::new(Fields::new(),stale,Fields::new());
            assert!(plan.start(&input,"simulation",1,0).next_call().is_err());
        }
    }
}
