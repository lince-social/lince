//! The encoding of model documents, their edits and the store's records, in the journal's
//! explicit format ([`crate::codec`]): tags are never reused or renumbered, and a change of
//! layout takes a new tag.
//!
//! # Codec registry
//!
//! Every number the model codec and the model tree ([`super::tree`]) assign, with the stage that
//! took it. A stage picks its numbers here, and adds them here in the same change. "Retired"
//! numbers were written only on unmerged branches and are never assigned; "claimed" ones belong
//! to an unmerged branch that will bring them.
//!
//! **Op tags** ([`DocOp`]); a new op takes the next free tag from 47:
//!
//! | tag    | op                                                      | stage     |
//! |--------|---------------------------------------------------------|-----------|
//! | 1, 2   | define, undefine without slots (read only)              | 005b      |
//! | 3, 4   | place, remove at three coordinates (read only)          | 005b      |
//! | 5      | move between three coordinates (read only)              | 005b      |
//! | 6      | bind a Record                                           | 005c      |
//! | 7      | link the canvas                                         | 005c      |
//! | 8, 9   | define, undefine                                        | 005c      |
//! | 10, 11 | place, remove a placement with no optional field        | 005c      |
//! | 12     | move                                                    | 005c      |
//! | 13     | reparent                                                | 005c      |
//! | 14     | override                                                | 005c      |
//! | 15     | select a behavior                                       | 006       |
//! | 16, 17 | place, remove with behaviors (read only since 40, 41)   | 006       |
//! | 18     | declare a frame unit                                    | 007       |
//! | 19     | calibrate the canvas                                    | 007       |
//! | 20, 21 | place, remove with behaviors and a unit (read only)     | 007       |
//! | 22     | mount                                                   | 022       |
//! | 23, 24 | retired: stage 022's mounted placement, now 40, 41      | 022       |
//! | 25–27  | free                                                    |           |
//! | 28     | hide                                                    | 076       |
//! | 29, 30 | retired: stage 076's hiding placement, now 40, 41       | 076       |
//! | 31–33  | free                                                    |           |
//! | 34     | edit a support                                          | 013       |
//! | 35, 36 | retired: stage 013's supported placement, now 40, 41    | 013       |
//! | 37, 38 | retired: stage 023's behaviors-and-mount placement      | 023       |
//! | 39     | free                                                    |           |
//! | 40, 41 | place, remove a placement record (below)                | codec     |
//! | 42     | shape a wall (`DocOp::Wall`)                            | 028       |
//! | 43     | mate two occurrences below a placement                  | 05        |
//! | 44     | install a serialized physical unit                      | 01        |
//! | 45     | the harness a placement carries                         | 05        |
//! | 46     | what a placement keeps of its units (`DocOp::Service`)  | 01        |
//! | 47     | a placement's local key (`DocOp::Key`)                  | 02        |
//! | 50     | relate: a placement's joints and mates                  | 034       |
//! | 51     | shape: a placement's exact part history                 | 062       |
//!
//! **Placement record** (ops 40 and 41): the placement as ops 10 and 11 carry it, then a LEB128
//! flags varint naming the optional fields that follow, then each field whose bit is set, in
//! ascending bit order. A bit set for a field this version does not know is refused, and so is a
//! bit naming an empty field. A placement with no optional field is written with ops 10 and 11,
//! byte for byte as stage 005c wrote it. A new optional field takes the next bit, from 12:
//!
//! | bit | field                                      | stage | leaf column |
//! |-----|--------------------------------------------|-------|-------------|
//! | 0   | behavior selections (`Vec<Selection>`)     | 006   | 11          |
//! | 1   | the unit its frame declares (`FrameUnit`)  | 007   | 12          |
//! | 2   | mount (`Mount`)                            | 022   | 13          |
//! | 3   | hidden paths (`Vec<SlotPath>`)             | 076   | 15          |
//! | 4   | support (`Support`)                        | 013   | 17          |
//! | 5   | an analytic wall (`Wall`)                  | 028   | 18          |
//! | 6   | relations to the frame parent (`Vec<Relation>`) | 034 | 20        |
//! | 7   | an exact part's history (`finish::Shape`)  | 062   | 21          |
//! | 8   | mates (`Vec<mount::Mate>`)                 | 05    | 19          |
//! | 9   | the unit installed (`mount::Installation`) | 01    | 22          |
//! | 10  | the harness carried (`mount::Harness`)     | 05    | 23          |
//! | 11  | earlier intervals, wear (`mount::Service`) | 01    | 24          |
//! | 12  | the local placement key (`Text`)           | 02    | 25          |
//!
//! Stage 01's installation (bit 9, op 44) writes its pose calibration as an optional pose. Its
//! earlier layout, a calibration revision id, was written only on this unmerged branch and is
//! never read.
//!
//! **Placement leaf columns** ([`super::tree`]): 1 keys, 2 definitions, 3 offsets, 4 typed
//! decimals, 5 Records (005b); 6 cells, 7 rotations, 8 scales, 9 frame parents, 10 overrides
//! (005c); then one column per optional field, as in the table above, written only by a leaf one
//! of whose placements holds that field. Columns 14 and 16 are free; a new optional field takes
//! the next free column from 26. **Definition leaf columns**: 1 keys, 2 parts, 3 names, 4 kinds,
//! 5 sources, 6 requirements, 7 local only (005b); 8 slots (005c).
//!
//! **Definition kinds** ([`DefinitionKind`]); a new kind takes the next free tag from 7:
//!
//! | tag | kind                                                             | stage |
//! |-----|------------------------------------------------------------------|-------|
//! | 0–2 | a part, a material, a unit                                       | 005b  |
//! | 3   | a device whose ports are all directed signals                    | 006   |
//! | 4   | a behavior model whose parameters all have a default             | 006   |
//! | 5   | a device with typed ports: terminals and streams                 | 02    |
//! | 6   | a behavior model with a required parameter (no default)          | 02    |
//!
//! Tags 3 and 4 keep stage 006's bytes and are written for every definition that stage 006 could
//! express, so a device of signals and a model of defaulted parameters keep their digests. A
//! device with a terminal or a stream is tag 5, a model with a required parameter tag 6: an
//! older reader refuses that tag (a rejected downgrade), never a truncated interface.
//!
//! **Field tags** ([`Field`]); a new field takes the next free tag from 24:
//!
//! | tag | field                        | stage |
//! |-----|------------------------------|-------|
//! | 1   | a definition                 | 005d  |
//! | 2   | whether a slot is placed     | 005d  |
//! | 3   | a pose                       | 005d  |
//! | 4   | a frame parent               | 005d  |
//! | 5   | a Record                     | 005d  |
//! | 6   | an override                  | 005d  |
//! | 7   | the canvas link              | 005d  |
//! | 8   | a behavior selection         | 006   |
//! | 9   | a frame unit                 | 007   |
//! | 10  | the canvas calibration       | 007   |
//! | 11, 12, 14 | free                  |       |
//! | 13  | hidden paths                 | 076   |
//! | 15  | a support                    | 013   |
//! | 16  | a mount                      | 022   |
//! | 17  | a wall                       | 028   |
//! | 18  | a placement's mates          | 05    |
//! | 19  | the unit installed at it     | 01    |
//! | 20  | a placement's relations      | 034   |
//! | 21  | a placement's exact history  | 062   |
//! | 22  | the harness it carries       | 05    |
//! | 23  | what it keeps of its units   | 01    |

use std::collections::BTreeMap;

