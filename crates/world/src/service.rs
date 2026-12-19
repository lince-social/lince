//! How a part is fitted and taken out (Ailuros 05 "Describe the fasteners, latch travel, keys,
//! contact surfaces and tools at each connection … the ordered steps to release a part. Check the
//! path of the tool, fingers, plug and leaving part at each step", and "Give 19 the assembly
//! sequence, required tools and replaceable units").
//!
//! A [`Connection`] describes one mate as a person services it: its fasteners and the tool each
//! needs, the latch's travel, the key that fixes the one orientation the part enters in, the
//! surfaces that touch, the direction the part is inserted along and the play the fit allows.
//! A [`Release`] is the ordered steps that take one part out: unscrew, release the latch, unplug,
//! withdraw. Each step moves one thing — a tool, a finger, a plug or the leaving part — along a
//! straight path.
//!
//! [`ServicePlan::check`] refuses a release whose order is wrong (the part withdrawn while a
//! screw still holds it, a screw turned with the wrong tool, a part pulled out other than against
//! its insertion) and then sweeps every step's mover past everything else in the assembly with
//! [`interference::along_path`]: the first collision is reported with its step, its travel and
//! its witnesses, keyed to both occurrences. Things moved by an earlier step stand where that
//! step left them, so unplugging a cable first takes it out of the leaving part's way. Touching
//! is not a collision: surfaces in contact slide apart; only an overlap deeper than
//! [`CONTACT_MM`] blocks.
//!
//! The plan is saved under the package's `assembly/` directory ([`ServicePlan::save`]), with
//! every occurrence written as its slot ids.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;
use serde::{Deserialize, Serialize};

use crate::interference::{self, Body, Clearance, Transform};

/// The package directory a service plan is saved in.
pub const ASSEMBLY: &str = "assembly";
/// The schema a saved plan carries.
pub const SCHEMA: &str = "lince.service-plan/1";
/// How deep two bodies may meet before it counts as a collision, millimetres: surfaces in
/// contact are allowed to slide apart.
pub const CONTACT_MM: f64 = 1e-6;
/// How far from a straight pull against the insertion a withdrawal may lean, degrees.
pub const WITHDRAW_LEAN_DEG: f64 = 1.0;

/// One screw, rivet or clip at a connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fastener {
    pub name: String,
    /// What it is: `M3 × 8 pan head`, `snap clip`.
    pub kind: String,
    /// The tool that turns or releases it: `PH1 driver`.
    pub tool: String,
}

/// The key that lets a part enter in one orientation only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub name: String,
    /// The one turn about the insertion direction the part enters at, degrees.
    pub at_deg: f64,
}

/// A box in the assembly, millimetres: the shape a mover or an obstacle is checked as.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// The occurrence it belongs to, as slot ids from the assembly's root.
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

/// One mate as a person services it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    /// The two occurrences the mate pairs, as [`lince_scene::doc::mount::Mate::key`] names them.
    #[serde(with = "slots")]
    pub a: Vec<SlotId>,
    #[serde(with = "slots")]
    pub b: Vec<SlotId>,
    pub fasteners: Vec<Fastener>,
    /// How far the latch moves to release, millimetres; `None`: no latch.
    pub latch_travel_mm: Option<f64>,
    pub key: Option<Key>,
    /// The named surfaces that touch when fitted.
    pub contact_surfaces: Vec<String>,
    /// The unit direction the part enters along, in the assembly frame.
    pub insertion: [f64; 3],
    /// The play the fit allows across the insertion, millimetres.
    pub play_mm: f64,
}

/// What a step does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub enum Action {
    Unscrew { fastener: String },
    ReleaseLatch,
    Unplug { port: String },
    Withdraw,
}

/// What moves at a step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub enum Mover {
    Tool { name: String },
    Finger,
    Plug { port: String },
    Part,
}

/// One step of a release: an action, the thing that moves, its shape where the step starts and
/// the straight path it moves along, millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub action: Action,
    pub mover: Mover,
    pub shape: Shape,
    pub travel_mm: [f64; 3],
}

/// The ordered steps that take one part out through one connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    #[serde(with = "slots")]
    pub part: Vec<SlotId>,
    /// The connection it leaves, by index in the plan.
    pub connection: usize,
    pub steps: Vec<Step>,
}

/// The connections of an assembly, the releases of its replaceable units and the shapes
/// everything else is checked against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServicePlan {
    pub schema: String,
    pub connections: Vec<Connection>,
    pub releases: Vec<Release>,
    /// Everything that stays put unless a step moves it.
    pub obstacles: Vec<Shape>,
}

/// Why a release cannot be carried out as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Blocked {
    /// The steps are out of order or incomplete: which step, and why.
    Order { step: usize, why: String },
    /// A step's mover meets something on its path.
    Path {
        step: usize,
        /// How far the mover had gone when it met it, millimetres.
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

/// Why a plan could not be read, written or used.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Malformed(String),
    File {
        path: String,
        reason: String,
    },
    /// The part is offered in an orientation its key refuses.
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
    /// Whether the part may enter turned `offered_deg` about the insertion: a keyed connection
    /// admits its key's turn only, within a tenth of a degree.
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

    /// Checks release `release`: its order first, then every step's path. `Ok` holds the least
    /// clearance each step kept.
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

        // Where everything stands: the obstacles, moved by each step that moves one of them.
        let mut standing: Vec<Shape> = self.obstacles.clone();
        let mut kept = Vec::new();
        for (i, step) in r.steps.iter().enumerate() {
            let mover = step.shape.body();
            let path = [Transform::IDENTITY, Transform::translate(step.travel_mm)];
            let mut least: Option<Clearance> = None;
            let mut first: Option<(f64, Clearance)> = None;
            for obstacle in &standing {
                // Nothing collides with itself, and the leaving part's own subassembly leaves
                // with it.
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
            // A plug or a part moved here stays where this step left it.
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

    /// For 19: the steps of release `release`, in order, as a person reads them.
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

    /// For 19: every tool a release of this plan needs.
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

    /// For 19: the replaceable units, the parts a release takes out.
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

    /// Where plan `name` is saved under a package root: `assembly/<name>.service.json`. A name
    /// is lowercase letters, digits and dashes, so it never leaves the directory.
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

    /// Writes the plan under `assembly/`, through a partial file renamed into place.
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

/// Slot paths as the text of their ids.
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
