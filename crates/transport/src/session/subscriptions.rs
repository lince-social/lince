//! Protein subscriptions: evaluation chosen by the dependency index, retained
//! results, whole-row and revisioned delivery.
//!
//! Every subscription keeps the last result computed for it as a
//! [`ResultSet`]. A change is first compared with each query's
//! [`Footprint`]: a query the change cannot affect is not evaluated; a query
//! whose membership and order cannot change re-reads only the changed rows; any
//! other query runs again. A whole-row subscriber (`subscribe`) receives the
//! new rows when the result changed; a revisioned subscriber (`watch`) receives
//! what its [`Feed`] makes of the new result. A paused or lagging revisioned
//! subscription is not evaluated at all: it is marked stale and evaluated once
//! when it can send again.

use std::{
    collections::HashMap,
    sync::Arc,
};

use engine::{
    Engine,
    action_intent::ActionIntentSession,
    performance::{Span, add},
};
use nucleus::{
    Fact,
    rows::{Arrange, BACKLOG_CHANGES, Demand, Feed, Output, ResultSet, identity},
    sync::{Activity, Direction, Instance, Outcome, Summary, Update},
};
#[cfg(feature = "measure")]
use protein::FactChanges;
#[cfg(feature = "measure")]
use std::collections::HashSet;
use protein::{
    Predicate, Protein, ProteinError, Source,
    dependencies::{Change, Effect, Footprint, TitleOrder},
    depends_on_forecast, error_code, is_ephemeral, uses_signer,
};
use serde_json::{Value, from_value};

use super::{Session, session_denied};
use crate::ServerMessage;

const MAX_SUBSCRIPTIONS: usize = 64;
pub(super) const MAX_SUBSCRIPTION_ID_BYTES: usize = 512;
type Rows = Arc<Vec<Value>>;

/// A query as subscriptions share it: the Protein as executed, the
/// arrangement applied to its result, and its footprint.
#[derive(Debug)]
pub(super) struct Query {
    protein: Protein,
    arrange: Option<Arrange>,
    footprint: Footprint,
}

impl Query {
    fn new(protein: Protein, arrange: Option<Arrange>, subject: Option<&str>) -> Self {
        let arrange = arrange.filter(Arrange::is_active);
        let protein = executed(protein, arrange.as_ref());
        let mut footprint = Footprint::of(&protein, subject);
        if let Some(arrange) = &arrange {
            footprint = footprint.ordered_by(arrange.fields());
        }
        Self {
            protein,
            arrange,
            footprint,
        }
    }

    fn matches(&self, protein: &Protein, arrange: Option<&Arrange>) -> bool {
        let arrange = arrange.filter(|arrange| arrange.is_active());
        self.arrange.as_ref() == arrange
            && match arrange {
                None => self.protein == *protein,
                Some(arrange) => self.protein == executed(protein.clone(), Some(arrange)),
            }
    }
}

/// The Protein as executed: an arranged query must return the fields its
/// arrangement reads.
fn executed(mut protein: Protein, arrange: Option<&Arrange>) -> Protein {
    if let (Some(arrange), Some(fields)) = (arrange, &mut protein.fields) {
        for field in arrange.fields() {
            if !fields.iter().any(|present| present == field) {
                fields.push(field.to_string());
            }
        }
    }
    protein
}

pub(super) struct Subscription {
    query: Arc<Query>,
    /// The last result computed; stale while `stale` is set.
    pub(super) result: Option<ResultSet>,
    /// A change that could affect the result was not evaluated.
    stale: bool,
    /// `None` for a whole-row subscriber.
    feed: Option<Feed>,
    #[cfg(debug_assertions)]
    adapter: Adapter,
}

impl Subscription {
    fn new(query: Arc<Query>, result: Option<ResultSet>, feed: Option<Feed>) -> Self {
        Self {
            query,
            result,
            stale: false,
            feed,
            #[cfg(debug_assertions)]
            adapter: Adapter::default(),
        }
    }

    /// Reports whether a new result would be delivered now.
    fn wants_evaluation(&self) -> bool {
        self.feed.as_ref().is_none_or(Feed::is_open)
    }
}

