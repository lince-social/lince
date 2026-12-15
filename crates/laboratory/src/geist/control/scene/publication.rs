//! Commit the exact reviewed state. The document journal alone decides
//! publication. Content-addressed inverse chunks can be orphaned by a crash
//! before acceptance, but an unreferenced chunk never authorizes an undo.
use super::{ModelStore, Revision, Scene, doc};
use crate::geist::{Digest, digest};
use doc::DocOp;
use lince_journal::{
    codec,
    model::{
        Chunks, Desk, DirChunks, Edit, Guard, Receipt,
        delegation::design::{Boundary, Change, Permission},
    },
};
use lince_scene::Pid;
use std::{fs::File, io::Read, path::Path};

const NOTE: &str = "scene-inverse/1/";
const INVERSES: &str = "geist-inverses";
const LIMIT: usize = 16 << 20;

fn get(dir: &Path, hash: Digest) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(dir.join(INVERSES).join(Revision(hash).to_string()))
        .and_then(|f| f.take((LIMIT + 1) as u64).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT || digest(&bytes) != hash {
        return Err("Damaged scene inverse".into());
    }
    Ok(bytes)
}

fn save(dir: &Path, ops: &[DocOp], controller: Digest, step: u64) -> Result<String, String> {
    let bytes = codec::encode(&doc::inverses(ops));
    if bytes.len() > LIMIT {
        return Err("The edit exceeds the undo budget".into());
    }
    let hash = digest(&bytes);
    let mut chunks = DirChunks::open(&dir.join(INVERSES)).map_err(|e| e.to_string())?;
    chunks
        .put(&hash, &bytes)
        .and_then(|()| chunks.sync())
        .map_err(|e| e.to_string())?;
    // Verify an existing chunk too. A damaged cache cannot become the sole
    // inverse of a new durable edit.
    get(dir, hash)?;
    Ok(format!(
        "{NOTE}{}/{}/{step}",
        Revision(hash),
        Revision(controller)
    ))
}

/// Revert the latest native scene acceptance at the current revision, after
/// re-authenticating the exact forward edit against the journal receipt.
pub fn undo(
    store: &mut ModelStore,
    dir: &Path,
    authorized: impl Fn() -> bool,
) -> Result<Receipt, String> {
    let receipt = store
        .receipt_at(store.seen())
        .ok_or("No controller edit to undo")?;
    let id = receipt
        .detail
        .as_deref()
        .and_then(|s| {
            s.split_once('#')
                .map(|(_, part)| part)
                .unwrap_or(s)
                .strip_prefix(NOTE)
        })
        .and_then(|s| s.split_once('/').map(|(hash, _)| hash))
        .ok_or("The latest edit is not a kept scene controller result")?;
    let hash = blake3::Hash::from_hex(id).map_err(|_| "Invalid inverse identity")?;
    let ops: Vec<DocOp> =
        codec::decode(&get(dir, *hash.as_bytes())?).map_err(|_| "Invalid scene inverse")?;
    let forward = Edit {
        request: receipt.request.clone(),
        actor: None,
        ops: doc::inverses(&ops),
    };
    if receipt.actor.is_some()
        || receipt.digest != forward.digest()
        || ops.is_empty()
        || ops.iter().any(|op| {
            !matches!(
                op,
                DocOp::Move { .. }
                    | DocOp::Relate { .. }
                    | DocOp::Shape { .. }
                    | DocOp::Mount { .. }
                    | DocOp::Override { .. }
                    | DocOp::Wall { .. }
                    | DocOp::Hide { .. }
                    | DocOp::Select { .. }
            )
        })
    {
        return Err("The scene inverse belongs to another edit".into());
    }
    let guard = Guard::whole(receipt.revision);
    let edit = Edit {
        request: format!("undo-scene-{}", Pid::generate()).into(),
        actor: None,
        ops,
    };
    if !authorized() {
        return Err("The scene has closed or released control".into());
    }
    store
        .accept_guarded(&edit, &guard)
        .map(|a| a.receipt)
        .map_err(|e| e.to_string())
}

