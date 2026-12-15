//! SI integration over a private selection. Use exact communication points
//! and at most 1 ms between field and membership evaluations. Between design changes there are no allocations,
//! device calls or document access inside the independent solver. Coupled
//! trials additionally use the native rigid world's contact workspace.
pub(super) mod coupled;
mod layers;
use super::action::{self, Effect, Timeline};
use super::redesign::{self, Schedule};
use super::{Area, Body, Plant, Role, Scope, doc, fields, finite, nonnegative};
use crate::geist::{
    engineering::moment,
    runtime::membership::{self, Volume},
};
pub use coupled::{JointReading, Response};
pub(super) use layers::Layers;
use layers::{Sample, Sweep};
use lince_dynamics::geom::Frame;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MediumReading {
    pub field: String,
    pub mass_kg: f64,
    pub velocity_m_s: [f64; 3],
    pub reaction_ns: [f64; 3],
    pub energy_change_j: f64,
}

/// Geometry may have been crossed between samples. The actual owner can
/// first admit or retire a continuous effect at observed_ns.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Membership {
    pub selection: usize,
    pub generation: u64,
    pub entered: bool,
    pub transient: bool,
    pub at_ns: u64,
    pub observed_ns: u64,
}

#[derive(Clone)]
struct MembershipLog {
    slots: Box<[Membership]>,
    count: u64,
}

impl MembershipLog {
    fn new(plant: &Plant) -> Self {
        let slots = if plant.settings.area.is_some() { 256 } else { 0 };
        Self { slots: vec![Membership::default(); slots].into_boxed_slice(), count: 0 }
    }

    fn push(&mut self, value: Membership) {
        if self.slots.is_empty() { return; }
        if let Some(slot) = self.slots.get_mut(self.count as usize) {
            *slot = value;
        }
        self.count += 1;
    }

    fn change(&mut self, p: &Plant, role: &Role, generation: u64, sweep: Sweep,
        active: bool, transient: bool,
    ) {
        let Some(area) = &p.settings.area else { return };
        let body = p.body(role);
        let mut event = |entered: bool| {
            let at_ns = sweep.window(area, body.listed, body.excluded, !entered)
                .map(|interval| {
                    let f = interval[usize::from(!entered)];
                    sweep.start + ((sweep.end - sweep.start) as f64 * f.clamp(0., 1.)).round() as u64
                }).unwrap_or(sweep.end);
            self.push(Membership { selection: role.selection, generation, entered,
                transient, at_ns, observed_ns: sweep.end });
        };
        if active || transient { event(true); }
        if !active { event(false); }
    }

    fn read(&self, report: &mut Stats) {
        let retained = self.count.min(self.slots.len() as u64);
        report.membership.extend_from_slice(&self.slots[..retained as usize]);
        report.membership.sort_unstable_by_key(|m| (m.at_ns, m.entered || m.transient, m.selection, !m.entered));
        report.membership_gaps = self.count - retained;
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub membership: Vec<Membership>,
    #[serde(default)]
    pub membership_gaps: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<MediumReading>,
    pub steps: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motions: Vec<action::MotionReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkage: Option<Response>,
    pub entries: u64,
    pub exits: u64,
    pub swept_visits: u64,
    pub masked: u64,
    pub bounded: u64,
    pub absolute_work_j: f64,
    pub field_work_j: f64,
    pub last_change_ns: Option<u64>,
}

impl Area {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !finite(self.centre_m)
            || !finite(self.half_m)
            || !finite(self.velocity_m_s)
            || !nonnegative(self.margin_m)
            || self.half_m.iter().any(|&v| v <= self.margin_m)
            || !self.angle_rad.is_finite()
            || !(1e-9..=1e12).contains(&self.wave_width_m)
            || !nonnegative(self.wave_speed_m_s.abs())
            || !nonnegative(self.wave_force_n.abs())
            || !nonnegative(self.density_kg_m3)
            || !nonnegative(self.drag_ns_per_m)
        {
            return Err("Invalid Area extent, movement or field".into());
        }
        Ok(())
    }

