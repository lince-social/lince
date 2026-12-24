use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;
use serde::{Deserialize, Serialize};

use crate::interference::{self, Body, Clearance, Transform};

pub const ASSEMBLY: &str = "assembly";
pub const SCHEMA: &str = "lince.service-plan/1";
pub const CONTACT_MM: f64 = 1e-6;
pub const WITHDRAW_LEAN_DEG: f64 = 1.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fastener {
    pub name: String,
    pub kind: String,
    pub tool: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub name: String,
    pub at_deg: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    #[serde(with = "slots")]
    pub occurrence: Vec<SlotId>,
    pub centre_mm: [f64; 3],
    pub size_mm: [f64; 3],
}

impl Shape {
    pub fn body(&self) -> Body {
        Body::box_mm(self.occurrence.clone(), self.centre_mm, self.size_mm)
    }

    fn moved(&self, by: [f64; 3]) -> Shape {
        Shape {
            centre_mm: std::array::from_fn(|k| self.centre_mm[k] + by[k]),
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    #[serde(with = "slots")]
    pub a: Vec<SlotId>,
    #[serde(with = "slots")]
    pub b: Vec<SlotId>,
    pub fasteners: Vec<Fastener>,
    pub latch_travel_mm: Option<f64>,
    pub key: Option<Key>,
    pub contact_surfaces: Vec<String>,
    pub insertion: [f64; 3],
    pub play_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub enum Action {
    Unscrew { fastener: String },
    ReleaseLatch,
    Unplug { port: String },
    Withdraw,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub enum Mover {
    Tool { name: String },
    Finger,
    Plug { port: String },
    Part,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub action: Action,
    pub mover: Mover,
    pub shape: Shape,
    pub travel_mm: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    #[serde(with = "slots")]
    pub part: Vec<SlotId>,
    pub connection: usize,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServicePlan {
    pub schema: String,
    pub connections: Vec<Connection>,
    pub releases: Vec<Release>,
    pub obstacles: Vec<Shape>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Blocked {
    Order { step: usize, why: String },
    Path {
        step: usize,
        travel_mm: f64,
        contact: Clearance,
    },
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Blocked::Order { step, why } => write!(f, "step {}: {why}", step + 1),
            Blocked::Path {
                step,
                travel_mm,
                contact,
            } => write!(
                f,
                "step {}: blocked after {travel_mm:.3} mm, {:.3} mm deep",
                step + 1,
                -contact.gap_mm
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Malformed(String),
    File {
        path: String,
        reason: String,
    },
    Keyed {
        key: String,
        at_deg: f64,
        offered_deg: f64,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Malformed(why) => write!(f, "the service plan is malformed: {why}"),
            Error::File { path, reason } => write!(f, "{path}: {reason}"),
            Error::Keyed {
                key,
                at_deg,
                offered_deg,
            } => write!(
                f,
                "key {key} admits the part at {at_deg}° only, not at {offered_deg}°"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl Connection {
    pub fn admits(&self, offered_deg: f64) -> Result<(), Error> {
        let Some(key) = &self.key else {
            return Ok(());
        };
        let off = (offered_deg - key.at_deg).rem_euclid(360.0);
        if off.min(360.0 - off) <= 0.1 {
            Ok(())
        } else {
            Err(Error::Keyed {
                key: key.name.clone(),
                at_deg: key.at_deg,
                offered_deg,
            })
        }
    }
}

impl ServicePlan {
    pub fn new(connections: Vec<Connection>, obstacles: Vec<Shape>) -> ServicePlan {
        ServicePlan {
            schema: SCHEMA.into(),
            connections,
            releases: Vec::new(),
            obstacles,
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if self.schema != SCHEMA {
            return Err(Error::Malformed(format!("schema {}", self.schema)));
        }
        for (i, c) in self.connections.iter().enumerate() {
            let n = c.insertion.iter().map(|v| v * v).sum::<f64>().sqrt();
            if !((n - 1.0).abs() < 1e-9) {
                return Err(Error::Malformed(format!(
                    "connection {i}'s insertion is not a unit direction"
                )));
            }
            if !(c.play_mm.is_finite() && c.play_mm >= 0.0)
                || c.latch_travel_mm
                    .is_some_and(|t| !(t.is_finite() && t > 0.0))
            {
                return Err(Error::Malformed(format!(
                    "connection {i}'s play or latch travel"
                )));
            }
        }
        for (i, r) in self.releases.iter().enumerate() {
            if r.connection >= self.connections.len() {
                return Err(Error::Malformed(format!(
                    "release {i} names connection {}",
                    r.connection
                )));
            }
        }
        let shapes = self.obstacles.iter().chain(
            self.releases
                .iter()
                .flat_map(|r| r.steps.iter().map(|s| &s.shape)),
        );
        for shape in shapes {
            let finite = shape.centre_mm.iter().all(|v| v.is_finite());
            if !finite || shape.size_mm.iter().any(|v| !(v.is_finite() && *v > 0.0)) {
                return Err(Error::Malformed("a shape with no extent".into()));
            }
        }
        Ok(())
    }

    pub fn check(&self, release: usize) -> Result<Vec<Clearance>, Blocked> {
        let order = |step: usize, why: String| Blocked::Order { step, why };
        let r = self
            .releases
            .get(release)
            .ok_or_else(|| order(0, format!("there is no release {release}")))?;
        let connection = self
            .connections
            .get(r.connection)
            .ok_or_else(|| order(0, format!("there is no connection {}", r.connection)))?;
        self.check_order(r, connection)?;

        let mut standing: Vec<Shape> = self.obstacles.clone();
        let mut kept = Vec::new();
        for (i, step) in r.steps.iter().enumerate() {
            let mover = step.shape.body();
            let path = [Transform::IDENTITY, Transform::translate(step.travel_mm)];
            let mut least: Option<Clearance> = None;
            let mut first: Option<(f64, Clearance)> = None;
            for obstacle in &standing {
                if obstacle.occurrence.starts_with(&step.shape.occurrence)
                    || (step.mover == Mover::Part && obstacle.occurrence.starts_with(&r.part))
                {
                    continue;
                }
                let swept = interference::along_path(&mover, &obstacle.body(), &path, -CONTACT_MM);
                if let (Some((_, contact)), Some(travel)) = (swept.first_collision, swept.travel_mm)
                    && first.as_ref().is_none_or(|(t, _)| travel < *t)
                {
                    first = Some((travel, contact));
                }
                if least
                    .as_ref()
                    .is_none_or(|l| swept.minimum.gap_mm < l.gap_mm)
                {
                    least = Some(swept.minimum);
                }
            }
            if let Some((travel_mm, contact)) = first {
                return Err(Blocked::Path {
                    step: i,
                    travel_mm,
                    contact,
                });
            }
            if let Some(least) = least {
                kept.push(least);
            }
            for shape in standing.iter_mut() {
                if shape.occurrence.starts_with(&step.shape.occurrence) {
                    *shape = shape.moved(step.travel_mm);
                }
            }
        }
        Ok(kept)
    }

    fn check_order(&self, r: &Release, c: &Connection) -> Result<(), Blocked> {
        let order = |step: usize, why: String| Blocked::Order { step, why };
        let last = r
            .steps
            .len()
            .checked_sub(1)
            .ok_or_else(|| order(0, "no steps".into()))?;
        let mut unscrewed = BTreeSet::new();
        let mut latch_released = false;
        for (i, step) in r.steps.iter().enumerate() {
            match &step.action {
                Action::Unscrew { fastener } => {
                    let f = c
                        .fasteners
                        .iter()
                        .find(|f| &f.name == fastener)
                        .ok_or_else(|| {
                            order(i, format!("the connection has no fastener {fastener}"))
                        })?;
                    match &step.mover {
                        Mover::Tool { name } if *name == f.tool => (),
                        other => {
                            return Err(order(
                                i,
                                format!("{fastener} needs the {}, not {other:?}", f.tool),
                            ));
                        }
                    }
                    unscrewed.insert(fastener.as_str());
                }
                Action::ReleaseLatch => {
                    let needed = c
                        .latch_travel_mm
                        .ok_or_else(|| order(i, "the connection has no latch".into()))?;
                    if !matches!(step.mover, Mover::Finger | Mover::Tool { .. }) {
                        return Err(order(i, "a latch is released by a finger or a tool".into()));
                    }
                    let moved = step.travel_mm.iter().map(|v| v * v).sum::<f64>().sqrt();
                    if moved + 1e-9 < needed {
                        return Err(order(
                            i,
                            format!("the latch needs {needed} mm, the step moves {moved} mm"),
                        ));
                    }
                    latch_released = true;
                }
                Action::Unplug { port } => {
                    if step.mover != (Mover::Plug { port: port.clone() }) {
                        return Err(order(i, format!("unplugging {port} moves its plug")));
                    }
                }
                Action::Withdraw => {
                    if i != last {
                        return Err(order(i, "the part is withdrawn last".into()));
                    }
                    if step.mover != Mover::Part {
                        return Err(order(i, "a withdrawal moves the part".into()));
                    }
                    if let Some(f) = c
                        .fasteners
                        .iter()
                        .find(|f| !unscrewed.contains(f.name.as_str()))
                    {
                        return Err(order(i, format!("{} still holds the part", f.name)));
                    }
                    if c.latch_travel_mm.is_some() && !latch_released {
                        return Err(order(i, "the latch still holds the part".into()));
                    }
                    let length = step.travel_mm.iter().map(|v| v * v).sum::<f64>().sqrt();
                    let against = -step
                        .travel_mm
                        .iter()
                        .zip(c.insertion)
                        .map(|(a, b)| a * b)
                        .sum::<f64>()
                        / length;
                    if !(length > 0.0 && against >= WITHDRAW_LEAN_DEG.to_radians().cos()) {
                        return Err(order(
                            i,
                            "the part leaves against its insertion direction".into(),
                        ));
                    }
                }
            }
        }
        if r.steps[last].action != Action::Withdraw {
            return Err(order(last, "a release ends with the part withdrawn".into()));
        }
        Ok(())
    }

    pub fn sequence(&self, release: usize) -> Vec<String> {
        let Some(r) = self.releases.get(release) else {
            return Vec::new();
        };
        r.steps
            .iter()
            .map(|s| match (&s.action, &s.mover) {
                (Action::Unscrew { fastener }, Mover::Tool { name }) => {
                    format!("unscrew {fastener} with the {name}")
                }
                (Action::Unscrew { fastener }, _) => format!("unscrew {fastener}"),
                (Action::ReleaseLatch, _) => "release the latch".into(),
                (Action::Unplug { port }, _) => format!("unplug {port}"),
                (Action::Withdraw, _) => "withdraw the part".into(),
            })
            .collect()
    }

    pub fn tools(&self) -> BTreeSet<String> {
        self.releases
            .iter()
            .flat_map(|r| &r.steps)
            .filter_map(|s| match &s.mover {
                Mover::Tool { name } => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn replaceable_units(&self) -> Vec<Vec<SlotId>> {
        self.releases.iter().map(|r| r.part.clone()).collect()
    }

    pub fn to_json(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("a plan always serializes");
        bytes.push(b'\n');
        bytes
    }

    pub fn from_json(bytes: &[u8]) -> Result<ServicePlan, Error> {
        let plan: ServicePlan =
            serde_json::from_slice(bytes).map_err(|e| Error::Malformed(e.to_string()))?;
        plan.validate()?;
        Ok(plan)
    }

    pub fn path(root: &Path, name: &str) -> Result<PathBuf, Error> {
        let ok = !name.is_empty()
            && name.len() <= 64
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !ok {
            return Err(Error::Malformed(format!("{name:?} is not a plan name")));
        }
        Ok(root.join(ASSEMBLY).join(format!("{name}.service.json")))
    }

    pub fn save(&self, root: &Path, name: &str) -> Result<PathBuf, Error> {
        self.validate()?;
        let path = ServicePlan::path(root, name)?;
        let failed = |e: std::io::Error| Error::File {
            path: format!("{ASSEMBLY}/{name}.service.json"),
            reason: e.to_string(),
        };
        std::fs::create_dir_all(root.join(ASSEMBLY)).map_err(failed)?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, self.to_json()).map_err(failed)?;
        std::fs::rename(&partial, &path).map_err(failed)?;
        Ok(path)
    }

    pub fn open(root: &Path, name: &str) -> Result<ServicePlan, Error> {
        let path = ServicePlan::path(root, name)?;
        let bytes = std::fs::read(&path).map_err(|e| Error::File {
            path: format!("{ASSEMBLY}/{name}.service.json"),
            reason: e.to_string(),
        })?;
        ServicePlan::from_json(&bytes)
    }
}

mod slots {
    use super::{Pid, SlotId};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(path: &[SlotId], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(path.iter().map(|slot| slot.0.to_string()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<SlotId>, D::Error> {
        let texts: Vec<String> = Vec::deserialize(d)?;
        texts
            .iter()
            .map(|t| {
                let hex: String = t.chars().filter(|c| *c != '-').collect();
                if hex.len() != 32 {
                    return Err(serde::de::Error::custom(format!("{t} is not a slot id")));
                }
                u128::from_str_radix(&hex, 16)
                    .map(|v| SlotId(Pid(v)))
                    .map_err(|_| serde::de::Error::custom(format!("{t} is not a slot id")))
            })
            .collect()
    }
}
