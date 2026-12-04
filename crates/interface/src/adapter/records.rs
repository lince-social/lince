//! The Record components' typed queries and actions (`lince_records::{queries, actions}`), answered
//! by the adapter (`main`'s one-off for the Records workstream, 27 November).
//!
//! - **`record {id}`**: one Record, live, through the adapter's ordinary watched path: a Protein of
//!   `uid_eq` asking for the subscription's fields, so the backend's revisioned rows, windows and
//!   patches serve it like any Area's query (transport DECISIONS-BUS D3).
//! - **`people matching: {text}`**: People — Records of kind person — whose title or slug contains
//!   the text, ignoring case, by title, at most `queries::PEOPLE` (RV41 changed). Computed
//!   (`super::computed`).
//! - **`extensions of record {id}` / `extension schemas`**: the backend's extension inspection, one
//!   row per pair of Record and schema with an identity of its own (`ext:{record}:{schema}`, or
//!   `ext:{schema}` without a Record), so two Records' values never share a cell (RE-17). Computed.
//! - **`find records: {json}`**: the Records a creation form's fields match (RC25, RC30): for each
//!   condition the field's text (trimmed, lower-cased) appears in the Record's value; by title;
//!   every match (the form's window takes the first `queries::FIND` in full, RC34). Computed.
//! - **`pick records: {text}` / `pick concepts: {text}`**: what a picker lists (RX66–RX67 changed):
//!   Records whose title or slug contains the text, by title, or concepts whose name contains it
//!   (the exact name first, then names that start with it), at most `queries::PICKS`. Computed.
//! - **`record reference: {text}`**: the Record a typed identity or slug names (RX20), one row or
//!   none. Computed.
//! - **Writes of `schema_values`**: `RecordExtensions::Apply` with the revisions the editor read
//!   (RX46, RX49).
//! - **`RecordAction::Assign`**: the assignment meaning's assertion added or retracted through the
//!   edit journal (RV42); **`RecordAction::Create`**: one creation from the form's draft, its
//!   identity fixed when the form opened (RC49–RC54).
//! - **The `assignees` field** of every row: each person's Record id added, since Content keys
//!   people by id (RE-15).
//! - **The run `RecordsRun::Protein`** (a Protein Castle's "Run", PC39–PC49): the query checked and
//!   its meanings resolved by the backend's vocabulary (`BindQuery`), then its rows, read again
//!   when the Cell's data changes (at once after a quiet second, else once a second), each result
//!   that differs reported as the run's partial result, until Stop.
//! - **`RecordAction::SaveProtein`**: the backend's `SaveProtein` (PC67–PC70); its receipt carries
//!   the stored query, the saved Protein's Record and the warnings.
//!
//! A Record query names its Records by Content's ids; a Record this run has not seen yet has no
//! uid here, and its query answers with no rows (the view shows the Record unavailable). The
//! Program interns a saved view's uid when it declares it (`crate::records`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex};

use lince_records::actions::{DraftAssertion, RecordAction};
use lince_records::queries::{self, Pick, RecordQuery};
use lince_records::runs::{ProteinRows, ProteinSaved, RecordsRun, RelationRows};
use serde_json::{Value as J, json};

use super::computed::{Event, Query, Rows};
use super::lock;
use super::rows::Interner;
use super::runs::{Run, RunCtx, Work};
use crate::bus::{
    Body, FieldId, MutationId, MutationOk, Progress, Receipt, RecordId, Reply, SubDemand, SubId,
    Value,
};
use crate::fields;

/// The `assignees` field (the Records' range, 63–79).
pub static ASSIGNEES: LazyLock<Option<FieldId>> = LazyLock::new(|| fields::id("assignees"));
/// The `schema_values` field: a write of it applies or hides a schema's values (RE-17).
static SCHEMA_VALUES: LazyLock<Option<FieldId>> = LazyLock::new(|| fields::id("schema_values"));

/// Refused when the assignment meaning is not bound (RV42).
const NO_ASSIGNMENT: &str = "Assignment meaning unavailable; inspect feature meanings";

/// A query of the Record components the adapter computes.
pub enum Computed {
    /// No rows: a Record this run has not seen.
    Empty,
    /// People whose title or slug contains `text` (lower-cased, trimmed).
    People { text: String },
    /// The schemas a Record (its uid) may use, or every schema without one; `uids` makes the
    /// schemas' ids.
    Extensions {
        record: Option<String>,
        uids: Arc<Mutex<Interner>>,
    },
    /// The schemas Record `uid` of Organ `organ` may use, read in that Organ through the session
    /// this Cell holds with it (its card on a Kanban reading that Organ, "Extensions…"); the
    /// schemas' ids are scoped to `source` (`organ/<organ>`), and each pair's uid names the Organ
    /// (`ext:<organ>/<record>:<schema>`) so a write goes back to it.
    RemoteExtensions {
        sessions: super::sync::Sessions,
        organ: String,
        uid: String,
        source: Arc<str>,
        uids: Arc<Mutex<Interner>>,
    },
    /// A creation form's conditions: field name and its text (lower-cased, trimmed, not blank);
    /// and what else narrows its matches (RC26–RC29).
    Find {
        conditions: Vec<(String, String)>,
        narrow: queries::Narrow,
    },
    /// A picker's Records or concepts whose name contains `text` (lower-cased, trimmed).
    Pick { what: Pick, text: String },
    /// The Record a typed reference names (trimmed, without a leading "@").
    Reference { text: String },
}

impl Query for Computed {
    /// Every computed result follows the data; nothing changes an empty one.
    fn concerns(&self, event: &Event<'_>, _rows: Option<&[J]>) -> bool {
        !matches!(self, Computed::Empty | Computed::RemoteExtensions { .. }) && event.data()
    }

