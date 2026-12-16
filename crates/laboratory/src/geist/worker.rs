//! One bounded method, with a sealed source, a canonical task and separate results.
//! Candidate code has no access to the Desk, private branch or provider credentials.
use std::io::{Read, Write};
use std::time::Instant;

use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use lince_worker::{
    Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome as Exit, Request,
    Requirement, SealedBlob,
};
use serde::{Deserialize, Serialize};

use super::goals::{
    self, Action, Capability, Cost, Draft, Experiment, Freedom, Method, Offer, Outcome, Product,
    Session, Ticket,
};
use super::runtime::{VisitPlan, Will};
use super::{Digest, digest, encode, engineering, learning, scenarios, site, wind};

pub mod admission;

pub const NAME: &str = "laboratory.geist/1";
pub const METHOD: lince_worker::Method = lince_worker::Method {
    name: NAME,
    run: evaluate,
};
const SOURCE_LIMIT: usize = 16 << 20;
const RESPONSE_LIMIT: usize = 32 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Subject {
    Room {
        will: Will,
        plan: VisitPlan,
    },
    Wind,
    WindTrial(wind::Proposal),
    Clock,
    Engineering,
    Assembly(Box<engineering::Assembly>),
    Learn(learning::Study),
    Lesson(learning::teaching::Lesson),
    Rule {
        stiffness: f64,
        damping: f64,
        sense_wind: bool,
    },
    Epoch(learning::Study),
    Household(Box<site::Study>),
    Site(Box<site::Study>),
    Area,
    Bridge,
    Chair,
    Tank,
}

struct Profile {
    role: &'static str,
    goal: Outcome,
    method: Method,
    product: Product,
    actions: &'static [Action],
}

impl Subject {
    pub fn room(will: Will) -> Self {
        Self::Room {
            will,
            plan: VisitPlan::for_will(will),
        }
    }

    fn profile(&self) -> Profile {
        use Action::*;
        use Method::*;
        use Product::*;
        use learning::Study;
        let (role, goal, method, product, actions): (_, _, _, _, &'static [Action]) = match self {
            Self::Room { will, .. } => (
                "room",
                match will {
                    Will::Careful | Will::Communicating => Outcome::Synchronize,
                    _ => Outcome::Welcome,
                },
                Direct,
                Binding,
                match will {
                    Will::Ordinary => &[],
                    Will::Welcome => &[Impulse, Light],
                    Will::Shy | Will::Playful => &[Impulse],
                    Will::Careful => &[Torque, Impulse],
                    Will::Communicating => &[Torque, Impulse, Light],
                },
            ),
            Self::Wind | Self::WindTrial(_) => (
                "bob",
                Outcome::StableBob,
                if matches!(self, Self::Wind) {
                    Search
                } else {
                    Direct
                },
                Comparison,
                &[Torque, Redesign],
            ),
            Self::Clock => (
                "clock",
                Outcome::WorkingClock,
                Direct,
                Comparison,
                &[Redesign],
            ),
            Self::Engineering | Self::Assembly(_) => (
                "assembly",
                Outcome::Inspect,
                Direct,
                Design,
                &[Drive, Move, Redesign],
            ),
            Self::Household(_) => (
                "occupied hillside",
                Outcome::House,
                Search,
                Design,
                &[
                    Harvest, Transfer, Build, Impulse, Light, Move, Torque, Override, Redesign,
                ],
            ),
            Self::Lesson(_) => ("hinge", Outcome::Swing, Demonstrate, Weights, &[Torque]),
            Self::Rule { .. } => ("bob", Outcome::StableBob, Direct, Karma, &[Torque]),
            Self::Epoch(study) | Self::Learn(study) => match study {
                Study::Wind => ("bob", Outcome::StableBob, FitFormula, Karma, &[Torque]),
                Study::Forecast { .. } => ("particle", Outcome::Forecast, Predict, Comparison, &[]),
                Study::Bell => ("bell", Outcome::Strike, Predict, Planner, &[Impulse]),
                Study::Demonstrate { .. } => {
                    ("hinge", Outcome::Swing, Demonstrate, Sequence, &[Torque])
                }
                Study::Swing { reinforcement, .. } => (
                    "hinge",
                    Outcome::Swing,
                    if *reinforcement {
                        Reinforce
                    } else {
                        Demonstrate
                    },
                    Weights,
                    &[Torque],
                ),
                Study::Resume { .. } => ("hinge", Outcome::Swing, Tune, Weights, &[Torque]),
                Study::Replay { artifact, .. } if learning::package::is_wind(artifact) => {
                    ("bob", Outcome::StableBob, Direct, Comparison, &[Torque])
                }
                Study::Replay { .. } => ("hinge", Outcome::Swing, Direct, Comparison, &[Torque]),
                Study::ImportExample | Study::Import { .. } => {
                    ("hinge", Outcome::Swing, Import, Weights, &[Torque])
                }
            },
            Self::Site(input) => (
                "grove",
                Outcome::House,
                Search,
                Design,
                if input.mode == site::Mode::Supernatural {
                    &[Harvest, Transfer, Build, Override]
                } else {
                    &[Harvest, Transfer, Build]
                },
            ),
            Self::Area => (
                "area",
                Outcome::Inspect,
                Direct,
                Comparison,
                &[Lift, Override, Transfer],
            ),
            Self::Bridge => ("stones", Outcome::Crossing, Search, Sequence, &[Move]),
            Self::Chair => (
                "chair",
                Outcome::Stability,
                Search,
                Comparison,
                &[Torque, Move, Redesign, Override],
            ),
            Self::Tank => ("tank", Outcome::Water, Direct, Sequence, &[Pump]),
        };
        Profile {
            role,
            goal,
            method,
            product,
            actions,
        }
    }

