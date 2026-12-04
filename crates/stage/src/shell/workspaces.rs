//! Switching the workspace a view shows (design: `05m` §1–§2, `02a` §2.4 "Workspace switch",
//! `02g` S7, `02` D1, `05d` §10, `05u` #33; DECISIONS.md DS-54, DS-55, DS-63).
//!
//! A view looks at one workspace. Pointing an output's canvas view at another
//! ([`Stage::set_view_workspace`]) costs a few µs on the Stage:
//! - the view takes the camera the workspace kept — the one a canvas shows it with now, else the
//!   one it was last seen with, else the saved one the Program gave
//!   ([`Stage::set_workspace_camera`]) — and the workspace it leaves keeps the view's;
//! - the view's visible set and demand are recomputed by the next frame, which redraws the whole
//!   output; Content hears the new demand nearest the centre first, and the rows the view no
//!   longer shows leave its demand (released by Content after 2 s, D1);
//! - the output's screen layer shows the pinned elements of the new workspace;
//! - keyboard focus, the selection, popups, grabs, touch points and the keys of a modal on what no
//!   view shows any more let go, and a press before the frame that shows the switch flips acts on
//!   nothing the old workspace held (C12.3);
//! - nothing is dropped: the old workspace keeps its rows, streams and Dynamics world, which keeps
//!   stepping until it settles and then sleeps (D1);
//! - Content and the Program hear `UiEvent::WorkspaceShown`;
//! - a view in 3D leaves it first, its workspace keeping its World and the 3D camera it was seen
//!   with, and a spatial workspace ([`Stage::set_workspace_spatial`]) is shown in 3D through the 3D
//!   camera it kept (DS-63).
//!
//! The user's order of workspaces ([`Stage::set_workspace_order`]) gives the next and previous one:
//! the commands `WORKSPACE_NEXT`, `WORKSPACE_PREVIOUS` and `SELECT_WORKSPACE + k`, and the
//! touchpad's three-finger vertical swipe. The swipe slides the canvas with the fingers, the
//! neighbouring workspace coming in beside it in a view of its own (the strip), and commits past a
//! quarter of the output or on a fast release; a cancelled or short swipe springs back (`05u` #33).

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

/// The user's settings of the touchpad's desktop gestures (`05d` §10; DS-121), the Program's
/// from the interface settings ([`Stage::set_gesture_settings`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureSettings {
    /// Off: the Stage keeps no swipe. Three and four fingers then go to the window under the
    /// pointer, as every other gesture does.
    pub enabled: bool,
    /// The fingers' travel times this is the gesture's (0.1 to 8; 1, the product's 100 %, by
    /// default): the pan, the workspace slide and the Overview swipe alike.
    pub sensitivity: f32,
    /// The travel, logical px after the sensitivity, past which a lifted workspace slide or
    /// Overview swipe commits (16 to 400); none: a quarter of the output (`05u` #33).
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
    /// The travel past which a lifted swipe commits on an output `extent` px along it, in the
    /// same px (`per_logical` of them to a logical px).
    pub(crate) fn commit_travel(&self, extent: f64, per_logical: f64) -> f64 {
        self.threshold.map_or(extent * COMMIT_SHARE, |t| {
            (f64::from(t) * per_logical).min(extent)
        })
    }
}
/// The share of the output a slide must travel to commit when the fingers lift (`05u` #33).
const COMMIT_SHARE: f64 = 0.25;
/// A release this fast along the slide, logical px a second, commits however short the travel.
pub(crate) const FLING_LPX_S: f64 = 500.0;
/// Within this many device px of its end a released slide is done.
const SETTLED_PX: f64 = 0.5;
/// How many workspaces an output's history keeps (DS-70).
const HISTORY: usize = 16;
/// How long a workspace no view shows keeps the streams the Stage encodes for it (`02` D1: what
/// leaves the view is released 2 s later, as Content releases its chunks; DS-66).
pub(crate) const HIDDEN_RELEASE_NS: Ns = 2_000_000_000;

