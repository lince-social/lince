use crate::host::Host;
use crate::input::route::Target;
use crate::shell::moves::{Moved, MovedPlacement, WorkspaceMove};
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use lince_wire::screen::{CoverRect, ScreenPin, Visible, command};
use lince_wire::{CursorShape, ItemId, NodeRef, PointerKind, PreviewAt, UiEvent};

const DRAG_HOVER_NS: crate::time::Ns = 400_000_000;

pub const FOLLOWER_GAP: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewDrag {
    pub item: ItemId,
    pub carry: ItemId,
    pub follower: Option<ItemId>,
    output: usize,
    mode: (u32, u32, u32),
    canvas: Option<u8>,
    keys: (Target, Option<ItemId>, bool),
    over: Option<PreviewAt>,
    at: [f32; 2],
    sent: Option<(Option<PreviewAt>, [f32; 2])>,
    placed: Option<[f32; 2]>,
}

pub(crate) fn follower_at(p: [f32; 2], size: [f32; 2], bounds: [f32; 4]) -> [f32; 2] {
    let x = (p[0] + FOLLOWER_GAP)
        .min(bounds[0] + bounds[2] - size[0])
        .max(bounds[0]);
    let y = (p[1] + FOLLOWER_GAP)
        .min(bounds[1] + bounds[3] - size[1])
        .max(bounds[1]);
    [x, y]
}

impl<H: Host> Stage<H> {
    pub fn preview_drag(
        &mut self,
        item: ItemId,
        node: NodeRef,
        carry: ItemId,
        follower: Option<ItemId>,
    ) {
        let held = match self.seat.grab {
            Grab::Content {
                item: i,
                node: n,
                bind_gen,
                button,
            } if i == item && n == node => Some((bind_gen, button)),
            _ => None,
        };
        let o = self.seat.output;
        let (Some((bind_gen, button)), true, false, Some(out)) = (
            held,
            self.row_live(carry),
            self.seat.program_drag,
            self.outputs.get(o),
        ) else {
            self.counters.requests_ignored += 1;
            if let Some(f) = follower {
                self.set_visible(f, Visible::Shown(false));
            }
            self.send_ui(UiEvent::PreviewDragEnded {
                item,
                carry,
                moved: None,
            });
            return;
        };
        let mode = (out.desc.width, out.desc.height, out.desc.scale.to_bits());
        self.send_pointer(
            item,
            node,
            bind_gen,
            PointerKind::Cancel,
            [0.0, 0.0],
            lince_wire::now_ns(),
        );
        self.seat.grab = Grab::PreviewDrag { item, button };
        self.seat.hover = None;
        self.seat.cursor = CursorShape::Grabbing;
        let keys = (
            self.seat.router.focus(),
            self.key_owner(),
            self.screen.files.open(),
        );
        self.seat.preview_drag = Some(PreviewDrag {
            item,
            carry,
            follower,
            output: o,
            mode,
            canvas: self.shown_workspace(o),
            keys,
            over: None,
            at: [0.0, 0.0],
            sent: None,
            placed: None,
        });
        if let Some(f) = follower {
            self.set_visible(f, Visible::Shown(true));
        }
        self.preview_drag_tick();
    }

    fn row_live(&self, item: ItemId) -> bool {
        self.item_row(item).is_some_and(|r| {
            self.shell.placements.flags[r as usize] & pl_flags::REMOVED == 0
                && !self.shell.placements.hidden(r)
        })
    }

    pub(crate) fn preview_drag_tick(&mut self) {
        let Some(mut d) = self.seat.preview_drag else {
            return;
        };
        let same_mode = self.outputs.get(d.output).is_some_and(|out| {
            (out.desc.width, out.desc.height, out.desc.scale.to_bits()) == d.mode
        });
        let keys = (
            self.seat.router.focus(),
            self.key_owner(),
            self.screen.files.open(),
        );
        if !self.row_live(d.item)
            || !self.row_live(d.carry)
            || !same_mode
            || self.shown_workspace(d.output) != d.canvas
            || keys != d.keys
        {
            self.end_preview_drag(None);
            return;
        }
        let (o, pos) = (self.seat.output, self.seat.pos);
        d.over = self.preview_under(o, pos);
        if let Some(at) = self.item_local_at(o, pos, d.item) {
            d.at = at;
        }
        d.placed = self.place_follower(&d);
        let now = (d.over, d.at);
        if d.sent != Some(now) {
            d.sent = Some(now);
            self.send_ui(UiEvent::PreviewDrag {
                item: d.item,
                over: d.over,
                at: d.at,
            });
        }
        self.seat.preview_drag = Some(d);
    }

    pub fn set_preview_hover_delay(&mut self, ms: u32) {
        self.shell.previews.hover_delay =
            Some(crate::time::Ns::from(ms.clamp(100, 2000)) * 1_000_000);
    }

    pub(crate) fn drag_over_previews(&mut self, o: usize, pos: [f64; 2]) {
        let over = self.preview_under(o, pos).map(|p| p.workspace);
        let was = self.shell.previews.drag_hover.map(|h| (h.0, h.1));
        if over.map(|w| (w, o)) != was {
            self.shell.previews.drag_hover = over.map(|w| (w, o, crate::time::now_ns()));
        }
    }

    pub(crate) fn drag_left_previews(&mut self) {
        self.shell.previews.drag_hover = None;
    }

    pub(crate) fn drag_hover_deadline(&self) -> Option<crate::time::Ns> {
        self.shell
            .previews
            .drag_hover
            .map(|h| h.2 + self.shell.previews.hover_delay.unwrap_or(DRAG_HOVER_NS))
    }

