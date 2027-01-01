use engine::{
    Engine,
    actions::{Action, ActionOutcome},
};
use fiote::{
    config::{ProjectScope, RecipientMode, Request, Secret, Settings, Status},
    provider::{Message, Provider},
    tools::Registry,
};
use nucleus::{MessageState, RecordKind};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use runs::{Automatic, InThread, Input, Runs, Target, Waiting};
use tokio::sync::{Mutex, watch};
use transport::fiote::Service;
use transport::native::workspace as workspace_tool;

mod activations;
mod agents;
mod assignments;
mod behavior;
mod call;
mod connections;
mod context;
pub(crate) mod credentials;
mod entry;
mod handoff;
mod history;
mod intake;
pub mod laboratory;
mod mentions;
pub use mentions::references;
mod output;
#[cfg(unix)]
mod pairings;
pub mod physical_workspace;
mod pictures;
mod plan;
mod profiles;
mod accounts;
mod runs;
mod skills;
mod stream;
mod talk;
mod threads_view;
#[cfg(test)]
mod tests;
mod timeline;
mod usage;
mod voice;
mod working_directory;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Configuration {
    #[serde(default)]
    agent: Option<fiote::acp::Config>,
    settings: Settings,
    author: String,
}

struct Running {
    shutdown: Arc<AtomicBool>,
    record: String,
    stop: watch::Sender<bool>,
}

struct Stored {
    settings: Settings,
    notes: Vec<String>,
}

fn differences(stored: &Settings, expected: &Settings, switch: bool) -> Vec<&'static str> {
    [
        (switch && stored.enabled != expected.enabled, "On or Off"),
        (stored.provider != expected.provider, "provider"),
        (stored.auth_method != expected.auth_method, "sign-in method"),
        (stored.endpoint != expected.endpoint, "endpoint"),
        (stored.account != expected.account, "account"),
        (stored.model != expected.model, "model"),
        (stored.reasoning != expected.reasoning, "thinking"),
        (stored.fast != expected.fast, "speed"),
        (
            stored.context_budget_bytes != expected.context_budget_bytes,
            "context limit",
        ),
        (stored.directory != expected.directory, "folder"),
    ]
    .into_iter()
    .filter_map(|(differs, field)| differs.then_some(field))
    .collect()
}

#[derive(Serialize, Deserialize)]
struct Pending {
    #[serde(default)]
    root: Option<String>,
    message: String,
}

struct Login {
    record: String,
    attempt: String,
    repair: bool,
    url: String,
    settings: Settings,
    task: tokio::task::JoinHandle<Result<Secret, String>>,
}

impl Login {
    fn matches(&self, record: &str, attempt: Option<&str>) -> bool {
        self.record == record && attempt.is_none_or(|id| self.attempt == id)
    }
}

#[derive(Clone)]
pub struct Host {
    agents: Arc<agents::Agents>,
    folder_grants: Arc<working_directory::Grants>,
    call_epoch: Arc<AtomicU64>,
    preparation: Arc<Mutex<()>>,
    profile_lock: Arc<Mutex<()>>,
    assignments: Arc<Mutex<assignments::Queue>>,
    activation_dispatch: Arc<Mutex<()>>,
    handoff_dispatch: Arc<Mutex<()>>,
    engine: Arc<Engine>,
    directory: PathBuf,
    running: Arc<Mutex<Runs>>,
    waiting: Arc<Mutex<Vec<Waiting>>>,
    talks: Arc<Mutex<HashMap<String, talk::Talk>>>,
    provider: Option<Arc<dyn Provider>>,
    credentials: Arc<credentials::Store>,
    login: Arc<Mutex<Option<Login>>>,
    model_limits: Arc<std::sync::Mutex<HashMap<String, HashMap<String, usize>>>>,
    refresh_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    catalog: Arc<fiote::adapters::Catalog>,
    connections: Arc<Mutex<HashMap<(String, String), connections::Opened>>>,
    #[cfg(unix)]
    pairings: Arc<Mutex<pairings::Pairings>>,
    assignment_wake: Arc<tokio::sync::Notify>,
    revision: Arc<AtomicU64>,
    changes: Changes,
    streams: Arc<stream::Streams>,
    plans: Arc<plan::Plans>,
}

#[derive(Clone, Default)]
struct Changes(Arc<watch::Sender<u64>>);

impl Changes {
    fn bump(&self) {
        self.0.send_modify(|n| *n = n.wrapping_add(1));
    }
}

struct Changed<'a>(&'a AtomicU64, &'a Changes);

impl Drop for Changed<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
        self.1.bump();
    }
}

fn reads(request: &Request) -> bool {
    matches!(
        request,
        Request::Directory
            | Request::Writing { .. }
            | Request::AssistantDirectory { .. }
            | Request::AssistantInspect { .. }
            | Request::InspectThread { .. }
            | Request::InspectParticipant { .. }
            | Request::Inspect { .. }
            | Request::InspectDashboard { .. }
            | Request::InspectToolHistory { .. }
            | Request::Accounts
            | Request::ThreadList { .. }
    )
}

