//! The saved workspaces on the Stage (P-44; `05m` §1–§2, stage DS-54).
//!
//! Every workspace of the saved scene not in the trash is a workspace of the Stage from the start:
//! its default elements, what was added to it at runtime (P-36), its groups (P-40) and its saved
//! camera are placed before the first frame, so a switch — the Program's, a bound command, the
//! touchpad's swipe — shows it at once. Placing costs the Stage a few µs an item and nothing per
//! frame while no view shows it. Content declares a workspace's items the first time it is shown
//! ([`Pending`]), so a workspace never shown costs Content nothing: no builder runs and no Protein
//! Area subscribes. A workspace trashed before this run is held as the saved scene had it and
//! placed when it is restored (its contents cannot change while it is in the trash).
//!
//! On the Stage thread [`Spaces`] maps saved workspaces to the Stage's and back, gives the Stage
//! the user's order, shows one, and saves the camera of a workspace the canvas left. A spatial
//! workspace (its 3D camera in use) has its World installed from its saved records when it is
//! placed, and shows in 3D (P-47).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use lince_content::world::World;
use lince_scene::{
    Cameras, Dim, FlatCamera, Pid, Scene, SceneOp, SpatialCamera, WorkspaceValue, WorldPos,
};
use lince_stage::host::Host;
use lince_stage::stage::Stage;
use lince_wire::ItemId;

use crate::adding::NewItem;

/// The most saved workspaces the Stage holds: each takes a Stage workspace and one more for the
/// elements pinned to its screen, and the Stage's workspace ids are bytes.
pub const MAX_PLACED: usize = 100;

/// What the Stage needs to place a saved workspace.
#[derive(Clone, Debug)]
pub struct Load {
    pub view3d: lince_scene::View3d,
    pub pid: Pid,
    pub cameras: Cameras,
    pub elements: Vec<crate::elements::Saved>,
    pub restored: Vec<NewItem>,
    pub groups: Vec<(Pid, Vec<Pid>)>,
    /// Its saved Program placements: where its programs' windows go (P-45).
    pub programs: Vec<crate::programs::SavedPlace>,
    /// Its World's records and the placements that carry them, when it is spatial (P-47).
    pub spatial: Option<crate::world3d::SpatialLoad>,
    /// Free or tiled, as last saved (stage DS-85).
    pub arrangement: lince_scene::Arrangement,
}

impl Load {
    /// Workspace `ws` as `scene` holds it; `skip` is a placement placed its own way (the relation
    /// Area).
    pub fn of(scene: &Scene, ws: Pid, skip: Pid) -> Load {
        Load {
            view3d: scene
                .workspaces
                .get(&ws)
                .map(|w| w.view3d)
                .unwrap_or_default(),
            pid: ws,
            cameras: scene
                .workspaces
                .get(&ws)
                .map(|w| w.cameras)
                .unwrap_or_default(),
            elements: crate::elements::saved(scene, ws),
            restored: crate::store::restorable(scene, ws, skip),
            groups: crate::adding::saved_groups(scene, ws),
            programs: crate::programs::saved_places(scene, ws),
            spatial: None,
            arrangement: scene
                .workspaces
                .get(&ws)
                .map(|w| w.arrangement.clone())
                .unwrap_or_default(),
        }
    }

    /// With its World's records when it is spatial, its models read from `assets` (P-47).
    pub fn with_world(mut self, scene: &Scene, assets: &std::path::Path) -> Load {
        self.spatial = crate::world3d::load(scene, self.pid, assets);
        self
    }
}

