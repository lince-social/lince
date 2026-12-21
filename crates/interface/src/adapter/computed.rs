//! Results the adapter computes itself (P-73's refactor, `main`'s one-off): Boards' typed queries,
//! Sand packages, the Records with a shader effect, and Records' and Life's queries as they land.
//!
//! Each component's adapter file plugs its queries in with [`Query`]: how a result's rows are computed
//! (on the Cell's runtime, off the adapter's loop) and which changes may change it. The adapter
//! does the rest for every one of them alike: a `nucleus::rows::Feed` per subscription makes the
//! snapshots and deltas a watched query would, so Content's windows, acknowledgements and
//! resynchronisation work as for any subscription; one computation at a time per subscription, a
//! change arriving meanwhile computing it once more; an unchanged result sends nothing; a failed
//! computation closes the subscription with why.
//!
//! **A component's queries, plugged in:** a type implementing [`Query`] in the component's adapter file
//! (`boards.rs`, `packages.rs`, `effects.rs`, `records.rs`, `life.rs`), and in
//! `Adapter::request`'s `Subscribe` arm one branch that parses the component's query text and calls
//! `computed_subscribe(sub, Arc::new(its query), &demand)`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use nucleus::rows as b;
use serde_json::Value as J;

use crate::bus::{Body, SubId};

/// A computation's rows, or why there are none (the subscription closes with it).
pub type Rows<'a> = Pin<Box<dyn Future<Output = Result<Vec<J>, String>> + Send + 'a>>;

/// A change from the Cell, as computed results care.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    /// Facts committed, a refresh after missed facts, the forecast changed, or another sync event.
    Sync(&'a transport::SyncEvent),
    /// The notice log changed.
    Notices,
}

impl Event<'_> {
    /// Facts were committed, or everything may have changed (a refresh).
    pub fn data(&self) -> bool {
        use transport::SyncEvent as E;
        matches!(self, Event::Sync(E::Fact(_) | E::Facts(_) | E::Refresh))
    }

    /// The forecast changed.
    pub fn projection(&self) -> bool {
        matches!(self, Event::Sync(transport::SyncEvent::Projection))
    }
}

/// One computed query of a component.
pub trait Query: Send + Sync + 'static {
    /// Whether `event` may change the result. `rows` is the newest result, when there is one: a
    /// rule may look at its members (the dependency index's rule, D4).
    fn concerns(&self, event: &Event<'_>, rows: Option<&[J]>) -> bool;

    /// The result's rows, each with its `uid` (its identity) and the catalogue's field names.
    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> Rows<'a>;

    /// Whether it shows the notice log: the adapter listens to the log while one does.
    fn reads_notices(&self) -> bool {
        false
    }

    /// Whether its rows come from another Organ, so follow no change of this Cell: Content's
    /// `Resync` of it reads them again (the remote cards ask so when that Organ's Record changed).
    fn remote(&self) -> bool {
        false
    }
}

/// A computed subscription.
pub struct Sub {
    pub query: Arc<dyn Query>,
    pub feed: b::Feed,
    /// The newest result.
    pub result: Option<b::ResultSet>,
    /// Adapter revision assigned when the latest computation started.
    pub epoch: u64,
    /// A computation is under way; `again` when a change arrived meanwhile.
    pub running: bool,
    pub again: bool,
}

impl super::Adapter {
    /// Opens computed subscription `sub` for `query` and computes its first result.
    pub(super) fn computed_subscribe(
        &mut self,
        sub: SubId,
        query: Arc<dyn Query>,
        demand: &crate::bus::SubDemand,
    ) {
        if query.reads_notices() && self.notices.is_none() {
            let changed = self.notices_changed.clone();
            self.notices = Some(
                utils::diagnostics::Diagnostics::global().subscribe(move || {
                    let _ = changed.send(());
                }),
            );
        }
        self.subs.insert(sub, b::Mirror::new());
        self.acked.remove(&sub);
        self.computed.insert(
            sub,
            Sub {
                query,
                feed: b::Feed::new(super::translate::demand(demand)),
                result: None,
                epoch: 0,
                running: false,
                again: false,
            },
        );
        self.computed_compute(sub);
    }

