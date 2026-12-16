//! Editable, source-independent experiments. A provider may propose edits to the draft.
//! Only the host resolves it against an offer and grants admission to a private trial.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use super::{Digest, digest, encode};

macro_rules! choices {
    ($name:ident { $($item:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($item),+ }
    };
}

choices!(Method {
    Direct,
    Tune,
    Search,
    Demonstrate,
    Reinforce,
    Preferences,
    FitFormula,
    Import,
    Predict
});
choices!(Product {
    Comparison,
    Design,
    Sequence,
    Karma,
    Weights,
    Planner,
    Binding
});
choices!(Action {
    Lift,
    Impulse,
    Torque,
    Drive,
    Light,
    Move,
    Redesign,
    Measure,
    Harvest,
    Transfer,
    Build,
    Pump,
    Override
});
choices!(Outcome {
    Welcome,
    Synchronize,
    StableBob,
    WorkingClock,
    Swing,
    Forecast,
    Strike,
    House,
    Crossing,
    Stability,
    Water,
    Inspect
});
choices!(Frame {
    Gravity,
    Parent,
    World,
    Site,
    Device,
    IndependentClock
});
choices!(Unit {
    Radian,
    RadianPerSecond,
    Metre,
    Second,
    Litre,
    Count,
    Kilogram,
    Joule,
    Dimensionless
});

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub role: String,
    pub action: Action,
    pub version: u16,
    pub resource: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub role: String,
    pub frame: Frame,
    pub unit: Unit,
    pub from_ns: u64,
    pub through_ns: u64,
    pub tolerance: f64,
    /// Ordered trajectory. A constant target has a single knot.
    pub knots: Vec<(u64, f64)>,
}

