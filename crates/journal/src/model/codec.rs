//! The encoding of model documents, their edits and the store's records, in the journal's
//! explicit format ([`crate::codec`]): tags are never reused or renumbered, and a change of
//! layout takes a new tag.

use std::collections::BTreeMap;

use lince_scene::doc::surface::{Chart, FaceId};
use lince_scene::doc::{
    Behavior, BehaviorModel, CanvasLink, Coordinate, Decimal, Definition, DefinitionKind,
    Direction, DocOp, Field, Interface, MAX_SCALE, Mount, NO_ROTATION, Override, Parameter,
    ParameterSpec, Placement, Port, Pose, Provenance, Selection, Side, Slot,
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

/// A placement as stage 005c wrote it (the ops of tags 10 and 11): no behavior selections and no
/// mount. A placement with neither is still written so, and keeps the bytes it had.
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
        mount: None,
    })
}

/// A placement with its behavior selections (stage 006; the ops of tags 16 and 17). A placement
/// with a mount is written by [`put_placement_mounted`] or [`put_placement_full`].
impl Codec for Placement {
    fn put(&self, w: &mut Writer<'_>) {
        put_placement_v2(w, self);
        w.put(&self.behaviors);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut placement = placement_v2(r)?;
        placement.behaviors = r.get()?;
        Ok(placement)
    }
}

/// A placement with its mount and no behavior selections (stage 022; the ops of tags 23 and 24).
fn put_placement_mounted(w: &mut Writer<'_>, p: &Placement) {
    put_placement_v2(w, p);
    w.put(&p.mount);
}

/// Reads what [`put_placement_mounted`] wrote.
fn placement_mounted(r: &mut Reader<'_>) -> Decoded<Placement> {
    let mut placement = placement_v2(r)?;
    placement.mount = r.get()?;
    Ok(placement)
}

/// A placement with its behavior selections and its mount (the ops of tags 37 and 38, where
/// stages 006 and 022 join).
fn put_placement_full(w: &mut Writer<'_>, p: &Placement) {
    p.put(w);
    w.put(&p.mount);
}

/// Reads what [`put_placement_full`] wrote.
fn placement_full(r: &mut Reader<'_>) -> Decoded<Placement> {
    let mut placement: Placement = r.get()?;
    placement.mount = r.get()?;
    Ok(placement)
}

fn get_three(r: &mut Reader<'_>) -> Decoded<[f64; 3]> {
    Ok([r.f64()?, r.f64()?, r.f64()?])
}

