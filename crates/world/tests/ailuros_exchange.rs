//! Ailuros 04 · "Exchange accepted solids as STEP AP242 files (`.step`) with precise boundary
//! representation. Import a foreign solid as a versioned base feature and allow new operations on
//! it. Report missing or unsupported geometry… Give 05 and 07 the geometry, frames, tolerances,
//! volume and centroid for the selected revision… Editing the original bore must invalidate both
//! exports."
//!
//! What needs no kernel is checked here: the revision an export is stamped with, the record 05
//! and 07 read, and an imported solid as a base feature lowered for the kernel with every later
//! feature on it. The kernel's side — the AP242 file read back by brepkit and by Open CASCADE,
//! the 3MF build's recheck, and an Open CASCADE file imported and drilled — is checked in
//! `crates/laboratory/tests/ailuros_cad_workers.rs`, in the `cad-workers` job.
//!
//! The part with the bore, numbered as the editor numbers it: 1 the base plane · 2 a drawing of
//! the 80 × 40 mm outline · 3 that drawing extruded 8 mm, named `plate` · 4 a Ø10 hole through
//! `plate`'s top.

use lince_world::cad::edit::{self, Change};
use lince_world::cad::exchange::{
    BuildSettings, BuildStamp, Freshness, Imported, ImportedEdge, ImportedFace, Measured,
    RECORD_SCHEMA, Record, Recheck, Stamp,
};
use lince_world::cad::history::{self as cad, FeatureId, History, Parameter, Reference, from_json};
use lince_world::cad::sketch;
use lince_world::cad::solid::{BodyMeasure, Frame, Region, Step};

fn add(history: &mut History, change: Change) -> FeatureId {
    let id = history.next_id();
    let preview = edit::preview(history, &change).expect("a change the part can take");
    assert!(preview.acceptable(), "{preview}");
    *history = preview.candidate;
    id
}

fn carrier() -> History {
    let mut part = edit::new_part("carrier").expect("a blank part");
    let outline = add(&mut part, Change::Drawing { plane: FeatureId(1) });
    for op in ["line 0,0 80,0", "line 80,0 80,40", "line 80,40 0,40", "line 0,40 0,0"] {
        add(
            &mut part,
            Change::Draw {
                drawing: outline,
                op: sketch::parse_op(op).expect(op),
                suppress: Vec::new(),
            },
        );
    }
    for command in ["extrude 2 8 as plate", "drill plate/face:top 10 at 40,20"] {
        let change = edit::parse_solid(&part, command).expect(command);
        add(&mut part, change);
    }
    part
}

const STEP_SHA: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const BUILD_SHA: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// The record of `part` at its current revision, with both exports stamped with it.
fn record(part: &History) -> Record {
    let revision = part.revision();
    let built = cad::rebuild(part).expect("the part rebuilds");
    let settings = BuildSettings::parse("0.01", "+z", "production").expect("settings");
    let recheck = Recheck::compare(
        Measured {
            unit: "millimeter".into(),
            extent_mm: [[0., 80.], [0., 40.], [0., 8.]],
            expected_extent_mm: [[0., 80.], [0., 40.], [0., 8.]],
            volume_mm3: 24_971.68,
            expected_volume_mm3: 24_971.68,
            volume_bound_mm3: 1.,
            layers: Vec::new(),
        },
        0.01,
    );
    Record {
        schema: RECORD_SCHEMA.into(),
        part: "carrier".into(),
        revision: revision.clone(),
        kernel: "brepkit".into(),
        version: "4.12.9".into(),
        model_precision_mm: 1e-7,
        offset_mm: built.offset_mm,
        frames: built.frames.iter().map(|(r, f)| (r.to_string(), *f)).collect(),
        axes: built.axes.iter().map(|(r, a)| (r.to_string(), *a)).collect(),
        bodies: vec![BodyMeasure {
            body: "3".into(),
            volume_mm3: 24_971.68,
            volume_error_mm3: 0.001,
            area_mm2: 8_000.,
            centroid_mm: [40., 20., 4.],
            extent_mm: [[0., 80.], [0., 40.], [0., 8.]],
        }],
        step: Some(Stamp {
            path: "mechanical/carrier.step".into(),
            revision: revision.clone(),
            sha256: STEP_SHA.into(),
        }),
        build: Some(BuildStamp {
            stamp: Stamp {
                path: "mechanical/carrier.3mf".into(),
                revision,
                sha256: BUILD_SHA.into(),
            },
            extensions: settings.used(),
            settings,
            transform: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [-40., -20., 0.]],
            recheck,
        }),
    }
}

