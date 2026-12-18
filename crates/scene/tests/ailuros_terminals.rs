//! Ailuros 02 and 05 on the model document: typed terminals and streams beside directed
//! signals, a required parameter with no default, the selection bound, mates with their frames,
//! tolerances and travel, harnesses, and the physical units installed at a placement.
//!
//! Every refusal is asserted by its exact words: the strings are the contract a person reads.

use std::collections::BTreeMap;

use lince_scene::doc::mount::{
    Attachment, Bounded, Envelope, Frame, Harness, HarnessEnd, Installation, Limits,
    MAX_HARNESS_ENDS, MAX_MATES, Mate, MateKind, Tolerance,
};
use lince_scene::doc::{
    Behavior, BehaviorModel, Coordinate, Decimal, Definition, DefinitionKind, Direction, DocError,
    DocOp, Document, Field, Interface, MAX_PORTS, MAX_SELECTIONS, Occurrence, Parameter,
    ParameterSpec, Placement, Port, PortKind, Pose, Provenance, SELECTIONS_CODEC_VERSION, Slot,
    TerminalKind, apply_all,
};
use lince_scene::ids::{ObjectId, PortId, RevisionId, SlotId};
use lince_scene::model::Text;

fn dec(mantissa: i128, scale: u8) -> Decimal {
    Decimal { mantissa, scale }
}

fn text(s: &str) -> Text {
    Text::from(s)
}

/// `n` fresh port ids, ascending: an interface holds its ports in id order.
fn port_ids(n: usize) -> Vec<PortId> {
    let mut ids: Vec<PortId> = (0..n).map(|_| PortId::generate()).collect();
    ids.sort();
    ids
}

/// `n` fresh slot ids, ascending.
fn slot_ids(n: usize) -> Vec<SlotId> {
    let mut ids: Vec<SlotId> = (0..n).map(|_| SlotId::generate()).collect();
    ids.sort();
    ids
}

