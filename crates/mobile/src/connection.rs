// non-lean-yet

use cell::{ClientMessage, ServerMessage};
use lince_mobile_presentation::wake::WakeSignal;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub enum Event {
    Geist(String, Result<serde_json::Value, String>),
    Ready(String, bool, crate::session::Identity),
    LoginFailed(String),
    Message(ServerMessage),
    Failed(String),
    Stopped,
    LocationAuthenticated(String, Result<String, String>),
}

enum Request {
    Geist(
        String,
        crate::session::Identity,
        Box<nucleus::geist::Request>,
    ),
    Message(Option<crate::geist::Dispatch>, Box<ClientMessage>),
    Stop,
    Login(String, engine::private_password::PasswordInput),
    Logout,
    LocationLogin(lince_mobile_presentation::location::AuthenticationRequest),
}

pub struct Connection {
    pub(crate) owner: tokio::sync::mpsc::Receiver<crate::geist::Envelope>,
    outgoing: tokio::sync::mpsc::Sender<Request>,
    pub incoming: mpsc::Receiver<Event>,
    runtime: Arc<Mutex<Option<tokio::runtime::Handle>>>,
}

impl Connection {
    pub fn open(directory: PathBuf, wake: WakeSignal) -> std::io::Result<Self> {
        let runtime_handle = Arc::new(Mutex::new(None));
        let publish_handle = runtime_handle.clone();
        let (outgoing, mut requests) = tokio::sync::mpsc::channel(64);
        let (responses, incoming) = mpsc::sync_channel(64);
        let (owner_sender, owner) = tokio::sync::mpsc::channel(32);
        thread::Builder::new()
            .name("lince-mobile-cell".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                let run = || -> std::io::Result<()> {
                    let executor = tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .worker_threads(2)
                        .thread_stack_size(32 * 1024 * 1024)
                        .build()?;
                    *publish_handle.lock().unwrap_or_else(|error| error.into_inner()) = Some(executor.handle().clone());
                    executor.block_on(async {
                        let cell = cell::Cell::open_mobile(cell::CellOptions {
                            data_dir: Some(directory),
                            peer_port: cfg!(all(feature = "android-smoke", debug_assertions)).then_some(0),
                            ..Default::default()
                        })
                        .await?;
                        let runtime = cell.runtime();
                        let mut location = crate::location::Capture::default();
                        let mut location_interval = tokio::time::interval(std::time::Duration::from_secs(1));
                        location_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        let locked = store::cells::config(&runtime.store.pool, "lince.mobile.auth").await.map_err(std::io::Error::other)?.is_some_and(|value| value["require_login"] == true);
                        let mut session = (!locked).then(|| runtime.local_session());
                        let mut signing: Option<crate::session::Signing> = None;
                        let mut events = cell::SyncEvents::new(&runtime.engine);
                        let mut organ = store::organs::local(&runtime.store.pool)
                            .await
                            .map_err(std::io::Error::other)?
                            .ok_or_else(|| std::io::Error::other("Local Organ is unavailable"))?;
                        let mut setup = runtime
                            .engine
                            .roster_of(&organ.uid)
                            .await
                            .map_err(std::io::Error::other)?
                            .is_none();
                        let mut attachment = if locked { None } else {
                            Some(crate::geist::Attachment::attach(&runtime.engine, &owner_sender, &wake, &organ.uid, None)?)
                        };
                        let live = responses
                            .send(Event::Ready(organ.uid.clone(), setup, if locked { crate::session::Identity::Locked } else { crate::session::Identity::Owner }))
                            .is_ok();
                        wake.ring();
                        if live {
                            loop {
                                let messages = tokio::select! {
                                    _ = location_interval.tick() => {
                                        location.tick(&runtime.engine).await;
                                        continue;
                                    }
                                    request = requests.recv() => {
                                        match request {
                                            Some(Request::Geist(id, identity, request)) => {
                                                if let Some(owner) = &mut attachment {
                                                    owner.submit(id, identity, *request, responses.clone());
                                                } else {
                                                    let _ = responses.send(Event::Geist(id, Err("Sign in to open Geist".into())));
                                                    wake.ring();
                                                }
                                                continue;
                                            }
                                            Some(Request::LocationLogin(request)) => {
                                                let runtime = runtime.clone();
                                                let responses = responses.clone();
                                                let wake = wake.clone();
                                                tokio::spawn(async move {
                                                    let result = runtime.authenticate_location_device(&request.node, &request.record, &request.person, request.expected_person.as_deref(), request.username, request.password).await;
                                                    let _ = responses.send(Event::LocationAuthenticated(request.id, result));
                                                    wake.ring();
                                                });
                                                continue;
                                            }
                                            Some(Request::Message(dispatch,request)) => {
                                                if let Some(scope)=&dispatch
                                                    && !attachment.as_ref().is_some_and(|lease|lease.permits(scope)){
                                                    if let ClientMessage::Act{id,..}=*request {
                                                        let _=responses.send(Event::Message(ServerMessage::Error{
                                                            id,message:"The mobile activation expired or changed session".into(),code:None
                                                        }));
                                                        wake.ring();
                                                    }
                                                    continue;
                                                }
                                                let Some(session) = session.as_mut() else { continue; };
                                                let request = match signing.as_mut() {
                                                    Some(signing) => signing.sign(*request).map_err(std::io::Error::other)?,
                                                    None => *request,
                                                };
                                                match dispatch {
                                                    Some(scope)=>{
                                                        let work=store::karma::geist::ANCESTRY.scope(scope.ancestry,session.handle(request));
                                                        match scope.origin {
                                                            Some((agent,thread))=>engine::operation_origin::fiote(&agent,&thread,work).await,
                                                            None=>work.await,
                                                        }
                                                    }
                                                    None=>session.handle(request).await,
                                                }
                                            }
                                            Some(Request::Login(username, password)) => {
                                                match crate::session::Signing::open(&runtime, &username, password).await {
                                                    Ok((next, credentials)) => {
                                                        location.stop(&runtime.engine).await;
                                                        store::cells::set_config(&runtime.store.pool, "lince.mobile.auth", &serde_json::json!({"require_login": true})).await.map_err(std::io::Error::other)?;
                                                        let identity = crate::session::Identity::Person(credentials.login.person_uid().into());
                                                        drop(attachment.take());
                                                        attachment = Some(crate::geist::Attachment::attach(
                                                            &runtime.engine, &owner_sender, &wake, &organ.uid, Some(credentials.login.clone()),
                                                        )?);
                                                        session = Some(next);
                                                        signing = Some(credentials);
                                                        events = cell::SyncEvents::new(&runtime.engine);
                                                        let _ = responses.send(Event::Ready(organ.uid.clone(), setup, identity));
                                                    }
                                                    Err(error) => { let _ = responses.send(Event::LoginFailed(error)); }
                                                }
                                                wake.ring();
                                                continue;
                                            }
                                            Some(Request::Logout) => {
                                                drop(attachment.take());
                                                location.stop(&runtime.engine).await;
                                                session = None;
                                                signing = None;
                                                events = cell::SyncEvents::new(&runtime.engine);
                                                let _ = responses.send(Event::Ready(organ.uid.clone(), setup, crate::session::Identity::Locked));
                                                wake.ring();
                                                continue;
                                            }
                                            Some(Request::Stop) | None => { location.stop(&runtime.engine).await; break; }
                                        }
                                    }
                                    event = events.next(session.as_ref().is_some_and(cell::Session::has_ephemeral_subscriptions)), if session.is_some() => {
                                        let Some(event) = event else { break };
                                        session.as_mut().expect("active session").on_sync_event(event).await
                                    }
                                };
                                if messages.iter().any(|message| matches!(message, ServerMessage::Error { code: Some(code), .. } if code == "session_expired")) {
                                    drop(attachment.take());
                                    location.stop(&runtime.engine).await;
                                    session = None;
                                    signing = None;
                                    let _ = responses.send(Event::Ready(organ.uid.clone(), setup, crate::session::Identity::Locked));
                                    wake.ring();
                                    continue;
                                }
                                let mut connected = true;
                                for message in messages {
                                    if responses.send(Event::Message(message)).is_err() {
                                        connected = false;
                                        break;
                                    }
                                    wake.ring();
                                }
                                if !connected {
                                    break;
                                }
                                let identity = store::organs::local(&runtime.store.pool)
                                    .await
                                    .map_err(std::io::Error::other)?
                                    .ok_or_else(|| {
                                        std::io::Error::other("Local Organ is unavailable")
                                    })?;
                                setup = runtime.engine.roster_of(&identity.uid).await.map_err(std::io::Error::other)?.is_none();
                                if identity.uid != organ.uid {
                                    drop(attachment.take());
                                    location.stop(&runtime.engine).await;
                                    organ = identity;
                                    attachment = Some(crate::geist::Attachment::attach(&runtime.engine, &owner_sender, &wake, &organ.uid, None)?);
                                    session = Some(runtime.local_session());
                                    signing = None;
                                    events = cell::SyncEvents::new(&runtime.engine);
                                    if responses
                                        .send(Event::Ready(organ.uid.clone(), false, crate::session::Identity::Owner))
                                        .is_err()
                                    {
                                        break;
                                    }
                                    wake.ring();
                                }
                            }
                        }
                        drop(attachment);
                        cell.shutdown().await;
                        let _ = responses.send(Event::Stopped);
                        wake.ring();
                        Ok(())
                    })
                };
                if let Err(error) = run() {
                    let _ = responses.send(Event::Failed(error.to_string()));
                    wake.ring();
                }
            })?;
        Ok(Self {
            owner,
            outgoing,
            incoming,
            runtime: runtime_handle,
        })
    }

    pub(crate) fn geist(
        &self,
        id: String,
        identity: crate::session::Identity,
        request: nucleus::geist::Request,
    ) -> Result<(), String> {
        self.outgoing
            .try_send(Request::Geist(id, identity, Box::new(request)))
            .map_err(|_| "Wait for the current mobile request to finish".into())
    }

    pub(crate) fn runtime(&self) -> Option<tokio::runtime::Handle> {
        self.runtime
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub fn send(&self, request: ClientMessage) -> Result<(), String> {
        self.send_scoped(None, request)
    }

    pub(crate) fn send_scoped(
        &self,
        dispatch: Option<crate::geist::Dispatch>,
        request: ClientMessage,
    ) -> Result<(), String> {
        self.outgoing
            .try_send(Request::Message(dispatch, Box::new(request)))
            .map_err(|error| match error {
                tokio::sync::mpsc::error::TrySendError::Full(_) => {
                    "Lince is busy. Your edit is still here; try again.".into()
                }
                tokio::sync::mpsc::error::TrySendError::Closed(_) => {
                    "The connection stopped. Your edit is still here; reopen Lince.".into()
                }
            })
    }

    pub fn authenticate_location(
        &self,
        request: lince_mobile_presentation::location::AuthenticationRequest,
    ) -> Result<(), String> {
        self.outgoing
            .try_send(Request::LocationLogin(request))
            .map_err(|_| "Wait for this device to finish its current request".into())
    }

    pub fn login(&self, username: String, password: String) -> Result<(), String> {
        let password = engine::private_password::PasswordInput::new(password.into_bytes())
            .map_err(|error| error.to_string())?;
        self.outgoing
            .try_send(Request::Login(username, password))
            .map_err(|_| "Wait for this device to finish its current request".into())
    }

    pub fn logout(&self) -> Result<(), String> {
        self.outgoing
            .try_send(Request::Logout)
            .map_err(|_| "Wait for this device to finish its current request".into())
    }

    pub fn stop(&self) -> Result<(), String> {
        self.outgoing
            .try_send(Request::Stop)
            .map_err(|_| "Wait for current changes to finish before switching profiles".into())
    }
}
