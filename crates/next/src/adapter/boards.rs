//! Boards' typed queries (`lince_tools_boards::queries::BoardQuery`), answered by the adapter.
//!
//! Each is a result the adapter computes from the Cell. The notice log comes from
//! `utils::diagnostics`. A Record's assertions, with names resolved, come from store reads, since
//! the backend's assertion source has no per-Record filter. Completions of concepts and Records
//! are ranked here, since the backend has no ranked completion. A month of a Protein Area runs
//! through the calendar source; a Record's threads and a thread's messages are Record queries.
//! A `nucleus::rows::Feed` makes the snapshots and deltas a watched query would, so Content's
//! windows, acknowledgements and resynchronisation work as for any subscription. Results are
//! computed on the Cell's runtime, off the adapter's loop, and again on each change that may
//! concern them; an unchanged result sends nothing.

use std::collections::HashMap;

use lince_tools_boards::queries::{BoardQuery, Complete};
use nucleus::rows::{Feed, ResultSet};
use serde_json::{Value as J, json};

/// At most this many completions (E25).
const COMPLETIONS: usize = 12;

/// What a computed subscription answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Query {
    /// One of Boards' typed queries.
    Board(BoardQuery),
    /// Sand packages, for the Organ's component library (`super::packages`).
    Packages(super::packages::Resolved),
}

/// A subscription to one of Boards' queries, or another result the adapter computes.
pub struct Board {
    pub query: Query,
    /// The Record the query is about, as a uid (assertions, threads, messages).
    pub target: Option<String>,
    pub feed: Feed,
    /// The newest result.
    pub result: Option<ResultSet>,
    /// Results computed so far: the epoch of the next result set.
    pub epoch: u64,
    /// A computation is under way; `again` when a change arrived meanwhile.
    pub running: bool,
    pub again: bool,
}

impl Board {
    pub fn new(query: Query, target: Option<String>, feed: Feed) -> Board {
        Board { query, target, feed, result: None, epoch: 0, running: false, again: false }
    }
}

/// A change from the Cell, as far as Boards' queries care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Facts were committed, or everything may have changed (a refresh).
    Data,
    /// The forecast changed.
    Projection,
    /// The notice log changed.
    Notices,
}

/// Whether the query is one the adapter answers (the ontology's queries are not yet).
pub fn answered(query: &BoardQuery) -> bool {
    matches!(query, BoardQuery::Notices | BoardQuery::Assertions { .. } | BoardQuery::Complete { .. } | BoardQuery::Calendar { .. } | BoardQuery::Threads { .. } | BoardQuery::Messages { .. } | BoardQuery::Linguas | BoardQuery::Concepts)
}

/// Whether a change may change the query's result. A contact's catalogue or package is fetched
/// once per subscription: nothing here tells when the contact changes it.
pub fn concerns(query: &Query, event: Event) -> bool {
    use super::packages::Resolved;
    match (query, event) {
        (Query::Board(BoardQuery::Notices), e) => e == Event::Notices,
        (Query::Board(BoardQuery::Calendar { .. }), e) => e != Event::Notices,
        (Query::Board(_), e) => e == Event::Data,
        (Query::Packages(Resolved::List { organ, .. } | Resolved::Inspect { organ, .. }), e) => organ.is_none() && e == Event::Data,
    }
}

/// The query's rows, each with its `uid` (its identity) and the catalogue's field names.
pub async fn rows(engine: &engine::Engine, query: &Query, target: Option<&str>) -> Result<Vec<J>, String> {
    match query {
        Query::Board(query) => board_rows(engine, query, target).await,
        Query::Packages(query) => super::packages::rows(engine, query).await,
    }
}

/// A board query's rows, with Boards' field names.
async fn board_rows(engine: &engine::Engine, query: &BoardQuery, target: Option<&str>) -> Result<Vec<J>, String> {
    let target = || target.ok_or_else(|| "unknown Record".to_string());
    match query {
        BoardQuery::Notices => Ok(notices()),
        BoardQuery::Assertions { .. } => assertions(engine, target()?).await,
        BoardQuery::Complete { kind: Complete::Concepts, text } => concepts(engine, text).await,
        BoardQuery::Complete { kind: Complete::Records, text } => records(engine, text).await,
        BoardQuery::Calendar { from, until, zone, area } => calendar(engine, *from, *until, zone, area).await,
        BoardQuery::Threads { .. } => threads(engine, target()?).await,
        BoardQuery::Messages { .. } => messages(engine, target()?).await,
        BoardQuery::Linguas => linguas(engine).await,
        BoardQuery::Concepts => all_concepts(engine).await,
        _ => Err("this board query is not answered yet".into()),
    }
}

