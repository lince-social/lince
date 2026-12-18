//! 02-interfaces, box 1: **Define connector** and **Try replacement** at a selected occurrence.
//!
//! A host and a head are placed, and each design gets its connector: mating frame, numbered
//! contacts, roles, limits and evidence in one edit, with the head plugged into the host. Four
//! candidate designs are then tried in the head's place: one with its contacts in reverse order,
//! one with no return, one drawing 2.10 A from a 2.00 A supply and one whose draw is not rated.
//! Each failed condition names both endpoints. A trial is kept as a proposal without fitting it,
//! undone, redone, saved and reopened.
//!
//! Every expected verdict, contact and number is written here from the contacts the test types:
//! 2.10 A − 2.00 A is 0.10 A. What the archive carries is read with `zip` and `serde_json`.

use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::connectors::{
    self, Change, Connector, Connectors, Evidence, Exact, Frame, Gender, Mating, Role, Verdict,
};
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_scene::doc::{Decimal, Definition, DefinitionKind, DocOp, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

const HOST: &str = "1 V5 supply current=2.00 A; 2 GND return; 3 SENSE signal-in; 4 IO gpio";
const HEAD: &str = "1 V5 supply current=0.80 A; 2 GND return; 3 SENSE signal-out; 4 EN signal-in";

fn exact(mantissa: i128, scale: u8) -> Exact {
    Exact(Decimal { mantissa, scale })
}

fn evidence() -> Evidence {
    Evidence {
        source: "supplier datasheet 7a".to_owned(),
        revision: 1,
    }
}

fn connector(design: RevisionId, name: &str, gender: Gender, contacts: &str) -> Connector {
    Connector {
        design,
        name: name.to_owned(),
        gender,
        keyed: true,
        frame: Frame {
            origin: [exact(12, 3), exact(0, 0), exact(4, 3)],
            turn: [exact(0, 0), exact(0, 0), exact(90, 0)],
        },
        contacts: connectors::parse_contacts(contacts, &evidence()).expect("the contacts read"),
    }
}

fn apply(session: &mut Session, edit: Edit) -> Vec<String> {
    let preview = session
        .preview(&edit)
        .unwrap_or_else(|why| panic!("the edit previews: {why}"));
    let sources = preview.sources.clone();
    session.apply(preview).expect("the edit applies");
    sources
}

fn refused(session: &Session, edit: Edit) -> String {
    match session.preview(&edit) {
        Err(Error::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn set(session: &Session) -> Connectors {
    Connectors::read_or_empty(session.bytes_of(connectors::PATH)).expect("the connectors read")
}

/// The conditions of a trial as `(what, verdict, host contact, candidate contact)`.
fn verdicts(trial: &connectors::Trial) -> Vec<Row> {
    trial
        .conditions
        .iter()
        .map(|c| (c.what.clone(), c.verdict, c.host.contact, c.candidate.contact))
        .collect()
}

type Row = (String, Verdict, Option<u32>, Option<u32>);

fn row(what: &str, verdict: Verdict, host: Option<u32>, candidate: Option<u32>) -> Row {
    (what.to_owned(), verdict, host, candidate)
}

#[test]
fn define_connector_and_try_replacement_at_an_occurrence() {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");

    // Six designs, each placed once: a host, the head on it and four candidates.
    let names = [
        "Bench host",
        "Sense head",
        "Mirrored head",
        "Returnless head",
        "Hungry head",
        "Unrated head",
    ];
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
    let [host, head, mirrored, returnless, hungry, unrated] =
        <[SlotId; 6]>::try_from(slots.clone()).expect("six");

    // Define connector at the head: its frame, contacts, roles, limits and evidence, and the host
    // it plugs into, as one guarded edit. The host's socket first, the same way.
    apply(
        &mut session,
        Edit::Connector(Change::Define(connector(designs[0], "J1", Gender::Socket, HOST))),
    );
    let scene_before = session.scene().clone();
    let generation = session.generation();
    let sources = apply(
        &mut session,
        Edit::Batch(vec![
            Edit::Connector(Change::Define(connector(designs[1], "P1", Gender::Plug, HEAD))),
            Edit::Connector(Change::Mate(Mating {
                occurrence: head,
                connector: "P1".to_owned(),
                host,
                host_connector: "J1".to_owned(),
            })),
        ]),
    );
    assert_eq!(sources, vec![connectors::PATH.to_owned()]);
    assert_eq!(session.generation(), generation.next(), "one guarded edit");
    assert_eq!(session.scene(), &scene_before, "a connector changes no placement");
    let defined = set(&session);
    let p1 = defined.connector(designs[1], "P1").expect("P1 is defined");
    assert_eq!(p1.contacts.len(), 4);
    assert_eq!(p1.contacts[0].port, "V5");
    assert_eq!(p1.contacts[0].role, Role::Supply);
    assert_eq!(p1.contacts[0].limits[0].value, exact(80, 2));
    assert_eq!(p1.contacts[0].limits[0].unit, "A");
    assert_eq!(p1.contacts[0].limits[0].evidence, evidence());
    assert_eq!(p1.contacts[3].role, Role::SignalIn);

    // The host has a programmable contact and the head does not: one controller.
    assert_eq!(
        connectors::controllers(session.scene(), &defined),
        vec![host]
    );

    // A design the scene does not hold and contacts out of order are refused, and nothing
    // changes.
    let generation = session.generation();
    let why = refused(
        &session,
        Edit::Connector(Change::Define(connector(
            RevisionId::generate(),
            "P9",
            Gender::Plug,
            HEAD,
        ))),
    );
    assert!(why.contains("is not in the scene"), "{why}");
    let mut gap = connector(designs[1], "P2", Gender::Plug, HEAD);
    gap.contacts.remove(1);
    let why = refused(&session, Edit::Connector(Change::Define(gap)));
    assert!(why.contains("numbered 1 to n"), "{why}");
    assert_eq!(session.generation(), generation);

    // The four candidates.
    for (design, contacts) in [
        (
            designs[2],
            "1 EN signal-in; 2 SENSE signal-out; 3 GND return; 4 V5 supply current=0.80 A",
        ),
        (
            designs[3],
            "1 V5 supply current=0.80 A; 2 GND unused; 3 SENSE signal-out; 4 EN signal-in",
        ),
        (
            designs[4],
            "1 V5 supply current=2.10 A; 2 GND return; 3 SENSE signal-out; 4 EN signal-in",
        ),
        (
            designs[5],
            "1 V5 supply; 2 GND return; 3 SENSE signal-out; 4 EN signal-in",
        ),
    ] {
        apply(
            &mut session,
            Edit::Connector(Change::Define(connector(design, "P1", Gender::Plug, contacts))),
        );
    }
    // A plug into a plug is refused.
    let generation = session.generation();
    let why = refused(
        &session,
        Edit::Connector(Change::Mate(Mating {
            occurrence: mirrored,
            connector: "P1".to_owned(),
            host: head,
            host_connector: "P1".to_owned(),
        })),
    );
    assert!(why.contains("are both plugs and cannot be plugged together"), "{why}");
    assert_eq!(session.generation(), generation);

    let defined = set(&session);
    let doc = session.scene().clone();
    let trial = |candidate| connectors::trial(&doc, &defined, head, candidate).expect("a trial");

    // Only a mated occurrence can be replaced.
    let same = connectors::trial(&doc, &defined, mirrored, head);
    assert!(same.is_err(), "the mirrored head is plugged into nothing: {same:?}");

    // Contacts in reverse order: one mirrored-connector violation at contact 1 of both; the
    // return is judged apart, and met.
    assert_eq!(
        verdicts(&trial(mirrored)),
        vec![
            row("gender", Verdict::Met, None, None),
            row("keying", Verdict::Met, None, None),
            row("return", Verdict::Met, Some(2), Some(3)),
            row("mirrored connector", Verdict::Violated, Some(1), Some(1)),
        ]
    );

    // No return: violated, naming the host's return contact 2 and the candidate's supply
    // contact 1. Every contact otherwise takes its pair, and 0.80 A of 2.00 A is met.
    let trial_returnless = trial(returnless);
    assert_eq!(
        verdicts(&trial_returnless),
        vec![
            row("gender", Verdict::Met, None, None),
            row("keying", Verdict::Met, None, None),
            row("missing return", Verdict::Violated, Some(2), Some(1)),
            row("contact 1", Verdict::Met, Some(1), Some(1)),
            row("contact 2", Verdict::Met, Some(2), Some(2)),
            row("contact 3", Verdict::Met, Some(3), Some(3)),
            row("contact 4", Verdict::Met, Some(4), Some(4)),
            row("current on contact 1", Verdict::Met, Some(1), Some(1)),
        ]
    );
    let missing = trial_returnless.violated().next().expect("one violation");
    assert_eq!(missing.host.occurrence, host);
    assert_eq!(missing.host.port.as_deref(), Some("GND"));
    assert_eq!(missing.candidate.occurrence, returnless);
    assert_eq!(missing.candidate.port.as_deref(), Some("V5"));

    // 2.10 A from a 2.00 A supply: 0.10 A short, with both limits and their evidence.
    let trial_hungry = trial(hungry);
    let short: Vec<&connectors::Condition> = trial_hungry.violated().collect();
    assert_eq!(short.len(), 1, "{short:?}");
    assert_eq!(short[0].what, "current on contact 1");
    assert_eq!((short[0].host.contact, short[0].candidate.contact), (Some(1), Some(1)));
    assert!(short[0].detail.contains("0.10 A more"), "{}", short[0].detail);
    assert!(short[0].detail.contains("supplier datasheet 7a, revision 1"));
    assert_eq!(trial_hungry.counts(), (7, 1, 0));

    // No rating: the draw is unknown, not zero.
    let trial_unrated = trial(unrated);
    assert_eq!(trial_unrated.counts(), (7, 0, 1));
    let unknown = trial_unrated
        .conditions
        .iter()
        .find(|c| c.verdict == Verdict::Unverified)
        .expect("one unverified");
    assert_eq!(unknown.what, "current on contact 1");
    assert!(unknown.detail.contains("unknown, not zero"));

    // Keep the hungry trial without fitting it: only the connectors file changes.
    let fitted_before = session.scene().clone();
    let sources = apply(
        &mut session,
        Edit::Connector(Change::Propose(trial_hungry.proposal())),
    );
    assert_eq!(sources, vec![connectors::PATH.to_owned()]);
    assert_eq!(session.scene(), &fitted_before, "nothing is fitted");
    assert_eq!(set(&session).matings, defined.matings, "nothing is unplugged");
    assert_eq!(set(&session).proposals.len(), 1);
    session.undo().expect("undo");
    assert!(set(&session).proposals.is_empty());
    session.redo().expect("redo");
    assert_eq!(set(&session).proposals[0].candidate, hungry);

    // Save, then read the archive without the session.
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
    assert_eq!(json["schema"], "ailuros.connectors/1");
    let kept = &json["proposals"][0];
    assert_eq!(kept["replaces"], head.to_string());
    assert_eq!(kept["candidate"], hungry.to_string());
    let failed: Vec<&serde_json::Value> = kept["conditions"]
        .as_array()
        .expect("conditions")
        .iter()
        .filter(|c| c["verdict"] == "violated")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["host"]["occurrence"], host.to_string());
    assert_eq!(failed[0]["candidate"]["occurrence"], hungry.to_string());
    let j1 = json["connectors"]
        .as_array()
        .expect("connectors")
        .iter()
        .find(|c| c["name"] == "J1")
        .expect("J1");
    assert_eq!(j1["contacts"][0]["limits"][0]["value"], "2.00");
    assert_eq!(j1["frame"]["turn"][2], "90");

    // Reopened, the same trial answers the same.
    let saved = set(&session);
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let again = set(&reopened);
    assert_eq!(again, saved);
    let retried = connectors::trial(reopened.scene(), &again, head, hungry).expect("a trial");
    assert_eq!(retried.conditions, trial_hungry.conditions);
}
