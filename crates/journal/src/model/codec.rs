//! The encoding of model documents, their edits and the store's records, in the journal's
//! explicit format ([`crate::codec`]): tags are never reused or renumbered, and a change of
//! layout takes a new tag.

use std::collections::BTreeMap;

use lince_scene::doc::surface::{Chart, FaceId};
use lince_scene::doc::{
    CanvasLink, Coordinate, Decimal, Definition, DefinitionKind, DocOp, MAX_SCALE, Mount,
    NO_ROTATION, Override, Placement, Pose, Side, Slot,
};
use lince_scene::ids::{DocumentId, ObjectId, OccurrenceId, RecordId, RevisionId, SlotId};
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
    SlotId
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
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            0 => Ok(DefinitionKind::Part),
            1 => Ok(DefinitionKind::Material { grade: r.text()? }),
            2 => Ok(DefinitionKind::Unit { symbol: r.text()? }),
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

/// A placement as stage 005c wrote it (the ops of tags 10 and 11): no mount. A placement with no
/// mount is still written so, and keeps the bytes it had.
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
        mount: None,
    })
}

/// A placement with its mount (the ops of tags 23 and 24, stage 022).
impl Codec for Placement {
    fn put(&self, w: &mut Writer<'_>) {
        put_placement_v2(w, self);
        w.put(&self.mount);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let mut placement = placement_v2(r)?;
        placement.mount = r.get()?;
        Ok(placement)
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
/// tags 6 to 14, and (stage 022) 22 for a mount, 23 and 24 for placing and removing a mounted
/// placement (a placement without a mount is still written with tags 10 and 11, same bytes).
///
/// Reserved ranges while the stages land: 15–17 for stage 006 (behavior selections), 18–21 for
/// stage 007 (frame units), 22–24 for stage 022 (mounts). Never reuse one for another layout.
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
                if placement.mount.is_none() {
                    w.u8(10);
                    slot.put(w);
                    put_placement_v2(w, placement);
                } else {
                    w.u8(23);
                    slot.put(w);
                    placement.put(w);
                }
            }
            DocOp::Remove { slot, was } => {
                if was.mount.is_none() {
                    w.u8(11);
                    slot.put(w);
                    put_placement_v2(w, was);
                } else {
                    w.u8(24);
                    slot.put(w);
                    was.put(w);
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
            DocOp::Mount { slot, from, to } => {
                w.u8(22);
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
            22 => DocOp::Mount {
                slot: r.get()?,
                from: r.get()?,
                to: r.get()?,
            },
            23 => DocOp::Place {
                slot: r.get()?,
                placement: r.get()?,
            },
            24 => DocOp::Remove {
                slot: r.get()?,
                was: r.get()?,
            },
            tag => return Err(bad("model op", tag)),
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

/// The kind byte of an edit record in the log.
const EDIT_RECORD: u8 = 1;

/// Appends the log record of an accepted edit: its log position, the edit, and the revision
/// it produced. The record is the edit's receipt.
pub fn put_record(w: &mut Writer<'_>, seq: u64, edit: &Edit, revision: &Hash) {
    w.u8(EDIT_RECORD);
    w.var(seq);
    edit.put(w);
    put_hash(w, revision);
}

/// Reads a log record: its log position, and separately the edit and its revision, so that a
/// record of an unknown kind still yields its position.
pub fn get_record(payload: &[u8]) -> Decoded<(u64, Decoded<(Edit, Hash)>)> {
    let mut r = Reader::new(payload);
    let kind = r.u8()?;
    let seq = r.var()?;
    if kind != EDIT_RECORD {
        return Ok((seq, Err(bad("model record", kind))));
    }
    let rest = Edit::get(&mut r)
        .and_then(|edit| Ok((edit, get_hash(&mut r)?)))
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
        put_record(&mut Writer { buf: &mut buf }, 7, &edit, &[9; 32]);
        assert_eq!(get_record(&buf), Ok((7, Ok((edit, [9; 32])))));
    }
}
