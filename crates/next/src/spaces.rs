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
//! the user's order, shows one, and saves the camera of a workspace the canvas left.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use lince_content::world::World;
use lince_scene::{Cameras, FlatCamera, Pid, Scene, SceneOp, WorkspaceValue, WorldPos};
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
    pub pid: Pid,
    pub cameras: Cameras,
    pub elements: Vec<crate::elements::Saved>,
    pub restored: Vec<NewItem>,
    pub groups: Vec<(Pid, Vec<Pid>)>,
}

impl Load {
    /// Workspace `ws` as `scene` holds it; `skip` is a placement placed its own way (the relation
    /// Area).
    pub fn of(scene: &Scene, ws: Pid, skip: Pid) -> Load {
        Load {
            pid: ws,
            cameras: scene.workspaces.get(&ws).map(|w| w.cameras).unwrap_or_default(),
            elements: crate::elements::saved(scene, ws),
            restored: crate::store::restorable(scene, ws, skip),
            groups: crate::adding::saved_groups(scene, ws),
        }
    }
}

/// A saved workspace as the Stage placed it, for Content's declarations.
#[derive(Debug)]
pub struct Placed {
    pub pid: Pid,
    pub stage: u8,
    pub elements: Vec<crate::elements::Placed>,
    /// What was added at runtime, with its item (`None`: the Stage could not place it).
    pub restored: Vec<(NewItem, Option<ItemId>)>,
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
/// its elements (pinned, filling, layered, shown by their rule), what was added to it, its groups.
/// Nothing is saved.
pub fn place<H: Host>(stage: &mut Stage<H>, load: &Load) -> Placed {
    let ws = stage.add_workspace();
    stage.set_workspace_pid(ws, load.pid);
    let (centre, zoom) = flat(&load.cameras);
    stage.set_workspace_camera(ws, centre, zoom);
    let elements = crate::elements::place(stage, ws, &load.elements);
    let ids = crate::adding::place(stage, ws, [0.0, 0.0], &load.restored);
    let mut placed: HashMap<Pid, ItemId> = elements.iter().map(|e| (e.pid, e.item)).collect();
    placed.extend(load.restored.iter().zip(&ids).filter_map(|(n, i)| i.map(|i| (n.placement.pid, i))));
    crate::adding::regroup(stage, &load.groups, &placed);
    Placed { pid: load.pid, stage: ws, elements, restored: load.restored.iter().cloned().zip(ids).collect() }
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
}

/// The saved workspaces on the Stage thread (the Program's extension keeps it).
#[derive(Debug, Default)]
pub struct Spaces {
    spaces: Vec<Space>,
}

impl Spaces {
    /// One placed workspace: the canvas the Program starts with.
    pub fn one(pid: Pid, stage: u8) -> Spaces {
        Spaces { spaces: vec![Space { pid, stage: Some(stage), cameras: Cameras::default(), held: None }] }
    }

    /// Saved workspace `pid` is Stage workspace `stage`, seen with `cameras` when saved.
    pub fn placed(&mut self, pid: Pid, stage: u8, cameras: Cameras) {
        match self.spaces.iter_mut().find(|s| s.pid == pid) {
            Some(s) => {
                s.stage = Some(stage);
                s.cameras = cameras;
                s.held = None;
            }
            None => self.spaces.push(Space { pid, stage: Some(stage), cameras, held: None }),
        }
    }

    /// Saved workspace `load` is in the trash: placed if it is restored.
    pub fn hold(&mut self, load: Load) {
        if !self.spaces.iter().any(|s| s.pid == load.pid) {
            self.spaces.push(Space { pid: load.pid, stage: None, cameras: load.cameras, held: Some(load) });
        }
    }

    pub fn stage_of(&self, pid: Pid) -> Option<u8> {
        self.spaces.iter().find(|s| s.pid == pid).and_then(|s| s.stage)
    }

