//! Headless and interactive training use the same private, durable job queue.
//! Each principal gets a host-selected directory. A job file contains no
//! endpoint, permission, credential or executable command. The caller must
//! resolve the current grants again before dispatch, export and adoption.
//!
//! Drive `Start` and subsequent `Step` requests on a background thread. Each
//! request commits one bounded epoch. Inspect and cancellation requests may
//! come from another thread or process. A job reopened after a crash retains
//! its last committed epoch and its monotonically increasing event cursor.

use super::{
    Binding, Digest, forecast,
    project::{Package, Project},
    service::Endpoint,
    store::Snapshot,
    train::{Config, Example, ppo},
    trial::World,
    worker::{self, ResultData, Task},
};
use crate::geist::{fingerprint, worker::admission::Block};
use lince_worker::{Cancel, Launcher};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

mod disk;
mod execution;
mod methods;
use disk::Job;
pub use methods::Method;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lifetime {
    /// The attaching view sends Close when it detaches.
    View,
    /// The responsible host continues scheduling without a view.
    Persistent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Draft,
    Queued,
    Running,
    Paused,
    Cancelled,
    Completed,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    DescribeProvider,
    Create {
        project: Box<Project>,
        method: Method,
        lifetime: Lifetime,
    },
    CreateSettling {
        seed: u64,
        epochs: u32,
        lifetime: Lifetime,
    },
    CreateForecast {
        data: Box<forecast::Dataset>,
        config: Box<Config>,
        method: Method,
        lifetime: Lifetime,
    },
    CreateForecastLog {
        journal: Box<forecast::journal::Journal>,
        config: Box<Config>,
        method: Method,
        lifetime: Lifetime,
    },
    CaptureForecast {
        capture: Box<forecast::Capture>,
        config: Box<Config>,
        method: Method,
        lifetime: Lifetime,
    },
    Forecast {
        id: String,
        horizon: usize,
        event: Option<forecast::Event>,
        plan: Option<Box<forecast::Plan>>,
    },
    TrainInForecast {
        id: String,
        project: Box<Project>,
        method: Method,
        lifetime: Lifetime,
        /// Explicit constant forcing for private rollouts.
        #[serde(default)]
        events: Vec<f64>,
    },
    Estimate {
        id: String,
    },
    Enqueue {
        id: String,
    },
    Start {
        id: String,
    },
    Step {
        id: String,
    },
    Pause {
        id: String,
    },
    Resume {
        id: String,
    },
    Cancel {
        id: String,
    },
    Close {
        id: String,
    },
    Fork {
        id: String,
        /// With no override, an unfinished local fit forks the optimizer at
        /// its last checkpoint. Changed settings or external providers begin
        /// a fresh draft and never inherit another job's continuation token.
        #[serde(default)]
        config: Option<Config>,
    },
    Inspect {
        id: String,
        #[serde(default)]
        after: u64,
    },
    List,
    Evaluate {
        id: String,
    },
    Compare {
        id: String,
        other: String,
    },
    Export {
        id: String,
    },
    Offer {
        id: String,
    },
    Delete {
        id: String,
    },
}

/// A starter project in the original, explicitly selected feature coordinates.
/// Replace the binding before setting rows for nontrivial preprocessing.
pub fn starter(
    snapshot: Snapshot,
    period_ns: u64,
    mut rows: Vec<Example>,
) -> Result<Project, String> {
    snapshot.validate()?;
    let mut binding = Binding::direct(&snapshot.schema, period_ns);
    if binding.senses.is_empty() {
        // The event itself can be the observation for a payloadless command.
        binding.senses.push(super::Sense {
            source: super::Observation::Constant(1.),
            ..super::Sense::port(0)
        });
        for row in &mut rows {
            if !row.input.is_empty() {
                return Err("Declare channels for nonempty observations".into());
            }
            row.input.push(1.);
        }
    }
    if binding.outputs == 0 {
        // A read-only owner may teach a classifier, embedding or proposal.
        // A downstream decoder needs a separately approved action mapping.
        binding.outputs = rows
            .iter()
            .find(|row| !row.target.is_empty())
            .map_or(1, |r| r.target.len());
    }
    let mut project = Project::new(World::Selection(snapshot))?;
    project.rebind(binding)?;
    project.set_rows(rows)?;
    Ok(project)
}

