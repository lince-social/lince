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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub key: RowKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Arc<str>>,
    pub rev: u64,
    pub values: Map<String, Value>,
}

impl Row {
    pub fn to_value(&self) -> Value {
        match self.values.get(set::WHOLE_ROW) {
            Some(whole) if self.values.len() == 1 => whole.clone(),
            _ => Value::Object(self.values.clone()),
        }
    }
}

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
    Move {
        from: u32,
        to: u32,
    },
    Splice {
        at: u32,
        remove: u32,
        insert: Arc<[RowKey]>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    pub key: RowKey,
    pub rev: u64,
    pub field: Arc<str>,
    pub value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: u64,
    pub total: u32,
    pub keys: Arc<[RowKey]>,
    pub window: Range<u32>,
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Arc<Groups>>,
}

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
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
            && self.rows.is_empty()
            && self.patches.is_empty()
            && self.groups.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Demand {
    #[serde(default = "live")]
    pub live: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Range<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Arc<[String]>>,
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
    pub fn everything() -> Self {
        Self::default()
    }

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

    pub fn wants(&self, field: &str) -> bool {
        self.fields
            .as_ref()
            .is_none_or(|fields| fields.iter().any(|wanted| wanted == field))
    }
}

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
