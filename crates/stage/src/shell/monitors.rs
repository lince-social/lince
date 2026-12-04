//! The monitor commands (`01` "Monitors": focusing the monitor on a side, and moving the item,
//! its column or the workspace to it; DS-114).
//!
//! The monitor "on the left" of the one with the pointer is the output whose middle lies that
//! way in the hosts' plane of outputs ([`Host::output_origin`]; hosts that do not place their
//! outputs have them in a row, left to right) — the nearest one, the distance across the
//! direction counting twice ([`towards`]). With no output that way the command says so.
//!
//! - **Focus:** the pointer goes to the middle of that output when the host owns the pointer
//!   (else the commands that act "on the output with the pointer" act there from now on), and
//!   the keyboard goes to what had it last in the workspace shown there (focus memory, DS-113).
//! - **Item, column:** the selection — or the element or window with the keyboard —, or every
//!   member of its column in scrolling columns, moves to the workspace that output shows, by the
//!   move to another workspace (DS-78: the Program checks and saves it, or refuses it). The
//!   keyboard stays with what moved, and the pointer's output follows it.
//! - **Workspace:** the two outputs trade the workspaces they show.

use crate::host::Host;
use crate::shell::placements::Row;
use crate::stage::Stage;
use lince_scene::TileMode;
use lince_wire::UiEvent;
use lince_wire::screen::command;

