use std::sync::Arc;

use super::{State, undo::undo_placements};
use crate::{
    canvas::{
        Component, MAX_PLACEMENTS, Mutation, Placement, Snapshot, Workspace, authoring, room,
    },
    performance,
    terrain::Anchor,
};

fn part_paint<'a>(
    edits: &'a authoring::Edits,
    name: &str,
    part: &str,
) -> Option<(Option<authoring::TokenValue>, Option<&'a str>)> {
    let edit = edits.parts.get(part)?;
    let keys: &[&str] = match name {
        "SandBackground" => &["background", "Background", "BackgroundColor"],
        "SandBorder" => &["border", "BorderColor"],
        _ => return None,
    };
    let usage = edit.token_uses.get(keys[0]).map(String::as_str);
    let value = keys.iter().find_map(|key| edit.tokens.get(*key))
        .or_else(|| usage.and_then(|source| edit.tokens.get(source)))
        .copied();
    (value.is_some() || usage.is_some()).then_some((value, usage))
}

fn replace_component(item: &mut Placement, component: Component) {
    if !item.metadata.paint.is_empty() {
        let before = authoring::edits_ref(&item.component);
        let after = authoring::edits_ref(&component);
        let replaced = authoring::base(&item.component) != authoring::base(&component);
        for (name, paint) in &mut item.metadata.paint {
            if replaced || ["root", "root/0", "face"].iter().any(|part| {
                before.and_then(|e| part_paint(e, name, part))
                    != after.and_then(|e| part_paint(e, name, part))
            }) {
                paint.paused = true;
            }
        }
    }
    item.component = component;
}

