//! One task owns the journal. Each connection owns its streams and can only
//! address the session opened on that connection. No I/O on the UI thread.
use engine::{
    wire::{DIAL_TIMEOUT, IncomingDocument, MAX_FRAME_BYTES, PeerId},
    workspace_sync::{
        Change, Client, Command, DocumentAccess, DocumentPrincipal, DocumentRole, Request,
    },
};
use lince_journal::{
    codec::{decode, encode},
    model::{
        Edit, ModelStore,
        share::{Caps, Host, Policy, Principal, Refused, Terms, host::MAX_SESSIONS},
    },
};
use lince_scene::doc;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tokio::{sync::oneshot, task::JoinSet, time::timeout};

use super::*;

const MAX_ASK: usize = 256 << 10;

struct RequestFrame {
    link: Pid,
    connection: DocumentConnection,
    visitor: bool,
    ask: Vec<u8>,
    reply: oneshot::Sender<Vec<u8>>,
    pushes: mpsc::Sender<Vec<u8>>,
}

enum Event {
    Request(RequestFrame),
    Presence(Pid, Vec<u8>),
    Closed(Pid),
}

struct Link {
    peer: PeerId,
    visitor: bool,
    principal: Principal,
    session: Pid,
    connection: DocumentConnection,
    pushes: mpsc::Sender<Vec<u8>>,
}

struct Room {
    workspace: String,
    reference: String,
    wire: Arc<Wire>,
    host: Host,
    operator: Principal,
    local: Pid,
    ids: [SlotId; 2],
    // Admission survives a lost connection, only on this authenticated node.
    admitted: BTreeMap<(PeerId, bool), Principal>,
    links: BTreeMap<Pid, Link>,
    pointers: Pointers,
    started: Instant,
}

fn person(uid: &str) -> Result<Pid> {
    uid.strip_prefix("r_")
        .and_then(Pid::from_ulid)
        .filter(|id| !id.is_nil())
        .ok_or_else(|| "Invalid person UID".into())
}

fn role(access: &DocumentAccess) -> Role {
    match access.role {
        DocumentRole::Manager => Role::Manager,
        DocumentRole::Editor => Role::Editor,
        DocumentRole::Viewer => Role::Viewer,
        DocumentRole::Visitor => Role::Visitor,
    }
}

async fn new_workspace(cell: &Cell, visitors: bool) -> Result<String> {
    let request = Request {
        client: Client::default(),
        command: Command::Publish {
            name: "Shared bracket assembly".into(),
            policy: json!({
                "required_capabilities": [],
                "ceiling": {"read":{"all":[]}, "grants":[]},
                "viewers": {"everyone":false,"actors":[],"roles":[]},
                "editors": {"everyone":false,"actors":[],"roles":[]},
                "managers": {"everyone":false,"actors":[],"roles":[]},
                "visitors": visitors
            }),
            layout: json!({
                "elements":[], "areas":{}, "document": nucleus::new_uid("document")
            }),
        },
    };
    cell.engine
        .act(engine::actions::Action::Workspace { request }, None)
        .await
        .map_err(message)?
        .created
        .ok_or_else(|| "No workspace was created".into())
}

fn open_store(data: &Path, new: bool) -> Result<ModelStore> {
    if !new {
        return ModelStore::open_dir(data)
            .map(|(store, _)| store)
            .map_err(message);
    }
    let (mut doc, _) = doc::bracket_assembly();
    let grid = doc::grid(9_998, 100);
    doc.definitions.extend(grid.definitions);
    doc.placements.extend(grid.placements);
    ModelStore::create_dir(data, doc).map_err(message)
}

impl Room {
    fn new(
        workspace: String,
        reference: String,
        wire: Arc<Wire>,
        store: ModelStore,
    ) -> Result<Self> {
        let ids = brackets(store.document())?;
        let local = Pid::generate();
        let operator = Principal::Identified(local);
        let mut host = Host::new(
            store,
            Policy {
                ceiling: Some(BTreeSet::from([ids[0]])),
                managers: BTreeSet::from([local]),
                ..Default::default()
            },
        )
        .with_caps(Caps {
            per_principal: Some(32 << 20),
            total: Some(512 << 20),
        });
        // Give the local cursor a relay handle. The local view reads the store directly.
        let ask = Peer::new(Interest::all()).enter(
            None,
            Terms {
                live: false,
                ..Default::default()
            },
        );
        let answer = host.serve(&operator, &ask, 0);
        let Ok(Answer::Welcome { session, .. }) = decode(&answer) else {
            return Err("Could not open the host view".into());
        };
        Ok(Self {
            workspace,
            reference,
            wire,
            host,
            operator,
            local: session,
            ids,
            admitted: BTreeMap::new(),
            links: BTreeMap::new(),
            pointers: Pointers::default(),
            started: Instant::now(),
        })
    }