/// The Program's calls of this module, played by a test (`StageCtl::Workspaces`).
#[derive(Debug)]
#[non_exhaustive]
pub enum WorkspacesCtl {
    /// [`Stage::set_view_workspace`].
    Show { view: u32, workspace: u8 },
    /// [`Stage::set_workspace_order`].
    Order(Vec<u8>),
    /// [`Stage::set_workspace_camera`].
    Camera {
        workspace: u8,
        centre: [f64; 2],
        zoom: f64,
    },
    /// [`Stage::set_workspace_spatial`].
    Spatial {
        workspace: u8,
        spatial: Option<(usize, Camera)>,
    },
    /// A spatial view's camera moves ([`Stage::set_spatial_camera`]), as the 3D camera's input
    /// moves it.
    SpatialCamera { view: u32, camera: Camera },
    /// What every view shows and what every workspace keeps.
    Probe {
        reply: std::sync::mpsc::Sender<WorkspacesProbe>,
    },
    /// [`Stage::set_workspace_history`].
    History { output: usize, history: Vec<u8> },
}

/// A World (its index) and a 3D camera.
pub type WorldView = (usize, Camera);

/// What `WorkspacesCtl::Probe` answers.
#[derive(Clone, Debug)]
pub struct WorkspacesProbe {
    /// Per view: its workspace, its rectangle on its output, and its World and 3D camera while it
    /// shows its workspace in 3D.
    pub views: Vec<(u8, IRect, Option<WorldView>)>,
    /// Per workspace: its World and the 3D camera a view takes when it comes to it (DS-63).
    pub kept: Vec<Option<WorldView>>,
    /// Each output's views, bottom to top.
    pub outputs: Vec<Vec<u32>>,
    /// Per workspace: the prims of its proxy, edge and marks streams the Stage holds (DS-66).
    pub streams: Vec<[u32; 3]>,
    /// Prims free in the Stage's own arena blocks.
    pub arena_free: u64,
    /// How many hidden workspaces' streams were released so far.
    pub released: u64,
    /// Each output's own history of workspaces, the latest last (DS-70).
    pub history: Vec<Vec<u8>>,
}

impl WorkspacesProbe {
    /// The prims workspace `ws`'s streams hold.
    pub fn stream_prims(&self, ws: u8) -> u32 {
        self.streams.get(ws as usize).map_or(0, |s| s.iter().sum())
    }
}

/// A workspace that shows in 3D (DS-63): its World and the 3D camera a view takes when it comes
/// to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpatialEntry {
    pub world: usize,
    pub camera: Camera,
}

/// Whether a 3D camera can be shown: finite, a field of view inside (0, π), a positive near plane.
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

/// The Stage's side of switching workspaces.
#[derive(Debug, Default)]
pub(crate) struct Switching {
    /// The canvas workspaces in the user's order (`Stage::set_workspace_order`).
    pub order: Vec<u8>,
    /// The workspace each output's canvas showed when Content was last told
    /// (`UiEvent::WorkspaceShown`).
    pub reported: Vec<Option<u8>>,
    /// The three-finger slide in progress, if any (one at a time).
    pub slide: Option<WsSlide>,
    /// Each output's strip view: made at its first slide, kept for the next ones, and listed among
    /// the output's views only while a slide shows it.
    pub strips: Vec<Option<u32>>,
    /// Per workspace: when the last view left it while it still held encoded streams; they go
    /// [`HIDDEN_RELEASE_NS`] later unless a view comes back first (DS-66).
    pub hidden: Vec<Option<Ns>>,
    /// How many hidden workspaces' streams were released so far.
    pub released: u64,
    /// Per output: the workspaces its canvas showed before the one it shows now, the latest last
    /// (`05m` §2: each output keeps its own history; DS-70), each once, at most [`HISTORY`].
    pub history: Vec<Vec<u8>>,
    /// The user's gesture settings (DS-121).
    pub gestures: GestureSettings,
}

