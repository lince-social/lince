//! Cross-owner remapping is deterministic and observation-only. A changed
//! coordinate frame needs an explicit transform, even if every tensor fits.
//! The returned package contains the remapped contract and a selected probe,
//! never the source project's private rows, optimizer, credentials or memory.
use super::{Decode, Deployment, Digest, Kind, Observation, Package, Project, Snapshot, World};
use crate::geist::control::{Channel, model::Requirements};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap,BTreeSet};

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Origin {
    Deployment(Box<Deployment>),
    Package(String),
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Map {
    pub target: String,
    pub from_unit: String,
    pub to_unit: String,
    #[serde(default)]
    pub reverse: bool,
    /// On a reading this shift is expressed in the training unit. On an
    /// action it is expressed in the receiving unit, after sign conversion.
    #[serde(default)]
    pub offset: f64,
    /// Reading-only wrap in the training unit, prior to normalization.
    pub wrap: Option<f64>,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub tick_ns: u64,
    pub observed_latency_ns: u64,
    pub authorized_latency_ns: u64,
    #[serde(default)]
    pub readings: BTreeMap<String,Map>,
    #[serde(default)]
    pub commands: BTreeMap<String,Map>,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub source: Origin,
    pub target: Snapshot,
    pub options: Options,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub source: Digest,
    pub target: Digest,
    pub runtime: String,
    pub options: Options,
    pub sample_every: u64,
    pub hold_steps: u64,
    pub requirements: Requirements,
    pub needs_fresh_activation: bool,
    pub package: Package,
}

fn factor(a:&str,b:&str) -> Result<f64,String> {
    if a == b { return Ok(1.); }
    match (a,b) {
        ("deg","rad") | ("deg/s","rad/s") => Ok(std::f64::consts::PI/180.),
        ("rad","deg") | ("rad/s","deg/s") => Ok(180./std::f64::consts::PI),
        ("mm","m") | ("mm/s","m/s") | ("g","kg") | ("ms","s") | ("mN·m","N·m") => Ok(0.001),
        ("m","mm") | ("m/s","mm/s") | ("kg","g") | ("s","ms") | ("N·m","mN·m") => Ok(1000.),
        ("s","ns") => Ok(1e9),
        ("ns","s") => Ok(1e-9),
        _ => Err(format!("No declared numerical conversion from {a} to {b}")),
    }
}

struct Mapping<'a> {
    target: BTreeMap<&'a str,(usize,&'a Channel)>,
    aliases: &'a BTreeMap<String,Map>,
    consumed: BTreeSet<&'a str>,
    bound: BTreeMap<usize,usize>,
    reading: bool,
}

impl<'a> Mapping<'a> {
    fn new(channels:&'a [Channel], aliases:&'a BTreeMap<String,Map>, reading:bool) -> Self {
        Self {
            target:channels.iter().enumerate().map(|(i,c)|(c.name.as_str(),(i,c))).collect(),
            aliases,consumed:BTreeSet::new(),bound:BTreeMap::new(),reading,
        }
    }
    fn resolve(&mut self,old:usize,prior:&Channel) -> Result<(usize,f64,f64,Option<f64>),String> {
        let alias = self.aliases.get_key_value(&prior.name);
        let name = alias.map_or(prior.name.as_str(),|(_,v)|v.target.as_str());
        let &(index,next) = self.target.get(name).ok_or_else(||format!("Missing transfer channel {name}"))?;
        if next.kind != prior.kind || self.bound.insert(index,old).is_some_and(|a|a != old) {
            return Err(format!("Incompatible kind or repeated transfer target {name}"));
        }
        let (a,b) = if self.reading { (next,prior) } else { (prior,next) };
        let (scale,offset,wrap) = match alias {
            None if a.unit == b.unit => (1.,0.,None),
            None => return Err(format!("Review the unit change for {name}")),
            Some((key,m)) => {
                self.consumed.insert(key.as_str());
                if m.from_unit != a.unit || m.to_unit != b.unit || !m.offset.is_finite()
                    || m.wrap.is_some_and(|p| !self.reading || p <= 0. || !p.is_finite())
                { return Err(format!("Changed units or invalid transform for {name}")); }
                let scale = factor(&a.unit,&b.unit)? * if m.reverse {-1.}else{1.};
                if a.kind != Kind::Real && (scale != 1. || m.offset != 0. || m.wrap.is_some()) {
                    return Err(format!("Use an explicit class decoder for {name}"));
                }
                (scale,m.offset,m.wrap)
            }
        };
        Ok((index,scale,offset,wrap))
    }
}

