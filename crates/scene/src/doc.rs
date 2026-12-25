pub mod behavior;
pub mod character;
mod closeups;
mod example;
pub mod field;
pub mod finish;
pub mod mount;
pub mod nest;
pub mod panel;
mod pose;
pub mod radial;
pub mod relation;
pub mod rig;
mod sensor;
pub mod solve;
mod specimen;
pub mod support;
pub mod surface;
pub mod unit;
pub mod wall;

use std::collections::BTreeMap;
use std::fmt;

use crate::ids::{DocumentId, ObjectId, OccurrenceId, RecordId, RevisionId, SlotId};
use crate::model::Text;
use crate::pid::Pid;

pub use behavior::{
    Behavior, BehaviorModel, Direction, Interface, MAX_PARAMETERS, MAX_PORTS, MAX_SELECTIONS,
    Parameter, ParameterSpec, Port, PortKind, Provenance, SELECTIONS_CODEC_VERSION, Selection,
    Status, TerminalKind,
};
pub use closeups::{
    CHAIN_LEVELS, DistantCloseups, GAP, GAUGE, NestedChain, STEP, distant_closeups, nested_chain,
};
pub use example::{BracketAssembly, SCREW_TURN, bracket_assembly};
pub use field::Field;
pub use mount::{Mount, MountError, Side, mount_at, nearest_face, remap};
pub use nest::{Occurrence, Occurrences, Resolved, SlotPath, slot_at};
pub use pose::{
    MAX_SCALE_FACTOR, MIN_SCALE, NO_ROTATION, Pose, Rotation, from_degrees, multiply, normalized,
    rotate, to_degrees,
};
pub use relation::{
    ArmMechanism, Diagnostic, Limits, MAX_RELATIONS, Motion, Relation, Writer, arm_mechanism,
};
pub use sensor::{SensorDevices, sensor_devices, updated_presence};
pub use specimen::{
    DISPLAY_UNITS, POINT, PROBE_A, PROBE_B, SPECIMEN_PARTS, Specimen, convert, display_unit,
    exact_metres, reexpress, same_value, specimen,
};
pub use support::{
    Cardinality, MAX_NAMED, MAX_NAMED_FACES, MAX_SOURCE_EDITS, NamedSelection, SourceEdit, Support,
};
pub use unit::{Calibration, FrameUnit, MAX_UNIT, MIN_UNIT};
pub use wall::Wall;

pub const MAX_REQUIRES: usize = 8;
pub const MAX_NAME: usize = 128;
pub const MAX_SCALE: u8 = 38;
pub const MAX_SLOTS: usize = 256;
pub const MAX_DEPTH: usize = 16;
pub const MAX_EXPANDED: usize = 65_536;
pub const MAX_OVERRIDES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Decimal {
    pub mantissa: i128,
    pub scale: u8,
}

impl Decimal {
    pub fn to_f64(self) -> f64 {
        self.mantissa as f64 / 10f64.powi(i32::from(self.scale))
    }

