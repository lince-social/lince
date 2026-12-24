//! Service operations stay in the native transport session. Each named stream
//! belongs to one principal and one binding. Release drops subscriptions and
//! interactive terminals, while durable jobs remain with the owning service.
use super::*;
use crate::{CellRuntime, ClientMessage as Message, ServerMessage, Session, SyncEvents, terminal};
use engine::geist::{Intent, Owner};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

type Key = (Option<String>, String);
type Sessions = Mutex<BTreeMap<Key, Stream>>;
struct Services {
    runtime: CellRuntime,
    streams: Sessions,
    fiote: Option<Arc<dyn transport::fiote::Service>>,
    speech: Option<Arc<dyn transport::speech::Service>>,
}

impl CellRuntime {
    /// Provide the same scoped transport boundary to a hosted Cell and to
    /// an isolated runtime whose local hosts have been explicitly supplied.
    pub fn geist_service_owner(&self) -> Arc<dyn Owner> {
        self.geist_service_owner_with(None, None)
    }

    /// Use the platform's local assistants for operator sessions. The
    /// service objects come from the embedding application. Remote callers
    /// never acquire them, even by presenting another session's guard.
    pub fn geist_service_owner_with(
        &self,
        fiote: Option<Arc<dyn transport::fiote::Service>>,
        speech: Option<Arc<dyn transport::speech::Service>>,
    ) -> Arc<dyn Owner> {
        Arc::new(Services {
            runtime: self.clone(),
            fiote,
            speech,
            streams: Default::default(),
        })
    }
}

pub(crate) fn attach(runtime: &CellRuntime) -> Result<tokio::task::JoinHandle<()>, String> {
    let service = runtime.geist_service_owner();
    let lease = runtime
        .engine
        .behaviors
        .attach("services".into(), service)?;
    Ok(tokio::spawn(async move {
        let _lifetime = lease;
        std::future::pending::<()>().await;
    }))
}

#[derive(Default)]
struct Events {
    log: VecDeque<(u64, usize, Value)>,
    bytes: usize,
    sequence: u64,
}

impl Events {
    fn push(&mut self, value: Value) {
        const CAP: usize = 2 << 20;
        self.sequence += 1;
        let n = nucleus::json::encoded_len(&value).unwrap_or(usize::MAX);
        let (v, n) = if n > CAP {
            (json!({"omitted":"Page the result at the owner"}), 64)
        } else {
            (value, n)
        };
        self.log.push_back((self.sequence, n, v));
        self.bytes += n;
        while self.log.len() > 256 || self.bytes > CAP {
            if let Some((_, n, _)) = self.log.pop_front() {
                self.bytes -= n;
            }
        }
    }
    fn page(&self, after: u64) -> Value {
        let rows = self
            .log
            .iter()
            .filter(|(s, _, _)| *s > after)
            .take(64)
            .map(|(seq, _, v)| json!({"sequence":seq,"event":v}))
            .collect::<Vec<_>>();
        json!({"after":after,"cursor":self.sequence,"rows":rows,
            "gap":self.log.front().is_some_and(|(s,_,_)|*s>after.saturating_add(1))})
    }
}

struct Pending {
    message: Message,
    expires: i64,
    reply: oneshot::Sender<Result<Value, String>>,
    ancestry: Vec<String>,
    origin: Option<(String, String)>,
}

struct Stream {
    binding: Revision,
    sender: mpsc::Sender<Pending>,
    events: Arc<Mutex<Events>>,
    generation: String,
}

// Serde's defaults allow omitted fields. Do not let an unrecognized
// field silently disappear when a proposed request is decoded. Compare
// names recursively, including each item in a nested list of inputs.
fn declared_shape(input: &Value, decoded: &Value) -> bool {
    match (input,decoded) {
        (Value::Object(fields), Value::Object(form)) => fields.iter().all(|(name,value)|
            form.get(name).is_some_and(|expected| declared_shape(value,expected))),
        (Value::Array(items), Value::Array(values)) => items.len()==values.len()
            && items.iter().zip(values).all(|(a,b)| declared_shape(a,b)),
        _ => input==decoded,
    }
}

