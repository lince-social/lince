//! The Record store (`02b` §4.1 "Record store, sessions, mutations", §4.2 write paths, §5.2
//! "Interface side"; `05f` §3, §8, §9).
//!
//! - **One cell per field.** What any component shows is read from the cell (C1): there is no
//!   second copy of Record data in components, so two views of one field cannot disagree.
//! - **Readers by signal.** A cell gets a signal the first time a computation reads it; a change
//!   marks exactly its readers. An unchanged value marks nothing (B4, "unchanged messages cause
//!   no rebuild").
//! - **Local overlays.** A scalar edit shows at once through an overlay; its receipt removes the
//!   overlay (nothing visible changes on success) or reverts it (a visible revert on error).
//!   Receipts for one Record come in mutation order, so overlays unwind correctly; a change from
//!   elsewhere updates `confirmed` silently while an overlay exists.
//! - **Text** edits go through the field's session (`text::session`); its text is the cell's
//!   overlay while the session has local edits.
//! - **Subscriptions** apply revisioned row changes: a delta whose base is not the revision held
//!   is not applied; a resynchronisation is requested (B1).

use crate::bus::{
    Body, Delta, Envelope, FetchId, FieldId, ListOp, MutationId, Patch, Receipt, RecordId, Request,
    Row, RowKey, Snapshot, SubDemand, SubId, Value,
};
use crate::reactive::{RtExt, ScopeId, SignalId};
use crate::text::session::{SaveStatus, TextSession};
use crate::world::World;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::collections::VecDeque;
use std::sync::Arc;

/// Who an overlay belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayBy {
    Mutation(MutationId),
    Session,
}

#[derive(Clone, Debug, PartialEq)]
struct Overlay {
    value: Value,
    by: OverlayBy,
}

#[derive(Clone, Debug)]
struct Cell {
    field: FieldId,
    confirmed: Value,
    rev: u64,
    overlay: Option<Overlay>,
    save_signal: Option<SignalId>,
    signal: Option<SignalId>,
}

impl Cell {
    fn read(&self) -> &Value {
        self.overlay.as_ref().map_or(&self.confirmed, |o| &o.value)
    }
}

#[derive(Clone, Debug, Default)]
struct Entry {
    rev: u64,
    /// Sorted by field.
    cells: SmallVec<[Cell; 8]>,
}

impl Entry {
    fn find(&self, f: FieldId) -> Result<usize, usize> {
        self.cells.binary_search_by_key(&f, |c| c.field)
    }

    fn cell_mut(&mut self, f: FieldId) -> &mut Cell {
        let i = match self.find(f) {
            Ok(i) => i,
            Err(i) => {
                self.cells.insert(
                    i,
                    Cell {
                        field: f,
                        confirmed: Value::None,
                        rev: 0,
                        overlay: None,
                        signal: None,
                        save_signal: None,
                    },
                );
                i
            }
        };
        &mut self.cells[i]
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PendingMutation {
    id: MutationId,
    record: RecordId,
    field: FieldId,
    since_ns: u64,
    /// The journal has it (the first of its two receipts).
    journaled: bool,
}

/// What runs when a mutation's final receipt arrives: `Ok`, or the backend's reason.
pub type ReceiptFn = Box<dyn FnOnce(&mut World, Result<(), Arc<str>>)>;

/// Where a mutation, a creation or an action stands ([`World::receipt`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptState {
    /// Sent; nothing heard yet.
    Pending,
    /// In the journal (saved locally); the applied result follows.
    Journaled,
    /// Applied, with the Record it made, if any, the backend's warnings, and the data it
    /// answered with (`Receipt::Done`, C-122).
    Accepted {
        created: Option<RecordId>,
        warnings: Arc<[Arc<str>]>,
        reply: Option<crate::bus::Reply>,
    },
    /// Refused, with the backend's reason.
    Refused(Arc<str>),
}

/// The answer to a fetch: the bytes, shared, or why not.
pub type FetchResult = Result<Arc<[u8]>, Arc<str>>;

/// How many turns a final receipt state is kept for its readers.
const RECEIPT_TURNS: u64 = 64;

struct Waiter(ReceiptFn);

/// What runs with a file save's outcome ([`World::on_saved`]).
pub type SavedFn = Box<dyn FnOnce(&mut World, crate::bus::SaveOutcome)>;

/// What waits for a file save's outcome.
struct SavedWaiter(SavedFn);

impl std::fmt::Debug for SavedWaiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SavedWaiter")
    }
}

impl std::fmt::Debug for Waiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waiter")
    }
}

/// State of one subscription on the interface side (`02b` §5.1 `SubState`).
#[derive(Clone, Debug)]
pub struct SubState {
    pub rev: u64,
    pub keys: Vec<RowKey>,
    /// Record of each row key, for rows that arrived in full.
    pub records: FxHashMap<RowKey, RecordId>,
    pub total: u32,
    /// Membership operations not yet taken by the query host, in order.
    pub ops: Vec<ListOp>,
    /// Marked when membership or revision changes.
    pub signal: SignalId,
    pub catching_up: bool,
    pub closed: Option<Arc<str>>,
    /// Groups from the backend, when it arranges the result.
    pub groups: Option<Arc<crate::bus::Groups>>,
    /// The query and demand it was opened with.
    pub query: Arc<str>,
    pub demand: SubDemand,
    /// The item that opened it with [`World::open_query`] or [`World::hold_query`]: it ends
    /// when that item is removed. `None`: whoever subscribed ends it.
    pub owner: Option<lince_wire::ItemId>,
    /// Paused while the owner has no rows ([`World::open_query`]).
    pub pause_with_rows: bool,
    /// Paused: the backend sends nothing live until it is resumed.
    pub paused: bool,
    /// Issued again while keeping its rows ([`World::keep_rows_on_reissue`]): the rows shown are
    /// the previous answer's until the new one lands (C-124).
    pub reissued: bool,
}

/// Counters (`05f` §3: cost per change; tests assert bounds on them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreStats {
    pub patches: u64,
    pub unchanged: u64,
    pub stale: u64,
    pub notified: u64,
    pub resyncs: u64,
    pub reverts: u64,
}

/// The Record store.
#[derive(Debug)]
pub struct Store {
    records: FxHashMap<RecordId, Entry>,
    pub sessions: FxHashMap<(RecordId, FieldId), TextSession>,
    pending: VecDeque<PendingMutation>,
    next_mutation: MutationId,
    pub subs: FxHashMap<SubId, SubState>,
    /// Requests for the backend; the Program drains them at the end of each turn.
    pub out: Vec<Request>,
    /// Explicit secondary Cell of a component. Children inherit their owner's source.
    pub cell_sources: FxHashMap<lince_wire::ItemId, Arc<str>>,
    pub(crate) cell_scopes: FxHashMap<ScopeId, lince_wire::ItemId>,
    pub(crate) outgoing_sources: FxHashMap<usize, Arc<str>>,
    pub(crate) input_item: Option<lince_wire::ItemId>,
    /// Messages for the user (receipt errors, warnings), newest last.
    pub messages: Vec<Arc<str>>,
    /// The last error of an edit, per field, until the next edit of it.
    pub errors: FxHashMap<(RecordId, FieldId), Arc<str>>,
    /// Owns the cells' signals; never disposed while the store lives.
    scope: Option<ScopeId>,
    /// Receipts of mutations, (id, accepted), for whoever waits on them (Dynamics' writes).
    pub receipts: Vec<(MutationId, bool)>,
    /// Revisions applied, (subscription, revision), for the backend's in-flight bound (B3).
    pub acked: Vec<(SubId, u64)>,
    /// What runs when a mutation's final receipt arrives ([`World::on_receipt`]).
    waiters: FxHashMap<MutationId, Waiter>,
    saved_waiters: FxHashMap<MutationId, SavedWaiter>,
    /// Where each recent mutation stands ([`World::receipt`]), with the turn it got there.
    receipt_states: FxHashMap<MutationId, (ReceiptState, u64)>,
    receipt_sig: Option<SignalId>,
    /// Fetches: asked, and their answers until taken ([`World::fetched`]).
    next_fetch: FetchId,
    fetched: FxHashMap<FetchId, Option<FetchResult>>,
    /// Fetches answered since the pictures last looked ([`World::image_source`]).
    pub(crate) landed: Vec<FetchId>,
    fetch_sig: Option<SignalId>,
    /// Content's turn, for keeping receipt states a few turns.
    pub turn: u64,
    /// Signals of subscriptions read before they were opened.
    early: FxHashMap<SubId, SignalId>,
    /// Subscriptions that keep their rows when issued again (C-124).
    keep_rows: rustc_hash::FxHashSet<SubId>,
    /// The next id of a subscription Content opens itself ([`World::own_sub`]).
    next_own_sub: SubId,
    /// Long work the user can Stop, by id from the mutations' counter ([`World::run`], C-122).
    pub runs: crate::runs::Runs,
    pub stats: StoreStats,
}

