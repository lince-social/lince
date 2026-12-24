//! Ailuros 06 · `coupon_assignment` and `material_to_light`.
//!
//! The coupon and its bounds are the Record's own, from
//! `institute/trails/final/ailuros/06-materials.lingua`:
//!
//! ```csv
//! sample_id,length_mm,width_mm,thickness_mm,mass_g
//! C1,100.00,20.00,2.00,10.00
//! ```
//!
//! with absolute bounds of 0.01 mm on each length and 0.02 g on the mass, at 20 °C. That recovers
//! 4 cm³ and 2,500 kg/m³; dividing the least mass by the greatest volume and the reverse, rounded
//! outwards, gives 2,481–2,520 kg/m³, which fits a test band of 2,475–2,525 kg/m³ and is uncertain
//! against 2,490–2,510 kg/m³.
//!
//! For `material_to_light`, at 20 °C with length 10 mm, width 1 mm and thickness 10 µm the
//! cross-section is 10⁻⁸ m²:
//!
//! | Material revision | Electrical conductivity | Derived R1 | Expected blink period |
//! | --- | --- | --- | --- |
//! | A | 13.8629436112 S/m | 72,134.752 Ω | 1 s |
//! | B | 6.9314718056 S/m | 144,269.504 Ω | 2 s |
//!
//! Resistance within 0.01 Ω and each period within 1 ms. These properties are synthetic.

use lince_specimen::properties::material::{
    Answer, Assignment, Basis, Coupon, MaterialRevision, Property, Source, Standing, density_band,
    from_json, missing, query, read_csv, read_metadata,
};
use lince_specimen::properties::pack;

const COUPON_CSV: &str = "sample_id,length_mm,width_mm,thickness_mm,mass_g\nC1,100.00,20.00,2.00,10.00\n";
const COUPON_METADATA: &str = r#"{
  "source": "synthetic",
  "revision": 1,
  "temperature_C": 20,
  "absolute_bounds": {"length_mm": 0.01, "width_mm": 0.01, "thickness_mm": 0.01, "mass_g": 0.02}
}"#;

/// 20 °C in kelvin.
const AT_K: f64 = 293.15;
/// The resistive strip replacing R1: 10 mm long with a 10⁻⁸ m² section.
const STRIP_LENGTH_M: f64 = 0.010;
const STRIP_AREA_M2: f64 = 1e-8;
/// C1 of the blinking lamp.
const CAPACITOR_F: f64 = 10e-6;

fn measured(coupon: &str) -> Source {
    Source::Measured {
        coupon: coupon.to_owned(),
    }
}

/// The table of 06 as a material revision: every value with its unit, valid range and uncertainty.
fn coupon_material() -> MaterialRevision {
    let mut material = MaterialRevision::new("sensor-head-alloy", "1").expect("a revision");
    material
        .accept(
            Property::new(
                "density",
                "kg/m3",
                2500.,
                20.,
                (273.15, 373.15),
                measured("C1"),
                "1",
            )
            .expect("a density"),
        )
        .expect("accepted");
    material
        .accept(
            Property::new(
                "thermal_conductivity",
                "W/(m K)",
                150.,
                5.,
                (273.15, 373.15),
                measured("C1"),
                "1",
            )
            .expect("a conductivity"),
        )
        .expect("accepted");
    material
}

