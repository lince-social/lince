//! The project's materials and their assignments (Ailuros 06, "Start a **Material** from a
//! supplier property, a measurement or a specimen. Assign a revision to a region from 04. Enter
//! units, valid temperature range and uncertainty before accepting a value. Show the effect of a
//! substitute on the selected part and offer to keep the old assignment.").
//!
//! - **One document.** `materials/library.json`, schema [`SCHEMA`]: every material by id, each
//!   with its immutable revisions in the `lince.material/1` encoding
//!   ([`MaterialRevision::to_json`]), and every region's assignment of one revision. A
//!   no-op read and write is byte-identical.
//! - **Started from evidence.** [`Change::Start`] takes a first revision whose every property has
//!   its unit, valid temperature range and uncertainty ([`Property::validate`]) and names its
//!   source: a supplier's reference, a measurement or a specimen run ([`Source`]).
//! - **A region from 04.** A region is a part's feature history, `mechanical/<part>.json`.
//!   [`Change::Assign`] pins one revision of one material to it; an assignment never names a
//!   revision the document does not hold.
//! - **A substitute is shown before it is taken.** [`effect`] states what replacing the assigned
//!   revision does to the selected part: its mass from the part's volume and each property, old
//!   and new, at the operating temperature, or why one is unavailable. Nothing changes until the
//!   assignment is accepted; keeping the old one is the default.
//! - **Revisions are added, never rewritten.** [`Change::Revise`] adds a new revision to a
//!   material the document holds, checked as a first one is; an existing revision is never
//!   replaced, so whatever pinned it still reads the same values.
//! - **One query for the studies.** [`property_of`] is what 07, 08 and 12 ask of a region: a
//!   property, along a direction, at an [`OperatingPoint`], from the revision assigned to that
//!   region — or [`Answer::Unavailable`] saying exactly why not (no assignment, no such
//!   property, outside its range, a direction nobody measured).
//! - **Selected by grade, lot, use and basis** (06, "Extend Laboratory's material importer and
//!   selection tools. Link a material grade to a lot, supplier evidence, composition, fabrication
//!   process, treatment, orientation, environment, date and permitted uses. Separate measured
//!   values, estimates and assumptions."). [`select`] goes through every revision the document
//!   holds and keeps those whose linked [`Grade`] is the grade and lot asked for, permits the use
//!   asked for, and states the property asked for at the operating point on a basis at least as
//!   strong as the weakest one accepted ([`Basis`]: measured, then estimated, then assumed). Every
//!   other revision is listed with the first reason it was passed over.
//! - **Friction belongs to a pair** (06, "Treat friction as a property of a pair under specified
//!   conditions"). A [`Friction`] record names two revisions the document holds, its static and
//!   kinetic coefficients with their uncertainty, the conditions they were found under (surfaces,
//!   lubrication, speed, pressure) and the temperatures they hold over. [`Library::friction`]
//!   answers for the pair in either order and never from one material: a revision that states a
//!   `friction` property of its own is refused ([`Change::Start`], [`Change::Revise`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::grade::Grade;
use super::material::{
    self, Answer, Basis, MaterialRevision, OperatingPoint, Property, Source, query, query_at, to_si,
};
use crate::Result;

/// The versioned encoding of the project's material document.
pub const SCHEMA: &str = "ailuros.materials/1";

/// Where the document lives in a project.
pub const PATH: &str = "materials/library.json";

/// The largest document read.
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// The revision of one material assigned to a region.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assigned {
    pub material: String,
    pub revision: String,
}

impl Assigned {
    /// `<material>@<revision>`, as [`MaterialRevision::identity`] spells it.
    pub fn identity(&self) -> String {
        format!("{}@{}", self.material, self.revision)
    }

    /// Reads `<material>@<revision>`.
    pub fn parse(text: &str) -> Result<Assigned> {
        let text = text.trim();
        let (material, revision) = text.split_once('@').ok_or_else(|| {
            format!("{text:?} names no revision: write <material>@<revision>, such as pa12@1")
        })?;
        if !valid_id(material) || revision.trim().is_empty() {
            return Err(format!(
                "{text:?} is no <material>@<revision>: the material is lower-case letters, \
                 digits and dashes"
            ));
        }
        Ok(Assigned {
            material: material.to_owned(),
            revision: revision.trim().to_owned(),
        })
    }
}

/// Friction between two material revisions under the conditions it was found in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Friction {
    pub first: Assigned,
    pub second: Assigned,
    /// The static coefficient, dimensionless.
    pub static_mu: f64,
    /// The kinetic coefficient, dimensionless; never above the static one.
    pub kinetic_mu: f64,
    /// The one-sigma uncertainty of both coefficients.
    pub uncertainty: f64,
    /// What the coefficients were found under: surfaces, lubrication, sliding speed, pressure.
    pub conditions: String,
    /// The temperatures they hold over, K.
    pub valid_k: (f64, f64),
    /// The supplier's reference, the measurement, or why the values are assumed.
    pub evidence: String,
}

impl Friction {
    /// Whether this record is of the pair `a`, `b`, in either order.
    pub fn of(&self, a: &Assigned, b: &Assigned) -> bool {
        (self.first == *a && self.second == *b) || (self.first == *b && self.second == *a)
    }

    /// The record in a builder's words.
    pub fn text(&self) -> String {
        format!(
            "{} on {}: static {} and kinetic {} (± {}) under {}, {}–{} K, from {}",
            self.first.identity(),
            self.second.identity(),
            self.static_mu,
            self.kinetic_mu,
            self.uncertainty,
            self.conditions,
            self.valid_k.0,
            self.valid_k.1,
            self.evidence
        )
    }

    /// Refuses a record missing its conditions or evidence, or whose numbers cannot be friction.
    fn check(&self) -> Result<()> {
        let pair = format!("{} on {}", self.first.identity(), self.second.identity());
        if self.conditions.trim().is_empty() {
            return Err(format!(
                "{pair}: friction holds only under stated conditions (surfaces, lubrication, \
                 speed, pressure)"
            ));
        }
        if self.evidence.trim().is_empty() {
            return Err(format!(
                "{pair}: name the friction's evidence, or why it is assumed"
            ));
        }
        let numbers = [self.static_mu, self.kinetic_mu, self.uncertainty];
        if numbers.iter().any(|v| !v.is_finite() || *v < 0.) {
            return Err(format!("{pair}: coefficients and uncertainty are finite and not negative"));
        }
        if self.kinetic_mu > self.static_mu {
            return Err(format!(
                "{pair}: the kinetic coefficient {} exceeds the static {}",
                self.kinetic_mu, self.static_mu
            ));
        }
        let (low, high) = self.valid_k;
        if !(low.is_finite() && high.is_finite() && low > 0. && low < high) {
            return Err(format!("{pair}: the valid range {low}–{high} K is no range above 0 K"));
        }
        Ok(())
    }
}

