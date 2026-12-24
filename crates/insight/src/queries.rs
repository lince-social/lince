use serde_json::{Value as J, json};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsightQuery {
    Information,
    Sync { pages: u32 },
}

pub const INFORMATION: &str = "information";
pub const SUMMARY: &str = "summary";
pub const QUEUE: &str = "queue";
pub const PENDING: &str = "pending";
pub const HISTORY: &str = "history";

pub const PAGE: u32 = 100;
pub const MAX_PAGES: u32 = 100;

impl InsightQuery {
    pub fn to_query(&self) -> Arc<str> {
        match self {
            InsightQuery::Information => "insight information".into(),
            InsightQuery::Sync { pages } => format!("insight sync pages {pages}").into(),
        }
    }
}

pub fn parse(q: &str) -> Option<InsightQuery> {
    if q == "insight information" {
        return Some(InsightQuery::Information);
    }
    let pages = q.strip_prefix("insight sync pages ")?.parse::<u32>().ok()?;
    Some(InsightQuery::Sync {
        pages: pages.clamp(1, MAX_PAGES),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Installed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Unstamped,
    UpToDate,
    Available,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub connected: bool,
    pub version: Arc<str>,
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
    pub new_version: Arc<str>,
    pub new_revision: Arc<str>,
    pub can_apply: bool,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub running: u64,
    pub outgoing: u64,
    pub incoming: u64,
    pub held: u64,
    pub seconds: u64,
    pub entries: u64,
    pub enabled: bool,
    pub history_error: Option<Arc<str>>,
    pub more_pending: bool,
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
