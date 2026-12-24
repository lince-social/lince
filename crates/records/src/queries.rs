use lince_content::bus::RecordId;
use std::sync::Arc;

pub const PEOPLE: u32 = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordQuery {
    Record { record: RecordId },
    People { text: Arc<str> },
    Extensions { record: Option<RecordId> },
    Find {
        conditions: Vec<(Arc<str>, Arc<str>)>,
        narrow: Narrow,
    },
    Pick { what: Pick, text: Arc<str> },
    Reference { text: Arc<str> },
}

pub const FIND: u32 = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Narrow {
    pub commands: bool,
    pub assertions: Vec<[Arc<str>; 4]>,
    pub assignees: Vec<Arc<str>>,
    pub logs: Vec<(Arc<str>, Arc<str>)>,
}

impl Narrow {
    fn write(&self, map: &mut serde_json::Map<String, serde_json::Value>) {
        use serde_json::json;
        if self.commands {
            map.insert("$commands".into(), json!(true));
        }
        if !self.assertions.is_empty() {
            map.insert(
                "$assertions".into(),
                json!(
                    self.assertions
                        .iter()
                        .map(|a| a.iter().map(|part| &**part).collect::<Vec<&str>>())
                        .collect::<Vec<_>>()
                ),
            );
        }
        if !self.assignees.is_empty() {
            map.insert(
                "$assignees".into(),
                json!(self.assignees.iter().map(|a| &**a).collect::<Vec<&str>>()),
            );
        }
        if !self.logs.is_empty() {
            map.insert(
                "$logs".into(),
                json!(
                    self.logs
                        .iter()
                        .map(|(start, end)| [&**start, &**end])
                        .collect::<Vec<_>>()
                ),
            );
        }
    }

    fn read(map: &serde_json::Map<String, serde_json::Value>) -> Narrow {
        let list = |key: &str| {
            map.get(key)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        };
        let text = |v: &serde_json::Value, i: usize| {
            Arc::<str>::from(v.get(i).and_then(|t| t.as_str()).unwrap_or(""))
        };
        Narrow {
            commands: map
                .get("$commands")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            assertions: list("$assertions")
                .iter()
                .map(|a| [text(a, 0), text(a, 1), text(a, 2), text(a, 3)])
                .collect(),
            assignees: list("$assignees")
                .iter()
                .filter_map(|a| a.as_str().map(Arc::from))
                .collect(),
            logs: list("$logs")
                .iter()
                .map(|l| (text(l, 0), text(l, 1)))
                .collect(),
        }
    }
}

pub const PICKS: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Records,
    Concepts,
}

impl RecordQuery {
    pub fn to_query(&self) -> Arc<str> {
        match self {
            RecordQuery::Record { record } => format!("record {record}").into(),
            RecordQuery::People { text } => format!("people matching: {text}").into(),
            RecordQuery::Extensions {
                record: Some(record),
            } => format!("extensions of record {record}").into(),
            RecordQuery::Extensions { record: None } => "extension schemas".into(),
            RecordQuery::Find { conditions, narrow } => {
                let mut map: serde_json::Map<String, serde_json::Value> = conditions
                    .iter()
                    .map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string())))
                    .collect();
                narrow.write(&mut map);
                format!("find records: {}", serde_json::Value::Object(map)).into()
            }
            RecordQuery::Pick {
                what: Pick::Records,
                text,
            } => format!("pick records: {text}").into(),
            RecordQuery::Pick {
                what: Pick::Concepts,
                text,
            } => format!("pick concepts: {text}").into(),
            RecordQuery::Reference { text } => format!("record reference: {text}").into(),
        }
    }
}

pub fn parse(q: &str) -> Option<RecordQuery> {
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
        return r.parse().ok().map(|record| RecordQuery::Extensions {
            record: Some(record),
        });
    }
    if let Some(j) = q.strip_prefix("find records: ") {
        let v: serde_json::Value = serde_json::from_str(j).ok()?;
        let map = v.as_object()?;
        let conditions = map
            .iter()
            .filter(|(k, _)| !k.starts_with('$'))
            .filter_map(|(k, v)| Some((Arc::from(k.as_str()), Arc::from(v.as_str()?))))
            .collect();
        return Some(RecordQuery::Find {
            conditions,
            narrow: Narrow::read(map),
        });
    }
    if let Some(t) = q.strip_prefix("pick records: ") {
        return Some(RecordQuery::Pick {
            what: Pick::Records,
            text: t.into(),
        });
    }
    if let Some(t) = q.strip_prefix("pick concepts: ") {
        return Some(RecordQuery::Pick {
            what: Pick::Concepts,
            text: t.into(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_round_trips() {
        let all = [
            RecordQuery::Record { record: 7 },
            RecordQuery::Record { record: u64::MAX },
            RecordQuery::People { text: "".into() },
            RecordQuery::People {
                text: "ana: maria".into(),
            },
            RecordQuery::Extensions { record: Some(7) },
            RecordQuery::Extensions { record: None },
            RecordQuery::Find {
                conditions: vec![],
                narrow: Narrow::default(),
            },
            RecordQuery::Find {
                conditions: vec![
                    ("head".into(), "milk \"2\"".into()),
                    ("slug".into(), "buy".into()),
                ],
                narrow: Narrow::default(),
            },
            RecordQuery::Find {
                conditions: vec![("body".into(), "make".into())],
                narrow: Narrow {
                    commands: true,
                    assertions: vec![["needs".into(), "@dairy".into(), "2".into(), "".into()]],
                    assignees: vec!["ana".into()],
                    logs: vec![("2026-11".into(), "".into())],
                },
            },
            RecordQuery::Pick {
                what: Pick::Records,
                text: "".into(),
            },
            RecordQuery::Pick {
                what: Pick::Records,
                text: "buy: milk".into(),
            },
            RecordQuery::Pick {
                what: Pick::Concepts,
                text: "needs".into(),
            },
            RecordQuery::Reference {
                text: "@milk".into(),
            },
        ];
        for q in all {
            assert_eq!(parse(&q.to_query()), Some(q.clone()), "{}", q.to_query());
        }
        assert_eq!(&*RecordQuery::Record { record: 7 }.to_query(), "record 7");
        assert_eq!(parse("record seven"), None);
        assert_eq!(
            parse(r#"{"source":"record"}"#),
            None,
            "a Protein is not a Record query"
        );
        assert_eq!(
            parse("notices"),
            None,
            "a board query is not a Record query"
        );
    }
}
