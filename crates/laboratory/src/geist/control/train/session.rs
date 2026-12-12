//! One state machine for supervised batches and paired simulator rollouts.
//! A dispatch can end after an epoch or stop partway through any partition.
//! Completed work, including partial evaluation, is never replayed or billed twice.
use serde::{Deserialize, Serialize};

use super::dense::Adam;
use super::{Config, Digest, Layout, Loss, Model, Report, Scaling, Split, fingerprint};

const ENGINE: &str = "geist-dense/adam-1/splits-1/spsa-1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Epoch {
    /// Zero denotes the unmodified starting policy.
    pub epoch: u32,
    pub training: f64,
    pub validation: Option<f64>,
    pub training_accuracy: Option<f64>,
    pub validation_accuracy: Option<f64>,
    /// Worst validation episode ID (or rollout seed) for replay.
    pub worst_validation: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Totals {
    pub count: usize,
    sum: f64,
    correct: usize,
    worst: Option<(u64, f64)>,
}

impl Totals {
    pub fn add(
        &mut self,
        id: u64,
        score: f64,
        correct: bool,
        maximize: bool,
    ) -> Result<(), String> {
        self.sum += score;
        if !self.sum.is_finite() {
            return Err("A training or evaluation score is non-finite".into());
        }
        self.correct += usize::from(correct);
        self.count += 1;
        if self
            .worst
            .is_none_or(|(_, x)| if maximize { score < x } else { score > x })
        {
            self.worst = Some((id, score));
        }
        Ok(())
    }

    fn mean(&self) -> Option<f64> {
        (self.count != 0).then(|| self.sum / self.count as f64)
    }

    fn accuracy(&self, classification: bool) -> Option<f64> {
        (classification && self.count != 0).then(|| self.correct as f64 / self.count as f64)
    }

    pub fn score(&self, loss: Loss) -> Option<super::Score> {
        Some(super::Score {
            rows: self.count,
            loss: self.mean()?,
            accuracy: self.accuracy(loss == Loss::CrossEntropy),
            worst_episode: self.worst?.0,
        })
    }

    fn valid(&self, limit: usize) -> bool {
        self.count <= limit
            && self.sum.is_finite()
            && self.correct <= self.count
            && self.worst.is_some() == (self.count > 0)
            && self.worst.is_none_or(|(_, v)| v.is_finite())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    state: State,
    seal: Digest,
}

impl Checkpoint {
    pub fn history(&self) -> &[Epoch] {
        &self.state.history
    }

    pub fn epochs(&self) -> u32 {
        self.state.history.len().saturating_sub(1) as u32
    }

    pub fn steps(&self) -> u64 {
        self.state.steps()
    }

    pub fn task(&self) -> Digest {
        self.state.task
    }

    /// On reopening a private project verify the frozen task, optimizer,
    /// cursor, cohort sizes and the actual exported winner. This also handles
    /// finished checkpoints, for which a reservation is intentionally refused.
    pub(in crate::geist::control) fn verify_saved(
        &self,
        config: &Config,
        rows: &[super::Example],
        simulator: Option<Digest>,
        model: &Model,
    ) -> Result<(bool, u32), String> {
        let (inputs, outputs) = model.shape()?;
        let (schedule, task, scaling) = if let Some(task) = simulator {
            (
                Schedule::search(config)?,
                task,
                Scaling::identity(inputs, outputs),
            )
        } else {
            let data = super::Dataset::new(rows, config)?;
            if (inputs, outputs) != (data.inputs(), data.outputs()) {
                return Err("Saved model dimensions differ from the recording".into());
            }
            (data.schedule(), data.digest, data.scaling()?)
        };
        self.verify(config, schedule)?;
        let state = &self.state;
        if state.task != task || state.dimensions != (inputs, outputs) {
            return Err("The saved checkpoint belongs to a different task".into());
        }
        let layout = Layout::new(inputs, outputs, &config.hidden)?;
        let params = if state.history.is_empty() {
            &state.params
        } else {
            &state.best
        };
        let winner = layout.export(params, &scaling)?;
        if winner.dense_parts() != model.dense_parts() {
            return Err("Saved policy differs from the selected checkpoint".into());
        }
        let complete = self.epochs() == config.epochs
            && state.test.count == schedule.test
            && state.stress.count == schedule.stress;
        Ok((complete, state.selected as u32))
    }