    fn describe(&self, ui: &Ui) {
        let store = self.host.store();
        ui.put(
            ui.document,
            format!(
                "Workspace {} · {} connected peers · revision {} · {} edits\n{}",
                self.workspace,
                self.links.len(),
                store.revision().short(),
                store.seen(),
                positions(store.document(), self.ids)
            ),
        );
    }

    // These controls apply exclusively to the dedicated, closed workspace
    // created above. Never rewrite general workspace policies or suspend areas.
    async fn set_role(&mut self, cell: &Cell, uid: String, role: Option<Role>) -> Result<()> {
        let principal = Principal::Identified(person(&uid)?);
        let request = |command| engine::actions::Action::Workspace {
            request: Request {
                client: Client::default(),
                command,
            },
        };
        let current = cell
            .engine
            .act(
                request(Command::Inspect {
                    workspace: self.workspace.clone(),
                    permitted_view: false,
                }),
                None,
            )
            .await
            .map_err(message)?
            .data
            .ok_or("Missing workspace")?;
        let revision = current["revision"].as_i64().ok_or("Missing revision")?;
        let mut policy: engine::workspace_sync::Policy =
            serde_json::from_value(current["policy"].clone()).map_err(message)?;
        if current["layout"]["document"].as_str() != Some(self.reference.as_str())
            || !current["layout"]["elements"]
                .as_array()
                .is_some_and(Vec::is_empty)
            || !current["layout"]["areas"]
                .as_object()
                .is_some_and(|a| a.is_empty())
            || [&policy.managers, &policy.editors, &policy.viewers]
                .iter()
                .any(|audience| audience.everyone || !audience.roles.is_empty())
            || !policy.managers.actors.is_empty()
        {
            return Err("Use workspace policy controls to manage this workspace".into());
        }
        policy.viewers.actors.remove(&uid);
        policy.editors.actors.remove(&uid);
        if role.is_some() {
            policy.viewers.actors.insert(uid.clone());
        }
        if role == Some(Role::Editor) {
            policy.editors.actors.insert(uid);
        }
        let proposal = cell
            .engine
            .act(
                request(Command::Propose {
                    workspace: self.workspace.clone(),
                    request_id: nucleus::new_uid("request"),
                    base_revision: revision,
                    change: Change::Policy {
                        policy: serde_json::to_value(policy).map_err(message)?,
                    },
                }),
                None,
            )
            .await
            .map_err(message)?
            .data
            .ok_or("Missing policy proposal")?;
        let proposal = proposal["proposal"]
            .as_str()
            .ok_or("Missing proposal identity")?
            .to_owned();
        cell.engine
            .act(
                request(Command::Review {
                    workspace: self.workspace.clone(),
                    proposal,
                    expected_revision: revision,
                    approve: true,
                    request_id: nucleus::new_uid("request"),
                }),
                None,
            )
            .await
            .map_err(message)?;
        if role.is_none() {
            self.admitted.retain(|_, p| *p != principal);
            self.host.revoke(&principal);
        }
        self.refresh(true).await;
        Ok(())
    }

    async fn invite(&mut self, cell: &Cell, uid: Option<String>, ui: &Ui) -> Result<()> {
        let who = uid.map_or(DocumentPrincipal::Visitor, DocumentPrincipal::Identified);
        let access = cell
            .engine
            .workspace_document_access(&who, &self.workspace)
            .await
            .map_err(message)?;
        if access.document.as_deref() != Some(self.reference.as_str()) {
            return Err("Workspace document changed".into());
        }
        let invitee = match who {
            DocumentPrincipal::Identified(uid) => Some(person(&uid)?),
            DocumentPrincipal::Visitor => {
                self.host.set_visitors(true);
                None
            }
        };
        let role = role(&access);
        let token = self
            .host
            .invite(role, invitee, milliseconds(self.started), 3_600_000, 1)
            .map_err(message)?;
        let ticket =
            serde_json::to_string(&(self.wire.endpoint().addr(), role == Role::Visitor, token.0))
                .map_err(message)?;
        if ticket.len() > 4096 {
            return Err("The Cell address is too large for an invitation".into());
        }
        ui.put(ui.ticket, ticket);
        ui.say(format!(
            "One-use {} invitation · expires in one hour",
            role.name()
        ));
        Ok(())
    }