/// Subscription ids from here up are Content's own ([`World::own_sub`]): a component part that opens
/// a query of its own (a composition's Record part). The Program numbers its subscriptions below.
pub const OWN_SUBS: SubId = 0x8000_0000;

impl Default for Store {
    fn default() -> Self {
        Store {
            records: FxHashMap::default(),
            sessions: FxHashMap::default(),
            pending: VecDeque::new(),
            next_mutation: 1,
            subs: FxHashMap::default(),
            out: Vec::new(),
            cell_sources: Default::default(),
            cell_scopes: Default::default(),
            outgoing_sources: Default::default(),
            input_item: None,
            messages: Vec::new(),
            errors: FxHashMap::default(),
            scope: None,
            receipts: Vec::new(),
            acked: Vec::new(),
            waiters: FxHashMap::default(),
            saved_waiters: FxHashMap::default(),
            receipt_states: FxHashMap::default(),
            receipt_sig: None,
            next_fetch: 1,
            fetched: FxHashMap::default(),
            landed: Vec::new(),
            fetch_sig: None,
            turn: 0,
            early: FxHashMap::default(),
            keep_rows: Default::default(),
            next_own_sub: OWN_SUBS,
            runs: crate::runs::Runs::default(),
            stats: StoreStats::default(),
        }
    }
}

impl Store {
    /// Records held.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The value shown for a field, without tracking: overlay, else confirmed.
    pub fn peek(&self, record: RecordId, field: FieldId) -> Value {
        self.records
            .get(&record)
            .and_then(|e| e.find(field).ok().map(|i| e.cells[i].read().clone()))
            .unwrap_or_default()
    }

    /// The confirmed value of a field (tests of the overlay model).
    pub fn confirmed(&self, record: RecordId, field: FieldId) -> Value {
        self.records
            .get(&record)
            .and_then(|e| e.find(field).ok().map(|i| e.cells[i].confirmed.clone()))
            .unwrap_or_default()
    }

    pub fn has_overlay(&self, record: RecordId, field: FieldId) -> bool {
        self.records
            .get(&record)
            .and_then(|e| e.find(field).ok().map(|i| e.cells[i].overlay.is_some()))
            .unwrap_or(false)
    }

    pub(crate) fn has_other_overlay(
        &self,
        record: RecordId,
        field: FieldId,
        id: MutationId,
    ) -> bool {
        self.records
            .get(&record)
            .and_then(|e| e.find(field).ok().and_then(|i| e.cells[i].overlay.as_ref()))
            .is_some_and(|overlay| overlay.by != OverlayBy::Mutation(id))
    }

    /// Readers of a field's cell (`05e` §3: "the cell knows exactly who reads it").
    pub fn signal_of(&self, record: RecordId, field: FieldId) -> Option<SignalId> {
        self.records
            .get(&record)
            .and_then(|e| e.find(field).ok().and_then(|i| e.cells[i].signal))
    }

    pub fn pending_mutations(&self) -> usize {
        self.pending.len()
    }

    /// A new id from the mutations' counter, with no receipt state (a run's, C-122).
    pub(crate) fn take_id(&mut self) -> MutationId {
        let id = self.next_mutation;
        self.next_mutation += 1;
        id
    }

    #[cfg(test)]
    pub(crate) fn receipt_states_len(&self) -> usize {
        self.receipt_states.len()
    }
}

impl World {
    pub(crate) fn store_scope(&mut self) -> ScopeId {
        if let Some(s) = self.store.scope {
            return s;
        }
        let root = self.rt.root();
        let s = self.new_scope_in(root);
        self.store.scope = Some(s);
        s
    }

    /// Reads a field, tracking its cell when a computation runs (the cell's signal is made on
    /// the first read).
    pub fn cell(&mut self, record: RecordId, field: FieldId) -> Value {
        let tracking = true;
        let sig = {
            let e = self.store.records.entry(record).or_default();
            let c = e.cell_mut(field);
            c.signal
        };
        let sig = match sig {
            Some(s) => s,
            None if tracking => {
                let scope = self.store_scope();
                let s = self.within(scope, |w| w.signal(())).id;
                if let Some(e) = self.store.records.get_mut(&record) {
                    e.cell_mut(field).signal = Some(s);
                }
                s
            }
            None => return Value::None,
        };
        self.track_signal(sig);
        self.store.peek(record, field)
    }

    fn notify_cell(&mut self, record: RecordId, field: FieldId) {
        if let Some(s) = self.store.signal_of(record, field) {
            self.store.stats.notified += 1;
            self.notify(s);
        }
    }

    /// Takes in a row (snapshot or inserted row).
    fn upsert_row(&mut self, row: &Row) {
        for (f, v) in &row.values {
            self.store_patch(&Patch {
                record: row.record,
                rev: row.rev,
                field: *f,
                value: v.clone(),
            });
        }
    }

    /// One field changed in the backend (`02b` §5.2 `store.patch`).
    pub fn store_patch(&mut self, p: &Patch) {
        self.store.stats.patches += 1;
        let e = self.store.records.entry(p.record).or_default();
        e.rev = e.rev.max(p.rev);
        let c = e.cell_mut(p.field);
        if p.rev < c.rev {
            self.store.stats.stale += 1;
            return;
        }
        c.rev = p.rev;
        if c.confirmed == p.value {
            self.store.stats.unchanged += 1;
            return;
        }
        c.confirmed = p.value.clone();
        let shown_changed = c.overlay.is_none();
        if shown_changed {
            self.notify_cell(p.record, p.field);
        }
    }

    /// The item's backend source at issue time. An item can disappear before the turn flushes.
    pub fn cell_source(&self, item: lince_wire::ItemId) -> Option<&Arc<str>> {
        let mut candidate = Some(item);
        while let Some(i) = candidate {
            if let Some(source) = self.store.cell_sources.get(&i) {
                return Some(source);
            }
            candidate = self.items.get(&i)?.owner.filter(|parent| *parent != i);
        }
        None
    }

