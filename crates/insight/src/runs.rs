//! The long work these components ask of the backend, typed: a component starts [`InsightRun::spec`] with
//! `World::run`; the Program's adapter reads it with [`InsightRun::parse`], does the work and
//! answers with the reply the run names.

use serde_json::{Value as J, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What the Sync Castle's "Sources" section asks of the backend (SV37–SV55), typed: the adapter
/// builds the backend's own command from it, so no backend JSON passes through a component. Every one
/// is answered with a [`SourceAnswer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceCommand {
    /// What importing `uri` would create or reuse at its current revision (SV37), with the chosen
    /// optional parts and input values; `refresh`: fetch the source afresh (SV47).
    Preview {
        uri: Arc<str>,
        selected: Vec<String>,
        bindings: BTreeMap<String, String>,
        refresh: bool,
    },
    /// Write what was previewed at `revision` (SV49, SV50); `update`: accept the source's updates.
    Import {
        uri: Arc<str>,
        selected: Vec<String>,
        bindings: BTreeMap<String, String>,
        revision: Arc<str>,
        update: bool,
    },
    /// Write the source, with its selection, into the folder `destination` (SV55); `media`: with
    /// its media files.
    Export {
        uri: Arc<str>,
        selected: Vec<String>,
        destination: Arc<str>,
        media: bool,
    },
    /// Check the links of the folder `uri` (SV53).
    Audit { uri: Arc<str> },
    /// Unpack the archive `uri` into the folder `destination` (SV54).
    Extract {
        uri: Arc<str>,
        destination: Arc<str>,
    },
    /// Create the rules the reviewed source bound by Record `record` declares (SV51).
    Activate { record: Arc<str> },
}

impl SourceCommand {
    fn json(&self) -> J {
        match self {
            SourceCommand::Preview {
                uri,
                selected,
                bindings,
                refresh,
            } => {
                json!({ "do": "preview", "uri": &**uri, "selected": selected, "bindings": bindings, "refresh": refresh })
            }
            SourceCommand::Import {
                uri,
                selected,
                bindings,
                revision,
                update,
            } => {
                json!({ "do": "import", "uri": &**uri, "selected": selected, "bindings": bindings, "revision": &**revision, "update": update })
            }
            SourceCommand::Export {
                uri,
                selected,
                destination,
                media,
            } => {
                json!({ "do": "export", "uri": &**uri, "selected": selected, "destination": &**destination, "media": media })
            }
            SourceCommand::Audit { uri } => json!({ "do": "audit", "uri": &**uri }),
            SourceCommand::Extract { uri, destination } => {
                json!({ "do": "extract", "uri": &**uri, "destination": &**destination })
            }
            SourceCommand::Activate { record } => json!({ "do": "activate", "record": &**record }),
        }
    }

    fn from_json(v: &J) -> Option<SourceCommand> {
        let text = |key: &str| v[key].as_str().map(Arc::<str>::from);
        let selected = || {
            v["selected"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let bindings = || {
            v["bindings"]
                .as_object()
                .map(|o| {
                    o.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                        .collect::<BTreeMap<_, _>>()
                })
                .unwrap_or_default()
        };
        Some(match v["do"].as_str()? {
            "preview" => SourceCommand::Preview {
                uri: text("uri")?,
                selected: selected(),
                bindings: bindings(),
                refresh: v["refresh"] == true,
            },
            "import" => SourceCommand::Import {
                uri: text("uri")?,
                selected: selected(),
                bindings: bindings(),
                revision: text("revision")?,
                update: v["update"] == true,
            },
            "export" => SourceCommand::Export {
                uri: text("uri")?,
                selected: selected(),
                destination: text("destination")?,
                media: v["media"] == true,
            },
            "audit" => SourceCommand::Audit { uri: text("uri")? },
            "extract" => SourceCommand::Extract {
                uri: text("uri")?,
                destination: text("destination")?,
            },
            "activate" => SourceCommand::Activate {
                record: text("record")?,
            },
            _ => return None,
        })
    }
}

/// A run of the Insight components.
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
    /// One of the Sources section's commands (SV37–SV55). Answered with a [`SourceAnswer`]; a
    /// refusal carries the backend's reason (SV49, SV51, SV53–SV55).
    Source(SourceCommand),
    /// Keep the media reference of the Record the run is started on offline (SV67): the whole
    /// file, or its alternative `representation` (the place in the resource's list). Answered
    /// with nothing: the card asks for the Record's state again. So are the two below.
    KeepOffline { representation: Option<u32> },
    /// Keep an interval of the Record's video (SV69), in milliseconds.
    KeepInterval {
        start_ms: u64,
        end_ms: u64,
        representation: Option<u32>,
    },
    /// Register the local file `path`, as typed, as the Record's copy (SV67).
    RegisterCopy { path: Arc<str> },
}

impl InsightRun {
    /// The run as the text `World::run` carries.
    pub fn spec(&self) -> String {
        match self {
            InsightRun::OpenSource { address } => format!("insight open source: {address}"),
            InsightRun::RecordState => RECORD_STATE.to_string(),
            InsightRun::Preview { resource } => format!("{PREVIEW}{resource}"),
            InsightRun::Source(command) => format!("{SOURCE}{}", command.json()),
            InsightRun::KeepOffline { representation } => format!(
                "{KEEP}{}",
                json!({ "do": "offline", "representation": representation })
            ),
            InsightRun::KeepInterval {
                start_ms,
                end_ms,
                representation,
            } => format!(
                "{KEEP}{}",
                json!({ "do": "interval", "start_ms": start_ms, "end_ms": end_ms, "representation": representation })
            ),
            InsightRun::RegisterCopy { path } => {
                format!("{KEEP}{}", json!({ "do": "register", "path": &**path }))
            }
        }
    }