    async fn authorize(&mut self, conn: &DocumentConnection, visitor: bool) -> Result<Principal> {
        let (who, access) = self
            .wire
            .document_access(conn, &self.workspace, visitor)
            .await
            .map_err(message)?;
        if access.document.as_deref() != Some(self.reference.as_str()) {
            return Err("Workspace document changed".into());
        }
        let principal = match who {
            DocumentPrincipal::Identified(uid) => Principal::Identified(person(&uid)?),
            DocumentPrincipal::Visitor => {
                // Each visitor has a stable ledger but cannot choose another node's identity.
                let mut id = [0; 16];
                id.copy_from_slice(&conn.remote_id().as_bytes()[..16]);
                Principal::Visitor(Pid(u128::from_be_bytes(id)))
            }
        };
        let epoch = u64::try_from(access.epoch).map_err(message)?;
        self.host
            .refresh_workspace_role(&principal, epoch, role(&access))
            .map_err(message)?;
        Ok(principal)
    }

    fn close(&mut self, link: Pid) {
        if let Some(active) = self.links.remove(&link) {
            self.host.close(active.session);
            active
                .connection
                .close(0u32.into(), b"document session ended");
        }
    }

    fn revoke(&mut self) {
        let links = self.links.keys().copied().collect::<Vec<_>>();
        for id in links {
            self.close(id);
        }
        for (_, principal) in std::mem::take(&mut self.admitted) {
            self.host.revoke(&principal);
        }
        self.host.cancel_invitations();
        self.host.set_visitors(false);
    }

    async fn answer(&mut self, frame: &RequestFrame) -> Vec<u8> {
        let refuse = |why| encode(&Answer::Refused(why));
        let Ok(ask) = decode::<Ask>(&frame.ask) else {
            return refuse(Refused::Malformed);
        };
        let node = frame.connection.remote_id();
        let key = (node, frame.visitor);
        let Ok(principal) = self.authorize(&frame.connection, frame.visitor).await else {
            self.close(frame.link);
            self.admitted.remove(&key);
            return refuse(Refused::Revoked);
        };
        match &ask {
            Ask::Join { token, terms, .. } => {
                // The reliable exchange never needs a caller-supplied join id.
                // In particular a second node cannot claim a live session by replaying one.
                if terms.request.is_some() || self.links.contains_key(&frame.link) {
                    return refuse(Refused::Session);
                }
                if token.is_none() && self.admitted.get(&key) != Some(&principal) {
                    return refuse(Refused::NotAdmitted);
                }
                if self.admitted.len() >= MAX_SESSIONS && !self.admitted.contains_key(&key) {
                    return refuse(Refused::Full);
                }
            }
            Ask::Preflight { token, .. } => {
                if token.is_none() && self.admitted.get(&key) != Some(&principal) {
                    return refuse(Refused::NotAdmitted);
                }
            }
            Ask::Sync { session, .. }
            | Ask::Fetch { session, .. }
            | Ask::Edit { session, .. }
            | Ask::Leave { session } => {
                if !self.links.get(&frame.link).is_some_and(|s| {
                    s.session == *session
                        && s.peer == node
                        && s.visitor == frame.visitor
                        && s.principal == principal
                }) {
                    return refuse(Refused::Session);
                }
            }
        }
        let bytes = self
            .host
            .serve(&principal, &frame.ask, milliseconds(self.started));
        if matches!(ask, Ask::Join { .. })
            && let Ok(Answer::Welcome { session, .. }) = decode(&bytes)
        {
            self.admitted.insert(key, principal.clone());
            self.links.insert(
                frame.link,
                Link {
                    peer: node,
                    visitor: frame.visitor,
                    principal,
                    session,
                    connection: frame.connection.clone(),
                    pushes: frame.pushes.clone(),
                },
            );
        }
        bytes
    }

