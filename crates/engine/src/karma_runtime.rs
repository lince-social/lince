// non-lean-yet

use std::{
    collections::BTreeMap,
    future::Future,
    num::{NonZeroU32, NonZeroUsize},
    pin::Pin,
    sync::Arc,
    time::Duration,
};

use chrono::{TimeZone, Utc};
use nucleus::karma::{
    ArmedDeadline, CanonicalHash, DeadlineAdmission, DeadlineEntry, DeadlineIndex,
    DemandedDeadline, DispatcherResourceGrant, DurationMs, EvaluationLimits, HostTimerCapabilities,
    MAX_OCCURRENCE_BATCH_PAGE_TICKS, RationalRate, ScheduleCursorLifecycle, ScheduleDemandCapacity,
    ScheduleWorkloadUpperBounds, SchedulerCalibration, TimeZoneProvider, TimestampMs, TzdbRevision,
    plan_demanded_deadlines,
};
use tokio::sync::watch;

use crate::{Engine, EngineError};

const HOST_MAXIMUM_ARMED_ENTRIES: usize = 4_096;
const HOST_MAXIMUM_LANES: usize = 8;
const HOST_CLOCK_DISCONTINUITY_TOLERANCE_MS: i64 = 250;
const HOST_LEASE_DURATION_MS: i64 = 30_000;

fn host_nonzero(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("host runtime constants are non-zero")
}

pub type DeadlineSleep<'a> =
    Pin<Box<dyn Future<Output = Result<DeadlineClockWake, EngineError>> + Send + 'a>>;

pub struct SavedProteinInputs<'a> {
    pub store: &'a store::Store,
}

#[async_trait::async_trait]
impl store::karma::runs::ExternalInputResolver for SavedProteinInputs<'_> {
    async fn saved_protein(
        &self,
        view_uid: &str,
    ) -> Result<Option<nucleus::karma::LiteralValue>, store::StoreError> {
        let rows = match protein::execute_saved(self.store, view_uid, None).await {
            Ok(rows) => rows,
            Err(_) => return Ok(None),
        };
        Ok(scalar_boundary_value(&rows))
    }
}

#[async_trait::async_trait]
impl store::karma::runs::ExternalInputResolver for Engine {
    async fn saved_protein(
        &self,
        view_uid: &str,
    ) -> Result<Option<nucleus::karma::LiteralValue>, store::StoreError> {
        self.saved_protein_for(None, view_uid).await
    }

    async fn saved_protein_for(
        &self,
        actor: Option<&str>,
        view_uid: &str,
    ) -> Result<Option<nucleus::karma::LiteralValue>, store::StoreError> {
        let Ok(rows) = protein::execute_saved(&self.store, view_uid, actor).await else {
            return Ok(None);
        };
        Ok(scalar_boundary_value(&rows))
    }

    async fn permits_reads(&self, actor: Option<&str>, records: &[String]) -> bool {
        self.require_permission(actor, "record:read").await.is_ok()
            && self
                .refuse_unreadable_karma_inputs(actor, records)
                .await
                .is_ok()
    }
}

fn scalar_boundary_value(rows: &[serde_json::Value]) -> Option<nucleus::karma::LiteralValue> {
    let [row] = rows else {
        return None;
    };
    let value = match row {
        serde_json::Value::Object(fields) => {
            let mut numeric = fields.values().filter(|value| decimal_of(value).is_some());
            let only = numeric.next()?;
            if numeric.next().is_some() {
                return None;
            }
            only
        }
        other => other,
    };
    decimal_of(value).map(|value| nucleus::karma::LiteralValue::Decimal { value })
}

fn decimal_of(value: &serde_json::Value) -> Option<nucleus::DecimalValue> {
    match value {
        serde_json::Value::String(text) => nucleus::DecimalValue::parse_inferred(text).ok(),
        serde_json::Value::Number(number) => {
            nucleus::DecimalValue::parse_inferred(&number.to_string()).ok()
        }
        _ => None,
    }
}

pub trait DeadlineClock: Send + Sync {
    fn now(&self) -> Result<TimestampMs, EngineError>;
    fn sleep_until(&self, deadline: TimestampMs) -> DeadlineSleep<'_>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadlineClockWake {
    Reached {
        observed_at: TimestampMs,
    },
    ClockDiscontinuity {
        expected_at: TimestampMs,
        observed_at: TimestampMs,
    },
}

#[derive(Debug, Clone)]
pub struct TokioDeadlineClock {
    discontinuity_tolerance: DurationMs,
}

