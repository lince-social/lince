//! The long work these tools ask of the backend, typed: a tool starts [`InsightRun::spec`] with
//! `World::run`; the Program's adapter reads it with [`InsightRun::parse`], does the work and
//! answers with the reply the run names.

use std::sync::Arc;

/// A run of the Insight tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsightRun {
    /// Open the source `address` names (SV7): a path, a `file://` or `http(s)://` address, a
    /// `.lingua` document with an optional fragment, a folder, or a Record's id or name. Answered
    /// with a [`SourceAnswer`]; a refusal carries the backend's reason (SV19).
    OpenSource { address: Arc<str> },
}

impl InsightRun {
    /// The run as the text `World::run` carries.
    pub fn spec(&self) -> String {
        match self {
            InsightRun::OpenSource { address } => format!("insight open source: {address}"),
        }
    }

    /// The Insight run `spec` names, if it is one.
    pub fn parse(spec: &str) -> Option<InsightRun> {
        spec.strip_prefix("insight open source: ").map(|address| InsightRun::OpenSource { address: address.into() })
    }
}

/// The backend's answer to opening a source, as it gives it: `records` with `documents` (a Lingua
/// source or a text file), `files` (a folder), `entry` and `fragment` (the address it resolved),
/// or `local_record` (the uid of a Record of this Cell), `web` (a page) or `resource` (a media
/// file) when the reference is not a source to browse.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceAnswer(pub serde_json::Value);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_round_trips() {
        let run = InsightRun::OpenSource { address: "file:///trails/Lince.lingua#intro: a".into() };
        assert_eq!(InsightRun::parse(&run.spec()), Some(run));
        assert_eq!(InsightRun::parse("life ask"), None);
    }
}
