//! Focus rules beside the click (`01` "Focus"; the product's focus policy; DS-113).
//!
//! - **Focus / Unfocus (`FOCUS_TOGGLE`).** With the keyboard on something, the keyboard is given
//!   up and the camera stops following. With the keyboard on nothing, an element or window of the
//!   workspace the pointer's output shows takes it, the camera following: the first selected one;
//!   else the one of that workspace that had the keyboard last (focus memory: the order of use,
//!   read per workspace); else the one nearest the middle of the view.
//! - **Focus memory per workspace.** When an output shows another workspace and what had the
//!   keyboard is no longer shown, the keyboard goes to the element of the workspace now shown
//!   that had it last, or to nothing. The camera stays where that workspace left it.
//! - **Focus follows the pointer** (`FocusPolicy::pointer_follow`). The element or window the
//!   pointer crosses onto takes the keyboard — only when it crosses: one a key command focused
//!   keeps the keyboard while the pointer rests elsewhere. Never in edit mode, during a gesture,
//!   a capture, a modal or the switcher's session, with a key held, or for what
//!   the switcher would not list (anything pinned to the screen, a card, a tab strip).
//! - **The pointer goes to the focused element** (`FocusPolicy::warp`). After a key command gave
//!   something the keyboard and its view came to rest, the pointer is put at its middle — when
//!   the pointer is not over it already and the host owns the pointer (`Host::warp_pointer`; a
//!   nested host cannot move its parent's). Moving the mouse meanwhile cancels it.
//! - **Click to focus** (`FocusPolicy::click`). Turned off, a press gives the keyboard only to a
//!   control that takes text or focus, so a field can always be typed in.

use crate::host::Host;
use crate::input::gesture::Mode;
use crate::input::route::Target;
use crate::shell::placements::Row;
use crate::stage::Stage;
use lince_wire::UiEvent;
use lince_wire::input::FocusPolicy;
use lince_wire::screen::command;

/// The policy and what it is waiting for.
#[derive(Debug, Default)]
pub(crate) struct FocusRules {
    pub policy: FocusPolicy,
    /// The placement the pointer was over at the last hover test.
    pub over: Option<Row>,
    /// The row the pointer goes to once its view rests.
    pub warp: Option<Row>,
}

/// Where a pointer warped to a box goes: its middle — nowhere when the pointer is inside it
/// already. `rect` is x, y, w, h in the pointer's units.
pub(crate) fn warp_point(pointer: [f64; 2], rect: [f64; 4]) -> Option<[f64; 2]> {
    let inside = pointer[0] >= rect[0]
        && pointer[0] <= rect[0] + rect[2]
        && pointer[1] >= rect[1]
        && pointer[1] <= rect[1] + rect[3];
    (!inside && rect[2] > 0.0 && rect[3] > 0.0)
        .then(|| [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5])
}

impl<H: Host> Stage<H> {
    /// The focus policy (the Program's, from the interface settings).
    pub fn set_focus_policy(&mut self, policy: FocusPolicy) {
        self.shell.focus.policy = policy;
        if !policy.warp {
            self.shell.focus.warp = None;
        }
    }

    pub fn focus_policy(&self) -> FocusPolicy {
        self.shell.focus.policy
    }

    /// Whether a press gives the keyboard to what it lands on; `control`: it lands on a region
    /// that takes text or focus.
    pub(crate) fn press_focuses(&self, control: bool) -> bool {
        self.shell.focus.policy.click || control
    }

    /// `FOCUS_TOGGLE`.
    pub(crate) fn focus_toggle(&mut self) {
        let Some(view) = self.canvas_view(self.seat.output) else {
            return;
        };
        if self.seat.router.focus() != Target::None {
            self.shell.focus.warp = None;
            self.set_focus(Target::None, false);
            if let Some(s) = self.seat.slides.get_mut(view as usize) {
                *s = None;
            }
            return;
        }
        let ws = self.shell.views[view as usize].workspace;
        match self.focus_pick(ws, view) {
            Some(row) => self.focus_by_key(row),
            None => self.send_ui(UiEvent::CommandRefused {
                command: command::FOCUS_TOGGLE,
                reason: "Nothing in this workspace can take the keyboard.".into(),
            }),
        }
    }

    /// `row` takes the keyboard as a key command gives it: shown, the camera following, and the
    /// pointer after it when the policy says so.
    pub(crate) fn focus_by_key(&mut self, row: Row) {
        self.activate_row(row);
        self.focus_warp_to(row);
    }

    /// A key command gave `row` the keyboard: the pointer goes there once its view rests.
    pub(crate) fn focus_warp_to(&mut self, row: Row) {
        if self.shell.focus.policy.warp {
            self.shell.focus.warp = Some(row);
        }
    }

