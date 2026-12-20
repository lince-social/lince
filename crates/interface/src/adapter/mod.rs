//! The backend adapter: the Cell's revisioned row changes for Content's store, and Content's
//! requests for the Cell.
//!
//! The Backend boundary workstream's `watch` answers a live query with a snapshot, then deltas:
//! list operations, rows entering the window, field patches, chained by revision, at most eight
//! unacknowledged, nothing for an unchanged result or a paused subscription (transport
//! DECISIONS-BUS D3, D5, D7). The adapter translates: rows by Record id and field id for Content's
//! bus; Content's demand and acknowledgements for the session; Content's edits as journaled edits,
//! whose answers come back as Content's receipts. It runs as a task on the Cell's runtime with one
//! local session, so the translation happens on Cell threads, never on Content's (`02b` §5.6).

mod actions;
pub mod areas;
pub mod boards;
pub mod computed;
pub mod effects;
pub(crate) mod files;
mod fiote;
pub mod ide;
pub(crate) mod insight;
mod instinct;
pub(crate) mod kanban;
mod life;
#[cfg(test)]
mod live_tests;
pub(crate) mod media;
pub mod opening;
mod packages;
mod reconcile;
mod records;
pub mod rows;
pub mod runs;
pub mod spaces;
pub(crate) mod sync;
pub mod terminal;
#[cfg(test)]
mod tests;
pub mod text;
pub mod translate;
mod trust;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use nucleus::rows as b;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use transport::{ClientMessage, ServerMessage};

use crate::bus::{
    Body, Envelope, FetchId, FieldId, MutationId, MutationOk, Receipt, RecordId, Request, Row,
    SubId, Value,
};
use crate::fields;
use rows::Interner;
use text::Waiter;
use translate::Dropped;

/// Record documents kept joined at once (the session allows 64); the least recently edited one
/// with nothing on its way is left first.
const MAX_DOCS: usize = 32;
/// When the Cell is asked again for the other sessions' cursors after it last listed some: just
/// past the 20 s after which it lets a cursor go (`engine::presence`). It forgets one only when
/// asked, and tells nobody; every cursor of a list was published before the list was made, so
/// one question this long after the newest list finds each of them gone or published again.
const CURSOR_RECHECK: std::time::Duration = std::time::Duration::from_millis(20_250);
/// Fetches running at once; the others wait their turn.
const FETCHES: usize = 8;

/// Where the adapter's messages go. Never blocks: a full queue keeps messages with the adapter,
/// first in line, until [`BusOut::pump`].
pub trait BusOut: Send {
    fn send(&mut self, env: Envelope);
    /// Moves messages that waited for room.
    fn pump(&mut self);
}

/// Content's own bus ring (`lince_content::bus::bus_ring`): a wire mailbox on Content's wake.
impl BusOut for lince_wire::Sender<Envelope> {
    fn send(&mut self, env: Envelope) {
        lince_wire::Sender::send(self, env);
    }
    fn pump(&mut self) {
        self.flush();
    }
}

/// A plain ring and a way to wake its consumer, for consumers other than Content (checks).
pub struct RingOut {
    tx: rtrb::Producer<Envelope>,
    spill: VecDeque<Envelope>,
    wake: Box<dyn Fn() + Send>,
}

impl std::fmt::Debug for RingOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RingOut")
            .field("waiting", &self.spill.len())
            .finish()
    }
}

impl RingOut {
    pub fn new(tx: rtrb::Producer<Envelope>, wake: Box<dyn Fn() + Send>) -> RingOut {
        RingOut {
            tx,
            spill: VecDeque::new(),
            wake,
        }
    }
}

impl BusOut for RingOut {
    fn send(&mut self, env: Envelope) {
        self.spill.push_back(env);
        self.pump();
    }

    fn pump(&mut self) {
        let mut moved = false;
        while let Some(env) = self.spill.pop_front() {
            match self.tx.push(env) {
                Ok(()) => moved = true,
                Err(rtrb::PushError::Full(env)) => {
                    self.spill.push_front(env);
                    break;
                }
            }
        }
        if moved {
            (self.wake)();
        }
    }
}

/// The consumer's acknowledgements (`BusEnds::acked`: once per applied snapshot or delta). The
/// adapter keeps the newest per subscription and sends it to the Cell, which holds a
/// subscription back while eight messages are unacknowledged (D7). Callable from any thread;
/// never blocks.
#[derive(Debug)]
pub struct Acks {
    tx: UnboundedSender<(SubId, u64)>,
}

impl Acks {
    pub fn set(&self, sub: SubId, rev: u64) {
        let _ = self.tx.send((sub, rev));
    }
}

/// What the adapter did, for the record of a run.
#[derive(Debug, Default)]
pub struct AdapterStats {
    /// Snapshots sent to Content, fallbacks included.
    pub snapshots: AtomicU64,
    /// Deltas sent as snapshots because rows entered the window without an insertion.
    pub fallback_snapshots: AtomicU64,
    pub deltas: AtomicU64,
    pub list_ops: AtomicU64,
    pub patches: AtomicU64,
    pub rows_sent: AtomicU64,
    /// Deltas that did not follow the revision held: answered with a resynchronisation.
    pub gaps: AtomicU64,
    pub acks_sent: AtomicU64,
    #[cfg(feature = "measure")]
    pub translate_ns_total: AtomicU64,
    #[cfg(feature = "measure")]
    pub translate_ns_max: AtomicU64,
    pub unknown_fields: AtomicU64,
    pub closed: AtomicU64,
    pub mutations: AtomicU64,
    /// Edits saved locally (the edit journal's flush returned), and the time to that answer
    /// (`--features measure`).
    pub journaled: AtomicU64,
    #[cfg(feature = "measure")]
    pub journal_ns_total: AtomicU64,
    #[cfg(feature = "measure")]
    pub journal_ns_max: AtomicU64,
    /// Edits applied, and the time from the request to the applied result (`--features measure`).
    pub applied: AtomicU64,
    #[cfg(feature = "measure")]
    pub apply_ns_total: AtomicU64,
    #[cfg(feature = "measure")]
    pub apply_ns_max: AtomicU64,
    pub edit_errors: AtomicU64,
    /// Text updates sent (one per document per flush), and Content's operations taken into them.
    pub text_updates: AtomicU64,
    pub text_ops: AtomicU64,
    /// Batches rebased over a change Content had not seen; remote operations sent to Content.
    pub text_rebases: AtomicU64,
    pub remote_text_ops: AtomicU64,
    /// Documents joined; replicas dropped after the Cell refused one of their updates.
    pub docs_joined: AtomicU64,
    pub replicas_dropped: AtomicU64,
    /// Lists of other sessions' marks sent to Content (one per text whose marks changed).
    pub cursor_lists: AtomicU64,
    /// Actions that are not field writes (Boards' typed actions).
    pub actions: AtomicU64,
    /// Fetches answered, the bytes they brought, and the ones refused.
    pub fetches: AtomicU64,
    pub fetched_bytes: AtomicU64,
    pub fetch_errors: AtomicU64,
}

#[cfg(feature = "measure")]
fn add_max(total: &AtomicU64, max: &AtomicU64, ns: u64) {
    total.fetch_add(ns, Ordering::Relaxed);
    max.fetch_max(ns, Ordering::Relaxed);
}

fn count(a: &AtomicU64, n: usize) {
    a.fetch_add(n as u64, Ordering::Relaxed);
}

