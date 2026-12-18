//! Ailuros 04 · `editable_carrier`.
//!
//! The carrier plate is sketched here from the Record's dimensions — 80 × 40 × 8 mm with a 10 mm
//! through bore — without opening the packaged example. Expected values are quoted from
//! `institute/trails/ailuros/04-solids.lingua`:
//!
//! - `exact_mm3` = (3200 − 25π) × 8 ≈ 24,971.6815 mm³, `centroid_z` = 4 mm;
//! - widening 80 → 100 mm increases the volume by 6,400 mm³;
//! - the local bore centre stays at x = 0 while its assembly position moves from x = 40 to 50 mm;
//! - absolute limits of 0.001 mm for coordinates and diameters and 0.01 mm³ for volume;
//! - a 40 mm bore consumes the entire depth: it is rejected and the previous solid retained.

use std::collections::BTreeMap;

use lince_world::cad::history::{
    self as cad, FeatureKind, Parameter, Reference, Repair, RepairChoice,
};

/// 04's absolute limits for this analytic plate.
const LENGTH_MM: f64 = 0.001;
const VOLUME_MM3: f64 = 0.01;

fn feature_of(history: &cad::History, kind: FeatureKind) -> cad::FeatureId {
    history
        .features
        .iter()
        .find(|f| f.kind == kind)
        .unwrap_or_else(|| panic!("the history has a {} feature", kind.word()))
        .id
}

fn mm(value: f64, text: &str) -> Parameter {
    Parameter::new(value, "mm", text).expect("a dimension with its unit")
}

