//! A model document as a tree of content-addressed chunks (M1.R5 to M1.R7, D02.4).
//!
//! Definitions and placements are each a canonical hash-array-mapped trie keyed by their id: a
//! node holding at most [`LEAF_MAX`] keys is a leaf, a larger one branches sixteen ways on the
//! next four bits of a fixed mix of the key. The shape depends on the set of keys alone, never on
//! the order they came in, so the same content gives the same tree along any edit history.
//!
//! A leaf is one chunk of columns: each column has an explicit field id and version, and rows
//! name their definition and Record through a dictionary local to the chunk, so a row holds a
//! 16-byte id and 32-bit indices. A branch is one chunk of its children's digests. The header
//! chunk holds the document's identity, its canvas link and the two roots. Every chunk is
//! addressed by the BLAKE3 digest of its stored bytes, and the header's digest is the
//! document's [`Revision`]. An edit rewrites the chunks on the path to what it changed: one leaf
//! and its branches.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use lince_scene::doc::finish::Shape;
use lince_scene::doc::mount::{Harness, Installation, Mate, Service};
use lince_scene::doc::{
    Calibration, CanvasLink, Decimal, Definition, DefinitionKind, DocOp, Document, FrameUnit,
    Mount, NO_ROTATION, Override, Placement, Pose, Relation, Selection, Support, Wall,
};
use lince_scene::ids::{DocumentId, OccurrenceId, RecordId, RevisionId, SlotId};
use lince_scene::model::{Text, WorldPos};
use lince_scene::pid::Pid;

use super::codec::{Hash, get_hash, get_slots, put_hash, put_slots};
use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};

/// Children of a branch.
pub const FANOUT: usize = 16;
/// The most keys a leaf holds above the deepest level.
pub const LEAF_MAX: usize = 64;
/// The deepest level: four bits of the key's mix per level.
pub const MAX_DEPTH: usize = 16;

/// The first byte of a chunk: what it holds.
const PLACEMENTS: u8 = 1;
const DEFINITIONS: u8 = 2;
const BRANCH: u8 = 3;
const HEADER: u8 = 4;
/// The first byte of a chunk of receipts (`super::store`).
pub const RECEIPTS: u8 = 5;
/// The first byte of a chunk of receipts with their details (02.T13).
pub const RECEIPTS_DETAILED: u8 = 6;
/// The first byte of a chunk of receipts with their details and the source root each left
/// (Ailuros Authoring, [`super::sources`]). Kinds 7 and 9 are the source chunks themselves.
pub const RECEIPTS_SOURCED: u8 = 8;

/// The version of the header layout written for a document shown at the default calibration.
const HEADER_VERSION: u8 = 1;
/// The version of the header layout that adds the canvas calibration (stage 007), written only
/// when it is not the default, so a document that never changed it keeps its revision.
const HEADER_CALIBRATED: u8 = 2;

/// The revision of a model document: the BLAKE3 digest of its header chunk, which depends on its
/// content alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Revision(pub Hash);

impl Revision {
    /// The first twelve hexadecimal digits.
    pub fn short(&self) -> String {
        self.to_string()[..12].to_string()
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Revision({self})")
    }
}

/// The BLAKE3 digest of stored bytes.
pub fn digest(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

/// A fixed mix of a key's bits: placement ids sort by time, so their high bits alone would put
/// every recent placement in one branch.
fn spread(key: Pid) -> u64 {
    let mut z = (key.0 as u64) ^ ((key.0 >> 64) as u64).rotate_left(31);
    z = (z ^ (z >> 33)).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    z = (z ^ (z >> 33)).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    z ^ (z >> 33)
}

fn bucket(key: Pid, depth: usize) -> usize {
    ((spread(key) >> (4 * depth)) & 0xF) as usize
}

/// Appends a column: its field id, its version and its bytes.
fn column(out: &mut Vec<u8>, id: u8, version: u8, fill: impl FnOnce(&mut Writer<'_>)) {
    let mut bytes = Vec::new();
    fill(&mut Writer { buf: &mut bytes });
    out.push(id);
    out.push(version);
    Writer { buf: out }.bytes(&bytes);
}

/// The columns of a leaf by field id, with their versions. A field this version does not know
/// is skipped: its column is still covered by the chunk's digest.
fn columns<'a>(r: &mut Reader<'a>) -> Decoded<BTreeMap<u8, (u8, &'a [u8])>> {
    let n = r.count(3)?;
    let mut out = BTreeMap::new();
    for _ in 0..n {
        let id = r.u8()?;
        let version = r.u8()?;
        let bytes = r.bytes()?;
        if out.insert(id, (version, bytes)).is_some() {
            return Err(DecodeError::Tag {
                what: "repeated field",
                tag: id,
            });
        }
    }
    Ok(out)
}

/// The column `id` at version 1, which a leaf must have.
fn required<'a>(fields: &BTreeMap<u8, (u8, &'a [u8])>, id: u8) -> Decoded<Reader<'a>> {
    optional(fields, id)?.ok_or(DecodeError::Truncated)
}

/// The column `id` at version 1, if the leaf has it: a column added after stage 005b, whose
/// leaves lack it and read as its default.
fn optional<'a>(fields: &BTreeMap<u8, (u8, &'a [u8])>, id: u8) -> Decoded<Option<Reader<'a>>> {
    match fields.get(&id) {
        Some((1, bytes)) => Ok(Some(Reader::new(bytes))),
        Some((version, _)) => Err(DecodeError::Tag {
            what: "field version",
            tag: *version,
        }),
        None => Ok(None),
    }
}

