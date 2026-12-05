//! The encoding of model documents, their edits and the store's records, in the journal's
//! explicit format ([`crate::codec`]): tags are never reused or renumbered, and a change of
//! layout takes a new tag.

use std::collections::BTreeMap;

use lince_scene::doc::{
    Behavior, BehaviorModel, Calibration, CanvasLink, Cardinality, Coordinate, Decimal,
    Definition, DefinitionKind, Direction, DocOp, Field, FrameUnit, Interface, MAX_SCALE,
    NO_ROTATION, NamedSelection, Override, Parameter, ParameterSpec, Placement, Port, Pose,
    Provenance, Selection, Slot, SourceEdit, Support,
};
use lince_scene::ids::{DocumentId, ObjectId, OccurrenceId, PortId, RecordId, RevisionId, SlotId};
use lince_scene::model::{Text, WorldPos};
use lince_scene::pid::Pid;

use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};

/// A BLAKE3 digest.
pub type Hash = [u8; 32];

/// Appends a signed 128-bit integer, zigzag then LEB128.
pub fn put_i128(w: &mut Writer<'_>, v: i128) {
    let mut z = ((v << 1) ^ (v >> 127)) as u128;
    while z >= 0x80 {
        w.u8((z as u8) | 0x80);
        z >>= 7;
    }
    w.u8(z as u8);
}

/// Reads what [`put_i128`] wrote.
pub fn get_i128(r: &mut Reader<'_>) -> Decoded<i128> {
    let mut z = 0u128;
    for i in 0..19 {
        let b = r.u8()?;
        z |= u128::from(b & 0x7F) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(((z >> 1) as i128) ^ -((z & 1) as i128));
        }
    }
    Err(DecodeError::Varint)
}

/// Appends a digest as its 32 bytes.
pub fn put_hash(w: &mut Writer<'_>, hash: &Hash) {
    w.buf.extend_from_slice(hash);
}

/// Reads a digest.
pub fn get_hash(r: &mut Reader<'_>) -> Decoded<Hash> {
    r.array()
}

fn bad(what: &'static str, tag: u8) -> DecodeError {
    DecodeError::Tag { what, tag }
}

/// The kinds of id are their 16 bytes, as a `Pid` is.
macro_rules! id_codec {
    ($($kind:ident),*) => {$(
        impl Codec for $kind {
            fn put(&self, w: &mut Writer<'_>) {
                w.pid(self.0);
            }
            fn get(r: &mut Reader<'_>) -> Decoded<Self> {
                Ok($kind(r.pid()?))
            }
        }
    )*};
}

id_codec!(
    DocumentId,
    ObjectId,
    OccurrenceId,
    RecordId,
    RevisionId,
    SlotId,
    PortId
);

impl Codec for Decimal {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(self.scale);
        put_i128(w, self.mantissa);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let scale = r.u8()?;
        if scale > MAX_SCALE {
            return Err(bad("decimal scale", scale));
        }
        Ok(Decimal {
            mantissa: get_i128(r)?,
            scale,
        })
    }
}

/// A frame's unit: its exact metres (stage 007).
impl Codec for FrameUnit {
    fn put(&self, w: &mut Writer<'_>) {
        self.metres.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(FrameUnit { metres: r.get()? })
    }
}

/// A canvas calibration: the canvas unit's metres, then the magnification (stage 007).
impl Codec for Calibration {
    fn put(&self, w: &mut Writer<'_>) {
        self.canvas.put(w);
        self.magnification.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Calibration {
            canvas: r.get()?,
            magnification: r.get()?,
        })
    }
}

impl Codec for Coordinate {
    fn put(&self, w: &mut Writer<'_>) {
        w.f64(self.metres);
        w.put(&self.typed);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Coordinate {
            metres: r.f64()?,
            typed: r.get()?,
        })
    }
}

fn get_metres(r: &mut Reader<'_>) -> Decoded<[Coordinate; 3]> {
    Ok([r.get()?, r.get()?, r.get()?])
}

/// What a pose holds beside its place: a rotation, a scale other than one.
const TURNED: u8 = 1;
const SCALED: u8 = 2;

