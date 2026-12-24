use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use lince_scene::PlacementFlags;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Called {
    pub home: u8,
    pub pos: [f64; 3],
    pub before: Target,
}

#[derive(Debug, Default)]
pub(crate) struct Scratch {
    pub order: Vec<Row>,
    pub called: HashMap<Row, Called>,
}

impl Scratch {
    pub fn forget(&mut self, row: Row) {
        self.order.retain(|&r| r != row);
        self.called.remove(&row);
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn scratch_parked(&self, row: Row) -> bool {
        self.shell.tiling.bits(row) & PlacementFlags::SCRATCH != 0
            && !self.shell.scratch.called.contains_key(&row)
    }

    pub(crate) fn scratch_changed(&mut self, row: Row, on: bool) {
        if on {
            if !self.shell.scratch.order.contains(&row) {
                self.shell.scratch.order.push(row);
            }
            self.scratch_park(row);
        } else {
            self.scratch_home(row);
            self.shell.scratch.forget(row);
            if self.shell.tiling.bits(row) & PlacementFlags::MINIMISED == 0
                && !self.shell.tiling.tab_hidden.contains(&row)
            {
                self.show_row(row);
            }
        }
        self.scratch_tell();
    }

    pub(crate) fn scratch_tell(&mut self) {
        let items: Vec<lince_wire::Placed> = self
            .shell
            .scratch
            .order
            .iter()
            .filter_map(|&r| self.placed(r))
            .collect();
        self.send_ui(lince_wire::UiEvent::Scratch { items });
    }

    fn scratch_home(&mut self, row: Row) {
        let Some(c) = self.shell.scratch.called.remove(&row) else {
            return;
        };
        self.focus_away(row, c.before);
        if self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & pl_flags::REMOVED != 0)
        {
            return;
        }
        if self.shell.placements.workspace[row as usize] != c.home {
            self.move_row_to_workspace(row, c.home);
        }
        if self.is_screen_workspace(c.home) {
            self.place_pinned(row);
        } else {
            let p = self.shell.placements.resolved[row as usize].pos;
            if p != c.pos {
                self.move_row(row, c.pos[0], c.pos[1]);
                self.tile_owner_moved(row);
            }
        }
    }

    pub(crate) fn focus_away(&mut self, row: Row, to: Target) {
        if self.focus_row() != Some(row) {
            return;
        }
        let alive = match to {
            Target::None => true,
            Target::Native(item) => self
                .item_row(item)
                .is_some_and(|r| r != row && !self.shell.placements.hidden(r)),
            Target::Program(window) => self
                .window_row(window)
                .is_some_and(|r| r != row && !self.shell.placements.hidden(r)),
        };
        self.set_focus(if alive { to } else { Target::None }, false);
    }

    pub(crate) fn scratch_park(&mut self, row: Row) {
        let before = self.seat.before;
        self.scratch_home(row);
        self.focus_away(row, before);
        self.unselect_row(row);
        self.set_hidden(row, true);
    }

    pub(crate) fn scratch_moved(&mut self, row: Row) {
        let pos = self
            .shell
            .placements
            .resolved
            .get(row as usize)
            .map(|p| p.pos);
        if let (Some(c), Some(pos)) = (self.shell.scratch.called.get_mut(&row), pos) {
            c.pos = pos;
        }
    }

    pub(crate) fn scratch_show(&mut self, row: Row) {
        let (Some(to), Some(view)) = (self.target_of(row), self.canvas_view(self.seat.output))
        else {
            return;
        };
        let ws = self.shell.views[view as usize].workspace;
        let home = self.shell.placements.workspace[row as usize];
        let pos = self.shell.placements.resolved[row as usize].pos;
        let before = self.seat.router.focus();
        self.shell
            .scratch
            .called
            .entry(row)
            .or_insert(Called { home, pos, before });
        if self.is_screen_workspace(home) {
            let s = self.ensure_companion(ws);
            if home != s {
                self.move_row_to_workspace(row, s);
                self.place_pinned(row);
            }
        } else {
            if home != ws {
                self.move_row_to_workspace(row, ws);
            }
            if !self.is_spatial(view) {
                let cam = self.shell.views[view as usize].camera.centre;
                let off = self.follow_offset(view);
                self.move_row(row, cam[0] - off[0], cam[1] - off[1]);
                self.tile_owner_moved(row);
            }
        }
        self.shell.scratch.order.retain(|&r| r != row);
        self.shell.scratch.order.push(row);
        self.show_row(row);
        self.restack(row);
        self.set_focus(to, false);
    }

    pub(crate) fn scratch_call(&mut self) {
        let focus = self.focus_row();
        if let Some(row) = focus.filter(|r| self.shell.scratch.called.contains_key(r)) {
            self.scratch_park(row);
            return;
        }
        let Some(view) = self.canvas_view(self.seat.output) else {
            return;
        };
        let ws = self.shell.views[view as usize].workspace;
        let here = |w: u8| w == ws || self.screen_canvas(w) == Some(ws);
        let pl = &self.shell.placements;
        let shown = self.shell.scratch.order.iter().copied().find(|r| {
            self.shell.scratch.called.contains_key(r)
                && pl.workspace.get(*r as usize).is_some_and(|&w| here(w))
                && !pl.hidden(*r)
        });
        if let Some(row) = shown {
            if let Some(to) = self.target_of(row) {
                self.restack(row);
                self.set_focus(to, false);
            }
            return;
        }
        let next = self.shell.scratch.order.iter().copied().find(|&r| {
            self.scratch_parked(r)
                && pl
                    .flags
                    .get(r as usize)
                    .is_some_and(|f| f & pl_flags::REMOVED == 0)
        });
        if let Some(row) = next {
            self.scratch_show(row);
        }
    }
}
