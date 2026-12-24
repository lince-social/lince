//! Configuration commands and status snapshots exchanged with Fiote's host.

mod people;
mod settings;

use std::{collections::BTreeMap, path::PathBuf};

use nucleus::operation::Usage;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{acp, adapters, assistant, connection};

pub use people::{
    Account, AccountState, Activity, Failure, ModelChoice, Participant, ParticipantKind,
    ProteinChoice, Recipient, RecipientMode, Repair, ThreadChoice, ThreadList, ThreadQuery,
    ThreadRow, WaitingMessage, face,
};
pub use settings::valid_effort;
pub use settings::{ProviderKind, Secret, Settings};

/// An operation sent to the Fiote configuration service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Request {
    Connections {
        record: String,
        request: connection::Request,
    },
    Activate {
        record: String,
        value: String,
        request_id: String,
    },
    CancelActivations {
        record: String,
    },
    SessionReset {
        thread: String,
    },
    AgentLogout {
        record: String,
    },
    Directory,
    AssistantDirectory {
        record: String,
        offset: usize,
        limit: usize,
    },
    AssistantSend {
        request: assistant::EntryRequest,
    },
    AssistantContinue {
        conversation: assistant::Conversation,
        request: assistant::EntryRequest,
    },
    AssistantInspect {
        request_id: String,
    },
    Delete {
        record: String,
    },
    Create {
        head: String,
    },
    InspectThread {
        thread: String,
    },
    Behavior {
        record: String,
        prompt_parent: Option<String>,
        run_assigned: bool,
    },
    WorkingDirectory {
        record: String,
        directory: PathBuf,
    },
    RefreshInstructions {
        record: String,
        thread: String,
    },
    RetryAssignment {
        record: String,
        thread: String,
    },
    AgentConfigure {
        record: String,
        config: acp::Config,
    },
    AgentOptions {
        record: String,
        config: acp::Config,
    },
    AgentSetOption {
        record: String,
        option: String,
        value: Value,
    },
    SessionOptions {
        thread: String,
    },
    SessionDirectories {
        thread: String,
        directories: Vec<PathBuf>,
    },
    SessionSetOption {
        thread: String,
        option: String,
        value: Value,
    },
    AgentDiscover {
        record: String,
        config: acp::Config,
    },
    AgentCheck {
        record: String,
        config: acp::Config,
    },
    AgentCancelLogin {
        record: String,
    },
    AgentAuthenticate {
        record: String,
        method: String,
    },
    AgentQuestionAnswer {
        record: String,
        request: String,
        answer: acp::Answer,
    },
    AgentPermission {
        record: String,
        thread: String,
        request: String,
        option: Option<String>,
    },
    OpenTools {
        record: String,
        thread: String,
    },
    CloseTools {
        record: String,
        thread: String,
    },
    Prepare {
        record: String,
    },
    Reauthenticate {
        account: String,
    },
    AccountName {
        account: String,
        name: String,
    },
    ManualModel {
        account: String,
        model: String,
    },
    RefreshModels {
        account: String,
    },
    ThreadProject {
        record: String,
        thread: String,
        directory: PathBuf,
        access: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy: Option<ProjectPolicy>,
    },
    BrowserStart {
        record: String,
        settings: Settings,
    },
    BrowserPoll {
        record: String,
    },
    BrowserCancel {
        record: String,
    },
    Inspect {
        record: String,
    },
    InspectDashboard {
        record: String,
    },
    InspectToolHistory {
        thread: String,
        message: String,
    },
    Configure {
        record: String,
        settings: Settings,
        api_key: Option<Secret>,
    },
    Stop {
        thread: String,
    },
    StopChild {
        record: String,
        thread: String,
    },
    /// Every provider account on this computer, joined across Fiotes, in `Status::accounts`.
    Accounts,
    /// Give `record` the account `account` (an [`Account::id`]) with `model`, without signing in
    /// again. An empty model keeps a usable one and says which in the reply.
    UseAccount {
        record: String,
        account: String,
        model: String,
    },
    /// Connect an account to `record`: a provider with its sign-in method, its endpoint (empty
    /// for the provider's own) and its key, when it takes one. No model is needed: the account's
    /// models are listed at once and the Fiote takes one it offers, keeping its On or Off. The
    /// reply's `saved` says which, starting with "Saved"; any other words say why it has no
    /// model yet, with the account kept.
    Connect {
        record: String,
        provider: String,
        auth_method: String,
        endpoint: String,
        api_key: Option<Secret>,
    },
    /// Star or unstar a model of an account, or make it the default for new Fiotes.
    AccountModel {
        account: String,
        model: String,
        favorite: Option<bool>,
        default: bool,
    },
    /// Stop every reply, waiting run, agent session and outside access. Accounts stay signed in.
    StopAll,
    /// The sidebar's threads, in `Status::thread_list`.
    ThreadList {
        query: ThreadQuery,
    },
    /// Pin or unpin a thread, or mark it read up to its newest message.
    ThreadMark {
        thread: String,
        #[serde(default)]
        pinned: Option<bool>,
        #[serde(default)]
        read: bool,
    },
    /// Create a thread for its first message. The thread is in `Status::opened_thread`; its
    /// recipients and choices are stored before the message is sent.
    NewThread {
        source: Option<String>,
        title: String,
        recipients: Vec<Recipient>,
        choices: Vec<ThreadChoice>,
    },
    /// The local person's standing recipients in a thread.
    Recipients {
        thread: String,
        recipients: Vec<Recipient>,
    },
    /// One Fiote's account, model, thinking and speed in one thread, from its next reply.
    ThreadChoose {
        thread: String,
        choice: ThreadChoice,
    },
    /// The local person is writing in `thread`; `false` ends it at once.
    Writing {
        thread: String,
        writing: bool,
    },
    /// End one Fiote's reply in `thread` and clear what waited for it. Other replies go on.
    StopFiote {
        thread: String,
        fiote: String,
    },
    /// Ask one Fiote again in `thread`, answering the message its last reply answered, without
    /// posting that message again. A duplicate pending request shares its reply.
    AskAgain {
        thread: String,
        fiote: String,
    },
    /// Choose Fiote `record`'s picture: a PNG, JPEG or WebP file of at most 2 MiB, which this
    /// Cell copies into its own Fiote folder and never into a synced Record. `None` clears it.
    Picture {
        record: String,
        picture: Option<PathBuf>,
    },
}

