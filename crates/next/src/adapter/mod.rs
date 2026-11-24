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

pub mod rows;
#[cfg(test)]
mod tests;
pub mod translate;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use nucleus::rows as b;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use transport::{ClientMessage, ServerMessage};

use crate::bus::{Body, Envelope, FieldId, MutationId, MutationOk, Receipt, RecordId, Request, Row, SubId, Value};
use crate::fields;
use rows::Interner;
use translate::Dropped;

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
        f.debug_struct("RingOut").field("waiting", &self.spill.len()).finish()
    }
}

impl RingOut {
    pub fn new(tx: rtrb::Producer<Envelope>, wake: Box<dyn Fn() + Send>) -> RingOut {
        RingOut { tx, spill: VecDeque::new(), wake }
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
    pub translate_ns_total: AtomicU64,
    pub translate_ns_max: AtomicU64,
    pub unknown_fields: AtomicU64,
    pub closed: AtomicU64,
    pub mutations: AtomicU64,
    /// Edits saved locally (the edit journal's flush returned), and the time to that answer.
    pub journaled: AtomicU64,
    pub journal_ns_total: AtomicU64,
    pub journal_ns_max: AtomicU64,
    /// Edits applied, and the time from the request to the applied result.
    pub applied: AtomicU64,
    pub apply_ns_total: AtomicU64,
    pub apply_ns_max: AtomicU64,
    pub edit_errors: AtomicU64,
}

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

/// The program's end of the adapter.
#[derive(Debug, Clone)]
pub struct AdapterLink {
    pub requests: UnboundedSender<Request>,
    pub acks: Arc<Acks>,
    pub stats: Arc<AdapterStats>,
}

/// An edit sent to the Cell, by its change id.
struct Pending {
    mutation: MutationId,
    sent: Instant,
    warnings: Vec<Arc<str>>,
}

struct Adapter {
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
    /// The text of each field being edited and the last text operation applied to it.
    texts: HashMap<(RecordId, FieldId), (u64, String)>,
    pending: HashMap<String, Pending>,
    acked: HashMap<SubId, u64>,
    stamp: u64,
}

/// The journaled form of an edit of `field`, where the edit journal takes it; `None` for a title
/// or body (P-17).
fn mutation(field: FieldId, value: &Value) -> Result<Option<engine::record_change::Mutation>, Arc<str>> {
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
                // Content shows a minus as U+2212.
                Value::Text(t) => t.trim().replace('\u{2212}', "-"),
                _ => return Err(Arc::from("quantity takes a number")),
            },
        },
        fields::START_DATE | fields::DUE_DATE => Mutation::Work {
            field: if field == fields::START_DATE { WorkField::Start } else { WorkField::Due },
            value: match value {
                Value::Date(d) => serde_json::Value::String(rows::date(*d)),
                other => text(other)?.map_or(serde_json::Value::Null, serde_json::Value::String),
            },
        },
        fields::SLUG => Mutation::Slug { value: text(value)? },
        _ => return Err(Arc::from("this field cannot be edited here yet")),
    }))
}

