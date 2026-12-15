//! A private physical projection of the actual selected occurrences.
//! The solver never opens a document. Its final generalized coordinates
//! return through the owner's ordinary relation, pose and guarded edit path.
use super::super::{Binding, Feature, project::Project, store::Snapshot, trial::World};
use super::{Channel, Command, Property, Scene, Schema, doc, fields};
use crate::geist::{Digest, fingerprint};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod action;
pub use action::{Bounds, Cue, Drive, Interpolation, MotionReport, Operation, Program, Release, Sample, Space, Utterance, UtteranceGate};
mod mechanism;
pub use mechanism::{Collider, Mechanism, Pin};
mod readback;
pub use readback::{BodyReading, FieldReading, ForceReading, Readback, RevisionReading};
mod redesign;
pub use redesign::Redesign;
mod solver;
pub(in crate::geist::control) use solver::Solver;
pub use solver::{JointReading, MediumReading, Membership, Response, Stats};

/// A physical port number is local to its plant schema. The corresponding
/// design reading is intentionally separate from a force or impulse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AxisPorts {
    pub selection: usize,
    pub axis: usize,
    pub design: usize,
    pub position: usize,
    pub rate: usize,
    pub effort: usize,
    pub impulse: usize,
    pub active: usize,
    pub generation: usize,
    pub free_body: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Shared defaults and overrides by zero-based selection position.
    pub body: Body,
    pub overrides: BTreeMap<usize, Body>,
    /// Derive translational mass from the exact owner solid, including
    /// occurrence scale and prepared edits. Rotational inertia stays explicit.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub solid_density_kg_m3: BTreeMap<usize, f64>,
    pub gravity_m_s2: [f64; 3],
    pub area: Option<Area>,
    /// Named, independently controlled fields inside the root grant.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Field>,
    /// Opt a named field into two-way momentum exchange. Its initial
    /// velocity is the field's declared translation. Geometry continues on
    /// the authored trajectory, while fluid velocity responds to bodies.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub medium_kg: BTreeMap<String, f64>,
    /// Prepared changes in ascending (time, selection) order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub redesigns: Vec<Redesign>,
    #[serde(skip_serializing_if = "Program::empty")]
    pub program: Program,
    pub mechanism: Option<Mechanism>,
    pub max_force_n: f64,
    pub max_torque_nm: f64,
    pub max_impulse_ns: f64,
    pub max_angular_impulse_nms: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            body: Body::default(),
            overrides: BTreeMap::new(),
            solid_density_kg_m3: BTreeMap::new(),
            gravity_m_s2: [0.; 3],
            area: None,
            fields: BTreeMap::new(),
            medium_kg: BTreeMap::new(),
            redesigns: Vec::new(),
            program: Program::default(),
            mechanism: None,
            max_force_n: 10.,
            max_torque_nm: 1.,
            max_impulse_ns: 1.,
            max_angular_impulse_nms: 0.25,
        }
    }
}

