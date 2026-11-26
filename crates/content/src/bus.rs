//! The backend boundary as Content sees it (`02b` Part 5, `05f`, `04c` C13).
//!
//! **Interim** (DECISIONS.md C-20): the design puts these types in a `bus` crate shared with the
//! backend (`05x`). Until the backend-boundary workstream makes it, Content defines its input
//! here; the Program workstream feeds it. Everything is passed by reference (`Arc`): rows are
//! shared, never copied.

use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::ops::Range;
use std::sync::Arc;

pub type RecordId = u64;
pub type FieldId = u32;
pub type SubId = u32;
pub type MutationId = u64;
/// A fetch of a resource's bytes.
pub type FetchId = u64;
/// A row of a result. Usually the Record id, but a Record that appears twice in a result has
/// two rows (`05ah` #17).
pub type RowKey = u64;

/// A field value (`02b` §4.1 `FieldSlot::confirmed`).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Arc<str>),
    /// Days since 1970-01-01.
    Date(i32),
    Ids(Arc<[RecordId]>),
}

impl Value {
    /// The value as text for display. Large integers keep every digit (`05ah` #18).
    pub fn display(&self) -> Arc<str> {
        match self {
            Value::None => Arc::from(""),
            Value::Bool(b) => Arc::from(if *b { "yes" } else { "no" }),
            Value::Int(i) => Arc::from(i.to_string().replace('-', "\u{2212}")),
            Value::Float(f) => Arc::from(f.to_string().replace('-', "\u{2212}")),
            Value::Text(t) => t.clone(),
            Value::Date(d) => Arc::from(format!("day {d}")),
            Value::Ids(ids) => Arc::from(format!("{} records", ids.len())),
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            _ => None,
        }
    }
}

/// A row in full: its Record, revision and the demanded fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: RowKey,
    pub record: RecordId,
    pub rev: u64,
    pub values: SmallVec<[(FieldId, Value); 8]>,
}

/// One field of one Record changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub record: RecordId,
    pub rev: u64,
    pub field: FieldId,
    pub value: Value,
}

/// A change of a result's membership: operations, never whole lists (`02b` §4.2).
#[derive(Clone, Debug, PartialEq)]
pub enum ListOp {
    Insert { at: u32, key: RowKey, row: Option<Box<Row>> },
    Remove { at: u32 },
    Move { from: u32, to: u32 },
    Splice { at: u32, remove: u32, insert: Arc<[RowKey]> },
}

/// The first answer of a subscription, or a resynchronisation.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub sub: SubId,
    pub rev: u64,
    pub total: u32,
    pub keys: Arc<[RowKey]>,
    pub window: Range<u32>,
    pub rows: Arc<[Row]>,
}

/// A change of a result, from revision `base` to `rev` (B1: applied only if `base` is the
/// revision held).
#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    pub sub: SubId,
    pub base: u64,
    pub rev: u64,
    pub total: u32,
    pub list: SmallVec<[ListOp; 4]>,
    pub patches: SmallVec<[Patch; 8]>,
}

/// Groups of a result on two axes, ordered by the backend (`05y` §4, package D5): the titles of
/// each axis in order, and each row's group index per axis (`NO_GROUP` = u32::MAX).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Groups {
    pub x: Vec<Arc<str>>,
    pub y: Vec<Arc<str>>,
    pub cells: Arc<[(RowKey, [u32; 2])]>,
}

/// Ordered transitions (lane 1): never coalesced, dropped or reordered.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Receipt {
    /// The edit is in the journal (saved locally); its applied result follows.
    MutationJournaled { id: MutationId },
    Mutation { id: MutationId, result: Result<MutationOk, Arc<str>> },
    /// Text operations of a session are on disk up to `through`.
    Journaled { record: RecordId, field: FieldId, through: u64 },
    /// ... and on every replica.
    Synced { record: RecordId, field: FieldId, through: u64 },
    /// The latest draft of a session, before which input is held (R19).
    Draft { record: RecordId, field: FieldId, text: Arc<str> },
    /// What became of a file save.
    Saved { id: MutationId, outcome: SaveOutcome },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MutationOk {
    pub record_rev: u64,
    pub warnings: Vec<Arc<str>>,
    /// The Record a creation or an action made, when it made one.
    pub created: Option<RecordId>,
}

