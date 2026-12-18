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
//!
//! 02-interfaces, "Describe the boundary of a module": `describe_the_boundary_of_a_module` and
//! `a_connectors_file_from_before_the_boundary_reads_and_writes_back_unchanged` below.

use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::connectors::{
    self, Block, Change, Connector, Connectors, Envelope, Evidence, Exact, Frame, Freedom, Gender,
    Interior, Mating, Mechanics, Range, Role, Verdict,
};
use lince_ailuros_project::session::{Edit, Expectation, SaveOutcome, Seed, Session};
use lince_scene::doc::{Decimal, Definition, DefinitionKind, DocOp, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

const HOST: &str =
    "1 V5 supply current=2.00 A range=0..2.00; 2 GND return; 3 SENSE signal-in; 4 IO gpio";
const HEAD: &str =
    "1 V5 supply current=0.80 A range=0..0.80; 2 GND return; 3 SENSE signal-out; 4 EN signal-in";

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
        mechanics: Mechanics::default(),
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
            "1 EN signal-in; 2 SENSE signal-out; 3 GND return; 4 V5 supply current=0.80 A \
             range=0..0.80",
        ),
        (
            designs[3],
            "1 V5 supply current=0.80 A range=0..0.80; 2 GND unused; 3 SENSE signal-out; \
             4 EN signal-in",
        ),
        (
            designs[4],
            "1 V5 supply current=2.10 A range=0..2.10; 2 GND return; 3 SENSE signal-out; \
             4 EN signal-in",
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

/// The scene of a project with `names` designed and placed once each, and their designs and
/// placements in that order.
fn placed(session: &mut Session, names: &[&str]) -> (Vec<RevisionId>, Vec<SlotId>) {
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
    apply(session, Edit::Scene(ops));
    (designs, slots)
}

/// `[x, y, z]` from `(mantissa, scale)` pairs.
fn at(v: [(i128, u8); 3]) -> [Exact; 3] {
    v.map(|(mantissa, scale)| exact(mantissa, scale))
}

/// 02-interfaces, "Describe the boundary of a module": mating frame, keying, fastening points,
/// occupied and removal volumes, load directions, permitted motion and contact order, each
/// limit with its unit, source, range and revision, and a purchased module's measured envelope
/// with its interior unknown. Typed as the `Define connector` and `Describe envelope` fields
/// take them, kept as one guarded edit each, refused by name when wrong, saved and reopened.
///
/// Every expected number is the one typed here, and every expected sentence is written out by
/// hand from it. The archive is read with `zip` and `serde_json`, without the session.
#[test]
fn describe_the_boundary_of_a_module() {
    let (mut session, _) = Session::new_project("Camera", Seed::Sheet).expect("a project");
    let (designs, _) = placed(&mut session, &["Camera module", "Carrier board"]);
    let module = designs[0];
    let datasheet = Evidence {
        source: "camera datasheet 3".to_owned(),
        revision: 2,
    };

    // What the builder types into the form.
    let contacts = "1 V5 supply order=2 current=0.25 A range=0..0.25; 2 GND return order=1; \
                    3 SDA terminal order=3; 4 SCL terminal order=3";
    let fastenings = "screw left at -0.004 0 0 along 0 0 1; screw right at 0.004 0 0 along 0 0 1";
    let occupied = "-0.005 -0.002 0 to 0.005 0.002 0.008";
    let removal = "-0.005 -0.002 0 to 0.005 0.002 0.014";
    let loads = "0 0 -1 force=20 N range=0..20; 1 0 0 force=5 N range=-5..5";
    let motion = "slide 0 0 1 0..0.006; turn 0 0 1 -2..2";
    let typed = |contacts: &str, motion: &str| -> Result<Connector, Error> {
        Ok(Connector {
            design: module,
            name: "P1".to_owned(),
            gender: Gender::Plug,
            keyed: true,
            frame: Frame {
                origin: at([(12, 3), (0, 0), (4, 3)]),
                turn: at([(0, 0), (0, 0), (90, 0)]),
            },
            contacts: connectors::parse_contacts(contacts, &datasheet)?,
            mechanics: Mechanics {
                fastenings: connectors::parse_fastenings(fastenings)?,
                occupied: connectors::parse_blocks(occupied)?,
                removal: connectors::parse_blocks(removal)?,
                loads: connectors::parse_loads(loads, &datasheet)?,
                motion: connectors::parse_motion(motion)?,
            },
        })
    };

    // Define connector: the whole boundary in one guarded edit of the connectors file.
    let scene_before = session.scene().clone();
    let generation = session.generation();
    let p1 = typed(contacts, motion).expect("the form reads");
    let sources = apply(&mut session, Edit::Connector(Change::Define(p1)));
    assert_eq!(sources, vec![connectors::PATH.to_owned()]);
    assert_eq!(session.generation(), generation.next(), "one guarded edit");
    assert_eq!(session.scene(), &scene_before, "a description moves nothing");

    let defined = set(&session);
    let p1 = defined.connector(module, "P1").expect("P1 is defined");
    // Contact order: ground makes first, the supply second, the bus last.
    let orders: Vec<Option<u32>> = p1.contacts.iter().map(|c| c.order).collect();
    assert_eq!(orders, vec![Some(2), Some(1), Some(3), Some(3)]);
    // A limit with its unit, range, source and revision.
    let current = &p1.contacts[0].limits[0];
    assert_eq!(
        (current.quantity.as_str(), current.value, current.unit.as_str()),
        ("current", exact(25, 2), "A")
    );
    assert_eq!(
        current.range,
        Some(Range {
            min: exact(0, 0),
            max: exact(25, 2)
        })
    );
    assert_eq!(current.evidence, datasheet);
    // Fastening points, in the mating frame.
    let m = &p1.mechanics;
    assert_eq!(m.fastenings.len(), 2);
    assert_eq!(m.fastenings[0].name, "screw left");
    assert_eq!(m.fastenings[0].at, at([(-4, 3), (0, 0), (0, 0)]));
    assert_eq!(m.fastenings[1].axis, at([(0, 0), (0, 0), (1, 0)]));
    // Occupied and removal volumes: the removal reaches 6 mm further out along z.
    let body = Block {
        min: at([(-5, 3), (-2, 3), (0, 0)]),
        max: at([(5, 3), (2, 3), (8, 3)]),
    };
    assert_eq!(m.occupied, vec![body]);
    assert_eq!(
        m.removal,
        vec![Block {
            max: at([(5, 3), (2, 3), (14, 3)]),
            ..body
        }]
    );
    // Load directions, each with its own ranged limit and evidence.
    assert_eq!(m.loads[0].along, at([(0, 0), (0, 0), (-1, 0)]));
    assert_eq!(m.loads[0].limit.quantity, "force");
    assert_eq!(m.loads[0].limit.value, exact(20, 0));
    assert_eq!(m.loads[0].limit.unit, "N");
    assert_eq!(
        m.loads[1].limit.range,
        Some(Range {
            min: exact(-5, 0),
            max: exact(5, 0)
        })
    );
    assert_eq!(m.loads[1].limit.evidence, datasheet);
    // Permitted motion about the mated position.
    assert_eq!(m.motion[0].freedom, Freedom::Slide);
    assert_eq!(m.motion[0].range.max, exact(6, 3));
    assert_eq!(m.motion[1].freedom, Freedom::Turn);
    assert_eq!(m.motion[1].range.min, exact(-2, 0));
    // As the builder reads it beside the selection.
    assert_eq!(
        m.describe(),
        "fastening points: screw left at (-0.004, 0, 0) m along (0, 0, 1); screw right at \
         (0.004, 0, 0) m along (0, 0, 1) · occupied volume: (-0.005, -0.002, 0) to (0.005, \
         0.002, 0.008) m · removal volume: (-0.005, -0.002, 0) to (0.005, 0.002, 0.014) m · \
         loads: force 20 N, range 0 to 20 N (camera datasheet 3, revision 2) along (0, 0, -1); \
         force 5 N, range -5 to 5 N (camera datasheet 3, revision 2) along (1, 0, 0) · \
         permitted motion: slide along (0, 0, 1) from 0 to 0.006 m; turn about (0, 0, 1) from \
         -2 to 2°"
    );
    let read = p1.describe();
    assert!(
        read.starts_with(
            "P1 plug keyed · frame at (0.012, 0, 0.004) m turned (0, 0, 90)° · 1 V5 supply order \
             2 [current 0.25 A, range 0 to 0.25 A (camera datasheet 3, revision 2)]; 2 GND \
             return order 1; 3 SDA terminal order 3; 4 SCL terminal order 3 · fastening points: "
        ),
        "{read}"
    );

    // Each wrong description is refused by name, and nothing changes.
    let generation = session.generation();
    let why = connectors::parse_contacts("1 V5 supply current=0.25 A", &datasheet)
        .expect_err("a limit with no range is refused as typed");
    assert!(why.to_string().contains("states no range"), "{why}");
    let mut unranged = typed(contacts, motion).expect("the form reads");
    unranged.contacts[0].limits[0].range = None;
    let why = refused(&session, Edit::Connector(Change::Define(unranged)));
    assert!(why.contains("contact 1's current states no range"), "{why}");
    let outside = typed(
        "1 V5 supply current=0.30 A range=0..0.25; 2 GND return",
        motion,
    )
    .expect("the form reads");
    let why = refused(&session, Edit::Connector(Change::Define(outside)));
    assert!(why.contains("current 0.30 A lies outside its range 0 to 0.25 A"), "{why}");
    let gap = typed("1 V5 supply order=1; 2 GND return order=3", motion).expect("reads");
    let why = refused(&session, Edit::Connector(Change::Define(gap)));
    assert!(why.contains("no contact mates at 2"), "{why}");
    let partial = typed("1 V5 supply order=1; 2 GND return", motion).expect("reads");
    let why = refused(&session, Edit::Connector(Change::Define(partial)));
    assert!(why.contains("either every contact states when it mates or none does"), "{why}");
    let away = typed(contacts, "slide 0 0 1 0.002..0.006").expect("reads");
    let why = refused(&session, Edit::Connector(Change::Define(away)));
    assert!(why.contains("leaves out the mated position, 0"), "{why}");
    let mut inverted = typed(contacts, motion).expect("reads");
    inverted.mechanics.removal =
        connectors::parse_blocks("0 0 0.014 to 0.005 0.002 0").expect("it reads");
    let why = refused(&session, Edit::Connector(Change::Define(inverted)));
    assert!(why.contains("removal block 1 runs from (0, 0, 0.014)"), "{why}");
    let mut loose = typed(contacts, motion).expect("reads");
    loose.mechanics.fastenings =
        connectors::parse_fastenings("clip at 0 0 0 along 0 0 0").expect("it reads");
    let why = refused(&session, Edit::Connector(Change::Define(loose)));
    assert!(why.contains("fastening clip holds along no direction"), "{why}");
    assert_eq!(session.generation(), generation);

    // Describe envelope: a purchased module's measured outside, its inside unknown.
    let measured = Evidence {
        source: "caliper measurement 2026-12-01".to_owned(),
        revision: 1,
    };
    let [outside] = <[Block; 1]>::try_from(
        connectors::parse_blocks("-0.012 -0.012 0 to 0.012 0.012 0.025").expect("it reads"),
    )
    .expect("one box");
    let envelope = Envelope {
        design: module,
        min: outside.min,
        max: outside.max,
        interior: Interior::Unknown,
        evidence: measured.clone(),
    };
    let sources = apply(&mut session, Edit::Connector(Change::Envelope(envelope.clone())));
    assert_eq!(sources, vec![connectors::PATH.to_owned()]);
    let kept = set(&session);
    assert_eq!(kept.envelope(module), Some(&envelope));
    assert_eq!(kept.envelope(designs[1]), None, "the carrier states none");
    assert_eq!(
        envelope.describe(),
        "envelope (-0.012, -0.012, 0) to (0.012, 0.012, 0.025) m (caliper measurement \
         2026-12-01, revision 1) · interior unknown"
    );
    // A design the scene does not hold, a flat box and clearing what is not there are refused.
    let generation = session.generation();
    let why = refused(
        &session,
        Edit::Connector(Change::Envelope(Envelope {
            design: RevisionId::generate(),
            ..envelope.clone()
        })),
    );
    assert!(why.contains("is not in the scene"), "{why}");
    let why = refused(
        &session,
        Edit::Connector(Change::Envelope(Envelope {
            max: at([(12, 3), (12, 3), (0, 0)]),
            ..envelope.clone()
        })),
    );
    assert!(why.contains("lowest corner is below its highest"), "{why}");
    let why = refused(
        &session,
        Edit::Connector(Change::ClearEnvelope {
            design: designs[1],
        }),
    );
    assert!(why.contains("has no envelope described"), "{why}");
    assert_eq!(session.generation(), generation);
    // Clear envelope, then undo it.
    apply(
        &mut session,
        Edit::Connector(Change::ClearEnvelope { design: module }),
    );
    assert_eq!(set(&session).envelope(module), None);
    session.undo().expect("undo");
    assert_eq!(set(&session).envelope(module), Some(&envelope));

    // Save, then read the archive without the session.
    let dir = tempdir().expect("a scratch directory");
    let path = dir.path().join("Camera.ailuros");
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
    let p1 = &json["connectors"][0];
    assert_eq!(p1["contacts"][1]["order"], 1);
    assert_eq!(p1["contacts"][0]["limits"][0]["range"]["max"], "0.25");
    assert_eq!(p1["contacts"][0]["limits"][0]["evidence"]["revision"], 2);
    assert_eq!(p1["mechanics"]["fastenings"][1]["name"], "screw right");
    assert_eq!(p1["mechanics"]["occupied"][0]["max"][2], "0.008");
    assert_eq!(p1["mechanics"]["removal"][0]["max"][2], "0.014");
    assert_eq!(p1["mechanics"]["loads"][0]["along"][2], "-1");
    assert_eq!(p1["mechanics"]["loads"][0]["limit"]["range"]["max"], "20");
    assert_eq!(p1["mechanics"]["motion"][1]["freedom"], "turn");
    assert_eq!(p1["mechanics"]["motion"][0]["range"]["max"], "0.006");
    assert_eq!(json["envelopes"][0]["design"], module.to_string());
    assert_eq!(json["envelopes"][0]["interior"], "unknown");
    assert_eq!(json["envelopes"][0]["max"][2], "0.025");

    // Reopened, the same description.
    let saved = set(&session);
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(set(&reopened), saved);
}

/// A connectors file written before the boundary was described, as that build wrote it by hand
/// here: it reads, shows its limit's range as not stated and its boundary as not described,
/// writes back byte for byte, and a redefinition of it must state the range.
#[test]
fn a_connectors_file_from_before_the_boundary_reads_and_writes_back_unchanged() {
    let earlier = "{
  \"schema\": \"ailuros.connectors/1\",
  \"connectors\": [
    {
      \"design\": \"9a510d2b-744a-40a6-aaeb-000000000002\",
      \"name\": \"P1\",
      \"gender\": \"plug\",
      \"keyed\": true,
      \"frame\": {
        \"origin\": [
          \"0.012\",
          \"0\",
          \"0.004\"
        ],
        \"turn\": [
          \"0\",
          \"0\",
          \"90\"
        ]
      },
      \"contacts\": [
        {
          \"number\": 1,
          \"port\": \"V5\",
          \"role\": \"supply\",
          \"limits\": [
            {
              \"quantity\": \"current\",
              \"value\": \"0.80\",
              \"unit\": \"A\",
              \"evidence\": {
                \"source\": \"supplier datasheet 7a\",
                \"revision\": 1
              }
            }
          ]
        },
        {
          \"number\": 2,
          \"port\": \"GND\",
          \"role\": \"return\",
          \"limits\": []
        }
      ]
    }
  ],
  \"matings\": [],
  \"proposals\": []
}
";
    let read = Connectors::read(earlier.as_bytes()).expect("an earlier file reads");
    assert_eq!(
        String::from_utf8(read.write().expect("it writes")).expect("UTF-8"),
        earlier,
        "written back byte for byte"
    );
    let p1 = &read.connectors[0];
    assert_eq!(p1.contacts[0].limits[0].range, None);
    assert_eq!(p1.contacts[0].order, None);
    assert!(p1.mechanics.is_empty());
    assert!(read.envelopes.is_empty());
    assert_eq!(
        p1.describe(),
        "P1 plug keyed · frame at (0.012, 0, 0.004) m turned (0, 0, 90)° · 1 V5 supply [current \
         0.80 A, range not stated (supplier datasheet 7a, revision 1)]; 2 GND return · fastening \
         points: not described · occupied volume: not described · removal volume: not described \
         · loads: not described · permitted motion: not described"
    );

    // Redefined on a design of a project as it was read, it must state the range.
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    let (designs, _) = placed(&mut session, &["Sense head"]);
    let again = Connector {
        design: designs[0],
        ..p1.clone()
    };
    let why = refused(&session, Edit::Connector(Change::Define(again)));
    assert!(why.contains("connector P1: contact 1's current states no range"), "{why}");
}
