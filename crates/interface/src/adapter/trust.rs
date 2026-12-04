//! The Trust Castle's runs (`lince_trust::runs`, Content's C-122) on the adapter's runs
//! (`super::runs`, P-76).
//!
//! Every question of the castle is a run of its own task: the backend's request is built here
//! from the form the user typed (what does not read is the run's error, in the user's words), the
//! engine's action is awaited inside the task, so Stop — the task aborted — ends the wait at its
//! next await, and the reply goes back as plain JSON with what the component cannot make without the
//! backend's types: a patch of the form when a reply fills fields (a saved query, a claim or a
//! recipe revised, custody settings), recorded numbers as text, an offer's hash, a signed
//! original's canonical text.
//!
//! Asking around ([`What::RemoteStart`]) starts the reviewed questions and follows the Cell's
//! transient job once a second, each state its partial result, until the job rests. A run that
//! ends any other way (Stop, the castle closed, an error) makes the Cell forget the job.

use std::sync::Arc;
use std::time::Duration;

use engine::actions::Action;
use lince_trust::form::{F, Form, Rule, Scope, T, flag_patch, text_patch};
use lince_trust::runs::{Answer, TrustRun, What};
use nucleus::karma::CanonicalHash;
use nucleus::transfer::outcome::Role;
use nucleus::transfer::receipt::{Measurement, RecordedFloat};
use nucleus::trust_analysis::claims::recipes::{self, commands::Command as RecipeRequest};
use nucleus::trust_analysis::claims::{
    self, Comparator, Metric, commands::Command as ClaimRequest,
};
use nucleus::trust_analysis::commands::{Command as Backend, ContactDraft, ContactReview};
use nucleus::trust_analysis::contacts::{self, Audience};
use nucleus::trust_analysis::custody::{self, Command as CustodyRequest};
use nucleus::trust_analysis::query::{CounterpartyBasis, EvidenceLevel, Query, Weights};
use nucleus::trust_analysis::remote::{self, Command as RemoteRequest};
use nucleus::trust_analysis::serving::{self, Artifact, Command as ServingRequest, SourceKind};
use nucleus::trust_analysis::{Condition, Filter, Identity, paths};
use nucleus::{DecimalValue, identity as ident};
use serde_json::{Map, Value as J, json};

use super::runs::{Run, RunCtx, Work};
use crate::bus::{Progress, Reply};

/// A typed value from the Cell's JSON, or why it does not read.
macro_rules! decode {
    ($t:ty, $v:expr) => {
        serde_json::from_value::<$t>(($v).clone()).map_err(|e| e.to_string())
    };
}

/// Trust's run parser, for `runs::RUNNERS`: `None` for another component's spec.
pub fn run(
    spec: &str,
    _record: Option<&str>,
    _uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    Some(Ok(Box::new(Asked(TrustRun::parse(spec)?))))
}

struct Asked(TrustRun);

impl Run for Asked {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        Box::pin(async move {
            let TrustRun { what, arg, form } = self.0;
            if what == What::RemoteStart {
                return ask_around(engine, ctx, &form, &arg).await;
            }
            let answer = match plan(what, &arg, &form).map_err(Arc::<str>::from)? {
                Plan::Answer(v) => v,
                Plan::Act(action) => {
                    let outcome = engine
                        .act(*action, None)
                        .await
                        .map_err(|e| Arc::<str>::from(e.to_string()))?;
                    shape(what, &form, outcome.data).map_err(Arc::<str>::from)?
                }
            };
            Ok(Some(Reply::new(Answer(answer))))
        })
    }
}

/// How a question is answered: by the adapter alone, or by the engine.
enum Plan {
    Answer(J),
    Act(Box<Action>),
}

fn person(form: &Form) -> Option<String> {
    Some(form.t(T::Person))
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

fn trust(form: &Form, request: Backend) -> Action {
    Action::TrustAnalysis {
        person: person(form),
        request_id: nucleus::new_uid("trust-ui"),
        request,
    }
}

fn identity(organ: bool, uid: &str) -> Identity {
    if organ {
        Identity::Organ(uid.into())
    } else {
        Identity::Person(uid.into())
    }
}

/// Typed identities: "person:r_…" or "organ:r_…", separated by commas or spaces.
fn identities(value: &str) -> Result<Vec<Identity>, String> {
    let mut result = std::collections::BTreeSet::new();
    for token in value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|token| !token.is_empty())
    {
        let (kind, uid) = token
            .split_once(':')
            .ok_or("Use person:r_… or organ:r_… identities")?;
        let identity = match kind {
            "person" => Identity::Person(uid.into()),
            "organ" => Identity::Organ(uid.into()),
            _ => return Err("Use person: or organ: before each identity".into()),
        };
        identity.validate()?;
        result.insert(identity);
    }
    Ok(result.into_iter().collect())
}

fn typed(identities: &[Identity]) -> String {
    identities
        .iter()
        .map(|identity| format!("{}:{}", identity.kind(), identity.uid()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn condition(rule: &Rule) -> Result<Condition, String> {
    let bound = |value: &str, inclusive| -> Result<Option<nucleus::visibility::Bound>, String> {
        if value.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(nucleus::visibility::Bound {
                value: value
                    .trim()
                    .parse()
                    .map_err(|_| "Choose a nonnegative Organ proximity")?,
                inclusive,
            }))
        }
    };
    Ok(Condition {
        identities: identities(&rule.identities)?,
        known: match rule.known {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        },
        lower: bound(&rule.lower, rule.lower_inclusive)?,
        upper: bound(&rule.upper, rule.upper_inclusive)?,
    })
}

/// The form's conditions of one scope, as a filter.
fn filter(form: &Form, scope: Scope) -> Result<Filter, String> {
    let mut filter = Filter::default();
    for rule in form.rules_of(scope) {
        let condition = condition(rule)?;
        if rule.exclusion {
            filter.exclude.push(condition)
        } else {
            filter.include.push(condition)
        }
    }
    Ok(filter)
}

/// A filter as the form's conditions of `scope`.
fn rules_of(scope: Scope, filter: &Filter, into: &mut Vec<Rule>) {
    for (exclusion, conditions) in [(false, &filter.include), (true, &filter.exclude)] {
        for condition in conditions {
            into.push(Rule {
                scope,
                exclusion,
                identities: typed(&condition.identities),
                known: match condition.known {
                    Some(true) => 1,
                    Some(false) => 2,
                    None => 0,
                },
                lower: condition
                    .lower
                    .map(|bound| bound.value.to_string())
                    .unwrap_or_default(),
                upper: condition
                    .upper
                    .map(|bound| bound.value.to_string())
                    .unwrap_or_default(),
                lower_inclusive: condition.lower.is_none_or(|bound| bound.inclusive),
                upper_inclusive: condition.upper.is_none_or(|bound| bound.inclusive),
            });
        }
    }
}

fn days(value: &str, error: &str) -> Result<u32, String> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|d| (1..=366).contains(d))
        .ok_or_else(|| error.to_string())
}

