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
//!
//! 02-interfaces, matching every stated condition and the host's shared budgets:
//! `a_trial_matches_each_stated_condition_and_adds_up_shared_budgets` below.
//!
//! 02-interfaces, the comparison at the selected slot, the dependent functions lost and an
//! adapter as a part of its own: `a_comparison_names_the_functions_lost_and_an_adapter_is_a_part`
//! below.

use std::io::Read;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::connectors::{
    self, Adapter, Block, Budget, Change, Connector, Connectors, Envelope, Evidence, Exact, Frame,
    Freedom, Gender, Interior, Layer, Lost, Mating, Mechanics, Range, Role, Terms, Verdict,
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
        terms: Terms::default(),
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
            terms: Terms::default(),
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

/// What a whole connector states beyond its contacts, as typed: its conditions, what it offers
/// and what it requires.
type Typed<'a> = (&'a str, &'a str, &'a str);

/// A connector of `design` with `contacts` and the `terms` typed as the fields take them.
fn typed_connector(
    design: RevisionId,
    name: &str,
    gender: Gender,
    contacts: &str,
    (limits, offers, requires): Typed<'_>,
) -> Connector {
    Connector {
        terms: Terms {
            limits: connectors::parse_limits(limits, &evidence()).expect("the conditions read"),
            offers: connectors::parse_capabilities(offers),
            requires: connectors::parse_capabilities(requires),
        },
        ..connector(design, name, gender, contacts)
    }
}

/// The conditions of a trial as `(what, verdict, layer)`.
fn layered(trial: &connectors::Trial) -> Vec<(String, Verdict, Option<Layer>)> {
    trial
        .conditions
        .iter()
        .map(|c| (c.what.clone(), c.verdict, c.layer))
        .collect()
}

/// The one condition of `trial` that is not met.
fn not_met(trial: &connectors::Trial) -> &connectors::Condition {
    let found: Vec<&connectors::Condition> = trial
        .conditions
        .iter()
        .filter(|c| c.verdict != Verdict::Met)
        .collect();
    assert_eq!(found.len(), 1, "exactly one condition is not met: {found:#?}");
    found[0]
}

const CARRIER: &str = "1 V3 supply order=2 current=0.50 A range=0..0.50 voltage=3.3 V \
     range=3.2..3.4; 2 GND return order=1; 3 SDA signal-out order=3 protocol=i2c/3..6 \
     voltage=3.3 V range=0..3.4 timing=2.5 µs range=2.5..10; 4 FRAMES stream-out order=3 \
     protocol=lince.frame/1..2 bandwidth=40 Mbit/s range=0..40";
const CARRIER_TERMS: Typed<'static> = (
    "temperature=45 °C range=10..45",
    "i2c-controller, camera-frames",
    "",
);
const CAMERA: &str = "1 V3 supply order=2 current=250 mA range=0..250 voltage=3.3 V \
     range=3.0..3.6; 2 GND return order=1; 3 SDA signal-in order=3 protocol=i2c/5..7 \
     voltage=3.3 V range=-0.3..3.6 timing=5 µs range=1..20; 4 FRAMES stream-in order=3 \
     protocol=lince.frame/2 bandwidth=24 Mbit/s range=0..24";
const CAMERA_TERMS: Typed<'static> = (
    "temperature=25 °C range=-20..70",
    "",
    "i2c-controller, camera-frames",
);

