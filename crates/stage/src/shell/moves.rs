//! Moving elements to another workspace: "Move item to workspace N" (design: `05m` §2, `05al`;
//! the Program's J-25: `SceneOp::Stack` and `Scene::can_move`; DECISIONS.md DS-78).
//!
//! The command (`command::move_to_workspace(k)`, a binding or `ShellRequest::Command`) takes the
//! selection — or, with nothing selected, the element or window with the keyboard — towards the
//! workspace at position `k` of the user's order. The Stage refuses at once what it alone can
//! tell (nothing to move, no workspace there, everything there already, a graph card) and queues
//! the rest as a [`WorkspaceMove`] for the Program, which takes the queue each turn
//! ([`Stage::take_workspace_moves`]), asks `Scene::can_move` for every saved placement on a
//! worker, and then either refuses the command ([`Stage::refuse_command`]: Content hears the rule
//! that failed) or journals one `SceneOp::Stack` batch and has the Stage carry the move out
//! ([`Stage::carry_out_workspace_move`]). The Stage saves nothing for it.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use lince_scene::{Pid, WorldPos};
use lince_wire::screen::command;
use lince_wire::{ItemId, UiEvent, WindowId};

/// What moves: an element or a program window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Item(ItemId),
    Window(WindowId),
}

/// One placement of a move, with its persistent id when it is saved (none: it moves for this run
/// only, as an element made on demand does).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovedPlacement {
    pub what: Moved,
    pub pid: Option<Pid>,
}

/// A move the user asked for (`command::move_to_workspace`), waiting for the Program's check and
/// op.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceMove {
    /// The command that asked, for a refusal ([`Stage::refuse_command`]).
    pub command: u32,
    /// The destination: the Stage's workspace, and its persistent id when it has one (none: the
    /// move is the Stage's alone, nothing to save).
    pub to: u8,
    pub to_pid: Option<Pid>,
    /// What moves, bottom to top in its stacking order: applied in this order at the top of the
    /// destination, the placements keep their order there.
    pub placements: Vec<MovedPlacement>,
    /// A portal can also supply the position at the destination.
    pub landing: Option<PortalLanding>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortalLanding {
    pub from: u8,
    pub position: WorldPos,
}

impl<H: Host> Stage<H> {
    /// `command::move_to_workspace(k)`: the selection (or the keyboard's element or window)
    /// towards the workspace at position `k` of the user's order. Returns whether `cmd` is that
    /// command. What the Stage alone can tell is refused at once (`UiEvent::CommandRefused`); the
    /// rest waits for the Program ([`Stage::take_workspace_moves`]).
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

    /// Asks for program window `window` to go to canvas workspace `to`, as the move command
    /// would for it (an opening rule applied again, the Program's P-90): refused at once or
    /// queued for the Program like any move; `cmd` names who asked, for a refusal. Whether it
    /// was queued.
    pub fn ask_window_move(&mut self, cmd: u32, window: WindowId, to: u8) -> bool {
        if to as usize >= self.shell.workspaces.len() || self.is_screen_workspace(to) {
            self.counters.requests_ignored += 1;
            return false;
        }
        let rows: Vec<Row> = self.window_row(window).into_iter().collect();
        self.ask_workspace_move(cmd, to, rows, "The window is in that workspace already.")
    }

    /// `rows` are to go to workspace `to` for command `cmd`: refused at once for what the Stage
    /// alone can tell (nothing to move, a graph card, everything there already: `there`), else
    /// queued for the Program. Whether it was queued.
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
            pl.flags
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

    /// The workspace check runs off-thread. Ignore a portal move whose item or destination
    /// changed identity while it was waiting.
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

    /// The moves the user asked for since the last call, for the Program to check
    /// (`Scene::can_move`) and save, then [`Stage::refuse_command`] or
    /// [`Stage::carry_out_workspace_move`]. Empty almost always: call it once a turn.
    pub fn take_workspace_moves(&mut self) -> Vec<WorkspaceMove> {
        std::mem::take(&mut self.shell.moves)
    }

    /// A command the Program refused, for the user to read: Content hears
    /// `UiEvent::CommandRefused { command, reason }` (a move `Scene::can_move` refused).
    pub fn refuse_command(&mut self, command: u32, reason: &str) {
        self.send_ui(UiEvent::CommandRefused {
            command,
            reason: reason.into(),
        });
    }

    /// Carries move `m` out, as the Program saved it (or undid it, with `to` the old workspace):
    /// each placement still there goes to `m.to` — at the same world position, on top of the
    /// destination's stacking order in `m`'s order; an element pinned to the screen goes into the
    /// destination's screen layer with its pin. A placement gone meanwhile (the check took a few
    /// ms) is skipped. Keyboard focus, the selection and popups on what no view shows any more let
    /// go, as after a switch. Nothing is saved: the Program journaled the move.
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