/// A pose: a flags byte, its cell and offset, its typed decimals, then its rotation and its
/// scale only when they are not the identity's, so a move that only translates stays as small
/// as the first layout's.
impl Codec for Pose {
    fn put(&self, w: &mut Writer<'_>) {
        let turned = self.rotation != NO_ROTATION;
        let scaled = self.scale != 1.0;
        let flags = (if turned { TURNED } else { 0 }) | (if scaled { SCALED } else { 0 });
        w.u8(flags);
        self.at.put(w);
        for typed in &self.typed {
            w.put(typed);
        }
        if turned {
            for v in self.rotation {
                w.f64(v);
            }
        }
        if scaled {
            w.f64(self.scale);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let flags = r.u8()?;
        if flags & !(TURNED | SCALED) != 0 {
            return Err(bad("pose flags", flags));
        }
        let at = WorldPos::get(r)?;
        let typed = [r.get()?, r.get()?, r.get()?];
        let rotation = if flags & TURNED != 0 {
            [r.f64()?, r.f64()?, r.f64()?, r.f64()?]
        } else {
            NO_ROTATION
        };
        let scale = if flags & SCALED != 0 { r.f64()? } else { 1.0 };
        Ok(Pose {
            at,
            typed,
            rotation,
            scale,
        })
    }
}

impl Codec for Slot {
    fn put(&self, w: &mut Writer<'_>) {
        self.definition.put(w);
        self.pose.put(w);
        w.put(&self.parent);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Slot {
            definition: r.get()?,
            pose: r.get()?,
            parent: r.get()?,
        })
    }
}

impl Codec for Override {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.path);
        self.pose.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Override {
            path: r.get()?,
            pose: r.get()?,
        })
    }
}

/// A definition's slots, in key order.
pub fn put_slots(w: &mut Writer<'_>, slots: &BTreeMap<SlotId, Slot>) {
    w.var(slots.len() as u64);
    for (id, slot) in slots {
        id.put(w);
        slot.put(w);
    }
}

/// Reads what [`put_slots`] wrote.
pub fn get_slots(r: &mut Reader<'_>) -> Decoded<BTreeMap<SlotId, Slot>> {
    let n = r.count(16)?;
    let mut slots = BTreeMap::new();
    for _ in 0..n {
        let id: SlotId = r.get()?;
        let slot: Slot = r.get()?;
        if slots.insert(id, slot).is_some() {
            return Err(bad("repeated slot", 0));
        }
    }
    Ok(slots)
}

/// A 32-bit count written as a LEB128 varint.
fn put_u32(w: &mut Writer<'_>, v: u32) {
    w.var(u64::from(v));
}

fn get_u32(r: &mut Reader<'_>) -> Decoded<u32> {
    u32::try_from(r.var()?).map_err(|_| DecodeError::Length)
}

impl Codec for Direction {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Direction::Input => 1,
            Direction::Output => 2,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            1 => Ok(Direction::Input),
            2 => Ok(Direction::Output),
            tag => Err(bad("port direction", tag)),
        }
    }
}

impl Codec for Port {
    fn put(&self, w: &mut Writer<'_>) {
        self.id.put(w);
        w.text(&self.name);
        self.direction.put(w);
        w.text(&self.signal);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Port {
            id: r.get()?,
            name: r.text()?,
            direction: r.get()?,
            signal: r.text()?,
        })
    }
}

impl Codec for Interface {
    fn put(&self, w: &mut Writer<'_>) {
        put_u32(w, self.revision);
        w.put(&self.ports);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Interface {
            revision: get_u32(r)?,
            ports: r.get()?,
        })
    }
}

impl Codec for Provenance {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Provenance::Authored => 1,
            Provenance::Imported => 2,
            Provenance::Calibrated => 3,
            Provenance::Reduced => 4,
            Provenance::Derived => 5,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            1 => Ok(Provenance::Authored),
            2 => Ok(Provenance::Imported),
            3 => Ok(Provenance::Calibrated),
            4 => Ok(Provenance::Reduced),
            5 => Ok(Provenance::Derived),
            tag => Err(bad("provenance", tag)),
        }
    }
}