    fn volume(&self, at_ns: u64) -> Volume {
        let t = at_ns as f64 * 1e-9;
        let [x, y, z] = std::array::from_fn(|i| self.centre_m[i] + t * self.velocity_m_s[i]);
        Volume {
            frame: Frame::new([x, y], self.angle_rad),
            z_m: z,
            half_m: self.half_m,
            margin_m: self.margin_m,
        }
    }

    fn selection(&self) -> membership::Selection {
        match self.scope {
            Scope::Listed => membership::Selection::Listed,
            Scope::Inside => membership::Selection::Inside,
            Scope::Both => membership::Selection::Both,
            Scope::Either => membership::Selection::Either,
        }
    }
}

fn inverse([x, y, z, w]: doc::Rotation) -> doc::Rotation {
    [-x, -y, -z, w]
}
fn triple(x: &[f64]) -> [f64; 3] {
    [x[0], x[1], x[2]]
}
fn bound_factor(x: [f64; 3], limit: f64, stats: &mut Stats) -> Result<f64, String> {
    let n = x[0].hypot(x[1]).hypot(x[2]);
    if !n.is_finite() {
        return Err("Unbounded wrench".into());
    }
    if n <= limit {
        return Ok(1.);
    }
    stats.bounded += 1;
    Ok(limit / n)
}
fn bound(x: [f64; 3], limit: f64, stats: &mut Stats) -> Result<[f64; 3], String> {
    let factor = bound_factor(x, limit, stats)?;
    Ok(x.map(|v| v * factor))
}

impl Role {
    pub(super) fn point(&self, position: &[f64]) -> [f64; 3] {
        if !self.free {
            let mut p = self.origin;
            for (axis, &v) in self.axes.iter().zip(position) {
                if let Some(direction) = axis.rail_world {
                    let travel = (v - axis.start) * self.parent_scale;
                    for i in 0..3 {
                        p[i] += direction[i] * travel;
                    }
                }
            }
            return p;
        }
        let delta = std::array::from_fn(|i| (position[i] - self.axes[i].start) * self.parent_scale);
        let turned = doc::rotate(self.parent_q, delta);
        std::array::from_fn(|i| self.origin[i] + turned[i])
    }
}

impl Plant {
    pub(super) fn included(&self, r: &Role, point: [f64; 3], at: u64, prior: bool) -> bool {
        let b = self.body(r);
        if let Some(a) = &self.settings.area {
            a.selection()
                .matches(b.listed, a.volume(at).inside(point, prior), b.excluded)
        } else {
            b.listed && !b.excluded
        }
    }
}

#[derive(Clone)]
struct Rollback {
    held: Vec<f64>,
    applied: Vec<f64>,
    layers: Layers,
    timeline: Vec<action::State>,
    stats: Stats,
}

#[derive(Clone)]
pub(in crate::geist::control) struct Solver {
    plant: Arc<Plant>,
    held: Vec<f64>,
    n: usize,
    layers: Layers,
    schedule: Schedule,
    timeline: Timeline,
    membership: MembershipLog,
    checkpoint: Option<Box<Rollback>>,
    pub stats: Stats,
    coupled: Option<Box<coupled::Runtime>>,
}

impl Solver {
    pub fn new(plant: &Plant) -> Result<Self, String> {
        let n = plant.dimensions();
        let timeline = Timeline::new(plant);
        let layers = Layers::new(plant)?;
        let checkpoint = plant.rig.is_none().then(|| Box::new(Rollback {
            held: vec![0.; 2 * plant.drives()],
            applied: vec![0.; plant.actions()],
            layers: layers.clone(),
            timeline: timeline.state.clone(),
            stats: Stats::default(),
        }));
        Ok(Self {
            plant: Arc::new(plant.clone()),
            n,
            layers,
            timeline,
            membership: MembershipLog::new(plant),
            checkpoint,
            schedule: Schedule::new(plant)?,
            held: vec![0.; 2 * plant.drives()],
            coupled: None,
            stats: Stats::default(),
        })
    }