    pub(in crate::geist::control) fn selected_model(
        &self,
        config: &Config,
        rows: &[super::Example],
    ) -> Result<Model, String> {
        let data = super::Dataset::new(rows, config)?;
        self.verify(config, data.schedule())?;
        let layout = Layout::new(data.inputs(), data.outputs(), &config.hidden)?;
        if self.state.task != data.digest
            || self.state.dimensions != layout.dimensions()
            || self.state.best.len() != layout.size
        {
            return Err("Checkpoint does not match labelled rows".into());
        }
        layout.export(&self.state.best, &data.scaling()?)
    }

    fn seal(state: State) -> Result<Self, String> {
        let seal = fingerprint(&state, 128 << 20)?.0;
        Ok(Self { state, seal })
    }

    fn verify(&self, config: &Config, schedule: Schedule) -> Result<(), String> {
        let state = &self.state;
        if self.seal != fingerprint(state, 128 << 20)?.0
            || state.settings != schedule.settings(config)?
            || !state.valid(config, schedule)?
        {
            return Err("Damaged training checkpoint or changed training settings".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    settings: Digest,
    task: Digest,
    initial: Option<Digest>,
    dimensions: (usize, usize),
    pub params: Vec<f64>,
    pub adam: Adam,
    /// Number of training examples or population rollouts already consumed
    /// in the current epoch. The epoch index seeds the shuffle or directions.
    pub cursor: usize,
    /// Present only when a long supervised batch was interrupted. Adam still
    /// sees exactly one update for the originally requested batch.
    pub partial_gradient: Vec<f64>,
    pub returns: Vec<f64>,
    history: Vec<Epoch>,
    best: Vec<f64>,
    selected: usize,
    training: Totals,
    validation: Totals,
    test: Totals,
    stress: Totals,
    // Count of completed epochs' work including the initial measurement.
    committed: u64,
}

impl State {
    pub fn epoch(&self) -> usize {
        self.history.len()
    }

    fn steps(&self) -> u64 {
        self.committed
            .saturating_add(self.cursor as u64)
            .saturating_add(self.training.count as u64)
            .saturating_add(self.validation.count as u64)
            .saturating_add(self.test.count as u64)
            .saturating_add(self.stress.count as u64)
    }

    fn valid(&self, config: &Config, plan: Schedule) -> Result<bool, String> {
        let layout = Layout::new(self.dimensions.0, self.dimensions.1, &config.hidden)?;
        let count = self.epoch();
        let finished = count == config.epochs as usize + 1;
        if count > config.epochs as usize + 1
            || self.params.len() != layout.size
            || self.best.len() != if count == 0 { 0 } else { layout.size }
            || self.params.iter().chain(&self.best).any(|v| !v.is_finite())
            || self.committed != plan.committed(count)
            || self.cursor > plan.updates
            || !self.training.valid(plan.train)
            || !self.validation.valid(plan.validation)
            || !self.test.valid(plan.test)
            || !self.stress.valid(plan.stress)
            || (self.cursor > 0 && (count == 0 || finished))
            || (self.training.count > 0 && count > 0 && self.cursor != plan.updates)
            || (self.validation.count > 0 && self.training.count != plan.train)
            || (!finished && (self.test.count > 0 || self.stress.count > 0))
            || (self.stress.count > 0 && self.test.count != plan.test)
        {
            return Ok(false);
        }
        let complete = count.saturating_sub(1) as u64;
        let updates = if plan.search {
            if !self.partial_gradient.is_empty()
                || self.returns.len() != self.cursor.div_ceil(config.episodes)
                || !self.returns.iter().all(|x| x.is_finite())
            {
                return Ok(false);
            }
            complete + u64::from(self.cursor == plan.updates)
        } else {
            let partial = self.cursor != plan.updates && !self.cursor.is_multiple_of(config.batch);
            let pending = if partial { layout.size } else { 0 };
            if !self.returns.is_empty()
                || self.partial_gradient.len() != pending
                || self.partial_gradient.iter().any(|x| !x.is_finite())
            {
                return Ok(false);
            }
            let updates = if partial {
                self.cursor / config.batch
            } else {
                self.cursor.div_ceil(config.batch)
            };
            complete * plan.train.div_ceil(config.batch) as u64 + updates as u64
        };
        let mut selected = 0;
        for (i, row) in self.history.iter().enumerate() {
            if row.epoch as usize != i
                || !row.training.is_finite()
                || row.validation.is_some() != (plan.validation > 0)
                || row.validation.is_some_and(|x| !x.is_finite())
                || [row.training_accuracy, row.validation_accuracy]
                    .into_iter()
                    .flatten()
                    .any(|a| !(0.0..=1.0).contains(&a))
            {
                return Ok(false);
            }
            if plan.better(row, &self.history[selected]) {
                selected = i;
            }
        }
        Ok(self.adam.valid(layout.size, updates) && self.selected == selected)
    }

    fn commit(&mut self, job: &Job<'_>) -> Result<(), String> {
        let classification = !job.schedule.search && job.config.loss == Loss::CrossEntropy;
        let row = Epoch {
            epoch: self.epoch() as u32,
            training: self.training.mean().ok_or("Missing training score")?,
            validation: self.validation.mean(),
            training_accuracy: self.training.accuracy(classification),
            validation_accuracy: self.validation.accuracy(classification),
            worst_validation: self.validation.worst.map(|(id, _)| id),
        };
        if self.history.is_empty() || job.schedule.better(&row, &self.history[self.selected]) {
            self.selected = self.epoch();
            self.best.clone_from(&self.params);
        }
        self.history.push(row);
        self.committed = self.steps();
        self.cursor = 0;
        self.returns.clear();
        self.training = Totals::default();
        self.validation = Totals::default();
        Ok(())
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Schedule {
    pub search: bool,
    pub updates: usize,
    pub train: usize,
    pub validation: usize,
    pub test: usize,
    pub stress: usize,
    pub synthetic_stress: bool,
}

impl Schedule {
    pub fn search(config: &Config) -> Result<Self, String> {
        config.validate()?;
        if !config.masks.is_empty() || !config.splits.is_empty() {
            return Err("Recorded masks and row assignments belong to supervised training".into());
        }
        Ok(Self {
            search: true,
            updates: config.population * config.episodes,
            train: config.episodes,
            validation: config.episodes,
            test: config.episodes,
            stress: config.episodes,
            synthetic_stress: false,
        })
    }

    fn settings(&self, config: &Config) -> Result<Digest, String> {
        Ok(fingerprint(&(ENGINE, self, config), 128 << 20)?.0)
    }

    fn better(&self, row: &Epoch, previous: &Epoch) -> bool {
        let score = row.validation.unwrap_or(row.training);
        let incumbent = previous.validation.unwrap_or(previous.training);
        if self.search {
            score > incumbent
        } else {
            score < incumbent
        }
    }

    fn committed(&self, measurements: usize) -> u64 {
        measurements as u64 * (self.train + self.validation) as u64
            + measurements.saturating_sub(1) as u64 * self.updates as u64
    }

    fn goal(&self, config: &Config, resume: Option<&Checkpoint>, epochs: u32) -> usize {
        let done = resume.map_or(0, Checkpoint::epochs);
        done.saturating_add(epochs).min(config.epochs) as usize + 1
    }

    pub fn reserve(
        &self,
        config: &Config,
        resume: Option<&Checkpoint>,
        epochs: u32,
    ) -> Result<u64, String> {
        if epochs == 0 {
            return Err("Request at least one epoch".into());
        }
        if let Some(cp) = resume {
            cp.verify(config, *self)?;
        }
        let goal = self.goal(config, resume, epochs);
        let mut steps = self.committed(goal);
        if goal > config.epochs as usize {
            steps += (self.test + self.stress) as u64;
        }
        let remaining = steps
            .checked_sub(resume.map_or(0, Checkpoint::steps))
            .filter(|n| *n > 0)
            .ok_or("Training is already complete")?;
        if remaining > (1 << 28) {
            return Err("Reduce the number of epochs per dispatch".into());
        }
        Ok(remaining)
    }
}

pub(super) trait Experiment {
    /// Return false only at a resumable boundary.
    fn update(&mut self, job: &Job<'_>, state: &mut State) -> Result<bool, String>;

    fn measure(
        &mut self,
        job: &Job<'_>,
        model: &Model,
        split: Split,
        epoch: usize,
        totals: &mut Totals,
    ) -> Result<bool, String>;

    fn histogram(&self) -> Vec<usize> {
        vec![]
    }
}

pub(super) struct Job<'a> {
    pub layout: Layout,
    pub scaling: Scaling,
    pub schedule: Schedule,
    pub task: Digest,
    pub config: &'a Config,
    pub stop: &'a dyn Fn() -> bool,
}

impl Job<'_> {
    fn start(&self, initial: Option<&Model>, resume: Option<&Checkpoint>) -> Result<State, String> {
        let origin = initial
            .map(|m| fingerprint(m, 32 << 20).map(|(digest, _)| digest))
            .transpose()?;
        let dimensions = self.layout.dimensions();
        if let Some(cp) = resume {
            let state = &cp.state;
            if state.task != self.task
                || state.dimensions != dimensions
                || (origin.is_some() && state.initial != origin)
            {
                return Err(
                    "Changed demonstrations, simulator, dimensions or initial model".into(),
                );
            }
            return Ok(state.clone());
        }
        let params = self
            .layout
            .initialize(initial, &self.scaling, self.config.seed)?;
        Ok(State {
            settings: self.schedule.settings(self.config)?,
            task: self.task,
            initial: origin,
            dimensions,
            params,
            adam: Adam::new(self.layout.size),
            cursor: 0,
            partial_gradient: vec![],
            returns: vec![],
            history: vec![],
            best: vec![],
            selected: 0,
            training: Totals::default(),
            validation: Totals::default(),
            test: Totals::default(),
            stress: Totals::default(),
            committed: 0,
        })
    }

    fn advance(
        &self,
        experiment: &mut dyn Experiment,
        state: &mut State,
        goal: usize,
    ) -> Result<bool, String> {
        while state.epoch() < goal {
            let epoch = state.epoch();
            if epoch > 0 && !experiment.update(self, state)? {
                return Ok(false);
            }
            // Measure deployment coordinates, including rounding from folded
            // normalization. Training loss here is a frozen policy evaluation.
            let policy = self.layout.export(&state.params, &self.scaling)?;
            if !experiment.measure(self, &policy, Split::Train, epoch, &mut state.training)?
                || !experiment.measure(
                    self,
                    &policy,
                    Split::Validation,
                    epoch,
                    &mut state.validation,
                )?
            {
                return Ok(false);
            }
            state.commit(self)?;
        }
        if goal > self.config.epochs as usize {
            let best = self.layout.export(&state.best, &self.scaling)?;
            if !experiment.measure(self, &best, Split::Test, state.selected, &mut state.test)?
                || !experiment.measure(
                    self,
                    &best,
                    Split::Stress,
                    state.selected,
                    &mut state.stress,
                )?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn run(
        &self,
        experiment: &mut dyn Experiment,
        initial: Option<&Model>,
        resume: Option<&Checkpoint>,
        epochs: u32,
    ) -> Result<Report, String> {
        let plan = self.schedule;
        let reservation = plan.reserve(self.config, resume, epochs)?;
        self.layout.admit(reservation)?;
        let mut state = self.start(initial, resume)?;
        let start = state.steps();
        let goal = plan.goal(self.config, resume, epochs);
        let stopped = !self.advance(experiment, &mut state, goal)?;
        let complete = !stopped && goal > self.config.epochs as usize;
        let steps = state.steps() - start;
        if steps > reservation || (!stopped && steps != reservation) {
            return Err("Training work did not match the reservation".into());
        }
        let best = state.history.get(state.selected);
        let model = self.layout.export(
            if best.is_some() {
                &state.best
            } else {
                &state.params
            },
            &self.scaling,
        )?;
        let training = best.map_or(0., |row| row.training);
        let held = best.and_then(|row| row.validation);
        let test = state.test.mean().filter(|_| complete);
        let stress = state.stress.mean().filter(|_| complete);
        let best_epoch = state.selected as u32;
        let checkpoint = Checkpoint::seal(state)?;
        let epochs = checkpoint.epochs();
        let metric = match (plan.search, self.config.loss) {
            (true, _) => "reward",
            (_, Loss::Mse) => "MSE",
            (_, Loss::CrossEntropy) => "cross entropy",
        };
        let status = if complete {
            "Complete"
        } else if stopped {
            "Paused"
        } else {
            "Checkpoint"
        };
        let result = if let Some(score) = held {
            format!("best epoch {best_epoch}, validation {metric} {score:.6}")
        } else if checkpoint.history().is_empty() {
            "initial evaluation incomplete".to_string()
        } else {
            format!("training-only {metric} {training:.6}, no validation episodes")
        };
        let mut summary = format!(
            "{status} at epoch {epochs}/{} · {result}",
            self.config.epochs
        );
        if let Some(score) = test {
            summary.push_str(&format!(" · test {score:.6}"));
        }
        if let Some(score) = stress {
            let label = if plan.synthetic_stress {
                "input jitter"
            } else {
                "stress"
            };
            summary.push_str(&format!(" · {label} {score:.6}"));
        }
        Ok(Report {
            model,
            checkpoint,
            complete,
            stopped,
            epochs,
            best_epoch,
            training,
            validation: held.unwrap_or(training),
            has_validation: held.is_some(),
            test,
            stress,
            steps,
            split_counts: [plan.train, plan.validation, plan.test, plan.stress],
            synthetic_stress: plan.synthetic_stress,
            class_histogram: experiment.histogram(),
            summary,
        })
    }
}
