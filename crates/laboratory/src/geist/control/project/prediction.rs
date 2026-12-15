//! Fitting dynamics temporarily replaces the policy's training coordinates
//! with state and applied-action coordinates. Keep the two contexts separate
//! so a save/restart, failed conversion or discard cannot lose the teacher.
use super::{
    Binding, Config, Example, Method, Model, Observation, Problem, Project, Sense, Session,
    Snapshot, World,
};
use crate::geist::control::{train::Loss, trial::Simulation};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Teacher {
    problem: Problem,
    config: Config,
    rows: Vec<Example>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<super::ExampleSource>,
    model: Option<Model>,
    // Only real observations need explicit ordinary values. Existing
    // simulation sessions derive them from the original world as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observed: Option<Vec<f64>>,
    session: Option<Session>,
    notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reference_world: Option<Box<World>>,
}

impl Teacher {
    fn restore(self) -> Project {
        Project {
            problem: self.problem,
            config: self.config,
            rows: self.rows,
            sources: self.sources,
            model: self.model,
            session: self.session,
            notes: self.notes,
            teacher: None,
            reference_world: self.reference_world,
        }
    }
}

fn ordinary(world: &World, observed: Option<&[f64]>) -> Result<Vec<f64>, String> {
    match world {
        World::Hinge { .. } | World::Hover { .. } => Ok(vec![0.]),
        World::Physical(plant) => Ok(vec![0.; plant.actions()]),
        World::Prediction { ordinary, .. } => Ok(ordinary.clone()),
        World::Selection(snapshot) => {
            let values = observed.ok_or("Enter ordinary action values for this feature")?;
            if snapshot.values.iter().any(Option::is_none)
                || snapshot.schema.outputs.len() != values.len()
                || !snapshot
                    .schema
                    .outputs
                    .iter()
                    .zip(values)
                    .all(|(c, &v)| c.accepts(v))
            {
                return Err(
                    "Provide a complete observation and valid ordinary levels for every action"
                        .into(),
                );
            }
            Ok(values.to_vec())
        }
    }
}

/// The extra inputs in a predictor preview are the world's ordinary action
/// levels. Actual rollout inputs come from the owner after limits and holds.
fn mapping(
    problem: &Problem,
    start: &Snapshot,
    observed: Option<&[f64]>,
) -> Result<Binding, String> {
    let schema = &start.schema;
    let mut senses: Vec<_> = (0..schema.inputs.len()).map(Sense::port).collect();
    senses.extend(
        ordinary(&problem.world, observed)?
            .into_iter()
            .map(|x| Sense {
                source: Observation::Constant(x),
                ..Sense::port(0)
            }),
    );
    let binding = Binding {
        senses,
        outputs: schema.inputs.len(),
        actions: vec![],
        gate: None,
        period_ns: problem.binding.period_ns,
        hold_ns: problem.binding.period_ns,
    };
    binding.validate(schema)?;
    Ok(binding)
}

fn transitions(start: &Snapshot, binding: &Binding, rows: &[Example]) -> Result<(), String> {
    Project::validate_rows(binding, rows)?;
    if rows.is_empty() {
        return Err("Record at least one transition".into());
    }
    let mut last = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let previous = last.insert(row.episode, row.target.as_slice());
        validate_step(start, row, previous).map_err(|e| format!("Transition {i} · {e}"))?;
    }
    Ok(())
}

fn validate_step(start: &Snapshot, row: &Example, previous: Option<&[f64]>) -> Result<(), String> {
    let schema = &start.schema;
    let n = schema.inputs.len();
    if row.input.len() != n + schema.outputs.len() || row.target.len() != n {
        return Err("Supply the full state and applied action followed by the next state".into());
    }
    let (state, action) = row.input.split_at(n);
    if schema
        .inputs
        .iter()
        .zip(state)
        .zip(&row.target)
        .any(|((c, &v), &w)| !c.accepts(v) || !c.accepts(w))
        || schema
            .outputs
            .iter()
            .zip(action)
            .any(|(c, &x)| !c.accepts(x))
        || previous.is_some_and(|prior| prior != state)
    {
        return Err("Invalid state, applied action or episode chronology".into());
    }
    Ok(())
}

fn origin(problem: &Problem, observed: Option<&[f64]>) -> Result<Snapshot, String> {
    if observed.is_some() {
        let World::Selection(s) = &problem.world else {
            return Err("Choose a Workspace feature to record measured dynamics".into());
        };
        s.validate()?;
        let b = &problem.binding;
        b.validate(&s.schema)?;
        if !b.hold_ns.is_multiple_of(b.period_ns) || b.period_ns > 1_000_000_000 {
            return Err(
                "Use whole-period holds and a decision interval up to one second for the simulator"
                    .into(),
            );
        }
        Ok(s.clone())
    } else {
        problem.validate()
    }
}

