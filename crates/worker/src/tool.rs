//! Reviewed external tool adapters: the only way KiCad, ngspice, Icarus, OpenROAD, Cargo or
//! esptool is allowed to run (Ailuros Authoring, "Choose and qualify tools").
//!
//! A registered Rust method ([`crate::child::Method`]) is a pure function inside an already
//! confined worker; it cannot start a program. A foreign tool is a **different program**, so each
//! supported invocation is declared here as an [`Adapter`] with
//!
//! - **explicit input handles** ([`Adapter::inputs`]), every one of which must be supplied;
//! - **fixed argument construction** ([`Adapter::arguments`]): every word of `argv` is either a
//!   `&'static str` this file wrote or a path under the invocation's own scratch folder. A value
//!   a caller chose is matched against the adapter's closed set and then **thrown away**: the
//!   word that reaches `argv` is the adapter's own static. No caller string is ever pushed;
//! - **required runtime files** ([`Adapter::runtime`]), by role, so a Tools view can say what is
//!   missing instead of failing mid-run;
//! - **resource reservation**: [`run`] takes a [`Lease`](crate::admission::Lease) from the
//!   caller's [`Budget`] before anything is started, and drops it on every path;
//! - **staged outputs** ([`Adapter::outputs`]): a declared name is validated before adoption and
//!   an undeclared file is discarded, never adopted. One declared output may be a **directory**
//!   instead of a file ([`PRODUCES_A_DIRECTORY`] — `cargo.vendor`'s vendored registry and
//!   `cargo.build`'s target directory): a
//!   tree is not something a content store can hold, so it is moved out of staging to the
//!   destination the caller named ([`Invocation::produces_into`]) and a job with no destination
//!   is unavailable rather than producing a tree nobody kept;
//! - **termination of descendants**: see below.
//!
//! # What this module deliberately refuses
//!
//! - **No execution on open.** [`prepare`] builds paths, writes input bytes and assembles `argv`.
//!   It starts no process, reads no configuration file and evaluates no script. Nothing here is
//!   reachable from a file-open path: an opener may ask for an [`Invocation`], but only an
//!   explicit [`run`] starts a program, and only with a provider the builder selected by hand
//!   ([`profile::Profile::select`]).
//! - **No caller text in `argv`.** See [`Invocation::only_fixed_parts`], which a test asserts.
//! - **No degraded run.** Every adapter declares [`Requirement::Confined`]. When the kernel did
//!   not hold a limit the job is [`Outcome2::Unavailable`], naming the holds; it is never run
//!   with the missing limit ignored.
//! - **No partial publication.** On any outcome other than a validated completion, nothing is
//!   handed to the content store and the lease is released. The previously adopted result stays
//!   where it is: this layer only ever adds to the store.
//!
//! # Termination of descendants
//!
//! The adapter adds nothing of its own: [`crate::launcher`] already covers it, and each
//! mechanism is named here so a reviewer can check it.
//!
//! 1. `Command::process_group(0)` puts the tool in its own process group; `Worker::end` sends
//!    `SIGKILL` to that group, so a tool's children die with it.
//! 2. `PR_SET_PDEATHSIG` with `SIGKILL`, set between fork and exec, kills the tool if the thread
//!    that launched it ends first.
//! 3. The cgroup leaf's `cgroup.kill` ends every task in the leaf, including a descendant that
//!    left its process group; `Leaf::remove` then waits for the leaf to empty.
//! 4. A pidfd on the tool itself is signalled when the group kill did not reap it.
//!
//! Only (1), (2) and (4) are available without a delegated cgroup, which is why a missing cgroup
//! is a missing `processes` hold and therefore an unavailable job.
//!
//! # How one tool is dispatched
//!
//! [`run`] builds a [`ToolRequest`](crate::launcher::ToolRequest) and gives it to
//! [`Launcher::run_tool`], which starts **this program's own confining shim**
//! ([`crate::child::exec_tool`]), tells it the program's path, waits for the one confinement
//! report, and only then lets the shim `exec` the reviewed program. Five facts of that path shape
//! every adapter here:
//!
//! - **the tool's working directory is the launcher's staging folder.** The launcher replaces
//!   [`ToolJob::work`](crate::protocol::ToolJob::work) with the folder it made, confines the tool
//!   to it and makes it the working directory, so an [`Arg::Output`] is a **relative** name: the
//!   tool writes it beside itself and the launcher adopts it by hash. An [`Arg::Input`] stays an
//!   absolute path inside this invocation's own read-only input folder, which travels in
//!   [`readable_here`];
//! - **any exit the tool reached completes.** [`Outcome::Failed`] from the launcher means a
//!   signal, a missing program or a shim that would not confine itself. The number the tool
//!   exited with arrives in [`JobResult::Tool`] and is read here, never inferred from a message;
//! - **standard output is captured to a file**, not discarded. [`Adapter::stdout`] and
//!   [`Adapter::stderr`] name the two capture files, and the launcher reads them back bounded by
//!   [`MAX_CAPTURE`]. A capture past that cap is **reported as truncated and never silently
//!   cut**, and [`interpret`] refuses to read a truncated capture as a complete report: a verdict
//!   a Record takes from standard output ([`Adapter::from_stdout`]) is a malformed output then,
//!   not a clean result;
//! - **what the tool may open is declared, by path.** [`Adapter::runtime`] names the dynamic
//!   loader, the library directories, the data files and the helper programs one reviewed
//!   invocation opens; the shim grants read **and execute** over exactly those, and over nothing
//!   else. The program itself the shim adds, and with it the files its own ELF names to start
//!   it — its interpreter and shared objects, one file each ([`loaded_readable`]), which is how a
//!   program from a Nix store starts at all. An under-declared `runtime` shows up as the tool
//!   failing to start, which is the safe direction: the kernel refuses instead of this module
//!   guessing;
//! - **a directory is writable and executable only where a capability declares it.** Staging is
//!   writable and not executable; a declared readable path is readable and executable. The one
//!   exception is an adapter that declares [`Adapter::runs_what_it_writes`] — today `cargo.build`
//!   alone, because a compiler that builds a program and then runs it (a Cargo build script) is a
//!   code-execution tool by definition. It is then given
//!   [`Access::ReadWriteExecute`](crate::landlock::Access::ReadWriteExecute) over **its own
//!   staging folder and nothing else**: a fresh tree, removed when the job ends, with no network,
//!   the same memory, CPU, process and descriptor ceilings, and no path outside that tree and its
//!   declared read-only inputs. The grant is declared in [`RUNS_WHAT_IT_WRITES`], reported in the
//!   Tools view ([`profile::Capability::runs_what_it_writes`]) and in every job's
//!   [`Enforcement`] (`staging: executable, as cargo.build declares`), so no reader has to find
//!   it in the code;
//! - **no network, except where a capability declares one.** Every job runs in a network
//!   namespace with no interfaces. The one exception is a dependency fetch, which has nothing to
//!   fetch from without a network: [`NEEDS_NETWORK`] names it, [`Adapter::needs_network`] is the
//!   one way to ask, the launcher carries it to the shim as one word of its argv
//!   ([`crate::child::NETWORK`], visible in `ps`), and every job's [`Enforcement`] says which it
//!   was (`interfaces: reachable, as cargo.vendor declares`, with
//!   [`Trust::ConfinedWithNetwork`](crate::limits::Trust::ConfinedWithNetwork)). The grant is
//!   **two-sided** and both sides are declared by that one capability: the namespace with
//!   interfaces, and the reviewed system-call exception that admits `socket`, `connect` and
//!   `bind` ([`crate::seccomp::NETWORK_CALLS`]) and keeps every other refusal. Either side alone
//!   leaves the job unable to fetch rather than unconfined. Nothing else about such a job
//!   changes: every other system call `REFUSED` lists ends it exactly as it ends any other job,
//!   and the job's `system calls` hold names the exception and the capability that declared it.
//!
//! # A tool that reads a project tree
//!
//! Most adapters take named input handles: one file per role, written into the invocation's own
//! read-only input folder under the role's name. A compiler does not work that way — Cargo wants a
//! `Cargo.toml` with its `Cargo.lock` and `src/` beside it, and a renamed handle is not a project.
//! The capabilities that need one are listed in [`STAGES_A_TREE`]; their closure is a
//! [`Closure`] tree ([`Closure::add_at`]) and [`prepare_tree`] writes it into the **same**
//! invocation folder with its paths intact, so the tool opens the project it expects and `Drop`
//! still removes every byte of it.
//!
//! Two bounds change with it, and both are stated rather than dropped:
//!
//! - **[`MAX_INPUTS`] does not bound a tree**, because a tree member is a file in a folder and not
//!   a descriptor the launcher passes. [`crate::closure::admit`] bounds it by the file count and
//!   the byte total instead ([`Closure::check_tree`]), counted together with the flat members;
//! - **the adapter may write one member of its own** ([`WRITES_ITS_OWN`]), from a fixed template
//!   here, after the caller's tree is staged. A caller's tree that already holds that path is
//!   refused rather than overwritten, and the one directory such a template names is a declared
//!   read-only path the shim grants, never a word of `argv`.
//!
//! # The disposable copy is inherent
//!
//! The Records ask for KiCad to run "on a disposable copy" of the project. Nothing here can do
//! otherwise: [`prepare`] writes each declared input handle's bytes into an invocation folder of
//! its own, read-only, and `argv` names those paths. **No original directory grant reaches the
//! tool**, there is no path back to the builder's project, and [`Invocation`]'s `Drop` removes
//! the copy. A sibling file the builder never declared cannot be read, because it was never
//! written.
//!
//! # A found violation is not a failure
//!
//! `kicad-cli`'s `--exit-code-violations` makes a non-zero exit the tool's **expected** signal
//! that it found something, not a sign that the tool broke. An adapter that passes it sets
//! [`Adapter::exit_code_violations`]; [`interpret`] then reads a non-zero exit as
//! [`Outcome2::Completed`] carrying the violations as diagnostics **when the declared report
//! validates**, and as [`Outcome2::Failed`] when no readable report came back. Reading it the
//! other way round would turn a found short into an infrastructure error.
//!
//! # An adapter publishes nothing
//!
//! A validated output is **staged for review**, not published. [`run`] hands it to the caller's
//! [`Adopt`] store by hash and returns its name; whether it becomes a delivery is the project
//! session's decision, taken after the independent readback findings are shown. Nothing in this
//! module offers an export, writes into a project or marks a revision.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::admission::Budget;
use crate::child::TOOL_COMMAND;
use crate::closure::{Closure, Limitsx};
use crate::launcher::{
    Cancel, Ending, Input, Launcher, Limit, MAX_CAPTURE, MAX_INPUTS, Outcome, ToolReport,
    ToolRequest,
};
use crate::limits::{Enforcement, Limits, Requirement, Trust};
use crate::protocol::{Job, JobResult, Output, ToolJob};
use crate::staging::{self, Adopt, Adopted};

pub mod cargo;
pub mod elf;
pub mod espflash;
pub mod esptool;
pub mod icarus;
pub mod fpga;
pub mod install;
pub mod kicad;
pub mod ngspice;
pub mod openroad;
pub mod profile;
mod version;

pub use version::prepare_version;

use profile::Provider;

/// Names each invocation's scratch folder in this process.
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// Every limit an [`Enforcement`] names, in its order. Used when no worker ever reported one:
/// then none of them is held.
pub const HOLDS: [&str; 6] = [
    "memory",
    "cpu",
    "processes",
    "files",
    "system calls",
    "network",
];

/// The most bytes one declared output may hold. A larger artifact needs a streaming validator,
/// which no adapter declares yet.
pub const MAX_OUTPUT_BYTES: u64 = 64 * crate::limits::MIB;

