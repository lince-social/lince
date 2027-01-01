mod controls;
mod earth;
mod frame;
mod ground;
pub(crate) use frame::cameras;
mod journey;
pub(crate) use earth::connect;
pub(crate) use journey::pin_key;
mod navigation;
mod objects;
mod portal;
mod preferences;
pub(super) use preferences::Choices;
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
    sync::Arc,
};

pub(crate) const FRAME: &str = "workspace.spatial-frame";

pub(super) fn square_clock(workspace:Pid) -> SceneOp {
    use lince_scene::{Placement, Content, NewPlacement, WorldPos, ZAt};
    let kind=crate::life::TIME_CASTLE;
    let mut placement=Placement::new(Pid::generate(),workspace,Content::Native{kind:kind.into()},WorldPos::ORIGIN,[400.,400.]);
    placement.summary.title="Time Castle".into();
    SceneOp::AddPlacement(Box::new(NewPlacement{placement,at:ZAt::Top,area:None,settings:crate::life::starting_settings(kind)}))
}

pub(crate) fn initial() -> Result<Vec<SceneOp>, String> {
    let definition = nucleus::canvas::declaration::Definition::parse(include_str!(
        "../../workspaces/Earth.sandbox/Workspace.lingua"
    ))
    .map_err(|e| e.to_string())?;
    let mut scale = definition
        .layout
        .environment
        .space
        .ok_or("Earth has no environment")?;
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
    let mut workspace = lince_scene::Workspace::new(Pid::generate(), "Earth", 0);
    workspace.cameras = cameras(&scale);
    let raw = serde_json::to_string(&scale).map_err(|e| e.to_string())?;
    Space::decode(&raw)?;
    Ok(vec![
        SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace {
            workspace,
            settings: vec![(KEY.into(), Value::Text(raw.into()))],
        })),
        SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace {
            workspace: lince_scene::Workspace::new(square, "Square", 1),
            settings: Vec::new(),
        })),
        square_clock(square),
    ])
}

