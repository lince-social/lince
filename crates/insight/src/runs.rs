use serde_json::{Value as J, json};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceCommand {
    Preview {
        uri: Arc<str>,
        selected: Vec<String>,
        bindings: BTreeMap<String, String>,
        refresh: bool,
    },
    Import {
        uri: Arc<str>,
        selected: Vec<String>,
        bindings: BTreeMap<String, String>,
        revision: Arc<str>,
        update: bool,
    },
    Export {
        uri: Arc<str>,
        selected: Vec<String>,
        destination: Arc<str>,
        media: bool,
    },
    Audit { uri: Arc<str> },
    Extract {
        uri: Arc<str>,
        destination: Arc<str>,
    },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsightRun {
    OpenSource { address: Arc<str> },
    RecordState,
    Preview { resource: Arc<str> },
    Source(SourceCommand),
    KeepOffline { representation: Option<u32> },
    KeepInterval {
        start_ms: u64,
        end_ms: u64,
        representation: Option<u32>,
    },
    RegisterCopy { path: Arc<str> },
}

impl InsightRun {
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

#[derive(Clone, Debug, PartialEq)]
pub struct ResourcePreview(pub Arc<[u8]>);

#[derive(Clone, Debug, PartialEq)]
pub struct RecordState(pub serde_json::Value);

#[derive(Clone, Debug, PartialEq)]
pub struct RemotePreview {
    pub label: Arc<str>,
    pub picture: Option<Arc<[u8]>>,
}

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
