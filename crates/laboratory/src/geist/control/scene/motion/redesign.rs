//! Prepared fixed-topology changes. A decision can accept a particular
//! candidate at a specific boundary, never supply its own document ports.
//! A private trial evolves only the compiled body and generalized state.
use super::{Body, Channel, Command, Feature, Plant, Property, Role, Scene, Settings, fingerprint};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Redesign {
    pub at_ns: u64,
    pub selection: usize,
    #[serde(default)]
    pub driven: bool,
    /// Exact writable names from the scene editor, in their declared units.
    #[serde(default)]
    pub edits: BTreeMap<String, f64>,
    pub mass_kg: Option<f64>,
    pub inertia_kg_m2: Option<f64>,
    /// Coupled bodies may use unequal principal moments and an explicit box.
    pub principal_inertia_kg_m2: Option<[f64; 3]>,
    pub contact_half_m: Option<[f64; 3]>,
    pub damping_per_s: Option<f64>,
    pub lever_m: Option<[f64; 3]>,
    pub displaced_m3: Option<f64>,
    pub joint_load: Option<f64>,
}

impl Redesign {
    fn body(&self, old: &Body) -> Body {
        Body {
            mass_kg: self.mass_kg.unwrap_or(old.mass_kg),
            inertia_kg_m2: self.inertia_kg_m2.unwrap_or(old.inertia_kg_m2),
            damping_per_s: self.damping_per_s.unwrap_or(old.damping_per_s),
            lever_m: self.lever_m.unwrap_or(old.lever_m),
            displaced_m3: self.displaced_m3.unwrap_or(old.displaced_m3),
            joint_load: self.joint_load.unwrap_or(old.joint_load),
            ..old.clone()
        }
    }

    fn native(&self, scene: &Scene) -> Result<Vec<Command>, String> {
        let t = scene
            .targets
            .get(self.selection)
            .ok_or("Missing design target")?;
        let mut commands = Vec::with_capacity(self.edits.len());
        for &(port, property) in &t.ports {
            let Some(channel) = scene.schema.outputs.get(port) else {
                continue;
            };
            let Some(&value) = self.edits.get(&channel.name) else {
                continue;
            };
            if !matches!(
                property,
                Property::Scale
                    | Property::Shape(..)
                    | Property::Parameter(_)
                    | Property::Wall(_)
                    | Property::Opening(..)
                    | Property::Colour(_)
                    | Property::Shading
            ) || !channel.accepts(value)
            {
                return Err(format!("{} is outside this design grant", channel.name));
            }
            commands.push(Command { port, value });
        }
        if commands.len() != self.edits.len() {
            return Err("Resolve every redesign edit to a writable port on the same role".into());
        }
        commands.sort_unstable_by_key(|c| c.port);
        Ok(commands)
    }
}

impl Plant {
    pub(super) fn body_width(&self) -> usize {
        if self.settings.redesigns.is_empty() && self.settings.solid_density_kg_m3.is_empty() {
            0
        } else if self.rig.is_some() {
            7 // Mass, three principal moments and three proxy half lengths.
        } else {
            2
        }
    }

    pub(super) fn properties(&self, r: &Role, change: Option<&Redesign>) -> [f64; 7] {
        let body = self.body(r);
        let mass = change.and_then(|c| c.mass_kg).unwrap_or(body.mass_kg);
        let inertia = change.and_then(|c| c.inertia_kg_m2);
        let Some(spec) = &self.settings.mechanism else {
            return [
                mass,
                inertia.unwrap_or(body.inertia_kg_m2),
                0.,
                0.,
                0.,
                0.,
                0.,
            ];
        };
        let proxy = &spec.boxes[&r.selection];
        let [x, y, z] = change
            .and_then(|c| c.principal_inertia_kg_m2)
            .or_else(|| inertia.map(|v| [v; 3]))
            .or(proxy.inertia_kg_m2)
            .unwrap_or([body.inertia_kg_m2; 3]);
        let [a, b, c] = change
            .and_then(|c| c.contact_half_m)
            .unwrap_or(proxy.half_m);
        [mass, x, y, z, a, b, c]
    }

