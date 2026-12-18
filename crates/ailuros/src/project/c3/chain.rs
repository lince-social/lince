//! The ESP32-C3 chain as the Program runs it (Ailuros 14, the second checkbox: "Run Cargo and build
//! scripts as explicit isolated jobs").
//!
//! [`super::steps`] describes three jobs; this runs them, each as **its own confined job** through
//! the worker's reviewed adapters ([`lince_worker::tool::run`]) and the bounded-worker shim:
//!
//! 1. `cargo.vendor`, the only job granted a network, fetches the locked graph into `vendor/`. A
//!    registry already there from an earlier fetch is kept and no network job runs.
//! 2. `cargo.build` compiles offline and `--locked` against it. Build scripts run inside this job,
//!    under its confinement, never in the Program.
//! 3. `espflash.save-image` turns the ELF into the merged flash map.
//!
//! The image is then adopted and validated by [`super::adopt_build`]. Nothing here installs: a
//! produced image is not evidence that anything was installed, and the only way to a device is the
//! authorized device adapter ([`crate::project::install`]).
//!
//! **Refused before any job** ([`plan`]): a project whose board is not the C3 (the S3 keeps its
//! ESP-IDF worker, and a C3 request never reaches it), a step whose capability has no selected
//! program, a selected program that is absent, and one whose version is not reviewed.

use std::collections::BTreeMap;
use std::path::Path;

use lince_worker::tool::profile::Profile;
use lince_worker::tool::{self, Outcome2, cargo, espflash, prepare, prepare_tree_within};
use lince_worker::{Adopt, Budget, Cancel, Closure, Input, SealedBlob};

use crate::Result;
use crate::profile::Chip;
use crate::project::{Artifact, board, regular_bytes};

use super::{Step, adopt_build, steps, tree};

/// The largest linked program or merged image read back from a job.
const MAX_IMAGE: u64 = 64 * 1024 * 1024;

/// What a chain runs with: the builder's tool selections, the bounded-worker shim the jobs are
/// confined by, a scratch folder for their staging, the admission budget, the cancellation and
/// the content store their outputs are adopted into.
pub struct Jobs<'a> {
    pub tools: &'a Profile,
    pub shim: &'a Path,
    pub scratch: &'a Path,
    pub budget: &'a Budget,
    pub cancel: &'a Cancel,
    pub store: &'a mut dyn Adopt,
}

/// One step of a chain as it ran: its capability, the provider version the worker reported, what
/// the kernel held, the tool's own diagnostics, or why it did not need to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub capability: String,
    pub version: Option<String>,
    pub held: Vec<String>,
    pub diagnostics: Vec<String>,
    pub skipped: Option<String>,
}

/// The steps of `root`'s chain, once every one of them can run: the project is a C3 project whose
/// build is described, and each step's capability has a selected, present and reviewed program.
pub fn plan(root: &Path, tools: &Profile) -> Result<Vec<Step>> {
    let chip = board(root)?.chip()?;
    if chip != Chip::Esp32C3 {
        return Err(format!(
            "This project selects the {}; it keeps its ESP-IDF worker and is not built by Cargo jobs",
            chip.id()
        ));
    }
    let steps = steps(root, chip)?;
    for step in &steps {
        let id = step.capability();
        let adapter =
            tool::adapter(id).ok_or_else(|| format!("{id} is not a reviewed capability"))?;
        let provider = tools.provider(adapter.id).ok_or_else(|| {
            format!("Select the program for {id} in Tools first; no job runs without one")
        })?;
        if !provider.path.is_file() {
            return Err(format!(
                "The program selected for {id} is absent; select it again in Tools"
            ));
        }
        if !provider.reviewed {
            return Err(format!(
                "The program selected for {id} reports version {}, which is not reviewed: {}",
                provider.version.as_deref().unwrap_or("unknown"),
                adapter.words()
            ));
        }
    }
    Ok(steps)
}

/// How large a firmware project the Cargo jobs are handed may be: the whole tree counts as one
/// input, bounded by its own files ([`super::TREE_FILES`]), 1 MiB a member and the default bytes
/// and path length, never by the launcher's handle count.
const TREE_LIMITS: lince_worker::closure::Limitsx = lince_worker::closure::Limitsx {
    max_files: super::TREE_FILES,
    max_file_bytes: 1024 * 1024,
    ..lince_worker::closure::Limitsx::DEFAULT
};

/// The project tree the Cargo jobs are handed: exactly what [`tree`] names.
fn closure_of(root: &Path) -> Result<Closure> {
    let mut closure = Closure::new();
    for (path, bytes) in tree(root, Chip::Esp32C3)? {
        closure
            .add_at(&path, bytes)
            .map_err(|e| format!("The firmware tree cannot travel: {}", e.words()))?;
    }
    Ok(closure)
}

