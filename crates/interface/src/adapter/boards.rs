//! Boards' typed queries, actions and field writes (`lince_boards::{queries, outbox}`),
//! answered by the adapter (the Boards workstream's file while the Backend boundary waits).
//!
//! **Queries** are results the adapter computes from the Cell (`super::computed`): one
//! `nucleus::rows::Feed` per subscription makes the snapshots and deltas a watched query would, so
//! Content's windows, acknowledgements and resynchronisation work as for any subscription; each is
//! computed on the Cell's runtime, off the adapter's loop, and again on each change that may
//! concern it; an unchanged result sends nothing. The notice log comes from `utils::diagnostics`. A
//! Record's assertions, with names resolved, come from store reads, since the backend's assertion
//! source has no per-Record filter. Completions of concepts and Records are ranked here, since the
//! backend has no ranked completion. A month of a Protein Area runs through the calendar source.
//! Threads, messages, the mention search and attachments are in [`threads`].
//!
//! **Actions** (`outbox::Action`) become the engine's actions or journaled edits; their receipts
//! name what they made. **Field writes** of the boards' rows ([`writes`]) map to the commands they
//! mean: a message's `parts` to its content extension, and a date written to a field that holds a
//! timestamp keeps its time (B-52).

pub(super) mod calls;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod live_tests;
mod ontology;
pub(super) mod threads;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use lince_boards::queries::{BoardQuery, Complete, Inspect};
use serde_json::{Value as J, json};

use super::computed::{Event, Rows};
use super::lock;
use crate::bus::{FetchId, FieldId, MutationId, MutationOk, RecordId, SubDemand, SubId, Value};
use crate::fields;

/// At most this many completions (E25).
const COMPLETIONS: usize = 12;

/// A message's content parts (B-37), written whole.
static PARTS: LazyLock<Option<FieldId>> = LazyLock::new(|| fields::id("parts"));
/// A membership row's admission (a Person) and state (a member), B-51.
static PERSONAL: LazyLock<Option<FieldId>> = LazyLock::new(|| fields::id("personal"));
static VISIBILITY: LazyLock<Option<FieldId>> = LazyLock::new(|| fields::id("visibility"));
/// The ontology's list fields (B-29): names, inclusions, parent links, a term's language and
/// preference.
static ONTOLOGY: LazyLock<[Option<FieldId>; 5]> =
    LazyLock::new(|| ["name", "linguas", "parents", "language", "preferred"].map(fields::id));

/// One of Boards' typed queries as a computed subscription (`super::computed`), with the uid of the
/// Record it names, if it names one (a Record, a thread, a concept, a Lingua, a publication).
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub query: BoardQuery,
    pub target: Option<String>,
}

impl super::computed::Query for Board {
    /// The notice log follows its own changes; a month of an Area follows facts and the forecast; a
    /// pasted package's inspection never changes; every other board follows facts.
    fn concerns(&self, event: &Event<'_>, _rows: Option<&[J]>) -> bool {
        match &self.query {
            BoardQuery::Notices => matches!(event, Event::Notices),
            BoardQuery::Calendar { .. } => event.data() || event.projection(),
            BoardQuery::Inspect(
                Inspect::Package { .. }
                | Inspect::Translations { .. }
                | Inspect::KnowledgeItem { .. }
                | Inspect::Knowledge { .. },
            )
            | BoardQuery::KnowledgeSources
            | BoardQuery::KnowledgeSearch { .. } => false,
            BoardQuery::Calls { .. } => {
                matches!(event, Event::Sync(transport::SyncEvent::Refresh))
                    || self.target.as_deref().is_some_and(|t| touches(event, t))
            }
            _ => event.data(),
        }
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> Rows<'a> {
        Box::pin(board_rows(engine, &self.query, self.target.as_deref()))
    }

    fn reads_notices(&self) -> bool {
        matches!(self.query, BoardQuery::Notices)
    }
}

/// Whether a change carries a fact about Record `uid`.
fn touches(event: &Event<'_>, uid: &str) -> bool {
    use transport::SyncEvent as E;
    match event {
        Event::Sync(E::Fact(f)) => f.record_uid == uid,
        Event::Sync(E::Facts(fs)) => fs.iter().any(|f| f.record_uid == uid),
        _ => false,
    }
}

/// The Record a query names, if it names one.
fn named(query: &BoardQuery) -> Option<RecordId> {
    match query {
        BoardQuery::Assertions { record }
        | BoardQuery::Threads { record }
        | BoardQuery::History { record } => Some(*record),
        BoardQuery::Messages { thread }
        | BoardQuery::Calls { thread }
        | BoardQuery::CallMembership { thread } => Some(*thread),
        BoardQuery::Terms { concept } | BoardQuery::Definitions { concept } => Some(*concept),
        BoardQuery::Publications { lingua } => Some(*lingua),
        BoardQuery::Inspect(Inspect::Publication { publication }) => Some(*publication),
        BoardQuery::Inspect(Inspect::Export { lingua }) => Some(*lingua),
        BoardQuery::Inspect(
            Inspect::Meaning { concept } | Inspect::FeaturePreview { concept, .. },
        ) => Some(*concept),
        BoardQuery::Inspect(Inspect::Knowledge { read }) => {
            lince_boards::ontology::KnowledgeRead::parse(read).and_then(|r| r.record())
        }
        _ => None,
    }
}

/// Whether a write of `field` is one the boards' rows offer, answered by `boards_write`: a
/// message's `parts`, a membership row's `personal` and `visibility`, and a date (B-52).
pub fn writes(field: FieldId) -> bool {
    matches!(field, fields::START_DATE | fields::DUE_DATE)
        || [*PARTS, *PERSONAL, *VISIBILITY].contains(&Some(field))
        || ONTOLOGY.contains(&Some(field))
}

/// Whether a deletion of `uid` is the boards' (a notice, a Lingua, a concept, a term), answered by
/// `boards_delete`; every other deletion is a Record's.
pub fn deletes(uid: &str) -> bool {
    ontology::deletes(uid)
}

