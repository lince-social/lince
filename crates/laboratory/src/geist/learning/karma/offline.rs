//! Private symbolic search. The search contract is a physical hinge with a
//! signed torque grant. Only the independent decimal Karma program is exported.
//! The chair experiment uses a separate clocked, stateful rule and explicitly
//! records disagreements with its learned comparator.
use super::{Brace, Controller, Example, assess, distill, package};
use crate::geist::{
    Digest, digest,
    control::{model::Model, train::{self,Config,Loss,Split}},
    wind::{self, Design, Gust},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value,json};

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Request {
    Hinge(HingeSearch),
    Chair { seed: u64, epochs: u32 },
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(default,deny_unknown_fields)]
pub struct HingeSearch {
    pub stiffness_nm_per_rad: Vec<f64>,
    pub damping_nm_s_per_rad: Vec<f64>,
    pub permit_wind: bool,
    pub switching_penalty_j: f64,
    pub tolerance_nm: f64,
    /// A teacher reads angle, speed, and optionally the signed wind torque.
    /// It emits requested torque and optionally an apply flag.
    pub teacher: Option<Model>,
}

impl Default for HingeSearch {
    fn default() -> Self {
        Self {
            stiffness_nm_per_rad: vec![0.,1.6,4.,8.],
            damping_nm_s_per_rad: vec![0.4,1.,3.],
            permit_wind: true, switching_penalty_j: 0.001, tolerance_nm: 0.005,
            teacher: None,
        }
    }
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub feasible: bool,
    pub summary: String,
    pub model: Option<Model>,
    pub source: Digest,
    pub evidence: Value,
}

impl Request {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Report,String> {
        if stop() { return Err("Offline search cancelled".into()); }
        let id = crate::geist::fingerprint(&self,64 << 20)?.0;
        match self {
            Self::Hinge(spec) => spec.run(id,&stop),
            Self::Chair {seed,epochs} => chair(id,seed,epochs,&stop),
        }
    }
}

#[derive(Clone,Debug,Serialize)]
struct Attempt {
    k: f64,
    c: f64,
    wind: bool,
    reference: wind::Metrics,
    switches: usize,
    worst_error_nm: Option<f64>,
    objective_j: f64,
}

fn teaching(
    teacher: &Model, permit_wind: bool, gust: Gust, stop: &impl Fn() -> bool,
) -> Result<(Vec<Example>,wind::Metrics),String> {
    let mut vm = teacher.prepare()?;
    let cost = vm.requirements();
    let (inputs, outputs) = vm.shape();
    if !(2..=3).contains(&inputs) || (inputs == 3 && !permit_wind) || !(1..=2).contains(&outputs)
        || cost.period_ns.is_some_and(|n| n != 20_000_000)
        || cost.work.saturating_mul(1500) > 512_000_000
    {
        return Err("Select a 50 Hz torque teacher using angle, rate and optional permitted wind".into());
    }
    let mut rows = Vec::with_capacity(500);
    let design = Design::default();
    let mut reason = None;
    let metrics = wind::simulate(design,gust,|theta,omega,speed| {
        let d = design.force(speed)*design.model.length_m*theta.cos();
        let mut out = [0.;2];
        if stop() {
            reason = Some("Teaching run cancelled".to_string());
            return f64::NAN;
        }
        if let Err(e) = vm.infer(&[theta,omega,d][..inputs],&mut out[..outputs]) {
            reason = Some(e);
            return f64::NAN;
        }
        if !(-0.5..=0.5).contains(&out[0]) || (outputs == 2 && !matches!(out[1],0.0 | 1.0)) {
            reason = Some("Teacher requested an out-of-range torque or ambiguous gate".to_string());
            return f64::NAN;
        }
        let teacher_nm = (outputs == 1 || out[1] == 1.).then_some(out[0]);
        rows.push(Example { theta,omega,wind_nm:permit_wind.then_some(d),teacher_nm });
        teacher_nm.unwrap_or(0.)
    });
    if let Some(e) = reason { return Err(e); }
    Ok((rows,metrics?))
}

