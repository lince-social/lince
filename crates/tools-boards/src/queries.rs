//! The queries the boards subscribe to: the contract with the Program's adapter, typed, with one
//! source of truth. The boards subscribe with [`BoardQuery::to_query`]; the adapter reads a
//! subscription's query with [`parse`] and translates it into a backend watch.

use crate::date::{iso, parse_iso};
use lince_content::bus::RecordId;
use std::sync::Arc;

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
    Calendar { from: i32, until: i32, zone: Arc<str>, area: Arc<str> },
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
    /// A concept's terms (O55): `name`, `language`, `preferred`, `personal`. Editing writes them.
    Terms { concept: RecordId },
    /// A concept's definition versions, newest first (O54): `definition`, `revision`,
    /// `created_at`.
    Definitions { concept: RecordId },
    /// A Record's saved content versions, newest first (O65): `head`, `body`, `amount`,
    /// `revision`, `created_at`.
    History { record: RecordId },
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
            BoardQuery::Terms { concept } => format!("terms of concept {concept}").into(),
            BoardQuery::Definitions { concept } => format!("definitions of concept {concept}").into(),
            BoardQuery::History { record } => format!("history of record {record}").into(),
            BoardQuery::Mentions { text } => format!("mention records: {text}").into(),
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
        _ => {}
    }
    let id_after = |p: &str| q.strip_prefix(p).and_then(|r| r.parse::<RecordId>().ok());
    if let Some(concept) = id_after("terms of concept ") {
        return Some(BoardQuery::Terms { concept });
    }
    if let Some(concept) = id_after("definitions of concept ") {
        return Some(BoardQuery::Definitions { concept });
    }
    if let Some(record) = id_after("history of record ") {
        return Some(BoardQuery::History { record });
    }
    if let Some(r) = q.strip_prefix("assertions of record ") {
        return r.parse().ok().map(|record| BoardQuery::Assertions { record });
    }
    if let Some(t) = q.strip_prefix("complete concepts: ") {
        return Some(BoardQuery::Complete { kind: Complete::Concepts, text: t.into() });
    }
    if let Some(t) = q.strip_prefix("mention records: ") {
        return Some(BoardQuery::Mentions { text: t.into() });
    }
    if let Some(t) = q.strip_prefix("complete records: ") {
        return Some(BoardQuery::Complete { kind: Complete::Records, text: t.into() });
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
    Some(BoardQuery::Calendar { from: parse_iso(from)?, until: parse_iso(until)?, zone: zone.into(), area: area.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_round_trips() {
        let all = [
            BoardQuery::Notices,
            BoardQuery::Assertions { record: 7 },
            BoardQuery::Complete { kind: Complete::Concepts, text: "dep".into() },
            BoardQuery::Complete { kind: Complete::Records, text: "".into() },
            BoardQuery::Calendar { from: crate::date::days_from_civil(2026, 11, 1), until: crate::date::days_from_civil(2026, 12, 1), zone: "America/Sao_Paulo".into(), area: r#"{"source":"record","where":[{"kind_eq":"task"}]}"#.into() },
            BoardQuery::Threads { record: 7 },
            BoardQuery::Messages { thread: 201 },
            BoardQuery::Linguas,
            BoardQuery::Concepts,
            BoardQuery::AllAssertions,
            BoardQuery::Terms { concept: 5 },
            BoardQuery::Definitions { concept: 5 },
            BoardQuery::History { record: 9 },
            BoardQuery::Mentions { text: "an".into() },
            BoardQuery::Mentions { text: "".into() },
        ];
        for q in all {
            assert_eq!(parse(&q.to_query()), Some(q.clone()), "{}", q.to_query());
        }
        assert_eq!(&*BoardQuery::Assertions { record: 7 }.to_query(), "assertions of record 7");
        assert_eq!(parse("tasks"), None, "a Protein is not a board query");
    }
}