/// In builds with debug assertions, every whole-row delivery is also sent
/// through a revisioned feed and replayed into a mirror, which must rebuild
/// exactly the rows delivered: every test of whole-row consumers is also a
/// test of the revisioned chain.
#[cfg(debug_assertions)]
#[derive(Default)]
struct Adapter {
    chain: Option<(Feed, nucleus::rows::Mirror)>,
}

#[cfg(debug_assertions)]
impl Adapter {
    fn check(&mut self, set: &ResultSet) {
        let (feed, mirror) = self.chain.get_or_insert_with(|| {
            (
                Feed::new(Demand::everything()),
                nucleus::rows::Mirror::new(),
            )
        });
        let Some(output) = feed.offer(set) else {
            assert_eq!(mirror.values().as_deref(), Some(set.rows().as_slice()));
            return;
        };
        match &output {
            Output::Snapshot(snapshot) => mirror.apply_snapshot(snapshot),
            Output::Delta(delta) => mirror
                .apply_delta(delta)
                .expect("the revisioned chain applies without a gap"),
        }
        feed.acknowledge(output.revision());
        assert_eq!(
            mirror.values().as_deref(),
            Some(set.rows().as_slice()),
            "the revisioned chain rebuilds the delivered rows"
        );
    }

    fn reset(&mut self) {
        self.chain = None;
    }
}

/// Counts of how subscriptions met changes, for measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryRuns {
    /// Queries run in full.
    pub full: u64,
    /// Queries that re-read only changed rows.
    pub rows: u64,
    /// Subscriptions a change could not affect.
    pub unaffected: u64,
    /// Affected subscriptions left stale because nothing could be sent.
    pub deferred: u64,
    /// Queries the invalidation rule before the dependency index would have
    /// run for the same changes (aliases counted once per pass, as they ran).
    #[cfg(feature = "measure")]
    pub baseline: u64,
}

#[derive(Clone, Copy)]
pub(super) enum SubscriptionChange<'a> {
    All,
    Facts(&'a [Fact]),
    Projection,
    Ephemeral,
}

struct QueryScope<'a> {
    engine: &'a Engine,
    subject: Option<&'a str>,
    action_intent: Option<&'a ActionIntentSession>,
    connection_id: &'a str,
}

/// An evaluated result, or the message and code of its failure.
type Evaluated = Result<ResultSet, (String, Option<String>)>;

impl Session {
    /// How subscriptions met changes since the session started.
    pub fn query_runs(&self) -> QueryRuns {
        self.query_runs
    }

