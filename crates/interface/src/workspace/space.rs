mod controls;
mod earth;
mod ground;
mod journey;
pub(crate) use earth::connect;
mod navigation;
mod objects;
mod portal;
mod render;
#[cfg(test)]
mod tests;

use super::Shared;
use crate::adding::Adder;
use lince_content::{
    reactive::{RtExt, Signal},
    vocab::{CoverRect, ItemId, Pose},
    world::{DeclareAt, World},
};
use lince_scene::{Pid, Scene, SceneOp, Text, Value};
use lince_world::math::DVec3 as V;
use navigation::Flight;
use nucleus::canvas::declaration::space::{Destination, Form, KEY, Node, Space, Travel, View};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(crate) const CAMERA: &str = "workspace.space-camera";

pub(crate) fn initial() -> Result<Vec<SceneOp>, String> {
    let definition = nucleus::canvas::declaration::Definition::parse(include_str!(
        "../../workspaces/Scale.sandbox/Workspace.lingua"
    ))
    .map_err(|e| e.to_string())?;
    let mut scale = definition
        .layout
        .environment
        .space
        .ok_or("Scale has no environment")?;
    let square = Pid::generate();
    for node in &mut scale.nodes {
        node.uid = nucleus::new_uid("r");
    }
    for note in &mut scale.records {
        note.uid = nucleus::new_uid("r");
    }
    for e in &mut scale.globe.entrances {
        if e.organ.is_empty() && e.target == "square" {
            e.target = square.ulid();
        }
    }
    let raw = serde_json::to_string(&scale).map_err(|e| e.to_string())?;
    Space::decode(&raw)?;
    Ok(vec![
        SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace {
            workspace: lince_scene::Workspace::new(Pid::generate(), "Scale", 0),
            settings: vec![(KEY.into(), Value::Text(raw.into()))],
        })),
        SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace {
            workspace: lince_scene::Workspace::new(square, "Square", 1),
            settings: Vec::new(),
        })),
    ])
}

pub(crate) fn source(scene: &Scene, pid: Pid) -> Option<Text> {
    let Value::Text(raw) = scene.settings.get(&(pid, KEY.into()))? else {
        return None;
    };
    if let Some(Value::Text(v)) = scene.settings.get(&(pid, CAMERA.into()))
        && let Ok(mut s) = Space::decode(raw)
        && let Ok(view) = serde_json::from_str::<View>(v)
    {
        s.camera = Some(view);
        if s.validate().is_ok()
            && let Ok(raw) = serde_json::to_string(&s)
        {
            return Some(raw.into());
        }
    }
    Some(raw.clone())
}

#[derive(Default)]
struct Surfaces {
    mounted: RefCell<Vec<Rc<Surface>>>,
    waiting_for_items: Cell<bool>,
    returns: RefCell<Vec<portal::Return>>,
}

struct Surface {
    temporary: Cell<bool>,
    pid: Pid,
    stage: u8,
    item: ItemId,
    raw: RefCell<Text>,
    data: RefCell<Space>,
    earth: RefCell<earth::Map>,
    terrain: RefCell<lince_world::terrain::Field>,
    brush: Cell<Option<earth::Tool>>,
    doors: portal::Doors,
    rig: RefCell<Option<objects::Island>>,
    visiting: Signal<Option<portal::Entrance>>,
    journey: RefCell<Option<(ItemId, journey::Overlay)>>,
    camera: RefCell<View>,
    adder: Adder,
    index: Cell<usize>,
    generation: Signal<u64>,
    motion: Cell<u64>,
    moving: Cell<bool>,
    speed: Cell<f64>,
    sensitivity: Cell<f64>,
    jump: Cell<Option<u64>>,
    picture: Cell<Option<lince_content::rows::NodeIdx>>,
    menu: Signal<Menu>,
    grouped: Signal<bool>,
    has_toolbar: bool,
    held: Cell<u8>,
    boost: Cell<f64>,
    last_move: Cell<u64>,
    drag: Cell<Option<([f32; 2], bool)>>,
    placing: Cell<Option<Form>>,
    sample: Cell<Option<(usize, usize, usize)>>,
    message: Signal<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    None,
    Navigate,
    Destinations(usize),
    Edit,
    Help,
    Grids,
    Layers,
    Portals(usize),
    Confirm(usize),
}

pub(super) fn install(w: &mut World, sh: &Shared) {
    w.set_ext(Rc::new(Surfaces::default()));
    journey::install(w);
    controls::hosted_areas(w);
    w.set_ext(Rc::new(lince_workspace::toolbar::NavigationControls(
        Rc::new(controls::toolbar),
    )));
    sync(w, sh);
}

