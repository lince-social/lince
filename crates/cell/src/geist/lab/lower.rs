//! Translate a numerical slice of a typed binding into Laboratory's prepared
//! controller. No event JSON, maps or IPC are involved in a solver step.
use super::*;
use lince_laboratory::geist::control::{
    Binding, Channel, Decode, Deployment, Kind, Observation, Route, Schema, Sense,
    trial::{Objective, World},
};
use nucleus::geist::{Domain, graph::{self, Conversion, Field, Graph, Input, Port, Processor, Source},
    stream::Delivery};
use std::collections::BTreeSet;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Controller {
    draft: Draft,
    schema: Schema,
    world: World,
    node: String,
    /// Feature command name -> exported model result.
    outputs: Fields<String>,
    #[serde(default)]
    gate: Option<String>,
    #[serde(default)]
    objective: Option<Objective>,
    period_ns: u64,
    hold_ns: u64,
}

pub(super) fn describe() -> Value {
    json!({"task":"controller","format":graph::FORMAT,
        "inputs":"Select a local model with inputs from /observations/<port> in an event, constants or elapsed /seconds",
        "conversions":["identity","real","wrap"],"outputs":"Feature action name to exported result",
        "gate":"Optional model result. Positive applies, zero passes, negative releases",
        "identity":"Supply the complete feature schema and a matching world or Selection",
        "timing":["period_ns","hold_ns"],"effects":"Private comparison and portable controller package"})
}

fn bounds(f:&Field) -> Result<(f64,f64),String> {
    match &f.domain {
        Domain::Number{min,max,..} => Ok((*min,*max)),
        Domain::Real32{min,max} => Ok((f64::from(*min),f64::from(*max))),
        Domain::Integer{min,max} if min.unsigned_abs()<(1u64<<53) && max.unsigned_abs()<(1u64<<53) =>
            Ok((*min as f64,*max as f64)),
        Domain::Unsigned{min,max} if *max<(1u64<<53) => Ok((*min as f64,*max as f64)),
        _=> Err("Select a bounded numerical field representable by this solver".into()),
    }
}

fn factor(conversion:&Conversion) -> Result<(f64,f64,Option<f64>),String> {
    match conversion {
        Conversion::Identity => Ok((1.,0.,None)),
        Conversion::Real{scale,offset} => Ok((*scale,*offset,None)),
        Conversion::Wrap{scale,offset,period,lower} if *lower == -0.5 * *period =>
            Ok((*scale,*offset,Some(*period))),
        _=>Err("Keep this conversion on the observation worker or choose a centred wrap".into()),
    }
}

fn port<'a>(channels:&'a [Channel], name:&str, field:&Field) -> Result<(usize,&'a Channel),String> {
    let (i,ch)=channels.iter().enumerate().find(|(_,c)|c.name==name)
        .ok_or_else(||format!("Feature has no port named {name}"))?;
    if field.unit.as_deref().unwrap_or("1")!=ch.unit || field.delivery!=Delivery::Value ||
        !matches!((&ch.kind,&field.domain),
        (Kind::Real, Domain::Number{..}|Domain::Real32{..}) |
        (Kind::Integer, Domain::Integer{..}|Domain::Unsigned{..})) {
        return Err(format!("Match the representation and unit of {name} ({})",ch.unit));
    }
    Ok((i,ch))
}

fn value(edge:&Input)->Result<(),String>{
    if edge.timing.is_some() || edge.queue.is_some() || edge.field.delivery!=Delivery::Value || edge.disclose {
        return Err("Use a local value on the feature clock, without disclosure or a stream join".into());
    }
    Ok(())
}