/// Runs `root`'s chain, each step its own isolated job, and adopts the image it produced. Any
/// step that does not complete ends the chain with the worker's own words, and nothing is
/// adopted.
pub fn build(root: &Path, jobs: Jobs) -> Result<(Artifact, Vec<Ran>)> {
    let Jobs {
        tools,
        shim,
        scratch,
        budget,
        cancel,
        store,
    } = jobs;
    let steps = plan(root, tools)?;
    let closure = closure_of(root)?;
    let mut ran: Vec<Ran> = Vec::with_capacity(steps.len());
    let mut elf: Option<Vec<u8>> = None;
    let mut outputs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for step in &steps {
        let id = step.capability();
        let adapter =
            tool::adapter(id).ok_or_else(|| format!("{id} is not a reviewed capability"))?;
        let provider = tools
            .provider(adapter.id)
            .ok_or_else(|| format!("Select the program for {id} in Tools first"))?;
        let refused = |r: tool::Refused| format!("{id} was refused: {}", r.words());
        let prepared = match step {
            Step::Vendor { into, .. } => {
                if Path::new(into).exists() {
                    ran.push(Ran {
                        capability: id.to_owned(),
                        version: None,
                        held: Vec::new(),
                        diagnostics: Vec::new(),
                        skipped: Some(
                            "the locked registry from an earlier fetch is kept; no network job ran"
                                .into(),
                        ),
                    });
                    continue;
                }
                prepare_tree_within(
                    adapter,
                    &closure,
                    BTreeMap::new(),
                    None,
                    scratch,
                    &TREE_LIMITS,
                )
                .map_err(refused)?
                    .produces_into(into)
            }
            Step::Build {
                target, vendored, ..
            } => prepare_tree_within(
                adapter,
                &closure,
                BTreeMap::from([("target", target.as_str())]),
                Some(Path::new(vendored)),
                scratch,
                &TREE_LIMITS,
            )
            .map_err(refused)?
            .produces_into(root.join(cargo::TARGET_DIR)),
            Step::Image { chip, .. } => {
                let linked = elf
                    .as_ref()
                    .ok_or("The build step left no linked program for the image step")?;
                let sealed = SealedBlob::from_bytes("elf", linked)
                    .map_err(|e| format!("The linked program could not be sealed: {e}"))?;
                prepare(
                    adapter,
                    BTreeMap::from([(espflash::ELF, Input::Sealed(sealed))]),
                    BTreeMap::from([("chip", chip.as_str())]),
                    scratch,
                )
                .map_err(refused)?
            }
        };
        let invocation = prepared.provided_by(provider).confined_by(shim);
        match tool::run(invocation, budget, cancel, &mut *store) {
            Outcome2::Completed {
                outputs: adopted,
                diagnostics,
                version,
                enforcement,
                ..
            } => {
                match step {
                    Step::Build { elf: linked, .. } => {
                        elf = Some(regular_bytes(&root.join(linked), MAX_IMAGE)?);
                    }
                    Step::Image { output, .. } => {
                        let kept = adopted
                            .iter()
                            .find(|a| &a.name == output)
                            .ok_or_else(|| format!("{id} completed without {output}"))?;
                        outputs.insert(output.clone(), regular_bytes(&kept.kept, MAX_IMAGE)?);
                    }
                    Step::Vendor { .. } => {}
                }
                ran.push(Ran {
                    capability: id.to_owned(),
                    version,
                    held: enforcement.lines(),
                    diagnostics,
                    skipped: None,
                });
            }
            other => return Err(format!("{id} {}", other.words())),
        }
    }
    let elf = elf.ok_or("The build step left no linked program")?;
    let artifact = adopt_build(root, &outputs, &elf)?;
    Ok((artifact, ran))
}

/// Runs the host tests of the project folder `root` ([`super::host::run`]) from the files it
/// keeps: its toolchain pin and its portable sources.
pub fn host_tests(root: &Path, jobs: Jobs) -> Result<(Vec<(String, bool)>, Ran)> {
    let mut project = BTreeMap::new();
    for path in super::emulation::INPUTS {
        project.insert(path.to_owned(), regular_bytes(&root.join(path), 1024 * 1024)?);
    }
    super::host::run(&project, jobs)
}

#[cfg(test)]
mod tests {#[cfg(test)]
mod tests {
    use super::*;

    /// 14, the second checkbox: before any job starts, a chain is refused for an S3 project, for a
    /// capability with no selected program, for an absent program and for an unreviewed version.
    /// Nothing here runs Cargo, a build script or espflash.
    #[test]
    fn a_chain_is_refused_before_any_job_without_reviewed_present_programs() {
        let scratch = tempfile::tempdir().unwrap();
        let s3 = scratch.path().join("s3");
        crate::project::export_for_board(&s3, crate::profile::DEFAULT_BOARD).unwrap();
        let refused = plan(&s3, &Profile::empty()).unwrap_err();
        assert!(refused.contains("ESP-IDF worker"), "{refused}");

        let root = scratch.path().join("firmware/head");
        crate::project::c3::export(&root, crate::profile::C3_BOARD).unwrap();
        let none = plan(&root, &Profile::empty()).unwrap_err();
        assert!(none.contains("Select the program for cargo.vendor"), "{none}");

        let mut tools = Profile::empty();
        let absent = scratch.path().join("bin/cargo");
        tools.select("cargo.vendor", absent.clone()).unwrap();
        let gone = plan(&root, &tools).unwrap_err();
        assert!(gone.contains("absent"), "{gone}");

        std::fs::create_dir_all(absent.parent().unwrap()).unwrap();
        std::fs::write(&absent, b"").unwrap();
        tools.select("cargo.vendor", absent.clone()).unwrap();
        tools.retest("cargo.vendor", Some("0.0.1".into())).unwrap();
        let unreviewed = plan(&root, &tools).unwrap_err();
        assert!(unreviewed.contains("not reviewed"), "{unreviewed}");
        assert!(unreviewed.contains("0.0.1"), "{unreviewed}");
    }
}
