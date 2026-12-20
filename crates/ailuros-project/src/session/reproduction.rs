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
//!
//! **Reproducible from source is earned** (Openness, "Require actual rebuild evidence before
//! calling a path reproducible from source. Identify purchased or opaque parts even when the
//! surrounding board design is fully editable. Recheck after each substitution"). A result is
//! called reproducible from source only when it was repeated here from its disclosed inputs and
//! relies on no binary ([`Reproduction::from_source`]); a recipe, a licence label or an earlier
//! run is no rebuild. [`Session::purchased_parts`] names every kept supplier part however editable
//! the board around it is, and calls it opaque when its pinned closure packs no simulation model
//! or withholds a file. Both are computed from the sources staged now, so a substituted part or
//! input is checked again on the next reading, and a repeat made before it no longer counts.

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
    /// Whether this result may be called reproducible from source here: repeated from its
    /// disclosed inputs, relying on no binary. The reason when not.
    pub fn from_source(&self) -> Result<(), String> {
        if !matches!(self.outcome, Repeat::Repeated { .. }) {
            return Err("no rebuild has been shown here from its disclosed inputs".to_owned());
        }
        if !self.binaries.is_empty() {
            return Err(format!("it relies on the binary {}", self.binaries.join(", ")));
        }
        Ok(())
    }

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

/// A kept supplier part: bought, whatever the board around it ([`Session::purchased_parts`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Purchased {
    pub library: String,
    pub key: String,
    /// The catalogue revision its closure is pinned at.
    pub revision: String,
    /// Why its behaviour cannot be inspected here, when it cannot.
    pub opaque: Option<String>,
}

impl Purchased {
    /// The part in a builder's words.
    pub fn line(&self) -> String {
        let what = match &self.opaque {
            Some(why) => format!("purchased and opaque: {why}"),
            None => "purchased; its simulation model is kept".to_owned(),
        };
        format!("{}:{} at {}: {what}", self.library, self.key, self.revision)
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
    /// Every kept supplier part, in folder order: purchased, and opaque when its pinned closure
    /// packs no simulation model or withholds a file. A part kept with a fork is read through the
    /// closure the fork pins.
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
            // The fork pins what the part is now; a closure alone stands when there is no fork.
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
