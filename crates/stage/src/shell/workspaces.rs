use crate::geom::IRect;
use crate::host::Host;
use crate::input::camera::{SLIDE_OMEGA, Spring, ZOOM_MAX, ZOOM_MIN};
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, Row};
use crate::shell::view::{FlatCamera, Lod};
use crate::stage::Stage;
use crate::time::{Ns, now_ns};
use lince_wire::UiEvent;
use lince_wire::screen::command;
use lince_world::camera::Camera;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureSettings {
    pub enabled: bool,
    pub sensitivity: f32,
    pub threshold: Option<f32>,
}

impl Default for GestureSettings {
    fn default() -> Self {
        GestureSettings {
            enabled: true,
            sensitivity: 1.0,
            threshold: None,
        }
    }
}

impl GestureSettings {
    pub(crate) fn commit_travel(&self, extent: f64, per_logical: f64) -> f64 {
        self.threshold.map_or(extent * COMMIT_SHARE, |t| {
            (f64::from(t) * per_logical).min(extent)
        })
    }
}
const COMMIT_SHARE: f64 = 0.25;
pub(crate) const FLING_LPX_S: f64 = 500.0;
const SETTLED_PX: f64 = 0.5;
const HISTORY: usize = 16;
pub(crate) const HIDDEN_RELEASE_NS: Ns = 2_000_000_000;

#[derive(Debug)]
#[non_exhaustive]
pub enum WorkspacesCtl {
    Show { view: u32, workspace: u8 },
    Order(Vec<u8>),
    Camera {
        workspace: u8,
        centre: [f64; 2],
        zoom: f64,
    },
    Spatial {
        workspace: u8,
        spatial: Option<(usize, Camera)>,
    },
    SpatialCamera { view: u32, camera: Camera },
    Probe {
        reply: std::sync::mpsc::Sender<WorkspacesProbe>,
    },
    History { output: usize, history: Vec<u8> },
}

pub type WorldView = (usize, Camera);

#[derive(Clone, Debug)]
pub struct WorkspacesProbe {
    pub views: Vec<(u8, IRect, Option<WorldView>)>,
    pub kept: Vec<Option<WorldView>>,
    pub outputs: Vec<Vec<u32>>,
    pub streams: Vec<[u32; 3]>,
    pub arena_free: u64,
    pub released: u64,
    pub history: Vec<Vec<u8>>,
}

