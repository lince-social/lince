//! Disposable Cells attached to Instinct workspaces. Their adapters, files, identity and session
//! stay independent of the user's Cell for the whole lifetime of a sample, including after Keep.
mod audio;
pub(crate) mod components;
mod persistence;
pub mod route;

use crate::{
    adapter::{self, AdapterLink, rows::Interner},
    adding::Adder,
    bus::{Request, SubId},
};
use lince_content::{bus::CellRoute, jobs::Poster, world::World};
use lince_scene::{Pid, SceneOp, Text, Value};
use persistence::{Directory, Manifest};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const KEY: &str = "practice.cell";
type Source = Arc<str>;
type Done = Box<dyn FnOnce(&mut World, Result<(), String>) + Send>;

enum Command {
    Create {
        source: Source,
        subject: &'static str,
        poster: Poster,
    },
    Keep(Source, Poster, Done),
    /// Stop what the sample does by itself (a lesson was closed).
    Quiet(Source, Poster, Done),
    Discard(Source),
    Request(Source, Request),
    Ack(Source, SubId, u64),
    End,
}

#[derive(Clone)]
pub struct Service {
    tx: UnboundedSender<Command>,
    uids: Arc<Mutex<Interner>>,
    out: route::Output,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Practice Cells")
    }
}

pub struct Server {
    rx: UnboundedReceiver<Command>,
    base: PathBuf,
    uids: Arc<Mutex<Interner>>,
    out: route::Output,
}

pub fn channel(base: PathBuf, uids: Arc<Mutex<Interner>>, out: route::Output) -> (Service, Server) {
    let (tx, rx) = unbounded_channel();
    (
        Service {
            tx,
            uids: uids.clone(),
            out: out.clone(),
        },
        Server {
            rx,
            base,
            uids,
            out,
        },
    )
}

struct Sample {
    directory: Directory,
    manifest: Manifest,
    cell: cell::CellRuntime,
    adapter: AdapterLink,
    ids: Arc<Mutex<Interner>>,
    kept: bool,
    recordings: Result<Option<Arc<audio::Recordings>>, Arc<str>>,
}

impl Server {
    async fn open(&self, source: &Source, create: bool, subject: &str) -> Result<Sample, String> {
        let directory = Directory::open(&self.base, source, create).map_err(|e| e.to_string())?;
        if create && matches!(subject, "recorder" | "area-sound")
            && let Err(error) = audio::prepare(directory.path.clone()).await
        {
            directory.discard().map_err(|e|format!("{error}. Could not discard the sample: {e}"))?;
            return Err(error);
        }
        let result = tokio::time::timeout(Duration::from_secs(30), async {
            let mut manifest = if create {
                Manifest {
                    source: source.to_string(),
                    records: Vec::new(),
                }
            } else {
                directory.read(source).map_err(|e| e.to_string())?
            };
            let cell = persistence::open_cell(&directory, !create, subject == "learn-fiote").await?;
            if create {
                for index in 1..=2 {
                    let draft = engine::record_creation::Draft {
                        head: format!("Instinct sample {index}"),
                        body: "Disposable practice data.".into(),
                        ..Default::default()
                    };
                    let result = cell
                        .engine
                        .act(engine::actions::Action::CreateRecordDraft { draft }, None)
                        .await
                        .map_err(|e| e.to_string())?;
                    manifest.records.push(
                        result
                            .created
                            .ok_or("The Cell did not confirm the sample Record")?,
                    );
                }
                manifest.records.extend(crate::practice_fixture::prepare(&cell, &directory.path, subject).await?);
            }
            Ok::<_, String>((manifest, cell))
        })
        .await
        .map_err(|_| "Opening the practice Cell timed out".to_string())
        .and_then(|r| r);
        let (manifest, cell) = match result {
            Ok(x) => x,
            Err(e) => {
                if create {
                    directory.discard().map_err(|cleanup| {
                        format!("{e}. Could not discard the sample: {cleanup}")
                    })?;
                }
                return Err(e);
            }
        };
        self.out
            .scoped
            .store(true, std::sync::atomic::Ordering::Release);
        let mut ids = Interner::in_cell(source.clone(), self.uids.clone());
        for uid in &manifest.records {
            ids.id(uid);
        }
        let ids = Arc::new(Mutex::new(ids));
        let adapter = adapter::start_at(
            &tokio::runtime::Handle::current(),
            cell.clone(),
            Box::new(self.out.clone()),
            ids.clone(),
            Some(directory.path.clone()),
        );
        let recordings = audio::Recordings::resume(&directory.fd)
            .map(|files| files.map(Arc::new))
            .map_err(|e| Arc::from(e.to_string()));
        Ok(Sample {
            recordings,
            directory,
            manifest,
            cell,
            adapter,
            ids,
            kept: !create,
        })
    }

