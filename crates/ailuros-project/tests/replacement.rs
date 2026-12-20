//! 02-interfaces, "Replace one part", the first box: "Preview detaching a head, releasing its
//! occupied resources, fitting a candidate and restoring compatible bindings. Show changes to the
//! assembly, wiring, software, calibration and service steps together. Keep the previous
//! configuration available. Require explicit mapping when a contact was split or reassigned."
//!
//! A host carries a head on J1 and a lamp on J3, sharing 2.00 A on V5; a probe is plugged into
//! the head's J2. The head is keyed `head-test`, its unit HS-1 is fitted and calibrated, the
//! lamp's unit L-7 too, and five of the head's ports are bound to pins of one sheet symbol. Head B
//! is tried in its place: it carries SENSE's contact as OUT (reassigned), AUX on two contacts
//! (split: T1 and T2) and no LED (absent). The preview is read area by area; it refuses adoption until SENSE
//! and AUX are mapped; adopted, the head stays in the design plugged into nothing, the bindings
//! follow the key, LED is released, and everything is saved, reopened and restored.
//!
//! Every expected line is written out here from the contacts, pins and draws the test types:
//! 0.80 A + 0.60 A = 1.40 A before and 0.90 A + 0.60 A = 1.50 A after, of 2.00 A; the contact
//! order the host states (GND 1, V5 2, SENSE and EN 3) makes 2, then 1, then 3 and 4. The archive
//! is read with `zip` and `serde_json`, not with the code under test.