#[derive(Clone, Debug)]
pub struct Queue {
    root: PathBuf,
}

impl Queue {
    pub fn open(root: &Path) -> Result<Self, String> {
        disk::private_dir(root)?;
        Ok(Self {
            root: root.to_owned(),
        })
    }

    /// Returns an inert candidate. The owner must revalidate the matching
    /// binding and grant before adopting or publishing it.
    pub fn project(&self, id: &str) -> Result<Project, String> {
        Ok(self.job(id)?.read()?.project)
    }

    /// Reconstruct from sealed observation metadata. The placeholder
    /// constants in the predictor preview are never live inputs.
    pub fn forecast_interface(&self,id:&str)->Result<Option<forecast::Interface>,String>{
        let job=self.job(id)?;
        let head=job.head()?;
        let Some(recording)=job.data(&head)? else {return Ok(None)};
        if head.status!=Status::Completed {
            return Err("Finish the predictor before reusing it in a behavior".into());
        }
        recording.dataset()?.interface().map(Some)
    }

    /// Resolving a job from the model library or transfer editor follows
    /// the same objective gate as Offer. Evaluate and return one immutable
    /// checkpoint, even if another window advances the job meanwhile.
    pub fn candidate(&self,id:&str,launcher:&Launcher,cancel:&Cancel)->Result<Project,String> {
        let mut slot=Block::acquire(launcher,cancel)?;
        self.admit_offer(id,&mut slot,cancel)
    }

    fn admit_offer(&self,id:&str,slot:&mut Block<'_>,cancel:&Cancel)->Result<Project,String> {
        let job=self.job(id)?;
        let run=job.read()?;
        if matches!(run.method, Method::Settling) {
            let assessment=run.assess(slot,cancel,run.head.status==Status::Completed)?;
            if assessment["complete"]!=true {
                return Err("The frozen settling controller failed acceptance or reload. Inspect Evaluate before promotion".into());
            }
        }
        let mut project=run.project;
        if let Some(recording) = job.data(&run.head)? {
            let data = recording.dataset()?;
            if !data.invariant_inputs.is_empty() {
                if run.head.status != Status::Completed || data.schema != project.snapshot()?.schema {
                    return Err("Finish the forecast on its original owner generation".into());
                }
                // This is an inert candidate. Keep the sealed optimizer
                // paired with the original weights in the private job.
                let raw = project.model.take().ok_or("Missing forecast model")?;
                project.model = Some(data.transition_model(raw)?);
                project.session = None;
            }
        }
        if matches!(project.problem.world,World::Prediction{..}) {
            if run.head.status!=Status::Completed {
                return Err("Complete the forecast-trained policy before independent replay".into());
            }
            project.restore_reference().map_err(|why|
                format!("A learned rollout cannot authorize its own deployment. {why}"))?;
            let answer=worker::dispatch_in(slot,Task::Compare(project.problem.clone(),project.model()?.clone()),cancel)?;
            let ResultData::Comparison(owner)=answer.result else {return Err("Missing independent replay".into())};
            if owner.predicted || owner.violations!=0 {
                return Err("The independent owner rejected the forecast-trained policy".into());
            }
            if cancel.is_cancelled(){return Err("Offer cancelled".into());}
            project.notes=format!("Trained in a learned world. Independent simulation score {:.6}, ordinary {:.6}. {}",
                owner.score,owner.ordinary,project.notes).chars().take(4000).collect();
            return Ok(project);
        }
        if project.problem.goal.measure.is_some() {
            let trial=Task::Compare(project.problem.clone(),project.model()?.clone());
            let answer=worker::dispatch_in(slot,trial,cancel)?;
            let ResultData::Comparison(result)=answer.result else {
                return Err("Missing objective assessment".into());
            };
            if result.violations>0 {
                return Err(format!("Deployment withheld due to {} failed objective checks",result.violations));
            }
        }
        if cancel.is_cancelled(){return Err("Offer cancelled".into());}
        Ok(project)
    }

