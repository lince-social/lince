use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{NO_ROW, Row, pl_flags};
use crate::shell::view::Lod;
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_wire::ItemId;
use std::sync::atomic::Ordering;

impl<H: Host> Stage<H> {
    pub(crate) fn recycle_later(&mut self, row: Row, item: ItemId) {
        self.shell.recycle.push((row, item));
    }

    pub(crate) fn recycle_after_body(&mut self, row: Row, item: ItemId) {
        self.shell.awaiting_removal.push((row, item));
    }

    pub(crate) fn bodies_removed(&mut self, rows: &[Row]) {
        self.area_bodies_removed(rows);
        for &row in rows {
            let Some(k) = self
                .shell
                .awaiting_removal
                .iter()
                .position(|&(r, _)| r == row)
            else {
                continue;
            };
            let (_, item) = self.shell.awaiting_removal.swap_remove(k);
            if self.item_row(item) != Some(row)
                || self.shell.placements.flags[row as usize]
                    & (pl_flags::REMOVED | pl_flags::HIDDEN)
                    == 0
            {
                continue;
            }
            for s in self.snaps.iter_mut().flatten() {
                s.poses.retain(|e| e.0 != row);
            }
            self.recycle_later(row, item);
        }
    }

    pub(crate) fn recycle_rows(&mut self) {
        if self.shell.recycle.is_empty() {
            return;
        }
        for (row, item) in std::mem::take(&mut self.shell.recycle) {
            let i = row as usize;
            if self.item_row(item) != Some(row)
                || self.shell.placements.flags[i] & (pl_flags::REMOVED | pl_flags::HIDDEN) == 0
            {
                continue;
            }
            self.unselect_row(row);
            self.shell.groups.leave(row);
            self.shell.camera_bound.rows.remove(&row);
            if self.seat.router.focus() == Target::Native(item) {
                self.set_focus(Target::None, false);
            }
            if matches!(self.seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
                || matches!(self.seat.grab, Grab::Content { item: x, .. } | Grab::Value { item: x, .. } if x == item)
            {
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
            self.drop_window_pin(item);
            self.forget_pid(row);
            self.shell.tiling.forget_row(row);
            let was_scratch = self.shell.scratch.order.contains(&row);
            self.shell.scratch.forget(row);
            self.shell.recent.forget(row);
            self.shell.free_row(row);
            if was_scratch {
                self.scratch_tell();
            }
            if let Some(it) = self.items.get_mut(item as usize) {
                it.row = NO_ROW;
            }
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
        }
    }
}