/// Reads `n` values of an optional column, each with `read`, or `n` defaults without it.
fn each_or<T: Clone>(
    fields: &BTreeMap<u8, (u8, &[u8])>,
    id: u8,
    n: usize,
    default: T,
    read: impl Fn(&mut Reader<'_>) -> Decoded<T>,
) -> Decoded<Vec<T>> {
    match optional(fields, id)? {
        None => Ok(vec![default; n]),
        Some(mut c) => {
            let out = (0..n).map(|_| read(&mut c)).collect::<Decoded<Vec<T>>>()?;
            c.finish()?;
            Ok(out)
        }
    }
}

/// A dictionary of ids local to a chunk, ascending, and the index of each row's id in it.
fn dictionary(ids: impl Iterator<Item = Option<Pid>> + Clone) -> (Vec<Pid>, Vec<u32>) {
    let mut dict: Vec<Pid> = ids.clone().flatten().collect();
    dict.sort_unstable();
    dict.dedup();
    let index = ids
        .map(|id| id.map_or(u32::MAX, |id| dict.binary_search(&id).unwrap_or(0) as u32))
        .collect();
    (dict, index)
}

fn put_dictionary(w: &mut Writer<'_>, dict: &[Pid], index: &[u32]) {
    w.var(dict.len() as u64);
    for id in dict {
        w.pid(*id);
    }
    for i in index {
        w.u32(*i);
    }
}

fn get_dictionary(r: &mut Reader<'_>, n: usize, optional: bool) -> Decoded<Vec<Option<Pid>>> {
    let d = r.count(16)?;
    let dict: Vec<Pid> = (0..d).map(|_| r.pid()).collect::<Decoded<_>>()?;
    (0..n)
        .map(|_| match r.u32()? {
            u32::MAX if optional => Ok(None),
            i => dict
                .get(i as usize)
                .copied()
                .map(Some)
                .ok_or(DecodeError::Length),
        })
        .collect()
}

/// The key of a table: a kind of id over the 16 bytes the trie spreads.
pub trait TableKey: Copy + Ord {
    fn pid(self) -> Pid;
    fn of(pid: Pid) -> Self;
}

impl TableKey for SlotId {
    fn pid(self) -> Pid {
        self.0
    }
    fn of(pid: Pid) -> Self {
        SlotId(pid)
    }
}

impl TableKey for RevisionId {
    fn pid(self) -> Pid {
        self.0
    }
    fn of(pid: Pid) -> Self {
        RevisionId(pid)
    }
}

/// Rows a leaf chunk holds.
pub trait Rows: Sized {
    /// The first byte of a leaf of these rows.
    const KIND: u8;
    /// What the rows are keyed by.
    type Key: TableKey;
    /// Appends the leaf of the rows of `keys`, ascending, as columns.
    fn put_leaf(keys: &[Pid], table: &BTreeMap<Self::Key, Self>, out: &mut Vec<u8>);
    /// Reads the rows of a leaf, after its kind byte.
    fn get_leaf(r: &mut Reader<'_>) -> Decoded<Vec<(Self::Key, Self)>>;
}

fn rows<'a, K: TableKey, R>(
    keys: &'a [Pid],
    table: &'a BTreeMap<K, R>,
) -> impl Iterator<Item = &'a R> + Clone {
    keys.iter().filter_map(move |k| table.get(&K::of(*k)))
}

fn put_keys(out: &mut Vec<u8>, keys: &[Pid]) {
    column(out, 1, 1, |w| keys.iter().for_each(|k| w.pid(*k)));
}

fn get_keys(fields: &BTreeMap<u8, (u8, &[u8])>, n: usize) -> Decoded<Vec<Pid>> {
    let mut r = required(fields, 1)?;
    let keys = (0..n).map(|_| r.pid()).collect::<Decoded<Vec<Pid>>>()?;
    r.finish()?;
    if keys.windows(2).any(|w| w[0] >= w[1]) {
        return Err(DecodeError::Tag {
            what: "key order",
            tag: 0,
        });
    }
    Ok(keys)
}

