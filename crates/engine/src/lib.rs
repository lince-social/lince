// non-lean-yet
// Scope: mod sand_packages, mod fiote_activation, mod fiote_config, mod transfer_discard.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 425, 434, 449,
//   450, 451, 478.
// - [Clippy: clippy::allow_attributes] Use a reasoned expect when the diagnostic reliably fires.
//   Sites 23.
// - [review: §5 Errors] Check discarded error causes and preserve useful context. Sites 408, 421.
// - [Clippy probe: clippy::expect_used] Check the stated invariant and handle reachable failures.
//   Sites 212, 218.
// - [Clippy probe: clippy::map_err_ignore] Preserve relevant causes and context at the boundary.
//   Sites 408, 421.
// - [Clippy probe: clippy::missing_errors_doc] State the observable failure cases for exported
//   functions. Sites 224, 317, 321, 360, 401, 433, 482, 494.
// - [Clippy probe: clippy::missing_panics_doc] State the panic conditions for exported functions.
//   Sites 211, 215.
// - [rustc probe: missing_debug_implementations] type does not implement `std::fmt::Debug`;
//   consider adding `#[derive(Debug)]` or a manual implementation. Sites 145.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   1, 2, 4, 8, 9, 10, 11, 12, 13, 15, 16, 17, 18, 19, 20, 21, 22, 24, 25, 26, 27, 28, 29, 31, 32,
//   33, 34, 35, 36, 37, 38, 39, 40, 41, 43, 44, 45, 46, 48, 50, 58, 59, 60, 61, 62, 63, 64, 65, 66,
//   67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 81, 82, 83, 84, 85, 86, 87, 90, 91, 92, 93, 94, 95,
//   96, 97, 98, 99, 100, 102, 103, 105, 108, 111, 112, 113, 114, 115, 116, 145, 148, 149, 150, 151,
//   152, 163, 165, 167, 168, 211, 215, 224, 317, 321, 325, 329, 333, 337, 342, 346, 350, 355, 360,
//   392, 397, 401, 433, 482, 494, 510, 521.

#![recursion_limit = "256"]
pub mod sand_packages;

pub mod fiote_activation;
mod fiote_config;
mod transfer_discard;

pub mod access;
pub mod action_intent;
pub mod actions;
pub mod ailuros;
pub mod append;
pub mod area_transition;
mod audience;
pub mod blob_sync;
pub mod body_links;
pub mod calls;
pub mod canvas;
pub mod checkpoint;
pub mod collab;
pub mod collab_guard;
pub mod commands;
#[allow(dead_code, reason = "Retain communication types used by optional paths")]
pub mod communication;
pub mod component_presentation;
pub mod custom_component;
pub mod directory;
pub mod demeter;
pub mod optimization;
pub use nucleus::performance;
pub mod edit_journal;
pub mod effects;
pub mod enrolment;
pub mod error;
pub mod expiry;
pub mod fetch;
pub mod file_grants;
pub mod file_sync;
pub mod groups;
pub mod identity;
pub mod imagination;
pub mod instinct;
pub mod instinct_import;
pub mod karma_control;
mod karma_editor;
pub mod karma_execution;
pub mod karma_habits;
pub mod karma_history;
pub mod karma_preview;
mod karma_read_access;
pub mod karma_runtime;
mod karma_schedules;
pub mod karma_timezone;
mod karma_transfer_actions;
mod karma_transfer_commands;
mod karma_transfer_effects;
mod karma_transfer_evidence;
mod karma_transfer_inspection;
mod karma_transfer_stages;
mod karma_transfers;
pub mod knowledge;
pub mod sources;
pub mod lingua_file;
pub mod location;
pub mod login;
pub mod mailbox;
pub mod operation_origin;
pub mod pairing;
pub mod peer_sync;
pub mod peers;
pub mod plugins;
pub mod presence;
pub mod private_admin_catalog;
pub mod private_auth;
pub mod private_files;
pub mod private_json;
pub mod private_password;
pub mod private_requests;
pub mod private_work;
pub mod projection;
mod query_changes;
pub use query_changes::{GeneralQueryChanges, QueryChanges};
mod read_cursor;
pub mod read_filter;
pub mod rebuild;
pub mod record_change;
pub mod record_creation;
pub mod record_edit;
pub mod record_extensions;
pub mod record_moves;
mod record_policy;
mod role_management;
pub mod roster;
pub mod rule_runtime;
pub mod saved_location;
pub mod seal;
pub mod senses;
pub mod share;
pub mod signal_endpoints;
pub mod signal_streams;
pub mod social;
pub mod sync;
pub mod sync_service;
mod tagged_record;
pub mod threads;
pub mod transfer;
mod transfer_counterparty;
pub mod transfer_delivery;
mod transfer_evidence;
mod transfer_needs;
pub mod transfer_receipts;
mod transfer_replication;
mod transport;
pub mod trust;
pub mod trust_analysis;
pub mod visibility;
pub mod vocabulary;
pub mod wire;
pub mod workspace_sync;