impl Scene {
    /// Collapse repeated ticks to at most one final operation per changed
    /// field. This also avoids keeping intermediate states or editing a
    /// sibling occurrence of a shared definition.
    fn changes(&self, store: &ModelStore) -> Result<Vec<DocOp>, String> {
        if !self.current(store) {
            return Err("The scene changed. Start a fresh preview.".into());
        }
        let mut ops = Vec::new();
        for target in &self.targets {
            if !target.selection.writable {
                continue;
            }
            let at = &target.selection.occurrence;
            let slot = at.placement;
            let a = &store.document().placements[&slot];
            let b = &self.document.placements[&slot];
            if at.path.is_empty() {
                if a.mount != b.mount {
                    ops.push(DocOp::Mount {
                        slot,
                        from: a.mount,
                        to: b.mount,
                    });
                }
                if a.shape != b.shape {
                    ops.push(DocOp::Shape {
                        slot,
                        from: a.shape.clone(),
                        to: b.shape.clone(),
                    });
                }
                if a.relations != b.relations {
                    ops.push(DocOp::Relate {
                        slot,
                        from: a.relations.clone(),
                        to: b.relations.clone(),
                    });
                }
                if a.pose != b.pose {
                    ops.push(DocOp::Move {
                        slot,
                        from: a.pose,
                        to: b.pose,
                    });
                }
                if a.wall != b.wall {
                    ops.push(DocOp::Wall {
                        slot,
                        from: a.wall.clone(),
                        to: b.wall.clone(),
                    });
                }
            } else {
                let path = &at.path;
                let from = a.override_of(path).copied();
                let to = b.override_of(path).copied();
                if from != to {
                    ops.push(DocOp::Override {
                        slot,
                        path: path.clone(),
                        from,
                        to,
                    });
                }
                let from = a.hidden.binary_search(path).is_ok();
                let to = b.hidden.binary_search(path).is_ok();
                if from != to {
                    ops.push(DocOp::Hide {
                        slot,
                        path: path.clone(),
                        from,
                        to,
                    });
                }
            }
            let from = a.behavior_of(&at.path);
            let to = b.behavior_of(&at.path);
            if from != to {
                ops.push(DocOp::Select {
                    slot,
                    path: at.path.clone(),
                    from: from.cloned(),
                    to: to.cloned(),
                });
            }
        }
        if ops.is_empty() {
            return Err("No change from the accepted scene".into());
        }
        Ok(ops)
    }

    /// Plain drives and pose changes travel through the same local Desk as
    /// ordinary placement control. Exact features, coupled relations and
    /// nested overrides require the richer typed document operations.
    fn design(&self, ops: &[DocOp]) -> Option<Vec<Change>> {
        let mut changes = Vec::new();
        for op in ops {
            match op {
                DocOp::Move { slot, to, .. } => {
                    if self.document.placements[slot].relations.is_empty() {
                        changes.push(Change::Move(*slot, Box::new(*to)));
                    }
                }
                DocOp::Relate { slot, from, to } => {
                    // The least-squares owner starts each tick at its previous
                    // solution. After multiple solves, preserve those exact
                    // reviewed bytes through the multi-field journal path.
                    if self.edits > 1 {
                        return None;
                    }
                    let mut edited = from.iter().zip(to).filter(|(a, b)| a != b);
                    let (_, r) = edited.next()?;
                    if edited.next().is_some() {
                        return None;
                    }
                    changes.push(Change::Drive(*slot, r.name.clone(), r.value));
                }
                _ => return None,
            }
        }
        (!changes.is_empty()).then_some(changes)
    }

    /// Only the native owner calls this after review. Its directory is the
    /// placed item's store, never a model-provided path. A stale grant or
    /// changed selection must fail at the last possible publication boundary.
    pub fn keep(
        &self,
        store: &mut ModelStore,
        dir: &Path,
        controller: Digest,
        step: u64,
        authorized: impl Fn() -> bool,
    ) -> Result<Receipt, String> {
        if !authorized() {
            return Err("Review was cancelled".into());
        }
        if !self.current(store) {
            let updated = self.rebase(store)?;
            return updated.keep(store, dir, controller, step, authorized);
        }
        let ops = self.changes(store)?;
        (self.constraint)(&self.document)?;
        if let Some(changes) = self.design(&ops) {
            let mut desk = Desk::default();
            let at = Boundary {
                branch: controller,
                epoch: self.seen,
                step,
                grant: self.schema.revision,
            };
            let slots = self
                .targets
                .iter()
                .filter(|t| t.selection.writable)
                .map(|t| t.selection.occurrence.placement)
                .collect();
            let proposal = desk
                .offer_design(
                    store,
                    None,
                    slots,
                    vec![Permission::Placement, Permission::Coordinate],
                    at,
                )
                .and_then(|offer| offer.prepare(store, &changes, &[]))
                .map_err(|e| e.to_string())?;
            if proposal.preview() != self.preview() {
                return Err("The design solve differs from its preview".into());
            }
            let note = save(dir, proposal.operations(), controller, step)?;
            let proposal = proposal.with_local_note(&note).map_err(|e| e.to_string())?;
            if !authorized() {
                return Err("Review was cancelled".into());
            }
            return desk
                .keep_design(store, &proposal, at)
                .map(|d| d.receipt)
                .map_err(|e| e.to_string());
        }
        let mut replay = store.document().clone();
        doc::apply_all(&mut replay, &ops).map_err(|(_, e)| e.to_string())?;
        replay.validate().map_err(|e| e.to_string())?;
        if &replay != self.preview() {
            return Err("The regenerated edit differs from its preview".into());
        }
        let detail = save(dir, &ops, controller, step)?;
        let edit = Edit {
            request: format!("scene-{}", Pid::generate()).into(),
            actor: None,
            ops,
        };
        if !authorized() {
            return Err("Review was cancelled".into());
        }
        store
            .accept_detailed(&edit, &Guard::whole(self.base), Some(detail.into()))
            .map(|a| a.receipt)
            .map_err(|e| e.to_string())
    }
}
