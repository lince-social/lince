//! The queries the Life components subscribe to: the contract with the Program's adapter, typed, with
//! one source of truth (as lince-boards' `queries`). A component subscribes with
//! [`LifeQuery::to_query`]; the adapter (`crates/interface/src/adapter/life.rs`) reads a subscription's
//! query with [`parse`] and answers it from the backend.

use std::sync::Arc;

/// A query of the Life components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifeQuery {
    /// A Time Castle's schedule (TC17–TC27): the backend's Schedule over `from_ms` (inclusive) to
    /// `until_ms` (exclusive) in `zone`, with the forecast, of the Records `source` filters (a
    /// Protein's `where` as JSON; empty: every Record of the local Cell), in the work order
    /// `order` (assertion keys, "#task desc" when empty). One row per entry: `head`, `quantity`
    /// (the Record's), `source_record` (the Record), `origin` ("manual" | "need" | "recurring" |
    /// "projection"), `schedule_category` ("timed" | "all-day" | "overdue"), `from_ms`, `until_ms`,
    /// `schedule_preview`, `queue_offset_ms` and `queue_duration_ms` (queued at the cursor), `estimate_min`,
    /// `start_date`, `due_date`, `intended_at_ms`, `origin_rule`; and one row with
    /// `schedule_status` ("ready" | "updating" | "incomplete:{reason}") and `origin` "status".
    Schedule {
        from_ms: i64,
        until_ms: i64,
        zone: Arc<str>,
        order: Arc<str>,
        source: Arc<str>,
    },
    /// One Record's work log (WT10): the Record whose slug or uid is `reference` (a leading "#" or
    /// "@" ignored; an "r_…" uid looked up by uid, anything else by slug), at most one row:
    /// `head`, `work_logs`, `spent_seconds`, `running_since`.
    WorkLog { reference: Arc<str> },
    /// Every Karma rule the Person may read, newest first (K6–K7): `name`, `slug`, `revision`,
    /// `rule_state` ("active" | "paused") and the three fields' text, `karma_condition`,
    /// `karma_threshold`, `karma_consequence`, and `karma_links`: the shared field behind each of
    /// the three, as JSON text `[[uid, revision], …]` (K33, K44).
    KarmaRules,
    /// A list a component shows whole and live: `what` names it (each component's module names its own, with
    /// what its rows hold) and `arg` narrows it. A row carries `life_data`: JSON text of what the
    /// list says of it, its `"name"` and `"revision"` included; and, where the row is a Record,
    /// the Record's own `slug`, `head` and `quantity` as its cells.
    Rows { what: Arc<str>, arg: Arc<str> },
}

impl LifeQuery {
    /// The live list named `what`.
    pub fn rows(what: &str) -> LifeQuery {
        LifeQuery::Rows {
            what: what.into(),
            arg: "".into(),
        }
    }

    /// The query text a subscription carries.
    pub fn to_query(&self) -> Arc<str> {
        match self {
            LifeQuery::Schedule {
                from_ms,
                until_ms,
                zone,
                order,
                source,
            } => format!("schedule from {from_ms} until {until_ms} in {zone} by {order}: {source}")
                .into(),
            LifeQuery::WorkLog { reference } => format!("work log of {reference}").into(),
            LifeQuery::KarmaRules => "karma rules".into(),
            LifeQuery::Rows { what, arg } => format!("life rows {what}: {arg}").into(),
        }
    }
}

/// The Life query a subscription's text names, if it is one.
pub fn parse(q: &str) -> Option<LifeQuery> {
    if q == "karma rules" {
        return Some(LifeQuery::KarmaRules);
    }
    if let Some(r) = q.strip_prefix("life rows ") {
        let (what, arg) = r.split_once(": ")?;
        return Some(LifeQuery::Rows {
            what: what.into(),
            arg: arg.into(),
        });
    }
    if let Some(r) = q.strip_prefix("work log of ") {
        return Some(LifeQuery::WorkLog {
            reference: r.into(),
        });
    }
    let rest = q.strip_prefix("schedule from ")?;
    let (from, rest) = rest.split_once(" until ")?;
    let (until, rest) = rest.split_once(" in ")?;
    let (zone, rest) = rest.split_once(" by ")?;
    let (order, source) = rest.split_once(": ")?;
    Some(LifeQuery::Schedule {
        from_ms: from.parse().ok()?,
        until_ms: until.parse().ok()?,
        zone: zone.into(),
        order: order.into(),
        source: source.into(),
    })
}

/// A work-log reference as the backend reads it (WT10): without a leading "#" or "@", trimmed.
pub fn reference(text: &str) -> &str {
    text.trim().trim_start_matches(['#', '@']).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_round_trips() {
        let all = [
            LifeQuery::Schedule {
                from_ms: 1_795_773_300_000,
                until_ms: 1_795_777_800_000,
                zone: "America/Sao_Paulo".into(),
                order: "#task desc".into(),
                source: r#"[{"kind_eq":"task"}]"#.into(),
            },
            LifeQuery::Schedule {
                from_ms: -5,
                until_ms: 7,
                zone: "UTC".into(),
                order: "".into(),
                source: "".into(),
            },
            LifeQuery::WorkLog {
                reference: "review: notes".into(),
            },
            LifeQuery::KarmaRules,
            LifeQuery::Rows {
                what: "karma.schedules".into(),
                arg: "".into(),
            },
            LifeQuery::Rows {
                what: "frequencies".into(),
                arg: "a: b".into(),
            },
        ];
        for q in all {
            assert_eq!(parse(&q.to_query()), Some(q.clone()), "{}", q.to_query());
        }
        assert_eq!(parse("notices"), None);
        assert_eq!(reference("  #@review "), "review");
    }
}