/// 02-interfaces, "Match supply and return, current demand, allowable temperature, direction,
/// signal levels, protocol revisions, timing, bandwidth and required capabilities. Distinguish
/// physical connections from messages. Check the combined load of all occupants against the
/// host's shared budgets."
///
/// A camera head is tried in a carrier's socket: every condition either side states is matched,
/// each marked as a physical connection or a message. Eight candidates each change one thing and
/// fail exactly that condition. Then three loads share a rail's 2.00 A: their draws add up, an
/// unrated one leaves the total unknown, and a trial adds the candidate's draw in place of the
/// occupant it replaces. Every expected number is worked here from the values typed: 0.80 A +
/// 0.90 A + 0.40 A is 2.10 A, 0.10 A more than 2.00 A; 0.80 A + 0.90 A + 310 mA is 2.010 A.
#[test]
fn a_trial_matches_each_stated_condition_and_adds_up_shared_budgets() {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    let (designs, slots) = placed(
        &mut session,
        &[
            "Carrier",
            "Fitted camera",
            "Camera",
            "Hot camera",
            "Old-bus camera",
            "Cool camera",
            "Pwm camera",
            "Quiet camera",
            "Supply-first camera",
            "Greedy camera",
            "Hertz camera",
        ],
    );
    let with = |from: &str, to: &str| {
        assert_eq!(CAMERA.matches(from).count(), 1, "{from} is typed once");
        CAMERA.replace(from, to)
    };
    let variations: [(String, Typed<'static>); 8] = [
        // Allows 3.0 to 3.3 V on its supply, and the carrier applies up to 3.4 V.
        (with("range=3.0..3.6", "range=3.0..3.3"), CAMERA_TERMS),
        // Speaks i2c revisions 1 and 2 only; the carrier speaks 3 to 6.
        (with("protocol=i2c/5..7", "protocol=i2c/1..2"), CAMERA_TERMS),
        // Allows 0 to 40 °C, and the carrier's slot reaches 45 °C.
        (
            CAMERA.to_owned(),
            ("temperature=25 °C range=0..40", "", "i2c-controller, camera-frames"),
        ),
        // Requires pwm, which the carrier does not offer.
        (
            CAMERA.to_owned(),
            (
                "temperature=25 °C range=-20..70",
                "",
                "i2c-controller, camera-frames, pwm",
            ),
        ),
        // States no voltage it allows on SDA.
        (with(" voltage=3.3 V range=-0.3..3.6", ""), CAMERA_TERMS),
        // Makes its supply at order 1 and its return at order 2.
        (
            with("supply order=2", "supply order=1").replace("return order=1", "return order=2"),
            CAMERA_TERMS,
        ),
        // Draws 48 Mbit/s of a 40 Mbit/s stream: 8 Mbit/s more.
        (
            with("bandwidth=24 Mbit/s range=0..24", "bandwidth=48 Mbit/s range=0..48"),
            CAMERA_TERMS,
        ),
        // States its timing in kHz, which is not compared with µs.
        (
            with("timing=5 µs range=1..20", "timing=200 kHz range=50..1000"),
            CAMERA_TERMS,
        ),
    ];
    let mut edits = vec![
        Edit::Connector(Change::Define(typed_connector(
            designs[0],
            "J1",
            Gender::Socket,
            CARRIER,
            CARRIER_TERMS,
        ))),
        Edit::Connector(Change::Define(typed_connector(
            designs[1],
            "P1",
            Gender::Plug,
            CAMERA,
            CAMERA_TERMS,
        ))),
        Edit::Connector(Change::Define(typed_connector(
            designs[2],
            "P1",
            Gender::Plug,
            CAMERA,
            CAMERA_TERMS,
        ))),
    ];
    for (design, (contacts, terms)) in designs[3..].iter().zip(&variations) {
        edits.push(Edit::Connector(Change::Define(typed_connector(
            *design,
            "P1",
            Gender::Plug,
            contacts,
            *terms,
        ))));
    }
    edits.push(Edit::Connector(Change::Mate(Mating {
        occurrence: slots[1],
        connector: "P1".to_owned(),
        host: slots[0],
        host_connector: "J1".to_owned(),
    })));
    apply(&mut session, Edit::Batch(edits));

    // What the contacts and terms read as.
    let defined = set(&session);
    let j1 = defined.connector(designs[0], "J1").expect("J1");
    let sda = j1.contacts[2].protocol.as_ref().expect("SDA speaks a protocol");
    assert_eq!((sda.name.as_str(), sda.first, sda.last), ("i2c", 3, 6));
    assert_eq!(sda.describe(), "i2c revisions 3 to 6");
    assert_eq!(j1.terms.offers, vec!["i2c-controller", "camera-frames"]);
    assert_eq!(j1.terms.limits[0].unit, "°C");
    assert_eq!(
        j1.terms.limits[0].range,
        Some(Range {
            min: exact(10, 0),
            max: exact(45, 0)
        })
    );
    let camera = defined.connector(designs[2], "P1").expect("the camera's P1");
    assert_eq!(camera.terms.requires, vec!["i2c-controller", "camera-frames"]);
    assert_eq!(camera.contacts[3].protocol.as_ref().map(|p| (p.first, p.last)), Some((2, 2)));

    // The camera matches every condition either side states, each on its layer.
    let doc = session.scene().clone();
    let trial =
        |candidate| connectors::trial(&doc, &defined, slots[1], candidate).expect("a trial");
    let physical = Some(Layer::Physical);
    let message = Some(Layer::Message);
    let met = |what: &str, layer| (what.to_owned(), Verdict::Met, layer);
    let compatible = trial(slots[2]);
    assert_eq!(
        layered(&compatible),
        vec![
            met("gender", physical),
            met("keying", physical),
            met("return", physical),
            met("contact order", physical),
            met("contact 1", physical),
            met("contact 2", physical),
            met("contact 3", message),
            met("contact 4", message),
            met("current on contact 1", physical),
            met("voltage on contact 1", physical),
            met("voltage on contact 3", physical),
            met("timing on contact 3", message),
            met("protocol on contact 3", message),
            met("bandwidth on contact 4", message),
            met("protocol on contact 4", message),
            met("temperature at the connector", physical),
            met("capabilities", message),
        ]
    );
    let detail = |trial: &connectors::Trial, what: &str| {
        trial
            .conditions
            .iter()
            .find(|c| c.what == what)
            .unwrap_or_else(|| panic!("{what} is judged"))
            .detail
            .clone()
    };
    // 250 mA is 0.250 A of the 0.50 A the carrier supplies.
    assert_eq!(
        detail(&compatible, "current on contact 1"),
        "the candidate draws current 250 mA, range 0 to 250 mA (supplier datasheet 7a, revision \
         1) of current 0.50 A, range 0 to 0.50 A (supplier datasheet 7a, revision 1)"
    );
    // Revisions 5 and 6 are common to 3..6 and 5..7; the newest is spoken.
    assert_eq!(
        detail(&compatible, "protocol on contact 3"),
        "both speak i2c revision 6: the host i2c revisions 3 to 6 and the candidate i2c \
         revisions 5 to 7"
    );
    assert_eq!(
        detail(&compatible, "temperature at the connector"),
        "the host applies temperature 45 °C, range 10 to 45 °C (supplier datasheet 7a, revision \
         1) within the candidate's temperature 25 °C, range -20 to 70 °C (supplier datasheet 7a, \
         revision 1)"
    );
    assert_eq!(compatible.counts(), (17, 0, 0));

    // Each variation fails exactly the condition it changes, naming both contacts.
    let expected: [(&str, Verdict, Option<u32>, Option<u32>, Option<Layer>, &str); 8] = [
        (
            "voltage on contact 1",
            Verdict::Violated,
            Some(1),
            Some(1),
            physical,
            "above the candidate's voltage 3.3 V, range 3.0 to 3.3 V",
        ),
        (
            "protocol on contact 3",
            Verdict::Violated,
            Some(3),
            Some(3),
            message,
            "no revision is common: the host speaks i2c revisions 3 to 6 and the candidate i2c \
             revisions 1 to 2",
        ),
        (
            "temperature at the connector",
            Verdict::Violated,
            None,
            None,
            physical,
            "above the candidate's temperature 25 °C, range 0 to 40 °C",
        ),
        (
            "capabilities",
            Verdict::Violated,
            None,
            None,
            message,
            "the host does not offer pwm; it offers i2c-controller, camera-frames",
        ),
        (
            "voltage on contact 3",
            Verdict::Unverified,
            Some(3),
            Some(3),
            physical,
            "the candidate states no voltage it allows there",
        ),
        (
            "contact order",
            Verdict::Violated,
            None,
            Some(1),
            physical,
            "the candidate's supply on contact 1 makes at order 1, before its first return at \
             order 2",
        ),
        (
            "bandwidth on contact 4",
            Verdict::Violated,
            Some(4),
            Some(4),
            message,
            "8 Mbit/s more than the host supplies",
        ),
        (
            "timing on contact 3",
            Verdict::Unverified,
            Some(3),
            Some(3),
            message,
            "µs and kHz are not compared",
        ),
    ];
    for (slot, (what, verdict, host, candidate, layer, words)) in slots[3..].iter().zip(expected) {
        let tried = trial(*slot);
        assert_eq!(tried.conditions.len(), 17, "{what}: {:#?}", layered(&tried));
        let failed = not_met(&tried);
        assert_eq!(
            (failed.what.as_str(), failed.verdict, failed.layer),
            (what, verdict, layer)
        );
        assert_eq!((failed.host.contact, failed.candidate.contact), (host, candidate), "{what}");
        assert_eq!(failed.host.occurrence, slots[0]);
        assert_eq!(failed.candidate.occurrence, *slot);
        assert!(failed.detail.contains(words), "{what}: {}", failed.detail);
    }

    // A rail shares 2.00 A on V5 across its three sockets.
    let (rail, rail_slots) = placed(
        &mut session,
        &[
            "Rail", "Load A", "Load B", "Load C", "Load D", "Load E", "Load U",
        ],
    );
    let socket = "1 V5 supply current=2.00 A range=0..2.00; 2 GND return";
    let load = |draw: &str| format!("1 V5 supply{draw}; 2 GND return");
    let mut edits = Vec::new();
    for name in ["J1", "J2", "J3"] {
        edits.push(Edit::Connector(Change::Define(connector(
            rail[0],
            name,
            Gender::Socket,
            socket,
        ))));
    }
    for (design, draw) in rail[1..].iter().zip([
        " current=0.80 A range=0..0.80",
        " current=0.90 A range=0..0.90",
        " current=0.40 A range=0..0.40",
        " current=0.30 A range=0..0.30",
        " current=310 mA range=0..310",
        "",
    ]) {
        edits.push(Edit::Connector(Change::Define(connector(
            *design,
            "P1",
            Gender::Plug,
            &load(draw),
        ))));
    }
    for (occupant, host_connector) in [(rail_slots[1], "J1"), (rail_slots[2], "J2")] {
        edits.push(Edit::Connector(Change::Mate(Mating {
            occurrence: occupant,
            connector: "P1".to_owned(),
            host: rail_slots[0],
            host_connector: host_connector.to_owned(),
        })));
    }
    apply(&mut session, Edit::Batch(edits));
    let shared = Evidence {
        source: "synthetic rail".to_owned(),
        revision: 1,
    };
    let budget = |port: &str, typed: &str| Budget {
        design: rail[0],
        port: port.to_owned(),
        limit: connectors::parse_limits(typed, &shared)
            .expect("the budget reads")
            .remove(0),
    };

    // A budget of a quantity occupants do not add up, on a port no contact carries, or with no
    // range is refused, and nothing changes.
    let generation = session.generation();
    let why = refused(
        &session,
        Edit::Connector(Change::Budget(budget("V5", "voltage=5 V range=4.75..5.25"))),
    );
    assert!(why.contains("voltage is not a quantity occupants add up"), "{why}");
    let why = refused(
        &session,
        Edit::Connector(Change::Budget(budget("V9", "current=2.00 A range=0..2.00"))),
    );
    assert!(why.contains("no contact of the design's connectors carries V9"), "{why}");
    let mut unranged = budget("V5", "current=2.00 A range=0..2.00");
    unranged.limit.range = None;
    let why = refused(&session, Edit::Connector(Change::Budget(unranged)));
    assert!(why.contains("the budget on V5 states no range"), "{why}");
    let why = refused(
        &session,
        Edit::Connector(Change::RemoveBudget {
            design: rail[0],
            port: "V5".to_owned(),
            quantity: "power".to_owned(),
        }),
    );
    assert!(why.contains("shares no power budget on V5"), "{why}");
    assert_eq!(session.generation(), generation);

    let sources = apply(
        &mut session,
        Edit::Connector(Change::Budget(budget("V5", "current=2.00 A range=0..2.00"))),
    );
    assert_eq!(sources, vec![connectors::PATH.to_owned()]);
    let limit = "the shared current 2.00 A, range 0 to 2.00 A (synthetic rail, revision 1)";
    let checks = |session: &Session| {
        connectors::shared_budgets(session.scene(), &set(session), rail_slots[0])
            .expect("the rail is placed")
    };

    // A and B: 0.80 A + 0.90 A = 1.70 A, within 2.00 A.
    let two = checks(&session);
    assert_eq!(two.len(), 1);
    assert_eq!(two[0].verdict, Verdict::Met);
    assert_eq!(two[0].detail, format!("0.80 A + 0.90 A = 1.70 A of {limit}"));
    assert_eq!(
        two[0]
            .shares
            .iter()
            .map(|s| (s.occupant, s.host_connector.as_str(), s.contact))
            .collect::<Vec<_>>(),
        vec![(rail_slots[1], "J1", Some(1)), (rail_slots[2], "J2", Some(1))]
    );

    // C as well: 2.10 A, 0.10 A more than the rail shares, though each socket alone allows it.
    apply(
        &mut session,
        Edit::Connector(Change::Mate(Mating {
            occurrence: rail_slots[3],
            connector: "P1".to_owned(),
            host: rail_slots[0],
            host_connector: "J3".to_owned(),
        })),
    );
    let three = checks(&session);
    assert_eq!(three[0].verdict, Verdict::Violated);
    assert_eq!(
        three[0].detail,
        format!("0.80 A + 0.90 A + 0.40 A = 2.10 A, 0.10 A more than {limit}")
    );
    assert_eq!(three[0].total, Some(Decimal { mantissa: 210, scale: 2 }));

    // Trying D (0.30 A) in C's place adds D's draw, not C's: 2.00 A, met.
    let defined = set(&session);
    let doc = session.scene().clone();
    let rail_trial = |candidate| {
        connectors::trial(&doc, &defined, rail_slots[3], candidate).expect("a rail trial")
    };
    let budget_of = |trial: &connectors::Trial| {
        trial
            .conditions
            .iter()
            .find(|c| c.what == "shared current budget on V5")
            .expect("the shared budget is judged")
            .clone()
    };
    let with_d = budget_of(&rail_trial(rail_slots[4]));
    assert_eq!(with_d.verdict, Verdict::Met);
    assert_eq!(with_d.layer, physical);
    assert_eq!(
        with_d.detail,
        format!("0.80 A + 0.90 A + 0.30 A = 2.00 A of {limit}")
    );
    assert_eq!(
        (with_d.host.occurrence, with_d.host.connector.as_str(), with_d.host.contact),
        (rail_slots[0], "J3", Some(1))
    );
    assert_eq!(
        (with_d.candidate.occurrence, with_d.candidate.contact),
        (rail_slots[4], Some(1))
    );

    // E draws 310 mA, which is 0.310 A: 2.010 A, 0.010 A more.
    let with_e = budget_of(&rail_trial(rail_slots[5]));
    assert_eq!(with_e.verdict, Verdict::Violated);
    assert_eq!(
        with_e.detail,
        format!("0.80 A + 0.90 A + 0.310 A = 2.010 A, 0.010 A more than {limit}")
    );

    // U states no draw: the total is unknown, not zero.
    let with_u = budget_of(&rail_trial(rail_slots[6]));
    assert_eq!(with_u.verdict, Verdict::Unverified);
    assert_eq!(
        with_u.detail,
        format!(
            "0.80 A + 0.90 A + unknown: the total is unknown, not zero (its current on contact 1 \
             is not rated: the total is unknown, not zero) against {limit}"
        )
    );

    // Saved and reopened: the budget, the protocols and the terms travel, and answer the same.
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
    assert_eq!(json["budgets"][0]["port"], "V5");
    assert_eq!(json["budgets"][0]["limit"]["quantity"], "current");
    assert_eq!(json["budgets"][0]["limit"]["value"], "2.00");
    let carrier = json["connectors"]
        .as_array()
        .expect("connectors")
        .iter()
        .find(|c| c["name"] == "J1" && c["design"] == designs[0].to_string())
        .expect("the carrier's J1");
    assert_eq!(carrier["contacts"][2]["protocol"]["name"], "i2c");
    assert_eq!(carrier["terms"]["offers"][1], "camera-frames");
    assert_eq!(carrier["terms"]["limits"][0]["unit"], "°C");
    let saved = set(&session);
    let budgets = checks(&session);
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(set(&reopened), saved);
    assert_eq!(checks(&reopened), budgets);
    let again = connectors::trial(reopened.scene(), &saved, slots[1], slots[2]).expect("a trial");
    assert_eq!(again.conditions, compatible.conditions);
}

/// 02-interfaces, line 8: `replacement_preview` with the three loads of the Record. A synthetic
/// rail limited to 2.00 A carries 0.80 A and 0.90 A loads together; a 0.40 A fan tried in place of
/// an idle occupant is 0.10 A short (0.80 + 0.90 + 0.40 = 2.10 A); with the fan's rating removed
/// the total is unverified, never zero. The rename and the redrawn symbol are
/// `renaming_j1_keeps_the_contact_and_a_redrawn_j1_needs_explicit_rebinding` in `endpoints.rs`.
#[test]
fn replacement_preview() {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    let (designs, slots) = placed(
        &mut session,
        &["Rail", "Sense load", "Heater load", "Idle load", "Fan"],
    );
    let [rail, sense, heater, idle, fan] = <[SlotId; 5]>::try_from(slots).expect("five");
    let socket = "1 V5 supply current=2.00 A range=0..2.00; 2 GND return";
    let mut edits = Vec::new();
    for name in ["J1", "J2", "J3"] {
        edits.push(Edit::Connector(Change::Define(connector(
            designs[0],
            name,
            Gender::Socket,
            socket,
        ))));
    }
    for (design, contacts) in designs[1..].iter().zip([
        "1 V5 supply current=0.80 A range=0..0.80; 2 GND return",
        "1 V5 supply current=0.90 A range=0..0.90; 2 GND return",
        "1 V5 unused; 2 GND return",
        "1 V5 supply current=0.40 A range=0..0.40; 2 GND return",
    ]) {
        edits.push(Edit::Connector(Change::Define(connector(
            *design,
            "P1",
            Gender::Plug,
            contacts,
        ))));
    }
    for (occupant, host_connector) in [(sense, "J1"), (heater, "J2"), (idle, "J3")] {
        edits.push(Edit::Connector(Change::Mate(Mating {
            occurrence: occupant,
            connector: "P1".to_owned(),
            host: rail,
            host_connector: host_connector.to_owned(),
        })));
    }
    edits.push(Edit::Connector(Change::Budget(Budget {
        design: designs[0],
        port: "V5".to_owned(),
        limit: connectors::parse_limits(
            "current=2.00 A range=0..2.00",
            &Evidence {
                source: "synthetic rail".to_owned(),
                revision: 1,
            },
        )
        .expect("the budget reads")
        .remove(0),
    })));
    apply(&mut session, Edit::Batch(edits));
    let limit = "the shared current 2.00 A, range 0 to 2.00 A (synthetic rail, revision 1)";

    // 0.80 A and 0.90 A together, the idle occupant drawing nothing: 1.70 A of 2.00 A.
    let now = connectors::shared_budgets(session.scene(), &set(&session), rail).expect("placed");
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].verdict, Verdict::Met);
    assert_eq!(now[0].detail, format!("0.80 A + 0.90 A + 0 A = 1.70 A of {limit}"));

    // The fan in the idle occupant's place: 2.10 A, a 0.10 A shortfall, with both endpoints.
    let budget_condition = |session: &Session| {
        let trial = connectors::trial(session.scene(), &set(session), idle, fan).expect("a trial");
        let found = trial
            .conditions
            .iter()
            .find(|c| c.what == "shared current budget on V5")
            .expect("the shared budget is judged")
            .clone();
        (trial.counts(), found)
    };
    let (counts, short) = budget_condition(&session);
    assert_eq!(counts, (6, 1, 0), "only the shared budget fails");
    assert_eq!(short.verdict, Verdict::Violated);
    assert_eq!(
        short.detail,
        format!("0.80 A + 0.90 A + 0.40 A = 2.10 A, 0.10 A more than {limit}")
    );
    assert_eq!(
        (short.host.occurrence, short.host.connector.as_str(), short.host.contact),
        (rail, "J3", Some(1))
    );
    assert_eq!(
        (short.candidate.occurrence, short.candidate.connector.as_str(), short.candidate.contact),
        (fan, "P1", Some(1))
    );

    // The fan's rating removed: the total is unknown, not zero, and not a pass.
    apply(
        &mut session,
        Edit::Connector(Change::Define(connector(
            designs[4],
            "P1",
            Gender::Plug,
            "1 V5 supply; 2 GND return",
        ))),
    );
    let (counts, unknown) = budget_condition(&session);
    assert_eq!(counts, (5, 0, 2), "its own contact and the shared total are unverified");
    assert_eq!(unknown.verdict, Verdict::Unverified);
    assert_eq!(
        unknown.detail,
        format!(
            "0.80 A + 0.90 A + unknown: the total is unknown, not zero (its current on contact 1 \
             is not rated: the total is unknown, not zero) against {limit}"
        )
    );
}

