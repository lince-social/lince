//! Resolve named Areas once. Membership follows parent order and force
//! accumulation follows name order, independent of JSON object order.
use super::super::{Channel, Field, readback::FIELD_WIDTH};
use super::{Area, Body, Plant, Stats, bound, bound_factor, doc, finite, membership, nonnegative};

type Interval = Option<[f64; 2]>;

fn intersection(a: Interval, b: Interval) -> Interval {
    let [lo, hi] = a?;
    let [start, end] = b?;
    let pair = [lo.max(start), hi.min(end)];
    (pair[0] <= pair[1]).then_some(pair)
}

/// The sweep is relative to each moving frame. Only simultaneous occupancy
/// counts, even if both the parent and child are crossed within one step.
#[derive(Clone, Copy)]
pub(super) struct Sweep {
    pub before: [f64; 3],
    pub after: [f64; 3],
    pub start: u64,
    pub end: u64,
}

impl Sweep {
    pub(super) fn window(self, area: &Area, listed: bool, excluded: bool, prior: bool) -> Interval {
        if excluded {
            return None;
        }
        if area.selection().matches(listed, false, false) {
            return Some([0., 1.]);
        }
        if !area.selection().matches(listed, true, false) {
            return None;
        }
        let a = area.volume(self.start).local(self.before);
        let b = area.volume(self.end).local(self.after);
        let margin = if prior { area.margin_m } else { -area.margin_m };
        let mut interval = Some([0., 1.]);
        for ((from, to), half) in a.into_iter().zip(b).zip(area.half_m) {
            let half = half + margin;
            if from == to {
                if from.abs() > half {
                    return None;
                }
            } else {
                let left = (-half - from) / (to - from);
                let right = (half - from) / (to - from);
                interval = intersection(interval, Some([left.min(right), left.max(right)]));
            }
        }
        interval
    }
}

#[derive(Clone)]
struct Layer {
    spec: Field,
    parent: Option<usize>,
    drive: Option<usize>,
    force: [f64; 3],
    applied: f64,
    mass: Option<f64>,
    reaction: [f64; 3],
    pending: [f64; 3],
    velocity: [f64; 3],
}

#[derive(Clone, Copy, Default)]
struct Member {
    listed: bool,
    excluded: bool,
    active: bool,
    generation: u64,
    window: Interval,
    gain: f64,
}

impl Member {
    fn gain_for(&self, layer: &Layer) -> f64 {
        if !self.active {
            0.
        } else if layer.drive.is_some() {
            self.gain
        } else {
            1.
        }
    }
}

#[derive(Clone, Default)]
struct Subject {
    members: Vec<Member>,
    sum: [f64; 3],
    resultant: [f64; 3],
}

#[derive(Clone, Default)]
pub(in crate::geist::control::scene::motion) struct Layers {
    layers: Vec<Layer>,
    order: Vec<usize>,
    subjects: Vec<Subject>,
    pub(super) drives: usize,
}

impl Layers {
    /// Field descriptions, masks and the traversal order are immutable.
    /// Retain only the mutable state of a complete communication point.
    pub(super) fn restore(&mut self, src: &Self) {
        for (a, b) in self.layers.iter_mut().zip(&src.layers) {
            a.applied = b.applied;
            a.reaction = b.reaction;
            a.pending = b.pending;
            a.velocity = b.velocity;
        }
        for (a, b) in self.subjects.iter_mut().zip(&src.subjects) {
            a.members.copy_from_slice(&b.members);
            a.sum = b.sum;
            a.resultant = b.resultant;
        }
    }