fn time(value: &str) -> Result<Option<i64>, String> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    chrono::DateTime::parse_from_rfc3339(value.trim())
        .map(|time| Some(time.timestamp()))
        .map_err(|_| "Use a date and timezone such as 2026-10-01T00:00:00Z".into())
}

fn number(value: &str) -> Result<DecimalValue, String> {
    if value.len() > 128 {
        return Err("Choose a bounded decimal coefficient".into());
    }
    DecimalValue::parse_inferred(value.trim()).map_err(|error| error.to_string())
}

fn issuer(form: &Form) -> Identity {
    if form.on(F::IssuerOrgan) {
        Identity::Organ(form.lists.organ.to_string())
    } else {
        Identity::Person(form.t(T::Person).into())
    }
}

/// The audience chosen: public, or the viewers typed with the acting Person among them.
fn audience(form: &Form) -> Result<Audience, String> {
    if form.on(F::Public) {
        return Ok(Audience::Public);
    }
    let mut viewers = identities(form.t(T::Readers))?;
    viewers.push(Identity::Person(form.t(T::Person).into()));
    viewers.sort();
    viewers.dedup();
    Ok(Audience::Selected { viewers })
}

fn contact_draft(form: &Form) -> Result<ContactDraft, String> {
    let days = days(form.t(T::Term), "Choose 1–366 days")?;
    Ok(ContactDraft {
        issuer: issuer(form),
        contact: identity(form.on(F::ContactOrgan), form.t(T::Contact).trim()),
        audience: audience(form)?,
        lifetime_seconds: days * 86400,
        expected_revision: form
            .t(T::Revision)
            .trim()
            .parse()
            .map_err(|_| "Choose the current nonnegative revision")?,
        withdrawn: form.on(F::Withdrawn),
        key_id: String::new(),
        public_key: String::new(),
    })
}

fn path_policy(form: &Form) -> Result<paths::Policy, String> {
    let mut policy =
        paths::Policy::for_anchor(identity(form.on(F::AnchorOrgan), form.t(T::Anchor).trim()));
    policy.max_depth = form
        .t(T::Depth)
        .trim()
        .parse()
        .map_err(|_| "Choose depth 1–6")?;
    policy.allow_unilateral = form.on(F::Unilateral);
    policy.exclude_everywhere = identities(form.t(T::Excluded))?;
    policy.targets = filter(form, Scope::Target)?;
    policy.intermediaries = filter(form, Scope::Intermediary)?;
    policy.validate()?;
    Ok(policy)
}

const LEVELS: [EvidenceLevel; 3] = [
    EvidenceLevel::NeedLinkedReceiver,
    EvidenceLevel::Receiver,
    EvidenceLevel::Giver,
];

/// The analysis the form describes.
fn query(form: &Form) -> Result<Query, String> {
    let mut query = Query::for_subject(identity(
        form.on(F::SubjectOrgan),
        form.t(T::Subject).trim(),
    ));
    query.role = if form.on(F::Receiving) {
        Role::Receiver
    } else {
        Role::Giver
    };
    query.rely_on_all_visible = form.on(F::AllVisible);
    query.counterparty_basis = if form.on(F::People) {
        CounterpartyBasis::AttributedPerson
    } else {
        CounterpartyBasis::Organ
    };
    query.from = time(form.t(T::From))?;
    query.until = time(form.t(T::Until))?;
    query.levels = LEVELS
        .into_iter()
        .zip([F::Level0, F::Level1, F::Level2])
        .filter(|(_, f)| form.on(*f))
        .map(|(level, _)| level)
        .collect();
    query.weights = Weights {
        need_linked_receiver: number(form.t(T::Weight0))?,
        receiver: number(form.t(T::Weight1))?,
        giver: number(form.t(T::Weight2))?,
        distance_decay: number(form.t(T::Weight3))?,
    };
    let cap = |value: &str| {
        if value.trim().is_empty() {
            Ok(None)
        } else {
            number(value).map(Some)
        }
    };
    query.issuer_cap = cap(form.t(T::Cap0))?;
    query.first_contact_cap = cap(form.t(T::Cap1))?;
    query.measurements = decode!(Vec<Measurement>, J::Array(form.lists.measurements.clone()))?;
    query.exclude_everywhere = identities(form.t(T::Excluded))?;
    query.contacts = if form.on(F::Paths) {
        let mut policy = path_policy(form)?;
        policy.max_identities = form
            .t(T::IdentityBudget)
            .trim()
            .parse()
            .map_err(|_| "Choose an identity budget from 1 to 1024")?;
        policy.exclude_everywhere =
            decode!(Vec<Identity>, J::Array(form.lists.path_exclusions.clone()))?;
        Some(policy)
    } else {
        None
    };
    query.issuers = filter(form, Scope::Issuer)?;
    query.counterparties = filter(form, Scope::Counterparty)?;
    query.endpoints = filter(form, Scope::Endpoint)?;
    query.validate()?;
    Ok(query)
}

/// A patch of the form, gathered.
#[derive(Default)]
struct Patch {
    texts: Vec<(T, String)>,
    flags: Vec<(F, usize)>,
    rules: Option<Vec<Rule>>,
    more: Map<String, J>,
}

impl Patch {
    fn text(&mut self, t: T, value: impl Into<String>) {
        self.texts.push((t, value.into()));
    }

    fn flag(&mut self, f: F, on: bool) {
        self.flags.push((f, usize::from(on)));
    }

    fn into_json(self) -> J {
        let texts: Vec<(T, &str)> = self.texts.iter().map(|(t, v)| (*t, v.as_str())).collect();
        let mut patch = self.more;
        patch.insert("t".into(), text_patch(&texts));
        patch.insert("f".into(), flag_patch(&self.flags));
        if let Some(rules) = self.rules {
            patch.insert(
                "rules".into(),
                J::Array(rules.iter().map(Rule::to_json).collect()),
            );
        }
        J::Object(patch)
    }

    /// An answer that is only this patch, with a line for the status.
    fn answer(self, notice: &str) -> J {
        json!({ "kind": "form", "form": self.into_json(), "notice": notice })
    }
}