/// The saved workspaces other than `shown` as the Stage places them at start (P-44): those not in
/// the trash, those in it (held until restored), and the user's order of all those not in it; a
/// spatial one with its World's records, its models read from `assets` (P-47).
pub fn loads(
    scene: &Scene,
    shown: Pid,
    assets: &std::path::Path,
) -> (Vec<Load>, Vec<Load>, Vec<Pid>) {
    let trashed = |pid: Pid| crate::trash::trashed_at(scene, pid).is_some();
    let (held, others): (Vec<Load>, Vec<Load>) = scene
        .workspaces_in_order()
        .into_iter()
        .filter(|w| w.pid != shown)
        .map(|w| Load::of(scene, w.pid, Pid::NIL).with_world(scene, assets))
        .partition(|l| trashed(l.pid));
    let order = scene
        .workspaces_in_order()
        .into_iter()
        .map(|w| w.pid)
        .filter(|&p| !trashed(p))
        .collect();
    (others, held, order)
}

/// A saved workspace as the Stage placed it, for Content's declarations.
#[derive(Debug)]
pub struct Placed {
    pub pid: Pid,
    pub stage: u8,
    pub elements: Vec<crate::elements::Placed>,
    /// What was added at runtime, with its item (`None`: the Stage could not place it).
    pub restored: Vec<(NewItem, Option<ItemId>)>,
    /// Its World's index, when it is spatial (P-47).
    pub world: Option<usize>,
}

impl Placed {
    /// The items of its corner mark and toolbar.
    pub fn items(&self) -> crate::workspace::Items {
        crate::workspace::Items::of(&self.elements)
    }
}

/// The flat camera's centre and zoom of saved cameras.
fn flat(c: &Cameras) -> ([f64; 2], f64) {
    let u = c.flat.centre.to_units();
    ([u[0], u[1]], c.flat.zoom)
}

/// Places saved workspace `load` as a new Stage workspace with its persistent id: its saved camera,
/// its elements (pinned, filling, layered, shown by their rule), what was added to it, its groups;
/// a spatial one's items at their 3D poses with their slabs' depth, the placements that carry its
/// records, then its World installed from them (P-47). Nothing is saved.
pub fn place<H: Host>(stage: &mut Stage<H>, load: &Load) -> Placed {
    let ws = stage.add_workspace();
    stage.set_workspace_pid(ws, load.pid);
    stage.set_workspace_view3d(ws, load.view3d);
    let (centre, zoom) = flat(&load.cameras);
    stage.set_workspace_camera(ws, centre, zoom);
    let elements = crate::elements::place(stage, ws, &load.elements);
    let mut placed: HashMap<Pid, ItemId> = elements.iter().map(|e| (e.pid, e.item)).collect();
    let ids = crate::adding::place_with(
        stage,
        ws,
        [0.0, 0.0],
        &load.restored,
        load.spatial.is_some(),
        &placed,
    );
    placed.extend(
        load.restored
            .iter()
            .zip(&ids)
            .filter_map(|(n, i)| i.map(|i| (n.placement.pid, i))),
    );
    crate::adding::regroup(stage, &load.groups, &placed);
    let world = load.spatial.as_ref().map(|s| {
        crate::world3d::place_carriers(stage, ws, &s.carriers);
        let world = stage.world_install(ws, s.records.clone());
        for change in s.index.drive_changes() {
            stage.world_change(ws, change);
        }
        let a = aspect(stage);
        stage.set_workspace_spatial(
            ws,
            Some((
                world,
                lince_world::records::camera(&load.cameras.spatial, a),
            )),
        );
        world
    });
    stage.set_arrangement(ws, &load.arrangement);
    Placed {
        pid: load.pid,
        stage: ws,
        elements,
        restored: load.restored.iter().cloned().zip(ids).collect(),
        world,
    }
}

/// Whether two 3D cameras are one within the rounding of a round trip through the World's camera.
fn same_3d(a: &SpatialCamera, b: &SpatialCamera) -> bool {
    let (pa, pb) = (a.pos.to_units(), b.pos.to_units());
    pa.iter()
        .zip(pb)
        .all(|(x, y)| (x - y).abs() <= 1e-6 * x.abs().max(1.0))
        && a.orient
            .iter()
            .zip(b.orient)
            .all(|(x, y)| (x - y).abs() <= 1e-6)
        && (a.fov_y - b.fov_y).abs() <= 1e-6
        && (a.near - b.near).abs() <= 1e-6
}

