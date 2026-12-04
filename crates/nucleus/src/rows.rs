//! Revisioned results of live queries.
//!
//! A live query's result is an ordered list of rows, each with a [`RowKey`]. The
//! Cell keeps the result it last computed as a [`ResultSet`]. A consumer receives
//! a [`Snapshot`] first and then [`Delta`]s: list operations (insert, remove, move,
//! splice) over the keys, full rows for keys that enter the consumer's window, and
//! field patches for rows it already holds. Every message names the revision it
//! produces, and every delta also the revision it applies to; a consumer holding a
//! different revision applies nothing and asks for a fresh snapshot ([`Mirror`]
//! reports the gap). A [`Feed`] is the Cell's side of one consumer: it honours the
//! consumer's [`Demand`] (paused or live, a window of rows, a field mask, keys only)
//! and bounds how many changes may be outstanding before it sends one catch-up.
//!
//! [`Arrange`] orders a result by group on two axes and by distance from a date,
//! and supplies each row's groups, so a consumer holding only a window of rows can
//! still group and page.

mod arrange;
mod diff;
mod feed;
mod fingerprint;
mod key;
mod mirror;
mod set;

use std::{ops::Range, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use arrange::{
    Arrange, Axes, Axis, Group, GroupAxis, GroupCell, GroupChanges, GroupId, Groups, Nearest,
};
pub use feed::{BACKLOG_BYTES, BACKLOG_CHANGES, Feed, Output};
pub use key::{RowKey, identity, key_of};
pub use mirror::{Gap, Mirror};
pub use set::ResultSet;

/// One row as a consumer receives it: its key, its identity, the revision of the
/// data it shows, and the demanded fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub key: RowKey,
    /// The row's identity (a Record id for Record queries), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Arc<str>>,
    /// The Cell's data revision the values reflect. A store shared by several
    /// subscriptions keeps the newest value of a field and drops older ones.
    pub rev: u64,
    pub values: Map<String, Value>,
}

impl Row {
    /// The row as the query returned it, the shape whole-row consumers expect.
    /// A row that is not a JSON object travels as its single field `""`.
    pub fn to_value(&self) -> Value {
        match self.values.get(set::WHOLE_ROW) {
            Some(whole) if self.values.len() == 1 => whole.clone(),
            _ => Value::Object(self.values.clone()),
        }
    }
}

/// One edit of the ordered key list. Operations apply in sequence: each index
/// refers to the list as the previous operation left it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ListOp {
    Insert {
        at: u32,
        key: RowKey,
    },
    Remove {
        at: u32,
    },
    /// Remove the key at `from`, then insert it at `to`.
    Move {
        from: u32,
        to: u32,
    },
    /// Remove `remove` keys at `at`, then insert `insert` there. A whole reorder
    /// is sent as one splice of the entire list.
    Splice {
        at: u32,
        remove: u32,
        insert: Arc<[RowKey]>,
    },
}

/// A new value of one field of a row the consumer holds. `None` means the field
/// is no longer present.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    pub key: RowKey,
    pub rev: u64,
    pub field: Arc<str>,
    pub value: Option<Value>,
}

/// The whole state of a subscription at one revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: u64,
    pub total: u32,
    /// Every key of the result, in order.
    pub keys: Arc<[RowKey]>,
    /// The positions whose rows are included in full.
    pub window: Range<u32>,
    /// The rows of `window`, in order.
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Arc<Groups>>,
}

/// The change from revision `base` to revision `revision`.
///
/// After applying it the consumer holds, in full, exactly the rows at the
/// positions of `window`: rows it held and that remain there are patched, rows
/// that entered are in `rows`, rows that left may be dropped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Delta {
    pub base: u64,
    pub revision: u64,
    pub total: u32,
    pub window: Range<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list: Vec<ListOp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<Patch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<GroupChanges>,
}

impl Delta {
    /// Reports whether the delta changes nothing the consumer holds.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
            && self.rows.is_empty()
            && self.patches.is_empty()
            && self.groups.is_none()
    }
}

/// What one consumer wants of a live query. It can change at any time without
/// re-subscribing; the next message covers the difference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Demand {
    /// `false` pauses the subscription: nothing is evaluated or sent for it
    /// until it is live again, and then one catch-up change.
    #[serde(default = "live")]
    pub live: bool,
    /// The positions whose rows are wanted in full; `None` means all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Range<u32>>,
    /// The fields wanted of each row; `None` means all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Arc<[String]>>,
    /// Keys and the total only: no row data at all.
    #[serde(default)]
    pub keys_only: bool,
}

fn live() -> bool {
    true
}

impl Default for Demand {
    fn default() -> Self {
        Self {
            live: true,
            window: None,
            fields: None,
            keys_only: false,
        }
    }
}

impl Demand {
    /// A live demand for every row and every field.
    pub fn everything() -> Self {
        Self::default()
    }

    /// The positions of a result of `total` rows whose rows are sent in full.
    pub fn window_of(&self, total: u32) -> Range<u32> {
        if self.keys_only {
            return 0..0;
        }
        match &self.window {
            None => 0..total,
            Some(window) => {
                let start = window.start.min(total);
                start..window.end.clamp(start, total)
            }
        }
    }

    /// Reports whether the demand sends the field.
    pub fn wants(&self, field: &str) -> bool {
        self.fields
            .as_ref()
            .is_none_or(|fields| fields.iter().any(|wanted| wanted == field))
    }
}

/// Approximates the bytes a message occupies, for the backlog bound.
pub(crate) fn approximate_size(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) => 4,
        Value::Number(_) => 8,
        Value::String(text) => text.len() + 2,
        Value::Array(values) => 2 + values.iter().map(approximate_size).sum::<usize>(),
        Value::Object(members) => {
            2 + members
                .iter()
                .map(|(name, value)| name.len() + 3 + approximate_size(value))
                .sum::<usize>()
        }
    }
}

#[cfg(test)]
mod tests;
