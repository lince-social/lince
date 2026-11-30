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
//! A Dynamics body's row (a graph card) waits for Dynamics to say the body is gone and no snapshot
//! names it any more (`DynEvent::Removed`, DS-67): a snapshot published before Dynamics dropped
//! the body may still name the row, and compose would write that pose onto the next element. The
//! row is then scrubbed from the two snapshots the Stage holds for blending and goes back at the
//! next tick. Not recycled: the tutorial dim's rows (the Stage's own, kept for the next highlight);
//! an element declared again before the tick (it is the element's again).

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

    /// Row `row` of `item`, a Dynamics body whose card went (its `RemoveBody` sent), is given back
    /// once Dynamics says no snapshot names it any more (DS-67).
    pub(crate) fn recycle_after_body(&mut self, row: Row, item: ItemId) {
        self.shell.awaiting_removal.push((row, item));
    }

    /// `DynEvent::Removed`: these bodies are gone, and no snapshot taken from now on names them.
    /// Each whose card went is scrubbed from the two snapshots the Stage holds for blending and
    /// goes back at the next tick (DS-67); one shown or declared again meanwhile is the element's
    /// again (a body again, its new pose to come).
    pub(crate) fn bodies_removed(&mut self, rows: &[Row]) {
        // Elements that stopped being bodies for a drawn Area are finished now (DS-130).
        self.area_bodies_removed(rows);
        for &row in rows {
            let Some(k) = self.shell.awaiting_removal.iter().position(|&(r, _)| r == row) else {
                continue;
            };
            let (_, item) = self.shell.awaiting_removal.swap_remove(k);
            if self.item_row(item) != Some(row) || self.shell.placements.flags[row as usize] & (pl_flags::REMOVED | pl_flags::HIDDEN) == 0 {
                continue;
            }
            for s in self.snaps.iter_mut().flatten() {
                s.poses.retain(|e| e.0 != row);
            }
            self.recycle_later(row, item);
        }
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
            self.shell.camera_bound.rows.remove(&row);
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
            // A pin to a window goes with it (DS-74), and so does the persistent id a despawned
            // member card kept: the next element on the row must not save against it (DS-84).
            self.drop_window_pin(item);
            self.forget_pid(row);
            self.shell.tiling.forget_row(row);
            let was_scratch = self.shell.scratch.order.contains(&row);
            self.shell.scratch.forget(row);
            self.shell.recent.forget(row);
            self.shell.free_row(row);
            // The list of scratch items Content was told no longer names it (DS-88).
            if was_scratch {
                self.scratch_tell();
            }
            if let Some(it) = self.items.get_mut(item as usize) {
                it.row = NO_ROW;
            }
            self.tables.roots.write(row, self.shell.placements.root(row));
        }
    }
}
