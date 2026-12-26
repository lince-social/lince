use lince_scene::{
    Arrangement, Content, Pid, PlacementValue, Scene, SceneOp, Text, Value, Visibility,
    WorkspaceValue, op::ApplyError,
};
use std::collections::{BTreeMap, BTreeSet};

pub const KEY: &str = "workspace.temporary";

pub fn is(scene: &Scene, pid: Pid) -> bool {
    matches!(
        scene.settings.get(&(pid, KEY.into())),
        Some(Value::Bool(true))
    )
}

fn marked(settings: &[(Text, Value)]) -> bool {
    settings
        .iter()
        .any(|(k, v)| &**k == KEY && *v == Value::Bool(true))
}

#[derive(Default)]
pub(crate) struct Temporary {
    owners: BTreeMap<Pid, Pid>,
    global: BTreeMap<Text, Pid>,
    closed: BTreeSet<Pid>,
    pub(crate) changes: u64,
}

fn target(op: &SceneOp) -> Option<Pid> {
    use SceneOp::*;
    match op {
        AddWorkspace(n) => Some(n.workspace.pid),
        AddPlacement(n) => Some(n.placement.pid),
        AddGroup { group, .. } | SetGroup(group) => Some(group.pid),
        AddRoom { room, .. } | SetRoom(room) => Some(room.pid),
        SetMaterial(m) => Some(m.pid),
        SetArea(a) => Some(a.pid),
        SetLighting { workspace, .. } => Some(*workspace),
        RemoveWorkspace(pid)
        | RemovePlacement(pid)
        | RemoveRoom(pid)
        | RemoveGroup(pid)
        | RemoveMaterial(pid)
        | Stack { pid, .. }
        | SetWorkspace { pid, .. }
        | SetPlacement { pid, .. }
        | SetSpatial { pid, .. }
        | Setting { pid, .. }
            if *pid != Pid::NIL =>
        {
            Some(*pid)
        }
        _ => None,
    }
}

fn content_ref(content: &Content) -> Option<Pid> {
    match content {
        Content::Portal { workspace } => Some(*workspace),
        Content::Record { owner, .. } => *owner,
        Content::Member { owner, .. } => Some(*owner),
        _ => None,
    }
}

fn visibility_refs(value: Visibility, check: &impl Fn(Pid) -> bool) -> bool {
    match value {
        Visibility::Reveal { trigger, .. } => check(trigger),
        _ => true,
    }
}

fn arrangement_refs(value: &Arrangement, check: &impl Fn(Pid) -> bool) -> bool {
    value.focus.is_none_or(check)
        && value
            .columns
            .iter()
            .flat_map(|column| &column.tiles)
            .flat_map(|tile| &tile.members)
            .copied()
            .all(check)
}

fn value_refs(value: &Value, check: &impl Fn(Pid) -> bool) -> bool {
    match value {
        Value::Pid(id) => check(*id),
        Value::List(values) => values.iter().all(|v| value_refs(v, check)),
        _ => true,
    }
}

const CROSS: ApplyError =
    ApplyError::Invalid("keep the temporary workspace before sharing or moving its contents");

#[derive(Default)]
pub(crate) struct Scope {
    pub(crate) owner: Option<Pid>,
    added: BTreeSet<Pid>,
    pub(crate) discard: bool,
}

