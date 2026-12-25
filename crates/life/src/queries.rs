use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifeQuery {
    Schedule {
        from_ms: i64,
        until_ms: i64,
        zone: Arc<str>,
        organ: Arc<str>,
        order: Arc<str>,
        source: Arc<str>,
    },
    WorkLog { reference: Arc<str> },
    KarmaRules,
    Rows { what: Arc<str>, arg: Arc<str> },
}

impl LifeQuery {
    pub fn rows(what: &str) -> LifeQuery {
        LifeQuery::Rows {
            what: what.into(),
            arg: "".into(),
        }
    }

    pub fn to_query(&self) -> Arc<str> {
        match self {
            LifeQuery::Schedule {
                from_ms,
                until_ms,
                zone,
                organ,
                order,
                source,
            } => format!("schedule from {from_ms} until {until_ms} in {zone} from {organ} by {order}: {source}")
                .into(),
            LifeQuery::WorkLog { reference } => format!("work log of {reference}").into(),
            LifeQuery::KarmaRules => "karma rules".into(),
            LifeQuery::Rows { what, arg } => format!("life rows {what}: {arg}").into(),
        }
    }
}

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
    let (zone, rest) = rest.split_once(" from ")?;
    let (organ, rest) = rest.split_once(" by ")?;
    let (order, source) = rest.split_once(": ")?;
    Some(LifeQuery::Schedule {
        from_ms: from.parse().ok()?,
        until_ms: until.parse().ok()?,
        zone: zone.into(),
        organ: organ.into(),
        order: order.into(),
        source: source.into(),
    })
}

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
                organ: "organ-a".into(),
                order: "#task desc".into(),
                source: r#"[{"kind_eq":"task"}]"#.into(),
            },
            LifeQuery::Schedule {
                from_ms: -5,
                until_ms: 7,
                zone: "UTC".into(),
                organ: "".into(),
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