    // Re-read workspace and login grants before delivering unsolicited updates,
    // and when the Cell announces a policy or identity change.
    async fn refresh(&mut self, all: bool) {
        let ids = self.links.keys().copied().collect::<Vec<_>>();
        for id in ids {
            let Some(link) = self.links.get(&id) else {
                continue;
            };
            let updates = self.host.pushes(link.session);
            if !all && updates.is_empty() {
                continue;
            }
            let connection = link.connection.clone();
            let key = (link.peer, link.visitor);
            let principal = link.principal.clone();
            if self.authorize(&connection, key.1).await.as_ref().ok() != Some(&principal) {
                self.admitted.remove(&key);
                self.close(id);
                continue;
            }
            if let Some(link) = self.links.get(&id)
                && updates
                    .into_iter()
                    .any(|u| link.pushes.try_send(u).is_err())
            {
                // Do not buffer an unbounded stream behind a slow connection.
                // Rejoining will request the difference from the held revision.
                self.close(id);
            }
        }
    }

    fn relay(&mut self, ui: &Ui) {
        let now = milliseconds(self.started);
        if let Some(packet) = self.pointers.packet(now) {
            self.host.datagram(&self.operator, self.local, &packet, now);
        }
        self.host.expire(now);
        for (target, bytes) in self.host.datagrams() {
            if target == self.local {
                self.pointers.receive(&bytes, now);
            } else if let Some(link) = self.links.values().find(|link| link.session == target) {
                let _ = link.connection.send_datagram(bytes.into());
            }
        }
        self.pointers
            .display(ui, self.host.store().document(), self.ids, now);
    }

    fn move_by(&mut self, index: usize, count: usize) -> Result<()> {
        for _ in 0..count {
            let op = super::super::invite::step(
                self.host.store().document(),
                self.ids[index],
                if count > 1 { 10 } else { 100 },
            )?;
            self.host
                .accept_local(&Edit {
                    actor: None,
                    request: nucleus::new_uid("move").into(),
                    ops: vec![op],
                })
                .map_err(message)?;
        }
        Ok(())
    }
}

pub(super) async fn run(
    cell: Cell,
    wire: Arc<Wire>,
    start: Start,
    data: PathBuf,
    ui: Ui,
    mut actions: mpsc::Receiver<Action>,
) -> Result<()> {
    let mut incoming = wire.listen_documents().map_err(message)?;
    let (workspace, new) = match start {
        Start::Create { visitors } => (new_workspace(&cell, visitors).await?, true),
        Start::Host(uid) if nucleus::valid_uid(&uid, "workspace") => (uid, false),
        _ => return Err("Enter a hosted workspace UID".into()),
    };
    let grant = cell
        .engine
        .workspace_document_host(&workspace)
        .await
        .map_err(message)?;
    let reference = grant
        .document
        .filter(|id| nucleus::valid_uid(id, "document"))
        .ok_or("Workspace has no shared bracket document")?;
    let dir = data.join(&workspace).join(&reference);
    let store = tokio::task::spawn_blocking(move || open_store(&dir, new))
        .await
        .map_err(message)??;
    let mut room = Room::new(workspace, reference, wire, store)?;
    let mut changes = cell.engine.watch_query_changes();
    let (send, mut events) = mpsc::channel(64);
    let mut connections = JoinSet::new();
    room.describe(&ui);
    ui.put(ui.workspace, room.workspace.clone());
    ui.say("Hosting on this Cell. Invite a person by UID or issue a restricted visitor code.");
    loop {
        let now = milliseconds(room.started);
        let wake = room.pointers.wake(now);
        tokio::select! {
            action = actions.recv() => {
                match action {
                    None | Some(Action::Stop) => return Ok(()),
                    Some(Action::SetRole(uid, role)) => {
                        ui.put(ui.ticket, "");
                        match room.set_role(&cell, uid, role).await {
                            Ok(()) => ui.say("Workspace audience saved. Invitations also require the person's Cell permissions."),
                            Err(e) => ui.say(e),
                        }
                        room.describe(&ui);
                    }
                    Some(Action::Invite(uid)) => {
                        if let Err(e) = room.invite(&cell, uid, &ui).await {
                            ui.put(ui.ticket, "");
                            ui.say(e);
                        }
                    }
                    Some(Action::Revoke) => {
                        room.revoke();
                        ui.put(ui.ticket, "");
                        ui.say("Document invitations and remote sessions revoked");
                        room.describe(&ui);
                    }
                    Some(Action::Move(index, count)) => {
                        let result = room.move_by(index, count);
                        room.refresh(false).await;
                        room.describe(&ui);
                        ui.say(result.err().unwrap_or_else(|| format!("Accepted {count} moves")));
                    }
                    Some(Action::Disconnect | Action::Reconnect) => ui.say("Disconnect and reconnect are peer controls"),
                    Some(other) => room.pointers.action(other, room.ids),
                }
            }
            conn = incoming.recv() => {
                let Some(conn) = conn else { return Ok(()) };
                if connections.len() < MAX_SESSIONS {
                    connections.spawn(serve(conn, send.clone()));
                }
            }
            _ = connections.join_next(), if !connections.is_empty() => {}
            event = events.recv() => match event {
                Some(Event::Request(frame)) => {
                    let before = room.host.store().seen();
                    let reply = room.answer(&frame).await;
                    let _ = frame.reply.send(reply);
                    if room.host.store().seen() != before {
                        room.refresh(false).await;
                    }
                    room.describe(&ui);
                }
                Some(Event::Closed(id)) => {
                    room.close(id);
                    room.describe(&ui);
                }
                Some(Event::Presence(id, bytes)) => {
                    if let Some(link) = room.links.get(&id) {
                        room.host.datagram(&link.principal, link.session, &bytes, milliseconds(room.started));
                    }
                }
                None => return Ok(()),
            },
            _ = tokio::time::sleep(wake), if room.pointers.desired.is_some()
                || !room.pointers.others.is_empty() || room.host.relay().sharing() != 0 => {},
            _ = room.wire.endpoint().closed() => return Ok(()),
            _ = changes.changed() => {
                let access = cell.engine.workspace_document_host(&room.workspace).await.map_err(message)?;
                if access.document.as_deref() != Some(room.reference.as_str()) {
                    return Err("The workspace no longer hosts this document".into());
                }
                if cell.engine.workspace_document_access(&DocumentPrincipal::Visitor, &room.workspace).await.is_err() {
                    room.host.set_visitors(false);
                    room.admitted.retain(|(_,visitor),_| !visitor);
                }
                room.refresh(true).await;
            }
        }
        room.relay(&ui);
    }
}