    pub fn reset(&mut self, state: &mut [f64]) -> Result<(), String> {
        self.stats = Stats::default();
        self.held.fill(0.);
        self.schedule.reset(&self.plant);
        self.timeline.reset(&self.plant);
        self.membership.count = 0;
        self.layers.reset_media();
        self.layers.release();
        let mut cursor = 0;
        for (index, r) in self.plant.roles.iter().enumerate() {
            let point = r.point(&state[cursor..]);
            let active = self.plant.included(r, point, 0, false);
            let k = 2 * self.n + 2 * index;
            state[k] = f64::from(u8::from(active));
            state[k + 1] = state[k];
            self.stats.entries += u64::from(active);
            if active {
                self.membership.push(Membership { selection: r.selection,
                    generation: 1, entered: true, ..Membership::default() });
            }
            self.layers.reset_role(&self.plant, index, point, active)?;
            cursor += r.axes.len();
        }
        let mut end = state.len() - 2 * self.plant.settings.redesigns.len();
        state[end..].fill(0.);
        end -= self.plant.body_width() * self.plant.roles.len();
        self.layers.read(&mut state[end - self.layers.width()..end]);
        self.coupled = if let Some(setup) = &self.plant.rig {
            let (runtime, report) = coupled::Runtime::new(&self.plant, setup, state)?;
            self.stats.linkage = Some(report);
            Some(Box::new(runtime))
        } else {
            None
        };
        Ok(())
    }

    pub fn submit_motion(&mut self, cue: action::Cue, now: u64, state: &[f64]) -> Result<(), String> {
        self.timeline.submit(&self.plant, cue, now, &state[2 * self.n..])
    }

    pub fn release_motion(&mut self, selection: usize) -> Result<(), String> {
        let i = self.plant.roles.iter().position(|r| r.selection == selection).ok_or("Unknown motion target")?;
        self.timeline.cancel(i);
        Ok(())
    }

    pub fn passive(&mut self) {
        for i in 0..self.timeline.state.len() {
            self.timeline.cancel(i);
            self.timeline.state[i].report.cancelled = 0;
        }
    }

    pub fn motion_report(&self, selection: usize) -> Option<action::MotionReport> {
        self.timeline.state.iter().find(|s| s.report.selection == selection).map(|s| s.report)
    }

    pub fn evidence(&self) -> Result<Stats, String> {
        let mut report = self.stats.clone();
        self.membership.read(&mut report);
        report.media = self.layers.media(&self.plant);
        if !self.plant.settings.program.empty() || self.timeline.state.iter().any(|s| s.report.accepted > 0) {
            report.motions = self.timeline.state.iter().map(|s| s.report).collect();
        }
        if let (Some(runtime), Some(setup), Some(summary)) =
            (&self.coupled, &self.plant.rig, &mut report.linkage)
        {
            runtime.finish(setup, summary)?;
        }
        Ok(report)
    }

    pub fn write(&mut self, levels: &[f64], state: &[f64]) {
        let (loads, auxiliary) = levels.split_at(self.held.len());
        let (fields, changes) = auxiliary.split_at(self.layers.drives);
        self.held.copy_from_slice(loads);
        self.layers.write(fields);
        self.schedule.write(&state[2 * self.n..], changes);
    }
    pub fn release(&mut self) {
        self.held.fill(0.);
        self.layers.release();
        self.schedule.release();
    }

