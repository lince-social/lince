//! The reusable ordered feature history of a native part (Ailuros 04, Package.lingua
//! `mechanical/`). Nothing here knows the bracket fixture: a history is a list of features, each
//! naming its parameters *with their units* and referring to faces and edges by persistent
//! reference.
//!
//! - **Order is the design.** [`rebuild`] evaluates [`History::features`] in order. A feature
//!   whose inputs no longer resolve fails with the features that depend on it ([`Failure`]), so a
//!   failed constraint and its dependent mounts are previewed *before* the change is accepted.
//! - **References, never indices.** A [`Reference`] is the producing feature, a role and a tag.
//!   An index into a tessellation cannot identify a face across a rebuild; a reference can.
//! - **Repair is explicit.** [`remove_reference`] never guesses: it returns the choices
//!   ([`RepairChoice`]) for every dependent, or says why no repair exists. Identities are
//!   assigned once and never reused, so undo (restoring a snapshot) recovers the original
//!   [`FeatureId`]s byte for byte.
//! - **Named dimensions drive features.** A feature parameter whose text names a key of
//!   [`History::parameters`] takes that dimension's value, and its unit must match. [`Built`]
//!   records which features each dimension drove, so a hole can be followed back to the
//!   dimension that put it there.
//! - **On disk** ([`to_json`], [`from_json`]): schema `ailuros.features/1`, the schema the
//!   project's `mechanical-features` family registers and the blank part seed writes, so the one
//!   document under `mechanical/` is both the seed and the history. Unknown fields are refused,
//!   every parameter carries its unit and the authored text is kept verbatim, so a no-op round
//!   trip is byte-identical and the original precision survives. The earlier
//!   `lince.cad-history/1` encoding of the same fields is still read.
//! - **Order, suppression and insertion are previewed.** A feature whose input comes from a
//!   suppressed feature, from one later in the order or from no feature fails by saying which
//!   ([`Failure`]), so moving, suppressing or inserting a feature previews every reference it
//!   breaks before anything is accepted.
//! - **Unaffected results are reused** ([`Rebuilds`]): each feature's result is a checkpoint of a
//!   bounded [`crate::cad_history::Cache`], keyed by the chain of features before it and by
//!   everything the feature reads, so an edit evaluates from the first feature it affects.
//! - **Faces a later feature split are the builder's to choose.** Every planar face a live feature
//!   or the assembly datum refers to is watched ([`Built::program`]'s `faces`): the kernel
//!   answers what it became — the same face, several descendants, or nothing — and the builder's
//!   choice among descendants is journaled in [`History::choices`], saved with the features and
//!   taken back by the project's Undo like any other change.
//! - **A part in progress** ([`evaluate`]): a part that has planes and a sketch but no body yet
//!   is valid and publishes its references; [`rebuild`] is the same evaluation that also requires
//!   the body, for every consumer that needs a solid.
//!
//! Lengths are millimetres, angles degrees, counts dimensionless (`1`). The part's own frame is
//! centred on the extruded profile with the base plane at its plane's offset;
//! [`History::placement`] holds one local datum at an assembly coordinate.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::sketch::{Analysis, Drawing, SNAP_MM};
use super::solid::{self, Axis, BooleanOp, FaceWatch, Frame, Program, Region, Segment, Step};
use crate::cad_history::{Cache, Product};
use crate::sheet_metal::{Bend, Sheet, Stock};

/// The versioned encoding of a feature history under `mechanical/`: the schema the project
/// registers for its `mechanical-features` family, so a part this crate writes stays writable.
pub const SCHEMA: &str = "ailuros.features/1";
/// The earlier encoding of the same fields, read and never written.
pub const EARLIER_SCHEMA: &str = "lince.cad-history/1";
/// The most features one history may hold.
pub const MAX_FEATURES: usize = 4096;
/// The most copies one pattern may place.
pub const MAX_COPIES: u32 = 64;

/// The roles a [`Reference`] may name. A role outside this list is refused on read, so a saved
/// reference can never mean something the rebuild does not understand.
pub const ROLES: [&str; 5] = ["plane", "face", "edge", "axis", "body"];

/// The role of `text`, when it is one this crate knows.
pub fn role(text: &str) -> Option<&'static str> {
    ROLES.into_iter().find(|r| *r == text)
}

/// The identity of one feature. Assigned once by [`History::push`] and never reused, so undo
/// recovers the original identities and a repair can never alias a feature that was suppressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FeatureId(pub u32);

impl fmt::Display for FeatureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "feature {}", self.0)
    }
}

/// A value with its unit. The authored `text` is preserved on disk exactly as it was typed, so
/// `80` never becomes `80.0` and `0.010` keeps the precision the designer stated.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub value: f64,
    pub unit: String,
    pub text: String,
}

impl Parameter {
    /// A literal: `text` must be the number `value` was authored as.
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

    /// A parameter as a builder types it into a field expecting `unit`: a number (`80`), a number
    /// with that unit (`80 mm`, `80mm`), or the name of a dimension of
    /// [`History::parameters`] that drives it (`width_mm`). The number's text is kept exactly as
    /// typed, so `0.010` keeps its precision. A number in another unit is refused rather than
    /// converted: `8 cm` in a millimetre field is [`Error::Unit`].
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
            // Not a number at all: the name of a dimension, letters, digits and underscores,
            // starting with a letter.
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

    /// A literal formatted from `value` itself.
    pub fn of(value: f64, unit: &str) -> Result<Parameter, Error> {
        let text = format!("{value}");
        Parameter::new(value, unit, &text)
    }

