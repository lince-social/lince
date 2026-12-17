//! Behavior-model descriptors and the occurrence-local choice of one (02.T11, 02.M06, stage 006).
//!
//! A device is a definition with a typed external interface ([`Interface`]): ports with stable
//! identities and a revision that changes when a port is added, removed or retyped. A behavior
//! model is another definition ([`BehaviorModel`]): it names the device object it describes, the
//! interface revision it was written for, the evaluator contract it would need, its source
//! version and provenance, and the parameters it takes with their units and ranges. Both are
//! immutable revisions keyed like every definition, so a model's identity is its object
//! ([`Definition::part`]) and its revision is its key.
//!
//! An occurrence of a device selects one model ([`Selection`]): the model's object, the exact
//! revision and the parameter values, kept on the placement by the occurrence's slot path, as a
//! local override is. Two occurrences of one device hold their own selections. The choice is one
//! op ([`DocOp::Select`]) with its guarded inverse, and one field ([`super::Field::Behavior`]),
//! so it is undone, saved, reopened and accepted field by field as any other edit.
//!
//! **Inert.** A model here is a descriptor: no evaluator exists in this crate, nothing reads a
//! selection to run it, and selecting one starts nothing. Execution begins at the
//! functional-device stage (07), which resolves the selected model through these types.
//!
//! **What a selection checks** (always, so an inverse can never be refused): the occurrence is a
//! device's; the revision is in the document and is a behavior model of that device object,
//! written for the interface revision the occurrence's device has; the model is not a restricted
//! placeholder; each parameter is one the model takes, within its range, in name order,
//! at most [`MAX_PARAMETERS`]; and every parameter the model requires is given. A newer revision
//! of the selected model arriving from its source leaves the selection as it is and marks it
//! stale ([`Status::Stale`]): the deliberate choice of the older revision is kept until someone
//! selects the newer one.
//!
//! **Typed ports** (02.T11, stage 02): a port says what it is ([`PortKind`]). A signal goes one
//! way, as every port did before this revision. A physical terminal ([`TerminalKind`]) is an
//! electrical, thermal or mechanical connection with an across and a through quantity and **no
//! direction of its own**. A stream carries a format in one direction. [`Port::direction`] stays
//! as the field the store writes and is **derived from the kind**: a signal's or a stream's own
//! way, and [`Direction::Input`] for a terminal, which nothing reads — ask
//! [`Port::signal_direction`], which answers `None` for a terminal. A port decoded from an older
//! store takes `PortKind::Signal(direction)` from the direction it already had, so every old
//! project keeps exactly the interface it had.
//!
//! **A required input with no default** (Behavior, item 1): [`ParameterSpec::default`] is an
//! option. A parameter with no default is required: [`BehaviorModel::defaults`] leaves it out, so
//! a missing value stays unresolved rather than becoming zero, [`BehaviorModel::required`] lists
//! what a selection must still give, and a selection that omits one is refused. An older store's
//! parameter decodes with `default: Some(..)`: what it had.

use std::cmp::Ordering;

use super::{
    Decimal, Definition, DefinitionKind, DocError, Document, MAX_SCALE, Placement, SlotPath,
    slot_at, valid_text,
};
use crate::ids::{ObjectId, PortId, RevisionId, SlotId};
use crate::model::Text;

use super::nest::Occurrence;

/// The most ports a device's interface has.
pub const MAX_PORTS: usize = 32;
/// The most parameters a behavior model takes, and a selection gives.
pub const MAX_PARAMETERS: usize = 8;
/// The most behavior selections one placement holds.
pub const MAX_SELECTIONS: usize = 64;
/// The version of the codec that bounds a placement's selections at [`MAX_SELECTIONS`]. A later
/// codec that extends the bound takes version 2 and must test both versions and the migration
/// between them; the bound is not extended here.
pub const SELECTIONS_CODEC_VERSION: u32 = 1;

/// Which way a port's signal goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    Input,
    Output,
}

/// What a port is. A signal goes one way; a terminal does not, and a stream carries a format
/// rather than a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortKind {
    /// A directed value, as every port was before this revision.
    Signal(Direction),
    /// A physical terminal: an electrical, thermal or mechanical connection with an across and a
    /// through quantity and no direction of its own.
    Terminal(TerminalKind),
    /// A carried format, in one direction: "lince.frame/1", "nmea-0183".
    Stream { direction: Direction, format: Text },
}