/// A change to the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A new material with its first revision.
    Start(MaterialRevision),
    /// A further revision of a material the document holds.
    Revise(MaterialRevision),
    /// A region assigned one revision of one material, replacing any it had.
    Assign { region: String, assigned: Assigned },
    /// A region's assignment removed.
    Unassign { region: String },
    /// Friction recorded for a pair of revisions the document holds. A record is never
    /// rewritten: other conditions make another record.
    Friction(Friction),
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Start(m) => write!(
                f,
                "start the material {} with {} propert(ies)",
                m.identity(),
                m.properties.len()
            ),
            Change::Revise(m) => write!(
                f,
                "add the revision {} with {} propert(ies)",
                m.identity(),
                m.properties.len()
            ),
            Change::Assign { region, assigned } => {
                write!(f, "assign {} to {region}", assigned.identity())
            }
            Change::Unassign { region } => write!(f, "remove the material of {region}"),
            Change::Friction(friction) => write!(
                f,
                "record friction of {} on {}",
                friction.first.identity(),
                friction.second.identity()
            ),
        }
    }
}

/// The project's materials and assignments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    /// Each material's revisions, in the order they were added.
    pub materials: BTreeMap<String, Vec<MaterialRevision>>,
    /// Each region's assigned revision.
    pub assignments: BTreeMap<String, Assigned>,
    /// Friction of pairs of revisions, in the order recorded.
    pub friction: Vec<Friction>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    schema: String,
    materials: BTreeMap<String, Vec<serde_json::Value>>,
    assignments: BTreeMap<String, Assigned>,
    /// Absent from a document with none, so one written before friction reads and writes the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    friction: Vec<Friction>,
}

