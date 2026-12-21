//! Material revisions as a design uses them (Ailuros 06): a property carries its unit, its
//! validity interval and its uncertainty, and says explicitly when it cannot answer.
//!
//! - **All three before acceptance.** [`MaterialRevision::accept`] refuses a value with no unit,
//!   no valid temperature range or no uncertainty, naming it. A number alone is not a property.
//! - **Never extrapolated.** [`query`] outside a property's `valid_k` answers
//!   [`Answer::Unavailable`] with the interval it is outside of. Removing a property does not make
//!   it zero: the dependent study is told which input it lacks ([`missing`]).
//! - **The original is never discarded.** [`Imported`] keeps the SI property *and* the
//!   [`OriginalValue`]: the text as supplied, its unit, the preparation, the orientation and the
//!   stated limits.
//! - **An operating point.** [`query_at`] answers at an [`OperatingPoint`]: a temperature and a
//!   pressure. A property imported with stated pressure limits ([`Property::valid_pa`]) is
//!   unavailable outside them, exactly as outside its temperature range; one stated without them
//!   holds at any pressure. [`query`] is the same question at the standard atmosphere.
//! - **Direction.** A property with no declared axis is isotropic and a direction is ignored. A
//!   property with a declared axis answers along that axis; a perpendicular query is answered by
//!   the companion property `<name>.transverse` when one was measured, and otherwise is
//!   unavailable. Rotating a ply therefore changes the directional response while mass does not
//!   move.
//! - **Measured, estimated or assumed.** Every property states its [`Basis`], kept apart from
//!   where it came from: a coupon measurement is measured, a specimen computation an estimate, an
//!   assumption ([`Source::Assumed`]) says why it is assumed, and a supplier's value is measured
//!   (a certificate of this lot) or an estimate (a typical value). A basis its source contradicts
//!   is refused ([`Property::validate`]); [`MaterialRevision::by_basis`] lists them apart.
//! - **A grade and its lot.** A revision may be linked to the [`Grade`] of stock it describes:
//!   lot, supplier evidence, composition, process, treatment, orientation, environment, date and
//!   permitted uses ([`MaterialRevision::link_grade`]).
//! - **On disk** ([`MaterialRevision::to_json`], [`from_json`]): schema `lince.material/1`,
//!   unknown fields refused, units explicit, and a no-op round trip byte-identical. An imported
//!   value keeps its [`OriginalValue`] in the revision ([`MaterialRevision::originals`]). The raw
//!   coupon observations stay apart, for `evidence/` ([`Coupon`], [`read_csv`],
//!   [`read_metadata`]).
//!
//! SI throughout: kelvin, metres, kilograms, seconds.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::grade::Grade;
use crate::Result;

/// The versioned encoding of a material revision under `materials/`.
pub const SCHEMA: &str = "lince.material/1";

/// Where a value came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Supplier { reference: String },
    Measured { coupon: String },
    Specimen { run: String },
    /// No evidence: a value the builder assumes, with the reason it is assumed.
    Assumed { reason: String },
}

impl Source {
    pub fn word(&self) -> &'static str {
        match self {
            Self::Supplier { .. } => "supplier",
            Self::Measured { .. } => "measured",
            Self::Specimen { .. } => "specimen",
            Self::Assumed { .. } => "assumed",
        }
    }

    /// The identity of the evidence behind the value: the supplier's reference, the coupon or the
    /// specimen run; for an assumption, why it is assumed.
    pub fn evidence(&self) -> &str {
        match self {
            Self::Supplier { reference } => reference,
            Self::Measured { coupon } => coupon,
            Self::Specimen { run } => run,
            Self::Assumed { reason } => reason,
        }
    }
}

/// What a value rests on, kept apart from where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Basis {
    /// Observed on this material: a coupon measured here, or a supplier's certificate of the lot.
    Measured,
    /// Derived or typical: a specimen computation, or a supplier's nominal value.
    Estimated,
    /// Taken without evidence, with the reason stated.
    Assumed,
}

impl Basis {
    pub const ALL: [Basis; 3] = [Basis::Measured, Basis::Estimated, Basis::Assumed];

    pub fn word(self) -> &'static str {
        match self {
            Basis::Measured => "measured",
            Basis::Estimated => "estimated",
            Basis::Assumed => "assumed",
        }
    }

    /// Reads `measured`, `estimated` or `assumed`.
    pub fn parse(text: &str) -> Result<Basis> {
        Basis::ALL
            .into_iter()
            .find(|b| b.word() == text.trim())
            .ok_or_else(|| {
                format!(
                    "{:?} is no basis: a value is measured, estimated or assumed",
                    text.trim()
                )
            })
    }

    /// The basis a value from `source` has when none is stated: a supplier's value is taken as a
    /// typical one, an estimate, unless it is stated as measured on the lot.
    pub fn implied_by(source: &Source) -> Basis {
        match source {
            Source::Measured { .. } => Basis::Measured,
            Source::Supplier { .. } | Source::Specimen { .. } => Basis::Estimated,
            Source::Assumed { .. } => Basis::Assumed,
        }
    }

    /// Whether a value from `source` may rest on this basis: only a supplier's value may be
    /// either measured or estimated; every other source has exactly one.
    pub fn fits(self, source: &Source) -> bool {
        match source {
            Source::Supplier { .. } => matches!(self, Basis::Measured | Basis::Estimated),
            other => self == Basis::implied_by(other),
        }
    }

    /// Whether this basis is at least as strong as `weakest`: measured, then estimated, then
    /// assumed.
    pub fn at_least(self, weakest: Basis) -> bool {
        self <= weakest
    }
}

/// A property with its unit, its validity interval and its uncertainty. A value outside the
/// interval is unavailable, never extrapolated.
#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub uncertainty: Option<f64>,
    pub valid_k: (f64, f64),
    /// The pressures the value was stated for, Pa, when its source states them; `None` holds at
    /// any pressure.
    pub valid_pa: Option<(f64, f64)>,
    pub source: Source,
    /// Measured, estimated or assumed; never contradicting [`Self::source`].
    pub basis: Basis,
    pub revision: String,
}

