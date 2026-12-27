use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::sketch::{Analysis, Drawing, SNAP_MM};
use super::solid::{self, Axis, BooleanOp, FaceWatch, Frame, Program, Region, Segment, Step};
use crate::cad_history::{Cache, Product};
use crate::sheet_metal::{Bend, Sheet, Stock};

pub const SCHEMA: &str = "ailuros.features/1";
pub const EARLIER_SCHEMA: &str = "lince.cad-history/1";
pub const MAX_FEATURES: usize = 4096;
pub const MAX_COPIES: u32 = 64;

pub const ROLES: [&str; 5] = ["plane", "face", "edge", "axis", "body"];

pub fn role(text: &str) -> Option<&'static str> {
    ROLES.into_iter().find(|r| *r == text)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FeatureId(pub u32);

impl fmt::Display for FeatureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "feature {}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub value: f64,
    pub unit: String,
    pub text: String,
}

impl Parameter {
    pub fn new(value: f64, unit: &str, text: &str) -> Result<Parameter, Error> {
        let p = Parameter {
            value,
            unit: unit.to_owned(),
            text: text.to_owned(),
        };
        p.validate()?;
        match text.trim().parse::<f64>() {
            Ok(parsed) if parsed == value => Ok(p),
            Ok(parsed) => Err(Error::Precision {
                text: text.to_owned(),
                value,
                parsed,
            }),
            Err(_) => Err(Error::Unparsed {
                text: text.to_owned(),
            }),
        }
    }