impl WorkspacesProbe {
    pub fn stream_prims(&self, ws: u8) -> u32 {
        self.streams.get(ws as usize).map_or(0, |s| s.iter().sum())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpatialEntry {
    pub world: usize,
    pub camera: Camera,
}

fn camera_usable(c: &Camera) -> bool {
    let p = c.pos;
    let q = c.orient;
    [p.x, p.y, p.z].iter().all(|v| v.is_finite())
        && [q.x, q.y, q.z, q.w].iter().all(|v| v.is_finite())
        && c.fov_y > 0.0
        && c.fov_y < std::f32::consts::PI
        && c.near > 0.0
        && c.near.is_finite()
}

#[derive(Debug, Default)]
pub(crate) struct Switching {
    pub order: Vec<u8>,
    pub reported: Vec<Option<u8>>,
    pub slide: Option<WsSlide>,
    pub strips: Vec<Option<u32>>,
    pub hidden: Vec<Option<Ns>>,
    pub released: u64,
    pub history: Vec<Vec<u8>>,
    pub gestures: GestureSettings,
}

impl Switching {
    pub(crate) fn shown(&mut self, ws: u8) {
        if let Some(h) = self.hidden.get_mut(ws as usize) {
            *h = None;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct WsSlide {
    pub output: usize,
    pub view: u32,
    pub from: u8,
    pub base: FlatCamera,
    pub to: Option<u8>,
    pub to_camera: FlatCamera,
    pub offset: f64,
    pub speed: f64,
    pub release: Option<(Spring, bool)>,
}

fn point_through(t: IRect, ppl: f32, camera: &FlatCamera, pos: [f64; 2]) -> [f64; 2] {
    let ppu = camera.zoom * f64::from(ppl);
    let (cx, cy) = (
        f64::from(t.x0) + f64::from(t.width()) * 0.5,
        f64::from(t.y0) + f64::from(t.height()) * 0.5,
    );
    let (u, w) = ((pos[0] - cx) / ppu, (pos[1] - cy) / ppu);
    let (s, c) = f64::from(camera.rot).sin_cos();
    [
        camera.centre[0] + c * u - s * w,
        camera.centre[1] + s * u + c * w,
    ]
}

fn slide_rects(full: IRect, d: i32) -> (IRect, [f64; 2], IRect, [f64; 2]) {
    let (w, h) = (f64::from(full.width()), f64::from(full.height()));
    let fd = f64::from(d);
    let centre = [w * 0.5, (h - fd) * 0.5];
    if d >= 0 {
        (
            IRect::new(full.x0, full.y0 + d, full.x1, full.y1),
            centre,
            IRect::new(full.x0, full.y0, full.x1, full.y0 + d),
            [w * 0.5, h - fd * 0.5],
        )
    } else {
        (
            IRect::new(full.x0, full.y0, full.x1, full.y1 + d),
            centre,
            IRect::new(full.x0, full.y1 + d, full.x1, full.y1),
            [w * 0.5, -fd * 0.5],
        )
    }
}

impl<H: Host> Stage<H> {
    pub fn canvas_view(&self, o: usize) -> Option<u32> {
        self.outputs
            .get(o)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| !self.shell.views[v as usize].is_overlay())
    }

    pub fn shown_workspace(&self, o: usize) -> Option<u8> {
        self.canvas_view(o)
            .map(|v| self.shell.views[v as usize].workspace)
    }

    pub fn set_workspace_order(&mut self, order: &[u8]) {
        let mut out: Vec<u8> = Vec::with_capacity(order.len());
        for &w in order {
            if (w as usize) < self.shell.workspaces.len()
                && !self.is_screen_workspace(w)
                && !out.contains(&w)
            {
                out.push(w);
            }
        }
        self.shell.switching.order = out;
    }

    pub fn workspace_history(&self, o: usize) -> Vec<u8> {
        self.shell
            .switching
            .history
            .get(o)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_workspace_history(&mut self, o: usize, history: &[u8]) {
        let shown = self.shown_workspace(o);
        let mut h: Vec<u8> = Vec::with_capacity(history.len().min(HISTORY));
        for &w in history {
            if (w as usize) < self.shell.workspaces.len()
                && !self.is_screen_workspace(w)
                && Some(w) != shown
            {
                h.retain(|&x| x != w);
                h.push(w);
            }
        }
        let cut = h.len().saturating_sub(HISTORY);
        h.drain(..cut);
        let all = &mut self.shell.switching.history;
        if all.len() <= o {
            all.resize(o + 1, Vec::new());
        }
        all[o] = h;
    }

    fn note_history(&mut self, o: usize, old: u8, new: u8) {
        let all = &mut self.shell.switching.history;
        if all.len() <= o {
            all.resize(o + 1, Vec::new());
        }
        let h = &mut all[o];
        h.retain(|&w| w != old && w != new);
        h.push(old);
        if h.len() > HISTORY {
            h.remove(0);
        }
    }

    pub fn set_workspace_camera(&mut self, ws: u8, centre: [f64; 2], zoom: f64) {
        if (ws as usize) >= self.shell.workspaces.len()
            || !(centre[0].is_finite() && centre[1].is_finite() && zoom.is_finite())
        {
            self.counters.requests_ignored += 1;
            return;
        }
        let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        let w = &mut self.shell.workspaces[ws as usize];
        w.camera = Some(FlatCamera {
            centre,
            zoom,
            rot: w.camera.map_or(0.0, |c| c.rot),
        });
        let views: Vec<u32> = self.canvases_of(ws);
        for v in views {
            self.set_camera(v, centre, zoom);
        }
    }

    pub fn workspace_camera(&self, ws: u8) -> Option<([f64; 2], f64)> {
        let w = self.shell.workspaces.get(ws as usize)?;
        let cam = self
            .canvases_of(ws)
            .first()
            .map(|&v| self.shell.views[v as usize].camera)
            .or(w.camera)?;
        Some((cam.centre, cam.zoom))
    }

    pub fn set_workspace_view3d(&mut self, ws: u8, settings: lince_scene::View3d) {
        if settings.working_plane.is_finite()
            && settings.selection_depth.is_finite()
            && settings.selection_depth > 0.0
            && let Some(workspace) = self.shell.workspaces.get_mut(ws as usize)
        {
            workspace.view3d = settings;
        }
    }

    pub(crate) fn project_plan(&mut self, ws: u8, flat: bool) {
        let placements = &mut self.shell.placements;
        if !placements.plan(ws, flat) {
            return;
        }
        for &row in &self.shell.workspaces[ws as usize].z_list {
            if placements.resolved[row as usize].is_rotated() {
                self.tables.roots.write(row, placements.root(row));
            }
        }
        self.shell.mark_placements_changed(ws);
    }

    pub fn set_workspace_spatial(&mut self, ws: u8, spatial: Option<(usize, Camera)>) {
        let unusable =
            spatial.is_some_and(|(w, c)| w >= self.spatial.worlds.len() || !camera_usable(&c));
        if (ws as usize) >= self.shell.workspaces.len() || self.is_screen_workspace(ws) || unusable
        {
            self.counters.requests_ignored += 1;
            return;
        }
        let entry = spatial.map(|(world, camera)| SpatialEntry { world, camera });
        self.shell.workspaces[ws as usize].spatial = entry;
        self.project_plan(ws, entry.is_none());
        self.window_pins_moved_in(ws);
        for v in self.canvases_of(ws) {
            match entry {
                None => self.set_flat(v),
                Some(e) if self.spatial.view(v).is_some_and(|s| s.world == e.world) => {
                    let cam = self.camera_for(v, e.camera);
                    self.set_spatial_camera(v, cam);
                }
                Some(_) => {
                    self.set_flat(v);
                    self.enter_spatial(v);
                }
            }
        }
    }

    pub fn workspace_spatial_camera(&self, ws: u8) -> Option<Camera> {
        let w = self.shell.workspaces.get(ws as usize)?;
        self.canvases_of(ws)
            .iter()
            .find_map(|&v| self.spatial_camera(v))
            .or(w.spatial.map(|e| e.camera))
    }

    pub fn set_view_workspace(&mut self, view: u32, ws: u8) -> bool {
        if !self.restore_view_workspace(view, ws) {
            return false;
        }
        self.activate_output(self.shell.views[view as usize].output as usize);
        true
    }

    pub fn restore_view_workspace(&mut self, view: u32, ws: u8) -> bool {
        let Some(v) = self.shell.views.get(view as usize) else {
            self.counters.requests_ignored += 1;
            return false;
        };
        if v.is_overlay()
            || self.is_strip(view)
            || (ws as usize) >= self.shell.workspaces.len()
            || self.is_screen_workspace(ws)
        {
            self.counters.requests_ignored += 1;
            return false;
        }
        if self.shell.switching.slide.is_some() {
            self.end_slide(false);
        }
        if self.shell.views[view as usize].workspace != ws {
            let cam = self.entry_camera(ws);
            self.switch_view(view, ws, cam);
        } else {
            self.enter_spatial(view);
        }
        true
    }

    pub(crate) fn on_workspaces_ctl(&mut self, ctl: WorkspacesCtl) {
        match ctl {
            WorkspacesCtl::Show { view, workspace } => {
                self.set_view_workspace(view, workspace);
            }
            WorkspacesCtl::Order(order) => self.set_workspace_order(&order),
            WorkspacesCtl::Camera {
                workspace,
                centre,
                zoom,
            } => self.set_workspace_camera(workspace, centre, zoom),
            WorkspacesCtl::Spatial { workspace, spatial } => {
                self.set_workspace_spatial(workspace, spatial)
            }
            WorkspacesCtl::SpatialCamera { view, camera } => self.set_spatial_camera(view, camera),
            WorkspacesCtl::History { output, history } => {
                self.set_workspace_history(output, &history)
            }
            WorkspacesCtl::Probe { reply } => {
                let views = self
                    .shell
                    .views
                    .iter()
                    .enumerate()
                    .map(|(v, view)| {
                        (
                            view.workspace,
                            view.target,
                            self.spatial.view(v as u32).map(|s| (s.world, s.camera)),
                        )
                    })
                    .collect();
                let kept = self
                    .shell
                    .workspaces
                    .iter()
                    .map(|w| w.spatial.map(|e| (e.world, e.camera)))
                    .collect();
                let outputs = self.outputs.iter().map(|o| o.views.clone()).collect();
                let streams = self
                    .shell
                    .workspaces
                    .iter()
                    .map(|w| {
                        [
                            w.proxies.range.count,
                            w.edge_stream.range.count,
                            w.marks.range.count,
                        ]
                    })
                    .collect();
                let _ = reply.send(WorkspacesProbe {
                    views,
                    kept,
                    outputs,
                    streams,
                    arena_free: self.arena_alloc.free_prims(),
                    released: self.shell.switching.released,
                    history: self.shell.switching.history.clone(),
                });
            }
        }
    }

    fn camera_for(&self, view: u32, camera: Camera) -> Camera {
        let t = self.shell.views[view as usize].target;
        Camera {
            aspect: t.width().max(1) as f32 / t.height().max(1) as f32,
            ..camera
        }
    }

    fn leave_spatial(&mut self, view: u32) {
        let Some(entry) = self.spatial.view(view).map(|s| SpatialEntry {
            world: s.world,
            camera: s.camera,
        }) else {
            return;
        };
        let ws = self.shell.views[view as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
            w.spatial = Some(entry);
        }
        if self.seat.camera3d.view == Some(view) {
            self.camera_keys_released();
        }
        self.set_flat(view);
    }

    fn enter_spatial(&mut self, view: u32) {
        let ws = self.shell.views[view as usize].workspace;
        let Some(e) = self
            .shell
            .workspaces
            .get(ws as usize)
            .and_then(|w| w.spatial)
        else {
            return;
        };
        if e.world >= self.spatial.worlds.len() || self.is_spatial(view) {
            return;
        }
        let shown = self
            .canvases_of(ws)
            .into_iter()
            .filter(|&v| v != view)
            .find_map(|v| {
                self.spatial
                    .view(v)
                    .filter(|s| s.world == e.world)
                    .map(|s| s.camera)
            });
        let cam = self.camera_for(view, shown.unwrap_or(e.camera));
        self.set_spatial(view, e.world, cam);
    }

    pub(crate) fn canvases_of(&self, ws: u8) -> Vec<u32> {
        self.shell
            .workspaces
            .get(ws as usize)
            .map_or(Vec::new(), |w| {
                w.shown_by
                    .iter()
                    .copied()
                    .filter(|&v| !self.shell.views[v as usize].is_overlay() && !self.is_strip(v))
                    .collect()
            })
    }

    fn entry_camera(&self, ws: u8) -> FlatCamera {
        self.canvases_of(ws)
            .first()
            .map(|&v| self.shell.views[v as usize].camera)
            .or_else(|| {
                self.shell
                    .workspaces
                    .get(ws as usize)
                    .and_then(|w| w.camera)
            })
            .unwrap_or_default()
    }

    pub(crate) fn row_shown(&self, row: Row) -> bool {
        self.shell
            .placements
            .workspace
            .get(row as usize)
            .and_then(|&w| self.shell.workspaces.get(w as usize))
            .is_some_and(|w| {
                w.shown_by
                    .iter()
                    .any(|&v| !self.shell.views[v as usize].preview)
            })
    }

    pub(crate) fn point_view(&mut self, view: u32, ws: u8) {
        if self.shell.views[view as usize].workspace != ws {
            self.cancel_kanban_view(view);
            self.note_window_visibility(view, &[]);
        }
        let old = self.shell.views[view as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(old as usize) {
            w.shown_by.retain(|&x| x != view);
        }
        if old != ws {
            self.note_unshown(old);
        }
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize)
            && !w.shown_by.contains(&view)
        {
            w.shown_by.push(view);
        }
        self.shell.switching.shown(ws);
        let v = &mut self.shell.views[view as usize];
        v.workspace = ws;
        v.placements_changed = true;
        v.list_dirty = true;
        self.window_pins_moved();
    }

    fn switch_view(&mut self, view: u32, ws: u8, camera: FlatCamera) {
        self.leave_spatial(view);
        let (o, old, leaving) = {
            let v = &self.shell.views[view as usize];
            (v.output as usize, v.workspace, v.camera)
        };
        self.shell.workspaces[old as usize].camera = Some(leaving);
        self.note_history(o, old, ws);
        self.hold(
            1u32.checked_shl(o as u32).unwrap_or(0),
            crate::input::held::HeldKey::ViewWorkspace(view),
            crate::input::held::HeldOld::Workspace(old),
        );
        self.point_view(view, ws);
        self.shell.views[view as usize].camera = camera;
        if let Some(s) = self.seat.slides.get_mut(view as usize) {
            *s = None;
        }
        if self.seat.wheel_keep.is_some_and(|(v, _)| v == view) {
            self.seat.wheel_keep = None;
        }
        if let Some(s) = self.screen_follows_canvas(o, old, ws) {
            self.hold(
                1u32.checked_shl(o as u32).unwrap_or(0),
                crate::input::held::HeldKey::ViewWorkspace(s.0),
                crate::input::held::HeldOld::Workspace(s.1),
            );
        }
        self.release_switched(view);
        self.unshown_focus_and_selection(false);
        self.screen_unshown();
        self.tooltips_pressed();
        self.seat.ptr_cache = None;
        self.seat.hover_tested = None;
        if self.seat.output == o && self.seat.motion_due.is_none() {
            self.seat.motion_due = Some((o, self.seat.pos, now_ns()));
        }
        self.enter_spatial(view);
        self.damage_output(o);
        self.report_shown();
    }

    pub(crate) fn unshown_focus_and_selection(&mut self, selection_moved: bool) {
        let lost = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item).is_some_and(|r| !self.row_shown(r)),
            Target::Program(w) => self.window_row(w).is_some_and(|r| !self.row_shown(r)),
            Target::None => false,
        };
        if lost {
            self.focus_remembered();
        }
        let keep: Vec<Row> = self
            .seat
            .selection
            .rows()
            .iter()
            .copied()
            .filter(|&r| self.row_shown(r))
            .collect();
        let trimmed = keep.len() != self.seat.selection.rows().len() && self.set_selected(&keep);
        if trimmed || selection_moved {
            self.selection_changed();
        }
    }

    pub(crate) fn report_shown(&mut self) {
        let mut changed = false;
        for o in 0..self.outputs.len() {
            let Some(ws) = self.shown_workspace(o) else {
                continue;
            };
            let reported = &mut self.shell.switching.reported;
            if reported.len() <= o {
                reported.resize(o + 1, None);
            }
            if reported[o] != Some(ws) {
                changed = true;
                reported[o] = Some(ws);
                self.send_ui(UiEvent::WorkspaceShown {
                    output: o as u8,
                    workspace: ws,
                });
            }
        }
        if changed {
            self.activate_output(self.active_output());
        }
    }

    pub(crate) fn neighbour(&self, ws: u8, step: i32) -> Option<u8> {
        let order = &self.shell.switching.order;
        let k = order.iter().position(|&w| w == ws)? as i64 + i64::from(step);
        usize::try_from(k).ok().and_then(|k| order.get(k).copied())
    }

    pub(crate) fn workspace_command(&mut self, cmd: u32) -> bool {
        let at = cmd.wrapping_sub(command::SELECT_WORKSPACE);
        if !matches!(
            cmd,
            command::WORKSPACE_NEXT | command::WORKSPACE_PREVIOUS | command::WORKSPACE_BACK
        ) && at >= 256
        {
            return false;
        }
        let o = self.active_output();
        let Some(view) = self.canvas_view(o) else {
            return true;
        };
        let ws = self.shell.views[view as usize].workspace;
        let target = match cmd {
            command::WORKSPACE_NEXT => self.neighbour(ws, 1),
            command::WORKSPACE_PREVIOUS => self.neighbour(ws, -1),
            command::WORKSPACE_BACK => {
                let n = self.shell.workspaces.len();
                self.shell.switching.history.get(o).and_then(|h| {
                    h.iter()
                        .rev()
                        .copied()
                        .find(|&w| (w as usize) < n && w != ws)
                })
            }
            _ => self.shell.switching.order.get(at as usize).copied(),
        };
        if let Some(t) = target {
            self.set_view_workspace(view, t);
        }
        true
    }

    pub(crate) fn is_strip(&self, view: u32) -> bool {
        self.shell.switching.strips.contains(&Some(view))
    }

    fn strip_of(&self, o: usize) -> Option<u32> {
        self.shell.switching.strips.get(o).copied().flatten()
    }

    pub(crate) fn slide_workspace(&mut self, view: u32, travel: f32, speed: f32) {
        let mut s = match self.shell.switching.slide {
            Some(s) if s.view == view && s.release.is_none() => s,
            Some(_) => return,
            None => {
                let v = &self.shell.views[view as usize];
                if v.is_overlay()
                    || self.is_strip(view)
                    || self.key_owner().is_some()
                    || self.screen.files.open()
                    || self.outputs[v.output as usize].desc.height < 2
                {
                    return;
                }
                WsSlide {
                    output: v.output as usize,
                    view,
                    from: v.workspace,
                    base: v.camera,
                    to: None,
                    to_camera: FlatCamera::default(),
                    offset: 0.0,
                    speed: 0.0,
                    release: None,
                }
            }
        };
        let scale = f64::from(self.shell.views[view as usize].px_per_logical);
        let h = f64::from(self.outputs[s.output].desc.height);
        s.offset = (f64::from(travel) * scale).clamp(-h, h);
        s.speed = f64::from(speed) * scale;
        let want = if s.offset > 0.0 {
            self.neighbour(s.from, 1)
        } else if s.offset < 0.0 {
            self.neighbour(s.from, -1)
        } else {
            s.to
        };
        if want != s.to {
            self.retire_strip(s.output, true);
            s.to = want;
            if let Some(to) = want {
                s.to_camera = self.entry_camera(to);
                self.show_strip(s.output, s.view, to);
            }
        }
        self.shell.switching.slide = Some(s);
        self.apply_slide(&s);
    }

    pub fn set_gesture_settings(&mut self, settings: GestureSettings) {
        let sensitivity = if settings.sensitivity.is_finite() {
            settings.sensitivity.clamp(0.1, 8.0)
        } else {
            1.0
        };
        let threshold = settings
            .threshold
            .filter(|t| t.is_finite())
            .map(|t| t.clamp(16.0, 400.0));
        let settings = GestureSettings {
            enabled: settings.enabled,
            sensitivity,
            threshold,
        };
        if settings == self.shell.switching.gestures {
            return;
        }
        self.shell.switching.gestures = settings;
        if !settings.enabled
            && matches!(
                self.seat.gesture,
                Some(crate::stage::input::GestureAt::Kept { .. })
            )
        {
            self.seat.gesture = None;
            self.slide_released(true, 0.0);
        }
    }

    pub fn gesture_settings(&self) -> GestureSettings {
        self.shell.switching.gestures
    }

    pub(crate) fn slide_released(&mut self, cancelled: bool, speed: f32) {
        let Some(mut s) = self.shell.switching.slide else {
            return;
        };
        if s.release.is_some() {
            return;
        }
        if s.to.is_none() {
            self.end_slide(false);
            return;
        }
        let scale = f64::from(self.shell.views[s.view as usize].px_per_logical);
        s.speed = f64::from(speed) * scale;
        let h = f64::from(self.outputs[s.output].desc.height);
        let fast = s.speed.abs() >= FLING_LPX_S * scale && s.speed * s.offset > 0.0;
        let commit = !cancelled
            && s.to.is_some()
            && s.offset != 0.0
            && (s.offset.abs() >= self.shell.switching.gestures.commit_travel(h, scale) || fast);
        let end = if commit { h * s.offset.signum() } else { 0.0 };
        if commit {
            self.activate_output(s.output);
        }
        s.release = Some((
            Spring {
                x0: s.offset,
                v0: s.speed,
                to: end,
                omega: SLIDE_OMEGA,
                t0: now_ns(),
            },
            commit,
        ));
        self.shell.switching.slide = Some(s);
        self.damage_output(s.output);
    }

    pub(crate) fn workspace_slide_centre(&mut self, view: u32, t: Ns) -> Option<[f64; 2]> {
        let s = self.shell.switching.slide?;
        if view != s.view && Some(view) != self.strip_of(s.output) {
            return None;
        }
        if let Some((spring, _)) = s.release {
            let mut now = s;
            now.offset = spring.at(t).0;
            self.shell.switching.slide = Some(now);
            self.apply_slide(&now);
        }
        Some(self.shell.views[view as usize].camera.centre)
    }

    pub(crate) fn workspace_sliding(&self, view: u32) -> bool {
        self.shell.switching.slide.is_some_and(|s| {
            s.release.is_some() && (view == s.view || Some(view) == self.strip_of(s.output))
        })
    }

    pub(crate) fn slide_tick(&mut self, now: Ns) {
        let Some(s) = self.shell.switching.slide else {
            return;
        };
        let Some((spring, commit)) = s.release else {
            return;
        };
        if spring.settled(now, SETTLED_PX) {
            self.end_slide(commit);
        }
    }

    pub(crate) fn end_slide(&mut self, commit: bool) {
        let Some(s) = self.shell.switching.slide.take() else {
            return;
        };
        let full = self.outputs.get(s.output).map_or(IRect::default(), |out| {
            IRect::from_size(out.desc.width, out.desc.height)
        });
        self.window_pins_moved_in(s.from);
        let v = &mut self.shell.views[s.view as usize];
        v.target = full;
        v.camera = s.base;
        v.placements_changed = true;
        let commit_to = s.to.filter(|_| commit);
        self.retire_strip(s.output, commit_to.is_none());
        if let Some(to) = commit_to {
            self.switch_view(s.view, to, s.to_camera);
        }
        self.damage_output(s.output);
    }

    fn show_strip(&mut self, o: usize, view: u32, ws: u8) {
        let strip = match self.strip_of(o) {
            Some(v) => {
                self.point_view(v, ws);
                v
            }
            None => {
                let v = self.add_view(o, ws);
                self.outputs[o].views.retain(|&x| x != v);
                if self.shell.switching.strips.len() <= o {
                    self.shell.switching.strips.resize(o + 1, None);
                }
                self.shell.switching.strips[o] = Some(v);
                v
            }
        };
        let at = self.outputs[o]
            .views
            .iter()
            .position(|&x| x == view)
            .unwrap_or(0);
        self.outputs[o].views.insert(at, strip);
    }

    fn retire_strip(&mut self, o: usize, withdraw: bool) {
        let Some(strip) = self.strip_of(o) else {
            return;
        };
        if !self.outputs[o].views.contains(&strip) {
            return;
        }
        self.outputs[o].views.retain(|&v| v != strip);
        self.note_window_visibility(strip, &[]);
        let ws = self.shell.views[strip as usize].workspace;
        if let Some(w) = self.shell.workspaces.get_mut(ws as usize) {
            w.shown_by.retain(|&v| v != strip);
        }
        self.note_unshown(ws);
        let asked = self.shell.views[strip as usize].reset();
        if withdraw {
            self.withdraw_demand(&asked);
        }
        let pack = std::mem::replace(
            &mut self.packs[strip as usize],
            lince_wire::ArenaRange::EMPTY,
        );
        if !pack.is_empty() {
            self.retire_stage_range(pack);
        }
        self.lists[strip as usize] = crate::scene::drawlist::DrawList::default();
        self.damage_output(o);
    }

    pub(crate) fn withdraw_demand(&mut self, rows: &[Row]) {
        for &row in rows {
            self.refresh_demand(row, false);
        }
    }

    pub(crate) fn apply_demand_changes(&mut self) {
        for i in 0..self.demand_scratch.len() {
            let change = self.demand_scratch[i];
            self.refresh_demand(change.row, change.moving);
        }
        self.demand_scratch.clear();
    }

    fn refresh_demand(&mut self, row: Row, moving: bool) {
        let slot = row as usize;
        let Some(&ContentRef::Native(item)) = self.shell.placements.content.get(slot) else {
            return;
        };
        let ws = self.shell.placements.workspace[slot] as usize;
        let views = self.shell.workspaces[ws]
            .shown_by
            .iter()
            .map(|&v| &self.shell.views[v as usize]);
        let (level, scale) = crate::shell::view::View::shared_demand(views, row);
        if self.row_demand.len() <= slot {
            self.row_demand.resize(slot + 1, (Lod::Hidden, 0.));
        }
        let previous = self.row_demand[slot];
        if previous.0 == level && (level < Lod::Summary || previous.1 == scale) {
            return;
        }
        let (was, now) = (previous.0 >= Lod::Summary, level >= Lod::Summary);
        if was && !now {
            self.status.demanded.fetch_sub(1, Ordering::Relaxed);
        } else if now && !was {
            self.status.demanded.fetch_add(1, Ordering::Relaxed);
        }
        self.row_demand[slot] = (level, scale);
        self.send_ui(UiEvent::Demand {
            item,
            level,
            scale,
            moving,
        });
        self.counters.demand_events += 1;
    }

    pub(crate) fn note_unshown(&mut self, ws: u8) {
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        let holds = !(w.proxies.range.is_empty()
            && w.edge_stream.range.is_empty()
            && w.marks.range.is_empty());
        if !w.shown_by.is_empty() || !holds {
            return;
        }
        let hidden = &mut self.shell.switching.hidden;
        if hidden.len() <= ws as usize {
            hidden.resize(ws as usize + 1, None);
        }
        hidden[ws as usize].get_or_insert(now_ns());
    }

    pub(crate) fn release_deadline(&self) -> Option<Ns> {
        self.shell
            .switching
            .hidden
            .iter()
            .flatten()
            .min()
            .map(|&t| t.saturating_add(HIDDEN_RELEASE_NS))
    }

    pub(crate) fn release_hidden(&mut self, now: Ns) {
        if self.release_deadline().is_none_or(|d| d > now) {
            return;
        }
        for ws in 0..self.shell.switching.hidden.len() {
            let Some(since) = self.shell.switching.hidden[ws] else {
                continue;
            };
            if now < since.saturating_add(HIDDEN_RELEASE_NS) {
                continue;
            }
            self.shell.switching.hidden[ws] = None;
            if !self.shell.workspaces[ws].shown_by.is_empty() {
                continue;
            }
            let w = &mut self.shell.workspaces[ws];
            let ranges = [w.proxies.range, w.edge_stream.range, w.marks.range];
            for s in [&mut w.proxies, &mut w.edge_stream, &mut w.marks] {
                s.range = lince_wire::ArenaRange::EMPTY;
                s.dirty = true;
            }
            for r in ranges.into_iter().filter(|r| !r.is_empty()) {
                self.retire_stage_range(r);
            }
            self.shell.switching.released += 1;
        }
    }

    fn apply_slide(&mut self, s: &WsSlide) {
        let o = s.output;
        self.window_pins_moved_in(s.from);
        let full = IRect::from_size(self.outputs[o].desc.width, self.outputs[o].desc.height);
        let ppl = self.shell.views[s.view as usize].px_per_logical;
        let spatial = self.is_spatial(s.view);
        let h = full.height();
        let strip = self
            .strip_of(o)
            .filter(|v| self.outputs[o].views.contains(v));
        let (Some(strip), Some(_), true) = (strip, s.to, h >= 2) else {
            let v = &mut self.shell.views[s.view as usize];
            if v.target != full || v.camera != s.base {
                v.target = full;
                v.camera = s.base;
                v.placements_changed = true;
                self.damage_output(o);
            }
            return;
        };
        let d = (s.offset.round() as i32).clamp(-(h - 1), h - 1);
        let d = if d == 0 {
            if s.offset < 0.0 { -1 } else { 1 }
        } else {
            d
        };
        let (vt, vc, st, sc) = slide_rects(full, d);
        let v = &mut self.shell.views[s.view as usize];
        if spatial {
            v.target = IRect::new(full.x0, full.y0 + d, full.x1, full.y1 + d);
        } else {
            v.target = vt;
            v.camera = FlatCamera {
                centre: point_through(full, ppl, &s.base, vc),
                ..s.base
            };
        }
        v.placements_changed = true;
        let sv = &mut self.shell.views[strip as usize];
        sv.target = st;
        sv.camera = FlatCamera {
            centre: point_through(full, ppl, &s.to_camera, sc),
            ..s.to_camera
        };
        sv.placements_changed = true;
        self.damage_output(o);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_one_way_entry_lands_without_a_return_item_and_discards_stale_handoffs() {
        use crate::harness::{NullStageConfig, spawn_null};
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
            let source = s.add_workspace();
            let target = s.add_workspace();
            let view = s.add_view(0, source);
            let landing = [1315., -847., 200.];
            assert!(!s.enter_workspace_at(view, source, target, [f64::NAN; 3]));
            assert_eq!(s.shown_workspace(0), Some(source));
            assert!(s.enter_workspace_at(view, source, target, landing));
            assert_eq!(s.shown_workspace(0), Some(target));
            assert!(!s.enter_workspace_at(view, source, target, [0.; 3]));
            assert_eq!(s.view_camera(view), Some(([1315., -847.], 1.)));
        }).unwrap();
        stage.stop().unwrap();
    }

    #[test]
    fn a_slide_splits_the_output_and_the_two_views_meet_where_the_canvas_ends() {
        let full = IRect::from_size(800, 600);
        let (vt, vc, st, sc) = slide_rects(full, 200);
        assert_eq!(
            (vt, st),
            (IRect::new(0, 200, 800, 600), IRect::new(0, 0, 800, 200))
        );
        assert_eq!((vc, sc), ([400.0, 200.0], [400.0, 500.0]));
        let (vt, vc, st, sc) = slide_rects(full, -150);
        assert_eq!(
            (vt, st),
            (IRect::new(0, 0, 800, 450), IRect::new(0, 450, 800, 600))
        );
        assert_eq!((vc, sc), ([400.0, 375.0], [400.0, 75.0]));
        let base = FlatCamera {
            centre: [10.0, 20.0],
            zoom: 2.0,
            rot: 0.0,
        };
        let (vt, vc, st, sc) = slide_rects(full, 200);
        let v_centre = point_through(full, 1.0, &base, vc);
        let v_cam = FlatCamera {
            centre: v_centre,
            ..base
        };
        let top = point_through(vt, 1.0, &v_cam, [400.0, 200.0]);
        assert_eq!(top, point_through(full, 1.0, &base, [400.0, 0.0]));
        let to = FlatCamera {
            centre: [-500.0, 0.0],
            zoom: 1.0,
            rot: 0.0,
        };
        let s_cam = FlatCamera {
            centre: point_through(full, 1.0, &to, sc),
            ..to
        };
        assert_eq!(
            point_through(st, 1.0, &s_cam, [400.0, 200.0]),
            point_through(full, 1.0, &to, [400.0, 600.0])
        );
    }

    #[test]
    fn a_point_through_a_rotated_camera_turns_about_the_rectangles_centre() {
        let full = IRect::from_size(200, 100);
        let cam = FlatCamera {
            centre: [0.0, 0.0],
            zoom: 1.0,
            rot: std::f32::consts::FRAC_PI_2,
        };
        let p = point_through(full, 1.0, &cam, [150.0, 50.0]);
        assert!(
            (p[0] - 0.0).abs() < 1e-4 && (p[1] - 50.0).abs() < 1e-4,
            "{p:?}"
        );
    }
}