#[test]
fn coupon_assignment() {
    // The measurement path: UTF-8 CSV with units in its numeric headers, paired with JSON
    // metadata for the source, revision, conditions and uncertainty model.
    let coupons = read_csv(COUPON_CSV).expect("the coupon table");
    assert_eq!(coupons.len(), 1);
    let observations = read_metadata(COUPON_METADATA.as_bytes()).expect("the metadata");
    assert_eq!(observations.revision, 1);
    assert!((observations.temperature_c - 20.).abs() < 1e-12);

    // Recover 4 cm³ and 2,500 kg/m³, with the interval rounded outwards to 2,481–2,520 kg/m³.
    let band = density_band(&coupons[0], &observations.bounds).expect("the density band");
    assert!((band.volume_cm3 - 4.).abs() < 1e-9);
    assert!((band.nominal_kg_m3 - 2500.).abs() < 1e-9);
    assert_eq!(band.low_kg_m3, 2481.);
    assert_eq!(band.high_kg_m3, 2520.);
    // That interval fits a test band of 2,475–2,525 kg/m³; against 2,490–2,510 it reports
    // uncertainty rather than a pass.
    assert_eq!(band.against(2475., 2525.), Standing::Inside);
    assert_eq!(band.against(2490., 2510.), Standing::Uncertain);
    assert_eq!(band.against(2600., 2700.), Standing::Outside);
    // A coupon whose bound exceeds its own measure is refused by name.
    let broken = Coupon {
        mass_g: 0.001,
        ..coupons[0].clone()
    };
    let refusal = density_band(&broken, &observations.bounds).expect_err("an impossible bound");
    assert!(refusal.contains("C1"), "{refusal}");

    let material = coupon_material();
    let accepted = material.clone();
    // The mass is available: density at the operating point, in its own unit, with uncertainty.
    assert_eq!(
        query(&material, "density", None, AT_K),
        Answer::Value {
            value: 2500.,
            unit: "kg/m3".into(),
            uncertainty: Some(20.)
        }
    );

    // Remove the conductivity. The mass remains available and the thermal study names exactly
    // the input it lacks — the value is gone, not zero.
    let mut without = material.clone();
    assert!(without.remove("thermal_conductivity").is_some());
    assert!(query(&without, "density", None, AT_K).value().is_some());
    let unavailable = query(&without, "thermal_conductivity", None, AT_K);
    assert!(matches!(unavailable, Answer::Unavailable { ref property, .. }
        if property == "thermal_conductivity"));
    assert_eq!(
        missing(&without, &["density", "thermal_conductivity"], AT_K),
        vec!["thermal_conductivity".to_owned()]
    );

    // Undo, save and reopen with the original property revision and sample evidence.
    let restored = accepted.clone();
    let bytes = restored.to_json();
    let reopened = from_json(&bytes).expect("the saved material revision");
    assert_eq!(reopened, restored);
    assert_eq!(reopened.to_json(), bytes, "a no-op save is byte-identical");
    let conductivity = &reopened.properties["thermal_conductivity"];
    assert_eq!(conductivity.revision, "1");
    assert_eq!(conductivity.source, measured("C1"));
    assert_eq!(conductivity.unit, "W/(m K)");
    assert_eq!(conductivity.valid_k, (273.15, 373.15));
    assert_eq!(conductivity.uncertainty, Some(5.));

    // An unknown field is refused rather than ignored.
    let mut tampered: serde_json::Value = serde_json::from_slice(&bytes).expect("saved JSON");
    tampered["mystery"] = serde_json::json!(1);
    assert!(from_json(&serde_json::to_vec(&tampered).expect("JSON")).is_err());

    // A request outside the accepted temperature range explains the missing property.
    let hot = query(&restored, "density", None, 500.);
    assert!(
        hot.reason()
            .expect("a reason")
            .contains("never extrapolated"),
        "{hot:?}"
    );
}

#[test]
fn a_value_needs_its_unit_range_and_uncertainty_before_it_is_accepted() {
    let mut material = MaterialRevision::new("sensor-head-alloy", "1").expect("a revision");
    // No unit at all.
    assert!(
        Property::new("density", "", 2500., 20., (273.15, 373.15), measured("C1"), "1").is_err()
    );
    // No valid temperature range.
    assert!(
        Property::new("density", "kg/m3", 2500., 20., (373.15, 273.15), measured("C1"), "1")
            .is_err()
    );
    // No uncertainty: the property exists as a value but cannot be accepted.
    let no_uncertainty = Property {
        name: "density".into(),
        unit: "kg/m3".into(),
        value: 2500.,
        uncertainty: None,
        valid_k: (273.15, 373.15),
        valid_pa: None,
        source: measured("C1"),
        basis: Basis::Measured,
        revision: "1".into(),
    };
    let refusal = material
        .accept(no_uncertainty)
        .expect_err("an unaccepted value");
    assert!(refusal.contains("uncertainty"), "{refusal}");
    assert!(material.properties.is_empty());
}