/// The dynamic loader and the shared-library directories a dynamically linked program opens
/// before its own first instruction runs. Every adapter's [`Adapter::runtime`] is added to these,
/// and the whole set is what the shim grants read **and execute** over.
///
/// It is an explicit, reviewed list and not a wildcard: there is no pattern, no `PATH` and no
/// "everything under `/usr`". A path this host does not have is simply not granted
/// ([`readable_here`]), which narrows the grant and never widens it; a path the tool needs and no
/// adapter declared shows up as the tool failing to start.
pub const LOADER: [&str; 8] = [
    "/lib/ld-linux-x86-64.so.2",
    "/lib64/ld-linux-x86-64.so.2",
    "/lib/ld-linux-aarch64.so.1",
    "/etc/ld.so.cache",
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
];

/// Where the shim captures a tool's standard output and error output, inside the tool's own
/// working directory. Every adapter uses these two names; a declared output may not take either
/// of them, which [`Launcher::run_tool`] refuses before anything starts.
pub const STDOUT: &str = "stdout.txt";
pub const STDERR: &str = "stderr.txt";

/// One reviewed external invocation. A tool runs only through an adapter declared here: the
/// arguments are built from fixed parts and named input handles, never from caller text, and an
/// output is adopted only after it validates.
#[derive(Clone, Copy)]
pub struct Adapter {
    /// The capability this invocation serves, e.g. "kicad.sch.erc".
    pub id: &'static str,
    /// The executable's expected basename, e.g. "kicad-cli".
    pub program: &'static str,
    /// The versions this adapter was reviewed against.
    pub reviewed: &'static [&'static str],
    /// Every argument, as fixed words and input placeholders. No free text.
    pub arguments: &'static [Arg],
    /// Every input handle this invocation takes, by role, in the order they travel. An
    /// [`Arg::Input`] must name one of these; an input named here but absent from `arguments`
    /// still travels, for a declared script to read it by its own name.
    pub inputs: &'static [&'static str],
    /// Files the tool needs at run time beyond its inputs, **by role**, so a Tools view can say
    /// what is missing instead of failing mid-run. This is prose for a person; the paths the
    /// kernel is told about are [`Adapter::runtime`].
    pub needs: &'static [&'static str],
    /// Every path, absolute, that this tool opens besides its inputs: its own data files and the
    /// helper programs it starts. Added to [`LOADER`] and granted read **and execute** by the
    /// shim; nothing outside the result is reachable. Reviewed per adapter and never a wildcard —
    /// see [`LOADER`] for why an under-declared set is the safe direction.
    pub runtime: &'static [&'static str],
    /// Where the shim captures the two streams ([`STDOUT`], [`STDERR`]). A declared output may
    /// not take either name.
    pub stdout: &'static str,
    pub stderr: &'static str,
    /// The one declared output whose bytes are the **captured standard output** rather than a file
    /// the tool wrote: `kicad-cli pcb drc` prints its report, and the Record reads the verdict
    /// from it. [`interpret`] writes the capture under that name before validating it, and
    /// refuses a truncated capture rather than reading a cut report as a complete one.
    pub from_stdout: Option<&'static str>,
    /// What this prepared invocation would ask of the confinement that the kernel never grants.
    /// Answered from the invocation's own staged inputs, before a lease is taken and before
    /// anything is started; `None` means nothing is in the way, which is what every adapter
    /// answers today ([`supported`]).
    ///
    /// A build script is **not** such a thing any more: it is a declared grant
    /// ([`Adapter::runs_what_it_writes`]) and a reported fact ([`declared_facts`]), not a reason
    /// to refuse a job. This stays because the question — "would this invocation need something
    /// the shim will not give it?" — is answered per invocation, before anything runs, and the
    /// next adapter that needs it should answer it the same way.
    pub unsupported: fn(&Invocation) -> Option<String>,
    /// What it is allowed to leave in staging; anything else is discarded.
    pub outputs: &'static [&'static str],
    /// The most bytes one of those outputs may hold before it is refused unread.
    pub max_output_bytes: u64,
    /// The shape check one declared output must pass before anything is adopted.
    pub validate: fn(&str, &[u8]) -> Result<(), String>,
    /// The lines a Tools view shows for one validated output: the violations a report lists, the
    /// nets a netlist names. Read-only, after validation, never a reason to adopt.
    pub diagnose: fn(&str, &[u8]) -> Vec<String>,
    /// Whether a non-zero exit is this tool's declared signal that it **found** something
    /// (`kicad-cli --exit-code-violations`) rather than that it broke. See the module header.
    pub exit_code_violations: bool,
    pub limits: Limits,
    /// What the kernel must hold. Every adapter requires [`Requirement::Confined`]: a reviewed
    /// external invocation has no degraded mode.
    pub requirement: Requirement,
    /// The licence and redistribution facts a dependency inventory needs.
    pub rights: Rights,
    /// One reviewed note a Tools view shows beside the capability: a limit of this invocation that
    /// is neither an argument nor a right. Empty when the Record's own words are the whole story.
    pub note: &'static str,
}

impl fmt::Debug for Adapter {
    /// Everything but the checking functions, which have no readable form.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Adapter")
            .field("id", &self.id)
            .field("program", &self.program)
            .field("reviewed", &self.reviewed)
            .field("arguments", &self.arguments)
            .field("inputs", &self.inputs)
            .field("runtime", &self.runtime)
            .field("outputs", &self.outputs)
            .field("limits", &self.limits)
            .field("requirement", &self.requirement)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

/// The capabilities that compile a program into their own staging folder and then **run it**, and
/// therefore ask the shim for a staging tree that is writable **and** executable
/// ([`Access::ReadWriteExecute`](crate::landlock::Access::ReadWriteExecute)).
///
/// This is the whole declaration, in one place, with two entries: a compiler is a code-execution
/// tool by definition, and `cargo.build` and `cargo.test` are the only reviewed capabilities that
/// are one (`cargo.test` also runs the test binary it compiled). Every other
/// adapter answers `false` and can never obtain the grant — nor can a registered
/// [`Method`](crate::child::Method), which takes a different path entirely.
///
/// It is a list here rather than a field on each adapter because every other adapter would carry
/// the same `false`, and a reviewer checking "which tools may run what they write" should read one
/// short list instead of ten declarations. A test asserts the list holds exactly these two,
/// and [`profile::Capability`] carries the answer into the Tools view beside the tool's rights.
pub const RUNS_WHAT_IT_WRITES: [&str; 2] = [cargo::BUILD.id, cargo::TEST.id];

/// The capabilities whose tool reads a **project tree** rather than named input handles. Their
/// closure is staged into the invocation's own input folder with its paths intact
/// ([`Closure::stage_into`]), and the adapter's [`Arg::Input`] for the tree names the member that
/// is its entry point — the `Cargo.toml` that `--manifest-path` points at, for every entry here.
///
/// Both Cargo steps need one for the same reason: Cargo parses a manifest's declared targets, so
/// a project handed over without the `src/` beside its `Cargo.toml` is not a project it can
/// resolve. A fetch reads the manifest with its lockfile and sources; a build reads the same tree
/// with the vendored directory a fetch left, and so does a host test run.
///
/// It is a list here rather than a field on each adapter for the same reason as
/// [`RUNS_WHAT_IT_WRITES`]: the other adapters would each carry the same `false`, and a reviewer
/// asking "which tools are handed a whole project?" should read one short list. A test asserts
/// the list holds exactly the three Cargo steps.
pub const STAGES_A_TREE: [&str; 4] = [
    cargo::BUILD.id, cargo::TEST.id, cargo::METADATA.id, cargo::VENDOR.id,
];

/// The capabilities whose tool must reach the network. Only a dependency fetch does; every other
/// job runs with no interfaces at all. Declared here, granted only to the capability named, and
/// reported in the Tools view, the enforcement lines and the job's trust.
///
/// It is a list here rather than a field on each adapter for the same reason as
/// [`RUNS_WHAT_IT_WRITES`]: eleven adapters would carry the same `false`, and a reviewer asking
/// "which tool may reach a network?" should read one short list. A test asserts the list holds
/// exactly `cargo.vendor`, that it is disjoint from [`RUNS_WHAT_IT_WRITES`] — a fetch compiles
/// nothing and a build has no network — and [`Adapter::needs_network`] is the one way to ask.
///
/// **What the grant is, exactly.** It has two sides, and this one list declares both of them.
///
/// 1. **A namespace with interfaces.** The launcher unshares the **user** namespace for such a job
///    and not the network namespace ([`crate::child::NETWORK`]), so the tool reaches the network
///    through this program's own interfaces.
/// 2. **A filter that admits sockets.** The shim installs the one reviewed exception
///    ([`crate::seccomp::NETWORK_CALLS`]: `socket`, `connect`, `bind`) for this job and for no
///    other, and keeps every other refusal of the filter intact — `listen`, `accept` and
///    `accept4` included, because a fetch is a client and never serves.
///
/// Either side alone leaves the job **unable to fetch**, not unconfined: with the namespace alone
/// the tool is ended by the filter on its first `socket`, and with the exception alone it has no
/// interface to connect through.
///
/// Nothing else about the job changes: the same memory, CPU, process and descriptor ceilings, a
/// staging tree it alone may write and that goes with the job, the declared read-only paths, no
/// `$HOME`, no Cargo configuration and no credential — a `CARGO_HOME` inside staging means no
/// token can be read and none can be written.
pub const NEEDS_NETWORK: [&str; 1] = [cargo::VENDOR.id];

/// The capabilities whose one declared output is a **directory** rather than a file, and the name
/// of that directory in the job's staging folder.
///
/// A tree of thousands of files is not adopted by hash: there is nothing a content store could do
/// with it, and [`MAX_OUTPUT_BYTES`] would refuse it unread. It is instead moved out of the
/// staging folder to a destination the caller named ([`Invocation::produces_into`]) before the
/// folder is removed, by the launcher, which is the only party that knows where staging is. The
/// move happens only for a tool that exited zero, and a job that was given no destination is
/// [`Outcome2::Unavailable`] naming one.
///
/// Today there are two: the vendored registry `cargo.vendor` writes, which is exactly what
/// `cargo.build` then reads as its declared read-only directory, and the target directory
/// `cargo.build` leaves, which holds the linked program the image step reads.
pub const PRODUCES_A_DIRECTORY: [(&str, &str); 2] = [
    (cargo::VENDOR.id, cargo::VENDOR_DIR),
    (cargo::BUILD.id, cargo::TARGET_DIR),
];

/// For an adapter that stages a tree: the one member it writes **itself**, and the sentence a job
/// carries when the directory that member names was not supplied.
///
/// The member's bytes come from a fixed template in the adapter's own file, never from caller
/// text, and the caller's tree may not hold that path: an adapter's own member is the adapter's.
/// Today it is one member for two adapters — the Cargo configuration that replaces `crates-io`
/// with the vendored registry a confined, offline build or test run must resolve its locked
/// dependencies from.
pub const WRITES_ITS_OWN: [(&str, &str, &str); 3] = [
    (
        cargo::BUILD.id,
        cargo::VENDORED_CONFIG,
        cargo::NEEDS_A_VENDORED_REGISTRY,
    ),
    (
        cargo::METADATA.id,
        cargo::VENDORED_CONFIG,
        cargo::NEEDS_A_VENDORED_REGISTRY,
    ),
    (
        cargo::TEST.id,
        cargo::VENDORED_CONFIG,
        cargo::NEEDS_A_VENDORED_REGISTRY,
    ),
];

impl Adapter {
    /// The declared outputs this adapter may leave, as plain names.
    pub fn declares(&self, name: &str) -> bool {
        self.outputs.contains(&name)
    }

    /// Whether this tool compiles a program into its staging folder and then runs it. A Rust build
    /// does; a netlist export does not. Declared per adapter in [`RUNS_WHAT_IT_WRITES`], reviewed
    /// with the adapter, and reported in the Tools view beside its rights
    /// ([`profile::Capability::runs_what_it_writes`]), so a reader of the capability list sees it
    /// without reading the code.
    pub fn runs_what_it_writes(&self) -> bool {
        RUNS_WHAT_IT_WRITES.contains(&self.id)
    }

    /// Whether this tool is handed a project tree instead of named input handles. Declared in
    /// [`STAGES_A_TREE`] and nowhere else.
    pub fn stages_a_tree(&self) -> bool {
        STAGES_A_TREE.contains(&self.id)
    }