fn sense(g:&Graph, schema:&Schema, edge:&Input) -> Result<Sense,String> {
    value(edge)?;
    let (raw,scale,offset,wrap)=if let Source::Output {node,..}=&edge.source {
        let n=&g.nodes[node];
        let Processor::Convert {conversion}=&n.processor else {
            return Err("Move other processors outside the solver clock".into());
        };
        if edge.optional {return Err("Attach the fallback to the source reading".into());}
        let (scale,offset,wrap)=factor(conversion)?;
        (n.inputs.values().next().ok_or("No operand")?,scale,offset,wrap)
    } else {(edge,1.,0.,None)};
    value(raw)?;
    let (min,max)=bounds(&raw.field)?;
    let source=match &raw.source {
        Source::Literal {value} => Observation::Constant(nucleus::geist::numeric(value)?),
        Source::Event {path} if path=="/seconds" && raw.field.unit.as_deref()==Some("s") => Observation::Seconds,
        Source::Event {path} => {
            let name=path.strip_prefix("/observations/").ok_or("Choose an observation port")?
                .replace("~1","/").replace("~0","~");
            let (i,ch)=port(&schema.inputs,&name,&raw.field)?;
            if min>ch.min || max<ch.max {return Err(format!("{name} may exceed the accepted model input range"));}
            if raw.optional {
                Observation::Optional {port:i, fallback:nucleus::geist::numeric(
                    raw.fallback.as_ref().ok_or("Declare the reading's fallback")?)?}
            } else { Observation::Port(i) }
        }
        _=>return Err("Use a feature port, elapsed time or a constant for a solver input".into()),
    };
    let (to_min,to_max)=bounds(&edge.field)?;
    let (low,high)=if let Some(period)=wrap {(-0.5*period,0.5*period)}
        else {
            let (lo,hi)=match source {
                Observation::Constant(x)=>(x,x),
                Observation::Port(i)|Observation::Optional{port:i,..} => (schema.inputs[i].min,schema.inputs[i].max),
                _ => (min,max),
            };
            let (a,b)=(lo*scale+offset,hi*scale+offset);
            (a.min(b),a.max(b))
        };
    if low<to_min || high>to_max || !low.is_finite() || !high.is_finite() {
        return Err("A converted observation can exceed the model input domain".into());
    }
    Ok(Sense{source,scale,offset,wrap})
}

fn source_index(outputs:&[String],model:&str,p:&Port)->Result<usize,String> {
    if p.node!=model {return Err("Expected an output of the selected numerical model".into());}
    outputs.iter().position(|s|s==&p.port).ok_or("Unknown numerical output".into())
}

impl Controller {
    fn lower(&self) -> Result<(String, Binding, String),String> {
        let d=&self.draft;
        d.validate_routes()?;
        let Runtime::Graph(g)=&d.runtime else {return Err("Choose a version 2 graph".into())};
        let plan=g.prepare(d)?;
        self.schema.validate()?;
        let model=g.nodes.get(&self.node).ok_or("Select a numerical node")?;
        let Processor::Model{artifact,inputs,outputs}=&model.processor else {
            return Err("Only prepared local models can run on this feature clock".into());
        };
        if plan.calls!=1 || g.nodes.values().any(|n|n.guard.is_some())
            || !g.state.is_empty() || !d.actions.is_empty() || !d.reads.is_empty() || d.wake.is_some()
            || !g.signals.is_empty() || g.channel.is_some() || g.trigger.is_some() || self.outputs.is_empty() {
            return Err("Isolate the numerical decision from event processing, saved effects and publication".into());
        }
        let senses=inputs.iter().map(|k|sense(g,&self.schema,&model.inputs[k])
            .map_err(|e|format!("{}.{k}: {e}",self.node))).collect::<Result<Vec<_>,_>>()?;
        let exported=|name:&str|g.exports.get(name).ok_or_else(||format!("Choose an exported result for {name}"));
        let gate=self.gate.as_deref().map(|k|{
            let p=exported(k)?;
            let i=source_index(outputs,&self.node,p)?;
            let f=&model.outputs[&p.port];
            if f.unit.as_deref().unwrap_or("1")!="1" || f.delivery!=Delivery::Value {
                return Err("Choose a dimensionless numerical gate".to_owned());
            }
            Ok(i)
        }).transpose()?;
        let mut actions=Vec::new();
        let mut writers=BTreeSet::new();
        for (target,name) in &self.outputs {
            let p=exported(name)?;
            let node=&g.nodes[&p.node];
            let field=&node.outputs[&p.port];
            let (index,channel)=port(&self.schema.outputs,target,field)?;
            if !writers.insert(index){return Err(format!("Multiple writers for {target}"));}
            let (output,scale,offset)=if p.node==self.node {
                (source_index(outputs,&self.node,p)?,1.,0.)
            } else {
                let Processor::Convert {conversion}=&node.processor else {
                    return Err("Use a local result or one explicit numerical action conversion".into());
                };
                let edge=node.inputs.values().next().ok_or("Missing converter input")?;
                value(edge)?;
                let Source::Output{node,port}=&edge.source else {return Err("Choose a model result".into())};
                let (scale,offset,wrap)=factor(conversion)?;
                if wrap.is_some() || edge.optional {return Err("An action requires a present non-wrapped result".into());}
                (source_index(outputs,&self.node,&Port{node:node.clone(),port:port.clone()})?,scale,offset)
            };
            let (lo,hi)=bounds(field)?;
            let (min,max)=(lo.max(channel.min),hi.min(channel.max));
            if min>max {return Err(format!("No permitted range for {target}"));}
            actions.push(Route{output,port:index,scale,offset,min,max,decode:Decode::Exact});
        }
        let binding=Binding{senses,outputs:outputs.len(),actions,gate,period_ns:self.period_ns,hold_ns:self.hold_ns};
        binding.validate(&self.schema)?;
        Ok((artifact.clone(),binding,plan.digest))
    }
}