#[test]
fn an_anisotropic_ply_changes_direction_while_its_mass_does_not() {
    let mut ply = MaterialRevision::new("woven-ply", "1").expect("a revision");
    for (name, value, coupon) in [
        ("stiffness", 1.2e11, "P1"),
        ("stiffness.transverse", 9.0e9, "P2"),
    ] {
        ply.accept(
            Property::new(
                name,
                "Pa",
                value,
                1e8,
                (273.15, 373.15),
                measured(coupon),
                "1",
            )
            .expect("a stiffness"),
        )
        .expect("accepted");
    }
    ply.accept(
        Property::new(
            "density",
            "kg/m3",
            1600.,
            10.,
            (273.15, 373.15),
            measured("P1"),
            "1",
        )
        .expect("a density"),
    )
    .expect("accepted");
    ply.direct("stiffness", [1., 0., 0.]).expect("the ply axis");

    assert_eq!(
        query(&ply, "stiffness", Some([1., 0., 0.]), AT_K).value(),
        Some(1.2e11)
    );
    assert_eq!(
        query(&ply, "stiffness", Some([0., 1., 0.]), AT_K).value(),
        Some(9.0e9)
    );
    // Rotate the ply: the directional response changes while the mass stays constant.
    ply.direct("stiffness", [0., 1., 0.]).expect("the rotated axis");
    assert_eq!(
        query(&ply, "stiffness", Some([1., 0., 0.]), AT_K).value(),
        Some(9.0e9)
    );
    assert_eq!(
        query(&ply, "density", Some([1., 0., 0.]), AT_K).value(),
        Some(1600.)
    );
    // A direction nobody measured along is unavailable, never interpolated.
    assert!(matches!(
        query(&ply, "stiffness", Some([1., 1., 0.]), AT_K),
        Answer::Unavailable { .. }
    ));
}

/// The synthetic resistive strip of `material_to_light`, as one material revision.
fn strip(revision: &str, conductivity_s_per_m: f64) -> MaterialRevision {
    let mut material = MaterialRevision::new("sense-strip", revision).expect("a revision");
    material
        .accept(
            Property::new(
                "electrical_conductivity",
                "S/m",
                conductivity_s_per_m,
                1e-6,
                (283.15, 303.15),
                Source::Supplier {
                    reference: "synthetic strip".into(),
                },
                revision,
            )
            .expect("a conductivity"),
        )
        .expect("accepted");
    material
}