    pub(super) async fn update_subscriptions(
        &mut self,
        change: SubscriptionChange<'_>,
        full_snapshot: bool,
    ) -> Vec<ServerMessage> {
        let _batch = Span::new("cell-query-batch-await");
        if self.subscriptions.is_empty() {
            return Vec::new();
        }
        let scope = QueryScope {
            engine: &self.engine,
            subject: self.subject.as_deref(),
            action_intent: self.action_intent.ready(),
            connection_id: &self.connection_id,
        };
        let selection = Span::new("cell-query-invalidation");
        let facts = match change {
            SubscriptionChange::Facts(facts) => Some(Change::of_facts(facts)),
            _ => None,
        };
        #[cfg(feature = "measure")]
        let before = match change {
            SubscriptionChange::Facts(facts) => Some(FactChanges::new(facts, scope.subject)),
            _ => None,
        };
        let mut affected = Vec::new();
        #[cfg(feature = "measure")]
        let mut baseline_runs = HashSet::new();
        for (id, subscription) in &self.subscriptions {
            let protein = &subscription.query.protein;
            let (baseline, effect) = match (change, &facts) {
                (SubscriptionChange::All, _) => (true, Effect::Full),
                (SubscriptionChange::Facts(_), Some(change)) => {
                    let effect = if is_ephemeral(protein) {
                        Effect::None
                    } else if subscription.stale || subscription.result.is_none() {
                        Effect::Full
                    } else {
                        let result = subscription.result.as_ref();
                        subscription.query.footprint.effect(change, |record| {
                            result.is_some_and(|set| set.contains(record))
                        })
                    };
                    #[cfg(feature = "measure")]
                    let baseline = before
                        .as_ref()
                        .is_some_and(|before| before.affects(protein));
                    #[cfg(not(feature = "measure"))]
                    let baseline = false;
                    (baseline, effect)
                }
                (SubscriptionChange::Projection, _) => {
                    let affected = depends_on_forecast(protein);
                    (affected, if affected { Effect::Full } else { Effect::None })
                }
                (SubscriptionChange::Ephemeral, _) => {
                    let affected = is_ephemeral(protein);
                    (affected, if affected { Effect::Full } else { Effect::None })
                }
                (SubscriptionChange::Facts(_), None) => (true, Effect::Full),
            };
            #[cfg(feature = "measure")]
            if baseline {
                baseline_runs.insert(Arc::as_ptr(&subscription.query).addr());
            }
            #[cfg(not(feature = "measure"))]
            let _ = baseline;
            if effect == Effect::None {
                self.query_runs.unaffected += 1;
                add("cell-query-unaffected", 1);
            } else {
                affected.push((id.clone(), effect));
            }
        }
        drop(selection);
        #[cfg(feature = "measure")]
        {
            self.query_runs.baseline += baseline_runs.len() as u64;
        }
        self.epoch += 1;
        let epoch = self.epoch;
        let mut out = Vec::with_capacity(affected.len());
        let mut evaluated: HashMap<usize, Evaluated> = HashMap::with_capacity(affected.len());
        for (id, effect) in affected {
            let Some(subscription) = self.subscriptions.get_mut(&id) else {
                continue;
            };
            if !subscription.wants_evaluation() {
                subscription.stale = true;
                self.query_runs.deferred += 1;
                add("cell-query-deferred", 1);
                continue;
            }
            let key = Arc::as_ptr(&subscription.query).addr();
            let ephemeral = matches!(change, SubscriptionChange::Ephemeral);
            if let Some(shared) = evaluated.get(&key) {
                let shared = shared.clone();
                add("cell-query-batch-reuses", 1);
                if let (Ok(set), false) = (&shared, ephemeral) {
                    scope.record(&id, set.rows()).await;
                }
                out.extend(deliver(&id, subscription, shared, full_snapshot));
                continue;
            }
            let reread = match &effect {
                Effect::Rows(records) => Some((records.as_slice(), None)),
                Effect::Place(records, order) => Some((records.as_slice(), Some(*order))),
                Effect::None | Effect::Full => None,
            };
            let result = match (reread, ephemeral) {
                (Some((records, order)), false) => {
                    match scope.reread(subscription, records, order, epoch).await {
                        Ok(Some(set)) => {
                            self.query_runs.rows += 1;
                            scope.record(&id, set.rows()).await;
                            Ok(set)
                        }
                        Ok(None) => {
                            self.query_runs.full += 1;
                            scope.evaluate(&id, &subscription.query, epoch).await
                        }
                        Err(error) => Err(error),
                    }
                }
                (_, ephemeral) => {
                    self.query_runs.full += 1;
                    if ephemeral {
                        scope.evaluate_plain(&subscription.query, epoch).await
                    } else {
                        scope.evaluate(&id, &subscription.query, epoch).await
                    }
                }
            };
            let result = result.map_err(|error| (error.to_string(), error_code(&error)));
            if result.is_ok() {
                evaluated.insert(key, result.clone());
            }
            out.extend(deliver(&id, subscription, result, full_snapshot));
        }
        out
    }

    pub(super) fn clear_subscription_rows(&mut self) {
        for subscription in self.subscriptions.values_mut() {
            subscription.result = None;
            if let Some(feed) = &mut subscription.feed {
                feed.resync();
            }
            #[cfg(debug_assertions)]
            subscription.adapter.reset();
        }
    }

    fn admit(&self, id: &str) -> bool {
        id.len() <= MAX_SUBSCRIPTION_ID_BYTES
            && !self.workspace_subscriptions.contains_key(id)
            && (self.subscriptions.len() < MAX_SUBSCRIPTIONS || self.subscriptions.contains_key(id))
    }

