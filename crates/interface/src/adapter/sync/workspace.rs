use super::*;
use cell::{ClientMessage, ServerMessage};
use engine::workspace_sync::{self as ws, Client};
use std::collections::HashMap;
use tokio::{
    sync::{mpsc, watch},
    time::timeout,
};
type Answer = Result<Value, String>;
type Feed = watch::Sender<Option<Answer>>;
type Routes = Arc<std::sync::Mutex<HashMap<String, Feed>>>;
pub(super) type Connections = HashMap<String, Arc<Connection>>;
pub(super) struct Connection {
    generation: String,
    send: mpsc::Sender<ClientMessage>,
    routes: Routes,
    login: watch::Receiver<Option<Result<bool, String>>>,
    transport: tokio::task::JoinHandle<()>,
    dispatch: tokio::task::JoinHandle<()>,
}
impl Connection {
    fn close(&self) {
        self.transport.abort();
        self.dispatch.abort();
        if let Ok(mut routes) = self.routes.lock() {
            for (_, route) in routes.drain() {
                route.send_replace(Some(Err("Organ session ended".into())));
            }
        }
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}
struct Pending {
    routes: Routes,
    send: mpsc::Sender<ClientMessage>,
    id: String,
    subscribe: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(mut routes) = self.routes.lock() {
            routes.remove(&self.id);
        }
        if self.subscribe {
            let msg = ClientMessage::Unsubscribe {
                id: self.id.clone(),
            };
            if let Err(mpsc::error::TrySendError::Full(msg)) = self.send.try_send(msg) {
                let send = self.send.clone();
                tokio::spawn(async move {
                    let _ = send.send(msg).await;
                });
            }
        }
    }
}
async fn connect(cell: &CellRuntime, organ: &str) -> Result<Arc<Connection>, String> {
    let wire = cell
        .wire
        .read()
        .await
        .clone()
        .ok_or("Peer network unavailable")?;
    let stream = timeout(Duration::from_secs(30), wire.open_live(organ))
        .await
        .map_err(|_| "Organ connection timed out")?
        .map_err(strerr)?;
    let (send, requests) = mpsc::channel(32);
    let (output, mut replies) = mpsc::channel(64);
    let (auth, login) = watch::channel(None);
    let routes = Routes::default();
    let sink = output.clone();
    let transport = tokio::spawn(async move {
        let reason = cell::live_client::drive(stream, requests, output, || {})
            .await
            .err()
            .unwrap_or_else(|| "Organ connection closed".into());
        let _ = sink
            .send(ServerMessage::Error {
                id: "connection".into(),
                message: reason,
                code: None,
            })
            .await;
    });
    let listeners = routes.clone();
    let dispatch = tokio::spawn(async move {
        while let Some(reply) = replies.recv().await {
            let (id, data) = match reply {
                ServerMessage::LiveHello {
                    login_required: true,
                } => {
                    if matches!(&*auth.borrow(), Some(Ok(true))) {
                        auth.send_replace(Some(Err("Organ session expired".into())));
                        break;
                    }
                    auth.send_replace(Some(Ok(false)));
                    continue;
                }
                ServerMessage::SessionAuthenticated { .. } => {
                    auth.send_replace(Some(Ok(true)));
                    continue;
                }
                ServerMessage::LiveLoginError { message } => {
                    auth.send_replace(Some(Err(message)));
                    break;
                }
                ServerMessage::Error { id, message, .. } if id == "connection" => {
                    auth.send_replace(Some(Err(message)));
                    break;
                }
                ServerMessage::ActionOk {
                    id,
                    data,
                    created,
                    warnings,
                    ..
                } => (
                    id,
                    Ok(data.unwrap_or_else(|| json!({"created":created,"warnings":warnings}))),
                ),
                ServerMessage::Workspace { id, workspace } => (id, Ok(workspace)),
                ServerMessage::Snapshot { id, rows } | ServerMessage::Update { id, rows } => {
                    (id, Ok(json!(&*rows)))
                }
                ServerMessage::Error { id, message, .. } => (id, Err(message)),
                _ => continue,
            };
            if let Ok(routes) = listeners.lock()
                && let Some(tx) = routes.get(&id)
            {
                tx.send_replace(Some(data));
            }
        }
        if let Ok(mut routes) = listeners.lock() {
            for (_, tx) in routes.drain() {
                tx.send_replace(Some(Err("Organ disconnected".into())));
            }
        }
    });
    Ok(Arc::new(Connection {
        generation: nucleus::new_uid("connection"),
        send,
        routes,
        login,
        transport,
        dispatch,
    }))
}
impl Connection {
    async fn access(&self, wait_login: bool) -> Result<bool, String> {
        let mut login = self.login.clone();
        timeout(Duration::from_secs(31), async move {
            loop {
                let state = login.borrow_and_update().clone();
                match state {
                    Some(Err(e)) => return Err(e),
                    Some(Ok(true)) => return Ok(true),
                    Some(Ok(false)) if !wait_login => return Ok(false),
                    _ => {}
                }
                login.changed().await.map_err(|_| "Organ disconnected")?;
            }
        })
        .await
        .map_err(|_| "Organ authentication timed out")?
    }
    async fn open(
        &self,
        make: impl FnOnce(String) -> ClientMessage,
        subscribe: bool,
    ) -> Result<(Pending, watch::Receiver<Option<Answer>>), String> {
        if !self.access(false).await? {
            return Err("Protein locked · log in".into());
        }
        let id = nucleus::new_uid("sync");
        let (sender, receiver) = watch::channel(None);
        {
            let mut routes = self.routes.lock().map_err(|_| "Session closed")?;
            if routes.len() >= 128 {
                return Err("Too many pending subscriptions".into());
            }
            routes.insert(id.clone(), sender);
        }
        let pending = Pending {
            id: id.clone(),
            routes: self.routes.clone(),
            send: self.send.clone(),
            subscribe,
        };
        self.send
            .send(make(id))
            .await
            .map_err(|_| "Organ disconnected")?;
        Ok((pending, receiver))
    }
    async fn once(&self, make: impl FnOnce(String) -> ClientMessage, subscribe: bool) -> Answer {
        let (_pending, mut answers) = self.open(make, subscribe).await?;
        timeout(Duration::from_secs(31), answers.changed())
            .await
            .map_err(|_| "Organ did not answer in time")?
            .map_err(|_| "Organ disconnected")?;
        let answer = answers
            .borrow_and_update()
            .clone()
            .ok_or("No answer from Organ")?;
        answer
    }
    async fn action(&self, cmd: ws::Command) -> Answer {
        self.once(
            move |id| ClientMessage::Act {
                id,
                action: action(cmd),
            },
            false,
        )
        .await
    }
}
fn action(command: ws::Command) -> Action {
    Action::Workspace {
        request: ws::Request {
            client: Client::default(),
            command,
        },
    }
}
pub(super) async fn list(cell: &CellRuntime) -> Answer {
    act(cell, action(ws::Command::List)).await
}
async fn get(s: &Sessions, host: &str) -> Result<Arc<Connection>, String> {
    s.0.lock()
        .await
        .get(host)
        .cloned()
        .ok_or_else(|| "Connect to this Organ first".into())
}

