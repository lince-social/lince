//! Ailuros 01, 02 and 05 in the model codec: typed terminals, streams, a required parameter with
//! no default, mates, harnesses and installations, with every legacy layout still read.
//!
//! The numbers are the contract: op tags 43, 44, 45 and 46; field tags 18, 19, 22 and 23;
//! placement flag bits 8, 9, 10 and 11; definition kinds 3 and 4 for what stage 006 could write
//! and 5 and 6 for what it could not. They are written here as literals, not as constants, so a renumbering fails
//! here.

use lince_journal::codec::{Codec, DecodeError, Writer, decode, encode};
use lince_journal::model::codec::Edit;
use lince_scene::doc::mount::{
    Attachment, Bounded, Envelope, Frame, Harness, HarnessEnd, Installation, Limits, Mate,
    MateKind, RatingReading, Service, Tolerance, Wear,
};
use lince_scene::doc::{
    Behavior, BehaviorModel, Decimal, Definition, DefinitionKind, Direction, DocOp, Document,
    Field, Interface, Override, Parameter, ParameterSpec, Placement, Port, PortKind, Pose,
    Provenance, TerminalKind,
};
use lince_scene::ids::{ObjectId, PortId, RecordId, RevisionId, SlotId};
use lince_scene::model::Text;

fn dec(mantissa: i128, scale: u8) -> Decimal {
    Decimal { mantissa, scale }
}

fn text(s: &str) -> Text {
    Text::from(s)
}

fn ports() -> Vec<PortId> {
    let mut ids = [PortId::generate(), PortId::generate(), PortId::generate()];
    ids.sort();
    ids.to_vec()
}

/// An interface of directed signals alone: what stage 006 could write.
fn signals(ids: &[PortId]) -> Interface {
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
        ],
    }
}

/// The same interface with a terminal and a stream added: what it could not.
fn typed(ids: &[PortId]) -> Interface {
    let mut interface = signals(ids);
    interface.ports.push(Port::terminal(
        ids[2],
        text("V+"),
        TerminalKind::Electrical,
        text("supply rail"),
    ));
    interface
}

