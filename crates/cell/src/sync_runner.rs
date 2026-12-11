// non-lean-yet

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

#[cfg(feature = "measure")]
static PASSES: std::sync::Mutex<std::collections::BTreeMap<&'static str, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Named worker activations, including passes coalesced into one runtime wake.
#[cfg(feature = "measure")]
pub fn pass_counts() -> std::collections::BTreeMap<&'static str, u64> {
    PASSES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(feature = "measure")]
fn count_pass(name: &'static str) {
    if let Ok(mut counts) = PASSES.try_lock() {
        *counts.entry(name).or_default() += 1;
    }
}

/// The sync runner: a pass (`Wire::sync_once`: group membership, introductions, record moves, the
/// outbox, catch-up and sibling pulls, own mail, the sealing key, the mailbox and the op log's
/// upkeep) on the shortest enabled feed interval. Each contact has its own due time.
/// A feed policy change wakes the runner, and the device roster is renewed hourly.
///
/// With no social or peer state (`Engine::replication_has_work`) there
/// is nobody to sync with, and each step of a pass is a read that finds nothing: the pass is
/// skipped and the runner waits for a change instead of its interval (DECISIONS-BUS, "The Cell at
/// rest"). Whatever gives it peers announces a change — a contact added, a device paired, a
/// message received — and the runner passes `SETTLE` after it.
pub fn spawn_runner(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    let engine = state.engine.clone();
    let mut next_republish = tokio::time::Instant::now() + REPUBLISH_INTERVAL;
    let live = state.clone();
    let siblings = state.clone();
    let periodic = run(engine, move |peers| {
        let republish_due = tokio::time::Instant::now() >= next_republish;
        if republish_due {
            next_republish = tokio::time::Instant::now() + REPUBLISH_INTERVAL;
        }
        let state = state.clone();
        async move {
            let wire = state.wire.read().await.clone();
            if peers && let Some(wire) = &wire {
                match wire.scheduled_sync().await {
                    Ok(moved) if moved > 0 => tracing::debug!(moved, "sync pass moved batches"),
                    Ok(_) => {}
                    Err(error) => tracing::warn!(%error, "sync pass failed"),
                }
            }
            if republish_due {
                republish(&state, wire.as_deref()).await;
            }
        }
    });
    tokio::spawn(async move {
        tokio::join!(periodic, live_edits(live), sibling_edits(siblings));
    })
}

/// A local change reaches this Organ's other Cells `SETTLE` after it, not at the next catch-up
/// pass (up to its interval, 30 s by default). After a change or a fact, when this Cell has
/// written operations of its own since it last looked (`store::sync_ops::own_head`), it
/// exchanges with its siblings at once. What sync imports carries its author's Cell and leaves
/// the head where it was, so sync's own facts start no exchange and keep the pass's deadline.
/// At rest nothing changes and nothing wakes.
async fn sibling_edits(state: CellRuntime) {
    let mut bus = state.engine.subscribe();
    let mut changes = state.engine.watch_general_query_changes();
    let mut exchanged = store::sync_ops::own_head(&state.store.pool)
        .await
        .ok()
        .flatten();
    loop {
        #[cfg(feature = "measure")]
        count_pass("sibling-edits");
        tokio::select! {
            received = bus.recv() => {
                if matches!(received, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    return;
                }
            }
            changed = changes.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
        tokio::time::sleep(SETTLE).await;
        while !matches!(
            bus.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty
                | tokio::sync::broadcast::error::TryRecvError::Closed)
        ) {}
        let head = match store::sync_ops::own_head(&state.store.pool).await {
            Ok(head) => head,
            Err(error) => {
                tracing::debug!(%error, "Cannot read this Cell's newest operation");
                continue;
            }
        };
        if head == exchanged {
            continue;
        }
        let Some(wire) = state.wire.read().await.clone() else {
            continue;
        };
        exchanged = head;
        if let Err(error) = wire.sync_siblings().await {
            tracing::debug!(%error, "local changes wait for the catch-up pass");
        }
    }
}