/// The aspect of output 0's canvas, for a 3D camera.
fn aspect<H: Host>(stage: &Stage<H>) -> f32 {
    stage.output_descs().first().map_or(16.0 / 9.0, |o| {
        o.width.max(1) as f32 / o.height.max(1) as f32
    })
}

/// One saved workspace on the Stage thread.
#[derive(Debug)]
struct Space {
    pid: Pid,
    /// Its Stage workspace, once placed.
    stage: Option<u8>,
    /// Its cameras as last saved: the flat one is saved again when the canvas leaves it.
    cameras: Cameras,
    /// What to place when it comes back from the trash (trashed before this run).
    held: Option<Load>,
    /// Its World and what turns a saved 3D operation into the World's change, when it is spatial
    /// (P-47).
    world: Option<(usize, crate::world3d::Index)>,
}

/// The saved workspaces on the Stage thread (the Program's extension keeps it).
#[derive(Debug, Default)]
pub struct Spaces {
    spaces: Vec<Space>,
    /// Moves whenever a World's records, a workspace's World or its mode (3D or flat) changed:
    /// what is matched to the Worlds is matched again (F5's mesh effects, P-85).
    world_rev: u64,
    /// Each placement's task reading, as its Record's shader effect maps it (the old light
    /// drivers'): given to the lights attached to it.
    readings: HashMap<Pid, lince_scene::spatial::TaskReading>,
}

impl Spaces {
    /// One placed workspace: the canvas the Program starts with.
    pub fn one(pid: Pid, stage: u8) -> Spaces {
        Spaces {
            spaces: vec![Space {
                pid,
                stage: Some(stage),
                cameras: Cameras::default(),
                held: None,
                world: None,
            }],
            world_rev: 0,
            readings: HashMap::new(),
        }
    }

    /// Saved workspace `pid` is Stage workspace `stage`, seen with `cameras` when saved.
    pub fn placed(&mut self, pid: Pid, stage: u8, cameras: Cameras) {
        match self.spaces.iter_mut().find(|s| s.pid == pid) {
            Some(s) => {
                s.stage = Some(stage);
                s.cameras = cameras;
                s.held = None;
            }
            None => self.spaces.push(Space {
                pid,
                stage: Some(stage),
                cameras,
                held: None,
                world: None,
            }),
        }
    }

    /// Saved workspace `pid`'s World, installed from `load`'s records (P-47).
    pub fn set_world(&mut self, pid: Pid, world: Option<usize>, load: &Load) {
        if let (Some(s), Some(world), Some(sp)) = (
            self.spaces.iter_mut().find(|s| s.pid == pid),
            world,
            load.spatial.as_ref(),
        ) {
            s.world = Some((world, sp.index.clone()));
            self.world_rev += 1;
        }
    }

    /// Saved workspace `load` is in the trash: placed if it is restored.
    pub fn hold(&mut self, load: Load) {
        if !self.spaces.iter().any(|s| s.pid == load.pid) {
            self.spaces.push(Space {
                pid: load.pid,
                stage: None,
                cameras: load.cameras,
                held: Some(load),
                world: None,
            });
        }
    }

    pub fn stage_of(&self, pid: Pid) -> Option<u8> {
        self.spaces
            .iter()
            .find(|s| s.pid == pid)
            .and_then(|s| s.stage)
    }

    /// Whether Stage workspace `stage` has a World (it is, or was in this run, spatial).
    pub fn has_world(&self, stage: u8) -> bool {
        self.spaces
            .iter()
            .any(|s| s.stage == Some(stage) && s.world.is_some())
    }

    /// Moves whenever a World's records, a workspace's World or its mode changed.
    pub fn world_rev(&self) -> u64 {
        self.world_rev
    }