    /// A parameter driven by the named dimension of [`History::parameters`]. Its value is only
    /// the last one resolved; the name is what is saved.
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

    /// The dimension this parameter is driven by, when it is driven by one.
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

/// A persistent face, edge, plane or axis reference: the feature that produced it, its role and
/// its tag. An index into a tessellation cannot identify a face across a rebuild.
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

/// What a feature does. Each kind documents the inputs it consumes, the parameters it names and
/// the references it publishes; [`rebuild`] refuses anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FeatureKind {
    /// A datum plane parallel to the part's base, `offset_mm` (optional, default 0) above it.
    /// The offset is measured from the part's base plane z = 0, never from another plane, so the
    /// order of planes in the list cannot move one. Publishes `plane:base`.
    Plane,
    /// A rectangular profile on a plane. `width_mm`, `depth_mm`. Publishes `face:profile` and
    /// `edge:left`, `edge:right`, `edge:front`, `edge:back`.
    Sketch,
    /// An extrusion of a profile. `height_mm`, and `top_scale` (optional, default 1, unit `1`):
    /// the body's horizontal sections scale about the part's axis linearly from 1 at its base to
    /// `top_scale` at its top, and every later feature — holes, the pocket, rounds and chamfers —
    /// follows the same taper. Publishes the six faces (`bottom`, `top`, `left`, `right`,
    /// `front`, `back`) and the four vertical edges (`left-front`, `left-back`, `right-front`,
    /// `right-back`).
    Extrude,
    /// A through rectangular opening in a face. `width_mm`, `depth_mm`, `x_mm`, `y_mm`.
    /// Publishes `face:cut`.
    Cut,
    /// A round hole in a face. `diameter_mm`, `x_mm`, `y_mm`, `depth_mm` (optional: through).
    /// Publishes `face:bore` and `edge:bore-mouth`.
    Hole,
    /// A round on one vertical edge. `radius_mm`. Publishes `face:fillet`.
    Fillet,
    /// A chamfer on one vertical edge. `distance_mm`. Publishes `face:chamfer`.
    Chamfer,
    /// A pocket leaving walls and a floor, open at the top face. `thickness_mm`. Publishes
    /// `face:wall` and `face:floor`.
    Shell,
    /// A linear pattern of a hole. `count`, `spacing_mm`, `direction_deg` (optional).
    /// Publishes `face:bore-1` … `face:bore-(count−1)`.
    Pattern,
    /// A mirror of a hole about a plane normal to x. `plane_x_mm` (optional).
    /// Publishes `face:bore-mirror`.
    Mirror,
    /// A constrained drawing of lines, arcs and circles on a plane ([`super::sketch`]), held in
    /// [`History::drawings`] under this feature's identity. No parameters of its own: its
    /// distances, radii and angles may name the part's dimensions. Fails while its constraints
    /// conflict; publishes `edge:e1`, `edge:e2`, … for its curves, and `face:profile` for the
    /// closed outline they make ([`super::solid::region_of`]), which an extrusion or a
    /// revolution takes as its profile.
    Drawing,
    /// A named datum plane through (`x_mm`, `y_mm`, `z_mm`), tilted `tilt_deg` about the part's x
    /// axis and turned `turn_deg` about its z axis ([`super::solid::Frame::rotated`]); every
    /// parameter is optional and 0 by default. Publishes `plane:base`.
    DatumPlane,
    /// A named datum axis through (`x_mm`, `y_mm`, `z_mm`) along the part's z axis tilted and
    /// turned as a datum plane's normal is. Publishes `axis:base`.
    DatumAxis,
    /// A drawing's profile turned `angle_deg` (optional, 360 by default) about a datum axis lying
    /// in the drawing's plane, or about one of the drawing's own lines (`edge:eN`). The profile
    /// must lie on one side of the axis. Publishes `body:solid`, `face:side-eN` for each curve of
    /// the profile and, below a full turn, `face:start` and `face:end`.
    Revolve,
    /// Two bodies (`body:solid` inputs, target then tool) made one. Both are consumed; publishes
    /// `body:solid`.
    Union,
    /// The tool body taken from the target body; both consumed. Publishes `body:solid`.
    Subtract,
    /// What the two bodies share; both consumed. Publishes `body:solid`.
    Intersect,
    /// A section of every body by a plane, `offset_mm` (optional) along its normal. Publishes
    /// `face:section`.
    Section,
    /// A sheet-metal strip on a plane: its stock (`thickness_mm`, `width_mm`, `k_factor`) and its
    /// first flange `length_mm`, drawn in the plane from its origin along its x axis and extruded
    /// across the width along its normal. Publishes `body:solid`, `face:flange-1` and
    /// `edge:end`.
    Sheet,
    /// A bend and a flange added at a sheet's free end (`edge:end`): the bend's inside
    /// `radius_mm` and `angle_deg` (positive turns towards the sheet's +y side), then a straight
    /// `length_mm`. The folded strip and its flat pattern both follow from the sheet's stock and
    /// its flanges ([`crate::sheet_metal::Sheet`]). Publishes `face:bend`, `face:flange` and
    /// `edge:end`.
    Flange,
    /// A foreign solid read from a STEP file under `mechanical/imports/`, held in
    /// [`History::imports`] under this feature's identity with the file's SHA-256: a base body
    /// later features drill, round, shell and combine like any other. No inputs and no parameters.
    /// Publishes `body:solid`, `face:f1`, `face:f2`, … for its planar faces (each with a frame:
    /// the part's x axis laid on the plane, the normal out of the solid), `face:c1`, … and
    /// `axis:c1`, … for its cylinders, and `edge:e1`, … for its edges.
    Import,
}