impl PortKind {
    /// The way [`Port::direction`] keeps for this kind: a signal's or a stream's own, and
    /// [`Direction::Input`] for a terminal, which has no direction and whose field is not read.
    pub fn direction(&self) -> Direction {
        match self {
            PortKind::Signal(way) | PortKind::Stream { direction: way, .. } => *way,
            PortKind::Terminal(_) => Direction::Input,
        }
    }

    /// Its name, in lower case: "signal", "terminal", "stream".
    pub fn word(&self) -> &'static str {
        match self {
            PortKind::Signal(_) => "signal",
            PortKind::Terminal(_) => "terminal",
            PortKind::Stream { .. } => "stream",
        }
    }
}

/// The physical domain a terminal belongs to, named as the network solver's domains are named
/// (this crate depends on nothing, so the names are mirrored, not imported).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TerminalKind {
    Electrical,
    Thermal,
    Rotation,
    Translation,
    Hydraulic,
}

impl TerminalKind {
    /// Every domain, in tag order.
    pub const ALL: [TerminalKind; 5] = [
        TerminalKind::Electrical,
        TerminalKind::Thermal,
        TerminalKind::Rotation,
        TerminalKind::Translation,
        TerminalKind::Hydraulic,
    ];

    /// The quantity two joined terminals share: "voltage".
    pub fn across(self) -> &'static str {
        match self {
            TerminalKind::Electrical => "voltage",
            TerminalKind::Thermal => "temperature",
            TerminalKind::Rotation => "angle",
            TerminalKind::Translation => "displacement",
            TerminalKind::Hydraulic => "pressure",
        }
    }

    /// The quantity that sums to zero where terminals meet: "current".
    pub fn through(self) -> &'static str {
        match self {
            TerminalKind::Electrical => "current",
            TerminalKind::Thermal => "heat flow",
            TerminalKind::Rotation => "torque",
            TerminalKind::Translation => "force",
            TerminalKind::Hydraulic => "flow",
        }
    }

    /// Its name, in lower case.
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

/// One port of a device's interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub id: PortId,
    pub name: Text,
    /// The way its signal goes, as the store has always written it: derived from `kind`, and
    /// [`Direction::Input`] for a terminal, which has none. Read [`Port::signal_direction`].
    pub direction: Direction,
    /// The kind of signal it carries: "supply available", "moving target", "presence".
    pub signal: Text,
    /// What it is: a directed signal, a physical terminal or a stream (stage 02).
    pub kind: PortKind,
}

impl Port {
    /// A directed signal, as every port was before stage 02.
    pub fn directed(id: PortId, name: Text, direction: Direction, signal: Text) -> Port {
        Port {
            id,
            name,
            direction,
            signal,
            kind: PortKind::Signal(direction),
        }
    }

    /// A physical terminal of `kind`, which has no direction.
    pub fn terminal(id: PortId, name: Text, kind: TerminalKind, signal: Text) -> Port {
        Port {
            id,
            name,
            direction: Direction::Input,
            signal,
            kind: PortKind::Terminal(kind),
        }
    }

    /// A stream of `format`, carried one way.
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

    /// The way it goes; `None`: a physical terminal, which has no direction of its own.
    pub fn signal_direction(&self) -> Option<Direction> {
        match &self.kind {
            PortKind::Signal(way) | PortKind::Stream { direction: way, .. } => Some(*way),
            PortKind::Terminal(_) => None,
        }
    }

    /// Its domain, when it is a terminal.
    pub fn terminal_kind(&self) -> Option<TerminalKind> {
        match self.kind {
            PortKind::Terminal(kind) => Some(kind),
            _ => None,
        }
    }

    /// The quantities it carries, when it is a terminal: ("voltage", "current").
    pub fn quantities(&self) -> Option<(&'static str, &'static str)> {
        self.terminal_kind().map(|k| (k.across(), k.through()))
    }

    /// The format it carries, when it is a stream.
    pub fn stream_format(&self) -> Option<&Text> {
        match &self.kind {
            PortKind::Stream { format, .. } => Some(format),
            _ => None,
        }
    }
}

/// A device's typed external interface: its ports by id, ascending, and its revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    /// Changes when a port is added, removed or retyped; from 1.
    pub revision: u32,
    pub ports: Vec<Port>,
}