impl Switching {
    /// Workspace `ws` has a view again: it keeps its streams.
    pub(crate) fn shown(&mut self, ws: u8) {
        if let Some(h) = self.hidden.get_mut(ws as usize) {
            *h = None;
        }
    }
}

/// A three-finger vertical swipe sliding an output's canvas to a neighbouring workspace
/// (`05u` #33, DS-55).
#[derive(Clone, Copy, Debug)]
pub(crate) struct WsSlide {
    pub output: usize,
    /// The canvas view that slides, its workspace and its camera when the slide began.
    pub view: u32,
    pub from: u8,
    pub base: FlatCamera,
    /// The workspace that comes in where the canvas uncovers the output, and its camera: the next
    /// one from above (fingers down, a positive offset), the previous one from below.
    pub to: Option<u8>,
    pub to_camera: FlatCamera,
    /// How far the canvas moved, device px, positive down.
    pub offset: f64,
    /// The fingers' speed along the slide, device px a second, positive down.
    pub speed: f64,
    /// After the fingers lift: the spring that carries the offset to its end, and whether that
    /// end shows the neighbour.
    pub release: Option<(Spring, bool)>,
}

/// Device point `pos` of an output in the world of a camera that fills rectangle `t` of it, at
/// `ppl` device px per logical px.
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

