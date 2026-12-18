//! M8 sealed-input worker method for offline material evidence and signed-off decisions, and the
//! import of those rows as accepted properties (Ailuros 06).
//!
//! [`run`] is unchanged: it opens a pack or a decision and writes it back, so an existing offline
//! pack keeps saving exactly as before. [`import`] is the stricter path a builder takes when a row
//! is to become a property of a material revision: it converts the value to SI while retaining the
//! original text, unit, preparation, orientation and limits (temperatures and pressures alike, the
//! pressures also as the property's [`valid_pa`](lince_specimen::properties::material::Property)),
//! and it **refuses a row that states no unit, no valid temperature range or no uncertainty,
//! naming that row**. Each imported value's source names the row and the project member under
//! `evidence/` that keeps the pack as it arrived.
//!
//! - [`import_material`]: every row of one material in a pack, or the first refusal; two rows
//!   stating the same property are refused rather than one silently chosen.
//! - [`import_coupons`]: a coupon table (UTF-8 CSV, units in the numeric headers) and its JSON
//!   metadata (source, revision, temperature, absolute bounds) become a measured density: the
//!   nominal value, with an uncertainty that covers every coupon's outward-rounded band, and the
//!   rows exactly as entered kept as its original. The table and metadata themselves stay under
//!   `evidence/`.
//! - **Grade and basis** (06, "Link a material grade to a lot, supplier evidence, composition,
//!   fabrication process, treatment, orientation, environment, date and permitted uses. Separate
//!   measured values, estimates and assumptions."). Each imported row keeps the basis its pack
//!   states: `measured` on the lot, or an `estimated` typical value (the default). A coupon table
//!   is measured. [`import_grade`] links the grade and lot the pack states for a material, with
//!   the member that keeps the pack added to its supplier evidence.
use lince_specimen::properties::grade::Grade;
use lince_specimen::properties::material::{
    self, Basis, DensityBand, Imported, OriginalValue, Property as Accepted, Source, density_band,
    read_csv, read_metadata,
};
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
/// refusal. `evidence` is the project member that keeps the pack as it arrived; the value's source
/// names it with the row.
pub fn import(candidate: &Candidate, evidence: &str) -> Result<Imported, String> {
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
    let [low_pa, high_pa] = candidate.pressure_pa;
    if !low_pa.is_finite() || !high_pa.is_finite() || low_pa < 0. || high_pa < low_pa {
        return Err(format!("{id}: {low_pa}–{high_pa} Pa is not a valid pressure range"));
    }
    let original = OriginalValue {
        text: format!("{value}"),
        unit,
        preparation: candidate.method.clone(),
        orientation: match &candidate.value {
            Property::Elastic { axes, .. } => Some(axes[2]),
            _ => None,
        },
        limits: format!("{low}–{high} K, {low_pa}–{high_pa} Pa"),
    };
    let mut imported = material::import(
        property_name(candidate.value.kind()),
        original,
        candidate.uncertainty,
        (low, high),
        Source::Supplier {
            reference: format!(
                "{} @ {} ({evidence}#{id})",
                candidate.source, candidate.source_revision
            ),
        },
        &candidate.source_revision,
    )?;
    imported.si.valid_pa = Some((low_pa, high_pa));
    imported.si.basis = match &candidate.basis {
        None => Basis::Estimated,
        Some(word) => Basis::parse(word).map_err(|why| format!("{id}: {why}"))?,
    };
    imported.si.validate().map_err(|why| format!("{id}: {why}"))?;
    Ok(imported)
}

/// The grade and lot `pack` states for `material`, linked with `evidence` — the member that keeps
/// the pack — among its supplier evidence; `None` when the pack states no grade for it.
pub fn import_grade(pack: &Pack, material: &str, evidence: &str) -> Result<Option<Grade>, String> {
    let Some(stated) = pack.grade(material) else {
        return Ok(None);
    };
    let mut grade = stated.clone();
    if !grade.supplier_evidence.iter().any(|e| e.trim() == evidence) {
        grade.supplier_evidence.push(evidence.to_owned());
    }
    grade
        .validate()
        .map_err(|why| format!("{evidence}: the grade of {material}: {why}"))?;
    Ok(Some(grade))
}

/// Every row of `pack` imported, or the first refusal with the row it names. Nothing is imported
/// partially: a pack with one unusable row leaves the material revision untouched.
pub fn import_pack(pack: &Pack, evidence: &str) -> Result<Vec<Imported>, String> {
    pack.inspect()
        .iter()
        .map(|row| import(row, evidence))
        .collect()
}

