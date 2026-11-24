//! The shell's own items in screen layers (Chrome's rules; design: `05ac`, `05m` §10, `05d`
//! §6–7; `lince_wire::screen`): covering the usable rectangle or the output, visibility tied
//! to the Stage's state, stacking by layer, popups anchored to a control, edit mode, and the
//! items that take keys first.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::Row;
use crate::stage::Stage;
use lince_wire::screen::{CoverRect, PopupSide, Visible, place_popup};
use lince_wire::{ItemId, UiEvent};
use std::collections::HashMap;

/// Width the edit panel takes from the usable rectangle for tiling and camera-follow, at most.
pub const EDIT_PANEL: f32 = 420.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct PopupRec {
    popup: ItemId,
    anchor: ItemId,
    slot: u32,
    rect: [f32; 4],
    size: [f32; 2],
    side: PopupSide,
    /// Where it was last placed (screen logical px), to move it only when the control moved.
    placed: [f32; 4],
}

/// The Stage's side of the shell items.
#[derive(Debug, Default)]
pub(crate) struct Screen {
    /// Usable rectangle per output (logical px), when bars reserve part of it.
    usable: Vec<Option<[f32; 4]>>,
    covers: Vec<(ItemId, u8, CoverRect)>,
    layers: HashMap<ItemId, u8>,
    visible: HashMap<ItemId, Visible>,
    popups: Vec<PopupRec>,
    pub edit: bool,
    pub modal: Option<ItemId>,
    pub capture: Option<ItemId>,
}

impl<H: Host> Stage<H> {
    /// The output's rectangle in logical px: the whole output, or its usable part.
    fn screen_rect(&self, output: usize, rect: CoverRect) -> Option<[f32; 4]> {
        let d = &self.outputs.get(output)?.desc;
        let whole = [0.0, 0.0, d.width as f32 / d.scale.max(1e-3), d.height as f32 / d.scale.max(1e-3)];
        Some(match rect {
            CoverRect::Output => whole,
            CoverRect::Usable => self.screen.usable.get(output).copied().flatten().unwrap_or(whole),
        })
    }

    /// Puts an item's box at a screen rectangle (logical px of its overlay view).
    fn set_screen_box(&mut self, item: ItemId, r: [f32; 4]) {
        let Some(row) = self.item_row(item) else {
            return;
        };
        let h = self.shell.placements.half_ext[row as usize];
        if (2.0 * h[0] - r[2]).abs() > 0.01 || (2.0 * h[1] - r[3]).abs() > 0.01 {
            self.resize_item(item, [r[2].max(1.0), r[3].max(1.0)]);
        }
        self.move_item(item, f64::from(r[0] + r[2] * 0.5), f64::from(r[1] + r[3] * 0.5));
    }

    /// The usable rectangle of an output (logical px), below its bars; `None`: the whole output.
    pub fn set_usable(&mut self, output: usize, rect: Option<[f32; 4]>) {
        if self.screen.usable.len() <= output {
            self.screen.usable.resize(output + 1, None);
        }
        self.screen.usable[output] = rect;
        self.screen_resized(output);
        self.work_rect_changed();
    }

    /// The usable rectangle for tiling and camera-follow (logical px): the usable one, less the
    /// edit panel while edit mode is on. The panel lies flush against the usable rectangle's
    /// left edge, 420 px wide or the whole usable width where that is narrower (`05am`
    /// edit-panel-geometry, `05m` §11), so the rectangle shrinks from the left. The viewport and
    /// covering items keep the whole usable rectangle.
    pub fn work_rect(&self, output: usize) -> Option<[f32; 4]> {
        let mut r = self.screen_rect(output, CoverRect::Usable)?;
        if self.screen.edit {
            let panel = EDIT_PANEL.min(r[2]);
            r[0] += panel;
            r[2] -= panel;
        }
        Some(r)
    }