impl Host {
    pub fn with_provider(mut self, provider: Arc<dyn Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    pub(crate) fn shared_credentials(&self) -> Arc<credentials::Store> {
        self.credentials.clone()
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.0.subscribe()
    }

    pub async fn live_digest(&self, record: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.revision.load(Ordering::Acquire).hash(&mut hasher);
        let mut running: Vec<String> = self
            .running
            .lock()
            .await
            .iter()
            .filter(|(_, run)| run.record == record)
            .map(|((thread, _), _)| thread.clone())
            .collect();
        running.sort();
        running.hash(&mut hasher);
        let mut waiting: Vec<String> = self
            .waiting
            .lock()
            .await
            .iter()
            .filter(|entry| entry.fiote == record)
            .map(|entry| entry.thread.clone())
            .collect();
        waiting.sort();
        waiting.hash(&mut hasher);
        let login = self
            .login
            .lock()
            .await
            .as_ref()
            .filter(|login| login.record == record)
            .map(|login| login.url.clone());
        login.hash(&mut hasher);
        let live = (
            self.agents.info(record).await,
            self.agents.activity(record).await,
            self.agents.questions(agents::Scope::Record(record)).await,
            self.tool_connections(record).await,
            self.task_entries(record).await,
        );
        serde_json::to_string(&live)
            .unwrap_or_default()
            .hash(&mut hasher);
        hasher.finish()
    }

    pub async fn thread_digest(&self, thread: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.revision.load(Ordering::Acquire).hash(&mut hasher);
        let mut running: Vec<String> = self
            .running
            .lock()
            .await
            .keys()
            .filter(|(replying, _)| replying == thread)
            .map(|(_, fiote)| fiote.clone())
            .collect();
        running.sort();
        running.hash(&mut hasher);
        let mut waiting: Vec<(String, Vec<String>)> = self
            .waiting
            .lock()
            .await
            .iter()
            .filter(|entry| entry.thread == thread)
            .map(|entry| (entry.fiote.clone(), entry.messages.clone()))
            .collect();
        waiting.sort();
        waiting.hash(&mut hasher);
        let scope = agents::Scope::Thread(thread);
        let pending = (
            self.agents.activity_in(scope).await,
            self.agents.questions(scope).await,
        );
        serde_json::to_string(&pending)
            .unwrap_or_default()
            .hash(&mut hasher);
        self.talks
            .lock()
            .await
            .get(thread)
            .map(talk::Talk::digest)
            .hash(&mut hasher);
        hasher.finish()
    }

    async fn cancel_login(&self) {
        if let Some(login) = self.login.lock().await.take() {
            login.task.abort();
        }
    }

    pub async fn open(engine: Arc<Engine>, directory: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        skills::install(&directory)?;
        let host = Self {
            agents: Default::default(),
            folder_grants: Default::default(),
            call_epoch: Default::default(),
            preparation: Arc::new(Mutex::new(())),
            profile_lock: Arc::new(Mutex::new(())),
            assignments: Arc::new(Mutex::new(
                assignments::Queue::load(&directory, &engine).await?,
            )),
            activation_dispatch: Arc::new(Mutex::new(())),
            handoff_dispatch: Arc::new(Mutex::new(())),
            credentials: Arc::new(credentials::Store::new(directory.join("credentials"))),
            login: Arc::new(Mutex::new(None)),
            model_limits: Default::default(),
            refresh_locks: Default::default(),
            catalog: Arc::new(fiote::adapters::Catalog::load(&directory).await?),
            connections: Default::default(),
            #[cfg(unix)]
            pairings: Arc::new(Mutex::new(pairings::Pairings::new(&directory))),
            assignment_wake: Default::default(),
            revision: Default::default(),
            changes: Default::default(),
            streams: Default::default(),
            plans: Arc::new(plan::Plans::open(&directory)),
            engine,
            directory,
            running: Default::default(),
            waiting: Default::default(),
            talks: Default::default(),
            provider: None,
        };
        for entry in std::fs::read_dir(&host.directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_name().to_string_lossy().starts_with("question-") {
                agents::questions::recover(&host.engine, &entry.path()).await?;
            }
            if entry.file_name().to_string_lossy().starts_with("turn-") {
                let pending: Pending = serde_json::from_slice(
                    &std::fs::read(entry.path()).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                if !store::records::exists(&host.engine.store.pool, &pending.message)
                    .await
                    .map_err(|error| error.to_string())?
                {
                    continue;
                }
                if let Some(root) = &pending.root
                    && store::records::exists(&host.engine.store.pool, root)
                        .await
                        .map_err(|error| error.to_string())?
                {
                    if let Some(mut progress) = store::records::get_extension(
                        &host.engine.store.pool,
                        root,
                        "lince.message-progress",
                    )
                    .await
                    .map_err(|error| error.to_string())?
                        && matches!(
                            progress["state"].as_str(),
                            Some("running" | "waiting for input")
                        )
                    {
                        progress["state"] = "interrupted".into();
                        progress["updated_ms"] = nucleus::operation::now_ms().into();
                        host.engine
                            .act(
                                Action::SetExtension {
                                    target: root.clone(),
                                    namespace: "lince.message-progress".into(),
                                    fds: progress,
                                },
                                None,
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                    }
                }
                let state = store::records::get_extension(
                    &host.engine.store.pool,
                    &pending.message,
                    "lince.message",
                )
                .await
                .map_err(|e| e.to_string())?;
                host.engine
                    .access_scope(true, async {
                        timeline::recover_tools(&host.engine, &pending.message).await
                    })
                    .await
                    .map_err(words)?;
                host.recover_thread_quantity(&pending.message).await?;
                if state.as_ref().and_then(|value| value["state"].as_str()) != Some("writing") {
                    std::fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                    continue;
                }
                host.engine.access_scope(true, async {
                    let row = store::records::get(&host.engine.store.pool, &pending.message).await?
                        .ok_or_else(|| engine::EngineError::UnknownRecord(pending.message.clone()))?;
                    let note = "Fiote was interrupted when the Cell stopped. Record and file operations may have completed; check their current state before asking again.";
                    host.engine.act(Action::ReviseMessage {
                        message: pending.message,
                        body: if row.body.is_empty() { note.into() } else { format!("{}\n\n{note}", row.body) },
                        state: MessageState::Interrupted,
                    }, None).await
                }).await.map_err(words)?;
                std::fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        store::sqlx::query("UPDATE fiote_activation SET state = 'interrupted', detail = 'The Cell stopped. Inspect completed effects before requesting another run.' WHERE state = 'running'").execute(&host.engine.store.pool).await.map_err(|e| e.to_string())?;
        let records: Vec<String> = store::sqlx::query_scalar(
            "SELECT e.record_uid FROM record_extension e JOIN record r ON r.uid = e.record_uid WHERE e.namespace = 'lince.fiote' AND r.deleted_at IS NULL",
        )
        .fetch_all(&host.engine.store.pool)
        .await
        .map_err(|e| e.to_string())?;
        for record in records {
            host.engine.register_fiote_availability(
                &record,
                host.load(&record)?
                    .is_some_and(|config| config.settings.enabled),
            );
        }
        #[cfg(unix)]
        host.pairings.lock().await.restore(&host.engine).await;
        Ok(host)
    }

    fn path(&self, record: &str) -> Result<PathBuf, String> {
        if !nucleus::valid_uid(record, "r") {
            return Err("Fiote requires a Record UID.".into());
        }
        Ok(self.directory.join(format!("{record}.json")))
    }

    fn load(&self, record: &str) -> Result<Option<Configuration>, String> {
        match std::fs::read(self.path(record)?) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| "Cannot read this Fiote's settings.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn record(&self, uid: &str) -> Result<store::records::RecordRow, String> {
        store::records::get(&self.engine.store.pool, uid)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "This Record no longer exists.".into())
    }

    async fn status(&self, record: &str) -> Result<Status, String> {
        self.record(record).await?;
        let config = self.load(record)?;
        self.engine.register_fiote_availability(
            record,
            config
                .as_ref()
                .is_some_and(|config| config.settings.enabled),
        );
        if config
            .as_ref()
            .is_none_or(|config| !config.settings.enabled)
        {
            store::sqlx::query("UPDATE fiote_activation SET state = 'cancelled', detail = 'Fiote disabled' WHERE fiote_uid = ? AND state IN ('queued','waiting')").bind(record).execute(&self.engine.store.pool).await.map_err(|e| e.to_string())?;
        }
        let mut running: Vec<_> = self
            .running
            .lock()
            .await
            .iter()
            .filter(|(_, run)| run.record == record)
            .map(|((thread, _), _)| thread.clone())
            .collect();
        running.sort();
        let (login_url, login_attempt) = {
            let login = self.login.lock().await;
            let pending = login.as_ref().filter(|login| login.record == record);
            (
                pending.map(|login| login.url.clone()),
                pending.map(|login| login.attempt.clone()),
            )
        };
        let requires_credential = config.as_ref().is_some_and(|config| {
            config.agent.is_none()
                && config.settings.enabled
                && self
                    .catalog
                    .method(&config.settings)
                    .map_or(true, |method| {
                        method.kind != fiote::adapters::AuthKind::None
                    })
        });
        let has_key = match config.as_ref().filter(|_| requires_credential) {
            Some(config) => self
                .credentials
                .key(&credentials::slot(&config.settings))
                .await?
                .is_some(),
            None => false,
        };
        let instructions = self.prompt_sources(record).await;
        let working_directory = self.working_directory_status(record).await;
        let agent_info = self
            .agents
            .visible_info(
                record,
                config.as_ref().and_then(|c| c.agent.as_ref()),
                working_directory.effective.as_deref(),
                working_directory.scope,
            )
            .await;
        Ok(Status {
            context_settings: serde_json::Value::Null,
            assistant_reply: None,
            tool_history: None,
            assistant_directory: None,
            assistant_request: None,
            intake: self.intake_selection().await?,
            handoffs: self.handoff_receipts(None, Some(record)).await?,
            working_directory,
            connections: self.profile_status(record).await?,
            activations: self
                .engine
                .fiote_activations(record)
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|activation| serde_json::to_value(activation).map_err(|e| e.to_string()))
                .collect::<Result<_, _>>()?,
            questions: self.agents.questions(agents::Scope::Record(record)).await,
            usage: Vec::new(),
            agent_session: None,
            session: None,
            behavior: self.behavior(record).await?,
            instruction_error: instructions.as_ref().err().cloned(),
            instructions: instructions.unwrap_or_default(),
            fiotes: self.fiote_choices().await?,
            tasks: self.task_sessions(record).await?,
            agent: config.as_ref().and_then(|config| config.agent.clone()),
            agent_info,
            agent_activity: self.agents.activity(record).await,
            tool_connections: self.tool_connections(record).await,
            record: record.into(),
            has_key,
            requires_credential,
            provider_diagnostics: self.catalog.diagnostics.clone(),
            providers: self.catalog.descriptors.clone(),
            login_url,
            login_pending: login_attempt.is_some(),
            login_attempt,
            settings: config.map(|config| config.settings).unwrap_or_default(),
            running,
            picture: self.fiote_picture(record),
            me: Some(self.local_uid().await?),
            ..Default::default()
        })
    }

    async fn configure(
        &self,
        record: &str,
        settings: Settings,
        key: Option<Secret>,
    ) -> Result<Stored, String> {
        self.engine
            .access_scope(true, async {
                self.configure_inner(record, settings, key)
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }

    async fn configure_inner(
        &self,
        record: &str,
        mut settings: Settings,
        key: Option<Secret>,
    ) -> Result<Stored, String> {
        self.record(record).await?;
        let previous = self.load(record)?;
        let agent = previous
            .as_ref()
            .and_then(|previous| previous.agent.clone())
            .filter(|_| settings.provider.0.is_empty());
        if agent.is_some() || (!settings.enabled && settings.provider.0.is_empty()) {
            settings.validate()?;
        } else {
            self.catalog.validate(&mut settings)?;
        }
        let mut notes = Vec::new();
        let model_changed = previous.as_ref().is_none_or(|previous| {
            previous.settings.model != settings.model
                || credentials::slot(&previous.settings) != credentials::slot(&settings)
        });
        if agent.is_none() && !settings.provider.0.is_empty() && model_changed {
            let native = fiote::communication::native::has_native_login(&settings);
            if let Some(model) = self
                .account_models(&credentials::slot(&settings))
                .await
                .into_iter()
                .find(|model| model.id == settings.model)
            {
                notes.extend(accounts::fit_model(&mut settings, &model, native));
            }
        }
        let running = self.running.lock().await;
        if settings.enabled {
            self.prepare(record).await?;
        }
        if let Some(key) = key.filter(|key| !key.0.trim().is_empty()) {
            if agent.is_some() || settings.provider.0.is_empty() {
                return Err("Choose a provider before saving its key.".into());
            }
            if key.0.len() > 65_536 {
                return Err("Enter a credential of at most 64 KiB.".into());
            }
            self.credentials
                .put(credentials::slot(&settings), key)
                .await?;
            self.assignment_wake.notify_one();
        }
        if settings.enabled
            && agent.is_none()
            && self.catalog.method(&settings)?.kind != fiote::adapters::AuthKind::None
        {
            match self.credentials.key(&credentials::slot(&settings)).await {
                Ok(Some(_)) => {}
                Ok(None) => notes.push(format!(
                    "Sign in to {} before this Fiote can answer.",
                    self.catalog.descriptor(&settings.provider)?.label
                )),
                Err(error) => notes.push(error),
            }
        }
        self.agents
            .close_record_except(record, &runs::replies_of(&running, record))
            .await;
        let changed_access = previous.as_ref().is_some_and(|old| {
            old.settings.directory != settings.directory || old.agent.is_some() != agent.is_some()
        });
        if changed_access {
            self.folder_grants.clear_record(record);
        }
        save(
            &self.path(record)?,
            &Configuration {
                settings: settings.clone(),
                author: record.to_string(),
                agent,
            },
        )?;
        drop(running);
        if changed_access {
            self.close_tools_for(record, None).await;
        }
        Ok(Stored { settings, notes })
    }

    fn read_back(&self, record: &str, stored: &Stored) -> String {
        match self.stored_matches(record, &stored.settings) {
            Err(reason) => format!("Not saved: {reason}"),
            Ok(()) if stored.notes.is_empty() => "Saved".into(),
            Ok(()) => format!("Saved. {}", stored.notes.join(" ")),
        }
    }

    async fn applies(&self, record: &str, words: String) -> String {
        let busy = self
            .running
            .lock()
            .await
            .values()
            .any(|run| run.record == record);
        if !busy || words.starts_with("Not saved") {
            words
        } else if words.ends_with('.') {
            format!("{words} Applies from the next reply.")
        } else {
            format!("{words}. Applies from the next reply.")
        }
    }

    fn stored_matches(&self, record: &str, expected: &Settings) -> Result<(), String> {
        let config = self
            .load(record)?
            .ok_or("nothing was stored for this Fiote.")?;
        let differing = differences(&config.settings, expected, true);
        if !differing.is_empty() {
            return Err(format!(
                "the stored {} differ from what was sent.",
                differing.join(", ")
            ));
        }
        if config.agent.is_none()
            && let Ok(profiles) = self.profiles(record)
            && let Some(selected) = &profiles.selected
            && let Some(profile) = profiles
                .entries
                .iter()
                .find(|profile| &profile.id == selected)
            && let fiote::connection::Connection::Model { settings } = &profile.connection
        {
            let differing = differences(settings, &config.settings, false);
            if !differing.is_empty() {
                return Err(format!(
                    "the selected connection keeps another {}.",
                    differing.join(", ")
                ));
            }
        }
        Ok(())
    }

    pub async fn stop_all(&self) {
        #[cfg(unix)]
        let _ = self.pairings.lock().await.stop(true).await;
        let result = self
            .engine
            .access_scope(true, async {
                self.stop_all_inner(true).await;
                Ok(())
            })
            .await;
        if let Err(error) = result {
            tracing::warn!(%error, "Could not stop Fiote");
            return;
        }
        let mut changes = self.changes();
        let finished = async {
            loop {
                let stopping = self
                    .running
                    .lock()
                    .await
                    .values()
                    .any(|run| *run.stop.borrow());
                if !stopping || changes.changed().await.is_err() {
                    break;
                }
            }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(5), finished)
            .await
            .is_err()
        {
            tracing::warn!("Fiote replies still closing at shutdown");
        }
    }

    async fn stop_all_inner(&self, shutdown: bool) {
        self.call_epoch.fetch_add(1, Ordering::AcqRel);
        if let Err(error) = store::sqlx::query("UPDATE fiote_activation SET state = 'cancelled', detail = 'Stopped by the person' WHERE state IN ('queued','waiting')").execute(&self.engine.store.pool).await {
            tracing::warn!(%error, "Could not stop pending activations");
        }
        if let Err(error) = self.stop_queued_assignments().await {
            tracing::warn!(%error, "Could not stop queued assignments");
        }
        let running = self.running.lock().await;
        for run in running.values() {
            if shutdown && !*run.stop.borrow() {
                run.shutdown.store(true, Ordering::Release);
            }
            run.stop.send_replace(true);
        }
        self.waiting.lock().await.clear();
        self.changes.bump();
        self.end_all_talk().await;
        self.agents.close_all().await;
        for (_, open) in self.connections.lock().await.drain() {
            open.connection.close().await;
        }
        self.cancel_login().await;
        drop(running);
    }

    async fn history(&self, thread: &str, author: &str) -> Result<Vec<Message>, String> {
        self.history_excluding(thread, author, &[]).await
    }

    async fn history_excluding(
        &self,
        thread: &str,
        author: &str,
        exclude: &[String],
    ) -> Result<Vec<Message>, String> {
        let Some(predicate) = store::concepts::resolve(&self.engine.store.pool, "message-in")
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(Vec::new());
        };
        let rows =
            store::assertions::recent_messages(&self.engine.store.pool, &predicate, thread, 100001)
                .await
                .map_err(|e| e.to_string())?;
        if rows.len() > 100000 {
            return Err("This conversation exceeds 100,000 Messages. Start another conversation; its original history remains saved.".into());
        }
        let mut messages = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let tool_messages: std::collections::HashSet<String> = store::sqlx::query_scalar(
            "SELECT a.subject_uid FROM record_assertion a
             JOIN record_extension e ON e.record_uid = a.subject_uid AND e.namespace = 'lince.tool-call'
             WHERE a.object_uid = ? AND a.predicate_uid = ? AND a.retracted_at IS NULL",
        )
        .bind(thread)
        .bind(&predicate)
        .fetch_all(&self.engine.store.pool)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .collect();
        for row in rows.into_iter().rev() {
            if tool_messages.contains(&row.uid) || exclude.contains(&row.uid) {
                continue;
            }
            let metadata =
                store::records::get_extension(&self.engine.store.pool, &row.uid, "lince.message")
                    .await
                    .map_err(|e| e.to_string())?;
            let assistant =
                metadata.as_ref().and_then(|value| value["author"].as_str()) == Some(author);
            if !assistant
                && metadata.as_ref().and_then(|value| value["state"].as_str()) == Some("writing")
            {
                continue;
            }
            seen.insert(row.uid.clone());
            let interrupted =
                metadata.as_ref().and_then(|value| value["state"].as_str()) == Some("interrupted");
            if assistant
                && let Some(frames) = self
                    .restore_frames(&row.uid, &row.body, &messages, &seen)
                    .await?
            {
                messages.extend(frames);
                continue;
            }
            let body = if interrupted {
                format!("[Interrupted turn]\n{}", row.body)
            } else {
                row.body
            };
            let content = store::message_content::load(&self.engine.store.pool, &row.uid)
                .await
                .map_err(|error| error.to_string())?;
            messages.push(if assistant && !content.is_empty() {
                Message::RichAssistant {
                    text: body,
                    content,
                }
            } else if assistant {
                Message::Assistant {
                    text: body,
                    calls: Vec::new(),
                }
            } else {
                if content.is_empty() {
                    Message::User(body)
                } else {
                    Message::RichUser {
                        text: body,
                        content,
                    }
                }
            });
        }
        Ok(messages)
    }
}

fn save(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let directory = path.parent().ok_or("Settings directory is missing.")?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    {
        let mut buffered = BufWriter::new(file.as_file_mut());
        serde_json::to_writer(&mut buffered, value).map_err(|e| e.to_string())?;
        buffered.flush().map_err(|e| e.to_string())?;
    }
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    std::fs::File::open(directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn words(error: engine::EngineError) -> String {
    match error {
        engine::EngineError::Consequence(message)
        | engine::EngineError::Forbidden(message)
        | engine::EngineError::Conflict { message, .. } => message,
        other => other.to_string(),
    }
}

#[async_trait::async_trait]
impl Service for Host {
    async fn discover(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<fiote::assistant::Directory, String> {
        self.assistant_directory(offset, limit).await
    }

    async fn delegate(
        &self,
        source: fiote::assistant::Source,
        request: fiote::assistant::Delegate,
    ) -> Result<fiote::assistant::Handoff, String> {
        let _changed = Changed(&self.revision, &self.changes);
        self.delegate_request(source, request).await
    }

    async fn handoffs(&self, thread: &str) -> Result<Vec<fiote::assistant::Handoff>, String> {
        self.record(thread).await?;
        self.handoff_receipts(Some(thread), None).await
    }
    async fn terminal(
        &self,
        request: fiote::acp::terminal::TerminalRequest,
    ) -> Result<fiote::acp::terminal::TerminalFrame, String> {
        if engine::operation_origin::is_delegated() {
            return Err("Use the agent login terminal directly in the owner session.".into());
        }
        let _changed = Changed(&self.revision, &self.changes);
        self.login_terminal(request).await
    }
    async fn handle(&self, request: Request) -> Result<Status, String> {
        let delegated = engine::operation_origin::is_delegated();
        if delegated && request.requires_operator() {
            return Err("Change Fiote accounts, context and permissions directly in the owner session.".into());
        }
        let mut status = self.dispatch_request(request).await?;
        if delegated {
            status.hide_operator_details();
        } else if status.plan_usage.is_null() {
            status.plan_usage = self.plans.usage("");
        }
        Ok(status)
    }

    async fn send(&self, thread: &str, body: &str) -> Result<Option<ActionOutcome>, String> {
        self.engine
            .access_scope(true, async {
                Box::pin(self.start_turn(thread, body, &[]))
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }
    async fn send_content(
        &self,
        thread: &str,
        body: &str,
        content: &[nucleus::message::MessagePart],
    ) -> Result<Option<ActionOutcome>, String> {
        self.engine
            .access_scope(true, async {
                Box::pin(self.start_turn(thread, body, content))
                    .await
                    .map_err(engine::EngineError::Consequence)
            })
            .await
            .map_err(words)
    }
}

impl Host {
    async fn dispatch_request(&self, request: Request) -> Result<Status, String> {
        let _changed = (!reads(&request)).then(|| Changed(&self.revision, &self.changes));
        if let Request::AssistantSend { request } = request {
            let receipt = self.assistant_send(request).await?;
            let mut status = self.status(&receipt.target).await?;
            status.assistant_request = Some(receipt);
            return Ok(status);
        }
        if let Request::AssistantContinue {
            request,
            conversation,
        } = request
        {
            let receipt = self.assistant_continue(request, conversation).await?;
            let mut status = self.status(&receipt.target).await?;
            status.assistant_request = Some(receipt);
            return Ok(status);
        }
        if let Request::AssistantInspect { request_id } = &request {
            let receipt = self.assistant_receipt(request_id).await?;
            let mut status = self.status(&receipt.target).await?;
            if receipt.state == "completed"
                && let Some(reply) = &receipt.reply
            {
                let message = self.record(reply).await?;
                status.assistant_reply = Some(message.body.chars().take(65_536).collect());
            }
            status.assistant_request = Some(receipt);
            return Ok(status);
        }
        match request {
            Request::ThreadList { query } => {
                return Ok(Status {
                    thread_list: Some(self.thread_list(query).await?),
                    ..Default::default()
                });
            }
            Request::Accounts => {
                return Ok(Status {
                    accounts: self.accounts().await?,
                    providers: self.catalog.descriptors.clone(),
                    provider_diagnostics: self.catalog.diagnostics.clone(),
                    ..Default::default()
                });
            }
            Request::AccountName { account, name } => {
                self.account_preference(account, Some(name), None).await?;
                return Ok(Status {
                    accounts: self.accounts().await?,
                    ..Default::default()
                });
            }
            Request::ManualModel { account, model } => {
                self.account_preference(account, None, Some(model)).await?;
                return Ok(Status {
                    accounts: self.accounts().await?,
                    ..Default::default()
                });
            }
            Request::RefreshModels { account } => {
                let check = self.refresh_models(&account).await?;
                return Ok(Status {
                    accounts: self.accounts().await?,
                    saved: Some(check.detail),
                    ..Default::default()
                });
            }
            Request::UseAccount {
                record,
                account,
                model,
            } => {
                let saved = self.use_account(&record, &account, &model).await?;
                let mut status = self.status(&record).await?;
                status.accounts = self.accounts().await?;
                status.saved = Some(self.applies(&record, saved).await);
                return Ok(status);
            }
            Request::Connect {
                record,
                provider,
                auth_method,
                endpoint,
                api_key,
            } => {
                let saved = self
                    .connect_account(&record, &provider, &auth_method, &endpoint, api_key)
                    .await?;
                let mut status = self.status(&record).await?;
                status.accounts = self.accounts().await?;
                status.saved = Some(if saved.starts_with("Saved") {
                    self.applies(&record, saved).await
                } else {
                    saved
                });
                return Ok(status);
            }
            Request::AccountModel {
                account,
                model,
                favorite,
                default,
            } => {
                self.account_model(&account, &model, favorite, default)
                    .await?;
                return Ok(Status {
                    accounts: self.accounts().await?,
                    ..Default::default()
                });
            }
            Request::StopAll => {
                self.stop_all_inner(false).await;
                #[cfg(unix)]
                self.pairings.lock().await.stop(false).await?;
                return Ok(Status {
                    accounts: self.accounts().await?,
                    ..Default::default()
                });
            }
            Request::ThreadMove {
                thread,
                quantity,
                order,
            } => {
                self.move_thread(&thread, quantity, order).await?;
                return Ok(Status::default());
            }
            Request::ThreadMark {
                thread,
                pinned,
                read,
            } => {
                self.thread_mark(&thread, pinned, read).await?;
                return Ok(Status::default());
            }
            Request::NewThread {
                source,
                title,
                recipients,
                choices,
            } => {
                let (thread, source) = self.new_thread(source, title, recipients, choices).await?;
                return Ok(Status {
                    opened_thread: Some(thread),
                    opened_source: Some(source),
                    ..Default::default()
                });
            }
            Request::Recipients { thread, recipients } => {
                self.set_recipients(&thread, recipients).await?;
                return self.thread_status(&thread).await;
            }
            Request::ThreadChoose { thread, choice } => {
                let record = choice.fiote.clone();
                self.thread_choose(&thread, choice).await?;
                return self
                    .handle_record(Request::InspectParticipant { thread, record })
                    .await;
            }
            Request::Writing { thread, writing } => {
                self.writing(&thread, writing).await?;
                return Ok(Status::default());
            }
            request => return self.handle_record(request).await,
        }
    }

    async fn thread_status(&self, thread: &str) -> Result<Status, String> {
        Box::pin(self.handle_record(Request::InspectThread {
            thread: thread.into(),
        }))
        .await
    }

    async fn thread_requests(&self, thread: &str, status: &mut Status) {
        let scope = agents::Scope::Thread(thread);
        status.agent_activity = self.agents.activity_in(scope).await;
        status.questions = self.agents.questions(scope).await;
    }

    async fn complete_native_login(
        &self,
        record: &str,
        mut settings: Settings,
        key: Secret,
        repair: bool,
    ) -> Result<String, String> {
        let slot = credentials::slot(&settings);
        let ready = fiote::communication::native::account_ready(&settings, &key)?;
        {
            let _lock = self.profile_lock.lock().await;
            self.record(record).await?;
            if repair {
                let (owner, current) = self.saved_model_account(&slot).await?;
                if owner != record {
                    return Err("The account changed during sign-in. Choose its row again.".into());
                }
                settings = current;
            } else {
                self.reject_duplicate_login(&slot, &key).await?;
                if let Some(current) = self.load(record)? {
                    settings.directory = current.settings.directory;
                }
            }
            self.store_model_profile(record, &settings, false)?;
            self.credentials.put(slot.clone(), key).await?;
            self.assignment_wake.notify_one();
        }
        if !ready {
            return Err("Signed in to ChatGPT. Plan usage was not granted. Check your plan settings before signing in again.".into());
        }
        let check = self.refresh_models(&slot).await?;
        if !check.ready {
            return Ok(format!(
                "Sign-in saved. Could not refresh models. {}",
                check.detail
            ));
        }
        if repair {
            let Some(current) = self
                .load(record)?
                .filter(|c| c.agent.is_none() && credentials::slot(&c.settings) == slot)
            else {
                return Ok("Signed in. The active account is unchanged.".into());
            };
            if !current.settings.model.is_empty() {
                return Ok(format!("Signed in. {}", check.detail));
            }
            settings = current.settings;
        }
        let mut notes = Vec::new();
        if settings.model.is_empty() {
            let models = self.account_models(&slot).await;
            let preferred = self.default_model(&slot);
            let Some(model) = models
                .iter()
                .find(|m| Some(&m.id) == preferred.as_ref())
                .or_else(|| models.first())
            else {
                return Ok(
                    "Signed in. No models were listed. Refresh or enter an ID in Providers.".into(),
                );
            };
            settings.model = model.id.clone();
            notes.push(format!("Signed in. {} is this Fiote's model.", model.name));
            notes.extend(accounts::fit_model(&mut settings, model, true));
        }
        let mut stored = self.configure(record, settings, None).await?;
        self.save_native_profile(record, &stored.settings).await?;
        stored.notes.extend(notes);
        Ok(self.read_back(record, &stored))
    }

    async fn handle_record(&self, request: Request) -> Result<Status, String> {
        let mut assistant_directory = None;
        let mut saved = None;
        let repair = matches!(&request, Request::Reauthenticate { .. });
        let request = match request {
            Request::Reauthenticate { account } => {
                let (record, settings) = self.saved_model_account(&account).await?;
                if self.catalog.method(&settings)?.kind != fiote::adapters::AuthKind::Browser {
                    return Err("Choose an account with browser sign-in.".into());
                }
                Request::BrowserStart { record, settings }
            }
            other => other,
        };
        let inspect_library = !engine::operation_origin::is_delegated()
            && matches!(
                request,
                Request::Inspect { .. } | Request::ContextSettings { .. }
                    | Request::ProjectAccess { thread: None, .. }
            );
        let inspected = match &request {
            Request::InspectThread { thread }
            | Request::InspectParticipant { thread, .. }
            | Request::ProjectAccess {
                thread: Some(thread),
                ..
            }
            | Request::ThreadProject { thread, .. }
            | Request::RefreshInstructions { thread, .. }
            | Request::SessionOptions { thread, .. }
            | Request::SessionReset { thread, .. }
            | Request::SessionSetOption { thread, .. }
            | Request::SessionDirectories { thread, .. } => Some(thread.clone()),
            _ => None,
        };
        let record = match request {
            Request::AssistantDirectory {
                record,
                offset,
                limit,
            } => {
                assistant_directory = Some(self.assistant_directory(offset, limit).await?);
                record
            }
            Request::AssistantSend { .. }
            | Request::AssistantContinue { .. }
            | Request::AssistantInspect { .. }
            | Request::ThreadList { .. }
            | Request::Accounts
            | Request::AccountName { .. }
            | Request::ManualModel { .. }
            | Request::RefreshModels { .. }
            | Request::UseAccount { .. }
            | Request::Connect { .. }
            | Request::AccountModel { .. }
            | Request::StopAll
            | Request::ThreadMove { .. }
            | Request::ThreadMark { .. }
            | Request::NewThread { .. }
            | Request::Recipients { .. }
            | Request::ThreadChoose { .. }
            | Request::Writing { .. } => unreachable!(),
            Request::Delete { record } => {
                if !self
                    .running
                    .lock()
                    .await
                    .values()
                    .all(|run| run.record != record)
                {
                    return Err("Stop this Fiote before deleting it.".into());
                }
                let choices = self.fiote_choices().await?;
                if choices.len() <= 1 {
                    return Err("Create another Fiote before deleting the last one.".into());
                }
                for choice in &choices {
                    if self
                        .engine
                        .fiote_parent(&choice.record)
                        .await
                        .map_err(|error| error.to_string())?
                        .as_deref()
                        == Some(&record)
                    {
                        return Err("Choose another parent for this Fiote's descendants before deleting it.".into());
                    }
                }
                self.agents.close_record(&record).await;
                self.engine
                    .act(Action::DeleteRecord { target: record }, None)
                    .await
                    .map_err(|error| error.to_string())?;
                self.fiote_choices()
                    .await?
                    .first()
                    .ok_or("No Fiotes remain. Create a Fiote to continue.")?
                    .record
                    .clone()
            }
            Request::Directory => self.directory().await?,
            Request::ThreadProject {
                record,
                thread,
                directory,
                access,
                policy,
            } => {
                self.set_project(&record, &thread, directory, access, policy)
                    .await?;
                self.close_tools_for(&record, Some(&thread)).await;
                record
            }
            Request::WorkingDirectory { record, directory } => {
                self.set_working_directory(&record, directory).await?;
                saved = Some("Saved".into());
                record
            }
            Request::ProjectAccess {
                record,
                thread,
                directory,
                scope,
                confirmed,
            } => {
                self.set_project_access(&record, thread.as_deref(), &directory, scope, confirmed)
                    .await?;
                self.close_tools_for(&record, thread.as_deref()).await;
                record
            }
            Request::Create { head, instructions, initial_role } => {
                let role = if let Some((id, revision)) = initial_role {
                    let mut db = self.engine.store.pool.acquire().await.map_err(|e| e.to_string())?;
                    let row = store::roles::get_on(&mut db, id)
                        .await
                        .map_err(|e| e.to_string())?
                        .filter(|r| r.revision == revision)
                        .ok_or("Role changed. Choose the initial Role again.")?;
                    Some(row.name)
                } else {
                    None
                };
                let duplicate:bool=store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM record r JOIN record_extension e ON e.record_uid=r.uid WHERE r.deleted_at IS NULL AND e.namespace='lince.fiote' AND trim(r.head)=? COLLATE NOCASE)").bind(head.trim()).fetch_one(&self.engine.store.pool).await.map_err(|e|e.to_string())?;
                if duplicate {
                    return Err("A Fiote already has this name.".into());
                }
                let record = self
                    .engine
                    .act(
                        Action::CreateAgent {
                            head,
                            operated_by: None,
                        },
                        None,
                    )
                    .await
                    .map_err(|error| error.to_string())?
                    .created
                    .ok_or("Could not create Fiote.")?;
                let setup = async {
                    if !instructions.trim().is_empty() {
                        self.engine
                            .act(
                                Action::EditRecordText {
                                    target: record.clone(),
                                    head: None,
                                    body: Some(instructions),
                                },
                                None,
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    self.prepare(&record).await?;
                    if let Some(role) = role {
                        self.engine
                            .act(
                                Action::AssignRoles {
                                    person: record.clone(),
                                    roles: vec![role],
                                    expected_revision: 0,
                                },
                                None,
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                    Ok::<(), String>(())
                }
                .await;
                if let Err(e) = setup {
                    self.engine
                        .act(
                            Action::DeleteRecord {
                                target: record.clone(),
                            },
                            None,
                        )
                        .await
                        .map_err(|cleanup| {
                            format!("{e}. Could not remove incomplete Fiote: {cleanup}")
                        })?;
                    return Err(e);
                }
                record
            }

            Request::InspectParticipant { thread, record } => {
                if !self.selected_fiote(&thread, &record).await? {
                    return self.thread_status(&thread).await;
                }
                record
            }
            Request::InspectThread { thread } => match self.thread_fiote_of(&thread).await? {
                Some(fiote) => fiote,
                None => {
                    let mut status = self.people_status(&thread).await?;
                    self.thread_requests(&thread, &mut status).await;
                    if !engine::operation_origin::is_delegated()
                        && status.recipients.iter().any(|r| r.id == "automatic")
                    {
                        status.intake = self.intake_selection().await?;
                        self.inspect_automatic_context(&thread, &mut status).await?;
                    }
                    return Ok(status);
                }
            },
            Request::Activate {
                record,
                value,
                request_id,
            } => {
                self.engine
                    .act(
                        Action::ActivateFiote {
                            target: record.clone(),
                            value,
                            request_id,
                        },
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                record
            }
            Request::CancelActivations { record } => {
                store::sqlx::query("UPDATE fiote_activation SET state = 'cancelled', detail = 'Stopped before starting' WHERE fiote_uid = ? AND state IN ('queued','waiting')").bind(&record).execute(&self.engine.store.pool).await.map_err(|e| e.to_string())?;
                for run in self
                    .running
                    .lock()
                    .await
                    .values()
                    .filter(|run| run.record == record)
                {
                    let _ = run.stop.send(true);
                }
                record
            }
            Request::Behavior {
                record,
                prompt_parent,
                run_assigned,
            } => {
                self.prepare(&record).await?;
                self.engine
                    .act(
                        Action::ConfigureFiote {
                            target: record.clone(),
                            prompt_parent,
                            run_assigned,
                        },
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                record
            }
            Request::ContextSettings { record, settings } => {
                self.prepare(&record).await?;
                let running = self.running.lock().await;
                if !runs::replies_of(&running, &record).is_empty() {
                    return Err("Finish the current turn before changing tool access.".into());
                }
                skills::Library::configure(&self.directory, &record, settings)?;
                self.agents.close_record(&record).await;
                self.close_tools_for(&record, None).await;
                record
            }
            Request::RefreshInstructions { record, thread } => {
                let record = self.session_owner(&record, &thread).await?;
                self.refresh_instructions(&record, &thread).await?;
                record
            }
            Request::RetryAssignment { record, thread } => {
                self.retry_assignment(&record, &thread).await?;
                record
            }
            Request::SessionReset { thread, record } => self.reset_session(&thread, record).await?,
            Request::SessionOptions { thread, record } => {
                self.open_session_options(&thread, record).await?
            }
            Request::SessionDirectories {
                thread,
                record,
                directories,
            } => self.set_session_directories(&thread, record, directories).await?,
            Request::SessionSetOption {
                thread,
                record,
                option,
                value,
            } => {
                self.set_session_option(&thread, record, &option, &value)
                    .await?
            }
            Request::AgentDiscover { record, config } => {
                self.discover_agent(&record, config).await?;
                record
            }
            Request::AgentConfigure { record, config } => {
                self.configure_agent(&record, config).await?;
                self.remember_connection_configuration(&record).await?;
                saved = Some("Saved".into());
                record
            }
            Request::AgentCheck { record, config } => {
                self.check_agent(&record, config).await?;
                record
            }
            Request::AgentCancelLogin { record } => {
                self.cancel_agent_login(&record).await?;
                record
            }
            Request::AgentOptions { record, config } => {
                self.agent_options(&record, config).await?;
                self.remember_connection_configuration(&record).await?;
                saved = Some("Saved".into());
                record
            }
            Request::AgentSetOption {
                record,
                option,
                value,
            } => {
                self.set_agent_option(&record, &option, &value).await?;
                self.remember_connection_configuration(&record).await?;
                saved = Some("Saved".into());
                record
            }
            Request::AgentLogout { record } => {
                self.logout_agent(&record).await?;
                saved =
                    Some("Signed out of the agent. Your provider may still be signed in.".into());
                record
            }
            Request::AgentAuthenticate { record, method } => {
                self.authenticate_agent(&record, &method).await?;
                record
            }
            Request::AgentQuestionAnswer {
                record,
                request,
                answer,
            } => {
                self.record(&record).await?;
                self.agents
                    .answer_question(&record, &request, answer)
                    .await?;
                record
            }
            Request::AgentPermission {
                record,
                thread,
                request,
                option,
            } => {
                self.agents
                    .answer(&record, &thread, &request, option)
                    .await?;
                record
            }
            Request::OpenTools { record, thread } => {
                let record = self.session_owner(&record, &thread).await?;
                self.open_tools(&record, &thread).await?;
                record
            }
            Request::CloseTools { record, thread } => {
                let record = self.session_owner(&record, &thread).await?;
                let open = self
                    .connections
                    .lock()
                    .await
                    .remove(&(thread.clone(), record.clone()));
                if let Some(open) = open {
                    open.connection.close().await;
                }
                record
            }
            Request::Prepare { record } => {
                self.prepare(&record).await?;
                record
            }
            Request::Reauthenticate { .. } => unreachable!(),
            Request::BrowserStart {
                record,
                mut settings,
            } => {
                self.record(&record).await?;
                let native = fiote::communication::native::has_native_login(&settings);
                if !repair {
                    settings.enabled = true;
                }
                if native {
                    settings.directory.clear();
                    self.catalog.validate_account(&mut settings)?;
                } else {
                    self.catalog.validate(&mut settings)?;
                }
                if self.catalog.method(&settings)?.kind != fiote::adapters::AuthKind::Browser {
                    return Err("This provider does not advertise browser login.".into());
                }
                if !self.is_fiote(&record).await? {
                    self.prepare(&record).await?;
                }
                let mut login = self.login.lock().await;
                if let Some(pending) = login.as_ref()
                    && !store::records::exists(&self.engine.store.pool, &pending.record)
                        .await
                        .map_err(|error| error.to_string())?
                    && let Some(stale) = login.take()
                {
                    stale.task.abort();
                }
                if login.is_some() {
                    return Err(
                        "A browser login is already pending. Cancel it or finish it first.".into(),
                    );
                }
                let (url, task) = if fiote::communication::native::has_native_login(&settings) {
                    let original = settings.account.clone();
                    let previous = if !repair && settings.account.is_empty() {
                        None
                    } else {
                        self.credentials.key(&credentials::slot(&settings)).await?
                    };
                    let previous = previous
                        .filter(|key| fiote::communication::auth::Account::decode(key).is_ok());
                    let attempt = fiote::communication::native::login(
                        &mut settings,
                        &self.directory,
                        previous.as_ref(),
                    )
                    .await?;
                    if repair {
                        settings.account = original;
                    }
                    (attempt.url.clone(), tokio::spawn(attempt.finish()))
                } else {
                    let mut connection = self
                        .catalog
                        .driver(&settings.provider)
                        .ok_or("This provider has no browser login adapter.")?
                        .connect()
                        .await?;
                    let url = connection.login(&settings).await?;
                    (url, tokio::spawn(connection.finish_login()))
                };
                let attempt = nucleus::new_uid("login");
                *login = Some(Login {
                    repair,
                    record: record.clone(),
                    attempt: attempt.clone(),
                    url,
                    settings,
                    task,
                });
                drop(login);
                return match self.status(&record).await {
                    Ok(status) if status.login_attempt.as_ref() == Some(&attempt) => Ok(status),
                    Ok(_) => Err("This sign-in is no longer pending.".into()),
                    Err(error) => {
                        let mut login = self.login.lock().await;
                        if login
                            .as_ref()
                            .is_some_and(|pending| pending.attempt == attempt)
                            && let Some(stale) = login.take()
                        {
                            stale.task.abort();
                        }
                        Err(error)
                    }
                };
            }
            Request::BrowserPoll { record, attempt } => {
                let pending = {
                    let mut login = self.login.lock().await;
                    let current = login
                        .as_ref()
                        .filter(|pending| pending.matches(&record, attempt.as_deref()));
                    if attempt.is_some() && current.is_none() {
                        return Err("This sign-in is no longer pending.".into());
                    }
                    if current.is_some_and(|pending| pending.task.is_finished()) {
                        login.take()
                    } else {
                        None
                    }
                };
                if let Some(pending) = pending {
                    let key = pending.task.await.map_err(|_| "Browser login stopped.")??;
                    let settings = pending.settings;
                    if fiote::communication::native::has_native_login(&settings) {
                        saved = Some(
                            self.complete_native_login(&record, settings, key, pending.repair)
                                .await?,
                        );
                    } else {
                        let stored = self.configure(&record, settings, Some(key)).await?;
                        self.save_native_profile(&record, &stored.settings).await?;
                        saved = Some(self.read_back(&record, &stored));
                    }
                }
                record
            }
            Request::BrowserCancel { record, attempt } => {
                let mut pending = self.login.lock().await;
                if pending
                    .as_ref()
                    .is_some_and(|login| login.matches(&record, attempt.as_deref()))
                    && let Some(login) = pending.take()
                {
                    login.task.abort();
                } else if attempt.is_some() {
                    return Err("This sign-in is no longer pending.".into());
                }
                record
            }
            Request::Connections { record, request } => {
                return self.connection_request(&record, request).await;
            }
            Request::Inspect { record } => record,
            Request::InspectDashboard { record } => return self.dashboard_status(&record).await,
            Request::InspectToolHistory { thread, message } => {
                let history = self.saved_tool_history(&thread, &message).await?;
                let author = store::records::get_extension(
                    &self.engine.store.pool,
                    &message,
                    "lince.message",
                )
                .await
                .map_err(|error| error.to_string())?
                .and_then(|metadata| metadata["author"].as_str().map(str::to_string));
                let record = match author {
                    Some(author) if self.is_fiote(&author).await? => author,
                    _ => self.thread_fiote(&thread).await?,
                };
                let mut status = self.status(&record).await?;
                status.tool_history = Some(history);
                return Ok(status);
            }
            Request::Configure {
                record,
                settings,
                api_key,
            } => {
                let stored = self.configure(&record, settings, api_key).await?;
                saved = Some(
                    match self.remember_connection_configuration(&record).await {
                        Ok(()) => self.read_back(&record, &stored),
                        Err(error) => format!(
                            "Not saved: this Fiote stored the new settings, but its selected connection kept the old ones. {error}"
                        ),
                    },
                );
                record
            }
            Request::Stop { thread } => {
                let stopped = self.stop_thread(&thread).await;
                stopped
                    .into_iter()
                    .next()
                    .ok_or("No turn is running in this thread.")?
            }
            Request::StopFiote { thread, fiote } => {
                if !self.stop_fiote(&thread, &fiote).await {
                    return Err("This Fiote is not replying in this thread.".into());
                }
                fiote
            }
            Request::AskAgain { thread, fiote } => {
                self.ask_again(&thread, &fiote).await?;
                fiote
            }
            Request::Picture { record, picture } => {
                self.set_picture(&record, picture).await?;
                let mut status = self.status(&record).await?;
                status.saved = Some("Saved".into());
                return Ok(status);
            }
            Request::StopChild { record, thread } => {
                if !self
                    .handoff_receipts(None, Some(&record))
                    .await?
                    .iter()
                    .any(|receipt| receipt.thread.as_deref() == Some(&thread))
                {
                    return Err(
                        "This child conversation was not delegated by the selected Fiote.".into(),
                    );
                }
                let running = self.running.lock().await;
                if !running.in_thread(&thread) {
                    return Err("No turn is running in this child conversation.".into());
                }
                let mut sent = false;
                for ((child, _), run) in running.iter() {
                    if *child == thread {
                        sent |= run.stop.send(true).is_ok();
                    }
                }
                if !sent {
                    return Err("The child conversation has already stopped.".into());
                }
                drop(running);
                self.waiting
                    .lock()
                    .await
                    .retain(|entry| entry.thread != thread);
                record
            }
        };
        let mut status = self.status(&record).await?;
        if inspect_library {
            status.context_settings = skills::Library::load(&self.directory, &record)
                .map(|library| library.status())
                .unwrap_or_else(|error| serde_json::json!({"error":error}));
        }
        status.assistant_directory = assistant_directory;
        if let Some(saved) = saved {
            status.saved = Some(self.applies(&record, saved).await);
            status.accounts = self.accounts().await?;
        }
        if let Some(thread) = inspected {
            status.project = self.project(&record, &thread)?;
            if let Some(project) = &status.project {
                status.project_scope =
                    self.folder_grants
                        .scope(&record, Some(&thread), &project.directory);
            }
            self.thread_requests(&thread, &mut status).await;
            let (recipients, choices, participants) = self.thread_people(&thread).await?;
            status.recipients = recipients;
            status.thread_choices = choices;
            status.participants = participants;
            self.inspect_session(&thread, &record, &mut status).await?;
            status.waiting = self.thread_waiting(&thread).await;
        }
        Ok(status)
    }

    async fn start_turn(
        &self,
        thread: &str,
        body: &str,
        content: &[nucleus::message::MessagePart],
    ) -> Result<Option<ActionOutcome>, String> {
        Box::pin(self.start_input_turn(thread, body, content, None, None)).await
    }

    async fn start_input_turn(
        &self,
        thread: &str,
        body: &str,
        content: &[nucleus::message::MessagePart],
        forwarded: Option<handoff::Forwarded>,
        pin_recipient: Option<&str>,
    ) -> Result<Option<ActionOutcome>, String> {
        if !nucleus::valid_uid(thread, "r") {
            return Err("Choose a valid thread identifier.".into());
        }
        nucleus::message::validate(content)?;
        if body.len() > 65_536 {
            return Err("Write a message of at most 64 KiB.".into());
        }
        let mut running = self.running.lock().await;
        let Some(predicate) = store::concepts::resolve(&self.engine.store.pool, "thread-of")
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let parents =
            store::assertions::objects_from_subject(&self.engine.store.pool, thread, &predicate)
                .await
                .map_err(|e| e.to_string())?;
        let task =
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-task")
                .await
                .map_err(|e| e.to_string())?;
        let laboratory =
            store::records::get_extension(&self.engine.store.pool, thread, laboratory::NAMESPACE)
                .await
                .map_err(|error| error.to_string())?;
        let routed = forwarded.is_none() && pin_recipient.is_none();
        if routed {
            self.person_wrote(thread).await;
        }
        let stored = if routed {
            self.stored_recipients(thread)?
        } else {
            None
        };
        let mentioned = if routed {
            self.mentioned_fiotes(body).await?
        } else {
            Vec::new()
        };
        let mut warnings = Vec::new();
        let mut failed: Vec<(String, String)> = Vec::new();
        let mut targets: Vec<Target> = Vec::new();
        let mut automatic = false;
        if let Some(recipients) = &stored {
            for recipient in recipients
                .iter()
                .filter(|recipient| recipient.mode == RecipientMode::Always)
            {
                if recipient.id == "automatic" {
                    automatic = true;
                    continue;
                }
                if !nucleus::valid_uid(&recipient.id, "r")
                    || targets
                        .iter()
                        .any(|target| target.record.uid == recipient.id)
                {
                    continue;
                }
                let Some(config) = self.load(&recipient.id)? else {
                    continue;
                };
                let Ok(record) = self.record(&recipient.id).await else {
                    continue;
                };
                if !config.settings.enabled
                    && laboratory
                        .as_ref()
                        .is_none_or(|policy| policy["record"] != record.uid)
                {
                    warnings.push(format!("{} is off and will not answer.", record.head));
                    continue;
                }
                targets.push(Target { record, config });
            }
        } else if mentioned.is_empty() {
            let tasked = task.as_ref().and_then(|task| task["fiote"].as_str());
            let named = match pin_recipient {
                Some(pinned) => Some(pinned.to_string()),
                None => self.named_fiote(thread).await?,
            };
            if let Some(named) = named
                && tasked.is_none_or(|fiote| fiote == named)
                && let Some(record) = parents.into_iter().find(|parent| parent.uid == named)
                && let Some(config) = self.load(&record.uid)?
                && (config.settings.enabled
                    || laboratory
                        .as_ref()
                        .is_some_and(|policy| policy["record"] == record.uid))
            {
                targets.push(Target { record, config });
            }
        }
        for (record, config) in mentioned {
            if !targets.iter().any(|target| target.record.uid == record.uid) {
                targets.push(Target { record, config });
            }
        }
        let mut nobody = false;
        if automatic && targets.is_empty() {
            match self.automatic_target().await? {
                Automatic::Picked(target) => targets.push(target),
                Automatic::Unable(picked, reason) => failed.push((picked, reason)),
                Automatic::Nobody(reason) => {
                    nobody = true;
                    warnings.push(format!("Nobody answered this message: {reason}"));
                }
            }
        }
        if targets.is_empty() && failed.is_empty() && !nobody && warnings.is_empty() {
            return Ok(None);
        }
        if self.record(thread).await?.kind != RecordKind::Thread.as_str() {
            return Err("Choose a thread for this conversation.".into());
        }
        if body.trim_start().starts_with("/login") {
            return Err(
                "Use the local /login picker; credentials must never be sent as messages.".into(),
            );
        }
        if (body.trim().is_empty() && content.is_empty()) || body.len() > 65_536 {
            return Err("Write a message of at most 64 KiB.".into());
        }
        if !routed {
            let target = targets.remove(0);
            if running.contains_key(&(thread.to_string(), target.record.uid.clone())) {
                return Err(
                    "Fiote is already working in this thread. Wait for its reply or press Stop."
                        .into(),
                );
            }
            if running.len() >= 8 {
                return Err("Eight Fiote threads are already running.".into());
            }
            return Box::pin(self.start_run(
                &mut running,
                target,
                thread,
                body,
                content,
                forwarded,
                Input::Create,
            ))
            .await
            .map(Some);
        }
        let addressed: Vec<String> = targets
            .iter()
            .map(|target| target.record.uid.clone())
            .collect();
        let single = targets.len() == 1 && failed.is_empty();
        let mut outcome: Option<ActionOutcome> = None;
        let mut later = Vec::new();
        for target in targets {
            let fiote = target.record.uid.clone();
            if running.contains_key(&(thread.to_string(), fiote.clone())) || running.len() >= 8 {
                later.push(fiote);
                continue;
            }
            let message = outcome.as_ref().and_then(|outcome| outcome.created.clone());
            let input = match &message {
                Some(message) => Input::Posted(vec![message.clone()]),
                None => Input::Create,
            };
            match Box::pin(self.start_run(
                &mut running,
                target,
                thread,
                body,
                content,
                None,
                input,
            ))
            .await
            {
                Ok(started) if message.is_none() => outcome = Some(started),
                Ok(mut started) => {
                    if let Some(outcome) = outcome.as_mut() {
                        outcome.warnings.append(&mut started.warnings);
                    }
                }
                Err(error) if single => return Err(error),
                Err(error) => failed.push((fiote, error)),
            }
        }
        let mut outcome = match outcome {
            Some(outcome) => outcome,
            None => self
                .engine
                .act(
                    Action::CreateMessage {
                        content: content.to_vec(),
                        thread: thread.into(),
                        body: body.into(),
                        author: None,
                        state: MessageState::Finished,
                        parent: None,
                        references: Vec::new(),
                    },
                    None,
                )
                .await
                .map_err(|error| error.to_string())?,
        };
        outcome.warnings.append(&mut warnings);
        let message = outcome.created.clone();
        if let Some(message) = &message {
            for fiote in later {
                self.wait_for(thread, &fiote, vec![message.clone()]).await;
            }
            if let Err(error) = self.remember_addressed(message, &addressed) {
                tracing::warn!(%error, "Could not keep who a message addressed");
            }
        }
        for (fiote, error) in failed {
            self.failed_reply(thread, &fiote, message.as_ref(), &error)
                .await;
            outcome.warnings.push(error);
        }
        Ok(Some(outcome))
    }

    async fn start_run(
        &self,
        running: &mut Runs,
        target: Target,
        thread: &str,
        body: &str,
        content: &[nucleus::message::MessagePart],
        forwarded: Option<handoff::Forwarded>,
        input: Input,
    ) -> Result<ActionOutcome, String> {
        let Target { record, mut config } = target;
        let task =
            store::records::get_extension(&self.engine.store.pool, thread, "lince.fiote-task")
                .await
                .map_err(|e| e.to_string())?;
        let laboratory =
            store::records::get_extension(&self.engine.store.pool, thread, laboratory::NAMESPACE)
                .await
                .map_err(|error| error.to_string())?;
        let chat_only = if let Some(policy) = &laboratory {
            if policy["record"] != record.uid {
                return Err("Laboratory thread belongs to another Fiote.".into());
            }
            config.settings = serde_json::from_value(policy["settings"].clone())
                .map_err(|_| "Invalid Laboratory connection settings.")?;
            config.agent = None;
            self.catalog.validate(&mut config.settings)?;
            false
        } else {
            self.apply_thread_choice(thread, &record.uid, &mut config)
                .await?
        };
        if self.record(&config.author).await?.kind != RecordKind::Person.as_str() {
            return Err("Fiote's author must be a Person or Agent Record.".into());
        }
        if let Some(agent) = config.agent {
            return Box::pin(self.start_agent_turn(
                record,
                config.author,
                agent,
                config.settings.context_budget_bytes,
                thread,
                body,
                content,
                forwarded,
                input,
                running,
            ))
            .await;
        }
        let posted = match &input {
            Input::Create => Vec::new(),
            Input::Posted(messages) => messages.clone(),
        };
        let mut messages = self
            .history_excluding(thread, &config.author, &posted)
            .await?;
        messages.push(if content.is_empty() {
            Message::User(body.into())
        } else {
            Message::RichUser {
                text: body.into(),
                content: content.to_vec(),
            }
        });
        let in_thread = laboratory.is_none();
        let with_tools = in_thread && !chat_only;
        let project = if with_tools {
            self.turn_project(&record.uid, thread).await?
        } else {
            None
        };
        let system = self.session_instructions(&record.uid, thread).await?;
        let mut tools = Registry::default();
        let mut model_tools = Registry::default();
        let native = transport::Session::local(
            self.engine.clone(),
            Arc::new(transport::LaneHub::new()),
            format!("fiote-{thread}-{}", record.uid),
        )
        .into_native_tools(transport::native::Context {
            agent: config.author.clone(),
            record: record.uid.clone(),
            thread: thread.into(),
        })
        .with_instructions(system.clone());
        let native = native.with_fiote_service(Arc::new(self.clone()));
        native.register(&mut tools);
        if with_tools {
            let (registry, library, scope) = self.thread_tools(
                &native,
                project.as_ref(),
                (forwarded.is_none() && task.is_none()).then_some(record.head.as_str()),
            )?;
            model_tools = registry;
            model_tools.startup = self
                .startup_context(
                    thread,
                    project.as_ref(),
                    &library,
                    project.as_ref().map(|_| scope),
                )
                .await?;
        }
        let context_path = self.context_preview(thread, &record.uid)?;
        self.apply_model_budget(&mut config.settings).await;
        let driver = self.catalog.driver(&config.settings.provider).cloned();
        let key = if self.catalog.method(&config.settings)?.kind == fiote::adapters::AuthKind::None
        {
            Secret::default()
        } else {
            self.credentials
                .key(&credentials::slot(&config.settings))
                .await?
                .ok_or("Sign in to this Fiote's account before it can answer.")?
        };
        let adapter = driver.map(|driver| {
            Arc::new(fiote::driver::DriverProvider::new(
                driver,
                config.settings.clone(),
                key.clone(),
            ))
        });
        let provider: Arc<dyn Provider> = match (&self.provider, &adapter) {
            (Some(provider), _) => provider.clone(),
            (_, Some(provider)) => provider.clone(),
            _ => {
                let slot = credentials::slot(&config.settings);
                let lock = self
                    .refresh_locks
                    .lock()
                    .await
                    .entry(slot.clone())
                    .or_default()
                    .clone();
                fiote::communication::native::provider(
                    &config.settings,
                    &key,
                    Some(Arc::new(credentials::Credential {
                        store: self.credentials.clone(),
                        slot,
                    })),
                    Some(lock),
                )?
            }
        };
        let original_messages = messages.clone();
        let messages = self.summarized_history(
            thread,
            &record.uid,
            &messages,
            provider.replay_provider(),
        )?;
        for message in &messages {
            if let Message::RichUser { content, .. } | Message::RichAssistant { content, .. } =
                message
            {
                provider.validate_content(content)?;
            }
        }
        let forecast = self.engine.defer_projection();
        let mut outcome = match input {
            Input::Create => self
                .engine
                .act(
                    Action::CreateMessage {
                        content: forwarded
                            .as_ref()
                            .map(|source| source.content(content))
                            .unwrap_or_else(|| content.to_vec()),
                        thread: thread.into(),
                        body: body.into(),
                        author: forwarded.as_ref().map(|source| source.author.clone()),
                        state: MessageState::Finished,
                        parent: None,
                        references: Vec::new(),
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?,
            Input::Posted(_) => ActionOutcome {
                created: posted.last().cloned(),
                ..Default::default()
            },
        };
        let reply = self
            .engine
            .act(
                Action::CreateMessage {
                    content: Vec::new(),
                    thread: thread.into(),
                    body: String::new(),
                    author: Some(config.author.clone()),
                    state: MessageState::Writing,
                    parent: outcome.created.clone(),
                    references: Vec::new(),
                },
                None,
            )
            .await;
        let reply = match reply {
            Ok(reply) => match reply.created {
                Some(uid) => uid,
                None => {
                    outcome
                        .warnings
                        .push("Message saved, but Fiote's reply could not be created.".into());
                    return Ok(outcome);
                }
            },
            Err(error) => {
                outcome
                    .warnings
                    .push(format!("Message saved, but Fiote could not start: {error}"));
                return Ok(outcome);
            }
        };
        let pending = self.run_path("turn", thread, &record.uid);
        if let Err(error) = save(
            &pending,
            &Pending {
                root: None,
                message: reply.clone(),
            },
        ) {
            let body =
                format!("Fiote could not start because its session could not be saved: {error}");
            outcome.warnings.push(body.clone());
            if let Err(error) = self
                .engine
                .act(
                    Action::ReviseMessage {
                        message: reply,
                        body,
                        state: MessageState::Interrupted,
                    },
                    None,
                )
                .await
            {
                tracing::error!(%error, "Could not save Fiote's startup failure");
            }
            return Ok(outcome);
        }
        let source_message = outcome.created.clone();
        let journal_path = history::path(&self.directory, &reply);
        if let Err(error) = save(
            &journal_path,
            &history::Journal {
                source: source_message.clone(),
                ..Default::default()
            },
        ) {
            let body = format!("Fiote could not start its native journal: {error}");
            outcome.warnings.push(body.clone());
            self.engine
                .act(
                    Action::ReviseMessage {
                        message: reply,
                        body,
                        state: MessageState::Interrupted,
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            return Ok(outcome);
        }
        let summary_path = self.run_path("summary", thread, &record.uid);
        let usage_path = usage::path(&self.directory, thread, &record.uid);
        let (stop, receiver) = watch::channel(false);
        let this_run = stop.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let run = (thread.to_string(), record.uid.clone());
        self.run_starting(running, thread, &mut outcome).await;
        running.insert(
            run.clone(),
            Running {
                shutdown: shutdown.clone(),
                record: record.uid,
                stop,
            },
        );
        self.changes.bump();
        let host = self.clone();
        let thread = thread.to_string();
        let credentials = self.credentials.clone();
        let slot = credentials::slot(&config.settings);
        let attached = native.attach_message(&reply).await;
        let timeline_engine = self.engine.clone();
        native.set_source_message(outcome.created.as_deref());
        tokio::spawn(async move {
            let _forecast = forecast;
            let output = output::Output {
                journal_path: Some(journal_path),
                summary_path: Some(summary_path),
                original_messages,
                context_path: Some(context_path),
                source_message,
                usage_path: Some(usage_path),
                live: Some(host.streams.writer(&thread, &reply, &run.1)),
                meter: Some(host.meter(&slot)),
                writer: &native,
                message: &reply,
                text: Default::default(),
                timeline: in_thread.then(|| timeline::Timeline {
                    root: reply.clone(),
                    engine: timeline_engine,
                    tools: &tools,
                    author: config.author,
                    thread: thread.clone(),
                    pending: pending.clone(),
                    state: Mutex::new(timeline::State {
                        message: reply.clone(),
                        ..Default::default()
                    }),
                }),
            };
            let model_tools = &model_tools;
            let result = match attached {
                Ok(()) if output.timeline.is_some() => {
                    fiote::runtime::run_in_thread(
                        provider.as_ref(),
                        &system,
                        messages,
                        model_tools,
                        receiver,
                        &output,
                    )
                    .await
                }
                Ok(()) => {
                    fiote::runtime::run_streamed(
                        provider.as_ref(),
                        &system,
                        messages,
                        model_tools,
                        receiver,
                        &output,
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            let refreshed = if let Some(adapter) = adapter {
                credentials
                    .refreshed(slot, adapter.credential().await, key)
                    .await
            } else {
                Ok(())
            };
            let (mut body, state) = match result {
                Ok(body) => (body, MessageState::Finished),
                Err(error) => {
                    let partial = output.text.lock().await.clone();
                    let ending = if shutdown.load(Ordering::Acquire) && error.starts_with("Stopped by you.") {
                        "Reply interrupted when the Cell stopped.".to_owned()
                    } else if output.timeline.is_some()
                        && *this_run.borrow()
                        && error.starts_with("Stopped by you.")
                    {
                        "Stopped by you.".to_owned()
                    } else {
                        format!("Fiote stopped: {error}")
                    };
                    let ending = if let Some(summary) = output.saved_sketch() {
                        format!("Canvas changes were saved. {summary}\n\n{ending}")
                    } else {
                        ending
                    };
                    (
                        if partial.is_empty() {
                            ending
                        } else {
                            format!("{partial}\n\n{ending}")
                        },
                        MessageState::Interrupted,
                    )
                }
            };
            if let Err(error) = refreshed {
                body.push_str(&format!("\n\nLogin could not be saved: {error}"));
            }
            let saved = match output.finish(&body, state).await {
                Ok(_) => true,
                Err(error) => {
                    tracing::error!(%error, "Could not save Fiote's reply");
                    false
                }
            };
            let last = match &output.timeline {
                Some(timeline) => timeline.state.lock().await.message.clone(),
                None => reply.clone(),
            };
            native.close().await;
            host.run_ended(&run, &this_run, saved).await;
            if saved && state == MessageState::Finished {
                host.talk_after(&thread, &run.1, &last, &body).await;
            }
        });
        Ok(outcome)
    }
}