use chrono::{DateTime, Utc};

const READ_MODEL_AUDIT_HOURS: i64 = 6;

const ROSTER_GRACE_DAYS: i64 = 7;

pub(crate) fn as_one_firing<F>(work: F) -> impl std::future::Future<Output = F::Output>
where
    F: std::future::Future,
{
    INSIDE_REACTION.scope((), work)
}

pub(crate) fn already_firing() -> bool {
    INSIDE_REACTION.try_with(|()| ()).is_ok()
}

tokio::task_local! {
    static INSIDE_REACTION: ();
}
use nucleus::{Cause, Fact, NewFact};
use std::sync::RwLock;
use store::Store;
use tokio::sync::{Mutex, broadcast, watch};

pub use error::EngineError;

pub struct Engine {
    pub(crate) meal_runtime: optimization::Runtime,
    pub(crate) knowledge: knowledge::Runtime,
    pub signal_streams: signal_streams::Runtime,
    pub projection: projection::Controller,
    pub store: Store,
    pub blobs: tokio::sync::OnceCell<blob_sync::BlobSync>,
    pub passwords: private_password::PasswordWork,
    access_gate: tokio::sync::RwLock<()>,
    fiote_config_lock: Mutex<()>,
    thread_creation_lock: Mutex<()>,
    mailbox_delivery_lock: Mutex<()>,
    evidence_serving_slots: tokio::sync::Semaphore,
    record_edit_work: record_edit::Work,
    pub(crate) trust_remote: trust_analysis::remote::Runtime,
    pub(crate) evidence_custody: trust_analysis::custody::Runtime,
    calls: Mutex<calls::Calls>,
    login_attempts: tokio::sync::Mutex<login::LoginAttempts>,
    pub sync_service: sync_service::SyncService,
    pub(crate) karma_runtime_failure: std::sync::Mutex<Option<karma_runtime::RuntimeFailure>>,
    pub plugins: tokio::sync::OnceCell<std::sync::Arc<::plugins::Host>>,
    pub(crate) plugin_work: tokio::sync::Mutex<()>,
    pub presence: presence::Presence,
    pub workspace_presence: workspace_sync::Presence,
    bus: broadcast::Sender<Fact>,
    component_presentations: broadcast::Sender<nucleus::component::Presentation>,
    canvas: canvas::Broker,
    fiote_availability: std::sync::RwLock<std::collections::HashMap<String, bool>>,
    query_changed: watch::Sender<QueryChanges>,
    pub(crate) signer: Mutex<Option<trust::Signer>>,
    pub(crate) social_network: std::sync::Mutex<Option<std::sync::Weak<dyn social::Network>>>,
    pub(crate) location: location::Runtime,
    pub(crate) social_deployment: std::sync::Mutex<Option<nucleus::social::ServiceSettings>>,
    pub(crate) social_workers:
        std::sync::Mutex<std::collections::BTreeMap<&'static str, social::WorkerStatus>>,
    pub(crate) social_memory_wallet_key: std::sync::Mutex<Option<[u8; 32]>>,
    pub(crate) organ_signer: Mutex<Option<trust::Signer>>,
    karma_deadline_changed: watch::Sender<u64>,
    notifications_changed: watch::Sender<u64>,
    config_changed: watch::Sender<u64>,
    karma_runtime_config: RwLock<Option<karma_runtime::KarmaDeadlineDirectorConfig>>,
    karma_preview_runner: RwLock<Option<std::sync::Arc<dyn karma_preview::Runner>>>,
    pub(crate) rule_index: Mutex<Option<(u64, std::sync::Arc<rule_runtime::RuleIndex>)>>,
    pub(crate) rule_execution: Mutex<()>,
    pub(crate) transfer_need_execution: Mutex<()>,
    pub(crate) roster_execution: Mutex<()>,
    pub(crate) command_authoring: Mutex<()>,
    pub(crate) command_capacity: tokio::sync::Semaphore,
    pub(crate) command_responses: RwLock<Option<Vec<nucleus::command::CommandResponse>>>,
    pub(crate) command_directory: std::sync::Mutex<Option<std::path::PathBuf>>,
    pub(crate) effects_changed: watch::Sender<u64>,
    pub(crate) effect_execution: Mutex<()>,
    pub(crate) collab_docs: std::sync::Mutex<collab::DocRegistry>,
    pub(crate) edit_journal: std::sync::OnceLock<edit_journal::EditJournal>,
    pub(crate) root_key_path: std::sync::Mutex<Option<std::path::PathBuf>>,
    pub(crate) sealing_keyring_path: std::sync::Mutex<Option<std::path::PathBuf>>,
    pub(crate) nearby: std::sync::Mutex<Option<wire::Nearby>>,
    pub(crate) file_sync_pass_lock: tokio::sync::Mutex<()>,
    pub(crate) file_sync_conflicts:
        std::sync::Mutex<std::collections::HashMap<String, Vec<file_sync::FileConflict>>>,
    pub(crate) compaction_checked_seq: std::sync::atomic::AtomicI64,
    pub(crate) import_lock: tokio::sync::Mutex<()>,
    pub(crate) directory: tokio::sync::OnceCell<directory::Directory>,
    pub(crate) joining: std::sync::atomic::AtomicBool,
    pub(crate) enroller: std::sync::Mutex<Option<std::sync::Weak<dyn enrolment::CellTransport>>>,
    pub(crate) stale_siblings: std::sync::Mutex<Vec<wire::StaleSibling>>,
    /// The files the interface may reach (`05u` #40): Lince's `files/` and the grants the Stage
    /// mints. A cheap handle the Program may clone for the Stage.
    pub file_grants: file_grants::FileGrants,
}