/// Every kind a part may hold, in the order the editor lists them.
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

    /// Every parameter this kind reads, with the one unit [`rebuild`] accepts for it, in the order
    /// a feature list shows them. A name outside this list is never read, so an editor refuses it
    /// rather than saving a dimension that drives nothing.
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

    /// The parameter `name` names on this kind, with its unit. A builder may leave the unit suffix
    /// off (`width` for `width_mm`); any other spelling is not a parameter of this kind.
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

/// One feature of the ordered list.
#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub id: FeatureId,
    pub kind: FeatureKind,
    pub inputs: Vec<Reference>,
    pub parameters: BTreeMap<String, Parameter>,
    pub suppressed: bool,
}

/// Where the part is held in the assembly: one local datum reference pinned to an assembly
/// coordinate. Widening a plate whose left face is its datum moves the opposite face; the datum
/// itself never moves.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub datum: Reference,
    pub at_mm: [f64; 3],
}

/// An ordered feature list: each feature names its parameters with their units and refers to
/// faces and edges by persistent reference, never by index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// The part's name as its document states it, kept through every rewrite. A blank part seed
    /// carries one; a history built in code may have none.
    pub name: Option<String>,
    pub features: Vec<Feature>,
    pub parameters: BTreeMap<String, Parameter>,
    /// The one datum held in the assembly frame, when the part is placed.
    pub placement: Option<Placement>,
    /// References a later edit consumed. A dependent of a removed reference must be repaired
    /// before the next rebuild: the rebuild fails rather than guessing another face.
    pub removed: BTreeSet<Reference>,
    /// The geometry and constraints of each drawing feature, by its identity.
    pub drawings: BTreeMap<FeatureId, super::sketch::Drawing>,
    /// The names a builder gave features: a datum, a body, a section or a sheet. A name is
    /// lower-case letters, digits and dashes starting with a letter ([`valid_name`]), and names
    /// one feature only. References stay by identity, so renaming moves nothing.
    pub names: BTreeMap<FeatureId, String>,
    /// The builder's choice for each face reference a later feature split: a point, in the part's
    /// frame, on the descendant chosen. While the point still lies on the face as made, the
    /// reference's anchor is that point and the kernel reports which descendant holds it.
    pub choices: BTreeMap<Reference, [f64; 3]>,
    /// The solid each import feature read, by its identity: the file, its version and every
    /// face, axis and edge it publishes ([`super::exchange::Imported`]). Importing a new version
    /// of the file replaces the record under the same identity, so later features stay on it.
    pub imports: BTreeMap<FeatureId, super::exchange::Imported>,
}

/// Whether `name` may name a feature: 1 to 32 lower-case letters, digits and dashes, starting with
/// a letter, so it can never be read as a feature number.
pub fn valid_name(name: &str) -> bool {
    name.len() <= 32
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl History {
    /// Appends a feature and returns its fresh identity. Identities count up from the highest
    /// ever issued, so a suppressed or repaired feature never has its identity reused.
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

    /// The next identity this history would issue.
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

    /// The feature a builder named `name`.
    pub fn named(&self, name: &str) -> Option<FeatureId> {
        self.names
            .iter()
            .find(|(_, n)| n.as_str() == name)
            .map(|(id, _)| *id)
    }

    /// A feature as a builder reads it: its name and number, or its number.
    pub fn label(&self, id: FeatureId) -> String {
        match self.names.get(&id) {
            Some(name) => format!("{name} ({})", id.0),
            None => format!("feature {}", id.0),
        }
    }

    pub fn feature_mut(&mut self, id: FeatureId) -> Option<&mut Feature> {
        self.features.iter_mut().find(|f| f.id == id)
    }

    /// Every live feature that depends on `id`, directly or through another feature.
    pub fn dependents(&self, id: FeatureId) -> Vec<FeatureId> {
        let mut reached = BTreeSet::from([id]);
        let mut found = BTreeSet::new();
        // One pass per feature is enough for a list, but the features are not required to be
        // ordered by identity, so repeat until nothing more is reached.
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

    /// The versioned `mechanical/` encoding of this history.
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

    /// The revision of this history: the BLAKE3 of its encoding, in hexadecimal. Every accepted
    /// edit changes it, so an export stamped with it stands only for the part it was made from.
    pub fn revision(&self) -> String {
        super::exchange::hex(blake3::hash(&self.to_json()).as_bytes())
    }
}

/// The package directory a part's feature history is saved in.
pub const MECHANICAL: &str = "mechanical";

/// Where the history of part `name` lives in the project package at `root`:
/// `mechanical/<name>.json`. A name is lower-case letters, digits and dashes, so a saved part can
/// never land outside `mechanical/`.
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
    /// Saves this history as `mechanical/<name>.json` under the package at `root`, written beside
    /// its final name and renamed over it, so a reader never meets half a part. Returns where it
    /// went.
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

    /// The history saved as `mechanical/<name>.json` under the package at `root`, read exactly as
    /// [`from_json`] reads it.
    pub fn open(root: &std::path::Path, name: &str) -> Result<History, Error> {
        let target = path(root, name)?;
        let bytes = std::fs::read(&target).map_err(|reason| Error::File {
            path: target.display().to_string(),
            reason: reason.to_string(),
        })?;
        from_json(&bytes)
    }
}

/// Reads a `mechanical/` history. An unknown field, schema, role or kind is refused by name.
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

/// Why a history, a parameter or a reference cannot be read or used. Every variant names the
/// object at fault.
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
    /// A value with no unit is refused: `80` alone is not a dimension.
    NoUnit {
        text: String,
    },
    /// The authored text does not parse as a number and does not name a dimension.
    Unparsed {
        text: String,
    },
    /// A number typed in another unit than the one the parameter is read in. It is refused, never
    /// converted, so the authored text and the saved value can never disagree.
    Unit {
        text: String,
        expected: String,
    },
    /// The authored text and the value disagree: the original precision would be lost.
    Precision {
        text: String,
        value: f64,
        parsed: f64,
    },
    TooManyFeatures {
        limit: usize,
    },
    /// A repair named a feature or reference this history does not hold.
    Unknown {
        what: String,
    },
    /// A saved history could not be read or written, or its name would leave `mechanical/`.
    File {
        path: String,
        reason: String,
    },
    /// An editor's change that this part cannot take as it stands, with what to do instead.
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

/// A feature that could not be evaluated, with the features that depend on it. A rebuild returns
/// every independent failure at once so the designer sees the dependent mounts before accepting
/// the change.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub feature: FeatureId,
    pub reason: String,
    pub dependents: Vec<FeatureId>,
}