/// Whether `id` may name a material: 1 to 64 lower-case letters, digits and dashes, not starting
/// with a dash.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `region` is a region from 04: a part's feature history, `mechanical/<part>.json`.
pub fn valid_region(region: &str) -> bool {
    region
        .strip_prefix("mechanical/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|part| valid_id(part))
}

/// Scoped material keys are library selections, never package paths. A single
/// part can have assignments on multiple live solids, planar regions and layers.
pub fn valid_assignment(key: &str) -> bool {
    let mut fields = key.split('#');
    if !valid_region(fields.next().unwrap_or("")) {
        return false;
    }
    let Some(scope) = fields.next() else {
        return true;
    };
    if !(scope == "solid"
        || scope
            .strip_prefix("solid:")
            .is_some_and(|n| n.parse::<u32>().is_ok())
        || scope.strip_prefix("region:").is_some_and(|name| {
            !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
        }))
    {
        return false;
    }
    let Some(layer) = fields.next() else {
        return true;
    };
    fields.next().is_none()
        && (layer.starts_with("ply-") || layer.starts_with("coat-"))
        && library_layer_name(layer)
}
fn library_layer_name(layer: &str) -> bool {
    layer
        .split_once('-')
        .is_some_and(|(_, name)| valid_id(name))
}

/// Refuses a source that names no evidence.
fn check_source(name: &str, source: &Source) -> Result<()> {
    if source.evidence().trim().is_empty() {
        return Err(format!(
            "{name}: a {} value names its evidence (the supplier's reference, the measurement or \
             the specimen run) or, for an assumption, why it is assumed",
            source.word()
        ));
    }
    Ok(())
}

impl Library {
    /// The document as `bytes` hold it, or an empty one when the project has none.
    pub fn read_or_empty(bytes: Option<&[u8]>) -> Result<Library> {
        bytes.map_or_else(|| Ok(Library::default()), Library::read)
    }

    /// Reads the document. A wrong schema, an unknown field, a revision filed under another id, a
    /// repeated revision or an assignment of a revision it does not hold is refused by name.
    pub fn read(bytes: &[u8]) -> Result<Library> {
        if bytes.len() > MAX_BYTES {
            return Err(format!("{PATH} exceeds {MAX_BYTES} bytes"));
        }
        let wire: Wire =
            serde_json::from_slice(bytes).map_err(|e| format!("{PATH} does not read: {e}"))?;
        if wire.schema != SCHEMA {
            return Err(format!("{PATH}: expected schema {SCHEMA}, found {}", wire.schema));
        }
        let mut library = Library::default();
        for (id, revisions) in wire.materials {
            if !valid_id(&id) || revisions.is_empty() {
                return Err(format!("{PATH}: {id:?} is no material with a revision"));
            }
            let mut seen = BTreeSet::new();
            let mut read = Vec::new();
            for value in revisions {
                let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
                let m = material::from_json(&bytes).map_err(|e| format!("{PATH}: {id}: {e}"))?;
                if m.id != id {
                    return Err(format!("{PATH}: {} is filed under {id}", m.identity()));
                }
                if !seen.insert(m.revision.clone()) {
                    return Err(format!("{PATH}: {} appears twice", m.identity()));
                }
                read.push(m);
            }
            library.materials.insert(id, read);
        }
        for (region, assigned) in wire.assignments {
            if !valid_assignment(&region) {
                return Err(format!("{PATH}: {region:?} is no region from 04"));
            }
            if library.revision(&assigned).is_none() {
                return Err(format!(
                    "{PATH}: {region} is assigned {}, which the document does not hold",
                    assigned.identity()
                ));
            }
            library.assignments.insert(region, assigned);
        }
        for friction in wire.friction {
            library
                .add_friction(&friction)
                .map_err(|why| format!("{PATH}: {why}"))?;
        }
        Ok(library)
    }

    /// Records `friction`, checked: both revisions held, its conditions, evidence and numbers
    /// stated, and no record of the same pair under the same conditions already.
    fn add_friction(&mut self, friction: &Friction) -> Result<()> {
        friction.check()?;
        for side in [&friction.first, &friction.second] {
            if self.revision(side).is_none() {
                return Err(format!(
                    "friction names {}, which the document does not hold",
                    side.identity()
                ));
            }
        }
        if self.friction.iter().any(|f| {
            f.of(&friction.first, &friction.second)
                && f.conditions.trim() == friction.conditions.trim()
        }) {
            return Err(format!(
                "friction of {} on {} under {} is already recorded: a record is never \
                 rewritten, so state the conditions that differ",
                friction.first.identity(),
                friction.second.identity(),
                friction.conditions.trim()
            ));
        }
        self.friction.push(friction.clone());
        Ok(())
    }

    /// The friction recorded for the pair `a`, `b`, in either order, that holds at `at_k`; or why
    /// there is none. One material alone never answers: friction is a property of the pair.
    pub fn friction(&self, a: &Assigned, b: &Assigned, at_k: f64) -> Result<Vec<&Friction>> {
        let pair: Vec<&Friction> = self.friction.iter().filter(|f| f.of(a, b)).collect();
        if pair.is_empty() {
            return Err(format!(
                "no friction is recorded for {} on {}: friction is a property of the pair under \
                 stated conditions, never of either material alone",
                a.identity(),
                b.identity()
            ));
        }
        let holding: Vec<&Friction> = pair
            .iter()
            .copied()
            .filter(|f| at_k >= f.valid_k.0 && at_k <= f.valid_k.1)
            .collect();
        if holding.is_empty() {
            return Err(format!(
                "{at_k} K is outside every recorded range for {} on {}: {}",
                a.identity(),
                b.identity(),
                pair.iter()
                    .map(|f| format!("{}–{} K under {}", f.valid_k.0, f.valid_k.1, f.conditions))
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        Ok(holding)
    }

    /// The document's bytes: pretty JSON with a closing newline.
    pub fn write(&self) -> Vec<u8> {
        let wire = Wire {
            schema: SCHEMA.to_owned(),
            materials: self
                .materials
                .iter()
                .map(|(id, revisions)| {
                    let values = revisions
                        .iter()
                        .filter_map(|m| serde_json::from_slice(&m.to_json()).ok())
                        .collect();
                    (id.clone(), values)
                })
                .collect(),
            assignments: self.assignments.clone(),
            friction: self.friction.clone(),
        };
        let mut out = serde_json::to_vec_pretty(&wire).unwrap_or_default();
        out.push(b'\n');
        out
    }

    /// The revision `assigned` names, if the document holds it.
    pub fn revision(&self, assigned: &Assigned) -> Option<&MaterialRevision> {
        self.materials
            .get(&assigned.material)?
            .iter()
            .find(|m| m.revision == assigned.revision)
    }

    /// The revision `assigned` names without `property`, as the new revision `revision` of the
    /// same material: every other property, relation, direction and original carried over, each
    /// property now accepted for the new revision. `assigned` itself is never changed. Refused when
    /// the revision states no such property, when `revision` already exists, or when nothing would
    /// be left.
    pub fn without(
        &self,
        assigned: &Assigned,
        property: &str,
        revision: &str,
    ) -> Result<MaterialRevision> {
        let from = self.revision(assigned).ok_or_else(|| {
            format!("the project holds no material revision {}", assigned.identity())
        })?;
        let revision = revision.trim();
        if revision.is_empty() {
            return Err("name the new revision the removal makes".into());
        }
        if self.revision(&Assigned {
            material: assigned.material.clone(),
            revision: revision.to_owned(),
        })
        .is_some()
        {
            return Err(format!(
                "{}@{revision} already exists: a revision is never rewritten, so name a new one",
                assigned.material
            ));
        }
        let mut next = from.clone();
        if next.remove(property).is_none() {
            return Err(format!("{} states no {property} to remove", assigned.identity()));
        }
        next.revision = revision.to_owned();
        for p in next.properties.values_mut() {
            p.revision = revision.to_owned();
        }
        check_revision(&next)?;
        Ok(next)
    }

    /// The revision assigned to `region`, if any.
    pub fn assigned(&self, region: &str) -> Option<&Assigned> {
        self.assignments.get(region)
    }

    /// Applies `change`, or refuses it by name and leaves the document as it was.
    pub fn apply(&mut self, change: &Change) -> Result<()> {
        match change {
            Change::Start(m) => {
                if !valid_id(&m.id) || m.revision.trim().is_empty() {
                    return Err(format!(
                        "{:?} is no material id: lower-case letters, digits and dashes, with a \
                         revision",
                        m.id
                    ));
                }
                if self.materials.contains_key(&m.id) {
                    return Err(format!("the project already has a material {}", m.id));
                }
                check_revision(m)?;
                self.materials.insert(m.id.clone(), vec![m.clone()]);
            }
            Change::Revise(m) => {
                let Some(revisions) = self.materials.get(&m.id) else {
                    return Err(format!(
                        "the project has no material {:?} to revise: start it first",
                        m.id
                    ));
                };
                if m.revision.trim().is_empty() {
                    return Err(format!("{:?} names no revision", m.id));
                }
                if revisions.iter().any(|r| r.revision == m.revision) {
                    return Err(format!(
                        "{} already exists: a revision is never rewritten, so name a new one",
                        m.identity()
                    ));
                }
                check_revision(m)?;
                if let Some(revisions) = self.materials.get_mut(&m.id) {
                    revisions.push(m.clone());
                }
            }
            Change::Assign { region, assigned } => {
                if !valid_assignment(region) {
                    return Err(format!(
                        "{region:?} is no region from 04: a region is a part, \
                         mechanical/<part>.json"
                    ));
                }
                if self.revision(assigned).is_none() {
                    return Err(format!(
                        "the project holds no material revision {}",
                        assigned.identity()
                    ));
                }
                if self.assignments.get(region) == Some(assigned) {
                    return Err(format!("{region} already has {}", assigned.identity()));
                }
                self.assignments.insert(region.clone(), assigned.clone());
            }
            Change::Unassign { region } => {
                if self.assignments.remove(region).is_none() {
                    return Err(format!("{region} has no material to remove"));
                }
            }
            Change::Friction(friction) => self.add_friction(friction)?,
        }
        Ok(())
    }
}

/// Refuses a revision with no property, or with a property that lacks its unit, range,
/// uncertainty or evidence, or that was accepted for another revision.
fn check_revision(m: &MaterialRevision) -> Result<()> {
    if m.properties.is_empty() {
        return Err(format!(
            "{} has no property yet: add one with its unit, valid range and uncertainty",
            m.identity()
        ));
    }
    for (name, p) in &m.properties {
        if name.trim().to_ascii_lowercase().starts_with("friction") {
            return Err(format!(
                "{}: {name} is not a property of one material; record friction for the pair \
                 under its conditions",
                m.identity()
            ));
        }
        p.validate()?;
        check_source(name, &p.source)?;
        if p.revision != m.revision {
            return Err(format!(
                "{name} was accepted for revision {}, not {}",
                p.revision, m.revision
            ));
        }
    }
    for (name, original) in &m.originals {
        if !m.properties.contains_key(name) {
            return Err(format!(
                "{name}: an original is kept for a property the revision does not hold"
            ));
        }
        original.validate(name)?;
    }
    Ok(())
}

/// What a study asks of a region and what it is told: the revision that answered, when the
/// region has one, and the answer — a value in its unit with its uncertainty, or why there is
/// none.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyOf {
    pub region: String,
    pub assigned: Option<Assigned>,
    pub answer: Answer,
}

/// `property` of the material assigned to `region`, along `direction` (in the material's own
/// axes; `None` for an isotropic question) at `at`. A region with no material, or a revision the
/// document does not hold, is answered as unavailable with that reason — never with a zero. A
/// value estimated from a specimen answers only beside agreeing coupon evidence (`coupon_gate`).
pub fn property_of(
    library: &Library,
    region: &str,
    property: &str,
    direction: Option<[f64; 3]>,
    at: OperatingPoint,
) -> PropertyOf {
    let unavailable = |reason: String| Answer::Unavailable {
        property: property.to_owned(),
        reason,
    };
    let assigned = library.assigned(region).cloned();
    let answer = match &assigned {
        None => unavailable(format!("{region} has no material assigned")),
        Some(a) => match library.revision(a) {
            None => unavailable(format!(
                "{region} is assigned {}, which the document does not hold",
                a.identity()
            )),
            Some(m) => coupon_gate(m, property, direction, at, material::value_at(m, property, direction, at)),
        },
    };
    PropertyOf {
        region: region.to_owned(),
        assigned,
        answer,
    }
}

/// The name a query of `property` along `direction` is answered from: `<property>.transverse`
/// across a declared axis, otherwise `property` itself (an oblique direction is refused before).
fn answering(m: &MaterialRevision, property: &str, direction: Option<[f64; 3]>) -> String {
    match (direction, m.directions.get(property)) {
        (Some(d), Some(axis)) => {
            let dot = d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2];
            let lengths = (d.iter().map(|v| v * v).sum::<f64>()
                * axis.iter().map(|v| v * v).sum::<f64>())
            .sqrt();
            if lengths > 0. && (dot / lengths).abs() <= 1e-9 {
                format!("{property}.transverse")
            } else {
                property.to_owned()
            }
        }
        _ => property.to_owned(),
    }
}

/// 06, "Require independent coupon evidence before applying that estimate to a manufactured
/// part": a value a specimen computation estimated ([`Source::Specimen`]) answers for a region only
/// when the same revision holds a measured `<name>.coupon` that agrees with it within twice
/// their combined uncertainty at the same operating point. Any other value passes unchanged.
pub(super) fn coupon_gate(
    m: &MaterialRevision,
    property: &str,
    direction: Option<[f64; 3]>,
    at: OperatingPoint,
    answer: Answer,
) -> Answer {
    let Answer::Value { .. } = &answer else {
        return answer;
    };
    let name = answering(m, property, direction);
    let Some(estimate) = m.properties.get(&name) else {
        return answer;
    };
    let refused = |reason: String| Answer::Unavailable {
        property: name.clone(),
        reason,
    };
    if !matches!(estimate.source, Source::Specimen { .. }) {
        if let (Some(members), Some(pin)) = (&m.project_evidence, m.evidence_sha256.get(&name))
            && members.get(&name) != Some(pin)
        {
            return refused(format!(
                "missing or changed measurement at {}", estimate.source.evidence()
            ));
        }
        return answer;
    }
    let coupon_name = format!("{name}.coupon");
    let Some(coupon) = m.properties.get(&coupon_name) else {
        return refused(format!(
            "{name} is estimated from the specimen run {}; it is not applied to a manufactured \
             part without independent coupon evidence: measure {coupon_name} on coupons",
            estimate.source.evidence()
        ));
    };
    if !matches!(coupon.source, Source::Measured { .. }) {
        return refused(format!(
            "{coupon_name} is {}, not measured on coupons, so it cannot confirm the estimate",
            coupon.source.word()
        ));
    }
    if coupon.source.evidence().trim() == estimate.source.evidence().trim() {
        return refused(format!(
            "{coupon_name} cites the specimen run itself. Supply independent coupon evidence."
        ));
    }
    if let Some(members) = &m.project_evidence {
        for (field, witness) in [(&name, estimate), (&coupon_name, coupon)] {
            let path = witness.source.evidence();
            let Some(pin) = m.evidence_sha256.get(field) else {
                return refused(format!("{field} has no recorded digest for {path}"));
            };
            match members.get(field) {
                None => return refused(format!("{field} requires the project evidence {path}")),
                Some(digest) if digest != pin => {
                    return refused(format!("{path} has changed since {field} was accepted"));
                }
                _ => {}
            }
        }
    }
    if m.evidence_sha256.get(&name).is_some_and(|hash| {
        m.evidence_sha256.get(&coupon_name) == Some(hash)
    }) {
        return refused(format!("{coupon_name} copies the specimen run. Supply independent coupon evidence."));
    }
    let measured = material::value_at(m, &coupon_name, None, at);
    let normalize = |answer: &Answer| -> Result<(f64, f64, &'static str)> {
        match answer {
            Answer::Value { value, unit, uncertainty: Some(bound) } => {
                let (si, dimension) = to_si(*value, unit)?;
                let (bound, _) = to_si(*bound, unit)?;
                Ok((si, bound, dimension))
            }
            Answer::Value { .. } => Err("supply a measurement uncertainty".into()),
            Answer::Unavailable { reason, .. } => Err(reason.clone()),
        }
    };
    let (value, uncertainty, unit) = match normalize(&answer) {
        Ok(result) => result,
        Err(why) => return refused(format!("{name}: {why}")),
    };
    let (observed, bound, measured_unit) = match normalize(&measured) {
        Ok(result) => result,
        Err(reason) => return refused(format!(
            "the coupon evidence {coupon_name} does not hold here ({reason}), so the \
             estimate is not applied"
        )),
    };
    if measured_unit != unit {
        return refused(format!("{coupon_name} is in {measured_unit}, but {name} needs {unit}"));
    }
    let allowed = 2. * uncertainty.hypot(bound);
    if !allowed.is_finite() {
        return refused(format!("{coupon_name}: combined uncertainty exceeds the numerical range"));
    }
    if (value - observed).abs() > allowed {
        return refused(format!(
            "the coupons measure {observed} {unit} where the specimen estimate is {value} {unit}, \
             more than twice their combined uncertainty ({allowed} {unit}) apart: \
             the estimate is not applied"
        ));
    }
    answer
}

impl PropertyOf {
    /// The answer as a builder reads it: the region, the revision and the value, or why there is
    /// none.
    pub fn summary(&self) -> String {
        let which = self
            .assigned
            .as_ref()
            .map_or("no material".to_owned(), Assigned::identity);
        let what = match &self.answer {
            Answer::Value { .. } => answer_text(&self.answer),
            Answer::Unavailable { property, reason } => {
                format!("{property} unavailable: {reason}")
            }
        };
        format!("{} · {which} · {what}", self.region)
    }
}

/// A property a builder enters: refused unless its unit, valid temperature range, uncertainty and
/// evidence are all there.
pub fn entered(
    name: &str,
    value: f64,
    unit: &str,
    uncertainty: Option<f64>,
    valid_k: (f64, f64),
    source: Source,
    revision: &str,
) -> Result<Property> {
    let p = Property {
        name: name.trim().to_owned(),
        unit: unit.trim().to_owned(),
        value,
        uncertainty,
        valid_k,
        valid_pa: None,
        basis: Basis::implied_by(&source),
        source,
        revision: revision.trim().to_owned(),
    };
    p.validate()?;
    check_source(&p.name, &p.source)?;
    Ok(p)
}

/// What a selection asks of every revision; an empty criterion accepts any.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    /// The grade's designation, exactly.
    pub grade: Option<String>,
    /// The lot, exactly.
    pub lot: Option<String>,
    /// A use the grade must permit.
    pub use_: Option<String>,
    /// A property the revision must state at [`Self::at`].
    pub property: Option<String>,
    /// The weakest basis accepted for [`Self::property`]: `Estimated` accepts measured values and
    /// estimates and passes over assumptions.
    pub weakest: Basis,
    pub at: OperatingPoint,
}

/// A revision a selection kept, with what it rests on.
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub assigned: Assigned,
    pub grade: Option<Grade>,
    /// The asked property's answer and basis, when one was asked.
    pub property: Option<(Answer, Basis)>,
    /// Every property of the revision, by basis.
    pub basis: String,
}