impl Codec for ParameterSpec {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        w.text(&self.unit);
        self.min.put(w);
        self.max.put(w);
        self.default.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(ParameterSpec {
            name: r.text()?,
            unit: r.text()?,
            min: r.get()?,
            max: r.get()?,
            default: r.get()?,
        })
    }
}

impl Codec for BehaviorModel {
    fn put(&self, w: &mut Writer<'_>) {
        self.device.put(w);
        put_u32(w, self.interface);
        w.text(&self.domain);
        w.text(&self.evaluator);
        put_u32(w, self.version);
        self.provenance.put(w);
        w.put(&self.parameters);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(BehaviorModel {
            device: r.get()?,
            interface: get_u32(r)?,
            domain: r.text()?,
            evaluator: r.text()?,
            version: get_u32(r)?,
            provenance: r.get()?,
            parameters: r.get()?,
        })
    }
}

impl Codec for Parameter {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        self.value.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Parameter {
            name: r.text()?,
            value: r.get()?,
        })
    }
}

impl Codec for Behavior {
    fn put(&self, w: &mut Writer<'_>) {
        self.model.put(w);
        self.revision.put(w);
        w.put(&self.parameters);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Behavior {
            model: r.get()?,
            revision: r.get()?,
            parameters: r.get()?,
        })
    }
}

impl Codec for Selection {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.path);
        self.behavior.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Selection {
            path: r.get()?,
            behavior: r.get()?,
        })
    }
}

/// Kinds of definition: tags 0 to 2 are stage 005b's; 3 (a device) and 4 (a behavior model)
/// are stage 006's.
impl Codec for DefinitionKind {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            DefinitionKind::Part => w.u8(0),
            DefinitionKind::Material { grade } => {
                w.u8(1);
                w.text(grade);
            }
            DefinitionKind::Unit { symbol } => {
                w.u8(2);
                w.text(symbol);
            }
            DefinitionKind::Device { interface } => {
                w.u8(3);
                interface.put(w);
            }
            DefinitionKind::Behavior(model) => {
                w.u8(4);
                model.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            0 => Ok(DefinitionKind::Part),
            1 => Ok(DefinitionKind::Material { grade: r.text()? }),
            2 => Ok(DefinitionKind::Unit { symbol: r.text()? }),
            3 => Ok(DefinitionKind::Device {
                interface: r.get()?,
            }),
            4 => Ok(DefinitionKind::Behavior(r.get()?)),
            tag => Err(bad("definition kind", tag)),
        }
    }
}

/// A definition as stage 005b wrote it: no slots (the ops of tags 1 and 2).
fn definition_v1(r: &mut Reader<'_>) -> Decoded<Definition> {
    Ok(Definition {
        part: r.get()?,
        name: r.text()?,
        kind: r.get()?,
        source: r.get()?,
        requires: r.get()?,
        local_only: r.bool()?,
        slots: BTreeMap::new(),
    })
}

impl Codec for Definition {
    fn put(&self, w: &mut Writer<'_>) {
        self.part.put(w);
        w.text(&self.name);
        w.put(&self.kind);
        w.put(&self.source);
        w.put(&self.requires);
        w.bool(self.local_only);
        put_slots(w, &self.slots);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut definition = definition_v1(r)?;
        definition.slots = get_slots(r)?;
        Ok(definition)
    }
}

/// A placement as stage 005b wrote it: a definition, three coordinates and a Record (the ops
/// of tags 3 and 4).
fn placement_v1(r: &mut Reader<'_>) -> Decoded<Placement> {
    let definition: RevisionId = r.get()?;
    let metres = get_metres(r)?;
    let record: Option<RecordId> = r.get()?;
    Ok(Placement {
        record,
        ..Placement::new(definition, Pose::at(metres))
    })
}

/// A placement as stage 005c wrote it: no behavior selections (the ops of tags 10 and 11, which
/// still carry a placement that selects none).
fn put_placement_v2(w: &mut Writer<'_>, p: &Placement) {
    p.definition.put(w);
    p.pose.put(w);
    w.put(&p.parent);
    w.put(&p.record);
    w.put(&p.overrides);
}