use lince_scene::doc::finish::{Anchor, Feature, Shape};
use lince_scene::doc::mount::{
    Attachment, Bounded, Envelope, Frame, Harness, HarnessEnd, Installation, Limits as MateLimits,
    Mate, MateKind, RatingReading, Service, Tolerance, Wear,
};
use lince_scene::doc::relation::Writer as RelationWriter;
use lince_scene::doc::surface::{Chart, FaceId};
use lince_scene::doc::wall::{Appearance, FeatureId, Length, Opening, Shading, Wall};
use lince_scene::doc::{
    Behavior, BehaviorModel, Calibration, CanvasLink, Cardinality, Coordinate, Decimal, Definition,
    DefinitionKind, Direction, DocOp, Field, FrameUnit, Interface, Limits, MAX_SCALE, Motion,
    Mount, NO_ROTATION, NamedSelection, Override, Parameter, ParameterSpec, Placement, Port,
    PortKind, Pose, Provenance, Relation, Selection, Side, Slot, SourceEdit, Support, TerminalKind,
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

/// The domain of a physical terminal (stage 02): tags 1 to 5 in the order of
/// [`TerminalKind::ALL`].
impl Codec for TerminalKind {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            TerminalKind::Electrical => 1,
            TerminalKind::Thermal => 2,
            TerminalKind::Rotation => 3,
            TerminalKind::Translation => 4,
            TerminalKind::Hydraulic => 5,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => TerminalKind::Electrical,
            2 => TerminalKind::Thermal,
            3 => TerminalKind::Rotation,
            4 => TerminalKind::Translation,
            5 => TerminalKind::Hydraulic,
            tag => return Err(bad("terminal kind", tag)),
        })
    }
}

/// What a port is (stage 02): tag 1 a directed signal and its direction, tag 2 a physical
/// terminal and its domain, tag 3 a stream with its direction and its format.
impl Codec for PortKind {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            PortKind::Signal(direction) => {
                w.u8(1);
                direction.put(w);
            }
            PortKind::Terminal(kind) => {
                w.u8(2);
                kind.put(w);
            }
            PortKind::Stream { direction, format } => {
                w.u8(3);
                direction.put(w);
                w.text(format);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => PortKind::Signal(r.get()?),
            2 => PortKind::Terminal(r.get()?),
            3 => PortKind::Stream {
                direction: r.get()?,
                format: r.text()?,
            },
            tag => return Err(bad("port kind", tag)),
        })
    }
}

/// A port as stage 006 wrote it, inside a device of definition kind 3: a directed signal, with
/// no kind of its own. It migrates to `PortKind::Signal(direction)`: the direction it had.
fn port_v1(r: &mut Reader<'_>) -> Decoded<Port> {
    let id = r.get()?;
    let name = r.text()?;
    let direction = r.get()?;
    let signal = r.text()?;
    Ok(Port::directed(id, name, direction, signal))
}

/// Writes what [`port_v1`] reads: only for a port that is a directed signal.
fn put_port_v1(w: &mut Writer<'_>, port: &Port) {
    port.id.put(w);
    w.text(&port.name);
    port.direction.put(w);
    w.text(&port.signal);
}

/// A typed port (stage 02), inside a device of definition kind 5: its kind in place of the bare
/// direction, which is derived from the kind and never written twice.
impl Codec for Port {
    fn put(&self, w: &mut Writer<'_>) {
        self.id.put(w);
        w.text(&self.name);
        w.put(&self.kind);
        w.text(&self.signal);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let id = r.get()?;
        let name = r.text()?;
        let kind: PortKind = r.get()?;
        Ok(Port {
            id,
            name,
            direction: kind.direction(),
            signal: r.text()?,
            kind,
        })
    }
}

/// A device's interface with typed ports (definition kind 5).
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

/// A device's interface as stage 006 wrote it (definition kind 3): every port a directed signal.
fn interface_v1(r: &mut Reader<'_>) -> Decoded<Interface> {
    let revision = get_u32(r)?;
    // A port is at least its id, two lengths and a direction.
    let n = r.count(19)?;
    let mut ports = Vec::with_capacity(n);
    for _ in 0..n {
        ports.push(port_v1(r)?);
    }
    Ok(Interface { revision, ports })
}

/// Writes what [`interface_v1`] reads: only for an interface of directed signals alone.
fn put_interface_v1(w: &mut Writer<'_>, interface: &Interface) {
    put_u32(w, interface.revision);
    w.var(interface.ports.len() as u64);
    for port in &interface.ports {
        put_port_v1(w, port);
    }
}

/// Whether stage 006's layout carries this interface whole: every port a directed signal.
fn directed_only(interface: &Interface) -> bool {
    interface
        .ports
        .iter()
        .all(|p| matches!(p.kind, PortKind::Signal(_)))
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

/// A parameter as stage 006 wrote it, inside a behavior model of definition kind 4: a default
/// every parameter had. It migrates to `default: Some(..)`: the value it had.
fn parameter_spec_v1(r: &mut Reader<'_>) -> Decoded<ParameterSpec> {
    Ok(ParameterSpec {
        name: r.text()?,
        unit: r.text()?,
        min: r.get()?,
        max: r.get()?,
        default: Some(r.get()?),
    })
}

/// Writes what [`parameter_spec_v1`] reads: only for a parameter that has a default.
fn put_parameter_spec_v1(w: &mut Writer<'_>, spec: &ParameterSpec, default: Decimal) {
    w.text(&spec.name);
    w.text(&spec.unit);
    spec.min.put(w);
    spec.max.put(w);
    default.put(w);
}

/// A parameter whose default is an option (stage 02), inside a behavior model of definition kind
/// 6: no default means required, and a missing value stays unresolved.
impl Codec for ParameterSpec {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        w.text(&self.unit);
        self.min.put(w);
        self.max.put(w);
        w.put(&self.default);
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

/// A behavior model whose parameters carry an optional default (definition kind 6).
impl Codec for BehaviorModel {
    fn put(&self, w: &mut Writer<'_>) {
        put_model_head(w, self);
        w.put(&self.parameters);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut model = model_head(r)?;
        model.parameters = r.get()?;
        Ok(model)
    }
}

/// Everything a behavior model holds before its parameters, which both layouts share.
fn put_model_head(w: &mut Writer<'_>, model: &BehaviorModel) {
    model.device.put(w);
    put_u32(w, model.interface);
    w.text(&model.domain);
    w.text(&model.evaluator);
    put_u32(w, model.version);
    model.provenance.put(w);
}

/// Reads what [`put_model_head`] wrote, with no parameters yet.
fn model_head(r: &mut Reader<'_>) -> Decoded<BehaviorModel> {
    Ok(BehaviorModel {
        device: r.get()?,
        interface: get_u32(r)?,
        domain: r.text()?,
        evaluator: r.text()?,
        version: get_u32(r)?,
        provenance: r.get()?,
        parameters: Vec::new(),
    })
}

/// A behavior model as stage 006 wrote it (definition kind 4): every parameter with a default.
fn behavior_model_v1(r: &mut Reader<'_>) -> Decoded<BehaviorModel> {
    let mut model = model_head(r)?;
    // A parameter is at least two lengths, three decimals.
    let n = r.count(8)?;
    let mut parameters = Vec::with_capacity(n);
    for _ in 0..n {
        parameters.push(parameter_spec_v1(r)?);
    }
    model.parameters = parameters;
    Ok(model)
}

/// Writes what [`behavior_model_v1`] reads: only for a model every parameter of which has a
/// default.
fn put_behavior_model_v1(w: &mut Writer<'_>, model: &BehaviorModel) {
    put_model_head(w, model);
    w.var(model.parameters.len() as u64);
    for spec in &model.parameters {
        // Every parameter has a default here: `defaulted_only` said so.
        if let Some(default) = spec.default {
            put_parameter_spec_v1(w, spec, default);
        }
    }
}

/// Whether stage 006's layout carries this model whole: every parameter has a default.
fn defaulted_only(model: &BehaviorModel) -> bool {
    model.parameters.iter().all(|p| p.default.is_some())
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

/// Kinds of definition (the registry at the top): tags 0 to 2 are stage 005b's; 3 (a device of
/// directed signals) and 4 (a behavior model whose parameters all have a default) are stage
/// 006's, kept byte for byte; 5 (a device with a terminal or a stream) and 6 (a model with a
/// required parameter) are stage 02's, written only when stage 006's layout cannot carry the
/// definition whole. An older reader refuses 5 and 6 instead of reading a truncated interface.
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
            DefinitionKind::Device { interface } if directed_only(interface) => {
                w.u8(3);
                put_interface_v1(w, interface);
            }
            DefinitionKind::Device { interface } => {
                w.u8(5);
                interface.put(w);
            }
            DefinitionKind::Behavior(model) if defaulted_only(model) => {
                w.u8(4);
                put_behavior_model_v1(w, model);
            }
            DefinitionKind::Behavior(model) => {
                w.u8(6);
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
                interface: interface_v1(r)?,
            }),
            4 => Ok(DefinitionKind::Behavior(Box::new(behavior_model_v1(r)?))),
            5 => Ok(DefinitionKind::Device {
                interface: r.get()?,
            }),
            6 => Ok(DefinitionKind::Behavior(r.get()?)),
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

/// A placement as stage 005c wrote it, with no optional field: the ops of tags 10 and 11, which
/// still carry a placement that holds none, and the start of every placement record (40, 41).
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
        mount: None,
        hidden: Vec::new(),
        support: None,
        wall: None,
        relations: Vec::new(),
        shape: None,
        mates: Vec::new(),
        installation: None,
        harness: None,
        service: Service::default(),
        key: None,
    })
}