fn assistant_arguments(input: &Value, message: &Message) -> Result<(), String> {
    use ::fiote::{config::Request as Fiote, connection::Request as Connection, speech::Request as Speech};

    let decoded = match message {
        Message::Fiote { request, .. } => {
            // A reviewed local service still runs with an operator principal.
            // Keep the initiating Fiote's identity through Check AND Apply.
            // A different project, agent or policy can restore command access
            // even when this particular request never mentions commands.
            if engine::operation_origin::is_fiote() && matches!(request,
                Fiote::ThreadProject { .. } | Fiote::WorkingDirectory { .. }
                | Fiote::ThreadChoose { .. } | Fiote::SessionDirectories { .. }
                | Fiote::Configure { .. } | Fiote::AgentConfigure { .. }
                | Fiote::AgentOptions { .. } | Fiote::SessionSetOption { .. }
                | Fiote::AgentSetOption { .. } | Fiote::AgentDiscover { .. }
                | Fiote::AgentCheck { .. } | Fiote::AgentAuthenticate { .. }
                | Fiote::OpenTools { .. } | Fiote::BrowserStart { .. }
                | Fiote::Connect { .. } | Fiote::UseAccount { .. }
                | Fiote::Reauthenticate { .. } | Fiote::AgentLogout { .. }
                | Fiote::AccountModel { .. } | Fiote::ManualModel { .. }
                | Fiote::Connections { request: Connection::Select { .. } | Connection::Save { .. }
                    | Connection::Deselect | Connection::Remove { .. } | Connection::Logout { .. }, .. }
            ) {
                return Err("Change Fiote accounts, project access and agent permissions directly in the owner session".into());
            }
            match request {
                Fiote::AgentPermission { .. } | Fiote::AgentQuestionAnswer { .. } =>
                    return Err("Answer the outstanding question or permission request directly in the owner session".into()),
                Fiote::Configure { api_key: Some(_), .. }
                | Fiote::Connect { api_key: Some(_), .. }
                | Fiote::Connections { request: Connection::ReplaceKey { .. }, .. }
                | Fiote::Connections { request: Connection::Select { api_key: Some(_), .. }, .. } =>
                    return Err("Store credentials directly with the local provider".into()),
                Fiote::Connections { request: Connection::Save { profile: ::fiote::connection::Profile {
                    connection: ::fiote::connection::Connection::Harness { config }, ..
                } }, .. }
                | Fiote::AgentConfigure { config, .. } | Fiote::AgentDiscover { config, .. }
                | Fiote::AgentOptions { config, .. } | Fiote::AgentCheck { config, .. }
                    if !config.environment.is_empty() =>
                    return Err("Set the agent environment directly in the owner session".into()),
                _ => {}
            }
            serde_json::to_value(request)
        }
        Message::Speech { request, .. } => {
            match request {
                Speech::ConfigureEndpoint { .. } | Speech::ConfigureWake { .. }
                | Speech::StartListening { .. } | Speech::ResumeListening { .. }
                | Speech::SelectMode { .. } | Speech::SelectLocal { .. } | Speech::SelectDecision { .. }
                    if engine::operation_origin::is_fiote() =>
                    return Err("Configure speech and microphone access directly in the owner session".into()),
                Speech::ConfigureEndpoint { credential: Some(_), .. } =>
                    return Err("Store credentials directly with the local speech service".into()),
                Speech::WokenSegment { .. } | Speech::ListeningSegment { .. }
                | Speech::StartLocal { .. } | Speech::StartEndpoint { .. } =>
                    return Err("Pass private recordings directly to the local speech service".into()),
                _ => {}
            }
            serde_json::to_value(request)
        }
        _ => return Ok(()),
    }.map_err(|_| "Cannot encode local service request")?;
    if !declared_shape(input, &decoded) {
        return Err("Undeclared or noncanonical local service argument".into());
    }
    Ok(())
}

fn message(call: &Call) -> Result<Message, String> {
    if call.owner != "services" || call.version != 1 || !call.part.is_empty() {
        return Err("Unsupported service address".into());
    }
    let mut fields = call.args.clone();
    let args = fields
        .as_object_mut()
        .ok_or("Provide the service arguments")?;
    if args.contains_key("type") {
        return Err("Choose the message in member".into());
    }
    let declared = transport::protocol::frame_arguments()["services"].get(&call.member)
        .and_then(Value::as_object).ok_or("Unknown client request")?;
    if args.keys().any(|key| !declared.contains_key(key)) {
        return Err("Undeclared service argument".into());
    }
    if call.member=="command" {
        let request=args.get("request").and_then(Value::as_object).ok_or("Choose a Command request")?;
        let op=request.get("operation").and_then(Value::as_str).ok_or("Choose a Command operation")?;
        let fields=transport::protocol::frame_arguments()["commands"].get(op)
            .and_then(Value::as_object).ok_or("Unknown Command operation")?;
        if request.keys().any(|key|key!="operation" && !fields.contains_key(key)) {
            return Err("Undeclared Command argument".into());
        }
    }
    args.insert("type".into(), json!(call.member));
    let m = if matches!(call.member.as_str(), "fiote" | "speech") {
        // A serde error can embed the offending credential or audio.
        let message = serde_json::from_value(fields).map_err(|_| "Invalid local service request")?;
        assistant_arguments(&call.args["request"], &message)?;
        message
    } else {
        serde_json::from_value(fields).map_err(error)?
    };
    match m {
        Message::LiveLogin{..}|Message::SessionAuthenticate{..}|Message::SignedAct{..}=>Err("Complete identity proof in the authenticated owner session. Use an authorized action for subsequent work".into()),
        _=>Ok(m)
    }
}