fn rfc3339(time: Option<i64>) -> String {
    time.and_then(|time| chrono::DateTime::from_timestamp(time, 0))
        .map(|time| time.to_rfc3339())
        .unwrap_or_default()
}

/// A query loaded into the form: its fields, and its conditions in place of the form's query and
/// path conditions (those of sharing and custody stay).
fn load_query(form: &Form, query: Query, patch: &mut Patch) -> Result<(), String> {
    patch.text(T::Subject, query.subject.uid());
    patch.flag(F::SubjectOrgan, matches!(query.subject, Identity::Organ(_)));
    patch.flag(F::Receiving, query.role == Role::Receiver);
    patch.flag(
        F::People,
        query.counterparty_basis == CounterpartyBasis::AttributedPerson,
    );
    patch.flag(F::AllVisible, query.rely_on_all_visible);
    patch.flag(F::Paths, query.contacts.is_some());
    patch.text(
        T::IdentityBudget,
        query
            .contacts
            .as_ref()
            .map_or(1024, |policy| policy.max_identities)
            .to_string(),
    );
    for (level, f) in LEVELS.into_iter().zip([F::Level0, F::Level1, F::Level2]) {
        patch.flag(f, query.levels.contains(&level));
    }
    let w = query.weights;
    for (t, value) in [
        (T::Weight0, w.need_linked_receiver),
        (T::Weight1, w.receiver),
        (T::Weight2, w.giver),
        (T::Weight3, w.distance_decay),
    ] {
        patch.text(t, value.canonical());
    }
    patch.text(
        T::Cap0,
        query
            .issuer_cap
            .map(|value| value.canonical())
            .unwrap_or_default(),
    );
    patch.text(
        T::Cap1,
        query
            .first_contact_cap
            .map(|value| value.canonical())
            .unwrap_or_default(),
    );
    patch.text(T::From, rfc3339(query.from));
    patch.text(T::Until, rfc3339(query.until));
    let first = query.measurements.first();
    patch.text(
        T::Concept,
        first
            .map(|m| m.meaning.concept_uid.clone())
            .unwrap_or_default(),
    );
    patch.text(
        T::Unit,
        first
            .and_then(|m| m.unit.as_ref())
            .map(|unit| unit.concept_uid.clone())
            .unwrap_or_default(),
    );
    patch.text(T::Excluded, typed(&query.exclude_everywhere));
    let mut rules: Vec<Rule> = form
        .rules
        .iter()
        .filter(|r| {
            matches!(
                r.scope,
                Scope::Serving
                    | Scope::CustodySender
                    | Scope::CustodyReader
                    | Scope::CustodyForwardPeer
            )
        })
        .cloned()
        .collect();
    rules_of(Scope::Issuer, &query.issuers, &mut rules);
    rules_of(Scope::Counterparty, &query.counterparties, &mut rules);
    rules_of(Scope::Endpoint, &query.endpoints, &mut rules);
    let exclusions = query
        .contacts
        .as_ref()
        .map(|policy| policy.exclude_everywhere.clone())
        .unwrap_or_default();
    if let Some(policy) = &query.contacts {
        rules_of(Scope::Target, &policy.targets, &mut rules);
        rules_of(Scope::Intermediary, &policy.intermediaries, &mut rules);
        patch.text(T::Anchor, policy.anchor.uid());
        patch.flag(F::AnchorOrgan, matches!(policy.anchor, Identity::Organ(_)));
        patch.text(T::Depth, policy.max_depth.to_string());
        patch.flag(F::Unilateral, policy.allow_unilateral);
    }
    patch.rules = Some(rules);
    patch.more.insert(
        "measurements".into(),
        serde_json::to_value(&query.measurements).map_err(|e| e.to_string())?,
    );
    patch.more.insert(
        "path_exclusions".into(),
        serde_json::to_value(&exclusions).map_err(|e| e.to_string())?,
    );
    Ok(())
}

/// An audience as the form's two fields.
fn load_audience(audience: Audience, patch: &mut Patch) {
    patch.flag(F::Public, matches!(audience, Audience::Public));
    patch.text(
        T::Readers,
        match audience {
            Audience::Public => String::new(),
            Audience::Selected { viewers } => typed(&viewers),
        },
    );
}

fn metric_of(n: usize) -> Metric {
    match n {
        1 => Metric::ReportingOccurrences,
        2 => Metric::PositiveOccurrences,
        _ => Metric::Quantity,
    }
}

fn metric_index(metric: Metric) -> usize {
    match metric {
        Metric::Quantity => 0,
        Metric::ReportingOccurrences => 1,
        Metric::PositiveOccurrences => 2,
    }
}

fn claim_draft(form: &Form) -> Result<claims::commands::Draft, String> {
    let days = days(form.t(T::Term), "Choose a claim term of 1–366 days")?;
    let query = query(form)?;
    if query.measurements.len() != 1 || query.levels.len() != 1 {
        return Err("Select one exact activity definition and one evidence class in the analysis controls first".into());
    }
    let mut viewers = identities(form.t(T::Readers))?;
    viewers.push(Identity::Person(form.t(T::Person).into()));
    viewers.sort();
    viewers.dedup();
    Ok(claims::commands::Draft {
        category: match form.n(F::ClaimCategory) {
            1 => claims::Category::Credential,
            2 => claims::Category::Recommendation,
            _ => claims::Category::Experience,
        },
        issuer: issuer(form),
        claim: Some(form.t(T::ClaimId))
            .filter(|c| !c.trim().is_empty())
            .map(str::to_string),
        title: form.t(T::ClaimTitle).into(),
        descriptor: claims::Descriptor {
            subject: query.subject,
            role: query.role,
            measurement: query.measurements[0].clone(),
            level: query.levels[0],
            metric: metric_of(form.n(F::ClaimMetric)),
            counterparty_basis: query.counterparty_basis,
            from: query.from,
            until: query.until,
        },
        comparator: if form.on(F::ClaimExact) {
            Comparator::Exact
        } else {
            Comparator::AtLeast
        },
        amount: form.t(T::ClaimAmount).into(),
        as_of: time(form.t(T::ClaimAsOf))?,
        lifetime_seconds: days * 86400,
        expected_revision: form
            .t(T::ClaimRevision)
            .trim()
            .parse()
            .map_err(|_| "Choose the current claim revision")?,
        withdrawn: form.on(F::ClaimWithdrawn),
        audience: if form.on(F::Public) {
            Audience::Public
        } else {
            Audience::Selected { viewers }
        },
        key_id: String::new(),
        public_key: String::new(),
    })
}