/// What [`select`] found: the revisions kept and the ones passed over, each with why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub kept: Vec<Selected>,
    pub passed: Vec<(Assigned, String)>,
}

/// Every revision of `library` against `selection`, in material and revision order.
pub fn select(library: &Library, selection: &Selection) -> Found {
    fn asked(o: &Option<String>) -> Option<&str> {
        o.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }
    let mut found = Found::default();
    for (id, revisions) in &library.materials {
        for m in revisions {
            let assigned = Assigned {
                material: id.clone(),
                revision: m.revision.clone(),
            };
            let verdict = (|| -> std::result::Result<Option<(Answer, Basis)>, String> {
                let needs_grade = asked(&selection.grade)
                    .or(asked(&selection.lot))
                    .or(asked(&selection.use_));
                match (&m.grade, needs_grade) {
                    (None, Some(_)) => return Err("no grade linked".into()),
                    (None, None) => {}
                    (Some(g), _) => {
                        if let Some(want) = asked(&selection.grade)
                            && g.grade.trim() != want
                        {
                            return Err(format!("grade {}, not {want}", g.grade));
                        }
                        if let Some(want) = asked(&selection.lot)
                            && g.lot.trim() != want
                        {
                            return Err(format!("lot {}, not {want}", g.lot));
                        }
                        if let Some(want) = asked(&selection.use_)
                            && !g.permits(want)
                        {
                            return Err(format!(
                                "not permitted for {want} (permitted for {})",
                                g.permitted_uses.join(", ")
                            ));
                        }
                    }
                }
                let Some(name) = asked(&selection.property) else {
                    return Ok(None);
                };
                let answer = query_at(m, name, None, selection.at);
                if let Answer::Unavailable { reason, .. } = &answer {
                    return Err(format!("{name} unavailable: {reason}"));
                }
                // A relation answers in its property's unit; the basis is that property's.
                let basis = m
                    .properties
                    .get(name)
                    .map_or(Basis::Estimated, |p| p.basis);
                if !basis.at_least(selection.weakest) {
                    return Err(format!(
                        "{name} is {}, weaker than the {} accepted",
                        basis.word(),
                        selection.weakest.word()
                    ));
                }
                Ok(Some((answer, basis)))
            })();
            match verdict {
                Ok(property) => found.kept.push(Selected {
                    assigned,
                    grade: m.grade.clone(),
                    property,
                    basis: m.basis_text(),
                }),
                Err(why) => found.passed.push((assigned, why)),
            }
        }
    }
    found
}