    pub(in crate::geist::control::scene::motion) fn new(p: &Plant) -> Result<Self, String> {
        let fields = &p.settings.fields;
        if p.settings.force_sources() == 0 {
            return Ok(Self::default());
        }
        if fields.len() > 32 || fields.len() * p.roles.len() > 1024 {
            return Err("Use at most 32 fields and 1024 field and body pairs".into());
        }
        let mut layers = Vec::with_capacity(fields.len());
        let mut drives = 0;
        for (name, field) in fields {
            field.area.validate()?;
            if name.is_empty()
                || name.len() > 64
                || name.contains(['.', ' '])
                || name.contains(char::is_control)
                || !finite(field.force_n)
                || !nonnegative(field.max_force_n)
                || !(0.0..=1.0).contains(&field.immersion)
                || field
                    .listed
                    .iter()
                    .flatten()
                    .chain(&field.excluded)
                    .any(|id| !p.roles.iter().any(|r| r.selection == *id))
            {
                return Err(
                    "Check field names, writable selections, immersion and force limits".into(),
                );
            }
            let parent = field
                .within
                .as_ref()
                .map(|key| {
                    fields
                        .keys()
                        .position(|k| k == key)
                        .ok_or("Missing enclosing field")
                })
                .transpose()?;
            let drive = field.driven.then(|| {
                drives += 1;
                drives - 1
            });
            let [x, y, z] = field.force_n;
            let [x, y] = field.area.volume(0).frame.dir_to_world([x, y]);
            layers.push(Layer {
                spec: field.clone(),
                parent,
                drive,
                force: [x, y, z],
                applied: 0.,
                mass: p.settings.medium_kg.get(name).copied(),
                velocity: field.area.velocity_m_s,
                pending: [0.; 3],
                reaction: [0.; 3],
            });
        }
        let mut order = Vec::with_capacity(layers.len());
        while order.len() < layers.len() {
            let i = (0..layers.len())
                .find(|i| {
                    !order.contains(i)
                        && layers[*i]
                            .parent
                            .is_none_or(|parent| order.contains(&parent))
                })
                .ok_or("An Area cannot contain itself through nested fields")?;
            order.push(i);
        }
        let mut subjects = Vec::with_capacity(p.roles.len());
        for r in &p.roles {
            let body = p.body(r);
            let root = p.settings.area.as_ref();
            let mut spatial = root.is_some_and(Area::has_load);
            let mut members = Vec::with_capacity(layers.len());
            for layer in &layers {
                let f = &layer.spec;
                let listed = f
                    .listed
                    .as_ref()
                    .map_or(body.listed, |set| set.contains(&r.selection));
                let excluded = body.excluded || f.excluded.contains(&r.selection);
                spatial |= f.area.selection().matches(listed, true, excluded)
                    && (f.force_n != [0.; 3] || f.area.has_load());
                members.push(Member {
                    listed,
                    excluded,
                    ..Member::default()
                });
            }
            if !r.free
                && p.rig.is_none()
                && spatial
                && root.map_or(body.listed && !body.excluded, |a| {
                    a.selection().matches(body.listed, true, body.excluded)
                })
            {
                return Err(
                    "Use a coupled mechanism for spatial loads on a joint or exclude the role"
                        .into(),
                );
            }
            subjects.push(Subject {
                members,
                ..Subject::default()
            });
        }
        Ok(Self {
            layers,
            order,
            subjects,
            drives,
        })
    }

    pub(in crate::geist::control::scene::motion) fn channels(
        &mut self,
        p: &Plant,
        inputs: &mut Vec<Channel>,
        outputs: &mut Vec<Channel>,
        values: &mut Vec<Option<f64>>,
    ) -> Result<(), String> {
        for (name, field) in &p.settings.fields {
            if field.driven {
                outputs.push(Channel::real(format!("field.{name}.gain"), "1", 0., 1.));
            }
        }
        for (i, r) in p.roles.iter().enumerate() {
            let role = format!("role{}", r.selection);
            for name in p.settings.fields.keys() {
                let key = format!("{role}.field.{name}");
                inputs.push(Channel::boolean(format!("{key}.active")));
                inputs.push(Channel::integer(format!("{key}.generation"), 0, i32::MAX));
                inputs.push(Channel::real(format!("{key}.gain"), "1", 0., 1.));
            }
            for stage in ["sum", "resultant"] {
                for axis in ["x", "y", "z"] {
                    inputs.push(Channel::real(
                        format!("{role}.force.{stage}.{axis}"),
                        "N",
                        -1e60,
                        1e60,
                    ));
                }
            }
            self.reset_role(p, i, r.origin, p.included(r, r.origin, 0, false))?;
        }
        let mut readings = vec![0.; self.width()];
        self.read(&mut readings);
        values.extend(readings.into_iter().map(Some));
        Ok(())
    }

    pub(super) fn width(&self) -> usize {
        self.subjects.len() * (self.layers.len() * FIELD_WIDTH + 6)
    }

