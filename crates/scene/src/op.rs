//! Operations on the saved scene, how they apply, and their inverses.
//!
//! Every change to persisted scene state is one small [`SceneOp`] (`02f` §15). Applying an op to
//! a [`Scene`] returns its inverse: the ops that undo it, each guarded by the state the forward op
//! left behind, so an undo can compare before it applies and report a conflict instead of
//! overwriting a later change (R20).

use std::collections::BTreeSet;
use std::fmt;

use crate::model::*;
use crate::pid::Pid;

/// The undo group of a user action; 0 = not undoable.
pub type UndoGroup = u64;

/// Where a placement goes in its workspace's stacking order.
#[derive(Clone, Debug, PartialEq)]
pub enum ZAt {
    Top,
    Bottom,
    /// Directly above the given member.
    Above(Pid),
}

impl ZAt {
    fn above(below: Option<Pid>) -> ZAt {
        match below {
            Some(pid) => ZAt::Above(pid),
            None => ZAt::Bottom,
        }
    }
}

/// A workspace to add, with the settings it owns.
#[derive(Clone, Debug, PartialEq)]
pub struct NewWorkspace {
    pub workspace: Workspace,
    pub settings: Vec<(Text, Value)>,
}

/// A placement to add: where it goes in the stacking order, its Area record when its content is
/// an Area, and the settings it owns.
#[derive(Clone, Debug, PartialEq)]
pub struct NewPlacement {
    pub placement: Placement,
    pub at: ZAt,
    pub area: Option<Area>,
    pub settings: Vec<(Text, Value)>,
}

/// One field of a placement and its value.
#[derive(Clone, Debug, PartialEq)]
pub enum PlacementValue {
    Pos(WorldPos),
    Natural([f32; 2]),
    Depth(f32),
    Orientation(Option<Quat>),
    Pin(Option<Pin>),
    Flags(PlacementFlags),
    Group(Option<Pid>),
    Room(Option<RoomMember>),
    Content(Content),
    Summary(Summary),
    Visibility(Visibility),
    Layer(u8),
}

impl PlacementValue {
    /// The current value of the same field of `p`.
    fn read(&self, p: &Placement) -> PlacementValue {
        match self {
            PlacementValue::Pos(_) => PlacementValue::Pos(p.pos),
            PlacementValue::Natural(_) => PlacementValue::Natural(p.natural),
            PlacementValue::Depth(_) => PlacementValue::Depth(p.depth),
            PlacementValue::Orientation(_) => PlacementValue::Orientation(p.orientation),
            PlacementValue::Pin(_) => PlacementValue::Pin(p.pin),
            PlacementValue::Flags(_) => PlacementValue::Flags(p.flags),
            PlacementValue::Group(_) => PlacementValue::Group(p.group),
            PlacementValue::Room(_) => PlacementValue::Room(p.room),
            PlacementValue::Content(_) => PlacementValue::Content(p.content.clone()),
            PlacementValue::Summary(_) => PlacementValue::Summary(p.summary.clone()),
            PlacementValue::Visibility(_) => PlacementValue::Visibility(p.visibility),
            PlacementValue::Layer(_) => PlacementValue::Layer(p.layer),
        }
    }

    fn write(&self, p: &mut Placement) {
        match self {
            PlacementValue::Pos(v) => p.pos = *v,
            PlacementValue::Natural(v) => p.natural = *v,
            PlacementValue::Depth(v) => p.depth = *v,
            PlacementValue::Orientation(v) => p.orientation = *v,
            PlacementValue::Pin(v) => p.pin = *v,
            PlacementValue::Flags(v) => p.flags = *v,
            PlacementValue::Group(v) => p.group = *v,
            PlacementValue::Room(v) => p.room = *v,
            PlacementValue::Content(v) => p.content = v.clone(),
            PlacementValue::Summary(v) => p.summary = v.clone(),
            PlacementValue::Visibility(v) => p.visibility = *v,
            PlacementValue::Layer(v) => p.layer = *v,
        }
    }

    fn matches(&self, p: &Placement) -> bool {
        self.read(p) == *self
    }
}

/// One field of a workspace and its value.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceValue {
    Name(Text),
    Order(i32),
    Cameras(Cameras),
    Arrangement(Box<Arrangement>),
    View3d(View3d),
    Physics(bool),
}

impl WorkspaceValue {
    fn read(&self, w: &Workspace) -> WorkspaceValue {
        match self {
            WorkspaceValue::Name(_) => WorkspaceValue::Name(w.name.clone()),
            WorkspaceValue::Order(_) => WorkspaceValue::Order(w.order),
            WorkspaceValue::Cameras(_) => WorkspaceValue::Cameras(w.cameras),
            WorkspaceValue::Arrangement(_) => {
                WorkspaceValue::Arrangement(Box::new(w.arrangement.clone()))
            }
            WorkspaceValue::View3d(_) => WorkspaceValue::View3d(w.view3d),
            WorkspaceValue::Physics(_) => WorkspaceValue::Physics(w.physics),
        }
    }

    fn write(&self, w: &mut Workspace) {
        match self {
            WorkspaceValue::Name(v) => w.name = v.clone(),
            WorkspaceValue::Order(v) => w.order = *v,
            WorkspaceValue::Cameras(v) => w.cameras = *v,
            WorkspaceValue::Arrangement(v) => w.arrangement = (**v).clone(),
            WorkspaceValue::View3d(v) => w.view3d = *v,
            WorkspaceValue::Physics(v) => w.physics = *v,
        }
    }

    fn matches(&self, w: &Workspace) -> bool {
        match self {
            WorkspaceValue::Arrangement(v) => **v == w.arrangement,
            other => other.read(w) == *other,
        }
    }
}

/// A change to the saved scene.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneOp {
    AddWorkspace(Box<NewWorkspace>),
    /// Removes an empty workspace (no placements, no rooms) and the settings it owns.
    RemoveWorkspace(Pid),
    SetWorkspace {
        pid: Pid,
        value: WorkspaceValue,
    },
    AddPlacement(Box<NewPlacement>),
    /// Removes a placement, its Area record and the settings it owns.
    RemovePlacement(Pid),
    SetPlacement {
        pid: Pid,
        value: PlacementValue,
    },
    /// Puts a placement into `workspace` at `at` in its stacking order; the same workspace
    /// restacks it.
    Stack {
        pid: Pid,
        workspace: Pid,
        at: ZAt,
    },
    /// Replaces the Area record of a placement whose content is an Area.
    SetArea(Box<Area>),
    AddGroup {
        group: Box<Group>,
        settings: Vec<(Text, Value)>,
    },
    /// Removes a group no placement or group refers to.
    RemoveGroup(Pid),
    SetGroup(Box<Group>),
    AddRoom {
        room: Box<Room>,
        settings: Vec<(Text, Value)>,
    },
    /// Removes a room no placement or room refers to.
    RemoveRoom(Pid),
    SetRoom(Box<Room>),
    /// Sets or clears what an output shows.
    SetOutput {
        key: Text,
        output: Option<Box<Output>>,
    },
    /// Sets or clears one setting.
    Setting {
        pid: Pid,
        key: Text,
        value: Option<Value>,
    },
    /// Adds or replaces a workspace's material (J-24).
    SetMaterial(Box<crate::spatial::MaterialSpec>),
    /// Removes a material.
    RemoveMaterial(Pid),
    /// Sets or clears a placement's 3D record (a light's, a terrain effect's, a model's).
    SetSpatial {
        pid: Pid,
        spatial: Option<Box<crate::spatial::Spatial>>,
    },
    /// Sets or clears a workspace's lighting beside its lights.
    SetLighting {
        workspace: Pid,
        lighting: Option<crate::spatial::Lighting>,
    },
}

