//! The backend's revisioned messages as Content's bus messages, and Content's demand as the
//! backend's. A translation only: the Cell diffs, chains revisions and bounds what is in flight
//! (transport DECISIONS-BUS D3, D5, D7).

use std::collections::HashMap;
use std::sync::Arc;

use nucleus::rows as b;
use smallvec::SmallVec;

use super::rows::{self, Interner};
use crate::bus::{Delta, Groups, ListOp, Patch, Row, Snapshot, SubDemand, SubId, Value};
use crate::fields;

/// A row in no group of an axis (Content's `NO_GROUP`).
const NO_GROUP: u32 = u32::MAX;

/// A saved Area's query with its arrangement (`"arrange"`: groups on two axes, nearest date):
/// the arrangement is the backend's `watch` argument, the rest is the Protein (P-18).
pub fn split_arrange(query: &str) -> Result<(protein::Protein, Option<b::Arrange>), String> {
    let mut value: serde_json::Value = serde_json::from_str(query).map_err(|e| e.to_string())?;
    let arrange = match value.as_object_mut().and_then(|o| o.remove("arrange")) {
        Some(a) => Some(
            serde_json::from_value::<b::Arrange>(a)
                .map_err(|e| format!("the arrangement could not be read: {e}"))?,
        ),
        None => None,
    };
    let protein = serde_json::from_value(value).map_err(|e| e.to_string())?;
    Ok((protein, arrange))
}

/// The groups the mirror holds, as Content's (replaced whole): each axis's titles in order and
/// every key's group index per axis. Empty when the result is no longer grouped.
pub fn groups(m: &b::Mirror) -> Groups {
    let Some(axes) = m.axes() else {
        return Groups::default();
    };
    let titles = |a: &Option<b::Axis>| {
        a.as_ref()
            .map(|a| {
                a.groups
                    .iter()
                    .map(|g| Arc::<str>::from(g.title.as_str()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let index = |a: &Option<b::Axis>| -> HashMap<b::GroupId, u32> {
        a.as_ref()
            .map(|a| {
                a.groups
                    .iter()
                    .enumerate()
                    .map(|(i, g)| (g.id, i as u32))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (h, v) = (index(&axes.horizontal), index(&axes.vertical));
    let at = |map: &HashMap<b::GroupId, u32>, id: Option<b::GroupId>| {
        id.and_then(|id| map.get(&id).copied()).unwrap_or(NO_GROUP)
    };
    let cells: Vec<(u64, [u32; 2])> = m
        .keys()
        .iter()
        .map(|k| {
            let cell = m.group(*k).unwrap_or_default();
            (k.0, [at(&h, cell.horizontal), at(&v, cell.vertical)])
        })
        .collect();
    Groups {
        x: titles(&axes.horizontal),
        y: titles(&axes.vertical),
        cells: Arc::from(cells),
    }
}

/// Content's demand as the backend's: the whole result is no window; no fields is every field.
pub fn demand(d: &SubDemand) -> b::Demand {
    b::Demand {
        live: d.live,
        window: (d.window != (0..u32::MAX)).then(|| d.window.clone()),
        fields: (!d.fields.is_empty()).then(|| {
            d.fields
                .iter()
                .filter_map(|f| fields::name(*f))
                .map(String::from)
                .collect::<Vec<_>>()
                .into()
        }),
        keys_only: d.keys_only,
    }
}

/// What a translation left out: fields the catalogue does not know, rows without a Record id.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    pub unknown_fields: u64,
    pub anonymous_rows: u64,
}

fn rows_of<'a>(
    it: impl Iterator<Item = &'a b::Row>,
    interner: &mut Interner,
    dropped: &mut Dropped,
) -> Vec<Row> {
    let mut out = Vec::new();
    for r in it {
        match rows::row(r, interner, &mut dropped.unknown_fields) {
            Some(row) => out.push(row),
            None => dropped.anonymous_rows += 1,
        }
    }
    out
}

/// A backend snapshot as Content's.
pub fn snapshot(
    sub: SubId,
    s: &b::Snapshot,
    interner: &mut Interner,
    dropped: &mut Dropped,
) -> Snapshot {
    Snapshot {
        sub,
        rev: s.revision,
        total: s.total,
        keys: s.keys.iter().map(|k| k.0).collect(),
        window: s.window.clone(),
        rows: Arc::from(rows_of(s.rows.iter(), interner, dropped)),
    }
}

/// What a consumer that applied everything up to the mirror's revision holds, as a snapshot.
pub fn from_mirror(
    sub: SubId,
    m: &b::Mirror,
    interner: &mut Interner,
    dropped: &mut Dropped,
) -> Snapshot {
    Snapshot {
        sub,
        rev: m.revision().unwrap_or(0),
        total: m.total() as u32,
        keys: m.keys().iter().map(|k| k.0).collect(),
        window: m.window(),
        rows: Arc::from(rows_of(m.rows(), interner, dropped)),
    }
}

/// A backend delta as Content's, given the mirror after the delta (it names the Record of each
/// patched row). `None` when Content's delta cannot carry it: Content takes full rows only with
/// an insertion, so rows that enter the window otherwise (a demand change, a splice that brings
/// new keys) go as a snapshot of the mirror instead.
pub fn delta(
    sub: SubId,
    d: &b::Delta,
    after: &b::Mirror,
    interner: &mut Interner,
    dropped: &mut Dropped,
) -> Option<Delta> {
    let mut entering: HashMap<b::RowKey, &b::Row> = d.rows.iter().map(|r| (r.key, r)).collect();
    let mut list: SmallVec<[ListOp; 4]> = SmallVec::with_capacity(d.list.len());
    for op in &d.list {
        list.push(match op {
            b::ListOp::Insert { at, key } => {
                let row = entering.remove(key).and_then(|r| {
                    let row = rows::row(r, interner, &mut dropped.unknown_fields);
                    if row.is_none() {
                        dropped.anonymous_rows += 1;
                    }
                    row
                });
                ListOp::Insert {
                    at: *at,
                    key: key.0,
                    row: row.map(Box::new),
                }
            }
            b::ListOp::Remove { at } => ListOp::Remove { at: *at },
            b::ListOp::Move { from, to } => ListOp::Move {
                from: *from,
                to: *to,
            },
            b::ListOp::Splice { at, remove, insert } => ListOp::Splice {
                at: *at,
                remove: *remove,
                insert: insert.iter().map(|k| k.0).collect(),
            },
        });
    }
    if !entering.is_empty() {
        return None;
    }
    let mut patches: SmallVec<[Patch; 8]> = SmallVec::with_capacity(d.patches.len());
    for p in &d.patches {
        let Some(field) = fields::id(&p.field) else {
            dropped.unknown_fields += 1;
            continue;
        };
        let Some(uid) = after.row(p.key).and_then(|r| r.id.as_deref()) else {
            dropped.anonymous_rows += 1;
            continue;
        };
        let record = interner.id(uid);
        let value = p
            .value
            .as_ref()
            .map_or(Value::None, |v| rows::value(field, v, interner));
        patches.push(Patch {
            record,
            rev: p.rev,
            field,
            value,
        });
    }
    Some(Delta {
        sub,
        base: d.base,
        rev: d.revision,
        total: d.total,
        list,
        patches,
    })
}