    pub(super) fn validate_redesigns(&self) -> Result<(), String> {
        let changes = &self.settings.redesigns;
        if self.design_base.is_some() == changes.is_empty()
            || changes.len() > 32
            || changes
                .windows(2)
                .any(|p| (p[0].at_ns, p[0].selection) >= (p[1].at_ns, p[1].selection))
        {
            return Err(
                "Provide a design base and up to 32 changes ordered by time and selection".into(),
            );
        }
        let mut seen = BTreeSet::new();
        for change in changes {
            let role = self
                .roles
                .iter()
                .find(|r| r.selection == change.selection)
                .ok_or("A redesign needs a writable motion role")?;
            if self
                .settings
                .solid_density_kg_m3
                .contains_key(&change.selection)
                && change.mass_kg.is_some()
                && change.edits.is_empty()
            {
                return Err("A solid-derived mass changes with its exact geometry".into());
            }
            if self.rig.is_none()
                && (change.contact_half_m.is_some() || change.principal_inertia_kg_m2.is_some())
            {
                return Err(
                    "Contact dimensions and principal moments need a coupled mechanism".into(),
                );
            }
            if change.principal_inertia_kg_m2.is_some() && change.inertia_kg_m2.is_some() {
                return Err("Specify either scalar or principal inertia for a change".into());
            }
            if change
                .contact_half_m
                .is_some_and(|half| !half.iter().all(|x| (1e-6..=1e6).contains(x)))
                || change
                    .principal_inertia_kg_m2
                    .is_some_and(|moments| !moments.iter().all(|x| (1e-12..=1e12).contains(x)))
                || self.rig.is_some() && change.damping_per_s.is_some_and(|d| d > 1e9)
            {
                return Err(
                    "Invalid contact dimensions, principal inertia or coupled damping".into(),
                );
            }
            if change.at_ns == 0
                || !seen.insert(change.selection)
                || change.edits.len() > 32
                || change
                    .edits
                    .iter()
                    .any(|(k, v)| k.is_empty() || k.len() > 256 || !v.is_finite())
                || (change.edits.is_empty()
                    && change.mass_kg.is_none()
                    && change.inertia_kg_m2.is_none()
                    && change.principal_inertia_kg_m2.is_none()
                    && change.contact_half_m.is_none()
                    && change.damping_per_s.is_none()
                    && change.lever_m.is_none()
                    && change.displaced_m3.is_none()
                    && change.joint_load.is_none())
            {
                return Err("Use one nonempty prepared change per role at positive time with up to 32 edits".into());
            }
            if role.free && change.joint_load.is_some()
                || !role.free
                    && (change.lever_m.is_some()
                        || (self.rig.is_none() && change.displaced_m3.is_some())
                        || (self.rig.is_none()
                            && change.mass_kg.is_some()
                            && role.axes.iter().all(|a| a.channel.unit == "rad"))
                        || (change.inertia_kg_m2.is_some()
                            && role.axes.iter().all(|a| a.channel.unit == "m")))
            {
                return Err(
                    "The requested property does not participate in this body's motion".into(),
                );
            }
            change.body(self.body(role)).validate()?;
        }
        Ok(())
    }

    pub(super) fn redesign_channels(
        &self,
        inputs: &mut Vec<Channel>,
        outputs: &mut Vec<Channel>,
        values: &mut Vec<Option<f64>>,
    ) {
        for (i, change) in self.settings.redesigns.iter().enumerate() {
            if change.driven {
                outputs.push(Channel::boolean(format!("redesign.{i}.apply")));
            }
            inputs.push(Channel::boolean(format!("redesign.{i}.applied")));
            inputs.push(Channel::real(
                format!("redesign.{i}.exchange"),
                "J",
                -1e60,
                1e60,
            ));
            values.extend([Some(0.); 2]);
        }
    }

    pub(in crate::geist::control) fn actions(&self) -> usize {
        2 * self.drives()
            + self.settings.fields.values().filter(|f| f.driven).count()
            + self.settings.redesigns.iter().filter(|r| r.driven).count()
    }

    pub(in crate::geist::control) fn transfer_work(&self) -> u64 {
        let Some(rig) = &self.rig else {
            return 0;
        };
        let cols = self.roles.len() as u64 * 6;
        let rows = rig.pins.len() as u64 * 6;
        self.splits() * (4 * rows * cols * rows.min(cols) + cols * cols + 128)
    }

    pub(in crate::geist::control) fn splits(&self) -> u64 {
        self.settings.redesigns.len() as u64 + 2 * self.settings.program.cues.len() as u64
    }
}

impl Scene {
    pub(super) fn resolve_solids(
        &self,
        roles: &[Role],
        settings: &mut Settings,
    ) -> Result<(), String> {
        if settings.solid_density_kg_m3.len() > roles.len() {
            return Err("Derive solid mass only for writable motion roles".into());
        }
        for (&selection, &density) in &settings.solid_density_kg_m3 {
            let role = roles
                .iter()
                .find(|r| r.selection == selection)
                .ok_or("Derive solid mass only for writable motion roles")?;
            let at = &self.targets[role.selection].selection.occurrence;
            let placement = &self.document.placements[&at.placement];
            let shape = placement
                .shape
                .as_ref()
                .filter(|_| at.path.is_empty())
                .ok_or("Solid mass requires an exact part history on this occurrence")?;
            let pose = self.document.resolve(at).map_err(|e| e.to_string())?.pose;
            let report = super::super::verify::solid(
                shape,
                placement.frame_unit().to_metres() * pose.scale,
            )?;
            let body = settings
                .overrides
                .entry(selection)
                .or_insert_with(|| settings.body.clone());
            body.mass_kg = density * report.volume_m3;
            body.validate()?;
        }
        Ok(())
    }