    /// What `FOCUS_TOGGLE` focuses in workspace `ws` shown by `view`.
    fn focus_pick(&self, ws: u8, view: u32) -> Option<Row> {
        let pl = &self.shell.placements;
        let ok = |r: Row| pl.workspace.get(r as usize) == Some(&ws) && self.switch_target(r);
        if let Some(r) = self.seat.selection.rows().iter().copied().find(|&r| ok(r)) {
            return Some(r);
        }
        if let Some(r) = self.shell.recent.order.iter().copied().find(|&r| ok(r)) {
            return Some(r);
        }
        let c = self.shell.views[view as usize].camera.centre;
        let d = |r: Row| {
            let p = pl.resolved[r as usize].pos;
            (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)
        };
        self.shell
            .workspaces
            .get(ws as usize)?
            .z_list
            .iter()
            .copied()
            .filter(|&r| ok(r) && !pl.hidden(r))
            .min_by(|&a, &b| d(a).total_cmp(&d(b)).then(a.cmp(&b)))
    }

    /// What had the keyboard is no longer shown (an output shows another workspace): the element
    /// of the workspace the pointer's output shows now that had it last takes it, or nothing does.
    pub(crate) fn focus_remembered(&mut self) {
        self.shell.focus.warp = None;
        let pl = &self.shell.placements;
        let last = match self.shown_workspace(self.seat.output) {
            Some(ws) if self.key_owner().is_none() => {
                self.shell.recent.order.iter().copied().find(|&r| {
                    pl.workspace.get(r as usize) == Some(&ws)
                        && !pl.hidden(r)
                        && self.switch_target(r)
                        && self.row_shown(r)
                })
            }
            _ => None,
        };
        let to = last.and_then(|r| self.target_of(r)).unwrap_or(Target::None);
        self.set_focus(to, false);
    }

    /// The pointer is over placement `row` (none: the background) with no grab: with
    /// `pointer_follow`, one it crossed onto takes the keyboard.
    pub(crate) fn pointer_over(&mut self, row: Option<Row>) {
        let was = std::mem::replace(&mut self.shell.focus.over, row);
        if !self.shell.focus.policy.pointer_follow || row == was {
            return;
        }
        let Some(row) = row else {
            return;
        };
        if self.seat.mode == Mode::Edit
            || self.key_owner().is_some()
            || self.shell.recent.session.is_some()
            || self.seat.gesture.is_some()
            || self.seat.program_drag
            || self.seat.keyboard.any_held()
            || !self.switch_target(row)
            || self.shell.placements.hidden(row)
        {
            return;
        }
        let Some(to) = self.target_of(row) else {
            return;
        };
        if self.seat.router.focus() != to {
            self.shell.focus.warp = None;
            self.set_focus(to, false);
        }
    }

    /// The user moved the pointer: a warp that waited is dropped.
    pub(crate) fn pointer_moved_by_user(&mut self) {
        self.shell.focus.warp = None;
    }

    /// Once per turn: a pointer owed to a focused row goes to its middle when its view rests.
    pub(crate) fn focus_tick(&mut self) {
        let Some(row) = self.shell.focus.warp else {
            return;
        };
        let gone = self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & crate::shell::placements::pl_flags::REMOVED != 0);
        if gone || self.target_of(row) != Some(self.seat.router.focus()) {
            self.shell.focus.warp = None;
            return;
        }
        let ws = self.shell.placements.workspace[row as usize];
        let Some(o) = self.output_of_workspace(ws) else {
            self.shell.focus.warp = None;
            return;
        };
        let Some(view) = self.outputs[o].views.iter().rev().copied().find(|&v| {
            self.shell.views[v as usize].workspace == ws && !self.shell.views[v as usize].preview
        }) else {
            self.shell.focus.warp = None;
            return;
        };
        if self.sliding(view, crate::time::now_ns()) {
            return;
        }
        self.shell.focus.warp = None;
        let (pose, h) = (
            self.shell.placements.resolved[row as usize],
            self.shell.placements.half_ext[row as usize],
        );
        let k = self.shell.views[view as usize].px_per_unit() * f64::from(pose.scale);
        let c = self.world_to_device(view, [pose.pos[0], pose.pos[1]]);
        let (w, hh) = (2.0 * f64::from(h[0]) * k, 2.0 * f64::from(h[1]) * k);
        let pointer = if self.seat.output == o {
            self.seat.pos
        } else {
            [f64::NEG_INFINITY; 2]
        };
        let Some(to) = warp_point(pointer, [c[0] - w * 0.5, c[1] - hh * 0.5, w, hh]) else {
            return;
        };
        let d = &self.outputs[o].desc;
        let to = [
            to[0].clamp(0.0, f64::from(d.width.max(1)) - 1.0),
            to[1].clamp(0.0, f64::from(d.height.max(1)) - 1.0),
        ];
        if self.host.warp_pointer(o, to) {
            self.pointer(
                o,
                to,
                crate::stage::PointerCtl::Motion,
                crate::time::now_ns(),
            );
            self.flush_motion();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warp_goes_to_the_middle_of_the_box_unless_the_pointer_is_inside() {
        assert_eq!(
            warp_point([10.0, 10.0], [100.0, 50.0, 200.0, 100.0]),
            Some([200.0, 100.0])
        );
        assert_eq!(
            warp_point([150.0, 60.0], [100.0, 50.0, 200.0, 100.0]),
            None,
            "over it already"
        );
        assert_eq!(
            warp_point([10.0, 10.0], [100.0, 50.0, 0.0, 100.0]),
            None,
            "an empty box"
        );
    }
}
