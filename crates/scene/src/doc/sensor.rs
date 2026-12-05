//! The sensor device of fixture B42 with its two inert behavior models (stage 006).
//!
//! "Presence sensor" is a device published by a library document: it takes a supply-available
//! signal and a moving target, and gives a presence signal. Two behavior models describe it:
//! "Presence in volume" (a target inside a detection volume of a given range and field of view)
//! and "Timed trigger" (the same detection, with the output held for a time once triggered).
//! Both are authored specifications, written for the first revision of the sensor's interface,
//! and nothing runs them. The device is placed twice, a metre apart: the first occurrence
//! selects "Presence in volume", the second "Timed trigger", each with the model's defaults.

use std::collections::BTreeMap;

use super::{
    Behavior, BehaviorModel, Coordinate, Decimal, Definition, DefinitionKind, Direction, Document,
    Interface, ParameterSpec, Placement, Port, Pose, Provenance, Selection,
};
use crate::ids::{DocumentId, ObjectId, PortId, RevisionId, SlotId};
use crate::model::Text;

/// The identities of the sensor devices' document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SensorDevices {
    /// The library document that publishes the device and its models.
    pub library: DocumentId,
    /// The device's object and its revision here.
    pub sensor: ObjectId,
    pub device: RevisionId,
    /// The device's ports: supply, target, presence.
    pub ports: [PortId; 3],
    /// "Presence in volume": its object and its revision here.
    pub presence_model: ObjectId,
    pub presence: RevisionId,
    /// "Timed trigger": its object and its revision here.
    pub timed_model: ObjectId,
    pub timed: RevisionId,
    /// The two placements of the device.
    pub first: SlotId,
    pub second: SlotId,
}

fn decimal(mantissa: i128, scale: u8) -> Decimal {
    Decimal { mantissa, scale }
}

fn spec(name: &str, unit: &str, min: Decimal, max: Decimal, default: Decimal) -> ParameterSpec {
    ParameterSpec {
        name: Text::from(name),
        unit: Text::from(unit),
        min,
        max,
        default,
    }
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

/// "Presence in volume" at source version `version`, with a default range of `range` metres.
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
                default: range_default,
                ..range()
            },
        ],
    )
}

/// A new document holding the sensor device, its two models, and the device placed twice with a
/// different model selected on each occurrence; and its identities.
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
            .map(|(id, (name, direction, signal))| Port {
                id: *id,
                name: Text::from(name),
                direction,
                signal: Text::from(signal),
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

/// A newer revision of "Presence in volume" from the library (source version 2, a default range
/// of three metres), as an update of the source brings it: its key and its definition.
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
