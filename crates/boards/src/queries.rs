//! The queries the boards subscribe to: the contract with the Program's adapter, typed, with one
//! source of truth. The boards subscribe with [`BoardQuery::to_query`]; the adapter reads a
//! subscription's query with [`parse`] and translates it into a backend watch.

use crate::date::{iso, parse_iso};
use lince_content::bus::RecordId;
use serde_json::{Value, json};
use std::sync::Arc;

/// What an inspection of the ontology reads (O27–O36, O54, O58, O63, O64, O70): a query whose rows
/// are its result, never a change (O72 changed). Every row carries `kind`, naming what it is, and
/// the fields listed for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inspect {
    /// A publication (O30, O33): a `publication` row (`name`, `revision`, `concept_count`, `source`
    /// the source Organ's id), then a `meaning` row per meaning (`original_name`, `definition`).
    Publication { publication: RecordId },
    /// A pasted Vocabulary package (O32): the rows of [`Inspect::Publication`].
    Package { package: Arc<str> },
    /// The translation package of a Vocabulary (O34): one `package` row, its `body` the package.
    Export { lingua: RecordId },
    /// A pasted translation package (O34): a `translations` row (`concept_count` its meanings,
    /// `amount` the missing source meanings), then a `meaning` row per meaning (`original_name`,
    /// `name` the terms it adds, `definition`).
    Translations { package: Arc<str> },
    /// A meaning and its uses (O58): an `origin` row (`origin` the Organ, else "Lince" or "this
    /// Organ"; `amount` the visible uses; `permanent` true when more uses need a narrower search),
    /// then a `use` row per use (`head`, `source_record`).
    Meaning { concept: RecordId },
    /// The Person's terminology choices (O51, O63): a `context` row (`name`, empty for General),
    /// then a `choice` row per chosen wording (`name` the concept's, `head` the wording).
    Terminology,
    /// A feature's meanings (O64): a `feature` row (`name`, `revision`, `concept_count` the accepted
    /// meanings, `concept_id` what new controls write).
    Feature { feature: Arc<str> },
    /// A reviewed change of a feature's meaning (O64): a `preview` row (`amount` the existing
    /// assertions, `concept_count` the incompatible ones, `permanent` true when it can apply).
    FeaturePreview {
        feature: Arc<str>,
        concept: RecordId,
        enabled: bool,
        write: bool,
    },
    /// A knowledge source's item (O70): an `item` row (`name` its title, `source`, `revision`,
    /// `visibility` its availability, `body` its content, `message` its license), then a `claim`
    /// row per claim (`head`).
    KnowledgeItem { source: Arc<str>, item: Arc<str> },
    /// A question about temporary or saved knowledge (O68, O71), as
    /// `ontology::KnowledgeRead::json` writes it: its rows are what that question documents.
    Knowledge { read: Arc<str> },
}

impl Inspect {
    fn json(&self) -> Value {
        match self {
            Inspect::Publication { publication } => json!({ "publication": publication }),
            Inspect::Package { package } => json!({ "package": &**package }),
            Inspect::Export { lingua } => json!({ "export": lingua }),
            Inspect::Translations { package } => json!({ "translations": &**package }),
            Inspect::Meaning { concept } => json!({ "meaning": concept }),
            Inspect::Terminology => json!({ "terminology": true }),
            Inspect::Feature { feature } => json!({ "feature": &**feature }),
            Inspect::FeaturePreview {
                feature,
                concept,
                enabled,
                write,
            } => {
                json!({ "feature_preview": { "feature": &**feature, "concept": concept, "enabled": enabled, "write": write } })
            }
            Inspect::KnowledgeItem { source, item } => {
                json!({ "knowledge_item": { "source": &**source, "item": &**item } })
            }
            Inspect::Knowledge { read } => json!({ "knowledge": &**read }),
        }
    }

    fn from_json(v: &Value) -> Option<Inspect> {
        let o = v.as_object()?;
        let (k, a) = o.iter().next()?;
        let text = |v: &Value| v.as_str().map(Arc::from);
        Some(match k.as_str() {
            "publication" => Inspect::Publication {
                publication: a.as_u64()?,
            },
            "package" => Inspect::Package { package: text(a)? },
            "export" => Inspect::Export {
                lingua: a.as_u64()?,
            },
            "translations" => Inspect::Translations { package: text(a)? },
            "meaning" => Inspect::Meaning {
                concept: a.as_u64()?,
            },
            "terminology" => Inspect::Terminology,
            "feature" => Inspect::Feature { feature: text(a)? },
            "feature_preview" => Inspect::FeaturePreview {
                feature: text(a.get("feature")?)?,
                concept: a.get("concept")?.as_u64()?,
                enabled: a.get("enabled")?.as_bool()?,
                write: a.get("write")?.as_bool()?,
            },
            "knowledge_item" => Inspect::KnowledgeItem {
                source: text(a.get("source")?)?,
                item: text(a.get("item")?)?,
            },
            "knowledge" => Inspect::Knowledge { read: text(a)? },
            _ => return None,
        })
    }
}

