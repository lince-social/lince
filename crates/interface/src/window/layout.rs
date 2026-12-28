use super::*;
use api::{LayoutFlag, Mutation};
use lince_scene::{Content, PlacementFlags as Flags, ZAt};
use std::collections::BTreeMap;

const LAYOUT: [(LayoutFlag, u32); 8] = [
    (LayoutFlag::Floating, Flags::FLOATING),
    (LayoutFlag::Minimised, Flags::MINIMISED),
    (LayoutFlag::Maximised, Flags::MAXIMISED),
    (LayoutFlag::Fullscreen, Flags::FULLSCREEN),
    (LayoutFlag::WindowedFullscreen, Flags::WINDOWED_FULLSCREEN),
    (LayoutFlag::Scratch, Flags::SCRATCH),
    (LayoutFlag::CameraBound, Flags::CAMERA_BOUND),
    (LayoutFlag::EventBoundary, Flags::EVENT_BOUNDARY),
];

pub(super) fn project(meta: &mut api::Metadata, flags: Flags) {
    meta.layout_flags = LAYOUT
        .iter()
        .filter_map(|&(name, bit)| {
            (flags.has(bit)
                && (name != LayoutFlag::EventBoundary || meta.event_boundary.is_empty()))
            .then_some(name)
        })
        .collect();
    meta.spatial.world_pinned = flags.has(Flags::WORLD_PINNED);
    meta.follow_slope = flags.has(Flags::FOLLOW_SLOPE);
}

pub(super) fn flags(mut original: Flags, meta: &api::Metadata) -> Flags {
    for (name, bit) in LAYOUT {
        original = original.with(
            bit,
            meta.layout_flags.contains(&name)
                || name == LayoutFlag::EventBoundary && !meta.event_boundary.is_empty(),
        );
    }
    original
        .with(Flags::WORLD_PINNED, meta.spatial.world_pinned)
        .with(Flags::FOLLOW_SLOPE, meta.follow_slope)
}

pub(super) fn change(
    existing: Flags,
    before: Flags,
    after: Flags,
    current: &api::Metadata,
) -> Result<api::Metadata, String> {
    let changed = before.0 ^ after.0;
    let mask = LAYOUT.iter().fold(
        Flags::WORLD_PINNED | Flags::FOLLOW_SLOPE,
        |bits, (_, flag)| bits | flag,
    );
    if changed & !mask != 0 {
        return Err("Use the owner's control to change this setting.".into());
    }
    if (existing.0 ^ before.0) & changed != 0 {
        return Err("The placement changed before the command was saved.".into());
    }
    if changed & Flags::EVENT_BOUNDARY != 0 && !current.event_boundary.is_empty() {
        return Err("Edit the declared event boundary in its component.".into());
    }
    let mut next = current.clone();
    project(
        &mut next,
        Flags((existing.0 & !changed) | (after.0 & changed)),
    );
    Ok(next)
}

fn editable(scene: &Scene, pid: Pid, native: bool) -> Result<(), String> {
    let item = scene
        .placements
        .get(&pid)
        .ok_or("The placement is not available.")?;
    if matches!(
        item.content,
        Content::Member { .. } | Content::Record { owner: Some(_), .. }
    ) || scene.settings.contains_key(&(pid, "backend.area".into()))
        || snapshot::protected(scene, item) && !native
    {
        return Err("This placement's owner controls its presentation.".into());
    }
    Ok(())
}

