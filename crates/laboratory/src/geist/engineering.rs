//! Owner-specific edit and verification adapters. The evidence names the approximation.
//! A schematic can never act as a die layout and an animation cannot certify a load.
pub mod document;
pub mod examples;
pub mod insertion;
pub mod joint;
pub mod layout;
pub mod mounts;
pub mod process;
use lince_ecad::{self as ecad, routing, rules};
use lince_scene::doc::{self, Coordinate, Pose, relation};
use lince_world::cad_history::{self, Face, Match};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use super::runtime::{Motion, Pendulum, SwingClock};

/// The moving pin trial and two independent shoulder payloads each run
/// 100 one-millisecond integration steps.
pub(super) const STEPS: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fidelity {
    Visual,
    Kinematic,
    Functional,
    ApproximatePhysics,
    Measured,
    Unavailable,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Capability {
    pub subject: String,
    pub operation: String,
    pub fidelity: Fidelity,
    pub limit: String,
}

pub fn coverage() -> Vec<Capability> {
    use Fidelity::*;
    [
        (
            "body",
            "signed pose and impulse",
            ApproximatePhysics,
            "fixed axes and rigid mass",
        ),
        (
            "mechanism",
            "drive a named joint",
            Kinematic,
            "parent joints only",
        ),
        (
            "mechanism",
            "closed link loop",
            ApproximatePhysics,
            "selected contact boxes and revolute pins in the private rigid solver",
        ),
        (
            "CAD",
            "repair split mounting face and check a fastener",
            Functional,
            "named occurrence, swept round lug, straight bore and assumed clamp friction",
        ),
        (
            "timber",
            "section bending",
            ApproximatePhysics,
            "grain-dependent linear response",
        ),
        (
            "board",
            "move and reroute",
            Functional,
            "rules and connectivity, series resistance and two-terminal RC response",
        ),
        (
            "die",
            "strip extraction",
            ApproximatePhysics,
            "supplied process deck, grid sheet and cuts, end bars, contacts, vias and lumped RC estimates",
        ),
        (
            "die",
            "process qualification",
            Unavailable,
            "requires a process deck and measured parasitics",
        ),
        (
            "firmware",
            "overlay a timer output",
            Functional,
            "simulation only",
        ),
        (
            "field",
            "wind on a spherical bob",
            ApproximatePhysics,
            "lumped screen loss, no resolved wake",
        ),
        (
            "living system",
            "resource-limited growth",
            Functional,
            "discrete seeded automaton",
        ),
        (
            "presentation",
            "change the displayed color",
            Visual,
            "no mechanical effect",
        ),
    ]
    .into_iter()
    .map(|(subject, operation, fidelity, limit)| Capability {
        subject: subject.into(),
        operation: operation.into(),
        fidelity,
        limit: limit.into(),
    })
    .collect()
}

/// Off-centre force converted once to an equivalent centre wrench in the same frame.
pub fn moment(r: [f64; 3], f: [f64; 3]) -> Result<[f64; 3], String> {
    let t = [
        r[1] * f[2] - r[2] * f[1],
        r[2] * f[0] - r[0] * f[2],
        r[0] * f[1] - r[1] * f[0],
    ];
    if !t.iter().all(|v| v.is_finite()) {
        return Err("invalid wrench".into());
    }
    Ok(t)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Body {
    pub mass_kg: f64,
    pub inertia: [f64; 3],
    pub center_m: [f64; 3],
    pub velocity_m_s: [f64; 3],
    pub spin_rad_s: [f64; 3],
}

impl Body {
    fn kinetic(&self) -> f64 {
        (0..3)
            .map(|i| {
                0.5 * (self.mass_kg * self.velocity_m_s[i].powi(2)
                    + self.inertia[i] * self.spin_rad_s[i].powi(2))
            })
            .sum()
    }

    /// Fixed principal axes, conserving total angular momentum about the world origin.
    /// Return the energy the external material operation must exchange.
    pub fn replace(
        &self,
        mass_kg: f64,
        inertia: [f64; 3],
        center_m: [f64; 3],
    ) -> Result<(Self, f64), String> {
        if ![self.mass_kg, mass_kg]
            .iter()
            .chain(&inertia)
            .chain(&self.inertia)
            .all(|x| x.is_finite() && *x > 0.)
        {
            return Err("singular mass properties".into());
        }
        let p = self.velocity_m_s.map(|v| v * self.mass_kg);
        let old = moment(self.center_m, p)?;
        let new = moment(center_m, p)?;
        let next = Self {
            mass_kg,
            inertia,
            center_m,
            velocity_m_s: p.map(|v| v / mass_kg),
            spin_rad_s: std::array::from_fn(|i| {
                (self.inertia[i] * self.spin_rad_s[i] + old[i] - new[i]) / inertia[i]
            }),
        };
        let exchange = next.kinetic() - self.kinetic();
        if !exchange.is_finite() {
            return Err("nonfinite transition".into());
        }
        Ok((next, exchange))
    }
}

/// Insert a pin halfway along the massless rod without losing the original endpoint.
/// The added point mass arrives already co-moving. Its momentum and energy travel with it.
/// Coordinates are absolute angles from gravity so the resulting links can rotate independently.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TwoLink {
    pub links: [Motion; 2],
    pub imported_kg: f64,
    pub angular_momentum_in: f64,
    pub kinetic_in_j: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_rad: Option<[f64; 2]>,
}

impl TwoLink {
    pub fn insert(state: Motion, imported_kg: f64) -> Result<Self, String> {
        if !(0.01..=5.0).contains(&imported_kg)
            || !state.angle.is_finite()
            || !state.rate.powi(2).is_finite()
        {
            return Err("invalid incoming link".into());
        }
        Ok(Self {
            links: [state; 2],
            imported_kg,
            angular_momentum_in: imported_kg * 0.25 * state.rate,
            kinetic_in_j: 0.125 * imported_kg * state.rate.powi(2),
            limits_rad: None,
        })
    }

    /// Recover the original endpoint in the fixed gravity frame. This remains
    /// an observation of the bob when an extra joint deflects the lower link.
    pub fn observed(&self) -> Result<Motion, String> {
        Self::observe(self.links)
    }

    fn observe(links: [Motion; 2]) -> Result<Motion, String> {
        let mut x = 0.;
        let mut down = 0.;
        let mut vx = 0.;
        let mut vdown = 0.;
        for link in links {
            let (s, c) = link.angle.sin_cos();
            x += 0.5 * s;
            down += 0.5 * c;
            vx += 0.5 * c * link.rate;
            vdown -= 0.5 * s * link.rate;
        }
        let length2 = x * x + down * down;
        if length2 < 1e-12 || !length2.is_finite() {
            return Err("original bob has no measurable lever arm".into());
        }
        let motion = Motion {
            angle: x.atan2(down),
            rate: (down * vx - x * vdown) / length2,
        };
        if !motion.rate.is_finite() {
            return Err("invalid endpoint velocity".into());
        }
        Ok(motion)
    }

    pub fn advance_ms(&mut self) -> Result<(), String> {
        self.observed()?;
        if !(0.01..=5.0).contains(&self.imported_kg) {
            return Err("invalid joint mass".into());
        }
        let [a, b] = self.links;
        let delta = a.angle - b.angle;
        let off = 0.25 * delta.cos();
        let aa = (1. + self.imported_kg) * 0.25;
        let det = aa * 0.25 - off * off;
        let u = -0.5 * (1. + self.imported_kg) * 9.81 * a.angle.sin()
            - 0.25 * delta.sin() * b.rate * b.rate;
        let v = -0.5 * 9.81 * b.angle.sin() + 0.25 * delta.sin() * a.rate * a.rate;
        if det <= 1e-9 {
            return Err("singular two-link inertia".into());
        }
        let mut next = self.links;
        for (link, accel) in next
            .iter_mut()
            .zip([(0.25 * u - off * v) / det, (aa * v - off * u) / det])
        {
            link.rate += accel * 0.001;
            link.angle += link.rate * 0.001;
            if !(link.angle.is_finite() && link.rate.is_finite()) {
                return Err("unstable two-link step".into());
            }
        }
        if let Some([lo, hi]) = self.limits_rad
            && (!lo.is_finite()
                || !hi.is_finite()
                || lo >= hi
                || !(lo..=hi).contains(&(b.angle - a.angle))
                || !(lo..=hi).contains(&(next[1].angle - next[0].angle)))
        {
            return Err("pin would cross a joint stop".into());
        }
        Self::observe(next)?;
        self.links = next;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bolt {
    pub occurrence: u64,
    pub face: Face,
    pub length_mm: f64,
    pub radius_mm: f64,
    pub density_kg_m3: f64,
}

impl Bolt {
    /// Functionally replace just this occurrence. A split must carry an explicit witness.
    pub fn rebuild(
        &self,
        history: &[BTreeMap<Face, BTreeSet<Face>>],
        chosen: Option<Face>,
        length_mm: f64,
        grip_mm: f64,
        pocket_mm: f64,
    ) -> Result<(Self, f64), String> {
        let mapped = cad_history::trace(self.face, history);
        let face = match (&mapped, chosen) {
            (Match::Exact(f), None) => *f,
            (_, Some(pick)) => mapped
                .repair(pick)
                .ok_or("face repair has no correspondence")?,
            _ => return Err("ambiguous or missing mounting face".into()),
        };
        if !(0.0..=length_mm).contains(&grip_mm)
            || !(length_mm..=1e5).contains(&pocket_mm)
            || self.radius_mm <= 0.0
            || length_mm <= 0.
            || self.density_kg_m3 <= 0.
        {
            return Err("insufficient grip or shank interference".into());
        }
        let mass =
            std::f64::consts::PI * self.radius_mm.powi(2) * length_mm * 1e-9 * self.density_kg_m3;
        if !mass.is_finite() {
            return Err("invalid stock".into());
        }
        Ok((
            Self {
                face,
                length_mm,
                ..self.clone()
            },
            mass,
        ))
    }
}

pub fn cantilever_deflection(
    grain_rad: f64,
    load_n: f64,
    length_m: f64,
    width_m: f64,
    depth_m: f64,
) -> Result<f64, String> {
    if ![length_m, width_m, depth_m]
        .iter()
        .all(|x| *x > 0. && x.is_finite())
    {
        return Err("nonpositive section".into());
    }
    let cos = grain_rad.cos();
    let sin = grain_rad.sin();
    let compliance = cos * cos / 11e9 + sin * sin / 0.6e9;
    let result =
        4.0 * load_n * super::cube(length_m) * compliance / (width_m * super::cube(depth_m));
    if !result.is_finite() {
        return Err("invalid grain or load".into());
    }
    Ok(result)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Strip {
    pub grid_nm: u32,
    pub layer: u16,
    pub strip: [u32; 4],
    pub contact_layer: u16,
    pub contacts: [[u32; 2]; 2],
    pub sheet_ohm: f64,
    pub contact_ohm: f64,
}

impl Strip {
    /// A rectangular strip between two edge contacts. This process requires whole grid
    /// coordinates, a two-cell minimum width and one contact on each end, at mid-width.
    pub fn extract(&self) -> Result<f64, String> {
        Ok(layout::Layout {
            resistor: *self,
            cuts: vec![],
        }
        .extract()?
        .total_ohm)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardChange {
    pub original_x_nm: i64,
    pub x_nm: i64,
    pub original: Vec<u8>,
    pub before_ohm: f64,
    pub after_ohm: f64,
    pub bytes: Vec<u8>,
}

/// Variant of the B43 teaching board. A passive load uses the two existing lands of D1.
/// Move its footprint, extend the return path and re-extract both affected nets.
pub fn board(dx_nm: i64) -> Result<BoardChange, String> {
    use routing::{Route, Stackup, Step};
    if !(-30_000_000..=30_000_000).contains(&dx_nm) {
        return Err("translation exceeds board extent".into());
    }
    let reference =
        ecad::Document::reopen(include_bytes!("../../../ecad/tests/fixtures/b43.json"))?;
    let mut design = reference.design().clone();
    let load = design.parts.get_mut(&5).ok_or("missing passive load")?;
    load.symbol = "Resistor".into();
    load.version = "resistive-load-1".into();
    design.instances.get_mut(&5).ok_or("missing load")?.label = "R1".into();
    let mut doc = ecad::Document::new(44, design)?;
    let ground = 2;
    let drive = routing::B43_DRIVE;
    let path = |d: &ecad::Document| -> Result<f64, String> {
        Ok(
            routing::inspect(d.design(), ground, &Stackup::FR4)?.resistance
                + routing::inspect(d.design(), drive, &Stackup::FR4)?.resistance,
        )
    };
    let before_ohm = path(&doc)?;
    let baseline = doc.save()?;
    let old = doc.design().instances[&5].board_at;
    let x = old[0].checked_add(dx_nm).ok_or("coordinate overflow")?;
    let revision = doc.revision();
    let original = doc.edit(revision, |d| {
        routing::unroute(d, ground);
        routing::place(d, 5, [x, old[1]], 0)?;
        // Same-net copper can meet. Two drilled lands still require distinct mechanical
        // clearance, even if an electrical short check would consider them equivalent.
        for (&terminal, pad) in &d.parts[&d.instances[&5].part].terminals {
            let a = d
                .select(ecad::Pin {
                    instance: 5,
                    terminal,
                })
                .ok_or("lost load terminal")?
                .board_at;
            for (&instance, item) in &d.instances {
                if instance == 5 {
                    continue;
                }
                for (&terminal, other) in &d.parts[&item.part].terminals {
                    let b = d
                        .select(ecad::Pin { instance, terminal })
                        .ok_or("lost terminal")?
                        .board_at;
                    let dx = i128::from(a[0]) - i128::from(b[0]);
                    let dy = i128::from(a[1]) - i128::from(b[1]);
                    let min = (i128::from(pad.diameter) + i128::from(other.diameter)) / 2;
                    if dx * dx + dy * dy < min * min {
                        return Err("overlapping lands".into());
                    }
                }
            }
        }
        routing::route(
            d,
            &Route {
                net: ground,
                from: [2_000_000, 4_000_000],
                steps: vec![Step::Track {
                    to: [x, 4_000_000],
                    side: ecad::Side::Top,
                    width: 300_000,
                }],
            },
        )?;
        Ok(())
    })?;
    for net in [ground, drive] {
        if original.nets[&net].pins != doc.design().nets[&net].pins
            || !routing::connectivity(doc.design(), net)?.connected()
        {
            return Err("a pin lost connectivity".into());
        }
    }
    let limits = rules::Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    };
    let report = rules::check(&doc, limits, &[])?;
    if !report.passes(&doc, limits) {
        return Err(format!("board rule failure: {:?}", report.findings));
    }
    Ok(BoardChange {
        original: baseline,
        original_x_nm: old[0],
        x_nm: x,
        before_ohm,
        after_ohm: path(&doc)?,
        bytes: doc.save()?,
    })
}

/// A resource-limited seeded cellular automaton. Double buffering keeps neighborhood
/// reads simultaneous. One nutrient unit becomes one living cell and returns on death.
pub fn grow(seed: u64, generations: u16) -> (u64, u32) {
    let mut state = seed;
    let mut free = 64 - state.count_ones();
    for _ in 0..generations {
        let mut next = 0;
        for i in 0..64 {
            let left = (state.rotate_left(1) >> i) & 1;
            let right = (state.rotate_right(1) >> i) & 1;
            let live = (state >> i) & 1 == 1;
            if left != right && (live || free > 0) {
                next |= 1 << i;
                if !live {
                    free -= 1;
                }
            } else if live {
                free += 1;
            }
        }
        state = next;
    }
    (state, free)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Inspection {
    pub shoulder_residual: f64,
    pub return_error_m: f64,
    pub copper_delta_ohm: f64,
    pub board: BoardChange,
    pub bolts: [Bolt; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mounts: Option<Box<mounts::Rebuild>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Box<joint::Fit>>,
    pub grain_deflection_m: [f64; 2],
    pub shoulder_load: [Reach; 2],
    pub strip_ohm: f64,
    pub layout: layout::Layout,
    pub extraction: layout::Extraction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_point: Option<Box<process::Measurement>>,
    pub jaw_m: f64,
    pub jaw_residual: f64,
    pub bolt_kg: f64,
    pub links: TwoLink,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_transfer: Option<insertion::Transfer>,
    pub original_bob: Motion,
    pub capabilities: Vec<Capability>,
}

/// Horizontal rail at radius r, carrying a point payload. A geometric
/// shoulder solution alone does not guarantee the requested acceleration.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Reach {
    pub radius_m: f64,
    pub payload_kg: f64,
    pub acceleration_rad_s2: f64,
    pub limit_nm: f64,
    pub required_nm: f64,
    /// Measured shoulder state after 100 ms with a torque-limited actuator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<Motion>,
    pub feasible: bool,
}

pub fn reach(
    radius_m: f64,
    payload_kg: f64,
    acceleration_rad_s2: f64,
    limit_nm: f64,
) -> Result<Reach, String> {
    if ![radius_m, payload_kg, limit_nm]
        .iter()
        .all(|x| x.is_finite() && *x > 0.)
    {
        return Err("a positive radius, load and torque limit are required".into());
    }
    let required_nm = payload_kg * radius_m.powi(2) * acceleration_rad_s2;
    if !required_nm.is_finite() {
        return Err("invalid acceleration".into());
    }
    // The rotation axis is parallel to gravity. The payload's vertical
    // reaction is supported by the rail and exerts no moment about it.
    let model = Pendulum {
        mass_kg: payload_kg,
        length_m: radius_m,
        damping: 0.,
        gravity: 0.,
    };
    let mut clock = SwingClock::new(model, Motion::default(), 1_000_000)?;
    clock.advance(required_nm.clamp(-limit_nm, limit_nm), 100_000_000)?;
    let observed = clock.motion();
    let reached = (observed.angle - 0.005 * acceleration_rad_s2).abs() < 1e-9
        && (observed.rate - 0.1 * acceleration_rad_s2).abs() < 1e-9;
    Ok(Reach {
        radius_m,
        payload_kg,
        acceleration_rad_s2,
        limit_nm,
        required_nm,
        observed: Some(observed),
        feasible: required_nm.abs() <= limit_nm && reached,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assembly {
    pub shoulder_rad: f64,
    pub jaw_m: f64,
    pub bolt_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<Box<joint::Joint>>,
    pub board_dx_nm: i64,
    pub layout: layout::Layout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<Box<process::Probe>>,
}

impl Default for Assembly {
    fn default() -> Self {
        Self {
            shoulder_rad: 0.25,
            jaw_m: 0.012,
            bolt_mm: 45.,
            joint: Some(Box::default()),
            board_dx_nm: 1_000_000,
            layout: layout::Layout::default(),
            probe: Some(Box::new(process::Probe::five_squares())),
        }
    }
}

impl Assembly {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !(relation::SHOULDER_LIMITS.lower..=relation::SHOULDER_LIMITS.upper)
            .contains(&self.shoulder_rad)
            || !(0.0..=0.04).contains(&self.jaw_m)
            || !(42.0..=48.0).contains(&self.bolt_mm)
            || !(1..=5_000_000).contains(&self.board_dx_nm)
            || self.layout.cuts.len() > 32
        {
            return Err("assembly edit outside the fixture limits".into());
        }
        Ok(())
    }
}

pub fn inspect() -> Result<Inspection, String> {
    inspect_assembly(&Assembly::default())
}

pub fn inspect_assembly(request: &Assembly) -> Result<Inspection, String> {
    inspect_trial(request, None, &|| false)
}

pub(super) fn inspect_trial(
    request: &Assembly,
    experiment: Option<super::Digest>,
    stop: &impl Fn() -> bool,
) -> Result<Inspection, String> {
    request.validate()?;
    if stop() {
        return Err("assembly cancelled".into());
    }
    let source = super::fingerprint(request, 64 * 1024)?.0;
    let mut error = 0_f64;
    for i in 0..3 {
        for sign in [-1., 1.] {
            let mut p = [0.; 3];
            p[i] = sign * 0.01;
            let mut q = [0., 0., 0., std::f64::consts::FRAC_1_SQRT_2];
            q[i] = sign * q[3];
            let pose = Pose {
                rotation: q,
                ..Pose::at(p.map(Coordinate::binary))
            };
            let back = pose.compose(&relation::inverted(&pose));
            if !back.valid() || 2. * back.rotation[3].abs().min(1.).acos() > 1e-7 {
                return Err("rotation did not close".into());
            }
            for x in back.metres() {
                error = error.max(x.abs());
            }
        }
    }
    let (mut doc, ids) = relation::arm_mechanism();
    let changes = relation::pose(
        &doc,
        ids.arm,
        "Shoulder",
        request.shoulder_rad,
        relation::Writer::Author,
    )
    .map_err(|e| format!("{e:?}"))?;
    doc::apply_all(&mut doc, &changes).map_err(|e| format!("{e:?}"))?;
    let shoulder_residual = relation::residual(&doc, ids.arm);
    // The gripper has its own prismatic coordinate in the carriage frame.
    // Use the scene owner's relation edit and pose solver for both transactions.
    let parent_pose = doc.placements[&ids.arm].pose.clone();
    let jaw = lince_scene::ids::SlotId::generate();
    let definition = doc.placements[&ids.carriage].definition;
    let mut part = doc::Placement::new(definition, Pose::IDENTITY);
    part.parent = Some(ids.carriage);
    doc.placements.insert(jaw, part);
    let mut joint = relation::relation(
        "Jaw",
        ids.carriage,
        relation::Motion::Prismatic,
        Pose::IDENTITY,
        Pose::IDENTITY,
    );
    joint.limits = Some(relation::Limits {
        lower: 0.,
        upper: 0.04,
    });
    let add = relation::add(&doc, jaw, joint).map_err(|e| format!("{e:?}"))?;
    doc::apply_all(&mut doc, &add).map_err(|e| format!("{e:?}"))?;
    let drive = relation::pose(&doc, jaw, "Jaw", request.jaw_m, relation::Writer::Author)
        .map_err(|e| format!("{e:?}"))?;
    doc::apply_all(&mut doc, &drive).map_err(|e| format!("{e:?}"))?;
    let jaw_m = doc.placements[&jaw].pose.metres()[2];
    let jaw_residual = relation::residual(&doc, jaw);
    if doc.placements[&ids.arm].pose != parent_pose
        || (jaw_m - request.jaw_m).abs() > 1e-8
        || jaw_residual > 1e-8
    {
        return Err("gripper did not move independently".into());
    }
    let b = board(request.board_dx_nm)?;
    let extraction = request.layout.extract()?;
    let operating_point = request.probe.as_ref()
        .map(|probe|probe.evaluate(&request.layout).map(Box::new)).transpose()?;
    let bolt = Bolt {
        occurrence: 1,
        face: 2,
        length_mm: 40.,
        radius_mm: 3.,
        density_kg_m3: 7850.,
    };
    let map = BTreeMap::from([(2, BTreeSet::from([3, 4]))]);
    let (repaired, bolt_kg) = bolt.rebuild(&[map], Some(3), request.bolt_mm, 42., 48.)?;
    let assembly = mounts::Mounts::pair(&bolt, 39., 48.);
    let mounts = request.joint.as_ref()
        .map(|joint| assembly.replace(&bolt, &repaired, 42., 48., joint).map(Box::new))
        .transpose()?;
    let fit = mounts.as_ref().map(|m| Box::new(m.products[0].fit.clone()));
    let sibling = mounts.as_ref().map_or_else(
        || Bolt { occurrence: 2, ..bolt.clone() },
        |m| m.products[1].bolt.clone(),
    );
    let grain_deflection_m = [
        cantilever_deflection(0., 10., 1., 0.04, 0.06)?,
        cantilever_deflection(std::f64::consts::FRAC_PI_2, 10., 1., 0.04, 0.06)?,
    ];
    // Anonymous previews are private to this exact assembly. The worker
    // carries the resolved experiment, including its delegated permissions.
    let (links, transfer) = insertion::exercise(source, experiment.unwrap_or(source), stop)?;
    let shoulder_load = [
        reach(relation::CARRIAGE_STOP, 1., 5., 0.5)?,
        reach(relation::CARRIAGE_STOP, 4., 5., 0.5)?,
    ];
    if stop() {
        return Err("assembly cancelled".into());
    }
    Ok(Inspection {
        shoulder_residual,
        return_error_m: error,
        strip_ohm: extraction.total_ohm,
        jaw_m,
        jaw_residual,
        layout: request.layout.clone(),
        extraction,
        operating_point,
        copper_delta_ohm: b.after_ohm - b.before_ohm,
        board: b,
        bolts: [repaired, sibling],
        mounts,
        fit,
        grain_deflection_m,
        shoulder_load,
        bolt_kg,
        original_bob: links.observed()?,
        links,
        pin_transfer: Some(transfer),
        capabilities: coverage(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixtures_require_owner_evidence() {
        let evidence = inspect().unwrap();
        assert!(evidence.shoulder_residual < 1e-7 && evidence.return_error_m < 1e-9);
        assert_eq!(evidence.strip_ohm, 504.);
        let operating=evidence.operating_point.as_ref().unwrap();
        assert!(operating.verified());
        assert!((operating.response.series_ohm-509.5).abs()<1e-6);
        assert!((operating.response.shunt_f-52e-18).abs()<1e-23);
        assert!((evidence.jaw_m - 0.012).abs() < 1e-8);
        assert!(evidence.jaw_residual < 1e-8);
        assert_eq!(evidence.bolts[0].length_mm, 45.);
        assert_eq!(evidence.bolts[1].length_mm, 40.);
        let fit=evidence.fit.as_ref().unwrap();
        assert_eq!(fit.occurrence,evidence.bolts[0].occurrence);
        assert_eq!(fit.face,evidence.bolts[0].face);
        assert!(fit.holds_under_assumptions);
        assert!(evidence.shoulder_load[0].feasible);
        assert!(!evidence.shoulder_load[1].feasible);
        assert!(
            Strip {
                grid_nm: 10,
                layer: 1,
                strip: [0, 0, 50, 10],
                contact_layer: 2,
                contacts: [[0, 5], [49, 5]],
                sheet_ohm: 100.,
                contact_ohm: 2.
            }
            .extract()
            .is_err()
        );
        assert!(evidence.copper_delta_ohm > 0.);
        assert_ne!(evidence.links.links[0], evidence.links.links[1]);
        assert!(board(i64::MAX).is_err());
        assert!(board(5_000_000).is_err());
        assert_eq!(moment([0.2, 0., 0.], [0., 10., 0.]).unwrap(), [0., 0., 2.]);
        let (cells, free) = grow(0xa53, 256);
        assert_eq!(cells.count_ones() + free, 64);
    }

    #[test]
    fn an_extra_joint_does_not_replace_the_observer() {
        let start = Motion {
            angle: 0.2,
            rate: 0.5,
        };
        let mut pair = TwoLink::insert(start, 0.25).unwrap();
        assert!((pair.observed().unwrap().rate - start.rate).abs() < 1e-12);
        pair.links[1] = Motion {
            angle: -0.2,
            rate: -0.5,
        };
        let still = pair.observed().unwrap();
        assert!(still.angle.abs() < 1e-12 && still.rate.abs() < 1e-12);
        pair.links[1].angle = start.angle + std::f64::consts::PI;
        let prior = pair.links;
        assert!(pair.advance_ms().is_err());
        assert_eq!(pair.links, prior);
    }

    #[test]
    fn a_split_needs_a_choice_and_grain_changes_stiffness() {
        let bolt = Bolt {
            occurrence: 1,
            face: 2,
            length_mm: 40.,
            radius_mm: 3.,
            density_kg_m3: 7850.,
        };
        let map = BTreeMap::from([(2, BTreeSet::from([3, 4]))]);
        assert!(
            bolt.rebuild(std::slice::from_ref(&map), None, 45., 42., 48.)
                .is_err()
        );
        let removed = BTreeMap::from([(3, BTreeSet::new()), (4, BTreeSet::from([7]))]);
        let history = [map, removed];
        assert!(bolt.rebuild(&history, Some(3), 45., 42., 48.).is_err());
        let (fixed, mass) = bolt.rebuild(&history, Some(7), 45., 42., 48.).unwrap();
        assert_eq!((fixed.face, fixed.occurrence), (7, bolt.occurrence));
        assert_eq!(bolt.face, 2);
        assert!((mass - 7850. * std::f64::consts::PI * 0.003_f64.powi(2) * 0.045).abs() < 1e-12);
        let bend = |a| cantilever_deflection(a, 10., 1., 0.04, 0.06).unwrap();
        assert!(bend(0.) < bend(std::f64::consts::FRAC_PI_2));
    }

    #[test]
    fn recolouring_a_wall_leaves_all_physical_channels_and_the_surface_unchanged() {
        use crate::geist::control::{Command, Feature, scene::{Scene, Selection}};
        use lince_journal::model::ModelStore;
        let (doc, ids) = doc::wall::room_wall();
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::create_dir(dir.path(), doc.clone()).unwrap();
        let selection = Selection::control(doc::Occurrence::top(ids.wall));
        let mut scene = Scene::new(&store, &[selection]).unwrap();
        let red = scene.channels().outputs.iter().position(|p| p.name.ends_with(".red")).unwrap();
        let mut expected = scene.targets().to_vec();
        expected[red] = (expected[red] + 1.) % 256.;
        scene.apply(&[Command { port: red, value: expected[red] }]).unwrap();
        assert_eq!(scene.targets(), expected.as_slice());
        let before = doc.placements[&ids.wall].wall.as_ref().unwrap();
        let after = scene.preview().placements[&ids.wall].wall.as_ref().unwrap();
        assert_ne!(before.appearance.colour[0], after.appearance.colour[0]);
        assert_eq!(after.surface(1).unwrap(), before.surface(1).unwrap());
        assert_eq!(scene.preview().frame(ids.wall).unwrap(), doc.frame(ids.wall).unwrap());
        assert_eq!(store.document(), &doc);
    }

    #[test]
    fn a_second_child_cannot_close_a_loop_on_the_tree_only_path() {
        let (mut doc, ids) = relation::arm_mechanism();
        assert_eq!(relation::joints(&doc).len(), 1);
        assert_eq!(relation::freedom(&doc, ids.arm), 0);
        let other = lince_scene::ids::SlotId::generate();
        let mut sibling = doc::Placement::new(doc.placements[&ids.arm].definition, Pose::IDENTITY);
        sibling.parent = Some(ids.base);
        doc.placements.insert(other, sibling);
        let tie = relation::relation(
            "Sibling", other, relation::Motion::Coincident, Pose::IDENTITY, Pose::IDENTITY,
        );
        let refused = relation::add(&doc, ids.arm, tie).unwrap_err();
        assert!(matches!(refused, relation::Diagnostic::Loop { part, path, .. }
            if part == ids.arm && path == [ids.arm, ids.base, other]));
    }

    #[test]
    fn signed_tool_motion_goes_through_the_selected_scene_owner() {
        use crate::geist::control::{
            Command, Feature,
            scene::{Scene, Selection},
        };
        use lince_journal::model::ModelStore;
        let (doc, ids) = doc::sensor_devices();
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::create_dir(dir.path(), doc.clone()).unwrap();
        let selection = Selection::control(doc::Occurrence::top(ids.first));
        let mut scene = Scene::new(&store, &[selection]).unwrap();
        for (i, axis) in ["x", "y", "z"].into_iter().enumerate() {
            let channel = |kind: &str| {
                let suffix = format!(".{kind}.{axis}");
                scene
                    .channels()
                    .outputs
                    .iter()
                    .position(|c| c.name.ends_with(&suffix))
                    .unwrap()
            };
            let translation = channel("local");
            let turn = channel("rotation_vector");
            for sign in [-1., 1.] {
                let drive = |scene: &mut Scene, factor| {
                    scene
                        .apply(&[
                            Command {
                                port: translation,
                                value: factor * 0.01,
                            },
                            Command {
                                port: turn,
                                value: factor * std::f64::consts::FRAC_PI_2,
                            },
                        ])
                        .unwrap()
                };
                drive(&mut scene, sign);
                let pose = &scene.preview().placements[&ids.first].pose;
                let mut expected = [0.; 3];
                expected[i] = sign * 0.01;
                for (x, goal) in pose.metres().into_iter().zip(expected) {
                    assert!((x - goal).abs() <= 1e-9);
                }
                let dot =
                    (pose.rotation[3] + sign * pose.rotation[i]) * std::f64::consts::FRAC_1_SQRT_2;
                assert!(2. * dot.abs().min(1.).acos() <= 1e-7);
                drive(&mut scene, 0.);
                let home = &scene.preview().placements[&ids.first].pose;
                assert!(home.metres().into_iter().all(|x| x.abs() <= 1e-9));
                assert!(2. * home.rotation[3].abs().min(1.).acos() <= 1e-7);
            }
        }
        assert_eq!(
            scene.preview().placements[&ids.second],
            doc.placements[&ids.second]
        );
        assert_eq!(store.document(), &doc);
    }

    #[test]
    fn reachable_pose_cannot_certify_a_loaded_motion_or_an_unavailable_process() {
        let evidence = inspect().unwrap();
        let (doc, ids) = relation::arm_mechanism();
        // At 5 rad/s² the unloaded target at 100 ms is 0.025 rad.
        let pose =
            relation::pose(&doc, ids.arm, "Shoulder", 0.025, relation::Writer::Author).unwrap();
        assert!(!pose.is_empty());
        let [light, heavy] = evidence.shoulder_load;
        assert!((light.observed.unwrap().angle - 0.025).abs() < 1e-9);
        assert!((heavy.observed.unwrap().angle - 0.015625).abs() < 1e-9);
        assert_eq!(evidence.pin_transfer.unwrap().at_ns, 20_000_000);
        assert!(evidence.capabilities.iter().any(|c| c.subject == "die"
            && c.operation == "process qualification"
            && c.fidelity == Fidelity::Unavailable));
        let original = ecad::Document::reopen(&evidence.board.original).unwrap();
        let changed = ecad::Document::reopen(&evidence.board.bytes).unwrap();
        assert_eq!(
            changed.design().instances[&5].board_at[0]
                - original.design().instances[&5].board_at[0],
            1_000_000
        );
        let path = |doc: &ecad::Document| {
            routing::inspect(doc.design(), 2, &routing::Stackup::FR4)
                .unwrap()
                .resistance
        };
        assert!(path(&changed) > path(&original));
        assert_eq!(
            changed.design().nets[&2].pins,
            original.design().nets[&2].pins
        );
    }
}