fn model(device: ObjectId, default: Option<Decimal>) -> BehaviorModel {
    BehaviorModel {
        device,
        interface: 1,
        domain: text("functional"),
        evaluator: text("lince.functional.drive"),
        version: 1,
        provenance: Provenance::Authored,
        parameters: vec![ParameterSpec {
            name: text("supply"),
            unit: text("V"),
            min: dec(0, 0),
            max: dec(48, 0),
            default,
        }],
    }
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

fn mate() -> Mate {
    let (a, b) = (vec![SlotId::generate()], vec![SlotId::generate()]);
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    Mate {
        a: Attachment {
            envelope: Some(Envelope::Modelled(RevisionId::generate())),
            ..attachment(a, "hinge")
        },
        b: Attachment {
            envelope: Some(Envelope::Measured {
                min: [dec(0, 0), dec(-5, 3), dec(0, 0)],
                max: [dec(40, 3), dec(20, 3), dec(10, 3)],
                source: text("supplier drawing 4b"),
            }),
            ..attachment(b, "socket")
        },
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

fn harness() -> Harness {
    let end = |cavity: &str| HarnessEnd {
        path: vec![SlotId::generate()],
        port: PortId::generate(),
        cavity: text(cavity),
    };
    Harness {
        ends: vec![[end("A1"), end("B1")], [end("A2"), end("B2")]],
        length: dec(1250, 3),
        shield: true,
        rating: Some(Bounded {
            value: dec(200, 2),
            unit: text("A"),
            source: text("supplier datasheet 7a"),
            revision: 1,
        }),
    }
}

fn installation() -> Installation {
    Installation {
        unit: text("PD-0001"),
        from: 100,
        to: Some(200),
        calibration: Some(Pose::at([
            lince_scene::doc::Coordinate::typed(dec(1, 3)),
            lince_scene::doc::Coordinate::binary(0.0),
            lince_scene::doc::Coordinate::typed(dec(-25, 4)),
        ])),
    }
}

/// An earlier interval of another unit, one wear reading of each and one measured rating, negative
/// so a sign is carried.
fn service() -> Service {
    Service {
        earlier: vec![Installation {
            unit: text("PD-0000"),
            from: 10,
            to: Some(100),
            calibration: None,
        }],
        wear: vec![
            Wear {
                unit: text("PD-0000"),
                at: 90,
                quantity: text("running hours"),
                value: dec(1255, 1),
                symbol: text("h"),
            },
            Wear {
                unit: text("PD-0001"),
                at: 150,
                quantity: text("load cycles"),
                value: dec(3000, 0),
                symbol: text("cycles"),
            },
        ],
        ratings: vec![RatingReading {
            unit: text("PD-0001"),
            at: 160,
            quantity: text("temperature coefficient"),
            value: dec(-385, 5),
            symbol: text("1/K"),
            source: text("bench meter BM-2"),
        }],
    }
}

/// Every new type reads back exactly as it was written.
#[test]
fn every_new_type_reads_back() {
    for kind in TerminalKind::ALL {
        assert_eq!(decode::<TerminalKind>(&encode(&kind)), Ok(kind));
    }
    for kind in MateKind::ALL {
        assert_eq!(decode::<MateKind>(&encode(&kind)), Ok(kind));
    }
    let kinds = [
        PortKind::Signal(Direction::Input),
        PortKind::Terminal(TerminalKind::Hydraulic),
        PortKind::Stream {
            direction: Direction::Output,
            format: text("lince.frame/1"),
        },
    ];
    for kind in kinds {
        assert_eq!(decode::<PortKind>(&encode(&kind)), Ok(kind.clone()));
    }
    let ids = ports();
    let interface = typed(&ids);
    assert_eq!(
        decode::<Interface>(&encode(&interface)),
        Ok(interface.clone())
    );
    let mate = mate();
    assert_eq!(decode::<Mate>(&encode(&mate)), Ok(mate.clone()));
    assert_eq!(decode::<Attachment>(&encode(&mate.a)), Ok(mate.a.clone()));
    assert_eq!(
        decode::<Frame>(&encode(&mate.a.frame)),
        Ok(mate.a.frame.clone())
    );
    assert_eq!(
        decode::<Tolerance>(&encode(&mate.tolerance)),
        Ok(mate.tolerance)
    );
    assert_eq!(decode::<Limits>(&encode(&mate.limits)), Ok(mate.limits));
    assert_eq!(
        decode::<Bounded>(&encode(&mate.ratings[0])),
        Ok(mate.ratings[0].clone())
    );
    let envelope = mate.b.envelope.clone().expect("measured");
    assert_eq!(decode::<Envelope>(&encode(&envelope)), Ok(envelope));
    let harness = harness();
    assert_eq!(decode::<Harness>(&encode(&harness)), Ok(harness.clone()));
    assert_eq!(
        decode::<HarnessEnd>(&encode(&harness.ends[0][0])),
        Ok(harness.ends[0][0].clone())
    );
    for installation in [
        installation(),
        Installation {
            to: None,
            calibration: None,
            ..installation()
        },
    ] {
        assert_eq!(
            decode::<Installation>(&encode(&installation)),
            Ok(installation.clone())
        );
    }
    let service = service();
    assert_eq!(decode::<Service>(&encode(&service)), Ok(service.clone()));
    assert_eq!(
        decode::<Wear>(&encode(&service.wear[0])),
        Ok(service.wear[0].clone())
    );
    assert_eq!(
        decode::<RatingReading>(&encode(&service.ratings[0])),
        Ok(service.ratings[0].clone())
    );
    // A tag no version wrote is refused, never guessed.
    assert_eq!(
        decode::<MateKind>(&[9]),
        Err(DecodeError::Tag {
            what: "mate kind",
            tag: 9
        })
    );
    assert_eq!(
        decode::<PortKind>(&[4]),
        Err(DecodeError::Tag {
            what: "port kind",
            tag: 4
        })
    );
}

/// A device of signals alone and a model whose parameters all have a default keep stage 006's
/// definition kinds, 3 and 4; a device with a terminal takes 5 and a model with a required
/// parameter takes 6.
#[test]
fn a_typed_interface_takes_its_own_definition_kind() {
    let ids = ports();
    let device = ObjectId::generate();
    let cases = [
        (
            3u8,
            DefinitionKind::Device {
                interface: signals(&ids),
            },
        ),
        (
            5,
            DefinitionKind::Device {
                interface: typed(&ids),
            },
        ),
        (
            4,
            DefinitionKind::Behavior(Box::new(model(device, Some(dec(24, 0))))),
        ),
        (6, DefinitionKind::Behavior(Box::new(model(device, None)))),
    ];
    for (tag, kind) in cases {
        let bytes = encode(&kind);
        assert_eq!(bytes[0], tag, "{kind:?}");
        assert_eq!(decode::<DefinitionKind>(&bytes), Ok(kind));
    }
    // A kind tag this version does not know is an error, not a truncated definition: this is how
    // an older reader meets kinds 5 and 6, a rejected downgrade.
    assert_eq!(
        decode::<DefinitionKind>(&[7]),
        Err(DecodeError::Tag {
            what: "definition kind",
            tag: 7
        })
    );
}

/// An older store, built here at the legacy tags, decodes into the migrated form: every port a
/// `PortKind::Signal` of the direction it had, every parameter a `Some(default)`. Nothing is
/// lost, and writing it again keeps the same tag.
#[test]
fn an_older_store_decodes_into_the_migrated_form() {
    let ids = ports();
    // Definition kind 3: a device as stage 006 wrote it.
    let mut bytes = vec![3u8];
    let mut w = Writer { buf: &mut bytes };
    w.var(1);
    w.var(2);
    for (id, name, direction, signal) in [
        (ids[0], "supply", Direction::Input, "supply available"),
        (ids[1], "presence", Direction::Output, "presence"),
    ] {
        id.put(&mut w);
        w.text(name);
        direction.put(&mut w);
        w.text(signal);
    }
    let decoded = decode::<DefinitionKind>(&bytes).expect("stage 006's device");
    let DefinitionKind::Device { interface } = &decoded else {
        panic!("a device");
    };
    assert_eq!(interface.revision, 1);
    assert_eq!(
        interface.ports[0].kind,
        PortKind::Signal(Direction::Input),
        "the direction it had becomes its kind"
    );
    assert_eq!(interface.ports[1].kind, PortKind::Signal(Direction::Output));
    assert_eq!(
        interface.ports[0].signal_direction(),
        Some(Direction::Input)
    );
    assert_eq!(
        decoded,
        DefinitionKind::Device {
            interface: signals(&ids)
        }
    );
    assert_eq!(encode(&decoded), bytes, "written again byte for byte");

    // Definition kind 4: a behavior model as stage 006 wrote it, every parameter defaulted.
    let device = ObjectId::generate();
    let mut bytes = vec![4u8];
    let mut w = Writer { buf: &mut bytes };
    device.put(&mut w);
    w.var(1);
    w.text("functional");
    w.text("lince.functional.drive");
    w.var(1);
    Provenance::Authored.put(&mut w);
    w.var(1);
    w.text("supply");
    w.text("V");
    dec(0, 0).put(&mut w);
    dec(48, 0).put(&mut w);
    dec(24, 0).put(&mut w);
    let decoded = decode::<DefinitionKind>(&bytes).expect("stage 006's model");
    let DefinitionKind::Behavior(held) = &decoded else {
        panic!("a behavior model");
    };
    assert_eq!(
        held.parameters[0].default,
        Some(dec(24, 0)),
        "the default it had"
    );
    assert!(!held.parameters[0].required());
    assert_eq!(held.defaults().len(), 1, "a new selection gives it");
    assert_eq!(
        decoded,
        DefinitionKind::Behavior(Box::new(model(device, Some(dec(24, 0)))))
    );
    assert_eq!(encode(&decoded), bytes, "written again byte for byte");
}

/// The bytes of a placement as stage 005c wrote it: what every placement record starts with.
fn put_placement_v2(w: &mut Writer<'_>, p: &Placement) {
    p.definition.put(w);
    p.pose.put(w);
    w.put(&p.parent);
    w.put(&p.record);
    w.put(&p.overrides);
}

fn plain() -> Placement {
    Placement {
        record: Some(RecordId::generate()),
        overrides: Vec::<Override>::new(),
        ..Placement::new(RevisionId::generate(), Pose::IDENTITY)
    }
}

/// A placement record carrying each new field reads back; the bytes are the placement as stage
/// 005c wrote it, the flags, then the fields in ascending bit order.
#[test]
fn a_placement_record_carries_the_new_fields() {
    let base = plain();
    let cases: [(u64, Placement); 4] = [
        (
            1 << 8,
            Placement {
                mates: vec![mate()],
                ..base.clone()
            },
        ),
        (
            1 << 9,
            Placement {
                installation: Some(installation()),
                ..base.clone()
            },
        ),
        (
            1 << 10,
            Placement {
                harness: Some(harness()),
                ..base.clone()
            },
        ),
        (
            1 << 11,
            Placement {
                service: service(),
                ..base.clone()
            },
        ),
    ];
    for (flag, placement) in &cases {
        let mut expected = Vec::new();
        let mut w = Writer { buf: &mut expected };
        put_placement_v2(&mut w, placement);
        w.var(*flag);
        match *flag {
            f if f == 1 << 8 => w.put(&placement.mates),
            f if f == 1 << 9 => placement
                .installation
                .as_ref()
                .expect("installed")
                .put(&mut w),
            f if f == 1 << 10 => placement.harness.as_ref().expect("a harness").put(&mut w),
            _ => placement.service.put(&mut w),
        }
        assert_eq!(encode(placement), expected, "flag {flag}");
        assert_eq!(decode::<Placement>(&expected), Ok(placement.clone()));
    }

    // All four at once, and the placing and removing ops that carry them.
    let whole = Placement {
        mates: vec![mate()],
        installation: Some(installation()),
        harness: Some(harness()),
        service: service(),
        ..base.clone()
    };
    assert_eq!(decode::<Placement>(&encode(&whole)), Ok(whole.clone()));
    for (tag, op) in [
        (
            40u8,
            DocOp::Place {
                slot: SlotId::generate(),
                placement: whole.clone(),
            },
        ),
        (
            41,
            DocOp::Remove {
                slot: SlotId::generate(),
                was: whole.clone(),
            },
        ),
    ] {
        let bytes = encode(&op);
        assert_eq!(bytes[0], tag, "a placement record");
        assert_eq!(decode::<DocOp>(&bytes), Ok(op));
    }
    // A placement that holds none of them keeps stage 005c's tag and bytes.
    let bare = DocOp::Place {
        slot: SlotId::generate(),
        placement: base.clone(),
    };
    assert_eq!(encode(&bare)[0], 10, "stage 005c's layout");
    assert_eq!(decode::<DocOp>(&encode(&bare)), Ok(bare));

    // A bit this version does not know is refused; so is a bit naming an empty field.
    let mut bytes = Vec::new();
    let mut w = Writer { buf: &mut bytes };
    put_placement_v2(&mut w, &base);
    w.var(1 << 13);
    assert_eq!(
        decode::<Placement>(&bytes),
        Err(DecodeError::Tag {
            what: "placement field",
            tag: 13
        })
    );
    let mut bytes = Vec::new();
    let mut w = Writer { buf: &mut bytes };
    put_placement_v2(&mut w, &base);
    w.var(1 << 8);
    w.put(&Vec::<Mate>::new());
    assert_eq!(
        decode::<Placement>(&bytes),
        Err(DecodeError::Tag {
            what: "empty placement field",
            tag: 8
        })
    );
}

/// Every new op reads back under its own tag, and its inverse reads back exactly.
#[test]
fn every_new_op_reads_back_and_its_inverse_is_exact() {
    let slot = SlotId::generate();
    let mate = mate();
    let changed = Mate {
        kind: MateKind::Cylindrical,
        ..mate.clone()
    };
    let ops: [(u8, DocOp); 6] = [
        (
            43,
            DocOp::Mate {
                slot,
                from: None,
                to: Some(mate.clone()),
            },
        ),
        (
            43,
            DocOp::Mate {
                slot,
                from: Some(mate),
                to: Some(changed),
            },
        ),
        (
            44,
            DocOp::Install {
                slot,
                from: None,
                to: Some(installation()),
            },
        ),
        (
            45,
            DocOp::Harness {
                slot,
                from: Some(harness()),
                to: None,
            },
        ),
        (
            45,
            DocOp::Harness {
                slot,
                from: None,
                to: Some(harness()),
            },
        ),
        (
            46,
            DocOp::Service {
                slot,
                from: Service::default(),
                to: service(),
            },
        ),
    ];
    for (tag, op) in ops {
        let bytes = encode(&op);
        assert_eq!(bytes[0], tag);
        assert_eq!(decode::<DocOp>(&bytes), Ok(op.clone()));
        let inverse = op.inverse();
        assert_eq!(decode::<DocOp>(&encode(&inverse)), Ok(inverse.clone()));
        assert_eq!(inverse.inverse(), op, "the inverse of the inverse");
    }
    // The fields they write, under their own tags.
    for (tag, field) in [
        (18u8, Field::Mate(slot)),
        (19, Field::Installation(slot)),
        (22, Field::Harness(slot)),
        (23, Field::Service(slot)),
    ] {
        let bytes = encode(&field);
        assert_eq!(bytes[0], tag);
        assert_eq!(decode::<Field>(&bytes), Ok(field));
    }
    // A field tag this version does not know is refused.
    assert_eq!(
        decode::<Field>(&[25]),
        Err(DecodeError::Tag {
            what: "field",
            tag: 25
        })
    );
}

/// A history of old and new ops replays as one: a device of stage 006's layout, a placement of
/// stage 005c's, then a mate, an installation and a harness of this stage.
#[test]
fn a_mixed_old_and_new_history_replays() {
    let (fixture, ids) = lince_scene::doc::sensor_devices();
    let mut doc = Document {
        definitions: Default::default(),
        placements: Default::default(),
        ..fixture.clone()
    };
    let slot = SlotId::generate();
    let mut history = Vec::new();

    // Stage 005c's define (tag 8) of the device, whose interface is written at kind 3.
    for key in [ids.presence, ids.timed, ids.device] {
        history.push(DocOp::Define {
            key,
            definition: fixture.definitions[&key].clone(),
        });
    }
    // Stage 005c's place (tag 10): a placement that holds no optional field.
    history.push(DocOp::Place {
        slot,
        placement: Placement::new(ids.device, Pose::IDENTITY),
    });
    // This stage's selection of a model, then an installation of the unit fitted there.
    let model = fixture.definitions[&ids.presence]
        .behavior_model()
        .expect("a model")
        .clone();
    history.push(DocOp::Select {
        slot,
        path: Vec::new(),
        from: None,
        to: Some(Behavior {
            model: ids.presence_model,
            revision: ids.presence,
            parameters: model.defaults(),
        }),
    });
    history.push(DocOp::Install {
        slot,
        from: None,
        to: Some(Installation {
            to: None,
            ..installation()
        }),
    });

    // The whole history through the codec, op by op, then replayed.
    let mut replayed = Vec::new();
    for op in &history {
        let bytes = encode(op);
        replayed.push(decode::<DocOp>(&bytes).expect("reads back"));
    }
    assert_eq!(replayed, history);
    assert_eq!(encode(&history[3])[0], 10, "the placement keeps its tag");
    lince_scene::doc::apply_all(&mut doc, &replayed).expect("replays");
    assert_eq!(doc.validate(), Ok(()));
    assert_eq!(doc.installed_at("PD-0001"), Some(slot));
    assert_eq!(
        doc.definitions[&ids.device]
            .interface()
            .expect("a device")
            .ports[0]
            .kind,
        PortKind::Signal(Direction::Input)
    );

    // The same history inside one edit record reads back whole.
    let edit = Edit {
        request: text("ailuros-1"),
        actor: None,
        ops: history,
    };
    assert_eq!(decode::<Edit>(&encode(&edit)), Ok(edit));
}

/// A placement whose parameters are required and whose ports are typed keeps every value through
/// a whole document's op: nothing is filled in and nothing is dropped.
#[test]
fn a_required_parameter_survives_the_round_trip() {
    let device = ObjectId::generate();
    let required = model(device, None);
    let key = RevisionId::generate();
    let definition = Definition {
        part: ObjectId::generate(),
        name: text("Drive response"),
        kind: DefinitionKind::Behavior(Box::new(required.clone())),
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    };
    let op = DocOp::Define { key, definition };
    let back = decode::<DocOp>(&encode(&op)).expect("reads back");
    assert_eq!(back, op);
    let DocOp::Define { definition, .. } = &back else {
        panic!("a define");
    };
    let held = definition.behavior_model().expect("a model");
    assert_eq!(held.parameters[0].default, None, "still required");
    assert!(held.defaults().is_empty(), "no value is invented");
    assert_eq!(held.required().len(), 1);

    // A selection that gives it reads back with the value it was given.
    let selection = DocOp::Select {
        slot: SlotId::generate(),
        path: Vec::new(),
        from: None,
        to: Some(Behavior {
            model: ObjectId::generate(),
            revision: key,
            parameters: vec![Parameter {
                name: text("supply"),
                value: dec(24, 0),
            }],
        }),
    };
    assert_eq!(decode::<DocOp>(&encode(&selection)), Ok(selection));
}

/// Stage 02's placement key: flag bit 12 after bit 11's service, op tag 47 and field tag 24. A
/// placement written before it carries no bit 12 and reads back with no key.
#[test]
fn a_placement_key_takes_bit_12_op_47_and_field_24() {
    let base = plain();
    let keyed = Placement {
        key: Some(text("head-test")),
        ..base.clone()
    };
    let mut expected = Vec::new();
    let mut w = Writer { buf: &mut expected };
    put_placement_v2(&mut w, &keyed);
    w.var(1 << 12);
    w.text("head-test");
    assert_eq!(encode(&keyed), expected);
    assert_eq!(decode::<Placement>(&expected), Ok(keyed.clone()));

    // With service (bit 11) too, the key comes after it.
    let both = Placement {
        service: service(),
        ..keyed.clone()
    };
    let mut expected = Vec::new();
    let mut w = Writer { buf: &mut expected };
    put_placement_v2(&mut w, &both);
    w.var((1 << 11) | (1 << 12));
    both.service.put(&mut w);
    w.text("head-test");
    assert_eq!(encode(&both), expected);
    assert_eq!(decode::<Placement>(&expected), Ok(both));

    // An older placement, with no key, keeps stage 005c's bytes and reads back with none.
    let old = encode(&base);
    assert_eq!(decode::<Placement>(&old).map(|p| p.key), Ok(None));

    let slot = SlotId::generate();
    for op in [
        DocOp::Key {
            slot,
            from: None,
            to: Some(text("head-test")),
        },
        DocOp::Key {
            slot,
            from: Some(text("head-test")),
            to: Some(text("pod-2")),
        },
    ] {
        let bytes = encode(&op);
        assert_eq!(bytes[0], 47);
        assert_eq!(decode::<DocOp>(&bytes), Ok(op.clone()));
        let inverse = op.inverse();
        assert_eq!(decode::<DocOp>(&encode(&inverse)), Ok(inverse.clone()));
        assert_eq!(inverse.inverse(), op);
        assert_eq!(op.writes(), vec![Field::Key(slot)]);
    }
    let bytes = encode(&Field::Key(slot));
    assert_eq!(bytes[0], 24);
    assert_eq!(decode::<Field>(&bytes), Ok(Field::Key(slot)));
}