impl Adapter {
    fn emit(&mut self, body: Body) {
        self.stamp += 1;
        self.out.send(Envelope { stamp: self.stamp, body });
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

    fn sent(&self, body: &Body, dropped: Dropped, t0: Instant) {
        let s = &self.stats;
        add_max(&s.translate_ns_total, &s.translate_ns_max, t0.elapsed().as_nanos() as u64);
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
                count(&s.rows_sent, d.list.iter().filter(|op| matches!(op, crate::bus::ListOp::Insert { row: Some(_), .. })).count());
            }
            _ => {}
        }
    }

    fn row_snapshot(&mut self, id: &str, snapshot: &b::Snapshot) {
        let Ok(sub) = id.parse::<SubId>() else { return };
        let Some(mirror) = self.subs.get_mut(&sub) else { return };
        mirror.apply_snapshot(snapshot);
        let groups = snapshot.groups.is_some().then(|| translate::groups(mirror));
        let t0 = Instant::now();
        let mut dropped = Dropped::default();
        let sn = translate::snapshot(sub, snapshot, &mut lock(&self.interner), &mut dropped);
        self.note_rows(sn.rows.iter());
        let body = Body::Snapshot(Box::new(sn));
        self.sent(&body, dropped, t0);
        self.emit(body);
        // The backend's groups, with the snapshot that brought them (Content C-37, D5).
        if let Some(groups) = groups {
            self.emit(Body::Groups { sub, groups: Arc::new(groups) });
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
        let t0 = Instant::now();
        let mut dropped = Dropped::default();
        let body = {
            let mut interner = lock(&self.interner);
            match translate::delta(sub, delta, mirror, &mut interner, &mut dropped) {
                Some(d) => Body::Delta(Box::new(d)),
                None => {
                    count(&self.stats.fallback_snapshots, 1);
                    Body::Snapshot(Box::new(translate::from_mirror(sub, mirror, &mut interner, &mut dropped)))
                }
            }
        };
        match &body {
            Body::Snapshot(sn) => self.note_rows(sn.rows.iter()),
            Body::Delta(d) => {
                let inserted: Vec<Row> = d.list.iter().filter_map(|op| match op {
                    crate::bus::ListOp::Insert { row: Some(r), .. } => Some((**r).clone()),
                    _ => None,
                }).collect();
                self.note_rows(inserted.iter());
                for p in &d.patches {
                    self.note(p.record, p.field, p.rev, &p.value);
                }
            }
            _ => {}
        }
        self.sent(&body, dropped, t0);
        self.emit(body);
        if let Some(groups) = groups {
            self.emit(Body::Groups { sub, groups: Arc::new(groups) });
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
                        queue.extend(session.handle(ClientMessage::Resync { id: sub.to_string() }).await);
                    }
                }
                ServerMessage::Journaled { id } => {
                    if let Some(p) = self.pending.get(&id) {
                        count(&self.stats.journaled, 1);
                        add_max(&self.stats.journal_ns_total, &self.stats.journal_ns_max, p.sent.elapsed().as_nanos() as u64);
                        // "Saved locally · syncing…"; the applied result follows (Content C-37).
                        let mutation = p.mutation;
                        self.emit(Body::Receipt(Receipt::MutationJournaled { id: mutation }));
                    }
                }
                ServerMessage::ActionOk { id, warnings, .. } => {
                    if let Some(p) = self.pending.remove(&id) {
                        count(&self.stats.applied, 1);
                        add_max(&self.stats.apply_ns_total, &self.stats.apply_ns_max, p.sent.elapsed().as_nanos() as u64);
                        let mut all = p.warnings;
                        all.extend(warnings.into_iter().map(Arc::from));
                        self.receipt(p.mutation, Ok(MutationOk { record_rev: 0, warnings: all, created: None }));
                    }
                }
                ServerMessage::Error { id, message, .. } => {
                    if let Some(p) = self.pending.remove(&id) {
                        count(&self.stats.edit_errors, 1);
                        self.receipt(p.mutation, Err(Arc::from(message)));
                    } else if let Ok(sub) = id.parse::<SubId>()
                        && self.subs.remove(&sub).is_some()
                    {
                        count(&self.stats.closed, 1);
                        self.emit(Body::Closed { sub, reason: Arc::from(message) });
                    }
                }
                _ => {}
            }
        }
    }

    /// Content's acknowledgements: the newest per subscription goes to the Cell, whose answer may
    /// be one catch-up delta (D7).
    async fn acknowledge(&mut self, session: &mut transport::Session, first: (SubId, u64), acks: &mut UnboundedReceiver<(SubId, u64)>) {
        let mut newest: HashMap<SubId, u64> = HashMap::from([first]);
        while let Ok((sub, rev)) = acks.try_recv() {
            let e = newest.entry(sub).or_insert(0);
            *e = (*e).max(rev);
        }
        for (sub, rev) in newest {
            if !self.subs.contains_key(&sub) || self.acked.get(&sub).is_some_and(|a| *a >= rev) {
                continue;
            }
            self.acked.insert(sub, rev);
            count(&self.stats.acks_sent, 1);
            let replies = session.handle(ClientMessage::Acknowledge { id: sub.to_string(), revision: rev }).await;
            self.server(session, replies).await;
        }
    }

    async fn request(&mut self, session: &mut transport::Session, req: Request) {
        match req {
            Request::Subscribe { sub, query, demand } => {
                let (protein, arrange) = match translate::split_arrange(&query) {
                    Ok(p) => p,
                    Err(e) => {
                        count(&self.stats.closed, 1);
                        self.emit(Body::Closed { sub, reason: Arc::from(format!("the query could not be read: {e}")) });
                        return;
                    }
                };
                self.subs.insert(sub, b::Mirror::new());
                self.acked.remove(&sub);
                let replies = session.handle(ClientMessage::Watch { id: sub.to_string(), protein, demand: translate::demand(&demand), arrange }).await;
                self.server(session, replies).await;
            }
            Request::SetDemand { sub, demand } => {
                if self.subs.contains_key(&sub) {
                    let replies = session.handle(ClientMessage::Demand { id: sub.to_string(), demand: translate::demand(&demand) }).await;
                    self.server(session, replies).await;
                }
            }
            Request::Unsubscribe { sub } => {
                self.acked.remove(&sub);
                if self.subs.remove(&sub).is_some() {
                    let _ = session.handle(ClientMessage::Unsubscribe { id: sub.to_string() }).await;
                }
            }
            Request::Resync { sub } => {
                if self.subs.contains_key(&sub) {
                    let replies = session.handle(ClientMessage::Resync { id: sub.to_string() }).await;
                    self.server(session, replies).await;
                }
            }
            Request::Mutate { id, record, field, value, base_rev: _ } => {
                count(&self.stats.mutations, 1);
                self.edit(session, id, record, field, value, Vec::new()).await;
            }
            Request::TextOps { record, field, from: _, ops } => self.text_ops(record, field, &ops).await,
            Request::Change { id, record, quantity, assert, retract, assign, unassign, base_rev: _ } => {
                // An Area's write (Content and Dynamics, `05z` §6): the quantity is journaled;
                // concepts and assignees wait for the backend's change request (P-17).
                count(&self.stats.mutations, 1);
                let refused = !(assert.is_empty() && retract.is_empty() && assign.is_empty() && unassign.is_empty());
                match quantity {
                    Some((field, value)) => {
                        let warnings = if refused { vec![Arc::from("concept and assignee changes are not saved yet; the quantity was")] } else { Vec::new() };
                        self.edit(session, id, record, field, value, warnings).await;
                    }
                    None if refused => self.receipt(id, Err(Arc::from("concept and assignee changes are not supported yet"))),
                    None => self.receipt(id, Ok(MutationOk { record_rev: 0, warnings: Vec::new(), created: None })),
                }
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
                    Some(target) => self.act(engine::actions::Action::DeleteRecord { target }).await,
                    None => Err(Arc::from("unknown Record")),
                };
                self.receipt(id, result);
            }
            Request::Summaries { records, watch: _ } => {
                // Latest-only titles of dormant items, from the values already seen (interim:
                // no watch; titles stay as current as the live queries that show them).
                for record in records.iter() {
                    if let Some((rev, Value::Text(title))) = self.seen.get(&(*record, fields::HEAD)) {
                        let (title, rev) = (Arc::clone(title), *rev);
                        self.emit(Body::Summary { record: *record, title, rev });
                    }
                }
            }
            // Stubs until the Program builds them (Content's bus change; the Program follows up).
            Request::Action { id, .. } => self.receipt(id, Err(Arc::from("not supported yet"))),
            Request::Fetch { id, .. } => self.emit(Body::Fetched { id, result: Err(Arc::from("not supported yet")) }),
            Request::CancelFetch { .. } => {}
            _ => {}
        }
    }

    async fn act(&mut self, action: engine::actions::Action) -> Result<MutationOk, Arc<str>> {
        match self.runtime.engine.act(action, None).await {
            Ok(outcome) => {
                // The Record the action made (the create() path), as Content's id.
                let created = outcome.created.as_deref().map(|uid| lock(&self.interner).id(uid));
                Ok(MutationOk { record_rev: 0, warnings: outcome.warnings.into_iter().map(Arc::from).collect(), created })
            }
            Err(e) => Err(Arc::from(e.to_string())),
        }
    }

    /// An edit of one field. Quantity, dates and slug are journaled through the Cell's edit
    /// journal: the session answers "saved locally" at once and the applied result later, which
    /// becomes Content's receipt. Titles and bodies go through today's text action (P-17).
    async fn edit(&mut self, session: &mut transport::Session, id: MutationId, record: RecordId, field: FieldId, value: Value, warnings: Vec<Arc<str>>) {
        let Some(uid) = lock(&self.interner).uid(record).map(|u| u.to_string()) else {
            self.receipt(id, Err(Arc::from("unknown Record")));
            return;
        };
        match mutation(field, &value) {
            Ok(Some(mutation)) => {
                let request = engine::record_change::Request { id: nucleus::new_uid("op"), record_uid: uid, mutation };
                self.pending.insert(request.id.clone(), Pending { mutation: id, sent: Instant::now(), warnings });
                let replies = session.handle(ClientMessage::Edit { request }).await;
                self.server(session, replies).await;
            }
            Ok(None) => {
                let result = self.text_action(uid, field, &value).await.map(|mut ok| {
                    ok.warnings.extend(warnings);
                    ok
                });
                self.receipt(id, result);
            }
            Err(e) => self.receipt(id, Err(e)),
        }
    }

    async fn text_action(&mut self, target: String, field: FieldId, value: &Value) -> Result<MutationOk, Arc<str>> {
        let text = match value {
            Value::Text(t) => t.to_string(),
            Value::None => String::new(),
            _ => return Err(Arc::from("this field takes text")),
        };
        let action = if field == fields::HEAD {
            engine::actions::Action::EditRecordText { target, head: Some(text), body: None }
        } else {
            engine::actions::Action::EditRecordText { target, head: None, body: Some(text) }
        };
        self.act(action).await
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
        for (field, value) in &values {
            match (*field, value) {
                (fields::HEAD, v) => head = text(v),
                (fields::BODY, v) => body = text(v),
                (fields::QUANTITY, Value::Int(i)) => quantity = *i as f64,
                (fields::QUANTITY, Value::Float(f)) => quantity = *f,
                _ => {}
            }
        }
        self.act(engine::actions::Action::CreateRecord { slug: None, kind: nucleus::RecordKind::Plain, head, body, quantity }).await
    }

    /// Text operations of one field (byte splices, Content C-12), saved as the field's whole new
    /// text; then the journaled and synced receipts (interim: a local Cell has no other replica).
    async fn text_ops(&mut self, record: RecordId, field: FieldId, ops: &[lince_content::text::session::TextOp]) {
        let Some(last) = ops.last().map(|o| o.seq) else { return };
        let key = (record, field);
        let mut text = match self.texts.get(&key) {
            Some((_, t)) => t.clone(),
            None => match self.seen.get(&key) {
                Some((_, Value::Text(t))) => t.to_string(),
                _ => String::new(),
            },
        };
        let applied = self.texts.get(&key).map_or(0, |(seq, _)| *seq);
        for op in ops.iter().filter(|o| o.seq > applied) {
            let (at, end) = (op.at as usize, op.at as usize + op.delete as usize);
            if end <= text.len() && text.is_char_boundary(at) && text.is_char_boundary(end) {
                text.replace_range(at..end, &op.insert);
            }
        }
        self.texts.insert(key, (last, text.clone()));
        let Some(uid) = lock(&self.interner).uid(record).map(|u| u.to_string()) else { return };
        match self.text_action(uid, field, &Value::Text(Arc::from(text))).await {
            Ok(_) => {
                self.emit(Body::Receipt(Receipt::Journaled { record, field, through: last }));
                self.emit(Body::Receipt(Receipt::Synced { record, field, through: last }));
            }
            // Content's sessions have no failure receipt yet: the field stays "Saving locally…"
            // and warns after 10 s, which is the truth.
            Err(e) => eprintln!("lince-next: the text of Record {record} field {field} was not saved: {e}"),
        }
    }
}

