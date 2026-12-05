//! Field-level acceptance and change sets (D02.6, D02.7, M1.R2, M1.R3, stage 005d).
//!
//! An edit may carry a [`Guard`]: the fields it read, each with the log position it read it at,
//! and optionally the whole-document revision it expects (the coarse form, for an edit that
//! declares it). The store keeps, for every field, the log position of the edit that last wrote
//! it, and accepts the edit when no field it read was written after it read it; otherwise the
//! edit is a conflict and nothing is applied. Two edits that touch different fields both apply.
//!
//! Every accepted edit publishes one [`ChangeSet`] to the store's subscribers once it is durable:
//! its log position, its actor and request, the ops it applied and the fields they wrote, so a
//! drawing, physics or sharing subscriber updates the rows it names and no others.

use std::sync::Arc;

use lince_scene::doc::{DocOp, Field, field};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::codec::Edit;
use super::tree::Revision;
use crate::codec::{Codec, Decoded, Reader, Writer};

/// One field an edit read, and the log position it read it at: the edit stands while no edit
/// after `seen` wrote the field.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Read {
    pub field: Field,
    pub seen: u64,
}

impl Codec for Read {
    fn put(&self, w: &mut Writer<'_>) {
        self.field.put(w);
        w.var(self.seen);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Read {
            field: r.get()?,
            seen: r.var()?,
        })
    }
}

/// What an edit expects of the document it is applied to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guard {
    /// The fields it read with the log position each was read at.
    pub reads: Vec<Read>,
    /// The coarse form: the revision of the whole document it expects, if it declares one.
    pub revision: Option<Revision>,
}

impl Guard {
    /// The guard of `edit` read at log position `seen`: every field its ops read.
    pub fn of(edit: &Edit, seen: u64) -> Guard {
        Guard {
            reads: reads_of(&edit.ops, seen),
            revision: None,
        }
    }

    /// The coarse form: the edit stands only on the whole-document revision `revision`.
    pub fn whole(revision: Revision) -> Guard {
        Guard {
            reads: Vec::new(),
            revision: Some(revision),
        }
    }
}

/// Every field `ops` read, each read at `seen`.
pub fn reads_of(ops: &[DocOp], seen: u64) -> Vec<Read> {
    field::reads(ops)
        .into_iter()
        .map(|field| Read { field, seen })
        .collect()
}

/// A field an edit read that changed after it read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub field: Field,
    /// Where the edit read it.
    pub seen: u64,
    /// The log position of the edit that wrote it since.
    pub by: u64,
}

impl Codec for Changed {
    fn put(&self, w: &mut Writer<'_>) {
        self.field.put(w);
        w.var(self.seen);
        w.var(self.by);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(Changed {
            field: r.get()?,
            seen: r.var()?,
            by: r.var()?,
        })
    }
}

/// What one accepted edit changed, published to the store's subscribers once it is durable.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeSet {
    /// The edit's log position.
    pub seq: u64,
    pub request: Text,
    pub actor: Option<Pid>,
    /// The revision it produced.
    pub revision: Revision,
    /// The ops it applied, in order.
    pub ops: Vec<DocOp>,
    /// The fields they wrote, ascending.
    pub writes: Vec<Field>,
}

impl ChangeSet {
    /// The placements whose rows it changes, ascending.
    pub fn slots(&self) -> Vec<lince_scene::ids::SlotId> {
        let mut out: Vec<_> = self.writes.iter().filter_map(Field::slot).collect();
        out.sort();
        out.dedup();
        out
    }
}

/// A change set shared by every subscriber.
pub type Shared = Arc<ChangeSet>;