/// A placement leaf's columns: 1 keys, 2 definitions, 3 offsets and 4 typed decimals by axis,
/// 5 Records (stage 005b's), then 6 cells by axis, 7 rotations, 8 scales, 9 frame parents and 10
/// overrides (stage 005c's, read as the identity's and as none from a leaf that lacks them).
///
/// Optional fields keep one column each, by id, never one column of flags: a column is written
/// only by a leaf one of whose placements holds that field, so a leaf none of whose placements
/// holds any keeps the ten columns, the bytes and the digest of stage 005c, and adding a field
/// never changes the revision of a document that does not use it. The count before the columns
/// is how many there are, not the highest id: every column carries its id and is read by it, so
/// any optional column may be absent, and a missing one reads as the field's default. The
/// columns follow the placement record's flag bits (the registry in `super::codec`):
///
/// | column | field                  | flag bit | stage | here          |
/// |--------|------------------------|----------|-------|---------------|
/// | 11     | behavior selections    | 0        | 006   | written, read |
/// | 12     | the unit a frame takes | 1        | 007   | written, read |
/// | 13     | mount                  | 2        | 022   | written, read |
/// | 15     | hidden paths           | 3        | 076   | written, read |
/// | 17     | support                | 4        | 013   | written, read |
/// | 18     | an analytic wall       | 5        | 028   | written, read |
/// | 19     | mates between its occurrences | 8   | 05    | written, read |
/// | 20     | relations to the parent | 6       | 034   | written, read |
/// | 21     | an exact part history  | 7        | 062   | written, read |
/// | 22     | the unit installed at it | 9      | 01    | written, read |
/// | 23     | the harness it carries | 10       | 05    | written, read |
/// | 24     | earlier intervals and wear readings | 11 | 01 | written, read |
/// | 25     | the local placement key | 12      | 02    | written, read |
///
/// Columns 14 and 16 are free; a new field takes the next free column from 26. A stage
/// that brings a field adds its `any` to `optional` in [`Rows::put_leaf`], writes its column after
/// the lower ids, and reads it with `each_or` in [`Rows::get_leaf`].
impl Rows for Placement {
    const KIND: u8 = PLACEMENTS;
    type Key = SlotId;

    fn put_leaf(keys: &[Pid], table: &BTreeMap<SlotId, Self>, out: &mut Vec<u8>) {
        let mut w = Writer { buf: &mut *out };
        // The column encoders scan the same placements many times. Resolve each
        // key once, keeping the canonical key order and borrowing the original rows.
        let mut resolved = Vec::with_capacity(keys.len());
        resolved.extend(rows(keys, table));
        let placed = resolved.iter().copied();
        let selecting = placed.clone().any(|p| !p.behaviors.is_empty());
        let declaring = placed.clone().any(|p| p.unit.is_some());
        let mounting = placed.clone().any(|p| p.mount.is_some());
        let hiding = placed.clone().any(|p| !p.hidden.is_empty());
        let supporting = placed.clone().any(|p| p.support.is_some());
        let walling = placed.clone().any(|p| p.wall.is_some());
        let mating = placed.clone().any(|p| !p.mates.is_empty());
        let relating = placed.clone().any(|p| !p.relations.is_empty());
        let shaping = placed.clone().any(|p| p.shape.is_some());
        let installing = placed.clone().any(|p| p.installation.is_some());
        let harnessing = placed.clone().any(|p| p.harness.is_some());
        let servicing = placed.clone().any(|p| !p.service.is_empty());
        let keying = placed.clone().any(|p| p.key.is_some());
        // The optional columns this leaf writes, in column order.
        let optional = [
            selecting, declaring, mounting, hiding, supporting, walling, mating, relating, shaping,
            installing, harnessing, servicing, keying,
        ];
        w.u8(Self::KIND);
        w.var(keys.len() as u64);
        w.var(10 + optional.iter().filter(|written| **written).count() as u64);
        put_keys(out, keys);
        let (definitions, index) = dictionary(placed.clone().map(|p| Some(p.definition.0)));
        column(out, 2, 1, |w| put_dictionary(w, &definitions, &index));
        column(out, 3, 1, |w| {
            for axis in 0..3 {
                placed.clone().for_each(|p| w.f64(p.pose.at.offset[axis]));
            }
        });
        column(out, 4, 1, |w| {
            for axis in 0..3 {
                placed.clone().for_each(|p| w.put(&p.pose.typed[axis]));
            }
        });
        let (records, index) = dictionary(placed.clone().map(|p| p.record.map(|r| r.0)));
        column(out, 5, 1, |w| put_dictionary(w, &records, &index));
        column(out, 6, 1, |w| {
            for axis in 0..3 {
                placed.clone().for_each(|p| w.ivar(p.pose.at.cell[axis]));
            }
        });
        column(out, 7, 1, |w| {
            placed
                .clone()
                .for_each(|p| p.pose.rotation.iter().for_each(|v| w.f64(*v)))
        });
        column(out, 8, 1, |w| {
            placed.clone().for_each(|p| w.f64(p.pose.scale))
        });
        let (parents, index) = dictionary(placed.clone().map(|p| p.parent.map(|s| s.0)));
        column(out, 9, 1, |w| put_dictionary(w, &parents, &index));
        column(out, 10, 1, |w| {
            placed.clone().for_each(|p| w.put(&p.overrides))
        });
        if selecting {
            column(out, 11, 1, |w| {
                placed.clone().for_each(|p| w.put(&p.behaviors))
            });
        }
        if declaring {
            column(out, 12, 1, |w| placed.clone().for_each(|p| w.put(&p.unit)));
        }
        if mounting {
            column(out, 13, 1, |w| placed.clone().for_each(|p| w.put(&p.mount)));
        }
        if hiding {
            column(out, 15, 1, |w| {
                placed.clone().for_each(|p| w.put(&p.hidden))
            });
        }
        if supporting {
            column(out, 17, 1, |w| {
                placed.clone().for_each(|p| w.put(&p.support))
            });
        }
        if walling {
            column(out, 18, 1, |w| placed.clone().for_each(|p| w.put(&p.wall)));
        }
        if mating {
            column(out, 19, 1, |w| placed.clone().for_each(|p| w.put(&p.mates)));
        }
        if relating {
            column(out, 20, 1, |w| {
                placed.clone().for_each(|p| w.put(&p.relations))
            });
        }
        if shaping {
            column(out, 21, 1, |w| placed.clone().for_each(|p| w.put(&p.shape)));
        }
        if installing {
            column(out, 22, 1, |w| {
                placed.clone().for_each(|p| w.put(&p.installation))
            });
        }
        if harnessing {
            column(out, 23, 1, |w| placed.clone().for_each(|p| w.put(&p.harness)));
        }
        if servicing {
            column(out, 24, 1, |w| placed.clone().for_each(|p| w.put(&p.service)));
        }
        if keying {
            column(out, 25, 1, |w| placed.for_each(|p| w.put(&p.key)));
        }
    }