fn verify_policy(problem: &Problem, teacher: &Model) -> Result<(), String> {
    let policy = teacher.prepare()?;
    let binding = &problem.binding;
    if policy.shape() != (binding.senses.len(), binding.outputs)
        || policy
            .requirements()
            .period_ns
            .is_some_and(|ns| ns != binding.period_ns)
    {
        return Err("The teacher does not match the original policy binding".into());
    }
    Ok(())
}

impl Project {
    /// Swap only after a successful rehearsal. If already in a learned
    /// world, keep the independent reference, never the previous model.
    pub(in crate::geist::control) fn enter_prediction(&mut self, next:World) {
        let old=std::mem::replace(&mut self.problem.world,next);
        if matches!(old,World::Hinge{..}|World::Hover{..}|World::Physical(_)) {
            self.reference_world=Some(Box::new(old));
        }
    }

    pub fn reference_problem(&self)->Result<Option<Problem>,String> {
        let Some(reference)=self.reference_world.as_deref() else {return Ok(None)};
        let World::Prediction{start,ordinary,..}=&self.problem.world else {
            return Err("A private replay reference requires a predictive world".into());
        };
        if !matches!(reference,World::Hinge{..}|World::Hover{..}|World::Physical(_))
            || reference.snapshot()?!=*start || ordinary.iter().any(|&level|level!=0.)
        {
            return Err("The original state, ordinary actions or owner generation changed. Measure this environment again".into());
        }
        let p=Problem{world:reference.clone(),binding:self.problem.binding.clone(),goal:self.problem.goal.clone()};
        p.validate()?;
        Ok(Some(p))
    }

    /// Discard a private approximation while retaining the chosen policy.
    /// A reward checkpoint depends on the simulated transition and cannot
    /// be continued as if it had been collected from the owner.
    pub fn restore_reference(&mut self)->Result<(),String>{
        let original=self.reference_problem()?.ok_or("No independent simulator was registered")?;
        self.problem=original;
        self.reference_world=None;
        self.session=self.session.take().filter(|s|s.method==Method::Demonstrations);
        Ok(())
    }

    /// Include dormant teacher weights too. Cancelling a prediction would
    /// otherwise restore imports that never passed the caller's worker.
    pub(in crate::geist::control) fn imported_models(&self) -> Vec<&Model> {
        let mut models = Vec::with_capacity(4);
        let teacher = self.teacher.as_deref();
        for (problem, policy) in std::iter::once((&self.problem, self.model.as_ref()))
            .chain(teacher.map(|t| (&t.problem, t.model.as_ref())))
        {
            if let Some(model) = problem.goal.measure.as_deref() {
                models.push(model);
            }
            if let World::Prediction { transition, .. } = &problem.world {
                models.push(transition);
            }
            if let Some(m) = policy {
                models.push(m);
            }
        }
        models
    }

    /// All checks precede the move. The original model, private demonstrations
    /// and optimizer do not appear in the predictive model's public package.
    pub fn begin_prediction(&mut self, rows: Vec<Example>) -> Result<(), String> {
        self.begin(rows, None)
    }

    /// A feature can teach its dynamics before any policy exists. The owner
    /// supplies settled observations and the actual levels over each interval.
    /// Desired actions and ordinary demonstrations cannot imply a transition.
    pub fn begin_measurements(
        &mut self,
        levels: Vec<f64>,
        rows: Vec<Example>,
    ) -> Result<(), String> {
        self.begin(rows, Some(levels))
    }

    fn begin(&mut self, rows: Vec<Example>, observed: Option<Vec<f64>>) -> Result<(), String> {
        if self.teacher.is_some() {
            return Err("Finish or discard the current predictor before recording another".into());
        }
        let start = origin(&self.problem, observed.as_deref())?;
        self.config.validate()?;
        if observed.is_none() {
            verify_policy(&self.problem, self.model()?)?;
        }
        let binding = mapping(&self.problem, &start, observed.as_deref())?;
        if observed.is_none() || !rows.is_empty() {
            transitions(&start, &binding, &rows)?;
        }
        let problem = Problem {
            world: World::Selection(start),
            binding,
            goal: self.problem.goal.clone(),
        };
        let model = self.model.take();
        let masks = std::mem::take(&mut self.config.masks);
        let splits = std::mem::take(&mut self.config.splits);
        let config = Config {
            masks,
            splits,
            ..self.config.clone()
        };
        self.config.loss = Loss::Mse;
        self.teacher = Some(Box::new(Teacher {
            problem: std::mem::replace(&mut self.problem, problem),
            config,
            rows: std::mem::replace(&mut self.rows, rows),
            sources: std::mem::take(&mut self.sources),
            model,
            observed,
            session: self.session.take(),
            notes: std::mem::take(&mut self.notes),
            reference_world: self.reference_world.take(),
        }));
        Ok(())
    }

