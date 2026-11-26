// non-lean-yet
// Scope: fn spawn.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 30, 57, 58, 59.
// - [Clippy probe: clippy::clone_on_ref_ptr] Make shared ownership explicit at retained clones.
//   Sites 59.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   7.

use crate::CellRuntime;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub fn spawn(runtime: CellRuntime) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut active = HashMap::new();
        let mut attempted = HashMap::new();
        let mut tasks = tokio::task::JoinSet::new();
        let Ok(blobs) = runtime.engine.blob_sync() else {
            return;
        };
        let mut changes = blobs.watch();
        loop {
            // A pass steps every unsettled transfer; while one remains it looks again every 5 s,
            // otherwise only when the transfers change (no wake-up at rest).
            let mut pending = !active.is_empty();
            let wire = runtime.wire.read().await.clone();
            if let Some(wire) = wire
                && let Ok(mut transfers) = runtime.engine.blob_transfers().await
            {
                transfers.sort_by_key(|transfer| attempted.get(&transfer.id).copied());
                attempted.retain(|id, _| transfers.iter().any(|transfer| transfer.id == *id));
                for transfer in transfers {
                    if active.contains_key(&transfer.id)
                        || (transfer.direction == "incoming" && transfer.state == "offered")
                        || transfer.settled
                    {
                        continue;
                    }
                    pending = true;
                    if attempted
                        .get(&transfer.id)
                        .is_some_and(|at: &Instant| at.elapsed() < Duration::from_secs(5))
                    {
                        continue;
                    }
                    let download = transfer.direction == "incoming" && transfer.state == "accepted";
                    if active.values().filter(|kind| **kind == download).count()
                        >= if download { 2 } else { 4 }
                    {
                        continue;
                    }
                    active.insert(transfer.id.clone(), download);
                    attempted.insert(transfer.id.clone(), Instant::now());
                    let wire = wire.clone();
                    tasks.spawn(async move {
                        let _ = wire.blob_step(&transfer.id).await;
                        transfer.id
                    });
                }
            }
            let again = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                tokio::select! {
                    () = tokio::time::sleep_until(again), if pending => break,
                    changed = changes.changed() => {
                        if changed.is_err() { return; }
                        break;
                    }
                    Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                        match result {
                            Ok(id) => { active.remove(&id); }
                            Err(error) => { tracing::error!(%error, "Blob Sync worker stopped"); active.clear(); }
                        }
                    }
                }
            }
        }
    })
}
