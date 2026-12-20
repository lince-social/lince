//! The injected computation seam: what a job is, what it may cost, and where a late reply lands.
//!
//! The session never spawns a process. It describes a job ([`JobSpec`]), shows what would happen
//! before anything starts ([`Plan`]), and hands the spec to an injected [`Jobs`] runner which the
//! interface composes from granted storage, reviewed tool adapters and device services. That is
//! what keeps this crate testable headless, and it is also what makes *unavailable* the default
//! answer rather than an afterthought: [`NoJobs`] is a complete implementation that reports every
//! kind unavailable, and a clean installation with no providers uses it.
//!
//! **Inputs are frozen before dispatch.** [`JobSpec::read`] is a source path to digest map, fixed
//! at the moment the job is described, and [`read_digest`] is a stable digest over it. A reply
//! carries that digest back ([`Running::read_digest`]), so a result is attached to the inputs that
//! actually ran and never to whatever the project holds when it arrives.
//!
//! **A late reply can never replace a newer result.** [`Ledger`] is
//! [`lince_incremental::products::Heads`] over the job targets: a target's source has a
//! generation, a job captures it when it starts, and a reply offered against a superseded
//! generation is kept in the older lane — inspectable against its own inputs, never current. That
//! is [`Landed::Superseded`], and it is the whole mechanism; there is no second one.
//!
//! **Bounds.** `lince-worker` admits at most `launcher::MAX_INPUTS` input handles, currently 32,
//! and allows `launcher::CANCELLATION_BUDGET`, currently 250 ms, for a child and its descendants
//! to terminate. This crate does not depend on the worker, so it restates 32 as
//! [`Budget::MAX_INPUTS`] and refuses an over-expanded input set *before* dispatch
//! ([`check_inputs`]), naming the excess paths. For a larger library or a locked firmware build
//! the caller prepares a bounded input set holding only the reviewed dependency closure.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_incremental::ContentHasher;
use lince_incremental::products::{Heads, Placed, ProductKey};

use crate::objects::ObjectRef;
use crate::{Error, ProjectId};

pub use crate::session::Capability;

/// The domain of [`read_digest`]: a read set digest never collides with a product key.
const READ_DOMAIN: &str = "lince-ailuros-project 2026-12-16 job read set";
/// The domain of a landed reply's key.
const REPLY_DOMAIN: &str = "lince-ailuros-project 2026-12-16 job reply";

/// Everything a job needs before it starts, and nothing that changes while it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct JobSpec {
    /// What is being computed.
    pub kind: JobKind,
    /// The frozen read set: source path -> digest.
    pub read: BTreeMap<String, String>,
    /// The settings of this run: solver tolerances, stimuli, target, options.
    pub settings: serde_json::Value,
    /// The outputs the caller will adopt, by name. Anything else a runner returns is diagnostic.
    pub expect: Vec<&'static str>,
    /// Time, memory, cores and input handles this run may use.
    pub limits: Budget,
}

impl JobSpec {
    /// A spec with the per-kind budget and the kind's usual outputs.
    pub fn new(
        kind: JobKind,
        read: BTreeMap<String, String>,
        settings: serde_json::Value,
    ) -> JobSpec {
        JobSpec {
            kind,
            read,
            settings,
            expect: kind.outputs().to_vec(),
            limits: Budget::for_kind(kind),
        }
    }

    /// The stable digest of the frozen read set.
    pub fn read_digest(&self) -> String {
        read_digest(&self.read)
    }
}

