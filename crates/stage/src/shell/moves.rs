use crate::host::Host;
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
    pub(crate) fn move_targets(&self) -> Vec<Row> {
        self.acted_row()
            .map_or_else(|| self.active_selection().to_vec(), |row| vec![row])
    }

    pub(crate) fn move_command(&mut self, cmd: u32) -> bool {
        let k = cmd.wrapping_sub(command::MOVE_TO_WORKSPACE);
        if k >= 256 {
            return false;
        }
        let Some(to) = self.shell.switching.order.get(k as usize).copied() else {
            return true;
        };
        if self.ask_workspace_move(cmd, to, &self.move_targets())
            && let Some(output) = self.output_of_workspace(to)
        {
            self.activate_output(output);
        }
        true
    }

    pub fn ask_window_move(&mut self, cmd: u32, window: WindowId, to: u8) -> bool {
        if to as usize >= self.shell.workspaces.len() || self.is_screen_workspace(to) {
            self.counters.requests_ignored += 1;
            return false;
        }
        self.window_row(window)
            .is_some_and(|row| self.ask_workspace_move(cmd, to, &[row]))
    }

    pub(crate) fn ask_workspace_move(&mut self, cmd: u32, to: u8, rows: &[Row]) -> bool {
        let rows = self.shell.groups.expand(rows, |_| true);
        self.queue_workspace_move(cmd, to, rows, None)
    }

    fn queue_workspace_move(
        &mut self,
        cmd: u32,
        to: u8,
        mut rows: Vec<Row>,
        landing: Option<PortalLanding>,
    ) -> bool {
        let pl = &self.shell.placements;
        rows.retain(|&r| {
            pl.flags
                .get(r as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
        });
        if rows
            .iter()
            .any(|&r| self.workspace_control(r) || self.is_graph_card(r))
        {
            return false;
        }
        rows.retain(|&r| self.row_workspace(r) != to);
        if rows.is_empty() {
            return false;
        }
        rows.sort_by_key(|&r| (self.row_workspace(r), pl.z_rank[r as usize]));
        if let Some(row) = self.focus_row().filter(|row| rows.contains(row)) {
            self.shell.focus.follow_transfer = Some((row, to));
        }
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
            landing,
        });
        true
    }

    pub(crate) fn ask_portal_move(&mut self, row: Row, to: u8, position: WorldPos) {
        let from = self.shell.placements.workspace[row as usize];
        self.queue_workspace_move(0, to, vec![row], Some(PortalLanding { from, position }));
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
        let mut selection_moved = false;
        let mut focused = None;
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
            if self.area_row_in_hand(row) {
                self.cancel_manipulation();
            }
            selection_moved |= self.seat.selection.contains(row);
            if self.focus_row() == Some(row) {
                focused = Some(row);
            }
            self.move_row_to_workspace(row, dest);
            if !pinned && let Some(landing) = m.landing {
                let [x, y, _] = landing.position.units_from([0; 3]);
                self.move_row(row, x, y);
            }
            self.restack(row);
        }
        if let Some(row) = focused
            && self.shell.focus.follow_transfer.take() == Some((row, m.to))
            && self.output_of_workspace(m.to).is_some()
        {
            self.activate_row(row);
        }
        self.unshown_focus_and_selection(selection_moved);
        self.screen_unshown();
    }
}