/// Reads what [`put_placement_v2`] wrote.
fn placement_v2(r: &mut Reader<'_>) -> Decoded<Placement> {
    Ok(Placement {
        definition: r.get()?,
        pose: r.get()?,
        parent: r.get()?,
        record: r.get()?,
        overrides: r.get()?,
        behaviors: Vec::new(),
        unit: None,
        support: None,
    })
}

/// A placement with its behavior selections and no unit, as stage 006 wrote it (the ops of tags
/// 16 and 17, which still carry a placement that declares none).
fn put_placement_v3(w: &mut Writer<'_>, p: &Placement) {
    put_placement_v2(w, p);
    w.put(&p.behaviors);
}

/// Reads what [`put_placement_v3`] wrote.
fn placement_v3(r: &mut Reader<'_>) -> Decoded<Placement> {
    let mut placement = placement_v2(r)?;
    placement.behaviors = r.get()?;
    Ok(placement)
}

/// A placement with its behavior selections and the unit its frame declares (stage 007; the ops
/// of tags 20 and 21).
impl Codec for Placement {
    fn put(&self, w: &mut Writer<'_>) {
        put_placement_v3(w, self);
        w.put(&self.unit);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut placement = placement_v3(r)?;
        placement.unit = r.get()?;
        Ok(placement)
    }
}

/// A placement with its support (stage 013; the ops of tags 35 and 36): stage 007's layout, then
/// the support.
fn put_placement_v5(w: &mut Writer<'_>, p: &Placement) {
    p.put(w);
    w.put(&p.support);
}

/// Reads what [`put_placement_v5`] wrote.
fn placement_v5(r: &mut Reader<'_>) -> Decoded<Placement> {
    let mut placement: Placement = r.get()?;
    placement.support = r.get()?;
    Ok(placement)
}

/// A source edit of a support (stage 013): tag 0 reorders by a count of places, tag 1 splits a
/// face by its stable id.
impl Codec for SourceEdit {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            SourceEdit::Reorder { by } => {
                w.u8(0);
                put_u32(w, *by);
            }
            SourceEdit::Split { face } => {
                w.u8(1);
                put_u32(w, *face);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            0 => Ok(SourceEdit::Reorder { by: get_u32(r)? }),
            1 => Ok(SourceEdit::Split { face: get_u32(r)? }),
            tag => Err(bad("source edit", tag)),
        }
    }
}

/// A selector's cardinality (stage 013): 0 one face, 1 any number.
impl Codec for Cardinality {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Cardinality::One => 0,
            Cardinality::Many => 1,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            0 => Ok(Cardinality::One),
            1 => Ok(Cardinality::Many),
            tag => Err(bad("cardinality", tag)),
        }
    }
}

/// A named selection (stage 013): its name, its faces by stable id, its cardinality, the
/// revision it resolved at and its last pose.
impl Codec for NamedSelection {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        w.var(self.faces.len() as u64);
        for face in &self.faces {
            put_u32(w, *face);
        }
        self.cardinality.put(w);
        put_u32(w, self.revision);
        self.last.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let name = r.text()?;
        let n = r.count(1)?;
        let faces = (0..n)
            .map(|_| get_u32(r))
            .collect::<Decoded<Vec<u32>>>()?;
        Ok(NamedSelection {
            name,
            faces,
            cardinality: r.get()?,
            revision: get_u32(r)?,
            last: r.get()?,
        })
    }
}

/// A placement's support (stage 013): its source edits, then its named selections.
impl Codec for Support {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.edits);
        w.put(&self.named);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Support {
            edits: r.get()?,
            named: r.get()?,
        })
    }
}

impl Codec for CanvasLink {
    fn put(&self, w: &mut Writer<'_>) {
        self.slot.put(w);
        w.pid(self.room);
        w.pid(self.placement);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(CanvasLink {
            slot: r.get()?,
            room: r.pid()?,
            placement: r.pid()?,
        })
    }
}