    pub(super) fn read(&self, into: &mut [f64]) {
        for (s, values) in self
            .subjects
            .iter()
            .zip(into.chunks_exact_mut(FIELD_WIDTH * self.layers.len() + 6))
        {
            for ((m, layer), field) in s.members.iter().zip(&self.layers).zip(values.chunks_exact_mut(FIELD_WIDTH)) {
                field[0] = f64::from(u8::from(m.active));
                field[1] = m.generation as f64;
                field[2] = m.gain_for(layer);
            }
            let n = FIELD_WIDTH * self.layers.len();
            values[n..n + 3].copy_from_slice(&s.sum);
            values[n + 3..].copy_from_slice(&s.resultant);
        }
    }

    pub(super) fn reset_role(
        &mut self,
        p: &Plant,
        index: usize,
        point: [f64; 3],
        active: bool,
    ) -> Result<(), String> {
        if self.subjects.is_empty() {
            return Ok(());
        }
        let subject = &mut self.subjects[index];
        subject.sum = [0.; 3];
        subject.resultant = [0.; 3];
        for m in &mut subject.members {
            m.gain = 0.;
            m.active = false;
            m.generation = 0;
        }
        let sweep = Sweep {
            before: point,
            after: point,
            start: 0,
            end: 0,
        };
        self.update(p, index, sweep, false, active)
    }

    pub(super) fn update(
        &mut self,
        p: &Plant,
        index: usize,
        sweep: Sweep,
        was: bool,
        active: bool,
    ) -> Result<(), String> {
        if self.layers.is_empty() {
            return Ok(());
        }
        let body = p.body(&p.roles[index]);
        let root = p.settings.area.as_ref().map_or_else(
            || active.then_some([0., 1.]),
            |area| sweep.window(area, body.listed, body.excluded, was),
        );
        let mut immersed = if active
            && p.settings
                .area
                .as_ref()
                .is_some_and(|a| a.density_kg_m3 > 0.)
        {
            1.
        } else {
            0.
        };
        let members = &mut self.subjects[index].members;
        for &i in &self.order {
            let layer = &self.layers[i];
            let (parent, parent_window) = layer
                .parent
                .map_or((active, root), |k| (members[k].active, members[k].window));
            let m = &mut members[i];
            let area = &layer.spec.area;
            let inside = area.volume(sweep.end).inside(sweep.after, m.active);
            let next = parent && area.selection().matches(m.listed, inside, m.excluded);
            let own = sweep.window(area, m.listed, m.excluded, m.active);
            m.window = intersection(own, parent_window);
            if !m.active && (next || (sweep.end != 0 && m.window.is_some())) {
                m.generation += 1;
            }
            if !next || !m.active {
                m.gain = 0.;
            }
            m.active = next;
            if next && area.density_kg_m3 > 0. {
                immersed += layer.spec.immersion;
            }
        }
        // Validate coverage even at zero displacement. A prepared operation
        // can change the displaced volume at the very next boundary.
        if immersed > 1. + 1e-12 {
            return Err("Overlapping media displace more than one body volume".into());
        }
        Ok(())
    }

    pub(super) fn write(&mut self, commands: &[f64]) {
        for s in &mut self.subjects {
            for (layer, m) in self.layers.iter().zip(&mut s.members) {
                if let Some(drive) = layer.drive {
                    m.gain = if m.active { commands[drive] } else { 0. };
                }
            }
        }
    }

    pub(in crate::geist::control::scene::motion) fn withdraw(&mut self, role: usize) {
        if let Some(subject) = self.subjects.get_mut(role) {
            for m in &mut subject.members {
                m.gain = 0.;
            }
        }
    }

    pub(super) fn release(&mut self) {
        for s in &mut self.subjects {
            for m in &mut s.members {
                m.gain = 0.;
            }
        }
        for layer in &mut self.layers {
            layer.applied = 0.;
        }
    }

    pub(super) fn reset_media(&mut self) {
        for layer in &mut self.layers {
            layer.velocity = layer.spec.area.velocity_m_s;
            layer.pending = [0.; 3];
            layer.reaction = [0.; 3];
        }
    }

