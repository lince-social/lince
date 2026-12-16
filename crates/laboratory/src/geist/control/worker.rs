//! Model preparation, closed-loop evaluation, teacher capture and fitting
//! share the Laboratory worker registry and the experiment admission pool.
use super::{
    Deployment, Digest,
    model::{self, Model},
    profile,
    store::Snapshot,
    train::{self, Checkpoint, Config, Example, Report},
    trial::{self, Comparison, Problem},
};
use crate::geist::{
    digest, fingerprint,
    worker::admission::{self, Block, Usage},
};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use lince_worker::{
    Cancel, ContentDir, Input, Job, JobResult, Launcher, Outcome, Request, Requirement, SealedBlob,
};
use serde::{Deserialize, Serialize};
use std::io::{self, BufWriter, Read, Write};

pub mod campaign;
mod comparison;
pub use comparison::{Difference, Pair, PairReport};

pub const NAME: &str = "laboratory.geist.control/1";
pub const METHOD: lince_worker::Method = lince_worker::Method {
    name: NAME,
    run: evaluate,
};
const LIMIT: u64 = 160 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Import {
    Portable(String),
    Legacy(Vec<u8>),
    Onnx {
        bytes: Vec<u8>,
        examples: Vec<model::Example>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Data {
    Examples(Vec<Example>),
    Simulation(Box<Problem>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fit {
    pub data: Data,
    pub config: Config,
    pub initial: Option<Model>,
    pub resume: Option<Checkpoint>,
    pub epochs: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Task {
    Campaign(Box<campaign::Request>),
    AdmitCampaign(Box<campaign::Request>),
    Import(Import),
    Transfer(Box<super::project::transfer::Request>),
    OfflineRule(Box<crate::geist::learning::karma::offline::Request>),
    Verify(Model),
    Infer {
        model: Model,
        input: Vec<f64>,
        state: Vec<f64>,
    },
    Profile(Box<Deployment>, Snapshot),
    /// A typed graph was lowered by the installer. Verify its exact feature
    /// identity again against the simulation owner in the confined worker.
    Controller {
        deployment: Box<Deployment>,
        world: Box<super::trial::World>,
        objective: Option<super::trial::Objective>,
        binding_digest: String,
    },
    Compare(Problem, Model),
    ComparePair(Box<Pair>),
    Measure(Box<super::forecast::Capture>),
    Record {
        problem: Problem,
        teacher: Model,
        episodes: u32,
        seed: u64,
    },
    Transitions {
        problem: Problem,
        teacher: Model,
        episodes: u32,
        seed: u64,
    },
    Evaluate {
        model: Model,
        rows: Vec<Example>,
        config: Config,
    },
    Label {
        teacher: Model,
        rows: Vec<Example>,
        config: Config,
    },
    Fit(Box<Fit>),
    Ppo(Box<train::ppo::Request>),
    Settling(Box<train::settle::Request>),
    EvaluateSettling(Box<train::settle::Evaluation>),
    Latent(Box<train::latent::Request>),
    Forecast(Box<super::forecast::Request>),
    VerifyPlan(Box<super::forecast::Reference>),
    Preferences(Box<crate::geist::learning::feedback::Study>),
}

impl Task {
    /// Source types of the positional arguments accepted by this worker.
    pub fn owner_arguments(named: serde_json::Value) -> serde_json::Value {
        crate::geist_owner_arguments!(tuple Task {
            "Campaign" => Campaign(request:Box<campaign::Request>),
            "AdmitCampaign" => AdmitCampaign(request:Box<campaign::Request>),
            "Import" => Import(data:Import),
            "Transfer" => Transfer(request:Box<super::project::transfer::Request>),
            "OfflineRule" => OfflineRule(request:Box<crate::geist::learning::karma::offline::Request>),
            "Verify" => Verify(model:Model),
            "Profile" => Profile(deployment:Box<Deployment>,snapshot:Snapshot),
            "Compare" => Compare(problem:Problem,model:Model),
            "ComparePair" => ComparePair(pair:Box<Pair>),
            "Measure" => Measure(capture:Box<super::forecast::Capture>),
            "Fit" => Fit(data:Box<Fit>),
            "Ppo" => Ppo(request:Box<train::ppo::Request>),
            "Settling" => Settling(request:Box<train::settle::Request>),
            "EvaluateSettling" => EvaluateSettling(evaluation:Box<train::settle::Evaluation>),
            "Latent" => Latent(request:Box<train::latent::Request>),
            "Forecast" => Forecast(request:Box<super::forecast::Request>),
            "VerifyPlan" => VerifyPlan(reference:Box<super::forecast::Reference>),
            "Preferences" => Preferences(study:Box<crate::geist::learning::feedback::Study>),
        } in named)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ResultData {
    Campaign(Box<campaign::Report>),
    ExperimentCost(campaign::Reservation),
    Transfer(Box<super::project::transfer::Report>),
    OfflineRule(Box<crate::geist::learning::karma::offline::Report>),
    Policy {
        model: Model,
        description: String,
        /// A verified program can reserve its host lanes before preparing
        /// them. Older verification replies and imports have no admission data.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requirements: Option<model::Requirements>,
    },
    Inference { output: Vec<f64>, state: Vec<f64> },
    Comparison(Comparison),
    Pair(Box<PairReport>),
    Measurements(Box<super::forecast::Dataset>),
    Rows(Vec<Example>),
    Training(Box<Report>),
    Ppo(Box<train::ppo::Report>),
    Settling(Box<train::settle::Report>),
    SettlingAssessment(Box<train::settle::Assessment>),
    Latent(Box<train::latent::Report>),
    Forecast(Box<super::forecast::Report>),
    VerifiedPlan(Box<super::forecast::Verified>),
    Preferences(Box<crate::geist::learning::feedback::Report>),
    Profile(profile::Profile),
    Controller {
        package: Box<super::project::Package>,
        comparison: Option<Box<Comparison>>,
    },
    Assessment(train::Assessment),
}

impl Fit {
    pub fn cost(&self) -> Result<u64, String> {
        if self.epochs == 0 {
            return Err("Choose at least one epoch".into());
        }
        match &self.data {
            Data::Examples(rows) => self
                .config
                .fit_steps(rows, self.resume.as_ref(), self.epochs),
            Data::Simulation(p) => p.search_cost(&self.config, self.resume.as_ref(), self.epochs),
        }
    }
    fn run(self, stop: impl Fn() -> bool) -> Result<Report, String> {
        self.cost()?;
        let Self {
            config,
            initial,
            resume,
            epochs,
            data,
        } = self;
        let (initial, resume) = (initial.as_ref(), resume.as_ref());
        match data {
            Data::Examples(rows) => train::fit(&rows, &config, initial, resume, epochs, stop),
            Data::Simulation(p) => {
                let id = fingerprint(&(NAME, &p), LIMIT)?.0;
                let mut runner = trial::Runner::new(&p)?;
                train::search(
                    p.binding.senses.len(),
                    p.binding.outputs,
                    id,
                    &config,
                    initial,
                    resume,
                    epochs,
                    |m, seed, split| runner.score(m, seed, split, &stop),
                    &stop,
                )
            }
        }
    }
}

pub fn run(task: Task, stop: impl Fn() -> bool) -> Result<ResultData, String> {
    if stop() {
        return Err("Cancelled".into());
    }
    let verifying = matches!(&task, Task::Verify(_));
    let (model, description) = match task {
        Task::AdmitCampaign(r) => return Ok(ResultData::ExperimentCost(r.reserve()?)),
        Task::Campaign(r) => return Ok(ResultData::Campaign(Box::new(r.run(stop)?))),
        Task::Transfer(r) => return Ok(ResultData::Transfer(Box::new(r.run(stop)?))),
        Task::OfflineRule(r) => return Ok(ResultData::OfflineRule(Box::new(r.run(stop)?))),
        Task::Measure(request) => {
            return Ok(ResultData::Measurements(Box::new(request.run(stop)?)));
        }
        Task::Infer {
            model,
            input,
            state,
        } => {
            model.verify_import()?;
            let mut machine = model.prepare()?;
            if !state.is_empty() {
                machine.restore(&state)?;
            }
            let mut output = vec![0.; machine.shape().1];
            machine.infer(&input, &mut output)?;
            if stop() {
                return Err("Discarded a cancelled inference".into());
            }
            return Ok(ResultData::Inference {
                output,
                state: machine.state().to_vec(),
            });
        }
        Task::ComparePair(request) => return Ok(ResultData::Pair(Box::new(request.run(stop)?))),
        Task::Preferences(request) => {
            return Ok(ResultData::Preferences(Box::new(request.run(stop)?)));
        }
        Task::VerifyPlan(request) => {
            return Ok(ResultData::VerifiedPlan(Box::new(request.run(stop)?)));
        }
        Task::Forecast(request) => return Ok(ResultData::Forecast(Box::new(request.run(stop)?))),
        Task::Settling(request) => return Ok(ResultData::Settling(Box::new(request.run(stop)?))),
        Task::EvaluateSettling(request) => {
            return Ok(ResultData::SettlingAssessment(Box::new(request.run(stop)?)));
        }
        Task::Latent(request) => return Ok(ResultData::Latent(Box::new(request.run(stop)?))),
        Task::Ppo(request) => return Ok(ResultData::Ppo(Box::new(request.run(stop)?))),
        Task::Fit(f) => return Ok(ResultData::Training(Box::new(f.run(stop)?))),
        Task::Profile(d, s) => {
            return Ok(ResultData::Profile(profile::measure(&d, &s, 128, stop)?));
        }
        Task::Controller { deployment, world, objective, binding_digest } => {
            use super::project::{Package, Project};
            if binding_digest.len()!=71 || !binding_digest.starts_with("sha256:")
                || !binding_digest.as_bytes()[7..].iter().all(u8::is_ascii_hexdigit) {
                return Err("Invalid connection fingerprint".into());
            }
            if deployment.model.has_imports() { deployment.model.verify_import()?; }
            let mut project=Project::new(*world)?;
            if project.snapshot()?.schema != deployment.schema {
                return Err("Feature identity, port order or grants changed since mapping".into());
            }
            project.rebind(deployment.binding)?;
            project.install(deployment.model,format!("geist.binding.v2 {binding_digest}"))?;
            let preview=project.preview()?;
            let comparison=if let Some(goal)=objective {
                project.problem.goal=goal;
                Some(Box::new(trial::rollout(&project.problem,project.model()?,None,true,
                    |_,_,_| Ok(()),stop)?))
            } else {None};
            let package=Package::open(&Package::export(&project,&preview)?)?;
            return Ok(ResultData::Controller { package:Box::new(package),comparison });
        }
        Task::Compare(p, m) => {
            if m.has_imports() {
                m.verify_import()?;
            }
            return Ok(ResultData::Comparison(trial::rollout(
                &p,
                &m,
                None,
                true,
                |_, _, _| Ok(()),
                stop,
            )?));
        }
        Task::Record {
            problem,
            teacher,
            episodes,
            seed,
        } => {
            return Ok(ResultData::Rows(trial::teach(
                &problem, &teacher, episodes, seed, stop,
            )?));
        }
        Task::Transitions {
            problem,
            teacher,
            episodes,
            seed,
        } => {
            return Ok(ResultData::Rows(trial::transitions(
                &problem, &teacher, episodes, seed, stop,
            )?));
        }
        Task::Evaluate {
            model,
            rows,
            config,
        } => {
            return Ok(ResultData::Assessment(train::evaluate(
                &rows, &config, &model, stop,
            )?));
        }
        Task::Label {
            teacher,
            rows,
            config,
        } => {
            return Ok(ResultData::Rows(train::teacher_examples(
                &teacher,
                &rows,
                config.loss,
                &config.masks,
                stop,
            )?));
        }
        Task::Import(Import::Onnx { bytes, examples }) => {
            let info = Model::inspect_onnx(&bytes)?;
            let (inputs, outputs) = info.shape();
            let description = format!(
                "ONNX · opset {} · version {} · {:?} → {:?} · {:?}",
                info.opset, info.model_version, info.inputs, info.outputs, info.operators
            );
            let m = if examples.is_empty() {
                Model::onnx(bytes, inputs, outputs)?
            } else {
                Model::onnx_checked(bytes, inputs, outputs, examples)?
            };
            (m, description.chars().take(4096).collect())
        }
        Task::Import(Import::Legacy(bytes)) => (Model::legacy(bytes)?, "Geist study".to_owned()),
        Task::Import(Import::Portable(text)) => {
            let model = Model::open(text.as_bytes())?;
            model.verify_import()?;
            (model, "Portable policy".into())
        }
        Task::Verify(model) => {
            model.verify_import()?;
            (model, "Verified model".into())
        }
    };
    let prepared = model.prepare()?;
    let r = prepared.requirements();
    let (i, o) = prepared.shape();
    let description = match model.retained_inputs() {
        [] => description,
        columns if columns.len() <= 16 => format!(
            "{description}\nOutputs {columns:?} copy the matching current inputs (zero-based)"
        ),
        columns => format!(
            "{description}\n{} outputs copy matching current inputs. See retained_inputs in the package.",
            columns.len()
        ),
    };
    Ok(ResultData::Policy {
        model,
        requirements: verifying.then_some(r),
        description: format!(
            "{description}\n{i} inputs → {o} outputs · {} parameters · {} operations · {} scratch bytes · {} registers · period {:?} ns",
            r.parameters, r.work, r.scratch_bytes, r.registers, r.period_ns
        ),
    })
}

// Large datasets and checkpoints are emitted only once. Check both the
// uncompressed budget and cancellation at buffer boundaries, before a large
// JSON value can grow the allocation or produce an oversized staged file.
struct Bounded<W, F> {
    sink: W,
    remaining: u64,
    stop: F,
}
impl<W: Write, F: Fn() -> bool> Write for Bounded<W, F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if (self.stop)() {
            return Err(io::Error::other("Control job cancelled"));
        }
        if bytes.len() as u64 > self.remaining {
            return Err(io::Error::other("Control job exceeds its byte limit"));
        }
        let n = self.sink.write(bytes)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}
fn transfer(
    value: &impl Serialize,
    sink: impl Write,
    stop: impl Fn() -> bool,
) -> Result<(), String> {
    let mut out = BufWriter::with_capacity(
        64 << 10,
        Bounded {
            sink,
            remaining: LIMIT,
            stop,
        },
    );
    serde_json::to_writer(&mut out, value).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())
}

fn evaluate(bytes: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() as u64 > LIMIT {
        return Err("Oversized control worker input".into());
    }
    let source = digest(bytes);
    if parameters != source {
        return Err("Invalid control worker input".into());
    }
    let task = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let result = run(task, || false)?;
    let compressed = Bounded {
        sink: Vec::new(),
        remaining: 64 << 20,
        stop: || false,
    };
    let mut writer = ZlibEncoder::new(compressed, Compression::fast());
    transfer(&(NAME, source, result), &mut writer, || false)?;
    Ok(writer.finish().map_err(|e| e.to_string())?.sink)
}

pub struct Answer {
    pub result: ResultData,
    pub source: Digest,
    pub enforcement: String,
    pub usage: Usage,
}

/// Bridge an owner's local lifetime and release flag to the child
/// launcher's independent interrupt channel. Call from a background job.
pub fn supervised(task: Task, stop: &dyn Fn() -> bool) -> Result<Answer, String> {
    use std::{sync::mpsc, time::Duration};
    if stop() {
        return Err("Controller cancelled".into());
    }
    let cancel = Cancel::new().map_err(|e| e.to_string())?;
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(1);
        let token = &cancel;
        let child = std::thread::Builder::new()
            .name("geist-controller".into())
            .spawn_scoped(scope, move || {
                let _ = send.send(dispatch(&launcher, task, token));
            })
            .map_err(|e| e.to_string())?;
        let reply = loop {
            if stop() {
                cancel.cancel();
                break Err("Controller cancelled".into());
            }
            match receive.recv_timeout(Duration::from_millis(20)) {
                Ok(value) => break value,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("Controller worker stopped".into());
                }
            }
        };
        child.join().map_err(|_| "Controller supervisor stopped")?;
        if stop() {
            return Err("Retired controller reply".into());
        }
        reply
    })
}

pub fn dispatch(launcher: &Launcher, task: Task, cancel: &Cancel) -> Result<Answer, String> {
    let mut block = Block::acquire(launcher, cancel)?;
    dispatch_in(&mut block, task, cancel)
}

pub(super) fn dispatch_in(
    block: &mut Block<'_>,
    task: Task,
    cancel: &Cancel,
) -> Result<Answer, String> {
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    let limits = admission::LAB;
    let mut bytes = Vec::new();
    transfer(&task, &mut bytes, || cancel.is_cancelled())?;
    drop(task);
    let source = digest(&bytes);
    let blob = SealedBlob::from_bytes("control", &bytes).map_err(|e| e.to_string())?;
    drop(bytes);
    let request = Request {
        name: "geist-control".into(),
        job: Job::StoredMethod {
            name: NAME.into(),
            input: 0,
            parameters: source.to_vec(),
        },
        inputs: vec![Input::Sealed(blob)],
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut store = ContentDir::new(scratch.path()).map_err(|e| e.to_string())?;
    let (result, usage) = block.run(request, cancel, &mut store);
    if cancel.is_cancelled() {
        return Err("Training or import cancelled".into());
    }
    let enforcement = result
        .enforcement
        .as_ref()
        .map_or_else(|| "not started".into(), |e| e.trust().words());
    let answer = match result.outcome {
        Outcome::Completed(JobResult::Method { name, answer, .. }) if name == NAME => answer,
        Outcome::Completed(JobResult::Failed(reason)) => return Err(reason),
        other => return Err(other.words()),
    };
    let [file] = result.adopted.as_slice() else {
        return Err("Worker did not return one verified result".into());
    };
    if file.name != "answer" || file.len > 64 << 20 || answer.as_slice() != file.hash.as_bytes() {
        return Err("Invalid stored reply".into());
    }
    // Recheck the seal while reading and poll cancellation at bounded
    // decompression boundaries. The expansion and its decoded result stay
    // charged against the block until the receiver has accepted the reply.
    let source_file = std::fs::File::open(&file.kept).map_err(|e| e.to_string())?;
    let mut compressed = Vec::with_capacity(file.len as usize);
    let mut transfer = Bounded {
        sink: &mut compressed,
        remaining: file.len,
        stop: || cancel.is_cancelled(),
    };
    io::copy(&mut source_file.take(file.len + 1), &mut transfer).map_err(|e| e.to_string())?;
    if compressed.len() as u64 != file.len || digest(&compressed).as_slice() != answer.as_slice() {
        return Err("Worker reply changed after transfer".into());
    }
    let mut data = Vec::new();
    let mut transfer = Bounded {
        sink: &mut data,
        remaining: LIMIT,
        stop: || cancel.is_cancelled(),
    };
    io::copy(&mut ZlibDecoder::new(compressed.as_slice()), &mut transfer)
        .map_err(|e| e.to_string())?;
    drop(compressed);
    if cancel.is_cancelled() {
        return Err("Cancelled while receiving worker reply".into());
    }
    let (name, id, result): (&str, Digest, ResultData) =
        serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if name != NAME || id != source || cancel.is_cancelled() {
        return Err("Retired worker reply".into());
    }
    Ok(Answer {
        result,
        source,
        enforcement,
        usage,
    })
}
