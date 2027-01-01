use crate::host::Host;
use crate::input::gesture::edges;
use crate::shell::placements::Row;
use crate::stage::Stage;
use crate::stage::input::{Grab, ProgramEv};
use lince_scene::PlacementFlags;
use lince_wire::WindowId;
use lince_wire::screen::ScreenPin;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ParentRec {
    window: WindowId,
    parent: WindowId,
    last: [f64; 2],
    ws: u8,
    hid: bool,
}

const DEPTH: usize = 32;

impl<H: Host> Stage<H> {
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
        let bits = self.shell.tiling.bits(row);
        if bits & PlacementFlags::FLOATING == 0 {
            self.apply_scene_flags(row, bits | PlacementFlags::FLOATING, false);
        }
        let pl = &self.shell.placements;
        let (pp, pws) = (pl.resolved[prow as usize].pos, pl.workspace[prow as usize]);
        self.screen.parents.push(ParentRec {
            window,
            parent,
            last: [pp[0], pp[1]],
            ws: pws,
            hid: false,
        });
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

    pub fn window_parent(&self, window: WindowId) -> Option<WindowId> {
        self.screen
            .parents
            .iter()
            .find(|p| p.window == window)
            .map(|p| p.parent)
    }

    fn parent_let_go(&mut self, rec: ParentRec) {
        if rec.hid
            && let Some(row) = self.window_row(rec.window)
        {
            self.set_hidden(row, false);
        }
    }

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
            if self.window_row(rec.parent) != Some(row) || rec.ws != ws || rec.last != [p[0], p[1]]
            {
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
            self.move_row(child, c[0] + d[0], c[1] + d[1]);
        }
    }

    pub(crate) fn window_children_tick(&mut self) {
        if self.screen.parents.is_empty() {
            return;
        }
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

    fn place_window_child(&mut self, k: usize) -> Option<bool> {
        let rec = self.screen.parents[k];
        let row = self.window_row(rec.window)?;
        let prow = self.window_row(rec.parent)?;
        let mut changed = false;
        let parent_hidden = self.shell.placements.hidden(prow);
        if parent_hidden {
            if !rec.hid && !self.shell.placements.hidden(row) {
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
        let pp = [
            pl.resolved[prow as usize].pos[0],
            pl.resolved[prow as usize].pos[1],
        ];
        let cp = [
            pl.resolved[row as usize].pos[0],
            pl.resolved[row as usize].pos[1],
        ];
        let wanted = [pp[0] + cp[0] - rec.last[0], pp[1] + cp[1] - rec.last[1]];
        let grabbed = self.child_grabbed(row);
        if pws != cws {
            let (pscreen, cscreen) = (self.is_screen_workspace(pws), self.is_screen_workspace(cws));
            if pscreen {
                if !cscreen {
                    self.pin_row(row, Some(ScreenPin::at([0.0, 0.0])));
                }
                if self.shell.placements.workspace[row as usize] != pws {
                    self.move_row_to_workspace(row, pws);
                }
                let c = self.inside_usable(row, if cscreen { wanted } else { pp });
                self.pin_child_at(row, c);
            } else {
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

    fn move_child(&mut self, row: Row, c: [f64; 2]) {
        let p = self.shell.placements.resolved[row as usize].pos;
        if p[0] != c[0] || p[1] != c[1] {
            self.move_row(row, c[0], c[1]);
        }
    }

    fn pin_child_at(&mut self, row: Row, c: [f64; 2]) {
        self.move_child(row, c);
        let _ = self.pinned_moved(row);
    }

    fn inside_usable(&self, row: Row, c: [f64; 2]) -> [f64; 2] {
        let pl = &self.shell.placements;
        let ws = pl.workspace[row as usize];
        if !self.is_screen_workspace(ws) {
            return c;
        }
        let Some(a) = self
            .output_of_workspace(ws)
            .and_then(|o| self.screen_rect(o, lince_wire::screen::CoverRect::Usable))
        else {
            return c;
        };
        let h = pl.half_ext[row as usize];
        let fit = |v: f64, lo: f32, len: f32, half: f32| {
            let (lo, hi) = (f64::from(lo + half), f64::from(lo + len - half));
            v.clamp(lo.min(hi), lo.max(hi))
        };
        [fit(c[0], a[0], a[2], h[0]), fit(c[1], a[1], a[3], h[1])]
    }

    fn child_grabbed(&self, row: Row) -> bool {
        let seat = &self.seat;
        matches!(seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
            || seat.moving.iter().any(|m| m.0 == row)
            || seat.resizing.iter().any(|m| m.0 == row)
    }

    fn asked_view(&self, row: Row) -> Option<u32> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        self.outputs
            .get(self.seat.output)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| {
                self.shell.views[v as usize].workspace == ws
                    && !self.shell.views[v as usize].preview
            })
    }

    fn take_program_press(&mut self, window: WindowId) -> Option<(Row, u32, [f64; 2])> {
        let Grab::Program { window: held, .. } = self.seat.grab else {
            return None;
        };
        let row = self.window_row(window).filter(|_| held == window)?;
        if self.shell.tiling.bits(row) & (PlacementFlags::FULLSCREEN | PlacementFlags::MAXIMISED)
            != 0
            || self.row_pin(row).is_some()
            || self.seat.constraints.contains_key(&window)
        {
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
        self.begin_placement_drag(row);
        self.seat.react(true);
        Some((row, view, world))
    }

    pub fn program_move(&mut self, window: WindowId) -> bool {
        let Some((row, view, world)) = self.take_program_press(window) else {
            self.counters.requests_ignored += 1;
            return false;
        };
        let p = self.shell.placements.resolved[row as usize].pos;
        self.seat.grab = Grab::Move {
            row,
            view,
            offset: [world[0] - p[0], world[1] - p[1]],
            start: [p[0], p[1]],
        };
        true
    }

    pub fn program_resize(
        &mut self,
        window: WindowId,
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    ) -> bool {
        let e = (u8::from(left) * edges::LEFT)
            | (u8::from(right) * edges::RIGHT)
            | (u8::from(top) * edges::TOP)
            | (u8::from(bottom) * edges::BOTTOM);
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
        self.seat.grab = Grab::Resize {
            row,
            view,
            edges: e,
            start: world,
            size: [2.0 * h[0], 2.0 * h[1]],
            pos: [p[0], p[1]],
        };
        self.window_states_changed(row);
        true
    }

    pub fn program_maximise(&mut self, window: WindowId, on: bool) -> bool {
        self.program_flag(window, PlacementFlags::MAXIMISED, on)
    }

    pub fn program_fullscreen(&mut self, window: WindowId, on: bool) -> bool {
        self.program_flag(window, PlacementFlags::FULLSCREEN, on)
    }

    pub fn program_minimise(&mut self, window: WindowId) -> bool {
        self.program_flag(window, PlacementFlags::MINIMISED, true)
    }

    pub fn asked_command(&mut self, command: u32) -> Option<bool> {
        if lince_wire::screen::command::camera_bit(command).is_some() {
            self.counters.requests_ignored += 1;
            return None;
        }
        if self.run_command(command) {
            return Some(true);
        }
        let seq = self.next_input_seq();
        self.send_ui(lince_wire::UiEvent::Command {
            seq,
            item: None,
            command,
        });
        Some(false)
    }

    pub fn asked_command_busy(&self) -> bool {
        self.seat.grab != Grab::None
            || self.seat.program_drag
            || self.active_mode() == crate::input::gesture::Mode::Edit
    }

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