    fn get_leaf(r: &mut Reader<'_>) -> Decoded<Vec<(SlotId, Self)>> {
        let n = r.count(16)?;
        let fields = columns(r)?;
        let keys = get_keys(&fields, n)?;
        let mut c = required(&fields, 2)?;
        let definitions = get_dictionary(&mut c, n, false)?;
        c.finish()?;
        let mut c = required(&fields, 3)?;
        let mut offsets = vec![[0.0f64; 3]; n];
        for axis in 0..3 {
            for row in offsets.iter_mut() {
                row[axis] = c.f64()?;
            }
        }
        c.finish()?;
        let mut c = required(&fields, 4)?;
        let mut typed = vec![[None::<Decimal>; 3]; n];
        for axis in 0..3 {
            for row in typed.iter_mut() {
                row[axis] = c.get()?;
            }
        }
        c.finish()?;
        let mut c = required(&fields, 5)?;
        let records = get_dictionary(&mut c, n, true)?;
        c.finish()?;
        let mut cells = vec![[0i64; 3]; n];
        if let Some(mut c) = optional(&fields, 6)? {
            for axis in 0..3 {
                for row in cells.iter_mut() {
                    row[axis] = c.ivar()?;
                }
            }
            c.finish()?;
        }
        let rotations = each_or(&fields, 7, n, NO_ROTATION, |c| {
            Ok([c.f64()?, c.f64()?, c.f64()?, c.f64()?])
        })?;
        let scales = each_or(&fields, 8, n, 1.0, |c| c.f64())?;
        let parents = match optional(&fields, 9)? {
            None => vec![None; n],
            Some(mut c) => {
                let parents = get_dictionary(&mut c, n, true)?;
                c.finish()?;
                parents
            }
        };
        let overrides = each_or(&fields, 10, n, Vec::new(), <Vec<Override> as Codec>::get)?;
        let behaviors = each_or(&fields, 11, n, Vec::new(), <Vec<Selection> as Codec>::get)?;
        let units = each_or(&fields, 12, n, None, <Option<FrameUnit> as Codec>::get)?;
        let mounts = each_or(&fields, 13, n, None, <Option<Mount> as Codec>::get)?;
        let hidden = each_or(&fields, 15, n, Vec::new(), <Vec<Vec<SlotId>> as Codec>::get)?;
        let supports = each_or(&fields, 17, n, None, <Option<Support> as Codec>::get)?;
        let walls = each_or(&fields, 18, n, None, <Option<Wall> as Codec>::get)?;
        let mates = each_or(&fields, 19, n, Vec::new(), <Vec<Mate> as Codec>::get)?;
        let relations = each_or(&fields, 20, n, Vec::new(), <Vec<Relation> as Codec>::get)?;
        let shapes = each_or(&fields, 21, n, None, <Option<Shape> as Codec>::get)?;
        let installations = each_or(&fields, 22, n, None, <Option<Installation> as Codec>::get)?;
        let harnesses = each_or(&fields, 23, n, None, <Option<Harness> as Codec>::get)?;
        let services = each_or(&fields, 24, n, Service::default(), <Service as Codec>::get)?;
        let keys_of = each_or(&fields, 25, n, None, <Option<Text> as Codec>::get)?;
        Ok(overrides
            .into_iter()
            .zip(behaviors)
            .zip(units)
            .zip(mounts)
            .zip(hidden)
            .zip(supports)
            .zip(walls)
            .zip(relations)
            .zip(shapes)
            .enumerate()
            .map(
                |(
                    i,
                    (
                        (
                            ((((((overrides, behaviors), unit), mount), hidden), support), wall),
                            relations,
                        ),
                        shape,
                    ),
                )| {
                    (
                        SlotId(keys[i]),
                        Placement {
                            definition: RevisionId(definitions[i].unwrap_or_default()),
                            pose: Pose {
                                at: WorldPos {
                                    cell: cells[i],
                                    offset: offsets[i],
                                },
                                typed: typed[i],
                                rotation: rotations[i],
                                scale: scales[i],
                            },
                            parent: parents[i].map(SlotId),
                            record: records[i].map(RecordId),
                            overrides,
                            behaviors,
                            unit,
                            mount,
                            hidden,
                            support,
                            wall,
                            relations,
                            shape,
                            // Four fields of stages 01 and 05, read by row rather than
                            // through another level of `zip`.
                            mates: mates[i].clone(),
                            installation: installations[i].clone(),
                            harness: harnesses[i].clone(),
                            service: services[i].clone(),
                            key: keys_of[i].clone(),
                        },
                    )
                },
            )
            .collect())
    }
}

