//! A Simulation Castle keeps its draft and selections. Only pressing a run control starts work.
mod controls;
mod editing;
mod records;
mod sections;
pub use controls::Castle;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

pub const PREFIX: &str = "spaces.simulation ";
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Folder {
    #[default]
    Private,
    Grant(String),
    WithinOutput(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct Draft {
    pub scenario: String,
    pub current_database: bool,
    pub selected_cell: String,
    pub source: Folder,
    pub output: Folder,
    pub run: Option<Folder>,
    pub count: String,
    pub through: String,
    pub record: String,
    pub set_name: String,
    pub saved_set: Option<Value>,
    pub assumptions: Vec<Value>,
}
impl Default for Draft {
    fn default() -> Self {
        Self {
            scenario: String::new(),
            current_database: false,
            selected_cell: "a".into(),
            source: Folder::Private,
            output: Folder::Private,
            run: None,
            count: "1".into(),
            through: "2030-01-03".into(),
            record: String::new(),
            set_name: "My checks".into(),
            saved_set: None,
            assumptions: vec![],
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
pub enum Operation {
    Run,
    Pause,
    Step,
    Through,
    Stop,
    Replay,
    Inspect,
    InspectOther,
    Reduce,
    Search,
    SearchSelected,
    Cases,
    Compare,
    Capture,
    Recapture,
    SaveChecks,
    LoadChecks,
    ListChecks,
    Validate,
    SaveCase,
    Lingua,
}
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Start {
        draft: Draft,
        operation: Operation,
    },
    Observe {
        records: Vec<(String, i64)>,
    },
    Control {
        id: u64,
        operation: Operation,
        through: String,
    },
}
#[derive(Clone, Default)]
pub struct Answer {
    pub status: String,
    pub evidence: String,
    pub pages: Option<std::sync::Arc<dyn Pages>>,
    pub selected_run: Option<Folder>,
    pub sources: Option<Folder>,
    pub scenario: Option<String>,
    pub saved_set: Option<Value>,
    pub completed_scenario: Option<Arc<str>>,
    pub coverage: Vec<Value>,
    pub result: Option<Value>,
    pub steps: u64,
    pub paused: bool,
    pub single_steps: u64,
    pub stopped: bool,
}

pub trait Pages: Send + Sync {
    fn page(&self, section: Evidence, index: usize) -> (usize, String);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    Result,
    Cycles,
    Timeline,
    Events,
    Findings,
    Scenario,
    Records,
}

#[derive(Clone, Copy)]
pub struct Types {
    pub preset: fn(usize) -> Draft,
    pub validate: fn(&Value) -> Result<(), String>,
    pub amount_text: fn(&Value) -> Option<String>,
    pub decimal: fn(&str) -> Result<Value, String>,
    pub instant: fn(&str) -> Result<i64, String>,
    pub uid: fn(&str) -> String,
    pub share: fn(&Value) -> Result<String, String>,
}
