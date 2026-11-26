//! The selection (design: `05al` §1–§3; DECISIONS.md DS-35): the elements the user selected, in
//! the order selected, kept by the Stage. Nothing about it reaches the elements themselves; Content
//! hears the list (`UiEvent::Selection`) for the edit panel.
//!
//! What is built — the smallest path to removing an element:
//! - **Edit mode:** a press that moves or resizes an element (its body or an edge, not one of its
//!   controls) selects it, unless it is selected already; a click on the canvas background (a
//!   press released within 4 px) clears the selection.
//! - **Both modes:** a `Ctrl` + right click selects the element under the pointer, or clears the
//!   selection over the background.
//! - **Normal mode:** a left press on the canvas clears the selection. A press on an element
//!   pinned to the screen does not: a toolbar's button acts on the selection.
//! - Starting a selection clears the keyboard focus (`05al` §1).
//! - With no keyboard focus, no capture and no modal (a field types its own keys): `Delete`, the
//!   default binding of `DELETE_SELECTION`, sends `UiEvent::DeleteRequest` with the selected items,
//!   for the delete dialog; `Escape` clears the selection. `ShellRequest::Command` runs the same
//!   command for a button or the palette.
//!
//! Not yet: groups and companions, the live rectangle, outlines in the marks stream, moving and
//! resizing the selection together, the 3D view.

use crate::host::Host;
use crate::input::bindings::CHORD_MODS;
use crate::input::gesture::{Gesture, Mode};
use crate::input::keyboard::KEY_ESCAPE;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row};
use crate::stage::Stage;
use lince_wire::screen::command;
use lince_wire::{ItemId, Keysym, Mods, UiEvent, WindowId, button};

/// Device px a press may travel and still be a click (`02e` §10.2).
pub const CLICK_PX: f64 = 4.0;

/// The accent colour of the selection's outlines and of the live rectangle (`05al` §1): opaque
/// blue, premultiplied RGBA8 as the wire writes it (R in the least significant byte).
#[allow(dead_code, reason = "read by render's encode of the marks stream (DS-49)")]
pub const OUTLINE_COLOUR: u32 = 0xFFFF_9A4C;

/// The selected rows, in the order selected, with a bit per row.
#[derive(Debug, Default)]
pub struct Selection {
    rows: Vec<Row>,
    bits: Vec<u64>,
}

impl Selection {
    /// The selected rows, in the order selected.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether `row` is selected: O(1).
    pub fn contains(&self, row: Row) -> bool {
        self.bits.get((row >> 6) as usize).is_some_and(|w| w & (1u64 << (row & 63)) != 0)
    }

    /// Replaces the selection with `rows` (duplicates kept once). Returns whether it changed.
    pub fn set(&mut self, rows: &[Row]) -> bool {
        let mut new: Vec<Row> = Vec::with_capacity(rows.len());
        for &r in rows {
            if !new.contains(&r) {
                new.push(r);
            }
        }
        if new == self.rows {
            return false;
        }
        for &r in &self.rows {
            if let Some(w) = self.bits.get_mut((r >> 6) as usize) {
                *w &= !(1u64 << (r & 63));
            }
        }
        for &r in &new {
            let w = (r >> 6) as usize;
            if self.bits.len() <= w {
                self.bits.resize(w + 1, 0);
            }
            self.bits[w] |= 1u64 << (r & 63);
        }
        self.rows = new;
        true
    }

    /// A row that went away leaves the selection. Returns whether it was in it.
    pub fn remove(&mut self, row: Row) -> bool {
        if !self.contains(row) {
            return false;
        }
        self.rows.retain(|&r| r != row);
        if let Some(w) = self.bits.get_mut((row >> 6) as usize) {
            *w &= !(1u64 << (row & 63));
        }
        true
    }
}

impl<H: Host> Stage<H> {
    /// The selected items, in the order selected: native items not hidden (the selected program
    /// windows are [`Stage::selected_windows`]).
    pub fn selection(&self) -> Vec<ItemId> {
        let pl = &self.shell.placements;
        self.seat
            .selection
            .rows()
            .iter()
            .filter(|&&r| (r as usize) < pl.flags.len() && !pl.hidden(r))
            .filter_map(|&r| match pl.content[r as usize] {
                ContentRef::Native(item) => Some(item),
                _ => None,
            })
            .collect()
    }