    pub(crate) fn queue_request(&mut self, owner: Option<lince_wire::ItemId>, request: Request) {
        if !self.store.cell_sources.is_empty() {
            let item = owner.or(self.building).or_else(|| {
                let mut scope = Some(self.rt.executing_scope());
                while let Some(s) = scope {
                    if let Some(&item) = self.store.cell_scopes.get(&s) {
                        return Some(item);
                    }
                    scope = self.rt.parent_scope(s);
                }
                self.store.input_item
            });
            if let Some(source) = item.and_then(|i| self.cell_source(i)).cloned() {
                self.store
                    .outgoing_sources
                    .insert(self.store.out.len(), source);
            }
        }
        self.store.out.push(request);
    }

    /// A scalar edit (`02b` §4.2 "Write path, scalar fields"): shown at once through an
    /// overlay, sent to the backend with the revision it is based on.
    pub fn mutate(&mut self, record: RecordId, field: FieldId, value: Value) -> MutationId {
        let since_ns = self.scalar_dirty_since(record, field);
        self.store.errors.remove(&(record, field));
        let id = self.next_mutation_id();
        let e = self.store.records.entry(record).or_default();
        let base_rev = e.rev;
        let c = e.cell_mut(field);
        let changed = *c.read() != value;
        c.overlay = Some(Overlay {
            value: value.clone(),
            by: OverlayBy::Mutation(id),
        });
        self.store.pending.push_back(PendingMutation {
            id,
            record,
            field,
            since_ns,
            journaled: false,
        });
        self.session_status_changed(record, field);
        self.queue_request(
            None,
            Request::Mutate {
                id,
                record,
                field,
                value,
                base_rev,
            },
        );
        if changed {
            self.notify_cell(record, field);
        }
        id
    }

    /// Asks the backend for a new Record; its id arrives with the row changes.
    pub fn create_record(&mut self, values: Vec<(FieldId, Value)>) -> MutationId {
        let id = self.next_mutation_id();
        self.queue_request(None, Request::Create { id, values });
        id
    }

    /// Asks the backend to delete a Record.
    pub fn delete_record(&mut self, record: RecordId) -> MutationId {
        let id = self.next_mutation_id();
        self.queue_request(None, Request::Delete { id, record });
        id
    }