    /// Whether this tool must reach the network. A dependency fetch does; every other reviewed
    /// invocation runs with no interfaces at all. Declared in [`NEEDS_NETWORK`] and nowhere else,
    /// carried to the shim as one word of its own argv ([`crate::child::NETWORK`]) and reported
    /// in every job's [`Enforcement`]
    /// ([`interfaces`](crate::limits::Enforcement::interfaces)) and trust.
    pub fn needs_network(&self) -> bool {
        NEEDS_NETWORK.contains(&self.id)
    }

    /// The declared output of this adapter that is a **directory**, if it has one
    /// ([`PRODUCES_A_DIRECTORY`]). Such an output is never adopted by hash: it is moved out of
    /// staging to the destination the caller named, and a job without one is unavailable.
    pub fn produces_a_directory(&self) -> Option<&'static str> {
        PRODUCES_A_DIRECTORY
            .iter()
            .find(|(id, _)| *id == self.id)
            .map(|(_, name)| *name)
    }

    /// The member this adapter writes into its own staged tree from a fixed template, and what a
    /// job says when the directory that member names was not supplied. [`WRITES_ITS_OWN`].
    pub fn writes_its_own(&self) -> Option<(&'static str, &'static str)> {
        WRITES_ITS_OWN
            .iter()
            .find(|(id, _, _)| *id == self.id)
            .map(|(_, member, why)| (*member, *why))
    }

    /// One line for a Tools view: the capability, the program and the reviewed versions.
    pub fn words(&self) -> String {
        format!(
            "{} · {} ({})",
            self.id,
            self.program,
            self.reviewed.join(", ")
        )
    }
}

/// The reviewed environment one adapter's tool is given, name by name. Nothing is inherited: the
/// shim execs with exactly this and nothing else, so no `$HOME`, no `PATH` of the person running
/// Lince, no proxy variable and no Cargo credential path can reach a tool.
///
/// A Cargo fetch omits `CARGO_NET_OFFLINE` so it can fetch the locked dependencies.
pub fn environment(adapter: &Adapter) -> &'static [(&'static str, &'static str)] {
    match adapter.id {
        id if id == cargo::BUILD.id || id == cargo::TEST.id || id == cargo::METADATA.id => {
            cargo::ENVIRONMENT
        }
        id if id == cargo::VENDOR.id => cargo::VENDOR_ENVIRONMENT,
        // system(3) starts /bin/sh with argv[0] = "sh". Bash needs to
        // locate that name and know the login shell to avoid contacting
        // the account service. Only /bin/sh is granted, never /bin.
        id if id == icarus::COMPILE.id || id == icarus::ELABORATE.id => {
            &[("SHELL", "/bin/sh"), ("PATH", "/bin")]
        }
        id if id == openroad::FLOW.id || id == openroad::TIMING.id => &[("OMP_NUM_THREADS", "2")],
        _ => &[],
    }
}

/// The variables whose value is a folder **inside this job's own staging tree**: the name, and the
/// plain folder name under staging. The launcher makes each folder and fills the absolute path in,
/// because only the launcher knows where staging is — the same substitution it already does for
/// [`ToolJob::work`](crate::protocol::ToolJob::work), and the only one anybody does.
///
/// This is how a build gets a Cargo home, a toolchain home, a target directory and a temporary
/// directory without ever naming a path outside its disposable folder — how a fetch gets a Cargo
/// home in which no registry token of a person's own can be read and none can be written — and
/// how image conversion, batch simulation and KiCad get private, initially empty homes.
pub fn staging_environment(adapter: &Adapter) -> &'static [(&'static str, &'static str)] {
    match adapter.id {
        id if id == cargo::BUILD.id || id == cargo::TEST.id || id == cargo::METADATA.id => {
            cargo::STAGING_ENVIRONMENT
        }
        id if id == cargo::VENDOR.id => cargo::VENDOR_STAGING_ENVIRONMENT,
        id if id == espflash::SAVE_IMAGE.id => espflash::STAGING_ENVIRONMENT,
        // iverilog writes its preprocessor and compiler configuration to
        // TMPDIR. Neither can see or write the host's temporary directory.
        id if id == icarus::COMPILE.id || id == icarus::ELABORATE.id => &[("TMPDIR", "tmp")],
        // Resolving ~ without HOME can invoke a host account lookup through
        // a socket. No account service, network or startup file is granted.
        id if id == ngspice::BATCH.id || kicad::engine(adapter).is_some() => &[("HOME", "home")],
        // The embedded Python runtime can expand "~" while locating user
        // packages even with the user site disabled. Avoid querying the host
        // account service, which needs a socket.
        id if id == openroad::FLOW.id || id == openroad::TIMING.id
            || id == fpga::SYNTH.id || id == fpga::ROUTE.id => {
            &[("HOME", "home"), ("TMPDIR", "tmp")]
        }
        _ => &[],
    }
}

/// The complete reviewed set of paths one adapter's tool may read and execute: [`LOADER`] and the
/// adapter's own [`Adapter::runtime`], in that order, with no entry repeated. Host-independent:
/// this is what was reviewed, not what this machine happens to have.
pub fn declared_readable(adapter: &Adapter) -> Vec<&'static str> {
    let mut paths: Vec<&'static str> = Vec::with_capacity(LOADER.len() + adapter.runtime.len());
    for path in LOADER.iter().chain(adapter.runtime.iter()) {
        if !paths.contains(path) {
            paths.push(*path);
        }
    }
    paths
}

/// Those of [`declared_readable`] that exist on this host, as the launcher's
/// [`ToolRequest::readable`].
///
/// A declared path that is absent is left out rather than refused: a Landlock rule needs an open
/// descriptor, so naming an absent path would fail the whole rule set and make a tool that would
/// have run unavailable. Leaving it out narrows the grant and never widens it, and a path the
/// tool really needed is then the tool failing to start.
pub fn readable_here(adapter: &Adapter) -> Vec<PathBuf> {
    declared_readable(adapter)
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect()
}

/// The files the selected `program`'s own ELF names to start it that [`readable_here`] does not
/// already cover: its interpreter and the shared objects its loader resolves
/// ([`elf::loaded_by`]), each one file, granted read **and execute** beside the declared set.
///
/// This is what lets a program from a Nix store start under the confinement: its loader and
/// libraries live in `/nix/store/<hash>-…/lib`, which no reviewed declaration names and none
/// should, because a store path differs on every machine. The grant is the exact files the
/// program's own headers name and nothing around them — no folder, no other file of the same
/// store path, nothing that is not an ELF shared object of the program's own machine. For a
/// program built against the host's C library every such file is already under [`LOADER`], so
/// this answers nothing and the grant is unchanged.
///
/// A program that is not a 64-bit little-endian ELF (a script) or whose headers cannot be read
/// gets nothing derived: that narrows the grant and never widens it, and a program that needed
/// more fails to start.
pub fn loaded_readable(adapter: &Adapter, program: &Path) -> Vec<PathBuf> {
    let covered: Vec<PathBuf> = readable_here(adapter)
        .into_iter()
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect();
    let engines = kicad::engines(adapter);
    let loaded = if adapter.id == openroad::FLOW.id || !engines.is_empty() {
        elf::loaded_with(program, engines.iter().copied())
    } else {
        elf::loaded_by(program)
    };
    loaded
        .unwrap_or_default()
        .into_iter()
        .filter(|path| !covered.iter().any(|declared| path.starts_with(declared)))
        .collect()
}

/// The [`Adapter::unsupported`] of an invocation this confinement can carry out as it stands.
pub fn supported(_inv: &Invocation) -> Option<String> {
    None
}

/// What this prepared invocation declared about itself, read from its **own staged bytes**, that a
/// reader of the result must be told whatever the outcome. These are facts, not refusals and not
/// validations: nothing here can stop a job.
///
/// Today there is one, and it is the one the executable staging tree exists for: a package graph
/// that runs a Cargo build script compiled that script into the staging folder and ran it there.
/// Saying so in the job's diagnostics is what keeps the grant visible after the fact, beside the
/// `staging: executable` line the [`Enforcement`] carries.
pub fn declared_facts(inv: &Invocation) -> Vec<String> {
    let mut facts = Vec::new();
    if (inv.adapter.id == cargo::BUILD.id || inv.adapter.id == cargo::TEST.id)
        && let Some(what) = cargo::build_script(inv)
    {
        facts.push(format!(
            "a build script is part of this graph and ran inside the staging folder: {what}"
        ));
    }
    facts
}

/// One argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    /// A fixed word, exactly as written.
    Word(&'static str),
    /// The staged path of the named input, absolute, in this invocation's read-only input folder.
    Input(&'static str),
    /// A declared output's own name, **relative** to the working directory the launcher gives the
    /// tool: the one folder it may write, and the one the launcher adopts from.
    Output(&'static str),
    /// A value chosen from a closed set the adapter declares. Never free text.
    Choice {
        name: &'static str,
        allowed: &'static [&'static str],
    },
}

/// The licence facts a dependency inventory records for one tool. Running a tool, incorporating
/// its code and redistributing it are three separate decisions (Ailuros Openness); this records
/// only the first two and names the third.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights {
    pub licence: &'static str,
    pub redistribute: Redistribute,
    pub notes: &'static str,
}

/// Whether the tool's own bytes may travel with a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redistribute {
    Permitted,
    /// Lince ships no copy: the builder selects a local installation.
    NotBundled,
    /// The terms have not been reviewed; it stays unknown.
    Unverified,
}

impl Redistribute {
    pub fn word(self) -> &'static str {
        match self {
            Redistribute::Permitted => "permitted",
            Redistribute::NotBundled => "not bundled",
            Redistribute::Unverified => "unverified",
        }
    }
}

/// Why an invocation was refused. Every one of these is a decision taken before anything is
/// adopted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A value outside its closed set, an unknown input or choice name, or a scratch folder that
    /// could not be made.
    Argument { name: String, value: String },
    MissingInput(&'static str),
    TooManyInputs { limit: usize, found: usize },
    UnreviewedVersion(String),
    NoIsolation(Vec<&'static str>),
    /// What the invocation asks for is not a missing hold but a combination this confinement
    /// never grants — a directory that is both writable and executable. `what` names it, in the
    /// invocation's own terms; `alternative` says what to do instead. Widening the rule is a
    /// reviewed decision and is never taken here.
    Unsupported { what: String, alternative: String },
    OversizedOutput { name: String, len: u64 },
    MalformedOutput { name: String, reason: String },
    /// The grant went away between the tool's completion and the first adoption.
    Revoked,
}

impl Refused {
    pub fn words(&self) -> String {
        match self {
            Refused::Argument { name, value } => {
                format!("the argument {name} does not accept {value:?}")
            }
            Refused::MissingInput(name) => format!("the input {name} was not supplied"),
            Refused::TooManyInputs { limit, found } => {
                format!("{found} input handles, past the limit of {limit}")
            }
            Refused::UnreviewedVersion(version) => {
                format!("the installation reports {version:?}, which was not reviewed")
            }
            Refused::NoIsolation(missing) => {
                format!("these limits are not held: {}", missing.join(", "))
            }
            Refused::Unsupported { what, alternative } => format!("{what}; {alternative}"),
            Refused::OversizedOutput { name, len } => {
                format!("the output {name} is {len} bytes, past its reviewed size")
            }
            Refused::MalformedOutput { name, reason } => {
                format!("the output {name} did not validate: {reason}")
            }
            Refused::Revoked => "the grant was withdrawn before anything was adopted".into(),
        }
    }
}

/// How one reviewed invocation ended.
#[allow(
    clippy::large_enum_variant,
    reason = "a completed run carries its enforcement report by value: that report is the one \
              thing this layer exists to check, and boxing it would hide it behind an \
              indirection a caller has no reason to follow"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome2 {
    Completed {
        outputs: Vec<Adopted>,
        diagnostics: Vec<String>,
        version: Option<String>,
        enforcement: Enforcement,
        ending: Option<Ending>,
    },
    /// The provider is absent, or the required isolation is unavailable.
    Unavailable(String),
    Refused(Refused),
    Stopped(Limit),
    Cancelled,
    Failed(String),
}

impl Outcome2 {
    /// Whether anything was adopted. Every other outcome adopts nothing.
    pub fn adopted(&self) -> &[Adopted] {
        match self {
            Outcome2::Completed { outputs, .. } => outputs,
            _ => &[],
        }
    }

    pub fn words(&self) -> String {
        match self {
            Outcome2::Completed { outputs, .. } => {
                format!("completed with {} adopted output(s)", outputs.len())
            }
            Outcome2::Unavailable(why) => format!("unavailable: {why}"),
            Outcome2::Refused(refused) => format!("refused: {}", refused.words()),
            Outcome2::Stopped(limit) => format!("stopped at its {}", limit.words()),
            Outcome2::Cancelled => "cancelled".into(),
            Outcome2::Failed(why) => format!("failed: {why}"),
        }
    }
}

/// The explicit registry. Registering a job is explicit; nothing else can run.
static ADAPTERS: [Adapter; 19] = [
    kicad::ERC,
    kicad::NETLIST,
    kicad::DRC,
    kicad::IPC2581,
    ngspice::BATCH,
    icarus::ELABORATE,
    icarus::COMPILE,
    icarus::SIMULATE,
    fpga::SYNTH,
    fpga::ROUTE,
    fpga::PACK,
    openroad::FLOW,
    openroad::TIMING,
    cargo::BUILD,
    cargo::TEST,
    cargo::METADATA,
    cargo::VENDOR,
    esptool::ELF2IMAGE,
    espflash::SAVE_IMAGE,
];

/// Every reviewed invocation. There is no way to add one at run time.
pub fn adapters() -> &'static [Adapter] {
    &ADAPTERS
}

