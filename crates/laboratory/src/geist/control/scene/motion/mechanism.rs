//! A graph over the actual selected occurrences. Unconnected boxes take
//! part in contacts too. A read-only participant is a fixed boundary, never
//! a new grant. Extra hinges are trial constraints and do not rewrite the
//! document's tree of authored relations.
use super::{Channel, Plant, Role, Scene, Settings, doc, finite};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mechanism {
    /// Keys are zero-based positions in the owner selection.
    pub boxes: BTreeMap<usize, Collider>,
    /// Additional graph edges. The owner adds its existing revolute joints.
    pub hinges: Vec<Pin>,
    pub iterations: usize,
    pub closure_m: f64,
    pub axis_error_rad: f64,
}

impl Default for Mechanism {
    fn default() -> Self {
        Self {
            boxes: BTreeMap::new(),
            hinges: Vec::new(),
            iterations: 8,
            closure_m: 0.001,
            axis_error_rad: 0.005,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Collider {
    /// Half lengths in physical metres about the selected origin.
    pub half_m: [f64; 3],
    pub friction: f64,
    pub restitution: f64,
    pub memberships: u32,
    pub filter: u32,
    /// Optional principal moments about the selected origin in body axes.
    pub inertia_kg_m2: Option<[f64; 3]>,
}
impl Default for Collider {
    fn default() -> Self {
        Self {
            half_m: [0.1; 3],
            friction: 0.5,
            restitution: 0.,
            memberships: 1,
            filter: u32::MAX,
            inertia_kg_m2: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub name: String,
    pub parts: [usize; 2],
    pub anchors_m: [[f64; 3]; 2],
    /// Initial unit axis in world coordinates. Both frames follow the parts.
    pub axis: [f64; 3],
    /// Relative to the pose at activation.
    #[serde(default)]
    pub limits_rad: Option<[f64; 2]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Link {
    pub selection: usize,
    pub origin: [f64; 3],
    pub rotation: doc::Rotation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setup {
    pub links: Vec<Link>,
    pub pins: Vec<Pin>,
}

pub(super) fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
pub(super) fn plus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
pub(super) fn norm([x, y, z]: [f64; 3]) -> f64 {
    x.hypot(y).hypot(z)
}
pub(super) fn inverse([x, y, z, w]: doc::Rotation) -> doc::Rotation {
    [-x, -y, -z, w]
}
pub(super) fn unit(q: doc::Rotation) -> bool {
    (q.iter().map(|x| x * x).sum::<f64>() - 1.).abs() <= 1e-8
}

impl Setup {
    pub fn resolve(
        scene: &Scene,
        roles: &[Role],
        settings: &Settings,
    ) -> Result<Option<Self>, String> {
        let Some(spec) = &settings.mechanism else {
            return Ok(None);
        };
        if spec.boxes.is_empty() || spec.boxes.len() > 32 || spec.hinges.len() > 64 {
            return Err("Choose 1–32 boxes and at most 64 hinges".into());
        }
        let mut setup = Self {
            links: Vec::new(),
            pins: spec.hinges.clone(),
        };
        for &selection in spec.boxes.keys() {
            let target = scene
                .targets
                .get(selection)
                .ok_or("Box names a missing occurrence")?;
            let at = &target.selection.occurrence;
            if scene.document.hidden(at) {
                return Err("Hidden parts cannot join a contact graph".into());
            }
            let pose = scene.document.resolve(at).map_err(|e| e.to_string())?.pose;
            setup.links.push(Link {
                selection,
                origin: pose.metres(),
                rotation: pose.rotation,
            });
        }
        for r in roles {
            let target = &scene.targets[r.selection];
            let at = &target.selection.occurrence;
            let placement = &scene.document.placements[&at.placement];
            if r.free {
                // A free link's reference frame must remain fixed over the
                // run. Existing revolute children use the moving base below.
                for parent in roles.iter().filter(|other| other.selection != r.selection) {
                    let p = &scene.targets[parent.selection].selection.occurrence;
                    if at.placement == p.placement && at.path.starts_with(&p.path) {
                        return Err("A free contact body needs a stationary parent frame".into());
                    }
                    let mut up = placement.parent;
                    while let Some(id) = up {
                        if id == p.placement {
                            return Err("Use a revolute connection for a moving parent".into());
                        }
                        up = scene.document.placements[&id].parent;
                    }
                }
                continue;
            }
            let [joint] = placement.relations.as_slice() else {
                return Err("A coupled authored member needs one revolute relation".into());
            };
            if joint.motion != doc::relation::Motion::Revolute || r.axes.len() != 1 {
                return Err("This contact graph supports authored revolute joints only".into());
            }
            let base = scene
                .targets
                .iter()
                .position(|t| t.selection.occurrence == doc::Occurrence::top(joint.with))
                .ok_or("Select the hinge base too, using ? for a fixed support")?;
            let a = setup.link(base)?;
            let b = setup.link(r.selection)?;
            let arm = joint
                .port
                .metres()
                .map(|v| v * target.unit * r.parent_scale);
            let pivot = plus(b.origin, doc::rotate(b.rotation, arm));
            let base_anchor = doc::rotate(inverse(a.rotation), minus(pivot, a.origin));
            let axis = doc::rotate(doc::multiply(b.rotation, joint.port.rotation), [0., 0., 1.]);
            let axis_limits = joint
                .limits
                .map(|l| [l.lower - joint.value, l.upper - joint.value]);
            setup.pins.push(Pin {
                name: format!("joint{}.{}", r.selection, joint.name),
                parts: [base, r.selection],
                anchors_m: [base_anchor, arm],
                axis,
                limits_rad: axis_limits,
            });
        }
        Ok(Some(setup))
    }
    pub fn index(&self, selection: usize) -> Result<usize, String> {
        self.links
            .binary_search_by_key(&selection, |l| l.selection)
            .map_err(|_| format!("Supply contact box #{selection}"))
    }
    fn link(&self, selection: usize) -> Result<&Link, String> {
        Ok(&self.links[self.index(selection)?])
    }

    pub fn validate(&self, plant: &Plant, spec: &Mechanism) -> Result<(), String> {
        if self.links.is_empty()
            || self.links.len() > 32
            || spec.boxes.len() != self.links.len()
            || self.pins.len() > 64
            || !self.pins.starts_with(&spec.hinges)
            || !(1..=32).contains(&spec.iterations)
            || !(1e-9..=0.1).contains(&spec.closure_m)
            || !(1e-9..=0.1).contains(&spec.axis_error_rad)
        {
            return Err("Choose 1–32 boxes, at most 64 hinges, 1–32 iterations and positive closure tolerances".into());
        }
        let mut bound = BTreeSet::new();
        for (link, (&selection, b)) in self.links.iter().zip(&spec.boxes) {
            if link.selection != selection
                || selection >= super::super::MAX_TARGETS
                || !finite(link.origin)
                || !unit(link.rotation)
                || !b.half_m.iter().all(|v| (1e-6..=1e6).contains(v))
                || !(0.0..=10.).contains(&b.friction)
                || !(0.0..=1.).contains(&b.restitution)
                || b.inertia_kg_m2
                    .is_some_and(|v| !v.iter().all(|x| (1e-12..=1e12).contains(x)))
            {
                return Err("Invalid contact geometry, body axes or material".into());
            }
        }
        for role in &plant.roles {
            if self.link(role.selection)?.origin != role.origin
                || (!role.free && (role.axes.len() != 1 || role.axes[0].channel.unit != "rad"))
            {
                return Err(
                    "Coupled motion requires six free axes or a single revolute axis".into(),
                );
            }
        }
        let mut names = BTreeSet::new();
        let mut pairs = BTreeSet::new();
        for (i, h) in self.pins.iter().enumerate() {
            let [a, b] = h.parts;
            let mut pair = h.parts;
            pair.sort_unstable();
            if a == b
                || !pairs.insert(pair)
                || !names.insert(&h.name)
                || h.name.trim().is_empty()
                || h.name.len() > 120
                || h.name.contains(char::is_control)
                || !plant.roles.iter().any(|r| h.parts.contains(&r.selection))
                || !finite(h.axis)
                || (norm(h.axis) - 1.).abs() > 1e-8
                || !h.anchors_m.iter().copied().all(finite)
                || h.limits_rad.is_some_and(|[lo, hi]| {
                    !(-std::f64::consts::PI..=0.).contains(&lo)
                        || !(0.0..=std::f64::consts::PI).contains(&hi)
                        || lo >= hi
                })
            {
                return Err(format!("Invalid or conflicting hinge {}", h.name));
            }
            let left = self.link(a)?;
            let right = self.link(b)?;
            let x = plus(left.origin, doc::rotate(left.rotation, h.anchors_m[0]));
            let y = plus(right.origin, doc::rotate(right.rotation, h.anchors_m[1]));
            let gap = norm(minus(x, y));
            if gap > spec.closure_m {
                return Err(format!("Hinge {} fails closure by {gap} m", h.name));
            }
            if i >= spec.hinges.len() && !bound.insert(b) {
                return Err("Duplicate native joint mapping".into());
            }
        }
        if bound
            != plant
                .roles
                .iter()
                .filter(|r| !r.free)
                .map(|r| r.selection)
                .collect::<BTreeSet<_>>()
        {
            return Err("Missing native joint mapping".into());
        }
        Ok(())
    }
    pub fn sensors(&self, inputs: &mut Vec<Channel>, values: &mut Vec<Option<f64>>) {
        for body in &self.links {
            inputs.push(Channel::real(
                format!("contact{}.normal_impulse", body.selection),
                "N·s",
                0.,
                1e30,
            ));
            values.push(Some(0.));
        }
        for pin in &self.pins {
            for (kind, unit, lo) in [
                ("angle", "rad", -1e12),
                ("speed", "rad/s", -1e12),
                ("gap", "m", 0.),
                ("reaction", "N", 0.),
                ("moment", "N·m", 0.),
            ] {
                inputs.push(Channel::real(
                    format!("hinge.{}.{kind}", pin.name),
                    unit,
                    lo,
                    1e30,
                ));
                values.push(Some(0.));
            }
        }
    }
}

impl Plant {
    /// Number of continuous loads, also the offset of the impulse bank.
    pub fn drives(&self) -> usize {
        self.dimensions()
            + self
                .settings
                .mechanism
                .as_ref()
                .map_or(0, |m| m.hinges.len())
    }
    pub(in crate::geist::control) fn work_units(&self) -> usize {
        let mut work = self.dimensions()
            + 4 * self.roles.len() * self.settings.force_sources()
            + self.settings.redesigns.len();
        if let (Some(setup), Some(spec)) = (&self.rig, &self.settings.mechanism) {
            let n = setup.links.len();
            work += spec.iterations * (n + n * (n - 1) / 2 + setup.pins.len());
        }
        work
    }
}