impl Property {
    /// A property whose unit, valid range and uncertainty were all entered.
    pub fn new(
        name: &str,
        unit: &str,
        value: f64,
        uncertainty: f64,
        valid_k: (f64, f64),
        source: Source,
        revision: &str,
    ) -> Result<Property> {
        let p = Property {
            name: name.to_owned(),
            unit: unit.to_owned(),
            value,
            uncertainty: Some(uncertainty),
            valid_k,
            valid_pa: None,
            basis: Basis::implied_by(&source),
            source,
            revision: revision.to_owned(),
        };
        p.validate()?;
        Ok(p)
    }

    /// This property resting on `basis`, refused when its source contradicts it.
    pub fn resting_on(mut self, basis: Basis) -> Result<Property> {
        self.basis = basis;
        self.validate()?;
        Ok(self)
    }

    /// Checks the three things a value needs before it can be accepted, and names what is absent.
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.revision.trim().is_empty() {
            return Err("a property needs a name and a revision".into());
        }
        if self.unit.trim().is_empty() {
            return Err(format!("{}: a value with no unit cannot be accepted", self.name));
        }
        if !self.value.is_finite() {
            return Err(format!("{}: the value is not finite", self.name));
        }
        let (lo, hi) = self.valid_k;
        if !lo.is_finite() || !hi.is_finite() || lo <= 0. || hi < lo {
            return Err(format!(
                "{}: the valid temperature range {lo}–{hi} K is not an interval above 0 K",
                self.name
            ));
        }
        if let Some((lo, hi)) = self.valid_pa
            && (!lo.is_finite() || !hi.is_finite() || lo < 0. || hi < lo)
        {
            return Err(format!(
                "{}: the valid pressure range {lo}–{hi} Pa is not an interval from 0 Pa",
                self.name
            ));
        }
        if !self.basis.fits(&self.source) {
            return Err(format!(
                "{}: a {} value cannot be {}: {}",
                self.name,
                self.source.word(),
                self.basis.word(),
                match &self.source {
                    Source::Supplier { .. } => {
                        "a supplier's value is measured on the lot or an estimate; enter an \
                         assumption as assumed"
                    }
                    Source::Measured { .. } => "a coupon measurement is measured",
                    Source::Specimen { .. } => "a specimen computation is an estimate",
                    Source::Assumed { .. } => "an assumption is assumed",
                }
            ));
        }
        match self.uncertainty {
            None => Err(format!(
                "{}: enter the uncertainty before accepting the value",
                self.name
            )),
            Some(u) if !u.is_finite() || u < 0. => {
                Err(format!("{}: the uncertainty {u} is not a magnitude", self.name))
            }
            Some(_) => Ok(()),
        }
    }

    /// Whether `at_k` is inside this property's validity interval.
    pub fn holds_at(&self, at_k: f64) -> bool {
        (self.valid_k.0..=self.valid_k.1).contains(&at_k)
    }

    /// Whether `pa` is inside this property's stated pressures; a property stated without them
    /// holds at any pressure.
    pub fn holds_at_pa(&self, pa: f64) -> bool {
        self.valid_pa
            .is_none_or(|(lo, hi)| (lo..=hi).contains(&pa))
    }
}

/// Where a property is asked for: a temperature, K, and a pressure, Pa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OperatingPoint {
    pub kelvin: f64,
    pub pascal: f64,
}

impl OperatingPoint {
    /// The standard atmosphere, Pa.
    pub const STANDARD_PA: f64 = 101_325.;

    /// `kelvin` at the standard atmosphere.
    pub fn at(kelvin: f64) -> OperatingPoint {
        OperatingPoint {
            kelvin,
            pascal: Self::STANDARD_PA,
        }
    }
}

/// A relation, for a property that depends on an operating point.
#[derive(Clone, Debug, PartialEq)]
pub enum Relation {
    Constant(f64),
    Linear { at_k: f64, value: f64, per_k: f64 },
    Table {
        input_unit: String,
        output_unit: String,
        points: Vec<[f64; 2]>,
    },
}

