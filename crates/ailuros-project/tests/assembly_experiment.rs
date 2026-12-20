//! 17, "Generalize Laboratory's device ports and motor examples to the selected assembly …
//! Group connected physical terminals into solver nodes … Reject an open return. Keep closed
//! physical circuits legal while refusing instantaneous cycles of directed signals."
//!
//! A sense head is mated to a bench host through P1 and J1. Every expected answer is written
//! here from the ports and contacts the test types:
//! - whole: V5 and GND join as two electrical nodes, SENSE runs from the head to the host, and
//!   the experiment compiles with the head before the host;
//! - the host's socket lacks GND: the head's supply is joined and its return is not, an open
//!   return named at the head's GND;
//! - a command back from the host to the head closes an instantaneous signal cycle, refused.

use lince_ailuros_project::connectors::{
    self, Change, Connector, Evidence, Exact, Frame, Gender, Mating,
};
use lince_ailuros_project::session::{Edit, Seed, Session};
use lince_scene::doc::{
    Decimal, Definition, DefinitionKind, Direction, DocOp, Interface, Placement, Port, Pose,
    TerminalKind,
};
use lince_scene::ids::{ObjectId, PortId, RevisionId, SlotId};
use lince_scene::model::Text;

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


type Ports<'a> = Vec<(&'a str, Option<(Direction, &'a str)>, Option<TerminalKind>)>;

/// A host and a sense head, keyed, with J1 and P1 of the given contacts mated.
fn rig(host_ports: Ports<'_>, head_ports: Ports<'_>, j1: &str, p1: &str) -> Session {
    let (mut session, _) = Session::new_project("Rig", Seed::Sheet).expect("a project");
    let (host_design, head_design) = (RevisionId::generate(), RevisionId::generate());
    let (host, head) = (SlotId::generate(), SlotId::generate());
    apply(
        &mut session,
        Edit::Scene(vec![
            define(host_design, "Bench host", interface(host_ports)),
            define(head_design, "Sense head", interface(head_ports)),
            place(host, host_design, Some("host")),
            place(head, head_design, Some("head-test")),
        ]),
    );
    apply(
        &mut session,
        Edit::Batch(vec![
            Edit::Connector(Change::Define(connector(host_design, "J1", Gender::Socket, j1))),
            Edit::Connector(Change::Define(connector(head_design, "P1", Gender::Plug, p1))),
            Edit::Connector(Change::Mate(Mating {
                occurrence: head,
                connector: "P1".to_owned(),
                host,
                host_connector: "J1".to_owned(),
            })),
        ]),
    );
    session
}

#[test]
fn the_selected_assembly_compiles_into_nodes_and_refuses_an_open_return_and_a_signal_cycle() {
    let e = Some(TerminalKind::Electrical);
    let host = || -> Ports<'static> {
        vec![
            ("V5", None, e),
            ("GND", None, e),
            ("SENSE", Some((Direction::Input, "V")), None),
            ("CMD", Some((Direction::Output, "V")), None),
        ]
    };
    let head = || -> Ports<'static> {
        vec![
            ("V5", None, e),
            ("GND", None, e),
            ("SENSE", Some((Direction::Output, "V")), None),
            ("CMD", Some((Direction::Input, "V")), None),
        ]
    };

    // Whole: two electrical nodes and one signal, head before host.
    let whole = rig(
        host(),
        head(),
        "1 V5 supply; 2 GND return; 3 SENSE signal-in",
        "1 V5 supply; 2 GND return; 3 SENSE signal-out",
    )
    .assembly_experiment()
    .expect("the experiment builds");
    let names: Vec<&str> = whole.graph.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["head-test", "host"], "devices by key");
    assert_eq!(whole.graph.edges.len(), 3);
    assert!(whole.skipped.is_empty(), "{:?}", whole.skipped);
    let compiled = whole.compile().unwrap_or_else(|r| panic!("compiles: {r:?}"));
    assert_eq!(compiled.nodes.len(), 2, "V5 and GND, each one node");
    for node in &compiled.nodes {
        assert_eq!(node.ends.len(), 2);
    }
    let order: Vec<&str> = compiled
        .order
        .iter()
        .filter_map(|d| whole.graph.nodes.iter().find(|n| n.device == *d))
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(order, ["head-test", "host"]);
    assert!(whole.text().contains("2 physical node(s)"), "{}", whole.text());
    let signal = whole
        .graph
        .edges
        .iter()
        .find(|e| e.sample_ns == 0 && e.units == "V")
        .expect("the SENSE edge");
    let head_id = whole.graph.nodes[0].device;
    assert_eq!(signal.from.device, head_id, "the head writes SENSE");

    // The socket lacks GND: an open return at the head.
    let open = rig(
        host(),
        head(),
        "1 V5 supply; 2 NC unused; 3 SENSE signal-in",
        "1 V5 supply; 2 GND return; 3 SENSE signal-out",
    )
    .assembly_experiment()
    .expect("the experiment builds");
    assert!(open.skipped.iter().any(|s| s.contains("contact 2")), "{:?}", open.skipped);
    let refused = open.compile().expect_err("an open return");
    assert!(
        refused.iter().any(|r| matches!(r, lince_ailuros_project::coupled::Refusal::OpenReturn { node, .. }
            if node.iter().any(|n| n.contains("GND")))),
        "{refused:?}"
    );
    assert!(open.text().contains("open"), "{}", open.text());

    // A command back closes an instantaneous cycle of directed signals.
    let cycle = rig(
        host(),
        head(),
        "1 V5 supply; 2 GND return; 3 SENSE signal-in; 4 CMD signal-out",
        "1 V5 supply; 2 GND return; 3 SENSE signal-out; 4 CMD signal-in",
    )
    .assembly_experiment()
    .expect("the experiment builds");
    assert_eq!(cycle.graph.edges.len(), 4);
    let refused = cycle.compile().expect_err("a zero-delay signal cycle");
    assert!(
        refused.iter().any(|r| r.ends().iter().any(|end| end.contains("CMD") || end.contains("SENSE"))),
        "{refused:?}"
    );
    assert!(cycle.text().starts_with("refused, nothing runs"), "{}", cycle.text());
}