    /// The Insight run `spec` names, if it is one.
    pub fn parse(spec: &str) -> Option<InsightRun> {
        if spec == RECORD_STATE {
            return Some(InsightRun::RecordState);
        }
        if let Some(resource) = spec.strip_prefix(PREVIEW) {
            return Some(InsightRun::Preview {
                resource: resource.into(),
            });
        }
        if let Some(command) = spec.strip_prefix(SOURCE) {
            return SourceCommand::from_json(&serde_json::from_str::<J>(command).ok()?)
                .map(InsightRun::Source);
        }
        if let Some(keep) = spec.strip_prefix(KEEP) {
            let v: J = serde_json::from_str(keep).ok()?;
            let representation = v["representation"]
                .as_u64()
                .and_then(|i| u32::try_from(i).ok());
            return Some(match v["do"].as_str()? {
                "offline" => InsightRun::KeepOffline { representation },
                "interval" => InsightRun::KeepInterval {
                    start_ms: v["start_ms"].as_u64()?,
                    end_ms: v["end_ms"].as_u64()?,
                    representation,
                },
                "register" => InsightRun::RegisterCopy {
                    path: v["path"].as_str()?.into(),
                },
                _ => return None,
            });
        }
        spec.strip_prefix("insight open source: ")
            .map(|address| InsightRun::OpenSource {
                address: address.into(),
            })
    }
}

const RECORD_STATE: &str = "insight record state";
const PREVIEW: &str = "insight preview: ";
const SOURCE: &str = "insight source: ";
const KEEP: &str = "insight keep: ";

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
/// file) when the reference is not a source to browse. A [`SourceCommand`]'s answer is the
/// backend's too: a preview (`ready`, `revision`, `records`, `conflicts`, `parameters`,
/// `bindings`, `actors`, `options`, `rules`, `vocabulary`, `binding`, `binding_ready`, `root`), an
/// import (`root`, `binding`, `preview`), an export or extraction (`entry`, `extracted`), an audit
/// (`audit`) or an activation (`rules`, `binding`).
#[derive(Clone, Debug, PartialEq)]
pub struct SourceAnswer(pub serde_json::Value);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_round_trips() {
        let run = InsightRun::OpenSource {
            address: "file:///trails/Lince.lingua#intro: a".into(),
        };
        assert_eq!(InsightRun::parse(&run.spec()), Some(run));
        assert_eq!(
            InsightRun::parse(&InsightRun::RecordState.spec()),
            Some(InsightRun::RecordState)
        );
        assert_eq!(InsightRun::parse("life ask"), None);
    }

    #[test]
    fn a_source_command_round_trips() {
        let bindings: BTreeMap<String, String> = [("who".to_string(), "r_1".to_string())].into();
        for command in [
            SourceCommand::Preview {
                uri: "file:///a.lingua".into(),
                selected: vec!["file:///b.lingua".into()],
                bindings: bindings.clone(),
                refresh: true,
            },
            SourceCommand::Import {
                uri: "file:///a.lingua".into(),
                selected: Vec::new(),
                bindings,
                revision: "rev".into(),
                update: true,
            },
            SourceCommand::Export {
                uri: "file:///a.lingua".into(),
                selected: Vec::new(),
                destination: "/tmp/out".into(),
                media: true,
            },
            SourceCommand::Audit {
                uri: "file:///trails".into(),
            },
            SourceCommand::Extract {
                uri: "file:///a.zip".into(),
                destination: "/tmp/out".into(),
            },
            SourceCommand::Activate {
                record: "r_9".into(),
            },
        ] {
            let run = InsightRun::Source(command);
            assert_eq!(InsightRun::parse(&run.spec()), Some(run));
        }
        assert_eq!(InsightRun::parse(r#"insight source: {"do":"erase"}"#), None);
        for run in [
            InsightRun::KeepOffline {
                representation: None,
            },
            InsightRun::KeepOffline {
                representation: Some(2),
            },
            InsightRun::KeepInterval {
                start_ms: 1_500,
                end_ms: 9_000,
                representation: Some(0),
            },
            InsightRun::RegisterCopy {
                path: "/home/me/talk: part 1.mp4".into(),
            },
        ] {
            assert_eq!(InsightRun::parse(&run.spec()), Some(run));
        }
    }
}