    fn envelope(&self, selection: usize) -> Result<[f64; 3], String> {
        let at = &self.targets[selection].selection.occurrence;
        let scale = self
            .document
            .resolve(at)
            .map_err(|e| e.to_string())?
            .pose
            .scale;
        let item = &self.document.placements[&at.placement];
        if at.path.is_empty() {
            if let Some(shape) = &item.shape {
                return Ok(super::super::verify::solid(
                    shape,
                    item.frame_unit().to_metres() * scale,
                )?
                .size_m);
            }
            if let Some(wall) = &item.wall {
                return Ok([wall.length, wall.height, wall.thickness].map(|v| v.metres() * scale));
            }
        }
        Ok([scale; 3])
    }

    pub(super) fn prepare_redesigns(&self, plant: &mut Plant) -> Result<(), String> {
        if plant.settings.redesigns.iter().all(|r| r.edits.is_empty()) {
            return Ok(());
        }
        let mut candidate = self.clone();
        let mut settings = plant.settings.clone();
        settings.redesigns.clear();
        let axes = fingerprint(&(&plant.roles, &plant.rig), 4 << 20)?.0;
        for change in &mut plant.settings.redesigns {
            if change.edits.is_empty() {
                continue;
            }
            candidate.apply(&change.native(self)?)?;
            // A different anchor, parent scale or frame needs a new state
            // transfer map. Refuse before dispatching an invalid experiment.
            let derived = candidate.physical(settings.clone())?;
            if fingerprint(&(&derived.roles, &derived.rig), 4 << 20)?.0 != axes {
                return Err(
                    "A design that moves an anchor or frame needs a new motion projection".into(),
                );
            }
            if let Some(spec) = &settings.mechanism
                && change.contact_half_m.is_none()
            {
                let old = self.envelope(change.selection)?;
                let new = candidate.envelope(change.selection)?;
                let proxy = spec.boxes[&change.selection].half_m;
                let resized = std::array::from_fn(|i| proxy[i] * (new[i] / old[i]));
                if resized != proxy {
                    change.contact_half_m = Some(resized);
                }
            }
            if settings.solid_density_kg_m3.contains_key(&change.selection) {
                let mass = derived.settings.overrides[&change.selection].mass_kg;
                if change.mass_kg.is_some_and(|m| m != mass) {
                    return Err("Redesigned mass differs from the exact volume and density".into());
                }
                change.mass_kg = Some(mass);
            }
        }
        plant.validate_redesigns()
    }

