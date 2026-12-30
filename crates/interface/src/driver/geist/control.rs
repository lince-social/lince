mod files;
mod panel;
pub(super) mod remote;
use super::{Stop, view};
use crate::scene_doc::network::Backend;
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Product},
    control::{
        Binding, Feature, Mode, Reply, Response, Router,
        model::{Model, RULE_HELP},
        project::{self, Method, Project},
        store::{self, Preview, Recording, Snapshot},
        train::{self, Config, Example},
        trial::{self, Comparison, Simulation, World},
        worker::{self, Import, ResultData, Task},
    },
    digest, short,
};
pub(super) use panel::build;
use std::{path::Path, sync::Arc};

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(super) enum FileAction {
    ReadPolicy,
    ReadPackage,
    Onnx,
    Legacy,
    ReadRows,
    ReadSnapshot,
    ReadWorld,
    ReadBinding,
    ExportPolicy,
    ExportPackage,
    ExportRows,
    ExportSnapshot,
    ExportBinding,
    ExportTrace,
    ExportWorld,
    ExportHistory,
    Chain,
    Parallel,
    Switch,
}

#[derive(Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum Edit {
    Overview,
    Selection,
    Hinge,
    Board,
    Channels,
    Compatibility,
    Attached,
    Contract,
    Configure(String),
    Settings {
        widths: String,
        batch: String,
        epochs: String,
        rate: String,
        episodes: String,
        population: String,
        seed: String,
        classifier: bool,
    },
    Target {
        index: String,
        target: String,
        horizon: String,
        effort: String,
    },
    Examples(String),
    RemoveLast,
    Budget,
    Goal(String),
    Map {
        inputs: String,
        actions: String,
        period: String,
        hold: String,
        strict: bool,
        gate: bool,
    },
    Bind(String),
    Rule(String),
    Syntax,
    ExampleRule,
    Practice {
        rule: String,
        record: bool,
    },
    Challenge {
        degrees: String,
        rule: String,
    },
    ResetLesson,
    Inspect,
    Profile,
    Preview,
    Keep,
    KeepService,
    Reopen,
    Undo,
    File(FileAction, String, String),
    KeptStudy,
    Save,
    Restore,
    Add(String, String, String),
    Observe(String, String),
    Manual(String, String),
    ResetManual,
    Record(bool),
    Relabel,
    Assess,
    Clear,
    ImportDemos,
    Copy,
    Swap,
    Compare,
    Replay,
    Train {
        method: Method,
        one: bool,
        warm: bool,
    },
    Resume(bool),
    History,
    Partitions,
    Service(remote::Operation, String),
    Fiote(String, String, String),
    Request(String),
    TeachReply(String),
    Reply(String),
    BeginMeasurements(String),
    MeasureStep(String, String),
    Forecast,
    CancelPrediction,
    BuildWorld(String),
    Stop,
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn number<T: std::str::FromStr>(s: &str, what: &str) -> Result<T, String> {
    s.trim().parse().map_err(|_| format!("Check {what}"))
}
fn json<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, String> {
    serde_json::from_str(s).map_err(error)
}
fn numbers(s: &str) -> Result<Vec<f64>, String> {
    s.split([',', ' '])
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let x: f64 = number(s, "the list of numbers")?;
            x.is_finite()
                .then_some(x)
                .ok_or_else(|| "Use finite numbers".into())
        })
        .collect()
}

fn bounded<T: serde::Serialize>(data: &T) -> Result<String, String> {
    let text = serde_json::to_string(data).map_err(error)?;
    if text.len() > 4096 {
        Ok(format!(
            "{}…\nUse Export for the complete data.",
            text.chars().take(3600).collect::<String>()
        ))
    } else {
        Ok(text)
    }
}

fn call(task: Task, stop: &Stop) -> Result<worker::Answer, String> {
    let scratch = tempfile::tempdir().map_err(error)?;
    let launcher = super::launcher(scratch.path())?;
    worker::dispatch(&launcher, task, &stop.cancel)
}

pub(super) struct Workshop {
    project: Project,
    recording: Option<Recording>,
    last_measurement: Option<Digest>,
    reviewed: Option<(Preview, Option<Digest>)>,
    service_review: Option<(store::ServicePreview, Option<Digest>)>,
    kept: Option<Digest>,
    manual: Option<(u64, Simulation)>,
    comparison: Option<Comparison>,
    frames: Option<Arc<view::Timeline>>,
    other: Option<Model>,
    channel_page: usize,
    pending: Option<remote::Pending>,
    proposal: Option<(Vec<f64>, Response)>,
}

impl Default for Workshop {
    fn default() -> Self {
        let project = Project::new(World::default()).expect("valid built-in hinge");
        Self {
            project,
            recording: None,
            last_measurement: None,
            reviewed: None,
            service_review: None,
            kept: None,
            manual: None,
            comparison: None,
            frames: None,
            other: None,
            channel_page: 0,
            pending: None,
            proposal: None,
        }
    }
}

