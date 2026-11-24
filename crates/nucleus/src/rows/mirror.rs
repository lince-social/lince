//! The consumer's replica of one subscription.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde_json::Value;

use super::{
    Axes, Delta, GroupCell, Row, RowKey, Snapshot, arrange::GroupState, diff::apply_list,
};

/// A delta did not apply to the revision held. Apply nothing more until a
/// fresh snapshot arrives: ask the Cell to resynchronise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The revision the mirror holds, if any.
    pub held: Option<u64>,
    /// The revision the delta applies to.
    pub base: u64,
}

/// What a consumer keeps of one subscription: the revision, every key in
/// order, the rows of its window in full, and each row's groups.
///
/// It is also the reference for how snapshots and deltas are applied: a delta
/// applies only to the revision it names, and leaves the mirror holding exactly
/// the rows of the delta's window.
#[derive(Clone, Debug, Default)]
pub struct Mirror {
    revision: Option<u64>,
    keys: Vec<RowKey>,
    window: Range<u32>,
    rows: HashMap<RowKey, Row>,
    groups: Option<GroupState>,
}

impl Mirror {
    pub fn new() -> Self {
        Self::default()
    }

    /// The revision held; `None` before the first snapshot and after a gap.
    pub fn revision(&self) -> Option<u64> {
        self.revision
    }

    /// Every key of the result, in order.
    pub fn keys(&self) -> &[RowKey] {
        &self.keys
    }

    pub fn total(&self) -> usize {
        self.keys.len()
    }

    /// The positions held in full.
    pub fn window(&self) -> Range<u32> {
        self.window.clone()
    }

    pub fn row(&self, key: RowKey) -> Option<&Row> {
        self.rows.get(&key)
    }

    /// The rows of the window, in order.
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.keys[self.window.start as usize..self.window.end as usize]
            .iter()
            .filter_map(|key| self.rows.get(key))
    }

    /// Every row in order, as whole-row consumers expect them, when the
    /// window covers the whole result.
    pub fn values(&self) -> Option<Vec<Value>> {
        (self.window.start == 0 && self.window.end as usize == self.keys.len()).then(|| {
            self.keys
                .iter()
                .filter_map(|key| self.rows.get(key))
                .map(Row::to_value)
                .collect()
        })
    }

    /// The groups of the row with this key, when the result is grouped.
    pub fn group(&self, key: RowKey) -> Option<GroupCell> {
        self.groups.as_ref()?.cells.get(&key).copied()
    }

    /// The group axes, in order, when the result is grouped.
    pub fn axes(&self) -> Option<&Axes> {
        self.groups.as_ref().map(|groups| &groups.axes)
    }

    /// Replaces everything with the snapshot.
    pub fn apply_snapshot(&mut self, snapshot: &Snapshot) {
        self.revision = Some(snapshot.revision);
        self.keys = snapshot.keys.to_vec();
        self.window = snapshot.window.clone();
        self.rows = snapshot
            .rows
            .iter()
            .map(|row| (row.key, row.clone()))
            .collect();
        self.groups = snapshot
            .groups
            .as_ref()
            .map(|groups| GroupState::from_groups(groups, &self.keys));
    }

    /// Applies a delta, or reports a gap and applies nothing when it does not
    /// follow the revision held. A delta that does not fit what is held is a
    /// gap as well; the mirror then holds no revision until a snapshot.
    pub fn apply_delta(&mut self, delta: &Delta) -> Result<(), Gap> {
        let gap = Gap {
            held: self.revision,
            base: delta.base,
        };
        if self.revision != Some(delta.base) {
            return Err(gap);
        }
        let mut keys = self.keys.clone();
        if apply_list(&mut keys, &delta.list).is_none()
            || keys.len() != delta.total as usize
            || delta.window.end as usize > keys.len()
            || delta.window.start > delta.window.end
        {
            self.revision = None;
            return Err(gap);
        }
        let window: HashSet<RowKey> = keys[delta.window.start as usize..delta.window.end as usize]
            .iter()
            .copied()
            .collect();
        let mut rows = std::mem::take(&mut self.rows);
        rows.retain(|key, _| window.contains(key));
        for row in &delta.rows {
            rows.insert(row.key, row.clone());
        }
        for patch in &delta.patches {
            let Some(row) = rows.get_mut(&patch.key) else {
                self.revision = None;
                return Err(gap);
            };
            match &patch.value {
                Some(value) => {
                    row.values.insert(patch.field.to_string(), value.clone());
                }
                None => {
                    row.values.remove(patch.field.as_ref());
                }
            }
            row.rev = row.rev.max(patch.rev);
        }
        if window.iter().any(|key| !rows.contains_key(key)) {
            self.revision = None;
            return Err(gap);
        }
        if let Some(changes) = &delta.groups {
            let groups = self.groups.get_or_insert_with(GroupState::default);
            if !groups.apply(changes) {
                self.groups = None;
            }
        }
        if let Some(groups) = &mut self.groups {
            let present: HashSet<&RowKey> = keys.iter().collect();
            groups.cells.retain(|key, _| present.contains(key));
        }
        self.keys = keys;
        self.window = delta.window.clone();
        self.rows = rows;
        self.revision = Some(delta.revision);
        Ok(())
    }
}