/// 02-interfaces, line 17: "Offer a comparison at the selected slot. List the conditions met,
/// violated and still unverified. Highlight both endpoints of a mismatch and identify the
/// dependent functions lost. Model an adapter as another part with its own space, mass, losses,
/// delay and failure modes."
///
/// A carrier on a base hosts a camera. Three carriers are tried in its place: each one's own fit
/// to the base is met, and the camera plugged into it is compared with the candidate as its new
/// host. A 12 Mbit/s stream takes the camera's FRAMES (24 Mbit/s); 0.20 A for a 0.30 A camera,
/// and a carrier with no J2 at all, take all of it. Then a head is tried through a riser adapter
/// with its own envelope, mass, a 0.20 to 0.30 V drop, 0.020 A of its own, a 1 to 2 µs delay and
/// two failure modes: direct, the head allows 4.75 to 5.25 V against the bench's 4.95 to 5.05 V;
/// through the riser the bench must supply 5.05 to 5.45 V, so 4.95 V is below it and the head's
/// supply is lost. Kept as a proposal, saved and reopened.
#[test]
fn a_comparison_names_the_functions_lost_and_an_adapter_is_a_part() {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    let names = [
        "Base",
        "Carrier",
        "Camera",
        "Slow carrier",
        "Weak carrier",
        "Bare carrier",
        "Bench",
        "Old head",
        "New head",
        "Riser",
    ];
    let (designs, slots) = placed(&mut session, &names);
    let slot = |name: &str| slots[names.iter().position(|n| *n == name).expect("placed")];
    let design = |name: &str| designs[names.iter().position(|n| *n == name).expect("placed")];
    let define = |name: &str, connector_name: &str, gender: Gender, contacts: &str| {
        Edit::Connector(Change::Define(connector(
            design(name),
            connector_name,
            gender,
            contacts,
        )))
    };
    let mate = |occupant: &str, plug: &str, host: &str, socket: &str| {
        Edit::Connector(Change::Mate(Mating {
            occurrence: slot(occupant),
            connector: plug.to_owned(),
            host: slot(host),
            host_connector: socket.to_owned(),
        }))
    };
    let plug = "1 V5 supply current=0.50 A range=0..0.50; 2 GND return";
    let j2 = |current: &str, bandwidth: &str| {
        format!(
            "1 V5 supply current={current} A range=0..{current}; 2 GND return; 3 FRAMES \
             stream-out bandwidth={bandwidth} Mbit/s range=0..{bandwidth}; 4 SDA signal-out"
        )
    };
    apply(
        &mut session,
        Edit::Batch(vec![
            define(
                "Base",
                "J1",
                Gender::Socket,
                "1 V5 supply current=2.00 A range=0..2.00; 2 GND return",
            ),
            define("Carrier", "P1", Gender::Plug, plug),
            define("Carrier", "J2", Gender::Socket, &j2("0.40", "40")),
            define(
                "Camera",
                "P1",
                Gender::Plug,
                "1 V5 supply current=0.30 A range=0..0.30; 2 GND return; 3 FRAMES stream-in \
                 bandwidth=24 Mbit/s range=0..24; 4 SDA signal-in",
            ),
            define("Slow carrier", "P1", Gender::Plug, plug),
            define("Slow carrier", "J2", Gender::Socket, &j2("0.40", "12")),
            define("Weak carrier", "P1", Gender::Plug, plug),
            define("Weak carrier", "J2", Gender::Socket, &j2("0.20", "40")),
            define("Bare carrier", "P1", Gender::Plug, plug),
            mate("Carrier", "P1", "Base", "J1"),
            mate("Camera", "P1", "Carrier", "J2"),
        ]),
    );

    // The carrier itself compares as met; the camera plugged into it is compared with the
    // candidate as its new host, and loses what the candidate cannot give it.
    let doc = session.scene().clone();
    let defined = set(&session);
    let trial = |candidate: &str| {
        connectors::trial(&doc, &defined, slot("Carrier"), slot(candidate)).expect("a trial")
    };
    let camera_lost = |port: Option<&str>, because: &str| Lost {
        occurrence: slot("Camera"),
        connector: "P1".to_owned(),
        port: port.map(str::to_owned),
        verdict: Verdict::Violated,
        because: vec![because.to_owned()],
    };
    let slow = trial("Slow carrier");
    assert_eq!(slow.counts(), (14, 1, 0));
    let failed = slow.violated().next().expect("one violation");
    assert_eq!(failed.what, "occupant on J2: bandwidth on contact 3");
    assert_eq!(
        (failed.host.occurrence, failed.host.connector.as_str(), failed.host.contact),
        (slot("Slow carrier"), "J2", Some(3))
    );
    assert_eq!(
        (failed.candidate.occurrence, failed.candidate.contact),
        (slot("Camera"), Some(3))
    );
    assert!(failed.detail.contains("12 Mbit/s more"), "{}", failed.detail);
    assert_eq!(
        slow.lost,
        vec![camera_lost(Some("FRAMES"), "occupant on J2: bandwidth on contact 3")]
    );
    let name = |slot: SlotId| {
        names[slots.iter().position(|s| *s == slot).expect("a placement")].to_owned()
    };
    assert_eq!(
        slow.lost[0].describe(&name),
        "Camera P1 FRAMES (lost: occupant on J2: bandwidth on contact 3)"
    );
    // Its supply cannot carry the camera: all of the camera is lost.
    let weak = trial("Weak carrier");
    assert_eq!(weak.counts(), (14, 1, 0));
    assert_eq!(
        weak.lost,
        vec![camera_lost(None, "occupant on J2: current on contact 1")]
    );
    assert_eq!(
        weak.lost[0].describe(&name),
        "Camera P1 (all of it) (lost: occupant on J2: current on contact 1)"
    );
    // No J2: nothing to plug the camera into.
    let bare = trial("Bare carrier");
    assert_eq!(bare.counts(), (6, 1, 0));
    let missing = bare.violated().next().expect("one violation");
    assert_eq!(missing.what, "occupant on J2: connector");
    assert!(missing.detail.contains("has no connector J2"), "{}", missing.detail);
    assert_eq!(bare.lost, vec![camera_lost(None, "occupant on J2: connector")]);

    // The riser: two connectors, an envelope, and what it states as an adapter.
    let bench = "1 V5 supply current=1.00 A range=0..1.00 voltage=5.0 V range=4.95..5.05; 2 GND \
                 return; 3 CLK signal-out timing=10 µs range=10..10";
    let head = "1 V5 supply current=0.50 A range=0..0.50 voltage=5.0 V range=4.75..5.25; 2 GND \
                return; 3 CLK signal-in timing=10 µs range=5..20";
    apply(
        &mut session,
        Edit::Batch(vec![
            define("Bench", "J1", Gender::Socket, bench),
            define("Old head", "P1", Gender::Plug, head),
            define("New head", "P1", Gender::Plug, head),
            define("Riser", "P1", Gender::Plug, "1 V5 supply; 2 GND return; 3 CLK signal-in"),
            define("Riser", "J1", Gender::Socket, "1 V5 supply; 2 GND return; 3 CLK signal-out"),
            mate("Old head", "P1", "Bench", "J1"),
        ]),
    );
    let limits = |typed: &str| connectors::parse_limits(typed, &evidence()).expect("limits");
    let riser = Adapter {
        design: design("Riser"),
        host_side: "P1".to_owned(),
        candidate_side: "J1".to_owned(),
        mass: limits("mass=12 g range=11..13").remove(0),
        losses: limits("drop=0.30 V range=0.20..0.30 current=0.020 A range=0..0.020"),
        delay: limits("delay=2 µs range=1..2").pop(),
        failure_modes: vec!["contact wear".to_owned(), "open circuit when bent".to_owned()],
    };

    // An adapter is a part with its own space: refused until its envelope is described. A loss
    // it cannot state is refused by name. Nothing changes.
    let generation = session.generation();
    let why = refused(&session, Edit::Connector(Change::Adapter(riser.clone())));
    assert!(why.contains("describe its design's envelope first"), "{why}");
    let mut resisting = riser.clone();
    resisting.losses = limits("resistance=0.1 Ω range=0..0.1");
    let why = refused(&session, Edit::Connector(Change::Adapter(resisting)));
    assert!(why.contains("resistance is not a loss it can state"), "{why}");
    assert_eq!(session.generation(), generation);
    // A placement whose design is not an adapter cannot carry a candidate.
    let not_adapter = connectors::trial_through(
        session.scene(),
        &set(&session),
        slot("Old head"),
        slot("New head"),
        slot("Camera"),
    );
    assert!(
        matches!(&not_adapter, Err(Error::Refused(why)) if why.contains("is not an adapter")),
        "{not_adapter:?}"
    );

    apply(
        &mut session,
        Edit::Batch(vec![
            Edit::Connector(Change::Envelope(Envelope {
                design: design("Riser"),
                min: at([(-10, 3), (-10, 3), (0, 0)]),
                max: at([(10, 3), (10, 3), (8, 3)]),
                interior: Interior::Unknown,
                evidence: evidence(),
            })),
            Edit::Connector(Change::Adapter(riser.clone())),
        ]),
    );
    let defined = set(&session);
    assert_eq!(defined.adapter_of(design("Riser")), Some(&riser));
    assert_eq!(
        riser.describe(),
        "adapter P1 to J1 · mass 12 g, range 11 to 13 g (supplier datasheet 7a, revision 1) · \
         losses: drop 0.30 V, range 0.20 to 0.30 V (supplier datasheet 7a, revision 1); current \
         0.020 A, range 0 to 0.020 A (supplier datasheet 7a, revision 1) · delay: delay 2 µs, \
         range 1 to 2 µs (supplier datasheet 7a, revision 1) · failure modes: contact wear, open \
         circuit when bent"
    );

    // Direct, the new head fits the bench: nothing is lost.
    let doc = session.scene().clone();
    let direct =
        connectors::trial(&doc, &defined, slot("Old head"), slot("New head")).expect("a trial");
    assert_eq!(direct.counts(), (9, 0, 0));
    assert!(direct.lost.is_empty());

    // Through the riser: the bench meets the riser carrying the head, the riser's socket takes the
    // head as metal, and its failure modes stay unverified. Its drop takes the head's supply.
    let risen = connectors::trial_through(
        &doc,
        &defined,
        slot("Old head"),
        slot("New head"),
        slot("Riser"),
    )
    .expect("a trial through the riser");
    assert_eq!(risen.through, Some(slot("Riser")));
    let rows: Vec<(String, Verdict)> =
        risen.conditions.iter().map(|c| (c.what.clone(), c.verdict)).collect();
    let row = |what: &str, verdict| (what.to_owned(), verdict);
    assert_eq!(
        rows,
        vec![
            row("gender", Verdict::Met),
            row("keying", Verdict::Met),
            row("return", Verdict::Met),
            row("contact 1", Verdict::Met),
            row("contact 2", Verdict::Met),
            row("contact 3", Verdict::Met),
            row("current on contact 1", Verdict::Met),
            row("voltage on contact 1", Verdict::Violated),
            row("timing on contact 3", Verdict::Met),
            row("adapter J1: gender", Verdict::Met),
            row("adapter J1: keying", Verdict::Met),
            row("adapter J1: return", Verdict::Met),
            row("adapter J1: contact 1", Verdict::Met),
            row("adapter J1: contact 2", Verdict::Met),
            row("adapter J1: contact 3", Verdict::Met),
            row("adapter J1: current on contact 1", Verdict::Unverified),
            row("adapter failure modes", Verdict::Unverified),
        ]
    );
    assert_eq!(risen.counts(), (14, 1, 2));
    let detail = |what: &str| {
        risen
            .conditions
            .iter()
            .find(|c| c.what == what)
            .expect("judged")
            .detail
            .clone()
    };
    // 0.50 A and the riser's own 0.020 A: 0.520 A of 1.00 A.
    assert_eq!(
        detail("current on contact 1"),
        "the candidate draws current 0.520 A, range 0 to 0.520 A (supplier datasheet 7a through \
         the adapter's current (supplier datasheet 7a), revision 1) of current 1.00 A, range 0 to \
         1.00 A (supplier datasheet 7a, revision 1)"
    );
    // 4.75 V + 0.30 V = 5.05 V up to 5.25 V + 0.20 V = 5.45 V at the bench; it applies 4.95 V.
    let low = risen
        .conditions
        .iter()
        .find(|c| c.what == "voltage on contact 1")
        .expect("judged");
    assert!(
        low.detail.contains("below the candidate's voltage 5.30 V, range 5.05 to 5.45 V"),
        "{}",
        low.detail
    );
    assert_eq!(
        (low.host.occurrence, low.candidate.occurrence, low.candidate.connector.as_str()),
        (slot("Bench"), slot("Riser"), "P1")
    );
    assert!(detail("adapter failure modes").contains("contact wear, open circuit when bent"));
    let socket = "adapter J1: current on contact 1";
    assert!(detail(socket).contains("current 0.50 A"));
    assert!(detail(socket).contains("the host states no current there"));

    // A local rating resolves that uncertainty, independently of the drop at the host.
    let mut rated = defined.clone();
    let rating = rated.connectors.iter()
        .find(|c| c.design == doc.placements[&slot("Bench")].definition && c.name == "J1")
        .unwrap().contacts[0].limits.iter().find(|l| l.quantity == "current").unwrap().clone();
    let output = rated.connectors.iter_mut()
        .find(|c| c.design == doc.placements[&slot("Riser")].definition && c.name == "J1")
        .unwrap();
    output.contacts[0].limits.push(rating);
    let checked = connectors::trial_through(
        &doc, &rated, slot("Old head"), slot("New head"), slot("Riser"),
    ).expect("a rated output");
    assert_eq!(checked.counts(), (15, 1, 1));
    assert!(checked.conditions.iter().any(|c| c.what == socket && c.verdict == Verdict::Met));
    // What the riser carries is the head's: its supply, so all of it.
    assert_eq!(
        risen.lost,
        vec![Lost {
            occurrence: slot("New head"),
            connector: "P1".to_owned(),
            port: None,
            verdict: Verdict::Violated,
            because: vec!["voltage on contact 1".to_owned()],
        }]
    );

    // Kept as a proposal: the adapter and the lost functions travel and come back.
    apply(&mut session, Edit::Connector(Change::Propose(risen.proposal())));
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
    assert_eq!(json["adapters"][0]["host_side"], "P1");
    assert_eq!(json["adapters"][0]["failure_modes"][1], "open circuit when bent");
    let kept = json["proposals"]
        .as_array()
        .expect("proposals")
        .iter()
        .find(|p| p["through"] == slot("Riser").to_string())
        .expect("the proposal through the riser");
    assert_eq!(kept["lost"][0]["occurrence"], slot("New head").to_string());
    assert_eq!(kept["lost"][0]["verdict"], "violated");
    let saved = set(&session);
    drop(session);
    let mut archive = Archive::from_bytes(bytes).expect("a readable archive");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    assert_eq!(set(&reopened), saved);
    let again = connectors::trial_through(
        reopened.scene(),
        &saved,
        slot("Old head"),
        slot("New head"),
        slot("Riser"),
    )
    .expect("a trial");
    assert_eq!(again, risen);
}