impl Found {
    /// The selection as a builder reads it.
    pub fn summary(&self) -> String {
        let total = self.kept.len() + self.passed.len();
        if total == 0 {
            return "the project holds no material".to_owned();
        }
        let mut parts = vec![format!("{} of {total} revision(s) selected", self.kept.len())];
        for s in &self.kept {
            let mut line = s.assigned.identity();
            if let Some(g) = &s.grade {
                line.push_str(&format!(" · grade {} lot {} ({})", g.grade, g.lot, g.date));
            }
            if let Some((answer, basis)) = &s.property {
                line.push_str(&format!(" · {} {}", basis.word(), answer_text(answer)));
            }
            line.push_str(&format!(" · {}", s.basis));
            parts.push(line);
        }
        for (a, why) in &self.passed {
            parts.push(format!("passed over {}: {why}", a.identity()));
        }
        parts.join(" | ")
    }
}

/// One property of a substitute against the assigned revision, at the operating point.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub name: String,
    pub old: Option<Answer>,
    pub new: Answer,
}

/// What replacing a region's material does to the selected part.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub region: String,
    pub old: Option<Assigned>,
    pub new: Assigned,
    pub at_k: f64,
    /// The part's volume, m³.
    pub volume_m3: f64,
    /// The mass, kg, with its uncertainty from the density's, or why there is none.
    pub old_mass: Option<std::result::Result<(f64, f64), String>>,
    pub new_mass: std::result::Result<(f64, f64), String>,
    /// Every property either revision states, old and new.
    pub properties: Vec<Compared>,
}

/// The mass of `volume_m3` of `m` at `at_k`, kg, with its uncertainty, or why there is none.
pub fn mass(
    m: &MaterialRevision,
    volume_m3: f64,
    at_k: f64,
) -> std::result::Result<(f64, f64), String> {
    if !(volume_m3.is_finite() && volume_m3 > 0.) {
        return Err("the part has no measured volume".to_owned());
    }
    let at = OperatingPoint::at(at_k);
    match coupon_gate(m, "density", None, at, material::value_at(m, "density", None, at)) {
        Answer::Unavailable { reason, .. } => Err(format!("no density: {reason}")),
        Answer::Value {
            value,
            unit,
            uncertainty,
        } => {
            let (factor, si) = to_si(1., &unit)?;
            if si != "kg/m3" {
                return Err(format!("the density is in {unit}, not a mass per volume"));
            }
            let kg_m3 = value * factor;
            let u = uncertainty.ok_or("no stated density uncertainty")? * factor;
            let (mass, bound) = (kg_m3 * volume_m3, u * volume_m3);
            if !(mass.is_finite() && bound >= 0. && mass > bound) {
                return Err("density interval gives a nonpositive or unrepresentable mass".into());
            }
            Ok((mass, bound))
        }
    }
}

/// What assigning `new` to `region` does, against the revision it has now (`old`), for a part of
/// `volume_m3` at `at_k`.
pub fn effect(
    library: &Library,
    region: &str,
    new: &Assigned,
    volume_m3: f64,
    at_k: f64,
) -> Result<Effect> {
    let substitute = library
        .revision(new)
        .ok_or_else(|| format!("the project holds no material revision {}", new.identity()))?;
    let old = library.assigned(region).cloned();
    let current = old.as_ref().and_then(|a| library.revision(a));
    let names: BTreeSet<&String> = substitute
        .properties
        .keys()
        .chain(current.iter().flat_map(|m| m.properties.keys()))
        .collect();
    let properties = names
        .into_iter()
        .map(|name| Compared {
            name: name.clone(),
            old: current.map(|m| query(m, name, None, at_k)),
            new: query(substitute, name, None, at_k),
        })
        .collect();
    Ok(Effect {
        region: region.to_owned(),
        old,
        new: new.clone(),
        at_k,
        volume_m3,
        old_mass: current.map(|m| mass(m, volume_m3, at_k)),
        new_mass: mass(substitute, volume_m3, at_k),
        properties,
    })
}

/// A number as a status line shows it, to six significant figures.
fn short(v: f64) -> String {
    if v == 0. || !v.is_finite() {
        return format!("{}", if v == 0. { 0. } else { v });
    }
    let digits = 5 - v.abs().log10().floor() as i32;
    let scale = 10f64.powi(digits);
    format!("{}", (v * scale).round() / scale)
}

fn answer_text(a: &Answer) -> String {
    match a {
        Answer::Value {
            value,
            unit,
            uncertainty,
        } => match uncertainty {
            Some(u) => format!("{} ± {} {unit}", short(*value), short(*u)),
            None => format!("{} {unit}", short(*value)),
        },
        Answer::Unavailable { reason, .. } => format!("unavailable ({reason})"),
    }
}

fn mass_text(m: &std::result::Result<(f64, f64), String>) -> String {
    match m {
        Ok((kg, u)) => format!("{} ± {} g", short(kg * 1e3), short(u * 1e3)),
        Err(why) => format!("unavailable ({why})"),
    }
}