fn recipe_draft(form: &Form) -> Result<recipes::commands::Draft, String> {
    let days = days(form.t(T::PermitDays), "Choose a permit term of 1–366 days")?;
    Ok(recipes::commands::Draft {
        claim: claim_draft(form)?,
        recipe: Some(form.t(T::Recipe))
            .filter(|r| !r.is_empty())
            .map(str::to_string),
        expected_revision: form
            .t(T::RecipeRevision)
            .trim()
            .parse()
            .map_err(|_| "Choose the current recipe revision")?,
        inputs: query(form)?,
        permit_seconds: days * 86400,
        refresh_seconds: form
            .t(T::Refresh)
            .trim()
            .parse()
            .map_err(|_| "Choose a local refresh interval of 30–86400 seconds")?,
        start_enabled: form.on(F::RecipeEnabled),
    })
}

fn snapshot(form: &Form) -> Result<claims::Document, String> {
    decode!(
        claims::Document,
        form.lists
            .snapshot
            .clone()
            .ok_or("Select a profile claim first")?
    )
}

/// The remote questions the form describes.
fn remote_selection(form: &Form) -> Result<remote::Draft, String> {
    let linked_claims = match &form.lists.snapshot {
        Some(document) => {
            let document = decode!(claims::Document, document)?;
            vec![remote::Series {
                issuer: document.statement.issuer.clone(),
                claim: document.statement.claim.clone(),
                snapshot: Some(document),
            }]
        }
        None => Vec::new(),
    };
    let draft = remote::Draft {
        query: query(form)?,
        as_organ: form.on(F::AsOrgan),
        linked_claims,
        include_contacts: form.on(F::IncludeContacts),
        receipt_sources: decode!(
            Vec<remote::ReceiptSource>,
            J::Array(form.lists.receipt_sources.clone())
        )?,
        contact_subjects: decode!(Vec<Identity>, J::Array(form.lists.contact_subjects.clone()))?,
    };
    draft.questions()?;
    Ok(draft)
}

fn serving_selection(form: &Form) -> Result<serving::Request, String> {
    let request = serving::Request {
        scope: if form.on(F::ServingRecipe) {
            serving::Scope::Recipe
        } else {
            serving::Scope::Fixed
        },
        source: serving::Source {
            record: form.t(T::ServingSource).trim().into(),
            kind: match form.n(F::ServingKind) {
                1 => SourceKind::Contact,
                2 => SourceKind::Claim,
                _ => SourceKind::Receipt,
            },
        },
        as_organ: form.on(F::AsOrgan),
        audience: filter(form, Scope::Serving)?,
        lifetime_seconds: form
            .t(T::ServingTerm)
            .trim()
            .parse()
            .map_err(|_| "Choose a positive serving term in seconds")?,
    };
    request.validate()?;
    Ok(request)
}

fn custody_policy(form: &Form) -> Result<custody::Policy, String> {
    let policy = custody::Policy {
        enabled: form.on(F::CustodyEnabled),
        forwarding: custody::forwarding::Policy {
            enabled: form.on(F::CustodyForwarding),
            peers: filter(form, Scope::CustodyForwardPeer)?,
        },
        senders: filter(form, Scope::CustodySender)?,
        readers: filter(form, Scope::CustodyReader)?,
        storage_bytes: form
            .t(T::CustodyStorage)
            .trim()
            .parse()
            .map_err(|_| "Choose storage quota in bytes")?,
        items: form
            .t(T::CustodyItems)
            .trim()
            .parse()
            .map_err(|_| "Choose a positive retained-item limit")?,
        retention_seconds: form
            .t(T::CustodyTerm)
            .trim()
            .parse()
            .map_err(|_| "Choose retention in seconds up to one year")?,
    };
    policy.validate()?;
    Ok(policy)
}

/// The custody settings the Cell holds, as the form's.
fn load_custody(form: &Form, state: &J) -> Result<J, String> {
    let policy = decode!(custody::Policy, state["policy"])?;
    let mut patch = Patch::default();
    patch.flag(F::CustodyEnabled, policy.enabled);
    patch.flag(F::CustodyForwarding, policy.forwarding.enabled);
    patch.text(T::CustodyStorage, policy.storage_bytes.to_string());
    patch.text(T::CustodyItems, policy.items.to_string());
    patch.text(T::CustodyTerm, policy.retention_seconds.to_string());
    let mut rules: Vec<Rule> = form
        .rules
        .iter()
        .filter(|r| {
            !matches!(
                r.scope,
                Scope::CustodySender | Scope::CustodyReader | Scope::CustodyForwardPeer
            )
        })
        .cloned()
        .collect();
    rules_of(Scope::CustodySender, &policy.senders, &mut rules);
    rules_of(Scope::CustodyReader, &policy.readers, &mut rules);
    rules_of(
        Scope::CustodyForwardPeer,
        &policy.forwarding.peers,
        &mut rules,
    );
    patch.rules = Some(rules);
    patch
        .more
        .insert("custody_version".into(), state["version"].clone());
    Ok(patch.into_json())
}

fn text_arg(arg: &J, what: &str) -> Result<String, String> {
    arg.as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("Choose {what} first"))
}

fn before(arg: &J) -> Option<String> {
    arg.as_str().map(str::to_string)
}

/// The review a "sign" question carries back: what was shown, and its hash.
fn reviewed<R>(
    arg: &J,
    decode: impl FnOnce(&J) -> Result<R, String>,
    missing: &str,
) -> Result<(R, CanonicalHash), String> {
    if !arg["review"].is_object() {
        return Err(missing.into());
    }
    Ok((
        decode(&arg["review"])?,
        decode!(CanonicalHash, arg["hash"])?,
    ))
}

fn root_subject(form: &Form) -> Result<String, String> {
    let subject = form.t(T::RootSubject).trim();
    if !nucleus::valid_uid(subject, "r") {
        return Err("Choose the existing Organ's Record UID".into());
    }
    Ok(subject.into())
}

/// The key inside the disclosure in the import field.
fn imported_key(form: &Form) -> Result<ident::PersonKey, String> {
    let document = contacts::Document::parse(form.t(T::Import).as_bytes())?;
    let Identity::Person(subject) = document.statement.issuer else {
        return Err("Use normal Organ identity controls to recognize an Organ root".into());
    };
    Ok(ident::PersonKey {
        subject,
        key_id: document.key_id,
        public_key: document.public_key,
    })
}

