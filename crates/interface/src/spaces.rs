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

pub const MAX_PLACED: usize = 100;

#[derive(Clone, Debug)]
pub struct Load {
    pub view3d: lince_scene::View3d,
    pub pid: Pid,
    pub cameras: Cameras,
    pub elements: Vec<crate::elements::Saved>,
    pub restored: Vec<NewItem>,
    pub groups: Vec<(Pid, Vec<Pid>)>,
    pub programs: Vec<crate::programs::SavedPlace>,
    pub spatial: Option<crate::world3d::SpatialLoad>,
    pub arrangement: lince_scene::Arrangement,
}

impl Load {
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

    pub fn with_world(mut self, scene: &Scene, assets: &std::path::Path) -> Load {
        self.spatial = crate::world3d::load(scene, self.pid, assets);
        self
    }
}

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

#[derive(Debug)]
pub struct Placed {
    pub pid: Pid,
    pub stage: u8,
    pub elements: Vec<crate::elements::Placed>,
    pub restored: Vec<(NewItem, Option<ItemId>)>,
    pub world: Option<usize>,
}

impl Placed {
    pub fn items(&self) -> crate::workspace::Items {
        crate::workspace::Items::of(&self.elements)
    }
}

fn flat(c: &Cameras) -> ([f64; 2], f64) {
    let u = c.flat.centre.to_units();
    ([u[0], u[1]], c.flat.zoom)
}