impl HingeSearch {
    fn run(self, source: Digest, stop: &impl Fn()->bool) -> Result<Report,String> {
        let mut grid = self.stiffness_nm_per_rad.len().saturating_mul(self.damping_nm_s_per_rad.len());
        if self.permit_wind { grid = grid.saturating_mul(2); }
        if !(1..=96).contains(&grid) || !(0.0..=100.).contains(&self.switching_penalty_j)
            || !(0.0..=0.5).contains(&self.tolerance_nm)
        {
            return Err("Choose 1–96 bounded gain pairs and a valid comparison tolerance".into());
        }
        let mut candidates = Vec::with_capacity(grid+2);
        let mut teacher_runs = vec![];
        let mut rows = vec![];
        if let Some(teacher) = &self.teacher {
            teacher.verify_import()?;
            let (training, m) = teaching(teacher,self.permit_wind,Gust::Reference,stop)?;
            rows = training;
            teacher_runs.push(m);
        }
        for wind in [false,true] {
            if wind && !self.permit_wind { continue; }
            for &k in &self.stiffness_nm_per_rad {
                for &c in &self.damping_nm_s_per_rad {
                    if stop() { return Err("Gain search cancelled".into()); }
                    candidates.push(Controller::new(k,c,wind)?);
                }
            }
            if !rows.is_empty() && let Some((candidate,_)) = distill(&rows,wind,self.tolerance_nm)? {
                candidates.push(candidate);
            }
        }
        let d = Design::default();
        let mut attempts = vec![];
        let mut best = None;
        let mut selected = None;
        for law in candidates {
            if stop() { return Err("Gain search cancelled".into()); }
            let r = law.rule();
            let (mut switches, mut sign) = (0,0);
            let reference = wind::simulate(d,Gust::Reference,|q,w,speed| {
                if stop() { return f64::NAN; }
                let t = law.torque(q,w,Some(d.force(speed)*d.model.length_m*q.cos())).unwrap_or(f64::NAN);
                let next = if t > 0. {1} else if t < 0. {-1} else {0};
                switches += usize::from(next != sign);
                sign = next;
                t
            })?;
            let mut worst = Some(0_f64);
            for sample in &rows {
                match (sample.teacher_nm, law.torque(sample.theta,sample.omega,sample.wind_nm)) {
                    (Some(a),Some(b)) => worst = worst.map(|e| e.max((a-b).abs())),
                    (None,None) => {}
                    _ => { worst = None; break; }
                }
            }
            let objective_j = reference.work_j + switches as f64 * self.switching_penalty_j;
            // The two withheld gusts are never used to choose among laws.
            let score = (objective_j,r.k_nm_per_rad+r.c_nm_s_per_rad,r.reads_wind_nm);
            if reference.feasible && worst.is_some_and(|v| v <= self.tolerance_nm)
                && best.is_none_or(|v| score < v)
            {
                best = Some(score);
                selected = Some(law.clone());
            }
            attempts.push(Attempt { k:r.k_nm_per_rad,c:r.c_nm_s_per_rad,wind:r.reads_wind_nm,
                reference,switches,worst_error_nm:if rows.is_empty() {None} else {worst},objective_j });
        }
        let mut passive = vec![];
        for gust in [Gust::Reference,Gust::Reversed,Gust::Shifted] {
            if stop() { return Err("Validation cancelled".into()); }
            passive.push(wind::simulate(d,gust,|_,_,_|0.)?);
            if gust != Gust::Reference && let Some(m) = &self.teacher {
                teacher_runs.push(teaching(m,self.permit_wind,gust,stop)?.1);
            }
        }
        let mut evidence = json!({"passive":passive,"teacher":teacher_runs,"training_examples":rows.len(),
            "teacher_digest":self.teacher.as_ref().map(|m|m.bytes().map(|b|digest(&b))).transpose()?,
            "tolerance_nm":self.tolerance_nm,"switching_penalty_j":self.switching_penalty_j,
            "attempts":attempts,"order":["Reference","Reversed","Shifted"]});
        let Some(law) = selected else {
            return Ok(Report {source,feasible:false,model:None,evidence,
                summary:"No compact rule met the reference constraints and teacher agreement.".into()});
        };
        let assessed = assess(&law,stop)?;
        let r = law.rule();
        evidence["evaluation"] = assessed.evidence;
        evidence["formula"] = json!(format!("clamp(-{} θ - {} ω{}, -0.5, 0.5) N·m",
            r.k_nm_per_rad,r.c_nm_s_per_rad,if r.reads_wind_nm {" - wind"}else{""}));
        let model = if assessed.feasible {
            let bytes = package::export_rule(r)?;
            let loaded = package::offline_rule(&bytes)?;
            if loaded.dependencies() != law.dependencies() {
                return Err("Changed dependencies in offline rule export".into());
            }
            Some(Model::legacy(bytes)?)
        } else { None };
        Ok(Report {source,feasible:assessed.feasible,summary:assessed.summary,model,evidence})
    }
}

// Inputs are signed lateral speed and integer nanoseconds since activation.
// m0 is the brace, m1 encodes start time plus one and m2 the cool-down end.
// Keep the last timestamp to reject clock rollback before committing state.
const CHAIR: &str = "
m4 = if(x1 >= m4 && x1 <= 9007199054740990 && x1 == floor(x1),x1,1/0);
m3 = m0;
m1 = if((m0 == 0 && abs(x0) >= 0.01 && x1 >= m2) || (m0 == 1 && abs(x0) <= 0.003),
        if(m1 == 0,x1+1,m1),0);