/// The backend's request for a question, or the answer the adapter gives by itself.
fn plan(what: What, arg: &J, form: &Form) -> Result<Plan, String> {
    let as_organ = form.on(F::AsOrgan);
    let act = |request: Backend| Ok(Plan::Act(Box::new(trust(form, request))));
    let claim = |request: ClaimRequest| {
        Ok(Plan::Act(Box::new(trust(
            form,
            Backend::Claims { request },
        ))))
    };
    let recipe = |request: RecipeRequest| {
        Ok(Plan::Act(Box::new(trust(
            form,
            Backend::Claims {
                request: ClaimRequest::Recipes { request },
            },
        ))))
    };
    let remote = |request: RemoteRequest| {
        Ok(Plan::Act(Box::new(trust(
            form,
            Backend::Remote { request },
        ))))
    };
    let serve = |request: ServingRequest| {
        Ok(Plan::Act(Box::new(trust(
            form,
            Backend::Serving { request },
        ))))
    };
    let keep = |request: CustodyRequest| {
        Ok(Plan::Act(Box::new(trust(
            form,
            Backend::Custody { request },
        ))))
    };
    let identify = |request: ident::Command| Ok(Plan::Act(Box::new(Action::Identity { request })));
    match what {
        What::Context => act(Backend::Context),
        What::PreviewContact => act(Backend::PreviewContact {
            draft: contact_draft(form)?,
        }),
        What::PublishContact => {
            let (review, expected_review) = reviewed(
                arg,
                |v| decode!(ContactReview, v),
                "Preview the exact disclosure first",
            )?;
            act(Backend::PublishContact {
                review,
                expected_review,
            })
        }
        What::ImportContact => act(Backend::ImportContact {
            document: form.t(T::Import).into(),
            as_organ,
        }),
        What::ListContacts => act(Backend::ListContacts {
            before: before(arg),
            as_organ,
        }),
        What::InspectContact => act(Backend::InspectContact {
            record: text_arg(arg, "a disclosure")?,
            as_organ,
        }),
        What::ExportContact => act(Backend::ExportContact {
            record: text_arg(arg, "a disclosure")?,
            as_organ,
        }),
        What::ReviseContact => {
            let document = decode!(contacts::Document, arg["document"])?;
            let statement = document.statement;
            let mut patch = Patch::default();
            patch.text(T::Contact, statement.contact.uid());
            patch.flag(
                F::ContactOrgan,
                matches!(statement.contact, Identity::Organ(_)),
            );
            patch.flag(
                F::IssuerOrgan,
                matches!(statement.issuer, Identity::Organ(_)),
            );
            patch.text(T::Revision, statement.revision.to_string());
            patch.flag(F::Withdrawn, arg["withdrawn"] == true);
            load_audience(statement.audience, &mut patch);
            Ok(Plan::Answer(patch.answer(
                "Disclosure loaded into the form. Preview the exact disclosure before signing.",
            )))
        }
        What::ContactPaths => act(Backend::ContactPaths {
            policy: path_policy(form)?,
            as_organ,
        }),
        What::PreviewIdentity => identify(ident::Command::PreviewPersonKey {
            key: imported_key(form)?,
        }),
        What::AcceptIdentity => {
            let key = imported_key(form)?;
            if arg["kind"] != "person_key_preview"
                || serde_json::to_value(&key).map_err(|e| e.to_string())? != arg["key"]
            {
                return Err(
                    "Compare a fresh identity preview for this exact imported key first".into(),
                );
            }
            identify(ident::Command::AcceptPersonKey {
                key,
                expected_profile_revision: arg["profile_revision"]
                    .as_i64()
                    .ok_or("Missing profile revision")?,
                expected_review: decode!(CanonicalHash, arg["review_hash"])?,
            })
        }
        What::Analyze => act(Backend::AnalyzeQuery {
            query: query(form)?,
            as_organ,
        }),
        What::SaveQuery => act(Backend::SaveQuery {
            name: form.t(T::Name).into(),
            query: query(form)?,
        }),
        What::LoadQuery => act(Backend::LoadQuery {
            record: text_arg(arg, "a saved query")?,
        }),
        What::ListQueries => act(Backend::ListQueries {
            before: before(arg),
        }),
        What::ResolveMeasurement => Ok(Plan::Act(Box::new(Action::Vocabulary {
            request: nucleus::vocabulary::Command::InspectMeasurement {
                concept: form.t(T::Concept).into(),
                unit: Some(form.t(T::Unit))
                    .filter(|u| !u.trim().is_empty())
                    .map(str::to_string),
            },
        }))),
        What::ClaimPreview => claim(ClaimRequest::Preview {
            draft: claim_draft(form)?,
        }),
        What::ClaimPublish => {
            let (review, expected_review) = reviewed(
                arg,
                |v| decode!(claims::commands::Review, v),
                "Preview the exact claim before signing",
            )?;
            claim(ClaimRequest::Publish {
                review,
                expected_review,
            })
        }
        What::ClaimImport => claim(ClaimRequest::Import {
            document: form.t(T::ClaimImport).into(),
            as_organ,
        }),
        What::ClaimList => claim(ClaimRequest::List {
            subject: query(form)?.subject,
            before: before(arg),
            as_organ,
        }),
        What::ClaimInspect => claim(ClaimRequest::Inspect {
            record: text_arg(arg, "a claim")?,
            as_organ,
        }),
        What::ClaimExport => claim(ClaimRequest::Export {
            record: text_arg(arg, "a claim")?,
            as_organ,
        }),
        What::ClaimCheck => claim(ClaimRequest::Check {
            record: text_arg(arg, "a claim")?,
            sources: query(form)?,
            as_organ,
        }),
        What::ClaimInspectSnapshot => claim(ClaimRequest::InspectDocument {
            document: serde_json::to_string(&snapshot(form)?).map_err(|e| e.to_string())?,
            as_organ,
        }),
        What::ClaimCheckSnapshot => claim(ClaimRequest::CheckDocument {
            document: serde_json::to_string(&snapshot(form)?).map_err(|e| e.to_string())?,
            sources: query(form)?,
            as_organ,
        }),
        What::ClaimRevise => {
            let statement = decode!(claims::Document, arg["document"])?.statement;
            let withdrawn = arg["withdrawn"] == true;
            let mut patch = Patch::default();
            let d = statement.descriptor;
            let mut query = Query::for_subject(d.subject.clone());
            query.role = d.role;
            query.measurements = vec![d.measurement];
            query.levels = vec![d.level];
            query.counterparty_basis = d.counterparty_basis;
            query.from = d.from;
            query.until = d.until;
            load_query(form, query, &mut patch)?;
            patch.flags.push((
                F::ClaimCategory,
                match statement.category {
                    claims::Category::Experience => 0,
                    claims::Category::Credential => 1,
                    claims::Category::Recommendation => 2,
                },
            ));
            patch.flag(
                F::IssuerOrgan,
                matches!(statement.issuer, Identity::Organ(_)),
            );
            load_audience(statement.audience, &mut patch);
            patch.text(T::ClaimId, statement.claim);
            patch.text(T::ClaimRevision, statement.revision.to_string());
            patch.text(T::ClaimTitle, statement.title);
            patch.text(
                T::ClaimAmount,
                if withdrawn {
                    "0".to_string()
                } else {
                    statement.amount.canonical()
                },
            );
            patch.flag(F::ClaimExact, statement.comparator == Comparator::Exact);
            patch.flags.push((F::ClaimMetric, metric_index(d.metric)));
            patch.flag(F::ClaimWithdrawn, withdrawn);
            patch.text(T::ClaimAsOf, "");
            Ok(Plan::Answer(patch.answer(
                "Claim loaded into the form. Preview the exact claim before signing.",
            )))
        }
        What::OpenSnapshot => {
            let document = decode!(claims::Document, arg["document"])?;
            let d = &document.statement.descriptor;
            let mut patch = Patch::default();
            if let Ok(query) = d.checking_query(
                &Query::for_subject(d.subject.clone()),
                document.statement.as_of,
            ) {
                load_query(form, query, &mut patch)?;
            }
            patch.text(T::Contact, d.subject.uid());
            patch.flag(F::ContactOrgan, matches!(d.subject, Identity::Organ(_)));
            patch.text(T::Anchor, form.t(T::Person));
            patch.flag(F::AnchorOrgan, false);
            patch
                .more
                .insert("snapshot".into(), arg["document"].clone());
            let notice = arg["notice"].as_str().unwrap_or("Profile snapshot opened. Independently recognize its issuer before checking; no evidence was imported and no remote search started.");
            Ok(Plan::Answer(patch.answer(notice)))
        }
        What::RecipePreview => recipe(RecipeRequest::Preview {
            draft: recipe_draft(form)?,
        }),
        What::RecipeSave => {
            let (review, expected_review) = reviewed(
                arg,
                |v| decode!(recipes::commands::Review, v),
                "Review this exact publication permit first",
            )?;
            recipe(RecipeRequest::Save {
                review,
                expected_review,
            })
        }
        What::RecipeList => recipe(RecipeRequest::List {
            before: before(arg),
        }),
        What::RecipeInspect => recipe(RecipeRequest::Inspect {
            record: text_arg(arg, "a recipe")?,
        }),
        What::RecipeRecompute => recipe(RecipeRequest::Recompute {
            record: text_arg(arg, "a recipe")?,
        }),
        What::RecipeControl => recipe(RecipeRequest::Control {
            record: text_arg(&arg["record"], "a recipe")?,
            expected_revision: arg["revision"].as_u64().ok_or("Missing recipe revision")?,
            mode: decode!(recipes::Mode, arg["mode"])?,
        }),
        What::RecipeRevise => {
            let definition = decode!(recipes::Recipe, arg)?.definition;
            let mut patch = Patch::default();
            load_query(form, definition.inputs, &mut patch)?;
            let terms = definition.terms;
            patch.text(T::ClaimTitle, terms.title);
            patch.text(T::ClaimId, terms.claim);
            patch
                .flags
                .push((F::ClaimMetric, metric_index(terms.descriptor.metric)));
            patch.flag(F::ClaimExact, terms.comparator == Comparator::Exact);
            patch.flag(F::IssuerOrgan, matches!(terms.issuer, Identity::Organ(_)));
            load_audience(terms.audience, &mut patch);
            patch.text(T::Term, (terms.lifetime_seconds / 86400).max(1).to_string());
            patch.text(T::Recipe, definition.recipe);
            patch.text(T::RecipeRevision, definition.revision.to_string());
            patch.flag(F::RecipeEnabled, false);
            Ok(Plan::Answer(patch.answer("Recipe loaded into the form. Review the exact automatic-publication scope before signing.")))
        }
        What::RootInspect => identify(ident::Command::OrganRoots {
            subject: root_subject(form)?,
        }),
        What::RootExport => identify(ident::Command::ExportOrganRoot {
            subject: root_subject(form)?,
        }),
        What::RootPreview => {
            let subject = root_subject(form)?;
            let proof = ident::roots::Proof::parse(form.t(T::RootDocument).as_bytes())?;
            if proof.organ != subject {
                return Err("This proof describes a different Organ".into());
            }
            identify(ident::Command::PreviewOrganRoot {
                subject,
                document: form.t(T::RootDocument).into(),
            })
        }
        What::RootAccept => {
            let subject = root_subject(form)?;
            if arg["kind"] != "organ_root_preview" {
                return Err("Compare this Organ's exact fresh root review first".into());
            }
            let review = decode!(ident::roots::Review, arg["review"])?;
            let proof = ident::roots::Proof::parse(form.t(T::RootDocument).as_bytes())?;
            let hash = review.hash()?;
            if review.person != form.t(T::Person)
                || review.proof != proof
                || proof.organ != subject
                || arg["review_hash"] != hash.as_str()
            {
                return Err("The reviewing Person, Organ or proof changed; preview again".into());
            }
            identify(ident::Command::AcceptOrganRoot {
                request_id: format!("organ-root:{}", hash.as_str()),
                review,
                expected_review: hash,
            })
        }
        What::ServingPreview => serve(ServingRequest::Preview {
            request: serving_selection(form)?,
        }),
        What::ServingPublish => {
            if arg["kind"] != "serving_preview" {
                return Err("Preview the exact document and serving conditions first".into());
            }
            let review = decode!(serving::Review, arg["review"])?;
            let expected_review = review.hash()?;
            if review.person != form.t(T::Person)
                || review.request != serving_selection(form)?
                || arg["hash"] != expected_review.as_str()
            {
                return Err(
                    "Serving source, audience or reviewing Person changed; preview again".into(),
                );
            }
            serve(ServingRequest::Publish {
                review: Box::new(review),
                expected_review,
            })
        }
        What::ServingList => serve(ServingRequest::List {
            before: before(arg),
        }),
        What::ServingInspect => serve(ServingRequest::Inspect {
            record: text_arg(arg, "an approval")?,
        }),
        What::ServingStop => Ok(Plan::Act(Box::new(Action::DeleteRecord {
            target: text_arg(arg, "an approval")?,
        }))),
        What::CustodyLoad => keep(CustodyRequest::InspectPolicy),
        What::CustodySave => {
            let expected_version = form
                .lists
                .custody_version
                .ok_or("Load current custody settings before saving")?;
            keep(CustodyRequest::SetPolicy {
                policy: custody_policy(form)?,
                expected_version,
            })
        }
        What::CustodyInventory => keep(CustodyRequest::Inventory {
            before: arg.as_i64(),
        }),
        What::CustodyOutbox => keep(CustodyRequest::Outbox {
            before: arg.as_i64(),
        }),
        What::CustodyCancel => keep(CustodyRequest::CancelDelivery {
            record: text_arg(&arg["record"], "a delivery")?,
            expected_offer: decode!(CanonicalHash, arg["offer_hash"])?,
        }),
        What::CustodyInspect => keep(CustodyRequest::InspectOriginal {
            record: text_arg(arg, "a retained original")?,
        }),
        What::CustodyCleanup => keep(CustodyRequest::Cleanup),
        What::RemotePreview => remote(RemoteRequest::Preview {
            draft: remote_selection(form)?,
        }),
        What::RemoteStart => Err("Start the reviewed questions".into()),
        What::RemoteVerify => remote(RemoteRequest::Verify {
            job: text_arg(arg, "a remote query")?,
        }),
        What::RemoteCancel => remote(RemoteRequest::Cancel {
            job: text_arg(arg, "a remote query")?,
        }),
        What::RemoteForget => remote(RemoteRequest::Forget {
            job: text_arg(arg, "a remote query")?,
        }),
        What::RemoteInspect => remote(RemoteRequest::Inspect {
            job: text_arg(&arg["job"], "a remote query")?,
            artifact: decode!(CanonicalHash, arg["artifact"])?,
        }),
        What::RemoteRetain => {
            let text =
                |v: &dyn Fn() -> Result<String, serde_json::Error>| v().map_err(|e| e.to_string());
            match decode!(Artifact, arg)? {
                Artifact::Contact(document) => act(Backend::ImportContact {
                    document: text(&|| serde_json::to_string(&document))?,
                    as_organ,
                }),
                Artifact::Claim(document) => claim(ClaimRequest::Import {
                    document: text(&|| serde_json::to_string(&document))?,
                    as_organ,
                }),
                Artifact::Receipt(document) => Ok(Plan::Act(Box::new(Action::TransferReceipt {
                    person: person(form),
                    request_id: nucleus::new_uid("trust-retain"),
                    request: nucleus::transfer::receipt::Command::Import {
                        document: text(&|| serde_json::to_string(document.as_ref()))?,
                    },
                }))),
            }
        }
        What::RemoteContext => {
            let (Ok(sources), Ok(subjects)) = (
                decode!(Vec<J>, arg["receipt_sources"]),
                decode!(Vec<J>, arg["contact_subjects"]),
            ) else {
                return Err("Verify collected originals first".into());
            };
            let merge = |have: &[J], more: Vec<J>| {
                let mut all = have.to_vec();
                for v in more {
                    if !all.contains(&v) && all.len() < 32 {
                        all.push(v);
                    }
                }
                J::Array(all)
            };
            let patch = json!({ "receipt_sources": merge(&form.lists.receipt_sources, sources), "contact_subjects": merge(&form.lists.contact_subjects, subjects) });
            Ok(Plan::Answer(
                json!({ "kind": "form", "form": patch, "notice": "Additional public questions prepared for review", "then": "remote_preview" }),
            ))
        }
        What::ArtifactText => {
            let bytes = decode!(Artifact, arg["artifact"])?.bytes()?;
            let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            Ok(Plan::Answer(
                json!({ "kind": "text", "text": text, "notice": arg["notice"].as_str().unwrap_or("Copied") }),
            ))
        }
    }
}

