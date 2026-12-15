//! Spatial editing for local workspaces. Every edit shares the scene worker's
//! version check, journal undo group and existing World record-change path.
pub(crate) mod behavior;
mod bulk_material;
mod controls;
mod copies;
mod derived_density;
mod doorway;
use super::*;
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::World,
};
use lince_scene::{
    Content, NewPlacement, Placement, PlacementValue as P, Room, RoomMember, RoomRole,
    WorkspaceValue, WorldPos, ZAt, spatial::*,
};
use nucleus::terrain::{Preset, TopologyEffect};
use std::rc::Rc;

pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: "spaces.topology",
    name: "Topology",
    description: "Rooms, object materials, lights, imports and the terrain of this workspace.",
    size: [720., 760.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub(crate) enum Job {
    Edit(Request),
    Physical(super::physical::Request),
    Planar(super::kanban::gesture::Request),
    Item(super::item::Request),
    Behavior(behavior::Request),
    Kanban(super::kanban::arrange::Request),
    Compose(super::compose::Request),
}
struct Service(tokio::sync::mpsc::Sender<Job>);
pub(crate) fn install(w: &mut World, tx: tokio::sync::mpsc::Sender<Job>) {
    super::kanban::gesture::install(w, tx.clone());
    super::physical::install(w, tx.clone());
    super::item::install(w, tx.clone());
    super::kanban::arrange::install(w, tx.clone());
    super::compose::install(w, tx.clone());
    w.set_ext(Rc::new(Service(tx)));
    w.set_ext(Rc::new(lince_component_hosts::FloorEditor(Rc::new(
        floor_editor,
    ))));
}

/// The toolbar's "Edit floor topology" for Stage workspace `ws`: its Topology Castle, whose Floor
/// editor it holds, shown and given the keyboard, or placed at the view's centre when the
/// workspace has none (the old button opened the floor editor in place of the edit panel).
fn floor_editor(w: &mut World, ws: u8) {
    let space = crate::workspace::pid_of_stage(w, ws);
    let topology = w.ext::<Declared>().and_then(|p| {
        p.0.borrow()
            .iter()
            .find(|(item, at)| Some(*at) == space && w.items.contains_key(item))
            .map(|(item, _)| *item)
    });
    match topology {
        Some(item) => w.activate(lince_wire::Placed::Item(item)),
        None => {
            crate::store::add_item(w, ENTRY.kind);
        }
    }
}
/// The Topology Castles declared, with their workspaces.
#[derive(Default)]
struct Declared(std::cell::RefCell<Vec<(ItemId, Pid)>>);
pub(crate) fn declare(w: &mut World, item: ItemId, n: &NewItem) -> bool {
    if !matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()==ENTRY.kind) {
        return false;
    }
    let pid = n.placement.pid;
    if w.ext::<Declared>().is_none() {
        w.set_ext(Rc::new(Declared::default()));
    }
    if let Some(p) = w.ext::<Declared>() {
        p.0.borrow_mut().push((item, n.placement.workspace));
    }
    w.add_item(
        item,
        "Topology",
        Rc::new(move |w, item, parent| controls::panel(w, item, parent, pid)),
    );
    true
}

pub(crate) struct Request {
    editor: Pid,
    version: Option<u64>,
    op: Op,
    poster: Poster,
    data: Signal<Option<Arc<Data>>>,
    status: Status,
    /// Its number among the Castle's requests ([`Told::send`]).
    seq: u64,
}

/// What the Castle's status line has told since its requests began: how many requests it sent,
/// and how many had been sent when the refusal (or notice) on show was made. An answer that
/// brings no refusal clears the line only of what was on show before its request left — what the
/// person saw when they pressed — never of a refusal made while it was on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Told {
    sent: u64,
    shown_at: Option<u64>,
}
impl Told {
    /// A request leaves: its number.
    fn send(&mut self) -> u64 {
        self.sent += 1;
        self.sent
    }
    /// A refusal or a notice is put on the line now.
    fn say(&mut self) {
        self.shown_at = Some(self.sent);
    }
    /// Request `seq` was answered with no refusal: whether the line is cleared.
    fn clears(&mut self, seq: u64) -> bool {
        if self.shown_at.is_some_and(|at| at >= seq) {
            return false;
        }
        self.shown_at = None;
        true
    }
}

