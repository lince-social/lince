//! Closed-loop environments for the same bindings that run on real features.
//! A learned or authored transition model consumes [state..., actions...] and
//! produces the next state. Its predictions never acquire Workspace authority.
use super::{
    Binding, Channel, Command, Controller, Decision, Feature, Mode, Schema,
    model::{Model, Prepared},
    scene::motion,
    store::Snapshot,
    train::{Checkpoint, Config, Example, Split},
};
mod drive;
use crate::geist::runtime::{Board, Motion, Pendulum};
pub use drive::{constant, installed};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum World {
    Hinge {
        body: Pendulum,
        start: Motion,
        wind_nm: f64,
        target_rad: f64,
    },
    Hover {
        board: Board,
        target_m: f64,
    },
    Selection(Snapshot),
    Physical(Box<motion::Plant>),
    Prediction {
        start: Snapshot,
        ordinary: Vec<f64>,
        transition: Model,
    },
}

impl Default for World {
    fn default() -> Self {
        Self::Hinge {
            body: Pendulum::default(),
            start: Motion {
                angle: 0.3,
                rate: 0.,
            },
            wind_nm: 0.,
            target_rad: 0.,
        }
    }
}
// Dynamics belong to the sampled schema. Position, speed, target and wind
// are measured channels and may change within that same generation. Keep
// revision 1 for the original fixtures and stay exact in JSON consumers.
fn physics_revision<const N: usize>(actual: [f64;N], original: [f64;N]) -> u64 {
    if actual == original { return 1; }
    let mut h = blake3::Hasher::new();
    h.update(b"laboratory-physics/v1");
    for v in actual { h.update(&v.to_bits().to_le_bytes()); }
    let hash = h.finalize();
    let mut prefix = [0;8];
    prefix.copy_from_slice(&hash.as_bytes()[..8]);
    2 + u64::from_le_bytes(prefix) % ((1<<53)-2)
}
impl World {
    pub fn hover() -> Self {
        Self::Hover {
            board: Board {
                mass_kg: 0.2,
                height_m: 0.,
                speed_m_s: 0.,
            },
            target_m: 1.,
        }
    }
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        Ok(self.prepare()?.0)
    }
    fn prepare(&self) -> Result<(Snapshot, Option<Prepared>), String> {
        let mut predictor = None;
        let s = match self {
            Self::Hinge {
                body,
                start,
                wind_nm,
                target_rad,
            } => {
                body.validate(*start)?;
                let parameters = |p:&Pendulum|[p.mass_kg,p.length_m,p.damping,p.gravity];
                Snapshot {
                    schema: Schema {
                        identity: "Laboratory/hinge".into(),
                        revision: physics_revision(parameters(body),parameters(&Pendulum::default())),
                        inputs: vec![
                            Channel::real("angle", "rad", -1e6, 1e6),
                            Channel::real("rate", "rad/s", -1e6, 1e6),
                            Channel::real("target", "rad", -100., 100.),
                            Channel::real("wind", "N·m", -10., 10.),
                        ],
                        outputs: vec![Channel::real("torque", "N·m", -0.5, 0.5)],
                    },
                    values: vec![
                        Some(start.angle),
                        Some(start.rate),
                        Some(*target_rad),
                        Some(*wind_nm),
                    ],
                }
            }
            Self::Hover { board, target_m } => {
                if !board.mass_kg.is_finite() || board.mass_kg <= 0. {
                    return Err("Invalid board mass".into());
                }
                Snapshot {
                    schema: Schema {
                        identity: "Laboratory/floating-board".into(),
                        revision: physics_revision([board.mass_kg],[0.2]),
                        inputs: vec![
                            Channel::real("height", "m", -1e6, 1e6),
                            Channel::real("speed", "m/s", -1e6, 1e6),
                            Channel::real("target", "m", -1000., 1000.),
                        ],
                        outputs: vec![Channel::real("force", "N", 0., 4.)],
                    },
                    values: vec![Some(board.height_m), Some(board.speed_m_s), Some(*target_m)],
                }
            }
            Self::Selection(s) => s.clone(),
            Self::Physical(plant) => plant.snapshot()?,
            Self::Prediction {
                start,
                ordinary,
                transition,
            } => {
                start.validate()?;
                let schema = &start.schema;
                let machine = transition.prepare()?;
                if ordinary.len() != schema.outputs.len()
                    || !ordinary
                        .iter()
                        .zip(&schema.outputs)
                        .all(|(&x, c)| c.accepts(x))
                    || start.values.iter().any(Option::is_none)
                    || machine.shape()
                        != (schema.inputs.len() + ordinary.len(), schema.inputs.len())
                {
                    return Err("Transition must map all observations followed by all ordinary actions to the next observations".into());
                }
                predictor = Some(machine);
                start.clone()
            }
        };
        s.validate()?;
        Ok((s, predictor))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Objective {
    pub port: usize,
    pub target: f64,
    pub effort: f64,
    pub terminal: f64,
    pub horizon: u32,
    /// Absolute initial-state variation on the scored port.
    pub jitter: f64,
    /// Optional independent scorer. Input order is [previous state..., effective
    /// actions..., settled state..., end seconds, terminal flag]. It returns
    /// [loss in 0..=1, all hard constraints satisfied (0 or 1)]. Recurrent
    /// memory resets with each trial. This replaces the quadratic score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<Box<Model>>,
}
impl Default for Objective {
    fn default() -> Self {
        Self {
            port: 0,
            target: 0.,
            effort: 0.001,
            terminal: 1.,
            horizon: 100,
            jitter: 0.15,
            measure: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Problem {
    pub world: World,
    pub binding: Binding,
    pub goal: Objective,
}

struct TrialParts {
    snapshot: Snapshot,
    predictor: Option<Prepared>,
    measure: Option<Prepared>,
}

impl Problem {
    pub fn validate(&self) -> Result<Snapshot, String> {
        Ok(self.prepare()?.snapshot)
    }
    fn prepare(&self) -> Result<TrialParts, String> {
        let (s, predictor) = self.world.prepare()?;
        self.binding.validate(&s.schema)?;
        let g = &self.goal;
        if g.port >= s.schema.inputs.len()
            || !s.schema.inputs[g.port].accepts(g.target)
            || !(1..=10000).contains(&g.horizon)
            || ![g.effort, g.terminal, g.jitter]
                .iter()
                .all(|x| x.is_finite() && *x >= 0.)
        {
            return Err("Check the target channel, value, weights and horizon".into());
        }
        if matches!(&self.world, World::Selection(_)) {
            return Err("A selection is a still observation. Attach a transition model or use demonstrations".into());
        }
        if matches!(&self.world, World::Physical(plant) if g.port >= 2*plant.dimensions()) {
            return Err("Use position or rate for the physical target and jitter".into());
        }
        if g.measure.is_none()
            && matches!(self.world, World::Hinge { .. } | World::Hover { .. })
            && g.port >= 2
        {
            return Err("Score position or speed. A fixed target or weather input does not respond to actions".into());
        }
        let measure = g
            .measure
            .as_ref()
            .map(|model| model.prepare())
            .transpose()?;
        if let Some(m) = &measure
            && (m.shape() != (2 * s.schema.inputs.len() + s.schema.outputs.len() + 2, 2)
                || m.requirements()
                    .period_ns
                    .is_some_and(|t| t != self.binding.period_ns))
        {
            return Err(
                "Match the objective to the full transition, time, endpoint and two outputs".into(),
            );
        }
        if predictor
            .as_ref()
            .and_then(|m| m.requirements().period_ns)
            .is_some_and(|t| t != self.binding.period_ns)
        {
            return Err("Transition interval does not match the binding".into());
        }
        if !self.binding.hold_ns.is_multiple_of(self.binding.period_ns)
            || self.binding.period_ns > 1_000_000_000
        {
            return Err("Simulation holds must be whole decision intervals. Choose an interval up to one second".into());
        }
        Ok(TrialParts {
            snapshot: s,
            predictor,
            measure,
        })
    }
    /// Reserve complete episodes with two independent budgets. Solver work
    /// counts physical substeps. Policy work counts inference at decision
    /// boundaries, including the baseline, all perturbations and frozen exams.
    pub fn search_cost(
        &self,
        config: &Config,
        resume: Option<&Checkpoint>,
        epochs: u32,
    ) -> Result<u64, String> {
        let episodes = config.search_steps(resume, epochs)?;
        let steps = self.charge(episodes)?;
        config.admit_decisions(
            self.binding.senses.len(),
            self.binding.outputs,
            episodes * u64::from(self.goal.horizon),
        )?;
        Ok(steps)
    }

    pub fn charge(&self, episodes: u64) -> Result<u64, String> {
        let TrialParts {
            predictor, measure, ..
        } = self.prepare()?;
        let substeps = if predictor.is_some() {
            1
        } else {
            self.binding.period_ns.div_ceil(1_000_000)
        };
        let steps = episodes
            .checked_mul(self.goal.horizon as u64)
            .and_then(|n| n.checked_mul(substeps))
            // A prepared boundary can split one integration step per episode.
            .and_then(|n| match &self.world {
                World::Physical(plant) => n.checked_add(episodes.checked_mul(plant.splits())?),
                _ => Some(n),
            })
            .filter(|&n| (1..=100_000_000).contains(&n))
            .ok_or("Reserve 1 to 100 million simulation steps per dispatch")?;
        if let World::Physical(plant) = &self.world
            && steps
                .saturating_mul(plant.work_units() as u64)
                .saturating_add(episodes.saturating_mul(plant.transfer_work()))
                > 100_000_000
        {
            return Err("Use smaller blocks for this many motion axes".into());
        }
        let work = predictor
            .iter()
            .chain(&measure)
            .map(|m| m.requirements().work as u64)
            .sum::<u64>();
        if (steps / substeps).saturating_mul(work) > 32_000_000_000 {
            return Err(
                "Transition or objective exceeds this simulation budget. Use shorter blocks".into(),
            );
        }
        Ok(steps)
    }
}

#[derive(Clone)]
enum System {
    Swing(Pendulum),
    Float(f64),
    Physical(Box<motion::Solver>),
    Model(Box<Prepared>),
}
#[derive(Clone)]
struct Measurement {
    machine: Prepared,
    input: Vec<f64>,
}
#[derive(Clone)]
pub struct Simulation {
    schema: Schema,
    start: Vec<f64>,
    state: Vec<f64>,
    next: Vec<f64>,
    ordinary: Vec<f64>,
    scratch: Vec<f64>,
    system: System,
    measure: Option<Box<Measurement>>,
    period: u64,
    at: u64,
}

impl Simulation {
    pub fn new(p: &Problem, variation: Option<(u64, Split)>) -> Result<Self, String> {
        let TrialParts {
            snapshot: snap,
            predictor,
            measure,
        } = p.prepare()?;
        let (system, ordinary) = match &p.world {
            World::Hinge { body, .. } => (System::Swing(*body), vec![0.]),
            World::Hover { board, .. } => (System::Float(board.mass_kg), vec![0.]),
            World::Physical(plant) => (
                System::Physical(Box::new(motion::Solver::new(plant)?)),
                vec![0.; plant.actions()],
            ),
            World::Prediction { ordinary, .. } => (
                System::Model(Box::new(predictor.ok_or("Missing transition model")?)),
                ordinary.clone(),
            ),
            World::Selection(_) => return Err("No simulated dynamics for this snapshot".into()),
        };
        let state = snap
            .values
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("Missing simulation inputs")?;
        let scratch = vec![0.; state.len() + ordinary.len()];
        let mut sim = Self {
            schema: snap.schema,
            start: state.clone(),
            next: state.clone(),
            state,
            ordinary,
            scratch,
            system,
            measure: measure.map(|machine| {
                Box::new(Measurement {
                    input: Vec::with_capacity(machine.shape().0),
                    machine,
                })
            }),
            at: 0,
            period: p.binding.period_ns,
        };
        sim.restart(&p.goal, variation)?;
        Ok(sim)
    }

    /// A fresh episode shares only the compiled model and its buffers. Neither
    /// the previous controls nor a recurrent predictor's state survive reset.
    pub(super) fn restart(
        &mut self,
        goal: &Objective,
        variation: Option<(u64, Split)>,
    ) -> Result<(), String> {
        self.at = 0;
        self.state.copy_from_slice(&self.start);
        self.release()?;
        if let System::Model(model) = &mut self.system {
            model.reset();
        }
        if let Some(m) = &mut self.measure {
            m.machine.reset();
        }
        if let Some((seed, split)) = variation {
            let unit = ((seed >> 11) as f64) * (1. / 9007199254740992.);
            // Stress starts are 1.5 to 2 times the declared nominal jitter.
            // Setting jitter to zero deliberately requests a fixed start.
            let noise = if split == Split::Stress {
                if unit < 0.5 { -1.5 - unit } else { 1. + unit }
            } else {
                2. * unit - 1.
            };
            let i = goal.port;
            let c = &self.schema.inputs[i];
            let x = self.start[i] + noise * goal.jitter;
            if !x.is_finite() {
                return Err("Initial-state variation overflow".into());
            }
            let x = x.clamp(c.min, c.max);
            self.state[i] = if c.kind == super::Kind::Real {
                x
            } else {
                x.round()
            };
            if !c.accepts(self.state[i]) {
                return Err("Invalid perturbed start".into());
            }
        }
        if let System::Physical(solver) = &mut self.system {
            solver.reset(&mut self.state)?;
        }
        Ok(())
    }
    pub fn now(&self) -> u64 {
        self.at
    }
    /// A physical reset at the current settled boundary. Keep the decision
    /// clock monotonic and withdraw the old level without recreating the owner.
    pub(crate) fn reset_hinge_state(&mut self) -> Result<(), String> {
        if !matches!(&self.system, System::Swing(_)) {
            return Err("Only a hinge can use this reset".into());
        }
        self.state.copy_from_slice(&self.start);
        self.release()
    }
    pub fn state(&self) -> &[f64] {
        &self.state
    }
    pub fn levels(&self) -> &[f64] {
        &self.scratch[self.state.len()..]
    }
    /// This boundary belongs to the already resolved offer. Late or
    /// duplicate deliveries cannot turn into a second action on resume.
    pub fn submit_motion(&mut self, at_ns: u64, revision: u64, cue: motion::Cue) -> Result<(), String> {
        if at_ns != self.at || revision != self.schema.revision {
            return Err("Motion offer or clock changed".into());
        }
        match &mut self.system {
            System::Physical(s) => s.submit_motion(cue, self.at, &self.state),
            _ => Err("This world has no motion owner".into()),
        }
    }

    /// Manual takeover preserves instantaneous momentum, while clearing
    /// the queued path and any remaining feedback setpoint.
    pub fn release_motion(&mut self, selection: usize) -> Result<(), String> {
        match &mut self.system {
            System::Physical(s) => s.release_motion(selection),
            _ => Err("This world has no motion owner".into()),
        }
    }

    pub fn motion_report(&self, selection: usize) -> Option<motion::MotionReport> {
        match &self.system {
            System::Physical(s) => s.motion_report(selection),
            _ => None,
        }
    }

    pub fn advance(&mut self) -> Result<(), String> {
        self.advance_until(&|| false)
    }
    pub(super) fn advance_until(&mut self, stop: &dyn Fn() -> bool) -> Result<(), String> {
        let end = self
            .at
            .checked_add(self.period)
            .ok_or("Simulation clock overflow")?;
        let n = self.state.len();
        let mut left = self.period;
        self.next.copy_from_slice(&self.state);
        match &mut self.system {
            System::Swing(body) => {
                let mut m = Motion {
                    angle: self.state[0],
                    rate: self.state[1],
                };
                let action = self.scratch[n] + self.state[3];
                while left > 0 {
                    let dt = left.min(1_000_000);
                    body.step(&mut m, action, dt)?;
                    left -= dt;
                }
                self.next[0] = m.angle;
                self.next[1] = m.rate;
            }
            System::Float(mass) => {
                let mut board = Board {
                    mass_kg: *mass,
                    height_m: self.state[0],
                    speed_m_s: self.state[1],
                };
                while left > 0 {
                    let dt = left.min(1_000_000);
                    board.step(self.scratch[n], dt)?;
                    left -= dt;
                }
                self.next[0] = board.height_m;
                self.next[1] = board.speed_m_s;
            }
            System::Physical(solver) => {
                let applied = &mut self.scratch[n..];
                solver.advance(
                    &mut self.next,
                    applied,
                    self.at,
                    end,
                    &self.schema.inputs,
                    stop,
                )?;
                // An average of bounded levels can round just outside the interval.
                for (x, limit) in applied.iter_mut().zip(&self.schema.outputs) {
                    *x = x.clamp(limit.min, limit.max);
                }
            }
            System::Model(m) => {
                self.scratch[..n].copy_from_slice(&self.state);
                m.infer(&self.scratch, &mut self.next)?;
            }
        }
        if !self
            .next
            .iter()
            .zip(&self.schema.inputs)
            .all(|(&v, c)| c.accepts(v))
        {
            if let System::Model(m) = &mut self.system {
                m.rollback();
            }
            return Err("State left the environment's bounds".into());
        }
        std::mem::swap(&mut self.state, &mut self.next);
        self.at = end;
        Ok(())
    }
}

impl Feature for Simulation {
    fn schema(&self) -> Result<Schema, String> {
        Ok(self.schema.clone())
    }
    fn identity(&self) -> Option<&str> {
        Some(&self.schema.identity)
    }
    fn stamp(&self) -> Option<u64> {
        Some(self.schema.revision)
    }
    fn read(&self, i: usize) -> Option<f64> {
        self.state.get(i).copied()
    }
    fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        if commands.windows(2).any(|w| w[0].port >= w[1].port)
            || !commands.iter().all(|c| {
                self.schema
                    .outputs
                    .get(c.port)
                    .is_some_and(|x| x.accepts(c.value))
            })
        {
            return Err("Simulation refused the command batch".into());
        }
        self.release()?;
        for c in commands {
            self.scratch[self.state.len() + c.port] = c.value;
        }
        if let System::Physical(solver) = &mut self.system {
            solver.write(&self.scratch[self.state.len()..], &self.state);
        }
        Ok(())
    }
    fn release(&mut self) -> Result<(), String> {
        if let System::Physical(solver) = &mut self.system {
            solver.release();
        }
        self.scratch[self.state.len()..].copy_from_slice(&self.ordinary);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    /// Decision boundary and model coordinates before decoding or clamping.
    pub at_ns: u64,
    pub input: Vec<f64>,
    pub output: Vec<f64>,
    /// End of the interval. The state and ordinary branch are both sampled
    /// here. Action records the levels that actually governed the interval.
    pub at: u64,
    pub state: Vec<f64>,
    pub ordinary: Vec<f64>,
    pub action: Vec<f64>,
    pub decision: Decision,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub frames: Vec<Frame>,
    pub score: f64,
    pub ordinary: f64,
    pub decisions: u32,
    pub applied: u32,
    pub predicted: bool,
    #[serde(default)]
    pub violations: u32,
    #[serde(default)]
    pub first_violation_ns: Option<u64>,
    #[serde(default)]
    pub ordinary_violations: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<motion::Stats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinary_motion: Option<motion::Stats>,
}

pub(super) fn penalty(
    sim: &mut Simulation,
    g: &Objective,
    terminal: bool,
) -> Result<(f64, bool), String> {
    if let Some(measure) = &mut sim.measure {
        let x = &mut measure.input;
        x.clear();
        // The integration step swaps state and next only on success.
        x.extend_from_slice(&sim.next);
        x.extend_from_slice(&sim.scratch[sim.state.len()..]);
        x.extend_from_slice(&sim.state);
        x.push(sim.at as f64 * 1e-9);
        x.push(f64::from(u8::from(terminal)));
        let mut y = [0.; 2];
        measure.machine.infer(x, &mut y)?;
        if !(0.0..=1.0).contains(&y[0]) || !(y[1] == 0. || y[1] == 1.) {
            return Err(
                "Objective must return a loss in 0..=1 and a Boolean feasibility flag".into(),
            );
        }
        // Every failed check costs more than an entire feasible trajectory.
        // The caller also reports these separately from the numerical score.
        let failure = y[1] == 0.;
        let cost = if failure {
            f64::from(g.horizon) + 1.
        } else {
            0.
        };
        return Ok((cost + y[0], failure));
    }
    let distance = sim.state[g.port] - g.target;
    let control = sim
        .levels()
        .iter()
        .zip(&sim.ordinary)
        .map(|(x, b)| (x - b).powi(2))
        .sum::<f64>();
    Ok((
        distance * distance * (if terminal { 1. + g.terminal } else { 1. }) + g.effort * control,
        false,
    ))
}

/// A search may execute thousands of counterfactual trials. Prepare the world
/// once and reuse the dense policy for all starts in the same population member.
/// Cloning the saved weights avoids relying on object addresses for identity.
pub struct Runner<'a> {
    problem: &'a Problem,
    sim: Simulation,
    cached: Option<(Model, Controller)>,
}

impl<'a> Runner<'a> {
    pub fn new(problem: &'a Problem) -> Result<Self, String> {
        let sim = Simulation::new(problem, None)?;
        Ok(Self {
            problem,
            sim,
            cached: None,
        })
    }

    pub fn score(
        &mut self,
        model: &Model,
        seed: u64,
        split: Split,
        stop: impl Fn() -> bool,
    ) -> Result<f64, String> {
        self.sim.restart(&self.problem.goal, Some((seed, split)))?;
        let mut standalone;
        let controller = if let Some(parts) = model.dense_parts() {
            model.shape()?;
            if !self
                .cached
                .as_ref()
                .is_some_and(|(prior, _)| prior.dense_parts() == Some(parts))
            {
                let controller = Controller::attach(
                    &self.sim.schema,
                    &self.problem.binding,
                    model,
                    &self.sim,
                    Mode::Live,
                )?;
                self.cached = Some((model.clone(), controller));
            }
            let (_, controller) = self.cached.as_mut().ok_or("Policy preparation failed")?;
            controller.reset_trial();
            controller
        } else {
            standalone = Controller::attach(
                &self.sim.schema,
                &self.problem.binding,
                model,
                &self.sim,
                Mode::Live,
            )?;
            &mut standalone
        };
        run_episode(
            self.problem,
            &mut self.sim,
            controller,
            false,
            |_, _, _| Ok(()),
            |_, _| {},
            stop,
        )
        .map(|r| r.score)
    }
}

/// Search and comparison use exactly the same decoder, limits and integration
/// path. The passive branch gets its own predictor memory and no policy.
pub fn rollout(
    p: &Problem,
    model: &Model,
    start: Option<(u64, Split)>,
    compare: bool,
    sample: impl FnMut(&Controller, &Simulation, Decision) -> Result<(), String>,
    stop: impl Fn() -> bool,
) -> Result<Comparison, String> {
    p.charge(if compare { 2 } else { 1 })?;
    let mut sim = Simulation::new(p, start)?;
    let mut c = Controller::attach(&sim.schema, &p.binding, model, &sim, Mode::Live)?;
    c.reserve_decisions(u64::from(p.goal.horizon))?;
    run_episode(p, &mut sim, &mut c, compare, sample, |_, _| {}, stop)
}

fn run_episode<D: drive::Driver>(
    p: &Problem,
    sim: &mut Simulation,
    c: &mut D,
    compare: bool,
    mut before: impl FnMut(&D, &Simulation, Decision) -> Result<(), String>,
    mut after: impl FnMut(&D, &Simulation),
    stop: impl Fn() -> bool,
) -> Result<Comparison, String> {
    let mut ordinary = compare.then(|| sim.clone());
    if let Some(Simulation { system: System::Physical(solver), .. }) = &mut ordinary {
        solver.passive();
    }
    let mut result = Comparison {
        frames: Vec::with_capacity(if compare {
            p.goal.horizon.min(121) as usize
        } else {
            0
        }),
        score: 0.,
        ordinary: 0.,
        decisions: 0,
        applied: 0,
        predicted: matches!(&p.world, World::Prediction { .. }),
        violations: 0,
        first_violation_ns: None,
        ordinary_violations: 0,
        motion: None,
        ordinary_motion: None,
    };
    let horizon = p.goal.horizon;
    let stride = horizon.div_ceil(120);
    let outcome = (|| -> Result<(), String> {
        for i in 0..horizon {
            if stop() {
                return Err("Simulation cancelled".into());
            }
            let now = sim.now();
            let decision = c.decide(sim, now, &stop)?;
            before(c, sim, decision)?;
            result.decisions += 1;
            if decision == Decision::Applied {
                result.applied += 1;
            }
            sim.advance_until(&stop)?;
            after(c, sim);
            let (cost, failed) = penalty(sim, &p.goal, i + 1 == horizon)?;
            result.score -= cost;
            if failed {
                result.violations += 1;
                result.first_violation_ns.get_or_insert(sim.now());
            }
            if let Some(base) = &mut ordinary {
                base.advance_until(&stop)?;
                let (cost, failed) = penalty(base, &p.goal, i + 1 == horizon)?;
                result.ordinary -= cost;
                result.ordinary_violations += u32::from(failed);
                if i % stride == 0 || i + 1 == horizon {
                    result.frames.push(Frame {
                        at_ns: now,
                        input: c.seen().to_vec(),
                        output: c.said().to_vec(),
                        at: sim.now(),
                        state: sim.state.clone(),
                        ordinary: base.state.clone(),
                        action: sim.levels().to_vec(),
                        decision,
                    });
                }
            }
            if !result.score.is_finite() || !result.ordinary.is_finite() {
                return Err("Simulation score overflow".into());
            }
        }
        Ok(())
    })();
    // Release after a decoder failure, a failed observation callback or a
    // cancellation too. Partial episodes cannot become training labels.
    c.withdraw(sim)?;
    outcome?;
    if compare && let System::Physical(s) = &sim.system {
        result.motion = Some(s.evidence()?);
    }
    if let Some(System::Physical(s)) = ordinary.as_ref().map(|s| &s.system) {
        result.ordinary_motion = Some(s.evidence()?);
    }
    result.score /= f64::from(horizon);
    result.ordinary /= f64::from(horizon);
    Ok(result)
}

/// Capture each pre-action observation and the teacher's model-space output,
/// including its gate for intentional Pass and release decisions.
pub fn teach(
    p: &Problem,
    teacher: &Model,
    episodes: u32,
    seed: u64,
    stop: impl Fn() -> bool,
) -> Result<Vec<Example>, String> {
    capture(p, teacher, episodes, seed, false, stop)
}

/// Learn a transition model in owner coordinates. A Pass can leave a previous
/// action in effect. A saturated command must teach the applied value.
pub fn transitions(
    p: &Problem,
    teacher: &Model,
    episodes: u32,
    seed: u64,
    stop: impl Fn() -> bool,
) -> Result<Vec<Example>, String> {
    capture(p, teacher, episodes, seed, true, stop)
}

fn capture(
    p: &Problem,
    teacher: &Model,
    episodes: u32,
    seed: u64,
    dynamics: bool,
    stop: impl Fn() -> bool,
) -> Result<Vec<Example>, String> {
    p.charge(episodes.into())?;
    let mut sim = Simulation::new(p, None)?;
    let width = if dynamics {
        if sim.scratch.len() > 4096 {
            return Err(
                "Select at most 4096 combined state and action inputs for transition fitting"
                    .into(),
            );
        }
        sim.scratch.len() + sim.state.len()
    } else {
        p.binding.senses.len() + p.binding.outputs
    };
    let count = u64::from(episodes) * u64::from(p.goal.horizon);
    if count > 4_000_000 / (width as u64) || count > 1 << 20 {
        return Err("Use smaller teacher batches".into());
    }
    let mut c = Controller::attach(&sim.schema, &p.binding, teacher, &sim, Mode::Live)?;
    c.reserve_decisions(count)?;
    let mut rows = Vec::with_capacity(count as usize);
    for i in 0..episodes {
        let id = seed.checked_add(i.into()).ok_or("Episode overflow")?;
        let hash = crate::geist::digest(&id.to_le_bytes());
        let random = u64::from_le_bytes(hash[..8].try_into().map_err(|_| "Seed width")?);
        sim.restart(&p.goal, Some((random, Split::Train)))?;
        c.reset_trial();
        run_episode(
            p,
            &mut sim,
            &mut c,
            false,
            |_, _, _| Ok(()),
            |c, sim| {
                let (input, target) = if dynamics {
                    // advance() swaps buffers. next is the preceding settled
                    // state while levels remain the actual applied action.
                    let mut input = Vec::with_capacity(sim.scratch.len());
                    input.extend_from_slice(&sim.next);
                    input.extend_from_slice(sim.levels());
                    (input, sim.state.clone())
                } else {
                    (c.input().to_vec(), c.output().to_vec())
                };
                rows.push(Example {
                    episode: id,
                    input,
                    target,
                });
            },
            &stop,
        )?;
    }
    Ok(rows)
}

#[cfg(test)]
mod tests;