    /// Replace commands by time-averaged effective effort and the single
    /// impulse actually delivered. Held actions survive only while included.
    pub fn advance(
        &mut self,
        x: &mut [f64],
        levels: &mut [f64],
        start: u64,
        end: u64,
        inputs: &[super::Channel],
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        if self.coupled.is_none() && !self.schedule.due(&self.plant, end) {
            // No rebuild can mutate the schedule in this interval. All
            // changing solver state has a reserved backup. The caller owns
            // the unpublished next-state buffer and discards it on error.
            let mut save = self.checkpoint.take().ok_or("Missing physical rollback slots")?;
            save.held.copy_from_slice(&self.held);
            save.layers.restore(&self.layers);
            save.timeline.copy_from_slice(&self.timeline.state);
            save.stats = self.stats.clone();
            let log_start = self.membership.count;
            let result = self.integrate(x, &mut save.applied, start, end, stop).and_then(|()| {
                if x.len() == inputs.len() && x.iter().zip(inputs).all(|(&v, c)| c.accepts(v)) {
                    Ok(())
                } else {
                    Err("Physical state exceeded its offered range".into())
                }
            });
            if result.is_err() {
                self.membership.count = log_start;
                std::mem::swap(&mut save.held, &mut self.held);
                std::mem::swap(&mut save.layers, &mut self.layers);
                std::mem::swap(&mut save.timeline, &mut self.timeline.state);
                std::mem::swap(&mut save.stats, &mut self.stats);
            } else {
                levels.copy_from_slice(&save.applied);
            }
            self.checkpoint = Some(save);
            return result;
        }
        // Rebuilds and the coupled contact solver use the checked path.
        // The caller already supplies a private next-state buffer. On a
        // refused rebuild retain the live world, controls and schedule.
        let mut candidate = self.clone();
        let mut applied = levels.to_vec();
        candidate.integrate(x, &mut applied, start, end, stop)?;
        if x.len() != inputs.len() || !x.iter().zip(inputs).all(|(&v, c)| c.accepts(v)) {
            return Err("The revised state exceeds its channel limits".into());
        }
        *self = candidate;
        levels.copy_from_slice(&applied);
        Ok(())
    }