/// A placement with its behavior selections and no unit, as stage 006 wrote it (the ops of tags
/// 16 and 17, read only): stage 005c's layout, then the selections.
fn placement_v3(r: &mut Reader<'_>) -> Decoded<Placement> {
    let mut placement = placement_v2(r)?;
    placement.behaviors = r.get()?;
    Ok(placement)
}

/// A placement with its behavior selections and its unit, as stage 007 wrote it (the ops of tags
/// 20 and 21, read only): stage 006's layout, then the unit as an option.
fn placement_v4(r: &mut Reader<'_>) -> Decoded<Placement> {
    let mut placement = placement_v3(r)?;
    placement.unit = r.get()?;
    Ok(placement)
}

/// A relation's motion (stage 034): tags 1 to 8 in the order of [`Motion::ALL`].
impl Codec for Motion {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Motion::Fixed => 1,
            Motion::Revolute => 2,
            Motion::Prismatic => 3,
            Motion::Coincident => 4,
            Motion::Concentric => 5,
            Motion::Parallel => 6,
            Motion::Distance => 7,
            Motion::Angle => 8,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Motion::Fixed,
            2 => Motion::Revolute,
            3 => Motion::Prismatic,
            4 => Motion::Coincident,
            5 => Motion::Concentric,
            6 => Motion::Parallel,
            7 => Motion::Distance,
            8 => Motion::Angle,
            tag => return Err(bad("relation motion", tag)),
        })
    }
}

/// Who wrote a joint's coordinate (stage 034): the author 1, the rig 2, the simulation 3.
impl Codec for RelationWriter {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            RelationWriter::Author => 1,
            RelationWriter::Rig => 2,
            RelationWriter::Dynamics => 3,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => RelationWriter::Author,
            2 => RelationWriter::Rig,
            3 => RelationWriter::Dynamics,
            tag => return Err(bad("joint writer", tag)),
        })
    }
}

/// A joint's limits: the lower, then the upper (stage 034).
impl Codec for Limits {
    fn put(&self, w: &mut Writer<'_>) {
        w.f64(self.lower);
        w.f64(self.upper);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Limits {
            lower: r.f64()?,
            upper: r.f64()?,
        })
    }
}

/// A relation to the frame parent (stage 034): its name, the part it names, the part's port,
/// the parent's port, the motion, the value, the limits and the writer.
impl Codec for Relation {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        self.with.put(w);
        self.port.put(w);
        self.base.put(w);
        self.motion.put(w);
        w.f64(self.value);
        w.put(&self.limits);
        self.writer.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Relation {
            name: r.text()?,
            with: r.get()?,
            port: r.get()?,
            base: r.get()?,
            motion: r.get()?,
            value: r.f64()?,
            limits: r.get()?,
            writer: r.get()?,
        })
    }
}

/// A feature of an exact part's history (stage 062): tags 1 to 6 (block, sweep, fillet, chamfer,
/// shell, pattern), then its lengths.
impl Codec for Feature {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Feature::Block { size } => {
                w.u8(1);
                size.iter().for_each(|v| w.f64(*v));
            }
            Feature::Sweep { length } => {
                w.u8(2);
                w.f64(*length);
            }
            Feature::Fillet { radius } => {
                w.u8(3);
                w.f64(*radius);
            }
            Feature::Chamfer { distance } => {
                w.u8(4);
                w.f64(*distance);
            }
            Feature::Shell { thickness } => {
                w.u8(5);
                w.f64(*thickness);
            }
            Feature::Pattern {
                count,
                pitch,
                diameter,
            } => {
                w.u8(6);
                put_u32(w, *count);
                w.f64(*pitch);
                w.f64(*diameter);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Feature::Block {
                size: [r.f64()?, r.f64()?, r.f64()?],
            },
            2 => Feature::Sweep { length: r.f64()? },
            3 => Feature::Fillet { radius: r.f64()? },
            4 => Feature::Chamfer { distance: r.f64()? },
            5 => Feature::Shell {
                thickness: r.f64()?,
            },
            6 => Feature::Pattern {
                count: get_u32(r)?,
                pitch: r.f64()?,
                diameter: r.f64()?,
            },
            tag => return Err(bad("exact feature", tag)),
        })
    }
}

/// A relation's port tied to a face (stage 062): the relation's name, then the face.
impl Codec for Anchor {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.relation);
        w.var(self.face);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Anchor {
            relation: r.text()?,
            face: r.var()?,
        })
    }
}

/// An exact part's history (stage 062): its features, then its anchors.
impl Codec for Shape {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.features);
        w.put(&self.anchors);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Shape {
            features: r.get()?,
            anchors: r.get()?,
        })
    }
}

/// The flag bits of a placement record (see the registry at the top): which optional fields
/// follow the placement as stage 005c wrote it.
const WITH_BEHAVIORS: u64 = 1;
const WITH_UNIT: u64 = 1 << 1;
/// The surface the placement is mounted on (stage 022).
const WITH_MOUNT: u64 = 1 << 2;
/// The occurrences the placement hides (stage 076).
const WITH_HIDDEN: u64 = 1 << 3;
/// The placement's support: its source edits and named selections (stage 013).
const WITH_SUPPORT: u64 = 1 << 4;
/// An analytic wall (stage 028).
const WITH_WALL: u64 = 1 << 5;
/// Bit 6: the placement's relations to its frame parent (stage 034).
const WITH_RELATIONS: u64 = 1 << 6;
/// Bit 7: the placement's exact part history (stage 062).
const WITH_SHAPE: u64 = 1 << 7;
/// Bit 8: the mates between the occurrences below the placement (stage 05).
const WITH_MATES: u64 = 1 << 8;
/// Bit 9: the serialized physical unit fitted at the placement (stage 01).
const WITH_INSTALLATION: u64 = 1 << 9;
/// Bit 10: the harness the placement carries (stage 05).
const WITH_HARNESS: u64 = 1 << 10;
/// Bit 11: the earlier intervals and wear readings the placement keeps (stage 01).
const WITH_SERVICE: u64 = 1 << 11;
/// Bit 12: the placement's local key, which other editors bind its ports by (stage 02). A
/// placement written before it holds none, so an older record reads as `key: None`.
const WITH_KEY: u64 = 1 << 12;
/// The bits this version reads.
const KNOWN_FIELDS: u64 = WITH_BEHAVIORS
    | WITH_UNIT
    | WITH_MOUNT
    | WITH_HIDDEN
    | WITH_SUPPORT
    | WITH_WALL
    | WITH_RELATIONS
    | WITH_SHAPE
    | WITH_MATES
    | WITH_INSTALLATION
    | WITH_HARNESS
    | WITH_SERVICE
    | WITH_KEY;