impl Rows for Definition {
    const KIND: u8 = DEFINITIONS;
    type Key = RevisionId;

    fn put_leaf(keys: &[Pid], table: &BTreeMap<RevisionId, Self>, out: &mut Vec<u8>) {
        let mut w = Writer { buf: &mut *out };
        w.u8(Self::KIND);
        w.var(keys.len() as u64);
        w.var(8);
        put_keys(out, keys);
        let defined = rows(keys, table);
        column(out, 2, 1, |w| defined.clone().for_each(|d| w.pid(d.part.0)));
        column(out, 3, 1, |w| defined.clone().for_each(|d| w.text(&d.name)));
        column(out, 4, 1, |w| defined.clone().for_each(|d| w.put(&d.kind)));
        column(out, 5, 1, |w| {
            defined.clone().for_each(|d| w.put(&d.source))
        });
        column(out, 6, 1, |w| {
            defined.clone().for_each(|d| w.put(&d.requires))
        });
        column(out, 7, 1, |w| {
            defined.clone().for_each(|d| w.bool(d.local_only))
        });
        column(out, 8, 1, |w| defined.for_each(|d| put_slots(w, &d.slots)));
    }

    fn get_leaf(r: &mut Reader<'_>) -> Decoded<Vec<(RevisionId, Self)>> {
        let n = r.count(16)?;
        let fields = columns(r)?;
        let keys = get_keys(&fields, n)?;
        fn each<T>(
            fields: &BTreeMap<u8, (u8, &[u8])>,
            id: u8,
            n: usize,
            read: impl Fn(&mut Reader<'_>) -> Decoded<T>,
        ) -> Decoded<Vec<T>> {
            let mut c = required(fields, id)?;
            let out = (0..n).map(|_| read(&mut c)).collect::<Decoded<Vec<T>>>()?;
            c.finish()?;
            Ok(out)
        }
        let parts = each(&fields, 2, n, |c| c.pid())?;
        let names = each(&fields, 3, n, |c| c.text())?;
        let kinds = each(&fields, 4, n, <DefinitionKind as Codec>::get)?;
        let sources = each(&fields, 5, n, <Option<DocumentId> as Codec>::get)?;
        let requires = each(&fields, 6, n, <Vec<RevisionId> as Codec>::get)?;
        let local = each(&fields, 7, n, |c| c.bool())?;
        let slots = each_or(&fields, 8, n, BTreeMap::new(), get_slots)?;
        Ok(keys
            .into_iter()
            .zip(parts)
            .zip(names)
            .zip(kinds)
            .zip(sources)
            .zip(requires)
            .zip(local)
            .zip(slots)
            .map(
                |(((((((key, part), name), kind), source), requires), local_only), slots)| {
                    (
                        RevisionId(key),
                        Definition {
                            part: lince_scene::ids::ObjectId(part),
                            name,
                            kind,
                            source,
                            requires,
                            local_only,
                            slots,
                        },
                    )
                },
            )
            .collect())
    }
}

/// A node of a trie: its keys or its sixteen children, and its chunk's digest once computed.
#[derive(Clone, Debug)]
enum Node {
    Leaf {
        keys: Vec<Pid>,
        hash: Option<Hash>,
    },
    Branch {
        children: Vec<Node>,
        count: usize,
        hash: Option<Hash>,
    },
}

/// The canonical node of `keys` at `depth`.
fn build(mut keys: Vec<Pid>, depth: usize) -> Node {
    if keys.len() <= LEAF_MAX || depth >= MAX_DEPTH {
        keys.sort_unstable();
        return Node::Leaf { keys, hash: None };
    }
    let count = keys.len();
    let mut groups: Vec<Vec<Pid>> = vec![Vec::new(); FANOUT];
    for key in keys {
        groups[bucket(key, depth)].push(key);
    }
    Node::Branch {
        children: groups.into_iter().map(|g| build(g, depth + 1)).collect(),
        count,
        hash: None,
    }
}

impl Node {
    fn len(&self) -> usize {
        match self {
            Node::Leaf { keys, .. } => keys.len(),
            Node::Branch { count, .. } => *count,
        }
    }

    fn collect(&self, out: &mut Vec<Pid>) {
        match self {
            Node::Leaf { keys, .. } => out.extend_from_slice(keys),
            Node::Branch { children, .. } => children.iter().for_each(|c| c.collect(out)),
        }
    }

    fn insert(&mut self, key: Pid, depth: usize) -> bool {
        let inserted = match self {
            Node::Leaf { keys, hash } => match keys.binary_search(&key) {
                Ok(_) => false,
                Err(at) => {
                    keys.insert(at, key);
                    *hash = None;
                    true
                }
            },
            Node::Branch {
                children,
                count,
                hash,
            } => {
                let inserted = children[bucket(key, depth)].insert(key, depth + 1);
                if inserted {
                    *count += 1;
                    *hash = None;
                }
                inserted
            }
        };
        if matches!(&*self, Node::Leaf { keys, .. } if keys.len() > LEAF_MAX && depth < MAX_DEPTH) {
            let mut keys = Vec::new();
            self.collect(&mut keys);
            *self = build(keys, depth);
        }
        inserted
    }

