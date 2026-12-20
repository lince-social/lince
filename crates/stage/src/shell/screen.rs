//! Properties any element can take (design: `05u` #38 — one kind of element, no separate class
//! for the interface's own controls; `05m` §10–11, `05ac`, `05d` §6–7; `lince_wire::screen`):
//! pinned to the screen, filling the usable rectangle or the output, shown always, only in edit
//! mode, on demand or revealed on hover, a stacking layer, a popup anchored to a control. Also edit
//! mode, the elements that take keys first, and the work rectangle that tiling and camera-follow
//! use. Every property is keyed by the placement row, so cards, components and program windows take
//! them alike.
//!
//! **The screen layer.** Each output's overlay view shows the pinned elements of the workspace its
//! canvas view shows. The Stage keeps them in a companion workspace of that canvas workspace,
//! made when the first element is pinned (or named by `add_overlay_view`), so the canvas's own
//! streams (edges, proxies) never mix screen and world coordinates. A pinned element's pose is in
//! logical px of the output that shows it, placed by its pin in the usable rectangle and placed
//! again when the output or its usable rectangle changes. A workspace shown on two outputs at
//! once places its pinned elements for the first of them (DS-18).

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{Authority, ContentRef, Pose, Row, pl_flags};
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::screen::{
    CoverRect, PopupSide, ScreenPin, Visible, layer, place_popup, place_tooltip,
};
use lince_wire::{ItemId, NodeRef, UiEvent, WindowId};
use std::collections::HashMap;

mod stacking;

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

/// An element shown as a control's tooltip (`ShellRequest::Tooltip`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct TooltipRec {
    tip: ItemId,
    anchor: ItemId,
    node: NodeRef,
    slot: u32,
    rect: [f32; 4],
    size: [f32; 2],
    anchored: bool,
    /// When it hides by itself (not anchored).
    until: Option<Ns>,
    placed: [f32; 4],
}

/// An element placed against a program window (`ShellRequest::PinToWindow`, DS-74): the point at
/// fraction `anchor` of its box at fraction `anchor` of the window's box on screen, plus `offset`
/// logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowPinRec {
    item: ItemId,
    window: WindowId,
    anchor: [f32; 2],
    offset: [f32; 2],
    /// The element has no visibility rule of its own and its window's hiding hid it: it shows
    /// again with the window (hidden for another reason — a despawn — it is left alone).
    hid: bool,
}

/// The tutorial's cut-out (`ShellRequest::Highlight`): the control it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HighlightRec {
    anchor: ItemId,
    slot: u32,
    rect: [f32; 4],
}

/// An element revealed on hover (`ShellRequest::Reveal`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct RevealRec {
    trigger: ItemId,
    hide_ms: u32,
    /// The pointer is over the trigger or the element.
    over: bool,
    /// When it hides, after the pointer left both.
    until: Option<Ns>,
}

/// The Stage's side of the element properties.
#[derive(Debug, Default)]
pub(crate) struct Screen {
    /// Usable rectangle per output (logical px), when bars reserve part of it.
    usable: Vec<Option<[f32; 4]>>,
    /// The screen workspace that holds the pinned elements of each canvas workspace, and back.
    companion: HashMap<u8, u8>,
    canvas_of: HashMap<u8, u8>,
    pins: HashMap<Row, ScreenPin>,
    trial_huds: HashMap<ItemId, (ItemId, Row, ScreenPin)>,
    fills: HashMap<Row, (CoverRect, Option<usize>)>,
    layers: HashMap<Row, u8>,
    visible: HashMap<Row, Visible>,
    reveals: HashMap<Row, RevealRec>,
    popups: Vec<PopupRec>,
    tooltips: Vec<TooltipRec>,
    /// The `TOOLTIP` region under the pointer — (element, control, binding generation) — and
    /// whether its tooltip was spent (pressed or timed out: it comes back only after leaving).
    tip_hover: Option<(ItemId, NodeRef, u32, bool)>,
    pub edit: bool,
    pub modal: Option<ItemId>,
    pub capture: Option<ItemId>,
    /// Item ids granted to Content for the elements it declares (`shell::declare`).
    pub grants: crate::shell::declare::ItemGrants,
    /// Which target each element took the keyboard from, for `Dismiss` (`05d` §7).
    restore: HashMap<ItemId, Target>,
    /// The file pickers open and the choices waiting for the Program (DS-42).
    pub files: crate::shell::files::Files,
    /// The control the tutorial's cut-out shows (DS-41).
    highlight: Option<HighlightRec>,
    /// Where the cut-out was last placed: the screen workspace and the hole (logical px).
    highlight_placed: Option<(u8, [f32; 4])>,
    /// The dim's four rows in each screen workspace that showed it, kept for the next time.
    highlight_rows: Vec<(u8, [Row; 4])>,
    /// Pinned elements whose box the Stage clamped to the usable rectangle (DS-46): their own
    /// size and the size the Stage gave them, item units.
    clamped: HashMap<Row, ([f32; 2], [f32; 2])>,
    /// The tutorial's gate (`ShellRequest::Gate`, TU26; DS-52): the elements that take presses,
    /// each with the one node it takes them on, if any.
    pub gate: Option<Vec<(ItemId, Option<NodeRef>)>>,
    /// Elements placed against program windows (`ShellRequest::PinToWindow`, DS-74); a few at
    /// most.
    window_pins: Vec<WindowPinRec>,
    /// Program windows that belong to another (a dialog and its parent; DS-96, `program_asks`).
    pub(crate) parents: Vec<crate::shell::program_asks::ParentRec>,
    /// Something that can move a window with an element pinned to it, as it shows, changed since
    /// the elements were last placed: such a window's or element's box or visibility (rows with
    /// `pl_flags::ANCHORED`, seen by `damage_row`), the camera, rectangle or workspace of a view
    /// that shows one, an output's size. They are placed again before the next screen layer is
    /// composed; while it is clear nothing runs for them.
    pub pins_due: bool,
}

