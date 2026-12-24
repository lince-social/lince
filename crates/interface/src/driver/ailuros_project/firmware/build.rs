//! **Build target**: the selected controller's Cargo project built for its target and kept in the
//! project with its record (`institute/trails/final/ailuros/14-firmware.lingua`, "Keep `Cargo.toml`,
//! `Cargo.lock`, `rust-toolchain.toml`, sources, linker configuration and approved dependency
//! revisions. Build for the selected target with locked dependencies. Capture features, compiler
//! version, build inputs, debug ELF and the target-specific installation images, offsets and
//! digests. Link them to the exact project and board revision. Keep credentials out of the
//! archive").
//!
//! **One route.** `Build target` asks the project's job runner for `job.cargo-build`
//! ([`super::super::tools::runner`]): the build is a session job like the KiCad check, frozen by
//! the digest of every source of `firmware/<folder>/` (its `build/` aside) and carrying those
//! bytes. The runner serves it only once the Tools view has admitted `cargo` and `espflash`
//! (verified and self-tested) and the confining shim is installed ([`installation`]). The job
//! writes exactly the frozen sources to a scratch folder and runs the C3 chain there
//! ([`crate::firmware_tools::chain`]). Only `Fetch and build C3` can start `cargo.vendor`.
//! Both buttons use the session's locked registry and run `cargo.build` offline and `--locked`
//! with the pinned toolchain, then `espflash.save-image`, each its own confined job, and the image
//! adopted with its locked inputs, compiler, debug ELF and board revision
//! ([`lince_ailuros::project::c3::adopt_build`]).
//!
//! **Kept in the project.** When the reply lands against the sources it read, the three
//! installation images, the merged map, the debug ELF and `build/build.json` are staged as derived
//! members naming those sources and the tools that ran ([`lince_ailuros::firmware::record`]). The
//! record links them to the project's identity, the revision it was opened at, every source digest
//! and the verified board revision. A source or an output carrying a credential stops the build
//! before it starts and before anything is staged. The `Target build` result records the outcome
//! against the sources, so an edit makes it stale.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lince_ailuros::firmware::record::{self, Record, Step};
use lince_ailuros::firmware::{self as fw, Controller, Outcome as Result_, Results, Stage};
use lince_ailuros::project::c3::{self, chain::{Cache, Fetch}, emulation};
use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{JobKind, JobSpec, Landed, Outcome, Reply, Running, Tool};
use lince_ailuros_project::session::{Session, sha256_hex};
use lince_content::jobs::Poster;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_worker::tool::profile::Profile;

use super::super::{Castle, Shared, caption, group};
use super::current;
use crate::driver::experiment::worker as experiment_worker;

/// The capability every firmware build needs. The target chain's other steps
/// (`cargo.vendor`, `espflash.save-image`) are refused by the chain itself, each with its reason,
/// so an emulation build needs only this one.
const CAPABILITIES: [&str; 1] = [c3::BUILD_CAPABILITY];
/// Run ids of this job: far from the ngspice and KiCad runs', so one runner never hands the
/// session two runs with the same id.
static NEXT: AtomicU64 = AtomicU64::new(1 << 52);

/// The tools and the confining shim a build runs with.
#[derive(Clone, Debug)]
pub(crate) struct Chain {
    tools: Profile,
    shim: PathBuf,
    cache: Arc<Cache>,
    fetch: Fetch,
}

/// Whether the C3 chain can run here, and why not: `cargo` and `espflash` admitted in Tools and
/// resolved through their grants, and the confining shim installed.
pub(crate) fn installation(w: &mut World, fetch: Fetch) -> Result<Chain, String> {
    let tools = crate::firmware_tools::profile(|source| experiment_worker::program_of(w, source))?;
    for capability in CAPABILITIES {
        if tools.provider(capability).is_none() {
            return Err(format!(
                "{capability} has no program: select, verify and self-test cargo and espflash in \
                 Tools"
            ));
        }
    }
    let shim = w.ext::<experiment_worker::ConfiningShim>().ok_or(
        "the required isolation is unavailable: this build does not answer the confining shim's \
         `bounded-tool`, so no Cargo job can be started confined",
    )?;
    Ok(Chain {
        tools,
        shim: shim.0.clone(),
        cache: builds(w).cache.clone(),
        fetch,
    })
}

/// Every source of `controller`'s firmware project, by project path: its folder without `build/`
/// and without the device records Karma gives back.
fn sources(session: &Session, controller: &Controller) -> BTreeMap<String, Vec<u8>> {
    let (root, outputs) = (controller.path(""), controller.path(record::BUILD));
    session
        .sources()
        .iter()
        .filter(|(path, _)| path.starts_with(&root) && !path.starts_with(&outputs))
        .filter(|(path, _)| !fw::origin::is_device_record(&path[root.len()..]))
        .map(|(path, staged)| (path.clone(), staged.bytes.clone()))
        .collect()
}

/// What one `job.cargo-build` of a controller builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// The C3 target build and its installation images.
    Target,
    /// The portable half for the Laboratory's RV32I emulator
    /// ([`lince_ailuros::project::c3::emulation`]): a separate result, which certifies nothing
    /// about the target image.
    Emulation,
    /// The controller's own tests run on this host ([`lince_ailuros::project::c3::host`]) by the
    /// reviewed `cargo.test`: each test by name with its verdict, a result of its own.
    HostTests,
}

impl Purpose {
    fn word(self) -> &'static str {
        match self {
            Purpose::Target => "target",
            Purpose::Emulation => "emulation",
            Purpose::HostTests => "host-tests",
        }
    }

    fn of(spec: &JobSpec) -> Purpose {
        match spec.settings["purpose"].as_str() {
            Some("emulation") => Purpose::Emulation,
            Some("host-tests") => Purpose::HostTests,
            _ => Purpose::Target,
        }
    }
}

/// A new pad assignment, connector or sheet can invalidate a wired build
/// even when none of the files sent to the compiler changed.
pub(super) fn target_digest(session: &Session, controller: &Controller, firmware: &str) -> String {
    let local = super::board::wiring_inputs(session, controller);
    if local.is_empty() {
        return firmware.to_owned();
    }
    fw::sources(
        std::iter::once(("firmware", firmware.as_bytes())).chain(
            local.into_iter().map(|path| (path, session.sources()[path].digest.as_bytes())),
        ),
    )
}

/// The build of `controller` as the session stands: every source frozen by digest and carried as
/// text, with the project's identity and revision. Refused when a source is not text or carries
/// a credential.
pub(crate) fn spec(session: &Session, controller: &Controller) -> Result<JobSpec, String> {
    super::board::ready_for_target(session, controller)?;
    job(session, controller, Purpose::Target)
}