impl Relation {
    /// The relation at `at_k`, or why it cannot answer there. A table is interpolated inside its
    /// own points and never beyond them.
    pub fn at(&self, at_k: f64) -> Result<f64> {
        match self {
            Self::Constant(value) => Ok(*value),
            Self::Linear { at_k: t0, value, per_k } => Ok(value + per_k * (at_k - t0)),
            Self::Table { points, input_unit, .. } => {
                if input_unit != "K" {
                    return Err(format!("a table in {input_unit} is not a function of kelvin"));
                }
                let first = points.first().ok_or("an empty table answers nothing")?;
                let last = points.last().ok_or("an empty table answers nothing")?;
                if at_k < first[0] || at_k > last[0] {
                    return Err(format!(
                        "{at_k} K is outside the table's {}–{} K",
                        first[0], last[0]
                    ));
                }
                for pair in points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if at_k >= a[0] && at_k <= b[0] {
                        if b[0] == a[0] {
                            return Ok(a[1]);
                        }
                        let f = (at_k - a[0]) / (b[0] - a[0]);
                        return Ok(a[1] + f * (b[1] - a[1]));
                    }
                }
                Ok(last[1])
            }
        }
    }

    fn validate(&self, name: &str) -> Result<()> {
        match self {
            Self::Constant(v) if !v.is_finite() => {
                Err(format!("{name}: the constant is not finite"))
            }
            Self::Linear { at_k, value, per_k }
                if !at_k.is_finite() || !value.is_finite() || !per_k.is_finite() || *at_k <= 0. =>
            {
                Err(format!("{name}: the linear relation is not finite above 0 K"))
            }
            Self::Table { input_unit, output_unit, points } => {
                if input_unit.trim().is_empty() || output_unit.trim().is_empty() {
                    return Err(format!("{name}: a table needs both of its units"));
                }
                if points.len() < 2 || points.len() > 4096 {
                    return Err(format!("{name}: a table holds 2 to 4096 points"));
                }
                if points.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(format!("{name}: a table point is not finite"));
                }
                if points.windows(2).any(|p| p[1][0] < p[0][0]) {
                    return Err(format!("{name}: a table's inputs must not decrease"));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// One immutable revision of a material: its accepted properties, the relations that depend on an
/// operating point, and the axes its directional properties were measured along.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialRevision {
    pub id: String,
    pub revision: String,
    pub properties: BTreeMap<String, Property>,
    pub relations: BTreeMap<String, Relation>,
    pub directions: BTreeMap<String, [f64; 3]>,
    /// The value each imported property was converted from, exactly as it was supplied, with its
    /// preparation, orientation and limits. A property entered in SI has none.
    pub originals: BTreeMap<String, OriginalValue>,
    /// Digest of the original project member for each locally witnessed value.
    pub evidence_sha256: BTreeMap<String, String>,
    /// Actual member digests at this project revision. Standalone specimen
    /// research can inspect an estimate without applying it to a part.
    pub(super) project_evidence: Option<BTreeMap<String, String>>,
    /// The grade and lot of stock this revision describes, when one is linked.
    pub grade: Option<Grade>,
}

impl MaterialRevision {
    pub fn new(id: &str, revision: &str) -> Result<MaterialRevision> {
        if id.trim().is_empty() || revision.trim().is_empty() {
            return Err("a material needs an identifier and a revision".into());
        }
        Ok(MaterialRevision {
            id: id.to_owned(),
            revision: revision.to_owned(),
            properties: BTreeMap::new(),
            relations: BTreeMap::new(),
            directions: BTreeMap::new(),
            originals: BTreeMap::new(),
            evidence_sha256: BTreeMap::new(),
            project_evidence: None,
            grade: None,
        })
    }

    /// Links the grade and lot of stock this revision describes, refused unless every link is
    /// there ([`Grade::validate`]); a linked grade is replaced.
    pub fn link_grade(&mut self, grade: Grade) -> Result<()> {
        grade.validate()?;
        self.grade = Some(grade);
        Ok(())
    }

    /// The names of its properties by basis: the measured ones, the estimates and the
    /// assumptions, each list in name order, every basis present even when empty.
    pub fn by_basis(&self) -> BTreeMap<Basis, Vec<String>> {
        let mut out: BTreeMap<Basis, Vec<String>> =
            Basis::ALL.into_iter().map(|b| (b, Vec::new())).collect();
        for (name, p) in &self.properties {
            out.entry(p.basis).or_default().push(name.clone());
        }
        out
    }

    /// [`Self::by_basis`] as a builder reads it: `measured: density · estimated: — · assumed:
    /// thermal_conductivity`.
    pub fn basis_text(&self) -> String {
        self.by_basis()
            .into_iter()
            .map(|(b, names)| {
                let names = if names.is_empty() {
                    "—".to_owned()
                } else {
                    names.join(", ")
                };
                format!("{}: {names}", b.word())
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Accepts a value: its unit, valid range and uncertainty are all checked first. A value
    /// entered this way replaces any imported one of the same name, and that one's original.
    pub fn accept(&mut self, property: Property) -> Result<()> {
        property.validate()?;
        self.originals.remove(&property.name);
        self.evidence_sha256.remove(&property.name);
        self.properties.insert(property.name.clone(), property);
        Ok(())
    }

    /// Attach a read-only view of the evidence available in this project.
    /// The snapshot is never serialized or used to replace a recorded pin.
    pub fn bind_evidence(&mut self, digest: impl Fn(&Property) -> Option<String>) {
        let observed = !self.evidence_sha256.is_empty()
            || self.properties.values().any(|p| matches!(p.source, Source::Specimen { .. }));
        self.project_evidence = observed
            .then(|| self.properties.values().filter_map(|p| {
                if !matches!(p.source, Source::Measured { .. } | Source::Specimen { .. }) {
                    return None;
                }
                digest(p).map(|hash| (p.name.clone(), hash))
            }).collect());
    }

    /// Bind one measured or computed property to the exact project evidence
    /// read when the property was entered. Replacing a value clears its pin.
    pub fn pin_evidence(&mut self, name: &str, digest: &str) -> Result<()> {
        let Some(p) = self.properties.get(name) else {
            return Err(format!("{name}: no property to bind to this evidence"));
        };
        if !matches!(p.source, Source::Measured { .. } | Source::Specimen { .. })
            || digest.len() != 64
            || !digest.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(format!("{name}: expected a measured or specimen source and its SHA-256"));
        }
        self.evidence_sha256.insert(name.to_owned(), digest.to_owned());
        Ok(())
    }

    /// Accepts an imported value, keeping its original alongside the SI one.
    pub fn accept_imported(&mut self, imported: &Imported) -> Result<()> {
        imported.original.validate(&imported.si.name)?;
        self.accept(imported.si.clone())?;
        self.originals
            .insert(imported.si.name.clone(), imported.original.clone());
        Ok(())
    }

    pub fn relate(&mut self, name: &str, relation: Relation) -> Result<()> {
        relation.validate(name)?;
        self.relations.insert(name.to_owned(), relation);
        Ok(())
    }

    /// Declares the axis a directional property was measured along. The axis is stored as the unit
    /// vector it names.
    pub fn direct(&mut self, name: &str, axis: [f64; 3]) -> Result<()> {
        let length = checked_axis(name, axis)?;
        self.directions
            .insert(name.to_owned(), axis.map(|v| v / length));
        Ok(())
    }

    /// Declares the axis exactly as it was saved, without renormalising it: a no-op round trip of
    /// `materials/` must not move a single bit. [`query`] normalises both sides itself.
    pub fn direct_exactly(&mut self, name: &str, axis: [f64; 3]) -> Result<()> {
        checked_axis(name, axis)?;
        self.directions.insert(name.to_owned(), axis);
        Ok(())
    }

    /// Removes a property. The value is gone, not zero: a later query says it is unavailable.
    pub fn remove(&mut self, name: &str) -> Option<Property> {
        self.relations.remove(name);
        self.originals.remove(name);
        self.evidence_sha256.remove(name);
        self.properties.remove(name)
    }

    /// The identity a dependent result pins: `<id>@<revision>`.
    pub fn identity(&self) -> String {
        format!("{}@{}", self.id, self.revision)
    }

    /// The versioned `materials/` encoding.
    pub fn to_json(&self) -> Vec<u8> {
        let wire = WireMaterial {
            schema: SCHEMA.to_owned(),
            id: self.id.clone(),
            revision: self.revision.clone(),
            properties: self
                .properties
                .iter()
                .map(|(k, v)| (k.clone(), WireProperty::of(v)))
                .collect(),
            relations: self
                .relations
                .iter()
                .map(|(k, v)| (k.clone(), WireRelation::of(v)))
                .collect(),
            directions: self.directions.clone(),
            originals: self.originals.clone(),
            evidence_sha256: self.evidence_sha256.clone(),
            grade: self.grade.clone(),
        };
        serde_json::to_vec(&wire).unwrap_or_default()
    }
}

/// Reads a material revision. An unknown field, schema, source kind or relation kind is refused
/// by name.
pub fn from_json(bytes: &[u8]) -> Result<MaterialRevision> {
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("a material revision exceeds 4 MiB".into());
    }
    let wire: WireMaterial = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if wire.schema != SCHEMA {
        return Err(format!("expected schema {SCHEMA}, found {}", wire.schema));
    }
    let mut material = MaterialRevision::new(&wire.id, &wire.revision)?;
    for (name, p) in &wire.properties {
        let property = p.property(name)?;
        property.validate()?;
        material.properties.insert(name.clone(), property);
    }
    for (name, r) in &wire.relations {
        let relation = r.relation(name)?;
        relation.validate(name)?;
        material.relations.insert(name.clone(), relation);
    }
    for (name, axis) in &wire.directions {
        material.direct_exactly(name, *axis)?;
    }
    for (name, digest) in wire.evidence_sha256 {
        material.pin_evidence(&name, &digest)?;
    }
    for (name, original) in wire.originals {
        if !material.properties.contains_key(&name) {
            return Err(format!(
                "{name}: an original is kept for a property the revision does not hold"
            ));
        }
        original.validate(&name)?;
        material.originals.insert(name, original);
    }
    if let Some(grade) = wire.grade {
        material.link_grade(grade)?;
    }
    Ok(material)
}

/// The length of a declared axis, refused when it is not a direction.
fn checked_axis(name: &str, axis: [f64; 3]) -> Result<f64> {
    let length = length_of(axis);
    if !length.is_finite() || length <= 0. {
        return Err(format!("{name}: a direction needs a nonzero axis"));
    }
    Ok(length)
}

/// What a query answers, including explicitly that it cannot.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Value {
        value: f64,
        unit: String,
        uncertainty: Option<f64>,
    },
    Unavailable {
        property: String,
        reason: String,
    },
}

impl Answer {
    pub fn value(&self) -> Option<f64> {
        match self {
            Self::Value { value, .. } => Some(*value),
            Self::Unavailable { .. } => None,
        }
    }

    /// The reason a query could not be answered, for a study that must name its missing input.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Value { .. } => None,
            Self::Unavailable { reason, .. } => Some(reason),
        }
    }
}

