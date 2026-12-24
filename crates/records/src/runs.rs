use lince_content::bus::RecordId;
use serde_json::{Value as J, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordsRun {
    Protein { query: Arc<str> },
    Relation { query: Arc<str> },
}

impl RecordsRun {
    pub fn spec(&self) -> String {
        match self {
            RecordsRun::Protein { query } => {
                json!({ "records-run": { "protein": { "query": &**query } } }).to_string()
            }
            RecordsRun::Relation { query } => {
                json!({ "records-run": { "relation": { "query": &**query } } }).to_string()
            }
        }
    }

    pub fn parse(spec: &str) -> Option<RecordsRun> {
        let v: J = serde_json::from_str(spec).ok()?;
        let body = v.get("records-run")?.as_object()?;
        let (verb, args) = body.iter().next()?;
        match verb.as_str() {
            "protein" => Some(RecordsRun::Protein {
                query: Arc::from(args.get("query")?.as_str()?),
            }),
            "relation" => Some(RecordsRun::Relation {
                query: Arc::from(args.get("query")?.as_str()?),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProteinRows {
    pub query: Arc<str>,
    pub loaded: bool,
    pub columns: Vec<Arc<str>>,
    pub rows: Arc<Vec<J>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RelationRows {
    pub rows: Arc<Vec<J>>,
    pub ids: Arc<Vec<(Arc<str>, RecordId)>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProteinSaved {
    pub query: Arc<str>,
    pub record: Option<RecordId>,
    pub warnings: Vec<Arc<str>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_round_trips() {
        let run = RecordsRun::Protein {
            query: r#"{"source":"record","where":[{"kind_eq":"plain \"x\""}]}"#.into(),
        };
        assert_eq!(RecordsRun::parse(&run.spec()), Some(run));
        assert_eq!(
            RecordsRun::parse(r#"{"life-run":{"reading":{}}}"#),
            None,
            "another crate's run"
        );
        assert_eq!(RecordsRun::parse("not json"), None);
    }
}