/// Every computation the session can describe. A kind that no runner here serves is still a kind:
/// it is reported unavailable, with the reason, rather than being absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobKind {
    /// The bundled operating-point solve over the native circuit graph.
    NativeDc,
    /// The bundled time-domain solve over the native circuit graph.
    NativeTransient,
    /// The bundled workbench evaluation: As wired against As drawn.
    NativeBench,
    /// KiCad's own electrical rules check, through the reviewed CLI adapter.
    KicadErc,
    /// KiCad's own netlist export, through the reviewed CLI adapter.
    KicadNetlist,
    /// An ngspice deck, through the reviewed CLI adapter.
    Ngspice,
    /// A firmware build with the pinned Rust toolchain.
    CargoBuild,
    /// Icarus Verilog simulation of the logic sources.
    IcarusSimulate,
    /// Logic synthesis for the selected device.
    Synthesize,
    /// A mesh of the selected solids.
    Mesh,
    /// A steady-state heat solve.
    SteadyHeat,
    /// A time-dependent heat solve.
    TransientHeat,
    /// A linear-elastic structural solve.
    Elasticity,
    /// A rigid-body motion solve.
    Motion,
    /// Generation of the selected manufacturing delivery.
    FabricationExport,
    /// Independent readback of a manufacturing delivery.
    FabricationReadback,
    /// Co-simulation with an FMU.
    Fmi,
}

/// Every kind, in declaration order. [`NoJobs`] reports one capability per entry.
pub const KINDS: [JobKind; 17] = [
    JobKind::NativeDc,
    JobKind::NativeTransient,
    JobKind::NativeBench,
    JobKind::KicadErc,
    JobKind::KicadNetlist,
    JobKind::Ngspice,
    JobKind::CargoBuild,
    JobKind::IcarusSimulate,
    JobKind::Synthesize,
    JobKind::Mesh,
    JobKind::SteadyHeat,
    JobKind::TransientHeat,
    JobKind::Elasticity,
    JobKind::Motion,
    JobKind::FabricationExport,
    JobKind::FabricationReadback,
    JobKind::Fmi,
];