impl Workshop {
    pub(super) fn rule(&self) -> Arc<str> {
        self.project
            .model
            .as_ref()
            .and_then(Model::rule_text)
            .unwrap_or("")
            .into()
    }
    pub(super) fn timeline(&self) -> Option<Arc<view::Timeline>> {
        self.frames.clone()
    }
    fn invalidate(&mut self) {
        self.reviewed = None;
        self.service_review = None;
        self.manual = None;
        self.comparison = None;
        self.frames = None;
        self.pending = None;
        self.proposal = None;
        self.channel_page = 0;
    }
    fn choose(&mut self, world: World) -> Result<(), String> {
        let mut next = Project::new(world)?;
        next.model = self.project.model.take();
        next.notes = std::mem::take(&mut self.project.notes);
        self.project = next;
        self.recording = None;
        self.invalidate();
        Ok(())
    }
    fn overview(&self) -> Result<String, String> {
        let p = &self.project;
        let s = p.snapshot()?;
        let b = p.binding();
        let model = match &p.model {
            Some(m) => {
                let (i, o) = m.shape()?;
                format!(
                    "Model {i} → {o} · {}",
                    if p.deployment().is_ok() {
                        "compatible shape and timing"
                    } else {
                        "mapping required"
                    }
                )
            }
            None => "Choose a rule, a demonstration or an imported policy.".into(),
        };
        Ok(format!(
            "{} · {} senses and {} actions\nMapped {} → {} every {} ms · {} examples in {} episodes\n{model}",
            s.schema.identity,
            s.schema.inputs.len(),
            s.schema.outputs.len(),
            b.senses.len(),
            b.outputs,
            b.period_ns as f64 * 1e-6,
            p.rows.len(),
            p.episodes()
        ))
    }
    fn channels(&mut self) -> Result<String, String> {
        let snap = self.project.snapshot()?;
        let count = snap.schema.inputs.len() + snap.schema.outputs.len();
        let pages = count.div_ceil(9).max(1);
        let n = self.channel_page % pages;
        self.channel_page = (n + 1) % pages;
        let mut text = format!(
            "Channels · page {} of {pages} · {}\n",
            n + 1,
            snap.schema.identity
        );
        let inputs = snap
            .schema
            .inputs
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c, true));
        let actions = snap
            .schema
            .outputs
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c, false));
        for (i, c, sense) in inputs.chain(actions).skip(9 * n).take(9) {
            let v = if sense {
                snap.values[i].map_or_else(|| "unavailable".into(), |x| format!("{x:.6}"))
            } else {
                format!("{} to {}", c.min, c.max)
            };
            text += &format!(
                "{} {i} · {} · {v} {} · {:?}\n",
                if sense { "Sense" } else { "Action" },
                c.name,
                c.unit,
                c.kind
            );
        }
        Ok(text)
    }
    fn model(&mut self, m: Model, description: String) -> Result<String, String> {
        self.project.install(m, description)?;
        self.invalidate();
        self.compatibility()
    }
    fn compatibility(&self) -> Result<String, String> {
        let m = self.project.model()?;
        let prepared = m.prepare()?;
        let (i, o) = prepared.shape();
        let r = prepared.requirements();
        let fit = match self.project.deployment() {
            Ok(_) => "Ready for a shadow preview. Confirm units and order.".into(),
            Err(e) => e,
        };
        Ok(format!(
            "{i} inputs → {o} outputs · {} parameters · {} operations · {} scratch bytes · {} memory slots · {}\n{}\n{fit}",
            r.parameters,
            r.work,
            r.scratch_bytes,
            r.registers,
            short(digest(&m.bytes()?)),
            self.project.notes
        ))
    }
    fn imported(&mut self, t: Task, stop: &Stop) -> Result<String, String> {
        let answer = call(t, stop)?;
        let ResultData::Policy { model, description, .. } = answer.result else {
            return Err("Expected a model".into());
        };
        self.model(model, format!("{description} · {}", answer.enforcement))
    }
    fn map(&mut self, b: Binding) -> Result<String, String> {
        let changed = self.project.binding() != &b;
        self.project.rebind(b)?;
        self.invalidate();
        let msg = if changed {
            self.refresh_rows()
        } else {
            "Kept the current examples".into()
        };
        Ok(format!("Mapped · {}\n{msg}", self.overview()?))
    }
    fn refresh_rows(&mut self) -> String {
        if let Some(r) = &self.recording
            && !r.rows.is_empty()
        {
            match r
                .mapped(self.project.binding())
                .and_then(|rows| self.project.set_rows(rows))
            {
                Ok(()) => format!(
                    "{} demonstrations in the current mapping",
                    self.project.rows.len()
                ),
                Err(e) => format!("Demonstrations need another mapping · {e}"),
            }
        } else {
            "No owner demonstrations selected".into()
        }
    }
    fn preview(&mut self, dir: &Path) -> Result<String, String> {
        let p = self.project.preview()?;
        let head = store::head(dir)?;
        let text = format!(
            "Preview · {:?} · {}\nInputs {}\nOutputs {}\nCommands {}\nKeep controller stores this mapping. Apply it at the feature.",
            p.decision,
            short(p.policy),
            bounded(&p.input)?,
            bounded(&p.output)?,
            bounded(&p.commands)?
        );
        self.service_review = None;
        self.reviewed = Some((p, head));
        Ok(text)
    }

    fn fit(
        &mut self,
        method: Method,
        one: bool,
        warm: bool,
        resume: bool,
        stop: &Stop,
    ) -> Result<String, String> {
        if warm && !resume {
            self.project.warm_start()?;
        }
        let start = std::time::Instant::now();
        let mut continuing = resume;
        let mut work = 0u64;
        loop {
            if stop.cancel.is_cancelled() {
                return Err("Cancelled. Resume the last completed epoch.".into());
            }
            let fit = self.project.fit(method, 1, continuing, warm)?;
            let answer = call(Task::Fit(Box::new(fit)), stop)?;
            let ResultData::Training(report) = answer.result else {
                return Err("Expected a training result".into());
            };
            if let Some(progress) = &stop.progress {
                progress(format!(
                    "Epoch {} of {} · best {} · {:.2} s\n{}",
                    report.epochs,
                    self.project.config.epochs,
                    report.best_epoch,
                    start.elapsed().as_secs_f64(),
                    report.summary
                ));
            }
            let complete = report.complete;
            let stopped = report.stopped;
            work = work.saturating_add(report.steps);
            self.project
                .accept(method, *report, answer.source, answer.enforcement)?;
            self.invalidate();
            if complete || one || stopped || *stop.provider.borrow() {
                break;
            }
            continuing = true;
        }
        Ok(format!(
            "Training · {} {} · {:.2} s\n{}",
            work,
            if method == Method::Reward {
                "rollouts"
            } else {
                "examples evaluated"
            },
            start.elapsed().as_secs_f64(),
            self.project.notes
        ))
    }
    fn sample(
        &mut self,
        episode: u64,
        input: Vec<f64>,
        target: Vec<f64>,
    ) -> Result<String, String> {
        let row = Example {
            episode,
            input,
            target,
        };
        self.project.validate_addition(&row)?;
        self.project.rows.push(row);
        if !self.project.config.masks.is_empty() {
            let n = self.project.binding().outputs;
            self.project.config.masks.push(vec![true; n]);
        }
        if !self.project.config.splits.is_empty() {
            self.project
                .config
                .splits
                .entry(episode)
                .or_insert(train::Split::Train);
        }
        self.project.session = None;
        Ok(format!(
            "Recorded · {} examples in {} episodes",
            self.project.rows.len(),
            self.project.episodes()
        ))
    }
    fn hand(&mut self, episode: u64, target: Vec<f64>) -> Result<String, String> {
        if self.manual.as_ref().is_none_or(|(id, _)| *id != episode) {
            self.manual = Some((episode, Simulation::new(&self.project.problem, None)?));
        }
        let (_, sim) = self.manual.as_mut().ok_or("Choose a simulation")?;
        let b = self.project.binding();
        if b.hold_ns != b.period_ns {
            return Err("Manual recording uses a one-interval hold".into());
        }
        let mut router = Router::new(sim.schema()?, b.clone(), sim, Mode::Live)?;
        let now = sim.now();
        let request = router
            .request(sim, now, [0; 32])?
            .ok_or("No decision due")?;
        let mut input = request.input;
        b.observe(&sim.schema()?, |i| sim.read(i), now, &mut input)?;
        sim.release()?;
        let d = router.reply(
            sim,
            now,
            Reply {
                ticket: request.ticket,
                action: Response::Values(target.clone()),
            },
        )?;
        sim.advance()?;
        let state = bounded(&sim.state())?;
        let text = self.sample(episode, input, target)?;
        Ok(format!("{text} · {d:?}\nNew state {state}"))
    }
    fn teach(
        &mut self,
        transitions: bool,
        relabelling: bool,
        stop: &Stop,
    ) -> Result<String, String> {
        let teacher = self.project.model()?.clone();
        let problem = self.project.problem.clone();
        let episodes = self.project.config.episodes.try_into().map_err(error)?;
        let seed = self.project.config.seed;
        let task = if relabelling {
            Task::Label {
                teacher,
                rows: self.project.rows.clone(),
                config: self.project.config.clone(),
            }
        } else if transitions {
            Task::Transitions {
                problem,
                teacher,
                episodes,
                seed,
            }
        } else {
            Task::Record {
                problem,
                teacher,
                episodes,
                seed,
            }
        };
        let ResultData::Rows(mut rows) = call(task, stop)?.result else {
            return Err("Expected teacher labels".into());
        };
        if transitions {
            self.project.begin_prediction(rows)?;
        } else if relabelling {
            let config = self.project.config.clone();
            self.project.set_rows(rows)?;
            self.project.assign(config)?;
        } else {
            if self.project.config.loss == train::Loss::CrossEntropy {
                for row in &mut rows {
                    row.target =
                        train::teacher_target(&row.target, train::Loss::CrossEntropy, None)?;
                }
            }
            self.project.set_rows(rows)?;
        }
        self.invalidate();
        Ok(format!(
            "Teacher · {} examples in {} episodes · {}\n{}",
            self.project.rows.len(),
            self.project.episodes(),
            if transitions {
                "Fit examples, then Use learned dynamics"
            } else {
                "Fit examples to teach a replacement"
            },
            self.overview()?
        ))
    }
    fn compare(&mut self, replay: bool, stop: &Stop) -> Result<String, String> {
        let task = Task::Compare(self.project.problem.clone(), self.project.model()?.clone());
        let ResultData::Comparison(c) = call(task, stop)?.result else {
            return Err("Expected an evaluation".into());
        };
        if replay && self.comparison.as_ref() != Some(&c) {
            return Err("No matching prior comparison, or the trace changed".into());
        }
        let text = format!(
            "{} · score {:.6} · ordinary {:.6} · {} interventions in {} decisions\n{} · final observation {}",
            if replay {
                "Replayed controller"
            } else {
                "Controller comparison"
            },
            c.score,
            c.ordinary,
            c.applied,
            c.decisions,
            if c.predicted {
                "Predicted dynamics"
            } else {
                "Simulated dynamics"
            },
            bounded(&c.frames.last().map(|f| &f.state))?
        );
        self.frames = view::comparison(&self.project.problem, &c).map(Arc::new);
        self.comparison = Some(c);
        Ok(text)
    }

    fn challenge(&mut self, degrees: &str, rule: &str, stop: &Stop) -> Result<String, String> {
        let degrees: f64 = number(degrees, "the starting angle")?;
        if !(-170.0..=170.0).contains(&degrees) {
            return Err("Choose an angle between −170° and +170°.".into());
        }
        let mut problem = self.project.problem.clone();
        let World::Hinge { start, .. } = &mut problem.world else {
            return Err("Choose the hinge simulator first.".into());
        };
        start.angle = degrees.to_radians();
        start.rate = 0.;
        let selected_rule = self.project.model()?.rule_text().is_some();
        let learner = if selected_rule {
            self.other
                .as_ref()
                .filter(|m| m.rule_text().is_none())
                .ok_or("Record the teacher and fit one epoch before testing both.")?
        } else {
            self.project.model()?
        };
        let reference = Model::rule(rule, problem.binding.senses.len(), problem.binding.outputs)?;
        let run = |model| {
            let ResultData::Comparison(c) =
                call(Task::Compare(problem.clone(), model), stop)?.result
            else {
                return Err("Expected an evaluation".to_owned());
            };
            Ok(c)
        };
        let candidate = run(learner.clone())?;
        let baseline = run(reference.clone())?;
        let frames = view::challenge(&candidate, &baseline)
            .ok_or("The trials have different sample times.")?;
        let selected = if selected_rule {
            if self.project.model()?.rule_text() != Some(rule) {
                self.model(reference, "Pendulum teacher".into())?;
            }
            "Rule"
        } else {
            self.other = Some(reference);
            "Controller"
        };
        self.frames = Some(Arc::new(frames));
        self.comparison = None;
        let difference = candidate.score - baseline.score;
        let best = if difference.abs() < 1e-9 {
            "Tie"
        } else if difference > 0. {
            "Controller ahead"
        } else {
            "Rule ahead"
        };
        Ok(format!(
            "Test at {degrees:+.1}° · {best}\nController {:+.6} · rule {:+.6} · free swing {:+.6}\nHigher scores mean less error and effort. {selected} selected. Use Swap models to change your pick.",
            candidate.score, baseline.score, candidate.ordinary
        ))
    }

    fn load_study(&mut self, dir: &Path, stop: &Stop) -> Result<String, String> {
        let bytes = {
            let b = Branch::open(dir)?;
            b.product(
                b.head()?.ok_or("Keep a trained Geist study first")?,
                Product::Policy,
            )?
        };
        self.legacy(bytes, stop)
    }
    fn legacy(&mut self, bytes: Vec<u8>, stop: &Stop) -> Result<String, String> {
        let wind = lince_laboratory::geist::learning::package::is_wind(&bytes);
        let report = self.imported(Task::Import(Import::Legacy(bytes)), stop)?;
        if matches!(self.project.problem.world, World::Hinge { .. }) {
            let m = self.project.model()?;
            let (i, o) = m.shape()?;
            let period = m.period_ns()?.unwrap_or(20_000_000);
            let senses = match (i, wind) {
                (2, _) => "0,1",
                (3, true) => "0,1,3",
                (3, false) => "0,1,2",
                (5, false) => "0,1,2,time,=1",
                _ => return Ok(report),
            };
            let b = project::mapping(
                &self.project.snapshot()?.schema,
                senses,
                "0",
                period,
                period,
                true,
                o == 2,
            )?;
            self.project.rebind(b)?;
            return Ok(format!("Study model mapped · {}", self.compatibility()?));
        }
        Ok(report)
    }
    fn open_installed(&mut self, saved: store::Installed) -> Result<String, String> {
        if saved.schema() != &self.project.snapshot()?.schema {
            let selection = match &saved {
                store::Installed::Local(d, proof, _) => Snapshot {
                    schema: d.schema.clone(),
                    values: proof.values.clone(),
                },
                store::Installed::Service(proof) => proof.snapshot.clone(),
            };
            self.choose(World::Selection(selection))?;
        }
        self.project.rebind(saved.binding().clone())?;
        match saved {
            store::Installed::Local(d, _, notes) => self.model(d.model, notes),
            store::Installed::Service(proof) => {
                self.invalidate();
                self.project.model = None;
                self.project.session = None;
                self.project.notes.clear();
                Ok(format!(
                    "External mapping · {}\nReviewed action {} · commands {}\nProvide a model socket at the feature to review a fresh decision.",
                    proof.snapshot.schema.identity,
                    bounded(&proof.action)?,
                    bounded(&proof.commands)?
                ))
            }
        }
    }

    pub(super) fn act(
        &mut self,
        edit: Edit,
        dir: &Path,
        backend: Option<&Backend>,
        stop: &Stop,
    ) -> Result<String, String> {
        match edit {
            Edit::ResetLesson => {
                *self = Self::default();
                Ok("Fresh pendulum · saved sessions and kept controllers are unchanged.".into())
            }
            Edit::Practice { rule, record } => {
                if !matches!(self.project.problem.world, World::Hinge { .. }) {
                    return Err("Reset the pendulum before using this lesson.".into());
                }
                let b = self.project.binding();
                let model = Model::rule(&rule, b.senses.len(), b.outputs)?;
                self.model(model, "Pendulum teacher".into())?;
                self.other = None;
                if record {
                    self.teach(false, false, stop)
                } else {
                    self.compare(false, stop)
                }
            }
            Edit::Challenge { degrees, rule } => self.challenge(&degrees, &rule, stop),
            Edit::Overview => self.overview(),
            Edit::Selection => {
                let (r, motion) = store::recording_with_motion(dir)?;
                if let Some(physical) = motion {
                    self.choose(physical.problem.world)?;
                    self.project.problem.binding = physical.problem.binding;
                    self.project.problem.goal = physical.problem.goal;
                } else {
                    self.choose(World::Selection(r.snapshot.clone()))?;
                }
                self.recording = Some(r);
                let msg = self.refresh_rows();
                Ok(format!("Selection · {}\n{msg}", self.overview()?))
            }
            Edit::Hinge | Edit::Board => {
                self.choose(if matches!(edit, Edit::Hinge) {
                    World::default()
                } else {
                    World::hover()
                })?;
                self.overview()
            }
            Edit::Channels => self.channels(),
            Edit::Compatibility => self.compatibility(),
            Edit::Profile => {
                let job = Task::Profile(
                    Box::new(self.project.deployment()?),
                    self.project.snapshot()?,
                );
                let answer = call(job, stop)?;
                let ResultData::Profile(r) = answer.result else {
                    return Err("Expected a profile".into());
                };
                let batches = r
                    .batches
                    .iter()
                    .map(|b| match b.p99_ns {
                        Some(ns) => format!(
                            "{} controllers · p99 {ns} ns · {} late",
                            b.controllers, b.late
                        ),
                        None => format!(
                            "{} controllers · {}",
                            b.controllers,
                            b.refused.as_deref().unwrap_or("Unavailable")
                        ),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(format!(
                    "CPU profile · {} decisions · {} exceeded the {} ns interval\nPreparation {} ns · median {} ns · p95 {} ns · p99 {} ns · worst {} ns\n{batches}\nFrozen observations and shadow decisions · {}",
                    r.samples,
                    r.late,
                    r.period_ns,
                    r.prepare_ns,
                    r.median_ns,
                    r.p95_ns,
                    r.p99_ns,
                    r.worst_ns,
                    answer.enforcement
                ))
            }
            Edit::Attached => {
                let schema = self.project.snapshot()?.schema;
                let text = self.open_installed(store::attached(dir, &schema)?)?;
                Ok(format!("Attached controller · {text}"))
            }
            Edit::Contract => Ok(format!(
                "Current mapping · {}\nGoal {}\nTraining {}",
                bounded(self.project.binding())?,
                bounded(&self.project.problem.goal)?,
                bounded(&self.project.config)?
            )),
            Edit::Settings {
                widths,
                batch,
                epochs,
                rate,
                episodes,
                population,
                seed,
                classifier,
            } => {
                let mut cfg = self.project.config.clone();
                cfg.hidden = widths
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(|v| number(v, "hidden widths"))
                    .collect::<Result<Vec<_>, _>>()?;
                cfg.batch = number(&batch, "batch size")?;
                cfg.epochs = number(&epochs, "epoch count")?;
                cfg.learning_rate = number(&rate, "learning rate")?;
                cfg.episodes = number(&episodes, "episode count")?;
                cfg.population = number(&population, "population")?;
                cfg.seed = number(&seed, "training seed")?;
                cfg.loss = if classifier {
                    train::Loss::CrossEntropy
                } else {
                    train::Loss::Mse
                };
                if !classifier && !cfg.masks.is_empty() {
                    return Err("Remove class masks before fitting a regression".into());
                }
                self.project.assign(cfg)?;
                Ok(format!(
                    "Training settings · {}",
                    bounded(&self.project.config)?
                ))
            }
            Edit::Target {
                index,
                target,
                horizon,
                effort,
            } => {
                let mut goal = self.project.problem.goal.clone();
                goal.port = number(&index, "target channel")?;
                goal.target = number(&target, "target value")?;
                goal.horizon = number(&horizon, "simulation intervals")?;
                goal.effort = number(&effort, "effort weight")?;
                self.act(
                    Edit::Goal(serde_json::to_string(&goal).map_err(error)?),
                    dir,
                    backend,
                    stop,
                )
            }
            Edit::Examples(page) => {
                let p = &self.project;
                let page: usize = number(&page, "example page")?;
                let n = p.rows.len().div_ceil(6);
                if page == 0 || page > n {
                    return Err(format!("Choose a page between 1 and {n}"));
                }
                let assignments = p.config.partitions(&p.rows)?;
                let mut text = format!("Examples · {page} of {n} · {} rows\n", p.rows.len());
                for r in p.rows.iter().skip((page - 1) * 6).take(6) {
                    let entry = format!(
                        "Episode {} · {:?} · {} → {}",
                        r.episode,
                        assignments[&r.episode],
                        bounded(&r.input)?,
                        bounded(&r.target)?
                    );
                    text += &entry.chars().take(384).collect::<String>();
                    text.push('\n');
                }
                Ok(text)
            }
            Edit::RemoveLast => {
                let p = &mut self.project;
                let row = p.rows.pop().ok_or("No examples to remove")?;
                if !p.config.masks.is_empty() {
                    p.config.masks.pop();
                }
                if !p.rows.iter().any(|v| v.episode == row.episode) {
                    p.config.splits.remove(&row.episode);
                }
                p.session = None;
                self.manual = None;
                Ok(format!(
                    "Removed the last example from episode {} · {} remain",
                    row.episode,
                    p.rows.len()
                ))
            }
            Edit::Budget => {
                let p = &self.project;
                let c = &p.config;
                let epochs = c.epochs;
                let rollout_count = c.search_steps(None, epochs)?;
                let steps = p.problem.search_cost(c, None, epochs)?;
                let duration = rollout_count as f64
                    * p.problem.goal.horizon as f64
                    * p.binding().period_ns as f64
                    * 1e-9;
                Ok(format!(
                    "Reward search · {rollout_count} rollouts · {steps} solver steps · {duration:.3} simulated seconds"
                ))
            }
            Edit::Configure(text) => {
                let cfg: Config = json(&text)?;
                self.project.assign(cfg)?;
                Ok(format!(
                    "Training settings · {}",
                    bounded(&self.project.config)?
                ))
            }
            Edit::Goal(text) => {
                let goal: trial::Objective = json(&text)?;
                let mut problem = self.project.problem.clone();
                problem.goal = goal;
                if problem.goal.port == 0 {
                    match &mut problem.world {
                        World::Hinge { target_rad, .. } => *target_rad = problem.goal.target,
                        World::Hover { target_m, .. } => *target_m = problem.goal.target,
                        _ => (),
                    }
                }
                problem.validate()?;
                self.project.problem = problem;
                self.project.session = None;
                self.invalidate();
                Ok(format!(
                    "Objective · {}",
                    bounded(&self.project.problem.goal)?
                ))
            }
            Edit::Map {
                inputs,
                actions,
                period,
                hold,
                strict,
                gate,
            } => {
                let period = number::<u64>(&period, "decision interval")?
                    .checked_mul(1_000_000)
                    .ok_or("Interval overflow")?;
                let hold = number::<u64>(&hold, "hold time")?
                    .checked_mul(1_000_000)
                    .ok_or("Hold overflow")?;
                let b = project::mapping(
                    &self.project.snapshot()?.schema,
                    &inputs,
                    &actions,
                    period,
                    hold,
                    strict,
                    gate,
                )?;
                self.map(b)
            }
            Edit::Bind(s) => self.map(json(&s)?),
            Edit::Rule(text) => {
                let b = self.project.binding();
                let m = Model::rule(&text, b.senses.len(), b.outputs)?;
                Ok(format!(
                    "Rule · {}",
                    self.model(m, "Editable local rule".into())?
                ))
            }
            Edit::ExampleRule => {
                let b = self.project.binding();
                let first = match &self.project.problem.world {
                    World::Hinge { .. } if b.senses.len() >= 2 => "-2*x0 - 0.4*x1",
                    World::Hover { .. } if b.senses.len() >= 2 => "1.962 + 8*(1-x0) - 2.4*x1",
                    _ => "x0",
                };
                let text = (0..b.outputs)
                    .map(|i| {
                        if Some(i) == b.gate {
                            "1".to_owned()
                        } else if i == 0 {
                            first.to_owned()
                        } else {
                            format!("x{}", i % b.senses.len())
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let m = Model::rule(&text, b.senses.len(), b.outputs)?;
                Ok(format!(
                    "Rule · {}\n{}",
                    text.chars().take(512).collect::<String>(),
                    self.model(m, "Starting rule".into())?
                ))
            }
            Edit::Inspect => Ok(format!(
                "Source · {}\n{}",
                self.project
                    .model()?
                    .rule_text()
                    .unwrap_or("Compiled policy")
                    .chars()
                    .take(4096)
                    .collect::<String>(),
                self.compatibility()?
            )),
            Edit::Syntax => Ok(RULE_HELP.into()),
            Edit::Preview => self.preview(dir),
            Edit::Keep => {
                let (receipt, head) = self
                    .reviewed
                    .as_ref()
                    .ok_or("Preview this controller first")?;
                let d = self.project.deployment()?;
                if receipt.values != self.project.snapshot()?.values {
                    return Err("Preview the current inputs first".into());
                }
                let root = store::keep(dir, *head, &d, receipt, &self.project.notes, || {
                    stop.cancel.is_cancelled()
                })?;
                self.kept = Some(root);
                self.reviewed = None;
                self.service_review = None;
                Ok(format!(
                    "Kept controller · {} · {}\nReturn to the selected feature to review and run it.",
                    short(root),
                    d.schema.identity
                ))
            }
            Edit::KeepService => {
                let (proof, head) = self
                    .service_review
                    .as_ref()
                    .ok_or("Use Preview external with your chosen service first")?;
                if proof.snapshot != self.project.snapshot()?
                    || &proof.binding != self.project.binding()
                {
                    return Err("The mapping changed. Preview the service again".into());
                }
                let root = store::keep_service(dir, *head, proof, || stop.cancel.is_cancelled())?;
                self.kept = Some(root);
                self.service_review = None;
                self.reviewed = None;
                Ok(format!(
                    "Kept external mapping · {}\nProvide a socket and review at the feature. No address or live approval was saved.",
                    short(root)
                ))
            }
            Edit::Reopen => {
                let head = store::head(dir)?;
                let saved = store::latest(dir)?;
                if head != store::head(dir)? {
                    return Err("Controller changed. Reopen again.".into());
                }
                let text = self.open_installed(saved)?;
                self.kept = head;
                Ok(format!("Reopened controller · {text}"))
            }
            Edit::Undo => {
                let root = store::undo(
                    dir,
                    self.kept
                        .ok_or("Reopen the current controller before undoing it")?,
                )?;
                self.kept = None;
                self.reviewed = None;
                self.service_review = None;
                Ok(format!("Restored previous controllers · {}", short(root)))
            }
            Edit::File(op, path, extra) => self.file(op, &path, &extra, stop),
            Edit::KeptStudy => self.load_study(dir, stop),
            Edit::Save => {
                let id =
                    store::save_session(dir, &self.project.save()?, || stop.cancel.is_cancelled())?;
                Ok(format!("Saved private session · {}", short(id)))
            }
            Edit::Restore => {
                let project = Project::open(&store::session(dir)?)?;
                self.last_measurement = store::offer_head(dir)?;
                self.project = project;
                self.recording = None;
                self.invalidate();
                Ok(format!("Restored session · {}", self.overview()?))
            }
            Edit::Add(e, input, target) => {
                self.sample(number(&e, "episode")?, numbers(&input)?, numbers(&target)?)
            }
            Edit::Observe(e, target) => {
                let snap = self.project.snapshot()?;
                let mut input = vec![0.; self.project.binding().senses.len()];
                self.project
                    .binding()
                    .observe(&snap.schema, |i| snap.read(i), 0, &mut input)?;
                self.sample(number(&e, "episode")?, input, numbers(&target)?)
            }
            Edit::Manual(e, target) => self.hand(number(&e, "episode")?, numbers(&target)?),
            Edit::ResetManual => {
                self.manual = None;
                Ok(
                    "Manual simulation reset. Choose a new episode for an independent start."
                        .into(),
                )
            }
            Edit::Record(transitions) => self.teach(transitions, false, stop),
            Edit::Assess => {
                let task = Task::Evaluate {
                    model: self.project.model()?.clone(),
                    rows: self.project.rows.clone(),
                    config: self.project.config.clone(),
                };
                let ResultData::Assessment(report) = call(task, stop)?.result else {
                    return Err("Expected an assessment".into());
                };
                Ok(format!("Assessment · {}", report.summary))
            }
            Edit::Relabel => self.teach(false, true, stop),
            Edit::Clear => {
                self.project.set_rows(Vec::new())?;
                Ok("Cleared project examples. Owner recordings are unchanged.".into())
            }
            Edit::ImportDemos => Ok(self.refresh_rows()),
            Edit::Copy => {
                self.other = Some(self.project.model()?.clone());
                Ok("Pinned model for comparison, composition or a return to the teacher.".into())
            }
            Edit::Swap => {
                let m = self.other.take().ok_or("Pin a model first")?;
                let label = if m.rule_text().is_some() {
                    "Rule"
                } else {
                    "Controller"
                };
                self.other = self.project.model.take();
                let check = self.model(m, "Pinned model".into())?;
                Ok(format!("{label} selected · {check}"))
            }
            Edit::Compare | Edit::Replay => self.compare(matches!(edit, Edit::Replay), stop),
            Edit::Train { method, one, warm } => self.fit(method, one, warm, false, stop),
            Edit::Resume(one) => {
                let method = self
                    .project
                    .session
                    .as_ref()
                    .ok_or("Start training first")?
                    .method;
                self.fit(method, one, false, true, stop)
            }
            Edit::History => {
                let s = self
                    .project
                    .session
                    .as_ref()
                    .ok_or("No recorded learning curve")?;
                let rows = s.checkpoint.history();
                let mut text = format!(
                    "{}\n{} evaluations · training / validation\n",
                    s.summary,
                    s.checkpoint.steps()
                );
                for r in &rows[rows.len().saturating_sub(10)..] {
                    text += &format!(
                        "Epoch {} · {:.6} / {} · accuracy {:?} · worst validation {:?}\n",
                        r.epoch,
                        r.training,
                        r.validation
                            .map_or_else(|| "—".into(), |x| format!("{x:.6}")),
                        r.validation_accuracy,
                        r.worst_validation
                    );
                }
                if !s.class_histogram.is_empty() {
                    text += &format!("Class counts {}", bounded(&s.class_histogram)?);
                }
                self.frames = view::learning_history(s).map(Arc::new);
                Ok(text)
            }
            Edit::Partitions => {
                let p = &self.project;
                let splits = p.config.partitions(&p.rows)?;
                let fit = p.fit(Method::Demonstrations, p.config.epochs, false, false)?;
                Ok(format!(
                    "{} model evaluations · {} examples · {} episodes\n{}",
                    fit.cost()?,
                    p.rows.len(),
                    splits.len(),
                    bounded(&splits)?
                ))
            }
            Edit::Service(op, path) => self.service(op, &path, dir, stop),
            Edit::Fiote(person, thread, brief) => {
                self.fiote(backend, &person, &thread, &brief, stop)
            }
            Edit::Request(path) => self.request(&path),
            Edit::Reply(path) => self.reply(&path),
            Edit::TeachReply(episode) => self.teach_reply(number(&episode, "episode")?),
            Edit::CancelPrediction => {
                self.project.cancel_prediction()?;
                self.invalidate();
                self.overview()
            }
            Edit::BeginMeasurements(levels) => {
                let current = store::offer_head(dir)?;
                self.project
                    .begin_measurements(numbers(&levels)?, Vec::new())?;
                self.last_measurement = current;
                self.invalidate();
                Ok(format!(
                    "Recording measured dynamics · {}\nOffer the next state from the same feature, then record the applied actions here. Import examples also accepts state and action → next state.",
                    self.overview()?
                ))
            }
            Edit::MeasureStep(episode, levels) => {
                let (generation, after) = store::reading(dir)?;
                if self.last_measurement == Some(generation) {
                    return Err("Offer a fresh reading from the feature for this interval".into());
                }
                let row = self.project.measured_step(
                    number(&episode, "episode")?,
                    &numbers(&levels)?,
                    &after,
                )?;
                let text = self.sample(row.episode, row.input, row.target)?;
                self.last_measurement = Some(generation);
                Ok(text)
            }
            Edit::Forecast => {
                self.project.use_prediction()?;
                self.invalidate();
                Ok(format!(
                    "Predicted dynamics · train or compare a controller on the restored mapping.\n{}",
                    self.overview()?
                ))
            }
            Edit::BuildWorld(levels) => {
                let s = self.project.snapshot()?;
                self.predict(s, numbers(&levels)?, self.project.model()?.clone())
            }
            Edit::Stop => {
                self.frames = None;
                self.pending = None;
                self.proposal = None;
                self.manual = None;
                self.reviewed = None;
                self.service_review = None;
                Ok("Private controller released. No further decisions are pending.".into())
            }
        }
    }
    fn predict(
        &mut self,
        start: Snapshot,
        ordinary: Vec<f64>,
        transition: Model,
    ) -> Result<String, String> {
        let world = World::Prediction {
            start,
            ordinary,
            transition,
        };
        world.snapshot()?;
        let period = self.project.binding().period_ns;
        let goal = self.project.problem.goal.clone();
        self.choose(world)?;
        self.project.problem.binding.period_ns = period;
        self.project.problem.binding.hold_ns = period;
        self.project.problem.goal = goal;
        self.project.model = self.other.take();
        self.project.notes = "Policy for predicted dynamics".into();
        Ok(format!(
            "Predicted dynamics · map the controller and compare before using it on a real feature.\n{}",
            self.overview()?
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_intervals_consume_fresh_offers_and_reopen_without_reuse() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path();
        let mut w = Workshop::default();
        let mut snapshot = w.project.snapshot().unwrap();
        let stop = Stop {
            cancel: Arc::new(lince_worker::Cancel::new().unwrap()),
            provider: tokio::sync::watch::channel(false).0,
            progress: None,
        };
        let act = |w: &mut Workshop, edit| w.act(edit, dir, None, &stop);
        let step = || Edit::MeasureStep("1".into(), "0.2".into());
        store::offer(dir, &snapshot).unwrap();
        act(&mut w, Edit::Selection).unwrap();
        act(&mut w, Edit::BeginMeasurements("0".into())).unwrap();
        assert!(act(&mut w, step()).is_err());
        snapshot.values[0] = Some(0.25);
        store::offer(dir, &snapshot).unwrap();
        act(&mut w, step()).unwrap();
        assert!(act(&mut w, step()).is_err());
        act(&mut w, Edit::Save).unwrap();
        act(&mut w, Edit::Restore).unwrap();
        assert!(act(&mut w, step()).is_err());
        store::offer(dir, &snapshot).unwrap();
        act(&mut w, step()).unwrap();
        assert_eq!(w.project.rows.len(), 2);
        assert_eq!(w.project.rows[1].input[0], 0.25);
        act(&mut w, Edit::CancelPrediction).unwrap();
        assert!(w.project.rows.is_empty());
        assert_eq!(w.project.binding().outputs, 1);
    }
}
