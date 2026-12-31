use super::*;
use lince_scene::{
    Content, Group, NewPlacement, NewWorkspace, Pin, PlacementValue as P,
    Room, RoomMember, RoomRole, Workspace, WorkspaceValue as W, WorldPos, ZAt,
};
use std::collections::BTreeMap;

pub(super) struct Changes {
    pub ops: Vec<SceneOp>,
    pub refresh: Vec<NewItem>,
    pub show: Option<Pid>,
}
fn put(settings: &mut Vec<(Text, Value)>, key: &str, value: Value) {
    settings.retain(|(k, _)| k.as_ref() != key);
    settings.push((key.into(), value));
}
pub(super) fn duplicate_sand(s: &Scene, source: Pid, copy: Pid, changes: &mut Changes) {
    let Some(p) = s.placements.get(&source) else {
        return;
    };
    if !matches!(&p.content,Content::Native{kind} if matches!(&**kind,crate::sands::SQUARE|crate::sands::EDITABLE|crate::sands::TEXT))
    {
        return;
    }
    for op in &mut changes.ops {
        if let SceneOp::AddPlacement(n) = op
            && n.placement.pid == copy
        {
            for (key, v) in s.settings_of(source) {
                if key.starts_with("sand.") || &**key == crate::theme::ITEM_KEY {
                    let value = if &**key == crate::sands::key::LOCAL_TARGET {
                        Value::Pid(Pid::NIL)
                    } else {
                        v.clone()
                    };
                    put(&mut n.settings, key, value);
                }
            }
        }
    }
}

fn room_role(role: api::room::Role) -> RoomRole {
    match role {
        api::room::Role::Content => RoomRole::Content,
        api::room::Role::Floor => RoomRole::Floor,
        api::room::Role::Wall => RoomRole::Wall,
        api::room::Role::Desk => RoomRole::Desk,
        api::room::Role::Computer => RoomRole::Computer,
    }
}
pub(super) fn plan(
    s: &Scene,
    i: &mut snapshot::Index,
    before: &api::Snapshot,
    after: &api::Snapshot,
) -> Result<Changes, String> {
    plan_with_removals(s, i, before, after, &[])
}

