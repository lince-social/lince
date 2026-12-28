use crate::host::Host;
use crate::scene::chunk::ItemContent;
use crate::shell::placements::{Authority, ContentRef, NO_ROW, Pose, pl_flags};
use crate::stage::Stage;
use lince_wire::screen::Visible;
use lince_wire::{ItemId, UiEvent};

pub const ITEM_BLOCK: u32 = 64;

#[derive(Debug, Default)]
pub(crate) struct ItemGrants {
    pub started: bool,
    pub unused: u32,
    pub blocks: u32,
}

impl<H: Host> Stage<H> {
    pub fn mark_drawn_area(&mut self, item: ItemId) {
        if let Some(row) = self.item_row(item) {
            self.shell.placements.flags[row as usize] |= pl_flags::DRAWN_AREA;
        }
    }

    pub fn keep_item_detail(&mut self, item: ItemId) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        self.shell.placements.flags[row as usize] |= pl_flags::LIVE_INSTEAD_OF_SUMMARY;
        self.shell
            .mark_placements_changed(self.shell.placements.workspace[row as usize]);
    }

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

    pub(crate) fn grant_first_items(&mut self) {
        if !self.screen.grants.started {
            self.grant_items();
        }
    }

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

    pub(crate) fn move_row_to_workspace(
        &mut self,
        row: crate::shell::placements::Row,
        workspace: u8,
    ) {
        let canvas = self.screen_canvas(workspace).unwrap_or(workspace);
        let transfer = self.row_workspace(row) != canvas;
        if transfer {
            self.transfer_layout(row, canvas);
        }
        let workspace = if self.row_fill(row).is_some() && !self.is_screen_workspace(workspace) {
            self.ensure_companion(canvas)
        } else {
            workspace
        };
        let h = self.shell.placements.half_ext[row as usize];
        let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]);
        self.area_body_leave(row);
        let from = self.shell.placements.workspace[row as usize];
        self.damage_row(row, &b);
        if self.shell.move_to_workspace(row, workspace) {
            self.stop_following(row);
            self.damage_row(row, &b);
            self.shell.area_bodies.touch(from);
            if transfer
                && let ContentRef::Window(window) = self.shell.placements.content[row as usize]
                && self.window_mounted(window)
            {
                self.send_ui(UiEvent::MountedWindow {
                    window,
                    workspace: Some(canvas),
                });
            }
            if transfer && self.row_pin(row).is_some() {
                self.place_pinned(row);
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