    /// The selected program windows, in the order selected: mapped ones (an unmapped window
    /// leaves the selection).
    pub fn selected_windows(&self) -> Vec<WindowId> {
        let pl = &self.shell.placements;
        self.seat
            .selection
            .rows()
            .iter()
            .filter(|&&r| (r as usize) < pl.flags.len() && !pl.hidden(r))
            .filter_map(|&r| match pl.content[r as usize] {
                ContentRef::Window(w) => Some(w),
                _ => None,
            })
            .collect()
    }

    /// Selects `rows`, replacing the selection; starting a selection clears the keyboard focus.
    /// Content hears the new list.
    pub(crate) fn select_rows(&mut self, rows: &[Row]) {
        if !rows.is_empty() {
            self.set_focus(Target::None, false);
        }
        if self.set_selected(rows) {
            self.selection_changed();
        }
    }

    /// Clears the selection; Content hears it.
    pub(crate) fn clear_selection(&mut self) {
        if self.set_selected(&[]) {
            self.selection_changed();
        }
    }

    /// A row that went away leaves the selection.
    pub(crate) fn unselect_row(&mut self, row: Row) {
        if self.seat.selection.contains(row) {
            let old = self.seat.selection.rows().to_vec();
            self.seat.selection.remove(row);
            self.outlines_changed(&old);
            self.selection_changed();
        }
    }

    /// Replaces the selection with `rows`, silently (Content is told by the caller, or once at the
    /// end of a live rectangle); the outlines follow. Returns whether it changed.
    pub(crate) fn set_selected(&mut self, rows: &[Row]) -> bool {
        let old = self.seat.selection.rows().to_vec();
        if !self.seat.selection.set(rows) {
            return false;
        }
        self.outlines_changed(&old);
        true
    }