    /// Where the mesh effect of placement `placement` goes (F5's albedo rule, P-85): the World
    /// and slot of the material its slab shows (`3d.material`), with the material's id, while its
    /// workspace shows in 3D and its World has that material.
    pub fn material_of<H: Host>(
        &self,
        stage: &Stage<H>,
        placement: Pid,
    ) -> Option<(usize, u16, Pid)> {
        self.spaces.iter().find_map(|s| {
            let (ws, (_, index)) = (s.stage?, s.world.as_ref()?);
            let material = index.slab_material(placement)?;
            let (world, slot) = stage.world_material(ws, material)?;
            Some((world, slot, material))
        })
    }

    pub fn pid_of(&self, stage: u8) -> Option<Pid> {
        self.spaces
            .iter()
            .find(|s| s.stage == Some(stage))
            .map(|s| s.pid)
            .filter(|p| !p.is_nil())
    }

    /// The Stage workspace of the first saved workspace placed (the canvas the Program started
    /// with).
    pub fn first(&self) -> Option<u8> {
        self.spaces.iter().find_map(|s| s.stage)
    }

    /// How many saved workspaces the Stage holds.
    pub fn count(&self) -> usize {
        self.spaces.iter().filter(|s| s.stage.is_some()).count()
    }

    /// The Stage workspaces of the saved workspaces it holds, in the order they were placed.
    pub fn stages(&self) -> Vec<u8> {
        self.spaces.iter().filter_map(|s| s.stage).collect()
    }

    /// The user's order of the workspaces not in the trash, as the Stage's (those it holds).
    pub fn set_order<H: Host>(&self, stage: &mut Stage<H>, order: &[Pid]) {
        let ws: Vec<u8> = order.iter().filter_map(|&p| self.stage_of(p)).collect();
        stage.set_workspace_order(&ws);
    }

    /// Shows saved workspace `pid` on the first output's canvas, then focuses `item` there, the
    /// camera following it (Overview's open). The Stage leaves 3D and enters it itself (DS-63): a
    /// spatial canvas keeps its World and the 3D camera it was seen with, and a spatial workspace
    /// shows in 3D through the camera it kept. False when the Stage does not hold it or refuses (a
    /// screen workspace).
    pub fn show<H: Host>(&mut self, stage: &mut Stage<H>, pid: Pid, item: Option<ItemId>) -> bool {
        let (Some(ws), Some(view)) = (self.stage_of(pid), stage.canvas_view(0)) else {
            return false;
        };
        if !stage.set_view_workspace(view, ws) {
            return false;
        }
        if let Some(item) = item.filter(|&i| stage.item_row(i).is_some()) {
            stage.set_focus(lince_stage::input::route::Target::Native(item), true);
        }
        true
    }

    /// Hands the World of each spatial workspace the change a saved operation makes to it (P-47).
    pub fn world_changes<H: Host>(&mut self, stage: &mut Stage<H>, ops: &[SceneOp]) {
        for op in ops {
            if let SceneOp::SetWorkspace {
                pid,
                value: WorkspaceValue::View3d(settings),
            } = op
                && let Some(ws) = self.stage_of(*pid)
            {
                stage.set_workspace_view3d(ws, *settings);
            }
        }
        for s in self.spaces.iter_mut() {
            let (Some(ws), Some((_, index))) = (s.stage, s.world.as_mut()) else {
                continue;
            };
            for op in ops {
                if let Some(change) = index.change(s.pid, op) {
                    stage.world_change(ws, change);
                    self.world_rev += 1;
                }
            }
        }
        self.give_readings(stage);
    }