/// Editing the original bore leaves both exports behind it: each was stamped with the revision
/// it was made from, and the edit makes a new one. Reading the part back unchanged keeps the
/// revision, so nothing else invalidates them.
#[test]
fn editing_the_bore_invalidates_both_exports() {
    let part = carrier();
    let made = record(&part);
    let (step, build) = made.freshness(&part.revision(), Some(STEP_SHA), Some(BUILD_SHA));
    assert_eq!((step, build), (Freshness::Current, Freshness::Current));
    assert!(made.at(&part.revision()).is_ok());

    // Saved and read back: the same revision, so both stay current.
    let reread = from_json(&part.to_json()).expect("the part reads back");
    assert_eq!(reread.revision(), part.revision());

    // The bore goes from Ø10 to Ø12.
    let mut edited = part.clone();
    add(
        &mut edited,
        Change::Parameter {
            feature: FeatureId(4),
            name: "diameter_mm".into(),
            value: Parameter::of(12., "mm").expect("12 mm"),
        },
    );
    let now = edited.revision();
    assert_ne!(now, part.revision());
    let (step, build) = made.freshness(&now, Some(STEP_SHA), Some(BUILD_SHA));
    for f in [&step, &build] {
        assert_eq!(
            *f,
            Freshness::Stale {
                made: part.revision(),
                now: now.clone()
            }
        );
        assert!(f.to_string().starts_with("stale"), "{f}");
    }
    // 05 and 07 refuse the record of the earlier revision by name.
    let refused = made.at(&now).unwrap_err();
    assert!(refused.contains("mechanical/carrier.solid.json") && refused.contains("export it again"));
    // An export file replaced by other bytes is not the export, whatever its revision.
    let (step, _) = made.freshness(&part.revision(), Some(BUILD_SHA), Some(BUILD_SHA));
    assert_eq!(
        step,
        Freshness::Altered {
            path: "mechanical/carrier.step".into()
        }
    );
    // The record reads back as written, with the frames 05 places by.
    let back = Record::from_json(&made.to_json()).expect("the record reads back");
    assert_eq!(back, made);
    assert!(back.frames.contains_key("3/face:top"));
    let (volume, centroid) = back.mass();
    assert_eq!((volume, centroid), (24_971.68, [40., 20., 4.]));
}

/// An 80 × 40 × 8 mm box as an import reads it: its bottom and top faces with their frames
/// (the top's outline exact), and one edge.
fn foreign(sha256: &str) -> Imported {
    Imported {
        file: "mechanical/imports/box.step".into(),
        sha256: sha256.into(),
        kernel: "brepkit".into(),
        version: "4.12.9".into(),
        volume_mm3: 25_600.,
        volume_error_mm3: 0.001,
        area_mm2: 8_320.,
        centroid_mm: [0., 0., 4.],
        extent_mm: [[-40., 40.], [-20., 20.], [0., 8.]],
        faces: vec![
            ImportedFace {
                tag: "f1".into(),
                frame: Frame {
                    origin: [0., 0., 0.],
                    x: [1., 0., 0.],
                    y: [0., -1., 0.],
                    normal: [0., 0., -1.],
                },
                point_mm: [0., 0., 0.],
                area_mm2: 3_200.,
                outline: None,
            },
            ImportedFace {
                tag: "f2".into(),
                frame: Frame::at_height(8.),
                point_mm: [0., 0., 8.],
                area_mm2: 3_200.,
                outline: Some(Region::rectangle(80., 40.)),
            },
        ],
        cylinders: Vec::new(),
        edges: vec![ImportedEdge {
            tag: "e1".into(),
            point_mm: [0., -20., 8.],
        }],
    }
}