fn failed(error: impl std::fmt::Display) -> String {
    error.to_string()
}

async fn run(engine: &engine::Engine, query: J) -> Result<Vec<J>, String> {
    let protein: protein::Protein = serde_json::from_value(query).map_err(failed)?;
    protein::execute(&engine.store, &protein).await.map_err(failed)
}

fn text<'a>(row: &'a J, key: &str) -> &'a str {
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
    let mut linguas = store::linguas::linguas_for_concepts(pool, &uids).await.map_err(failed)?;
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
    let pool = &engine.store.pool;
    let found = store::assertions::for_subjects(pool, &[record.to_string()]).await.map_err(failed)?;
    let names = store::vocabulary::display_names(pool, None).await.map_err(failed)?;
    let targets: Vec<&str> = found.iter().filter_map(|a| a.object_uid.as_deref()).collect();
    let slugs: HashMap<String, String> = if targets.is_empty() {
        HashMap::new()
    } else {
        store::records::get_many(pool, &targets).await.map_err(failed)?.into_iter().filter_map(|r| r.slug.map(|s| (r.uid, s))).collect()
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
    rows.sort_by(|(a, _), (b, _)| (a != needle, !a.starts_with(needle), a).cmp(&(b != needle, !b.starts_with(needle), b)));
    rows.into_iter().take(COMPLETIONS).map(|(_, row)| row).collect()
}

/// Concepts whose terms contain the text (E25, E26).
async fn concepts(engine: &engine::Engine, text: &str) -> Result<Vec<J>, String> {
    let needle = text.trim().to_lowercase();
    let query = if needle.is_empty() { json!({ "source": "concept" }) } else { json!({ "source": "concept", "where": [{ "text_contains": needle }] }) };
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
            (lower.contains(&needle) || head.to_lowercase().contains(&needle)).then(|| (lower, json!({ "uid": r["uid"], "slug": slug, "head": head })))
        })
        .collect();
    Ok(ranked(found, &needle))
}

/// Civil date of a day count (days since 1970-01-01).
fn civil(days: i32) -> (i32, u32, u32) {
    let date = super::rows::date(days);
    let mut parts = date.split('-').map(|p| p.parse::<i64>().unwrap_or(0));
    let (y, m, d) = (parts.next().unwrap_or(1970), parts.next().unwrap_or(1), parts.next().unwrap_or(1));
    (y as i32, m as u32, d as u32)
}