    pub fn typed(text: &str, unit: &str) -> Result<Parameter, Error> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::Unparsed {
                text: text.to_owned(),
            });
        }
        let split = text
            .char_indices()
            .find(|(_, c)| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .map_or(text.len(), |(at, _)| at);
        let (number, suffix) = text.split_at(split);
        let suffix = suffix.trim();
        match number.parse::<f64>() {
            Ok(value) if suffix.is_empty() || suffix == unit => Parameter::new(value, unit, number),
            Ok(_) => Err(Error::Unit {
                text: text.to_owned(),
                expected: unit.to_owned(),
            }),
            Err(_) => {
                let named = text.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                    && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if named {
                    Parameter::driven(text, unit)
                } else {
                    Err(Error::Unparsed {
                        text: text.to_owned(),
                    })
                }
            }
        }
    }

    pub fn of(value: f64, unit: &str) -> Result<Parameter, Error> {
        let text = format!("{value}");
        Parameter::new(value, unit, &text)
    }

    pub fn driven(name: &str, unit: &str) -> Result<Parameter, Error> {
        if name.trim().is_empty() || name.trim().parse::<f64>().is_ok() {
            return Err(Error::Unparsed {
                text: name.to_owned(),
            });
        }
        let p = Parameter {
            value: 0.,
            unit: unit.to_owned(),
            text: name.to_owned(),
        };
        p.validate()?;
        Ok(p)
    }

    pub fn drives(&self) -> Option<&str> {
        match self.text.trim().parse::<f64>() {
            Ok(_) => None,
            Err(_) => Some(self.text.trim()),
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if self.unit.trim().is_empty() {
            return Err(Error::NoUnit {
                text: self.text.clone(),
            });
        }
        if self.text.trim().is_empty() || !self.value.is_finite() {
            return Err(Error::Unparsed {
                text: self.text.clone(),
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Reference {
    pub feature: FeatureId,
    pub role: &'static str,
    pub tag: String,
}

impl Reference {
    pub fn new(feature: FeatureId, role: &'static str, tag: &str) -> Reference {
        Reference {
            feature,
            role,
            tag: tag.to_owned(),
        }
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}:{}", self.feature.0, self.role, self.tag)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FeatureKind {
    Plane,
    Sketch,
    Extrude,
    Cut,
    Hole,
    Fillet,
    Chamfer,
    Shell,
    Pattern,
    Mirror,
    Drawing,
    DatumPlane,
    DatumAxis,
    Revolve,
    Union,
    Subtract,
    Intersect,
    Section,
    Sheet,
    Flange,
    Import,
}

pub const KINDS: [FeatureKind; 21] = [
    FeatureKind::Plane,
    FeatureKind::DatumPlane,
    FeatureKind::DatumAxis,
    FeatureKind::Sketch,
    FeatureKind::Drawing,
    FeatureKind::Extrude,
    FeatureKind::Revolve,
    FeatureKind::Union,
    FeatureKind::Subtract,
    FeatureKind::Intersect,
    FeatureKind::Cut,
    FeatureKind::Hole,
    FeatureKind::Fillet,
    FeatureKind::Chamfer,
    FeatureKind::Shell,
    FeatureKind::Pattern,
    FeatureKind::Mirror,
    FeatureKind::Section,
    FeatureKind::Sheet,
    FeatureKind::Flange,
    FeatureKind::Import,
];

impl FeatureKind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Plane => "plane",
            Self::Sketch => "sketch",
            Self::Extrude => "extrude",
            Self::Cut => "cut",
            Self::Hole => "hole",
            Self::Fillet => "fillet",
            Self::Chamfer => "chamfer",
            Self::Shell => "shell",
            Self::Pattern => "pattern",
            Self::Mirror => "mirror",
            Self::Drawing => "drawing",
            Self::DatumPlane => "datum-plane",
            Self::DatumAxis => "datum-axis",
            Self::Revolve => "revolve",
            Self::Union => "union",
            Self::Subtract => "subtract",
            Self::Intersect => "intersect",
            Self::Section => "section",
            Self::Sheet => "sheet",
            Self::Flange => "flange",
            Self::Import => "import",
        }
    }

    pub fn from_word(text: &str) -> Option<FeatureKind> {
        KINDS.into_iter().find(|k| k.word() == text)
    }

    pub fn parameters(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Plane => &[("offset_mm", "mm")],
            Self::Sketch => &[("width_mm", "mm"), ("depth_mm", "mm")],
            Self::Extrude => &[("height_mm", "mm"), ("top_scale", "1")],
            Self::Cut => &[
                ("width_mm", "mm"),
                ("depth_mm", "mm"),
                ("x_mm", "mm"),
                ("y_mm", "mm"),
            ],
            Self::Hole => &[
                ("diameter_mm", "mm"),
                ("x_mm", "mm"),
                ("y_mm", "mm"),
                ("depth_mm", "mm"),
            ],
            Self::Fillet => &[("radius_mm", "mm")],
            Self::Chamfer => &[("distance_mm", "mm")],
            Self::Shell => &[("thickness_mm", "mm")],
            Self::Pattern => &[("count", "1"), ("spacing_mm", "mm"), ("direction_deg", "deg")],
            Self::Mirror => &[("plane_x_mm", "mm")],
            Self::Drawing => &[],
            Self::DatumPlane | Self::DatumAxis => &[
                ("x_mm", "mm"),
                ("y_mm", "mm"),
                ("z_mm", "mm"),
                ("tilt_deg", "deg"),
                ("turn_deg", "deg"),
            ],
            Self::Revolve => &[("angle_deg", "deg")],
            Self::Union | Self::Subtract | Self::Intersect => &[],
            Self::Section => &[("offset_mm", "mm")],
            Self::Sheet => &[
                ("thickness_mm", "mm"),
                ("width_mm", "mm"),
                ("length_mm", "mm"),
                ("k_factor", "1"),
            ],
            Self::Flange => &[("length_mm", "mm"), ("radius_mm", "mm"), ("angle_deg", "deg")],
            Self::Import => &[],
        }
    }

    pub fn parameter(self, name: &str) -> Option<(&'static str, &'static str)> {
        let name = name.trim();
        self.parameters().iter().copied().find(|(known, unit)| {
            *known == name
                || (*unit != "1"
                    && known
                        .strip_suffix(&format!("_{unit}"))
                        .is_some_and(|bare| bare == name))
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub id: FeatureId,
    pub kind: FeatureKind,
    pub inputs: Vec<Reference>,
    pub parameters: BTreeMap<String, Parameter>,
    pub suppressed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub datum: Reference,
    pub at_mm: [f64; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub name: Option<String>,
    pub features: Vec<Feature>,
    pub parameters: BTreeMap<String, Parameter>,
    pub placement: Option<Placement>,
    pub removed: BTreeSet<Reference>,
    pub drawings: BTreeMap<FeatureId, super::sketch::Drawing>,
    pub names: BTreeMap<FeatureId, String>,
    pub choices: BTreeMap<Reference, [f64; 3]>,
    pub imports: BTreeMap<FeatureId, super::exchange::Imported>,
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl History {
    pub fn push(
        &mut self,
        kind: FeatureKind,
        inputs: Vec<Reference>,
        parameters: BTreeMap<String, Parameter>,
    ) -> Result<FeatureId, Error> {
        if self.features.len() >= MAX_FEATURES {
            return Err(Error::TooManyFeatures {
                limit: MAX_FEATURES,
            });
        }
        let id = self.next_id();
        for (name, parameter) in &parameters {
            parameter.validate().map_err(|_| Error::Parameter {
                feature: id,
                name: name.clone(),
                reason: "a value needs a finite number, a unit and its authored text".into(),
            })?;
        }
        self.features.push(Feature {
            id,
            kind,
            inputs,
            parameters,
            suppressed: false,
        });
        Ok(id)
    }

    pub fn next_id(&self) -> FeatureId {
        FeatureId(
            self.features
                .iter()
                .map(|f| f.id.0)
                .max()
                .map_or(1, |m| m.saturating_add(1)),
        )
    }

    pub fn feature(&self, id: FeatureId) -> Option<&Feature> {
        self.features.iter().find(|f| f.id == id)
    }

    pub fn named(&self, name: &str) -> Option<FeatureId> {
        self.names
            .iter()
            .find(|(_, n)| n.as_str() == name)
            .map(|(id, _)| *id)
    }

    pub fn label(&self, id: FeatureId) -> String {
        match self.names.get(&id) {
            Some(name) => format!("{name} ({})", id.0),
            None => format!("feature {}", id.0),
        }
    }

    pub fn feature_mut(&mut self, id: FeatureId) -> Option<&mut Feature> {
        self.features.iter_mut().find(|f| f.id == id)
    }

    pub fn dependents(&self, id: FeatureId) -> Vec<FeatureId> {
        let mut reached = BTreeSet::from([id]);
        let mut found = BTreeSet::new();
        for _ in 0..self.features.len() {
            let mut grown = false;
            for f in self.features.iter().filter(|f| !f.suppressed) {
                if f.id == id || found.contains(&f.id) {
                    continue;
                }
                if f.inputs.iter().any(|r| reached.contains(&r.feature)) {
                    found.insert(f.id);
                    reached.insert(f.id);
                    grown = true;
                }
            }
            if !grown {
                break;
            }
        }
        found.into_iter().collect()
    }

    pub fn to_json(&self) -> Vec<u8> {
        let wire = WireHistory {
            schema: SCHEMA.to_owned(),
            name: self.name.clone(),
            parameters: self
                .parameters
                .iter()
                .map(|(k, v)| (k.clone(), WireParameter::of(v)))
                .collect(),
            placement: self.placement.as_ref().map(|p| WirePlacement {
                datum: WireReference::of(&p.datum),
                at_mm: p.at_mm,
            }),
            removed: self.removed.iter().map(WireReference::of).collect(),
            features: self
                .features
                .iter()
                .map(|f| WireFeature {
                    id: f.id.0,
                    kind: f.kind.word().to_owned(),
                    inputs: f.inputs.iter().map(WireReference::of).collect(),
                    parameters: f
                        .parameters
                        .iter()
                        .map(|(k, v)| (k.clone(), WireParameter::of(v)))
                        .collect(),
                    suppressed: f.suppressed,
                })
                .collect(),
            drawings: self
                .drawings
                .iter()
                .map(|(id, d)| (id.0, WireDrawing::of(d)))
                .collect(),
            names: self.names.iter().map(|(id, n)| (id.0, n.clone())).collect(),
            choices: self
                .choices
                .iter()
                .map(|(r, at)| WireChoice {
                    reference: WireReference::of(r),
                    at_mm: *at,
                })
                .collect(),
            imports: self
                .imports
                .iter()
                .map(|(id, i)| (id.0, i.clone()))
                .collect(),
        };
        serde_json::to_vec(&wire).unwrap_or_else(|_| Vec::new())
    }

    pub fn revision(&self) -> String {
        super::exchange::hex(blake3::hash(&self.to_json()).as_bytes())
    }
}

pub const MECHANICAL: &str = "mechanical";

pub fn path(root: &std::path::Path, name: &str) -> Result<std::path::PathBuf, Error> {
    let plain = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !plain {
        return Err(Error::File {
            path: format!("{MECHANICAL}/{name}.json"),
            reason: "a part's name is lower-case letters, digits and dashes".into(),
        });
    }
    Ok(root.join(MECHANICAL).join(format!("{name}.json")))
}

impl History {
    pub fn save(&self, root: &std::path::Path, name: &str) -> Result<std::path::PathBuf, Error> {
        let target = path(root, name)?;
        let file = |reason: std::io::Error| Error::File {
            path: target.display().to_string(),
            reason: reason.to_string(),
        };
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(file)?;
        }
        let partial = target.with_extension("json.partial");
        std::fs::write(&partial, self.to_json()).map_err(file)?;
        std::fs::rename(&partial, &target).map_err(file)?;
        Ok(target)
    }

    pub fn open(root: &std::path::Path, name: &str) -> Result<History, Error> {
        let target = path(root, name)?;
        let bytes = std::fs::read(&target).map_err(|reason| Error::File {
            path: target.display().to_string(),
            reason: reason.to_string(),
        })?;
        from_json(&bytes)
    }
}

pub fn from_json(bytes: &[u8]) -> Result<History, Error> {
    let wire: WireHistory = serde_json::from_slice(bytes).map_err(|e| Error::Decode {
        reason: e.to_string(),
    })?;
    if wire.schema != SCHEMA && wire.schema != EARLIER_SCHEMA {
        return Err(Error::Schema { found: wire.schema });
    }
    if wire.features.len() > MAX_FEATURES {
        return Err(Error::TooManyFeatures {
            limit: MAX_FEATURES,
        });
    }
    let mut history = History {
        name: wire.name.clone(),
        ..History::default()
    };
    for (name, p) in &wire.parameters {
        history.parameters.insert(name.clone(), p.parameter(None)?);
    }
    let mut seen = BTreeSet::new();
    for f in &wire.features {
        let id = FeatureId(f.id);
        if !seen.insert(id) {
            return Err(Error::DuplicateFeature { feature: id });
        }
        let kind = FeatureKind::from_word(&f.kind).ok_or_else(|| Error::UnknownKind {
            feature: id,
            kind: f.kind.clone(),
        })?;
        let mut inputs = Vec::with_capacity(f.inputs.len());
        for r in &f.inputs {
            inputs.push(r.reference(id)?);
        }
        let mut parameters = BTreeMap::new();
        for (name, p) in &f.parameters {
            parameters.insert(name.clone(), p.parameter(Some((id, name.as_str())))?);
        }
        history.features.push(Feature {
            id,
            kind,
            inputs,
            parameters,
            suppressed: f.suppressed,
        });
    }
    for r in &wire.removed {
        history.removed.insert(r.reference(FeatureId(r.feature))?);
    }
    for (id, d) in &wire.drawings {
        let id = FeatureId(*id);
        if history.feature(id).map(|f| f.kind) != Some(FeatureKind::Drawing) {
            return Err(Error::Decode {
                reason: format!("drawing {id} belongs to no drawing feature"),
            });
        }
        history.drawings.insert(id, d.drawing(id)?);
    }
    for (id, name) in &wire.names {
        let id = FeatureId(*id);
        if history.feature(id).is_none() {
            return Err(Error::Decode {
                reason: format!("the name {name:?} belongs to no feature ({id})"),
            });
        }
        if !valid_name(name) || history.named(name).is_some() {
            return Err(Error::Decode {
                reason: format!("{id} has a malformed or repeated name {name:?}"),
            });
        }
        history.names.insert(id, name.clone());
    }
    if let Some(p) = &wire.placement {
        history.placement = Some(Placement {
            datum: p.datum.reference(FeatureId(p.datum.feature))?,
            at_mm: p.at_mm,
        });
    }
    for c in &wire.choices {
        let reference = c.reference.reference(FeatureId(c.reference.feature))?;
        if reference.role != "face"
            || history.feature(reference.feature).is_none()
            || !c.at_mm.iter().all(|v| v.is_finite())
            || history.choices.insert(reference.clone(), c.at_mm).is_some()
        {
            return Err(Error::Decode {
                reason: format!("the choice for {reference} is malformed or repeated"),
            });
        }
    }
    for (id, imported) in &wire.imports {
        let id = FeatureId(*id);
        if history.feature(id).map(|f| f.kind) != Some(FeatureKind::Import) {
            return Err(Error::Decode {
                reason: format!("the imported solid {} belongs to no import ({id})", imported.file),
            });
        }
        imported.check().map_err(|reason| Error::Decode { reason })?;
        history.imports.insert(id, imported.clone());
    }
    Ok(history)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Schema {
        found: String,
    },
    Decode {
        reason: String,
    },
    DuplicateFeature {
        feature: FeatureId,
    },
    UnknownKind {
        feature: FeatureId,
        kind: String,
    },
    UnknownRole {
        feature: FeatureId,
        role: String,
    },
    Parameter {
        feature: FeatureId,
        name: String,
        reason: String,
    },
    NoUnit {
        text: String,
    },
    Unparsed {
        text: String,
    },
    Unit {
        text: String,
        expected: String,
    },
    Precision {
        text: String,
        value: f64,
        parsed: f64,
    },
    TooManyFeatures {
        limit: usize,
    },
    Unknown {
        what: String,
    },
    File {
        path: String,
        reason: String,
    },
    Refused {
        reason: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Schema { found } => write!(f, "expected schema {SCHEMA}, found {found}"),
            Self::Decode { reason } => write!(f, "unreadable feature history: {reason}"),
            Self::DuplicateFeature { feature } => write!(f, "{feature} occurs twice"),
            Self::UnknownKind { feature, kind } => write!(f, "{feature} has unknown kind {kind}"),
            Self::UnknownRole { feature, role } => {
                write!(f, "{feature} refers to unknown role {role}")
            }
            Self::Parameter {
                feature,
                name,
                reason,
            } => write!(f, "{feature} parameter {name}: {reason}"),
            Self::NoUnit { text } => write!(f, "value {text} has no unit"),
            Self::Unparsed { text } => write!(f, "value {text} is neither a number nor a dimension"),
            Self::Unit { text, expected } => {
                write!(f, "value {text} is not in {expected}: give it in {expected}")
            }
            Self::Precision {
                text,
                value,
                parsed,
            } => write!(f, "authored {text} ({parsed}) is not the value {value}"),
            Self::TooManyFeatures { limit } => write!(f, "a history holds at most {limit} features"),
            Self::Unknown { what } => write!(f, "unknown {what}"),
            Self::File { path, reason } => write!(f, "{path}: {reason}"),
            Self::Refused { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub feature: FeatureId,
    pub reason: String,
    pub dependents: Vec<FeatureId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RepairChoice {
    Retarget {
        feature: FeatureId,
        from: Reference,
        to: Reference,
    },
    Suppress { feature: FeatureId },
}

impl RepairChoice {
    pub fn feature(&self) -> FeatureId {
        match self {
            Self::Retarget { feature, .. } | Self::Suppress { feature } => *feature,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Repair {
    Choices(Vec<RepairChoice>),
    Impossible(String),
}

pub fn remove_reference(history: &mut History, reference: &Reference) -> Repair {
    if history.removed.contains(reference) {
        return Repair::Impossible(format!("{reference} was already removed"));
    }
    let built = match rebuild(history) {
        Ok(built) => built,
        Err(failures) => {
            return Repair::Impossible(format!(
                "repair the standing failures first: {}",
                describe(&failures)
            ));
        }
    };
    if !built.references.contains(reference) {
        return Repair::Impossible(format!("no live feature publishes {reference}"));
    }
    let dependents: Vec<FeatureId> = history
        .features
        .iter()
        .filter(|f| !f.suppressed && f.inputs.contains(reference))
        .map(|f| f.id)
        .collect();
    let mut choices = Vec::new();
    for id in &dependents {
        let mut mine: Vec<RepairChoice> = built
            .references
            .iter()
            .filter(|r| {
                *r != reference && r.role == reference.role && !history.removed.contains(r)
            })
            .map(|r| RepairChoice::Retarget {
                feature: *id,
                from: reference.clone(),
                to: r.clone(),
            })
            .collect();
        if history.dependents(*id).is_empty() {
            mine.push(RepairChoice::Suppress { feature: *id });
        }
        if mine.is_empty() {
            return Repair::Impossible(format!(
                "{id} depends on {reference}, has no other {} to use and is itself depended on",
                reference.role
            ));
        }
        choices.append(&mut mine);
    }
    history.removed.insert(reference.clone());
    Repair::Choices(choices)
}

pub fn apply(history: &mut History, choice: &RepairChoice) -> Result<(), Error> {
    match choice {
        RepairChoice::Suppress { feature } => {
            let f = history.feature_mut(*feature).ok_or_else(|| Error::Unknown {
                what: format!("{feature}"),
            })?;
            f.suppressed = true;
            Ok(())
        }
        RepairChoice::Retarget { feature, from, to } => {
            let target = to.clone();
            let f = history.feature_mut(*feature).ok_or_else(|| Error::Unknown {
                what: format!("{feature}"),
            })?;
            let slot = f
                .inputs
                .iter()
                .position(|r| r == from)
                .ok_or_else(|| Error::Unknown {
                    what: format!("input {from} of {feature}"),
                })?;
            f.inputs[slot] = target;
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bore {
    pub reference: Reference,
    pub centre_mm: [f64; 2],
    pub diameter_mm: f64,
    pub depth_mm: f64,
    pub span_mm: [f64; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solid {
    pub extent_mm: [[f64; 2]; 3],
    pub holes: Vec<Bore>,
    pub volume_mm3: f64,
    pub taper: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    pub order: Vec<FeatureId>,
    pub suppressed: Vec<FeatureId>,
    pub references: BTreeSet<Reference>,
    pub anchors: BTreeMap<Reference, [f64; 3]>,
    pub resolved: BTreeMap<String, Parameter>,
    pub driven: BTreeMap<String, BTreeSet<FeatureId>>,
    pub solid: Solid,
    pub offset_mm: [f64; 3],
    pub frames: BTreeMap<Reference, Frame>,
    pub axes: BTreeMap<Reference, Axis>,
    pub bodies: BTreeSet<FeatureId>,
    pub body_of: BTreeMap<FeatureId, FeatureId>,
    pub merged_into: BTreeMap<FeatureId, FeatureId>,
    pub drilled: BTreeMap<Reference, f64>,
    pub sheets: BTreeMap<FeatureId, Sheet>,
    pub sections: Vec<FeatureId>,
    pub program: Program,
    pub outlines: BTreeMap<Reference, Region>,
    pub stale_choices: Vec<Reference>,
}

impl Built {
    pub fn assembly_mm(&self, local: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| local[i] + self.offset_mm[i])
    }

    pub fn local_mm(&self, assembly: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| assembly[i] - self.offset_mm[i])
    }

    pub fn anchor_mm(&self, reference: &Reference) -> Option<[f64; 3]> {
        self.anchors.get(reference).copied()
    }

    pub fn bore(&self, reference: &Reference) -> Option<&Bore> {
        self.solid.holes.iter().find(|h| h.reference == *reference)
    }

    pub fn has_body(&self) -> bool {
        !self.bodies.is_empty()
    }

    pub fn current_body(&self, feature: FeatureId) -> Option<FeatureId> {
        let mut body = *self.body_of.get(&feature)?;
        for _ in 0..=self.merged_into.len() {
            match self.merged_into.get(&body) {
                Some(next) => body = *next,
                None => return Some(body),
            }
        }
        None
    }
}

pub fn body_key(id: FeatureId) -> String {
    id.0.to_string()
}

pub fn describe(failures: &[Failure]) -> String {
    failures
        .iter()
        .map(|f| {
            let dependents = f
                .dependents
                .iter()
                .map(|d| d.0.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            if dependents.is_empty() {
                format!("{} · {}", f.feature, f.reason)
            } else {
                format!("{} · {} · dependents {dependents}", f.feature, f.reason)
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

#[derive(Clone)]
struct Partial {
    plate: Option<FeatureId>,
    sketch_frame: Frame,
    drawings: BTreeMap<FeatureId, (Frame, Drawing, Analysis)>,
    bores: BTreeMap<Reference, Drilled>,
    sheets: BTreeMap<FeatureId, (Frame, Sheet, usize, FeatureId)>,
    edge_points: BTreeMap<Reference, [f64; 3]>,
    plate_step: usize,
    pocket_step: Option<usize>,
    corners: [Option<(FeatureKind, f64)>; 4],
    profile_z: f64,
    profile: Option<[f64; 2]>,
    extent: Option<[[f64; 2]; 3]>,
    volume: f64,
    holes: Vec<Bore>,
    openings: Vec<Opening>,
    shell: Option<f64>,
    taper: f64,
    finishes: Vec<(FeatureKind, f64)>,
}

pub fn rebuild(history: &History) -> Result<Built, Vec<Failure>> {
    build(history, true)
}

pub fn evaluate(history: &History) -> Result<Built, Vec<Failure>> {
    build(history, false)
}

fn unpublished(history: &History, built: &Built, input: &Reference) -> String {
    match history.feature(input.feature) {
        None => format!("its input {input} names a feature the part does not have"),
        Some(f) if f.suppressed => {
            format!("its input {input} comes from {}, which is suppressed", f.id)
        }
        Some(f) if !built.order.contains(&f.id) => format!(
            "its input {input} comes from {}, which comes after it in the order",
            f.id
        ),
        Some(_) => format!("its input {input} is not published by any live feature"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reuse {
    pub evaluated: usize,
    pub features: usize,
}

impl fmt::Display for Reuse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "evaluated {} of {} feature(s); {} reused from checkpoints",
            self.evaluated,
            self.features,
            self.features - self.evaluated.min(self.features)
        )
    }
}

pub struct Rebuilds {
    cache: Cache<Stage>,
    last: Reuse,
}

impl Default for Rebuilds {
    fn default() -> Rebuilds {
        Rebuilds::new()
    }
}

impl Rebuilds {
    pub const LIMIT_BYTES: usize = 64 << 20;
    const SOURCE: [u8; 32] = *b"lince ailuros.features/1 rebuild";

    pub fn new() -> Rebuilds {
        Rebuilds {
            cache: Cache::new(Rebuilds::LIMIT_BYTES, 1),
            last: Reuse::default(),
        }
    }

    pub fn evaluate(&mut self, history: &History) -> Result<Built, Vec<Failure>> {
        self.run(history, false)
    }

    pub fn rebuild(&mut self, history: &History) -> Result<Built, Vec<Failure>> {
        self.run(history, true)
    }

    pub fn last(&self) -> Reuse {
        self.last
    }

    pub fn held(&self) -> (usize, usize) {
        (self.cache.checkpoints(), self.cache.bytes())
    }

    fn run(&mut self, history: &History, require_body: bool) -> Result<Built, Vec<Failure>> {
        if history.features.len() > MAX_FEATURES {
            self.last = Reuse::default();
            return build(history, require_body);
        }
        let ops: Vec<Vec<u8>> = history
            .features
            .iter()
            .enumerate()
            .map(|(i, f)| feature_key(history, i, f))
            .collect();
        let base = Arc::new(Product {
            shape: Stage::start(),
            bytes: 4096,
        });
        let evaluated = self.cache.rebuild(
            Rebuilds::SOURCE,
            base,
            &ops,
            || false,
            |stage: &Stage, op: &[u8]| {
                let index = op
                    .get(..4)
                    .and_then(|b| <[u8; 4]>::try_from(b).ok())
                    .map(|b| u32::from_le_bytes(b) as usize)
                    .ok_or("a feature key without its index")?;
                let feature = history
                    .features
                    .get(index)
                    .ok_or("a feature key past the history")?;
                let mut next = stage.clone();
                next.advance(history, feature);
                let bytes = next.bytes();
                Ok::<_, &'static str>(Product { shape: next, bytes })
            },
        );
        match evaluated {
            Ok((product, evaluated)) => {
                self.last = Reuse {
                    evaluated,
                    features: ops.len(),
                };
                product.shape.clone().finish(history, require_body)
            }
            Err(_) => {
                self.last = Reuse {
                    evaluated: history.features.len(),
                    features: history.features.len(),
                };
                build(history, require_body)
            }
        }
    }
}

fn feature_key(history: &History, index: usize, feature: &Feature) -> Vec<u8> {
    let mut text = format!("{feature:?}");
    for input in &feature.inputs {
        text.push_str(&format!(
            "\u{1f}{:?}\u{1f}{}",
            history.feature(input.feature),
            history.removed.contains(input)
        ));
    }
    for p in feature.parameters.values() {
        if let Some(d) = p.drives() {
            text.push_str(&format!("\u{1f}{d}={:?}", history.parameters.get(d)));
        }
    }
    if feature.kind == FeatureKind::Drawing {
        text.push_str(&format!(
            "\u{1f}{:?}\u{1f}{:?}",
            history.drawings.get(&feature.id),
            history.parameters
        ));
    }
    if feature.kind == FeatureKind::Import {
        text.push_str(&format!("\u{1f}{:?}", history.imports.get(&feature.id)));
    }
    let mut bytes = u32::try_from(index).unwrap_or(u32::MAX).to_le_bytes().to_vec();
    bytes.extend(text.into_bytes());
    bytes
}

fn build(history: &History, require_body: bool) -> Result<Built, Vec<Failure>> {
    if history.features.len() > MAX_FEATURES {
        return Err(vec![Failure {
            feature: FeatureId(0),
            reason: format!("a history holds at most {MAX_FEATURES} features"),
            dependents: Vec::new(),
        }]);
    }
    let mut stage = Stage::start();
    for feature in &history.features {
        stage.advance(history, feature);
    }
    stage.finish(history, require_body)
}

#[derive(Clone)]
struct Stage {
    state: Partial,
    built: Built,
    failures: Vec<(FeatureId, String)>,
    failed: BTreeSet<FeatureId>,
    seen: BTreeSet<FeatureId>,
}

impl Stage {
    fn start() -> Stage {
        let state = Partial {
            plate: None,
            sketch_frame: Frame::BASE,
            drawings: BTreeMap::new(),
            bores: BTreeMap::new(),
            sheets: BTreeMap::new(),
            edge_points: BTreeMap::new(),
            plate_step: 0,
            pocket_step: None,
            corners: [None; 4],
            profile_z: 0.,
            profile: None,
            extent: None,
            volume: 0.,
            holes: Vec::new(),
            openings: Vec::new(),
            shell: None,
            taper: 1.,
            finishes: Vec::new(),
        };
        Stage {
            state,
            built: Built::default(),
            failures: Vec::new(),
            failed: BTreeSet::new(),
            seen: BTreeSet::new(),
        }
    }

    fn advance(&mut self, history: &History, feature: &Feature) {
        if !self.seen.insert(feature.id) {
            self.failures
                .push((feature.id, "occurs twice in the ordered list".into()));
            self.failed.insert(feature.id);
            return;
        }
        if feature.suppressed {
            self.built.suppressed.push(feature.id);
            return;
        }
        if feature.inputs.iter().any(|r| self.failed.contains(&r.feature)) {
            self.failed.insert(feature.id);
            return;
        }
        match step(history, &mut self.state, feature, &mut self.built) {
            Ok(()) => self.built.order.push(feature.id),
            Err(reason) => {
                self.failed.insert(feature.id);
                self.failures.push((feature.id, reason));
            }
        }
    }

    fn bytes(&self) -> usize {
        let b = &self.built;
        4096 + 256
            * (b.anchors.len()
                + b.references.len()
                + b.frames.len()
                + b.outlines.len()
                + b.resolved.len()
                + self.state.edge_points.len())
            + 4096 * (b.program.steps.len() + self.state.drawings.len() + self.state.sheets.len())
    }

    fn finish(self, history: &History, require_body: bool) -> Result<Built, Vec<Failure>> {
        let Stage {
            state,
            mut built,
            failures,
            ..
        } = self;
        let failures: Vec<Failure> = failures
            .into_iter()
            .map(|(feature, reason)| Failure {
                feature,
                reason,
                dependents: history.dependents(feature),
            })
            .collect();
        finished(history, state, &mut built, failures, require_body)?;
        Ok(built)
    }
}

fn finished(
    history: &History,
    state: Partial,
    built: &mut Built,
    failures: Vec<Failure>,
    require_body: bool,
) -> Result<(), Vec<Failure>> {
    if !failures.is_empty() {
        return Err(failures);
    }
    if let Err(reason) = built.program.check() {
        return Err(vec![Failure {
            feature: *built.order.last().unwrap_or(&FeatureId(0)),
            reason: format!("the part's solid program is malformed: {reason}"),
            dependents: Vec::new(),
        }]);
    }
    for reference in &history.removed {
        built.references.remove(reference);
        built.anchors.remove(reference);
    }
    watch_faces(history, built);
    let has_body = !built.bodies.is_empty();
    let plate_alone = state.plate.is_some() && built.bodies.len() == 1;
    match state.extent.filter(|_| plate_alone) {
        Some(extent) => {
            let grow = state.taper.max(1.);
            let mut volume = state.volume;
            if !state.openings.is_empty() {
                let height = extent[2][1] - extent[2][0];
                volume -= opening_area(&state, extent, 0.) * height;
                if let Some(t) = state.shell {
                    volume += opening_area(&state, extent, t) * (height - t);
                }
            }
            let mut holes = Vec::new();
            for hole in &state.holes {
                let (removed, bore) = finish_bore(&state, extent, hole, built);
                volume -= removed;
                holes.extend(bore);
            }
            built.solid = Solid {
                extent_mm: [
                    [extent[0][0] * grow, extent[0][1] * grow],
                    [extent[1][0] * grow, extent[1][1] * grow],
                    extent[2],
                ],
                holes,
                volume_mm3: volume,
                taper: (state.taper != 1.).then_some(state.taper),
            };
        }
        None if require_body && !has_body => {
            return Err(vec![Failure {
                feature: FeatureId(0),
                reason: "the history builds no body: sketch a profile and extrude it".into(),
                dependents: Vec::new(),
            }]);
        }
        None => built.solid = Solid::default(),
    }
    if let Some(placement) = &history.placement {
        let anchor = match built.anchor_mm(&placement.datum) {
            Some(anchor) => anchor,
            None => {
                return Err(vec![Failure {
                    feature: placement.datum.feature,
                    reason: format!("the assembly datum {} is not published", placement.datum),
                    dependents: Vec::new(),
                }]);
            }
        };
        built.offset_mm = std::array::from_fn(|i| placement.at_mm[i] - anchor[i]);
    }
    if plate_alone && (!built.solid.volume_mm3.is_finite() || built.solid.volume_mm3 <= 0.) {
        return Err(vec![Failure {
            feature: *built.order.last().unwrap_or(&FeatureId(0)),
            reason: format!(
                "the features remove the whole body: {} mm³ left",
                built.solid.volume_mm3
            ),
            dependents: Vec::new(),
        }]);
    }
    Ok(())
}

fn watch_faces(history: &History, built: &mut Built) {
    let mut named: BTreeSet<Reference> = history
        .features
        .iter()
        .filter(|f| built.order.contains(&f.id))
        .flat_map(|f| f.inputs.iter().cloned())
        .collect();
    if let Some(p) = &history.placement {
        named.insert(p.datum.clone());
    }
    named.extend(history.choices.keys().cloned());
    let mut watched = BTreeSet::new();
    for reference in named {
        if reference.role != "face" || history.removed.contains(&reference) {
            continue;
        }
        let (Some(frame), Some(region)) = (
            built.frames.get(&reference).copied(),
            built.outlines.get(&reference).cloned(),
        ) else {
            continue;
        };
        let Some(body) = built
            .current_body(reference.feature)
            .filter(|b| built.bodies.contains(b))
        else {
            continue;
        };
        let chosen = match history.choices.get(&reference) {
            Some(at) if on_face(&frame, &region, *at) => {
                built.anchors.insert(reference.clone(), *at);
                Some(*at)
            }
            _ => None,
        };
        watched.insert(reference.clone());
        built.program.faces.push(FaceWatch {
            reference: reference.to_string(),
            body: body_key(body),
            frame,
            region,
            chosen,
        });
    }
    for (reference, at) in &history.choices {
        let applied = built
            .program
            .faces
            .iter()
            .any(|w| w.reference == reference.to_string() && w.chosen == Some(*at));
        if !applied || !watched.contains(reference) {
            built.stale_choices.push(reference.clone());
        }
    }
}

pub fn on_face(frame: &Frame, region: &Region, at: [f64; 3]) -> bool {
    let d = [0, 1, 2].map(|k| at[k] - frame.origin[k]);
    let dot = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
    dot(frame.normal).abs() <= solid::TOLERANCE_MM && region.contains([dot(frame.x), dot(frame.y)])
}

const VERTICAL: [&str; 4] = ["left-front", "right-front", "right-back", "left-back"];

#[derive(Clone)]
struct Drilled {
    frame: Frame,
    centre: [f64; 2],
    diameter: f64,
    depth: Option<f64>,
}

fn step(
    history: &History,
    state: &mut Partial,
    feature: &Feature,
    built: &mut Built,
) -> Result<(), String> {
    for input in &feature.inputs {
        if history.removed.contains(input) {
            return Err(format!(
                "its input {input} was removed and needs a repair choice"
            ));
        }
        if !built.references.contains(input) {
            return Err(unpublished(history, built, input));
        }
    }
    if matches!(
        feature.kind,
        FeatureKind::Hole
            | FeatureKind::Cut
            | FeatureKind::Fillet
            | FeatureKind::Chamfer
            | FeatureKind::Shell
            | FeatureKind::Pattern
            | FeatureKind::Mirror
    ) {
        let target = feature
            .inputs
            .first()
            .ok_or_else(|| format!("a {} needs an input", feature.kind.word()))?;
        if state.plate.is_none() || built.current_body(target.feature) != state.plate {
            return general(history, state, feature, built);
        }
    }
    match feature.kind {
        FeatureKind::Plane => {
            let z = optional(history, feature, built, "offset_mm", "mm", 0.)?;
            emit(built, feature, "plane", "base", [0., 0., z]);
            built
                .frames
                .insert(Reference::new(feature.id, "plane", "base"), Frame::at_height(z));
            Ok(())
        }
        FeatureKind::DatumPlane | FeatureKind::DatumAxis => {
            let at = [
                optional(history, feature, built, "x_mm", "mm", 0.)?,
                optional(history, feature, built, "y_mm", "mm", 0.)?,
                optional(history, feature, built, "z_mm", "mm", 0.)?,
            ];
            let tilt = optional(history, feature, built, "tilt_deg", "deg", 0.)?;
            let turn = optional(history, feature, built, "turn_deg", "deg", 0.)?;
            let frame = Frame::rotated(at, tilt, turn);
            frame.check()?;
            if feature.kind == FeatureKind::DatumPlane {
                emit(built, feature, "plane", "base", at);
                built
                    .frames
                    .insert(Reference::new(feature.id, "plane", "base"), frame);
            } else {
                emit(built, feature, "axis", "base", at);
                built.axes.insert(
                    Reference::new(feature.id, "axis", "base"),
                    Axis {
                        origin: at,
                        direction: frame.normal,
                    },
                );
            }
            Ok(())
        }
        FeatureKind::Sketch => {
            let plane = one(feature, "plane")?;
            let frame = plane_frame(built, plane)?;
            if !frame.horizontal() || frame.origin[0].abs() > 1e-12 || frame.origin[1].abs() > 1e-12
            {
                return Err(format!(
                    "the rectangular sketch lies on a plane parallel to the base through the \
                     part's axis, which {plane} is not: start a drawing on it instead"
                ));
            }
            let z = frame.origin[2];
            let width = required(history, feature, built, "width_mm", "mm")?;
            let depth = required(history, feature, built, "depth_mm", "mm")?;
            if width <= 0. || depth <= 0. {
                return Err("width and depth must be positive".into());
            }
            state.profile_z = z;
            state.profile = Some([width, depth]);
            state.sketch_frame = frame;
            let (hx, hy) = (width / 2., depth / 2.);
            emit(built, feature, "face", "profile", [0., 0., z]);
            emit(built, feature, "edge", "left", [-hx, 0., z]);
            emit(built, feature, "edge", "right", [hx, 0., z]);
            emit(built, feature, "edge", "front", [0., -hy, z]);
            emit(built, feature, "edge", "back", [0., hy, z]);
            Ok(())
        }
        FeatureKind::Extrude => {
            let profile = one(feature, "face")?;
            if profile.tag != "profile" {
                return Err(format!("an extrusion needs a sketch profile, not {profile}"));
            }
            if history.feature(profile.feature).map(|f| f.kind) == Some(FeatureKind::Drawing) {
                return extrude_drawing(history, state, feature, built, profile);
            }
            let [width, depth] = state
                .profile
                .ok_or("its profile was not evaluated")?;
            if state.extent.is_some() {
                return Err(
                    "the rectangular sketch is extruded once: draw another profile for another \
                     body"
                        .into(),
                );
            }
            let height = required(history, feature, built, "height_mm", "mm")?;
            if height <= 0. {
                return Err("the extrusion height must be positive".into());
            }
            let top_scale = optional(history, feature, built, "top_scale", "1", 1.)?;
            if !(0.1..=10.).contains(&top_scale) {
                return Err(format!(
                    "top_scale {top_scale} is outside 0.1 to 10: the top section would vanish or \
                     overhang the base tenfold"
                ));
            }
            let z0 = state.profile_z;
            let (hx, hy) = (width / 2., depth / 2.);
            let extent = [[-hx, hx], [-hy, hy], [z0, z0 + height]];
            state.extent = Some(extent);
            state.taper = top_scale;
            let added = width * depth * sweep(state, z0, z0 + height);
            state.volume += added;
            let mid = z0 + height / 2.;
            emit(built, feature, "face", "bottom", [0., 0., z0]);
            emit(built, feature, "face", "top", [0., 0., z0 + height]);
            emit(built, feature, "face", "left", [-hx, 0., z0]);
            emit(built, feature, "face", "right", [hx, 0., z0]);
            emit(built, feature, "face", "front", [0., -hy, z0]);
            emit(built, feature, "face", "back", [0., hy, z0]);
            emit(built, feature, "edge", "left-front", [-hx, -hy, z0]);
            emit(built, feature, "edge", "left-back", [-hx, hy, z0]);
            emit(built, feature, "edge", "right-front", [hx, -hy, z0]);
            emit(built, feature, "edge", "right-back", [hx, hy, z0]);
            emit(built, feature, "body", "solid", [0., 0., mid]);
            let half_way = (1. + top_scale) / 2.;
            for (tag, corner) in VERTICAL.iter().zip([[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]) {
                state.edge_points.insert(
                    Reference::new(feature.id, "edge", tag),
                    [corner[0] * half_way, corner[1] * half_way, mid],
                );
            }
            built.frames.insert(
                Reference::new(feature.id, "face", "top"),
                Frame::at_height(z0 + height),
            );
            built.outlines.insert(
                Reference::new(feature.id, "face", "top"),
                Region::rectangle(width * top_scale, depth * top_scale),
            );
            built.outlines.insert(
                Reference::new(feature.id, "face", "bottom"),
                Region::rectangle(width, depth),
            );
            built.frames.insert(
                Reference::new(feature.id, "face", "bottom"),
                Frame {
                    normal: [0., 0., -1.],
                    ..Frame::at_height(z0)
                },
            );
            state.plate = Some(feature.id);
            built.bodies.insert(feature.id);
            built.body_of.insert(feature.id, feature.id);
            state.plate_step = built.program.steps.len();
            built.program.steps.push(Step::Extrude {
                body: body_key(feature.id),
                frame: state.sketch_frame,
                region: Region::rectangle(width, depth),
                height_mm: height,
                top_scale,
            });
            Ok(())
        }
        FeatureKind::Hole => {
            let face = one(feature, "face")?;
            if !["top", "bottom"].contains(&face.tag.as_str()) {
                return Err(format!("a hole starts on a top or bottom face, not {face}"));
            }
            let diameter = required(history, feature, built, "diameter_mm", "mm")?;
            let x = required(history, feature, built, "x_mm", "mm")?;
            let y = required(history, feature, built, "y_mm", "mm")?;
            let extent = state.extent.ok_or("there is no body to drill")?;
            let through = extent[2][1] - extent[2][0];
            let depth = optional(history, feature, built, "depth_mm", "mm", through)?;
            if state.taper != 1. && x.hypot(y) > 1e-9 {
                return Err(format!(
                    "a tapered body takes a hole only on its axis, not at ({x}, {y}) mm"
                ));
            }
            let reference = Reference::new(feature.id, "face", "bore");
            let from_top = face.tag == "top";
            drill(state, &reference, [x, y], diameter, depth, from_top)?;
            let mid = (extent[2][0] + extent[2][1]) / 2.;
            emit(built, feature, "face", "bore", [x, y, mid]);
            emit(
                built,
                feature,
                "edge",
                "bore-mouth",
                [x + diameter / 2. * state.taper, y, extent[2][1]],
            );
            let depth = feature.parameters.contains_key("depth_mm").then_some(depth);
            let cap = plane_frame(built, face)?;
            lower_plate_hole(state, built, feature.id, &reference, cap, [x, y], diameter, depth);
            Ok(())
        }
        FeatureKind::Cut => {
            let face = one(feature, "face")?;
            if !["top", "bottom"].contains(&face.tag.as_str()) {
                return Err(format!("a cut starts on a top or bottom face, not {face}"));
            }
            let width = required(history, feature, built, "width_mm", "mm")?;
            let depth = required(history, feature, built, "depth_mm", "mm")?;
            let x = required(history, feature, built, "x_mm", "mm")?;
            let y = required(history, feature, built, "y_mm", "mm")?;
            let extent = state.extent.ok_or("there is no body to cut")?;
            if state.taper != 1. {
                return Err("a tapered body takes no rectangular opening".into());
            }
            if width <= 0. || depth <= 0. {
                return Err("the opening must have a positive width and depth".into());
            }
            if x - width / 2. <= extent[0][0]
                || x + width / 2. >= extent[0][1]
                || y - depth / 2. <= extent[1][0]
                || y + depth / 2. >= extent[1][1]
            {
                return Err("the opening leaves the body".into());
            }
            let opening = Opening {
                x: [x - width / 2., x + width / 2.],
                y: [y - depth / 2., y + depth / 2.],
            };
            for hole in &state.holes {
                if opening.meets(hole.centre_mm, hole.diameter_mm / 2.) {
                    return Err(format!("the opening meets the hole {}", hole.reference));
                }
            }
            state.openings.push(opening);
            let height = extent[2][1] - extent[2][0];
            emit(
                built,
                feature,
                "face",
                "cut",
                [x, y, (extent[2][0] + extent[2][1]) / 2.],
            );
            let plate = state.plate.ok_or("there is no plate to cut")?;
            subtract_tool(
                built,
                plate,
                format!("{}.tool", feature.id.0),
                Frame::at_height(extent[2][0]),
                Region::rectangle_at([x, y], width, depth),
                height,
                1.,
            );
            built.body_of.insert(feature.id, plate);
            Ok(())
        }
        FeatureKind::Fillet | FeatureKind::Chamfer => {
            let edge = one(feature, "edge")?;
            let Some(corner) = VERTICAL.iter().position(|t| *t == edge.tag) else {
                return Err(format!("only a vertical edge takes a finish, not {edge}"));
            };
            if let Some((kind, _)) = state.corners[corner] {
                return Err(format!(
                    "the edge {edge} already carries a {}: edit its size instead",
                    kind.word()
                ));
            }
            let extent = state.extent.ok_or("there is no body to finish")?;
            let side = (extent[0][1] - extent[0][0]).min(extent[1][1] - extent[1][0]);
            let (name, unit) = match feature.kind {
                FeatureKind::Fillet => ("radius_mm", "mm"),
                _ => ("distance_mm", "mm"),
            };
            let size = required(history, feature, built, name, unit)?;
            if size <= 0. || 2. * size > side {
                return Err(format!(
                    "{name} {size} does not fit a {side} mm section"
                ));
            }
            let tag = match feature.kind {
                FeatureKind::Fillet => "fillet",
                _ => "chamfer",
            };
            let outer = corner_area(feature.kind, size, 0.) * sweep(state, extent[2][0], extent[2][1]);
            let inner = match state.shell {
                Some(thickness) => {
                    corner_area(feature.kind, size, thickness)
                        * sweep(state, extent[2][0] + thickness, extent[2][1])
                }
                None => 0.,
            };
            state.volume += inner - outer;
            state.finishes.push((feature.kind, size));
            state.corners[corner] = Some((feature.kind, size));
            let anchor = built
                .anchor_mm(edge)
                .ok_or_else(|| format!("the edge {edge} has no position"))?;
            emit(built, feature, "face", tag, anchor);
            reshape_plate(state, built);
            if let Some(plate) = state.plate {
                built.body_of.insert(feature.id, plate);
            }
            Ok(())
        }
        FeatureKind::Shell => {
            let face = one(feature, "face")?;
            if face.tag != "top" {
                return Err(format!("the shell opens the top face, not {face}"));
            }
            if state.shell.is_some() {
                return Err("the body is already shelled".into());
            }
            let extent = state.extent.ok_or("there is no body to shell")?;
            let thickness = required(history, feature, built, "thickness_mm", "mm")?;
            let (sx, sy) = (extent[0][1] - extent[0][0], extent[1][1] - extent[1][0]);
            let height = extent[2][1] - extent[2][0];
            if thickness <= 0. || 2. * thickness >= sx.min(sy) || thickness >= height {
                return Err(format!(
                    "a {thickness} mm wall leaves no cavity in a {sx} × {sy} × {height} mm body"
                ));
            }
            for hole in &state.holes {
                if pocket_overlap(extent, thickness, hole.centre_mm, hole.diameter_mm / 2.)
                    .is_none()
                {
                    return Err(format!(
                        "the pocket's wall crosses the hole {}",
                        hole.reference
                    ));
                }
            }
            let (ix, iy) = (sx - 2. * thickness, sy - 2. * thickness);
            let corners: f64 = state
                .finishes
                .iter()
                .map(|&(kind, size)| corner_area(kind, size, thickness))
                .sum();
            state.shell = Some(thickness);
            let pocket = (ix * iy - corners) * sweep(state, extent[2][0] + thickness, extent[2][1]);
            state.volume -= pocket;
            let mid = (extent[2][0] + extent[2][1]) / 2.;
            emit(built, feature, "face", "wall", [ix / 2., 0., mid]);
            emit(
                built,
                feature,
                "face",
                "floor",
                [0., 0., extent[2][0] + thickness],
            );
            let plate = state.plate.ok_or("there is no plate to shell")?;
            let floor = extent[2][0] + thickness;
            state.pocket_step = Some(built.program.steps.len());
            subtract_tool(
                built,
                plate,
                format!("{}.pocket", feature.id.0),
                Frame::at_height(floor),
                Region::rectangle(ix, iy),
                extent[2][1] - floor,
                1.,
            );
            reshape_plate(state, built);
            built.body_of.insert(feature.id, plate);
            Ok(())
        }
        FeatureKind::Drawing => {
            let plane = one(feature, "plane")?;
            let frame = plane_frame(built, plane)?;
            let drawing = history
                .drawings
                .get(&feature.id)
                .cloned()
                .unwrap_or_default();
            let value =
                |p: &Parameter, unit: &str| super::edit::drawing_value(history, p, unit);
            let analysis = super::sketch::analyse(&drawing, &value)?;
            if let Some(conflict) = &analysis.conflict {
                return Err(format!("its {conflict}"));
            }
            for c in drawing.constraints.iter().filter(|c| !c.suppressed) {
                let named: Vec<&Parameter> = match &c.rule {
                    super::sketch::Rule::Fix { x, y, .. } => vec![x, y],
                    super::sketch::Rule::Distance { value, .. }
                    | super::sketch::Rule::Radius { value, .. }
                    | super::sketch::Rule::Angle { value, .. } => vec![value],
                    _ => Vec::new(),
                };
                for name in named.iter().filter_map(|p| p.drives()) {
                    built
                        .driven
                        .entry(name.to_owned())
                        .or_default()
                        .insert(feature.id);
                }
            }
            for i in 0..drawing.curves.len() {
                let at = frame.point(drawing.anchor(i, &analysis));
                emit(built, feature, "edge", &format!("e{}", i + 1), at);
            }
            if !drawing.curves.is_empty() {
                let centre = solid::region_of(&drawing, &analysis, None)
                    .map_or([0., 0.], |r| r.centroid());
                emit(built, feature, "face", "profile", frame.point(centre));
            }
            state
                .drawings
                .insert(feature.id, (frame, drawing, analysis));
            Ok(())
        }
        FeatureKind::Pattern | FeatureKind::Mirror => {
            let face = one(feature, "face")?;
            let at = state
                .holes
                .iter()
                .position(|h| h.reference == *face)
                .ok_or_else(|| format!("{face} is not a hole this history drilled"))?;
            let source = state.holes[at].clone();
            let extent = state.extent.ok_or("there is no body to pattern")?;
            if state.taper != 1. {
                return Err("a tapered body takes no pattern or mirror of holes".into());
            }
            let drilled = state
                .bores
                .get(face)
                .cloned()
                .ok_or_else(|| format!("{face} was not lowered"))?;
            let from_top = drilled.frame.normal[2] > 0.;
            let mid = (extent[2][0] + extent[2][1]) / 2.;
            if feature.kind == FeatureKind::Mirror {
                let plane = optional(history, feature, built, "plane_x_mm", "mm", 0.)?;
                let x = 2. * plane - source.centre_mm[0];
                if (x - source.centre_mm[0]).abs() < f64::EPSILON {
                    return Err("the mirror plane passes through the hole".into());
                }
                let reference = Reference::new(feature.id, "face", "bore-mirror");
                drill(
                    state,
                    &reference,
                    [x, source.centre_mm[1]],
                    source.diameter_mm,
                    source.depth_mm,
                    from_top,
                )?;
                emit(built, feature, "face", "bore-mirror", [x, source.centre_mm[1], mid]);
                lower_plate_hole(
                    state,
                    built,
                    feature.id,
                    &reference,
                    drilled.frame,
                    [x, source.centre_mm[1]],
                    source.diameter_mm,
                    drilled.depth,
                );
                return Ok(());
            }
            let count = required(history, feature, built, "count", "1")?;
            let spacing = required(history, feature, built, "spacing_mm", "mm")?;
            let direction = optional(history, feature, built, "direction_deg", "deg", 0.)?;
            if !(2. ..=f64::from(MAX_COPIES)).contains(&count) || count.fract() != 0. {
                return Err(format!("a pattern places 2 to {MAX_COPIES} copies, not {count}"));
            }
            if spacing <= 0. {
                return Err("the pattern spacing must be positive".into());
            }
            let (sin, cos) = direction.to_radians().sin_cos();
            for k in 1..count as u32 {
                let step = f64::from(k) * spacing;
                let centre = [
                    source.centre_mm[0] + step * cos,
                    source.centre_mm[1] + step * sin,
                ];
                let tag = format!("bore-{k}");
                let reference = Reference::new(feature.id, "face", &tag);
                drill(
                    state,
                    &reference,
                    centre,
                    source.diameter_mm,
                    source.depth_mm,
                    from_top,
                )?;
                emit(built, feature, "face", &tag, [centre[0], centre[1], mid]);
                lower_plate_hole(
                    state,
                    built,
                    feature.id,
                    &reference,
                    drilled.frame,
                    centre,
                    source.diameter_mm,
                    drilled.depth,
                );
            }
            Ok(())
        }
        FeatureKind::Revolve => revolve(history, state, feature, built),
        FeatureKind::Import => import_body(history, feature, built),
        FeatureKind::Union => combine(state, feature, built, BooleanOp::Union),
        FeatureKind::Subtract => combine(state, feature, built, BooleanOp::Subtract),
        FeatureKind::Intersect => combine(state, feature, built, BooleanOp::Intersect),
        FeatureKind::Section => {
            let plane = one(feature, "plane")?;
            let frame = plane_frame(built, plane)?;
            let offset = optional(history, feature, built, "offset_mm", "mm", 0.)?;
            let cut = frame.offset(offset);
            emit(built, feature, "face", "section", cut.origin);
            built
                .frames
                .insert(Reference::new(feature.id, "face", "section"), cut);
            built.program.sections.push(solid::SectionPlane {
                section: body_key(feature.id),
                origin: cut.origin,
                normal: cut.normal,
            });
            built.sections.push(feature.id);
            Ok(())
        }
        FeatureKind::Sheet => {
            let plane = one(feature, "plane")?;
            let frame = plane_frame(built, plane)?;
            let thickness = required(history, feature, built, "thickness_mm", "mm")?;
            let width = required(history, feature, built, "width_mm", "mm")?;
            let length = required(history, feature, built, "length_mm", "mm")?;
            let k = required(history, feature, built, "k_factor", "1")?;
            let sheet = Sheet {
                stock: Stock {
                    thickness,
                    width,
                    k,
                },
                flanges: vec![length],
                bends: Vec::new(),
            };
            let region = sheet.folded()?;
            let index = built.program.steps.len();
            built.program.steps.push(Step::Extrude {
                body: body_key(feature.id),
                frame,
                region: region.clone(),
                height_mm: width,
                top_scale: 1.,
            });
            built.bodies.insert(feature.id);
            built.body_of.insert(feature.id, feature.id);
            let lift = |p: [f64; 2]| along(frame.point(p), frame.normal, width / 2.);
            emit(built, feature, "body", "solid", lift(region.centroid()));
            emit(
                built,
                feature,
                "face",
                "flange-1",
                lift(region.outer.segments[0].midpoint()),
            );
            emit(built, feature, "edge", "end", lift(end_of(&sheet, &region)));
            state
                .sheets
                .insert(feature.id, (frame, sheet.clone(), index, feature.id));
            built.sheets.insert(feature.id, sheet);
            Ok(())
        }
        FeatureKind::Flange => {
            let end = one(feature, "edge")?;
            if end.tag != "end" {
                return Err(format!("a flange continues a sheet's free end, not {end}"));
            }
            let sheet_id = built
                .body_of
                .get(&end.feature)
                .copied()
                .filter(|s| state.sheets.contains_key(s))
                .ok_or_else(|| format!("{end} is not the free end of a sheet"))?;
            let (frame, mut sheet, index, last) = state.sheets[&sheet_id].clone();
            if last != end.feature {
                return Err(format!(
                    "the sheet's free end is {}/edge:end, not {end}",
                    last.0
                ));
            }
            if let Some(by) = built.merged_into.get(&sheet_id) {
                return Err(format!(
                    "the sheet was already combined by {by}: add its flanges before combining it"
                ));
            }
            let length = required(history, feature, built, "length_mm", "mm")?;
            let radius = required(history, feature, built, "radius_mm", "mm")?;
            let angle = required(history, feature, built, "angle_deg", "deg")?;
            sheet.bends.push(Bend {
                inside_radius: radius,
                angle_deg: angle,
            });
            sheet.flanges.push(length);
            let region = sheet.folded()?;
            let width = sheet.stock.width;
            built.program.steps[index] = Step::Extrude {
                body: body_key(sheet_id),
                frame,
                region: region.clone(),
                height_mm: width,
                top_scale: 1.,
            };
            let lift = |p: [f64; 2]| along(frame.point(p), frame.normal, width / 2.);
            let bends = sheet.bends.len();
            let segments = &region.outer.segments;
            emit(built, feature, "face", "bend", lift(segments[2 * bends - 1].midpoint()));
            emit(built, feature, "face", "flange", lift(segments[2 * bends].midpoint()));
            emit(built, feature, "edge", "end", lift(end_of(&sheet, &region)));
            built.body_of.insert(feature.id, sheet_id);
            state
                .sheets
                .insert(sheet_id, (frame, sheet.clone(), index, feature.id));
            built.sheets.insert(sheet_id, sheet);
            Ok(())
        }
    }
}

fn import_body(history: &History, feature: &Feature, built: &mut Built) -> Result<(), String> {
    if !feature.inputs.is_empty() || !feature.parameters.is_empty() {
        return Err("an import takes no inputs and no parameters: its solid is the file's".into());
    }
    let imported = history.imports.get(&feature.id).ok_or_else(|| {
        format!(
            "{} holds no imported solid: import the file again",
            feature.id
        )
    })?;
    imported.check()?;
    emit(built, feature, "body", "solid", imported.centroid_mm);
    for f in &imported.faces {
        emit(built, feature, "face", &f.tag, f.point_mm);
        let reference = Reference::new(feature.id, "face", &f.tag);
        built.frames.insert(reference.clone(), f.frame);
        if let Some(outline) = &f.outline {
            built.outlines.insert(reference, outline.clone());
        }
    }
    for c in &imported.cylinders {
        emit(built, feature, "face", &c.tag, c.point_mm);
        emit(built, feature, "axis", &c.tag, c.origin_mm);
        built.axes.insert(
            Reference::new(feature.id, "axis", &c.tag),
            Axis {
                origin: c.origin_mm,
                direction: c.direction,
            },
        );
    }
    for e in &imported.edges {
        emit(built, feature, "edge", &e.tag, e.point_mm);
    }
    built.bodies.insert(feature.id);
    built.body_of.insert(feature.id, feature.id);
    built.program.steps.push(Step::Import {
        body: body_key(feature.id),
        file: imported.file.clone(),
        sha256: imported.sha256.clone(),
        step: None,
    });
    Ok(())
}

fn plane_frame(built: &Built, reference: &Reference) -> Result<Frame, String> {
    built
        .frames
        .get(reference)
        .copied()
        .ok_or_else(|| format!("{reference} is not a flat face or plane with a position"))
}

fn along(p: [f64; 3], direction: [f64; 3], distance: f64) -> [f64; 3] {
    std::array::from_fn(|i| p[i] + distance * direction[i])
}

fn rotate(p: [f64; 3], origin: [f64; 3], axis: [f64; 3], angle_rad: f64) -> [f64; 3] {
    let v = solid::sub3(p, origin);
    let turned = turn(v, axis, angle_rad);
    std::array::from_fn(|i| origin[i] + turned[i])
}

fn turn(v: [f64; 3], axis: [f64; 3], angle_rad: f64) -> [f64; 3] {
    let (sin, cos) = angle_rad.sin_cos();
    let kxv = solid::cross3(axis, v);
    let kv = solid::dot3(axis, v);
    std::array::from_fn(|i| v[i] * cos + kxv[i] * sin + axis[i] * kv * (1. - cos))
}

fn end_of(sheet: &Sheet, region: &Region) -> [f64; 2] {
    let cap = sheet.flanges.len() + sheet.bends.len();
    region
        .outer
        .segments
        .get(cap)
        .map_or([0., 0.], Segment::midpoint)
}

fn subtract_tool(
    built: &mut Built,
    body: FeatureId,
    tool: String,
    frame: Frame,
    region: Region,
    height: f64,
    top_scale: f64,
) {
    built.program.steps.push(Step::Extrude {
        body: tool.clone(),
        frame,
        region,
        height_mm: height,
        top_scale,
    });
    built.program.steps.push(Step::Boolean {
        body: body_key(body),
        operation: BooleanOp::Subtract,
        target: body_key(body),
        tool,
    });
}

#[allow(clippy::too_many_arguments)]
fn lower_plate_hole(
    state: &mut Partial,
    built: &mut Built,
    feature: FeatureId,
    reference: &Reference,
    cap: Frame,
    centre: [f64; 2],
    diameter: f64,
    depth: Option<f64>,
) {
    let Some(plate) = state.plate else {
        return;
    };
    built.drilled.insert(reference.clone(), diameter);
    built.body_of.insert(feature, plate);
    let drilled = Drilled {
        frame: cap,
        centre,
        diameter,
        depth,
    };
    state.bores.insert(reference.clone(), drilled.clone());
    match (
        state.taper == 1.,
        state.holes.last().map(|h| h.span_mm),
        state.extent,
    ) {
        (false, Some(span), Some(extent)) => {
            let (z0, z1) = (extent[2][0], extent[2][1]);
            let f = |z: f64| 1. + (state.taper - 1.) * (z - z0) / (z1 - z0);
            let circle = Region {
                outer: solid::Loop {
                    segments: vec![Segment::Arc {
                        centre: [0., 0.],
                        radius: diameter / 2. * f(span[0]),
                        start_rad: 0.,
                        sweep_rad: std::f64::consts::TAU,
                    }],
                },
                holes: Vec::new(),
            };
            subtract_tool(
                built,
                plate,
                format!("{}.{}", feature.0, reference.tag),
                Frame::at_height(span[0]),
                circle,
                span[1] - span[0],
                f(span[1]) / f(span[0]),
            );
        }
        _ => built.program.steps.push(Step::Hole {
            body: body_key(plate),
            origin: drilled.frame.point(centre),
            direction: drilled.frame.normal.map(|v| -v),
            diameter_mm: diameter,
            depth_mm: depth,
        }),
    }
}

fn reshape_plate(state: &Partial, built: &mut Built) {
    let (Some(_), Some(extent)) = (state.plate, state.extent) else {
        return;
    };
    let half = [extent[0][1], extent[1][1]];
    let height = extent[2][1] - extent[2][0];
    let outer = finished_rectangle(half, state.corners.map(|c| c.map(|(k, s)| (k, s, s))));
    if let Some(Step::Extrude { region, .. }) = built.program.steps.get_mut(state.plate_step) {
        *region = outer;
    }
    if let (Some(index), Some(t)) = (state.pocket_step, state.shell) {
        let inset = state.corners.map(|c| {
            c.map(|(kind, size)| match kind {
                FeatureKind::Fillet => (kind, size - t, size - t),
                _ => (kind, size - t * (2. - std::f64::consts::SQRT_2), size),
            })
        });
        let floor = extent[2][0] + t;
        let f = |z: f64| 1. + (state.taper - 1.) * (z - extent[2][0]) / height;
        let pocket = finished_rectangle([half[0] - t, half[1] - t], inset).scaled(f(floor));
        if let Some(Step::Extrude {
            region, top_scale, ..
        }) = built.program.steps.get_mut(index)
        {
            *region = pocket;
            *top_scale = f(extent[2][1]) / f(floor);
        }
    }
}

fn finished_rectangle(half: [f64; 2], corners: [Option<(FeatureKind, f64, f64)>; 4]) -> Region {
    let points = [
        [-half[0], -half[1]],
        [half[0], -half[1]],
        [half[0], half[1]],
        [-half[0], half[1]],
    ];
    let leaving = [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]];
    let leg = |i: usize| corners[i].map_or(0., |(_, l, _)| l.max(0.));
    let mut segments = Vec::new();
    for i in 0..4 {
        let (a, b) = (leaving[(i + 3) % 4], leaving[i]);
        let c = points[i];
        let s = leg(i);
        let p_in = [c[0] - a[0] * s, c[1] - a[1] * s];
        let p_out = [c[0] + b[0] * s, c[1] + b[1] * s];
        let prev = points[(i + 3) % 4];
        let sp = leg((i + 3) % 4);
        let from = [prev[0] + a[0] * sp, prev[1] + a[1] * sp];
        if (p_in[0] - from[0]).hypot(p_in[1] - from[1]) > 1e-12 {
            segments.push(Segment::Line { from, to: p_in });
        }
        if s > 0. {
            match corners[i].map(|(k, _, _)| k) {
                Some(FeatureKind::Fillet) => {
                    let centre = [p_in[0] + b[0] * s, p_in[1] + b[1] * s];
                    segments.push(Segment::Arc {
                        centre,
                        radius: s,
                        start_rad: (p_in[1] - centre[1]).atan2(p_in[0] - centre[0]),
                        sweep_rad: std::f64::consts::FRAC_PI_2,
                    });
                }
                _ => segments.push(Segment::Line {
                    from: p_in,
                    to: p_out,
                }),
            }
        }
    }
    Region {
        outer: solid::Loop { segments },
        holes: Vec::new(),
    }
}

fn extrude_drawing(
    history: &History,
    state: &mut Partial,
    feature: &Feature,
    built: &mut Built,
    profile: &Reference,
) -> Result<(), String> {
    let (frame, drawing, analysis) = state
        .drawings
        .get(&profile.feature)
        .cloned()
        .ok_or("its drawing was not evaluated")?;
    let region = solid::region_of(&drawing, &analysis, None)
        .map_err(|e| format!("its profile {profile}: {e}"))?;
    let height = required(history, feature, built, "height_mm", "mm")?;
    if height <= 0. {
        return Err("the extrusion height must be positive".into());
    }
    let top_scale = optional(history, feature, built, "top_scale", "1", 1.)?;
    if !(0.1..=10.).contains(&top_scale) {
        return Err(format!("top_scale {top_scale} is outside 0.1 to 10"));
    }
    let n = frame.normal;
    let scaled = |p: [f64; 2], f: f64| [p[0] * f, p[1] * f];
    let half_way = (1. + top_scale) / 2.;
    let centre = region.centroid();
    emit(
        built,
        feature,
        "body",
        "solid",
        along(frame.point(scaled(centre, half_way)), n, height / 2.),
    );
    emit(built, feature, "face", "bottom", frame.point(centre));
    let top = frame.offset(height);
    emit(built, feature, "face", "top", top.point(scaled(centre, top_scale)));
    built.frames.insert(
        Reference::new(feature.id, "face", "bottom"),
        Frame {
            normal: n.map(|v| -v),
            ..frame
        },
    );
    built
        .frames
        .insert(Reference::new(feature.id, "face", "top"), top);
    built.outlines.insert(
        Reference::new(feature.id, "face", "bottom"),
        region.clone(),
    );
    built.outlines.insert(
        Reference::new(feature.id, "face", "top"),
        region.scaled(top_scale),
    );
    for k in 0..drawing.curves.len() {
        let a = drawing.anchor(k, &analysis);
        let side = along(frame.point(scaled(a, half_way)), n, height / 2.);
        emit(built, feature, "face", &format!("side-e{}", k + 1), side);
        for (tag, at) in [
            (format!("bottom-e{}", k + 1), frame.point(a)),
            (format!("top-e{}", k + 1), top.point(scaled(a, top_scale))),
        ] {
            emit(built, feature, "edge", &tag, at);
            state
                .edge_points
                .insert(Reference::new(feature.id, "edge", &tag), at);
        }
    }
    let mut corners = std::collections::BTreeSet::new();
    for curve in &drawing.curves {
        match *curve {
            super::sketch::Curve::Line { a, b } => {
                corners.insert(a);
                corners.insert(b);
            }
            super::sketch::Curve::Arc { start, end, .. } => {
                corners.insert(start);
                corners.insert(end);
            }
            super::sketch::Curve::Circle { .. } => {}
        }
    }
    for p in corners {
        let tag = format!("p{}", p + 1);
        let at = along(
            frame.point(scaled(analysis.points[p], half_way)),
            n,
            height / 2.,
        );
        emit(built, feature, "edge", &tag, at);
        state
            .edge_points
            .insert(Reference::new(feature.id, "edge", &tag), at);
    }
    built.bodies.insert(feature.id);
    built.body_of.insert(feature.id, feature.id);
    built.program.steps.push(Step::Extrude {
        body: body_key(feature.id),
        frame,
        region,
        height_mm: height,
        top_scale,
    });
    Ok(())
}

fn revolve(
    history: &History,
    state: &mut Partial,
    feature: &Feature,
    built: &mut Built,
) -> Result<(), String> {
    let profile = one(feature, "face")?;
    if profile.tag != "profile"
        || history.feature(profile.feature).map(|f| f.kind) != Some(FeatureKind::Drawing)
    {
        return Err(format!("a revolution turns a drawing's profile, not {profile}"));
    }
    let (frame, drawing, analysis) = state
        .drawings
        .get(&profile.feature)
        .cloned()
        .ok_or("its drawing was not evaluated")?;
    let axes: Vec<&Reference> = feature
        .inputs
        .iter()
        .filter(|r| r.role == "axis" || r.role == "edge")
        .collect();
    let [axis] = axes.as_slice() else {
        return Err(
            "a revolution needs one axis: a datum axis, or a line of the profile's drawing".into(),
        );
    };
    let (origin, direction, leave_out) = if axis.role == "axis" {
        let a = built
            .axes
            .get(*axis)
            .ok_or_else(|| format!("{axis} has no position"))?;
        let o = frame.local(a.origin);
        let d = frame.local_direction(a.direction);
        if o[2].abs() > SNAP_MM || d[2].abs() > 1e-9 {
            return Err(format!(
                "the axis {axis} does not lie in the plane of the drawing {}",
                profile.feature
            ));
        }
        let length = d[0].hypot(d[1]);
        ([o[0], o[1]], [d[0] / length, d[1] / length], None)
    } else {
        let k = axis
            .tag
            .strip_prefix('e')
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .map(|n| n - 1);
        let line = match (axis.feature == profile.feature, k.and_then(|k| drawing.curves.get(k))) {
            (true, Some(super::sketch::Curve::Line { a, b })) => (*a, *b),
            _ => {
                return Err(format!(
                    "the axis {axis} is not a line of the profile's own drawing"
                ));
            }
        };
        let (pa, pb) = (analysis.points[line.0], analysis.points[line.1]);
        let length = (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
        if length <= SNAP_MM {
            return Err(format!("the axis {axis} has no length"));
        }
        (
            pa,
            [(pb[0] - pa[0]) / length, (pb[1] - pa[1]) / length],
            k,
        )
    };
    let region = match leave_out {
        Some(k) => solid::region_of(&drawing, &analysis, Some(k))
            .or_else(|_| solid::region_of(&drawing, &analysis, None)),
        None => solid::region_of(&drawing, &analysis, None),
    }
    .map_err(|e| format!("its profile {profile}: {e}"))?;
    let angle = optional(history, feature, built, "angle_deg", "deg", 360.)?;
    if !(angle > 0. && angle <= 360.) {
        return Err(format!("a revolution turns above 0 and at most 360°, not {angle}°"));
    }
    let [low, high] = region.distance_range(origin, direction);
    if low < -SNAP_MM && high > SNAP_MM {
        return Err("the profile crosses the axis of revolution: draw it on one side".into());
    }
    let side = if high > SNAP_MM { 1. } else { -1. };
    let axis3 = frame.point(origin);
    let along_axis: [f64; 3] =
        std::array::from_fn(|i| direction[0] * frame.x[i] + direction[1] * frame.y[i]);
    let theta = angle.to_radians();
    let centre = frame.point(region.centroid());
    emit(
        built,
        feature,
        "body",
        "solid",
        rotate(centre, axis3, along_axis, theta / 2.),
    );
    for k in 0..drawing.curves.len() {
        let on_axis = axis.role == "edge" && leave_out == Some(k);
        if on_axis {
            continue;
        }
        let a = frame.point(drawing.anchor(k, &analysis));
        emit(
            built,
            feature,
            "face",
            &format!("side-e{}", k + 1),
            rotate(a, axis3, along_axis, theta / 2.),
        );
    }
    if angle < 360. {
        emit(built, feature, "face", "start", centre);
        built
            .outlines
            .insert(Reference::new(feature.id, "face", "start"), region.clone());
        built
            .outlines
            .insert(Reference::new(feature.id, "face", "end"), region.clone());
        built.frames.insert(
            Reference::new(feature.id, "face", "start"),
            Frame {
                normal: frame.normal.map(|v| -side * v),
                ..frame
            },
        );
        emit(
            built,
            feature,
            "face",
            "end",
            rotate(centre, axis3, along_axis, theta),
        );
        built.frames.insert(
            Reference::new(feature.id, "face", "end"),
            Frame {
                origin: rotate(frame.origin, axis3, along_axis, theta),
                x: turn(frame.x, along_axis, theta),
                y: turn(frame.y, along_axis, theta),
                normal: turn(frame.normal.map(|v| side * v), along_axis, theta),
            },
        );
    }
    built.bodies.insert(feature.id);
    built.body_of.insert(feature.id, feature.id);
    built.program.steps.push(Step::Revolve {
        body: body_key(feature.id),
        frame,
        region,
        axis_origin: origin,
        axis_direction: direction,
        angle_deg: angle,
    });
    Ok(())
}

fn combine(
    state: &mut Partial,
    feature: &Feature,
    built: &mut Built,
    operation: BooleanOp,
) -> Result<(), String> {
    let [target, tool] = feature.inputs.as_slice() else {
        return Err(format!(
            "a {} takes two bodies, the target then the tool",
            feature.kind.word()
        ));
    };
    if target.role != "body" || tool.role != "body" {
        return Err(format!(
            "a {} takes two bodies (`body:solid`), not {target} and {tool}",
            feature.kind.word()
        ));
    }
    if target.feature == tool.feature {
        return Err(format!("{target} cannot be combined with itself"));
    }
    for body in [target, tool] {
        if !built.bodies.contains(&body.feature) {
            return Err(match built.current_body(body.feature) {
                Some(now) if now != body.feature => format!(
                    "{body} was already combined into {}: use {}/body:solid",
                    now, now.0
                ),
                _ => format!("{body} is not a body of the part"),
            });
        }
    }
    let middle = match (built.anchor_mm(target), built.anchor_mm(tool)) {
        (Some(a), Some(b)) => std::array::from_fn(|i| (a[i] + b[i]) / 2.),
        _ => [0.; 3],
    };
    for body in [target, tool] {
        built.bodies.remove(&body.feature);
        built.merged_into.insert(body.feature, feature.id);
        if state.plate == Some(body.feature) {
            state.plate = None;
        }
    }
    built.bodies.insert(feature.id);
    built.body_of.insert(feature.id, feature.id);
    emit(built, feature, "body", "solid", middle);
    built.program.steps.push(Step::Boolean {
        body: body_key(feature.id),
        operation,
        target: body_key(target.feature),
        tool: body_key(tool.feature),
    });
    Ok(())
}

fn general(
    history: &History,
    state: &mut Partial,
    feature: &Feature,
    built: &mut Built,
) -> Result<(), String> {
    let target = feature
        .inputs
        .first()
        .ok_or_else(|| format!("a {} needs an input", feature.kind.word()))?;
    let body = built
        .current_body(target.feature)
        .ok_or_else(|| format!("{target} belongs to no body"))?;
    match feature.kind {
        FeatureKind::Hole => {
            let face = one(feature, "face")?;
            let frame = plane_frame(built, face)?;
            let diameter = required(history, feature, built, "diameter_mm", "mm")?;
            let x = required(history, feature, built, "x_mm", "mm")?;
            let y = required(history, feature, built, "y_mm", "mm")?;
            let depth = match feature.parameters.contains_key("depth_mm") {
                true => Some(required(history, feature, built, "depth_mm", "mm")?),
                false => None,
            };
            if diameter <= 0. || depth.is_some_and(|d| d <= 0.) {
                return Err("a hole needs a positive diameter and depth".into());
            }
            let reference = Reference::new(feature.id, "face", "bore");
            let hole = Drilled {
                frame,
                centre: [x, y],
                diameter,
                depth,
            };
            drill_general(state, built, feature, body, &reference, hole);
            Ok(())
        }
        FeatureKind::Cut => Err(
            "a rectangular opening cuts the plain plate only: on another body, draw the opening, \
             extrude it and subtract it"
                .into(),
        ),
        FeatureKind::Fillet | FeatureKind::Chamfer => {
            let edge = one(feature, "edge")?;
            let point = state
                .edge_points
                .get(edge)
                .copied()
                .or_else(|| built.anchor_mm(edge))
                .ok_or_else(|| format!("the edge {edge} has no position"))?;
            let (name, tag) = match feature.kind {
                FeatureKind::Fillet => ("radius_mm", "fillet"),
                _ => ("distance_mm", "chamfer"),
            };
            let size = required(history, feature, built, name, "mm")?;
            if size <= 0. {
                return Err(format!("{name} must be positive"));
            }
            built.program.steps.push(match feature.kind {
                FeatureKind::Fillet => Step::Fillet {
                    body: body_key(body),
                    edge_point: point,
                    radius_mm: size,
                },
                _ => Step::Chamfer {
                    body: body_key(body),
                    edge_point: point,
                    distance_mm: size,
                },
            });
            emit(built, feature, "face", tag, point);
            built.body_of.insert(feature.id, body);
            Ok(())
        }
        FeatureKind::Shell => {
            let face = one(feature, "face")?;
            let frame = plane_frame(built, face)?;
            let point = built
                .anchor_mm(face)
                .ok_or_else(|| format!("the face {face} has no position"))?;
            let thickness = required(history, feature, built, "thickness_mm", "mm")?;
            if thickness <= 0. {
                return Err("the wall must be positive".into());
            }
            built.program.steps.push(Step::Shell {
                body: body_key(body),
                face_point: point,
                face_normal: frame.normal,
                thickness_mm: thickness,
            });
            emit(built, feature, "face", "wall", point);
            built.body_of.insert(feature.id, body);
            Ok(())
        }
        FeatureKind::Pattern | FeatureKind::Mirror => {
            let face = one(feature, "face")?;
            let source = state
                .bores
                .get(face)
                .cloned()
                .ok_or_else(|| format!("{face} is not a hole this history drilled"))?;
            if feature.kind == FeatureKind::Mirror {
                let plane = optional(history, feature, built, "plane_x_mm", "mm", 0.)?;
                let x = 2. * plane - source.centre[0];
                if (x - source.centre[0]).abs() < f64::EPSILON {
                    return Err("the mirror plane passes through the hole".into());
                }
                let reference = Reference::new(feature.id, "face", "bore-mirror");
                let copy = Drilled {
                    centre: [x, source.centre[1]],
                    ..source
                };
                drill_general(state, built, feature, body, &reference, copy);
                return Ok(());
            }
            let count = required(history, feature, built, "count", "1")?;
            let spacing = required(history, feature, built, "spacing_mm", "mm")?;
            let direction = optional(history, feature, built, "direction_deg", "deg", 0.)?;
            if !(2. ..=f64::from(MAX_COPIES)).contains(&count) || count.fract() != 0. {
                return Err(format!("a pattern places 2 to {MAX_COPIES} copies, not {count}"));
            }
            if spacing <= 0. {
                return Err("the pattern spacing must be positive".into());
            }
            let (sin, cos) = direction.to_radians().sin_cos();
            for k in 1..count as u32 {
                let step = f64::from(k) * spacing;
                let copy = Drilled {
                    centre: [
                        source.centre[0] + step * cos,
                        source.centre[1] + step * sin,
                    ],
                    ..source.clone()
                };
                let reference = Reference::new(feature.id, "face", &format!("bore-{k}"));
                drill_general(state, built, feature, body, &reference, copy);
            }
            Ok(())
        }
        other => Err(format!("a {} is no finish of a body", other.word())),
    }
}

fn drill_general(
    state: &mut Partial,
    built: &mut Built,
    feature: &Feature,
    body: FeatureId,
    reference: &Reference,
    hole: Drilled,
) {
    let origin = hole.frame.point(hole.centre);
    let direction = hole.frame.normal.map(|v| -v);
    built.program.steps.push(Step::Hole {
        body: body_key(body),
        origin,
        direction,
        diameter_mm: hole.diameter,
        depth_mm: hole.depth,
    });
    emit(built, feature, "face", &reference.tag, origin);
    if reference.tag == "bore" {
        emit(
            built,
            feature,
            "edge",
            "bore-mouth",
            hole.frame.point([hole.centre[0] + hole.diameter / 2., hole.centre[1]]),
        );
    }
    built.drilled.insert(reference.clone(), hole.diameter);
    built.body_of.insert(feature.id, body);
    state.bores.insert(reference.clone(), hole);
}

fn drill(
    state: &mut Partial,
    reference: &Reference,
    centre: [f64; 2],
    diameter: f64,
    depth: f64,
    from_top: bool,
) -> Result<(), String> {
    let extent = state.extent.ok_or("there is no body to drill")?;
    let radius = diameter / 2.;
    if diameter <= 0. || depth <= 0. || depth > extent[2][1] - extent[2][0] {
        return Err(format!(
            "a {diameter} mm hole {depth} mm deep does not fit the body"
        ));
    }
    if centre[0] - radius <= extent[0][0]
        || centre[0] + radius >= extent[0][1]
        || centre[1] - radius <= extent[1][0]
        || centre[1] + radius >= extent[1][1]
    {
        return Err(format!(
            "a {diameter} mm hole at ({}, {}) mm leaves the body",
            centre[0], centre[1]
        ));
    }
    if state.openings.iter().any(|cut| cut.meets(centre, radius)) {
        return Err(format!(
            "the hole at ({}, {}) mm meets an opening",
            centre[0], centre[1]
        ));
    }
    for hole in &state.holes {
        let gap = (hole.centre_mm[0] - centre[0]).hypot(hole.centre_mm[1] - centre[1]);
        if gap <= radius + hole.diameter_mm / 2. {
            return Err(format!(
                "the hole at ({}, {}) mm meets {}",
                centre[0], centre[1], hole.reference
            ));
        }
    }
    let span = if from_top {
        [extent[2][1] - depth, extent[2][1]]
    } else {
        [extent[2][0], extent[2][0] + depth]
    };
    if let Some(thickness) = state.shell {
        match pocket_overlap(extent, thickness, centre, radius) {
            Some(true) => {
                if span[0] >= extent[2][0] + thickness
                    && clipped_bore_area(state, extent, centre, radius, thickness) == 0.
                {
                    return Err(format!(
                        "a {depth} mm hole does not reach the {thickness} mm floor of the pocket"
                    ));
                }
            }
            Some(false) => (),
            None => {
                return Err(format!(
                    "a {diameter} mm hole at ({}, {}) mm crosses the pocket wall",
                    centre[0], centre[1]
                ));
            }
        }
    }
    state.holes.push(Bore {
        reference: reference.clone(),
        centre_mm: centre,
        diameter_mm: diameter,
        depth_mm: depth,
        span_mm: span,
    });
    Ok(())
}

fn sweep(state: &Partial, a: f64, b: f64) -> f64 {
    let Some(extent) = state.extent else {
        return 0.;
    };
    let (z0, z1) = (extent[2][0], extent[2][1]);
    let (a, b) = (a.max(z0), b.min(z1));
    if b <= a {
        return 0.;
    }
    let q = (state.taper - 1.) / (z1 - z0);
    let lo = 1. + q * (a - z0);
    let hi = 1. + q * (b - z0);
    (b - a) * (lo * lo + lo * hi + hi * hi) / 3.
}

fn circular_segment(radius: f64, distance: f64) -> f64 {
    if distance >= radius {
        return 0.;
    }
    if distance <= -radius {
        return PI * radius * radius;
    }
    let d = distance;
    radius * radius * (d / radius).acos() - d * (radius * radius - d * d).sqrt()
}

fn finish_bore(
    state: &Partial,
    extent: [[f64; 2]; 3],
    hole: &Bore,
    built: &mut Built,
) -> (f64, Option<Bore>) {
    let [x, y] = hole.centre_mm;
    let [start, end] = hole.span_mm;
    let r = hole.diameter_mm / 2.;
    let area = PI * r * r;
    let lost = clipped_bore_area(state, extent, [x, y], r, 0.);
    let mut cap = end;
    let mut wall = 0.;
    if let Some(t) = state.shell
        && pocket_overlap(extent, t, [x, y], r) == Some(true)
    {
        let floor = extent[2][0] + t;
        wall = (clipped_bore_area(state, extent, [x, y], r, t) - lost).max(0.);
        if wall < area - lost {
            cap = end.min(floor);
        }
    }
    let removed =
        (area - lost) * sweep(state, start, cap) + wall * sweep(state, start.max(cap), end);
    let mouth = Reference::new(hole.reference.feature, "edge", "bore-mouth");
    if lost > 0. || cap <= start {
        built.drilled.remove(&hole.reference);
        built.anchors.remove(&hole.reference);
        if removed == 0. {
            built.references.remove(&hole.reference);
        }
        if hole.reference.tag == "bore" {
            built.anchors.remove(&mouth);
            built.references.remove(&mouth);
        }
        return (removed, None);
    }
    if let Some(anchor) = built.anchors.get_mut(&hole.reference) {
        anchor[2] = (start + cap) / 2.;
    }
    if hole.reference.tag == "bore"
        && let Some(anchor) = built.anchors.get_mut(&mouth)
    {
        let z = if state.bores[&hole.reference].frame.normal[2] > 0. {
            cap
        } else {
            start
        };
        let [bottom, top] = extent[2];
        let scale = 1. + (state.taper - 1.) * (z - bottom) / (top - bottom);
        *anchor = [x + r * scale, y, z];
    }
    let mut bore = hole.clone();
    bore.span_mm = [start, cap];
    (removed, Some(bore))
}

fn clipped_bore_area(
    state: &Partial,
    extent: [[f64; 2]; 3],
    [x, y]: [f64; 2],
    r: f64,
    inset: f64,
) -> f64 {
    let left = x - extent[0][0] - inset;
    let right = extent[0][1] - x - inset;
    let front = y - extent[1][0] - inset;
    let back = extent[1][1] - y - inset;
    let offsets = [(left, front), (right, front), (right, back), (left, back)];
    let mut area = 0.;
    for (corner, (u, v)) in state.corners.iter().zip(offsets) {
        let Some((kind, size)) = *corner else {
            continue;
        };
        if kind == FeatureKind::Chamfer {
            let leg = size - inset * (2. - std::f64::consts::SQRT_2);
            area += circular_segment(r, (u + v - leg) / std::f64::consts::SQRT_2);
        } else {
            let s = size - inset;
            if u >= s || v >= s {
                continue;
            }
            let d = (s - u).hypot(s - v);
            if d >= s + r {
                return PI * r * r;
            }
            if d > s - r {
                let a = (s * s - r * r - d * d) / (2. * d);
                area += circular_segment(r, a) - circular_segment(s, a + d);
            }
        }
    }
    area.clamp(0., PI * r * r)
}

#[derive(Clone, Copy)]
struct Opening {
    x: [f64; 2],
    y: [f64; 2],
}

impl Opening {
    fn meets(self, [x, y]: [f64; 2], radius: f64) -> bool {
        let dx = x - x.clamp(self.x[0], self.x[1]);
        let dy = y - y.clamp(self.y[0], self.y[1]);
        dx.hypot(dy) < radius
    }
}

fn opening_area(state: &Partial, extent: [[f64; 2]; 3], inset: f64) -> f64 {
    let [left, right] = [extent[0][0] + inset, extent[0][1] - inset];
    let [front, back] = [extent[1][0] + inset, extent[1][1] - inset];
    let mut edges: Vec<_> = state
        .openings
        .iter()
        .flat_map(|cut| cut.x)
        .map(|x| x.clamp(left, right))
        .collect();
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut area = 0.;
    let mut intervals = Vec::new();
    for pair in edges.windows(2) {
        let (x0, x1) = (pair[0], pair[1]);
        intervals.clear();
        intervals.extend(
            state
                .openings
                .iter()
                .filter(|cut| cut.x[0] < x1 && cut.x[1] > x0)
                .map(|cut| cut.y),
        );
        intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut covered = front;
        for &[lo, hi] in &intervals {
            let (y0, y1) = (lo.max(covered), hi.min(back));
            if y0 >= y1 {
                continue;
            }
            covered = y1;
            let (dx, dy) = (x1 - x0, y1 - y0);
            area += dx * dy;
            let offsets = [
                (x0 - left, y0 - front),
                (right - x1, y0 - front),
                (right - x1, back - y1),
                (x0 - left, back - y1),
            ];
            for (corner, (u, v)) in state.corners.iter().zip(offsets) {
                if let Some((kind, size)) = *corner {
                    let removed = |a, b| corner_beyond(kind, size, inset, a, b);
                    area -= removed(u, v) - removed(u + dx, v) - removed(u, v + dy)
                        + removed(u + dx, v + dy);
                }
            }
        }
    }
    area.max(0.)
}

fn corner_area(kind: FeatureKind, size: f64, inset: f64) -> f64 {
    corner_beyond(kind, size, inset, 0., 0.)
}

fn corner_beyond(kind: FeatureKind, size: f64, inset: f64, x: f64, y: f64) -> f64 {
    if kind == FeatureKind::Chamfer {
        return (size - inset * (2. - std::f64::consts::SQRT_2) - x - y)
            .max(0.)
            .powi(2)
            / 2.;
    }
    let r = size - inset;
    let (a, b) = (r - x, r - y);
    if a <= 0. || b <= 0. || a.hypot(b) <= r {
        return 0.;
    }
    a * b - PI * r * r / 4. + (circular_segment(r, a) + circular_segment(r, b)) / 2.
}

fn pocket_overlap(
    extent: [[f64; 2]; 3],
    thickness: f64,
    centre: [f64; 2],
    radius: f64,
) -> Option<bool> {
    let half = [
        (extent[0][1] - extent[0][0]) / 2. - thickness,
        (extent[1][1] - extent[1][0]) / 2. - thickness,
    ];
    let from = [
        (centre[0] - (extent[0][0] + extent[0][1]) / 2.).abs(),
        (centre[1] - (extent[1][0] + extent[1][1]) / 2.).abs(),
    ];
    if from[0] + radius <= half[0] && from[1] + radius <= half[1] {
        Some(true)
    } else if from[0] - radius >= half[0] || from[1] - radius >= half[1] {
        Some(false)
    } else {
        None
    }
}

fn emit(built: &mut Built, feature: &Feature, role: &'static str, tag: &str, anchor: [f64; 3]) {
    let reference = Reference::new(feature.id, role, tag);
    built.anchors.insert(reference.clone(), anchor);
    built.references.insert(reference);
}

fn one<'a>(feature: &'a Feature, role: &str) -> Result<&'a Reference, String> {
    let mut found = feature.inputs.iter().filter(|r| r.role == role);
    let first = found
        .next()
        .ok_or_else(|| format!("a {} needs one {role} input", feature.kind.word()))?;
    if found.next().is_some() {
        return Err(format!(
            "a {} takes exactly one {role} input",
            feature.kind.word()
        ));
    }
    Ok(first)
}

fn resolve(
    history: &History,
    feature: &Feature,
    built: &mut Built,
    name: &str,
) -> Result<Option<Parameter>, String> {
    let Some(parameter) = feature.parameters.get(name) else {
        return Ok(None);
    };
    parameter
        .validate()
        .map_err(|e| format!("parameter {name}: {e}"))?;
    let resolved = match parameter.drives() {
        None => parameter.clone(),
        Some(dimension) => {
            let global = history
                .parameters
                .get(dimension)
                .ok_or_else(|| format!("parameter {name} names the unknown dimension {dimension}"))?;
            if global.unit != parameter.unit {
                return Err(format!(
                    "dimension {dimension} is in {} but {name} is in {}",
                    global.unit, parameter.unit
                ));
            }
            built
                .driven
                .entry(dimension.to_owned())
                .or_default()
                .insert(feature.id);
            Parameter {
                value: global.value,
                unit: global.unit.clone(),
                text: global.text.clone(),
            }
        }
    };
    if !resolved.value.is_finite() {
        return Err(format!("parameter {name} is not a finite value"));
    }
    built
        .resolved
        .insert(format!("{}/{name}", feature.id.0), resolved.clone());
    Ok(Some(resolved))
}

fn required(
    history: &History,
    feature: &Feature,
    built: &mut Built,
    name: &str,
    unit: &str,
) -> Result<f64, String> {
    let parameter = resolve(history, feature, built, name)?
        .ok_or_else(|| format!("a {} needs the parameter {name}", feature.kind.word()))?;
    if parameter.unit != unit {
        return Err(format!(
            "parameter {name} must be in {unit}, not {}",
            parameter.unit
        ));
    }
    Ok(parameter.value)
}

fn optional(
    history: &History,
    feature: &Feature,
    built: &mut Built,
    name: &str,
    unit: &str,
    default: f64,
) -> Result<f64, String> {
    match resolve(history, feature, built, name)? {
        None => Ok(default),
        Some(parameter) if parameter.unit == unit => Ok(parameter.value),
        Some(parameter) => Err(format!(
            "parameter {name} must be in {unit}, not {}",
            parameter.unit
        )),
    }
}

pub fn plate(width_mm: f64, depth_mm: f64, height_mm: f64, bore_mm: f64) -> Result<History, Error> {
    let mut history = History::default();
    history
        .parameters
        .insert("width_mm".into(), Parameter::of(width_mm, "mm")?);
    let plane = history.push(FeatureKind::Plane, Vec::new(), BTreeMap::new())?;
    let sketch = history.push(
        FeatureKind::Sketch,
        vec![Reference::new(plane, "plane", "base")],
        BTreeMap::from([
            ("width_mm".into(), Parameter::driven("width_mm", "mm")?),
            ("depth_mm".into(), Parameter::of(depth_mm, "mm")?),
        ]),
    )?;
    let extrude = history.push(
        FeatureKind::Extrude,
        vec![Reference::new(sketch, "face", "profile")],
        BTreeMap::from([("height_mm".into(), Parameter::of(height_mm, "mm")?)]),
    )?;
    history.push(
        FeatureKind::Hole,
        vec![Reference::new(extrude, "face", "top")],
        BTreeMap::from([
            ("diameter_mm".into(), Parameter::of(bore_mm, "mm")?),
            ("x_mm".into(), Parameter::of(0., "mm")?),
            ("y_mm".into(), Parameter::of(0., "mm")?),
        ]),
    )?;
    history.placement = Some(Placement {
        datum: Reference::new(extrude, "face", "left"),
        at_mm: [0., 0., 0.],
    });
    Ok(history)
}

pub fn plate_volume_mm3(width_mm: f64, depth_mm: f64, height_mm: f64, bore_mm: f64) -> f64 {
    (width_mm * depth_mm - PI * (bore_mm / 2.).powi(2)) * height_mm
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlainPlate {
    pub width_mm: f64,
    pub depth_mm: f64,
    pub height_mm: f64,
    pub bore_mm: f64,
}

pub fn plain_plate(history: &History) -> Result<PlainPlate, Error> {
    let refuse = |reason: String| Error::Refused { reason };
    let mut counts = BTreeMap::new();
    for feature in history.features.iter().filter(|f| !f.suppressed) {
        match feature.kind {
            FeatureKind::Plane | FeatureKind::Drawing => {}
            FeatureKind::Sketch | FeatureKind::Extrude | FeatureKind::Hole => {
                *counts.entry(feature.kind.word()).or_insert(0usize) += 1;
            }
            other => {
                return Err(refuse(format!(
                    "feature {} is a {}: only a plain plate with one central through bore has a \
                     closed form for the kernel trials",
                    feature.id.0,
                    other.word()
                )));
            }
        }
    }
    for word in ["sketch", "extrude", "hole"] {
        let n = counts.get(word).copied().unwrap_or(0);
        if n != 1 {
            return Err(refuse(format!(
                "the part has {n} {word} feature(s): a plain plate has exactly one"
            )));
        }
    }
    let built = rebuild(history).map_err(|failures| refuse(describe(&failures)))?;
    if let Some(taper) = built.solid.taper {
        return Err(refuse(format!(
            "the body is tapered (top_scale {}): only a prism has the plate's closed form",
            number_text(taper)
        )));
    }
    let [[x0, x1], [y0, y1], [z0, z1]] = built.solid.extent_mm;
    let height = z1 - z0;
    let [hole] = built.solid.holes.as_slice() else {
        return Err(refuse(format!(
            "the part has {} holes: a plain plate has exactly one",
            built.solid.holes.len()
        )));
    };
    const LENGTH_MM: f64 = 0.001;
    if (hole.depth_mm - height).abs() > LENGTH_MM {
        return Err(refuse(format!(
            "the hole is {} mm deep in a {} mm plate: only a through bore has a closed form",
            number_text(hole.depth_mm),
            number_text(height)
        )));
    }
    if hole.centre_mm.iter().any(|c| c.abs() > LENGTH_MM) {
        return Err(refuse(format!(
            "the hole is at x = {} mm, y = {} mm: the trials bore the plate on its axis",
            number_text(hole.centre_mm[0]),
            number_text(hole.centre_mm[1])
        )));
    }
    Ok(PlainPlate {
        width_mm: x1 - x0,
        depth_mm: y1 - y0,
        height_mm: height,
        bore_mm: hole.diameter_mm,
    })
}

fn number_text(value: f64) -> String {
    let rounded = (value * 1e6).round() / 1e6;
    format!("{rounded}")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireHistory {
    schema: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    parameters: BTreeMap<String, WireParameter>,
    #[serde(default)]
    placement: Option<WirePlacement>,
    #[serde(default)]
    removed: Vec<WireReference>,
    features: Vec<WireFeature>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    drawings: BTreeMap<u32, WireDrawing>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    names: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    choices: Vec<WireChoice>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    imports: BTreeMap<u32, super::exchange::Imported>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireChoice {
    reference: WireReference,
    at_mm: [f64; 3],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDrawing {
    points: Vec<[f64; 2]>,
    curves: Vec<WireCurve>,
    constraints: Vec<WireConstraint>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum WireCurve {
    Line { a: usize, b: usize },
    Circle { centre: usize, radius: f64 },
    Arc { centre: usize, start: usize, end: usize },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireConstraint {
    rule: String,
    suppressed: bool,
}

impl WireDrawing {
    fn of(d: &super::sketch::Drawing) -> WireDrawing {
        use super::sketch::Curve;
        WireDrawing {
            points: d.points.clone(),
            curves: d
                .curves
                .iter()
                .map(|c| match *c {
                    Curve::Line { a, b } => WireCurve::Line { a, b },
                    Curve::Circle { centre, radius } => WireCurve::Circle { centre, radius },
                    Curve::Arc { centre, start, end } => WireCurve::Arc { centre, start, end },
                })
                .collect(),
            constraints: d
                .constraints
                .iter()
                .map(|c| WireConstraint {
                    rule: c.rule.to_string(),
                    suppressed: c.suppressed,
                })
                .collect(),
        }
    }

    fn drawing(&self, id: FeatureId) -> Result<super::sketch::Drawing, Error> {
        use super::sketch::{self, Constraint, Curve};
        let bad = |reason: String| Error::Decode {
            reason: format!("drawing {id}: {reason}"),
        };
        if self.points.len() > sketch::MAX_POINTS
            || self.curves.len() > sketch::MAX_CURVES
            || self.constraints.len() > sketch::MAX_CONSTRAINTS
        {
            return Err(bad("it exceeds the drawing limits".into()));
        }
        if self.points.iter().flatten().any(|v| !v.is_finite()) {
            return Err(bad("a point is not finite".into()));
        }
        let n = self.points.len();
        let mut d = sketch::Drawing {
            points: self.points.clone(),
            ..sketch::Drawing::default()
        };
        for c in &self.curves {
            let (curve, used) = match *c {
                WireCurve::Line { a, b } => (Curve::Line { a, b }, vec![a, b]),
                WireCurve::Circle { centre, radius } => {
                    if !(radius.is_finite() && radius > 0.) {
                        return Err(bad("a circle's radius is not positive".into()));
                    }
                    (Curve::Circle { centre, radius }, vec![centre])
                }
                WireCurve::Arc { centre, start, end } => {
                    (Curve::Arc { centre, start, end }, vec![centre, start, end])
                }
            };
            if used.iter().any(|p| *p >= n) {
                return Err(bad("a curve names a point the drawing lacks".into()));
            }
            d.curves.push(curve);
        }
        for c in &self.constraints {
            let rule = sketch::parse_rule(&c.rule).map_err(|e| bad(e.to_string()))?;
            d.check(&rule).map_err(bad)?;
            d.constraints.push(Constraint {
                rule,
                suppressed: c.suppressed,
            });
        }
        Ok(d)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireParameter {
    value: f64,
    unit: String,
    text: String,
}

impl WireParameter {
    fn of(p: &Parameter) -> WireParameter {
        WireParameter {
            value: p.value,
            unit: p.unit.clone(),
            text: p.text.clone(),
        }
    }

    fn parameter(&self, at: Option<(FeatureId, &str)>) -> Result<Parameter, Error> {
        let p = Parameter {
            value: self.value,
            unit: self.unit.clone(),
            text: self.text.clone(),
        };
        let checked = match p.drives() {
            Some(_) => p.validate().map(|()| p),
            None => Parameter::new(self.value, &self.unit, &self.text),
        };
        match (checked, at) {
            (Ok(p), _) => Ok(p),
            (Err(e), Some((feature, name))) => Err(Error::Parameter {
                feature,
                name: name.to_owned(),
                reason: e.to_string(),
            }),
            (Err(e), None) => Err(e),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireReference {
    feature: u32,
    role: String,
    tag: String,
}

impl WireReference {
    fn of(r: &Reference) -> WireReference {
        WireReference {
            feature: r.feature.0,
            role: r.role.to_owned(),
            tag: r.tag.clone(),
        }
    }

    fn reference(&self, at: FeatureId) -> Result<Reference, Error> {
        Ok(Reference {
            feature: FeatureId(self.feature),
            role: role(&self.role).ok_or_else(|| Error::UnknownRole {
                feature: at,
                role: self.role.clone(),
            })?,
            tag: self.tag.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePlacement {
    datum: WireReference,
    at_mm: [f64; 3],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireFeature {
    id: u32,
    kind: String,
    inputs: Vec<WireReference>,
    parameters: BTreeMap<String, WireParameter>,
    suppressed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plate_rebuilds_to_its_analytic_volume_and_round_trips_byte_for_byte() {
        let history = plate(80., 40., 8., 10.).expect("the Record's carrier plate");
        let built = rebuild(&history).expect("a rebuilt plate");
        let expected = plate_volume_mm3(80., 40., 8., 10.);
        assert!((built.solid.volume_mm3 - expected).abs() < 1e-9);
        let bytes = history.to_json();
        let again = from_json(&bytes).expect("a readable history");
        assert_eq!(again, history);
        assert_eq!(again.to_json(), bytes);
        let mut unknown: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        unknown["surprise"] = serde_json::Value::Bool(true);
        assert!(matches!(
            from_json(&serde_json::to_vec(&unknown).unwrap()),
            Err(Error::Decode { .. })
        ));
    }

    #[test]
    fn a_plain_plate_is_read_back_from_its_features_and_other_parts_are_refused() {
        let history = plate(100., 40., 8., 10.).expect("a plate");
        assert_eq!(
            plain_plate(&history).expect("a plain plate"),
            PlainPlate {
                width_mm: 100.,
                depth_mm: 40.,
                height_mm: 8.,
                bore_mm: 10.,
            }
        );
        let mut wide = history.clone();
        wide.parameters
            .insert("width_mm".into(), Parameter::of(120., "mm").unwrap());
        assert_eq!(plain_plate(&wide).unwrap().width_mm, 120.);

        let hole = history
            .features
            .iter()
            .find(|f| f.kind == FeatureKind::Hole)
            .unwrap()
            .id;
        let extrude = history
            .features
            .iter()
            .find(|f| f.kind == FeatureKind::Extrude)
            .unwrap()
            .id;
        let mut off = history.clone();
        off.features
            .iter_mut()
            .find(|f| f.id == hole)
            .unwrap()
            .parameters
            .insert("x_mm".into(), Parameter::of(5., "mm").unwrap());
        let why = plain_plate(&off).unwrap_err().to_string();
        assert!(why.contains("on its axis"), "{why}");

        let mut blind = history.clone();
        blind
            .features
            .iter_mut()
            .find(|f| f.id == hole)
            .unwrap()
            .parameters
            .insert("depth_mm".into(), Parameter::of(4., "mm").unwrap());
        let why = plain_plate(&blind).unwrap_err().to_string();
        assert!(why.contains("through bore"), "{why}");

        let mut rounded = history.clone();
        rounded
            .push(
                FeatureKind::Fillet,
                vec![Reference::new(extrude, "edge", "left-front")],
                BTreeMap::from([("radius_mm".into(), Parameter::of(4., "mm").unwrap())]),
            )
            .unwrap();
        let why = plain_plate(&rounded).unwrap_err().to_string();
        assert!(why.contains("is a fillet"), "{why}");

        let mut bare = history.clone();
        bare.features.iter_mut().find(|f| f.id == hole).unwrap().suppressed = true;
        let why = plain_plate(&bare).unwrap_err().to_string();
        assert!(why.contains("0 hole feature(s)"), "{why}");
    }

    #[test]
    fn a_tapered_body_sweeps_its_section_and_keeps_its_holes_on_the_axis() {
        let mut history = plate(80., 40., 8., 10.).unwrap();
        let extrude = history.features[2].id;
        history
            .feature_mut(extrude)
            .unwrap()
            .parameters
            .insert("top_scale".into(), Parameter::of(1.1, "1").unwrap());
        let built = rebuild(&history).unwrap();
        let by_hand = (3200. - 25. * PI) * 8. * (1.1f64.powi(3) - 1.) / 0.3;
        assert!((built.solid.volume_mm3 - by_hand).abs() <= 0.01);
        assert_eq!(built.solid.taper, Some(1.1));
        let [x0, x1] = built.solid.extent_mm[0];
        assert!((x0 + 44.).abs() < 1e-9 && (x1 - 44.).abs() < 1e-9);
        assert!(plain_plate(&history).is_err());
        let mut wrong = history.clone();
        wrong
            .feature_mut(extrude)
            .unwrap()
            .parameters
            .insert("top_scale".into(), Parameter::of(1.1, "mm").unwrap());
        assert!(rebuild(&wrong).is_err());
        let hole = history.features[3].id;
        history
            .feature_mut(hole)
            .unwrap()
            .parameters
            .insert("x_mm".into(), Parameter::of(5., "mm").unwrap());
        assert!(rebuild(&history).is_err());
    }

    #[test]
    fn through_openings_remove_only_the_remaining_material() {
        let mm = |v| Parameter::of(v, "mm").unwrap();
        let mut base = plate(80., 40., 8., 4.).unwrap();
        let hole = base.features.pop().unwrap();
        let cut = |part: &mut History, x, y| {
            part.push(
                FeatureKind::Cut,
                hole.inputs.clone(),
                BTreeMap::from([
                    ("width_mm".into(), mm(4.)),
                    ("depth_mm".into(), mm(4.)),
                    ("x_mm".into(), mm(x)),
                    ("y_mm".into(), mm(y)),
                ]),
            )
            .unwrap();
        };
        let mut shared = base.clone();
        cut(&mut shared, 0., 0.);
        cut(&mut shared, 2., 0.);
        assert_eq!(
            rebuild(&shared).unwrap().solid.volume_mm3,
            25600. - 6. * 4. * 8.
        );
        shared
            .push(
                FeatureKind::Hole,
                hole.inputs.clone(),
                hole.parameters.clone(),
            )
            .unwrap();
        assert!(describe(&rebuild(&shared).unwrap_err()).contains("meets an opening"));
        for first in [false, true] {
            let mut shelled = base.clone();
            let mut corner = base.clone();
            for opening in [first, !first] {
                if opening {
                    cut(&mut shelled, 0., 0.);
                    cut(&mut corner, -36., -16.);
                } else {
                    shelled
                        .push(
                            FeatureKind::Shell,
                            hole.inputs.clone(),
                            BTreeMap::from([("thickness_mm".into(), mm(2.))]),
                        )
                        .unwrap();
                    corner
                        .push(
                            FeatureKind::Chamfer,
                            vec![Reference::new(FeatureId(3), "edge", "left-front")],
                            BTreeMap::from([("distance_mm".into(), mm(8.))]),
                        )
                        .unwrap();
                }
            }
            let pocket = 76. * 36. * 6.;
            assert_eq!(
                rebuild(&shelled).unwrap().solid.volume_mm3,
                25600. - pocket - 16. * 2.
            );
            assert_eq!(
                rebuild(&corner).unwrap().solid.volume_mm3,
                25600. - (32. + 8.) * 8.
            );
        }
    }

    #[test]
    fn corner_finishes_count_the_remaining_bore_once_in_either_order() {
        let mm = |v| Parameter::of(v, "mm").unwrap();
        let mut base = plate(80., 40., 8., 4.).unwrap();
        base.placement = None;
        let hole = base.features.pop().unwrap();
        for (edge, x, y) in [
            ("left-front", -36., -16.),
            ("right-front", 36., -16.),
            ("left-back", -36., 16.),
            ("right-back", 36., 16.),
        ] {
            for (size, fraction) in [(2., 1.), (8., 0.5), (14., 0.)] {
                for first in [true, false] {
                    let mut part = base.clone();
                    let mut dimensions = hole.parameters.clone();
                    dimensions.insert("x_mm".into(), mm(x));
                    dimensions.insert("y_mm".into(), mm(y));
                    for drill in [first, !first] {
                        if drill {
                            part.push(FeatureKind::Hole, hole.inputs.clone(), dimensions.clone())
                                .unwrap();
                        } else {
                            part.push(
                                FeatureKind::Chamfer,
                                vec![Reference::new(FeatureId(3), "edge", edge)],
                                BTreeMap::from([("distance_mm".into(), mm(size))]),
                            )
                            .unwrap();
                        }
                    }
                    let b = rebuild(&part).unwrap();
                    let expected = (3200. - size * size / 2. - fraction * 4. * PI) * 8.;
                    assert!((b.solid.volume_mm3 - expected).abs() < 1e-8);
                    assert_eq!(b.solid.holes.len(), usize::from(fraction == 1.));
                    assert_eq!(
                        super::super::edit::mounts(&part, &b).len(),
                        b.solid.holes.len()
                    );
                }
            }
        }
    }

    #[test]
    fn a_blind_hole_removed_by_a_round_leaves_the_finished_volume_intact() {
        let mm = |v| Parameter::of(v, "mm").unwrap();
        let mut part = plate(80., 40., 8., 2.).unwrap();
        let hole = &mut part.features[3].parameters;
        hole.insert("x_mm".into(), mm(-38.));
        hole.insert("y_mm".into(), mm(-18.));
        hole.insert("depth_mm".into(), mm(3.));
        part.push(
            FeatureKind::Fillet,
            vec![Reference::new(FeatureId(3), "edge", "left-front")],
            BTreeMap::from([("radius_mm".into(), mm(12.))]),
        )
        .unwrap();
        let b = rebuild(&part).unwrap();
        assert!((b.solid.volume_mm3 - (3200. - (1. - PI / 4.) * 144.) * 8.).abs() < 1e-8);
        assert!(b.solid.holes.is_empty() && b.drilled.is_empty());
    }

    #[test]
    fn blind_holes_and_their_copies_anchor_inside_the_drilled_span() {
        let mm = |v| Parameter::of(v, "mm").unwrap();
        for (face, span, z) in [("bottom", [0., 2.], 0.), ("top", [6., 8.], 8.)] {
            let mut part = plate(80., 40., 8., 4.).unwrap();
            let hole = &mut part.features[3];
            hole.inputs = vec![Reference::new(FeatureId(3), "face", face)];
            hole.parameters.insert("depth_mm".into(), mm(2.));
            hole.parameters.insert("x_mm".into(), mm(-10.));
            hole.parameters.insert("y_mm".into(), mm(6.));
            part.push(
                FeatureKind::Mirror,
                vec![Reference::new(FeatureId(4), "face", "bore")],
                BTreeMap::new(),
            )
            .unwrap();
            let b = rebuild(&part).unwrap();
            assert_eq!(b.solid.holes.len(), 2);
            for h in &b.solid.holes {
                assert_eq!(h.span_mm, span);
                let [x, y] = h.centre_mm;
                assert_eq!(
                    b.anchor_mm(&h.reference),
                    Some([x, y, (span[0] + span[1]) / 2.])
                );
                assert!(
                    b.program
                        .steps
                        .iter()
                        .any(|s| matches!(s, Step::Hole { origin, .. }
                    if *origin == [x, y, z]))
                );
            }
            let mouth = Reference::new(FeatureId(4), "edge", "bore-mouth");
            assert_eq!(b.anchor_mm(&mouth), Some([-8., 6., z]));
        }
    }

    #[test]
    fn changing_the_drill_side_rebinds_the_study_to_the_correct_cells() {
        use crate::study::{StudySettings, geometry_hash, mesh};

        let mut part = plate(80., 40., 8., 4.).unwrap();
        part.features[3].parameters.insert("depth_mm".into(), Parameter::of(2., "mm").unwrap());
        let top = rebuild(&part).unwrap();
        part.features[3].inputs = vec![Reference::new(FeatureId(3), "face", "bottom")];
        let bottom = rebuild(&part).unwrap();
        assert_ne!(geometry_hash(&top), geometry_hash(&bottom));
        let settings = StudySettings { refinement: 2, ..StudySettings::default() };
        for (b, z) in [(&top, 7.), (&bottom, 1.)] {
            let mesh = mesh(b, &settings).unwrap();
            let cells = &mesh.faces[&b.solid.holes[0].reference];
            assert!(!cells.is_empty());
            assert!(cells.iter().all(|id| mesh.entities[id.0 as usize].centre_mm[2] == z));
        }
    }

    #[test]
    fn shelling_a_plate_keeps_only_bores_that_reach_the_floor() {
        let mm = |v| Parameter::of(v, "mm").unwrap();
        for (depth, remaining) in [(3., 0.), (7., 1.), (8., 2.)] {
            let mut part = plate(80., 40., 8., 4.).unwrap();
            part.features[3]
                .parameters
                .insert("depth_mm".into(), mm(depth));
            part.push(
                FeatureKind::Shell,
                vec![Reference::new(FeatureId(3), "face", "top")],
                BTreeMap::from([("thickness_mm".into(), mm(2.))]),
            )
            .unwrap();
            let built = rebuild(&part).unwrap();
            let expected = 25600. - 76. * 36. * 6. - 4. * PI * remaining;
            assert!((built.solid.volume_mm3 - expected).abs() < 1e-8);
            assert_eq!(built.solid.holes.len(), usize::from(remaining > 0.));
            assert_eq!(built.drilled.len(), built.solid.holes.len());
            if let Some(h) = built.solid.holes.first() {
                assert_eq!(h.depth_mm, depth);
                assert_eq!(h.span_mm, [2. - remaining, 2.]);
            }
        }
    }

    #[test]
    fn a_round_under_a_pocket_rounds_the_pocket_corner_by_the_wall_less() {
        let mut history = History::default();
        let plane = history.push(FeatureKind::Plane, Vec::new(), BTreeMap::new()).unwrap();
        let mm = |v: f64| Parameter::of(v, "mm").unwrap();
        let sketch = history
            .push(
                FeatureKind::Sketch,
                vec![Reference::new(plane, "plane", "base")],
                BTreeMap::from([("width_mm".into(), mm(80.)), ("depth_mm".into(), mm(40.))]),
            )
            .unwrap();
        let body = history
            .push(
                FeatureKind::Extrude,
                vec![Reference::new(sketch, "face", "profile")],
                BTreeMap::from([("height_mm".into(), mm(8.))]),
            )
            .unwrap();
        let by_hand = (3200. - (4. - PI) * 16.) * 8. - (76. * 36. - (4. - PI) * 4.) * 6.;
        let mut rounds_first = history.clone();
        for edge in ["left-front", "left-back", "right-front", "right-back"] {
            rounds_first
                .push(
                    FeatureKind::Fillet,
                    vec![Reference::new(body, "edge", edge)],
                    BTreeMap::from([("radius_mm".into(), mm(4.))]),
                )
                .unwrap();
        }
        rounds_first
            .push(
                FeatureKind::Shell,
                vec![Reference::new(body, "face", "top")],
                BTreeMap::from([("thickness_mm".into(), mm(2.))]),
            )
            .unwrap();
        let mut pocket_first = history.clone();
        pocket_first
            .push(
                FeatureKind::Shell,
                vec![Reference::new(body, "face", "top")],
                BTreeMap::from([("thickness_mm".into(), mm(2.))]),
            )
            .unwrap();
        for edge in ["left-front", "left-back", "right-front", "right-back"] {
            pocket_first
                .push(
                    FeatureKind::Fillet,
                    vec![Reference::new(body, "edge", edge)],
                    BTreeMap::from([("radius_mm".into(), mm(4.))]),
                )
                .unwrap();
        }
        for (label, part) in [("rounds first", rounds_first), ("pocket first", pocket_first)] {
            let volume = rebuild(&part).unwrap().solid.volume_mm3;
            assert!((volume - by_hand).abs() <= 0.01, "{label}: {volume} against {by_hand}");
        }
    }

    #[test]
    fn a_value_without_a_unit_is_refused() {
        assert!(matches!(
            Parameter::new(8., "", "8"),
            Err(Error::NoUnit { .. })
        ));
        assert!(matches!(
            Parameter::new(8., "mm", "8.5"),
            Err(Error::Precision { .. })
        ));
    }
}