/// A text operation of another replica.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteOp {
    pub at: u32,
    pub delete: u32,
    pub insert: Arc<str>,
}

/// One message from the backend.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Body {
    Receipt(Receipt),
    TextOps { record: RecordId, field: FieldId, ops: Arc<[RemoteOp]> },
    Snapshot(Box<Snapshot>),
    Delta(Box<Delta>),
    /// Latest-only: the title of a dormant item's Record.
    Summary { record: RecordId, title: Arc<str>, rev: u64 },
    /// The backend closed a subscription (permissions revoked, logged out).
    Closed { sub: SubId, reason: Arc<str> },
    /// The groups of a subscription's result, replaced whole, sent with the snapshot or delta
    /// that changed them (the backend arranges; Content groups itself only without one).
    Groups { sub: SubId, groups: Arc<Groups> },
    /// The bytes of a resource Content asked for ([`Request::Fetch`]), shared, or why not.
    Fetched { id: FetchId, result: Result<Arc<[u8]>, Arc<str>> },
}

/// A message with the emit order the backend assigned (lanes 1 and 2 share it, B2).
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub stamp: u64,
    pub body: Body,
}

/// What a subscription asks for (`02b` §5.1, C13).
#[derive(Clone, Debug, PartialEq)]
pub struct SubDemand {
    pub live: bool,
    /// Rows wanted in full; outside it, keys only.
    pub window: Range<u32>,
    pub fields: Arc<[FieldId]>,
    pub keys_only: bool,
}

/// Interface → backend.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Request {
    Subscribe { sub: SubId, query: Arc<str>, demand: SubDemand },
    SetDemand { sub: SubId, demand: SubDemand },
    Unsubscribe { sub: SubId },
    Resync { sub: SubId },
    Mutate { id: MutationId, record: RecordId, field: FieldId, value: Value, base_rev: u64 },
    /// One edit of an Area's rule (`05f` §8: quantity and concepts in one edit): the quantity
    /// change was already applied as an overlay under the same id.
    Change { id: MutationId, record: RecordId, quantity: Option<(FieldId, Value)>, assert: Arc<[String]>, retract: Arc<[String]>, assign: Arc<[String]>, unassign: Arc<[String]>, base_rev: u64 },
    TextOps { record: RecordId, field: FieldId, from: u64, ops: Arc<[crate::text::session::TextOp]> },
    Summaries { records: Arc<[RecordId]>, watch: bool },
    /// A new Record with these values; its receipt carries the mutation id.
    Create { id: MutationId, values: Vec<(FieldId, Value)> },
    /// Deletes a Record (`05y` §6 "Delete this Record": the Record, not only its card).
    Delete { id: MutationId, record: RecordId },
    /// What is not a field write (an assertion, a thread message, an ontology change, a call):
    /// an engine action as JSON, which the Program translates. Answered like a mutation, with
    /// the Record it made in the receipt.
    Action { id: MutationId, record: Option<RecordId>, action: Arc<str> },
    /// The bytes of a resource a Record names (a stored file or blob, a URL), at most
    /// `max_bytes` (64 MiB local, 4 MiB remote: 01 §7.5). Answered with [`Body::Fetched`].
    Fetch { id: FetchId, source: Arc<str>, max_bytes: u64 },
    /// What asked for it is gone: the answer is no longer wanted.
    CancelFetch { id: FetchId },
    /// Replaces a file whole (`05u` #40). `target` is a file source as `Fetch` takes it
    /// (`files/<path>`, `file:<grant>`, `file:<grant>/<path>`: opaque text, never parsed and
    /// never a path of the machine). Written only if the file on disk still holds the bytes it
    /// was opened with: `expect` is their XXH3-64 (seed 0, [`file_stamp`]); `None` creates the file
    /// and is refused if it exists. At most 64 MiB. Answered with [`Receipt::Saved`].
    SaveFile { id: MutationId, target: Arc<str>, bytes: Arc<[u8]>, expect: Option<u64> },
}