/// A foreign solid is a versioned base feature: it publishes its faces with their frames, a hole
/// drilled on its top is lowered as the program reads it by hand (a Ø6 through hole down from
/// (10, 5, 8)), the record survives a save byte for byte, and a new version of the file replaces
/// it under the same identity, changing the revision. The kernel gets the file's text only when
/// the project still holds that version.
#[test]
fn a_foreign_solid_is_a_versioned_base_feature_later_features_build_on() {
    let old = "a".repeat(64);
    let new = "b".repeat(64);
    let mut part = edit::new_part("adapter").expect("a blank part");
    let import = add(
        &mut part,
        Change::Import {
            name: "foreign".into(),
            imported: foreign(&old),
        },
    );
    assert_eq!(import, FeatureId(2));
    let drill = edit::parse_solid(&part, "drill foreign/face:f2 6 at 10,5").expect("a drill");
    let hole = add(&mut part, drill);
    let built = cad::rebuild(&part).expect("the part rebuilds");

    let top = Reference::new(import, "face", "f2");
    assert_eq!(built.frames.get(&top), Some(&Frame::at_height(8.)));
    assert!(built.references.contains(&Reference::new(import, "edge", "e1")));
    assert!(built.references.contains(&Reference::new(import, "body", "solid")));
    assert_eq!(
        built.program.steps,
        vec![
            Step::Import {
                body: "2".into(),
                file: "mechanical/imports/box.step".into(),
                sha256: old.clone(),
                step: None,
            },
            Step::Hole {
                body: "2".into(),
                origin: [10., 5., 8.],
                direction: [0., 0., -1.],
                diameter_mm: 6.,
                depth_mm: None,
            },
        ]
    );
    assert_eq!(built.current_body(hole), Some(import));
    // The top it was drilled from is watched through the kernel, against its exact outline.
    assert_eq!(
        built.program.faces.iter().map(|w| w.reference.as_str()).collect::<Vec<_>>(),
        ["2/face:f2"]
    );

    // Saved and read back byte for byte, record and all.
    let bytes = part.to_json();
    let back = from_json(&bytes).expect("the part reads back");
    assert_eq!(back.to_json(), bytes);
    assert_eq!(back.imports.get(&import), Some(&foreign(&old)));

    // The kernel is handed the text only of the version recorded.
    let mut program = built.program.clone();
    assert!(program.attached().is_err());
    let changed = program
        .attach(&|_: &str| Some((b"ISO-10303-21;".to_vec(), new.clone())))
        .unwrap_err();
    assert!(changed.contains("import it again"), "{changed}");
    program
        .attach(&|file: &str| {
            (file == "mechanical/imports/box.step").then(|| (b"ISO-10303-21;".to_vec(), old.clone()))
        })
        .expect("the recorded version attaches");
    assert!(program.attached().is_ok());

    // Importing the new version keeps the feature and its hole, and changes the revision.
    let before = part.revision();
    add(
        &mut part,
        Change::Reimport {
            feature: import,
            imported: foreign(&new),
        },
    );
    assert_ne!(part.revision(), before);
    let built = cad::rebuild(&part).expect("the hole stays on the new version");
    assert!(matches!(&built.program.steps[0], Step::Import { sha256, .. } if *sha256 == new));
    // The same version again, or another file, is refused by name.
    let again = edit::propose(
        &part,
        &Change::Reimport {
            feature: import,
            imported: foreign(&new),
        },
    )
    .unwrap_err();
    assert!(format!("{again:?}").contains("already holds this version"));
    let mut other = foreign(&new);
    other.file = "mechanical/imports/other.step".into();
    assert!(
        edit::propose(
            &part,
            &Change::Reimport {
                feature: import,
                imported: other
            }
        )
        .is_err()
    );
    // A record whose tags skip is refused before it reaches the part.
    let mut skipped = foreign(&old);
    skipped.faces[1].tag = "f7".into();
    assert!(
        edit::propose(
            &part,
            &Change::Import {
                name: "skipped".into(),
                imported: skipped
            }
        )
        .is_err()
    );
}
