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
    /// The source state of the Record the run is started on (`World::run`'s `record`; SV65):
    /// answered with a [`RecordState`].
    RecordState,
    /// The preview of a media reference (the old `resource_preview`): `resource` is the backend's
    /// resource as JSON text. One of the Program's previews (a few at a time). Answered with a
    /// [`ResourcePreview`]; a refusal carries why the source could not be previewed.
    Preview { resource: Arc<str> },
}

impl InsightRun {
    /// The run as the text `World::run` carries.
    pub fn spec(&self) -> String {
        match self {
            InsightRun::OpenSource { address } => format!("insight open source: {address}"),
            InsightRun::RecordState => RECORD_STATE.to_string(),
            InsightRun::Preview { resource } => format!("{PREVIEW}{resource}"),
        }
    }

    /// The Insight run `spec` names, if it is one.
    pub fn parse(spec: &str) -> Option<InsightRun> {
        if spec == RECORD_STATE {
            return Some(InsightRun::RecordState);
        }
        if let Some(resource) = spec.strip_prefix(PREVIEW) {
            return Some(InsightRun::Preview { resource: resource.into() });
        }
        spec.strip_prefix("insight open source: ").map(|address| InsightRun::OpenSource { address: address.into() })
    }
}

const RECORD_STATE: &str = "insight record state";
const PREVIEW: &str = "insight preview: ";

/// A source's preview: a picture as encoded bytes (a PNG, or the image's own file), for
/// `World::image_from_bytes`.
#[derive(Clone, Debug, PartialEq)]
pub struct ResourcePreview(pub Arc<[u8]>);

/// A Record's source state (SV65–SV71), as the adapter gives it: `record` (its uid), `resource`
/// (its media reference as the backend holds it, or null), `related` (each `{"uri","predicate",
/// "direction"}` for an address or `{"uid","title","quantity","predicate","direction"}` for a
/// Record, `direction` being `"out"` or `"in"`), and the controls the Record declares that a card
/// may offer: `quantities` (each `{"label","index"}`) and `actions` (each `{"label","index"}`;
/// only assertions, retractions and exact quantities, at most 32), `index` being the control's
/// place in the Record's own list, which [`crate::actions::InsightAction::RecordControl`] names.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordState(pub serde_json::Value);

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
        assert_eq!(InsightRun::parse(&InsightRun::RecordState.spec()), Some(InsightRun::RecordState));
        assert_eq!(InsightRun::parse("life ask"), None);
    }
}