/// One way to repair a dependent of a removed reference.
#[derive(Clone, Debug, PartialEq)]
pub enum RepairChoice {
    /// Point the dependent at another live reference of the same role.
    Retarget {
        feature: FeatureId,
        from: Reference,
        to: Reference,
    },
    /// Keep the dependent, its identity and its parameters, but leave it out of the rebuild.
    Suppress { feature: FeatureId },
}

impl RepairChoice {
    pub fn feature(&self) -> FeatureId {
        match self {
            Self::Retarget { feature, .. } | Self::Suppress { feature } => *feature,
        }
    }
}

/// What removing a reference requires. Removal is never silent: either the designer picks, or the
/// removal is refused with the reason.
#[derive(Clone, Debug, PartialEq)]
pub enum Repair {
    Choices(Vec<RepairChoice>),
    Impossible(String),
}

/// Removes a referenced face or edge. The reference is recorded as consumed and the choices every
/// dependent needs are returned; nothing is retargeted or suppressed until [`apply`] is called,
/// and no identity is renumbered, so restoring a snapshot recovers the history exactly.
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
    // With no dependent at all the removal still has to be recorded, and the empty choice list
    // says so: the reference is gone, and no feature had to be repaired.
    Repair::Choices(choices)
}

/// Applies one repair choice. The feature keeps its identity either way.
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

/// A round hole of the evaluated solid. On a tapered body its diameter is the one at the base
/// plane; the hole widens with the taper.
#[derive(Clone, Debug, PartialEq)]
pub struct Bore {
    pub reference: Reference,
    pub centre_mm: [f64; 2],
    pub diameter_mm: f64,
    pub depth_mm: f64,
}

/// The evaluated plain plate in the part's own frame: the closed form of a part that is one
/// rectangular sketch extruded and finished by the plate's own features. Empty for any other part,
/// whose geometry a kernel evaluates from [`Built::program`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solid {
    /// `[[x0, x1], [y0, y1], [z0, z1]]`, millimetres: the body's bounding box.
    pub extent_mm: [[f64; 2]; 3],
    pub holes: Vec<Bore>,
    pub volume_mm3: f64,
    /// The extrusion's `top_scale` when it is not 1: the body is tapered, not a prism.
    pub taper: Option<f64>,
}

/// What a rebuild produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    /// The features evaluated, in order.
    pub order: Vec<FeatureId>,
    pub suppressed: Vec<FeatureId>,
    /// Every reference the live features publish.
    pub references: BTreeSet<Reference>,
    /// One representative point per reference, in the part's frame.
    pub anchors: BTreeMap<Reference, [f64; 3]>,
    /// Each feature's parameters as resolved, keyed `<feature>/<name>`.
    pub resolved: BTreeMap<String, Parameter>,
    /// Which features each named dimension drove.
    pub driven: BTreeMap<String, BTreeSet<FeatureId>>,
    pub solid: Solid,
    /// Part frame to assembly frame, from [`History::placement`].
    pub offset_mm: [f64; 3],
    /// Every plane a live feature publishes (datum planes, a body's flat caps, sections), with
    /// its axes; a cap's normal points out of its body.
    pub frames: BTreeMap<Reference, Frame>,
    /// Every datum axis a live feature publishes.
    pub axes: BTreeMap<Reference, Axis>,
    /// The bodies the part holds after its last feature, by the feature that made each: several
    /// when nothing combined them.
    pub bodies: BTreeSet<FeatureId>,
    /// The body each feature that made or changed a body belongs to, as it was made.
    pub body_of: BTreeMap<FeatureId, FeatureId>,
    /// Each consumed body and the Boolean that consumed it.
    pub merged_into: BTreeMap<FeatureId, FeatureId>,
    /// Every round hole drilled, with its diameter, mm: the plate's and any other body's.
    pub drilled: BTreeMap<Reference, f64>,
    /// Each sheet's stock, flanges and bends, by its sheet feature: the one statement its folded
    /// body and its flat drawing both follow.
    pub sheets: BTreeMap<FeatureId, Sheet>,
    /// The section features, in order.
    pub sections: Vec<FeatureId>,
    /// Every live feature lowered into kernel-neutral geometry, in order: what a kernel
    /// evaluates ([`super::solid::METHOD`]).
    pub program: Program,
    /// Each planar face's outline as its feature made it, in the coordinates of its frame in
    /// [`Built::frames`]: what a split's descendants are found inside.
    pub outlines: BTreeMap<Reference, Region>,
    /// The journaled choices whose point no longer lies on its face as made: each must be chosen
    /// again, and its reference keeps its own anchor meanwhile.
    pub stale_choices: Vec<Reference>,
}