pub(crate) fn source(scene: &Scene, pid: Pid) -> Option<Text> {
    let Value::Text(raw) = scene.settings.get(&(pid, KEY.into()))? else {
        return None;
    };
    if let Some(ws) = scene.workspaces.get(&pid)
        && let Ok(mut s) = Space::decode(raw)
    {
        let context = match scene.settings.get(&(pid, FRAME.into())) {
            Some(Value::Text(raw)) => frame::decode(raw, &s),
            _ => None,
        };
        frame::restored(&mut s, ws.cameras.spatial, context);
        if s.validate().is_ok()
            && let Ok(text) = serde_json::to_string(&s)
        {
            return Some(text.into());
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
    history: RefCell<std::collections::VecDeque<View>>,
    saved_context: Cell<Option<frame::Context>>,
    arrival: Cell<Option<[f64; 3]>>,
    temporary: Cell<bool>,
    pid: Pid,
    stage: u8,
    item: ItemId,
    raw: RefCell<Text>,
    data: RefCell<Space>,
    earth: RefCell<earth::Map>,
    terrain: RefCell<lince_world::terrain::Field>,
    brush: Cell<Option<earth::Tool>>,
    profile: Cell<nucleus::canvas::declaration::space::BrushProfile>,
    radius: Cell<f64>,
    display: Cell<Option<preferences::Display>>,
    authored: Cell<preferences::Display>,
    previews: Cell<bool>,
    alignment: Cell<lince_wire::scale::SurfaceAlignment>,
    doors: portal::Doors,
    islands: RefCell<std::collections::BTreeMap<usize, objects::Island>>,
    visiting: Signal<Option<portal::Entrance>>,
    journey: RefCell<Option<journey::Projection>>,
    pin: Signal<Option<journey::Pin>>,
    pinned: RefCell<Option<journey::Overlay>>,
    camera: RefCell<View>,
    adder: Adder,
    index: Cell<usize>,
    generation: Signal<u64>,
    motion: Cell<u64>,
    moving: Cell<bool>,
    speed: Cell<f64>,
    sensitivity: Cell<f64>,
    flat: Cell<bool>,
    perspective: RefCell<Option<View>>,
    observers: RefCell<Arc<[lince_wire::scale::SurfaceObserver]>>,
    editing: Cell<bool>,
    seek: Cell<bool>,
    revision: Cell<u64>,
    hover: Cell<u64>,
    menu: Signal<Menu>,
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
    sync(w, sh);
}

pub(super) fn preview_changed(w: &mut World, sh: &Shared, pid: Pid) {
    let Some(surfaces) = w.ext::<Surfaces>() else {
        return;
    };
    let feed = sh.feed.borrow();
    let mounted = surfaces.mounted.borrow();
    let mut changed = vec![pid];
    for depth in 1..=2 {
        let mut parents = Vec::new();
        for h in mounted.iter().filter(|h| !changed.contains(&h.pid)) {
            if h.data.borrow().globe.entrances.iter().any(|e| {
                e.organ.is_empty()
                    && e.depth >= depth
                    && changed.iter().any(|&id| {
                        Pid::from_ulid(&e.target) == Some(id)
                            || e.target == "square"
                                && feed.workspaces.iter().any(|ws| {
                                    ws.pid == id && portal::local(ws, e, !h.temporary.get())
                                })
                    })
            }) {
                h.refresh(w);
                parents.push(h.pid);
            }
        }
        changed = parents;
        if changed.is_empty() {
            break;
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
            w.workspace_surface(surface.stage, None);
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
                && let Ok(mut s) = Space::decode(raw)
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
                old.seek.set(true);
                *old.camera.borrow_mut() = view;
                old.authored.set(preferences::Display::read(&s.globe));
                if let Some(personal) = old.display.get() {
                    personal.apply(&mut s.globe);
                }
                old.update_islands(&s);
                *old.data.borrow_mut() = s;
                w.set(old.menu, Menu::None);
                old.refresh(w);
            }
            continue;
        }
        let Ok(mut data) = Space::decode(raw) else {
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
        let authored = preferences::Display::read(&data.globe);
        let choices = ws.earth_choices;
        if let Some(choices) = choices {
            choices.display.apply(&mut data.globe);
        }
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
                history: RefCell::default(),
                saved_context: Cell::new(None),
                arrival: Cell::new(None),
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
                profile: Cell::default(),
                radius: Cell::new(0.),
                display: Cell::new(choices.map(|c| c.display)),
                authored: Cell::new(authored),
                previews: Cell::new(choices.is_none_or(|c| c.previews)),
                alignment: Cell::new(choices.map(Choices::alignment).unwrap_or_default()),
                doors: Default::default(),
                islands: RefCell::default(),
                visiting: w.signal(None),
                journey: RefCell::new(None),
                pin: w.signal(ws.earth_pin.as_deref().and_then(journey::restore)),
                pinned: RefCell::new(None),
                terrain: RefCell::new(terrain),
                data: RefCell::new(data),
                camera: RefCell::new(view),
                adder: sh.adder.clone(),
                index: Cell::new(index),
                generation: w.signal(0),
                motion: Cell::new(0),
                moving: Cell::new(false),
                speed: Cell::new(choices.map_or(1., |c| c.speed)),
                sensitivity: Cell::new(choices.map_or(1., |c| c.sensitivity)),
                flat: Cell::new(false),
                perspective: RefCell::new(None),
                observers: RefCell::default(),
                editing: Cell::new(false),
                seek: Cell::new(true),
                revision: Cell::new(0),
                hover: Cell::new(0),
                menu: w.signal(Menu::None),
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
            w.fill(item, Some(CoverRect::Output));
            host
        });
        mounted.push(surface);
    }
    drop(mounted);
    drop(feed);
    portal::returns(w, &surfaces, sh);
}

pub(super) fn preserve_view(w: &World, pid: Pid, raw: Option<Text>) -> Option<Text> {
    raw.map(|raw| {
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
    })
}

