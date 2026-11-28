//! What a program asks about its own window, carried here by the glue (DS-96).
//!
//! - **A parent** (`xdg_toplevel.set_parent`, X11's `WM_TRANSIENT_FOR`): a dialog belongs to the
//!   window it was opened from. It is placed over its parent when the relation is first told,
//!   then it stays above it, moves as far as it moves, goes to the workspace and the screen layer
//!   its parent goes to (a fullscreen or maximised parent is pinned to the screen: its dialog is
//!   pinned over it, in its layer), and is hidden while its parent is. The user may still drag
//!   the dialog: it keeps where it was dropped against its parent.
//! - **A move or a resize by the pointer** (`xdg_toplevel.move` and `.resize`, X11's
//!   `_NET_WM_MOVERESIZE`): the press the program holds becomes the Stage's own move or resize
//!   grab, as the user's gesture in edit mode would be, saved and tiled by the same code.
//! - **Maximise and minimise** (`set_maximized`, `unset_maximized`, `set_minimized`, X11's
//!   `_NET_WM_STATE` and `WM_CHANGE_STATE`): the flags the user's commands toggle.
//!
//! Cost: one emptiness test per turn and per window move while no window has a parent; with
//! dialogs open, a few comparisons each per turn. Nothing here draws.

use crate::host::Host;
use crate::input::gesture::edges;
use crate::shell::placements::Row;
use crate::stage::Stage;
use crate::stage::input::{Grab, ProgramEv};
use lince_scene::PlacementFlags;
use lince_wire::WindowId;
use lince_wire::screen::ScreenPin;

/// A window that belongs to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ParentRec {
    window: WindowId,
    parent: WindowId,
    /// The parent's centre the window was last placed against, in the parent's workspace.
    last: [f64; 2],
    /// The parent's workspace then.
    ws: u8,
    /// Hidden because its parent is: shown again with it.
    hid: bool,
}

/// How deep a chain of parents is followed (a dialog's dialog's dialog…), as the old desktop did.
const DEPTH: usize = 32;

impl<H: Host> Stage<H> {
    /// Program window `window` belongs to `parent` (a dialog and the window it was opened from),
    /// or to none. Told once both are mapped; a window's unmapping ends the relations it is in. A
    /// parent that is the window itself, or one of its own descendants, is refused. The first time
    /// it is told, the window is put over its parent's centre, inside the usable rectangle when
    /// its parent is pinned to the screen.
    pub fn set_window_parent(&mut self, window: WindowId, parent: Option<WindowId>) {
        let had = self.screen.parents.iter().position(|p| p.window == window);
        let Some(parent) = parent else {
            if let Some(k) = had {
                let rec = self.screen.parents.remove(k);
                self.parent_let_go(rec);
            }
            return;
        };
        if had.is_some_and(|k| self.screen.parents[k].parent == parent) {
            return;
        }
        let (Some(row), Some(prow)) = (self.window_row(window), self.window_row(parent)) else {
            self.counters.requests_ignored += 1;
            return;
        };
        // No cycles: the parent's own chain must not reach the window.
        let mut up = parent;
        for _ in 0..DEPTH {
            if up == window {
                self.counters.requests_ignored += 1;
                return;
            }
            match self.screen.parents.iter().find(|p| p.window == up) {
                Some(p) => up = p.parent,
                None => break,
            }
        }
        if let Some(k) = had {
            let rec = self.screen.parents.remove(k);
            self.parent_let_go(rec);
        }
        // A dialog floats: it never takes a tile of its own (as its flags from the scene would).
        let bits = self.shell.tiling.bits(row);
        if bits & PlacementFlags::FLOATING == 0 {
            self.apply_scene_flags(row, bits | PlacementFlags::FLOATING, false);
        }
        let pl = &self.shell.placements;
        let (pp, pws) = (pl.resolved[prow as usize].pos, pl.workspace[prow as usize]);
        // Over its parent: the same workspace and layer first, then its centre on the parent's.
        self.screen.parents.push(ParentRec { window, parent, last: [pp[0], pp[1]], ws: pws, hid: false });
        let k = self.screen.parents.len() - 1;
        let _ = self.place_window_child(k);
        if let (Some(row), Some(prow)) = (self.window_row(window), self.window_row(parent)) {
            let pl = &self.shell.placements;
            let ws = pl.workspace[row as usize];
            if ws == pl.workspace[prow as usize] && !pl.hidden(prow) {
                let c = self.inside_usable(row, [pp[0], pp[1]]);
                if self.is_screen_workspace(ws) {
                    self.pin_child_at(row, c);
                } else {
                    self.move_child(row, c);
                }
            }
        }
    }

