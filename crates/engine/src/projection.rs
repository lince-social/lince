use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use nucleus::execution::Execution;
use nucleus::karma::{ReferenceKind, TypedUid};
use nucleus::projection::{Context, Incomplete, MAX_SPANS, MAX_STEPS, Scheduled, Span};
use nucleus::simulation::{Cause, Quantity, RuleOccurrence};
use sha2::{Digest, Sha256};
use store::projection::{PublishOutcome, SchedulePublication};
use store::sqlx::Row;

use crate::{Engine, EngineError};

mod schedule;

pub fn execution_identity() -> &'static nucleus::projection::ExecutionIdentity {
    static IDENTITY: std::sync::LazyLock<nucleus::projection::ExecutionIdentity> =
        std::sync::LazyLock::new(|| {
            nucleus::projection::ExecutionIdentity::parse(env!("LINCE_EXECUTION_BUILD_HASH"))
                .expect("execution build identity")
        });
    &IDENTITY
}

#[derive(Clone, PartialEq, Eq)]
struct Request {
    context: Context,
    revision: i64,
}

#[derive(Default)]
struct Queue {
    active: Option<Request>,
    pending: Option<(Request, crate::karma_runtime::KarmaDeadlineDirectorConfig)>,
}

fn finish_request(
    queue: &Mutex<Queue>,
    unpublished: bool,
    changed: &tokio::sync::watch::Sender<crate::QueryChanges>,
) -> Option<(Request, crate::karma_runtime::KarmaDeadlineDirectorConfig)> {
    let next = {
        let mut queue = queue.lock().expect("projection queue");
        let next = queue.pending.take();
        queue.active = next.as_ref().map(|(request, _)| request.clone());
        next
    };
    if unpublished && next.is_some() {
        crate::performance::add("schedule-projection-notifications-coalesced", 1);
    } else {
        crate::performance::add("schedule-projection-notifications", 1);
        changed.send_modify(|revision| revision.projection = revision.projection.wrapping_add(1));
    }
    next
}

#[derive(Default)]
pub struct Metrics {
    pub snapshots: AtomicU64,
    pub steps: AtomicU64,
    pub hits: AtomicU64,
}

#[derive(Default)]
struct Writers {
    active: AtomicU64,
    idle: tokio::sync::Notify,
}

impl Writers {
    async fn wait(&self) {
        let idle = self.idle.notified();
        if self.active.load(Ordering::Acquire) != 0 {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(30), idle).await;
        }
    }
}

pub struct ProjectionDelay(Arc<Writers>);

impl Drop for ProjectionDelay {
    fn drop(&mut self) {
        if self.0.active.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.idle.notify_waiters();
        }
    }
}

#[derive(Default)]
pub struct Controller {
    writers: Arc<Writers>,
    queue: Arc<Mutex<Queue>>,
    revision_changed: Arc<tokio::sync::Notify>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    expiry: Arc<Mutex<Option<(i64, tokio::task::JoinHandle<()>)>>>,
    context: Mutex<Option<Context>>,
    pub metrics: Arc<Metrics>,
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(task) = self.task.get_mut().expect("projection task").take() {
            task.abort();
        }
        if let Some((_, task)) = self.expiry.lock().expect("projection expiry").take() {
            task.abort();
        }
    }
}

impl Engine {
    #[must_use]
    pub fn defer_projection(&self) -> ProjectionDelay {
        let writers = self.projection.writers.clone();
        writers.active.fetch_add(1, Ordering::AcqRel);
        ProjectionDelay(writers)
    }

    pub(crate) async fn refresh_projection(&self) -> Result<(), EngineError> {
        let context = self
            .projection
            .context
            .lock()
            .expect("projection context")
            .clone();
        if let Some(context) = context {
            self.request_projection(context).await?;
        }
        Ok(())
    }