fn lock(m: &Mutex<Interner>) -> MutexGuard<'_, Interner> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The saved Protein `reference` names by its slug or uid, as JSON, as the Cell's
/// `SubscribeSaved` loads it; `None` for a query that is a Protein's JSON (or empty).
async fn saved_protein(
    engine: &engine::Engine,
    reference: &str,
) -> Option<Result<Arc<str>, String>> {
    let reference = reference.trim();
    if reference.is_empty() || reference.starts_with('{') {
        return None;
    }
    Some(
        async {
            let record = store::records::resolve(&engine.store.pool, reference)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("no saved protein {reference}"))?;
            let ast =
                store::records::get_extension(&engine.store.pool, &record.uid, "lince.protein")
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("{reference} has no protein AST"))?;
            Ok(Arc::from(ast.to_string()))
        }
        .await,
    )
}

/// The program's end of the adapter.
#[derive(Debug, Clone)]
pub struct AdapterLink {
    pub requests: UnboundedSender<Request>,
    pub acks: Arc<Acks>,
    pub stats: Arc<AdapterStats>,
}

/// An edit sent to the Cell, by its change id.
struct Pending {
    #[cfg(feature = "measure")]
    sent: Instant,
    what: Waiting,
}

/// What an edit's answers become.
enum Waiting {
    /// A field write or a journaled action: Content's mutation receipts.
    Mutation {
        mutation: MutationId,
        warnings: Vec<Arc<str>>,
    },
    /// A document's update: the receipts of every write and text operation it carried.
    Text {
        record: RecordId,
        waiters: Vec<Waiter>,
    },
}

/// A fetch's answer.
type Fetched = (FetchId, Result<Arc<[u8]>, Arc<str>>);

/// A save's answer.
type Saved = (MutationId, crate::bus::SaveOutcome);

/// A board query's computed rows, for the result set of that epoch.
type Computed = (SubId, u64, Result<Vec<serde_json::Value>, String>);

struct Adapter {
    maps: spaces::map::Maps,
    simulations: spaces::simulation::Service,
    voice: fiote::Voice,
    media: media::Service,
    sharing: sync::Sessions,
    location_capture: Option<tokio::task::JoinHandle<()>>,
    entries: fiote::Entries,
    runtime: cell::CellRuntime,
    out: Box<dyn BusOut>,
    stats: Arc<AdapterStats>,
    /// Each subscription's replica of what was sent (the reference consumer): it checks the chain
    /// and names the Record of each patched row.
    subs: HashMap<SubId, b::Mirror>,
    /// Shared with the program, which binds cards to Records before their query answers.
    interner: Arc<Mutex<Interner>>,
    /// The newest value seen of each field (titles of dormant items, the base of text edits).
    seen: HashMap<(RecordId, FieldId), (u64, Value)>,
    /// The Record documents Content edits.
    docs: HashMap<RecordId, text::Doc>,
    /// Bumped per text request: when each document was last edited.
    clock: u64,
    /// When to ask the Cell again for the other sessions' cursors ([`CURSOR_RECHECK`]); `None`
    /// while no joined document has any.
    cursor_check: Option<Instant>,
    pending: HashMap<String, Pending>,
    acked: HashMap<SubId, u64>,
    /// Fetches on their way, to cancel; their answers arrive on the run loop's channel.
    fetches: HashMap<FetchId, tokio::task::AbortHandle>,
    fetched: UnboundedSender<Fetched>,
    fetching: Arc<tokio::sync::Semaphore>,
    /// Saves of whole files on their way; their answers arrive on the run loop's channel.
    saved: UnboundedSender<Saved>,
    /// Subscriptions whose results the adapter computes (`computed`: Boards' queries, Sand
    /// packages, the Records with an effect).
    computed: HashMap<SubId, computed::Sub>,
    computed_tx: UnboundedSender<Computed>,
    /// Content keeps field revisions when Fiote closes and reopens a thread.
    /// A fresh subscription must continue past the last result it displayed.
    computed_epoch: u64,
    /// Listening to the notice log while a board shows it; changes arrive on `notices_changed`.
    notices: Option<utils::diagnostics::Subscription>,
    notices_changed: UnboundedSender<()>,
    /// Long work with progress, a Stop and data at its end (`runs`, C-122).
    runs: runs::Runs,
    stamp: u64,
}

/// The journaled form of an edit of `field`; `None` for a title or a body, which are writes to the
/// Record's document (transport DECISIONS-BUS D6, text sessions).
fn mutation(
    field: FieldId,
    value: &Value,
) -> Result<Option<engine::record_change::Mutation>, Arc<str>> {
    use engine::record_change::{Mutation, WorkField};
    let text = |v: &Value| match v {
        Value::None => Ok(None),
        Value::Text(t) if t.trim().is_empty() => Ok(None),
        Value::Text(t) => Ok(Some(t.trim().to_string())),
        _ => Err(Arc::<str>::from("this field takes text")),
    };
    Ok(Some(match field {
        fields::HEAD | fields::BODY => return Ok(None),
        fields::QUANTITY => Mutation::Quantity {
            value: match value {
                Value::Int(i) => i.to_string(),
                Value::Float(f) if f.is_finite() => f.to_string(),
                Value::Text(t) => t.trim().replace('\u{2212}', "-"),
                _ => return Err(Arc::from("quantity takes a number")),
            },
        },
        fields::START_DATE | fields::DUE_DATE => Mutation::Work {
            field: if field == fields::START_DATE {
                WorkField::Start
            } else {
                WorkField::Due
            },
            value: match value {
                Value::Date(d) => serde_json::Value::String(rows::date(*d)),
                other => text(other)?.map_or(serde_json::Value::Null, serde_json::Value::String),
            },
        },
        fields::SLUG => Mutation::Slug {
            value: text(value)?,
        },
        f if Some(f) == fields::id("estimate_min") => Mutation::Work {
            field: WorkField::Estimate,
            value: match value {
                Value::None => serde_json::Value::Null,
                Value::Int(i) => serde_json::json!(i),
                Value::Float(x) if x.is_finite() => serde_json::json!(x),
                _ => return Err(Arc::from("Estimate must be a number")),
            },
        },
        _ => return Err(Arc::from("this field cannot be edited here yet")),
    }))
}

impl Adapter {
    fn emit(&mut self, body: Body) {
        self.stamp += 1;
        self.out.send(Envelope {
            stamp: self.stamp,
            body,
        });
    }

    fn receipt(&mut self, id: MutationId, result: Result<MutationOk, Arc<str>>) {
        self.emit(Body::Receipt(Receipt::Mutation { id, result }));
    }

    fn note(&mut self, record: RecordId, field: FieldId, rev: u64, value: &Value) {
        let e = self.seen.entry((record, field)).or_insert((0, Value::None));
        if rev >= e.0 {
            *e = (rev, value.clone());
        }
    }

