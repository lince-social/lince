use std::time::Duration;

pub(crate) const IDLE_CEILING: Duration = Duration::from_secs(300);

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