/// The adapter for one capability.
pub fn adapter(id: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|a| a.id == id)
}

/// A prepared invocation: its scratch folders, its input bytes already staged read-only, and its
/// complete `argv`. Holding one starts nothing.
#[derive(Debug)]
pub struct Invocation {
    adapter: &'static Adapter,
    version_probe: bool,
    dir: PathBuf,
    input_dir: PathBuf,
    output_dir: PathBuf,
    hold_dir: PathBuf,
    argv: Vec<OsString>,
    names: Vec<&'static str>,
    handles: Vec<Input>,
    chosen: Vec<(&'static str, &'static str)>,
    /// The one declared read-only directory this invocation may read **beside** its staged tree:
    /// for `cargo.build`, the vendored registry its locked dependencies resolve from. It is
    /// granted read and execute by the shim like any other declared readable path, it is never
    /// written, and its path reaches a configuration file this layer wrote — never `argv`.
    reads: Option<PathBuf>,
    /// Where the one declared **directory** output of this adapter goes when the tool completes
    /// ([`PRODUCES_A_DIRECTORY`], [`Invocation::produces_into`]): for `cargo.vendor`, the vendored
    /// registry a later build resolves from. It is outside this invocation's scratch folder on
    /// purpose — everything inside goes with the invocation — and the launcher is what moves the
    /// tree there, because only the launcher knows where staging was.
    produces: Option<PathBuf>,
    provider: Option<Provider>,
    shim: Option<PathBuf>,
}

impl Invocation {
    pub fn adapter(&self) -> &'static Adapter {
        self.adapter
    }

    /// Every word the program will be started with, in order.
    pub fn argv(&self) -> &[OsString] {
        &self.argv
    }

    /// The input handles' declared names, in the order they travel.
    pub fn names(&self) -> &[&'static str] {
        &self.names
    }

    /// Where the input bytes were staged read-only.
    pub fn input_dir(&self) -> &Path {
        &self.input_dir
    }

    /// Where this layer holds the declared outputs the launcher adopted out of the tool's
    /// staging folder, before they are validated and handed to a content store. The tool itself
    /// never sees this folder: it writes its outputs beside itself, by relative name, in the
    /// staging folder the launcher made and removes.
    pub fn output_dir(&self) -> &Path {
        &self.output_dir
    }

    /// The closed-set values that were chosen, as the adapter's own words.
    pub fn chosen(&self) -> &[(&'static str, &'static str)] {
        &self.chosen
    }

    /// The declared read-only directory this invocation was given, if any: for `cargo.build`,
    /// the vendored registry. Granted read and execute by the shim; never written.
    pub fn reads(&self) -> Option<&Path> {
        self.reads.as_deref()
    }

    /// Where this invocation's one declared **directory** output goes
    /// ([`PRODUCES_A_DIRECTORY`]). Without it, [`run`] is [`Outcome2::Unavailable`] naming the
    /// destination: a tree that nothing kept would have been removed with the staging folder, so
    /// a job that produces one is given somewhere to put it before it starts.
    ///
    /// The destination must be absolute and must not exist: a vendored registry is written whole,
    /// never merged into. The launcher checks both again before anything is started.
    pub fn produces_into(mut self, directory: impl Into<PathBuf>) -> Invocation {
        self.produces = Some(directory.into());
        self
    }

    /// Where the declared directory output will be put, if a destination was given.
    pub fn produces(&self) -> Option<&Path> {
        self.produces.as_deref()
    }

    /// Bind the local installation this invocation runs. Without one, [`run`] is
    /// [`Outcome2::Unavailable`]: discovery never searches `PATH` on its own.
    pub fn provided_by(mut self, provider: &Provider) -> Invocation {
        self.provider = Some(provider.clone());
        self
    }

    /// The program that answers [`TOOL_COMMAND`] and confines the tool
    /// ([`crate::child::exec_tool`]). Without one it is this very program, which must then answer
    /// it; a caller whose own executable does not — a test harness above all — names one here. It
    /// is never the tool: the tool is the provider, and only the shim ever execs it.
    pub fn confined_by(mut self, shim: impl Into<PathBuf>) -> Invocation {
        self.shim = Some(shim.into());
        self
    }

    /// Whether every word of `argv` is either one of the adapter's own `&'static str`s or a path
    /// inside this invocation's scratch folder. A caller string that reached `argv` would make
    /// this false. The test asserts it.
    ///
    /// A declared output is its own plain name, relative to the working directory the launcher
    /// gives the tool, and that name is the adapter's own static too.
    pub fn only_fixed_parts(&self) -> bool {
        self.argv.iter().all(|word| {
            Path::new(word).starts_with(&self.dir)
                || self.adapter.arguments.iter().any(|arg| match arg {
                    Arg::Word(fixed) => word == fixed,
                    Arg::Choice { allowed, .. } => allowed.iter().any(|a| word == a),
                    Arg::Output(name) => word == name,
                    Arg::Input(_) => false,
                })
        })
    }
}