async fn live_edits(state: CellRuntime) {
    let mut bus = state.engine.subscribe();
    while let Some(records) = live_documents(&state.engine, &mut bus).await {
        if let Some(wire) = state.wire.read().await.clone()
            && let Err(error) = wire.push_live_edits(&records).await
        {
            tracing::debug!(%error, "live edits remain queued for catch-up");
        }
    }
}

async fn live_documents(
    engine: &engine::Engine,
    bus: &mut tokio::sync::broadcast::Receiver<nucleus::Fact>,
) -> Option<Vec<String>> {
    const EDIT: Option<&str> = Some("{\"collab\":true}");
    loop {
        #[cfg(feature = "measure")]
        count_pass("live-documents");
        let first = match bus.recv().await {
            Ok(fact) if fact.payload.as_deref() == EDIT && engine.presence.has_viewers() => fact,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            _ => continue,
        };
        tokio::time::sleep(SETTLE).await;
        let viewed: std::collections::HashSet<_> = engine.presence.records().into_iter().collect();
        let mut changed = std::collections::BTreeSet::new();
        if viewed.contains(&first.record_uid) {
            changed.insert(first.record_uid);
        }
        while let Ok(fact) = bus.try_recv() {
            if fact.payload.as_deref() == EDIT && viewed.contains(&fact.record_uid) {
                changed.insert(fact.record_uid);
            }
        }
        if !changed.is_empty() {
            return Some(changed.into_iter().collect());
        }
    }
}

/// The sync runner's passes and rests. `pass(peers)` runs at once, then again: `SETTLE` after a
/// change or a fact while resting, and on the shortest catch-up interval with social or peer state
/// (`peers`); and, without, at the latest every [`crate::pace::IDLE_CEILING`]. Ends when the
/// Engine is gone.
async fn run<P, F>(engine: std::sync::Arc<engine::Engine>, mut pass: P)
where
    P: FnMut(bool) -> F,
    F: std::future::Future<Output = ()>,
{
    let mut bus = engine.subscribe();
    let mut queries = engine.watch_general_query_changes();
    loop {
        #[cfg(feature = "measure")]
        count_pass("replication");
        let peers = engine.replication_has_work().await.unwrap_or(true);
        pass(peers).await;
        let rest = if peers {
            match shortest_interval(&engine.store).await {
                Ok(seconds) => Duration::from_secs(seconds),
                Err(error) => {
                    tracing::warn!(%error, "Cannot read sync settings. Lince will retry in 30 seconds");
                    Duration::from_secs(30)
                }
            }
        } else {
            crate::pace::IDLE_CEILING
        };
        if peers {
            let deadline = tokio::time::sleep(rest);
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    biased;
                    () = &mut deadline => break,
                    received = bus.recv() => match received {
                        Ok(fact) if fact.payload.as_deref().is_some_and(|p| p.contains("\"sync_in\"") || p.contains("\"contact_trust\"")) => {
                            tokio::time::sleep(SETTLE).await;
                            break;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                        _ => {}
                    }
                }
            }
            continue;
        }
        tokio::select! {
            changed = queries.changed() => {
                if changed.is_err() { break; }
                tokio::time::sleep(SETTLE).await;
            }
            () = tokio::time::sleep(rest) => {}
            received = bus.recv() => {
                if matches!(received, Err(tokio::sync::broadcast::error::RecvError::Closed)) { break; }
                if received.is_ok() {
                    tokio::time::sleep(SETTLE).await;
                    while bus.try_recv().is_ok() {}
                }
            }
        }
    }
}

fn supervised<F, Fut>(
    state: CellRuntime,
    worker: engine::social::Worker,
    run: F,
) -> tokio::task::JoinHandle<()>
where
    F: Fn(CellRuntime) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    crate::social_host::supervise(state.engine.clone(), worker, move || {
        tokio::spawn(run(state.clone()))
    })
}