/// Free bodies use a centre of mass at the occurrence origin and an
/// isotropic rotational inertia. Joints use the supplied generalized mass
/// or inertia, not a fictitious full rigid-body contact solution.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Body {
    pub mass_kg: f64,
    pub inertia_kg_m2: f64,
    pub velocity_m_s: [f64; 3],
    pub omega_rad_s: [f64; 3],
    pub damping_per_s: f64,
    pub lever_m: [f64; 3],
    pub displaced_m3: f64,
    pub joint_load: f64,
    pub listed: bool,
    pub excluded: bool,
}
impl Default for Body {
    fn default() -> Self {
        Self {
            mass_kg: 1.,
            inertia_kg_m2: 1.,
            velocity_m_s: [0.; 3],
            omega_rad_s: [0.; 3],
            damping_per_s: 0.,
            lever_m: [0.; 3],
            displaced_m3: 0.,
            joint_load: 0.,
            listed: true,
            excluded: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub enum Scope {
    Listed,
    #[default]
    Inside,
    Both,
    Either,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Area {
    pub scope: Scope,
    pub centre_m: [f64; 3],
    pub half_m: [f64; 3],
    pub angle_rad: f64,
    pub velocity_m_s: [f64; 3],
    pub margin_m: f64,
    /// Local x travelling field, plus optional prescribed medium.
    pub wave_width_m: f64,
    pub wave_speed_m_s: f64,
    pub wave_force_n: f64,
    pub density_kg_m3: f64,
    pub drag_ns_per_m: f64,
}

impl Default for Area {
    fn default() -> Self {
        Self {
            scope: Scope::Inside,
            centre_m: [0.; 3],
            half_m: [1.; 3],
            angle_rad: 0.,
            velocity_m_s: [0.; 3],
            margin_m: 0.02,
            wave_width_m: 1.,
            wave_speed_m_s: 0.,
            wave_force_n: 0.,
            density_kg_m3: 0.,
            drag_ns_per_m: 0.,
        }
    }
}

impl Area {
    fn has_load(&self) -> bool {
        self.wave_force_n != 0. || self.density_kg_m3 != 0. || self.drag_ns_per_m != 0.
    }
}

impl Settings {
    /// A membership-only root needs no force channels or field evaluation.
    fn force_sources(&self) -> usize {
        self.fields.len() + usize::from(self.area.as_ref().is_some_and(Area::has_load))
    }
}

/// The box is in world coordinates. A parent clips membership but does
/// not change the child's coordinate system. Explicit exclusions win.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Field {
    pub area: Area,
    pub within: Option<String>,
    /// Omitted uses each body's listed flag. Empty means no listed roles.
    pub listed: Option<BTreeSet<usize>>,
    pub excluded: BTreeSet<usize>,
    /// A constant vector in the Area's local frame in addition to its wave.
    pub force_n: [f64; 3],
    pub max_force_n: f64,
    /// Fraction of each active body's volume in this prescribed medium.
    pub immersion: f64,
    /// A commanded gain in [0,1]. Passive fields run at full strength.
    pub driven: bool,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            area: Area::default(),
            within: None,
            listed: None,
            excluded: BTreeSet::new(),
            force_n: [0.; 3],
            max_force_n: 10.,
            immersion: 1.,
            driven: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Axis {
    /// Only the authoring owner resolves this port. It never comes from a
    /// worker response.
    port: usize,
    channel: Channel,
    start: f64,
    /// World-space unit direction fixed at the observation. Only a
    /// translating rail can use it to turn travel into a displacement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rail_world: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Role {
    selection: usize,
    origin: [f64; 3],
    /// For nested placements, transform parent-frame displacement to root.
    parent_q: doc::Rotation,
    parent_scale: f64,
    free: bool,
    axes: Vec<Axis>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plant {
    identity: String,
    revision: u64,
    settings: Settings,
    roles: Vec<Role>,
    #[serde(default)]
    rig: Option<mechanism::Setup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    design_base: Option<Digest>,
}

fn finite(v: [f64; 3]) -> bool {
    v.into_iter().all(|x| x.is_finite() && x.abs() <= 1e12)
}
fn nonnegative(x: f64) -> bool {
    (0.0..=1e12).contains(&x)
}

impl Body {
    fn validate(&self) -> Result<(), String> {
        if !(1e-9..=1e12).contains(&self.mass_kg)
            || !(1e-12..=1e12).contains(&self.inertia_kg_m2)
            || !finite(self.velocity_m_s)
            || !finite(self.omega_rad_s)
            || !finite(self.lever_m)
            || !nonnegative(self.damping_per_s)
            || !nonnegative(self.displaced_m3)
            || !nonnegative(self.joint_load.abs())
        {
            return Err("Invalid inertia, load, damping or initial velocity".into());
        }
        Ok(())
    }
}

impl Plant {
    /// Uses the same order as snapshot, including the extra drive space
    /// occupied by explicit mechanism actuators. Fixed parts have no ports.
    pub fn axis_ports(&self) -> Vec<AxisPorts> {
        let n = self.dimensions();
        let drives = self.drives();
        let mut map = Vec::with_capacity(n);
        for (index, role) in self.roles.iter().enumerate() {
            let active = 2 * (n + index);
            for (axis, source) in role.axes.iter().enumerate() {
                let position = map.len();
                map.push(AxisPorts {
                    selection: role.selection, axis, design: source.port, position, rate: n + position,
                    effort: position, impulse: drives + position, active, generation: active + 1,
                    free_body: role.free,
                });
            }
        }
        map
    }

    fn body(&self, role: &Role) -> &Body {
        self.settings
            .overrides
            .get(&role.selection)
            .unwrap_or(&self.settings.body)
    }

    pub fn dimensions(&self) -> usize {
        self.roles.iter().map(|r| r.axes.len()).sum()
    }

    fn validate(&self) -> Result<(), String> {
        let s = &self.settings;
        if self.identity.trim().is_empty()
            || self.identity.len() > 512
            || self.revision == 0
            || self.roles.is_empty()
            || self.roles.len() > super::MAX_TARGETS
            || !finite(s.gravity_m_s2)
            || ![
                s.max_force_n,
                s.max_torque_nm,
                s.max_impulse_ns,
                s.max_angular_impulse_nms,
            ]
            .into_iter()
            .all(nonnegative)
            || self.dimensions() > 1024
        {
            return Err("Invalid physical roles, gravity or capability limits".into());
        }
        s.body.validate()?;
        if let Some(a) = &s.area {
            a.validate()?;
        }
        let mut roles = BTreeSet::new();
        let mut ports = BTreeSet::new();
        for r in &self.roles {
            self.body(r).validate()?;
            if !roles.insert(r.selection)
                || r.selection >= super::MAX_TARGETS
                || !finite(r.origin)
                || !r.parent_scale.is_finite()
                || r.parent_scale <= 0.
                || !r.parent_q.iter().all(|v| v.is_finite())
                || (r.parent_q.iter().map(|v| v * v).sum::<f64>() - 1.).abs() > 1e-8
                || r.axes.is_empty()
                || (r.free && r.axes.len() != 6)
            {
                return Err("Missing or invalid physical role".into());
            }
            for (i, a) in r.axes.iter().enumerate() {
                if !ports.insert(a.port)
                    || a.port >= super::MAX_CHANNELS
                    || a.channel.kind != super::super::Kind::Real
                    || !a.channel.accepts(a.start)
                    || a.rail_world.is_some_and(|v| r.free || a.channel.unit != "m"
                        || !finite(v) || (v.iter().map(|x| x*x).sum::<f64>() - 1.).abs() > 1e-8)
                    || !matches!(a.channel.unit.as_str(), "rad" | "m")
                    || (r.free && (a.channel.unit == "m") != (i < 3))
                {
                    return Err("Inconsistent physical axis mapping".into());
                }
            }
            if r.free {
                fields::quaternion(std::array::from_fn(|i| r.axes[3 + i].start))?;
            }
        }
        match (&self.rig, &s.mechanism) {
            (Some(setup), Some(spec)) => setup.validate(self, spec)?,
            (None, None) => {}
            _ => return Err("Incomplete mechanism definition".into()),
        }
        if s.overrides.keys().any(|k| !roles.contains(k)) {
            return Err("A body override needs a writable motion role".into());
        }
        for (id, &density) in &s.solid_density_kg_m3 {
            if !s.overrides.contains_key(id)
                || !(1e-9..=1e12).contains(&density)
                || !self.roles.iter().any(|role| {
                    role.selection == *id
                        && (role.free
                            || self.rig.is_some()
                            || role.axes.iter().any(|axis| axis.channel.unit == "m"))
                })
            {
                return Err("Solid mass needs a positive density and a movable body".into());
            }
        }
        if s.medium_kg.iter().any(|(key, kg)| !s.fields.contains_key(key) || !(1e-9..=1e12).contains(kg)) {
            return Err("Choose a named field with a finite positive reaction mass".into());
        }
        s.program.validate(self)?;
        self.validate_redesigns()?;
        solver::Layers::new(self)?;
        Ok(())
    }

    /// The deployment schema is tied to role and unit order and operating
    /// limits. Position, velocity and other initial conditions are readings.
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        self.validate()?;
        let n = self.dimensions();
        let mut inputs = Vec::with_capacity(2 * n + self.roles.len() * 2);
        let mut outputs = Vec::with_capacity(2 * n);
        let mut values = Vec::with_capacity(inputs.capacity());
        for a in self.roles.iter().flat_map(|r| &r.axes) {
            inputs.push(a.channel.clone());
            values.push(Some(a.start));
        }
        for r in &self.roles {
            let body = self.body(r);
            for (i, a) in r.axes.iter().enumerate() {
                let angular = a.channel.unit == "rad";
                let (unit, initial) = if angular {
                    ("rad/s", body.omega_rad_s)
                } else {
                    ("m/s", body.velocity_m_s)
                };
                let label = &a.channel.name;
                inputs.push(Channel::real(format!("rate.{label}"), unit, -1e12, 1e12));
                values.push(Some(initial[if r.free { i % 3 } else { 0 }]));
            }
        }
        let s = &self.settings;
        for impulse in [false, true] {
            for a in self.roles.iter().flat_map(|r| &r.axes) {
                let (name, unit, max) = match (impulse, a.channel.unit.as_str()) {
                    (false, "rad") => ("torque", "N·m", s.max_torque_nm),
                    (false, _) => ("force", "N", s.max_force_n),
                    (true, "rad") => ("angular_impulse", "N·m·s", s.max_angular_impulse_nms),
                    (true, _) => ("impulse", "N·s", s.max_impulse_ns),
                };
                outputs.push(Channel::real(
                    format!("{name}.{}", a.channel.name),
                    unit,
                    -max,
                    max,
                ));
            }
            if let Some(spec) = &s.mechanism {
                for h in &spec.hinges {
                    let (name, unit, max) = if impulse {
                        ("actuator_kick", "N·m·s", s.max_angular_impulse_nms)
                    } else {
                        ("actuator", "N·m", s.max_torque_nm)
                    };
                    outputs.push(Channel::real(format!("{name}.{}", h.name), unit, -max, max));
                }
            }
        }
        for r in &self.roles {
            let name = format!("role{}", r.selection);
            inputs.push(Channel::boolean(format!("{name}.active")));
            inputs.push(Channel::integer(format!("{name}.generation"), 0, i32::MAX));
            let active = self.included(r, r.origin, 0, false);
            values.extend([Some(f64::from(u8::from(active))); 2]);
        }
        if let Some(setup) = &self.rig {
            setup.sensors(&mut inputs, &mut values);
        }
        if s.force_sources() != 0 {
            solver::Layers::new(self)?.channels(self, &mut inputs, &mut outputs, &mut values)?;
        }
        if self.body_width() != 0 {
            for r in &self.roles {
                let label = format!("role{}", r.selection);
                inputs.push(Channel::real(format!("{label}.mass"), "kg", 1e-9, 1e12));
                if self.rig.is_none() {
                    inputs.push(Channel::real(
                        format!("{label}.inertia"),
                        "kg·m²",
                        1e-12,
                        1e12,
                    ));
                } else {
                    for axis in ["x", "y", "z"] {
                        inputs.push(Channel::real(
                            format!("{label}.inertia.{axis}"),
                            "kg·m²",
                            1e-12,
                            1e12,
                        ));
                    }
                    for axis in ["x", "y", "z"] {
                        inputs.push(Channel::real(
                            format!("{label}.contact_half.{axis}"),
                            "m",
                            1e-6,
                            1e6,
                        ));
                    }
                }
                values.extend(
                    self.properties(r, None)
                        .into_iter()
                        .take(self.body_width())
                        .map(Some),
                );
            }
        }
        self.redesign_channels(&mut inputs, &mut outputs, &mut values);
        let limits = (
            s.max_force_n,
            s.max_torque_nm,
            s.max_impulse_ns,
            s.max_angular_impulse_nms,
        );
        let keys = self
            .roles
            .iter()
            .map(|r| (r.selection, r.free))
            .collect::<Vec<_>>();
        let base = (self.revision, keys, &inputs, &outputs, limits, &s.mechanism);
        let hash =
            if !s.program.empty() || !s.medium_kg.is_empty() {
                fingerprint(&(base, s, &self.roles), 4 << 20)?
            } else if s.force_sources() == 0 && s.redesigns.is_empty() && s.solid_density_kg_m3.is_empty()
            {
                fingerprint(&base, 4 << 20)?
            } else {
                fingerprint(
                    &(
                        base,
                        &s.area,
                        &s.fields,
                        &s.redesigns,
                        &s.solid_density_kg_m3,
                    ),
                    4 << 20,
                )?
            }
            .0;
        let schema = Schema {
            identity: format!("physics.{}", self.identity),
            revision: u64::from_le_bytes(hash[..8].try_into().map_err(|_| "Missing revision")?)
                .max(1),
            inputs,
            outputs,
        };
        let snap = Snapshot { schema, values };
        snap.validate()?;
        Ok(snap)
    }

    pub fn project(&self, period_ns: u64, horizon: u32) -> Result<Project, String> {
        let mut project = Project::new(World::Physical(Box::new(self.clone())))?;
        let snap = self.snapshot()?;
        project.rebind(Binding::bounded(&snap.schema, period_ns))?;
        project.problem.goal.horizon = horizon;
        project.problem.goal.target = snap.values[0].ok_or("Missing motion coordinate")?;
        project.problem.goal.jitter = 0.;
        project.problem.validate()?;
        Ok(project)
    }

    pub fn digest(&self) -> Result<Digest, String> {
        Ok(fingerprint(self, 8 << 20)?.0)
    }
}

/// One committed, typed observation of a rail. Reads never manufacture a
/// motor. An owner attaches that separately to one reviewed occurrence.
#[derive(Clone, Debug, Serialize)]
pub struct Rail {
    pub occurrence: String,
    pub parent: String,
    pub relation: String,
    pub axis: usize,
    pub axis_world: [f64; 3],
    pub origin_world_m: [f64; 3],
    pub limits_m: [f64; 2],
    pub position_m: f64,
    pub writable: bool,
}

impl Scene {
    fn rail_frame(&self, t: &super::Target, i: usize) -> Result<([f64; 3], [f64; 3]), String> {
        let occurrence = &t.selection.occurrence;
        let relation = &self.document.placements[&occurrence.placement].relations[i];
        let parent = self.document.frame(relation.with).map_err(|e| e.to_string())?;
        let frame = parent.compose(&relation.base.in_metres_of(t.unit));
        Ok((frame.metres(), doc::rotate(frame.rotation, [0., 0., 1.])))
    }

    pub fn rail(&self, axis: usize) -> Result<Rail, String> {
        let [t] = self.targets.as_slice() else {
            return Err("Choose exactly one occurrence for a rail".into());
        };
        let occurrence = &t.selection.occurrence;
        if !occurrence.path.is_empty() || self.document.hidden(occurrence) {
            return Err("Select a visible placement with an authored rail".into());
        }
        let &(port, Property::Relation(i)) = t.ports.iter()
            .filter(|(_, p)| matches!(p, Property::Relation(_)))
            .nth(axis).ok_or("This joint axis is unavailable")? else {
                return Err("Missing rail coordinate".into());
            };
        let channel = &self.schema.inputs[port];
        let relation = &self.document.placements[&occurrence.placement].relations[i];
        if channel.unit != "m" {
            return Err("Choose a translating rail. Angular coordinates use radians".into());
        }
        let (origin_world_m, axis_world) = self.rail_frame(t, i)?;
        Ok(Rail {
            occurrence: occurrence.placement.pid().ulid(), parent: relation.with.pid().ulid(),
            relation: relation.name.to_string(), axis, axis_world, origin_world_m,
            limits_m: [channel.min, channel.max], position_m: self.values[port],
            writable: port < self.schema.outputs.len()
                && relation.writer == doc::relation::Writer::Author,
        })
    }

    /// Resolve authored axes once, withdrawing all unsupported coordinates.
    /// Constrained placements use their declared joint limits. Mounted
    /// surfaces, hidden targets and observation-only roles supply no drives.
    pub fn physical(&self, mut settings: Settings) -> Result<Plant, String> {
        let mut roles = Vec::new();
        for (selection, t) in self.targets.iter().enumerate() {
            if !t.selection.writable || self.document.hidden(&t.selection.occurrence) {
                continue;
            }
            let mut axes = Vec::new();
            let mut free = false;
            for &(port, property) in &t.ports {
                let Some(channel) = self.schema.outputs.get(port) else {
                    continue;
                };
                match property {
                    Property::Position(_) | Property::Rotation(_) => free = true,
                    Property::Relation(_) => {}
                    _ => continue,
                }
                axes.push(Axis {
                    port,
                    channel: channel.clone(),
                    start: self.values[port],
                    rail_world: match property {
                        Property::Relation(i) if channel.unit == "m" => {
                            Some(self.rail_frame(t, i)?.1)
                        }
                        _ => None,
                    },
                });
            }
            if axes.is_empty() {
                continue;
            }
            let pose = self
                .document
                .resolve(&t.selection.occurrence)
                .map_err(|e| e.to_string())?;
            let [x, y, z, w] = pose.own.rotation;
            roles.push(Role {
                selection,
                origin: pose.pose.metres(),
                free,
                axes,
                parent_q: doc::normalized(doc::multiply(pose.pose.rotation, [-x, -y, -z, w])),
                parent_scale: pose.pose.scale / pose.own.scale,
            });
        }
        self.resolve_solids(&roles, &mut settings)?;
        let rig = mechanism::Setup::resolve(self, &roles, &settings)?;
        let design_base = if settings.redesigns.is_empty() {
            None
        } else {
            Some(fingerprint(&self.values, 4 << 20)?.0)
        };
        let mut plant = Plant {
            rig,
            design_base,
            identity: self.schema.identity.clone(),
            revision: self.schema.revision,
            settings,
            roles,
        };
        plant.validate()?;
        self.prepare_redesigns(&mut plant)?;
        Ok(plant)
    }

    /// Re-resolve the original projection before using even one value from a
    /// simulation. The only writable fields are the original owner's ports.
    pub fn settle_motion(&mut self, plant: &Plant, state: &[f64]) -> Result<(), String> {
        self.settle_motion_with_evidence(plant, state).map(drop)
    }

    /// Decode named readings only after validating the owner's schema.
    pub fn settle_motion_with_evidence(
        &mut self,
        plant: &Plant,
        state: &[f64],
    ) -> Result<Readback, String> {
        let fresh = self.physical(plant.settings.clone())?;
        let snap = fresh.snapshot()?;
        if fresh.digest()? != plant.digest()?
            || state.len() != snap.schema.inputs.len()
            || !snap
                .schema
                .inputs
                .iter()
                .zip(state)
                .all(|(c, &x)| c.accepts(x))
        {
            return Err("Motion projection, source or result changed".into());
        }
        let mut commands = fresh
            .roles
            .iter()
            .flat_map(|r| &r.axes)
            .zip(state)
            .map(|(a, &value)| Command {
                port: a.port,
                value,
            })
            .collect::<Vec<_>>();
        self.settle_redesigns(&fresh, state, &mut commands)?;
        commands.sort_unstable_by_key(|x| x.port);
        let evidence = fresh.readback(state);
        self.apply(&commands)?;
        Ok(evidence)
    }
}