impl Drop for Invocation {
    /// Nothing an invocation staged outlives it: a refused or failed run leaves no bytes behind.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Reads an input handle's bytes through its descriptor, without moving its file offset.
fn bytes_of(input: &Input) -> io::Result<Vec<u8>> {
    let len = usize::try_from(input.len())
        .map_err(|_| io::Error::other("the input is larger than this host can address"))?;
    let file: fs::File = match input {
        Input::File { file, .. } => file.try_clone()?,
        Input::Sealed(blob) => {
            use std::os::fd::AsFd;
            fs::File::from(blob.as_fd().try_clone_to_owned()?)
        }
    };
    let mut bytes = vec![0u8; len];
    let mut done = 0usize;
    while done < len {
        match file.read_at(&mut bytes[done..], done as u64)? {
            0 => break,
            n => done += n,
        }
    }
    bytes.truncate(done);
    Ok(bytes)
}

fn scratch_refusal(what: &Path, e: &io::Error) -> Refused {
    Refused::Argument {
        name: "scratch".into(),
        value: format!("{}: {e}", what.display()),
    }
}

/// Builds the one invocation this adapter allows.
///
/// This is where fixed argument construction happens. Every [`Arg::Choice`] value must be in its
/// `allowed` set and the word that reaches `argv` is that set's own `&'static str`, not the
/// caller's copy of it. Every [`Adapter::inputs`] handle must be supplied, and an input or choice
/// the adapter does not declare is refused rather than ignored. No caller string reaches `argv`.
///
/// An [`Arg::Input`] becomes an absolute path inside this invocation's read-only input folder; an
/// [`Arg::Output`] becomes its own plain name, **relative** to the working directory the launcher
/// gives the tool, which is the one folder the tool may write.
///
/// For an adapter that stages a tree ([`STAGES_A_TREE`]) the supplied handles name the tree's
/// members by their **project-relative path**, and this hands them to [`prepare_tree`] with no
/// declared read-only directory. That is the migration from the flat form and it stages a real
/// tree; a caller that has a whole project calls [`prepare_tree`] itself, which is the only way to
/// supply the directory such an adapter needs.
///
/// Nothing is executed: the bytes are written and the words are assembled, that is all.
pub fn prepare(
    adapter: &'static Adapter,
    inputs: BTreeMap<&'static str, Input>,
    choices: BTreeMap<&'static str, &str>,
    scratch: &Path,
) -> Result<Invocation, Refused> {
    for name in inputs.keys() {
        if !adapter.inputs.contains(name) {
            return Err(Refused::Argument {
                name: "input".into(),
                value: (*name).into(),
            });
        }
    }
    if adapter.stages_a_tree() {
        // The handles are this tree's members, each named by the path it lands at. Nothing walks
        // a folder here either: what travels is what was named, one call at a time.
        let mut tree = Closure::new();
        let mut supplied = inputs;
        for name in adapter.inputs {
            let handle = supplied.remove(name).ok_or(Refused::MissingInput(*name))?;
            let bytes = bytes_of(&handle).map_err(|e| Refused::Argument {
                name: (*name).into(),
                value: e.to_string(),
            })?;
            tree.add_at(name, bytes).map_err(|e| Refused::Argument {
                name: "tree".into(),
                value: e.words(),
            })?;
        }
        return prepare_tree(adapter, &tree, choices, None, scratch);
    }
    let chosen = fixed_parts(adapter, &choices)?;
    let mut handles: Vec<Input> = Vec::with_capacity(adapter.inputs.len());
    let mut supplied = inputs;
    for name in adapter.inputs {
        let handle = supplied.remove(name).ok_or(Refused::MissingInput(*name))?;
        handles.push(handle);
    }
    if handles.len() > MAX_INPUTS {
        return Err(Refused::TooManyInputs {
            limit: MAX_INPUTS,
            found: handles.len(),
        });
    }
    let made = folders(adapter, chosen, scratch, None)?;
    // From here every early return drops `made`, which removes the folder.
    for (name, handle) in made.names.iter().zip(&handles) {
        if !staging::plain_name(name) {
            return Err(Refused::Argument {
                name: "input".into(),
                value: (*name).into(),
            });
        }
        let path = made.input_dir.join(staged_input(adapter, name));
        let written = bytes_of(handle)
            .and_then(|bytes| fs::write(&path, bytes))
            .and_then(|()| fs::set_permissions(&path, fs::Permissions::from_mode(0o400)));
        if let Err(e) = written {
            return Err(scratch_refusal(&path, &e));
        }
    }
    let mut made = made;
    made.handles = handles;
    made.argv = argv_of(adapter, &made.input_dir, &made.chosen);
    Ok(made)
}

/// [`prepare`] for an adapter that is handed a **project tree** ([`STAGES_A_TREE`]).
///
/// `tree` is the reviewed closure in its tree form: every member keeps its project-relative path
/// and is written into this invocation's own read-only input folder by
/// [`Closure::stage_into`], which creates only the directories the members name and never follows
/// a link. The adapter's [`Arg::Input`] words then resolve to those staged paths, so
/// `--manifest-path` points at a real `Cargo.toml` with its lockfile and `src/` beside it.
///
/// `reads` is the one declared read-only directory this invocation may read besides its tree: for
/// `cargo.build`, the vendored registry every locked dependency must be present in, because the
/// worker has no network and `--offline` is fixed. When the adapter declares a member of its own
/// ([`WRITES_ITS_OWN`]) that member is written here, after the caller's tree, from the adapter's
/// fixed template with `reads` filled in — so the replacement is the adapter's and the caller's
/// path never reaches `argv`. Without `reads` the member is not written and [`run`] answers
/// [`Outcome2::Unavailable`], naming the directory: that is the honest answer, not a fetch.
///
/// **The handles stay empty.** A tree member travels as a file in a folder the invocation owns,
/// not as a descriptor the launcher passes, which is why [`MAX_INPUTS`] does not bound a tree and
/// [`crate::closure::admit`] bounds it by file count and bytes instead.
pub fn prepare_tree(
    adapter: &'static Adapter,
    tree: &Closure,
    choices: BTreeMap<&'static str, &str>,
    reads: Option<&Path>,
    scratch: &Path,
) -> Result<Invocation, Refused> {
    prepare_tree_within(adapter, tree, choices, reads, scratch, &Limitsx::DEFAULT)
}

/// [`prepare_tree`] for a caller that stages a whole project: the tree is bounded by `limits`
/// ([`Closure::check_tree`]) instead of the default, which counts as many files as a flat set has
/// handles. A tree takes no handle, so [`MAX_INPUTS`] never bounds it; the bytes, the size of one
/// member and the path length still do.
pub fn prepare_tree_within(
    adapter: &'static Adapter,
    tree: &Closure,
    choices: BTreeMap<&'static str, &str>,
    reads: Option<&Path>,
    scratch: &Path,
    limits: &Limitsx,
) -> Result<Invocation, Refused> {
    if !adapter.stages_a_tree() {
        return Err(Refused::Argument {
            name: "tree".into(),
            value: adapter.id.into(),
        });
    }
    let chosen = fixed_parts(adapter, &choices)?;
    // Every declared member of the tree, by the path the adapter named it with.
    for name in adapter.inputs {
        if tree.tree_get(name).is_none() {
            return Err(Refused::MissingInput(*name));
        }
    }
    let own = adapter.writes_its_own();
    if let Some((member, _)) = own
        && tree.tree_get(member).is_some()
    {
        // An adapter's own member is the adapter's: a caller does not get to supply it.
        return Err(Refused::Argument {
            name: "tree".into(),
            value: member.to_string(),
        });
    }
    let made = folders(adapter, chosen, scratch, reads)?;
    // From here every early return drops `made`, which removes the folder.
    let refuse_tree = |e: crate::closure::Excess| Refused::Argument {
        name: "tree".into(),
        value: e.words(),
    };
    tree.stage_into(&made.input_dir, limits)
        .map_err(refuse_tree)?;
    if let Some((member, _)) = own
        && let Some(directory) = reads
    {
        let bytes = own_member(adapter, directory).map_err(|why| Refused::Argument {
            name: member.into(),
            value: why,
        })?;
        let mut mine = Closure::new();
        mine.add_at(member, bytes).map_err(refuse_tree)?;
        mine.stage_into(&made.input_dir, &Limitsx::DEFAULT)
            .map_err(refuse_tree)?;
    }
    let mut made = made;
    made.argv = argv_of(adapter, &made.input_dir, &made.chosen);
    Ok(made)
}

/// The first pass of both [`prepare`] and [`prepare_tree`], before a single byte is written:
/// every declared argument is one this adapter may build, every [`Arg::Choice`] value is in its
/// closed set, and a choice the adapter does not declare is refused rather than ignored. What
/// comes back is the adapter's **own** words for the values that were chosen.
fn fixed_parts(
    adapter: &'static Adapter,
    choices: &BTreeMap<&'static str, &str>,
) -> Result<Vec<(&'static str, &'static str)>, Refused> {
    let own = adapter.writes_its_own().map(|(member, _)| member);
    let mut chosen: Vec<(&'static str, &'static str)> = Vec::new();
    for arg in adapter.arguments {
        match arg {
            Arg::Word(_) => {}
            Arg::Input(name) => {
                // A declared input, or the one member the adapter writes for itself.
                if !adapter.inputs.contains(name) && own != Some(*name) {
                    return Err(Refused::Argument {
                        name: "input".into(),
                        value: (*name).into(),
                    });
                }
            }
            Arg::Output(name) => {
                if !adapter.declares(name) {
                    return Err(Refused::Argument {
                        name: "output".into(),
                        value: (*name).into(),
                    });
                }
            }
            Arg::Choice { name, allowed } => {
                let given: &str = *choices.get(name).ok_or_else(|| Refused::Argument {
                    name: (*name).into(),
                    value: "(not given)".into(),
                })?;
                // The caller's string only selects; the adapter's own word is what travels.
                let word: &'static str = allowed
                    .iter()
                    .copied()
                    .find(|a| *a == given)
                    .ok_or_else(|| Refused::Argument {
                        name: (*name).into(),
                        value: given.into(),
                    })?;
                chosen.push((*name, word));
            }
        }
    }
    for name in choices.keys() {
        if !adapter.arguments.iter().any(
            |arg| matches!(arg, Arg::Choice { name: declared, .. } if declared == name),
        ) {
            return Err(Refused::Argument {
                name: "choice".into(),
                value: (*name).into(),
            });
        }
    }
    Ok(chosen)
}

/// This invocation's scratch folders, made with no bytes in them yet. The returned [`Invocation`]
/// owns them: every early return after this drops it, and `Drop` removes the tree.
fn folders(
    adapter: &'static Adapter,
    chosen: Vec<(&'static str, &'static str)>,
    scratch: &Path,
    reads: Option<&Path>,
) -> Result<Invocation, Refused> {
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let plain: String = adapter
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = scratch.join(format!("lince-tool-{}-{serial}-{plain}", std::process::id()));
    if let Err(e) = fs::create_dir_all(scratch) {
        return Err(scratch_refusal(scratch, &e));
    }
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir) {
        return Err(scratch_refusal(&dir, &e));
    }
    let made = Invocation {
        adapter,
        version_probe: false,
        input_dir: dir.join("in"),
        output_dir: dir.join("out"),
        hold_dir: dir.join("hold"),
        dir,
        argv: Vec::new(),
        names: adapter.inputs.to_vec(),
        handles: Vec::new(),
        chosen,
        reads: reads.map(Path::to_path_buf),
        produces: None,
        provider: None,
        shim: None,
    };
    for folder in [&made.input_dir, &made.output_dir] {
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(folder) {
            return Err(scratch_refusal(folder, &e));
        }
    }
    Ok(made)
}

/// Keep stable logical input handles. KiCad discovers the project file and its
/// sibling designs by extension and a common basename beside the selected input.
pub fn staged_input<'a>(adapter: &Adapter, role: &'a str) -> &'a str {
    match (adapter.program, role) {
        ("kicad-cli", "sheet") => "project.kicad_sch",
        ("kicad-cli", "board") => "project.kicad_pcb",
        ("kicad-cli", "project") => "project.kicad_pro",
        _ => role,
    }
}

/// Every word the program is started with: the adapter's own statics, the staged paths of its
/// inputs, and the plain names of its declared outputs. Nothing a caller wrote is here.
fn argv_of(
    adapter: &'static Adapter,
    input_dir: &Path,
    chosen: &[(&'static str, &'static str)],
) -> Vec<OsString> {
    let mut argv: Vec<OsString> = Vec::with_capacity(adapter.arguments.len());
    for arg in adapter.arguments {
        match arg {
            Arg::Word(word) => argv.push(OsString::from(*word)),
            Arg::Input(name) => argv.push(input_dir.join(staged_input(adapter, name)).into_os_string()),
            // Relative to the working directory the launcher gives the tool, which is the one
            // folder it may write and the only place an output can be adopted from.
            Arg::Output(name) => argv.push(OsString::from(*name)),
            Arg::Choice { name, .. } => {
                let word = chosen
                    .iter()
                    .find(|(declared, _)| declared == name)
                    .map(|(_, word)| *word)
                    .unwrap_or_default();
                argv.push(OsString::from(word));
            }
        }
    }
    argv
}

/// The bytes of the member [`WRITES_ITS_OWN`] names, from the adapter's **own** fixed template,
/// with the one declared read-only directory filled in. The caller chose the directory; the words
/// around it are this layer's, and neither reaches `argv`.
fn own_member(adapter: &'static Adapter, directory: &Path) -> Result<Vec<u8>, String> {
    if adapter.id == cargo::BUILD.id || adapter.id == cargo::TEST.id
        || adapter.id == cargo::METADATA.id
    {
        return cargo::vendored_config(directory).map(String::into_bytes);
    }
    Err(format!("{} writes no member of its own", adapter.id))
}

/// The isolation decision. `enforcement` is what the kernel actually held; `None` means no worker
/// ever reported one, so none of [`HOLDS`] is held. Under [`Requirement::Confined`] a missing
/// hold refuses the job: it is never run with the limit ignored.
pub fn isolation(
    enforcement: Option<&Enforcement>,
    requirement: Requirement,
) -> Result<(), Refused> {
    match (requirement, enforcement) {
        (Requirement::LabelTrusted, _) => Ok(()),
        (Requirement::Confined, None) => Err(Refused::NoIsolation(HOLDS.to_vec())),
        // A declared grant — an executable staging tree, a reachable network — is not a missing
        // hold, so it decides nothing here: what refuses a job is a limit the kernel did not
        // hold, as before.
        (Requirement::Confined, Some(held)) => match held.trust() {
            Trust::Confined
            | Trust::ConfinedExecutableStaging { .. }
            | Trust::ConfinedWithNetwork { .. } => Ok(()),
            Trust::Trusted { missing } => Err(Refused::NoIsolation(missing)),
        },
    }
}

/// The check before anything is started: a reviewed invocation that requires confinement needs a
/// cgroup base, because memory, CPU and the process count are held nowhere else. Refusing here
/// means the tool never runs at all.
pub fn preflight(adapter: &Adapter, launcher: &Launcher) -> Result<(), Refused> {
    if adapter.requirement == Requirement::Confined && launcher.cgroups().is_err() {
        return Err(Refused::NoIsolation(vec!["memory", "cpu", "processes"]));
    }
    Ok(())
}

/// [`preflight`] for one **prepared** invocation: what this particular invocation asks of the
/// confinement ([`Adapter::unsupported`]), read from its own staged inputs, and then the cgroup
/// decision. Both refuse before a lease is taken and before any program exists, so a refusal here
/// means the tool never ran at all.
///
/// **The invocation's own answer comes first**, because it is true of every host, while a missing
/// cgroup is true of this machine only; hearing about the machine instead would send a reader
/// looking in the wrong place. No adapter answers anything here today — a Cargo build script is a
/// declared grant and a reported fact, not a refusal.
pub fn preflight_invocation(inv: &Invocation, launcher: &Launcher) -> Result<(), Refused> {
    if let Some(what) = (inv.adapter.unsupported)(inv) {
        return Err(Refused::Unsupported {
            what,
            alternative: inv.adapter.note.to_string(),
        });
    }
    preflight(inv.adapter, launcher)
}

/// Outputs taken out of the tool's folder but **not yet adopted**: this is where validation
/// happens. An undeclared file is discarded here and named in [`Staged::discarded`]; a declared
/// one is size-checked, read and shape-checked, and only a whole set that validates may be
/// handed to a content store.
#[derive(Debug)]
pub struct Staged {
    adapter: &'static Adapter,
    items: Vec<Item>,
    discarded: Vec<String>,
}

#[derive(Debug)]
struct Item {
    name: String,
    hash: blake3::Hash,
    bytes: Vec<u8>,
}

