//! The powered base starts from the same solved mass table and floor
//! contacts as Motion. The two wheel commands are deliberately discarded.
//! Each wheel assembly owns its spin about the axle. The chassis retains
//! translation and yaw of every occurrence, including the two wheels.
use super::*;
use lince_dynamics::jointed::ground::{Chassis, Powered, Prediction, Surface};

#[derive(Clone)]
pub(crate) struct Base {
    pub chassis: Chassis,
    pub floor: Surface,
    pub contact: ContactParameters,
    pub start: Pose2,
    pub sight: [f64; 3],
    pub wheels: [String; 2],
    pub mounts: [Basis;2],
    pub spin: [f64; 2],
    pub camera: String,
    pub head_centre_m:[f64;3],
    pub report: String,
}

impl Base {
    pub fn initial(&self, dt: f64) -> Result<Prediction, String> {
        let p = self
            .chassis
            .predict(self.floor, self.contact, self.start, None, self.sight, dt)?;
        if p.tipping || p.separated.contains(&true) {
            return Err("Start requires positive support at both wheels and caster.".into());
        }
        Ok(p)
    }
    pub fn advance(
        &self,
        old: &Prediction,
        dt: f64,
        response: Powered,
    ) -> Result<Prediction, String> {
        self.chassis
            .powered(self.floor, self.contact, old, self.sight, dt, response)
    }
}

pub(crate) fn resolve(s: &Session, id: &str, inputs: &mut Inputs) -> Result<Base, String> {
    let k = key(id)?;
    let c = k.read::<Config>(s)?;
    validate(&c)?;
    if c.branch.is_some() || c.drives.iter().any(|d| d.effort > 0.) {
        return Err("Start from a stationary Motion study at zero travel with the other joints held. A powered mate or a service branch requires its own initial state.".into());
    }
    inputs.add(s, &k.path())?;
    for p in s
        .sources()
        .keys()
        .filter(|p| p.starts_with("assembly/") || p.starts_with("mechanical/"))
    {
        inputs.add(s, p)?;
    }
    let geometry = snapshot(s)?;
    let m = super::resolve(s, &geometry, &c, inputs)?;
    let find = |name: &str| {
        m.frames
            .iter()
            .position(|f| f.name == name)
            .filter(|&i| i != 0)
            .ok_or_else(|| format!("No moving body for {name}."))
    };
    let selected = [&c.contacts[0].slot, &c.contacts[1].slot];
    let wheel = [find(selected[0])?, find(selected[1])?];
    if wheel[0] == wheel[1]
        || wheel.contains(&m.chassis)
        || wheel.contains(&find(&c.contacts[2].slot)?)
    {
        return Err(
            "Choose two separate wheel occurrences, each distinct from chassis and caster.".into(),
        );
    }
    let spin = wheel.map(|i| m.assembly.bodies[i].inertia_kg_m2[1][1]);
    if !spin.iter().all(|x| x.is_finite() && *x > 0.) {
        return Err("Each selected wheel needs a positive inertia about the axle.".into());
    }
    let camera = find(&c.sensor.slot)?;
    let basis = m.frames[camera].basis;
    let ray = c.sensor.unit()?;
    let sight =
        [0, 1, 2].map(|i| basis[0][i] * ray[0] + basis[1][i] * ray[1] + basis[2][i] * ray[2]);
    let mass = &m.assembly.transformed;
    let chassis = Chassis {
        kg: mass.total_mass_kg,
        centre_m: mass.centre_m,
        yaw_inertia: mass.inertia_kg_m2[2][2],
        radius_m: c.radius_mm * 1e-3,
        sites_m: m.floor.map(|i| m.assembly.constraints[i].anchor_a.origin_m),
    };
    let report = format!(
        "{} · assembly owns translation and yaw. Spin about the axle belongs to {} and {} only · {:?} kg m² including rotors. Other joints held at the solved pose. Prescribed motion commands inactive.",
        m.report, selected[0], selected[1], spin
    );
    Ok(Base {
        chassis,
        floor: c.floor,
        contact: c.settings.contact,
        start: timeline::start(&c).travel,
        sight,
        wheels: selected.map(|s| s.to_owned()),
        mounts: wheel.map(|i|m.frames[i].clone()),
        spin,
        camera: c.sensor.slot,
        head_centre_m:m.assembly.bodies[camera].centre_m,
        report,
    })
}