    pub fn offer(&self) -> Result<Offer, String> {
        let p = self.profile();
        let (base, _) = super::fingerprint(self, SOURCE_LIMIT as u64)?;
        // Freeze the actual withheld starts before the first update. Every
        // method, optimizer seed and continuation at this horizon shares the
        // same cohort. A changed split must invalidate the old suite identity.
        let horizon = match self {
            Self::Epoch(study) | Self::Learn(study) => match study {
                learning::Study::Swing { epochs, .. } => Some(*epochs),
                learning::Study::Resume { checkpoint } => {
                    Some(learning::training::Trainer::resume(checkpoint)?.settings().0)
                }
                _ => None,
            },
            _ => None,
        };
        let suite = match (self, horizon) {
            (Self::Lesson(lesson), _) => lesson.suite()?,
            (_, Some(epochs)) => {
                let starts = learning::training::final_starts(epochs)?;
                super::fingerprint(&("withheld/hinge/swing", starts), 32_768)?.0
            }
            (_, None) => digest(format!("withheld/{}/1", p.role).as_bytes()),
        };
        let actions = p
            .actions
            .iter()
            .map(|&action| Capability {
                role: p.role.into(),
                version: 1,
                action,
                resource: match (self, action) {
                    (Self::Room { .. }, Action::Impulse | Action::Torque) => "room/left/hinge",
                    (Self::Room { .. }, Action::Light) => "room/board/driver",
                    (Self::Wind | Self::WindTrial(_) | Self::Rule { .. }, Action::Torque) => {
                        "bob/hinge"
                    }
                    (Self::Wind | Self::WindTrial(_), Action::Redesign) => "bob/assembly",
                    (Self::Area, Action::Transfer) => "area/ledger",
                    (Self::Site(_) | Self::Household(_), Action::Transfer) => "site/ledger",
                    _ => "simulation",
                }
                .into(),
            })
            .collect();
        Ok(Offer {
            base,
            roles: [(p.role.into(), base)].into(),
            actions,
            observations: digest(format!("observations/{}/1", p.role).as_bytes()),
            supported: match self {
                Self::Wind => [Method::Search, Method::Tune, Method::Direct].into(),
                Self::WindTrial(_) => [Method::Tune, Method::Direct].into(),
                _ => [p.method].into(),
            },
            evaluator: digest(format!("fixed-observer/{:?}/2", p.goal).as_bytes()),
            suite,
            ceiling: goals::Budget::default(),
        })
    }

    fn seed(&self) -> Result<u64, String> {
        match self {
            Self::Lesson(l) => Ok(l.seed),
            Self::Epoch(study) | Self::Learn(study) => study.seed(),
            _ => Ok(7),
        }
    }

    pub fn draft(&self) -> Draft {
        let p = self.profile();
        Draft {
            outcome: Some(p.goal),
            targets: vec![],
            freedom: Freedom::AllOffered,
            methods: [p.method].into(),
            products: [p.product].into(),
            budget: goals::Budget::default(),
            // An unreadable envelope can be inspected as a draft. Resolution
            // always reports its actual error before a grant or reservation.
            seed: self.seed().unwrap_or(7),
        }
    }

