//! Placement rows given back and used again (DS-60; the known issue of earlier rounds: a removed
//! element or a despawned card kept its row for good, and a long session of Kanban or list churn
//! could run out of the table's 16,384 rows).
//!
//! A removed element (DS-36) and a despawned card give their row back at the next turn's input
//! tick: after the whole transaction that removed them, so its last updates of those items were
//! applied (an update for an item with no row is skipped). The row leaves its workspace, every
//! view forgets what it saw of it, its coalesced demand is cleared, and the item no longer maps to
//! it (a later update for the item is ignored; declaring the id again makes a new element, as
//! DS-17 and DS-36 say). The next placement takes it before the table grows.
//!
//! Not recycled: a Dynamics body's row (a graph card), since a snapshot published before Dynamics
//! dropped the body may still name it; the tutorial dim's rows (the Stage's own, kept for the next
//! highlight); an element declared again before the tick (it is the element's again).

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{NO_ROW, Row, pl_flags};
use crate::shell::view::Lod;
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_wire::ItemId;
use std::sync::atomic::Ordering;

impl<H: Host> Stage<H> {
    /// Row `row` of `item` is to be given back at the next input tick (a removal, a despawn).
    pub(crate) fn recycle_later(&mut self, row: Row, item: ItemId) {
        self.shell.recycle.push((row, item));
    }

    /// Once per turn: the rows queued since the last tick go back to the table (DS-60).
    pub(crate) fn recycle_rows(&mut self) {
        if self.shell.recycle.is_empty() {
            return;
        }
        for (row, item) in std::mem::take(&mut self.shell.recycle) {
            let i = row as usize;
            // Declared again meanwhile, or shown again: still the element's.
            if self.item_row(item) != Some(row) || self.shell.placements.flags[i] & (pl_flags::REMOVED | pl_flags::HIDDEN) == 0 {
                continue;
            }
            self.unselect_row(row);
            self.shell.groups.leave(row);
            if self.seat.router.focus() == Target::Native(item) {
                self.set_focus(Target::None, false);
            }
            if matches!(self.seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row) || matches!(self.seat.grab, Grab::Content { item: x, .. } | Grab::Value { item: x, .. } if x == item) {
                self.seat.grab = Grab::None;
            }
            if self.seat.hover.is_some_and(|(x, _)| x == item) {
                self.seat.hover = None;
            }
            for s in self.seat.slides.iter_mut() {
                if s.as_ref().is_some_and(|(_, r)| *r == row) {
                    *s = None;
                }
            }
            self.gliding.retain(|&r| r != row);
            if self.shell.forget_edges_of(row) {
                let w = self.shell.placements.workspace[i];
                self.damage_workspace(w);
                self.send_links(w);
            }
            for v in self.shell.views.iter_mut() {
                v.forget_row(row);
            }
            if let Some(d) = self.row_demand.get_mut(i) {
                if *d >= Lod::Summary as u8 {
                    self.status.demanded.fetch_sub(1, Ordering::Relaxed);
                }
                *d = 0;
            }
            self.shell.free_row(row);
            if let Some(it) = self.items.get_mut(item as usize) {
                it.row = NO_ROW;
            }
            self.tables.roots.write(row, self.shell.placements.root(row));
        }
    }
}