#[cfg(feature = "measure")]
thread_local! {
    static QUERIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Material evaluations on this thread. A synchronous study can read the
/// interval at its boundaries without charging unrelated work on other threads.
#[cfg(feature = "measure")]
pub fn query_count() -> u64 {
    QUERIES.get()
}

/// The value of `property` for `direction` at `at_k` and the standard atmosphere, or exactly why
/// there is none ([`query_at`]).
pub fn query(
    m: &MaterialRevision,
    property: &str,
    direction: Option<[f64; 3]>,
    at_k: f64,
) -> Answer {
    query_at(m, property, direction, OperatingPoint::at(at_k))
}

/// The value of `property` for `direction` at the operating point `at`, or exactly why there is
/// none: the query 07, 08 and 12 ask of a material revision.
///
/// A relation of the same name refines the property it belongs to and answers in that property's
/// unit; a relation with no such property cannot answer, because a number with no unit is not a
/// property. The property's validity interval gates both, and its stated pressures, when it has
/// them, gate it the same way.
pub fn query_at(
    m: &MaterialRevision,
    property: &str,
    direction: Option<[f64; 3]>,
    at: OperatingPoint,
) -> Answer {
    let raw = value_at(m, property, direction, at);
    if m.project_evidence.is_some() {
        super::library::coupon_gate(m, property, direction, at, raw)
    } else {
        raw
    }
}

/// Resolve a single value. The coupon gate uses this for the witness itself
/// so an untrusted chain of ".coupon" names cannot recurse.
pub(super) fn value_at(
    m: &MaterialRevision,
    property: &str,
    direction: Option<[f64; 3]>,
    at: OperatingPoint,
) -> Answer {
    #[cfg(feature = "measure")]
    QUERIES.set(QUERIES.get().wrapping_add(1));
    let at_k = at.kelvin;
    if !at.pascal.is_finite() || at.pascal < 0. {
        return Answer::Unavailable {
            property: property.to_owned(),
            reason: format!("{} Pa is not an operating pressure", at.pascal),
        };
    }
    if !at_k.is_finite() || at_k <= 0. {
        return Answer::Unavailable {
            property: property.to_owned(),
            reason: format!("{at_k} K is not an operating point"),
        };
    }
    let name = match (direction, m.directions.get(property)) {
        // A property with no declared axis is isotropic: the direction does not change it.
        (_, None) | (None, Some(_)) => property.to_owned(),
        (Some(d), Some(axis)) => {
            let (dl, al) = (length_of(d), length_of(*axis));
            if !(dl > 0. && al > 0.) {
                return Answer::Unavailable {
                    property: property.to_owned(),
                    reason: "the queried direction is not a direction".into(),
                };
            }
            let cosine = (d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2]) / (dl * al);
            if cosine.abs() >= 1. - 1e-9 {
                property.to_owned()
            } else if cosine.abs() <= 1e-9 {
                format!("{property}.transverse")
            } else {
                return Answer::Unavailable {
                    property: property.to_owned(),
                    reason: format!(
                        "measured along [{}, {}, {}], not along [{}, {}, {}]",
                        axis[0], axis[1], axis[2], d[0], d[1], d[2]
                    ),
                };
            }
        }
    };
    let stored = m.properties.get(&name);
    if let Some(p) = stored
        && !p.holds_at(at_k)
    {
        return Answer::Unavailable {
            property: name,
            reason: format!(
                "{at_k} K is outside the valid {}–{} K and is never extrapolated",
                p.valid_k.0, p.valid_k.1
            ),
        };
    }
    if let Some(p) = stored
        && !p.holds_at_pa(at.pascal)
    {
        let (lo, hi) = p.valid_pa.unwrap_or_default();
        return Answer::Unavailable {
            property: name,
            reason: format!(
                "{} Pa is outside the stated {lo}–{hi} Pa and is never extrapolated",
                at.pascal
            ),
        };
    }
    match (m.relations.get(&name), stored) {
        (Some(relation), Some(p)) => match relation.at(at_k) {
            Ok(value) => Answer::Value {
                value,
                unit: p.unit.clone(),
                uncertainty: p.uncertainty,
            },
            Err(reason) => Answer::Unavailable {
                property: name,
                reason,
            },
        },
        (Some(Relation::Table { output_unit, .. }), None) => {
            match m.relations[&name].at(at_k) {
                Ok(value) => Answer::Value {
                    value,
                    unit: output_unit.clone(),
                    uncertainty: None,
                },
                Err(reason) => Answer::Unavailable {
                    property: name,
                    reason,
                },
            }
        }
        (Some(_), None) => Answer::Unavailable {
            property: name.clone(),
            reason: format!(
                "the relation {name} states no unit: declare the property it refines"
            ),
        },
        (None, Some(p)) => Answer::Value {
            value: p.value,
            unit: p.unit.clone(),
            uncertainty: p.uncertainty,
        },
        (None, None) => Answer::Unavailable {
            property: name.clone(),
            reason: format!(
                "{} holds no value, relation or measurement for {name}",
                m.identity()
            ),
        },
    }
}