/// The Castle's status line ("Topology edit") and what it has told.
#[derive(Clone, Copy)]
struct Status {
    line: Signal<Arc<str>>,
    told: Signal<Told>,
}
impl Status {
    fn new(w: &mut World) -> Status {
        Status {
            line: w.signal("".into()),
            told: w.signal(Told::default()),
        }
    }
    fn line(self, w: &mut World) -> Arc<str> {
        w.get(self.line)
    }
    /// Puts a refusal or a notice on the line.
    fn say(self, w: &mut World, text: impl Into<Arc<str>>) {
        let mut t = w.peek(self.told).unwrap_or_default();
        t.say();
        w.set(self.told, t);
        w.set(self.line, text.into());
    }
    /// A request leaves: its number.
    fn send(self, w: &mut World) -> u64 {
        let mut t = w.peek(self.told).unwrap_or_default();
        let seq = t.send();
        w.set(self.told, t);
        seq
    }
    /// Request `seq` was answered: its refusal goes on the line; with none, the line is cleared
    /// unless it holds something said after the request left.
    fn answered(self, w: &mut World, seq: u64, refusal: Option<String>) {
        match refusal {
            Some(e) => self.say(w, e),
            None => {
                let mut t = w.peek(self.told).unwrap_or_default();
                if t.clears(seq) {
                    w.set(self.line, "".into());
                }
                w.set(self.told, t);
            }
        }
    }
}
/// The view an edit pressed now was made from (`shown`, the version the Castle shows), which the
/// worker checks it against; none for a read or an undo, which act on the newest scene.
fn made_from(op: &Op, shown: Option<u64>) -> Option<u64> {
    if matches!(op, Op::Read | Op::Undo(_)) {
        None
    } else {
        shown
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Data {
    version: u64,
    workspace: Pid,
    view: lince_scene::View3d,
    objects: Vec<(Pid, Text)>,
    rooms: Vec<Room>,
    walls: std::collections::BTreeMap<Pid, doorway::Boundary>,
    positions: std::collections::BTreeMap<Pid, [f64; 3]>,
    selected: BTreeSet<Pid>,
    terrain: Vec<(Pid, TerrainEffectSpec)>,
    bulk: std::collections::BTreeMap<Pid, lince_specimen::properties::bulk::Assignment>,
    materials: Vec<(Pid, MaterialSpec)>,
    model_sources: std::collections::BTreeMap<Pid, Text>,
    /// Each model's package shown now (a variant once resized) and its size in thousandths.
    model_shown: std::collections::BTreeMap<Pid, (Text, u32, Option<u32>)>,
    derived: std::collections::BTreeMap<Pid, derived_density::Variant>,
    effective_density:
        std::collections::BTreeMap<Pid, lince_specimen::properties::binding::Binding>,
    lights: Vec<(Pid, LightSpec)>,
}
pub(super) enum Op {
    CollectVariants,
    MeshCopies {
        targets: Vec<Pid>,
        permille: u32,
        rgb: Option<u32>,
    },
    Read,
    /// Undo (`true`: redo) the newest scene edit, then show the scene with it applied.
    Undo(bool),
    Doorway {
        wall: Pid,
        target: nucleus::canvas::room::opening::Opening,
    },
    View(f64, f64),
    Room {
        id: Option<Pid>,
        name: String,
        at: [f64; 3],
        rotation: [f32; 4],
        ambient: [f32; 4],
    },
    Member {
        room: Option<Pid>,
        item: Pid,
        role: RoomRole,
    },
    Proxy {
        room: Pid,
        role: RoomRole,
    },
    Record {
        room: Pid,
        uid: String,
        at: [f64; 3],
    },
    Bulk(Pid, lince_specimen::properties::bulk::Assignment),
    Material {
        item: Pid,
        spec: MaterialSpec,
    },
    Light {
        id: Option<Pid>,
        spec: LightSpec,
        at: [f64; 3],
    },
    Terrain {
        id: Option<Pid>,
        effect: TopologyEffect,
        center: [f64; 2],
    },
    DerivedDensity(Pid, derived_density::Change),
    DeleteTerrain(Pid),
}
fn model(scene: &Scene, view: &View, ws: Pid, version: u64) -> Result<Data, String> {
    let w = scene.workspaces.get(&ws).ok_or("Workspace closed.")?;
    let local = |pid: &Pid| {
        scene.placements.get(pid).is_some_and(|p| {
            p.workspace == ws && setting(scene, p.pid, crate::practice::KEY).is_none()
        })
    };
    let objects = w
        .z_order
        .iter()
        .filter(|p| local(p))
        .filter_map(|pid| {
            scene
                .placements
                .get(pid)
                .map(|p| (*pid, p.summary.title.clone()))
        })
        .collect();
    let positions = scene
        .placements
        .values()
        .filter(|p| local(&p.pid))
        .map(|p| (p.pid, p.pos.to_units()))
        .collect();
    let terrain = scene
        .spatial
        .iter()
        .filter(|(p, _)| local(p))
        .filter_map(|(p, s)| {
            if let Spatial::Terrain(t) = s {
                Some((*p, t.clone()))
            } else {
                None
            }
        })
        .collect();
    let materials = w
        .z_order
        .iter()
        .filter(|p| local(p))
        .filter_map(
            |&pid| match scene.settings.get(&(pid, MATERIAL_KEY.into())) {
                Some(Value::Pid(m)) => Some((pid, scene.materials.get(m)?.clone())),
                _ => None,
            },
        )
        .collect();
    let lights = scene
        .lights_of(ws)
        .map(|(pid, s)| (pid, s.clone()))
        .collect();
    Ok(Data {
        positions,
        version,
        workspace: ws,
        view: w.view3d,
        objects,
        walls: scene
            .placements
            .values()
            .filter(|p| local(&p.pid))
            .filter_map(|p| doorway::boundary(scene, p).map(|d| (p.pid, d)))
            .collect(),
        rooms: scene
            .rooms
            .values()
            .filter(|r| r.workspace == ws)
            .cloned()
            .collect(),
        selected: view.selected.clone(),
        terrain,
        model_sources: scene
            .placements
            .values()
            .filter(|p| local(&p.pid))
            .filter_map(|p| copies::source(scene, p).map(|id| (p.pid, id)))
            .collect(),
        model_shown: scene
            .placements
            .values()
            .filter(|p| local(&p.pid))
            .filter_map(|p| copies::shown(scene, p).map(|shown| (p.pid, shown)))
            .collect(),
        bulk: w
            .z_order
            .iter()
            .filter(|id| local(id))
            .filter_map(|id| bulk_material::get(scene, *id).map(|v| (*id, v)))
            .collect(),
        materials,
        derived: w
            .z_order
            .iter()
            .filter(|id| local(id))
            .filter_map(|id| derived_density::read(scene, *id).map(|v| (*id, v)))
            .collect(),
        effective_density: w
            .z_order
            .iter()
            .filter(|id| local(id))
            .filter_map(|id| derived_density::active(scene, *id).map(|v| (*id, v)))
            .collect(),
        lights,
    })
}

/// The entity an edit's operation writes, when it writes one this editor makes.
fn written(op: &SceneOp) -> Option<Pid> {
    Some(match op {
        SceneOp::AddPlacement(n) => n.placement.pid,
        SceneOp::SetPlacement { pid, .. }
        | SceneOp::RemovePlacement(pid)
        | SceneOp::Setting { pid, .. }
        | SceneOp::RemoveRoom(pid)
        | SceneOp::SetSpatial { pid, .. }
        | SceneOp::SetWorkspace { pid, .. } => *pid,
        SceneOp::AddRoom { room, .. } => room.pid,
        SceneOp::SetRoom(room) => room.pid,
        SceneOp::SetMaterial(spec) => spec.pid,
        _ => return None,
    })
}

/// Whether everything `ops` write reads the same in `then` (the scene the editor showed) as in
/// `now`: each entity's workspace, placement, room, material, 3D record and settings (of a
/// setting written, that setting alone). Another change in the meantime — a physics body in the
/// same workspace saving where it came to rest, the object's colour applied while its measured
/// material was on its way — does not make the edit stale.
fn untouched(then: &Scene, now: &Scene, ops: &[SceneOp]) -> bool {
    fn settings(s: &Scene, pid: Pid, only: Option<&Text>) -> Vec<(Text, Value)> {
        s.settings
            .iter()
            .filter(|((owner, key), _)| *owner == pid && only.is_none_or(|k| k == key))
            .map(|((_, key), value)| (key.clone(), value.clone()))
            .collect()
    }
    ops.iter().all(|op| {
        let only = match op {
            SceneOp::Setting { key, .. } => Some(key),
            _ => None,
        };
        written(op).is_some_and(|pid| {
            then.workspaces.get(&pid) == now.workspaces.get(&pid)
                && then.placements.get(&pid) == now.placements.get(&pid)
                && then.rooms.get(&pid) == now.rooms.get(&pid)
                && then.materials.get(&pid) == now.materials.get(&pid)
                && then.spatial.get(&pid) == now.spatial.get(&pid)
                && settings(then, pid, only) == settings(now, pid, only)
        })
    })
}

/// How many of a Castle's latest views an edit may have been made from.
pub(super) const SEEN: usize = 4;

/// Keeps `scene` at `version` as the newest view shown, dropping the oldest beyond [`SEEN`].
fn remember(views: &mut Vec<(u64, Scene)>, version: u64, scene: Scene) {
    views.retain(|(v, _)| *v != version);
    views.push((version, scene));
    if views.len() > SEEN {
        views.remove(0);
    }
}

fn check_material_selection(op: &Op, editor: Pid, selected: &BTreeSet<Pid>) -> Result<(), String> {
    use derived_density::Change;
    if let Op::DerivedDensity(id, Change::Exit(_) | Change::Adopt) = op
        && selected.iter().any(|pid| pid != id && *pid != editor)
    {
        return Err("Selection changed. Reopen the saved specimen draft to apply it.".into());
    }
    Ok(())
}

pub(super) fn handle(host: &mut Host, req: Request) {
    let result = (|| {
        if let Op::Undo(redo) = req.op {
            let told = host
                .adder
                .undo_and_tell(redo)
                .ok_or("The canvas is closed.")?;
            host.await_reply(told)?;
        }
        let (view, version, scene) = host.read()?;
        let ws = scene
            .placements
            .get(&req.editor)
            .filter(|p| matches!(&p.content,Content::Native{kind} if kind.as_ref()==ENTRY.kind))
            .ok_or("Topology placement closed.")?
            .workspace;
        if setting(&scene, ws, crate::practice::KEY).is_some()
            || crate::trash::trashed_at(&scene, ws).is_some()
        {
            return Err("Choose a local workspace.".to_owned());
        }
        check_material_selection(&req.op, req.editor, &view.selected)?;
        let wall = match req.op {
            Op::Doorway { wall, .. } => Some(wall),
            _ => None,
        };
        if let Op::DerivedDensity(id, derived_density::Change::Review { .. }) = &req.op
            && let Some(v) = req.version.filter(|v| *v != version)
            && !host
                .topology_seen
                .get(&req.editor)
                .and_then(|views| views.iter().find(|(key, _)| *key == v))
                .is_some_and(|(_, then)| {
                    derived_density::active(then, *id) == derived_density::active(&scene, *id)
                })
        {
            return Err("The base material changed. Refresh before recomputing.".into());
        }
        let ops = match req.op {
            Op::CollectVariants => {
                copies::collect(host)?;
                Vec::new()
            }
            Op::MeshCopies {
                targets,
                permille,
                rgb,
            } => copies::edit(&scene, ws, &targets, permille, rgb, &host.assets)?,
            op => edit(&scene, ws, op)?,
        };
        // Made from an older view: refused only when what it writes changed since that view (an
        // opening: when the wall's shape or opening did).
        if let Some(seen) = req.version.filter(|v| *v != version) {
            // The view it was made from: not always the newest, as a read the Castle asked for
            // (a selection made, a Refresh) may have been answered while the click was on its way.
            let fresh = host
                .topology_seen
                .get(&req.editor)
                .and_then(|views| views.iter().find(|(v, _)| *v == seen))
                .is_some_and(|(_, then)| match wall {
                    Some(wall) => doorway::unchanged(then, &scene, wall),
                    None => untouched(then, &scene, &ops),
                });
            if !fresh {
                return Err(if wall.is_some() {
                    "The wall changed. Refresh before applying this opening.".to_owned()
                } else {
                    "The scene changed. Refresh Topology before applying this edit.".to_owned()
                });
            }
        }
        let (view, version, scene) = if ops.is_empty() {
            (view, version, scene)
        } else {
            host.commit(version, ops, Vec::new(), &scene, Box::new(|| true))?;
            host.read()?
        };
        let data = model(&scene, &view, ws, version)?;
        remember(
            host.topology_seen.entry(req.editor).or_default(),
            version,
            scene,
        );
        Ok(data)
    })();
    req.poster.post(move |w| {
        if !w.rt.signal_alive(req.data.id) {
            return;
        }
        match result {
            Ok(data) => {
                w.set(req.data, Some(Arc::new(data)));
                req.status.answered(w, req.seq, None);
            }
            Err(e) => req.status.answered(w, req.seq, Some(e)),
        }
    });
}

/// The ops of `op` in workspace `ws` (Item controls' room anchors use [`Op::Proxy`] too).
pub(super) fn edit(s: &Scene, ws: Pid, op: Op) -> Result<Vec<SceneOp>, String> {
    let space = s.workspaces.get(&ws).ok_or("Unknown workspace.")?;
    let room = |id: Pid| {
        s.rooms
            .get(&id)
            .filter(|r| r.workspace == ws)
            .ok_or("Choose a room in this workspace.")
    };
    let item = |id: Pid| {
        s.placements
            .get(&id)
            .filter(|p| p.workspace == ws && setting(s, p.pid, crate::practice::KEY).is_none())
            .ok_or("Choose a placement in this workspace.")
    };
    let add = |p: Placement, settings: Vec<(Text, Value)>| {
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            area: None,
            settings,
            at: ZAt::Top,
        }))
    };
    let mut ops = Vec::new();
    match op {
        Op::Read | Op::Undo(_) => (),
        Op::Bulk(id, assignment) => {
            item(id)?;
            ops.extend(bulk_material::ops(id, assignment)?);
        }
        Op::Doorway { wall, target, .. } => return doorway::edit(s, item(wall)?, target),
        Op::CollectVariants | Op::MeshCopies { .. } => {
            return Err("Editing a model requires its source package.".into());
        }
        Op::DerivedDensity(id, change) => {
            item(id)?;
            ops.extend(derived_density::edit(s, id, change)?);
        }
        Op::View(working_plane, selection_depth) => {
            if !working_plane.is_finite() || !(1.0..=100000.).contains(&selection_depth) {
                return Err(
                    "Enter a finite creation height and selection depth from 1 to 100000.".into(),
                );
            }
            ops.push(SceneOp::SetWorkspace {
                pid: ws,
                value: WorkspaceValue::View3d(lince_scene::View3d {
                    working_plane,
                    selection_depth,
                }),
            });
        }
        Op::Room {
            id,
            name,
            at,
            rotation,
            ambient,
        } => {
            let pid = id.unwrap_or_else(Pid::generate);
            let data = Box::new(Room {
                pid,
                workspace: ws,
                name: name.as_str().into(),
                home: WorldPos::from_units(at),
                home_orient: rotation,
                ambient,
                parent: id.and_then(|i| s.rooms.get(&i)).and_then(|r| r.parent),
            });
            if let Some(id) = id {
                let previous = room(id)?;
                let old = glam::DQuat::from_array(previous.home_orient.map(f64::from));
                let turn = glam::DQuat::from_array(rotation.map(f64::from)) * old.inverse();
                let origin = glam::DVec3::from_array(previous.home.to_units());
                for p in s
                    .placements
                    .values()
                    .filter(|p| p.room.is_some_and(|m| m.room == id))
                {
                    let position = glam::DVec3::from_array(at)
                        + turn * (glam::DVec3::from_array(p.pos.to_units()) - origin);
                    let orient = turn
                        * glam::DQuat::from_array(
                            p.orientation
                                .unwrap_or(lince_scene::IDENTITY)
                                .map(f64::from),
                        );
                    ops.push(SceneOp::SetPlacement {
                        pid: p.pid,
                        value: P::Pos(WorldPos::from_units(position.to_array())),
                    });
                    ops.push(SceneOp::SetPlacement {
                        pid: p.pid,
                        value: P::Orientation(Some(orient.to_array().map(|a| a as f32))),
                    });
                }
                ops.push(SceneOp::SetRoom(data));
                if s.placements.contains_key(&pid) {
                    ops.push(SceneOp::SetPlacement {
                        pid,
                        value: P::Pos(WorldPos::from_units(at)),
                    });
                    ops.push(SceneOp::SetPlacement {
                        pid,
                        value: P::Orientation(Some(rotation)),
                    });
                }
            } else {
                let mut p = Placement::new(
                    pid,
                    ws,
                    Content::Empty,
                    WorldPos::from_units(at),
                    [480., 320.],
                );
                p.summary.title = name.as_str().into();
                p.orientation = Some(rotation);
                ops.push(SceneOp::AddRoom {
                    room: data,
                    settings: vec![],
                });
                // Beneath the elements already there: a room holds them, and on top its card took
                // the pointer from whatever stood at its home (the Topology Castle placed at the
                // centre of a new workspace, whose controls then answered no click).
                ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement: p,
                    area: None,
                    settings: vec![],
                    at: ZAt::Bottom,
                })));
            }
            let meta = api::room::Room {
                name,
                home: api::Pose {
                    position: snapshot::axis(at),
                    rotation: snapshot::rotation(rotation.map(f64::from)),
                },
                ambient_enabled: ambient[3] > 0.,
            };
            if !meta.valid() {
                return Err("Use a room name and a finite, normalized pose.".into());
            }
            let mut m: api::Metadata = setting(s, pid, METADATA)
                .and_then(|t| serde_json::from_str(t).ok())
                .unwrap_or_default();
            m.room = Some(meta);
            ops.push(SceneOp::Setting {
                pid,
                key: METADATA.into(),
                value: Some(Value::Text(
                    serde_json::to_string(&m).map_err(|e| e.to_string())?.into(),
                )),
            });
        }
        Op::Member {
            room: id,
            item: pid,
            role,
        } => {
            let p = item(pid)?;
            if s.rooms.contains_key(&pid) || p.pin.is_some() {
                return Err("Choose an unpinned object for room membership.".into());
            }
            let r = id.map(room).transpose()?;
            ops.push(SceneOp::SetPlacement {
                pid,
                value: P::Room(r.map(|r| RoomMember { room: r.pid, role })),
            });
        }
        Op::Proxy { room: id, role } => {
            let r = room(id)?;
            let (name, size, depth, offset) = match role {
                RoomRole::Floor => ("Floor", [800., 600.], 12., [0., 0., -6.]),
                RoomRole::Wall => ("Wall", [800., 16.], 260., [0., -300., 130.]),
                RoomRole::Desk => ("Desk", [180., 90.], 72., [0., 0., 36.]),
                RoomRole::Computer => ("Computer", [60., 45.], 40., [0., 0., 94.]),
                RoomRole::Content => return Err("Choose a room proxy.".into()),
            };
            let orient = glam::DQuat::from_array(r.home_orient.map(f64::from));
            let pos = glam::DVec3::from_array(r.home.to_units())
                + orient * glam::DVec3::from_array(offset);
            let mut p = Placement::new(
                Pid::generate(),
                ws,
                Content::Native {
                    kind: crate::sands::SQUARE.into(),
                },
                WorldPos::from_units(pos.to_array()),
                size,
            );
            p.summary.title = name.into();
            p.depth = depth;
            p.orientation = Some(r.home_orient);
            p.room = Some(RoomMember { room: id, role });
            ops.push(add(
                p,
                vec![(crate::sands::key::NAME.into(), Value::Text(name.into()))],
            ));
        }
        Op::Record { room: id, uid, at } => {
            let r = room(id)?;
            if !nucleus::valid_uid(&uid, "r") {
                return Err("Choose a stable Record UID.".into());
            }
            let offset =
                glam::DQuat::from_array(r.home_orient.map(f64::from)) * glam::DVec3::from_array(at);
            let position = glam::DVec3::from_array(r.home.to_units()) + offset;
            let mut p = Placement::new(
                Pid::generate(),
                ws,
                Content::Native {
                    kind: crate::records::CASTLE.into(),
                },
                WorldPos::from_units(position.to_array()),
                [440., 320.],
            );
            p.summary.title = uid.as_str().into();
            p.orientation = Some(r.home_orient);
            p.room = Some(RoomMember {
                room: id,
                role: RoomRole::Content,
            });
            ops.push(add(p, vec![("record.uid".into(), Value::Text(uid.into()))]));
        }
        Op::Material {
            item: pid,
            mut spec,
        } => {
            item(pid)?;
            spec.workspace = ws;
            if let Some(why) = spec.invalid() {
                return Err(why.into());
            }
            let current = s.settings.get(&(pid, MATERIAL_KEY.into())).and_then(|v| {
                if let Value::Pid(id) = v {
                    Some(*id)
                } else {
                    None
                }
            });
            spec.pid = current
                .filter(|id| {
                    s.settings.iter().all(|((other, k), v)| {
                        *other == pid || k.as_ref() != MATERIAL_KEY || v != &Value::Pid(*id)
                    })
                })
                .unwrap_or_else(Pid::generate);
            let material = spec.pid;
            ops.push(SceneOp::SetMaterial(Box::new(spec)));
            ops.push(SceneOp::Setting {
                pid,
                key: MATERIAL_KEY.into(),
                value: Some(Value::Pid(material)),
            });
        }
        Op::Light { id, spec, at } => {
            if let Some(why) = spec.invalid() {
                return Err(why.into());
            }
            let pid = id.unwrap_or_else(Pid::generate);
            let pos = WorldPos::from_units(at);
            if id.is_some() {
                if !matches!(item(pid)?.content, Content::Light) {
                    return Err("Choose a light.".into());
                }
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: P::Pos(pos),
                });
            } else {
                let mut p = Placement::new(pid, ws, Content::Light, pos, [36., 36.]);
                p.summary.title = "Light".into();
                ops.push(add(p, vec![]));
            }
            ops.push(SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(Spatial::Light(spec))),
            });
        }
        Op::Terrain {
            id,
            effect,
            center: at,
        } => {
            effect.compile()?;
            let pid = id.unwrap_or_else(Pid::generate);
            let pos = WorldPos::from_units([at[0], at[1], space.view3d.working_plane]);
            if id.is_some() {
                item(pid)?;
                if !matches!(s.spatial.get(&pid), Some(Spatial::Terrain(_))) {
                    return Err("Choose a terrain effect.".into());
                }
                ops.push(SceneOp::SetPlacement {
                    pid,
                    value: P::Pos(pos),
                });
            } else {
                let mut p = Placement::new(
                    pid,
                    ws,
                    Content::Native {
                        kind: TERRAIN_KIND.into(),
                    },
                    pos,
                    effect.extent.map(|n| n as f32 * 2.),
                );
                p.summary.title = effect.name.as_str().into();
                ops.push(add(p, vec![]));
            }
            let preset = match effect.preset {
                Preset::Hill => TerrainPreset::Hill,
                Preset::Valley => TerrainPreset::Valley,
                Preset::Slope => TerrainPreset::Slope,
                Preset::Ring => TerrainPreset::Ring,
                Preset::Formula => TerrainPreset::Formula(effect.formula.into()),
            };
            let spec = TerrainEffectSpec {
                name: effect.name.into(),
                enabled: effect.enabled,
                preset,
                amplitude: effect.amplitude,
                radii: effect.extent,
                rotation: effect.rotation,
                falloff: effect.falloff,
            };
            ops.push(SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(Spatial::Terrain(spec))),
            });
        }
        Op::DeleteTerrain(pid) => {
            item(pid)?;
            if !matches!(s.spatial.get(&pid), Some(Spatial::Terrain(_))) {
                return Err("Choose a terrain effect.".into());
            }
            ops.push(SceneOp::RemovePlacement(pid));
        }
    }
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_room_goes_beneath_the_elements_already_there() {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.workspaces
            .insert(ws, lince_scene::Workspace::new(ws, "Workspace 1", 0));
        let castle = Pid::generate();
        let p = Placement::new(
            castle,
            ws,
            Content::Native {
                kind: ENTRY.kind.into(),
            },
            WorldPos::ORIGIN,
            [720., 760.],
        );
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            area: None,
            settings: vec![],
            at: ZAt::Top,
        })))
        .expect("the castle");
        let ops = edit(
            &s,
            ws,
            Op::Room {
                id: None,
                name: "Room".into(),
                at: [0.; 3],
                rotation: lince_scene::IDENTITY,
                ambient: [1.; 4],
            },
        )
        .expect("a room");
        for op in &ops {
            s.apply(op).expect("valid scene operation");
        }
        let room = *s.rooms.keys().next().expect("the room");
        let order = &s.workspaces[&ws].z_order;
        assert_eq!(order.first(), Some(&room), "the room's card at the bottom");
        assert_eq!(order.last(), Some(&castle), "the castle still on top");
    }

    #[test]
    fn a_view_answered_after_a_click_left_still_finds_the_view_it_was_made_from() {
        let mut views = Vec::new();
        for version in 1..=6 {
            remember(&mut views, version, Scene::new());
        }
        let kept: Vec<u64> = views.iter().map(|(v, _)| *v).collect();
        assert_eq!(kept, [3, 4, 5, 6], "the newest four, oldest first");
        // A click made from view 5 while view 6 was being answered: 5 is still there.
        assert!(views.iter().any(|(v, _)| *v == 5));
        remember(&mut views, 6, Scene::new());
        assert_eq!(views.len(), SEEN, "a view read again is not kept twice");
    }

    #[test]
    fn an_edit_from_an_older_view_is_stale_only_when_what_it_writes_changed() {
        let mut then = Scene::new();
        let ws = Pid::generate();
        then.workspaces
            .insert(ws, lince_scene::Workspace::new(ws, "Showoff", 0));
        let [body, wall] = [Pid::generate(), Pid::generate()];
        for pid in [body, wall] {
            then.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: Placement::new(pid, ws, Content::Empty, WorldPos::ORIGIN, [80., 80.]),
                area: None,
                settings: vec![],
                at: ZAt::Top,
            })))
            .expect("a placement");
        }
        let edit = [SceneOp::SetPlacement {
            pid: wall,
            value: P::Pos(WorldPos::from_units([1., 0., 0.])),
        }];
        // A physics body saved where it came to rest: the wall's edit still applies.
        let mut now = then.clone();
        now.apply(&SceneOp::SetPlacement {
            pid: body,
            value: P::Pos(WorldPos::from_units([0., 3., 0.])),
        })
        .expect("the body moved");
        assert!(untouched(&then, &now, &edit));
        // The wall itself changed meanwhile: stale.
        now.apply(&SceneOp::Setting {
            pid: wall,
            key: "note".into(),
            value: Some(Value::Int(1)),
        })
        .expect("the wall changed");
        assert!(!untouched(&then, &now, &edit));
    }

    /// A workspace in `s` holding one plain placement: (workspace, placement).
    fn rod(s: &mut Scene) -> (Pid, Pid) {
        let [ws, rod] = [Pid::generate(), Pid::generate()];
        s.workspaces
            .insert(ws, lince_scene::Workspace::new(ws, "Workspace 1", 0));
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: Placement::new(rod, ws, Content::Empty, WorldPos::ORIGIN, [80., 80.]),
            area: None,
            settings: vec![],
            at: ZAt::Top,
        })))
        .expect("the rod");
        (ws, rod)
    }

    /// `op` committed to `s`, as the worker commits it.
    fn commit(s: &mut Scene, ws: Pid, op: Op) {
        for op in edit(s, ws, op).expect("an edit") {
            s.apply(&op).expect("valid scene operation");
        }
    }

    fn occupancy(occupancy: &str) -> derived_density::Change {
        let v = derived_density::Variant::default();
        derived_density::Change::Edit {
            site: v.site,
            occupancy: occupancy.into(),
            cell: v.cell,
            material: v.material,
            conditions: v.conditions,
        }
    }

    #[test]
    fn only_the_current_density_review_can_replace_the_selected_material() {
        use derived_density::{Change, State, active, read};
        let mut s = Scene::new();
        let (ws, id) = rod(&mut s);
        let editor = Pid::generate();
        let change = |c| Op::DerivedDensity(id, c);
        let review = |generation, value| {
            change(Change::Review {
                generation,
                draft: Box::new(occupancy(value)),
            })
        };
        let first = Pid::generate();
        commit(&mut s, ws, review(first, "0.5"));
        commit(&mut s, ws, change(Change::Exit(first)));
        let previous = active(&s, id).unwrap();
        assert!((previous.kg_m3 - 268.43955).abs() < 0.00001);

        commit(&mut s, ws, change(occupancy("0.25")));
        assert!(matches!(read(&s, id).unwrap().state, State::Pending));
        assert!(edit(&s, ws, change(Change::Adopt)).is_err());
        let invalid = Pid::generate();
        commit(&mut s, ws, review(invalid, "invalid"));
        assert!(matches!(read(&s, id).unwrap().state, State::Invalid(_)));
        assert!(edit(&s, ws, change(Change::Exit(invalid))).is_err());
        let cancelled = Pid::generate();
        commit(&mut s, ws, review(cancelled, "0.25"));
        commit(&mut s, ws, change(Change::Discard));
        assert!(read(&s, id).is_none());
        assert!(edit(&s, ws, change(Change::Exit(cancelled))).is_err());
        let old = Pid::generate();
        let current = Pid::generate();
        commit(&mut s, ws, review(old, "0.75"));
        commit(&mut s, ws, review(current, "0.25"));
        assert!(edit(&s, ws, change(Change::Exit(old))).is_err());
        for op in [change(Change::Exit(current)), change(Change::Adopt)] {
            assert!(check_material_selection(&op, editor, &BTreeSet::from([editor, id])).is_ok());
            assert!(
                check_material_selection(&op, editor, &BTreeSet::from([Pid::generate()])).is_err()
            );
        }
        assert_eq!(active(&s, id).as_ref(), Some(&previous));

        let mut changed = s.clone();
        commit(
            &mut changed,
            ws,
            Op::Bulk(id, bulk_material::fixture(false)),
        );
        let replacement = active(&changed, id);
        assert!(edit(&changed, ws, change(Change::Exit(current))).is_err());
        assert_eq!(active(&changed, id), replacement);

        let ready = read(&s, id).unwrap();
        let mut undo = lince_scene::UndoHistory::new();
        let mut redo = lince_scene::UndoHistory::new();
        for op in edit(&s, ws, change(Change::Exit(current))).unwrap() {
            undo.apply(&mut s, 136, &op).unwrap();
        }
        let accepted = active(&s, id).unwrap();
        assert!((accepted.kg_m3 - 191.74254).abs() < 0.00001);
        let receipt = undo.undo_into(&mut s, &mut redo).unwrap();
        assert!(receipt.conflicts.is_empty());
        assert_eq!(receipt.applied.len(), 2);
        assert_eq!(active(&s, id), Some(previous));
        assert_eq!(read(&s, id), Some(ready));
        assert!(redo.undo(&mut s).unwrap().conflicts.is_empty());
        assert_eq!(active(&s, id), Some(accepted));
        assert!(matches!(read(&s, id).unwrap().state, State::Applied(_)));
    }

    // Case 029 in CI run 48165516228: the new wall's placement was saved again after the view the
    // opening was shaped on, and the commit was refused as "The wall changed" although its shape
    // and opening had not.
    #[test]
    fn an_opening_is_stale_only_when_the_wall_s_shape_or_opening_changed() {
        let mut then = Scene::new();
        let ws = Pid::generate();
        then.workspaces
            .insert(ws, lince_scene::Workspace::new(ws, "showoff", 0));
        commit(
            &mut then,
            ws,
            Op::Room {
                id: None,
                name: "Studio".into(),
                at: [0.; 3],
                rotation: lince_scene::IDENTITY,
                ambient: [1.; 4],
            },
        );
        let room = *then.rooms.keys().next().expect("the room");
        commit(
            &mut then,
            ws,
            Op::Proxy {
                room,
                role: RoomRole::Wall,
            },
        );
        let wall = then
            .placements
            .values()
            .find(|p| p.room.is_some_and(|m| m.role == RoomRole::Wall))
            .expect("the wall")
            .pid;
        let opening = nucleus::canvas::room::opening::Opening {
            left: 160.,
            right: 640.,
            lintel: 234.,
        };
        // An Area moved the wall: the opening still applies, from where the wall stands now.
        let mut now = then.clone();
        now.apply(&SceneOp::SetPlacement {
            pid: wall,
            value: P::Pos(WorldPos::from_units([40., -260., 130.])),
        })
        .expect("the wall moved");
        assert!(doorway::unchanged(&then, &now, wall));
        let ops = edit(
            &now,
            ws,
            Op::Doorway {
                wall,
                target: opening,
            },
        )
        .expect("an opening");
        assert!(!ops.is_empty());
        // Another opening was committed meanwhile: stale.
        commit(
            &mut now,
            ws,
            Op::Doorway {
                wall,
                target: opening,
            },
        );
        assert!(!doorway::unchanged(&then, &now, wall));
        // Gone: stale.
        let mut gone = then.clone();
        gone.apply(&SceneOp::RemovePlacement(wall))
            .expect("the wall removed");
        assert!(!doorway::unchanged(&then, &gone, wall));
    }

    #[test]
    fn an_answer_on_its_way_never_clears_a_refusal_made_after_its_request_left() {
        let mut t = Told::default();
        // A Save leaves; a press refused while it is on its way says so at once.
        let save = t.send();
        t.say();
        assert!(!t.clears(save), "the Save's answer keeps the refusal");
        // A request made once the refusal was seen clears it when answered without one.
        let next = t.send();
        assert!(t.clears(next));
        assert!(t.clears(next), "an empty line stays empty");
        // A refusal answered while the next request was already on its way stays too…
        let (_refused, queued) = (t.send(), t.send());
        t.say();
        assert!(!t.clears(queued));
        // …until a request made after it is answered.
        let later = t.send();
        assert!(t.clears(later));
    }

    #[test]
    fn an_edit_carries_the_view_it_was_made_from_and_a_read_or_undo_none() {
        assert_eq!(made_from(&Op::Read, Some(7)), None);
        assert_eq!(made_from(&Op::Undo(false), Some(7)), None);
        assert_eq!(made_from(&Op::Undo(true), Some(7)), None);
        assert_eq!(made_from(&Op::View(0., 1000.), Some(7)), Some(7));
    }

    // An edit pressed while another is on its way is queued behind it, not refused (the refusal's
    // message was overwritten by the answer in flight, so the press vanished: case 136's flake).
    // The worker judges it against the scene as the edit before it left it.
    #[test]
    fn an_apply_queued_behind_its_save_is_judged_on_the_saved_draft() {
        use derived_density::Change;
        let mut s = Scene::new();
        let (ws, rod) = rod(&mut s);
        commit(&mut s, ws, Op::DerivedDensity(rod, occupancy("0.25")));
        assert_eq!(
            edit(&s, ws, Op::DerivedDensity(rod, Change::Adopt)).err(),
            Some("candidate is pending, invalid or already applied".to_owned())
        );
    }

    #[test]
    fn an_apply_queued_behind_a_recompute_from_the_view_before_it_is_stale() {
        use derived_density::Change;
        let mut then = Scene::new();
        let (ws, rod) = rod(&mut then);
        commit(&mut then, ws, Op::DerivedDensity(rod, occupancy("0.5")));
        commit(&mut then, ws, Op::DerivedDensity(rod, Change::Evaluate));
        // The rod's material changed after the evaluation: the candidate shown must be recomputed.
        commit(&mut then, ws, Op::Bulk(rod, bulk_material::fixture(false)));
        assert_eq!(
            edit(&then, ws, Op::DerivedDensity(rod, Change::Adopt)).err(),
            Some("material changed after evaluation; recompute to review the new base".to_owned())
        );
        // Recompute, and Apply pressed before its answer showed: made from the view before it.
        let mut now = then.clone();
        commit(&mut now, ws, Op::DerivedDensity(rod, Change::Evaluate));
        let adopt = edit(&now, ws, Op::DerivedDensity(rod, Change::Adopt)).expect("ready");
        assert!(
            !untouched(&then, &now, &adopt),
            "the candidate it was pressed on is not the one it would apply"
        );
        // Pressed once the recomputed candidate showed: it applies.
        assert!(untouched(&now, &now, &adopt));
    }

    // Case 124 in CI run 48358520724 (attempt 1), line 30: "Assign measured steel", pressed while
    // the object's "Apply material" was still on its way, carried the view before the colour and
    // was refused as "The scene changed": the colour, another setting of the same object, counted
    // as a change to what the measured material writes.
    #[test]
    fn a_measured_material_queued_behind_the_object_s_colour_still_applies() {
        let mut then = Scene::new();
        let (ws, rod) = rod(&mut then);
        let colour = |rgba| Op::Material {
            item: rod,
            spec: MaterialSpec {
                colour: rgba,
                ..MaterialSpec::new(Pid::NIL, ws)
            },
        };
        let mut now = then.clone();
        commit(&mut now, ws, colour([0.8, 0.2, 0.1, 1.]));
        let steel = edit(&now, ws, Op::Bulk(rod, bulk_material::fixture(false))).expect("steel");
        assert!(
            untouched(&then, &now, &steel),
            "the colour is not the material"
        );
        // A colour queued behind the measured material applies too.
        let mut later = now.clone();
        commit(&mut later, ws, Op::Bulk(rod, bulk_material::fixture(false)));
        let green = edit(&later, ws, colour([0.2, 0.6, 0.3, 1.])).expect("green");
        assert!(
            untouched(&now, &later, &green),
            "the material is not the colour"
        );
        // What it writes changed since the view it was made from: still stale.
        let wood = edit(&later, ws, Op::Bulk(rod, bulk_material::fixture(true))).expect("wood");
        assert!(
            !untouched(&now, &later, &wood),
            "the measured material changed"
        );
    }
}