/// The emulation build of `controller`: its toolchain pin and portable sources
/// ([`emulation::INPUTS`]), frozen and carried like [`spec`]'s.
pub(crate) fn emulation_spec(
    session: &Session,
    controller: &Controller,
) -> Result<JobSpec, String> {
    job(session, controller, Purpose::Emulation)
}

/// The host tests of `controller`: the same toolchain pin and portable sources as
/// [`emulation_spec`], frozen and carried the same way, answered by one record.
pub(crate) fn host_tests_spec(
    session: &Session,
    controller: &Controller,
) -> Result<JobSpec, String> {
    job(session, controller, Purpose::HostTests)
}

fn job(session: &Session, controller: &Controller, purpose: Purpose) -> Result<JobSpec, String> {
    let mut files = sources(session, controller);
    if purpose != Purpose::Target {
        let mut wanted: Vec<String> = emulation::INPUTS.iter().map(|p| controller.path(p)).collect();
        if purpose==Purpose::HostTests {
            for module in ["motion","loopback","local"] {
                let path=controller.path(&format!("src/{module}.rs"));
                if files.contains_key(&path){wanted.push(path)}
            }
        }
        if purpose==Purpose::Emulation && files.contains_key(&controller.path("src/motion.rs")){
            return Err("The single-channel RV32I sample cannot stand in for a paired controller. Use Controller or the wired isolated feedback target.".into())
        }
        files.retain(|path, _| wanted.contains(path));
        if let Some(missing) = wanted.iter().find(|path| !files.contains_key(*path)) {
            return Err(format!("{missing} is missing, and {} reads it", purpose.word()));
        }
    }
    if files.is_empty() {
        return Err(format!("{} holds no firmware project", controller.path("")));
    }
    let found = record::credentials(files.iter().map(|(p, b)| (p.as_str(), b.as_slice())));
    if !found.is_empty() {
        return Err(format!(
            "a credential never enters a build or the archive: {}",
            found.join("; ")
        ));
    }
    let mut texts = serde_json::Map::new();
    for (path, bytes) in &files {
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| format!("{path} is not text, so it does not travel to a build"))?;
        texts.insert(path.clone(), serde_json::Value::String(text));
    }
    let read = files
        .iter()
        .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
        .collect();
    let mut spec = JobSpec::new(
        JobKind::CargoBuild,
        read,
        serde_json::json!({
            "experiment": format!("firmware-{}:{}", purpose.word(), controller.folder),
            "purpose": purpose.word(),
            // The firmware folder is one tree input: every path of `read` is a member of it,
            // staged together into the job's own folder, never one launcher handle each.
            "tree": controller.path(""),
            "placement": controller.placement,
            "folder": controller.folder,
            "project": session.project().to_string(),
            "revision": session.base().map(ToString::to_string),
            "files": texts,
        }),
    );
    // Host tests leave no image: their one adopted output is the record.
    if purpose == Purpose::HostTests {
        spec.expect = vec!["build.json"];
    }
    Ok(spec)
}

/// The frozen sources `spec` carries, each hashing to the digest the job froze, and the
/// controller they belong to.
fn frozen(spec: &JobSpec) -> Result<(Controller, BTreeMap<String, Vec<u8>>), String> {
    if spec.kind != JobKind::CargoBuild {
        return Err(format!("{} is not a firmware build", spec.kind.id()));
    }
    let text = |name: &str| {
        spec.settings[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("the job names no {name}"))
    };
    let controller = Controller {
        placement: text("placement")?,
        folder: text("folder")?,
    };
    let files = spec.settings["files"]
        .as_object()
        .ok_or("the job carries no sources")?;
    let mut frozen = BTreeMap::new();
    for (path, digest) in &spec.read {
        let bytes = files
            .get(path)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("the job does not carry {path}"))?
            .as_bytes()
            .to_vec();
        if &sha256_hex(&bytes) != digest {
            return Err(format!("{path} carried is not the one the job froze; nothing was run"));
        }
        frozen.insert(path.clone(), bytes);
    }
    if files.len() != frozen.len() {
        return Err("the job carries a source outside its frozen read set".to_owned());
    }
    Ok((controller, frozen))
}

/// The running builds' cancellations, by run id.
fn cancels() -> std::sync::MutexGuard<'static, BTreeMap<u64, Arc<lince_worker::Cancel>>> {
    static CANCELS: Mutex<BTreeMap<u64, Arc<lince_worker::Cancel>>> = Mutex::new(BTreeMap::new());
    CANCELS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Dispatch one build and return at once. The chain runs on a thread of its own; its reply is
/// posted to the Content thread, where [`landed`] takes it.
pub(crate) fn dispatch(poster: &Poster, chain: &Chain, spec: &JobSpec) -> Result<Running, Error> {
    let unavailable = |reason: String| Error::Unavailable {
        capability: spec.kind.id(),
        reason,
    };
    lince_ailuros_project::jobs::check_inputs(spec)?;
    let (controller, files) = frozen(spec).map_err(unavailable)?;
    let cancel = Arc::new(lince_worker::Cancel::new().map_err(|e| unavailable(e.to_string()))?);
    let running = Running {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        kind: JobKind::CargoBuild,
        read_digest: spec.read_digest(),
    };
    cancels().insert(running.id, cancel.clone());
    let settings = spec.settings.clone();
    let purpose = Purpose::of(spec);
    let (chain, poster, answered) = (chain.clone(), poster.clone(), running.clone());
    std::thread::Builder::new()
        .name("firmware-build".into())
        .spawn(move || {
            let outcome = match purpose {
                Purpose::Target => execute(&chain, &controller, &files, &settings, &cancel),
                Purpose::Emulation => {
                    execute_emulation(&chain, &controller, &files, &settings, &cancel)
                }
                Purpose::HostTests => {
                    execute_host_tests(&chain, &controller, &files, &settings, &cancel)
                }
            };
            cancels().remove(&answered.id);
            let reply = Reply {
                running: answered,
                outcome,
            };
            poster.post(move |w: &mut World| landed(w, reply));
        })
        .map_err(|e| unavailable(format!("the build could not wait for its jobs: {e}")))?;
    Ok(running)
}

/// Asks a running build to stop; its jobs end and nothing is adopted.
pub(crate) fn cancel(id: u64) {
    if let Some(cancel) = cancels().get(&id) {
        cancel.cancel();
    }
}