    pub async fn serve(mut self, poster: Poster) {
        let mut samples = HashMap::<Source, Sample>::new();
        match persistence::retained(&self.base) {
            Ok(sources) => {
                for source in sources {
                    let source: Source = source.into();
                    match self.open(&source, false, "").await {
                        Ok(sample) => {
                            announce(&poster, source.clone(), &sample);
                            samples.insert(source, sample);
                        }
                        Err(e) => {
                            notice(&poster, format!("Could not restore practice {source}: {e}"))
                        }
                    }
                }
            }
            Err(e) => notice(&poster, format!("Could not read retained practice: {e}")),
        }
        while let Some(cmd) = self.rx.recv().await {
            match cmd {
                Command::Create {
                    source,
                    subject,
                    poster,
                } => {
                    if let Some(sample) = samples.get(&source) {
                        announce(&poster, source, sample);
                        continue;
                    }
                    match self.open(&source, true, subject).await {
                        Ok(sample) => {
                            announce(&poster, source.clone(), &sample);
                            samples.insert(source, sample);
                        }
                        Err(e) => {
                            poster.post(move |w| crate::lesson::practice_failed(w, &source, e))
                        }
                    }
                }
                Command::Keep(source, poster, done) => {
                    let result = samples
                        .get_mut(&source)
                        .ok_or_else(|| "The sample Cell is disconnected".to_owned())
                        .and_then(|s| {
                            s.directory.keep(&s.manifest).map_err(|e| e.to_string())?;
                            s.kept = true;
                            Ok(())
                        });
                    poster.post(move |w| done(w, result));
                }
                // On a task of its own, so the sample's other requests are not held up: at most
                // 30 s (the old `practice/cleanup.rs`).
                Command::Quiet(source, poster, done) => match samples.get(&source) {
                    Some(s) => {
                        let cell = s.cell.clone();
                        tokio::spawn(async move {
                            let result = tokio::time::timeout(Duration::from_secs(30), quiet_cell(&cell))
                                .await
                                .unwrap_or_else(|_| Err("Stopping the sample timed out.".to_owned()));
                            poster.post(move |w| done(w, result));
                        });
                    }
                    None => {
                        poster.post(move |w| done(w, Err("The sample Cell is disconnected".to_owned())))
                    }
                },
                Command::Discard(source) => {
                    self.out.retire(&source);
                    if let Some(s) = samples.remove(&source) {
                        close(s, true, &poster).await;
                    }
                }
                Command::Request(cell_source, r) => {
                    if let Some(s) = samples.get(&cell_source) {
                        if let Request::Fetch {
                            id,
                            source,
                            max_bytes,
                        } = &r
                            && source.starts_with("recordings/")
                        {
                            let (recordings, id, source, max, output) = (
                                s.recordings.clone(),
                                *id,
                                source.clone(),
                                *max_bytes,
                                self.out.clone(),
                            );
                            tokio::task::spawn_blocking(move || {
                                let result = recordings
                                    .and_then(|r| {
                                        r.ok_or_else(|| {
                                            Arc::<str>::from("This sample has no recordings")
                                        })
                                    })
                                    .and_then(|files| {
                                        files
                                            .read(&source, max, || output.reading(id, &cell_source))
                                    });
                                output.finish_read(id, &cell_source, result);
                            });
                            continue;
                        }
                        if let Request::Run { id, spec, .. } = &r
                            && &**spec == "practice.recordings"
                        {
                            let result = s
                                .recordings
                                .clone()
                                .and_then(|files| {
                                    files
                                        .map(|r| r.list())
                                        .transpose()
                                        .map_err(|e| Arc::<str>::from(e.to_string()))
                                })
                                .map(|files| {
                                    Some(crate::bus::Reply::new(files.unwrap_or_default()))
                                })
                                .map_err(|e| e.to_string().into());
                            self.out.respond(crate::bus::Body::Receipt(
                                crate::bus::Receipt::Done { id: *id, result },
                            ));
                            continue;
                        }
                        if let Request::Change { record, .. } = &r {
                            let allowed = self
                                .uids
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .uid(*record)
                                .is_some_and(|uid| s.manifest.records.iter().any(|r| r == &**uid));
                            if !allowed {
                                if let Some(body) = route::refused(
                                    r,
                                    "This Record is outside the practice Area".into(),
                                ) {
                                    self.out.respond(body);
                                }
                                continue;
                            }
                        }
                        // A restored placement can name a Record before its first subscription.
                        let record = match &r {
                            Request::Mutate { record, .. }
                            | Request::TextOps { record, .. }
                            | Request::Delete { record, .. }
                            | Request::Change { record, .. } => Some(*record),
                            Request::Action { record, .. } | Request::Run { record, .. } => *record,
                            _ => None,
                        };
                        if let Some(id) = record {
                            let uid = self
                                .uids
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .uid(id)
                                .cloned();
                            if let Some(uid) = uid {
                                s.ids
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .id(&uid);
                            }
                        }
                        if let Err(e) = s.adapter.requests.send(r) {
                            self.reject(e.0);
                        }
                    } else {
                        self.reject(r);
                    }
                }
                Command::Ack(source, sub, rev) => {
                    if let Some(s) = samples.get(&source) {
                        s.adapter.acks.set(sub, rev);
                    }
                }
                Command::End => break,
            }
        }
        for (source, sample) in samples {
            self.out.retire(&source);
            let discard = !sample.kept;
            close(sample, discard, &poster).await;
        }
    }