    pub async fn request_projection(&self, context: Context) -> Result<(), EngineError> {
        context
            .window
            .validate()
            .map_err(EngineError::Consequence)?;
        let now = nucleus::execution::now().timestamp_millis();
        if context.actor.is_some()
            || context.window.until_ms <= now
            || context.window.until_ms.saturating_sub(now) > 366 * 86_400_000
        {
            return Ok(());
        }
        {
            let mut previous = self.projection.context.lock().expect("projection context");
            let mut retained = context.clone();
            if let Some(previous) = previous.as_ref()
                && previous.actor == context.actor
                && previous.window.timezone == context.window.timezone
                && previous.window.until_ms > now
            {
                extend_window(
                    &mut retained.window,
                    previous.window.from_ms,
                    previous.window.until_ms,
                );
            }
            *previous = Some(retained);
        }
        let config = match self.configured_karma_runtime() {
            Ok(config) => config,
            Err(_) => {
                crate::karma_runtime::KarmaDeadlineDirectorConfig::for_host("projection".into())?
            }
        };
        store::projection::set_runtime(&self.store.pool, config.projection_identity()?.as_str())
            .await?;
        if let Some(expires_ms) =
            store::projection::cached_until(&self.store, &context, now).await?
        {
            arm_expiry(
                &self.projection.expiry,
                expires_ms,
                self.query_changed.clone(),
            );
            self.projection.metrics.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let mut context = context;
        context.window.from_ms = context.window.from_ms.max(now);
        if let Some((from, until)) =
            store::projection::covered_window(&self.store, &context, now).await?
        {
            extend_window(&mut context.window, from, until);
        }
        let mut request = Request {
            context,
            revision: store::projection::revision(&self.store.pool).await?,
        };
        let mut queue = self.projection.queue.lock().expect("projection queue");
        if queue
            .active
            .as_ref()
            .is_some_and(|active| covers(active, &request))
            || queue
                .pending
                .as_ref()
                .is_some_and(|(pending, _)| covers(pending, &request))
        {
            return Ok(());
        }
        if let Some(active) = &queue.active {
            if active.revision != request.revision {
                self.projection.revision_changed.notify_waiters();
            }
            for previous in
                std::iter::once(active).chain(queue.pending.iter().map(|(pending, _)| pending))
            {
                if previous.revision == request.revision
                    && previous.context.actor == request.context.actor
                    && previous.context.window.timezone == request.context.window.timezone
                {
                    extend_window(
                        &mut request.context.window,
                        previous.context.window.from_ms,
                        previous.context.window.until_ms,
                    );
                }
            }
            queue.pending = Some((request, config));
            return Ok(());
        }
        queue.active = Some(request.clone());
        let queue = self.projection.queue.clone();
        let writers = self.projection.writers.clone();
        let revision_changed = self.projection.revision_changed.clone();
        let store = self.store.clone();
        let changed = self.query_changed.clone();
        let metrics = self.projection.metrics.clone();
        let expiry = self.projection.expiry.clone();
        let execution = nucleus::execution::current();
        let task = tokio::spawn(async move {
            let work = async move {
                let mut request = request;
                let mut config = config;
                loop {
                    writers.wait().await;
                    let superseded = revision_changed.notified();
                    {
                        let mut queue = queue.lock().expect("projection queue");
                        if let Some((next, next_config)) = queue.pending.take_if(|(next, _)| {
                            next.revision != request.revision || covers(next, &request)
                        }) {
                            request = next;
                            config = next_config;
                            queue.active = Some(request.clone());
                        }
                    }
                    let base = nucleus::execution::now().timestamp_millis();
                    let publication = tokio::select! {
                        biased;
                        _ = superseded => Publication::Superseded,
                        computed = calculate(&store,&request.context,base,Some(config.clone()),&metrics) => {
                            publish_result(&store,&request,base,computed).await
                        }
                    };
                    match publication {
                        Publication::Current(deadline) => {
                            arm_expiry(&expiry, deadline, changed.clone())
                        }
                        Publication::Superseded => {}
                        Publication::Retry => {
                            defer_retry(&queue, &revision_changed, request.revision).await;
                        }
                    }
                    let next = finish_request(
                        &queue,
                        !matches!(publication, Publication::Current(_)),
                        &changed,
                    );
                    match next {
                        Some((next, next_config)) => {
                            request = next;
                            config = next_config;
                        }
                        None => break,
                    }
                }
            };
            if let Some(execution) = execution {
                execution.scope(work).await;
            } else {
                work.await;
            }
        });
        *self.projection.task.lock().expect("projection task") = Some(task);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Publication {
    Current(i64),
    Superseded,
    Retry,
}

async fn publish_result(
    store: &store::Store,
    request: &Request,
    base: i64,
    computed: Result<Calculated, EngineError>,
) -> Publication {
    let calculated = computed.unwrap_or_else(|error| {
        tracing::warn!(%error, "projection calculation failed");
        Calculated {
            source_revision: request.revision,
            expires_ms: base.saturating_add(60_000),
            incomplete: Some(Incomplete::UnavailableRuntime {}),
            spans: Vec::new(),
            schedule: Vec::new(),
        }
    });
    let expired = calculated.expires_ms <= nucleus::execution::now().timestamp_millis();
    if calculated.source_revision != request.revision
        || (expired
            && store::projection::revision(&store.pool)
                .await
                .is_ok_and(|r| r != request.revision))
    {
        crate::performance::add("schedule-projection-superseded", 1);
        crate::performance::add("schedule-projection-snapshot-superseded", 1);
        return Publication::Superseded;
    }
    if expired {
        return Publication::Retry;
    }
    let publication = SchedulePublication {
        context: &request.context,
        source: calculated.source_revision,
        base_ms: base,
        expires_ms: calculated.expires_ms,
        incomplete: calculated.incomplete.as_ref(),
        spans: &calculated.spans,
        schedule: &calculated.schedule,
    };
    match publication.publish_current(store).await {
        Ok(PublishOutcome::Expired) => Publication::Retry,
        Ok(PublishOutcome::Published)
            if calculated.expires_ms <= nucleus::execution::now().timestamp_millis() =>
        {
            Publication::Retry
        }
        Ok(PublishOutcome::Published) => {
            crate::performance::add("schedule-projection-publications", 1);
            Publication::Current(calculated.expires_ms)
        }
        Ok(PublishOutcome::Superseded) => {
            crate::performance::add("schedule-projection-superseded", 1);
            crate::performance::add("schedule-projection-publication-superseded", 1);
            Publication::Superseded
        }
        Err(error) => {
            tracing::warn!(%error, "projection publication failed");
            Publication::Retry
        }
    }
}

async fn defer_retry(queue: &Mutex<Queue>, revision_changed: &tokio::sync::Notify, revision: i64) {
    let changed = revision_changed.notified();
    let superseded = queue
        .lock()
        .expect("projection queue")
        .pending
        .as_ref()
        .is_some_and(|(pending, _)| pending.revision != revision);
    if !superseded {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(60), changed).await;
    }
}

fn covers(existing: &Request, requested: &Request) -> bool {
    existing.revision == requested.revision
        && existing.context.actor == requested.context.actor
        && existing.context.window.timezone == requested.context.window.timezone
        && existing.context.window.from_ms <= requested.context.window.from_ms
        && existing.context.window.until_ms >= requested.context.window.until_ms
}

fn extend_window(window: &mut nucleus::projection::Window, from_ms: i64, until_ms: i64) {
    window.until_ms = window.until_ms.max(until_ms);
    window.from_ms = window
        .from_ms
        .min(from_ms)
        .max(window.until_ms - 366 * 86_400_000);
}

pub struct Calculated {
    pub source_revision: i64,
    pub expires_ms: i64,
    pub incomplete: Option<Incomplete>,
    pub spans: Vec<Span>,
    pub schedule: Vec<Scheduled>,
}

fn arm_expiry(
    expiry: &Arc<Mutex<Option<(i64, tokio::task::JoinHandle<()>)>>>,
    deadline: i64,
    changed: tokio::sync::watch::Sender<crate::QueryChanges>,
) {
    let mut expiry = expiry.lock().expect("projection expiry");
    if expiry
        .as_ref()
        .is_some_and(|(at, task)| *at == deadline && !task.is_finished())
    {
        return;
    }
    if let Some((_, task)) = expiry.take() {
        task.abort();
    }
    let task = tokio::spawn(async move {
        loop {
            let remaining = deadline.saturating_sub(nucleus::execution::now().timestamp_millis());
            if remaining <= 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(
                remaining.min(60_000) as u64
            ))
            .await;
        }
        crate::performance::add("schedule-projection-notifications", 1);
        changed.send_modify(|revision| revision.projection = revision.projection.wrapping_add(1));
    });
    *expiry = Some((deadline, task));
}

const MEMORY_IMAGE_LIMIT: u64 = 256 * 1024 * 1024;

async fn private_snapshot(
    source: &store::Store,
    max_bytes: u64,
) -> Result<(store::Store, Option<tempfile::TempDir>), EngineError> {
    let snapshot = crate::performance::Span::new("schedule-projection-snapshot-await");
    if let Some(copy) = source.snapshot_in_memory(max_bytes).await? {
        return Ok((copy, None));
    }
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("projection.sqlite");
    source.snapshot_into(&path).await?;
    drop(snapshot);
    let _open = crate::performance::Span::new("schedule-projection-open-snapshot-await");
    let copy = store::Store::open_existing_durable(&format!("sqlite://{}", path.display())).await?;
    Ok((copy, Some(directory)))
}

pub async fn calculate(
    source: &store::Store,
    context: &Context,
    base_ms: i64,
    config: Option<crate::karma_runtime::KarmaDeadlineDirectorConfig>,
    metrics: &Metrics,
) -> Result<Calculated, EngineError> {
    let _calculation = crate::performance::Span::new("schedule-projection-calculation-await");
    context
        .window
        .validate()
        .map_err(EngineError::Consequence)?;
    let revision = store::projection::revision(&source.pool).await?;
    let mut result = Calculated {
        source_revision: revision,
        expires_ms: base_ms + 86_400_000,
        incomplete: None,
        spans: Vec::new(),
        schedule: Vec::new(),
    };
    if context.actor.is_some() {
        result.incomplete = Some(Incomplete::UnavailableRuntime {});
        return Ok(result);
    }
    if context.window.until_ms <= base_ms {
        result.incomplete = Some(Incomplete::PastWindow {});
        return Ok(result);
    }
    if context.window.until_ms.saturating_sub(base_ms) > 366 * 86_400_000 {
        result.incomplete = Some(Incomplete::Budget {});
        return Ok(result);
    }
    if base_ms >= 0
        && config.is_some()
        && let Some(inputs) = store::projection::manual_inputs(&source.pool).await?
    {
        result.source_revision = inputs.revision;
        let existing = inputs
            .records
            .iter()
            .map(|record| record.uid.clone())
            .collect();
        schedule::manual_entries(
            &inputs.records,
            &inputs.work,
            context,
            &existing,
            &mut result.schedule,
            &std::collections::HashMap::new(),
        )?;
        for record in &inputs.records {
            TypedUid::new(ReferenceKind::Record, &record.uid).map_err(boundary)?;
            if let Some(unit) = &record.unit_uid {
                TypedUid::new(ReferenceKind::Unit, unit).map_err(boundary)?;
            }
        }
        if inputs.records.len() > MAX_SPANS || result.schedule.len() >= MAX_SPANS {
            result.incomplete = Some(Incomplete::Budget {});
        }
        crate::performance::add("schedule-projection-manual-reads", 1);
        return finish_calculation(result);
    }
    metrics.snapshots.fetch_add(1, Ordering::Relaxed);
    crate::performance::add("schedule-projection-snapshots", 1);
    let (private, _directory) = private_snapshot(source, MEMORY_IMAGE_LIMIT).await?;
    result.source_revision = store::projection::revision(&private.pool).await?;
    let key = context
        .key(execution_identity())
        .map_err(|error| EngineError::Consequence(error.to_string()))?;
    let seed =
        Sha256::digest(format!("{key:?}:{}:{base_ms}", result.source_revision).as_bytes()).into();
    let execution =
        Execution::new(seed, base_ms).map_err(|error| EngineError::Consequence(error.into()))?;
    let outcome = execution.scope(async {
        let setup = crate::performance::Span::new("schedule-projection-runtime-setup-await");
        let engine = Engine::new(private.clone()).await?;
        let cell = store::cells::local(&private.pool).await?.ok_or_else(|| EngineError::Consequence("projection has no Cell".into()))?;
        let organ = store::organs::local(&private.pool).await?.ok_or_else(|| EngineError::Consequence("projection has no Organ".into()))?;
        let signer = crate::trust::Signer::from_bytes(&organ.uid, "projection", seed);
        engine.set_organ_signer(signer.clone()).await?;
        engine.set_signer(signer).await?;
        let config = match config { Some(config) => config, None => crate::karma_runtime::KarmaDeadlineDirectorConfig::for_host(format!("{}:projection", cell.uid))? };
        engine.install_karma_runtime_config(config)?;
        drop(setup);
        let preparation = crate::performance::Span::new("schedule-projection-prepare-await");
        let positions = store::sqlx::query("SELECT revision, (SELECT COALESCE(MAX(rowid), 0) FROM fact) AS fact_position, (SELECT COALESCE(MAX(rowid), 0) FROM karma_rule_application) AS application_position, (SELECT COALESCE(MAX(rowid), 0) FROM karma_run) AS program_position FROM projection_source WHERE id = 1").fetch_one(&private.pool).await?;
        let initial_revision: i64 = positions.get("revision");
        let mut position: i64 = positions.get("fact_position");
        let application_position: i64 = positions.get("application_position");
        let program_position: i64 = positions.get("program_position");
        let mut schedule_position = application_position;
        let initial_records = store::records::read::<Option<String>>(
            &private.pool,
            store::records::RecordSelection::All,
            false,
        ).await?;
        let existing_records: std::collections::HashSet<_> = initial_records.iter()
            .map(|record| record.uid.clone()).collect();
        schedule::manual(&private.pool, &initial_records, context, &existing_records, &mut result.schedule, &std::collections::HashMap::new()).await?;
        schedule::occurrences(&private.pool, context, 0, &existing_records, &mut result.schedule).await?;
        let mut active = BTreeMap::new();
        let mut changed = std::collections::BTreeSet::new();
        let mut loan_offsets = BTreeMap::new();
        for record in initial_records {
            let span = Span {
                id: format!("initial:{}", record.uid),
                record: TypedUid::new(ReferenceKind::Record, record.uid.clone()).map_err(boundary)?,
                from_ms: base_ms.max(context.window.from_ms), until_ms: context.window.until_ms,
                quantity: Quantity { value: record.quantity, unit: record.unit_uid.map(|uid| TypedUid::new(ReferenceKind::Unit, uid)).transpose().map_err(boundary)? }, cause: Cause::Seed {},
            };
            active.insert(record.uid, span);
        }
        drop(preparation);
        if active.len() > MAX_SPANS { result.incomplete = Some(Incomplete::Budget {}); return Ok(()); }
        let mut now = base_ms;
        let mut complete = false;
        for _ in 0..MAX_STEPS {
            let _step = crate::performance::Span::new("schedule-projection-simulation-step-await");
            execution.set_time(now).map_err(|error| EngineError::Consequence(error.into()))?;
            if !engine.karma_device_execution().await?.executing { result.incomplete = Some(Incomplete::UnavailableRuntime {}); break; }
            metrics.steps.fetch_add(1, Ordering::Relaxed);
            let step = engine.step_karma_time(execution.now(), 1).await?;
            let database_effects = engine.run_database_effects().await?;
            schedule_position = schedule::occurrences(&private.pool, context, schedule_position, &existing_records, &mut result.schedule).await?;
            if result.schedule.len() >= MAX_SPANS { result.incomplete = Some(Incomplete::Budget {}); break; }
            loop {
                let facts = store::facts::after_position(&private.pool, position, 256).await?;
                if facts.is_empty() { break; }
                for (cursor, fact) in facts {
                    position = cursor;
                    if fact.delta.is_zero() { continue; }
                    if !fact.delta.is_zero() { changed.insert(fact.record_uid.clone()); }
                    let old = active.remove(&fact.record_uid);
                    let quantity = match &old { Some(span) => Quantity { value: store::exact::sum_exact([span.quantity.value, fact.delta])?, unit: span.quantity.unit.clone() }, None => Quantity { value: fact.delta, unit: None } };
                    if let Some(mut span) = old {
                        span.until_ms = now;
                        if span.until_ms > span.from_ms { result.spans.push(span); }
                    }
                    let cause = if fact.cause.kind == nucleus::CauseKind::Rule {
                        let payload: RuleCommit = serde_json::from_str(fact.payload.as_deref().ok_or_else(|| EngineError::Consequence("missing rule occurrence".into()))?).map_err(EngineError::Json)?;
                        let frequency: Option<String> = store::sqlx::query_scalar("SELECT frequency_uid FROM karma_rule_application WHERE event_id = ? AND rule_uid = ? AND rule_revision = ?").bind(&payload.event).bind(&payload.rule).bind(payload.revision as i64).fetch_one(&private.pool).await?;
                        Cause::Rule { occurrence: RuleOccurrence { rule_uid: payload.rule, revision: payload.revision, event_id: payload.event, frequency: frequency.map(|uid| TypedUid::new(ReferenceKind::Frequency, uid)).transpose().map_err(boundary)?, intended_at_ms: Some(chrono::DateTime::parse_from_rfc3339(&payload.intended_at).map_err(|error| EngineError::Consequence(error.to_string()))?.timestamp_millis()) }, consequence: payload.consequence }
                    } else { entry_cause(&private.pool, &fact.uid).await?.unwrap_or(Cause::Fact { cause_kind: fact.cause.kind, uid: fact.cause.uid }) };
                    active.insert(fact.record_uid.clone(), Span { id: fact.uid, record: TypedUid::new(ReferenceKind::Record, fact.record_uid).map_err(boundary)?, from_ms: now.max(context.window.from_ms), until_ms: context.window.until_ms, quantity, cause });
                }
                if result.spans.len() + active.len() > MAX_SPANS { result.incomplete = Some(Incomplete::Budget {}); break; }
            }
            let loans = store::transfer_loans::adjustments(&private.pool, now).await?;
            let next_loan = loans.iter().filter_map(|loan| loan.next_ms).min();
            let mut current_offsets = BTreeMap::new();
            for loan in loans {
                if loan.unit_changed { result.incomplete = Some(Incomplete::UnsupportedUnit {}); continue; }
                current_offsets.insert(loan.record.clone(),loan.delta);
                let delta = store::exact::difference(loan.delta,loan_offsets.get(&loan.record).copied().unwrap_or_else(store::exact::zero))?;
                if delta.is_zero() {continue;}
                if let Some(mut old) = active.remove(&loan.record) {
                    let mut next = old.clone();
                    next.id = format!("loan:{}:{now}",loan.record);
                    next.from_ms = now.max(context.window.from_ms);
                    next.quantity.value = store::exact::sum_exact([next.quantity.value,delta])?;
                    next.cause = Cause::Timer {};
                    old.until_ms = now;
                    if old.until_ms > old.from_ms {result.spans.push(old);}
                    changed.insert(loan.record.clone());
                    active.insert(loan.record,next);
                }
            }
            loan_offsets = current_offsets;
            if result.incomplete.is_some() { break; }
            let blocked: bool = store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM karma_rule_application WHERE rowid > ? AND status = 'failed') OR EXISTS(SELECT 1 FROM karma_run WHERE rowid > ? AND status NOT IN ('succeeded', 'not-applicable'))").bind(application_position).bind(program_position).fetch_one(&private.pool).await?;
            let effects: bool = store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM transfer_delivery_outbox WHERE status IN ('queued', 'failed'))").fetch_one(&private.pool).await?;
            let effects = effects || database_effects.unsupported;
            if blocked || effects || database_effects.outcomes.iter().any(|effect| !effect.ok) { result.incomplete = Some(if effects { Incomplete::ExternalEffects {} } else { Incomplete::RuleFailure {} }); break; }
            if database_effects.pending { continue; }
            match step.next_at_ms.into_iter().chain(next_loan).min() {
                Some(next) if next <= context.window.until_ms => {
                    if next > base_ms { result.expires_ms = result.expires_ms.min(next); }
                    now = next.max(now);
                }
                _ => { complete = true; break; }
            }
        }
        if !complete && result.incomplete.is_none() { result.incomplete = Some(Incomplete::Budget {}); }
        let data_changed = store::projection::revision(&private.pool).await? != initial_revision;
        let schedule_origins = if data_changed {
            active.iter().filter(|(uid, _)| !existing_records.contains(*uid)).map(|(uid, span)| (uid.clone(), span.cause.clone())).collect()
        } else {
            std::collections::HashMap::new()
        };
        for mut span in active.into_values() {
            if !complete { span.until_ms = now; }
            if span.from_ms < span.until_ms && result.spans.len() < MAX_SPANS { result.spans.push(span); }
        }
        result.spans.retain(|span| changed.contains(span.record.as_str()));
        if data_changed {
            let final_records = store::records::read::<Option<String>>(
                &private.pool,
                store::records::RecordSelection::All,
                false,
            ).await?;
            schedule::manual(&private.pool, &final_records, context, &existing_records, &mut result.schedule, &schedule_origins).await?;
        }
        result.schedule.sort_by(|a, b| a.id.cmp(&b.id));
        result.schedule.dedup_by(|a, b| a.id == b.id);
        Ok::<_, EngineError>(())
    }).await;
    let close = crate::performance::Span::new("schedule-projection-close-snapshot-await");
    private.pool.close().await;
    drop(close);
    outcome?;
    finish_calculation(result)
}

