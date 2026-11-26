// non-lean-yet
// Scope: const REPUBLISH_INTERVAL, fn spawn_runner, fn supervised, fn spawn_social.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 13, 57, 134, 189,
//   252.
// - [Clippy probe: clippy::as_conversions] Use From or TryFrom when it preserves the conversion
//   contract. Sites 237.
// - [Clippy probe: clippy::cast_sign_loss] Prove the sign or preserve behavior with an explicit
//   conversion. Sites 237.
// - [Clippy probe: clippy::clone_on_ref_ptr] Make shared ownership explicit at retained clones.
//   Sites 57.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 253.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   7, 60, 88, 102, 115, 132, 165, 185, 240, 266.

use std::time::Duration;

use crate::CellRuntime;
use crate::pace::rest;

/// What arrives together with a change is one pass.
const SETTLE: Duration = Duration::from_millis(250);

/// Whether the social and peer workers have anything to act on; on a failed read they behave as
/// before (they look on their period).
async fn social_work(state: &CellRuntime) -> bool {
    state.engine.social_has_work().await.unwrap_or(true)
}

const REPUBLISH_INTERVAL: Duration = Duration::from_secs(3600);

pub fn spawn_runner(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut bus = state.engine.subscribe();
        let mut queries = state.engine.watch_general_query_changes();
        let mut next_republish = tokio::time::Instant::now() + REPUBLISH_INTERVAL;
        loop {
            let wire = state.wire.read().await.clone();
            match match &wire {
                Some(wire) => wire.sync_once().await,
                None => Ok(0),
            } {
                Ok(moved) if moved > 0 => tracing::debug!(moved, "sync pass moved batches"),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "sync pass failed"),
            }
            if tokio::time::Instant::now() >= next_republish {
                next_republish = tokio::time::Instant::now() + REPUBLISH_INTERVAL;
                republish(&state, wire.as_deref()).await;
            }
            drop(wire);
            let sleep_secs = match shortest_interval(&state).await {
                Ok(seconds) => seconds,
                Err(error) => {
                    tracing::warn!(%error, "Cannot read sync settings. Lince will retry in 30 seconds");
                    30
                }
            };
            tokio::select! {
                changed = queries.changed() => {
                    if changed.is_err() { break; }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                _ = tokio::time::sleep(Duration::from_secs(sleep_secs)) => {}
                received = bus.recv() => {
                    if matches!(received, Err(tokio::sync::broadcast::error::RecvError::Closed)) { break; }
                    if received.is_ok() {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        while bus.try_recv().is_ok() {}
                    }
                }
            }
        }
    })
}

fn supervised<F, Fut>(state: CellRuntime, worker: engine::social::Worker, run: F) -> tokio::task::JoinHandle<()>
where
    F: Fn(CellRuntime) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    crate::social_host::supervise(state.engine.clone(), worker, move || tokio::spawn(run(state.clone())))
}

pub fn spawn_social(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Publication, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            if active {
                let online = state.wire.read().await.is_some();
                let mut succeeded = true;
                succeeded &= state.engine.social_refresh_reply_authorizations().await.is_ok();
                succeeded &= state.engine.social_reconcile_private_admissions().await.is_ok();
                succeeded &= state.engine.social_reconcile_revealed_contacts().await.is_ok();
                succeeded &= state.engine.social_prepare_messages_once().await.is_ok();
                succeeded &= state.engine.social_process_message_events_once().await.is_ok();
                if online {
                    succeeded &= state.engine.social_publish_once().await.is_ok();
                    succeeded &= state.engine.social_send_reports_once().await.is_ok();
                }
                state.engine.social_worker_completed(engine::social::Worker::Publication, succeeded);
                if !succeeded { tracing::debug!("Social publication or authorization remains queued"); }
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(5)), SETTLE).await { break; }
        }
    })
}

pub fn spawn_private_send(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Send, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let sent = state.engine.social_send_private_once().await.is_ok();
                let refreshed = state.engine.social_refresh_private_routes_once().await.is_ok();
                state.engine.social_worker_completed(engine::social::Worker::Send, sent && refreshed);
                if !sent || !refreshed { tracing::debug!("Private delivery or route refresh remains queued"); }
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(5)), SETTLE).await { break; }
        }
    })
}

pub fn spawn_private_pickup(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Pickup, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let succeeded = state.engine.social_collect_private_once().await.is_ok();
                state.engine.social_worker_completed(engine::social::Worker::Pickup, succeeded);
                if !succeeded { tracing::debug!("Private mailbox pickup remains queued"); }
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(5)), SETTLE).await { break; }
        }
    })
}

