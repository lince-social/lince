//! The owner's finite motion queue. All times are simulation nanoseconds.
//! A path owns the pose exclusively. A target uses an explicitly configured
//! feedback drive. Neither operation grants a model a document write.
use super::{Body, Plant, Role, doc, fields, finite, nonnegative};
use crate::geist::engineering::moment;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Space {
    #[default]
    World,
    Parent,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Release {
    #[default]
    Rest,
    Carry,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    #[default]
    Linear,
    Smooth,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    /// Translation may use an absolute point or a relative displacement.
    /// Angle is always a signed turn *from* the starting orientation.
    MoveObject {
        coordinates_m: [f64; 3],
        axis: [f64; 3],
        angle_rad: f64,
        duration_ns: u64,
        #[serde(default)]
        space: Space,
        #[serde(default)]
        relative: bool,
        #[serde(default)]
        release: Release,
        #[serde(default)]
        interpolation: Interpolation,
    },
    /// The application point is an offset in metres from the *current*
    /// centre of mass, in the same basis as the impulse.
    AddMomentum {
        impulse_ns: [f64; 3],
        #[serde(default)]
        offset_m: [f64; 3],
        #[serde(default)]
        space: Space,
    },
    Target {
        position: Option<f64>,
        velocity: f64,
        duration_ns: u64,
    },
}
impl Operation {
    fn duration(self) -> u64 {
        match self {
            Self::MoveObject { duration_ns, .. } | Self::Target { duration_ns, .. } => duration_ns,
            Self::AddMomentum { .. } => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    /// Increasing per occurrence within this activation. Never recycled
    /// after a cancellation, a retry, or a membership change.
    pub id: u64,
    pub selection: usize,
    pub at_ns: u64,
    pub operation: Operation,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub min_m: [f64; 3],
    pub max_m: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub axis: usize,
    pub stiffness: f64,
    pub damping: f64,
    pub max_effort: f64,
}

/// Obstacles are world-space expanded boxes for the occurrence origin.
/// Include the moving body's extents and the desired clearance in each box.
/// A plane uses a unilateral inelastic contact at the declared origin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Program {
    pub cues: Vec<Cue>,
    pub drives: BTreeMap<usize, Drive>,
    /// Optional physical stops on a driven rail. A valid target can
    /// still prove unreachable, with that error visible in the report.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub stops_m: BTreeMap<usize, [f64; 2]>,
    pub obstacles: Vec<Bounds>,
    pub floor_z_m: Option<f64>,
    pub max_travel_m: f64,
    pub max_turn_rad: f64,
    pub max_duration_ns: u64,
    pub minimum_interval_ns: u64,
}

impl Default for Program {
    fn default() -> Self {
        Self {
            cues: Vec::new(),
            drives: BTreeMap::new(),
            stops_m: BTreeMap::new(),
            obstacles: Vec::new(),
            floor_z_m: None,
            max_travel_m: 100.,
            max_turn_rad: std::f64::consts::TAU,
            max_duration_ns: 60_000_000_000,
            minimum_interval_ns: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MotionReport {
    pub selection: usize,
    pub last_id: u64,
    pub accepted: u64,
    pub cancelled: u64,
    pub accumulated_turn_rad: f64,
    pub impulse_ns: [f64; 3],
    pub angular_impulse_nms: [f64; 3],
    pub launch_velocity_m_s: [f64; 3],
    pub peak_z_m: f64,
    pub landed_at_ns: Option<u64>,
    pub floor_reaction_ns: f64,
    pub target: Option<f64>,
    pub position_error: Option<f64>,
    pub velocity_error: f64,
    pub applied_effort: f64,
    pub saturated_steps: u64,
    pub kinematic_energy_change_j: f64,
}

fn norm([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}
fn inverse([x, y, z, w]: doc::Rotation) -> doc::Rotation {
    [-x, -y, -z, w]
}
fn parent(role: &Role, space: Space, value: [f64; 3]) -> [f64; 3] {
    match space {
        Space::World => doc::rotate(inverse(role.parent_q), value),
        Space::Parent => value,
    }
}
fn diff(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn xyz(values: &[f64]) -> [f64; 3] {
    [values[0], values[1], values[2]]
}

impl Bounds {
    fn hits(self, a: [f64; 3], b: [f64; 3]) -> bool {
        let (mut lo, mut hi) = (0_f64, 1_f64);
        for i in 0..3 {
            if a[i] == b[i] {
                if a[i] < self.min_m[i] || a[i] > self.max_m[i] {
                    return false;
                }
            } else {
                let x = (self.min_m[i] - a[i]) / (b[i] - a[i]);
                let y = (self.max_m[i] - a[i]) / (b[i] - a[i]);
                lo = lo.max(x.min(y));
                hi = hi.min(x.max(y));
            }
        }
        lo <= hi
    }
}

impl Program {
    pub(super) fn empty(&self) -> bool {
        self == &Self::default()
    }

    fn validate_cue(&self, p: &Plant, r: &Role, cue: Cue) -> Result<(), String> {
        let duration = cue.operation.duration();
        if cue.id == 0 || cue.at_ns.checked_add(duration).is_none()
            || duration > self.max_duration_ns || p.rig.is_some()
        {
            return Err("Use a new positive event id and a bounded time on an independent body".into());
        }
        match cue.operation {
            Operation::MoveObject { coordinates_m, axis, angle_rad, .. } => {
                if !r.free || duration == 0 || !finite(coordinates_m) || !finite(axis)
                    || (norm(axis) - 1.).abs() > 1e-9
                    || !angle_rad.is_finite() || angle_rad.abs() > self.max_turn_rad
                {
                    return Err("A path needs free axes, a unit axis, finite turn and positive duration".into());
                }
            }
            Operation::AddMomentum { impulse_ns, offset_m, .. } => {
                if !r.free || !finite(impulse_ns) || !finite(offset_m)
                    || norm(impulse_ns) > p.settings.max_impulse_ns
                    || norm(moment(offset_m, impulse_ns)?) > p.settings.max_angular_impulse_nms
                {
                    return Err("Impulse or moment exceeds the free body's grant".into());
                }
            }
            Operation::Target { position, velocity, .. } => {
                let d = self.drives.get(&r.selection).ok_or("A target requires a configured feedback drive")?;
                let axis = r.axes.get(d.axis).ok_or("Drive axis is unavailable")?;
                if duration == 0 || !nonnegative(velocity.abs())
                    || position.is_some_and(|v| !axis.channel.accepts(v) || d.stiffness == 0.)
                {
                    return Err("Target outside the drive or joint limits".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self, p: &Plant) -> Result<(), String> {
        if self.empty() {
            return Ok(());
        }
        if p.rig.is_some() || self.cues.len() > 4096 || self.obstacles.len() > 64
            || !(1..=86_400_000_000_000).contains(&self.max_duration_ns)
            || self.minimum_interval_ns == 0 || !nonnegative(self.max_travel_m)
            || !nonnegative(self.max_turn_rad) || self.floor_z_m.is_some_and(|z| !nonnegative(z.abs()))
            || self.obstacles.iter().any(|b| !finite(b.min_m) || !finite(b.max_m)
                || (0..3).any(|i| b.min_m[i] >= b.max_m[i]))
        {
            return Err("Invalid independent motion program, clearance, limits or clock".into());
        }
        let mut roles = BTreeSet::new();
        for r in &p.roles {
            roles.insert(r.selection);
            if r.free {
                self.clear(r.origin, r.origin)?;
            } else if self.floor_z_m.is_some() || !self.obstacles.is_empty() {
                return Err("A centre contact envelope requires a free body".into());
            }
        }
        if self.stops_m.keys().any(|key| !self.drives.contains_key(key)) {
            return Err("Attach stops to an existing rail drive".into());
        }
        for (id, drive) in &self.drives {
            let r = p.roles.iter().find(|r| r.selection == *id).ok_or("Missing drive role")?;
            let ch = &r.axes.get(drive.axis).ok_or("Missing drive axis")?.channel;
            if let Some(&[lo, hi]) = self.stops_m.get(id)
                && (ch.unit != "m" || !ch.accepts(lo) || !ch.accepts(hi)
                    || !(lo..=hi).contains(&r.axes[drive.axis].start))
            {
                return Err("Rail stops must be inside travel and contain the initial position".into());
            }
            let cap = if ch.unit == "rad" { p.settings.max_torque_nm } else { p.settings.max_force_n };
            if r.free || !nonnegative(drive.stiffness) || !nonnegative(drive.damping)
                || drive.damping <= 0. || !(0.0..=cap).contains(&drive.max_effort)
                || drive.max_effort == 0.
            {
                return Err("Configure a bounded, damped drive on a joint axis".into());
            }
        }
        for cue in &self.cues {
            if !roles.contains(&cue.selection) {
                return Err("Move references an unavailable occurrence".into());
            }
        }
        for r in &p.roles {
            let mut previous = None;
            for &cue in self.cues.iter().filter(|cue| cue.selection == r.selection) {
                self.validate_cue(p, r, cue)?;
                if let Some(prior) = previous {
                    Self::ordered(prior, cue, self.minimum_interval_ns)?;
                }
                previous = Some(cue);
            }
        }
        Ok(())
    }

    fn ordered(a: Cue, b: Cue, interval: u64) -> Result<(), String> {
        if b.id <= a.id || a.at_ns.checked_add(interval.max(a.operation.duration()))
            .is_none_or(|end| b.at_ns < end)
        {
            return Err("Duplicate, overlapping or out-of-order motion".into());
        }
        Ok(())
    }

    fn clear(&self, from: [f64; 3], to: [f64; 3]) -> Result<(), String> {
        if !finite(to) || self.floor_z_m.is_some_and(|z| to[2] < z - 1e-10)
            || self.obstacles.iter().any(|b| b.hits(from, to))
        {
            return Err("Blocked path. The last committed pose is unchanged".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct Path {
    start: [f64; 3],
    delta: [f64; 3],
    q: doc::Rotation,
    axis: [f64; 3],
    turn: f64,
}
#[derive(Clone, Copy, Default)]
pub(super) struct State {
    next: usize,
    live: Option<Cue>,
    // Cancellation retires future identifiers without starting their clocks.
    retired_id: u64,
    last_start_ns: Option<u64>,
    started: bool,
    path: Path,
    in_flight: bool,
    pub report: MotionReport,
}
#[derive(Clone)]
pub(super) struct Timeline {
    queues: std::sync::Arc<Vec<Vec<Cue>>>,
    pub state: Vec<State>,
}

impl Timeline {
    pub fn new(p: &Plant) -> Self {
        let queues = p.roles.iter().map(|r| p.settings.program.cues.iter().copied()
            .filter(|c| c.selection == r.selection).collect()).collect();
        let mut result = Self { queues: std::sync::Arc::new(queues), state: vec![State::default(); p.roles.len()] };
        result.reset(p);
        result
    }
    pub fn reset(&mut self, p: &Plant) {
        for (state, r) in self.state.iter_mut().zip(&p.roles) {
            *state = State::default();
            state.report.selection = r.selection;
            state.report.peak_z_m = r.origin[2];
        }
    }
    pub fn submit(&mut self, p: &Plant, cue: Cue, now: u64, members: &[f64]) -> Result<(), String> {
        let i = p.roles.iter().position(|r| r.selection == cue.selection).ok_or("Unknown motion role")?;
        let state = &mut self.state[i];
        if cue.at_ns != now || members[i * 2] == 0. || self.queues[i].get(state.next).is_some()
            || state.live.is_some()
        {
            return Err("Motion is late, unavailable or already busy".into());
        }
        let program = &p.settings.program;
        program.validate_cue(p, &p.roles[i], cue)?;
        // Live motions and scheduled successors were rejected above. Once a
        // move is interrupted only the cadence of actual starts still binds.
        if cue.id <= state.retired_id || state.last_start_ns.is_some_and(|at| {
            at.checked_add(program.minimum_interval_ns).is_none_or(|next| cue.at_ns < next)
        }) {
            return Err("Duplicate or out-of-order motion".into());
        }
        state.live = Some(cue);
        state.started = false;
        Ok(())
    }
    pub fn cancel(&mut self, i: usize) {
        let state = &mut self.state[i];
        state.report.cancelled += (self.queues[i].len() - state.next) as u64 + u64::from(state.live.is_some());
        for cue in self.queues[i].last().copied().into_iter().chain(state.live) {
            state.retired_id = state.retired_id.max(cue.id);
        }
        state.next = self.queues[i].len();
        state.live = None;
        state.started = false;
    }
    pub fn limit(&self, now: u64, mut step: u64) -> u64 {
        for (s, q) in self.state.iter().zip(self.queues.iter()) {
            if let Some(boundary) = s.live.map(|c| c.at_ns + c.operation.duration())
                .or_else(|| q.get(s.next).map(|c| c.at_ns)) {
                if boundary > now {
                    step = step.min(boundary - now);
                } else if let Some(c) = s.live.or_else(|| q.get(s.next).copied()) {
                    let end = c.at_ns + c.operation.duration();
                    if end > now {
                        step = step.min(end - now);
                    } else if s.live.is_none() {
                        if let Some(next) = q.get(s.next + 1) {
                            step = step.min(next.at_ns - now);
                        }
                    }
                }
            }
        }
        step
    }

    /// Return true for a kinematic substep. For an impulse, fill the exact
    /// centre wrench and bypass the ordinary force application lever.
    pub fn start(&mut self, i: usize, now: u64, included: bool) -> Option<Cue> {
        let state = &mut self.state[i];
        if state.live.is_none() && let Some(&cue) = self.queues[i].get(state.next)
            && cue.at_ns == now
        {
            state.next += 1;
            state.live = Some(cue);
        }
        if state.live.is_some() && !included {
            self.cancel(i);
            return None;
        }
        self.state[i].live
    }
}

pub(super) struct Input<'a> {
    pub plant: &'a Plant,
    pub role: &'a Role,
    pub body: &'a Body,
    pub pos: &'a mut [f64],
    pub rates: &'a mut [f64],
    pub drive: &'a mut [f64],
    pub pulse: &'a mut [f64],
    pub now: u64,
    pub step: u64,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Effect {
    Mechanical,
    CentreImpulse,
    Path,
    Feedback(usize),
}
fn kinetic(b: &Body, rates: &[f64]) -> f64 {
    0.5 * (b.mass_kg * norm(xyz(rates)).powi(2)
        + b.inertia_kg_m2 * norm(xyz(&rates[3..])).powi(2))
}

impl State {
    pub fn step(&mut self, cue: Cue, input: Input<'_>) -> Result<Effect, String> {
        let Input { plant, role, body, pos, rates, drive, pulse, now, step } = input;
        let program = &plant.settings.program;
        let time = now + step - cue.at_ns;
        let duration = cue.operation.duration();
        let end = time >= duration;
        let report = &mut self.report;
        let effect = match cue.operation {
            Operation::MoveObject { coordinates_m, axis, angle_rad, space, relative, release,
                interpolation, .. } => {
                if drive.iter().chain(pulse.iter()).any(|v| *v != 0.) {
                    return Err("A path already owns this body. Release it before applying a wrench".into());
                }
                if !self.started {
                    let start = role.point(pos);
                    let base = match space {
                        Space::World => start,
                        Space::Parent => xyz(pos).map(|v| v * role.parent_scale),
                    };
                    let d = if relative { coordinates_m } else { diff(coordinates_m, base) };
                    if norm(d) > program.max_travel_m {
                        return Err("Path exceeds the granted distance".into());
                    }
                    let delta = parent(role, space, d);
                    let world_delta = doc::rotate(role.parent_q, delta);
                    program.clear(start, std::array::from_fn(|i| start[i] + world_delta[i]))?;
                    self.path = Path {
                        start: xyz(pos),
                        delta,
                        q: fields::quaternion(xyz(&pos[3..]))?,
                        axis: parent(role, space, axis),
                        turn: report.accumulated_turn_rad,
                    };
                }
                let previous = kinetic(body, rates);
                let t = time as f64 / duration as f64;
                let (fraction, slope) = match interpolation {
                    Interpolation::Linear => (t, 1.),
                    Interpolation::Smooth => (t * t * (3. - 2. * t), 6. * t * (1. - t)),
                };
                let speed = if end && release == Release::Rest { 0. } else { slope * 1e9 / duration as f64 };
                let path = self.path;
                for i in 0..3 {
                    pos[i] = path.start[i] + path.delta[i] * fraction / role.parent_scale;
                    rates[i] = path.delta[i] * speed;
                    rates[3 + i] = path.axis[i] * angle_rad * speed;
                }
                let angle = angle_rad * fraction;
                let half = angle * 0.5;
                let [a, b, c] = path.axis.map(|v| v * half.sin());
                let q = doc::multiply([a, b, c, half.cos()], path.q);
                pos[3..].copy_from_slice(&fields::rotation_vector(q));
                report.accumulated_turn_rad = path.turn + angle;
                report.kinematic_energy_change_j += kinetic(body, rates) - previous;
                Effect::Path
            }
            Operation::AddMomentum { impulse_ns, offset_m, space } => {
                if pulse.iter().any(|v| *v != 0.) {
                    return Err("Two impulses claimed the same body and boundary".into());
                }
                let p = parent(role, space, impulse_ns);
                let angular = moment(parent(role, space, offset_m), p)?;
                pulse[..3].copy_from_slice(&p);
                pulse[3..].copy_from_slice(&angular);
                report.impulse_ns = doc::rotate(role.parent_q, p);
                report.angular_impulse_nms = doc::rotate(role.parent_q, angular);
                report.launch_velocity_m_s = doc::rotate(role.parent_q,
                    std::array::from_fn(|i| rates[i] + p[i] / body.mass_kg));
                report.landed_at_ns = None;
                Effect::CentreImpulse
            }
            Operation::Target { position, velocity, .. } => {
                let d = &program.drives[&role.selection];
                let j = d.axis;
                if drive[j] != 0. {
                    return Err("Two writers claimed one joint drive".into());
                }
                report.target = position;
                report.position_error = position.map(|p| p - pos[j]);
                report.velocity_error = velocity - rates[j];
                let raw = d.stiffness * report.position_error.unwrap_or_default() + d.damping * report.velocity_error;
                let actual = raw.clamp(-d.max_effort, d.max_effort);
                report.applied_effort = actual;
                report.saturated_steps += u64::from(raw != actual);
                drive[j] = actual;
                Effect::Feedback(j)
            }
        };
        if !self.started {
            report.last_id = cue.id;
            report.accepted += 1;
            self.retired_id = cue.id;
            self.last_start_ns = Some(cue.at_ns);
        }
        self.started = !end;
        if end {
            self.live = None;
        }
        Ok(effect)
    }

    pub fn contact(
        &mut self, program: &Program, role: &Role, body: &Body, pos: &mut [f64],
        rates: &mut [f64], from: [f64; 3], now: u64,
    ) -> Result<(), String> {
        let mut point = role.point(pos);
        if let Some(floor) = program.floor_z_m {
            if point[2] > floor + 1e-10 {
                self.in_flight = true;
            } else {
                let up = doc::rotate(inverse(role.parent_q), [0., 0., 1.]);
                let vertical = doc::rotate(role.parent_q, xyz(rates))[2];
                if vertical < 0. {
                    let correction = (floor - point[2]) / role.parent_scale;
                    for i in 0..3 {
                        pos[i] += up[i] * correction;
                        rates[i] -= up[i] * vertical;
                    }
                    point[2] = floor;
                    self.report.floor_reaction_ns -= vertical * body.mass_kg;
                    if self.in_flight {
                        self.report.landed_at_ns = Some(now);
                        self.in_flight = false;
                    }
                }
            }
        }
        self.report.peak_z_m = self.report.peak_z_m.max(point[2]);
        program.clear(from, point)
    }
}

impl Program {
    /// Expand an authored cycle at preparation. Each occurrence has a new
    /// event id. Skipped interactive starts use submit_motion instead.
    pub fn repeat(&mut self, count: u32, cadence_ns: u64) -> Result<(), String> {
        if count == 0 || self.cues.is_empty() || self.cues.len().saturating_mul(count as usize) > 4096 {
            return Err("Choose an authored cycle and at most 4096 total cues".into());
        }
        let stride = self.cues.iter().map(|cue| cue.id).max().unwrap_or_default();
        let mut repeated = Vec::with_capacity(self.cues.len() * count as usize);
        for k in 0..u64::from(count) {
            for &cue in &self.cues {
                if cue.id == 0 || cue.at_ns.checked_add(cue.operation.duration()).is_none_or(|t| t > cadence_ns)
                    || cue.at_ns >= cadence_ns
                {
                    return Err("The previous cycle must finish before the next starts".into());
                }
                let shift = |base: u64, n: u64| n.checked_mul(k).and_then(|v| base.checked_add(v))
                    .ok_or("Cycle timestamp or event id overflow");
                repeated.push(Cue {
                    id: shift(cue.id, stride)?,
                    at_ns: shift(cue.at_ns, cadence_ns)?,
                    ..cue
                });
            }
        }
        self.cues = repeated;
        Ok(())
    }

    pub fn end_ns(&self) -> Result<u64, String> {
        self.cues.iter().try_fold(0, |end, c| {
            c.at_ns.checked_add(c.operation.duration().max(1))
                .map(|t| u64::max(end, t)).ok_or_else(|| "Motion clock overflow".into())
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sample {
    pub at_ns: u64,
    pub xyz_m: [f64; 3],
    pub forward: [f64; 3],
    pub joint: Option<f64>,
}

impl Plant {
    /// Public immutable projection for playback, never a write capability.
    /// A constrained coordinate is displayed separately from a solved pose.
    pub fn sample(&self, selection: usize, at_ns: u64, state: &[f64]) -> Result<Sample, String> {
        let axis = self.settings.program.drives.get(&selection).map_or(0, |d| d.axis);
        self.sample_axis(selection, axis, at_ns, state)
    }

    /// A joint controller may address a coordinate other than the first
    /// one. Do not plot another coordinate on that joint's behalf.
    pub fn sample_axis(&self, selection: usize, axis: usize, at_ns: u64,
                       state: &[f64]) -> Result<Sample, String> {
        let mut offset = 0;
        for r in &self.roles {
            if r.selection == selection {
                if axis >= r.axes.len() { return Err("Unknown playback axis".into()); }
                let x = state.get(offset..offset + r.axes.len()).ok_or("Missing motion sample")?;
                if x.iter().zip(&r.axes).any(|(&v, a)| !a.channel.accepts(v)) {
                    return Err("Invalid motion sample".into());
                }
                let q = if r.free {
                    doc::multiply(r.parent_q, fields::quaternion(xyz(&x[3..]))?)
                } else {
                    r.parent_q
                };
                return Ok(Sample {
                    at_ns, xyz_m: r.point(x),
                    forward: doc::rotate(q, [1., 0., 0.]),
                    joint: (!r.free).then_some(x[axis]),
                });
            }
            offset += r.axes.len();
        }
        Err("Unknown playback selection".into())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Utterance {
    pub source_epoch: u64,
    pub id: u64,
    pub ended_ns: u64,
    pub score: f64,
    pub is_final: bool,
}

/// A final decision retires its id even when refused. A replay cannot turn
/// a low score, revoked permission or missed deadline into a later action.
/// Source sequence ids increase within an epoch. A restart needs a new gate.
pub struct UtteranceGate {
    source_epoch: u64,
    threshold: f64,
    max_delay_ns: u64,
    last: Option<u64>,
}

impl UtteranceGate {
    pub fn new(source_epoch: u64, threshold: f64, max_delay_ns: u64) -> Result<Self, String> {
        if !(0.0..=1.0).contains(&threshold) || !(1..=60_000_000_000).contains(&max_delay_ns) {
            return Err("Set a finite score threshold and deadline within one minute".into());
        }
        Ok(Self { source_epoch, threshold, max_delay_ns, last: None })
    }
    pub fn accept(&mut self, now_ns: u64, utterance: Utterance, granted: bool) -> bool {
        if utterance.source_epoch != self.source_epoch || !utterance.is_final
            || self.last.is_some_and(|id| utterance.id <= id)
        {
            return false;
        }
        self.last = Some(utterance.id);
        granted && (self.threshold..=1.).contains(&utterance.score)
            && now_ns.checked_sub(utterance.ended_ns).is_some_and(|d| d <= self.max_delay_ns)
    }
}
