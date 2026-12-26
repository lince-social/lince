use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Serialize};

use super::{
    Descriptor, MAX_PLACEMENTS, Mutation, Persistence, Receipt, Request, Response, Snapshot,
    request_identifier, room, validate_registry,
};
use crate::{
    json::{encoded_len, sha256},
    performance::{self, Span},
};

mod measured;
use measured::Measured;
mod mutation;
mod query;
mod undo;

#[cfg(test)]
mod tests;

const MAX_UNDO_RECEIPTS: usize = 16;
const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;
const MAX_RECOVERY_BYTES: usize = 33 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedReceipt {
    id: String,
    hash: [u8; 32],
    receipt: Receipt,
    before: Arc<Snapshot>,
    after: Arc<Snapshot>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    restored: bool,
    #[serde(skip)]
    encoded_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptReceipt {
    pub hash: [u8; 32],
    pub receipt: Receipt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub revision: u64,
    pub next_workspace_id: u64,
}

impl SavedReceipt {
    fn encoded_bytes(&mut self) -> Result<usize, String> {
        if let Some(bytes) = self.encoded_bytes {
            performance::add("canvas-history-size-reuses", 1);
            return Ok(bytes);
        }
        let bytes = encoded_len(&(&self.before, &self.after)).map_err(|error| error.to_string())?;
        self.encoded_bytes = Some(bytes);
        Ok(bytes)
    }

    fn replace_after(&mut self, snapshot: Arc<Snapshot>) {
        self.after = snapshot;
        self.encoded_bytes = None;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    #[serde(skip)]
    measured: Option<Measured>,
    pub snapshot: Arc<Snapshot>,
    next_workspace_id: u64,
    registry: Arc<Vec<Descriptor>>,
    receipts: Vec<SavedReceipt>,
}

impl State {
    pub fn new(
        mut snapshot: Snapshot,
        registry: impl Into<Arc<Vec<Descriptor>>>,
    ) -> Result<Self, String> {
        let registry = registry.into();
        if snapshot.next_offset.is_some() {
            return Err(
                "Initialize canvas state from a complete snapshot, not an inspection page.".into(),
            );
        }
        let bytes = snapshot.measure_full()?;
        room::project(&mut snapshot.placements)?;
        validate_registry(&registry)?;
        validate_components(&snapshot, &registry)?;
        let next_workspace_id = next_workspace_after(&snapshot)?;
        let snapshot = Arc::new(snapshot);
        Ok(Self {
            next_workspace_id,
            measured: Measured::new(&snapshot, bytes),
            snapshot,
            registry,
            receipts: Vec::new(),
        })
    }

    pub fn restore(
        snapshot: Snapshot,
        registry: impl Into<Arc<Vec<Descriptor>>>,
        head: Head,
        kept: Vec<KeptReceipt>,
    ) -> Result<Self, String> {
        let mut state = Self::new(snapshot, registry)?;
        let revision = head
            .revision
            .checked_add(1)
            .ok_or("Canvas revision overflow.")?;
        let old_revision = state.snapshot.revision;
        Arc::make_mut(&mut state.snapshot).revision = revision;
        if let Some(measured) = &mut state.measured {
            measured.rebase(&state.snapshot, old_revision);
            Snapshot::check_size(measured.bytes)?;
        }
        state.next_workspace_id = state.next_workspace_id.max(head.next_workspace_id);
        let mut ids = BTreeSet::new();
        for kept in kept.into_iter().rev() {
            if state.receipts.len() >= MAX_UNDO_RECEIPTS {
                break;
            }
            let id = kept.receipt.request_id.clone();
            if request_identifier(&id).is_err()
                || kept.receipt.revision > head.revision
                || !ids.insert(id.clone())
            {
                continue;
            }
            state.receipts.push(SavedReceipt {
                id,
                hash: kept.hash,
                receipt: kept.receipt,
                before: Arc::clone(&state.snapshot),
                after: Arc::clone(&state.snapshot),
                restored: true,
                encoded_bytes: Some(0),
            });
        }
        state.receipts.reverse();
        Ok(state)
    }

    pub fn head(&self) -> Head {
        Head {
            revision: self.snapshot.revision,
            next_workspace_id: self.next_workspace_id,
        }
    }

    pub fn kept_receipts(&self) -> Vec<KeptReceipt> {
        self.receipts
            .iter()
            .map(|r| KeptReceipt {
                hash: r.hash,
                receipt: r.receipt.clone(),
            })
            .collect()
    }

    pub fn normalize_applied_snapshot(&mut self, mut snapshot: Snapshot) -> Result<(), String> {
        snapshot.revision = self.snapshot.revision;
        if self.current_measure().is_some() && snapshot == *self.snapshot {
            if let Some(receipt) = self.receipts.last() {
                for id in &receipt.receipt.affected_placements {
                    if let Some(index) = self.current_measure().and_then(|m| m.index(id)) {
                        snapshot.placements[index]
                            .component
                            .validate_snapshot(&self.registry)?;
                    }
                }
            }
            return Ok(());
        }
        let bytes = self.prepare_snapshot(&mut snapshot)?;
        self.snapshot = Arc::new(snapshot);
        self.measured = Measured::new(&self.snapshot, bytes);
        if let Some(receipt) = self.receipts.last_mut()
            && receipt.receipt.revision == self.snapshot.revision
        {
            receipt.replace_after(Arc::clone(&self.snapshot));
        }
        Ok(())
    }

    pub fn refresh_registry(
        &mut self,
        registry: impl Into<Arc<Vec<Descriptor>>>,
    ) -> Result<(), String> {
        let registry = registry.into();
        if Arc::ptr_eq(&registry, &self.registry) && self.current_measure().is_some() {
            return Ok(());
        }
        validate_registry(&registry)?;
        validate_components(&self.snapshot, &registry)?;
        self.registry = registry;
        Ok(())
    }

    pub fn synchronize(&mut self, mut snapshot: Snapshot) -> Result<(), String> {
        snapshot.revision = self.snapshot.revision;
        if self.current_measure().is_some() && snapshot == *self.snapshot {
            return Ok(());
        }
        let bytes = self.prepare_snapshot(&mut snapshot)?;
        if snapshot != *self.snapshot {
            snapshot.revision = snapshot
                .revision
                .checked_add(1)
                .ok_or("Canvas revision overflow.")?;
            let next_workspace_id = self.next_workspace_id.max(next_workspace_after(&snapshot)?);
            let snapshot = Arc::new(snapshot);
            let mut measured = Measured::new(&snapshot, bytes);
            if let Some(measured) = &mut measured {
                measured.rebase(&snapshot, self.snapshot.revision);
                Snapshot::check_size(measured.bytes)?;
            }
            self.next_workspace_id = next_workspace_id;
            self.measured = measured;
            self.snapshot = snapshot;
        }
        Ok(())
    }

    pub fn reserve_workspace_id(&mut self, id: u64) -> Result<(), String> {
        self.next_workspace_id = self
            .next_workspace_id
            .max(id.checked_add(1).ok_or("Workspace identity overflow.")?);
        Ok(())
    }

    pub fn next_workspace_id(&self) -> u64 {
        self.next_workspace_id
    }

    pub fn validate(&self) -> Result<(), String> {
        self.snapshot.validate_full()?;
        if self
            .snapshot
            .workspaces
            .iter()
            .any(|w| w.id >= self.next_workspace_id)
        {
            return Err("The workspace identity counter is invalid.".into());
        }
        validate_registry(&self.registry)?;
        validate_components(&self.snapshot, &self.registry)?;
        if encoded_len(self).map_err(|error| error.to_string())? > MAX_RECOVERY_BYTES {
            return Err("Canvas recovery exceeds 33 MiB.".into());
        }
        if self.receipts.len() > MAX_UNDO_RECEIPTS {
            return Err("Canvas recovery has too many undo receipts.".into());
        }
        let mut ids = BTreeSet::new();
        for receipt in &self.receipts {
            request_identifier(&receipt.id)?;
            if receipt.receipt.request_id != receipt.id
                || !ids.insert(&receipt.id)
                || receipt.receipt.revision > self.snapshot.revision
            {
                return Err("Invalid canvas recovery receipt.".into());
            }
            receipt.before.validate_full()?;
            receipt.after.validate_full()?;
        }
        Ok(())
    }

    pub fn handle(&mut self, request: &Request) -> Result<Response, String> {
        request.validate()?;
        if matches!(
            request,
            Request::Mutate {
                mutation: Mutation::CreateFrom { .. },
                ..
            }
        ) {
            let mut request = request.clone();
            request.expand_workspace()?;
            return self.handle(&request);
        }
        match request {
            Request::Scene { .. } => {
                Err("Open a published document in the native scene inspector.".into())
            }
            Request::InspectElement { placement, .. } => self.inspect_element(placement),
            Request::Export { placement, name } => self.export(placement, name),
            Request::Registry => Response::registry(&self.registry),
            Request::Inspect {
                workspace,
                selected_only,
                offset,
                limit,
            } => self.inspect(*workspace, *selected_only, *offset, *limit),
            Request::Receipt { request_id } => {
                let saved = self.retained_receipt(request_id).ok_or(
                    "This request has no retained receipt. Inspect actual canvas state before retrying.",
                )?;
                Ok(Response::Receipt {
                    receipt: saved.receipt.clone(),
                })
            }
            Request::Mutate {
                request_id,
                expected_revision,
                mutation,
            } => {
                let receipt = self.mutate(request, request_id, *expected_revision, mutation, None)?;
                Ok(Response::Receipt { receipt })
            }
        }
    }

    pub fn accept_owner_edit(
        &mut self,
        request: &Request,
        result: Snapshot,
    ) -> Result<Receipt, String> {
        request.validate()?;
        let Request::Mutate {
            request_id,
            expected_revision,
            mutation: mutation @ Mutation::OwnerEdit { .. },
        } = request else {
            return Err("Expected a local editor change.".into());
        };
        self.mutate(request, request_id, *expected_revision, mutation, Some(result))
    }

    fn mutate(
        &mut self,
        request: &Request,
        request_id: &str,
        expected_revision: u64,
        mutation: &Mutation,
        owned: Option<Snapshot>,
    ) -> Result<Receipt, String> {
        let _mutation = Span::new("canvas-mutation");
        let hash = sha256(request).map_err(|error| error.to_string())?;
        if let Some(saved) = self.retained_receipt(request_id) {
            if saved.hash != hash {
                return Err("This request ID already belongs to another canvas operation.".into());
            }
            return Ok(saved.receipt.clone());
        }
        if expected_revision != self.snapshot.revision {
            return Err(format!(
                "Canvas changed: expected revision {expected_revision}, current {}. Inspect before editing again.",
                self.snapshot.revision
            ));
        }
        let before = Arc::clone(&self.snapshot);
        let mut next = Arc::clone(&before);
        let editor = owned.is_some();
        let (mut affected_placements, workspace) = if let Some(result) = owned {
            let Mutation::OwnerEdit { workspace, .. } = mutation else {
                return Err("Expected the registered editor.".into());
            };
            if before.active_workspace != *workspace
                || result.active_workspace != *workspace
                || result.next_offset.is_some()
                || before.workspaces.len() != result.workspaces.len()
                || before.workspaces.iter().zip(&result.workspaces).any(|(old, new)| {
                    old.id != new.id || old.id != *workspace && old != new
                })
            {
                return Err("The active workspace changed.".into());
            }
            let mut old: std::collections::BTreeMap<_, _> =
                before.placements.iter().map(|p| (&p.id, p)).collect();
            let mut affected = Vec::new();
            for item in &result.placements {
                let previous = old.remove(&item.id);
                if previous != Some(item) {
                    if item.workspace != *workspace || previous.is_some_and(|p| p.workspace != *workspace) {
                        return Err("The editor cannot affect other workspaces.".into());
                    }
                    affected.push(item.id.clone());
                }
            }
            for item in old.values() {
                if item.workspace != *workspace {
                    return Err("The editor cannot remove items from another workspace.".into());
                }
                affected.push(item.id.clone());
            }
            if affected.len() > MAX_PLACEMENTS {
                return Err("An editor change can affect at most 256 placements.".into());
            }
            validate_components(&result, &self.registry)?;
            next = Arc::new(result);
            Arc::make_mut(&mut next).revision = before.revision;
            (affected, Some(*workspace))
        } else {
            self.apply(&mut next, mutation)?
        };
        let affected_count = match mutation {
            Mutation::Undo { receipt } | Mutation::UndoChanges { receipt } => {
                self.retained_receipt(receipt)
                    .ok_or("The undo receipt is no longer retained.")?
                    .receipt
                    .affected_count
            }
            _ => affected_placements.len(),
        };
        affected_placements.truncate(MAX_PLACEMENTS);
        let snapshot = Arc::make_mut(&mut next);
        if snapshot.workspaces.iter().any(|w| w.tiling.is_some()) {
            let locations = snapshot
                .placements
                .iter()
                .map(|p| (&p.id, p.workspace))
                .collect::<std::collections::BTreeMap<_, _>>();
            for space in &mut snapshot.workspaces {
                if let Some(layout) = &mut space.tiling
                    && !mutation.operations().iter().any(|m|matches!(m,Mutation::SetTiling {workspace,..} if *workspace==space.id || *workspace==super::declaration::CREATED))
                {
                    layout.retain(|id|locations.get(id)==Some(&space.id));
                }
            }
        }
        snapshot.revision = snapshot
            .revision
            .checked_add(1)
            .ok_or("Canvas revision overflow.")?;
        let previous = self.current_measure();
        let measured = match previous
            .map(|m| m.edit(&before, snapshot, mutation))
            .transpose()?
            .flatten()
        {
            Some(mut m) => {
                performance::add("canvas-validated-delta", 1);
                m.rebase(&next, next.revision);
                Some(m)
            }
            None => {
                let bytes = snapshot.measure_full()?;
                room::project(&mut snapshot.placements)?;
                Measured::new(&next, bytes)
            }
        };
        let encoded_bytes = previous
            .zip(measured.as_ref())
            .map(|(a, b)| a.bytes + b.bytes + 3);

        let request_id = request_id.to_owned();
        let receipt = Receipt {
            request_id: request_id.clone(),
            revision: next.revision,
            persistence: Persistence::Applied,
            affected_placements,
            affected_count,
            workspace,
        };
        if matches!(
            mutation.operations().first(),
            Some(Mutation::CreateWorkspace { .. })
        ) {
            self.next_workspace_id = self
                .next_workspace_id
                .checked_add(1)
                .ok_or("Workspace identity overflow.")?;
        }
        self.snapshot = next;
        self.measured = measured;
        self.receipts.push(SavedReceipt {
            id: request_id,
            hash,
            receipt: receipt.clone(),
            before,
            after: Arc::clone(&self.snapshot),
            restored: editor,
            encoded_bytes,
        });
        self.prune_receipts()?;
        Ok(receipt)
    }

    fn prune_receipts(&mut self) -> Result<(), String> {
        let sizes = self
            .receipts
            .iter_mut()
            .map(SavedReceipt::encoded_bytes)
            .collect::<Result<Vec<_>, _>>()?;
        let mut bytes = sizes.iter().sum::<usize>();
        let mut remaining = sizes.len();

        for size in sizes {
            if remaining <= 1 || (remaining <= MAX_UNDO_RECEIPTS && bytes <= MAX_UNDO_BYTES) {
                break;
            }
            bytes -= size;
            remaining -= 1;
        }
        if remaining < self.receipts.len() {
            drop(self.receipts.drain(..self.receipts.len() - remaining));
        }
        Ok(())
    }

    fn retained_receipt(&self, id: &str) -> Option<&SavedReceipt> {
        self.receipts.iter().find(|receipt| receipt.id == id)
    }

    fn prepare_snapshot(&self, snapshot: &mut Snapshot) -> Result<usize, String> {
        snapshot.revision = self.snapshot.revision;
        snapshot.next_offset = None;
        let bytes = snapshot.measure_full()?;
        room::project(&mut snapshot.placements)?;
        validate_components(snapshot, &self.registry)?;
        Ok(bytes)
    }

    pub fn mark_saved_through(&mut self, revision: u64) {
        for receipt in &mut self.receipts {
            if receipt.receipt.revision <= revision {
                receipt.receipt.persistence = Persistence::Saved;
            }
        }
    }

    pub fn mark_saved(&mut self, request_id: &str) -> Result<(), String> {
        let receipt = self
            .receipts
            .iter_mut()
            .find(|r| r.id == request_id)
            .ok_or("This canvas receipt is no longer retained.")?;
        receipt.receipt.persistence = Persistence::Saved;
        Ok(())
    }
}

fn next_workspace_after(snapshot: &Snapshot) -> Result<u64, String> {
    snapshot
        .workspaces
        .iter()
        .map(|workspace| workspace.id)
        .max()
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| "Workspace identity overflow.".into())
}

fn validate_components(snapshot: &Snapshot, registry: &[Descriptor]) -> Result<(), String> {
    snapshot
        .placements
        .iter()
        .try_for_each(|placement| placement.component.validate_snapshot(registry))
}