pub(super) async fn execute(
    cell: &CellRuntime,
    sessions: &Sessions,
    cmd: ui::workspace::Command,
) -> Answer {
    use ui::workspace::Command::*;
    match cmd {
        Capture {
            selected_only,
            expected,
            host,
            colours,
        } => serde_json::to_value(capture(cell, expected, host, selected_only, colours).await?)
            .map_err(strerr),
        CompareSelection {
            baseline,
            expected,
            host,
            colours,
        } => {
            if !host.is_empty() && baseline["host"].as_str() != Some(&host) {
                return Err("Use the same host for capture and comparison.".into());
            }
            let selected = capture(cell, expected, host, true, colours).await?;
            publication::compare(baseline, selected, colours)
        }
        Connect { host, .. } if host.is_empty() => list(cell).await,
        Connect { host, catalogue } => {
            let c = connect(cell, &host).await?;
            let ready = c.access(false).await?;
            {
                let mut sessions = sessions.0.lock().await;
                if sessions.len() >= 8 && !sessions.contains_key(&host) {
                    return Err("Sign out of another Organ first".into());
                }
                if let Some(old) = sessions.insert(host, c.clone()) {
                    old.close();
                }
            }
            if ready && catalogue {
                c.action(ws::Command::List).await
            } else {
                Ok(json!({"login_required":!ready}))
            }
        }
        Logout { host } => {
            if let Some(c) = sessions.0.lock().await.remove(&host) {
                c.close();
            }
            Ok(Value::Null)
        }
        Login {
            host,
            username,
            password,
            catalogue,
        } => {
            let c = get(sessions, &host).await?;
            if !c.access(false).await? {
                c.send
                    .send(ClientMessage::LiveLogin { username, password })
                    .await
                    .map_err(|_| "Reconnect to this Organ")?;
                c.access(true).await?;
            }
            if catalogue {
                c.action(ws::Command::List).await
            } else {
                Ok(json!({"login_required":false}))
            }
        }
        Operation { host, op } => {
            let cmd = parse(op)?;
            if let ws::Command::Publish { layout, policy, .. }
            | ws::Command::ValidateImport { layout, policy, .. } = &cmd
            {
                let checked: ws::Layout = serde_json::from_value(layout.clone()).map_err(strerr)?;
                let _: ws::Policy = serde_json::from_value(policy.clone()).map_err(strerr)?;
                checked.validate().map_err(strerr)?;
                if checked
                    .elements
                    .iter()
                    .any(|e| e.component.origin().is_some())
                {
                    return Err("Exclude managed components from publication.".into());
                }
            }
            if host.is_empty() {
                act(cell, action(cmd)).await
            } else {
                get(sessions, &host).await?.action(cmd).await
            }
        }
        Component { host, action } => component(sessions, &host, action).await,
        Protein { host, query: q } => {
            if host.is_empty() {
                Ok(json!(query(cell, q).await?))
            } else {
                let protein = serde_json::from_value(q).map_err(strerr)?;
                get(sessions, &host)
                    .await?
                    .once(move |id| ClientMessage::Subscribe { id, protein }, true)
                    .await
            }
        }
        EditBoardField {
            host,
            lease,
            uid,
            field,
            baseline,
            value,
        } => edit_board_field(sessions, &host, &lease, uid, field, baseline, value).await,
        Follow { .. } | FollowProtein { .. } | BoardFeed { .. } => {
            Err("Workspace subscriptions require a mounted reader".into())
        }
    }
}
async fn component(sessions: &Sessions, host: &str, a: Value) -> Answer {
    let format = lince_components::composition::FORMAT;
    let c = get(sessions, host).await?;
    match a["action"].as_str().unwrap_or("") {
        "create-record"
            if a["kind"] == "sand"
                && a["body"].as_str().is_some_and(|b| b.contains(format))
                && a.get("slug").is_none() => {}
        "edit-record-text" | "delete-record"
            if a["body"].as_str().is_none_or(|b| b.contains(format)) =>
        {
            let target = a["target"].as_str().ok_or("Choose a component")?.to_owned();
            let q = json!({"source":"record","where":[{"uid_eq":target},{"kind_eq":"sand"},{"text_contains":format}],"fields":["uid"],"limit":1});
            let protein = serde_json::from_value(q).map_err(strerr)?;
            let rows = c
                .once(move |id| ClientMessage::Subscribe { id, protein }, true)
                .await?;
            if rows.as_array().is_none_or(|r| r.is_empty()) {
                return Err("Choose a component of this Organ".into());
            }
        }
        _ => return Err("Unknown Organ library operation".into()),
    }
    let action: Action = serde_json::from_value(a).map_err(strerr)?;
    c.once(move |id| ClientMessage::Act { id, action }, false)
        .await
}
pub(super) async fn follow(
    cell: &CellRuntime,
    sessions: &Sessions,
    host: String,
    workspace: String,
    permitted: bool,
    ctx: RunCtx,
) -> Outcome {
    let emit = |v| {
        ctx.progress(Progress {
            partial: Some(Reply::new(ui::Data(Arc::new(v)))),
            ..Default::default()
        })
    };
    if host.is_empty() || permitted {
        let mut previous = None;
        let connection = if host.is_empty() {
            None
        } else {
            Some(get(sessions, &host).await?)
        };
        let mut session = connection.as_ref().map(|c| c.login.clone());
        if let Some(login) = &mut session {
            login.borrow_and_update();
        }
        loop {
            let changed = ctx.changed();
            let v = if let Some(c) = &connection {
                c.action(ws::Command::Inspect {
                    workspace: workspace.clone(),
                    permitted_view: true,
                })
                .await?
            } else {
                cell.engine
                    .workspace_view(None, &workspace, &Client::default(), permitted)
                    .await
                    .map_err(strerr)?
            };
            if session
                .as_ref()
                .is_some_and(|s| s.has_changed().unwrap_or(true))
            {
                return Err("Reconnect to this Organ.".into());
            }
            if previous.as_ref() != Some(&v) {
                previous = Some(v.clone());
                emit(v);
            }
            tokio::select! {
                _ = changed => (),
                _ = tokio::time::sleep(Duration::from_secs(5)) => (),
                _ = async {
                    match &mut session {
                        Some(login) => { let _ = login.changed().await; },
                        None => std::future::pending().await,
                    }
                } => return Err("Reconnect to this Organ.".into()),
            }
        }
    }
    let connection = get(sessions, &host).await?;
    let (_pending, mut data) = connection
        .open(
            move |id| ClientMessage::WorkspaceSubscribe {
                id,
                workspace,
                client: Client::default(),
            },
            true,
        )
        .await?;
    drop(connection);
    loop {
        data.changed().await.map_err(|_| "Organ disconnected")?;
        let next = data.borrow_and_update().clone();
        if let Some(reply) = next {
            emit(reply?);
        }
    }
}
fn parse(mut v: Value) -> Result<ws::Command, String> {
    match v["operation"].as_str() {
        Some("propose" | "review") if v["request_id"].is_null() => {
            v["request_id"] = json!(nucleus::new_uid("request"))
        }
        Some("save_draft") => v["uid"] = json!(nucleus::new_uid("draft")),
        _ => {}
    }
    serde_json::from_value(v).map_err(strerr)
}

