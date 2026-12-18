//! What reproduces here (Openness, "Open the result offline on a clean machine. Edit a part,
//! regenerate the circuit and repeat the documented experiment using the disclosed inputs. Report
//! what succeeded, required an unavailable tool or depended on a binary. An archived result can
//! still be examined when it cannot be reproduced").
//!
//! [`Session::reproduction`] answers once per archived result, a `derived` member:
//!
//! - **Repeated** when a current result of the producing job read every input the member
//!   discloses, at the digests staged now. It says the experiment ran again from those inputs; the
//!   experiment's own check says whether the numbers agree.
//! - **Needs a tool** when every job that runs the producer is unavailable here, each named with
//!   its reason, and **needs an input** when a disclosed input is not in this copy.
//! - **Unknown tool** when no job of this build runs the producer.
//! - **Not repeated** when the tool is here and nothing has run yet.
//!
//! Beside the outcome, every dependency it relies on as a **binary** is named: an inventory item
//! whose source cannot be obtained or whose kind is a binary, found as the producer or by the
//! exact bytes of an input. And every archived result stays **examinable**: its bytes are kept as
//! they arrived, whatever the outcome.

use crate::jobs::{JobKind, KINDS};
use crate::objects::ObjectRef;

use super::Session;

/// Tools whose names are not their job's: the producer word and the jobs that run it.
const TOOLS: [(&str, &[JobKind]); 5] = [
    ("kicad-cli", &[JobKind::KicadErc, JobKind::KicadNetlist]),
    ("cargo", &[JobKind::CargoBuild]),
    ("rustc", &[JobKind::CargoBuild]),
    ("iverilog", &[JobKind::IcarusSimulate]),
    ("yosys", &[JobKind::Synthesize]),
];

/// What became of one archived result here.
#[derive(Clone, Debug, PartialEq)]
pub enum Repeat {
    /// A current result of the producing job read every disclosed input.
    Repeated { result: ObjectRef, job: &'static str },
    /// A disclosed input is not in this copy.
    NeedsInput { input: String },
    /// Every job that runs the producer is unavailable here: `capability: reason` each.
    NeedsTool { missing: Vec<String> },
    /// No job of this build runs the producer.
    UnknownTool,
    /// The tool is here and nothing has run yet.
    NotRepeated { job: &'static str },
}

/// One archived result and what became of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reproduction {
    pub path: String,
    pub producer: String,
    pub outcome: Repeat,
    /// The dependency items it relies on as binaries.
    pub binaries: Vec<String>,
    /// The archived bytes' digest: the result stays examinable whatever the outcome.
    pub archived: String,
}

impl Reproduction {
    /// The row in a builder's words.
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
        format!(
            "{} ({}): {outcome}{binaries} · archived {} kept, examinable",
            self.path,
            self.producer,
            &self.archived[..self.archived.len().min(12)]
        )
    }
}

/// The jobs that run `producer`: a kind whose name begins a word of it, or a tool named above.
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
    /// What reproduces here, one row per archived result, in path order ([`Reproduction`]).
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
                jobs.contains(&evidence.kind)
                    && self.ledger.current(&evidence.target) == Some(*result)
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