    /// Build one label from a fresh, explicitly offered reading. For the first
    /// step of each episode the starting point is the initial selection.
    pub fn measured_step(
        &self,
        episode: u64,
        levels: &[f64],
        after: &Snapshot,
    ) -> Result<Example, String> {
        let World::Selection(start) = &self.problem.world else {
            return Err("Start measurements on a selection first".into());
        };
        if !self.teacher.as_ref().is_some_and(|t| t.observed.is_some())
            || start.schema != after.schema
        {
            return Err("Use the feature and revision chosen at the start of measurements".into());
        }
        after.validate()?;
        let complete = |s: &Snapshot| {
            s.values
                .iter()
                .copied()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| "Every state channel needs a reading".to_string())
        };
        let mut input = match self.rows.iter().rev().find(|r| r.episode == episode) {
            Some(last) => last.target.clone(),
            None => complete(start)?,
        };
        input.extend_from_slice(levels);
        let row = Example {
            episode,
            input,
            target: complete(after)?,
        };
        validate_step(start, &row, None)?;
        Ok(row)
    }

    pub fn validate_addition(&self, row: &Example) -> Result<(), String> {
        if self.rows.len() >= 1_000_000
            || row.input.len() != self.binding().senses.len()
            || row.target.len() != self.binding().outputs
            || !row.input.iter().chain(&row.target).all(|v| v.is_finite())
        {
            return Err("Check the example dimensions and values".into());
        }
        if self.teacher.is_some() {
            let World::Selection(start) = &self.problem.world else {
                return Err("Predictor needs its original state".into());
            };
            let last = self.rows.iter().rev().find(|r| r.episode == row.episode);
            validate_step(start, row, last.map(|r| r.target.as_slice()))?;
        }
        Ok(())
    }

    pub(super) fn validate_transitions(&self, rows: &[Example]) -> Result<(), String> {
        if self.teacher.is_some() && !rows.is_empty() {
            transitions(&self.snapshot()?, self.binding(), rows)?;
        }
        Ok(())
    }

    pub(super) fn validate_prediction(&self) -> Result<(), String> {
        if self.reference_world.is_some() {self.reference_problem()?;}
        let Some(source) = &self.teacher else {
            return Ok(());
        };
        let start = origin(&source.problem, source.observed.as_deref())?;
        if !matches!(&self.problem.world,World::Selection(snapshot) if snapshot==&start)
            || self.binding() != &mapping(&source.problem, &start, source.observed.as_deref())?
        {
            return Err("Predictor coordinates no longer match the recorded world".into());
        }
        source.config.validate()?;
        self.validate_transitions(&self.rows)?;
        Self::validate_rows(&source.problem.binding, &source.rows)?;
        if let Some(model) = &source.model {
            if source.observed.is_none() {
                verify_policy(&source.problem, model)?;
            } else {
                model.prepare()?;
            }
            if let Some(session) = &source.session {
                session.verify(&source.problem, &source.config, &source.rows, model)?;
            }
        } else if source.session.is_some() || source.observed.is_none() {
            return Err("Original teacher missing".into());
        }
        Ok(())
    }

    /// Restore the original policy without changing the world or its optimizer.
    pub fn cancel_prediction(&mut self) -> Result<(), String> {
        let source = self
            .teacher
            .take()
            .ok_or("No predictor training in progress")?;
        *self = source.restore();
        Ok(())
    }

    /// Switch the private simulator only. No operation is issued on the live
    /// feature. Rebind the original teacher to the new dynamics and discard the
    /// stale reward checkpoint tied to the old environment.
    pub fn use_prediction(&mut self) -> Result<(), String> {
        let source = self
            .teacher
            .as_deref()
            .ok_or("Record transitions and fit a predictor first")?;
        self.validate_prediction()?;
        let transition = self.model()?;
        let start = self.snapshot()?;
        let problem = Problem {
            world: World::Prediction {
                start,
                ordinary: ordinary(&source.problem.world, source.observed.as_deref())?,
                transition: transition.clone(),
            },
            binding: source.problem.binding.clone(),
            goal: source.problem.goal.clone(),
        };
        // Validate both shape and one ordinary step, with isolated memory.
        // A malformed or out-of-range prediction leaves the fit recoverable.
        let mut probe = Simulation::new(&problem, None)?;
        probe.advance()?;
        self.cancel_prediction()?;
        self.enter_prediction(problem.world);
        self.session = self
            .session
            .take()
            .filter(|session| session.method == Method::Demonstrations);
        Ok(())
    }
}