impl Staged {
    /// Takes every declared output out of `produced` and discards everything else. Refuses an
    /// oversized output unread and a declared output the tool did not produce.
    pub fn collect(adapter: &'static Adapter, produced: &Path) -> Result<Staged, Refused> {
        let mut discarded = Vec::new();
        if let Ok(entries) = fs::read_dir(produced) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !adapter.declares(&name) {
                    let path = entry.path();
                    let removed = if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        fs::remove_dir_all(&path)
                    } else {
                        fs::remove_file(&path)
                    };
                    let _ = removed;
                    discarded.push(name);
                }
            }
        }
        discarded.sort();
        let mut items = Vec::with_capacity(adapter.outputs.len());
        for name in adapter.outputs {
            // A declared output that is a directory was never adopted into this folder: the
            // launcher moved the tree to the destination the caller named, so there is no file
            // here to size-check, read or validate.
            if adapter.produces_a_directory() == Some(*name) {
                continue;
            }
            let path = produced.join(name);
            let meta = fs::symlink_metadata(&path).map_err(|e| Refused::MalformedOutput {
                name: (*name).into(),
                reason: format!("it was not produced: {e}"),
            })?;
            if !meta.is_file() {
                return Err(Refused::MalformedOutput {
                    name: (*name).into(),
                    reason: "it is not a regular file".into(),
                });
            }
            let cap = adapter.max_output_bytes.min(MAX_OUTPUT_BYTES);
            if meta.len() > cap {
                return Err(Refused::OversizedOutput {
                    name: (*name).into(),
                    len: meta.len(),
                });
            }
            let bytes = fs::read(&path).map_err(|e| Refused::MalformedOutput {
                name: (*name).into(),
                reason: format!("it could not be read: {e}"),
            })?;
            if bytes.len() as u64 > cap {
                return Err(Refused::OversizedOutput {
                    name: (*name).into(),
                    len: bytes.len() as u64,
                });
            }
            items.push(Item {
                name: (*name).into(),
                hash: blake3::hash(&bytes),
                bytes,
            });
        }
        Ok(Staged {
            adapter,
            items,
            discarded,
        })
    }

    /// The declared outputs held, in the adapter's order.
    pub fn names(&self) -> Vec<&str> {
        self.items.iter().map(|item| item.name.as_str()).collect()
    }

    /// What the tool left that it was not allowed to leave. These were removed, never adopted.
    pub fn discarded(&self) -> &[String] {
        &self.discarded
    }

    /// What the validated outputs say, for a Tools view and for a completed run's diagnostics:
    /// the violations a report lists, the nets a netlist names. Reading them adopts nothing.
    pub fn diagnostics(&self) -> Vec<String> {
        self.items
            .iter()
            .flat_map(|item| (self.adapter.diagnose)(&item.name, &item.bytes))
            .collect()
    }

    /// The adapter's shape check over every held output. Nothing may be adopted before this
    /// returns `Ok`.
    pub fn validate(&self) -> Result<(), Refused> {
        for item in &self.items {
            (self.adapter.validate)(&item.name, &item.bytes).map_err(|reason| {
                Refused::MalformedOutput {
                    name: item.name.clone(),
                    reason,
                }
            })?;
        }
        Ok(())
    }

    /// Validates, then adopts. `revoked` is asked once more between the last validation and the
    /// first adoption: a grant withdrawn in that window adopts nothing at all. `hold` is a folder
    /// of this layer's own, removed on the way out either way, so a refusal publishes nothing.
    pub fn adopt_into(
        &self,
        hold: &Path,
        revoked: &dyn Fn() -> bool,
        store: &mut dyn Adopt,
    ) -> Result<Vec<Adopted>, Refused> {
        self.validate()?;
        if revoked() {
            return Err(Refused::Revoked);
        }
        let outcome = self.write_and_adopt(hold, revoked, store);
        let _ = fs::remove_dir_all(hold);
        outcome
    }

    fn write_and_adopt(
        &self,
        hold: &Path,
        revoked: &dyn Fn() -> bool,
        store: &mut dyn Adopt,
    ) -> Result<Vec<Adopted>, Refused> {
        if let Err(e) = fs::create_dir_all(hold) {
            return Err(Refused::MalformedOutput {
                name: "(all)".into(),
                reason: format!("{} could not be made: {e}", hold.display()),
            });
        }
        let mut outputs = Vec::with_capacity(self.items.len());
        for item in &self.items {
            let path = hold.join(&item.name);
            use std::io::Write;
            let failed = |e| Refused::MalformedOutput {
                name: item.name.clone(),
                reason: format!("it could not be held: {e}"),
            };
            let mut file = fs::File::create_new(&path).map_err(failed)?;
            for chunk in item.bytes.chunks(32 * 1024) {
                if revoked() {
                    return Err(Refused::Revoked);
                }
                file.write_all(chunk).map_err(failed)?;
            }
            outputs.push(Output {
                name: item.name.clone(),
                hash: *item.hash.as_bytes(),
                len: item.bytes.len() as u64,
            });
        }
        // The crate's own adoption: each file re-hashed, opened `O_NOFOLLOW`, its name checked
        // plain, and renamed into the store. Writing the held bytes back out costs one copy and
        // keeps that audited path as the only way anything reaches a store.
        staging::adopt_unless(hold, &outputs, store, revoked)
            .map_err(|reason| Refused::MalformedOutput { name: "(all)".into(), reason })?
            .ok_or(Refused::Revoked)
    }
}

/// Where the launcher's adoption puts a declared output: this layer's own holding folder, not a
/// content store. The launcher adopts out of the tool's staging folder by hash, and then removes
/// that folder; so the bytes are taken here first, validated against the adapter, and only a whole
/// set that validates is handed to the caller's store ([`Staged::adopt_into`]).
///
/// `name` is a plain file name: [`staging::adopt_outputs`] has already refused anything else.
struct Holding {
    dir: PathBuf,
}

impl Adopt for Holding {
    fn adopt(&mut self, name: &str, _hash: &blake3::Hash, staged: &Path) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let to = self.dir.join(name);
        if fs::rename(staged, &to).is_err() {
            fs::copy(staged, &to)?;
            fs::remove_file(staged)?;
        }
        Ok(to)
    }
}

/// Runs one reviewed invocation and reports what happened. Nothing is adopted unless the tool
/// completed, the kernel held every required limit, every declared output validated and the grant
/// still stands. The lease is reserved before the program starts and released on every path.
///
/// The program runs through [`Launcher::run_tool`]: the shim is started, told the program's path,
/// confines itself, reports what the kernel held, and `exec`s the tool. See the
/// [module header](self) for what that path guarantees and what it refuses.
pub fn run(inv: Invocation, budget: &Budget, cancel: &Cancel, store: &mut dyn Adopt) -> Outcome2 {
    let adapter = inv.adapter;
    // No queued job starts after a confirmed cancellation.
    if cancel.is_cancelled() {
        return Outcome2::Cancelled;
    }
    let Some(provider) = inv.provider.clone() else {
        return Outcome2::Unavailable(format!(
            "no local installation of {} is selected for {}",
            adapter.program, adapter.id
        ));
    };
    let Provider { path: program, version, pins, .. } = provider;
    if !program.is_file() {
        return Outcome2::Unavailable(format!(
            "the selected {} is not present at {}",
            adapter.program,
            program.display()
        ));
    }
    match version.as_deref() {
        None => {
            return Outcome2::Refused(Refused::UnreviewedVersion(
                "no version reported; it has not been verified".into(),
            ));
        }
        Some(v) if !adapter.reviewed.contains(&v) => {
            return Outcome2::Refused(Refused::UnreviewedVersion(v.into()));
        }
        Some(_) => {}
    }
    if let Some(pins) = pins
        && let Err(why) = pins.verify(&program)
    {
        return Outcome2::Unavailable(why);
    }
    if inv.handles.len() > MAX_INPUTS {
        return Outcome2::Refused(Refused::TooManyInputs {
            limit: MAX_INPUTS,
            found: inv.handles.len(),
        });
    }
    // The one declared read-only directory an adapter that writes a member of its own needs. It
    // is not a missing hold and not a malformed input: there is simply nothing to read the locked
    // dependencies from, so the job is unavailable and says which directory and what to do. A
    // network fetch is never the alternative — the worker has no interfaces.
    if let Some((_, why)) = adapter.writes_its_own() {
        match inv.reads.as_deref() {
            None => return Outcome2::Unavailable(format!("{}: {why}", adapter.id)),
            Some(directory) if !directory.is_dir() => {
                return Outcome2::Unavailable(format!(
                    "{}: {} is not a directory on this host; {why}",
                    adapter.id,
                    directory.display()
                ));
            }
            Some(_) => {}
        }
    }
    // The one declared output that is a directory needs somewhere to go: it is not adopted by
    // hash and the staging folder is removed when the job ends, so a job with no destination
    // would produce a tree nobody kept. Naming it is the honest answer, and it is decided before
    // a lease is taken.
    if let Some(name) = adapter.produces_a_directory() {
        match inv.produces.as_deref() {
            None => {
                return Outcome2::Unavailable(format!(
                    "{}: this job writes the directory {name:?}, which is moved out of its \
                     staging folder when the tool completes and is never adopted by hash. Name \
                     the destination with `Invocation::produces_into`; it must be an absolute \
                     path that does not exist yet, because such a directory is written whole and \
                     merged into nothing",
                    adapter.id
                ));
            }
            Some(to) if !to.is_absolute() => {
                return Outcome2::Unavailable(format!(
                    "{}: the destination {} of {name:?} is not an absolute path",
                    adapter.id,
                    to.display()
                ));
            }
            Some(to) if to.exists() => {
                return Outcome2::Unavailable(format!(
                    "{}: {} already exists; {name:?} is written whole and merged into nothing, so \
                     remove it or name another destination",
                    adapter.id,
                    to.display()
                ));
            }
            Some(_) => {}
        }
    }
    // Every word of `argv` is a fixed part or a staged path; one that is not text the exec table
    // can hold is refused rather than lossily converted.
    let mut argv: Vec<String> = Vec::with_capacity(inv.argv.len());
    for word in &inv.argv {
        match word.to_str() {
            Some(word) => argv.push(word.to_string()),
            None => {
                return Outcome2::Refused(Refused::Argument {
                    name: "argv".into(),
                    value: word.to_string_lossy().into_owned(),
                });
            }
        }
    }
    // The shim is this program unless the caller named another; it is never the tool.
    let shim = match inv.shim.clone().map_or_else(std::env::current_exe, Ok) {
        Ok(shim) => shim,
        Err(e) => {
            return Outcome2::Unavailable(format!(
                "the confining shim is this program, whose own path could not be read: {e}"
            ));
        }
    };
    let launcher = Launcher::new(
        &shim,
        vec![OsString::from(TOOL_COMMAND)],
        inv.dir.join("workers"),
    )
    .with_shim(&shim);
    if let Err(refused) = preflight_invocation(&inv, &launcher) {
        // Nothing has been started: the refusal happens before the program exists.
        return Outcome2::Unavailable(refused.words());
    }
    // Icarus starts its own helpers from its installation's helper directory, which differs per
    // distribution and per store path: it is found beside the selected program and granted, or
    // the run is refused here, before a lease and before anything starts.
    let icarus_files = if adapter.id == icarus::COMPILE.id
        || (adapter.id == icarus::SIMULATE.id && !inv.version_probe)
        || adapter.id == icarus::ELABORATE.id
    {
        match icarus::bind(adapter, &program, &inv.input_dir, &mut argv) {
            Ok(files) => files,
            Err(why) => return Outcome2::Unavailable(why),
        }
    } else {
        Vec::new()
    };
    let lease = match budget.reserve(&adapter.limits) {
        Ok(lease) => lease,
        Err(saturated) => return Outcome2::Unavailable(saturated.to_string()),
    };
    let mut inv = inv;
    let handles = std::mem::take(&mut inv.handles);
    // The tool's input folder travels as a readable path: its bytes were written there read-only
    // and `argv` names them absolutely. The declared outputs are **not** named here — the tool
    // writes them by relative name in the staging folder the launcher makes, which is the one
    // folder it may write.
    let mut readable = readable_here(adapter);
    // The selected program's own interpreter and shared objects, read from its ELF, where the
    // declared set does not already hold them: a program from a Nix store starts with these.
    for path in loaded_readable(adapter, &program).into_iter().chain(icarus_files) {
        if !readable.contains(&path) {
            readable.push(path);
        }
    }
    if adapter.id == fpga::SYNTH.id
        && let Ok(binary) = fs::canonicalize(&program)
        && let Some(root) = binary.parent().and_then(Path::parent)
        && root.starts_with("/nix/store")
    {
        let data = root.join("share/yosys");
        if data.join("ice40/cells_sim.v").is_file()
            && fs::canonicalize(&data).is_ok_and(|p| p == data)
        {
            readable.push(data);
        }
    }
    readable.push(inv.input_dir.clone());
    // The declared read-only directory, granted read **and execute** like every other readable
    // path and never written: a vendored registry a confined, offline build resolves from.
    if let Some(directory) = inv.reads.clone() {
        readable.push(directory);
    }
    // Nothing is inherited: a reviewed invocation that needs a variable declares it
    // ([`environment`]), and the ones whose value is a folder inside the staging tree are filled
    // in by the launcher, which is the only party that knows where that tree is.
    let mut env: Vec<(String, String)> = environment(adapter)
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    if (adapter.id == openroad::FLOW.id || adapter.id == openroad::TIMING.id
        || adapter.id == fpga::SYNTH.id)
        && let Some(tcl) = openroad::tcl_runtime(&readable)
    {
        env.push(("TCL_LIBRARY".into(), tcl.display().to_string()));
        readable.push(tcl);
    }
    if matches!(adapter.id, "yosys.synthesize" | "nextpnr.ice40")
        && let Some((root, scripts)) = fpga::python_runtime(&readable)
    {
        // Pin imports to the selected tool's runtime. Never import from
        // user site-packages, write bytecode or prepend the working directory.
        env.extend([
            ("PYTHONHOME".into(), root.display().to_string()),
            ("PYTHONNOUSERSITE".into(), "1".into()),
            ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
            ("PYTHONSAFEPATH".into(), "1".into()),
        ]);
        readable.push(scripts);
    }
    // Both Cargo steps ask the selected `cargo`'s own `rustc` (a build compiles with it, a fetch
    // asks it `-vV` before it reads the lockfile), never whichever one `PATH` finds: that program
    // and its toolchain's `lib/` are granted, and `RUSTC` names it. See `cargo::toolchain`.
    if (adapter.id == cargo::BUILD.id
        || adapter.id == cargo::TEST.id
        || adapter.id == cargo::METADATA.id
        || adapter.id == cargo::VENDOR.id)
        && let Some(own) = cargo::toolchain(&program)
    {
        for path in [&own.rustc, &own.lib] {
            if !readable.contains(path) {
                readable.push(path.clone());
            }
        }
        env.push(("RUSTC".to_string(), own.rustc.display().to_string()));
    }
    let request = ToolRequest {
        name: adapter.id.into(),
        job: Job::Tool(ToolJob {
            program: program.clone(),
            argv,
            // Replaced by the launcher with the staging folder it makes, before the job is
            // checked: a caller cannot know that folder, which is why a declared output is a
            // relative name.
            work: PathBuf::from("/nonexistent/replaced-by-the-launcher"),
            stdout: adapter.stdout.into(),
            stderr: adapter.stderr.into(),
            env,
        }),
        inputs: handles,
        limits: adapter.limits,
        readable,
        requirement: adapter.requirement,
        staging_env: staging_environment(adapter)
            .iter()
            .map(|(name, folder)| ((*name).to_string(), (*folder).to_string()))
            .collect(),
        // The two grants that are declared per adapter and nowhere else.
        runs_what_it_writes: adapter.runs_what_it_writes(),
        needs_network: adapter.needs_network(),
        // The one declared output that is a directory, with the destination this invocation was
        // given: the launcher moves it there before it removes the staging folder.
        produces: adapter
            .produces_a_directory()
            .zip(inv.produces.clone())
            .map(|(name, to)| (name.to_string(), to)),
        // A capture-backed output is not a file the tool leaves: it is written from the captured
        // text in `interpret`, after the truncation question is answered. A declared directory is
        // not adopted by hash either, and travels in `produces` instead.
        outputs: adapter
            .outputs
            .iter()
            .filter(|name| {
                adapter.from_stdout != Some(**name)
                    && adapter.produces_a_directory() != Some(**name)
            })
            .map(|name| (*name).to_string())
            .collect(),
    };
    // The launcher adopts the declared outputs it finds, by hash, into this layer's own holding
    // folder — never into the caller's store. Validation happens after, and a set that does not
    // validate reaches no store at all.
    let mut holding = Holding {
        dir: inv.output_dir.clone(),
    };
    let report = if adapter.id == cargo::METADATA.id {
        launcher.run_tool_captured(request, lease, cancel, &mut holding, cargo::MAX_METADATA)
    } else {
        launcher.run_tool(request, lease, cancel, &mut holding)
    };
    interpret(&inv, version, report, cancel, store)
}

