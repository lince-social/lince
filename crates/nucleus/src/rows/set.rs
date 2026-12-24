use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value};

use super::{
    Demand, Groups, Row,
    fingerprint::fingerprint,
    key::{RowKey, identity, key_of, keys_of},
};

pub(crate) const WHOLE_ROW: &str = "";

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

    pub fn with_groups(mut self, groups: Option<Arc<Groups>>) -> Self {
        self.groups = groups;
        self
    }

    pub fn rows(&self) -> &Arc<Vec<Value>> {
        &self.rows
    }

    pub fn keys(&self) -> &Arc<[RowKey]> {
        &self.keys
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn groups(&self) -> Option<&Arc<Groups>> {
        self.groups.as_ref()
    }

    pub fn position(&self, key: RowKey) -> Option<usize> {
        self.positions.get(&key).map(|index| *index as usize)
    }

    pub(crate) fn print(&self, index: usize) -> u128 {
        self.prints[index]
    }

    pub fn position_of(&self, id: &str) -> Option<usize> {
        if !self.displaced {
            return self
                .position(key_of(id))
                .filter(|index| identity(&self.rows[*index]) == Some(id));
        }
        self.rows.iter().position(|row| identity(row) == Some(id))
    }

    pub fn contains(&self, id: &str) -> bool {
        self.position_of(id).is_some()
    }

    pub fn same(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.rows, &other.rows)
            || (self.keys == other.keys && self.prints == other.prints))
            && self.groups == other.groups
    }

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