    /// The parent of program window `window`, as last told.
    pub fn window_parent(&self, window: WindowId) -> Option<WindowId> {
        self.screen.parents.iter().find(|p| p.window == window).map(|p| p.parent)
    }

    /// A relation ended while its window stays: what it was given because of its parent goes — it
    /// is shown again if it was hidden with it.
    fn parent_let_go(&mut self, rec: ParentRec) {
        if rec.hid
            && let Some(row) = self.window_row(rec.window)
        {
            self.set_hidden(row, false);
        }
    }

    /// Window `window` unmapped (`input_window_unmapped`): it has no parent any more, and the
    /// windows that belonged to it belong to none.
    pub(crate) fn window_parents_unmapped(&mut self, window: WindowId) {
        if self.screen.parents.is_empty() {
            return;
        }
        let mut k = 0;
        while k < self.screen.parents.len() {
            let p = self.screen.parents[k];
            if p.window == window {
                self.screen.parents.remove(k);
            } else if p.parent == window {
                self.screen.parents.remove(k);
                self.parent_let_go(p);
            } else {
                k += 1;
            }
        }
    }

    /// Window row `row` is about to move to centre (`x`, `y`) (`move_row`): the windows that
    /// belong to it in its workspace move as far, at once, so a dialog never trails its parent
    /// during a drag. One emptiness test while no window has a parent.
    pub(crate) fn window_children_follow(&mut self, row: Row, x: f64, y: f64) {
        if self.screen.parents.is_empty() {
            return;
        }
        let pl = &self.shell.placements;
        let (p, ws) = (pl.resolved[row as usize].pos, pl.workspace[row as usize]);
        let d = [x - p[0], y - p[1]];
        if d == [0.0, 0.0] {
            return;
        }
        for k in 0..self.screen.parents.len() {
            let rec = self.screen.parents[k];
            if self.window_row(rec.parent) != Some(row) || rec.ws != ws || rec.last != [p[0], p[1]] {
                // Not this row's, or not placed against where it is yet: the turn's pass does it.
                continue;
            }
            self.screen.parents[k].last = [x, y];
            let Some(child) = self.window_row(rec.window) else {
                continue;
            };
            let pl = &self.shell.placements;
            if rec.hid || pl.workspace[child as usize] != ws || self.child_grabbed(child) {
                continue;
            }
            let c = pl.resolved[child as usize].pos;
            // Its own children follow it through the same call.
            self.move_row(child, c[0] + d[0], c[1] + d[1]);
        }
    }

