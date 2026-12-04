//! Placements of data-bound views (`05y` §2–5, `02b` §4.1 `SpawnBatch`, C13).
//!
//! The types are `wire`'s (`cards`), as proposed (C-29). A Protein Area's
//! result rows become card placements, which the Stage owns: Content sends rows with their order
//! and group, and an arrangement; the Stage computes targets (plain arithmetic, natural sizes it
//! already holds), springs the cards there, and answers with the items it made. Every result is a
//! placement (no pages, R29); only cards the views can read get Live demand and rows.

use crate::world::{Builder, World};
use lince_wire::dynamics::{AreaId, AreaRules, WorldId};
use lince_wire::{DynCmd, ItemId, ShellRequest};

pub use lince_wire::{
    AnchoredLayout, AreaDef, Arrangement, CardPoint, NO_GROUP, SpawnMode, SpawnRow,
};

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
    /// The rules last sent per Area key, so an unchanged rule is not sent again.
    rules_sent: rustc_hash::FxHashMap<u32, Option<AreaRules>>,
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
        self.shell.push(ShellRequest::Spawn {
            owner,
            batch,
            rows,
            mode,
        });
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
            self.items_gen += 1;
        }
        if !keys.is_empty() {
            if let Some(sig) = self.placed_sig {
                crate::reactive::RtExt::notify(self, sig);
            }
            self.shell.push(ShellRequest::Despawn { owner, keys });
        }
    }

    /// Rows moved in the query's order or changed group.
    pub fn reorder(&mut self, owner: ItemId, rows: Vec<(u64, u32, [u32; 2])>) {
        if !rows.is_empty() {
            self.shell.push(ShellRequest::Reorder { owner, rows });
        }
    }

    pub fn arrange(&mut self, owner: ItemId, arrangement: Arrangement) {
        self.shell
            .push(ShellRequest::Arrange { owner, arrangement });
    }

    /// Where the cards of an owner arranged [`Arrangement::Anchored`] rest (stage DS-93): each
    /// row's key with its point — in the space of the layout's node (`World::inner_slot`; 0: the
    /// owner's own space) — and the colour of its string. The whole set, sent again whenever it
    /// changes; a row with no point is hidden. A node the Stage turns (`World::spin`) carries its
    /// points with it: they are not sent again for the turn.
    pub fn card_anchors(&mut self, owner: ItemId, points: Vec<CardPoint>) {
        self.shell.push(ShellRequest::CardAnchors { owner, points });
    }

    pub fn kanban_area(
        &mut self,
        owner: ItemId,
        area: AreaDef,
        exclude_right_edge: bool,
        oriented: bool,
    ) {
        self.shell.push(ShellRequest::KanbanArea {
            owner,
            area: Box::new(area),
            exclude_right_edge,
            oriented,
        });
    }

    pub fn areas(&mut self, owner: ItemId, areas: Vec<AreaDef>) {
        self.shell.push(ShellRequest::Areas { owner, areas });
    }

    /// A workspace hole (stage DR-110): the part `part` of element `item`'s box — x, y, w, h as
    /// fractions of the box — shows canvas workspace `workspace` behind the workspace the
    /// element is on, lined up with it; `None` closes the hole. The Stage draws the lower
    /// workspace's background and items there, under the upper workspace's items, and its items
    /// take the pointer where nothing above them does. Send it again when the workspace or the
    /// part changes; an element that is removed takes its hole with it.
    pub fn hole(&mut self, item: ItemId, workspace: Option<u8>, part: [f32; 4]) {
        self.shell.push(ShellRequest::Hole {
            item,
            workspace,
            part,
        });
    }

    /// The Record element `item` shows (`None`: none any more), for the Areas the user draws: an
    /// Area's forces move only the items whose Record its filter allows (R44; stage DS-130). A
    /// card's Record comes with its [`SpawnRow`]; this names the Record of an element placed on
    /// the canvas by itself (a Record view).
    pub fn item_record(&mut self, item: ItemId, record: Option<u64>) {
        self.shell.push(ShellRequest::ItemRecord { item, record });
    }

    /// The item showing result row `key` of `owner`.
    pub fn item_of_row(&self, owner: ItemId, key: u64) -> Option<ItemId> {
        self.placed
            .get(&owner)
            .and_then(|o| o.items.get(&key).copied())
    }

    /// The rules most recently sent to Dynamics for this placement's named Area.
    pub fn area_rules(&self, owner: ItemId, key: u32) -> Option<&AreaRules> {
        self.placed.get(&owner)?.rules_sent.get(&key)?.as_ref()
    }

    /// Entry and leaving rules, and the match-only filter, of one of `owner`'s Areas (`05z`,
    /// `05y` §9). Sent once the Stage has named the Area, and again only when they change.
    /// Returns whether the Area is named.
    pub fn set_area_rules(&mut self, owner: ItemId, key: u32, rules: Option<AreaRules>) -> bool {
        let Some(o) = self.placed.get_mut(&owner) else {
            return false;
        };
        let Some(&(world, area)) = o.areas.get(&key) else {
            return false;
        };
        if o.rules_sent.get(&key) == Some(&rules) {
            return true;
        }
        o.rules_sent.insert(key, rules.clone());
        self.dyn_out.push(DynCmd::SetRules {
            world,
            area,
            rules: rules.map(Box::new),
        });
        true
    }

    /// The Stage's answer to a spawn (`UiEvent::Spawned`).
    pub fn spawned(&mut self, owner: ItemId, batch: u32, items: Vec<(u64, ItemId)>) {
        if let Some(s) = self.placed_sig {
            crate::reactive::RtExt::notify(self, s);
        }
        {
            {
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
        }
    }

    pub(crate) fn card_plane_gone(&mut self, item: ItemId, area: AreaId) {
        let Some(o) = self.placed.get_mut(&item) else {
            return;
        };
        if o.areas.get(&0).is_some_and(|a| a.1 == area) {
            o.areas.remove(&0);
            o.rules_sent.remove(&0);
            if let Some(s) = self.placed_sig {
                crate::reactive::RtExt::notify(self, s);
            }
        }
    }

    /// The Stage named an Area of `item` (`UiEvent::AreaOf`). A renamed Area gets its rules again.
    pub fn area_of(&mut self, item: ItemId, key: u32, world: WorldId, area: AreaId) {
        let o = self.placed.entry(item).or_default();
        if o.areas.insert(key, (world, area)) != Some((world, area)) {
            o.rules_sent.remove(&key);
        }
        if let Some(s) = self.placed_sig {
            crate::reactive::RtExt::notify(self, s);
        }
    }
}

