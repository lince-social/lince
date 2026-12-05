//! Accepted edits of a scene on the one store (stage 004's flow, moved onto the store by task
//! 02.T13). An operation of the canvas API or of the inspector becomes one edit of the scene's
//! store, and its receipt (the command, the Fiote provenance, the placement and the effect, and
//! what the placement was before, for its undo) is recorded beside the edit in the same log
//! record: a scene and its exact receipt are published together or not at all. A retry of the
//! request returns the recorded receipt and writes nothing, after a restart too. The receipts
//! of a folder of the first format are still read.

use super::*;
use lince_journal::model::{Edit as StoreEdit, Guard, Receipt as StoreReceipt};
use nucleus::{
    canvas::scene::{
        DocumentId, Handle, Slot,
        operation::{Edit, Effect, Operation, Receipt},
    },
    component::composition::Origin,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
#[cfg(feature = "measure")]
use std::time::{Duration, Instant};

/// What a store records beside an accepted edit for its receipt.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Detail {
    edit: Edit,
    fiote: Option<Origin>,
    handle: Handle,
    effect: Effect,
    /// The placement as it was before the edit, which an undo puts back (`None`: there was
    /// none).
    before: Option<Slot>,
}

/// The receipt the store recorded for `r`, with the placement before it; `None` for an edit
/// recorded without one (a save).
fn detail_of(r: &StoreReceipt) -> io::Result<Option<(Receipt, Option<Slot>)>> {
    let Some(text) = &r.detail else {
        return Ok(None);
    };
    let d: Detail = serde_json::from_str(text).map_err(invalid)?;
    Ok(Some((
        Receipt {
            edit: d.edit,
            fiote: d.fiote,
            revision: revision_of(&r.revision)?,
            handle: d.handle,
            effect: d.effect,
        },
        d.before,
    )))
}

/// The receipt of the newest accepted edit of `store`.
pub(super) fn last(store: &ModelStore) -> io::Result<Option<Receipt>> {
    match store
        .receipts()
        .filter(|r| r.detail.is_some())
        .max_by_key(|r| r.seq)
    {
        Some(r) => Ok(detail_of(r)?.map(|(receipt, _)| receipt)),
        None => Ok(None),
    }
}

fn not_found() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "No accepted receipt for this request.",
    )
}

/// The receipt of request `request_id` (the newest accepted one for `None`) of the scene
/// published in `dir`.
pub fn receipt(dir: &Path, document: &DocumentId, request_id: Option<&str>) -> io::Result<Receipt> {
    if is_first_format(dir) {
        return legacy::receipt(dir, document, request_id);
    }
    let (store, _) = ModelStore::open_dir(dir)?;
    if model::text("doc", store.document().id.0) != document.as_str() {
        return Err(invalid("Scene document changed."));
    }
    let receipt = match request_id {
        Some(id) => {
            nucleus::canvas::request_identifier(id).map_err(invalid)?;
            match store.receipt(id) {
                Some(r) => detail_of(r)?.map(|(receipt, _)| receipt),
                None => None,
            }
        }
        None => last(&store)?,
    };
    match receipt {
        Some(r) if &r.edit.document == document => Ok(r),
        Some(_) => Err(invalid("Receipt belongs to another document.")),
        None => Err(not_found()),
    }
}

/// Bytes an accepted edit wrote.
#[cfg(feature = "measure")]
#[derive(Debug, Default)]
pub struct WriteMetrics {
    pub staged_bytes: usize,
    pub largest_staged_file_bytes: usize,
}

#[derive(Debug)]
pub struct Accepted {
    pub current: Opened,
    pub receipt: Receipt,
    pub replayed: bool,
    #[cfg(feature = "measure")]
    pub writes: WriteMetrics,
    #[cfg(feature = "measure")]
    pub processing: Duration,
}

/// Puts the placement of `handle` back as `before` was: removed when there was none.
fn restore(scene: &mut Scene, handle: &Handle, before: Option<Slot>) -> io::Result<()> {
    if handle.root != scene.root {
        return Err(invalid("Undo source belongs to another scene."));
    }
    let slots = Arc::make_mut(&mut scene.slots);
    let at = slots.iter().position(|s| s.id == handle.slot);
    match (at, before) {
        (Some(i), Some(slot)) => slots[i] = slot,
        (Some(i), None) => {
            slots.remove(i);
        }
        (None, Some(slot)) => slots.push(slot),
        (None, None) => return Err(invalid("The captured placement is unavailable.")),
    }
    Ok(())
}