/// Fiote's settings, connections, and running activity as reported to the host.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    #[serde(default)]
    pub assistant_reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_history: Option<String>,
    pub assistant_directory: Option<assistant::Directory>,
    pub assistant_request: Option<assistant::EntryReceipt>,
    #[serde(default)]
    pub intake: Option<Intake>,
    #[serde(default)]
    pub handoffs: Vec<assistant::Handoff>,
    #[serde(default)]
    pub working_directory: WorkingDirectory,
    /// A local, speaker-specific override for this thread's native project tools.
    #[serde(default)]
    pub project: Option<Project>,
    #[serde(default)]
    pub connections: connection::Status,
    #[serde(default)]
    pub activations: Vec<Value>,
    #[serde(default)]
    pub questions: Vec<PrivateQuestion>,
    #[serde(default)]
    pub usage: Vec<Usage>,
    pub agent_session: Option<AgentSession>,
    pub session: Option<PromptSession>,
    pub behavior: Behavior,
    pub instructions: Vec<PromptSource>,
    pub instruction_error: Option<String>,
    pub fiotes: Vec<FioteChoice>,
    pub tasks: Vec<TaskSession>,
    pub agent: Option<acp::Config>,
    pub agent_info: Option<Value>,
    pub agent_activity: Vec<AgentActivity>,
    pub record: String,
    pub settings: Settings,
    pub has_key: bool,
    pub running: Vec<String>,
    pub login_url: Option<String>,
    pub login_pending: bool,
    pub providers: Vec<adapters::Descriptor>,
    pub requires_credential: bool,
    #[serde(default)]
    pub provider_diagnostics: Vec<String>,
    pub tool_connections: Vec<ToolConnection>,
    /// This computer's accounts, for `Accounts` and after any account change.
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// The sidebar's threads, for `ThreadList`.
    #[serde(default)]
    pub thread_list: Option<ThreadList>,
    /// The thread `NewThread` created.
    #[serde(default)]
    pub opened_thread: Option<String>,
    /// The Record that owns the new thread, including when the Cell chose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_source: Option<String>,
    /// The local person's standing recipients in the inspected thread.
    #[serde(default)]
    pub recipients: Vec<Recipient>,
    /// The choices the inspected thread keeps, one per Fiote.
    #[serde(default)]
    pub thread_choices: Vec<ThreadChoice>,
    /// The inspected thread's participants and what they are doing.
    #[serde(default)]
    pub participants: Vec<Participant>,
    /// The inspected thread's messages that wait for a busy Fiote, oldest first.
    #[serde(default)]
    pub waiting: Vec<WaitingMessage>,
    /// What a save changed, read back from storage, in words: "Saved", or the reason it was not.
    #[serde(default)]
    pub saved: Option<String>,
    /// The picture of the Fiote this status is about, as an absolute path to a local image
    /// file, when it has one.
    #[serde(default)]
    pub picture: Option<String>,
    /// The local person's participant id: the author of their own messages.
    #[serde(default)]
    pub me: Option<String>,
}