    pub(crate) fn drag_hover_tick(&mut self, now: crate::time::Ns) {
        let (Some((ws, o, _)), Some(due)) =
            (self.shell.previews.drag_hover, self.drag_hover_deadline())
        else {
            return;
        };
        if !self.seat.program_drag {
            self.shell.previews.drag_hover = None;
            return;
        }
        if now < due {
            return;
        }
        self.shell.previews.drag_hover = None;
        if let Some(view) = self.canvas_view(o) {
            self.set_view_workspace(view, ws);
        }
        let seq = self.next_input_seq();
        self.send_ui(UiEvent::Command {
            seq,
            item: None,
            command: lince_wire::screen::command::CLOSE_OVERVIEW,
        });
    }

    fn preview_under(&self, o: usize, pos: [f64; 2]) -> Option<PreviewAt> {
        let views = &self.outputs.get(o)?.views;
        let (x, y) = (pos[0].floor() as i32, pos[1].floor() as i32);
        views.iter().rev().find_map(|&v| {
            let view = &self.shell.views[v as usize];
            if !view.preview
                || x < view.target.x0
                || x >= view.target.x1
                || y < view.target.y0
                || y >= view.target.y1
            {
                return None;
            }
            let p = self
                .shell
                .previews
                .list
                .iter()
                .find(|p| p.view == Some((v, o)))?;
            Some(PreviewAt {
                owner: p.item,
                key: p.key,
                workspace: p.workspace,
            })
        })
    }

    fn place_follower(&mut self, d: &PreviewDrag) -> Option<[f32; 2]> {
        let f = d.follower?;
        let row = self.item_row(f)?;
        let o = self.seat.output;
        let scale = self.outputs.get(o)?.desc.scale.max(1e-3);
        let p = [
            (self.seat.pos[0] / f64::from(scale)) as f32,
            (self.seat.pos[1] / f64::from(scale)) as f32,
        ];
        let screen = self.screen_rect(o, CoverRect::Output)?;
        let size = self
            .item_row(d.item)
            .map(|r| self.shell.placements.half_ext[r as usize])
            .map_or([0.0; 2], |h| [2.0 * h[0], 2.0 * h[1]]);
        let bounds = self
            .control_on_screen(o, d.item, 0, [0.0, 0.0, size[0], size[1]])
            .and_then(|b| meet(b, screen))
            .unwrap_or(screen);
        let h = self.shell.placements.half_ext[row as usize];
        let own = [2.0 * h[0], 2.0 * h[1]];
        let at = follower_at(p, own, bounds);
        if d.placed == Some(at) {
            return d.placed;
        }
        let area = self.screen_rect(o, CoverRect::Usable)?;
        let pin = ScreenPin::at([0.0, 0.0]).moved_to(at, own, area);
        if d.placed.is_none() || !self.move_pin(row, pin) {
            self.pin_row(row, Some(pin));
        }
        Some(at)
    }

    pub(crate) fn preview_drag_released(&mut self, o: usize, pos: [f64; 2]) {
        let Some(d) = self.seat.preview_drag else {
            return;
        };
        let moved = self
            .preview_under(o, pos)
            .filter(|p| self.ask_preview_move(&d, p));
        self.end_preview_drag(moved);
    }

    fn ask_preview_move(&mut self, d: &PreviewDrag, p: &PreviewAt) -> bool {
        let Some(row) = self.item_row(d.carry) else {
            return false;
        };
        let w = self.shell.placements.workspace[row as usize];
        if self.screen_canvas(w).unwrap_or(w) == p.workspace
            || self.is_screen_workspace(p.workspace)
        {
            return false;
        }
        if self.is_graph_card(row) {
            self.send_ui(UiEvent::CommandRefused {
                command: command::PREVIEW_MOVE,
                reason: "A card of a graph stays with its owner.".into(),
            });
            return false;
        }
        let placements = vec![MovedPlacement {
            what: Moved::Item(d.carry),
            pid: self.saved.pid(row as Row),
        }];
        self.shell.moves.push(WorkspaceMove {
            command: command::PREVIEW_MOVE,
            to: p.workspace,
            to_pid: self.saved.ws_pid(p.workspace),
            placements,
            landing: None,
        });
        true
    }

    pub(crate) fn end_preview_drag(&mut self, moved: Option<PreviewAt>) {
        let Some(d) = self.seat.preview_drag.take() else {
            return;
        };
        if matches!(self.seat.grab, Grab::PreviewDrag { .. }) {
            self.seat.grab = Grab::None;
        }
        self.seat.cursor = CursorShape::Default;
        if let Some(f) = d.follower {
            self.set_visible(f, Visible::Shown(false));
        }
        self.send_ui(UiEvent::PreviewDragEnded {
            item: d.item,
            carry: d.carry,
            moved,
        });
    }
}

fn meet(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_follower_sits_below_right_of_the_pointer_and_stays_inside() {
        let b = [0.0, 0.0, 800.0, 600.0];
        assert_eq!(
            follower_at([100.0, 100.0], [220.0, 40.0], b),
            [112.0, 112.0]
        );
        assert_eq!(
            follower_at([700.0, 590.0], [220.0, 40.0], b),
            [580.0, 560.0]
        );
        assert_eq!(follower_at([10.0, 10.0], [900.0, 700.0], b), [0.0, 0.0]);
        assert_eq!(
            follower_at([0.0, 0.0], [10.0, 10.0], [50.0, 60.0, 100.0, 100.0]),
            [50.0, 60.0]
        );
    }
}
