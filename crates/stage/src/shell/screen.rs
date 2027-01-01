use crate::host::Host;
use crate::input::gesture::Mode;
use crate::input::route::Target;
use crate::shell::placements::{Authority, ContentRef, Pose, Row, pl_flags};
use crate::stage::{ProgramEv, Stage};
use crate::time::{Ns, now_ns};
use lince_wire::screen::{
    CoverRect, PopupSide, ScreenPin, Visible, WorkspaceControl, layer, place_popup, place_tooltip,
};
use lince_wire::{ItemId, NodeRef, UiEvent, WindowId};
use std::collections::HashMap;

mod stacking;

pub const EDIT_PANEL: f32 = lince_wire::screen::EDIT_PANEL_SIZE[0];

#[derive(Clone, Copy, Debug, PartialEq)]
struct PopupRec {
    popup: ItemId,
    anchor: ItemId,
    slot: u32,
    rect: [f32; 4],
    size: [f32; 2],
    side: PopupSide,
    placed: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TooltipRec {
    tip: ItemId,
    anchor: ItemId,
    node: NodeRef,
    slot: u32,
    rect: [f32; 4],
    size: [f32; 2],
    anchored: bool,
    until: Option<Ns>,
    placed: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowPinRec {
    item: ItemId,
    window: WindowId,
    anchor: [f32; 2],
    offset: [f32; 2],
    hid: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HighlightRec {
    anchor: ItemId,
    slot: u32,
    rect: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RevealRec {
    trigger: ItemId,
    delay_ms: u32,
    hovered: bool,
    until: Option<Ns>,
}

#[derive(Debug, Default)]
pub(crate) struct Screen {
    usable: Vec<Option<[f32; 4]>>,
    companion: HashMap<u8, u8>,
    canvas_of: HashMap<u8, u8>,
    pins: HashMap<Row, ScreenPin>,
    trial_huds: HashMap<ItemId, (ItemId, Row, ScreenPin)>,
    fills: HashMap<Row, (CoverRect, Option<usize>)>,
    layers: HashMap<Row, u8>,
    panels: HashMap<WindowId, bool>,
    visible: HashMap<Row, Visible>,
    controls: HashMap<Row, WorkspaceControl>,
    editing_controls: Option<u8>,
    reveals: HashMap<Row, RevealRec>,
    popups: Vec<PopupRec>,
    tooltips: Vec<TooltipRec>,
    tip_hover: Option<(ItemId, NodeRef, u32, bool)>,
    pub modal: Option<ItemId>,
    pub capture: Option<ItemId>,
    pub grants: crate::shell::declare::ItemGrants,
    restore: HashMap<ItemId, Target>,
    pub files: crate::shell::files::Files,
    highlight: Option<HighlightRec>,
    highlight_placed: Option<(u8, [f32; 4])>,
    highlight_rows: Vec<(u8, [Row; 4])>,
    clamped: HashMap<Row, ([f32; 2], [f32; 2])>,
    pub gate: Option<Vec<(ItemId, Option<NodeRef>)>>,
    window_pins: Vec<WindowPinRec>,
    pub(crate) parents: Vec<crate::shell::program_asks::ParentRec>,
    pub pins_due: bool,
}

fn meet(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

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
    fn reveal_target(&self, item: ItemId) -> ItemId {
        self.popups
            .iter()
            .find(|p| p.popup == item)
            .map_or(item, |p| p.anchor)
    }

    fn layer_of(&self, row: Row, tiling: &crate::shell::tiling::Tiling) -> u8 {
        if tiling.bits(row) & lince_scene::PlacementFlags::FULLSCREEN != 0 {
            return layer::FULLSCREEN;
        }
        match self.controls.get(&row) {
            Some(WorkspaceControl::Drawer) => layer::PANEL,
            Some(WorkspaceControl::Toolbar) => layer::CORNER + 1,
            Some(WorkspaceControl::Corner | WorkspaceControl::DrawerCorner) => layer::CORNER,
            Some(_) => layer::CORNER - 1,
            None => self.layers.get(&row).copied().unwrap_or(0),
        }
    }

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
    pub(crate) fn screen_rect(&self, output: usize, rect: CoverRect) -> Option<[f32; 4]> {
        let d = &self.outputs.get(output)?.desc;
        let whole = [
            0.0,
            0.0,
            d.width as f32 / d.scale.max(1e-3),
            d.height as f32 / d.scale.max(1e-3),
        ];
        Some(match rect {
            CoverRect::Output | CoverRect::Workspace => whole,
            CoverRect::Usable => self
                .screen
                .usable
                .get(output)
                .copied()
                .flatten()
                .unwrap_or(whole),
        })
    }

    pub fn set_usable(&mut self, output: usize, rect: Option<[f32; 4]>) {
        if self.screen.usable.len() <= output {
            self.screen.usable.resize(output + 1, None);
        }
        self.screen.usable[output] = rect;
        self.screen_resized(output);
        self.work_rect_changed();
    }

    pub fn work_rect(&self, output: usize) -> Option<[f32; 4]> {
        let mut r = self.screen_rect(output, CoverRect::Usable)?;
        if self.output_mode(output) == Mode::Edit {
            let panel = self.screen.controls.iter().find_map(|(&row, role)| {
                if !matches!(role, WorkspaceControl::Panel { .. })
                    || self.output_for_row(row, None) != Some(output)
                {
                    return None;
                }
                Some(self.shell.placements.bounds(row))
            });
            if let Some(b) = panel {
                let left = (b.x0 as f32 - r[0]).clamp(0.0, r[2]);
                let right = (r[0] + r[2] - b.x1 as f32).clamp(0.0, r[2]);
                if right >= left {
                    r[0] += r[2] - right;
                    r[2] = right;
                } else {
                    r[2] = left;
                }
            } else {
                let width = EDIT_PANEL.min(r[2]);
                r[0] += width;
                r[2] -= width;
            }
        }
        Some(r)
    }

    pub(crate) fn follow_offset(&self, v: u32) -> [f64; 2] {
        self.view_work_area(v, 0.0)
            .map_or([0.0; 2], |(offset, _)| offset)
    }

    pub fn view_work_area(&self, v: u32, reserve_bottom: f32) -> Option<([f64; 2], [f64; 2])> {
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

    pub fn output_of_workspace(&self, workspace: u8) -> Option<usize> {
        std::iter::once(self.active_output())
            .chain(0..self.outputs.len())
            .find(|&o| self.output_shows_workspace(o, workspace))
    }

    pub fn output_for_row(&self, row: Row, preferred: Option<usize>) -> Option<usize> {
        let ws = *self.shell.placements.workspace.get(row as usize)?;
        preferred
            .filter(|&o| self.output_shows_workspace(o, ws))
            .or_else(|| self.output_of_workspace(ws))
    }

    pub(crate) fn is_screen_workspace(&self, workspace: u8) -> bool {
        self.screen.canvas_of.contains_key(&workspace)
    }

    pub(crate) fn screen_canvas(&self, workspace: u8) -> Option<u8> {
        self.screen
            .canvas_of
            .get(&workspace)
            .copied()
            .filter(|&c| c != workspace)
    }

    pub(crate) fn row_workspace(&self, row: Row) -> u8 {
        let ws = self.shell.placements.workspace[row as usize];
        self.screen_canvas(ws).unwrap_or(ws)
    }

    pub(crate) fn note_screen_workspace(&mut self, output: usize, screen: u8) {
        let canvas = self.shown_workspace(output);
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

    fn make_companion(&mut self, canvas: u8) -> u8 {
        if let Some(&s) = self.screen.companion.get(&canvas) {
            return s;
        }
        let s = self.add_workspace();
        self.screen.companion.insert(canvas, s);
        self.screen.canvas_of.insert(s, canvas);
        s
    }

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

    pub(crate) fn screen_for(&mut self, row: Row) -> u8 {
        let ws = self.shell.placements.workspace[row as usize];
        if self.is_screen_workspace(ws) {
            ws
        } else {
            self.ensure_companion(ws)
        }
    }

    fn screen_area(&self, workspace: u8, rect: CoverRect) -> Option<[f32; 4]> {
        self.screen_rect(self.output_of_workspace(workspace)?, rect)
    }

    fn set_row_box(&mut self, row: Row, r: [f32; 4]) {
        self.set_scaled_row_box(row, r, 1.0);
    }

    fn set_scaled_row_box(&mut self, row: Row, r: [f32; 4], scale: f32) {
        let size = [r[2].max(1.0), r[3].max(1.0)];
        let centre = [
            f64::from((r[0] + r[2] * 0.5) * scale),
            f64::from((r[1] + r[3] * 0.5) * scale),
        ];
        if self.wanted_size(row) != size {
            self.resize_row(row, size, centre);
        } else {
            self.move_row(row, centre[0], centre[1]);
        }
    }

    fn pin_area(&self, row: Row) -> Option<[f32; 4]> {
        let ws = self.shell.placements.workspace[row as usize];
        let mut area = self.screen_area(ws, CoverRect::Usable)?;
        if let Some(WorkspaceControl::Panel { reserve, .. }) = self.screen.controls.get(&row) {
            area[3] = (area[3] - f32::from(*reserve)).max(1.0);
        }
        Some(area)
    }

    pub(crate) fn place_resized_pin(&mut self, row: Row) {
        self.screen.clamped.remove(&row);
        self.place_pinned(row);
    }

    pub(crate) fn position_workspace_base(&mut self, output: usize) {
        for k in 0..self.outputs[output].views.len() {
            let id = self.outputs[output].views[k];
            let v = &self.shell.views[id as usize];
            if v.is_overlay() {
                continue;
            }
            let Some(&row) = self.shell.workspaces[v.workspace as usize].z_list.first() else {
                continue;
            };
            if self.row_fill(row) != Some(CoverRect::Workspace) {
                continue;
            }
            let scale = self.outputs[output].desc.scale.max(0.001);
            let centre = v.camera.centre;
            let size = [
                v.target.width() as f32 / scale,
                v.target.height() as f32 / scale,
            ];
            let ratio = (f64::from(scale) / v.px_per_unit().max(1e-12)) as f32;
            let pl = &mut self.shell.placements;
            let pose = &mut pl.resolved[row as usize];
            let changed =
                pose.scale != ratio || pose.pos[0] != centre[0] || pose.pos[1] != centre[1];
            if pose.scale != ratio {
                pose.scale = ratio;
                pl.refresh_bounds(row);
            }
            if self.wanted_size(row) != size || changed {
                self.send_ui(lince_wire::UiEvent::SurfaceView{ workspace: self.shell.views[id as usize].workspace, pose:None, centre,zoom:f64::from(ratio.recip()) });
            }
            if self.wanted_size(row) != size {
                self.resize_row(row, size, centre);
            } else if changed {
                self.move_row(row, centre[0], centre[1]);
            }
        }
    }

    pub(crate) fn place_pinned(&mut self, row: Row) {
        if self.row_grabbed(row) {
            return;
        }
        if let Some(&(rect, preferred)) = self.screen.fills.get(&row) {
            if let Some(o) = self.output_for_row(row, preferred)
                && let Some(r) = self.screen_rect(o, rect)
            {
                self.set_row_box(row, r);
            }
            return;
        }
        let (Some(&pin), Some(area)) = (self.screen.pins.get(&row), self.pin_area(row)) else {
            return;
        };
        let h = self.shell.placements.half_ext[row as usize];
        let now = [2.0 * h[0], 2.0 * h[1]];
        let same =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() <= 0.01 && (a[1] - b[1]).abs() <= 0.01;
        let own = match self.screen.clamped.get(&row) {
            Some(&(own, given)) if self.workspace_control(row) || same(given, now) => own,
            _ => now,
        };
        let preferred = match self.screen.controls.get(&row) {
            Some(WorkspaceControl::Drawer) => [own[0], area[3] / pin.scale],
            Some(WorkspaceControl::Panel { width, .. })
                if same(own, lince_wire::screen::EDIT_PANEL_SIZE) =>
            {
                [f32::from(*width), area[3] / pin.scale]
            }
            _ => own,
        };
        let (size, b) = pinned_box(&pin, preferred, area);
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

    pub fn pin_row(&mut self, row: Row, pin: Option<ScreenPin>) {
        if row as usize >= self.shell.placements.workspace.len() {
            return;
        }
        match pin {
            Some(pin) if pin.is_valid() => {
                self.attach_pin(row, pin);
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

    fn attach_pin(&mut self, row: Row, pin: ScreenPin) {
        self.unpin_from_window(row);
        let s = self.screen_for(row);
        if self.shell.placements.workspace[row as usize] != s {
            self.move_row_to_workspace(row, s);
        }
        self.screen.pins.insert(row, pin);
    }

    pub(crate) fn clear_pin(&mut self, row: Row) {
        self.screen.clamped.remove(&row);
        self.screen.pins.remove(&row);
        self.screen.fills.remove(&row);
    }

    fn unpin_row(&mut self, row: Row) {
        self.clear_pin(row);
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

    pub fn row_pin(&self, row: Row) -> Option<ScreenPin> {
        self.screen.pins.get(&row).copied()
    }

    pub fn set_item_pin(&mut self, item: ItemId, pin: Option<ScreenPin>) {
        match self.item_row(item) {
            Some(row) => self.pin_row(row, pin),
            None => self.counters.requests_ignored += 1,
        }
    }

    pub fn set_window_pin(&mut self, window: lince_wire::WindowId, pin: Option<ScreenPin>) {
        if let Some(row) = self.window_row(window) {
            self.pin_row(row, pin);
        }
    }

    pub fn fill_row(&mut self, row: Row, fill: Option<CoverRect>) {
        self.fill_row_on(row, fill, None);
    }

    pub(crate) fn row_fill(&self, row: Row) -> Option<CoverRect> {
        self.screen.fills.get(&row).map(|f| f.0)
    }

    pub fn fill_row_on(&mut self, row: Row, fill: Option<CoverRect>, output: Option<usize>) {
        if row as usize >= self.shell.placements.workspace.len() {
            return;
        }
        match fill {
            Some(rect) => {
                let ws = self.shell.placements.workspace[row as usize];
                if rect != CoverRect::Workspace && !self.is_screen_workspace(ws) {
                    self.attach_pin(row, ScreenPin::at([0.0, 0.0]));
                } else {
                    self.unpin_from_window(row);
                    if rect == CoverRect::Workspace && self.screen_canvas(ws).is_some() {
                        self.unpin_row(row);
                    }
                }
                self.screen.fills.insert(row, (rect, output));
                self.place_pinned(row);
                self.restack(row);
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

    pub fn set_item_fill(&mut self, item: ItemId, fill: Option<CoverRect>) {
        match self.item_row(item) {
            Some(row) => self.fill_row(row, fill),
            None => self.counters.requests_ignored += 1,
        }
    }

    pub fn cover(&mut self, item: ItemId, _output: u8, rect: CoverRect, layer: u8) {
        let Some(row) = self.item_row(item) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.screen.layers.insert(row, layer);
        self.fill_row(row, Some(rect));
        self.restack(row);
    }

    pub fn set_row_layer(&mut self, row: Row, layer: u8) {
        if row as usize >= self.shell.placements.workspace.len() {
            return;
        }
        self.place_at_layer(row, layer.min(lince_wire::screen::layer::TUTORIAL));
    }

    pub(crate) fn place_at_layer(&mut self, row: Row, layer: u8) {
        self.screen.layers.insert(row, layer);
        self.restack(row);
    }

    pub fn set_layer(&mut self, item: ItemId, layer: u8) {
        if let Some(row) = self.item_row(item) {
            self.set_row_layer(row, layer);
        }
    }

    pub fn panel_workspace(&mut self, output: usize) -> Option<u8> {
        let canvas = self.shown_workspace(output)?;
        Some(self.ensure_companion(canvas))
    }

    pub fn place_panel(
        &mut self,
        window: WindowId,
        workspace: u8,
        centre: [f64; 2],
        layer: u8,
        keyboard: bool,
    ) {
        let Some(row) = self.window_row(window) else {
            return;
        };
        self.screen.panels.insert(window, keyboard);
        if self.shell.placements.workspace[row as usize] != workspace {
            self.move_row_to_workspace(row, workspace);
        }
        self.move_row(row, centre[0], centre[1]);
        self.set_row_layer(row, layer);
    }

    pub fn keyboard_target(&self) -> Target {
        self.seat.router.focus()
    }

    pub fn remove_panel(&mut self, window: WindowId, restore: Target) {
        self.screen.panels.remove(&window);
        if self.keyboard_target() == Target::Program(window) {
            let row = self.target_row(restore);
            let visible =
                row.is_some_and(|r| self.row_shown(r) && !self.shell.placements.hidden(r));
            self.route_focus(if visible { restore } else { Target::None }, false);
        }
        if let Some(row) = self.window_row(window) {
            self.screen.layers.remove(&row);
        }
        self.unmap_window(window);
    }

    pub(crate) fn panel_focus(&self, window: WindowId) -> Option<bool> {
        self.screen.panels.get(&window).copied()
    }

    pub(crate) fn window_focused_or_panel(&self, window: WindowId) -> bool {
        self.keyboard_target() == Target::Program(window)
            || self.screen.panels.contains_key(&window)
    }

    pub fn set_window_layer(&mut self, window: lince_wire::WindowId, layer: u8) {
        if let Some(row) = self.window_row(window) {
            self.set_row_layer(row, layer);
        }
    }

    pub(crate) fn row_layer(&self, row: Row) -> u8 {
        self.screen.layer_of(row, &self.shell.tiling)
    }

    pub(crate) fn restack(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize];
        self.screen.order_layers(&mut self.shell, ws);
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        let layer = self.row_layer(row);
        let at = w
            .z_list
            .iter()
            .filter(|&&r| {
                r != row
                    && self.row_layer(r) <= layer
                    && self.row_fill(row) != Some(CoverRect::Workspace)
            })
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

    pub(crate) fn pinned_moved(&mut self, row: Row) -> Option<ScreenPin> {
        if self.window_pin_moved(row) {
            return None;
        }
        let pin = *self.screen.pins.get(&row)?;
        if self.screen.fills.contains_key(&row) {
            return Some(pin);
        }
        let area = self.pin_area(row)?;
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

    pub(crate) fn screen_visible(&self, item: ItemId) -> Option<Visible> {
        self.item_row(item)
            .and_then(|row| self.screen.visible.get(&row).copied())
    }

    pub fn set_visible(&mut self, item: ItemId, visible: Visible) {
        if let Some(row) = self.item_row(item) {
            self.set_row_visible(row, visible);
        }
    }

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
        if self.screen.reveals.remove(&row).is_some()
            && let ContentRef::Native(item) = self.shell.placements.content[row as usize]
        {
            self.items[item as usize].hide_placeholder = false;
        }
        self.screen.visible.insert(row, visible);
        self.apply_visible(row);
    }

    fn apply_visible(&mut self, row: Row) {
        let Some(v) = self.screen.visible.get(&row).copied() else {
            return;
        };
        let shown = match v {
            Visible::Always => true,
            Visible::EditMode => self.workspace_mode(self.row_workspace(row)) == Mode::Edit,
            Visible::Shown(b) => b,
        };
        let shown = shown && !self.hidden_with_window(row) && !self.held_hidden(row);
        if self.shell.placements.hidden(row) == shown {
            self.set_hidden(row, !shown);
        }
        self.sync_corner(row);
    }

    fn sync_corner(&mut self, row: Row) {
        use WorkspaceControl::{Button, Corner, Drawer, DrawerCorner, Toolbar};
        let (panel, mark) = match self.screen.controls.get(&row) {
            Some(Corner | Toolbar | Button) => (Toolbar, Corner),
            Some(Drawer | DrawerCorner) => (Drawer, DrawerCorner),
            _ => return,
        };
        let pl = &self.shell.placements;
        let ws = pl.workspace[row as usize];
        let Some(shown) = self.screen.controls.iter().find_map(|(&r, &c)| {
            (c == panel && pl.workspace[r as usize] == ws).then(|| !pl.hidden(r))
        }) else {
            return;
        };
        let changes: Vec<_> = self
            .screen
            .controls
            .iter()
            .filter_map(|(&r, &c)| {
                let hidden = match c {
                    c if c == mark => shown,
                    Button if panel == Toolbar => !shown,
                    _ => return None,
                };
                (pl.workspace[r as usize] == ws && pl.hidden(r) != hidden).then_some((r, hidden))
            })
            .collect();
        for (r, hidden) in changes {
            self.set_hidden(r, hidden);
        }
    }

    pub(crate) fn show_row(&mut self, row: Row) {
        if self.screen.visible.contains_key(&row) {
            self.apply_visible(row);
        } else if self.screen.reveals.contains_key(&row) {
            self.update_reveals(now_ns());
        } else {
            self.set_hidden(row, false);
        }
    }

    pub fn set_reveal(&mut self, item: ItemId, trigger: ItemId, hide_ms: u32) {
        let Some(row) = self.item_row(item).filter(|&r| {
            self.shell.placements.flags[r as usize] & crate::shell::placements::pl_flags::REMOVED
                == 0
        }) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.screen.visible.remove(&row);
        self.items[item as usize].hide_placeholder = true;
        self.screen.reveals.insert(
            row,
            RevealRec {
                trigger,
                delay_ms: hide_ms,
                hovered: false,
                until: None,
            },
        );
        self.update_reveals(now_ns());
    }

    fn reveal_trigger_of(&self, item: Option<ItemId>) -> Option<ItemId> {
        let row = self.item_row(item?)?;
        self.screen.reveals.get(&row).map(|r| r.trigger)
    }

    pub(crate) fn reveal_hover(
        &mut self,
        hit: Option<ItemId>,
        pointer: Option<(usize, [f64; 2])>,
        now: Ns,
    ) {
        if self.screen.reveals.is_empty() {
            return;
        }
        let hit = hit.map(|i| self.screen.reveal_target(i));
        let sibling = self.reveal_trigger_of(hit);
        let rows: Vec<Row> = self.screen.reveals.keys().copied().collect();
        for row in rows {
            let item = match self.shell.placements.content.get(row as usize) {
                Some(ContentRef::Native(i)) => Some(*i),
                _ => None,
            };
            let inside = |target| {
                pointer.is_some_and(|(output, pos)| {
                    let Some(view) = self.view_of_row(output, target) else {
                        return false;
                    };
                    let [x, y] = self.view_point(view, pos);
                    let b = self.shell.placements.bounds(target);
                    x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1
                })
            };
            let corner = self
                .item_row(self.screen.reveals[&row].trigger)
                .filter(|r| {
                    matches!(
                        self.screen.controls.get(r),
                        Some(WorkspaceControl::Corner | WorkspaceControl::DrawerCorner)
                    )
                });
            let button = self.screen.controls.get(&row) == Some(&WorkspaceControl::Toolbar)
                && self.screen.controls.iter().any(|(&r, &role)| {
                    let pl = &self.shell.placements;
                    role == WorkspaceControl::Button
                        && pl.workspace[r as usize] == pl.workspace[row as usize]
                        && !pl.hidden(r)
                        && inside(r)
                });
            let over = corner.is_some_and(inside)
                || button
                || (!self.shell.placements.hidden(row) && inside(row));
            let Some(r) = self.screen.reveals.get_mut(&row) else {
                continue;
            };
            let over = over
                || hit.is_some()
                    && (hit == item || hit == Some(r.trigger) || sibling == Some(r.trigger));
            if over && corner.is_some() {
                r.hovered = true;
            }
            if over == r.hovered {
                r.until = None;
            } else {
                r.until
                    .get_or_insert(now + Ns::from(r.delay_ms) * 1_000_000);
            }
        }
        self.update_reveals(now);
    }

    pub(crate) fn update_reveals(&mut self, now: Ns) {
        if self.screen.reveals.is_empty() {
            return;
        }
        let focus = match self.seat.router.focus() {
            Target::Native(i) => Some(self.screen.reveal_target(i)),
            _ => None,
        };
        let sibling = self.reveal_trigger_of(focus);
        let mut changed = false;
        let recs: Vec<(Row, RevealRec)> =
            self.screen.reveals.iter().map(|(r, v)| (*r, *v)).collect();
        for (row, mut r) in recs {
            let item = match self.shell.placements.content.get(row as usize) {
                Some(ContentRef::Native(i)) => Some(*i),
                _ => None,
            };
            if r.until.is_some_and(|u| now >= u) {
                r.hovered = !r.hovered;
                r.until = None;
                self.screen.reveals.insert(row, r);
            }
            let edit = self.workspace_mode(self.row_workspace(row)) == Mode::Edit;
            let held = match self.screen.controls.get(&row) {
                Some(WorkspaceControl::Drawer) => focus.is_some() && focus == item,
                Some(WorkspaceControl::Toolbar) => edit,
                _ => {
                    edit || focus.is_some()
                        && (focus == item || focus == Some(r.trigger) || sibling == Some(r.trigger))
                }
            };
            let shown =
                (held || r.hovered) && !self.hidden_with_window(row) && !self.held_hidden(row);
            if (row as usize) < self.shell.placements.flags.len()
                && self.shell.placements.hidden(row) == shown
            {
                self.set_hidden(row, !shown);
                self.sync_corner(row);
                changed = true;
            }
        }
        if changed {
            self.arm_dirty(now);
        }
    }

    pub(crate) fn reveal_deadline(&self) -> Option<Ns> {
        self.screen.reveals.values().filter_map(|r| r.until).min()
    }

    pub fn set_workspace_control(&mut self, item: ItemId, control: WorkspaceControl) {
        if let Some(row) = self.item_row(item) {
            if self.screen.controls.insert(row, control) != Some(control) {
                self.sync_corner(row);
                if matches!(
                    control,
                    WorkspaceControl::Panel { .. } | WorkspaceControl::Drawer
                ) {
                    self.place_pinned(row);
                    self.work_rect_changed();
                }
                self.restack(row);
            }
            if self.workspace_control_locked(row) {
                self.unselect_row(row);
            }
        }
    }

    pub(crate) fn workspace_control(&self, row: Row) -> bool {
        self.screen.controls.contains_key(&row)
    }

    pub fn toolbar_layout(&self, item: ItemId) -> Option<(u8, [f32; 4], [f32; 2])> {
        let row = self.item_row(item)?;
        if self.workspace_control_locked(row)
            || self.screen.controls.get(&row) != Some(&WorkspaceControl::Toolbar)
        {
            return None;
        }
        let pl = &self.shell.placements;
        let ws = self.screen_canvas(pl.workspace[row as usize])?;
        let b = pl.bounds(row);
        Some((ws, self.pin_area(row)?, [b.x0 as f32, b.y1 as f32]))
    }

    pub(crate) fn toolbar_item(&self, row: Row) -> bool {
        matches!(
            self.screen.controls.get(&row),
            Some(WorkspaceControl::Toolbar | WorkspaceControl::Button)
        )
    }

    pub(crate) fn control_minimum(&self, row: Row) -> Option<[f32; 2]> {
        self.screen.controls.get(&row).map(|control| match control {
            WorkspaceControl::Panel { .. } => [240.0, 200.0],
            WorkspaceControl::Corner | WorkspaceControl::DrawerCorner => [40.0, 40.0],
            _ => [48.0, 48.0],
        })
    }

    pub(crate) fn constrain_control(
        &mut self,
        row: Row,
        resize_from: Option<[f32; 2]>,
    ) -> Option<[f32; 2]> {
        let Some(min) = self.control_minimum(row) else {
            return resize_from;
        };
        let Some(pin) = self.row_pin(row) else {
            return resize_from;
        };
        let Some(area) = self.pin_area(row) else {
            return resize_from;
        };
        let (centre, size) = self.wanted_box(row);
        let own = [size[0].max(min[0]), size[1].max(min[1])];
        let top_left = std::array::from_fn(|i| centre[i] as f32 - size[i] * pin.scale * 0.5);
        let moved = pin.moved_to(top_left, own, area);
        let (given, rect) = pinned_box(&moved, own, area);
        let authored =
            resize_from.map(|from| self.screen.clamped.remove(&row).map_or(from, |p| p.0));
        let target = std::array::from_fn(|i| f64::from(rect[i] + rect[i + 2] * 0.5));
        if given != size {
            self.resize_row(row, given, target);
        } else if target != centre {
            self.move_row(row, target[0], target[1]);
        }
        authored
    }

    pub(crate) fn workspace_control_locked(&self, row: Row) -> bool {
        if self.row_fill(row) == Some(CoverRect::Workspace) {
            return true;
        }
        if !self.workspace_control(row) {
            return false;
        }
        self.screen.editing_controls != Some(self.row_workspace(row))
    }

    pub(crate) fn edit_workspace_controls(&mut self, workspace: Option<u8>) {
        self.screen.editing_controls =
            workspace.filter(|&ws| self.workspace_mode(ws) == Mode::Edit);
        let rows = self.seat.selection.rows().to_vec();
        if self.set_selected(&rows) {
            self.selection_changed();
        }
    }

    pub(crate) fn workspace_mode(&self, workspace: u8) -> Mode {
        self.shell
            .workspaces
            .get(workspace as usize)
            .map_or(Mode::Normal, |ws| ws.mode)
    }

    pub(crate) fn output_mode(&self, output: usize) -> Mode {
        self.shown_workspace(output)
            .map_or(Mode::Normal, |ws| self.workspace_mode(ws))
    }

    pub(crate) fn active_mode(&self) -> Mode {
        self.output_mode(self.active_output())
    }

    pub fn set_edit_mode(&mut self, on: bool) {
        if let Some(workspace) = self.active_workspace() {
            self.set_workspace_edit_mode(workspace, on);
        }
    }

    pub(crate) fn set_workspace_edit_mode(&mut self, workspace: u8, on: bool) {
        let mode = if on { Mode::Edit } else { Mode::Normal };
        if self
            .shell
            .workspaces
            .get(workspace as usize)
            .is_none_or(|ws| ws.mode == mode)
            || !on && !self.spatial_may_leave_edit(workspace)
        {
            return;
        }
        self.shell.workspaces[workspace as usize].mode = mode;
        if self.active_workspace() == Some(workspace) {
            self.cancel_record_input();
            if on {
                self.release_workspace_focus();
            }
        }
        if self.screen.editing_controls == Some(workspace) {
            self.edit_workspace_controls(None);
        }
        let rows: Vec<Row> = self
            .screen
            .visible
            .iter()
            .filter(|(r, v)| **v == Visible::EditMode && self.row_workspace(**r) == workspace)
            .map(|(r, _)| *r)
            .collect();
        for row in rows {
            self.apply_visible(row);
        }
        self.update_reveals(now_ns());
        self.work_rect_changed();
        self.send_ui(UiEvent::Mode {
            workspace,
            edit: on,
        });
        self.area_watch_follow();
    }

    pub(crate) fn note_focus_taken(&mut self, from: Target, to: Target) {
        if from == to {
            return;
        }
        self.cancel_hand();
        self.recent_used(to);
        let on = self.holds_workspace_focus(to);
        if self.holds_workspace_focus(from) != on {
            self.send_ui(UiEvent::KeyboardHeld { on });
        }
        for (target, gained) in [(from, false), (to, true)] {
            if let Target::Program(window) = target {
                let masks = if gained {
                    self.seat.keyboard.masks()
                } else {
                    [0; 4]
                };
                self.tell_program(window, ProgramEv::Focus { gained, masks });
            }
        }
        if let Target::Native(item) = to {
            self.screen.restore.insert(item, from);
        }
    }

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
            self.route_focus(back, false);
        }
    }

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

    pub(crate) fn key_owner(&self) -> Option<ItemId> {
        self.screen.capture.or(self.screen.modal)
    }

    pub(crate) fn screen_forget(&mut self, row: Row, item: ItemId) -> Vec<Row> {
        self.trial_hud(item, None);
        self.screen.trial_huds.retain(|_, (_, r, _)| *r != row);
        self.close_file_picker(item);
        self.drop_window_pin(item);
        self.drop_previews_of(item);
        self.drop_holes_of(item);
        self.clear_pin(row);
        self.screen.layers.remove(&row);
        self.screen.visible.remove(&row);
        self.screen.controls.remove(&row);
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

    pub(crate) fn tooltip_deadline(&self) -> Option<Ns> {
        self.screen.tooltips.iter().filter_map(|t| t.until).min()
    }

    pub fn set_highlight(&mut self, target: Option<(ItemId, u32, [f32; 4])>) {
        self.screen.highlight =
            target.map(|(anchor, slot, rect)| HighlightRec { anchor, slot, rect });
        self.place_highlight();
    }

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

    pub fn hide_tooltips(&mut self) {
        if let Some((item, node, g, false)) = self.screen.tip_hover {
            self.screen.tip_hover = Some((item, node, g, true));
        }
        while !self.screen.tooltips.is_empty() {
            self.hide_tooltip_at(0, false);
        }
    }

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

    pub fn close_popup(&mut self, popup: ItemId) {
        self.screen.popups.retain(|p| p.popup != popup);
        self.set_visible(popup, Visible::Shown(false));
    }

    pub fn control_on_screen(
        &self,
        o: usize,
        anchor: ItemId,
        slot: u32,
        rect: [f32; 4],
    ) -> Option<[f32; 4]> {
        self.project_control(o, anchor, slot, rect).map(|(r, _)| r)
    }

    fn project_control(
        &self,
        o: usize,
        anchor: ItemId,
        slot: u32,
        rect: [f32; 4],
    ) -> Option<([f32; 4], f32)> {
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
            r.cell[0] as f64 * crate::geom::CELL + r.off[0] as f64,
            r.cell[1] as f64 * crate::geom::CELL + r.off[1] as f64,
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
        let camera=self.spatial_camera(view);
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
            let d = if let Some(cam) = camera {
                let z = r.cell[2] as f64 * crate::geom::CELL + f64::from(r.off[2])
                    + f64::from(r.m0[2]) * f64::from(q[0]) + f64::from(r.m1[2]) * f64::from(q[1]);
                let world=lince_world::math::DVec3::new(w[0],w[1],z);
                let [x,y,_]=cam.project((world-cam.pos).as_vec3())?;
                [
                    f64::from(t.x0) + (1.+f64::from(x))*0.5*f64::from(t.width()),
                    f64::from(t.y0) + (1.+f64::from(y))*0.5*f64::from(t.height()),
                ]
            } else { self.world_to_device(view,w) };
            for k in 0..2 {
                lo[k] = lo[k].min(d[k] / scale);
                hi[k] = hi[k].max(d[k] / scale);
            }
        }
        let bounds = [
            lo[0] as f32,
            lo[1] as f32,
            (hi[0] - lo[0]) as f32,
            (hi[1] - lo[1]) as f32,
        ];
        let zoom = v.camera.zoom as f32 * self.shell.placements.resolved[row as usize].scale;
        Some((bounds, zoom.clamp(0.05, 20.0)))
    }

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
            let actions = p.side == PopupSide::ItemActions;
            let bounds = if actions {
                CoverRect::Usable
            } else {
                CoverRect::Output
            };
            let anchor = if actions {
                self.item_row(p.anchor)
                    .and_then(|r| self.window_on_screen(o, r))
                    .or_else(|| self.control_on_screen(o, p.anchor, p.slot, p.rect))
                    .map(|r| (r, 1.0))
            } else {
                self.project_control(o, p.anchor, p.slot, p.rect)
            };
            let (Some((anchor, scale)), Some(area)) = (anchor, self.screen_rect(o, bounds)) else {
                continue;
            };
            let r = place_popup(
                anchor.map(|x| x / scale),
                p.size,
                area.map(|x| x / scale),
                p.side,
            );
            let rescaled = self.shell.placements.resolved[row as usize].scale != scale;
            if rescaled || r != p.placed {
                self.screen.popups[k].placed = r;
                if rescaled {
                    self.set_area_scale(row, scale);
                }
                self.set_scaled_row_box(row, r, scale);
            }
        }
    }

    pub(crate) fn press_dismisses_popups(&mut self, hit_item: Option<(ItemId, [f32; 2])>) {
        if self
            .screen
            .popups
            .iter()
            .all(|p| p.side == PopupSide::ItemActions)
            || hit_item.is_some_and(|(item, local)| {
                self.screen.popups.iter().any(|p| {
                    if p.side == PopupSide::ItemActions {
                        return false;
                    }
                    if p.popup == item {
                        return true;
                    }
                    if p.anchor != item {
                        return false;
                    }
                    if !self.item_row(item).is_some_and(|r| self.toolbar_item(r)) {
                        return true;
                    }
                    let [x, y] = self
                        .nodes
                        .composed(p.slot)
                        .and_then(|xf| crate::scene::nodes::invert(&xf))
                        .map_or(local, |inv| crate::scene::nodes::apply(&inv, local));
                    let [left, top, width, height] = p.rect;
                    x >= left && x < left + width && y >= top && y < top + height
                })
            })
        {
            return;
        }
        for p in std::mem::take(&mut self.screen.popups) {
            if p.side == PopupSide::ItemActions {
                self.screen.popups.push(p);
                continue;
            }
            self.set_visible(p.popup, Visible::Shown(false));
            self.send_ui(UiEvent::PopupDismissed { popup: p.popup });
        }
    }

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
        self.clear_pin(row);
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

    pub(crate) fn window_pins_moved(&mut self) {
        if !self.screen.window_pins.is_empty() {
            self.screen.pins_due = true;
        }
    }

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

    fn row_grabbed(&self, row: Row) -> bool {
        use crate::stage::input::Grab;
        let seat = &self.seat;
        matches!(seat.grab, Grab::Move { row: r, .. } | Grab::Resize { row: r, .. } if r == row)
            || seat.moving.iter().any(|m| m.0 == row)
            || seat.resizing.iter().any(|m| m.0 == row)
    }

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

    #[cfg(target_os = "linux")]
    #[test]
    fn hovering_the_usable_corner_shows_the_strip_immediately_and_hides_after_200ms() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            s.set_usable(0, Some([12., 10., 780., 450.]));
            let mut add = |role, x| {
                let item = s
                    .add_item(
                        ws,
                        Pose::flat(0., 0.),
                        [20., 20., 0.],
                        0,
                        Authority::Authored,
                    )
                    .unwrap();
                let mut pin = ScreenPin::at([x, 0.]);
                pin.anchor = [0., 1.];
                s.set_item_pin(item, Some(pin));
                s.set_workspace_control(item, role);
                s.set_visible(item, Visible::Always);
                (item, s.item_row(item).unwrap())
            };
            let (corner, mark) = add(WorkspaceControl::Corner, 0.);
            let (bar, entry) = add(WorkspaceControl::Toolbar, 0.);
            let (_, button) = add(WorkspaceControl::Button, 50.);
            s.set_reveal(bar, corner, 200);
            let start = now_ns();
            s.reveal_hover(None, Some((0, [11., 459.])), start);
            assert!(s.reveal_deadline().is_none());
            assert!(!s.shell.placements.hidden(mark));
            assert!(s.shell.placements.hidden(entry));
            assert!(s.shell.placements.hidden(button));
            s.reveal_hover(None, Some((0, [12., 459.])), start);
            assert!(s.reveal_deadline().is_none());
            assert!(s.shell.placements.hidden(mark));
            assert!(!s.shell.placements.hidden(entry));
            assert!(!s.shell.placements.hidden(button));
            s.reveal_hover(None, None, start + 150_000_000);
            s.reveal_hover(None, Some((0, [80., 435.])), start + 250_000_000);
            assert!(s.reveal_deadline().is_none());
            s.reveal_hover(None, None, start + 300_000_000);
            s.update_reveals(start + 499_999_999);
            assert!(s.shell.placements.hidden(mark));
            s.update_reveals(start + 500_000_000);
            assert!(!s.shell.placements.hidden(mark));
            assert!(s.shell.placements.hidden(entry));
            assert!(s.shell.placements.hidden(button));
            s.set_visible(bar, Visible::Always);
            assert!(s.shell.placements.hidden(mark));
            assert!(!s.shell.placements.hidden(entry));
            assert!(!s.shell.placements.hidden(button));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_trigger_on_a_toolbar_keeps_its_popup_open() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let mut add = || {
                s.add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [150., 24., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap()
            };
            let bar = add();
            let popup = add();
            s.set_item_pin(bar, Some(ScreenPin::at([0., 0.])));
            s.set_workspace_control(bar, WorkspaceControl::Toolbar);
            s.open_popup(
                popup,
                bar,
                0,
                [90., 6., 36., 36.],
                [300., 100.],
                PopupSide::AboveCentred,
                layer::MENU,
            );
            s.press_dismisses_popups(Some((bar, [108., 24.])));
            s.press_dismisses_popups(Some((popup, [24., 24.])));
            assert_eq!(s.screen.popups.len(), 1);
            s.press_dismisses_popups(Some((bar, [66., 24.])));
            assert!(s.screen.popups.is_empty());
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_bottom_right_corner_opens_immediately_and_the_drawer_stays_while_typing() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            s.set_usable(0, Some([0., 0., 800., 470.]));
            let mut add = |size: [f32; 2]| {
                s.add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [size[0] * 0.5, size[1] * 0.5, 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap()
            };
            let handle = add([24., 24.]);
            let panel = add([450., 640.]);
            let popup = add([360., 120.]);
            let mut pin = ScreenPin::at([0., 0.]);
            pin.anchor = [1., 1.];
            s.set_item_pin(handle, Some(pin));
            s.set_workspace_control(handle, WorkspaceControl::DrawerCorner);
            let mark = s.item_row(handle).unwrap();
            pin.anchor = [1., 0.];
            s.set_item_pin(panel, Some(pin));
            s.set_workspace_control(panel, WorkspaceControl::Drawer);
            s.set_reveal(panel, handle, 100);
            let row = s.item_row(panel).unwrap();
            assert!(s.shell.placements.hidden(row));
            assert!(!s.shell.placements.hidden(mark));
            let start = now_ns();
            s.reveal_hover(None, Some((0, [799., 469.])), start);
            assert!(s.shell.placements.hidden(mark));
            assert!(!s.shell.placements.hidden(row));
            s.reveal_hover(None, Some((0, [680., 200.])), start + 100_000_000);
            assert!(!s.shell.placements.hidden(row));
            s.reveal_hover(None, None, start + 120_000_000);
            s.update_reveals(start + 219_999_999);
            assert!(!s.shell.placements.hidden(row));
            s.update_reveals(start + 230_000_000);
            assert!(s.shell.placements.hidden(row));
            assert!(!s.shell.placements.hidden(mark));
            s.set_usable(0, Some([0., 0., 900., 750.]));
            let bounds = s.shell.placements.bounds(row);
            assert_eq!(
                (bounds.x0, bounds.x1, bounds.y0, bounds.y1),
                (450., 900., 0., 750.)
            );
            s.reveal_hover(None, Some((0, [899., 749.])), start + 240_000_000);
            assert!(!s.shell.placements.hidden(row));
            s.open_popup(
                popup,
                panel,
                0,
                [8., 12., 80., 30.],
                [360., 120.],
                PopupSide::Below,
                layer::MENU,
            );
            s.reveal_hover(Some(popup), None, start + 250_000_000);
            assert!(s.reveal_deadline().is_none());
            s.close_popup(popup);
            s.set_focus(Target::Native(panel), false);
            s.reveal_hover(None, None, start + 250_000_000);
            s.update_reveals(start + 400_000_000);
            assert!(!s.shell.placements.hidden(row));
            s.dismiss(panel);
            s.set_reveal(panel, handle, 100);
            assert!(s.shell.placements.hidden(row));
            assert!(!s.shell.placements.hidden(mark));
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn edit_panels_and_work_areas_follow_each_canvas_across_monitors() {
        use crate::harness::{NullStageConfig, spawn_null};
        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "External".into();
        cfg.outputs.push(other);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _, ()) = spawn_null(cfg, ends, |s| {
            let (a, b, c) = (s.add_workspace(), s.add_workspace(), s.add_workspace());
            let left = s.add_view(0, a);
            s.add_view(1, b);
            let [first, second] = [a, b].map(|ws| {
                let panel = s
                    .add_item(
                        ws,
                        Pose::flat(0., 0.),
                        [210., 320., 0.],
                        0,
                        Authority::Authored,
                    )
                    .unwrap();
                s.set_item_pin(panel, Some(ScreenPin::at([0., 0.])));
                s.set_workspace_control(
                    panel,
                    WorkspaceControl::Panel {
                        width: 420,
                        reserve: 52,
                    },
                );
                s.set_visible(panel, Visible::EditMode);
                s.item_row(panel).unwrap()
            });
            let full = s.work_rect(0).unwrap();
            s.activate_output(0);
            s.set_edit_mode(true);
            assert!(!s.shell.placements.hidden(first));
            assert!(s.shell.placements.hidden(second));
            assert!(s.work_rect(0).unwrap()[2] < full[2]);
            assert_eq!(s.work_rect(1), Some(full));
            s.activate_output(1);
            assert_eq!(s.active_mode(), Mode::Normal);
            s.set_edit_mode(true);
            assert!(!s.shell.placements.hidden(first));
            assert!(!s.shell.placements.hidden(second));
            assert!(s.set_view_workspace(left, c));
            assert_eq!(s.active_mode(), Mode::Normal);
            assert_eq!(s.work_rect(0), Some(full));
            assert_eq!(s.output_mode(1), Mode::Edit);
            assert!(s.set_view_workspace(left, a));
            assert_eq!(s.active_mode(), Mode::Edit);
            s.set_edit_mode(false);
            assert!(s.shell.placements.hidden(first));
            assert!(!s.shell.placements.hidden(second));
            assert_eq!(s.work_rect(0), Some(full));
            assert!(s.work_rect(1).unwrap()[2] < full[2]);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_panel_resize_saves_the_authored_size_through_output_changes() {
        use crate::harness::{NullStageConfig, spawn_null};
        use crate::shell::LayoutEdit;
        use crate::stage::input::Grab;
        use lince_scene::{Pid, PlacementValue, SceneOp};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let panel = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [210., 320., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let pid = Pid::generate();
            s.set_workspace_pid(ws, Pid::generate());
            s.set_item_pid(panel, pid);
            s.set_item_pin(panel, Some(ScreenPin::at([0., 0.])));
            s.set_workspace_control(
                panel,
                WorkspaceControl::Panel {
                    width: 420,
                    reserve: 52,
                },
            );
            s.set_edit_mode(true);
            s.edit_workspace_controls(Some(ws));
            let row = s.item_row(panel).unwrap();
            let (pos, size) = s.wanted_box(row);
            let view = s.view_of_row(0, row).unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            s.set_gesture_sink(move |gesture| send.send(gesture.edit).unwrap());
            s.seat.grab = Grab::Resize {
                row,
                view,
                edges: 0,
                start: pos,
                size,
                pos,
            };
            s.resize_row(row, [500., 360.], [250., 180.]);
            s.set_usable(0, Some([0., 0., 800., 470.]));
            s.seat.grab = Grab::None;
            s.placements_changed_by_user(&[(row, pos, Some(size))]);
            let LayoutEdit::Boxes(boxes) = receive.try_recv().unwrap() else {
                panic!()
            };
            assert_eq!(
                boxes[0].resize,
                Some((lince_wire::screen::EDIT_PANEL_SIZE, [500., 360.]))
            );
            s.set_usable(0, Some([0., 0., 380., 470.]));
            assert_eq!(s.wanted_size(row), [380., 360.]);
            s.set_usable(0, None);
            assert_eq!(s.wanted_size(row), [500., 360.]);
            for size in [lince_wire::screen::EDIT_PANEL_SIZE, [500., 360.]] {
                s.replay(&[SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Natural(size),
                }]);
            }
            assert_eq!(s.wanted_size(row), [500., 360.]);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_floor_leaves_the_screen_and_returns_behind_world_items_in_plan_view() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            s.add_item(ws, Pose::flat(0.,0.), [100.,50.,0.],0,Authority::Authored).unwrap();
            let base = s.add_item(ws, Pose::flat(0.,0.), [400.,240.,0.],0,Authority::Authored).unwrap();
            let row = s.item_row(base).unwrap();
            for _ in 0..3 {
                s.fill_row(row, Some(CoverRect::Output));
                assert_ne!(s.shell.placements.workspace[row as usize], ws);
                s.fill_row(row, Some(CoverRect::Workspace));
                assert_eq!(s.shell.placements.workspace[row as usize], ws);
                assert!(s.row_pin(row).is_none());
                assert_eq!(s.shell.workspaces[ws as usize].z_list[0],row);
            }
        }).unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn canvas_menus_and_submenus_follow_zoom_without_reflowing() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            let mut add = || {
                s.add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [100., 50., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap()
            };
            let owner = add();
            let menu = add();
            let child = add();
            s.open_popup(
                menu,
                owner,
                0,
                [80., 36., 40., 14.],
                [200., 100.],
                PopupSide::Below,
                layer::MENU,
            );
            s.open_popup(
                child,
                menu,
                0,
                [10., 8., 20., 10.],
                [80., 40.],
                PopupSide::Below,
                layer::MENU,
            );
            for zoom in [1., 0.5, 0.25, 1.5, 1.] {
                s.set_camera(view, [0., 0.], zoom);
                s.place_popups();
                let z = zoom as f32;
                for (item, x, y, w, h) in
                    [(menu, -20., 4., 200., 100.), (child, -10., 26., 80., 40.)]
                {
                    let row = s.item_row(item).unwrap();
                    assert_eq!(s.wanted_size(row), [w, h]);
                    let actual = s.control_on_screen(0, item, 0, [0., 0., w, h]).unwrap();
                    let expected = [400. + x * z, 240. + y * z, w * z, h * z];
                    for (a, b) in actual.into_iter().zip(expected) {
                        assert!((a - b).abs() < 0.01, "{actual:?} vs {expected:?}");
                    }
                }
            }
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn panel_and_item_actions_follow_the_visible_frame_when_the_output_changes() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let panel = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [210., 320., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let actions = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [400., 22., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.set_edit_mode(true);
            s.set_item_pin(panel, Some(ScreenPin::at([0., 0.])));
            s.set_workspace_control(
                panel,
                WorkspaceControl::Panel {
                    width: 392,
                    reserve: 52,
                },
            );
            s.set_usable(0, Some([0., 32., 800., 448.]));
            let row = s.item_row(panel).unwrap();
            let size = s.shell.placements.half_ext[row as usize];
            assert_eq!(size[..2], [196., 198.]);
            assert_eq!(s.work_rect(0), Some([392., 32., 408., 448.]));
            s.open_popup(
                actions,
                panel,
                0,
                [0.; 4],
                [800., 44.],
                PopupSide::ItemActions,
                layer::MENU,
            );
            assert_eq!(s.screen.popups[0].placed, [8., 40., 784., 44.]);
            s.press_dismisses_popups(None);
            s.set_usable(0, Some([0., 0., 360., 480.]));
            s.place_popups();
            assert_eq!(s.screen.popups[0].placed, [8., 8., 344., 44.]);
            assert_eq!(s.shell.placements.half_ext[row as usize][..2], [180., 214.]);
            assert_eq!(s.constrain_control(row, None), None);
            s.set_usable(0, None);
            assert_eq!(s.shell.placements.half_ext[row as usize][..2], [196., 214.]);
            let from = s.wanted_size(row);
            s.resize_row(row, [300., 300.], [150., 150.]);
            assert_eq!(
                s.constrain_control(row, Some(from)),
                Some(lince_wire::screen::EDIT_PANEL_SIZE)
            );
            assert_eq!(s.wanted_size(row), [300., 300.]);
        })
        .unwrap();
        stage.stop().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn panels_use_output_coordinates_and_return_focus_to_the_program() {
        use crate::harness::{NullStageConfig, spawn_null};
        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "Second".into();
        cfg.outputs.push(other);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
            let ws = s.add_workspace();
            s.add_view(0, ws);
            let other = s.add_workspace();
            s.add_view(1, other);
            let program = s
                .map_window(ws, Pose::flat(0., 0.), [200., 100.], &[])
                .unwrap();
            let target = Target::Program(program);
            s.set_focus(target, false);
            let overlay = s.panel_workspace(1).unwrap();
            assert_ne!(overlay, other);
            let bar = s
                .map_window(overlay, Pose::flat(0., 0.), [300., 28.], &[])
                .unwrap();
            s.place_panel(bar, overlay, [150., 210.], layer::PANEL, false);
            s.set_usable(1, Some([0., 0., 300., 196.]));
            let row = s.window_row(bar).unwrap();
            assert_eq!(
                s.shell.placements.resolved[row as usize].pos[..2],
                [150., 210.]
            );
            s.set_focus(Target::Program(bar), false);
            assert_eq!(s.keyboard_target(), target);
            let panel = s
                .map_window(overlay, Pose::flat(0., 0.), [80., 80.], &[])
                .unwrap();
            s.place_panel(panel, overlay, [150., 120.], layer::MENU, true);
            s.set_focus(Target::Program(panel), false);
            assert_eq!(s.keyboard_target(), Target::Program(panel));
            assert_eq!(s.active_workspace(), Some(ws));
            s.activate_output(1);
            s.remove_panel(panel, target);
            assert_eq!(s.keyboard_target(), target);
            assert_eq!(s.active_workspace(), Some(other));
            s.remove_panel(bar, Target::None);
            assert_eq!(s.keyboard_target(), target);
        })
        .unwrap();
        stage.stop().unwrap();
    }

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
