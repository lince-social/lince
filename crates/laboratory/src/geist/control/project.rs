//! Serializable authoring state. A Project can contain private examples and
//! optimizer state. An exported controller contains its contract and a probe.
use super::{
    Binding, Decode, Deployment, Digest, Kind, Observation, Route, Schema, Sense,
    model::Model,
    store::{Preview, Snapshot},
    train::{Checkpoint, Config, Example, Report},
    trial::{Objective, Problem, World},
    worker::{Data, Fit},
};
use crate::geist::{encode, fingerprint, short};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{BufWriter, Read, Write};

mod prediction;
pub mod transfer;
use prediction::Teacher;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Method {
    Demonstrations,
    Reward,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub method: Method,
    pub checkpoint: Checkpoint,
    pub complete: bool,
    pub summary: String,
    pub best_epoch: u32,
    pub source: Digest,
    pub enforcement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub class_histogram: Vec<usize>,
}

impl Session {
    fn verify(
        &self,
        problem: &Problem,
        config: &Config,
        rows: &[Example],
        model: &Model,
    ) -> Result<(), String> {
        let simulator = if self.method == Method::Reward {
            problem.validate()?;
            Some(fingerprint(&(super::worker::NAME, problem), 160 << 20)?.0)
        } else {
            None
        };
        let status = self
            .checkpoint
            .verify_saved(config, rows, simulator, model)?;
        if status != (self.complete, self.best_epoch)
            || model.shape()? != (problem.binding.senses.len(), problem.binding.outputs)
            || (!self.class_histogram.is_empty()
                && self.class_histogram.len() != problem.binding.outputs)
        {
            return Err("Saved policy and training session disagree".into());
        }
        Ok(())
    }
}

/// A reference to the private owner receipt. These annotations stay with
/// the project and are excluded from the deployable Package and fit data.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExampleSource {
    pub row: usize,
    pub binding: String,
    pub revision: u64,
    pub ticket: String,
    pub sequence: u64,
    pub issued_at_ms: i64,
    pub receipt: String,
    /// Private, read-only conversion graph used to construct these columns.
    /// Exporting the numerical policy never includes owner readings or tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    pub disposition: String,
    pub corrected: bool,
    pub note: String,
    pub row_digest: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub problem: Problem,
    pub config: Config,
    pub rows: Vec<Example>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<ExampleSource>,
    pub model: Option<Model>,
    pub session: Option<Session>,
    pub notes: String,
    // Only the private project retains the teacher and its unfinished fit.
    // Keep this absent in ordinary projects for version-one compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    teacher: Option<Box<Teacher>>,
    /// The independent dynamics survive private forecast training and
    /// restart. Portable policies never contain this world or its inputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reference_world: Option<Box<World>>,
}

/// One sidecar-free distribution format. Observations are those explicitly
/// chosen as the example in preview. Use Model::bytes for weights alone.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    version: u8,
    pub deployment: Deployment,
    pub example: Preview,
    pub notes: String,
    digest: Digest,
}

fn integrity(d: &Deployment, p: &Preview, notes: &str) -> Result<Digest, String> {
    Ok(fingerprint(&(1, d, p, notes), 64 << 20)?.0)
}
impl Package {
    pub fn export(project: &Project, preview: &Preview) -> Result<Vec<u8>, String> {
        let deployment = project.deployment()?;
        if &Preview::run(&deployment, &project.snapshot()?)? != preview {
            return Err("Preview the current controller before export".into());
        }
        // Keep indices stable while exporting only readings selected by the
        // binding. For an availability-only signal the channel's public lower
        // bound witnesses presence without disclosing the actual observation.
        let mut example = preview.clone();
        example.values.fill(None);
        for sense in &deployment.binding.senses {
            match sense.source {
                Observation::Port(port) | Observation::Optional { port, .. } => {
                    example.values[port] = preview.values[port];
                }
                Observation::Available(port) if preview.values[port].is_some() => {
                    example.values[port].get_or_insert(deployment.schema.inputs[port].min);
                }
                Observation::Available(_) | Observation::Constant(_) | Observation::Seconds => {}
            }
        }
        let notes = project.notes.clone();
        let digest = integrity(&deployment, &example, &notes)?;
        let bytes = encode(&Self {
            version: 1,
            deployment,
            example,
            notes,
            digest,
        })?;
        if bytes.len() > 64 << 20 {
            return Err("Package exceeds 64 MiB".into());
        }
        Ok(bytes)
    }
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 64 << 20 {
            return Err("Package exceeds 64 MiB".into());
        }
        let p: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let snap = Snapshot {
            schema: p.deployment.schema.clone(),
            values: p.example.values.clone(),
        };
        if p.version != 1
            || p.notes.len() > 16384
            || p.digest != integrity(&p.deployment, &p.example, &p.notes)?
            || Preview::run(&p.deployment, &snap)? != p.example
        {
            return Err("Incompatible contract, digest or example".into());
        }
        Ok(p)
    }
}

