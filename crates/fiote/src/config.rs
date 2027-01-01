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
        record: Option<String>,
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
        #[serde(default)]
        instructions:String,
        #[serde(default,skip_serializing_if = "Option::is_none")]
        initial_role: Option<(i64,i64)>,
    },
    InspectThread {
        thread: String,
    },
    InspectParticipant {
        thread: String,
        record: String,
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
    ProjectAccess {
        record: String,
        thread: Option<String>,
        directory: PathBuf,
        scope: ProjectScope,
        confirmed: bool,
    },
    ContextSettings {
        record: String,
        settings: Value,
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
        record: Option<String>,
    },
    SessionDirectories {
        thread: String,
        record: Option<String>,
        directories: Vec<PathBuf>,
    },
    SessionSetOption {
        thread: String,
        record: Option<String>,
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
        #[serde(default)]
        attempt: Option<String>,
    },
    BrowserCancel {
        record: String,
        #[serde(default)]
        attempt: Option<String>,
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
    Accounts,
    UseAccount {
        record: String,
        account: String,
        model: String,
    },
    Connect {
        record: String,
        provider: String,
        auth_method: String,
        endpoint: String,
        api_key: Option<Secret>,
    },
    AccountModel {
        account: String,
        model: String,
        favorite: Option<bool>,
        default: bool,
    },
    StopAll,
    ThreadList {
        query: ThreadQuery,
    },
    ThreadMove {
        thread: String,
        quantity: i8,
        #[serde(default)]
        order: Vec<String>,
    },
    ThreadMark {
        thread: String,
        #[serde(default)]
        pinned: Option<bool>,
        #[serde(default)]
        read: bool,
    },
    NewThread {
        source: Option<String>,
        title: String,
        recipients: Vec<Recipient>,
        choices: Vec<ThreadChoice>,
    },
    Recipients {
        thread: String,
        recipients: Vec<Recipient>,
    },
    ThreadChoose {
        thread: String,
        choice: ThreadChoice,
    },
    Writing {
        thread: String,
        writing: bool,
    },
    StopFiote {
        thread: String,
        fiote: String,
    },
    AskAgain {
        thread: String,
        fiote: String,
    },
    Picture {
        record: String,
        picture: Option<PathBuf>,
    },
}

impl Request {
    pub fn requires_operator(&self) -> bool {
        matches!(
            self,
            Self::Behavior { .. }
                | Self::Create { initial_role: Some(_), .. }
                | Self::ContextSettings { .. }
                | Self::ProjectAccess { .. }
                | Self::WorkingDirectory { .. }
                | Self::ThreadProject { .. }
                | Self::ThreadChoose { .. }
                | Self::SessionDirectories { .. }
                | Self::SessionOptions { .. }
                | Self::SessionSetOption { .. }
                | Self::Configure { .. }
                | Self::AgentConfigure { .. }
                | Self::AgentOptions { .. }
                | Self::AgentSetOption { .. }
                | Self::AgentDiscover { .. }
                | Self::AgentCheck { .. }
                | Self::AgentAuthenticate { .. }
                | Self::AgentCancelLogin { .. }
                | Self::AgentLogout { .. }
                | Self::AgentPermission { .. }
                | Self::AgentQuestionAnswer { .. }
                | Self::OpenTools { .. }
                | Self::BrowserStart { .. }
                | Self::BrowserPoll { .. }
                | Self::BrowserCancel { .. }
                | Self::Connect { .. }
                | Self::UseAccount { .. }
                | Self::Reauthenticate { .. }
                | Self::AccountModel { .. }
                | Self::ManualModel { .. }
                | Self::Connections {
                    request: connection::Request::Select { .. }
                        | connection::Request::Save { .. }
                        | connection::Request::ReplaceKey { .. }
                        | connection::Request::Deselect
                        | connection::Request::Remove { .. }
                        | connection::Request::Logout { .. }
                        | connection::Request::Check { .. }
                        | connection::Request::Test { .. },
                    ..
                }
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    #[serde(default)]
    pub context_settings: Value,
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
    #[serde(default)]
    pub project_scope: ProjectScope,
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
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub plan_usage: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_attempt: Option<String>,
    pub login_pending: bool,
    pub providers: Vec<adapters::Descriptor>,
    pub requires_credential: bool,
    #[serde(default)]
    pub provider_diagnostics: Vec<String>,
    pub tool_connections: Vec<ToolConnection>,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub thread_list: Option<ThreadList>,
    #[serde(default)]
    pub opened_thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_source: Option<String>,
    #[serde(default)]
    pub recipients: Vec<Recipient>,
    #[serde(default)]
    pub thread_choices: Vec<ThreadChoice>,
    #[serde(default)]
    pub participants: Vec<Participant>,
    #[serde(default)]
    pub waiting: Vec<WaitingMessage>,
    #[serde(default)]
    pub saved: Option<String>,
    #[serde(default)]
    pub picture: Option<String>,
    #[serde(default)]
    pub me: Option<String>,
}

impl Status {
    pub fn hide_operator_details(&mut self) {
        self.plan_usage = Value::Null;
        self.branch = None;
        self.tool_connections.clear();
        self.agent = None;
        self.agent_info = None;
        self.agent_session = None;
        self.agent_activity.clear();
        self.questions.clear();
        self.accounts.clear();
        self.connections = Default::default();
        self.login_url = None;
        self.login_attempt = None;
        self.settings.endpoint.clear();
        self.settings.directory.clear();
        self.working_directory = Default::default();
        self.project_scope = Default::default();
        self.project = None;
        self.context_settings = Value::Null;
        self.session = None;
        self.tool_history = None;
        self.instructions.clear();
        self.instruction_error = None;
    }
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectScope {
    #[default]
    Folder,
    Bypass,
    Unrestricted,
}

impl ProjectScope {
    pub fn validate_sibling_parent(directory: &std::path::Path) -> Result<(), String> {
        let parent = directory
            .parent()
            .filter(|p| p.is_absolute() && p.parent().is_some())
            .ok_or("Choose a project folder in a private parent folder.")?;
        if ["/tmp", "/var/tmp", "/home", "/run", "/var"]
            .iter()
            .any(|p| parent == std::path::Path::new(p))
            || [
                "/bin",
                "/etc",
                "/usr",
                "/lib",
                "/lib64",
                "/nix",
                "/sys",
                "/proc",
                "/dev",
                "/run/fiote-agent",
                "/tmp/.fiote-home",
            ]
            .iter()
            .any(|p| parent.starts_with(p))
        {
            return Err("Sibling access is unavailable under a shared or system root. Select a folder in a private parent.".into());
        }
        Ok(())
    }
}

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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkingDirectory {
    #[serde(default)]
    pub scope: ProjectScope,
    pub configured: PathBuf,
    pub effective: Option<PathBuf>,
    pub source: Option<String>,
    pub error: Option<String>,
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentActivity {
    pub record: String,
    pub thread: String,
    pub title: String,
    pub permission: Option<acp::Permission>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolConnection {
    pub thread: String,
    pub url: String,
    pub token: Secret,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Behavior {
    pub prompt_parent: Option<String>,
    pub run_assigned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptSource {
    pub record: String,
    pub title: String,
    pub revision: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FioteChoice {
    pub record: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<DashboardState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardState {
    pub ready: bool,
    pub model: Option<String>,
    pub reasoning: Option<String>,
    pub fast: bool,
    pub working: bool,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intake {
    pub record: String,
    pub title: String,
    pub children: usize,
    pub created_at: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSession {
    pub thread: String,
    pub task: String,
    pub title: String,
    pub state: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSession {
    pub thread: String,
    pub sources: Vec<PromptSource>,
    pub changed: bool,
    #[serde(default)]
    pub context: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivateQuestion {
    pub record: String,
    pub thread: Option<String>,
    pub request: acp::QuestionRequest,
}