/// What completions ask for (E24).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Complete {
    /// Concepts whose name, original name or alternative terms contain the text.
    Concepts,
    /// Records whose slug or title contains the text (Records without a slug are not offered).
    Records,
}

/// A query of the boards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoardQuery {
    /// The backend's notice log, one row per notice, oldest first (N34–N38): `source`, `message`,
    /// `occurrences`, `last_seen`.
    Notices,
    /// One Record's active assertions, one row per assertion with names resolved (E9–E12):
    /// `predicate`, `predicate_id`, `target`, `address`, `amount`, `unit_name`, `role`.
    Assertions { record: RecordId },
    /// At most 12 completions of `text`, ranked by the backend (E25, E26): concepts' `name`,
    /// `original_name`, `concept_id`; Records' `slug`, `head`.
    Complete { kind: Complete, text: Arc<str> },
    /// A Protein Area's Records restricted to the days `from` (inclusive) to `until` (exclusive)
    /// in `zone`, with projections (C13): `head`, `start_date`, `due_date` as local days,
    /// `origin`, `amount`, `source_record`. Days are days since 1970-01-01.
    Calendar {
        from: i32,
        until: i32,
        zone: Arc<str>,
        area: Arc<str>,
    },
    /// A Record's threads, oldest first (T6): `head`.
    Threads { record: RecordId },
    /// A thread's messages, newest first, windowed (T7): `body`, `author_name`, `message_state`.
    Messages { thread: RecordId },
    /// Every Lingua (O21–O23): `name`, `visibility`, `concept_count`, `organ_count`, `permanent`.
    /// Renaming writes `name`.
    Linguas,
    /// Every concept (O37–O45): `name`, `parents` and `linguas` (Record ids). Renaming writes
    /// `name`; including, removing and parent links write `linguas` and `parents`.
    Concepts,
    /// Every active assertion, when no subject is chosen (O47 changed): the assertion row fields.
    AllAssertions,
    /// Every Record, by title (O17), for the ontology's Record and Organ choosers: `head`, `slug`,
    /// `kind` ("organ" for an Organ), `permanent` (true for the Organ this Cell manages).
    RecordCatalog,
    /// A concept's terms (O55): `name`, `language`, `preferred`, `personal`. Editing writes them.
    Terms { concept: RecordId },
    /// A concept's definition versions, newest first (O54): `definition`, `revision`,
    /// `created_at`.
    Definitions { concept: RecordId },
    /// A Record's saved content versions, newest first (O65): `head`, `body`, `amount`,
    /// `revision`, `created_at`.
    History { record: RecordId },
    /// A Vocabulary's publications, newest first, at most 30 (O28): `revision`, `visibility`
    /// ("active" or "withdrawn").
    Publications { lingua: RecordId },
    /// An inspection (O72 changed: a query, not a change).
    Inspect(Inspect),
    /// At most 30 Records whose head contains `text`, case ignored (O67): `head`.
    HeadSearch { text: Arc<str> },
    /// The knowledge sources (O68): `name`, `kind` ("online" or "offline"), `preferred` (chosen).
    KnowledgeSources,
    /// A search of the chosen knowledge sources (O69): a `source` row per source (`name`, `permanent`
    /// true when its results are complete), then a `result` row per result (`name` its title,
    /// `source`, `concept_id` the item's id at its source).
    KnowledgeSearch {
        text: Arc<str>,
        sources: Vec<Arc<str>>,
    },
    /// A thread's calls (M5–M7): a `live` row per participant of its live call (`name`, `source` the
    /// Organ), then a `finished` row per finished call, newest first (`name` who started it,
    /// `created_at` when, `amount` its duration in seconds). Presence arrives as row changes.
    Calls { thread: RecordId },
    /// Who can take part in a thread's calls and groups (M15, M18, M46–M49): a `person` row per Person
    /// to call as (`name`; `personal` true when admitted; a write of `personal` admits or revokes), a
    /// `member` row per group member (`name`, `visibility` "accepted", "invited" or "removed"; a write
    /// of `visibility` "removed" removes it), an `organ` row per contact that can be invited (`name`;
    /// `preferred` true when in the thread now).
    CallMembership { thread: RecordId },
    /// At most 12 Records to mention for `text` (T57), ranked by the backend: the exact short name
    /// first, then those starting with the text, then by title and id, matching the short name,
    /// the title or the id case-insensitively; empty text lists Records without a short name
    /// first. Rows: `slug`, `head`.
    Mentions { text: Arc<str> },
}