/// The optional fields `p` holds, as flag bits: none for a placement stage 005c could write.
fn placement_fields(p: &Placement) -> u64 {
    let mut flags = 0;
    if !p.behaviors.is_empty() {
        flags |= WITH_BEHAVIORS;
    }
    if p.unit.is_some() {
        flags |= WITH_UNIT;
    }
    if p.mount.is_some() {
        flags |= WITH_MOUNT;
    }
    if !p.hidden.is_empty() {
        flags |= WITH_HIDDEN;
    }
    if p.support.is_some() {
        flags |= WITH_SUPPORT;
    }
    if p.wall.is_some() {
        flags |= WITH_WALL;
    }
    if !p.relations.is_empty() {
        flags |= WITH_RELATIONS;
    }
    if p.shape.is_some() {
        flags |= WITH_SHAPE;
    }
    if !p.mates.is_empty() {
        flags |= WITH_MATES;
    }
    if p.installation.is_some() {
        flags |= WITH_INSTALLATION;
    }
    if p.harness.is_some() {
        flags |= WITH_HARNESS;
    }
    if !p.service.is_empty() {
        flags |= WITH_SERVICE;
    }
    if p.key.is_some() {
        flags |= WITH_KEY;
    }
    flags
}

/// A placement record (the ops of tags 40 and 41): the placement as stage 005c wrote it, the
/// flags of the optional fields it holds, then each of them in ascending bit order.
impl Codec for Placement {
    fn put(&self, w: &mut Writer<'_>) {
        let flags = placement_fields(self);
        put_placement_v2(w, self);
        w.var(flags);
        if flags & WITH_BEHAVIORS != 0 {
            w.put(&self.behaviors);
        }
        if let Some(unit) = &self.unit {
            unit.put(w);
        }
        if let Some(mount) = &self.mount {
            mount.put(w);
        }
        if flags & WITH_HIDDEN != 0 {
            w.put(&self.hidden);
        }
        if let Some(support) = &self.support {
            support.put(w);
        }
        if let Some(wall) = &self.wall {
            wall.put(w);
        }
        if flags & WITH_RELATIONS != 0 {
            w.put(&self.relations);
        }
        if let Some(shape) = &self.shape {
            shape.put(w);
        }
        if flags & WITH_MATES != 0 {
            w.put(&self.mates);
        }
        if let Some(installation) = &self.installation {
            installation.put(w);
        }
        if let Some(harness) = &self.harness {
            harness.put(w);
        }
        if flags & WITH_SERVICE != 0 {
            self.service.put(w);
        }
        if let Some(key) = &self.key {
            w.text(key);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut placement = placement_v2(r)?;
        let flags = r.var()?;
        let unknown = flags & !KNOWN_FIELDS;
        if unknown != 0 {
            return Err(bad("placement field", unknown.trailing_zeros() as u8));
        }
        if flags & WITH_BEHAVIORS != 0 {
            placement.behaviors = r.get()?;
            if placement.behaviors.is_empty() {
                return Err(bad("empty placement field", 0));
            }
        }
        if flags & WITH_UNIT != 0 {
            placement.unit = Some(r.get()?);
        }
        if flags & WITH_MOUNT != 0 {
            placement.mount = Some(r.get()?);
        }
        if flags & WITH_HIDDEN != 0 {
            placement.hidden = r.get()?;
            if placement.hidden.is_empty() {
                return Err(bad("empty placement field", 3));
            }
        }
        if flags & WITH_SUPPORT != 0 {
            placement.support = Some(r.get()?);
        }
        if flags & WITH_WALL != 0 {
            placement.wall = Some(r.get()?);
        }
        if flags & WITH_RELATIONS != 0 {
            placement.relations = r.get()?;
            if placement.relations.is_empty() {
                return Err(bad("empty placement field", 6));
            }
        }
        if flags & WITH_SHAPE != 0 {
            placement.shape = Some(r.get()?);
        }
        if flags & WITH_MATES != 0 {
            placement.mates = r.get()?;
            if placement.mates.is_empty() {
                return Err(bad("empty placement field", 8));
            }
        }
        if flags & WITH_INSTALLATION != 0 {
            placement.installation = Some(r.get()?);
        }
        if flags & WITH_HARNESS != 0 {
            placement.harness = Some(r.get()?);
        }
        if flags & WITH_SERVICE != 0 {
            placement.service = r.get()?;
            if placement.service.is_empty() {
                return Err(bad("empty placement field", 11));
            }
        }
        if flags & WITH_KEY != 0 {
            placement.key = Some(r.text()?);
        }
        Ok(placement)
    }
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
        let faces = (0..n).map(|_| get_u32(r)).collect::<Decoded<Vec<u32>>>()?;
        Ok(NamedSelection {
            name,
            faces,
            cardinality: r.get()?,
            revision: get_u32(r)?,
            last: r.get()?,
        })
    }
}

/// A length (stage 028): its micrometres, zigzag.
impl Codec for Length {
    fn put(&self, w: &mut Writer<'_>) {
        w.ivar(self.0);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Length(r.ivar()?))
    }
}

/// An analytic wall (stage 028): its length, height and thickness, its openings (a count, then
/// each one's id, left edge, sill, width and height), its shading (0 flat, 1 sharp, 2 smooth)
/// and colour, and the id its next opening takes.
impl Codec for Wall {
    fn put(&self, w: &mut Writer<'_>) {
        self.length.put(w);
        self.height.put(w);
        self.thickness.put(w);
        w.var(self.openings.len() as u64);
        for o in &self.openings {
            w.var(u64::from(o.id.0));
            o.x.put(w);
            o.sill.put(w);
            o.width.put(w);
            o.height.put(w);
        }
        w.u8(match self.appearance.shading {
            Shading::Flat => 0,
            Shading::Sharp => 1,
            Shading::Smooth => 2,
        });
        for c in self.appearance.colour {
            w.u8(c);
        }
        w.var(u64::from(self.next.0));
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let length = r.get()?;
        let height = r.get()?;
        let thickness = r.get()?;
        // Each opening takes at least five bytes.
        let n = r.count(5)?;
        let mut openings = Vec::with_capacity(n);
        for _ in 0..n {
            openings.push(Opening {
                id: feature(r)?,
                x: r.get()?,
                sill: r.get()?,
                width: r.get()?,
                height: r.get()?,
            });
        }
        let shading = match r.u8()? {
            0 => Shading::Flat,
            1 => Shading::Sharp,
            2 => Shading::Smooth,
            tag => return Err(bad("wall shading", tag)),
        };
        let colour = [r.u8()?, r.u8()?, r.u8()?, r.u8()?];
        Ok(Wall {
            length,
            height,
            thickness,
            openings,
            appearance: Appearance { shading, colour },
            next: feature(r)?,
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

/// A wall feature's id, which fits 32 bits.
fn feature(r: &mut Reader<'_>) -> Decoded<FeatureId> {
    u32::try_from(r.var()?)
        .map(FeatureId)
        .map_err(|_| DecodeError::Varint)
}

/// A placing or removing op: the first of `tags` with stage 005c's layout for a placement that
/// holds no optional field, so it keeps the bytes it always had; the second with the placement
/// record.
fn put_placing(w: &mut Writer<'_>, tags: [u8; 2], slot: &SlotId, p: &Placement) {
    if placement_fields(p) == 0 {
        w.u8(tags[0]);
        slot.put(w);
        put_placement_v2(w, p);
    } else {
        w.u8(tags[1]);
        slot.put(w);
        p.put(w);
    }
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

/// A frame local to an occurrence (stage 05): its name, then its pose.
impl Codec for Frame {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.name);
        self.pose.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Frame {
            name: r.text()?,
            pose: r.get()?,
        })
    }
}

/// Three exact decimals, a corner of a measured box.
fn put_corner(w: &mut Writer<'_>, corner: &[Decimal; 3]) {
    for v in corner {
        v.put(w);
    }
}

fn get_corner(r: &mut Reader<'_>) -> Decoded<[Decimal; 3]> {
    Ok([r.get()?, r.get()?, r.get()?])
}

/// What is known of a module's outside (stage 05): tag 1 a measured box and its source, tag 2 the
/// revision that models it.
impl Codec for Envelope {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Envelope::Measured { min, max, source } => {
                w.u8(1);
                put_corner(w, min);
                put_corner(w, max);
                w.text(source);
            }
            Envelope::Modelled(revision) => {
                w.u8(2);
                revision.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Envelope::Measured {
                min: get_corner(r)?,
                max: get_corner(r)?,
                source: r.text()?,
            },
            2 => Envelope::Modelled(r.get()?),
            tag => return Err(bad("mate envelope", tag)),
        })
    }
}

