//! The runs the Record components start (Content's C-122) and what they answer with: the contract with
//! the Program's adapter, typed, with one source of truth. A component starts one with
//! `World::run(owner, None, &run.spec())`; the adapter reads it back with [`RecordsRun::parse`]
//! and carries it out (`crates/interface/src/adapter/records.rs`); the component reads its progress and its
//! reply as the types here (`Reply::get`). Every spec is one JSON object under the key
//! `"records-run"`, so it never collides with another crate's runs.

use lince_content::bus::RecordId;
use serde_json::{Value as J, json};
use std::sync::Arc;

/// A run of the Record components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordsRun {
    /// A Protein Castle's live results (PC39–PC49): `query` is the draft as the backend takes it
    /// (`query::compile`). The backend checks it, resolves the meanings it names into exact
    /// Concept identities and reports the resolved query ([`ProteinRows`] with `loaded` false);
    /// then its result, and a new one whenever the Cell's data changes it, each as the run's
    /// partial result, until the run is stopped. A refusal or a failed read ends the run with
    /// the backend's reason.
    Protein { query: Arc<str> },
    /// The inputs of an Area's relation colour rules (RL11–RL13): `query` is the Area's Protein
    /// with each Record's links, quantity, unit and relation context asked for
    /// (`rules::colour_query`). Its result, and a new one whenever the Cell's data changes it, is
    /// the run's partial result ([`RelationRows`]), until the run is stopped.
    Relation { query: Arc<str> },
}

impl RecordsRun {
    /// The spec a `Request::Run` carries.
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

    /// The Record components' run a spec names, if it is one.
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

/// What a Protein run reports, shared with the component by reference: the query it runs, with its
/// meanings resolved, and — once `loaded` — its result as the backend's rows, with the columns
/// found in them (every property name of any row, by name, at most `query::COLUMNS`; PC54). An
/// aggregated query's rows are its groups (PC57).
#[derive(Clone, Debug, PartialEq)]
pub struct ProteinRows {
    pub query: Arc<str>,
    pub loaded: bool,
    pub columns: Vec<Arc<str>>,
    pub rows: Arc<Vec<J>>,
}

/// What a relation run reports: the backend's rows (each with its `uid`, `quantity`, `unit`,
/// `links` and `relation_context`) and the Record id of each row's uid, which is what Content
/// keys a member's card by.
#[derive(Clone, Debug, PartialEq)]
pub struct RelationRows {
    pub rows: Arc<Vec<J>>,
    pub ids: Arc<Vec<(Arc<str>, RecordId)>>,
}

/// What saving a Protein answers with (`actions::RecordAction::SaveProtein`, PC68–PC69): the
/// query as stored, its concept names resolved; the saved Protein's Record; the backend's
/// warnings.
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