impl Temporary {
    pub(crate) fn plan(&self, scene: &Scene, ops: &[SceneOp]) -> Result<Scope, ApplyError> {
        use SceneOp::*;
        let mut scope = Scope::default();
        for op in ops {
            match op {
                AddWorkspace(n) if marked(&n.settings) => {
                    let ws = n.workspace.pid;
                    if ws == Pid::NIL
                        || scene.workspaces.contains_key(&ws)
                        || scene.placements.contains_key(&ws)
                        || scene.groups.contains_key(&ws)
                        || scene.rooms.contains_key(&ws)
                        || scene.materials.contains_key(&ws)
                        || n.settings.iter().filter(|(k, _)| &**k == KEY).count() != 1
                        || scope.owner.replace(ws).is_some()
                    {
                        return Err(CROSS);
                    }
                    scope.added.insert(ws);
                }
                Setting { pid, key, value }
                    if &**key == KEY && (!is(scene, *pid) || value != &Some(Value::Bool(true))) =>
                {
                    return Err(ApplyError::Invalid(
                        "a workspace lifetime is set at creation",
                    ));
                }
                _ => {}
            }
        }
        if self.owners.is_empty() && scope.owner.is_none() {
            return Ok(scope);
        }

        let mut durable = false;
        let replaced: BTreeSet<_> = ops
            .iter()
            .filter_map(|op| match op {
                RemovePlacement(pid) => Some(*pid),
                _ => None,
            })
            .collect();
        for op in ops {
            let (pid, parent) = match op {
                AddPlacement(n) => (n.placement.pid, Some(n.placement.workspace)),
                AddRoom { room, .. } => (room.pid, Some(room.workspace)),
                SetMaterial(m) if !scene.materials.contains_key(&m.pid) => {
                    (m.pid, Some(m.workspace))
                }
                AddGroup { group, .. } => (group.pid, group.parent),
                _ => continue,
            };
            let alias = match op {
                AddPlacement(n) => {
                    (!scene.placements.contains_key(&pid) || replaced.contains(&pid))
                        && scene
                            .placements
                            .get(&pid)
                            .is_none_or(|p| p.workspace == n.placement.workspace)
                        && scene
                            .rooms
                            .get(&pid)
                            .is_none_or(|r| r.workspace == n.placement.workspace)
                }
                AddRoom { room, .. } => {
                    !scene.rooms.contains_key(&pid)
                        && scene
                            .placements
                            .get(&pid)
                            .is_none_or(|p| p.workspace == room.workspace)
                }
                _ => !scene.placements.contains_key(&pid) && !scene.rooms.contains_key(&pid),
            };
            if pid == Pid::NIL
                || !alias
                || scene.workspaces.contains_key(&pid)
                || scene.groups.contains_key(&pid)
                || scene.materials.contains_key(&pid)
            {
                return Err(CROSS);
            }
            scope.added.insert(pid);
            if let Some(parent) = parent {
                if scope.added.contains(&parent) {
                    continue;
                }
                if let Some(&ws) = self.owners.get(&parent) {
                    if scope.owner.replace(ws).is_some_and(|owner| owner != ws) {
                        return Err(CROSS);
                    }
                } else {
                    durable = true;
                }
            }
        }

        for op in ops {
            let Some(pid) = target(op) else { continue };
            if scope.added.contains(&pid) {
                continue;
            }
            match self.owners.get(&pid) {
                Some(&ws) => {
                    if scope.owner.replace(ws).is_some_and(|owner| owner != ws) {
                        return Err(CROSS);
                    }
                    if pid == ws
                        && matches!(op, Setting { key, value: Some(Value::Int(_)), .. } if &**key == "workspace.trashed")
                    {
                        scope.discard = true;
                    }
                }
                None => durable = true,
            }
        }
        if scope
            .owner
            .is_some_and(|ws| self.closed.contains(&ws) || durable)
        {
            return Err(CROSS);
        }
        let reference = |id: Pid| {
            id == Pid::NIL
                || scope.added.contains(&id)
                || self.owners.get(&id).copied() == scope.owner
        };
        if scope.added.iter().any(|id| {
            self.owners
                .get(id)
                .is_some_and(|ws| Some(*ws) != scope.owner)
        }) {
            return Err(CROSS);
        }
        for op in ops {
            let safe = match op {
                Stack { workspace, .. } => reference(*workspace),
                AddPlacement(n) => {
                    reference(n.placement.workspace)
                        && visibility_refs(n.placement.visibility, &reference)
                        && n.placement.group.is_none_or(reference)
                        && n.placement.room.is_none_or(|r| reference(r.room))
                        && content_ref(&n.placement.content).is_none_or(reference)
                        && n.settings.iter().all(|(_, v)| value_refs(v, &reference))
                }
                AddWorkspace(n) => {
                    arrangement_refs(&n.workspace.arrangement, &reference)
                        && n.workspace.z_order.iter().copied().all(reference)
                        && n.settings.iter().all(|(_, v)| value_refs(v, &reference))
                }
                SetWorkspace {
                    value: WorkspaceValue::Arrangement(layout),
                    ..
                } => arrangement_refs(layout, &reference),
                SetPlacement {
                    value: PlacementValue::Visibility(v),
                    ..
                } => visibility_refs(*v, &reference),
                AddGroup { settings, .. } | AddRoom { settings, .. }
                    if !settings.iter().all(|(_, v)| value_refs(v, &reference)) =>
                {
                    false
                }
                SetPlacement {
                    value: PlacementValue::Group(Some(group)),
                    ..
                } => reference(*group),
                SetPlacement {
                    value: PlacementValue::Content(c),
                    ..
                } => content_ref(c).is_none_or(reference),
                SetPlacement {
                    value: PlacementValue::Room(Some(r)),
                    ..
                } => reference(r.room),
                SetGroup(g) | AddGroup { group: g, .. } => g.parent.is_none_or(reference),
                SetRoom(r) | AddRoom { room: r, .. } => {
                    reference(r.workspace) && r.parent.is_none_or(reference)
                }
                SetMaterial(m) => reference(m.workspace),
                SetOutput { .. } if scope.owner.is_some() => false,
                Setting {
                    pid: Pid::NIL,
                    key,
                    value,
                } if scope.owner.is_some() => {
                    let marker = key.starts_with("canvas.receipt.")
                        || key.starts_with("workspace.pending-crossing.")
                        || key.starts_with("workspace.pending-area.");
                    if value.is_none() {
                        marker || &**key == "canvas.action-history"
                    } else {
                        marker
                            && (!scene.settings.contains_key(&(Pid::NIL, key.clone()))
                                || self.global.get(key).copied() == scope.owner)
                            && value.as_ref().is_none_or(|v| value_refs(v, &reference))
                    }
                }
                Setting { value: Some(v), .. } => value_refs(v, &reference),
                _ => true,
            };
            if !safe {
                return Err(CROSS);
            }
        }
        Ok(scope)
    }