pub(super) fn plan(
    scene: &Scene,
    index: &snapshot::Index,
    before: &api::Snapshot,
    after: &api::Snapshot,
    (mutation, receipt): (&Mutation, &api::Receipt),
    native: bool,
    changes: &mut apply::Changes,
) -> Result<(), String> {
    let mut stacked = BTreeSet::new();
    let mut arrivals = BTreeMap::new();
    for command in mutation.operations() {
        match command {
            Mutation::Stack { placement, above } => {
                let pid = *index
                    .items
                    .get(placement)
                    .ok_or("Missing stacking target.")?;
                editable(scene, pid, native)?;
                if !stacked.insert(pid) {
                    return Err("Move each item in the stack only once.".into());
                }
                let workspace = arrivals
                    .get(&pid)
                    .copied()
                    .unwrap_or(scene.placements[&pid].workspace);
                let at = if let Some(anchor) = above {
                    let other = *index
                        .items
                        .get(anchor)
                        .ok_or("Choose an existing stacking anchor.")?;
                    if arrivals
                        .get(&other)
                        .copied()
                        .or_else(|| scene.placements.get(&other).map(|p| p.workspace))
                        != Some(workspace)
                    {
                        return Err("Stack the placement in its own workspace.".into());
                    }
                    ZAt::Above(other)
                } else {
                    ZAt::Bottom
                };
                changes.ops.push(SceneOp::Stack { pid, workspace, at });
            }
            Mutation::SetMetadata {
                placement,
                metadata,
            } => {
                if let Some(old) = before.placements.iter().find(|p| &p.id == placement)
                    && (old.metadata.layout_flags != metadata.layout_flags
                        || old.metadata.spatial.world_pinned != metadata.spatial.world_pinned
                        || old.metadata.follow_slope != metadata.follow_slope
                        || old.metadata.pinned != metadata.pinned
                        || old.metadata.order != metadata.order
                        || old.metadata.event_boundary != metadata.event_boundary)
                {
                    let pid = index.items[placement];
                    editable(scene, pid, native)?;
                }
            }
            Mutation::Move {
                placement,
                workspace,
                ..
            } => {
                if let Some(&pid) = index.items.get(placement)
                    && let Some(p) = scene.placements.get(&pid)
                    && let Some(&to) = index.spaces.get(workspace)
                    && to != p.workspace
                {
                    editable(scene, pid, native)?;
                    if native {
                        arrivals.insert(pid, to);
                    }
                }
            }
            Mutation::Undo { .. } | Mutation::UndoChanges { .. } => {
                restore_order(
                    scene,
                    index,
                    before,
                    after,
                    &receipt.affected_placements,
                    changes,
                );
            }
            _ => (),
        }
    }
    if !stacked.is_empty()
        && changes.ops.iter().any(|op| match op {
            SceneOp::RemovePlacement(pid) => stacked.contains(pid),
            SceneOp::Stack { pid, workspace, .. } => {
                stacked.contains(pid)
                    && scene.placements[pid].workspace != *workspace
                    && arrivals.get(pid) != Some(workspace)
            }
            _ => false,
        })
    {
        return Err("Stack the item after moving it to another workspace.".into());
    }
    Ok(())
}

fn restore_order(
    scene: &Scene,
    index: &snapshot::Index,
    before: &api::Snapshot,
    after: &api::Snapshot,
    affected: &[String],
    changes: &mut apply::Changes,
) {
    let changed: BTreeSet<_> = affected
        .iter()
        .filter_map(|id| index.items.get(id).copied())
        .collect();
    let order = |snapshot: &api::Snapshot| {
        let mut result = BTreeMap::<Pid, Vec<Pid>>::new();
        for p in &snapshot.placements {
            let Some(&pid) = index.items.get(&p.id) else {
                continue;
            };
            if !scene.placements.contains_key(&pid) && scene.rooms.contains_key(&pid) {
                continue;
            }
            if let Some(&ws) = index.spaces.get(&p.workspace) {
                result.entry(ws).or_default().push(pid);
            }
        }
        result
    };
    let initial = order(before);
    for (workspace, desired) in order(after) {
        let previous = initial
            .get(&workspace)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if previous == desired {
            continue;
        }
        let mut below = None;
        for pid in desired {
            if changed.contains(&pid) {
                changes.ops.push(SceneOp::Stack {
                    pid,
                    workspace,
                    at: below.map_or(ZAt::Bottom, ZAt::Above),
                });
            }
            below = Some(pid);
        }
    }
}