pub(crate) struct RemoteRows {
    _subscription: Pending,
    values: watch::Receiver<Option<Answer>>,
}
impl RemoteRows {
    pub(crate) async fn next(&mut self) -> Result<Arc<Vec<Value>>, String> {
        loop {
            self.values
                .changed()
                .await
                .map_err(|_| "Remote Protein disconnected")?;
            if let Some(answer) = self.values.borrow_and_update().clone() {
                return match answer? {
                    Value::Array(rows) => Ok(Arc::new(rows)),
                    _ => Err("Remote reply did not contain Protein rows".into()),
                };
            }
        }
    }
}
pub(super) async fn publish_shader(
    sessions: &Sessions,
    organ: &str,
    uid: String,
    catalog: nucleus::shader_effect::Extension,
) -> Result<u64, String> {
    let connection = get(sessions, organ).await?;
    let revision = catalog.revision;
    let update = Action::SetExtension {
        target: uid,
        namespace: nucleus::shader_effect::NAMESPACE.into(),
        fds: json!(catalog),
    };
    connection
        .once(move |id| ClientMessage::Act { id, action: update }, false)
        .await?;
    Ok(revision)
}

pub(super) async fn remote_act(sessions: &Sessions, organ: &str, action: Action) -> Answer {
    get(sessions, organ)
        .await?
        .once(move |id| ClientMessage::Act { id, action }, false)
        .await
}
pub(super) async fn extension(
    sessions: &Sessions,
    organ: &str,
    uid: &str,
    namespace: &str,
) -> Result<Option<Value>, String> {
    let q = json!({"source":"record","where":[{"uid_eq":uid}],"fields":["uid"],"include":{"extension":{"namespace":namespace}},"limit":1});
    let protein = serde_json::from_value(q).map_err(strerr)?;
    let rows = get(sessions, organ)
        .await?
        .once(move |id| ClientMessage::Subscribe { id, protein }, true)
        .await?;
    let row = rows
        .as_array()
        .and_then(|r| r.first())
        .ok_or("This Record is unavailable in its Organ")?;
    Ok(Some(row["extension"].clone()).filter(|e| !e.is_null()))
}
pub(super) async fn subscribe(
    sessions: &Sessions,
    organ: &str,
    query: protein::Protein,
) -> Result<RemoteRows, String> {
    let conn = get(sessions, organ).await?;
    let (guard, values) = conn
        .open(
            move |id| ClientMessage::Subscribe { id, protein: query },
            true,
        )
        .await?;
    Ok(RemoteRows {
        _subscription: guard,
        values,
    })
}
pub(super) async fn protein_feed(
    sessions: &Sessions,
    host: String,
    query: Value,
    ctx: RunCtx,
) -> Outcome {
    let mut feed = sessions
        .subscribe(&host, serde_json::from_value(query).map_err(strerr)?)
        .await?;
    loop {
        let rows = feed.next().await?;
        ctx.progress(Progress {
            partial: Some(Reply::new(ui::Data(Arc::new(json!(rows.as_ref()))))),
            ..Default::default()
        });
    }
}