    pub(crate) fn register(&mut self, scope: &Scope, ops: &[SceneOp]) {
        if let Some(ws) = scope.owner {
            self.owners.extend(scope.added.iter().map(|pid| (*pid, ws)));
            for op in ops {
                if let SceneOp::Setting {
                    pid: Pid::NIL,
                    key,
                    value: Some(_),
                } = op
                {
                    self.global.insert(key.clone(), ws);
                }
            }
        }
    }

    pub(crate) fn belongs(&self, op: &SceneOp, ws: Pid) -> bool {
        target(op).and_then(|id| self.owners.get(&id)) == Some(&ws)
    }

    pub(crate) fn isolated(&self) -> bool {
        !self.owners.is_empty() || !self.global.is_empty()
    }

    pub(crate) fn persistent(&mut self, op: &SceneOp, local: bool) -> Option<SceneOp> {
        if let SceneOp::Setting {
            pid: Pid::NIL,
            key,
            value,
        } = op
            && self.global.contains_key(key)
        {
            if value.is_none() {
                self.global.remove(key);
            }
            return None;
        }
        if local || target(op).is_some_and(|id| self.owners.contains_key(&id)) {
            return None;
        }
        let mut op = op.clone();
        if let SceneOp::SetOutput {
            output: Some(output),
            ..
        } = &mut op
        {
            if output
                .workspace
                .is_some_and(|ws| self.owners.contains_key(&ws))
            {
                return None;
            }
            output.history.retain(|ws| !self.owners.contains_key(ws));
        }
        Some(op)
    }

    fn strip(&self, scene: &mut Scene, omit: impl Fn(Pid) -> bool) {
        let keep = |id: &Pid| !self.owners.get(id).is_some_and(|&ws| omit(ws));
        scene.workspaces.retain(|id, _| keep(id));
        scene.placements.retain(|id, _| keep(id));
        scene.areas.retain(|id, _| keep(id));
        scene.groups.retain(|id, _| keep(id));
        scene.rooms.retain(|id, _| keep(id));
        scene.materials.retain(|id, _| keep(id));
        scene.spatial.retain(|id, _| keep(id));
        scene.lighting.retain(|id, _| keep(id));
        scene.settings.retain(|(id, _), _| keep(id));
        for output in scene.outputs.values_mut() {
            output.history.retain(keep);
            if output.workspace.is_some_and(|ws| !keep(&ws)) {
                output.workspace = (!output.history.is_empty()).then(|| output.history.remove(0));
            }
        }
    }

    pub(crate) fn project(&self, live: &Scene, keep: Option<Pid>) -> Scene {
        let mut scene = live.clone();
        if self.isolated() {
            self.strip(&mut scene, |ws| Some(ws) != keep);
            scene.settings.retain(|(id, key), _| {
                !(*id == Pid::NIL && self.global.contains_key(key) || &**key == KEY)
            });
        }
        scene
    }

    pub(crate) fn discard(&mut self, scene: &mut Scene, ws: Pid) {
        self.closed.insert(ws);
        self.strip(scene, |id| id == ws);
        self.global.retain(|key, owner| {
            if *owner == ws {
                scene.settings.remove(&(Pid::NIL, key.clone()));
                return key.starts_with("canvas.receipt.");
            }
            true
        });
    }

    pub(crate) fn promote(&mut self, scene: &mut Scene, ws: Pid) {
        scene.settings.remove(&(ws, KEY.into()));
        self.owners.retain(|_, owner| *owner != ws);
    }
}

#[cfg(test)]
mod tests;