    pub fn rescale(self, scale: u8) -> Option<Decimal> {
        if scale > MAX_SCALE {
            return None;
        }
        let mut mantissa = self.mantissa;
        if scale >= self.scale {
            for _ in self.scale..scale {
                mantissa = mantissa.checked_mul(10)?;
            }
        } else {
            for _ in scale..self.scale {
                if mantissa % 10 != 0 {
                    return None;
                }
                mantissa /= 10;
            }
        }
        Some(Decimal { mantissa, scale })
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.mantissa.unsigned_abs().to_string();
        let scale = usize::from(self.scale);
        let sign = if self.mantissa < 0 { "-" } else { "" };
        if scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (whole, fraction) = padded.split_at(padded.len() - scale);
        write!(f, "{sign}{whole}.{fraction}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coordinate {
    pub metres: f64,
    pub typed: Option<Decimal>,
}

impl Coordinate {
    pub fn typed(decimal: Decimal) -> Coordinate {
        Coordinate {
            metres: decimal.to_f64(),
            typed: Some(decimal),
        }
    }

    pub fn binary(metres: f64) -> Coordinate {
        Coordinate {
            metres,
            typed: None,
        }
    }

    pub fn valid(&self) -> bool {
        self.metres.is_finite()
            && self
                .typed
                .is_none_or(|d| d.scale <= MAX_SCALE && d.to_f64() == self.metres)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DefinitionKind {
    #[default]
    Part,
    Material {
        grade: Text,
    },
    Unit {
        symbol: Text,
    },
    Device {
        interface: Interface,
    },
    Behavior(Box<BehaviorModel>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Definition {
    pub part: ObjectId,
    pub name: Text,
    pub kind: DefinitionKind,
    pub source: Option<DocumentId>,
    pub requires: Vec<RevisionId>,
    pub local_only: bool,
    pub slots: BTreeMap<SlotId, Slot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub definition: RevisionId,
    pub pose: Pose,
    pub parent: Option<SlotId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Override {
    pub path: SlotPath,
    pub pose: Pose,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub definition: RevisionId,
    pub pose: Pose,
    pub parent: Option<SlotId>,
    pub record: Option<RecordId>,
    pub overrides: Vec<Override>,
    pub mount: Option<Mount>,
    pub behaviors: Vec<Selection>,
    pub unit: Option<FrameUnit>,
    pub hidden: Vec<SlotPath>,
    pub support: Option<Support>,
    pub relations: Vec<Relation>,
    pub shape: Option<finish::Shape>,
    pub wall: Option<Wall>,
    pub mates: Vec<mount::Mate>,
    pub installation: Option<mount::Installation>,
    pub harness: Option<mount::Harness>,
    pub service: mount::Service,
    pub key: Option<Text>,
}

impl Placement {
    pub fn new(definition: RevisionId, pose: Pose) -> Placement {
        Placement {
            definition,
            pose,
            parent: None,
            record: None,
            overrides: Vec::new(),
            mount: None,
            behaviors: Vec::new(),
            unit: None,
            hidden: Vec::new(),
            support: None,
            relations: Vec::new(),
            shape: None,
            wall: None,
            mates: Vec::new(),
            installation: None,
            harness: None,
            service: mount::Service::default(),
            key: None,
        }
    }

    pub fn frame_unit(&self) -> FrameUnit {
        self.unit.unwrap_or(FrameUnit::METRE)
    }
}

pub(crate) fn frame_link(placement: &Placement) -> Option<SlotId> {
    match &placement.mount {
        Some(m) => m.attached.then_some(m.support),
        None => placement.parent,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasLink {
    pub slot: SlotId,
    pub room: Pid,
    pub placement: Pid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub id: DocumentId,
    pub root: OccurrenceId,
    pub canvas: Option<CanvasLink>,
    pub calibration: Calibration,
    pub definitions: BTreeMap<RevisionId, Definition>,
    pub placements: BTreeMap<SlotId, Placement>,
}

impl Document {
    pub fn new() -> Document {
        Document {
            id: DocumentId::generate(),
            root: OccurrenceId::generate(),
            canvas: None,
            calibration: Calibration::DEFAULT,
            definitions: BTreeMap::new(),
            placements: BTreeMap::new(),
        }
    }

    pub fn validate(&self) -> Result<(), DocError> {
        for (key, definition) in &self.definitions {
            check_definition(self, *key, definition)?;
        }
        for (slot, placement) in &self.placements {
            check_placement(self, *slot, placement)?;
        }
        if let Some(link) = &self.canvas {
            check_link(self, link)?;
        }
        mount::check_installations(self)?;
        check_calibration(&self.calibration)
    }

    pub fn unit_metres(&self, slot: SlotId) -> f64 {
        self.placements
            .get(&slot)
            .map_or(1.0, |p| p.frame_unit().to_metres())
    }

    pub fn pose_unit(&self, slot: SlotId) -> FrameUnit {
        self.placements
            .get(&slot)
            .and_then(|p| p.parent)
            .and_then(|parent| self.placements.get(&parent))
            .map_or(FrameUnit::METRE, Placement::frame_unit)
    }

    fn in_use(&self, key: RevisionId) -> bool {
        self.placements.values().any(|p| p.definition == key)
            || self
                .definitions
                .values()
                .any(|d| d.requires.contains(&key) || d.slots.values().any(|s| s.definition == key))
            || self.selected(key)
    }
}

impl Default for Document {
    fn default() -> Self {
        Document::new()
    }
}

pub fn grid(count: usize, definitions: usize) -> Document {
    let mut doc = Document::new();
    let keys: Vec<RevisionId> = (0..definitions.max(1))
        .map(|i| {
            let key = RevisionId::generate();
            doc.definitions.insert(
                key,
                Definition {
                    part: ObjectId::generate(),
                    name: Text::from(format!("Part {}", i + 1)),
                    kind: DefinitionKind::Part,
                    source: None,
                    requires: Vec::new(),
                    local_only: false,
                    slots: BTreeMap::new(),
                },
            );
            key
        })
        .collect();
    let side = (count as f64).sqrt().ceil().max(1.0) as usize;
    for i in 0..count {
        let half_metres = |n: usize| {
            Coordinate::typed(Decimal {
                mantissa: n as i128 * 5,
                scale: 1,
            })
        };
        doc.placements.insert(
            SlotId::generate(),
            Placement::new(
                keys[i % keys.len()],
                Pose::at([
                    half_metres(i % side),
                    Coordinate::binary(0.0),
                    half_metres(i / side),
                ]),
            ),
        );
    }
    doc
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocError {
    Exists(Pid),
    Missing(Pid),
    InUse(Pid),
    Changed(Pid),
    Cycle(Pid),
    Invalid(&'static str),
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocError::Exists(key) => write!(f, "{key} exists already"),
            DocError::Missing(key) => write!(f, "{key} is not in the document"),
            DocError::InUse(key) => write!(f, "{key} is still in use"),
            DocError::Changed(key) => write!(f, "{key} changed since the edit read it"),
            DocError::Cycle(key) => write!(f, "{key} would contain itself"),
            DocError::Invalid(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for DocError {}

fn check_key(doc: &Document, slot: SlotId, key: &str) -> Result<(), DocError> {
    if !valid_text(key) {
        return Err(DocError::Invalid(
            "a placement key is non-empty plain text with no surrounding space",
        ));
    }
    if let Some((other, _)) = doc
        .placements
        .iter()
        .find(|(other, p)| **other != slot && p.key.as_deref() == Some(key))
    {
        return Err(DocError::Exists(other.pid()));
    }
    Ok(())
}

pub fn keyed(doc: &Document, key: &str) -> Option<SlotId> {
    doc.placements
        .iter()
        .find(|(_, p)| p.key.as_deref() == Some(key))
        .map(|(slot, _)| *slot)
}

fn valid_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_NAME
        && text.trim() == text
        && !text.chars().any(char::is_control)
}

fn expand(
    doc: &Document,
    key: RevisionId,
    slots: &BTreeMap<SlotId, Slot>,
    depth: usize,
    count: &mut usize,
) -> Result<(), DocError> {
    if slots.is_empty() {
        return Ok(());
    }
    if depth > MAX_DEPTH {
        return Err(DocError::Invalid("an assembly nests at most 16 levels"));
    }
    for slot in slots.values() {
        if slot.definition == key {
            return Err(DocError::Cycle(key.pid()));
        }
        *count += 1;
        if *count > MAX_EXPANDED {
            return Err(DocError::Invalid(
                "an assembly expands to at most 65,536 occurrences",
            ));
        }
        let child = doc
            .definitions
            .get(&slot.definition)
            .ok_or(DocError::Missing(slot.definition.pid()))?;
        expand(doc, key, &child.slots, depth + 1, count)?;
    }
    Ok(())
}

fn check_slot_frames(slots: &BTreeMap<SlotId, Slot>, slot: SlotId) -> Result<(), DocError> {
    let mut at = slots.get(&slot).and_then(|s| s.parent);
    for _ in 0..MAX_DEPTH {
        let Some(parent) = at else {
            return Ok(());
        };
        if parent == slot {
            return Err(DocError::Cycle(slot.pid()));
        }
        at = slots
            .get(&parent)
            .ok_or(DocError::Missing(parent.pid()))?
            .parent;
    }
    match at {
        None => Ok(()),
        Some(_) => Err(DocError::Invalid("frame parents nest at most 16 levels")),
    }
}

fn check_definition(
    doc: &Document,
    key: RevisionId,
    definition: &Definition,
) -> Result<(), DocError> {
    let kind_valid = match &definition.kind {
        DefinitionKind::Part => true,
        DefinitionKind::Material { grade: text } | DefinitionKind::Unit { symbol: text } => {
            valid_text(text)
        }
        DefinitionKind::Device { interface } => behavior::check_interface(interface),
        DefinitionKind::Behavior(model) => behavior::check_model(model),
    };
    if key.is_nil() || definition.part.is_nil() || !valid_text(&definition.name) || !kind_valid {
        return Err(DocError::Invalid(
            "a definition needs an identity, a name of 1 to 128 bytes and a valid kind",
        ));
    }
    if let DefinitionKind::Device { interface } = &definition.kind {
        behavior::check_ports(interface)?;
    }
    if definition.source == Some(doc.id) {
        return Err(DocError::Invalid(
            "a definition of this document names no source",
        ));
    }
    if definition.requires.len() > MAX_REQUIRES
        || definition.requires.windows(2).any(|w| w[0] >= w[1])
        || definition.requires.contains(&key)
    {
        return Err(DocError::Invalid(
            "a definition requires at most eight others, in key order",
        ));
    }
    if let Some(missing) = definition
        .requires
        .iter()
        .find(|r| !doc.definitions.contains_key(*r))
    {
        return Err(DocError::Missing(missing.pid()));
    }
    if definition.slots.len() > MAX_SLOTS {
        return Err(DocError::Invalid("a definition holds at most 256 slots"));
    }
    for (id, slot) in &definition.slots {
        if id.is_nil() || !slot.pose.valid() {
            return Err(DocError::Invalid(
                "a slot needs an identity and a finite pose with a unit rotation",
            ));
        }
        check_slot_frames(&definition.slots, *id)?;
    }
    expand(doc, key, &definition.slots, 1, &mut 0)
}

fn check_parent(doc: &Document, slot: SlotId, parent: SlotId) -> Result<(), DocError> {
    let mut at = Some(parent);
    for _ in 0..MAX_DEPTH {
        let Some(p) = at else {
            return Ok(());
        };
        if p == slot {
            return Err(DocError::Cycle(slot.pid()));
        }
        at = frame_link(doc.placements.get(&p).ok_or(DocError::Missing(p.pid()))?);
    }
    match at {
        None => Ok(()),
        Some(_) => Err(DocError::Invalid("frame parents nest at most 16 levels")),
    }
}

fn check_pose(pose: &Pose) -> Result<(), DocError> {
    if pose.valid() {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "a pose is finite, its rotation a unit quaternion, its scale within bounds, and a typed decimal the value it gives",
        ))
    }
}

fn check_mount(
    doc: &Document,
    slot: SlotId,
    parent: Option<SlotId>,
    mount: &Mount,
) -> Result<(), DocError> {
    if !mount.valid() {
        return Err(DocError::Invalid(
            "a mount needs a unit plane chart, finite coordinates and offset within reach, a turn within a full turn and a valid last pose",
        ));
    }
    if parent.is_some() {
        return Err(DocError::Invalid("a mounted placement has no frame parent"));
    }
    if mount.attached {
        check_parent(doc, slot, mount.support)?;
    }
    Ok(())
}

fn check_placement(doc: &Document, slot: SlotId, placement: &Placement) -> Result<(), DocError> {
    if slot.is_nil() || placement.record.is_some_and(RecordId::is_nil) {
        return Err(DocError::Invalid("a placement needs an identity"));
    }
    if !doc.definitions.contains_key(&placement.definition) {
        return Err(DocError::Missing(placement.definition.pid()));
    }
    check_pose(&placement.pose)?;
    if let Some(unit) = &placement.unit {
        check_unit(unit)?;
    }
    if let Some(support) = &placement.support {
        support::check_support(support)?;
    }
    if let Some(parent) = placement.parent {
        check_parent(doc, slot, parent)?;
    }
    if let Some(mount) = &placement.mount {
        check_mount(doc, slot, placement.parent, mount)?;
    }
    if let Some(wall) = &placement.wall {
        check_wall(wall)?;
    }
    if let Some(key) = &placement.key {
        check_key(doc, slot, key)?;
    }
    if placement.overrides.len() > MAX_OVERRIDES
        || placement
            .overrides
            .windows(2)
            .any(|w| w[0].path >= w[1].path)
    {
        return Err(DocError::Invalid(
            "a placement holds at most 64 overrides, in path order",
        ));
    }
    for o in &placement.overrides {
        if slot_at(doc, placement.definition, &o.path).is_none() {
            return Err(DocError::Invalid(
                "an override names an occurrence below its placement",
            ));
        }
        check_pose(&o.pose)?;
    }
    if placement.hidden.len() > MAX_OVERRIDES || placement.hidden.windows(2).any(|w| w[0] >= w[1]) {
        return Err(DocError::Invalid(
            "a placement hides at most 64 occurrences, in path order",
        ));
    }
    if placement
        .hidden
        .iter()
        .any(|path| slot_at(doc, placement.definition, path).is_none())
    {
        return Err(DocError::Invalid(
            "a hidden occurrence is one below its placement",
        ));
    }
    behavior::check_selections(doc, placement)?;
    mount::check_mates(doc, placement)?;
    if let Some(harness) = &placement.harness {
        mount::check_harness(doc, placement, harness)?;
    }
    if let Some(installation) = &placement.installation {
        mount::check_install(doc, slot, installation)?;
    }
    mount::check_service(placement.installation.as_ref(), &placement.service)?;
    mount::check_service_elsewhere(doc, slot, &placement.service)?;
    if let Some(shape) = &placement.shape {
        finish::check(shape)?;
    }
    relation::check(doc, slot, placement, &placement.relations)
}

fn check_wall(wall: &Wall) -> Result<(), DocError> {
    wall.check().map_err(|_| {
        DocError::Invalid(
            "a wall's dimensions are positive and at most a kilometre, and its openings stay inside it, 1 cm from its edges and from each other",
        )
    })
}

fn check_unit(unit: &FrameUnit) -> Result<(), DocError> {
    if unit.valid() {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "a frame's unit is exact metres per unit, from a femtometre to 10^21 m",
        ))
    }
}

fn check_calibration(calibration: &Calibration) -> Result<(), DocError> {
    if calibration.valid() {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "a canvas calibration names a positive canvas unit and magnification within bounds",
        ))
    }
}

fn check_link(doc: &Document, link: &CanvasLink) -> Result<(), DocError> {
    if link.room.is_nil() || link.placement.is_nil() || link.room == link.placement {
        return Err(DocError::Invalid(
            "a canvas link names a Room and another placement",
        ));
    }
    if doc.placements.contains_key(&link.slot) {
        Ok(())
    } else {
        Err(DocError::Missing(link.slot.pid()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DocOp {
    Define {
        key: RevisionId,
        definition: Definition,
    },
    Undefine { key: RevisionId, was: Definition },
    Place { slot: SlotId, placement: Placement },
    Remove { slot: SlotId, was: Placement },
    Move { slot: SlotId, from: Pose, to: Pose },
    Reparent {
        slot: SlotId,
        from: Option<SlotId>,
        to: Option<SlotId>,
    },
    Override {
        slot: SlotId,
        path: SlotPath,
        from: Option<Pose>,
        to: Option<Pose>,
    },
    Select {
        slot: SlotId,
        path: SlotPath,
        from: Option<Behavior>,
        to: Option<Behavior>,
    },
    Hide {
        slot: SlotId,
        path: SlotPath,
        from: bool,
        to: bool,
    },
    Bind {
        slot: SlotId,
        from: Option<RecordId>,
        to: Option<RecordId>,
    },
    Link {
        from: Option<CanvasLink>,
        to: Option<CanvasLink>,
    },
    Mount {
        slot: SlotId,
        from: Option<Mount>,
        to: Option<Mount>,
    },
    Declare {
        slot: SlotId,
        from: Option<FrameUnit>,
        to: Option<FrameUnit>,
    },
    Calibrate { from: Calibration, to: Calibration },
    Support {
        slot: SlotId,
        from: Option<Support>,
        to: Option<Support>,
    },
    Relate {
        slot: SlotId,
        from: Vec<Relation>,
        to: Vec<Relation>,
    },
    Shape {
        slot: SlotId,
        from: Option<finish::Shape>,
        to: Option<finish::Shape>,
    },
    Wall {
        slot: SlotId,
        from: Option<Wall>,
        to: Option<Wall>,
    },
    Mate {
        slot: SlotId,
        from: Option<Box<mount::Mate>>,
        to: Option<Box<mount::Mate>>,
    },
    Install {
        slot: SlotId,
        from: Option<mount::Installation>,
        to: Option<mount::Installation>,
    },
    Harness {
        slot: SlotId,
        from: Option<mount::Harness>,
        to: Option<mount::Harness>,
    },
    Service {
        slot: SlotId,
        from: mount::Service,
        to: mount::Service,
    },
    Key {
        slot: SlotId,
        from: Option<Text>,
        to: Option<Text>,
    },
}

impl DocOp {
    pub fn slot(&self) -> Option<SlotId> {
        match self {
            DocOp::Place { slot, .. }
            | DocOp::Remove { slot, .. }
            | DocOp::Move { slot, .. }
            | DocOp::Reparent { slot, .. }
            | DocOp::Override { slot, .. }
            | DocOp::Select { slot, .. }
            | DocOp::Declare { slot, .. }
            | DocOp::Relate { slot, .. }
            | DocOp::Wall { slot, .. }
            | DocOp::Hide { slot, .. }
            | DocOp::Support { slot, .. }
            | DocOp::Bind { slot, .. }
            | DocOp::Mount { slot, .. }
            | DocOp::Mate { slot, .. }
            | DocOp::Install { slot, .. }
            | DocOp::Harness { slot, .. }
            | DocOp::Service { slot, .. }
            | DocOp::Key { slot, .. }
            | DocOp::Shape { slot, .. } => Some(*slot),
            DocOp::Define { .. }
            | DocOp::Undefine { .. }
            | DocOp::Link { .. }
            | DocOp::Calibrate { .. } => None,
        }
    }

    pub fn definition(&self) -> Option<RevisionId> {
        match self {
            DocOp::Define { key, .. } | DocOp::Undefine { key, .. } => Some(*key),
            _ => None,
        }
    }

    pub fn inverse(&self) -> DocOp {
        match self {
            DocOp::Define { key, definition } => DocOp::Undefine {
                key: *key,
                was: definition.clone(),
            },
            DocOp::Undefine { key, was } => DocOp::Define {
                key: *key,
                definition: was.clone(),
            },
            DocOp::Place { slot, placement } => DocOp::Remove {
                slot: *slot,
                was: placement.clone(),
            },
            DocOp::Remove { slot, was } => DocOp::Place {
                slot: *slot,
                placement: was.clone(),
            },
            DocOp::Move { slot, from, to } => DocOp::Move {
                slot: *slot,
                from: *to,
                to: *from,
            },
            DocOp::Reparent { slot, from, to } => DocOp::Reparent {
                slot: *slot,
                from: *to,
                to: *from,
            },
            DocOp::Override {
                slot,
                path,
                from,
                to,
            } => DocOp::Override {
                slot: *slot,
                path: path.clone(),
                from: *to,
                to: *from,
            },
            DocOp::Select {
                slot,
                path,
                from,
                to,
            } => DocOp::Select {
                slot: *slot,
                path: path.clone(),
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Hide {
                slot,
                path,
                from,
                to,
            } => DocOp::Hide {
                slot: *slot,
                path: path.clone(),
                from: *to,
                to: *from,
            },
            DocOp::Bind { slot, from, to } => DocOp::Bind {
                slot: *slot,
                from: *to,
                to: *from,
            },
            DocOp::Link { from, to } => DocOp::Link {
                from: *to,
                to: *from,
            },
            DocOp::Mount { slot, from, to } => DocOp::Mount {
                slot: *slot,
                from: *to,
                to: *from,
            },
            DocOp::Declare { slot, from, to } => DocOp::Declare {
                slot: *slot,
                from: *to,
                to: *from,
            },
            DocOp::Calibrate { from, to } => DocOp::Calibrate {
                from: *to,
                to: *from,
            },
            DocOp::Support { slot, from, to } => DocOp::Support {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Relate { slot, from, to } => DocOp::Relate {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Wall { slot, from, to } => DocOp::Wall {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Shape { slot, from, to } => DocOp::Shape {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Mate { slot, from, to } => DocOp::Mate {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Install { slot, from, to } => DocOp::Install {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Harness { slot, from, to } => DocOp::Harness {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Service { slot, from, to } => DocOp::Service {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
            DocOp::Key { slot, from, to } => DocOp::Key {
                slot: *slot,
                from: to.clone(),
                to: from.clone(),
            },
        }
    }

    pub fn apply(&self, doc: &mut Document) -> Result<DocOp, DocError> {
        match self {
            DocOp::Define { key, definition } => {
                if doc.definitions.contains_key(key) {
                    return Err(DocError::Exists(key.pid()));
                }
                check_definition(doc, *key, definition)?;
                doc.definitions.insert(*key, definition.clone());
                Ok(DocOp::Undefine {
                    key: *key,
                    was: definition.clone(),
                })
            }
            DocOp::Undefine { key, was } => {
                match doc.definitions.get(key) {
                    None => return Err(DocError::Missing(key.pid())),
                    Some(held) if held != was => return Err(DocError::Changed(key.pid())),
                    Some(_) if doc.in_use(*key) => return Err(DocError::InUse(key.pid())),
                    Some(_) => {}
                }
                doc.definitions.remove(key);
                Ok(DocOp::Define {
                    key: *key,
                    definition: was.clone(),
                })
            }
            DocOp::Place { slot, placement } => {
                if doc.placements.contains_key(slot) {
                    return Err(DocError::Exists(slot.pid()));
                }
                check_placement(doc, *slot, placement)?;
                doc.placements.insert(*slot, placement.clone());
                Ok(DocOp::Remove {
                    slot: *slot,
                    was: placement.clone(),
                })
            }
            DocOp::Remove { slot, was } => {
                match doc.placements.get(slot) {
                    None => return Err(DocError::Missing(slot.pid())),
                    Some(held) if held != was => return Err(DocError::Changed(slot.pid())),
                    Some(_)
                        if doc.canvas.is_some_and(|l| l.slot == *slot)
                            || doc.placements.values().any(|p| {
                                p.parent == Some(*slot)
                                    || p.mount.is_some_and(|m| m.attached && m.support == *slot)
                            }) =>
                    {
                        return Err(DocError::InUse(slot.pid()));
                    }
                    Some(_) => {}
                }
                doc.placements.remove(slot);
                Ok(DocOp::Place {
                    slot: *slot,
                    placement: was.clone(),
                })
            }
            DocOp::Move { slot, from, to } => {
                check_pose(to)?;
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.pose != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                placement.pose = *to;
                Ok(DocOp::Move {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Reparent { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if held.parent != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                if !held.relations.is_empty() && from != to {
                    return Err(DocError::Invalid(
                        "a part held by relations keeps its frame parent",
                    ));
                }
                if held.mount.is_some() && to.is_some() {
                    return Err(DocError::Invalid("a mounted placement has no frame parent"));
                }
                if let Some(parent) = to {
                    check_parent(doc, *slot, *parent)?;
                }
                if let Some(placement) = doc.placements.get_mut(slot) {
                    placement.parent = *to;
                }
                Ok(DocOp::Reparent {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Override {
                slot,
                path,
                from,
                to,
            } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if slot_at(doc, held.definition, path).is_none() {
                    return Err(DocError::Invalid(
                        "an override names an occurrence below its placement",
                    ));
                }
                if let Some(pose) = to {
                    check_pose(pose)?;
                }
                if held.override_of(path).copied() != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                if from.is_none() && to.is_some() && held.overrides.len() >= MAX_OVERRIDES {
                    return Err(DocError::Invalid("a placement holds at most 64 overrides"));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                let at = placement
                    .overrides
                    .binary_search_by(|o| o.path.as_slice().cmp(path.as_slice()));
                match (at, to) {
                    (Ok(i), Some(pose)) => placement.overrides[i].pose = *pose,
                    (Ok(i), None) => {
                        placement.overrides.remove(i);
                    }
                    (Err(i), Some(pose)) => placement.overrides.insert(
                        i,
                        Override {
                            path: path.clone(),
                            pose: *pose,
                        },
                    ),
                    (Err(_), None) => {}
                }
                Ok(DocOp::Override {
                    slot: *slot,
                    path: path.clone(),
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Select {
                slot,
                path,
                from,
                to,
            } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if let Some(chosen) = to {
                    behavior::check_selection(doc, held, path, chosen)?;
                }
                if held.behavior_of(path) != from.as_ref() {
                    return Err(DocError::Changed(slot.pid()));
                }
                if from.is_none() && to.is_some() && held.behaviors.len() >= MAX_SELECTIONS {
                    return Err(DocError::Invalid(
                        "a placement holds at most 64 behavior selections",
                    ));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                let at = placement
                    .behaviors
                    .binary_search_by(|s| s.path.as_slice().cmp(path.as_slice()));
                match (at, to) {
                    (Ok(i), Some(chosen)) => placement.behaviors[i].behavior = chosen.clone(),
                    (Ok(i), None) => {
                        placement.behaviors.remove(i);
                    }
                    (Err(i), Some(chosen)) => placement.behaviors.insert(
                        i,
                        Selection {
                            path: path.clone(),
                            behavior: chosen.clone(),
                        },
                    ),
                    (Err(_), None) => {}
                }
                Ok(DocOp::Select {
                    slot: *slot,
                    path: path.clone(),
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Hide {
                slot,
                path,
                from,
                to,
            } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if slot_at(doc, held.definition, path).is_none() {
                    return Err(DocError::Invalid(
                        "a hidden occurrence is one below its placement",
                    ));
                }
                let at = held.hidden.binary_search(path);
                if at.is_ok() != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                if !*from && *to && held.hidden.len() >= MAX_OVERRIDES {
                    return Err(DocError::Invalid(
                        "a placement hides at most 64 occurrences",
                    ));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                match (at, *to) {
                    (Err(i), true) => placement.hidden.insert(i, path.clone()),
                    (Ok(i), false) => {
                        placement.hidden.remove(i);
                    }
                    _ => {}
                }
                Ok(DocOp::Hide {
                    slot: *slot,
                    path: path.clone(),
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Bind { slot, from, to } => {
                if to.is_some_and(RecordId::is_nil) {
                    return Err(DocError::Invalid("a Record binding needs an identity"));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.record != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                placement.record = *to;
                Ok(DocOp::Bind {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Link { from, to } => {
                if doc.canvas != *from {
                    return Err(DocError::Changed(doc.id.pid()));
                }
                if let Some(link) = to {
                    check_link(doc, link)?;
                }
                doc.canvas = *to;
                Ok(DocOp::Link {
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Mount { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if held.mount != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                if let Some(mount) = to {
                    check_mount(doc, *slot, held.parent, mount)?;
                }
                if let Some(placement) = doc.placements.get_mut(slot) {
                    placement.mount = *to;
                }
                Ok(DocOp::Mount {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Declare { slot, from, to } => {
                if let Some(unit) = to {
                    check_unit(unit)?;
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.unit != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                placement.unit = *to;
                Ok(DocOp::Declare {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Calibrate { from, to } => {
                check_calibration(to)?;
                if doc.calibration != *from {
                    return Err(DocError::Changed(doc.id.pid()));
                }
                doc.calibration = *to;
                Ok(DocOp::Calibrate {
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Support { slot, from, to } => {
                if let Some(support) = to {
                    support::check_support(support)?;
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.support != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                placement.support = to.clone();
                Ok(DocOp::Support {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Relate { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if held.relations != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                relation::check(doc, *slot, held, to)?;
                if let Some(placement) = doc.placements.get_mut(slot) {
                    placement.relations = to.clone();
                }
                Ok(DocOp::Relate {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Shape { slot, from, to } => {
                if let Some(shape) = to {
                    finish::check(shape)?;
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.shape != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                placement.shape = to.clone();
                Ok(DocOp::Shape {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Wall { slot, from, to } => {
                if let Some(wall) = to {
                    check_wall(wall)?;
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.wall != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                placement.wall = to.clone();
                Ok(DocOp::Wall {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Mate { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if let Some(mate) = to {
                    mount::check_mate(doc, held, mate)?;
                }
                let Some(named) = from.as_ref().or(to.as_ref()) else {
                    return Ok(self.clone());
                };
                let key = named.key();
                if let (Some(from), Some(to)) = (from, to)
                    && from.key() != to.key()
                {
                    return Err(DocError::Invalid(
                        "a mate edit keeps the occurrences it pairs",
                    ));
                }
                if held.mate_of(key) != from.as_deref() {
                    return Err(DocError::Changed(slot.pid()));
                }
                if from.is_none() && to.is_some() && held.mates.len() >= mount::MAX_MATES {
                    return Err(DocError::Invalid("a placement holds at most 64 mates"));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                let at = placement.mates.binary_search_by(|m| m.key().cmp(&key));
                match (at, to.as_deref()) {
                    (Ok(i), Some(mate)) => placement.mates[i] = mate.clone(),
                    (Ok(i), None) => {
                        placement.mates.remove(i);
                    }
                    (Err(i), Some(mate)) => placement.mates.insert(i, mate.clone()),
                    (Err(_), None) => {}
                }
                Ok(DocOp::Mate {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Install { slot, from, to } => {
                if let Some(installation) = to {
                    mount::check_install(doc, *slot, installation)?;
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if placement.installation != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                mount::check_service(to.as_ref(), &placement.service)?;
                placement.installation = to.clone();
                Ok(DocOp::Install {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Harness { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if let Some(harness) = to {
                    mount::check_harness(doc, held, harness)?;
                }
                if held.harness != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                placement.harness = to.clone();
                Ok(DocOp::Harness {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Service { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if held.service != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                mount::check_service(held.installation.as_ref(), to)?;
                mount::check_service_elsewhere(doc, *slot, to)?;
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                placement.service = to.clone();
                Ok(DocOp::Service {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            DocOp::Key { slot, from, to } => {
                let held = doc
                    .placements
                    .get(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                if held.key != *from {
                    return Err(DocError::Changed(slot.pid()));
                }
                if let Some(key) = to {
                    check_key(doc, *slot, key)?;
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(slot.pid()))?;
                placement.key = to.clone();
                Ok(DocOp::Key {
                    slot: *slot,
                    from: to.clone(),
                    to: from.clone(),
                })
            }
        }
    }
}

pub fn inverses(ops: &[DocOp]) -> Vec<DocOp> {
    ops.iter().rev().map(DocOp::inverse).collect()
}

pub fn apply_all(doc: &mut Document, ops: &[DocOp]) -> Result<Vec<DocOp>, (usize, DocError)> {
    let mut inverses = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        match op.apply(doc) {
            Ok(inverse) => inverses.push(inverse),
            Err(e) => {
                for inverse in inverses.iter().rev() {
                    let _ = inverse.apply(doc);
                }
                return Err((i, e));
            }
        }
    }
    inverses.reverse();
    Ok(inverses)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str) -> Definition {
        Definition {
            part: ObjectId::generate(),
            name: Text::from(name),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: BTreeMap::new(),
        }
    }

    fn at(x: i128, scale: u8) -> Pose {
        Pose::at([
            Coordinate::typed(Decimal { mantissa: x, scale }),
            Coordinate::binary(0.0),
            Coordinate::binary(0.0),
        ])
    }

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn decimals_read_as_typed() {
        let d = |mantissa, scale| Decimal { mantissa, scale }.to_string();
        assert_eq!(d(0, 0), "0");
        assert_eq!(d(125, 3), "0.125");
        assert_eq!(d(-2, 3), "-0.002");
        assert_eq!(d(-1250, 3), "-1.250");
        assert_eq!(d(42, 0), "42");
        let typed = Decimal {
            mantissa: 125,
            scale: 2,
        };
        assert_eq!(
            typed.rescale(3),
            Some(Decimal {
                mantissa: 1250,
                scale: 3
            })
        );
        assert_eq!(typed.rescale(1), None);
        assert_eq!(typed.to_f64(), 1.25);
    }

    #[test]
    fn every_op_returns_the_inverse_that_restores_the_document() {
        let mut doc = Document::new();
        let screw = RevisionId::generate();
        let (slot, other) = (SlotId::generate(), SlotId::generate());
        let ops = [
            DocOp::Define {
                key: screw,
                definition: part("Screw"),
            },
            DocOp::Place {
                slot,
                placement: Placement::new(screw, at(0, 0)),
            },
            DocOp::Place {
                slot: other,
                placement: Placement::new(screw, at(1, 0)),
            },
            DocOp::Move {
                slot,
                from: at(0, 0),
                to: at(125, 3).turned_to(from_degrees([0.0, 0.0, 30.0])),
            },
            DocOp::Reparent {
                slot,
                from: None,
                to: Some(other),
            },
            DocOp::Bind {
                slot,
                from: None,
                to: Some(RecordId::generate()),
            },
        ];
        let before = doc.clone();
        let inverses = apply_all(&mut doc, &ops).expect("applies");
        assert_eq!(super::inverses(&ops), inverses, "known from the ops alone");
        assert_eq!(doc.placements[&slot].pose.metres()[0], 0.125);
        assert_eq!(doc.placements[&slot].parent, Some(other));
        assert!(doc.validate().is_ok());
        assert!(close(
            doc.frame(slot).expect("framed").metres(),
            [1.125, 0.0, 0.0]
        ));
        apply_all(&mut doc, &inverses).expect("the inverses apply");
        assert_eq!(doc, before);
    }

    #[test]
    fn a_stale_op_is_refused_and_a_refused_unit_changes_nothing() {
        let mut doc = grid(4, 2);
        let slot = *doc.placements.keys().next().expect("a placement");
        let pose = doc.placements[&slot].pose;
        let before = doc.clone();
        let stale = DocOp::Move {
            slot,
            from: at(7, 0),
            to: at(8, 0),
        };
        assert_eq!(stale.apply(&mut doc), Err(DocError::Changed(slot.pid())));
        let unit = [
            DocOp::Move {
                slot,
                from: pose,
                to: at(1, 0),
            },
            stale,
        ];
        assert!(matches!(apply_all(&mut doc, &unit), Err((1, _))));
        assert_eq!(doc, before, "the first move was rolled back");
        let used = doc.placements[&slot].definition;
        let was = doc.definitions[&used].clone();
        assert_eq!(
            DocOp::Undefine { key: used, was }.apply(&mut doc),
            Err(DocError::InUse(used.pid()))
        );
    }

    #[test]
    fn the_grid_has_its_count_and_is_valid() {
        let doc = grid(10_000, 100);
        assert_eq!(doc.placements.len(), 10_000);
        assert_eq!(doc.definitions.len(), 100);
        assert!(doc.validate().is_ok());
    }

    #[test]
    fn an_assembly_placed_twice_takes_a_local_override_and_its_undo() {
        let (mut doc, ids) = bracket_assembly();
        assert!(doc.validate().is_ok());
        let screw_in = |placement| Occurrence {
            placement,
            path: vec![ids.bolt],
        };
        let (a, b) = (screw_in(ids.first), screw_in(ids.second));
        let first = doc.resolve(&a).expect("the first screw");
        let second = doc.resolve(&b).expect("the second screw");
        assert_eq!(first.definition, ids.screw);
        assert!(close(to_degrees(first.pose.rotation), SCREW_TURN));
        assert!(close(first.pose.metres(), [0.0, 0.0, 0.04]));
        assert!(close(second.pose.metres(), [0.5, 0.0, 0.04]));
        assert_eq!(doc.occurrences(ids.first).expect("expanded").len(), 3);

        let turned = first.own.turned_to(from_degrees([90.0, 0.0, 45.0]));
        let inverse = DocOp::Override {
            slot: ids.first,
            path: a.path.clone(),
            from: None,
            to: Some(turned),
        }
        .apply(&mut doc)
        .expect("overridden");
        let overridden = doc.resolve(&a).expect("the first screw");
        assert!(overridden.overridden);
        assert!(close(
            to_degrees(overridden.pose.rotation),
            [90.0, 0.0, 45.0]
        ));
        assert_eq!(
            doc.resolve(&b).expect("the second screw"),
            second,
            "untouched"
        );
        assert!(doc.validate().is_ok());

        inverse.apply(&mut doc).expect("undone");
        assert_eq!(doc.resolve(&a).expect("the first screw"), first);
        assert!(doc.placements[&ids.first].overrides.is_empty());
    }

    #[test]
    fn an_occurrence_hidden_in_one_placement_stays_shown_in_the_other() {
        let (mut doc, ids) = bracket_assembly();
        let bolt = vec![ids.bolt];
        let hide = DocOp::Hide {
            slot: ids.first,
            path: bolt.clone(),
            from: false,
            to: true,
        };
        let inverse = hide.apply(&mut doc).expect("hidden");
        assert_eq!(inverse, hide.inverse());
        assert!(doc.hidden(&Occurrence {
            placement: ids.first,
            path: bolt.clone(),
        }));
        assert!(!doc.hidden(&Occurrence {
            placement: ids.second,
            path: bolt.clone(),
        }));
        assert!(!doc.hidden(&Occurrence::top(ids.first)));
        assert!(doc.validate().is_ok());
        assert_eq!(
            hide.apply(&mut doc),
            Err(DocError::Changed(ids.first.pid()))
        );
        assert!(matches!(
            DocOp::Hide {
                slot: ids.first,
                path: vec![SlotId::generate()],
                from: false,
                to: true,
            }
            .apply(&mut doc),
            Err(DocError::Invalid(_))
        ));
        inverse.apply(&mut doc).expect("shown again");
        assert!(doc.placements[&ids.first].hidden.is_empty());
    }

    #[test]
    fn cycles_and_bounds_are_refused() {
        let (mut doc, ids) = bracket_assembly();
        let mut looped = doc.definitions[&ids.assembly].clone();
        looped.slots.insert(
            SlotId::generate(),
            Slot {
                definition: ids.assembly,
                pose: Pose::IDENTITY,
                parent: None,
            },
        );
        let was = doc.definitions[&ids.assembly].clone();
        doc.definitions.insert(ids.assembly, looped);
        assert_eq!(doc.validate(), Err(DocError::Cycle(ids.assembly.pid())));
        doc.definitions.insert(ids.assembly, was);

        let mut below = ids.screw;
        let mut refused = None;
        for level in 0..MAX_DEPTH + 1 {
            let key = RevisionId::generate();
            let mut d = part("Level");
            d.slots.insert(
                SlotId::generate(),
                Slot {
                    definition: below,
                    pose: Pose::IDENTITY,
                    parent: None,
                },
            );
            match (DocOp::Define { key, definition: d }).apply(&mut doc) {
                Ok(_) => below = key,
                Err(e) => {
                    refused = Some((level, e));
                    break;
                }
            }
        }
        assert_eq!(
            refused,
            Some((
                MAX_DEPTH,
                DocError::Invalid("an assembly nests at most 16 levels")
            ))
        );

        let reparent = |slot, to| DocOp::Reparent {
            slot,
            from: None,
            to: Some(to),
        };
        reparent(ids.second, ids.first)
            .apply(&mut doc)
            .expect("parented");
        assert_eq!(
            reparent(ids.first, ids.second).apply(&mut doc),
            Err(DocError::Cycle(ids.first.pid()))
        );
        assert!(matches!(
            DocOp::Remove {
                slot: ids.first,
                was: doc.placements[&ids.first].clone(),
            }
            .apply(&mut doc),
            Err(DocError::InUse(_))
        ));
    }

    #[test]
    fn occurrences_intern_as_rows_and_read_back() {
        let (doc, ids) = bracket_assembly();
        let mut rows = Occurrences::new();
        let all: Vec<Occurrence> = [ids.first, ids.second]
            .into_iter()
            .flat_map(|p| doc.occurrences(p).expect("expanded"))
            .collect();
        assert_eq!(all.len(), 6);
        let interned: Vec<u32> = all.iter().map(|o| rows.row(o).expect("a row")).collect();
        assert_eq!(rows.len(), 6, "a parent row and a slot give one row");
        for (o, row) in all.iter().zip(&interned) {
            assert_eq!(rows.occurrence(*row).as_ref(), Some(o));
            assert_eq!(rows.find(o), Some(*row));
            assert_eq!(rows.row(o), Ok(*row), "interned once");
        }
        let deep = Occurrence {
            placement: ids.first,
            path: vec![ids.plate; MAX_DEPTH + 1],
        };
        assert!(rows.row(&deep).is_err());
    }
}