/// The message and part an attachment fetch names (`message-attachment:{message}:{index}`, B-39).
pub fn attachment(source: &str) -> Option<(RecordId, usize)> {
    threads::attachment_source(source)
}

/// A board query's rows, with Boards' field names.
async fn board_rows(
    engine: &engine::Engine,
    query: &BoardQuery,
    target: Option<&str>,
) -> Result<Vec<J>, String> {
    let target = || target.ok_or_else(|| "unknown Record".to_string());
    match query {
        BoardQuery::Notices => Ok(notices()),
        BoardQuery::Assertions { .. } => assertions(engine, target()?).await,
        BoardQuery::Complete {
            kind: Complete::Concepts,
            text,
        } => concepts(engine, text).await,
        BoardQuery::Complete {
            kind: Complete::Records,
            text,
        } => records(engine, text).await,
        BoardQuery::Calendar {
            from,
            until,
            zone,
            area,
        } => calendar(engine, *from, *until, zone, area).await,
        BoardQuery::Threads { .. } => threads::threads(engine, target()?).await,
        BoardQuery::Messages { .. } => threads::messages(engine, target()?).await,
        BoardQuery::Mentions { text } => threads::mention_candidates(engine, text).await,
        BoardQuery::Calls { .. } => calls::calls(engine, target()?).await,
        BoardQuery::CallMembership { .. } => calls::membership(engine, target()?).await,
        BoardQuery::AllAssertions => ontology::all_assertions(engine).await,
        BoardQuery::RecordCatalog => record_catalog(engine).await,
        BoardQuery::Terms { .. } => ontology::terms(engine, target()?).await,
        BoardQuery::Definitions { .. } => ontology::definitions(engine, target()?).await,
        BoardQuery::History { .. } => ontology::history(engine, target()?).await,
        BoardQuery::Publications { .. } => ontology::publications(engine, target()?).await,
        BoardQuery::Inspect(inspection) => {
            ontology::inspect(engine, inspection, target().ok()).await
        }
        BoardQuery::HeadSearch { text } => ontology::head_search(engine, text).await,
        BoardQuery::KnowledgeSources => ontology::knowledge_sources(engine).await,
        BoardQuery::KnowledgeSearch { text, sources } => {
            ontology::knowledge_search(engine, text, sources).await
        }
        BoardQuery::Linguas => linguas(engine).await,
        BoardQuery::Concepts => all_concepts(engine).await,
    }
}

pub(super) fn failed(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub(super) async fn run(engine: &engine::Engine, query: J) -> Result<Vec<J>, String> {
    let protein: protein::Protein = serde_json::from_value(query).map_err(failed)?;
    protein::execute(&engine.store, &protein)
        .await
        .map_err(failed)
}

pub(super) fn text<'a>(row: &'a J, key: &str) -> &'a str {
    row.get(key).and_then(J::as_str).unwrap_or("")
}

/// Every Lingua, by name (O21–O23): `name`, `visibility`, `concept_count`, `organ_count`, and
/// `permanent` (the local Lingua cannot be deleted).
async fn linguas(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let pool = &engine.store.pool;
    let counts = store::linguas::counts(pool).await.map_err(failed)?;
    let linguas = store::linguas::list(pool).await.map_err(failed)?;
    Ok(linguas
        .into_iter()
        .map(|l| {
            let (concepts, organs) = counts.get(&l.uid).copied().unwrap_or_default();
            let permanent = l.uid == store::linguas::LOCAL_UID;
            json!({ "uid": l.uid, "name": l.name, "visibility": l.visibility, "concept_count": concepts, "organ_count": organs, "permanent": permanent })
        })
        .collect())
}

/// Every concept, by name (O37–O45): `name`, its direct `parents` and the `linguas` including
/// it, both as Record ids.
async fn all_concepts(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let pool = &engine.store.pool;
    let concepts = store::concepts::list_all(pool).await.map_err(failed)?;
    let uids: Vec<&str> = concepts.iter().map(|c| c.uid.as_str()).collect();
    let mut linguas = store::linguas::linguas_for_concepts(pool, &uids)
        .await
        .map_err(failed)?;
    Ok(concepts
        .iter()
        .map(|c| json!({ "uid": c.uid, "name": c.canonical_name, "parents": c.parents, "linguas": linguas.remove(&c.uid).unwrap_or_default() }))
        .collect())
}

/// The notice log, oldest first: a repeat moves to the newest end (B-09).
fn notices() -> Vec<J> {
    let (_, notices) = utils::diagnostics::Diagnostics::global().snapshot();
    notices
        .iter()
        .map(|n| json!({ "uid": format!("notice:{}", n.id), "source": n.source, "message": n.message, "occurrences": n.occurrences, "last_seen": n.last_seen }))
        .collect()
}

/// A Record's active assertions, names resolved (E9–E12): by the concept's display name, then the
/// target, then the assertion.
async fn assertions(engine: &engine::Engine, record: &str) -> Result<Vec<J>, String> {
    assertion_rows(engine, &[record.to_string()]).await
}