m0 = if(m1 > 0 && x1+1-m1 >= if(m3 > 0,100000000,20000000),1-m3,m3);
m2 = if(m3 == 1 && m0 == 0,x1+200000000,m2);
m1 = if(m3 == m0,m1,0);
m0";

fn chair(source:Digest,seed:u64,epochs:u32,stop:&impl Fn()->bool) -> Result<Report,String> {
    if !(1..=40).contains(&epochs) { return Err("Choose 1–40 epochs for the chair comparison".into()); }
    let law = Model::rule(CHAIR,2,1)?;
    let mut vm = Model::open(&law.bytes()?)?.prepare()?;
    let mut samples = Vec::with_capacity(48*100);
    let mut config = Config { seed,epochs,hidden:vec![12],loss:Loss::CrossEntropy,
        learning_rate:0.01,..Default::default() };
    let mut transitions = 0;
    let mut held = Vec::new();
    for episode in 0_u64..48 {
        if stop() { return Err("Chair comparison cancelled".into()); }
        let mut owner = Brace::default();
        let mut previous = false;
        let mut history = [0.;24];
        vm.reset();
        let split = match episode { 0..=31 => Split::Train, 32..=39 => Split::Validation, _ => Split::Test };
        config.splits.insert(episode,split);
        for i in 0_u64..100 {
            let t = i*20_000_000;
            let sign = if episode%2 == 0 {1.} else {-1.};
            let speed = sign * match (i+episode)%40 {
                0..=4 => 0.01 + (episode%5) as f64 * 0.002,
                5..=9 => 0.005,
                10..=15 => 0.003,
                16..=18 => 0.02,
                23 => 0.009999,
                24 => 0.010001,
                25..=26 => 0.015,
                27 => 0.003001,
                _ => 0.,
            };
            let mut out = [0.];
            vm.infer(&[speed,t as f64],&mut out)?;
            let armed = owner.update(t,speed)?;
            if out[0] != f64::from(u8::from(armed)) {
                return Err("Portable chair rule disagrees with the owner clock".into());
            }
            transitions += usize::from(previous != armed);
            previous = armed;
            history.rotate_right(1);
            history[0] = speed;
            let sample = train::Example {episode,input:history.to_vec(),
                target:if armed {vec![0.,1.]} else {vec![1.,0.]}};
            if split == Split::Test { held.push(samples.len()); }
            samples.push(sample);
        }
    }
    let fit = train::fit(&samples,&config,None,None,epochs,stop)?;
    if !fit.complete || stop() { return Err("Chair comparison interrupted".into()); }
    let mut predictor = fit.model.prepare()?;
    let mut disagreement = 0;
    let mut first = None;
    for &i in &held {
        let row = &samples[i];
        let mut scores = [0.;2];
        predictor.infer(&row.input,&mut scores)?;
        if (scores[1] > scores[0]) != (row.target[1] == 1.) {
            first.get_or_insert((row.episode,i%100));
            disagreement += 1;
        }
    }
    Ok(Report {source,feasible:true,model:Some(law),
        summary:format!("Chair rule matched all {} owner samples. The classifier disagreed on {disagreement} of {} held-out samples.",samples.len(),held.len()),
        evidence:json!({"rules":CHAIR,"inputs":["lateral_m_s","elapsed_ns"],"period_ns":20_000_000,
            "transitions":transitions,"independent_checked_samples":samples.len(),"external_resources":[],
            "comparison":{"model":digest(&fit.model.bytes()?),"history_frames":24,"best_epoch":fit.best_epoch,
                "held_out":held.len(),"disagreements":disagreement,"first":first}})})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_fitted_law_turns_inaction_into_a_zero_request() {
        let mut spec = HingeSearch::default();
        spec.teacher = Some(Model::rule("0,0",2,2).unwrap());
        spec.stiffness_nm_per_rad = vec![0.];
        spec.damping_nm_s_per_rad = vec![0.4];
        let r = Request::Hinge(spec).run(||false).unwrap();
        assert!(!r.feasible && r.model.is_none());
    }

    #[test]
    fn chair_replay_and_clock_guard_do_not_need_the_classifier() {
        let report = Request::Chair {seed:7,epochs:2}.run(||false).unwrap();
        let model = report.model.unwrap();
        let mut vm = Model::open(&model.bytes().unwrap()).unwrap().prepare().unwrap();
        let mut y = [0.];
        vm.infer(&[0.01,0.],&mut y).unwrap();
        vm.infer(&[-0.01,20_000_000.],&mut y).unwrap();
        assert_eq!(y,[1.]);
        assert!(vm.infer(&[0.,1.],&mut y).is_err());
        vm.infer(&[0.,40_000_000.],&mut y).unwrap();
        vm.infer(&[0.,140_000_000.],&mut y).unwrap();
        assert_eq!(y,[0.]);
    }
}