/// The Area's Records on the days `from`..`until` in `zone`, with the forecast (C13): the Area's
/// Protein through the calendar source, with one window of whole months.
async fn calendar(engine: &engine::Engine, from: i32, until: i32, zone: &str, area: &str) -> Result<Vec<J>, String> {
    let mut query: J = serde_json::from_str(area).map_err(|e| format!("the Area's query could not be read: {e}"))?;
    let object = query.as_object_mut().ok_or("the Area's query is not a Protein")?;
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
        .map(|w| w.iter().filter(|p| p.get("projection_window").is_none() && p.get("rolling_window").is_none()).cloned().collect())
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
    let rows = protein::execute(&engine.store, &protein).await.map_err(failed)?;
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

/// A Record's threads, oldest first (T6).
async fn threads(engine: &engine::Engine, record: &str) -> Result<Vec<J>, String> {
    let query = json!({
        "source": "record",
        "where": [{ "kind_eq": "thread" }, { "quantity_gt": "0" }, { "relation": { "kind": "feature:thread", "direction": "out", "other": record } }],
        "fields": ["uid", "head", "created_at"],
        "order": [{ "asc": "created_at" }],
    });
    Ok(run(engine, query).await?.iter().map(|r| json!({ "uid": r["uid"], "head": r.get("head") })).collect())
}

/// A thread's messages, newest first (T7); Content's window takes the newest it shows.
async fn messages(engine: &engine::Engine, thread: &str) -> Result<Vec<J>, String> {
    let query = json!({
        "source": "record",
        "where": [{ "kind_eq": "message" }, { "quantity_gt": "0" }, { "relation": { "kind": "feature:message", "direction": "out", "other": thread } }],
        "fields": ["uid", "body", "created_at", "organ", "extension"],
        "include": { "extension": { "namespace": "lince.message" } },
        "order": [{ "desc": "created_at" }],
    });
    let rows = run(engine, query).await?;
    let extension = |r: &J| r.get("extension").and_then(|e| e.get("lince.message").or(Some(e))).cloned().unwrap_or(J::Null);
    // The author: the message's own, else its Organ (names of private conversations approximate).
    let authors: Vec<String> = rows.iter().filter_map(|r| extension(r).get("author").and_then(J::as_str).map(str::to_string).or_else(|| r.get("organ").and_then(J::as_str).map(str::to_string))).collect();
    let refs: Vec<&str> = authors.iter().map(String::as_str).collect();
    let names = if refs.is_empty() { HashMap::new() } else { store::records::live_heads_for(&engine.store.pool, &refs).await.map_err(failed)? };
    Ok(rows
        .iter()
        .map(|r| {
            let ext = extension(r);
            let author = ext.get("author").and_then(J::as_str).or_else(|| r.get("organ").and_then(J::as_str));
            let state = match ext.get("state").and_then(J::as_str) {
                Some(s @ ("writing" | "finished" | "interrupted")) => s,
                _ => "finished",
            };
            json!({ "uid": r["uid"], "body": r.get("body"), "author_name": author.and_then(|a| names.get(a)), "message_state": state })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completions_rank_exact_then_prefix_then_the_rest() {
        let rows: Vec<(String, J)> = ["deploy", "dep", "redeploy", "depth", "adept"].iter().map(|n| (n.to_string(), json!({ "uid": n }))).collect();
        let order: Vec<String> = ranked(rows, "dep").iter().map(|r| text_of(r, "uid")).collect();
        assert_eq!(order, ["dep", "deploy", "depth", "adept", "redeploy"]);
        let many: Vec<(String, J)> = (0..30).map(|i| (format!("c{i:02}"), json!({ "uid": i }))).collect();
        assert_eq!(ranked(many, "c").len(), COMPLETIONS);
    }

    #[test]
    fn which_changes_concern_which_query() {
        use super::super::packages::Resolved;
        let board = |q: BoardQuery| Query::Board(q);
        assert!(concerns(&board(BoardQuery::Notices), Event::Notices));
        assert!(!concerns(&board(BoardQuery::Notices), Event::Data));
        assert!(concerns(&board(BoardQuery::Threads { record: 1 }), Event::Data));
        assert!(!concerns(&board(BoardQuery::Threads { record: 1 }), Event::Projection));
        let month = board(BoardQuery::Calendar { from: 0, until: 31, zone: "UTC".into(), area: "{}".into() });
        assert!(concerns(&month, Event::Projection) && concerns(&month, Event::Data) && !concerns(&month, Event::Notices));
        assert!(answered(&BoardQuery::Linguas) && answered(&BoardQuery::Concepts));
        assert!(!answered(&BoardQuery::History { record: 1 }));
        // This Organ's library follows its data; a contact's catalogue is fetched once.
        assert!(concerns(&Query::Packages(Resolved::List { organ: None, offset: 0 }), Event::Data));
        assert!(!concerns(&Query::Packages(Resolved::List { organ: Some("r-contact".into()), offset: 0 }), Event::Data));
    }

    /// The fields of the rows this module makes, beside `uid`: each must be in the Program's
    /// catalogue (`crate::fields`), or Content never sees it.
    const FIELDS: [&str; 36] = [
        "source", "message", "occurrences", "last_seen", "predicate", "predicate_id", "target", "address", "amount", "unit_name", "role", "name", "original_name",
        "concept_id", "origin", "source_record", "author_name", "message_state", "head", "slug",
        // Sand packages (`packages`; also `name` and `origin`).
        "kind", "author", "execution", "public", "origin_verified", "version", "permissions", "licenses", "credits", "payload",
        // The ontology's Linguas and concepts.
        "visibility", "concept_count", "organ_count", "permanent", "parents", "linguas",
    ];

    #[test]
    fn every_field_of_the_rows_is_in_the_catalogue() {
        for name in FIELDS {
            assert!(crate::fields::id(name).is_some(), "{name} is in the catalogue");
        }
        for name in ["start_date", "due_date", "body"] {
            assert!(crate::fields::id(name).is_some(), "{name} is in the catalogue");
        }
    }

    #[test]
    fn days_become_civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_781), (2026, 11, 24));
    }
}