    /// The task readings of placements (`None`: it has none any more), from the shader effects of
    /// the Records their items show: each given to the lights attached to it (the old light
    /// drivers, `3d.light-drive`).
    pub fn light_readings<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        readings: &[(Pid, Option<lince_scene::spatial::TaskReading>)],
    ) {
        for &(placement, reading) in readings {
            match reading {
                Some(r) => self.readings.insert(placement, r),
                None => self.readings.remove(&placement),
            };
            for s in &self.spaces {
                let (Some(ws), Some((_, index))) = (s.stage, s.world.as_ref()) else {
                    continue;
                };
                if index.holds(placement) {
                    for light in index.attached_lights(placement) {
                        stage.world_light_reading(ws, light, reading);
                    }
                }
            }
        }
    }

    /// Every known reading given to the lights attached to its placement (the World keeps only
    /// what changed).
    fn give_readings<H: Host>(&self, stage: &mut Stage<H>) {
        for s in &self.spaces {
            let (Some(ws), Some((_, index))) = (s.stage, s.world.as_ref()) else {
                continue;
            };
            for (placement, reading) in &self.readings {
                for light in index.attached_lights(*placement) {
                    stage.world_light_reading(ws, light, Some(*reading));
                }
            }
        }
    }

    /// Places a held workspace (restored from the trash), with its saved Program placements;
    /// `None` when it is placed already, unknown, or the Stage holds as many as it can.
    pub fn restore<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        pid: Pid,
    ) -> Option<(Placed, Vec<crate::programs::SavedPlace>)> {
        if self.count() >= MAX_PLACED {
            return None;
        }
        let s = self
            .spaces
            .iter_mut()
            .find(|s| s.pid == pid && s.stage.is_none())?;
        let load = s.held.take()?;
        let placed = place(stage, &load);
        s.stage = Some(placed.stage);
        if let (Some(world), Some(sp)) = (placed.world, load.spatial.as_ref()) {
            s.world = Some((world, sp.index.clone()));
            self.world_rev += 1;
        }
        Some((placed, load.programs))
    }

    /// Turns saved workspace `pid` to 3D or flat (the user's View control, P-55). Spatial: it shows
    /// in 3D over its World through the 3D camera it kept, the World installed now, with no records
    /// yet, when it never was spatial in this run (`assets`: where its models would come from).
    /// Flat: it keeps the 3D camera it was seen with for the way back, and its World stays. The
    /// scene operation that saves its cameras with the new mode (`Cameras::dim`, the flat camera as
    /// the Stage holds it); `None` when it is in that mode already or unknown.
    pub fn set_spatial<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        pid: Pid,
        spatial: bool,
        assets: &std::path::Path,
    ) -> Option<SceneOp> {
        let a = aspect(stage);
        let s = self
            .spaces
            .iter_mut()
            .find(|s| s.pid == pid && !s.pid.is_nil())?;
        let ws = s.stage?;
        let dim = if spatial { Dim::Spatial } else { Dim::Flat };
        if s.cameras.dim == dim {
            return None;
        }
        if let Some((centre, zoom)) = stage
            .workspace_camera(ws)
            .filter(|(c, z)| c[0].is_finite() && c[1].is_finite() && z.is_finite())
        {
            s.cameras.flat = FlatCamera {
                centre: WorldPos::from_units([centre[0], centre[1], 0.0]),
                zoom,
                rot: s.cameras.flat.rot,
            };
        }
        if spatial {
            let world = match &s.world {
                Some((w, _)) => *w,
                None => {
                    let records = lince_world::records::WorkspaceRecords {
                        assets: assets.to_path_buf(),
                        ..Default::default()
                    };
                    let w = stage.world_install(ws, records);
                    s.world = Some((w, crate::world3d::Index::default()));
                    w
                }
            };
            stage.set_workspace_spatial(
                ws,
                Some((world, lince_world::records::camera(&s.cameras.spatial, a))),
            );
        } else {
            if let Some(cam) = stage.workspace_spatial_camera(ws) {
                s.cameras.spatial = lince_world::records::camera_record(&cam);
            }
            stage.set_workspace_spatial(ws, None);
        }
        s.cameras.dim = dim;
        self.world_rev += 1;
        Some(SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::Cameras(s.cameras),
        })
    }

    /// The scene operation that saves the cameras of saved workspace `pid` as the Stage holds them,
    /// when one moved since it was saved: the flat one, and the 3D one (P-47): a canvas showing it
    /// in 3D now gives its camera, else the one it kept for its return (DS-63).
    pub fn camera_op<H: Host>(&mut self, stage: &Stage<H>, pid: Pid) -> Option<SceneOp> {
        let s = self
            .spaces
            .iter_mut()
            .find(|s| s.pid == pid && !s.pid.is_nil())?;
        let ws = s.stage?;
        let mut cameras = s.cameras;
        if let Some((centre, zoom)) = stage.workspace_camera(ws) {
            let (was, was_zoom) = flat(&s.cameras);
            let moved = (centre[0] - was[0]).abs() > 1e-6
                || (centre[1] - was[1]).abs() > 1e-6
                || (zoom - was_zoom).abs() > 1e-9 * was_zoom.abs().max(1.0);
            if moved && centre[0].is_finite() && centre[1].is_finite() && zoom.is_finite() {
                cameras.flat = FlatCamera {
                    centre: WorldPos::from_units([centre[0], centre[1], 0.0]),
                    zoom,
                    rot: s.cameras.flat.rot,
                };
            }
        }
        let now_3d = stage
            .workspace_spatial_camera(ws)
            .map(|c| lince_world::records::camera_record(&c));
        if let Some(cam) = now_3d.filter(|c| {
            c.pos.is_finite()
                && c.orient.iter().all(|v| v.is_finite())
                && !same_3d(c, &s.cameras.spatial)
        }) {
            cameras.spatial = cam;
        }
        if cameras == s.cameras {
            return None;
        }
        s.cameras = cameras;
        Some(SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::Cameras(cameras),
        })
    }

    /// [`Spaces::camera_op`] of every placed workspace.
    pub fn camera_ops<H: Host>(&mut self, stage: &Stage<H>) -> Vec<SceneOp> {
        let pids: Vec<Pid> = self
            .spaces
            .iter()
            .filter(|s| s.stage.is_some())
            .map(|s| s.pid)
            .collect();
        pids.into_iter()
            .filter_map(|p| self.camera_op(stage, p))
            .collect()
    }
}

