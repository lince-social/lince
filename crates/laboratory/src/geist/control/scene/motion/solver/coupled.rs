//! The selected contacts and constraints form one Rapier island graph. Only
//! the private numerical state crosses the solver boundary. The final pose
//! still has to satisfy the authoring owner's independent native checks.
mod revision;
use super::super::mechanism::{Setup, inverse, minus, norm, plus};
use super::{Layers, Plant, Sample, Stats, Sweep, bound, doc, fields, moment, triple};
use lince_dynamics::jointed::{
    BodyDef, BodyState, Contact, Fixture, HingeDef, Mass, Mode,
    driven::{Driven, Initial, Load},
};
use lince_scene::lsq;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct JointReading {
    pub name: String,
    pub parts: [usize; 2],
    pub angle_rad: f64,
    pub rate_rad_s: f64,
    pub gap_m: f64,
    pub peak_gap_m: f64,
    pub peak_axis_error_rad: f64,
    pub force_n: f64,
    pub peak_force_n: f64,
    pub moment_nm: f64,
    pub peak_moment_nm: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Response {
    pub contacts: u64,
    pub normal_impulse_ns: f64,
    pub peak_contact_ns: f64,
    pub peak_pair: Option<[usize; 2]>,
    pub joints: Vec<JointReading>,
    pub initial_freedom: usize,
    pub final_freedom: usize,
    pub singular: bool,
}

#[derive(Clone, Copy)]
struct Participant {
    index: usize,
    role: usize,
    offset: usize,
    last: BodyState,
    load: Load,
    field: [f64; 3],
}
#[derive(Clone)]
struct Joint {
    indices: [usize; 2],
    roles: [Option<usize>; 2],
    port: usize,
    authored: Option<usize>,
    before_rate: f64,
    effort: f64,
    pulse: f64,
}
#[derive(Clone)]
pub(in crate::geist::control::scene::motion) struct Runtime {
    world: Driven,
    origin: [f64; 3],
    moving: Vec<Participant>,
    pins: Vec<Joint>,
    offsets: Vec<Option<usize>>,
    loads: usize,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

impl Runtime {
    pub(super) fn new(p: &Plant, setup: &Setup, state: &[f64]) -> Result<(Self, Response), String> {
        let spec = p
            .settings
            .mechanism
            .as_ref()
            .ok_or("Missing coupled solver settings")?;
        let origin = setup.links[0].origin;
        let mut bodies = Vec::with_capacity(setup.links.len());
        let mut initial = Vec::with_capacity(setup.links.len());
        let mut offsets = vec![None; setup.links.len()];
        let mut moving = Vec::with_capacity(p.roles.len());
        let mut indices = vec![None; setup.links.len()];
        let mut cursor = 0;
        for (role, r) in p.roles.iter().enumerate() {
            let i = setup.index(r.selection)?;
            indices[i] = Some((role, cursor));
            cursor += r.axes.len();
        }
        let rates = &state[cursor..2 * cursor];
        for (i, link) in setup.links.iter().enumerate() {
            let proxy = &spec.boxes[&link.selection];
            let mut pos = BodyState {
                at: minus(link.origin, origin),
                rotation: link.rotation,
                velocity: [0.; 3],
                spin: [0.; 3],
            };
            let (mode, mass, damping) = if let Some((role, offset)) = indices[i] {
                let r = &p.roles[role];
                let b = p.body(r);
                if r.free {
                    pos.at = minus(r.point(&state[offset..]), origin);
                    pos.rotation = doc::multiply(
                        r.parent_q,
                        fields::quaternion(triple(&state[offset + 3..]))?,
                    );
                    pos.velocity = doc::rotate(r.parent_q, triple(&rates[offset..]));
                    pos.spin = doc::rotate(r.parent_q, triple(&rates[offset + 3..]));
                } else if state[offset] != r.axes[0].start {
                    return Err("Move an authored joint through its owner before starting a coupled rollout".into());
                }
                offsets[i] = Some(moving.len() * 6);
                moving.push(Participant {
                    index: i,
                    role,
                    offset,
                    last: pos,
                    load: Load::default(),
                    field: [0.; 3],
                });
                (
                    Mode::Dynamic,
                    Mass {
                        kilograms: b.mass_kg,
                        inertia: proxy.inertia_kg_m2.unwrap_or([b.inertia_kg_m2; 3]),
                        provenance: "Declared physical properties".into(),
                    },
                    b.damping_per_s,
                )
            } else {
                (
                    Mode::Fixed,
                    Mass {
                        kilograms: 1.,
                        inertia: [1.; 3],
                        provenance: "Fixed support".into(),
                    },
                    0.,
                )
            };
            bodies.push(BodyDef {
                source: link.selection as u128,
                name: format!("role{}", link.selection),
                mode,
                half: proxy.half_m,
                at: pos.at,
                turn: 0.,
                mass,
                contact: Contact {
                    friction: proxy.friction,
                    restitution: proxy.restitution,
                },
            });
            initial.push(Initial {
                rotation: pos.rotation,
                velocity: pos.velocity,
                spin: pos.spin,
                damping,
                memberships: proxy.memberships,
                filter: proxy.filter,
            });
        }
        let mut hinges = Vec::with_capacity(setup.pins.len());
        let mut pins = Vec::with_capacity(setup.pins.len());
        let mut report = Response::default();
        for (i, h) in setup.pins.iter().enumerate() {
            let pair = [setup.index(h.parts[0])?, setup.index(h.parts[1])?];
            let roles = pair.map(|k| indices[k].map(|v| v.0));
            let (port, authored) = if i < spec.hinges.len() {
                (cursor + i, None)
            } else {
                let (role, offset) = indices[pair[1]].ok_or("Expected a movable hinge endpoint")?;
                if p.roles[role].free {
                    return Err("Expected an authored revolute endpoint".into());
                }
                (offset, Some(role))
            };
            let [a, b] = pair;
            let left = plus(
                bodies[a].at,
                doc::rotate(initial[a].rotation, h.anchors_m[0]),
            );
            let right = plus(
                bodies[b].at,
                doc::rotate(initial[b].rotation, h.anchors_m[1]),
            );
            if norm(minus(left, right)) > spec.closure_m {
                return Err(format!("Initial pose conflicts with hinge {}", h.name));
            }
            if authored.is_some() {
                let spin = plus(initial[a].spin, h.axis.map(|v| v * rates[port]));
                let anchor_speed = plus(
                    initial[a].velocity,
                    moment(initial[a].spin, minus(left, bodies[a].at))?,
                );
                initial[b].spin = spin;
                initial[b].velocity =
                    minus(anchor_speed, moment(spin, minus(right, bodies[b].at))?);
            }
            hinges.push(HingeDef {
                name: h.name.clone(),
                bodies: pair,
                anchors: h.anchors_m,
                axis: h.axis,
                limits: h.limits_rad,
            });
            report.joints.push(JointReading {
                name: h.name.clone(),
                parts: h.parts,
                ..Default::default()
            });
            pins.push(Joint {
                indices: pair,
                roles,
                port,
                authored,
                before_rate: 0.,
                effort: 0.,
                pulse: 0.,
            });
        }
        let fixture = Fixture {
            bodies,
            hinges,
            // This runtime drives revolute pins alone; a general mate reaches the rigid world
            // through `jointed::MateDef`, which nothing here authors.
            mates: Vec::new(),
            step: 0.001,
            gravity: p.settings.gravity_m_s2,
        };
        let world = Driven::new(fixture, &initial, spec.iterations).map_err(|e| e.to_string())?;
        let runtime = Self {
            world,
            origin,
            moving,
            pins,
            offsets,
            loads: p.drives(),
        };
        // Rank is recomputed only at the ends of a trial, never per microstep.
        report.initial_freedom = runtime.freedom(setup)?;
        report.final_freedom = report.initial_freedom;
        report.singular = runtime.singular(report.initial_freedom);
        Ok((runtime, report))
    }

    fn singular(&self, freedom: usize) -> bool {
        if self.pins.len() != 4 || self.offsets.len() != 4 || self.moving.len() != 3 {
            return false;
        }
        let mut degree = [0; 4];
        for pin in &self.pins {
            for i in pin.indices {
                degree[i] += 1;
            }
        }
        degree == [2; 4] && freedom != 1
    }

    // Linearized hinge equation: both anchor velocities must agree and
    // relative angular velocity must be parallel to the hinge axis. Fixed
    // supports contribute no columns. Rank also handles redundant loop rows.
    fn jacobian(&self, setup: &Setup) -> Result<lsq::Matrix, String> {
        let width = self.moving.len() * 6;
        let mut m = lsq::Matrix::zeros(self.pins.len() * 6, width);
        for (i, pin) in self.pins.iter().enumerate() {
            let axis = self.world.reaction(i).ok_or("Missing hinge")?.axis;
            for (side, &index) in pin.indices.iter().enumerate() {
                let Some(col) = self.offsets[index] else {
                    continue;
                };
                let sign = if side == 0 { 1. } else { -1. };
                let q = self
                    .world
                    .state(index)
                    .ok_or("Missing rigid participant")?
                    .rotation;
                let arm = doc::rotate(q, setup.pins[i].anchors_m[side]);
                for axis_index in 0..3 {
                    let mut unit = [0.; 3];
                    unit[axis_index] = sign;
                    m.set(i * 6 + axis_index, col + axis_index, sign);
                    let translation = moment(unit, arm)?;
                    let angular = moment(unit, axis)?;
                    for row in 0..3 {
                        m.set(i * 6 + row, col + 3 + axis_index, translation[row]);
                        // Row normalization must not magnify roundoff on
                        // the redundant component of a planar hinge.
                        if angular[row].abs() > 1e-12 {
                            m.set(i * 6 + 3 + row, col + 3 + axis_index, angular[row]);
                        }
                    }
                }
            }
        }
        Ok(m)
    }

    fn freedom(&self, setup: &Setup) -> Result<usize, String> {
        let m = self.jacobian(setup)?;
        Ok(m.cols().saturating_sub(lsq::rank(&m, lsq::RANK_TOLERANCE)))
    }

    pub(super) fn finish(&self, setup: &Setup, report: &mut Response) -> Result<(), String> {
        report.final_freedom = self.freedom(setup)?;
        report.singular |=
            self.singular(report.final_freedom) || report.final_freedom != report.initial_freedom;
        Ok(())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Pass disjoint slices of the preallocated solver buffers without copying them"
    )]
    pub(super) fn step(
        &mut self,
        p: &Plant,
        positions: &mut [f64],
        rates: &mut [f64],
        sensors: &mut [f64],
        layers: &mut Layers,
        schedule: &super::Schedule,
        held: &mut [f64],
        levels: &mut [f64],
        now: u64,
        step: u64,
        part: f64,
        membership: &mut super::MembershipLog,
        stats: &mut Stats,
    ) -> Result<(), String> {
        let s = &p.settings;
        let setup = p.rig.as_ref().ok_or("Missing linkage")?;
        let spec = s.mechanism.as_ref().ok_or("Missing mechanism")?;
        let dt = step as f64 * 1e-9;
        let (members, readings) = sensors.split_at_mut(2 * p.roles.len());
        let (contacts, reactions) = readings.split_at_mut(setup.links.len());
        let (forces, kicks) = held.split_at_mut(self.loads);
        let (effective, pulses) = levels.split_at_mut(self.loads);
        for moving in &mut self.moving {
            let old = self.world.state(moving.index).ok_or("Missing rigid body")?;
            moving.last = old;
            let r = &p.roles[moving.role];
            let body = schedule.body(p, moving.role);
            let is_active = members[moving.role * 2] != 0.;
            let mut load = Load::default();
            let direct = if r.free && is_active {
                bound(triple(&forces[moving.offset..]), s.max_force_n, stats)?
            } else {
                [0.; 3]
            };
            let (force, field) = layers.resolve(
                p,
                moving.role,
                Sample {
                    point: plus(self.origin, old.at),
                    velocity: old.velocity,
                    body,
                    now,
                },
                direct,
                is_active,
                stats,
            )?;
            moving.field = field;
            if r.free {
                let offset = moving.offset;
                let drive = &mut forces[offset..offset + 6];
                let pulse = &mut kicks[offset..offset + 6];
                if !is_active {
                    if drive.iter().chain(pulse.iter()).any(|&v| v != 0.) {
                        stats.masked += 1;
                    }
                    drive.fill(0.);
                    pulse.fill(0.);
                }
                let impulse = bound(triple(pulse), s.max_impulse_ns, stats)?;
                let lever = doc::rotate(
                    doc::multiply(inverse(r.parent_q), old.rotation),
                    body.lever_m,
                );
                let torque = bound(
                    plus(triple(&drive[3..]), moment(lever, force)?),
                    s.max_torque_nm,
                    stats,
                )?;
                let spin = bound(
                    plus(triple(&pulse[3..]), moment(lever, impulse)?),
                    s.max_angular_impulse_nms,
                    stats,
                )?;
                load = Load {
                    force: doc::rotate(r.parent_q, force),
                    torque: doc::rotate(r.parent_q, torque),
                    impulse: doc::rotate(r.parent_q, impulse),
                    angular_impulse: doc::rotate(r.parent_q, spin),
                };
                for i in 0..3 {
                    effective[offset + i] += force[i] * part;
                    effective[offset + 3 + i] += torque[i] * part;
                    pulses[offset + i] += impulse[i];
                    pulses[offset + 3 + i] += spin[i];
                }
                pulse.fill(0.);
            }
            moving.load = load;
            load.force = plus(load.force, moving.field);
            self.world
                .load(moving.index, load)
                .map_err(|e| e.to_string())?;
        }
        for (i, pin) in self.pins.iter_mut().enumerate() {
            let j = pin.port;
            if !pin
                .roles
                .iter()
                .flatten()
                .all(|role| members[*role * 2] != 0.)
            {
                if forces[j] != 0. || kicks[j] != 0. {
                    stats.masked += 1;
                }
                forces[j] = 0.;
                kicks[j] = 0.;
            }
            let before = self.world.reaction(i).ok_or("Missing hinge")?;
            pin.before_rate = before.rate;
            pin.effort = forces[j];
            pin.pulse = kicks[j];
            let bias = pin.authored.map_or(0., |k| schedule.body(p, k).joint_load);
            self.world
                .motor(i, pin.effort + bias, pin.pulse)
                .map_err(|e| e.to_string())?;
            effective[j] += part * pin.effort;
            pulses[j] += pin.pulse;
            kicks[j] = 0.;
        }
        self.world.step(step).map_err(|e| e.to_string())?;
        let report = stats.linkage.as_mut().ok_or("Missing linkage evidence")?;
        self.world.contacts(|a, b, impulse| {
            contacts[a] += impulse;
            contacts[b] += impulse;
            report.contacts += 1;
            report.normal_impulse_ns += impulse;
            if impulse > report.peak_contact_ns {
                report.peak_contact_ns = impulse;
                report.peak_pair = Some([setup.links[a].selection, setup.links[b].selection]);
            }
        });
        for m in &self.moving {
            let r = &p.roles[m.role];
            let body = p.body(r);
            let current = self.world.state(m.index).ok_or("Rigid body retired")?;
            let distance = minus(current.at, m.last.at);
            stats.field_work_j += dot(m.field, distance);
            let spin = plus(current.spin, m.last.spin).map(|v| v * 0.5);
            let speed = plus(current.velocity, m.last.velocity).map(|v| v * 0.5);
            stats.absolute_work_j += dot(m.load.force, distance).abs()
                + (dot(m.load.torque, spin) * dt).abs()
                + dot(m.load.impulse, speed).abs()
                + dot(m.load.angular_impulse, spin).abs();
            let start = plus(self.origin, m.last.at);
            let next = plus(self.origin, current.at);
            if !super::finite(next) {
                return Err("Rigid dynamics left its numerical domain".into());
            }
            let k = 2 * m.role;
            let was = members[k] != 0.;
            let active = p.included(r, next, now + step, was);
            let crossing = !active
                && !was
                && s.area.as_ref().is_some_and(|area| {
                    Sweep {
                        before: start,
                        after: next,
                        start: now,
                        end: now + step,
                    }
                    .window(area, body.listed, body.excluded, false)
                    .is_some()
                });
            if was != active || crossing {
                stats.last_change_ns = Some(now + step);
            }
            if crossing {
                stats.swept_visits += 1;
            }
            if (active && !was) || crossing {
                members[k + 1] += 1.;
                stats.entries += 1;
            }
            if (!active && was) || crossing {
                stats.exits += 1;
                forces[m.offset..m.offset + r.axes.len()].fill(0.);
                for pin in &self.pins {
                    if pin.roles.contains(&Some(m.role)) {
                        forces[pin.port] = 0.;
                    }
                }
            }
            if active != was || crossing {
                membership.change(p, r, members[k + 1] as u64,
                    Sweep { before: start, after: next, start: now, end: now + step }, active, crossing);
            }
            members[k] = f64::from(u8::from(active));
            layers.update(
                p,
                m.role,
                Sweep {
                    before: start,
                    after: next,
                    start: now,
                    end: now + step,
                },
                was,
                active,
            )?;
            if r.free {
                let frame = inverse(r.parent_q);
                let delta = doc::rotate(frame, minus(next, r.origin));
                for i in 0..3 {
                    positions[m.offset + i] = r.axes[i].start + delta[i] / r.parent_scale;
                }
                let angle = fields::rotation_vector(doc::multiply(frame, current.rotation));
                positions[m.offset + 3..m.offset + 6].copy_from_slice(&angle);
                rates[m.offset..m.offset + 3]
                    .copy_from_slice(&doc::rotate(frame, current.velocity));
                rates[m.offset + 3..m.offset + 6]
                    .copy_from_slice(&doc::rotate(frame, current.spin));
            }
        }
        for (i, pin) in self.pins.iter().enumerate() {
            let value = self.world.reaction(i).ok_or("Missing reaction")?;
            let joint = &mut report.joints[i];
            if value.closure_m > spec.closure_m
                || value.axis_error_rad > spec.axis_error_rad
                || ![
                    value.closure_m,
                    value.axis_error_rad,
                    value.force_n,
                    value.moment_nm,
                    value.angle,
                    value.rate,
                ]
                .into_iter()
                .all(f64::is_finite)
            {
                return Err(format!(
                    "Hinge {} exceeds closure at {} ns · {} m · {} rad",
                    joint.name,
                    now + step,
                    value.closure_m,
                    value.axis_error_rad
                ));
            }
            joint.angle_rad = value.angle;
            joint.rate_rad_s = value.rate;
            joint.gap_m = value.closure_m;
            joint.peak_gap_m = joint.peak_gap_m.max(value.closure_m);
            joint.peak_axis_error_rad = joint.peak_axis_error_rad.max(value.axis_error_rad);
            joint.force_n = value.force_n;
            joint.peak_force_n = joint.peak_force_n.max(value.force_n);
            joint.moment_nm = value.moment_nm;
            joint.peak_moment_nm = joint.peak_moment_nm.max(value.moment_nm);
            reactions[5 * i..5 * i + 5].copy_from_slice(&[
                value.angle,
                value.rate,
                value.closure_m,
                value.force_n,
                value.moment_nm,
            ]);
            let speed = 0.5 * (pin.before_rate + value.rate);
            stats.absolute_work_j += (speed * (pin.effort * dt + pin.pulse)).abs();
            if let Some(role) = pin.authored {
                let axis = &p.roles[role].axes[0];
                let angle = axis.start + value.angle;
                positions[pin.port] = angle.clamp(axis.channel.min, axis.channel.max);
                if (positions[pin.port] - angle).abs() > spec.axis_error_rad {
                    return Err(format!("{} exceeds its authored limits", joint.name));
                }
                rates[pin.port] = value.rate;
            }
        }
        Ok(())
    }
}