/// The engine's reply as the component reads it (`lince_trust::runs`).
fn shape(what: What, form: &Form, data: Option<J>) -> Result<J, String> {
    let data = data.unwrap_or(J::Null);
    let mut result = if data["identity"].is_object() {
        json!({ "kind": "identity", "value": data["identity"] })
    } else if data["measurement"].is_object() {
        json!({ "kind": "measurement", "measurement": data["measurement"] })
    } else {
        data.get("trust").cloned().unwrap_or(J::Null)
    };
    if result.is_null() {
        let notice = match what {
            What::ServingStop => "Serving approval stopped",
            What::RemoteRetain => "Owned evidence copy retained",
            _ => "Updated from the Cell",
        };
        return Ok(json!({ "kind": "form", "form": {}, "notice": notice }));
    }
    let patch = match result["kind"].as_str().unwrap_or("") {
        "measurement" => Some(json!({ "measurements": [result["measurement"]] })),
        "saved_query" => {
            let mut patch = Patch::default();
            if let Some(name) = result["name"].as_str() {
                patch.text(T::Name, name);
            }
            if let Ok(query) = decode!(Query, result["query"]) {
                load_query(form, query, &mut patch)?;
            }
            Some(patch.into_json())
        }
        "custody_policy" => load_custody(form, &result["state"]).ok(),
        "remote_review" => {
            result["aggregate_bytes"] = json!(nucleus::trust_analysis::MAX_BYTES);
            None
        }
        "custody_outbox" => {
            for row in result["rows"].as_array_mut().into_iter().flatten() {
                offer_hash(row);
            }
            None
        }
        "custody_delivery" => {
            offer_hash(&mut result["job"]);
            None
        }
        _ => None,
    };
    if let Some(patch) = patch {
        result["form"] = patch;
    }
    recorded(&mut result);
    Ok(result)
}