pub(super) fn plan_with_removals(
    s: &Scene,
    i: &mut snapshot::Index,
    before: &api::Snapshot,
    after: &api::Snapshot,
    native_removals: &[Pid],
) -> Result<Changes, String> {
    let mut ops = Vec::new();
    let mut refresh_ids = Vec::new();
    let mut visibility = Vec::new();
    let old: BTreeMap<_, _> = before
        .placements
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    let after_ids: BTreeSet<_> = after.placements.iter().map(|p| p.id.as_str()).collect();
    let mut restored = BTreeSet::new();
    for ws in &after.workspaces {
        if let Some(&pid) = i.spaces.get(&ws.id) {
            if s.workspaces
                .get(&pid)
                .is_some_and(|w| w.name.as_ref() != ws.name)
            {
                ops.push(SceneOp::SetWorkspace {
                    pid,
                    value: W::Name(ws.name.as_str().into()),
                });
            }
        } else if let Some(trashed) = s.workspaces.values().find(|w| {
            crate::trash::trashed_at(s, w.pid).is_some()
                && snapshot::workspace_id(s, w.pid) == ws.id
        }) {
            i.spaces.insert(ws.id, trashed.pid);
            restored.insert(trashed.pid);
            ops.push(SceneOp::Setting {
                pid: trashed.pid,
                key: crate::workspace::TRASHED.into(),
                value: None,
            });
            if trashed.name.as_ref() != ws.name {
                ops.push(SceneOp::SetWorkspace {
                    pid: trashed.pid,
                    value: W::Name(ws.name.as_str().into()),
                });
            }
            for &pid in &trashed.z_order {
                if i.items.insert(placement_id(s, pid), pid).is_some() {
                    return Err("Restored placement identity is already in use.".into());
                }
            }
        } else {
            if s.workspaces.len() >= crate::spaces::MAX_PLACED {
                return Err(format!("At most {} workspaces can be kept.", crate::spaces::MAX_PLACED));
            }
            let pid = Pid::generate();
            i.spaces.insert(ws.id, pid);
            ops.push(SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(pid, &ws.name, s.workspaces.len() as i32),
                settings: vec![(
                    "canvas.workspace-id".into(),
                    Value::Int(
                        i64::try_from(ws.id).map_err(|_| "Workspace identity is too large.")?,
                    ),
                )],
            })));
            ops.extend(crate::elements::seed_ops(pid));
        }
        let old = before.workspaces.iter().find(|old| old.id == ws.id);
        if old.is_some_and(|old| old.environment != ws.environment)
            || old.is_none() && !ws.environment.is_empty()
        {
            super::environment::operations(
                i.spaces[&ws.id],
                old.map(|w| &w.environment).unwrap_or(&Default::default()),
                &ws.environment,
                &mut ops,
            )?;
        }
        let previous = old.map(|old| old.dynamics).unwrap_or_default();
        if previous != ws.dynamics {
            ops.extend(crate::workspace::config::operations(
                i.spaces[&ws.id],
                previous,
                ws.dynamics,
            )?);
        }
        if old.map_or_else(
            || ws.style != api::style::Style::default(),
            |old| old.style != ws.style,
        ) {
            crate::theme::layer(&ws.style)?;
            let json = serde_json::to_string(&ws.style).map_err(|e| e.to_string())?;
            ops.push(SceneOp::Setting {
                pid: i.spaces[&ws.id],
                key: crate::theme::WORKSPACE_KEY.into(),
                value: Some(Value::Text(json.into())),
            });
        }
    }
    for a in &after.placements {
        i.items.entry(a.id.clone()).or_insert_with(Pid::generate);
    }
    for a in &after.placements {
        if let Some(target) = &a.metadata.target
            && !after
                .placements
                .iter()
                .any(|p| &p.id == target && p.workspace == a.workspace && p.id != a.id)
        {
            return Err("A local control must stay with its target.".into());
        }
    }
    let mut room_removals = Vec::new();
    for b in &before.placements {
        if after_ids.contains(b.id.as_str())
            || !after.workspaces.iter().any(|w| w.id == b.workspace)
        {
            continue;
        }
        let pid = i.items[&b.id];
        if !s.placements.contains_key(&pid) && s.rooms.contains_key(&pid) {
            room_removals.push(SceneOp::RemoveRoom(pid));
            continue;
        }
        let p = s.placements.get(&pid).ok_or("Placement disappeared.")?;
        if snapshot::protected(s, p)
            && !(native_removals.contains(&pid)
                && matches!(&p.content, Content::Native { kind }
                    if crate::store::KINDS.iter().any(|entry| entry.kind == kind.as_ref())))
        {
            return Err("Close this managed placement in its own component.".into());
        }
        ops.push(SceneOp::RemovePlacement(pid));
        if s.rooms.contains_key(&pid) {
            room_removals.push(SceneOp::RemoveRoom(pid));
        }
    }
    for a in &after.placements {
        let b = old.get(a.id.as_str());
        let pid = i.items[&a.id];
        if b.and_then(|p| p.metadata.room.as_ref()) == a.metadata.room.as_ref() {
            continue;
        }
        if let Some(r) = &a.metadata.room {
            let previous = s.rooms.get(&pid);
            let room = Box::new(Room {
                pid,
                workspace: i.spaces[&a.workspace],
                name: r.name.as_str().into(),
                home: WorldPos::from_units(snapshot::axis(r.home.position)),
                home_orient: snapshot::rotation(r.home.rotation).map(|v| v as f32),
                ambient: if r.ambient_enabled {
                    previous.map_or([1.; 4], |r| {
                        let mut ambient = r.ambient;
                        if ambient[3] == 0. {
                            ambient[3] = 1.;
                        }
                        ambient
                    })
                } else {
                    [0.; 4]
                },
                parent: None,
            });
            ops.push(if previous.is_some() {
                SceneOp::SetRoom(room)
            } else {
                SceneOp::AddRoom {
                    room,
                    settings: Vec::new(),
                }
            });
        } else if s.rooms.contains_key(&pid) {
            room_removals.push(SceneOp::RemoveRoom(pid));
        }
    }
    for a in &after.placements {
        let b = old.get(a.id.as_str()).copied();
        if b == Some(a) {
            continue;
        }
        let pid = i.items[&a.id];
        let ws = i.spaces[&a.workspace];
        let previous = s.placements.get(&pid);
        if b.is_none() && previous.is_some() && restored.contains(&ws) {
            continue;
        }
        if b.is_none() && previous.is_some() {
            return Err("Placement identity is in use.".into());
        }
        let rebuild = previous.is_none() || b.is_none_or(|old| old.component != a.component);
        if rebuild && previous.is_some_and(|p| snapshot::protected(s, p)) {
            return Err("This component owns a draft or a protected placement.".into());
        }
        let mut item = if rebuild {
            factories::build(&a.component, pid, ws, &a.geometry)?
        } else {
            saved(s, pid).ok_or("Placement disappeared.")?
        };
        if rebuild
            && crate::store::store_relation(s, pid)
            && let Some(old) = b
            && let (
                api::Component::Native { kind: from, .. },
                api::Component::Native { kind: to, .. },
            ) = (
                api::authoring::base(&old.component),
                api::authoring::base(&a.component),
            )
            && from == to
            && matches!(item.placement.content, Content::Area)
            && item
                .settings
                .iter()
                .any(|(key, _)| key.as_ref() == crate::records::AREA_PROTEIN)
        {
            let mut retained = saved(s, pid).ok_or("The Relation graph disappeared.")?;
            for (key, value) in item.settings {
                if matches!(key.as_ref(), COMPONENT | crate::records::AREA_PROTEIN) {
                    put(&mut retained.settings, &key, value);
                }
            }
            item = retained;
        }
        if rebuild
            && let (Some(old), Some(original)) = (b, previous)
            && matches!(&original.content, Content::Native {kind} if matches!(kind.as_ref(), "composition" | balloon::KIND))
            && matches!(&item.placement.content, Content::Native {kind} if kind.as_ref() == balloon::KIND)
            && api::authoring::base(&old.component) == api::authoring::base(&a.component)
        {
            let mut retained = saved(s, pid).ok_or("Composition owner is unavailable.")?;
            for (key, value) in item.settings {
                put(&mut retained.settings, &key, value);
            }
            item = retained;
        }
        if rebuild
            && previous.is_some_and(|p| p.content == item.placement.content)
            && matches!(&item.placement.content,Content::Native{kind} if matches!(&**kind,crate::sands::SQUARE|crate::sands::EDITABLE|crate::sands::TEXT))
        {
            for (key, v) in s.settings_of(pid) {
                if (key.starts_with("sand.") || &**key == crate::theme::ITEM_KEY)
                    && !item.settings.iter().any(|(k, _)| k == key)
                {
                    item.settings.push((key.clone(), v.clone()));
                }
            }
        }
        if rebuild
            && previous.is_some_and(|p| p.content == item.placement.content)
            && let Some(old) = b
            && let Content::Native { kind } = &item.placement.content
            && let (
                api::Component::Native {
                    settings: before,
                    bindings: left,
                    ..
                },
                api::Component::Native {
                    settings: after,
                    bindings: right,
                    ..
                },
            ) = (
                api::authoring::base(&old.component),
                api::authoring::base(&a.component),
            )
            && left == right
            && before.keys().all(|key| after.contains_key(key))
        {
            let mut merged: Vec<_> = s
                .settings_of(pid)
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            let changed = after
                .iter()
                .filter(|(key, value)| before.get(*key) != Some(*value))
                .map(|(key, _)| factories::saved_key(kind, key))
                .collect::<BTreeSet<_>>();
            if changed
                .iter()
                .all(|key| item.settings.iter().any(|(k, _)| k.as_ref() == *key))
            {
                for (key, value) in &item.settings {
                    if key.as_ref() == COMPONENT || changed.contains(key.as_ref()) {
                        put(&mut merged, key, value.clone());
                    }
                }
                item.settings = merged;
            }
        }
        let m = &a.metadata;
        if !m.paint.is_empty()
            && (!matches!(&item.placement.content, Content::Native {kind}
                if crate::theme::live::supported(kind))
                || previous.is_some_and(|p| snapshot::protected(s, p)))
        {
            return Err("Bind paint only on a locally editable Sand.".into());
        }
        if b.and_then(|old| old.metadata.target.as_ref()) != m.target.as_ref() {
            if !matches!(&item.placement.content, Content::Native {kind}
                if matches!(kind.as_ref(), crate::sands::SQUARE | crate::sands::TEXT | crate::sands::EDITABLE))
                || previous.is_some_and(|p| snapshot::protected(s, p))
            {
                return Err("Only an editable Sand can control another Sand.".into());
            }
            let target = if let Some(name) = &m.target {
                let target = after
                    .placements
                    .iter()
                    .find(|other| &other.id == name)
                    .ok_or("The target Sand is missing.")?;
                if target.id == a.id
                    || target.workspace != a.workspace
                    || !matches!(api::authoring::base(&target.component),api::Component::Native {kind,..}
                        if matches!(kind.as_str(),"square"|"text-sand"|"editable-sand"))
                    || s.placements
                        .get(&i.items[name])
                        .is_some_and(|p| snapshot::protected(s, p))
                {
                    return Err("Choose another editable Sand in this workspace.".into());
                }
                i.items[name]
            } else {
                Pid::NIL
            };
            put(
                &mut item.settings,
                crate::sands::key::LOCAL_TARGET,
                Value::Pid(target),
            );
            if !rebuild {
                refresh_ids.push(pid);
            }
        }
        if b.is_none_or(|prev| prev.metadata.tokens != m.tokens) && !m.tokens.is_empty()
            || b.is_some_and(|prev| {
                !prev.metadata.tokens.is_empty() && (rebuild || m.tokens.is_empty())
            })
        {
            if previous.is_some_and(|p| snapshot::protected(s, p)) {
                return Err("This managed placement cannot be restyled.".into());
            }
            let tokens = crate::theme::overrides(&m.tokens)?;
            let json = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
            put(
                &mut item.settings,
                crate::theme::ITEM_KEY,
                Value::Text(json.into()),
            );
        }
        if matches!(&item.placement.content, Content::Empty)
            && m.room.is_none()
            && matches!(api::authoring::base(&a.component),api::Component::Native{kind,..} if kind=="room")
        {
            return Err("A room placement needs a name, a home pose and ambient settings.".into());
        }
        let group = if let Some(name) = &a.group {
            if let Some(&g) = i.groups.get(name) {
                Some(g)
            } else {
                let g = Pid::generate();
                i.groups.insert(name.clone(), g);
                ops.push(SceneOp::AddGroup {
                    group: Box::new(Group {
                        pid: g,
                        parent: None,
                        name: Some(name.as_str().into()),
                        orientation: None,
                    }),
                    settings: vec![("canvas.group-id".into(), Value::Text(name.as_str().into()))],
                });
                Some(g)
            }
        } else {
            None
        };
        let p = &mut item.placement;
        p.workspace = ws;
        if b.and_then(|old| old.metadata.visibility.as_ref()) != m.visibility.as_ref() {
            use api::declaration::Visibility as Rule;
            use lince_scene::Visibility;
            if previous.is_some_and(|p| snapshot::protected(s, p))
                || !matches!(&p.content,Content::Native{kind} if matches!(kind.as_ref(),crate::sands::TEXT|crate::sands::EDITABLE|crate::sands::SQUARE))
            {
                return Err("Only exposed Sands allow changes to visibility.".into());
            }
            let rule = match &m.visibility {
                None => Visibility::Always,
                Some(Rule::EditMode) => Visibility::EditMode,
                Some(Rule::OnDemand) => Visibility::OnDemand,
                Some(Rule::Reveal { trigger, hide_ms }) => {
                    let trigger = *i.items.get(trigger).ok_or("Missing reveal trigger.")?;
                    if s.placements
                        .get(&trigger)
                        .is_some_and(|p| snapshot::protected(s, p))
                    {
                        return Err("Choose an exposed reveal trigger.".into());
                    }
                    Visibility::Reveal {
                        trigger,
                        hide_ms: *hide_ms,
                    }
                }
            };
            visibility.push(SceneOp::SetPlacement {
                pid,
                value: P::Visibility(rule),
            });
        }
        p.pos = WorldPos::from_units([
            a.geometry.position[0],
            a.geometry.position[1],
            m.spatial.elevation,
        ]);
        if let Some(light) = &m.light
            && b.is_some_and(|old| {
                old.metadata
                    .light
                    .as_ref()
                    .is_none_or(|l| l.position != light.position)
            })
        {
            p.pos = WorldPos::from_units(snapshot::axis(light.position));
        }
        p.natural = a.geometry.size.map(|v| v as f32);
        p.depth = m.spatial.depth.unwrap_or(item::DEFAULT_DEPTH) as f32;
        p.layer = u8::try_from(m.order).map_err(|_| "Use a layer from 0 to 255.")?;
        p.orientation = match (previous, b) {
            (Some(original), Some(old)) if old.metadata.spatial.rotation == m.spatial.rotation => {
                original.orientation
            }
            _ => Some(snapshot::rotation(m.spatial.rotation).map(|x| x as f32)),
        };
        p.pin = m.pinned.as_ref().map(|pin| Pin {
            anchor: pin.anchor.map(|n| n as f32),
            offset: pin.offset.map(|n| n as f32),
            scale: pin.scale as f32,
        });
        if m.layout_flags.contains(&api::LayoutFlag::CameraBound)
            && !matches!(p.content, Content::Area)
        {
            return Err("Only a drawn Area can follow the camera.".into());
        }
        p.flags = layout::flags(previous.map_or(p.flags, |p| p.flags), m);
        p.group = group;
        p.room = m
            .room_member
            .as_ref()
            .map(|member| -> Result<_, String> {
                Ok(RoomMember {
                    room: *i.items.get(&member.room).ok_or("Room no longer exists.")?,
                    role: room_role(member.role),
                })
            })
            .transpose()?;
        put(
            &mut item.settings,
            SAVED_ID,
            Value::Text(a.id.as_str().into()),
        );
        put(
            &mut item.settings,
            METADATA,
            Value::Text(serde_json::to_string(m).map_err(|e| e.to_string())?.into()),
        );
        if let Some(prev) = previous {
            if prev.workspace != ws {
                if lince_journal::temporary::is(s, ws)
                    || lince_journal::temporary::is(s, prev.workspace)
                {
                    return Err("Keep temporary workspaces before moving their contents.".into());
                }
                s.can_move(pid, ws).map_err(|e| e.to_string())?;
                ops.push(SceneOp::Stack {
                    pid,
                    workspace: ws,
                    at: ZAt::Top,
                });
            }
            if rebuild {
                if matches!(p.content, Content::Area) != matches!(prev.content, Content::Area) {
                    ops.push(SceneOp::RemovePlacement(pid));
                    ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                        placement: p.clone(),
                        area: item.area.clone(),
                        settings: item.settings.clone(),
                        at: ZAt::Top,
                    })));
                    continue;
                }
                for (key, _) in s
                    .settings_of(pid)
                    .filter(|(k, _)| !item.settings.iter().any(|(new, _)| new == *k))
                {
                    if !matches!(
                        key.as_ref(),
                        "backend.slot" | "backend.area" | "3d.material"
                    ) {
                        ops.push(SceneOp::Setting {
                            pid,
                            key: key.clone(),
                            value: None,
                        });
                    }
                }
                refresh_ids.push(pid);
            }
            if let Some(area) = item
                .area
                .as_ref()
                .filter(|area| s.areas.get(&pid) != Some(*area))
            {
                ops.push(SceneOp::SetArea(Box::new(area.clone())));
            }
            macro_rules! field {
                ($f:ident,$v:ident) => {
                    if prev.$f != p.$f {
                        ops.push(SceneOp::SetPlacement {
                            pid,
                            value: P::$v(p.$f.clone()),
                        });
                    }
                };
            }
            field!(pos, Pos);
            field!(natural, Natural);
            field!(depth, Depth);
            field!(flags, Flags);
            field!(pin, Pin);
            field!(layer, Layer);
            field!(group, Group);
            field!(orientation, Orientation);
            field!(room, Room);
            field!(summary, Summary);
            field!(content, Content);
            let derived = Value::Text(uid("placement", pid).into());
            for (key, value) in &item.settings {
                let implied = key.as_ref() == SAVED_ID
                    && *value == derived
                    && !s.settings.contains_key(&(pid, key.clone()));
                if !implied && s.settings.get(&(pid, key.clone())) != Some(value) {
                    ops.push(SceneOp::Setting {
                        pid,
                        key: key.clone(),
                        value: Some(value.clone()),
                    });
                }
            }
        } else {
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p.clone(),
                area: item.area.clone(),
                settings: item.settings.clone(),
                at: ZAt::Top,
            })));
        }
        if matches!(p.content, Content::Model { .. } | Content::Splat { .. })
            && !s.spatial.contains_key(&pid)
        {
            ops.push(SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(lince_scene::spatial::Spatial::Instance(
                    Default::default(),
                ))),
            });
        }
        if matches!(p.content, Content::Light) && m.light.is_none() && !s.spatial.contains_key(&pid)
        {
            ops.push(SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(lince_scene::spatial::Spatial::Light(
                    Default::default(),
                ))),
            });
        }
        if b.is_none_or(|b| b.metadata.material != m.material || b.metadata.light != m.light) {
            appearance(s, p, m, &mut ops)?;
        }
    }

    for w in &before.workspaces {
        if !after.workspaces.iter().any(|n| n.id == w.id) {
            let ws = i.spaces[&w.id];
            ops.push(SceneOp::Setting {
                pid: ws,
                key: crate::workspace::TRASHED.into(),
                value: Some(Value::Int(nucleus::operation::now_ms() as i64)),
            });
        }
    }
    kanban::expand(s, i, before, after, &mut ops, &mut refresh_ids)?;
    ops.extend(visibility);
    ops.extend(room_removals);
    for ws in &after.workspaces {
        let old = before
            .workspaces
            .iter()
            .find(|w| w.id == ws.id)
            .and_then(|w| w.tiling.as_ref());
        if old == ws.tiling.as_ref() {
            continue;
        }
        let pid = i.spaces[&ws.id];
        let current = s.workspaces.get(&pid).map(|w| &w.arrangement);
        let layout = tiling::restore(current, ws.tiling.as_ref(), &i.items)?;
        ops.push(SceneOp::SetWorkspace {
            pid,
            value: W::Arrangement(Box::new(layout)),
        });
    }
    let mut trial = s.clone();
    for op in &ops {
        trial.apply(op).map_err(|e| e.to_string())?;
    }
    Ok(Changes {
        ops,
        refresh: refresh_ids
            .into_iter()
            .filter_map(|pid| saved(&trial, pid))
            .collect(),
        show: (before.active_workspace != after.active_workspace)
            .then(|| i.spaces[&after.active_workspace]),
    })
}

