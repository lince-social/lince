//! SI integration over a private selection. Use exact communication points
//! and at most 1 ms between field and membership evaluations. No allocations,
//! device calls or document access inside the independent solver. Coupled
//! trials additionally use the native rigid world's contact workspace.
mod coupled;
use super::{Area, Body, Plant, Role, Scope, doc, fields, finite, nonnegative};
use crate::geist::{
    engineering::moment,
    runtime::membership::{self, Volume},
};
pub use coupled::{JointReading, Response};
use lince_dynamics::geom::Frame;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    pub steps: u64,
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

    /// Continuous intersection with the entry box when both sampled ends
    /// are outside. Such a visit never grants a force retroactively.
    fn crossed(&self, before: [f64; 3], after: [f64; 3], from: u64, to: u64) -> bool {
        let a = self.volume(from).local(before);
        let b = self.volume(to).local(after);
        let (mut low, mut high) = (0_f64, 1_f64);
        for ((x, y), half) in a.into_iter().zip(b).zip(self.half_m) {
            let h = half - self.margin_m;
            let d = y - x;
            if d == 0. {
                if x.abs() > h {
                    return false;
                }
            } else {
                let left = (-h - x) / d;
                let right = (h - x) / d;
                low = low.max(left.min(right));
                high = high.min(left.max(right));
            }
        }
        low <= high
    }
}

fn inverse([x, y, z, w]: doc::Rotation) -> doc::Rotation {
    [-x, -y, -z, w]
}
fn triple(x: &[f64]) -> [f64; 3] {
    [x[0], x[1], x[2]]
}
fn bound(x: [f64; 3], limit: f64, stats: &mut Stats) -> Result<[f64; 3], String> {
    let n = x[0].hypot(x[1]).hypot(x[2]);
    if !n.is_finite() {
        return Err("Unbounded wrench".into());
    }
    if n <= limit {
        return Ok(x);
    }
    stats.bounded += 1;
    Ok(x.map(|v| v * (limit / n)))
}

