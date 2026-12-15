//! A private numerical experiment is an editable graph of methods on one
//! pinned owner offer. Native owners provide the plant and grant. The search
//! cannot rewrite the observations, decoder, evaluator or held-out conditions.
//! Graph branches never inherit an activation or optimizer state.
use super::{Data,Fit};
use crate::geist::{
    Digest,fingerprint,
    control::{
        Deployment,model::Model,project::{Package,Project},
        train::{Config,Loss,Split},trial::{self,Problem,World},
    },
};
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet},time::{Duration,Instant}};

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub role: String,
    pub owner: Digest,
    pub problem: Problem,
    pub seed: u64,
    pub validation: u32,
    pub withheld: u32,
    /// Absolute error in the scored channel's unit at the terminal boundary.
    pub tolerance: Option<f64>,
    pub budget: Budget,
    pub nodes: BTreeMap<String,Node>,
    pub compare: BTreeSet<String>,
}

#[derive(Clone,Copy,Debug,Serialize,Deserialize)]
#[serde(default,deny_unknown_fields)]
pub struct Budget {
    pub solver_steps: u64,
    pub training_rows: u64,
    pub scalar_work: u64,
    pub policy_bytes: u64,
    pub wall_ms: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self { solver_steps: 10_000_000, training_rows: 1_000_000,
            scalar_work: 2_000_000_000, policy_bytes: 32<<20, wall_ms: 120_000 }
    }
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub version: u16,
    pub method: Method,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Method {
    Policy(Model),
    Rule(String),
    /// A positive result selects yes for this observation. The unchosen
    /// branch's private memory remains frozen on this boundary.
    Switch { condition: Model, yes: String, no: String },
    /// All branches see the same model-space input. The reducer receives
    /// their outputs concatenated in this order and returns one decision.
    Parallel { policies: Vec<String>, reducer: Model },
    /// A short sequence of same-shape pre- and post-processing models.
    Chain { before: Vec<Model>, policy: String, after: Vec<Model> },
    Demonstrate { teacher: String, episodes: u32, config: Config },
    Optimize(Config),
    /// Select on validation only. No final score is fed into another node.
    BestOf(BTreeSet<String>),
}