    pub fn resolve(&self, draft: Draft) -> Result<Experiment, String> {
        let p = self.profile();
        if let Self::Epoch(study) = self
            && !matches!(
                study,
                learning::Study::Swing { .. } | learning::Study::Resume { .. }
            )
        {
            return Err("choose a training method or checkpoint".into());
        }
        if draft.outcome != Some(p.goal)
            || (!matches!(self, Self::Wind | Self::WindTrial(_))
                && (draft.methods != [p.method].into() || draft.products != [p.product].into()))
            || draft.seed != self.seed()?
        {
            return Err("select a compatible subject, method and result before running".into());
        }
        if let Self::Room { plan, .. } = self {
            plan.validate()?;
            if plan.end_ns == 0 {
                return Err("choose a positive room duration".into());
            }
        }
        if let Self::Assembly(assembly) = self {
            assembly.validate()?;
        }
        if let Self::Learn(learning::Study::Swing { epochs, .. })
        | Self::Epoch(learning::Study::Swing { epochs, .. }) = self
            && !(1..=20).contains(epochs)
        {
            return Err("choose 1 to 20 epochs".into());
        }
        if let Self::Lesson(l) = self {
            l.validate()?;
        }
        if let Self::Rule {
            stiffness, damping, ..
        } = self
            && (!(0.0..=20.0).contains(stiffness) || !(0.0..=20.0).contains(damping))
        {
            return Err("Use gains between 0 and 20".into());
        }
        if draft.targets.len() > 128
            || draft
                .targets
                .iter()
                .try_fold(0usize, |acc, t| acc.checked_add(t.knots.len()))
                .is_none_or(|n| n > 4096)
        {
            return Err("too many room trajectories or knots".into());
        }
        for target in &draft.targets {
            let Self::Room { plan, .. } = self else {
                return Err("drawn angle traces require a room hinge".into());
            };
            if target.frame != goals::Frame::Gravity
                || target.unit != goals::Unit::Radian
                || target.through_ns > plan.end_ns
                || target
                    .knots
                    .iter()
                    .map(|k| k.0)
                    .chain([target.through_ns])
                    .any(|ns| {
                        !ns.is_multiple_of(20_000_000)
                            && ns != plan.end_ns
                            && plan.events.binary_search_by_key(&ns, |e| e.0).is_err()
                    })
            {
                return Err(
                    "use gravity-referenced radians at room samples (20 ms, committed events or the final instant)"
                        .into(),
                );
            }
        }
        let task = Experiment::resolve(draft, self.offer()?)?;
        if matches!(self, Self::Wind | Self::WindTrial(_)) {
            self.campaign(&task)?;
        } else if task
            .offer()
            .actions
            .iter()
            .any(|op| !task.allowed(op, task.offer()))
        {
            return Err("this method requires a withheld action. Select a compatible policy or observation only".into());
        }
        Ok(task)
    }

    pub(super) fn campaign(&self, task: &Experiment) -> Result<wind::Campaign, String> {
        let pair = match self {
            Self::Wind => None,
            Self::WindTrial(pair) => Some(*pair),
            _ => return Err("not a wind task".into()),
        };
        wind::Campaign::resolve(task, pair)
    }

    /// Admission and preview both use the effective grant. A restricted experiment
    /// need only fund the branches it can actually run.
    pub fn cost(&self, task: &Experiment) -> Result<Cost, String> {
        let mut cost = self.reservation();
        let one = matches!(self, Self::Epoch(_));
        match self {
            Self::Wind | Self::WindTrial(_) => cost.steps = self.campaign(task)?.steps(),
            Self::Epoch(study) | Self::Learn(study) => match study {
                learning::Study::Swing {
                    epochs,
                    reinforcement,
                    ..
                } => {
                    cost.steps =
                        learning::training::reservation_steps(*epochs, *reinforcement, one);
                }
                learning::Study::Resume { checkpoint } => {
                    cost.steps =
                        learning::training::Trainer::resume(checkpoint)?.reservation_steps(one);
                }
                _ => {}
            },
            _ => {}
        }
        Ok(cost)
    }

