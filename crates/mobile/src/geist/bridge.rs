//! Only plain requests cross from the Cell into the UI. A session gets a
//! distinct lease even when the same Person signs back in on the same device.

use std::{
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    time::Duration,
};

use engine::{
    Engine,
    geist::{Intent, Lease, Owner},
    login::LoginSession,
};
use lince_mobile_presentation::wake::WakeSignal;
use nucleus::geist::Request;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::{app::Mobile, connection::Event, session::Identity};

pub(crate) type ResultValue = Result<Value, String>;
pub(crate) type Reply = oneshot::Sender<ResultValue>;

pub(crate) struct Session {
    organ: String,
    login: Option<LoginSession>,
    live: AtomicBool,
}

impl Session {
    fn person(&self) -> Option<&str> {
        self.login.as_ref().map(LoginSession::person_uid)
    }

    fn live(&self) -> bool {
        self.live.load(Ordering::Acquire) && self.login.as_ref().is_none_or(LoginSession::is_live)
    }

    pub(super) fn active(&self, state: &Mobile) -> bool {
        self.live()
            && state.ready
            && !state.setup_required
            && state.organ_uid().as_ref() == Some(&self.organ)
            && match &state.identity {
                Identity::Owner => self.person().is_none(),
                Identity::Person(uid) => Some(uid.as_str()) == self.person(),
                Identity::Locked => false,
            }
    }
}

pub(crate) struct Envelope {
    pub(super) session: Arc<Session>,
    pub(super) intent: Intent,
    pub(super) dispatch: Option<Dispatch>,
    pub(super) reply: Reply,
}

#[derive(Clone)]
pub(crate) struct Dispatch {
    session: Arc<Session>,
    expires_at_ms: i64,
    pub(crate) ancestry: Vec<String>,
    pub(crate) origin: Option<(String, String)>,
}

struct Endpoint {
    session: Arc<Session>,
    engine: Weak<Engine>,
    queue: mpsc::Sender<Envelope>,
    wake: WakeSignal,
}

#[async_trait::async_trait]
impl Owner for Endpoint {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> ResultValue {
        if !self.session.live() || actor != self.session.person() {
            return Err("This request belongs to another mobile session".into());
        }
        let engine = self.engine.upgrade().ok_or("The mobile Cell closed")?;
        if let Some(login) = self.session.login.as_ref() {
            login
                .require(&engine)
                .await
                .map_err(|error| error.to_string())?;
        }
        if let Intent::Describe(member) = intent {
            return super::catalog::describe(member);
        }
        let (reply, result) = oneshot::channel();
        let dispatch = match &intent {
            Intent::Apply { expires_at_ms, .. } => Some(Dispatch {
                session: self.session.clone(),
                expires_at_ms: *expires_at_ms,
                ancestry: store::karma::geist::ancestry(),
                origin: engine::operation_origin::current_fiote(),
            }),
            _ => None,
        };
        self.queue
            .try_send(Envelope {
                session: self.session.clone(),
                intent,
                dispatch,
                reply,
            })
            .map_err(|_| "Mobile is busy or disconnected")?;
        self.wake.ring();
        let result = tokio::time::timeout(Duration::from_secs(15), result)
            .await
            .map_err(|_| "The mobile operation timed out")?
            .map_err(|_| "Mobile stopped before acknowledging the operation")?;
        if !self.session.live() {
            return Err("The mobile session closed".into());
        }
        result
    }
}

pub(crate) struct Attachment {
    _lease: Lease,
    endpoint: Arc<Endpoint>,
    request: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.endpoint.session.live.store(false, Ordering::Release);
        if let Some(handle) = &self.request {
            handle.abort();
        }
    }
}

impl Attachment {
    pub(crate) fn permits(&self, dispatch: &Dispatch) -> bool {
        Arc::ptr_eq(&self.endpoint.session, &dispatch.session)
            && dispatch.session.live()
            && nucleus::execution::now().timestamp_millis() < dispatch.expires_at_ms
    }

    pub(crate) fn attach(
        engine: &Arc<Engine>,
        queue: &mpsc::Sender<Envelope>,
        wake: &WakeSignal,
        organ: &str,
        login: Option<LoginSession>,
    ) -> std::io::Result<Self> {
        let session = Arc::new(Session {
            organ: organ.into(),
            login,
            live: AtomicBool::new(true),
        });
        let endpoint = Arc::new(Endpoint {
            engine: Arc::downgrade(engine),
            session,
            queue: queue.clone(),
            wake: wake.clone(),
        });
        let lease = engine
            .behaviors
            .attach("mobile".into(), endpoint.clone())
            .map_err(std::io::Error::other)?;
        Ok(Self {
            _lease: lease,
            endpoint,
            request: None,
        })
    }

    pub(crate) fn submit(
        &mut self,
        id: String,
        identity: Identity,
        request: Request,
        responses: SyncSender<Event>,
    ) {
        let endpoint = self.endpoint.clone();
        let same = match identity {
            Identity::Owner => endpoint.session.person().is_none(),
            Identity::Person(person) => endpoint.session.person() == Some(person.as_str()),
            Identity::Locked => false,
        };
        if !same
            || !endpoint.session.live()
            || self.request.as_ref().is_some_and(|h| !h.is_finished())
        {
            let _ = responses.send(Event::Geist(
                id,
                Err("Sign in and finish the previous Geist request first".into()),
            ));
            endpoint.wake.ring();
            return;
        }
        self.request = Some(tokio::spawn(async move {
            let Some(engine) = endpoint.engine.upgrade() else {
                return;
            };
            let operation = engine.geist(endpoint.session.person(), request);
            let result = match &endpoint.session.login {
                Some(login) => {
                    login.touch();
                    login.run_unlocked(&engine, operation).await
                }
                None => operation.await,
            };
            if endpoint.session.live() {
                let _ = responses.send(Event::Geist(id, result.map_err(|error| error.to_string())));
                endpoint.wake.ring();
            }
        }));
    }
}