/// The rectangle among `rects` (x, y, w, h) that lies from `from` in direction `dir`: its middle
/// in that quarter (no further across than along), the one nearest along the direction with the
/// distance across counting twice; ties to the lower index.
pub(crate) fn towards(rects: &[[f64; 4]], from: usize, dir: [i32; 2]) -> Option<usize> {
    let mid = |r: &[f64; 4]| [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
    let at = mid(rects.get(from)?);
    let (dx, dy) = (f64::from(dir[0]), f64::from(dir[1]));
    rects
        .iter()
        .enumerate()
        .filter(|(k, _)| *k != from)
        .filter_map(|(k, r)| {
            let m = mid(r);
            let (vx, vy) = (m[0] - at[0], m[1] - at[1]);
            let (along, across) = (vx * dx + vy * dy, (vx * dy - vy * dx).abs());
            (along > 0.5 && along >= across).then_some((k, along + 2.0 * across))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(k, _)| k)
}

/// The direction of a monitor command: its place in its block of four (left, right, up, down).
fn direction(cmd: u32) -> [i32; 2] {
    match (cmd - command::FOCUS_MONITOR_LEFT) & 3 {
        0 => [-1, 0],
        1 => [1, 0],
        2 => [0, -1],
        _ => [0, 1],
    }
}

fn side(dir: [i32; 2]) -> &'static str {
    match dir {
        [-1, 0] => "on the left",
        [1, 0] => "on the right",
        [0, -1] => "above",
        _ => "below",
    }
}

impl<H: Host> Stage<H> {
    /// Each output's rectangle in the hosts' plane, logical px.
    fn output_rects(&self) -> Vec<[f64; 4]> {
        let mut x = 0.0;
        (0..self.outputs.len())
            .map(|o| {
                let d = &self.outputs[o].desc;
                let s = f64::from(d.scale.max(1e-3));
                let (w, h) = (f64::from(d.width) / s, f64::from(d.height) / s);
                let origin = self.host.output_origin(o).unwrap_or([x, 0.0]);
                x = x.max(origin[0] + w);
                [origin[0], origin[1], w, h]
            })
            .collect()
    }

    /// The monitor commands; whether `cmd` is one.
    pub(crate) fn monitor_command(&mut self, cmd: u32) -> bool {
        if !(command::FOCUS_MONITOR_LEFT..=command::WORKSPACE_MONITOR_DOWN).contains(&cmd) {
            return false;
        }
        let dir = direction(cmd);
        let from = self.seat.output;
        let rects = self.output_rects();
        let shown: Vec<usize> = (0..rects.len())
            .filter(|&o| o == from || self.canvas_view(o).is_some())
            .collect();
        let picked: Vec<[f64; 4]> = shown.iter().map(|&o| rects[o]).collect();
        let to = shown
            .iter()
            .position(|&o| o == from)
            .and_then(|k| towards(&picked, k, dir))
            .map(|k| shown[k]);
        let (Some(to), Some(here)) = (to, self.canvas_view(from)) else {
            self.send_ui(UiEvent::CommandRefused {
                command: cmd,
                reason: format!("There is no monitor {}.", side(dir)).into(),
            });
            return true;
        };
        let Some(there) = self.canvas_view(to) else {
            return true;
        };
        let (ws_here, ws_there) = (
            self.shell.views[here as usize].workspace,
            self.shell.views[there as usize].workspace,
        );
        match (cmd - command::FOCUS_MONITOR_LEFT) >> 2 {
            0 => {
                self.pointer_to_output(to);
                self.focus_remembered();
            }
            1 | 2 => {
                let mut rows: Vec<Row> = self.seat.selection.rows().to_vec();
                if rows.is_empty() {
                    rows.extend(self.acted_row());
                }
                if cmd >= command::COLUMN_MONITOR_LEFT
                    && let Some(row) = self.acted_row()
                    && let Some(s) = self
                        .shell
                        .tiling
                        .strips
                        .get(&self.shell.placements.workspace[row as usize])
                        .filter(|s| s.mode == TileMode::Columns)
                    && let Some((c, _)) = s.find(row)
                {
                    rows = s.columns[c]
                        .tiles
                        .iter()
                        .flat_map(|t| t.members.iter().copied())
                        .collect();
                }
                if self.ask_workspace_move(cmd, ws_there, rows, "Already on that monitor.") {
                    self.pointer_to_output(to);
                }
            }
            _ => {
                if ws_here != ws_there {
                    self.set_view_workspace(there, ws_here);
                    self.set_view_workspace(here, ws_there);
                    self.pointer_to_output(to);
                }
            }
        }
        true
    }

    /// The pointer goes to the middle of output `o` when the host owns it; else the output "with
    /// the pointer" is `o` from now on, for the commands that act there.
    fn pointer_to_output(&mut self, o: usize) {
        let d = &self.outputs[o].desc;
        let mid = [f64::from(d.width) * 0.5, f64::from(d.height) * 0.5];
        self.shell.focus.warp = None;
        if self.host.warp_pointer(o, mid) {
            self.pointer(
                o,
                mid,
                crate::stage::PointerCtl::Motion,
                crate::time::now_ns(),
            );
            self.flush_motion();
        } else {
            self.seat.output = o;
            self.seat.pos = mid;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monitor_on_a_side_is_the_nearest_one_that_way() {
        let rects = [
            [0.0, 0.0, 1920.0, 1080.0],
            [1920.0, 0.0, 2560.0, 1440.0],
            [0.0, -1080.0, 1920.0, 1080.0],
        ];
        assert_eq!(towards(&rects, 0, [1, 0]), Some(1));
        assert_eq!(
            towards(&rects, 1, [-1, 0]),
            Some(0),
            "the one level with it, not the one above"
        );
        assert_eq!(towards(&rects, 0, [0, -1]), Some(2));
        assert_eq!(towards(&rects, 2, [0, 1]), Some(0));
        assert_eq!(towards(&rects, 0, [-1, 0]), None, "nothing on the left");
        assert_eq!(towards(&rects, 0, [0, 1]), None);
        assert_eq!(towards(&rects, 5, [1, 0]), None, "no such output");
        assert_eq!(direction(command::FOCUS_MONITOR_LEFT), [-1, 0]);
        assert_eq!(direction(command::ITEM_MONITOR_RIGHT), [1, 0]);
        assert_eq!(direction(command::COLUMN_MONITOR_UP), [0, -1]);
        assert_eq!(direction(command::WORKSPACE_MONITOR_DOWN), [0, 1]);
    }
}