    pub(super) fn media(&self, plant: &Plant) -> Vec<super::MediumReading> {
        plant.settings.fields.keys().zip(&self.layers).filter_map(|(name, l)| {
            let mass_kg = l.mass?;
            let energy_change_j = 0.5 * mass_kg * l.velocity.iter()
                .zip(l.spec.area.velocity_m_s).map(|(v, u)| v*v - u*u).sum::<f64>();
            Some(super::MediumReading {
                field: name.clone(), mass_kg, velocity_m_s: l.velocity,
                reaction_ns: l.reaction, energy_change_j,
            })
        }).collect()
    }

    pub(super) fn collect(&mut self, levels: &mut [f64], part: f64, dt: f64) -> Result<(), String> {
        for layer in &mut self.layers {
            if let Some(mass) = layer.mass {
                // Publish only after every body has seen the same fluid
                // velocity. Use the bounded resultant, never the raw request.
                for i in 0..3 {
                    layer.reaction[i] += dt * layer.pending[i];
                    layer.velocity[i] = layer.spec.area.velocity_m_s[i] + layer.reaction[i] / mass;
                    layer.pending[i] = 0.;
                }
                if !finite(layer.velocity) {
                    return Err("Reaction exceeded the fluid velocity domain".into());
                }
            }
            if let Some(drive) = layer.drive {
                levels[drive] += part * layer.applied;
                layer.applied = 0.;
            }
        }
        Ok(())
    }

    /// Return the bounded effort in its original parent frame and the
    /// field in the root frame. A shared saturation scales both, preserving
    /// attribution for mechanical work and for the lever-arm torque.
    pub(super) fn resolve(
        &mut self,
        p: &Plant,
        index: usize,
        sample: Sample<'_>,
        drive: [f64; 3],
        active: bool,
        stats: &mut Stats,
    ) -> Result<([f64; 3], [f64; 3]), String> {
        let mut field = [0.; 3];
        if self.subjects.is_empty() {
            return Ok((drive, field));
        }
        if active && let Some(area) = &p.settings.area {
            field = sample.force(area, area.velocity_m_s, 1., p.settings.gravity_m_s2)?;
        }
        let subject = &mut self.subjects[index];
        let mut reactions = [[0.; 3]; 32];
        for (j, (layer, m)) in self.layers.iter_mut().zip(&subject.members).enumerate() {
            if !m.active || !active {
                continue;
            }
            let gain = m.gain_for(layer);
            if gain == 0. {
                continue;
            }
            let load = sample.force(
                &layer.spec.area,
                layer.velocity,
                layer.spec.immersion,
                p.settings.gravity_m_s2,
            )?;
            let part = bound(
                std::array::from_fn(|i| gain * (load[i] + layer.force[i])),
                layer.spec.max_force_n,
                stats,
            )?;
            for i in 0..3 {
                field[i] += part[i];
            }
            reactions[j] = part;
            layer.applied = gain;
        }
        let world = doc::rotate(p.roles[index].parent_q, drive);
        let sum = std::array::from_fn(|i| world[i] + field[i]);
        let factor = bound_factor(sum, p.settings.max_force_n, stats)?;
        for (layer, opposite) in self.layers.iter_mut().zip(reactions) {
            if layer.mass.is_some() {
                for i in 0..3 {
                    layer.pending[i] -= factor * opposite[i];
                }
            }
        }
        subject.sum = sum;
        subject.resultant = sum.map(|v| v * factor);
        Ok((drive.map(|x| x * factor), field.map(|x| x * factor)))
    }
}

pub(super) struct Sample<'a> {
    pub point: [f64; 3],
    pub velocity: [f64; 3],
    pub body: &'a Body,
    pub now: u64,
}

impl Sample<'_> {
    /// Immersion scales displacement and relative drag together.
    fn force(&self, a: &Area, velocity: [f64; 3], immersion: f64, gravity: [f64; 3]) -> Result<[f64; 3], String> {
        let mut force = a.volume(self.now).field(
            self.point,
            self.now,
            membership::Wave {
                width_m: a.wave_width_m,
                metres_per_s: a.wave_speed_m_s,
                magnitude_n: a.wave_force_n,
            },
        )?;
        for (i, f) in force.iter_mut().enumerate() {
            *f += membership::drag(
                a.drag_ns_per_m,
                immersion,
                self.velocity[i] - velocity[i],
                false,
                None,
            )?;
            *f -= a.density_kg_m3 * self.body.displaced_m3 * immersion * gravity[i];
        }
        Ok(force)
    }
}