    fn note_rows<'a>(&mut self, rows: impl IntoIterator<Item = &'a Row>) {
        for r in rows {
            for (f, v) in &r.values {
                self.note(r.record, *f, r.rev, v);
            }
        }
    }

    /// The time a translation that began at `t0` took, for the run record.
    #[cfg(feature = "measure")]
    fn timed(&self, t0: Instant) {
        add_max(
            &self.stats.translate_ns_total,
            &self.stats.translate_ns_max,
            t0.elapsed().as_nanos() as u64,
        );
    }

    fn sent(&self, body: &Body, dropped: Dropped) {
        let s = &self.stats;
        count(&s.unknown_fields, dropped.unknown_fields as usize);
        match body {
            Body::Snapshot(sn) => {
                count(&s.snapshots, 1);
                count(&s.rows_sent, sn.rows.len());
            }
            Body::Delta(d) => {
                count(&s.deltas, 1);
                count(&s.list_ops, d.list.len());
                count(&s.patches, d.patches.len());
                count(
                    &s.rows_sent,
                    d.list
                        .iter()
                        .filter(|op| matches!(op, crate::bus::ListOp::Insert { row: Some(_), .. }))
                        .count(),
                );
            }
            _ => {}
        }
    }

    fn row_snapshot(&mut self, id: &str, snapshot: &b::Snapshot) {
        let Ok(sub) = id.parse::<SubId>() else { return };
        let Some(mirror) = self.subs.get_mut(&sub) else {
            return;
        };
        mirror.apply_snapshot(snapshot);
        let groups = snapshot.groups.is_some().then(|| translate::groups(mirror));
        #[cfg(feature = "measure")]
        let t0 = Instant::now();
        let mut dropped = Dropped::default();
        let sn = translate::snapshot(sub, snapshot, &mut lock(&self.interner), &mut dropped);
        self.note_rows(sn.rows.iter());
        let body = Body::Snapshot(Box::new(sn));
        #[cfg(feature = "measure")]
        self.timed(t0);
        self.sent(&body, dropped);
        self.emit(body);
        if let Some(groups) = groups {
            self.emit(Body::Groups {
                sub,
                groups: Arc::new(groups),
            });
        }
    }

    /// Applies a delta; returns the subscription when it does not follow what is held (a gap).
    fn row_delta(&mut self, id: &str, delta: &b::Delta) -> Option<SubId> {
        let sub = id.parse::<SubId>().ok()?;
        let mirror = self.subs.get_mut(&sub)?;
        if mirror.apply_delta(delta).is_err() {
            return Some(sub);
        }
        let groups = delta.groups.is_some().then(|| translate::groups(mirror));
        #[cfg(feature = "measure")]
        let t0 = Instant::now();
        let mut dropped = Dropped::default();
        let body = {
            let mut interner = lock(&self.interner);
            match translate::delta(sub, delta, mirror, &mut interner, &mut dropped) {
                Some(d) => Body::Delta(Box::new(d)),
                None => {
                    count(&self.stats.fallback_snapshots, 1);
                    Body::Snapshot(Box::new(translate::from_mirror(
                        sub,
                        mirror,
                        &mut interner,
                        &mut dropped,
                    )))
                }
            }
        };
        match &body {
            Body::Snapshot(sn) => self.note_rows(sn.rows.iter()),
            Body::Delta(d) => {
                let inserted: Vec<Row> = d
                    .list
                    .iter()
                    .filter_map(|op| match op {
                        crate::bus::ListOp::Insert { row: Some(r), .. } => Some((**r).clone()),
                        _ => None,
                    })
                    .collect();
                self.note_rows(inserted.iter());
                for p in &d.patches {
                    self.note(p.record, p.field, p.rev, &p.value);
                }
            }
            _ => {}
        }
        #[cfg(feature = "measure")]
        self.timed(t0);
        self.sent(&body, dropped);
        self.emit(body);
        if let Some(groups) = groups {
            self.emit(Body::Groups {
                sub,
                groups: Arc::new(groups),
            });
        }
        None
    }

    /// Messages from the session, in order. A gap asks for a fresh snapshot; its answer joins the
    /// queue.
    async fn server(&mut self, session: &mut transport::Session, first: Vec<ServerMessage>) {
        let mut queue: VecDeque<ServerMessage> = first.into();
        while let Some(msg) = queue.pop_front() {
            match msg {
                ServerMessage::RowSnapshot { id, snapshot } => self.row_snapshot(&id, &snapshot),
                ServerMessage::RowDelta { id, delta } => {
                    if let Some(sub) = self.row_delta(&id, &delta) {
                        count(&self.stats.gaps, 1);
                        queue.extend(
                            session
                                .handle(ClientMessage::Resync {
                                    id: sub.to_string(),
                                })
                                .await,
                        );
                    }
                }
                ServerMessage::Journaled { id } => {
                    let Some(p) = self.pending.get(&id) else {
                        continue;
                    };
                    count(&self.stats.journaled, 1);
                    #[cfg(feature = "measure")]
                    add_max(
                        &self.stats.journal_ns_total,
                        &self.stats.journal_ns_max,
                        p.sent.elapsed().as_nanos() as u64,
                    );
                    let receipts: Vec<Receipt> = match &p.what {
                        Waiting::Mutation { mutation, .. } => {
                            vec![Receipt::MutationJournaled { id: *mutation }]
                        }
                        Waiting::Text { waiters, .. } => waiters
                            .iter()
                            .map(|w| match w {
                                Waiter::Session {
                                    record,
                                    field,
                                    through,
                                } => Receipt::Journaled {
                                    record: *record,
                                    field: *field,
                                    through: *through,
                                },
                                Waiter::Mutation { id, .. } => {
                                    Receipt::MutationJournaled { id: *id }
                                }
                            })
                            .collect(),
                    };
                    for r in receipts {
                        self.emit(Body::Receipt(r));
                    }
                }
                ServerMessage::ActionOk { id, warnings, .. } => {
                    let Some(p) = self.pending.remove(&id) else {
                        continue;
                    };
                    count(&self.stats.applied, 1);
                    #[cfg(feature = "measure")]
                    add_max(
                        &self.stats.apply_ns_total,
                        &self.stats.apply_ns_max,
                        p.sent.elapsed().as_nanos() as u64,
                    );
                    let warnings: Vec<Arc<str>> = warnings.into_iter().map(Arc::from).collect();
                    match p.what {
                        Waiting::Mutation {
                            mutation,
                            warnings: mut all,
                        } => {
                            all.extend(warnings);
                            self.receipt(
                                mutation,
                                Ok(MutationOk {
                                    record_rev: 0,
                                    warnings: all,
                                    created: None,
                                }),
                            );
                        }
                        Waiting::Text { record, waiters } => {
                            if let Some(doc) = self.docs.get_mut(&record) {
                                doc.in_flight = doc.in_flight.saturating_sub(1);
                            }
                            for w in waiters {
                                match w {
                                    Waiter::Session {
                                        record,
                                        field,
                                        through,
                                    } => self.emit(Body::Receipt(Receipt::Synced {
                                        record,
                                        field,
                                        through,
                                    })),
                                    Waiter::Mutation {
                                        id,
                                        warnings: mut all,
                                    } => {
                                        all.extend(warnings.iter().cloned());
                                        self.receipt(
                                            id,
                                            Ok(MutationOk {
                                                record_rev: 0,
                                                warnings: all,
                                                created: None,
                                            }),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                ServerMessage::Error { id, message, code } => {
                    if let Some(p) = self.pending.remove(&id) {
                        count(&self.stats.edit_errors, 1);
                        match p.what {
                            Waiting::Mutation { mutation, .. } => {
                                self.receipt(mutation, Err(Arc::from(message)))
                            }
                            Waiting::Text { record, waiters } => {
                                self.text_refused(
                                    session,
                                    record,
                                    waiters,
                                    &message,
                                    code.as_deref(),
                                )
                                .await
                            }
                        }
                    } else if let Some(record) =
                        self.docs.values().find(|d| *d.uid == *id).map(|d| d.record)
                    {
                        self.drop_doc(record);
                    } else if let Ok(sub) = id.parse::<SubId>()
                        && self.subs.remove(&sub).is_some()
                    {
                        count(&self.stats.closed, 1);
                        self.emit(Body::Closed {
                            sub,
                            reason: Arc::from(message),
                        });
                    }
                }
                ServerMessage::CollabChange {
                    record_uid,
                    update_base64,
                    ..
                } => self.text_changed(&record_uid, &update_base64),
                ServerMessage::CollabCursors {
                    record_uid,
                    cursors,
                } => self.cursors_listed(&record_uid, cursors),
                _ => {}
            }
        }
    }

    /// Content's acknowledgements: the newest per subscription goes to the Cell, whose answer may
    /// be one catch-up delta (D7).
    async fn acknowledge(
        &mut self,
        session: &mut transport::Session,
        first: (SubId, u64),
        acks: &mut UnboundedReceiver<(SubId, u64)>,
    ) {
        let mut newest: HashMap<SubId, u64> = HashMap::from([first]);
        while let Ok((sub, rev)) = acks.try_recv() {
            let e = newest.entry(sub).or_insert(0);
            *e = (*e).max(rev);
        }
        for (sub, rev) in newest {
            if self.computed_ack(sub, rev) {
                continue;
            }
            if !self.subs.contains_key(&sub) || self.acked.get(&sub).is_some_and(|a| *a >= rev) {
                continue;
            }
            self.acked.insert(sub, rev);
            count(&self.stats.acks_sent, 1);
            let replies = session
                .handle(ClientMessage::Acknowledge {
                    id: sub.to_string(),
                    revision: rev,
                })
                .await;
            self.server(session, replies).await;
        }
    }

    async fn request(&mut self, session: &mut transport::Session, req: Request) {
        match req {
            Request::Subscribe { sub, query, demand } => {
                if effects::parse(&query) {
                    self.computed_subscribe(sub, Arc::new(effects::Effects), &demand);
                    return;
                }
                if let Some(namespace) = opening::parse(&query) {
                    self.computed_subscribe(sub, Arc::new(opening::Opening(namespace)), &demand);
                    return;
                }
                if let Some(board) = lince_boards::queries::parse(&query) {
                    self.boards_subscribe(sub, board, &demand);
                    return;
                }
                if let Some(q) = lince_insight::queries::parse(&query) {
                    self.insight_subscribe(sub, q, &demand);
                    return;
                }
                if let Some(q) = lince_life::queries::parse(&query) {
                    self.computed_subscribe(sub, Arc::new(life::Computed(q)), &demand);
                    return;
                }
                if let Some(filter) = kanban::Filter::parse(&query) {
                    match filter {
                        Ok(filter) => self.computed_subscribe(sub, Arc::new(filter), &demand),
                        Err(reason) => self.emit(Body::Closed {
                            sub,
                            reason: reason.into(),
                        }),
                    }
                    return;
                }
                if let Some(q) = spaces::shader::query(&query, |id| {
                    lock(&self.interner).uid(id).map(|u| u.to_string())
                }) {
                    self.computed_subscribe(sub, q, &demand);
                    return;
                }
                if let Some(packages) = packages::parse(&query) {
                    match packages {
                        Ok(query) => self.packages_subscribe(sub, query, &demand),
                        Err(e) => {
                            count(&self.stats.closed, 1);
                            self.emit(Body::Closed {
                                sub,
                                reason: Arc::from(format!("the query could not be read: {e}")),
                            });
                        }
                    }
                    return;
                }
                let query = match lince_records::queries::parse(&query) {
                    Some(q) => match self.records_subscribe(sub, q, &demand) {
                        Some(watched) => watched,
                        None => return,
                    },
                    None => query,
                };
                let query = files::catalogue(&query).unwrap_or(query);
                let query = if &*query == lince_components::todo::FOCUS_QUEUE {
                    serde_json::to_string(&protein::focus_queue("before")).map_or(query, Into::into)
                } else {
                    query
                };
                let query = match saved_protein(&self.runtime.engine, &query).await {
                    Some(Ok(saved)) => saved,
                    Some(Err(reason)) => {
                        count(&self.stats.closed, 1);
                        self.emit(Body::Closed {
                            sub,
                            reason: reason.into(),
                        });
                        return;
                    }
                    None => query,
                };
                let (protein, arrange) = match translate::split_arrange(&query) {
                    Ok(p) => p,
                    Err(e) => {
                        count(&self.stats.closed, 1);
                        self.emit(Body::Closed {
                            sub,
                            reason: Arc::from(format!("the query could not be read: {e}")),
                        });
                        return;
                    }
                };
                self.subs.insert(sub, b::Mirror::new());
                self.acked.remove(&sub);
                let replies = session
                    .handle(ClientMessage::Watch {
                        id: sub.to_string(),
                        protein,
                        demand: translate::demand(&demand),
                        arrange,
                    })
                    .await;
                self.server(session, replies).await;
            }
            Request::SetDemand { sub, demand } => {
                if self.computed_demand(sub, &demand) {
                } else if self.subs.contains_key(&sub) {
                    let replies = session
                        .handle(ClientMessage::Demand {
                            id: sub.to_string(),
                            demand: translate::demand(&demand),
                        })
                        .await;
                    self.server(session, replies).await;
                }
            }
            Request::Unsubscribe { sub } => {
                self.acked.remove(&sub);
                if self.computed_unsubscribe(sub) {
                } else if self.subs.remove(&sub).is_some() {
                    let _ = session
                        .handle(ClientMessage::Unsubscribe {
                            id: sub.to_string(),
                        })
                        .await;
                }
            }
            Request::Resync { sub } => {
                if self.computed_resync(sub) {
                } else if self.subs.contains_key(&sub) {
                    let replies = session
                        .handle(ClientMessage::Resync {
                            id: sub.to_string(),
                        })
                        .await;
                    self.server(session, replies).await;
                }
            }
            Request::Mutate {
                id,
                record,
                field,
                value,
                base_rev: _,
            } => {
                count(&self.stats.mutations, 1);
                if records::writes(field) {
                    self.records_write(id, record, value).await;
                } else if boards::writes(field) {
                    self.boards_write(session, id, record, field, value).await;
                } else {
                    self.edit(session, id, record, field, value, Vec::new())
                        .await;
                }
            }
            Request::TextOps {
                record,
                field,
                from: _,
                ops,
            } => self.text_ops(session, record, field, &ops).await,
            Request::Change {
                id,
                record,
                quantity,
                assert,
                retract,
                assign,
                unassign,
                base_rev: _,
                planar,
            } => {
                count(&self.stats.mutations, 1);
                self.area_change(
                    session, id, record, quantity, &assert, &retract, &assign, &unassign, planar,
                )
                .await;
            }
            Request::Create { id, values } => {
                count(&self.stats.mutations, 1);
                let result = self.create(values).await;
                self.receipt(id, result);
            }
            Request::Delete { id, record } => {
                count(&self.stats.mutations, 1);
                let uid = lock(&self.interner).uid(record).map(|u| u.to_string());
                let result = match uid {
                    Some(target) if boards::deletes(&target) => self.boards_delete(&target).await,
                    Some(target) => {
                        self.act(engine::actions::Action::DeleteRecord { target })
                            .await
                    }
                    None => Err(Arc::from("unknown Record")),
                };
                self.receipt(id, result);
            }
            Request::Summaries { records, watch: _ } => {
                for record in records.iter() {
                    if let Some((rev, Value::Text(title))) = self.seen.get(&(*record, fields::HEAD))
                    {
                        let (title, rev) = (Arc::clone(title), *rev);
                        self.emit(Body::Summary {
                            record: *record,
                            title,
                            rev,
                        });
                    }
                }
            }
            Request::Action { id, record, action } => {
                count(&self.stats.actions, 1);
                if let Some(mapped) = actions::parse(&action) {
                    let result = match mapped {
                        Ok(actions::Mapped::Engine(action)) => self.act(action).await,
                        Ok(actions::Mapped::ReceivePackage { package }) => {
                            match self.package_place(package) {
                                Some((Some(organ), identity)) => {
                                    let request =
                                        nucleus::sand_package::Command::Receive { organ, identity };
                                    self.act(engine::actions::Action::SandPackage { request })
                                        .await
                                }
                                Some((None, _)) => Err(Arc::from(
                                    "this package is already in this Organ's library",
                                )),
                                None => Err(Arc::from("unknown package: list the catalogue first")),
                            }
                        }
                        Ok(actions::Mapped::SavePackage {
                            kind,
                            licenses,
                            credits,
                        }) => match record
                            .and_then(|r| lock(&self.interner).uid(r).map(|u| u.to_string()))
                        {
                            Some(record) => {
                                let request = nucleus::sand_package::Command::Save {
                                    record,
                                    kind,
                                    licenses,
                                    credits,
                                };
                                self.act(engine::actions::Action::SandPackage { request })
                                    .await
                            }
                            None => Err(Arc::from("Select a saved local component first")),
                        },
                        Ok(actions::Mapped::SaveEffect(save)) => {
                            self.effect_save(record, save).await
                        }
                        Ok(actions::Mapped::SaveOpening(save)) => {
                            self.opening_save(record, save).await
                        }
                        Err(refusal) => Err(Arc::from(refusal)),
                    };
                    self.receipt(id, result);
                    return;
                }
                if let Some(a) = lince_insight::actions::InsightAction::parse(&action) {
                    self.insight_action(id, a).await;
                    return;
                }
                if let Some(a) = lince_life::actions::LifeAction::parse(&action) {
                    let uid =
                        record.and_then(|r| lock(&self.interner).uid(r).map(|u| u.to_string()));
                    match (life::engine_action(&a, uid), life::mutation(&a), record) {
                        (Some(Ok(act)), _, _) => {
                            let result = self.act(act).await;
                            self.receipt(id, result);
                        }
                        (Some(Err(why)), _, _) => self.receipt(id, Err(Arc::from(why))),
                        (None, Some(m), Some(r)) => {
                            self.journal(session, id, r, m, Vec::new()).await
                        }
                        (None, _, _) => {
                            self.receipt(id, Err(Arc::from("a work timer change needs its Record")))
                        }
                    }
                    return;
                }
                if let Some(action) = lince_records::actions::RecordAction::parse(&action) {
                    self.records_action(session, id, action).await;
                    return;
                }
                match lince_boards::outbox::Action::parse(&action) {
                    Some(action) => self.boards_action(session, id, action).await,
                    None => self.receipt(
                        id,
                        Err(Arc::from("this action is not one the Program knows")),
                    ),
                }
            }
            Request::Run { id, record, spec } => {
                if !self.sync_run(id, &spec)
                    && !self.media_run(id, &spec)
                    && !self.remote_shader_run(id, &spec)
                    && !self.shader_reference(id, &spec)
                    && !self.numeric_run(id, record, &spec)
                    && !self.simulation_run(id, &spec)
                    && !self.map_run(id, &spec)
                    && !self.fiote_run(id, &spec)
                    && !self.configuration_run(id, &spec)
                    && !self.laboratory_run(id, &spec)
                    && !self.reconcile_run(id, &spec)
                    && !self.files_run(id, record, &spec)
                {
                    self.run_start(id, record, &spec);
                }
            }
            Request::Stop { id } => {
                if let Some(partial) = self.runs.stop(id) {
                    self.emit(Body::Receipt(Receipt::Stopped { id, partial }));
                }
            }
            Request::Fetch {
                id,
                source,
                max_bytes,
            } => match boards::attachment(&source) {
                Some(attachment) => self.boards_fetch(id, attachment, max_bytes),
                None if self.files_fetch(id, &source) => {}
                None => self.fetch(id, source, max_bytes),
            },
            Request::SaveFile {
                id,
                target,
                bytes,
                expect,
            } => self.save_file(id, target, bytes, expect),
            Request::CancelFetch { id } => {
                if let Some(task) = self.fetches.remove(&id) {
                    task.abort();
                }
            }
            _ => {}
        }
    }

    async fn act(&mut self, action: engine::actions::Action) -> Result<MutationOk, Arc<str>> {
        match self.runtime.engine.act(action, None).await {
            Ok(outcome) => {
                let created = outcome
                    .created
                    .as_deref()
                    .map(|uid| lock(&self.interner).id(uid));
                Ok(MutationOk {
                    record_rev: 0,
                    warnings: outcome.warnings.into_iter().map(Arc::from).collect(),
                    created,
                })
            }
            Err(e) => Err(Arc::from(e.to_string())),
        }
    }

    /// An edit of one field, journaled through the Cell's edit journal: the session answers
    /// "saved locally" at once and the applied result later, both Content's receipts. A title or a
    /// body is a write to the Record's document, sent with the document's next update.
    async fn edit(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        record: RecordId,
        field: FieldId,
        value: Value,
        warnings: Vec<Arc<str>>,
    ) {
        match mutation(field, &value) {
            Ok(Some(mutation)) => self.journal(session, id, record, mutation, warnings).await,
            Ok(None) => {
                self.text_set(session, id, record, field, &value, warnings)
                    .await
            }
            Err(e) => self.receipt(id, Err(e)),
        }
    }

    /// Sends a record change through the edit journal; its answers become `id`'s receipts.
    async fn journal(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        record: RecordId,
        mutation: engine::record_change::Mutation,
        warnings: Vec<Arc<str>>,
    ) {
        let Some(uid) = lock(&self.interner).uid(record).map(|u| u.to_string()) else {
            self.receipt(id, Err(Arc::from("unknown Record")));
            return;
        };
        let request = engine::record_change::Request {
            id: nucleus::new_uid("op"),
            record_uid: uid,
            mutation,
        };
        self.pending.insert(
            request.id.clone(),
            Pending {
                #[cfg(feature = "measure")]
                sent: Instant::now(),
                what: Waiting::Mutation {
                    mutation: id,
                    warnings,
                },
            },
        );
        let replies = session.handle(ClientMessage::Edit { request }).await;
        self.server(session, replies).await;
    }

    /// A new Record from field values (head, body, quantity; the rest is the backend's default).
    async fn create(&mut self, values: Vec<(u32, Value)>) -> Result<MutationOk, Arc<str>> {
        let text = |v: &Value| match v {
            Value::Text(t) => t.to_string(),
            other => other.display().to_string(),
        };
        let mut head = String::new();
        let mut body = String::new();
        let mut quantity = 0.0;
        let mut tags = Vec::new();
        for (field, value) in &values {
            match (*field, value) {
                (fields::HEAD, v) => head = text(v),
                (fields::BODY, v) => body = text(v),
                (fields::QUANTITY, Value::Int(i)) => quantity = *i as f64,
                (fields::QUANTITY, Value::Float(f)) => quantity = *f,
                (fields::CONCEPT, Value::Text(t)) if !t.trim().is_empty() => {
                    tags.push(t.trim().to_string())
                }
                _ => {}
            }
        }
        if !tags.is_empty() {
            let known: std::collections::HashSet<String> =
                match serde_json::from_value::<protein::Protein>(
                    serde_json::json!({ "source": "concept" }),
                ) {
                    Ok(q) => protein::execute(&self.runtime.engine.store, &q)
                        .await
                        .map(|rows| {
                            rows.iter()
                                .filter_map(|r| r.get("name")?.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    Err(_) => Default::default(),
                };
            for name in tags.iter().filter(|t| !known.contains(*t)) {
                let _ = self
                    .act(engine::actions::Action::CreateConcept {
                        lingua: "g_local".into(),
                        name: name.clone(),
                        parents: Vec::new(),
                    })
                    .await;
            }
            return self
                .act(engine::actions::Action::CreateRecordWithTags {
                    head,
                    body,
                    quantity,
                    tags,
                })
                .await;
        }
        self.act(engine::actions::Action::CreateRecord {
            slug: None,
            kind: nucleus::RecordKind::Plain,
            head,
            body,
            quantity,
        })
        .await
    }

    /// The document of `record`, joined when it is not (or no longer) held.
    async fn ensure_doc(
        &mut self,
        session: &mut transport::Session,
        record: RecordId,
    ) -> Result<(), Arc<str>> {
        if self.docs.get(&record).is_some_and(|d| d.replica.is_some()) {
            return Ok(());
        }
        let Some(uid) = lock(&self.interner).uid(record).cloned() else {
            return Err(Arc::from("unknown Record"));
        };
        self.leave_idle(session).await;
        let replies = session
            .handle(ClientMessage::CollabJoin {
                id: format!("join {uid}"),
                record_uid: uid.to_string(),
            })
            .await;
        for reply in replies {
            match reply {
                ServerMessage::CollabState {
                    snapshot_base64, ..
                } => {
                    let replica =
                        transport::text_replica::TextReplica::from_snapshot(&snapshot_base64)
                            .map_err(Arc::<str>::from)?;
                    count(&self.stats.docs_joined, 1);
                    match self.docs.get_mut(&record) {
                        Some(doc) => doc.replica = Some(replica),
                        None => {
                            self.docs
                                .insert(record, text::Doc::new(record, uid, replica));
                        }
                    }
                    return Ok(());
                }
                ServerMessage::Error { message, .. } => return Err(Arc::from(message)),
                _ => {}
            }
        }
        Err(Arc::from("the Record's text could not be opened"))
    }

    /// Leaves the least recently edited documents with nothing on their way, so that fewer than
    /// [`MAX_DOCS`] stay joined.
    async fn leave_idle(&mut self, session: &mut transport::Session) {
        while self.docs.len() >= MAX_DOCS {
            let idle = self
                .docs
                .values()
                .filter(|d| {
                    d.in_flight == 0
                        && d.waiting.is_empty()
                        && !d.replica.as_ref().is_some_and(|r| r.has_changes())
                })
                .min_by_key(|d| d.used)
                .map(|d| (d.record, Arc::clone(&d.uid)));
            let Some((record, uid)) = idle else { return };
            self.drop_doc(record);
            let _ = session
                .handle(ClientMessage::CollabLeave {
                    record_uid: uid.to_string(),
                })
                .await;
        }
    }

    /// A whole-field write of a title or a body: the smallest splice of the document, sent with
    /// its next update.
    async fn text_set(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        record: RecordId,
        field: FieldId,
        value: &Value,
        warnings: Vec<Arc<str>>,
    ) {
        let text = match value {
            Value::Text(t) => t.to_string(),
            Value::None => String::new(),
            _ => return self.receipt(id, Err(Arc::from("this field takes text"))),
        };
        let Some(tf) = text::text_field(field) else {
            return self.receipt(id, Err(Arc::from("this field is not text")));
        };
        if let Err(e) = self.ensure_doc(session, record).await {
            return self.receipt(id, Err(e));
        }
        self.clock += 1;
        let clock = self.clock;
        let Some(doc) = self.docs.get_mut(&record) else {
            return;
        };
        doc.used = clock;
        let result = match doc.replica.as_mut() {
            Some(replica) => text::set_text(replica, tf, &text),
            None => Err("the Record's text is not open".to_string()),
        };
        match result {
            Ok(()) => doc.wait(Waiter::Mutation { id, warnings }),
            Err(e) => self.receipt(id, Err(Arc::from(e))),
        }
        self.remark(record);
    }

    /// Text operations of one field (Content's byte splices, C-12): applied to the Record's
    /// document and sent with its next update, whose answers become their receipts.
    async fn text_ops(
        &mut self,
        session: &mut transport::Session,
        record: RecordId,
        field: FieldId,
        ops: &[lince_content::text::session::TextOp],
    ) {
        let Some(last) = ops.last().map(|o| o.seq) else {
            return;
        };
        let Some(tf) = text::text_field(field) else {
            self.fail_session(
                record,
                field,
                last,
                "This field does not accept text operations.",
            );
            return;
        };
        if let Err(e) = self.ensure_doc(session, record).await {
            self.fail_session(record, field, last, &e);
            return;
        }
        self.clock += 1;
        let clock = self.clock;
        let seen = match self.seen.get(&(record, field)) {
            Some((_, Value::Text(t))) => Some(t.to_string()),
            Some((_, other)) => Some(other.display().to_string()),
            None => None,
        };
        let Some(doc) = self.docs.get_mut(&record) else {
            return;
        };
        doc.used = clock;
        let applied = doc.applied.get(&field).copied().unwrap_or(0);
        let fresh: Vec<_> = ops.iter().filter(|o| o.seq > applied).cloned().collect();
        let base = doc.base(field, seen.as_deref());
        let Some(replica) = doc.replica.as_mut() else {
            return;
        };
        match text::apply_ops(replica, tf, &base, &fresh) {
            Ok(remote) => {
                doc.held.insert(field, replica.text(tf));
                doc.applied.insert(field, last);
                doc.wait(Waiter::Session {
                    record,
                    field,
                    through: last,
                });
                count(&self.stats.text_ops, fresh.len());
                if !remote.is_empty() {
                    count(&self.stats.text_rebases, 1);
                    self.send_remote(record, vec![(field, remote)]);
                }
            }
            Err(e) => {
                doc.replica = None;
                count(&self.stats.replicas_dropped, 1);
                self.fail_session(record, field, last, &e);
            }
        }
        self.remark(record);
    }

    /// Sends each document's changes as one journaled update: what Content wrote since the last
    /// flush, in one `Mutation::Text`.
    async fn flush_texts(&mut self, session: &mut transport::Session) {
        let dirty: Vec<RecordId> = self
            .docs
            .values()
            .filter(|d| !d.waiting.is_empty())
            .map(|d| d.record)
            .collect();
        for record in dirty {
            let Some(doc) = self.docs.get_mut(&record) else {
                continue;
            };
            let waiters = std::mem::take(&mut doc.waiting);
            let update = match doc.replica.as_mut().map(|r| r.take_update()) {
                Some(Ok(Some(update))) => update,
                Some(Ok(None)) => {
                    self.settle(waiters);
                    continue;
                }
                Some(Err(e)) => {
                    eprintln!("lince-interface: Record {record}'s text could not be sent: {e}");
                    doc.replica = None;
                    count(&self.stats.replicas_dropped, 1);
                    self.text_failed(waiters, &e);
                    self.remark(record);
                    continue;
                }
                None => {
                    self.text_failed(waiters, "the Record's text is not open");
                    continue;
                }
            };
            doc.in_flight += 1;
            let request = engine::record_change::Request {
                id: nucleus::new_uid("op"),
                record_uid: doc.uid.to_string(),
                mutation: engine::record_change::Mutation::Text {
                    update_base64: update,
                },
            };
            count(&self.stats.text_updates, 1);
            self.pending.insert(
                request.id.clone(),
                Pending {
                    #[cfg(feature = "measure")]
                    sent: Instant::now(),
                    what: Waiting::Text { record, waiters },
                },
            );
            let replies = session.handle(ClientMessage::Edit { request }).await;
            self.server(session, replies).await;
        }
    }

    /// Waiters whose writes changed nothing: saved as they are.
    fn settle(&mut self, waiters: Vec<Waiter>) {
        for w in waiters {
            match w {
                Waiter::Session {
                    record,
                    field,
                    through,
                } => {
                    self.emit(Body::Receipt(Receipt::Journaled {
                        record,
                        field,
                        through,
                    }));
                    self.emit(Body::Receipt(Receipt::Synced {
                        record,
                        field,
                        through,
                    }));
                }
                Waiter::Mutation { id, warnings } => self.receipt(
                    id,
                    Ok(MutationOk {
                        record_rev: 0,
                        warnings,
                        created: None,
                    }),
                ),
            }
        }
    }

    fn fail_session(&mut self, record: RecordId, field: FieldId, through: u64, reason: &str) {
        self.emit(Body::Receipt(Receipt::TextFailed {
            record,
            field,
            through,
            reason: Arc::from(reason),
        }));
    }

    /// Report the failure to every field whose write was in the batch.
    fn text_failed(&mut self, waiters: Vec<Waiter>, message: &str) {
        for w in waiters {
            match w {
                Waiter::Mutation { id, .. } => self.receipt(id, Err(Arc::from(message))),
                Waiter::Session {
                    record,
                    field,
                    through,
                } => self.fail_session(record, field, through, message),
            }
        }
    }

    /// The Cell refused a document's update. The replica holds what was refused, so the document
    /// is joined again and Content is shown the Cell's text. An update kept for when the Cell
    /// starts again is not refused.
    async fn text_refused(
        &mut self,
        session: &mut transport::Session,
        record: RecordId,
        waiters: Vec<Waiter>,
        message: &str,
        code: Option<&str>,
    ) {
        if let Some(doc) = self.docs.get_mut(&record) {
            doc.in_flight = doc.in_flight.saturating_sub(1);
        }
        if code == Some("edit_deferred") {
            for waiter in waiters {
                if let Waiter::Mutation { id, .. } = waiter {
                    self.receipt(id, Err(Arc::from(message)));
                }
            }
            return;
        }
        self.text_failed(waiters, message);
        eprintln!("lince-interface: an edit of Record {record}'s text was refused: {message}");
        self.rejoin(session, record).await;
    }

    /// Joins a document again and shows Content the Cell's text of the fields it edits.
    async fn rejoin(&mut self, session: &mut transport::Session, record: RecordId) {
        let Some(doc) = self.docs.get_mut(&record) else {
            return;
        };
        if doc.replica.take().is_some() {
            count(&self.stats.replicas_dropped, 1);
        }
        let uid = Arc::clone(&doc.uid);
        let _ = session
            .handle(ClientMessage::CollabLeave {
                record_uid: uid.to_string(),
            })
            .await;
        match self.ensure_doc(session, record).await {
            Ok(()) => {
                let changes = self
                    .docs
                    .get_mut(&record)
                    .map(text::Doc::follow)
                    .unwrap_or_default();
                self.send_remote(record, changes);
                self.remark(record);
            }
            Err(e) => {
                eprintln!("lince-interface: Record {record}'s text could not be opened again: {e}");
                self.drop_doc(record);
            }
        }
    }

    /// A change of a joined document from the Cell: merged, and shown to Content where it edits.
    fn text_changed(&mut self, uid: &str, update: &str) {
        let Some(doc) = self.docs.values_mut().find(|d| &*d.uid == uid) else {
            return;
        };
        let record = doc.record;
        match doc.merge(update) {
            Ok(changes) => self.send_remote(record, changes),
            Err(e) => {
                eprintln!(
                    "lince-interface: a change of Record {record}'s text could not be merged: {e}"
                );
                doc.replica = None;
                count(&self.stats.replicas_dropped, 1);
            }
        }
        self.remark(record);
    }

    /// The Cell's list of the other sessions' cursors in a joined Record
    /// (`ServerMessage::CollabCursors`: the whole list, whenever it changed).
    fn cursors_listed(&mut self, uid: &str, cursors: Vec<transport::protocol::CollabCursor>) {
        let Some(doc) = self.docs.values_mut().find(|d| &*d.uid == uid) else {
            return;
        };
        let record = doc.record;
        doc.cursors = cursors;
        if !doc.cursors.is_empty() {
            self.cursor_check = Some(Instant::now() + CURSOR_RECHECK);
        }
        self.remark(record);
    }

    /// Gives Content the marks of the Record's texts that are no longer what it was given
    /// (`text::Doc::remark`).
    fn remark(&mut self, record: RecordId) {
        let changed = self
            .docs
            .get_mut(&record)
            .map(text::Doc::remark)
            .unwrap_or_default();
        for (field, cursors) in changed {
            count(&self.stats.cursor_lists, 1);
            self.emit(Body::RemoteCursors {
                record,
                field,
                cursors,
            });
        }
    }

    /// Stops holding a Record's document; the marks Content was given of its texts go with it.
    fn drop_doc(&mut self, record: RecordId) {
        let Some(doc) = self.docs.remove(&record) else {
            return;
        };
        for field in doc.marked.into_keys() {
            count(&self.stats.cursor_lists, 1);
            self.emit(Body::RemoteCursors {
                record,
                field,
                cursors: Arc::from([]),
            });
        }
    }

    /// [`CURSOR_RECHECK`] came: the Cell is asked for the cursors again, as on a presence event.
    /// While some remain, it is asked again as long after.
    async fn recheck_cursors(&mut self, session: &mut transport::Session) {
        self.cursor_check = None;
        let msgs = session.on_sync_event(transport::SyncEvent::Presence).await;
        self.server(session, msgs).await;
        if self.cursor_check.is_none() && self.docs.values().any(|d| !d.cursors.is_empty()) {
            self.cursor_check = Some(Instant::now() + CURSOR_RECHECK);
        }
    }

    fn send_remote(
        &mut self,
        record: RecordId,
        changes: Vec<(FieldId, Vec<crate::bus::RemoteOp>)>,
    ) {
        for (field, ops) in changes {
            count(&self.stats.remote_text_ops, ops.len());
            self.emit(Body::TextOps {
                record,
                field,
                ops: Arc::from(ops),
            });
        }
    }

    /// A subscription to Sand packages (`packages`): computed and fed like a board's.
    fn packages_subscribe(
        &mut self,
        sub: SubId,
        query: packages::Query,
        demand: &crate::bus::SubDemand,
    ) {
        let resolved = match query {
            packages::Query::List { organ, offset } => {
                Some(packages::Resolved::List { organ, offset })
            }
            packages::Query::Inspect { package } => self
                .package_place(package)
                .map(|(organ, identity)| packages::Resolved::Inspect { organ, identity }),
        };
        let Some(resolved) = resolved else {
            count(&self.stats.closed, 1);
            self.emit(Body::Closed {
                sub,
                reason: Arc::from("unknown package: list the catalogue first"),
            });
            return;
        };
        self.computed_subscribe(sub, Arc::new(resolved), demand);
    }

    /// Where a package row was listed and its identity, from the row's id.
    fn package_place(
        &self,
        package: RecordId,
    ) -> Option<(Option<String>, nucleus::sand_package::Identity)> {
        lock(&self.interner)
            .uid(package)
            .and_then(|uid| packages::place(uid))
    }

    /// Reads a resource's bytes on the Cell's runtime, at most [`FETCHES`] at once; the answer
    /// comes back to the run loop.
    fn fetch(&mut self, id: FetchId, source: Arc<str>, max_bytes: u64) {
        let engine = Arc::clone(&self.runtime.engine);
        let answers = self.fetched.clone();
        let turns = Arc::clone(&self.fetching);
        let task = tokio::spawn(async move {
            let _turn = turns.acquire_owned().await;
            let result = engine
                .fetch_bytes(None, &source, max_bytes)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()));
            let _ = answers.send((id, result));
        });
        self.fetches.insert(id, task.abort_handle());
    }

    /// Replaces a file whole (`05u` #40) on the Cell's runtime, inside its grant and only over the
    /// bytes it was opened with (`engine::file_grants`); answered with `Receipt::Saved`.
    fn save_file(
        &mut self,
        id: MutationId,
        target: Arc<str>,
        bytes: Arc<[u8]>,
        expect: Option<u64>,
    ) {
        use crate::bus::SaveOutcome as Out;
        use engine::file_grants::SaveOutcome as Written;
        let engine = Arc::clone(&self.runtime.engine);
        let answers = self.saved.clone();
        tokio::spawn(async move {
            let outcome = match engine.save_file(None, &target, bytes, expect).await {
                Written::Accepted { hash } => Out::Accepted { hash },
                Written::Changed(why) => Out::Changed(Arc::from(why)),
                Written::Refused(why) => Out::Refused(Arc::from(why)),
                Written::Failed(why) => Out::Failed(Arc::from(why)),
            };
            let _ = answers.send((id, outcome));
        });
    }

    /// Starts the run a component's parser reads from `spec` (C-122) as its own task; refused when no
    /// component reads it.
    fn run_start(&mut self, id: MutationId, record: Option<RecordId>, spec: &str) {
        let interner = Arc::clone(&self.interner);
        let uid = move |r: RecordId| lock(&interner).uid(r).map(|u| u.to_string());
        let about = record.and_then(&uid);
        match runs::parse(spec, about.as_deref(), &uid) {
            Some(Ok(run)) => {
                let engine = Arc::clone(&self.runtime.engine);
                let preview = run.preview();
                self.runs
                    .start(id, preview, move |ctx| run.start(engine, ctx));
            }
            Some(Err(why)) => self.receipt(id, Err(Arc::from(why))),
            None => self.receipt(id, Err(Arc::from("this run is not one the Program knows"))),
        }
    }

    /// A run's end: its newest progress, then its data or its error.
    fn run_ended(&mut self, id: MutationId, outcome: runs::Outcome) {
        let Some((last, result)) = self.runs.ended(id, outcome) else {
            return;
        };
        if let Some(progress) = last {
            self.emit(Body::Progress { id, progress });
        }
        self.emit(Body::Receipt(Receipt::Done { id, result }));
    }

    /// A fetch's answer, unless it was cancelled meanwhile.
    fn answer_fetch(&mut self, (id, result): Fetched) {
        if self.fetches.remove(&id).is_none() {
            return;
        }
        match &result {
            Ok(bytes) => {
                count(&self.stats.fetches, 1);
                count(&self.stats.fetched_bytes, bytes.len());
            }
            Err(_) => count(&self.stats.fetch_errors, 1),
        }
        self.emit(Body::Fetched { id, result });
    }
}

/// Starts the adapter on the Cell's runtime. Its messages go to `out`; the consumer acknowledges
/// what it applied through the link's [`Acks`].
pub fn start(
    handle: &tokio::runtime::Handle,
    runtime: cell::CellRuntime,
    out: Box<dyn BusOut>,
    interner: Arc<Mutex<Interner>>,
) -> AdapterLink {
    start_at(handle, runtime, out, interner, None)
}

/// With a private directory, Assistant request identities survive a restart of this Cell.
pub fn start_at(
    handle: &tokio::runtime::Handle,
    runtime: cell::CellRuntime,
    out: Box<dyn BusOut>,
    interner: Arc<Mutex<Interner>>,
    directory: Option<std::path::PathBuf>,
) -> AdapterLink {
    let (requests, rx) = tokio::sync::mpsc::unbounded_channel();
    let (ack_tx, ack_rx) = tokio::sync::mpsc::unbounded_channel();
    let (fetched, fetched_rx) = tokio::sync::mpsc::unbounded_channel();
    let (saved, saved_rx) = tokio::sync::mpsc::unbounded_channel();
    let (computed, computed_rx) = tokio::sync::mpsc::unbounded_channel();
    let (notices_changed, notices_rx) = tokio::sync::mpsc::unbounded_channel();
    let stats = Arc::new(AdapterStats::default());
    let (runs, runs_heard) = runs::Runs::new();
    if let Err(e) = simulation::karma_preview::install(&runtime.engine) {
        eprintln!("lince-interface: Karma's simulation service is not installed: {e}");
    }
    let primary_cell = lock(&interner).cell_namespace().is_none();
    let location_capture = sync::start_location(handle, runtime.clone(), primary_cell);
    let adapter = Adapter {
        voice: Default::default(),
        maps: spaces::map::Maps::new(directory.clone()),
        simulations: spaces::simulation::Service::new(directory.clone()),
        media: media::Service::new(directory.clone()),
        sharing: sync::Sessions::new(directory.clone().filter(|_| !primary_cell)),
        location_capture,
        entries: fiote::Entries::new(directory),
        runtime,
        out,
        stats: Arc::clone(&stats),
        subs: HashMap::new(),
        interner,
        seen: HashMap::new(),
        docs: HashMap::new(),
        clock: 0,
        cursor_check: None,
        pending: HashMap::new(),
        acked: HashMap::new(),
        fetches: HashMap::new(),
        fetched,
        fetching: Arc::new(tokio::sync::Semaphore::new(FETCHES)),
        saved,
        computed: HashMap::new(),
        computed_tx: computed,
        computed_epoch: 0,
        notices: None,
        notices_changed,
        runs,
        stamp: 0,
    };
    handle.spawn(run(
        adapter,
        Channels {
            requests: rx,
            acks: ack_rx,
            fetched: fetched_rx,
            saved: saved_rx,
            computed: computed_rx,
            notices: notices_rx,
            runs: runs_heard,
        },
    ));
    AdapterLink {
        requests,
        acks: Arc::new(Acks { tx: ack_tx }),
        stats,
    }
}

/// What the adapter's loop listens to beside the session.
struct Channels {
    requests: UnboundedReceiver<Request>,
    acks: UnboundedReceiver<(SubId, u64)>,
    fetched: UnboundedReceiver<Fetched>,
    saved: UnboundedReceiver<Saved>,
    computed: UnboundedReceiver<Computed>,
    notices: UnboundedReceiver<()>,
    runs: runs::Heard,
}

/// Sleeps until `at`; never returns for `None` (its branch is disabled then).
async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
        None => std::future::pending().await,
    }
}

async fn run(mut adapter: Adapter, channels: Channels) {
    let Channels {
        mut requests,
        mut acks,
        mut fetched,
        mut saved,
        mut computed,
        mut notices,
        runs: mut heard,
    } = channels;
    let mut session = adapter.runtime.local_session();
    let mut events = transport::SyncEvents::new(&adapter.runtime.engine)
        .with_presence(session.presence_changes());
    let mut acks_open = true;
    loop {
        if requests.is_empty() {
            adapter.flush_texts(&mut session).await;
            adapter.out.pump();
        }
        let progress_at = adapter.runs.next_flush();
        let cursors_at = adapter.cursor_check;
        tokio::select! {
            biased;
            req = requests.recv() => match req {
                Some(req) => adapter.request(&mut session, req).await,
                None => break,
            },
            ack = acks.recv(), if acks_open => match ack {
                Some(first) => adapter.acknowledge(&mut session, first, &mut acks).await,
                None => acks_open = false,
            },
            done = session.completion() => {
                if let Some(msg) = done {
                    adapter.server(&mut session, vec![msg]).await;
                }
            }
            answer = fetched.recv() => {
                if let Some(answer) = answer {
                    adapter.answer_fetch(answer);
                }
            }
            answer = saved.recv() => {
                if let Some((id, outcome)) = answer {
                    adapter.emit(Body::Receipt(Receipt::Saved { id, outcome }));
                }
            }
            result = computed.recv() => {
                if let Some(result) = result {
                    adapter.computed_done(result);
                }
            }
            changed = notices.recv() => {
                if changed.is_some() {
                    while notices.try_recv().is_ok() {}
                    adapter.computed_event(computed::Event::Notices);
                }
            }
            end = heard.ends.recv() => {
                if let Some((id, outcome)) = end {
                    adapter.run_ended(id, outcome);
                }
            }
            woke = heard.wakes.recv() => {
                if let Some(id) = woke
                    && let Some(progress) = adapter.runs.woke(id, Instant::now())
                {
                    adapter.emit(Body::Progress { id, progress });
                }
            }
            () = until(progress_at), if progress_at.is_some() => {
                for (id, progress) in adapter.runs.flush(Instant::now()) {
                    adapter.emit(Body::Progress { id, progress });
                }
            }
            () = until(cursors_at), if cursors_at.is_some() => adapter.recheck_cursors(&mut session).await,
            event = events.next(false) => match event {
                Some(event) => {
                    let due = adapter.computed_due(computed::Event::Sync(&event));
                    let data = computed::Event::Sync(&event).data();
                    let msgs = session.on_sync_event(event).await;
                    adapter.server(&mut session, msgs).await;
                    for sub in due {
                        adapter.computed_compute(sub);
                    }
                    if data {
                        adapter.runs.data_changed();
                    }
                }
                None => break,
            },
        }
        adapter.out.pump();
    }
    if let Some(task) = adapter.location_capture.take() {
        task.abort();
    }
}
