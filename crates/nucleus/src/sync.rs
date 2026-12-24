use std::path::Path;

use serde::{Deserialize, Serialize};

const SECONDS_PER_DAY: u64 = 86_400;
const MIN_RETENTION_SECONDS: u64 = 60;
const MAX_RETENTION_SECONDS: u64 = 90 * SECONDS_PER_DAY;
const MAX_HISTORY_ENTRIES: u32 = 10_000;
const MAX_FILE_ORIGIN_BYTES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSync {
    pub workspace_uid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Records { root: Option<String> },
    Query { subscription: String },
    Workspace(WorkspaceSync),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Destination {
    Plugin { provider: String, binding: String },
    Directory { organ: String, path: String },
    Organ { uid: String },
    Interface { connection: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub incremental: bool,
    pub durable_queue: bool,
    pub review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub content: Content,
    pub destination: Destination,
    pub capabilities: Capabilities,
}

impl Capabilities {
    const QUEUED_REVIEW: Self = Self {
        incremental: true,
        durable_queue: true,
        review: true,
    };
}

impl Instance {
    pub fn plugin(provider: &str, binding: &str) -> Self {
        Self {
            content: Content::Records { root: None },
            destination: Destination::Plugin {
                provider: provider.into(),
                binding: binding.into(),
            },
            capabilities: Capabilities::QUEUED_REVIEW,
        }
    }

    pub fn peer(organ: &str, root: Option<&str>) -> Self {
        Self {
            content: Content::Records {
                root: root.map(str::to_owned),
            },
            destination: Destination::Organ { uid: organ.into() },
            capabilities: Capabilities::QUEUED_REVIEW,
        }
    }

    pub fn files(organ: &str, path: &Path) -> Self {
        Self {
            content: Content::Records { root: None },
            destination: Destination::Directory {
                organ: organ.into(),
                path: path.display().to_string(),
            },
            capabilities: Capabilities {
                incremental: false,
                durable_queue: false,
                review: true,
            },
        }
    }

    pub fn interface(connection: &str, subscription: &str) -> Self {
        Self {
            content: Content::Query {
                subscription: subscription.into(),
            },
            destination: Destination::Interface {
                connection: connection.into(),
            },
            capabilities: Capabilities {
                incremental: false,
                durable_queue: false,
                review: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Incoming,
    Outgoing,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Update {
    Full,
    Incremental,
    Reconcile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub instance: Instance,
    pub direction: Direction,
    pub update: Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Applied,
    Delivered,
    Refreshed,
    Pending,
    Conflict,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub outcome: Outcome,
    pub count: u64,
    pub subjects: Vec<String>,
    pub message: Option<String>,
}

impl Summary {
    pub fn new(outcome: Outcome, count: usize) -> Self {
        #[expect(
            clippy::as_conversions,
            reason = "supported pointer widths fit in the persisted u64 count"
        )]
        let count = count as u64;
        Self {
            outcome,
            count,
            subjects: Vec::new(),
            message: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub seq: i64,
    pub at: i64,
    pub activity: Activity,
    pub summary: Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    pub enabled: bool,
    pub seconds: u64,
    pub max_entries: u32,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            enabled: false,
            seconds: 7 * SECONDS_PER_DAY,
            max_entries: 1_000,
        }
    }
}

impl Retention {
    pub fn valid(self) -> bool {
        (MIN_RETENTION_SECONDS..=MAX_RETENTION_SECONDS).contains(&self.seconds)
            && (1..=MAX_HISTORY_ENTRIES).contains(&self.max_entries)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub id: String,
    pub instance: Instance,
    pub direction: Direction,
    pub outcome: Outcome,
    pub subject: Option<String>,
    pub field: Option<String>,
    pub attempts: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    pub active: Vec<Activity>,
    pub queues: Vec<Queue>,
    pub history: Vec<Change>,
    pub pending: Vec<Pending>,
    pub outgoing: u64,
    pub incoming: u64,
    pub held: u64,
    pub retention: Retention,
    pub history_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    pub instance: Instance,
    pub incoming: u64,
    pub outgoing: u64,
}

pub const PERSONAL_FILE_ORIGIN: &str = "personal";

pub fn valid_file_origin(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= MAX_FILE_ORIGIN_BYTES
        && bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::{MAX_FILE_ORIGIN_BYTES, PERSONAL_FILE_ORIGIN, valid_file_origin};

    #[test]
    fn file_origins_preserve_ascii_syntax_and_the_byte_limit() {
        assert!(valid_file_origin(PERSONAL_FILE_ORIGIN));
        assert!(valid_file_origin("folder-42"));
        assert!(valid_file_origin(&"a".repeat(MAX_FILE_ORIGIN_BYTES)));
        for origin in ["", "Folder", "2folders", "-folder", "a_b", "équipe"] {
            assert!(!valid_file_origin(origin));
        }
        assert!(!valid_file_origin(&"a".repeat(MAX_FILE_ORIGIN_BYTES + 1)));
    }
}
