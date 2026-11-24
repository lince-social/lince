//! Placements of data-bound views (`05y` §2–5, `02b` §4.1 `SpawnBatch`, C13).
//!
//! **Interim** (DECISIONS.md C-29): the types `main` was sent for `wire`. A Protein Area's
//! result rows become card placements, which the Stage owns: Content sends rows with their order
//! and group, and an arrangement; the Stage computes targets (plain arithmetic, natural sizes it
//! already holds), springs the cards there, and answers with the items it made. Every result is a
//! placement (no pages, R29); only cards the views can read get Live demand and rows.

use crate::world::{Builder, World};
use lince_wire::dynamics::{AreaId, AreaRules, GraphLayout, WorldId};
use lince_wire::{DynCmd, ItemId};
use std::sync::Arc;

/// One result row to place.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRow {
    pub key: u64,
    pub record: u64,
    pub order: u32,
    pub group: [u32; 2],
    pub size: [f32; 2],
    pub title: Arc<str>,
    pub colour: u32,
}

/// "Spawn placement" (`05y` §3).
#[derive(Clone, Debug, PartialEq)]
pub enum SpawnMode {
    AtSource,
    InAreas(Vec<AreaId>),
    /// A real settle on the physics thread before the cards appear (`05u` #32).
    AfterPhysics { ticks: u32 },
}

/// How the Stage computes the targets of an owner's placements.
#[derive(Clone, Debug, PartialEq)]
pub enum Arrangement {
    Grid { columns: u16, card_width: f32, gap: f32, inset: f32, min_height: f32, max_height: f32 },
    Groups { columns: u16, card_width: f32, gap: f32, inset: f32, x: Vec<Arc<str>>, y: Vec<Arc<str>>, x_rightward: bool, y_downward: bool },
    Graph(GraphLayout),
}

/// An Area inside an item (Kanban columns).
#[derive(Clone, Debug, PartialEq)]
pub struct AreaDef {
    pub key: u32,
    pub rect: [f32; 4],
}

/// Content → Stage.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaceReq {
    Spawn { owner: ItemId, batch: u32, rows: Vec<SpawnRow>, mode: SpawnMode },
    Despawn { owner: ItemId, keys: Vec<u64> },
    Reorder { owner: ItemId, rows: Vec<(u64, u32, [u32; 2])> },
    Arrange { owner: ItemId, arrangement: Arrangement },
    SetSummary { item: ItemId, title: Arc<str>, colour: u32 },
    Areas { owner: ItemId, areas: Vec<AreaDef> },
}

/// Stage → Content.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaceEvent {
    Spawned { owner: ItemId, batch: u32, items: Vec<(u64, ItemId)> },
    AreaOf { item: ItemId, key: u32, world: WorldId, area: AreaId },
}

/// What Content keeps per owner.
#[derive(Default)]
pub struct Owned {
    /// Result row key → the item that shows it.
    pub items: rustc_hash::FxHashMap<u64, ItemId>,
    /// Rows sent and not yet answered: batch → rows.
    pub(crate) waiting: rustc_hash::FxHashMap<u32, Vec<SpawnRow>>,
    pub builder: Option<Builder>,
    /// Areas of the owner, by key: (world, area).
    pub areas: rustc_hash::FxHashMap<u32, (WorldId, AreaId)>,
    next_batch: u32,
}

impl World {
    /// Places result rows of `owner`; their presentations are built by `builder` when Live.
    pub fn spawn(&mut self, owner: ItemId, rows: Vec<SpawnRow>, mode: SpawnMode, builder: Builder) {
        if rows.is_empty() {
            return;
        }
        let o = self.placed.entry(owner).or_default();
        o.builder = Some(builder);
        o.next_batch += 1;
        let batch = o.next_batch;
        o.waiting.insert(batch, rows.clone());
        self.place_out.push(PlaceReq::Spawn { owner, batch, rows, mode });
    }

    /// Rows left the result: their placements go, and their presentations with them.
    pub fn despawn(&mut self, owner: ItemId, keys: Vec<u64>) {
        let mut items = Vec::new();
        if let Some(o) = self.placed.get_mut(&owner) {
            for k in &keys {
                if let Some(i) = o.items.remove(k) {
                    items.push(i);
                }
            }
        }
        for i in items {
            self.release_item(i);
            self.items.remove(&i);
        }
        if !keys.is_empty() {
            self.place_out.push(PlaceReq::Despawn { owner, keys });
        }
    }

    /// Rows moved in the query's order or changed group.
    pub fn reorder(&mut self, owner: ItemId, rows: Vec<(u64, u32, [u32; 2])>) {
        if !rows.is_empty() {
            self.place_out.push(PlaceReq::Reorder { owner, rows });
        }
    }

    pub fn arrange(&mut self, owner: ItemId, arrangement: Arrangement) {
        self.place_out.push(PlaceReq::Arrange { owner, arrangement });
    }

    pub fn areas(&mut self, owner: ItemId, areas: Vec<AreaDef>) {
        self.place_out.push(PlaceReq::Areas { owner, areas });
    }

    /// The item showing result row `key` of `owner`.
    pub fn item_of_row(&self, owner: ItemId, key: u64) -> Option<ItemId> {
        self.placed.get(&owner).and_then(|o| o.items.get(&key).copied())
    }

    /// Entry and leaving rules, and the match-only filter, of one of `owner`'s Areas (`05z`,
    /// `05y` §9). Sent once the Stage has named the Area.
    pub fn set_area_rules(&mut self, owner: ItemId, key: u32, rules: Option<AreaRules>) -> bool {
        let Some(&(world, area)) = self.placed.get(&owner).and_then(|o| o.areas.get(&key)) else {
            return false;
        };
        self.dyn_out.push(DynCmd::SetRules { world, area, rules: rules.map(Box::new) });
        true
    }

    /// The Stage's answer to a spawn or an Area definition.
    pub fn placed_event(&mut self, ev: PlaceEvent) {
        if let Some(s) = self.placed_sig {
            crate::reactive::RtExt::notify(self, s);
        }
        match ev {
            PlaceEvent::Spawned { owner, batch, items } => {
                let Some(o) = self.placed.get_mut(&owner) else {
                    return;
                };
                let rows = o.waiting.remove(&batch).unwrap_or_default();
                let Some(builder) = o.builder.clone() else {
                    return;
                };
                for (key, item) in items {
                    o.items.insert(key, item);
                }
                let o_items = o.items.clone();
                for r in rows {
                    let Some(&item) = o_items.get(&r.key) else {
                        continue;
                    };
                    self.add_item(item, &r.title, builder.clone());
                    if let Some(it) = self.items.get_mut(&item) {
                        it.record = Some(r.record);
                        it.owner = Some(owner);
                    }
                }
            }
            PlaceEvent::AreaOf { item, key, world, area } => {
                self.placed.entry(item).or_default().areas.insert(key, (world, area));
            }
        }
    }
}