impl SceneOp {
    /// Ops with the same key replace each other in the journal queue: only the newest is kept
    /// (`05n` §2, "camera positions: newest per workspace"; summaries likewise).
    pub fn coalesce_key(&self) -> Option<(u8, Pid)> {
        match self {
            SceneOp::SetWorkspace {
                pid,
                value: WorkspaceValue::Cameras(_),
            } => Some((1, *pid)),
            SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Summary(_),
            } => Some((2, *pid)),
            _ => None,
        }
    }

    /// Bytes this op holds, roughly: what an undo receipt costs.
    pub fn weight(&self) -> usize {
        fn settings(list: &[(Text, Value)]) -> usize {
            list.iter().map(|(k, v)| k.len() + v.weight()).sum()
        }
        fn content(c: &Content) -> usize {
            match c {
                Content::Native { kind } => kind.len(),
                Content::Record { record, .. } => record.len() + 16,
                Content::Member { record, .. } => record.len() + 24,
                Content::Program { app_id, command } => {
                    app_id.len() + command.as_ref().map_or(0, |c| c.len())
                }
                Content::Model { source } | Content::Splat { source } => source.len(),
                _ => 0,
            }
        }
        fn shape(s: &Shape) -> usize {
            match s {
                Shape::Polygon(p) | Shape::Freehand(p) => p.len() * 8,
                _ => 0,
            }
        }
        fn arrangement(a: &Arrangement) -> usize {
            96 + a
                .columns
                .iter()
                .map(|c| {
                    16 + c
                        .tiles
                        .iter()
                        .map(|t| 16 + t.members.len() * 16)
                        .sum::<usize>()
                })
                .sum::<usize>()
        }
        48 + match self {
            SceneOp::AddWorkspace(nw) => {
                256 + nw.workspace.name.len()
                    + nw.workspace.z_order.len() * 16
                    + arrangement(&nw.workspace.arrangement)
                    + settings(&nw.settings)
            }
            SceneOp::AddPlacement(np) => {
                200 + np.placement.summary.title.len()
                    + content(&np.placement.content)
                    + np.area.as_ref().map_or(0, |a| 64 + shape(&a.shape))
                    + settings(&np.settings)
            }
            SceneOp::SetWorkspace {
                value: WorkspaceValue::Arrangement(a),
                ..
            } => arrangement(a),
            SceneOp::SetWorkspace {
                value: WorkspaceValue::Name(n),
                ..
            } => n.len(),
            SceneOp::SetPlacement {
                value: PlacementValue::Content(c),
                ..
            } => content(c),
            SceneOp::SetPlacement {
                value: PlacementValue::Summary(s),
                ..
            } => s.title.len(),
            SceneOp::SetArea(a) => 64 + shape(&a.shape),
            SceneOp::AddGroup {
                group,
                settings: list,
            } => 64 + group.name.as_ref().map_or(0, |n| n.len()) + settings(list),
            SceneOp::SetGroup(group) => 64 + group.name.as_ref().map_or(0, |n| n.len()),
            SceneOp::AddRoom {
                room,
                settings: list,
            } => 128 + room.name.len() + settings(list),
            SceneOp::SetRoom(room) => 128 + room.name.len(),
            SceneOp::SetOutput { key, output } => {
                key.len() + output.as_ref().map_or(0, |o| 32 + o.history.len() * 16)
            }
            SceneOp::Setting { key, value, .. } => {
                key.len() + value.as_ref().map_or(0, Value::weight)
            }
            SceneOp::SetMaterial(_) => 96,
            SceneOp::SetSpatial { spatial, .. } => 16 + spatial.as_ref().map_or(0, |s| s.weight()),
            _ => 48,
        }
    }

    /// The entity whose existence this op creates or ends, if any: coalescing never crosses it.
    pub fn lifetime_of(&self) -> Option<Pid> {
        match self {
            SceneOp::AddWorkspace(nw) => Some(nw.workspace.pid),
            SceneOp::AddPlacement(np) => Some(np.placement.pid),
            SceneOp::RemoveWorkspace(pid) | SceneOp::RemovePlacement(pid) => Some(*pid),
            _ => None,
        }
    }
}

/// An entity of the scene, by kind and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    Workspace(Pid),
    Placement(Pid),
    Group(Pid),
    Room(Pid),
}

/// A state an inverse op expects to find before it applies.
#[derive(Clone, Debug, PartialEq)]
pub enum Expect {
    Nothing,
    Exists(Entity),
    Absent(Entity),
    Placement {
        pid: Pid,
        value: PlacementValue,
    },
    Stacked {
        pid: Pid,
        workspace: Pid,
        below: Option<Pid>,
    },
    Workspace {
        pid: Pid,
        value: WorkspaceValue,
    },
    Area(Box<Area>),
    Group(Box<Group>),
    Room(Box<Room>),
    Output {
        key: Text,
        output: Option<Box<Output>>,
    },
    Setting {
        pid: Pid,
        key: Text,
        value: Option<Value>,
    },
    Material {
        pid: Pid,
        material: Option<Box<crate::spatial::MaterialSpec>>,
    },
    Spatial {
        pid: Pid,
        spatial: Option<Box<crate::spatial::Spatial>>,
    },
    Lighting {
        workspace: Pid,
        lighting: Option<crate::spatial::Lighting>,
    },
}

/// An op with the state it expects.
#[derive(Clone, Debug, PartialEq)]
pub struct Guarded {
    pub op: SceneOp,
    pub expect: Expect,
}

/// Why an op could not apply. The scene is unchanged when an op fails.
#[derive(Clone, Debug, PartialEq)]
pub enum ApplyError {
    Exists(Entity),
    Missing(Entity),
    /// The entity is still referred to (members, children, rooms).
    InUse(Entity),
    /// The placement's content is not an Area, or an Area record does not match its placement.
    NotArea(Pid),
    /// A stacking position names something that is not a member of the workspace.
    BadStack(Pid),
    /// A value is out of range or not finite.
    Invalid(&'static str),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::Exists(e) => write!(f, "{e:?} already exists"),
            ApplyError::Missing(e) => write!(f, "{e:?} does not exist"),
            ApplyError::InUse(e) => write!(f, "{e:?} is still in use"),
            ApplyError::NotArea(p) => write!(f, "placement {p} is not an Area"),
            ApplyError::BadStack(p) => write!(f, "{p} is not in that stacking order"),
            ApplyError::Invalid(why) => write!(f, "invalid value: {why}"),
        }
    }
}

impl std::error::Error for ApplyError {}

/// A user action or a system change: ops that are saved, and recovered, all or none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    /// The undo group these ops belong to; 0 = not undoable.
    pub group: UndoGroup,
    pub ops: Vec<SceneOp>,
}

impl Batch {
    /// One op, not undoable.
    pub fn one(op: SceneOp) -> Batch {
        Batch {
            group: 0,
            ops: vec![op],
        }
    }
}

/// A look at the saved scene, run on the thread that keeps it ([`BatchSink::query`]): it takes
/// only what it needs and sends that on.
pub type Query = Box<dyn FnOnce(&Scene) + Send>;