/// The length of a direction vector.
fn length_of(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// The inputs a study needs that this revision cannot supply at `at_k`, by name. A study reports
/// exactly these rather than running with a zero.
pub fn missing(m: &MaterialRevision, required: &[&str], at_k: f64) -> Vec<String> {
    required
        .iter()
        .filter(|name| query(m, **name, None, at_k).value().is_none())
        .map(|name| (*name).to_owned())
        .collect()
}

/// A value exactly as it was supplied, kept beside the converted one for ever.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalValue {
    pub text: String,
    pub unit: String,
    pub preparation: String,
    pub orientation: Option<[f64; 3]>,
    pub limits: String,
}

impl OriginalValue {
    /// Refuses an original that does not say what was supplied, how it was prepared and within
    /// which limits.
    pub fn validate(&self, name: &str) -> Result<()> {
        if [&self.text, &self.unit, &self.preparation, &self.limits]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            return Err(format!(
                "{name}: an original keeps its text, unit, preparation and limits"
            ));
        }
        if let Some(axis) = self.orientation {
            checked_axis(name, axis)?;
        }
        Ok(())
    }
}

/// An imported value: converted to SI, with its original retained.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub si: Property,
    pub original: OriginalValue,
}

/// `value` in `unit` as an SI magnitude and the SI unit it is in. The table is the whole of what
/// this crate converts: an unlisted unit is refused rather than assumed.
pub fn to_si(value: f64, unit: &str) -> Result<(f64, &'static str)> {
    let table: [(&str, f64, &'static str); 19] = [
        ("1", 1., "1"),
        ("kg/m3", 1., "kg/m3"),
        ("g/cm3", 1000., "kg/m3"),
        ("Pa", 1., "Pa"),
        ("kPa", 1e3, "Pa"),
        ("MPa", 1e6, "Pa"),
        ("GPa", 1e9, "Pa"),
        ("N/mm2", 1e6, "Pa"),
        ("W/(m K)", 1., "W/(m K)"),
        ("W/(cm K)", 100., "W/(m K)"),
        ("S/m", 1., "S/m"),
        ("MS/m", 1e6, "S/m"),
        ("ohm m", 1., "ohm m"),
        ("uohm cm", 1e-8, "ohm m"),
        ("J/(kg K)", 1., "J/(kg K)"),
        ("1/K", 1., "1/K"),
        ("ppm/K", 1e-6, "1/K"),
        ("J/K", 1., "J/K"),
        ("K", 1., "K"),
    ];
    let (_, factor, si) = table
        .into_iter()
        .find(|(name, _, _)| *name == unit)
        .ok_or_else(|| format!("no conversion is defined for the unit {unit}"))?;
    let converted = value * factor;
    if !converted.is_finite() {
        return Err(format!("{value} {unit} is outside the numerical range"));
    }
    Ok((converted, si))
}

/// Converts a supplied value to SI while retaining the original, its source, preparation,
/// orientation and limits. A row with no unit, no range or no uncertainty is refused by name.
pub fn import(
    name: &str,
    original: OriginalValue,
    uncertainty: Option<f64>,
    valid_k: (f64, f64),
    source: Source,
    revision: &str,
) -> Result<Imported> {
    if original.unit.trim().is_empty() {
        return Err(format!("{name}: the original value states no unit"));
    }
    let text = original.text.trim();
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{name}: {text} is not a number"))?;
    let uncertainty =
        uncertainty.ok_or_else(|| format!("{name}: the row states no uncertainty"))?;
    if original.preparation.trim().is_empty() || original.limits.trim().is_empty() {
        return Err(format!(
            "{name}: the row states no preparation or no limits"
        ));
    }
    let (converted, unit) = to_si(value, &original.unit)?;
    let (factor, _) = to_si(1., &original.unit)?;
    let si = Property::new(
        name,
        unit,
        converted,
        uncertainty * factor,
        valid_k,
        source,
        revision,
    )?;
    Ok(Imported { si, original })
}

/// One use of a material revision by one occurrence. A comparison accepted against this exact
/// revision goes stale as soon as the occurrence is reassigned; the other copies keep theirs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub occurrence: String,
    pub region: String,
    pub material: String,
    pub revision: String,
}

impl Assignment {
    pub fn new(occurrence: &str, region: &str, m: &MaterialRevision) -> Assignment {
        Assignment {
            occurrence: occurrence.to_owned(),
            region: region.to_owned(),
            material: m.id.clone(),
            revision: m.revision.clone(),
        }
    }

    /// Whether a result recorded for this assignment is stale against `m`.
    pub fn stale_against(&self, m: &MaterialRevision) -> bool {
        self.material != m.id || self.revision != m.revision
    }
}

/// One coupon's raw observations, in the units of its numeric headers. Kept in `evidence/`,
/// apart from the revision it supports.
#[derive(Clone, Debug, PartialEq)]
pub struct Coupon {
    pub sample_id: String,
    pub length_mm: f64,
    pub width_mm: f64,
    pub thickness_mm: f64,
    pub mass_g: f64,
}

