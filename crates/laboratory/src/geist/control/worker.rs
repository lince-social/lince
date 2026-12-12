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
use crate::geist::{digest, fingerprint};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use lince_worker::{
    Budget, Cancel, ContentDir, Input, Job, JobResult, Launcher, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
use serde::{Deserialize, Serialize};
use std::io::{self, BufWriter, Read, Write};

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
    Import(Import),
    Verify(Model),
    Infer {
        model: Model,
        input: Vec<f64>,
        state: Vec<f64>,
    },
    Profile(Box<Deployment>, Snapshot),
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
    Latent(Box<train::latent::Request>),
    Forecast(Box<super::forecast::Request>),
    VerifyPlan(Box<super::forecast::Reference>),
    Preferences(Box<crate::geist::learning::feedback::Study>),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ResultData {
    Policy { model: Model, description: String },
    Inference { output: Vec<f64>, state: Vec<f64> },
    Comparison(Comparison),
    Pair(Box<PairReport>),
    Measurements(Box<super::forecast::Dataset>),
    Rows(Vec<Example>),
    Training(Box<Report>),
    Ppo(Box<train::ppo::Report>),
    Latent(Box<train::latent::Report>),
    Forecast(Box<super::forecast::Report>),
    VerifiedPlan(Box<super::forecast::Verified>),
    Preferences(Box<crate::geist::learning::feedback::Report>),
    Profile(profile::Profile),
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
    let (model, description) = match task {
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
        Task::Latent(request) => return Ok(ResultData::Latent(Box::new(request.run(stop)?))),
        Task::Ppo(request) => return Ok(ResultData::Ppo(Box::new(request.run(stop)?))),
        Task::Fit(f) => return Ok(ResultData::Training(Box::new(f.run(stop)?))),
        Task::Profile(d, s) => {
            return Ok(ResultData::Profile(profile::measure(&d, &s, 128, stop)?));
        }
        Task::Compare(p, m) => {
            p.charge(2)?;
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
    Ok(ResultData::Policy {
        model,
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
}

pub fn dispatch(launcher: &Launcher, task: Task, cancel: &Cancel) -> Result<Answer, String> {
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    let limits = Limits::LABORATORY;
    let lease = crate::geist::worker::POOL
        .get_or_init(|| Budget::new(limits.memory, limits.cores))
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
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
    let result = launcher.run(request, lease, cancel, &mut store);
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
    let mut data = Vec::new();
    ZlibDecoder::new(std::fs::File::open(&file.kept).map_err(|e| e.to_string())?)
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > LIMIT {
        return Err("Model report too large".into());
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
    })
}