/// One side of a mate (stage 05): the occurrence's path, its local frame, then what is known of
/// its outside.
impl Codec for Attachment {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.path);
        self.frame.put(w);
        w.put(&self.envelope);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Attachment {
            path: r.get()?,
            frame: r.get()?,
            envelope: r.get()?,
        })
    }
}

/// What a mate joins (stage 05): tags 1 to 7 in the order of [`MateKind::ALL`].
impl Codec for MateKind {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            MateKind::Fixed => 1,
            MateKind::Revolute => 2,
            MateKind::Prismatic => 3,
            MateKind::Cylindrical => 4,
            MateKind::Planar => 5,
            MateKind::Spherical => 6,
            MateKind::Keyed => 7,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => MateKind::Fixed,
            2 => MateKind::Revolute,
            3 => MateKind::Prismatic,
            4 => MateKind::Cylindrical,
            5 => MateKind::Planar,
            6 => MateKind::Spherical,
            7 => MateKind::Keyed,
            tag => return Err(bad("mate kind", tag)),
        })
    }
}

/// What a fit admits (stage 05): the play across the frames, then the play about them.
impl Codec for Tolerance {
    fn put(&self, w: &mut Writer<'_>) {
        self.linear.put(w);
        self.angular.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Tolerance {
            linear: r.get()?,
            angular: r.get()?,
        })
    }
}

/// The travel a joint permits (stage 05): the lower bound, then the upper.
impl Codec for MateLimits {
    fn put(&self, w: &mut Writer<'_>) {
        self.lower.put(w);
        self.upper.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(MateLimits {
            lower: r.get()?,
            upper: r.get()?,
        })
    }
}

/// A rating (stage 05): its value, its unit, the source that states it and that source's
/// revision.
impl Codec for Bounded {
    fn put(&self, w: &mut Writer<'_>) {
        self.value.put(w);
        w.text(&self.unit);
        w.text(&self.source);
        put_u32(w, self.revision);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Bounded {
            value: r.get()?,
            unit: r.text()?,
            source: r.text()?,
            revision: get_u32(r)?,
        })
    }
}

/// A mate (stage 05): its two sides, its kind, its tolerances, its travel and its ratings.
impl Codec for Mate {
    fn put(&self, w: &mut Writer<'_>) {
        self.a.put(w);
        self.b.put(w);
        self.kind.put(w);
        self.tolerance.put(w);
        self.limits.put(w);
        w.put(&self.ratings);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Mate {
            a: r.get()?,
            b: r.get()?,
            kind: r.get()?,
            tolerance: r.get()?,
            limits: r.get()?,
            ratings: r.get()?,
        })
    }
}

/// One contact of a conductor (stage 05): the occurrence's path, its port and its cavity.
impl Codec for HarnessEnd {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.path);
        self.port.put(w);
        w.text(&self.cavity);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(HarnessEnd {
            path: r.get()?,
            port: r.get()?,
            cavity: r.text()?,
        })
    }
}

/// A harness (stage 05): a count of conductors, each as its two contacts, then the length,
/// whether it is shielded and its rating.
impl Codec for Harness {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.ends.len() as u64);
        for [a, b] in &self.ends {
            a.put(w);
            b.put(w);
        }
        self.length.put(w);
        w.bool(self.shield);
        w.put(&self.rating);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        // A conductor is two contacts, each at least a path length, a port and a cavity length.
        let n = r.count(36)?;
        let mut ends = Vec::with_capacity(n);
        for _ in 0..n {
            ends.push([HarnessEnd::get(r)?, HarnessEnd::get(r)?]);
        }
        Ok(Harness {
            ends,
            length: r.get()?,
            shield: r.bool()?,
            rating: r.get()?,
        })
    }
}

/// The physical unit fitted at a placement (stage 01): its serial, the instant it was fitted, the
/// instant it was taken out (as an option, the way every option is written) and the pose
/// calibration of that interval, as an optional pose.
impl Codec for Installation {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.unit);
        w.var(self.from);
        match self.to {
            None => w.u8(0),
            Some(to) => {
                w.u8(1);
                w.var(to);
            }
        }
        w.put(&self.calibration);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let unit = r.text()?;
        let from = r.var()?;
        let to = match r.u8()? {
            0 => None,
            1 => Some(r.var()?),
            tag => return Err(bad("installation end", tag)),
        };
        Ok(Installation {
            unit,
            from,
            to,
            calibration: r.get()?,
        })
    }
}

/// One wear reading (stage 01): the unit's serial, the instant, the quantity, the exact value and
/// its symbol.
impl Codec for Wear {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.unit);
        w.var(self.at);
        w.text(&self.quantity);
        self.value.put(w);
        w.text(&self.symbol);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Wear {
            unit: r.text()?,
            at: r.var()?,
            quantity: r.text()?,
            value: r.get()?,
            symbol: r.text()?,
        })
    }
}

/// One measured rating (stage 01, for 09): the unit's serial, the instant, the quantity, the
/// exact value, its symbol and the source it was measured with.
impl Codec for RatingReading {
    fn put(&self, w: &mut Writer<'_>) {
        w.text(&self.unit);
        w.var(self.at);
        w.text(&self.quantity);
        self.value.put(w);
        w.text(&self.symbol);
        w.text(&self.source);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(RatingReading {
            unit: r.text()?,
            at: r.var()?,
            quantity: r.text()?,
            value: r.get()?,
            symbol: r.text()?,
            source: r.text()?,
        })
    }
}

