use std::collections::BTreeMap;

use super::{
    Behavior, BehaviorModel, Coordinate, Decimal, Definition, DefinitionKind, Direction, Document,
    Interface, ParameterSpec, Placement, Port, Pose, Provenance, Selection,
};
use crate::ids::{DocumentId, ObjectId, PortId, RevisionId, SlotId};
use crate::model::Text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorDevices {
    pub library: DocumentId,
    pub sensor: ObjectId,
    pub device: RevisionId,
    pub ports: [PortId; 3],
    pub presence_model: ObjectId,
    pub presence: RevisionId,
    pub timed_model: ObjectId,
    pub timed: RevisionId,
    pub first: SlotId,
    pub second: SlotId,
}

fn decimal(mantissa: i128, scale: u8) -> Decimal {
    Decimal { mantissa, scale }
}

fn spec(name: &str, unit: &str, min: Decimal, max: Decimal, default: Decimal) -> ParameterSpec {
    ParameterSpec::new(Text::from(name), Text::from(unit), min, max, default)
}

fn range() -> ParameterSpec {
    spec("range", "m", decimal(1, 1), decimal(10, 0), decimal(25, 1))
}

fn definition(
    part: ObjectId,
    name: &str,
    kind: DefinitionKind,
    library: DocumentId,
    requires: Vec<RevisionId>,
) -> Definition {
    Definition {
        part,
        name: Text::from(name),
        kind,
        source: Some(library),
        requires,
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn model(
    device: ObjectId,
    evaluator: &str,
    version: u32,
    parameters: Vec<ParameterSpec>,
) -> BehaviorModel {
    BehaviorModel {
        device,
        interface: 1,
        domain: Text::from("functional"),
        evaluator: Text::from(evaluator),
        version,
        provenance: Provenance::Authored,
        parameters,
    }
}

fn presence(device: ObjectId, version: u32, range_default: Decimal) -> BehaviorModel {
    model(
        device,
        "lince.functional.presence-in-volume",
        version,
        vec![
            spec(
                "field of view",
                "°",
                decimal(1, 0),
                decimal(180, 0),
                decimal(90, 0),
            ),
            ParameterSpec {
                default: Some(range_default),
                ..range()
            },
        ],
    )
}

pub fn sensor_devices() -> (Document, SensorDevices) {
    let mut ports = [PortId::generate(), PortId::generate(), PortId::generate()];
    ports.sort();
    let mut models = [RevisionId::generate(), RevisionId::generate()];
    models.sort();
    let ids = SensorDevices {
        library: DocumentId::generate(),
        sensor: ObjectId::generate(),
        device: RevisionId::generate(),
        ports,
        presence_model: ObjectId::generate(),
        presence: models[0],
        timed_model: ObjectId::generate(),
        timed: models[1],
        first: SlotId::generate(),
        second: SlotId::generate(),
    };
    let names = [
        ("supply", Direction::Input, "supply available"),
        ("target", Direction::Input, "moving target"),
        ("presence", Direction::Output, "presence"),
    ];
    let interface = Interface {
        revision: 1,
        ports: ids
            .ports
            .iter()
            .zip(names)
            .map(|(id, (name, direction, signal))| {
                Port::directed(*id, Text::from(name), direction, Text::from(signal))
            })
            .collect(),
    };
    let presence = presence(ids.sensor, 1, decimal(25, 1));
    let timed = model(
        ids.sensor,
        "lince.functional.timed-trigger",
        1,
        vec![
            spec("hold", "s", decimal(0, 0), decimal(60, 0), decimal(5, 0)),
            range(),
        ],
    );
    let selections = [
        (
            ids.first,
            ids.presence_model,
            ids.presence,
            presence.defaults(),
        ),
        (ids.second, ids.timed_model, ids.timed, timed.defaults()),
    ];
    let mut doc = Document::new();
    doc.definitions.insert(
        ids.device,
        definition(
            ids.sensor,
            "Presence sensor",
            DefinitionKind::Device { interface },
            ids.library,
            models.to_vec(),
        ),
    );
    doc.definitions.insert(
        ids.presence,
        definition(
            ids.presence_model,
            "Presence in volume",
            DefinitionKind::Behavior(Box::new(presence)),
            ids.library,
            Vec::new(),
        ),
    );
    doc.definitions.insert(
        ids.timed,
        definition(
            ids.timed_model,
            "Timed trigger",
            DefinitionKind::Behavior(Box::new(timed)),
            ids.library,
            Vec::new(),
        ),
    );
    let zero = Coordinate::binary(0.0);
    for (i, (slot, model, revision, parameters)) in selections.into_iter().enumerate() {
        let x = Coordinate::typed(decimal(i as i128, 0));
        doc.placements.insert(
            slot,
            Placement {
                behaviors: vec![Selection {
                    path: Vec::new(),
                    behavior: Behavior {
                        model,
                        revision,
                        parameters,
                    },
                }],
                ..Placement::new(ids.device, Pose::at([x, zero, zero]))
            },
        );
    }
    (doc, ids)
}

pub fn updated_presence(ids: &SensorDevices) -> (RevisionId, Definition) {
    (
        RevisionId::generate(),
        definition(
            ids.presence_model,
            "Presence in volume",
            DefinitionKind::Behavior(Box::new(presence(ids.sensor, 2, decimal(3, 0)))),
            ids.library,
            Vec::new(),
        ),
    )
}