impl Request {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Report,String> {
        if stop() { return Err("Transfer cancelled".into()); }
        self.target.validate()?;
        let mut deployment = match self.source {
            Origin::Deployment(d) => *d,
            Origin::Package(bytes) => Package::open(bytes.as_bytes())?.deployment,
        };
        deployment.model.verify_import()?;
        let source = deployment.digest()?;
        let target = self.target.schema.digest()?;
        let options = self.options;
        let period = deployment.binding.period_ns;
        let hold = deployment.binding.hold_ns;
        if options.tick_ns == 0 || !period.is_multiple_of(options.tick_ns)
            || !hold.is_multiple_of(options.tick_ns) || options.authorized_latency_ns > period
            || options.observed_latency_ns > options.authorized_latency_ns
        { return Err("The target tick or observed latency violates the policy schedule".into()); }
        let mut reads = Mapping::new(&self.target.schema.inputs,&options.readings,true);
        let mut writes = Mapping::new(&self.target.schema.outputs,&options.commands,false);
        for sense in &mut deployment.binding.senses {
            if stop() { return Err("Transfer cancelled".into()); }
            let old = match sense.source {
                Observation::Seconds | Observation::Constant(_) => continue,
                Observation::Available(i) | Observation::Port(i) | Observation::Optional{port:i,..} => i,
            };
            let prior = &deployment.schema.inputs[old];
            let (index,scale,offset,wrap) = reads.resolve(old,prior)?;
            if matches!(sense.source,Observation::Available(_)) {
                sense.source = Observation::Available(index);
                continue;
            }
            let next = &self.target.schema.inputs[index];
            let range = if let Some(p) = wrap { [-0.5*p,0.5*p] }
                else { [next.min*scale+offset,next.max*scale+offset] };
            if !range.into_iter().all(|x| prior.accepts(x)) {
                return Err(format!("The new range of {} exceeds the original reading contract", next.name));
            }
            if let Some(p) = wrap {
                if sense.wrap.is_some() || sense.offset != 0. || sense.scale <= 0. {
                    return Err("Use a separate preprocessing step for nested or reversed wrapping".into());
                }
                sense.wrap = Some(p * sense.scale);
            }
            sense.source = match sense.source {
                Observation::Optional {fallback,..} => Observation::Optional{
                    port:index,fallback:(fallback-offset)/scale,
                },
                _ => Observation::Port(index),
            };
            sense.offset += sense.scale*offset;
            sense.scale *= scale;
        }
        for action in &mut deployment.binding.actions {
            let old = action.port;
            let prior = &deployment.schema.outputs[old];
            let (index,scale,offset,_) = writes.resolve(old,prior)?;
            if (scale != 1. || offset != 0.) && !matches!(action.decode,Decode::Exact|Decode::Clamp) {
                return Err("Re-declare the categorical decoder before transferring outputs".into());
            }
            let a = action.min*scale+offset;
            let b = action.max*scale+offset;
            action.min = a.min(b);
            action.max = a.max(b);
            action.scale *= scale;
            action.offset = action.offset*scale+offset;
            action.port = index;
        }
        if reads.consumed.len() != options.readings.len() || writes.consumed.len() != options.commands.len() {
            return Err("A transfer mapping names an unused source channel".into());
        }
        if stop() { return Err("Transfer cancelled".into()); }
        let runtime = deployment.model.runtime_family().into();
        let requirements = deployment.model.prepare()?.requirements();
        let mut project = Project::new(World::Selection(self.target))?;
        project.rebind(deployment.binding)?;
        project.install(deployment.model,"Transferred policy. Preview required after each owner or grant change.".into())?;
        // Run exactly the new target snapshot in shadow. Verify the reduced
        // package with fresh memory before returning it to the caller.
        let package = Package::open(&Package::export(&project,&project.preview()?)?)?;
        Ok(Report { source,target,options:options.clone(),runtime,requirements,
            sample_every:period/options.tick_ns,hold_steps:hold/options.tick_ns,
            needs_fresh_activation:true,package })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geist::control::{Schema,model::Model};
    use std::f64::consts::{FRAC_PI_2,PI};

    fn request(angle:f64) -> Request {
        let a = Schema { identity:"training".into(),revision:1,
            inputs:vec![Channel::real("top","deg",-180.,180.)],
            outputs:vec![Channel::real("clockwise","N·m",-0.5,0.5)] };
        let b = Schema { identity:"new hinge".into(),revision:7,
            inputs:vec![Channel::real("bottom","rad",-PI,PI),Channel::real("unused","m",0.,10.)],
            outputs:vec![Channel::real("torque","N·m",-0.5,0.5)] };
        Request {
            source:Origin::Deployment(Box::new(Deployment::direct(a,Model::rule("x0/360",1,1).unwrap(),50_000_000).unwrap())),
            target:Snapshot{ schema:b,values:vec![Some(angle),Some(9.)] },
            options:Options{ tick_ns:5_000_000,observed_latency_ns:1200,authorized_latency_ns:2_000_000,
                readings:BTreeMap::from([("top".into(),Map{target:"bottom".into(),
                    from_unit:"rad".into(),to_unit:"deg".into(),reverse:true,offset:180.,wrap:Some(360.)})]),
                commands:BTreeMap::from([("clockwise".into(),Map{target:"torque".into(),
                    from_unit:"N·m".into(),to_unit:"N·m".into(),reverse:true,offset:0.,wrap:None})]),
            },
        }
    }

    #[test]
    fn transfer_keeps_coordinate_conversion_gate_and_sampling_in_the_portable_example() {
        for (angle,expected) in [(0.,-180.),(FRAC_PI_2,90.),(PI,0.),(-FRAC_PI_2,-90.)] {
            let report = request(angle).run(||false).unwrap();
            assert_eq!((report.sample_every,report.hold_steps),(10,10));
            let preview = report.package.example;
            assert_eq!(preview.values,[Some(angle),None]);
            assert!((preview.input[0]-expected).abs()<1e-10);
            assert!((preview.commands[0].value+expected/360.).abs()<1e-10);
        }
        for i in 0..5 {
            let mut r = request(0.);
            match i {
                0 => r.target.schema.inputs[0].unit = "turn".into(),
                1 => r.target.values[0] = None,
                2 => r.options.tick_ns = 3_000_000,
                3 => r.options.observed_latency_ns = 9_000_000,
                _ => r.target.schema.outputs[0].max = 0.25,
            }
            assert!(r.run(||false).is_err());
        }
    }
}