fn definition(name: &str, kind: DefinitionKind, slots: BTreeMap<SlotId, Slot>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: text(name),
        kind,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

fn define(doc: &mut Document, key: RevisionId, definition: Definition) -> Result<(), DocError> {
    DocOp::Define { key, definition }.apply(doc).map(|_| ())
}

/// The head of 02: a supply input, a presence output, an electrical terminal pair, a rotation
/// terminal and a video stream.
fn head_interface() -> Interface {
    let ids = port_ids(6);
    Interface {
        revision: 1,
        ports: vec![
            Port::directed(
                ids[0],
                text("supply"),
                Direction::Input,
                text("supply available"),
            ),
            Port::directed(
                ids[1],
                text("presence"),
                Direction::Output,
                text("presence"),
            ),
            Port::terminal(
                ids[2],
                text("V+"),
                TerminalKind::Electrical,
                text("supply rail"),
            ),
            Port::terminal(
                ids[3],
                text("V-"),
                TerminalKind::Electrical,
                text("supply return"),
            ),
            Port::terminal(ids[4], text("shaft"), TerminalKind::Rotation, text("drive")),
            Port::stream(
                ids[5],
                text("video"),
                Direction::Output,
                text("lince.frame/1"),
                text("camera frames"),
            ),
        ],
    }
}

/// A terminal carries an across and a through quantity and has no direction; a signal keeps the
/// direction it always had; a stream names the format it carries.
#[test]
fn a_terminal_has_no_direction_and_names_its_quantities() {
    let interface = head_interface();
    let supply = &interface.ports[0];
    assert_eq!(supply.signal_direction(), Some(Direction::Input));
    assert_eq!(supply.terminal_kind(), None);
    assert_eq!(supply.kind, PortKind::Signal(Direction::Input));

    let positive = &interface.ports[2];
    assert_eq!(positive.signal_direction(), None, "a terminal goes no way");
    assert_eq!(positive.terminal_kind(), Some(TerminalKind::Electrical));
    assert_eq!(positive.quantities(), Some(("voltage", "current")));
    let shaft = &interface.ports[4];
    assert_eq!(shaft.quantities(), Some(("angle", "torque")));

    let video = &interface.ports[5];
    assert_eq!(
        video.stream_format().map(|f| f.to_string()),
        Some("lince.frame/1".to_string())
    );
    assert_eq!(video.signal_direction(), Some(Direction::Output));

    // Every domain answers with the quantities the solver's domains name.
    let quantities: Vec<(&str, &str)> = TerminalKind::ALL
        .into_iter()
        .map(|k| (k.across(), k.through()))
        .collect();
    assert_eq!(
        quantities,
        vec![
            ("voltage", "current"),
            ("temperature", "heat flow"),
            ("angle", "torque"),
            ("displacement", "force"),
            ("pressure", "flow"),
        ]
    );
}

/// An interface that mixes signals, terminals and streams is a valid device; a duplicate
/// terminal name, an empty stream format, a terminal that claims a direction and more than
/// [`MAX_PORTS`] ports are each refused, each with its own words.
#[test]
fn a_mixed_interface_validates_and_its_refusals_name_the_reason() {
    let mut doc = Document::new();
    let key = RevisionId::generate();
    define(
        &mut doc,
        key,
        definition(
            "Sensor head",
            DefinitionKind::Device {
                interface: head_interface(),
            },
            BTreeMap::new(),
        ),
    )
    .expect("a device of signals, terminals and streams");
    assert_eq!(doc.validate(), Ok(()));

    let mut named_twice = head_interface();
    named_twice.ports[3].name = text("V+");
    let mut no_format = head_interface();
    no_format.ports[5] = Port::stream(
        no_format.ports[5].id,
        text("video"),
        Direction::Output,
        text(""),
        text("camera frames"),
    );
    let mut directed_terminal = head_interface();
    directed_terminal.ports[2].direction = Direction::Output;
    let mut too_many = head_interface();
    too_many.ports = port_ids(MAX_PORTS + 1)
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            Port::directed(
                id,
                text(&format!("p{i}")),
                Direction::Input,
                text("a signal"),
            )
        })
        .collect();

    let cases = [
        (named_twice, "a terminal's name is its own in its interface"),
        (no_format, "a stream port names its format"),
        (directed_terminal, "a physical terminal has no direction"),
        (
            too_many,
            "a definition needs an identity, a name of 1 to 128 bytes and a valid kind",
        ),
    ];
    for (interface, why) in cases {
        let before = doc.clone();
        assert_eq!(
            define(
                &mut doc,
                RevisionId::generate(),
                definition(
                    "Sensor head",
                    DefinitionKind::Device { interface },
                    BTreeMap::new()
                ),
            ),
            Err(DocError::Invalid(why))
        );
        assert_eq!(doc, before, "a refused definition changes nothing");
    }
}

/// A device, a model of it and one placement; the model takes a defaulted parameter and a
/// required one.
struct Required {
    doc: Document,
    slot: SlotId,
    model: ObjectId,
    revision: RevisionId,
    spec: BehaviorModel,
}