/// Names a delivery's offer by its hash, which cancelling it needs.
fn offer_hash(row: &mut J) {
    if let Ok(hash) = decode!(custody::Offer, row["offer"]).and_then(|offer| offer.hash()) {
        row["offer_hash"] = json!(hash.as_str());
    }
}

/// Beside every recorded binary64 number, the number as text.
fn recorded(value: &mut J) {
    match value {
        J::Array(items) => items.iter_mut().for_each(recorded),
        J::Object(map) => {
            if let Some(bits) = map.get("ieee754_binary64").and_then(J::as_str)
                && let Ok(number) = (RecordedFloat {
                    ieee754_binary64: bits.to_string(),
                })
                .value()
            {
                map.insert("decimal".into(), json!(number.to_string()));
            }
            map.values_mut().for_each(recorded);
        }
        _ => {}
    }
}

/// How often a remote job is asked how far it is.
const POLL_EVERY: Duration = Duration::from_secs(1);
/// A remote job's work lasts at most this long.
const REMOTE_MS: u64 = 15_000;

/// Makes the Cell forget a remote job unless the run reached the job's rest.
struct ForgetJob {
    engine: Arc<engine::Engine>,
    person: Option<String>,
    job: Option<String>,
}

impl Drop for ForgetJob {
    fn drop(&mut self) {
        let (Some(job), Ok(runtime)) = (self.job.take(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let (engine, person) = (Arc::clone(&self.engine), self.person.take());
        runtime.spawn(async move {
            let request = Backend::Remote {
                request: RemoteRequest::Forget { job },
            };
            let _ = engine
                .act(
                    Action::TrustAnalysis {
                        person,
                        request_id: nucleus::new_uid("trust-cancel"),
                        request,
                    },
                    None,
                )
                .await;
        });
    }
}

/// Asking around: the reviewed questions are started, and the job is followed until it rests.
async fn ask_around(
    engine: Arc<engine::Engine>,
    ctx: RunCtx,
    form: &Form,
    arg: &J,
) -> super::runs::Outcome {
    let fail = |e: String| Arc::<str>::from(e);
    let (review, expected_review) = reviewed(
        arg,
        |v| decode!(remote::Review, v),
        "Review the actual questions and recipients first",
    )
    .map_err(fail)?;
    if review.person != form.t(T::Person)
        || review.draft != remote_selection(form).map_err(fail)?
        || review.hash().map_err(fail)? != expected_review
    {
        return Err("The questions, reader or policy changed; preview again".into());
    }
    let ask = |request: RemoteRequest| {
        let (engine, action) = (
            Arc::clone(&engine),
            trust(form, Backend::Remote { request }),
        );
        async move {
            let outcome = engine
                .act(action, None)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            Ok::<J, Arc<str>>(
                outcome
                    .data
                    .and_then(|d| d.get("trust").cloned())
                    .unwrap_or(J::Null),
            )
        }
    };
    let job = review.nonce.clone();
    let started = ask(RemoteRequest::Start {
        review: Box::new(review),
        expected_review,
    })
    .await?;
    let mut forget = ForgetJob {
        engine: Arc::clone(&engine),
        person: person(form),
        job: Some(job.clone()),
    };
    ctx.progress(Progress {
        total: REMOTE_MS,
        note: Some("Asking…".into()),
        partial: Some(Reply::new(Answer(started))),
        ..Progress::default()
    });
    loop {
        let state = ask(RemoteRequest::Poll { job: job.clone() }).await?;
        let resting = match state["kind"].as_str() {
            Some("remote_progress") => {
                !matches!(state["state"].as_str(), Some("queued" | "running"))
            }
            _ => true,
        };
        if resting {
            forget.job = None;
            return Ok(Some(Reply::new(Answer(state))));
        }
        let done = state["elapsed_ms"].as_u64().unwrap_or(0).min(REMOTE_MS);
        let note = format!(
            "{} · {} documents",
            state["state"].as_str().unwrap_or("running"),
            state["events"]
        );
        ctx.progress(Progress {
            done,
            total: REMOTE_MS,
            note: Some(note.into()),
            partial: Some(Reply::new(Answer(state))),
        });
        tokio::time::sleep(POLL_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        let mut f = Form::default();
        f.texts[T::Person as usize] = "r_person".into();
        f
    }

    #[test]
    fn typed_identities_read_and_write_back() {
        let ids = identities("organ:r_0000000000000000000000000B, person:r_0000000000000000000000000A\nperson:r_0000000000000000000000000A").expect("typed identities");
        assert_eq!(ids.len(), 2, "sorted, once each");
        assert_eq!(identities(&typed(&ids)).expect("round trip"), ids);
        assert_eq!(
            identities("r_a").unwrap_err(),
            "Use person:r_… or organ:r_… identities"
        );
        assert_eq!(
            identities("cell:r_a").unwrap_err(),
            "Use person: or organ: before each identity"
        );
    }

    #[test]
    fn a_form_that_does_not_read_is_refused_in_the_users_words() {
        let mut f = form();
        f.texts[T::Term as usize] = "0".into();
        assert_eq!(contact_draft(&f).unwrap_err(), "Choose 1–366 days");
        f.texts[T::Term as usize] = "30".into();
        f.texts[T::Revision as usize] = "-1".into();
        assert_eq!(
            contact_draft(&f).unwrap_err(),
            "Choose the current nonnegative revision"
        );
        let mut f = form();
        f.texts[T::From as usize] = "yesterday".into();
        assert_eq!(
            query(&f).unwrap_err(),
            "Use a date and timezone such as 2026-10-01T00:00:00Z"
        );
        assert!(
            matches!(plan(What::CustodySave, &J::Null, &form()), Err(e) if e == "Load current custody settings before saving")
        );
        assert!(
            matches!(plan(What::ClaimInspectSnapshot, &J::Null, &form()), Err(e) if e == "Select a profile claim first")
        );
        assert!(
            matches!(plan(What::PublishContact, &J::Null, &form()), Err(e) if e == "Preview the exact disclosure first")
        );
    }

    #[test]
    fn a_filter_round_trips_through_the_forms_conditions() {
        let mut f = form();
        f.rules.push(Rule {
            identities: "organ:r_0000000000000000000000000B".into(),
            known: 1,
            lower: "2".into(),
            lower_inclusive: false,
            ..Rule::new(Scope::Issuer, false)
        });
        f.rules.push(Rule::new(Scope::Issuer, true));
        f.rules.push(Rule::new(Scope::Serving, false));
        let issuers = filter(&f, Scope::Issuer).expect("a filter");
        assert_eq!((issuers.include.len(), issuers.exclude.len()), (1, 1));
        let mut back = Vec::new();
        rules_of(Scope::Issuer, &issuers, &mut back);
        assert_eq!(back, f.rules[..2]);
    }

    #[test]
    fn a_recorded_number_gets_its_text_and_an_empty_reply_a_notice() {
        let mut v =
            json!({ "rows": [{ "agreed_quantity": { "ieee754_binary64": "4004000000000000" } }] });
        recorded(&mut v);
        assert_eq!(v["rows"][0]["agreed_quantity"]["decimal"], "2.5");
        let done = shape(What::ServingStop, &form(), None).expect("an answer");
        assert_eq!(
            (done["kind"].as_str(), done["notice"].as_str()),
            (Some("form"), Some("Serving approval stopped"))
        );
        let identity = shape(
            What::RootInspect,
            &form(),
            Some(json!({ "identity": { "kind": "organ_roots" } })),
        )
        .expect("an answer");
        assert_eq!(identity["value"]["kind"], "organ_roots");
    }
}
