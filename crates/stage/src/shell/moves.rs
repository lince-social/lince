use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use lince_scene::{Pid, WorldPos};
use lince_wire::screen::command;
use lince_wire::{ItemId, UiEvent, WindowId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Item(ItemId),
    Window(WindowId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovedPlacement {
    pub what: Moved,
    pub pid: Option<Pid>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceMove {
    pub command: u32,
    pub to: u8,
    pub to_pid: Option<Pid>,
    pub placements: Vec<MovedPlacement>,
    pub landing: Option<PortalLanding>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalLanding {
    pub from: u8,
    pub position: WorldPos,
}

impl<H: Host> Stage<H> {
    pub(crate) fn move_command(&mut self, cmd: u32) -> bool {
        let k = cmd.wrapping_sub(command::MOVE_TO_WORKSPACE);
        if k >= 256 {
            return false;
        }
        let refuse = |s: &mut Self, reason: &str| {
            s.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: reason.into(),
            })
        };
        let Some(to) = self.shell.switching.order.get(k as usize).copied() else {
            refuse(
                self,
                &format!("There is no workspace {} to move to.", k + 1),
            );
            return true;
        };
        let mut rows: Vec<Row> = self.seat.selection.rows().to_vec();
        if rows.is_empty() {
            match self.seat.router.focus() {
                Target::Native(item) => rows.extend(self.item_row(item)),
                Target::Program(window) => rows.extend(self.window_row(window)),
                Target::None => {}
            }
        }
        self.ask_workspace_move(cmd, to, rows, &format!("Already in workspace {}.", k + 1));
        true
    }

    pub fn ask_window_move(&mut self, cmd: u32, window: WindowId, to: u8) -> bool {
        if to as usize >= self.shell.workspaces.len() || self.is_screen_workspace(to) {
            self.counters.requests_ignored += 1;
            return false;
        }
        let rows: Vec<Row> = self.window_row(window).into_iter().collect();
        self.ask_workspace_move(cmd, to, rows, "The window is in that workspace already.")
    }

    pub(crate) fn ask_workspace_move(
        &mut self,
        cmd: u32,
        to: u8,
        mut rows: Vec<Row>,
        there: &str,
    ) -> bool {
        let refuse = |s: &mut Self, reason: &str| {
            s.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: reason.into(),
            })
        };
        let pl = &self.shell.placements;
        rows.retain(|&r| {
            !self.workspace_control(r)
                && pl
                    .flags
                    .get(r as usize)
                    .is_some_and(|f| f & pl_flags::REMOVED == 0)
        });
        if rows.is_empty() {
            refuse(self, "Select an item to move it to another workspace.");
            return false;
        }
        if rows.iter().any(|&r| self.is_graph_card(r)) {
            refuse(self, "A card of a graph stays with its owner.");
            return false;
        }
        let canvas_of = |s: &Self, r: Row| {
            let w = s.shell.placements.workspace[r as usize];
            s.screen_canvas(w).unwrap_or(w)
        };
        rows.retain(|&r| canvas_of(self, r) != to);
        if rows.is_empty() {
            refuse(self, there);
            return false;
        }
        let pl = &self.shell.placements;
        rows.sort_by_key(|&r| (pl.workspace[r as usize], pl.z_rank[r as usize]));
        let placements = rows
            .iter()
            .filter_map(|&r| {
                let what = match pl.content.get(r as usize)? {
                    ContentRef::Native(i) => Moved::Item(*i),
                    ContentRef::Window(w) => Moved::Window(*w),
                    ContentRef::None => return None,
                };
                Some(MovedPlacement {
                    what,
                    pid: self.saved.pid(r),
                })
            })
            .collect();
        let to_pid = self.saved.ws_pid(to);
        self.shell.moves.push(WorkspaceMove {
            command: cmd,
            to,
            to_pid,
            placements,
            landing: None,
        });
        true
    }

    pub(crate) fn ask_portal_move(&mut self, row: Row, to: u8, position: WorldPos) {
        let from = self.shell.placements.workspace[row as usize];
        if self.ask_workspace_move(0, to, vec![row], "Already in that workspace.")
            && let Some(workspace_move) = self.shell.moves.last_mut()
        {
            workspace_move.landing = Some(PortalLanding { from, position });
        }
    }

    pub fn portal_move_current(&self, m: &WorkspaceMove) -> bool {
        let Some(landing) = m.landing else {
            return true;
        };
        self.saved.ws_pid(m.to) == m.to_pid
            && m.placements.iter().all(|p| {
                let Moved::Item(item) = p.what else {
                    return false;
                };
                self.item_row(item).is_some_and(|row| {
                    self.saved.pid(row) == p.pid
                        && self.shell.placements.workspace[row as usize] == landing.from
                        && self.shell.placements.flags[row as usize] & pl_flags::REMOVED == 0
                })
            })
    }

    pub fn take_workspace_moves(&mut self) -> Vec<WorkspaceMove> {
        std::mem::take(&mut self.shell.moves)
    }

    pub fn refuse_command(&mut self, command: u32, reason: &str) {
        self.send_ui(UiEvent::CommandRefused {
            command,
            reason: reason.into(),
        });
    }

    pub fn carry_out_workspace_move(&mut self, m: &WorkspaceMove) {
        if (m.to as usize) >= self.shell.workspaces.len() || self.is_screen_workspace(m.to) {
            self.counters.requests_ignored += 1;
            return;
        }
        for p in &m.placements {
            let row = match p.what {
                Moved::Item(i) => self.item_row(i),
                Moved::Window(w) => self.window_row(w),
            };
            let Some(row) = row.filter(|&r| {
                self.shell
                    .placements
                    .flags
                    .get(r as usize)
                    .is_some_and(|f| f & pl_flags::REMOVED == 0)
            }) else {
                continue;
            };
            let pinned = self.is_screen_workspace(self.shell.placements.workspace[row as usize]);
            let dest = if pinned {
                self.ensure_companion(m.to)
            } else {
                m.to
            };
            if self.shell.placements.workspace[row as usize] == dest {
                continue;
            }
            self.move_row_to_workspace(row, dest);
            if pinned {
                self.place_pinned(row);
            } else if let Some(landing) = m.landing {
                let [x, y, _] = landing.position.units_from([0; 3]);
                self.move_row(row, x, y);
            }
            self.restack(row);
        }
        self.unshown_focus_and_selection();
        self.screen_unshown();
    }
}