    fn remove(&mut self, key: Pid, depth: usize) -> bool {
        let removed = match self {
            Node::Leaf { keys, hash } => match keys.binary_search(&key) {
                Ok(at) => {
                    keys.remove(at);
                    *hash = None;
                    true
                }
                Err(_) => false,
            },
            Node::Branch {
                children,
                count,
                hash,
            } => {
                let removed = children[bucket(key, depth)].remove(key, depth + 1);
                if removed {
                    *count -= 1;
                    *hash = None;
                }
                removed
            }
        };
        if matches!(&*self, Node::Branch { count, .. } if *count <= LEAF_MAX) {
            let mut keys = Vec::new();
            self.collect(&mut keys);
            keys.sort_unstable();
            *self = Node::Leaf { keys, hash: None };
        }
        removed
    }

    fn touch(&mut self, key: Pid, depth: usize) {
        match self {
            Node::Leaf { hash, .. } => *hash = None,
            Node::Branch { children, hash, .. } => {
                *hash = None;
                children[bucket(key, depth)].touch(key, depth + 1);
            }
        }
    }

    /// The node's digest, computing the digests an edit cleared. With `out`, the chunks
    /// encoded for that are collected there, children before their parents, unless `known`.
    fn hash<R: Rows>(
        &mut self,
        table: &BTreeMap<R::Key, R>,
        mut out: Option<&mut Vec<(Hash, Vec<u8>)>>,
        known: &dyn Fn(&Hash) -> bool,
    ) -> Hash {
        if let Some(h) = self.cached() {
            return h;
        }
        let mut bytes = Vec::new();
        match self {
            Node::Leaf { keys, .. } => R::put_leaf(keys, table, &mut bytes),
            Node::Branch {
                children, count, ..
            } => {
                let mut sums = Vec::with_capacity(FANOUT);
                for child in children.iter_mut() {
                    let len = child.len();
                    let h = if len > 0 {
                        Some(child.hash(table, out.as_deref_mut(), known))
                    } else {
                        None
                    };
                    sums.push((len, h));
                }
                put_branch(&mut bytes, *count, &sums);
            }
        }
        let h = digest(&bytes);
        if let Some(out) = out
            && !known(&h)
        {
            out.push((h, bytes));
        }
        match self {
            Node::Leaf { hash, .. } | Node::Branch { hash, .. } => *hash = Some(h),
        }
        h
    }

    fn cached(&self) -> Option<Hash> {
        match self {
            Node::Leaf { hash, .. } | Node::Branch { hash, .. } => *hash,
        }
    }

    /// Forgets the cached digests of nodes whose chunks are not stored, so that collecting the
    /// chunks of a snapshot encodes them again.
    fn clear_unknown(&mut self, known: &dyn Fn(&Hash) -> bool) {
        if self.cached().is_some_and(|h| known(&h)) {
            return;
        }
        match self {
            Node::Leaf { hash, .. } => *hash = None,
            Node::Branch { children, hash, .. } => {
                *hash = None;
                children.iter_mut().for_each(|c| c.clear_unknown(known));
            }
        }
    }
}

fn put_branch(out: &mut Vec<u8>, count: usize, children: &[(usize, Option<Hash>)]) {
    let mut w = Writer { buf: out };
    w.u8(BRANCH);
    w.var(count as u64);
    for (len, hash) in children {
        w.var(*len as u64);
        if let Some(hash) = hash {
            put_hash(&mut w, hash);
        }
    }
}

/// One table's trie.
#[derive(Clone, Debug)]
struct Trie {
    root: Node,
}

impl Trie {
    fn of(keys: impl Iterator<Item = Pid>) -> Trie {
        Trie {
            root: build(keys.collect(), 0),
        }
    }

    fn insert(&mut self, key: Pid) {
        self.root.insert(key, 0);
    }

    fn remove(&mut self, key: Pid) {
        self.root.remove(key, 0);
    }

    fn touch(&mut self, key: Pid) {
        self.root.touch(key, 0);
    }
}

/// The hashed mirror of a document: which chunk each key is in, and the digests that still
/// hold. The document itself stays the caller's.
#[derive(Clone, Debug)]
pub struct Tree {
    definitions: Trie,
    placements: Trie,
}

impl Tree {
    /// The tree of `doc` as it stands.
    pub fn of(doc: &Document) -> Tree {
        Tree {
            definitions: Trie::of(doc.definitions.keys().map(|k| k.0)),
            placements: Trie::of(doc.placements.keys().map(|k| k.0)),
        }
    }

    /// Follows an op that was applied to the document.
    pub fn note(&mut self, op: &DocOp) {
        match op {
            DocOp::Define { key, .. } => self.definitions.insert(key.0),
            DocOp::Undefine { key, .. } => self.definitions.remove(key.0),
            DocOp::Place { slot, .. } => self.placements.insert(slot.0),
            DocOp::Remove { slot, .. } => self.placements.remove(slot.0),
            DocOp::Move { slot, .. }
            | DocOp::Reparent { slot, .. }
            | DocOp::Override { slot, .. }
            | DocOp::Select { slot, .. }
            | DocOp::Hide { slot, .. }
            | DocOp::Declare { slot, .. }
            | DocOp::Relate { slot, .. }
            | DocOp::Wall { slot, .. }
            | DocOp::Support { slot, .. }
            | DocOp::Bind { slot, .. }
            | DocOp::Mount { slot, .. }
            | DocOp::Mate { slot, .. }
            | DocOp::Install { slot, .. }
            | DocOp::Harness { slot, .. }
            | DocOp::Service { slot, .. }
            | DocOp::Key { slot, .. }
            | DocOp::Shape { slot, .. } => self.placements.touch(slot.0),
            DocOp::Link { .. } | DocOp::Calibrate { .. } => {}
        }
    }