impl Role {
    fn point(&self, position: &[f64]) -> [f64; 3] {
        if !self.free {
            return self.origin;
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

    fn field(
        &self,
        r: &Role,
        point: [f64; 3],
        speed: [f64; 3],
        now: u64,
    ) -> Result<[f64; 3], String> {
        let Some(a) = &self.settings.area else {
            return Ok([0.; 3]);
        };
        let b = self.body(r);
        let mut force = a.volume(now).field(
            point,
            now,
            membership::Wave {
                width_m: a.wave_width_m,
                metres_per_s: a.wave_speed_m_s,
                magnitude_n: a.wave_force_n,
            },
        )?;
        let world_speed = doc::rotate(r.parent_q, speed);
        for (i, f) in force.iter_mut().enumerate() {
            // Prescribed field only. There is no model of a reaction on a
            // surrounding body of liquid or a finite reservoir here.
            *f += membership::drag(
                a.drag_ns_per_m,
                1.,
                world_speed[i] - a.velocity_m_s[i],
                false,
                None,
            )?;
            *f -= a.density_kg_m3 * b.displaced_m3 * self.settings.gravity_m_s2[i];
        }
        Ok(doc::rotate(inverse(r.parent_q), force))
    }
}

#[derive(Clone)]
pub(in crate::geist::control) struct Solver {
    plant: Arc<Plant>,
    held: Vec<f64>,
    n: usize,
    pub stats: Stats,
    coupled: Option<Box<coupled::Runtime>>,
}

impl Solver {
    pub fn new(plant: &Plant) -> Self {
        let n = plant.dimensions();
        Self {
            plant: Arc::new(plant.clone()),
            n,
            held: vec![0.; 2 * plant.drives()],
            coupled: None,
            stats: Stats::default(),
        }
    }

    pub fn reset(&mut self, state: &mut [f64]) -> Result<(), String> {
        self.stats = Stats::default();
        self.held.fill(0.);
        let mut cursor = 0;
        for (index, r) in self.plant.roles.iter().enumerate() {
            let point = r.point(&state[cursor..]);
            let active = self.plant.included(r, point, 0, false);
            let k = 2 * self.n + 2 * index;
            state[k] = f64::from(u8::from(active));
            state[k + 1] = state[k];
            self.stats.entries += u64::from(active);
            cursor += r.axes.len();
        }
        self.coupled = if let Some(setup) = &self.plant.rig {
            let (runtime, report) = coupled::Runtime::new(&self.plant, setup, state)?;
            self.stats.linkage = Some(report);
            Some(Box::new(runtime))
        } else {
            None
        };
        Ok(())
    }

    pub fn evidence(&self) -> Result<Stats, String> {
        let mut report = self.stats.clone();
        if let (Some(runtime), Some(setup), Some(summary)) =
            (&self.coupled, &self.plant.rig, &mut report.linkage)
        {
            runtime.finish(setup, summary)?;
        }
        Ok(report)
    }

    pub fn write(&mut self, levels: &[f64]) {
        self.held.copy_from_slice(levels);
    }
    pub fn release(&mut self) {
        self.held.fill(0.);
    }

    /// Replace commands by time-averaged effective effort and the single
    /// impulse actually delivered. Held actions survive only while included.
    pub fn advance(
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
        let (rates, members) = rest.split_at_mut(n);
        if let Some(setup) = &self.plant.rig {
            let start = 2 * self.plant.roles.len();
            members[start..start + setup.links.len()].fill(0.);
        }
        while now < end {
            if self.stats.steps.is_multiple_of(8) && stop() {
                return Err("Physical preview cancelled".into());
            }
            let step = (end - now).min(1_000_000);
            let dt = step as f64 * 1e-9;
            let part = step as f64 / (end - start) as f64;
            if let Some(runtime) = &mut self.coupled {
                runtime.step(
                    &self.plant,
                    positions,
                    rates,
                    members,
                    &mut self.held,
                    levels,
                    now,
                    step,
                    part,
                    &mut self.stats,
                )?;
                now += step;
                self.stats.steps += 1;
                continue;
            }
            let mut cursor = 0;
            for (index, r) in self.plant.roles.iter().enumerate() {
                let body = self.plant.body(r);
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
                if r.free {
                    let q = fields::quaternion(triple(&pos[3..]))?;
                    let lever = doc::rotate(q, body.lever_m);
                    let force = bound(triple(drive), s.max_force_n, stats)?;
                    let impulse = bound(triple(pulse), s.max_impulse_ns, stats)?;
                    let moment_nm = moment(lever, force)?;
                    let turn = moment(lever, impulse)?;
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
                    let field = if in_scope {
                        self.plant.field(r, point, triple(rate), now)?
                    } else {
                        [0.; 3]
                    };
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
                        let (distance, work) = step_axis(
                            &mut rate[i],
                            body,
                            mass,
                            pulse[i],
                            drive[i],
                            body.joint_load,
                            dt,
                        )?;
                        let proposed = pos[i] + distance;
                        pos[i] = proposed.clamp(axis.channel.min, axis.channel.max);
                        if pos[i] != proposed {
                            rate[i] = 0.;
                            stats.bounded += 1;
                        }
                        stats.absolute_work_j += work;
                        levels[j] += part * drive[i];
                        levels[n + j] += pulse[i];
                    }
                }
                pulse.fill(0.);
                let next = r.point(pos);
                let active = self.plant.included(r, next, now + step, in_scope);
                let crossing = !active
                    && !in_scope
                    && self.plant.settings.area.as_ref().is_some_and(|a| {
                        a.selection().matches(body.listed, true, body.excluded)
                            && a.crossed(point, next, now, now + step)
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
                    drive.fill(0.);
                }
                members[k] = f64::from(u8::from(active));
                cursor += count;
            }
            now += step;
            self.stats.steps += 1;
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
) -> Result<(f64, f64), String> {
    let before = *rate;
    let jumped = before + impulse / mass;
    *rate = (jumped + dt * (effort + load) / mass) * (-dt * b.damping_per_s).exp();
    let distance = 0.5 * (jumped + *rate) * dt;
    let work = (0.5 * impulse * (before + jumped)).abs() + (distance * effort).abs();
    if ![distance, work, *rate].into_iter().all(f64::is_finite) {
        return Err("Invalid physical step".into());
    }
    Ok((distance, work))
}
