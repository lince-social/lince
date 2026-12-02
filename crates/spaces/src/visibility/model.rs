use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Data {
    #[default]
    Record,
    Place,
    LiveLocation,
}

impl Data {
    pub const ALL: [(Self, &'static str); 3] = [
        (Self::Record, "Record data"),
        (Self::Place, "Saved place"),
        (Self::LiveLocation, "Live location"),
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Place => "place",
            Self::LiveLocation => "live_location",
        }
    }
}

#[derive(Default, Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Target {
    pub record_uid: String,
    pub data: Data,
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
pub struct Policy {
    pub include: Vec<Condition>,
    pub exclude: Vec<Condition>,
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
pub struct Condition {
    pub organs: Vec<String>,
    pub persons: Vec<String>,
    pub lower: Option<Bound>,
    pub upper: Option<Bound>,
    pub radius_metres: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Bound {
    pub value: u32,
    pub inclusive: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Choice {
    pub uid: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Organ {
    pub uid: String,
    pub label: String,
    pub blocked: bool,
    pub proximity: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Saved {
    pub revision: u64,
    pub policy: Policy,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Context {
    pub record_uid: String,
    pub data: Data,
    pub records: Vec<Choice>,
    pub organs: Vec<Organ>,
    pub persons: Vec<Choice>,
    pub saved: Option<Saved>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Context {
        record_uid: String,
        data: Data,
    },
    Save {
        record_uid: String,
        data: Data,
        policy: Policy,
        expected_revision: u64,
    },
}

pub const PREFIX: &str = "spaces.visibility ";
/// Evaluate a draft with the same visibility rules the Cell uses for saving.
pub type Preview = fn(&Context, &Policy) -> Result<Vec<String>, String>;
