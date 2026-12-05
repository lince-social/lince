//! Playing sampled clips on occurrences, as one domain of the time and event kernel
//! ([`lince_wire::stepping::Stepping`], stage 044a).
//!
//! - **Instance-local state.** Each occurrence of a character keeps its own clip, the time it
//!   started it, its transition (the clip it is entering, when, and over how long), its blend
//!   weight, its distance from the viewer, its update rate and its pose. Two occurrences of the
//!   same rig and clips play independently: nothing of one is in the other or in the clips.
//! - **Blending.** During a transition the pose is the joint-by-joint normalised blend of the clip
//!   being left (at its own time) and the clip being entered (from the transition's start), with
//!   a smoothstep weight over the occurrence's transition length. Starting a transition while one
//!   is under way completes the first at once. Root motion is not part of these clips: an
//!   occurrence's placement is owned elsewhere, once.
//! - **Update rates (D11.3).** An occurrence updates on the kernel's clock: at [`FULL`] (60 Hz)
//!   while near, at [`REDUCED`] (15 Hz) beyond [`FAR`] metres from the viewer, and back at the full
//!   rate, at once, when it comes within [`NEAR`] metres. Between updates its pose is held.
//! - **Ports.** Per occurrence: `<name>.clip` (an input: the clip to enter, by index),
//!   `<name>.distance` (an input: metres from the viewer), `<name>.blend` (an output: the weight of
//!   the clip being entered, 0 when none is) and `<name>.rate` (an output: updates a second).
//!
//! Playback is a plain walk of the samples; it never enters a solver (D11.2).

use std::fmt;

use lince_wire::stepping::{
    Advanced, Clock, Dim, Port, PortId, SECOND, Snapshot, StateHasher, StepError, Stepping, Time,
    Ty, Value,
};

use super::clip::Sampled;
use crate::math::Quat;
use crate::skin::rig::{Pose, valid_name};

/// The full update rate.
pub const FULL: Clock = Clock::fixed(SECOND / 60);
/// The update rate of a distant occurrence.
pub const REDUCED: Clock = Clock::fixed(SECOND / 15);
/// Beyond this many metres an occurrence goes to the reduced rate.
pub const FAR: f32 = 20.0;
/// Within this many metres it comes back to the full rate (the gap keeps it from flickering).
pub const NEAR: f32 = 15.0;
/// The most occurrences one domain plays.
pub const MAX_OCCURRENCES: usize = 1_024;
/// Ports per occurrence.
pub const PORTS_EACH: usize = 4;

/// A port of an occurrence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Clip,
    Distance,
    Blend,
    Rate,
}

impl Which {
    const fn offset(self) -> usize {
        match self {
            Which::Clip => 0,
            Which::Distance => 1,
            Which::Blend => 2,
            Which::Rate => 3,
        }
    }
}

/// How often an occurrence updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rate {
    Full,
    Reduced,
}

impl Rate {
    pub fn clock(self) -> Clock {
        match self {
            Rate::Full => FULL,
            Rate::Reduced => REDUCED,
        }
    }

    /// Updates a second.
    pub fn hertz(self) -> u64 {
        SECOND.checked_div(self.clock().period).unwrap_or(0)
    }

    /// The rate at `distance` metres, coming from this one.
    pub fn at(self, distance: f32) -> Rate {
        match self {
            Rate::Full if distance > FAR => Rate::Reduced,
            Rate::Reduced if distance < NEAR => Rate::Full,
            same => same,
        }
    }
}

/// A transition into clip `to`, from `start`, over `length`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition {
    pub to: usize,
    pub start: Time,
    pub length: Time,
}

/// One occurrence's state.
#[derive(Clone, Debug, PartialEq)]
pub struct Occurrence {
    pub name: String,
    /// The clip playing (the one being left during a transition).
    pub clip: usize,
    /// When it started.
    pub since: Time,
    pub transition: Option<Transition>,
    /// The length of this occurrence's transitions.
    pub length: Time,
    /// Metres from the viewer.
    pub distance: f32,
    pub rate: Rate,
    /// The last update.
    pub last: Option<Time>,
    /// The next update.
    pub next: Time,
    pub updates: u64,
    /// The weight of the clip being entered; 0 when none is.
    pub blend: f32,
    pub pose: Pose,
}