    /// The shared query for a Protein and an arrangement: an alias of an
    /// existing subscription's query when one matches.
    fn query_for(&self, protein: Protein, arrange: Option<Arrange>) -> Arc<Query> {
        self.subscriptions
            .values()
            .find(|subscription| subscription.query.matches(&protein, arrange.as_ref()))
            .map(|subscription| Arc::clone(&subscription.query))
            .unwrap_or_else(|| Arc::new(Query::new(protein, arrange, self.subject.as_deref())))
    }

    /// A result computed for `query` that an alias already retains and that
    /// equals `set`, so that aliases share one allocation.
    fn shared_result(&self, query: &Arc<Query>, set: ResultSet) -> ResultSet {
        self.subscriptions
            .values()
            .filter(|subscription| Arc::ptr_eq(&subscription.query, query))
            .filter_map(|subscription| subscription.result.as_ref())
            .find(|previous| previous.same(&set))
            .cloned()
            .unwrap_or(set)
    }

    pub(super) async fn subscribe(&mut self, id: String, protein: Protein) -> Vec<ServerMessage> {
        if !self.admit(&id) {
            return vec![session_denied("subscription limit")];
        }
        let query = self.query_for(protein, None);
        self.epoch += 1;
        let scope = self.scope();
        match scope.evaluate(&id, &query, self.epoch).await {
            Ok(set) => {
                let set = self.shared_result(&query, set);
                let message = ServerMessage::Snapshot {
                    id: id.clone(),
                    rows: Arc::clone(set.rows()),
                };
                let subscription = Subscription::new(query, Some(set), None);
                #[cfg(debug_assertions)]
                let subscription = {
                    let mut subscription = subscription;
                    if let Some(set) = &subscription.result {
                        subscription.adapter.check(set);
                    }
                    subscription
                };
                self.subscriptions.insert(id, subscription);
                vec![message]
            }
            Err(error) => {
                if let Some(subscription) = self.subscriptions.get_mut(&id) {
                    subscription.result = None;
                }
                vec![ServerMessage::Error {
                    id,
                    message: error.to_string(),
                    code: error_code(&error),
                }]
            }
        }
    }

    pub(super) async fn watch(
        &mut self,
        id: String,
        protein: Protein,
        demand: Demand,
        arrange: Option<Arrange>,
    ) -> Vec<ServerMessage> {
        if !self.admit(&id) {
            return vec![session_denied("subscription limit")];
        }
        let query = self.query_for(protein, arrange);
        let mut subscription = Subscription::new(query, None, Some(Feed::new(demand)));
        subscription.stale = true;
        self.subscriptions.insert(id.clone(), subscription);
        self.pump(&id).await
    }

    pub(super) async fn set_demand(&mut self, id: String, demand: Demand) -> Vec<ServerMessage> {
        let Some(feed) = self.feed(&id) else {
            return vec![not_watched(id)];
        };
        if !feed.set_demand(demand) {
            return Vec::new();
        }
        let sent = self.pump(&id).await;
        if sent.is_empty()
            && let Some(subscription) = self.subscriptions.get_mut(&id)
            && subscription
                .feed
                .as_ref()
                .is_some_and(|feed| !feed.is_open())
        {
            subscription.stale = true;
        }
        sent
    }

    pub(super) async fn rearrange(
        &mut self,
        id: String,
        arrange: Option<Arrange>,
    ) -> Vec<ServerMessage> {
        let Some(subscription) = self.subscriptions.get(&id) else {
            return vec![not_watched(id)];
        };
        if subscription.feed.is_none() {
            return vec![not_watched(id)];
        }
        let protein = subscription.query.protein.clone();
        let query = self.query_for(protein, arrange);
        if let Some(subscription) = self.subscriptions.get_mut(&id) {
            if Arc::ptr_eq(&subscription.query, &query) {
                return Vec::new();
            }
            subscription.query = query;
            subscription.stale = true;
        }
        self.pump(&id).await
    }

    /// Records the consumer's progress. When the backlog has drained to half
    /// the bound and changes were held back meanwhile (the feed lagged, or
    /// the query was left stale), answers with one catch-up.
    pub(super) async fn acknowledge(&mut self, id: String, revision: u64) -> Vec<ServerMessage> {
        let Some(subscription) = self.subscriptions.get_mut(&id) else {
            return vec![not_watched(id)];
        };
        let stale = subscription.stale;
        let Some(feed) = subscription.feed.as_mut() else {
            return vec![not_watched(id)];
        };
        let lagged = feed.acknowledge(revision);
        if lagged || (stale && feed.is_live() && feed.outstanding() <= BACKLOG_CHANGES / 2) {
            add("cell-query-catch-ups", 1);
            self.pump(&id).await
        } else {
            Vec::new()
        }
    }