/// The intersection of two rectangles (x, y, w, h), when they overlap.
fn meet(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// The size (item units) and the box on screen (x, y, w, h, logical px) of an element of its own
/// size `own` pinned by `pin` in the usable rectangle `area` (DS-46): its size times the pin's
/// scale, no larger than the rectangle, and the box moved inside it where the pin's offset would
/// put part of it outside.
fn pinned_box(pin: &ScreenPin, own: [f32; 2], area: [f32; 4]) -> ([f32; 2], [f32; 4]) {
    let s = pin.scale.max(1e-6);
    let size = [
        own[0].min(area[2].max(1.0) / s),
        own[1].min(area[3].max(1.0) / s),
    ];
    let b = pin.place(size, area);
    let x = b[0].clamp(area[0], (area[0] + area[2] - b[2]).max(area[0]));
    let y = b[1].clamp(area[1], (area[1] + area[3] - b[3]).max(area[1]));
    (size, [x, y, b[2], b[3]])
}

/// The dim around a cut-out `hole` inside `area` (x, y, w, h): above it and below it across the
/// whole area, then left and right of it at its height. A box may be empty (the hole at an edge).
fn dim_boxes(hole: [f32; 4], area: [f32; 4]) -> [[f32; 4]; 4] {
    let [x, y, w, h] = hole;
    let (x1, y1) = (x + w, y + h);
    let [ax, ay, aw, ah] = area;
    let (ax1, ay1) = (ax + aw, ay + ah);
    [
        [ax, ay, aw, y - ay],
        [ax, y1, aw, ay1 - y1],
        [ax, y, x - ax, h],
        [x1, y, ax1 - x1, h],
    ]
}

impl Screen {
    /// Extend this one frame's roots with the live chains anchored to them.
    /// Popups can move to a different owner between a request and its draw.
    pub(crate) fn include_popups(&self, roots: &mut std::collections::BTreeSet<ItemId>) {
        loop {
            let count = roots.len();
            for p in &self.popups {
                if roots.contains(&p.anchor) {
                    roots.insert(p.popup);
                }
            }
            if roots.len() == count {
                break;
            }
        }
    }
}

impl<H: Host> Stage<H> {
    /// The output's rectangle in logical px: the whole output, or its usable part.
    pub(crate) fn screen_rect(&self, output: usize, rect: CoverRect) -> Option<[f32; 4]> {
        let d = &self.outputs.get(output)?.desc;
        let whole = [
            0.0,
            0.0,
            d.width as f32 / d.scale.max(1e-3),
            d.height as f32 / d.scale.max(1e-3),
        ];
        Some(match rect {
            CoverRect::Output => whole,
            CoverRect::Usable => self
                .screen
                .usable
                .get(output)
                .copied()
                .flatten()
                .unwrap_or(whole),
        })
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
    /// filling elements keep the whole usable rectangle.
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
        self.view_work_area(v, 0.0).map_or([0.0; 2], |(offset, _)| offset)
    }

    /// Camera centre minus the centre of the visible work area in world units,
    /// and its width and height along the view's axes. New editors can fit the
    /// same rectangle camera-follow uses. Editors with controls near the
    /// lower edge can leave room for the hover toolbar in logical pixels.
    pub fn view_work_area(
        &self,
        v: u32,
        reserve_bottom: f32,
    ) -> Option<([f64; 2], [f64; 2])> {
        let view = self.shell.views.get(v as usize)?;
        let o = view.output as usize;
        let mut r = self.work_rect(o)?;
        r[3] -= reserve_bottom.max(0.0).min((r[3] - 1.0).max(0.0));
        let out = self.outputs.get(o)?;
        let s = f64::from(out.desc.scale.max(1e-3));
        let t = view.target;
        let x0 = (f64::from(r[0]) * s).max(f64::from(t.x0));
        let y0 = (f64::from(r[1]) * s).max(f64::from(t.y0));
        let x1 = (f64::from(r[0] + r[2]) * s).min(f64::from(t.x1));
        let y1 = (f64::from(r[1] + r[3]) * s).min(f64::from(t.y1));
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
            return None;
        }
        let ppu = view.px_per_unit().max(1e-12);
        let (u, w) = (
            (f64::from(t.x0) + f64::from(t.width()) * 0.5 - (x0 + x1) * 0.5) / ppu,
            (f64::from(t.y0) + f64::from(t.height()) * 0.5 - (y0 + y1) * 0.5) / ppu,
        );
        let (sn, c) = f64::from(view.camera.rot).sin_cos();
        Some((
            [c * u - sn * w, sn * u + c * w],
            [(x1 - x0) / ppu, (y1 - y0) / ppu],
        ))
    }

    /// The edit mode or a usable rectangle changed: a camera that follows an item slides to its
    /// new place in the work rectangle.
    fn work_rect_changed(&mut self) {
        self.follows_moved();
    }

    fn output_shows_workspace(&self, output: usize, workspace: u8) -> bool {
        self.outputs.get(output).is_some_and(|out| {
            out.views.iter().any(|&v| {
                let view = &self.shell.views[v as usize];
                view.workspace == workspace && !view.preview
            })
        })
    }

    /// The first output with a view of `workspace` (a preview of it does not count, DS-76).
    pub(crate) fn output_of_workspace(&self, workspace: u8) -> Option<usize> {
        (0..self.outputs.len()).find(|&o| self.output_shows_workspace(o, workspace))
    }

    /// The preferred output when it shows this row's workspace, otherwise a display that
    /// still shows it. Two displays can share a workspace at different sizes.
    pub fn output_for_row(&self, row: Row, preferred: Option<usize>) -> Option<usize> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        preferred
            .filter(|&o| self.output_shows_workspace(o, ws))
            .or_else(|| self.output_of_workspace(ws))
    }

    /// Whether `workspace` holds pinned elements (a screen workspace).
    pub(crate) fn is_screen_workspace(&self, workspace: u8) -> bool {
        self.screen.canvas_of.contains_key(&workspace)
    }

    /// The canvas workspace whose pinned elements screen workspace `workspace` holds, if it is one
    /// with a canvas of its own.
    pub(crate) fn screen_canvas(&self, workspace: u8) -> Option<u8> {
        self.screen
            .canvas_of
            .get(&workspace)
            .copied()
            .filter(|&c| c != workspace)
    }

    /// Registers `screen` as the workspace of the pinned elements of the canvas workspace that
    /// output `output` shows (`add_overlay_view`).
    pub(crate) fn note_screen_workspace(&mut self, output: usize, screen: u8) {
        let canvas = self.outputs.get(output).and_then(|out| {
            out.views
                .iter()
                .rev()
                .map(|&v| &self.shell.views[v as usize])
                .find(|v| !v.is_overlay())
                .map(|v| v.workspace)
        });
        match canvas {
            Some(canvas) if canvas != screen && !self.screen.companion.contains_key(&canvas) => {
                self.screen.companion.insert(canvas, screen);
                self.screen.canvas_of.insert(screen, canvas);
            }
            _ => {
                self.screen.canvas_of.entry(screen).or_insert(screen);
            }
        }
    }

    /// The screen workspace of canvas workspace `canvas`, made (empty, shown by no view) when it
    /// has none.
    fn make_companion(&mut self, canvas: u8) -> u8 {
        if let Some(&s) = self.screen.companion.get(&canvas) {
            return s;
        }
        let s = self.add_workspace();
        self.screen.companion.insert(canvas, s);
        self.screen.canvas_of.insert(s, canvas);
        s
    }

    /// Output `o`'s canvas shows `canvas` now instead of `old` (DS-54): its screen layer shows the
    /// pinned elements of `canvas`, placed for this output. The overlay view that showed `old`'s
    /// screen is pointed at `canvas`'s (made, empty, when `canvas` has none, so no view is made or
    /// dropped per switch); an output with no screen layer gets one only when `canvas` has pinned
    /// elements. Returns the overlay view pointed elsewhere and the screen it showed.
    pub(crate) fn screen_follows_canvas(
        &mut self,
        o: usize,
        old: u8,
        canvas: u8,
    ) -> Option<(u32, u8)> {
        self.unsplit_screen(o);
        let old_screen = self.screen.companion.get(&old).copied();
        let overlay = old_screen.and_then(|s| {
            self.outputs.get(o)?.views.iter().copied().find(|&v| {
                self.shell.views[v as usize].is_overlay()
                    && self.shell.views[v as usize].workspace == s
            })
        });
        let moved = match (overlay, old_screen) {
            (Some(view), Some(s)) => {
                let new = self.make_companion(canvas);
                self.point_view(view, new);
                Some((view, s))
            }
            _ => {
                if let Some(&s) = self.screen.companion.get(&canvas) {
                    self.add_overlay_view(o, s);
                }
                None
            }
        };
        self.screen_resized(o);
        moved
    }

    /// After a workspace switch (DS-54): an open popup that no view shows, or whose control none
    /// shows, closes (Content hears it dismissed), and an element no view shows no longer takes
    /// the keys (a modal, a capture, a file picker's: it cannot be seen, so it cannot be answered).
    pub(crate) fn screen_unshown(&mut self) {
        let shown = |s: &Self, item: ItemId| s.item_row(item).is_none_or(|r| s.row_shown(r));
        let gone: Vec<ItemId> = self
            .screen
            .popups
            .iter()
            .filter(|p| !shown(self, p.popup) || !shown(self, p.anchor))
            .map(|p| p.popup)
            .collect();
        if !gone.is_empty() {
            self.screen.popups.retain(|p| !gone.contains(&p.popup));
            for popup in gone {
                self.set_visible(popup, Visible::Shown(false));
                self.send_ui(UiEvent::PopupDismissed { popup });
            }
        }
        if self.screen.modal.is_some_and(|m| !shown(self, m)) {
            self.screen.modal = None;
        }
        if self.screen.capture.is_some_and(|c| !shown(self, c)) {
            self.screen.capture = None;
        }
    }

    /// The screen workspace of canvas workspace `canvas`, made with an overlay view on every output
    /// that shows the canvas when it is first needed.
    pub(crate) fn ensure_companion(&mut self, canvas: u8) -> u8 {
        if let Some(&s) = self.screen.companion.get(&canvas) {
            return s;
        }
        let s = self.make_companion(canvas);
        for o in 0..self.outputs.len() {
            let shows = self.outputs[o].views.iter().any(|&v| {
                !self.shell.views[v as usize].is_overlay()
                    && !self.is_strip(v)
                    && self.shell.views[v as usize].workspace == canvas
            });
            if shows {
                self.add_overlay_view(o, s);
            }
        }
        s
    }

    /// The screen workspace an element of `row`'s workspace is pinned into.
    pub(crate) fn screen_for(&mut self, row: Row) -> u8 {
        let ws = self.shell.placements.workspace[row as usize];
        if self.is_screen_workspace(ws) {
            ws
        } else {
            self.ensure_companion(ws)
        }
    }

    /// A rectangle of the output that shows a screen workspace.
    fn screen_area(&self, workspace: u8, rect: CoverRect) -> Option<[f32; 4]> {
        self.screen_rect(self.output_of_workspace(workspace)?, rect)
    }

    /// Puts a placement's box at a rectangle of its workspace (logical px for a screen
    /// workspace): an item gets a `Configure` when its size changes, a window a new size.
    fn set_row_box(&mut self, row: Row, r: [f32; 4]) {
        let h = self.shell.placements.half_ext[row as usize];
        let size = [r[2].max(1.0), r[3].max(1.0)];
        let centre = [f64::from(r[0] + r[2] * 0.5), f64::from(r[1] + r[3] * 0.5)];
        if (2.0 * h[0] - size[0]).abs() > 0.01 || (2.0 * h[1] - size[1]).abs() > 0.01 {
            self.resize_row(row, size, centre);
        } else {
            self.move_row(row, centre[0], centre[1]);
        }
    }

    /// Places a pinned element by its fill or its pin, in the screen that shows it. A pinned box
    /// stays inside the usable rectangle (DS-46): after the pin's scale, a box larger than the
    /// rectangle is given the rectangle's size — the row is resized, so Content hears `Configure`
    /// at that size and can lay the element out for it (a toolbar overflowing into a "More
    /// controls" popup) — and one its offset puts partly outside is moved in. The element's own
    /// size comes back when there is room for it again.
    pub(crate) fn place_pinned(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize];
        if let Some(&(rect, preferred)) = self.screen.fills.get(&row) {
            if let Some(o) = self.output_for_row(row, preferred)
                && let Some(r) = self.screen_rect(o, rect)
            {
                self.set_row_box(row, r);
            }
            return;
        }
        let (Some(&pin), Some(area)) = (
            self.screen.pins.get(&row),
            self.screen_area(ws, CoverRect::Usable),
        ) else {
            return;
        };
        let h = self.shell.placements.half_ext[row as usize];
        let now = [2.0 * h[0], 2.0 * h[1]];
        let same =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() <= 0.01 && (a[1] - b[1]).abs() <= 0.01;
        let own = match self.screen.clamped.get(&row) {
            Some(&(own, given)) if same(given, now) => own,
            _ => now,
        };
        let (size, b) = pinned_box(&pin, own, area);
        if same(size, own) {
            self.screen.clamped.remove(&row);
        } else {
            self.screen.clamped.insert(row, (own, size));
        }
        let pl = &mut self.shell.placements;
        if pl.resolved[row as usize].scale != pin.scale {
            pl.resolved[row as usize].scale = pin.scale;
            pl.refresh_bounds(row);
        }
        let centre = [f64::from(b[0] + b[2] * 0.5), f64::from(b[1] + b[3] * 0.5)];
        if same(size, now) {
            self.move_row(row, centre[0], centre[1]);
        } else {
            self.resize_row(row, size, centre);
        }
    }

    /// Moves pinned element `row`'s pin and places it again, as a drag of it does, with no
    /// restack; `false` when it is not pinned (DS-81's follower, moved each turn the pointer does).
    pub(crate) fn move_pin(&mut self, row: Row, pin: ScreenPin) -> bool {
        match self.screen.pins.get_mut(&row) {
            Some(p) => {
                *p = pin;
                self.place_pinned(row);
                true
            }
            None => false,
        }
    }

    /// An output changed size or usable rectangle: the pinned elements of its screens are placed
    /// again.
    pub(crate) fn screen_resized(&mut self, output: usize) {
        self.window_pins_moved();
        self.previews_resized(output);
        let mut rows: Vec<Row> = self
            .screen
            .pins
            .keys()
            .chain(self.screen.fills.keys())
            .copied()
            .collect();
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            let preferred = self.screen.fills.get(&row).and_then(|f| f.1);
            if preferred == Some(output) || self.output_for_row(row, preferred) == Some(output) {
                self.place_pinned(row);
            }
        }
    }

    /// Pins a placement to the screen of the output that shows its workspace (`Some`), or lets
    /// it go back to the canvas at the world point under where it shows (`None`).
    pub fn pin_row(&mut self, row: Row, pin: Option<ScreenPin>) {
        if row as usize >= self.shell.placements.workspace.len() {
            return;
        }
        match pin {
            Some(pin) if pin.is_valid() => {
                self.unpin_from_window(row);
                let s = self.screen_for(row);
                if self.shell.placements.workspace[row as usize] != s {
                    self.move_row_to_workspace(row, s);
                }
                self.screen.pins.insert(row, pin);
                self.place_pinned(row);
                self.restack(row);
            }
            Some(_) => self.counters.requests_ignored += 1,
            None => {
                self.unpin_from_window(row);
                self.unpin_row(row);
            }
        }
    }

    /// Lets a pinned element go back to its canvas, where it shows now.
    fn unpin_row(&mut self, row: Row) {
        self.screen.pins.remove(&row);
        self.screen.fills.remove(&row);
        let ws = self.shell.placements.workspace[row as usize];
        let Some(&canvas) = self.screen.canvas_of.get(&ws).filter(|&&c| c != ws) else {
            return;
        };
        let p = self.shell.placements.resolved[row as usize].pos;
        let world = self.output_of_workspace(ws).and_then(|o| {
            let scale = f64::from(self.outputs[o].desc.scale.max(1e-3));
            let view = self.outputs[o].views.iter().rev().copied().find(|&v| {
                !self.shell.views[v as usize].is_overlay()
                    && self.shell.views[v as usize].workspace == canvas
            })?;
            Some(self.view_point(view, [p[0] * scale, p[1] * scale]))
        });
        self.move_row_to_workspace(row, canvas);
        let pl = &mut self.shell.placements;
        if pl.resolved[row as usize].scale != 1.0 {
            pl.resolved[row as usize].scale = 1.0;
            pl.refresh_bounds(row);
        }
        let w = world.unwrap_or([p[0], p[1]]);
        self.move_row(row, w[0], w[1]);
        self.restack(row);
    }

    /// An Area may borrow a pinned call panel. It keeps its native item,
    /// media tree, and owner. Releasing the run restores the exact old pin.
    pub(crate) fn trial_hud(&mut self, owner: ItemId, panel: Option<ItemId>) {
        if let Some((item, row, pin)) = self.screen.trial_huds.remove(&owner)
            && self.item_row(item) == Some(row)
        {
            self.screen.pins.insert(row, pin);
            self.place_pinned(row);
        }
        let Some(item) = panel else {
            return;
        };
        let Some(row) = self.item_row(item) else {
            return;
        };
        let Some(old) = self.row_pin(row) else {
            return;
        };
        if self.screen.trial_huds.values().any(|(_, r, _)| *r == row) {
            return;
        }
        self.screen.trial_huds.insert(owner, (item, row, old));
        self.screen.pins.insert(
            row,
            ScreenPin {
                anchor: [1., 0.],
                offset: [-12., 12.],
                scale: 0.65,
            },
        );
        self.place_pinned(row);
    }

    /// The pin of a pinned element, if it has one.
    pub fn row_pin(&self, row: Row) -> Option<ScreenPin> {
        self.screen.pins.get(&row).copied()
    }

    /// `ShellRequest::Pin`.
    pub fn set_item_pin(&mut self, item: ItemId, pin: Option<ScreenPin>) {
        match self.item_row(item) {
            Some(row) => self.pin_row(row, pin),
            None => self.counters.requests_ignored += 1,
        }
    }

    /// Pins a program window to the screen, or lets it go.
    pub fn set_window_pin(&mut self, window: lince_wire::WindowId, pin: Option<ScreenPin>) {
        if let Some(row) = self.window_row(window) {
            self.pin_row(row, pin);
        }
    }

    /// The element's box fills the usable rectangle or the output of its screen (`Some`: pinned
    /// first if it is not), or is its own again, pinned where it is.
    pub fn fill_row(&mut self, row: Row, fill: Option<CoverRect>) {
        self.fill_row_on(row, fill, None);
    }

    /// Like `fill_row`, using the requested display's rectangle while it shows this workspace.
    pub fn fill_row_on(&mut self, row: Row, fill: Option<CoverRect>, output: Option<usize>) {
        if row as usize >= self.shell.placements.workspace.len() {
            return;
        }
        match fill {
            Some(rect) => {
                self.unpin_from_window(row);
                let ws = self.shell.placements.workspace[row as usize];
                if !self.is_screen_workspace(ws) {
                    self.pin_row(row, Some(ScreenPin::at([0.0, 0.0])));
                }
                self.screen.fills.insert(row, (rect, output));
                self.place_pinned(row);
            }
            None => {
                if self.screen.fills.remove(&row).is_some() {
                    let ws = self.shell.placements.workspace[row as usize];
                    let pl = &self.shell.placements;
                    let (p, h) = (pl.resolved[row as usize].pos, pl.half_ext[row as usize]);
                    if let Some(area) = self.screen_area(ws, CoverRect::Usable) {
                        let pin = ScreenPin::at([0.0, 0.0]).moved_to(
                            [p[0] as f32 - h[0], p[1] as f32 - h[1]],
                            [2.0 * h[0], 2.0 * h[1]],
                            area,
                        );
                        self.screen.pins.insert(row, pin);
                    }
                }
            }
        }
    }

    /// `ShellRequest::Fill`.
    pub fn set_item_fill(&mut self, item: ItemId, fill: Option<CoverRect>) {
        match self.item_row(item) {
            Some(row) => self.fill_row(row, fill),
            None => self.counters.requests_ignored += 1,
        }
    }

    /// `ShellRequest::Cover` (shorthand): fill and layer; the output is the one that shows the
    /// element's workspace.
    pub fn cover(&mut self, item: ItemId, _output: u8, rect: CoverRect, layer: u8) {
        let Some(row) = self.item_row(item) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.screen.layers.insert(row, layer);
        self.fill_row(row, Some(rect));
        self.restack(row);
    }

    /// The stacking layer of a placement: above every placement of a lower or equal layer of its
    /// workspace, below the higher ones (`05m` §10; the `screen::layer` values are defaults).
    pub fn set_row_layer(&mut self, row: Row, layer: u8) {
        if row as usize >= self.shell.placements.workspace.len() {
            return;
        }
        self.place_at_layer(row, layer.min(lince_wire::screen::layer::TUTORIAL));
    }

    /// Puts a row in `layer` at the top of that layer, whatever the layer (the Stage's own use).
    pub(crate) fn place_at_layer(&mut self, row: Row, layer: u8) {
        self.screen.layers.insert(row, layer);
        self.restack(row);
    }

    /// `ShellRequest::Layer` (and the layer of a `Popup` or a `Declare`).
    pub fn set_layer(&mut self, item: ItemId, layer: u8) {
        if let Some(row) = self.item_row(item) {
            self.set_row_layer(row, layer);
        }
    }

    /// The stacking layer of a program window.
    pub fn set_window_layer(&mut self, window: lince_wire::WindowId, layer: u8) {
        if let Some(row) = self.window_row(window) {
            self.set_row_layer(row, layer);
        }
    }

    /// The layer of a placement (0 unless set).
    pub(crate) fn row_layer(&self, row: Row) -> u8 {
        self.screen.layers.get(&row).copied().unwrap_or(0)
    }

    /// Puts a row at the top of its layer in its workspace's stacking order.
    pub(crate) fn restack(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize] as usize;
        let Some(w) = self.shell.workspaces.get(ws) else {
            return;
        };
        let layer = self.row_layer(row);
        let at = w
            .z_list
            .iter()
            .filter(|&&r| r != row && self.row_layer(r) <= layer)
            .count();
        self.shell.place_in_stack(row, at);
        let b = crate::geom::Rect::from_xywh(
            0.0,
            0.0,
            2.0 * self.shell.placements.half_ext[row as usize][0],
            2.0 * self.shell.placements.half_ext[row as usize][1],
        );
        self.damage_row(row, &b);
    }

    /// A gesture moved or resized a pinned element: its pin keeps its anchor and takes the offset
    /// of where it was dropped, so the next resize of the screen keeps it there. Returns the new
    /// pin (what the Stage saves), or `None` for an element that is not pinned.
    pub(crate) fn pinned_moved(&mut self, row: Row) -> Option<ScreenPin> {
        if self.window_pin_moved(row) {
            return None;
        }
        let pin = *self.screen.pins.get(&row)?;
        if self.screen.fills.contains_key(&row) {
            return Some(pin);
        }
        let ws = self.shell.placements.workspace[row as usize];
        let area = self.screen_area(ws, CoverRect::Usable)?;
        let pl = &self.shell.placements;
        let (p, h) = (pl.resolved[row as usize].pos, pl.half_ext[row as usize]);
        let s = pin.scale;
        let moved = pin.moved_to(
            [p[0] as f32 - h[0] * s, p[1] as f32 - h[1] * s],
            [2.0 * h[0], 2.0 * h[1]],
            area,
        );
        self.screen.pins.insert(row, moved);
        Some(moved)
    }

    /// The visibility rule an item was given, if any.
    pub(crate) fn screen_visible(&self, item: ItemId) -> Option<Visible> {
        self.item_row(item)
            .and_then(|row| self.screen.visible.get(&row).copied())
    }

    /// `ShellRequest::Visible`: replaces the element's rule (a reveal included).
    pub fn set_visible(&mut self, item: ItemId, visible: Visible) {
        if let Some(row) = self.item_row(item) {
            self.set_row_visible(row, visible);
        }
    }

    /// The visibility rule of any placement (a program window as much as an item). A removed
    /// element takes none (DS-36).
    pub fn set_row_visible(&mut self, row: Row, visible: Visible) {
        if self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & crate::shell::placements::pl_flags::REMOVED != 0)
        {
            return;
        }
        self.screen.reveals.remove(&row);
        self.screen.visible.insert(row, visible);
        self.apply_visible(row);
    }

    fn apply_visible(&mut self, row: Row) {
        let Some(v) = self.screen.visible.get(&row).copied() else {
            return;
        };
        let shown = match v {
            Visible::Always => true,
            Visible::EditMode => self.screen.edit,
            Visible::Shown(b) => b,
        };
        let shown = shown && !self.hidden_with_window(row) && !self.held_hidden(row);
        if self.shell.placements.hidden(row) == shown {
            self.set_hidden(row, !shown);
        }
    }

    /// Shows `row` again after the Stage stopped hiding it for a reason of its own (a compact
    /// group's member shown again, a scratch item called): its visibility rule decides when it has
    /// one, else it shows.
    pub(crate) fn show_row(&mut self, row: Row) {
        if self.screen.visible.contains_key(&row) {
            self.apply_visible(row);
        } else if self.screen.reveals.contains_key(&row) {
            self.update_reveals(now_ns());
        } else {
            self.set_hidden(row, false);
        }
    }

    /// `ShellRequest::Reveal`: shown while the pointer is over `trigger` or the element, hidden
    /// `hide_ms` after it leaves both; kept while edit mode is on or the keyboard is on either.
    pub fn set_reveal(&mut self, item: ItemId, trigger: ItemId, hide_ms: u32) {
        let Some(row) = self.item_row(item).filter(|&r| {
            self.shell.placements.flags[r as usize] & crate::shell::placements::pl_flags::REMOVED
                == 0
        }) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.screen.visible.remove(&row);
        self.screen.reveals.insert(
            row,
            RevealRec {
                trigger,
                hide_ms,
                over: false,
                until: None,
            },
        );
        self.update_reveals(now_ns());
    }

    /// The trigger of revealed element `item`, if it is one: elements revealed by one trigger keep
    /// each other shown (the toolbar and the bell beside it, the Program's P-69).
    fn reveal_trigger_of(&self, item: Option<ItemId>) -> Option<ItemId> {
        let row = self.item_row(item?)?;
        self.screen.reveals.get(&row).map(|r| r.trigger)
    }

    /// The pointer moved over `hit` (the topmost element under it, if any): revealed elements
    /// note whether it is over them, their trigger or another element their trigger reveals.
    pub(crate) fn reveal_hover(&mut self, hit: Option<ItemId>, now: Ns) {
        if self.screen.reveals.is_empty() {
            return;
        }
        let sibling = self.reveal_trigger_of(hit);
        let rows: Vec<Row> = self.screen.reveals.keys().copied().collect();
        for row in rows {
            let item = match self.shell.placements.content.get(row as usize) {
                Some(ContentRef::Native(i)) => Some(*i),
                _ => None,
            };
            let Some(r) = self.screen.reveals.get_mut(&row) else {
                continue;
            };
            let over = hit.is_some()
                && (hit == item || hit == Some(r.trigger) || sibling == Some(r.trigger));
            if r.over && !over {
                r.until = Some(now + Ns::from(r.hide_ms) * 1_000_000);
            }
            if over {
                r.until = None;
            }
            r.over = over;
        }
        self.update_reveals(now);
    }

    /// Shows or hides each revealed element by its state: once per turn, and on every change.
    pub(crate) fn update_reveals(&mut self, now: Ns) {
        if self.screen.reveals.is_empty() {
            return;
        }
        let focus = match self.seat.router.focus() {
            Target::Native(i) => Some(i),
            _ => None,
        };
        let sibling = self.reveal_trigger_of(focus);
        let recs: Vec<(Row, RevealRec)> =
            self.screen.reveals.iter().map(|(r, v)| (*r, *v)).collect();
        for (row, mut r) in recs {
            let item = match self.shell.placements.content.get(row as usize) {
                Some(ContentRef::Native(i)) => Some(*i),
                _ => None,
            };
            if r.until.is_some_and(|u| now >= u) {
                r.until = None;
                self.screen.reveals.insert(row, r);
            }
            let keyboard = focus.is_some()
                && (focus == item || focus == Some(r.trigger) || sibling == Some(r.trigger));
            let shown = (self.screen.edit || keyboard || r.over || r.until.is_some())
                && !self.hidden_with_window(row)
                && !self.held_hidden(row);
            if (row as usize) < self.shell.placements.flags.len()
                && self.shell.placements.hidden(row) == shown
            {
                self.set_hidden(row, !shown);
            }
        }
    }

    /// When a revealed element hides next, if one is waiting to.
    pub(crate) fn reveal_deadline(&self) -> Option<Ns> {
        self.screen.reveals.values().filter_map(|r| r.until).min()
    }

    /// Edit mode on or off: pointer gestures by mode, edit-mode elements shown or hidden in the
    /// same frame, Content told (`UiEvent::Mode`).
    pub fn set_edit_mode(&mut self, on: bool) {
        if !on && self.screen.edit && !self.spatial_may_leave_edit() {
            return;
        }
        self.set_mode(if on {
            crate::input::gesture::Mode::Edit
        } else {
            crate::input::gesture::Mode::Normal
        });
        if self.screen.edit == on {
            return;
        }
        self.screen.edit = on;
        let rows: Vec<Row> = self
            .screen
            .visible
            .iter()
            .filter(|(_, v)| **v == Visible::EditMode)
            .map(|(r, _)| *r)
            .collect();
        for row in rows {
            self.apply_visible(row);
        }
        self.update_reveals(now_ns());
        self.work_rect_changed();
        self.send_ui(UiEvent::Mode { edit: on });
        self.area_watch_follow();
    }

    /// Keyboard focus moved from `from` to native item `to` (the Stage's decision or Content's):
    /// `to` remembers where to give it back when it is dismissed.
    pub(crate) fn note_focus_taken(&mut self, from: Target, to: Target) {
        if from != to {
            self.cancel_hand();
            self.recent_used(to);
        }
        if let Target::Native(item) = to
            && from != to
        {
            self.screen.restore.insert(item, from);
        }
    }

    /// `ShellRequest::Dismiss`: hides a shown element and gives keyboard focus back to what had it
    /// before the element took it (`05d` §7), passing over targets that are hidden by now.
    pub fn dismiss(&mut self, item: ItemId) {
        self.set_visible(item, Visible::Shown(false));
        if self.screen.modal == Some(item) {
            self.screen.modal = None;
        }
        if self.seat.router.focus() == Target::Native(item) {
            let mut back = self
                .screen
                .restore
                .get(&item)
                .copied()
                .unwrap_or(self.seat.before);
            for _ in 0..8 {
                let Target::Native(i) = back else {
                    break;
                };
                if i == item
                    || self
                        .item_row(i)
                        .is_some_and(|r| !self.shell.placements.hidden(r))
                {
                    break;
                }
                back = self.screen.restore.get(&i).copied().unwrap_or(Target::None);
            }
            if back == Target::Native(item) {
                back = Target::None;
            }
            self.set_focus(back, false);
        }
    }

    /// `ShellRequest::Gate` (TU26–TU28, DS-52): while `Some`, only the listed elements take presses
    /// (and anywhere `NAVIGATE` regions, scrollers, pans, zooms and program windows); keyboard focus
    /// on an unlisted element is cleared, and the selection keeps only listed elements and windows.
    /// `None` lifts it.
    pub fn set_gate(&mut self, allow: Option<Vec<(ItemId, Option<NodeRef>)>>) {
        self.cancel_kanban_drag();
        let listed: Option<Vec<ItemId>> =
            allow.as_ref().map(|a| a.iter().map(|(i, _)| *i).collect());
        self.screen.gate = allow;
        let Some(listed) = listed else {
            return;
        };
        if let Target::Native(item) = self.seat.router.focus()
            && !listed.contains(&item)
        {
            self.set_focus(Target::None, false);
        }
        let pl = &self.shell.placements;
        let keep: Vec<Row> = self
            .seat
            .selection
            .rows()
            .iter()
            .copied()
            .filter(|&r| match pl.content.get(r as usize) {
                Some(ContentRef::Native(i)) => listed.contains(i),
                Some(ContentRef::Window(_)) => true,
                _ => false,
            })
            .collect();
        if keep.len() != self.seat.selection.rows().len() && self.set_selected(&keep) {
            self.selection_changed();
        }
    }

    /// The item that takes keys before the focus: a capture (step 1), else a modal (step 5).
    pub(crate) fn key_owner(&self) -> Option<ItemId> {
        self.screen.capture.or(self.screen.modal)
    }

    /// Element `item` (row `row`) was removed (DS-36): every screen rule it had or was part of
    /// goes — its pin, fill, layer, visibility and reveal; it no longer captures or holds a modal;
    /// a popup or tooltip it was, or was the anchor of, closes (Content hears a dismissed popup and
    /// a tooltip that is off); focus is never given back to it. An element it revealed is shown
    /// always from now on (the scene's rule for a lost trigger, J-23): those rows are returned.
    pub(crate) fn screen_forget(&mut self, row: Row, item: ItemId) -> Vec<Row> {
        self.trial_hud(item, None);
        self.screen.trial_huds.retain(|_, (_, r, _)| *r != row);
        self.close_file_picker(item);
        self.drop_window_pin(item);
        self.drop_previews_of(item);
        self.drop_holes_of(item);
        self.screen.pins.remove(&row);
        self.screen.fills.remove(&row);
        self.screen.layers.remove(&row);
        self.screen.visible.remove(&row);
        self.screen.reveals.remove(&row);
        if self.screen.capture == Some(item) {
            self.screen.capture = None;
        }
        if self.screen.modal == Some(item) {
            self.screen.modal = None;
        }
        let orphans: Vec<Row> = self
            .screen
            .reveals
            .iter()
            .filter(|(_, r)| r.trigger == item)
            .map(|(&r, _)| r)
            .collect();
        for &r in &orphans {
            self.set_row_visible(r, Visible::Always);
        }
        let popups: Vec<PopupRec> = self
            .screen
            .popups
            .iter()
            .filter(|p| p.popup == item || p.anchor == item)
            .copied()
            .collect();
        self.screen
            .popups
            .retain(|p| p.popup != item && p.anchor != item);
        for p in popups {
            if p.popup != item {
                self.set_visible(p.popup, Visible::Shown(false));
            }
            self.send_ui(UiEvent::PopupDismissed { popup: p.popup });
        }
        while let Some(k) = self
            .screen
            .tooltips
            .iter()
            .position(|t| t.tip == item || t.anchor == item)
        {
            self.hide_tooltip_at(k, true);
        }
        if self.screen.tip_hover.is_some_and(|(i, ..)| i == item) {
            self.screen.tip_hover = None;
        }
        self.screen.restore.remove(&item);
        orphans
    }

    /// `ShellRequest::Tooltip`: shows `tip` above control `node` of `anchor`, following it.
    #[allow(
        clippy::too_many_arguments,
        reason = "the fields of one tooltip request"
    )]
    pub fn show_tooltip(
        &mut self,
        tip: ItemId,
        anchor: ItemId,
        node: NodeRef,
        slot: u32,
        rect: [f32; 4],
        size: [f32; 2],
        anchored: bool,
    ) {
        let (Some(row), Some(anchor_row)) = (self.item_row(tip), self.item_row(anchor)) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.unpin_from_window(row);
        let s = self.screen_for(anchor_row);
        if self.shell.placements.workspace[row as usize] != s {
            self.move_row_to_workspace(row, s);
        }
        let until = (!anchored).then(|| now_ns() + lince_wire::screen::TOOLTIP_NS);
        self.screen.tooltips.retain(|t| t.tip != tip);
        self.screen.tooltips.push(TooltipRec {
            tip,
            anchor,
            node,
            slot,
            rect,
            size,
            anchored,
            until,
            placed: [f32::NAN; 4],
        });
        self.set_row_layer(row, lince_wire::screen::layer::TOOLTIP);
        self.set_row_visible(row, Visible::Shown(true));
        self.place_tooltips();
    }

    /// Places every shown tooltip against its control when the control moved; one whose
    /// control's element is hidden hides with it. Once per turn.
    pub(crate) fn place_tooltips(&mut self) {
        let mut k = 0;
        while k < self.screen.tooltips.len() {
            let t = self.screen.tooltips[k];
            let anchor_gone = self
                .item_row(t.anchor)
                .is_none_or(|r| self.shell.placements.hidden(r));
            if anchor_gone {
                self.hide_tooltip_at(k, true);
                continue;
            }
            k += 1;
            let Some(row) = self.item_row(t.tip) else {
                continue;
            };
            let Some(o) = self.output_of_workspace(self.shell.placements.workspace[row as usize])
            else {
                continue;
            };
            let (Some(control), Some(area)) = (
                self.control_on_screen(o, t.anchor, t.slot, t.rect),
                self.screen_rect(o, CoverRect::Output),
            ) else {
                continue;
            };
            let r = place_tooltip(control, t.size, area, t.anchored);
            if r != t.placed {
                self.screen.tooltips[k - 1].placed = r;
                self.set_row_box(row, r);
            }
        }
    }

    /// Hides tooltip `k`; with `notify`, Content hears its control's tooltip is off.
    fn hide_tooltip_at(&mut self, k: usize, notify: bool) {
        let t = self.screen.tooltips.remove(k);
        self.set_visible(t.tip, Visible::Shown(false));
        if notify {
            self.send_ui(UiEvent::Tooltip {
                item: t.anchor,
                node: t.node,
                bind_gen: 0,
                on: false,
                by_keyboard: false,
            });
        }
    }

    /// The pointer is over `now` (a `TOOLTIP` region) or no such region: entering one tells
    /// Content, at once (no hover delay, TT10); leaving tells it and hides the tooltip shown for it.
    pub(crate) fn tooltip_hover(&mut self, now: Option<(ItemId, NodeRef, u32)>) {
        let was = self.screen.tip_hover;
        if let (Some((i, n, ..)), Some((j, m, _))) = (was, now)
            && i == j
            && n == m
        {
            return;
        }
        if let Some((item, node, bind_gen, spent)) = was {
            if !spent {
                self.send_ui(UiEvent::Tooltip {
                    item,
                    node,
                    bind_gen,
                    on: false,
                    by_keyboard: false,
                });
            }
            while let Some(k) = self
                .screen
                .tooltips
                .iter()
                .position(|t| t.anchor == item && t.node == node)
            {
                self.hide_tooltip_at(k, false);
            }
        }
        self.screen.tip_hover = now.map(|(i, n, g)| (i, n, g, false));
        if let Some((item, node, bind_gen)) = now {
            self.send_ui(UiEvent::Tooltip {
                item,
                node,
                bind_gen,
                on: true,
                by_keyboard: false,
            });
        }
    }

    /// A press: every tooltip hides (activation, TT14 as changed); the one under the pointer
    /// comes back only after the pointer leaves and returns.
    pub(crate) fn tooltips_pressed(&mut self) {
        if let Some((item, node, bind_gen, false)) = self.screen.tip_hover {
            self.send_ui(UiEvent::Tooltip {
                item,
                node,
                bind_gen,
                on: false,
                by_keyboard: false,
            });
            self.screen.tip_hover = Some((item, node, bind_gen, true));
            while let Some(k) = self
                .screen
                .tooltips
                .iter()
                .position(|t| t.anchor == item && t.node == node)
            {
                self.hide_tooltip_at(k, false);
            }
        }
        while !self.screen.tooltips.is_empty() {
            self.hide_tooltip_at(0, true);
        }
    }

    /// Tooltips whose 10 s ran out hide (TT12): once per turn.
    pub(crate) fn tooltip_tick(&mut self, now: Ns) {
        while let Some(k) = self
            .screen
            .tooltips
            .iter()
            .position(|t| t.until.is_some_and(|u| now >= u))
        {
            let t = self.screen.tooltips[k];
            if let Some((item, node, g, false)) = self.screen.tip_hover
                && item == t.anchor
                && node == t.node
            {
                self.screen.tip_hover = Some((item, node, g, true));
            }
            self.hide_tooltip_at(k, true);
        }
    }

    /// When a tooltip hides by itself next.
    pub(crate) fn tooltip_deadline(&self) -> Option<Ns> {
        self.screen.tooltips.iter().filter_map(|t| t.until).min()
    }

    /// `ShellRequest::Highlight`: the output that shows control `rect` of inner slot `slot` of
    /// `anchor` is dimmed except a cut-out over what shows of the control; `None` takes it away.
    pub fn set_highlight(&mut self, target: Option<(ItemId, u32, [f32; 4])>) {
        self.screen.highlight =
            target.map(|(anchor, slot, rect)| HighlightRec { anchor, slot, rect });
        self.place_highlight();
    }

    /// Places the dim around what shows of its control, when that changed: once per turn (pans,
    /// drags, scrolls, the control's element shown or hidden), and at a request. While nothing of
    /// the control shows — its element hidden or removed, scrolled or panned off — there is no dim.
    pub(crate) fn place_highlight(&mut self) {
        let want = self.screen.highlight.and_then(|h| self.highlight_hole(h));
        if want == self.screen.highlight_placed {
            return;
        }
        if let Some((was, _)) = self.screen.highlight_placed
            && want.is_none_or(|(s, _)| s != was)
            && let Some(&(_, rows)) = self.screen.highlight_rows.iter().find(|(w, _)| *w == was)
        {
            for r in rows {
                self.set_hidden(r, true);
            }
        }
        let shown_before = self.screen.highlight_placed.map(|(s, _)| s);
        self.screen.highlight_placed = want;
        let Some((s, hole)) = want else {
            return;
        };
        let Some(area) = self.screen_area(s, CoverRect::Output) else {
            return;
        };
        let rows = self.highlight_rows(s);
        if shown_before != Some(s) {
            self.stack_highlight(rows);
        }
        for (row, b) in rows.into_iter().zip(dim_boxes(hole, area)) {
            if b[2] <= 0.0 || b[3] <= 0.0 {
                self.set_hidden(row, true);
            } else {
                self.set_row_box(row, b);
                self.set_hidden(row, false);
            }
        }
    }

    /// The screen workspace of the output that shows the highlighted control, and the part of the
    /// control that shows there (logical px): its box through its node, its item and the view
    /// that shows it, cut by the clip its hit region names, by that view and by the output. `None`
    /// when nothing of it shows.
    fn highlight_hole(&mut self, h: HighlightRec) -> Option<(u8, [f32; 4])> {
        let row = self.item_row(h.anchor)?;
        if self.shell.placements.hidden(row) {
            return None;
        }
        let s = self.screen_for(row);
        let o = self.output_of_workspace(s)?;
        let mut hole = self.control_on_screen(o, h.anchor, h.slot, h.rect)?;
        let clip = self
            .items
            .get(h.anchor as usize)
            .and_then(|it| it.hits.newest())
            .and_then(|m| {
                m.regions()
                    .iter()
                    .find(|r| r.node == h.slot && r.rect == h.rect)
                    .map(|r| r.clip)
            });
        if let Some(clip) = clip.filter(|&c| c != 0)
            && let Some(&(node, rect, _)) = self.seat.clips.get(&clip)
        {
            hole = meet(hole, self.control_on_screen(o, h.anchor, node, rect)?)?;
        }
        let ws = self.shell.placements.workspace[row as usize];
        let view = self
            .outputs
            .get(o)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| {
                self.shell.views[v as usize].workspace == ws
                    && !self.shell.views[v as usize].preview
            })?;
        let v = &self.shell.views[view as usize];
        let k = v.px_per_logical.max(1e-3);
        let t = v.target;
        hole = meet(
            hole,
            [
                t.x0 as f32 / k,
                t.y0 as f32 / k,
                t.width() as f32 / k,
                t.height() as f32 / k,
            ],
        )?;
        hole = meet(hole, self.screen_rect(o, CoverRect::Output)?)?;
        Some((s, hole))
    }

    /// The dim's four rows in screen workspace `s`, made the first time: placements of the Stage's
    /// own with no content, which the Stage draws as flat boxes of their colour (the proxy stream)
    /// and the hit test passes through. Kept, hidden, for the next highlight.
    fn highlight_rows(&mut self, s: u8) -> [Row; 4] {
        if let Some(&(_, rows)) = self.screen.highlight_rows.iter().find(|(w, _)| *w == s) {
            return rows;
        }
        let mut rows = [0; 4];
        for r in &mut rows {
            if let Some(row) = self.shell.add_placement(
                s,
                Pose::flat(0.0, 0.0),
                [0.5, 0.5, 0.0],
                lince_wire::screen::HIGHLIGHT_DIM,
                Authority::Authored,
            ) {
                self.tables
                    .roots
                    .write(row, self.shell.placements.root(row));
                self.screen.layers.insert(row, layer::TUTORIAL);
                self.set_hidden(row, true);
                *r = row;
            }
        }
        self.screen.highlight_rows.push((s, rows));
        rows
    }

    /// The dim's rows at the bottom of the tutorial layer: above every element of a lower layer,
    /// below the tutorial's own elements (its card) and the call UI.
    fn stack_highlight(&mut self, rows: [Row; 4]) {
        let ws = self.shell.placements.workspace[rows[0] as usize] as usize;
        for r in rows {
            let at = self.shell.workspaces.get(ws).map_or(0, |w| {
                w.z_list
                    .iter()
                    .filter(|&&x| !rows.contains(&x) && self.row_layer(x) < layer::TUTORIAL)
                    .count()
            });
            self.shell.place_in_stack(r, at);
        }
    }

    /// `ShellRequest::HideTooltip`: every shown tooltip hides, as after a press — the one of the
    /// control under the pointer comes back only once the pointer has left it and returned.
    /// Content asked, so it hears nothing back.
    pub fn hide_tooltips(&mut self) {
        if let Some((item, node, g, false)) = self.screen.tip_hover {
            self.screen.tip_hover = Some((item, node, g, true));
        }
        while !self.screen.tooltips.is_empty() {
            self.hide_tooltip_at(0, false);
        }
    }

    /// `ShellRequest::Popup`: places `popup` against the control, in the screen of the output
    /// that shows the control, and follows it.
    #[allow(clippy::too_many_arguments, reason = "the fields of one popup request")]
    pub fn open_popup(
        &mut self,
        popup: ItemId,
        anchor: ItemId,
        slot: u32,
        rect: [f32; 4],
        size: [f32; 2],
        side: PopupSide,
        layer: u8,
    ) {
        let (Some(row), Some(anchor_row)) = (self.item_row(popup), self.item_row(anchor)) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.unpin_from_window(row);
        let s = self.screen_for(anchor_row);
        if self.shell.placements.workspace[row as usize] != s {
            self.move_row_to_workspace(row, s);
        }
        self.screen.popups.retain(|p| p.popup != popup);
        self.screen.popups.push(PopupRec {
            popup,
            anchor,
            slot,
            rect,
            size,
            side,
            placed: [f32::NAN; 4],
        });
        self.set_row_layer(row, layer);
        self.set_row_visible(row, Visible::Shown(true));
        self.place_popups();
    }

    /// `ShellRequest::ClosePopup`.
    pub fn close_popup(&mut self, popup: ItemId) {
        self.screen.popups.retain(|p| p.popup != popup);
        self.set_visible(popup, Visible::Shown(false));
    }

    /// The control's box in the logical px of output `o`: through its node, its item and the view
    /// that shows it there.
    pub fn control_on_screen(
        &self,
        o: usize,
        anchor: ItemId,
        slot: u32,
        rect: [f32; 4],
    ) -> Option<[f32; 4]> {
        use crate::scene::nodes::apply;
        let row = self.item_row(anchor)?;
        let xf = if slot == 0 {
            None
        } else {
            self.nodes.composed(slot)
        };
        let to_item = |p: [f32; 2]| xf.as_ref().map_or(p, |x| apply(x, p));
        let r = self.shell.placements.root(row);
        let origin = [
            r.cell[0] as f64 * 64.0 + r.off[0] as f64,
            r.cell[1] as f64 * 64.0 + r.off[1] as f64,
        ];
        let view = self
            .outputs
            .get(o)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| {
                self.shell.views[v as usize].workspace
                    == self.shell.placements.workspace[row as usize]
                    && !self.shell.views[v as usize].preview
            })?;
        let v = &self.shell.views[view as usize];
        let ppu = v.px_per_unit();
        let scale = f64::from(v.px_per_logical.max(1e-3));
        let t = v.target;
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in [
            [rect[0], rect[1]],
            [rect[0] + rect[2], rect[1]],
            [rect[0], rect[1] + rect[3]],
            [rect[0] + rect[2], rect[1] + rect[3]],
        ] {
            let q = to_item(p);
            let w = [
                origin[0] + r.m0[0] as f64 * q[0] as f64 + r.m1[0] as f64 * q[1] as f64,
                origin[1] + r.m0[1] as f64 * q[0] as f64 + r.m1[1] as f64 * q[1] as f64,
            ];
            let d = [
                t.x0 as f64 + t.width() as f64 * 0.5 + (w[0] - v.camera.centre[0]) * ppu,
                t.y0 as f64 + t.height() as f64 * 0.5 + (w[1] - v.camera.centre[1]) * ppu,
            ];
            for k in 0..2 {
                lo[k] = lo[k].min(d[k] / scale);
                hi[k] = hi[k].max(d[k] / scale);
            }
        }
        Some([
            lo[0] as f32,
            lo[1] as f32,
            (hi[0] - lo[0]) as f32,
            (hi[1] - lo[1]) as f32,
        ])
    }

    /// Where program window `window`'s popups may go (the Compositor's `set_popup_constraint`,
    /// `02d` §9.2): the usable rectangle of the output that shows its workspace, in the window's
    /// own logical px (its box's top-left corner at 0, 0), while a flat view shows it
    /// axis-aligned; `None` while it is turned, in a 3D view or shown nowhere, when its program's
    /// popups go where their positioners put them. A menu that would leave the output flips or
    /// slides back inside it as its program allows (stage 026).
    pub fn window_popup_area(&self, window: WindowId) -> Option<[f32; 4]> {
        let row = self.window_row(window)?;
        let ws = self.shell.placements.workspace[row as usize];
        let o = self.output_of_workspace(ws)?;
        let view = self
            .outputs
            .get(o)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| {
                self.shell.views[v as usize].workspace == ws
                    && !self.shell.views[v as usize].preview
            })?;
        if self.spatial.view(view).is_some() {
            return None;
        }
        let v = &self.shell.views[view as usize];
        let r = self.shell.placements.root(row);
        if v.camera.rot != 0.0
            || r.m0[1] != 0.0
            || r.m1[0] != 0.0
            || r.m0[0] <= 0.0
            || r.m1[1] <= 0.0
        {
            return None;
        }
        let origin = [
            r.cell[0] as f64 * 64.0 + r.off[0] as f64,
            r.cell[1] as f64 * 64.0 + r.off[1] as f64,
        ];
        let ppu = v.px_per_unit();
        let scale = f64::from(v.px_per_logical.max(1e-3));
        let t = v.target;
        let at = [
            (t.x0 as f64 + t.width() as f64 * 0.5 + (origin[0] - v.camera.centre[0]) * ppu) / scale,
            (t.y0 as f64 + t.height() as f64 * 0.5 + (origin[1] - v.camera.centre[1]) * ppu)
                / scale,
        ];
        let k = [r.m0[0] as f64 * ppu / scale, r.m1[1] as f64 * ppu / scale];
        let area = self.screen_rect(o, CoverRect::Usable)?;
        let local = [
            ((area[0] as f64 - at[0]) / k[0]) as f32,
            ((area[1] as f64 - at[1]) / k[1]) as f32,
            (area[2] as f64 / k[0]) as f32,
            (area[3] as f64 / k[1]) as f32,
        ];
        local.iter().all(|c| c.is_finite()).then_some(local)
    }

    /// Places every open popup against its control (when the control moved): once per turn.
    pub(crate) fn place_popups(&mut self) {
        for k in 0..self.screen.popups.len() {
            let p = self.screen.popups[k];
            let Some(row) = self.item_row(p.popup) else {
                continue;
            };
            let Some(o) = self.output_of_workspace(self.shell.placements.workspace[row as usize])
            else {
                continue;
            };
            let (Some(anchor), Some(area)) = (
                self.control_on_screen(o, p.anchor, p.slot, p.rect),
                self.screen_rect(o, CoverRect::Output),
            ) else {
                continue;
            };
            let r = place_popup(anchor, p.size, area, p.side);
            if r != p.placed {
                self.screen.popups[k].placed = r;
                self.set_row_box(row, r);
            }
        }
    }

    /// A press: one outside every open popup and their anchors closes them all
    /// (`UiEvent::PopupDismissed`). The press then goes on to what it hit.
    pub(crate) fn press_dismisses_popups(&mut self, hit_item: Option<ItemId>) {
        if self.screen.popups.is_empty() {
            return;
        }
        if hit_item.is_some_and(|i| {
            self.screen
                .popups
                .iter()
                .any(|p| p.popup == i || p.anchor == i)
        }) {
            return;
        }
        for p in std::mem::take(&mut self.screen.popups) {
            self.set_visible(p.popup, Visible::Shown(false));
            self.send_ui(UiEvent::PopupDismissed { popup: p.popup });
        }
    }

    /// `ShellRequest::PinToWindow`: element `item` placed against program window `window` — the
    /// point at fraction `anchor` of its box at fraction `anchor` of the window's box as it shows,
    /// plus `offset` logical px, kept inside the output — in the screen layer of the output that
    /// shows the window, at its own size, following the window. It replaces the element's pin,
    /// fill, popup, tooltip or window pin. A window that is not mapped gives it no place: the
    /// element is hidden and Content hears it dismissed, as when its window unmaps.
    pub fn pin_to_window(
        &mut self,
        item: ItemId,
        window: WindowId,
        anchor: [f32; 2],
        offset: [f32; 2],
    ) {
        let valid =
            anchor.iter().all(|a| (0.0..=1.0).contains(a)) && offset.iter().all(|o| o.is_finite());
        let Some(row) = self
            .item_row(item)
            .filter(|&r| valid && self.shell.placements.flags[r as usize] & pl_flags::REMOVED == 0)
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.drop_window_pin(item);
        self.screen.pins.remove(&row);
        self.screen.fills.remove(&row);
        self.screen.clamped.remove(&row);
        self.screen.popups.retain(|p| p.popup != item);
        self.screen.tooltips.retain(|t| t.tip != item);
        if !self
            .surfaces
            .windows
            .get(window as usize)
            .is_some_and(|w| w.mapped)
        {
            self.set_visible(item, Visible::Shown(false));
            self.send_ui(UiEvent::PopupDismissed { popup: item });
            return;
        }
        let pl = &mut self.shell.placements;
        if pl.resolved[row as usize].scale != 1.0 {
            pl.resolved[row as usize].scale = 1.0;
            pl.refresh_bounds(row);
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
        }
        self.screen.window_pins.push(WindowPinRec {
            item,
            window,
            anchor,
            offset,
            hid: false,
        });
        self.shell.placements.flags[row as usize] |= pl_flags::ANCHORED;
        if let Some(w) = self.window_row(window) {
            self.shell.placements.flags[w as usize] |= pl_flags::ANCHORED;
        }
        let k = self.screen.window_pins.len() - 1;
        self.place_window_pin(k);
        self.restack(row);
    }

    /// Drops element `item`'s pin to a window, if it has one: its row, and the window's when no
    /// other element is pinned to it, are no longer anchored. Returns whether it had one.
    pub(crate) fn drop_window_pin(&mut self, item: ItemId) -> bool {
        let Some(k) = self.screen.window_pins.iter().position(|p| p.item == item) else {
            return false;
        };
        let p = self.screen.window_pins.swap_remove(k);
        if let Some(row) = self.item_row(item)
            && let Some(f) = self.shell.placements.flags.get_mut(row as usize)
        {
            *f &= !pl_flags::ANCHORED;
        }
        if !self.screen.window_pins.iter().any(|q| q.window == p.window)
            && let Some(w) = self.window_row(p.window)
            && let Some(f) = self.shell.placements.flags.get_mut(w as usize)
        {
            *f &= !pl_flags::ANCHORED;
        }
        true
    }

    /// The pin to a window of the element at row `row`, if it has one, goes (a pin to the screen,
    /// a fill, a popup or a tooltip replaces it, or the element was removed).
    pub(crate) fn unpin_from_window(&mut self, row: Row) {
        let pl = &self.shell.placements;
        if pl
            .flags
            .get(row as usize)
            .is_some_and(|f| f & pl_flags::ANCHORED != 0)
            && let Some(&ContentRef::Native(item)) = pl.content.get(row as usize)
        {
            self.drop_window_pin(item);
        }
    }

    /// Window `window` unmapped: every element pinned to it loses its pin and hides, and Content
    /// hears each dismissed, as for a popup the Stage closed.
    pub(crate) fn window_pins_unmapped(&mut self, window: WindowId) {
        while let Some(p) = self
            .screen
            .window_pins
            .iter()
            .find(|p| p.window == window)
            .copied()
        {
            self.drop_window_pin(p.item);
            self.set_visible(p.item, Visible::Shown(false));
            self.send_ui(UiEvent::PopupDismissed { popup: p.item });
        }
    }

    /// The camera, rectangle or workspace of a view that shows workspace `ws` changes: the elements
    /// pinned to windows of `ws` are placed again before the next screen layer is composed. O(pins);
    /// one comparison while none is pinned.
    pub(crate) fn window_pins_moved_in(&mut self, ws: u8) {
        if self.screen.pins_due || self.screen.window_pins.is_empty() {
            return;
        }
        let pl = &self.shell.placements;
        if self.screen.window_pins.iter().any(|p| {
            self.window_row(p.window)
                .is_some_and(|r| pl.workspace[r as usize] == ws)
        }) {
            self.screen.pins_due = true;
        }
    }

    /// Something that can move any pinned window as it shows changed (an output's size, a view
    /// shown another workspace): the elements pinned to windows are placed again before the next
    /// screen layer is composed.
    pub(crate) fn window_pins_moved(&mut self) {
        if !self.screen.window_pins.is_empty() {
            self.screen.pins_due = true;
        }
    }

    /// Places every element pinned to a window against it, when something that can move one
    /// changed (`pins_due`). Called before a screen layer is composed, after the views below it
    /// took their cameras for the frame (compose's per-view step, [`Stage::slide_centre`]), so an
    /// element moves in the frame its window moves in. Nothing runs while nothing changed: no
    /// work per frame for pins whose windows stay still.
    pub(crate) fn place_window_pins(&mut self) {
        if !self.screen.pins_due {
            return;
        }
        self.counters.window_pin_passes += 1;
        let mut k = 0;
        while k < self.screen.window_pins.len() {
            if self.place_window_pin(k) {
                k += 1;
            } else {
                let item = self.screen.window_pins[k].item;
                self.drop_window_pin(item);
            }
        }
        self.screen.pins_due = false;
    }

    /// Places pinned element `k` against its window: in the screen workspace of the window's,
    /// shown only while the window is, its box at its anchor and offset against the window's box
    /// as the window shows, inside the output, its top-left on whole device px. Left where it is
    /// while the user drags it and while no output shows the window. Returns `false` for a pin to
    /// drop (its element or window went).
    fn place_window_pin(&mut self, k: usize) -> bool {
        let p = self.screen.window_pins[k];
        let Some(row) = self.item_row(p.item).filter(|&r| {
            self.shell
                .placements
                .flags
                .get(r as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
        }) else {
            return false;
        };
        let Some(wrow) = self.window_row(p.window) else {
            return false;
        };
        let s = self.screen_for(wrow);
        if self.shell.placements.workspace[row as usize] != s {
            self.move_row_to_workspace(row, s);
            self.restack(row);
        }
        let pl = &self.shell.placements;
        if pl.workspace[wrow as usize] == s
            && pl.z_rank[row as usize] < pl.z_rank[wrow as usize]
            && self.row_layer(row) == self.row_layer(wrow)
        {
            self.restack(row);
        }
        let window_hidden = self.shell.placements.hidden(wrow);
        self.apply_pinned_shown(k, row, window_hidden);
        if window_hidden || self.row_grabbed(row) {
            return true;
        }
        let Some(b) = self
            .output_of_workspace(s)
            .and_then(|o| self.window_pin_box(o, &p, row, wrow))
        else {
            return true;
        };
        let centre = [f64::from(b[0] + b[2] * 0.5), f64::from(b[1] + b[3] * 0.5)];
        let pos = self.shell.placements.resolved[row as usize].pos;
        if pos[0] != centre[0] || pos[1] != centre[1] {
            self.move_row(row, centre[0], centre[1]);
        }
        true
    }

    /// The box (x, y, w, h, logical px of output `o`) of element `row` pinned by `p` to the window
    /// at row `wrow`: at its anchor and offset against the window's box on screen (the output's
    /// rectangle when no flat view shows the window: a view in 3D), inside the output, its top-left
    /// on whole device px so its text stays sharp while the window moves.
    fn window_pin_box(&self, o: usize, p: &WindowPinRec, row: Row, wrow: Row) -> Option<[f32; 4]> {
        let area = self.screen_rect(o, CoverRect::Output)?;
        let win = self.window_on_screen(o, wrow).unwrap_or(area);
        let h = self.shell.placements.half_ext[row as usize];
        let (w, ht) = (2.0 * h[0], 2.0 * h[1]);
        let k = self.outputs[o].desc.scale.max(1e-3);
        let snap = |v: f32| (v * k).round() / k;
        let x = snap(win[0] + p.anchor[0] * (win[2] - w) + p.offset[0])
            .clamp(area[0], (area[0] + area[2] - w).max(area[0]));
        let y = snap(win[1] + p.anchor[1] * (win[3] - ht) + p.offset[1])
            .clamp(area[1], (area[1] + area[3] - ht).max(area[1]));
        Some([x, y, w, ht])
    }

    /// Window row `wrow`'s box as output `o` shows it (x, y, w, h, logical px): the bounding box
    /// of its corners through the flat view that shows its workspace there, with that view's pan,
    /// zoom and turn. `None` when no flat view of `o` shows it (a view in 3D moves its faces with
    /// its 3D camera, every frame: the 3D workstream's).
    fn window_on_screen(&self, o: usize, wrow: Row) -> Option<[f32; 4]> {
        let pl = &self.shell.placements;
        let ws = pl.workspace[wrow as usize];
        let view = self
            .outputs
            .get(o)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| {
                self.shell.views[v as usize].workspace == ws
                    && !self.is_strip(v)
                    && !self.shell.views[v as usize].preview
            })?;
        if self.is_spatial(view) {
            return None;
        }
        let v = &self.shell.views[view as usize];
        let h = pl.half_ext[wrow as usize];
        let (origin, m0, m1) = crate::shell::placements::frame_of(&pl.resolved[wrow as usize], h);
        let (ppu, k) = (v.px_per_unit(), f64::from(v.px_per_logical.max(1e-3)));
        let (sn, c) = f64::from(v.camera.rot).sin_cos();
        let t = v.target;
        let (cx, cy) = (
            f64::from(t.x0) + f64::from(t.width()) * 0.5,
            f64::from(t.y0) + f64::from(t.height()) * 0.5,
        );
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for q in [
            [0.0, 0.0],
            [2.0 * h[0], 0.0],
            [0.0, 2.0 * h[1]],
            [2.0 * h[0], 2.0 * h[1]],
        ] {
            let (qx, qy) = (f64::from(q[0]), f64::from(q[1]));
            let w = [
                origin[0] + f64::from(m0[0]) * qx + f64::from(m1[0]) * qy,
                origin[1] + f64::from(m0[1]) * qx + f64::from(m1[1]) * qy,
            ];
            let (dx, dy) = (w[0] - v.camera.centre[0], w[1] - v.camera.centre[1]);
            let d = [
                ((c * dx + sn * dy) * ppu + cx) / k,
                ((-sn * dx + c * dy) * ppu + cy) / k,
            ];
            for i in 0..2 {
                lo[i] = lo[i].min(d[i]);
                hi[i] = hi[i].max(d[i]);
            }
        }
        Some([
            lo[0] as f32,
            lo[1] as f32,
            (hi[0] - lo[0]) as f32,
            (hi[1] - lo[1]) as f32,
        ])
    }

    /// Shows or hides pinned element `k` (row `row`) by its own rule and its window's state: a
    /// visibility or reveal rule decides, a hidden window overriding it (`apply_visible`,
    /// `update_reveals`); with no rule it hides with the window and shows again with it — only if
    /// the window's hiding hid it.
    fn apply_pinned_shown(&mut self, k: usize, row: Row, window_hidden: bool) {
        if self.screen.reveals.contains_key(&row) || self.screen.visible.contains_key(&row) {
            self.screen.window_pins[k].hid = false;
            if self.screen.reveals.contains_key(&row) {
                self.update_reveals(now_ns());
            } else {
                self.apply_visible(row);
            }
        } else if window_hidden {
            if !self.shell.placements.hidden(row) {
                self.set_hidden(row, true);
                self.screen.window_pins[k].hid = true;
            }
        } else if self.screen.window_pins[k].hid {
            self.screen.window_pins[k].hid = false;
            self.set_hidden(row, false);
        }
    }

    /// Whether row `row` is an element pinned to a window that is hidden: hidden with it, whatever
    /// its own rule says. A bit test for every other row.
    fn hidden_with_window(&self, row: Row) -> bool {
        let pl = &self.shell.placements;
        if pl
            .flags
            .get(row as usize)
            .is_none_or(|f| f & pl_flags::ANCHORED == 0)
        {
            return false;
        }
        let Some(&ContentRef::Native(item)) = pl.content.get(row as usize) else {
            return false;
        };
        self.screen
            .window_pins
            .iter()
            .find(|p| p.item == item)
            .and_then(|p| self.window_row(p.window))
            .is_some_and(|w| pl.hidden(w))
    }

    /// Whether the pointer moves or resizes row `row` now, as the grabbed row or a companion.
    fn row_grabbed(&self, row: Row) -> bool {
        use crate::stage::input::Grab;
        let seat = &self.seat;
        matches!(seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
            || seat.moving.iter().any(|m| m.0 == row)
            || seat.resizing.iter().any(|m| m.0 == row)
    }

    /// A gesture moved or resized element `row`: when it is pinned to a window its offset takes
    /// where it was dropped, against the window as it shows now (kept for this run only: the scene
    /// saves no pin to a window). Returns whether it is pinned to a window.
    fn window_pin_moved(&mut self, row: Row) -> bool {
        let pl = &self.shell.placements;
        if pl
            .flags
            .get(row as usize)
            .is_none_or(|f| f & pl_flags::ANCHORED == 0)
        {
            return false;
        }
        let Some(&ContentRef::Native(item)) = pl.content.get(row as usize) else {
            return false;
        };
        let Some(k) = self.screen.window_pins.iter().position(|p| p.item == item) else {
            return false;
        };
        let p = self.screen.window_pins[k];
        let (Some(wrow), Some(o)) = (
            self.window_row(p.window),
            self.output_of_workspace(pl.workspace[row as usize]),
        ) else {
            return true;
        };
        let Some(area) = self.screen_rect(o, CoverRect::Output) else {
            return true;
        };
        let win = self.window_on_screen(o, wrow).unwrap_or(area);
        let pl = &self.shell.placements;
        let (c, h) = (pl.resolved[row as usize].pos, pl.half_ext[row as usize]);
        let (w, ht) = (2.0 * h[0], 2.0 * h[1]);
        let (x, y) = (c[0] as f32 - h[0], c[1] as f32 - h[1]);
        self.screen.window_pins[k].offset = [
            x - win[0] - p.anchor[0] * (win[2] - w),
            y - win[1] - p.anchor[1] * (win[3] - ht),
        ];
        self.screen.pins_due = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dim_lies_around_its_cut_out_and_nowhere_else() {
        let area = [0.0, 0.0, 800.0, 480.0];
        let b = dim_boxes([320.0, 200.0, 60.0, 30.0], area);
        assert_eq!(
            b,
            [
                [0.0, 0.0, 800.0, 200.0],
                [0.0, 230.0, 800.0, 250.0],
                [0.0, 200.0, 320.0, 30.0],
                [380.0, 200.0, 420.0, 30.0]
            ]
        );
        let covered: f32 =
            b.iter().map(|r| r[2].max(0.0) * r[3].max(0.0)).sum::<f32>() + 60.0 * 30.0;
        assert_eq!(covered, 800.0 * 480.0);
        assert_eq!(dim_boxes([0.0, 100.0, 20.0, 30.0], area)[2][2], 0.0);
    }

    #[test]
    fn a_pinned_box_stays_inside_the_usable_rectangle() {
        let narrow = [0.0, 40.0, 360.0, 600.0];
        let bar = ScreenPin {
            anchor: [0.5, 1.0],
            offset: [0.0, -16.0],
            scale: 1.0,
        };
        assert_eq!(
            pinned_box(&bar, [600.0, 48.0], narrow),
            (
                [360.0, 48.0],
                [0.0, 40.0 + 600.0 - 48.0 - 16.0, 360.0, 48.0]
            )
        );
        let big = ScreenPin { scale: 2.0, ..bar };
        assert_eq!(pinned_box(&big, [600.0, 48.0], narrow).0, [180.0, 48.0]);
        let corner = ScreenPin {
            anchor: [1.0, 0.0],
            offset: [100.0, -60.0],
            scale: 1.0,
        };
        assert_eq!(
            pinned_box(&corner, [40.0, 40.0], narrow),
            ([40.0, 40.0], [320.0, 40.0, 40.0, 40.0])
        );
        let wide = [0.0, 0.0, 1920.0, 1080.0];
        assert_eq!(
            pinned_box(&bar, [600.0, 48.0], wide),
            ([600.0, 48.0], bar.place([600.0, 48.0], wide))
        );
    }

    #[test]
    fn rectangles_meet_where_they_overlap() {
        assert_eq!(
            meet([0.0, 0.0, 10.0, 10.0], [5.0, 5.0, 10.0, 10.0]),
            Some([5.0, 5.0, 5.0, 5.0])
        );
        assert_eq!(
            meet([0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 5.0, 5.0]),
            None,
            "touching is not overlapping"
        );
        assert_eq!(
            meet([-40.0, 180.0, 60.0, 30.0], [0.0, 0.0, 800.0, 480.0]),
            Some([0.0, 180.0, 20.0, 30.0])
        );
    }
}