/// The rectangles of a slide `d` device px down (negative: up) on an output `full`, `1 ≤ |d| < h`:
/// the sliding canvas's part, the device point of the whole output whose world point it centres
/// on, the strip's part, and the device point of the neighbour's whole view the strip centres on.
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
    /// The canvas view of output `o`: its topmost view that is not a screen layer.
    pub fn canvas_view(&self, o: usize) -> Option<u32> {
        self.outputs
            .get(o)?
            .views
            .iter()
            .rev()
            .copied()
            .find(|&v| !self.shell.views[v as usize].is_overlay())
    }

    /// The workspace output `o`'s canvas shows.
    pub fn shown_workspace(&self, o: usize) -> Option<u8> {
        self.canvas_view(o)
            .map(|v| self.shell.views[v as usize].workspace)
    }

    /// The canvas workspaces in the user's order (the saved order, trashed ones left out): what
    /// `WORKSPACE_NEXT`, `WORKSPACE_PREVIOUS`, `SELECT_WORKSPACE + k` and the three-finger swipe
    /// move through. A workspace the Stage does not have, a screen layer's, or one listed twice is
    /// left out. Set again whenever the order changes.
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

    /// Output `o`'s own history of workspaces (`05m` §2, DS-70): the ones its canvas showed before
    /// the one it shows now, the latest last. For the Program to save with the output.
    pub fn workspace_history(&self, o: usize) -> Vec<u8> {
        self.shell
            .switching
            .history
            .get(o)
            .cloned()
            .unwrap_or_default()
    }

    /// Output `o`'s history as the Program saved it (the latest last): what `WORKSPACE_BACK`
    /// returns to. Workspaces the Stage does not have, screen workspaces, the one shown now and
    /// repeats are left out.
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

    /// Output `o`'s canvas went from `old` to `new`: `old` is the latest of its history.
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

    /// The camera a view takes when it comes to workspace `ws` (the saved one, `05m` §1); a canvas
    /// that shows `ws` now takes it at once. Zoom between 0.0001 and 3; the rotation stays.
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

    /// The camera of workspace `ws`: the one a canvas shows it with now, else the one it kept for
    /// its return (last seen with, or saved). For the Program to save.
    pub fn workspace_camera(&self, ws: u8) -> Option<([f64; 2], f64)> {
        let w = self.shell.workspaces.get(ws as usize)?;
        let cam = self
            .canvases_of(ws)
            .first()
            .map(|&v| self.shell.views[v as usize].camera)
            .or(w.camera)?;
        Some((cam.centre, cam.zoom))
    }

    /// Sets the working plane and the thickness of the workspace's selection volume.
    pub fn set_workspace_view3d(&mut self, ws: u8, settings: lince_scene::View3d) {
        if settings.working_plane.is_finite()
            && settings.selection_depth.is_finite()
            && settings.selection_depth > 0.0
            && let Some(workspace) = self.shell.workspaces.get_mut(ws as usize)
        {
            workspace.view3d = settings;
        }
    }

    /// Workspace `ws` shows in 3D over World `world` (from [`Stage::world_install`]), through
    /// `camera` when a view comes to it while no canvas shows it in 3D (its saved 3D camera,
    /// `05m` §1; DS-63); `None` shows it flat. A canvas that shows `ws` now goes into 3D (or takes
    /// the camera) or goes flat at once. The camera's aspect is each view's own. Ignored for a
    /// workspace the Stage does not have, a screen workspace, an unknown World or a camera that
    /// cannot be shown.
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

    /// The 3D camera of workspace `ws` (DS-63): the one a canvas shows it with in 3D now, else the
    /// one it kept for its return (last seen with, or saved); `None` while it shows flat. For the
    /// Program to save.
    pub fn workspace_spatial_camera(&self, ws: u8) -> Option<Camera> {
        let w = self.shell.workspaces.get(ws as usize)?;
        self.canvases_of(ws)
            .iter()
            .find_map(|&v| self.spatial_camera(v))
            .or(w.spatial.map(|e| e.camera))
    }

    /// Points canvas view `view` at workspace `ws` (`05m` §2; DS-54): the camera `ws` kept, a
    /// whole new frame, its screen layer, and Content hears the new demand and
    /// `UiEvent::WorkspaceShown`; what no view shows any more lets go of the focus, the selection,
    /// popups, grabs and the keys. A view in 3D leaves it first, its workspace keeping its World
    /// and 3D camera, and a spatial workspace is shown in 3D through the camera it kept (DS-63).
    /// A slide in progress ends first, sprung back at once. Refused (`false`) for a screen layer
    /// and a workspace the Stage does not have or that holds pinned elements. `true` when `view`
    /// shows `ws` now.
    pub fn set_view_workspace(&mut self, view: u32, ws: u8) -> bool {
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

    /// `StageCtl::Workspaces`.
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

    /// `camera` as view `view` shows it: the aspect of the view's rectangle.
    fn camera_for(&self, view: u32, camera: Camera) -> Camera {
        let t = self.shell.views[view as usize].target;
        Camera {
            aspect: t.width().max(1) as f32 / t.height().max(1) as f32,
            ..camera
        }
    }

    /// View `view` leaves 3D before it shows another workspace: the workspace it shows keeps its
    /// World and the 3D camera it was seen with, for its return; the view goes flat (its layer
    /// retired past its frames, the World kept).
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

    /// View `view` shows a spatial workspace: in 3D over its World, through the camera another
    /// canvas shows it with now, else the one it kept.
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

    /// The canvas views that show `ws` now (strips left out).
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

    /// The camera a view takes when it comes to `ws`: a canvas's that shows it now, else the one it
    /// kept, else the canvas origin at zoom 1.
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

    /// Whether some view shows the workspace of `row` (a preview of it does not count, DS-76).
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

    /// Moves view `view` to workspace `ws`'s viewers; its visible set is recomputed by the next
    /// frame (the rows it leaves go out of its demand there).
    pub(crate) fn point_view(&mut self, view: u32, ws: u8) {
        if self.shell.views[view as usize].workspace != ws {
            self.cancel_kanban_view(view);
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

    /// The switch itself: `view` shows `ws` through `camera`; in 3D when `ws` is spatial (DS-63).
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
        self.unshown_focus_and_selection();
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

    /// Keyboard focus on an element or window no view shows leaves it; so does the selection.
    pub(crate) fn unshown_focus_and_selection(&mut self) {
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
        if keep.len() != self.seat.selection.rows().len() && self.set_selected(&keep) {
            self.selection_changed();
        }
    }

    /// Tells Content which workspace each output's canvas shows, when that changed: at start and
    /// after every switch, newest only.
    pub(crate) fn report_shown(&mut self) {
        for o in 0..self.outputs.len() {
            let Some(ws) = self.shown_workspace(o) else {
                continue;
            };
            let reported = &mut self.shell.switching.reported;
            if reported.len() <= o {
                reported.resize(o + 1, None);
            }
            if reported[o] != Some(ws) {
                reported[o] = Some(ws);
                self.send_ui(UiEvent::WorkspaceShown {
                    output: o as u8,
                    workspace: ws,
                });
            }
        }
    }

    /// The workspace `step` places after `ws` in the user's order (before it when negative), if
    /// there is one: no wrapping (`05d` §10: "changes workspace by one").
    pub(crate) fn neighbour(&self, ws: u8, step: i32) -> Option<u8> {
        let order = &self.shell.switching.order;
        let k = order.iter().position(|&w| w == ws)? as i64 + i64::from(step);
        usize::try_from(k).ok().and_then(|k| order.get(k).copied())
    }

    /// The workspace commands (DS-54) on the canvas of the output with the pointer: the next or
    /// previous workspace of the user's order, or the one at a position. Returns whether `cmd` is
    /// one of them (a target past the ends shows nothing new).
    pub(crate) fn workspace_command(&mut self, cmd: u32) -> bool {
        let at = cmd.wrapping_sub(command::SELECT_WORKSPACE);
        if !matches!(
            cmd,
            command::WORKSPACE_NEXT | command::WORKSPACE_PREVIOUS | command::WORKSPACE_BACK
        ) && at >= 256
        {
            return false;
        }
        let Some(view) = self.canvas_view(self.seat.output) else {
            return true;
        };
        let ws = self.shell.views[view as usize].workspace;
        let target = match cmd {
            command::WORKSPACE_NEXT => self.neighbour(ws, 1),
            command::WORKSPACE_PREVIOUS => self.neighbour(ws, -1),
            command::WORKSPACE_BACK => {
                let o = self.seat.output;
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

    /// Whether `view` is a strip view (shows a slide's neighbour).
    pub(crate) fn is_strip(&self, view: u32) -> bool {
        self.shell.switching.strips.contains(&Some(view))
    }

    /// Output `o`'s strip view, if it was ever made.
    fn strip_of(&self, o: usize) -> Option<u32> {
        self.shell.switching.strips.get(o).copied().flatten()
    }

    /// Three fingers moved `travel` logical px down (negative: up) since the swipe began, now at
    /// `speed` logical px a second, over canvas view `view`: the canvas follows them, and the
    /// neighbouring workspace comes in where it uncovers the output. A slide starts only on a
    /// canvas view (flat or in 3D, DS-63), with nothing taking the keys (a modal, a capture, a
    /// file picker), and moves only towards a workspace the order has on that side.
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

    /// The user's gesture settings (the Program's, from the interface settings; DS-121): whether
    /// the Stage keeps three- and four-finger swipes at all, the sensitivity (10 % to 800 %) and
    /// the commit travel (16 to 400 logical px; none: a quarter of the output). They hold from
    /// the next swipe event on; turned off during a swipe, the swipe ends there — a workspace
    /// slide springs back.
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

    /// The gesture settings now.
    pub fn gesture_settings(&self) -> GestureSettings {
        self.shell.switching.gestures
    }

    /// The fingers lifted (or the swipe was cancelled): the slide springs to its end — the whole
    /// output, past the commit travel (a quarter of it, or the user's threshold) or on a fast
    /// release towards a neighbour, else back.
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

    /// Compose's step 3 for a view the slide moves (the canvas or its strip): once the fingers
    /// lifted, the offset at `t` applied to both; the view's centre, which the slide owns
    /// meanwhile (no focus slide moves it).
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

    /// Whether a released slide still moves `view` (its output needs frames until it is done).
    pub(crate) fn workspace_sliding(&self, view: u32) -> bool {
        self.shell.switching.slide.is_some_and(|s| {
            s.release.is_some() && (view == s.view || Some(view) == self.strip_of(s.output))
        })
    }

    /// Once per turn: a released slide that reached its end is done — the canvas shows the
    /// neighbour (a switch) or its own workspace again.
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

    /// Ends the slide: the canvas back on its whole output with its own camera, the strip taken
    /// off; with `commit`, the canvas then shows the neighbour through the camera the strip
    /// showed it with.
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

    /// Lists output `o`'s strip view, showing workspace `ws`, just below canvas view `view`: made
    /// at the first slide, reused after.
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

    /// Takes output `o`'s strip view off the output and forgets what it saw; with `withdraw`, the
    /// rows it asked Content for are asked for no more than the views still showing them ask.
    fn retire_strip(&mut self, o: usize, withdraw: bool) {
        let Some(strip) = self.strip_of(o) else {
            return;
        };
        if !self.outputs[o].views.contains(&strip) {
            return;
        }
        self.outputs[o].views.retain(|&v| v != strip);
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

    /// A view stopped asking for `rows`: each one's coalesced demand (the most any view still
    /// showing its workspace asks) is told to Content where it changed.
    pub(crate) fn withdraw_demand(&mut self, rows: &[Row]) {
        for &row in rows {
            let Some(&ContentRef::Native(item)) = self.shell.placements.content.get(row as usize)
            else {
                continue;
            };
            let ws = self.shell.placements.workspace[row as usize] as usize;
            let (mut level, mut scale) = (Lod::Hidden, 0.0f32);
            for &v in &self.shell.workspaces[ws].shown_by {
                let view = &self.shell.views[v as usize];
                if view.demand_of(row) > level {
                    level = view.demand_of(row);
                    scale = view.demand_scale_of(row);
                }
            }
            let slot = row as usize;
            if self.row_demand.len() <= slot {
                self.row_demand.resize(slot + 1, 0);
            }
            if self.row_demand[slot] == level as u8 {
                continue;
            }
            let (was, now) = (
                self.row_demand[slot] >= Lod::Summary as u8,
                level >= Lod::Summary,
            );
            if was && !now {
                self.status.demanded.fetch_sub(1, Ordering::Relaxed);
            } else if now && !was {
                self.status.demanded.fetch_add(1, Ordering::Relaxed);
            }
            self.row_demand[slot] = level as u8;
            self.send_ui(UiEvent::Demand {
                item,
                level,
                scale,
                moving: false,
            });
            self.counters.demand_events += 1;
        }
    }

    /// Workspace `ws` may have lost its last view: if it did while holding encoded streams, they
    /// are released [`HIDDEN_RELEASE_NS`] from now unless a view comes back first.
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

    /// When the next hidden workspace's streams are due to go, if any (the loop wakes then).
    pub(crate) fn release_deadline(&self) -> Option<Ns> {
        self.shell
            .switching
            .hidden
            .iter()
            .flatten()
            .min()
            .map(|&t| t.saturating_add(HIDDEN_RELEASE_NS))
    }

    /// Once per turn: the streams of each workspace no view has shown for
    /// [`HIDDEN_RELEASE_NS`] go back to the arena, retired past the frames that may still draw
    /// them; they are encoded again, dirty, by the first frame that shows the workspace. Nothing
    /// runs while none is due.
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

    /// Puts the slide's offset on screen: the canvas in its part of the output with its content
    /// moved by the offset, the strip in the rest showing the neighbour as if attached to it. A
    /// canvas in 3D keeps its size and its camera: its whole rectangle moves by the offset, the
    /// part past the output's edge cut off, so its world layer is shown again where it moves and
    /// never drawn again for it (DS-63).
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
