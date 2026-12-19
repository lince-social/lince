//! Ailuros 04 · **New part**: the part editor's route, one change at a time, each previewed with
//! its failed constraints and dependent mounts before it is accepted.
//!
//! Every expected value is a hand calculation, never a value read back from the code under test:
//!
//! - an 80 × 40 × 8 mm block is 25,600 mm³; with a Ø10 mm through hole it is
//!   (3200 − 25π) × 8 ≈ 24,971.6815 mm³ (`04-solids.lingua`);
//! - widening to 100 mm adds 20 × 40 × 8 = 6,400 mm³, and with the left face held at x = 0 the
//!   bore moves from assembly x = 40 to 50 mm while its local x stays 0 (04, Evidence);
//! - an 8 mm wide plate cannot hold a 10 mm hole: the hole fails, its mount is lost, and the
//!   accepted part is unchanged;
//! - a sketch on a plane 5 mm above the base extrudes 8 mm from z = 5 to z = 13 mm.
//!
//! 04's absolute limits: 0.001 mm for coordinates and diameters, 0.01 mm³ for volume.

use std::f64::consts::PI;

use lince_world::cad::edit::{self, Change, MountChange};
use lince_world::cad::history::{self as cad, Error, FeatureId, FeatureKind, Parameter, Reference};

const LENGTH_MM: f64 = 0.001;
const VOLUME_MM3: f64 = 0.01;

/// A length typed into a millimetre field.
fn mm(text: &str) -> Parameter {
    Parameter::typed(text, "mm").expect("a length as a builder types it")
}

/// Previews `change`, requires it to be acceptable, accepts it and reads the saved bytes back.
fn accept(part: &mut cad::History, change: Change) -> edit::Preview {
    let preview = edit::preview(part, &change).expect("a change the part can take");
    assert!(preview.acceptable(), "{preview}");
    *part = preview.candidate.clone();
    let bytes = part.to_json();
    assert_eq!(&cad::from_json(&bytes).expect("the saved part"), part);
    preview
}

fn feature(part: &cad::History, kind: FeatureKind) -> FeatureId {
    part.features
        .iter()
        .find(|f| f.kind == kind)
        .unwrap_or_else(|| panic!("the part has a {}", kind.word()))
        .id
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= LENGTH_MM)
}