impl State {
    pub(super) fn apply(
        &self,
        next: &mut Arc<Snapshot>,
        mutation: &Mutation,
    ) -> Result<(Vec<String>, Option<u64>), String> {
        if let Mutation::Undo { receipt } = mutation {
            let previous = self
                .retained_receipt(receipt)
                .filter(|r| !r.restored)
                .ok_or("The undo receipt is no longer retained.")?;
            if previous.receipt.revision != next.revision {
                return Err(
                    "Undo would overwrite later changes; inspect the current canvas first.".into(),
                );
            }
            let revision = next.revision;
            *next = Arc::clone(&previous.before);
            Arc::make_mut(next).revision = revision;
            performance::add("canvas-mutation-snapshots-copied", 1);
            return Ok((
                previous.receipt.affected_placements.clone(),
                Some(next.active_workspace),
            ));
        }
        if let Mutation::Batch { mutations } = mutation {
            let mut affected = std::collections::BTreeSet::new();
            let mut workspaces = std::collections::BTreeSet::new();
            let creating = matches!(mutations.first(), Some(Mutation::CreateWorkspace { .. }));
            for member in mutations {
                let mut resolved;
                let member = if creating {
                    resolved = member.clone();
                    match &mut resolved {
                        Mutation::SetTheme { workspace, .. }
                        | Mutation::SetTiling { workspace, .. }
                        | Mutation::SetEnvironment { workspace, .. }
                        | Mutation::SetDynamics { workspace, .. }
                        | Mutation::DefineTheme { workspace, .. }
                        | Mutation::SetToken { workspace, .. }
                        | Mutation::AddWithMetadata { workspace, .. } => {
                            *workspace = self.next_workspace_id
                        }
                        _ => (),
                    }
                    &resolved
                } else {
                    member
                };
                let (placements, workspace) = self.apply(next, member)?;
                affected.extend(placements);
                workspaces.extend(workspace);
                if affected.len() > MAX_PLACEMENTS {
                    return Err("A batch can change at most 256 placements.".into());
                }
            }
            let workspace = if workspaces.len() == 1 {
                workspaces.pop_first()
            } else {
                None
            };
            return Ok((affected.into_iter().collect(), workspace));
        }
        if Arc::strong_count(next) > 1 {
            performance::add("canvas-mutation-snapshots-copied", 1);
        }
        let next = Arc::make_mut(next);
        let require_workspace = |id| {
            if next.workspaces.iter().any(|w| w.id == id) {
                Ok(())
            } else {
                Err("The workspace no longer exists.")
            }
        };
        match mutation {
            Mutation::Batch { .. } => unreachable!(),
            Mutation::OwnerEdit { .. } => Err("Use the registered local editor.".into()),
            Mutation::CreateFrom { .. } => {
                Err("Expand the workspace definition before activation.".into())
            }
            Mutation::SetTiling { workspace, layout } => {
                let space = next
                    .workspaces
                    .iter_mut()
                    .find(|space| space.id == *workspace)
                    .ok_or("Workspace unavailable.")?;
                let touched = space
                    .tiling
                    .iter()
                    .chain(layout.iter())
                    .flat_map(|tiling| tiling.members())
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>();
                if touched.len() > MAX_PLACEMENTS {
                    return Err("A tiling edit can affect at most 256 items.".into());
                }
                space.tiling.clone_from(layout);
                Ok((touched.into_iter().collect(), Some(*workspace)))
            }
            Mutation::SetEnvironment { workspace, value } => {
                next.workspaces
                    .iter_mut()
                    .find(|space| space.id == *workspace)
                    .ok_or("Workspace unavailable.")?
                    .environment
                    .clone_from(value);
                Ok((vec![], Some(*workspace)))
            }
            Mutation::SetDynamics { workspace, value } => {
                next.workspaces
                    .iter_mut()
                    .find(|space| space.id == *workspace)
                    .ok_or("Workspace unavailable.")?
                    .dynamics = *value;
                Ok((vec![], Some(*workspace)))
            }
            Mutation::SetTheme { workspace, value } => {
                next.style_mut(*workspace)?.theme = value.clone();
                Ok((vec![], Some(*workspace)))
            }
            Mutation::DefineTheme {
                workspace,
                name,
                theme,
            } => {
                let themes = &mut next.style_mut(*workspace)?.themes;
                if let Some(theme) = theme {
                    themes.insert(name.clone(), theme.clone());
                } else {
                    themes.remove(name).ok_or("Unknown workspace theme.")?;
                }
                Ok((vec![], Some(*workspace)))
            }
            Mutation::SetPaint {
                workspace,
                placement,
                token,
                binding,
            } => {
                let item = find(next, placement)?;
                if item.workspace != *workspace {
                    return Err("This placement belongs to a different workspace.".into());
                }
                if let Some(binding) = binding {
                    if !binding.paused && authoring::edits_ref(&item.component).is_some_and(|edits| {
                        ["root", "root/0", "face"].iter().any(|part| part_paint(edits, token, part).is_some())
                    }) {
                        return Err("Inherit the part color before resuming live paint.".into());
                    }
                    item.metadata.paint.insert(token.clone(), binding.clone());
                } else if item.metadata.paint.remove(token).is_none() {
                    return Err("This property has no paint binding.".into());
                }
                Ok((vec![placement.clone()], Some(*workspace)))
            }
            Mutation::SetToken {
                workspace,
                placement,
                theme,
                token,
                value,
            } => {
                let tokens = if let Some(id) = placement {
                    let item = find(next, id)?;
                    if item.workspace != *workspace {
                        return Err("This placement belongs to a different workspace.".into());
                    }
                    if let Some(paint) = item.metadata.paint.get_mut(token) {
                        paint.paused = true;
                    }
                    &mut item.metadata.tokens
                } else {
                    let style = next.style_mut(*workspace)?;
                    match theme {
                        Some(name) => {
                            &mut style
                                .themes
                                .get_mut(name)
                                .ok_or("Unknown workspace theme.")?
                                .tokens
                        }
                        None => &mut style.tokens,
                    }
                };
                if let Some(value) = value {
                    tokens.insert(token.clone(), value.clone());
                } else {
                    tokens
                        .remove(token)
                        .ok_or("This token already inherits its value.")?;
                }
                Ok((placement.iter().cloned().collect(), Some(*workspace)))
            }
            Mutation::SetSetting {
                placement,
                key,
                value,
            } => {
                let selected = find(next, placement)?;
                let base = match &mut selected.component {
                    Component::Authored { base, .. } => base.as_mut(),
                    base => base,
                };
                let Component::Native { settings, kind, .. } = base else {
                    return Err("Choose a component with registered settings.".into());
                };
                if self
                    .registry
                    .iter()
                    .find(|d| d.kind == *kind)
                    .and_then(|d| d.settings.get(key))
                    .is_none_or(|field| matches!(field, crate::canvas::Setting::Text { .. }))
                {
                    return Err(
                        "Use Configure for text and settings that may contain bindings.".into(),
                    );
                }
                settings.insert(key.clone(), value.clone());
                base.validate(&self.registry, true)?;
                Ok((vec![placement.clone()], Some(selected.workspace)))
            }
            Mutation::SetRoomMembers { members } => {
                if members.is_empty() || members.len() > MAX_PLACEMENTS {
                    return Err("Assign between one and 256 room members at a time.".into());
                }
                let mut workspace = None;
                for (id, member) in members {
                    let selected = find(next, id)?;
                    if workspace.is_some_and(|workspace| workspace != selected.workspace) {
                        return Err("A room assignment stays within one workspace.".into());
                    }
                    workspace = Some(selected.workspace);
                    selected.metadata.room_member = member.clone();
                }
                Ok((members.keys().cloned().collect(), workspace))
            }
            Mutation::Rebind { placement, records } => {
                let selected = find(next, placement)?;
                let component = authoring::rebind(&selected.component, records)?;
                component.validate(&self.registry, true)?;
                replace_component(selected, component);
                Ok((vec![placement.clone()], Some(selected.workspace)))
            }
            Mutation::Patch { placement, changes } => {
                let selected = find(next, placement)?;
                let mut edits = authoring::edits(&selected.component);
                for change in changes {
                    edits.apply(change)?;
                }
                if let Some(geometry) = edits
                    .parts
                    .get("root")
                    .and_then(|part| part.geometry.clone())
                {
                    selected.geometry = geometry;
                }
                for (dimension, token) in selected.geometry.size.iter_mut().zip(["Width", "Height"])
                {
                    if let Some(authoring::TokenValue::Number(value)) = edits
                        .parts
                        .get("root")
                        .and_then(|part| part.tokens.get(token))
                    {
                        *dimension = f64::from(*value);
                    }
                }
                if edits.size.is_some() {
                    edits.size = Some(selected.geometry.size);
                }
                let component = Component::Authored {
                    base: Box::new(authoring::base(&selected.component).clone()),
                    edits,
                };
                component.validate_snapshot(&self.registry)?;
                replace_component(selected, component);
                Ok((vec![placement.clone()], Some(selected.workspace)))
            }
            Mutation::Duplicate {
                placement,
                copy,
                workspace,
                position,
            } => {
                require_workspace(*workspace)?;
                if next.placements.iter().any(|item| &item.id == copy) {
                    return Err("The copy identity is already used.".into());
                }
                let mut duplicate = find(next, placement)?.clone();
                let old_position = duplicate.geometry.position;
                duplicate.id = copy.clone();
                duplicate.workspace = *workspace;
                duplicate.geometry.position = *position;
                if let Some(binding) = &mut duplicate.metadata.binding {
                    binding.translate([
                        position[0] - old_position[0],
                        0.0,
                        position[1] - old_position[1],
                    ]);
                }
                duplicate.group = None;
                duplicate.metadata.target = None;
                for paint in duplicate.metadata.paint.values_mut() {
                    paint.paused = true;
                }
                if matches!(
                    duplicate.metadata.visibility,
                    Some(crate::canvas::declaration::Visibility::Reveal { .. })
                ) {
                    duplicate.metadata.visibility =
                        Some(crate::canvas::declaration::Visibility::OnDemand);
                }
                duplicate.selected = false;
                duplicate.metadata.attachment = None;
                duplicate.metadata.group_pose = None;
                duplicate.metadata.room_member = None;
                if let Some(room) = &mut duplicate.metadata.room {
                    room.home.position = [
                        position[0],
                        duplicate.metadata.spatial.elevation,
                        position[1],
                    ];
                }
                next.placements.push(duplicate);
                Ok((vec![copy.clone()], Some(*workspace)))
            }
            Mutation::Group { placements, group } => {
                let mut workspace = None;
                for id in placements {
                    let selected = find(next, id)?;
                    if workspace.is_some_and(|workspace| workspace != selected.workspace) {
                        return Err("A transform group stays within one workspace.".into());
                    }
                    workspace = Some(selected.workspace);
                    selected.group = group.clone();
                    selected.metadata.group_pose = None;
                }
                Ok((placements.clone(), workspace))
            }
            Mutation::Add {
                placement,
                workspace,
                component,
                geometry,
            }
            | Mutation::AddWithMetadata {
                placement,
                workspace,
                component,
                geometry,
                ..
            } => {
                require_workspace(*workspace)?;
                component.validate(&self.registry, false)?;
                if next.placements.iter().any(|p| &p.id == placement) {
                    return Err("The placement ID is already used.".into());
                }
                next.placements.push(Placement {
                    id: placement.clone(),
                    workspace: *workspace,
                    component: component.clone(),
                    geometry: geometry.clone(),
                    selected: false,
                    group: None,
                    metadata: match mutation {
                        Mutation::AddWithMetadata { metadata, .. } => metadata.clone(),
                        _ => Default::default(),
                    },
                });
                Ok((vec![placement.clone()], Some(*workspace)))
            }
            Mutation::Configure {
                placement,
                component,
            } => {
                component.validate(&self.registry, true)?;
                let selected = find(next, placement)?;
                if selected.component.origin().is_some()
                    && selected.component.origin() != component.origin()
                {
                    return Err(
                        "A Fiote composition must retain its protected host and origin.".into(),
                    );
                }
                replace_component(selected, component.clone());
                Ok((vec![placement.clone()], Some(selected.workspace)))
            }
            Mutation::SetMetadata {
                placement,
                metadata,
            } => {
                let selected = find(next, placement)?;
                let projected_pose = (
                    selected.metadata.spatial.elevation,
                    selected.metadata.spatial.rotation,
                );
                if selected.metadata.paint != metadata.paint {
                    return Err("Use SetPaint to change one paint binding.".into());
                }
                let previous = std::mem::replace(&mut selected.metadata, metadata.clone());
                for (token, paint) in &mut selected.metadata.paint {
                    if previous.paint.contains_key(token)
                        && previous.tokens.get(token) != metadata.tokens.get(token)
                    {
                        paint.paused = true;
                    }
                }
                if selected.metadata.room_member.is_some() {
                    selected.metadata.spatial.elevation = projected_pose.0;
                    selected.metadata.spatial.rotation = projected_pose.1;
                }
                Ok((vec![placement.clone()], Some(selected.workspace)))
            }
            Mutation::Stack { placement, above } => {
                let from = next
                    .placements
                    .iter()
                    .position(|p| p.id == *placement)
                    .ok_or("The placement no longer exists.")?;
                let item = next.placements.remove(from);
                let workspace = item.workspace;
                let at = if let Some(anchor) = above {
                    next.placements
                        .iter()
                        .position(|p| p.id == *anchor && p.workspace == workspace)
                        .ok_or("Choose a stacking anchor in the same workspace.")?
                        + 1
                } else {
                    next.placements
                        .iter()
                        .position(|p| p.workspace == workspace)
                        .unwrap_or(from)
                };
                next.placements.insert(at, item);
                Ok((vec![placement.clone()], Some(workspace)))
            }
            Mutation::Move {
                placement,
                workspace,
                position,
            } => {
                require_workspace(*workspace)?;
                room::relocalize_move(&mut next.placements, placement, *position)?;
                let selected = find(next, placement)?;
                if let Some(binding) = &mut selected.metadata.binding {
                    binding.translate([
                        position[0] - selected.geometry.position[0],
                        0.0,
                        position[1] - selected.geometry.position[1],
                    ]);
                }
                selected.workspace = *workspace;
                selected.geometry.position = *position;
                if let Component::Authored { edits, .. } = &mut selected.component
                    && let Some(root) = edits.parts.get_mut("root")
                    && let Some(geometry) = &mut root.geometry
                {
                    geometry.position = *position;
                }
                Ok((vec![placement.clone()], Some(*workspace)))
            }
            Mutation::Resize { placement, size } => {
                let selected = find(next, placement)?;
                selected.geometry.size = *size;
                if let Component::Authored { edits, .. } = &mut selected.component {
                    edits.size = Some(*size);
                    if let Some(root) = edits.parts.get_mut("root") {
                        root.tokens.remove("Width");
                        root.tokens.remove("Height");
                        if let Some(geometry) = &mut root.geometry {
                            geometry.size = *size;
                        }
                    }
                }
                Ok((vec![placement.clone()], Some(selected.workspace)))
            }
            Mutation::Remove { placement } => {
                let workspace = find(next, placement)?.workspace;
                let mut affected = vec![placement.clone()];
                affected.extend(room::detach_descendants(&mut next.placements, placement));
                next.placements.retain(|p| &p.id != placement);
                for item in &mut next.placements {
                    if matches!(&item.metadata.visibility,Some(crate::canvas::declaration::Visibility::Reveal{trigger,..}) if trigger==placement)
                    {
                        item.metadata.visibility =
                            Some(crate::canvas::declaration::Visibility::OnDemand);
                        affected.push(item.id.clone());
                    }
                    if item.metadata.target.as_ref() == Some(placement) {
                        item.metadata.target = None;
                        affected.push(item.id.clone());
                    }
                    if let Some(binding) = &mut item.metadata.binding
                        && matches!(&binding.anchor, Anchor::Item(id) if id == placement)
                    {
                        binding.anchor = Anchor::Fixed;
                        binding.offset = [0.0; 3];
                        affected.push(item.id.clone());
                    }
                }
                affected.sort_unstable();
                affected.dedup();
                Ok((affected, Some(workspace)))
            }
            Mutation::CreateWorkspace { name } => {
                let id = self.next_workspace_id;
                id.checked_add(1).ok_or("Workspace identity overflow.")?;
                next.workspaces.push(Workspace {
                    id,
                    name: name.trim().into(),
                    center: [0.0, 0.0],
                    zoom: 1.0,
                    tiling: None,
                    dynamics: Default::default(),
                    environment: Default::default(),
                    style: Default::default(),
                    view: None,
                });
                next.active_workspace = id;
                Ok((vec![], Some(id)))
            }
            Mutation::RenameWorkspace { workspace, name } => {
                let selected = next
                    .workspaces
                    .iter_mut()
                    .find(|w| w.id == *workspace)
                    .ok_or("The workspace no longer exists.")?;
                selected.name = name.trim().into();
                Ok((vec![], Some(*workspace)))
            }
            Mutation::SwitchWorkspace { workspace } => {
                require_workspace(*workspace)?;
                next.active_workspace = *workspace;
                Ok((vec![], Some(*workspace)))
            }
            Mutation::RemoveWorkspace { workspace } => {
                require_workspace(*workspace)?;
                if next.workspaces.len() <= 1 {
                    return Err("Keep at least one workspace.".into());
                }
                let destination = if next.active_workspace != *workspace {
                    next.active_workspace
                } else {
                    next.workspaces
                        .iter()
                        .find(|w| w.id != *workspace)
                        .ok_or("Keep at least one workspace.")?
                        .id
                };
                let affected = next
                    .placements
                    .iter()
                    .filter(|placement| placement.workspace == *workspace)
                    .map(|placement| placement.id.clone())
                    .collect();
                next.placements
                    .retain(|placement| placement.workspace != *workspace);
                next.workspaces.retain(|w| w.id != *workspace);
                next.active_workspace = destination;
                Ok((affected, Some(destination)))
            }
            Mutation::Undo { .. } => {
                unreachable!("Full undo is handled before copying the canvas.")
            }
            Mutation::UndoChanges { receipt } => {
                let previous = self
                    .retained_receipt(receipt)
                    .filter(|r| !r.restored)
                    .ok_or("The undo receipt is no longer retained.")?;
                undo_placements(next, &previous.before, &previous.after)?;
                Ok((
                    previous.receipt.affected_placements.clone(),
                    Some(next.active_workspace),
                ))
            }
        }
    }
}

fn find<'a>(snapshot: &'a mut Snapshot, id: &str) -> Result<&'a mut Placement, String> {
    snapshot
        .placements
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| "The placement no longer exists.".into())
}