impl Occurrence {
    /// The clip it plays now or is entering.
    pub fn target(&self) -> usize {
        self.transition.map_or(self.clip, |t| t.to)
    }
}

/// The domain's state, as [`Stepping::get_state`] gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub now: Time,
    pub occurrences: Vec<Occurrence>,
}

/// What the domain refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayError {
    NoClip(usize),
    NoOccurrence(usize),
    TooMany,
    Name,
    /// A clip drives a joint the character lacks.
    Joints {
        clip: usize,
    },
    Distance,
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayError::NoClip(c) => write!(f, "there is no clip {c}"),
            PlayError::NoOccurrence(k) => write!(f, "there is no occurrence {k}"),
            PlayError::TooMany => {
                write!(f, "one domain plays at most {MAX_OCCURRENCES} occurrences")
            }
            PlayError::Name => write!(
                f,
                "an occurrence needs a name of letters, digits, '-' or '_'"
            ),
            PlayError::Joints { clip } => {
                write!(f, "clip {clip} drives a joint the character lacks")
            }
            PlayError::Distance => write!(f, "a distance must be a finite number of metres"),
        }
    }
}

impl std::error::Error for PlayError {}

/// The joint-by-joint normalised blend of two poses: `w` 0 is `a`, 1 is `b`.
pub fn blend(a: &Pose, b: &Pose, w: f32) -> Pose {
    let w = if w.is_finite() {
        w.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let v = 1.0 - w;
    let n = a.rotations.len().max(b.rotations.len());
    let rotations = (0..n)
        .map(|j| {
            let p = a.rotations.get(j).copied().unwrap_or(Quat::IDENTITY);
            let mut q = b.rotations.get(j).copied().unwrap_or(Quat::IDENTITY);
            if p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w < 0.0 {
                q = Quat::from_xyzw(-q.x, -q.y, -q.z, -q.w);
            }
            Quat::from_xyzw(
                p.x * v + q.x * w,
                p.y * v + q.y * w,
                p.z * v + q.z * w,
                p.w * v + q.w * w,
            )
            .normalize()
        })
        .collect();
    Pose { rotations }
}

/// Sampled clips played on occurrences of one character.
pub struct Motion {
    name: String,
    joints: usize,
    clips: Vec<Sampled>,
    occurrences: Vec<Occurrence>,
    now: Time,
    ports: Vec<Port>,
}

impl fmt::Debug for Motion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Motion")
            .field("name", &self.name)
            .field("joints", &self.joints)
            .field("clips", &self.clips.len())
            .field("occurrences", &self.occurrences.len())
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

impl Motion {
    /// A domain for a character of `joints` joints playing `clips`.
    pub fn new(name: &str, joints: usize, clips: Vec<Sampled>) -> Result<Motion, PlayError> {
        if let Some(clip) = clips
            .iter()
            .position(|c| c.coords.iter().any(|&(j, _)| usize::from(j) >= joints))
        {
            return Err(PlayError::Joints { clip });
        }
        Ok(Motion {
            name: name.to_string(),
            joints,
            clips,
            occurrences: Vec::new(),
            now: 0,
            ports: Vec::new(),
        })
    }

    pub fn joints(&self) -> usize {
        self.joints
    }

    pub fn clips(&self) -> &[Sampled] {
        &self.clips
    }

    pub fn occurrences(&self) -> &[Occurrence] {
        &self.occurrences
    }

    /// Adds an occurrence playing `clip` from now, with transitions of `length`, `distance`
    /// metres from the viewer; it updates at once.
    pub fn add(
        &mut self,
        name: &str,
        clip: usize,
        length: Time,
        distance: f32,
    ) -> Result<usize, PlayError> {
        if !valid_name(name) {
            return Err(PlayError::Name);
        }
        if !distance.is_finite() {
            return Err(PlayError::Distance);
        }
        if self.occurrences.len() >= MAX_OCCURRENCES {
            return Err(PlayError::TooMany);
        }
        let Some(sampled) = self.clips.get(clip) else {
            return Err(PlayError::NoClip(clip));
        };
        let pose = sampled.pose(self.joints, 0);
        self.occurrences.push(Occurrence {
            name: name.to_string(),
            clip,
            since: self.now,
            transition: None,
            length,
            distance,
            rate: Rate::Full.at(distance),
            last: None,
            next: self.now,
            updates: 0,
            blend: 0.0,
            pose,
        });
        let metres = Ty::real(Dim::LENGTH);
        self.ports
            .push(Port::input(&format!("{name}.clip"), Ty::Int));
        self.ports
            .push(Port::input(&format!("{name}.distance"), metres));
        self.ports
            .push(Port::output(&format!("{name}.blend"), Ty::real(Dim::NONE)));
        self.ports
            .push(Port::output(&format!("{name}.rate"), Ty::Int));
        Ok(self.occurrences.len() - 1)
    }

    /// Occurrence `k`'s port `which`.
    pub fn port(&self, k: usize, which: Which) -> Option<PortId> {
        if k >= self.occurrences.len() {
            return None;
        }
        k.checked_mul(PORTS_EACH)
            .and_then(|b| b.checked_add(which.offset()))
            .and_then(|p| PortId::try_from(p).ok())
    }

    /// Occurrence `k` starts entering clip `to` now. False when it already plays it.
    pub fn transition(&mut self, k: usize, to: usize) -> Result<bool, PlayError> {
        if to >= self.clips.len() {
            return Err(PlayError::NoClip(to));
        }
        let now = self.now;
        let Some(o) = self.occurrences.get_mut(k) else {
            return Err(PlayError::NoOccurrence(k));
        };
        if let Some(tr) = o.transition.take() {
            o.clip = tr.to;
            o.since = tr.start;
            o.blend = 0.0;
        }
        if o.clip == to {
            return Ok(false);
        }
        o.transition = Some(Transition {
            to,
            start: now,
            length: o.length,
        });
        Ok(true)
    }

    /// Occurrence `k`'s transitions last `length` from the next one on.
    pub fn set_length(&mut self, k: usize, length: Time) -> Result<(), PlayError> {
        let Some(o) = self.occurrences.get_mut(k) else {
            return Err(PlayError::NoOccurrence(k));
        };
        o.length = length;
        Ok(())
    }

    /// Occurrence `k` is `distance` metres from the viewer: its rate after it.
    pub fn set_distance(&mut self, k: usize, distance: f32) -> Result<Rate, PlayError> {
        if !distance.is_finite() {
            return Err(PlayError::Distance);
        }
        let now = self.now;
        let Some(o) = self.occurrences.get_mut(k) else {
            return Err(PlayError::NoOccurrence(k));
        };
        o.distance = distance;
        let rate = o.rate.at(distance);
        if rate != o.rate {
            o.rate = rate;
            o.next = match rate {
                // Approached: back at the full rate at once.
                Rate::Full => now,
                Rate::Reduced => REDUCED
                    .next_after(o.last.unwrap_or(now))
                    .unwrap_or(now)
                    .max(now),
            };
        }
        Ok(rate)
    }

    /// Occurrence `k`'s pose at `t`, from its own state.
    fn update(&mut self, k: usize, t: Time) {
        let joints = self.joints;
        let clips = &self.clips;
        let Some(o) = self.occurrences.get_mut(k) else {
            return;
        };
        if let Some(tr) = o.transition
            && t >= tr.start.saturating_add(tr.length)
        {
            o.clip = tr.to;
            o.since = tr.start;
            o.transition = None;
            o.blend = 0.0;
        }
        if let Some(from) = clips.get(o.clip) {
            let base = from.pose(joints, t.saturating_sub(o.since));
            o.pose = match o
                .transition
                .and_then(|tr| clips.get(tr.to).map(|c| (tr, c)))
            {
                Some((tr, to)) => {
                    let into = t.saturating_sub(tr.start);
                    let u = if tr.length == 0 {
                        1.0
                    } else {
                        (into as f64 / tr.length as f64).clamp(0.0, 1.0)
                    };
                    let w = (u * u * (3.0 - 2.0 * u)) as f32;
                    o.blend = w;
                    blend(&base, &to.pose(joints, into), w)
                }
                None => base,
            };
        }
        o.last = Some(t);
        o.updates = o.updates.saturating_add(1);
        o.next = o.rate.clock().next_after(t).unwrap_or(t.saturating_add(1));
    }

    fn state(&self) -> State {
        State {
            now: self.now,
            occurrences: self.occurrences.clone(),
        }
    }
}

fn split(port: PortId) -> (usize, usize) {
    let p = usize::from(port);
    (p / PORTS_EACH, p % PORTS_EACH)
}

impl Stepping for Motion {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        FULL
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        let mut out = Vec::new();
        for k in 0..self.occurrences.len() {
            if let (Some(c), Some(b)) = (self.port(k, Which::Clip), self.port(k, Which::Blend)) {
                out.push((c, b));
            }
            if let (Some(d), Some(r)) = (self.port(k, Which::Distance), self.port(k, Which::Rate)) {
                out.push((d, r));
            }
        }
        out
    }

    fn now(&self) -> Time {
        self.now
    }

    fn next_due(&self) -> Option<Time> {
        self.occurrences.iter().map(|o| o.next).min()
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let (k, j) = split(port);
        if k >= self.occurrences.len() {
            return Err(StepError::NoSuchPort(port));
        }
        match j {
            0 => {
                let wrong = StepError::WrongType {
                    port,
                    expected: Ty::Int,
                };
                let Value::Int(n) = value else {
                    return Err(wrong);
                };
                let to = usize::try_from(n).map_err(|_| wrong.clone())?;
                self.transition(k, to).map(|_| ()).map_err(|_| wrong)
            }
            1 => {
                let wrong = StepError::WrongType {
                    port,
                    expected: Ty::real(Dim::LENGTH),
                };
                let Value::Real(d) = value else {
                    return Err(wrong);
                };
                self.set_distance(k, d as f32)
                    .map(|_| ())
                    .map_err(|_| wrong)
            }
            _ => Err(StepError::NotAnInput(port)),
        }
    }

    fn output(&self, port: PortId) -> Option<Value> {
        let (k, j) = split(port);
        let o = self.occurrences.get(k)?;
        match j {
            2 => Some(Value::Real(f64::from(o.blend))),
            3 => Some(Value::Int(i64::try_from(o.rate.hertz()).unwrap_or(0))),
            _ => None,
        }
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        if t < self.now {
            return Advanced {
                reached: self.now,
                work: 0,
            };
        }
        let mut work = 0u32;
        while let Some(due) = self.next_due() {
            if due > t {
                break;
            }
            let due = due.max(self.now);
            for k in 0..self.occurrences.len() {
                if self.occurrences.get(k).is_some_and(|o| o.next <= due) {
                    self.update(k, due);
                    work = work.saturating_add(1);
                }
            }
            self.now = due;
        }
        self.now = t;
        Advanced { reached: t, work }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.state_hash(),
            state: Box::new(self.state()),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let Some(s) = snapshot.state.downcast_ref::<State>() else {
            return Err(StepError::ForeignSnapshot);
        };
        if s.occurrences.len() != self.occurrences.len()
            || s.occurrences
                .iter()
                .zip(&self.occurrences)
                .any(|(a, b)| a.name != b.name)
        {
            return Err(StepError::ForeignSnapshot);
        }
        self.now = s.now;
        self.occurrences = s.occurrences.clone();
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.now);
        for o in &self.occurrences {
            h.bytes(o.name.as_bytes());
            h.u64(o.clip as u64);
            h.u64(o.since);
            match o.transition {
                Some(tr) => {
                    h.bytes(&[1]);
                    h.u64(tr.to as u64);
                    h.u64(tr.start);
                    h.u64(tr.length);
                }
                None => h.bytes(&[0]),
            }
            h.u64(o.length);
            h.f32(o.distance);
            h.bytes(&[match o.rate {
                Rate::Full => 0,
                Rate::Reduced => 1,
            }]);
            h.u64(o.last.unwrap_or(u64::MAX));
            h.u64(o.next);
            h.u64(o.updates);
            h.f32(o.blend);
            for q in &o.pose.rotations {
                for v in q.to_array() {
                    h.f32(v);
                }
            }
        }
        h.finish()
    }
}