    pub fn execute(
        &self,
        op: Operation,
        launcher: &Launcher,
        cancel: &Cancel,
        endpoint: Option<&Endpoint>,
    ) -> Result<Value, String> {
        use Operation::*;
        // Stopping and inspection do not compete with training for
        // capacity. Every other operation reserves once, before reopening
        // an entire trajectory, contacting a provider, or claiming an epoch.
        match &op {
            List => return self.list(),
            Inspect { id, after } => return self.job(id)?.events(*after),
            Enqueue { id } | Pause { id } | Cancel { id } | Close { id } => {
                return self.job(id)?.change(&op);
            }
            Delete { id } => return self.job(id)?.delete(),
            _ => {}
        }
        let slot = &mut Block::acquire(launcher, cancel)?;
        // Binary leaves first pass the isolated runtime and golden probes.
        // Subsequent epochs reopen the immutable, content-addressed source.
        let mut imports = match &op {
            Create { project, .. } | TrainInForecast { project, .. } => project.imported_models(),
            _ => vec![],
        };
        if let Create {
            method: Method::Latent { encoder },
            ..
        }
        | CreateForecast {
            method: Method::Latent { encoder },
            ..
        }
        | CreateForecastLog {
            method: Method::Latent { encoder },
            ..
        }
        | CaptureForecast {
            method: Method::Latent { encoder },
            ..
        } = &op
        {
            imports.push(encoder);
        }
        for model in imports {
            if model.has_imports() {
                worker::dispatch_in(slot, Task::Verify(model.clone()), cancel)?;
            }
        }
        match op {
            DescribeProvider => {
                let provider = endpoint
                    .ok_or("Select an approved external provider")?
                    .describe(|| cancel.is_cancelled())?;
                serde_json::to_value(provider).map_err(|e| e.to_string())
            }
            Create {
                project,
                method,
                lifetime,
            } => self.create(*project, method, lifetime, None, None),
            CreateSettling { seed, epochs, lifetime } => self.create(
                super::train::settle::project(seed, epochs)?,
                Method::Settling,
                lifetime,
                None,
                None,
            ),
            CreateForecast {
                data,
                config,
                method,
                lifetime,
            } => {
                let project = data.project(*config)?;
                let data = forecast::journal::Recording::Original(*data);
                self.create(project, method, lifetime, None, Some(&data))
            }
            CreateForecastLog { journal, config, method, lifetime } => {
                let project = journal.compile()?.project(*config)?;
                let data = forecast::journal::Recording::Journal(*journal);
                self.create(project, method, lifetime, None, Some(&data))
            }
            CaptureForecast { capture, config, method, lifetime } => {
                let answer = worker::dispatch_in(slot, Task::Measure(capture), cancel)?;
                let ResultData::Measurements(measured) = answer.result else {
                    return Err("Expected an owner measurement".into());
                };
                let journal = forecast::journal::Journal::from_capture(*measured)?;
                let project = journal.compile()?.project(*config)?;
                let data = forecast::journal::Recording::Journal(journal);
                self.create(project, method, lifetime, None, Some(&data))
            }
            Forecast {
                id,
                horizon,
                event,
                plan,
            } => {
                let job = self.job(&id)?;
                let run = job.read()?;
                if run.head.status != Status::Completed {
                    return Err(
                        "Choose a finished predictor before opening its withheld episodes".into(),
                    );
                }
                let data = job
                    .data(&run.head)?
                    .ok_or("This job has no measured transitions")?
                    .dataset()?;
                let request = forecast::Request {
                    data,
                    model: run.project.model()?.clone(),
                    config: run.project.config,
                    horizon,
                    event,
                    plan: plan.map(|p| *p),
                };
                let answer = worker::dispatch_in(slot, Task::Forecast(Box::new(request)), cancel)?;
                let ResultData::Forecast(report) = answer.result else {
                    return Err("Expected horizon report".into());
                };
                serde_json::to_value(report).map_err(|e| e.to_string())
            }
            TrainInForecast {
                id,
                mut project,
                method,
                lifetime,
                events,
            } => {
                let job = self.job(&id)?;
                let run = job.read()?;
                let data = job.data(&run.head)?.ok_or("Choose a measured predictor")?.dataset()?;
                let start = project.snapshot()?;
                if run.head.status != Status::Completed
                    || data.schema != start.schema
                    || !matches!(method, Method::Ppo(_) | Method::Reward)
                {
                    return Err(
                        "Use a completed predictor with the same owner generation and channels"
                            .into(),
                    );
                }
                let transition = data.scenario(
                    run.project.model()?.clone(),
                    &run.project.config.splits,
                    &events,
                    project.binding().period_ns,
                )?;
                project.enter_prediction(World::Prediction {
                    start,
                    ordinary: data.ordinary,
                    transition,
                });
                super::trial::Simulation::new(&project.problem, None)?.advance()?;
                project.session = None;
                self.create(
                    *project,
                    method,
                    lifetime,
                    Some((id, run.head.cursor)),
                    None,
                )
            }
            Estimate { id } => self.job(&id)?.read()?.estimate(),
            Start { ref id } | Resume { ref id } | Step { ref id } => {
                self.job(id)?.advance(&op, slot, cancel, endpoint)
            }
            Fork { id, config } => {
                let job = self.job(&id)?;
                let mut run = job.read()?;
                if config.is_none()
                    && run.head.epoch > 0
                    && run.head.epoch < run.head.epochs
                    && !matches!(run.method, Method::Provider(_) | Method::External)
                {
                    return self.branch(&job, run.head);
                }
                let data = job.data(&run.head)?;
                let origin = Some((id, run.head.cursor));
                if let Some(config) = config {
                    run.project.assign(config)?;
                }
                run.project.session = None;
                self.create(
                    run.project,
                    run.method,
                    run.head.lifetime,
                    origin,
                    data.as_ref(),
                )
            }
            Evaluate { id } => {
                let run = self.job(&id)?.read()?;
                run.assess(slot, cancel, run.head.status == Status::Completed)
            }
            Compare { id, other } => {
                let a = self.job(&id)?.read()?;
                let b = self.job(&other)?.read()?;
                if a.evaluation_key()? != b.evaluation_key()? {
                    return Err(
                        "Compare candidates on the same task, episodes, labels, split and decoder"
                            .into(),
                    );
                }
                let include_exam =
                    a.head.status == Status::Completed && b.head.status == Status::Completed;
                let first = a.assess(slot, cancel, include_exam)?;
                let second = b.assess(slot, cancel, include_exam)?;
                if matches!(a.method, Method::Settling) {
                    // Assess uses the same fixed starts, step sizes and external
                    // disturbances in the same order for every optimizer seed.
                    return Ok(json!({
                        "left":first, "right":second, "paired_by":"scenario",
                    }));
                }
                let task = Task::ComparePair(Box::new(a.pair(&b, include_exam)?));
                let answer = worker::dispatch_in(slot, task, cancel)?;
                let ResultData::Pair(difference) = answer.result else {
                    return Err("Missing paired trial".into());
                };
                let at = difference.first_action.as_ref().and_then(|d| d.at_ns);
                Ok(
                    json!({"left": first, "right": second, "first_observed_difference_ns": at, "difference":difference}),
                )
            }
            Export { id } => {
                let project = self.admit_offer(&id,slot,cancel)?;
                let package = Package::export(&project, &project.preview()?)?;
                serde_json::from_slice(&package).map_err(|e| e.to_string())
            }
            Offer { id } => {
                let project = self.admit_offer(&id,slot,cancel)?;
                let d = project.deployment()?;
                Ok(json!({"digest": d.digest()?, "example": project.preview()?, "deployment": d}))
            }
            List
            | Inspect { .. }
            | Enqueue { .. }
            | Pause { .. }
            | Cancel { .. }
            | Close { .. }
            | Delete { .. } => unreachable!("metadata operations were handled before admission"),
        }
    }
}

impl Job {
    fn change(&self, op: &Operation) -> Result<Value, String> {
        use Status::*;
        let _lock = self.lock()?;
        let mut head = self.head()?;
        let (status, message) = match (op, head.status) {
            (Operation::Close { .. }, _) if head.lifetime == Lifetime::Persistent => {
                return head.summary();
            }
            (Operation::Enqueue { .. }, Draft) => (Queued, "Queued"),
            (Operation::Close { .. } | Operation::Pause { .. }, Queued | Running) => {
                (Paused, "Paused at last committed boundary")
            }
            (Operation::Cancel { .. }, Draft | Queued | Running | Paused | Failed) => {
                (Cancelled, "Cancelled. Pending replies retired")
            }
            (Operation::Close { .. }, _)
            | (Operation::Cancel { .. }, Cancelled)
            | (Operation::Pause { .. }, Paused)
            | (Operation::Enqueue { .. }, Queued) => {
                return head.summary();
            }
            _ => return Err(format!("Invalid transition from {:?}", head.status)),
        };
        self.publish(&mut head, status, message, Value::Null)
    }
}