impl Services {
    // Re-evaluate caller-sensitive policy after review and before creating
    // a stream. A previous Check is neither authentication nor permission.
    async fn authorized(&self, actor: Option<&str>, call: &Call) -> Result<Message,String> {
        let request=message(call)?;
        if actor.is_some() && matches!(&request,
            Message::Edit { .. } | Message::Command { .. } | Message::TerminalOpen { .. } | Message::TerminalInput { .. }
            | Message::TerminalResize { .. } | Message::TerminalClose { .. } | Message::FioteTerminal { .. }
            | Message::Speech { .. } | Message::Fiote { .. })
        {
            return Err("Local service requires the device operator".into());
        }
        if let Message::Act { action, .. } = &request {
            self.runtime.engine.authorize_action(action,actor).await.map_err(error)?;
        }
        Ok(request)
    }
}

fn describe(member: Option<String>) -> Result<Value, String> {
    let source = transport::protocol::frame_arguments();
    let operations = &source["services"];
    let names = |key: &str| {
        source[key]
            .as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let schema = match &member {
        Some(s) if s == "events" => json!({"after":"u64"}),
        Some(s) if s == "notifications" => json!({"type":"null"}),
        Some(s) => operations.get(s).cloned().ok_or("Unknown client request")?,
        None => operations.clone(),
    };
    Ok(
        json!({"version":1,"owner":"services","members":names("services"),"services":names("services"),
        "replies":names("replies"),"parameters":schema,"reply_parameters":source["replies"],
        "commands":names("commands"),"command_parameters":source["commands"],
        "requests": ::fiote::communication::requests::arguments(),
        "reads":["events","notifications"],"review":"Required for service effects",
        "notifications":"Local operator only, empty subject and part, null args",
        "subject":"Private stream name. Use a distinct name for each behavior.",
        "interactive":["session_authenticate","signed_act","live_login"]}),
    )
}

#[async_trait::async_trait]
impl Owner for Services {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        let principal = actor.map(str::to_owned);
        let streams = || self.streams.lock().unwrap_or_else(|e| e.into_inner());
        match intent {
            Intent::Describe(member) => describe(member),
            Intent::Discover(_) => {
                let items = streams()
                    .iter()
                    .filter(|((a, _), s)| a == &principal && !s.sender.is_closed())
                    .map(|((_, name), s)| json!({"subject":name,"binding":s.binding}))
                    .collect::<Vec<_>>();
                Ok(json!({"items":items,"operations":describe(None)?}))
            }
            Intent::Release(binding) => {
                streams().retain(|(a, _), s| a != &principal || s.binding != binding);
                Ok(json!({"released":binding}))
            }
            Intent::Read(call) => {
                if call.member == "notifications" {
                    if actor.is_some() || engine::operation_origin::is_fiote() {
                        return Err("Notifications require the local operator".into());
                    }
                    if call.owner != "services" || call.version != 1 || !call.subject.is_empty()
                        || !call.part.is_empty() || !call.args.is_null() {
                        return Err("Read notifications with no stream, part or arguments".into());
                    }
                    let items = self.runtime.engine.notifications().await.map_err(error)?;
                    return serde_json::to_value(ServerMessage::Notifications { items }).map_err(error);
                }
                if call.owner != "services" || call.member != "events" || call.version != 1 || !call.part.is_empty() {
                    return Err("Read the events stream".into());
                }
                if !call.args.is_null() && !call.args.as_object()
                    .is_some_and(|args| args.keys().all(|k| k == "after")) {
                    return Err("Use only the after cursor when reading events".into());
                }
                let after = match call.args.get("after") {
                    Some(cursor) => cursor.as_u64().ok_or("Provide an unsigned event cursor")?,
                    None => 0,
                };
                let streams = streams();
                let Some(link) = streams.get(&(principal, call.subject)) else {
                    return Ok(Events::default().page(after));
                };
                let value = link
                    .events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .page(after);
                Ok(value)
            }
            Intent::Check(call) => {
                let m = self.authorized(actor,&call).await?;
                let review = !matches!(
                    m,
                    Message::Subscribe { .. }
                        | Message::SubscribeSaved { .. }
                        | Message::Unsubscribe { .. }
                        | Message::Watch { .. }
                        | Message::Demand { .. }
                        | Message::Arrange { .. }
                        | Message::Resync { .. }
                        | Message::Acknowledge { .. }
                        | Message::LaneJoin { .. }
                        | Message::LaneLeave { .. }
                        | Message::WorkspaceSubscribe { .. }
                        | Message::SyncInspect { .. }
                );
                let guard = streams()
                    .get(&(principal, call.subject))
                    .filter(|s| !s.sender.is_closed())
                    .map(|s| s.generation.clone());
                Ok(json!({"guard":guard,"review":review}))
            }
            Intent::Apply {
                call,
                guard,
                binding,
                ticket,
                expires_at_ms,
            } => {
                let m = self.authorized(actor,&call).await?;
                if now() >= expires_at_ms {
                    return Err("Service deadline expired".into());
                }
                let (reply, rx) = oneshot::channel();
                {
                    let mut map = streams();
                    map.retain(|_, s| !s.sender.is_closed());
                    let key = (principal.clone(), call.subject);
                    // A first request reviewed before a stream existed cannot
                    // be applied to a different stream that appeared meanwhile.
                    let same = match map.get(&key) {
                        Some(slot) => guard.as_str() == Some(slot.generation.as_str()),
                        None => guard.is_null(),
                    };
                    if !same {
                        return Err("Service stream changed. Refresh the binding".into());
                    }
                    if map.len() >= 128 && !map.contains_key(&key) {
                        return Err("Release an idle service stream".into());
                    }
                    let slot = map
                        .entry(key)
                        .or_insert_with(|| self.open(principal, binding.clone()));
                    if binding != slot.binding {
                        return Err("Service stream changed. Refresh the binding".into());
                    }
                    slot.sender
                        .try_send(Pending {
                            message: m,
                            reply,
                            expires: expires_at_ms,
                            ancestry: store::karma::geist::ancestry(),
                            origin: engine::operation_origin::current_fiote(),
                        })
                        .map_err(|_| "Service session busy")?;
                }
                let result = rx.await.map_err(|_| "Service session closed")??;
                Ok(json!({"ticket":ticket,"messages":result}))
            }
        }
    }
}

