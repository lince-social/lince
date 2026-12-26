pub use lince_dynamics::jointed::JointKind;
use lince_dynamics::jointed::{
    self, BodyDef, BodyState, Contact, Fixture, Mass, MateDef, Mode, Rig,
};
use lince_network_solver::{
    motor::{Drive, Reading},
    thermal_model::{self, Projection},
};
use lince_scene::doc::rotate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const FORMAT: &str = "lince.mechanism/1";
pub const MAX_BYTES: usize = 65_536;
pub const STEP_NS: u64 = 5_000_000;
pub const DT: f64 = STEP_NS as f64 * 1e-9;
pub type Point = [f64; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub schema: String,
    pub name: String,
    pub revision: u32,
    pub gravity_m_s2: Point,
    pub bodies: Vec<Body>,
    pub joints: Vec<Joint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    pub id: u32,
    pub name: String,
    pub centre_m: Point,
    pub size_m: Point,
    pub density_kg_m3: f64,
    #[serde(default)]
    pub force_n: Point,
    pub fixed: bool,
    pub friction: f64,
    pub restitution: f64,
}

impl Body {
    pub fn block(id: u32, centre_m: Point, size_m: Point) -> Self {
        Self {
            id,
            name: format!("Part {id}"),
            centre_m,
            size_m,
            density_kg_m3: 600.,
            force_n: [0.; 3],
            fixed: false,
            friction: 0.4,
            restitution: 0.1,
        }
    }