/// Every row `pack` states for `material`, imported for the material revision `revision`, or the
/// first refusal naming its row. A pack with no row for the material, or with two rows stating
/// the same property, is refused: which value holds is the builder's choice, never this
/// importer's.
pub fn import_material(
    pack: &Pack,
    material: &str,
    revision: &str,
    evidence: &str,
) -> Result<Vec<Imported>, String> {
    let rows: Vec<&Candidate> = pack
        .inspect()
        .iter()
        .filter(|c| c.material == material)
        .collect();
    if rows.is_empty() {
        let mut held: Vec<&str> = pack.inspect().iter().map(|c| c.material.as_str()).collect();
        held.sort_unstable();
        held.dedup();
        return Err(format!(
            "{evidence} holds no row for {material:?}; it states {}",
            held.join(", ")
        ));
    }
    let mut out: Vec<Imported> = Vec::new();
    let mut from: Vec<&str> = Vec::new();
    for row in rows {
        let mut one = import(row, evidence)?;
        if let Some(at) = out.iter().position(|o| o.si.name == one.si.name) {
            return Err(format!(
                "rows {} and {} both state {}: keep one of them in the pack",
                from[at], row.id, one.si.name
            ));
        }
        // The value belongs to the revision it is accepted into; the pack's own revision stays in
        // its source reference.
        one.si.revision = revision.trim().to_owned();
        one.si.validate()?;
        out.push(one);
        from.push(row.id.as_str());
    }
    Ok(out)
}

/// The header every coupon table carries: the units are in the numeric headers.
pub const COUPON_HEADER: &str = "sample_id,length_mm,width_mm,thickness_mm,mass_g";

/// A coupon table's measured density, ready to accept into a material revision, and the band it
/// came from.
#[derive(Clone, Debug, PartialEq)]
pub struct CouponDensity {
    pub imported: Imported,
    /// The band covering every coupon: the lowest low and the highest high, rounded outwards;
    /// `nominal_kg_m3` and `volume_cm3` are the coupons' means.
    pub band: DensityBand,
    /// How many coupons the table holds.
    pub coupons: usize,
}