fn finish_calculation(mut result: Calculated) -> Result<Calculated, EngineError> {
    result
        .spans
        .sort_by(|a, b| a.from_ms.cmp(&b.from_ms).then_with(|| a.id.cmp(&b.id)));
    result.schedule.sort_by(|a, b| {
        a.time
            .from_ms
            .cmp(&b.time.from_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut bytes = 0;
    let spans_limited = retain_payload_budget(&mut result.spans, &mut bytes)?;
    let schedule_limited = retain_payload_budget(&mut result.schedule, &mut bytes)?;
    if spans_limited || schedule_limited {
        result.incomplete = Some(Incomplete::Budget {});
    }
    Ok(result)
}

fn retain_payload_budget<T: serde::Serialize>(
    entries: &mut Vec<T>,
    bytes: &mut usize,
) -> Result<bool, EngineError> {
    let mut limited = false;
    let mut error = None;
    entries.retain(|entry| match nucleus::json::encoded_len(entry) {
        Ok(encoded_bytes)
            if encoded_bytes <= nucleus::projection::MAX_CACHE_BYTES.saturating_sub(*bytes) =>
        {
            *bytes += encoded_bytes;
            true
        }
        Ok(_) => {
            limited = true;
            false
        }
        Err(failure) => {
            error = Some(failure);
            false
        }
    });
    if let Some(error) = error {
        return Err(EngineError::Json(error));
    }
    Ok(limited)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn overlapping_writers_coalesce_revisions_and_publish_after_the_last_drop() {
        let engine = Engine::open_memory().await.unwrap();
        let first = engine.defer_projection();
        let second = engine.defer_projection();
        let now = nucleus::execution::now().timestamp_millis();
        let context = Context {
            actor: None,
            window: nucleus::projection::Window {
                from_ms: now,
                until_ms: now + 86_400_000,
                timezone: "UTC".into(),
            },
        };
        for _ in 0..8 {
            store::sqlx::query("UPDATE projection_source SET revision = revision + 1 WHERE id = 1")
                .execute(&engine.store.pool)
                .await
                .unwrap();
            engine.request_projection(context.clone()).await.unwrap();
        }
        let mut changed = engine.watch_query_changes();
        drop(first);
        tokio::task::yield_now().await;
        let revision = store::projection::revision(&engine.store.pool)
            .await
            .unwrap();
        {
            let queue = engine.projection.queue.lock().unwrap();
            assert!(queue.active.as_ref().unwrap().revision < revision);
            assert_eq!(queue.pending.as_ref().unwrap().0.revision, revision);
        }
        assert_eq!(
            engine.projection.metrics.snapshots.load(Ordering::Relaxed),
            0
        );
        drop(second);
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                changed.changed().await.unwrap();
                if store::projection::read(
                    &engine.store,
                    &context,
                    nucleus::execution::now().timestamp_millis(),
                )
                .await
                .unwrap()
                .is_some()
                {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(engine.projection.metrics.snapshots.load(Ordering::Relaxed) <= 1);
        assert!(engine.projection.queue.lock().unwrap().active.is_none());
    }

    #[tokio::test]
    async fn simulation_copies_match_across_the_memory_cutoff() {
        let source = store::Store::open_memory().await.unwrap();
        let original = source.state_hash().await.unwrap();
        let (memory, scratch) = private_snapshot(&source, MEMORY_IMAGE_LIMIT).await.unwrap();
        assert!(scratch.is_none());
        let (file, directory) = private_snapshot(&source, 0).await.unwrap();
        let path = directory.as_ref().unwrap().path().join("projection.sqlite");
        assert!(path.is_file());
        for copy in [memory, file] {
            assert_eq!(copy.state_hash().await.unwrap(), original);
            copy.pool.close().await;
        }
        drop(directory);
        assert!(!path.exists());
        source.pool.close().await;
    }

    #[tokio::test]
    async fn changing_sources_eventually_publish_a_current_reusable_forecast() {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            let engine = Engine::open_memory().await.unwrap();
            let now = nucleus::execution::now().timestamp_millis();
            let context = Context {
                actor: None,
                window: nucleus::projection::Window {
                    from_ms: now,
                    until_ms: now + 86_400_000,
                    timezone: "UTC".into(),
                },
            };
            let mut changes = engine.watch_query_changes();
            for _ in 0..3 {
                store::sqlx::query(
                    "UPDATE projection_source SET revision = revision + 1 WHERE id = 1",
                )
                .execute(&engine.store.pool)
                .await
                .unwrap();
                engine.request_projection(context.clone()).await.unwrap();
            }
            loop {
                changes.changed().await.unwrap();
                if store::projection::read(
                    &engine.store,
                    &context,
                    nucleus::execution::now().timestamp_millis(),
                )
                .await
                .unwrap()
                .is_some()
                {
                    break;
                }
                engine.request_projection(context.clone()).await.unwrap();
            }
            let snapshots = engine.projection.metrics.snapshots.load(Ordering::Relaxed);
            let hits = engine.projection.metrics.hits.load(Ordering::Relaxed);
            engine.request_projection(context).await.unwrap();
            assert_eq!(
                engine.projection.metrics.snapshots.load(Ordering::Relaxed),
                snapshots
            );
            assert_eq!(
                engine.projection.metrics.hits.load(Ordering::Relaxed),
                hits + 1
            );
            engine.store.pool.close().await;
        })
        .await
        .expect("The final forecast must become current without polling or another source edit");
    }

    fn request(revision: i64) -> Request {
        Request {
            revision,
            context: Context {
                actor: None,
                window: nucleus::projection::Window {
                    from_ms: 1_800_000_000_000,
                    until_ms: 1_800_086_400_000,
                    timezone: "UTC".into(),
                },
            },
        }
    }

    fn forecast(request: &Request, expires_ms: i64) -> Calculated {
        Calculated {
            source_revision: request.revision,
            expires_ms,
            incomplete: None,
            spans: Vec::new(),
            schedule: Vec::new(),
        }
    }

    #[tokio::test]
    async fn expired_calculations_preserve_a_current_window_and_respect_supersession() {
        let engine = Engine::open_memory().await.unwrap();
        let store = &engine.store;
        let request = request(store::projection::revision(&store.pool).await.unwrap());
        let base = request.context.window.from_ms;
        let clock = Execution::new([4; 32], base).unwrap();
        let publish =
            |expires| publish_result(store, &request, base, Ok(forecast(&request, expires)));
        assert_eq!(
            clock.scope(publish(base + 60_000)).await,
            Publication::Current(base + 60_000)
        );
        let writer = store.pool.acquire().await.unwrap();
        let waiting = clock.scope(publish(base + 1_000));
        tokio::pin!(waiting);
        assert!(futures::poll!(&mut waiting).is_pending());
        clock.set_time(base + 1_000).unwrap();
        drop(writer);
        assert_eq!(waiting.await, Publication::Retry);
        clock.set_time(base + 2_000).unwrap();
        assert_eq!(clock.scope(publish(base + 1_000)).await, Publication::Retry);
        assert_eq!(
            store::projection::cached_until(store, &request.context, base + 2_000)
                .await
                .unwrap(),
            Some(base + 60_000)
        );
        store::sqlx::query("UPDATE projection_source SET revision = revision + 1 WHERE id = 1")
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(
            clock.scope(publish(base + 1_000)).await,
            Publication::Superseded
        );
    }

    #[tokio::test]
    async fn publication_failure_coalesces_refreshes_until_the_source_changes() {
        let engine = Engine::open_memory().await.unwrap();
        let store = &engine.store;
        let config =
            crate::karma_runtime::KarmaDeadlineDirectorConfig::for_host("projection".into())
                .unwrap();
        store::projection::set_runtime(&store.pool, config.projection_identity().unwrap().as_str())
            .await
            .unwrap();
        let request = request(store::projection::revision(&store.pool).await.unwrap());
        let base = request.context.window.from_ms;
        let clock = Execution::new([5; 32], base).unwrap();
        store::sqlx::query(
            "CREATE TRIGGER block_forecast BEFORE INSERT ON projection_window
            BEGIN SELECT RAISE(ABORT, 'publication denied'); END",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        let computed = Ok(forecast(&request, base + 60_000));
        assert_eq!(
            clock
                .scope(publish_result(store, &request, base, computed))
                .await,
            Publication::Retry
        );
        assert!(
            store::projection::cached_until(store, &request.context, base)
                .await
                .unwrap()
                .is_none()
        );
        let queue = &engine.projection.queue;
        queue.lock().unwrap().active = Some(request.clone());
        let retry = defer_retry(queue, &engine.projection.revision_changed, request.revision);
        tokio::pin!(retry);
        assert!(futures::poll!(&mut retry).is_pending());
        let mut wider = request.context.clone();
        wider.window.until_ms += 1_000;
        clock.scope(engine.request_projection(wider)).await.unwrap();
        assert!(futures::poll!(&mut retry).is_pending());
        store::sqlx::query("UPDATE projection_source SET revision = revision + 1 WHERE id = 1")
            .execute(&store.pool)
            .await
            .unwrap();
        clock
            .scope(engine.request_projection(request.context.clone()))
            .await
            .unwrap();
        assert!(futures::poll!(&mut retry).is_ready());
        assert_eq!(
            queue.lock().unwrap().pending.as_ref().unwrap().0.revision,
            request.revision + 1
        );
    }

    #[test]
    fn superseded_replacements_progress_without_refreshing_unchanged_results() {
        let queue = Mutex::new(Queue {
            active: Some(request(1)),
            pending: None,
        });
        let (changed, mut subscriber) = tokio::sync::watch::channel(crate::QueryChanges::default());
        for revision in 2..=4 {
            let mut next = request(revision);
            next.context.window.until_ms += revision * 60_000;
            next.context.window.timezone = "America/Sao_Paulo".into();
            let config = crate::karma_runtime::KarmaDeadlineDirectorConfig::for_host(format!(
                "forecast-{revision}"
            ))
            .unwrap();
            let identity = config.projection_identity().unwrap();
            queue.lock().unwrap().pending = Some((next.clone(), config));
            let (running, config) = finish_request(&queue, true, &changed).unwrap();
            assert!(running == next);
            assert_eq!(config.projection_identity().unwrap(), identity);
            assert!(queue.lock().unwrap().active.as_ref() == Some(&next));
            assert!(queue.lock().unwrap().pending.is_none());
            assert!(!subscriber.has_changed().unwrap());
        }
        assert!(finish_request(&queue, false, &changed).is_none());
        assert!(queue.lock().unwrap().active.is_none());
        assert!(subscriber.has_changed().unwrap());
        assert_eq!(
            *subscriber.borrow_and_update(),
            crate::QueryChanges {
                general: 0,
                projection: 1
            }
        );
    }

    #[test]
    fn last_superseded_request_wakes_subscribers_for_a_fresh_retry() {
        let queue = Mutex::new(Queue {
            active: Some(request(1)),
            pending: None,
        });
        let (changed, mut subscriber) = tokio::sync::watch::channel(crate::QueryChanges::default());
        assert!(finish_request(&queue, true, &changed).is_none());
        assert!(queue.lock().unwrap().active.is_none());
        assert!(subscriber.has_changed().unwrap());
        assert_eq!(
            *subscriber.borrow_and_update(),
            crate::QueryChanges {
                general: 0,
                projection: 1
            }
        );
        queue.lock().unwrap().active = Some(request(2));
        assert!(finish_request(&queue, false, &changed).is_none());
        assert!(subscriber.has_changed().unwrap());
        assert_eq!(
            *subscriber.borrow_and_update(),
            crate::QueryChanges {
                general: 0,
                projection: 2
            }
        );
    }

    #[test]
    fn non_superseded_results_notify_while_replacement_work_remains() {
        let config =
            crate::karma_runtime::KarmaDeadlineDirectorConfig::for_host("next".into()).unwrap();
        let queue = Mutex::new(Queue {
            active: Some(request(1)),
            pending: Some((request(2), config)),
        });
        let (changed, mut subscriber) = tokio::sync::watch::channel(crate::QueryChanges::default());
        assert!(finish_request(&queue, false, &changed).is_some());
        assert!(queue.lock().unwrap().active.as_ref() == Some(&request(2)));
        assert!(subscriber.has_changed().unwrap());
        assert_eq!(
            *subscriber.borrow_and_update(),
            crate::QueryChanges {
                general: 0,
                projection: 1
            }
        );
        assert!(finish_request(&queue, false, &changed).is_none());
        assert!(subscriber.has_changed().unwrap());
        assert_eq!(
            *subscriber.borrow_and_update(),
            crate::QueryChanges {
                general: 0,
                projection: 2
            }
        );
    }

    #[tokio::test]
    async fn forecast_expiry_notifies_the_same_scoped_subscribers() {
        let expiry = Arc::new(Mutex::new(None));
        let (changed, mut subscriber) = tokio::sync::watch::channel(crate::QueryChanges::default());
        arm_expiry(
            &expiry,
            nucleus::execution::now().timestamp_millis() - 1,
            changed,
        );
        tokio::time::timeout(std::time::Duration::from_secs(1), subscriber.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            *subscriber.borrow_and_update(),
            crate::QueryChanges {
                general: 0,
                projection: 1
            }
        );
        let task = expiry.lock().unwrap().take().unwrap().1;
        task.await.unwrap();
    }

    #[test]
    fn projection_budget_counts_json_escaping_and_preserves_entries_that_fit() {
        let mut entries = vec![
            "\\".repeat(nucleus::projection::MAX_CACHE_BYTES / 2),
            "available".into(),
        ];
        let mut bytes = 0;
        assert!(retain_payload_budget(&mut entries, &mut bytes).unwrap());
        assert_eq!(entries, vec!["available"]);
        assert_eq!(bytes, serde_json::to_vec("available").unwrap().len());
        let mut entries = vec!["fits".to_owned()];
        assert!(!retain_payload_budget(&mut entries, &mut bytes).unwrap());
        assert_eq!(entries, vec!["fits"]);
        assert!(bytes <= nucleus::projection::MAX_CACHE_BYTES);
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleCommit {
    rule: String,
    revision: u64,
    event: String,
    intended_at: String,
    consequence: u32,
}

fn boundary(error: nucleus::karma::KarmaBoundaryError) -> EngineError {
    EngineError::Consequence(error.to_string())
}

pub async fn entry_cause(
    pool: &store::sqlx::SqlitePool,
    fact: &str,
) -> Result<Option<Cause>, EngineError> {
    let row: Option<(String, String, i64, String, Option<String>, String)> = store::sqlx::query_as(
        "SELECT a.event_id, a.rule_uid, a.rule_revision, a.intended_at, a.frequency_uid, e.request_id
         FROM entry_revision r JOIN effect_queue e ON e.request_id = r.request_id
         JOIN karma_rule_application a ON a.rule_uid = json_extract(e.payload, '$.rule')
             AND a.rule_revision = json_extract(e.payload, '$.revision')
         WHERE r.fact_uid = ? AND substr(e.request_id, 1, length(a.event_id || ':' || a.rule_uid || ':' || a.rule_revision || ':'))
             = a.event_id || ':' || a.rule_uid || ':' || a.rule_revision || ':'"
    ).bind(fact).fetch_optional(pool).await?;
    row.map(
        |(event_id, rule_uid, revision, intended_at, frequency, request)| {
            let invalid = |error: String| EngineError::Consequence(error);
            let consequence = request
                .rsplit(':')
                .next()
                .unwrap_or("")
                .parse::<u32>()
                .map_err(|error| invalid(error.to_string()))?;
            Ok(Cause::Rule {
                occurrence: RuleOccurrence {
                    event_id,
                    rule_uid,
                    revision: revision
                        .try_into()
                        .map_err(|error: std::num::TryFromIntError| invalid(error.to_string()))?,
                    intended_at_ms: Some(
                        chrono::DateTime::parse_from_rfc3339(&intended_at)
                            .map_err(|error| invalid(error.to_string()))?
                            .timestamp_millis(),
                    ),
                    frequency: frequency
                        .map(|uid| TypedUid::new(ReferenceKind::Frequency, uid))
                        .transpose()
                        .map_err(boundary)?,
                },
                consequence,
            })
        },
    )
    .transpose()
}