    fn integrate(
        &mut self,
        x: &mut [f64],
        levels: &mut [f64],
        start: u64,
        end: u64,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let n = self.n;
        let s = &self.plant.settings;
        let mut now = start;
        levels.fill(0.);
        let (positions, rest) = x.split_at_mut(n);
        let (rates, sensors) = rest.split_at_mut(n);
        let (base, outcomes) = sensors.split_at_mut(sensors.len() - 2 * s.redesigns.len());
        let width = self.plant.body_width();
        let (base, properties) = base.split_at_mut(base.len() - width * self.plant.roles.len());
        let (members, layer_readings) = base.split_at_mut(base.len() - self.layers.width());
        let (levels, auxiliary) = levels.split_at_mut(self.held.len());
        let (gains, applied) = auxiliary.split_at_mut(self.layers.drives);
        if let Some(setup) = &self.plant.rig {
            let start = 2 * self.plant.roles.len();
            members[start..start + setup.links.len()].fill(0.);
        }
        while now < end {
            if self.stats.steps.is_multiple_of(8) && stop() {
                return Err("Physical preview cancelled".into());
            }
            let step = self
                .schedule
                .limit(&self.plant, now, (end - now).min(1_000_000))?;
            let step = self.timeline.limit(now, step);
            let dt = step as f64 * 1e-9;
            let part = step as f64 / (end - start) as f64;
            if let Some(runtime) = &mut self.coupled {
                runtime.step(
                    &self.plant,
                    positions,
                    rates,
                    members,
                    &mut self.layers,
                    &self.schedule,
                    &mut self.held,
                    levels,
                    now,
                    step,
                    part,
                    &mut self.membership,
                    &mut self.stats,
                )?;
            } else {
                let mut cursor = 0;
                for (index, r) in self.plant.roles.iter().enumerate() {
                    let body = self.schedule.body(&self.plant, index);
                    let k = 2 * index;
                    let count = r.axes.len();
                    let range = cursor..cursor + count;
                    let pos = &mut positions[range.clone()];
                    let rate = &mut rates[range.clone()];
                    let point = r.point(pos);
                    let in_scope = members[k] != 0.;
                    let stats = &mut self.stats;
                    let (efforts, impulses) = self.held.split_at_mut(n);
                    let drive = &mut efforts[range.clone()];
                    let pulse = &mut impulses[range];
                    if !in_scope {
                        if drive.iter().chain(pulse.iter()).any(|&v| v != 0.) {
                            stats.masked += 1;
                        }
                        drive.fill(0.);
                        pulse.fill(0.);
                    }
                    let effect = if let Some(cue) = self.timeline.start(index, now, in_scope) {
                        self.timeline.state[index].step(cue, action::Input {
                            plant: &self.plant, role: r, body, pos, rates: rate, drive, pulse, now, step,
                        })?
                    } else {
                        Effect::Mechanical
                    };
                    if effect == Effect::Path {
                        // A kinematic constraint supplies the full motion.
                        // Neither gravity nor a second pose writer advances it.
                    } else if r.free {
                        let q = fields::quaternion(triple(&pos[3..]))?;
                        let lever = doc::rotate(q, body.lever_m);
                        let force = bound(triple(drive), s.max_force_n, stats)?;
                        let (force, field) = self.layers.resolve(
                            &self.plant,
                            index,
                            Sample {
                                point,
                                velocity: doc::rotate(r.parent_q, triple(rate)),
                                body,
                                now,
                            },
                            force,
                            in_scope,
                            stats,
                        )?;
                        let field = doc::rotate(inverse(r.parent_q), field);
                        let impulse = bound(triple(pulse), s.max_impulse_ns, stats)?;
                        let moment_nm = moment(lever, force)?;
                        let turn = if effect == Effect::CentreImpulse {
                            [0.; 3]
                        } else {
                            moment(lever, impulse)?
                        };
                        let torque = bound(
                            std::array::from_fn(|i| drive[3 + i] + moment_nm[i]),
                            s.max_torque_nm,
                            stats,
                        )?;
                        let angular = bound(
                            std::array::from_fn(|i| pulse[3 + i] + turn[i]),
                            s.max_angular_impulse_nms,
                            stats,
                        )?;
                        let gravity = doc::rotate(inverse(r.parent_q), s.gravity_m_s2);
                        let mut angle = [0.; 3];
                        for i in 0..3 {
                            let j = cursor + i;
                            let (distance, work) = step_axis(
                                &mut rate[i],
                                body,
                                body.mass_kg,
                                impulse[i],
                                force[i],
                                field[i] + gravity[i] * body.mass_kg,
                                dt,
                                None,
                            )?;
                            pos[i] += distance / r.parent_scale;
                            stats.absolute_work_j += work;
                            stats.field_work_j += field[i] * distance;
                            let (rotation, work) = step_axis(
                                &mut rate[3 + i],
                                body,
                                body.inertia_kg_m2,
                                angular[i],
                                torque[i],
                                0.,
                                dt,
                                None,
                            )?;
                            angle[i] = rotation;
                            stats.absolute_work_j += work;
                            levels[j] += part * force[i];
                            levels[j + 3] += part * torque[i];
                            levels[n + j] += impulse[i];
                            levels[n + j + 3] += angular[i];
                        }
                        let next = doc::multiply(fields::quaternion(angle)?, q);
                        pos[3..].copy_from_slice(&fields::rotation_vector(next));
                    } else {
                        for (i, axis) in r.axes.iter().enumerate() {
                            let j = cursor + i;
                            let mass = if axis.channel.unit == "rad" {
                                body.inertia_kg_m2
                            } else {
                                body.mass_kg
                            };
                            let [lo, hi] = s.program.stops_m.get(&r.selection)
                                .filter(|_| s.program.drives[&r.selection].axis == i)
                                .copied().unwrap_or([axis.channel.min, axis.channel.max]);
                            let (distance, work) = step_axis(
                                &mut rate[i],
                                body,
                                mass,
                                pulse[i],
                                drive[i],
                                body.joint_load,
                                dt,
                                Some([lo - pos[i], hi - pos[i]]),
                            )?;
                            let proposed = pos[i] + distance;
                            pos[i] = proposed.clamp(lo, hi);
                            if effect == Effect::Feedback(i) {
                                let report = &mut self.timeline.state[index].report;
                                report.position_error = report.target.map(|target| target - pos[i]);
                            }
                            if pos[i] != proposed {
                                rate[i] = 0.;
                                stats.bounded += 1;
                            }
                            stats.absolute_work_j += work;
                            levels[j] += part * drive[i];
                            levels[n + j] += pulse[i];
                        }
                    }
                    if let Effect::Feedback(j) = effect {
                        drive[j] = 0.;
                    }
                    if r.free {
                        self.timeline.state[index].contact(&s.program, r, body, pos, rate, point, now + step)?;
                    }
                    pulse.fill(0.);
                    let next = r.point(pos);
                    let active = self.plant.included(r, next, now + step, in_scope);
                    let crossing = !active
                        && !in_scope
                        && self.plant.settings.area.as_ref().is_some_and(|a| {
                            Sweep {
                                before: point,
                                after: next,
                                start: now,
                                end: now + step,
                            }
                            .window(a, body.listed, body.excluded, false)
                            .is_some()
                        });
                    if active != in_scope || crossing {
                        stats.last_change_ns = Some(now + step);
                    }
                    if crossing {
                        stats.swept_visits += 1;
                    }
                    if (active && !in_scope) || crossing {
                        members[k + 1] += 1.;
                        stats.entries += 1;
                    }
                    if (!active && in_scope) || crossing {
                        stats.exits += 1;
                        self.timeline.cancel(index);
                        drive.fill(0.);
                    }
                    if active != in_scope || crossing {
                        self.membership.change(&self.plant, r, members[k + 1] as u64,
                            Sweep { before: point, after: next, start: now, end: now + step }, active, crossing);
                    }
                    members[k] = f64::from(u8::from(active));
                    self.layers.update(
                        &self.plant,
                        index,
                        Sweep {
                            before: point,
                            after: next,
                            start: now,
                            end: now + step,
                        },
                        in_scope,
                        active,
                    )?;
                    cursor += count;
                }
            }
            self.layers.collect(gains, part, dt)?;
            now += step;
            self.schedule.settle(
                &self.plant,
                now,
                redesign::Frame {
                    positions,
                    rates,
                    members,
                    held: &mut self.held,
                    layers: &mut self.layers,
                    timeline: &mut self.timeline,
                    outcomes,
                    applied,
                    stats: &mut self.stats,
                },
                self.coupled.as_deref_mut(),
            )?;
            self.stats.steps += 1;
        }
        self.layers.read(layer_readings);
        if width != 0 {
            for (i, pair) in properties.chunks_exact_mut(width).enumerate() {
                let body = self.schedule.body(&self.plant, i);
                if let Some(runtime) = &self.coupled {
                    pair.copy_from_slice(&runtime.properties(i)?);
                } else {
                    pair.copy_from_slice(&[body.mass_kg, body.inertia_kg_m2]);
                }
            }
        }
        if !self.stats.absolute_work_j.is_finite() || !self.stats.field_work_j.is_finite() {
            return Err("Non-finite physical work".into());
        }
        Ok(())
    }
}