pub fn place<H: Host>(stage: &mut Stage<H>, load: &Load) -> Placed {
    let ws = stage.add_workspace();
    stage.set_workspace_pid(ws, load.pid);
    stage.set_workspace_view3d(ws, load.view3d);
    let (centre, zoom) = flat(&load.cameras);
    stage.set_workspace_camera(ws, centre, zoom);
    let elements = crate::elements::place(stage, ws, &load.elements);
    let placed: HashMap<Pid, ItemId> = elements.iter().map(|e| (e.pid, e.item)).collect();
    crate::adding::restore_existing_groups(stage, &load.groups, &placed);
    let ids = crate::adding::place_with(
        stage,
        ws,
        [0.0, 0.0],
        &load.restored,
        load.spatial.is_some(),
        &placed,
    );
    let world = load
        .spatial
        .as_ref()
        .filter(|_| load.cameras.dim == Dim::Spatial)
        .map(|s| {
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

fn same_3d(a: &SpatialCamera, b: &SpatialCamera) -> bool {
    let (pa, pb) = (a.pos.to_units(), b.pos.to_units());
    pa.iter()
        .zip(pb)
        .all(|(x, y)| (x - y).abs() <= 1e-5)
        && a.orient
            .iter()
            .zip(b.orient)
            .all(|(x, y)| (x - y).abs() <= 1e-6)
        && (a.fov_y - b.fov_y).abs() <= 1e-6
        && (a.near - b.near).abs() <= 1e-6
}

fn aspect<H: Host>(stage: &Stage<H>) -> f32 {
    stage.output_descs().first().map_or(16.0 / 9.0, |o| {
        o.width.max(1) as f32 / o.height.max(1) as f32
    })
}

fn plan_zoom(
    camera: lince_world::camera::Camera,
    hit: [f64; 3],
    pixels: [i32; 2],
    scale: f32,
) -> f64 {
    let [width, height] = pixels.map(|n| f64::from(n.max(1)) / f64::from(scale.max(0.001)));
    let delta = camera.pos - lince_world::math::DVec3::from_array(hit);
    let focused = f64::from(camera.focal_px(height as f32)) / delta.length().max(0.01);
    let fit = 0.42 * (width / delta.x.abs().max(1.)).min(height / delta.y.abs().max(1.));
    focused.min(fit).clamp(0.00001, 1000.)
}

#[test]
fn surface_plan_keeps_the_same_ground_extent_at_fractional_and_double_scale() {
    use lince_world::{camera::Camera, math::DVec3};
    let camera = Camera::from_yaw_pitch(DVec3::new(100., 200., 16000.), 0., -1., 1., 0.1, 1.6);
    for hit in [[100., 200., 0.], [54000., 40000., 0.]] {
        let zoom = plan_zoom(camera, hit, [1600, 1000], 1.);
        assert_eq!(plan_zoom(camera, hit, [2000, 1250], 1.25), zoom);
        assert_eq!(plan_zoom(camera, hit, [3200, 2000], 2.), zoom);
    }
}

#[derive(Debug)]
struct Space {
    pid: Pid,
    stage: Option<u8>,
    cameras: Cameras,
    held: Option<Load>,
    world: Option<(usize, crate::world3d::Index)>,
    waiting: Option<crate::world3d::SpatialLoad>,
}

#[derive(Debug, Default)]
pub struct Spaces {
    spaces: Vec<Space>,
    world_rev: u64,
    readings: HashMap<Pid, lince_scene::spatial::TaskReading>,
}

impl Spaces {
    pub fn one(pid: Pid, stage: u8) -> Spaces {
        Spaces {
            spaces: vec![Space {
                pid,
                stage: Some(stage),
                cameras: Cameras::default(),
                held: None,
                world: None,
                waiting: None,
            }],
            world_rev: 0,
            readings: HashMap::new(),
        }
    }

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
                waiting: None,
            }),
        }
    }

    pub fn set_world(&mut self, pid: Pid, world: Option<usize>, load: &Load) {
        if world.is_none()
            && let Some(s) = self.spaces.iter_mut().find(|s| s.pid == pid)
        {
            s.waiting = load.spatial.clone();
        }
        if let (Some(s), Some(world), Some(sp)) = (
            self.spaces.iter_mut().find(|s| s.pid == pid),
            world,
            load.spatial.as_ref(),
        ) {
            s.world = Some((world, sp.index.clone()));
            self.world_rev += 1;
        }
    }

    pub fn hold(&mut self, load: Load) {
        if !self.spaces.iter().any(|s| s.pid == load.pid) {
            self.spaces.push(Space {
                pid: load.pid,
                stage: None,
                cameras: load.cameras,
                held: Some(load),
                world: None,
                waiting: None,
            });
        }
    }

    pub fn stage_of(&self, pid: Pid) -> Option<u8> {
        self.spaces
            .iter()
            .find(|s| s.pid == pid)
            .and_then(|s| s.stage)
    }

    pub fn has_world(&self, stage: u8) -> bool {
        self.spaces
            .iter()
            .any(|s| s.stage == Some(stage) && s.cameras.dim == Dim::Spatial && s.world.is_some())
    }

    pub fn world_rev(&self) -> u64 {
        self.world_rev
    }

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

    pub fn count(&self) -> usize {
        self.spaces.iter().filter(|s| s.stage.is_some()).count()
    }

    pub fn stages(&self) -> Vec<u8> {
        self.spaces.iter().filter_map(|s| s.stage).collect()
    }

    pub fn set_order<H: Host>(&self, stage: &mut Stage<H>, order: &[Pid]) {
        let ws: Vec<u8> = order.iter().filter_map(|&p| self.stage_of(p)).collect();
        stage.set_workspace_order(&ws);
    }

    pub fn show<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        pid: Pid,
        item: Option<ItemId>,
        output: Option<u8>,
    ) -> bool {
        let output = output.map_or_else(|| stage.active_output(), usize::from);
        let (Some(ws), Some(view)) = (self.stage_of(pid), stage.canvas_view(output)) else {
            return false;
        };
        if output != stage.active_output() {
            return stage.restore_view_workspace(view, ws);
        }
        if !stage.set_view_workspace(view, ws) {
            return false;
        }
        if let Some(item) = item.filter(|&i| stage.item_row(i).is_some()) {
            stage.set_focus(lince_stage::input::route::Target::Native(item), true);
        }
        true
    }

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
        self.set_world(pid, placed.world, &load);
        Some((placed, load.programs))
    }

    pub(crate) fn prepare_world<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        ws: u8,
        assets: &std::path::Path,
    ) {
        let Some(s) = self
            .spaces
            .iter_mut()
            .find(|s| s.stage == Some(ws) && s.world.is_none())
        else {
            return;
        };
        let (records, index) = if let Some(load) = s.waiting.take() {
            crate::world3d::place_carriers(stage, ws, &load.carriers);
            (load.records, load.index)
        } else {
            (
                lince_world::records::WorkspaceRecords {
                    assets: assets.to_path_buf(),
                    ..Default::default()
                },
                crate::world3d::Index::default(),
            )
        };
        let world = stage.world_install(ws, records);
        for change in index.drive_changes() {
            stage.world_change(ws, change);
        }
        s.world = Some((world, index));
        self.world_rev += 1;
    }

    pub fn set_spatial<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        pid: Pid,
        spatial: bool,
        assets: &std::path::Path,
    ) -> Option<SceneOp> {
        let a = aspect(stage);
        if spatial {
            self.prepare_world(stage, self.stage_of(pid)?, assets);
        }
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
            let world = s.world.as_ref()?.0;
            stage.set_workspace_spatial(
                ws,
                Some((world, lince_world::records::camera(&s.cameras.spatial, a))),
            );
        } else {
            let views = &stage.shell().views;
            let source = views
                .iter()
                .enumerate()
                .filter(|(_, v)| v.workspace == ws && !v.preview && !v.is_overlay() && !v.is_hole())
                .filter_map(|(i, v)| Some((i as u32, v, stage.spatial_camera(i as u32)?)))
                .max_by_key(|(_, v, _)| v.output as usize == stage.active_output());
            if let Some(cam) = source
                .map(|(_, _, cam)| cam)
                .or_else(|| stage.workspace_spatial_camera(ws))
            {
                s.cameras.spatial = lince_world::records::camera_record(&cam);
                if stage.has_workspace_surface(ws) {
                    let mut centre = [cam.pos.x, cam.pos.y];
                    let mut zoom = 1.;
                    if let Some((view, v, _)) = source
                        && let Some(hit) = stage.surface_hit(view, None)
                    {
                        centre = [hit[0], hit[1]];
                        zoom = plan_zoom(
                            cam,
                            hit,
                            [v.target.width(), v.target.height()],
                            v.px_per_logical,
                        );
                    }
                    s.cameras.flat.centre = WorldPos::from_units([centre[0], centre[1], 0.]);
                    s.cameras.flat.zoom = zoom;
                    stage.set_workspace_camera(ws, centre, zoom);
                }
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

pub type Later = Box<dyn FnOnce(&mut World)>;

#[derive(Default)]
pub struct Pending {
    placed: RefCell<HashMap<u8, Placed>>,
    later: RefCell<HashMap<u8, Vec<Later>>>,
}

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

pub fn hold(w: &mut World, placed: Placed) {
    pending(w).placed.borrow_mut().insert(placed.stage, placed);
}

pub(crate) fn pending_titles(w: &World, ws: u8) -> HashMap<ItemId, String> {
    let Some(pending) = w.ext::<Pending>() else {
        return HashMap::new();
    };
    let held = pending.placed.borrow();
    let Some(space) = held.get(&ws) else {
        return HashMap::new();
    };
    let defaults = space.elements.iter().map(|e| (e.item, e.title.clone()));
    let saved = space
        .restored
        .iter()
        .filter_map(|(entry, id)| id.map(|item| (item, entry.placement.summary.title.to_string())));
    defaults.chain(saved).collect()
}

pub fn later(w: &mut World, ws: u8, declare: Later) {
    pending(w)
        .later
        .borrow_mut()
        .entry(ws)
        .or_default()
        .push(declare);
}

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
            e.declare(w, &components, placed.stage);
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