/// Tags of model ops. Tags 1 to 5 are stage 005b's layouts, still read; ops are written with
/// tags 6 to 21. A placement that selects no behavior is placed and removed with tags 10 and
/// 11, as stage 005c wrote it; one that selects some takes tags 16 and 17, and a selection is
/// tag 15 (stage 006). A placement whose frame declares a unit takes tags 20 and 21; declaring
/// a unit is tag 18 and calibrating the canvas tag 19 (stage 007). A placement with a support
/// takes tags 35 and 36, and a support edit is tag 34 (stage 013). Reserved ranges while the
/// stages land: 15–17 (stage 006), 18–21 (stage 007), 22–24 (stage 022), 28–30, 31–33 and 34–36
/// (stage 013). Never reuse one for another layout.
impl Codec for DocOp {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            DocOp::Bind { slot, from, to } => {
                w.u8(6);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Link { from, to } => {
                w.u8(7);
                w.put(from);
                w.put(to);
            }
            DocOp::Define { key, definition } => {
                w.u8(8);
                key.put(w);
                definition.put(w);
            }
            DocOp::Undefine { key, was } => {
                w.u8(9);
                key.put(w);
                was.put(w);
            }
            DocOp::Place { slot, placement } => {
                if placement.support.is_some() {
                    w.u8(35);
                    slot.put(w);
                    put_placement_v5(w, placement);
                } else if placement.unit.is_some() {
                    w.u8(20);
                    slot.put(w);
                    placement.put(w);
                } else if placement.behaviors.is_empty() {
                    w.u8(10);
                    slot.put(w);
                    put_placement_v2(w, placement);
                } else {
                    w.u8(16);
                    slot.put(w);
                    put_placement_v3(w, placement);
                }
            }
            DocOp::Remove { slot, was } => {
                if was.support.is_some() {
                    w.u8(36);
                    slot.put(w);
                    put_placement_v5(w, was);
                } else if was.unit.is_some() {
                    w.u8(21);
                    slot.put(w);
                    was.put(w);
                } else if was.behaviors.is_empty() {
                    w.u8(11);
                    slot.put(w);
                    put_placement_v2(w, was);
                } else {
                    w.u8(17);
                    slot.put(w);
                    put_placement_v3(w, was);
                }
            }
            DocOp::Move { slot, from, to } => {
                w.u8(12);
                slot.put(w);
                from.put(w);
                to.put(w);
            }
            DocOp::Reparent { slot, from, to } => {
                w.u8(13);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Override {
                slot,
                path,
                from,
                to,
            } => {
                w.u8(14);
                slot.put(w);
                w.put(path);
                w.put(from);
                w.put(to);
            }
            DocOp::Select {
                slot,
                path,
                from,
                to,
            } => {
                w.u8(15);
                slot.put(w);
                w.put(path);
                w.put(from);
                w.put(to);
            }
            DocOp::Declare { slot, from, to } => {
                w.u8(18);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Calibrate { from, to } => {
                w.u8(19);
                from.put(w);
                to.put(w);
            }
            DocOp::Support { slot, from, to } => {
                w.u8(34);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => DocOp::Define {
                key: r.get()?,
                definition: definition_v1(r)?,
            },
            2 => DocOp::Undefine {
                key: r.get()?,
                was: definition_v1(r)?,
            },
            3 => DocOp::Place {
                slot: r.get()?,
                placement: placement_v1(r)?,
            },
            4 => DocOp::Remove {
                slot: r.get()?,
                was: placement_v1(r)?,
            },
            5 => DocOp::Move {
                slot: r.get()?,
                from: Pose::at(get_metres(r)?),
                to: Pose::at(get_metres(r)?),
            },
            6 => DocOp::Bind {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            7 => DocOp::Link {
                from: r.get()?,
                to: r.get()?,
            },
            8 => DocOp::Define {
                key: r.get()?,
                definition: r.get()?,
            },
            9 => DocOp::Undefine {
                key: r.get()?,
                was: r.get()?,
            },
            10 => DocOp::Place {
                slot: r.get()?,
                placement: placement_v2(r)?,
            },
            11 => DocOp::Remove {
                slot: r.get()?,
                was: placement_v2(r)?,
            },
            12 => DocOp::Move {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            13 => DocOp::Reparent {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            14 => DocOp::Override {
                slot: r.get()?,
                path: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            15 => DocOp::Select {
                slot: r.get()?,
                path: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            16 => DocOp::Place {
                slot: r.get()?,
                placement: placement_v3(r)?,
            },
            17 => DocOp::Remove {
                slot: r.get()?,
                was: placement_v3(r)?,
            },
            18 => DocOp::Declare {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            19 => DocOp::Calibrate {
                from: r.get()?,
                to: r.get()?,
            },
            20 => DocOp::Place {
                slot: r.get()?,
                placement: r.get()?,
            },
            21 => DocOp::Remove {
                slot: r.get()?,
                was: r.get()?,
            },
            34 => DocOp::Support {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            35 => DocOp::Place {
                slot: r.get()?,
                placement: placement_v5(r)?,
            },
            36 => DocOp::Remove {
                slot: r.get()?,
                was: placement_v5(r)?,
            },
            tag => return Err(bad("model op", tag)),
        })
    }
}

/// Tags of fields (stage 005d): what an edit read, as a draft keeps it. A support is tag 15
/// (stage 013); tags 13 and 14 are reserved for other stages.
impl Codec for Field {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Field::Definition(key) => {
                w.u8(1);
                key.put(w);
            }
            Field::Placed(slot) => {
                w.u8(2);
                slot.put(w);
            }
            Field::Pose(slot) => {
                w.u8(3);
                slot.put(w);
            }
            Field::Parent(slot) => {
                w.u8(4);
                slot.put(w);
            }
            Field::Record(slot) => {
                w.u8(5);
                slot.put(w);
            }
            Field::Override(slot, path) => {
                w.u8(6);
                slot.put(w);
                w.put(path);
            }
            Field::Link => w.u8(7),
            Field::Behavior(slot, path) => {
                w.u8(8);
                slot.put(w);
                w.put(path);
            }
            Field::Unit(slot) => {
                w.u8(9);
                slot.put(w);
            }
            Field::Calibration => w.u8(10),
            Field::Support(slot) => {
                w.u8(15);
                slot.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Field::Definition(r.get()?),
            2 => Field::Placed(r.get()?),
            3 => Field::Pose(r.get()?),
            4 => Field::Parent(r.get()?),
            5 => Field::Record(r.get()?),
            6 => Field::Override(r.get()?, r.get()?),
            7 => Field::Link,
            8 => Field::Behavior(r.get()?, r.get()?),
            9 => Field::Unit(r.get()?),
            10 => Field::Calibration,
            15 => Field::Support(r.get()?),
            tag => return Err(bad("field", tag)),
        })
    }
}

/// An edit of a model document: typed ops applied as one unit, with the request id the client
/// chose and the actor it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    /// The client's request id: a retry sends the same one and gets the recorded receipt.
    pub request: Text,
    /// Who asks; `None`: the local operator.
    pub actor: Option<Pid>,
    pub ops: Vec<DocOp>,
}

impl Codec for Edit {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.request);
        w.put(&self.actor);
        w.put(&self.ops);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Edit {
            request: r.text()?,
            actor: r.get()?,
            ops: r.get()?,
        })
    }
}

impl Edit {
    /// The digest of the edit as encoded: what tells a retry from another edit that reuses its
    /// request id.
    pub fn digest(&self) -> Hash {
        *blake3::hash(&crate::codec::encode(self)).as_bytes()
    }
}

/// The kind byte of an edit record in the log, as stage 005b wrote it: no detail.
const EDIT_RECORD: u8 = 1;
/// The kind byte of an edit record with the detail its client recorded beside it (02.T13).
const EDIT_RECORD_DETAILED: u8 = 2;

/// What a log record holds after its position: the edit, the revision it produced, and the
/// detail its client recorded for its receipt.
pub type Recorded = (Edit, Hash, Option<Text>);

/// Appends the log record of an accepted edit: its log position, the edit, the revision it
/// produced and the detail its client recorded beside it. The record is the edit's receipt.
pub fn put_record(
    w: &mut Writer<'_>,
    seq: u64,
    edit: &Edit,
    revision: &Hash,
    detail: Option<&Text>,
) {
    w.u8(EDIT_RECORD_DETAILED);
    w.var(seq);
    edit.put(w);
    put_hash(w, revision);
    w.put(&detail.cloned());
}

/// Reads a log record: its log position, and separately the edit, its revision and its
/// detail, so that a record of an unknown kind still yields its position.
pub fn get_record(payload: &[u8]) -> Decoded<(u64, Decoded<Recorded>)> {
    let mut r = Reader::new(payload);
    let kind = r.u8()?;
    let seq = r.var()?;
    if kind != EDIT_RECORD && kind != EDIT_RECORD_DETAILED {
        return Ok((seq, Err(bad("model record", kind))));
    }
    let rest = Edit::get(&mut r)
        .and_then(|edit| Ok((edit, get_hash(&mut r)?)))
        .and_then(|(edit, revision)| {
            let detail: Option<Text> = if kind == EDIT_RECORD_DETAILED {
                r.get()?
            } else {
                None
            };
            Ok((edit, revision, detail))
        })
        .and_then(|parts| r.finish().map(|()| parts));
    Ok((seq, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{decode, encode};

    #[test]
    fn wide_integers_and_ops_read_back() {
        for v in [0i128, 1, -1, 63, -64, i128::MAX, i128::MIN, 1 << 90] {
            let mut buf = Vec::new();
            put_i128(&mut Writer { buf: &mut buf }, v);
            assert_eq!(get_i128(&mut Reader::new(&buf)), Ok(v));
        }
        let at = |m| {
            [
                Coordinate::typed(Decimal {
                    mantissa: m,
                    scale: 3,
                }),
                Coordinate::binary(-2.5),
                Coordinate::binary(0.0),
            ]
        };
        let slot = SlotId::generate();
        let op = DocOp::Move {
            slot,
            from: Pose::at(at(125)),
            to: Pose::at(at(-2)).turned_to(lince_scene::doc::from_degrees([0.0, 30.0, 0.0])),
        };
        assert_eq!(decode::<DocOp>(&encode(&op)), Ok(op));
        let translated = DocOp::Move {
            slot,
            from: Pose::at(at(125)),
            to: Pose::at(at(-2)),
        };
        assert!(
            encode(&translated).len() < 100,
            "a move that only translates stays small"
        );

        // An op of stage 005b's layout still reads, as the same move.
        let mut legacy = vec![5u8];
        let mut w = Writer { buf: &mut legacy };
        w.pid(slot.0);
        for c in at(125).iter().chain(at(-2).iter()) {
            c.put(&mut w);
        }
        assert_eq!(decode::<DocOp>(&legacy), Ok(translated));

        let (doc, ids) = lince_scene::doc::bracket_assembly();
        let place = DocOp::Place {
            slot: ids.first,
            placement: doc.placements[&ids.first].clone(),
        };
        assert_eq!(decode::<DocOp>(&encode(&place)), Ok(place));
        let define = DocOp::Define {
            key: ids.assembly,
            definition: doc.definitions[&ids.assembly].clone(),
        };
        assert_eq!(decode::<DocOp>(&encode(&define)), Ok(define));
        let turned = doc.placements[&ids.first].pose;
        let over = DocOp::Override {
            slot: ids.first,
            path: vec![ids.bolt],
            from: None,
            to: Some(turned),
        };
        assert_eq!(decode::<DocOp>(&encode(&over)), Ok(over));
        let edit = Edit {
            request: Text::from("request_1"),
            actor: None,
            ops: vec![DocOp::Link {
                from: None,
                to: None,
            }],
        };
        let mut buf = Vec::new();
        put_record(&mut Writer { buf: &mut buf }, 7, &edit, &[9; 32], None);
        assert_eq!(get_record(&buf), Ok((7, Ok((edit.clone(), [9; 32], None)))));
        let detail = Text::from("{\"effect\":\"moved\"}");
        let mut buf = Vec::new();
        put_record(
            &mut Writer { buf: &mut buf },
            8,
            &edit,
            &[9; 32],
            Some(&detail),
        );
        assert_eq!(
            get_record(&buf),
            Ok((8, Ok((edit.clone(), [9; 32], Some(detail)))))
        );
        // A record of stage 005b's kind reads with no detail.
        let mut old = vec![1u8];
        let mut w = Writer { buf: &mut old };
        w.var(9);
        edit.put(&mut w);
        put_hash(&mut w, &[9; 32]);
        assert_eq!(get_record(&old), Ok((9, Ok((edit, [9; 32], None)))));
    }

    /// Stage 006: a device, its behavior models, a placement that selects one and a selection
    /// read back; a placement that selects none keeps stage 005c's layout and tag.
    #[test]
    fn devices_models_and_selections_read_back() {
        let (doc, ids) = lince_scene::doc::sensor_devices();
        for key in [ids.device, ids.presence, ids.timed] {
            let define = DocOp::Define {
                key,
                definition: doc.definitions[&key].clone(),
            };
            assert_eq!(decode::<DocOp>(&encode(&define)), Ok(define));
        }
        let place = DocOp::Place {
            slot: ids.first,
            placement: doc.placements[&ids.first].clone(),
        };
        let bytes = encode(&place);
        assert_eq!(bytes[0], 16, "a placement that selects a behavior");
        assert_eq!(decode::<DocOp>(&bytes), Ok(place));
        let plain = DocOp::Remove {
            slot: ids.second,
            was: Placement {
                behaviors: Vec::new(),
                ..doc.placements[&ids.second].clone()
            },
        };
        let bytes = encode(&plain);
        assert_eq!(bytes[0], 11, "stage 005c's layout");
        assert_eq!(decode::<DocOp>(&bytes), Ok(plain));

        let selected = doc.placements[&ids.first].behaviors[0].behavior.clone();
        let select = DocOp::Select {
            slot: ids.first,
            path: Vec::new(),
            from: Some(selected.clone()),
            to: None,
        };
        let bytes = encode(&select);
        assert_eq!(decode::<DocOp>(&bytes), Ok(select));
        assert!(
            bytes.len() < 200,
            "a selection is one small op: {}",
            bytes.len()
        );
        let field = Field::Behavior(ids.first, vec![SlotId::generate()]);
        assert_eq!(decode::<Field>(&encode(&field)), Ok(field));
    }

    /// Stage 007: a placement whose frame declares a unit, a declaration and a calibration read
    /// back; a placement that declares none keeps its earlier layout and tag.
    #[test]
    fn units_and_calibrations_read_back() {
        let (doc, ids) = lince_scene::doc::distant_closeups();
        let place = DocOp::Place {
            slot: ids.a,
            placement: doc.placements[&ids.a].clone(),
        };
        let bytes = encode(&place);
        assert_eq!(bytes[0], 20, "a placement that declares a unit");
        assert_eq!(decode::<DocOp>(&bytes), Ok(place));
        let remove = DocOp::Remove {
            slot: ids.a,
            was: doc.placements[&ids.a].clone(),
        };
        let bytes = encode(&remove);
        assert_eq!(bytes[0], 21);
        assert_eq!(decode::<DocOp>(&bytes), Ok(remove));
        let mark = DocOp::Place {
            slot: ids.gauge[0],
            placement: doc.placements[&ids.gauge[0]].clone(),
        };
        let bytes = encode(&mark);
        assert_eq!(bytes[0], 10, "stage 005c's layout");
        assert_eq!(decode::<DocOp>(&bytes), Ok(mark));

        let declare = DocOp::Declare {
            slot: ids.a,
            from: Some(FrameUnit::power_of_ten(-6)),
            to: None,
        };
        assert_eq!(decode::<DocOp>(&encode(&declare)), Ok(declare));
        let calibrate = DocOp::Calibrate {
            from: Calibration::DEFAULT,
            to: Calibration {
                magnification: Decimal {
                    mantissa: 1_000_000,
                    scale: 0,
                },
                ..Calibration::DEFAULT
            },
        };
        let bytes = encode(&calibrate);
        assert!(
            bytes.len() < 16,
            "a calibration is a few bytes: {}",
            bytes.len()
        );
        assert_eq!(decode::<DocOp>(&bytes), Ok(calibrate));
        for field in [Field::Unit(ids.a), Field::Calibration] {
            assert_eq!(decode::<Field>(&encode(&field)), Ok(field.clone()));
        }
    }
}