    pub(super) async fn resync(&mut self, id: String) -> Vec<ServerMessage> {
        let Some(feed) = self.feed(&id) else {
            return vec![not_watched(id)];
        };
        feed.resync();
        self.pump(&id).await
    }

    fn feed(&mut self, id: &str) -> Option<&mut Feed> {
        self.subscriptions.get_mut(id)?.feed.as_mut()
    }

    fn scope(&self) -> QueryScope<'_> {
        QueryScope {
            engine: &self.engine,
            subject: self.subject.as_deref(),
            action_intent: self.action_intent.ready(),
            connection_id: &self.connection_id,
        }
    }

    /// Sends a revisioned subscription what it is owed now, evaluating its
    /// query first when its result is stale.
    async fn pump(&mut self, id: &str) -> Vec<ServerMessage> {
        let Some(subscription) = self.subscriptions.get(id) else {
            return Vec::new();
        };
        if !subscription.feed.as_ref().is_some_and(Feed::is_open) {
            return Vec::new();
        }
        if subscription.stale || subscription.result.is_none() {
            let query = Arc::clone(&subscription.query);
            self.epoch += 1;
            self.query_runs.full += 1;
            let result = self.scope().evaluate(id, &query, self.epoch).await;
            let result = match result {
                Ok(set) => Ok(self.shared_result(&query, set)),
                Err(error) => Err((error.to_string(), error_code(&error))),
            };
            let Some(subscription) = self.subscriptions.get_mut(id) else {
                return Vec::new();
            };
            return deliver(id, subscription, result, false)
                .into_iter()
                .collect();
        }
        let Some(subscription) = self.subscriptions.get_mut(id) else {
            return Vec::new();
        };
        let (Some(feed), Some(set)) = (&mut subscription.feed, &subscription.result) else {
            return Vec::new();
        };
        feed.offer(set)
            .map(|output| message(id, output))
            .into_iter()
            .collect()
    }

    /// Reports whether nearby or collaborative updates still need periodic polling.
    pub fn has_ephemeral_subscriptions(&self) -> bool {
        self.has_joined_documents()
            || self
                .subscriptions
                .values()
                .any(|subscription| is_ephemeral(&subscription.query.protein))
    }

    pub(super) async fn subscribe_saved(&mut self, id: String, name: &str) -> Vec<ServerMessage> {
        let protein = match load_saved(&self.engine, name).await {
            Ok(protein) => protein,
            Err(e) => {
                if let Some(subscription) = self.subscriptions.get_mut(&id) {
                    subscription.result = None;
                }
                return vec![ServerMessage::Error {
                    id,
                    message: e,
                    code: None,
                }];
            }
        };
        self.subscribe(id, protein).await
    }
}

/// Records a new result for a subscription and produces what its consumer is
/// owed: whole rows when they changed (or always, for a full snapshot), or the
/// feed's next message.
fn deliver(
    id: &str,
    subscription: &mut Subscription,
    result: Evaluated,
    full_snapshot: bool,
) -> Option<ServerMessage> {
    let set = match result {
        Ok(set) => set,
        Err((message, code)) => {
            subscription.result = None;
            #[cfg(debug_assertions)]
            subscription.adapter.reset();
            return Some(ServerMessage::Error {
                id: id.to_string(),
                message,
                code,
            });
        }
    };
    subscription.stale = false;
    let changed = match &subscription.result {
        Some(previous) if previous.same(&set) => false,
        _ => {
            subscription.result = Some(set);
            true
        }
    };
    let set = subscription.result.as_ref()?;
    match &mut subscription.feed {
        Some(feed) => feed.offer(set).map(|output| message(id, output)),
        None => {
            #[cfg(debug_assertions)]
            subscription.adapter.check(set);
            if full_snapshot || changed {
                Some(ServerMessage::Update {
                    id: id.to_string(),
                    rows: Arc::clone(set.rows()),
                })
            } else {
                add("cell-query-results-unchanged", 1);
                None
            }
        }
    }
}