    /// Another Organ's schemas are read again on a `Resync`: the remote cards ask so when that
    /// Organ's Record's extension values changed (`canvas_host::kanban::remote_cards`).
    fn remote(&self) -> bool {
        matches!(self, Computed::RemoteExtensions { .. })
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> Rows<'a> {
        Box::pin(async move {
            match self {
                Computed::Empty => Ok(Vec::new()),
                Computed::People { text } => Ok(named(
                    &records(engine, &json!([{ "kind_eq": "person" }]), &["slug"]).await?,
                    text,
                    queries::PEOPLE,
                )),
                Computed::Pick {
                    what: Pick::Records,
                    text,
                } => Ok(named(
                    &records(engine, &json!([]), &["slug"]).await?,
                    text,
                    queries::PICKS,
                )),
                Computed::Pick {
                    what: Pick::Concepts,
                    text,
                } => {
                    let query = if text.is_empty() {
                        json!({ "source": "concept" })
                    } else {
                        json!({ "source": "concept", "where": [{ "text_contains": text }] })
                    };
                    let protein: protein::Protein =
                        serde_json::from_value(query).map_err(|e| e.to_string())?;
                    let rows = protein::execute(&engine.store, &protein)
                        .await
                        .map_err(|e| format!("Concepts unavailable: {e}"))?;
                    Ok(concepts(&rows, text))
                }
                Computed::Reference { text } => {
                    if text.is_empty() {
                        return Ok(Vec::new());
                    }
                    match store::records::resolve_uid(&engine.store.pool, text)
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        Some(uid) => Ok(records(engine, &json!([{ "uid_eq": uid }]), &["slug"])
                            .await?
                            .iter()
                            .take(1)
                            .map(listed)
                            .collect()),
                        None => Ok(Vec::new()),
                    }
                }
                Computed::Extensions { record, uids } => {
                    let inspection = engine
                        .inspect_extensions(record.as_deref(), true, &[], None)
                        .await
                        .map_err(|e| e.to_string())?;
                    let mut uids = lock(uids);
                    Ok(extension_rows(&inspection, |uid| uids.id(uid)))
                }
                Computed::RemoteExtensions {
                    sessions,
                    organ,
                    uid,
                    source,
                    uids,
                } => {
                    let request = nucleus::record_extension::Request::Inspect {
                        catalog: true,
                        schemas: Vec::new(),
                    };
                    let answer = sessions
                        .act(
                            organ,
                            engine::actions::Action::RecordExtensions {
                                target: Some(uid.clone()),
                                request,
                            },
                        )
                        .await?;
                    let inspection: nucleus::record_extension::Inspection =
                        serde_json::from_value(answer)
                            .map_err(|e| format!("The Organ's extensions do not read: {e}"))?;
                    let mut uids = lock(uids);
                    let mut rows = extension_rows(&inspection, |uid| uids.scoped_id(source, uid));
                    for row in &mut rows {
                        if let Some(pair) = row["uid"]
                            .as_str()
                            .and_then(|u| u.strip_prefix("ext:"))
                            .map(|p| format!("ext:{organ}/{p}"))
                        {
                            row["uid"] = J::String(pair);
                        }
                    }
                    Ok(rows)
                }
                Computed::Find { conditions, narrow } => {
                    let mut filter: Vec<J> = Vec::new();
                    if narrow.commands {
                        filter.push(json!({ "kind_eq": "command" }));
                    }
                    if let Some((_, text)) =
                        conditions.iter().find(|(f, _)| f == "head" || f == "body")
                    {
                        filter.push(json!({ "text_contains": text }));
                    }
                    let mut asked: Vec<&str> = vec!["slug"];
                    asked.extend(
                        conditions
                            .iter()
                            .map(|(f, _)| f.as_str())
                            .filter(|f| FIND_FIELDS.contains(f)),
                    );
                    for (field, wanted) in [
                        ("assertions", !narrow.assertions.is_empty()),
                        ("assignees", !narrow.assignees.is_empty()),
                        ("work_logs", !narrow.logs.is_empty()),
                    ] {
                        if wanted {
                            asked.push(field);
                        }
                    }
                    let names = if narrow.assertions.is_empty() && narrow.assignees.is_empty() {
                        HashMap::new()
                    } else {
                        labels(engine).await?
                    };
                    Ok(narrowed(
                        &records(engine, &J::Array(filter), &asked).await?,
                        conditions,
                        narrow,
                        &names,
                    ))
                }
            }
        })
    }
}

/// The fields a creation form's conditions may name (RC25).
const FIND_FIELDS: [&str; 7] = [
    "head",
    "body",
    "slug",
    "quantity",
    "start_date",
    "due_date",
    "estimate_min",
];

/// Records matching `filter`, by title, with `head` and the `fields` asked.
async fn records(engine: &engine::Engine, filter: &J, fields: &[&str]) -> Result<Vec<J>, String> {
    let mut asked = vec!["uid", "head"];
    for f in fields {
        if !asked.contains(f) {
            asked.push(f);
        }
    }
    let protein: protein::Protein = serde_json::from_value(json!({ "source": "record", "where": filter, "fields": asked, "order": [{ "asc": "head" }] })).map_err(|e| e.to_string())?;
    protein::execute(&engine.store, &protein)
        .await
        .map_err(|e| format!("Records unavailable: {e}"))
}