#[test]
fn new_part() {
    // A new part is its name and its base plane: valid, in progress, with no body yet.
    let mut part = edit::new_part("carrier").expect("a new part");
    assert_eq!(part.name.as_deref(), Some("carrier"));
    let base = part.features[0].id;
    let started = cad::evaluate(&part).expect("a part in progress evaluates");
    assert!(!started.has_body());
    assert!(
        cad::rebuild(&part).is_err(),
        "a consumer that needs a solid is told there is none yet"
    );

    // A second datum plane, 5 mm above the base: its offset is from the base, not from a plane.
    accept(&mut part, Change::Plane { offset: mm("5 mm") });
    let raised = part.features[1].id;
    let planes = cad::evaluate(&part).expect("two planes");
    assert_eq!(
        planes.anchor_mm(&Reference::new(raised, "plane", "base")),
        Some([0., 0., 5.])
    );

    // Choose the base plane and constrain the sketch 80 × 40 mm.
    let sketched = accept(
        &mut part,
        Change::Sketch {
            plane: base,
            width: mm("80"),
            depth: mm("40 mm"),
        },
    );
    assert!(sketched.mounts.is_empty(), "a sketch fastens nothing");
    let sketch = feature(&part, FeatureKind::Sketch);

    // Extrude it 8 mm: 80 × 40 × 8 = 25,600 mm³.
    let extruded = accept(&mut part, Change::Extrude { height: mm("8") });
    let block = extruded.volume_after_mm3().expect("a body");
    assert!((block - 25_600.).abs() <= VOLUME_MM3, "{block}");
    let body = feature(&part, FeatureKind::Extrude);

    // Cut a Ø10 mm hole at the centre of the top face: (3200 − 25π) × 8 mm³.
    let drilled = accept(
        &mut part,
        Change::Hole {
            face: "top".into(),
            diameter: mm("10"),
            x: mm("0"),
            y: mm("0"),
        },
    );
    let analytic = (3200. - 25. * PI) * 8.;
    assert!((analytic - 24_971.6815).abs() < 1e-3);
    let plate = drilled.volume_after_mm3().expect("the drilled body");
    assert!((plate - analytic).abs() <= VOLUME_MM3, "{plate}");
    assert!(
        matches!(drilled.mounts.as_slice(), [MountChange::Added(m)] if m.what == "hole Ø10 mm"),
        "the preview names the new mount: {drilled}"
    );
    let hole = feature(&part, FeatureKind::Hole);
    let bore = Reference::new(hole, "face", "bore");

    // Hold the left face at x = 0 in the assembly frame: the bore is then at assembly x = 40.
    accept(
        &mut part,
        Change::Hold {
            face: "left".into(),
            at_mm: [0., 0., 0.],
        },
    );
    let built = cad::rebuild(&part).expect("the accepted carrier");
    let local = built.anchor_mm(&bore).expect("the bore's axis");
    assert!(close(local, [0., 0., 4.]), "{local:?}");
    assert!(close(built.assembly_mm(local), [40., 0., 4.]));
    assert_eq!(
        built.anchor_mm(&Reference::new(body, "face", "left")),
        Some([-40., 0., 0.])
    );

    // Edit a dimension in the feature list: 8 mm cannot hold the 10 mm hole. The preview names
    // the failed feature and the mount that hangs on it; nothing is accepted.
    let accepted = part.clone();
    let narrow = edit::preview(
        &part,
        &Change::Parameter {
            feature: sketch,
            name: "width".into(),
            value: mm("8"),
        },
    )
    .expect("previewed");
    assert!(!narrow.acceptable());
    assert_eq!(narrow.failures().len(), 1);
    assert_eq!(narrow.failures()[0].feature, hole);
    assert!(narrow.failures()[0].reason.contains("leaves the body"));
    let lost = narrow.lost();
    assert_eq!(lost.len(), 1, "{narrow}");
    assert!(matches!(lost[0], MountChange::Lost { before, .. } if before.reference == bore));
    assert!(
        narrow.mounts.iter().any(
            |m| matches!(m, MountChange::Kept(held) if held.what == "held left face")
        ),
        "the held face hangs on the extrusion, which still builds: {narrow}"
    );
    assert!(narrow.to_string().starts_with("Not acceptable"));
    assert_eq!(part, accepted, "a preview never changes the accepted part");

    // A zero width fails the sketch itself, and every dependent feature and mount with it.
    let zero = edit::preview(
        &part,
        &Change::Parameter {
            feature: sketch,
            name: "width_mm".into(),
            value: mm("0"),
        },
    )
    .expect("previewed");
    assert_eq!(zero.failures()[0].feature, sketch);
    assert!(zero.failures()[0].dependents.contains(&body));
    assert!(zero.failures()[0].dependents.contains(&hole));
    assert_eq!(zero.lost().len(), 2, "{zero}");

    // Widen to 100 mm: acceptable, 6,400 mm³ more, and the bore moves from assembly x = 40 to 50
    // while its local x stays 0. The held face stays at x = 0 in the assembly.
    let wide = accept(
        &mut part,
        Change::Parameter {
            feature: sketch,
            name: "width_mm".into(),
            value: mm("100"),
        },
    );
    let wider = wide.volume_after_mm3().expect("the wider body");
    assert!((wider - plate - 6_400.).abs() <= VOLUME_MM3, "{wider}");
    let moved = wide
        .mounts
        .iter()
        .find_map(|m| match m {
            MountChange::Moved { before, after } if after.reference == bore => {
                Some((before.clone(), after.clone()))
            }
            _ => None,
        })
        .expect("the bore moves in the assembly");
    assert!(close(moved.0.assembly_mm, [40., 0., 4.]));
    assert!(close(moved.1.assembly_mm, [50., 0., 4.]));
    assert!(close(moved.0.local_mm, moved.1.local_mm));
    let held = wide
        .mounts
        .iter()
        .find_map(|m| match m {
            MountChange::Moved { after, .. } if after.what == "held left face" => Some(after),
            _ => None,
        })
        .expect("the held face's local point moves with the widened profile");
    assert!(close(held.assembly_mm, [0., 0., 0.]));

    // A named dimension drives the sketch: setting it moves the part, and the sketch can be
    // followed back to it.
    accept(
        &mut part,
        Change::Dimension {
            name: "plate_width".into(),
            value: mm("100"),
        },
    );
    accept(
        &mut part,
        Change::Parameter {
            feature: sketch,
            name: "width_mm".into(),
            value: mm("plate_width"),
        },
    );
    let driven = cad::rebuild(&part).expect("the driven carrier");
    assert!(driven.driven["plate_width"].contains(&sketch));
    let back = accept(
        &mut part,
        Change::Dimension {
            name: "plate_width".into(),
            value: mm("80"),
        },
    );
    let restored = back.volume_after_mm3().expect("the carrier at 80 mm");
    assert!((restored - analytic).abs() <= VOLUME_MM3, "{restored}");
    // A parameter naming a dimension the part does not have fails on reading, before acceptance.
    let unknown = edit::preview(
        &part,
        &Change::Parameter {
            feature: sketch,
            name: "depth".into(),
            value: mm("plate_depth"),
        },
    )
    .expect("previewed");
    assert_eq!(unknown.failures()[0].feature, sketch);
    assert!(unknown.failures()[0].reason.contains("plate_depth"));

    // Refusals by name, each leaving the part as it was.
    assert!(matches!(
        Parameter::typed("8 cm", "mm"),
        Err(Error::Unit { .. })
    ));
    assert!(matches!(
        edit::propose(
            &part,
            &Change::Parameter {
                feature: hole,
                name: "radius".into(),
                value: mm("3"),
            }
        ),
        Err(Error::Parameter { .. })
    ));
    assert!(matches!(
        edit::propose(&part, &Change::Extrude { height: mm("4") }),
        Err(Error::Refused { .. })
    ));
    assert!(matches!(
        edit::propose(
            &part,
            &Change::Sketch {
                plane: raised,
                width: mm("10"),
                depth: mm("10"),
            }
        ),
        Err(Error::Refused { .. })
    ));
    assert!(matches!(
        edit::propose(
            &part,
            &Change::Hole {
                face: "left".into(),
                diameter: mm("3"),
                x: mm("0"),
                y: mm("0"),
            }
        ),
        Err(Error::Refused { .. })
    ));

    // Choosing the raised plane instead: the body starts 5 mm up and ends 8 mm above that.
    let mut spacer = edit::new_part("spacer").expect("a second part");
    accept(&mut spacer, Change::Plane { offset: mm("5") });
    let up = spacer.features[1].id;
    assert!(matches!(
        edit::propose(
            &spacer,
            &Change::Extrude { height: mm("8") }
        ),
        Err(Error::Refused { .. })
    ));
    accept(
        &mut spacer,
        Change::Sketch {
            plane: up,
            width: mm("20"),
            depth: mm("10"),
        },
    );
    accept(&mut spacer, Change::Extrude { height: mm("8") });
    let solid = cad::rebuild(&spacer).expect("the spacer").solid;
    assert!((solid.extent_mm[2][0] - 5.).abs() <= LENGTH_MM);
    assert!((solid.extent_mm[2][1] - 13.).abs() <= LENGTH_MM);
    assert!((solid.volume_mm3 - 20. * 10. * 8.).abs() <= VOLUME_MM3);

    // The blank part a project seeds reads as an empty part and is written back under the schema
    // the project registers, so its next edit stays writable.
    let seed = br#"{"schema":"ailuros.features/1","name":"head","features":[]}"#;
    let blank = cad::from_json(seed).expect("the seeded blank part");
    assert_eq!(blank.name.as_deref(), Some("head"));
    assert!(blank.features.is_empty());
    let rewritten = blank.to_json();
    assert!(String::from_utf8_lossy(&rewritten).contains("\"ailuros.features/1\""));
    assert_eq!(cad::from_json(&rewritten).expect("rewritten"), blank);
}