    pub(super) fn settle_redesigns(
        &self,
        plant: &Plant,
        state: &[f64],
        commands: &mut Vec<Command>,
    ) -> Result<(), String> {
        let changes = &plant.settings.redesigns;
        let sensors = &state[state.len() - changes.len() * 2..];
        let width = plant.body_width();
        if width != 0 {
            let end = state.len() - sensors.len();
            let bodies = &state[end - width * plant.roles.len()..end];
            for (r, values) in plant.roles.iter().zip(bodies.chunks_exact(width)) {
                let applied =
                    changes
                        .iter()
                        .zip(sensors.chunks_exact(2))
                        .find_map(|(change, pair)| {
                            (change.selection == r.selection && pair[0] != 0.).then_some(change)
                        });
                let expected = plant.properties(r, applied);
                if values != &expected[..width] {
                    return Err("The reported body differs from the prepared design".into());
                }
            }
        }
        for (change, outcome) in changes.iter().zip(sensors.chunks_exact(2)) {
            if outcome[0] != 0. {
                commands.extend(change.native(self)?);
            } else if outcome[1] != 0. {
                return Err("Unapplied redesign cannot exchange energy".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Event {
    role: usize,
    offset: usize,
    drive: Option<usize>,
    generation: f64,
    replacement: Body,
}

#[derive(Clone)]
pub(super) struct Schedule {
    events: Vec<Event>,
    next: usize,
    bodies: Vec<Body>,
}

impl Schedule {
    pub(super) fn new(p: &Plant) -> Result<Self, String> {
        let mut events = Vec::with_capacity(p.settings.redesigns.len());
        let mut port = 0;
        for change in &p.settings.redesigns {
            let role = p
                .roles
                .iter()
                .position(|r| r.selection == change.selection)
                .ok_or("Missing design role")?;
            let offset = p.roles[..role].iter().map(|r| r.axes.len()).sum();
            let drive = change.driven.then(|| {
                port += 1;
                port - 1
            });
            let replacement = change.body(p.body(&p.roles[role]));
            events.push(Event {
                role,
                offset,
                drive,
                generation: 0.,
                replacement,
            });
        }
        let bodies = if events.is_empty() {
            Vec::new()
        } else {
            p.roles.iter().map(|r| p.body(r).clone()).collect()
        };
        Ok(Self {
            events,
            next: 0,
            bodies,
        })
    }

    pub(super) fn body<'a>(&'a self, p: &'a Plant, role: usize) -> &'a Body {
        self.bodies
            .get(role)
            .unwrap_or_else(|| p.body(&p.roles[role]))
    }

    pub(super) fn reset(&mut self, p: &Plant) {
        self.next = 0;
        self.release();
        for (old, r) in self.bodies.iter_mut().zip(&p.roles) {
            *old = p.body(r).clone();
        }
    }

    pub(super) fn write(&mut self, members: &[f64], levels: &[f64]) {
        for e in &mut self.events[self.next..] {
            if let Some(port) = e.drive {
                let k = 2 * e.role;
                e.generation = if levels[port] == 1. && members[k] == 1. {
                    members[k + 1]
                } else {
                    0.
                };
            }
        }
    }

    pub(super) fn release(&mut self) {
        for e in &mut self.events[self.next..] {
            e.generation = 0.;
        }
    }

    pub(super) fn limit(&self, p: &Plant, now: u64, step: u64) -> Result<u64, String> {
        let Some(change) = p.settings.redesigns.get(self.next) else {
            return Ok(step);
        };
        let gap = change
            .at_ns
            .checked_sub(now)
            .filter(|&delta| delta != 0)
            .ok_or("Missed the prepared design boundary")?;
        Ok(step.min(gap))
    }

    pub(super) fn due(&self, p: &Plant, end: u64) -> bool {
        p.settings
            .redesigns
            .get(self.next)
            .is_some_and(|r| r.at_ns <= end)
    }

    /// Momentum is preserved about the unchanged origin. Exchange records
    /// the change in kinetic and, for free bodies, gravitational energy.
    /// The applied flag is persistent, the actual trigger is a single pulse.
    pub(super) fn settle(
        &mut self,
        p: &Plant,
        now: u64,
        mut frame: Frame<'_>,
        mut coupled: Option<&mut super::solver::coupled::Runtime>,
    ) -> Result<(), String> {
        while let Some(change) = p.settings.redesigns.get(self.next) {
            if change.at_ns != now {
                break;
            }
            let i = self.next;
            let e = &self.events[i];
            self.next += 1;
            let k = 2 * e.role;
            if frame.members[k] != 1.
                || e.drive.is_some() && (e.generation == 0. || e.generation != frame.members[k + 1])
            {
                continue;
            }
            let role = &p.roles[e.role];
            let before = &self.bodies[e.role];
            let after = &e.replacement;
            let exchange = if let Some(runtime) = coupled.as_deref_mut() {
                runtime.revise(p, e.role, change, after, &mut frame)?
            } else {
                let mut exchange = 0.;
                let rate = &mut frame.rates[e.offset..e.offset + role.axes.len()];
                for (axis, v) in role.axes.iter().zip(rate) {
                    let (a, b) = if axis.channel.unit == "rad" {
                        (before.inertia_kg_m2, after.inertia_kg_m2)
                    } else {
                        (before.mass_kg, after.mass_kg)
                    };
                    let w = *v * (a / b);
                    if !w.is_finite() || w.abs() > 1e12 {
                        return Err("State transfer exceeded the rate domain".into());
                    }
                    exchange += 0.5 * (b * w * w - a * (*v) * (*v));
                    *v = w;
                }
                if role.free {
                    let point = role.point(&frame.positions[e.offset..]);
                    for (g, x) in p.settings.gravity_m_s2.into_iter().zip(point) {
                        exchange -= (after.mass_kg - before.mass_kg) * g * x;
                    }
                }
                exchange
            };
            if !exchange.is_finite() || exchange.abs() > 1e60 {
                return Err("State transfer exceeded the energy domain".into());
            }
            self.bodies[e.role] = after.clone();
            frame.held[e.offset..e.offset + role.axes.len()].fill(0.);
            frame.layers.withdraw(e.role);
            frame.timeline.cancel(e.role);
            frame.outcomes[2 * i] = 1.;
            frame.outcomes[2 * i + 1] = exchange;
            if let Some(port) = e.drive {
                frame.applied[port] = 1.;
            }
        }
        Ok(())
    }
}

pub(super) struct Frame<'a> {
    pub positions: &'a mut [f64],
    pub rates: &'a mut [f64],
    pub members: &'a mut [f64],
    pub held: &'a mut [f64],
    pub layers: &'a mut super::solver::Layers,
    pub timeline: &'a mut super::action::Timeline,
    pub outcomes: &'a mut [f64],
    pub applied: &'a mut [f64],
    pub stats: &'a mut super::Stats,
}