impl JobKind {
    /// The capability id of this kind: the same string a [`Capability`] and an
    /// [`Error::Unavailable`] carry.
    pub fn id(self) -> &'static str {
        match self {
            JobKind::NativeDc => "job.native-dc",
            JobKind::NativeTransient => "job.native-transient",
            JobKind::NativeBench => "job.native-bench",
            JobKind::KicadErc => "job.kicad-erc",
            JobKind::KicadNetlist => "job.kicad-netlist",
            JobKind::Ngspice => "job.ngspice",
            JobKind::CargoBuild => "job.cargo-build",
            JobKind::IcarusSimulate => "job.icarus-simulate",
            JobKind::Synthesize => "job.synthesize",
            JobKind::Mesh => "job.mesh",
            JobKind::SteadyHeat => "job.steady-heat",
            JobKind::TransientHeat => "job.transient-heat",
            JobKind::Elasticity => "job.elasticity",
            JobKind::Motion => "job.motion",
            JobKind::FabricationExport => "job.fabrication-export",
            JobKind::FabricationReadback => "job.fabrication-readback",
            JobKind::Fmi => "job.fmi",
        }
    }

    /// The model this kind evaluates, as [`Plan::model`] shows it before anything starts.
    pub fn model(self) -> &'static str {
        match self {
            JobKind::NativeDc | JobKind::NativeTransient => "native circuit graph",
            JobKind::NativeBench => "native workbench: as wired and as drawn",
            JobKind::KicadErc | JobKind::KicadNetlist => "KiCad schematic",
            JobKind::Ngspice => "SPICE deck",
            JobKind::CargoBuild => "firmware crate for the selected board profile",
            JobKind::IcarusSimulate | JobKind::Synthesize => "SystemVerilog sources",
            JobKind::Mesh => "solid geometry",
            JobKind::SteadyHeat | JobKind::TransientHeat => "thermal model",
            JobKind::Elasticity => "linear-elastic model",
            JobKind::Motion => "rigid-body model",
            JobKind::FabricationExport | JobKind::FabricationReadback => "manufacturing delivery",
            JobKind::Fmi => "FMU co-simulation model",
        }
    }

    /// The outputs this kind usually produces, which [`JobSpec::new`] puts in `expect`.
    pub fn outputs(self) -> &'static [&'static str] {
        match self {
            JobKind::NativeDc => &["operating-point.json"],
            JobKind::NativeTransient => &["waveforms.csv", "events.json"],
            JobKind::NativeBench => &["as-wired.json", "as-drawn.json"],
            JobKind::KicadErc => &["erc.json"],
            JobKind::KicadNetlist => &["netlist.net"],
            // `ngspice.batch` declares one output: its `print` block, captured from standard output.
            JobKind::Ngspice => &["print.txt"],
            JobKind::CargoBuild => &["image.bin", "build.json"],
            JobKind::IcarusSimulate => &["trace.vcd", "log.txt"],
            JobKind::Synthesize => &["netlist.json", "timing.json"],
            JobKind::Mesh => &["mesh.bin", "quality.json"],
            JobKind::SteadyHeat | JobKind::TransientHeat => &["field.bin", "summary.json"],
            JobKind::Elasticity => &["displacement.bin", "summary.json"],
            JobKind::Motion => &["trajectory.csv", "reactions.json"],
            JobKind::FabricationExport => &["delivery.zip", "index.json"],
            JobKind::FabricationReadback => &["readback.json"],
            JobKind::Fmi => &["results.csv", "log.txt"],
        }
    }

    /// Whether the required functionality is packaged with Lince.
    ///
    /// A native kind needs no external provider, so it is unavailable only when its isolation or
    /// a required input is missing. Every other kind needs a reviewed tool adapter and a selected
    /// local installation, verified against a reference.
    pub fn native(self) -> bool {
        matches!(
            self,
            JobKind::NativeDc
                | JobKind::NativeTransient
                | JobKind::NativeBench
                | JobKind::Mesh
                | JobKind::SteadyHeat
                | JobKind::TransientHeat
                | JobKind::Elasticity
                | JobKind::Motion
        )
    }

    /// The external tool this kind invokes, when it invokes one.
    pub fn tool(self) -> Option<&'static str> {
        match self {
            JobKind::KicadErc | JobKind::KicadNetlist => Some("kicad-cli"),
            JobKind::Ngspice => Some("ngspice"),
            JobKind::CargoBuild => Some("cargo"),
            JobKind::IcarusSimulate => Some("iverilog"),
            JobKind::Synthesize => Some("yosys"),
            JobKind::FabricationExport | JobKind::FabricationReadback => Some("ipc2581"),
            JobKind::Fmi => Some("fmi"),
            _ => None,
        }
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Time, memory, cores and input handles one run may use.
///
/// A missing limit is not a generous limit: a job whose isolation cannot be constrained is
/// reported unavailable, which is why `max_inputs` has no "unlimited" value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// The most resident bytes the run may use.
    pub memory_bytes: u64,
    /// The most cores it may occupy.
    pub cores: u32,
    /// The wall-clock milliseconds after which it is cancelled.
    pub wall_ms: u64,
    /// The most input handles it may be given.
    pub max_inputs: usize,
}

impl Budget {
    /// The most input handles any run may be given, restating `lince-worker`'s
    /// `launcher::MAX_INPUTS`. A larger set is refused before dispatch by [`check_inputs`].
    pub const MAX_INPUTS: usize = 32;

    /// The milliseconds a cancelled run and its descendants have to terminate, restating
    /// `lince-worker`'s `launcher::CANCELLATION_BUDGET`. A run still alive after it is a failure
    /// of the adapter, not a slow job.
    pub const CANCELLATION_MS: u64 = 250;

    /// 1 GiB, two cores, 30 s, 32 input handles: what an interactive check is allowed.
    pub const DEFAULT: Budget = Budget {
        memory_bytes: 1 << 30,
        cores: 2,
        wall_ms: 30_000,
        max_inputs: Budget::MAX_INPUTS,
    };