impl Engine {
    pub fn attach_nearby(&self, nearby: wire::Nearby) {
        *self.nearby.lock().expect("nearby handle") = Some(nearby);
    }

    pub fn nearby_peers(&self) -> Vec<wire::NearbyPeer> {
        self.nearby
            .lock()
            .expect("nearby handle")
            .as_ref()
            .map(|nearby| nearby.current())
            .unwrap_or_default()
    }

    pub async fn new(store: Store) -> Result<Engine, EngineError> {
        let store = store.with_execution_identity(projection::execution_identity());
        let mut custody_cleanup = store.pool.begin().await?;
        store::evidence_forwarding::interrupted_on(
            &mut custody_cleanup,
            nucleus::execution::now().timestamp(),
        )
        .await?;
        store::evidence_custody::cleanup_on(
            &mut custody_cleanup,
            nucleus::execution::now().timestamp(),
        )
        .await?;
        custody_cleanup.commit().await?;
        if let Some(max) = store::sync_ops::max_hlc(&store.pool).await? {
            nucleus::hlc::observe(max);
        }
        let (bus, _) = broadcast::channel(1024);
        let (component_presentations, _) = broadcast::channel(64);
        let (query_changed, _) = watch::channel(QueryChanges::default());
        let (karma_deadline_changed, _) = watch::channel(0);
        let (notifications_changed, _) = watch::channel(0);
        let (config_changed, _) = watch::channel(0);
        let (effects_changed, _) = watch::channel(0);
        let sync_service = sync_service::SyncService::new(
            store::sync_activity::retention(&store.pool).await?.enabled,
        );
        let engine = Engine {
            knowledge: knowledge::Runtime::default(),
            signal_streams: Default::default(),
            projection: projection::Controller::default(),
            store,
            blobs: tokio::sync::OnceCell::new(),
            passwords: private_password::PasswordWork::new(2)
                .map_err(|error| EngineError::Consequence(error.to_string()))?,
            fiote_config_lock: Mutex::new(()),
            thread_creation_lock: Mutex::new(()),
            mailbox_delivery_lock: Mutex::new(()),
            evidence_serving_slots: tokio::sync::Semaphore::new(4),
            record_edit_work: record_edit::Work::default(),
            trust_remote: trust_analysis::remote::Runtime::default(),
            evidence_custody: Default::default(),
            calls: Mutex::new(calls::Calls::default()),
            access_gate: tokio::sync::RwLock::new(()),
            login_attempts: tokio::sync::Mutex::new(login::LoginAttempts::default()),
            sync_service,
            karma_runtime_failure: std::sync::Mutex::new(None),
            plugins: tokio::sync::OnceCell::new(),
            plugin_work: tokio::sync::Mutex::new(()),
            presence: presence::Presence::default(),
            workspace_presence: Default::default(),
            bus,
            component_presentations,
            canvas: Default::default(),
            fiote_availability: Default::default(),
            meal_runtime: Default::default(),
            query_changed,
            signer: Mutex::new(None),
            social_network: std::sync::Mutex::new(None),
            location: Default::default(),
            social_deployment: std::sync::Mutex::new(None),
            social_workers: Default::default(),
            social_memory_wallet_key: std::sync::Mutex::new(None),
            organ_signer: Mutex::new(None),
            karma_deadline_changed,
            notifications_changed,
            config_changed,
            karma_runtime_config: RwLock::new(None),
            karma_preview_runner: RwLock::new(None),
            rule_index: Mutex::new(None),
            rule_execution: Mutex::new(()),
            transfer_need_execution: Mutex::new(()),
            roster_execution: Mutex::new(()),
            command_authoring: Mutex::new(()),
            command_capacity: tokio::sync::Semaphore::new(8),
            command_responses: RwLock::new(None),
            command_directory: std::sync::Mutex::new(None),
            effects_changed,
            effect_execution: Mutex::new(()),
            collab_docs: std::sync::Mutex::new(collab::DocRegistry::default()),
            edit_journal: std::sync::OnceLock::new(),
            root_key_path: std::sync::Mutex::new(None),
            sealing_keyring_path: std::sync::Mutex::new(None),
            nearby: std::sync::Mutex::new(None),
            file_sync_pass_lock: Default::default(),
            file_sync_conflicts: std::sync::Mutex::new(std::collections::HashMap::new()),
            compaction_checked_seq: Default::default(),
            import_lock: tokio::sync::Mutex::new(()),
            directory: tokio::sync::OnceCell::new(),
            joining: std::sync::atomic::AtomicBool::new(false),
            enroller: std::sync::Mutex::new(None),
            stale_siblings: std::sync::Mutex::new(Vec::new()),
            file_grants: file_grants::FileGrants::default(),
        };
        Ok(engine)
    }