mod publication;

async fn capture(
    cell: &CellRuntime,
    expected: Option<ui::workspace::Expectation>,
    host: String,
    selected_only: bool,
    colours: bool,
) -> Result<ws::Layout, String> {
    use nucleus::canvas;
    let ui::workspace::Expectation {
        workspace,
        canvas,
        mut selected,
    } = expected.ok_or("Choose a saved workspace first.")?;
    if selected_only && selected.is_empty() {
        return Err("Select saved items before sharing.".into());
    }
    let mut revision = None;
    let mut offset = 0;
    let mut projection = publication::Projection {
        host,
        selected: selected_only,
        colours,
        ..Default::default()
    };
    loop {
        let reply = act(
            cell,
            Action::Canvas {
                canvas: Some(canvas.clone()),
                request: canvas::Request::Inspect {
                    workspace: Some(workspace),
                    selected_only: false,
                    offset,
                    limit: canvas::MAX_PLACEMENTS,
                },
            },
        )
        .await?;
        let snap: canvas::Snapshot =
            serde_json::from_value(reply["snapshot"].clone()).map_err(strerr)?;
        if revision.is_some_and(|r| r != snap.revision) {
            return Err("Local workspace changed during capture. Capture it again.".into());
        }
        revision = Some(snap.revision);
        if workspace != snap.active_workspace {
            return Err("Open the original workspace and capture again.".into());
        }
        if selected_only {
            publication::check_selected(&snap, &mut selected)?;
        }
        let next_offset = snap.next_offset;
        projection.append(snap)?;
        match next_offset {
            Some(next) if next > offset => offset = next,
            None => break,
            _ => return Err("Invalid workspace page".into()),
        }
    }
    projection.finish()
}