/// Turns one tool report into this layer's outcome, adopting only a validated set.
///
/// The order is the reviewed order and never changes: a cancellation first, then the isolation
/// decision (a missing hold is an unavailable job, whatever the tool managed to do), then the
/// outcome.
///
/// **The exit status is read here and nowhere else.** The launcher reports every exit the tool
/// reached as [`JobResult::Tool`] with the number it exited with, zero or not, and this function
/// decides what the number means:
///
/// - **zero**: the declared outputs decide. They validate, or nothing is adopted;
/// - **non-zero from a tool that signals its findings that way**
///   ([`Adapter::exit_code_violations`]): the same adoption path as a clean exit. With a report
///   that validates this is a completed check that found something; with no readable report the
///   tool itself failed, and nothing is adopted;
/// - **non-zero from any other tool**: a failure, decided **before** anything is collected, so a
///   broken run cannot adopt a half-written output.
///
/// [`Outcome::Failed`] from the launcher is a signal, a missing program or a shim that would not
/// confine itself — never a tool's own exit — and adopts nothing at all.
///
/// Public because it is the whole decision: a test drives it with a made-up [`ToolReport`] and
/// proves each rule without a provider, a kernel or a tool.
pub fn interpret(
    inv: &Invocation,
    version: Option<String>,
    report: ToolReport,
    cancel: &Cancel,
    store: &mut dyn Adopt,
) -> Outcome2 {
    let adapter = inv.adapter;
    if matches!(report.outcome, Outcome::Cancelled) {
        return Outcome2::Cancelled;
    }
    // The isolation decision comes before the outcome: a missing hold is an unavailable job,
    // whatever the tool managed to do. A refusal carries the reason nothing ran — the shim that
    // would not confine itself, the lease, the input count — and that reason is the useful half of
    // the same answer, so it is what the caller is told.
    if let Err(Refused::NoIsolation(missing)) =
        isolation(report.enforcement.as_ref(), adapter.requirement)
    {
        return Outcome2::Unavailable(match &report.outcome {
            Outcome::Refused(why) => format!("{} was not run: {why}", adapter.id),
            // Nothing was confined at all, so nothing ran, and the fault says why.
            Outcome::Failed(why) if report.enforcement.is_none() => {
                format!("{} was not run: {why}", adapter.id)
            }
            _ => format!(
                "{} requires every limit held; these are not: {}",
                adapter.id,
                missing.join(", ")
            ),
        });
    }
    let Some(enforcement) = report.enforcement.clone() else {
        // Unreachable under `Requirement::Confined`, which every adapter declares.
        return Outcome2::Failed("the worker never reported what the kernel held".into());
    };
    let mut lines = report.lines();
    // What this invocation declared about itself, before anything the run produced: a build
    // script that was compiled and run inside the staging folder is a fact a reader must see.
    lines.extend(declared_facts(inv));
    // Where a declared directory output went. It is not adopted by hash and so appears in no
    // store listing; saying it here is what keeps it visible after the fact.
    if let Some(name) = adapter.produces_a_directory()
        && let Some(to) = inv.produces.as_deref()
    {
        lines.push(format!(
            "the directory {name:?} this job produces was handed to {}",
            to.display()
        ));
    }
    // What the tool left that it was not allowed to leave went with the launcher's staging
    // folder; it is named here so a reviewer sees what was thrown away. The folders the
    // **launcher** made there for the declared environment (a build's Cargo home, its target
    // directory) are not the tool's doing and are not named as such; they go with the folder.
    let launcher_made: Vec<&str> = staging_environment(adapter)
        .iter()
        .map(|(_, folder)| *folder)
        .collect();
    for name in &report.staged {
        if !adapter.declares(name) && !launcher_made.contains(&name.as_str()) {
            lines.push(format!("discarded undeclared staged file {name:?}"));
        }
    }
    let ending = report.ending;
    let completed = |outputs, diagnostics| Outcome2::Completed {
        outputs,
        diagnostics,
        version: version.clone(),
        enforcement: enforcement.clone(),
        ending,
    };
    match report.outcome {
        Outcome::Stopped(limit) => Outcome2::Stopped(limit),
        Outcome::Cancelled => Outcome2::Cancelled,
        // A refusal with every limit held: nothing the launcher refuses for leaves the holds
        // complete, so this says the launcher refused for a reason this layer does not know.
        Outcome::Refused(why) if why.contains("could not be started") => Outcome2::Unavailable(why),
        Outcome::Refused(why) => Outcome2::Failed(why),
        Outcome::Failed(why) => Outcome2::Failed(why),
        Outcome::Completed(JobResult::Failed(why)) => Outcome2::Failed(why),
        Outcome::Completed(JobResult::Tool { status, .. }) => {
            // The tool's own number, carried through from the launcher's answer, never inferred
            // from a message.
            lines.push(format!("{} exited {status}", adapter.program));
            // An adapter that adopts no file has only what the tool said: a bounded part of the
            // captured text travels as diagnostics, with any truncation named. A declared
            // directory (a build's target directory) is handed over, not adopted, so a build's
            // warnings still travel.
            if adapter
                .outputs
                .iter()
                .all(|name| adapter.produces_a_directory() == Some(*name))
            {
                lines.extend(captured(
                    "standard output",
                    &report.stdout,
                    report.stdout_truncated,
                ));
                lines.extend(captured(
                    "error output",
                    &report.stderr,
                    report.stderr_truncated,
                ));
            }
            if status != 0
                && (!adapter.exit_code_violations || (adapter.id == kicad::ERC.id && status != 5))
            {
                return Outcome2::Failed(format!(
                    "{} exited {status}, and this invocation does not signal its findings that \
                     way{}{}",
                    adapter.program,
                    last_words("error output", &report.stderr, report.stderr_truncated),
                    // These tools also emit Tcl, mapping and route failures
                    // on stdout. A failed exit still adopts no reports.
                    if matches!(adapter.id, "openroad.flow" | "opensta.timing" | "yosys.synthesize" | "nextpnr.ice40") {
                        last_words("standard output", &report.stdout, report.stdout_truncated)
                    } else {
                        String::new()
                    }
                ));
            }
            if inv.version_probe {
                if report.stdout_truncated || report.stderr_truncated {
                    return Outcome2::Failed(format!("{} version output was truncated", adapter.program));
                }
                return match version::check(
                    adapter.program,
                    version.as_deref().unwrap_or_default(),
                    &report.stdout,
                    &report.stderr,
                ) {
                    Ok(()) => completed(Vec::new(), lines),
                    Err(why) => Outcome2::Failed(why),
                };
            }
            // A verdict the Record reads from standard output: the shim captured it to a file, and
            // it becomes the declared output here. A capture that was cut at the cap is not a
            // complete report and is never read as one.
            if let Some(name) = adapter.from_stdout {
                if report.stdout_truncated {
                    let limit = if adapter.id == cargo::METADATA.id {
                        cargo::MAX_METADATA
                    } else {
                        MAX_CAPTURE
                    };
                    return Outcome2::Refused(Refused::MalformedOutput {
                        name: name.into(),
                        reason: format!(
                            "its captured standard output was cut ({} bytes retained, limit \
                             {limit} bytes), so it is not a complete report and is not read as one",
                            report.stdout.len()
                        ),
                    });
                }
                if let Err(e) = fs::write(inv.output_dir.join(name), &report.stdout) {
                    return Outcome2::Refused(Refused::MalformedOutput {
                        name: name.into(),
                        reason: format!("the captured standard output could not be held: {e}"),
                    });
                }
            }
            match adopt_validated(inv, &lines, status != 0, cancel, store) {
                Ok((outputs, diagnostics)) => completed(outputs, diagnostics),
                // A findings tool that exited non-zero and left no readable report: the tool
                // itself failed, and nothing was adopted.
                Err(refused) if status != 0 => Outcome2::Failed(format!(
                    "{} exited {status} and left no readable report: {}",
                    adapter.program,
                    refused.words()
                )),
                Err(refused) => Outcome2::Refused(refused),
            }
        }
        Outcome::Completed(other) => Outcome2::Failed(format!(
            "a tool run was answered with {}, which no foreign program can send",
            other.words()
        )),
    }
}