/// What became of a [`Request::SaveFile`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Written and flushed; `hash` is the next save's `expect`.
    Accepted { hash: u64 },
    /// Not written: changed on disk since opened, removed, or exists when creating. Show the
    /// difference for review.
    Changed(Arc<str>),
    /// Not written: outside its grant, a read-only grant, over 64 MiB, not a file, or an unknown
    /// or withdrawn grant.
    Refused(Arc<str>),
    /// Writing failed (the I/O error); the file is as it was.
    Failed(Arc<str>),
}

/// The stamp a save of these bytes is guarded by: XXH3-64 with seed 0 (the Backend's).
pub fn file_stamp(bytes: &[u8]) -> u64 {
    twox_hash::XxHash3_64::oneshot(bytes)
}

/// The names of Record fields and their ids, given by the Program at start-up (the backend's
/// field numbering is interim; Content never hard-codes an id).
#[derive(Clone, Debug, Default)]
pub struct FieldCatalogue {
    by_name: FxHashMap<Arc<str>, FieldId>,
    by_id: FxHashMap<FieldId, Arc<str>>,
}

impl FieldCatalogue {
    pub fn new(pairs: &[(&str, FieldId)]) -> Self {
        let mut c = FieldCatalogue::default();
        for &(n, id) in pairs {
            c.insert(n, id);
        }
        c
    }

    pub fn insert(&mut self, name: &str, id: FieldId) {
        let name: Arc<str> = name.into();
        self.by_name.insert(name.clone(), id);
        self.by_id.insert(id, name);
    }

    /// The id of a named field ("quantity", "head", ...).
    pub fn id(&self, name: &str) -> Option<FieldId> {
        self.by_name.get(name).copied()
    }

    pub fn name(&self, id: FieldId) -> Option<&str> {
        self.by_id.get(&id).map(|s| &**s)
    }
}

/// The backend's ends of the bus as the Content thread holds them (`02b` Part 5): envelopes
/// arrive through a ring that wakes Content; requests leave through a sink after each turn.
pub struct BusEnds {
    pub rx: lince_wire::Receiver<Envelope>,
    pub req: Box<dyn FnMut(Request) + Send>,
    /// Called with (subscription, revision) after each snapshot or delta is applied: what the
    /// backend's bound of eight unacknowledged deltas reads (`02b` §5.1 `acked`, B3).
    pub acked: Option<Arc<dyn Fn(SubId, u64) + Send + Sync>>,
    /// The accessibility updates of each turn, for the adapter's thread, while attached. With a
    /// sink, Content attaches its tree at start; screen-reader actions come back as
    /// `UiEvent::Access`.
    pub access: Option<Box<dyn FnMut(accesskit::TreeUpdate) + Send>>,
    /// Actions from assistive technology, addressed to AccessKit node ids: drained each turn
    /// after input and run through the same handlers as `UiEvent::Access`.
    pub access_actions: Option<lince_wire::Receiver<accesskit::ActionRequest>>,
}

impl std::fmt::Debug for BusEnds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BusEnds").field("rx", &self.rx).finish_non_exhaustive()
    }
}

/// A bus ring into Content: the producer's `Sender::send` never blocks and wakes Content's
/// thread (the same wake its `UiEvent` ring uses). The Program makes it from
/// `ContentEnds::wake` before moving the ends to Content's thread.
pub fn bus_ring(wake: &Arc<lince_wire::Wake>, capacity: usize) -> (lince_wire::Sender<Envelope>, lince_wire::Receiver<Envelope>) {
    lince_wire::mailbox(capacity, Some(wake.clone()))
}

/// A ring of assistive-technology actions into Content, on Content's wake (like [`bus_ring`]).
pub fn access_ring(wake: &Arc<lince_wire::Wake>, capacity: usize) -> (lince_wire::Sender<accesskit::ActionRequest>, lince_wire::Receiver<accesskit::ActionRequest>) {
    lince_wire::mailbox(capacity, Some(wake.clone()))
}