    /// The ceiling for one kind.
    ///
    /// | Group | Memory | Cores | Wall |
    /// | --- | --- | --- | --- |
    /// | Native circuit and bench solves | 512 MiB | 1 | 10 s |
    /// | KiCad CLI checks and exports | 1 GiB | 1 | 60 s |
    /// | ngspice, Icarus and FMI | 2 GiB | 2 | 120 s |
    /// | Meshing and field solves | 4 GiB | 4 | 300 s |
    /// | Firmware build and synthesis | 8 GiB | 8 | 900 s |
    /// | Fabrication export and readback | 2 GiB | 2 | 120 s |
    ///
    /// `max_inputs` is [`Budget::MAX_INPUTS`] for every kind: the bound belongs to the launcher,
    /// not to the job, and a caller that needs more must narrow its dependency closure instead.
    pub fn for_kind(kind: JobKind) -> Budget {
        let (memory_bytes, cores, wall_ms) = match kind {
            JobKind::NativeDc | JobKind::NativeTransient | JobKind::NativeBench => {
                (512 << 20, 1, 10_000)
            }
            JobKind::KicadErc | JobKind::KicadNetlist => (1 << 30, 1, 60_000),
            JobKind::Ngspice | JobKind::IcarusSimulate | JobKind::Fmi => (2 << 30, 2, 120_000),
            JobKind::Mesh
            | JobKind::SteadyHeat
            | JobKind::TransientHeat
            | JobKind::Elasticity
            | JobKind::Motion => (4u64 << 30, 4, 300_000),
            JobKind::CargoBuild | JobKind::Synthesize => (8u64 << 30, 8, 900_000),
            JobKind::FabricationExport | JobKind::FabricationReadback => (2 << 30, 2, 120_000),
        };
        Budget {
            memory_bytes,
            cores,
            wall_ms,
            max_inputs: Budget::MAX_INPUTS,
        }
    }
}

impl Default for Budget {
    fn default() -> Budget {
        Budget::DEFAULT
    }
}

/// A stable digest over a frozen read set, so a reply can be matched to its inputs.
///
/// The digest covers the number of entries and then each path and digest in sorted order, each
/// length-prefixed, in a named domain. Two read sets with the same pairs always produce the same
/// string; a read set with one more file, or one changed digest, never does.
pub fn read_digest(read: &BTreeMap<String, String>) -> String {
    let mut hasher = ContentHasher::new(READ_DOMAIN);
    hasher.u64(read.len() as u64);
    for (path, digest) in read {
        hasher.str(path).str(digest);
    }
    hasher.finish().to_hex()
}

/// The most files one tree input may hold, restating `lince_ailuros::project::c3::TREE_FILES`:
/// a firmware project's tree travels to its Cargo jobs as one input, so this is its whole bound.
pub const TREE_FILES: usize = 256;

/// Refuse an over-expanded input set before dispatch, naming the excess.
///
/// The excess is the paths beyond `limits.max_inputs` in sorted order, so a builder sees exactly
/// which files to remove from the closure rather than a bare count.
///
/// **A tree is one input.** When `settings["tree"]` names a folder, the read set is that folder's
/// tree, which travels as one input bounded at [`TREE_FILES`] files rather than
/// [`Budget::MAX_INPUTS`] handles. Every path must lie under the folder; one outside it is
/// refused by name, never admitted beside the tree. The read set keeps one digest per file, so
/// a result stays current file by file.
pub fn check_inputs(spec: &JobSpec) -> Result<(), Error> {
    if let Some(tree) = spec.settings.get("tree") {
        return check_tree(spec, tree);
    }
    let allowed = spec.limits.max_inputs.min(Budget::MAX_INPUTS);
    refuse_excess(spec, allowed, "input handles")
}