impl TokioDeadlineClock {
    pub fn new(discontinuity_tolerance: DurationMs) -> Result<Self, EngineError> {
        if discontinuity_tolerance.get() < 0 {
            return Err(EngineError::Conflict {
                code: "karma_clock_tolerance_invalid",
                message: "deadline clock discontinuity tolerance cannot be negative".to_string(),
            });
        }
        Ok(Self {
            discontinuity_tolerance,
        })
    }
}

impl DeadlineClock for TokioDeadlineClock {
    fn now(&self) -> Result<TimestampMs, EngineError> {
        system_timestamp()
    }

    fn sleep_until(&self, deadline: TimestampMs) -> DeadlineSleep<'_> {
        Box::pin(async move {
            let started_wall = self.now()?;
            let started_monotonic = tokio::time::Instant::now();
            let delay_ms = deadline
                .as_millis()
                .saturating_sub(started_wall.as_millis());
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms as u64)).await;
            }
            let observed_at = self.now()?;
            let elapsed_ms =
                i64::try_from(started_monotonic.elapsed().as_millis()).unwrap_or(i64::MAX);
            let expected_at = started_wall
                .checked_add(DurationMs::new(elapsed_ms))
                .ok_or_else(|| EngineError::Conflict {
                    code: "karma_clock_boundary",
                    message: "deadline clock monotonic projection overflowed".to_string(),
                })?;
            let drift = i128::from(observed_at.as_millis())
                .saturating_sub(i128::from(expected_at.as_millis()))
                .abs();
            if drift > i128::from(self.discontinuity_tolerance.get()) {
                Ok(DeadlineClockWake::ClockDiscontinuity {
                    expected_at,
                    observed_at,
                })
            } else {
                Ok(DeadlineClockWake::Reached { observed_at })
            }
        })
    }
}

