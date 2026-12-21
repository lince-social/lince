// non-lean-yet

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::{Engine, EngineError};

pub const LEASE: Duration = Duration::from_secs(30);
const MAX_DEVICES: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub organ: String,
    pub person: String,
    pub device: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tracks {
    pub microphone: bool,
    pub camera: bool,
    pub screen: bool,
    pub shared_audio: bool,
    /// Agents hosted by this device. No provider secrets or prompts cross the wire.
    #[serde(default)]
    pub fiotes: Vec<String>,
    /// Applies only to this device in the current call.
    #[serde(default)]
    pub allow_fiotes: bool,
    /// The screen source is one Park window, published under its guest media grant (stage 026,
    /// R0284): what both sides' call panels show of the stream. Absent from older peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowShare>,
}

/// The longest shared window title, the most guests named as holding input, and the longest name.
pub const MAX_SHARE_TITLE: usize = 128;
pub const MAX_CONTROLLERS: usize = 5;
pub const MAX_CONTROLLER_NAME: usize = 512;
/// The highest admitted picture rate of a window share.
pub const MAX_SHARE_RATE_HZ: u32 = 10;

/// A shared Park window as the call's participants see it: its title, the admitted picture rate,
/// when the grant ends (Unix seconds) and the guests the host lets operate it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowShare {
    pub title: String,
    pub rate_hz: u32,
    pub expires_at: u64,
    pub controllers: Vec<String>,
}

impl WindowShare {
    fn valid(&self) -> bool {
        self.title.len() <= MAX_SHARE_TITLE
            && !self.title.chars().any(char::is_control)
            && (1..=MAX_SHARE_RATE_HZ).contains(&self.rate_hz)
            && self.controllers.len() <= MAX_CONTROLLERS
            && self
                .controllers
                .iter()
                .all(|name| name.len() <= MAX_CONTROLLER_NAME)
    }
}

/// Input events one [`Signal::Input`] carries at most.
pub const MAX_INPUT_EVENTS: usize = 32;

/// A guest's pointer or key on the window another participant shares (stage 026, R0284), relayed
/// like any call signal. Points are fractions of the shared picture (0 to 1 across and down);
/// keys are keysyms with Shift (1), Ctrl (2), Alt (4) and logo (8). The receiving host applies an
/// event only to its shared window, and only while it has granted this sender input there.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    Motion {
        x: f32,
        y: f32,
    },
    Button {
        x: f32,
        y: f32,
        button: u32,
        pressed: bool,
    },
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    Key {
        keysym: u32,
        mods: u32,
        pressed: bool,
    },
}