/// Starts the adapter on the Cell's runtime. Its messages go to `out`; the consumer acknowledges
/// what it applied through the link's [`Acks`].
pub fn start(handle: &tokio::runtime::Handle, runtime: cell::CellRuntime, out: Box<dyn BusOut>, interner: Arc<Mutex<Interner>>) -> AdapterLink {
    let (requests, rx) = tokio::sync::mpsc::unbounded_channel();
    let (ack_tx, ack_rx) = tokio::sync::mpsc::unbounded_channel();
    let stats = Arc::new(AdapterStats::default());
    let adapter = Adapter {
        runtime,
        out,
        stats: Arc::clone(&stats),
        subs: HashMap::new(),
        interner,
        seen: HashMap::new(),
        texts: HashMap::new(),
        pending: HashMap::new(),
        acked: HashMap::new(),
        stamp: 0,
    };
    handle.spawn(run(adapter, rx, ack_rx));
    AdapterLink { requests, acks: Arc::new(Acks { tx: ack_tx }), stats }
}

async fn run(mut adapter: Adapter, mut requests: UnboundedReceiver<Request>, mut acks: UnboundedReceiver<(SubId, u64)>) {
    let mut session = adapter.runtime.local_session();
    let mut events = transport::SyncEvents::new(&adapter.runtime.engine);
    let mut acks_open = true;
    loop {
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
            // The applied results of journaled edits.
            done = session.completion() => {
                if let Some(msg) = done {
                    adapter.server(&mut session, vec![msg]).await;
                }
            }
            event = events.next(false) => match event {
                Some(event) => {
                    let msgs = session.on_sync_event(event).await;
                    adapter.server(&mut session, msgs).await;
                }
                None => break,
            },
        }
        adapter.out.pump();
    }
}
