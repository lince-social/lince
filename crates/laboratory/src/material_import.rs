//! M8 sealed-input worker method for offline material evidence and signed-off decisions, and the
//! import of those rows as accepted properties (Ailuros 06).
//!
//! [`run`] is unchanged: it opens a pack or a decision and writes it back, so an existing offline
//! pack keeps saving exactly as before. [`import`] is the stricter path a builder takes when a row
//! is to become a property of a material revision: it converts the value to SI while retaining the
//! original text, unit, preparation, orientation and limits, and it **refuses a row that states no
//! unit, no valid temperature range or no uncertainty, naming that row**.
use lince_specimen::properties::material::{Imported, OriginalValue, Source};
use lince_specimen::properties::pack::{self, Candidate, Kind, Pack, Property};
pub const METHOD: &str = "materials.offline-pack/1";
pub fn run(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() {
        return Err("material importer takes no parameters".into());
    }
    let (pack, selection) = pack::open(input)?;
    pack::save(&pack, selection.as_ref())
}

/// The property name a candidate's kind becomes in a material revision.
pub fn property_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Density => "density",
        Kind::Conductivity => "thermal_conductivity",
        Kind::ElectricalConductivity => "electrical_conductivity",
        Kind::Resistivity => "resistivity",
        Kind::Elastic => "stiffness",
    }
}

/// One row imported as an SI property with its original retained. The row is named in every
/// refusal.
pub fn import(candidate: &Candidate) -> Result<Imported, String> {
    let id = &candidate.id;
    let (value, unit) = match &candidate.value {
        Property::Density { value, unit }
        | Property::Conductivity { value, unit }
        | Property::ElectricalConductivity { value, unit }
        | Property::Resistivity { value, unit } => (*value, unit.clone()),
        Property::Elastic { .. } => {
            return Err(format!(
                "{id}: a stiffness tensor is imported through properties::elastic, not as one value"
            ));
        }
    };
    if unit.trim().is_empty() {
        return Err(format!("{id}: the row states no unit"));
    }
    if candidate.conditions_unknown {
        return Err(format!("{id}: the row states no valid temperature range"));
    }
    let [low, high] = candidate.kelvin;
    if !low.is_finite() || !high.is_finite() || low <= 0. || high < low {
        return Err(format!(
            "{id}: {low}–{high} K is not a valid temperature range above 0 K"
        ));
    }
    if candidate.uncertainty.is_none() {
        return Err(format!("{id}: the row states no uncertainty"));
    }
    let original = OriginalValue {
        text: format!("{value}"),
        unit,
        preparation: candidate.method.clone(),
        orientation: match &candidate.value {
            Property::Elastic { axes, .. } => Some(axes[2]),
            _ => None,
        },
        limits: format!(
            "{low}–{high} K, {}–{} Pa",
            candidate.pressure_pa[0], candidate.pressure_pa[1]
        ),
    };
    lince_specimen::properties::material::import(
        property_name(candidate.value.kind()),
        original,
        candidate.uncertainty,
        (low, high),
        Source::Supplier {
            reference: format!("{} @ {}", candidate.source, candidate.source_revision),
        },
        &candidate.source_revision,
    )
}

/// Every row of `pack` imported, or the first refusal with the row it names. Nothing is imported
/// partially: a pack with one unusable row leaves the material revision untouched.
pub fn import_pack(pack: &Pack) -> Result<Vec<Imported>, String> {
    pack.inspect().iter().map(import).collect()
}

/// The electrical conductivity in S/m behind one row. A thermal conductivity in W/(m K) is refused
/// here, not silently reused.
pub fn electrical_conductivity_s_per_m(pack: &Pack, id: &str) -> Result<f64, String> {
    let candidate = pack
        .inspect()
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("{id}: no such row in this pack"))?;
    pack::electrical_conductivity_s_per_m(&candidate.value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: &str = r#"{
      "schema": 1,
      "revision": "import-1",
      "entries": [
        {"id": "with-uncertainty", "material": "fixture solid", "source": "synthetic",
         "source_revision": "1", "license": "repository license", "retrieved": "2026-12-16",
         "method": "coupon C1, as rolled", "kelvin": [273.15, 373.15],
         "pressure_pa": [90000, 110000], "uncertainty": 0.02,
         "value": {"Density": {"value": 2.5, "unit": "g/cm3"}}},
        {"id": "no-uncertainty", "material": "fixture solid", "source": "synthetic",
         "source_revision": "1", "license": "repository license", "retrieved": "2026-12-16",
         "method": "supplier sheet", "kelvin": [273.15, 373.15],
         "pressure_pa": [90000, 110000],
         "value": {"Density": {"value": 2.5, "unit": "g/cm3"}}},
        {"id": "thermal", "material": "fixture solid", "source": "synthetic",
         "source_revision": "1", "license": "repository license", "retrieved": "2026-12-16",
         "method": "supplier sheet", "kelvin": [273.15, 373.15],
         "pressure_pa": [90000, 110000], "uncertainty": 1.0,
         "value": {"Conductivity": {"value": 150.0, "unit": "W/(m K)"}}}
      ]
    }"#;

    #[test]
    fn a_row_without_an_uncertainty_is_refused_by_name_and_the_original_is_kept() {
        let pack = Pack::import(ROWS.as_bytes()).expect("the import fixture");
        let rows = pack.inspect();
        let imported = import(&rows[0]).expect("an importable row");
        // 2.5 ± 0.02 g/cm³ is 2500 ± 20 kg/m³: the uncertainty travels with the same factor.
        assert_eq!(imported.si.value, 2500.);
        assert_eq!(imported.si.unit, "kg/m3");
        assert_eq!(imported.si.uncertainty, Some(20.));
        assert_eq!(imported.original.text, "2.5");
        assert_eq!(imported.original.unit, "g/cm3");
        assert_eq!(imported.original.preparation, "coupon C1, as rolled");
        let refusal = import(&rows[1]).expect_err("a row with no uncertainty");
        assert!(refusal.contains("no-uncertainty"), "{refusal}");
        assert!(import_pack(&pack).is_err());
        let thermal = electrical_conductivity_s_per_m(&pack, "thermal")
            .expect_err("a thermal conductivity is not electrical");
        assert!(thermal.contains("W/(m K)"), "{thermal}");
    }
}