impl Services {
    fn open(&self, actor: Option<String>, binding: Revision) -> Stream {
        let (tx, mut rx) = mpsc::channel::<Pending>(8);
        let events = Arc::new(Mutex::new(Events::default()));
        let log = events.clone();
        let generation = nucleus::new_uid("connection");
        let session = if actor.is_none() {
            let mut local = self.runtime.local_session();
            if let Some(host) = &self.fiote { local = local.with_fiote(host.clone()); }
            if let Some(host) = &self.speech { local = local.with_speech(host.clone()); }
            local
        } else {
            Session::new(
                self.runtime.engine.clone(),
                self.runtime.lanes.clone(),
                generation.clone(),
                actor,
            )
        };
        let runtime = self.runtime.clone();
        tokio::spawn(async move {
            // Cursor changes are signalled immediately. The slower periodic
            // refresh is only needed for live time-dependent subscriptions.
            let mut sync = SyncEvents::new(&runtime.engine).with_presence(session.presence_changes());
            let (out, mut output) = mpsc::channel(64);
            let (done, mut closed) = mpsc::channel(16);
            let mut client = Client {
                session,
                runtime,
                pty: terminal::TerminalHost::new(),
                events: log.clone(),
                out,
                done,
                rooms: BTreeMap::new(),
            };
            let idle = tokio::time::sleep(Duration::from_secs(3600));
            tokio::pin!(idle);
            loop {
                let ephemeral=client.session.has_ephemeral_subscriptions();
                let messages = tokio::select! {
                    pending=rx.recv()=>{
                        let Some(Pending{message,reply,expires,ancestry,origin})=pending else{break;};
                        if reply.is_closed(){continue;}
                        if now()>=expires{let _=reply.send(Err("Service deadline expired".into()));continue;}
                        idle.as_mut().reset(tokio::time::Instant::now()+Duration::from_secs(3600));
                        let work=store::karma::geist::ANCESTRY.scope(ancestry,client.dispatch(message));
                        let result=if let Some((a,t))=origin{engine::operation_origin::fiote(&a,&t,work).await}else{work.await};
                        let _=reply.send(result);
                        continue;
                    }
                    event=sync.next(ephemeral)=>{
                        let Some(event)=event else{break;};
                        client.session.on_sync_event(event).await
                    }
                    Some(m)=client.session.completion()=>vec![m],
                    Some(m)=output.recv()=>vec![m],
                    Some(id)=closed.recv()=>{client.pty.forget(&id);continue;}
                    _=&mut idle=>break,
                };
                for m in messages {
                    if let Ok(value) = serde_json::to_value(m) {
                        log.lock().unwrap_or_else(|e| e.into_inner()).push(value);
                    }
                }
            }
            client.pty.shutdown().await;
        });
        Stream {
            binding,
            sender: tx,
            events,
            generation,
        }
    }
}