    /// The revision of `doc`, which this tree follows.
    pub fn revision(&mut self, doc: &Document) -> Revision {
        Revision(digest(&self.header(doc, None, &|_: &Hash| false)))
    }

    /// The revision of `doc` and the chunks of it not `known` yet, children before parents and
    /// the header last.
    pub fn chunks(
        &mut self,
        doc: &Document,
        known: &dyn Fn(&Hash) -> bool,
    ) -> (Revision, Vec<(Hash, Vec<u8>)>) {
        let mut out = Vec::new();
        let header = self.header(doc, Some(&mut out), known);
        let revision = digest(&header);
        if !known(&revision) {
            out.push((revision, header));
        }
        (Revision(revision), out)
    }

    fn header(
        &mut self,
        doc: &Document,
        mut out: Option<&mut Vec<(Hash, Vec<u8>)>>,
        known: &dyn Fn(&Hash) -> bool,
    ) -> Vec<u8> {
        if out.is_some() {
            self.definitions.root.clear_unknown(known);
            self.placements.root.clear_unknown(known);
        }
        let definitions = self
            .definitions
            .root
            .hash(&doc.definitions, out.as_deref_mut(), known);
        let placements = self.placements.root.hash(&doc.placements, out, known);
        let mut bytes = Vec::new();
        let mut w = Writer { buf: &mut bytes };
        let calibrated = doc.calibration != Calibration::DEFAULT;
        w.u8(HEADER);
        w.u8(if calibrated {
            HEADER_CALIBRATED
        } else {
            HEADER_VERSION
        });
        w.pid(doc.id.0);
        w.pid(doc.root.0);
        w.put(&doc.canvas);
        if calibrated {
            w.put(&doc.calibration);
        }
        w.var(doc.definitions.len() as u64);
        put_hash(&mut w, &definitions);
        w.var(doc.placements.len() as u64);
        put_hash(&mut w, &placements);
        bytes
    }
}

/// Why a snapshot's chunks could not be read back.
#[derive(Debug)]
pub enum LoadError {
    /// A chunk is not stored, or could not be read.
    Missing(Hash, std::io::Error),
    /// A chunk's bytes are not what its digest names.
    Damaged(Hash),
    /// A chunk could not be decoded.
    Decode(Hash, DecodeError),
    /// The chunks decode, but are not the canonical tree of what they hold.
    NotCanonical,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short = |h: &Hash| Revision(*h).short();
        match self {
            LoadError::Missing(h, e) => write!(f, "chunk {} could not be read: {e}", short(h)),
            LoadError::Damaged(h) => write!(f, "chunk {} is damaged", short(h)),
            LoadError::Decode(h, e) => write!(f, "chunk {} could not be decoded: {e}", short(h)),
            LoadError::NotCanonical => f.write_str("the chunks are not the document's tree"),
        }
    }
}

/// Reads a chunk and checks it against its digest.
pub fn read_chunk(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    hash: &Hash,
) -> Result<Vec<u8>, LoadError> {
    let bytes = get(hash).map_err(|e| LoadError::Missing(*hash, e))?;
    if digest(&bytes) != *hash {
        return Err(LoadError::Damaged(*hash));
    }
    Ok(bytes)
}

fn load_rows<R: Rows>(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    hash: &Hash,
    depth: usize,
    table: &mut BTreeMap<R::Key, R>,
) -> Result<usize, LoadError> {
    let bytes = read_chunk(get, hash)?;
    let decode = |e| LoadError::Decode(*hash, e);
    let mut r = Reader::new(&bytes);
    let kind = r.u8().map_err(decode)?;
    if kind == R::KIND {
        let rows = R::get_leaf(&mut r).map_err(decode)?;
        r.finish().map_err(decode)?;
        let n = rows.len();
        table.extend(rows);
        return Ok(n);
    }
    if kind != BRANCH || depth >= MAX_DEPTH {
        return Err(decode(DecodeError::Tag {
            what: "chunk kind",
            tag: kind,
        }));
    }
    let count = r.var().map_err(decode)? as usize;
    let mut children = Vec::with_capacity(FANOUT);
    for _ in 0..FANOUT {
        let len = r.var().map_err(decode)? as usize;
        let child = if len > 0 {
            Some(get_hash(&mut r).map_err(decode)?)
        } else {
            None
        };
        children.push((len, child));
    }
    r.finish().map_err(decode)?;
    let mut total = 0;
    for (len, child) in children {
        if let Some(child) = child {
            if load_rows(get, &child, depth + 1, table)? != len {
                return Err(LoadError::NotCanonical);
            }
            total += len;
        }
    }
    if total != count {
        return Err(LoadError::NotCanonical);
    }
    Ok(total)
}

