use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::ops::Range;
use std::sync::Arc;

pub type RecordId = u64;
pub type FieldId = u32;
pub type SubId = u32;
pub type MutationId = u64;
pub type FetchId = u64;
pub type RowKey = u64;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Arc<str>),
    Date(i32),
    Ids(Arc<[RecordId]>),
}

impl Value {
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

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: RowKey,
    pub record: RecordId,
    pub rev: u64,
    pub values: SmallVec<[(FieldId, Value); 8]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub record: RecordId,
    pub rev: u64,
    pub field: FieldId,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ListOp {
    Insert {
        at: u32,
        key: RowKey,
        row: Option<Box<Row>>,
    },
    Remove {
        at: u32,
    },
    Move {
        from: u32,
        to: u32,
    },
    Splice {
        at: u32,
        remove: u32,
        insert: Arc<[RowKey]>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub sub: SubId,
    pub rev: u64,
    pub total: u32,
    pub keys: Arc<[RowKey]>,
    pub window: Range<u32>,
    pub rows: Arc<[Row]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Delta {
    pub sub: SubId,
    pub base: u64,
    pub rev: u64,
    pub total: u32,
    pub list: SmallVec<[ListOp; 4]>,
    pub patches: SmallVec<[Patch; 8]>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Groups {
    pub x: Vec<Arc<str>>,
    pub y: Vec<Arc<str>>,
    pub cells: Arc<[(RowKey, [u32; 2])]>,
}

#[derive(Clone)]
pub struct Reply(Arc<dyn std::any::Any + Send + Sync>);

impl Reply {
    pub fn new<T: std::any::Any + Send + Sync>(value: T) -> Reply {
        Reply(Arc::new(value))
    }

    pub fn get<T: std::any::Any>(&self) -> Option<&T> {
        self.0.downcast_ref::<T>()
    }
}

impl PartialEq for Reply {
    fn eq(&self, o: &Reply) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub note: Option<Arc<str>>,
    pub partial: Option<Reply>,
}

impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done.min(self.total) as f64 / self.total as f64) as f32)
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Receipt {
    MutationJournaled { id: MutationId },
    Mutation {
        id: MutationId,
        result: Result<MutationOk, Arc<str>>,
    },
    Journaled {
        record: RecordId,
        field: FieldId,
        through: u64,
    },
    Synced {
        record: RecordId,
        field: FieldId,
        through: u64,
    },
    TextFailed {
        record: RecordId,
        field: FieldId,
        through: u64,
        reason: Arc<str>,
    },
    Draft {
        record: RecordId,
        field: FieldId,
        text: Arc<str>,
    },
    Saved {
        id: MutationId,
        outcome: SaveOutcome,
    },
    Done {
        id: MutationId,
        result: Result<Option<Reply>, Arc<str>>,
    },
    Stopped {
        id: MutationId,
        partial: Option<Reply>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MutationOk {
    pub record_rev: u64,
    pub warnings: Vec<Arc<str>>,
    pub created: Option<RecordId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteOp {
    pub at: u32,
    pub delete: u32,
    pub insert: Arc<str>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Body {
    Receipt(Receipt),
    TextOps {
        record: RecordId,
        field: FieldId,
        snapshot: Option<(u64, Arc<str>)>,
        ops: Arc<[RemoteOp]>,
    },
    RemoteCursors {
        record: RecordId,
        field: FieldId,
        cursors: Arc<[crate::remote_cursors::RemoteCursor]>,
    },
    Snapshot(Box<Snapshot>),
    Delta(Box<Delta>),
    Summary {
        record: RecordId,
        title: Arc<str>,
        rev: u64,
    },
    Closed {
        sub: SubId,
        reason: Arc<str>,
    },
    Groups {
        sub: SubId,
        groups: Arc<Groups>,
    },
    Fetched {
        id: FetchId,
        result: Result<Arc<[u8]>, Arc<str>>,
    },
    Progress {
        id: MutationId,
        progress: Progress,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub stamp: u64,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubDemand {
    pub live: bool,
    pub window: Range<u32>,
    pub fields: Arc<[FieldId]>,
    pub keys_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanarTransition {
    pub quantity: Value,
    pub operation: Option<lince_wire::QuantityOp>,
    pub permit: Arc<crate::place::PlanarPermit>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Request {
    Subscribe {
        sub: SubId,
        query: Arc<str>,
        demand: SubDemand,
    },
    SetDemand {
        sub: SubId,
        demand: SubDemand,
    },
    Unsubscribe {
        sub: SubId,
    },
    Resync {
        sub: SubId,
    },
    Mutate {
        id: MutationId,
        record: RecordId,
        field: FieldId,
        value: Value,
        base_rev: u64,
    },
    Released { row: u32, record: RecordId, request: String },
    Change {
        id: MutationId,
        record: RecordId,
        quantity: Option<(FieldId, Value)>,
        assert: Arc<[String]>,
        retract: Arc<[String]>,
        assign: Arc<[String]>,
        unassign: Arc<[String]>,
        base_rev: u64,
        planar: Option<PlanarTransition>,
    },
    TextOps {
        record: RecordId,
        field: FieldId,
        from: u64,
        base: Option<Arc<str>>,
        ops: Arc<[crate::text::session::TextOp]>,
    },
    Summaries {
        records: Arc<[RecordId]>,
        watch: bool,
    },
    Create {
        id: MutationId,
        values: Vec<(FieldId, Value)>,
    },
    Delete {
        id: MutationId,
        record: RecordId,
    },
    Action {
        id: MutationId,
        record: Option<RecordId>,
        action: Arc<str>,
    },
    Fetch {
        id: FetchId,
        source: Arc<str>,
        max_bytes: u64,
    },
    CancelFetch {
        id: FetchId,
    },
    SaveFile {
        id: MutationId,
        target: Arc<str>,
        bytes: Arc<[u8]>,
        expect: Option<u64>,
    },
    Run {
        id: MutationId,
        record: Option<RecordId>,
        spec: Arc<str>,
    },
    Stop {
        id: MutationId,
    },
}

pub type RouteRequest = dyn Fn(Option<&str>, Request) -> Option<Request>;
pub struct CellRoute(pub std::rc::Rc<RouteRequest>);

impl std::fmt::Debug for CellRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CellRoute")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Accepted { hash: u64 },
    Changed(Arc<str>),
    Refused(Arc<str>),
    Failed(Arc<str>),
}

pub fn file_stamp(bytes: &[u8]) -> u64 {
    twox_hash::XxHash3_64::oneshot(bytes)
}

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

    pub fn id(&self, name: &str) -> Option<FieldId> {
        self.by_name.get(name).copied()
    }

    pub fn name(&self, id: FieldId) -> Option<&str> {
        self.by_id.get(&id).map(|s| &**s)
    }
}

pub struct BusEnds {
    pub rx: lince_wire::Receiver<Envelope>,
    pub req: Box<dyn FnMut(Request) + Send>,
    pub acked: Option<Arc<dyn Fn(SubId, u64) + Send + Sync>>,
    pub access: Option<Box<dyn FnMut(accesskit::TreeUpdate) + Send>>,
    pub access_actions: Option<lince_wire::Receiver<accesskit::ActionRequest>>,
}

impl std::fmt::Debug for BusEnds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BusEnds")
            .field("rx", &self.rx)
            .finish_non_exhaustive()
    }
}

pub fn bus_ring(
    wake: &Arc<lince_wire::Wake>,
    capacity: usize,
) -> (lince_wire::Sender<Envelope>, lince_wire::Receiver<Envelope>) {
    lince_wire::mailbox(capacity, Some(wake.clone()))
}

pub fn access_ring(
    wake: &Arc<lince_wire::Wake>,
    capacity: usize,
) -> (
    lince_wire::Sender<accesskit::ActionRequest>,
    lince_wire::Receiver<accesskit::ActionRequest>,
) {
    lince_wire::mailbox(capacity, Some(wake.clone()))
}