pub(super) fn preview_changed(w: &mut World, sh: &Shared, pid: Pid) {
    let Some(surfaces) = w.ext::<Surfaces>() else {
        return;
    };
    let feed = sh.feed.borrow();
    let Some(dest) = feed.workspaces.iter().find(|d| d.pid == pid) else {
        return;
    };
    for h in surfaces.mounted.borrow().iter() {
        if h.data
            .borrow()
            .globe
            .entrances
            .iter()
            .any(|e| portal::local(dest, e, !h.temporary.get()))
        {
            h.refresh(w);
        }
    }
}

pub(super) fn sync(w: &mut World, sh: &Shared) {
    let Some(surfaces) = w.ext::<Surfaces>() else {
        return;
    };
    let feed = sh.feed.borrow();
    let mut mounted = surfaces.mounted.borrow_mut();
    mounted.retain(|surface| {
        let keep = feed.workspaces.iter().any(|ws| {
            ws.pid == surface.pid
                && ws.stage == Some(surface.stage)
                && ws.space.is_some()
                && ws.trashed.is_none()
        });
        if !keep {
            surface.stop();
            w.remove(&[surface.item]);
        }
        keep
    });
    for ws in &feed.workspaces {
        let (Some(stage), Some(raw), None) = (ws.stage, &ws.space, ws.trashed) else {
            continue;
        };
        let terrain = lince_world::terrain::Field {
            effects: ws
                .terrain
                .iter()
                .map(|(_, at, t)| lince_world::records::effect(t, *at))
                .collect(),
        };
        if let Some(old) = mounted.iter().find(|m| m.pid == ws.pid) {
            old.temporary.set(ws.temporary);
            if !lince_world::terrain::changed_tiles(&old.terrain.borrow(), &terrain).is_empty() {
                *old.terrain.borrow_mut() = terrain;
                old.constrain();
                old.refresh(w);
            }
            if *old.raw.borrow() != *raw
                && let Ok(s) = Space::decode(raw)
            {
                old.stop();
                *old.raw.borrow_mut() = raw.clone();
                let view = s
                    .camera
                    .clone()
                    .unwrap_or_else(|| s.destinations[0].view.clone());
                old.index.set(
                    s.destinations
                        .iter()
                        .position(|d| d.view.node == view.node)
                        .unwrap_or(0),
                );
                *old.camera.borrow_mut() = view;
                old.rig.borrow_mut().take();
                *old.data.borrow_mut() = s;
                w.set(old.menu, Menu::None);
                old.refresh(w);
            }
            continue;
        }
        let Ok(data) = Space::decode(raw) else {
            continue;
        };
        let Some(item) = w.alloc_item() else {
            if !surfaces.waiting_for_items.replace(true) {
                w.after(16_000_000, |w| {
                    if let (Some(surfaces), Some(sh)) = (w.ext::<Surfaces>(), w.ext::<Shared>()) {
                        surfaces.waiting_for_items.set(false);
                        sync(w, &sh);
                    }
                });
            }
            return;
        };
        let view = data
            .camera
            .clone()
            .unwrap_or_else(|| data.destinations[0].view.clone());
        let index = data
            .destinations
            .iter()
            .position(|d| d.view == view)
            .or_else(|| {
                data.destinations
                    .iter()
                    .position(|d| d.view.node == view.node)
            })
            .unwrap_or(0);
        let surface = w.within(w.rt.root(), |w| {
            let host = Rc::new(Surface {
                temporary: Cell::new(ws.temporary),
                pid: ws.pid,
                stage,
                item,
                raw: RefCell::new(raw.clone()),
                earth: RefCell::new({
                    let mut map = earth::Map::default();
                    map.set_online(true);
                    map
                }),
                brush: Cell::new(None),
                doors: Default::default(),
                rig: Default::default(),
                visiting: w.signal(None),
                journey: RefCell::new(None),
                terrain: RefCell::new(terrain),
                data: RefCell::new(data),
                camera: RefCell::new(view),
                adder: sh.adder.clone(),
                index: Cell::new(index),
                generation: w.signal(0),
                motion: Cell::new(0),
                moving: Cell::new(false),
                speed: Cell::new(1.),
                sensitivity: Cell::new(1.),
                jump: Cell::new(None),
                picture: Cell::new(None),
                menu: w.signal(Menu::None),
                grouped: w.signal(false),
                has_toolbar: ws.toolbar.is_some() || ws.items.toolbar.is_some(),
                held: Cell::new(0),
                boost: Cell::new(1.),
                last_move: Cell::new(0),
                drag: Cell::new(None),
                placing: Cell::new(None),
                sample: Cell::new(None),
                message: w.signal(String::new()),
            });
            let h = host.clone();
            w.declare(
                item,
                &ws.name,
                Rc::new(move |w, _, root| controls::build(w, root, &h)),
                DeclareAt {
                    workspace: stage,
                    pose: Pose::flat(0., 0.),
                    size: [1280., 720.],
                    layer: 0,
                },
            );
            w.fill(item, Some(CoverRect::Workspace));
            host
        });
        mounted.push(surface);
    }
    drop(mounted);
    drop(feed);
    portal::returns(w, &surfaces, sh);
}