    /// Computes a result on the Cell's runtime; one computation at a time per subscription.
    pub(super) fn computed_compute(&mut self, sub: SubId) {
        let Some(c) = self.computed.get_mut(&sub) else {
            return;
        };
        if c.running {
            c.again = true;
            return;
        }
        c.running = true;
        self.computed_epoch += 1;
        c.epoch = self.computed_epoch;
        let (engine, query, epoch) = (
            Arc::clone(&self.runtime.engine),
            Arc::clone(&c.query),
            c.epoch,
        );
        let answers = self.computed_tx.clone();
        tokio::spawn(async move {
            let rows = query.rows(&engine).await;
            let _ = answers.send((sub, epoch, rows));
        });
    }

    /// A computed result: offered to its feed, or the subscription closed with why.
    pub(super) fn computed_done(&mut self, (sub, epoch, rows): super::Computed) {
        let Some(c) = self.computed.get_mut(&sub) else {
            return;
        };
        if c.epoch != epoch {
            return; // A previous subscription with the same id has finished.
        }
        c.running = false;
        match rows {
            Ok(rows) => {
                c.result = Some(b::ResultSet::new(Arc::new(rows), epoch));
                self.computed_offer(sub);
                if self
                    .computed
                    .get_mut(&sub)
                    .is_some_and(|c| std::mem::take(&mut c.again))
                {
                    self.computed_compute(sub);
                }
            }
            Err(reason) => {
                self.computed.remove(&sub);
                self.subs.remove(&sub);
                super::count(&self.stats.closed, 1);
                self.emit(Body::Closed {
                    sub,
                    reason: Arc::from(reason),
                });
            }
        }
    }

    /// Sends what a computed subscription's feed has for Content now: a snapshot, a delta, or
    /// nothing.
    pub(super) fn computed_offer(&mut self, sub: SubId) {
        let Some(c) = self.computed.get_mut(&sub) else {
            return;
        };
        let Some(result) = c.result.as_ref() else {
            return;
        };
        let Some(out) = c.feed.offer(result) else {
            return;
        };
        let id = sub.to_string();
        match out {
            b::Output::Snapshot(snapshot) => self.row_snapshot(&id, &snapshot),
            b::Output::Delta(delta) => {
                if self.row_delta(&id, &delta).is_some() {
                    super::count(&self.stats.gaps, 1);
                    if let Some(c) = self.computed.get_mut(&sub) {
                        c.feed.resync();
                    }
                    self.computed_offer(sub);
                }
            }
        }
    }

    /// The computed subscriptions a change from the Cell may concern.
    pub(super) fn computed_due(&self, event: Event<'_>) -> Vec<SubId> {
        self.computed
            .iter()
            .filter(|(_, c)| {
                c.query
                    .concerns(&event, c.result.as_ref().map(|r| r.rows().as_slice()))
            })
            .map(|(sub, _)| *sub)
            .collect()
    }

    /// A change from the Cell: the computed results it may concern are computed again.
    pub(super) fn computed_event(&mut self, event: Event<'_>) {
        for sub in self.computed_due(event) {
            self.computed_compute(sub);
        }
    }

    /// Content acknowledged revision `rev` of `sub`; false when `sub` is not computed here.
    pub(super) fn computed_ack(&mut self, sub: SubId, rev: u64) -> bool {
        let Some(c) = self.computed.get_mut(&sub) else {
            return false;
        };
        c.feed.acknowledge(rev);
        self.computed_offer(sub);
        true
    }

    /// Content's new demand for `sub`; false when `sub` is not computed here.
    pub(super) fn computed_demand(&mut self, sub: SubId, demand: &crate::bus::SubDemand) -> bool {
        let Some(c) = self.computed.get_mut(&sub) else {
            return false;
        };
        c.feed.set_demand(super::translate::demand(demand));
        self.computed_offer(sub);
        true
    }

    /// Content asked for `sub` whole again; false when `sub` is not computed here.
    pub(super) fn computed_resync(&mut self, sub: SubId) -> bool {
        let Some(c) = self.computed.get_mut(&sub) else {
            return false;
        };
        c.feed.resync();
        let again = c.query.remote();
        self.computed_offer(sub);
        if again {
            self.computed_compute(sub);
        }
        true
    }

    /// Content let `sub` go; false when `sub` is not computed here. The notice log is no longer
    /// listened to once no subscription shows it.
    pub(super) fn computed_unsubscribe(&mut self, sub: SubId) -> bool {
        if self.computed.remove(&sub).is_none() {
            return false;
        }
        self.subs.remove(&sub);
        if !self.computed.values().any(|c| c.query.reads_notices()) {
            self.notices = None;
        }
        true
    }
}
