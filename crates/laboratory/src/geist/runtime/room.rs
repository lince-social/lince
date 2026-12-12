//! Two damped hinges and a board under one Master. The policy is authorized
//! to read the two axes and entry events, and to act on the left and the
//! driver only. The right axis receives only the external event stream.

mod goal;
mod lamp;

use super::{
    Access, Command, Decision, Effect, Host, Limits, MS, Motion, Pendulum, Policy, Reading, Reason,
    Receipt, Rights, Welcome, Window, decode, encode, motion::Axis,
};
pub use lamp::{Handover, greeting};
use lamp::{Lamp, Signal};
use lince_kernel::{DomainId, Master, PortId, SECOND, Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const INTERVAL: u64 = 20 * MS;
// In 60 seconds a 20 ms cadence takes 3001 samples. The fastest
// firmware contributes under 1200 additional edges, plus up to 512 edits
// and their expiries and at most nine edges per 800 ms greeting.
const CAPACITY: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Will {
    Ordinary,
    Welcome,
    Shy,
    Playful,
    Careful,
    Communicating,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Enter(u64),
    Exit(u64),
    RightImpulse(f64),
    Power(bool),
    LensGlow {
        duration_ns: u64,
    },
    FirmwarePeriod(u64),
    /// The local operator takes the driver, canceling any active pattern.
    ManualDriver {
        high: bool,
        duration_ns: u64,
    },
    Quiet,
    Release,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisitPlan {
    pub model: Pendulum,
    pub left: Motion,
    pub right: Motion,
    pub events: Vec<(u64, Event)>,
    pub end_ns: u64,
    pub handover: Handover,
}

impl VisitPlan {
    pub fn for_will(will: Will) -> Self {
        let mut events = vec![(2700 * MS, Event::Enter(8)), (3150 * MS, Event::Enter(9))];
        let mut end_ns = 4500 * MS;
        if !matches!(will, Will::Welcome | Will::Ordinary) {
            end_ns = 11 * SECOND;
            events.insert(0, (100 * MS, Event::RightImpulse(0.2)));
            events.extend([(4 * SECOND, Event::Exit(8)), (4100 * MS, Event::Exit(9))]);
        }
        Self {
            model: Pendulum::default(),
            left: Motion::default(),
            right: Motion::default(),
            events,
            end_ns,
            handover: Handover::Immediate,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        self.model.validate(self.left)?;
        self.model.validate(self.right)?;
        if self.end_ns > 60 * SECOND
            || !self.end_ns.is_multiple_of(MS)
            || self.events.len() > 512
            || self.events.windows(2).any(|w| w[0].0 > w[1].0)
            || self.events.iter().any(|&(at, event)| {
                at > self.end_ns
                    || !at.is_multiple_of(MS)
                    || match event {
                        Event::RightImpulse(j) => !j.is_finite() || j.abs() > 10.0,
                        Event::LensGlow { duration_ns }
                        | Event::ManualDriver { duration_ns, .. } => {
                            duration_ns == 0
                                || duration_ns > 60 * SECOND
                                || !duration_ns.is_multiple_of(MS)
                        }
                        Event::FirmwarePeriod(p) => {
                            p <= 100 * MS || p > 60 * SECOND || !p.is_multiple_of(MS)
                        }
                        _ => false,
                    }
            })
        {
            return Err("invalid visit events or duration");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub at_ns: u64,
    pub left: Motion,
    pub right: Motion,
    pub firmware: bool,
    pub delivered: bool,
    pub current_a: f64,
    pub visible: bool,
    #[serde(default)]
    pub matched_cycles: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub impulses: u32,
    pub energy_j: f64,
    pub driver_rises_ns: Vec<u64>,
    pub override_edges: Vec<(u64, bool)>,
    pub log: Vec<Receipt>,
    pub samples: Vec<Sample>,
    pub plan: VisitPlan,
    pub will: Will,
    pub evaluations: u32,
    /// The immediate handoff on a manual unplug is a separate observation
    /// at the same instant as the last committed sample.
    pub released: Option<Sample>,
    /// At zero an unplug may precede the initial communication point.
    #[serde(default)]
    pub release_before_start: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub left: Motion,
    pub right: Motion,
    pub synchronous: bool,
    pub matched_cycles: u32,
    pub work_j: f64,
    pub visit: Visit,
}

impl Visit {
    pub fn offer(&self) -> Rights {
        access(self.will).rights
    }

    /// Recompute feedback from the same external inputs, with no controller.
    pub fn ordinary(&self) -> Result<Room, &'static str> {
        VisitTrial::with_plan(Will::Ordinary, self.plan.clone())?.finish()
    }

    /// Replay the accepted decisions independently of the original policy.
    pub fn replay(&self) -> Result<Room, &'static str> {
        if self.log.len() > CAPACITY || self.log.windows(2).any(|r| r[0].at_ns > r[1].at_ns) {
            return Err("incomplete or out-of-order capture");
        }
        let mut trial = VisitTrial::with_plan(self.will, self.plan.clone())?;
        trial.playback = Some(self.log.clone());
        trial.schedule_release(self);
        let room = trial.finish()?;
        if room.visit.samples != self.samples
            || room.visit.override_edges != self.override_edges
            || room.visit.log != self.log
            || room.visit.released != self.released
            || room.visit.release_before_start != self.release_before_start
            || room.visit.driver_rises_ns != self.driver_rises_ns
            || room.visit.impulses != self.impulses
            || room.visit.energy_j != self.energy_j
        {
            return Err("replay diverged");
        }
        Ok(room)
    }

    pub fn first_difference(&self, other: &Visit) -> Option<u64> {
        let mut a = self.samples.iter().peekable();
        let mut b = other.samples.iter().peekable();
        while let (Some(left), Some(right)) = (a.peek(), b.peek()) {
            if left.at_ns < right.at_ns {
                a.next();
            } else if right.at_ns < left.at_ns {
                b.next();
            } else if left != right {
                return Some(left.at_ns);
            } else {
                a.next();
                b.next();
            }
        }
        None
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Synchrony {
    previous: Option<(u64, Motion, Motion)>,
    left: Option<u64>,
    right: Option<u64>,
    pairs: u32,
}

impl Synchrony {
    fn update(&mut self, at: u64, left: Motion, right: Motion) {
        let Some((time, a, b)) = self.previous.replace((at, left, right)) else {
            return;
        };
        let crossing = |a: Motion, b: Motion| {
            (a.angle < 0.0 && b.angle >= 0.0 && b.rate > 0.001).then(|| {
                time + ((at - time) as f64 * (-a.angle) / (b.angle - a.angle)).round() as u64
            })
        };
        if let Some(t) = crossing(a, left) {
            self.left = Some(t);
        }
        if let Some(t) = crossing(b, right) {
            self.right = Some(t);
        }
        match (self.left, self.right) {
            (Some(l), Some(r)) => {
                self.pairs = if l.abs_diff(r) <= 50 * MS {
                    self.pairs + 1
                } else {
                    0
                };
                self.left = None;
                self.right = None;
            }
            (Some(t), None) | (None, Some(t)) if at - t > 50 * MS => {
                self.pairs = 0;
                self.left = None;
                self.right = None;
            }
            _ => {}
        }
    }

    fn cycles(&self) -> u32 {
        self.pairs.saturating_sub(1)
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Memory {
    host: Host,
    present: BTreeSet<u64>,
    next_event: usize,
    sync: Synchrony,
    announced: bool,
    torque: Option<(f64, u64)>,
    impulse_work: f64,
    prior_work: f64,
    trace: Visit,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    memory: Memory,
    left: Motion,
    right: Motion,
    signal: Signal,
}

pub struct VisitTrial {
    clock: Master,
    left: Axis,
    right: Axis,
    driver: DomainId,
    memory: Memory,
    playback: Option<Vec<Receipt>>,
    replayed: usize,
    release_at: Option<u64>,
}

fn access(will: Will) -> Access {
    // These are stable aliases for a private, in-process trial. No external
    // tickets from this deterministic fixture are ever exposed for acceptance.
    Access {
        trial: 1,
        branch: 1,
        reset: 1,
        binding: 1 + will as u64,
        grant: 1,
        membership: 1,
        actor: 1,
        delegator: 2,
        reads: crate::geist::digest(b"room/v1:entry,exit,left,right,driver"),
        rights: Rights::READ.with(match will {
            Will::Ordinary => Rights::NONE,
            Will::Shy | Will::Playful => Rights::PUSH,
            Will::Welcome => Rights::PUSH.with(Rights::DRIVER),
            Will::Careful => Rights::PUSH.with(Rights::TORQUE),
            Will::Communicating => Rights::PUSH.with(Rights::TORQUE).with(Rights::DRIVER),
        }),
    }
}

impl VisitTrial {
    pub fn new(will: Will) -> Result<Self, &'static str> {
        Self::with_plan(will, VisitPlan::for_will(will))
    }

    pub fn with_plan(will: Will, plan: VisitPlan) -> Result<Self, &'static str> {
        plan.validate()?;
        let host = Host::new(access(will), Limits::default()).map_err(|_| "room grant")?;
        let (left, right) = (plan.left, plan.right);
        let points = (plan.end_ns / INTERVAL) as usize + plan.events.len() + 1;
        let trace = Visit {
            impulses: 0,
            energy_j: 0.0,
            driver_rises_ns: Vec::with_capacity(128),
            override_edges: Vec::with_capacity(64),
            log: Vec::with_capacity(points + 1),
            samples: Vec::with_capacity((points + 64).min(CAPACITY)),
            plan,
            will,
            evaluations: 0,
            released: None,
            release_before_start: false,
        };
        let memory = Memory {
            host,
            present: BTreeSet::new(),
            next_event: 0,
            sync: Synchrony::default(),
            announced: false,
            torque: None,
            impulse_work: 0.0,
            prior_work: 0.0,
            trace,
        };
        Self::from_state(Saved {
            memory,
            left,
            right,
            signal: Signal::default(),
        })
    }

    fn from_state(mut s: Saved) -> Result<Self, &'static str> {
        let plan = &s.memory.trace.plan;
        let mut clock = Master::at(s.signal.at);
        let left = Axis::add(
            &mut clock,
            plan.model,
            s.left,
            MS,
            None,
            s.memory.prior_work,
        )?;
        let right = Axis::add(&mut clock, plan.model, s.right, MS, None, 0.0)?;
        s.memory.prior_work = 0.0;
        if let Some((nm, _)) = s.memory.torque {
            left.torque(&mut clock, nm)?;
        }
        let driver = clock.add(Box::new(Lamp::new(s.signal)));
        Ok(Self {
            clock,
            left,
            right,
            driver,
            memory: s.memory,
            playback: None,
            replayed: 0,
            release_at: None,
        })
    }

    pub fn now(&self) -> u64 {
        self.clock.now()
    }
    pub fn trace(&self) -> &Visit {
        &self.memory.trace
    }
    fn read(&self, port: PortId) -> Value {
        self.clock
            .domain(self.driver)
            .and_then(|d| d.output(port))
            .expect("known signal port")
    }
    fn flag(&self, port: PortId) -> bool {
        self.read(port) == Value::Bool(true)
    }

    pub fn sample(&self) -> Sample {
        Sample {
            at_ns: self.now(),
            left: self.left.motion(&self.clock),
            right: self.right.motion(&self.clock),
            firmware: self.flag(lamp::FIRMWARE),
            delivered: self.flag(lamp::DELIVERED),
            current_a: self.read(lamp::CURRENT).as_real().expect("current port"),
            visible: self.flag(lamp::VISIBLE),
            matched_cycles: self.memory.sync.cycles(),
        }
    }

    fn schedule_release(&mut self, trace: &Visit) {
        if trace.release_before_start {
            self.release();
        } else {
            self.release_at = trace.released.map(|s| s.at_ns);
        }
    }

    pub fn release(&mut self) {
        if self.memory.trace.released.is_some() {
            return;
        }
        let high = self.flag(lamp::DELIVERED);
        self.cancel_owner();
        let after = self.sample();
        if !high && after.delivered {
            self.memory.trace.driver_rises_ns.push(after.at_ns);
        }
        self.memory.trace.release_before_start = self.memory.trace.samples.is_empty();
        self.memory.trace.released = Some(after);
    }

    fn cancel_owner(&mut self) {
        self.memory.host.release(self.now());
        self.memory.torque = None;
        self.left
            .torque(&mut self.clock, 0.0)
            .expect("fixed torque port");
        self.clock
            .set_input(self.driver, lamp::CONTROL, Value::Int(lamp::RELEASE))
            .expect("fixed release command");
    }

    fn record(&mut self) -> Result<(), &'static str> {
        let s = self.sample();
        let edge = self.flag(lamp::EDGE);
        let trace = &mut self.memory.trace;
        if trace.samples.len() >= CAPACITY {
            return Err("sample capture full");
        }
        let previous = match (trace.samples.last(), trace.released.as_ref()) {
            (Some(old), Some(release)) if release.at_ns >= old.at_ns => Some(release),
            (old, _) => old,
        };
        if s.delivered && previous.is_none_or(|old| !old.delivered) {
            trace.driver_rises_ns.push(s.at_ns);
        }
        if edge {
            trace.override_edges.push((s.at_ns, s.delivered));
        }
        trace.samples.push(s);
        Ok(())
    }

    fn observation(&self, entered: bool, last_exit: bool, pushed: bool) -> crate::geist::Digest {
        let now = self.now();
        let s = self.sample();
        let mut hash = blake3::Hasher::new();
        hash.update(&[
            u8::from(entered),
            u8::from(last_exit),
            u8::from(pushed),
            u8::from(s.firmware),
            u8::from(s.delivered),
            u8::from(self.flag(lamp::BUSY)),
        ]);
        hash.update(&s.matched_cycles.to_le_bytes());
        for &(at, event) in self.memory.trace.plan.events[..self.memory.next_event]
            .iter()
            .rev()
        {
            if at != now {
                break;
            }
            match event {
                Event::Enter(id) | Event::Exit(id) => {
                    hash.update(&[u8::from(matches!(event, Event::Enter(_)))]);
                    hash.update(&id.to_le_bytes());
                }
                _ => {}
            }
        }
        hash.update(&now.to_le_bytes());
        for x in [s.left.angle, s.left.rate, s.right.angle, s.right.rate] {
            hash.update(&x.to_le_bytes());
        }
        hash.update(&(self.memory.present.len() as u64).to_le_bytes());
        hash.update(
            &self
                .memory
                .host
                .last_push_ns()
                .unwrap_or(u64::MAX)
                .to_le_bytes(),
        );
        *hash.finalize().as_bytes()
    }

    fn issue(
        &mut self,
        decision: Decision<Command>,
        observation: crate::geist::Digest,
    ) -> Result<(), &'static str> {
        let now = self.now();
        let s = self.sample();
        let m = &mut self.memory;
        if m.trace.log.len() >= CAPACITY {
            return Err("action capture full");
        }
        let current = m.host.access();
        let event = m
            .host
            .next_event()
            .map_err(|_| "event sequence exhausted")?;
        let window = Window::local(now).map_err(|_| "clock exhausted")?;
        let r = m
            .host
            .ask(event, observation, window, current)
            .map_err(|_| "room offer refused")?;
        let receipt = m
            .host
            .answer(
                r.reply(decision),
                current.actor,
                current,
                now,
                0,
                |proposed| {
                    let mut effect = Effect::default();
                    match proposed {
                        Decision::Apply(Command::Impulse(j)) => {
                            effect.natural = s.left.rate;
                            effect.effective = j;
                            effect.work_j = self
                                .left
                                .impulse(&mut self.clock, j)
                                .map_err(|_| Reason::Invalid)?;
                            effect.measurement = Some(self.left.motion(&self.clock).rate);
                            m.trace.impulses += 1;
                            m.trace.energy_j += effect.work_j;
                            m.impulse_work += effect.work_j.abs();
                        }
                        Decision::Apply(Command::Torque { nm, duration_ns }) => {
                            self.left
                                .torque(&mut self.clock, nm)
                                .map_err(|_| Reason::Invalid)?;
                            m.torque = Some((nm, now + duration_ns));
                            effect.effective = nm;
                        }
                        Decision::Apply(Command::Greet) => {
                            let code = match m.trace.plan.handover {
                                Handover::Immediate => lamp::START,
                                Handover::Low => lamp::LOW,
                            };
                            self.clock
                                .set_input(self.driver, lamp::CONTROL, Value::Int(code))
                                .map_err(|_| Reason::Busy)?;
                            effect.natural = f64::from(u8::from(s.firmware));
                            effect.effective = 1.0;
                            effect.measurement = self
                                .clock
                                .domain(self.driver)
                                .and_then(|d| d.output(lamp::CURRENT))
                                .and_then(Value::as_real);
                            m.announced = true;
                        }
                        Decision::Release => {
                            self.left
                                .torque(&mut self.clock, 0.0)
                                .map_err(|_| Reason::Invalid)?;
                            m.torque = None;
                            self.clock
                                .set_input(self.driver, lamp::CONTROL, Value::Int(lamp::RELEASE))
                                .map_err(|_| Reason::Invalid)?;
                        }
                        Decision::Pass => {}
                        _ => return Err(Reason::Forbidden),
                    }
                    Ok(effect)
                },
            )
            .map_err(|_| "room request lost")?;
        m.trace.log.push(receipt);
        Ok(())
    }

    fn decide(&mut self, entered: bool, last_exit: bool, pushed: bool) -> Result<(), &'static str> {
        let now = self.now();
        let will = self.memory.trace.will;
        if !match will {
            Will::Ordinary => false,
            Will::Welcome => entered,
            Will::Shy => last_exit,
            Will::Playful => pushed,
            Will::Careful | Will::Communicating => now.is_multiple_of(INTERVAL),
        } {
            return Ok(());
        }
        let s = self.sample();
        let observation = self.observation(entered, last_exit, pushed);
        let decision = match will {
            Will::Welcome if entered => {
                let reading = Reading {
                    entered,
                    at_ns: now,
                    last_push_ns: self.memory.host.last_push_ns(),
                };
                if let Decision::Apply(j) = Welcome.decide(&reading, &mut ())? {
                    self.issue(Decision::Apply(Command::Impulse(j.0)), observation)?;
                }
                if self.flag(lamp::BUSY) {
                    Decision::Pass
                } else {
                    Decision::Apply(Command::Greet)
                }
            }
            Will::Shy if last_exit => Decision::Apply(Command::Impulse(0.2)),
            Will::Playful if pushed => {
                let j = (s.right.rate - s.left.rate) * self.memory.trace.plan.model.inertia();
                if j == 0.0 {
                    Decision::Pass
                } else {
                    Decision::Apply(Command::Impulse(j.clamp(-0.2, 0.2)))
                }
            }
            Will::Careful | Will::Communicating if now.is_multiple_of(INTERVAL) => {
                if will == Will::Communicating
                    && !self.memory.announced
                    && self.memory.sync.cycles() >= 3
                {
                    self.issue(Decision::Apply(Command::Greet), observation)?;
                }
                let error = s.right.angle - s.left.angle;
                let rate = s.right.rate - s.left.rate;
                if error.abs() < 0.0001 && rate.abs() < 0.0003 {
                    Decision::Pass
                } else if pushed && error.abs() < 0.0001 {
                    let j = rate * self.memory.trace.plan.model.inertia();
                    Decision::Apply(Command::Impulse(j.clamp(-0.2, 0.2)))
                } else {
                    Decision::Apply(Command::Torque {
                        nm: (10.0 * error + 4.0 * rate).clamp(-0.5, 0.5),
                        duration_ns: INTERVAL,
                    })
                }
            }
            _ => return Ok(()),
        };
        self.memory.trace.evaluations += 1;
        self.issue(decision, observation)
    }

    fn point(&mut self) -> Result<(), &'static str> {
        let now = self.now();
        if self.memory.torque.is_some_and(|(_, end)| now >= end) {
            self.memory.torque = None;
            self.left.torque(&mut self.clock, 0.0)?;
        }
        let (mut entered, mut last_exit, mut impulse) = (false, false, 0.0);
        while let Some(&(at, event)) = self.memory.trace.plan.events.get(self.memory.next_event) {
            if now != at {
                break;
            }
            self.memory.next_event += 1;
            match event {
                Event::Enter(id) => entered |= self.memory.present.insert(id),
                Event::Exit(id) => {
                    last_exit |= self.memory.present.remove(&id) && self.memory.present.is_empty();
                }
                Event::RightImpulse(j) => {
                    self.right.impulse(&mut self.clock, j)?;
                    impulse += j;
                }
                Event::LensGlow { duration_ns } => self
                    .clock
                    .set_input(
                        self.driver,
                        lamp::GLOW,
                        Value::Int((at + duration_ns) as i64),
                    )
                    .map_err(|_| "invalid appearance interval")?,
                Event::ManualDriver { high, duration_ns } => self
                    .clock
                    .set_input(
                        self.driver,
                        if high {
                            lamp::MANUAL_HIGH
                        } else {
                            lamp::MANUAL_LOW
                        },
                        Value::Int((at + duration_ns) as i64),
                    )
                    .map_err(|_| "invalid manual override")?,
                Event::Power(on) => self
                    .clock
                    .set_input(self.driver, lamp::POWER, Value::Bool(on))
                    .map_err(|_| "power refused")?,
                Event::FirmwarePeriod(p) => self
                    .clock
                    .set_input(self.driver, lamp::PERIOD, Value::Int(p as i64))
                    .map_err(|_| "firmware period refused")?,
                Event::Quiet => self
                    .clock
                    .set_input(self.driver, lamp::CONTROL, Value::Int(lamp::QUIET))
                    .map_err(|_| "driver busy")?,
                Event::Release => self.cancel_owner(),
            }
        }
        let pushed = impulse != 0.0;
        let last_exit = last_exit && self.memory.present.is_empty();
        if self.playback.is_some() {
            let observation = self.observation(entered, last_exit, pushed);
            while let Some(r) = self
                .playback
                .as_ref()
                .and_then(|log| log.get(self.replayed))
                .copied()
            {
                if r.at_ns != now {
                    break;
                }
                self.replayed += 1;
                self.issue(r.decision, observation)?;
                if self.memory.trace.log.last() != Some(&r) {
                    return Err("recorded action, observation or effect changed");
                }
            }
        } else if self.memory.host.active() {
            self.decide(entered, last_exit, pushed)?;
        }
        // A discrete impulse changes the rates at the next interval's start.
        // It cannot turn a previous continuous crossing into a fresh one.
        self.memory.sync.previous = Some((
            now,
            self.left.motion(&self.clock),
            self.right.motion(&self.clock),
        ));
        self.record()
    }

    /// A display reads the latest completed solver step. No rounding is
    /// applied to policy deadlines, timer edges or physical durations.
    pub fn display_at(&mut self, requested_ns: u64) -> Result<Sample, &'static str> {
        let point = requested_ns.min(self.memory.trace.plan.end_ns) / MS * MS;
        self.advance_to(point)?;
        Ok(self.sample())
    }

    /// Advancing to a display time never adds a decision or sample. All
    /// boundaries are fixed by the plan, controller cadence and domain timers.
    pub fn advance_to(&mut self, at_ns: u64) -> Result<(), &'static str> {
        if at_ns < self.now() || at_ns > self.memory.trace.plan.end_ns || !at_ns.is_multiple_of(MS)
        {
            return Err("visit boundary must be a valid 1 ms step");
        }
        // An ordinary advance performs no per-tick cloning. On exceptional
        // failure, roll the whole call back from its deterministic, already
        // committed prefix. This includes the host, timers and counters.
        let prior = self.now();
        let log_len = self.memory.trace.log.len();
        let evaluations = self.memory.trace.evaluations;
        let started = !self.memory.trace.samples.is_empty();
        if let Err(error) = self.run_to(at_ns) {
            if self.playback.is_none() {
                *self = Self::prefix(&self.memory.trace, prior, started, log_len, evaluations)?;
            }
            return Err(error);
        }
        Ok(())
    }

    fn run_to(&mut self, at_ns: u64) -> Result<(), &'static str> {
        if self.memory.trace.samples.is_empty() {
            self.point()?;
        }
        if self.release_at == Some(self.now()) {
            self.release();
            self.release_at = None;
        }
        while self.now() < at_ns {
            let mut next = (self.now() / INTERVAL + 1) * INTERVAL;
            if let Some(&(t, _)) = self.memory.trace.plan.events.get(self.memory.next_event) {
                next = next.min(t);
            }
            if let Some(t) = self.clock.domain(self.driver).and_then(|d| d.next_due()) {
                next = next.min(t);
            }
            if let Some((_, end)) = self.memory.torque {
                next = next.min(end);
            }
            if next <= self.now() {
                return Err("invalid event order");
            }
            let boundary = next.min(at_ns).min(self.release_at.unwrap_or(u64::MAX));
            if boundary <= self.now() {
                return Err("unreachable release boundary");
            }
            while self.clock.now() < boundary {
                self.clock.advance_to(self.clock.now() + MS);
                self.left.work(&self.clock)?;
                self.right.work(&self.clock)?;
                self.memory.sync.update(
                    self.clock.now(),
                    self.left.motion(&self.clock),
                    self.right.motion(&self.clock),
                );
            }
            if self.now() == next || self.now() == self.memory.trace.plan.end_ns {
                self.point()?;
            }
            if self.release_at == Some(self.now()) {
                self.release();
                self.release_at = None;
            }
        }
        Ok(())
    }

    /// Restore only a measured prefix. Running the recorded decisions does
    /// not call the policy, recreate pending jobs or grant new authority.
    fn prefix(
        trace: &Visit,
        at: u64,
        started: bool,
        count: usize,
        evaluations: u32,
    ) -> Result<Self, &'static str> {
        let mut trial = Self::with_plan(trace.will, trace.plan.clone())?;
        trial.playback = Some(trace.log[..count].to_vec());
        trial.schedule_release(trace);
        if started {
            trial.run_to(at)?;
        }
        if trial.replayed != count || trial.release_at.is_some() {
            return Err("unreachable saved action or release");
        }
        trial.playback = None;
        trial.replayed = 0;
        trial.memory.trace.evaluations = evaluations;
        Ok(trial)
    }

    pub fn finish(mut self) -> Result<Room, &'static str> {
        self.advance_to(self.memory.trace.plan.end_ns)?;
        if self
            .playback
            .as_ref()
            .is_some_and(|log| self.replayed != log.len())
        {
            return Err("unreachable playback event");
        }
        let work_j = self.memory.impulse_work + self.left.work(&self.clock)?;
        let matched_cycles = self.memory.sync.cycles();
        Ok(Room {
            left: self.left.motion(&self.clock),
            right: self.right.motion(&self.clock),
            synchronous: matched_cycles >= 3,
            matched_cycles,
            work_j,
            visit: self.memory.trace,
        })
    }

    pub fn save(&self) -> Result<Vec<u8>, &'static str> {
        if self.playback.is_some() {
            return Err("cannot fork during playback");
        }
        let snapshot = self
            .clock
            .domain(self.driver)
            .ok_or("driver missing")?
            .get_state();
        let signal = *snapshot
            .state
            .downcast_ref::<Signal>()
            .ok_or("foreign signal")?;
        let mut memory = self.memory.clone();
        memory.prior_work = self.left.work(&self.clock)?;
        encode(
            b"VISIT001",
            &Saved {
                left: self.left.motion(&self.clock),
                right: self.right.motion(&self.clock),
                memory,
                signal,
            },
        )
    }

    pub fn reopen(bytes: &[u8]) -> Result<Self, &'static str> {
        let saved: Saved = decode(b"VISIT001", bytes)?;
        let m = &saved.memory;
        let trace = &m.trace;
        let plan = &trace.plan;
        plan.validate()?;
        let now = saved.signal.at;
        if now > plan.end_ns
            || !now.is_multiple_of(MS)
            || !saved.signal.valid()
            || !m.host.valid_for_restore(Limits::default(), now)
            || m.host.pending().is_some()
            || m.host.access() != access(trace.will)
            || trace.samples.len() > CAPACITY
            || trace.log.len() > CAPACITY
            || trace.samples.last().is_some_and(|s| s.at_ns > now)
            || m.next_event > plan.events.len()
            || m.present.len() > plan.events.len()
            || plan
                .events
                .get(m.next_event)
                .is_some_and(|&(at, _)| at < now)
            || m.sync.previous.is_some_and(|(t, _, _)| t > now)
            || [m.sync.left, m.sync.right]
                .into_iter()
                .flatten()
                .any(|t| t > now)
            || m.sync.pairs > CAPACITY as u32
            || trace.impulses > CAPACITY as u32
            || trace.evaluations > CAPACITY as u32
            || m.torque
                .is_some_and(|(nm, end)| nm.abs() > 0.5 || end <= now || end - now > INTERVAL)
        {
            return Err("incompatible visit snapshot");
        }
        let started = !trace.samples.is_empty();
        if !started && now != 0
            || trace
                .released
                .is_some_and(|s| s.at_ns > now || !s.at_ns.is_multiple_of(MS))
            || trace.evaluations as usize != trace.log.chunk_by(|a, b| a.at_ns == b.at_ns).count()
        {
            return Err("incompatible visit history");
        }
        let mut trial = Self::prefix(trace, now, started, trace.log.len(), trace.evaluations)?;
        let snapshot = trial
            .clock
            .domain(trial.driver)
            .ok_or("driver missing")?
            .get_state();
        trial.memory.prior_work = trial.left.work(&trial.clock)?;
        if trial.memory != *m
            || trial.left.motion(&trial.clock) != saved.left
            || trial.right.motion(&trial.clock) != saved.right
            || snapshot.state.downcast_ref::<Signal>() != Some(&saved.signal)
        {
            return Err("saved visit does not match its measured prefix");
        }
        trial.memory.prior_work = 0.0;
        Ok(trial)
    }
}

pub fn room(will: Will) -> Result<Room, &'static str> {
    VisitTrial::new(will)?.finish()
}

pub fn visit() -> Result<Visit, &'static str> {
    Ok(room(Will::Welcome)?.visit)
}
