mod registry;
pub use registry::{Cache, Fetch};

use std::collections::BTreeMap;
use std::path::Path;

use lince_worker::tool::profile::Profile;
use lince_worker::tool::{self, Outcome2, cargo, espflash, prepare, prepare_tree_within};
use lince_worker::{Adopt, Budget, Cancel, Closure, Input, SealedBlob};

use crate::Result;
use crate::profile::Chip;
use crate::project::{Artifact, board, regular_bytes};

use super::{Step, adopt_build, steps, tree};

const MAX_IMAGE: u64 = 64 * 1024 * 1024;

pub struct Jobs<'a> {
    pub tools: &'a Profile,
    pub shim: &'a Path,
    pub scratch: &'a Path,
    pub budget: &'a Budget,
    pub cancel: &'a Cancel,
    pub store: &'a mut dyn Adopt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub capability: String,
    pub version: Option<String>,
    pub held: Vec<String>,
    pub diagnostics: Vec<String>,
    pub skipped: Option<String>,
}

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
        super::pinned_program(id, provider)?;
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

const TREE_LIMITS: lince_worker::closure::Limitsx = lince_worker::closure::Limitsx {
    max_files: super::TREE_FILES,
    max_file_bytes: 1024 * 1024,
    ..lince_worker::closure::Limitsx::DEFAULT
};

fn closure_of(root: &Path, cache: Option<&Cache>) -> Result<(Closure, registry::Registry)> {
    let files = tree(root, Chip::Esp32C3)?;
    let lock = files.get("Cargo.lock").ok_or("Missing Cargo.lock.")?;
    let registry = registry::Registry::read(root, lock, cache)?;
    let mut closure = Closure::new();
    for (path, bytes) in files {
        closure
            .add_at(&path, bytes)
            .map_err(|e| format!("The firmware tree cannot travel: {}", e.words()))?;
    }
    Ok((closure, registry))
}

pub fn build(
    root: &Path,
    jobs: Jobs,
    cache: Option<&Cache>,
    fetch: Fetch,
) -> Result<(Artifact, Vec<Ran>)> {
    let Jobs {
        tools,
        shim,
        scratch,
        budget,
        cancel,
        store,
    } = jobs;
    let before = crate::project::source_sha384(root)?;
    let steps = plan(root, tools)?;
    let (closure, registry) = closure_of(root, cache)?;
    let linked_tree = tempfile::Builder::new()
        .prefix("c3-link-")
        .tempdir_in(scratch)
        .map_err(|e| format!("Prepare a fresh C3 output directory: {e}"))?;
    let output_root = linked_tree
        .path()
        .canonicalize()
        .map_err(|e| e.to_string())?;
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
            Step::Vendor { .. } => {
                if registry.ready(fetch)? {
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
                .produces_into(registry.directory.clone())
            }
            Step::Build { target, .. } => {
                registry.ready(Fetch::Never)?;
                prepare_tree_within(
                    adapter,
                    &closure,
                    BTreeMap::from([("target", target.as_str())]),
                    Some(&registry.directory),
                    scratch,
                    &TREE_LIMITS,
                )
                .map_err(refused)?
                .produces_into(output_root.join(cargo::TARGET_DIR))
            }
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
                        elf = Some(regular_bytes(&output_root.join(linked), MAX_IMAGE)?);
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
    if before != crate::project::source_sha384(root)? {
        return Err(
            "Firmware sources or the board changed during compilation. Build again.".into(),
        );
    }
    let artifact = adopt_build(root, &outputs, &elf)?;
    if artifact.source_sha384 != before {
        return Err("Firmware changed while the image was being adopted. Build again.".into());
    }
    Ok((artifact, ran))
}

pub fn host_tests(root: &Path, jobs: Jobs) -> Result<(Vec<(String, bool)>, Ran)> {
    let mut project = BTreeMap::new();
    for path in super::emulation::INPUTS {
        project.insert(path.to_owned(), regular_bytes(&root.join(path), 1024 * 1024)?);
    }
    super::host::run(&project, jobs)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_c3_job_never_runs_on_the_s3_esp_rust_toolchain() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("firmware/head");
        crate::project::c3::export(&root, crate::profile::C3_BOARD).unwrap();
        let toolchains = scratch.path().join("toolchains");
        let named = toolchains.join(format!("{}/bin/cargo", crate::project::iroh::RUST_TOOLCHAIN));
        let renamed = toolchains.join("mine/bin/cargo");
        let own = toolchains.join("1.93.0-x86_64-unknown-linux-gnu/bin/cargo");
        let espflash = scratch.path().join("tools/bin/espflash");
        for program in [&named, &renamed, &own, &espflash] {
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(program, b"").unwrap();
        }
        for target in [
            "mine/lib/rustlib/xtensa-esp32s3-espidf",
            "1.93.0-x86_64-unknown-linux-gnu/lib/rustlib/riscv32imc-unknown-none-elf",
        ] {
            std::fs::create_dir_all(toolchains.join(target)).unwrap();
        }
        let select = |cargo: &Path| {
            let mut tools = Profile::empty();
            for id in ["cargo.vendor", "cargo.build", "cargo.test"] {
                tools.select(id, cargo.to_path_buf()).unwrap();
                assert!(tools.retest(id, Some("1.93.0".into())).unwrap().reviewed, "{id}");
            }
            tools.select("espflash.save-image", espflash.clone()).unwrap();
            tools.retest("espflash.save-image", Some("3.3.0".into())).unwrap();
            tools
        };
        let mut inputs = BTreeMap::new();
        for path in super::super::emulation::INPUTS {
            inputs.insert(path.to_owned(), std::fs::read(root.join(path)).unwrap());
        }
        let budget = Budget::new(0, 0);
        let cancel = Cancel::new().unwrap();
        for s3 in [&named, &renamed] {
            let tools = select(s3);
            let refused = plan(&root, &tools).unwrap_err();
            assert!(refused.contains("S3's ESP Rust toolchain"), "{refused}");
            assert!(refused.contains("cargo.vendor"), "{refused}");
            let mut store = lince_worker::Discard;
            let jobs = Jobs {
                tools: &tools,
                shim: Path::new("/nonexistent/lince-bounded-worker"),
                scratch: scratch.path(),
                budget: &budget,
                cancel: &cancel,
                store: &mut store,
            };
            let refused = host_tests(&root, jobs).unwrap_err();
            assert!(refused.contains("S3's ESP Rust toolchain"), "{refused}");
            assert!(refused.contains("cargo.test"), "{refused}");
            let mut store = lince_worker::Discard;
            let jobs = Jobs {
                tools: &tools,
                shim: Path::new("/nonexistent/lince-bounded-worker"),
                scratch: scratch.path(),
                budget: &budget,
                cancel: &cancel,
                store: &mut store,
            };
            let refused = super::super::emulation::build(&inputs, jobs).unwrap_err();
            assert!(refused.contains("S3's ESP Rust toolchain"), "{refused}");
            assert!(refused.contains("cargo.build"), "{refused}");
        }
        let steps = plan(&root, &select(&own)).expect("the C3's own toolchain is taken");
        assert_eq!(steps.len(), 3);
    }
}
