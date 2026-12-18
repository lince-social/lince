//! 05, the second checkbox: mates, harness endpoints and removal steps saved under `assembly/`.
//!
//! The expected answers are not asked of the code under test: what the archive carries is read
//! with the `zip` crate and `serde_json`, and where a mate places an occurrence is worked by hand.
//! The assembly: a base plate whose top face is 8 mm above its origin and a cap whose bottom face
//! is its origin. A prismatic mate pairs the base's top frame (at z = 0.008 m) with the cap's
//! bottom frame (at its origin), both square, so the cap stands at z = 0.008 m; the joint slides
//! 0 to 30 mm along z. A measured envelope on the cap leaves the fit claim open.

use std::collections::BTreeMap;
use std::io::Read;

use lince_ailuros_package::Limits as PackageLimits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::removals::{self, Removal, Removals, Step};
use lince_ailuros_project::scene;
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_scene::doc::mount::{
    Attachment, Bounded, Envelope, Frame, Harness, HarnessEnd, Limits, Mate, MateKind, Tolerance,
};
use lince_scene::doc::solve::solve;
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, Placement, Pose, Slot,
};
use lince_scene::ids::{ObjectId, PortId, RevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

fn dec(mantissa: i128, scale: u8) -> Decimal {
    Decimal { mantissa, scale }
}

fn part(name: &str, slots: BTreeMap<SlotId, Slot>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

fn at_mm(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([x, y, z].map(|mm| Coordinate::binary(mm / 1e3)))
}

/// The assembly's ops, its placement, the cap's slot and the mate and harness it holds.
struct Built {
    ops: Vec<DocOp>,
    placement: SlotId,
    base: SlotId,
    cap: SlotId,
    mate: Mate,
    harness: Harness,
}

fn built() -> Built {
    let (base_def, cap_def, assembly) = (
        RevisionId::generate(),
        RevisionId::generate(),
        RevisionId::generate(),
    );
    let (base, cap, placement) = (SlotId::generate(), SlotId::generate(), SlotId::generate());
    let slots = BTreeMap::from([
        (
            base,
            Slot {
                definition: base_def,
                pose: Pose::IDENTITY,
                parent: None,
            },
        ),
        (
            cap,
            Slot {
                definition: cap_def,
                pose: at_mm(100.0, 50.0, 0.0),
                parent: None,
            },
        ),
    ]);
    let mate = Mate {
        a: Attachment {
            path: vec![base],
            frame: Frame {
                name: Text::from("body top"),
                pose: at_mm(0.0, 0.0, 8.0),
            },
            envelope: None,
        },
        b: Attachment {
            path: vec![cap],
            frame: Frame {
                name: Text::from("body bottom"),
                pose: Pose::IDENTITY,
            },
            envelope: Some(Envelope::Measured {
                min: [dec(-10, 3), dec(-5, 3), dec(0, 3)],
                max: [dec(10, 3), dec(5, 3), dec(5, 3)],
                source: Text::from("calliper, bench 2"),
            }),
        },
        kind: MateKind::Prismatic,
        tolerance: Tolerance {
            linear: dec(1, 4),
            angular: dec(5, 1),
        },
        limits: Limits {
            lower: dec(0, 3),
            upper: dec(30, 3),
        },
        ratings: vec![Bounded {
            value: dec(25, 1),
            unit: Text::from("N"),
            source: Text::from("supplier datasheet 7a"),
            revision: 2,
        }],
    };
    let harness = Harness {
        ends: vec![[
            HarnessEnd {
                path: vec![base],
                port: PortId::generate(),
                cavity: Text::from("A3"),
            },
            HarnessEnd {
                path: vec![cap],
                port: PortId::generate(),
                cavity: Text::from("1"),
            },
        ]],
        length: dec(150, 3),
        shield: true,
        rating: None,
    };
    let mut placed = Placement::new(assembly, Pose::IDENTITY);
    placed.harness = Some(harness.clone());
    let ops = vec![
        DocOp::Define {
            key: base_def,
            definition: part("mechanical/base.json", BTreeMap::new()),
        },
        DocOp::Define {
            key: cap_def,
            definition: part("mechanical/cap.json", BTreeMap::new()),
        },
        DocOp::Define {
            key: assembly,
            definition: part("assembly", slots),
        },
        DocOp::Place {
            slot: placement,
            placement: placed,
        },
        DocOp::Mate {
            slot: placement,
            from: None,
            to: Some(mate.clone()),
        },
    ];
    Built {
        ops,
        placement,
        base,
        cap,
        mate,
        harness,
    }
}

fn apply(session: &mut Session, edit: &Edit) {
    let preview = session.preview(edit).expect("it previews");
    session.apply(preview).expect("it applies");
}

fn member(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("a ZIP");
    let mut text = String::new();
    zip.by_name(name)
        .unwrap_or_else(|_| panic!("{name} travels"))
        .read_to_string(&mut text)
        .expect("UTF-8");
    text
}

/// The cap's pose solved from the mate: z = 0.008 m at the joint's 0, 0.038 m at 30 mm.
fn cap_z(doc: &Document, b: &Built, travel_m: f64) -> f64 {
    let key = (b.mate.a.path.clone(), b.mate.b.path.clone());
    let solved = solve(doc, b.placement, &vec![b.base], &BTreeMap::from([(key, travel_m)]))
        .expect("the mate places the cap");
    solved.poses[&vec![b.cap]].metres()[2]
}

/// A mate and a harness go through one guarded scene edit, travel in `assembly/scene.json` as
/// version 1 writes them, and a fresh session over the archive alone holds the same mate, the
/// same harness and solves the cap to the same place.
#[test]
fn mates_and_harness_endpoints_travel_in_the_scene_and_solve_after_reopen() {
    let (mut session, _) = Session::new_project("Fit", Seed::Sheet).expect("a new project");
    let b = built();
    let preview = session
        .preview(&Edit::Scene(b.ops.clone()))
        .expect("the mated assembly previews");
    assert_eq!(preview.sources, vec![scene::PATH.to_owned()]);
    session.apply(preview).expect("it applies");
    assert!((cap_z(session.scene(), &b, 0.0) - 0.008).abs() < 1e-12);
    assert!((cap_z(session.scene(), &b, 0.03) - 0.038).abs() < 1e-12);

    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Fit.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");

    // What the archive carries, read without the code under test. Frames and limits travel; no
    // mesh does: a view derives what it draws from the parts' own sources.
    let raw = member(&bytes, scene::PATH);
    assert!(!raw.contains("mesh") && !raw.contains("triangles"), "{raw}");
    let text: serde_json::Value = serde_json::from_str(&raw).expect("JSON");
    let placement = text["placements"]
        .as_array()
        .expect("placements")
        .iter()
        .find(|p| p["slot"] == b.placement.to_string())
        .expect("the assembly's placement");
    let mate = &placement["mates"][0];
    assert_eq!(mate["kind"], "prismatic");
    assert_eq!(mate["a"]["path"][0], b.base.to_string());
    assert_eq!(mate["a"]["frame"]["name"], "body top");
    assert_eq!(mate["a"]["frame"]["pose"]["offset"][2], "0.008");
    assert_eq!(mate["a"]["envelope"], serde_json::Value::Null);
    assert_eq!(mate["b"]["envelope"]["measured"]["max"][0], "0.010");
    assert_eq!(mate["b"]["envelope"]["measured"]["source"], "calliper, bench 2");
    assert_eq!(mate["tolerance"]["linear"], "0.0001");
    assert_eq!(mate["tolerance"]["angular"], "0.5");
    assert_eq!(mate["limits"]["lower"], "0.000");
    assert_eq!(mate["limits"]["upper"], "0.030");
    assert_eq!(mate["ratings"][0]["value"], "2.5");
    assert_eq!(mate["ratings"][0]["revision"], 2);
    let harness = &placement["harness"];
    assert_eq!(harness["length"], "0.150");
    assert_eq!(harness["shield"], true);
    assert_eq!(harness["ends"][0][0]["cavity"], "A3");
    assert_eq!(harness["ends"][0][1]["path"][0], b.cap.to_string());
    assert_eq!(harness["rating"], serde_json::Value::Null);

    // A fresh session over the archive alone.
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, PackageLimits::DEFAULT).expect("it reopens");
    let held = &reopened.scene().placements[&b.placement];
    assert_eq!(held.mates, vec![b.mate.clone()]);
    assert_eq!(held.harness.as_ref(), Some(&b.harness));
    assert!(held.mates[0].fit_open(), "the measured envelope keeps the fit open");
    assert!((cap_z(reopened.scene(), &b, 0.0) - 0.008).abs() < 1e-12);
    assert!((cap_z(reopened.scene(), &b, 0.03) - 0.038).abs() < 1e-12);
}

/// A scene with no mate and no harness writes neither key, so a scene written before 05 reads
/// and writes back byte for byte; and the mated one reads back to the same document.
#[test]
fn a_scene_without_mates_is_written_as_before_and_a_mated_one_round_trips() {
    let b = built();
    let mut doc = Document::new();
    for op in &b.ops[..3] {
        op.apply(&mut doc).expect("defined");
    }
    let mut bare = Placement::new(
        match &b.ops[2] {
            DocOp::Define { key, .. } => *key,
            _ => unreachable!(),
        },
        Pose::IDENTITY,
    );
    bare.harness = None;
    DocOp::Place {
        slot: b.placement,
        placement: bare,
    }
    .apply(&mut doc)
    .expect("placed");
    let written = scene::write(&doc).expect("written");
    let text = String::from_utf8(written.clone()).expect("UTF-8");
    assert!(!text.contains("\"mates\"") && !text.contains("\"harness\""), "{text}");
    assert_eq!(scene::write(&scene::read(&written).expect("read")).expect("rewritten"), written);

    let mut mated = Document::new();
    for op in &b.ops {
        op.apply(&mut mated).expect("applied");
    }
    let bytes = scene::write(&mated).expect("written");
    let back = scene::read(&bytes).expect("read");
    assert_eq!(back.placements[&b.placement], mated.placements[&b.placement]);
    assert_eq!(scene::write(&back).expect("rewritten"), bytes);
}

/// A reader refuses what version 1 does not define, by name: an unknown key in a mate, an unknown
/// kind, an unknown envelope, a harness end with an unknown key.
#[test]
fn a_mate_the_reader_does_not_know_is_refused_by_name() {
    let b = built();
    let mut doc = Document::new();
    for op in &b.ops {
        op.apply(&mut doc).expect("applied");
    }
    let bytes = scene::write(&doc).expect("written");
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    let index = value["placements"]
        .as_array()
        .expect("placements")
        .iter()
        .position(|p| p["slot"] == b.placement.to_string())
        .expect("the placement");
    let refused = |edit: &dyn Fn(&mut serde_json::Value), expected: &str| {
        let mut changed = value.clone();
        edit(&mut changed["placements"][index]);
        match scene::read(&serde_json::to_vec(&changed).expect("bytes")) {
            Err(Error::Unsupported { what, reason }) => {
                assert_eq!(what, scene::PATH);
                assert!(reason.contains(expected), "{reason}");
            }
            other => panic!("expected {expected} refused, got {other:?}"),
        }
    };
    refused(
        &|p| p["mates"][0]["colour"] = "red".into(),
        &format!("placements[{index}].mates[0] holds \"colour\""),
    );
    refused(&|p| p["mates"][0]["kind"] = "glued".into(), "is \"glued\", not one of");
    refused(
        &|p| p["mates"][0]["b"]["envelope"] = serde_json::json!({ "guessed": {} }),
        "not a measured or a modelled envelope",
    );
    refused(
        &|p| p["harness"]["ends"][0][0]["colour"] = "red".into(),
        "ends[0][0] holds \"colour\"",
    );
    refused(
        &|p| p["mates"][0]["ratings"][0]["revision"] = 0.into(),
        "is not a revision",
    );
}

fn steps() -> Vec<Step> {
    vec![
        Step {
            along: [dec(0, 0), dec(0, 0), dec(1, 0)],
            distance_mm: dec(10, 0),
        },
        Step {
            along: [dec(1, 0), dec(0, 0), dec(0, 0)],
            distance_mm: dec(605, 1),
        },
    ]
}

/// Removal steps are kept by name, in order, exactly as typed; a reader refuses an unknown key,
/// a newer schema, a zero direction and a step past its reach.
#[test]
fn removal_steps_read_back_exactly_and_what_they_cannot_be_is_refused() {
    let b = built();
    let mut all = Removals::default();
    all.put(Removal {
        name: "cap out".to_owned(),
        placement: b.placement,
        moving: vec![b.cap],
        steps: steps(),
        release: None,
    })
    .expect("kept");
    let bytes = all.write().expect("written");
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    assert_eq!(value["schema"], "ailuros.removals/1");
    assert_eq!(value["removals"][0]["name"], "cap out");
    assert_eq!(value["removals"][0]["moving"][0], b.cap.to_string());
    assert_eq!(value["removals"][0]["steps"][1]["distance_mm"], "60.5");
    assert_eq!(value["removals"][0]["steps"][0]["along"][2], "1");
    assert_eq!(removals::read(&bytes).expect("read"), all);

    let refused = |edit: &dyn Fn(&mut serde_json::Value), expected: &str| {
        let mut changed = value.clone();
        edit(&mut changed);
        match removals::read(&serde_json::to_vec(&changed).expect("bytes")) {
            Err(Error::Unsupported { what, reason }) => {
                assert_eq!(what, removals::PATH);
                assert!(reason.contains(expected), "{reason}");
            }
            other => panic!("expected {expected} refused, got {other:?}"),
        }
    };
    refused(
        &|v| v["removals"][0]["steps"][0]["speed"] = "1".into(),
        "removals[0].steps[0] holds \"speed\"",
    );
    refused(&|v| v["schema"] = "ailuros.removals/3".into(), "ailuros.removals/3");
    // Version 1 holds no release: a `release` in it is refused, not half read.
    refused(
        &|v| v["removals"][0]["release"] = serde_json::json!({}),
        "removals[0] holds \"release\"",
    );
    refused(
        &|v| v["removals"][0]["steps"][0]["along"] = serde_json::json!(["0", "0", "0"]),
        "is the zero direction",
    );
    refused(
        &|v| v["removals"][0]["steps"][0]["distance_mm"] = "100001".into(),
        "at most 100000 mm",
    );
    let mut empty = all.clone();
    empty.removals[0].steps.clear();
    assert!(empty.write().is_err(), "a removal takes at least one step");
}

/// The connection a removal undoes (05, "Describe the fasteners, latch travel, keys, contact
/// surfaces and tools at each connection. Record insertion direction, allowable play and the
/// ordered steps to release a part."): kept exactly as version 2, read back whole, and an order
/// that lets the part leave while a fastener or latch still holds it is refused by name.
#[test]
fn a_release_keeps_its_connection_and_refuses_an_order_that_leaves_a_fastener_holding() {
    use lince_ailuros_project::removals::{Act, Fastener, Latch, Release, Tool};
    let b = built();
    let p = |x: i128, y: i128, z: i128| [dec(x, 0), dec(y, 0), dec(z, 0)];
    let release = Release {
        insertion: p(0, 0, -1),
        play_mm: dec(2, 1),
        fasteners: vec![Fastener {
            name: "screw-1".into(),
            kind: "M3 × 8 socket cap screw".into(),
            tool: "t10".into(),
        }],
        latches: vec![Latch {
            name: "tab".into(),
            travel_mm: dec(2, 0),
        }],
        keys: vec!["offset tab, one way in".into()],
        contacts: vec!["pod foot on base top".into()],
        tools: vec![Tool {
            name: "t10".into(),
            size_mm: p(6, 6, 80),
        }],
        steps: vec![
            Act::Tool {
                fastener: "screw-1".into(),
                at: p(5, 0, 13),
                along: p(0, 0, -1),
                distance_mm: dec(50, 0),
            },
            Act::Fingers {
                latch: Some("tab".into()),
                at: [dec(-10, 0), dec(0, 0), dec(105, 1)],
                along: p(1, 0, 0),
                distance_mm: dec(30, 0),
                size_mm: p(20, 15, 4),
            },
            Act::Part,
        ],
    };
    assert_eq!(release.check(), Ok(()));
    let mut all = Removals::default();
    all.put(Removal {
        name: "pod out".to_owned(),
        placement: b.placement,
        moving: vec![b.cap],
        steps: steps(),
        release: Some(release.clone()),
    })
    .expect("kept");
    let bytes = all.write().expect("written");
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    assert_eq!(value["schema"], "ailuros.removals/2");
    assert_eq!(value["removals"][0]["release"]["steps"][0]["act"], "tool");
    assert_eq!(value["removals"][0]["release"]["steps"][1]["at"][2], "10.5");
    assert_eq!(value["removals"][0]["release"]["play_mm"], "0.2");
    let read = removals::read(&bytes).expect("read");
    assert_eq!(read, all);
    assert_eq!(read.write().expect("again"), bytes, "a no-op round trip is byte-identical");
    assert_eq!(
        release.text(),
        "inserted along (0, 0, -1), play 0.2 mm · fasteners screw-1 M3 × 8 socket cap screw by t10 \
         · latches tab 2 mm · keys offset tab, one way in · contacts pod foot on base top · tools \
         t10 6 × 6 × 80 mm · release: 1. undo screw-1 with t10 at (5, 0, 13) along (0, 0, -1) over \
         50 mm; 2. fingers 20 × 15 × 4 mm reach (-10, 0, 10.5) along (1, 0, 0) over 30 mm and \
         press tab 2 mm; 3. take the part out"
    );

    // The part leaving before the screw is undone, the latch never pressed, the part not last,
    // and a fastener whose tool is not described: each refused by name.
    let order = |steps: Vec<Act>| Release {
        steps,
        ..release.clone()
    };
    let early = order(vec![Act::Part, release.steps[0].clone()]).check().expect_err("early");
    assert!(early.contains("must be the last"), "{early}");
    let held = order(vec![release.steps[1].clone(), Act::Part]).check().expect_err("held");
    assert!(held.contains("screw-1 (M3 × 8 socket cap screw) still holds it"), "{held}");
    let latched = order(vec![release.steps[0].clone(), Act::Part]).check().expect_err("latched");
    assert!(latched.contains("latch tab still holds it"), "{latched}");
    let twice = order(vec![
        release.steps[0].clone(),
        release.steps[0].clone(),
        release.steps[1].clone(),
        Act::Part,
    ])
    .check()
    .expect_err("twice");
    assert!(twice.contains("a second time"), "{twice}");
    let no_tool = Release {
        tools: Vec::new(),
        ..release.clone()
    };
    assert!(no_tool.check().expect_err("no tool").contains("not among the tools"));
    let mut broken = value.clone();
    broken["removals"][0]["release"]["steps"] = serde_json::json!([{"act": "part"}, {"act": "part"}]);
    assert!(removals::read(&serde_json::to_vec(&broken).expect("bytes")).is_err());
}

/// Removal steps are saved under `assembly/` through one guarded edit and come back after a
/// reopen; the scene beside them is untouched by it.
#[test]
fn removal_steps_are_saved_under_assembly_and_reopen() {
    let (mut session, _) = Session::new_project("Fit", Seed::Sheet).expect("a new project");
    let b = built();
    apply(&mut session, &Edit::Scene(b.ops.clone()));
    let scene_before = session.bytes_of(scene::PATH).expect("the scene").to_vec();
    let mut all = Removals::default();
    all.put(Removal {
        name: "cap out".to_owned(),
        placement: b.placement,
        moving: vec![b.cap],
        steps: steps(),
        release: None,
    })
    .expect("kept");
    let preview = session
        .preview(&Edit::Source {
            path: removals::PATH.to_owned(),
            bytes: all.write().expect("written"),
        })
        .expect("the removal steps preview");
    assert_eq!(preview.sources, vec![removals::PATH.to_owned()]);
    session.apply(preview).expect("they apply");
    assert_eq!(session.bytes_of(scene::PATH), Some(scene_before.as_slice()));

    // Bytes that do not read as removal steps are refused before anything is staged.
    let broken = session.preview(&Edit::Source {
        path: removals::PATH.to_owned(),
        bytes: b"{\"schema\": \"ailuros.removals/1\", \"removals\": [], \"extra\": 1}".to_vec(),
    });
    assert!(broken.is_err(), "{broken:?}");

    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Fit.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let carried: serde_json::Value =
        serde_json::from_str(&member(&bytes, removals::PATH)).expect("JSON");
    assert_eq!(carried["removals"][0]["steps"][1]["distance_mm"], "60.5");

    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, PackageLimits::DEFAULT).expect("it reopens");
    let back = Removals::read_or_empty(reopened.bytes_of(removals::PATH)).expect("read");
    assert_eq!(back, all);
    assert_eq!(back.get("cap out").expect("kept").moving, vec![b.cap]);
}
