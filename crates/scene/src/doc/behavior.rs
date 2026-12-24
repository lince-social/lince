use std::cmp::Ordering;

use super::{
    Decimal, Definition, DefinitionKind, DocError, Document, MAX_SCALE, Placement, SlotPath,
    slot_at, valid_text,
};
use crate::ids::{ObjectId, PortId, RevisionId, SlotId};
use crate::model::Text;

use super::nest::Occurrence;

pub const MAX_PORTS: usize = 32;
pub const MAX_PARAMETERS: usize = 8;
pub const MAX_SELECTIONS: usize = 64;
pub const SELECTIONS_CODEC_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    Input,
    Output,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortKind {
    Signal(Direction),
    Terminal(TerminalKind),
    Stream { direction: Direction, format: Text },
}

impl PortKind {
    pub fn direction(&self) -> Direction {
        match self {
            PortKind::Signal(way) | PortKind::Stream { direction: way, .. } => *way,
            PortKind::Terminal(_) => Direction::Input,
        }
    }

    pub fn word(&self) -> &'static str {
        match self {
            PortKind::Signal(_) => "signal",
            PortKind::Terminal(_) => "terminal",
            PortKind::Stream { .. } => "stream",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TerminalKind {
    Electrical,
    Thermal,
    Rotation,
    Translation,
    Hydraulic,
}

impl TerminalKind {
    pub const ALL: [TerminalKind; 5] = [
        TerminalKind::Electrical,
        TerminalKind::Thermal,
        TerminalKind::Rotation,
        TerminalKind::Translation,
        TerminalKind::Hydraulic,
    ];

    pub fn across(self) -> &'static str {
        match self {
            TerminalKind::Electrical => "voltage",
            TerminalKind::Thermal => "temperature",
            TerminalKind::Rotation => "angle",
            TerminalKind::Translation => "displacement",
            TerminalKind::Hydraulic => "pressure",
        }
    }

    pub fn through(self) -> &'static str {
        match self {
            TerminalKind::Electrical => "current",
            TerminalKind::Thermal => "heat flow",
            TerminalKind::Rotation => "torque",
            TerminalKind::Translation => "force",
            TerminalKind::Hydraulic => "flow",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TerminalKind::Electrical => "electrical",
            TerminalKind::Thermal => "thermal",
            TerminalKind::Rotation => "rotation",
            TerminalKind::Translation => "translation",
            TerminalKind::Hydraulic => "hydraulic",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub id: PortId,
    pub name: Text,
    pub direction: Direction,
    pub signal: Text,
    pub kind: PortKind,
}

impl Port {
    pub fn directed(id: PortId, name: Text, direction: Direction, signal: Text) -> Port {
        Port {
            id,
            name,
            direction,
            signal,
            kind: PortKind::Signal(direction),
        }
    }

    pub fn terminal(id: PortId, name: Text, kind: TerminalKind, signal: Text) -> Port {
        Port {
            id,
            name,
            direction: Direction::Input,
            signal,
            kind: PortKind::Terminal(kind),
        }
    }

    pub fn stream(
        id: PortId,
        name: Text,
        direction: Direction,
        format: Text,
        signal: Text,
    ) -> Port {
        Port {
            id,
            name,
            direction,
            signal,
            kind: PortKind::Stream { direction, format },
        }
    }

    pub fn signal_direction(&self) -> Option<Direction> {
        match &self.kind {
            PortKind::Signal(way) | PortKind::Stream { direction: way, .. } => Some(*way),
            PortKind::Terminal(_) => None,
        }
    }

    pub fn terminal_kind(&self) -> Option<TerminalKind> {
        match self.kind {
            PortKind::Terminal(kind) => Some(kind),
            _ => None,
        }
    }

    pub fn quantities(&self) -> Option<(&'static str, &'static str)> {
        self.terminal_kind().map(|k| (k.across(), k.through()))
    }

    pub fn stream_format(&self) -> Option<&Text> {
        match &self.kind {
            PortKind::Stream { format, .. } => Some(format),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub revision: u32,
    pub ports: Vec<Port>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provenance {
    Authored,
    Imported,
    Calibrated,
    Reduced,
    Derived,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParameterSpec {
    pub name: Text,
    pub unit: Text,
    pub min: Decimal,
    pub max: Decimal,
    pub default: Option<Decimal>,
}

impl ParameterSpec {
    pub fn new(name: Text, unit: Text, min: Decimal, max: Decimal, default: Decimal) -> Self {
        ParameterSpec {
            name,
            unit,
            min,
            max,
            default: Some(default),
        }
    }

    pub fn required(&self) -> bool {
        self.default.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BehaviorModel {
    pub device: ObjectId,
    pub interface: u32,
    pub domain: Text,
    pub evaluator: Text,
    pub version: u32,
    pub provenance: Provenance,
    pub parameters: Vec<ParameterSpec>,
}

impl BehaviorModel {
    pub fn defaults(&self) -> Vec<Parameter> {
        self.parameters
            .iter()
            .filter_map(|p| {
                Some(Parameter {
                    name: p.name.clone(),
                    value: p.default?,
                })
            })
            .collect()
    }

    pub fn required(&self) -> Vec<&ParameterSpec> {
        self.parameters.iter().filter(|p| p.required()).collect()
    }

    pub fn parameter(&self, name: &str) -> Option<&ParameterSpec> {
        self.parameters.iter().find(|p| &*p.name == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub name: Text,
    pub value: Decimal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Behavior {
    pub model: ObjectId,
    pub revision: RevisionId,
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub path: SlotPath,
    pub behavior: Behavior,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unselected,
    Current,
    Stale { newer: RevisionId },
}

pub fn compare(a: Decimal, b: Decimal) -> Ordering {
    let scale = a.scale.max(b.scale);
    match (a.rescale(scale), b.rescale(scale)) {
        (Some(a), Some(b)) => a.mantissa.cmp(&b.mantissa),
        _ => a.to_f64().total_cmp(&b.to_f64()),
    }
}

impl Definition {
    pub fn interface(&self) -> Option<&Interface> {
        match &self.kind {
            DefinitionKind::Device { interface } => Some(interface),
            _ => None,
        }
    }

    pub fn behavior_model(&self) -> Option<&BehaviorModel> {
        match &self.kind {
            DefinitionKind::Behavior(model) => Some(&**model),
            _ => None,
        }
    }

    pub fn restricted(&self) -> bool {
        self.source.is_some() && self.local_only
    }
}

pub(super) fn check_interface(interface: &Interface) -> bool {
    interface.revision >= 1
        && interface.ports.len() <= MAX_PORTS
        && interface.ports.windows(2).all(|w| w[0].id < w[1].id)
        && interface
            .ports
            .iter()
            .all(|p| !p.id.is_nil() && valid_text(&p.name) && valid_text(&p.signal))
}

pub(super) fn check_ports(interface: &Interface) -> Result<(), DocError> {
    for port in &interface.ports {
        let terminal = matches!(port.kind, PortKind::Terminal(_));
        if port.direction != port.kind.direction() {
            return Err(DocError::Invalid(if terminal {
                "a physical terminal has no direction"
            } else {
                "a port's kind and its direction agree"
            }));
        }
        if let PortKind::Stream { format, .. } = &port.kind
            && !valid_text(format)
        {
            return Err(DocError::Invalid("a stream port names its format"));
        }
        if terminal
            && interface
                .ports
                .iter()
                .filter(|other| other.name == port.name)
                .count()
                > 1
        {
            return Err(DocError::Invalid(
                "a terminal's name is its own in its interface",
            ));
        }
    }
    Ok(())
}

fn valid_decimal(d: Decimal) -> bool {
    d.scale <= MAX_SCALE
}

pub(super) fn check_model(model: &BehaviorModel) -> bool {
    !model.device.is_nil()
        && model.interface >= 1
        && model.version >= 1
        && valid_text(&model.domain)
        && valid_text(&model.evaluator)
        && model.parameters.len() <= MAX_PARAMETERS
        && model.parameters.windows(2).all(|w| w[0].name < w[1].name)
        && model.parameters.iter().all(|p| {
            valid_text(&p.name)
                && valid_text(&p.unit)
                && [p.min, p.max].into_iter().all(valid_decimal)
                && compare(p.min, p.max) != Ordering::Greater
                && p.default.is_none_or(|d| {
                    valid_decimal(d)
                        && compare(p.min, d) != Ordering::Greater
                        && compare(d, p.max) != Ordering::Greater
                })
        })
}

fn shown(doc: &Document, placement: &Placement, path: &[SlotId]) -> Option<RevisionId> {
    if path.is_empty() {
        Some(placement.definition)
    } else {
        slot_at(doc, placement.definition, path).map(|s| s.definition)
    }
}

pub(super) fn check_selection(
    doc: &Document,
    placement: &Placement,
    path: &[SlotId],
    behavior: &Behavior,
) -> Result<(), DocError> {
    let device_key = shown(doc, placement, path).ok_or(DocError::Invalid(
        "a behavior selection names an occurrence below its placement",
    ))?;
    let device = doc
        .definitions
        .get(&device_key)
        .ok_or(DocError::Missing(device_key.pid()))?;
    let interface = device.interface().ok_or(DocError::Invalid(
        "only an occurrence of a device selects a behavior model",
    ))?;
    let held = doc
        .definitions
        .get(&behavior.revision)
        .ok_or(DocError::Missing(behavior.revision.pid()))?;
    let model = held.behavior_model().ok_or(DocError::Invalid(
        "a behavior selection names a behavior model revision",
    ))?;
    if held.part != behavior.model {
        return Err(DocError::Invalid(
            "a behavior selection names its model's own revision",
        ));
    }
    if model.device != device.part {
        return Err(DocError::Invalid(
            "the behavior model describes another device",
        ));
    }
    if model.interface != interface.revision {
        return Err(DocError::Invalid(
            "the behavior model was written for another revision of the device's interface",
        ));
    }
    if held.restricted() {
        return Err(DocError::Invalid(
            "a restricted behavior model cannot be selected",
        ));
    }
    if behavior.parameters.len() > MAX_PARAMETERS
        || behavior
            .parameters
            .windows(2)
            .any(|w| w[0].name >= w[1].name)
    {
        return Err(DocError::Invalid(
            "a selection gives at most eight parameters, in name order",
        ));
    }
    for p in &behavior.parameters {
        let spec = model.parameter(&p.name).ok_or(DocError::Invalid(
            "a selection gives only parameters its model takes",
        ))?;
        if !valid_decimal(p.value)
            || compare(p.value, spec.min) == Ordering::Less
            || compare(p.value, spec.max) == Ordering::Greater
        {
            return Err(DocError::Invalid("a parameter is within its model's range"));
        }
    }
    if model.required().into_iter().any(|spec| {
        !behavior
            .parameters
            .iter()
            .any(|given| given.name == spec.name)
    }) {
        return Err(DocError::Invalid(
            "a selection gives every parameter its model requires",
        ));
    }
    Ok(())
}

pub(super) fn check_selections(doc: &Document, placement: &Placement) -> Result<(), DocError> {
    if placement.behaviors.len() > MAX_SELECTIONS
        || placement
            .behaviors
            .windows(2)
            .any(|w| w[0].path >= w[1].path)
    {
        return Err(DocError::Invalid(
            "a placement holds at most 64 behavior selections, in path order",
        ));
    }
    for s in &placement.behaviors {
        check_selection(doc, placement, &s.path, &s.behavior)?;
    }
    Ok(())
}

impl Placement {
    pub fn behavior_of(&self, path: &[SlotId]) -> Option<&Behavior> {
        self.behaviors
            .binary_search_by(|s| s.path.as_slice().cmp(path))
            .ok()
            .map(|i| &self.behaviors[i].behavior)
    }
}

impl Document {
    pub fn shown(&self, o: &Occurrence) -> Option<RevisionId> {
        shown(self, self.placements.get(&o.placement)?, &o.path)
    }

    pub fn behavior(&self, o: &Occurrence) -> Option<&Behavior> {
        self.placements.get(&o.placement)?.behavior_of(&o.path)
    }

    pub fn newest(&self, model: ObjectId) -> Option<RevisionId> {
        self.definitions
            .iter()
            .filter(|(_, d)| d.part == model)
            .filter_map(|(key, d)| Some((d.behavior_model()?.version, *key)))
            .max()
            .map(|(_, key)| key)
    }

    pub fn models(&self, device: RevisionId) -> Vec<RevisionId> {
        let Some(object) = self.definitions.get(&device).map(|d| d.part) else {
            return Vec::new();
        };
        let mut objects: Vec<ObjectId> = self
            .definitions
            .values()
            .filter(|d| d.behavior_model().is_some_and(|m| m.device == object))
            .map(|d| d.part)
            .collect();
        objects.sort();
        objects.dedup();
        let mut out: Vec<RevisionId> = objects.into_iter().filter_map(|o| self.newest(o)).collect();
        out.sort_by(|a, b| self.definitions[a].name.cmp(&self.definitions[b].name));
        out
    }

    pub fn selectable(&self, o: &Occurrence, behavior: &Behavior) -> Result<(), DocError> {
        let placement = self
            .placements
            .get(&o.placement)
            .ok_or(DocError::Missing(o.placement.pid()))?;
        check_selection(self, placement, &o.path, behavior)
    }

    pub fn behavior_status(&self, o: &Occurrence) -> Status {
        let Some(selected) = self.behavior(o) else {
            return Status::Unselected;
        };
        match self.newest(selected.model) {
            Some(newer) if newer != selected.revision => {
                let version = |key: RevisionId| {
                    self.definitions
                        .get(&key)
                        .and_then(Definition::behavior_model)
                        .map(|m| m.version)
                };
                if version(newer) > version(selected.revision) {
                    Status::Stale { newer }
                } else {
                    Status::Current
                }
            }
            _ => Status::Current,
        }
    }

    pub(super) fn selected(&self, key: RevisionId) -> bool {
        self.placements
            .values()
            .any(|p| p.behaviors.iter().any(|s| s.behavior.revision == key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{
        DocOp, Field, Pose, SensorDevices, apply_all, sensor_devices, updated_presence,
    };

    fn top(slot: SlotId) -> Occurrence {
        Occurrence::top(slot)
    }

    fn with_range(b: &Behavior, mantissa: i128, scale: u8) -> Behavior {
        let mut b = b.clone();
        for p in &mut b.parameters {
            if &*p.name == "range" {
                p.value = Decimal { mantissa, scale };
            }
        }
        b
    }

    fn select(doc: &Document, slot: SlotId, to: Option<Behavior>) -> DocOp {
        DocOp::Select {
            slot,
            path: Vec::new(),
            from: doc.behavior(&top(slot)).cloned(),
            to,
        }
    }

    fn model_of(
        doc: &Document,
        ids: &SensorDevices,
        interface: u32,
        device: ObjectId,
    ) -> Definition {
        let mut d = doc.definitions[&ids.presence].clone();
        d.part = ObjectId::generate();
        if let DefinitionKind::Behavior(m) = &mut d.kind {
            m.interface = interface;
            m.device = device;
        }
        d
    }

    #[test]
    fn two_occurrences_hold_their_own_models_and_one_binding_is_edited_and_undone() {
        let (mut doc, ids) = sensor_devices();
        assert_eq!(doc.validate(), Ok(()));
        let (a, b) = (top(ids.first), top(ids.second));
        assert_eq!(doc.behavior(&a).map(|s| s.model), Some(ids.presence_model));
        assert_eq!(doc.behavior(&b).map(|s| s.model), Some(ids.timed_model));
        assert_eq!(doc.behavior_status(&a), Status::Current);
        assert_eq!(doc.models(ids.device), vec![ids.presence, ids.timed]);
        let interface = doc.definitions[&ids.device].interface().expect("a device");
        assert_eq!(
            interface.ports.iter().map(|p| p.id).collect::<Vec<_>>(),
            ids.ports
        );

        let second = doc.behavior(&b).cloned();
        let edited = with_range(doc.behavior(&a).expect("selected"), 4, 0);
        let edit = select(&doc, ids.first, Some(edited.clone()));
        assert_eq!(edit.writes(), vec![Field::Behavior(ids.first, Vec::new())]);
        assert!(edit.reads().contains(&Field::Definition(ids.presence)));
        let before = doc.clone();
        let undo = apply_all(&mut doc, std::slice::from_ref(&edit)).expect("edited");
        assert_eq!(doc.behavior(&a), Some(&edited));
        assert_eq!(
            doc.behavior(&b).cloned(),
            second,
            "the other occurrence is untouched"
        );
        assert_eq!(doc.validate(), Ok(()));

        let timed = Behavior {
            model: ids.timed_model,
            revision: ids.timed,
            parameters: doc.definitions[&ids.timed]
                .behavior_model()
                .expect("a model")
                .defaults(),
        };
        let switch = select(&doc, ids.first, Some(timed.clone()));
        let undo_switch = apply_all(&mut doc, std::slice::from_ref(&switch)).expect("switched");
        assert_eq!(doc.behavior(&a), Some(&timed));
        apply_all(&mut doc, &undo_switch).expect("undone");
        apply_all(&mut doc, &undo).expect("undone");
        assert_eq!(doc, before);

        let mv = DocOp::Move {
            slot: ids.first,
            from: doc.placements[&ids.first].pose,
            to: Pose::IDENTITY,
        };
        assert!(mv.writes().iter().all(|f| !edit.reads().contains(f)));
    }

    #[test]
    fn missing_restricted_and_incompatible_models_are_refused() {
        let (mut doc, ids) = sensor_devices();
        let selected = doc.behavior(&top(ids.first)).cloned().expect("selected");
        let restricted = RevisionId::generate();
        let mut placeholder = model_of(&doc, &ids, 1, ids.sensor);
        placeholder.local_only = true;
        let incompatible = RevisionId::generate();
        let other_device = RevisionId::generate();
        let part = RevisionId::generate();
        let defines = [
            (restricted, placeholder),
            (incompatible, model_of(&doc, &ids, 2, ids.sensor)),
            (other_device, model_of(&doc, &ids, 1, ObjectId::generate())),
            (
                part,
                Definition {
                    kind: DefinitionKind::Part,
                    requires: Vec::new(),
                    ..doc.definitions[&ids.device].clone()
                },
            ),
        ];
        for (key, definition) in defines {
            DocOp::Define { key, definition }
                .apply(&mut doc)
                .expect("defined");
        }
        let before = doc.clone();
        let pointing = |revision: RevisionId| Behavior {
            model: doc
                .definitions
                .get(&revision)
                .map_or(selected.model, |d| d.part),
            revision,
            parameters: selected.parameters.clone(),
        };
        let missing = RevisionId::generate();
        let cases = [
            (pointing(missing), DocError::Missing(missing.pid())),
            (
                pointing(restricted),
                DocError::Invalid("a restricted behavior model cannot be selected"),
            ),
            (
                pointing(incompatible),
                DocError::Invalid(
                    "the behavior model was written for another revision of the device's interface",
                ),
            ),
            (
                pointing(other_device),
                DocError::Invalid("the behavior model describes another device"),
            ),
            (
                with_range(&selected, 11, 0),
                DocError::Invalid("a parameter is within its model's range"),
            ),
            (
                Behavior {
                    model: ids.timed_model,
                    ..selected.clone()
                },
                DocError::Invalid("a behavior selection names its model's own revision"),
            ),
        ];
        for (behavior, error) in cases {
            assert_eq!(
                doc.selectable(&top(ids.first), &behavior),
                Err(error.clone())
            );
            assert_eq!(
                select(&doc, ids.first, Some(behavior)).apply(&mut doc),
                Err(error)
            );
            assert_eq!(doc, before);
        }

        let slot = SlotId::generate();
        DocOp::Place {
            slot,
            placement: Placement::new(part, Pose::IDENTITY),
        }
        .apply(&mut doc)
        .expect("placed");
        assert_eq!(
            select(&doc, slot, Some(selected.clone())).apply(&mut doc),
            Err(DocError::Invalid(
                "only an occurrence of a device selects a behavior model"
            ))
        );

        let was = doc.definitions[&ids.presence].clone();
        assert_eq!(
            DocOp::Undefine {
                key: ids.presence,
                was,
            }
            .apply(&mut doc),
            Err(DocError::InUse(ids.presence.pid()))
        );
        let stale = DocOp::Select {
            slot: ids.first,
            path: Vec::new(),
            from: None,
            to: Some(selected),
        };
        assert_eq!(
            stale.apply(&mut doc),
            Err(DocError::Changed(ids.first.pid()))
        );
    }

    #[test]
    fn a_newer_revision_from_the_source_marks_the_selection_stale() {
        let (mut doc, ids) = sensor_devices();
        let (key, newer) = updated_presence(&ids);
        DocOp::Define {
            key,
            definition: newer,
        }
        .apply(&mut doc)
        .expect("the source's update");
        let (a, b) = (top(ids.first), top(ids.second));
        assert_eq!(doc.behavior_status(&a), Status::Stale { newer: key });
        assert_eq!(doc.behavior_status(&b), Status::Current);
        assert_eq!(doc.behavior(&a).map(|s| s.revision), Some(ids.presence));
        assert_eq!(doc.newest(ids.presence_model), Some(key));
        assert_eq!(doc.models(ids.device), vec![key, ids.timed]);

        let to = Behavior {
            model: ids.presence_model,
            revision: key,
            parameters: doc.definitions[&key]
                .behavior_model()
                .expect("a model")
                .defaults(),
        };
        select(&doc, ids.first, Some(to))
            .apply(&mut doc)
            .expect("selected");
        assert_eq!(doc.behavior_status(&a), Status::Current);
        assert_eq!(doc.validate(), Ok(()));
    }
}