pub(crate) fn restore(w: &mut World, pid: Pid, raw: Option<Text>) {
    let Some(sh) = w.ext::<Shared>() else { return };
    let raw = preserve_view(w, pid, raw);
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
        if self.flat.get() || self.temporary.get() {
            return;
        }
        let context = frame::context(&self.camera.borrow());
        if self.saved_context.get() == Some(context) {
            return;
        }
        if let Ok(json) = serde_json::to_string(&context)
            && self.adder.record(vec![SceneOp::Setting {
                pid: self.pid,
                key: FRAME.into(),
                value: Some(Value::Text(json.into())),
            }])
        {
            self.saved_context.set(Some(context));
        }
    }

    fn stop(&self) -> u64 {
        self.interrupt()
    }

    fn interrupt(&self) -> u64 {
        self.arrival.set(None);
        self.moving.set(false);
        let serial = self.motion.get().wrapping_add(1);
        self.motion.set(serial);
        serial
    }

    fn change(self: &Rc<Self>, w: &mut World, f: impl FnOnce(&mut View)) {
        let serial = self.interrupt();
        f(&mut self.camera.borrow_mut());
        self.seek.set(true);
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
        self.write(w, true, change)
    }

    fn write(&self, w: &mut World, announce: bool, change: impl FnOnce(&mut Space)) {
        let mut next = self.data.borrow().clone();
        self.authored.get().apply(&mut next.globe);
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
        self.authored.set(preferences::Display::read(&next.globe));
        if let Some(personal) = self.display.get() {
            personal.apply(&mut next.globe);
        }
        self.update_islands(&next);
        *self.data.borrow_mut() = next;
        if !self.flat.get() {
            let before = self.camera.borrow().clone();
            self.constrain();
            if (navigation::eye(&before) - navigation::eye(&self.camera.borrow())).length() > 0.0001
            {
                self.seek.set(true);
            }
        }
        self.remember();
        self.refresh(w);
        if announce {
            w.set(self.message, "Saved in this workspace".into());
        }
        if let (Some(sh), Some(surfaces)) = (w.ext::<Shared>(), w.ext::<Surfaces>()) {
            portal::returns(w, &surfaces, &sh);
        }
    }

    fn fly(self: &Rc<Self>, w: &mut World, view: View) {
        let old = self.camera.borrow().clone();
        if old != view {
            let mut history = self.history.borrow_mut();
            if history.back() != Some(&old) {
                if history.len() >= lince_world::scale::navigation::HISTORY {
                    history.pop_front();
                }
                history.push_back(old);
            }
        }
        self.approach(w, view);
    }

    fn approach(self: &Rc<Self>, w: &mut World, view: View) {
        let id = self.stop();
        self.placing.set(None);
        w.set(self.menu, Menu::None);
        w.set(self.message, String::new());
        if self.flat.get() {
            let data = self.data.borrow();
            if let Some(g) = ground::Ground::at(&data, &view)
                && !data.diorama(view.node)
            {
                let [lat, lon, alt] = g.at;
                let [x, y, _] = frame::pose(&data, &view, 1.).position;
                let span = 200.
                    * (alt - self.height(lat, lon)).max(6.)
                    * (view.fov.to_radians() * 0.5).tan();
                let [width, height] = w.item_size(self.item);
                let wide = span * f64::from(width / height.max(1.));
                w.camera(
                    self.item,
                    lince_wire::screen::CameraOp::Frame {
                        rect: [x - wide * 0.5, y - span * 0.5, wide, span],
                        margin: 0.,
                        max_zoom: 1000.,
                    },
                );
                *self.perspective.borrow_mut() = Some(view);
            } else if let Some(sh) = w.ext::<Shared>() {
                *self.perspective.borrow_mut() = Some(view);
                super::set_spatial(w, &sh, &self.adder, self.stage, true);
            }
            return;
        }
        self.seek.set(true);
        if w.ext::<Shared>()
            .is_some_and(|sh| sh.components.model().settings_now(w).reduced_motion)
        {
            *self.camera.borrow_mut() = view;
            self.constrain();
            self.remember();
            self.refresh(w);
            return;
        }
        let flight = Flight::new(&self.data.borrow(), &self.camera.borrow(), view);
        self.moving.set(true);
        self.tick(w, flight, lince_wire::now_ns(), id);
    }

    fn tick(self: &Rc<Self>, w: &mut World, flight: Flight, start: u64, id: u64) {
        if self.motion.get() != id {
            return;
        }
        let t = lince_wire::now_ns().saturating_sub(start) as f64 / 1e9 / flight.seconds;
        self.seek.set(true);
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
        if self.flat.get() {
            w.camera(
                self.item,
                lince_wire::screen::CameraOp::Zoom(factor.recip()),
            );
            return;
        }
        self.change(w, |v| {
            if v.travel != Travel::Orbit {
                self.orbit(v);
            }
            navigation::zoom(&self.data.borrow(), v, factor);
        });
    }

    fn aim(self: &Rc<Self>, w: &mut World, target: Option<[f32; 2]>) {
        if self.editing.get() || self.flat.get() || w.peek(self.visiting).flatten().is_some() {
            return;
        }
        let [width, height] = w.item_size(self.item);
        let ray = navigation::ray(
            &self.camera.borrow(),
            target.unwrap_or([0.5, 0.5]),
            f64::from(width / height.max(1.)),
        );
        if let Some(i) = self.hit_door(ray) {
            self.enter(w, i);
            return;
        }
        let picked = self
            .data
            .borrow()
            .nodes
            .iter()
            .any(|n| n.mount.is_some())
            .then(|| self.pick_on_earth(w, &self.camera.borrow(), ray))
            .flatten();
        if let Some(i) = picked {
            self.change(w, |v| v.selected = Some(i));
            return;
        }
        if target.is_none() {
            if let Some(i) = portal::single_door(self, [width, height]) {
                self.enter(w, i);
            }
            return;
        }
        if let Some([lat, lon, alt]) = self.contact(ray) {
            if journey::select_stop(w, self, ray, height, [lat, lon, alt]) {
                return;
            }
            let Some(g) = ground::Ground::at(&self.data.borrow(), &self.camera.borrow()) else {
                return;
            };
            let clearance = (g.at[2] - alt).max(0.);
            let distance = (clearance * 0.35).max(1.68);
            self.goto(
                w,
                lat,
                lon,
                distance,
                if distance <= 1.68 {
                    Travel::Walk
                } else {
                    Travel::Orbit
                },
            );
        }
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
}
