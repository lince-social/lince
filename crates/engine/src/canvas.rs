mod editor;
pub mod scene_edits;
pub use editor::Editor;

use crate::{Engine, EngineError, actions::ActionOutcome};
use nucleus::canvas::{
    Component, Descriptor, Mutation, Request, Response, scene::operation as scene,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Clone, serde::Serialize)]
pub struct CanvasInfo {
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Context {
    pub actor: Option<String>,
    pub origin: Option<nucleus::component::composition::Origin>,
}

enum ExpectedResponse {
    Registry,
    Scene(scene::Request),
    Element { placement: String },
    Export { name: String },
    Snapshot,
    Mutation { request_id: String, revision: u64 },
    Receipt { request_id: String },
}

impl From<&Request> for ExpectedResponse {
    fn from(request: &Request) -> Self {
        match request {
            Request::Registry => Self::Registry,
            Request::Scene { query, .. } => Self::Scene(query.clone()),
            Request::InspectElement { placement, .. } => Self::Element {
                placement: placement.clone(),
            },
            Request::Export { name, .. } => Self::Export { name: name.clone() },
            Request::Inspect { .. } => Self::Snapshot,
            Request::Mutate {
                request_id,
                expected_revision,
                ..
            } => Self::Mutation {
                request_id: request_id.clone(),
                revision: *expected_revision,
            },
            Request::Receipt { request_id } => Self::Receipt {
                request_id: request_id.clone(),
            },
        }
    }
}

tokio::task_local! {
    static WORKSPACE_EDIT: (Arc<AtomicBool>, [u8;32]);
}

pub struct Call {
    workspace: Option<Arc<AtomicBool>>,
    pub request: Request,
    pub context: Context,
    #[cfg(feature = "measure")]
    scene_enqueued: Option<(std::time::Instant, usize)>,
    live: Arc<AtomicBool>,
    canvas_live: Arc<AtomicBool>,
    reply: Option<oneshot::Sender<Result<Response, String>>>,
}

impl Call {
    pub fn from_workspace(&self, work: &WorkspaceCall) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|live| Arc::ptr_eq(live, &work.live) && live.load(Ordering::Acquire))
    }

    pub fn is_cancelled(&self) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|live| !live.load(Ordering::Acquire))
            || !self.live.load(Ordering::Acquire)
            || !self.canvas_live.load(Ordering::Acquire)
            || self.reply.as_ref().is_none_or(oneshot::Sender::is_closed)
    }

    pub fn complete(mut self, response: Result<Response, String>) -> Result<(), String> {
        if self.is_cancelled() {
            return Err(
                "This canvas request expired or was revoked. Inspect actual state before retrying."
                    .into(),
            );
        }
        self.reply
            .take()
            .ok_or("The canvas request already completed.")?
            .send(response)
            .map_err(|_| {
                "The canvas caller disconnected; inspect actual state before retrying.".into()
            })
    }
}

pub struct Receiver {
    pub info: CanvasInfo,
    wake: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
    receiver: mpsc::Receiver<Call>,
    live: Arc<AtomicBool>,
}