/// Where saved-scene changes go. The journal's sender implements it; the Stage holds one and
/// never names the journal (I1).
pub trait BatchSink: Send {
    /// Hands a batch over. Never blocks: when the queue is full the batch waits with the sink and
    /// goes first next time.
    fn push(&mut self, batch: Batch);
    /// Moves batches that waited for room; call once per turn. True when none waits any more.
    fn pump(&mut self) -> bool;
    /// A copy of the saved scene as the sink's store holds it once it has what this sink handed
    /// over, made off the caller's thread, for a check that needs the whole scene (J-25's
    /// `Scene::can_move`); `None` for a sink that keeps no scene.
    fn read_scene(&mut self) -> Option<std::sync::mpsc::Receiver<Scene>> {
        None
    }
    /// Runs `query` on the saved scene as the sink's store holds it once it has what this sink
    /// handed over, on the store's thread: the query takes the few rows it needs, and no copy of
    /// the scene is made (stage 005c). False, `query` dropped unrun, for a sink that keeps no
    /// scene.
    fn query(&mut self, query: Query) -> bool {
        let _ = query;
        false
    }
    /// How many copies of the whole saved scene the sink's store has made for this sink's own
    /// requests; `None` for a sink that keeps no scene.
    fn scene_copies(&self) -> Option<u64> {
        None
    }
    /// Undoes the newest user action this store keeps a receipt of (`redo`: redoes the newest
    /// undone one) once it has what this sink handed over; the answer comes on the receiver.
    /// `None` for a sink that keeps no history.
    fn undo(
        &mut self,
        redo: bool,
    ) -> Option<std::sync::mpsc::Receiver<Option<crate::undo::Undone>>> {
        let _ = redo;
        None
    }
    /// A reviewed undo must still name the same scene at the point of
    /// execution. A sink without atomic version checks cannot accept one.
    fn undo_at(
        &mut self,
        _redo: bool,
        _version: u64,
        _live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Option<std::sync::mpsc::Receiver<Option<crate::undo::Undone>>> {
        None
    }
}

/// A sink that keeps what it is given, for tests and for running without a journal.
#[derive(Debug, Default)]
pub struct VecSink(pub Vec<Batch>);

impl BatchSink for VecSink {
    fn push(&mut self, batch: Batch) {
        self.0.push(batch);
    }
    fn pump(&mut self) -> bool {
        true
    }
}

type Inverse = Result<Vec<Guarded>, ApplyError>;

impl Scene {
    /// Applies `op` and returns its inverse, in the order its ops must be applied to undo it.
    /// On error the scene is unchanged.
    pub fn apply(&mut self, op: &SceneOp) -> Inverse {
        validate(op)?;
        match op {
            SceneOp::AddWorkspace(nw) => self.add_workspace(nw),
            SceneOp::RemoveWorkspace(pid) => self.remove_workspace(*pid),
            SceneOp::SetWorkspace { pid, value } => {
                let ws = self
                    .workspaces
                    .get_mut(pid)
                    .ok_or(ApplyError::Missing(Entity::Workspace(*pid)))?;
                let old = value.read(ws);
                value.write(ws);
                Ok(vec![Guarded {
                    op: SceneOp::SetWorkspace {
                        pid: *pid,
                        value: old,
                    },
                    expect: Expect::Workspace {
                        pid: *pid,
                        value: value.clone(),
                    },
                }])
            }
            SceneOp::AddPlacement(np) => self.add_placement(np),
            SceneOp::RemovePlacement(pid) => self.remove_placement(*pid),
            SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Content(c),
            } if self.spatial.get(pid).is_some_and(|s| !s.fits(c)) => Err(ApplyError::Invalid(
                "a placement with a 3D record keeps content it fits",
            )),
            SceneOp::SetPlacement { pid, value } => self.set_placement(*pid, value),
            SceneOp::SetMaterial(m) => self.set_material(m),
            SceneOp::RemoveMaterial(pid) => self.remove_material(*pid),
            SceneOp::SetSpatial { pid, spatial } => self.set_spatial(*pid, spatial.as_deref()),
            SceneOp::SetLighting {
                workspace,
                lighting,
            } => self.set_lighting(*workspace, *lighting),
            SceneOp::Stack { pid, workspace, at } => self.stack(*pid, *workspace, at),
            SceneOp::SetArea(area) => {
                let p = self
                    .placements
                    .get(&area.pid)
                    .ok_or(ApplyError::Missing(Entity::Placement(area.pid)))?;
                if p.content != Content::Area || !self.areas.contains_key(&area.pid) {
                    return Err(ApplyError::NotArea(area.pid));
                }
                let old = self
                    .areas
                    .insert(area.pid, (**area).clone())
                    .ok_or(ApplyError::NotArea(area.pid))?;
                Ok(vec![Guarded {
                    op: SceneOp::SetArea(Box::new(old)),
                    expect: Expect::Area(area.clone()),
                }])
            }
            SceneOp::AddGroup { group, settings } => {
                if self.groups.contains_key(&group.pid) {
                    return Err(ApplyError::Exists(Entity::Group(group.pid)));
                }
                self.check_group_parent(group)?;
                self.groups.insert(group.pid, (**group).clone());
                let mut inverse = vec![Guarded {
                    op: SceneOp::RemoveGroup(group.pid),
                    expect: Expect::Exists(Entity::Group(group.pid)),
                }];
                inverse.extend(self.put_settings(group.pid, settings));
                Ok(inverse)
            }
            SceneOp::RemoveGroup(pid) => {
                if !self.groups.contains_key(pid) {
                    return Err(ApplyError::Missing(Entity::Group(*pid)));
                }
                if self.placements.values().any(|p| p.group == Some(*pid))
                    || self.groups.values().any(|g| g.parent == Some(*pid))
                {
                    return Err(ApplyError::InUse(Entity::Group(*pid)));
                }
                let old = self
                    .groups
                    .remove(pid)
                    .ok_or(ApplyError::Missing(Entity::Group(*pid)))?;
                let settings = self.take_settings(*pid);
                Ok(vec![Guarded {
                    op: SceneOp::AddGroup {
                        group: Box::new(old),
                        settings,
                    },
                    expect: Expect::Absent(Entity::Group(*pid)),
                }])
            }
            SceneOp::SetGroup(group) => {
                if !self.groups.contains_key(&group.pid) {
                    return Err(ApplyError::Missing(Entity::Group(group.pid)));
                }
                self.check_group_parent(group)?;
                let old = self
                    .groups
                    .insert(group.pid, (**group).clone())
                    .ok_or(ApplyError::Missing(Entity::Group(group.pid)))?;
                Ok(vec![Guarded {
                    op: SceneOp::SetGroup(Box::new(old)),
                    expect: Expect::Group(group.clone()),
                }])
            }
            SceneOp::AddRoom { room, settings } => {
                if self.rooms.contains_key(&room.pid) {
                    return Err(ApplyError::Exists(Entity::Room(room.pid)));
                }
                self.check_room(room)?;
                self.rooms.insert(room.pid, (**room).clone());
                let mut inverse = vec![Guarded {
                    op: SceneOp::RemoveRoom(room.pid),
                    expect: Expect::Exists(Entity::Room(room.pid)),
                }];
                inverse.extend(self.put_settings(room.pid, settings));
                Ok(inverse)
            }
            SceneOp::RemoveRoom(pid) => {
                if !self.rooms.contains_key(pid) {
                    return Err(ApplyError::Missing(Entity::Room(*pid)));
                }
                if self
                    .placements
                    .values()
                    .any(|p| p.room.is_some_and(|r| r.room == *pid))
                    || self.rooms.values().any(|r| r.parent == Some(*pid))
                {
                    return Err(ApplyError::InUse(Entity::Room(*pid)));
                }
                let old = self
                    .rooms
                    .remove(pid)
                    .ok_or(ApplyError::Missing(Entity::Room(*pid)))?;
                let settings = self.take_settings(*pid);
                Ok(vec![Guarded {
                    op: SceneOp::AddRoom {
                        room: Box::new(old),
                        settings,
                    },
                    expect: Expect::Absent(Entity::Room(*pid)),
                }])
            }
            SceneOp::SetRoom(room) => {
                if !self.rooms.contains_key(&room.pid) {
                    return Err(ApplyError::Missing(Entity::Room(room.pid)));
                }
                self.check_room(room)?;
                let old = self
                    .rooms
                    .insert(room.pid, (**room).clone())
                    .ok_or(ApplyError::Missing(Entity::Room(room.pid)))?;
                Ok(vec![Guarded {
                    op: SceneOp::SetRoom(Box::new(old)),
                    expect: Expect::Room(room.clone()),
                }])
            }
            SceneOp::SetOutput { key, output } => {
                let old = match output {
                    Some(o) => self.outputs.insert(key.clone(), (**o).clone()),
                    None => self.outputs.remove(key),
                };
                Ok(vec![Guarded {
                    op: SceneOp::SetOutput {
                        key: key.clone(),
                        output: old.map(Box::new),
                    },
                    expect: Expect::Output {
                        key: key.clone(),
                        output: output.clone(),
                    },
                }])
            }
            SceneOp::Setting { pid, key, value } => {
                let slot = (*pid, key.clone());
                let old = match value {
                    Some(v) => self.settings.insert(slot, v.clone()),
                    None => self.settings.remove(&slot),
                };
                Ok(vec![Guarded {
                    op: SceneOp::Setting {
                        pid: *pid,
                        key: key.clone(),
                        value: old,
                    },
                    expect: Expect::Setting {
                        pid: *pid,
                        key: key.clone(),
                        value: value.clone(),
                    },
                }])
            }
        }
    }

    /// Whether the scene is in the state `expect` describes.
    pub fn holds(&self, expect: &Expect) -> bool {
        match expect {
            Expect::Nothing => true,
            Expect::Exists(e) => self.exists(*e),
            Expect::Absent(e) => !self.exists(*e),
            Expect::Placement { pid, value } => {
                self.placements.get(pid).is_some_and(|p| value.matches(p))
            }
            Expect::Stacked {
                pid,
                workspace,
                below,
            } => {
                self.placements
                    .get(pid)
                    .is_some_and(|p| p.workspace == *workspace)
                    && self.below(*pid) == Some(*below)
            }
            Expect::Workspace { pid, value } => {
                self.workspaces.get(pid).is_some_and(|w| value.matches(w))
            }
            Expect::Area(a) => self.areas.get(&a.pid) == Some(&**a),
            Expect::Group(g) => self.groups.get(&g.pid) == Some(&**g),
            Expect::Room(r) => self.rooms.get(&r.pid) == Some(&**r),
            Expect::Output { key, output } => self.outputs.get(key) == output.as_deref(),
            Expect::Setting { pid, key, value } => {
                self.settings.get(&(*pid, key.clone())) == value.as_ref()
            }
            Expect::Material { pid, material } => self.materials.get(pid) == material.as_deref(),
            Expect::Spatial { pid, spatial } => self.spatial.get(pid) == spatial.as_deref(),
            Expect::Lighting {
                workspace,
                lighting,
            } => self.lighting.get(workspace) == lighting.as_ref(),
        }
    }

    /// Whether an entity exists.
    pub fn exists(&self, e: Entity) -> bool {
        match e {
            Entity::Workspace(p) => self.workspaces.contains_key(&p),
            Entity::Placement(p) => self.placements.contains_key(&p),
            Entity::Group(p) => self.groups.contains_key(&p),
            Entity::Room(p) => self.rooms.contains_key(&p),
        }
    }

    /// The member directly below `pid` in its stacking order: `Some(None)` at the bottom, `None`
    /// when `pid` is not stacked.
    pub fn below(&self, pid: Pid) -> Option<Option<Pid>> {
        let p = self.placements.get(&pid)?;
        let z = &self.workspaces.get(&p.workspace)?.z_order;
        let i = z.iter().position(|m| *m == pid)?;
        Some(if i == 0 { None } else { Some(z[i - 1]) })
    }

