mod window;

use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{
    karma::{CanonicalHash, KarmaBoundaryError, TypedUid, canonical_hash},
    schedule::TimeRange,
    simulation::{Cause, Quantity, RuleOccurrence},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionIdentity(CanonicalHash);

impl ExecutionIdentity {
    pub fn parse(value: impl Into<String>) -> Result<Self, KarmaBoundaryError> {
        CanonicalHash::parse(value).map(Self)
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

pub const MAX_SPANS: usize = 50_000;
pub const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_STEPS: u64 = 100_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RollingWindow {
    pub past_days: u16,
    pub future_days: u16,
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub from_ms: i64,
    pub until_ms: i64,
    pub timezone: String,
}

#[derive(Debug, Clone, Copy)]
pub struct Dates(Tz);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub window: Window,
    pub actor: Option<String>,
}

impl Context {
    pub fn key(&self, identity: &ExecutionIdentity) -> Result<CanonicalHash, KarmaBoundaryError> {
        canonical_hash(
            "lince.projection.v1",
            &(&self.actor, identity.as_str(), chrono_tz::IANA_TZDB_VERSION),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub id: String,
    pub record: TypedUid,
    pub from_ms: i64,
    pub until_ms: i64,
    pub quantity: Quantity,
    pub cause: Cause,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scheduled {
    pub id: String,
    pub record: TypedUid,
    pub time: TimeRange,
    pub quantity: Quantity,
    pub cause: Cause,
    pub head: String,
    pub slug: Option<String>,
    pub record_kind: String,
    pub preview: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceLink {
    pub record: TypedUid,
    pub occurrence: RuleOccurrence,
    pub consequence: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Incomplete {
    Budget {},
    ExternalEffects {},
    RuleFailure {},
    UnavailableRuntime {},
    PastWindow {},
    UnsupportedFilter {},
    UnsupportedUnit {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Status {
    Updating {},
    Ready { base_ms: i64, expires_ms: i64 },
    Incomplete { base_ms: i64, reason: Incomplete },
}