/// Where a model's content comes from (R0152's distinctions): a completed computation is not
/// experimental validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provenance {
    /// Authored fiction or specification.
    Authored,
    /// Imported data.
    Imported,
    /// Empirical calibration.
    Calibrated,
    /// An analytical reduction.
    Reduced,
    /// A numerical derivation.
    Derived,
}

/// A parameter a model takes: its name, unit and range, and the value a new selection gives it.
///
/// A parameter with no default is required: a selection must give it, and a missing value stays
/// unresolved rather than becoming zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParameterSpec {
    pub name: Text,
    pub unit: Text,
    pub min: Decimal,
    pub max: Decimal,
    /// The value a new selection gives it; `None`: required, with no default.
    pub default: Option<Decimal>,
}

impl ParameterSpec {
    /// A parameter a new selection may leave to its default.
    pub fn new(name: Text, unit: Text, min: Decimal, max: Decimal, default: Decimal) -> Self {
        ParameterSpec {
            name,
            unit,
            min,
            max,
            default: Some(default),
        }
    }

    /// It has no default: a selection must give it.
    pub fn required(&self) -> bool {
        self.default.is_none()
    }
}

/// An inert behavior-model descriptor: what an evaluator would need, never an evaluator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BehaviorModel {
    /// The device object it describes.
    pub device: ObjectId,
    /// The revision of the device's interface it was written for.
    pub interface: u32,
    /// The domain it serves: "functional".
    pub domain: Text,
    /// The evaluator contract it names, which nothing here implements.
    pub evaluator: Text,
    /// Its revision number in its source, from 1: a higher one is newer.
    pub version: u32,
    pub provenance: Provenance,
    /// The parameters it takes, by name, ascending.
    pub parameters: Vec<ParameterSpec>,
}

impl BehaviorModel {
    /// Every parameter that has a default, at it: what a new selection of the model gives. A
    /// required parameter is left out, so its absence is never filled with a value nobody chose.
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

    /// The parameters with no default: what a selection must still be given before it stands.
    pub fn required(&self) -> Vec<&ParameterSpec> {
        self.parameters.iter().filter(|p| p.required()).collect()
    }

    /// The parameter named `name`.
    pub fn parameter(&self, name: &str) -> Option<&ParameterSpec> {
        self.parameters.iter().find(|p| &*p.name == name)
    }
}

/// A parameter value a selection gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub name: Text,
    pub value: Decimal,
}

/// What an occurrence selects: a model by its object, the exact revision, and its parameter
/// values by name, ascending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Behavior {
    pub model: ObjectId,
    pub revision: RevisionId,
    pub parameters: Vec<Parameter>,
}

/// A placement's selection for the occurrence at `path` below it (empty: the placement itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub path: SlotPath,
    pub behavior: Behavior,
}

/// How an occurrence's selection stands to the models the document holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// No model is selected.
    Unselected,
    /// The selected revision is the newest of its model here.
    Current,
    /// A newer revision of the selected model is here: the selection is kept, and stale.
    Stale { newer: RevisionId },
}

/// Compares two decimals exactly when both fit at the finer scale, else by their binary values.
pub fn compare(a: Decimal, b: Decimal) -> Ordering {
    let scale = a.scale.max(b.scale);
    match (a.rescale(scale), b.rescale(scale)) {
        (Some(a), Some(b)) => a.mantissa.cmp(&b.mantissa),
        _ => a.to_f64().total_cmp(&b.to_f64()),
    }
}

impl Definition {
    /// Its interface, when it is a device.
    pub fn interface(&self) -> Option<&Interface> {
        match &self.kind {
            DefinitionKind::Device { interface } => Some(interface),
            _ => None,
        }
    }

    /// Its descriptor, when it is a behavior model.
    pub fn behavior_model(&self) -> Option<&BehaviorModel> {
        match &self.kind {
            DefinitionKind::Behavior(model) => Some(&**model),
            _ => None,
        }
    }

    /// A placeholder of a definition its source keeps restricted: imported as its identity and
    /// provenance only, marked local-only; it cannot be selected.
    pub fn restricted(&self) -> bool {
        self.source.is_some() && self.local_only
    }
}

