use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_scene::{PlacementValue, SceneOp, Visibility};
use lince_wire::ItemId;

const MAX_DEPTH: u32 = 8;

impl<H: Host> Stage<H> {
    pub(crate) fn remove_items(&mut self, items: &[ItemId]) {
        let selection = self.seat.selection.rows();
        if !selection.is_empty() && selection.iter().all(|&row| {
            !self.workspace_control(row)
                && matches!(self.shell.placements.content[row as usize],
                    crate::shell::placements::ContentRef::Native(item) if items.contains(&item))
        }) {
            self.clear_selection();
        }
        let mut ops = Vec::new();
        for &item in items {
            if self
                .item_row(item)
                .is_some_and(|row| self.workspace_control(row))
            {
                continue;
            }
            self.remove_tree(item, 0, &mut ops);
        }
        self.save_action(ops);
    }

    pub(crate) fn remove_items_unsaved(&mut self, items: &[ItemId]) {
        let mut ops = Vec::new();
        for &item in items {
            self.remove_tree(item, 0, &mut ops);
        }
    }

    fn remove_tree(&mut self, item: ItemId, depth: u32, ops: &mut Vec<SceneOp>) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        if self.shell.placements.flags[row as usize] & pl_flags::REMOVED != 0 {
            return;
        }
        self.shell.placements.flags[row as usize] |= pl_flags::REMOVED;
        let body = self.is_graph_body(row);
        let cards = self.cards_forget(item);
        if depth < MAX_DEPTH {
            for card in cards {
                self.remove_tree(card, depth + 1, ops);
            }
        }
        self.remove_row(row, item, ops);
        if body {
            self.recycle_after_body(row, item);
        } else {
            self.recycle_later(row, item);
        }
    }

    fn remove_row(&mut self, row: Row, item: ItemId, ops: &mut Vec<SceneOp>) {
        for orphan in self.screen_forget(row, item) {
            if let Some(pid) = self.saved.pid(orphan) {
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Visibility(Visibility::Always),
                });
            }
        }
        self.set_hidden(row, true);
        if self.seat.router.focus() == Target::Native(item) {
            self.set_focus(Target::None, false);
        }
        if self.seat.before == Target::Native(item) {
            self.seat.before = Target::None;
        }
        match self.seat.grab {
            Grab::Content { item: i, .. } | Grab::Value { item: i, .. } if i == item => {
                self.seat.grab = Grab::None
            }
            Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row => {
                self.seat.grab = Grab::None
            }
            _ => {}
        }
        if matches!(self.seat.hover, Some((i, _)) if i == item) {
            self.seat.hover = None;
        }
        if matches!(self.seat.value_move, Some((i, ..)) if i == item) {
            self.seat.value_move = None;
        }
        for s in self.seat.slides.iter_mut() {
            if s.as_ref().is_some_and(|(_, r)| *r == row) {
                *s = None;
            }
        }
        self.unselect_row(row);
        if self.shell.groups.leave(row).is_some() {
            self.set_body_group(row, None);
        }
        self.frames.forget(item);
        self.layout_forget(item);
        if self.shell.forget_edges_of(row) {
            let w = self.shell.placements.workspace[row as usize];
            self.damage_workspace(w);
            self.send_links(w);
        }
        self.overlay_forget(item);
        if let Some(pid) = self.forget_pid(row) {
            ops.push(SceneOp::RemovePlacement(pid));
        }
    }
}
