//! Removing elements: `ShellRequest::Remove` (DECISIONS.md DS-36). The user removed them — the
//! delete dialog's Delete, an element's own close — and Content, which frees its own rows, tells
//! the Stage.
//!
//! A removed element's placement is hidden for good. It is drawn nowhere and never hit, not even
//! before the frame that hides it flips; it is never focused, revealed, placed as a popup or a
//! tooltip, selected, or woken by a frame callback; it leaves Dynamics, and the arrows that end at
//! it go. A removed owner's cards go with it. One batch saves the removal as one undo group
//! (J-21): `RemovePlacement` for each saved placement, cards before their owner (a member names
//! its owner). An element the removed one revealed is shown always from now on, the scene's rule
//! for a lost trigger (J-23), and that is saved before the trigger goes (the journal refuses to
//! remove a trigger in use). The row is given back to the table at the next input tick (DS-60,
//! `shell::recycle`), unless it was a Dynamics body.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_scene::{PlacementValue, SceneOp, Visibility};
use lince_wire::ItemId;

/// How deep removal follows owners inside owners' cards.
const MAX_DEPTH: u32 = 8;

impl<H: Host> Stage<H> {
    /// `ShellRequest::Remove`: removes each element (and the cards it owns), then saves one batch.
    pub(crate) fn remove_items(&mut self, items: &[ItemId]) {
        let mut ops = Vec::new();
        for &item in items {
            self.remove_tree(item, 0, &mut ops);
        }
        self.save_action(ops);
    }

    /// Removes each element (and the cards it owns) as `ShellRequest::Remove` does, saving nothing:
    /// an addition undone, whose removal the journal has already (DS-84).
    pub(crate) fn remove_items_unsaved(&mut self, items: &[ItemId]) {
        let mut ops = Vec::new();
        for &item in items {
            self.remove_tree(item, 0, &mut ops);
        }
    }

    /// Removes `item` after the cards it owns. An item with no placement, or removed already,
    /// is skipped.
    fn remove_tree(&mut self, item: ItemId, depth: u32, ops: &mut Vec<SceneOp>) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        if self.shell.placements.flags[row as usize] & pl_flags::REMOVED != 0 {
            return;
        }
        self.shell.placements.flags[row as usize] |= pl_flags::REMOVED;
        // A Dynamics body's row goes back once Dynamics says no snapshot names it any more (DS-67).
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
                ops.push(SceneOp::SetPlacement { pid, value: PlacementValue::Visibility(Visibility::Always) });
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
            Grab::Content { item: i, .. } | Grab::Value { item: i, .. } if i == item => self.seat.grab = Grab::None,
            Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row => self.seat.grab = Grab::None,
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
        // It leaves its group (DS-50).
        if self.shell.groups.leave(row).is_some() {
            self.set_body_group(row, None);
        }
        self.frames.forget(item);
        // It leaves its container, and what was inside it is free (DS-123).
        self.layout_forget(item);
        if self.shell.forget_edges_of(row) {
            let w = self.shell.placements.workspace[row as usize];
            self.damage_workspace(w);
            self.send_links(w);
        }
        // What it had the Stage draw around other items goes with it (render's DR-101).
        self.overlay_forget(item);
        if let Some(pid) = self.forget_pid(row) {
            ops.push(SceneOp::RemovePlacement(pid));
        }
    }
}