fn message(id: &str, output: Output) -> ServerMessage {
    match output {
        Output::Snapshot(snapshot) => ServerMessage::RowSnapshot {
            id: id.to_string(),
            snapshot: Arc::new(snapshot),
        },
        Output::Delta(delta) => ServerMessage::RowDelta {
            id: id.to_string(),
            delta: Arc::new(delta),
        },
    }
}

fn not_watched(id: String) -> ServerMessage {
    ServerMessage::Error {
        id,
        message: "No revisioned subscription has this id".into(),
        code: Some("subscription_unknown".into()),
    }
}

impl QueryScope<'_> {
    /// Runs the query and arranges its result, recording the run in the
    /// sync activity history.
    async fn evaluate(
        &self,
        id: &str,
        query: &Query,
        epoch: u64,
    ) -> Result<ResultSet, ProteinError> {
        let rows = self.execute_sync(id, &query.protein).await?;
        Ok(arranged(query, rows, epoch))
    }

    /// Runs the query and arranges its result without recording it.
    async fn evaluate_plain(&self, query: &Query, epoch: u64) -> Result<ResultSet, ProteinError> {
        let rows = self.execute(&query.protein).await?;
        Ok(arranged(query, Arc::new(rows), epoch))
    }

    /// Re-reads only the rows of the given Records and puts them in place:
    /// where they were, or where `order` puts them when their titles may have
    /// changed. `None` means the rows did not come back as expected; the
    /// caller then runs the whole query.
    async fn reread(
        &self,
        subscription: &Subscription,
        records: &[String],
        order: Option<TitleOrder>,
        epoch: u64,
    ) -> Result<Option<ResultSet>, ProteinError> {
        let Some(previous) = subscription.result.as_ref() else {
            return Ok(None);
        };
        let mut protein = subscription.query.protein.clone();
        protein.filter.push(match records {
            [record] => Predicate::UidEq(record.clone()),
            records => Predicate::Any(records.iter().cloned().map(Predicate::UidEq).collect()),
        });
        add("cell-query-rereads", 1);
        let rows = self.execute(&protein).await?;
        if rows.len() != records.len() {
            return Ok(None);
        }
        let mut replacements = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(position) = identity(&row).and_then(|record| previous.position_of(record))
            else {
                return Ok(None);
            };
            replacements.push((position, row));
        }
        Ok(match order {
            None => previous.replaced(replacements, epoch),
            Some(order) => placed(previous, replacements, order, epoch),
        })
    }

    async fn execute_sync(&self, id: &str, protein: &Protein) -> Result<Rows, ProteinError> {
        self.recorded(id, async { self.execute(protein).await.map(Arc::new) })
            .await
    }

    /// Records a subscription's refresh in the sync activity history when its
    /// result came from a shared evaluation or a re-read of rows.
    async fn record(&self, id: &str, rows: &Rows) {
        let rows = Arc::clone(rows);
        let _ = self.recorded(id, async { Ok(rows) }).await;
    }

    async fn recorded(
        &self,
        id: &str,
        work: impl Future<Output = Result<Rows, ProteinError>>,
    ) -> Result<Rows, ProteinError> {
        self.engine
            .sync_service
            .run(
                &self.engine.store,
                Activity {
                    instance: Instance::interface(self.connection_id, id),
                    direction: Direction::Outgoing,
                    update: Update::Full,
                },
                work,
                |rows| {
                    let mut summary = Summary::new(Outcome::Refreshed, rows.len());
                    summary.subjects = rows
                        .iter()
                        .filter_map(|row| row.get("uid").and_then(Value::as_str).map(str::to_owned))
                        .take(32)
                        .collect();
                    summary
                },
            )
            .await
    }

    async fn execute(&self, protein: &Protein) -> Result<Vec<Value>, ProteinError> {
        let _query = Span::new("cell-query-execute-await");
        let _source = Span::new(match protein.source {
            Source::Record => "cell-query-record-await",
            Source::Promise => "cell-query-promise-await",
            Source::Decision => "cell-query-decision-await",
            Source::Fact => "cell-query-fact-await",
            Source::Concept => "cell-query-concept-await",
            Source::Lingua => "cell-query-lingua-await",
            Source::Assertion => "cell-query-assertion-await",
            Source::Transfer => "cell-query-transfer-await",
            Source::TransferSettlementPreview => "cell-query-transfer-settlement-preview-await",
            Source::TransferBulkCompletionPreview => {
                "cell-query-transfer-bulk-completion-preview-await"
            }
            Source::Auth => "cell-query-auth-await",
            Source::Karma => "cell-query-karma-await",
            Source::KarmaRule => "cell-query-karma-rule-await",
            Source::Timeline => "cell-query-timeline-await",
            Source::Calendar => "cell-query-calendar-await",
            Source::Schedule => "cell-query-schedule-await",
            Source::Entry => "cell-query-entry-await",
            Source::Frequency => "cell-query-frequency-await",
            Source::Recurrence => "cell-query-recurrence-await",
            Source::Nearby => "cell-query-nearby-await",
        });
        add("cell-queries", 1);
        if depends_on_forecast(protein) {
            let _projection = Span::new("cell-query-projection-request-await");
            let context = protein::calendar::context(protein, self.subject)?;
            self.engine
                .request_projection(context)
                .await
                .map_err(|error| store::StoreError::Protocol(error.to_string()))?;
        }
        let signer_actor = if uses_signer(protein) {
            let _signer = Span::new("cell-query-signer-context-await");
            add("cell-query-signer-lookups", 1);
            self.available_signer_actor().await
        } else {
            None
        };
        let nearby = is_ephemeral(protein).then(|| self.engine.nearby_peers());
        let rows = protein::execute_for_with_context(
            &self.engine.store,
            protein,
            self.subject,
            signer_actor.as_deref(),
            protein::Context {
                nearby: nearby.as_deref(),
            },
        )
        .await?;
        add(
            "cell-query-rows",
            u64::try_from(rows.len()).unwrap_or(u64::MAX),
        );
        Ok(rows)
    }

    async fn available_signer_actor(&self) -> Option<String> {
        if self.subject.is_some() {
            return self
                .action_intent
                .filter(|session| session.bound_key_id().is_some())
                .map(|session| session.person_uid().to_string());
        }
        self.engine.signer_actor_uid().await
    }
}