    /// The selection changed from `old` (DS-49): each workspace a changed row belongs to outlines
    /// its selected rows anew (`MarksSrc::outlines`, its marks stream to re-encode), and each
    /// changed row's box is damaged (its outline lies inside it). O(changed + selection).
    fn outlines_changed(&mut self, old: &[Row]) {
        let mut changed: Vec<Row> = old.iter().copied().filter(|&r| !self.seat.selection.contains(r)).collect();
        changed.extend(self.seat.selection.rows().iter().copied().filter(|r| !old.contains(r)));
        let mut spaces: Vec<u8> = Vec::new();
        for &row in &changed {
            let Some(&ws) = self.shell.placements.workspace.get(row as usize) else {
                continue;
            };
            if !spaces.contains(&ws) {
                spaces.push(ws);
            }
            let h = self.shell.placements.half_ext[row as usize];
            self.damage_row(row, &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]));
        }
        for ws in spaces {
            let pl = &self.shell.placements;
            let rows: Vec<Row> = self.seat.selection.rows().iter().copied().filter(|&r| pl.workspace.get(r as usize) == Some(&ws)).collect();
            if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
                w.marks_src.outlines = rows;
                w.marks.dirty = true;
            }
        }
    }

    /// A selected row changed size: its outline is re-encoded (DS-49).
    pub(crate) fn selected_resized(&mut self, row: Row) {
        if self.seat.selection.contains(row)
            && let Some(&ws) = self.shell.placements.workspace.get(row as usize)
            && let Some(w) = self.shell.workspaces.get_mut(ws as usize)
        {
            w.marks.dirty = true;
        }
    }

    /// The live rectangle of view `view`'s workspace is `rect` (world x0, y0, x1, y1), or gone
    /// (DS-49): the marks stream re-encodes it, and the border it left and the one it has are
    /// damaged.
    pub(crate) fn set_live_rect(&mut self, view: u32, rect: Option<[f64; 4]>) {
        let Some(ws) = self.shell.views.get(view as usize).map(|v| v.workspace) else {
            return;
        };
        let Some(w) = self.shell.workspaces.get_mut(ws as usize) else {
            return;
        };
        let was = std::mem::replace(&mut w.marks_src.rect, rect);
        if was == rect {
            return;
        }
        w.marks.dirty = true;
        for r in [was, rect].into_iter().flatten() {
            self.damage_world_border(ws, r);
        }
    }

    pub(crate) fn selection_changed(&mut self) {
        let (items, windows) = (self.selection(), self.selected_windows());
        self.send_ui(UiEvent::Selection { items, windows });
    }

    /// `DELETE_SELECTION`: the selected items and program windows go to the delete dialog
    /// (`UiEvent::DeleteRequest`); nothing when none is selected.
    pub(crate) fn delete_selection(&mut self) {
        let (items, windows) = (self.selection(), self.selected_windows());
        if !items.is_empty() || !windows.is_empty() {
            self.send_ui(UiEvent::DeleteRequest { items, windows });
        }
    }

    /// Runs a Stage command (a binding, `ShellRequest::Command`). Returns whether the Stage runs
    /// it.
    pub(crate) fn run_command(&mut self, cmd: u32) -> bool {
        match cmd {
            command::DELETE_SELECTION => {
                self.delete_selection();
                true
            }
            _ => false,
        }
    }

    /// Binds a chord to a Stage command (`lince_wire::screen::command`), or unbinds it with
    /// `None`. By default `Delete` deletes the selection.
    pub fn set_binding(&mut self, mods: Mods, keysym: Keysym, cmd: Option<u32>) {
        self.seat.bindings.bind(crate::input::bindings::Chord::new(mods, keysym), cmd);
    }

    /// Step 4 of the key order (`05d` §6): whether the Stage's own bindings take the key. Only
    /// while nothing else would — no capture, no modal, no keyboard focus, no program's drag: a
    /// field types its own `Delete` and `Escape`. `Escape` clears a selection; a bound chord runs
    /// its command on the press, and its release is taken with it.
    pub(crate) fn bound_key(&mut self, keysym: Keysym, pressed: bool, mods: Mods) -> bool {
        // `Escape` during a live rectangle gives back the selection it replaced (`05al` §1).
        if keysym == KEY_ESCAPE && self.seat.select_before.is_some() {
            if pressed {
                self.cancel_live_rect();
            }
            return true;
        }
        if self.key_owner().is_some() || self.seat.router.focus() != Target::None || self.seat.program_drag {
            return false;
        }
        if keysym == KEY_ESCAPE && mods.0 & CHORD_MODS == 0 {
            if self.seat.selection.is_empty() {
                return false;
            }
            if pressed {
                self.clear_selection();
            }
            return true;
        }
        let Some(cmd) = self.seat.bindings.command(mods, keysym) else {
            return false;
        };
        if pressed {
            self.run_command(cmd);
        }
        true
    }

    /// What a press of `btn` that starts gesture `g` does to the selection, before the gesture
    /// starts: in edit mode a move or a resize selects its element (unless selected already); in
    /// normal mode a left press on the canvas clears it (one on an element pinned to the screen,
    /// `on_screen`, does not).
    pub(crate) fn press_selection(&mut self, g: Gesture, row: Option<Row>, on_screen: bool, btn: u32) {
        match self.seat.mode {
            Mode::Edit => {
                if btn == button::LEFT
                    && matches!(g, Gesture::Move | Gesture::Resize(_))
                    && let Some(row) = row
                    && !self.seat.selection.contains(row)
                {
                    self.select_rows(&[row]);
                }
            }
            Mode::Normal => {
                if btn == button::LEFT && !on_screen {
                    self.clear_selection();
                }
            }
        }
    }

    /// Whether a release at `pos` (device px) ends a click: within [`CLICK_PX`] of the press.
    pub(crate) fn released_as_click(&self, pos: [f64; 2]) -> bool {
        let p = self.seat.press_at;
        (pos[0] - p[0]).hypot(pos[1] - p[1]) < CLICK_PX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_keeps_its_order_and_answers_membership_in_constant_time() {
        let mut s = Selection::default();
        assert!(s.set(&[70, 3, 70, 9]));
        assert_eq!(s.rows(), &[70, 3, 9]);
        assert!(s.contains(70) && s.contains(3) && !s.contains(4) && !s.contains(1_000));
        assert!(!s.set(&[70, 3, 9]), "the same selection is no change");
        assert!(s.set(&[3]));
        assert!(!s.contains(70) && s.contains(3));
    }

    #[test]
    fn a_row_that_goes_away_leaves_the_selection() {
        let mut s = Selection::default();
        s.set(&[5, 6]);
        assert!(s.remove(5));
        assert!(!s.remove(5));
        assert_eq!(s.rows(), &[6]);
        assert!(!s.contains(5));
        assert!(s.set(&[]));
        assert!(s.is_empty() && !s.set(&[]));
    }
}