/// The active assertions of `subjects` as assertion rows, names resolved, in display order.
pub(super) async fn assertion_rows(
    engine: &engine::Engine,
    subjects: &[String],
) -> Result<Vec<J>, String> {
    let pool = &engine.store.pool;
    let found = store::assertions::for_subjects(pool, subjects)
        .await
        .map_err(failed)?;
    let names = store::vocabulary::display_names(pool, None)
        .await
        .map_err(failed)?;
    let targets: Vec<&str> = found
        .iter()
        .filter_map(|a| a.object_uid.as_deref())
        .collect();
    let slugs: HashMap<String, String> = if targets.is_empty() {
        HashMap::new()
    } else {
        store::records::get_many(pool, &targets)
            .await
            .map_err(failed)?
            .into_iter()
            .filter_map(|r| r.slug.map(|s| (r.uid, s)))
            .collect()
    };
    let mut rows: Vec<(String, String, J)> = found
        .iter()
        .map(|a| {
            let predicate = names.get(&a.predicate_uid).cloned().unwrap_or_else(|| a.predicate.clone());
            let target = a.object_uid.as_ref().map(|uid| slugs.get(uid).cloned().unwrap_or_else(|| uid.clone()));
            let unit = a.unit_uid.as_ref().map(|uid| names.get(uid).cloned().unwrap_or_else(|| uid.clone()));
            let row = json!({
                "uid": a.uid, "predicate": predicate, "predicate_id": a.predicate_uid, "target": target,
                "address": a.object_uri, "amount": a.quantity.as_ref().map(ToString::to_string), "unit_name": unit, "role": a.role,
            });
            (predicate.to_lowercase(), target.unwrap_or_default().to_lowercase(), row)
        })
        .collect();
    rows.sort_by(|a, b| (&a.0, &a.1, text(&a.2, "uid")).cmp(&(&b.0, &b.1, text(&b.2, "uid"))));
    Ok(rows.into_iter().map(|(_, _, row)| row).collect())
}

/// Completions in rank order: the exact match, then those that start with the text, then the
/// rest, each by name; at most [`COMPLETIONS`].
fn ranked(mut rows: Vec<(String, J)>, needle: &str) -> Vec<J> {
    rows.sort_by(|(a, _), (b, _)| {
        (a != needle, !a.starts_with(needle), a).cmp(&(b != needle, !b.starts_with(needle), b))
    });
    rows.into_iter()
        .take(COMPLETIONS)
        .map(|(_, row)| row)
        .collect()
}

/// Concepts whose terms contain the text (E25, E26).
async fn concepts(engine: &engine::Engine, text: &str) -> Result<Vec<J>, String> {
    let needle = text.trim().to_lowercase();
    let query = if needle.is_empty() {
        json!({ "source": "concept" })
    } else {
        json!({ "source": "concept", "where": [{ "text_contains": needle }] })
    };
    let rows = run(engine, query).await?;
    let found = rows
        .iter()
        .map(|r| {
            let name = text_of(r, "name");
            let original = r.get("source").and_then(|s| s.get("original_name")).and_then(J::as_str).unwrap_or(&name).to_string();
            (name.to_lowercase(), json!({ "uid": r["uid"], "name": name, "original_name": original, "concept_id": r["uid"] }))
        })
        .collect();
    Ok(ranked(found, &needle))
}

fn text_of(row: &J, key: &str) -> String {
    text(row, key).to_string()
}

/// Records with a slug whose slug or title contains the text (E26).
async fn records(engine: &engine::Engine, text: &str) -> Result<Vec<J>, String> {
    let needle = text.trim().to_lowercase();
    let rows = run(engine, json!({ "source": "record", "fields": ["uid", "slug", "head"], "order": [{ "asc": "slug" }] })).await?;
    let found = rows
        .iter()
        .filter_map(|r| {
            let slug = r.get("slug").and_then(J::as_str)?.to_string();
            let head = text_of(r, "head");
            let lower = slug.to_lowercase();
            (lower.contains(&needle) || head.to_lowercase().contains(&needle)).then(|| {
                (
                    lower,
                    json!({ "uid": r["uid"], "slug": slug, "head": head }),
                )
            })
        })
        .collect();
    Ok(ranked(found, &needle))
}

/// Every Record by title, then id (the ontology's choosers, O17): `head`, `slug`, `kind`, and
/// `permanent` for the Organ this Cell manages.
async fn record_catalog(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let local = store::cells::local(&engine.store.pool)
        .await
        .map_err(failed)?
        .map(|cell| cell.organ_uid);
    let rows = run(
        engine,
        json!({ "source": "record", "fields": ["uid", "slug", "head", "kind"] }),
    )
    .await?;
    let mut found: Vec<(String, String, J)> = rows
        .iter()
        .filter_map(|r| {
            let uid = r.get("uid").and_then(J::as_str)?.to_string();
            let (head, slug) = (text_of(r, "head"), text_of(r, "slug"));
            let title = if head.is_empty() { slug.to_lowercase() } else { head.to_lowercase() };
            let permanent = local.as_deref() == Some(uid.as_str());
            let row = json!({ "uid": uid, "head": head, "slug": slug, "kind": text_of(r, "kind"), "permanent": permanent });
            Some((title, uid, row))
        })
        .collect();
    found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(found.into_iter().map(|(_, _, row)| row).collect())
}

/// Civil date of a day count (days since 1970-01-01).
fn civil(days: i32) -> (i32, u32, u32) {
    let date = super::rows::date(days);
    let mut parts = date.split('-').map(|p| p.parse::<i64>().unwrap_or(0));
    let (y, m, d) = (
        parts.next().unwrap_or(1970),
        parts.next().unwrap_or(1),
        parts.next().unwrap_or(1),
    );
    (y as i32, m as u32, d as u32)
}