/// The result with re-read rows moved to where the title order puts them.
/// The other rows are already in that order, so each finds its place by
/// binary search.
fn placed(
    previous: &ResultSet,
    replacements: Vec<(usize, Value)>,
    order: TitleOrder,
    epoch: u64,
) -> Option<ResultSet> {
    if previous.groups().is_some() {
        return None;
    }
    let mut positions: Vec<usize> = replacements.iter().map(|(position, _)| *position).collect();
    positions.sort_unstable();
    let mut rows = Vec::clone(previous.rows());
    for position in positions.iter().rev() {
        rows.remove(*position);
    }
    for (_, row) in replacements {
        let at = rows.partition_point(|other| order.compare(other, &row).is_lt());
        rows.insert(at, row);
    }
    debug_assert!(
        rows.windows(2)
            .all(|pair| order.compare(&pair[0], &pair[1]).is_le()),
        "a title-ordered result stays in title order"
    );
    Some(ResultSet::new(Arc::new(rows), epoch))
}

/// Builds the result set of executed rows, ordered and grouped by the query's
/// arrangement. Rows are moved, never copied.
fn arranged(query: &Query, rows: Rows, epoch: u64) -> ResultSet {
    let Some(arrange) = &query.arrange else {
        return ResultSet::new(rows, epoch);
    };
    let mut rows = Arc::unwrap_or_clone(rows);
    let groups = arrange.apply(&mut rows).map(Arc::new);
    ResultSet::new(Arc::new(rows), epoch).with_groups(groups)
}

async fn load_saved(engine: &Engine, name: &str) -> Result<Protein, String> {
    let record = store::records::resolve(&engine.store.pool, name)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no saved protein {name}"))?;
    let ast = store::records::get_extension(&engine.store.pool, &record.uid, "lince.protein")
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{name} has no protein AST"))?;
    from_value(ast).map_err(|e| e.to_string())
}