    fn add_workspace(&mut self, nw: &NewWorkspace) -> Inverse {
        let ws = &nw.workspace;
        if self.workspaces.contains_key(&ws.pid) {
            return Err(ApplyError::Exists(Entity::Workspace(ws.pid)));
        }
        if !ws.z_order.is_empty() {
            return Err(ApplyError::Invalid("a new workspace has no members"));
        }
        self.workspaces.insert(ws.pid, ws.clone());
        let mut inverse = vec![Guarded {
            op: SceneOp::RemoveWorkspace(ws.pid),
            expect: Expect::Exists(Entity::Workspace(ws.pid)),
        }];
        inverse.extend(self.put_settings(ws.pid, &nw.settings));
        Ok(inverse)
    }

    fn remove_workspace(&mut self, pid: Pid) -> Inverse {
        let ws = self
            .workspaces
            .get(&pid)
            .ok_or(ApplyError::Missing(Entity::Workspace(pid)))?;
        if !ws.z_order.is_empty() || self.rooms.values().any(|r| r.workspace == pid) {
            return Err(ApplyError::InUse(Entity::Workspace(pid)));
        }
        let old = self
            .workspaces
            .remove(&pid)
            .ok_or(ApplyError::Missing(Entity::Workspace(pid)))?;
        let settings = self.take_settings(pid);
        let world = self.take_world(pid);
        let mut inverse = vec![Guarded {
            op: SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: old,
                settings,
            })),
            expect: Expect::Absent(Entity::Workspace(pid)),
        }];
        inverse.extend(world);
        Ok(inverse)
    }

    /// A placement revealed on hover needs its trigger, another placement.
    fn check_reveal(&self, pid: Pid, visibility: &Visibility) -> Result<(), ApplyError> {
        if let Visibility::Reveal { trigger, .. } = visibility {
            if *trigger == pid {
                return Err(ApplyError::Invalid("a placement cannot reveal itself"));
            }
            if !self.placements.contains_key(trigger) {
                return Err(ApplyError::Missing(Entity::Placement(*trigger)));
            }
        }
        Ok(())
    }

    /// A member override needs its owner and is the only one of its (owner, row key).
    fn check_member(&self, pid: Pid, content: &Content) -> Result<(), ApplyError> {
        if let Content::Member { owner, key, .. } = content {
            if !self.placements.contains_key(owner) {
                return Err(ApplyError::Missing(Entity::Placement(*owner)));
            }
            if let Some(other) = self.member(*owner, *key).filter(|o| o.pid != pid) {
                return Err(ApplyError::Exists(Entity::Placement(other.pid)));
            }
        }
        Ok(())
    }

    fn add_placement(&mut self, np: &NewPlacement) -> Inverse {
        let p = &np.placement;
        if self.placements.contains_key(&p.pid) {
            return Err(ApplyError::Exists(Entity::Placement(p.pid)));
        }
        self.check_references(p.group, p.room)?;
        self.check_member(p.pid, &p.content)?;
        self.check_reveal(p.pid, &p.visibility)?;
        match (&p.content, &np.area) {
            (Content::Area, Some(area)) if area.pid == p.pid => {}
            (Content::Area, _) | (_, Some(_)) => return Err(ApplyError::NotArea(p.pid)),
            _ => {}
        }
        let ws = self
            .workspaces
            .get_mut(&p.workspace)
            .ok_or(ApplyError::Missing(Entity::Workspace(p.workspace)))?;
        let index = stack_index(&ws.z_order, &np.at, p.pid)?;
        ws.z_order.insert(index, p.pid);
        self.placements.insert(p.pid, p.clone());
        if let Some(area) = &np.area {
            self.areas.insert(p.pid, area.clone());
        }
        let mut inverse = vec![Guarded {
            op: SceneOp::RemovePlacement(p.pid),
            expect: Expect::Exists(Entity::Placement(p.pid)),
        }];
        inverse.extend(self.put_settings(p.pid, &np.settings));
        Ok(inverse)
    }

    fn remove_placement(&mut self, pid: Pid) -> Inverse {
        if self.members_of(pid).next().is_some() || self.revealed_by(pid).next().is_some() {
            return Err(ApplyError::InUse(Entity::Placement(pid)));
        }
        let p = self
            .placements
            .get(&pid)
            .ok_or(ApplyError::Missing(Entity::Placement(pid)))?;
        let ws = self
            .workspaces
            .get_mut(&p.workspace)
            .ok_or(ApplyError::Missing(Entity::Workspace(p.workspace)))?;
        let index = ws
            .z_order
            .iter()
            .position(|m| *m == pid)
            .ok_or(ApplyError::BadStack(pid))?;
        let below = index.checked_sub(1).map(|i| ws.z_order[i]);
        ws.z_order.remove(index);
        let old = self
            .placements
            .remove(&pid)
            .ok_or(ApplyError::Missing(Entity::Placement(pid)))?;
        let area = self.areas.remove(&pid);
        let settings = self.take_settings(pid);
        let spatial = self.take_spatial(pid);
        let mut inverse = vec![Guarded {
            op: SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: old,
                at: ZAt::above(below),
                area,
                settings,
            })),
            expect: Expect::Absent(Entity::Placement(pid)),
        }];
        inverse.extend(spatial);
        Ok(inverse)
    }

    fn set_placement(&mut self, pid: Pid, value: &PlacementValue) -> Inverse {
        match value {
            PlacementValue::Group(g) => self.check_references(*g, None)?,
            PlacementValue::Room(r) => self.check_references(None, *r)?,
            PlacementValue::Visibility(v) => self.check_reveal(pid, v)?,
            PlacementValue::Content(c) => {
                self.check_member(pid, c)?;
                if matches!(c, Content::Member { owner, .. } if *owner == pid) {
                    return Err(ApplyError::Invalid("a card cannot be its own owner"));
                }
            }
            _ => {}
        }
        let p = self
            .placements
            .get_mut(&pid)
            .ok_or(ApplyError::Missing(Entity::Placement(pid)))?;
        if let PlacementValue::Content(c) = value
            && (*c == Content::Area) != (p.content == Content::Area)
        {
            return Err(ApplyError::NotArea(pid));
        }
        let old = value.read(p);
        value.write(p);
        Ok(vec![Guarded {
            op: SceneOp::SetPlacement { pid, value: old },
            expect: Expect::Placement {
                pid,
                value: value.clone(),
            },
        }])
    }

    fn stack(&mut self, pid: Pid, workspace: Pid, at: &ZAt) -> Inverse {
        let from = self
            .placements
            .get(&pid)
            .ok_or(ApplyError::Missing(Entity::Placement(pid)))?
            .workspace;
        if !self.workspaces.contains_key(&workspace) {
            return Err(ApplyError::Missing(Entity::Workspace(workspace)));
        }
        if let ZAt::Above(other) = at
            && (*other == pid
                || self
                    .placements
                    .get(other)
                    .is_none_or(|o| o.workspace != workspace))
        {
            return Err(ApplyError::BadStack(*other));
        }
        let source = self
            .workspaces
            .get_mut(&from)
            .ok_or(ApplyError::Missing(Entity::Workspace(from)))?;
        let old_index = source
            .z_order
            .iter()
            .position(|m| *m == pid)
            .ok_or(ApplyError::BadStack(pid))?;
        let old_below = old_index.checked_sub(1).map(|i| source.z_order[i]);
        source.z_order.remove(old_index);
        let dest = self
            .workspaces
            .get_mut(&workspace)
            .ok_or(ApplyError::Missing(Entity::Workspace(workspace)))?;
        let index = stack_index(&dest.z_order, at, pid).unwrap_or(dest.z_order.len());
        dest.z_order.insert(index, pid);
        let new_below = index.checked_sub(1).map(|i| dest.z_order[i]);
        if let Some(p) = self.placements.get_mut(&pid) {
            p.workspace = workspace;
        }
        Ok(vec![Guarded {
            op: SceneOp::Stack {
                pid,
                workspace: from,
                at: ZAt::above(old_below),
            },
            expect: Expect::Stacked {
                pid,
                workspace,
                below: new_below,
            },
        }])
    }

    /// Whether the user may move placement `pid` to another workspace, `to` (J-25): what it takes
    /// with it must fit there, and nothing it is tied to stays behind — a card an Area derives
    /// moves only where its Area is, an Area with saved cards stays with them, a room's member
    /// stays in the room's workspace, a placement in a reveal relation stays with its partner, a
    /// placement naming a material stays with it, and a light moves only where there is room for
    /// it. The command that moves an item asks this first; `SceneOp::Stack` itself stays the
    /// data's (it applies whatever the state, so that an undo or a replay always does).
    pub fn can_move(&self, pid: Pid, to: Pid) -> Result<(), ApplyError> {
        let p = self
            .placements
            .get(&pid)
            .ok_or(ApplyError::Missing(Entity::Placement(pid)))?;
        if let Content::Member { owner, .. } = p.content
            && self
                .placements
                .get(&owner)
                .is_some_and(|o| o.workspace != to)
        {
            return Err(ApplyError::Invalid(
                "a card an Area derives stays in its Area's workspace",
            ));
        }
        if self.members_of(pid).next().is_some() {
            return Err(ApplyError::InUse(Entity::Placement(pid)));
        }
        if let Some(r) = p.room
            && self
                .rooms
                .get(&r.room)
                .is_some_and(|room| room.workspace != to)
        {
            return Err(ApplyError::Invalid(
                "a room's member stays in the room's workspace",
            ));
        }
        if let Visibility::Reveal { trigger, .. } = p.visibility
            && self
                .placements
                .get(&trigger)
                .is_some_and(|t| t.workspace != to)
        {
            return Err(ApplyError::Invalid(
                "a placement moves with what reveals it",
            ));
        }
        if self.revealed_by(pid).any(|r| r.workspace != to) {
            return Err(ApplyError::Invalid(
                "a placement moves with what it reveals",
            ));
        }
        if let Some(Value::Pid(m)) = self
            .settings
            .get(&(pid, Text::from(crate::spatial::MATERIAL_KEY)))
            && self.spatial_materials_workspace(*m) != Some(to)
        {
            return Err(ApplyError::Invalid("a material stays in its workspace"));
        }
        if let Some(crate::spatial::Spatial::Light(l)) = self.spatial.get(&pid) {
            let there: Vec<&crate::spatial::LightSpec> =
                self.lights_of(to).map(|(_, l)| l).collect();
            if there.len() >= crate::spatial::MAX_LIGHTS {
                return Err(ApplyError::Invalid("a workspace keeps at most 8 lights"));
            }
            if l.shadow.is_some()
                && there.iter().filter(|o| o.shadow.is_some()).count()
                    >= crate::spatial::MAX_SHADOWED
            {
                return Err(ApplyError::Invalid(
                    "a workspace keeps at most 2 lights with a shadow",
                ));
            }
        }
        Ok(())
    }

    /// The workspace material `m` belongs to.
    fn spatial_materials_workspace(&self, m: Pid) -> Option<Pid> {
        self.materials.get(&m).map(|x| x.workspace)
    }

    fn check_references(
        &self,
        group: Option<Pid>,
        room: Option<RoomMember>,
    ) -> Result<(), ApplyError> {
        if let Some(g) = group
            && !self.groups.contains_key(&g)
        {
            return Err(ApplyError::Missing(Entity::Group(g)));
        }
        if let Some(r) = room
            && !self.rooms.contains_key(&r.room)
        {
            return Err(ApplyError::Missing(Entity::Room(r.room)));
        }
        Ok(())
    }

    fn check_group_parent(&self, group: &Group) -> Result<(), ApplyError> {
        let mut seen = BTreeSet::from([group.pid]);
        let mut next = group.parent;
        while let Some(parent) = next {
            if !seen.insert(parent) {
                return Err(ApplyError::Invalid("groups may not contain themselves"));
            }
            next = self
                .groups
                .get(&parent)
                .ok_or(ApplyError::Missing(Entity::Group(parent)))?
                .parent;
        }
        Ok(())
    }

    fn check_room(&self, room: &Room) -> Result<(), ApplyError> {
        if !self.workspaces.contains_key(&room.workspace) {
            return Err(ApplyError::Missing(Entity::Workspace(room.workspace)));
        }
        let mut seen = BTreeSet::from([room.pid]);
        let mut next = room.parent;
        while let Some(parent) = next {
            if !seen.insert(parent) {
                return Err(ApplyError::Invalid("rooms may not contain themselves"));
            }
            if seen.len() > 8 {
                return Err(ApplyError::Invalid("rooms nest at most 8 deep"));
            }
            next = self
                .rooms
                .get(&parent)
                .ok_or(ApplyError::Missing(Entity::Room(parent)))?
                .parent;
        }
        Ok(())
    }

    /// Writes `settings` for `owner`; returns the ops that restore what they replaced. The
    /// owner's removal (the other half of the inverse) clears every setting it holds.
    fn put_settings(&mut self, owner: Pid, settings: &[(Text, Value)]) -> Vec<Guarded> {
        let earlier: Vec<(Text, Value)> = self
            .settings_of(owner)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (key, value) in settings {
            self.settings.insert((owner, key.clone()), value.clone());
        }
        earlier
            .into_iter()
            .map(|(key, value)| Guarded {
                op: SceneOp::Setting {
                    pid: owner,
                    key: key.clone(),
                    value: Some(value),
                },
                expect: Expect::Setting {
                    pid: owner,
                    key,
                    value: None,
                },
            })
            .collect()
    }

    fn take_settings(&mut self, owner: Pid) -> Vec<(Text, Value)> {
        let keys: Vec<Text> = self.settings_of(owner).map(|(k, _)| k.clone()).collect();
        keys.into_iter()
            .filter_map(|key| {
                let value = self.settings.remove(&(owner, key.clone()))?;
                Some((key, value))
            })
            .collect()
    }
}

