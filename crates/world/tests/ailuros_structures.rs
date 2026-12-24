//! Ailuros 07 · `mount_study` and `thermal_detail`.
//!
//! The numerical controls are the Record's own, from
//! `institute/trails/final/ailuros/07-structures.lingua`, with its 0.1% relative error budget:
//!
//! | Case | Input | Expected result |
//! | --- | --- | --- |
//! | Uniform elastic bar, free lateral contraction | length 100 mm, area 40 mm², Young's modulus 50,000 N/mm², axial tension 200 N | extension 200 × 100 / (40 × 50,000) = 0.010 mm, opposing reaction 200 N |
//! | Insulated body, constant heat capacity | 100 J/K, uniform heating at 2 W for 60 s | stored energy rises by 120 J, mean temperature by 1.2 K |
//!
//! `thermal_detail` begins with that uniform slab: at a 1.2 K uniform rise and a declared Biot
//! number of 0.05 it projects to one temperature, recovering the mean within 0.001 K and the 120 J
//! within 0.1 J, with a 0.1 K maximum local deviation. A linear rise from 0.2 K to 2.2 K keeps the
//! mean and the stored heat and is rejected for its local deviation; the uniform case is rejected
//! at a Biot number of 0.1 under the strict limit.

use std::collections::BTreeMap;

use lince_specimen::properties::material::{MaterialRevision, Property, Source};
use lince_world::cad::history::{self as cad, FeatureKind, Parameter, Reference, Repair};
use lince_world::elasticity::study::Mount;
use lince_world::steady_heat::{self, Face, SlabGeometry};
use lince_world::study::{self, Boundary, Region, StudySettings};
use lince_world::transient_heat::{self, Projection, Slab};

/// 07's relative error budget for every expected value.
const BUDGET: f64 = 0.001;

/// The uniform bar of the numerical controls: 100 mm along x with a 8 × 5 mm section, so the area
/// is 40 mm². Its length is the named dimension `length_mm`.
fn bar() -> cad::History {
    let mut history = cad::History::default();
    history.parameters.insert(
        "length_mm".into(),
        Parameter::of(100., "mm").expect("the bar's length"),
    );
    let plane = history
        .push(FeatureKind::Plane, Vec::new(), BTreeMap::new())
        .expect("a base plane");
    let sketch = history
        .push(
            FeatureKind::Sketch,
            vec![Reference::new(plane, "plane", "base")],
            BTreeMap::from([
                (
                    "width_mm".into(),
                    Parameter::driven("length_mm", "mm").expect("the driven length"),
                ),
                ("depth_mm".into(), Parameter::of(8., "mm").expect("8 mm")),
            ]),
        )
        .expect("a rectangular sketch");
    history
        .push(
            FeatureKind::Extrude,
            vec![Reference::new(sketch, "face", "profile")],
            BTreeMap::from([("height_mm".into(), Parameter::of(5., "mm").expect("5 mm"))]),
        )
        .expect("an extrusion");
    history
}

