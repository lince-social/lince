//! How the Cell's polling workers rest between passes, so a Cell at rest does not wake (the
//! owner's priority, 25 November: the least CPU and energy) while a Cell with work behaves as it
//! did.
//!
//! A worker that has something it could act on (contacts, queued deliveries, pending queries,
//! running jobs) rests its period, exactly as before. A worker with nothing to act on rests until
//! the Cell's data changes: whatever can give it work — an action, a fact, a peer's message
//! received — announces a change (`Engine::watch_general_query_changes`), and the worker passes
//! again `settle` after it. A worker with nothing still looks every [`IDLE_CEILING`], in case
//! something gave it work without announcing it.

use std::time::Duration;

/// The longest a worker with nothing to act on rests.
pub(crate) const IDLE_CEILING: Duration = Duration::from_secs(300);

/// A worker's rest after a pass: `period` while it has work to look for (`Some`), else until the
/// data changes or [`IDLE_CEILING`] passes. A change ends either rest, `settle` later (what
/// arrives together is one pass). False once the Engine is gone.
pub(crate) async fn rest(
    changes: &mut engine::GeneralQueryChanges,
    period: Option<Duration>,
    settle: Duration,
) -> bool {
    tokio::select! {
        changed = changes.changed() => {
            if changed.is_err() {
                return false;
            }
            tokio::time::sleep(settle).await;
            true
        }
        () = tokio::time::sleep(period.unwrap_or(IDLE_CEILING)) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// A worker at its longest rest (nothing to act on) passes again within a second of a change:
    /// what an action, a received message or a new fact announces.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resting_worker_passes_again_at_once_when_the_data_changes() {
        let engine = std::sync::Arc::new(engine::Engine::open_memory().await.expect("engine"));
        let mut changes = engine.watch_general_query_changes();
        let (tx, mut passes) = tokio::sync::mpsc::unbounded_channel();
        let worker = tokio::spawn(async move {
            loop {
                let _ = tx.send(Instant::now());
                if !rest(&mut changes, None, Duration::from_millis(250)).await {
                    break;
                }
            }
        });
        passes.recv().await.expect("the first pass");
        assert!(
            tokio::time::timeout(Duration::from_millis(600), passes.recv())
                .await
                .is_err()
        );
        let announced = Instant::now();
        engine.notify_query_changed();
        let passed = tokio::time::timeout(Duration::from_secs(2), passes.recv())
            .await
            .expect("a pass")
            .expect("open");
        let after = passed.duration_since(announced);
        assert!(
            after >= Duration::from_millis(250) && after < Duration::from_secs(1),
            "{after:?}"
        );
        worker.abort();
    }

    /// With work to look for, a worker keeps its period.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_worker_with_work_keeps_its_period() {
        let engine = engine::Engine::open_memory().await.expect("engine");
        let mut changes = engine.watch_general_query_changes();
        let started = Instant::now();
        assert!(
            rest(
                &mut changes,
                Some(Duration::from_millis(100)),
                Duration::from_millis(250)
            )
            .await
        );
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(100) && took < Duration::from_millis(600),
            "{took:?}"
        );
    }
}