/// The most lines of one capture that travel as diagnostics. The capture itself is bounded by
/// [`MAX_CAPTURE`]; this bounds what a Tools view is shown of it.
pub const CAPTURE_LINES: usize = 64;

/// The most lines of error output a failure names: the end of it, where a compiler or a linker
/// says why it stopped.
pub const FAILURE_LINES: usize = 24;

/// What a failed tool said last, for its failure: the final [`FAILURE_LINES`] of a captured
/// stream, or nothing when it said nothing. A capture cut at [`MAX_CAPTURE`] is named as cut, since
/// its end is then not the tool's last word.
fn last_words(stream: &str, bytes: &[u8], truncated: bool) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let shown = &lines[lines.len().saturating_sub(FAILURE_LINES)..];
    format!(
        "; its {stream}{} ends:\n{}",
        if truncated {
            format!(" (cut at {MAX_CAPTURE} bytes)")
        } else {
            String::new()
        },
        shown.join("\n")
    )
}

/// One capture as diagnostic lines: at most [`CAPTURE_LINES`] of it, with a truncated capture
/// **named as truncated** so nobody reads a cut stream as the whole of what the tool said.
fn captured(what: &str, bytes: &[u8], truncated: bool) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    if bytes.is_empty() {
        return lines;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            let all = text.lines().count();
            lines.extend(
                text.lines()
                    .take(CAPTURE_LINES)
                    .map(|line| format!("{what}: {line}")),
            );
            if all > CAPTURE_LINES {
                lines.push(format!(
                    "{what}: {} further line(s) are not shown",
                    all - CAPTURE_LINES
                ));
            }
        }
        Err(e) => lines.push(format!("{what}: {} bytes of unreadable text: {e}", bytes.len())),
    }
    if truncated {
        lines.push(format!(
            "{what} was cut at {MAX_CAPTURE} bytes: what is above is not all of it"
        ));
    }
    lines
}

/// Collects, validates and adopts one invocation's declared outputs, and says what they report.
/// Every refusal leaves the store untouched.
fn adopt_validated(
    inv: &Invocation,
    lines: &[String],
    violation_exit: bool,
    cancel: &Cancel,
    store: &mut dyn Adopt,
) -> Result<(Vec<Adopted>, Vec<String>), Refused> {
    let staged = Staged::collect(inv.adapter, &inv.output_dir)?;
    staged.validate()?;
    let findings = staged.diagnostics();
    if inv.adapter.id == kicad::ERC.id && violation_exit && findings.is_empty() {
        return Err(Refused::MalformedOutput {
            name: "erc.json".into(),
            reason: "KiCad signalled violations but its report lists none".into(),
        });
    }
    let revoked = || cancel.is_cancelled();
    let outputs = staged.adopt_into(&inv.hold_dir, &revoked, store)?;
    let mut diagnostics = lines.to_vec();
    diagnostics.extend(findings);
    for name in staged.discarded() {
        diagnostics.push(format!("discarded undeclared staged file {name:?}"));
    }
    Ok((outputs, diagnostics))
}

/// The shape check most text reports share: valid UTF-8, not empty, no NUL byte, and no line
/// longer than 64 KiB.
pub fn text(name: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err(format!("{name} is empty"));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    if text.contains('\0') {
        return Err(format!("{name} holds a NUL byte"));
    }
    if text.lines().any(|line| line.len() > 64 * 1024) {
        return Err(format!("{name} holds a line past 64 KiB"));
    }
    Ok(())
}

/// The validator of an adapter that declares no output: nothing may be adopted from it.
pub fn nothing(name: &str, _bytes: &[u8]) -> Result<(), String> {
    Err(format!("{name} is not a declared output of this adapter"))
}

/// The diagnoser of an output that says nothing a reader can summarise.
pub fn no_diagnostics(_name: &str, _bytes: &[u8]) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_adapter_declares_a_closed_contract() {
        for a in adapters() {
            assert!(!a.id.is_empty() && !a.program.is_empty(), "{}", a.id);
            assert!(!a.reviewed.is_empty(), "{} names no reviewed version", a.id);
            assert_eq!(
                a.requirement,
                Requirement::Confined,
                "{} must have no degraded mode",
                a.id
            );
            assert!(a.max_output_bytes <= MAX_OUTPUT_BYTES, "{}", a.id);
            for arg in a.arguments {
                match arg {
                    // A declared input, or the one member the adapter writes for itself from a
                    // fixed template after the caller's tree is staged.
                    Arg::Input(name) => assert!(
                        a.inputs.contains(name)
                            || a.writes_its_own().map(|(member, _)| member) == Some(*name),
                        "{}: {name}",
                        a.id
                    ),
                    Arg::Output(name) => assert!(a.declares(name), "{}: {name}", a.id),
                    Arg::Choice { allowed, .. } => assert!(!allowed.is_empty(), "{}", a.id),
                    Arg::Word(word) => assert!(!word.is_empty(), "{}", a.id),
                }
            }
            for name in a.outputs {
                assert!(staging::plain_name(name), "{}: {name}", a.id);
                assert!(
                    *name != a.stdout && *name != a.stderr,
                    "{}: a declared output may not be a capture file",
                    a.id
                );
            }
            // A capture-backed output must be one of the declared ones: it is written under that
            // name and then validated like any other.
            if let Some(name) = a.from_stdout {
                assert!(a.declares(name), "{}: {name}", a.id);
            }
            assert_eq!((a.stdout, a.stderr), (STDOUT, STDERR), "{}", a.id);
            // What the tool may read and execute is a reviewed set of absolute paths, never a
            // pattern and never the whole file system.
            let readable = declared_readable(a);
            assert!(!readable.is_empty(), "{}", a.id);
            for path in &readable {
                assert!(path.starts_with('/'), "{}: {path}", a.id);
                assert!(
                    !path.contains('*') && !path.contains('?') && *path != "/",
                    "{}: {path} is a wildcard, not a reviewed path",
                    a.id
                );
            }
            assert_eq!(adapter(a.id).map(|found| found.id), Some(a.id));
        }
        assert!(adapter("kicad.sch.anything").is_none());
        // The per-capability registries name registered capabilities and nothing else.
        for id in STAGES_A_TREE
            .iter()
            .chain(RUNS_WHAT_IT_WRITES.iter())
            .chain(NEEDS_NETWORK.iter())
            .chain(PRODUCES_A_DIRECTORY.iter().map(|(id, _)| id))
        {
            assert!(adapter(id).is_some(), "{id}");
        }
        // The two grants are disjoint by declaration: a dependency fetch compiles nothing and a
        // build has no network.
        for id in NEEDS_NETWORK {
            assert!(
                !RUNS_WHAT_IT_WRITES.contains(&id),
                "{id} may not hold both grants"
            );
        }
        // A declared directory output is one of its adapter's declared outputs, and is the only
        // one it has: nothing else of that job is adopted by hash.
        for (id, name) in PRODUCES_A_DIRECTORY {
            let a = adapter(id).unwrap_or_else(|| panic!("{id}"));
            assert!(a.declares(name), "{id}: {name}");
            assert_eq!(a.outputs.len(), 1, "{id}");
            assert_eq!(a.outputs[0], name, "{id}");
            assert_eq!(a.produces_a_directory(), Some(name));
        }
        for (id, member, why) in WRITES_ITS_OWN {
            let a = adapter(id).unwrap_or_else(|| panic!("{id}"));
            assert!(a.stages_a_tree(), "{id} writes a member of a tree it is not given");
            assert!(!member.is_empty() && !why.is_empty(), "{id}");
            assert!(
                !a.inputs.contains(&member),
                "{id}: a caller does not supply the member the adapter writes"
            );
        }
    }

    #[test]
    fn a_capture_is_shown_bounded_and_a_cut_one_says_it_was_cut() {
        assert!(captured("standard output", b"", false).is_empty());
        let said = captured("standard output", b"v(sense) = 2.5\n", false);
        assert_eq!(said, ["standard output: v(sense) = 2.5"]);
        let many: String = (0..CAPTURE_LINES + 5).map(|i| format!("line {i}\n")).collect();
        let tail = last_words("standard output", many.as_bytes(), true);
        assert!(tail.contains("standard output (cut at"));
        assert!(tail.contains(&format!("line {}", CAPTURE_LINES + 4)));
        assert_eq!(tail.lines().count(), 1 + FAILURE_LINES.min(CAPTURE_LINES + 5));
        assert_eq!(last_words("error output", b"", false), "");
        let shown = captured("error output", many.as_bytes(), true);
        assert_eq!(shown.len(), CAPTURE_LINES + 2, "the lines, a count, a cut");
        assert!(shown[CAPTURE_LINES].contains("5 further line(s)"));
        assert!(
            shown[CAPTURE_LINES + 1].contains("was cut at"),
            "a cut capture says so: {:?}",
            shown[CAPTURE_LINES + 1]
        );
    }

    #[test]
    fn a_missing_hold_is_an_unavailable_job_and_never_a_degraded_run() {
        use crate::limits::Hold;
        let held = |hold: Hold| Enforcement {
            memory: hold.clone(),
            cpu: hold.clone(),
            processes: hold.clone(),
            files: hold.clone(),
            system_calls: hold.clone(),
            network: hold,
            staging: crate::limits::Staging::NoExecute,
            interfaces: crate::limits::Interfaces::None,
        };
        let all = held(Hold::Kernel("k".into()));
        assert_eq!(isolation(Some(&all), Requirement::Confined), Ok(()));
        // A declared network is a grant too: the job it belongs to is as confined as any other,
        // and the namespace it did not get refuses nothing.
        let mut fetch = held(Hold::Kernel("k".into()));
        fetch.network = Hold::Missing("no namespace was made for it".into());
        fetch.interfaces = crate::limits::Interfaces::Declared {
            declared_by: cargo::VENDOR.id.into(),
        };
        assert_eq!(isolation(Some(&fetch), Requirement::Confined), Ok(()));
        fetch.memory = Hold::Missing("no cgroup".into());
        assert_eq!(
            isolation(Some(&fetch), Requirement::Confined),
            Err(Refused::NoIsolation(vec!["memory"]))
        );
        // The declared grant decides nothing here: a job whose staging tree was executable is as
        // confined as any other, and what refuses a job is still a limit the kernel did not hold.
        let mut declared = held(Hold::Kernel("k".into()));
        declared.staging = crate::limits::Staging::Executable {
            declared_by: cargo::BUILD.id.into(),
        };
        assert_eq!(isolation(Some(&declared), Requirement::Confined), Ok(()));
        declared.network = Hold::Missing("no namespace".into());
        assert_eq!(
            isolation(Some(&declared), Requirement::Confined),
            Err(Refused::NoIsolation(vec!["network"]))
        );
        let mut some = all;
        some.system_calls = Hold::Missing("no seccomp".into());
        assert_eq!(
            isolation(Some(&some), Requirement::Confined),
            Err(Refused::NoIsolation(vec!["system calls"]))
        );
        assert_eq!(
            isolation(None, Requirement::Confined),
            Err(Refused::NoIsolation(HOLDS.to_vec()))
        );
        assert_eq!(isolation(None, Requirement::LabelTrusted), Ok(()));
    }
}