    /// Once per turn (`input_tick`): every window that has a parent is where the relation puts it
    /// — its parent's workspace, screen or canvas, layer, above it, hidden with it, and as far
    /// from it as before whatever moved the parent (a tile's new slot, an undo, a workspace
    /// move). Nothing while no window has a parent.
    pub(crate) fn window_children_tick(&mut self) {
        if self.screen.parents.is_empty() {
            return;
        }
        // A parent before its children's children: a few passes settle a chain.
        for _ in 0..4 {
            let mut changed = false;
            let mut k = 0;
            while k < self.screen.parents.len() {
                match self.place_window_child(k) {
                    Some(c) => {
                        changed |= c;
                        k += 1;
                    }
                    None => {
                        let rec = self.screen.parents.remove(k);
                        self.parent_let_go(rec);
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Places the window of relation `k` against its parent. `None`: the relation is to be dropped
    /// (one of the two is gone); else whether anything changed.
    fn place_window_child(&mut self, k: usize) -> Option<bool> {
        let rec = self.screen.parents[k];
        let row = self.window_row(rec.window)?;
        let prow = self.window_row(rec.parent)?;
        let mut changed = false;
        // Hidden with its parent (a minimised window's dialogs go with it), shown again with it.
        let parent_hidden = self.shell.placements.hidden(prow);
        if parent_hidden {
            if !rec.hid && !self.shell.placements.hidden(row) {
                // The keyboard does not stay on what is no longer shown (as `MINIMISE` does).
                let before = self.seat.before;
                self.focus_away(row, before);
                self.set_hidden(row, true);
                self.screen.parents[k].hid = true;
                changed = true;
            }
            return Some(changed);
        }
        if rec.hid {
            self.set_hidden(row, false);
            self.screen.parents[k].hid = false;
            changed = true;
        }
        let pl = &self.shell.placements;
        let (pws, cws) = (pl.workspace[prow as usize], pl.workspace[row as usize]);
        let pp = [pl.resolved[prow as usize].pos[0], pl.resolved[prow as usize].pos[1]];
        let cp = [pl.resolved[row as usize].pos[0], pl.resolved[row as usize].pos[1]];
        // As far from its parent as it was, in the parent's space.
        let wanted = [pp[0] + cp[0] - rec.last[0], pp[1] + cp[1] - rec.last[1]];
        let grabbed = self.child_grabbed(row);
        if pws != cws {
            let (pscreen, cscreen) = (self.is_screen_workspace(pws), self.is_screen_workspace(cws));
            if pscreen {
                // The parent is pinned to the screen (fullscreen, maximised): its dialog is pinned
                // over it, inside the usable rectangle.
                if !cscreen {
                    self.pin_row(row, Some(ScreenPin::at([0.0, 0.0])));
                }
                if self.shell.placements.workspace[row as usize] != pws {
                    self.move_row_to_workspace(row, pws);
                }
                // From the canvas its distance means nothing on the screen: centred on the parent.
                let c = self.inside_usable(row, if cscreen { wanted } else { pp });
                self.pin_child_at(row, c);
            } else {
                // Back on a canvas with its parent, or to its parent's other workspace.
                if cscreen {
                    self.pin_row(row, None);
                }
                if self.shell.placements.workspace[row as usize] != pws {
                    self.move_row_to_workspace(row, pws);
                }
                self.move_child(row, if cscreen { pp } else { wanted });
            }
            self.place_at_layer(row, self.row_layer(prow));
            self.screen.parents[k].last = pp;
            self.screen.parents[k].ws = pws;
            return Some(true);
        }
        // Its parent's layer, and above its parent in it.
        let layer = self.row_layer(prow);
        if self.row_layer(row) != layer {
            self.place_at_layer(row, layer);
            changed = true;
        }
        let pl = &self.shell.placements;
        if pl.z_rank[row as usize] < pl.z_rank[prow as usize] {
            self.restack(row);
            changed = true;
        }
        // The parent moved by something that did not carry it (`window_children_follow` did not
        // see it): as far.
        if pp != rec.last {
            self.screen.parents[k].last = pp;
            self.screen.parents[k].ws = pws;
            if !grabbed {
                if self.is_screen_workspace(pws) {
                    let c = self.inside_usable(row, wanted);
                    self.pin_child_at(row, c);
                } else {
                    self.move_child(row, wanted);
                }
                changed = true;
            }
        }
        Some(changed)
    }

    /// Moves a window that has a parent so its centre is at `c`, when it is not there.
    fn move_child(&mut self, row: Row, c: [f64; 2]) {
        let p = self.shell.placements.resolved[row as usize].pos;
        if p[0] != c[0] || p[1] != c[1] {
            self.move_row(row, c[0], c[1]);
        }
    }

    /// A window pinned to the screen with its parent is put at centre `c` (logical px of its
    /// screen), and its pin takes that place, so a resize of the output keeps it.
    fn pin_child_at(&mut self, row: Row, c: [f64; 2]) {
        self.move_child(row, c);
        // The pin takes where it is, as after a drag of a pinned element.
        let _ = self.pinned_moved(row);
    }

    /// Centre `c` for row `row`, moved so its box lies inside the usable rectangle of the output
    /// that shows its workspace when that is a screen; unchanged on a canvas (a free canvas has no
    /// edge to keep a dialog inside).
    fn inside_usable(&self, row: Row, c: [f64; 2]) -> [f64; 2] {
        let pl = &self.shell.placements;
        let ws = pl.workspace[row as usize];
        if !self.is_screen_workspace(ws) {
            return c;
        }
        let Some(a) = self.output_of_workspace(ws).and_then(|o| self.screen_rect(o, lince_wire::screen::CoverRect::Usable)) else {
            return c;
        };
        let h = pl.half_ext[row as usize];
        let fit = |v: f64, lo: f32, len: f32, half: f32| {
            let (lo, hi) = (f64::from(lo + half), f64::from(lo + len - half));
            v.clamp(lo.min(hi), lo.max(hi))
        };
        [fit(c[0], a[0], a[2], h[0]), fit(c[1], a[1], a[3], h[1])]
    }

    /// Whether the pointer moves or resizes row `row` now, as the grabbed row or a companion: its
    /// own drag is not fought.
    fn child_grabbed(&self, row: Row) -> bool {
        let seat = &self.seat;
        matches!(seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row) || seat.moving.iter().any(|m| m.0 == row) || seat.resizing.iter().any(|m| m.0 == row)
    }

    // ── a program's own move, resize, maximise, minimise ─────────────────────────────────────

    /// The topmost view of the pointer's output that shows `row`'s workspace (not a preview).
    fn asked_view(&self, row: Row) -> Option<u32> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        self.outputs.get(self.seat.output)?.views.iter().rev().copied().find(|&v| self.shell.views[v as usize].workspace == ws && !self.shell.views[v as usize].preview)
    }

    /// The press program window `window` holds becomes the Stage's own gesture: the program no
    /// longer has the pointer (`ProgramEv::Leave`; the glue ends its implicit grab). `None` when
    /// the window does not hold a press, fills the screen or work rectangle (fullscreen,
    /// maximised: nothing to move), or shows in no view of the pointer's output.
    fn take_program_press(&mut self, window: WindowId) -> Option<(Row, u32, [f64; 2])> {
        let Grab::Program { window: held, .. } = self.seat.grab else {
            return None;
        };
        let row = self.window_row(window).filter(|_| held == window)?;
        if self.shell.tiling.bits(row) & (PlacementFlags::FULLSCREEN | PlacementFlags::MAXIMISED) != 0 || self.row_pin(row).is_some() || self.seat.constraints.contains_key(&window) {
            return None;
        }
        let view = self.asked_view(row)?;
        let world = self.view_point(view, self.seat.pos);
        self.tell_program(window, ProgramEv::Leave {});
        self.seat.pointer_focus = None;
        self.seat.ptr_cache = None;
        self.seat.hover_tested = None;
        self.seat.moving.clear();
        self.seat.resizing.clear();
        self.seat.reacted = true;
        Some((row, view, world))
    }

    /// A program asked for its window to be moved by the pointer, while it holds the press that
    /// started it (a client-side title bar dragged): the window follows the pointer until the
    /// release, as under the user's own move gesture — saved once, a tile dropped among the
    /// columns, its dialogs with it. Returns whether the move began.
    pub fn program_move(&mut self, window: WindowId) -> bool {
        let Some((row, view, world)) = self.take_program_press(window) else {
            self.counters.requests_ignored += 1;
            return false;
        };
        let p = self.shell.placements.resolved[row as usize].pos;
        self.seat.grab = Grab::Move { row, view, offset: [world[0] - p[0], world[1] - p[1]], start: [p[0], p[1]] };
        true
    }

    /// A program asked for its window to be resized by the pointer from the named edges
    /// (`left`, `right`, `top`, `bottom`), while it holds the press (a client-side border
    /// dragged): the Stage's resize grab, which asks the program for each size (DS-91). Returns
    /// whether the resize began.
    pub fn program_resize(&mut self, window: WindowId, left: bool, right: bool, top: bool, bottom: bool) -> bool {
        let e = u8::from(left) * edges::LEFT | u8::from(right) * edges::RIGHT | u8::from(top) * edges::TOP | u8::from(bottom) * edges::BOTTOM;
        // Opposite edges, or none, name no direction.
        if e == 0 || (left && right) || (top && bottom) {
            self.counters.requests_ignored += 1;
            return false;
        }
        let Some((row, view, world)) = self.take_program_press(window) else {
            self.counters.requests_ignored += 1;
            return false;
        };
        let h = self.shell.placements.half_ext[row as usize];
        let p = self.shell.placements.resolved[row as usize].pos;
        self.seat.grab = Grab::Resize { row, view, edges: e, start: world, size: [2.0 * h[0], 2.0 * h[1]], pos: [p[0], p[1]] };
        // Its program hears it is being resized (DS-91).
        self.window_states_changed(row);
        true
    }

    /// A program asked for its window to be maximised or not: the flag `TOGGLE_MAXIMISED` toggles,
    /// saved as the user's own. Returns whether its flags changed (its program then hears its new
    /// states and size; when not, the glue answers the request with what the window has).
    pub fn program_maximise(&mut self, window: WindowId, on: bool) -> bool {
        self.program_flag(window, PlacementFlags::MAXIMISED, on)
    }

    /// A program asked for its window to be minimised: hidden, the keyboard back to what had it
    /// before, as `MINIMISE` does.
    pub fn program_minimise(&mut self, window: WindowId) -> bool {
        self.program_flag(window, PlacementFlags::MINIMISED, true)
    }

    // ── commands asked from outside the keyboard (desktop automation) ────────────────────────

    /// A command asked by something other than a key or the palette — desktop automation, through
    /// the glue. The Stage runs its own as a binding would; any other is Content's, delivered as a
    /// bound chord's is (DS-56: the Program's commands, Overview, the palette). The held camera
    /// commands and the pointer chords mean nothing run once: refused. Returns whether the Stage
    /// ran it itself (`Some(true)`), handed it to Content (`Some(false)`), or refused it.
    pub fn asked_command(&mut self, command: u32) -> Option<bool> {
        use lince_wire::screen::command as c;
        if c::camera_bit(command).is_some() || matches!(command, c::POINTER_MOVE | c::POINTER_RESIZE) {
            self.counters.requests_ignored += 1;
            return None;
        }
        if self.run_command(command) {
            return Some(true);
        }
        let seq = self.next_input_seq();
        self.send_ui(lince_wire::UiEvent::Command { seq, item: None, command });
        Some(false)
    }

    /// Whether the user's hands are on the desktop in a way a command from outside would cut
    /// across: a press held (a drag, a move, a resize, a program's own drag), or edit mode.
    pub fn asked_command_busy(&self) -> bool {
        self.seat.grab != Grab::None || self.seat.program_drag || self.seat.mode == crate::input::gesture::Mode::Edit
    }

    /// The canvas workspaces in the user's order (`set_workspace_order`), as the workspace
    /// commands count them.
    pub fn canvas_workspaces(&self) -> &[u8] {
        &self.shell.switching.order
    }

    fn program_flag(&mut self, window: WindowId, flag: u32, on: bool) -> bool {
        let Some(row) = self.window_row(window) else {
            self.counters.requests_ignored += 1;
            return false;
        };
        let old = self.shell.tiling.bits(row);
        let new = if on { old | flag } else { old & !flag };
        if new == old {
            return false;
        }
        self.user_flags(row, new);
        true
    }
}