fn channel_index(list: &[super::Channel], name: &str) -> Result<usize, String> {
    let i = name
        .parse::<usize>()
        .ok()
        .filter(|&v| v < list.len())
        .or_else(|| list.iter().position(|v| v.name == name));
    i.ok_or_else(|| format!("No channel named {name}"))
}

pub fn mapping(
    schema: &Schema,
    inputs: &str,
    outputs: &str,
    period: u64,
    hold: u64,
    strict: bool,
    gate: bool,
) -> Result<Binding, String> {
    let mut senses = Vec::new();
    for item in inputs.split(',').map(str::trim) {
        if senses.len() >= 4096 {
            return Err("Choose at most 4096 observations".into());
        }
        let source = if item == "time" {
            Observation::Seconds
        } else if let Some(s) = item.strip_prefix('=') {
            Observation::Constant(s.parse().map_err(|_| "Invalid constant")?)
        } else if let Some(s) = item.strip_prefix('?') {
            Observation::Available(channel_index(&schema.inputs, s)?)
        } else {
            Observation::Port(channel_index(&schema.inputs, item)?)
        };
        senses.push(Sense {
            source,
            ..Sense::port(0)
        });
    }
    let mut actions = Vec::new();
    let mut count = 0;
    for (output, item) in outputs.split(',').map(str::trim).enumerate() {
        if output >= 4096 {
            return Err("Choose at most 4096 model outputs".into());
        }
        // A skipped output still occupies a slot. Never silently move a later
        // action onto a different model channel.
        count += 1;
        if item.is_empty() || item == "-" {
            continue;
        }
        let port = channel_index(&schema.outputs, item)?;
        let c = &schema.outputs[port];
        let mut r = Route::direct(output, port, c);
        if !strict {
            r.decode = match c.kind {
                Kind::Real => Decode::Clamp,
                Kind::Integer => Decode::Round,
                Kind::Boolean => Decode::Threshold(0.5),
            };
        }
        actions.push(r);
    }
    let b = Binding {
        senses,
        outputs: count + usize::from(gate),
        actions,
        gate: gate.then_some(count),
        period_ns: period,
        hold_ns: hold,
    };
    b.validate(schema)?;
    Ok(b)
}