/// One build, start to finish, on the waiting thread: the frozen sources written to a scratch
/// folder, the chain run there, and what it left read back with the record.
fn execute(
    chain: &Chain,
    controller: &Controller,
    files: &BTreeMap<String, Vec<u8>>,
    settings: &serde_json::Value,
    cancel: &lince_worker::Cancel,
) -> Outcome {
    let scratch = match tempfile::tempdir() {
        Ok(scratch) => scratch,
        Err(e) => return Outcome::Unavailable(format!("no scratch folder: {e}")),
    };
    let root = scratch.path().join(&controller.folder);
    let prefix = controller.path("");
    for (path, bytes) in files {
        let inside = match path.strip_prefix(&prefix) {
            Some(inside)
                if !inside
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..") =>
            {
                inside
            }
            _ => return Outcome::Failed(format!("{path} is not a path inside {prefix}")),
        };
        let target = root.join(inside);
        let written = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&target, bytes));
        if let Err(e) = written {
            return Outcome::Unavailable(format!("{inside} could not be staged: {e}"));
        }
    }
    let built = crate::firmware_tools::chain(
        &root, &chain.tools, &chain.shim, cancel, Some(&chain.cache), chain.fetch,
    );
    let (artifact, ran) = match built {
        Ok(built) => built,
        Err(why) => return Outcome::Failed(why),
    };
    let steps: Vec<Step> = ran
        .iter()
        .map(|r| Step {
            capability: r.capability.clone(),
            version: r.version.clone(),
            skipped: r.skipped.clone(),
        })
        .collect();
    let record = Record {
        schema: record::SCHEMA.to_owned(),
        project: settings["project"].as_str().unwrap_or_default().to_owned(),
        revision: settings["revision"].as_str().map(str::to_owned),
        placement: controller.placement.clone(),
        folder: controller.folder.clone(),
        sources: files
            .iter()
            .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
            .collect(),
        steps,
        artifact,
    };
    let mut outputs = BTreeMap::new();
    let names = record
        .artifact
        .images
        .iter()
        .map(|image| image.path.clone())
        .chain([c3::DEBUG_ELF.to_owned(), c3::MERGED.to_owned()]);
    for name in names {
        match std::fs::read(root.join("build").join(&name)) {
            Ok(bytes) => {
                outputs.insert(name, bytes);
            }
            Err(e) => return Outcome::Failed(format!("the build left no readable {name}: {e}")),
        }
    }
    let Some(merged) = outputs.get(c3::MERGED).cloned() else {
        return Outcome::Failed("the build left no merged image".to_owned());
    };
    outputs.insert("image.bin".to_owned(), merged);
    match serde_json::to_vec_pretty(&record) {
        Ok(bytes) => outputs.insert("build.json".to_owned(), bytes),
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    let diagnostics = ran.iter().flat_map(|r| r.diagnostics.clone()).collect();
    Outcome::Completed {
        outputs,
        diagnostics,
        tool: Some(Tool {
            id: "cargo",
            version: ran
                .iter()
                .find(|r| r.capability == c3::BUILD_CAPABILITY)
                .and_then(|r| r.version.clone()),
            provider: None,
            self_tested: true,
        }),
    }
}