    fn reject(&self, r: Request) {
        if let Some(body) = route::refused(r, "The sample Cell is disconnected".into()) {
            self.out.respond(body);
        }
    }
}

async fn close(s: Sample, discard: bool, poster: &Poster) {
    drop(s.adapter);
    persistence::close_cell(s.cell).await;
    if discard && let Err(e) = s.directory.discard() {
        notice(
            poster,
            format!("Could not discard the practice directory: {e}"),
        );
    }
}

/// Stops what a sample Cell does by itself, leaving the Cell open for Keep: its Karma runtime, its
/// folder sync, its recurring rules and its active Frequencies (the old `practice/cleanup.rs`).
/// Commands under way, peers and the assistant end when the Cell is closed ([`close`]).
async fn quiet_cell(runtime: &cell::CellRuntime) -> Result<(), String> {
    use engine::actions::Action;
    let act = |action: Action| async move {
        runtime
            .engine
            .act(action, None)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    act(Action::SetCellConfig {
        namespace: "lince.karma-runtime".into(),
        fds: serde_json::json!({"running":false}),
    })
    .await?;
    act(Action::SetFileSyncEnabled { enabled: false }).await?;
    for rule in store::recurrence::all(&runtime.store.pool)
        .await
        .map_err(|e| e.to_string())?
    {
        if !rule.is_paused() {
            act(Action::SetRecurrencePaused {
                recurrence: rule.uid,
                expected_revision: rule.revision,
                request_id: nucleus::new_uid("instinct-stop"),
                paused: true,
            })
            .await?;
        }
    }
    for clock in store::karma::frequencies::list_handles(&runtime.store.pool)
        .await
        .map_err(|e| e.to_string())?
    {
        if clock.status == nucleus::karma::DefinitionStatus::Active {
            act(Action::PauseKarmaFrequency {
                request_id: nucleus::new_uid("instinct-stop"),
                frequency_uid: clock.record_uid,
                expected_handle_revision: clock.handle_revision,
            })
            .await?;
        }
    }
    Ok(())
}

/// Stops what the sample Cell of workspace `pid` does by itself (a lesson was closed): `done`
/// hears whether it stopped. A workspace without a sample Cell has nothing to stop.
pub fn quiet(w: &mut World, pid: Pid, done: Done) {
    let Some(local) = w.ext::<Local>() else {
        done(w, Ok(()));
        return;
    };
    let Some(source) = source(w, pid) else {
        done(w, Ok(()));
        return;
    };
    if let Err(e) = local
        .service
        .tx
        .send(Command::Quiet(source, w.poster(), done))
        && let Command::Quiet(_, _, done) = e.0
    {
        done(w, Err("The practice service is unavailable".into()));
    }
}

fn notice(poster: &Poster, text: String) {
    poster.post(move |w| w.notices.push(text.into()));
}

fn announce(poster: &Poster, source: Source, sample: &Sample) {
    let records = sample.manifest.records.clone();
    poster.post(move |w| {
        if let Some(local) = w.ext::<Local>() {
            local.records.borrow_mut().insert(source.clone(), records);
            crate::lesson::practice_ready(w, &source);
        }
    });
}

impl Service {
    fn send_request(&self, source: Source, r: Request) {
        if let Err(e) = self.tx.send(Command::Request(source, r))
            && let Command::Request(_, r) = e.0
            && let Some(body) = route::refused(r, "The sample Cell stopped".into())
        {
            self.out.respond(body);
        }
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Command::End);
    }
}

#[derive(Debug)]
pub struct Local {
    service: Service,
    workspaces: RefCell<HashMap<Pid, Source>>,
    records: RefCell<HashMap<Source, Vec<String>>>,
    prepared: RefCell<HashMap<Pid,components::Prepared>>,
}