/// Reads the document of `revision` from its chunks and rebuilds its tree; the tree's revision
/// is checked to be `revision`.
pub fn load(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    revision: &Revision,
) -> Result<(Document, Tree), LoadError> {
    let bytes = read_chunk(get, &revision.0)?;
    let decode = |e| LoadError::Decode(revision.0, e);
    let mut r = Reader::new(&bytes);
    let header = (|| -> Decoded<_> {
        let kind = r.u8()?;
        let version = r.u8()?;
        if kind != HEADER || (version != HEADER_VERSION && version != HEADER_CALIBRATED) {
            return Err(DecodeError::Tag {
                what: "header",
                tag: version,
            });
        }
        let id = r.pid()?;
        let root = r.pid()?;
        let canvas: Option<CanvasLink> = r.get()?;
        let calibration: Calibration = if version == HEADER_CALIBRATED {
            r.get()?
        } else {
            Calibration::DEFAULT
        };
        let definitions = (r.var()? as usize, get_hash(&mut r)?);
        let placements = (r.var()? as usize, get_hash(&mut r)?);
        r.finish()?;
        Ok((id, root, canvas, calibration, definitions, placements))
    })()
    .map_err(decode)?;
    let (id, root, canvas, calibration, definitions, placements) = header;
    let mut doc = Document {
        id: DocumentId(id),
        root: OccurrenceId(root),
        canvas,
        calibration,
        definitions: BTreeMap::new(),

        placements: BTreeMap::new(),
    };
    if load_rows(get, &definitions.1, 0, &mut doc.definitions)? != definitions.0
        || load_rows(get, &placements.1, 0, &mut doc.placements)? != placements.0
        || doc.definitions.len() != definitions.0
        || doc.placements.len() != placements.0
    {
        return Err(LoadError::NotCanonical);
    }
    let mut tree = Tree::of(&doc);
    if tree.revision(&doc) != *revision {
        return Err(LoadError::NotCanonical);
    }
    Ok((doc, tree))
}

/// What a chunk refers to: the two table roots of a header, the children of a branch, nothing
/// for a leaf.
enum Links {
    Header([Hash; 2]),
    Branch(Vec<Option<Hash>>),
    Leaf,
}

fn links(bytes: &[u8]) -> Decoded<Links> {
    let mut r = Reader::new(bytes);
    match r.u8()? {
        HEADER => {
            let version = r.u8()?;
            if version != HEADER_VERSION && version != HEADER_CALIBRATED {
                return Err(DecodeError::Tag {
                    what: "header",
                    tag: version,
                });
            }
            r.pid()?;
            r.pid()?;
            let _canvas: Option<CanvasLink> = r.get()?;
            if version == HEADER_CALIBRATED {
                let _calibration: Calibration = r.get()?;
            }
            r.var()?;
            let definitions = get_hash(&mut r)?;
            r.var()?;
            let placements = get_hash(&mut r)?;
            r.finish()?;
            Ok(Links::Header([definitions, placements]))
        }
        BRANCH => {
            r.var()?;
            let mut children = Vec::with_capacity(FANOUT);
            for _ in 0..FANOUT {
                let len = r.var()?;
                children.push(if len > 0 {
                    Some(get_hash(&mut r)?)
                } else {
                    None
                });
            }
            r.finish()?;
            Ok(Links::Branch(children))
        }
        PLACEMENTS | DEFINITIONS => Ok(Links::Leaf),
        tag => Err(DecodeError::Tag {
            what: "chunk kind",
            tag,
        }),
    }
}

/// The chunks of revision `to` that a holder of revision `from` lacks (every chunk of `to`
/// when `from` is `None`), each parent before its children (M1.R5, SH.R1, stage 010).
///
/// The walk descends both trees together and only where their digests differ: a subtree whose
/// digest `from` has at the same place is shared whole and never read. Its cost follows the
/// difference between the two revisions, not the size of the document. Every chunk read is
/// checked against its digest.
pub fn missing(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    from: Option<&Revision>,
    to: &Revision,
) -> Result<Vec<Hash>, LoadError> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk(get, from.map(|r| r.0), to.0, 0, &mut out, &mut seen)?;
    Ok(out)
}

fn walk(
    get: &dyn Fn(&Hash) -> std::io::Result<Vec<u8>>,
    from: Option<Hash>,
    to: Hash,
    depth: usize,
    out: &mut Vec<Hash>,
    seen: &mut HashSet<Hash>,
) -> Result<(), LoadError> {
    if from == Some(to) || !seen.insert(to) {
        return Ok(());
    }
    if depth > MAX_DEPTH + 1 {
        return Err(LoadError::NotCanonical);
    }
    out.push(to);
    let new = links(&read_chunk(get, &to)?).map_err(|e| LoadError::Decode(to, e))?;
    let old = match from {
        Some(h) => Some(links(&read_chunk(get, &h)?).map_err(|e| LoadError::Decode(h, e))?),
        None => None,
    };
    match new {
        Links::Leaf => {}
        Links::Header(roots) => {
            let old = match old {
                Some(Links::Header(o)) => [Some(o[0]), Some(o[1])],
                _ => [None, None],
            };
            for (child, was) in roots.into_iter().zip(old) {
                walk(get, was, child, depth + 1, out, seen)?;
            }
        }
        Links::Branch(children) => {
            let old = match old {
                Some(Links::Branch(o)) => o,
                _ => vec![None; FANOUT],
            };
            for (child, was) in children.into_iter().zip(old) {
                if let Some(child) = child {
                    walk(get, was, child, depth + 1, out, seen)?;
                }
            }
        }
    }
    Ok(())
}
