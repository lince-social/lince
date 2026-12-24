use std::sync::Arc;

use lince_scene::doc::{DocOp, Field, field};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::codec::Edit;
use super::tree::Revision;
use crate::codec::{Codec, Decoded, Reader, Writer};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Guard {
    pub reads: Vec<Read>,
    pub revision: Option<Revision>,
}

impl Guard {
    pub fn of(edit: &Edit, seen: u64) -> Guard {
        Guard {
            reads: reads_of(&edit.ops, seen),
            revision: None,
        }
    }

    pub fn whole(revision: Revision) -> Guard {
        Guard {
            reads: Vec::new(),
            revision: Some(revision),
        }
    }
}

pub fn reads_of(ops: &[DocOp], seen: u64) -> Vec<Read> {
    field::reads(ops)
        .into_iter()
        .map(|field| Read { field, seen })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub field: Field,
    pub seen: u64,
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

#[derive(Clone, Debug, PartialEq)]
pub struct ChangeSet {
    pub seq: u64,
    pub request: Text,
    pub actor: Option<Pid>,
    pub revision: Revision,
    pub ops: Vec<DocOp>,
    pub writes: Vec<Field>,
}

impl ChangeSet {
    pub fn slots(&self) -> Vec<lince_scene::ids::SlotId> {
        let mut out: Vec<_> = self.writes.iter().filter_map(Field::slot).collect();
        out.sort();
        out.dedup();
        out
    }
}

pub type Shared = Arc<ChangeSet>;