pub fn spawn_gossip(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Gossip, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let succeeded = state.engine.social_gossip_once().await.is_ok();
                state.engine.social_worker_completed(engine::social::Worker::Gossip, succeeded);
                if !succeeded { tracing::debug!("Public announcement forwarding remains bounded and queued"); }
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(5)), SETTLE).await { break; }
        }
    })
}

pub fn spawn_ask(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Ask, |state| async move {
        let evidence_state=state.clone();
        let evidence=async move {
            let mut changes=evidence_state.engine.watch_general_query_changes();
            loop {
                // A query is queued by an action, which announces a change.
                let active = evidence_state.engine.trust_requests_pending().await;
                if active && evidence_state.wire.read().await.is_some() && evidence_state.engine.refresh_trust_requests_once().await.is_err() {
                    tracing::debug!("Reviewed evidence query work remains bounded by its original deadline");
                }
                if !rest(&mut changes, active.then_some(Duration::from_secs(1)), Duration::from_millis(100)).await { break; }
            }
        };
        let announcements=async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let succeeded = state.engine.social_ask_once().await.is_ok();
                state.engine.social_worker_completed(engine::social::Worker::Ask, succeeded);
                if !succeeded { tracing::debug!("Contact query work waits within its original bounded deadline"); }
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(1)), SETTLE).await { break; }
        }
        };
        tokio::join!(announcements,evidence);
    })
}

pub fn spawn_subscriptions(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state,engine::social::Worker::Subscriptions,|state| async move {
        let mut changes=state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            if active {
                let online=state.wire.read().await.is_some();
                let result=state.engine.social_subscriptions_once(online).await;
                state.engine.social_worker_completed(engine::social::Worker::Subscriptions,result.is_ok());
                if let Ok(notices)=result {
                    for id in notices {
                        utils::diagnostics::Diagnostics::global().report(&format!("social::saved-search::{id}"),"New public announcements match a saved search. Open Discovery's saved searches to review cached matches.");
                    }
                } else {tracing::debug!("Saved-search work waits for participation, permission or bounded resources");}
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(5)), SETTLE).await { break; }
        }
    })
}

pub fn spawn_mail_delivery(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            let active = social_work(&state).await;
            let wire = state.wire.read().await.clone();
            if active && let Some(wire) = wire {
                if let Err(error) = wire.retry_saved_mail_once().await {
                    tracing::debug!(%error, "Saved mail delivery remains queued");
                }
                if let Err(error) = wire.collect_own_mail().await {
                    tracing::debug!(%error, "Mail collection will retry");
                }
            }
            if !rest(&mut changes, active.then_some(Duration::from_secs(5)), SETTLE).await { break; }
        }
    })
}

async fn republish(state: &CellRuntime, wire: Option<&engine::wire::Wire>) {
    if let Err(error) = state.engine.renew_local_roster().await {
        tracing::warn!(%error, "Could not renew the device roster");
    }
    if wire.map(engine::wire::Wire::reach) == Some(engine::wire::Reach::Local) || wire.is_none() {
        return;
    }
    let organ = match store::organs::local(&state.store.pool).await {
        Ok(Some(organ)) => organ,
        Ok(None) => {
            tracing::warn!("Cannot publish the directory record: the local Organ is missing");
            return;
        }
        Err(error) => {
            tracing::warn!(%error, "Cannot read the local Organ for the directory record");
            return;
        }
    };
    if let Err(error) = state.engine.republish_public_record(&organ.uid).await {
        tracing::warn!(%error, "could not republish the directory record");
    }
}

async fn shortest_interval(state: &CellRuntime) -> Result<u64, String> {
    let _read = engine::performance::Span::new("sync-catchup-interval-read-await");
    let interval = store::organs::minimum_catchup_interval(&state.store.pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(interval.map_or(30, |seconds| seconds.clamp(5, 300) as u64))
}

pub fn spawn_presence(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut changes = state.engine.presence.changes();
        let mut active = false;
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                changed = changes.changed() => { if changed.is_err() { break } }
                _ = interval.tick(), if active => {}
            }
            let next = state.engine.presence.has_viewers();
            let wire = state.wire.read().await.clone();
            if (active || next)
                && let Some(wire) = wire
            {
                if let Err(error) = wire.sync_presence().await {
                    tracing::debug!(%error, "Cursor presence exchange failed");
                }
            }
            active = next;
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
}

pub fn spawn_location(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // Nothing shared, requested or offered: nothing to renew or expire until something is
            // (the Engine signals it); otherwise every second, as before.
            if state.engine.location_idle().await {
                state.engine.location_activity().await;
                interval.reset();
            }
            interval.tick().await;
            if state.engine.location_tick().await.is_err() {
                state.engine.location_device_unavailable().await;
            }
        }
    })
}
