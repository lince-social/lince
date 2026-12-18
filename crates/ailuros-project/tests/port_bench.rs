//! 02, "Describe the boundary of a module": the project's keyed occurrences stand on a
//! `lince_kernel::ports` bench in place of fixture B42, and a mated connector is expanded to its
//! individual contacts, each checked by the kernel between the two ports it carries.
//!
//! A host and a head are placed and keyed, and a third device is placed with no key. The head's
//! plug P1 is mated to the host's socket J1. Every expected answer is written here from the ports
//! and contacts the test types:
//! - contacts 1 and 2 join two electrical terminals, which carry no direction;
//! - contact 3 joins the head's SENSE output to the host's SENSE input, both in volts;
//! - contact 4 joins two inputs, which the kernel refuses, naming both;
//! - contact 5 is on the plug alone, so it is reported and checks nothing.

use lince_ailuros_project::connectors::{
    self, Change, Connector, Evidence, Exact, Frame, Gender, Mating,
};
use lince_ailuros_project::port_bench::Check;
use lince_ailuros_project::session::{Edit, Expectation, Seed, Session};
use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_scene::doc::{
    Decimal, Definition, DefinitionKind, Direction, DocOp, Interface, Placement, Port, Pose,
    TerminalKind,
};
use lince_scene::ids::{ObjectId, PortId, RevisionId, SlotId};
use lince_scene::model::Text;
use tempfile::tempdir;

/// Ports in id order, as the interface keeps them.
fn interface(ports: Vec<(&str, Option<(Direction, &str)>, Option<TerminalKind>)>) -> Interface {
    let mut ids: Vec<PortId> = ports.iter().map(|_| PortId::generate()).collect();
    ids.sort();
    Interface {
        revision: 1,
        ports: ports
            .into_iter()
            .zip(ids)
            .map(|((name, signal, terminal), id)| match (signal, terminal) {
                (Some((direction, unit)), _) => {
                    Port::directed(id, Text::from(name), direction, Text::from(unit))
                }
                (None, Some(kind)) => {
                    Port::terminal(id, Text::from(name), kind, Text::from(name))
                }
                (None, None) => unreachable!("every port is a signal or a terminal"),
            })
            .collect(),
    }
}

fn define(key: RevisionId, name: &str, interface: Interface) -> DocOp {
    DocOp::Define {
        key,
        definition: Definition {
            part: ObjectId::generate(),
            name: Text::from(name),
            kind: DefinitionKind::Device { interface },
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: Default::default(),
        },
    }
}

fn place(slot: SlotId, design: RevisionId, key: Option<&str>) -> DocOp {
    DocOp::Place {
        slot,
        placement: Placement {
            key: key.map(Text::from),
            ..Placement::new(design, Pose::IDENTITY)
        },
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
        mechanics: Default::default(),
        terms: Default::default(),
        frame: Frame {
            origin: [zero; 3],
            turn: [zero; 3],
        },
        contacts: connectors::parse_contacts(
            contacts,
            &Evidence {
                source: "drawing 4".to_owned(),
                revision: 1,
            },
        )
        .expect("the contacts read"),
    }
}

fn apply(session: &mut Session, edit: Edit) {
    let preview = session
        .preview(&edit)
        .unwrap_or_else(|why| panic!("the edit previews: {why}"));
    session.apply(preview).expect("the edit applies");
}