    pub fn reservation(&self) -> Cost {
        let steps = match self {
            Self::Room { plan, .. } => plan.end_ns.saturating_div(1_000_000).saturating_mul(8),
            Self::Learn(study) => {
                use learning::Study;
                match study {
                    Study::Swing {
                        epochs,
                        reinforcement,
                        ..
                    } => learning::training::reservation_steps(*epochs, *reinforcement, false),
                    Study::Resume { .. } => 103_000_000,
                    Study::Replay { .. } => 45_000,
                    Study::Demonstrate { .. } => 80_000,
                    Study::Wind => 510_000,
                    Study::ImportExample | Study::Import { .. } => 0,
                    Study::Forecast { .. } => 10_000,
                    Study::Bell => 3_000_000,
                }
            }
            Self::Epoch(_) => 11_620_000,
            Self::Lesson(_) => learning::teaching::MAX_STEPS,
            Self::Rule { .. } => 45_000,
            Self::Wind | Self::WindTrial(_) => wind::Campaign::maximum_steps(),
            Self::Tank => 12,
            Self::Engineering | Self::Assembly(_) => engineering::STEPS,
            Self::Clock => 76_000,
            Self::Site(s) => s.brief.max_nodes.clamp(1, 500_000) as u64,
            Self::Household(_) | Self::Chair | Self::Bridge => 20_000_000,
            Self::Area => 1_000_000,
        };
        Cost {
            steps,
            wall_ms: if matches!(self, Self::Learn(_) | Self::Epoch(_) | Self::Lesson(_)) {
                600_000
            } else {
                60_000
            },
            bytes: Limits::LABORATORY.memory,
            calls: 0,
            material_g: if matches!(self, Self::Site(_) | Self::Household(_)) {
                2_000_000_000
            } else {
                0
            },
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputData {
    pub subject: Subject,
    pub draft: Draft,
    pub ticket: Ticket,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Evidence {
    Room(Box<scenarios::Comparison>),
    Area(super::runtime::AreaEvidence),
    Wind(wind::Comparison),
    Clock(wind::Clock),
    Engineering(engineering::Inspection),
    Learning(learning::Report),
    Site(Box<site::Report>),
    Household(Box<scenarios::Household>),
    Chair(Box<scenarios::chair::Comparison>),
    Bridge(Box<scenarios::bridge::Comparison>),
    Tank(Vec<scenarios::Tank>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub ticket: Ticket,
    pub source: Digest,
    pub feasible: bool,
    pub summary: String,
    pub steps: u64,
    /// Mutually exclusive private alternatives share a source. The largest
    /// draw is reserved once for the trial. Only a selected design is kept.
    pub material_g: u64,
    pub evidence: Evidence,
    // Host-local integrity marker. Never take the worker's word for this value.
    // A deserialized report is inert until decoded from the launcher or reopened
    // through the branch's pinned product digests.
    #[serde(skip)]
    original: Option<Digest>,
}

impl Report {
    pub(super) fn pin(&mut self) -> Result<(), String> {
        self.original = Some(super::fingerprint(self, RESPONSE_LIMIT as u64)?.0);
        Ok(())
    }

    pub(super) fn verify_origin(&self) -> Result<(), String> {
        if self.original != Some(super::fingerprint(self, RESPONSE_LIMIT as u64)?.0) {
            return Err("report changed after the worker returned".into());
        }
        Ok(())
    }
}

pub fn run(input: &InputData, stop: impl Fn() -> bool) -> Result<Report, String> {
    let mut report = run_from(input, stop, None, input.draft.budget.material_g)?;
    report.pin()?;
    Ok(report)
}

fn run_from(
    input: &InputData,
    stop: impl Fn() -> bool,
    restart: Option<&[u8]>,
    material_limit: u64,
) -> Result<Report, String> {
    if material_limit > input.draft.budget.material_g {
        return Err("invalid material ceiling".into());
    }
    if restart.is_some() && !matches!(input.subject, Subject::Room { .. } | Subject::Household(_)) {
        return Err("visit checkpoint supplied for another owner".into());
    }
    let task = input.subject.resolve(input.draft.clone())?;
    if input.ticket.task != task.id()?
        || input.ticket.trial == 0
        || input.ticket.trial > input.draft.budget.trials
    {
        return Err("wrong experiment or trial".into());
    }
    let reservation = input.subject.cost(&task)?;
    if reservation.steps > input.draft.budget.steps {
        return Err("step limit".into());
    }
    if reservation.bytes > input.draft.budget.bytes
        || (reservation.material_g > 0 && material_limit == 0)
    {
        return Err("memory or material limit".into());
    }
    if stop() {
        return Err("cancelled before dispatch".into());
    }
    let (feasible, summary, steps, evidence) = match &input.subject {
        Subject::Room { will, plan } => {
            let mut c = scenarios::compare_from(*will, plan.clone(), restart)?;
            let traced = c.track(&input.draft.targets);
            let room = &c.actual;
            let visit = &room.visit;
            let goal = room.goal_met();
            // Two axes in each of actual, checkpoint recovery, replay and ordinary.
            let steps = 8 * (plan.end_ns / 1_000_000);
            (
                goal && traced && c.replay_equal && c.checkpoint_equal,
                format!(
                    "{will:?} · {} pushes · {} flash edges · {:.5} J · {} matched cycles",
                    visit.impulses,
                    visit.override_edges.len(),
                    room.work_j,
                    room.matched_cycles
                ),
                steps,
                Evidence::Room(Box::new(c)),
            )
        }
        Subject::Wind | Subject::WindTrial(_) => {
            let c = input.subject.campaign(&task)?.run(&stop)?;
            (
                !c.frontier.is_empty(),
                format!(
                    "{} wind branches · {} on the feasible frontier",
                    c.candidates.len(),
                    c.frontier.len()
                ),
                c.simulated_steps,
                Evidence::Wind(c),
            )
        }
        Subject::Clock => {
            let c = wind::clock(false)?;
            let n = c.simulated_steps;
            (
                c.working,
                format!(
                    "Clock · {} periods · {:.4} s drift",
                    c.periods.len(),
                    c.drift_s
                ),
                n,
                Evidence::Clock(c),
            )
        }
        Subject::Engineering | Subject::Assembly(_) => {
            let default = engineering::Assembly::default();
            let assembly = if let Subject::Assembly(a) = &input.subject {
                a.as_ref()
            } else {
                &default
            };
            let e = engineering::inspect_trial(assembly, Some(input.ticket.task), &stop)?;
            let electrical=e.operating_point.as_ref().map_or_else(
                ||"No process supplied. Sheet only.".to_owned(),
                |point|format!("{:.3} Ω · {:.2} aF · reference {}",
                    point.response.series_ohm,point.response.shunt_f*1e18,
                    if point.verified() {"matched"} else {"unverified"}));
            (
                e.shoulder_residual < 1e-7 && e.return_error_m <= 1e-9 && e.copper_delta_ohm > 0.
                    && e.fit.as_ref().is_none_or(|fit|fit.holds_under_assumptions)
                    && e.operating_point.as_ref().is_none_or(|point|point.verified()),
                format!(
                    "Arm residual {:.3e} · copper change {:.6} Ω · nominal strip {:.2} Ω · {electrical}",
                    e.shoulder_residual, e.copper_delta_ohm, e.strip_ohm
                ),
                engineering::STEPS,
                Evidence::Engineering(e),
            )
        }
        Subject::Household(s) => {
            let h = scenarios::household_from(s, &stop, restart, material_limit)?;
            (
                h.feasible,
                format!(
                    "Furnished hillside · {} imports · {} pushes · clock {} · chair {}",
                    h.inventory.len(),
                    h.visit.actual.visit.impulses,
                    h.clock.working,
                    h.chair.feasible
                ),
                h.steps,
                Evidence::Household(Box::new(h)),
            )
        }
        Subject::Epoch(s) => {
            use learning::{Study, training::Trainer};
            let trainer = match s {
                Study::Swing {
                    seed,
                    epochs,
                    reinforcement,
                } => Trainer::new(*seed, *epochs, *reinforcement)?,
                Study::Resume { checkpoint } => Trainer::resume(checkpoint)?,
                _ => return Err("not a training study".into()),
            };
            let r = trainer.run_epochs(1, &stop)?;
            (
                r.feasible,
                r.summary.clone(),
                r.simulated_steps,
                Evidence::Learning(r),
            )
        }
        Subject::Lesson(lesson) => {
            let r = learning::teaching::teach(lesson, &stop)?;
            (
                r.feasible,
                r.summary.clone(),
                r.simulated_steps,
                Evidence::Learning(r),
            )
        }
        Subject::Rule {
            stiffness,
            damping,
            sense_wind,
        } => {
            let r = learning::karma::edit(*stiffness, *damping, *sense_wind)?;
            (
                r.feasible,
                r.summary.clone(),
                r.simulated_steps,
                Evidence::Learning(r),
            )
        }
        Subject::Learn(s) => {
            let r = learning::run(s.clone(), &stop)?;
            (
                r.feasible,
                r.summary.clone(),
                r.simulated_steps,
                Evidence::Learning(r),
            )
        }
        Subject::Site(s) => {
            let r = site::run_budgeted(s, &stop, material_limit)?;
            (
                !r.alternatives.is_empty(),
                format!(
                    "Hillside · {} alternatives · {} rejected · {} unresolved",
                    r.alternatives.len(),
                    r.rejected.len(),
                    r.unresolved.len()
                ),
                r.expanded as u64,
                Evidence::Site(Box::new(r)),
            )
        }
        Subject::Area => {
            let a = super::runtime::area_trial()?;
            (
                a.feasible,
                a.summary.clone(),
                a.simulated_steps,
                Evidence::Area(a),
            )
        }
        Subject::Bridge => {
            let b = scenarios::bridge::compare()?;
            (
                b.feasible,
                b.summary.clone(),
                b.simulated_steps,
                Evidence::Bridge(Box::new(b)),
            )
        }
        Subject::Chair => {
            let c = scenarios::chair::compare()?;
            (
                c.feasible,
                c.summary.clone(),
                c.simulated_steps,
                Evidence::Chair(Box::new(c)),
            )
        }
        Subject::Tank => {
            let t = scenarios::waiting()?;
            (
                t[0].feasible && t[0].cost < t[1].cost && !t[3].feasible && t[5].feasible,
                format!(
                    "Tank · wait for rain · {} L with rain · {} L after backup pumping",
                    t[0].at_90_l, t[5].at_90_l
                ),
                12,
                Evidence::Tank(t),
            )
        }
    };
    if steps > input.draft.budget.steps || steps > reservation.steps {
        return Err("step limit".into());
    }
    let material_g = match &evidence {
        Evidence::Site(s) => s
            .alternatives
            .iter()
            .try_fold(0u64, |peak, p| p.ledger.drawn_g().map(|v| peak.max(v)))?,
        Evidence::Household(h) => h
            .site
            .alternatives
            .iter()
            .try_fold(h.ledger.drawn_g()?, |peak, p| {
                p.ledger.drawn_g().map(|v| peak.max(v))
            })?,
        _ => 0,
    };
    if material_g > material_limit {
        return Err("material limit".into());
    }
    Ok(Report {
        original: None,
        material_g,
        ticket: input.ticket,
        source: task.offer().base,
        feasible,
        summary,
        steps,
        evidence,
    })
}

// Ordinary inputs remain canonical JSON. A restart appends the original raw
// owner snapshot without expanding its bytes into decimal JSON a second time.
// The sealed descriptor digest covers both the request and the entire snapshot.
const ENVELOPE: &[u8; 8] = b"GEIST-B1";

fn request_bytes(
    input: &InputData,
    restart: Option<&[u8]>,
    material_g: u64,
) -> Result<Vec<u8>, String> {
    let bytes = encode(input)?;
    if restart.is_none() && !matches!(input.subject, Subject::Site(_) | Subject::Household(_)) {
        return Ok(bytes);
    }
    let visit = restart.unwrap_or_default();
    let len = u32::try_from(bytes.len()).map_err(|_| "invalid trial length")?;
    let size = 20usize
        .checked_add(bytes.len())
        .and_then(|n| n.checked_add(visit.len()))
        .filter(|&n| n <= SOURCE_LIMIT)
        .ok_or("trial exceeds source limit")?;
    let mut frame = Vec::with_capacity(size);
    frame.extend_from_slice(ENVELOPE);
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&material_g.to_le_bytes());
    frame.extend_from_slice(&bytes);
    frame.extend_from_slice(visit);
    Ok(frame)
}

fn split_request(bytes: &[u8]) -> Result<(InputData, Option<&[u8]>, u64), String> {
    let Some(frame) = bytes.strip_prefix(ENVELOPE) else {
        let input: InputData = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let material = input.draft.budget.material_g;
        return Ok((input, None, material));
    };
    let (header, rest) = frame.split_at_checked(12).ok_or("truncated trial")?;
    let n = u32::from_le_bytes(header[..4].try_into().map_err(|_| "invalid trial")?) as usize;
    let material = u64::from_le_bytes(
        header[4..]
            .try_into()
            .map_err(|_| "invalid material limit")?,
    );
    let (payload, visit) = rest.split_at_checked(n).ok_or("missing payload")?;
    let input: InputData = serde_json::from_slice(payload).map_err(|e| e.to_string())?;
    if visit.is_empty() && !matches!(input.subject, Subject::Site(_) | Subject::Household(_)) {
        return Err("empty checkpoint".into());
    }
    Ok((input, (!visit.is_empty()).then_some(visit), material))
}

/// Input is authenticated by the launcher's sealed descriptor. The digest binds it to the
/// method parameters. Compression only happens on the cold evidence path.
pub fn evaluate(bytes: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() > SOURCE_LIMIT || parameters != digest(bytes) {
        return Err("invalid sealed experiment".into());
    }
    let (input, restart, material_g) = split_request(bytes)?;
    let report = run_from(&input, || false, restart, material_g)?;
    let result = encode(&report)?;
    if result.len() > RESPONSE_LIMIT {
        return Err("capture too large".into());
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&result).map_err(|e| e.to_string())?;
    let response = encoder.finish().map_err(|e| e.to_string())?;
    if response.len() > lince_worker::child::MAX_ANSWER {
        return Err("worker frame exceeded".into());
    }
    Ok(response)
}

pub fn decode(answer: &[u8], ticket: Ticket, source: Digest) -> Result<Report, String> {
    if answer.len() > lince_worker::child::MAX_ANSWER {
        return Err("invalid worker frame".into());
    }
    let mut bytes = Vec::new();
    let mut decoder = ZlibDecoder::new(answer);
    Read::by_ref(&mut decoder)
        .take(RESPONSE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if decoder.total_in() != answer.len() as u64 {
        return Err("trailing worker payload".into());
    }
    if bytes.len() > RESPONSE_LIMIT {
        return Err("oversized capture".into());
    }
    let mut r: Report = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    r.original = Some(digest(&bytes));
    if r.ticket != ticket || r.source != source {
        return Err("stale worker result".into());
    }
    Ok(r)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Capture {
    pub input: InputData,
    pub report: Report,
    pub elapsed_ms: u64,
    pub enforcement: String,
}

impl Capture {
    /// The deterministic part excludes wall time and host-specific worker measurements.
    pub fn replay(&self) -> Result<bool, String> {
        let mut replayed = run_from(
            &self.input,
            || false,
            self.checkpoint(),
            self.input.draft.budget.material_g,
        )?;
        self.align_replay(&mut replayed)?;
        Ok(encode(&replayed)? == encode(&self.report)?)
    }

    /// Earlier bridges omitted the stream or per-plan removals. Project only
    /// the temporary comparison into the archived format, never the stored
    /// capture or the cost settled by the worker.
    fn align_replay(&self, replayed: &mut Report) -> Result<(), String> {
        if let (Evidence::Bridge(saved), Evidence::Bridge(fresh)) =
            (&self.report.evidence, &mut replayed.evidence)
        {
            if replayed.steps != fresh.simulated_steps {
                return Err("Inconsistent bridge replay cost".into());
            }
            fresh.replay_format(saved);
            replayed.steps = fresh.simulated_steps;
        }
        Ok(())
    }

    /// Run the pinned inputs on a new worker ticket. Return the digest in
    /// the original evidence format only if the recorded observations match.
    pub fn replay_with_worker(
        &self,
        launcher: &Launcher,
        session: &mut Session,
        cancel: &Cancel,
    ) -> Result<Digest, String> {
        let mut fresh = self.redispatch(launcher, session, cancel)?.report;
        self.align_replay(&mut fresh)?;
        let old = super::fingerprint(&self.report.evidence, RESPONSE_LIMIT as u64)?;
        if fresh.source != self.report.source
            || fresh.feasible != self.report.feasible
            || fresh.steps != self.report.steps
            || fresh.material_g != self.report.material_g
            || super::fingerprint(&fresh.evidence, RESPONSE_LIMIT as u64)? != old
        {
            return Err("Replay diverged".into());
        }
        Ok(old.0)
    }

    fn checkpoint(&self) -> Option<&[u8]> {
        match &self.report.evidence {
            Evidence::Room(c) => Some(&c.checkpoint),
            Evidence::Household(h) => Some(&h.visit.checkpoint),
            _ => None,
        }
    }

    /// A fresh worker revalidates the common prefix and actually finishes
    /// the saved room. Other subjects rerun their pinned inputs from rest.
    pub fn redispatch(
        &self,
        launcher: &Launcher,
        session: &mut Session,
        cancel: &Cancel,
    ) -> Result<Capture, String> {
        if self.input.ticket != self.report.ticket || self.input.ticket.task != session.task() {
            return Err("replay belongs to a different session".into());
        }
        dispatch_from(
            launcher,
            session,
            self.input.subject.clone(),
            self.input.draft.clone(),
            cancel,
            self.checkpoint(),
        )
    }
}

/// Blocking host call. Invoke on a coordinator thread. The launcher's cancellation channel
/// can preempt even a model that has stopped cooperating.
pub fn dispatch(
    launcher: &Launcher,
    session: &mut Session,
    subject: Subject,
    draft: Draft,
    cancel: &Cancel,
) -> Result<Capture, String> {
    dispatch_from(launcher, session, subject, draft, cancel, None)
}

fn dispatch_from(
    launcher: &Launcher,
    session: &mut Session,
    subject: Subject,
    draft: Draft,
    cancel: &Cancel,
    restart: Option<&[u8]>,
) -> Result<Capture, String> {
    let experiment = subject.resolve(draft.clone())?;
    if session.task() != experiment.id()? || cancel.is_cancelled() {
        return Err("retired experiment".into());
    }
    let source = experiment.offer().base;
    let method = *draft.methods.first().ok_or("no method selected")?;
    let product = *draft.products.first().ok_or("no output selected")?;
    let mut cost = subject.cost(&experiment)?;
    cost.wall_ms = cost.wall_ms.min(session.remaining().wall_ms);
    if cost.material_g > 0 {
        cost.material_g = cost.material_g.min(session.remaining().material_g);
        if cost.material_g == 0 {
            return Err("material budget exhausted".into());
        }
    }
    if cost.wall_ms == 0 {
        return Err("wall budget exhausted".into());
    }
    let mut block = admission::Block::acquire(launcher, cancel)?;
    let ticket = session.reserve(method, product, cost)?;
    let started = Instant::now();
    let result = (|| {
        if ticket.task != experiment.id()? || cancel.is_cancelled() {
            return Err("retired experiment".into());
        }
        let input = InputData {
            subject,
            draft,
            ticket,
        };
        let bytes = request_bytes(&input, restart, cost.material_g)?;
        if bytes.len() > SOURCE_LIMIT {
            return Err("experiment too large".into());
        }
        let blob = SealedBlob::from_bytes("geist", &bytes).map_err(|e| e.to_string())?;
        let mut limits = admission::LAB;
        limits.wall = limits
            .wall
            .min(std::time::Duration::from_millis(cost.wall_ms));
        let request = Request {
            name: "geist-trial".into(),
            job: Job::Method {
                name: NAME.into(),
                input: 0,
                parameters: digest(&bytes).to_vec(),
            },
            inputs: vec![Input::Sealed(blob)],
            limits,
            readable: Vec::new(),
            requirement: Requirement::LabelTrusted,
        };
        let (r, _) = block.run(request, cancel, &mut Discard);
        let elapsed_ms = started.elapsed().as_millis().try_into().unwrap_or(u64::MAX);
        let enforcement = r
            .enforcement
            .as_ref()
            .map_or_else(|| String::from("not started"), |e| e.trust().words());
        if cancel.is_cancelled() {
            return Err("trial cancelled".into());
        }
        let report = match r.outcome {
            Exit::Completed(JobResult::Method { answer, .. }) => decode(&answer, ticket, source)?,
            Exit::Completed(JobResult::Failed(why)) => return Err(why.to_string()),
            other => return Err(other.words()),
        };
        Ok(Capture {
            input,
            report,
            elapsed_ms,
            enforcement,
        })
    })();
    session.settle(
        ticket,
        result.as_ref().ok().map(|c| Cost {
            steps: c.report.steps,
            wall_ms: c.elapsed_ms,
            calls: 0,
            // Memory is a concurrent ceiling, returned only after the worker has reaped.
            bytes: 0,
            material_g: c.report.material_g,
        }),
    )?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(subject: Subject) -> InputData {
        let draft = subject.draft();
        let task = subject.resolve(draft.clone()).unwrap().id().unwrap();
        InputData {
            subject,
            draft,
            ticket: Ticket {
                task,
                epoch: 0,
                trial: 1,
            },
        }
    }

    #[test]
    fn restart_frame_requires_the_exact_saved_prefix_and_both_lengths() {
        let trial = input(Subject::room(Will::Welcome));
        let original = run(&trial, || false).unwrap();
        let Evidence::Room(room) = &original.evidence else {
            panic!()
        };
        let mut frame = request_bytes(&trial, Some(&room.checkpoint), 0).unwrap();
        for n in [8, 11, 19, 20] {
            assert!(split_request(&frame[..n]).is_err());
        }
        let answer = evaluate(&frame, &digest(&frame)).unwrap();
        let resumed = decode(&answer, trial.ticket, original.source).unwrap();
        resumed.verify_origin().unwrap();
        assert_eq!(encode(&original).unwrap(), encode(&resumed).unwrap());
        *frame.last_mut().unwrap() ^= 1;
        assert!(evaluate(&frame, &digest(&frame)).is_err());
    }

    #[test]
    fn a_smaller_session_ceiling_reaches_the_site_owner_without_changing_the_draft() {
        let trial = input(Subject::Site(Box::default()));
        let frame = request_bytes(&trial, None, 1).unwrap();
        let (same, visit, grams) = split_request(&frame).unwrap();
        assert_eq!(same.ticket, trial.ticket);
        assert_eq!(same.draft.budget, trial.draft.budget);
        assert!(visit.is_none());
        assert_eq!(grams, 1);
        assert_eq!(
            evaluate(&frame, &digest(&frame)).unwrap_err(),
            "material budget exhausted"
        );
        let raised = request_bytes(&trial, None, trial.draft.budget.material_g + 1).unwrap();
        assert!(evaluate(&raised, &digest(&raised)).is_err());
    }

    #[test]
    fn unrelated_or_changed_results_cannot_supply_an_adoption_receipt() {
        let mut report = run(&input(Subject::Tank), || false).unwrap();
        report.verify_origin().unwrap();
        let unpinned: Report = serde_json::from_slice(&encode(&report).unwrap()).unwrap();
        assert!(unpinned.verify_origin().is_err());
        report.summary.push('!');
        assert!(report.verify_origin().is_err());
    }
}