/// These preferences can narrow project access. They cannot grant it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectGoal {
    #[default]
    Requested,
    Investigate,
    Implement,
    Verify,
    Complete,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectBudget {
    Short,
    Focused,
    #[default]
    Standard,
}

impl ProjectBudget {
    /// Model requests, reported tokens. Summaries share the token cap.
    pub const fn limits(self) -> (usize, u64) {
        match self {
            Self::Short => (12, 50_000),
            Self::Focused => (48, 250_000),
            Self::Standard => (128, 1_000_000),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectPolicy {
    pub goal: ProjectGoal,
    pub budget: ProjectBudget,
}

/// Local project permissions. Never part of the shared conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub directory: PathBuf,
    pub access: String,
    #[serde(default)]
    pub policy: ProjectPolicy,
}

impl Project {
    pub fn effective_access(&self) -> &str {
        if self.policy.goal == ProjectGoal::Investigate {
            "read"
        } else {
            &self.access
        }
    }
}

/// The configured and resolved directory, including any resolution error.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkingDirectory {
    pub configured: PathBuf,
    pub effective: Option<PathBuf>,
    pub source: Option<String>,
    pub error: Option<String>,
}

/// Session state and options negotiated with an ACP agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    #[serde(default)]
    pub prompt_capabilities: Value,
    pub directories: Vec<PathBuf>,
    pub supports_directories: bool,
    pub thread: String,
    pub state: acp::SessionState,
    pub pending: BTreeMap<String, Value>,
    pub connected: bool,
}

/// Activity and any outstanding permission request for a thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentActivity {
    pub record: String,
    pub thread: String,
    pub title: String,
    pub permission: Option<acp::Permission>,
}

/// Tool endpoint credentials scoped to one thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolConnection {
    pub thread: String,
    pub url: String,
    pub token: Secret,
}

/// Inherited prompt configuration and assigned-work behavior.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Behavior {
    pub prompt_parent: Option<String>,
    pub run_assigned: bool,
}

/// A specific revision of a Record included in the session prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptSource {
    pub record: String,
    pub title: String,
    pub revision: String,
    pub body: String,
}

/// A Fiote offered for selection by the host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FioteChoice {
    pub record: String,
    pub title: String,
    /// The Fiote whose prompt this one's continues, when it is one of the Fiotes offered: the
    /// list shows children under their parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<DashboardState>,
}

/// Connection and activity shown in the local Fiote roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardState {
    pub ready: bool,
    pub model: Option<String>,
    pub reasoning: Option<String>,
    pub fast: bool,
    pub working: bool,
    /// The Fiote's saved On or Off. Off only stops it from answering.
    #[serde(default)]
    pub enabled: bool,
}

/// The designated intake Fiote and the state of its routing queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intake {
    pub record: String,
    pub title: String,
    pub children: usize,
    pub created_at: String,
    pub enabled: bool,
}

/// The progress of assigned work in a particular thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSession {
    pub thread: String,
    pub task: String,
    pub title: String,
    pub state: String,
    pub detail: String,
}

/// The sources pinned to a session and its optional continuation context.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSession {
    pub thread: String,
    pub sources: Vec<PromptSource>,
    pub changed: bool,
    #[serde(default)]
    pub context: Option<Value>,
}

/// An ACP question addressed to the owner, optionally scoped to a thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivateQuestion {
    pub record: String,
    pub thread: Option<String>,
    pub request: acp::QuestionRequest,
}