/// The Area's Records on the days `from`..`until` in `zone`, with the forecast (C13): the Area's
/// Protein through the calendar source, with one window of whole months.
async fn calendar(
    engine: &engine::Engine,
    from: i32,
    until: i32,
    zone: &str,
    area: &str,
) -> Result<Vec<J>, String> {
    let mut query: J = serde_json::from_str(area)
        .map_err(|e| format!("the Area's query could not be read: {e}"))?;
    let object = query
        .as_object_mut()
        .ok_or("the Area's query is not a Protein")?;
    object.remove("arrange");
    if object.get("source").and_then(J::as_str) != Some("record") {
        return Err("the calendar shows Areas of Records".into());
    }
    if object.get("aggregate").is_some_and(|a| !a.is_null()) {
        return Err("the calendar cannot show an aggregate".into());
    }
    let (y, m, d) = civil(from);
    let (y2, m2, d2) = civil(until);
    if d != 1 || d2 != 1 || (y2 * 12 + m2 as i32) <= (y * 12 + m as i32) {
        return Err("the calendar shows whole months".into());
    }
    let first = nucleus::projection::Window::month(y, m, zone.to_string())?;
    let last = nucleus::projection::Window::month(y2, m2, zone.to_string())?;
    let window = json!({ "from_ms": first.from_ms, "until_ms": last.from_ms, "timezone": zone });
    let mut filter: Vec<J> = object
        .get("where")
        .and_then(J::as_array)
        .map(|w| {
            w.iter()
                .filter(|p| {
                    p.get("projection_window").is_none() && p.get("rolling_window").is_none()
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    filter.push(json!({ "projection_window": window }));
    object.insert("where".into(), J::Array(filter));
    object.insert("source".into(), json!("calendar"));
    object.insert("fields".into(), J::Null);
    object.insert("include".into(), json!({}));
    let protein: protein::Protein = serde_json::from_value(query).map_err(failed)?;
    if let Ok(context) = protein::calendar::context(&protein, None) {
        engine.request_projection(context).await.map_err(failed)?;
    }
    let rows = protein::execute(&engine.store, &protein)
        .await
        .map_err(failed)?;
    Ok(rows
        .iter()
        .map(|r| {
            if text(r, "kind") == "projection-status" {
                return json!({ "uid": r["uid"], "head": r.get("status"), "origin": "status" });
            }
            let origin = r.get("origin").and_then(|o| o.get("kind")).and_then(J::as_str).unwrap_or("manual");
            json!({
                "uid": r["uid"], "head": r.get("head"), "start_date": r.get("start_date"), "due_date": r.get("due_date"),
                "origin": origin, "amount": r.get("quantity").map(|q| q.as_str().map_or_else(|| q.to_string(), str::to_string)),
                "source_record": r.get("record_uid"),
            })
        })
        .collect())
}

impl super::Adapter {
    /// The uid of a Record Content names by id, if this run has seen it.
    fn board_uid(&self, record: RecordId) -> Result<String, std::sync::Arc<str>> {
        lock(&self.interner)
            .uid(record)
            .map(|u| u.to_string())
            .ok_or_else(|| Arc::from("unknown Record"))
    }

    /// A subscription to one of Boards' queries: computed here (`super::computed`), with the uid of
    /// the Record it names.
    pub(super) fn boards_subscribe(&mut self, sub: SubId, query: BoardQuery, demand: &SubDemand) {
        let target = named(&query).and_then(|record| self.board_uid(record).ok());
        self.computed_subscribe(sub, Arc::new(Board { query, target }), demand);
    }

    /// One of Boards' typed actions: assertions through the edit journal, a Stop to the assistant,
    /// the rest as the engine's actions, whose receipts name what they made.
    pub(super) async fn boards_action(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        action: lince_boards::outbox::Action,
    ) {
        use engine::record_change::Mutation;
        use lince_boards::outbox::Action as A;
        match action {
            A::Assert {
                record,
                concept,
                pinned,
                target,
                address,
                amount,
                unit,
            } => {
                let mutation = Mutation::Assertion {
                    predicate: pinned.unwrap_or(concept).to_string(),
                    object: target.or(address).map(|t| t.to_string()),
                    quantity: amount.map(|a| a.to_string()),
                    unit: unit.map(|u| u.to_string()),
                };
                self.journal(session, id, record, mutation, Vec::new())
                    .await;
            }
            A::Retract { record, assertion } => match self.board_uid(assertion) {
                Ok(assertion) => {
                    self.journal(
                        session,
                        id,
                        record,
                        Mutation::RetractAssertion { assertion },
                        Vec::new(),
                    )
                    .await
                }
                Err(_) => self.receipt(id, Err(Arc::from("unknown assertion"))),
            },
            A::Number {
                record,
                concept,
                position,
            } => {
                self.journal(
                    session,
                    id,
                    record,
                    Mutation::NumberAssertion {
                        predicate: concept.to_string(),
                        position,
                    },
                    Vec::new(),
                )
                .await;
            }
            A::Stop { thread } => {
                let Ok(thread) = self.board_uid(thread) else {
                    return self.receipt(id, Err(Arc::from("unknown thread")));
                };
                let replies = session
                    .handle(transport::ClientMessage::Fiote {
                        id: nucleus::new_uid("stop"),
                        request: cell::FioteRequest::Stop { thread },
                    })
                    .await;
                let result = match replies.into_iter().next() {
                    Some(transport::ServerMessage::Fiote { .. }) => Ok(MutationOk {
                        record_rev: 0,
                        warnings: Vec::new(),
                        created: None,
                    }),
                    Some(transport::ServerMessage::Error { message, .. }) => {
                        Err(Arc::from(message))
                    }
                    _ => Err(Arc::from("the assistant did not answer")),
                };
                self.receipt(id, result);
            }
            message @ (A::CreateMessage { .. } | A::PostMessage { .. }) => {
                let result = self.send_message(session, message).await;
                self.receipt(id, result);
            }
            other => {
                let result = self.board_act(other).await;
                self.receipt(id, result);
            }
        }
    }

    /// A typed action that is one of the engine's actions.
    async fn board_act(
        &mut self,
        action: lince_boards::outbox::Action,
    ) -> Result<MutationOk, Arc<str>> {
        use engine::actions::Action as E;
        use lince_boards::outbox::Action as A;
        use nucleus::vocabulary::Command as V;
        match action {
            A::CreateThread { record, title } => {
                let target = self.board_uid(record)?;
                self.act(E::CreateThread {
                    target,
                    head: title.to_string(),
                })
                .await
            }
            A::CreateLingua { name, organ } => {
                let organ = self.organ_or_local(organ).await?;
                self.act(E::Vocabulary {
                    request: nucleus::vocabulary::Command::CreateVocabulary {
                        name: name.to_string(),
                        organ,
                    },
                })
                .await
            }
            A::CreateConcept { lingua, name } => {
                let lingua = self
                    .board_uid(lingua)
                    .map_err(|_| Arc::<str>::from("unknown Lingua"))?;
                self.act(E::CreateConcept {
                    lingua,
                    name: name.to_string(),
                    parents: Vec::new(),
                })
                .await
            }
            A::SetIdentity { record, concept } => {
                let (subject, concept) = (self.board_uid(record)?, self.board_uid(concept)?);
                self.act(E::SetIdentity {
                    subject,
                    predicate: Some(concept),
                })
                .await
            }
            A::AddTerm {
                concept,
                name,
                language,
                preferred,
                personal,
            } => {
                let concept = self
                    .board_uid(concept)
                    .map_err(|_| Arc::<str>::from("unknown concept"))?;
                self.act(E::Vocabulary {
                    request: nucleus::vocabulary::Command::AddTerm {
                        concept,
                        name: name.to_string(),
                        language: language.to_string(),
                        preferred,
                        personal,
                    },
                })
                .await
            }
            A::ReviseDefinition {
                concept,
                definition,
            } => {
                let concept = self
                    .board_uid(concept)
                    .map_err(|_| Arc::<str>::from("unknown concept"))?;
                let versions =
                    store::vocabulary::definition_versions(&self.runtime.engine.store.pool)
                        .await
                        .map_err(|e| Arc::<str>::from(e.to_string()))?;
                let expected_revision = versions
                    .get(&concept)
                    .and_then(|v| v.last())
                    .map(|v| v.revision)
                    .ok_or_else(|| Arc::<str>::from("Choose a saved source Concept"))?;
                self.act(E::Vocabulary {
                    request: nucleus::vocabulary::Command::ReviseDefinition {
                        concept,
                        expected_revision,
                        definition: definition.to_string(),
                    },
                })
                .await
            }
            A::Publish { lingua } => {
                let vocabulary = self
                    .board_uid(lingua)
                    .map_err(|_| Arc::<str>::from("Choose a published Vocabulary"))?;
                let lingua = store::linguas::get(&self.runtime.engine.store.pool, &vocabulary)
                    .await
                    .map_err(|e| Arc::<str>::from(e.to_string()))?
                    .ok_or_else(|| Arc::<str>::from("Choose a published Vocabulary"))?;
                self.vocabulary(V::Publish {
                    vocabulary,
                    expected_revision: lingua.revision,
                })
                .await
            }
            A::Withdraw { publication } => {
                let publication = self.board_uid(publication)?;
                self.vocabulary(V::Withdraw { publication }).await
            }
            A::Adopt { publication, organ } => {
                let (publication, organ) = (
                    self.board_uid(publication)?,
                    self.organ_or_local(organ).await?,
                );
                self.vocabulary(V::Adopt { publication, organ }).await
            }
            A::AdoptPackage { package, organ } => {
                let organ = self.organ_or_local(organ).await?;
                self.vocabulary(V::AdoptPackage {
                    package: package.to_string(),
                    organ,
                })
                .await
            }
            A::ImportTranslations { package } => {
                self.vocabulary(V::ImportTranslations {
                    package: package.to_string(),
                })
                .await
            }
            A::SetLanguage { language } => {
                self.vocabulary(V::SetLanguage {
                    language: language.to_string(),
                })
                .await
            }
            A::SetContext { context } => {
                self.vocabulary(V::SetTerminologyContext {
                    context: context.to_string(),
                })
                .await
            }
            A::PreferTerm { concept, term } => {
                let (concept, term) = (self.board_uid(concept)?, self.board_uid(term)?);
                self.vocabulary(V::PreferTerm { concept, term }).await
            }
            A::UseWording { concept, wording } => {
                let concept = self.board_uid(concept)?;
                self.vocabulary(V::UseWording {
                    concept,
                    wording: wording.to_string(),
                })
                .await
            }
            A::HideTerm { term, hidden } => {
                let term = self.board_uid(term)?;
                self.vocabulary(V::HideTerm { term, hidden }).await
            }
            A::RestoreOriginal { concept } => {
                let concept = self.board_uid(concept)?;
                self.vocabulary(V::RestoreOriginal { concept }).await
            }
            A::ResetWording { concept } => {
                let concept = self.board_uid(concept)?;
                self.vocabulary(V::ResetTerminology { concept }).await
            }
            A::BindFeature {
                feature,
                concept,
                enabled,
                write,
            } => {
                let concept = self.board_uid(concept)?;
                let binding =
                    store::vocabulary::feature_binding(&self.runtime.engine.store.pool, &feature)
                        .await
                        .map_err(|e| Arc::<str>::from(e.to_string()))?;
                self.vocabulary(V::BindFeature {
                    feature: feature.to_string(),
                    concept,
                    enabled,
                    write,
                    expected_revision: binding.revision,
                })
                .await
            }
            A::CreateMeaning {
                lingua,
                name,
                language,
                definition,
            } => {
                let vocabulary = self
                    .board_uid(lingua)
                    .map_err(|_| Arc::<str>::from("unknown Lingua"))?;
                self.vocabulary(V::CreateConcept {
                    vocabulary,
                    name: name.to_string(),
                    language: language.to_string(),
                    definition: definition.to_string(),
                    derived_from: None,
                })
                .await
            }
            A::KeepReference {
                source,
                item,
                organ,
            } => {
                let organ = self.organ_or_local(organ).await?;
                let request = nucleus::knowledge::Command::Reference {
                    source: source.to_string(),
                    item: item.to_string(),
                    organ,
                };
                match self
                    .runtime
                    .engine
                    .act(E::Knowledge { request }, None)
                    .await
                {
                    Ok(outcome) => {
                        let created = outcome
                            .data
                            .as_ref()
                            .and_then(|d| d["record_uid"].as_str())
                            .map(|uid| lock(&self.interner).id(uid));
                        Ok(MutationOk {
                            record_rev: 0,
                            warnings: outcome.warnings.into_iter().map(Arc::from).collect(),
                            created,
                        })
                    }
                    Err(e) => Err(Arc::from(e.to_string())),
                }
            }
            A::Knowledge { change } => {
                use lince_boards::ontology::KnowledgeChange as C;
                use nucleus::knowledge::Command as K;
                let request = match C::parse(&change)
                    .ok_or_else(|| Arc::<str>::from("This knowledge change could not be read"))?
                {
                    C::InstallArchive { package } => K::InstallArchive {
                        package: package.to_string(),
                    },
                    C::ReplaceArchive { source, package } => K::ReplaceArchive {
                        source: source.to_string(),
                        package: package.to_string(),
                    },
                    C::RemoveSource { source } => K::RemoveSource {
                        source: source.to_string(),
                    },
                    C::ImportDump {
                        format,
                        text,
                        language,
                    } => K::ImportDump {
                        format: format.to_string(),
                        text: text.to_string(),
                        language: language.to_string(),
                    },
                    C::Import { package, organ } => K::Import {
                        package: package.to_string(),
                        organ: self.organ_or_local(organ).await?,
                    },
                    C::MapMeaning {
                        source,
                        external,
                        kind,
                        concept,
                    } => K::MapMeaning {
                        source: source.to_string(),
                        external: external.to_string(),
                        kind: serde_json::from_value(J::String(kind.to_string()))
                            .map_err(|_| Arc::<str>::from("Map as a predicate or a unit"))?,
                        concept: self
                            .board_uid(concept)
                            .map_err(|_| Arc::<str>::from("Choose a local Concept"))?,
                    },
                    C::ClearCache => K::ClearCache { source: None },
                    C::Save { preview } => K::Save {
                        preview: preview.to_string(),
                    },
                    C::ApplyUpdate {
                        review,
                        fields,
                        fork,
                    } => K::ApplyUpdate {
                        review: review.to_string(),
                        fields: fields
                            .iter()
                            .filter_map(|f| serde_json::from_value(J::String(f.to_string())).ok())
                            .collect(),
                        fork,
                    },
                };
                self.act(E::Knowledge { request }).await
            }
            A::InviteGroup {
                thread,
                name,
                organs,
            } => {
                let thread = self
                    .board_uid(thread)
                    .map_err(|_| Arc::<str>::from("unknown thread"))?;
                let organs = organs
                    .into_iter()
                    .map(|o| self.board_uid(o))
                    .collect::<Result<Vec<_>, _>>()?;
                self.act(E::ProposeGroup {
                    thread,
                    title: name.to_string(),
                    organs,
                })
                .await
            }
            A::Assert { .. } | A::Retract { .. } | A::Number { .. } | A::Stop { .. } => {
                Err(Arc::from("this action goes through the edit journal"))
            }
            A::CreateMessage { .. } | A::PostMessage { .. } => {
                Err(Arc::from("a message goes through the local session"))
            }
        }
    }

    /// A person's message as the engine's action: its body with its mentions as links, and its
    /// parts.
    fn message_action(
        &self,
        action: lince_boards::outbox::Action,
    ) -> Result<engine::actions::Action, Arc<str>> {
        use lince_boards::outbox::Action as A;
        let (thread, body, content) = match action {
            A::CreateMessage { thread, body } => (thread, body.to_string(), Vec::new()),
            A::PostMessage {
                thread,
                body,
                mentions,
                parts,
                literal: _,
            } => {
                let body = {
                    let interner = lock(&self.interner);
                    threads::post_body(&body, &mentions, |r| interner.uid(r).map(|u| u.to_string()))
                };
                let content = threads::message_parts(parts).map_err(Arc::<str>::from)?;
                (thread, body, content)
            }
            _ => return Err(Arc::from("this action is not a message")),
        };
        let thread = self
            .board_uid(thread)
            .map_err(|_| Arc::<str>::from("unknown thread"))?;
        Ok(engine::actions::Action::CreateMessage {
            thread,
            body,
            content,
            author: None,
            state: nucleus::MessageState::Finished,
            parent: None,
            references: Vec::new(),
        })
    }

    /// A person's message, sent as the local session sends one: the Fiotes it addresses start
    /// their replies, once, and the message is saved with the first of them, or alone when none
    /// answers.
    async fn send_message(
        &mut self,
        session: &mut transport::Session,
        action: lince_boards::outbox::Action,
    ) -> Result<MutationOk, Arc<str>> {
        let action = self.message_action(action)?;
        let replies = session
            .handle(transport::ClientMessage::Act {
                id: nucleus::new_uid("act"),
                action,
            })
            .await;
        match replies.into_iter().next() {
            Some(transport::ServerMessage::ActionOk {
                created, warnings, ..
            }) => Ok(MutationOk {
                record_rev: 0,
                warnings: warnings.into_iter().map(Arc::from).collect(),
                created: created.as_deref().map(|uid| lock(&self.interner).id(uid)),
            }),
            Some(transport::ServerMessage::Error { message, .. }) => Err(Arc::from(message)),
            _ => Err(Arc::from("the message was not saved")),
        }
    }

    /// One of the vocabulary's commands.
    async fn vocabulary(
        &mut self,
        request: nucleus::vocabulary::Command,
    ) -> Result<MutationOk, Arc<str>> {
        self.act(engine::actions::Action::Vocabulary { request })
            .await
    }

    /// The Organ this Cell manages.
    async fn local_organ(&mut self) -> Result<String, Arc<str>> {
        match store::cells::local(&self.runtime.engine.store.pool).await {
            Ok(Some(cell)) => Ok(cell.organ_uid),
            Ok(None) => Err(Arc::from("this Cell has no Organ to own the Lingua")),
            Err(e) => Err(Arc::from(e.to_string())),
        }
    }

    /// The Organ chosen in the ontology ("Organ (create or adopt into)"), else this Cell's.
    async fn organ_or_local(&mut self, organ: Option<RecordId>) -> Result<String, Arc<str>> {
        match organ {
            Some(organ) => self
                .board_uid(organ)
                .map_err(|_| Arc::from("Choose an Organ")),
            None => self.local_organ().await,
        }
    }

    /// A write of a field the boards' rows offer ([`writes`]): a message's `parts` become its
    /// content extension (B-37); a date written to a field that holds a timestamp keeps its time of
    /// day and offset (B-52).
    pub(super) async fn boards_write(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        record: RecordId,
        field: FieldId,
        value: Value,
    ) {
        use engine::record_change::{Mutation, WorkField};
        if matches!(field, fields::START_DATE | fields::DUE_DATE) {
            let Value::Date(day) = value else {
                return self
                    .edit(session, id, record, field, value, Vec::new())
                    .await;
            };
            let Ok(uid) = self.board_uid(record) else {
                return self.receipt(id, Err(Arc::from("unknown Record")));
            };
            let work = store::records::get_extension(&self.runtime.engine.store.pool, &uid, "work")
                .await
                .ok()
                .flatten();
            let (key, field) = if field == fields::START_DATE {
                ("start", WorkField::Start)
            } else {
                ("due", WorkField::Due)
            };
            let value = threads::keep_time(
                work.as_ref().and_then(|w| w[key].as_str()),
                &super::rows::date(day),
            );
            return self
                .journal(
                    session,
                    id,
                    record,
                    Mutation::Work {
                        field,
                        value: J::String(value),
                    },
                    Vec::new(),
                )
                .await;
        }
        let result = if let Some(r) = self.ontology_write(record, field, &value).await {
            r
        } else if Some(field) == *PERSONAL || Some(field) == *VISIBILITY {
            self.membership_write(record, field, &value).await
        } else if Some(field) == *PARTS {
            match (&value, self.board_uid(record)) {
                (Value::Text(t), Ok(target)) => match threads::content_extension(t) {
                    Ok(fds) => {
                        self.act(engine::actions::Action::SetExtension {
                            target,
                            namespace: "lince.message-content".into(),
                            fds,
                        })
                        .await
                    }
                    Err(e) => Err(Arc::from(e)),
                },
                (_, Err(e)) => Err(e),
                _ => Err(Arc::from("this field takes text")),
            }
        } else {
            Err(Arc::from("this field cannot be edited here yet"))
        };
        self.receipt(id, result);
    }

    /// A write of the ontology's list fields on one of its rows (B-29), as the engine's actions in
    /// order; `None` when the row is not the ontology's. A list write stops at its first refusal.
    async fn ontology_write(
        &mut self,
        record: RecordId,
        field: FieldId,
        value: &Value,
    ) -> Option<Result<MutationOk, Arc<str>>> {
        let name = fields::name(field)?;
        if !ONTOLOGY.contains(&Some(field)) && Some(field) != *PERSONAL {
            return None;
        }
        let uid = self.board_uid(record).ok()?;
        let json = match value {
            Value::Text(t) => J::String(t.to_string()),
            Value::Bool(b) => J::Bool(*b),
            Value::None => J::Null,
            Value::Ids(ids) => {
                let interner = lock(&self.interner);
                match ids
                    .iter()
                    .map(|id| interner.uid(*id).map(|u| J::String(u.to_string())))
                    .collect::<Option<Vec<_>>>()
                {
                    Some(uids) => J::Array(uids),
                    None => return Some(Err(Arc::from("unknown Record"))),
                }
            }
            other => J::String(other.display().to_string()),
        };
        let actions = match ontology::write(&self.runtime.engine, &uid, name, &json).await? {
            Ok(actions) => actions,
            Err(e) => return Some(Err(Arc::from(e))),
        };
        let mut done = Ok(MutationOk {
            record_rev: 0,
            warnings: Vec::new(),
            created: None,
        });
        for action in actions {
            done = self.act(action).await;
            if done.is_err() {
                break;
            }
        }
        Some(done)
    }

    /// A deletion of a notice (dismissed from the log), a Lingua, a concept or a term (retired at
    /// its current revision): hidden at once by the board, refused with its reason here.
    pub(super) async fn boards_delete(&mut self, uid: &str) -> Result<MutationOk, Arc<str>> {
        use engine::actions::Action as E;
        let done = Ok(MutationOk {
            record_rev: 0,
            warnings: Vec::new(),
            created: None,
        });
        if let Some(id) = uid.strip_prefix("notice:") {
            let id = id
                .parse::<u64>()
                .map_err(|_| Arc::<str>::from("unknown notice"))?;
            utils::diagnostics::Diagnostics::global().dismiss(id);
            return done;
        }
        if uid.starts_with("g_") {
            return self.act(E::DeleteLingua { lingua: uid.into() }).await;
        }
        if uid.starts_with("c_") {
            return self
                .act(E::DeleteConcept {
                    concept: uid.into(),
                })
                .await;
        }
        let term = store::vocabulary::get_term(&self.runtime.engine.store.pool, uid)
            .await
            .map_err(|e| Arc::<str>::from(e.to_string()))?
            .ok_or_else(|| Arc::<str>::from("Term unavailable"))?;
        self.vocabulary(nucleus::vocabulary::Command::RetireTerm {
            term: uid.into(),
            expected_revision: term.revision,
        })
        .await
    }

    /// A membership row's write (B-51): a Person row's `personal` admits or revokes it, a member
    /// row's `visibility` "removed" removes the member.
    async fn membership_write(
        &mut self,
        record: RecordId,
        field: FieldId,
        value: &Value,
    ) -> Result<MutationOk, Arc<str>> {
        use engine::actions::Action as E;
        let uid = self.board_uid(record)?;
        if Some(field) == *PERSONAL
            && let Some((root, person)) = calls::person_of(&uid)
        {
            let Value::Bool(allowed) = value else {
                return Err(Arc::from("admission is yes or no"));
            };
            return self
                .act(E::SetGroupPerson {
                    root: root.into(),
                    person: person.into(),
                    allowed: *allowed,
                })
                .await;
        }
        if Some(field) == *VISIBILITY
            && let Some((root, organ)) = calls::member_of(&uid)
        {
            return match value {
                Value::Text(t) if &**t == "removed" => {
                    self.act(E::RemoveGroupOrgan {
                        root: root.into(),
                        organ: organ.into(),
                    })
                    .await
                }
                _ => Err(Arc::from("A member can only be removed here")),
            };
        }
        Err(Arc::from("this field cannot be edited here yet"))
    }

    /// An attachment's bytes (B-39), read on the Cell's runtime like any fetch (at most `FETCHES` at
    /// once, cancellable); the answer comes back to the run loop.
    pub(super) fn boards_fetch(
        &mut self,
        id: FetchId,
        (message, index): (RecordId, usize),
        max_bytes: u64,
    ) {
        let engine = Arc::clone(&self.runtime.engine);
        let answers = self.fetched.clone();
        let turns = Arc::clone(&self.fetching);
        let message = self.board_uid(message);
        let task = tokio::spawn(async move {
            let _turn = turns.acquire_owned().await;
            let result = match message {
                Ok(message) => threads::attachment_bytes(&engine, message, index, max_bytes).await,
                Err(_) => Err(Arc::from("The attachment is unavailable or still syncing.")),
            };
            let _ = answers.send((id, result));
        });
        self.fetches.insert(id, task.abort_handle());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completions_rank_exact_then_prefix_then_the_rest() {
        let rows: Vec<(String, J)> = ["deploy", "dep", "redeploy", "depth", "adept"]
            .iter()
            .map(|n| (n.to_string(), json!({ "uid": n })))
            .collect();
        let order: Vec<String> = ranked(rows, "dep")
            .iter()
            .map(|r| text_of(r, "uid"))
            .collect();
        assert_eq!(order, ["dep", "deploy", "depth", "adept", "redeploy"]);
        let many: Vec<(String, J)> = (0..30)
            .map(|i| (format!("c{i:02}"), json!({ "uid": i })))
            .collect();
        assert_eq!(ranked(many, "c").len(), COMPLETIONS);
    }

    #[test]
    fn which_changes_concern_which_query() {
        use super::super::computed::Query as _;
        use super::super::packages::Resolved;
        use transport::SyncEvent;
        let board = |q: BoardQuery| Board {
            query: q,
            target: None,
        };
        let (data, projection, ephemeral) = (
            SyncEvent::Refresh,
            SyncEvent::Projection,
            SyncEvent::Ephemeral,
        );
        let (data, projection, ephemeral) = (
            Event::Sync(&data),
            Event::Sync(&projection),
            Event::Sync(&ephemeral),
        );
        assert!(board(BoardQuery::Notices).concerns(&Event::Notices, None));
        assert!(!board(BoardQuery::Notices).concerns(&data, None));
        assert!(
            board(BoardQuery::Notices).reads_notices()
                && !board(BoardQuery::Linguas).reads_notices()
        );
        assert!(board(BoardQuery::Threads { record: 1 }).concerns(&data, None));
        assert!(!board(BoardQuery::Threads { record: 1 }).concerns(&projection, None));
        assert!(
            !board(BoardQuery::Threads { record: 1 }).concerns(&ephemeral, None),
            "no data changed"
        );
        let month = board(BoardQuery::Calendar {
            from: 0,
            until: 31,
            zone: "UTC".into(),
            area: "{}".into(),
        });
        assert!(
            month.concerns(&projection, None)
                && month.concerns(&data, None)
                && !month.concerns(&Event::Notices, None)
        );
        assert!(
            !board(BoardQuery::Inspect(Inspect::Package {
                package: "{}".into()
            }))
            .concerns(&data, None),
            "a pasted package is its own input"
        );
        assert!(
            Resolved::List {
                organ: None,
                offset: 0
            }
            .concerns(&data, None)
        );
        assert!(
            !Resolved::List {
                organ: Some("r-contact".into()),
                offset: 0
            }
            .concerns(&data, None)
        );
    }

    #[test]
    fn every_query_that_names_a_record_says_which() {
        assert_eq!(named(&BoardQuery::Calls { thread: 4 }), Some(4));
        assert_eq!(
            named(&BoardQuery::Inspect(Inspect::FeaturePreview {
                feature: "thread".into(),
                concept: 5,
                enabled: true,
                write: false
            })),
            Some(5)
        );
        assert_eq!(named(&BoardQuery::Mentions { text: "a".into() }), None);
        assert!(
            writes(fields::START_DATE)
                && writes(fields::id("parts").unwrap())
                && !writes(fields::HEAD)
        );
    }

    /// The fields of the rows this module makes, beside `uid`: each must be in the Program's
    /// catalogue (`crate::fields`), or Content never sees it.
    const FIELDS: [&str; 46] = [
        "source",
        "message",
        "occurrences",
        "last_seen",
        "predicate",
        "predicate_id",
        "target",
        "address",
        "amount",
        "unit_name",
        "role",
        "name",
        "original_name",
        "concept_id",
        "origin",
        "source_record",
        "author_name",
        "message_state",
        "head",
        "slug",
        "kind",
        "author",
        "execution",
        "public",
        "origin_verified",
        "version",
        "permissions",
        "licenses",
        "credits",
        "payload",
        "visibility",
        "concept_count",
        "organ_count",
        "permanent",
        "parents",
        "linguas",
        "privacy",
        "body",
        "parts",
        "plan",
        "tool",
        "transcript",
        "mentions",
        "delivery",
        "delivery_error",
        "created_at",
    ];

    #[test]
    fn every_field_of_the_rows_is_in_the_catalogue() {
        for name in FIELDS.into_iter().chain(["start_date", "due_date"]) {
            assert!(
                crate::fields::id(name).is_some(),
                "{name} is in the catalogue"
            );
        }
    }

    #[test]
    fn days_become_civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_781), (2026, 11, 24));
    }
}