impl Target {
    pub fn at(&self, ns: u64) -> Option<f64> {
        if !(self.from_ns..=self.through_ns).contains(&ns) {
            return None;
        }
        let i = self.knots.partition_point(|(t, _)| *t <= ns);
        let (a, x) = *self.knots.get(i.checked_sub(1)?)?;
        let Some(&(b, y)) = self.knots.get(i) else {
            return Some(x);
        };
        let t = (ns - a) as f64 / (b - a) as f64;
        // A difference of opposite, finite extrema may overflow. Interpolate
        // their weighted values separately and fail closed on nonfinite data.
        let value = if x.is_sign_negative() == y.is_sign_negative() {
            x + (y - x) * t
        } else {
            (1. - t) * x + t * y
        };
        value.is_finite().then_some(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Freedom {
    AllOffered,
    Only(BTreeSet<Capability>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub trials: u32,
    pub steps: u64,
    pub wall_ms: u64,
    pub bytes: u64,
    pub workers: u16,
    pub remote_calls: u32,
    pub material_g: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            trials: 32,
            steps: 103_000_000,
            wall_ms: 600_000,
            bytes: 1 << 30,
            workers: 1,
            remote_calls: 0,
            material_g: 2_000_000_000,
        }
    }
}

impl Budget {
    pub fn intersection(self, other: Self) -> Self {
        Self {
            trials: self.trials.min(other.trials),
            steps: self.steps.min(other.steps),
            wall_ms: self.wall_ms.min(other.wall_ms),
            bytes: self.bytes.min(other.bytes),
            workers: self.workers.min(other.workers),
            remote_calls: self.remote_calls.min(other.remote_calls),
            material_g: self.material_g.min(other.material_g),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub outcome: Option<Outcome>,
    pub targets: Vec<Target>,
    pub freedom: Freedom,
    pub methods: BTreeSet<Method>,
    pub products: BTreeSet<Product>,
    pub budget: Budget,
    pub seed: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Edit {
    Goal(Outcome),
    Targets(Vec<Target>),
    Restrict(Freedom),
    SearchWith(BTreeSet<Method>),
    Deliver(BTreeSet<Product>),
    Limit(Budget),
    Seed(u64),
}

impl Draft {
    /// The same patch semantics for native controls and the Fiote tool. Budget changes
    /// are requests. The caller's ceiling still applies at resolution.
    pub fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Goal(goal) => self.outcome = Some(goal),
            Edit::Targets(targets) => self.targets = targets,
            Edit::Restrict(freedom) => self.freedom = freedom,
            Edit::SearchWith(methods) => self.methods = methods,
            Edit::Deliver(products) => self.products = products,
            Edit::Limit(budget) => self.budget = budget,
            Edit::Seed(seed) => self.seed = seed,
        }
    }

    pub fn from_fiote(&self, bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 32_768 {
            return Err("draft edit exceeds context".into());
        }
        let edits: Vec<Edit> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if edits.is_empty() || edits.len() > 32 {
            return Err("expected 1 to 32 draft edits".into());
        }
        let mut result = self.clone();
        for edit in edits {
            result.edit(edit);
        }
        Ok(result)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub base: Digest,
    pub roles: BTreeMap<String, Digest>,
    pub observations: Digest,
    pub actions: BTreeSet<Capability>,
    pub supported: BTreeSet<Method>,
    pub evaluator: Digest,
    pub suite: Digest,
    pub ceiling: Budget,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "SavedExperiment")]
pub struct Experiment {
    version: u16,
    offer: Offer,
    draft: Draft,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedExperiment {
    version: u16,
    offer: Offer,
    draft: Draft,
}

impl TryFrom<SavedExperiment> for Experiment {
    type Error = String;

    fn try_from(saved: SavedExperiment) -> Result<Self, String> {
        if saved.version != 1 {
            return Err("unsupported experiment version".into());
        }
        Self::resolve(saved.draft, saved.offer)
    }
}

impl Experiment {
    pub fn resolve(draft: Draft, offer: Offer) -> Result<Self, String> {
        if draft.outcome.is_none() {
            return Err("resolve the goal before running (steady frame or stationary bob)".into());
        }
        if offer.roles.is_empty()
            || offer.roles.len() > 1024
            || offer.actions.len() > 4096
            || offer.roles.keys().any(|s| s.is_empty() || s.len() > 128)
            || offer.actions.iter().any(|a| {
                a.version == 0
                    || a.resource.is_empty()
                    || a.resource.len() > 128
                    || !offer.roles.contains_key(&a.role)
            })
            || draft.methods.is_empty()
            || draft.products.is_empty()
        {
            return Err("missing subject, operation version, method or product".into());
        }
        if !draft.methods.is_subset(&offer.supported) {
            return Err(format!(
                "unavailable methods: {:?}",
                draft
                    .methods
                    .difference(&offer.supported)
                    .collect::<Vec<_>>()
            ));
        }
        if let Freedom::Only(list) = &draft.freedom
            && !list.is_subset(&offer.actions)
        {
            return Err("requested operation outside the captured offer".into());
        }
        let a = draft.budget;
        let b = offer.ceiling;
        if a.trials == 0
            || a.steps == 0
            || a.wall_ms == 0
            || a.bytes == 0
            || a.workers == 0
            || a.trials > b.trials
            || a.steps > b.steps
            || a.wall_ms > b.wall_ms
            || a.bytes > b.bytes
            || a.workers > b.workers
            || a.remote_calls > b.remote_calls
            || a.material_g > b.material_g
        {
            return Err("invalid experiment ceiling".into());
        }
        if draft.targets.len() > 128
            || draft.targets.iter().any(|t| {
                !offer.roles.contains_key(&t.role)
                    || t.through_ns < t.from_ns
                    || !t.tolerance.is_finite()
                    || t.tolerance < 0.0
                    || t.knots.len() > 4096
                    || t.knots.first().map(|k| k.0) != Some(t.from_ns)
                    || t.knots
                        .iter()
                        .any(|(ns, x)| *ns > t.through_ns || !x.is_finite())
                    || t.knots.windows(2).any(|w| w[0].0 >= w[1].0)
            })
        {
            return Err("invalid frame, subject or trajectory".into());
        }
        Ok(Self {
            version: 1,
            offer,
            draft,
        })
    }

    pub fn id(&self) -> Result<Digest, String> {
        Ok(digest(&encode(self)?))
    }
    pub fn offer(&self) -> &Offer {
        &self.offer
    }
    pub fn draft(&self) -> &Draft {
        &self.draft
    }
    pub fn allowed(&self, op: &Capability, current: &Offer) -> bool {
        self.offer.base == current.base
            && self.offer.observations == current.observations
            && self.offer.evaluator == current.evaluator
            && self.offer.suite == current.suite
            && self.offer.roles.get(&op.role) == current.roles.get(&op.role)
            && self.offer.actions.contains(op)
            && current.actions.contains(op)
            && match &self.draft.freedom {
                Freedom::AllOffered => true,
                Freedom::Only(only) => only.contains(op),
            }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cost {
    pub steps: u64,
    pub wall_ms: u64,
    pub bytes: u64,
    pub calls: u32,
    pub material_g: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub task: Digest,
    pub epoch: u64,
    pub trial: u32,
}

#[derive(Clone, Debug)]
pub struct Session {
    experiment: Experiment,
    task: Digest,
    remaining: Budget,
    epoch: u64,
    next: u32,
    paused: bool,
    closed: bool,
    pending: BTreeMap<u32, Cost>,
}

impl Session {
    pub fn new(experiment: Experiment) -> Result<Self, String> {
        Ok(Self {
            task: experiment.id()?,
            remaining: experiment.draft.budget,
            experiment,
            epoch: 0,
            next: 0,
            paused: false,
            closed: false,
            pending: BTreeMap::new(),
        })
    }
    pub fn task(&self) -> Digest {
        self.task
    }
    pub fn remaining(&self) -> Budget {
        self.remaining
    }
    pub fn pause(&mut self) {
        self.paused = true;
    }
    pub fn resume(&mut self, current: &Offer) -> Result<(), String> {
        if self.closed || encode(current)? != encode(&self.experiment.offer)? {
            return Err("authorization or source changed".into());
        }
        self.paused = false;
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.closed = true;
        self.pending.clear();
    }
    pub fn revise(&mut self, experiment: Experiment) -> Result<(), String> {
        let same = self.experiment.offer.base == experiment.offer.base;
        self.replace(experiment, same)
    }

    /// A checkpoint changes the immutable subject without replenishing the
    /// session. The caller has already checked that this is its own continuation.
    pub fn continue_with(&mut self, experiment: Experiment) -> Result<(), String> {
        if self.closed || self.paused || !self.pending.is_empty() {
            return Err("resume or settle the active worker before continuing".into());
        }
        self.replace(experiment, true)
    }

    fn replace(&mut self, experiment: Experiment, carry: bool) -> Result<(), String> {
        let mut replacement = Self::new(experiment)?;
        replacement.epoch = self.epoch.checked_add(1).ok_or("revision exhausted")?;
        if carry {
            let original = self.experiment.draft.budget;
            let left = self.remaining;
            let b = &mut replacement.remaining;
            // Pending tickets are retired at full cost. Memory and worker
            // slots are concurrent limits, not consumable allowances.
            b.trials = b
                .trials
                .checked_sub(original.trials - left.trials)
                .ok_or("budget is below the work already spent")?;
            b.steps = b
                .steps
                .checked_sub(original.steps - left.steps)
                .ok_or("budget is below the work already spent")?;
            b.wall_ms = b
                .wall_ms
                .checked_sub(original.wall_ms - left.wall_ms)
                .ok_or("budget is below the work already spent")?;
            b.remote_calls = b
                .remote_calls
                .checked_sub(original.remote_calls - left.remote_calls)
                .ok_or("budget is below the work already spent")?;
            b.material_g = b
                .material_g
                .checked_sub(original.material_g - left.material_g)
                .ok_or("budget is below the work already spent")?;
        }
        *self = replacement;
        Ok(())
    }
    /// Reserve an upper bound atomically. Failed and cancelled attempts still consume
    /// their work reservation. Memory is a concurrent ceiling. It is available
    /// again once the job has been reaped, even on failure.
    pub fn reserve(
        &mut self,
        method: Method,
        product: Product,
        cost: Cost,
    ) -> Result<Ticket, String> {
        let b = &mut self.remaining;
        if self.closed
            || self.paused
            || self.pending.len() >= b.workers as usize
            || !self.experiment.draft.methods.contains(&method)
            || !self.experiment.draft.products.contains(&product)
            || b.trials == 0
            || cost.steps > b.steps
            || cost.wall_ms > b.wall_ms
            || cost.bytes > b.bytes
            || cost.calls > b.remote_calls
            || cost.material_g > b.material_g
        {
            return Err("method, product, state or remaining budget prevents this trial".into());
        }
        self.next = self.next.checked_add(1).ok_or("trial ID exhausted")?;
        b.trials -= 1;
        b.steps -= cost.steps;
        b.bytes -= cost.bytes;
        b.wall_ms -= cost.wall_ms;
        b.remote_calls -= cost.calls;
        b.material_g -= cost.material_g;
        self.pending.insert(self.next, cost);
        Ok(Ticket {
            task: self.task,
            epoch: self.epoch,
            trial: self.next,
        })
    }

    pub fn settle(&mut self, ticket: Ticket, used: Option<Cost>) -> Result<(), String> {
        if self.closed || ticket.epoch != self.epoch || ticket.task != self.task {
            return Err("late trial".into());
        }
        let held = self
            .pending
            .remove(&ticket.trial)
            .ok_or("trial is no longer pending")?;
        self.remaining.bytes += held.bytes;
        if let Some(c) = used {
            if c.steps > held.steps
                || c.bytes > held.bytes
                || c.wall_ms > held.wall_ms
                || c.calls > held.calls
                || c.material_g > held.material_g
            {
                return Err("trial exceeded its reservation".into());
            }
            let r = &mut self.remaining;
            r.steps += held.steps - c.steps;
            r.wall_ms += held.wall_ms - c.wall_ms;
            r.remote_calls += held.calls - c.calls;
            r.material_g += held.material_g - c.material_g;
        }
        if self.paused {
            return Err("reaped result suppressed during pause".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Pass,
    Fail,
    Unresolved,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Constraint {
    pub name: String,
    pub source: String,
    pub unit: Unit,
    pub worst: Option<f64>,
    pub at_ns: u64,
    pub verdict: Verdict,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Score {
    pub task: Digest,
    pub checks: Vec<Constraint>,
    /// Minimize error, work, material, complexity and running cost, in that order.
    pub objectives: [f64; 5],
}

impl Score {
    pub fn feasible(&self) -> bool {
        !self.checks.is_empty()
            && self.checks.iter().all(|c| {
                c.verdict == Verdict::Pass
                    && c.worst.is_some_and(f64::is_finite)
                    && !c.source.is_empty()
            })
            && self.objectives.iter().all(|v| v.is_finite() && *v >= 0.0)
    }
}

pub fn frontier(task: Digest, scores: &[Score]) -> Vec<usize> {
    let eligible = |s: &Score| s.task == task && s.feasible();
    scores
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            if !eligible(a) {
                return None;
            }
            let dominated = scores.iter().any(|b| {
                eligible(b)
                    && b.objectives.iter().zip(a.objectives).all(|(x, y)| *x <= y)
                    && b.objectives.iter().zip(a.objectives).any(|(x, y)| *x < y)
            });
            (!dominated).then_some(i)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_an_experiment_revalidates_limits_and_version() {
        let subject = crate::geist::worker::Subject::Wind;
        let experiment = subject.resolve(subject.draft()).unwrap();
        let mut value = serde_json::to_value(&experiment).unwrap();
        let same: Experiment = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(same.id().unwrap(), experiment.id().unwrap());
        value["version"] = serde_json::json!(2);
        assert!(serde_json::from_value::<Experiment>(value.clone()).is_err());
        value["version"] = serde_json::json!(1);
        value["draft"]["budget"]["workers"] = serde_json::json!(32);
        assert!(serde_json::from_value::<Experiment>(value).is_err());
    }

    #[test]
    fn interpolation_never_extrapolates_outside_the_window() {
        let t = Target {
            role: "room".into(),
            frame: Frame::Gravity,
            unit: Unit::Radian,
            from_ns: 20,
            through_ns: 60,
            tolerance: 0.1,
            knots: vec![(20, 1.), (40, 2.)],
        };
        assert_eq!(t.at(19), None);
        assert_eq!(t.at(30), Some(1.5));
        assert_eq!(t.at(60), Some(2.));
        assert_eq!(t.at(61), None);
    }

    #[test]
    fn pausing_reaps_memory_and_revising_preserves_work() {
        let subject = crate::geist::worker::Subject::Wind;
        let exp = subject.resolve(subject.draft()).unwrap();
        let mut session = Session::new(exp.clone()).unwrap();
        let budget = session.remaining();
        let hold = Cost {
            steps: 1000,
            bytes: budget.bytes,
            wall_ms: 10,
            ..Cost::default()
        };
        let ticket = session
            .reserve(Method::Search, Product::Comparison, hold)
            .unwrap();
        session.pause();
        let used = Cost {
            steps: 300,
            wall_ms: 3,
            ..Cost::default()
        };
        assert!(session.settle(ticket, Some(used)).is_err());
        assert_eq!(session.remaining().bytes, budget.bytes);
        session.resume(exp.offer()).unwrap();
        assert!(session.settle(ticket, Some(used)).is_err());
        session.revise(exp).unwrap();
        assert_eq!(session.remaining().steps, budget.steps - 300);
        assert_eq!(session.remaining().wall_ms, budget.wall_ms - 3);
        assert_eq!(session.remaining().trials, budget.trials - 1);
        let mut d = subject.draft();
        d.budget.steps = 299;
        assert!(session.revise(subject.resolve(d).unwrap()).is_err());
        assert_eq!(session.remaining().steps, budget.steps - 300);
    }

    #[test]
    fn unresolved_cheaper_or_unrelated_trials_cannot_win() {
        let make = |cost, work, verdict| Score {
            task: [1; 32],
            checks: vec![Constraint {
                name: "moves freely".into(),
                source: "fixed reference".into(),
                unit: Unit::Radian,
                worst: Some(0.),
                at_ns: 20,
                verdict,
            }],
            objectives: [cost, work, 0., 0., 0.],
        };
        let mut other = make(0., 0., Verdict::Pass);
        other.task = [2; 32];
        let scores = [
            make(0., 0., Verdict::Fail),
            make(0., 0., Verdict::Unresolved),
            other,
            make(1., 2., Verdict::Pass),
            make(2., 1., Verdict::Pass),
            make(2., 3., Verdict::Pass),
            make(f64::NAN, 0., Verdict::Pass),
        ];
        assert_eq!(frontier([1; 32], &scores), [3, 4]);
    }
}