    pub fn pid_of(&self, stage: u8) -> Option<Pid> {
        self.spaces.iter().find(|s| s.stage == Some(stage)).map(|s| s.pid).filter(|p| !p.is_nil())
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

    /// The user's order of the workspaces not in the trash, as the Stage's (those it holds).
    pub fn set_order<H: Host>(&self, stage: &mut Stage<H>, order: &[Pid]) {
        let ws: Vec<u8> = order.iter().filter_map(|&p| self.stage_of(p)).collect();
        stage.set_workspace_order(&ws);
    }

    /// Shows saved workspace `pid` on the first output's canvas, then focuses `item` there, the
    /// camera following it (Overview's open). False when the Stage does not hold it or refuses
    /// (a spatial or screen workspace).
    pub fn show<H: Host>(&self, stage: &mut Stage<H>, pid: Pid, item: Option<ItemId>) -> bool {
        let (Some(ws), Some(view)) = (self.stage_of(pid), stage.canvas_view(0)) else { return false };
        if !stage.set_view_workspace(view, ws) {
            return false;
        }
        if let Some(item) = item.filter(|&i| stage.item_row(i).is_some()) {
            stage.set_focus(lince_stage::input::route::Target::Native(item), true);
        }
        true
    }

    /// Places a held workspace (restored from the trash); `None` when it is placed already, unknown,
    /// or the Stage holds as many as it can.
    pub fn restore<H: Host>(&mut self, stage: &mut Stage<H>, pid: Pid) -> Option<Placed> {
        if self.count() >= MAX_PLACED {
            return None;
        }
        let s = self.spaces.iter_mut().find(|s| s.pid == pid && s.stage.is_none())?;
        let load = s.held.take()?;
        let placed = place(stage, &load);
        s.stage = Some(placed.stage);
        Some(placed)
    }

    /// The scene operation that saves the camera of saved workspace `pid` as the Stage holds it,
    /// when it moved since it was saved.
    pub fn camera_op<H: Host>(&mut self, stage: &Stage<H>, pid: Pid) -> Option<SceneOp> {
        let s = self.spaces.iter_mut().find(|s| s.pid == pid && !s.pid.is_nil())?;
        let (centre, zoom) = stage.workspace_camera(s.stage?)?;
        let (was, was_zoom) = flat(&s.cameras);
        // A camera that did not move reads back within rounding of its saved cell and offset.
        let moved = (centre[0] - was[0]).abs() > 1e-6 || (centre[1] - was[1]).abs() > 1e-6 || (zoom - was_zoom).abs() > 1e-9 * was_zoom.abs().max(1.0);
        if !moved || !(centre[0].is_finite() && centre[1].is_finite() && zoom.is_finite()) {
            return None;
        }
        s.cameras.flat = FlatCamera { centre: WorldPos::from_units([centre[0], centre[1], 0.0]), zoom, rot: s.cameras.flat.rot };
        Some(SceneOp::SetWorkspace { pid, value: WorkspaceValue::Cameras(s.cameras) })
    }

    /// [`Spaces::camera_op`] of every placed workspace.
    pub fn camera_ops<H: Host>(&mut self, stage: &Stage<H>) -> Vec<SceneOp> {
        let pids: Vec<Pid> = self.spaces.iter().filter(|s| s.stage.is_some()).map(|s| s.pid).collect();
        pids.into_iter().filter_map(|p| self.camera_op(stage, p)).collect()
    }
}

/// Workspaces the Stage holds whose items Content has not declared yet (never shown), by Stage
/// workspace: a World extension.
#[derive(Debug, Default)]
pub struct Pending(RefCell<HashMap<u8, Placed>>);

/// Keeps `placed`'s items for Content to declare when the workspace is first shown.
pub fn hold(w: &mut World, placed: Placed) {
    let pending = match w.ext::<Pending>() {
        Some(p) => p,
        None => {
            let p = Rc::new(Pending::default());
            w.set_ext(p.clone());
            p
        }
    };
    pending.0.borrow_mut().insert(placed.stage, placed);
}

/// Declares the items of Stage workspace `ws` if they wait for its first showing: its elements
/// with the workspace tools, what was added to it with the store's declarations.
pub fn declare_pending(w: &mut World, ws: u8) {
    let Some(placed) = w.ext::<Pending>().and_then(|p| p.0.borrow_mut().remove(&ws)) else { return };
    let Some(tools) = w.ext::<crate::store::Placing>().map(|p| p.workspace.clone()) else { return };
    for e in &placed.elements {
        tools.declare(w, e.item, e.kind, &e.title, placed.stage);
    }
    for (n, id) in &placed.restored {
        if let Some(item) = *id {
            crate::store::declare(w, item, n);
        }
    }
}