/// A value as a condition reads it: text lower-cased, numbers as written (RC25).
fn text_of(v: Option<&J>) -> Option<String> {
    match v? {
        J::String(s) => Some(s.to_lowercase()),
        J::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A row as the Record components' lists show it: identity, title, slug.
fn listed(r: &J) -> J {
    json!({ "uid": r.get("uid"), "head": r.get("head"), "slug": r.get("slug") })
}

/// The rows whose title or slug contains `text`, in the query's order, at most `max` (RV41, RX66).
fn named(rows: &[J], text: &str, max: u32) -> Vec<J> {
    let hit = |r: &J, k: &str| text_of(r.get(k)).is_some_and(|v| v.contains(text));
    rows.iter()
        .filter(|r| text.is_empty() || hit(r, "head") || hit(r, "slug"))
        .take(max as usize)
        .map(listed)
        .collect()
}

/// Concepts as a picker lists them (RX67): the one named exactly `text` first, then those whose
/// name starts with it, then the rest, each by name; at most [`queries::PICKS`]; `uid`, `name`.
fn concepts(rows: &[J], text: &str) -> Vec<J> {
    let mut found: Vec<(String, J)> = rows
        .iter()
        .filter_map(|r| {
            let name = r.get("name")?.as_str()?;
            Some((
                name.to_lowercase(),
                json!({ "uid": r.get("uid"), "name": name }),
            ))
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| {
        (a != text, !a.starts_with(text), a).cmp(&(b != text, !b.starts_with(text), b))
    });
    found
        .into_iter()
        .take(queries::PICKS as usize)
        .map(|(_, row)| row)
        .collect()
}

/// The rows every condition matches, in the query's order (RC25, RC30): every one of them, so
/// the form can say how many there are; its window takes the first hundred in full (RC34). A
/// condition on a field the form does not offer matches nothing.
#[cfg(test)]
fn found(rows: &[J], conditions: &[(String, String)]) -> Vec<J> {
    narrowed(
        rows,
        conditions,
        &queries::Narrow::default(),
        &HashMap::new(),
    )
}

/// [`found`], narrowed also by the form's assertions and its assignee and work-log rows
/// (RC27–RC29); `names` gives a Record's title and slug, or a concept's name, by identity, in
/// lower case.
fn narrowed(
    rows: &[J],
    conditions: &[(String, String)],
    narrow: &queries::Narrow,
    names: &HashMap<String, String>,
) -> Vec<J> {
    let fields = |r: &J| {
        conditions.iter().all(|(f, t)| {
            FIND_FIELDS.contains(&f.as_str())
                && text_of(r.get(f)).is_some_and(|v| v.contains(t.as_str()))
        })
    };
    rows.iter()
        .filter(|r| fields(r) && related(r, narrow, names))
        .map(listed)
        .collect()
}

/// Whether `value` contains `query` (text ignoring case, numbers as written); a blank query asks
/// nothing.
fn holds(value: Option<&J>, query: &str) -> bool {
    query.is_empty() || text_of(value).is_some_and(|v| v.contains(query))
}

/// [`holds`], or the thing the identity in `value` names contains `query` ("@" ignored).
fn names_it(value: Option<&J>, query: &str, names: &HashMap<String, String>) -> bool {
    holds(value, query)
        || value
            .and_then(J::as_str)
            .and_then(|uid| names.get(uid))
            .is_some_and(|name| name.contains(query.trim_start_matches('@')))
}

/// Whether Record row `r` has, for each assertion asked, one of its own matching every part
/// given (RC27); for each assignee text, an assignee whose identity, title or slug contains it
/// (RC28); for each work-log row, a work log whose start and end contain its texts (RC29).
fn related(r: &J, narrow: &queries::Narrow, names: &HashMap<String, String>) -> bool {
    let list = |key: &str| {
        r.get(key)
            .and_then(J::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    };
    narrow
        .assertions
        .iter()
        .all(|[predicate, object, quantity, unit]| {
            let predicate = predicate.trim_start_matches('#');
            list("assertions").iter().any(|a| {
                (holds(a.get("predicate"), predicate)
                    || names_it(a.get("predicate_uid"), predicate, names))
                    && names_it(a.get("object"), object, names)
                    && holds(a.get("quantity"), quantity)
                    && names_it(a.get("unit"), unit, names)
            })
        })
        && narrow.assignees.iter().all(|query| {
            list("assignees").iter().any(|person| {
                names_it(person.get("uid"), query, names) || holds(person.get("head"), query)
            })
        })
        && narrow.logs.iter().all(|(start, end)| {
            list("work_logs")
                .iter()
                .any(|log| holds(log.get("start"), start) && holds(log.get("end"), end))
        })
}

/// The title and slug of every Record and the name of every concept, by identity, in lower case:
/// what a target, a unit or an assignee typed by name is found by (RC27, RC28).
async fn labels(engine: &engine::Engine) -> Result<HashMap<String, String>, String> {
    let mut names: HashMap<String, String> = records(engine, &json!([]), &["slug"])
        .await?
        .iter()
        .filter_map(|r| {
            Some((
                r.get("uid")?.as_str()?.to_string(),
                format!(
                    "{} {}",
                    r.get("head").and_then(J::as_str).unwrap_or(""),
                    r.get("slug").and_then(J::as_str).unwrap_or("")
                )
                .to_lowercase(),
            ))
        })
        .collect();
    let concepts: protein::Protein =
        serde_json::from_value(json!({ "source": "concept" })).map_err(|e| e.to_string())?;
    let rows = protein::execute(&engine.store, &concepts)
        .await
        .map_err(|e| format!("Concepts unavailable: {e}"))?;
    names.extend(rows.iter().filter_map(|r| {
        Some((
            r.get("uid")?.as_str()?.to_string(),
            r.get("name")?.as_str()?.to_lowercase(),
        ))
    }));
    Ok(names)
}

/// One row per schema of `inspection` (RE-17): `name`, the definition as JSON in `schema` (its
/// `id` from `id_of`; each preset with the names of its concept, target and unit) and the
/// Record's values as JSON in `schema_values` (null without a Record).
fn extension_rows(
    inspection: &nucleus::record_extension::Inspection,
    mut id_of: impl FnMut(&str) -> RecordId,
) -> Vec<J> {
    let label = |uid: Option<&str>| uid.and_then(|u| inspection.labels.get(u)).cloned();
    inspection
        .schemas
        .iter()
        .map(|d| {
            let fields: Vec<J> = d
                .schema
                .fields
                .iter()
                .map(|f| {
                    let choices: Vec<J> = f
                        .choices
                        .iter()
                        .map(|c| {
                            let presets: Vec<J> = c
                                .assertions
                                .iter()
                                .map(|p| json!({ "predicate": p.predicate, "predicate_name": label(Some(&p.predicate)), "object": p.object, "object_name": label(p.object.as_deref()), "quantity": p.quantity, "unit": p.unit, "unit_name": label(p.unit.as_deref()) }))
                                .collect();
                            json!({ "id": c.id, "name": c.name, "archived": c.archived, "assertions": presets })
                        })
                        .collect();
                    json!({ "id": f.id, "name": f.name, "kind": f.kind, "archived": f.archived, "choices": choices })
                })
                .collect();
            let schema = json!({ "id": id_of(&d.uid), "uid": d.uid, "revision": d.revision, "editable": d.editable, "fields": fields });
            let values = inspection.record.as_ref().map(|_| {
                let v = inspection.values.get(&d.uid);
                json!({ "attached": v.is_some_and(|v| v.attached), "revision": v.map_or(0, |v| v.revision), "writable": inspection.writable.contains(&d.uid), "fields": v.map(|v| v.fields.clone()).unwrap_or_default() })
            });
            let uid = match &inspection.record {
                Some(r) => format!("ext:{r}:{}", d.uid),
                None => format!("ext:{}", d.uid),
            };
            json!({ "uid": uid, "name": d.schema.name, "schema": schema, "schema_values": values })
        })
        .collect()
}

/// Whether `field` is one the Record components write themselves (`Adapter::records_write`).
pub fn writes(field: FieldId) -> bool {
    Some(field) == *SCHEMA_VALUES
}

/// The Record and schema of a pair's row identity (`ext:{record}:{schema}`).
fn pair_of(uid: &str) -> Option<(&str, &str)> {
    uid.strip_prefix("ext:")?.split_once(':')
}

/// The Protein of one Record (RV8), asking for `demand`'s fields (every field when it names none).
fn record_protein(uid: &str, demand: &SubDemand) -> Arc<str> {
    let mut q = json!({ "source": "record", "where": [{ "uid_eq": uid }], "limit": 1 });
    if !demand.fields.is_empty() {
        let mut asked = vec!["uid", "kind"];
        asked.extend(
            demand
                .fields
                .iter()
                .filter_map(|f| fields::name(*f))
                .filter(|n| *n != "uid" && *n != "kind"),
        );
        q["fields"] = json!(asked);
    }
    Arc::from(q.to_string())
}

/// The people of an `assignees` value, each with its Record id (`id`) beside its uid (RE-15).
pub fn assignees(items: &[J], interner: &mut Interner) -> Value {
    let list: Vec<J> = items
        .iter()
        .map(|a| {
            let mut a = a.clone();
            if let Some(id) = a.get("uid").and_then(J::as_str).map(|uid| interner.id(uid))
                && let Some(o) = a.as_object_mut()
            {
                o.insert("id".into(), J::from(id));
            }
            a
        })
        .collect();
    Value::Text(Arc::from(J::Array(list).to_string()))
}

/// What a write of a pair's `schema_values` asks (RX46, RX49): its values (none when hiding), whether
/// to hide, the values' revision the editor read and the schema's, when it says.
fn extension_write(text: &str) -> Result<(BTreeMap<String, J>, bool, u64, Option<u64>), Arc<str>> {
    let j: J = serde_json::from_str(text)
        .map_err(|_| Arc::<str>::from("These values could not be read"))?;
    let remove = j.get("remove").and_then(J::as_bool).unwrap_or(false);
    let values = match remove {
        true => BTreeMap::new(),
        false => j
            .get("fields")
            .and_then(J::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default(),
    };
    Ok((
        values,
        remove,
        j.get("revision").and_then(J::as_u64).unwrap_or(0),
        j.get("schema_revision").and_then(J::as_u64),
    ))
}

/// The creation of a form's draft (RC49–RC54): title and description as typed, slug and quantity
/// trimmed (no quantity: 0), start, due and estimate when given (an estimate that is not a number
/// refuses; NaN and infinities are no estimate, RC56), the work logs; its assertions, then one
/// assignment per assignee (RC52).
#[expect(
    clippy::too_many_arguments,
    reason = "the fields of RecordAction::Create, destructured"
)]
fn draft(
    identity: &str,
    head: &str,
    body: &str,
    slug: Option<&str>,
    quantity: Option<&str>,
    start: Option<&str>,
    due: Option<&str>,
    estimate: Option<&str>,
    assertions: &[DraftAssertion],
    assignees: &[Arc<str>],
    logs: &[(Arc<str>, Option<Arc<str>>)],
) -> Result<engine::record_creation::Draft, Arc<str>> {
    if !nucleus::valid_uid(identity, "r") {
        return Err(Arc::from(
            "The new Record's identity is invalid; reopen the form",
        ));
    }
    let given = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let mut work = serde_json::Map::new();
    if let Some(start) = given(start) {
        work.insert("start".into(), J::String(start));
    }
    if let Some(due) = given(due) {
        work.insert("due".into(), J::String(due));
    }
    if let Some(estimate) = given(estimate) {
        let minutes: f64 = estimate
            .parse()
            .map_err(|_| Arc::<str>::from("Enter an estimate in minutes"))?;
        if minutes.is_finite() {
            work.insert("estimate_min".into(), json!(minutes));
        }
    }
    let logs: Vec<J> = logs
        .iter()
        .filter(|(s, _)| !s.trim().is_empty())
        .map(|(s, e)| json!({ "start": s.trim(), "end": given(e.as_deref()) }))
        .collect();
    if !logs.is_empty() {
        work.insert("logs".into(), J::Array(logs));
    }
    let owned = |a: &Option<Arc<str>>| a.as_deref().map(str::to_string);
    let assertions = assertions
        .iter()
        .map(|a| engine::record_creation::Assertion {
            predicate: a.predicate.to_string(),
            object: owned(&a.object),
            quantity: owned(&a.quantity),
            unit: owned(&a.unit),
        })
        .chain(assignees.iter().filter_map(|a| given(Some(a))).map(|a| {
            engine::record_creation::Assertion {
                predicate: "feature:assignment".into(),
                object: Some(a),
                quantity: None,
                unit: None,
            }
        }))
        .collect();
    Ok(engine::record_creation::Draft {
        uid: identity.to_string(),
        head: head.to_string(),
        body: body.to_string(),
        slug: given(slug),
        quantity: given(quantity).unwrap_or_else(|| "0".into()),
        assertions,
        work: J::Object(work),
        file_origin: None,
    })
}

/// The backend's request that saves a schema whole (RX63): a creation for a new one, else a save
/// checked against the revision the form read. A preset's part a picker gave (`{"id": n}`, RX68)
/// becomes the identity `uid_of` knows it by.
fn schema_request(
    new: bool,
    revision: u64,
    definition: &str,
    uid_of: impl Fn(RecordId) -> Option<String>,
) -> Result<nucleus::record_extension::Request, Arc<str>> {
    use nucleus::record_extension::Request;
    let unread =
        |e: serde_json::Error| Arc::<str>::from(format!("This schema could not be read: {e}"));
    let mut definition: J = serde_json::from_str(definition).map_err(unread)?;
    let presets = definition
        .get_mut("fields")
        .and_then(J::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|f| f.get_mut("choices")?.as_array_mut())
        .flatten()
        .filter_map(|c| c.get_mut("assertions")?.as_array_mut())
        .flatten();
    for preset in presets {
        for (part, gone) in [
            ("predicate", "Choose an existing assertion concept"),
            ("object", "The preset's object is unavailable"),
            ("unit", "Choose an existing unit concept"),
        ] {
            let Some(id) = preset
                .get(part)
                .and_then(|v| v.get("id"))
                .and_then(J::as_u64)
            else {
                continue;
            };
            preset[part] = J::String(uid_of(id).ok_or_else(|| Arc::<str>::from(gone))?);
        }
    }
    let schema: nucleus::record_extension::Schema =
        serde_json::from_value(definition).map_err(unread)?;
    let id = nucleus::new_uid("op");
    Ok(if new {
        Request::Create { id, schema }
    } else {
        Request::Save {
            id,
            expected_revision: revision,
            schema,
        }
    })
}

/// A live Protein's rows are read again at most this often while the Cell's data keeps changing.
const PROTEIN_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The Record components' run parser, for `runs::RUNNERS`: `None` for another component's spec.
pub fn run(
    spec: &str,
    _record: Option<&str>,
    _uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    Some(match RecordsRun::parse(spec)? {
        RecordsRun::Protein { query } => Ok(Box::new(ProteinRun {
            query,
            relation: false,
        }) as Box<dyn Run>),
        RecordsRun::Relation { query } => Ok(Box::new(ProteinRun {
            query,
            relation: true,
        }) as Box<dyn Run>),
    })
}

/// A result's columns (PC54): every property name found in any row, by name, at most
/// `query::COLUMNS`.
fn columns(rows: &[J]) -> Vec<Arc<str>> {
    let mut names: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for row in rows {
        names.extend(
            row.as_object()
                .into_iter()
                .flat_map(|o| o.keys().map(String::as_str)),
        );
    }
    names
        .into_iter()
        .take(lince_records::query::COLUMNS)
        .map(Arc::from)
        .collect()
}

/// What a Protein run reports of `rows`.
fn protein_rows(query: &Arc<str>, rows: &Arc<Vec<J>>) -> Progress {
    Progress {
        done: rows.len() as u64,
        total: rows.len() as u64,
        note: None,
        partial: Some(Reply::new(ProteinRows {
            query: Arc::clone(query),
            loaded: true,
            columns: columns(rows),
            rows: Arc::clone(rows),
        })),
    }
}

/// What a relation run reports of `rows` (RL11): the rows and each Record's id — the backend's
/// fixed row key of its uid, which is the id the Area's cards are keyed by (`rows::Interner`).
fn relation_rows(rows: &Arc<Vec<J>>) -> Progress {
    let ids = rows
        .iter()
        .filter_map(|row| row.get("uid").and_then(J::as_str))
        .map(|uid| (Arc::<str>::from(uid), nucleus::rows::key_of(uid).0))
        .collect();
    Progress {
        done: rows.len() as u64,
        total: rows.len() as u64,
        note: None,
        partial: Some(Reply::new(RelationRows {
            rows: Arc::clone(rows),
            ids: Arc::new(ids),
        })),
    }
}

/// A Protein Castle's live results, or (`relation`) the inputs of an Area's colour rules, ready
/// to run.
struct ProteinRun {
    query: Arc<str>,
    relation: bool,
}

impl Run for ProteinRun {
    /// Not a preview: a live result waits for the Cell's data most of its life, and would hold
    /// one of the four preview turns while it does (RE-41).
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, ctx: RunCtx) -> Work {
        Box::pin(async move {
            let unresolved = || Arc::<str>::from("Selected meanings could not be resolved");
            let mut asked: J = serde_json::from_str(&self.query).map_err(|_| unresolved())?;
            let every = asked
                .pointer("/include/links/kinds")
                .and_then(J::as_array)
                .is_some_and(|k| k.iter().any(|k| k.as_str().map(str::trim) == Some("*")));
            if every {
                asked["include"]["links"]["kinds"] = J::Array(Vec::new());
            }
            let request = nucleus::vocabulary::Command::BindQuery {
                query: asked.to_string(),
            };
            let outcome = engine
                .act(engine::actions::Action::Vocabulary { request }, None)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            let mut bound = outcome
                .data
                .and_then(|mut d| d.get_mut("query").map(J::take))
                .ok_or_else(unresolved)?;
            if every
                && let Some(links) = bound
                    .pointer_mut("/include/links")
                    .filter(|l| l.is_object())
            {
                links["kinds"] = J::Array(vec![J::String("*".into())]);
            }
            let query: Arc<str> = Arc::from(bound.to_string());
            let protein: protein::Protein =
                serde_json::from_value(bound).map_err(|_| unresolved())?;
            if !self.relation {
                ctx.progress(Progress {
                    partial: Some(Reply::new(ProteinRows {
                        query: Arc::clone(&query),
                        loaded: false,
                        columns: Vec::new(),
                        rows: Arc::default(),
                    })),
                    ..Default::default()
                });
            }
            let mut shown: Option<Arc<Vec<J>>> = None;
            loop {
                let read = std::time::Instant::now();
                let rows = protein::execute(&engine.store, &protein)
                    .await
                    .map_err(|e| Arc::<str>::from(e.to_string()))?;
                if shown.as_deref() != Some(&rows) {
                    let rows = Arc::new(rows);
                    ctx.progress(if self.relation {
                        relation_rows(&rows)
                    } else {
                        protein_rows(&query, &rows)
                    });
                    shown = Some(rows);
                }
                ctx.changed().await;
                tokio::time::sleep(PROTEIN_EVERY.saturating_sub(read.elapsed())).await;
            }
        })
    }
}

impl super::Adapter {
    /// A subscription to one of the Record components' queries: the Protein to watch for one Record,
    /// or `None` when it is computed here (or closed).
    pub(super) fn records_subscribe(
        &mut self,
        sub: SubId,
        query: RecordQuery,
        demand: &SubDemand,
    ) -> Option<Arc<str>> {
        let uid = |interner: &Arc<Mutex<Interner>>, record: RecordId| {
            lock(interner).uid(record).map(|u| u.to_string())
        };
        let computed = match query {
            RecordQuery::Record { record } => match uid(&self.interner, record) {
                Some(uid) => return Some(record_protein(&uid, demand)),
                None => Computed::Empty,
            },
            RecordQuery::People { text } => Computed::People {
                text: text.trim().to_lowercase(),
            },
            RecordQuery::Pick { what, text } => Computed::Pick {
                what,
                text: text.trim().to_lowercase(),
            },
            RecordQuery::Reference { text } => Computed::Reference {
                text: text.trim().trim_start_matches('@').to_string(),
            },
            RecordQuery::Extensions { record: None } => Computed::Extensions {
                record: None,
                uids: Arc::clone(&self.interner),
            },
            RecordQuery::Extensions {
                record: Some(record),
            } => match (uid(&self.interner, record), self.organ_of(record)) {
                (Some(uid), Some((organ, source))) => Computed::RemoteExtensions {
                    sessions: self.sharing.clone(),
                    organ,
                    uid,
                    source,
                    uids: Arc::clone(&self.interner),
                },
                (Some(uid), None) => Computed::Extensions {
                    record: Some(uid),
                    uids: Arc::clone(&self.interner),
                },
                (None, _) => Computed::Empty,
            },
            RecordQuery::Find { conditions, narrow } => Computed::Find {
                conditions: conditions
                    .iter()
                    .map(|(f, t)| (f.to_string(), t.trim().to_lowercase()))
                    .filter(|(_, t)| !t.is_empty())
                    .collect(),
                narrow,
            },
        };
        self.computed_subscribe(sub, Arc::new(computed), demand);
        None
    }

    /// A write of a pair's `schema_values`: the backend's `RecordExtensions::Apply` with the
    /// revisions the editor read (RX46, RX49); its answer is `id`'s receipt.
    pub(super) async fn records_write(&mut self, id: MutationId, pair: RecordId, value: Value) {
        let result = self.extension_apply(pair, &value).await;
        self.receipt(id, result);
    }

    async fn extension_apply(
        &mut self,
        pair: RecordId,
        value: &Value,
    ) -> Result<MutationOk, Arc<str>> {
        let uid = lock(&self.interner)
            .uid(pair)
            .cloned()
            .ok_or_else(|| Arc::<str>::from("unknown Record"))?;
        let (record, schema) = pair_of(&uid)
            .ok_or_else(|| Arc::<str>::from("These fields are read only or unavailable"))?;
        let Value::Text(text) = value else {
            return Err(Arc::from("These values could not be read"));
        };
        let (values, remove, expected_revision, schema_revision) = extension_write(text)?;
        let expected_schema_revision = schema_revision
            .or_else(|| {
                self.computed
                    .values()
                    .filter_map(|c| c.result.as_ref())
                    .flat_map(|r| r.rows().iter())
                    .find(|r| r.get("uid").and_then(J::as_str) == Some(&*uid))
                    .and_then(|r| r.get("schema")?.get("revision")?.as_u64())
            })
            .ok_or_else(|| Arc::<str>::from("Reload the schema before applying your draft"))?;
        let request = nucleus::record_extension::Request::Apply {
            id: nucleus::new_uid("op"),
            schema: schema.to_string(),
            expected_revision,
            expected_schema_revision,
            values,
            remove,
        };
        if let Some((organ, record)) = record.split_once('/') {
            let action = engine::actions::Action::RecordExtensions {
                target: Some(record.to_string()),
                request,
            };
            self.sharing
                .act(organ, action)
                .await
                .map_err(Arc::<str>::from)?;
            let showing: Vec<SubId> = self
                .computed
                .iter()
                .filter(|(_, c)| {
                    c.result.as_ref().is_some_and(|r| {
                        r.rows()
                            .iter()
                            .any(|r| r.get("uid").and_then(J::as_str) == Some(&*uid))
                    })
                })
                .map(|(sub, _)| *sub)
                .collect();
            for sub in showing {
                self.computed_compute(sub);
            }
            return Ok(MutationOk {
                record_rev: 0,
                warnings: Vec::new(),
                created: None,
            });
        }
        self.act(engine::actions::Action::RecordExtensions {
            target: Some(record.to_string()),
            request,
        })
        .await
    }

    /// The Organ a Record of another Organ comes from, with its scope (`organ/<organ>`): a Record
    /// published by that Organ on a board reading it (`canvas_host::kanban::remote_cards`).
    pub(super) fn organ_of(&self, record: RecordId) -> Option<(String, Arc<str>)> {
        let interner = lock(&self.interner);
        let source = interner.source(record)?;
        Some((
            source.strip_prefix("organ/")?.to_owned(),
            Arc::clone(source),
        ))
    }

    /// One of the Record components' typed actions; its answer is `id`'s receipt.
    pub(super) async fn records_action(
        &mut self,
        session: &mut transport::Session,
        id: MutationId,
        action: RecordAction,
    ) {
        match action {
            RecordAction::Assign { record, person, on } => {
                match self.assignment(record, person, on).await {
                    Ok(Some(mutation)) => {
                        self.journal(session, id, record, mutation, Vec::new())
                            .await
                    }
                    Ok(None) => self.receipt(
                        id,
                        Ok(MutationOk {
                            record_rev: 0,
                            warnings: Vec::new(),
                            created: None,
                        }),
                    ),
                    Err(reason) => self.receipt(id, Err(reason)),
                }
            }
            RecordAction::Create {
                identity,
                head,
                body,
                slug,
                quantity,
                start,
                due,
                estimate,
                assertions,
                assignees,
                logs,
            } => {
                let result = match draft(
                    &identity,
                    &head,
                    &body,
                    slug.as_deref(),
                    quantity.as_deref(),
                    start.as_deref(),
                    due.as_deref(),
                    estimate.as_deref(),
                    &assertions,
                    &assignees,
                    &logs,
                ) {
                    Ok(mut draft) => {
                        draft.file_origin = super::areas::take_origin(&draft.uid);
                        self.act(engine::actions::Action::CreateRecordDraft { draft })
                            .await
                    }
                    Err(reason) => Err(reason),
                };
                self.receipt(id, result);
            }
            RecordAction::CreateCommand { head, slug, script } => {
                let slug = slug
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let result = self
                    .act(engine::actions::Action::CreateRecord {
                        slug,
                        kind: nucleus::RecordKind::Command,
                        head: head.to_string(),
                        body: script.to_string(),
                        quantity: 0.0,
                    })
                    .await;
                self.receipt(id, result);
            }
            RecordAction::SaveSchema {
                schema,
                revision,
                definition,
            } => {
                let target = match schema {
                    Some(id) => match lock(&self.interner).uid(id).map(|u| u.to_string()) {
                        Some(uid) => Ok(Some(uid)),
                        None => Err(Arc::<str>::from("Schema unavailable")),
                    },
                    None => Ok(None),
                };
                let uids = Arc::clone(&self.interner);
                let uid_of = |id: RecordId| lock(&uids).uid(id).map(|u| u.to_string());
                let result = match target.and_then(|target| {
                    Ok((
                        schema_request(target.is_none(), revision, &definition, uid_of)?,
                        target,
                    ))
                }) {
                    Ok((request, target)) => {
                        self.act(engine::actions::Action::RecordExtensions { target, request })
                            .await
                    }
                    Err(reason) => Err(reason),
                };
                self.receipt(id, result);
            }
            RecordAction::SaveProtein { slug, name, query } => {
                let result = self.protein_save(&slug, &name, &query).await;
                self.emit(Body::Receipt(Receipt::Done { id, result }));
            }
        }
    }

    /// Saves a Protein Castle's query as a named Protein (PC67–PC70): the backend's `SaveProtein`.
    async fn protein_save(
        &mut self,
        slug: &str,
        name: &str,
        query: &str,
    ) -> Result<Option<Reply>, Arc<str>> {
        let ast: J = serde_json::from_str(query)
            .map_err(|e| Arc::<str>::from(format!("invalid Protein: {e}")))?;
        let action = engine::actions::Action::SaveProtein {
            slug: slug.to_string(),
            head: name.to_string(),
            ast,
        };
        let outcome = self
            .runtime
            .engine
            .act(action, None)
            .await
            .map_err(|e| Arc::<str>::from(e.to_string()))?;
        let record = outcome
            .created
            .as_deref()
            .map(|uid| lock(&self.interner).id(uid));
        let stored = outcome
            .data
            .as_ref()
            .and_then(|d| d.get("query"))
            .map_or_else(|| query.to_string(), J::to_string);
        Ok(Some(Reply::new(ProteinSaved {
            query: Arc::from(stored),
            record,
            warnings: outcome.warnings.into_iter().map(Arc::from).collect(),
        })))
    }

    /// The change that makes `person` assigned to `record` (`on`) or not: the assignment meaning's
    /// assertion added or retracted (RV42); `None` when it already is as asked.
    async fn assignment(
        &mut self,
        record: RecordId,
        person: RecordId,
        on: bool,
    ) -> Result<Option<engine::record_change::Mutation>, Arc<str>> {
        use engine::record_change::Mutation;
        let (record, person) = {
            let interner = lock(&self.interner);
            (
                interner.uid(record).map(|u| u.to_string()),
                interner.uid(person).map(|u| u.to_string()),
            )
        };
        let (Some(record), Some(person)) = (record, person) else {
            return Err(Arc::from("unknown Record"));
        };
        let pool = &self.runtime.engine.store.pool;
        let binding = match store::vocabulary::feature_binding(pool, "assignment").await {
            Ok(b) if !b.write_concept_uid.is_empty() => b,
            _ => return Err(Arc::from(NO_ASSIGNMENT)),
        };
        let assertions = store::assertions::for_subjects(pool, std::slice::from_ref(&record))
            .await
            .map_err(|e| Arc::<str>::from(e.to_string()))?;
        let held = assertions.into_iter().find(|a| {
            binding.concept_uids.contains(&a.predicate_uid)
                && a.object_uid.as_deref() == Some(person.as_str())
        });
        Ok(match (on, held) {
            (true, None) => Some(Mutation::Assertion {
                predicate: binding.write_concept_uid,
                object: Some(person),
                quantity: None,
                unit: None,
            }),
            (false, Some(a)) => Some(Mutation::RetractAssertion { assertion: a.uid }),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nucleus::record_extension::{
        Choice, Definition, Field, FieldKind, Inspection, Preset, Schema, Values,
    };

    #[test]
    fn a_record_is_one_uid_watch_asking_for_its_fields() {
        let demand = |names: &[&str]| SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: names.iter().filter_map(|n| fields::id(n)).collect(),
            keys_only: false,
        };
        let q: J = serde_json::from_str(&record_protein(
            "r_A",
            &demand(&["head", "assignees", "start_date"]),
        ))
        .expect("json");
        assert_eq!(q["where"], json!([{ "uid_eq": "r_A" }]));
        assert_eq!(
            q["fields"],
            json!(["uid", "kind", "head", "assignees", "start_date"]),
            "uid and kind first, then the demand's"
        );
        assert_eq!(q["limit"], 1);
        let (protein, arrange) =
            super::super::translate::split_arrange(&record_protein("r_A", &demand(&[])))
                .expect("a Protein");
        assert!(
            protein.fields.is_none() && arrange.is_none(),
            "no fields asked: every field"
        );
    }

    #[test]
    fn people_match_title_or_slug_ignoring_case_at_most_a_hundred() {
        let rows: Vec<J> = (0..150).map(|i| json!({ "uid": format!("r_{i}"), "head": format!("Person {i}"), "slug": if i == 7 { json!("ana.maria") } else { J::Null }, "kind": "person" })).collect();
        assert_eq!(
            named(&rows, "", queries::PEOPLE).len(),
            100,
            "RV41: at most 100"
        );
        let ana = named(&rows, "maria", queries::PEOPLE);
        assert_eq!(
            ana,
            vec![json!({ "uid": "r_7", "head": "Person 7", "slug": "ana.maria" })]
        );
        assert_eq!(
            named(&rows, "person 14", queries::PEOPLE).len(),
            11,
            "14 and 140–149"
        );
        assert_eq!(named(&rows, "person", 3).len(), 3, "a picker's cap");
    }

    #[test]
    fn concepts_are_ranked_exact_then_by_prefix_then_by_name() {
        let rows = vec![
            json!({ "uid": "c_3", "name": "Kneeds" }),
            json!({ "uid": "c_2", "name": "needs more" }),
            json!({ "uid": "c_1", "name": "Needs" }),
            json!({ "uid": "c_4" }),
        ];
        let names = |v: Vec<J>| {
            v.iter()
                .map(|r| r["name"].as_str().unwrap_or("").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(concepts(&rows, "needs")),
            ["Needs", "needs more", "Kneeds"],
            "RX67: the exact name, then a prefix, then the rest; a concept without a name is left out"
        );
        assert_eq!(
            concepts(&rows, "needs")[0],
            json!({ "uid": "c_1", "name": "Needs" })
        );
        assert_eq!(
            names(concepts(&rows, "")),
            ["Kneeds", "Needs", "needs more"],
            "no text: by name"
        );
    }

    #[test]
    fn found_rows_match_every_condition_in_the_querys_order() {
        let rows = vec![
            json!({ "uid": "r_1", "head": "Buy milk", "slug": "milk", "quantity": "2", "estimate_min": 30 }),
            json!({ "uid": "r_2", "head": "Buy bread", "slug": null, "quantity": "-1", "estimate_min": 15.5 }),
            json!({ "uid": "r_3", "head": "Sell milk", "slug": "sell", "quantity": "2" }),
        ];
        let c = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(f, t)| (f.to_string(), t.to_string()))
                .collect::<Vec<_>>()
        };
        let uids = |v: Vec<J>| {
            v.iter()
                .map(|r| r["uid"].as_str().unwrap_or("").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            uids(found(&rows, &c(&[]))),
            ["r_1", "r_2", "r_3"],
            "no condition: every Record"
        );
        assert_eq!(uids(found(&rows, &c(&[("head", "milk")]))), ["r_1", "r_3"]);
        assert_eq!(
            uids(found(
                &rows,
                &c(&[("head", "milk"), ("quantity", "2"), ("slug", "mil")])
            )),
            ["r_1"]
        );
        assert_eq!(
            uids(found(&rows, &c(&[("estimate_min", "15.5")]))),
            ["r_2"],
            "numbers as written"
        );
        assert_eq!(
            uids(found(&rows, &c(&[("slug", "s")]))),
            ["r_3"],
            "a Record without the value does not match"
        );
        assert!(
            found(&rows, &c(&[("kind", "plain")])).is_empty(),
            "a field the form does not offer matches nothing"
        );
        assert_eq!(
            found(&rows, &c(&[("head", "milk")]))[0],
            json!({ "uid": "r_1", "head": "Buy milk", "slug": "milk" })
        );
    }

    fn inspection(record: Option<&str>) -> Inspection {
        let preset = Preset {
            predicate: "c_need".into(),
            object: Some("r_dairy".into()),
            quantity: Some("2".into()),
            unit: None,
        };
        let field = Field {
            id: "state".into(),
            name: "State".into(),
            kind: FieldKind::Select,
            archived: false,
            choices: vec![Choice {
                id: "open".into(),
                name: "Open".into(),
                archived: false,
                assertions: vec![preset],
            }],
        };
        let mut i = Inspection {
            record: record.map(String::from),
            schemas: vec![Definition {
                uid: "r_S".into(),
                revision: 3,
                schema: Schema {
                    name: "Task".into(),
                    fields: vec![field],
                },
                editable: true,
            }],
            ..Default::default()
        };
        i.labels.insert("c_need".into(), "needs".into());
        i.labels.insert("r_dairy".into(), "Dairy".into());
        if record.is_some() {
            i.values.insert(
                "r_S".into(),
                Values {
                    revision: 5,
                    attached: true,
                    fields: BTreeMap::from([("state".into(), json!("open"))]),
                },
            );
            i.writable.push("r_S".into());
        }
        i
    }

    #[test]
    fn extension_rows_are_one_per_pair_with_the_editors_shapes() {
        let rows = extension_rows(
            &inspection(Some("r_A")),
            |uid| if uid == "r_S" { 42 } else { 0 },
        );
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(
            (r["uid"].clone(), r["name"].clone()),
            (json!("ext:r_A:r_S"), json!("Task"))
        );
        assert_eq!(
            pair_of(r["uid"].as_str().unwrap_or("")),
            Some(("r_A", "r_S"))
        );
        assert_eq!(
            (
                r["schema"]["id"].clone(),
                r["schema"]["revision"].clone(),
                r["schema"]["editable"].clone()
            ),
            (json!(42), json!(3), json!(true))
        );
        assert_eq!(
            r["schema"]["uid"],
            json!("r_S"),
            "the identity a column's binding names"
        );
        let field = &r["schema"]["fields"][0];
        assert_eq!(
            field["kind"], "select",
            "the editor's kinds: text, number, boolean, select, multi_select"
        );
        let preset = &field["choices"][0]["assertions"][0];
        assert_eq!(
            (
                preset["predicate_name"].clone(),
                preset["object_name"].clone(),
                preset["unit_name"].clone()
            ),
            (json!("needs"), json!("Dairy"), J::Null)
        );
        assert_eq!(
            r["schema_values"],
            json!({ "attached": true, "revision": 5, "writable": true, "fields": { "state": "open" } })
        );
        let none = extension_rows(&inspection(None), |_| 42);
        assert_eq!(
            (none[0]["uid"].clone(), none[0]["schema_values"].clone()),
            (json!("ext:r_S"), J::Null),
            "without a Record: schemas only"
        );
        assert_eq!(pair_of("ext:r_S"), None, "no Record to write to");
    }

    #[test]
    fn an_extension_write_hides_without_values() {
        let (values, remove, rev, srev) = extension_write(r#"{"attached":true,"revision":5,"writable":true,"fields":{"state":"done"},"remove":false,"schema_revision":3}"#).expect("a write");
        assert_eq!(
            (values, remove, rev, srev),
            (
                BTreeMap::from([("state".into(), json!("done"))]),
                false,
                5,
                Some(3)
            )
        );
        let (values, remove, _, srev) =
            extension_write(r#"{"fields":{"state":"done"},"remove":true}"#).expect("a write");
        assert!(
            values.is_empty() && remove && srev.is_none(),
            "the backend refuses values with a removal"
        );
        assert!(extension_write("not json").is_err());
    }

    #[test]
    fn assignees_carry_each_persons_record_id() {
        let mut interner = Interner::default();
        let Value::Text(t) = assignees(
            &[json!({ "uid": "r_P", "head": "Ana", "assertion": "a_1" })],
            &mut interner,
        ) else {
            panic!("text")
        };
        let v: J = serde_json::from_str(&t).expect("json");
        assert_eq!(v[0]["id"].as_u64(), Some(interner.id("r_P")));
        assert_eq!(v[0]["head"], "Ana");
        let field = fields::id("assignees").expect("the catalogue names assignees");
        let Value::Text(t) = super::super::rows::value(
            field,
            &json!([{ "uid": "r_Q", "head": "Bia" }, { "uid": "r_P", "head": "Ana" }]),
            &mut interner,
        ) else {
            panic!("text")
        };
        let v: J = serde_json::from_str(&t).expect("json");
        assert_eq!(
            (v[0]["id"].as_u64(), v[1]["id"].as_u64()),
            (Some(interner.id("r_Q")), Some(interner.id("r_P")))
        );
    }

    #[test]
    fn a_schema_is_saved_whole_as_a_creation_or_a_checked_save() {
        use nucleus::record_extension::Request;
        let definition = r#"{"name":"Task","fields":[{"id":"state","name":"State","kind":"select","archived":false,"choices":[{"id":"open","name":"Open","archived":false,"assertions":[{"predicate":"needs","object":"r_dairy","quantity":"2","unit":null}]}]},{"id":"done","name":"Done","kind":"boolean","archived":true,"choices":[]}]}"#;
        let none = |_: RecordId| None;
        let Request::Create { id, schema } =
            schema_request(true, 0, definition, none).expect("a creation")
        else {
            panic!("a creation")
        };
        assert!(id.starts_with("op_"));
        assert_eq!((schema.name.as_str(), schema.fields.len()), ("Task", 2));
        assert_eq!(
            (
                schema.fields[0].kind,
                schema.fields[1].kind,
                schema.fields[1].archived
            ),
            (FieldKind::Select, FieldKind::Boolean, true)
        );
        let preset = &schema.fields[0].choices[0].assertions[0];
        assert_eq!(
            (
                preset.predicate.as_str(),
                preset.object.as_deref(),
                preset.quantity.as_deref(),
                preset.unit.as_deref()
            ),
            ("needs", Some("r_dairy"), Some("2"), None),
            "names and identities as the form sent them: the backend resolves them"
        );
        assert!(schema.validate().is_ok(), "the backend's own checks pass");
        let Request::Save {
            expected_revision,
            schema,
            ..
        } = schema_request(false, 3, definition, none).expect("a save")
        else {
            panic!("a save")
        };
        assert_eq!(
            (expected_revision, schema.fields[0].choices[0].id.as_str()),
            (3, "open")
        );
        assert!(
            schema_request(
                true,
                0,
                r#"{"name":"Task","fields":[{"id":"x","name":"X","kind":"date","choices":[]}]}"#,
                none
            )
            .is_err(),
            "a kind the backend does not know"
        );
        assert!(schema_request(true, 0, "not json", none).is_err());
        let picked = r#"{"name":"Task","fields":[{"id":"state","name":"State","kind":"select","archived":false,"choices":[{"id":"open","name":"Open","archived":false,"assertions":[{"predicate":{"id":7},"object":{"id":9},"quantity":null,"unit":null}]}]}]}"#;
        let known = |id: RecordId| match id {
            7 => Some("c_needs".to_string()),
            9 => Some("r_dairy".to_string()),
            _ => None,
        };
        let Request::Create { schema, .. } =
            schema_request(true, 0, picked, known).expect("a creation")
        else {
            panic!("a creation")
        };
        let preset = &schema.fields[0].choices[0].assertions[0];
        assert_eq!(
            (preset.predicate.as_str(), preset.object.as_deref()),
            ("c_needs", Some("r_dairy"))
        );
        assert_eq!(
            schema_request(true, 0, picked, |id| (id == 7)
                .then(|| "c_needs".to_string()))
            .err()
            .as_deref(),
            Some("The preset's object is unavailable")
        );
    }

    #[test]
    fn a_creation_is_one_draft_with_the_forms_identity() {
        let id = nucleus::new_uid("r");
        let logs = [
            (Arc::from(" 2026-11-27T09:00:00-03:00 "), None),
            (Arc::from("  "), Some(Arc::from("x"))),
        ];
        let needs = DraftAssertion {
            predicate: "c_needs".into(),
            object: Some("r_dairy".into()),
            quantity: Some("2".into()),
            unit: None,
        };
        let d = draft(
            &id,
            " Buy milk ",
            "",
            Some(" milk "),
            Some(" 3.125 "),
            Some("2026-11-28"),
            Some(" "),
            Some("30"),
            &[needs],
            &[Arc::from("@ana"), Arc::from(" ")],
            &logs,
        )
        .expect("a draft");
        assert_eq!(
            (
                d.uid.as_str(),
                d.head.as_str(),
                d.slug.as_deref(),
                d.quantity.as_str()
            ),
            (id.as_str(), " Buy milk ", Some("milk"), "3.125"),
            "RC49: the title as typed, slug and quantity trimmed"
        );
        assert_eq!(
            d.work,
            json!({ "start": "2026-11-28", "estimate_min": 30.0, "logs": [{ "start": "2026-11-27T09:00:00-03:00", "end": null }] })
        );
        assert_eq!(
            d.assertions.len(),
            2,
            "RC52: its assertions, then one assignment per assignee row that is not blank"
        );
        assert_eq!(
            (
                d.assertions[0].predicate.as_str(),
                d.assertions[0].object.as_deref(),
                d.assertions[0].quantity.as_deref()
            ),
            ("c_needs", Some("r_dairy"), Some("2"))
        );
        assert_eq!(
            (
                d.assertions[1].predicate.as_str(),
                d.assertions[1].object.as_deref()
            ),
            ("feature:assignment", Some("@ana"))
        );
        assert!(d.validate().is_ok(), "the backend's own checks pass");
        let none = draft(
            &id,
            "",
            "",
            None,
            None,
            None,
            None,
            Some("NaN"),
            &[],
            &[],
            &[],
        )
        .expect("a draft");
        assert_eq!(
            (none.quantity.as_str(), none.work.clone()),
            ("0", json!({})),
            "RC49: no quantity is 0; RC56: NaN is no estimate"
        );
        assert_eq!(
            draft(
                &id,
                "",
                "",
                None,
                None,
                None,
                None,
                Some("soon"),
                &[],
                &[],
                &[]
            )
            .err()
            .as_deref(),
            Some("Enter an estimate in minutes")
        );
        assert!(
            draft("r_new", "", "", None, None, None, None, None, &[], &[], &[]).is_err(),
            "an identity that is not a Record uid"
        );
    }
}