/// Index at which `pid` goes into `z` (which does not contain it).
fn stack_index(z: &[Pid], at: &ZAt, pid: Pid) -> Result<usize, ApplyError> {
    match at {
        ZAt::Top => Ok(z.len()),
        ZAt::Bottom => Ok(0),
        ZAt::Above(other) if *other == pid => Err(ApplyError::BadStack(*other)),
        ZAt::Above(other) => z
            .iter()
            .position(|m| m == other)
            .map(|i| i + 1)
            .ok_or(ApplyError::BadStack(*other)),
    }
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn check(ok: bool, why: &'static str) -> Result<(), ApplyError> {
    if ok {
        Ok(())
    } else {
        Err(ApplyError::Invalid(why))
    }
}

fn validate_pos(p: &WorldPos) -> Result<(), ApplyError> {
    check(p.is_finite(), "a position is not finite")
}

fn validate_natural(n: [f32; 2]) -> Result<(), ApplyError> {
    check(
        n.iter()
            .all(|v| v.is_finite() && *v > 0.0 && *v <= MAX_SIZE),
        "a natural size is out of range",
    )
}

fn validate_placement_value(v: &PlacementValue) -> Result<(), ApplyError> {
    match v {
        PlacementValue::Pos(p) => validate_pos(p),
        PlacementValue::Natural(n) => validate_natural(*n),
        PlacementValue::Depth(d) => check(d.is_finite() && *d >= 0.0, "a depth is out of range"),
        PlacementValue::Orientation(q) => {
            check(q.is_none_or(|q| finite(&q)), "an orientation is not finite")
        }
        PlacementValue::Pin(p) => check(p.is_none_or(|p| p.is_valid()), "a pin is out of range"),
        PlacementValue::Flags(_)
        | PlacementValue::Group(_)
        | PlacementValue::Room(_)
        | PlacementValue::Content(_)
        | PlacementValue::Summary(_)
        | PlacementValue::Visibility(_)
        | PlacementValue::Layer(_) => Ok(()),
    }
}

fn validate_placement(p: &Placement) -> Result<(), ApplyError> {
    validate_pos(&p.pos)?;
    validate_natural(p.natural)?;
    validate_placement_value(&PlacementValue::Depth(p.depth))?;
    validate_placement_value(&PlacementValue::Orientation(p.orientation))?;
    validate_placement_value(&PlacementValue::Pin(p.pin))
}

fn validate_flat(c: &FlatCamera) -> Result<(), ApplyError> {
    validate_pos(&c.centre)?;
    check(
        c.zoom.is_finite() && c.zoom > 0.0 && c.rot.is_finite(),
        "a flat camera is out of range",
    )
}

fn validate_cameras(c: &Cameras) -> Result<(), ApplyError> {
    validate_flat(&c.flat)?;
    validate_pos(&c.spatial.pos)?;
    check(
        finite(&c.spatial.orient)
            && c.spatial.fov_y.is_finite()
            && c.spatial.fov_y > 0.0
            && c.spatial.near.is_finite()
            && c.spatial.near > 0.0,
        "a 3D camera is out of range",
    )
}

fn validate_width(w: &WidthSpec) -> Result<(), ApplyError> {
    match w {
        WidthSpec::Fraction(f) => check(
            f.is_finite() && *f > 0.0 && *f <= 1.0,
            "a column fraction is out of range",
        ),
        WidthSpec::Px(px) => check(
            px.is_finite() && *px >= 1.0,
            "a column width is out of range",
        ),
        _ => Ok(()),
    }
}

fn validate_arrangement(a: &Arrangement) -> Result<(), ApplyError> {
    check(
        a.gap.is_finite()
            && a.gap >= 0.0
            && a.strip_x.is_finite()
            && a.zoom.is_finite()
            && a.zoom > 0.0,
        "an arrangement is out of range",
    )?;
    check(a.width_presets.len() <= 32, "more than 32 width presets")?;
    for w in &a.width_presets {
        validate_width(w)?;
    }
    for column in &a.columns {
        validate_width(&column.width)?;
        for tile in &column.tiles {
            let height_ok = match tile.height {
                HeightSpec::Auto(w) => w.is_finite() && w > 0.0,
                HeightSpec::Px(px) => px.is_finite() && px >= 1.0,
            };
            check(height_ok, "a tile height is out of range")?;
            check(
                !tile.members.is_empty() && usize::from(tile.active) < tile.members.len(),
                "a tile has no active member",
            )?;
        }
    }
    if let Some(c) = &a.saved_camera {
        validate_flat(c)?;
    }
    Ok(())
}

fn validate_area(a: &Area) -> Result<(), ApplyError> {
    let points_ok = |points: &[[f32; 2]], max: usize| {
        points.len() >= 3 && points.len() <= max && points.iter().all(|p| finite(p))
    };
    match &a.shape {
        Shape::Box | Shape::Ellipse => {}
        Shape::Polygon(points) => check(
            points_ok(points, 128),
            "a polygon needs 3 to 128 finite points",
        )?,
        Shape::Freehand(points) => check(
            points_ok(points, 4_096),
            "a freehand outline needs 3 to 4,096 finite points",
        )?,
    }
    match a.reach {
        Reach::Unlimited => {}
        Reach::Square { radius } | Reach::Shape { radius } => check(
            radius.is_finite() && radius >= 0.0,
            "a reach is out of range",
        )?,
    }
    check(
        a.depth.is_none_or(|d| d.is_finite() && d >= 0.0),
        "an Area depth is out of range",
    )
}

fn validate_settings(settings: &[(Text, Value)]) -> Result<(), ApplyError> {
    check(
        settings.iter().all(|(_, v)| v.is_finite()),
        "a setting is not finite",
    )
}

fn validate(op: &SceneOp) -> Result<(), ApplyError> {
    match op {
        SceneOp::AddWorkspace(nw) => {
            validate_cameras(&nw.workspace.cameras)?;
            validate_arrangement(&nw.workspace.arrangement)?;
            check(
                nw.workspace.view3d.working_plane.is_finite()
                    && nw.workspace.view3d.selection_depth.is_finite(),
                "a 3D view setting is not finite",
            )?;
            validate_settings(&nw.settings)
        }
        SceneOp::SetWorkspace { value, .. } => match value {
            WorkspaceValue::Cameras(c) => validate_cameras(c),
            WorkspaceValue::Arrangement(a) => validate_arrangement(a),
            WorkspaceValue::View3d(v) => check(
                v.working_plane.is_finite() && v.selection_depth.is_finite(),
                "a 3D view setting is not finite",
            ),
            WorkspaceValue::Name(_) | WorkspaceValue::Order(_) | WorkspaceValue::Physics(_) => {
                Ok(())
            }
        },
        SceneOp::AddPlacement(np) => {
            validate_placement(&np.placement)?;
            if let Some(a) = &np.area {
                validate_area(a)?;
            }
            validate_settings(&np.settings)
        }
        SceneOp::SetPlacement { value, .. } => validate_placement_value(value),
        SceneOp::SetArea(a) => validate_area(a),
        SceneOp::AddGroup { group, settings } => {
            check(
                group.orientation.is_none_or(|q| finite(&q)),
                "an orientation is not finite",
            )?;
            validate_settings(settings)
        }
        SceneOp::SetGroup(group) => check(
            group.orientation.is_none_or(|q| finite(&q)),
            "an orientation is not finite",
        ),
        SceneOp::AddRoom { room, settings } => {
            validate_room(room)?;
            validate_settings(settings)
        }
        SceneOp::SetRoom(room) => validate_room(room),
        SceneOp::SetOutput { output, .. } => check(
            output.as_ref().is_none_or(|o| o.history.len() <= 16),
            "an output history holds at most 16",
        ),
        SceneOp::Setting { key, value, .. } if &**key == crate::spatial::MATERIAL_KEY => check(
            value.as_ref().is_none_or(|v| matches!(v, Value::Pid(_))),
            "a 3D material is named by its id",
        ),
        SceneOp::Setting { key, value, .. } if &**key == crate::spatial::LIGHT_DRIVE_KEY => check(
            value.as_ref().is_none_or(|v| {
                crate::spatial::LightDrive::of(Some(v)).value().as_ref() == Some(v)
            }),
            "a light driver is pending, completed or progress",
        ),
        SceneOp::Setting { value, .. } => check(
            value.as_ref().is_none_or(Value::is_finite),
            "a setting is not finite",
        ),
        SceneOp::RemoveWorkspace(_)
        | SceneOp::RemovePlacement(_)
        | SceneOp::Stack { .. }
        | SceneOp::RemoveGroup(_)
        | SceneOp::RemoveRoom(_) => Ok(()),
        SceneOp::SetMaterial(_)
        | SceneOp::RemoveMaterial(_)
        | SceneOp::SetSpatial { .. }
        | SceneOp::SetLighting { .. } => Ok(()),
    }
}

fn validate_room(room: &Room) -> Result<(), ApplyError> {
    validate_pos(&room.home)?;
    check(
        finite(&room.home_orient) && finite(&room.ambient),
        "a room is not finite",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Rng, random_op, seed_scene};

    fn ws(scene: &mut Scene, n: u128) -> Pid {
        let pid = Pid(n);
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(pid, "w", 0),
                settings: vec![],
            })))
            .expect("workspace");
        pid
    }

    fn card(scene: &mut Scene, n: u128, workspace: Pid) -> Pid {
        let pid = Pid(n);
        let p = Placement::new(
            pid,
            workspace,
            Content::Native {
                kind: "card".into(),
            },
            WorldPos::from_units([n as f64, 0.0, 0.0]),
            [320.0, 96.0],
        );
        scene
            .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: None,
                settings: vec![],
            })))
            .expect("card");
        pid
    }

    fn undo(scene: &mut Scene, inverse: Vec<Guarded>) {
        for g in inverse {
            assert!(
                scene.holds(&g.expect),
                "expectation {:?} does not hold",
                g.expect
            );
            scene.apply(&g.op).expect("inverse applies");
        }
    }

    #[test]
    fn stacking_and_its_inverse() {
        let mut s = Scene::new();
        let w = ws(&mut s, 1);
        let (a, b, c) = (
            card(&mut s, 10, w),
            card(&mut s, 11, w),
            card(&mut s, 12, w),
        );
        assert_eq!(s.workspaces[&w].z_order, [a, b, c]);
        let before = s.clone();
        let inv = s
            .apply(&SceneOp::Stack {
                pid: a,
                workspace: w,
                at: ZAt::Top,
            })
            .expect("raise");
        assert_eq!(s.workspaces[&w].z_order, [b, c, a]);
        undo(&mut s, inv);
        assert_eq!(s, before);
        let inv = s
            .apply(&SceneOp::Stack {
                pid: c,
                workspace: w,
                at: ZAt::Above(a),
            })
            .expect("restack");
        assert_eq!(s.workspaces[&w].z_order, [a, c, b]);
        undo(&mut s, inv);
        assert_eq!(s, before);
        assert_eq!(
            s.apply(&SceneOp::Stack {
                pid: a,
                workspace: w,
                at: ZAt::Above(a)
            }),
            Err(ApplyError::BadStack(a))
        );
        assert_eq!(s, before, "a failed op changes nothing");
    }

    #[test]
    fn moving_to_another_workspace_and_back() {
        let mut s = Scene::new();
        let (w1, w2) = (ws(&mut s, 1), ws(&mut s, 2));
        let (a, b) = (card(&mut s, 10, w1), card(&mut s, 11, w1));
        let before = s.clone();
        let inv = s
            .apply(&SceneOp::Stack {
                pid: a,
                workspace: w2,
                at: ZAt::Top,
            })
            .expect("move");
        assert_eq!(s.placements[&a].workspace, w2);
        assert_eq!(s.workspaces[&w1].z_order, [b]);
        assert_eq!(s.workspaces[&w2].z_order, [a]);
        s.check().expect("invariants");
        undo(&mut s, inv);
        assert_eq!(s, before);
    }

    /// A placement moved to another workspace comes back to its old place in the old stacking
    /// order with the undo; what it is tied to keeps the user from moving it (J-25), while the op
    /// itself still applies (an undo or a replay never fails on it).
    #[test]
    fn a_move_to_another_workspace_keeps_what_ties_it() {
        let mut s = Scene::new();
        let (w1, w2) = (ws(&mut s, 1), ws(&mut s, 2));
        let (a, b, c) = (
            card(&mut s, 10, w1),
            card(&mut s, 11, w1),
            card(&mut s, 12, w1),
        );
        let d = card(&mut s, 13, w2);
        let before = s.clone();
        let inv = s
            .apply(&SceneOp::Stack {
                pid: b,
                workspace: w2,
                at: ZAt::Top,
            })
            .expect("move");
        assert_eq!(
            (
                s.workspaces[&w1].z_order.clone(),
                s.workspaces[&w2].z_order.clone()
            ),
            (vec![a, c], vec![d, b])
        );
        undo(&mut s, inv);
        assert_eq!(s, before);
        assert_eq!(
            s.apply(&SceneOp::Stack {
                pid: b,
                workspace: w2,
                at: ZAt::Above(a)
            }),
            Err(ApplyError::BadStack(a))
        );
        s.apply(&SceneOp::Stack {
            pid: b,
            workspace: w2,
            at: ZAt::Bottom,
        })
        .expect("to the bottom");
        assert_eq!(s.workspaces[&w2].z_order, [b, d]);
        let mut s = before.clone();

        let area = Pid(20);
        let p = Placement::new(area, w1, Content::Area, WorldPos::ORIGIN, [400.0, 400.0]);
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Top,
            area: Some(Area::new(area)),
            settings: vec![],
        })))
        .expect("area");
        let member = Pid(21);
        let m = Placement::new(
            member,
            w1,
            Content::Member {
                owner: area,
                key: 7,
                record: "r".into(),
            },
            WorldPos::ORIGIN,
            [100.0, 40.0],
        );
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: m,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        })))
        .expect("member");
        assert!(matches!(
            s.can_move(member, w2),
            Err(ApplyError::Invalid(_))
        ));
        assert_eq!(
            s.can_move(area, w2),
            Err(ApplyError::InUse(Entity::Placement(area)))
        );
        let kept = s.clone();
        let inv = s
            .apply(&SceneOp::Stack {
                pid: member,
                workspace: w2,
                at: ZAt::Top,
            })
            .expect("the op is the data's");
        assert!(
            s.can_move(member, w1).is_ok(),
            "back to its Area's workspace"
        );
        undo(&mut s, inv);
        assert_eq!(s, kept);

        s.apply(&SceneOp::AddRoom {
            room: Box::new(Room {
                pid: Pid(30),
                workspace: w1,
                name: "den".into(),
                home: WorldPos::ORIGIN,
                home_orient: IDENTITY,
                ambient: [1.0; 4],
                parent: None,
            }),
            settings: vec![],
        })
        .expect("room");
        s.apply(&SceneOp::SetPlacement {
            pid: a,
            value: PlacementValue::Room(Some(RoomMember {
                room: Pid(30),
                role: RoomRole::Content,
            })),
        })
        .expect("in the room");
        assert!(matches!(s.can_move(a, w2), Err(ApplyError::Invalid(_))));
        s.apply(&SceneOp::SetPlacement {
            pid: a,
            value: PlacementValue::Room(None),
        })
        .expect("out of the room");

        s.apply(&SceneOp::SetPlacement {
            pid: c,
            value: PlacementValue::Visibility(Visibility::Reveal {
                trigger: a,
                hide_ms: 500,
            }),
        })
        .expect("revealed by a");
        assert!(
            matches!(s.can_move(c, w2), Err(ApplyError::Invalid(_))),
            "the revealed one alone"
        );
        assert!(
            matches!(s.can_move(a, w2), Err(ApplyError::Invalid(_))),
            "the trigger alone"
        );
        s.apply(&SceneOp::SetPlacement {
            pid: c,
            value: PlacementValue::Visibility(Visibility::Always),
        })
        .expect("shown always");

        let mat = Pid(40);
        s.apply(&SceneOp::SetMaterial(Box::new(
            crate::spatial::MaterialSpec::new(mat, w1),
        )))
        .expect("material");
        s.apply(&SceneOp::Setting {
            pid: a,
            key: Text::from(crate::spatial::MATERIAL_KEY),
            value: Some(Value::Pid(mat)),
        })
        .expect("named");
        assert!(matches!(s.can_move(a, w2), Err(ApplyError::Invalid(_))));
        s.apply(&SceneOp::Setting {
            pid: a,
            key: Text::from(crate::spatial::MATERIAL_KEY),
            value: None,
        })
        .expect("unnamed");
        assert!(s.can_move(a, w2).is_ok(), "free to move now");

        let lamp = |s: &mut Scene, n: u128, w: Pid, shadow: Option<u32>| {
            let pid = Pid(n);
            let p = Placement::new(pid, w, Content::Light, WorldPos::ORIGIN, [10.0, 10.0]);
            s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: None,
                settings: vec![],
            })))
            .expect("light");
            s.apply(&SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(crate::spatial::Spatial::Light(
                    crate::spatial::LightSpec {
                        shadow,
                        ..Default::default()
                    },
                ))),
            })
            .expect("its record");
            pid
        };
        for i in 0..crate::spatial::MAX_SHADOWED as u128 {
            lamp(&mut s, 50 + i, w2, Some(512));
        }
        let shadowed = lamp(&mut s, 60, w1, Some(512));
        assert!(
            matches!(s.can_move(shadowed, w2), Err(ApplyError::Invalid(_))),
            "a third shadow"
        );
        let plain = lamp(&mut s, 61, w1, None);
        assert!(s.can_move(plain, w2).is_ok(), "room for a plain light");
        for i in crate::spatial::MAX_SHADOWED as u128..crate::spatial::MAX_LIGHTS as u128 {
            lamp(&mut s, 50 + i, w2, None);
        }
        assert!(
            matches!(s.can_move(plain, w2), Err(ApplyError::Invalid(_))),
            "a ninth light"
        );
        s.check().expect("invariants");
    }

    #[test]
    fn removing_restores_area_settings_and_stacking() {
        let mut s = Scene::new();
        let w = ws(&mut s, 1);
        let a = card(&mut s, 10, w);
        let area_pid = Pid(20);
        let mut p = Placement::new(area_pid, w, Content::Area, WorldPos::ORIGIN, [400.0, 400.0]);
        p.summary.title = "Review".into();
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Bottom,
            area: Some(Area::new(area_pid)),
            settings: vec![("area.forces".into(), Value::Text("attract 500".into()))],
        })))
        .expect("area");
        let b = card(&mut s, 11, w);
        assert_eq!(s.workspaces[&w].z_order, [area_pid, a, b]);
        let before = s.clone();
        let inv = s
            .apply(&SceneOp::RemovePlacement(area_pid))
            .expect("remove");
        assert!(s.areas.is_empty() && s.settings.is_empty());
        s.check().expect("invariants");
        undo(&mut s, inv);
        assert_eq!(s, before);
        let q = Placement::new(Pid(30), w, Content::Area, WorldPos::ORIGIN, [10.0, 10.0]);
        let missing = SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: q,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        }));
        assert_eq!(s.apply(&missing), Err(ApplyError::NotArea(Pid(30))));
    }

    #[test]
    fn member_overrides_are_keyed_by_owner_and_row() {
        let mut s = Scene::new();
        let w = ws(&mut s, 1);
        let area = Pid(20);
        let p = Placement::new(
            area,
            w,
            Content::Area,
            WorldPos::ORIGIN,
            [20_000.0, 20_000.0],
        );
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Bottom,
            area: Some(Area::new(area)),
            settings: vec![],
        })))
        .expect("area");
        let member = |pid: u128, owner: Pid, key: u64| {
            let p = Placement::new(
                Pid(pid),
                w,
                Content::Member {
                    owner,
                    key,
                    record: "r_A".into(),
                },
                WorldPos::from_units([5.0, 6.0, 0.0]),
                [280.0, 112.0],
            );
            SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area: None,
                settings: vec![],
            }))
        };
        s.apply(&member(30, area, 7)).expect("an override");
        assert_eq!(s.member(area, 7).map(|p| p.pid), Some(Pid(30)));
        assert_eq!(s.member(area, 8), None);
        assert_eq!(s.members_of(area).map(|(k, _)| k).collect::<Vec<_>>(), [7]);
        assert_eq!(
            s.apply(&member(31, area, 7)),
            Err(ApplyError::Exists(Entity::Placement(Pid(30))))
        );
        assert_eq!(
            s.apply(&member(32, Pid(99), 1)),
            Err(ApplyError::Missing(Entity::Placement(Pid(99))))
        );
        let other = card(&mut s, 40, w);
        assert_eq!(
            s.apply(&SceneOp::SetPlacement {
                pid: other,
                value: PlacementValue::Content(Content::Member {
                    owner: area,
                    key: 7,
                    record: "r_B".into()
                })
            }),
            Err(ApplyError::Exists(Entity::Placement(Pid(30))))
        );
        assert_eq!(
            s.apply(&SceneOp::RemovePlacement(area)),
            Err(ApplyError::InUse(Entity::Placement(area)))
        );
        let before = s.clone();
        let inv = s
            .apply(&SceneOp::RemovePlacement(Pid(30)))
            .expect("the override goes");
        s.apply(&SceneOp::RemovePlacement(area))
            .expect("then its owner");
        s.check().expect("invariants");
        let mut back = s.clone();
        back.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: before.placements[&area].clone(),
            at: ZAt::Bottom,
            area: before.areas.get(&area).cloned(),
            settings: vec![],
        })))
        .expect("the owner back");
        undo(&mut back, inv);
        back.check().expect("invariants");
        assert_eq!(back.member(area, 7).map(|p| p.pid), Some(Pid(30)));
    }

    #[test]
    fn pinned_elements_take_visibility_and_a_layer() {
        let mut s = Scene::new();
        let w = ws(&mut s, 1);
        let (toolbar, panel) = (card(&mut s, 10, w), card(&mut s, 11, w));
        let before = s.clone();
        let pin = Pin {
            anchor: [0.0, 1.0],
            offset: [16.0, -64.0],
            scale: 1.0,
        };
        let inv = s
            .apply(&SceneOp::SetPlacement {
                pid: toolbar,
                value: PlacementValue::Pin(Some(pin)),
            })
            .expect("pinned");
        assert_eq!(s.placements[&toolbar].pin, Some(pin));
        undo(&mut s, inv);
        assert_eq!(s, before);
        for bad in [
            Pin {
                anchor: [1.5, 0.0],
                ..pin
            },
            Pin { scale: 0.0, ..pin },
            Pin {
                offset: [f32::NAN, 0.0],
                ..pin
            },
        ] {
            assert!(
                matches!(
                    s.apply(&SceneOp::SetPlacement {
                        pid: toolbar,
                        value: PlacementValue::Pin(Some(bad))
                    }),
                    Err(ApplyError::Invalid(_))
                ),
                "{bad:?}"
            );
        }
        let inv = s
            .apply(&SceneOp::SetPlacement {
                pid: panel,
                value: PlacementValue::Visibility(Visibility::EditMode),
            })
            .expect("edit mode only");
        let inv2 = s
            .apply(&SceneOp::SetPlacement {
                pid: panel,
                value: PlacementValue::Layer(3),
            })
            .expect("layer");
        assert_eq!(
            (s.placements[&panel].visibility, s.placements[&panel].layer),
            (Visibility::EditMode, 3)
        );
        undo(&mut s, inv2);
        undo(&mut s, inv);
        assert_eq!(s, before);
        let reveal = Visibility::Reveal {
            trigger: toolbar,
            hide_ms: 800,
        };
        s.apply(&SceneOp::SetPlacement {
            pid: panel,
            value: PlacementValue::Visibility(reveal),
        })
        .expect("revealed by the toolbar");
        assert_eq!(
            s.revealed_by(toolbar).map(|p| p.pid).collect::<Vec<_>>(),
            [panel]
        );
        assert_eq!(
            s.apply(&SceneOp::RemovePlacement(toolbar)),
            Err(ApplyError::InUse(Entity::Placement(toolbar)))
        );
        assert_eq!(
            s.apply(&SceneOp::SetPlacement {
                pid: panel,
                value: PlacementValue::Visibility(Visibility::Reveal {
                    trigger: panel,
                    hide_ms: 0
                })
            }),
            Err(ApplyError::Invalid("a placement cannot reveal itself"))
        );
        assert_eq!(
            s.apply(&SceneOp::SetPlacement {
                pid: panel,
                value: PlacementValue::Visibility(Visibility::Reveal {
                    trigger: Pid(99),
                    hide_ms: 0
                })
            }),
            Err(ApplyError::Missing(Entity::Placement(Pid(99))))
        );
        s.check().expect("invariants");
        s.apply(&SceneOp::RemovePlacement(panel))
            .expect("the revealed placement goes");
        s.apply(&SceneOp::RemovePlacement(toolbar))
            .expect("then its trigger");
        s.check().expect("invariants");
    }

    #[test]
    fn removal_needs_an_unused_entity() {
        let mut s = Scene::new();
        let w = ws(&mut s, 1);
        let a = card(&mut s, 10, w);
        let g = Pid(40);
        s.apply(&SceneOp::AddGroup {
            group: Box::new(Group {
                pid: g,
                parent: None,
                name: None,
                orientation: None,
            }),
            settings: vec![],
        })
        .expect("group");
        s.apply(&SceneOp::SetPlacement {
            pid: a,
            value: PlacementValue::Group(Some(g)),
        })
        .expect("join");
        assert_eq!(
            s.apply(&SceneOp::RemoveGroup(g)),
            Err(ApplyError::InUse(Entity::Group(g)))
        );
        assert_eq!(
            s.apply(&SceneOp::RemoveWorkspace(w)),
            Err(ApplyError::InUse(Entity::Workspace(w)))
        );
        assert_eq!(
            s.apply(&SceneOp::SetPlacement {
                pid: a,
                value: PlacementValue::Group(Some(Pid(41)))
            }),
            Err(ApplyError::Missing(Entity::Group(Pid(41))))
        );
        let cyclic = Group {
            pid: g,
            parent: Some(g),
            name: None,
            orientation: None,
        };
        assert!(matches!(
            s.apply(&SceneOp::SetGroup(Box::new(cyclic))),
            Err(ApplyError::Invalid(_))
        ));
    }

    #[test]
    fn invalid_values_are_refused() {
        let mut s = Scene::new();
        let w = ws(&mut s, 1);
        let a = card(&mut s, 10, w);
        for value in [
            PlacementValue::Pos(WorldPos {
                cell: [0; 3],
                offset: [f64::NAN, 0.0, 0.0],
            }),
            PlacementValue::Natural([0.0, 10.0]),
            PlacementValue::Natural([f32::INFINITY, 10.0]),
            PlacementValue::Depth(-1.0),
        ] {
            assert!(matches!(
                s.apply(&SceneOp::SetPlacement { pid: a, value }),
                Err(ApplyError::Invalid(_))
            ));
        }
    }

    /// The central property: for any op that applies, applying its inverse restores the scene
    /// exactly, and the inverse's expectations hold right after the op.
    #[test]
    fn every_inverse_restores_the_scene() {
        let mut rng = Rng::new(0x5EED_0001);
        let mut applied = 0;
        for round in 0..300 {
            let mut scene = seed_scene(&mut rng, 3, 12);
            for _ in 0..40 {
                let op = random_op(&mut rng, &scene);
                let before = scene.clone();
                match scene.apply(&op) {
                    Ok(inverse) => {
                        applied += 1;
                        scene
                            .check()
                            .unwrap_or_else(|e| panic!("round {round}: {op:?} broke {e}"));
                        let after = scene.clone();
                        undo(&mut scene, inverse.clone());
                        assert_eq!(
                            scene, before,
                            "round {round}: the inverse of {op:?} did not restore the scene"
                        );
                        scene.apply(&op).expect("the op applies again");
                        assert_eq!(scene, after);
                    }
                    Err(_) => assert_eq!(scene, before, "a failed op changed the scene"),
                }
            }
        }
        assert!(applied > 5_000, "only {applied} ops applied");
    }

    /// A placement names the material its slab shows by the material's id, nothing else (P-47).
    #[test]
    fn a_3d_material_is_named_by_its_id() {
        let mut s = Scene::new();
        let p = Pid::generate();
        let set = |value: Option<Value>| SceneOp::Setting {
            pid: p,
            key: crate::spatial::MATERIAL_KEY.into(),
            value,
        };
        assert!(s.apply(&set(Some(Value::Pid(Pid::generate())))).is_ok());
        assert_eq!(
            s.apply(&set(Some(Value::Text("red".into())))),
            Err(ApplyError::Invalid("a 3D material is named by its id"))
        );
        assert!(s.apply(&set(None)).is_ok(), "cleared");
        assert!(
            s.apply(&SceneOp::Setting {
                pid: p,
                key: "other".into(),
                value: Some(Value::Text("red".into()))
            })
            .is_ok(),
            "another setting takes any value"
        );
    }

    /// A light's driver is one of the old three beside the constant one (which is no setting).
    #[test]
    fn a_light_driver_is_one_of_the_old_names() {
        use crate::spatial::{LIGHT_DRIVE_KEY, LightDrive};
        let mut s = Scene::new();
        let p = Pid::generate();
        let set = |value: Option<Value>| SceneOp::Setting {
            pid: p,
            key: LIGHT_DRIVE_KEY.into(),
            value,
        };
        for d in [
            LightDrive::Pending,
            LightDrive::Completed,
            LightDrive::Progress,
        ] {
            assert!(s.apply(&set(d.value())).is_ok(), "{d:?}");
            assert_eq!(
                LightDrive::of(s.settings.get(&(p, Text::from(LIGHT_DRIVE_KEY)))),
                d
            );
        }
        assert_eq!(
            s.apply(&set(Some(Value::Text("constant".into())))),
            Err(ApplyError::Invalid(
                "a light driver is pending, completed or progress"
            ))
        );
        assert_eq!(
            s.apply(&set(Some(Value::Int(1)))),
            Err(ApplyError::Invalid(
                "a light driver is pending, completed or progress"
            ))
        );
        assert!(
            s.apply(&set(LightDrive::Constant.value())).is_ok(),
            "constant clears it"
        );
        assert_eq!(
            LightDrive::of(s.settings.get(&(p, Text::from(LIGHT_DRIVE_KEY)))),
            LightDrive::Constant
        );
    }
}