impl Project {
    pub fn new(world: World) -> Result<Self, String> {
        let snapshot = world.snapshot()?;
        let s = &snapshot.schema;
        let default = match s.inputs.len() {
            0 => "=1",
            1 => "0",
            _ => "0,1",
        };
        let period = if let World::Prediction { transition, .. } = &world {
            transition.period_ns()?.unwrap_or(20_000_000)
        } else {
            20_000_000
        };
        let binding = mapping(
            s,
            default,
            if s.outputs.is_empty() { "-" } else { "0" },
            period,
            period,
            false,
            false,
        )?;
        let mut goal = Objective::default();
        match &world {
            World::Hinge { target_rad, .. } => goal.target = *target_rad,
            World::Hover { target_m, .. } => goal.target = *target_m,
            _ => {
                if let Some(c) = s.inputs.first() {
                    goal.target = 0_f64.clamp(c.min, c.max);
                }
            }
        }
        Ok(Self {
            problem: Problem {
                world,
                binding,
                goal,
            },
            config: Config::default(),
            rows: Vec::new(),
            sources: Vec::new(),
            model: None,
            session: None,
            notes: String::new(),
            teacher: None,
            reference_world: None,
        })
    }
    pub fn binding(&self) -> &Binding {
        &self.problem.binding
    }
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        self.problem.world.snapshot()
    }
    pub fn model(&self) -> Result<&Model, String> {
        self.model
            .as_ref()
            .ok_or_else(|| "Compile, train or import a model first".into())
    }
    pub fn deployment(&self) -> Result<Deployment, String> {
        let d = Deployment {
            schema: self.snapshot()?.schema,
            binding: self.binding().clone(),
            model: self.model()?.clone(),
        };
        d.validate()?;
        Ok(d)
    }
    pub fn preview(&self) -> Result<Preview, String> {
        Preview::run(&self.deployment()?, &self.snapshot()?)
    }
    pub fn install(&mut self, model: Model, description: String) -> Result<(), String> {
        model.prepare()?;
        self.model = Some(model);
        self.notes = description.chars().take(4000).collect();
        self.session = None;
        Ok(())
    }
    pub fn rebind(&mut self, binding: Binding) -> Result<(), String> {
        binding.validate(&self.snapshot()?.schema)?;
        if binding != self.problem.binding {
            if self.teacher.is_some() {
                return Err(
                    "Use or discard the predictor before changing its state and action order"
                        .into(),
                );
            }
            self.problem.binding = binding;
            self.session = None;
            self.rows.clear();
            self.config.splits.clear();
            self.config.masks.clear();
        }
        Ok(())
    }
    fn validate_rows(binding: &Binding, rows: &[Example]) -> Result<(), String> {
        if rows.len() > 1_000_000
            || rows.iter().any(|r| {
                r.input.len() != binding.senses.len()
                    || (!r.target.is_empty() && r.target.len() != binding.outputs)
                    || !r.input.iter().chain(&r.target).all(|v| v.is_finite())
            })
        {
            return Err("Example shape or values do not match the current model mapping".into());
        }
        fingerprint(&rows, 64 << 20)?;
        Ok(())
    }
    pub fn row_digest(&self, index: usize) -> Result<Digest, String> {
        let row = self.rows.get(index).ok_or("No such training row")?;
        Ok(fingerprint(row, 1 << 20)?.0)
    }
    pub fn set_rows(&mut self, rows: Vec<Example>) -> Result<(), String> {
        if self.teacher.is_some() {
            self.validate_transitions(&rows)?;
        } else {
            Self::validate_rows(self.binding(), &rows)?;
        }
        self.rows = rows;
        self.sources.clear();
        self.session = None;
        self.config.masks.clear();
        self.config.splits.clear();
        Ok(())
    }
    pub fn assign(&mut self, config: Config) -> Result<(), String> {
        config.validate()?;
        if self.config != config {
            self.session = None;
            self.config = config;
        }
        Ok(())
    }
    pub fn warm_start(&mut self) -> Result<(), String> {
        let m = self.model()?;
        if m.shape()? != (self.binding().senses.len(), self.binding().outputs) {
            return Err(
                "Match the current model to the selected inputs and outputs before fine-tuning"
                    .into(),
            );
        }
        let widths = m
            .dense_parts()
            .ok_or("Fine-tuning needs a dense model. Label examples with this teacher first.")?
            .0;
        self.config.hidden = widths[1..widths.len() - 1].to_vec();
        self.session = None;
        Ok(())
    }
    pub fn fit(
        &self,
        method: Method,
        epochs: u32,
        resume: bool,
        warm: bool,
    ) -> Result<Fit, String> {
        let data = match method {
            Method::Demonstrations => Data::Examples(self.rows.clone()),
            Method::Reward => Data::Simulation(Box::new(self.problem.clone())),
        };
        let resume = if resume {
            let session = self.session.as_ref().ok_or("Start training first")?;
            if session.method != method || session.complete {
                return Err("No matching unfinished session".into());
            }
            Some(session.checkpoint.clone())
        } else {
            None
        };
        let initial = if warm && resume.is_none() {
            Some(self.model()?.clone())
        } else {
            None
        };
        let fit = Fit {
            data,
            initial,
            resume,
            config: self.config.clone(),
            epochs,
        };
        fit.cost()?;
        Ok(fit)
    }
    pub fn accept(
        &mut self,
        method: Method,
        report: Report,
        source: Digest,
        enforcement: String,
    ) -> Result<(), String> {
        if report.model.shape()? != (self.binding().senses.len(), self.binding().outputs) {
            return Err("Trainer returned another shape".into());
        }
        let [train, validation, test, stress] = report.split_counts;
        let unit = if method == Method::Reward {
            "rollouts"
        } else {
            "rows"
        };
        let probe = if report.synthetic_stress {
            "perturbed"
        } else {
            "stress"
        };
        let mut summary = format!(
            "{} · {train} training, {validation} validation, {test} test and {stress} {probe} {unit}",
            report.summary
        );
        if report.has_validation {
            summary.push_str(&format!(" · training {:.6}", report.training));
        }
        if !report.class_histogram.is_empty() {
            if report.class_histogram.len() <= 12 {
                summary.push_str(&format!(" · class counts {:?}", report.class_histogram));
            } else {
                let seen = report.class_histogram.iter().filter(|&&n| n > 0).count();
                summary.push_str(&format!(
                    " · {seen} of {} classes demonstrated",
                    report.class_histogram.len()
                ));
            }
        }
        self.notes = format!(
            "{method:?} · request {} · {summary} · {enforcement}",
            short(source)
        );
        self.model = Some(report.model);
        self.session = Some(Session {
            method,
            checkpoint: report.checkpoint,
            complete: report.complete,
            summary,
            best_epoch: report.best_epoch,
            source,
            enforcement,
            class_histogram: report.class_histogram,
        });
        Ok(())
    }
    pub fn episodes(&self) -> usize {
        self.rows
            .iter()
            .map(|e| e.episode)
            .collect::<BTreeSet<_>>()
            .len()
    }
    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.validate_session()?;
        self.encode_session()
    }
    fn encode_session(&self) -> Result<Vec<u8>, String> {
        let (id, _) = fingerprint(self, (160 << 20) - 256)?;
        let mut writer = ZlibEncoder::new(Vec::new(), Compression::fast());
        {
            let mut buffer = BufWriter::with_capacity(64 << 10, &mut writer);
            serde_json::to_writer(&mut buffer, &(1u8, id, self)).map_err(|e| e.to_string())?;
            buffer.flush().map_err(|e| e.to_string())?;
        }
        let bytes = writer.finish().map_err(|e| e.to_string())?;
        // Leave room for the branch evidence stored alongside the payload.
        if bytes.len() > (64 << 20) - 512 {
            return Err("Private session exceeds 64 MiB compressed".into());
        }
        Ok(bytes)
    }
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let mut out = Vec::new();
        ZlibDecoder::new(bytes)
            .take((160 << 20) + 1)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?;
        if out.len() > 160 << 20 {
            return Err("Oversized training session".into());
        }
        let (version, id, project): (u8, Digest, Self) =
            serde_json::from_slice(&out).map_err(|e| e.to_string())?;
        if version != 1 || fingerprint(&project, 160 << 20)?.0 != id {
            return Err("Invalid session digest or version".into());
        }
        project.validate_session()?;
        Ok(project)
    }
    pub(super) fn validate_session(&self) -> Result<(), String> {
        let mut last = None;
        for origin in &self.sources {
            if origin.note.len() > 4096
                || origin.receipt.len() != 64
                || origin.encoder.as_ref().is_some_and(|s|s.len()!=64 ||
                    !s.bytes().all(|c|c.is_ascii_hexdigit()))
                || last.is_some_and(|row| row >= origin.row)
                || origin.row_digest != self.row_digest(origin.row)?
            {
                return Err("Training row changed after recording its source".into());
            }
            last = Some(origin.row);
        }
        self.binding().validate(&self.snapshot()?.schema)?;
        if self.teacher.is_none() {
            Self::validate_rows(self.binding(), &self.rows)?;
        }
        self.config.validate()?;
        self.validate_prediction()?;
        if let Some(m) = &self.model {
            m.prepare()?;
        }
        if let Some(session) = &self.session {
            session.verify(&self.problem, &self.config, &self.rows, self.model()?)?;
        }
        Ok(())
    }
}