/// The density measured by the coupon table `csv` (as saved at `evidence`) with its JSON
/// `metadata`, accepted for `valid_k` and the material revision `revision`.
///
/// The value is the coupons' mean nominal density and its uncertainty the largest distance from
/// that mean to the band covering every coupon. The rows exactly as entered, the header, the
/// metadata's source and revision, the temperature and the bounds are kept as its original. A
/// table measured outside `valid_k` is refused: a range that does not contain its own measurement
/// says nothing the coupons support.
pub fn import_coupons(
    csv: &str,
    metadata: &[u8],
    evidence: &str,
    valid_k: (f64, f64),
    revision: &str,
) -> Result<CouponDensity, String> {
    let coupons = read_csv(csv)?;
    let observations = read_metadata(metadata)?;
    let measured_k = observations.temperature_c + 273.15;
    let (lo, hi) = valid_k;
    if !(lo..=hi).contains(&measured_k) {
        return Err(format!(
            "the coupons were measured at {} °C ({measured_k} K), outside the valid {lo}–{hi} K \
             entered",
            observations.temperature_c
        ));
    }
    let bands = coupons
        .iter()
        .map(|c| density_band(c, &observations.bounds))
        .collect::<Result<Vec<_>, String>>()?;
    let n = bands.len() as f64;
    let nominal = bands.iter().map(|b| b.nominal_kg_m3).sum::<f64>() / n;
    let volume = bands.iter().map(|b| b.volume_cm3).sum::<f64>() / n;
    let low = bands.iter().map(|b| b.low_kg_m3).fold(f64::INFINITY, f64::min);
    let high = bands
        .iter()
        .map(|b| b.high_kg_m3)
        .fold(f64::NEG_INFINITY, f64::max);
    let uncertainty = (nominal - low).max(high - nominal);
    let si = Accepted::new(
        "density",
        "kg/m3",
        nominal,
        uncertainty,
        valid_k,
        Source::Measured {
            coupon: evidence.to_owned(),
        },
        revision.trim(),
    )?;
    let rows: Vec<&str> = csv
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .skip(1)
        .collect();
    let b = &observations.bounds;
    let original = OriginalValue {
        text: rows.join("; "),
        unit: COUPON_HEADER.to_owned(),
        preparation: format!(
            "{} coupon(s) from {}, observations revision {} ({evidence})",
            coupons.len(),
            observations.source,
            observations.revision
        ),
        orientation: None,
        limits: format!(
            "measured at {} °C; absolute bounds {} mm length, {} mm width, {} mm thickness, {} g \
             mass; density {low}–{high} kg/m³",
            observations.temperature_c, b.length_mm, b.width_mm, b.thickness_mm, b.mass_g
        ),
    };
    original.validate("density")?;
    Ok(CouponDensity {
        imported: Imported { si, original },
        band: DensityBand {
            volume_cm3: volume,
            nominal_kg_m3: nominal,
            low_kg_m3: low,
            high_kg_m3: high,
        },
        coupons: coupons.len(),
    })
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
        let imported = import(&rows[0], "evidence/materials/import-1.json")
            .expect("an importable row");
        // 2.5 ± 0.02 g/cm³ is 2500 ± 20 kg/m³: the uncertainty travels with the same factor.
        assert_eq!(imported.si.value, 2500.);
        assert_eq!(imported.si.unit, "kg/m3");
        assert_eq!(imported.si.uncertainty, Some(20.));
        assert_eq!(imported.original.text, "2.5");
        assert_eq!(imported.original.unit, "g/cm3");
        assert_eq!(imported.original.preparation, "coupon C1, as rolled");
        // The pressures stated travel as limits the query enforces, and the source names the row
        // and the member that keeps the pack.
        assert_eq!(imported.si.valid_pa, Some((90000., 110000.)));
        assert_eq!(
            imported.si.source.evidence(),
            "synthetic @ 1 (evidence/materials/import-1.json#with-uncertainty)"
        );
        let refusal =
            import(&rows[1], "evidence/materials/import-1.json").expect_err("no uncertainty");
        assert!(refusal.contains("no-uncertainty"), "{refusal}");
        assert!(import_pack(&pack, "evidence/materials/import-1.json").is_err());
        let thermal = electrical_conductivity_s_per_m(&pack, "thermal")
            .expect_err("a thermal conductivity is not electrical");
        assert!(thermal.contains("W/(m K)"), "{thermal}");
    }

    /// A pack of two materials: the alloy's density and thermal conductivity, and a second row of
    /// the same density for the duplicate refusal.
    const TWO: &str = r#"{
      "schema": 1,
      "revision": "sheet-7",
      "entries": [
        {"id": "a-density", "material": "alloy", "source": "supplier sheet", "source_revision": "7",
         "license": "repository license", "retrieved": "2026-12-16", "method": "as cast",
         "kelvin": [273.15, 373.15], "pressure_pa": [90000, 110000], "uncertainty": 0.01,
         "value": {"Density": {"value": 2.7, "unit": "g/cm3"}}},
        {"id": "a-k", "material": "alloy", "source": "supplier sheet", "source_revision": "7",
         "license": "repository license", "retrieved": "2026-12-16", "method": "as cast",
         "kelvin": [273.15, 373.15], "pressure_pa": [90000, 110000], "uncertainty": 0.05,
         "value": {"Conductivity": {"value": 1.5, "unit": "W/(cm K)"}}},
        {"id": "b-density", "material": "other", "source": "supplier sheet", "source_revision": "7",
         "license": "repository license", "retrieved": "2026-12-16", "method": "as cast",
         "kelvin": [273.15, 373.15], "pressure_pa": [90000, 110000], "uncertainty": 0.01,
         "value": {"Density": {"value": 1.2, "unit": "g/cm3"}}},
        {"id": "b-density-again", "material": "other", "source": "supplier sheet",
         "source_revision": "7", "license": "repository license", "retrieved": "2026-12-16",
         "method": "as cast", "kelvin": [273.15, 373.15], "pressure_pa": [90000, 110000],
         "uncertainty": 0.01, "value": {"Density": {"value": 1.3, "unit": "g/cm3"}}}
      ]
    }"#;

    /// A pack stating the grade and lot of its alloy, one row measured on the lot and one typical.
    const GRADED: &str = r#"{
      "schema": 1,
      "revision": "cert-4471",
      "entries": [
        {"id": "density", "material": "alloy", "source": "mill", "source_revision": "4471",
         "license": "repository license", "retrieved": "2026-12-01", "method": "lot H-2291",
         "kelvin": [273.15, 373.15], "pressure_pa": [90000, 110000], "uncertainty": 0.01,
         "basis": "measured", "value": {"Density": {"value": 2.7, "unit": "g/cm3"}}},
        {"id": "k", "material": "alloy", "source": "mill", "source_revision": "4471",
         "license": "repository license", "retrieved": "2026-12-01", "method": "typical",
         "kelvin": [273.15, 373.15], "pressure_pa": [90000, 110000], "uncertainty": 0.1,
         "value": {"Conductivity": {"value": 1.67, "unit": "W/(cm K)"}}}
      ],
      "grades": {
        "alloy": {"grade": "EN AW-6061", "lot": "H-2291",
          "supplier_evidence": ["mill certificate MC-4471"],
          "composition": [{"name": "Al", "percent": 97.9, "unit": "wt%"},
                          {"name": "Mg", "percent": 1.0, "unit": "wt%"},
                          {"name": "Si", "percent": 0.6, "unit": "wt%"}],
          "process": "rolled sheet", "treatment": "T6",
          "orientation": {"axis": [1, 0, 0], "meaning": "rolling direction"},
          "environment": "dry store, 20 °C", "date": "2026-11-30",
          "permitted_uses": ["bracket", "enclosure"]}
      }
    }"#;

    #[test]
    fn a_pack_links_its_grade_and_lot_and_keeps_each_row_measured_or_estimated() {
        let evidence = "evidence/materials/cert-4471.json";
        let pack = Pack::import(GRADED.as_bytes()).expect("the graded pack");
        let rows = import_material(&pack, "alloy", "1", evidence).expect("the rows import");
        let mut alloy = lince_specimen::properties::material::MaterialRevision::new("alloy", "1")
            .expect("a revision");
        for row in &rows {
            alloy.accept_imported(row).expect("accepted");
        }
        let grade = import_grade(&pack, "alloy", evidence)
            .expect("a whole grade")
            .expect("the pack states one");
        // The member that keeps the pack joins the supplier's own certificate.
        assert_eq!(
            grade.supplier_evidence,
            vec!["mill certificate MC-4471".to_owned(), evidence.to_owned()]
        );
        assert_eq!((grade.lot.as_str(), grade.date.as_str()), ("H-2291", "2026-11-30"));
        alloy.link_grade(grade).expect("linked");
        assert_eq!(
            alloy.basis_text(),
            "measured: density · estimated: thermal_conductivity · assumed: —"
        );
        assert_eq!(import_grade(&pack, "other", evidence), Ok(None));

        // A row stated as assumed, a grade for a material with no row, and a grade missing its
        // lot are each refused when the pack is read.
        let assumed = GRADED.replace("\"basis\": \"measured\"", "\"basis\": \"assumed\"");
        assert_ne!(assumed, GRADED);
        let why = Pack::import(assumed.as_bytes()).expect_err("an assumed supplier row");
        assert!(why.contains("density") && why.contains("assumed"), "{why}");
        let stray = GRADED.replace("\"alloy\": {\"grade\"", "\"brass\": {\"grade\"");
        assert_ne!(stray, GRADED);
        assert!(Pack::import(stray.as_bytes()).expect_err("no row").contains("brass"));
        let no_lot = GRADED.replace("\"lot\": \"H-2291\"", "\"lot\": \"\"");
        assert_ne!(no_lot, GRADED);
        assert!(Pack::import(no_lot.as_bytes()).expect_err("no lot").contains("lot"));
        // A pack with neither saves exactly as before: no grades, no basis written.
        let plain = Pack::import(TWO.as_bytes()).expect("the plain pack");
        let saved = String::from_utf8(pack::save(&plain, None).expect("saves")).expect("text");
        assert!(!saved.contains("grades") && !saved.contains("basis"), "{saved}");
    }

    #[test]
    fn a_material_imports_in_si_keeps_its_originals_and_answers_only_inside_its_limits() {
        use lince_specimen::properties::material::{
            Answer, MaterialRevision, OperatingPoint, from_json, query_at,
        };
        let evidence = "evidence/materials/sheet-7.json";
        let pack = Pack::import(TWO.as_bytes()).expect("the pack");
        let rows = import_material(&pack, "alloy", "2", evidence).expect("the alloy imports");
        let mut alloy = MaterialRevision::new("alloy", "2").expect("a revision");
        for row in &rows {
            alloy.accept_imported(row).expect("accepted with its original");
        }
        // By hand: 2.7 ± 0.01 g/cm³ is 2,700 ± 10 kg/m³; 1.5 ± 0.05 W/(cm K) is 150 ± 5 W/(m K).
        let density = &alloy.properties["density"];
        assert_eq!((density.value, density.uncertainty), (2700., Some(10.)));
        assert_eq!(density.revision, "2");
        let k = &alloy.properties["thermal_conductivity"];
        assert_eq!((k.value, k.unit.as_str()), (150., "W/(m K)"));
        assert!((k.uncertainty.expect("an uncertainty") - 5.).abs() < 1e-12);
        let original = &alloy.originals["thermal_conductivity"];
        assert_eq!((original.text.as_str(), original.unit.as_str()), ("1.5", "W/(cm K)"));
        assert_eq!(original.preparation, "as cast");
        assert_eq!(original.limits, "273.15–373.15 K, 90000–110000 Pa");

        // Saved and reopened, the originals and the pressure limits come back byte for byte.
        let bytes = alloy.to_json();
        let reopened = from_json(&bytes).expect("the revision reads");
        assert_eq!(reopened, alloy);
        assert_eq!(reopened.to_json(), bytes);

        // Inside both ranges it answers; outside either it says why, never extrapolating.
        let inside = query_at(
            &reopened,
            "density",
            None,
            OperatingPoint {
                kelvin: 293.15,
                pascal: 101_325.,
            },
        );
        assert_eq!(inside.value(), Some(2700.));
        let vacuum = query_at(
            &reopened,
            "density",
            None,
            OperatingPoint {
                kelvin: 293.15,
                pascal: 10.,
            },
        );
        assert!(
            matches!(&vacuum, Answer::Unavailable { reason, .. } if reason.contains("90000–110000 Pa")),
            "{vacuum:?}"
        );

        // No row for a material, and two rows of one property, are refused by name.
        let none = import_material(&pack, "steel", "1", evidence).expect_err("no rows");
        assert!(none.contains("alloy, other"), "{none}");
        let twice = import_material(&pack, "other", "1", evidence).expect_err("two densities");
        assert!(
            twice.contains("b-density") && twice.contains("b-density-again"),
            "{twice}"
        );
    }

    /// The coupon of 06, as its table and metadata are entered.
    const COUPON_CSV: &str =
        "sample_id,length_mm,width_mm,thickness_mm,mass_g\nC1,100.00,20.00,2.00,10.00\n";
    const COUPON_JSON: &str = r#"{"source": "synthetic", "revision": 1, "temperature_C": 20, "absolute_bounds": {"length_mm": 0.01, "width_mm": 0.01, "thickness_mm": 0.01, "mass_g": 0.02}}"#;

    #[test]
    fn a_coupon_table_becomes_a_measured_density_that_keeps_its_rows() {
        let evidence = "evidence/materials/coupon-c1.csv";
        let read = import_coupons(
            COUPON_CSV,
            COUPON_JSON.as_bytes(),
            evidence,
            (283.15, 303.15),
            "1",
        )
        .expect("the coupon imports");
        // By hand (06): 100 × 20 × 2 mm = 4 cm³ and 10 g, so 2,500 kg/m³; 9.98 g over
        // 100.01 × 20.01 × 2.01 mm³ = 2,481.1 and 10.02 g over 99.99 × 19.99 × 1.99 mm³ = 2,519.1,
        // rounded outwards to 2,481–2,520 kg/m³.
        assert!((read.band.volume_cm3 - 4.).abs() < 1e-9);
        assert!((read.band.nominal_kg_m3 - 2500.).abs() < 1e-9);
        assert_eq!((read.band.low_kg_m3, read.band.high_kg_m3), (2481., 2520.));
        let si = &read.imported.si;
        assert!((si.value - 2500.).abs() < 1e-9);
        assert!((si.uncertainty.expect("an uncertainty") - 20.).abs() < 1e-9);
        assert_eq!(si.source.evidence(), evidence);
        assert_eq!(si.source.word(), "measured");
        let original = &read.imported.original;
        assert_eq!(original.text, "C1,100.00,20.00,2.00,10.00");
        assert_eq!(original.unit, COUPON_HEADER);
        assert!(original.limits.contains("2481–2520 kg/m³"), "{}", original.limits);

        // A range that does not hold the measurement's own 20 °C is refused.
        let hot = import_coupons(
            COUPON_CSV,
            COUPON_JSON.as_bytes(),
            evidence,
            (350., 400.),
            "1",
        )
        .expect_err("measured outside the range");
        assert!(hot.contains("293.15 K"), "{hot}");
    }
}