impl Built {
    /// `local` in the assembly frame.
    pub fn assembly_mm(&self, local: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| local[i] + self.offset_mm[i])
    }

    /// `assembly` in the part's frame.
    pub fn local_mm(&self, assembly: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| assembly[i] - self.offset_mm[i])
    }

    /// The representative point of `reference` in the part's frame.
    pub fn anchor_mm(&self, reference: &Reference) -> Option<[f64; 3]> {
        self.anchors.get(reference).copied()
    }

    /// The hole published as `reference`.
    pub fn bore(&self, reference: &Reference) -> Option<&Bore> {
        self.solid.holes.iter().find(|h| h.reference == *reference)
    }

    /// Whether the features built a body: `false` for a part in progress read by [`evaluate`].
    pub fn has_body(&self) -> bool {
        !self.bodies.is_empty()
    }

    /// The body `feature` belongs to now: the body it made or changed, followed through every
    /// Boolean that consumed it since.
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

/// The key a body made by `id` carries in a [`Program`].
pub fn body_key(id: FeatureId) -> String {
    id.0.to_string()
}

/// A one-line description of a rebuild's failures, for a preview.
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
    /// The plain plate's body while nothing has combined it with another: the features on it
    /// keep their closed form.
    plate: Option<FeatureId>,
    /// The plane the rectangular sketch lies on.
    sketch_frame: Frame,
    /// Each drawing's plane, geometry and solution, for the profiles taken from it.
    drawings: BTreeMap<FeatureId, (Frame, Drawing, Analysis)>,
    /// Every round hole of any body, for its patterns and mirrors.
    bores: BTreeMap<Reference, Drilled>,
    /// Each sheet: its plane, its strip so far, the program step that holds its body, and the
    /// feature whose `edge:end` is its free end.
    sheets: BTreeMap<FeatureId, (Frame, Sheet, usize, FeatureId)>,
    /// A point inside each edge a body publishes, for a kernel to find the edge by.
    edge_points: BTreeMap<Reference, [f64; 3]>,
    /// The program step that holds the plate's body, and the one that holds its pocket's tool.
    plate_step: usize,
    pocket_step: Option<usize>,
    /// The finish on each of the plate's vertical edges, in [`VERTICAL`] order.
    corners: [Option<(FeatureKind, f64)>; 4],
    /// The height of the plane the profile was sketched on: where an extrusion starts.
    profile_z: f64,
    profile: Option<[f64; 2]>,
    extent: Option<[[f64; 2]; 3]>,
    volume: f64,
    holes: Vec<Bore>,
    /// The z interval each hole of `holes` occupies, in the same order.
    hole_spans: Vec<[f64; 2]>,
    shell: Option<f64>,
    /// The section scale at the body's top relative to its base; 1 for a prism.
    taper: f64,
    /// Each vertical-edge finish so far, its kind and size: they shape the pocket's corners.
    finishes: Vec<(FeatureKind, f64)>,
}

/// Evaluates the ordered features. On failure every independent failure is returned with the
/// features that depend on it, and no partial solid is published.
pub fn rebuild(history: &History) -> Result<Built, Vec<Failure>> {
    build(history, true)
}

/// Evaluates the ordered features of a part that may still be in progress: planes and a sketch
/// with no extrusion yet are valid, publish their references and leave [`Built::solid`] empty
/// ([`Built::has_body`] is `false`). Every feature that exists is checked exactly as [`rebuild`]
/// checks it, so a failed constraint is reported the same way whether or not a body exists yet.
pub fn evaluate(history: &History) -> Result<Built, Vec<Failure>> {
    build(history, false)
}

/// Why `input` is not published when a feature reads it: its feature is missing, suppressed,
/// later in the order, or does not publish that reference.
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

/// How much of the last [`Rebuilds`] evaluation was new work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reuse {
    /// The features evaluated afresh, from the first one the change affected.
    pub evaluated: usize,
    /// The features in the history; the rest came from checkpoints.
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

/// Rebuilds that reuse unaffected results. Each feature's stage is a checkpoint of a bounded
/// [`Cache`], keyed by the chain of the features before it and by everything the feature reads:
/// itself, the features and removals its inputs name, the dimensions it is driven by, and for a
/// drawing its geometry and every dimension. An edit therefore evaluates from the first feature
/// it affects; a change to a later feature, or none at all, reuses every stage before it. The
/// answer is the one [`evaluate`] and [`rebuild`] give.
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
    /// The most bytes the checkpoints may hold.
    pub const LIMIT_BYTES: usize = 64 << 20;
    /// The chain's source: this crate's rebuild, versioned.
    const SOURCE: [u8; 32] = *b"lince ailuros.features/1 rebuild";

    pub fn new() -> Rebuilds {
        Rebuilds {
            cache: Cache::new(Rebuilds::LIMIT_BYTES, 1),
            last: Reuse::default(),
        }
    }

    /// [`evaluate`], reusing every checkpoint the history still matches.
    pub fn evaluate(&mut self, history: &History) -> Result<Built, Vec<Failure>> {
        self.run(history, false)
    }

    /// [`rebuild`], reusing every checkpoint the history still matches.
    pub fn rebuild(&mut self, history: &History) -> Result<Built, Vec<Failure>> {
        self.run(history, true)
    }

    /// What the last evaluation evaluated afresh.
    pub fn last(&self) -> Reuse {
        self.last
    }

    /// The checkpoints held and the bytes they are counted as.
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
            // Only a malformed key or too many features end here: evaluate in full instead.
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

/// Everything the stage after feature `index` depends on besides the stages before it, with the
/// index first so the rebuild finds the feature.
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