/// [`check_inputs`] for a spec whose `settings["tree"]` is given.
fn check_tree(spec: &JobSpec, tree: &serde_json::Value) -> Result<(), Error> {
    let folder = tree
        .as_str()
        .map(|folder| folder.trim_end_matches('/'))
        .filter(|folder| {
            !folder.is_empty()
                && !folder.starts_with('/')
                && folder
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")
                && !folder.chars().any(char::is_control)
        })
        .ok_or_else(|| {
            Error::Refused(format!(
                "{} names the tree {tree}, which is not a package folder",
                spec.kind.id()
            ))
        })?;
    let prefix = format!("{folder}/");
    let outside: Vec<&str> = spec
        .read
        .keys()
        .filter(|path| !path.starts_with(&prefix) || path.len() == prefix.len())
        .map(String::as_str)
        .collect();
    if !outside.is_empty() {
        return Err(Error::Refused(format!(
            "{} reads the tree {prefix} as one input, and {} lie outside it: {}",
            spec.kind.id(),
            outside.len(),
            outside.join(", ")
        )));
    }
    refuse_excess(spec, TREE_FILES, &format!("files in the tree {prefix}"))
}

/// Refuse a read set of more than `allowed` entries, naming the excess in sorted order.
fn refuse_excess(spec: &JobSpec, allowed: usize, what: &str) -> Result<(), Error> {
    if spec.read.len() <= allowed {
        return Ok(());
    }
    let excess: Vec<&str> = spec
        .read
        .keys()
        .skip(allowed)
        .map(String::as_str)
        .collect();
    Err(Error::Refused(format!(
        "{} declares {} {what} but at most {allowed} are admitted; remove {} from the reviewed \
         closure: {}",
        spec.kind.id(),
        spec.read.len(),
        excess.len(),
        excess.join(", ")
    )))
}

/// What `plan` shows before anything starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// What is being computed.
    pub kind: JobKind,
    /// The model it evaluates.
    pub model: String,
    /// The input paths, in sorted order.
    pub inputs: Vec<String>,
    /// The external tool this run would invoke, with its version and self-test state.
    pub tool: Option<Tool>,
    /// The outputs that would be adopted.
    pub outputs: Vec<&'static str>,
    /// Time, memory, cores and input handles it may use.
    pub limits: Budget,
    /// Present and non-empty means the job is unavailable; each string names one missing
    /// capability.
    pub unavailable: Vec<String>,
}

impl Plan {
    /// Whether this plan may be started.
    pub fn available(&self) -> bool {
        self.unavailable.is_empty()
    }
}

/// An external tool a job would invoke.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// The adapter id, such as `kicad-cli` or `ngspice`.
    pub id: &'static str,
    /// The version the local installation reports; `None` when it has not been asked.
    pub version: Option<String>,
    /// Where the installation came from, as the Tools view recorded it.
    pub provider: Option<String>,
    /// Whether this installation has passed its reference self-test. A Cargo lockfile entry, or a
    /// version string, earns no approval on its own.
    pub self_tested: bool,
}

/// The injected computation seam.
///
/// An implementation is given immutable staged inputs and returns diagnostics and staged
/// artifacts. It never executes a command, plugin, build script or model on open, and only the
/// session may propose adopting what it returns.
pub trait Jobs {
    /// Which kinds this runner can serve, and why not.
    fn capabilities(&self) -> Vec<Capability>;
    /// Stable identity for an external provider. Never include a local path or grant.
    /// Changing it invalidates reuse and prevents an outstanding job from landing.
    fn provider_key(&self, _kind: JobKind) -> Option<String> {
        None
    }
    /// Dispatch against immutable staged inputs. Never executes a command, plugin, build script or
    /// model on open.
    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error>;
    /// Ask a run to stop. The lease is returned whether or not the run had finished.
    fn cancel(&self, running: &Running) -> Result<(), Error>;
}

/// A runner with no providers at all: every kind unavailable, every dispatch refused.
///
/// This is what a clean installation and the headless tests use. It exists so that "report that
/// job unavailable" is the default behaviour of the whole crate rather than a branch somebody has
/// to remember to write: with no runner configured, `plan` still describes the job, `check` still
/// reports its checks [`crate::check::Status::Unrun`], and nothing claims a verdict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoJobs;