impl BoardQuery {
    /// The query text a subscription carries.
    pub fn to_query(&self) -> Arc<str> {
        match self {
            BoardQuery::Notices => "notices".into(),
            BoardQuery::Assertions { record } => format!("assertions of record {record}").into(),
            BoardQuery::Complete { kind: Complete::Concepts, text } => format!("complete concepts: {text}").into(),
            BoardQuery::Complete { kind: Complete::Records, text } => format!("complete records: {text}").into(),
            BoardQuery::Calendar { from, until, zone, area } => format!("calendar from {} until {} in {zone}: {area}", iso(*from), iso(*until)).into(),
            BoardQuery::Threads { record } => format!("threads of record {record}").into(),
            BoardQuery::Messages { thread } => format!("messages of thread {thread}").into(),
            BoardQuery::Linguas => "linguas".into(),
            BoardQuery::Concepts => "concepts".into(),
            BoardQuery::AllAssertions => "all assertions".into(),
            BoardQuery::RecordCatalog => "record catalog".into(),
            BoardQuery::Terms { concept } => format!("terms of concept {concept}").into(),
            BoardQuery::Definitions { concept } => format!("definitions of concept {concept}").into(),
            BoardQuery::History { record } => format!("history of record {record}").into(),
            BoardQuery::Mentions { text } => format!("mention records: {text}").into(),
            BoardQuery::Publications { lingua } => format!("publications of lingua {lingua}").into(),
            BoardQuery::Calls { thread } => format!("calls of thread {thread}").into(),
            BoardQuery::CallMembership { thread } => format!("call membership of thread {thread}").into(),
            BoardQuery::Inspect(i) => format!("inspect {}", i.json()).into(),
            BoardQuery::HeadSearch { text } => format!("records with head: {text}").into(),
            BoardQuery::KnowledgeSources => "knowledge sources".into(),
            BoardQuery::KnowledgeSearch { text, sources } => format!("knowledge search {}", json!({ "text": &**text, "sources": sources.iter().map(|s| &**s).collect::<Vec<_>>() })).into(),
        }
    }
}