struct PlanarGate {
    world: WorldId,
    press: u64,
    record: u64,
    board: ItemId,
    valid: Box<dyn Fn(&World) -> bool>,
    deciding: bool,
}

#[derive(Default)]
struct PendingPlanarDrop(std::cell::RefCell<Option<PlanarGate>>);

impl World {
    /// One local pointer can settle one layout-owned card at a time. A newer
    /// release supersedes its gate, including an unconsumed, refused decision.
    pub fn submit_planar_drop(
        &mut self,
        world: WorldId,
        board: ItemId,
        drop: lince_wire::dynamics::PlanarDrop,
        valid: impl Fn(&World) -> bool + 'static,
    ) {
        let pending = self.ext::<PendingPlanarDrop>().unwrap_or_else(|| {
            let pending = std::rc::Rc::new(PendingPlanarDrop::default());
            self.set_ext(pending.clone());
            pending
        });
        *pending.0.borrow_mut() = Some(PlanarGate {
            world,
            board,
            press: drop.press,
            record: drop.record,
            valid: Box::new(valid),
            deciding: false,
        });
        self.dyn_out.push(DynCmd::PlanarDrop {
            world,
            drop: Box::new(drop),
        });
    }

    pub fn cancel_planar_drop(&mut self, board: ItemId) {
        if let Some(pending) = self.ext::<PendingPlanarDrop>() {
            let mut gate = pending.0.borrow_mut();
            if gate.as_ref().is_some_and(|g| g.board == board) {
                gate.take();
            }
        }
    }

    pub(crate) fn begin_planar_write(
        &self,
        world: WorldId,
        press: u64,
        record: u64,
    ) -> Option<(ItemId, PlanarPermit)> {
        let pending = self.ext::<PendingPlanarDrop>()?;
        let mut pending = pending.0.borrow_mut();
        let gate = pending.as_mut()?;
        if (gate.world, gate.press, gate.record) != (world, press, record)
            || gate.deciding
            || self.store.has_overlay(record, self.schema.id("quantity")?)
            || !(gate.valid)(self)
        {
            return None;
        }
        gate.deciding = true;
        Some((
            gate.board,
            PlanarPermit {
                world,
                press,
                record,
                poster: self.poster(),
            },
        ))
    }

    fn confirm_planar_write(
        &self,
        permit: &PlanarPermit,
        mutation: crate::bus::MutationId,
    ) -> Option<()> {
        let pending = self.ext::<PendingPlanarDrop>()?;
        let mut pending = pending.0.borrow_mut();
        let gate = pending.as_ref()?;
        if (gate.world, gate.press, gate.record) != (permit.world, permit.press, permit.record)
            || !gate.deciding
        {
            return None;
        }
        let gate = pending.take()?;
        let field = self.schema.id("quantity")?;
        (!self.store.has_other_overlay(permit.record, field, mutation) && (gate.valid)(self))
            .then_some(())
    }
}

/// The Cell's preview is asynchronous. The adapter asks the initiating Content
/// world once more while it still holds that preview, immediately before apply.
#[derive(Clone, Debug)]
pub struct PlanarPermit {
    world: WorldId,
    press: u64,
    record: u64,
    poster: crate::jobs::Poster,
}

impl PartialEq for PlanarPermit {
    fn eq(&self, other: &Self) -> bool {
        (self.world, self.press, self.record) == (other.world, other.press, other.record)
    }
}

impl PlanarPermit {
    pub fn confirm(
        &self,
        mutation: crate::bus::MutationId,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let permit = self.clone();
        self.poster
            .post(move |w| done(w.confirm_planar_write(&permit, mutation).is_some()));
    }
}
