use crate::jobs::{JobKind, KINDS};
use crate::objects::ObjectRef;

use super::Session;

const TOOLS: [(&str, &[JobKind]); 5] = [
    ("kicad-cli", &[JobKind::KicadErc, JobKind::KicadNetlist]),
    ("cargo", &[JobKind::CargoBuild]),
    ("rustc", &[JobKind::CargoBuild]),
    ("iverilog", &[JobKind::IcarusSimulate]),
    ("yosys", &[JobKind::Synthesize]),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Repeat {
    Repeated { result: ObjectRef, job: &'static str },
    NeedsInput { input: String },
    NeedsTool { missing: Vec<String> },
    UnknownTool,
    NotRepeated { job: &'static str },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reproduction {
    pub path: String,
    pub producer: String,
    pub outcome: Repeat,
    pub binaries: Vec<String>,
    pub archived: String,
}

impl Reproduction {
    pub fn from_source(&self) -> Result<(), String> {
        if !matches!(self.outcome, Repeat::Repeated { .. }) {
            return Err("no rebuild has been shown here from its disclosed inputs".to_owned());
        }
        if !self.binaries.is_empty() {
            return Err(format!("it relies on the binary {}", self.binaries.join(", ")));
        }
        Ok(())
    }

    pub fn line(&self) -> String {
        let outcome = match &self.outcome {
            Repeat::Repeated { job, .. } => {
                format!("repeated from its disclosed inputs by {job}")
            }
            Repeat::NeedsInput { input } => format!("needs {input}, which this copy lacks"),
            Repeat::NeedsTool { missing } => {
                format!("needs an unavailable tool: {}", missing.join("; "))
            }
            Repeat::UnknownTool => format!("no job here runs {}", self.producer),
            Repeat::NotRepeated { job } => format!("{job} is here; not repeated yet"),
        };
        let binaries = if self.binaries.is_empty() {
            String::new()
        } else {
            format!(" · depends on the binary {}", self.binaries.join(", "))
        };
        let source = match self.from_source() {
            Ok(()) => "reproducible from source".to_owned(),
            Err(why) => format!("not called reproducible from source: {why}"),
        };
        format!(
            "{} ({}): {outcome}{binaries} · {source} · archived {} kept, examinable",
            self.path,
            self.producer,
            &self.archived[..self.archived.len().min(12)]
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Purchased {
    pub library: String,
    pub key: String,
    pub revision: String,
    pub opaque: Option<String>,
}

impl Purchased {
    pub fn line(&self) -> String {
        let what = match &self.opaque {
            Some(why) => format!("purchased and opaque: {why}"),
            None => "purchased; its simulation model is kept".to_owned(),
        };
        format!("{}:{} at {}: {what}", self.library, self.key, self.revision)
    }
}

pub fn jobs_for(producer: &str) -> Vec<JobKind> {
    let words: Vec<String> = producer
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    let mut found: Vec<JobKind> = KINDS
        .into_iter()
        .filter(|kind| {
            let name = kind.id().trim_start_matches("job.");
            words.iter().any(|word| word.starts_with(name))
        })
        .collect();
    for (tool, kinds) in TOOLS {
        if words.iter().any(|word| word.starts_with(tool)) {
            found.extend(kinds.iter().copied());
        }
    }
    found.sort_by_key(|kind| kind.id());
    found.dedup();
    found
}

impl Session {
    pub fn purchased_parts(&self) -> Vec<Purchased> {
        let mut found: std::collections::BTreeMap<(String, String), Purchased> =
            std::collections::BTreeMap::new();
        for (path, staged) in &self.staged {
            let Ok(at) = crate::parts::place(path) else {
                continue;
            };
            if !matches!(at.member, crate::parts::Member::Closure | crate::parts::Member::Fork) {
                continue;
            }
            let slot = (at.library.to_owned(), at.key.to_owned());
            if at.member == crate::parts::Member::Closure && found.contains_key(&slot) {
                continue;
            }
            let (revision, opaque) = match crate::parts::pinned(path, &staged.bytes) {
                Err(why) => (
                    "an unreadable revision".to_owned(),
                    Some(format!("its kept state does not read: {why}")),
                ),
                Ok(package) => {
                    let modelled = package
                        .files
                        .iter()
                        .any(|f| f.kind == lince_ecad::catalogue::ArtifactKind::Simulation);
                    let opaque = if !package.withheld.is_empty() {
                        Some(format!("the supplier withheld {}", package.withheld.join(", ")))
                    } else if !modelled {
                        Some(
                            "no simulation model is packed, so its behaviour is the supplier's"
                                .to_owned(),
                        )
                    } else {
                        None
                    };
                    (package.catalogue_revision, opaque)
                }
            };
            found.insert(
                slot,
                Purchased {
                    library: at.library.to_owned(),
                    key: at.key.to_owned(),
                    revision,
                    opaque,
                },
            );
        }
        found.into_values().collect()
    }

    pub fn reproduction(&self) -> Vec<Reproduction> {
        let inventory = self
            .first_under("requirements/", "dependencies.json")
            .and_then(|path| self.staged.get(&path))
            .and_then(|staged| lince_ailuros_package::Inventory::from_json(&staged.bytes).ok())
            .map(|inventory| inventory.items)
            .unwrap_or_default();
        let binary = |item: &lince_ailuros_package::dependencies::Item| {
            matches!(
                item.source.trim().to_ascii_lowercase().as_str(),
                "unavailable" | "none" | ""
            ) || item.kind.to_ascii_lowercase().contains("binary")
        };
        let mut rows = Vec::new();
        let stale = self.stale_derivations();
        for (path, staged) in &self.staged {
            let Some(producer) = &staged.producer else {
                continue;
            };
            if staged.role != lince_ailuros_package::manifest::Role::Derived {
                continue;
            }
            let lowered = producer.to_ascii_lowercase();
            let first = lowered.split_whitespace().next().unwrap_or_default();
            let mut binaries: Vec<String> = inventory
                .iter()
                .filter(|item| {
                    first == item.revision.to_ascii_lowercase()
                        || first.starts_with(&item.id.to_ascii_lowercase())
                })
                .chain(staged.inputs.iter().filter_map(|input| {
                    let digest = &self.staged.get(input)?.digest;
                    inventory.iter().find(|item| item.sha256.as_ref() == Some(digest))
                }))
                .filter(|item| binary(*item))
                .map(|item| item.id.clone())
                .collect();
            binaries.sort();
            binaries.dedup();
            let jobs = jobs_for(producer);
            let repeated = self.evidence.iter().find(|(result, evidence)| {
                !stale.contains_key(path) && jobs.contains(&evidence.kind)
                    && self.ledger.current(&evidence.target) == Some(*result)
                    && self.work_of(&evidence.target).state == super::WorkState::Current
                    && evidence.settings.get("_provider").and_then(serde_json::Value::as_str)
                        == self.job_providers.get(&evidence.kind).map(String::as_str)
                    && self.evidence_is_current(evidence)
                    && staged
                        .inputs
                        .iter()
                        .all(|input| evidence.read.contains_key(input))
            });
            let missing_input = staged
                .inputs
                .iter()
                .find(|input| !self.staged.contains_key(*input));
            let available = |kind: &JobKind| {
                self.capabilities
                    .iter()
                    .find(|c| c.id == kind.id())
                    .is_some_and(|c| c.available)
            };
            let outcome = if let Some((result, evidence)) = repeated {
                Repeat::Repeated {
                    result: result.clone(),
                    job: evidence.kind.id(),
                }
            } else if let Some(input) = missing_input {
                Repeat::NeedsInput {
                    input: input.clone(),
                }
            } else if jobs.is_empty() {
                Repeat::UnknownTool
            } else if let Some(kind) = jobs.iter().find(|kind| available(*kind)) {
                Repeat::NotRepeated { job: kind.id() }
            } else {
                Repeat::NeedsTool {
                    missing: jobs
                        .iter()
                        .map(|kind| {
                            let reason = self
                                .capabilities
                                .iter()
                                .find(|c| c.id == kind.id())
                                .and_then(|c| c.reason.clone())
                                .unwrap_or_else(|| "not offered here".to_owned());
                            format!("{}: {reason}", kind.id())
                        })
                        .collect(),
                }
            };
            rows.push(Reproduction {
                path: path.clone(),
                producer: producer.clone(),
                outcome,
                binaries,
                archived: staged.digest.clone(),
            });
        }
        rows
    }
}
