//! 01-project: a design revision, a placement in a configuration and a serialized physical unit
//! stay apart. Two identical drive pods share one design and keep separate wear and calibration
//! histories; moving a unit keeps its history and ends its previous interval; its pose
//! calibration belongs to that installation; a unit installed in two places at once is refused;
//! cloning the design creates no physical stock; and all of it survives a save and a reopen.
//!
//! The expected intervals, readings and calibrations are written out by hand from the instants
//! and values the test types. What the archive carries is read from its `assembly/scene.json`
//! with the `zip` crate and `serde_json`, not through the session under test.

use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::objects::{Discipline, Link, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_ailuros_project::units;
use lince_scene::doc::mount::Installation;
use lince_scene::doc::{Coordinate, Decimal, Definition, DefinitionKind, DocOp, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId as SceneRevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

fn dec(mantissa: i128, scale: u8) -> Decimal {
    Decimal { mantissa, scale }
}

/// A pose `x`, `y`, `z` metres from the placement's origin, typed exactly.
fn at(x: Decimal, y: Decimal, z: Decimal) -> Pose {
    Pose::at([Coordinate::typed(x), Coordinate::typed(y), Coordinate::typed(z)])
}

fn apply(session: &mut Session, ops: Vec<DocOp>) {
    let preview = session
        .preview(&Edit::Scene(ops))
        .unwrap_or_else(|why| panic!("the scene edit previews: {why}"));
    assert_eq!(preview.sources, vec!["assembly/scene.json".to_owned()]);
    session.apply(preview).expect("the scene edit applies");
}

fn refusal(result: Result<Vec<DocOp>, Error>) -> String {
    match result {
        Err(Error::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn refused(session: &Session, ops: Vec<DocOp>) -> String {
    match session.preview(&Edit::Scene(ops)) {
        Err(Error::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The interval `(placement, from, to, calibration)` a unit's history holds, oldest first.
fn history(session: &Session, serial: &str) -> Vec<(SlotId, u64, Option<u64>, Option<Pose>)> {
    session
        .scene()
        .history_of(serial)
        .into_iter()
        .map(|(slot, i)| (slot, i.from, i.to, i.calibration))
        .collect()
}

/// The wear readings `(placement, at, quantity, value)` of a unit, by instant.
fn wear(session: &Session, serial: &str) -> Vec<(SlotId, u64, String, Decimal)> {
    session
        .scene()
        .wear_of(serial)
        .into_iter()
        .map(|(slot, w)| (slot, w.at, w.quantity.to_string(), w.value))
        .collect()
}

#[test]
fn two_identical_pods_share_a_design_and_keep_separate_unit_histories() {
    let (mut session, opened) = Session::new_project("Rover", Seed::Sheet).expect("a project");
    let design = SceneRevisionId::generate();
    let (left, right, spare) = (SlotId::generate(), SlotId::generate(), SlotId::generate());
    let pod = Definition {
        part: ObjectId::generate(),
        name: Text::from("Drive pod"),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    };
    let mut ops = vec![DocOp::Define {
        key: design,
        definition: pod,
    }];
    for slot in [left, right, spare] {
        ops.push(DocOp::Place {
            slot,
            placement: Placement::new(design, Pose::IDENTITY),
        });
    }
    apply(&mut session, ops);

    // One design, three placements of it in this configuration, and no physical stock yet.
    let scene = session.scene();
    assert_eq!(scene.definitions.len(), 1);
    assert!(
        [left, right, spare]
            .iter()
            .all(|slot| scene.placements[slot].definition == design
                && scene.placements[slot].installation.is_none())
    );

    // Two serialized pods fitted at instant 100, each calibrated and worn on its own.
    let fit = units::fit(session.scene(), left, "PD-0001", 100).expect("fit the left");
    apply(&mut session, fit);
    let fit = units::fit(session.scene(), right, "PD-0002", 100).expect("fit the right");
    apply(&mut session, fit);
    let left_pose = at(dec(15, 4), dec(0, 0), dec(-3, 4));
    let right_pose = at(dec(-2, 4), dec(1, 4), dec(0, 0));
    let calibrate = units::calibrate(session.scene(), left, left_pose).expect("calibrate left");
    apply(&mut session, calibrate);
    let calibrate = units::calibrate(session.scene(), right, right_pose).expect("calibrate right");
    apply(&mut session, calibrate);
    for (slot, hours, instant) in [
        (left, dec(125, 1), 150),
        (right, dec(3, 0), 150),
        (left, dec(310, 1), 190),
    ] {
        let read = units::record_wear(session.scene(), slot, "running hours", hours, "h", instant)
            .expect("a reading");
        apply(&mut session, read);
    }
    assert_eq!(
        history(&session, "PD-0001"),
        vec![(left, 100, None, Some(left_pose))]
    );
    assert_eq!(
        history(&session, "PD-0002"),
        vec![(right, 100, None, Some(right_pose))]
    );
    assert_eq!(
        wear(&session, "PD-0001"),
        vec![
            (left, 150, "running hours".to_owned(), dec(125, 1)),
            (left, 190, "running hours".to_owned(), dec(310, 1)),
        ]
    );
    assert_eq!(
        wear(&session, "PD-0002"),
        vec![(right, 150, "running hours".to_owned(), dec(3, 0))]
    );

    // A reading out of order, before its unit arrived, or where no unit stands is refused.
    let late = units::record_wear(session.scene(), left, "running hours", dec(1, 0), "h", 170);
    assert!(refusal(late).contains("the last one here was taken at 190"));
    let none = units::record_wear(session.scene(), spare, "running hours", dec(1, 0), "h", 195);
    assert!(refusal(none).starts_with("no physical unit is installed"));
    let early = units::record_wear(session.scene(), right, "running hours", dec(1, 0), "h", 99);
    assert!(refusal(early).contains("was taken before it arrived"));

    // The document itself refuses PD-0001 active in a second place, whoever sends the op.
    let twice = vec![DocOp::Install {
        slot: spare,
        from: None,
        to: Some(Installation {
            unit: Text::from("PD-0001"),
            from: 195,
            to: None,
            calibration: None,
        }),
    }];
    let why = refused(&session, twice);
    assert!(
        why.ends_with("a physical unit is installed in one place at a time"),
        "{why}"
    );

    // Moving PD-0001 to the spare placement at 200 ends its interval on the left, keeps it with
    // its calibration and wear, and starts it uncalibrated where it arrives.
    let generation = session.generation();
    let moved = units::fit(session.scene(), spare, "PD-0001", 200).expect("the move");
    apply(&mut session, moved);
    assert_eq!(session.generation(), generation.next(), "one guarded edit");
    assert_eq!(
        history(&session, "PD-0001"),
        vec![
            (left, 100, Some(200), Some(left_pose)),
            (spare, 200, None, None),
        ]
    );
    assert_eq!(session.scene().installed_at("PD-0001"), Some(spare));
    assert_eq!(session.scene().placements[&left].installation, None);
    assert_eq!(wear(&session, "PD-0001").len(), 2, "its wear stays its own");

    // Fitting PD-0003 on the left at 250 keeps PD-0001's interval there; fitting it on the right
    // at 300 ends PD-0002's interval and keeps that too.
    let fit = units::fit(session.scene(), left, "PD-0003", 250).expect("a third pod");
    apply(&mut session, fit);
    let swap = units::fit(session.scene(), right, "PD-0003", 300).expect("moved again");
    apply(&mut session, swap);
    assert_eq!(
        history(&session, "PD-0002"),
        vec![(right, 100, Some(300), Some(right_pose))]
    );
    assert_eq!(
        history(&session, "PD-0003"),
        vec![(left, 250, Some(300), None), (right, 300, None, None)]
    );
    assert_eq!(
        history(&session, "PD-0001")[0],
        (left, 100, Some(200), Some(left_pose)),
        "the left placement still keeps the first pod's interval"
    );

    // Cloning the design creates no physical stock: a fourth placement of the same design, and
    // a fork of the whole project, carry no unit and no history.
    let clone = SlotId::generate();
    apply(
        &mut session,
        vec![DocOp::Place {
            slot: clone,
            placement: Placement::new(design, Pose::IDENTITY),
        }],
    );
    assert!(session.scene().placements[&clone].installation.is_none());
    assert!(session.scene().placements[&clone].service.is_empty());
    let fork = session.fork("Rover copy").expect("a fork");
    assert_eq!(fork.scene().placements.len(), 4, "the design travels");
    assert!(
        fork.scene()
            .placements
            .values()
            .all(|p| p.installation.is_none() && p.service.is_empty()),
        "no unit travels"
    );

    // Save, then read the archive without the session: PD-0001's earlier interval on the left.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Rover.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).expect("a ZIP");
    let mut text = String::new();
    zip.by_name("assembly/scene.json")
        .expect("the scene travels")
        .read_to_string(&mut text)
        .expect("UTF-8");
    let json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let placements = json["placements"].as_array().expect("placements");
    let left_json = placements
        .iter()
        .find(|p| p["slot"] == left.to_string())
        .expect("the left placement");
    assert_eq!(left_json["earlier"][0]["unit"], "PD-0001");
    assert_eq!(left_json["earlier"][0]["from"], 100);
    assert_eq!(left_json["earlier"][0]["to"], 200);
    assert_eq!(
        left_json["earlier"][0]["calibration"]["typed"],
        serde_json::json!(["0.0015", "0", "-0.0003"])
    );
    assert_eq!(left_json["wear"][1]["value"], "31.0");
    assert_eq!(left_json["installation"], serde_json::Value::Null);

    // Reopened on its own, the design and every unit's history are exactly as saved.
    let saved = session.scene().clone();
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(reopened.scene(), &saved);
    let unit = ObjectRef::new(
        opened.project.clone(),
        Vec::new(),
        Discipline::Assembly,
        ObjectKey::Unit {
            serial: "PD-0001".to_owned(),
        },
    )
    .expect("a unit reference");
    let resolved = reopened.resolve(&unit).expect("PD-0001 resolves");
    assert!(matches!(
        &resolved.links[..],
        [Link::To { relation: "installed at", object }] if object.key == ObjectKey::Placement(spare)
    ));
    assert_eq!(
        units::describe(reopened.scene(), "PD-0002"),
        vec![
            format!(
                "PD-0002 at {right} from 100 to 300 · calibrated at (-0.0002 m, 0.0001 m, 0 m)"
            ),
            format!("PD-0002 wear at 150: running hours 3 h at {right}"),
        ]
    );
}

/// 09 reads what each physical unit measured: two units of one design keep their own ratings,
/// each with its serial, instant, quantity, exact value, symbol and source; a rating may be
/// negative; one is refused when nothing stands there, before the unit arrived, out of order or
/// without a source; undo takes it back; and every rating survives a save and a reopen.
#[test]
fn a_physical_unit_keeps_its_measured_ratings_through_save_and_reopen() {
    let (mut session, _) = Session::new_project("Lamp", Seed::Sheet).expect("a project");
    let design = SceneRevisionId::generate();
    let (first, second, empty) = (SlotId::generate(), SlotId::generate(), SlotId::generate());
    let mut ops = vec![DocOp::Define {
        key: design,
        definition: Definition {
            part: ObjectId::generate(),
            name: Text::from("Sense resistor"),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: Default::default(),
        },
    }];
    for slot in [first, second, empty] {
        ops.push(DocOp::Place {
            slot,
            placement: Placement::new(design, Pose::IDENTITY),
        });
    }
    apply(&mut session, ops);
    let fit = units::fit(session.scene(), first, "R-0001", 10).expect("fit the first");
    apply(&mut session, fit);
    let fit = units::fit(session.scene(), second, "R-0002", 10).expect("fit the second");
    apply(&mut session, fit);

    // Each unit measured on its own: 10.02 Ω and 9.97 Ω, then the first one's tempco.
    let meter = "bench meter BM-2";
    for (slot, quantity, value, symbol, instant) in [
        (first, "resistance", dec(1002, 2), "Ω", 20),
        (second, "resistance", dec(997, 2), "Ω", 20),
        (first, "temperature coefficient", dec(-385, 5), "1/K", 30),
    ] {
        let rate =
            units::record_rating(session.scene(), slot, quantity, value, symbol, meter, instant)
                .expect("a rating");
        apply(&mut session, rate);
    }
    let expected_first = vec![
        units::Rating {
            serial: "R-0001".to_owned(),
            slot: first,
            at: 20,
            quantity: "resistance".to_owned(),
            value: dec(1002, 2),
            symbol: "Ω".to_owned(),
            source: meter.to_owned(),
        },
        units::Rating {
            serial: "R-0001".to_owned(),
            slot: first,
            at: 30,
            quantity: "temperature coefficient".to_owned(),
            value: dec(-385, 5),
            symbol: "1/K".to_owned(),
            source: meter.to_owned(),
        },
    ];
    assert_eq!(units::ratings_of(session.scene(), "R-0001"), expected_first);
    let second_ratings = units::ratings_of(session.scene(), "R-0002");
    assert_eq!(second_ratings.len(), 1, "the second unit keeps only its own");
    assert_eq!((second_ratings[0].value, second_ratings[0].at), (dec(997, 2), 20));
    assert!(units::ratings_of(session.scene(), "R-0003").is_empty());

    // Refused by name, before anything reaches the draft.
    let rate = |slot: SlotId, source: &str, instant: u64| {
        units::record_rating(session.scene(), slot, "resistance", dec(1, 0), "Ω", source, instant)
    };
    assert!(refusal(rate(empty, meter, 40)).contains("no physical unit is installed"));
    assert!(refusal(rate(first, meter, 5)).contains("before it arrived"));
    assert!(refusal(rate(first, meter, 25)).contains("kept in order"));
    assert!(refusal(rate(first, "  ", 40)).contains("what it was measured with"));

    // The document itself refuses a rating whose unit did not stand there at that instant.
    let mut forged = session.scene().placements[&second].service.clone();
    forged.ratings.push(lince_scene::doc::mount::RatingReading {
        unit: Text::from("R-0001"),
        at: 40,
        quantity: Text::from("resistance"),
        value: dec(1, 0),
        symbol: Text::from("Ω"),
        source: Text::from(meter),
    });
    let from = session.scene().placements[&second].service.clone();
    let why = refused(
        &session,
        vec![DocOp::Service {
            slot: second,
            from,
            to: forged,
        }],
    );
    assert!(why.contains("while its unit was installed"), "{why}");

    // Undo takes the last rating back; redo keeps it again.
    session.undo().expect("undo");
    assert_eq!(units::ratings_of(session.scene(), "R-0001"), expected_first[..1]);
    session.redo().expect("redo");
    assert_eq!(units::ratings_of(session.scene(), "R-0001"), expected_first);

    // Saved: the archive's scene carries the ratings, read without the session.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Lamp.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).expect("a ZIP");
    let mut text = String::new();
    zip.by_name("assembly/scene.json")
        .expect("the scene travels")
        .read_to_string(&mut text)
        .expect("UTF-8");
    let json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let first_json = json["placements"]
        .as_array()
        .expect("placements")
        .iter()
        .find(|p| p["slot"] == first.to_string())
        .expect("the first placement");
    assert_eq!(
        first_json["ratings"][1],
        serde_json::json!({
            "unit": "R-0001",
            "at": 30,
            "quantity": "temperature coefficient",
            "value": "-0.00385",
            "symbol": "1/K",
            "source": meter,
        })
    );

    // Reopened on its own, every rating reads back exactly, and the history names them.
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(units::ratings_of(reopened.scene(), "R-0001"), expected_first);
    assert_eq!(
        units::describe(reopened.scene(), "R-0002"),
        vec![
            format!("R-0002 at {second} from 10 · installed now · not calibrated"),
            format!("R-0002 rating at 20: resistance 9.97 Ω at {second} · measured with {meter}"),
        ]
    );
}
