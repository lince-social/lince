//! The encoding of model documents, their edits and the store's records, in the journal's
//! explicit format ([`crate::codec`]): tags are never reused or renumbered, and a change of
//! layout takes a new tag.

use lince_scene::doc::{
    CanvasLink, Coordinate, Decimal, Definition, DefinitionKind, DocOp, MAX_SCALE, Placement,
};
use lince_scene::model::Text;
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

fn put_metres(w: &mut Writer<'_>, metres: &[Coordinate; 3]) {
    for c in metres {
        c.put(w);
    }
}

fn get_metres(r: &mut Reader<'_>) -> Decoded<[Coordinate; 3]> {
    Ok([r.get()?, r.get()?, r.get()?])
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

impl Codec for Definition {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.part);
        w.text(&self.name);
        w.put(&self.kind);
        w.put(&self.source);
        w.put(&self.requires);
        w.bool(self.local_only);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Definition {
            part: r.pid()?,
            name: r.text()?,
            kind: r.get()?,
            source: r.get()?,
            requires: r.get()?,
            local_only: r.bool()?,
        })
    }
}

impl Codec for Placement {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.definition);
        put_metres(w, &self.metres);
        w.put(&self.record);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Placement {
            definition: r.pid()?,
            metres: get_metres(r)?,
            record: r.get()?,
        })
    }
}

impl Codec for CanvasLink {
    fn put(&self, w: &mut Writer<'_>) {
        w.pid(self.slot);
        w.pid(self.room);
        w.pid(self.placement);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(CanvasLink {
            slot: r.pid()?,
            room: r.pid()?,
            placement: r.pid()?,
        })
    }
}

impl Codec for DocOp {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            DocOp::Define { key, definition } => {
                w.u8(1);
                w.pid(*key);
                definition.put(w);
            }
            DocOp::Undefine { key, was } => {
                w.u8(2);
                w.pid(*key);
                was.put(w);
            }
            DocOp::Place { slot, placement } => {
                w.u8(3);
                w.pid(*slot);
                placement.put(w);
            }
            DocOp::Remove { slot, was } => {
                w.u8(4);
                w.pid(*slot);
                was.put(w);
            }
            DocOp::Move { slot, from, to } => {
                w.u8(5);
                w.pid(*slot);
                put_metres(w, from);
                put_metres(w, to);
            }
            DocOp::Bind { slot, from, to } => {
                w.u8(6);
                w.pid(*slot);
                w.put(from);
                w.put(to);
            }
            DocOp::Link { from, to } => {
                w.u8(7);
                w.put(from);
                w.put(to);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => DocOp::Define {
                key: r.pid()?,
                definition: r.get()?,
            },
            2 => DocOp::Undefine {
                key: r.pid()?,
                was: r.get()?,
            },
            3 => DocOp::Place {
                slot: r.pid()?,
                placement: r.get()?,
            },
            4 => DocOp::Remove {
                slot: r.pid()?,
                was: r.get()?,
            },
            5 => DocOp::Move {
                slot: r.pid()?,
                from: get_metres(r)?,
                to: get_metres(r)?,
            },
            6 => DocOp::Bind {
                slot: r.pid()?,
                from: r.get()?,
                to: r.get()?,
            },
            7 => DocOp::Link {
                from: r.get()?,
                to: r.get()?,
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
        let op = DocOp::Move {
            slot: Pid::generate(),
            from: at(125),
            to: at(-2),
        };
        assert_eq!(decode::<DocOp>(&encode(&op)), Ok(op));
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