/// What a placement keeps of its units (stage 01): its earlier intervals, its wear readings,
/// then its measured ratings.
impl Codec for Service {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.earlier);
        w.put(&self.wear);
        w.put(&self.ratings);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Service {
            earlier: r.get()?,
            wear: r.get()?,
            ratings: r.get()?,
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

/// Tags of model ops (the registry at the top lists them all). Tags 1 to 5 are stage 005b's
/// layouts, still read. A placement that holds no optional field is placed and removed with
/// tags 10 and 11, as stage 005c wrote it; any other with tags 40 and 41, the placement record.
/// Tags 16 and 17 (stage 006's placement with behaviors) and 20 and 21 (stage 007's, with
/// behaviors and a unit) are still read, as stores may hold them, and no longer written. A
/// selection is tag 15 (stage 006); declaring a unit is tag 18 and calibrating the canvas tag
/// 19 (stage 007); mounting is tag 22 (stage 022); shaping a wall is tag 42 (stage 028).
/// A support edit is tag 34 (stage 013); a placement with a support is a placement record
/// with flag bit 4. Mating two occurrences is tag 43, installing a physical unit tag 44,
/// editing a harness tag 45 and replacing what a placement keeps of its units tag 46 (stages 01
/// and 05).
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
            DocOp::Place { slot, placement } => put_placing(w, [10, 40], slot, placement),
            DocOp::Remove { slot, was } => put_placing(w, [11, 41], slot, was),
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
            DocOp::Mount { slot, from, to } => {
                w.u8(22);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Hide {
                slot,
                path,
                from,
                to,
            } => {
                w.u8(28);
                slot.put(w);
                w.put(path);
                w.bool(*from);
                w.bool(*to);
            }
            DocOp::Support { slot, from, to } => {
                w.u8(34);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Wall { slot, from, to } => {
                w.u8(42);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Relate { slot, from, to } => {
                w.u8(50);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Shape { slot, from, to } => {
                w.u8(51);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Mate { slot, from, to } => {
                w.u8(43);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Install { slot, from, to } => {
                w.u8(44);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Harness { slot, from, to } => {
                w.u8(45);
                slot.put(w);
                w.put(from);
                w.put(to);
            }
            DocOp::Service { slot, from, to } => {
                w.u8(46);
                slot.put(w);
                from.put(w);
                to.put(w);
            }
            DocOp::Key { slot, from, to } => {
                w.u8(47);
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
                placement: placement_v4(r)?,
            },
            21 => DocOp::Remove {
                slot: r.get()?,
                was: placement_v4(r)?,
            },
            22 => DocOp::Mount {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            40 => DocOp::Place {
                slot: r.get()?,
                placement: r.get()?,
            },
            41 => DocOp::Remove {
                slot: r.get()?,
                was: r.get()?,
            },
            28 => DocOp::Hide {
                slot: r.get()?,
                path: r.get()?,
                from: r.bool()?,
                to: r.bool()?,
            },
            34 => DocOp::Support {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            42 => DocOp::Wall {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            50 => DocOp::Relate {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            51 => DocOp::Shape {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            43 => DocOp::Mate {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            44 => DocOp::Install {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            45 => DocOp::Harness {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            46 => DocOp::Service {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            47 => DocOp::Key {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            tag => return Err(bad("model op", tag)),
        })
    }
}

/// Tags of fields (stage 005d): what an edit read, as a draft keeps it. Tags 8 (stage 006), 9
/// and 10 (stage 007) came later; 13 is hidden paths (stage 076), 15 a support (stage 013),
/// 16 a mount (stage 022), 18 a placement's mates, 19 the unit installed at it and 22 the
/// harness it carries (stages 01 and 05) (the registry at the top).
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
            Field::Mount(slot) => {
                w.u8(16);
                slot.put(w);
            }
            Field::Hidden(slot, path) => {
                w.u8(13);
                slot.put(w);
                w.put(path);
            }
            Field::Support(slot) => {
                w.u8(15);
                slot.put(w);
            }
            Field::Wall(slot) => {
                w.u8(17);
                slot.put(w);
            }
            Field::Relations(slot) => {
                w.u8(20);
                slot.put(w);
            }
            Field::Shape(slot) => {
                w.u8(21);
                slot.put(w);
            }
            Field::Mate(slot) => {
                w.u8(18);
                slot.put(w);
            }
            Field::Installation(slot) => {
                w.u8(19);
                slot.put(w);
            }
            Field::Harness(slot) => {
                w.u8(22);
                slot.put(w);
            }
            Field::Service(slot) => {
                w.u8(23);
                slot.put(w);
            }
            Field::Key(slot) => {
                w.u8(24);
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
            13 => Field::Hidden(r.get()?, r.get()?),
            15 => Field::Support(r.get()?),
            16 => Field::Mount(r.get()?),
            17 => Field::Wall(r.get()?),
            18 => Field::Mate(r.get()?),
            19 => Field::Installation(r.get()?),
            20 => Field::Relations(r.get()?),
            21 => Field::Shape(r.get()?),
            22 => Field::Harness(r.get()?),
            23 => Field::Service(r.get()?),
            24 => Field::Key(r.get()?),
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
/// The kind byte of an edit record that also names the source root the edit left (Ailuros
/// Authoring, [`super::sources`]): `0` and nothing, or `1` and the root chunk's hash.
const EDIT_RECORD_SOURCED: u8 = 3;

/// What a log record holds after its position: the edit, the revision it produced, the detail
/// its client recorded for its receipt, and the source root it left.
pub type Recorded = (Edit, Hash, Option<Text>, Option<Hash>);

/// Appends the log record of an accepted edit: its log position, the edit, the revision it
/// produced, the detail its client recorded beside it and the source root it left. The record is
/// the edit's receipt.
pub fn put_record(
    w: &mut Writer<'_>,
    seq: u64,
    edit: &Edit,
    revision: &Hash,
    detail: Option<&Text>,
    sources: Option<&Hash>,
) {
    w.u8(EDIT_RECORD_SOURCED);
    w.var(seq);
    edit.put(w);
    put_hash(w, revision);
    w.put(&detail.cloned());
    put_optional_hash(w, sources);
}

/// `0`, or `1` and the hash.
pub fn put_optional_hash(w: &mut Writer<'_>, hash: Option<&Hash>) {
    match hash {
        None => w.u8(0),
        Some(hash) => {
            w.u8(1);
            put_hash(w, hash);
        }
    }
}

/// See [`put_optional_hash`].
pub fn get_optional_hash(r: &mut Reader<'_>) -> Decoded<Option<Hash>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(get_hash(r)?)),
        tag => Err(bad("optional hash", tag)),
    }
}

/// Reads a log record: its log position, and separately the edit, its revision, its detail and
/// its source root, so that a record of an unknown kind still yields its position. A record
/// written before source roots existed names none.
pub fn get_record(payload: &[u8]) -> Decoded<(u64, Decoded<Recorded>)> {
    let mut r = Reader::new(payload);
    let kind = r.u8()?;
    let seq = r.var()?;
    if !matches!(
        kind,
        EDIT_RECORD | EDIT_RECORD_DETAILED | EDIT_RECORD_SOURCED
    ) {
        return Ok((seq, Err(bad("model record", kind))));
    }
    let rest = Edit::get(&mut r)
        .and_then(|edit| Ok((edit, get_hash(&mut r)?)))
        .and_then(|(edit, revision)| {
            let detail: Option<Text> = if kind == EDIT_RECORD {
                None
            } else {
                r.get()?
            };
            let sources = if kind == EDIT_RECORD_SOURCED {
                get_optional_hash(&mut r)?
            } else {
                None
            };
            Ok((edit, revision, detail, sources))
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
        put_record(&mut Writer { buf: &mut buf }, 7, &edit, &[9; 32], None, None);
        assert_eq!(
            get_record(&buf),
            Ok((7, Ok((edit.clone(), [9; 32], None, None))))
        );
        let detail = Text::from("{\"effect\":\"moved\"}");
        let mut buf = Vec::new();
        put_record(
            &mut Writer { buf: &mut buf },
            8,
            &edit,
            &[9; 32],
            Some(&detail),
            Some(&[4; 32]),
        );
        assert_eq!(
            get_record(&buf),
            Ok((8, Ok((edit.clone(), [9; 32], Some(detail.clone()), Some([4; 32])))))
        );
        // A record of 02.T13's kind reads with its detail and no source root.
        let mut detailed = vec![2u8];
        let mut w = Writer { buf: &mut detailed };
        w.var(10);
        edit.put(&mut w);
        put_hash(&mut w, &[9; 32]);
        w.put(&Some(detail.clone()));
        assert_eq!(
            get_record(&detailed),
            Ok((10, Ok((edit.clone(), [9; 32], Some(detail), None))))
        );
        // A record of stage 005b's kind reads with no detail.
        let mut old = vec![1u8];
        let mut w = Writer { buf: &mut old };
        w.var(9);
        edit.put(&mut w);
        put_hash(&mut w, &[9; 32]);
        assert_eq!(get_record(&old), Ok((9, Ok((edit, [9; 32], None, None)))));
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
        assert_eq!(bytes[0], 40, "a placement record");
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
        assert_eq!(bytes[0], 40, "a placement record");
        assert_eq!(decode::<DocOp>(&bytes), Ok(place));
        let remove = DocOp::Remove {
            slot: ids.a,
            was: doc.placements[&ids.a].clone(),
        };
        let bytes = encode(&remove);
        assert_eq!(bytes[0], 41);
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

    /// The Sand of stage 022's fixture mounted on the front of its wall, in a fixture of its own.
    fn wall_mount() -> Mount {
        let (fixture, ids) = lince_scene::doc::mount::wall_and_sand();
        mount_on(&fixture, &ids)
    }

    /// The Sand of `fixture` mounted on the front of `fixture`'s wall. Each fixture makes new ids,
    /// so a mount applied to a document must name that document's wall.
    fn mount_on(
        fixture: &lince_scene::doc::Document,
        ids: &lince_scene::doc::mount::WallAndSand,
    ) -> Mount {
        let pose = fixture.frame(ids.sand).expect("placed");
        lince_scene::doc::mount_at(
            fixture,
            &pose,
            ids.wall,
            &lince_scene::doc::mount::wall_surface(1),
            lince_scene::doc::surface::FRONT,
        )
        .expect("on the front")
    }

    /// Stage 022: a mount, the mount op (tag 22) and the mount field (tag 16) read back; placing
    /// the Sand before it is mounted keeps stage 005c's layout, removing it once mounted is a
    /// placement record.
    #[test]
    fn mounts_read_back() {
        let (mut fixture, ids) = lince_scene::doc::mount::wall_and_sand();
        let mount = mount_on(&fixture, &ids);
        let mounting = DocOp::Mount {
            slot: ids.sand,
            from: None,
            to: Some(mount),
        };
        let bytes = encode(&mounting);
        assert_eq!(bytes[0], 22);
        assert_eq!(decode::<DocOp>(&bytes), Ok(mounting.clone()));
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
        assert_eq!(encode(&held)[0], 41);
        assert_eq!(decode::<DocOp>(&encode(&held)), Ok(held));
        let back = Mount {
            side: Side::Back,
            attached: false,
            ..mount
        };
        assert_eq!(decode::<Mount>(&encode(&back)), Ok(back));
        let field = Field::Mount(ids.sand);
        assert_eq!(decode::<Field>(&encode(&field)), Ok(field));
    }

    /// The placement record (tags 40 and 41): every combination of the optional fields this
    /// version knows (behaviors, a unit, a mount) reads back; a placement with none keeps stage 005c's tags and bytes; the
    /// layouts of stages 006 and 007 still read and are written again as records; a bit this
    /// version does not know, or one naming an empty field, is refused.
    #[test]
    fn placement_records_read_back() {
        let (doc, ids) = lince_scene::doc::sensor_devices();
        let selecting = doc.placements[&ids.first].clone();
        assert!(!selecting.behaviors.is_empty(), "the fixture selects");
        let plain = Placement {
            behaviors: Vec::new(),
            unit: None,
            ..selecting.clone()
        };
        let micro = Some(FrameUnit::power_of_ten(-6));
        let hidden = vec![
            vec![SlotId::generate()],
            vec![SlotId::generate(), SlotId::generate()],
        ];
        let supported = Some(Support {
            edits: vec![SourceEdit::Reorder { by: 5 }, SourceEdit::Split { face: 7 }],
            named: vec![NamedSelection {
                name: Text::from("Handle face"),
                faces: vec![12],
                cardinality: Cardinality::One,
                revision: 2,
                last: Pose::at([
                    Coordinate::binary(-0.4),
                    Coordinate::binary(0.2),
                    Coordinate::binary(0.0),
                ]),
            }],
        });
        let mounted = Some(wall_mount());
        let slot = ids.first;

        // No optional field: tags 10 and 11, byte for byte the layout of stage 005c.
        for (tag, op) in [
            (
                10u8,
                DocOp::Place {
                    slot,
                    placement: plain.clone(),
                },
            ),
            (
                11,
                DocOp::Remove {
                    slot,
                    was: plain.clone(),
                },
            ),
        ] {
            let mut expected = vec![tag];
            let mut w = Writer { buf: &mut expected };
            slot.put(&mut w);
            plain.definition.put(&mut w);
            plain.pose.put(&mut w);
            w.put(&plain.parent);
            w.put(&plain.record);
            w.put(&plain.overrides);
            assert_eq!(encode(&op), expected);
            assert_eq!(decode::<DocOp>(&expected), Ok(op));
        }

        // Every combination of behaviors (bit 0), a unit (bit 1), a mount (bit 2, stage 022),
        // hidden paths (bit 3, stage 076) and a support (bit 4, stage 013): tags 40 and 41.
        for flags in 1..32u64 {
            let p = Placement {
                behaviors: if flags & WITH_BEHAVIORS != 0 {
                    selecting.behaviors.clone()
                } else {
                    Vec::new()
                },
                unit: if flags & WITH_UNIT != 0 { micro } else { None },
                mount: if flags & WITH_MOUNT != 0 {
                    mounted
                } else {
                    None
                },
                hidden: if flags & WITH_HIDDEN != 0 {
                    hidden.clone()
                } else {
                    Vec::new()
                },
                support: if flags & WITH_SUPPORT != 0 {
                    supported.clone()
                } else {
                    None
                },
                ..plain.clone()
            };
            assert_eq!(placement_fields(&p), flags);
            for (tag, op) in [
                (
                    40u8,
                    DocOp::Place {
                        slot,
                        placement: p.clone(),
                    },
                ),
                (
                    41,
                    DocOp::Remove {
                        slot,
                        was: p.clone(),
                    },
                ),
            ] {
                let mut expected = vec![tag];
                let mut w = Writer { buf: &mut expected };
                slot.put(&mut w);
                put_placement_v2(&mut w, &p);
                w.var(flags);
                if flags & WITH_BEHAVIORS != 0 {
                    w.put(&p.behaviors);
                }
                if let Some(unit) = &p.unit {
                    unit.put(&mut w);
                }
                if let Some(mount) = &p.mount {
                    mount.put(&mut w);
                }
                if flags & WITH_HIDDEN != 0 {
                    w.put(&p.hidden);
                }
                if let Some(support) = &p.support {
                    support.put(&mut w);
                }
                let bytes = encode(&op);
                assert_eq!(bytes[0], tag, "flags {flags}");
                assert_eq!(bytes, expected, "flags {flags}");
                assert_eq!(decode::<DocOp>(&bytes), Ok(op));
            }
            assert_eq!(decode::<Placement>(&encode(&p)), Ok(p));
        }
        // A placement that is only mounted is a record too: 40 to place, 41 to remove.
        let only_mounted = Placement {
            mount: mounted,
            ..plain.clone()
        };
        let place = DocOp::Place {
            slot,
            placement: only_mounted.clone(),
        };
        let remove = DocOp::Remove {
            slot,
            was: only_mounted,
        };
        assert_eq!(encode(&place)[0], 40);
        assert_eq!(encode(&remove)[0], 41);

        // Stage 006's layout (tags 16 and 17) and stage 007's (tags 20 and 21) still read.
        let both = Placement {
            behaviors: selecting.behaviors.clone(),
            unit: micro,
            ..plain.clone()
        };
        let behaving = Placement {
            unit: None,
            ..both.clone()
        };
        let measured = Placement {
            behaviors: Vec::new(),
            ..both.clone()
        };
        for (tag, p) in [
            (16u8, &behaving),
            (17, &behaving),
            (20, &both),
            (21, &both),
            (20, &measured),
            (21, &measured),
            (20, &plain),
        ] {
            let mut legacy = vec![tag];
            let mut w = Writer { buf: &mut legacy };
            slot.put(&mut w);
            put_placement_v2(&mut w, p);
            w.put(&p.behaviors);
            if tag >= 20 {
                w.put(&p.unit);
            }
            let placing = tag % 2 == 0;
            let op = if placing {
                DocOp::Place {
                    slot,
                    placement: p.clone(),
                }
            } else {
                DocOp::Remove {
                    slot,
                    was: p.clone(),
                }
            };
            assert_eq!(decode::<DocOp>(&legacy), Ok(op.clone()), "tag {tag}");
            let written = encode(&op)[0];
            let expected = match (placing, placement_fields(p) == 0) {
                (true, true) => 10,
                (false, true) => 11,
                (true, false) => 40,
                (false, false) => 41,
            };
            assert_eq!(
                written, expected,
                "tag {tag} is written again as {expected}"
            );
        }

        // Reject both the first unknown bit and the high bit, even as fields are added.
        for bit in [(!KNOWN_FIELDS).trailing_zeros(), 63] {
            let mut bytes = Vec::new();
            let mut w = Writer { buf: &mut bytes };
            put_placement_v2(&mut w, &plain);
            w.var(WITH_BEHAVIORS | (1u64 << bit));
            w.put(&selecting.behaviors);
            assert_eq!(
                decode::<Placement>(&bytes),
                Err(DecodeError::Tag {
                    what: "placement field",
                    tag: bit as u8,
                })
            );
        }
        // A bit naming an empty field is refused: the encoder writes no bit for it.
        let mut bytes = Vec::new();
        let mut w = Writer { buf: &mut bytes };
        put_placement_v2(&mut w, &plain);
        w.var(WITH_BEHAVIORS);
        w.put(&Vec::<Selection>::new());
        assert!(decode::<Placement>(&bytes).is_err());
        let mut bytes = Vec::new();
        let mut w = Writer { buf: &mut bytes };
        put_placement_v2(&mut w, &plain);
        w.var(WITH_HIDDEN);
        w.put(&Vec::<Vec<SlotId>>::new());
        assert!(decode::<Placement>(&bytes).is_err());

        // Stage 076's hide (op 28) and the field it writes (field tag 13) read back.
        let hide = DocOp::Hide {
            slot,
            path: vec![SlotId::generate()],
            from: false,
            to: true,
        };
        assert_eq!(encode(&hide)[0], 28);
        assert_eq!(decode::<DocOp>(&encode(&hide)), Ok(hide.clone()));
        let written = hide.writes();
        assert!(matches!(written.as_slice(), [Field::Hidden(..)]));
        assert_eq!(
            decode::<Field>(&encode(&written[0])),
            Ok(written[0].clone())
        );
    }

    /// Stage 028: a wall with an opening and a look, the placement record carrying it (bit 5),
    /// the wall op (`DocOp::Wall`, tag 42) and the wall field (tag 17) read back.
    #[test]
    fn walls_read_back() {
        let (doc, ids) = lince_scene::doc::sensor_devices();
        let plain = Placement {
            behaviors: Vec::new(),
            unit: None,
            ..doc.placements[&ids.first].clone()
        };
        let mm = Length::mm;
        let (wall, _) = Wall::new(mm(3_400), mm(2_600), mm(300))
            .expect("wall")
            .with_opening(mm(1_000), mm(900), mm(1_200), mm(1_200))
            .expect("opening");
        let wall = wall.with_appearance(Appearance {
            shading: Shading::Smooth,
            colour: [10, 20, 30, 255],
        });
        assert_eq!(decode::<Wall>(&encode(&wall)), Ok(wall.clone()));
        let walled = Placement {
            wall: Some(wall.clone()),
            ..plain.clone()
        };
        assert_eq!(placement_fields(&walled), WITH_WALL);
        let place = DocOp::Place {
            slot: ids.first,
            placement: walled.clone(),
        };
        let bytes = encode(&place);
        assert_eq!(bytes[0], 40, "a placement record");
        assert_eq!(decode::<DocOp>(&bytes), Ok(place));
        assert_eq!(decode::<Placement>(&encode(&walled)), Ok(walled));
        let longer = wall.with_length(mm(4_000)).expect("longer");
        let shape = DocOp::Wall {
            slot: ids.first,
            from: Some(wall),
            to: Some(longer),
        };
        let bytes = encode(&shape);
        assert_eq!(bytes[0], 42);
        assert_eq!(decode::<DocOp>(&bytes), Ok(shape.clone()));
        assert_eq!(
            decode::<DocOp>(&encode(&shape.inverse())),
            Ok(shape.inverse())
        );
        let field = Field::Wall(ids.first);
        let bytes = encode(&field);
        assert_eq!(bytes[0], 17);
        assert_eq!(decode::<Field>(&bytes), Ok(field));
        // A shading this version does not know is refused.
        let mut bytes = encode(&Wall::new(mm(1_000), mm(1_000), mm(100)).expect("wall"));
        let at = bytes.len() - 6;
        bytes[at] = 9;
        assert_eq!(
            decode::<Wall>(&bytes),
            Err(DecodeError::Tag {
                what: "wall shading",
                tag: 9,
            })
        );
    }

    /// Stage 034: a placement holding relations is a placement record with bit 6; relating is
    /// tag 50 and the relations field tag 20; every motion and writer reads back.
    #[test]
    fn relations_read_back() {
        let (doc, ids) = lince_scene::doc::arm_mechanism();
        let carriage = doc.placements[&ids.carriage].clone();
        assert_eq!(placement_fields(&carriage), WITH_RELATIONS);
        let place = DocOp::Place {
            slot: ids.carriage,
            placement: carriage.clone(),
        };
        let bytes = encode(&place);
        assert_eq!(bytes[0], 40);
        assert_eq!(decode::<DocOp>(&bytes), Ok(place));
        let mut all = Vec::new();
        for (i, motion) in Motion::ALL.into_iter().enumerate() {
            let writer = [
                RelationWriter::Author,
                RelationWriter::Rig,
                RelationWriter::Dynamics,
            ][i % 3];
            all.push(Relation {
                name: Text::from(format!("R{i}")),
                motion,
                writer,
                value: if motion.has_value() { 0.25 } else { 0.0 },
                limits: motion.is_joint().then_some(Limits {
                    lower: -1.0,
                    upper: 1.0,
                }),
                ..carriage.relations[0].clone()
            });
        }
        let relate = DocOp::Relate {
            slot: ids.carriage,
            from: carriage.relations.clone(),
            to: all,
        };
        let bytes = encode(&relate);
        assert_eq!(bytes[0], 50);
        assert_eq!(decode::<DocOp>(&bytes), Ok(relate));
        let field = Field::Relations(ids.carriage);
        assert_eq!(encode(&field)[0], 20);
        assert_eq!(decode::<Field>(&encode(&field)), Ok(field));
        // A shape (bit 7, op 51, field 21) reads back with every feature.
        let shape = Shape {
            features: vec![
                Feature::Block {
                    size: [0.4, 0.05, 0.03],
                },
                Feature::Sweep { length: 0.1 },
                Feature::Fillet { radius: 0.005 },
                Feature::Chamfer { distance: 0.002 },
                Feature::Shell { thickness: 0.003 },
                Feature::Pattern {
                    count: 3,
                    pitch: 0.05,
                    diameter: 0.01,
                },
            ],
            anchors: vec![Anchor {
                relation: Text::from("Shoulder"),
                face: 1,
            }],
        };
        let shaped = Placement {
            shape: Some(shape.clone()),
            ..carriage.clone()
        };
        assert_eq!(placement_fields(&shaped), WITH_RELATIONS | WITH_SHAPE);
        assert_eq!(decode::<Placement>(&encode(&shaped)), Ok(shaped));
        let reshape = DocOp::Shape {
            slot: ids.carriage,
            from: None,
            to: Some(shape),
        };
        let bytes = encode(&reshape);
        assert_eq!(bytes[0], 51);
        assert_eq!(decode::<DocOp>(&bytes), Ok(reshape));
        let field = Field::Shape(ids.carriage);
        assert_eq!(encode(&field)[0], 21);
        assert_eq!(decode::<Field>(&encode(&field)), Ok(field));
        // A record with bit 6 and no relation is refused.
        let mut bytes = Vec::new();
        let mut w = Writer { buf: &mut bytes };
        put_placement_v2(&mut w, &carriage);
        w.var(WITH_RELATIONS);
        w.put(&Vec::<Relation>::new());
        assert!(decode::<Placement>(&bytes).is_err());
    }
}