/// A mount (stage 022): its support, its face, its chart (origin, `u`, `v`), two coordinates, its
/// offset, its side, its turn, the surface revision, its last pose and whether it is attached.
impl Codec for Mount {
    fn put(&self, w: &mut Writer<'_>) {
        self.support.put(w);
        w.u32(self.face.0);
        let chart = &self.chart;
        for v in chart.origin.iter().chain(&chart.u).chain(&chart.v) {
            w.f64(*v);
        }
        w.f64(self.at[0]);
        w.f64(self.at[1]);
        w.f64(self.offset);
        w.u8(match self.side {
            Side::Front => 0,
            Side::Back => 1,
        });
        w.f64(self.turn);
        w.var(self.revision);
        self.last.put(w);
        w.bool(self.attached);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let support: SlotId = r.get()?;
        let face = FaceId(r.u32()?);
        let chart = Chart {
            origin: get_three(r)?,
            u: get_three(r)?,
            v: get_three(r)?,
        };
        let at = [r.f64()?, r.f64()?];
        let offset = r.f64()?;
        let side = match r.u8()? {
            0 => Side::Front,
            1 => Side::Back,
            tag => return Err(bad("mount side", tag)),
        };
        Ok(Mount {
            support,
            face,
            chart,
            at,
            offset,
            side,
            turn: r.f64()?,
            revision: r.var()?,
            last: r.get()?,
            attached: r.bool()?,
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

/// A placing or removing op: the first of `tags` for a placement with neither behavior
/// selections nor a mount, the second with selections, the third with a mount, the fourth with
/// both; each layout as its stage wrote it.
fn put_placed(w: &mut Writer<'_>, slot: &SlotId, p: &Placement, tags: [u8; 4]) {
    match (p.behaviors.is_empty(), p.mount.is_none()) {
        (true, true) => {
            w.u8(tags[0]);
            slot.put(w);
            put_placement_v2(w, p);
        }
        (false, true) => {
            w.u8(tags[1]);
            slot.put(w);
            p.put(w);
        }
        (true, false) => {
            w.u8(tags[2]);
            slot.put(w);
            put_placement_mounted(w, p);
        }
        (false, false) => {
            w.u8(tags[3]);
            slot.put(w);
            put_placement_full(w, p);
        }
    }
}

/// Tags of model ops. Tags 1 to 5 are stage 005b's layouts, still read; ops are written with
/// tags 6 to 17, 22 to 24, 37 and 38. A placement that selects no behavior and has no mount is
/// placed and removed with tags 10 and 11, as stage 005c wrote it; one that selects some takes
/// tags 16 and 17, and a selection is tag 15 (stage 006); one with a mount takes tags 23 and 24,
/// and a mount is tag 22 (stage 022); one with both takes tags 37 and 38.
///
/// Reserved ranges while the stages land: 18–21 for stage 007 (frame units). Never reuse one for
/// another layout.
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
            DocOp::Place { slot, placement } => put_placed(w, slot, placement, [10, 16, 23, 37]),
            DocOp::Remove { slot, was } => put_placed(w, slot, was, [11, 17, 24, 38]),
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
            DocOp::Mount { slot, from, to } => {
                w.u8(22);
                slot.put(w);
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
                placement: r.get()?,
            },
            22 => DocOp::Mount {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            23 => DocOp::Place {
                slot: r.get()?,
                placement: placement_mounted(r)?,
            },
            24 => DocOp::Remove {
                slot: r.get()?,
                was: placement_mounted(r)?,
            },
            37 => DocOp::Place {
                slot: r.get()?,
                placement: placement_full(r)?,
            },
            38 => DocOp::Remove {
                slot: r.get()?,
                was: placement_full(r)?,
            },
            17 => DocOp::Remove {
                slot: r.get()?,
                was: r.get()?,
            },
            tag => return Err(bad("model op", tag)),
        })
    }
}

/// Tags of fields (stage 005d): what an edit read, as a draft keeps it. Tag 8 is stage 006's
/// behavior field, 16 the mount field (stage 022, numbered at its join with 006).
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
            Field::Mount(slot) => {
                w.u8(16);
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
            16 => Field::Mount(r.get()?),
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

        // Stage 022: a mount, and placing a mounted placement, read back; an unmounted placement
        // is written as stage 005c wrote it.
        let (mut fixture, ids) = lince_scene::doc::mount::wall_and_sand();
        let pose = fixture.frame(ids.sand).expect("placed");
        let mount = lince_scene::doc::mount_at(
            &fixture,
            &pose,
            ids.wall,
            &lince_scene::doc::mount::wall_surface(1),
            lince_scene::doc::surface::FRONT,
        )
        .expect("on the front");
        let mounting = DocOp::Mount {
            slot: ids.sand,
            from: None,
            to: Some(mount),
        };
        assert_eq!(decode::<DocOp>(&encode(&mounting)), Ok(mounting.clone()));
        let free = DocOp::Place {
            slot: ids.sand,
            placement: fixture.placements[&ids.sand].clone(),
        };
        assert_eq!(encode(&free)[0], 10, "the layout of stage 005c");
        assert_eq!(decode::<DocOp>(&encode(&free)), Ok(free));
        mounting.apply(&mut fixture).expect("mounted");
        let held = DocOp::Remove {
            slot: ids.sand,
            was: fixture.placements[&ids.sand].clone(),
        };
        assert_eq!(encode(&held)[0], 24);
        assert_eq!(encode(&mounting)[0], 22);
        assert_eq!(decode::<DocOp>(&encode(&held)), Ok(held));
        let back = Mount {
            side: Side::Back,
            attached: false,
            ..mount
        };
        assert_eq!(decode::<Mount>(&encode(&back)), Ok(back));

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

        // Where stages 006 and 022 join: a placement that selects a behavior and is mounted is
        // placed with tag 37 and removed with tag 38, and the mount field reads back.
        let (wall_doc, wall) = lince_scene::doc::mount::wall_and_sand();
        let pose = wall_doc.frame(wall.sand).expect("placed");
        let mount = lince_scene::doc::mount_at(
            &wall_doc,
            &pose,
            wall.wall,
            &lince_scene::doc::mount::wall_surface(1),
            lince_scene::doc::surface::FRONT,
        )
        .expect("on the front");
        let both = Placement {
            mount: Some(mount),
            ..doc.placements[&ids.first].clone()
        };
        let place = DocOp::Place {
            slot: ids.first,
            placement: both.clone(),
        };
        let bytes = encode(&place);
        assert_eq!(bytes[0], 37);
        assert_eq!(decode::<DocOp>(&bytes), Ok(place));
        let remove = DocOp::Remove {
            slot: ids.first,
            was: both,
        };
        let bytes = encode(&remove);
        assert_eq!(bytes[0], 38);
        assert_eq!(decode::<DocOp>(&bytes), Ok(remove));
        let field = Field::Mount(ids.first);
        assert_eq!(decode::<Field>(&encode(&field)), Ok(field));
    }
}
