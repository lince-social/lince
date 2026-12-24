use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub mod graph;
pub mod extension;
pub mod mechanics;
mod installation;
mod migration;
pub mod stream;
mod catalogue;
pub use catalogue::Catalogue;
mod evaluate;
pub use evaluate::{Frame, Resolved, numeric};

pub type Fields<T> = BTreeMap<String, T>;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(
    description = "Arguments retain the owner's native wire format. Only the paths explicitly\nnamed by a slot can change after a user has accepted the draft."
)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub owner: String,
    pub member: String,
    pub version: u32,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub part: Vec<String>,
    #[serde(default)]
    pub args: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Domain {
    Number {
        min: f64,
        max: f64,
        unit: String,
    },
    Integer {
        min: i64,
        max: i64,
    },
    Decimal {
        min: crate::DecimalValue,
        max: crate::DecimalValue,
    },
    #[schemars(
        description = "Native Record operations use decimal strings. Keep their grant\ndistinct from an object carrying an explicit scale and value."
    )]
    DecimalText {
        min: crate::DecimalValue,
        max: crate::DecimalValue,
    },
    Boolean,
    Nullable(Box<Self>),
    Unsigned { min: u64, max: u64 },
    Real32 { min: f32, max: f32 },
    Tensor { shape: Vec<u32>, element: Box<Self> },
    Media(stream::Format),
    Variant(Fields<Self>),
    Reference { owner: String, kind: String },
    Text {
        bytes: u32,
    },
    Choice(Vec<Value>),
    List {
        max: u32,
        element: Box<Self>,
    },
    Object(Fields<Self>),
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(
    description = "JSON pointers are relative to an immutable observation frame. Arithmetic\non real channels is explicit. Exact values can go through unchanged."
)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Expr {
    Literal(Value),
    Record(Fields<Self>),
    Sequence(Vec<Self>),
    Read(String),
    Exists(String),
    If(Box<Self>, Box<Self>, Box<Self>),
    Equal(Box<Self>, Box<Self>),
    Less(Box<Self>, Box<Self>),
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
    Add(Box<Self>, Box<Self>),
    Sub(Box<Self>, Box<Self>),
    Mul(Box<Self>, Box<Self>),
    Div(Box<Self>, Box<Self>),
    SumExact(Box<Self>, Box<Self>),
    DifferenceExact(Box<Self>, Box<Self>),
    Exact(Box<Self>),
    ExactText(Box<Self>),
    EqualExact(Box<Self>, Box<Self>),
    Round(Box<Self>),
    Clamp(Box<Self>, f64, f64),
    Choose(Box<Self>, Vec<Value>),
    ToReal(Box<Self>),
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub value: Expr,
    pub domain: Domain,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub call: Call,
    #[serde(default)]
    pub when: Option<Expr>,
    #[serde(default)]
    pub slots: Fields<Slot>,
    #[serde(default)]
    pub review: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(
    description = "A provider name resolves only in the local authenticated principal's\nregistry. Neither an executable nor a socket path crosses this boundary."
)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Runtime {
    Rule,
    #[schemars(
        description = "A typed, bounded graph. Legacy drafts keep their original byte representation."
    )]
    Graph(Box<graph::Graph>),
    Model {
        artifact: String,
        inputs: Vec<Expr>,
        outputs: Vec<String>,
    },
    Service {
        provider: String,
        inputs: Vec<Expr>,
        outputs: Vec<String>,
    },
    Structured {
        provider: String,
        inputs: Fields<Expr>,
        outputs: Fields<Domain>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Wake {
    #[schemars(
        description = "Watch only these named inputs. An empty set means run on each tick."
    )]
    #[serde(default)]
    pub changes: Vec<String>,
    pub period_ms: u32,
    #[schemars(description = "A finite run count also bounds a feedback loop across owners.")]
    pub limit: u32,
    #[serde(default)]
    pub review: bool,
    #[schemars(
        description = "Keep an enabled schedule dormant until an authorized Karma Start.\nOmission preserves the signature of existing automatic schedules."
    )]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_start: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<Wake>,
    pub name: String,
    pub reads: Fields<Call>,
    pub runtime: Runtime,
    #[serde(default)]
    pub memory: Fields<Expr>,
    #[serde(default)]
    pub initial: Fields<Value>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default)]
    pub result: Option<Expr>,
    #[serde(default)]
    pub confidence_ppm: Option<Expr>,
    pub budget_ms: u32,
    #[serde(default)]
    pub karma: Vec<String>,
    #[serde(default)]
    pub fiotes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub uid: String,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Change {
    Enable,
    Pause,
    Resume,
    Release,
    Disable,
    Remove,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(
    description = "A selection is an exact owner identity. A reused screen label, a different\nowner with the same id, or a substring in an argument never selects a binding."
)]
#[serde(deny_unknown_fields)]
pub struct BindingSelection {
    pub owner: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(
    description = "A direct operator and an automation use the same draft. Management\noperations are kept outside the model's decision language."
)]
#[serde(tag = "do", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Request {
    Describe {
        #[serde(default)]
        owner: Option<String>,
        #[serde(default)]
        member: Option<String>,
    },
    Discover {
        owner: String,
        #[serde(default)]
        query: Value,
    },
    Coverage,
    #[schemars(
        description = "Publish a contract for an already attached native handler. No code\nor credentials are loaded by this request."
    )]
    RegisterOwner { attachment: String, declaration: Box<extension::Declaration> },
    WithdrawOwner { owner: String, attachment: String },
    Uses { binding: Revision },
    OutputSignal {
        binding: Revision,
        slug: String,
        head: String,
        ttl_ms: u32,
        #[serde(default)]
        minimum_confidence_ppm: u32,
        #[serde(default)]
        unit: Option<String>,
        #[schemars(
            description = "Leave both absent to expose the current stateless result as an\non-demand operand. Otherwise prepare a new revision for approval."
        )]
        #[serde(default)]
        draft: Option<Box<Draft>>,
        #[serde(default)]
        output: Option<String>,
        #[serde(default)]
        arguments: Fields<crate::karma::GeistInput>,
    },
    Rule { binding: Revision, condition: String, threshold: String, target: String,
        operation: crate::karma::GeistOperation, review: bool, ticket: String,
        #[serde(default)] inputs: Fields<crate::karma::GeistInput> },
    LinkRule { binding: Revision, rule: String, revision: i64, allow: bool },
    Read {
        call: Call,
    },
    Offer {
        call: Call,
        #[serde(default)]
        write: bool,
    },
    Plan { draft: Box<Draft> },
    Rehearse { draft: Box<Draft>, snapshot: Box<graph::Snapshot> },
    ImportBinding { document: String },
    Migrate { draft: Box<Draft>, mapping: Box<graph::Migration> },
    RevisionPlan { binding: Revision, draft: Box<Draft> },
    Switch { binding: Revision, draft: Box<Draft>, approval: String },
    Find {
        query: String,
        #[serde(default)]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selection: Option<BindingSelection>,
    },
    Retarget { draft: Box<Draft>, role: String, members: Vec<String> },
    Validate {
        draft: Box<Draft>,
    },
    Preview {
        draft: Box<Draft>,
        #[serde(default)]
        event: Value,
    },
    Install {
        draft: Box<Draft>,
        #[serde(default)]
        replace: Option<Revision>,
    },
    Change {
        binding: Revision,
        change: Change,
    },
    Invoke {
        binding: Revision,
        ticket: String,
        #[serde(default)]
        event: Value,
        #[serde(default)]
        review: bool,
    },
    Review {
        binding: Revision,
        ticket: String,
        accept: bool,
    },
    Redeliver {
        binding: Revision,
        ticket: String,
        evidence: String,
    },
    Reconcile {
        binding: Revision,
        ticket: String,
        applied: bool,
        evidence: String,
    },
    Inspect {
        binding: Revision,
    },
    History {
        binding: Revision,
        #[serde(default)]
        after: u64,
    },
    Replay {
        binding: Revision,
        ticket: String,
    },
    List,
    Provider {
        name: String,
        #[serde(default)]
        socket: Option<String>,
    },
    #[schemars(description = "The local operator provisions a private endpoint for a named user.")]
    ProviderFor {
        person: String,
        name: String,
        #[serde(default)]
        socket: Option<String>,
    },
    Train {
        operation: Value,
        #[serde(default)]
        provider: Option<String>,
    },
    Model {
        task: Value,
    },
    Site {
        branch: String,
        operation: Value,
    },
    Connect {
        program: String,
        template: String,
        target: String,
        binding: Option<crate::karma::GeistBinding>,
    },
    Trigger {
        program: String,
        ticket: String,
    },
}