#[test]
fn material_to_light() {
    // Revision A: 13.8629436112 S/m yields 72,134.752 Ω and a 1 s blink period.
    let a = strip("A", 13.862_943_611_2);
    let sigma_a = query(&a, "electrical_conductivity", None, AT_K)
        .value()
        .expect("σ of revision A");
    let r_a = pack::resistance_ohm(sigma_a, STRIP_LENGTH_M, STRIP_AREA_M2).expect("R1 from A");
    assert!((r_a - 72_134.752).abs() <= 0.01, "{r_a}");
    // Each half-cycle lasts τ ln 2 with τ = R1 C1, so the period is 2 R1 C1 ln 2.
    let period_a = 2. * r_a * CAPACITOR_F * std::f64::consts::LN_2;
    assert!((period_a - 1.0).abs() <= 0.001, "{period_a}");

    // Revision B: 6.9314718056 S/m yields 144,269.504 Ω and doubles the period to 2 s.
    let b = strip("B", 6.931_471_805_6);
    let sigma_b = query(&b, "electrical_conductivity", None, AT_K)
        .value()
        .expect("σ of revision B");
    let r_b = pack::resistance_ohm(sigma_b, STRIP_LENGTH_M, STRIP_AREA_M2).expect("R1 from B");
    assert!((r_b - 144_269.504).abs() <= 0.01, "{r_b}");
    let period_b = 2. * r_b * CAPACITOR_F * std::f64::consts::LN_2;
    assert!((period_b - 2.0).abs() <= 0.001, "{period_b}");
    assert!((period_b / period_a - 2.0).abs() < 1e-9);

    // Two copies of the lamp bind R1 to the property result. Accepting B on one branch marks the
    // earlier comparison stale for that occurrence; the other keeps revision A.
    let first = Assignment::new("lamp-01", "strip", &a);
    let second = Assignment::new("lamp-02", "strip", &a);
    assert!(first.stale_against(&b));
    assert!(!first.stale_against(&a));
    assert!(!second.stale_against(&a));

    // ρ = 1/σ, and zero or invalid conductivity is refused for this conversion.
    let rho = pack::resistivity_ohm_m(sigma_a).expect("ρ of revision A");
    assert!((rho - 1. / sigma_a).abs() < 1e-18);
    assert!(pack::resistivity_ohm_m(0.).is_err());
    assert!(pack::resistivity_ohm_m(-1.).is_err());
    assert!(pack::resistance_ohm(sigma_a, 0., STRIP_AREA_M2).is_err());
    assert!(pack::resistance_ohm(sigma_a, STRIP_LENGTH_M, 0.).is_err());

    // A thermal conductivity in W/(m K) is refused as an electrical property.
    let thermal = pack::Property::Conductivity {
        value: 150.,
        unit: "W/(m K)".into(),
    };
    let refusal = pack::electrical_conductivity_s_per_m(&thermal).expect_err("not electrical");
    assert!(refusal.contains("W/(m K)"), "{refusal}");
    let electrical = pack::Property::ElectricalConductivity {
        value: 13.862_943_611_2,
        unit: "S/m".into(),
    };
    assert!(pack::electrical_conductivity_s_per_m(&electrical).is_ok());
    let resistivity = pack::Property::Resistivity {
        value: 1. / 13.862_943_611_2,
        unit: "ohm m".into(),
    };
    let inverted = pack::electrical_conductivity_s_per_m(&resistivity).expect("σ from ρ");
    assert!((inverted - 13.862_943_611_2).abs() < 1e-9);

    // Outside the accepted temperature range the property is unavailable and says why.
    let outside = query(&a, "electrical_conductivity", None, 400.);
    assert!(
        outside
            .reason()
            .expect("a reason")
            .contains("never extrapolated"),
        "{outside:?}"
    );
}

#[test]
fn an_imported_value_keeps_its_original() {
    use lince_specimen::properties::material::{OriginalValue, import, to_si};
    // 2.5 g/cm³ as supplied becomes 2500 kg/m³ without losing what was supplied.
    let imported = import(
        "density",
        OriginalValue {
            text: "2.5".into(),
            unit: "g/cm3".into(),
            preparation: "coupon C1, as rolled".into(),
            orientation: Some([1., 0., 0.]),
            limits: "273.15–373.15 K".into(),
        },
        Some(0.02),
        (273.15, 373.15),
        measured("C1"),
        "1",
    )
    .expect("an imported density");
    assert_eq!(imported.si.value, 2500.);
    assert_eq!(imported.si.unit, "kg/m3");
    assert_eq!(imported.si.uncertainty, Some(20.));
    assert_eq!(imported.original.text, "2.5");
    assert_eq!(imported.original.unit, "g/cm3");
    assert_eq!(imported.original.preparation, "coupon C1, as rolled");
    assert_eq!(imported.original.orientation, Some([1., 0., 0.]));

    // A row with no uncertainty, or in a unit nothing converts, is refused by name.
    let no_uncertainty = import(
        "density",
        OriginalValue {
            text: "2.5".into(),
            unit: "g/cm3".into(),
            preparation: "supplier sheet".into(),
            orientation: None,
            limits: "273.15–373.15 K".into(),
        },
        None,
        (273.15, 373.15),
        measured("C1"),
        "1",
    )
    .expect_err("no uncertainty");
    assert!(no_uncertainty.contains("density"), "{no_uncertainty}");
    assert!(to_si(1., "stones per furlong").is_err());
    assert_eq!(to_si(1., "GPa").expect("GPa"), (1e9, "Pa"));
}