#[test]
fn editable_carrier() {
    let mut history = cad::plate(80., 40., 8., 10.).expect("the carrier plate of 04");
    let built = cad::rebuild(&history).expect("a rebuilt carrier");

    // (3200 − 25π) × 8 ≈ 24,971.6815 mm³, measured against the unrounded formula.
    let analytic = cad::plate_volume_mm3(80., 40., 8., 10.);
    assert!((analytic - (3200. - 25. * std::f64::consts::PI) * 8.).abs() < 1e-9);
    assert!((built.solid.volume_mm3 - analytic).abs() <= VOLUME_MM3);
    assert!((built.solid.volume_mm3 - 24_971.6815).abs() < 1e-3);
    // The plate is centred on its local z axis with its base at z = 0, so centroid_z = 4 mm.
    assert_eq!(built.solid.extent_mm[2], [0., 8.]);
    assert!(((built.solid.extent_mm[2][0] + built.solid.extent_mm[2][1]) / 2. - 4.).abs() < 1e-12);

    // The bore is named by the feature that drilled it, never by a facet index.
    let hole = feature_of(&history, FeatureKind::Hole);
    let extrude = feature_of(&history, FeatureKind::Extrude);
    let sketch = feature_of(&history, FeatureKind::Sketch);
    let bore = Reference::new(hole, "face", "bore");
    let drilled = built.bore(&bore).expect("the carrier's bore");
    assert!((drilled.diameter_mm - 10.).abs() <= LENGTH_MM);
    assert!(drilled.centre_mm[0].abs() <= LENGTH_MM);
    // Local frame: the bore is on the plate's own axis. Assembly frame: the left edge is held at
    // x = 0, so the bore sits at x = 40 mm.
    let local = built.anchor_mm(&bore).expect("the bore's point");
    assert!(local[0].abs() <= LENGTH_MM);
    assert!((built.assembly_mm(local)[0] - 40.).abs() <= LENGTH_MM);

    // mechanical/ round-trips byte for byte on a no-op and refuses an unknown field.
    let bytes = history.to_json();
    let reopened = cad::from_json(&bytes).expect("the saved feature history");
    assert_eq!(reopened, history);
    assert_eq!(reopened.to_json(), bytes);
    let mut tampered: serde_json::Value = serde_json::from_slice(&bytes).expect("saved JSON");
    tampered["mystery"] = serde_json::json!(1);
    assert!(cad::from_json(&serde_json::to_vec(&tampered).expect("tampered JSON")).is_err());

    // Widen the plate with its left edge held: one named dimension drives the sketch.
    let driven: std::collections::BTreeSet<cad::FeatureId> = [sketch].into_iter().collect();
    assert_eq!(built.driven["width_mm"], driven);
    history
        .parameters
        .insert("width_mm".into(), mm(100., "100"));
    let wide = cad::rebuild(&history).expect("the widened carrier");
    // 20 × 40 × 8 = 6,400 mm³ more material.
    assert!((wide.solid.volume_mm3 - built.solid.volume_mm3 - 6_400.).abs() <= VOLUME_MM3);
    let left = Reference::new(extrude, "face", "left");
    let held = wide.anchor_mm(&left).expect("the left face");
    assert!(wide.assembly_mm(held)[0].abs() <= LENGTH_MM);
    assert!((held[0] + 50.).abs() <= LENGTH_MM);
    let moved = wide.anchor_mm(&bore).expect("the bore after widening");
    assert!(moved[0].abs() <= LENGTH_MM, "the local bore centre stays at x = 0");
    assert!((wide.assembly_mm(moved)[0] - 50.).abs() <= LENGTH_MM);
    assert!((wide.bore(&bore).expect("the bore").diameter_mm - 10.).abs() <= LENGTH_MM);

    // Reopen the project: the history is saved under the package's `mechanical/` as a file,
    // read back from that file and rebuilt, and both frames and the diameter survive.
    let root = std::env::temp_dir().join(format!("lince-editable-carrier-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let saved = history.save(&root, "carrier").expect("saved under mechanical/");
    assert_eq!(saved, root.join("mechanical").join("carrier.json"));
    let reopened = cad::History::open(&root, "carrier").expect("reopened from the file");
    assert_eq!(reopened, history);
    let after = cad::rebuild(&reopened).expect("rebuilt");
    let local = after.anchor_mm(&bore).expect("the reopened bore");
    assert!(local[0].abs() <= LENGTH_MM, "local x = 0 after reopen: {local:?}");
    assert!(
        (after.assembly_mm(local)[0] - 50.).abs() <= LENGTH_MM,
        "assembly x = 50 mm after reopen: {:?}",
        after.assembly_mm(local)
    );
    let reopened_bore = after.bore(&bore).expect("the reopened bore's surface");
    assert!((reopened_bore.diameter_mm - 10.).abs() <= LENGTH_MM);
    assert!((after.solid.volume_mm3 - wide.solid.volume_mm3).abs() <= VOLUME_MM3);
    // A name that would leave `mechanical/` is refused before anything is written.
    for name in ["../carrier", "a/b", "", "Carrier"] {
        assert!(history.save(&root, name).is_err(), "{name:?}");
    }
    std::fs::remove_dir_all(&root).expect("cleaned up");

    // A chamfer references one vertical edge of the extrusion.
    let edge = Reference::new(extrude, "edge", "left-front");
    let chamfer = history
        .push(
            FeatureKind::Chamfer,
            vec![edge.clone()],
            BTreeMap::from([("distance_mm".into(), mm(2., "2"))]),
        )
        .expect("a chamfer on the referenced edge");
    let finished = cad::rebuild(&history).expect("the chamfered carrier");
    // A 2 mm chamfer over 8 mm of height removes 2²/2 × 8 = 16 mm³.
    assert!((wide.solid.volume_mm3 - finished.solid.volume_mm3 - 16.).abs() <= VOLUME_MM3);

    let snapshot = history.clone();
    let identities: Vec<cad::FeatureId> = history.features.iter().map(|f| f.id).collect();
    // The state undo returns to is the one saved under `mechanical/` before the removal.
    let undo_root =
        std::env::temp_dir().join(format!("lince-editable-carrier-undo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&undo_root);
    history.save(&undo_root, "carrier").expect("saved before the removal");

    // Removing the referenced edge requires a repair choice: nothing is retargeted silently.
    let Repair::Choices(choices) = cad::remove_reference(&mut history, &edge) else {
        panic!("removing a referenced edge must offer repair choices");
    };
    assert!(choices.contains(&RepairChoice::Suppress { feature: chamfer }));
    assert!(choices.iter().any(|choice| matches!(
        choice,
        RepairChoice::Retarget { feature, to, .. }
            if *feature == chamfer && to.tag == "right-front"
    )));
    // Until a choice is applied the rebuild fails, naming the dependent feature.
    let failures = cad::rebuild(&history).expect_err("a removed reference must not rebuild");
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].feature, chamfer);
    assert!(cad::describe(&failures).contains("needs a repair choice"));
    // Removing it twice is impossible, not a second set of choices.
    assert!(matches!(
        cad::remove_reference(&mut history, &edge),
        Repair::Impossible(_)
    ));

    let mut repaired = history.clone();
    cad::apply(&mut repaired, &RepairChoice::Suppress { feature: chamfer }).expect("the repair");
    let suppressed = cad::rebuild(&repaired).expect("the repaired carrier");
    assert_eq!(suppressed.suppressed, vec![chamfer]);
    assert!((suppressed.solid.volume_mm3 - wide.solid.volume_mm3).abs() <= VOLUME_MM3);
    // The repair renumbers nothing: the suppressed chamfer keeps its identity and its place.
    assert_eq!(
        repaired.features.iter().map(|f| f.id).collect::<Vec<_>>(),
        identities
    );
    // The repaired state is saved over the file, as an accepted change would be.
    repaired.save(&undo_root, "carrier").expect("the repair saved");
    let edited = cad::History::open(&undo_root, "carrier").expect("the repaired file");
    assert!(edited.removed.contains(&edge), "the removal is saved with the history");

    // Undo: the file holds the state before the removal again, and reopening it brings back
    // the original feature identities, the chamfer on its edge, the bytes and the solid.
    snapshot.save(&undo_root, "carrier").expect("the undo written");
    history = cad::History::open(&undo_root, "carrier").expect("the undone file");
    std::fs::remove_dir_all(&undo_root).expect("cleaned up");
    assert_eq!(
        history.features.iter().map(|f| f.id).collect::<Vec<_>>(),
        identities
    );
    assert!(history.removed.is_empty(), "the removal is undone with the rest");
    let undone = history.feature_mut(chamfer).expect("the chamfer");
    assert!(!undone.suppressed && undone.inputs == vec![edge.clone()]);
    assert_eq!(history.to_json(), snapshot.to_json());
    let restored = cad::rebuild(&history).expect("the restored carrier");
    assert_eq!(restored.solid.volume_mm3, finished.solid.volume_mm3);
    assert_eq!(restored.references, finished.references);

    // A 40 mm bore would consume the entire depth. Reject it and retain the previous solid.
    let mut rejected = snapshot.clone();
    rejected
        .feature_mut(hole)
        .expect("the bore feature")
        .parameters
        .insert("diameter_mm".into(), mm(40., "40"));
    let refused = cad::rebuild(&rejected).expect_err("a 40 mm bore leaves no depth");
    assert_eq!(refused[0].feature, hole);
    assert_eq!(
        cad::rebuild(&snapshot)
            .expect("the accepted history still rebuilds")
            .solid
            .volume_mm3,
        finished.solid.volume_mm3
    );
}

#[test]
fn original_precision_and_units_survive_the_round_trip() {
    let mut history = cad::plate(80., 40., 8., 10.).expect("the carrier plate");
    // The authored text is what is saved: 0.010 mm never becomes 0.01 mm.
    let authored = Parameter::new(0.01, "mm", "0.010").expect("an authored precision");
    assert_eq!(authored.text, "0.010");
    let plane = feature_of(&history, FeatureKind::Plane);
    history
        .feature_mut(plane)
        .expect("the base plane")
        .parameters
        .insert("offset_mm".into(), authored.clone());
    let bytes = history.to_json();
    let reopened = cad::from_json(&bytes).expect("the saved history");
    assert_eq!(
        reopened
            .feature(plane)
            .expect("the reopened plane")
            .parameters["offset_mm"],
        authored
    );
    assert_eq!(reopened.to_json(), bytes);
    assert!(String::from_utf8(bytes).expect("UTF-8").contains("\"0.010\""));

    // A value with no unit is refused, and so is a text that is not the value.
    assert!(Parameter::new(8., "", "8").is_err());
    assert!(Parameter::new(8., "mm", "8.5").is_err());
    // A feature parameter in the wrong unit is refused by name rather than converted.
    let sketch = feature_of(&history, FeatureKind::Sketch);
    history
        .feature_mut(sketch)
        .expect("the sketch")
        .parameters
        .insert(
            "depth_mm".into(),
            Parameter::new(40., "cm", "40").expect("a value in centimetres"),
        );
    let failures = cad::rebuild(&history).expect_err("mm is not cm");
    assert_eq!(failures[0].feature, sketch);
    assert!(failures[0].reason.contains("depth_mm"));
}