impl Jobs for NoJobs {
    fn capabilities(&self) -> Vec<Capability> {
        KINDS
            .into_iter()
            .map(|kind| Capability {
                id: kind.id(),
                available: false,
                reason: Some(match kind.tool() {
                    Some(tool) => format!("no reviewed {tool} adapter is configured here"),
                    None => "no job runner is configured for this session".to_owned(),
                }),
            })
            .collect()
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        Err(Error::Unavailable {
            capability: spec.kind.id(),
            reason: "no job runner is configured for this session".to_owned(),
        })
    }

    fn cancel(&self, _running: &Running) -> Result<(), Error> {
        Ok(())
    }
}

/// A dispatched run: its id, what it computes and the inputs it froze.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Running {
    /// The runner's id for this run. Unique within one runner.
    pub id: u64,
    /// What it computes.
    pub kind: JobKind,
    /// [`read_digest`] of the frozen read set it was dispatched with.
    pub read_digest: String,
}

/// A finished run and what it produced.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    /// The run this answers.
    pub running: Running,
    /// What became of it.
    pub outcome: Outcome,
}

/// What became of a run.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It produced outputs. Only the names in [`JobSpec::expect`] are adopted.
    Completed {
        /// The staged artifacts by name.
        outputs: BTreeMap<String, Vec<u8>>,
        /// Everything the runner reported, in order.
        diagnostics: Vec<String>,
        /// The tool that produced them, when one was invoked.
        tool: Option<Tool>,
    },
    /// It ran and failed. The last good result stays current.
    Failed(String),
    /// It was cancelled. Nothing is adopted.
    Cancelled,
    /// It never started: a provider, isolation or device was missing.
    Unavailable(String),
}

impl Outcome {
    /// The outputs, when there are any to adopt.
    pub fn outputs(&self) -> Option<&BTreeMap<String, Vec<u8>>> {
        match self {
            Outcome::Completed { outputs, .. } => Some(outputs),
            _ => None,
        }
    }

    /// Why nothing is adopted, for an outcome that adopts nothing.
    pub fn refusal(&self) -> Option<String> {
        match self {
            Outcome::Completed { .. } => None,
            Outcome::Failed(detail) => Some(format!("the run failed: {detail}")),
            Outcome::Cancelled => Some("the run was cancelled".to_owned()),
            Outcome::Unavailable(detail) => Some(format!("the run never started: {detail}")),
        }
    }
}

/// Where a delivered reply went.
#[derive(Clone, Debug, PartialEq)]
pub enum Landed {
    /// Attached as the current result for its inputs.
    Current {
        /// The saved result.
        result: ObjectRef,
    },
    /// Attached to its own inputs, which are no longer current. Inspectable, and it does not
    /// replace the newer result.
    Superseded {
        /// The saved result, kept against the inputs that produced it.
        result: ObjectRef,
        /// The target as it stands now. When a newer result has landed this is that result;
        /// otherwise it is the target itself, whose current generation has no result yet.
        newer: ObjectRef,
    },
    /// Dropped: nothing reads these inputs any more, or the reply carried nothing to adopt.
    Stale {
        /// Why nothing was attached.
        reason: String,
    },
}

/// What the ledger remembers about a dispatched run until its reply arrives.
#[derive(Clone, Debug)]
struct Pending {
    /// Frozen run identity and settings, including the selected provider.
    running: Running,
    settings: String,
    /// The internal target id of the object this run produces a result for.
    target: u64,
    /// The source generation of that target when the run started.
    captured: u64,
    /// The experiment id this result belongs to, for [`crate::objects::ObjectKey::Result`].
    experiment: String,
    /// The outputs the caller said it would adopt. A reply missing one of them is malformed and
    /// publishes nothing.
    expect: Vec<&'static str>,
}