/// The board query a subscription's text names, if it is one.
pub fn parse(q: &str) -> Option<BoardQuery> {
    match q {
        "notices" => return Some(BoardQuery::Notices),
        "linguas" => return Some(BoardQuery::Linguas),
        "concepts" => return Some(BoardQuery::Concepts),
        "all assertions" => return Some(BoardQuery::AllAssertions),
        "record catalog" => return Some(BoardQuery::RecordCatalog),
        "knowledge sources" => return Some(BoardQuery::KnowledgeSources),
        _ => {}
    }
    if let Some(j) = q.strip_prefix("inspect ") {
        return Inspect::from_json(&serde_json::from_str(j).ok()?).map(BoardQuery::Inspect);
    }
    if let Some(j) = q.strip_prefix("knowledge search ") {
        let v: Value = serde_json::from_str(j).ok()?;
        let sources = v
            .get("sources")?
            .as_array()?
            .iter()
            .map(|s| s.as_str().map(Arc::from))
            .collect::<Option<Vec<_>>>()?;
        return Some(BoardQuery::KnowledgeSearch {
            text: Arc::from(v.get("text")?.as_str()?),
            sources,
        });
    }
    if let Some(t) = q.strip_prefix("records with head: ") {
        return Some(BoardQuery::HeadSearch { text: t.into() });
    }
    let id_after = |p: &str| q.strip_prefix(p).and_then(|r| r.parse::<RecordId>().ok());
    if let Some(concept) = id_after("terms of concept ") {
        return Some(BoardQuery::Terms { concept });
    }
    if let Some(concept) = id_after("definitions of concept ") {
        return Some(BoardQuery::Definitions { concept });
    }
    if let Some(thread) = id_after("calls of thread ") {
        return Some(BoardQuery::Calls { thread });
    }
    if let Some(thread) = id_after("call membership of thread ") {
        return Some(BoardQuery::CallMembership { thread });
    }
    if let Some(lingua) = id_after("publications of lingua ") {
        return Some(BoardQuery::Publications { lingua });
    }
    if let Some(record) = id_after("history of record ") {
        return Some(BoardQuery::History { record });
    }
    if let Some(r) = q.strip_prefix("assertions of record ") {
        return r
            .parse()
            .ok()
            .map(|record| BoardQuery::Assertions { record });
    }
    if let Some(t) = q.strip_prefix("complete concepts: ") {
        return Some(BoardQuery::Complete {
            kind: Complete::Concepts,
            text: t.into(),
        });
    }
    if let Some(t) = q.strip_prefix("mention records: ") {
        return Some(BoardQuery::Mentions { text: t.into() });
    }
    if let Some(t) = q.strip_prefix("complete records: ") {
        return Some(BoardQuery::Complete {
            kind: Complete::Records,
            text: t.into(),
        });
    }
    if let Some(r) = q.strip_prefix("threads of record ") {
        return r.parse().ok().map(|record| BoardQuery::Threads { record });
    }
    if let Some(r) = q.strip_prefix("messages of thread ") {
        return r.parse().ok().map(|thread| BoardQuery::Messages { thread });
    }
    let rest = q.strip_prefix("calendar from ")?;
    let (from, rest) = rest.split_once(" until ")?;
    let (until, rest) = rest.split_once(" in ")?;
    let (zone, area) = rest.split_once(": ")?;
    Some(BoardQuery::Calendar {
        from: parse_iso(from)?,
        until: parse_iso(until)?,
        zone: zone.into(),
        area: area.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_round_trips() {
        let all = [
            BoardQuery::Notices,
            BoardQuery::Assertions { record: 7 },
            BoardQuery::Complete {
                kind: Complete::Concepts,
                text: "dep".into(),
            },
            BoardQuery::Complete {
                kind: Complete::Records,
                text: "".into(),
            },
            BoardQuery::Calendar {
                from: crate::date::days_from_civil(2026, 11, 1),
                until: crate::date::days_from_civil(2026, 12, 1),
                zone: "America/Sao_Paulo".into(),
                area: r#"{"source":"record","where":[{"kind_eq":"task"}]}"#.into(),
            },
            BoardQuery::Threads { record: 7 },
            BoardQuery::Messages { thread: 201 },
            BoardQuery::Linguas,
            BoardQuery::Concepts,
            BoardQuery::AllAssertions,
            BoardQuery::RecordCatalog,
            BoardQuery::Terms { concept: 5 },
            BoardQuery::Definitions { concept: 5 },
            BoardQuery::History { record: 9 },
            BoardQuery::Mentions { text: "an".into() },
            BoardQuery::Mentions { text: "".into() },
            BoardQuery::Publications { lingua: 3 },
            BoardQuery::Calls { thread: 201 },
            BoardQuery::CallMembership { thread: 201 },
            BoardQuery::Inspect(Inspect::Publication { publication: 30 }),
            BoardQuery::Inspect(Inspect::Package {
                package: "{\"format\":1}\n spaced".into(),
            }),
            BoardQuery::Inspect(Inspect::Export { lingua: 3 }),
            BoardQuery::Inspect(Inspect::Translations {
                package: "{}".into(),
            }),
            BoardQuery::Inspect(Inspect::Meaning { concept: 5 }),
            BoardQuery::Inspect(Inspect::Terminology),
            BoardQuery::Inspect(Inspect::Feature {
                feature: "assignment".into(),
            }),
            BoardQuery::Inspect(Inspect::FeaturePreview {
                feature: "thread".into(),
                concept: 5,
                enabled: true,
                write: false,
            }),
            BoardQuery::Inspect(Inspect::KnowledgeItem {
                source: "wikidata-en".into(),
                item: "Q42".into(),
            }),
            BoardQuery::Inspect(Inspect::Knowledge {
                read: r#"{"export":{"record":7}}"#.into(),
            }),
            BoardQuery::HeadSearch { text: "kit".into() },
            BoardQuery::KnowledgeSources,
            BoardQuery::KnowledgeSearch {
                text: "Douglas Adams".into(),
                sources: vec!["example".into(), "wikidata-en".into()],
            },
        ];
        for q in all {
            assert_eq!(parse(&q.to_query()), Some(q.clone()), "{}", q.to_query());
        }
        assert_eq!(
            &*BoardQuery::Assertions { record: 7 }.to_query(),
            "assertions of record 7"
        );
        assert_eq!(parse("tasks"), None, "a Protein is not a board query");
    }
}