impl Method {
    fn dependencies(&self) -> Vec<&str> {
        match self {
            Self::Policy(_) | Self::Rule(_) | Self::Optimize(_) => vec![],
            Self::Switch{yes,no,..} => vec![yes,no],
            Self::Parallel{policies,..} => policies.iter().map(String::as_str).collect(),
            Self::Chain{policy,..} => vec![policy],
            Self::Demonstrate{teacher,..} => vec![teacher],
            Self::BestOf(ids) => ids.iter().map(String::as_str).collect(),
        }
    }
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Reservation {
    pub order: Vec<String>,
    pub steps: u64,
    pub training_rows: u64,
    pub scalar_work: u64,
    pub policy_bytes: u64,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Measurement {
    pub start: u64,
    pub score: f64,
    pub passive: f64,
    pub applications: u32,
    pub terminal_error: f64,
    pub worst_abs_command: f64,
    pub violations: u32,
    pub passive_violations: u32,
    pub first_failure_ns: Option<u64>,
    pub trajectory: Digest,
    /// Matched samples of the scored reading for an anonymous comparison.
    /// Hard constraints and the trajectory digest always use the full run.
    pub clip: Vec<(u64,f64)>,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Evaluation {
    pub node: String,
    pub dependencies: Vec<String>,
    pub policy: Digest,
    pub work: usize,
    pub bytes: u64,
    pub feasible: bool,
    pub mean: f64,
    pub trials: Vec<Measurement>,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Report {
    pub task: Digest,
    pub role: String,
    pub contract: Digest,
    pub reservation: Reservation,
    pub validation: BTreeMap<String,Evaluation>,
    pub frontier: Vec<String>,
    pub frozen: Option<String>,
    pub withheld: Option<Evaluation>,
    pub prediction_only: bool,
    pub score_unit: String,
    pub package: Option<Package>,
}

#[derive(Clone,Copy)]
struct Shape {
    size: u64,
    work: u64,
    depth: usize,
}

fn shape(model:&Model, dims:(usize,usize), period:u64) -> Result<Shape,String> {
    let (_,size) = fingerprint(model,32<<20)?;
    model.verify_import()?;
    let prepared = model.prepare()?;
    let r = prepared.requirements();
    if prepared.shape()!=dims || r.period_ns.is_some_and(|t| t != period) {
        return Err(format!("Expected {} readings and {} results every {period} ns",dims.0,dims.1));
    }
    Ok(Shape {size,work:r.work as u64,depth:1})
}

fn dense(cfg:&Config,n:usize,m:usize) -> Result<Shape,String> {
    cfg.validate()?;
    if cfg.loss != Loss::Mse || !cfg.splits.is_empty() || !cfg.masks.is_empty() {
        return Err("Use continuous outputs and the experiment's complete trajectory split".into());
    }
    let mut previous = n;
    let mut weights = 0;
    for next in cfg.hidden.iter().copied().chain([m]) {
        weights += (previous+1)*next;
        previous = next;
    }
    if weights > 1<<20 { return Err("Reduce candidate layer widths".into()); }
    Ok(Shape {size:4096+weights as u64 * 32,work:weights as u64,depth:1})
}

fn name(s:&str) -> bool {
    !s.trim().is_empty() && s.trim()==s && s.len()<=96 && !s.chars().any(char::is_control)
}

impl Request {
    pub fn example() -> Result<Self,String> {
        let p = Project::new(World::default())?;
        let owner = p.snapshot()?.schema.digest()?;
        let mut problem = p.problem;
        problem.goal.horizon = 100;
        let mut request = Self {
            version:1,role:"hinge".into(),owner,problem,seed:7,validation:4,withheld:4,
            tolerance:None,budget:Budget::default(),nodes:BTreeMap::new(),compare:BTreeSet::new(),
        };
        for (id,rule) in [("Damp","-x1"),("Restore","-1.6*x0 - 0.4*x1")] {
            request.add(id,Method::Rule(rule.into()))?;
        }
        Ok(request)
    }

    pub fn add(&mut self,id:&str,method:Method) -> Result<(),String> {
        if !name(id) || self.nodes.contains_key(id) || self.nodes.len()>=32 {
            return Err("Use a unique experiment node name, up to 32 nodes".into());
        }
        self.nodes.insert(id.into(),Node {version:1,method});
        self.compare.insert(id.into());
        Ok(())
    }

    pub fn contract(&self) -> Result<Digest,String> {
        Ok(fingerprint(&(self.version,&self.role,self.owner,&self.problem,self.seed,
            self.validation,self.withheld,self.tolerance),64<<20)?.0)
    }

    /// Admission validates topology, versions and the aggregate upper bound
    /// without initializing a trainer, sampling a trajectory or mutating a job.
    pub fn reserve(&self) -> Result<Reservation,String> {
        let b = self.budget;
        if self.version!=1 || !name(&self.role) || self.nodes.is_empty() || self.nodes.len()>32
            || self.compare.is_empty() || self.compare.iter().any(|id|!self.nodes.contains_key(id))
            || !(1..=64).contains(&self.validation) || !(1..=64).contains(&self.withheld)
            || self.tolerance.is_some_and(|v|!v.is_finite() || v<0.)
            || b.solver_steps>100_000_000 || b.policy_bytes>64<<20 || b.training_rows>1<<28
            || b.scalar_work>32_000_000_000 || !(1..=600_000).contains(&b.wall_ms)
        { return Err("Invalid experiment version, roles, products or budget".into()); }
        let snapshot = self.problem.validate()?;
        if self.owner != snapshot.schema.digest()? {
            return Err("The owner's identity, units, channel order or revision changed".into());
        }
        let mut owner_work = 0u64;
        let mut owner_bytes = 0u64;
        let predictor = match &self.problem.world {
            World::Prediction { transition,.. } => Some(transition),
            _ => None,
        };
        for model in self.problem.goal.measure.as_deref().into_iter().chain(predictor) {
            model.verify_import()?;
            owner_bytes = owner_bytes.saturating_add(fingerprint(model,32<<20)?.1);
            owner_work = owner_work.saturating_add(model.prepare()?.requirements().work as u64);
        }
        let p = &self.problem;
        let n = p.binding.senses.len();
        let m = p.binding.outputs;
        let period = p.binding.period_ns;
        let horizon = u64::from(p.goal.horizon);
        let mut shapes = BTreeMap::<String,Shape>::new();
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut rows = 0u64;
        let mut bytes = owner_bytes;
        let mut work = 0u64;
        let mut trials = (self.nodes.len() as u64 * u64::from(self.validation) + u64::from(self.withheld))*2;
        while shapes.len() < self.nodes.len() {
            let (id,node) = self.nodes.iter().find(|(id,node)| !shapes.contains_key(*id)
                && node.method.dependencies().iter().all(|k|shapes.contains_key(*k)))
                .ok_or("Dependency missing or cycle without a delayed memory register")?;
            if node.version!=1 || !name(id) { return Err("Unknown node version or invalid identity".into()); }
            let product = match &node.method {
                Method::Policy(model)=>shape(model,(n,m),period)?,
                Method::Rule(rule)=>shape(&Model::rule(rule,n,m)?,(n,m),period)?,
                Method::Demonstrate{teacher,episodes,config}=>{
                    let spec = dense(config,n,m)?;
                    if !(3..=512).contains(episodes)
                        || self.seed.checked_add(u64::from(*episodes)-1).is_none() {
                        return Err("Choose 3–512 whole teacher episodes with valid seeds".into());
                    }
                    let count = u64::from(*episodes);
                    let examples = count*horizon;
                    if examples > 1<<20 || examples*(n+m) as u64 > 4_000_000 {
                        return Err("Choose 3–512 whole teacher episodes within the example limit".into());
                    }
                    trials += count;
                    let fit = examples*(2*u64::from(config.epochs)+3);
                    rows += fit;
                    work = work.saturating_add(fit.saturating_mul(spec.work))
                        .saturating_add(examples.saturating_mul(shapes[teacher].work));
                    config.admit_decisions(n,m,fit)?;
                    spec
                }
                Method::Optimize(config)=>{
                    let spec = dense(config,n,m)?;
                    p.search_cost(config,None,config.epochs)?;
                    let count = config.search_steps(None,config.epochs)?;
                    trials += count;
                    work = work.saturating_add(count.saturating_mul(horizon).saturating_mul(spec.work));
                    spec
                }
                Method::Switch{condition,yes,no}=>{
                    let c = shape(condition,(n,1),period)?;
                    let (a,z) = (shapes[yes],shapes[no]);
                    Shape {depth:1+a.depth.max(z.depth), size:c.size+a.size+z.size+512,
                        work:c.work+a.work+z.work+1}
                }
                Method::Parallel{policies,reducer}=>{
                    let width = policies.len().saturating_mul(m);
                    if !(2..=16).contains(&policies.len()) || width>4096 {
                        return Err("Choose 2–16 branches and up to 4096 reducer inputs".into());
                    }
                    let mut result = shape(reducer,(width,m),period)?;
                    result.size += 512;
                    for key in policies {
                        let part = shapes[key];
                        result.depth = result.depth.max(2+part.depth);
                        result.size += part.size;
                        result.work += part.work;
                    }
                    result
                }
                Method::Chain{before,policy,after}=>{
                    if !(1..=14).contains(&(before.len()+after.len())) {
                        return Err("Choose 1–14 bounded preprocessing or decoding stages".into());
                    }
                    let mut result = shapes[policy];
                    result.size += 512;
                    result.depth += 1;
                    for (list,width) in [(before,n),(after,m)] {
                        for stage in list {
                            let part = shape(stage,(width,width),period)?;
                            result.size += part.size;
                            result.work += part.work;
                        }
                    }
                    result
                }
                Method::BestOf(ids)=>{
                    if ids.is_empty() { return Err("Choose at least one candidate".into()); }
                    let mut spec = Shape{depth:0,size:0,work:0};
                    for key in ids {
                        let p = shapes[key];
                        spec.depth=spec.depth.max(p.depth);
                        spec.work=spec.work.max(p.work);
                        spec.size=spec.size.max(p.size);
                    }
                    spec
                }
            };
            bytes = bytes.saturating_add(product.size);
            work = work.saturating_add(product.work.saturating_mul(horizon)
                .saturating_mul(u64::from(self.validation)));
            if product.depth>4 || product.work>4<<20 || rows>b.training_rows
                || bytes>b.policy_bytes || work>b.scalar_work
            { return Err(format!("Experiment budget exceeded while admitting {id}")); }
            shapes.insert(id.clone(),product);
            order.push(id.clone());
        }
        let final_work = self.compare.iter().map(|id|shapes[id].work).max().unwrap_or_default();
        work = work.saturating_add(final_work.saturating_mul(horizon).saturating_mul(self.withheld.into()));
        // Both branches evaluate the objective. A predictive world also
        // advances a private transition model in each baseline and trial.
        work = work.saturating_add(owner_work.saturating_mul(horizon).saturating_mul(trials));
        let steps = p.charge(trials)?;
        if steps>b.solver_steps || work>b.scalar_work {
            return Err("Reduce the number or horizon of the independent trials".into());
        }
        Ok(Reservation {order,steps,training_rows:rows,scalar_work:work,policy_bytes:bytes})
    }
}

fn best(ids:&BTreeSet<String>,scores:&BTreeMap<String,Evaluation>) -> Option<String> {
    ids.iter().filter(|k|scores[*k].feasible)
        .min_by(|a,b| {
            let (x,y) = (&scores[*a],&scores[*b]);
            y.mean.total_cmp(&x.mean).then(x.work.cmp(&y.work))
                .then(x.bytes.cmp(&y.bytes)).then(a.cmp(b))
        }).cloned()
}

fn dominates(a:&Evaluation,b:&Evaluation) -> bool {
    a.feasible && a.mean>=b.mean && a.bytes<=b.bytes && a.work<=b.work
        && (a.mean>b.mean || a.bytes<b.bytes || a.work<b.work)
}

impl Request {
    fn evaluate(&self,id:&str,model:&Model,split:Split,count:u32,stop:&impl Fn()->bool)
        -> Result<Evaluation,String>
    {
        let mut trials = Vec::with_capacity(count as usize);
        let mut mean = 0.;
        let mut feasible = true;
        for i in 0..count {
            // Sampling has its own domain. No model, topology or candidate ID
            // influences the start, even if a validation leader is removed.
            let bytes = fingerprint(&("campaign/v1",self.seed,split,i),1024)?.0;
            let start = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            let mut worst_abs_command = 0f64;
            let mut trace = blake3::Hasher::new();
            trace.update(b"lince validation trajectory/v1");
            trace.update(&start.to_le_bytes());
            let c = trial::rollout(&self.problem,model,Some((start,split)),true,|policy,plant,decision| {
                trace.update(&plant.now().to_le_bytes());
                trace.update(&[decision as u8]);
                for row in [plant.state(),policy.input(),policy.output(),plant.levels()] {
                    trace.update(&(row.len() as u64).to_le_bytes());
                    for x in row { trace.update(&x.to_bits().to_le_bytes()); }
                }
                for x in plant.levels() { worst_abs_command = worst_abs_command.max(x.abs()); }
                Ok(())
            },stop)?;
            // Every pre-action boundary is represented above. Include the
            // final settled observation, passive sample and physical report.
            trace.update(&fingerprint(&c,64<<20)?.0);
            let frame = c.frames.last().ok_or("Missing terminal observation")?;
            let g = &self.problem.goal;
            let terminal_error = (frame.state[g.port]-g.target).abs();
            if !terminal_error.is_finite() { return Err("Terminal error overflow".into()); }
            let failed = self.tolerance.is_some_and(|limit|terminal_error>limit);
            let passive_failed = self.tolerance.is_some_and(|limit|
                (frame.ordinary[g.port]-g.target).abs()>limit);
            let violations = c.violations+u32::from(failed);
            feasible &= violations==0;
            mean += c.score/f64::from(count);
            trials.push(Measurement {
                start,score:c.score,passive:c.ordinary,applications:c.applied,terminal_error,
                worst_abs_command,violations,passive_violations:c.ordinary_violations+u32::from(passive_failed),
                first_failure_ns:c.first_violation_ns.or_else(||failed.then_some(frame.at)),
                trajectory:*trace.finalize().as_bytes(),
                clip:c.frames.iter().enumerate().filter(|(i,_)|
                    i.is_multiple_of(c.frames.len().div_ceil(24)) || *i+1==c.frames.len())
                    .map(|(_,f)|(f.at,f.state[g.port])).collect(),
            });
        }
        if !mean.is_finite() { return Err("Experiment score overflow".into()); }
        let (policy,bytes) = fingerprint(model,32<<20)?;
        Ok(Evaluation {
            node:id.into(),dependencies:self.nodes[id].method.dependencies().into_iter()
                .map(str::to_owned).collect(),
            policy,work:model.prepare()?.requirements().work,bytes,feasible,mean,trials,
        })
    }

    pub fn run(self,stop:impl Fn()->bool)->Result<Report,String> {
        let clock = Instant::now();
        let abort = ||stop() || clock.elapsed()>=Duration::from_millis(self.budget.wall_ms);
        if abort() { return Err("Experiment cancelled".into()); }
        let task = fingerprint(&self,64<<20)?.0;
        let contract = self.contract()?;
        let reservation = self.reserve()?;
        let mut models = BTreeMap::<String,Model>::new();
        let mut validation = BTreeMap::<String,Evaluation>::new();
        let mut bytes = 0u64;
        let snapshot = self.problem.validate()?;
        let n = self.problem.binding.senses.len();
        let m = self.problem.binding.outputs;
        let fit = |config:&Config,data:Data|->Result<Model,String> {
            let report = Fit{data,config:config.clone(),initial:None,resume:None,epochs:config.epochs}
                .run(&abort)?;
            if !report.complete || report.stopped || abort() {
                return Err("Experiment stopped before the candidate was ready".into());
            }
            Ok(report.model)
        };
        for id in &reservation.order {
            if abort() { return Err("Experiment cancelled or timed out".into()); }
            let model = match &self.nodes[id].method {
                Method::Policy(model)=>model.clone(),
                Method::Rule(rule)=>Model::rule(rule,n,m)?,
                Method::Switch{condition,yes,no}=>Model::select(
                    condition.clone(),models[yes].clone(),models[no].clone())?,
                Method::Parallel{policies,reducer}=>{
                    let inputs = policies.iter().map(|id|models[id].clone()).collect();
                    Model::chain(vec![Model::parallel(inputs)?,reducer.clone()])?
                }
                Method::Chain{before,policy,after}=>{
                    let mut chain = before.clone();
                    chain.push(models[policy].clone());
                    chain.extend(after.iter().cloned());
                    Model::chain(chain)?
                }
                Method::Demonstrate{teacher,episodes,config}=>{
                    let rows = trial::teach(&self.problem,&models[teacher],*episodes,self.seed,&abort)?;
                    fit(config,Data::Examples(rows))?
                }
                Method::Optimize(config)=>fit(config,Data::Simulation(Box::new(self.problem.clone())))?,
                Method::BestOf(ids)=>{
                    let key = best(ids,&validation)
                        .ok_or_else(||format!("No feasible predecessor for {id}"))?;
                    models[&key].clone()
                }
            };
            let d = Deployment {
                schema:snapshot.schema.clone(),binding:self.problem.binding.clone(),model,
            };
            d.validate().map_err(|e|format!("Candidate {id} failed to bind. {e}"))?;
            let result = self.evaluate(id,&d.model,Split::Validation,self.validation,&abort)?;
            bytes += result.bytes;
            if bytes>reservation.policy_bytes {
                return Err("Compiled policy exceeded its storage reservation".into());
            }
            validation.insert(id.clone(),result);
            models.insert(id.clone(),d.model);
        }
        let frontier = self.compare.iter().filter(|k|validation[*k].feasible &&
            !self.compare.iter().any(|j|dominates(&validation[j],&validation[*k])))
            .cloned().collect();
        let frozen = best(&self.compare,&validation);
        let withheld = frozen.as_ref().map(|id|
            self.evaluate(id,&models[id],Split::Test,self.withheld,&abort)).transpose()?;
        // A failed exam does not cause a runner-up to see the same exam.
        // Prediction-only comparisons are still useful for planning, but
        // cannot authorize or mint a controller for the real owner.
        let prediction_only = matches!(&self.problem.world,World::Prediction{..});
        let package = if let Some(exam) = &withheld && exam.feasible && !prediction_only {
            let mut project = Project::new(self.problem.world.clone())?;
            project.rebind(self.problem.binding.clone())?;
            project.install(models[&exam.node].clone(),format!("Frozen candidate {}",exam.node))?;
            let bytes = Package::export(&project,&project.preview()?)?;
            Some(Package::open(&bytes)?)
        } else { None };
        if abort() { return Err("Experiment cancelled before publication".into()); }
        let score_unit=snapshot.schema.inputs[self.problem.goal.port].unit.clone();
        Ok(Report {task,role:self.role,contract,reservation,validation,frontier,frozen,withheld,score_unit,
            prediction_only,package})
    }
}

impl Report {
    /// Construct blinded comparisons only from validation traces. No held-out
    /// rollout or activation is reachable from the preference editor.
    pub fn ballot(&self, first:&str, second:&str, rubric:&str)
        ->Result<crate::geist::learning::feedback::Study,String>
    {
        use crate::geist::{goals::{Constraint,Score,Unit,Verdict},learning::feedback::*};
        if rubric.trim().is_empty() || rubric.len()>4096 || first==second {
            return Err("Select different methods and a short comparison question".into());
        }
        let mut candidates=Vec::new();
        for name in [first,second] {
            let r=self.validation.get(name).ok_or("No such validation candidate")?;
            if !(1..=64).contains(&r.trials.len()) {return Err("Invalid comparison cohort".into());}
            for trial in &r.trials {
                let duration_ns=trial.clip.last().ok_or("Missing comparison samples")?.0;
                candidates.push(Candidate {
                    policy:r.policy,clip:trial.trajectory,
                    start_and_disturbances:fingerprint(&(self.contract,trial.start),1024)?.0,
                    duration_ns,
                    score:Score{task:self.task,checks:vec![Constraint{
                        name:"Owner violations".into(),source:"private validation".into(),
                        unit:Unit::Count,worst:Some(f64::from(trial.violations)),
                        at_ns:trial.first_failure_ns.unwrap_or(duration_ns),
                        verdict:if trial.violations==0 {Verdict::Pass}else{Verdict::Fail},
                    }],objectives:[trial.terminal_error,0.,0.,r.bytes as f64,r.work as f64]},
                });
            }
        }
        let n=self.validation[first].trials.len();
        if candidates.len()!=n*2 {return Err("Unmatched validation starts".into());}
        Ok(Study{task:self.task,rubric:crate::geist::digest(rubric.as_bytes()),
            seed:u64::from_le_bytes(self.contract[..8].try_into().unwrap()),
            budget:n as u16,cost_micros:0,candidates,votes:vec![],
            next:Some(Match{first:0,second:n,evaluation_only:false})})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_identity_and_cycle_fail_before_collection() {
        let p = Request::example().unwrap();
        let mut q = p.clone();
        q.budget.solver_steps = 1;
        assert!(q.reserve().is_err());
        q = p.clone();
        q.owner[0] ^= 1;
        assert!(q.reserve().is_err());
        q = p.clone();
        q.add("A",Method::BestOf(["B".into()].into())).unwrap();
        assert!(q.reserve().is_err());
        q.add("B",Method::BestOf(["A".into()].into())).unwrap();
        assert!(q.reserve().is_err());
        assert!(p.run(||true).is_err());
    }

    #[test]
    fn common_starts_one_exam_and_portable_frozen_candidate() {
        let mut p = Request::example().unwrap();
        let keys = ["Damp".to_string(),"Restore".to_string()];
        p.add("Average",Method::Parallel {
            policies:keys.to_vec(),reducer:Model::rule("0.5*x0 + 0.5*x1",2,1).unwrap(),
        }).unwrap();
        p.add("Choice",Method::Switch{
            condition:Model::rule("x0",2,1).unwrap(),yes:keys[0].clone(),no:keys[1].clone(),
        }).unwrap();
        p.add("Best",Method::BestOf(keys.into())).unwrap();
        let run = p.clone().run(||false).unwrap();
        assert_eq!(run.validation["Damp"].trials[0].start,run.validation["Choice"].trials[0].start);
        let exam = run.withheld.as_ref().unwrap();
        assert_eq!(Some(&exam.node),run.frozen.as_ref());
        assert_ne!(exam.trials[0].start,run.validation["Damp"].trials[0].start);
        assert_eq!(exam.policy,fingerprint(&run.package.unwrap().deployment.model,32<<20).unwrap().0);
        let replay = p.clone().run(||false).unwrap();
        assert_eq!(exam.trials[0].trajectory,replay.withheld.unwrap().trials[0].trajectory);
        p.nodes.remove("Best");
        p.compare.remove("Best");
        p.tolerance = Some(0.);
        let infeasible = p.run(||false).unwrap();
        assert!(infeasible.frontier.is_empty() && infeasible.withheld.is_none());
        assert!(infeasible.package.is_none());
    }
}
