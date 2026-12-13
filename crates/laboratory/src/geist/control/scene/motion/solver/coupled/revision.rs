//! Mass changes take place in the tangent space of one connected linkage.
//! Keep the same poses, original joint frames and allowed generalized
//! momentum. Never project the position to make room for an enlarged box.
use super::super::super::{Body, Redesign, redesign::Frame};
use super::{BodyState, Mass, Plant, Runtime, Setup, doc, dot, inverse, minus, moment, norm, plus};

fn remove_projection(x: &mut [f64], unit: &[f64]) {
    let amount = x.iter().zip(unit).map(|(a, b)| a * b).sum::<f64>();
    for (v, basis) in x.iter_mut().zip(unit) {
        *v -= amount * basis;
    }
}

fn magnitude(values: &[f64]) -> f64 {
    values.iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn kinetic(mass: &Mass, state: &BodyState) -> f64 {
    let spin = doc::rotate(inverse(state.rotation), state.spin);
    let angular = mass
        .inertia
        .into_iter()
        .zip(spin)
        .map(|(i, w)| i * w * w)
        .sum::<f64>();
    0.5 * (mass.kilograms * dot(state.velocity, state.velocity) + angular)
}

fn axes(state: &BodyState) -> [[f64; 3]; 3] {
    [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|axis| doc::rotate(state.rotation, axis))
}

/// Strict overlap on every separating axis of the oriented boxes.
fn overlaps(a: &BodyState, left: [f64; 3], b: &BodyState, right: [f64; 3]) -> Result<bool, String> {
    let (u, v) = (axes(a), axes(b));
    let delta = minus(b.at, a.at);
    let separate = |axis: [f64; 3]| {
        let width = |directions: [[f64; 3]; 3], half: [f64; 3]| {
            directions
                .into_iter()
                .zip(half)
                .map(|(d, h)| h * dot(axis, d).abs())
                .sum::<f64>()
        };
        let length = norm(axis);
        length > 1e-12 && dot(axis, delta).abs() >= width(u, left) + width(v, right)
    };
    for x in u {
        if separate(x) {
            return Ok(false);
        }
        for y in v {
            if separate(y) || separate(moment(x, y)?) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl Runtime {
    pub(in crate::geist::control::scene::motion::solver) fn properties(
        &self,
        role: usize,
    ) -> Result<[f64; 7], String> {
        let m = self
            .moving
            .iter()
            .find(|m| m.role == role)
            .ok_or("Missing property role")?;
        let b = self
            .world
            .properties(m.index)
            .ok_or("Missing contact properties")?;
        let [x, y, z] = b.mass.inertia;
        let [a, b_half, c] = b.half;
        Ok([b.mass.kilograms, x, y, z, a, b_half, c])
    }

    fn resizing(
        &self,
        p: &Plant,
        index: usize,
        states: &[BodyState],
        half: [f64; 3],
    ) -> Result<(), String> {
        let spec = p
            .settings
            .mechanism
            .as_ref()
            .ok_or("Missing contact boxes")?;
        let setup = p.rig.as_ref().ok_or("Missing contact setup")?;
        let old = self.world.properties(index).ok_or("Missing contact box")?;
        if !half.into_iter().zip(old.half).any(|(a, b)| a > b) {
            return Ok(());
        }
        let left = &spec.boxes[&setup.links[index].selection];
        for (i, state) in states.iter().enumerate() {
            if i == index
                || self
                    .pins
                    .iter()
                    .any(|h| h.indices.contains(&i) && h.indices.contains(&index))
            {
                continue;
            }
            let right = &spec.boxes[&setup.links[i].selection];
            if left.memberships & right.filter == 0 || right.memberships & left.filter == 0 {
                continue;
            }
            let other = self.world.properties(i).ok_or("Missing contact partner")?;
            if overlaps(&states[index], half, state, other.half)? {
                return Err(format!(
                    "A larger contact box would penetrate role {} at the change boundary",
                    setup.links[i].selection
                ));
            }
        }
        Ok(())
    }

    fn connected(&self, index: usize) -> Vec<bool> {
        let mut connected = vec![false; self.offsets.len()];
        connected[index] = true;
        let mut queue = vec![index];
        while let Some(i) = queue.pop() {
            for h in self.pins.iter().filter(|pin| pin.indices.contains(&i)) {
                for k in h.indices {
                    if !connected[k] && self.offsets[k].is_some() {
                        connected[k] = true;
                        queue.push(k);
                    }
                }
            }
        }
        connected
    }

    /// Form sqrt(M_new) v in world translation and principal angular axes.
    /// Remove the row space of J inv(sqrt(M_new)) twice for stability at
    /// redundant loop rows. Impulses along each free direction sum to zero.
    fn transfer(
        &self,
        setup: &Setup,
        index: usize,
        mass: &Mass,
        states: &[BodyState],
        connected: &[bool],
    ) -> Result<Vec<[f64; 6]>, String> {
        let mut rates = states
            .iter()
            .map(|s| {
                let [x, y, z] = s.velocity;
                let [u, v, w] = s.spin;
                [x, y, z, u, v, w]
            })
            .collect::<Vec<_>>();
        let original = &self.world.properties(index).ok_or("Missing payload")?.mass;
        if original.kilograms == mass.kilograms && original.inertia == mass.inertia {
            return Ok(rates);
        }
        let j = self.jacobian(setup)?;
        let mut weights = vec![0.; j.cols()];
        let mut target = vec![0.; j.cols()];
        for m in &self.moving {
            if !connected[m.index] {
                continue;
            }
            let k = self.offsets[m.index].ok_or("Missing body columns")?;
            let old = &self.world.properties(m.index).ok_or("Missing mass")?.mass;
            let new = if m.index == index { mass } else { old };
            let s = states[m.index];
            let spin = doc::rotate(inverse(s.rotation), s.spin);
            for i in 0..3 {
                weights[k + i] = new.kilograms.sqrt();
                weights[k + 3 + i] = new.inertia[i].sqrt();
                target[k + i] = old.kilograms * s.velocity[i] / weights[k + i];
                target[k + 3 + i] = old.inertia[i] * spin[i] / weights[k + 3 + i];
            }
        }
        let mut basis: Vec<Vec<f64>> = Vec::with_capacity(j.rows().min(j.cols()));
        let mut row = vec![0.; j.cols()];
        for r in 0..j.rows() {
            row.fill(0.);
            for m in &self.moving {
                if !connected[m.index] {
                    continue;
                }
                let k = self.offsets[m.index].ok_or("Missing joint columns")?;
                let angular = doc::rotate(
                    inverse(states[m.index].rotation),
                    std::array::from_fn(|i| j.get(r, k + 3 + i)),
                );
                for i in 0..3 {
                    row[k + i] = j.get(r, k + i) / weights[k + i];
                    row[k + 3 + i] = angular[i] / weights[k + 3 + i];
                }
            }
            let scale = magnitude(&row);
            if scale == 0. {
                continue;
            }
            for _ in 0..2 {
                for unit in &basis {
                    remove_projection(&mut row, unit);
                }
            }
            let residual = magnitude(&row);
            if residual <= scale * 1e-10 {
                continue;
            }
            for x in &mut row {
                *x /= residual;
            }
            basis.push(row.clone());
        }
        for unit in &basis {
            remove_projection(&mut target, unit);
        }
        for m in &self.moving {
            if !connected[m.index] {
                continue;
            }
            let k = self.offsets[m.index].ok_or("Missing state columns")?;
            let velocity: [f64; 3] = std::array::from_fn(|i| target[k + i] / weights[k + i]);
            let spin = doc::rotate(
                states[m.index].rotation,
                std::array::from_fn(|i| target[k + 3 + i] / weights[k + 3 + i]),
            );
            rates[m.index][..3].copy_from_slice(&velocity);
            rates[m.index][3..].copy_from_slice(&spin);
            if !rates[m.index]
                .iter()
                .all(|x| x.is_finite() && x.abs() <= 1e12)
            {
                return Err("The coupled transfer exceeded the velocity domain".into());
            }
        }
        for r in 0..j.rows() {
            let mut residual = 0.;
            let mut scale = 1.;
            for m in &self.moving {
                if !connected[m.index] {
                    continue;
                }
                let k = self.offsets[m.index].ok_or("Missing constraint columns")?;
                for (i, v) in rates[m.index].iter().enumerate() {
                    let term = j.get(r, k + i) * v;
                    residual += term;
                    scale += term.abs();
                }
            }
            if residual.abs() > 1e-8 * scale {
                return Err("The new momentum is inconsistent with a hinge".into());
            }
        }
        Ok(rates)
    }

    pub(in crate::geist::control::scene::motion) fn revise(
        &mut self,
        p: &Plant,
        role: usize,
        change: &Redesign,
        after: &Body,
        frame: &mut Frame<'_>,
    ) -> Result<f64, String> {
        let spec = p.settings.mechanism.as_ref().ok_or("Missing mechanism")?;
        let setup = p.rig.as_ref().ok_or("Missing coupled projection")?;
        let index = setup.index(change.selection)?;
        let states = (0..setup.links.len())
            .map(|i| self.world.state(i).ok_or("Missing body state"))
            .collect::<Result<Vec<_>, _>>()?;
        let [kilograms, x, y, z, a, b, c] = p.properties(&p.roles[role], Some(change));
        let mass = Mass {
            kilograms,
            inertia: [x, y, z],
            provenance: "Prepared physical revision".into(),
        };
        let half = [a, b, c];
        self.resizing(p, index, &states, half)?;
        let connected = self.connected(index);
        let rates = self.transfer(setup, index, &mass, &states, &connected)?;
        let next = self
            .world
            .revised(index, mass, half, after.damping_per_s, &rates)
            .map_err(|e| e.to_string())?;
        let mut exchange = 0.;
        for m in &self.moving {
            if !connected[m.index] {
                continue;
            }
            let old = &self
                .world
                .properties(m.index)
                .ok_or("Missing old mass")?
                .mass;
            let new = &next.properties(m.index).ok_or("Missing revised mass")?.mass;
            let s = &states[m.index];
            let current = next.state(m.index).ok_or("Missing revised state")?;
            exchange += kinetic(new, &current)
                - kinetic(old, s)
                - (new.kilograms - old.kilograms)
                    * dot(p.settings.gravity_m_s2, plus(self.origin, s.at));
            let r = &p.roles[m.role];
            if r.free {
                let q = inverse(r.parent_q);
                frame.rates[m.offset..m.offset + 3]
                    .copy_from_slice(&doc::rotate(q, current.velocity));
                frame.rates[m.offset + 3..m.offset + 6]
                    .copy_from_slice(&doc::rotate(q, current.spin));
            }
            frame.held[m.offset..m.offset + r.axes.len()].fill(0.);
            frame.layers.withdraw(m.role);
        }
        let report = frame
            .stats
            .linkage
            .as_mut()
            .ok_or("Missing coupled diagnostics")?;
        let start = 2 * p.roles.len() + setup.links.len();
        for (i, pin) in self.pins.iter().enumerate() {
            let value = next.reaction(i).ok_or("Missing revised hinge")?;
            let joint = &mut report.joints[i];
            if !value.angle.is_finite()
                || !value.rate.is_finite()
                || !(0.0..=spec.closure_m).contains(&value.closure_m)
                || !(0.0..=spec.axis_error_rad).contains(&value.axis_error_rad)
                || (value.angle - joint.angle_rad).abs() > spec.axis_error_rad
            {
                return Err(format!(
                    "{} would lose its hinge frame at redesign",
                    joint.name
                ));
            }
            // Retain the last finite-step force and moment until another
            // integration step supplies a reaction for the new design.
            joint.angle_rad = value.angle;
            joint.rate_rad_s = value.rate;
            joint.gap_m = value.closure_m;
            joint.peak_gap_m = joint.peak_gap_m.max(value.closure_m);
            joint.peak_axis_error_rad = joint.peak_axis_error_rad.max(value.axis_error_rad);
            let k = start + i * 5;
            frame.members[k..k + 3].copy_from_slice(&[value.angle, value.rate, value.closure_m]);
            if let Some(j) = pin.authored {
                let axis = &p.roles[j].axes[0];
                let angle = axis.start + value.angle;
                frame.positions[pin.port] = angle.clamp(axis.channel.min, axis.channel.max);
                if (frame.positions[pin.port] - angle).abs() > spec.axis_error_rad {
                    return Err(format!(
                        "{} exceeded its authored limits during transfer",
                        joint.name
                    ));
                }
                frame.rates[pin.port] = value.rate;
            }
            if pin.indices.iter().any(|&k| connected[k]) {
                frame.held[pin.port] = 0.;
            }
        }
        if !exchange.is_finite() || exchange.abs() > 1e60 {
            return Err("Unbounded coupled energy transfer".into());
        }
        self.world = next;
        Ok(exchange)
    }
}
