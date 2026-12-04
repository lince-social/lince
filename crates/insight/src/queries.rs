//! The queries these components subscribe to: the contract with the Program's adapter, typed, with one
//! source of truth (as lince-life's `queries`). A page subscribes with [`InsightQuery::to_query`];
//! the adapter (`crates/interface/src/adapter/insight.rs`) reads a subscription's query with [`parse`]
//! and answers it from the backend. Every row carries `insight_kind` and `insight_data` (JSON
//! text): the types below write and read that text, so both sides agree by construction.

use serde_json::{Value as J, json};
use std::sync::Arc;

/// A query of the Insight components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsightQuery {
    /// The running build and the state of updates (IF6–IF12): one row of kind [`INFORMATION`]
    /// holding an [`Info`]. It follows the Cell's information service.
    Information,
    /// This Cell's sync activity (IF26–IF35): one row of kind [`SUMMARY`] holding a
    /// [`SyncSummary`], then a row per queue ([`QUEUE`]), per pending item ([`PENDING`]) and per
    /// history entry, newest first ([`HISTORY`]), each holding a [`Line`]. `pages` pages of the
    /// backend's history (100 entries each) are read.
    Sync { pages: u32 },
}

pub const INFORMATION: &str = "information";
pub const SUMMARY: &str = "summary";
pub const QUEUE: &str = "queue";
pub const PENDING: &str = "pending";
pub const HISTORY: &str = "history";

/// The entries of one page of the backend's sync history.
pub const PAGE: u32 = 100;
/// The most pages one query reads.
pub const MAX_PAGES: u32 = 100;

impl InsightQuery {
    /// The query text a subscription carries.
    pub fn to_query(&self) -> Arc<str> {
        match self {
            InsightQuery::Information => "insight information".into(),
            InsightQuery::Sync { pages } => format!("insight sync pages {pages}").into(),
        }
    }
}

/// The Insight query a subscription's text names, if it is one.
pub fn parse(q: &str) -> Option<InsightQuery> {
    if q == "insight information" {
        return Some(InsightQuery::Information);
    }
    let pages = q.strip_prefix("insight sync pages ")?.parse::<u32>().ok()?;
    Some(InsightQuery::Sync {
        pages: pages.clamp(1, MAX_PAGES),
    })
}

/// What the update service is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// An update is installed: the next start runs it.
    Installed,
}

/// What the last check of this run found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    /// The running build has no commit stamp to compare.
    Unstamped,
    UpToDate,
    Available,
}

/// The running build and the state of updates, as the Cell's information service gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// The Cell has an information service; without one only the notice shows (IF5).
    pub connected: bool,
    pub version: Arc<str>,
    /// The commit; "unknown" for a build without a stamp.
    pub revision: Arc<str>,
    pub address: Option<Arc<str>>,
    pub directory: Arc<str>,
    pub executable: Arc<str>,
    pub last_updated: Option<Arc<str>>,
    pub last_checked: Option<Arc<str>>,
    pub automatic: bool,
    pub server: bool,
    pub checks_enabled: bool,
    pub phase: Phase,
    pub availability: Option<Availability>,
    /// The version and commit the last check found.
    pub new_version: Arc<str>,
    pub new_revision: Arc<str>,
    /// The update found can replace this build by itself.
    pub can_apply: bool,
    /// The note on installing: the last check's, else this build's own (IF10).
    pub note: Arc<str>,
    pub error: Option<Arc<str>>,
}

fn s(v: &J, key: &str) -> Arc<str> {
    Arc::from(v.get(key).and_then(J::as_str).unwrap_or_default())
}

fn opt(v: &J, key: &str) -> Option<Arc<str>> {
    v.get(key).and_then(J::as_str).map(Arc::from)
}

fn b(v: &J, key: &str) -> bool {
    v.get(key).and_then(J::as_bool).unwrap_or(false)
}

fn n(v: &J, key: &str) -> u64 {
    v.get(key).and_then(J::as_u64).unwrap_or(0)
}

impl Info {
    pub fn to_json(&self) -> J {
        json!({
            "connected": self.connected, "version": &*self.version, "revision": &*self.revision, "address": self.address.as_deref(),
            "directory": &*self.directory, "executable": &*self.executable, "last_updated": self.last_updated.as_deref(),
            "last_checked": self.last_checked.as_deref(), "automatic": self.automatic, "server": self.server,
            "checks_enabled": self.checks_enabled,
            "phase": match self.phase { Phase::Idle => "idle", Phase::Checking => "checking", Phase::Downloading => "downloading", Phase::Installed => "installed" },
            "availability": self.availability.map(|a| match a { Availability::Unstamped => "unstamped", Availability::UpToDate => "up-to-date", Availability::Available => "available" }),
            "new_version": &*self.new_version, "new_revision": &*self.new_revision, "can_apply": self.can_apply, "note": &*self.note,
            "error": self.error.as_deref(),
        })
    }

