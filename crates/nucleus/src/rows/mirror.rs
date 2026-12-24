use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde_json::Value;

use super::{Axes, Delta, GroupCell, Row, RowKey, Snapshot, arrange::GroupState, diff::apply_list};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub held: Option<u64>,
    pub base: u64,
}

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

    pub fn revision(&self) -> Option<u64> {
        self.revision
    }

    pub fn keys(&self) -> &[RowKey] {
        &self.keys
    }

    pub fn total(&self) -> usize {
        self.keys.len()
    }

    pub fn window(&self) -> Range<u32> {
        self.window.clone()
    }

    pub fn row(&self, key: RowKey) -> Option<&Row> {
        self.rows.get(&key)
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.keys[self.window.start as usize..self.window.end as usize]
            .iter()
            .filter_map(|key| self.rows.get(key))
    }

    pub fn values(&self) -> Option<Vec<Value>> {
        (self.window.start == 0 && self.window.end as usize == self.keys.len()).then(|| {
            self.keys
                .iter()
                .filter_map(|key| self.rows.get(key))
                .map(Row::to_value)
                .collect()
        })
    }

    pub fn group(&self, key: RowKey) -> Option<GroupCell> {
        self.groups.as_ref()?.cells.get(&key).copied()
    }

    pub fn axes(&self) -> Option<&Axes> {
        self.groups.as_ref().map(|groups| &groups.axes)
    }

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