impl Receiver {
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(wake));
    }

    pub fn has_pending(&self) -> bool {
        !self.receiver.is_empty()
    }

    pub fn try_recv(&mut self) -> Result<Call, tokio::sync::mpsc::error::TryRecvError> {
        let call = self.receiver.try_recv()?;
        #[cfg(feature = "measure")]
        if let Some((start, bytes)) = call.scene_enqueued {
            tracing::debug!(target: "engine::scene_edits", request_bytes = bytes, queue_us = start.elapsed().as_micros(), remaining_calls = self.receiver.len(), "Scene request admitted and dequeued");
        }
        Ok(call)
    }

    pub async fn recv(&mut self) -> Option<Call> {
        self.receiver.recv().await
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

struct Host {
    wake: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
    info: CanvasInfo,
    registry: Arc<Vec<Descriptor>>,
    sender: mpsc::Sender<Call>,
    live: Arc<AtomicBool>,
}

type ResultWatch = watch::Sender<Option<Result<Response, String>>>;

struct Receipt {
    hash: [u8; 32],
    result: ResultWatch,
    authority: Authority,
    valid: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Authority {
    host: std::sync::Weak<AtomicBool>,
    grant: Option<std::sync::Weak<AtomicBool>>,
    actor: Option<String>,
    origin: Option<nucleus::component::composition::Origin>,
    external: Option<String>,
}

impl Authority {
    fn new(host: &Arc<AtomicBool>, context: &Context) -> Self {
        Self {
            host: Arc::downgrade(host),
            grant: WORKSPACE_EDIT
                .try_with(|(work, _)| Arc::downgrade(work))
                .ok(),
            actor: context.actor.clone(),
            origin: context.origin.clone(),
            external: crate::operation_origin::external_agent().map(|agent| agent.id),
        }
    }

    fn live(&self) -> bool {
        let active = |token: &std::sync::Weak<AtomicBool>| {
            token.upgrade().is_some_and(|v| v.load(Ordering::Acquire))
        };
        active(&self.host) && self.grant.as_ref().is_none_or(active)
    }

    fn matches(&self, other: &Self) -> bool {
        self.host.ptr_eq(&other.host)
            && self.actor == other.actor
            && self.origin == other.origin
            && self.external == other.external
            && match (&self.grant, &other.grant) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
    }
}

impl Receipt {
    fn check(&self, viewer: &Authority) -> Result<(), String> {
        if self.valid.load(Ordering::Acquire) && self.authority.matches(viewer) && viewer.live() {
            Ok(())
        } else {
            Err("The canvas receipt is unavailable for this session.".into())
        }
    }
}

#[derive(Default)]
pub(crate) struct Broker {
    hosts: Mutex<BTreeMap<String, Host>>,
    workspace: Mutex<Option<mpsc::Sender<WorkspaceCall>>>,
    receipts: Mutex<BTreeMap<String, Receipt>>,
    pending: Mutex<Vec<(Context, std::sync::Weak<AtomicBool>)>>,
}

struct Pending(Arc<AtomicBool>);
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Broker {
    fn register(
        &self,
        id: String,
        name: String,
        registry: Arc<Vec<Descriptor>>,
    ) -> Result<Receiver, String> {
        if !nucleus::valid_uid(&id, "canvas") || name.trim().is_empty() || name.len() > 256 {
            return Err("Use a stable canvas UID and a name of at most 256 bytes.".into());
        }
        nucleus::canvas::validate_registry(&registry)?;
        let mut hosts = self
            .hosts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        hosts.retain(|_, host| host.live.load(Ordering::Acquire));
        if hosts.contains_key(&id) {
            return Err("This canvas is already connected.".into());
        }
        if hosts.len() >= 8 {
            return Err("At most eight local canvases can be connected.".into());
        }
        let (sender, receiver) = mpsc::channel(32);
        let live = Arc::new(AtomicBool::new(true));
        let wake = Arc::new(Mutex::new(None));
        let info = CanvasInfo {
            id: id.clone(),
            name,
        };
        hosts.insert(
            id,
            Host {
                wake: wake.clone(),
                info: info.clone(),
                registry,
                sender,
                live: live.clone(),
            },
        );
        Ok(Receiver {
            wake,
            info,
            receiver,
            live,
        })
    }

    fn list(&self) -> Vec<CanvasInfo> {
        self.hosts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .filter(|host| host.live.load(Ordering::Acquire))
            .map(|host| host.info.clone())
            .collect()
    }

    fn target(
        &self,
        id: Option<&str>,
    ) -> Result<
        (
            String,
            Arc<Vec<Descriptor>>,
            mpsc::Sender<Call>,
            Arc<AtomicBool>,
        ),
        String,
    > {
        let hosts = self
            .hosts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut available = hosts
            .values()
            .filter(|host| host.live.load(Ordering::Acquire));
        let host = if let Some(id) = id {
            hosts
                .get(id)
                .filter(|host| host.live.load(Ordering::Acquire))
                .ok_or("The requested local canvas is not connected.")?
        } else {
            let host = available.next().ok_or("No local canvas is connected. Open a supported native canvas to use layout Actions.")?;
            if available.next().is_some() {
                return Err("Choose an explicit canvas: more than one is connected.".into());
            }
            host
        };
        Ok((
            host.info.id.clone(),
            host.registry.clone(),
            host.sender.clone(),
            host.live.clone(),
        ))
    }

    pub(crate) fn revoke(&self, agent: &str, thread: &str) {
        for receipt in self
            .receipts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
        {
            if receipt
                .authority
                .origin
                .as_ref()
                .is_some_and(|o| o.agent == agent && o.thread == thread)
            {
                receipt.valid.store(false, Ordering::Release);
            }
        }
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|(context, live)| {
            let Some(live) = live.upgrade() else {
                return false;
            };
            if context
                .origin
                .as_ref()
                .is_some_and(|origin| origin.agent == agent && origin.thread == thread)
            {
                live.store(false, Ordering::Release);
            }
            live.load(Ordering::Acquire)
        });
    }

    async fn dispatch(
        &self,
        id: &str,
        mut request: Request,
        context: Context,
        sender: mpsc::Sender<Call>,
        canvas_live: Arc<AtomicBool>,
    ) -> Result<Response, String> {
        let authority = Authority::new(&canvas_live, &context);
        if authority.grant.is_none()
            && (authority.origin.is_some() || authority.external.is_some())
            && let Request::Mutate {
                mutation: Mutation::Undo { receipt } | Mutation::UndoChanges { receipt },
                ..
            } = &request
        {
            let receipts = self
                .receipts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let original = receipts
                .get(&format!("{id}:{receipt}"))
                .ok_or("No reversible edit for this session.")?;
            original.check(&authority)?;
            if !matches!(&*original.result.borrow(), Some(Ok(Response::Receipt { receipt: saved })) if &saved.request_id == receipt)
            {
                return Err("No reversible edit for this session.".into());
            }
        }
        let key = match &request {
            Request::Mutate { request_id, .. } => Some(format!("{id}:{request_id}")),
            Request::Receipt { request_id } => {
                let receipts = self
                    .receipts
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match receipts.get(&format!("{id}:{request_id}")) {
                    Some(receipt) => receipt.check(&authority)?,
                    None if authority.origin.is_some() || authority.external.is_some() => {
                        return Err("No receipt for this caller.".into());
                    }
                    None => (),
                }
                None
            }
            _ => None,
        };
        let mut result_watch = None;
        if let Some(key) = &key {
            let hash = nucleus::json::sha256(&request).map_err(|e| e.to_string())?;
            let cached = {
                let mut receipts = self
                    .receipts
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(receipt) = receipts.get(key) {
                    receipt.check(&authority)?;
                    if receipt.hash != hash {
                        return Err(
                            "This canvas request ID was already used for different parameters."
                                .into(),
                        );
                    }
                    if matches!(*receipt.result.borrow(), Some(Ok(_)))
                        && authority.grant.is_none()
                        && let Request::Mutate {
                            request_id,
                            mutation,
                            ..
                        } = &request
                        && !matches!(mutation, Mutation::OwnerEdit { .. })
                    {
                        request = Request::Receipt {
                            request_id: request_id.clone(),
                        };
                        None
                    } else {
                        Some((receipt.result.subscribe(), receipt.valid.clone()))
                    }
                } else {
                    if receipts.len() >= 256 {
                        let oldest = receipts
                            .iter()
                            .find(|(_, receipt)| receipt.result.borrow().is_some())
                            .map(|(key, _)| key.clone())
                            .ok_or("Too many pending canvas requests.")?;
                        receipts.remove(&oldest);
                    }
                    let (result, _) = watch::channel(None);
                    result_watch = Some(result.clone());
                    receipts.insert(
                        key.clone(),
                        Receipt {
                            hash,
                            result,
                            authority: authority.clone(),
                            valid: Arc::new(AtomicBool::new(true)),
                        },
                    );
                    None
                }
            };
            if let Some((mut cached, valid)) = cached {
                loop {
                    if let Some(result) = cached.borrow_and_update().clone() {
                        if !valid.load(Ordering::Acquire) || !authority.live() {
                            return Err("This canvas request was revoked.".into());
                        }
                        return result;
                    }
                    tokio::time::timeout(Duration::from_secs(15), cached.changed()).await.map_err(|_| "The earlier canvas request is unresolved. Inspect actual state before retrying.")?.map_err(|_| "The earlier canvas caller disconnected. Inspect actual state before retrying.")?;
                }
            }
        }
        let live = Arc::new(AtomicBool::new(true));
        let _pending = Pending(live.clone());
        {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pending.retain(|(_, live)| {
                live.upgrade()
                    .is_some_and(|live| live.load(Ordering::Acquire))
            });
            if pending.len() >= 64 {
                let error = "Too many pending canvas requests.".to_string();
                if let Some(watch) = result_watch {
                    watch.send_replace(Some(Err(error.clone())));
                }
                return Err(error);
            }
            pending.push((context.clone(), Arc::downgrade(&live)));
        }
        let (reply, answer) = oneshot::channel();
        #[cfg(feature = "measure")]
        let scene_enqueued = if matches!(request, Request::Scene { .. }) {
            Some((
                std::time::Instant::now(),
                nucleus::json::encoded_len(&request).map_err(|e| e.to_string())?,
            ))
        } else {
            None
        };
        let call = Call {
            workspace: WORKSPACE_EDIT.try_with(|(live, _)| live.clone()).ok(),
            #[cfg(feature = "measure")]
            scene_enqueued,
            request,
            context,
            live,
            canvas_live,
            reply: Some(reply),
        };
        let sent = sender.try_send(call);
        if sent.is_ok() {
            let wake = self
                .hosts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(id)
                .and_then(|host| {
                    host.wake
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone()
                });
            if let Some(wake) = wake {
                wake();
            }
        }
        let result = match sent {
            Ok(()) => match tokio::time::timeout(Duration::from_secs(15), answer).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err("The canvas disconnected before acknowledging. Inspect actual state before retrying.".into()),
                Err(_) => Err("The canvas did not acknowledge within 15 seconds. An edit may have applied; inspect actual state before retrying.".into()),
            },
            Err(_) => Err("The canvas request queue is unavailable or full.".into()),
        };
        if let Some(watch) = result_watch {
            watch.send_replace(Some(result.clone()));
        }
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceSide {
    Left,
    Right,
    Above,
    Below,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WorkspacePosition {
    Auto,
    Beside(WorkspaceSide),
    At([f64; 2]),
}

impl WorkspacePosition {
    pub fn parse(request: &serde_json::Value) -> Result<Self, &'static str> {
        match (request.get("side"), request.get("x"), request.get("y")) {
            (None, None, None) => Ok(Self::Auto),
            (Some(side), None, None) => serde_json::from_value(side.clone())
                .map(Self::Beside)
                .map_err(|_| "Use left, right, above or below for side."),
            (None, Some(x), Some(y)) => {
                let coordinate = |v: &serde_json::Value| {
                    v.as_f64()
                        .filter(|n| n.is_finite() && n.abs() <= (1u64 << 52) as f64)
                        .ok_or("Use numeric workspace coordinates within ±2^52 units.")
                };
                Ok(Self::At([coordinate(x)?, coordinate(y)?]))
            }
            _ => Err("Choose a side or specify both x and y, without a side."),
        }
    }
}

pub struct WorkspaceCall {
    pub record: String,
    pub who: String,
    pub thread: String,
    pub request: serde_json::Value,
    pub live: Arc<AtomicBool>,
    pub reply: oneshot::Sender<Result<serde_json::Value, String>>,
}

impl WorkspaceCall {
    pub const DECLINED: &str = "The operator declined workspace access";
    pub const STOPPED: &str = "The operator stopped this turn";
    pub const INSPECT_AGAIN: &str = "Inspect the subject again in this turn before continuing.";
    pub const CHANGED: &str =
        "The workspace changed. Inspect again and keep the person's corrections.";
    pub const TIMEOUT: Duration = Duration::from_secs(120);
}

impl Engine {
    pub async fn act_workspace_edit(
        &self,
        live: Arc<AtomicBool>,
        canvas: String,
        request: Request,
    ) -> Result<ActionOutcome, String> {
        let Request::Mutate { .. } = &request else {
            return Err("Only a reviewed workspace edit can use this route.".into());
        };
        request.validate()?;
        let origin = self
            .canvas
            .pending
            .lock()
            .map_err(|_| "Desktop unavailable")?
            .iter()
            .find_map(|(context, weak)| {
                weak.upgrade()
                    .filter(|pending| {
                        Arc::ptr_eq(pending, &live) && pending.load(Ordering::Acquire)
                    })
                    .and(context.origin.clone())
            })
            .ok_or("Expired workspace request.")?;
        let hash = nucleus::json::sha256(&(&canvas, &request)).map_err(|e| e.to_string())?;
        let action = crate::actions::Action::Canvas {
            canvas: Some(canvas),
            request,
        };
        let result = crate::operation_origin::fiote(
            &origin.agent,
            &origin.thread,
            WORKSPACE_EDIT.scope((live.clone(), hash), self.act(action, None)),
        )
        .await;
        if !live.load(Ordering::Acquire) {
            return Err("This workspace request expired.".into());
        }
        result.map_err(|e| e.to_string())
    }

    pub fn attach_workspace(&self) -> mpsc::Receiver<WorkspaceCall> {
        let (tx, rx) = mpsc::channel(16);
        *self
            .canvas
            .workspace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
        rx
    }

    pub fn workspace_attached(&self) -> bool {
        self.canvas
            .workspace
            .lock()
            .is_ok_and(|slot| slot.as_ref().is_some_and(|tx| !tx.is_closed()))
    }

    pub fn disconnect_workspace(&self, session: &str, thread: &str) {
        if let Ok(slot) = self.canvas.workspace.lock()
            && let Some(tx) = slot.as_ref()
        {
            let _ = tx.try_send(WorkspaceCall {
                record: session.into(),
                thread: thread.into(),
                who: String::new(),
                request: serde_json::json!({"op":"disconnect"}),
                live: Default::default(),
                reply: oneshot::channel().0,
            });
        }
    }

    pub async fn ask_workspace(
        &self,
        agent: &str,
        record: &str,
        who: &str,
        thread: &str,
        request: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let tx = self
            .canvas
            .workspace
            .lock()
            .map_err(|_| "No desktop")?
            .clone()
            .ok_or("No desktop")?;
        let live = Arc::new(AtomicBool::new(true));
        let _pending = Pending(live.clone());
        {
            let mut calls = self.canvas.pending.lock().map_err(|_| "No desktop")?;
            calls.retain(|(_, flag)| flag.strong_count() > 0);
            if calls.len() >= 64 {
                return Err("The desktop is busy".into());
            }
            calls.push((
                Context {
                    actor: None,
                    origin: Some(nucleus::component::composition::Origin {
                        agent: agent.into(),
                        thread: thread.into(),
                    }),
                },
                Arc::downgrade(&live),
            ));
        }
        let (reply, rx) = oneshot::channel();
        tx.try_send(WorkspaceCall {
            record: record.into(),
            who: who.into(),
            thread: thread.into(),
            request,
            live,
            reply,
        })
        .map_err(|_| "The desktop is unavailable")?;
        tokio::time::timeout(WorkspaceCall::TIMEOUT, rx)
            .await
            .map_err(|_| "Workspace request expired")?
            .map_err(|_| "Workspace closed")?
    }

    pub fn register_canvas(
        &self,
        id: String,
        name: String,
        registry: impl Into<Arc<Vec<Descriptor>>>,
    ) -> Result<Receiver, String> {
        self.canvas.register(id, name, registry.into())
    }
    pub fn connected_canvases(&self) -> Vec<CanvasInfo> {
        self.canvas.list()
    }
    pub fn revoke_canvas_requests(&self, agent: &str, thread: &str) {
        self.canvas.revoke(agent, thread);
    }

    pub(crate) fn resolve_canvas_component<'a>(
        &'a self,
        component: &'a mut Component,
        actor: Option<&'a str>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), EngineError>> + Send + 'a>>
    {
        Box::pin(async move {
            match component {
                Component::Authored { base, edits } => {
                    self.resolve_canvas_component(base, actor).await?;
                    for part in edits.added.values_mut() {
                        if let Some(component) = &mut part.component {
                            self.resolve_canvas_component(component, actor).await?;
                        }
                    }
                    for behavior in edits.behaviors.values() {
                        crate::actions::Action::deserialize(&behavior.action)
                            .map_err(EngineError::Json)?;
                    }
                }
                Component::Builtin { state } => {
                    self.resolve_component_in_place(state).await?;
                    self.authorize_component(state, actor).await?;
                }
                Component::Native { bindings, .. } => {
                    for binding in bindings.iter_mut() {
                        *binding = self.resolve(binding).await?;
                    }
                    self.refuse_unreadable_karma_inputs(actor, bindings).await?;
                }
                Component::Composition { composition } => {
                    for part in &mut composition.parts {
                        for event in &part.events {
                            crate::actions::Action::deserialize(&event.action)
                                .map_err(EngineError::Json)?;
                        }
                        self.resolve_canvas_component(&mut part.component, actor)
                            .await?;
                    }
                }
            }
            Ok(())
        })
    }

    pub(crate) fn canvas_registry(&self) -> Result<Arc<Vec<Descriptor>>, EngineError> {
        self.canvas
            .target(None)
            .map(|(_, registry, _, _)| registry)
            .map_err(EngineError::Consequence)
    }

    pub(crate) async fn canvas_action(
        &self,
        target: Option<String>,
        mut request: Request,
        actor: Option<&str>,
    ) -> Result<ActionOutcome, EngineError> {
        if actor.is_some()
            || (self.workspace_attached()
                && crate::operation_origin::external_agent().is_some()
                && !matches!(request, Request::Registry))
        {
            return Err(EngineError::Forbidden(
                "Canvas layout Actions currently require the local interface session.".into(),
            ));
        }
        let preparation = crate::performance::Span::new("canvas-command-preparation-await");
        request.validate().map_err(EngineError::Consequence)?;
        request
            .expand_workspace()
            .map_err(EngineError::Consequence)?;
        let (id, registry, sender, live) = self
            .canvas
            .target(target.as_deref())
            .map_err(EngineError::Consequence)?;
        if let Request::Registry = request {
            return Ok(ActionOutcome {
                data: Some(
                    serde_json::to_value(
                        Response::registry(&registry).map_err(EngineError::Consequence)?,
                    )
                    .map_err(EngineError::Json)?,
                ),
                ..Default::default()
            });
        }
        let origin = crate::operation_origin::component_origin();
        let sender = if matches!(
            &request,
            Request::Mutate {
                mutation: Mutation::OwnerEdit { .. },
                ..
            }
        ) {
            editor::admit(&request, &live)
                .filter(|_| origin.is_none())
                .ok_or_else(|| EngineError::Forbidden("Use the registered local editor.".into()))?
        } else {
            sender
        };
        let scoped = if let Ok((live, expected)) = WORKSPACE_EDIT.try_with(Clone::clone) {
            if !live.load(Ordering::Acquire)
                || origin.is_none()
                || expected != nucleus::json::sha256(&(&id, &request))?
            {
                return Err(EngineError::Forbidden(
                    "The approved workspace edit changed.".into(),
                ));
            }
            true
        } else {
            false
        };
        if origin.is_some() && !scoped && self.workspace_attached() {
            return Err(EngineError::Forbidden(
                "Use the approved workspace session for this canvas.".into(),
            ));
        }
        if let Request::Mutate { mutation, .. } = &mut request {
            for mutation in mutation.operations_mut() {
                let configuring = matches!(mutation, Mutation::Configure { .. });
                match mutation {
                    Mutation::Rebind { records, .. } => {
                        self.refuse_unreadable_karma_inputs(
                            actor,
                            &records.values().cloned().collect::<Vec<_>>(),
                        )
                        .await?;
                    }
                    Mutation::Patch { changes, .. } => {
                        for change in changes {
                            match change {
                                nucleus::canvas::authoring::Change::InsertPart {
                                    definition,
                                    ..
                                } => {
                                    if let Some(component) = &mut definition.component {
                                        self.resolve_canvas_component(component, actor).await?;
                                        component
                                            .validate(&registry, false)
                                            .map_err(EngineError::Consequence)?;
                                    }
                                }
                                nucleus::canvas::authoring::Change::ConfigurePart {
                                    component: Some(component),
                                    ..
                                } => {
                                    self.resolve_canvas_component(component, actor).await?;
                                    component
                                        .validate(&registry, true)
                                        .map_err(EngineError::Consequence)?;
                                }
                                nucleus::canvas::authoring::Change::SetBehavior {
                                    behavior,
                                    ..
                                } => {
                                    crate::actions::Action::deserialize(&behavior.action)
                                        .map_err(EngineError::Json)?;
                                }
                                _ => {}
                            }
                        }
                    }
                    Mutation::Add { component, .. }
                    | Mutation::AddWithMetadata { component, .. }
                    | Mutation::Configure { component, .. } => {
                        component
                            .validate(&registry, configuring)
                            .map_err(EngineError::Consequence)?;
                        self.resolve_canvas_component(component, actor).await?;
                        if let Some(origin) = &origin
                            && !configuring
                            && !scoped
                        {
                            if let Component::Builtin {
                                state:
                                    nucleus::component::ComponentState::Composition { composition },
                            } = component
                            {
                                composition.origin = Some(origin.clone());
                            } else {
                                if !matches!(component, Component::Composition { .. }) {
                                    let wrapper = Component::Composition {
                                        composition: nucleus::canvas::Composition {
                                            name: "Fiote interaction".into(),
                                            origin: None,
                                            parts: Vec::with_capacity(1),
                                        },
                                    };
                                    let content = std::mem::replace(component, wrapper);
                                    if let Component::Composition { composition } = component {
                                        composition.parts.push(nucleus::canvas::Part {
                                            id: "content".into(),
                                            geometry: nucleus::canvas::Geometry {
                                                position: [0.0, 0.0],
                                                size: [840.0, 680.0],
                                            },
                                            component: content,
                                            events: vec![],
                                        });
                                    }
                                }
                                if let Component::Composition { composition } = component {
                                    composition.origin = Some(origin.clone());
                                }
                            }
                            component
                                .validate(&registry, configuring)
                                .map_err(EngineError::Consequence)?;
                        }
                    }
                    _ => {}
                }
            }
        }
        let expected = ExpectedResponse::from(&request);
        drop(preparation);
        let response = self
            .canvas
            .dispatch(
                &id,
                request,
                Context {
                    actor: actor.map(str::to_string),
                    origin,
                },
                sender,
                live,
            )
            .await
            .map_err(EngineError::Consequence)?;
        nucleus::canvas::bounded(&response).map_err(EngineError::Consequence)?;
        let response = match (expected, response) {
            (ExpectedResponse::Scene(scene::Request::Inspect), Response::Scene { inspection })
                if inspection.document.valid()
                    && inspection.placements.len() <= nucleus::canvas::scene::MAX_SLOTS
                    && inspection
                        .placements
                        .iter()
                        .all(|p| p.handle.root.valid() && p.handle.slot.valid()) =>
            {
                Response::Scene { inspection }
            }
            (
                ExpectedResponse::Scene(scene::Request::Submit { edit }),
                Response::SceneReceipt { receipt },
            ) if receipt.edit == edit
                && receipt.revision != edit.expected
                && receipt.handle.root.valid()
                && receipt.handle.slot.valid()
                && receipt.fiote == crate::operation_origin::component_origin() =>
            {
                Response::SceneReceipt { receipt }
            }
            (
                ExpectedResponse::Scene(scene::Request::Receipt {
                    document,
                    request_id,
                }),
                Response::SceneReceipt { receipt },
            ) if receipt.edit.document == document
                && receipt.edit.request_id == request_id
                && receipt.edit.validate().is_ok() =>
            {
                Response::SceneReceipt { receipt }
            }
            (ExpectedResponse::Element { placement }, Response::Element { element })
                if element.placement.id == placement =>
            {
                element
                    .placement
                    .component
                    .validate_snapshot(&registry)
                    .map_err(EngineError::Consequence)?;
                let records: Vec<_> = element
                    .placement
                    .component
                    .records()
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                self.refuse_unreadable_karma_inputs(actor, &records).await?;
                Response::Element { element }
            }
            (
                ExpectedResponse::Export { name },
                Response::Export {
                    document,
                    hash,
                    revision,
                },
            ) if document.name == name && document.format == nucleus::canvas::Document::FORMAT => {
                document
                    .component
                    .validate_snapshot(&registry)
                    .map_err(EngineError::Consequence)?;
                let records: Vec<_> = document
                    .component
                    .records()
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                self.refuse_unreadable_karma_inputs(actor, &records).await?;
                if nucleus::canvas::authoring::hash(&document).map_err(EngineError::Consequence)?
                    != hash
                {
                    return Err(EngineError::Consequence(
                        "The export hash does not match its canonical definition.".into(),
                    ));
                }
                Response::Export {
                    document,
                    hash,
                    revision,
                }
            }
            (ExpectedResponse::Snapshot, Response::Snapshot { mut snapshot }) => {
                snapshot.validate().map_err(EngineError::Consequence)?;
                let mut readable = Vec::new();
                for placement in snapshot.placements {
                    placement
                        .component
                        .validate_snapshot(&registry)
                        .map_err(EngineError::Consequence)?;
                    let records: Vec<_> = placement
                        .component
                        .records()
                        .into_iter()
                        .map(str::to_string)
                        .collect();
                    if self
                        .refuse_unreadable_karma_inputs(actor, &records)
                        .await
                        .is_ok()
                    {
                        readable.push(placement);
                    }
                }
                snapshot.placements = readable;
                Response::Snapshot { snapshot }
            }
            (
                ExpectedResponse::Mutation {
                    request_id,
                    revision,
                },
                Response::Receipt { receipt },
            ) => {
                if receipt.request_id != request_id || receipt.revision <= revision {
                    return Err(EngineError::Consequence(
                        "The canvas returned an invalid mutation acknowledgement.".into(),
                    ));
                }
                validate_receipt(&receipt)?;
                Response::Receipt { receipt }
            }
            (ExpectedResponse::Receipt { request_id }, Response::Receipt { receipt })
                if receipt.request_id == request_id =>
            {
                validate_receipt(&receipt)?;
                Response::Receipt { receipt }
            }
            _ => {
                return Err(EngineError::Consequence(
                    "The canvas returned a result for the wrong operation.".into(),
                ));
            }
        };
        Ok(ActionOutcome {
            data: Some(serde_json::to_value(response).map_err(EngineError::Json)?),
            ..Default::default()
        })
    }
}

fn validate_receipt(receipt: &nucleus::canvas::Receipt) -> Result<(), EngineError> {
    if receipt.affected_placements.len() > nucleus::canvas::MAX_PLACEMENTS
        || receipt.affected_count > nucleus::canvas::MAX_STATE_PLACEMENTS
        || receipt.affected_count < receipt.affected_placements.len()
        || receipt
            .affected_placements
            .iter()
            .any(|id| nucleus::canvas::placement_id(id).is_err())
        || receipt.workspace == Some(0)
    {
        return Err(EngineError::Consequence(
            "The canvas returned an invalid receipt.".into(),
        ));
    }
    Ok(())
}
