//! Typed Transport frames offered by the service owner. No values, session
//! identifiers or credentials are inspected to publish these declarations.
use super::*;
use std::sync::OnceLock;

// Exhaustive matching also checks positional independence from Rust enum
// order. The wire discriminator is supplied explicitly and verified against
// the independent source catalogue and the live session fixtures.
macro_rules! frames {
    ($frame:ident { $($name:literal => $variant:ident { $($field:ident:$ty:ty),+ $(,)? }),+ $(,)? }) => {{
        const _: fn($frame) = |frame| match frame {
            $($frame::$variant { $($field),+ } => {
                $(let _: $ty = $field;)+
            },)+
        };
        let mut entries = serde_json::Map::new();
        $(
            let fields = serde_json::json!({$( (stringify!($field)):stringify!($ty) ),+});
            assert!(entries.insert($name.into(),fields).is_none(), "Duplicate Transport frame");
        )+
        Value::Object(entries)
    }};
}

/// Static field signatures indexed by the serialized frame discriminator.
/// Session availability and permissions are checked separately at dispatch.
pub fn frame_arguments() -> &'static Value {
    static FRAMES: OnceLock<Value> = OnceLock::new();
    FRAMES.get_or_init(|| {
        use super::command::Request as CommandRequest;
        let commands = frames!(CommandRequest {
            "run" => Run {command:String, script:String, cwd:String},
            "history" => History {command:String},
            "read" => Read {command:String, run:String, offset:u64},
            "input" => Input {command:String, run:String, data_base64:String},
            "resize" => Resize {command:String, run:String, cols:u16, rows:u16},
            "stop" => Stop {command:String, run:String},
        });
        let services = frames!(ClientMessage {
            "workspace_subscribe" => WorkspaceSubscribe {id:String, workspace:String, client:workspace_sync::Client},
            "description_asset" => DescriptionAsset {id:String, request:description_asset::Request},
            "speech" => Speech {id:String, request:speech::Request},
            "fiote_terminal" => FioteTerminal {id:String, request:terminal::TerminalRequest},
            "command" => Command {id:String, request:command::Request},
            "call_context" => CallContext {id:String, thread:String},
            "call" => Call {id:String, thread:String, person:Option<String>, operation:calls::Operation},
            "fiote" => Fiote {id:String, request:config::Request},
            "sync_inspect" => SyncInspect {id:String, before:Option<i64>},
            "sync_history_policy" => SyncHistoryPolicy {id:String, retention:sync::Retention},
            "sync_forget_history" => SyncForgetHistory {id:String},
            "subscribe" => Subscribe {id:String, protein:Protein},
            "subscribe_saved" => SubscribeSaved {id:String, name:String},
            "unsubscribe" => Unsubscribe {id:String},
            "watch" => Watch {id:String, protein:Protein, demand:Demand, arrange:Option<Arrange>},
            "demand" => Demand {id:String, demand:Demand},
            "arrange" => Arrange {id:String, arrange:Option<Arrange>},
            "acknowledge" => Acknowledge {id:String, revision:u64},
            "resync" => Resync {id:String},
            "edit" => Edit {request:engine::record_change::Request},
            "act" => Act {id:String, action:Action},
            "session_authenticate" => SessionAuthenticate {
                id:String, session_id:String, session_challenge:String, person_uid:String, key_id:String,
                public_key_base64:String, signature:String,
            },
            "signed_act" => SignedAct {
                id:String, session_id:String, session_challenge:String, sequence:u64,
                action_base64:String, signature:String,
            },
            "lane_join" => LaneJoin {room:String},
            "lane_leave" => LaneLeave {room:String},
            "lane_send" => LaneSend {room:String, payload:Value, organ:Option<String>},
            "collab_join" => CollabJoin {id:String, record_uid:String},
            "collab_leave" => CollabLeave {record_uid:String},
            "collab_presence" => CollabPresence {record_uid:String, property:String, anchor:String, focus:String},
            "collab_update" => CollabUpdate {id:String, record_uid:String, update_base64:String},
            "terminal_open" => TerminalOpen {id:String, cols:u16, rows:u16, pixel_width:u16, pixel_height:u16},
            "terminal_input" => TerminalInput {id:String, data_base64:String},
            "terminal_resize" => TerminalResize {id:String, cols:u16, rows:u16, pixel_width:u16, pixel_height:u16},
            "terminal_close" => TerminalClose {id:String},
            "live_login" => LiveLogin {username:String,password:String},
        });
        let replies = frames!(ServerMessage {
            "workspace" => Workspace {id:String, workspace:Value},
            "description_asset" => DescriptionAsset {id:String, response:description_asset::Response},
            "present_component" => PresentComponent {presentation:Presentation},
            "speech" => Speech {id:String, status:speech::Status},
            "fiote_terminal" => FioteTerminal {id:String, frame:terminal::TerminalFrame},
            "command" => Command {id:String, response:command::Response},
            "call_context" => CallContext {id:String, context:calls::Context},
            "call" => Call {id:String, device:String, snapshot:calls::Snapshot},
            "fiote" => Fiote {id:String, status:config::Status},
            "sync_status" => SyncStatus {id:String, overview:sync::Overview},
            "session_challenge" => SessionChallenge {
                session_id:String, challenge:String, algorithm:String, person:Option<String>, signing_required:bool,
            },
            "session_authenticated" => SessionAuthenticated {id:String, session_id:String, person:String, key_id:String},
            "snapshot" => Snapshot {id:String, rows:Arc<Vec<Value>>},
            "update" => Update {id:String, rows:Arc<Vec<Value>>},
            "row_snapshot" => RowSnapshot {id:String, snapshot:Arc<Snapshot>},
            "row_delta" => RowDelta {id:String, delta:Arc<Delta>},
            "journaled" => Journaled {id:String},
            "action_ok" => ActionOk {id:String, created:Option<String>, facts:usize, warnings:Vec<String>, data:Option<Value>},
            "error" => Error {id:String, message:String, code:Option<String>},
            "collab_state" => CollabState {
                id:String, record_uid:String, snapshot_base64:String, version:String, writable:Vec<String>,
            },
            "collab_change" => CollabChange {record_uid:String, update_base64:String, version:String},
            "collab_ack" => CollabAck {id:String, record_uid:String},
            "collab_cursors" => CollabCursors {record_uid:String, cursors:Vec<CollabCursor>},
            "lane_event" => LaneEvent {room:String, from:String, payload:Value, identity:Option<String>, organ:Option<String>},
            "live_hello" => LiveHello {login_required:bool},
            "live_login_ok" => LiveLoginOk {person:String, organ:String},
            "live_login_error" => LiveLoginError {message:String},
            "notifications" => Notifications {items:Vec<Value>},
            "terminal_opened" => TerminalOpened {id:String, shell:String, cwd:String},
            "terminal_data" => TerminalData {id:String, data_base64:String},
            "terminal_exit" => TerminalExit {id:String, exit_code:Option<u32>},
        });
        Value::Object([("services".into(),services),("replies".into(),replies),
            ("commands".into(),commands)].into_iter().collect())
    })
}