    pub async fn open_memory() -> Result<Engine, EngineError> {
        Self::new(Store::open_memory().await?).await
    }

    pub async fn open(url: &str) -> Result<Engine, EngineError> {
        Self::new(Store::open(url).await?).await
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Fact> {
        self.bus.subscribe()
    }

    pub fn watch_query_changes(&self) -> watch::Receiver<QueryChanges> {
        self.query_changed.subscribe()
    }

    pub fn watch_general_query_changes(&self) -> GeneralQueryChanges {
        GeneralQueryChanges::new(self.watch_query_changes())
    }

    pub fn notify_query_changed(&self) {
        self.query_changed
            .send_modify(|revision| revision.general = revision.general.wrapping_add(1));
    }

    pub fn watch_notifications(&self) -> watch::Receiver<u64> {
        self.notifications_changed.subscribe()
    }

    pub fn watch_config(&self) -> watch::Receiver<u64> {
        self.config_changed.subscribe()
    }

    pub fn notify_config_changed(&self) {
        self.config_changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub fn notify_notifications_changed(&self) {
        self.notifications_changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub async fn notifications(&self) -> Result<Vec<serde_json::Value>, EngineError> {
        let mut notifications: Vec<serde_json::Value> = store::invites::pending(&self.store.pool)
            .await?
            .into_iter()
            .map(|invite| {
                serde_json::json!({
                    "id": invite.record_uid,
                    "kind": "thread_invite",
                    "title": "Conversation request",
                    "body": format!(
                        "{} wants to start an individual synced conversation.",
                        invite.from_organ
                    ),
                    "recordId": invite.root,
                    "organId": invite.from_organ,
                })
            })
            .collect();
        for transfer in self.blob_transfers().await? {
            if transfer.direction == "incoming" && transfer.state == "offered" {
                notifications.push(serde_json::json!({
                    "id": transfer.id,
                    "kind": "blob_sync",
                    "title": "File copy request",
                    "body": format!("{} offered a fixed copy of {} bytes. Open Sync Castle to accept or decline.", transfer.label, transfer.manifest.bytes()),
                    "nodeId": transfer.peer,
                }));
            }
        }
        Ok(notifications)
    }

    pub fn notify_karma_deadline_change(&self) {
        self.karma_deadline_changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub fn subscribe_karma_deadline_changes(&self) -> watch::Receiver<u64> {
        self.karma_deadline_changed.subscribe()
    }

    pub fn install_karma_runtime_config(
        &self,
        config: karma_runtime::KarmaDeadlineDirectorConfig,
    ) -> Result<(), EngineError> {
        *self
            .karma_runtime_config
            .write()
            .map_err(|_| EngineError::Conflict {
                code: "karma_runtime_config_poisoned",
                message: "Karma runtime configuration lock is poisoned".to_string(),
            })? = Some(config);
        self.notify_karma_deadline_change();
        Ok(())
    }

    pub(crate) fn configured_karma_runtime(
        &self,
    ) -> Result<karma_runtime::KarmaDeadlineDirectorConfig, EngineError> {
        self.karma_runtime_config
            .read()
            .map_err(|_| EngineError::Conflict {
                code: "karma_runtime_config_poisoned",
                message: "Karma runtime configuration lock is poisoned".to_string(),
            })?
            .clone()
            .ok_or_else(|| EngineError::Conflict {
                code: "karma_runtime_unconfigured",
                message: "Karma Frequency activation requires an installed runtime configuration"
                    .to_string(),
            })
    }

    pub async fn append(&self, new: NewFact, now: DateTime<Utc>) -> Result<Vec<Fact>, EngineError> {
        let signer = self.signer.lock().await.clone();
        if let Some(fact) = append::append_one(&self.store, new, now, signer.as_ref()).await? {
            return self.observe_committed_fact(fact, now).await;
        }
        Ok(Vec::new())
    }

    pub(crate) async fn observe_committed_fact(
        &self,
        fact: Fact,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, EngineError> {
        let observing = performance::Span::new("record-observe-state-await");
        self.observe_fact_state(&fact, now).await?;
        drop(observing);
        let _ = self.bus.send(fact.clone());
        let changed = vec![fact.record_uid.clone()];
        let event_id = fact.uid.clone();
        let mut committed = vec![fact];
        let _reactions = performance::Span::new("record-reactions-await");
        committed.extend(Box::pin(self.react_to_event(changed, event_id, now)).await?);
        Ok(committed)
    }
    pub(crate) async fn observe_fact_state(
        &self,
        fact: &Fact,
        now: DateTime<Utc>,
    ) -> Result<(), EngineError> {
        if let Some(execution) = nucleus::execution::current()
            && let Some(control) = execution.control()
            && let Some(cell) = execution.cell()
        {
            if let Ok(occurrence) = rule_runtime::EFFECT_OCCURRENCE.try_with(Clone::clone) {
                control.link_effect(cell, &fact.uid, &occurrence);
            }
            if let Ok(original) = rule_runtime::RECEIVED_PARENT.try_with(Clone::clone) {
                control.link_received(cell, &fact.uid, &original);
            }
            self.check_control_quantities(cell, &control, &fact.record_uid, now)
                .await?;
        }
        Ok(())
    }
    pub(crate) fn publish_committed_fact(&self, fact: Fact) -> Vec<Fact> {
        let _ = self.bus.send(fact.clone());
        vec![fact]
    }

    pub async fn append_user(
        &self,
        record_uid: &str,
        delta: f64,
    ) -> Result<Vec<Fact>, EngineError> {
        self.append(
            NewFact::quantity_f64(record_uid, delta, Cause::user_edit()),
            nucleus::execution::now(),
        )
        .await
    }

    pub async fn heartbeat(&self, now: DateTime<Utc>) -> Result<Vec<Fact>, EngineError> {
        if self.sync_service.saves_history()
            && let Err(error) = store::sync_activity::prune(&self.store.pool, now.timestamp()).await
        {
            tracing::warn!(%error, "Could not expire sync history");
        }
        let mut facts = self.expire_promises(now).await?;
        facts.extend(self.expire_due_transfer_invitations(now).await?);
        facts.extend(self.expire_decisions(now).await?);
        self.senses_pass().await?;
        self.crossings_pass(now).await?;
        self.audit_read_model_if_due(now, chrono::Duration::hours(READ_MODEL_AUDIT_HOURS))
            .await?;
        Ok(facts)
    }

    pub fn run(self: std::sync::Arc<Self>, period_secs: u64) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(period_secs.max(1)));
            loop {
                interval.tick().await;
                let _ = self.heartbeat(nucleus::execution::now()).await;
            }
        })
    }
}
pub mod description_assets;
