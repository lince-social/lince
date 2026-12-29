use crate::date::{iso, parse_iso};
use lince_content::bus::RecordId;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inspect {
    Publication { publication: RecordId },
    Package { package: Arc<str> },
    Export { lingua: RecordId },
    Translations { package: Arc<str> },
    Meaning { concept: RecordId },
    Terminology,
    Feature { feature: Arc<str> },
    FeaturePreview {
        feature: Arc<str>,
        concept: RecordId,
        enabled: bool,
        write: bool,
    },
    KnowledgeItem { source: Arc<str>, item: Arc<str> },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Complete {
    Concepts,
    Records,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoardQuery {
    Notices,
    Assertions { record: RecordId },
    Complete { kind: Complete, text: Arc<str> },
    Calendar {
        from: i32,
        until: i32,
        zone: Arc<str>,
        area: Arc<str>,
    },
    Threads { record: RecordId },
    Thread { thread: RecordId },
    Messages { thread: RecordId },
    Linguas,
    Concepts,
    AllAssertions,
    RecordCatalog,
    Terms { concept: RecordId },
    Definitions { concept: RecordId },
    History { record: RecordId },
    Publications { lingua: RecordId },
    Inspect(Inspect),
    HeadSearch { text: Arc<str> },
    KnowledgeSources,
    KnowledgeSearch {
        text: Arc<str>,
        sources: Vec<Arc<str>>,
    },
    Calls { thread: RecordId },
    CallMembership { thread: RecordId },
    Mentions { text: Arc<str> },
}

impl BoardQuery {
    pub fn to_query(&self) -> Arc<str> {
        match self {
            BoardQuery::Notices => "notices".into(),
            BoardQuery::Assertions { record } => format!("assertions of record {record}").into(),
            BoardQuery::Complete { kind: Complete::Concepts, text } => format!("complete concepts: {text}").into(),
            BoardQuery::Complete { kind: Complete::Records, text } => format!("complete records: {text}").into(),
            BoardQuery::Calendar { from, until, zone, area } => format!("calendar from {} until {} in {zone}: {area}", iso(*from), iso(*until)).into(),
            BoardQuery::Threads { record } => format!("threads of record {record}").into(),
            BoardQuery::Thread { thread } => format!("details of thread {thread}").into(),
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
    if let Some(r) = q.strip_prefix("details of thread ") {
        return r.parse().ok().map(|thread| BoardQuery::Thread { thread });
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
            BoardQuery::Thread { thread: 8 },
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