    /// An edit made by an Area's rule (`DynContentEvent::Write`): the quantity shows at once
    /// through an overlay, and the whole change goes to the backend as one edit.
    pub fn mutate_change(
        &mut self,
        record: RecordId,
        quantity: Option<(FieldId, Value)>,
        assert: Arc<[String]>,
        retract: Arc<[String]>,
        assign: Arc<[String]>,
        unassign: Arc<[String]>,
    ) -> MutationId {
        self.area_change(record, quantity, assert, retract, assign, unassign, None)
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of one Area change")]
    pub(crate) fn area_change(
        &mut self,
        record: RecordId,
        quantity: Option<(FieldId, Value)>,
        assert: Arc<[String]>,
        retract: Arc<[String]>,
        assign: Arc<[String]>,
        unassign: Arc<[String]>,
        planar: Option<crate::bus::PlanarTransition>,
    ) -> MutationId {
        let since_ns = quantity
            .as_ref()
            .map_or_else(lince_wire::now_ns, |(field, _)| {
                self.scalar_dirty_since(record, *field)
            });
        let id = self.next_mutation_id();
        let e = self.store.records.entry(record).or_default();
        let base_rev = e.rev;
        if let Some((field, value)) = &quantity {
            self.store.errors.remove(&(record, *field));
            let c = e.cell_mut(*field);
            let changed = c.read() != value;
            c.overlay = Some(Overlay {
                value: value.clone(),
                by: OverlayBy::Mutation(id),
            });
            self.store.pending.push_back(PendingMutation {
                id,
                record,
                field: *field,
                since_ns,
                journaled: false,
            });
            self.session_status_changed(record, *field);
            if changed {
                self.notify_cell(record, *field);
            }
        } else {
            self.store.pending.push_back(PendingMutation {
                id,
                record,
                field: FieldId::MAX,
                since_ns: lince_wire::now_ns(),
                journaled: false,
            });
        }
        self.queue_request(
            None,
            Request::Change {
                id,
                record,
                quantity,
                assert,
                retract,
                assign,
                unassign,
                base_rev,
                planar,
            },
        );
        id
    }

    /// A new mutation id, Pending.
    fn next_mutation_id(&mut self) -> MutationId {
        let id = self.store.next_mutation;
        self.store.next_mutation += 1;
        self.set_receipt_state(id, ReceiptState::Pending);
        id
    }

    fn set_receipt_state(&mut self, id: MutationId, state: ReceiptState) {
        let turn = self.store.turn;
        self.store.receipt_states.insert(id, (state, turn));
        if let Some(s) = self.store.receipt_sig {
            self.notify(s);
        }
    }

    /// Where mutation `id` stands (a field edit, a creation, a deletion, an action), tracked: a
    /// computation that reads it re-runs when its receipts arrive. Final states are kept for 64
    /// turns; `None` before the id was issued or after that.
    pub fn receipt(&mut self, id: MutationId) -> Option<ReceiptState> {
        let s = match self.store.receipt_sig {
            Some(s) => s,
            None => {
                let scope = self.store_scope();
                let s = self.within(scope, |w| w.signal(())).id;
                self.store.receipt_sig = Some(s);
                s
            }
        };
        self.track_signal(s);
        self.store.receipt_states.get(&id).map(|e| e.0.clone())
    }

    /// Final receipt states older than 64 turns go, and so do forgotten runs' signals and old
    /// unowned runs' ends (called once per turn).
    pub(crate) fn prune_receipts(&mut self, turn: u64) {
        self.store.turn = turn;
        self.store.receipt_states.retain(|_, (st, at)| {
            matches!(st, ReceiptState::Pending | ReceiptState::Journaled)
                || turn.saturating_sub(*at) <= RECEIPT_TURNS
        });
        self.prune_runs(turn);
    }

    /// An action that is not a field write (an assertion, a thread message, an ontology change):
    /// an engine action as JSON, on `record` if it concerns one. Its receipt names the Record it
    /// made ([`World::receipt`]).
    pub fn action(&mut self, record: Option<RecordId>, action: &str) -> MutationId {
        let id = self.next_mutation_id();
        self.queue_request(
            None,
            Request::Action {
                id,
                record,
                action: Arc::from(action),
            },
        );
        id
    }

    /// Replaces the file `target` (a source as `fetch` takes it) with `bytes`, if it still holds
    /// what was read (`expect`, its [`crate::bus::file_stamp`]; `None` creates it). Where it
    /// stands is [`World::receipt`]; what became of it, [`World::on_saved`].
    pub fn save_file(&mut self, target: &str, bytes: Arc<[u8]>, expect: Option<u64>) -> MutationId {
        let id = self.next_mutation_id();
        self.queue_request(
            None,
            Request::SaveFile {
                id,
                target: Arc::from(target),
                bytes,
                expect,
            },
        );
        id
    }

    /// Runs `f` with what became of save `id`, once it is known.
    pub fn on_saved(
        &mut self,
        id: MutationId,
        f: impl FnOnce(&mut World, crate::bus::SaveOutcome) + 'static,
    ) {
        self.store
            .saved_waiters
            .insert(id, SavedWaiter(Box::new(f)));
    }

    /// Asks for the bytes of a resource a Record names, at most `max_bytes`.
    pub fn fetch(&mut self, source: &str, max_bytes: u64) -> FetchId {
        let id = self.store.next_fetch;
        self.store.next_fetch += 1;
        self.store.fetched.insert(id, None);
        self.queue_request(
            None,
            Request::Fetch {
                id,
                source: Arc::from(source),
                max_bytes,
            },
        );
        id
    }

    /// The answer to fetch `id` (the bytes, or why not), tracked: `None` while it is on its way.
    pub fn fetched(&mut self, id: FetchId) -> Option<FetchResult> {
        let s = match self.store.fetch_sig {
            Some(s) => s,
            None => {
                let scope = self.store_scope();
                let s = self.within(scope, |w| w.signal(())).id;
                self.store.fetch_sig = Some(s);
                s
            }
        };
        self.track_signal(s);
        self.store.fetched.get(&id).cloned().flatten()
    }

    /// Takes the answer to fetch `id` once it came (untracked): it is forgotten.
    pub(crate) fn take_fetched(&mut self, id: FetchId) -> Option<FetchResult> {
        match self.store.fetched.get(&id) {
            Some(Some(_)) => self.store.fetched.remove(&id).flatten(),
            _ => None,
        }
    }

    /// The answer is no longer wanted (what asked is gone), or it was taken: forgotten, and the
    /// backend told if it is still on its way.
    pub fn cancel_fetch(&mut self, id: FetchId) {
        if let Some(answer) = self.store.fetched.remove(&id)
            && answer.is_none()
        {
            self.store.out.push(Request::CancelFetch { id });
        }
    }

    /// Runs `f` when the final receipt of mutation `id` arrives (applied, or refused with the
    /// backend's reason): a created Record, a change whose outcome a component waits on.
    pub fn on_receipt(
        &mut self,
        id: MutationId,
        f: impl FnOnce(&mut World, Result<(), Arc<str>>) + 'static,
    ) {
        self.store.waiters.insert(id, Waiter(Box::new(f)));
    }

    fn on_mutation_receipt(
        &mut self,
        id: MutationId,
        result: &Result<crate::bus::MutationOk, Arc<str>>,
        reply: Option<crate::bus::Reply>,
    ) {
        self.apply_mutation_receipt(id, result);
        let state = match result {
            Ok(ok) => ReceiptState::Accepted {
                created: ok.created,
                warnings: Arc::from(ok.warnings.as_slice()),
                reply,
            },
            Err(reason) => ReceiptState::Refused(reason.clone()),
        };
        self.set_receipt_state(id, state);
        if let Some(Waiter(f)) = self.store.waiters.remove(&id) {
            f(self, result.as_ref().map(|_| ()).map_err(Arc::clone));
        }
    }

    fn apply_mutation_receipt(
        &mut self,
        id: MutationId,
        result: &Result<crate::bus::MutationOk, Arc<str>>,
    ) {
        self.store.receipts.push((id, result.is_ok()));
        let Some(pos) = self.store.pending.iter().position(|m| m.id == id) else {
            return;
        };
        let Some(m) = self.store.pending.remove(pos) else {
            return;
        };
        let e = self.store.records.entry(m.record).or_default();
        if let Ok(ok) = result {
            e.rev = e.rev.max(ok.record_rev);
        }
        let c = e.cell_mut(m.field);
        let ours = c
            .overlay
            .as_ref()
            .is_some_and(|o| o.by == OverlayBy::Mutation(id));
        match result {
            Ok(ok) => {
                if ours {
                    let o = c.overlay.take().map(|o| o.value).unwrap_or_default();
                    c.confirmed = o;
                }
                for w in &ok.warnings {
                    self.store.messages.push(w.clone());
                }
            }
            Err(msg) => {
                if ours {
                    c.overlay = None;
                    self.store.stats.reverts += 1;
                    self.notify_cell(m.record, m.field);
                }
                self.store.messages.push(msg.clone());
                if ours {
                    self.store.errors.insert((m.record, m.field), msg.clone());
                }
            }
        }
        self.session_status_changed(m.record, m.field);
    }

    /// The session of a field, opened from the shown value on first use (C3).
    pub fn session(&mut self, record: RecordId, field: FieldId) -> &mut TextSession {
        if !self.store.sessions.contains_key(&(record, field)) {
            let text = self.store.peek(record, field).display();
            self.store
                .sessions
                .insert((record, field), TextSession::new(&text));
        }
        self.store
            .sessions
            .get_mut(&(record, field))
            .expect("inserted above")
    }

    /// A local text edit of a field: the session applies it, its text becomes the cell's
    /// overlay, and every other view of the field is marked in this turn (`02b` §4.2). It is a
    /// step of the text's history (C-125).
    pub fn edit_text(
        &mut self,
        record: RecordId,
        field: FieldId,
        at: usize,
        delete: usize,
        insert: &str,
    ) -> bool {
        self.edit_text_as(record, field, at, delete, insert, true)
    }

    /// An undo or a redo of a field's text (`TextSession::undo_edit`, `redo_edit`): an edit like
    /// [`World::edit_text`] that is not a new step of its history (C-125).
    pub fn edit_text_from_history(
        &mut self,
        record: RecordId,
        field: FieldId,
        at: usize,
        delete: usize,
        insert: &str,
    ) -> bool {
        self.edit_text_as(record, field, at, delete, insert, false)
    }

    fn edit_text_as(
        &mut self,
        record: RecordId,
        field: FieldId,
        at: usize,
        delete: usize,
        insert: &str,
        step: bool,
    ) -> bool {
        let now = lince_wire::now_ns();
        let s = self.session(record, field);
        let was_dirty = matches!(s.status, SaveStatus::Dirty { .. });
        let op = if step {
            s.apply_local(at, delete, insert, now)
        } else {
            s.apply_history(at, delete, insert, now)
        };
        if op.is_none() {
            return false;
        }
        let text: Arc<str> = Arc::from(s.text.as_str());
        let e = self.store.records.entry(record).or_default();
        e.cell_mut(field).overlay = Some(Overlay {
            value: Value::Text(text),
            by: OverlayBy::Session,
        });
        self.notify_cell(record, field);
        self.remote_cursors_follow(record, field, at, delete, insert.len());
        if !was_dirty {
            self.session_status_changed(record, field);
        }
        true
    }

    /// Queues the operations made in this turn: they leave in the turn they are made (no
    /// debounce beyond the turn, `05f` §9).
    pub fn flush_text_ops(&mut self) {
        let mut reqs = Vec::new();
        for (&(record, field), s) in self.store.sessions.iter_mut() {
            let ops = s.take_unsent();
            if let Some(first) = ops.first() {
                reqs.push(Request::TextOps {
                    record,
                    field,
                    from: first.seq,
                    ops: ops.into(),
                });
            }
        }
        reqs.sort_by_key(|r| match r {
            Request::TextOps { record, field, .. } => (*record, *field),
            _ => (0, 0),
        });
        self.store.out.extend(reqs);
    }

    /// Only readers of this field rerun when its save state changes.
    pub fn save_status_tracked(&mut self, record: RecordId, field: FieldId) -> SaveStatus {
        let cell = self
            .store
            .records
            .entry(record)
            .or_default()
            .cell_mut(field);
        let sig = match cell.save_signal {
            Some(sig) => sig,
            None => {
                let scope = self.store_scope();
                let sig = self.within(scope, |w| w.signal(())).id;
                self.store
                    .records
                    .entry(record)
                    .or_default()
                    .cell_mut(field)
                    .save_signal = Some(sig);
                sig
            }
        };
        self.track_signal(sig);
        self.save_status(record, field)
    }

    fn session_status_changed(&mut self, record: RecordId, field: FieldId) {
        let sig = self.store.records.get(&record).and_then(|entry| {
            entry
                .find(field)
                .ok()
                .and_then(|i| entry.cells[i].save_signal)
        });
        if let Some(sig) = sig {
            self.notify(sig);
        }
    }

    fn scalar_dirty_since(&self, record: RecordId, field: FieldId) -> u64 {
        match self.save_status(record, field) {
            SaveStatus::Dirty { since_ns } => since_ns,
            _ => lince_wire::now_ns(),
        }
    }

    /// The save state of a field (`05f` §9): its text session's, or its newest scalar edit's
    /// (sent: "Saving locally…"; journaled: "Saved locally · syncing…"; applied: "Saved"; or the
    /// error).
    pub fn save_status(&self, record: RecordId, field: FieldId) -> SaveStatus {
        if let Some(s) = self.store.sessions.get(&(record, field)) {
            return s.status.clone();
        }
        if let Some(Overlay {
            by: OverlayBy::Mutation(id),
            ..
        }) = self
            .store
            .records
            .get(&record)
            .and_then(|e| e.find(field).ok().and_then(|i| e.cells[i].overlay.as_ref()))
            && let Some(m) = self.store.pending.iter().rev().find(|m| m.id == *id)
        {
            return if m.journaled {
                SaveStatus::Journaled
            } else {
                SaveStatus::Dirty {
                    since_ns: m.since_ns,
                }
            };
        }
        match self.store.errors.get(&(record, field)) {
            Some(e) => SaveStatus::Failed(e.clone()),
            None => SaveStatus::Clean,
        }
    }

    /// The signal a subscription marks, made on first use (before or after `subscribe`).
    fn sub_signal(&mut self, sub: SubId) -> SignalId {
        if let Some(s) = self.store.subs.get(&sub) {
            return s.signal;
        }
        if let Some(&s) = self.store.early.get(&sub) {
            return s;
        }
        let scope = self.store_scope();
        let s = self.within(scope, |w| w.signal(())).id;
        self.store.early.insert(sub, s);
        s
    }

    /// Opens a subscription: the request goes to the backend; rows arrive as a snapshot. Opening
    /// one that is open issues it again from nothing (its owner stays) — or, for one that keeps
    /// its rows ([`World::keep_rows_on_reissue`]), with the previous answer shown until the new
    /// one lands.
    pub fn subscribe(&mut self, sub: SubId, query: Arc<str>, demand: SubDemand) {
        self.issue_query(None, sub, query, demand);
    }

    fn issue_query(
        &mut self,
        owner: Option<lince_wire::ItemId>,
        sub: SubId,
        query: Arc<str>,
        demand: SubDemand,
    ) {
        let signal = self.sub_signal(sub);
        self.store.early.remove(&sub);
        let keep = self.store.keep_rows.contains(&sub);
        let fresh = SubState {
            rev: 0,
            keys: Vec::new(),
            records: FxHashMap::default(),
            total: 0,
            ops: Vec::new(),
            signal,
            catching_up: false,
            closed: None,
            groups: None,
            query: query.clone(),
            demand: demand.clone(),
            owner: None,
            pause_with_rows: false,
            paused: false,
            reissued: false,
        };
        match self.store.subs.get_mut(&sub) {
            Some(s) if keep => {
                s.query = query.clone();
                s.demand = demand.clone();
                s.closed = None;
                s.catching_up = false;
                s.paused = false;
                s.reissued = true;
                self.notify(signal);
            }
            Some(s) => {
                let had_rows = !s.keys.is_empty();
                *s = SubState {
                    owner: s.owner,
                    pause_with_rows: s.pause_with_rows,
                    ..fresh
                };
                if had_rows {
                    self.notify(signal);
                }
            }
            None => {
                self.store.subs.insert(sub, fresh);
            }
        }
        self.queue_request(owner, Request::Subscribe { sub, query, demand });
    }

    /// Subscription `sub` keeps showing its rows when it is issued again — a window that slides,
    /// a filter being typed — until the new answer lands, instead of showing nothing meanwhile
    /// (C-124); `SubState::reissued` says a newer answer is on its way. For the subscription's
    /// life, across re-issues; it may be set before the subscription is opened.
    pub fn keep_rows_on_reissue(&mut self, sub: SubId) {
        self.store.keep_rows.insert(sub);
    }

    /// A subscription id of Content's own range ([`OWN_SUBS`]), never used before: for a query a
    /// component part opens itself.
    pub fn own_sub(&mut self) -> SubId {
        let s = self.store.next_own_sub;
        self.store.next_own_sub = s.wrapping_add(1).max(OWN_SUBS);
        s
    }

    /// The Record a subscription's row stands for, when the row arrived in full.
    pub fn sub_record(&self, sub: SubId, key: RowKey) -> Option<RecordId> {
        self.store.subs.get(&sub)?.records.get(&key).copied()
    }

    /// Opens `item`'s data (`05ah` step 3): a subscription that belongs to the item. It is
    /// paused while the item is released (no rows, nothing live) and resumed when the item is
    /// built again and opens it again; it ends when the item is removed ([`World::remove_item`]).
    /// With the query it is already open with, nothing is sent (a subscription someone else
    /// opened stays theirs); with another query it is issued again ("Use Protein").
    pub fn open_query(
        &mut self,
        item: lince_wire::ItemId,
        sub: SubId,
        query: Arc<str>,
        demand: SubDemand,
    ) {
        self.own_query(item, sub, query, demand, true);
    }

    /// Opens a subscription that stays live as long as `item` exists, built or not, and ends
    /// when it is removed: an Area whose cards show its rows while the Area's own box is not
    /// shown (C-50). Otherwise as [`World::open_query`].
    pub fn hold_query(
        &mut self,
        item: lince_wire::ItemId,
        sub: SubId,
        query: Arc<str>,
        demand: SubDemand,
    ) {
        self.own_query(item, sub, query, demand, false);
    }

    fn own_query(
        &mut self,
        item: lince_wire::ItemId,
        sub: SubId,
        query: Arc<str>,
        demand: SubDemand,
        pause_with_rows: bool,
    ) {
        match self.store.subs.get_mut(&sub) {
            Some(s) if s.query == query => {
                if s.paused {
                    s.paused = false;
                    let demand = s.demand.clone();
                    self.store.out.push(Request::SetDemand { sub, demand });
                }
            }
            Some(_) => self.issue_query(Some(item), sub, query, demand),
            None => {
                self.issue_query(Some(item), sub, query, demand);
                if let Some(s) = self.store.subs.get_mut(&sub) {
                    s.owner = Some(item);
                    s.pause_with_rows = pause_with_rows;
                }
            }
        }
    }

    /// Ends a subscription: the backend stops, and its rows go from the store's index.
    pub fn unsubscribe(&mut self, sub: SubId) {
        self.store.keep_rows.remove(&sub);
        if let Some(s) = self.store.subs.remove(&sub) {
            self.store.early.insert(sub, s.signal);
            self.notify(s.signal);
            self.store.out.push(Request::Unsubscribe { sub });
        }
    }

    /// Pauses (or resumes) the subscriptions `item` owns: nothing live while it has no rows.
    pub(crate) fn pause_owned(&mut self, item: lince_wire::ItemId, paused: bool) {
        let mut out = Vec::new();
        for (&sub, s) in self.store.subs.iter_mut() {
            if s.owner == Some(item) && s.pause_with_rows && s.paused != paused {
                s.paused = paused;
                out.push(Request::SetDemand {
                    sub,
                    demand: SubDemand {
                        live: !paused,
                        ..s.demand.clone()
                    },
                });
            }
        }
        out.sort_by_key(|r| match r {
            Request::SetDemand { sub, .. } => *sub,
            _ => 0,
        });
        self.store.out.extend(out);
    }

    /// Row keys of a subscription, tracked.
    pub fn sub_keys(&mut self, sub: SubId) -> Vec<RowKey> {
        let sig = self.sub_signal(sub);
        self.track_signal(sig);
        self.store
            .subs
            .get(&sub)
            .map(|s| s.keys.clone())
            .unwrap_or_default()
    }

    /// Takes the membership operations a query host has not applied yet.
    pub fn take_ops(&mut self, sub: SubId) -> Vec<ListOp> {
        self.store
            .subs
            .get_mut(&sub)
            .map(|s| std::mem::take(&mut s.ops))
            .unwrap_or_default()
    }

    fn apply_snapshot(&mut self, sn: &Snapshot) {
        let Some(s) = self.store.subs.get_mut(&sn.sub) else {
            return;
        };
        let old = std::mem::take(&mut s.keys);
        s.ops.push(ListOp::Splice {
            at: 0,
            remove: old.len() as u32,
            insert: sn.keys.clone(),
        });
        s.keys = sn.keys.to_vec();
        s.rev = sn.rev;
        s.total = sn.total;
        s.catching_up = false;
        s.reissued = false;
        self.store.acked.push((sn.sub, sn.rev));
        let Some(s) = self.store.subs.get_mut(&sn.sub) else {
            return;
        };
        for r in sn.rows.iter() {
            s.records.insert(r.key, r.record);
        }
        let sig = s.signal;
        for r in sn.rows.iter() {
            self.upsert_row(r);
        }
        self.notify(sig);
    }

    fn apply_delta(&mut self, d: &Delta) {
        let Some(s) = self.store.subs.get_mut(&d.sub) else {
            return;
        };
        if d.base != s.rev {
            if !s.catching_up {
                s.catching_up = true;
                self.store.stats.resyncs += 1;
                self.store.out.push(Request::Resync { sub: d.sub });
            }
            return;
        }
        let mut rows: Vec<Row> = Vec::new();
        for op in &d.list {
            match op {
                ListOp::Insert { at, key, row } => {
                    let at = (*at as usize).min(s.keys.len());
                    s.keys.insert(at, *key);
                    if let Some(r) = row {
                        s.records.insert(*key, r.record);
                        rows.push((**r).clone());
                    }
                }
                ListOp::Remove { at } => {
                    if (*at as usize) < s.keys.len() {
                        let k = s.keys.remove(*at as usize);
                        s.records.remove(&k);
                    }
                }
                ListOp::Move { from, to } => {
                    if (*from as usize) < s.keys.len() {
                        let k = s.keys.remove(*from as usize);
                        let to = (*to as usize).min(s.keys.len());
                        s.keys.insert(to, k);
                    }
                }
                ListOp::Splice { at, remove, insert } => {
                    let at = (*at as usize).min(s.keys.len());
                    let end = (at + *remove as usize).min(s.keys.len());
                    s.keys.splice(at..end, insert.iter().copied());
                }
            }
            s.ops.push(op.clone());
        }
        s.rev = d.rev;
        s.total = d.total;
        let sig = s.signal;
        let membership = !d.list.is_empty();
        self.store.acked.push((d.sub, d.rev));
        for r in &rows {
            self.upsert_row(r);
        }
        for p in &d.patches {
            self.store_patch(p);
        }
        if membership {
            self.notify(sig);
        }
    }

    /// Applies one message from the backend (`02b` §5.2 `drain_bus`).
    pub fn apply_envelope(&mut self, env: &Envelope) {
        match &env.body {
            Body::Snapshot(sn) => self.apply_snapshot(sn),
            Body::Delta(d) => self.apply_delta(d),
            Body::Receipt(Receipt::Mutation { id, result }) => {
                if self.store.runs.knows(*id) {
                    let state = match result {
                        Ok(_) => crate::runs::RunState::Done(None),
                        Err(why) => crate::runs::RunState::Failed(why.clone()),
                    };
                    self.run_ended(*id, state);
                    return;
                }
                self.on_mutation_receipt(*id, result, None);
            }
            Body::Receipt(Receipt::Done { id, result }) => {
                let state = match result {
                    Ok(reply) => crate::runs::RunState::Done(reply.clone()),
                    Err(why) => crate::runs::RunState::Failed(why.clone()),
                };
                if self.run_ended(*id, state) {
                    return;
                }
                if matches!(
                    self.store.receipt_states.get(id),
                    Some((ReceiptState::Pending | ReceiptState::Journaled, _))
                ) {
                    let (ok, reply) = match result {
                        Ok(reply) => (
                            Ok(crate::bus::MutationOk {
                                record_rev: 0,
                                warnings: Vec::new(),
                                created: None,
                            }),
                            reply.clone(),
                        ),
                        Err(why) => (Err(why.clone()), None),
                    };
                    self.on_mutation_receipt(*id, &ok, reply);
                } else {
                    self.store.runs.stats.dropped += 1;
                }
            }
            Body::Receipt(Receipt::Stopped { id, partial }) => {
                if !self.run_ended(*id, crate::runs::RunState::Stopped(partial.clone())) {
                    self.store.runs.stats.dropped += 1;
                }
            }
            Body::Progress { id, progress } => self.run_progress(*id, progress),
            Body::Receipt(Receipt::MutationJournaled { id }) => {
                if let Some(m) = self.store.pending.iter_mut().find(|m| m.id == *id) {
                    m.journaled = true;
                    let (record, field) = (m.record, m.field);
                    self.session_status_changed(record, field);
                }
                if matches!(
                    self.store.receipt_states.get(id),
                    Some((ReceiptState::Pending, _))
                ) {
                    self.set_receipt_state(*id, ReceiptState::Journaled);
                }
            }
            Body::Fetched { id, result } => {
                if let Some(answer) = self.store.fetched.get_mut(id) {
                    *answer = Some(result.clone());
                    self.store.landed.push(*id);
                    if let Some(s) = self.store.fetch_sig {
                        self.notify(s);
                    }
                }
            }
            Body::Groups { sub, groups } => {
                if let Some(s) = self.store.subs.get_mut(sub) {
                    s.groups = Some(groups.clone());
                    let sig = s.signal;
                    self.notify(sig);
                }
            }
            Body::Receipt(Receipt::Journaled {
                record,
                field,
                through,
            }) => {
                if let Some(s) = self.store.sessions.get_mut(&(*record, *field)) {
                    s.on_journaled(*through);
                }
                self.session_status_changed(*record, *field);
            }
            Body::Receipt(Receipt::TextFailed {
                record,
                field,
                through,
                reason,
            }) => {
                if let Some(session) = self.store.sessions.get_mut(&(*record, *field))
                    && *through > session.synced
                {
                    session.on_failed(*through, reason);
                    self.session_status_changed(*record, *field);
                }
            }
            Body::Receipt(Receipt::Synced {
                record,
                field,
                through,
            }) => {
                if let Some(s) = self.store.sessions.get_mut(&(*record, *field)) {
                    s.on_synced(*through);
                    if s.outbox.is_empty() && s.status == SaveStatus::Clean {
                        let text: Arc<str> = Arc::from(s.text.as_str());
                        let e = self.store.records.entry(*record).or_default();
                        let c = e.cell_mut(*field);
                        c.confirmed = Value::Text(text);
                        c.overlay = None;
                    }
                }
                self.session_status_changed(*record, *field);
            }
            Body::Receipt(Receipt::Draft {
                record,
                field,
                text,
            }) => {
                self.session(*record, *field).loaded(text);
                self.draft_loaded(*record, *field, text.clone());
            }
            Body::TextOps { record, field, ops } => {
                let key = (*record, *field);
                if let Some(s) = self.store.sessions.get_mut(&key) {
                    for op in ops.iter() {
                        s.apply_remote(op.at as usize, op.delete as usize, &op.insert);
                    }
                    let text: Arc<str> = Arc::from(s.text.as_str());
                    let e = self.store.records.entry(*record).or_default();
                    e.cell_mut(*field).overlay = Some(Overlay {
                        value: Value::Text(text),
                        by: OverlayBy::Session,
                    });
                } else {
                    let mut text = self.store.peek(*record, *field).display().to_string();
                    for op in ops.iter() {
                        let (a, d) = (op.at as usize, op.delete as usize);
                        if text.is_char_boundary(a)
                            && a + d <= text.len()
                            && text.is_char_boundary(a + d)
                        {
                            text.replace_range(a..a + d, &op.insert);
                        }
                    }
                    let e = self.store.records.entry(*record).or_default();
                    e.cell_mut(*field).confirmed = Value::Text(text.into());
                }
                self.notify_cell(*record, *field);
            }
            Body::RemoteCursors {
                record,
                field,
                cursors,
            } => self.set_remote_cursors(*record, *field, cursors.to_vec()),
            Body::Summary { record, title, rev } => {
                self.summary_title(*record, title.clone(), *rev);
            }
            Body::Receipt(Receipt::Saved { id, outcome }) => {
                let state = match outcome {
                    crate::bus::SaveOutcome::Accepted { .. } => ReceiptState::Accepted {
                        created: None,
                        warnings: Arc::from([]),
                        reply: None,
                    },
                    crate::bus::SaveOutcome::Changed(m)
                    | crate::bus::SaveOutcome::Refused(m)
                    | crate::bus::SaveOutcome::Failed(m) => ReceiptState::Refused(m.clone()),
                };
                self.set_receipt_state(*id, state);
                if let Some(SavedWaiter(f)) = self.store.saved_waiters.remove(id) {
                    f(self, outcome.clone());
                }
            }
            Body::Closed { sub, reason } => {
                if let Some(s) = self.store.subs.get_mut(sub) {
                    s.closed = Some(reason.clone());
                    let sig = s.signal;
                    self.notify(sig);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bus::*;
    use crate::reactive::RtExt;
    use crate::world::tests::world;
    use smallvec::smallvec;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    const TITLE: FieldId = 1;
    const QTY: FieldId = 2;

    fn row(record: RecordId, title: &str, qty: i64, rev: u64) -> Row {
        Row {
            key: record,
            record,
            rev,
            values: smallvec![(TITLE, Value::Text(title.into())), (QTY, Value::Int(qty))],
        }
    }

    #[test]
    fn a_field_names_its_readers_and_unchanged_values_mark_nothing() {
        let mut w = world();
        w.subscribe(
            7,
            "tasks".into(),
            SubDemand {
                live: true,
                window: 0..200,
                fields: Arc::from(vec![TITLE, QTY]),
                keys_only: false,
            },
        );
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Snapshot(Box::new(Snapshot {
                sub: 7,
                rev: 5530,
                total: 2,
                keys: Arc::from(vec![10, 11]),
                window: 0..2,
                rows: Arc::from(vec![
                    row(10, "Buy milk", -1, 88),
                    row(11, "Call the plumber", 0, 40),
                ]),
            })),
        });
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s2 = seen.clone();
        w.effect(move |w| {
            let t = w.cell(10, TITLE).display();
            s2.borrow_mut().push(t);
        });
        w.flush();
        assert_eq!(w.rt.readers(w.store.signal_of(10, TITLE).unwrap()).len(), 1);
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Delta(Box::new(Delta {
                sub: 7,
                base: 5530,
                rev: 5531,
                total: 2,
                list: smallvec![],
                patches: smallvec![Patch {
                    record: 10,
                    rev: 89,
                    field: TITLE,
                    value: Value::Text("Buy milk".into())
                }],
            })),
        });
        assert_eq!(w.flush(), 0);
        w.apply_envelope(&Envelope {
            stamp: 3,
            body: Body::Delta(Box::new(Delta {
                sub: 7,
                base: 5531,
                rev: 5532,
                total: 2,
                list: smallvec![],
                patches: smallvec![Patch {
                    record: 10,
                    rev: 90,
                    field: TITLE,
                    value: Value::Text("Buy oat milk".into())
                }],
            })),
        });
        assert_eq!(w.flush(), 1);
        assert_eq!(seen.borrow().last().map(|s| &**s), Some("Buy oat milk"));
        w.apply_envelope(&Envelope {
            stamp: 4,
            body: Body::Delta(Box::new(Delta {
                sub: 7,
                base: 1,
                rev: 2,
                total: 2,
                list: smallvec![],
                patches: smallvec![Patch {
                    record: 10,
                    rev: 91,
                    field: TITLE,
                    value: Value::Text("x".into())
                }],
            })),
        });
        assert_eq!(w.store.peek(10, TITLE), Value::Text("Buy oat milk".into()));
        assert!(w.store.out.contains(&Request::Resync { sub: 7 }));
        assert_eq!(w.store.stats.resyncs, 1);
    }

    /// The overlay model (`02b` §4.6): mutations m1, m2 on one field; receipts in order; a delta
    /// at any time; errors.
    #[test]
    fn overlays_unwind_with_interleaved_receipts_deltas_and_errors() {
        let mut w = world();
        w.store_patch(&Patch {
            record: 1,
            rev: 88,
            field: QTY,
            value: Value::Int(-1),
        });
        let m1 = w.mutate(1, QTY, Value::Int(-4));
        assert_eq!(w.store.peek(1, QTY), Value::Int(-4), "echoed at once");
        let m2 = w.mutate(1, QTY, Value::Int(-2));
        w.store_patch(&Patch {
            record: 1,
            rev: 89,
            field: QTY,
            value: Value::Int(7),
        });
        assert_eq!(w.store.peek(1, QTY), Value::Int(-2));
        assert_eq!(w.store.confirmed(1, QTY), Value::Int(7));
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Mutation {
                id: m1,
                result: Ok(MutationOk {
                    record_rev: 90,
                    warnings: vec![],
                    created: None,
                }),
            }),
        });
        assert_eq!(w.store.peek(1, QTY), Value::Int(-2));
        assert!(w.store.has_overlay(1, QTY));
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Receipt(Receipt::Mutation {
                id: m2,
                result: Err("No permission".into()),
            }),
        });
        assert!(!w.store.has_overlay(1, QTY));
        assert_eq!(w.store.peek(1, QTY), Value::Int(7));
        assert_eq!(w.store.messages.last().map(|m| &**m), Some("No permission"));
        assert_eq!(w.store.pending_mutations(), 0);
        let m3 = w.mutate(1, QTY, Value::Int(0));
        let reads = Rc::new(RefCell::new(0));
        let r2 = reads.clone();
        w.effect(move |w| {
            let _ = w.cell(1, QTY);
            *r2.borrow_mut() += 1;
        });
        w.apply_envelope(&Envelope {
            stamp: 3,
            body: Body::Receipt(Receipt::Mutation {
                id: m3,
                result: Ok(MutationOk {
                    record_rev: 91,
                    warnings: vec![],
                    created: None,
                }),
            }),
        });
        w.flush();
        assert_eq!(*reads.borrow(), 1, "the receipt changed nothing visible");
        assert_eq!(w.store.confirmed(1, QTY), Value::Int(0));
    }

    #[test]
    fn text_edits_echo_to_every_view_and_leave_in_the_turn() {
        let mut w = world();
        w.store_patch(&Patch {
            record: 3,
            rev: 1,
            field: TITLE,
            value: Value::Text("Buy milk".into()),
        });
        let views = Rc::new(RefCell::new(0));
        for _ in 0..2 {
            let v = views.clone();
            w.effect(move |w| {
                let _ = w.cell(3, TITLE);
                *v.borrow_mut() += 1;
            });
        }
        *views.borrow_mut() = 0;
        assert!(w.edit_text(3, TITLE, 4, 0, "oat "));
        w.flush();
        assert_eq!(
            *views.borrow(),
            2,
            "both views of the title in the same turn"
        );
        assert_eq!(w.store.peek(3, TITLE), Value::Text("Buy oat milk".into()));
        w.flush_text_ops();
        assert!(matches!(
            w.store.out.last(),
            Some(Request::TextOps {
                record: 3,
                field: TITLE,
                from: 1,
                ..
            })
        ));
        assert_eq!(w.save_status(3, TITLE).label(), "Saving locally…");
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Journaled {
                record: 3,
                field: TITLE,
                through: 1,
            }),
        });
        assert_eq!(w.save_status(3, TITLE).label(), "Saved locally · syncing…");
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Receipt(Receipt::Synced {
                record: 3,
                field: TITLE,
                through: 1,
            }),
        });
        assert_eq!(w.save_status(3, TITLE).label(), "Saved");
        assert_eq!(
            w.store.confirmed(3, TITLE),
            Value::Text("Buy oat milk".into())
        );
    }

    /// Boards' C1 and C2: where a mutation stands is a tracked read, with the Record a creation
    /// or an action made; an action is a request of its own.
    #[test]
    fn receipts_are_tracked_states_with_the_created_record() {
        let mut w = world();
        let id = w.action(
            Some(7),
            r#"{"AddAssertion":{"target":"r7","concept":"dep"}}"#,
        );
        assert!(
            matches!(w.store.out.last(), Some(Request::Action { id: i, record: Some(7), action }) if *i == id && action.contains("AddAssertion"))
        );
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s2 = seen.clone();
        w.effect(move |w| {
            let st = w.receipt(id);
            s2.borrow_mut().push(st);
        });
        assert_eq!(
            seen.borrow().last().cloned().flatten(),
            Some(crate::store::ReceiptState::Pending)
        );
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::MutationJournaled { id }),
        });
        w.flush();
        assert_eq!(
            seen.borrow().last().cloned().flatten(),
            Some(crate::store::ReceiptState::Journaled)
        );
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Receipt(Receipt::Mutation {
                id,
                result: Ok(MutationOk {
                    record_rev: 3,
                    warnings: vec!["noted".into()],
                    created: Some(42),
                }),
            }),
        });
        w.flush();
        assert_eq!(
            seen.borrow().last().cloned().flatten(),
            Some(crate::store::ReceiptState::Accepted {
                created: Some(42),
                warnings: Arc::from(vec![Arc::<str>::from("noted")]),
                reply: None
            })
        );
        let id2 = w.create_record(vec![(TITLE, Value::Text("x".into()))]);
        w.apply_envelope(&Envelope {
            stamp: 3,
            body: Body::Receipt(Receipt::Mutation {
                id: id2,
                result: Err("no".into()),
            }),
        });
        assert_eq!(
            w.receipt(id2),
            Some(crate::store::ReceiptState::Refused("no".into()))
        );
        w.prune_receipts(1_000);
        assert_eq!(w.receipt(id2), None, "final states go after 64 turns");
    }

    /// C-124: a subscription that keeps its rows shows the previous answer while it is issued
    /// again (a window that slides), a change of that answer still in flight applies, and the new
    /// answer replaces it whole; without the option it shows nothing meanwhile.
    #[test]
    fn a_reissued_subscription_keeps_its_rows_until_the_new_answer_when_asked() {
        let mut w = world();
        let demand = SubDemand {
            live: true,
            window: 0..200,
            fields: Arc::from(vec![TITLE, QTY]),
            keys_only: false,
        };
        let snap = |sub: SubId, rev: u64, keys: Vec<RowKey>| Envelope {
            stamp: rev,
            body: Body::Snapshot(Box::new(Snapshot {
                sub,
                rev,
                total: keys.len() as u32,
                keys: Arc::from(keys.clone()),
                window: 0..keys.len() as u32,
                rows: Arc::from(
                    keys.iter()
                        .map(|k| row(*k, "x", 0, rev))
                        .collect::<Vec<_>>(),
                ),
            })),
        };
        w.keep_rows_on_reissue(7);
        w.subscribe(7, "window 09:00".into(), demand.clone());
        w.apply_envelope(&snap(7, 5, vec![10, 11]));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s2 = seen.clone();
        w.effect(move |w| {
            let k = w.sub_keys(7);
            s2.borrow_mut().push(k);
        });
        w.take_ops(7);
        w.subscribe(7, "window 09:05".into(), demand.clone());
        w.flush();
        assert_eq!(
            seen.borrow().last().cloned(),
            Some(vec![10, 11]),
            "the previous answer stays"
        );
        assert!(w.store.subs[&7].reissued);
        assert!(
            matches!(w.store.out.last(), Some(Request::Subscribe { sub: 7, query, .. }) if &**query == "window 09:05")
        );
        w.apply_envelope(&Envelope {
            stamp: 6,
            body: Body::Delta(Box::new(Delta {
                sub: 7,
                base: 5,
                rev: 6,
                total: 1,
                list: smallvec![ListOp::Remove { at: 1 }],
                patches: smallvec![],
            })),
        });
        w.flush();
        assert_eq!(seen.borrow().last().cloned(), Some(vec![10]));
        assert_eq!(w.store.stats.resyncs, 0);
        w.take_ops(7);
        w.apply_envelope(&snap(7, 1, vec![12, 13]));
        w.flush();
        assert_eq!(seen.borrow().last().cloned(), Some(vec![12, 13]));
        assert!(!w.store.subs[&7].reissued);
        assert_eq!(
            w.take_ops(7),
            vec![ListOp::Splice {
                at: 0,
                remove: 1,
                insert: Arc::from(vec![12, 13])
            }]
        );
        w.subscribe(8, "window 09:00".into(), demand.clone());
        w.apply_envelope(&snap(8, 5, vec![20]));
        w.subscribe(8, "window 09:05".into(), demand);
        assert!(w.sub_keys(8).is_empty());
        assert!(!w.store.subs[&8].reissued);
    }

    /// Fetches: asked, answered with shared bytes, forgotten when taken or no longer wanted.
    #[test]
    fn a_fetch_is_answered_with_shared_bytes_or_cancelled() {
        let mut w = world();
        let id = w.fetch("files/photo.png", 64 << 20);
        assert!(
            matches!(w.store.out.last(), Some(Request::Fetch { id: i, source, max_bytes }) if *i == id && &**source == "files/photo.png" && *max_bytes == 64 << 20)
        );
        assert_eq!(w.fetched(id), None, "on its way");
        let bytes: Arc<[u8]> = Arc::from(vec![1u8, 2, 3]);
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Fetched {
                id,
                result: Ok(bytes.clone()),
            },
        });
        assert_eq!(w.fetched(id), Some(Ok(bytes)));
        w.cancel_fetch(id);
        assert!(
            !w.store
                .out
                .iter()
                .any(|r| matches!(r, Request::CancelFetch { .. })),
            "answered: nothing to cancel"
        );
        let id2 = w.fetch("https://example.org/a.jpg", 4 << 20);
        w.cancel_fetch(id2);
        assert!(matches!(w.store.out.last(), Some(Request::CancelFetch { id: i }) if *i == id2));
        w.apply_envelope(&Envelope {
            stamp: 2,
            body: Body::Fetched {
                id: id2,
                result: Err("gone".into()),
            },
        });
        assert_eq!(w.fetched(id2), None);
    }
}