/// A declaration made another way, run when its workspace is first shown (the relation Area of a
/// workspace not shown at start, P-45).
pub type Later = Box<dyn FnOnce(&mut World)>;

/// Workspaces the Stage holds whose items Content has not declared yet (never shown), by Stage
/// workspace: a World extension.
#[derive(Default)]
pub struct Pending {
    placed: RefCell<HashMap<u8, Placed>>,
    later: RefCell<HashMap<u8, Vec<Later>>>,
}

/// The World's [`Pending`], made at its first use.
fn pending(w: &mut World) -> Rc<Pending> {
    match w.ext::<Pending>() {
        Some(p) => p,
        None => {
            let p = Rc::new(Pending::default());
            w.set_ext(p.clone());
            p
        }
    }
}

/// Keeps `placed`'s items for Content to declare when the workspace is first shown.
pub fn hold(w: &mut World, placed: Placed) {
    pending(w).placed.borrow_mut().insert(placed.stage, placed);
}

/// Runs `declare` when Stage workspace `ws` is first shown.
pub fn later(w: &mut World, ws: u8, declare: Later) {
    pending(w)
        .later
        .borrow_mut()
        .entry(ws)
        .or_default()
        .push(declare);
}

/// Declares the items of Stage workspace `ws` if they wait for its first showing: its elements
/// with the workspace components, what was added to it with the store's declarations, then what waits
/// declared another way.
pub fn declare_pending(w: &mut World, ws: u8) {
    let Some(pending) = w.ext::<Pending>() else {
        return;
    };
    let placed = pending.placed.borrow_mut().remove(&ws);
    let later = pending.later.borrow_mut().remove(&ws).unwrap_or_default();
    if let Some(placed) = placed
        && let Some(components) = w
            .ext::<crate::store::Placing>()
            .map(|p| p.workspace.clone())
    {
        for e in &placed.elements {
            components.declare(w, e.item, e.kind, &e.title, placed.stage);
        }
        for (n, id) in &placed.restored {
            if let Some(item) = *id {
                crate::store::declare_in(w, item, n, Some(placed.stage));
            }
        }
    }
    for declare in later {
        declare(w);
    }
}

pub mod components;
