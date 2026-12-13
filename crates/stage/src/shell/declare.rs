//! Elements Content declares itself (`05d` §7, C12.2): a popup, a toast or a tooltip is built in
//! the handler that opens it, so the next key already finds its rows. Content cannot wait for
//! the Stage to make a placement, so the Stage grants it real item ids ahead of time
//! (`UiEvent::ItemBlock`), slots made without placements, and `ShellRequest::Declare` gives one
//! its placement in the transaction that carries its content.
//!
//! - A block is granted when the Stage starts and again whenever no more than half a block of
//!   the ids granted so far is left undeclared, so Content never runs out between two turns.
//! - Declaring an id again places the same element anew: a closed popup's id serves the next
//!   one, and no placement row is spent per popup (rows are not recycled yet).

use crate::host::Host;
use crate::scene::chunk::ItemContent;
use crate::shell::placements::{Authority, ContentRef, NO_ROW, Pose};
use crate::stage::Stage;
use lince_wire::screen::Visible;
use lince_wire::{ItemId, UiEvent};

/// Ids per grant.
pub const ITEM_BLOCK: u32 = 64;

/// The Stage's account of the ids granted to Content.
#[derive(Debug, Default)]
pub(crate) struct ItemGrants {
    /// The first block went out.
    pub started: bool,
    /// Granted ids not declared yet.
    pub unused: u32,
    /// Blocks granted so far.
    pub blocks: u32,
}

impl<H: Host> Stage<H> {
    /// Grants Content a block of item ids: slots made now, without placements.
    pub(crate) fn grant_items(&mut self) {
        let first = self.items.len() as ItemId;
        for _ in 0..ITEM_BLOCK {
            self.items.push(ItemContent {
                row: NO_ROW,
                ..Default::default()
            });
        }
        let g = &mut self.screen.grants;
        g.started = true;
        g.unused += ITEM_BLOCK;
        g.blocks += 1;
        self.send_ui(UiEvent::ItemBlock {
            first,
            count: ITEM_BLOCK,
        });
    }

    /// The first block, when the loop first runs.
    pub(crate) fn grant_first_items(&mut self) {
        if !self.screen.grants.started {
            self.grant_items();
        }
    }

    /// `ShellRequest::Declare`: the placement of an element Content declares itself, made at
    /// once; or, for an id declared before, the same element placed anew.
    pub fn declare_item(
        &mut self,
        item: ItemId,
        workspace: u8,
        pose: Pose,
        size: [f32; 2],
        layer: u8,
    ) {
        let sized = size.iter().all(|s| s.is_finite() && *s > 0.0)
            && pose.pos.iter().all(|p| p.is_finite());
        let Some(it) = self.items.get(item as usize) else {
            self.counters.requests_ignored += 1;
            return;
        };
        if !sized || workspace as usize >= self.shell.workspaces.len() {
            self.counters.requests_ignored += 1;
            return;
        }
        if it.row != NO_ROW {
            self.redeclare(item, workspace, pose, size, layer);
            return;
        }
        let half = [size[0] * 0.5, size[1] * 0.5, 0.0];
        let Some(row) = self
            .shell
            .add_placement(workspace, pose, half, 0, Authority::Authored)
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.tables
            .roots
            .write(row, self.shell.placements.root(row));
        let it = &mut self.items[item as usize];
        it.row = row;
        it.size_serial = 1;
        self.shell.placements.content[row as usize] = ContentRef::Native(item);
        self.set_layer(item, layer);
        let g = &mut self.screen.grants;
        g.unused = g.unused.saturating_sub(1);
        if g.unused <= ITEM_BLOCK / 2 {
            self.grant_items();
        }
    }

    /// `ShellRequest::DeclareBeside`: [`Stage::declare_item`] in the workspace element `beside` is
    /// in, else in `workspace`.
    pub fn declare_item_beside(
        &mut self,
        item: ItemId,
        beside: ItemId,
        workspace: u8,
        pose: Pose,
        size: [f32; 2],
        layer: u8,
    ) {
        let ws = self
            .item_row(beside)
            .and_then(|r| self.shell.placements.workspace.get(r as usize).copied())
            .unwrap_or(workspace);
        self.declare_item(item, ws, pose, size, layer);
    }

    /// An element declared before, declared again: moved, resized, restacked and shown.
    fn redeclare(&mut self, item: ItemId, workspace: u8, pose: Pose, size: [f32; 2], layer: u8) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        self.shell.placements.flags[row as usize] &= !crate::shell::placements::pl_flags::REMOVED;
        if self.shell.placements.workspace[row as usize] != workspace {
            self.move_row_to_workspace(row, workspace);
        }
        let h = self.shell.placements.half_ext[row as usize];
        if (2.0 * h[0] - size[0]).abs() > 0.01 || (2.0 * h[1] - size[1]).abs() > 0.01 {
            self.resize_item(item, size);
        }
        self.move_item(item, pose.pos[0], pose.pos[1]);
        self.area_body_placed(row);
        if self.row_pin(row).is_some() {
            self.place_pinned(row);
        }
        self.set_layer(item, layer);
        match self.screen_visible(item) {
            None | Some(Visible::Shown(_)) => self.set_visible(item, Visible::Shown(true)),
            Some(_) => {}
        }
    }

    /// Moves a placement into another workspace, on top of it, damaging where it was and where it
    /// goes.
    pub(crate) fn move_row_to_workspace(
        &mut self,
        row: crate::shell::placements::Row,
        workspace: u8,
    ) {
        let h = self.shell.placements.half_ext[row as usize];
        let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
        self.area_body_leave(row);
        let from = self.shell.placements.workspace[row as usize];
        self.damage_row(row, &b);
        if self.shell.move_to_workspace(row, workspace) {
            self.damage_row(row, &b);
            self.shell.area_bodies.touch(from);
            // The previous room must release its obstacle even when the
            // window moves back before the next input event.
            if let ContentRef::Window(window) = self.shell.placements.content[row as usize]
                && self.window_mounted(window)
            {
                self.send_ui(UiEvent::MountedWindow {
                    window,
                    workspace: Some(workspace),
                });
            }
            match self.shell.placements.content[row as usize] {
                ContentRef::Native(item) if self.is_owner(item) => {
                    self.shell.area_bodies.mark(workspace)
                }
                _ => self.shell.area_bodies.touch(workspace),
            }
        }
    }
}