    pub fn mass(&self) -> Mass {
        Mass::solid_box(
            self.size_m,
            self.density_kg_m3,
            format!("{} kg/m³ · uniform box", self.density_kg_m3),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub id: u32,
    pub bodies: [u32; 2],
    pub kind: JointKind,
    pub pivot_m: Point,
    pub axis: Point,
    pub limits: Option<[f64; 2]>,
    pub motor: Option<Motor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motor {
    pub volts: f64,
    pub loop_ohms: f64,
    pub winding_ohms: f64,
    pub nm_a: f64,
    pub heat_capacity_j_k: f64,
    pub cooling_w_k: f64,
    pub ambient_k: f64,
}

impl Default for Motor {
    fn default() -> Self {
        let d = Drive::default();
        Self {
            volts: d.supply_volts,
            loop_ohms: d.loop_ohms,
            winding_ohms: d.winding_ohms,
            nm_a: d.newton_metres_per_amp,
            heat_capacity_j_k: 25.,
            cooling_w_k: 0.5,
            ambient_k: 293.15,
        }
    }
}

impl Motor {
    fn read(self, speed: f64) -> Result<Reading, String> {
        let drive = Drive {
            supply_volts: self.volts,
            loop_ohms: self.loop_ohms,
            winding_ohms: self.winding_ohms,
            volts_per_radian_per_s: self.nm_a,
            newton_metres_per_amp: self.nm_a,
        };
        drive
            .reduced(speed)
            .and_then(|d| d.on_supply(self.volts, self.loop_ohms))
            .map_err(|e| format!("DC drive failed ({e:?})"))
    }

    fn thermal(self) -> Result<Projection, String> {
        if !(-1000.0..=1000.).contains(&self.volts)
            || !(0.001..=1e6).contains(&self.winding_ohms)
            || !(0.001..=1e6).contains(&self.loop_ohms)
            || !(0.000001..=100.).contains(&self.nm_a)
            || !(0.001..=1e9).contains(&self.heat_capacity_j_k)
            || !(0.0..=1e6).contains(&self.cooling_w_k)
        {
            return Err("Check voltage, positive resistances, motor constant, heat capacity and nonnegative cooling.".into());
        }
        thermal_model::project(&[self.ambient_k; 3], self.heat_capacity_j_k, 0., 1e-8)
            .map_err(str::to_owned)
    }
}

impl Default for Definition {
    fn default() -> Self {
        Self {
            schema: FORMAT.into(),
            name: "Untitled mechanism".into(),
            revision: 1,
            gravity_m_s2: [0., -9.81, 0.],
            bodies: Vec::new(),
            joints: Vec::new(),
        }
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
}

fn bounded(v: Point, max: f64) -> bool {
    v.iter().all(|x| x.abs() <= max)
}

impl Definition {
    pub fn append_link(&mut self, from: Option<u32>) -> Result<u32, String> {
        let id = self
            .bodies
            .iter()
            .map(|b| b.id)
            .max()
            .unwrap_or_default()
            .checked_add(1)
            .ok_or("Body IDs exhausted")?;
        let mut body = Body::block(id, [0.; 3], [0.18, 0.1, 0.1]);
        if let Some(base) = from {
            let support = self
                .bodies
                .iter()
                .find(|b| b.id == base)
                .ok_or("Select a support.")?;
            let mut pivot = support.centre_m;
            pivot[1] -= support.size_m[1] / 2.;
            body.size_m = [0.04, 0.25, 0.04];
            body.centre_m = pivot;
            body.centre_m[1] -= body.size_m[1] / 2.;
            let number = self
                .joints
                .iter()
                .map(|j| j.id)
                .max()
                .unwrap_or_default()
                .checked_add(1)
                .ok_or("Joint IDs exhausted")?;
            self.joints.push(Joint {
                id: number,
                bodies: [base, id],
                kind: JointKind::Revolute,
                pivot_m: pivot,
                axis: [0., 0., 1.],
                limits: None,
                motor: None,
            });
        } else {
            body.fixed = true;
            body.name = format!("Support {id}");
        }
        self.bodies.push(body);
        if let Err(error) = self.validate() {
            self.bodies.pop();
            if from.is_some() {
                self.joints.pop();
            }
            return Err(error);
        }
        Ok(id)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Mechanism exceeds 64 KiB.".into());
        }
        let model: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        model.validate()?;
        Ok(model)
    }

    pub fn encode(&self) -> Result<String, String> {
        self.validate()?;
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        if text.len() > MAX_BYTES {
            return Err("Mechanism exceeds 64 KiB.".into());
        }
        Ok(text)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.fixture().map(|_| ())
    }

    fn fixture(&self) -> Result<Fixture, String> {
        if self.schema != FORMAT || self.revision == 0 || !valid_name(&self.name) {
            return Err(format!(
                "Use {FORMAT}, a positive revision and a name of 1–128 bytes."
            ));
        }
        if self.bodies.len() > 64 || self.joints.len() > 96 || !bounded(self.gravity_m_s2, 1000.) {
            return Err(
                "Use up to 64 bodies and 96 joints, with gravity within ±1000 m/s² per axis."
                    .into(),
            );
        }
        let mut ids = BTreeMap::new();
        let mut bodies = Vec::new();
        for b in &self.bodies {
            if b.id == 0 || ids.insert(b.id, bodies.len()).is_some() || !valid_name(&b.name) {
                return Err(format!(
                    "Body {} needs a unique positive ID and a name of 1–128 bytes.",
                    b.id
                ));
            }
            if !bounded(b.force_n, 1e6) || (b.fixed && b.force_n != [0.; 3]) {
                return Err(format!(
                    "Apply force to a movable body within ±1000000 N per axis. Check {}.",
                    b.name
                ));
            }
            if !bounded(b.centre_m, 1e4)
                || !b.size_m.iter().all(|x| (0.001..=1000.).contains(x))
                || !(0.001..=1e6).contains(&b.density_kg_m3)
                || !(0.0..=10.).contains(&b.friction)
                || !(0.0..=1.).contains(&b.restitution)
            {
                return Err(format!(
                    "{} needs sizes of 0.001–1000 m, a centre within ±10 km, density 0.001–1000000 kg/m³, friction 0–10 and bounce 0–1.",
                    b.name
                ));
            }
            bodies.push(BodyDef {
                source: b.id.into(),
                name: b.name.clone(),
                mode: if b.fixed { Mode::Fixed } else { Mode::Dynamic },
                half: b.size_m.map(|s| s / 2.),
                at: b.centre_m,
                turn: 0.,
                mass: b.mass(),
                contact: Contact {
                    friction: b.friction,
                    restitution: b.restitution,
                },
            });
        }
        let mut links = BTreeSet::new();
        let mut mates = Vec::new();
        for j in &self.joints {
            if j.id == 0 || !links.insert(j.id) || j.bodies[0] == j.bodies[1] {
                return Err(format!(
                    "Joint {} needs a unique positive ID and two distinct bodies.",
                    j.id
                ));
            }
            let [Some(&a), Some(&b)] = j.bodies.map(|id| ids.get(&id)) else {
                return Err(format!(
                    "Joint {} references a missing body. Remove the joint first.",
                    j.id
                ));
            };
            let length = j.axis[0].hypot(j.axis[1]).hypot(j.axis[2]);
            if !(1e-9..=1e9).contains(&length) || !bounded(j.pivot_m, 1e4) {
                return Err(format!(
                    "Joint {} needs a nonzero axis and a pivot within ±10 km.",
                    j.id
                ));
            }
            if let Some([lo, hi]) = j.limits {
                let max = match j.kind {
                    JointKind::Fixed => return Err("A fixed joint has no travel limits.".into()),
                    JointKind::Prismatic | JointKind::Cylindrical => 1e4,
                    _ => std::f64::consts::PI,
                };
                if !(-max..=0.).contains(&lo) || !(0.0..=max).contains(&hi) {
                    return Err(format!(
                        "Joint {} limits must include zero and stay within ±{max:.4}.",
                        j.id
                    ));
                }
            }
            if let Some(drive) = j.motor {
                if j.kind != JointKind::Revolute {
                    return Err("A shaft needs a revolute joint.".into());
                }
                drive.thermal()?;
                drive.read(0.)?;
            }
            let anchors = [a, b].map(|i| std::array::from_fn(|d| j.pivot_m[d] - bodies[i].at[d]));
            mates.push(MateDef {
                name: format!("Joint {}", j.id),
                bodies: [a, b],
                kind: j.kind,
                anchors,
                axes: [j.axis.map(|x| x / length); 2],
                limits: j.limits,
            });
        }
        let fixture = Fixture {
            bodies,
            gravity: self.gravity_m_s2,
            step: DT,
            mates,
            hinges: vec![],
        };
        jointed::check(&fixture).map_err(|e| e.to_string())?;
        Ok(fixture)
    }

    pub fn instantiate(&self) -> Result<Instance, String> {
        let rig = Rig::new(self.fixture()?).map_err(|e| e.to_string())?;
        let mut drives = Vec::new();
        for (i, j) in self.joints.iter().enumerate() {
            if let Some(motor) = j.motor {
                drives.push(Actuator {
                    index: i,
                    motor,
                    reading: motor.read(0.)?,
                    heat: motor.thermal()?,
                });
            }
        }
        Ok(Instance {
            rig,
            drives,
            powered: true,
            grab: None,
            loads: self
                .bodies
                .iter()
                .enumerate()
                .filter(|(_, b)| b.force_n != [0.; 3])
                .map(|(i, b)| (i, b.force_n.map(|f| f * DT)))
                .collect(),
        })
    }
}

struct Actuator {
    index: usize,
    motor: Motor,
    reading: Reading,
    heat: Projection,
}

pub struct Instance {
    rig: Rig,
    drives: Vec<Actuator>,
    powered: bool,
    loads: Vec<(usize, Point)>,
    grab: Option<(usize, Point)>,
}

impl Instance {
    pub fn tick(&self) -> u64 {
        self.rig.tick()
    }
    pub fn state(&self, index: usize) -> Option<BodyState> {
        self.rig.state(index)
    }
    pub fn drive(&self, joint_index: usize) -> Option<(Reading, f64)> {
        self.drives
            .iter()
            .find(|d| d.index == joint_index)
            .map(|d| (d.reading, d.heat.kelvin))
    }

    pub fn power(&mut self, on: bool) {
        self.powered = on;
    }

    pub fn push(&mut self, index: usize, impulse: Point, point: Point) -> Result<(), String> {
        let body = self
            .rig
            .fixture()
            .bodies
            .get(index)
            .ok_or("Select a body first.")?;
        if body.mode != Mode::Dynamic || !bounded(impulse, 1e4) || !bounded(point, 1e5) {
            return Err("Choose a movable body and a finite push within ±10000 N·s.".into());
        }
        self.rig.impulse(index, impulse, point);
        Ok(())
    }

    pub fn pull(&mut self, index: usize, target: Point) -> Result<(), String> {
        if !bounded(target, 1e5)
            || !self
                .rig
                .fixture()
                .bodies
                .get(index)
                .is_some_and(|b| b.mode == Mode::Dynamic)
        {
            return Err("Grab a movable body in the view.".into());
        }
        self.grab = Some((index, target));
        Ok(())
    }

    pub fn release(&mut self) {
        self.grab = None;
    }

    pub fn step(&mut self) -> Result<(), String> {
        let start = self.rig.tick() * STEP_NS;
        let mut exchanges = Vec::with_capacity(self.drives.len());
        for d in &self.drives {
            let m = &self.rig.fixture().mates[d.index];
            let [a, b] = m.bodies;
            let base = self.rig.state(a).ok_or("Missing base")?;
            let moving = self.rig.state(b).ok_or("Missing rotor")?;
            let axis = rotate(base.rotation, m.axes[0]);
            let speed = (0..3)
                .map(|k| (moving.spin[k] - base.spin[k]) * axis[k])
                .sum();
            let mut motor = d.motor;
            if !self.powered {
                motor.volts = 0.;
            }
            let reading = motor.read(speed)?;
            let heat = d.heat.held(
                start,
                start + STEP_NS,
                d.motor.cooling_w_k,
                d.motor.ambient_k,
                reading.winding_watts,
            )?;
            let impulse = axis.map(|x| x * reading.torque_nm * DT);
            exchanges.push((a, b, impulse, reading, heat));
        }
        for (d, (a, b, impulse, reading, heat)) in self.drives.iter_mut().zip(exchanges) {
            self.rig
                .angular_impulse(a, impulse.map(|v| -v))
                .map_err(|e| e.to_string())?;
            self.rig
                .angular_impulse(b, impulse)
                .map_err(|e| e.to_string())?;
            d.heat = heat;
            d.reading = reading;
        }
        for &(i, impulse) in &self.loads {
            let p = self.rig.state(i).ok_or("Missing force target.")?.at;
            self.rig.impulse(i, impulse, p);
        }
        if let Some((i, target)) = self.grab {
            let s = self.rig.state(i).ok_or("Missing grabbed body.")?;
            let mass = self.rig.fixture().bodies[i].mass.kilograms;
            let impulse = std::array::from_fn(|k| {
                let acceleration = 400. * (target[k] - s.at[k]) - 40. * s.velocity[k];
                acceleration.clamp(-200., 200.) * mass * DT
            });
            self.rig.impulse(i, impulse, s.at);
        }
        self.rig.step();
        for i in 0..self.rig.fixture().bodies.len() {
            let s = self.rig.state(i).ok_or("Missing body")?;
            if !bounded(s.at, 1e5)
                || !bounded(s.velocity, 1e5)
                || !bounded(s.spin, 1e5)
                || !s.rotation.iter().all(|v| v.is_finite())
            {
                return Err("Motion exceeded the simulation range. Reset and check dimensions, inertia and input.".into());
            }
        }
        Ok(())
    }
}