pub(crate) fn restore(w: &mut World, pid: Pid, raw: Option<Text>) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let raw = raw.map(|raw| {
        if let Some(surfaces) = w.ext::<Surfaces>()
            && let Some(host) = surfaces.mounted.borrow().iter().find(|m| m.pid == pid)
            && let Ok(mut space) = Space::decode(&raw)
        {
            let mut view = host.camera.borrow().clone();
            view.selected = view.selected.filter(|i| *i < space.nodes.len());
            space.camera = Some(view);
            if space.validate().is_ok()
                && let Ok(json) = serde_json::to_string(&space)
            {
                return json.into();
            }
        }
        raw
    });
    if let Some(ws) = sh
        .feed
        .borrow_mut()
        .workspaces
        .iter_mut()
        .find(|v| v.pid == pid)
    {
        ws.space = raw
    }
    sync(w, &sh);
    if let Some(surfaces) = w.ext::<Surfaces>()
        && let Some(host) = surfaces.mounted.borrow().iter().find(|m| m.pid == pid)
    {
        host.remember();
    }
}

impl Surface {
    fn refresh(&self, w: &mut World) {
        w.set_always(self.generation, self.motion.get());
    }

    fn remember(&self) {
        if let Ok(json) = serde_json::to_string(&*self.camera.borrow()) {
            self.adder.record(vec![SceneOp::Setting {
                pid: self.pid,
                key: CAMERA.into(),
                value: Some(Value::Text(json.into())),
            }]);
        }
    }

    fn stop(&self) -> u64 {
        self.held.set(0);
        self.interrupt()
    }

    fn interrupt(&self) -> u64 {
        self.moving.set(false);
        let serial = self.motion.get().wrapping_add(1);
        self.motion.set(serial);
        serial
    }

    fn change(self: &Rc<Self>, w: &mut World, f: impl FnOnce(&mut View)) {
        let serial = self.interrupt();
        f(&mut self.camera.borrow_mut());
        self.constrain();

        self.moving.set(true);
        self.refresh(w);
        let h = self.clone();
        w.after(110_000_000, move |w| {
            if h.motion.get() == serial {
                h.moving.set(false);
                h.remember();
                h.refresh(w);
            }
        });
    }

    fn edit(&self, w: &mut World, change: impl FnOnce(&mut Space)) {
        self.stop();
        let mut next = self.data.borrow().clone();
        next.camera = Some(self.camera.borrow().clone());
        change(&mut next);
        if let Err(e) = next.validate() {
            w.set(self.message, e);
            return;
        }
        let Ok(raw) = serde_json::to_string(&next) else {
            return;
        };
        let raw: Text = raw.into();
        if !self.adder.save(vec![SceneOp::Setting {
            pid: self.pid,
            key: KEY.into(),
            value: Some(Value::Text(raw.clone())),
        }]) {
            w.set(self.message, "Unable to save this change.".into());
            return;
        }
        if let Some(sh) = w.ext::<Shared>()
            && let Some(ws) = sh
                .feed
                .borrow_mut()
                .workspaces
                .iter_mut()
                .find(|v| v.pid == self.pid)
        {
            ws.space = Some(raw.clone());
        }
        *self.raw.borrow_mut() = raw;
        if self.data.borrow().nodes != next.nodes {
            self.rig.borrow_mut().take();
        }
        *self.data.borrow_mut() = next;
        self.constrain();
        self.remember();
        self.refresh(w);
        w.set(self.message, "Saved in this workspace".into());
        if let (Some(sh), Some(surfaces)) = (w.ext::<Shared>(), w.ext::<Surfaces>()) {
            portal::returns(w, &surfaces, &sh);
        }
    }

    fn fly(self: &Rc<Self>, w: &mut World, view: View) {
        let id = self.stop();
        self.placing.set(None);
        w.set(self.menu, Menu::None);
        w.set(self.message, String::new());
        self.jump.set(None);
        let flight = Flight::new(&self.data.borrow(), &self.camera.borrow(), view);
        self.moving.set(true);
        self.tick(w, flight, lince_wire::now_ns(), id);
    }

    fn tick(self: &Rc<Self>, w: &mut World, flight: Flight, start: u64, id: u64) {
        if self.motion.get() != id {
            return;
        }
        let t = lince_wire::now_ns().saturating_sub(start) as f64 / 1e9 / flight.seconds;
        *self.camera.borrow_mut() = flight.sample(t);
        if t >= 1. {
            self.constrain();
        }
        self.moving.set(t < 1.);
        if t < 1. {
            let h = self.clone();
            w.after(16_000_000, move |w| h.tick(w, flight, start, id));
        } else {
            self.remember();
        }
        self.refresh(w);
    }