fn appearance(
    s: &Scene,
    p: &lince_scene::Placement,
    m: &api::Metadata,
    ops: &mut Vec<SceneOp>,
) -> Result<(), String> {
    use lince_scene::spatial::{self, MaterialSpec, Texture};
    let pid = p.pid;
    if let Some(a) = &m.material {
        if a.repeat[0] != a.repeat[1] {
            return Err("This material uses one repeat count on both axes.".into());
        }
        let existing = s
            .settings
            .get(&(pid, spatial::MATERIAL_KEY.into()))
            .and_then(|v| {
                if let Value::Pid(id) = v {
                    Some(*id)
                } else {
                    None
                }
            });
        let id = existing
            .filter(|id| {
                s.settings.iter().all(|((owner, key), val)| {
                    *owner == pid
                        || key.as_ref() != spatial::MATERIAL_KEY
                        || val != &Value::Pid(*id)
                })
            })
            .unwrap_or_else(Pid::generate);
        let mut spec = existing
            .and_then(|id| s.materials.get(&id))
            .cloned()
            .unwrap_or_else(|| MaterialSpec::new(id, p.workspace));
        spec.pid = id;
        spec.colour = a.color;
        spec.lit = a.lit;
        spec.repeat = a.repeat[0];
        spec.roughness = a.roughness;
        spec.metallic = a.metallic;
        spec.emissive = a.emissive;
        spec.cast_shadows = a.cast_shadows;
        spec.receive_shadows = a.receive_shadows;
        spec.texture = match &a.texture {
            api::appearance::Texture::Plain => Texture::Plain,
            api::appearance::Texture::Grain => Texture::Grain,
            api::appearance::Texture::Tiles => Texture::Tiles { grout: 0.05 },
            api::appearance::Texture::Brushed => Texture::Brushed,
            api::appearance::Texture::Asset { id } => Texture::Asset(id.as_str().into()),
        };
        ops.push(SceneOp::SetMaterial(Box::new(spec)));
        ops.push(SceneOp::Setting {
            pid,
            key: spatial::MATERIAL_KEY.into(),
            value: Some(Value::Pid(id)),
        });
    } else if s
        .settings
        .contains_key(&(pid, spatial::MATERIAL_KEY.into()))
    {
        ops.push(SceneOp::Setting {
            pid,
            key: spatial::MATERIAL_KEY.into(),
            value: None,
        });
    }
    if let Some(light) = &m.light {
        if !matches!(p.content, Content::Light) {
            return Err("Choose a light placement to edit its light.".into());
        }
        let spec = spatial::LightSpec {
            enabled: light.enabled,
            colour: light.color,
            intensity: light.intensity,
            range: light.range,
            shadow: light.shadows.resolution(),
            ..match s.spatial.get(&pid) {
                Some(spatial::Spatial::Light(l)) => l.clone(),
                _ => Default::default(),
            }
        };
        ops.push(SceneOp::SetSpatial {
            pid,
            spatial: Some(Box::new(spatial::Spatial::Light(spec))),
        });
    }
    Ok(())
}