/// Where results land, and what prevents a late one from replacing a newer one.
///
/// A target is an [`ObjectRef`] whose results this ledger keeps — an experiment, a check, a
/// delivery. [`Ledger::advance`] records that a target's source changed;
/// [`Ledger::start`] captures the generation a run sees; [`Ledger::land`] offers the reply
/// against that captured generation through [`Heads`], which places it in the current lane only
/// when nothing has moved since.
///
/// `Heads` is keyed by a `Copy` target, and an [`ObjectRef`] is not `Copy`, so the ledger interns
/// each target to a `u64` and keeps the reverse map. That is the only difference from holding a
/// `Heads<ObjectRef>` directly.
#[derive(Debug)]
pub struct Ledger {
    project: ProjectId,
    heads: Heads<u64>,
    targets: BTreeMap<u64, ObjectRef>,
    ids: BTreeMap<ObjectRef, u64>,
    pending: BTreeMap<u64, Pending>,
    results: BTreeMap<ProductKey, ObjectRef>,
    next_target: u64,
}

impl Ledger {
    /// An empty ledger for one project.
    pub fn new(project: ProjectId) -> Ledger {
        Ledger {
            project,
            heads: Heads::new(),
            targets: BTreeMap::new(),
            ids: BTreeMap::new(),
            pending: BTreeMap::new(),
            results: BTreeMap::new(),
            next_target: 0,
        }
    }

    /// The internal id of `target`, assigning one on first sight.
    fn intern(&mut self, target: &ObjectRef) -> u64 {
        if let Some(id) = self.ids.get(target) {
            return *id;
        }
        let id = self.next_target;
        self.next_target += 1;
        self.ids.insert(target.clone(), id);
        self.targets.insert(id, target.clone());
        id
    }

    /// The source behind `target` changed: anything in flight for it can no longer be current.
    ///
    /// Returns the new generation. This is what an accepted edit calls for each object it makes
    /// stale, and what `Session::run` calls before each run starts, so only the newest run of a
    /// target can land current.
    pub fn advance(&mut self, target: &ObjectRef) -> u64 {
        let id = self.intern(target);
        self.heads.advance(id)
    }

    /// The generation a run against `target` would capture now.
    pub fn generation(&self, target: &ObjectRef) -> u64 {
        match self.ids.get(target) {
            Some(id) => self.heads.generation(*id),
            None => 0,
        }
    }

    /// Record that `running` produces a result for `target` under `experiment`, capturing the
    /// target's current generation.
    ///
    /// `spec` fixes the settings and outputs the caller will adopt. A reply missing one is
    /// malformed and publishes nothing.
    ///
    /// Returns the captured generation. A reply for a run that was never started here lands
    /// [`Landed::Stale`], because the ledger cannot say which inputs it answered for.
    pub fn start(
        &mut self,
        running: &Running,
        target: &ObjectRef,
        experiment: &str,
        spec: &JobSpec,
    ) -> u64 {
        let id = self.intern(target);
        let captured = self.heads.generation(id);
        self.pending.insert(
            running.id,
            Pending {
                target: id,
                captured,
                running: running.clone(),
                settings: spec.settings.to_string(),
                experiment: experiment.to_owned(),
                expect: spec.expect.clone(),
            },
        );
        captured
    }