pub(super) fn controller(storage:&Private, launcher:&Launcher, cancel:&Cancel, spec:&Value) -> Result<Value,String> {
    let request:Controller=serde_json::from_value(spec.clone()).map_err(error)?;
    let (artifact,binding,revision)=request.lower()?;
    let model=storage.open_model(&artifact)?;
    let worker=dispatch(launcher,Task::Controller{
        deployment:Box::new(Deployment {schema:request.schema.clone(),binding:binding.clone(),model}),
        world:Box::new(request.world),objective:request.objective,binding_digest:revision.clone(),
    },cancel)?;
    let ResultData::Controller{package,comparison}=worker.result else {return Err("Missing verified controller".into());};
    if package.deployment.binding!=binding || package.deployment.schema!=request.schema ||
        digest(&package.deployment.model)?!=artifact {
        return Err("The returned deployment no longer matches the saved graph".into());
    }
    library::register(storage,&artifact,&package.deployment.model,
        Some(library::Mapping::from_graph(request.schema,binding.clone(),revision.clone())))?;
    Ok(json!({"artifact":artifact,"controller":binding,"graph":revision,"package":package,
        "comparison":comparison,"source":worker.source,"enforcement":worker.enforcement,
        "authority":"preview","enabled":false}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hinge()->Controller {
        let mut graph=json!(Graph::direct());
        let field=|name:&str,unit:&str,bound:f64|json!({"meaning":name,"unit":unit,"delivery":"value",
            "domain":{"number":{"min":-bound,"max":bound,"unit":unit}}});
        let mut radians=field("angle","rad",1e6);
        let mut degrees=field("angle","deg",180.);
        radians["frame"]=json!("bottom");
        degrees["frame"]=json!("top");
        graph["nodes"]["convert"]=json!({"version":1,
            "processor":{"kind":"convert","conversion":{"kind":"wrap","lower":-180.,
                "scale":-180./std::f64::consts::PI,"offset":180.,"period":360.}},
            "inputs":{"angle":{"field":radians,"source":{"from":"event","path":"/observations/angle"}}},
            "outputs":{"position":degrees}});
        graph["nodes"]["policy"]=json!({"version":1,"processor":{"kind":"model","artifact":"private",
            "inputs":["speed","position"],"outputs":["force","gate"]},
            "inputs":{"position":{"field":degrees,"source":{"from":"output","node":"convert","port":"position"}},
                "speed":{"field":field("rate","rad/s",1e6),"source":{"from":"event","path":"/observations/rate"}}},
            "outputs":{"force":field("torque","N·m",0.25),"gate":field("decision","1",1.)}});
        for port in ["force","gate"] {
            graph["exports"][port]=json!({"node":"policy","port":port});
        }
        serde_json::from_value(json!({"schema":World::default().snapshot().unwrap().schema,
            "world":World::default(),"node":"policy","period_ns":20000000,"hold_ns":20000000,
            "outputs":{"torque":"force"},"gate":"gate","objective":{},
            "draft":{"name":"Drive","runtime":{"graph":graph},"result":{"read":"/model/force"},
                "budget_ms":3000,"reads":{}}})).unwrap()
    }

    #[test]
    fn graph_and_prepared_controller_share_conventions_and_authority() {
        let mut request=hinge();
        let (_,binding,_)=request.lower().unwrap();
        assert_eq!(binding.gate,Some(1));
        assert_eq!(binding.actions[0].min,-0.25);
        assert_eq!(binding.actions[0].max,0.25);
        for x in [0.,std::f64::consts::FRAC_PI_2,std::f64::consts::PI,-std::f64::consts::FRAC_PI_2] {
            let mut observed=[0.;2];
            binding.observe(&request.schema,|i|Some(if i==0{x}else{-2.}),0,&mut observed).unwrap();
            let Runtime::Graph(g)=&request.draft.runtime else {unreachable!()};
            let plan=g.prepare(&request.draft).unwrap();
            let frame=Frame::new(Fields::new(),json!({"observations":{"angle":x,"rate":-2.}}),Fields::new());
            let mut run=plan.start(&frame,"solver",1,0);
            let (_,sample)=run.next_call().unwrap().unwrap();
            assert_eq!(observed[0],-2.);
            assert!((sample["position"].as_f64().unwrap()-observed[1]).abs()<1e-10);
        }
        request.schema.outputs[0].unit="N".into();
        assert!(request.lower().is_err());
    }
}