impl Effect {
    /// The effect as a builder reads it.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!(
            "{}: {} → {} at {} K",
            self.region,
            self.old
                .as_ref()
                .map_or("no material".to_owned(), Assigned::identity),
            self.new.identity(),
            short(self.at_k)
        )];
        parts.push(format!(
            "mass {} → {} for {} mm³",
            self.old_mass
                .as_ref()
                .map_or("none".to_owned(), mass_text),
            mass_text(&self.new_mass),
            short(self.volume_m3 * 1e9)
        ));
        for c in &self.properties {
            parts.push(format!(
                "{} {} → {}",
                c.name,
                c.old.as_ref().map_or("none".to_owned(), answer_text),
                answer_text(&c.new)
            ));
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steel() -> MaterialRevision {
        let mut m = MaterialRevision::new("steel", "1").expect("an id");
        m.accept(
            entered(
                "density",
                7850.,
                "kg/m3",
                Some(20.),
                (200., 400.),
                Source::Supplier {
                    reference: "datasheet S235 2024".into(),
                },
                "1",
            )
            .expect("whole"),
        )
        .expect("accepted");
        m.accept(
            entered(
                "thermal_conductivity",
                50.,
                "W/(m K)",
                Some(2.),
                (250., 350.),
                Source::Supplier {
                    reference: "datasheet S235 2024".into(),
                },
                "1",
            )
            .expect("whole"),
        )
        .expect("accepted");
        m
    }

    /// The coupon of 06: 10.00 g over 100 × 20 × 2 mm is 2,500 kg/m³.
    fn coupon_material() -> MaterialRevision {
        let mut m = MaterialRevision::new("coupon-polymer", "1").expect("an id");
        m.accept(
            entered(
                "density",
                2.5,
                "g/cm3",
                Some(0.02),
                (283.15, 303.15),
                Source::Measured {
                    coupon: "evidence/coupon-c1.csv".into(),
                },
                "1",
            )
            .expect("whole"),
        )
        .expect("accepted");
        m
    }

    #[test]
    fn a_value_needs_its_unit_range_uncertainty_and_evidence() {
        let supplier = || Source::Supplier {
            reference: "datasheet".into(),
        };
        let no_unit = entered("density", 1., " ", Some(1.), (200., 300.), supplier(), "1");
        assert!(no_unit.expect_err("no unit").contains("no unit"));
        let no_range = entered("density", 1., "kg/m3", Some(1.), (300., 200.), supplier(), "1");
        assert!(no_range.expect_err("no range").contains("valid temperature range"));
        let no_u = entered("density", 1., "kg/m3", None, (200., 300.), supplier(), "1");
        assert!(no_u.expect_err("no uncertainty").contains("uncertainty"));
        let no_evidence = entered(
            "density",
            1.,
            "kg/m3",
            Some(1.),
            (200., 300.),
            Source::Specimen { run: "".into() },
            "1",
        );
        assert!(no_evidence.expect_err("no evidence").contains("evidence"));
    }

    #[test]
    fn a_revision_is_assigned_to_a_part_and_a_substitute_shows_its_effect() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("started");
        library.apply(&Change::Start(coupon_material())).expect("started");
        let plate = "mechanical/plate.json";
        let steel_1 = Assigned::parse("steel@1").expect("an identity");
        library
            .apply(&Change::Assign {
                region: plate.into(),
                assigned: steel_1.clone(),
            })
            .expect("assigned");
        assert_eq!(library.assigned(plate), Some(&steel_1));

        // The 04 plate: (80 × 40 − 25π) × 8 mm³.
        let volume_m3 = (3200. - 25. * std::f64::consts::PI) * 8. * 1e-9;
        let substitute = Assigned::parse("coupon-polymer@1").expect("an identity");
        let e = effect(&library, plate, &substitute, volume_m3, 293.15).expect("an effect");
        // By hand: 24,971.6815 mm³ × 7,850 kg/m³ = 196.0277 g ± 0.4994 g; × 2,500 = 62.4292 g
        // ± 0.4994 g (0.02 g/cm³ is 20 kg/m³).
        let (old_kg, old_u) = e.old_mass.clone().expect("a mass").expect("a density");
        let (new_kg, new_u) = e.new_mass.clone().expect("a density");
        assert!((old_kg * 1e3 - 196.027700).abs() < 1e-3, "{old_kg}");
        assert!((new_kg * 1e3 - 62.429204).abs() < 1e-3, "{new_kg}");
        assert!((old_u * 1e3 - 0.499434).abs() < 1e-3, "{old_u}");
        assert!((new_u * 1e3 - 0.499434).abs() < 1e-3, "{new_u}");
        // The substitute states no conductivity: it is named, not zero.
        let k = e
            .properties
            .iter()
            .find(|c| c.name == "thermal_conductivity")
            .expect("compared");
        assert_eq!(k.old.as_ref().and_then(Answer::value), Some(50.));
        assert!(k.new.reason().is_some_and(|r| r.contains("thermal_conductivity")));
        let text = e.summary();
        assert!(text.starts_with("mechanical/plate.json: steel@1 → coupon-polymer@1 at 293.15 K"));
        assert!(text.contains("mass 196.028 ± 0.499434 g → 62.4292 ± 0.499434 g"), "{text}");

        // Nothing changed until it is accepted: the old assignment is kept.
        assert_eq!(library.assigned(plate), Some(&steel_1));
        library
            .apply(&Change::Assign {
                region: plate.into(),
                assigned: substitute.clone(),
            })
            .expect("accepted");
        assert_eq!(library.assigned(plate), Some(&substitute));
    }

    #[test]
    fn a_revision_is_added_never_rewritten_and_a_region_is_asked_by_property_direction_and_point() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("started");
        // A second revision of steel with a lower density; the first stays as it was.
        let mut second = MaterialRevision::new("steel", "2").expect("an id");
        second
            .accept(
                entered(
                    "density",
                    7800.,
                    "kg/m3",
                    Some(10.),
                    (250., 350.),
                    Source::Supplier {
                        reference: "mill certificate 41".into(),
                    },
                    "2",
                )
                .expect("whole"),
            )
            .expect("accepted");
        library
            .apply(&Change::Revise(second.clone()))
            .expect("revised");
        assert_eq!(library.materials["steel"].len(), 2);
        assert_eq!(library.materials["steel"][0], steel());
        let again = library.apply(&Change::Revise(second.clone()));
        assert!(again.expect_err("rewritten").contains("never rewritten"));
        let mut unknown = second.clone();
        unknown.id = "brass".into();
        assert!(library.apply(&Change::Revise(unknown)).is_err());

        let plate = "mechanical/plate.json";
        let at = OperatingPoint::at(293.15);
        // No assignment: unavailable, with the reason, never zero.
        let none = property_of(&library, plate, "density", None, at);
        assert_eq!(none.assigned, None);
        assert_eq!(
            none.answer.reason(),
            Some("mechanical/plate.json has no material assigned")
        );
        library
            .apply(&Change::Assign {
                region: plate.into(),
                assigned: Assigned::parse("steel@2").expect("an identity"),
            })
            .expect("assigned");
        let density = property_of(&library, plate, "density", Some([0., 0., 1.]), at);
        assert_eq!(density.answer.value(), Some(7800.));
        assert_eq!(
            density.summary(),
            "mechanical/plate.json · steel@2 · 7800 ± 10 kg/m3"
        );
        // Revision 2 states no conductivity; revision 1 did. The answer names the revision asked.
        let k = property_of(&library, plate, "thermal_conductivity", None, at);
        assert_eq!(
            k.summary(),
            "mechanical/plate.json · steel@2 · thermal_conductivity unavailable: steel@2 holds \
             no value, relation or measurement for thermal_conductivity"
        );
        // Outside the valid range, and at an impossible pressure.
        let hot = property_of(&library, plate, "density", None, OperatingPoint::at(400.));
        assert!(hot.answer.reason().is_some_and(|r| r.contains("250–350 K")));
        let negative = property_of(
            &library,
            plate,
            "density",
            None,
            OperatingPoint {
                kelvin: 293.15,
                pascal: -1.,
            },
        );
        assert!(negative.answer.value().is_none());
        // The document keeps both revisions through a save.
        assert_eq!(Library::read(&library.write()).expect("reads"), library);

        // Revision 1 without its conductivity, as revision 3: the density stays, revision 1 is
        // untouched, and a missing property, an existing revision or an empty result is refused.
        let steel_1 = Assigned::parse("steel@1").expect("an identity");
        let third = library
            .without(&steel_1, "thermal_conductivity", "3")
            .expect("removed");
        assert_eq!(third.identity(), "steel@3");
        assert_eq!(third.properties["density"].value, 7850.);
        assert_eq!(third.properties["density"].revision, "3");
        assert!(!third.properties.contains_key("thermal_conductivity"));
        assert_eq!(library.revision(&steel_1), Some(&steel()));
        assert!(library.without(&steel_1, "resistivity", "3").is_err());
        assert!(library.without(&steel_1, "thermal_conductivity", "2").is_err());
        let steel_2 = Assigned::parse("steel@2").expect("an identity");
        assert!(
            library
                .without(&steel_2, "density", "4")
                .expect_err("nothing left")
                .contains("no property")
        );
    }

    /// A 6061 sheet of lot `lot`, permitted for brackets and enclosures, with one density.
    fn sheet(revision: &str, lot: &str, density: Property) -> MaterialRevision {
        use crate::properties::grade::{Orientation, composition, list};
        let mut m = MaterialRevision::new("alloy", revision).expect("an id");
        m.accept(density).expect("accepted");
        m.link_grade(Grade {
            grade: "EN AW-6061".into(),
            lot: lot.into(),
            supplier_evidence: list("mill certificate MC-4471"),
            composition: composition("Al 97.9 wt%; Mg 1.0 wt%; Si 0.6 wt%").expect("shares"),
            process: "rolled sheet".into(),
            treatment: "T6".into(),
            orientation: Orientation::parse("1,0,0 rolling direction").expect("an axis"),
            environment: "dry store, 20 °C".into(),
            date: "2026-11-30".into(),
            permitted_uses: vec!["bracket".into(), "enclosure".into()],
        })
        .expect("a whole grade");
        m
    }

    #[test]
    fn a_selection_keeps_revisions_by_grade_lot_use_and_basis_and_says_why_it_passed_others() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("started");
        let measured = entered(
            "density",
            2700.,
            "kg/m3",
            Some(10.),
            (250., 350.),
            Source::Measured {
                coupon: "evidence/materials/h2291.csv".into(),
            },
            "1",
        )
        .expect("whole");
        library
            .apply(&Change::Start(sheet("1", "H-2291", measured)))
            .expect("started");
        let assumed = entered(
            "density",
            2700.,
            "kg/m3",
            Some(50.),
            (250., 350.),
            Source::Assumed {
                reason: "same grade as H-2291, not yet weighed".into(),
            },
            "2",
        )
        .expect("whole");
        library
            .apply(&Change::Revise(sheet("2", "H-2302", assumed)))
            .expect("revised");
        // The grade and its basis survive the document's own round trip.
        let reread = Library::read(&library.write()).expect("reads");
        assert_eq!(reread, library);

        let ask = |grade: &str, lot: &str, use_: &str, weakest: Basis| Selection {
            grade: Some(grade.into()),
            lot: Some(lot.into()),
            use_: Some(use_.into()),
            property: Some("density".into()),
            weakest,
            at: OperatingPoint::at(293.15),
        };
        let bracket = select(&reread, &ask("EN AW-6061", "", "bracket", Basis::Estimated));
        assert_eq!(
            bracket.summary(),
            "1 of 3 revision(s) selected | alloy@1 · grade EN AW-6061 lot H-2291 (2026-11-30) · \
             measured 2700 ± 10 kg/m3 · measured: density · estimated: — · assumed: — | passed \
             over alloy@2: density is assumed, weaker than the estimated accepted | passed over \
             steel@1: no grade linked"
        );
        // Accepting assumptions keeps the second lot too; naming it keeps it alone.
        let any = select(&reread, &ask("EN AW-6061", "", "bracket", Basis::Assumed));
        assert_eq!(any.kept.len(), 2);
        let lot = select(&reread, &ask("", "H-2302", "", Basis::Assumed));
        assert_eq!(
            lot.kept.iter().map(|s| s.assigned.identity()).collect::<Vec<_>>(),
            vec!["alloy@2"]
        );
        assert!(lot.passed.contains(&(
            Assigned::parse("alloy@1").expect("an identity"),
            "lot H-2291, not H-2302".into()
        )));
        // A use the grade does not permit, a property outside its range, and nothing asked.
        let vessel = select(&reread, &ask("", "", "pressure vessel", Basis::Assumed));
        assert!(vessel.kept.is_empty());
        assert!(
            vessel.passed[0]
                .1
                .contains("not permitted for pressure vessel (permitted for bracket, enclosure)")
        );
        let hot = Selection {
            at: OperatingPoint::at(450.),
            ..ask("", "", "", Basis::Assumed)
        };
        let hot = select(&reread, &hot);
        assert!(hot.kept.is_empty() && hot.passed.iter().all(|(_, why)| why.contains("450 K")));
        let open = Selection {
            property: None,
            ..ask("", "", "", Basis::Assumed)
        };
        assert_eq!(select(&reread, &open).kept.len(), 3);
    }

    #[test]
    fn the_document_round_trips_and_refuses_what_it_cannot_hold() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("started");
        library
            .apply(&Change::Assign {
                region: "mechanical/plate.json".into(),
                assigned: Assigned::parse("steel@1").expect("an identity"),
            })
            .expect("assigned");
        let bytes = library.write();
        let read = Library::read(&bytes).expect("reads");
        assert_eq!(read, library);
        assert_eq!(read.write(), bytes, "a no-op round trip is byte-identical");
        assert!(
            String::from_utf8(bytes.clone())
                .expect("text")
                .contains("\"schema\": \"ailuros.materials/1\"")
        );

        // An unknown revision, a region that is no part, a material started twice, an empty one.
        let mut refused = library.clone();
        let unknown = refused.apply(&Change::Assign {
            region: "mechanical/plate.json".into(),
            assigned: Assigned::parse("steel@2").expect("an identity"),
        });
        assert!(unknown.expect_err("unknown").contains("steel@2"));
        let not_a_part = refused.apply(&Change::Assign {
            region: "electronics/board.kicad_pcb".into(),
            assigned: Assigned::parse("steel@1").expect("an identity"),
        });
        assert!(not_a_part.expect_err("no part").contains("no region from 04"));
        assert!(refused.apply(&Change::Start(steel())).is_err());
        let empty = MaterialRevision::new("empty", "1").expect("an id");
        assert!(
            refused
                .apply(&Change::Start(empty))
                .expect_err("empty")
                .contains("no property")
        );
        assert_eq!(refused, library, "a refused change leaves the document as it was");

        // A document assigning a revision it does not hold is refused on read.
        let text = String::from_utf8(bytes).expect("text");
        let broken = text.replace("\"revision\": \"1\"\n", "\"revision\": \"9\"\n");
        assert_ne!(broken, text);
        assert!(Library::read(broken.as_bytes()).is_err());
    }

    /// 06, "Treat friction as a property of a pair under specified conditions": a record names two
    /// held revisions and its conditions, answers in either order inside its range, is never
    /// rewritten, and one material may not state friction of its own.
    #[test]
    fn friction_belongs_to_a_pair_under_its_conditions() {
        let mut library = Library::default();
        library.apply(&Change::Start(steel())).expect("steel starts");
        library
            .apply(&Change::Start(coupon_material()))
            .expect("the polymer starts");
        let before = library.write();
        assert!(!String::from_utf8_lossy(&before).contains("friction"));
        assert_eq!(Library::read(&before).expect("reads"), library);

        let steel = Assigned::parse("steel@1").unwrap();
        let polymer = Assigned::parse("coupon-polymer@1").unwrap();
        let dry = Friction {
            first: polymer.clone(),
            second: steel.clone(),
            static_mu: 0.35,
            kinetic_mu: 0.28,
            uncertainty: 0.03,
            conditions: "dry, Ra 0.8 µm steel, 0.1 m/s, 1 MPa".into(),
            valid_k: (283.15, 313.15),
            evidence: "evidence/materials/pin-on-disc.csv".into(),
        };
        let none = library.friction(&steel, &polymer, 293.15).expect_err("none yet");
        assert!(none.contains("never of either material alone"), "{none}");
        library.apply(&Change::Friction(dry.clone())).expect("recorded");
        // Either order, inside the range.
        assert_eq!(library.friction(&steel, &polymer, 293.15).unwrap(), vec![&dry]);
        assert_eq!(library.friction(&polymer, &steel, 293.15).unwrap(), vec![&dry]);
        let hot = library.friction(&steel, &polymer, 350.).expect_err("outside");
        assert!(hot.contains("outside every recorded range"), "{hot}");
        // Never rewritten; other conditions are another record.
        let again = library.apply(&Change::Friction(Friction {
            static_mu: 0.4,
            first: steel.clone(),
            second: polymer.clone(),
            ..dry.clone()
        }));
        assert!(again.expect_err("same pair, same conditions").contains("never rewritten"));
        let oiled = Friction {
            static_mu: 0.12,
            kinetic_mu: 0.09,
            conditions: "ISO VG 32 oil film, 0.1 m/s, 1 MPa".into(),
            ..dry.clone()
        };
        library.apply(&Change::Friction(oiled.clone())).expect("other conditions");
        assert_eq!(library.friction(&steel, &polymer, 300.).unwrap().len(), 2);
        // Refusals: numbers that cannot be friction, no conditions, an unheld revision.
        for bad in [
            Friction { kinetic_mu: 0.5, conditions: "a".into(), ..dry.clone() },
            Friction { static_mu: f64::NAN, conditions: "b".into(), ..dry.clone() },
            Friction { conditions: " ".into(), ..dry.clone() },
            Friction { evidence: String::new(), conditions: "c".into(), ..dry.clone() },
            Friction {
                second: Assigned::parse("steel@9").unwrap(),
                conditions: "d".into(),
                ..dry.clone()
            },
        ] {
            assert!(library.apply(&Change::Friction(bad)).is_err());
        }
        assert_eq!(library.friction.len(), 2, "a refusal leaves the document as it was");
        // Saved and read back whole.
        let after = library.write();
        assert_eq!(Library::read(&after).expect("reads"), library);
        assert_eq!(Library::read(&after).unwrap().write(), after, "byte-identical");

        // One material alone never states friction.
        let mut alone = MaterialRevision::new("pom", "1").unwrap();
        alone
            .accept(
                entered(
                    "friction_coefficient",
                    0.2,
                    "1",
                    Some(0.02),
                    (280., 320.),
                    Source::Supplier { reference: "datasheet".into() },
                    "1",
                )
                .unwrap(),
            )
            .unwrap();
        let refused = library.apply(&Change::Start(alone)).expect_err("friction of one");
        assert!(refused.contains("record friction for the pair"), "{refused}");
    }

    /// 06, "Follow a prediction from unit cell or grain to a macroscopic property, stating the
    /// averaging assumptions and length scale. Require independent coupon evidence before applying
    /// that estimate to a manufactured part."
    #[test]
    fn a_specimen_estimate_reaches_a_part_only_beside_agreeing_coupons() {
        use crate::properties::elastic::Stiffness;
        use crate::properties::predict;

        let grain = Stiffness::cubic(168.4, 121.4, 75.4, "GPa").expect("copper-like grain");
        let revision = |r: &str, coupon: Option<(f64, Source)>| {
            let mut m = MaterialRevision::new("copper", r).unwrap();
            let predicted = predict::elastic(
                &grain,
                "C11 168.4, C12 121.4, C44 75.4 GPa",
                "evidence/cu-elastic-run.json",
                r,
                (250., 350.),
                30e-6,
            )
            .expect("predicted");
            for imported in &predicted {
                m.accept_imported(imported).expect("accepted");
            }
            if let Some((value, source)) = coupon {
                m.accept(
                    entered("youngs_modulus.coupon", value, "Pa", Some(2e9), (250., 350.), source, r)
                        .unwrap(),
                )
                .unwrap();
            }
            m
        };

        let first = revision("1", None);
        assert_eq!(first.properties.len(), 3);
        let young = &first.properties["youngs_modulus"];
        assert_eq!(young.basis, Basis::Estimated);
        assert!(young.uncertainty.unwrap() > 0., "the Voigt–Reuss gap is the uncertainty");
        let original = &first.originals["youngs_modulus"];
        assert!(original.preparation.contains("Hill average"), "{}", original.preparation);
        assert!(original.preparation.contains("Voigt") && original.preparation.contains("Reuss"));
        assert!(original.limits.contains("length scale"), "{}", original.limits);
        let estimate = young.value;
        assert!(estimate > 1e11 && estimate < 1.5e11, "{estimate}");
        assert!(
            predict::elastic(&grain, "x", "run", "1", (250., 350.), 0.).is_err(),
            "a grain has a size"
        );

        let mut library = Library::default();
        library.apply(&Change::Start(first.clone())).unwrap();
        let region = "mechanical/plate.json";
        let assign = |library: &mut Library, r: &str| {
            library
                .apply(&Change::Assign {
                    region: region.into(),
                    assigned: Assigned::parse(&format!("copper@{r}")).unwrap(),
                })
                .unwrap();
        };
        assign(&mut library, "1");
        let at = OperatingPoint::at(293.15);
        // The material alone answers the estimate; the part does not, without coupons.
        assert!(query(&first, "youngs_modulus", None, 293.15).value().is_some());
        let alone = property_of(&library, region, "youngs_modulus", None, at);
        assert!(alone.answer.value().is_none());
        assert!(alone.summary().contains("independent coupon evidence"), "{}", alone.summary());

        let measured = || Source::Measured {
            coupon: "evidence/cu-tensile.csv".into(),
        };
        library
            .apply(&Change::Revise(revision("2", Some((estimate + 1e9, measured())))))
            .unwrap();
        assign(&mut library, "2");
        let agreed = property_of(&library, region, "youngs_modulus", None, at);
        assert_eq!(agreed.answer.value(), Some(estimate), "{}", agreed.summary());

        library
            .apply(&Change::Revise(revision("3", Some((estimate * 0.5, measured())))))
            .unwrap();
        assign(&mut library, "3");
        let apart = property_of(&library, region, "youngs_modulus", None, at);
        assert!(apart.summary().contains("more than twice"), "{}", apart.summary());

        let supplier = Source::Supplier {
            reference: "datasheet".into(),
        };
        library
            .apply(&Change::Revise(revision("4", Some((estimate, supplier)))))
            .unwrap();
        assign(&mut library, "4");
        let unmeasured = property_of(&library, region, "youngs_modulus", None, at);
        assert!(unmeasured.summary().contains("not measured"), "{}", unmeasured.summary());
        // A value that is not a specimen estimate passes as before.
        assert!(property_of(&library, region, "youngs_modulus.coupon", None, at)
            .answer
            .value()
            .is_some());
    }
}