/// The guard rechecks projection eligibility and authority immediately before publishing.
/// A retry reads the original receipt while returning the current scene, even after other edits.
pub fn accept(
    dir: &Path,
    edit: &Edit,
    fiote: Option<&Origin>,
    guard: impl FnOnce(&Scene) -> io::Result<()>,
) -> io::Result<Accepted> {
    #[cfg(feature = "measure")]
    let start = Instant::now();
    edit.validate().map_err(invalid)?;
    if fiote
        .is_some_and(|f| !nucleus::valid_uid(&f.agent, "r") || !nucleus::valid_uid(&f.thread, "r"))
    {
        return Err(invalid("Invalid Fiote origin."));
    }
    if is_first_format(dir) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, FIRST_FORMAT));
    }
    let (mut store, _) = ModelStore::open_dir(dir)?;
    let current = opened(&store)?;
    if current.scene.document != edit.document {
        return Err(invalid("The captured document is unavailable."));
    }
    if let Some(found) = store.receipt(&edit.request_id) {
        let Some((receipt, _)) = detail_of(found)? else {
            return Err(invalid(
                "The request ID already belongs to a different command or Actor.",
            ));
        };
        if &receipt.edit != edit || receipt.fiote.as_ref() != fiote {
            return Err(invalid(
                "The request ID already belongs to a different command or Actor.",
            ));
        }
        guard(&current.scene)?;
        return Ok(Accepted {
            receipt,
            current,
            replayed: true,
            #[cfg(feature = "measure")]
            writes: WriteMetrics::default(),
            #[cfg(feature = "measure")]
            processing: start.elapsed(),
        });
    }
    if edit.expected != current.revision {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Scene revision conflict. Inspect the accepted revision and retain your draft.",
        ));
    }
    let mut next = current.scene.clone();
    let (handle, effect, before) = match &edit.operation {
        Operation::PlaceCopy { source } => (
            next.place_again(source).map_err(invalid)?,
            Effect::Created,
            None,
        ),
        Operation::Move { target, metres } => {
            let slot = next
                .slot(target)
                .cloned()
                .ok_or_else(|| invalid("The captured placement is unavailable."))?;
            next.edit(target, *metres, slot.record.clone())
                .map_err(invalid)?;
            if next.slot(target).map(|s| s.metres) == Some(slot.metres) {
                return Err(invalid("The placement already has these coordinates."));
            }
            (target.clone(), Effect::Moved, Some(slot))
        }
        Operation::Undo { request_id } => {
            let prior = store
                .receipt(request_id)
                .ok_or_else(|| invalid("Unknown accepted edit."))?;
            let (prior, before) =
                detail_of(prior)?.ok_or_else(|| invalid("Unknown accepted edit."))?;
            if prior.revision != current.revision {
                return Err(invalid("Undo requires the current accepted edit."));
            }
            let now = next.slot(&prior.handle).cloned();
            restore(&mut next, &prior.handle, before)?;
            (prior.handle, prior.effect.inverse(), now)
        }
    };
    next.validate().map_err(invalid)?;
    guard(&next)?;
    let ops = model::diff(store.document(), &model::to_document(&next)?)?;
    let detail = serde_json::to_string(&Detail {
        edit: edit.clone(),
        fiote: fiote.cloned(),
        handle: handle.clone(),
        effect: effect.clone(),
        before,
    })
    .map_err(invalid)?;
    let accepted = store
        .accept_detailed(
            &StoreEdit {
                request: Text::from(edit.request_id.as_str()),
                actor: None,
                ops,
            },
            &Guard::default(),
            Some(Text::from(detail)),
        )
        .map_err(refused)?;
    if store.snapshot_due() {
        store.snapshot()?;
    }
    let revision = revision_of(&accepted.receipt.revision)?;
    let receipt = Receipt {
        edit: edit.clone(),
        fiote: fiote.cloned(),
        revision: revision.clone(),
        handle,
        effect,
    };
    Ok(Accepted {
        current: Opened {
            last_receipt: Some(receipt.clone()),
            scene: next,
            revision,
            imported: false,
        },
        receipt,
        #[cfg(feature = "measure")]
        writes: WriteMetrics {
            staged_bytes: accepted.bytes,
            largest_staged_file_bytes: accepted.bytes,
        },
        replayed: false,
        #[cfg(feature = "measure")]
        processing: start.elapsed(),
    })
}