/// The absolute error bounds that came with the observations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub length_mm: f64,
    pub width_mm: f64,
    pub thickness_mm: f64,
    pub mass_g: f64,
}

/// The conditions and uncertainty model paired with a CSV table.
#[derive(Clone, Debug, PartialEq)]
pub struct Observations {
    pub source: String,
    pub revision: u32,
    pub temperature_c: f64,
    pub bounds: Bounds,
    /// How the samples were conditioned before measuring (`48 h at 23 °C, 50 % RH`), when stated.
    pub conditioning: Option<String>,
    /// The instruments and their calibration (`caliper C-12 calibrated 2026-03-01`), when stated.
    pub calibration: Option<String>,
}

/// A coupon's density as an interval, rounded outwards to whole kg/m³.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensityBand {
    pub volume_cm3: f64,
    pub nominal_kg_m3: f64,
    pub low_kg_m3: f64,
    pub high_kg_m3: f64,
}

/// How a measured band sits against a test band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The whole measured interval fits the test band.
    Inside,
    /// They overlap: the measurement decides nothing by itself.
    Uncertain,
    /// They do not meet.
    Outside,
}

impl DensityBand {
    /// How this band stands against a test band, in kg/m³.
    pub fn against(&self, low: f64, high: f64) -> Standing {
        if self.low_kg_m3 >= low && self.high_kg_m3 <= high {
            Standing::Inside
        } else if self.high_kg_m3 < low || self.low_kg_m3 > high {
            Standing::Outside
        } else {
            Standing::Uncertain
        }
    }
}

/// The density of a rectangular coupon with absolute bounds: the nominal value, and the interval
/// from the least mass over the greatest volume and the greatest mass over the least volume,
/// rounded outwards.
pub fn density_band(c: &Coupon, b: &Bounds) -> Result<DensityBand> {
    let dimensions = [
        (c.length_mm, b.length_mm),
        (c.width_mm, b.width_mm),
        (c.thickness_mm, b.thickness_mm),
    ];
    if dimensions
        .iter()
        .any(|(v, e)| !v.is_finite() || !e.is_finite() || *v <= 0. || *e < 0. || *e >= *v)
        || !c.mass_g.is_finite()
        || c.mass_g <= 0.
        || !b.mass_g.is_finite()
        || b.mass_g < 0.
        || b.mass_g >= c.mass_g
    {
        return Err(format!(
            "{}: a coupon needs positive dimensions and mass with smaller bounds",
            c.sample_id
        ));
    }
    let volume = |pick: fn(f64, f64) -> f64| -> f64 {
        dimensions
            .iter()
            .map(|(v, e)| pick(*v, *e))
            .product::<f64>()
            * 1e-9
    };
    let nominal_volume = volume(|v, _| v);
    let largest = volume(|v, e| v + e);
    let smallest = volume(|v, e| v - e);
    let low = (c.mass_g - b.mass_g) * 1e-3 / largest;
    let high = (c.mass_g + b.mass_g) * 1e-3 / smallest;
    if ![nominal_volume, largest, smallest, low, high]
        .iter()
        .all(|v| v.is_finite() && *v > 0.)
    {
        return Err(format!("{}: the density is outside the numerical range", c.sample_id));
    }
    Ok(DensityBand {
        volume_cm3: nominal_volume * 1e6,
        nominal_kg_m3: c.mass_g * 1e-3 / nominal_volume,
        low_kg_m3: low.floor(),
        high_kg_m3: high.ceil(),
    })
}

/// Reads the coupon table: UTF-8 CSV with the units in its numeric headers.
pub fn read_csv(text: &str) -> Result<Vec<Coupon>> {
    const HEADER: &str = "sample_id,length_mm,width_mm,thickness_mm,mass_g";
    if text.len() > 1024 * 1024 {
        return Err("a coupon table exceeds 1 MiB".into());
    }
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = lines.next().ok_or("the coupon table is empty")?;
    if header.trim() != HEADER {
        return Err(format!(
            "expected the header {HEADER}, found {}",
            header.trim()
        ));
    }
    let mut out = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.trim().split(',').collect();
        let [id, length, width, thickness, mass] = fields.as_slice() else {
            return Err(format!("row {line} does not have the five columns"));
        };
        let number = |text: &str, column: &str| -> Result<f64> {
            text.trim()
                .parse::<f64>()
                .map_err(|_| format!("{id}: {column} is not a number: {text}"))
        };
        out.push(Coupon {
            sample_id: (*id).trim().to_owned(),
            length_mm: number(length, "length_mm")?,
            width_mm: number(width, "width_mm")?,
            thickness_mm: number(thickness, "thickness_mm")?,
            mass_g: number(mass, "mass_g")?,
        });
    }
    if out.is_empty() {
        return Err("the coupon table has no observations".into());
    }
    Ok(out)
}

