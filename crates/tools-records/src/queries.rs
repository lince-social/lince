//! The queries the Record tools subscribe to: the contract with the Program's adapter, typed, with
//! one source of truth. A tool subscribes with [`RecordQuery::to_query`]; the adapter reads a
//! subscription's query with [`parse`] and translates it into a backend watch
//! (`crates/next/src/adapter/records.rs`).

use lince_content::bus::RecordId;
use std::sync::Arc;

/// People offered by an assignee picker (RV41): at most this many rows.
pub const PEOPLE: u32 = 100;

/// A query of the Record tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordQuery {
    /// One Record in full, live (RV8): its properties (`head`, `body`, `slug`, `quantity`,
    /// `assertions`, `kind`), its work data (`start_date`, `due_date`, `estimate_min`,
    /// `spent_seconds`, `running_since`, `work_logs`) and its `assignees`, as the subscription's
    /// fields ask. One row, or none while the Record is unavailable (RV13).
    Record { record: RecordId },
    /// People — Records of kind person — whose title or slug contains `text`, ignoring case, by
    /// title, windowed (RV41 changed): `head`, `slug`.
    People { text: Arc<str> },
    /// The extension schemas a Record may use, by name, live (RX11 changed): every schema the user
    /// may see (at most 256 saved ones, plus those attached to the Record). One row per pair of
    /// Record and schema — its own id, so two Records' values never share a cell — with `name`, the
    /// schema's definition as JSON in `schema` (`{"id", "revision", "editable", "fields": [{"id",
    /// "name", "kind", "archived", "choices": [{"id", "name", "archived", "assertions":
    /// [{"predicate", "predicate_name", "object", "object_name", "quantity", "unit",
    /// "unit_name"}]}]}]}`, the names when the backend has them) and the Record's values as JSON in
    /// `schema_values` (`{"attached", "revision", "writable", "fields": {field id: value}}`; null
    /// without a Record). A write of `schema_values` (`{"fields": {..}, "remove": bool, "revision":
    /// the values' revision read, "schema_revision": the schema's}`) applies them (RX46) or hides
    /// the schema (RX49).
    Extensions { record: Option<RecordId> },
    /// Records that match a creation form's fields (RC20–RC30, changed: one windowed query
    /// re-issued as the fields change, `05k`): for each condition, the field's text (trimmed,
    /// lower-cased) appears in the Record's value; ordered by title: `head`, `slug`. Every match's
    /// key comes (so the form can say how many there are, RC34); the form's window asks for the
    /// first [`FIND`] rows in full. Conditions are (field name, text) pairs, written as a JSON
    /// object.
    Find { conditions: Vec<(Arc<str>, Arc<str>)> },
    /// What a picker lists (RX66–RX67 changed: a windowed query re-issued as the text changes):
    /// Records whose title or slug contains `text` (`head`, `slug`), or concepts whose name
    /// contains it (`name`), ignoring case, by name, at most [`PICKS`]. A row's Record is the
    /// thing picked.
    Pick { what: Pick, text: Arc<str> },
    /// The Record a typed reference names (RX20): an identity or a slug, as typed. One row
    /// (`head`, `slug`), or none when no Record the user may read has it.
    Reference { text: Arc<str> },
}

/// Matches a creation form shows at most (RC34).
pub const FIND: u32 = 100;

/// Results a picker shows at most (RX66 changed).
pub const PICKS: u32 = 100;

/// What a picker offers (RX66–RX68).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Records, by title or slug.
    Records,
    /// Concepts, by name.
    Concepts,
}

impl RecordQuery {
    /// The query text a subscription carries.
    pub fn to_query(&self) -> Arc<str> {
        match self {
            RecordQuery::Record { record } => format!("record {record}").into(),
            RecordQuery::People { text } => format!("people matching: {text}").into(),
            RecordQuery::Extensions { record: Some(record) } => format!("extensions of record {record}").into(),
            RecordQuery::Extensions { record: None } => "extension schemas".into(),
            RecordQuery::Find { conditions } => {
                let map: serde_json::Map<String, serde_json::Value> = conditions.iter().map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string()))).collect();
                format!("find records: {}", serde_json::Value::Object(map)).into()
            }
            RecordQuery::Pick { what: Pick::Records, text } => format!("pick records: {text}").into(),
            RecordQuery::Pick { what: Pick::Concepts, text } => format!("pick concepts: {text}").into(),
            RecordQuery::Reference { text } => format!("record reference: {text}").into(),
        }
    }
}

/// The Record query a subscription's text names, if it is one.
pub fn parse(q: &str) -> Option<RecordQuery> {
    // Before "record {id}": the two begin alike.
    if let Some(t) = q.strip_prefix("record reference: ") {
        return Some(RecordQuery::Reference { text: t.into() });
    }
    if let Some(r) = q.strip_prefix("record ") {
        return r.parse().ok().map(|record| RecordQuery::Record { record });
    }
    if let Some(t) = q.strip_prefix("people matching: ") {
        return Some(RecordQuery::People { text: t.into() });
    }
    if q == "extension schemas" {
        return Some(RecordQuery::Extensions { record: None });
    }
    if let Some(r) = q.strip_prefix("extensions of record ") {
        return r.parse().ok().map(|record| RecordQuery::Extensions { record: Some(record) });
    }
    if let Some(j) = q.strip_prefix("find records: ") {
        let v: serde_json::Value = serde_json::from_str(j).ok()?;
        let conditions = v.as_object()?.iter().filter_map(|(k, v)| Some((Arc::from(k.as_str()), Arc::from(v.as_str()?)))).collect();
        return Some(RecordQuery::Find { conditions });
    }
    if let Some(t) = q.strip_prefix("pick records: ") {
        return Some(RecordQuery::Pick { what: Pick::Records, text: t.into() });
    }
    if let Some(t) = q.strip_prefix("pick concepts: ") {
        return Some(RecordQuery::Pick { what: Pick::Concepts, text: t.into() });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_round_trips() {
        let all = [RecordQuery::Record { record: 7 }, RecordQuery::Record { record: u64::MAX }, RecordQuery::People { text: "".into() }, RecordQuery::People { text: "ana: maria".into() }, RecordQuery::Extensions { record: Some(7) }, RecordQuery::Extensions { record: None }, RecordQuery::Find { conditions: vec![] }, RecordQuery::Find { conditions: vec![("head".into(), "milk \"2\"".into()), ("slug".into(), "buy".into())] }, RecordQuery::Pick { what: Pick::Records, text: "".into() }, RecordQuery::Pick { what: Pick::Records, text: "buy: milk".into() }, RecordQuery::Pick { what: Pick::Concepts, text: "needs".into() }, RecordQuery::Reference { text: "@milk".into() }];
        for q in all {
            assert_eq!(parse(&q.to_query()), Some(q.clone()), "{}", q.to_query());
        }
        assert_eq!(&*RecordQuery::Record { record: 7 }.to_query(), "record 7");
        assert_eq!(parse("record seven"), None);
        assert_eq!(parse(r#"{"source":"record"}"#), None, "a Protein is not a Record query");
        assert_eq!(parse("notices"), None, "a board query is not a Record query");
    }
}