#[derive(Clone)]
pub struct KarmaDeadlineDirectorConfig {
    pub host: HostTimerCapabilities,
    pub grant: DispatcherResourceGrant,
    pub workload: ScheduleWorkloadUpperBounds,
    pub calibration: SchedulerCalibration,
    pub demand_capacity: ScheduleDemandCapacity,
    pub clock: Arc<dyn DeadlineClock>,
    pub worker_id: String,
    pub lease_duration: DurationMs,
    pub calendar_catch_up_budget: NonZeroU32,
    pub occurrence_expansion: KarmaOccurrenceExpansionLimits,
    pub program_processing: KarmaProgramProcessingLimits,
    providers: BTreeMap<TzdbRevision, Arc<dyn TimeZoneProvider>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KarmaOccurrenceExpansionLimits {
    pub page_size: NonZeroU32,
    pub recovery_source_limit: NonZeroU32,
}

impl KarmaOccurrenceExpansionLimits {
    pub fn new(
        page_size: NonZeroU32,
        recovery_source_limit: NonZeroU32,
    ) -> Result<Self, EngineError> {
        if page_size.get() > MAX_OCCURRENCE_BATCH_PAGE_TICKS {
            return Err(EngineError::Conflict {
                code: "karma_occurrence_expansion_page_invalid",
                message: format!(
                    "Karma occurrence expansion page exceeds {MAX_OCCURRENCE_BATCH_PAGE_TICKS} items"
                ),
            });
        }
        Ok(Self {
            page_size,
            recovery_source_limit,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KarmaProgramProcessingLimits {
    pub evaluation: EvaluationLimits,
    pub member_page_size: NonZeroU32,
}

impl KarmaDeadlineDirectorConfig {
    pub fn projection_identity(&self) -> Result<nucleus::karma::CanonicalHash, EngineError> {
        nucleus::karma::canonical_hash("lince.projection.runtime.v1", &serde_json::json!({
            "host": self.host, "grant": self.grant, "workload": self.workload,
            "calibration": self.calibration, "capacity": self.demand_capacity,
            "lease": self.lease_duration, "catch_up": self.calendar_catch_up_budget,
            "expansion": [self.occurrence_expansion.page_size, self.occurrence_expansion.recovery_source_limit],
            "evaluation": format!("{:?}", self.program_processing),
            "timezones": self.providers.keys().collect::<Vec<_>>()
        })).map_err(|error| EngineError::Consequence(error.to_string()))
    }

    pub fn new(
        host: HostTimerCapabilities,
        grant: DispatcherResourceGrant,
        workload: ScheduleWorkloadUpperBounds,
        calibration: SchedulerCalibration,
        demand_capacity: ScheduleDemandCapacity,
        clock: Arc<dyn DeadlineClock>,
        worker_id: String,
        lease_duration: DurationMs,
        calendar_catch_up_budget: NonZeroU32,
        providers: impl IntoIterator<Item = Arc<dyn TimeZoneProvider>>,
    ) -> Result<Self, EngineError> {
        validate_runtime_identity(&worker_id, lease_duration)?;
        let mut by_revision = BTreeMap::new();
        for provider in providers {
            let revision = provider.revision().clone();
            if by_revision.insert(revision.clone(), provider).is_some() {
                return Err(EngineError::Conflict {
                    code: "karma_duplicate_calendar_provider",
                    message: format!(
                        "more than one calendar provider claims tzdb {} ({})",
                        revision.version.as_str(),
                        revision.digest.as_str()
                    ),
                });
            }
        }
        Ok(Self {
            host,
            grant,
            workload,
            calibration,
            demand_capacity,
            clock,
            worker_id,
            lease_duration,
            calendar_catch_up_budget,
            occurrence_expansion: KarmaOccurrenceExpansionLimits {
                page_size: NonZeroU32::new(MAX_OCCURRENCE_BATCH_PAGE_TICKS)
                    .expect("expansion page maximum is non-zero"),
                recovery_source_limit: NonZeroU32::new(16)
                    .expect("default recovery source limit is non-zero"),
            },
            program_processing: KarmaProgramProcessingLimits {
                evaluation: EvaluationLimits::default(),
                member_page_size: NonZeroU32::new(16)
                    .expect("default Program member page size is non-zero"),
            },
            providers: by_revision,
        })
    }

    pub fn for_host(worker_id: String) -> Result<Self, EngineError> {
        let unbounded = RationalRate::new(u64::MAX, 1).map_err(|error| EngineError::Conflict {
            code: "karma_demand_capacity_invalid",
            message: error.to_string(),
        })?;
        Self::new(
            HostTimerCapabilities::new(
                [
                    host_nonzero(1),
                    host_nonzero(10),
                    host_nonzero(100),
                    host_nonzero(1_000),
                ],
                NonZeroUsize::new(HOST_MAXIMUM_ARMED_ENTRIES)
                    .expect("host armed entry maximum is non-zero"),
            )
            .map_err(|error| EngineError::Conflict {
                code: "karma_host_timer_invalid",
                message: error.to_string(),
            })?,
            DispatcherResourceGrant::new(
                host_nonzero(10),
                NonZeroUsize::new(HOST_MAXIMUM_LANES).expect("host lane maximum is non-zero"),
                NonZeroUsize::new(HOST_MAXIMUM_ARMED_ENTRIES)
                    .expect("host armed entry maximum is non-zero"),
                true,
            ),
            ScheduleWorkloadUpperBounds::new(0, host_nonzero(1), 0, 256),
            SchedulerCalibration::new(host_nonzero(1_000)),
            ScheduleDemandCapacity {
                semantic_ticks_per_second: unbounded,
                timer_wakes_per_second: unbounded,
                scheduler_cpu_ns_per_second: unbounded,
                evaluator_fuel_per_second: unbounded,
                writes_per_second: unbounded,
                effects_per_second: unbounded,
                trace_bytes_per_second: unbounded,
            },
            Arc::new(TokioDeadlineClock::new(DurationMs::new(
                HOST_CLOCK_DISCONTINUITY_TOLERANCE_MS,
            ))?),
            worker_id,
            DurationMs::new(HOST_LEASE_DURATION_MS),
            host_nonzero(64),
            [
                crate::karma_timezone::utc_time_zone_provider()?,
                crate::karma_timezone::bundled_time_zone_provider()?,
            ],
        )
    }

    pub fn provider(&self, revision: &TzdbRevision) -> Option<&dyn TimeZoneProvider> {
        self.providers.get(revision).map(AsRef::as_ref)
    }

    pub fn provider_revisions(&self) -> impl Iterator<Item = &TzdbRevision> {
        self.providers.keys()
    }
}

impl Engine {
    pub async fn advance_karma_time(
        &self,
        now: chrono::DateTime<Utc>,
    ) -> Result<Vec<nucleus::Fact>, EngineError> {
        Ok(self.step_karma_time(now, 64).await?.facts)
    }

    pub async fn step_karma_time(
        &self,
        now: chrono::DateTime<Utc>,
        rounds: u32,
    ) -> Result<KarmaStep, EngineError> {
        if !self.karma_device_execution().await?.executing {
            return Ok(KarmaStep {
                facts: Vec::new(),
                processed: 0,
                next_at_ms: None,
            });
        }
        let mut config = match self.configured_karma_runtime() {
            Ok(config) => config,
            Err(EngineError::Conflict {
                code: "karma_runtime_unconfigured",
                ..
            }) => KarmaDeadlineDirectorConfig::for_host("manual-rule-clock".into())?,
            Err(error) => return Err(error),
        };
        let timestamp = TimestampMs::from_millis(now.timestamp_millis())
            .map_err(|error| EngineError::Consequence(error.to_string()))?;
        config.clock = Arc::new(SteppedDeadlineClock(timestamp));
        let mut directory = rebuild_directory(self, &config).await?;
        let mut processed = 0;
        for _ in 0..rounds.min(64) {
            if !self.karma_device_execution().await?.executing {
                return Ok(KarmaStep {
                    facts: Vec::new(),
                    processed,
                    next_at_ms: None,
                });
            }
            let due = directory.index.pop_due(timestamp);
            if due.due.is_empty() {
                break;
            }
            for armed in due.due {
                processed += 1;
                let revision = directory
                    .calendar_provider_by_activation
                    .get(armed.entry.activation_hash());
                match process_deadline(self, &config, armed.entry, revision, now).await? {
                    DeadlineProcess::Rearm(entry) => {
                        directory.index.upsert(ArmedDeadline {
                            entry,
                            lane_resolution_ms: armed.lane_resolution_ms,
                            degraded: armed.degraded,
                        });
                    }
                    DeadlineProcess::RetryAt(expiry) => {
                        directory.lease_recovery_at =
                            earliest(directory.lease_recovery_at, Some(expiry))
                    }
                    DeadlineProcess::Reload => directory = rebuild_directory(self, &config).await?,
                    DeadlineProcess::Disarmed => {}
                }
            }
        }
        if !self.karma_device_execution().await?.executing {
            return Ok(KarmaStep {
                facts: Vec::new(),
                processed,
                next_at_ms: None,
            });
        }
        if store::karma::expansions::has_pending_schedule_occurrences(&self.store.pool).await? {
            store::karma::expansions::expand_pending_schedule_occurrences(
                &self.store.pool,
                config.occurrence_expansion.recovery_source_limit,
                config.occurrence_expansion.page_size,
                now,
            )
            .await?;
        }
        if store::karma::runs::has_pending_occurrences(&self.store.pool).await? {
            store::karma::runs::process_next_occurrence(
                &self.store.pool,
                config.program_processing.evaluation,
                config.program_processing.member_page_size,
                now,
                Some(self),
            )
            .await?;
            self.effects_changed
                .send_modify(|revision| *revision = revision.wrapping_add(1));
        }
        let facts = self.process_rule_occurrences(now).await?;
        self.notify_query_changed();
        let pending = self.has_rule_occurrences().await?
            || store::karma::runs::has_pending_occurrences(&self.store.pool).await?
            || store::karma::expansions::has_pending_schedule_occurrences(&self.store.pool).await?;
        let next = if pending {
            Some(timestamp)
        } else {
            earliest(
                directory.index.next_host_wake(),
                directory.lease_recovery_at,
            )
        };
        Ok(KarmaStep {
            facts,
            processed,
            next_at_ms: next.map(|time| time.as_millis()),
        })
    }

    pub fn start_karma_deadline_director(
        self: Arc<Self>,
        config: KarmaDeadlineDirectorConfig,
    ) -> tokio::task::JoinHandle<Result<(), EngineError>> {
        let changed = self.karma_deadline_changed.subscribe();
        tokio::spawn(async move {
            let mut delay = std::time::Duration::from_millis(100);
            loop {
                let started = tokio::time::Instant::now();
                let result =
                    run_deadline_director(self.clone(), config.clone(), changed.clone()).await;
                match result {
                    Err(error) if error.is_retryable_store_error() => {
                        self.set_karma_runtime_failure(Some(RuntimeFailure {
                            retrying: true,
                            message: error.to_string(),
                        }));
                        tracing::warn!(%error, "Karma will retry after temporary database contention");
                        if started.elapsed() >= std::time::Duration::from_secs(60) {
                            delay = std::time::Duration::from_millis(100);
                        }
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(std::time::Duration::from_secs(5));
                    }
                    result => {
                        self.set_karma_runtime_failure(result.as_ref().err().map(|error| {
                            RuntimeFailure {
                                retrying: false,
                                message: error.to_string(),
                            }
                        }));
                        return result;
                    }
                }
            }
        })
    }

    fn set_karma_runtime_failure(&self, failure: Option<RuntimeFailure>) {
        let mut current = self
            .karma_runtime_failure
            .lock()
            .expect("Karma runtime failure lock poisoned");
        if *current != failure {
            *current = failure;
            drop(current);
            self.notify_query_changed();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RuntimeFailure {
    pub retrying: bool,
    pub message: String,
}

pub struct KarmaStep {
    pub facts: Vec<nucleus::Fact>,
    pub processed: u64,
    pub next_at_ms: Option<i64>,
}

#[derive(Default)]
struct DeadlineDirectory {
    watches_events: bool,
    index: DeadlineIndex,
    calendar_provider_by_activation: BTreeMap<CanonicalHash, TzdbRevision>,
    lease_recovery_at: Option<TimestampMs>,
    pending_occurrence_expansion: bool,
    pending_program_processing: bool,
    pending_rule_processing: bool,
}

struct SteppedDeadlineClock(TimestampMs);

impl DeadlineClock for SteppedDeadlineClock {
    fn now(&self) -> Result<TimestampMs, EngineError> {
        Ok(self.0)
    }

    fn sleep_until(&self, _deadline: TimestampMs) -> DeadlineSleep<'_> {
        Box::pin(async move {
            Ok(DeadlineClockWake::Reached {
                observed_at: self.0,
            })
        })
    }
}

async fn run_deadline_director(
    engine: Arc<Engine>,
    config: KarmaDeadlineDirectorConfig,
    mut changed: watch::Receiver<u64>,
) -> Result<(), EngineError> {
    validate_runtime_identity(&config.worker_id, config.lease_duration)?;
    let mut records = engine.subscribe();
    let mut queries = engine.watch_general_query_changes();
    let mut directory = rebuild_directory(&engine, &config).await?;
    engine.set_karma_runtime_failure(None);
    let mut lease_recovery_at = directory.lease_recovery_at;

    loop {
        if !engine.karma_device_execution().await?.executing {
            await_directory_change(&mut changed).await?;
            directory = rebuild_directory(&engine, &config).await?;
            lease_recovery_at = directory.lease_recovery_at;
            continue;
        }
        let next_wake = earliest(directory.index.next_host_wake(), lease_recovery_at);
        if directory.pending_occurrence_expansion
            || directory.pending_program_processing
            || directory.pending_rule_processing
        {
            let expansion_now = config.clock.now()?;
            let background_now = chrono_timestamp(expansion_now)?;
            if directory.pending_occurrence_expansion {
                store::karma::expansions::expand_pending_schedule_occurrences(
                    &engine.store.pool,
                    config.occurrence_expansion.recovery_source_limit,
                    config.occurrence_expansion.page_size,
                    background_now,
                )
                .await?;
            }
            directory.pending_occurrence_expansion =
                store::karma::expansions::has_pending_schedule_occurrences(&engine.store.pool)
                    .await?;
            if store::karma::runs::has_pending_occurrences(&engine.store.pool).await? {
                store::karma::runs::process_next_occurrence(
                    &engine.store.pool,
                    config.program_processing.evaluation,
                    config.program_processing.member_page_size,
                    background_now,
                    Some(engine.as_ref()),
                )
                .await?;
                engine
                    .effects_changed
                    .send_modify(|revision| *revision = revision.wrapping_add(1));
            }
            directory.pending_program_processing =
                store::karma::runs::has_pending_occurrences(&engine.store.pool).await?;
            engine.process_rule_occurrences(background_now).await?;
            directory.pending_rule_processing = engine.has_rule_occurrences().await?;
            tokio::task::yield_now().await;
            if directory.pending_occurrence_expansion
                || directory.pending_program_processing
                || directory.pending_rule_processing
            {
                let processed_at = config.clock.now()?;
                if next_wake.is_none_or(|deadline| deadline > processed_at) {
                    continue;
                }
            }
        }
        // A signal is only a wake-up. Dropping or coalescing notifications is
        // harmless because the inbox is in the original producer transaction.
        let event = async {
            tokio::select! {
                _ = records.recv() => (),
                _ = queries.changed() => (),
            }
        };
        let wake = tokio::select! {
            result = async {
                match next_wake {
                    Some(next) => config.clock.sleep_until(next).await,
                    None => std::future::pending().await,
                }
            } => result?,
            () = event, if directory.watches_events => {
                directory.pending_program_processing = store::karma::runs::has_pending_occurrences(&engine.store.pool).await?;
                continue;
            },
            result = changed.changed() => {
                result.map_err(|_| wake_channel_closed())?;
                directory = rebuild_directory(&engine, &config).await?;
                lease_recovery_at = directory.lease_recovery_at;
                continue;
            },
        };
        let observed_timestamp = match wake {
            DeadlineClockWake::Reached { observed_at } => observed_at,
            DeadlineClockWake::ClockDiscontinuity { .. } => {
                directory = rebuild_directory(&engine, &config).await?;
                lease_recovery_at = directory.lease_recovery_at;
                continue;
            }
        };
        let observed_at = chrono_timestamp(observed_timestamp)?;
        if !engine.karma_device_execution().await?.executing {
            continue;
        }
        if lease_recovery_at.is_some_and(|expiry| expiry <= observed_timestamp) {
            directory = rebuild_directory(&engine, &config).await?;
            lease_recovery_at = directory.lease_recovery_at;
            continue;
        }

        let due = directory.index.pop_due(observed_timestamp);
        let mut reload = false;
        for armed in due.due {
            let lane_resolution_ms = armed.lane_resolution_ms;
            let degraded = armed.degraded;
            let provider_revision = directory
                .calendar_provider_by_activation
                .get(armed.entry.activation_hash())
                .cloned();
            match process_deadline(
                &engine,
                &config,
                armed.entry,
                provider_revision.as_ref(),
                observed_at,
            )
            .await?
            {
                DeadlineProcess::Rearm(entry) => {
                    directory.index.upsert(ArmedDeadline {
                        entry,
                        lane_resolution_ms,
                        degraded,
                    });
                }
                DeadlineProcess::RetryAt(expiry) => {
                    lease_recovery_at = earliest(lease_recovery_at, Some(expiry));
                }
                DeadlineProcess::Reload => reload = true,
                DeadlineProcess::Disarmed => {}
            }
        }
        directory.pending_occurrence_expansion =
            store::karma::expansions::has_pending_schedule_occurrences(&engine.store.pool).await?;
        directory.pending_program_processing =
            store::karma::runs::has_pending_occurrences(&engine.store.pool).await?;
        engine.process_rule_occurrences(observed_at).await?;
        engine.notify_query_changed();
        directory.pending_rule_processing = engine.has_rule_occurrences().await?;
        if reload {
            directory = rebuild_directory(&engine, &config).await?;
            lease_recovery_at = directory.lease_recovery_at;
        }
    }
}

async fn process_deadline(
    engine: &Engine,
    config: &KarmaDeadlineDirectorConfig,
    entry: DeadlineEntry,
    provider_revision: Option<&TzdbRevision>,
    observed_at: chrono::DateTime<Utc>,
) -> Result<DeadlineProcess, EngineError> {
    if !engine.karma_device_execution().await?.executing {
        return Ok(DeadlineProcess::Reload);
    }
    let claim = store::karma::schedules::claim_due(
        &engine.store.pool,
        entry.activation_hash(),
        entry.cursor_revision(),
        &config.worker_id,
        observed_at,
        config.lease_duration,
    )
    .await?;
    let lease = match claim {
        store::karma::schedules::ScheduleClaim::Claimed(lease) => lease,
        store::karma::schedules::ScheduleClaim::Contended { lease_expires_at } => {
            return Ok(DeadlineProcess::RetryAt(lease_expires_at));
        }
        store::karma::schedules::ScheduleClaim::Stale { .. }
        | store::karma::schedules::ScheduleClaim::Inactive => {
            return Ok(DeadlineProcess::Reload);
        }
    };
    let completed_at = chrono_timestamp(config.clock.now()?)?;
    let completion =
        if let Some(revision) = provider_revision {
            let provider = config.provider(revision).ok_or_else(|| EngineError::Conflict {
            code: "karma_calendar_provider_disappeared",
            message: format!(
                "calendar provider {} ({}) disappeared from an immutable runtime configuration",
                revision.version.as_str(),
                revision.digest.as_str()
            ),
        })?;
            store::karma::schedules::complete_calendar(
                &engine.store.pool,
                &lease,
                provider,
                observed_at,
                completed_at,
                config.calendar_catch_up_budget,
            )
            .await?
        } else {
            store::karma::schedules::complete_elapsed(
                &engine.store.pool,
                &lease,
                observed_at,
                completed_at,
            )
            .await?
        };
    if let store::karma::schedules::CursorCompletion::Completed {
        occurrence: Some(occurrence),
        ..
    } = &completion
    {
        store::karma::expansions::expand_schedule_occurrence(
            &engine.store.pool,
            &occurrence.occurrence_hash,
            config.occurrence_expansion.page_size,
            completed_at,
        )
        .await?;
    }
    completion_process(completion)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeadlineProcess {
    Rearm(DeadlineEntry),
    RetryAt(TimestampMs),
    Reload,
    Disarmed,
}

fn completion_process(
    completion: store::karma::schedules::CursorCompletion,
) -> Result<DeadlineProcess, EngineError> {
    match completion {
        store::karma::schedules::CursorCompletion::LostLease => Ok(DeadlineProcess::Reload),
        store::karma::schedules::CursorCompletion::Completed { cursor, .. } => {
            if cursor.lifecycle != ScheduleCursorLifecycle::Armed {
                return Ok(DeadlineProcess::Disarmed);
            }
            let deadline = cursor.deadline.ok_or_else(|| EngineError::Conflict {
                code: "karma_armed_cursor_without_deadline",
                message: "armed Karma cursor returned without a deadline".to_string(),
            })?;
            Ok(DeadlineProcess::Rearm(deadline))
        }
    }
}

async fn rebuild_directory(
    engine: &Engine,
    config: &KarmaDeadlineDirectorConfig,
) -> Result<DeadlineDirectory, EngineError> {
    if !engine.karma_device_execution().await?.executing {
        return Ok(DeadlineDirectory::default());
    }
    let now = chrono_timestamp(config.clock.now()?)?;
    let used = engine.reconcile_rule_frequencies(config, now).await?;
    let demand_policy = store::karma::schedules::ScheduleDemandPolicy {
        workload: config.workload,
        calibration: config.calibration,
    };
    store::karma::schedules::reconcile_active_schedule_cursors(
        &engine.store.pool,
        demand_policy,
        now,
    )
    .await?;
    for provider in config.providers.values() {
        store::karma::schedules::reconcile_active_calendar_cursors(
            &engine.store.pool,
            provider.as_ref(),
            demand_policy,
            now,
        )
        .await?;
    }
    store::karma::schedules::recover_expired_schedule_leases(&engine.store.pool, now).await?;
    store::karma::expansions::expand_pending_schedule_occurrences(
        &engine.store.pool,
        config.occurrence_expansion.recovery_source_limit,
        config.occurrence_expansion.page_size,
        now,
    )
    .await?;
    let pending_occurrence_expansion =
        store::karma::expansions::has_pending_schedule_occurrences(&engine.store.pool).await?;
    if store::karma::runs::has_pending_occurrences(&engine.store.pool).await? {
        store::karma::runs::process_next_occurrence(
            &engine.store.pool,
            config.program_processing.evaluation,
            config.program_processing.member_page_size,
            now,
            Some(engine),
        )
        .await?;
        engine
            .effects_changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }
    let pending_program_processing =
        store::karma::runs::has_pending_occurrences(&engine.store.pool).await?;

    let mut entries =
        store::karma::schedules::list_armed_demanded_deadlines(&engine.store.pool).await?;
    let mut calendar_provider_by_activation = BTreeMap::new();
    for (revision, provider) in &config.providers {
        let calendar_entries = store::karma::schedules::list_armed_demanded_calendar_deadlines(
            &engine.store.pool,
            provider.as_ref(),
        )
        .await?;
        for entry in calendar_entries {
            if calendar_provider_by_activation
                .insert(entry.entry.activation_hash().clone(), revision.clone())
                .is_some()
            {
                return Err(EngineError::Conflict {
                    code: "karma_calendar_provider_overlap",
                    message: format!(
                        "calendar activation {} was resolved by multiple providers",
                        entry.entry.activation_hash().as_str()
                    ),
                });
            }
            entries.push(entry);
        }
    }

    let mut used_activations = std::collections::BTreeSet::new();
    for uid in used {
        if let Some(handle) =
            store::karma::frequencies::get_handle(&engine.store.pool, &uid).await?
            && let Some(hash) = handle.active_activation_hash
        {
            used_activations.insert(hash);
        }
    }
    entries.retain(|entry| used_activations.contains(entry.entry.activation_hash()));
    let index = admitted_index(
        engine,
        entries,
        &config.host,
        &config.grant,
        config.demand_capacity,
        now,
    )
    .await?;
    let lease_recovery_at =
        store::karma::schedules::next_active_schedule_lease_expiry(&engine.store.pool).await?;
    engine.notify_query_changed();
    Ok(DeadlineDirectory {
        watches_events: store::sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM karma_event_interest)",
        )
        .fetch_one(&engine.store.pool)
        .await?,
        index,
        calendar_provider_by_activation,
        lease_recovery_at,
        pending_occurrence_expansion,
        pending_program_processing,
        pending_rule_processing: engine.has_rule_occurrences().await?,
    })
}

async fn admitted_index(
    engine: &Engine,
    entries: Vec<DemandedDeadline>,
    host: &HostTimerCapabilities,
    grant: &DispatcherResourceGrant,
    demand_capacity: ScheduleDemandCapacity,
    now: chrono::DateTime<Utc>,
) -> Result<DeadlineIndex, EngineError> {
    let mut by_activation = entries
        .into_iter()
        .map(|entry| (entry.entry.activation_hash().clone(), entry))
        .collect::<BTreeMap<_, _>>();
    let mut plan = loop {
        match plan_demanded_deadlines(
            by_activation.values().cloned(),
            host,
            grant,
            demand_capacity,
        ) {
            Ok(plan) => break plan,
            Err(error) => {
                let Some(entry) = by_activation.remove(&error.activation_hash) else {
                    return Err(EngineError::Conflict {
                        code: "karma_deadline_plan",
                        message: error.to_string(),
                    });
                };
                store::karma::schedules::park_deadline_admission(
                    &engine.store.pool,
                    entry.entry.activation_hash(),
                    entry.entry.cursor_revision(),
                    error.reason,
                    now,
                )
                .await?;
            }
        }
    };
    for admission in &plan.admissions {
        match admission {
            DeadlineAdmission::Admitted {
                activation_hash,
                lane_resolution_ms,
                degraded,
            } => {
                if let Some(entry) = by_activation.get(activation_hash)
                    && !store::karma::schedules::record_deadline_admission(
                        &engine.store.pool,
                        activation_hash,
                        entry.entry.cursor_revision(),
                        *lane_resolution_ms,
                        *degraded,
                        now,
                    )
                    .await?
                {
                    plan.index.remove(activation_hash);
                }
            }
            DeadlineAdmission::Paused {
                activation_hash,
                reason,
            }
            | DeadlineAdmission::Rejected {
                activation_hash,
                reason,
            } => {
                if let Some(entry) = by_activation.get(activation_hash) {
                    store::karma::schedules::park_deadline_admission(
                        &engine.store.pool,
                        activation_hash,
                        entry.entry.cursor_revision(),
                        *reason,
                        now,
                    )
                    .await?;
                    plan.index.remove(activation_hash);
                }
            }
        }
    }
    Ok(plan.index)
}

async fn await_directory_change(changed: &mut watch::Receiver<u64>) -> Result<(), EngineError> {
    changed.changed().await.map_err(|_| wake_channel_closed())
}

fn wake_channel_closed() -> EngineError {
    EngineError::Conflict {
        code: "karma_deadline_wake_closed",
        message: "Karma deadline change channel closed".to_string(),
    }
}

fn earliest(left: Option<TimestampMs>, right: Option<TimestampMs>) -> Option<TimestampMs> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn system_timestamp() -> Result<TimestampMs, EngineError> {
    TimestampMs::from_millis(nucleus::execution::now().timestamp_millis()).map_err(|error| {
        EngineError::Conflict {
            code: "karma_clock_boundary",
            message: error.to_string(),
        }
    })
}

fn chrono_timestamp(value: TimestampMs) -> Result<chrono::DateTime<Utc>, EngineError> {
    Utc.timestamp_millis_opt(value.as_millis())
        .single()
        .ok_or_else(|| EngineError::Conflict {
            code: "karma_clock_boundary",
            message: "deadline clock timestamp is outside chrono range".to_string(),
        })
}

fn validate_runtime_identity(
    worker_id: &str,
    lease_duration: DurationMs,
) -> Result<(), EngineError> {
    if lease_duration.get() <= 0 {
        return Err(EngineError::Conflict {
            code: "karma_invalid_lease",
            message: "Karma deadline lease duration must be positive".to_string(),
        });
    }
    if worker_id.is_empty()
        || worker_id.len() > 200
        || worker_id.trim() != worker_id
        || worker_id.chars().any(char::is_control)
    {
        return Err(EngineError::Conflict {
            code: "karma_invalid_worker",
            message: "Karma deadline worker id must contain 1 to 200 trimmed non-control bytes"
                .to_string(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct UnavailableClock;

    impl DeadlineClock for UnavailableClock {
        fn now(&self) -> Result<TimestampMs, EngineError> {
            Err(EngineError::Consequence(
                "Clock must not run on a disabled Cell".into(),
            ))
        }

        fn sleep_until(&self, _deadline: TimestampMs) -> DeadlineSleep<'_> {
            Box::pin(async { Err(EngineError::Consequence("Clock must remain stopped".into())) })
        }
    }

    #[tokio::test]
    async fn disabled_startup_does_not_initialize_frequencies_or_read_the_clock() {
        let engine = Engine::open_memory().await.unwrap();
        store::organs::ensure_local(&engine.store.pool, "http://disabled.test")
            .await
            .unwrap();
        // Since 7c5597fec a Cell without a signed roster runs Karma, so this Cell is stopped
        // explicitly.
        store::cells::set_config(
            &engine.store.pool,
            "lince.karma-runtime",
            &serde_json::json!({"running": false}),
        )
        .await
        .unwrap();
        assert!(!engine.karma_device_execution().await.unwrap().executing);
        let source = engine.store.state_hash().await.unwrap();
        let mut config = KarmaDeadlineDirectorConfig::for_host("disabled-test".into()).unwrap();
        config.clock = Arc::new(UnavailableClock);
        let directory = rebuild_directory(&engine, &config).await.unwrap();
        assert!(directory.index.is_empty());
        assert_eq!(engine.store.state_hash().await.unwrap(), source);
    }
}