/// Checks the shape of a device's interface: its revision, at most [`MAX_PORTS`] ports by
/// ascending id, each with an identity, a name and a signal. What each port's kind requires is
/// [`check_ports`], which says why.
pub(super) fn check_interface(interface: &Interface) -> bool {
    interface.revision >= 1
        && interface.ports.len() <= MAX_PORTS
        && interface.ports.windows(2).all(|w| w[0].id < w[1].id)
        && interface
            .ports
            .iter()
            .all(|p| !p.id.is_nil() && valid_text(&p.name) && valid_text(&p.signal))
}

/// Checks what each port's kind requires (stage 02), always, so an inverse can never be refused:
/// a terminal claims no direction and takes a name no other port of the interface takes; a
/// stream names a format; and a signal's or a stream's `direction` field is the way its kind
/// carries.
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

/// Checks a behavior model's descriptor.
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

/// The definition the occurrence at `path` below `placement` shows.
fn shown(doc: &Document, placement: &Placement, path: &[SlotId]) -> Option<RevisionId> {
    if path.is_empty() {
        Some(placement.definition)
    } else {
        slot_at(doc, placement.definition, path).map(|s| s.definition)
    }
}

/// Checks that `behavior` may be the selection of the occurrence at `path` below `placement`
/// (see the module's notes). Every rule depends on immutable revisions alone, so a selection
/// that held once holds while it stands.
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
    // A parameter with no default is required: the absence stays unresolved, never zero.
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

/// Checks a placement's selections: in path order, bounded, each valid.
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
    /// The behavior selected for the occurrence at `path` below this placement.
    pub fn behavior_of(&self, path: &[SlotId]) -> Option<&Behavior> {
        self.behaviors
            .binary_search_by(|s| s.path.as_slice().cmp(path))
            .ok()
            .map(|i| &self.behaviors[i].behavior)
    }
}

impl Document {
    /// The definition occurrence `o` shows.
    pub fn shown(&self, o: &Occurrence) -> Option<RevisionId> {
        shown(self, self.placements.get(&o.placement)?, &o.path)
    }

    /// The behavior occurrence `o` selects.
    pub fn behavior(&self, o: &Occurrence) -> Option<&Behavior> {
        self.placements.get(&o.placement)?.behavior_of(&o.path)
    }

    /// The newest revision of model `model` in the document: the highest source version, the
    /// larger key between equal ones.
    pub fn newest(&self, model: ObjectId) -> Option<RevisionId> {
        self.definitions
            .iter()
            .filter(|(_, d)| d.part == model)
            .filter_map(|(key, d)| Some((d.behavior_model()?.version, *key)))
            .max()
            .map(|(_, key)| key)
    }

    /// The models that describe the device `device` shows, as their newest revisions, by name.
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

    /// Whether occurrence `o` may select `behavior`: the rules [`super::DocOp::Select`] keeps.
    pub fn selectable(&self, o: &Occurrence, behavior: &Behavior) -> Result<(), DocError> {
        let placement = self
            .placements
            .get(&o.placement)
            .ok_or(DocError::Missing(o.placement.pid()))?;
        check_selection(self, placement, &o.path, behavior)
    }

    /// How occurrence `o`'s selection stands: unselected, current, or stale once a newer
    /// revision of its model came from the source.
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

    /// Whether a placement's selection names the definition `key`.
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

    /// A copy of "Presence in volume" as another model object, for `device`'s interface
    /// revision `interface`.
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

    /// 02.P04 on the document: two occurrences of one device hold different inert models; one
    /// binding is edited, switched and undone while the other stays as it was.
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

        // The first occurrence switched to the other model, then both edits undone.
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

        // A move of the same placement touches another field.
        let mv = DocOp::Move {
            slot: ids.first,
            from: doc.placements[&ids.first].pose,
            to: Pose::IDENTITY,
        };
        assert!(mv.writes().iter().all(|f| !edit.reads().contains(f)));
    }

    /// 02.P04's injected failures: a missing or restricted model, an incompatible interface
    /// revision, another device's model, a parameter out of range, a revision of another model
    /// and a part that is no device are refused, and leave the document as it was.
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

        // A part that is no device selects nothing.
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

        // A selected model cannot be removed, and a selection that read another state is
        // refused.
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

    /// Updating the source marks the dependent selection stale: a newer revision of the first
    /// occurrence's model arrives; its selection is kept as it was and reads stale, until the
    /// newer revision is selected.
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