    pub fn from_json(v: &J) -> Info {
        Info {
            connected: b(v, "connected"),
            version: s(v, "version"),
            revision: s(v, "revision"),
            address: opt(v, "address"),
            directory: s(v, "directory"),
            executable: s(v, "executable"),
            last_updated: opt(v, "last_updated"),
            last_checked: opt(v, "last_checked"),
            automatic: b(v, "automatic"),
            server: b(v, "server"),
            checks_enabled: b(v, "checks_enabled"),
            phase: match v.get("phase").and_then(J::as_str) {
                Some("checking") => Phase::Checking,
                Some("downloading") => Phase::Downloading,
                Some("installed") => Phase::Installed,
                _ => Phase::Idle,
            },
            availability: match v.get("availability").and_then(J::as_str) {
                Some("unstamped") => Some(Availability::Unstamped),
                Some("up-to-date") => Some(Availability::UpToDate),
                Some("available") => Some(Availability::Available),
                _ => None,
            },
            new_version: s(v, "new_version"),
            new_revision: s(v, "new_revision"),
            can_apply: b(v, "can_apply"),
            note: s(v, "note"),
            error: opt(v, "error"),
        }
    }
}

/// The counts and the history policy of this Cell's sync.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub running: u64,
    /// Waiting to send, waiting to apply, needing attention.
    pub outgoing: u64,
    pub incoming: u64,
    pub held: u64,
    /// The history's age limit in seconds, its entry limit, and whether it is stored.
    pub seconds: u64,
    pub entries: u64,
    pub enabled: bool,
    pub history_error: Option<Arc<str>>,
    /// More pending items exist than are listed (IF34).
    pub more_pending: bool,
    /// The history may hold entries older than the ones read.
    pub more_history: bool,
}

impl SyncSummary {
    pub fn to_json(&self) -> J {
        json!({
            "running": self.running, "outgoing": self.outgoing, "incoming": self.incoming, "held": self.held, "seconds": self.seconds,
            "entries": self.entries, "enabled": self.enabled, "history_error": self.history_error.as_deref(),
            "more_pending": self.more_pending, "more_history": self.more_history,
        })
    }

    pub fn from_json(v: &J) -> SyncSummary {
        SyncSummary {
            running: n(v, "running"),
            outgoing: n(v, "outgoing"),
            incoming: n(v, "incoming"),
            held: n(v, "held"),
            seconds: n(v, "seconds"),
            entries: n(v, "entries"),
            enabled: b(v, "enabled"),
            history_error: opt(v, "history_error"),
            more_pending: b(v, "more_pending"),
            more_history: b(v, "more_history"),
        }
    }
}

/// One line of the sync section: a queue, a pending item or a history entry, as text the adapter
/// writes from the backend's own words (IF32, IF33, IF35), with a history entry's subjects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub text: Arc<str>,
    pub detail: Arc<str>,
}

impl Line {
    pub fn to_json(&self) -> J {
        json!({ "text": &*self.text, "detail": &*self.detail })
    }

    pub fn from_json(v: &J) -> Line {
        Line {
            text: s(v, "text"),
            detail: s(v, "detail"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_query_round_trips() {
        for q in [
            InsightQuery::Information,
            InsightQuery::Sync { pages: 1 },
            InsightQuery::Sync { pages: 7 },
        ] {
            assert_eq!(parse(&q.to_query()), Some(q.clone()), "{}", q.to_query());
        }
        assert_eq!(
            parse("insight sync pages 100000"),
            Some(InsightQuery::Sync { pages: MAX_PAGES })
        );
        assert_eq!(parse("karma rules"), None);
    }

    #[test]
    fn the_rows_data_round_trips() {
        let info = Info {
            connected: true,
            version: "0.7.0".into(),
            revision: "unknown".into(),
            address: Some("127.0.0.1:6174".into()),
            directory: "/data/lince".into(),
            executable: "/bin/lince".into(),
            last_updated: Some("2026-09-12T00:00:00Z".into()),
            last_checked: None,
            automatic: true,
            server: false,
            checks_enabled: true,
            phase: Phase::Downloading,
            availability: Some(Availability::Available),
            new_version: "0.7.1".into(),
            new_revision: "new".into(),
            can_apply: true,
            note: "This build can replace itself.".into(),
            error: Some("Check for a verified update first.".into()),
        };
        assert_eq!(Info::from_json(&info.to_json()), info);
        let sum = SyncSummary {
            running: 1,
            outgoing: 3,
            incoming: 2,
            held: 1,
            seconds: 604_800,
            entries: 1000,
            enabled: true,
            history_error: Some("Disk full".into()),
            more_pending: true,
            more_history: false,
        };
        assert_eq!(SyncSummary::from_json(&sum.to_json()), sum);
        let line = Line {
            text: "Incoming · Interface · Applied".into(),
            detail: "a, b".into(),
        };
        assert_eq!(Line::from_json(&line.to_json()), line);
    }
}