    fn go(self: &Rc<Self>, w: &mut World, i: usize) {
        let Some(d) = self.data.borrow().destinations.get(i).cloned() else {
            return;
        };
        self.index.set(i);
        self.fly(w, d.view);
    }

    fn zoom(self: &Rc<Self>, w: &mut World, factor: f64) {
        self.change(w, |v| {
            if v.travel != Travel::Orbit {
                self.orbit(v);
            }
            navigation::zoom(&self.data.borrow(), v, factor);
        });
    }

    fn select(self: &Rc<Self>, w: &mut World, f: [f32; 2]) {
        let [x, y] = w.item_size(self.item);
        let view = self.camera.borrow().clone();
        let ray = navigation::ray(&view, f, (x / y.max(1.)) as f64);
        if let Some(tool) = self.brush.take() {
            self.paint(w, tool, ray);
            return;
        }
        if let Some(form) = self.placing.get() {
            if (form == Form::Frame || !self.data.borrow().grids[1])
                && ground::Ground::at(&self.data.borrow(), &view).is_some()
            {
                self.place_on_earth(w, form, ray);
                return;
            }
            let at = navigation::on_grid(&self.data.borrow(), &view, ray);
            if let Some((parent, p)) = at {
                self.placing.set(None);
                let size = navigation::grid_step(&view);
                controls::insert(w, self, form, parent, p + V::Y * (size * 0.5), size);
            } else {
                w.set(
                    self.message,
                    "Look towards the working plane or press Esc to cancel".into(),
                );
            }
            return;
        }
        if let Some(i) = self.hit_door(ray) {
            self.enter(w, i);
            return;
        }
        let i = if ground::Ground::at(&self.data.borrow(), &view).is_some() {
            self.pick_on_earth(w, &view, ray)
        } else {
            navigation::pick(&self.data.borrow(), &view, ray)
        };
        self.sample.set(i.and_then(|i| {
            let data = self.data.borrow();
            let n = &data.nodes[i];
            if n.heights.is_empty() {
                return None;
            }
            let f = navigation::camera(&data, &view)[i];
            let local = f.inverse().apply(ray * navigation::hit(n, &f, ray)?);
            let index = |p: f64, size: f64, len: usize| {
                let t = (p / size + 0.5).clamp(0., 1.);
                if n.form == Form::Blocks {
                    ((t * len as f64) as usize).min(len - 1)
                } else {
                    (t * (len - 1) as f64).round() as usize
                }
            };
            Some((
                i,
                index(local.z, n.size[2], n.heights.len()),
                index(local.x, n.size[0], n.heights[0].len()),
            ))
        }));
        self.change(w, |v| v.selected = i);
        w.set(self.message, String::new());
        w.set(self.menu, Menu::None);
    }

    fn focus(self: &Rc<Self>, w: &mut World) {
        let view = self.camera.borrow().clone();
        let Some(i) = view.selected else {
            w.set(self.message, "Select an object first".into());
            return;
        };
        let goal = navigation::focus(&view, &self.data.borrow(), i);
        self.fly(w, goal);
    }

    fn steer(self: &Rc<Self>, w: &mut World, time: u64) {
        let keys = self.held.get();
        if keys == 0 {
            return;
        }
        if w.focus != self.picture.get().map(|n| (self.item, n))
            || w.item_demand(self.item).0 == lince_wire::Lod::Hidden
            || w.peek(self.visiting).flatten().is_some()
        {
            self.held.set(0);
            return;
        }
        let elapsed = time
            .saturating_sub(self.last_move.replace(time))
            .min(80_000_000);
        let axis = |pos: u8, neg: u8| {
            f64::from(u8::from(keys & pos != 0)) - f64::from(u8::from(keys & neg != 0))
        };
        let mut direction = V::new(axis(8, 4), axis(16, 32), axis(2, 1));
        if self.camera.borrow().travel == Travel::Walk {
            direction.y = 0.;
        }
        if elapsed > 0 && direction != V::ZERO {
            self.step(
                w,
                direction.normalize_or_zero() * (elapsed as f64 / 40_000_000. * self.boost.get()),
            );
        }
        if self.held.get() != 0 {
            w.request_frame(self.item)
        }
    }

    fn step(self: &Rc<Self>, w: &mut World, d: V) {
        let before = self.camera.borrow().clone();
        self.change(w, |v| self.advance(v, d));
        let blocked = self.blocked(w, &before, &self.camera.borrow());
        if blocked {
            *self.camera.borrow_mut() = before;
            return;
        }
        self.crossing(w, &before);
    }
}