pub fn install(w: &mut World, service: Service, workspaces: HashMap<Pid, Source>) {
    if !workspaces.is_empty() {
        service
            .out
            .scoped
            .store(true, std::sync::atomic::Ordering::Release);
    }
    let routing = service.clone();
    w.set_ext(Rc::new(CellRoute(Rc::new(move |owner, r| {
        routing.route(owner, r)
    }))));
    w.set_ext(Rc::new(Local {
        service,
        workspaces: RefCell::new(workspaces),
        records: Default::default(),
        prepared: Default::default(),
    }));
}

pub fn saved(scene: &lince_scene::Scene) -> HashMap<Pid, Source> {
    scene
        .settings
        .iter()
        .filter_map(|((pid, key), v)| match v {
            Value::Text(source) if &**key == KEY && scene.workspaces.contains_key(pid) => Some((*pid, source.clone())),
            _ => None,
        })
        .collect()
}

pub fn source(w: &World, pid: Pid) -> Option<Source> {
    w.ext::<Local>()?.workspaces.borrow().get(&pid).cloned()
}

pub fn needs_retry(w:&World,pid:Pid)->bool { !ready(w,pid) || components::needs_retry(w,pid) }

pub fn prepare(w: &mut World, adder: &Adder, pid: Pid, subject: &'static str) {
    let Some(local) = w.ext::<Local>() else {
        return;
    };
    if components::needs_retry(w,pid){local.prepared.borrow_mut().remove(&pid);}
    local
        .service
        .out
        .scoped
        .store(true, std::sync::atomic::Ordering::Release);
    let source = local
        .workspaces
        .borrow_mut()
        .entry(pid)
        .or_insert_with(|| nucleus::new_uid("g").into())
        .clone();
    adder.record(vec![SceneOp::Setting {
        pid,
        key: KEY.into(),
        value: Some(Value::Text(source.clone())),
    }]);
    if local
        .service
        .tx
        .send(Command::Create {
            source: source.clone(),
            subject,
            poster: w.poster(),
        })
        .is_err()
    {
        crate::lesson::practice_failed(w, &source, "The practice service is unavailable".into());
    }
}

/// Opens one of the Cell's prepared examples using the same Record view as an ordinary Record.
pub fn open_record(w: &mut World, pid: Pid) -> bool {
    use lince_content::reactive::RtExt;
    let Some(local) = w.ext::<Local>() else {
        return false;
    };
    let Some(source) = source(w, pid) else {
        return false;
    };
    let Some(uid) = local
        .records
        .borrow()
        .get(&source)
        .and_then(|records| records.first())
        .cloned()
    else {
        return false;
    };
    let record = local
        .service
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .scoped_id(&source, &uid);
    let name = w.rt.event_name(lince_records::view::OPEN_RECORD);
    w.emit(w.rt.root(), name, Rc::new(record));
    true
}

pub fn ready(w: &World, pid: Pid) -> bool {
    source(w, pid).is_some_and(|s| {
        w.ext::<Local>()
            .is_some_and(|local| local.records.borrow().contains_key(&s))
    })
}

pub fn discard(w: &World, pid: Pid) {
    if let Some(local) = w.ext::<Local>()
        && let Some(source) = local.workspaces.borrow_mut().remove(&pid)
    {
        local.records.borrow_mut().remove(&source);
        local.prepared.borrow_mut().remove(&pid);
        let _ = local.service.tx.send(Command::Discard(source));
    }
}

pub fn keep(w: &mut World, pid: Pid, done: Done) {
    let Some(local) = w.ext::<Local>() else {
        done(w, Ok(()));
        return;
    };
    let Some(source) = source(w, pid) else {
        done(w, Ok(()));
        return;
    };
    if let Err(e) = local
        .service
        .tx
        .send(Command::Keep(source, w.poster(), done))
        && let Command::Keep(_, _, done) = e.0
    {
        done(w, Err("The practice service is unavailable".into()));
    }
}

pub fn item_source(w: &World, workspace: Pid, settings: &[(Text, Value)]) -> Option<Source> {
    item_source_of(settings).or_else(|| source(w, workspace))
}

/// The practice Cell an item's own settings name. Another Organ's Record is no practice Cell's
/// (an earlier save named its Organ so).
pub(crate) fn item_source_of(settings: &[(Text, Value)]) -> Option<Source> {
    settings
        .iter()
        .find_map(|(key, v)| match v {
            Value::Text(s) if &**key == KEY && !s.starts_with("organ/") => Some(s.clone()),
            _ => None,
        })
}