pub(super) async fn board_feed(
    sessions: &Sessions,
    host: String,
    query: Value,
    ctx: RunCtx,
) -> Outcome {
    let mut protein: protein::Protein = serde_json::from_value(query).map_err(strerr)?;
    if protein.source != protein::Source::Record || protein.aggregate.is_some() {
        return Err("A Kanban needs individual Record rows.".into());
    }
    if let Some(fields) = &mut protein.fields
        && !fields.iter().any(|f| f == "uid")
    {
        fields.push("uid".into());
    }
    let connection = get(sessions, &host).await?;
    let (lease, mut answers) = connection
        .open(move |id| ClientMessage::Subscribe { id, protein }, true)
        .await?;
    loop {
        answers.changed().await.map_err(|_| "Organ disconnected")?;
        let next = answers.borrow_and_update().clone();
        if let Some(answer) = next {
            let rows = answer?;
            if !rows.is_array() {
                return Err("Organ returned an invalid Record publication".into());
            }
            let publication = json!({"session":connection.generation,"lease":lease.id,"rows":rows});
            ctx.progress(Progress {
                partial: Some(Reply::new(ui::Data(Arc::new(publication)))),
                ..Default::default()
            });
        }
    }
}

async fn edit_board_field(
    sessions: &Sessions,
    host: &str,
    lease: &str,
    uid: String,
    field: String,
    baseline: Value,
    value: String,
) -> Answer {
    if !nucleus::valid_uid(&uid, "r") || value.len() > 65536 {
        return Err("Invalid remote Record edit".into());
    }
    let connection = get(sessions, host).await?;
    {
        let routes = connection.routes.lock().map_err(|_| "Organ disconnected")?;
        let feed = routes
            .get(lease)
            .ok_or("This Record publication has closed")?;
        let published = feed.borrow();
        let Some(Ok(Value::Array(rows))) = published.as_ref() else {
            return Err("The Organ has withdrawn this publication".into());
        };
        let current = rows
            .iter()
            .find(|row| row["uid"].as_str() == Some(uid.as_str()))
            .ok_or("The Organ has withdrawn this Record")?;
        if current.get(field.as_str()).is_none()
            || !lince_presentation_models::records::baseline_matches(&baseline, current, &field)
        {
            return Err("This field changed. Reopen the current Record before editing.".into());
        }
    }
    use engine::record_change::{Mutation, WorkField};
    let action = match field.as_str() {
        "head" => Action::EditRecordText {
            target: uid,
            head: Some(value),
            body: None,
        },
        "body" => Action::EditRecordText {
            target: uid,
            head: None,
            body: Some(value),
        },
        field => {
            let mutation = match field {
                "slug" => Mutation::Slug {
                    value: (!value.trim().is_empty()).then(|| value.trim().to_owned()),
                },
                "quantity" => Mutation::Quantity { value },
                "start_date" | "due_date" | "estimate_min" => {
                    let work = match field {
                        "start_date" => WorkField::Start,
                        "due_date" => WorkField::Due,
                        _ => WorkField::Estimate,
                    };
                    let value = if value.trim().is_empty() {
                        Value::Null
                    } else if field == "estimate_min" {
                        let minutes = value
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|n| n.is_finite())
                            .ok_or("Enter a finite estimate")?;
                        json!(minutes)
                    } else {
                        json!(value.trim())
                    };
                    Mutation::Work { field: work, value }
                }
                _ => return Err("This remote Record field is read-only".into()),
            };
            Action::ChangeRecord {
                request: engine::record_change::Request {
                    id: nucleus::new_uid("op"),
                    record_uid: uid,
                    mutation,
                },
            }
        }
    };
    connection
        .once(move |id| ClientMessage::Act { id, action }, false)
        .await
}