/// One emulation build on the waiting thread: the controller's portable half built for the
/// Laboratory's RV32I subset in one confined `cargo.build` job, then run on two Laboratory
/// devices against the known sequence ([`emulation::reproduce`]). The program and its record are
/// the reply; a program that does not reproduce is still kept, with why.
fn execute_emulation(
    chain: &Chain,
    controller: &Controller,
    files: &BTreeMap<String, Vec<u8>>,
    settings: &serde_json::Value,
    cancel: &lince_worker::Cancel,
) -> Outcome {
    let prefix = controller.path("");
    let project: BTreeMap<String, Vec<u8>> = files
        .iter()
        .filter_map(|(path, bytes)| Some((path.strip_prefix(&prefix)?.to_owned(), bytes.clone())))
        .collect();
    let built = crate::firmware_tools::emulation(&project, &chain.tools, &chain.shim, cancel);
    let (elf, ran, uses) = match built {
        Ok(built) => built,
        Err(why) => return Outcome::Failed(why),
    };
    let record = record::Emulation {
        schema: record::EMULATION_SCHEMA.to_owned(),
        project: settings["project"].as_str().unwrap_or_default().to_owned(),
        revision: settings["revision"].as_str().map(str::to_owned),
        placement: controller.placement.clone(),
        folder: controller.folder.clone(),
        sources: files
            .iter()
            .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
            .collect(),
        step: Step {
            capability: ran.capability.clone(),
            version: ran.version.clone(),
            skipped: ran.skipped.clone(),
        },
        target: emulation::TARGET.to_owned(),
        elf_sha384: record::digest(&elf),
        uses,
        reproduced: emulation::reproduce(&elf),
    };
    let json = match serde_json::to_vec_pretty(&record) {
        Ok(json) => json,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    Outcome::Completed {
        outputs: [("image.bin".to_owned(), elf), ("build.json".to_owned(), json)]
            .into_iter()
            .collect(),
        diagnostics: ran.diagnostics.clone(),
        tool: Some(Tool {
            id: "cargo",
            version: ran.version.clone(),
            provider: None,
            self_tested: true,
        }),
    }
}

/// One host-test run on the waiting thread: the controller's portable sources run as their own
/// tests on this host in one confined `cargo.test` job. A failing test is a completed run whose
/// record says which; a package that does not compile is a failed run.
fn execute_host_tests(
    chain: &Chain,
    controller: &Controller,
    files: &BTreeMap<String, Vec<u8>>,
    settings: &serde_json::Value,
    cancel: &lince_worker::Cancel,
) -> Outcome {
    let prefix = controller.path("");
    let project: BTreeMap<String, Vec<u8>> = files
        .iter()
        .filter_map(|(path, bytes)| Some((path.strip_prefix(&prefix)?.to_owned(), bytes.clone())))
        .collect();
    let ran = crate::firmware_tools::host_tests(&project, &chain.tools, &chain.shim, cancel);
    let (tests, ran) = match ran {
        Ok(ran) => ran,
        Err(why) => return Outcome::Failed(why),
    };
    let record = host_record(controller, settings, files, &ran, tests);
    let json = match serde_json::to_vec_pretty(&record) {
        Ok(json) => json,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    Outcome::Completed {
        outputs: [("build.json".to_owned(), json)].into_iter().collect(),
        diagnostics: ran.diagnostics.clone(),
        tool: Some(Tool {
            id: "cargo",
            version: ran.version.clone(),
            provider: None,
            self_tested: true,
        }),
    }
}

/// The host-test record of one run: the project it belongs to, every source it read with the
/// digest it was read at, the `cargo.test` job as it ran, and each test with its verdict.
fn host_record(
    controller: &Controller,
    settings: &serde_json::Value,
    files: &BTreeMap<String, Vec<u8>>,
    ran: &c3::chain::Ran,
    tests: Vec<(String, bool)>,
) -> record::HostTests {
    record::HostTests {
        schema: record::HOST_TESTS_SCHEMA.to_owned(),
        project: settings["project"].as_str().unwrap_or_default().to_owned(),
        revision: settings["revision"].as_str().map(str::to_owned),
        placement: controller.placement.clone(),
        folder: controller.folder.clone(),
        sources: files
            .iter()
            .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
            .collect(),
        step: Step {
            capability: ran.capability.clone(),
            version: ran.version.clone(),
            skipped: ran.skipped.clone(),
        },
        host: lince_worker::tool::cargo::host().unwrap_or("unknown").to_owned(),
        tests,
    }
}

/// The member a landed host-test run stages, or why none ([`record::host_tests_staged`]).
fn host_members(
    controller: &Controller,
    sources: &BTreeMap<String, Vec<u8>>,
    outputs: &BTreeMap<String, Vec<u8>>,
) -> Result<(record::HostTests, Vec<(String, Vec<u8>)>), String> {
    let record = record::HostTests::read(
        outputs
            .get("build.json")
            .ok_or("the host-test run left no record")?,
    )?;
    let read: BTreeMap<String, Vec<u8>> = sources
        .iter()
        .filter(|(path, _)| record.sources.contains_key(*path))
        .map(|(path, bytes)| (path.clone(), bytes.clone()))
        .collect();
    let staged = record::host_tests_staged(controller, &record, &read)?;
    Ok((record, staged))
}

/// The members a landed emulation build stages, or why none ([`record::emulation_staged`]).
fn emulation_members(
    controller: &Controller,
    sources: &BTreeMap<String, Vec<u8>>,
    outputs: &BTreeMap<String, Vec<u8>>,
) -> Result<(record::Emulation, Vec<(String, Vec<u8>)>), String> {
    let record = record::Emulation::read(
        outputs
            .get("build.json")
            .ok_or("the emulation build left no record")?,
    )?;
    let elf = outputs
        .get("image.bin")
        .ok_or("the emulation build left no program")?;
    let read: BTreeMap<String, Vec<u8>> = sources
        .iter()
        .filter(|(path, _)| record.sources.contains_key(*path))
        .map(|(path, bytes)| (path.clone(), bytes.clone()))
        .collect();
    let staged = record::emulation_staged(controller, &record, &read, elf)?;
    Ok((record, staged))
}

/// The builds this window asked for, by run id, and what each one last said, by project.
#[derive(Default)]
struct Builds {
    cache: Arc<Cache>,
    asked: std::cell::RefCell<HashMap<u64, (Rc<Shared>, Controller, String, Purpose)>>,
    said: std::cell::RefCell<Vec<(lince_ailuros_project::ProjectId, String, String)>>,
}

fn builds(w: &mut World) -> Rc<Builds> {
    if let Some(found) = w.ext::<Builds>() {
        return found;
    }
    let made = Rc::new(Builds::default());
    w.set_ext(made.clone());
    made
}

/// Keeps `outcome` as the controller's `stage` result against `sources`.
fn result(
    w: &mut World,
    shared: &Shared,
    folder: &str,
    stage: Stage,
    outcome: Result_,
    sources: String,
) {
    let kept = super::firmware(w);
    let mut all = kept.results.borrow_mut();
    let index = match all
        .iter()
        .position(|(project, f, _)| *project == shared.project && f == folder)
    {
        Some(index) => index,
        None => {
            all.push((shared.project.clone(), folder.to_owned(), Results::default()));
            all.len() - 1
        }
    };
    all[index].2.record(
        stage,
        fw::Record {
            outcome,
            sources,
        },
    );
}

/// The members a landed build stages, or why none: the record read from the reply, checked
/// against the outputs and the sources ([`record::staged`]).
fn members(
    controller: &Controller,
    sources: &BTreeMap<String, Vec<u8>>,
    outputs: &BTreeMap<String, Vec<u8>>,
) -> Result<(Record, Vec<(String, Vec<u8>)>), String> {
    let record = Record::read(outputs.get("build.json").ok_or("the build left no record")?)?;
    let staged = record::staged(controller, &record, sources, outputs)?;
    Ok((record, staged))
}

/// A build's reply, on the Content thread: delivered to the session, and when it answers the
/// sources as they stand, its members staged and its result recorded.
fn landed(w: &mut World, reply: Reply) {
    let kept = builds(w);
    let Some((shared, controller, digest, purpose)) =
        kept.asked.borrow_mut().remove(&reply.running.id)
    else {
        return;
    };
    let (name, again) = match purpose {
        Purpose::Target => ("Target build", "Build target"),
        Purpose::Emulation => ("Emulation build", "Build for emulation"),
        Purpose::HostTests => ("Host tests", "Run host tests"),
    };
    let runner = super::super::tools::runner(w);
    let outcome = reply.outcome.clone();
    let delivered = {
        let mut session = shared.session.borrow_mut();
        session.offer(runner.as_ref());
        session.deliver(reply)
    };
    // A result that landed superseded is kept against the inputs it read; Inspect shows it.
    if let Ok(Landed::Superseded { result, .. }) = &delivered {
        crate::driver::ailuros_project::superseded::kept(w, &shared, result);
    }
    let (said, result_) = match (delivered, &outcome) {
        (Err(e), _) => (
            format!("The build's answer was not published: {e}"),
            Result_::Unavailable(e.to_string()),
        ),
        (Ok(_), Outcome::Failed(why)) => (
            format!("{name} failed: {why}"),
            Result_::Failed(why.clone()),
        ),
        (Ok(_), Outcome::Cancelled) => (
            format!("{name} was stopped; nothing was kept."),
            Result_::Unavailable("stopped".to_owned()),
        ),
        (Ok(_), Outcome::Unavailable(why)) => (
            format!("{name} never started: {why}"),
            Result_::Unavailable(why.clone()),
        ),
        (Ok(Landed::Current { .. }), Outcome::Completed { outputs, .. })
            if purpose == Purpose::HostTests =>
        {
            let staged = {
                let mut session = shared.session.borrow_mut();
                let files = sources(&session, &controller);
                host_members(&controller, &files, outputs).and_then(|(record, members)| {
                    let inputs: Vec<String> = record.sources.keys().cloned().collect();
                    let producer = format!(
                        "lince host tests: {} {}",
                        record.step.capability,
                        record.step.version.as_deref().unwrap_or("unknown")
                    );
                    stage_all(&mut session, &inputs, &producer, members)?;
                    Ok(record)
                })
            };
            match staged {
                Ok(record) => (
                    format!(
                        "Host tests kept in the project under {}: {}",
                        controller.path(record::BUILD),
                        record.line()
                    ),
                    if record.passed() {
                        Result_::Passed(record.line())
                    } else {
                        Result_::Failed(record.line())
                    },
                ),
                Err(why) => (
                    format!("Host tests were not kept: {why}"),
                    Result_::Failed(why),
                ),
            }
        }
        (Ok(Landed::Current { .. }), Outcome::Completed { outputs, .. })
            if purpose == Purpose::Emulation =>
        {
            let staged = {
                let mut session = shared.session.borrow_mut();
                let files = sources(&session, &controller);
                emulation_members(&controller, &files, outputs).and_then(|(record, members)| {
                    let inputs: Vec<String> = record.sources.keys().cloned().collect();
                    let producer = format!(
                        "lince RV32I emulation build: {} {}",
                        record.step.capability,
                        record.step.version.as_deref().unwrap_or("unknown")
                    );
                    stage_all(&mut session, &inputs, &producer, members)?;
                    Ok(record)
                })
            };
            match staged {
                Ok(record) => (
                    format!(
                        "Emulation build kept in the project under {}: {}",
                        controller.path(record::BUILD),
                        record.line()
                    ),
                    match &record.reproduced {
                        Ok(said) => Result_::Passed(said.clone()),
                        Err(why) => Result_::Failed(why.clone()),
                    },
                ),
                Err(why) => (
                    format!("Emulation build was not kept: {why}"),
                    Result_::Failed(why),
                ),
            }
        }
        (Ok(Landed::Current { .. }), Outcome::Completed { outputs, .. }) => {
            let staged = {
                let mut session = shared.session.borrow_mut();
                let files = sources(&session, &controller);
                let now = super::sources_now(&session, &controller);
                if target_digest(&session, &controller, &now) != digest {
                    Err("The firmware or its board connections changed during the build.".to_owned())
                } else {
                    members(&controller, &files, outputs).and_then(|(record, members)| {
                        stage(&mut session, &record, members)?;
                        Ok(record)
                    })
                }
            };
            match staged {
                Ok(record) => (
                    format!(
                        "Target build kept in the project under {}: {}",
                        controller.path(record::BUILD),
                        record.line()
                    ),
                    Result_::Passed(record.line()),
                ),
                Err(why) => (
                    format!("Target build was not kept: {why}"),
                    Result_::Failed(why),
                ),
            }
        }
        (Ok(Landed::Superseded { .. }), Outcome::Completed { .. }) => (
            format!(
                "The firmware sources changed while it built: its answer is kept against those \
                 inputs and replaces nothing newer. Press Inspect to see what moved, or press \
                 {again} again."
            ),
            Result_::Unavailable("the sources changed while it built".to_owned()),
        ),
        (Ok(_), Outcome::Completed { .. }) => (
            format!(
                "The firmware sources changed while it built: its answer is kept against those \
                 inputs and replaces nothing newer. Press {again} again."
            ),
            Result_::Unavailable("the sources changed while it built".to_owned()),
        ),
    };
    let stage = match purpose {
        Purpose::Target => Stage::TargetBuild,
        Purpose::Emulation => Stage::Simulation,
        Purpose::HostTests => Stage::HostTests,
    };
    result(w, &shared, &controller.folder, stage, result_, digest);
    let key = said_key(&controller, purpose);
    kept.said
        .borrow_mut()
        .retain(|(p, f, _)| !(*p == shared.project && *f == key));
    kept.said
        .borrow_mut()
        .push((shared.project.clone(), key, said));
    shared.changed(w);
}

/// Where a build's last answer is kept: one per controller and purpose.
fn said_key(controller: &Controller, purpose: Purpose) -> String {
    format!("{}/{}", controller.folder, purpose.word())
}

/// Stages `members` as derived files naming `inputs` and their `producer`.
fn stage_all(
    session: &mut Session,
    inputs: &[String],
    producer: &str,
    members: Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    for (path, bytes) in members {
        session
            .stage_derived(&path, bytes, inputs.to_vec(), producer.to_owned())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Stages `members` as derived files naming every source the build read and the tools that ran.
fn stage(
    session: &mut Session,
    record: &Record,
    members: Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    if record.project != session.project().to_string() {
        return Err("The target record belongs to another project.".into());
    }
    let controller = Controller {
        placement: record.placement.clone(),
        folder: record.folder.clone(),
    };
    super::board::ready_for_target(session, &controller)?;
    let mut inputs: Vec<String> = record.sources.keys().cloned().collect();
    inputs.extend(super::board::wiring_inputs(session, &controller).into_iter().map(str::to_owned));
    let producer = format!(
        "lince C3 chain: {}",
        record
            .steps
            .iter()
            .map(|s| format!("{} {}", s.capability, s.version.as_deref().unwrap_or("unknown")))
            .collect::<Vec<_>>()
            .join(", ")
    );
    stage_all(session, &inputs, &producer, members)
}

/// Asks the project's job runner for `purpose`'s build of the selected controller, and says what
/// started or why nothing did.
fn ask(w: &mut World, v: &Rc<Castle>, purpose: Purpose, fetch: Fetch) {
    let Some(shared) = v.shared(w) else {
        return v.say(w, "Open or start a project first.");
    };
    let (_, controller) = match current(&shared) {
        Ok(found) => found,
        Err(why) => return v.say(w, why),
    };
    // A missing emulator closes emulation only: host tests, the target build and the IDE never
    // ask it.
    if purpose == Purpose::Emulation
        && let Err(why) = emulation::emulator_for(emulation::EMULATED)
    {
        return v.say(
            w,
            format!(
                "Nothing was emulated: {why}. Run host tests, Build target and Edit in IDE stay \
                 available."
            ),
        );
    }
    let asked = match purpose {
        Purpose::Target => spec(&shared.session.borrow(), &controller),
        Purpose::Emulation => emulation_spec(&shared.session.borrow(), &controller),
        Purpose::HostTests => host_tests_spec(&shared.session.borrow(), &controller),
    };
    let asked = match asked {
        Ok(asked) => asked,
        Err(why) => return v.say(w, format!("Nothing was built: {}.", why.trim_end_matches('.'))),
    };
    let digest = {
        let session = shared.session.borrow();
        let source = super::sources_now(&session, &controller);
        if purpose == Purpose::Target {
            target_digest(&session, &controller, &source)
        } else {
            source
        }
    };
    // Access is rechecked now, at execution: the runner's report is offered again first.
    let runner = super::super::tools::runner_with_fetch(w, fetch);
    let started = {
        let mut session = shared.session.borrow_mut();
        session.offer(runner.as_ref());
        session.run(asked, runner.as_ref())
    };
    let said = match started {
        Ok(running) => {
            let entry = (shared.clone(), controller.clone(), digest, purpose);
            builds(w).asked.borrow_mut().insert(running.id, entry);
            match purpose {
                Purpose::Target => format!(
                    "Building {} offline with locked dependencies and the pinned toolchain. {}",
                    controller.path(""),
                    match fetch {
                        Fetch::Never => "This build uses only local packages.",
                        Fetch::Missing => "A separate Cargo job may first fetch missing packages for this session.",
                    }
                ),
                Purpose::Emulation => format!(
                    "Building {}'s portable half for the Laboratory's RV32I subset in one \
                     confined job, then running it against the known sequence. It certifies \
                     nothing about the C3 image.",
                    controller.path("")
                ),
                Purpose::HostTests => format!(
                    "Running {}'s own tests on this computer in one confined, offline job: the \
                     portable sources only, no dependency, no device.",
                    controller.path("")
                ),
            }
        }
        Err(e) => format!("Nothing was built: {e}."),
    };
    shared.changed(w);
    v.say(w, said);
}

/// The last answer of `purpose`'s build of the selected controller, else its kept record.
fn status(w: &mut World, v: &Castle, purpose: Purpose) -> Arc<str> {
    let Some(shared) = v.shared(w) else {
        return Arc::from("none · no project opened");
    };
    let _ = w.get(shared.turn);
    let Ok((_, controller)) = current(&shared) else {
        return Arc::from("none · select a controller with Rust firmware");
    };
    let key = said_key(&controller, purpose);
    if purpose == Purpose::Target {
        let session = shared.session.borrow();
        let path = controller.path(record::FILE);
        if session.bytes_of(&path).is_some()
            && let Err(why) = session.require_current(&path)
        {
            return Arc::from(why);
        }
    }
    if let Some((_, _, said)) = builds(w)
        .said
        .borrow()
        .iter()
        .find(|(p, f, _)| *p == shared.project && *f == key)
    {
        return Arc::from(said.as_str());
    }
    let session = shared.session.borrow();
    Arc::from(match purpose {
        Purpose::Target => match session.bytes_of(&controller.path(record::FILE)) {
            Some(bytes) => Record::read(bytes)
                .map(|record| format!("kept · {}", record.line()))
                .unwrap_or_else(|why| why),
            None => "none · press Build target".to_owned(),
        },
        Purpose::Emulation => match session.bytes_of(&controller.path(record::EMULATION_FILE)) {
            Some(bytes) => record::Emulation::read(bytes)
                .map(|record| format!("kept · {}", record.line()))
                .unwrap_or_else(|why| why),
            None => "none · press Build for emulation".to_owned(),
        },
        Purpose::HostTests => match session.bytes_of(&controller.path(record::HOST_TESTS_FILE)) {
            Some(bytes) => record::HostTests::read(bytes)
                .map(|record| format!("kept · {}", record.line()))
                .unwrap_or_else(|why| why),
            None => "none · press Run host tests".to_owned(),
        },
    })
}

/// `Run host tests`, `Build target` and `Build for emulation`, each with its answer, mounted with
/// the firmware controls. They are three results, kept apart: a host test is no build, the target
/// build is never an emulation, and an emulation never certifies the target image.
pub(super) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Host tests (the controller's own tests, on this computer)");
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Run host tests", move |w| ask(w, &v, Purpose::HostTests, Fetch::Never));
    let v = view.clone();
    look::status(w, section, "Host-test record", move |w| {
        status(w, &v, Purpose::HostTests)
    });
    let section = group(w, body, "Target build (pinned toolchain, locked, offline, confined)");
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Build target", move |w| {
        ask(w, &v, Purpose::Target, Fetch::Never)
    });
    let v = view.clone();
    look::button(w, row, "Fetch and build C3", move |w| {
        ask(w, &v, Purpose::Target, Fetch::Missing)
    });
    let v = view.clone();
    look::status(w, section, "Target build record", move |w| {
        status(w, &v, Purpose::Target)
    });
    let section = group(w, body, "Emulation build (the portable half, Laboratory RV32I subset)");
    let row = look::wrap_row(w, section);
    let v = view.clone();
    look::button(w, row, "Build for emulation", move |w| ask(w, &v, Purpose::Emulation, Fetch::Never));
    let v = view.clone();
    look::status(w, section, "Emulation record", move |w| {
        status(w, &v, Purpose::Emulation)
    });
    caption(
        w,
        section,
        "The Laboratory RV32I loop cannot certify a C3 image or its peripherals: no installation, \
         physical output, board calibration or C3 timing belongs to an emulation.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros::project::c3::{APPLICATION, BOOTLOADER, PARTITION_TABLE};
    use lince_ailuros::project::{Artifact, Built, DebugElf, FirmwareMode, Image};
    use lince_ailuros_project::connectors;
    use lince_ailuros_project::objects::ObjectKey;
    use lince_ailuros_project::session::Seed;

    /// A controller with its Rust firmware added, as `Define connector` (02) and `Add Rust
    /// firmware` leave it.
    fn project() -> (Session, Controller) {
        use lince_ailuros_project::connectors::{Change, Connector, Exact, Frame, Gender};
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let project = session.project().clone();
        let (design, placed) =
            super::super::super::placements::place_in(&mut session, &project, None, "Head", 1)
                .expect("a placement");
        let ObjectKey::Definition(design) = design.key else {
            panic!("a design")
        };
        let ObjectKey::Placement(slot) = placed[0].key else {
            panic!("a placement")
        };
        let zero = Exact(lince_scene::doc::Decimal {
            mantissa: 0,
            scale: 0,
        });
        let evidence = connectors::Evidence {
            source: "controller datasheet".to_owned(),
            revision: 1,
        };
        let edit = lince_ailuros_project::session::Edit::Connector(Change::Define(Connector {
            design,
            name: "J1".to_owned(),
            gender: Gender::Plug,
            keyed: true,
            mechanics: Default::default(),
            terms: Default::default(),
            frame: Frame {
                origin: [zero; 3],
                turn: [zero; 3],
            },
            contacts: connectors::parse_contacts("1 IO9 gpio; 2 GND return", &evidence)
                .expect("the contacts read"),
        }));
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the connector is defined");
        let controller =
            super::super::add_in(&mut session, slot, &slot.to_string(), "Head").expect("added");
        (session, controller)
    }

    fn sha384(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha384::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// What one finished build replies with: images, ELF, merged map and record, the digests the
    /// record names computed here from the bytes, independently of the code under test.
    fn reply(spec: &JobSpec, controller: &Controller) -> BTreeMap<String, Vec<u8>> {
        let mut outputs: BTreeMap<String, Vec<u8>> = [
            (BOOTLOADER, vec![0xe9, 1]),
            (PARTITION_TABLE, vec![0xaa, 0x50]),
            (APPLICATION, vec![0xe9, 2, 3]),
            (c3::DEBUG_ELF, b"\x7fELF head".to_vec()),
            (c3::MERGED, {
                let mut map = vec![0xff; 0x10003];
                map[..2].copy_from_slice(&[0xe9, 1]);
                map[0x8000..0x8002].copy_from_slice(&[0xaa, 0x50]);
                map[0x10000..].copy_from_slice(&[0xe9, 2, 3]);
                map
            }),
        ]
        .into_iter()
        .map(|(name, bytes)| (name.to_owned(), bytes))
        .collect();
        let image = |path: &str, offset| Image {
            offset,
            path: path.to_owned(),
            sha384: sha384(&outputs[path]),
        };
        let record = Record {
            schema: record::SCHEMA.to_owned(),
            project: spec.settings["project"].as_str().unwrap().to_owned(),
            revision: None,
            placement: controller.placement.clone(),
            folder: controller.folder.clone(),
            sources: spec.read.clone(),
            steps: vec![Step {
                capability: c3::BUILD_CAPABILITY.to_owned(),
                version: Some("1.93.0".to_owned()),
                skipped: None,
            }],
            artifact: Artifact {
                version: 1,
                mode: FirmwareMode::Workflow,
                chip: "esp32c3".into(),
                idf: "esp-hal-1.0.0".into(),
                flash_bytes: 4 * 1024 * 1024,
                source_sha384: "s".into(),
                bindings_sha384: "b".into(),
                target: "riscv32imc-unknown-none-elf".into(),
                images: vec![
                    image(BOOTLOADER, 0),
                    image(PARTITION_TABLE, 0x8000),
                    image(APPLICATION, 0x10000),
                ],
                build: Some(Built {
                    locked: c3::Locked {
                        toolchain: "1.93.0".into(),
                        target: "riscv32imc-unknown-none-elf".into(),
                        lockfile_sha384: "l".into(),
                        profile: "release".into(),
                        features: vec!["wired".into()],
                    },
                    compiler: "rustc version 1.93.0".into(),
                    debug_elf: DebugElf {
                        path: c3::DEBUG_ELF.into(),
                        sha384: sha384(&outputs[c3::DEBUG_ELF]),
                    },
                    revision: None,
                }),
            },
        };
        outputs.insert("build.json".into(), serde_json::to_vec(&record).unwrap());
        outputs
    }

    /// Ailuros 14, Build target, on a builder's own controller: the job freezes every kept source
    /// of the firmware project (Cargo.toml, Cargo.lock, rust-toolchain.toml, the linker
    /// configuration, the approved dependency revisions, the sources and the pin map) by digest
    /// and carries exactly those bytes, with the project's identity. A carried source that is not
    /// the frozen one runs nothing. The reply lands as derived members under `build/`, each naming
    /// the sources it was built from, the record linked to the project and every source digest,
    /// and the Target build result stays current. A source writing a password is refused before
    /// any job.
    #[test]
    fn firmware_build_target_keeps_the_build_linked_to_the_project_and_no_credential() {
        let (mut session, controller) = project();
        let job = spec(&session, &controller).expect("a build");
        assert_eq!(job.kind, JobKind::CargoBuild);
        for kept in [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            "requirements/dependencies.json",
            "src/main.rs",
            "pins.json",
        ] {
            let path = controller.path(kept);
            assert_eq!(
                job.read.get(&path),
                session.sources().get(&path).map(|s| &s.digest),
                "{kept} is kept and frozen at its staged digest"
            );
        }
        assert_eq!(job.settings["project"], session.project().to_string());
        let (frozen_controller, files) = frozen(&job).expect("the carried bytes are frozen");
        assert_eq!(frozen_controller, controller);
        assert_eq!(files.len(), job.read.len());
        let mut altered = job.clone();
        altered.settings["files"][controller.path("src/main.rs")] =
            serde_json::json!("fn main() {}");
        assert!(frozen(&altered).unwrap_err().contains("nothing was run"));

        // The reply lands: the members of `build/`, derived from the frozen sources.
        let before = super::super::sources_now(&session, &controller);
        let outputs = reply(&job, &controller);
        let (record, members) =
            members(&controller, &sources(&session, &controller), &outputs).expect("kept");
        stage(&mut session, &record, members).expect("staged");
        let outputs_kept = [
            "head.bin",
            "bootloader.bin",
            "partition-table.bin",
            "head.elf",
            "firmware.bin",
            "build.json",
        ];
        for kept in outputs_kept {
            let staged = session
                .sources()
                .get(&controller.path(&format!("build/{kept}")))
                .unwrap_or_else(|| panic!("build/{kept} is kept"));
            assert_eq!(staged.role, lince_ailuros_package::Role::Derived, "{kept}");
        }
        let kept = Record::read(session.bytes_of(&controller.path(record::FILE)).unwrap())
            .expect("the record reads back");
        assert_eq!(kept.project, session.project().to_string());
        assert_eq!(kept.sources, job.read);
        assert!(kept.line().contains("head.bin at 0x10000"), "{}", kept.line());
        // The outputs are not sources: the result stays current and a rebuild reads the same.
        assert_eq!(super::super::sources_now(&session, &controller), before);
        assert_eq!(spec(&session, &controller).unwrap().read, job.read);

        super::super::stage_in(
            &mut session,
            vec![(
                controller.path("src/wifi.rs"),
                b"pub const WIFI_PASSWORD: &str = \"hunter2\";\n".to_vec(),
            )],
            "Edit",
        )
        .unwrap();
        let refused = spec(&session, &controller).unwrap_err();
        assert!(refused.contains("src/wifi.rs line 1 writes a password"), "{refused}");
    }

    /// Ailuros 14, emulation apart from the target build, on a builder's own controller: `Build
    /// for emulation` freezes only the toolchain pin and the controller's portable sources, as
    /// their own job. Its reply is staged as `build/emulation.elf` and `build/emulation.json`,
    /// derived from exactly those sources, beside and never in place of the target build's
    /// members. The program here is the bench image, built independently from the same
    /// `sample.rs`; its run reproduces `01 00 55 05` then `02 00 aa 0a` on two Laboratory devices.
    /// The project circuit then runs that RV32I program, not the C3 image.
    #[test]
    fn firmware_emulation_build_keeps_the_rv32i_program_apart_from_the_target() {
        let (mut session, controller) = project();
        let job = emulation_spec(&session, &controller).expect("an emulation build");
        assert_eq!(Purpose::of(&job), Purpose::Emulation);
        let read: Vec<&str> = job.read.keys().map(String::as_str).collect();
        let mut wanted: Vec<String> =
            emulation::INPUTS.iter().map(|p| controller.path(p)).collect();
        wanted.sort();
        assert_eq!(read, wanted.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(Purpose::of(&spec(&session, &controller).unwrap()), Purpose::Target);
        let (_, files) = frozen(&job).expect("frozen");

        let elf = lince_ailuros::project::counter::ELF.to_vec();
        let reproduced = emulation::reproduce(&elf);
        assert!(
            reproduced.as_ref().is_ok_and(|said| said.contains("01 00 55 05 then 02 00 aa 0a")),
            "{reproduced:?}"
        );
        let record = record::Emulation {
            schema: record::EMULATION_SCHEMA.to_owned(),
            project: session.project().to_string(),
            revision: None,
            placement: controller.placement.clone(),
            folder: controller.folder.clone(),
            sources: job.read.clone(),
            step: Step {
                capability: c3::BUILD_CAPABILITY.to_owned(),
                version: Some("1.93.0".to_owned()),
                skipped: None,
            },
            target: emulation::TARGET.to_owned(),
            elf_sha384: record::digest(&elf),
            uses: lince_ailuros::project::counter::bindable(&elf).expect("in the subset"),
            reproduced,
        };
        let outputs: BTreeMap<String, Vec<u8>> = [
            ("image.bin".to_owned(), elf.clone()),
            ("build.json".to_owned(), serde_json::to_vec(&record).unwrap()),
        ]
        .into_iter()
        .collect();
        let before = super::super::sources_now(&session, &controller);
        let (kept, members) =
            emulation_members(&controller, &sources(&session, &controller), &outputs)
                .expect("kept");
        let inputs: Vec<String> = kept.sources.keys().cloned().collect();
        stage_all(&mut session, &inputs, "test emulation build", members).expect("staged");
        let program = &session.sources()[&controller.path("build/emulation.elf")];
        assert_eq!(program.role, lince_ailuros_package::Role::Derived);
        assert_eq!(program.bytes, elf);
        assert!(session.bytes_of(&controller.path("build/head.elf")).is_none());
        let read_back = record::Emulation::read(
            session.bytes_of(&controller.path(record::EMULATION_FILE)).unwrap(),
        )
        .unwrap();
        let digests: BTreeMap<String, String> =
            files.iter().map(|(p, b)| (p.clone(), sha256_hex(b))).collect();
        assert_eq!(read_back.sources, digests);
        assert_eq!(super::super::sources_now(&session, &controller), before);
    }

    /// Ailuros 14, host tests apart from every other result, on a builder's own controller: `Run
    /// host tests` freezes the toolchain pin and the controller's portable sources as their own
    /// job, which adopts only a record. The record is built the way a run builds it, from a
    /// harness report read by the reviewed adapter's own parser: each test by its full name and
    /// whether it passed. It is staged as `build/host-tests.json`, derived from exactly those
    /// sources, beside and never in place of a build; a failing test is kept as a failure, and a
    /// host test changes no source, so every other result stays current.
    #[test]
    fn firmware_host_tests_keep_each_test_and_its_verdict_apart_from_the_builds() {
        let (mut session, controller) = project();
        let job = host_tests_spec(&session, &controller).expect("a host-test run");
        assert_eq!(Purpose::of(&job), Purpose::HostTests);
        assert_eq!(job.expect, ["build.json"], "no image is expected of a test run");
        let emulated = emulation_spec(&session, &controller).unwrap();
        assert_eq!(job.read, emulated.read, "the same portable sources, frozen the same way");
        assert_eq!(job.settings["purpose"], "host-tests");
        let (frozen_controller, files) = frozen(&job).expect("frozen");
        assert_eq!(frozen_controller, controller);

        // The harness's own words for the controller's three tests, one of them failing.
        let report = b"running 3 tests\n\
                       test control::tests::stops_when_stale ... ok\n\
                       test driver::tests::the_same_logic_runs_on_a_recorded_board ... ok\n\
                       test sample::tests::sample_boundaries ... FAILED\n\
                       \n\
                       test result: FAILED. 2 passed; 1 failed; 0 ignored\n";
        let tests = lince_worker::tool::cargo::test_results(report);
        let ran = c3::chain::Ran {
            capability: "cargo.test".to_owned(),
            version: Some("1.93.0".to_owned()),
            held: Vec::new(),
            diagnostics: Vec::new(),
            skipped: None,
        };
        let record = host_record(&controller, &job.settings, &files, &ran, tests);
        let outputs: BTreeMap<String, Vec<u8>> =
            [("build.json".to_owned(), serde_json::to_vec(&record).unwrap())]
                .into_iter()
                .collect();
        let before = super::super::sources_now(&session, &controller);
        let (kept, members) =
            host_members(&controller, &sources(&session, &controller), &outputs).expect("kept");
        let inputs: Vec<String> = kept.sources.keys().cloned().collect();
        stage_all(&mut session, &inputs, "test host tests", members).expect("staged");
        let staged = &session.sources()[&controller.path(record::HOST_TESTS_FILE)];
        assert_eq!(staged.role, lince_ailuros_package::Role::Derived);
        let read_back = record::HostTests::read(&staged.bytes).unwrap();
        assert_eq!(read_back.project, session.project().to_string());
        assert_eq!(read_back.sources, job.read, "linked to every source it read");
        assert_eq!(
            read_back.tests,
            [
                ("control::tests::stops_when_stale".to_owned(), true),
                (
                    "driver::tests::the_same_logic_runs_on_a_recorded_board".to_owned(),
                    true
                ),
                ("sample::tests::sample_boundaries".to_owned(), false),
            ]
        );
        assert!(!read_back.passed());
        assert!(read_back.line().starts_with("2 passed, 1 failed"), "{}", read_back.line());
        // Nothing of a build is made or replaced, and the sources read the same.
        for absent in ["build/head.elf", "build/build.json", "build/emulation.elf"] {
            assert!(session.bytes_of(&controller.path(absent)).is_none(), "{absent}");
        }
        assert_eq!(super::super::sources_now(&session, &controller), before);
        assert_eq!(host_tests_spec(&session, &controller).unwrap().read, job.read);
        // Another controller's record is never staged here.
        let other = Controller {
            placement: "elsewhere".to_owned(),
            folder: controller.folder.clone(),
        };
        assert!(host_members(&other, &sources(&session, &controller), &outputs).is_err());
    }
}
