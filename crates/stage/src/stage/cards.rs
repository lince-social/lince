//! Cards the Stage places for an owner item (design: `05y` §2–§4; `lince_wire::cards`).
//!
//! `ShellRequest::Spawn` makes a placement per result row in the owner's workspace and answers
//! with `UiEvent::Spawned`; the targets come from the owner's arrangement (`shell::arrange`) and
//! are recomputed when the arrangement, the order or a card's natural size changes.
//!
//! - **Idempotent per (owner, row key):** a row already placed for that owner creates nothing;
//!   `Spawned` returns the existing item (Content rebuilding an Area, a restart, a repeated batch).
//! - **Members:** a card the user changed is an ordinary saved placement (the Program's
//!   `Member { owner, key, record }`). The Program binds it with [`Stage::bind_member`] before
//!   the rows arrive; Spawn then returns it and the arrangement leaves it where the user put it.
//!   Derived cards are never journalled: when the user first moves or resizes one, the Stage
//!   reports a [`CardChange`] ([`Stage::take_card_changes`]) for the Program to turn into the
//!   operation that creates its Member placement, and from then on it is a member.
//!
//! Graph arrangements, `SpawnMode`, Areas inside items and the dormant cards' stored titles are
//! not built yet: those requests are counted and ignored.

use super::Stage;
use crate::host::Host;
use crate::shell::arrange::{Card, arrange};
use crate::shell::placements::{Authority, Pose};
use lince_wire::{Arrangement, ItemId, SpawnRow, UiEvent};
use std::collections::HashMap;

/// One owner's cards.
#[derive(Debug)]
pub(crate) struct Owner {
    arrangement: Arrangement,
    /// (row key, item, the card as the arrangement sees it, a member: placed by the user), in
    /// spawn order.
    cards: Vec<(u64, ItemId, Card, bool)>,
}

/// The user changed a derived card for the first time: the Program creates its Member placement
/// (`(owner, key)`, at this box), which makes it a saved override from then on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardChange {
    pub owner: ItemId,
    pub key: u64,
    pub item: ItemId,
    /// Centre (world) and box size the user left it at.
    pub centre: [f64; 2],
    pub size: [f32; 2],
}

/// Every owner's cards, and which owner a card belongs to.
#[derive(Debug, Default)]
pub(crate) struct Cards {
    owners: HashMap<ItemId, Owner>,
    owner_of: HashMap<ItemId, ItemId>,
    /// Members bound before their rows arrived: (owner, key) → item.
    bound: HashMap<(ItemId, u64), ItemId>,
    changes: Vec<CardChange>,
}

