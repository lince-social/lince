use super::{Mutation, Snapshot, State, encoded_len};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak},
};

#[derive(Clone, Debug)]
pub(super) struct Measured {
    owner: Weak<Snapshot>,
    pub bytes: usize,
    indices: Arc<BTreeMap<String, usize>>,
}

fn size(value: &impl serde::Serialize) -> Result<usize, String> {
    encoded_len(value).map_err(|e| e.to_string())
}

impl Measured {
    pub fn index(&self, id: &str) -> Option<usize> {
        self.indices.get(id).copied()
    }

    pub fn new(snapshot: &Arc<Snapshot>, bytes: usize) -> Option<Self> {
        if snapshot.workspaces.iter().any(|w| w.tiling.is_some())
            || snapshot
                .placements
                .iter()
                .any(|p| p.metadata.room_member.is_some() || p.metadata.room.is_some())
        {
            return None;
        }
        Some(Self {
            owner: Arc::downgrade(snapshot),
            bytes,
            indices: Arc::new(
                snapshot
                    .placements
                    .iter()
                    .enumerate()
                    .map(|(index, p)| (p.id.clone(), index))
                    .collect(),
            ),
        })
    }

    pub fn rebase(&mut self, snapshot: &Arc<Snapshot>, old_revision: u64) {
        self.owner = Arc::downgrade(snapshot);
        let digits = |n: u64| n.checked_ilog10().unwrap_or(0) as usize;
        self.bytes = self.bytes - digits(old_revision) + digits(snapshot.revision);
    }

    pub fn edit(
        &self,
        before: &Snapshot,
        next: &Snapshot,
        mutation: &Mutation,
    ) -> Result<Option<Self>, String> {
        let mut placements = BTreeSet::new();
        let mut styles = BTreeSet::new();
        for op in mutation.operations() {
            match op {
                Mutation::Move { placement, .. }
                | Mutation::Resize { placement, .. }
                | Mutation::SetSetting { placement, .. }
                | Mutation::Patch { placement, .. }
                | Mutation::SetToken {
                    placement: Some(placement),
                    ..
                } => {
                    placements.insert(placement);
                }
                Mutation::SetToken {
                    workspace,
                    placement: None,
                    ..
                }
                | Mutation::DefineTheme { workspace, .. }
                | Mutation::SetTheme { workspace, .. } => {
                    styles.insert(workspace);
                }
                _ => return Ok(None),
            }
        }
        let mut bytes = self.bytes - size(&before.revision)? + size(&next.revision)?;
        for id in placements {
            let index = *self
                .indices
                .get(id)
                .ok_or("Placement no longer available.")?;
            let old = &before.placements[index];
            let item = &next.placements[index];
            if item.workspace != old.workspace
                || item.metadata.binding.is_some()
                || old.id != item.id
            {
                return Ok(None);
            }
            item.geometry.validate()?;
            if !item.metadata.validate() {
                return Err("Invalid canvas placement metadata.".into());
            }
            bytes = bytes - size(old)? + size(item)?;
        }
        for id in styles {
            let index = before
                .workspaces
                .iter()
                .position(|w| w.id == *id)
                .ok_or("Workspace unavailable.")?;
            let space = &next.workspaces[index];
            if !space.style.valid() {
                return Err("Invalid workspace identity or view.".into());
            }
            bytes = bytes - size(&before.workspaces[index])? + size(space)?;
        }
        Snapshot::check_size(bytes)?;
        Ok(Some(Self {
            owner: Weak::new(),
            bytes,
            indices: self.indices.clone(),
        }))
    }
}

impl State {
    pub(super) fn current_measure(&self) -> Option<&Measured> {
        self.measured
            .as_ref()
            .filter(|m| Weak::ptr_eq(&m.owner, &Arc::downgrade(&self.snapshot)))
    }
}