/// Reads the JSON metadata paired with a coupon table. Unknown fields are refused.
pub fn read_metadata(bytes: &[u8]) -> Result<Observations> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct WireBounds {
        length_mm: f64,
        width_mm: f64,
        thickness_mm: f64,
        mass_g: f64,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wire {
        source: String,
        revision: u32,
        #[serde(rename = "temperature_C")]
        temperature_c: f64,
        absolute_bounds: WireBounds,
        /// Optional, so metadata written before them still reads.
        #[serde(default)]
        conditioning: Option<String>,
        #[serde(default)]
        calibration: Option<String>,
    }
    let wire: Wire = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if wire.source.trim().is_empty() || !wire.temperature_c.is_finite() {
        return Err("the observations state no source or no temperature".into());
    }
    Ok(Observations {
        source: wire.source,
        revision: wire.revision,
        temperature_c: wire.temperature_c,
        bounds: Bounds {
            length_mm: wire.absolute_bounds.length_mm,
            width_mm: wire.absolute_bounds.width_mm,
            thickness_mm: wire.absolute_bounds.thickness_mm,
            mass_g: wire.absolute_bounds.mass_g,
        },
        conditioning: wire.conditioning.filter(|t| !t.trim().is_empty()),
        calibration: wire.calibration.filter(|t| !t.trim().is_empty()),
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireMaterial {
    schema: String,
    id: String,
    revision: String,
    properties: BTreeMap<String, WireProperty>,
    relations: BTreeMap<String, WireRelation>,
    directions: BTreeMap<String, [f64; 3]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    originals: BTreeMap<String, OriginalValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    evidence_sha256: BTreeMap<String, String>,
    /// Absent when no grade is linked, so a revision saved before grades existed reads back byte
    /// for byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grade: Option<Grade>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireProperty {
    unit: String,
    value: f64,
    uncertainty: Option<f64>,
    valid_k: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    valid_pa: Option<[f64; 2]>,
    source_kind: String,
    source_reference: String,
    /// Written only when it is not the one the source implies ([`Basis::implied_by`]), so a
    /// revision saved before bases existed reads back byte for byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    basis: Option<String>,
    revision: String,
}

impl WireProperty {
    fn of(p: &Property) -> WireProperty {
        WireProperty {
            unit: p.unit.clone(),
            value: p.value,
            uncertainty: p.uncertainty,
            valid_k: [p.valid_k.0, p.valid_k.1],
            valid_pa: p.valid_pa.map(|(lo, hi)| [lo, hi]),
            source_kind: p.source.word().to_owned(),
            source_reference: p.source.evidence().to_owned(),
            basis: (p.basis != Basis::implied_by(&p.source)).then(|| p.basis.word().to_owned()),
            revision: p.revision.clone(),
        }
    }

    fn property(&self, name: &str) -> Result<Property> {
        let reference = self.source_reference.clone();
        let source = match self.source_kind.as_str() {
            "supplier" => Source::Supplier { reference },
            "measured" => Source::Measured { coupon: reference },
            "specimen" => Source::Specimen { run: reference },
            "assumed" => Source::Assumed { reason: reference },
            other => return Err(format!("{name}: unknown source kind {other}")),
        };
        let basis = match &self.basis {
            None => Basis::implied_by(&source),
            Some(word) => Basis::parse(word).map_err(|why| format!("{name}: {why}"))?,
        };
        Ok(Property {
            name: name.to_owned(),
            unit: self.unit.clone(),
            value: self.value,
            uncertainty: self.uncertainty,
            valid_k: (self.valid_k[0], self.valid_k[1]),
            valid_pa: self.valid_pa.map(|[lo, hi]| (lo, hi)),
            source,
            basis,
            revision: self.revision.clone(),
        })
    }
}

/// A relation on disk: its kind and the fields that kind uses. The others are written as null so
/// a no-op round trip is byte-identical.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRelation {
    kind: String,
    value: Option<f64>,
    at_k: Option<f64>,
    per_k: Option<f64>,
    input_unit: Option<String>,
    output_unit: Option<String>,
    points: Option<Vec<[f64; 2]>>,
}

impl WireRelation {
    fn of(r: &Relation) -> WireRelation {
        let mut wire = WireRelation {
            kind: "constant".into(),
            value: None,
            at_k: None,
            per_k: None,
            input_unit: None,
            output_unit: None,
            points: None,
        };
        match r {
            Relation::Constant(value) => wire.value = Some(*value),
            Relation::Linear { at_k, value, per_k } => {
                wire.kind = "linear".into();
                wire.at_k = Some(*at_k);
                wire.value = Some(*value);
                wire.per_k = Some(*per_k);
            }
            Relation::Table {
                input_unit,
                output_unit,
                points,
            } => {
                wire.kind = "table".into();
                wire.input_unit = Some(input_unit.clone());
                wire.output_unit = Some(output_unit.clone());
                wire.points = Some(points.clone());
            }
        }
        wire
    }

    fn relation(&self, name: &str) -> Result<Relation> {
        let missing = |field: &str| format!("{name}: a {} relation needs {field}", self.kind);
        match self.kind.as_str() {
            "constant" => Ok(Relation::Constant(
                self.value.ok_or_else(|| missing("value"))?,
            )),
            "linear" => Ok(Relation::Linear {
                at_k: self.at_k.ok_or_else(|| missing("at_k"))?,
                value: self.value.ok_or_else(|| missing("value"))?,
                per_k: self.per_k.ok_or_else(|| missing("per_k"))?,
            }),
            "table" => Ok(Relation::Table {
                input_unit: self
                    .input_unit
                    .clone()
                    .ok_or_else(|| missing("input_unit"))?,
                output_unit: self
                    .output_unit
                    .clone()
                    .ok_or_else(|| missing("output_unit"))?,
                points: self.points.clone().ok_or_else(|| missing("points"))?,
            }),
            other => Err(format!("{name}: unknown relation kind {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coupon_material() -> MaterialRevision {
        let mut m = MaterialRevision::new("fixture-alloy", "1").expect("a material");
        m.accept(
            Property::new(
                "density",
                "kg/m3",
                2500.,
                20.,
                (273.15, 373.15),
                Source::Measured {
                    coupon: "C1".into(),
                },
                "1",
            )
            .expect("a density"),
        )
        .expect("accepted");
        m
    }

    #[test]
    fn a_value_needs_its_unit_range_and_uncertainty() {
        let mut m = coupon_material();
        let no_unit = Property {
            name: "density".into(),
            unit: String::new(),
            value: 2500.,
            uncertainty: Some(1.),
            valid_k: (273., 373.),
            valid_pa: None,
            source: Source::Supplier {
                reference: "sheet".into(),
            },
            basis: Basis::Estimated,
            revision: "1".into(),
        };
        assert!(m.accept(no_unit).is_err());
        let no_uncertainty = Property {
            uncertainty: None,
            ..m.properties["density"].clone()
        };
        assert!(m.accept(no_uncertainty).is_err());
    }

    #[test]
    fn a_removed_property_is_unavailable_and_never_zero() {
        let mut m = coupon_material();
        assert_eq!(query(&m, "density", None, 293.15).value(), Some(2500.));
        assert!(matches!(
            query(&m, "thermal_conductivity", None, 293.15),
            Answer::Unavailable { .. }
        ));
        assert!(matches!(
            query(&m, "density", None, 500.),
            Answer::Unavailable { .. }
        ));
        m.remove("density");
        assert_eq!(missing(&m, &["density"], 293.15), vec!["density".to_owned()]);
    }

    #[test]
    fn a_material_round_trips_byte_for_byte() {
        let mut m = coupon_material();
        m.relate(
            "thermal_conductivity",
            Relation::Linear {
                at_k: 293.15,
                value: 150.,
                per_k: -0.1,
            },
        )
        .expect("a relation");
        m.direct("stiffness", [0., 0., 2.]).expect("an axis");
        let bytes = m.to_json();
        let again = from_json(&bytes).expect("a readable material");
        assert_eq!(again, m);
        assert_eq!(again.to_json(), bytes);
        // A revision with nothing imported writes no `originals` and no `valid_pa`, so documents
        // saved before either existed read back byte for byte.
        let text = String::from_utf8(bytes).expect("text");
        assert!(!text.contains("originals") && !text.contains("valid_pa"), "{text}");
    }

    #[test]
    fn a_value_rests_on_a_basis_its_source_allows_and_a_grade_travels_with_its_revision() {
        use crate::properties::grade::{Grade, Orientation, composition, list};
        let range = (273.15, 373.15);
        let coupon = Property::new(
            "density",
            "kg/m3",
            2700.,
            10.,
            range,
            Source::Measured {
                coupon: "evidence/materials/c1.csv".into(),
            },
            "1",
        )
        .expect("a measured density");
        assert_eq!(coupon.basis, Basis::Measured);
        let contradicted = coupon.clone().resting_on(Basis::Estimated);
        assert!(
            contradicted
                .expect_err("a coupon is measured")
                .contains("a coupon measurement is measured")
        );
        let supplier = |name: &str, value: f64| {
            Property::new(
                name,
                "Pa",
                value,
                1e9,
                range,
                Source::Supplier {
                    reference: "mill certificate MC-4471".into(),
                },
                "1",
            )
            .expect("a supplier value")
        };
        // A supplier's value is an estimate unless stated as measured on the lot; never assumed.
        assert_eq!(supplier("youngs_modulus", 69e9).basis, Basis::Estimated);
        let certified = supplier("youngs_modulus", 69e9)
            .resting_on(Basis::Measured)
            .expect("a certificate of the lot");
        assert!(supplier("youngs_modulus", 69e9).resting_on(Basis::Assumed).is_err());
        let assumed = Property::new(
            "thermal_conductivity",
            "W/(m K)",
            150.,
            30.,
            range,
            Source::Assumed {
                reason: "handbook range for 6xxx alloys".into(),
            },
            "1",
        )
        .expect("an assumption");
        assert_eq!(assumed.basis, Basis::Assumed);
        assert!(assumed.clone().resting_on(Basis::Measured).is_err());

        let mut m = MaterialRevision::new("sheet-alloy", "1").expect("a revision");
        for p in [coupon, certified, assumed] {
            m.accept(p).expect("accepted");
        }
        assert_eq!(
            m.basis_text(),
            "measured: density, youngs_modulus · estimated: — · assumed: thermal_conductivity"
        );
        let grade = Grade {
            grade: "EN AW-6061".into(),
            lot: "H-2291".into(),
            supplier_evidence: list("mill certificate MC-4471; evidence/materials/c1.csv"),
            composition: composition("Al 97.9 wt%; Mg 1.0 wt%; Si 0.6 wt%").expect("a composition"),
            process: "rolled sheet".into(),
            treatment: "T6".into(),
            orientation: Orientation::parse("1,0,0 rolling direction").expect("an axis"),
            environment: "dry store, 20 °C".into(),
            date: "2026-11-30".into(),
            permitted_uses: list("bracket; enclosure"),
        };
        let mut unlinked = grade.clone();
        unlinked.lot.clear();
        assert!(m.link_grade(unlinked).is_err());
        assert_eq!(m.grade, None, "a refused grade is not linked");
        m.link_grade(grade.clone()).expect("linked");

        // Saved and reopened byte for byte. Only the basis a source does not imply is written.
        let bytes = m.to_json();
        let again = from_json(&bytes).expect("reads");
        assert_eq!(again, m);
        assert_eq!(again.grade.as_ref(), Some(&grade));
        assert_eq!(again.to_json(), bytes);
        let text = String::from_utf8(bytes).expect("text");
        assert_eq!(text.matches("\"basis\"").count(), 1, "{text}");
        assert!(text.contains("\"source_kind\":\"assumed\""), "{text}");
        // A basis the source contradicts, or a grade missing a link, is refused on reading.
        let assumed_certificate = text.replace("\"basis\":\"measured\"", "\"basis\":\"assumed\"");
        assert_ne!(assumed_certificate, text);
        assert!(from_json(assumed_certificate.as_bytes()).is_err());
        let no_date = text.replace("\"date\":\"2026-11-30\"", "\"date\":\"\"");
        assert_ne!(no_date, text);
        assert!(from_json(no_date.as_bytes()).is_err());
    }

    #[test]
    fn an_imported_original_travels_with_its_property_and_only_with_it() {
        let mut m = MaterialRevision::new("fixture-alloy", "1").expect("a material");
        let mut imported = import(
            "density",
            OriginalValue {
                text: "2.5".into(),
                unit: "g/cm3".into(),
                preparation: "as rolled".into(),
                orientation: Some([0., 0., 1.]),
                limits: "273.15–373.15 K, 90000–110000 Pa".into(),
            },
            Some(0.02),
            (273.15, 373.15),
            Source::Supplier {
                reference: "sheet 7".into(),
            },
            "1",
        )
        .expect("imported");
        imported.si.valid_pa = Some((90_000., 110_000.));
        m.accept_imported(&imported).expect("accepted");
        let bytes = m.to_json();
        let again = from_json(&bytes).expect("reads");
        assert_eq!(again.originals["density"], imported.original);
        assert_eq!(again.properties["density"].valid_pa, Some((90_000., 110_000.)));
        assert_eq!(query_at(&again, "density", None, OperatingPoint::at(293.15)).value(), Some(2500.));
        assert!(
            query_at(
                &again,
                "density",
                None,
                OperatingPoint {
                    kelvin: 293.15,
                    pascal: 200_000.
                }
            )
            .reason()
            .is_some_and(|r| r.contains("never extrapolated"))
        );
        // Removing the property removes its original; an original with no property is refused.
        let mut removed = again.clone();
        removed.remove("density");
        assert!(removed.originals.is_empty());
        let mut orphan: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
        orphan["properties"] = serde_json::json!({});
        assert!(from_json(&serde_json::to_vec(&orphan).expect("JSON")).is_err());
    }
}