pub fn spawn_social(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(
        state,
        engine::social::Worker::Publication,
        |state| async move {
            let mut changes = state.engine.watch_general_query_changes();
            loop {
                #[cfg(feature = "measure")]
                count_pass("social");
                let active = social_work(&state).await;
                if active {
                    let online = state.wire.read().await.is_some();
                    let mut succeeded = true;
                    succeeded &= state
                        .engine
                        .social_refresh_reply_authorizations()
                        .await
                        .is_ok();
                    succeeded &= state
                        .engine
                        .social_reconcile_private_admissions()
                        .await
                        .is_ok();
                    succeeded &= state
                        .engine
                        .social_reconcile_revealed_contacts()
                        .await
                        .is_ok();
                    succeeded &= state.engine.social_prepare_messages_once().await.is_ok();
                    succeeded &= state
                        .engine
                        .social_process_message_events_once()
                        .await
                        .is_ok();
                    if online {
                        succeeded &= state.engine.social_publish_once().await.is_ok();
                        succeeded &= state.engine.social_send_reports_once().await.is_ok();
                    }
                    state
                        .engine
                        .social_worker_completed(engine::social::Worker::Publication, succeeded);
                    if !succeeded {
                        tracing::debug!("Social publication or authorization remains queued");
                    }
                }
                if !rest(
                    &mut changes,
                    active.then_some(Duration::from_secs(5)),
                    SETTLE,
                )
                .await
                {
                    break;
                }
            }
        },
    )
}

pub fn spawn_private_send(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Send, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            #[cfg(feature = "measure")]
            count_pass("private-send");
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let sent = state.engine.social_send_private_once().await.is_ok();
                let refreshed = state
                    .engine
                    .social_refresh_private_routes_once()
                    .await
                    .is_ok();
                state
                    .engine
                    .social_worker_completed(engine::social::Worker::Send, sent && refreshed);
                if !sent || !refreshed {
                    tracing::debug!("Private delivery or route refresh remains queued");
                }
            }
            if !rest(
                &mut changes,
                active.then_some(Duration::from_secs(5)),
                SETTLE,
            )
            .await
            {
                break;
            }
        }
    })
}

pub fn spawn_private_pickup(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Pickup, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            #[cfg(feature = "measure")]
            count_pass("private-pickup");
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let succeeded = state.engine.social_collect_private_once().await.is_ok();
                state
                    .engine
                    .social_worker_completed(engine::social::Worker::Pickup, succeeded);
                if !succeeded {
                    tracing::debug!("Private mailbox pickup remains queued");
                }
            }
            if !rest(
                &mut changes,
                active.then_some(Duration::from_secs(5)),
                SETTLE,
            )
            .await
            {
                break;
            }
        }
    })
}

pub fn spawn_gossip(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Gossip, |state| async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            #[cfg(feature = "measure")]
            count_pass("gossip");
            let active = social_work(&state).await;
            if active && state.wire.read().await.is_some() {
                let succeeded = state.engine.social_gossip_once().await.is_ok();
                state
                    .engine
                    .social_worker_completed(engine::social::Worker::Gossip, succeeded);
                if !succeeded {
                    tracing::debug!("Public announcement forwarding remains bounded and queued");
                }
            }
            if !rest(
                &mut changes,
                active.then_some(Duration::from_secs(5)),
                SETTLE,
            )
            .await
            {
                break;
            }
        }
    })
}

pub fn spawn_ask(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(state, engine::social::Worker::Ask, |state| async move {
        let evidence_state = state.clone();
        let evidence = async move {
            let mut changes = evidence_state.engine.watch_general_query_changes();
            loop {
                #[cfg(feature = "measure")]
                count_pass("ask");
                let active = evidence_state.engine.trust_requests_pending().await;
                if active
                    && evidence_state.wire.read().await.is_some()
                    && evidence_state
                        .engine
                        .refresh_trust_requests_once()
                        .await
                        .is_err()
                {
                    tracing::debug!(
                        "Reviewed evidence query work remains bounded by its original deadline"
                    );
                }
                if !rest(
                    &mut changes,
                    active.then_some(Duration::from_secs(1)),
                    Duration::from_millis(100),
                )
                .await
                {
                    break;
                }
            }
        };
        let announcements = async move {
            let mut changes = state.engine.watch_general_query_changes();
            loop {
                let active = social_work(&state).await;
                if active && state.wire.read().await.is_some() {
                    let succeeded = state.engine.social_ask_once().await.is_ok();
                    state
                        .engine
                        .social_worker_completed(engine::social::Worker::Ask, succeeded);
                    if !succeeded {
                        tracing::debug!(
                            "Contact query work waits within its original bounded deadline"
                        );
                    }
                }
                if !rest(
                    &mut changes,
                    active.then_some(Duration::from_secs(1)),
                    SETTLE,
                )
                .await
                {
                    break;
                }
            }
        };
        tokio::join!(announcements, evidence);
    })
}

