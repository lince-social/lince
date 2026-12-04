//! A result as the Cell computed it.

use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value};

use super::{
    Demand, Groups, Row,
    fingerprint::fingerprint,
    key::{RowKey, identity, key_of, keys_of},
};

/// The name under which a row that is not a JSON object carries its value.
pub(crate) const WHOLE_ROW: &str = "";

/// One computed result: the rows as the query returned them, a key and a content
/// fingerprint per row, and the groups when the result is arranged.
///
/// It is immutable and cheap to clone: every part is shared. Whole-row consumers
/// share [`ResultSet::rows`] directly; revisioned consumers receive what changed
/// between two sets.
#[derive(Clone, Debug)]
pub struct ResultSet {
    rows: Arc<Vec<Value>>,
    keys: Arc<[RowKey]>,
    prints: Arc<[u128]>,
    positions: Arc<HashMap<RowKey, u32>>,
    displaced: bool,
    epoch: u64,
    groups: Option<Arc<Groups>>,
}

impl ResultSet {
    /// Keys and fingerprints the rows. `epoch` is the Cell's data revision the
    /// rows reflect; it becomes the revision of every row sent from this set.
    pub fn new(rows: Arc<Vec<Value>>, epoch: u64) -> Self {
        let keyed = keys_of(&rows);
        let prints: Arc<[u128]> = rows.iter().map(fingerprint).collect();
        let positions = keyed
            .keys
            .iter()
            .enumerate()
            .map(|(index, key)| (*key, index as u32))
            .collect();
        Self {
            rows,
            keys: keyed.keys.into(),
            prints,
            positions: Arc::new(positions),
            displaced: keyed.displaced,
            epoch,
            groups: None,
        }
    }

    /// Attaches the groups of an arranged result.
    pub fn with_groups(mut self, groups: Option<Arc<Groups>>) -> Self {
        self.groups = groups;
        self
    }

    /// The rows as the query returned them.
    pub fn rows(&self) -> &Arc<Vec<Value>> {
        &self.rows
    }

    /// The key of every row, in order.
    pub fn keys(&self) -> &Arc<[RowKey]> {
        &self.keys
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The Cell's data revision the rows reflect.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn groups(&self) -> Option<&Arc<Groups>> {
        self.groups.as_ref()
    }

    /// The position of the row with this key.
    pub fn position(&self, key: RowKey) -> Option<usize> {
        self.positions.get(&key).map(|index| *index as usize)
    }

    pub(crate) fn print(&self, index: usize) -> u128 {
        self.prints[index]
    }

    /// The position of the first row carrying the identity.
    pub fn position_of(&self, id: &str) -> Option<usize> {
        if !self.displaced {
            return self
                .position(key_of(id))
                .filter(|index| identity(&self.rows[*index]) == Some(id));
        }
        self.rows.iter().position(|row| identity(row) == Some(id))
    }

    /// Reports whether a row carries the identity.
    pub fn contains(&self, id: &str) -> bool {
        self.position_of(id).is_some()
    }

    /// Reports whether two sets hold the same rows in the same order and the
    /// same groups, so that no consumer needs to hear of the newer one.
    pub fn same(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.rows, &other.rows)
            || (self.keys == other.keys && self.prints == other.prints))
            && self.groups == other.groups
    }

    /// A set with the rows at the given positions replaced by new values for
    /// the same identities. Returns `None` when a replacement does not carry the
    /// identity of the row it replaces; the caller then computes the whole set.
    pub fn replaced(&self, replacements: Vec<(usize, Value)>, epoch: u64) -> Option<Self> {
        let mut rows = Vec::clone(&self.rows);
        let mut prints = self.prints.to_vec();
        for (index, value) in replacements {
            let current = rows.get(index)?;
            if identity(current).is_none() || identity(current) != identity(&value) {
                return None;
            }
            prints[index] = fingerprint(&value);
            rows[index] = value;
        }
        Some(Self {
            rows: Arc::new(rows),
            keys: Arc::clone(&self.keys),
            prints: prints.into(),
            positions: Arc::clone(&self.positions),
            displaced: self.displaced,
            epoch,
            groups: self.groups.clone(),
        })
    }

    /// The row at `index` as a consumer with this demand receives it.
    pub(crate) fn row(&self, index: usize, demand: &Demand) -> Row {
        let value = &self.rows[index];
        let values = match value {
            Value::Object(members) => match &demand.fields {
                None => members.clone(),
                Some(_) => members
                    .iter()
                    .filter(|(name, _)| demand.wants(name))
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect(),
            },
            other => {
                let mut members = Map::new();
                members.insert(WHOLE_ROW.into(), other.clone());
                members
            }
        };
        Row {
            key: self.keys[index],
            id: identity(value).map(Arc::from),
            rev: self.epoch,
            values,
        }
    }

    /// Approximates the bytes of the row at `index` under this demand.
    pub(crate) fn row_size(&self, index: usize, demand: &Demand) -> usize {
        match &self.rows[index] {
            Value::Object(members) if demand.fields.is_some() => {
                members
                    .iter()
                    .filter(|(name, _)| demand.wants(name))
                    .map(|(name, value)| name.len() + 3 + super::approximate_size(value))
                    .sum::<usize>()
                    + 24
            }
            value => super::approximate_size(value) + 24,
        }
    }
}