/// 50,000 N/mm² is 5 × 10¹⁰ Pa. Every value carries its unit, its valid range and its uncertainty.
fn alloy() -> MaterialRevision {
    let mut material = MaterialRevision::new("mount-alloy", "1").expect("a material revision");
    material
        .accept(
            Property::new(
                "youngs_modulus",
                "Pa",
                5e10,
                1e8,
                (273.15, 373.15),
                Source::Measured {
                    coupon: "C1".into(),
                },
                "1",
            )
            .expect("a modulus"),
        )
        .expect("accepted");
    material
        .accept(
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
    material
}

fn mount(history: &cad::History, settings: StudySettings) -> Mount {
    let extrude = history
        .features
        .iter()
        .find(|f| f.kind == FeatureKind::Extrude)
        .expect("the extrusion")
        .id;
    Mount {
        support: Region {
            name: "root".into(),
            reference: Reference::new(extrude, "face", "left"),
        },
        loaded: Region {
            name: "tip".into(),
            reference: Reference::new(extrude, "face", "right"),
        },
        boundaries: BTreeMap::from([
            ("root".to_owned(), Boundary::Fixed),
            (
                "tip".to_owned(),
                Boundary::Load {
                    n: [200., 0., 0.],
                },
            ),
        ]),
        orientation: BTreeMap::from([("tip".to_owned(), [1., 0., 0.])]),
        settings,
    }
}

#[test]
fn mount_study() {
    let history = bar();
    let built = cad::rebuild(&history).expect("the bar rebuilds");
    assert_eq!(built.solid.extent_mm[0], [-50., 50.]);
    let study_mount = mount(&history, StudySettings::default());
    let mesh = study::mesh(&built, &study_mount.settings).expect("a study mesh");
    let material = alloy();

    let coarse = lince_world::elasticity::study::axial(&mesh, &built, &study_mount, &material, 293.15)
        .expect("the axial mount study");
    // 200 × 100 / (40 × 50,000) = 0.010 mm, with an opposing reaction of 200 N.
    assert!(
        (coarse.extension_mm - 0.010).abs() <= 0.010 * BUDGET,
        "{}",
        coarse.extension_mm
    );
    assert!(
        (coarse.reaction_n + 200.).abs() <= 200. * BUDGET,
        "{}",
        coarse.reaction_n
    );

    // The field maps back to the selected faces, in millimetres: the held end moves least.
    let root = &coarse.displacement.by_region["root"];
    let tip = &coarse.displacement.by_region["tip"];
    assert_eq!(root.unit, "mm");
    assert!(root.max < tip.min);
    // Four elements: the cell centres at 12.5 and 87.5 mm carry 0.00125 and 0.00875 mm.
    assert!((root.mean - 0.00125).abs() < 1e-9);
    assert!((tip.mean - 0.00875).abs() < 1e-9);

    // Repeat with a finer discretization and require convergence within the stated tolerance.
    let finer = mount(
        &history,
        StudySettings {
            refinement: 2,
            ..StudySettings::default()
        },
    );
    let fine_mesh = study::mesh(&built, &finer.settings).expect("a finer mesh");
    let fine = lince_world::elasticity::study::axial(&fine_mesh, &built, &finer, &material, 293.15)
        .expect("the refined study");
    assert!(fine.elements > coarse.elements);
    assert!(fine_mesh.entities.len() > mesh.entities.len());
    assert!((fine.extension_mm - coarse.extension_mm).abs() <= finer.settings.tolerance);
    assert!((fine.extension_mm - 0.010).abs() <= 0.010 * BUDGET);

    // The field is bound to the geometry and the material that produced it.
    let geometry = study::geometry_hash(&built);
    let hash = study::material_hash(&material);
    assert!(coarse.binding.fresh_for(&geometry, &hash));
    let mut softer = alloy();
    softer
        .accept(
            Property::new(
                "youngs_modulus",
                "Pa",
                4e10,
                1e8,
                (273.15, 373.15),
                Source::Measured {
                    coupon: "C1".into(),
                },
                "2",
            )
            .expect("a softer modulus"),
        )
        .expect("accepted");
    assert!(!coarse.binding.fresh_for(&geometry, &study::material_hash(&softer)));

    // Delete a supported face: the study must not run again until the reference is resolved.
    let mut edited = history.clone();
    let Repair::Choices(_) = cad::remove_reference(&mut edited, &study_mount.support.reference)
    else {
        panic!("deleting a face must be a repair decision, not a silent one");
    };
    let without = cad::rebuild(&edited).expect("the part still rebuilds");
    let other_mesh = study::mesh(&without, &study_mount.settings).expect("a mesh of the edit");
    let unresolved =
        lince_world::elasticity::study::axial(&other_mesh, &without, &study_mount, &material, 293.15)
            .expect_err("a deleted support must stop the study");
    assert!(matches!(
        unresolved,
        study::Error::UnresolvedReference { ref region, .. } if region == "root"
    ));
    // The generated field is stale for the edited geometry as well.
    assert!(!coarse
        .binding
        .fresh_for(&study::geometry_hash(&without), &hash));

    // Undo and compare the restored study to its original results.
    let restored = cad::rebuild(&history).expect("the restored bar");
    let restored_mesh = study::mesh(&restored, &study_mount.settings).expect("the restored mesh");
    let again = lince_world::elasticity::study::axial(
        &restored_mesh,
        &restored,
        &study_mount,
        &material,
        293.15,
    )
    .expect("the restored study");
    assert_eq!(again.extension_mm, coarse.extension_mm);
    assert_eq!(again.reaction_n, coarse.reaction_n);
    assert_eq!(again.binding, coarse.binding);
    assert_eq!(again.displacement, coarse.displacement);
}

#[test]
fn a_study_refuses_what_it_cannot_answer() {
    let history = bar();
    let built = cad::rebuild(&history).expect("the bar");
    let base = mount(&history, StudySettings::default());
    let mesh = study::mesh(&built, &base.settings).expect("a mesh");
    let material = alloy();

    // Remove the last support and free motion is flagged, not solved.
    let free = Mount {
        boundaries: BTreeMap::from([(
            "tip".to_owned(),
            Boundary::Load {
                n: [200., 0., 0.],
            },
        )]),
        ..base.clone()
    };
    assert!(matches!(
        lince_world::elasticity::study::axial(&mesh, &built, &free, &material, 293.15),
        Err(study::Error::FreeMotion { .. })
    ));

    // An unsupported boundary condition is reported with its name.
    let odd = Mount {
        boundaries: BTreeMap::from([
            ("root".to_owned(), Boundary::Fixed),
            (
                "tip".to_owned(),
                Boundary::Unsupported("bolt preload".into()),
            ),
        ]),
        ..base.clone()
    };
    let refused = lince_world::elasticity::study::axial(&mesh, &built, &odd, &material, 293.15)
        .expect_err("an unsupported condition");
    assert!(matches!(
        refused,
        study::Error::UnsupportedBoundary { ref name, .. } if name == "bolt preload"
    ));

    // A missing material input is named; it never becomes zero.
    let mut without = alloy();
    without.remove("youngs_modulus");
    let missing = lince_world::elasticity::study::axial(&mesh, &built, &base, &without, 293.15)
        .expect_err("no modulus");
    assert!(matches!(
        missing,
        study::Error::Material { ref property, .. } if property == "youngs_modulus"
    ));
    // An operating point outside the valid range is unavailable, never extrapolated.
    assert!(matches!(
        lince_world::elasticity::study::axial(&mesh, &built, &base, &material, 500.),
        Err(study::Error::Material { .. })
    ));
    // A refinement beyond the element budget is refused before any solving.
    let huge = StudySettings {
        refinement: 5,
        max_elements: 16,
        ..StudySettings::default()
    };
    assert!(matches!(huge.admits(), Err(study::Error::Budget { .. })));
    assert!(study::mesh(&built, &huge).is_err());

    // experiments/ round-trips byte for byte and refuses an unknown field.
    let bytes = base.settings.to_json();
    let reopened = study::from_json(&bytes).expect("the saved study settings");
    assert_eq!(reopened, base.settings);
    assert_eq!(reopened.to_json(), bytes);
    let mut tampered: serde_json::Value = serde_json::from_slice(&bytes).expect("saved JSON");
    tampered["mystery"] = serde_json::json!(1);
    assert!(study::from_json(&serde_json::to_vec(&tampered).expect("JSON")).is_err());
}

#[test]
fn thermal_detail() {
    let settings = StudySettings::default();
    // A uniform slab with a constant heat capacity of 100 J/K: 1 m² × 0.1 m × 1000 kg/m³ × 1 J/(kg K).
    let slab = Slab {
        length: 0.1,
        area: 1.,
        k: 10.,
        density: 1000.,
        cp: 1.,
        source_w: 2.,
        ambient: 300.,
        film: 0.,
        emissivity: 0.,
    };
    assert!((slab.capacity() - 100.).abs() < 1e-9);

    // Uniform heating at 2 W for 60 s: +120 J stored, +1.2 K mean.
    let run = transient_heat::run(slab, &[300.; 9], 6., 10, &settings).expect("a bounded run");
    assert_eq!(run.steps, 10);
    assert!((run.rise_k - 1.2).abs() <= 1.2 * BUDGET, "{}", run.rise_k);
    assert!((run.stored_j - 120.).abs() <= 120. * BUDGET, "{}", run.stored_j);
    assert!((run.absorbed_j - 120.).abs() < 1e-9);
    assert_eq!(run.lost_j, 0.);

    // Project the uniform 1.2 K rise to one temperature at a declared Biot number of 0.05.
    let uniform = vec![1.2; 9];
    let accepted = transient_heat::project(100., &uniform, 0.05, 0.1).expect("a projection");
    assert!(accepted.accepted());
    let reduction = accepted.reduction();
    assert!((reduction.mean_k - 1.2).abs() <= 0.001);
    assert!((reduction.stored_j - 120.).abs() <= 0.1);
    assert!(reduction.recoverable());

    // A linear rise from 0.2 K to 2.2 K across the thickness: the mean and the stored heat are
    // unchanged, and the approximation is rejected for its local deviation.
    let linear: Vec<f64> = (0..9).map(|i| 0.2 + 2.0 * f64::from(i) / 8.).collect();
    let rejected = transient_heat::project(100., &linear, 0.05, 0.1).expect("a projection");
    assert!(!rejected.accepted());
    let numbers = rejected.reduction();
    assert!((numbers.mean_k - 1.2).abs() <= 0.001);
    assert!((numbers.stored_j - 120.).abs() <= 0.1);
    assert!((numbers.deviation_k - 1.0).abs() < 1e-12);
    // The field must be recomputed, not recovered from one temperature.
    assert!(!numbers.recoverable());

    // The uniform case is rejected at a Biot number of 0.1 under the current strict limit.
    let strict = transient_heat::project(100., &uniform, 0.1, 0.1).expect("a projection");
    assert!(matches!(
        strict,
        Projection::Rejected { ref reason, .. } if reason.contains("Biot")
    ));
    assert!((strict.reduction().stored_j - 120.).abs() <= 0.1);

    // An unresolved hot spot is rejected: the face it was picked on is gone.
    let history = bar();
    let built = cad::rebuild(&history).expect("the bar");
    let mesh = study::mesh(&built, &settings).expect("a mesh");
    let hot = Region {
        name: "hot spot".into(),
        reference: Reference::new(cad::FeatureId(99), "face", "top"),
    };
    assert!(matches!(
        study::entities(&mesh, &hot),
        Err(study::Error::UnresolvedReference { .. })
    ));

    // The 1-D slab model is constrained to its valid geometry, naming the violated condition.
    let rod = Slab {
        length: 1.,
        area: 0.0001,
        ..slab
    };
    let violation = rod.admits().expect_err("a rod is not a slab");
    assert!(
        violation.to_string().contains("1-D slab model does not apply"),
        "{violation}"
    );
    assert!(matches!(
        transient_heat::run(rod, &[300.; 9], 1., 1, &settings),
        Err(study::Error::Geometry { .. })
    ));
    let admitted = steady_heat::solve_region(
        SlabGeometry {
            length_m: 0.1,
            area_m2: 0.2,
        },
        2.,
        [
            Face::Fixed(400.),
            Face::Film {
                ambient: 300.,
                h: 20.,
                emissivity: 0.,
            },
        ],
        8,
    )
    .expect("the admitted slab");
    assert!((admitted.power - 200.).abs() < 1e-8);
    assert!(matches!(
        steady_heat::solve_region(
            SlabGeometry {
                length_m: 1.,
                area_m2: 0.01,
            },
            2.,
            [Face::Fixed(400.), Face::Fixed(300.)],
            8,
        ),
        Err(study::Error::Geometry { .. })
    ));

    // A face condition this model does not have is reported, never approximated into one it does.
    let unsupported = steady_heat::face_of("vent", &Boundary::Heat { w: 2. }, 300.)
        .expect_err("the slab has no face source");
    assert!(matches!(
        unsupported,
        study::Error::UnsupportedBoundary { ref name, .. } if name.contains("heat")
    ));
    assert!(steady_heat::face_of("case", &Boundary::Fixed, 300.).is_ok());
}