    /// Camera-follow's offset for view `v`: the camera's centre minus the followed item's centre
    /// (world units) that shows the item at the centre of the part of the work rectangle the view
    /// covers. Zero when nothing of the work rectangle is left in the view (a panel as wide as
    /// the viewport): the item then centres in the view.
    pub(crate) fn follow_offset(&self, v: u32) -> [f64; 2] {
        let Some(view) = self.shell.views.get(v as usize) else {
            return [0.0; 2];
        };
        let o = view.output as usize;
        let (Some(r), Some(out)) = (self.work_rect(o), self.outputs.get(o)) else {
            return [0.0; 2];
        };
        // The work rectangle in device px, cut to the view's own rectangle.
        let s = f64::from(out.desc.scale.max(1e-3));
        let t = view.target;
        let x0 = (f64::from(r[0]) * s).max(f64::from(t.x0));
        let y0 = (f64::from(r[1]) * s).max(f64::from(t.y0));
        let x1 = (f64::from(r[0] + r[2]) * s).min(f64::from(t.x1));
        let y1 = (f64::from(r[1] + r[3]) * s).min(f64::from(t.y1));
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
            return [0.0; 2];
        }
        // The item at device point w needs the camera at item + R · (view centre − w) / ppu.
        let ppu = view.px_per_unit().max(1e-12);
        let (u, w) = ((f64::from(t.x0) + f64::from(t.width()) * 0.5 - (x0 + x1) * 0.5) / ppu, (f64::from(t.y0) + f64::from(t.height()) * 0.5 - (y0 + y1) * 0.5) / ppu);
        let (sn, c) = f64::from(view.camera.rot).sin_cos();
        [c * u - sn * w, sn * u + c * w]
    }

    /// The edit mode or a usable rectangle changed: a camera that follows an item slides to its
    /// new place in the work rectangle.
    fn work_rect_changed(&mut self) {
        self.follows_moved();
    }

    /// An output changed size or usable rectangle: covering items follow.
    pub(crate) fn screen_resized(&mut self, output: usize) {
        let covers: Vec<(ItemId, CoverRect)> = self.screen.covers.iter().filter(|c| c.1 as usize == output).map(|c| (c.0, c.2)).collect();
        for (item, rect) in covers {
            if let Some(r) = self.screen_rect(output, rect) {
                self.set_screen_box(item, r);
            }
        }
    }

    /// `ShellRequest::Cover`.
    pub fn cover(&mut self, item: ItemId, output: u8, rect: CoverRect, layer: u8) {
        self.screen.covers.retain(|c| c.0 != item);
        self.screen.covers.push((item, output, rect));
        self.set_layer(item, layer);
        if let Some(r) = self.screen_rect(output as usize, rect) {
            self.set_screen_box(item, r);
        }
    }

    /// Stacks a shell item by its layer (`05m` §10): above every item of a lower or equal layer
    /// of its workspace, below the higher ones.
    pub fn set_layer(&mut self, item: ItemId, layer: u8) {
        self.screen.layers.insert(item, layer);
        let Some(row) = self.item_row(item) else {
            return;
        };
        let ws = self.shell.placements.workspace[row as usize] as usize;
        let Some(w) = self.shell.workspaces.get(ws) else {
            return;
        };
        let layer_of = |r: Row| match self.shell.placements.content[r as usize] {
            crate::shell::placements::ContentRef::Native(i) => self.screen.layers.get(&i).copied().unwrap_or(0),
            _ => 0,
        };
        let at = w.z_list.iter().filter(|&&r| r != row && layer_of(r) <= layer).count();
        self.shell.place_in_stack(row, at);
        let b = crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * self.shell.placements.half_ext[row as usize][0], 2.0 * self.shell.placements.half_ext[row as usize][1]);
        self.damage_row(row, &b);
    }

    /// `ShellRequest::Visible`.
    pub fn set_visible(&mut self, item: ItemId, visible: Visible) {
        self.screen.visible.insert(item, visible);
        self.apply_visible(item);
    }

    fn apply_visible(&mut self, item: ItemId) {
        let Some(v) = self.screen.visible.get(&item).copied() else {
            return;
        };
        let shown = match v {
            Visible::Always => true,
            Visible::EditMode => self.screen.edit,
            Visible::Shown(b) => b,
        };
        if let Some(row) = self.item_row(item) {
            self.set_hidden(row, !shown);
        }
    }

    /// Edit mode on or off: pointer gestures by mode, edit-mode items shown or hidden in the same
    /// frame, Content told (`UiEvent::Mode`).
    pub fn set_edit_mode(&mut self, on: bool) {
        self.set_mode(if on { crate::input::gesture::Mode::Edit } else { crate::input::gesture::Mode::Normal });
        if self.screen.edit == on {
            return;
        }
        self.screen.edit = on;
        let items: Vec<ItemId> = self.screen.visible.iter().filter(|(_, v)| **v == Visible::EditMode).map(|(i, _)| *i).collect();
        for item in items {
            self.apply_visible(item);
        }
        self.work_rect_changed();
        self.send_ui(UiEvent::Mode { edit: on });
    }

    /// `ShellRequest::Dismiss`: hides a shown item and gives keyboard focus back to what had it
    /// before (`05d` §7).
    pub fn dismiss(&mut self, item: ItemId) {
        self.set_visible(item, Visible::Shown(false));
        if self.screen.modal == Some(item) {
            self.screen.modal = None;
        }
        if self.seat.router.focus() == Target::Native(item) {
            let back = self.seat.before;
            self.set_focus(back, false);
        }
    }

    /// The item that takes keys before the focus: a capture (step 1), else a modal (step 5).
    pub(crate) fn key_owner(&self) -> Option<ItemId> {
        self.screen.capture.or(self.screen.modal)
    }

    /// `ShellRequest::Popup`: places `popup` against the control and follows it.
    #[allow(clippy::too_many_arguments, reason = "the fields of one popup request")]
    pub fn open_popup(&mut self, popup: ItemId, anchor: ItemId, slot: u32, rect: [f32; 4], size: [f32; 2], side: PopupSide, layer: u8) {
        self.screen.popups.retain(|p| p.popup != popup);
        self.screen.popups.push(PopupRec { popup, anchor, slot, rect, size, side, placed: [f32::NAN; 4] });
        self.set_layer(popup, layer);
        self.set_visible(popup, Visible::Shown(true));
        self.place_popups();
    }

    /// `ShellRequest::ClosePopup`.
    pub fn close_popup(&mut self, popup: ItemId) {
        self.screen.popups.retain(|p| p.popup != popup);
        self.set_visible(popup, Visible::Shown(false));
    }

    /// The control's box in the logical px of output `o`: through its node, its item and the view
    /// that shows it there.
    fn control_on_screen(&self, o: usize, anchor: ItemId, slot: u32, rect: [f32; 4]) -> Option<[f32; 4]> {
        use crate::scene::nodes::apply;
        let row = self.item_row(anchor)?;
        let xf = if slot == 0 { None } else { self.nodes.composed(slot) };
        let to_item = |p: [f32; 2]| xf.as_ref().map_or(p, |x| apply(x, p));
        let r = self.shell.placements.root(row);
        let origin = [r.cell[0] as f64 * 64.0 + r.off[0] as f64, r.cell[1] as f64 * 64.0 + r.off[1] as f64];
        let view = self.outputs.get(o)?.views.iter().rev().copied().find(|&v| self.shell.views[v as usize].workspace == self.shell.placements.workspace[row as usize])?;
        let v = &self.shell.views[view as usize];
        let ppu = v.px_per_unit();
        let scale = f64::from(v.px_per_logical.max(1e-3));
        let t = v.target;
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in [[rect[0], rect[1]], [rect[0] + rect[2], rect[1]], [rect[0], rect[1] + rect[3]], [rect[0] + rect[2], rect[1] + rect[3]]] {
            let q = to_item(p);
            let w = [origin[0] + r.m0[0] as f64 * q[0] as f64 + r.m1[0] as f64 * q[1] as f64, origin[1] + r.m0[1] as f64 * q[0] as f64 + r.m1[1] as f64 * q[1] as f64];
            let d = [t.x0 as f64 + t.width() as f64 * 0.5 + (w[0] - v.camera.centre[0]) * ppu, t.y0 as f64 + t.height() as f64 * 0.5 + (w[1] - v.camera.centre[1]) * ppu];
            for k in 0..2 {
                lo[k] = lo[k].min(d[k] / scale);
                hi[k] = hi[k].max(d[k] / scale);
            }
        }
        Some([lo[0] as f32, lo[1] as f32, (hi[0] - lo[0]) as f32, (hi[1] - lo[1]) as f32])
    }

    /// Places every open popup against its control (when the control moved): once per turn.
    pub(crate) fn place_popups(&mut self) {
        for k in 0..self.screen.popups.len() {
            let p = self.screen.popups[k];
            let Some(o) = self.item_row(p.popup).and_then(|row| {
                let ws = self.shell.placements.workspace[row as usize];
                self.outputs.iter().position(|out| out.views.iter().any(|&v| self.shell.views[v as usize].workspace == ws))
            }) else {
                continue;
            };
            let (Some(anchor), Some(area)) = (self.control_on_screen(o, p.anchor, p.slot, p.rect), self.screen_rect(o, CoverRect::Output)) else {
                continue;
            };
            let r = place_popup(anchor, p.size, area, p.side);
            if r != p.placed {
                self.screen.popups[k].placed = r;
                self.set_screen_box(p.popup, r);
            }
        }
    }

    /// A press: one outside every open popup and their anchors closes them all
    /// (`UiEvent::PopupDismissed`). The press then goes on to what it hit.
    pub(crate) fn press_dismisses_popups(&mut self, hit_item: Option<ItemId>) {
        if self.screen.popups.is_empty() {
            return;
        }
        if hit_item.is_some_and(|i| self.screen.popups.iter().any(|p| p.popup == i || p.anchor == i)) {
            return;
        }
        for p in std::mem::take(&mut self.screen.popups) {
            self.set_visible(p.popup, Visible::Shown(false));
            self.send_ui(UiEvent::PopupDismissed { popup: p.popup });
        }
    }
}
