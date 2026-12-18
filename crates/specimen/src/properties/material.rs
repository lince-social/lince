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
//! - **On disk** ([`MaterialRevision::to_json`], [`from_json`]): schema `lince.material/1`,
//!   unknown fields refused, units explicit, and a no-op round trip byte-identical. An imported
//!   value keeps its [`OriginalValue`] in the revision ([`MaterialRevision::originals`]). The raw
//!   coupon observations stay apart, for `evidence/` ([`Coupon`], [`read_csv`],
//!   [`read_metadata`]).
//!
//! SI throughout: kelvin, metres, kilograms, seconds.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Result;

/// The versioned encoding of a material revision under `materials/`.
pub const SCHEMA: &str = "lince.material/1";

/// Where a value came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Supplier { reference: String },
    Measured { coupon: String },
    Specimen { run: String },
}

impl Source {
    pub fn word(&self) -> &'static str {
        match self {
            Self::Supplier { .. } => "supplier",
            Self::Measured { .. } => "measured",
            Self::Specimen { .. } => "specimen",
        }
    }

    /// The identity of the evidence behind the value: the supplier's reference, the coupon or the
    /// specimen run.
    pub fn evidence(&self) -> &str {
        match self {
            Self::Supplier { reference } => reference,
            Self::Measured { coupon } => coupon,
            Self::Specimen { run } => run,
        }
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
            source,
            revision: revision.to_owned(),
        };
        p.validate()?;
        Ok(p)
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
        })
    }

    /// Accepts a value: its unit, valid range and uncertainty are all checked first. A value
    /// entered this way replaces any imported one of the same name, and that one's original.
    pub fn accept(&mut self, property: Property) -> Result<()> {
        property.validate()?;
        self.originals.remove(&property.name);
        self.properties.insert(property.name.clone(), property);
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
    for (name, original) in wire.originals {
        if !material.properties.contains_key(&name) {
            return Err(format!(
                "{name}: an original is kept for a property the revision does not hold"
            ));
        }
        original.validate(&name)?;
        material.originals.insert(name, original);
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
    let table: [(&str, f64, &'static str); 18] = [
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
            revision: p.revision.clone(),
        }
    }

    fn property(&self, name: &str) -> Result<Property> {
        let reference = self.source_reference.clone();
        let source = match self.source_kind.as_str() {
            "supplier" => Source::Supplier { reference },
            "measured" => Source::Measured { coupon: reference },
            "specimen" => Source::Specimen { run: reference },
            other => return Err(format!("{name}: unknown source kind {other}")),
        };
        Ok(Property {
            name: name.to_owned(),
            unit: self.unit.clone(),
            value: self.value,
            uncertainty: self.uncertainty,
            valid_k: (self.valid_k[0], self.valid_k[1]),
            valid_pa: self.valid_pa.map(|[lo, hi]| (lo, hi)),
            source,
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