use std::collections::BTreeMap;
use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::bindings::{self, Association, Bindings};
use lince_ailuros_project::connectors::{
    self, Budget, Change, Connector, Connectors, Evidence, Exact, Frame, Gender, Mapped, Mating,
    Mechanics, Terms,
};
use lince_ailuros_project::objects::Discipline;
use lince_ailuros_project::replacement::{self, Fate, Landing};
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_ailuros_project::units;
use lince_scene::doc::{Decimal, Definition, DefinitionKind, DocOp, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

const SHEET: &str = "/9a510d2b-744a-40a6-aaeb-000000000001";
const SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000002";
const KEY: &str = "head-test";

fn evidence() -> Evidence {
    Evidence {
        source: "supplier datasheet 7a".to_owned(),
        revision: 1,
    }
}

fn connector(design: RevisionId, name: &str, gender: Gender, contacts: &str) -> Connector {
    let zero = Exact(Decimal {
        mantissa: 0,
        scale: 0,
    });
    Connector {
        design,
        name: name.to_owned(),
        gender,
        keyed: true,
        frame: Frame {
            origin: [zero; 3],
            turn: [zero; 3],
        },
        contacts: connectors::parse_contacts(contacts, &evidence()).expect("the contacts read"),
        mechanics: Mechanics::default(),
        terms: Terms::default(),
    }
}

fn apply(session: &mut Session, edit: Edit) {
    let preview = session
        .preview(&edit)
        .unwrap_or_else(|why| panic!("the edit previews: {why}"));
    session.apply(preview).expect("the edit applies");
}

fn set(session: &Session) -> Connectors {
    Connectors::read_or_empty(session.bytes_of(connectors::PATH)).expect("the connectors read")
}

fn records(session: &Session) -> Bindings {
    bindings::of_project(session.sources()).expect("the bindings read")
}

/// The pin `port` is bound to under the key, if any.
fn pin(session: &Session, port: &str) -> Option<String> {
    records(session).get(KEY, port).and_then(|b| b.pin.clone())
}

fn mating(occurrence: SlotId, connector: &str, host: SlotId, host_connector: &str) -> Mating {
    Mating {
        occurrence,
        connector: connector.to_owned(),
        host,
        host_connector: host_connector.to_owned(),
    }
}

fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn replace_one_part_previews_every_area_and_keeps_the_previous_configuration() {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    session.install_writer(Discipline::Assembly, bindings::writer);

    // Five designs, each placed once.
    let names = ["Host", "Head", "Probe", "Lamp", "Head B"];
    let designs: Vec<RevisionId> = names.iter().map(|_| RevisionId::generate()).collect();
    let slots: Vec<SlotId> = names.iter().map(|_| SlotId::generate()).collect();
    let mut ops = Vec::new();
    for ((name, design), slot) in names.iter().zip(&designs).zip(&slots) {
        ops.push(DocOp::Define {
            key: *design,
            definition: Definition {
                part: ObjectId::generate(),
                name: Text::from(*name),
                kind: DefinitionKind::Part,
                source: None,
                requires: Vec::new(),
                local_only: false,
                slots: Default::default(),
            },
        });
        ops.push(DocOp::Place {
            slot: *slot,
            placement: Placement::new(*design, Pose::IDENTITY),
        });
    }
    apply(&mut session, Edit::Scene(ops));
    let [host, head, probe, lamp, fitted] = <[SlotId; 5]>::try_from(slots.clone()).expect("five");
    let by_slot: BTreeMap<SlotId, &str> = slots.iter().copied().zip(names).collect();
    let name = move |slot: SlotId| by_slot.get(&slot).copied().unwrap_or("?").to_owned();

    // The connectors, the matings and the host's shared budget, in one edit.
    let mut edits = vec![
        (0, "J1", Gender::Socket, "1 V5 supply order=2 current=2.00 A range=0..2.00; 2 GND return order=1; 3 SENSE signal-in order=3; 4 EN signal-out order=3"),
        (0, "J3", Gender::Socket, "1 V5 supply current=2.00 A range=0..2.00; 2 GND return"),
        (1, "P1", Gender::Plug, "1 V5 supply current=0.80 A range=0..0.80; 2 GND return; 3 SENSE signal-out; 4 EN gpio"),
        (1, "J2", Gender::Socket, "1 V5 supply current=0.50 A range=0..0.50; 2 GND return"),
        (1, "T1", Gender::Plug, "1 AUX terminal"),
        (2, "P2", Gender::Plug, "1 V5 supply current=0.10 A range=0..0.10; 2 GND return"),
        (3, "P1", Gender::Plug, "1 V5 supply current=0.60 A range=0..0.60; 2 GND return"),
        (4, "P1", Gender::Plug, "1 V5 supply current=0.90 A range=0..0.90; 2 GND return; 3 OUT signal-out; 4 EN gpio"),
        (4, "J2", Gender::Socket, "1 V5 supply current=0.50 A range=0..0.50; 2 GND return"),
        (4, "T1", Gender::Plug, "1 AUX terminal"),
        (4, "T2", Gender::Plug, "1 AUX terminal"),
    ]
    .into_iter()
    .map(|(i, name, gender, contacts)| {
        Edit::Connector(Change::Define(connector(designs[i], name, gender, contacts)))
    })
    .collect::<Vec<_>>();
    for m in [
        mating(head, "P1", host, "J1"),
        mating(probe, "P2", head, "J2"),
        mating(lamp, "P1", host, "J3"),
    ] {
        edits.push(Edit::Connector(Change::Mate(m)));
    }
    edits.push(Edit::Connector(Change::Budget(Budget {
        design: designs[0],
        port: "V5".to_owned(),
        limit: connectors::parse_limits("current=2.00 A range=0..2.00", &evidence())
            .expect("the budget reads")
            .remove(0),
    })));
    apply(&mut session, Edit::Batch(edits));

    // The head's key, its unit and the lamp's, each calibrated; five ports bound to sheet pins.
    apply(
        &mut session,
        Edit::Scene(vec![DocOp::Key {
            slot: head,
            from: None,
            to: Some(Text::from(KEY)),
        }]),
    );
    for (slot, serial) in [(head, "HS-1"), (lamp, "L-7")] {
        apply(&mut session, Edit::Service {
            slot, at: 1, action: lince_ailuros_project::service::Action::Fit(serial.into()),
        });
        let calibrated =
            units::calibrate(session.scene(), slot, Pose::IDENTITY).expect("it calibrates");
        apply(&mut session, Edit::Scene(calibrated));
    }
    let mut bound = Vec::new();
    for (port, pin) in [("V5", "1"), ("SENSE", "3"), ("EN", "4"), ("AUX", "5"), ("LED", "6")] {
        bound.push(Edit::Binding(bindings::Change::Define {
            occurrence: KEY.to_owned(),
            port: port.to_owned(),
        }));
        bound.push(Edit::Binding(bindings::Change::Bind {
            occurrence: KEY.to_owned(),
            port: port.to_owned(),
            to: Association::Sheet {
                sheet_path: SHEET.to_owned(),
                symbol_uuid: SYMBOL.to_owned(),
                pin: pin.to_owned(),
            },
        }));
    }
    apply(&mut session, Edit::Batch(bound));
    let before = session.sources().clone();

    // The preview with nothing mapped: every area, and adoption refused until SENSE and AUX are
    // mapped. Nothing changes.
    let at = |pin: &str| format!("sheet pin {pin} of symbol {SYMBOL} on {SHEET}");
    let preview = replacement::preview(&session, head, fitted, None, &[], &name).expect("a preview");
    assert_eq!(session.sources(), &before, "a preview changes nothing");
    let fates: Vec<(&str, Fate, Landing)> = preview
        .ports
        .iter()
        .map(|p| (p.port.as_str(), p.fate, p.landing()))
        .collect();
    assert_eq!(
        fates,
        vec![
            ("AUX", Fate::Split, Landing::Unmapped),
            ("EN", Fate::Kept, Landing::On("EN".to_owned())),
            ("GND", Fate::Kept, Landing::On("GND".to_owned())),
            ("LED", Fate::Absent, Landing::Released),
            ("SENSE", Fate::Reassigned, Landing::Unmapped),
            ("V5", Fate::Kept, Landing::On("V5".to_owned())),
        ]
    );
    assert_eq!(
        preview.wiring,
        vec![
            format!(
                "head-test.AUX: split: T1 contact 1 (AUX, terminal) → T1 contact 1 (AUX, \
                 terminal), T2 contact 1 (AUX, terminal) · its binding to {} waits for an explicit \
                 mapping",
                at("5")
            ),
            format!(
                "head-test.EN: kept: P1 contact 4 (EN, gpio) → P1 contact 4 (EN, gpio) · its \
                 binding to {} is restored",
                at("4")
            ),
            "head-test.GND: kept: J2 contact 2 (GND, return), P1 contact 2 (GND, return) → J2 \
             contact 2 (GND, return), P1 contact 2 (GND, return) · bound to nothing"
                .to_owned(),
            format!(
                "head-test.LED: absent: nowhere → nowhere · its binding to {} is released",
                at("6")
            ),
            format!(
                "head-test.SENSE: reassigned: P1 contact 3 (SENSE, signal-out) → nowhere (now \
                 carrying P1 contact 3 (OUT, signal-out)) · its binding to {} waits for an \
                 explicit mapping",
                at("3")
            ),
            format!(
                "head-test.V5: kept: J2 contact 1 (V5, supply), P1 contact 1 (V5, supply) → J2 \
                 contact 1 (V5, supply), P1 contact 1 (V5, supply) · its binding to {} is \
                 restored",
                at("1")
            ),
            "head-test.OUT: new on Head B P1 contact 3 (OUT, signal-out): bound to nothing"
                .to_owned(),
        ]
    );
    let limit = "current 2.00 A, range 0 to 2.00 A (supplier datasheet 7a, revision 1)";
    for line in [
        "detach Head P1 from Host J1".to_owned(),
        "unplug Probe P2 from Head J2".to_owned(),
        "plug Head B P1 into Host J1".to_owned(),
        "plug Probe P2 into Head B J2".to_owned(),
        "the placement key head-test moves from Head to Head B".to_owned(),
        format!(
            "shared current budget on V5: {limit} at Host: met (0.80 A + 0.60 A = 1.40 A of the \
             shared {limit}) → met (0.90 A + 0.60 A = 1.50 A of the shared {limit})"
        ),
        "Head stays in the design, plugged into nothing, with its unit, its history and its \
         calibration: the previous configuration, kept to restore"
            .to_owned(),
    ] {
        assert!(preview.assembly.contains(&line), "{line:?} in {:#?}", preview.assembly);
    }
    let trial = preview
        .assembly
        .iter()
        .find(|l| l.starts_with("the trial: "))
        .expect("the trial is summed up");
    assert!(trial.contains(" · 0 violated · "), "{trial}");
    assert_eq!(
        preview.software,
        vec!["Head B is a controller like Head: its firmware is its own, built and installed for it"]
    );
    assert_eq!(
        preview.calibration,
        vec![
            "unit HS-1 at Head is calibrated: that belongs to its installation and stays with it",
            "Head B has no unit installed and no calibration: calibrate it once fitted",
            "Host keeps its ports; no unit is installed there to calibrate",
            "Probe keeps its ports; no unit is installed there to calibrate",
            "Lamp keeps its ports and its calibration: unit L-7, calibrated",
        ]
    );
    assert_eq!(
        preview.service,
        vec![
            "1. power down Host before touching Head: it carries a supply",
            "2. unplug Probe P2 from Head J2 (contact order not stated)",
            "3. unplug Head P1 from Host J1 (contacts break 4 and 3 then 1 then 2)",
            "4. set Head aside unchanged: it is the previous configuration",
            "5. plug Head B P1 into Host J1 (contacts make 2 then 1 then 3 and 4)",
            "6. plug Probe P2 into Head B J2 (contact order not stated)",
            "7. build, install and enroll Head B's firmware",
            "8. calibrate Head B where it is fitted",
            "9. identify Head B's unit afresh, then return it to service explicitly",
        ]
    );
    let areas: Vec<&str> = preview.areas().iter().map(|(area, _)| *area).collect();
    assert_eq!(
        areas,
        ["assembly", "wiring", "software", "calibration", "service steps"]
    );
    assert_eq!(preview.blocking.len(), 2, "{:#?}", preview.blocking);
    assert!(preview.blocking[0].starts_with("head-test.AUX was split and waits for an explicit mapping"));
    assert!(preview.blocking[1].starts_with("head-test.SENSE was reassigned and waits for an explicit mapping"));
    let why = refused(preview.adopt());
    assert!(why.contains("head-test.SENSE was reassigned"), "{why}");

    // A mapping onto a port the candidate does not carry, or from one the head does not have.
    let mapping = |text: &str| replacement::parse_mapping(text).expect("the mapping reads");
    assert_eq!(
        refused(replacement::preview(&session, head, fitted, None, &mapping("SENSE=NOPE"), &name)),
        "SENSE cannot be mapped onto NOPE: no contact of the candidate carries NOPE"
    );
    assert_eq!(
        refused(replacement::preview(&session, head, fitted, None, &mapping("FAN=OUT"), &name)),
        "the replaced design has no port FAN to map"
    );
    assert_eq!(
        refused(replacement::parse_mapping("SENSE")),
        "\"SENSE\" maps nothing: type PORT=PORT onto a port of the candidate, or PORT=- to \
         release it"
    );

    // Mapped explicitly: SENSE onto OUT, AUX accepted on both contacts. Adopted as one edit.
    let mapped = mapping("SENSE=OUT; AUX=AUX");
    assert_eq!(
        mapped,
        vec![
            Mapped {
                from: "SENSE".to_owned(),
                to: Some("OUT".to_owned())
            },
            Mapped {
                from: "AUX".to_owned(),
                to: Some("AUX".to_owned())
            },
        ]
    );
    let preview =
        replacement::preview(&session, head, fitted, None, &mapped, &name).expect("a preview");
    assert!(preview.blocking.is_empty(), "{:#?}", preview.blocking);
    assert!(preview.wiring.contains(&format!(
        "head-test.SENSE: reassigned, mapped onto OUT: P1 contact 3 (SENSE, signal-out) → nowhere \
         (now carrying P1 contact 3 (OUT, signal-out)) · its binding to {} is restored as \
         head-test.OUT",
        at("3")
    )));
    assert!(!preview.wiring.iter().any(|l| l.starts_with("head-test.OUT: new")));
    let mut sources = preview.sources.clone();
    sources.sort();
    assert!(sources.contains(&connectors::PATH.to_owned()), "{sources:?}");
    assert!(sources.contains(&"assembly/scene.json".to_owned()), "{sources:?}");
    apply(&mut session, preview.adopt().expect("it can be adopted"));

    // The head is detached and kept; Head B is fitted with the head's key; the probe follows.
    let after = set(&session);
    assert!(after.matings_of(head).is_empty());
    assert_eq!(after.matings_of(fitted), vec![&mating(fitted, "P1", host, "J1")]);
    assert_eq!(after.matings_of(probe), vec![&mating(probe, "P2", fitted, "J2")]);
    assert_eq!(after.matings_of(lamp), vec![&mating(lamp, "P1", host, "J3")]);
    let doc = session.scene();
    assert_eq!(doc.placements[&head].key, None);
    assert_eq!(doc.placements[&fitted].key.as_deref(), Some(KEY));
    let unit = doc.placements[&head].installed().expect("HS-1 stays at the head");
    assert_eq!((&*unit.unit, unit.calibration.is_some()), ("HS-1", true));
    assert!(doc.placements[&fitted].installed().is_none(), "no real component moved");
    // The bindings follow the key: SENSE is OUT now, LED is released, the rest stay.
    assert_eq!(pin(&session, "OUT").as_deref(), Some("3"));
    assert!(records(&session).get(KEY, "SENSE").is_none());
    assert_eq!(pin(&session, "LED"), None);
    assert!(records(&session).get(KEY, "LED").is_some(), "the bare port record stays");
    for (port, expected) in [("V5", "1"), ("EN", "4"), ("AUX", "5")] {
        assert_eq!(pin(&session, port).as_deref(), Some(expected), "{port}");
    }
    let budget = connectors::shared_budgets(session.scene(), &after, host).expect("placed");
    assert_eq!(
        budget[0].detail,
        format!("0.90 A + 0.60 A = 1.50 A of the shared {limit}")
    );

    // Saved and reopened: the kept replacement travels in the connectors file.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Rig.ailuros");
    assert!(matches!(
        session.save_revision(&path, Expectation::absent()),
        Ok(SaveOutcome::Saved { .. })
    ));
    let bytes = std::fs::read(&path).expect("the archive");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).expect("a ZIP");
    let mut text = String::new();
    zip.by_name(connectors::PATH)
        .expect("the connectors travel")
        .read_to_string(&mut text)
        .expect("UTF-8");
    let json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let kept = &json["replacements"][0];
    assert_eq!(kept["replaced"], head.to_string());
    assert_eq!(kept["candidate"], fitted.to_string());
    assert_eq!(kept["key"], KEY);
    assert_eq!(kept["previous"].as_array().map(Vec::len), Some(2));
    assert_eq!(kept["renamed"][0]["from"], "SENSE");
    assert_eq!(kept["renamed"][0]["to"], "OUT");
    assert_eq!(kept["released"][0]["port"], "LED");
    assert_eq!(kept["released"][0]["pin"], "6");
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    session.install_writer(Discipline::Assembly, bindings::writer);
    assert_eq!(set(&session), after);

    // Only a fitted candidate has a previous configuration to restore.
    assert_eq!(
        refused(replacement::restore(&session, lamp, &name)),
        "no kept replacement fitted Lamp, so there is no previous configuration to restore"
    );
    // Restored: the matings, the key and the bindings as they were, and the record is gone.
    let restore = replacement::restore(&session, fitted, &name).expect("it restores");
    apply(&mut session, restore);
    let back = set(&session);
    assert_eq!(back.matings_of(head), vec![&mating(head, "P1", host, "J1")]);
    assert_eq!(back.matings_of(probe), vec![&mating(probe, "P2", head, "J2")]);
    assert!(back.matings_of(fitted).is_empty());
    assert!(back.replacements.is_empty());
    assert_eq!(session.scene().placements[&head].key.as_deref(), Some(KEY));
    assert_eq!(session.scene().placements[&fitted].key, None);
    for (port, expected) in [("V5", "1"), ("SENSE", "3"), ("EN", "4"), ("AUX", "5"), ("LED", "6")]
    {
        assert_eq!(pin(&session, port).as_deref(), Some(expected), "{port}");
    }
    assert!(records(&session).get(KEY, "OUT").is_none());
}