fn required_fixture() -> Required {
    let mut doc = Document::new();
    let device_key = RevisionId::generate();
    let device = definition(
        "Drive pod",
        DefinitionKind::Device {
            interface: head_interface(),
        },
        BTreeMap::new(),
    );
    let device_object = device.part;
    define(&mut doc, device_key, device).expect("a device");

    let spec = BehaviorModel {
        device: device_object,
        interface: 1,
        domain: text("functional"),
        evaluator: text("lince.functional.drive"),
        version: 1,
        provenance: Provenance::Authored,
        parameters: vec![
            ParameterSpec::new(text("gear"), text("1"), dec(1, 0), dec(10, 0), dec(4, 0)),
            // No default: the builder must give the supply voltage before this model stands.
            ParameterSpec {
                name: text("supply"),
                unit: text("V"),
                min: dec(0, 0),
                max: dec(48, 0),
                default: None,
            },
        ],
    };
    let revision = RevisionId::generate();
    let model = definition(
        "Drive response",
        DefinitionKind::Behavior(Box::new(spec.clone())),
        BTreeMap::new(),
    );
    let object = model.part;
    define(&mut doc, revision, model).expect("a behavior model");

    let slot = SlotId::generate();
    DocOp::Place {
        slot,
        placement: Placement::new(device_key, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");
    Required {
        doc,
        slot,
        model: object,
        revision,
        spec,
    }
}

/// A parameter with no default is required: the model's defaults leave it out, a selection that
/// omits it is refused, the absence stays unresolved, and a selection that gives it is accepted.
#[test]
fn a_parameter_with_no_default_is_required_and_stays_unresolved() {
    let fixture = required_fixture();
    let mut doc = fixture.doc;
    let defaults = fixture.spec.defaults();
    assert_eq!(
        defaults
            .iter()
            .map(|p| p.name.to_string())
            .collect::<Vec<_>>(),
        vec!["gear".to_string()],
        "only the parameter that has a default"
    );
    assert_eq!(
        fixture
            .spec
            .required()
            .iter()
            .map(|p| p.name.to_string())
            .collect::<Vec<_>>(),
        vec!["supply".to_string()]
    );
    assert!(fixture.spec.parameters[1].required());

    let at = Occurrence::top(fixture.slot);
    let missing = Behavior {
        model: fixture.model,
        revision: fixture.revision,
        parameters: defaults.clone(),
    };
    assert_eq!(
        doc.selectable(&at, &missing),
        Err(DocError::Invalid(
            "a selection gives every parameter its model requires"
        ))
    );
    let select = DocOp::Select {
        slot: fixture.slot,
        path: Vec::new(),
        from: None,
        to: Some(missing.clone()),
    };
    assert_eq!(
        select.apply(&mut doc),
        Err(DocError::Invalid(
            "a selection gives every parameter its model requires"
        ))
    );
    assert_eq!(doc.behavior(&at), None, "nothing was selected");
    assert!(
        !missing.parameters.iter().any(|p| &*p.name == "supply"),
        "the missing value is absent, not zero"
    );

    // Given, in name order, it is accepted.
    let mut parameters = defaults;
    parameters.push(Parameter {
        name: text("supply"),
        value: dec(24, 0),
    });
    parameters.sort_by(|a, b| a.name.cmp(&b.name));
    let given = Behavior {
        parameters,
        ..missing
    };
    assert_eq!(doc.selectable(&at, &given), Ok(()));
    DocOp::Select {
        slot: fixture.slot,
        path: Vec::new(),
        from: None,
        to: Some(given.clone()),
    }
    .apply(&mut doc)
    .expect("selected");
    assert_eq!(doc.behavior(&at), Some(&given));
    assert_eq!(doc.validate(), Ok(()));
}

/// The 64th selection on one placement is accepted, the 65th is refused, and every choice
/// already made is preserved. The bound belongs to codec version 1.
#[test]
fn the_sixty_fifth_selection_is_refused_and_every_choice_is_kept() {
    assert_eq!(SELECTIONS_CODEC_VERSION, 1);
    let (mut doc, ids) = lince_scene::doc::sensor_devices();
    let slots = slot_ids(MAX_SELECTIONS + 1);
    let assembly = RevisionId::generate();
    let slot = SlotId::generate();
    define(
        &mut doc,
        assembly,
        definition(
            "Head rack",
            DefinitionKind::Part,
            slots
                .iter()
                .map(|id| {
                    (
                        *id,
                        Slot {
                            definition: ids.device,
                            pose: Pose::IDENTITY,
                            parent: None,
                        },
                    )
                })
                .collect(),
        ),
    )
    .expect("a rack of heads");
    DocOp::Place {
        slot,
        placement: Placement::new(assembly, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");

    let model = doc.definitions[&ids.presence]
        .behavior_model()
        .expect("a model")
        .clone();
    let choose = |path: Vec<SlotId>| DocOp::Select {
        slot,
        path,
        from: None,
        to: Some(Behavior {
            model: ids.presence_model,
            revision: ids.presence,
            parameters: model.defaults(),
        }),
    };
    for id in slots.iter().take(MAX_SELECTIONS) {
        choose(vec![*id]).apply(&mut doc).expect("selected");
    }
    assert_eq!(doc.placements[&slot].behaviors.len(), MAX_SELECTIONS);
    let before = doc.clone();
    assert_eq!(
        choose(vec![slots[MAX_SELECTIONS]]).apply(&mut doc),
        Err(DocError::Invalid(
            "a placement holds at most 64 behavior selections"
        ))
    );
    assert_eq!(doc, before, "every existing choice is preserved");
    assert_eq!(doc.validate(), Ok(()));
    // The 64th stands and reads back by its occurrence path.
    let last = Occurrence {
        placement: slot,
        path: vec![slots[MAX_SELECTIONS - 1]],
    };
    assert_eq!(doc.behavior(&last).map(|b| b.revision), Some(ids.presence));
}

/// An assembly of `n` identical pods, placed once: what a mate pairs.
fn pods(n: usize) -> (Document, SlotId, Vec<SlotId>) {
    let mut doc = Document::new();
    let pod = RevisionId::generate();
    define(
        &mut doc,
        pod,
        definition("Drive pod", DefinitionKind::Part, BTreeMap::new()),
    )
    .expect("a pod");
    let slots = slot_ids(n);
    let assembly = RevisionId::generate();
    define(
        &mut doc,
        assembly,
        definition(
            "Base",
            DefinitionKind::Part,
            slots
                .iter()
                .map(|id| {
                    (
                        *id,
                        Slot {
                            definition: pod,
                            pose: Pose::IDENTITY,
                            parent: None,
                        },
                    )
                })
                .collect(),
        ),
    )
    .expect("a base");
    let slot = SlotId::generate();
    DocOp::Place {
        slot,
        placement: Placement::new(assembly, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");
    (doc, slot, slots)
}

fn attachment(path: Vec<SlotId>, name: &str) -> Attachment {
    Attachment {
        path,
        frame: Frame {
            name: text(name),
            pose: Pose::IDENTITY,
        },
        envelope: None,
    }
}

fn revolute(a: Vec<SlotId>, b: Vec<SlotId>) -> Mate {
    Mate {
        a: attachment(a, "hinge"),
        b: attachment(b, "socket"),
        kind: MateKind::Revolute,
        tolerance: Tolerance {
            linear: dec(5, 5),
            angular: dec(1, 1),
        },
        limits: Limits {
            lower: dec(-90, 0),
            upper: dec(90, 0),
        },
        ratings: vec![Bounded {
            value: dec(120, 1),
            unit: text("N·m"),
            source: text("supplier datasheet 7a"),
            revision: 2,
        }],
    }
}

/// A mate keeps its paired frames, type, tolerances, travel and ratings through its op and its
/// inverse; a travel on a mate that is no joint, and a travel that runs backwards, are refused.
#[test]
fn a_mate_keeps_its_paired_frames_and_its_travel_is_checked() {
    let (mut doc, slot, slots) = pods(3);
    let mate = revolute(vec![slots[0]], vec![slots[1]]);
    let key = (&slots[0..1], &slots[1..2]);
    let op = DocOp::Mate {
        slot,
        from: None,
        to: Some(mate.clone()),
    };
    assert_eq!(op.writes(), vec![Field::Mate(slot)]);
    let before = doc.clone();
    let undo = op.apply(&mut doc).expect("mated");
    assert_eq!(undo, op.inverse());
    let held = doc.placements[&slot].mate_of(key).expect("the mate");
    assert_eq!(held, &mate);
    assert_eq!(held.a.frame.name.to_string(), "hinge");
    assert_eq!(held.kind.travel_unit(), Some("degrees"));
    assert_eq!(held.ratings[0].unit.to_string(), "N·m");
    assert!(!held.fit_open(), "both sides are modelled or unclaimed");
    assert_eq!(doc.validate(), Ok(()));

    // A revolute mate's limits are enforced as exact decimals.
    assert!(held.limits.holds(dec(45, 0)));
    assert!(held.limits.holds(dec(-900, 1)));
    assert!(!held.limits.holds(dec(120, 0)));
    assert!(!held.limits.empty());

    undo.apply(&mut doc).expect("released");
    assert_eq!(doc, before, "the inverse restores the placement");

    let fixed = Mate {
        kind: MateKind::Fixed,
        ..revolute(vec![slots[0]], vec![slots[1]])
    };
    let backwards = Mate {
        limits: Limits {
            lower: dec(90, 0),
            upper: dec(-90, 0),
        },
        ..revolute(vec![slots[0]], vec![slots[1]])
    };
    let same = Mate {
        b: attachment(vec![slots[0]], "socket"),
        ..revolute(vec![slots[0]], vec![slots[1]])
    };
    let elsewhere = Mate {
        b: attachment(vec![SlotId::generate()], "socket"),
        ..revolute(vec![slots[0]], vec![slots[1]])
    };
    let cases = [
        (fixed, "only a joint mate names the travel it permits"),
        (
            backwards,
            "a mate's travel runs from its lower bound to its upper",
        ),
        (same, "a mate pairs two different occurrences"),
        (
            elsewhere,
            "a mate names two occurrences below its placement",
        ),
    ];
    for (mate, why) in cases {
        assert_eq!(
            DocOp::Mate {
                slot,
                from: None,
                to: Some(mate),
            }
            .apply(&mut doc),
            Err(DocError::Invalid(why))
        );
        assert_eq!(doc, before);
    }
}

/// A mate against a measured envelope is allowed, and leaves the fit claim open: a purchased
/// module may expose its outside while its interior stays unknown.
#[test]
fn a_mate_against_a_measured_envelope_leaves_the_fit_claim_open() {
    let (mut doc, slot, slots) = pods(2);
    let measured = Envelope::Measured {
        min: [dec(0, 0), dec(0, 0), dec(0, 0)],
        max: [dec(40, 3), dec(20, 3), dec(10, 3)],
        source: text("supplier drawing 4b"),
    };
    let modelled = Envelope::Modelled(doc.placements[&slot].definition);
    let mate = Mate {
        a: Attachment {
            envelope: Some(modelled),
            ..attachment(vec![slots[0]], "board-top")
        },
        b: Attachment {
            envelope: Some(measured.clone()),
            ..attachment(vec![slots[1]], "housing")
        },
        kind: MateKind::Fixed,
        tolerance: Tolerance::EXACT,
        limits: Limits::NONE,
        ratings: Vec::new(),
    };
    DocOp::Mate {
        slot,
        from: None,
        to: Some(mate.clone()),
    }
    .apply(&mut doc)
    .expect("a mate against a measured envelope is admitted");
    let held = doc.placements[&slot]
        .mate_of((&slots[0..1], &slots[1..2]))
        .expect("the mate");
    assert!(
        held.fit_open(),
        "a measured interval establishes neither clearance nor interference"
    );
    assert_eq!(
        held.b
            .envelope
            .as_ref()
            .and_then(Envelope::source)
            .map(|s| s.to_string()),
        Some("supplier drawing 4b".to_string())
    );
    assert_eq!(doc.validate(), Ok(()));

    // A box whose minimum exceeds its maximum is no measurement.
    let inverted = Mate {
        b: Attachment {
            envelope: Some(Envelope::Measured {
                min: [dec(40, 3), dec(0, 0), dec(0, 0)],
                max: [dec(0, 0), dec(20, 3), dec(10, 3)],
                source: text("supplier drawing 4b"),
            }),
            ..attachment(vec![slots[1]], "housing")
        },
        ..mate.clone()
    };
    assert_eq!(
        DocOp::Mate {
            slot,
            from: Some(mate),
            to: Some(inverted),
        }
        .apply(&mut doc),
        Err(DocError::Invalid(
            "a measured envelope names its source and a box its minimum does not exceed"
        ))
    );
}

/// A placement holds [`MAX_MATES`] mates; the one over is refused and every mate already made is
/// kept.
#[test]
fn the_mate_after_the_last_is_refused() {
    let (mut doc, slot, slots) = pods(12);
    let mut pairs = Vec::new();
    'outer: for (i, a) in slots.iter().enumerate() {
        for b in slots.iter().skip(i + 1) {
            pairs.push((*a, *b));
            if pairs.len() > MAX_MATES {
                break 'outer;
            }
        }
    }
    assert_eq!(pairs.len(), MAX_MATES + 1);
    for (a, b) in pairs.iter().take(MAX_MATES) {
        DocOp::Mate {
            slot,
            from: None,
            to: Some(revolute(vec![*a], vec![*b])),
        }
        .apply(&mut doc)
        .expect("mated");
    }
    assert_eq!(doc.placements[&slot].mates.len(), MAX_MATES);
    let before = doc.clone();
    let (a, b) = pairs[MAX_MATES];
    assert_eq!(
        DocOp::Mate {
            slot,
            from: None,
            to: Some(revolute(vec![a], vec![b])),
        }
        .apply(&mut doc),
        Err(DocError::Invalid("a placement holds at most 64 mates"))
    );
    assert_eq!(doc, before, "every mate already made is kept");
    assert_eq!(doc.validate(), Ok(()));
}

/// A harness carries its conductors from contact to contact, with its length, its shield and its
/// rating; an empty one, one over the bound and a conductor that joins a contact to itself are
/// refused.
#[test]
fn a_harness_joins_contacts_and_its_bounds_hold() {
    let (mut doc, slot, slots) = pods(2);
    let end = |path: Vec<SlotId>, cavity: &str| HarnessEnd {
        path,
        port: PortId::generate(),
        cavity: text(cavity),
    };
    let harness = Harness {
        ends: vec![
            [end(vec![slots[0]], "A1"), end(vec![slots[1]], "B1")],
            [end(vec![slots[0]], "A2"), end(vec![slots[1]], "B2")],
        ],
        length: dec(1250, 3),
        shield: true,
        rating: Some(Bounded {
            value: dec(200, 2),
            unit: text("A"),
            source: text("supplier datasheet 7a"),
            revision: 1,
        }),
    };
    let op = DocOp::Harness {
        slot,
        from: None,
        to: Some(harness.clone()),
    };
    assert_eq!(op.writes(), vec![Field::Harness(slot)]);
    let before = doc.clone();
    let undo = op.apply(&mut doc).expect("a harness");
    assert_eq!(doc.placements[&slot].harness.as_ref(), Some(&harness));
    assert_eq!(doc.validate(), Ok(()));
    undo.apply(&mut doc).expect("taken away");
    assert_eq!(doc, before);

    let contact = end(vec![slots[0]], "A1");
    let doubled = Harness {
        ends: vec![[contact.clone(), contact]],
        ..harness.clone()
    };
    let empty = Harness {
        ends: Vec::new(),
        ..harness.clone()
    };
    let many = Harness {
        ends: (0..=MAX_HARNESS_ENDS)
            .map(|i| {
                [
                    end(vec![slots[0]], &format!("A{i}")),
                    end(vec![slots[1]], &format!("B{i}")),
                ]
            })
            .collect(),
        ..harness
    };
    let cases = [
        (doubled, "a conductor joins two different contacts"),
        (empty, "a harness holds 1 to 256 conductors"),
        (many, "a harness holds 1 to 256 conductors"),
    ];
    for (harness, why) in cases {
        assert_eq!(
            DocOp::Harness {
                slot,
                from: None,
                to: Some(harness),
            }
            .apply(&mut doc),
            Err(DocError::Invalid(why))
        );
        assert_eq!(doc, before);
    }
}

/// Two identical pods share a design and keep separate installations; a unit fitted in two
/// places at once is refused; moving it ends the previous interval and keeps its history; and
/// cloning the design creates no physical stock.
#[test]
fn a_unit_is_installed_in_one_place_at_a_time_and_moving_it_keeps_its_history() {
    let mut doc = Document::new();
    let design = RevisionId::generate();
    let pod = definition("Drive pod", DefinitionKind::Part, BTreeMap::new());
    let object = pod.part;
    define(&mut doc, design, pod).expect("a design");
    let (left, right) = (SlotId::generate(), SlotId::generate());
    for slot in [left, right] {
        DocOp::Place {
            slot,
            placement: Placement::new(design, Pose::IDENTITY),
        }
        .apply(&mut doc)
        .expect("placed");
    }
    let fitted = Installation {
        unit: text("PD-0001"),
        from: 100,
        to: None,
        calibration: Some(Pose::at([
            Coordinate::typed(dec(15, 4)),
            Coordinate::typed(dec(0, 0)),
            Coordinate::typed(dec(-3, 4)),
        ])),
    };
    let install = |slot: SlotId, from: Option<Installation>, to: Option<Installation>| {
        DocOp::Install { slot, from, to }
    };
    let op = install(left, None, Some(fitted.clone()));
    assert_eq!(op.writes(), vec![Field::Installation(left)]);
    op.apply(&mut doc).expect("fitted on the left");
    assert_eq!(doc.installed_at("PD-0001"), Some(left));
    assert_eq!(doc.validate(), Ok(()));

    // The same unit cannot also be fitted on the right.
    let before = doc.clone();
    let elsewhere = Installation {
        from: 200,
        ..fitted.clone()
    };
    assert_eq!(
        install(right, None, Some(elsewhere.clone())).apply(&mut doc),
        Err(DocError::Invalid(
            "a physical unit is installed in one place at a time"
        ))
    );
    assert_eq!(doc, before);

    // Moving it: the interval where it was ends, and a new one begins. Both in one edit.
    let ended = fitted.ended(200);
    let move_it = [
        install(left, Some(fitted.clone()), Some(ended.clone())),
        install(right, None, Some(elsewhere.clone())),
    ];
    let undo = apply_all(&mut doc, &move_it).expect("moved");
    assert_eq!(doc.installed_at("PD-0001"), Some(right));
    let history = doc.placements[&left]
        .installation
        .as_ref()
        .expect("its history stands");
    assert_eq!(history.from, 100, "the interval keeps when it began");
    assert_eq!(history.to, Some(200), "and when it ended");
    assert_eq!(history.calibration, fitted.calibration);
    assert!(!history.active());
    assert_eq!(doc.placements[&left].installed(), None);
    assert_eq!(doc.validate(), Ok(()));

    // Fitting it on the right before ending the left interval is refused, and the edit as a
    // whole leaves the document as it was.
    apply_all(&mut doc, &undo).expect("undone");
    assert_eq!(doc, before);
    let wrong_order = [
        install(right, None, Some(elsewhere)),
        install(left, Some(fitted), Some(ended)),
    ];
    assert_eq!(
        apply_all(&mut doc, &wrong_order).map(|_| ()),
        Err((
            0,
            DocError::Invalid("a physical unit is installed in one place at a time")
        ))
    );
    assert_eq!(doc, before);

    // Cloning the design creates no physical stock.
    let clone = RevisionId::generate();
    let mut copy = definition("Drive pod", DefinitionKind::Part, BTreeMap::new());
    copy.part = object;
    define(&mut doc, clone, copy).expect("a second revision of the same design");
    let spare = SlotId::generate();
    DocOp::Place {
        slot: spare,
        placement: Placement::new(clone, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");
    assert_eq!(doc.placements[&spare].installation, None);
    assert_eq!(doc.installed_at("PD-0001"), Some(left));
    assert_eq!(doc.validate(), Ok(()));

    // An installation that ends before it began, and one with no unit, are refused.
    let cases = [
        (
            Installation {
                unit: text("PD-0002"),
                from: 300,
                to: Some(299),
                calibration: None,
            },
            "an installation ends no earlier than it began",
        ),
        (
            Installation {
                unit: text(""),
                from: 300,
                to: None,
                calibration: None,
            },
            "an installation names its unit and the instant it began",
        ),
    ];
    for (installation, why) in cases {
        assert_eq!(
            install(spare, None, Some(installation)).apply(&mut doc),
            Err(DocError::Invalid(why))
        );
    }
}

/// Fidelity's `detail_scope` on the model document itself: 256 placements of one shared lamp
/// with no descriptor of their own (each inherits its definition's default), one explicit
/// exception, two lamps under one fixture chosen apart, and on one placement the 64th override
/// accepted, the last one replaced, and the 65th refused with every existing choice preserved.
/// Codec version 1 is the only one; a later codec that raises the bound tests both.
#[test]
fn detail_scope() {
    assert_eq!(SELECTIONS_CODEC_VERSION, 1);
    let (mut doc, ids) = lince_scene::doc::sensor_devices();
    let chosen = |doc: &Document, model, revision: RevisionId| Behavior {
        model,
        revision,
        parameters: doc.definitions[&revision]
            .behavior_model()
            .expect("a model")
            .defaults(),
    };
    let timed = chosen(&doc, ids.timed_model, ids.timed);
    let presence = chosen(&doc, ids.presence_model, ids.presence);
    let whole = |placement| Occurrence {
        placement,
        path: Vec::new(),
    };

    // 256 placements of the one lamp definition, none holding a selection.
    let lamps = slot_ids(256);
    for slot in &lamps {
        DocOp::Place {
            slot: *slot,
            placement: Placement::new(ids.device, Pose::IDENTITY),
        }
        .apply(&mut doc)
        .expect("placed");
    }
    // One explicit exception on lamp 7.
    DocOp::Select {
        slot: lamps[7],
        path: Vec::new(),
        from: None,
        to: Some(timed.clone()),
    }
    .apply(&mut doc)
    .expect("the exception");
    for (index, slot) in lamps.iter().enumerate() {
        let held = doc.placements[slot].behaviors.len();
        if index == 7 {
            assert_eq!(held, 1);
            assert_eq!(doc.behavior(&whole(*slot)), Some(&timed));
        } else {
            assert_eq!(held, 0, "lamp {index} carries no descriptor of its own");
            assert_eq!(doc.behavior(&whole(*slot)), None, "lamp {index} inherits");
        }
    }

    // Two lamps under one fixture, chosen apart.
    let pair = slot_ids(2);
    let fixture = RevisionId::generate();
    let lamp = |definition| Slot {
        definition,
        pose: Pose::IDENTITY,
        parent: None,
    };
    define(
        &mut doc,
        fixture,
        definition(
            "Fixture",
            DefinitionKind::Part,
            pair.iter().map(|id| (*id, lamp(ids.device))).collect(),
        ),
    )
    .expect("a fixture of two lamps");
    let hung = SlotId::generate();
    DocOp::Place {
        slot: hung,
        placement: Placement::new(fixture, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");
    DocOp::Select {
        slot: hung,
        path: vec![pair[0]],
        from: None,
        to: Some(presence.clone()),
    }
    .apply(&mut doc)
    .expect("the first lamp of the fixture");
    let under = |path| Occurrence {
        placement: hung,
        path,
    };
    assert_eq!(doc.behavior(&under(vec![pair[0]])), Some(&presence));
    assert_eq!(doc.behavior(&under(vec![pair[1]])), None, "its neighbour inherits");

    // One placement of 65 lamps: 64 overrides, the last replaced, the 65th refused.
    let rack = slot_ids(MAX_SELECTIONS + 1);
    let racked = RevisionId::generate();
    define(
        &mut doc,
        racked,
        definition(
            "Lamp rack",
            DefinitionKind::Part,
            rack.iter().map(|id| (*id, lamp(ids.device))).collect(),
        ),
    )
    .expect("a rack");
    let rack_slot = SlotId::generate();
    DocOp::Place {
        slot: rack_slot,
        placement: Placement::new(racked, Pose::IDENTITY),
    }
    .apply(&mut doc)
    .expect("placed");
    for id in rack.iter().take(MAX_SELECTIONS) {
        DocOp::Select {
            slot: rack_slot,
            path: vec![*id],
            from: None,
            to: Some(timed.clone()),
        }
        .apply(&mut doc)
        .expect("within the bound");
    }
    let last = vec![rack[MAX_SELECTIONS - 1]];
    DocOp::Select {
        slot: rack_slot,
        path: last.clone(),
        from: Some(timed.clone()),
        to: Some(presence.clone()),
    }
    .apply(&mut doc)
    .expect("the last supported override is replaced in place");
    assert_eq!(doc.placements[&rack_slot].behaviors.len(), MAX_SELECTIONS);
    let before = doc.clone();
    assert_eq!(
        DocOp::Select {
            slot: rack_slot,
            path: vec![rack[MAX_SELECTIONS]],
            from: None,
            to: Some(timed.clone()),
        }
        .apply(&mut doc),
        Err(DocError::Invalid(
            "a placement holds at most 64 behavior selections"
        ))
    );
    assert_eq!(doc, before, "every existing choice is preserved");
    assert_eq!(
        doc.behavior(&Occurrence {
            placement: rack_slot,
            path: last,
        }),
        Some(&presence)
    );
    assert_eq!(doc.behavior(&whole(lamps[7])), Some(&timed), "the exception stands");
    assert_eq!(doc.validate(), Ok(()));
}