fn step_axis(
    rate: &mut f64,
    b: &Body,
    mass: f64,
    impulse: f64,
    effort: f64,
    load: f64,
    dt: f64,
    travel: Option<[f64; 2]>,
) -> Result<(f64, f64), String> {
    let before = *rate;
    let jumped = before + impulse / mass;
    *rate = (jumped + dt * (effort + load) / mass) * (-dt * b.damping_per_s).exp();
    let distance = 0.5 * (jumped + *rate) * dt;
    // Integrate absolute power over the same linear velocity interpolation
    // as the displacement. A reversal can do work with no net displacement.
    // A drive pressing against a physical stop cannot bill imaginary travel.
    let limit = |x: f64| travel.map_or(x, |[lo, hi]| x.clamp(lo, hi));
    let turn = if (jumped < 0. && *rate > 0.) || (jumped > 0. && *rate < 0.) {
        let fraction = jumped / (jumped - *rate);
        limit(0.5 * jumped * dt * fraction)
    } else {
        0.
    };
    let path = turn.abs() + (limit(distance) - turn).abs();
    let work = (0.5 * impulse * (before + jumped)).abs() + path * effort.abs();
    if ![distance, work, *rate].into_iter().all(f64::is_finite) {
        return Err("Invalid physical step".into());
    }
    Ok((distance, work))
}

#[cfg(test)]
#[test]
fn zero_displacement_distinguishes_a_turn_from_a_blocked_drive() {
    let mut speed = 0.001;
    let (_, work) =
        step_axis(&mut speed, &Body::default(), 1., 0., -2., 0., 0.001, None).unwrap();
    assert!((work - 1e-6).abs() < 1e-14);
    speed = 0.;
    let (_, blocked) = step_axis(
        &mut speed, &Body::default(), 1., 0., -2., 0., 0.001, Some([0., 1.]),
    )
    .unwrap();
    assert_eq!(blocked, 0.);
}