pub fn spawn_subscriptions(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    supervised(
        state,
        engine::social::Worker::Subscriptions,
        |state| async move {
            let mut changes = state.engine.watch_general_query_changes();
            loop {
                #[cfg(feature = "measure")]
                count_pass("subscriptions");
                let active = social_work(&state).await;
                if active {
                    let online = state.wire.read().await.is_some();
                    let result = state.engine.social_subscriptions_once(online).await;
                    state.engine.social_worker_completed(
                        engine::social::Worker::Subscriptions,
                        result.is_ok(),
                    );
                    if let Ok(notices) = result {
                        for id in notices {
                            utils::diagnostics::Diagnostics::global().report(&format!("social::saved-search::{id}"),"New public announcements match a saved search. Open Discovery's saved searches to review cached matches.");
                        }
                    } else {
                        tracing::debug!(
                            "Saved-search work waits for participation, permission or bounded resources"
                        );
                    }
                }
                if !rest(
                    &mut changes,
                    active.then_some(Duration::from_secs(5)),
                    SETTLE,
                )
                .await
                {
                    break;
                }
            }
        },
    )
}

pub fn spawn_mail_delivery(state: CellRuntime) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut changes = state.engine.watch_general_query_changes();
        loop {
            #[cfg(feature = "measure")]
            count_pass("mail");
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
            if !rest(
                &mut changes,
                active.then_some(Duration::from_secs(5)),
                SETTLE,
            )
            .await
            {
                break;
            }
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

async fn shortest_interval(store: &store::Store) -> Result<u64, String> {
    let _read = engine::performance::Span::new("sync-catchup-interval-read-await");
    let interval = store::organs::minimum_catchup_interval(&store.pool)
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
            #[cfg(feature = "measure")]
            count_pass("presence");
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
            if state.engine.location_idle().await {
                state.engine.location_activity().await;
                interval.reset();
            }
            interval.tick().await;
            #[cfg(feature = "measure")]
            count_pass("location");
            if state.engine.location_tick().await.is_err() {
                state.engine.location_device_unavailable().await;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    /// Starts the runner's loop with a pass that reports when it ran and whether the Cell had
    /// peers.
    fn runner(
        engine: &Arc<engine::Engine>,
    ) -> (
        tokio::task::JoinHandle<()>,
        tokio::sync::mpsc::UnboundedReceiver<(Instant, bool)>,
    ) {
        let (tx, passes) = tokio::sync::mpsc::unbounded_channel();
        let handle = tokio::spawn(run(engine.clone(), move |peers| {
            let _ = tx.send((Instant::now(), peers));
            std::future::ready(())
        }));
        (handle, passes)
    }

    /// Waits until no pass has come for `quiet`.
    async fn settle(
        passes: &mut tokio::sync::mpsc::UnboundedReceiver<(Instant, bool)>,
        quiet: Duration,
    ) {
        while tokio::time::timeout(quiet, passes.recv()).await.is_ok() {}
    }

    async fn add_contact(engine: &engine::Engine, node: &str) {
        let invite = engine::pairing::PairingInvite {
            node_id: node.into(),
            root_key: None,
            label: None,
            addrs: vec![],
        };
        engine
            .act(
                engine::actions::Action::AddKnownOrgan {
                    invite: invite.encode(),
                    name: "Bea".into(),
                },
                None,
            )
            .await
            .expect("add a contact by its code");
    }

    #[tokio::test]
    async fn live_edits_coalesce_only_viewed_documents_and_stop_when_the_editor_closes() {
        let engine = engine::Engine::open_memory().await.unwrap();
        store::organs::ensure_local(&engine.store.pool, "http://editing")
            .await
            .unwrap();
        let mut records = Vec::new();
        for head in ["Editing", "Quiet"] {
            let row = store::records::create(
                &engine.store.pool,
                store::records::NewRecord {
                    slug: None,
                    kind: nucleus::RecordKind::Plain,
                    head,
                    body: "",
                    quantity: store::exact::zero(),
                },
            )
            .await
            .unwrap();
            records.push(row.uid);
        }
        let mut bus = engine.subscribe();
        let editing = &records[0];
        engine.presence.join(editing, "editor");
        for (uid, body) in [
            (&records[1], "quiet"),
            (editing, "first"),
            (editing, "second"),
        ] {
            engine
                .act(
                    engine::actions::Action::EditRecordText {
                        target: uid.clone(),
                        head: None,
                        body: Some(body.into()),
                    },
                    None,
                )
                .await
                .unwrap();
        }
        let batch = tokio::time::timeout(Duration::from_secs(3), live_documents(&engine, &mut bus))
            .await
            .expect("the edit became due ahead of the five-second ordinary check");
        assert_eq!(batch, Some(vec![editing.clone()]));
        engine.presence.leave_cursor(Some(editing), "editor");
        engine
            .write_record_text(editing, None, Some("after closing"))
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(SETTLE * 2, live_documents(&engine, &mut bus))
                .await
                .is_err()
        );
    }

    /// A Cell with nobody to sync with does not pass on a timer; the moment a peer arrives (here
    /// a contact added by its code, which announces a change as every way of gaining one does),
    /// the runner passes, with peers, within a second.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resting_runner_syncs_within_a_second_of_a_peer_arriving() {
        let engine = Arc::new(engine::Engine::open_memory().await.expect("engine"));
        let (handle, mut passes) = runner(&engine);
        let (_, peers) = passes.recv().await.expect("the first pass");
        assert!(!peers, "a new Cell has nobody to sync with");
        settle(&mut passes, Duration::from_millis(800)).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(1500), passes.recv())
                .await
                .is_err(),
            "at rest the runner does not pass"
        );
        let arrived = Instant::now();
        add_contact(&engine, "peer-arriving").await;
        let (passed, peers) = tokio::time::timeout(Duration::from_secs(3), passes.recv())
            .await
            .expect("a pass after the peer arrived")
            .expect("open");
        let after = passed.duration_since(arrived);
        assert!(peers, "the pass knows it has a peer to sync with");
        assert!(
            after >= SETTLE && after < Duration::from_secs(1),
            "{after:?}"
        );
        handle.abort();
    }

    /// With peers the runner keeps its catch-up interval (5 s here) while nothing changes, as it
    /// did before the gate.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_runner_with_peers_keeps_its_catch_up_interval() {
        let engine = Arc::new(engine::Engine::open_memory().await.expect("engine"));
        add_contact(&engine, "peer-syncing").await;
        store::sqlx::query("UPDATE organ_contact SET sync_in = 1, catchup_interval_secs = 5")
            .execute(&engine.store.pool)
            .await
            .expect("an incoming catch-up every 5 s");
        let (handle, mut passes) = runner(&engine);
        let (_, peers) = passes.recv().await.expect("the first pass");
        assert!(peers);
        settle(&mut passes, Duration::from_millis(600)).await;
        let quiet = Instant::now();
        let (passed, peers) = tokio::time::timeout(Duration::from_secs(8), passes.recv())
            .await
            .expect("a pass on the interval")
            .expect("open");
        let after = passed.duration_since(quiet);
        assert!(peers);
        assert!(
            after > Duration::from_secs(3) && after < Duration::from_millis(5600),
            "{after:?}"
        );
        handle.abort();
    }
}