/// The rebuild so far: what [`build`] carries from one feature to the next, and what a
/// [`Rebuilds`] checkpoint keeps. Failures carry no dependents here: those depend on the features
/// after, which a checkpoint must not read.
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
            hole_spans: Vec::new(),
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

    /// The stage after `feature`, the next in order.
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
            // Already reported as a dependent of the feature that failed.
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

    /// What a checkpoint is counted as holding, bytes: an estimate from what it retains.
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
    // A removed face or edge is gone from the rebuilt part: a study or mate that still names it
    // sees an unresolved reference, never a silently reused neighbour.
    for reference in &history.removed {
        built.references.remove(reference);
        built.anchors.remove(reference);
    }
    watch_faces(history, built);
    let has_body = !built.bodies.is_empty();
    // The plate's closed form describes the part only while the plate is a body of its own.
    let plate_alone = state.plate.is_some() && built.bodies.len() == 1;
    match state.extent.filter(|_| plate_alone) {
        Some(extent) => {
            // The base footprint is what every feature was checked against; a widening taper
            // makes the top the larger section.
            let grow = state.taper.max(1.);
            built.solid = Solid {
                extent_mm: [
                    [extent[0][0] * grow, extent[0][1] * grow],
                    [extent[1][0] * grow, extent[1][1] * grow],
                    extent[2],
                ],
                holes: state.holes,
                volume_mm3: state.volume,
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

/// Every planar face a live feature or the assembly datum names, and every face a choice was
/// journaled for, watched through the kernel ([`Program::faces`]). A choice whose point still lies
/// on its face as made becomes that reference's anchor; any other is listed as stale.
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

/// Whether `at`, in the part's frame, lies on the plane of `frame` within the program's
/// tolerance and inside `region` there.
pub fn on_face(frame: &Frame, region: &Region, at: [f64; 3]) -> bool {
    let d = [0, 1, 2].map(|k| at[k] - frame.origin[k]);
    let dot = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
    dot(frame.normal).abs() <= solid::TOLERANCE_MM && region.contains([dot(frame.x), dot(frame.y)])
}

/// The plate's vertical edges, counter-clockwise from its front left corner seen from above.
const VERTICAL: [&str; 4] = ["left-front", "right-front", "right-back", "left-back"];

/// A round hole of any body: its face's frame, its centre in that frame, its size.
#[derive(Clone)]
struct Drilled {
    frame: Frame,
    centre: [f64; 2],
    diameter: f64,
    /// `None` drills through.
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
    // A finish on a body other than the plain plate, or on the plate once a Boolean combined it,
    // has no closed form here: it is checked and lowered for the kernel alone.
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
            // A reference's representative point is the point of it nearest the part's origin
            // plane: the base of a side face or a vertical edge, the centre of a cap. Holding a
            // side face as the assembly datum therefore holds one coordinate, not the height.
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
            // The kernel's plate: the same prism or frustum, its caps with the part's own axes.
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
            // Each cap's outline as made: the profile, scaled at the top by the taper.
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
            for hole in &state.holes {
                let near = [
                    (hole.centre_mm[0] - x).abs() - width / 2.,
                    (hole.centre_mm[1] - y).abs() - depth / 2.,
                ];
                if near[0].max(0.).hypot(near[1].max(0.)) < hole.diameter_mm / 2. {
                    return Err(format!("the opening meets the hole {}", hole.reference));
                }
            }
            let height = extent[2][1] - extent[2][0];
            state.volume -= width * depth * height;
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
            // The outer corner goes over the whole height. Under a pocket the wall follows the
            // finish, so the pocket's inner corner is the finish offset by the wall: that much of
            // the pocket's sharp corner is wall again.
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
            // The pocket removes everything above the floor inside the walls, except what a hole
            // already took from there: the two features must not count the same material twice.
            let mut already = 0.;
            for (hole, span) in state.holes.iter().zip(&state.hole_spans) {
                match pocket_overlap(extent, thickness, hole.centre_mm, hole.diameter_mm / 2.) {
                    Some(true) => {
                        let floor = extent[2][0] + thickness;
                        already += PI
                            * (hole.diameter_mm / 2.).powi(2)
                            * sweep(state, span[0].max(floor), span[1]);
                    }
                    Some(false) => (),
                    None => {
                        return Err(format!(
                            "the pocket's wall crosses the hole {}",
                            hole.reference
                        ));
                    }
                }
            }
            let (ix, iy) = (sx - 2. * thickness, sy - 2. * thickness);
            // The pocket's corners follow the finishes already on the outer corners.
            let corners: f64 = state
                .finishes
                .iter()
                .map(|&(kind, size)| corner_area(kind, size, thickness))
                .sum();
            state.shell = Some(thickness);
            let pocket = (ix * iy - corners) * sweep(state, extent[2][0] + thickness, extent[2][1]);
            state.volume -= pocket - already;
            let mid = (extent[2][0] + extent[2][1]) / 2.;
            emit(built, feature, "face", "wall", [ix / 2., 0., mid]);
            emit(
                built,
                feature,
                "face",
                "floor",
                [0., 0., extent[2][0] + thickness],
            );
            // The kernel's pocket: the inner section, offset by the wall and following the taper,
            // taken from the floor to the top.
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
            // Its profile: where an extrusion or a revolution takes it. An outline that does not
            // close is published all the same, and refused by name where it is used.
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
            // A copy starts on the same face as its source.
            let from_top = state.hole_spans[at][1] >= extent[2][1];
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

/// A foreign solid as a base body: published from the record its import kept, and lowered as an
/// import step whose file a kernel reads at the version recorded.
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

/// The plane `reference` publishes, with its axes.
fn plane_frame(built: &Built, reference: &Reference) -> Result<Frame, String> {
    built
        .frames
        .get(reference)
        .copied()
        .ok_or_else(|| format!("{reference} is not a flat face or plane with a position"))
}

/// `p` moved `distance` along the unit `direction`.
fn along(p: [f64; 3], direction: [f64; 3], distance: f64) -> [f64; 3] {
    std::array::from_fn(|i| p[i] + distance * direction[i])
}

/// `p` turned `angle_rad` by the right-hand rule about the axis through `origin` along the unit
/// `axis` (Rodrigues).
fn rotate(p: [f64; 3], origin: [f64; 3], axis: [f64; 3], angle_rad: f64) -> [f64; 3] {
    let v = solid::sub3(p, origin);
    let turned = turn(v, axis, angle_rad);
    std::array::from_fn(|i| origin[i] + turned[i])
}

/// The direction `v` turned `angle_rad` by the right-hand rule about the unit `axis`.
fn turn(v: [f64; 3], axis: [f64; 3], angle_rad: f64) -> [f64; 3] {
    let (sin, cos) = angle_rad.sin_cos();
    let kxv = solid::cross3(axis, v);
    let kv = solid::dot3(axis, v);
    std::array::from_fn(|i| v[i] * cos + kxv[i] * sin + axis[i] * kv * (1. - cos))
}

/// The middle of a folded strip's free end, in its plane: the end cap of [`Sheet::folded`].
fn end_of(sheet: &Sheet, region: &Region) -> [f64; 2] {
    let cap = sheet.flanges.len() + sheet.bends.len();
    region
        .outer
        .segments
        .get(cap)
        .map_or([0., 0.], Segment::midpoint)
}

/// A tool body made on `frame` and taken from `body` at once: the plate's openings and pocket.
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

/// A hole of the plain plate, for the kernel: a drilled cylinder on a prism; on a tapered plate,
/// whose holes widen with its taper, a cone taken from it over the hole's span.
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
    match (state.taper == 1., state.hole_spans.last().copied(), state.extent) {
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

/// Rewrites the plate's lowered body and pocket after a finish: the rectangle with each finished
/// corner rounded or chamfered, and the pocket's section offset by the wall with each corner the
/// finish offset by the wall (a round of `r − t`, a chamfer whose legs shorten by `t (2 − √2)`),
/// both following the taper, so the kernel's plate is the closed form's.
fn reshape_plate(state: &Partial, built: &mut Built) {
    let (Some(plate), Some(extent)) = (state.plate, state.extent) else {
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

/// A rectangle of half sizes `half` centred on the origin, each corner (in [`VERTICAL`] order)
/// rounded or chamfered by its finish's leg (a corner whose leg is not positive stays sharp).
/// Each corner carries its kind, its leg, and the finish's own size.
fn finished_rectangle(half: [f64; 2], corners: [Option<(FeatureKind, f64, f64)>; 4]) -> Region {
    let points = [
        [-half[0], -half[1]],
        [half[0], -half[1]],
        [half[0], half[1]],
        [-half[0], half[1]],
    ];
    // The direction of the edge leaving each corner, counter-clockwise.
    let leaving = [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]];
    let leg = |i: usize| corners[i].map_or(0., |(_, l, _)| l.max(0.));
    let mut segments = Vec::new();
    for i in 0..4 {
        let (a, b) = (leaving[(i + 3) % 4], leaving[i]);
        let c = points[i];
        let s = leg(i);
        let p_in = [c[0] - a[0] * s, c[1] - a[1] * s];
        let p_out = [c[0] + b[0] * s, c[1] + b[1] * s];
        // The straight run from the previous corner's end to this corner's start.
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

/// A drawing's profile extruded: a body of its own.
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

/// A drawing's profile turned about an axis in its plane: a body of its own.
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
    // A centreline drawn beside the outline is left out of it; an outline closed along the axis
    // keeps the line.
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
    // A profile on the axis' left starts moving along the frame's normal.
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

/// A Boolean of two live bodies, target then tool: both consumed, one body made.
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

/// A finish of a body that has no closed form here (any body but the uncombined plain plate):
/// checked, lowered for the kernel and published, each on the body its input belongs to now.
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

/// A round hole of a body with no closed form here: lowered as drilled from its face, published
/// at its mouth, and kept for its patterns and mirrors.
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
    for hole in &state.holes {
        let gap = (hole.centre_mm[0] - centre[0]).hypot(hole.centre_mm[1] - centre[1]);
        if gap <= radius + hole.diameter_mm / 2. {
            return Err(format!(
                "the hole at ({}, {}) mm meets {}",
                centre[0], centre[1], hole.reference
            ));
        }
    }
    // The hole's span: down from the top face or up from the bottom face.
    let span = if from_top {
        [extent[2][1] - depth, extent[2][1]]
    } else {
        [extent[2][0], extent[2][0] + depth]
    };
    // Under a pocket only the floor is left to drill through: the pocket already removed the
    // material above it.
    let mut removed = span;
    if let Some(thickness) = state.shell {
        match pocket_overlap(extent, thickness, centre, radius) {
            Some(true) => {
                removed = [span[0], span[1].min(extent[2][0] + thickness)];
                if removed[1] <= removed[0] {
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
    let bored = PI * radius * radius * sweep(state, removed[0], removed[1]);
    state.volume -= bored;
    state.holes.push(Bore {
        reference: reference.clone(),
        centre_mm: centre,
        diameter_mm: diameter,
        depth_mm: depth,
    });
    state.hole_spans.push(span);
    Ok(())
}

/// ∫ f(z)² dz over [a, b] within the body, f the section scale: 1 at the base, the extrusion's
/// `top_scale` at the top, linear between. A horizontal section of area A swept over [a, b] holds
/// A × this much volume; for a prism it is simply b − a.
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
    if q == 0. {
        return b - a;
    }
    let cube = |z: f64| (1. + q * (z - z0)).powi(3);
    (cube(b) - cube(a)) / (3. * q)
}

/// The section area a vertical-edge finish of `size` removes from a corner, offset inward by
/// `inset` (0 for the outer corner, the wall thickness for a pocket's inner corner): a round of
/// radius r − inset, or a 45° chamfer whose legs shorten by inset × (2 − √2). Nothing once the
/// offset consumes it.
fn corner_area(kind: FeatureKind, size: f64, inset: f64) -> f64 {
    match kind {
        FeatureKind::Fillet => (1. - PI / 4.) * (size - inset).max(0.).powi(2),
        _ => (size - inset * (2. - std::f64::consts::SQRT_2)).max(0.).powi(2) / 2.,
    }
}

/// Whether a circle lies wholly inside a pocket's footprint (`Some(true)`), wholly outside it
/// (`Some(false)`), or across its wall (`None`, which no closed form here covers).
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

/// Resolves a parameter: a driven parameter takes the named dimension's value and its unit must
/// match. The resolution is recorded, so a hole can be followed back to the dimension.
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

/// The Record's carrier plate (Ailuros 04): a rectangular sketch on the base plane, extruded, with
/// one central through bore. `width` is the named dimension `width_mm` drives, so widening the
/// plate is one parameter edit, and the left face is the assembly datum held at x = 0.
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

/// The analytic volume of [`plate`], in mm³: the section less the bore, times the height.
pub fn plate_volume_mm3(width_mm: f64, depth_mm: f64, height_mm: f64, bore_mm: f64) -> f64 {
    (width_mm * depth_mm - PI * (bore_mm / 2.).powi(2)) * height_mm
}

/// The dimensions of a part that is exactly a plain plate with one central through bore: the one
/// family of shapes the kernel trials build natively and measure against a closed form.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlainPlate {
    pub width_mm: f64,
    pub depth_mm: f64,
    pub height_mm: f64,
    pub bore_mm: f64,
}

/// A part read as a [`PlainPlate`], from its rebuilt solid, so named dimensions count as resolved.
///
/// Refused, with the reason, for a part whose features fail, for any live feature other than
/// planes, one sketch, one extrusion and one hole (a cut, fillet, chamfer, shell, pattern or
/// mirror has no closed form in the trials), and for a blind hole or one off the part's axis by
/// more than 04's 0.001 mm length limit.
pub fn plain_plate(history: &History) -> Result<PlainPlate, Error> {
    let refuse = |reason: String| Error::Refused { reason };
    let mut counts = BTreeMap::new();
    for feature in history.features.iter().filter(|f| !f.suppressed) {
        match feature.kind {
            // A drawing changes no solid.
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

/// A length for a message, without float noise.
fn number_text(value: f64) -> String {
    let rounded = (value * 1e6).round() / 1e6;
    format!("{rounded}")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireHistory {
    schema: String,
    /// Absent when the history has no name; a blank seed always states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// A blank seed states only its schema, its name and an empty feature list: a missing
    /// parameter table, placement or removal list reads as empty.
    #[serde(default)]
    parameters: BTreeMap<String, WireParameter>,
    #[serde(default)]
    placement: Option<WirePlacement>,
    #[serde(default)]
    removed: Vec<WireReference>,
    features: Vec<WireFeature>,
    /// Absent when the part has no drawing, so a part without one keeps its bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    drawings: BTreeMap<u32, WireDrawing>,
    /// Absent when no feature is named, so a part without names keeps its bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    names: BTreeMap<u32, String>,
    /// Absent when no split face was chosen, so a part without choices keeps its bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    choices: Vec<WireChoice>,
    /// Absent when nothing was imported, so a part without imports keeps its bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    imports: BTreeMap<u32, super::exchange::Imported>,
}

/// One journaled choice among a split face's descendants.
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
    /// Each constraint as the editor shows it (`distance p1 p2 = 80 mm`), read back exactly.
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

    /// Ailuros 04 box 2: a builder's own part qualifies kernels only when it is the shape the
    /// trials build, and is refused by name otherwise.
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
        // The width is the named dimension, so the plate follows it.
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
        // By hand: an 80 × 40 mm section less a Ø10 bore, scaled linearly to 1.1 over 8 mm, holds
        // (3200 − 25π) × ∫₀⁸ (1 + 0.1 z / 8)² dz = (3200 − 25π) × 8 × (1.1³ − 1) / 0.3 mm³.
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
        // The top is the wider section: 80 × 1.1 = 88 mm across.
        let [x0, x1] = built.solid.extent_mm[0];
        assert!((x0 + 44.).abs() < 1e-9 && (x1 - 44.).abs() < 1e-9);
        assert!(plain_plate(&history).is_err());
        // A unit other than the ratio's own is refused, as is a hole off the axis.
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
    fn a_round_under_a_pocket_rounds_the_pocket_corner_by_the_wall_less() {
        // By hand: 80 × 40 × 8 with a 2 mm pocket wall and floor and 4 mm rounds on the four
        // vertical edges. The outer section loses (4 − π) × 4² per height; the pocket's corners
        // are rounds of 4 − 2 = 2 mm, so the pocket is (76 × 36 − (4 − π) × 2²) × 6 mm³.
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