fn new_owner() -> Owner {
    Owner { arrangement: Arrangement::grid(3, 220.0, 16.0), cards: Vec::new() }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::Spawn`: a placement per row, placed by the owner's arrangement (a grid of
    /// three columns until Content names one).
    pub fn spawn_cards(&mut self, owner: ItemId, batch: u32, rows: &[SpawnRow]) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let ws = self.shell.placements.workspace[owner_row as usize];
        let mut spawned = Vec::with_capacity(rows.len());
        for r in rows {
            let card = Card { order: r.order, group: r.group, size: r.size };
            // Already placed for this owner: the same item, with the row's new order and group.
            if let Some(c) = self.cards.owners.get_mut(&owner).and_then(|o| o.cards.iter_mut().find(|c| c.0 == r.key)) {
                c.2.order = r.order;
                c.2.group = r.group;
                spawned.push((r.key, c.1));
                continue;
            }
            // A member the Program bound: it stays where the user left it.
            if let Some(item) = self.cards.bound.remove(&(owner, r.key)) {
                self.cards.owners.entry(owner).or_insert_with(new_owner).cards.push((r.key, item, card, true));
                self.cards.owner_of.insert(item, owner);
                spawned.push((r.key, item));
                continue;
            }
            let half = [r.size[0].max(1.0) * 0.5, r.size[1].max(1.0) * 0.5, 0.0];
            let Some(item) = self.add_item(ws, Pose::flat(0.0, 0.0), half, r.colour, Authority::Authored) else {
                self.counters.requests_ignored += 1;
                continue;
            };
            self.cards.owners.entry(owner).or_insert_with(new_owner).cards.push((r.key, item, card, false));
            self.cards.owner_of.insert(item, owner);
            spawned.push((r.key, item));
        }
        self.links.ui_tx.send(UiEvent::Spawned { owner, batch, items: spawned });
        self.place_cards(owner);
    }

    /// `ShellRequest::Despawn`: the rows left the result; their cards go.
    pub fn despawn_cards(&mut self, owner: ItemId, keys: &[u64]) {
        let Some(o) = self.cards.owners.get_mut(&owner) else {
            return;
        };
        let mut gone = Vec::new();
        o.cards.retain(|(k, item, _, _)| {
            let leave = keys.contains(k);
            if leave {
                gone.push(*item);
            }
            !leave
        });
        for item in gone {
            self.cards.owner_of.remove(&item);
            if let Some(row) = self.item_row(item) {
                self.set_hidden(row, true);
            }
        }
        self.place_cards(owner);
    }

    /// `ShellRequest::Reorder`: new order and groups of rows already spawned.
    pub fn reorder_cards(&mut self, owner: ItemId, rows: &[(u64, u32, [u32; 2])]) {
        let Some(o) = self.cards.owners.get_mut(&owner) else {
            return;
        };
        for &(key, order, group) in rows {
            if let Some(c) = o.cards.iter_mut().find(|c| c.0 == key) {
                c.2.order = order;
                c.2.group = group;
            }
        }
        self.place_cards(owner);
    }

    /// `ShellRequest::Arrange`: how the owner's cards are laid out from now on.
    pub fn arrange_cards(&mut self, owner: ItemId, arrangement: Arrangement) {
        let o = self.cards.owners.entry(owner).or_insert_with(new_owner);
        o.arrangement = arrangement;
        self.place_cards(owner);
    }

    /// A card reported its natural size: its line may grow and the cards below slide.
    pub(crate) fn card_natural_size(&mut self, item: ItemId, size: [f32; 2]) {
        let Some(&owner) = self.cards.owner_of.get(&item) else {
            return;
        };
        if let Some(c) = self.cards.owners.get_mut(&owner).and_then(|o| o.cards.iter_mut().find(|c| c.1 == item)) {
            if c.2.size == size {
                return;
            }
            c.2.size = size;
        }
        self.place_cards(owner);
    }

    /// The Program binds a saved Member placement (an ordinary item it made) to `(owner, key)`
    /// before the row arrives: Spawn returns it instead of making a card.
    pub fn bind_member(&mut self, owner: ItemId, key: u64, item: ItemId) {
        if let Some(c) = self.cards.owners.get_mut(&owner).and_then(|o| o.cards.iter_mut().find(|c| c.0 == key)) {
            c.1 = item;
            c.3 = true;
            self.cards.owner_of.insert(item, owner);
        } else {
            self.cards.bound.insert((owner, key), item);
        }
    }

    /// The user moved or resized `item`: a derived card becomes a member, reported once.
    pub(crate) fn card_changed_by_user(&mut self, item: ItemId) {
        let Some(&owner) = self.cards.owner_of.get(&item) else {
            return;
        };
        let Some(c) = self.cards.owners.get_mut(&owner).and_then(|o| o.cards.iter_mut().find(|c| c.1 == item)) else {
            return;
        };
        if c.3 {
            return;
        }
        c.3 = true;
        let key = c.0;
        if let Some(row) = self.item_row(item) {
            let pl = &self.shell.placements;
            let p = pl.resolved[row as usize].pos;
            let h = pl.half_ext[row as usize];
            self.cards.changes.push(CardChange { owner, key, item, centre: [p[0], p[1]], size: [2.0 * h[0], 2.0 * h[1]] });
        }
    }

    /// Takes the first user changes of derived cards, for the Program to journal as Members.
    pub fn take_card_changes(&mut self, out: &mut Vec<CardChange>) {
        out.append(&mut self.cards.changes);
    }

    /// Moves (and resizes) every card of `owner` to its target: O(cards of the owner).
    fn place_cards(&mut self, owner: ItemId) {
        let Some(owner_row) = self.item_row(owner) else {
            return;
        };
        let Some(o) = self.cards.owners.get(&owner) else {
            return;
        };
        // Members keep where the user left them; derived cards fill the arrangement.
        let derived: Vec<&(u64, ItemId, Card, bool)> = o.cards.iter().filter(|c| !c.3).collect();
        let cards: Vec<Card> = derived.iter().map(|c| c.2).collect();
        let items: Vec<ItemId> = derived.iter().map(|c| c.1).collect();
        let slots = arrange(&o.arrangement, &cards);
        // The owner's space: its box's top-left corner, at its scale (owners are not rotated).
        let pl = &self.shell.placements;
        let p = pl.resolved[owner_row as usize];
        let h = pl.half_ext[owner_row as usize];
        let s = p.scale as f64;
        let tl = [p.pos[0] - h[0] as f64 * s, p.pos[1] - h[1] as f64 * s];
        for (k, slot) in slots.into_iter().enumerate() {
            let Some(slot) = slot else {
                continue;
            };
            let item = items[k];
            let Some(row) = self.item_row(item) else {
                continue;
            };
            let cur = self.shell.placements.half_ext[row as usize];
            if (cur[0] * 2.0 - slot.size[0]).abs() > 0.01 || (cur[1] * 2.0 - slot.size[1]).abs() > 0.01 {
                self.resize_item(item, slot.size);
            }
            self.move_item(item, tl[0] + slot.centre[0] as f64 * s, tl[1] + slot.centre[1] as f64 * s);
        }
    }
}
