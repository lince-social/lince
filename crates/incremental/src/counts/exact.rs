use std::collections::{BTreeMap, BTreeSet};

use lince_scene::doc::finish::{Feature, Shape};
use lince_scene::doc::{Coordinate, Definition, DefinitionKind, Document, Placement, Pose, Slot};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};

use super::{Row, Table};
use crate::digest::Digest;

#[derive(Clone, Debug, Default)]
pub struct Revisions {
    tables: Vec<Table>,
}

impl Revisions {
    pub const LIMIT: usize = 32;

    pub fn keep(&mut self, table: Table) -> bool {
        if self.tables.last() == Some(&table) {
            return false;
        }
        self.tables.push(table);
        if self.tables.len() > Revisions::LIMIT {
            self.tables.remove(0);
        }
        true
    }

    pub fn get(&self, revision: Digest) -> Option<&Table> {
        self.tables.iter().rev().find(|t| t.revision == revision)
    }

    pub fn latest(&self) -> Option<&Table> {
        self.tables.last()
    }

    pub fn previous(&self) -> Option<&Table> {
        self.tables
            .len()
            .checked_sub(2)
            .and_then(|i| self.tables.get(i))
    }

    pub fn len(&self) -> usize {
        self.tables.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Delta {
    pub definition: RevisionId,
    pub before: Option<Row>,
    pub after: Option<Row>,
}

pub fn compare(old: &Table, new: &Table) -> Vec<Delta> {
    let before: BTreeMap<RevisionId, Row> = old.rows.iter().copied().collect();
    let after: BTreeMap<RevisionId, Row> = new.rows.iter().copied().collect();
    let keys: BTreeSet<RevisionId> = before.keys().chain(after.keys()).copied().collect();
    keys.into_iter()
        .filter_map(|definition| {
            let (b, a) = (before.get(&definition), after.get(&definition));
            if b == a {
                return None;
            }
            Some(Delta {
                definition,
                before: b.copied(),
                after: a.copied(),
            })
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct DoorSet {
    pub doc: Document,
    pub panel: RevisionId,
    pub bracket: RevisionId,
    pub handle: RevisionId,
    pub handle_pair: RevisionId,
    pub panels: Vec<SlotId>,
    pub brackets: Vec<SlotId>,
}

pub fn panel_shape() -> Shape {
    Shape {
        features: vec![Feature::Block {
            size: [0.9, 0.04, 2.1],
        }],
        anchors: Vec::new(),
    }
}

pub fn panel_of(thickness: f64) -> Shape {
    Shape {
        features: vec![Feature::Block {
            size: [0.9, thickness, 2.1],
        }],
        anchors: Vec::new(),
    }
}

pub fn bracket_shape() -> Shape {
    Shape {
        features: vec![
            Feature::Block {
                size: [0.12, 0.04, 0.006],
            },
            Feature::Pattern {
                count: 2,
                pitch: 0.06,
                diameter: 0.008,
            },
        ],
        anchors: Vec::new(),
    }
}

fn part(name: &str, slots: BTreeMap<SlotId, Slot>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: name.into(),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

pub fn panel_placement(panel: RevisionId, x: f64) -> Placement {
    Placement {
        shape: Some(panel_shape()),
        ..Placement::new(
            panel,
            Pose::at([
                Coordinate::binary(x),
                Coordinate::binary(0.0),
                Coordinate::binary(0.0),
            ]),
        )
    }
}

pub fn door_set() -> DoorSet {
    let mut doc = Document::new();
    let (panel, bracket, handle, handle_pair) = (
        RevisionId::generate(),
        RevisionId::generate(),
        RevisionId::generate(),
        RevisionId::generate(),
    );
    doc.definitions
        .insert(panel, part("Door panel", BTreeMap::new()));
    doc.definitions
        .insert(bracket, part("Mounting bracket", BTreeMap::new()));
    doc.definitions
        .insert(handle, part("Handle", BTreeMap::new()));
    let handles = (0..2)
        .map(|_| {
            (
                SlotId::generate(),
                Slot {
                    definition: handle,
                    pose: Pose::IDENTITY,
                    parent: None,
                },
            )
        })
        .collect();
    doc.definitions
        .insert(handle_pair, part("Handle pair", handles));
    let mut panels = Vec::new();
    let mut brackets = Vec::new();
    for i in 0..4u32 {
        let slot = SlotId::generate();
        doc.placements
            .insert(slot, panel_placement(panel, f64::from(i)));
        panels.push(slot);
        for height in [0.3, 1.8] {
            let mount = SlotId::generate();
            doc.placements.insert(
                mount,
                Placement {
                    parent: Some(slot),
                    shape: Some(bracket_shape()),
                    ..Placement::new(
                        bracket,
                        Pose::at([
                            Coordinate::binary(0.0),
                            Coordinate::binary(0.0),
                            Coordinate::binary(height),
                        ]),
                    )
                },
            );
            brackets.push(mount);
        }
    }
    for _ in 0..2 {
        doc.placements.insert(
            SlotId::generate(),
            Placement::new(handle_pair, Pose::IDENTITY),
        );
    }
    DoorSet {
        doc,
        panel,
        bracket,
        handle,
        handle_pair,
        panels,
        brackets,
    }
}

#[cfg(test)]
mod tests;