#[test]
fn project_occurrences_stand_on_the_bench_and_a_mating_is_checked_contact_by_contact() {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    let electrical = Some(TerminalKind::Electrical);
    let host_design = RevisionId::generate();
    let head_design = RevisionId::generate();
    let spare_design = RevisionId::generate();
    let (host, head, spare) = (SlotId::generate(), SlotId::generate(), SlotId::generate());
    apply(
        &mut session,
        Edit::Scene(vec![
            define(
                host_design,
                "Bench host",
                interface(vec![
                    ("V5", None, electrical),
                    ("GND", None, electrical),
                    ("SENSE", Some((Direction::Input, "V")), None),
                    ("FAULT", Some((Direction::Input, "fault")), None),
                ]),
            ),
            define(
                head_design,
                "Sense head",
                interface(vec![
                    ("V5", None, electrical),
                    ("GND", None, electrical),
                    ("SENSE", Some((Direction::Output, "V")), None),
                    ("FAULT", Some((Direction::Input, "fault")), None),
                    ("TEMP", None, Some(TerminalKind::Thermal)),
                ]),
            ),
            define(
                spare_design,
                "Spare head",
                interface(vec![("V5", None, electrical)]),
            ),
            place(host, host_design, Some("host")),
            place(head, head_design, Some("head-test")),
            place(spare, spare_design, None),
        ]),
    );
    apply(
        &mut session,
        Edit::Batch(vec![
            Edit::Connector(Change::Define(connector(
                host_design,
                "J1",
                Gender::Socket,
                "1 V5 supply; 2 GND return; 3 SENSE signal-in; 4 FAULT signal-in",
            ))),
            Edit::Connector(Change::Define(connector(
                head_design,
                "P1",
                Gender::Plug,
                "1 V5 supply; 2 GND return; 3 SENSE signal-out; 4 FAULT signal-in; 5 TEMP terminal",
            ))),
            Edit::Connector(Change::Mate(Mating {
                occurrence: head,
                connector: "P1".to_owned(),
                host,
                host_connector: "J1".to_owned(),
            })),
        ]),
    );

    let built = session.port_bench().expect("the project's bench builds");

    // The project's occurrences, by key, are the bench's devices; the unkeyed one is named.
    let names: Vec<String> = built.bench.devices().map(|(_, d)| d.name.clone()).collect();
    assert_eq!(names, vec!["head-test".to_owned(), "host".to_owned()]);
    assert_eq!(built.devices["host"], host);
    assert_eq!(built.devices["head-test"], head);
    assert_eq!(built.unkeyed.len(), 1);
    assert_eq!(built.unkeyed[0].slot, spare);
    assert_eq!(built.unkeyed[0].definition, "Spare head");

    // One mating, five contacts, each on its own.
    assert_eq!(built.matings.len(), 1);
    let pairs = &built.matings[0].contacts;
    assert_eq!(
        pairs.iter().map(|p| p.number).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    let side = |n: usize| (pairs[n].occurrence.as_deref(), pairs[n].host.as_deref());
    assert_eq!(side(0), (Some("head-test.V5"), Some("host.V5")));
    assert_eq!(side(4), (Some("head-test.TEMP"), None));

    // 1 and 2: two electrical terminals share a node; no direction is asked of them.
    for n in [0, 1] {
        match &pairs[n].check {
            Check::Joins { summary, .. } => {
                assert!(summary.contains("one electrical node"), "{summary}")
            }
            other => panic!("contact {} joins: {other:?}", pairs[n].number),
        }
    }
    // 3: the head writes SENSE, the host reads it, volts to volts.
    match &pairs[2].check {
        Check::Joins { summary, .. } => assert!(
            summary.starts_with("head-test.SENSE → host.SENSE"),
            "{summary}"
        ),
        other => panic!("contact 3 joins: {other:?}"),
    }
    // 4: two inputs; the kernel refuses and names both ends.
    match &pairs[3].check {
        Check::Refused { endpoints, .. } => {
            let mut endpoints = endpoints.clone();
            endpoints.sort();
            assert_eq!(
                endpoints,
                vec!["head-test.FAULT".to_owned(), "host.FAULT".to_owned()]
            );
        }
        other => panic!("contact 4 is refused: {other:?}"),
    }
    // 5: no partner, nothing checked or accepted.
    match &pairs[4].check {
        Check::Unchecked(why) => assert!(why.contains("J1 has no contact 5"), "{why}"),
        other => panic!("contact 5 is unchecked: {other:?}"),
    }
    assert!(!built.matings[0].joins());

    // Only the three allowed contacts are connected on the bench.
    assert_eq!(built.bench.connections().count(), 3);

    // Saved and reopened, the same occurrences and contacts stand on the bench.
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Rig.ailuros");
    session
        .save_revision(&destination, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt");
    let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    let again = reopened.port_bench().expect("the reopened bench builds");
    assert_eq!(again.matings, built.matings);
    assert_eq!(again.devices, built.devices);
}