    /// Attach a reply to the inputs that produced it.
    ///
    /// `now_current` is the session's answer to "do the frozen inputs still match the project?".
    /// `false` advances the target's generation first, so the offer certainly lands in the older
    /// lane. A reply that carried nothing to adopt — failed, cancelled or unavailable — publishes
    /// nothing at all and lands [`Landed::Stale`] with the reason, which is what keeps the last
    /// good result readable and keeps a partial output out of the project.
    pub fn land(&mut self, reply: Reply, now_current: bool) -> Landed {
        if self.pending.get(&reply.running.id).is_some_and(|p| p.running != reply.running) {
            return Landed::Stale {
                reason: "the reply does not match the job and inputs dispatched under this id".into(),
            };
        }
        let Some(pending) = self.pending.remove(&reply.running.id) else {
            return Landed::Stale {
                reason: format!(
                    "run {} was not started by this ledger, so its inputs are unknown",
                    reply.running.id
                ),
            };
        };
        if let Some(reason) = reply.outcome.refusal() {
            return Landed::Stale { reason };
        }
        if let Some(outputs) = reply.outcome.outputs() {
            let missing: Vec<&str> = pending
                .expect
                .iter()
                .filter(|name| !outputs.contains_key(**name))
                .copied()
                .collect();
            if !missing.is_empty() {
                return Landed::Stale {
                    reason: format!(
                        "the run produced {} but {} was expected; nothing is published from a \
                         malformed reply",
                        outputs.keys().cloned().collect::<Vec<_>>().join(", "),
                        missing.join(", ")
                    ),
                };
            }
        }
        let Some(target) = self.targets.get(&pending.target).cloned() else {
            return Landed::Stale {
                reason: "the target this run answered for is no longer read".to_owned(),
            };
        };
        let key = reply_key(&pending, &reply);
        let result = match ObjectRef::result(
            &self.project,
            &pending.experiment,
            &key.0.to_hex(),
        ) {
            Ok(result) => result,
            Err(error) => {
                return Landed::Stale {
                    reason: error.to_string(),
                };
            }
        };
        if !now_current && self.heads.generation(pending.target) == pending.captured {
            // An already superseded reply must not invalidate a newer pending job.
            self.heads.advance(pending.target);
        }
        let placed = self.heads.offer(pending.target, pending.captured, key);
        self.results.insert(key, result.clone());
        match placed {
            Placed::Current => Landed::Current { result },
            Placed::Older => {
                let current = self.heads.current(pending.target);
                let newer = current
                    .and_then(|key| self.results.get(&key).cloned())
                    .unwrap_or(target);
                Landed::Superseded { result, newer }
            }
        }
    }

    /// The current result for `target`, when one has landed for its current generation.
    pub fn current(&self, target: &ObjectRef) -> Option<&ObjectRef> {
        let id = self.ids.get(target)?;
        let key = self.heads.current(*id)?;
        self.results.get(&key)
    }

    /// Every earlier result kept for `target`, newest captured generation last.
    ///
    /// These stay inspectable against their own inputs; preserving prior evidence under its
    /// original revision is the point of keeping them.
    pub fn superseded(&self, target: &ObjectRef) -> Vec<&ObjectRef> {
        let Some(id) = self.ids.get(target) else {
            return Vec::new();
        };
        self.heads
            .older(*id)
            .iter()
            .filter_map(|(_, key)| self.results.get(key))
            .collect()
    }

    /// The runs this ledger is still waiting for.
    pub fn in_flight(&self) -> Vec<u64> {
        self.pending.keys().copied().collect()
    }

    /// Forget a run without landing it: the lease was returned and nothing was adopted.
    pub fn forget(&mut self, running: &Running) -> bool {
        self.pending.remove(&running.id).is_some()
    }

    /// The targets this ledger knows, in reference order.
    pub fn targets(&self) -> BTreeSet<&ObjectRef> {
        self.ids.keys().collect()
    }
}

/// Evidence belongs to an individual request. Different settings or captures
/// can yield identical output bytes, even for the same frozen source files.
/// Reuse is decided against the current evidence before starting a new job.
fn reply_key(pending: &Pending, reply: &Reply) -> ProductKey {
    let mut hasher = ContentHasher::new(REPLY_DOMAIN);
    hasher
        .str(&pending.experiment)
        .u64(pending.captured)
        .str(&pending.settings)
        .str(reply.running.kind.id())
        .str(&reply.running.read_digest);
    if let Some(outputs) = reply.outcome.outputs() {
        hasher.u64(outputs.len() as u64);
        for (name, bytes) in outputs {
            hasher.str(name).u64(bytes.len() as u64).bytes(bytes);
        }
    } else {
        hasher.u64(0);
    }
    ProductKey(hasher.finish())
}