async fn serve(incoming: IncomingDocument, events: mpsc::Sender<Event>) {
    let link = Pid::generate();
    let conn = &incoming.0;
    let (pushes, mut pending) = mpsc::channel::<Vec<u8>>(32);
    let deadline = tokio::time::sleep(DIAL_TIMEOUT);
    tokio::pin!(deadline);
    let mut admitted = false;
    loop {
        tokio::select! {
            _ = &mut deadline, if !admitted => break,
            stream = conn.accept_bi() => {
                let Ok((mut out, mut input)) = stream else { break };
                let Ok(Ok(bytes)) = timeout(DIAL_TIMEOUT, input.read_to_end(MAX_ASK)).await else { break };
                let Some((&kind, ask)) = bytes.split_first() else { break };
                if kind > 1 { break; }
                let (reply, answer) = oneshot::channel();
                let frame = RequestFrame {
                    link, connection: conn.clone(), visitor: kind == 1,
                    ask: ask.to_vec(), reply, pushes: pushes.clone(),
                };
                if events.send(Event::Request(frame)).await.is_err() { break; }
                let Ok(reply) = answer.await else { break };
                if !admitted {
                    admitted = matches!(decode::<Answer>(&reply), Ok(Answer::Welcome { .. }));
                }
                if reply.len() > MAX_FRAME_BYTES
                    || !matches!(timeout(DIAL_TIMEOUT, out.write_all(&reply)).await, Ok(Ok(())))
                    || out.finish().is_err() { break; }
            }
            update = pending.recv() => {
                let Some(update) = update else { break };
                let Ok(Ok(mut out)) = timeout(DIAL_TIMEOUT, conn.open_uni()).await else { break };
                if update.len() > MAX_FRAME_BYTES
                    || !matches!(timeout(DIAL_TIMEOUT, out.write_all(&update)).await, Ok(Ok(())))
                    || out.finish().is_err() { break; }
            }
            packet = conn.read_datagram(), if admitted => {
                let Ok(packet) = packet else { break };
                if packet.len() < MAX_DATAGRAM {
                    let _ = events.try_send(Event::Presence(link, packet.to_vec()));
                }
            }
        }
    }
    let _ = events.send(Event::Closed(link)).await;
}
