use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use nucleus::rows as b;
use serde_json::Value as J;

use crate::bus::{Body, SubId};

pub type Rows<'a> = Pin<Box<dyn Future<Output = Result<Vec<J>, String>> + Send + 'a>>;

#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    Sync(&'a transport::SyncEvent),
    Notices,
}

impl Event<'_> {
    pub fn data(&self) -> bool {
        use transport::SyncEvent as E;
        matches!(self, Event::Sync(E::Fact(_) | E::Facts(_) | E::Refresh))
    }

    pub fn projection(&self) -> bool {
        matches!(self, Event::Sync(transport::SyncEvent::Projection))
    }
}

pub trait Query: Send + Sync + 'static {
    fn concerns(&self, event: &Event<'_>, rows: Option<&[J]>) -> bool;

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> Rows<'a>;

    fn periodic(&self) -> bool {
        false
    }

    fn reads_notices(&self) -> bool {
        false
    }

    fn remote(&self) -> bool {
        false
    }
}

pub struct Sub {
    pub query: Arc<dyn Query>,
    pub feed: b::Feed,
    pub result: Option<b::ResultSet>,
    pub epoch: u64,
    pub running: bool,
    pub again: bool,
    pub watch: Option<tokio::task::AbortHandle>,
    pub namespace: Option<Arc<std::sync::Mutex<super::rows::Interner>>>,
}

impl Drop for Sub {
    fn drop(&mut self) {
        if let Some(task) = self.watch.take() {
            task.abort();
        }
    }
}

impl super::Adapter {
    pub(super) fn computed_subscribe(
        &mut self,
        sub: SubId,
        query: Arc<dyn Query>,
        demand: &crate::bus::SubDemand,
    ) {
        self.register_computed(sub, query, demand);
        self.computed_compute(sub);
    }

    pub(super) fn register_computed(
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
                watch: None,
                namespace: None,
            },
        );
    }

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

    pub(super) fn computed_done(&mut self, (sub, epoch, rows): super::Computed) {
        let Some(c) = self.computed.get_mut(&sub) else {
            return;
        };
        if c.epoch != epoch {
            return;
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
                if c.namespace.is_some() || c.query.remote() {
                    c.result = Some(b::ResultSet::new(Arc::new(Vec::new()), epoch));
                    c.feed.resync();
                    self.computed_offer(sub);
                }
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

    pub(super) fn computed_due(&self, event: Event<'_>) -> Vec<SubId> {
        self.computed
            .iter()
            .filter(|(_, c)| {
                if matches!(event, Event::Sync(transport::SyncEvent::Ephemeral)) {
                    return c.query.periodic();
                }
                c.query
                    .concerns(&event, c.result.as_ref().map(|r| r.rows().as_slice()))
            })
            .map(|(sub, _)| *sub)
            .collect()
    }

    pub(super) fn computed_event(&mut self, event: Event<'_>) {
        for sub in self.computed_due(event) {
            self.computed_compute(sub);
        }
    }

    pub(super) fn computed_ack(&mut self, sub: SubId, rev: u64) -> bool {
        let Some(c) = self.computed.get_mut(&sub) else {
            return false;
        };
        c.feed.acknowledge(rev);
        self.computed_offer(sub);
        true
    }

    pub(super) fn computed_demand(&mut self, sub: SubId, demand: &crate::bus::SubDemand) -> bool {
        let Some(c) = self.computed.get_mut(&sub) else {
            return false;
        };
        c.feed.set_demand(super::translate::demand(demand));
        self.computed_offer(sub);
        true
    }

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