struct Client {
    session: Session,
    runtime: CellRuntime,
    pty: terminal::TerminalHost,
    events: Arc<Mutex<Events>>,
    out: mpsc::Sender<ServerMessage>,
    done: mpsc::Sender<String>,
    rooms: BTreeMap<String, tokio::task::JoinHandle<()>>,
}

impl Drop for Client {
    fn drop(&mut self) {
        for worker in self.rooms.values() {
            worker.abort();
        }
    }
}

impl Client {
    async fn dispatch(&mut self, message: Message) -> Result<Value, String> {
        match message {
            Message::Command { id, request } => {
                let result = self
                    .runtime
                    .commands
                    .request(&self.runtime.engine, request)
                    .await?;
                // Retain the original direct response for existing callers.
                // Subscriptions see the canonical command frame in their
                // own bounded log, just like every other service event.
                let frame = serde_json::to_value(ServerMessage::Command {
                    id, response: result,
                }).map_err(error)?;
                let direct = json!({"id":frame["id"],"result":frame["response"]});
                self.events.lock().unwrap_or_else(|e| e.into_inner()).push(frame);
                return Ok(direct);
            }
            Message::TerminalOpen {
                id,
                cols,
                rows,
                pixel_width,
                pixel_height,
            } => {
                self.pty
                    .open(
                        id,
                        terminal::pty_size(cols, rows, pixel_width, pixel_height),
                        self.out.clone(),
                        self.done.clone(),
                    )
                    .await?
            }
            Message::TerminalInput { id, data_base64 } => self.pty.input(&id, &data_base64).await?,
            Message::TerminalResize {
                id,
                cols,
                rows,
                pixel_width,
                pixel_height,
            } => {
                self.pty
                    .resize(
                        &id,
                        terminal::pty_size(cols, rows, pixel_width, pixel_height),
                    )
                    .await?
            }
            Message::TerminalClose { id } => self.pty.close(&id).await?,
            other => {
                let replies = if matches!(&other, Message::Act {
                    action:engine::actions::Action::PresentComponent { .. }, ..
                }) && self.session.geist_subject().is_none() {
                    // Mirror only the resolved presentation delivered for
                    // this action. The immediate ActionOk is unchanged.
                    let (replies, delivered) = engine::component_presentation::with_component_receipt(
                        self.session.handle(other)
                    ).await;
                    if let Some(presentation) = delivered
                        && matches!(replies.as_slice(), [ServerMessage::ActionOk { .. }]) {
                        let frame = serde_json::to_value(ServerMessage::PresentComponent {
                            presentation,
                        }).map_err(error)?;
                        self.events.lock().unwrap_or_else(|e| e.into_inner()).push(frame);
                    }
                    replies
                } else {
                    self.session.handle(other).await
                };
                self.rooms.retain(|room, task| {
                    if self.session.joined_rooms().contains(room) {
                        true
                    } else {
                        task.abort();
                        false
                    }
                });
                for room in self.session.joined_rooms() {
                    if self.rooms.contains_key(room) {
                        continue;
                    }
                    let mut messages = self.runtime.lanes.join(room);
                    let tx = self.out.clone();
                    let engine = self.runtime.engine.clone();
                    let actor = self.session.geist_subject().map(str::to_owned);
                    let connection = self.session.connection_id().to_owned();
                    self.rooms.insert(
                        room.clone(),
                        tokio::spawn(async move {
                            while let Ok(event) = messages.recv().await {
                                if event.from == connection {
                                    continue;
                                }
                                if engine
                                    .require_permission(actor.as_deref(), "view:stream")
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                                let message = ServerMessage::LaneEvent {
                                    room: event.room,
                                    from: event.from,
                                    payload: event.payload,
                                    identity: event.from_subject,
                                    organ: event.organ,
                                };
                                if tx.send(message).await.is_err() {
                                    break;
                                }
                            }
                        }),
                    );
                }
                if let [ServerMessage::Error { message, .. }] = replies.as_slice() {
                    return Err(message.clone());
                }
                return serde_json::to_value(replies).map_err(error);
            }
        }
        Ok(json!({"accepted":true}))
    }
}