impl InputEvent {
    /// Within bounds: points inside the picture, a pointer button (`BTN_LEFT` to `BTN_TASK`), at
    /// most ten wheel steps, a 29-bit keysym, only the four modifiers.
    pub fn valid(&self) -> bool {
        let unit = |v: f32| v.is_finite() && (0.0..=1.0).contains(&v);
        let steps = |v: f32| v.is_finite() && v.abs() <= 10.0;
        match *self {
            Self::Motion { x, y } => unit(x) && unit(y),
            Self::Button { x, y, button, .. } => {
                unit(x) && unit(y) && (0x110..=0x117).contains(&button)
            }
            Self::Wheel { x, y, dx, dy } => {
                unit(x) && unit(y) && steps(dx) && steps(dy) && (dx != 0.0 || dy != 0.0)
            }
            Self::Key { keysym, mods, .. } => {
                (1..=0x1fff_ffff).contains(&keysym) && mods & !0xf == 0
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Signal {
    Offer(String),
    Answer(String),
    Candidate {
        mid: String,
        line: i32,
        candidate: String,
    },
    /// A guest's input for the recipient's shared window: one to [`MAX_INPUT_EVENTS`] events.
    Input(Vec<InputEvent>),
}

impl Signal {
    fn len(&self) -> usize {
        match self {
            Self::Offer(value) | Self::Answer(value) => value.len(),
            Self::Candidate { mid, candidate, .. } => mid.len() + candidate.len(),
            Self::Input(events) => events.len() * 16,
        }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Offer(sdp) | Self::Answer(sdp) => {
                sdp.len() <= 65_536 && sdp.matches("m=").count() <= 5
            }
            Self::Candidate {
                mid,
                line,
                candidate,
            } => mid.len() <= 64 && (0..5).contains(line) && candidate.len() <= 4096,
            Self::Input(events) => {
                (1..=MAX_INPUT_EVENTS).contains(&events.len())
                    && events.iter().all(InputEvent::valid)
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Operation {
    Inspect,
    Start,
    Join {
        call: String,
    },
    Poll {
        call: String,
    },
    Tracks {
        call: String,
        tracks: Tracks,
    },
    Signal {
        call: String,
        to: Identity,
        signal: Signal,
    },
    Leave {
        call: String,
    },
    End {
        call: String,
    },
}

impl Operation {
    fn call(&self) -> Option<&str> {
        match self {
            Self::Inspect | Self::Start => None,
            Self::Join { call }
            | Self::Poll { call }
            | Self::Tracks { call, .. }
            | Self::Signal { call, .. }
            | Self::Leave { call }
            | Self::End { call } => Some(call),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub thread: String,
    pub person: Option<String>,
    pub device: String,
    pub name: String,
    pub operation: Operation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Participant {
    pub identity: Identity,
    pub name: String,
    pub organ_name: String,
    pub tracks: Tracks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub from: Identity,
    pub signal: Signal,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub call: Option<String>,
    pub started_at: Option<String>,
    pub participants: Vec<Participant>,
    pub signals: Vec<Envelope>,
    pub redirect: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Context {
    pub root: String,
    pub people: Vec<(String, String)>,
    pub organs: Vec<(String, String)>,
    pub current_organs: Vec<String>,
    pub admitted: Vec<String>,
    pub group: Option<crate::groups::SignedMembership>,
}

struct Occupant {
    participant: Participant,
    seen: Instant,
    inbox: VecDeque<Envelope>,
}

struct Active {
    id: String,
    root: String,
    started_at: String,
    started: Instant,
    starter: Participant,
    occupants: Vec<Occupant>,
}

#[derive(Default)]
pub(crate) struct Calls {
    active: BTreeMap<String, Active>,
    idle_sweeper: Option<oneshot::Sender<()>>,
}

impl Calls {
    /// Check and arm under the same lock as start. A rebind replaces the old idle
    /// waiter. Dropping the engine also closes the channel and releases the task.
    pub(crate) fn wait_if_idle(&mut self) -> Option<oneshot::Receiver<()>> {
        if !self.active.is_empty() {
            return None;
        }
        let (wake, wait) = oneshot::channel();
        self.idle_sweeper = Some(wake);
        Some(wait)
    }

    fn start(&mut self, thread: String, call: Active) {
        self.active.insert(thread, call);
        if let Some(wake) = self.idle_sweeper.take() {
            let _ = wake.send(());
        }
    }
}

fn denied(message: impl Into<String>) -> EngineError {
    EngineError::Consequence(message.into())
}

impl Engine {
    pub async fn call_context(
        &self,
        thread: &str,
        actor: Option<&str>,
    ) -> Result<Context, EngineError> {
        if !self.may_read_record(actor, thread).await? {
            return Err(denied("This thread is unavailable"));
        }
        let (root, _) = self.call_root(thread).await?;
        let people = if let Some(actor) = actor {
            store::records::get(&self.store.pool, actor)
                .await?
                .into_iter()
                .map(|person| (person.uid, person.head))
                .collect()
        } else {
            store::sqlx::query_as::<_, (String, String)>("SELECT uid, head FROM record WHERE kind = 'person' AND deleted_at IS NULL ORDER BY head LIMIT 256").fetch_all(&self.store.pool).await?
        };
        let mut organs = if self
            .require_permission(actor, "record:create")
            .await
            .is_ok()
        {
            store::sqlx::query_as::<_, (String, String)>("SELECT c.record_uid, r.head FROM organ_contact c JOIN record r ON r.uid = c.record_uid WHERE c.trust != 'blocked' AND c.node_id IS NOT NULL ORDER BY r.head LIMIT 256").fetch_all(&self.store.pool).await?
        } else {
            Vec::new()
        };
        let mut permitted_organs = Vec::new();
        for (uid, name) in organs.drain(..) {
            if self.may_read_record(actor, &uid).await? {
                permitted_organs.push((uid, name));
            }
        }
        let organs = permitted_organs;
        let mut admitted = Vec::new();
        for (person, _) in &people {
            if self.group_person_admitted(&root, person).await? {
                admitted.push(person.clone());
            }
        }
        let group = self.group(&root).await?;
        let current_organs = if let Some(group) = &group {
            group
                .membership
                .members
                .iter()
                .filter(|member| !member.removed)
                .map(|member| member.organ.clone())
                .collect()
        } else {
            store::sqlx::query_scalar("SELECT contact_organ FROM replica_grant WHERE root_record = ? ORDER BY contact_organ LIMIT 6")
                .bind(&root).fetch_all(&self.store.pool).await?
        };
        Ok(Context {
            root,
            people,
            organs,
            current_organs,
            admitted,
            group,
        })
    }
    fn call_transport(
        &self,
    ) -> Result<std::sync::Arc<dyn crate::enrolment::CellTransport>, EngineError> {
        self.enroller
            .lock()
            .map_err(|_| denied("Network unavailable"))?
            .as_ref()
            .and_then(|weak| weak.upgrade())
            .ok_or_else(|| denied("Start this Cell's network to make calls"))
    }

    async fn call_root(&self, thread: &str) -> Result<(String, String), EngineError> {
        let row = store::records::get(&self.store.pool, thread)
            .await?
            .ok_or_else(|| denied("Thread unavailable"))?;
        if row.kind != nucleus::RecordKind::Thread.as_str() || !row.is_active() {
            return Err(denied("Thread unavailable"));
        }
        let root = store::replica::root_of(&self.store.pool, thread)
            .await?
            .unwrap_or_else(|| thread.to_owned());
        let owner = store::records::get(&self.store.pool, &root)
            .await?
            .and_then(|record| record.organ_uid)
            .ok_or_else(|| denied("Thread owner unavailable"))?;
        Ok((root, owner))
    }

    pub async fn call_for_session(
        &self,
        thread: String,
        selected_person: Option<String>,
        actor: Option<&str>,
        device: &str,
        operation: Operation,
    ) -> Result<Snapshot, EngineError> {
        let person = match (actor, selected_person) {
            (Some(actor), Some(person)) if actor != person => {
                return Err(denied("A call cannot use another person's identity"));
            }
            (Some(actor), _) => Some(actor.to_owned()),
            (None, person) => person,
        };
        if !self
            .may_read_record(person.as_deref().or(actor), &thread)
            .await?
        {
            return Err(denied("This thread is unavailable"));
        }
        let (root, owner) = self.call_root(&thread).await?;
        let name = if let Some(person) = &person {
            if !store::people::is_active(&self.store.pool, person).await? {
                return Err(denied("Choose an active person"));
            }
            if self.group(&root).await?.is_some()
                && !self.group_person_admitted(&root, person).await?
            {
                return Err(denied("Your Organ must admit this person to the group"));
            }
            store::records::get(&self.store.pool, person)
                .await?
                .ok_or_else(|| denied("Person unavailable"))?
                .head
        } else if matches!(operation, Operation::Inspect) {
            String::new()
        } else {
            return Err(denied("Choose the person who is joining"));
        };
        let local = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| denied("No local Organ"))?;
        let request = Request {
            thread,
            person,
            device: device.into(),
            name,
            operation,
        };
        let transport = self.call_transport()?;
        let node = self.call_coordinator(&root, &owner).await?;
        let local_node = transport.local_node_id();
        if Some(&node) == local_node.as_ref() {
            self.coordinate_call(&local.uid, request).await
        } else {
            transport.call(&node, request).await
        }
    }

    async fn call_coordinator(&self, root: &str, owner: &str) -> Result<String, EngineError> {
        if let Some(group) = self.group(root).await? {
            let node = group
                .membership
                .members
                .into_iter()
                .find(|member| member.organ == owner && member.accepted && !member.removed)
                .map(|member| member.node_id)
                .ok_or_else(|| denied("Group coordinator unavailable"))?;
            if let Some(roster) = self.roster_of(owner).await?
                && (!crate::roster::roster_signature_is_valid(&roster)
                    || !roster
                        .roster
                        .cells
                        .iter()
                        .any(|cell| cell.node_id == node && cell.may(crate::roster::CAP_REPRESENT)))
            {
                return Err(denied(
                    "The group coordinating Cell is no longer authorized",
                ));
            }
            return Ok(node);
        }
        if let Some(roster) = self.roster_of(owner).await? {
            if !crate::roster::roster_signature_is_valid(&roster) {
                return Err(denied("The coordinating Cell's authorization has expired"));
            }
            let creator: Option<String> = store::sqlx::query_scalar("SELECT actor_cell FROM sync_op WHERE tbl = 'record' AND uid = ? AND organ_uid = ? ORDER BY hlc LIMIT 1")
                .bind(root).bind(owner).fetch_optional(&self.store.pool).await?;
            if let Some(cell) = roster.roster.cells.iter().find(|cell| {
                Some(&cell.cell_uid) == creator.as_ref() && cell.may(crate::roster::CAP_REPRESENT)
            }) {
                return Ok(cell.node_id.clone());
            }
            return Err(denied("The owning Organ has no coordinating Cell"));
        }
        if store::organs::local(&self.store.pool)
            .await?
            .is_some_and(|local| local.uid == owner)
        {
            return self
                .call_transport()?
                .local_node_id()
                .ok_or_else(|| denied("Coordinator unavailable"));
        }
        store::organs::contact(&self.store.pool, owner)
            .await?
            .filter(|contact| contact.trust != "blocked")
            .and_then(|contact| contact.node_id)
            .ok_or_else(|| denied("The owning Organ is unavailable"))
    }

    async fn call_organ_allowed(&self, root: &str, organ: &str) -> Result<bool, EngineError> {
        let local = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| denied("No local Organ"))?;
        if organ != local.uid
            && store::organs::contact(&self.store.pool, organ)
                .await?
                .is_none_or(|contact| contact.trust == "blocked")
        {
            return Ok(false);
        }
        if let Some(group) = self.group(root).await? {
            return Ok(group
                .membership
                .members
                .iter()
                .any(|member| member.organ == organ && member.accepted && !member.removed));
        }
        Ok(
            organ == local.uid
                || store::replica::is_accepted(&self.store.pool, root, organ).await?,
        )
    }

    async fn call_person_allowed(
        &self,
        root: &str,
        thread: &str,
        identity: &Identity,
    ) -> Result<bool, EngineError> {
        if !self.call_organ_allowed(root, &identity.organ).await? {
            return Ok(false);
        }
        if store::organs::local(&self.store.pool)
            .await?
            .is_some_and(|local| local.uid == identity.organ)
        {
            return Ok(
                store::people::is_active(&self.store.pool, &identity.person).await?
                    && self.may_read_record(Some(&identity.person), thread).await?
                    && (self.group(root).await?.is_none()
                        || self.group_person_admitted(root, &identity.person).await?),
            );
        }
        Ok(true)
    }

    pub async fn coordinate_call(
        &self,
        organ: &str,
        request: Request,
    ) -> Result<Snapshot, EngineError> {
        if request.device.is_empty()
            || request.device.len() > 128
            || request.name.len() > 512
            || request
                .person
                .as_ref()
                .is_some_and(|person| !nucleus::valid_uid(person, "r"))
        {
            return Err(denied("Invalid call identity"));
        }
        let (root, owner) = self.call_root(&request.thread).await?;
        if !self.call_organ_allowed(&root, organ).await? {
            return Err(denied("This Organ cannot enter this call"));
        }
        let node = self.call_coordinator(&root, &owner).await?;
        if self.call_transport()?.local_node_id().as_ref() != Some(&node) {
            return Ok(Snapshot {
                redirect: Some(node),
                ..Default::default()
            });
        }
        let identity = Identity {
            organ: organ.into(),
            person: request.person.clone().unwrap_or_default(),
            device: request.device.clone(),
        };
        if !matches!(request.operation, Operation::Inspect)
            && !self
                .call_person_allowed(&root, &request.thread, &identity)
                .await?
        {
            return Err(denied("This person cannot enter this call"));
        }
        let mut calls = self.calls.lock().await;
        self.prune_call(&mut calls, &request.thread).await?;
        if matches!(request.operation, Operation::Start)
            && !calls.active.contains_key(&request.thread)
        {
            if calls.active.len() >= 32 {
                return Err(denied("This Cell has too many active calls"));
            }
            let organ_name = store::records::get(&self.store.pool, organ)
                .await?
                .map_or_else(|| organ.into(), |row| row.head);
            let starter = Participant {
                identity: identity.clone(),
                name: request.name.clone(),
                organ_name,
                tracks: Tracks::default(),
            };
            calls.start(
                request.thread.clone(),
                Active {
                    id: nucleus::new_uid("r"),
                    root: root.clone(),
                    started_at: nucleus::execution::now().to_rfc3339(),
                    started: Instant::now(),
                    starter,
                    occupants: Vec::new(),
                },
            );
        }
        let Some(active) = calls.active.get_mut(&request.thread) else {
            return if matches!(
                request.operation,
                Operation::Inspect | Operation::Leave { .. } | Operation::Poll { .. }
            ) {
                Ok(Snapshot::default())
            } else {
                Err(denied("The call has ended"))
            };
        };
        if request.operation.call().is_some_and(|id| id != active.id) {
            return Err(denied(
                "This call has ended; join the current call explicitly",
            ));
        }
        let mut index = active
            .occupants
            .iter()
            .position(|occupant| occupant.participant.identity == identity);
        if matches!(request.operation, Operation::Start | Operation::Join { .. }) && index.is_none()
        {
            if active.occupants.len() >= MAX_DEVICES {
                return Err(denied("This call already has six devices"));
            }
            if active.occupants.iter().any(|occupant| {
                occupant.participant.identity.organ == identity.organ
                    && occupant.participant.identity.person == identity.person
            }) {
                return Err(denied("This person is already using another device"));
            }
            let organ_name = store::records::get(&self.store.pool, organ)
                .await?
                .map_or_else(|| organ.into(), |row| row.head);
            index = Some(active.occupants.len());
            active.occupants.push(Occupant {
                participant: Participant {
                    identity: identity.clone(),
                    name: request.name,
                    organ_name,
                    tracks: Tracks::default(),
                },
                seen: Instant::now(),
                inbox: VecDeque::new(),
            });
        }
        if !matches!(request.operation, Operation::Inspect) && index.is_none() {
            return Err(denied("Join this call before sending controls"));
        }
        if let Some(index) = index {
            active.occupants[index].seen = Instant::now();
        }
        let polling = matches!(request.operation, Operation::Poll { .. });
        match request.operation {
            Operation::Tracks { tracks, .. } => {
                if tracks.fiotes.len() > 6
                    || tracks.fiotes.iter().any(|label| {
                        label.trim().is_empty() || label.len() > 512 || label.chars().any(char::is_control)
                    })
                {
                    return Err(denied("Invalid call Fiote announcement"));
                }
                if tracks
                    .window
                    .as_ref()
                    .is_some_and(|share| !tracks.screen || !share.valid())
                {
                    return Err(denied("Invalid window share"));
                }
                if tracks.screen
                    && active.occupants.iter().any(|occupant| {
                        occupant.participant.identity != identity
                            && occupant.participant.tracks.screen
                    })
                {
                    return Err(denied("Someone is already sharing a screen"));
                }
                let index =
                    index.ok_or_else(|| denied("Join this call before sending controls"))?;
                active.occupants[index].participant.tracks = tracks;
            }
            Operation::Signal { to, signal, .. } => {
                if !signal.valid() || to == identity {
                    return Err(denied("Invalid call signal"));
                }
                let recipient = active
                    .occupants
                    .iter_mut()
                    .find(|occupant| occupant.participant.identity == to)
                    .ok_or_else(|| denied("The recipient has left"))?;
                if recipient.inbox.len() >= 64
                    || recipient
                        .inbox
                        .iter()
                        .map(|envelope| envelope.signal.len())
                        .sum::<usize>()
                        + signal.len()
                        > 262_144
                {
                    return Err(denied("The recipient is not receiving call signals"));
                }
                recipient.inbox.push_back(Envelope {
                    from: identity.clone(),
                    signal,
                });
            }
            Operation::Leave { .. } => {
                if let Some(index) = index.take() {
                    active.occupants.remove(index);
                }
            }
            Operation::End { .. } => {
                if active.starter.identity != identity {
                    return Err(denied(
                        "Only the person who started this call can end it for everyone",
                    ));
                }
                active.occupants.clear();
                index = None;
            }
            _ => {}
        }
        if active.occupants.is_empty() {
            let ended = calls
                .active
                .remove(&request.thread)
                .ok_or_else(|| denied("The call has ended"))?;
            if let Err(error) = self.complete_call(&request.thread, &ended).await {
                calls.active.insert(request.thread, ended);
                return Err(error);
            }
            return Ok(Snapshot::default());
        }
        let signals = if polling {
            index
                .map(|index| active.occupants[index].inbox.drain(..).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Snapshot {
            call: Some(active.id.clone()),
            started_at: Some(active.started_at.clone()),
            participants: active
                .occupants
                .iter()
                .map(|occupant| occupant.participant.clone())
                .collect(),
            signals,
            redirect: None,
        })
    }

    async fn prune_call(&self, calls: &mut Calls, thread: &str) -> Result<(), EngineError> {
        if let Some(active) = calls.active.get_mut(thread) {
            let mut retained = Vec::new();
            for occupant in active.occupants.drain(..) {
                if occupant.seen.elapsed() < LEASE
                    && self
                        .call_person_allowed(&active.root, thread, &occupant.participant.identity)
                        .await?
                {
                    retained.push(occupant);
                }
            }
            active.occupants = retained;
            let present: Vec<_> = active
                .occupants
                .iter()
                .map(|occupant| occupant.participant.identity.clone())
                .collect();
            for occupant in &mut active.occupants {
                occupant
                    .inbox
                    .retain(|envelope| present.contains(&envelope.from));
            }
            if active.occupants.is_empty()
                && let Some(ended) = calls.active.remove(thread)
            {
                if let Err(error) = self.complete_call(thread, &ended).await {
                    calls.active.insert(thread.into(), ended);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    pub async fn sweep_calls(&self) -> Result<(), EngineError> {
        let mut calls = self.calls.lock().await;
        let threads: Vec<_> = calls.active.keys().cloned().collect();
        for thread in threads {
            self.prune_call(&mut calls, &thread).await?;
        }
        Ok(())
    }

    async fn complete_call(&self, thread: &str, call: &Active) -> Result<(), EngineError> {
        let root = store::replica::root_of(&self.store.pool, thread).await?;
        if store::records::get(&self.store.pool, &call.id)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let body = serde_json::json!({ "started_by": call.starter.name, "started_by_person": call.starter.identity.person, "started_by_organ": call.starter.identity.organ, "organ": call.starter.organ_name, "started_at": call.started_at, "duration_seconds": call.started.elapsed().as_secs() });
        let local = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| denied("No local Organ"))?;
        let predicate = store::vocabulary::feature_write(&self.store.pool, "call").await?;
        let mut transaction = store::write_tx(&self.store.pool).await?;
        let record = store::records::create_with_uid_on(
            &mut transaction,
            &call.id,
            store::records::NewRecord {
                slug: None,
                kind: nucleus::RecordKind::CallSession,
                head: "Call",
                body: &body.to_string(),
                quantity: store::exact::one(),
            },
            &local.uid,
            root.as_deref(),
        )
        .await?;
        store::assertions::insert_tx(
            &mut transaction,
            &nucleus::new_uid("a"),
            store::assertions::NewAssertion {
                subject_uid: &record.uid,
                predicate_uid: &predicate,
                object_uid: Some(thread),
                role: store::assertions::AssertionRole::Ordinary,
                quantity: None,
                unit_uid: None,
                asserted_by: None,
            },
        )
        .await?;
        transaction.commit().await?;
        self.notify_query_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_cleanup_wakes_on_start_and_parks_after_the_last_call() {
        use oneshot::error::TryRecvError;

        let mut calls = Calls::default();
        let mut old = calls.wait_if_idle().unwrap();
        let mut waiting = calls.wait_if_idle().unwrap();
        assert!(matches!(old.try_recv(), Err(TryRecvError::Closed)));
        assert!(matches!(waiting.try_recv(), Err(TryRecvError::Empty)));
        calls.start(
            "thread".into(),
            Active {
                id: "call".into(),
                root: "root".into(),
                started_at: String::new(),
                started: Instant::now(),
                starter: Participant {
                    identity: Identity {
                        organ: "local".into(),
                        person: "person".into(),
                        device: "device".into(),
                    },
                    name: String::new(),
                    organ_name: String::new(),
                    tracks: Tracks::default(),
                },
                occupants: Vec::new(),
            },
        );
        waiting.try_recv().unwrap();
        // A failed completion keeps a call with no occupants in the retry set.
        assert!(calls.wait_if_idle().is_none());
        calls.active.clear();
        let mut waiting = calls.wait_if_idle().unwrap();
        assert!(matches!(waiting.try_recv(), Err(TryRecvError::Empty)));
        drop(calls);
        assert!(matches!(waiting.try_recv(), Err(TryRecvError::Closed)));
    }

    #[test]
    fn input_signals_are_bounded() {
        let click = InputEvent::Button {
            x: 0.5,
            y: 1.0,
            button: 0x110,
            pressed: true,
        };
        assert!(Signal::Input(vec![click]).valid());
        assert!(!Signal::Input(Vec::new()).valid(), "no events");
        assert!(
            !Signal::Input(vec![click; MAX_INPUT_EVENTS + 1]).valid(),
            "too many events"
        );
        assert!(Signal::Input(vec![click; MAX_INPUT_EVENTS]).valid());
        for bad in [
            InputEvent::Motion { x: -0.1, y: 0.0 },
            InputEvent::Motion {
                x: f32::NAN,
                y: 0.0,
            },
            InputEvent::Motion {
                x: 0.0,
                y: f32::INFINITY,
            },
            InputEvent::Button {
                x: 0.0,
                y: 0.0,
                button: 0x118,
                pressed: true,
            },
            InputEvent::Wheel {
                x: 0.0,
                y: 0.0,
                dx: 0.0,
                dy: 0.0,
            },
            InputEvent::Wheel {
                x: 0.0,
                y: 0.0,
                dx: 0.0,
                dy: 10.5,
            },
            InputEvent::Key {
                keysym: 0,
                mods: 0,
                pressed: true,
            },
            InputEvent::Key {
                keysym: 0x2000_0000,
                mods: 0,
                pressed: true,
            },
            InputEvent::Key {
                keysym: 0x61,
                mods: 0x10,
                pressed: true,
            },
        ] {
            assert!(!bad.valid(), "{bad:?}");
            assert!(!Signal::Input(vec![click, bad]).valid(), "{bad:?}");
        }
        assert_eq!(Signal::Input(vec![click; 4]).len(), 64);
    }

    #[test]
    fn a_window_share_is_bounded_and_older_peers_tracks_still_read() {
        let share = WindowShare {
            title: "Editor".into(),
            rate_hz: 10,
            expires_at: 1,
            controllers: vec!["Ana".into()],
        };
        assert!(share.valid());
        for bad in [
            WindowShare {
                title: "x".repeat(MAX_SHARE_TITLE + 1),
                ..share.clone()
            },
            WindowShare {
                title: "a\nb".into(),
                ..share.clone()
            },
            WindowShare {
                rate_hz: 0,
                ..share.clone()
            },
            WindowShare {
                rate_hz: MAX_SHARE_RATE_HZ + 1,
                ..share.clone()
            },
            WindowShare {
                controllers: vec![String::new(); MAX_CONTROLLERS + 1],
                ..share.clone()
            },
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
        let old: Tracks = serde_json::from_str(
            r#"{"microphone":true,"camera":false,"screen":true,"shared_audio":false}"#,
        )
        .unwrap();
        assert_eq!(old.window, None);
        let plain = serde_json::to_string(&Tracks::default()).unwrap();
        assert!(!plain.contains("window"), "{plain}");
    }
}
