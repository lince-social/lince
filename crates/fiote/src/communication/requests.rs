use crate::{
    acp, assistant,
    config::{
        ProjectPolicy, ProjectScope, Recipient, Request as Fiote, Secret, Settings, ThreadChoice,
        ThreadQuery,
    },
    connection,
    speech::{ListeningMode, Mode, Request as Speech, endpoint, recognition, voice, wake},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::OnceLock};

use connection::{Profile, Request as Connection};
use voice::Request as Voice;

macro_rules! variants {
    ($family:ident { $($key:literal => $variant:ident $({ $($name:ident:$ty:ty),+ $(,)? })? ),+ $(,)? }) => {{
        const _: fn($family) = |operation| match operation {
            $($family::$variant $({ $($name),+ })? => {
                $($(let _: $ty = $name;)+)?
            },)+
        };
        let mut entries = serde_json::Map::new();
        $(
            let fields = json!({$($( (stringify!($name)):stringify!($ty) ),+)?});
            assert!(entries.insert($key.into(), fields).is_none());
        )+
        Value::Object(entries)
    }};
}

pub fn arguments() -> &'static Value {
    static ALL: OnceLock<Value> = OnceLock::new();
    ALL.get_or_init(|| {
        let assistant = variants!(Fiote {
            "Connections" => Connections {record:String, request:connection::Request},
            "Activate" => Activate {record:String, value:String, request_id:String},
            "CancelActivations" => CancelActivations {record:String},
            "SessionReset" => SessionReset {thread:String, record:Option<String>},
            "AgentLogout" => AgentLogout {record:String},
            "Directory" => Directory,
            "AssistantDirectory" => AssistantDirectory {record:String, offset:usize, limit:usize},
            "AssistantSend" => AssistantSend {request:assistant::EntryRequest},
            "AssistantContinue" => AssistantContinue {conversation:assistant::Conversation, request:assistant::EntryRequest},
            "AssistantInspect" => AssistantInspect {request_id:String},
            "Delete" => Delete {record:String},
            "Create" => Create {head:String,instructions:String,initial_role:Option<(i64,i64)>},
            "InspectThread" => InspectThread {thread:String},
            "InspectParticipant" => InspectParticipant {thread:String,record:String},
            "Behavior" => Behavior {record:String, prompt_parent:Option<String>, run_assigned:bool},
            "WorkingDirectory" => WorkingDirectory {record:String, directory:PathBuf},
            "ProjectAccess" => ProjectAccess {record:String, thread:Option<String>, directory:PathBuf, scope:ProjectScope, confirmed:bool},
            "ContextSettings" => ContextSettings {record:String, settings:Value},
            "RefreshInstructions" => RefreshInstructions {record:String, thread:String},
            "RetryAssignment" => RetryAssignment {record:String, thread:String},
            "AgentConfigure" => AgentConfigure {record:String, config:acp::Config},
            "AgentOptions" => AgentOptions {record:String, config:acp::Config},
            "AgentSetOption" => AgentSetOption {record:String, option:String, value:Value},
            "SessionOptions" => SessionOptions {thread:String, record:Option<String>},
            "SessionDirectories" => SessionDirectories {thread:String, record:Option<String>, directories:Vec<PathBuf>},
            "SessionSetOption" => SessionSetOption {thread:String, record:Option<String>, option:String, value:Value},
            "AgentDiscover" => AgentDiscover {record:String, config:acp::Config},
            "AgentCheck" => AgentCheck {record:String, config:acp::Config},
            "AgentCancelLogin" => AgentCancelLogin {record:String},
            "AgentAuthenticate" => AgentAuthenticate {record:String, method:String},
            "AgentQuestionAnswer" => AgentQuestionAnswer {record:String, request:String, answer:acp::Answer},
            "AgentPermission" => AgentPermission {record:String, thread:String, request:String, option:Option<String>},
            "OpenTools" => OpenTools {record:String, thread:String},
            "CloseTools" => CloseTools {record:String, thread:String},
            "Prepare" => Prepare {record:String},
            "Reauthenticate" => Reauthenticate {account:String},
            "AccountName" => AccountName {account:String, name:String},
            "ManualModel" => ManualModel {account:String, model:String},
            "RefreshModels" => RefreshModels {account:String},
            "ThreadProject" => ThreadProject {record:String, thread:String, directory:PathBuf, access:String, policy:Option<ProjectPolicy>},
            "BrowserStart" => BrowserStart {record:String, settings:Settings},
            "BrowserPoll" => BrowserPoll {record:String, attempt:Option<String>},
            "BrowserCancel" => BrowserCancel {record:String, attempt:Option<String>},
            "Inspect" => Inspect {record:String},
            "InspectDashboard" => InspectDashboard {record:String},
            "InspectToolHistory" => InspectToolHistory {thread:String, message:String},
            "Configure" => Configure {record:String, settings:Settings, api_key:Option<Secret>},
            "Stop" => Stop {thread:String},
            "StopChild" => StopChild {record:String, thread:String},
            "StopFiote" => StopFiote {thread:String, fiote:String},
            "AskAgain" => AskAgain {thread:String, fiote:String},
            "Accounts" => Accounts,
            "UseAccount" => UseAccount {record:String, account:String, model:String},
            "Connect" => Connect {record:String, provider:String, auth_method:String, endpoint:String, api_key:Option<Secret>},
            "AccountModel" => AccountModel {account:String, model:String, favorite:Option<bool>, default:bool},
            "StopAll" => StopAll,
            "ThreadList" => ThreadList {query:ThreadQuery},
            "ThreadMove" => ThreadMove {thread:String, quantity:i8, order:Vec<String>},
            "ThreadMark" => ThreadMark {thread:String, pinned:Option<bool>, read:bool},
            "NewThread" => NewThread {source:Option<String>, title:String, recipients:Vec<Recipient>, choices:Vec<ThreadChoice>},
            "Recipients" => Recipients {thread:String, recipients:Vec<Recipient>},
            "ThreadChoose" => ThreadChoose {thread:String, choice:ThreadChoice},
            "Writing" => Writing {thread:String, writing:bool},
            "Picture" => Picture {record:String, picture:Option<PathBuf>},
        });
        let connections = variants!(Connection {
            "inspect" => Inspect,
            "discover" => Discover {refresh_registry:bool},
            "deselect" => Deselect,
            "save" => Save {profile:Profile},
            "remove" => Remove {id:String},
            "select" => Select {id:String, api_key:Option<Secret>},
            "replace-key" => ReplaceKey {id:String, account:String, api_key:Secret},
            "check" => Check {id:String},
            "test" => Test {id:String},
            "logout" => Logout {id:String},
        });
        let speech = variants!(Speech {
            "ConfigureWake" => ConfigureWake {profile:Option<wake::Profile>},
            "WokenSegment" => WokenSegment {owner:String, generation:u64, segment:u64, audio:Secret},
            "Voice" => Voice {request:voice::Request},
            "StartListening" => StartListening {mode:ListeningMode, owner:String, target:Option<String>, routing:bool},
            "StopListening" => StopListening {owner:String, generation:u64},
            "PauseListening" => PauseListening {owner:String, generation:u64},
            "ResumeListening" => ResumeListening {owner:String, generation:u64},
            "ListeningSegment" => ListeningSegment {owner:String, generation:u64, segment:u64, audio:Secret},
            "SelectMode" => SelectMode {mode:Mode},
            "SelectLocal" => SelectLocal {model:recognition::ModelId},
            "InstallLocal" => InstallLocal {job:String, source:Option<std::path::PathBuf>},
            "StartLocal" => StartLocal {job:String, audio:Secret},
            "InstallDecision" => InstallDecision {job:String, source:Option<std::path::PathBuf>},
            "SelectDecision" => SelectDecision {model:crate::communication::decision::ModelId},
            "Decide" => Decide {job:String, input:crate::communication::decision::Input},
            "ConfigureEndpoint" => ConfigureEndpoint {settings:endpoint::Settings, credential:Option<Secret>},
            "Inspect" => Inspect,
            "StartEndpoint" => StartEndpoint {job:String, settings:endpoint::Settings, audio:Secret},
            "Poll" => Poll {job:String},
            "Cancel" => Cancel {job:String},
        });
        let voice = variants!(Voice {
            "Inspect" => Inspect,
            "Install" => Install {job:String, source:Option<PathBuf>},
            "Speak" => Speak {job:String, text:String, voice:String},
            "Poll" => Poll {job:String},
            "Cancel" => Cancel {job:String},
        });
        json!({"fiote":assistant,"connections":connections,"speech":speech,"voice":voice})
    })
}
