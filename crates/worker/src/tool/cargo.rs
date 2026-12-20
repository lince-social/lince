//! The two reviewed Cargo invocations (Ailuros 14 Firmware):
//!
//! | Capability | Arguments |
//! | --- | --- |
//! | [`BUILD`] | `build --locked --offline --release --target <target> --manifest-path <manifest> --config <project config> --config <vendored>` |
//! | [`VENDOR`] | `vendor --locked --manifest-path <manifest> --versioned-dirs <vendor>` |
//!
//! They are the two halves of one chain and are deliberately separate jobs: the fetch is the one
//! reviewed capability granted a network, and the build is the one granted an executable staging
//! tree. Neither grant is ever held by the same job, and a reader can see which is which from
//! [`crate::tool::NEEDS_NETWORK`] and [`crate::tool::RUNS_WHAT_IT_WRITES`] without reading any
//! code.
//!
//! **Cargo and build scripts run as an explicit isolated job.** A build script is ordinary code
//! from the crate graph and runs on the build host, so a firmware build is a foreign tool
//! invocation like any other: it is reserved, confined, bounded in time and memory, and its
//! descendants are ended with it. It is never a side effect of opening a project, selecting a
//! board or restoring a session.
//!
//! **There is no device path here, at all.** This adapter compiles. It cannot write to a board,
//! because it has no device handle, no port, no transport and no address to write to, and because
//! [`crate::launcher`] gives it a network namespace with no interfaces and no readable path
//! outside its own invocation folder. Installation, enrollment and physical activation have
//! **separate authorization and separate evidence**, through the authorized device adapter in
//! `crates/ailuros`: a job result, a rollback, a restored session or a shared file cannot
//! activate a device, and a successful build here is not evidence that any image was installed or
//! that a running image was verified.
//!
//! **It is handed a project, not handles.** `cargo.build` is the one capability listed in
//! [`crate::tool::STAGES_A_TREE`]: its closure is a [`Closure`](crate::closure::Closure) tree
//! whose members keep their project-relative paths, written into this job's own read-only input
//! folder by [`Closure::stage_into`](crate::closure::Closure::stage_into). The tool therefore
//! opens a real `Cargo.toml` with its `Cargo.lock` and `src/` beside it — [`MANIFEST`] is the
//! entry point `--manifest-path` names — and the whole copy goes with the job. A tree member
//! takes no input handle, so the launcher's handle limit does not bound it; the file count and
//! the bytes do ([`crate::closure::admit`]).
//!
//! **Its dependencies come from a declared vendored directory, or the job is unavailable.**
//! `CARGO_HOME` is empty and inside staging, the namespace has no interfaces and `--offline` is
//! fixed, so every locked dependency must already be present. The caller declares one directory;
//! it is granted read and execute like any other declared readable path, never written, and its
//! path is filled into [`vendored_config`] — this adapter's own template, passed with `--config`,
//! which outranks every other configuration file. Without it the job is
//! [`Outcome2::Unavailable`](crate::tool::Outcome2::Unavailable) naming the directory and the
//! step that produces one ([`NEEDS_A_VENDORED_REGISTRY`] names [`VENDOR`], which runs `cargo
//! vendor` as its own isolated job with the one network grant); the build job itself never
//! fetches anything.
//!
//! **`--locked` is part of the contract.** A build that would change `Cargo.lock` is refused by
//! Cargo itself, so the dependency set in the project is the dependency set that was built. An
//! absent dependency must identify the missing package rather than reaching the network; the
//! network namespace makes that failure the only possible one.
//!
//! **The target is a closed set.** A Rust target triple reaches `argv`, so it is an
//! [`Arg::Choice`] over the targets this trail selected, never caller text.
//!
//! # A build script runs here, and this adapter declares that it does
//!
//! A build script is compiled into `target/` and then **executed from there**, so a build needs
//! one directory that is both writable and executable. This adapter declares that need
//! ([`crate::tool::Adapter::runs_what_it_writes`], listed in
//! [`crate::tool::RUNS_WHAT_IT_WRITES`]), and the shim grants it
//! [`Access::ReadWriteExecute`](crate::landlock::Access::ReadWriteExecute) over **this job's own
//! staging folder and nothing else**. A compiler is a code-execution tool by definition, and
//! Ailuros 14 asks for exactly this: *run Cargo and build scripts as explicit isolated jobs*.
//!
//! What a build script can therefore do: run code it compiled itself, seconds earlier, inside a
//! scratch directory that was made for this job and is deleted when the job ends. What it still
//! cannot do, unchanged by this grant:
//!
//! - **reach the network.** The worker has its own network namespace with no interfaces, and
//!   `--offline` is a fixed word of `argv` as well, so a dependency that is not already present is
//!   named rather than fetched;
//! - **read anything outside the bounded set.** Its own staging tree, the adapter's declared
//!   read-only paths and the selected toolchain, and nothing else: no `$HOME`, no `~/.cargo`, no
//!   Cargo configuration file of a person's own, no credential or registry token, no project
//!   directory, no device node;
//! - **outlive its job.** The four termination mechanisms of [`crate::launcher`] end every
//!   descendant, and the staging tree goes with the job;
//! - **exceed its ceilings.** Memory, CPU, task and wall-clock limits held by the kernel like every
//!   other reviewed tool's, sized for a real firmware build ([`Limits::FIRMWARE_BUILD`]): Cargo,
//!   every `rustc` and every build script count against them together.
//!
//! # The compiler is the selected toolchain's own
//!
//! Cargo finds `rustc` through `PATH` unless `RUSTC` names one, and `PATH` here is `/usr/bin`. A
//! builder who selected a pinned toolchain's `cargo` would otherwise get the system `rustc`
//! silently — another version, usually without the bare-metal target's standard library. So
//! [`crate::tool::run`] sets `RUSTC` to the `rustc` **beside the selected `cargo`** and grants read
//! and execute over exactly that program and its toolchain's `lib/` (the compiler's own shared
//! libraries, every installed target's standard library and the bundled `rust-lld`), and over
//! nothing else of that installation ([`toolchain`]). For `/usr/bin/cargo` that is `/usr/bin/rustc`
//! and `/usr/lib`, which were already declared. For a rustup toolchain it is one directory under
//! `~/.rustup/toolchains/<toolchain>/`: no Cargo home, no configuration and no credential lives
//! there, and nothing else under a home directory is granted.
//!
//! The grant is visible without reading code: the Tools view row says *runs what it writes*, and
//! every job's [`Enforcement`](crate::limits::Enforcement) carries
//! `staging: executable, as cargo.build declares`, with [`Trust`](crate::limits::Trust) reading
//! "confined, with an executable staging tree". [`build_script`] still answers, from this
//! invocation's own staged manifest and sources, **whether** a build script is part of the graph —
//! as a reported fact in the job's diagnostics ([`crate::tool::declared_facts`]), never as a
//! refusal.

use std::fs;
use std::path::{Path, PathBuf};

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Invocation, Redistribute, Rights, STDERR, STDOUT};

/// The project tree's own members, by the project-relative path they are staged at. These are
/// this adapter's [`Adapter::inputs`]: a tool that is handed a tree names its members by path, and
/// [`MANIFEST`] is the entry point `--manifest-path` points at.
pub const MANIFEST: &str = "Cargo.toml";
pub const LOCKFILE: &str = "Cargo.lock";
pub const TOOLCHAIN_FILE: &str = "rust-toolchain.toml";
/// The project's own Cargo configuration, passed with `--config` **before** this adapter's
/// [`VENDORED_CONFIG`].
///
/// Cargo discovers configuration from its working directory, and a confined build's working
/// directory is its staging folder, not the staged project: without this word the project's
/// `.cargo/config.toml` is never read. For the ESP32-C3 project that file carries
/// `-C link-arg=-Tlinkall.x`, the board layer's linker script, and a build that skips it fails to
/// link with every peripheral and interrupt symbol undefined. `--config` files merge left to right,
/// so the adapter's own replacement, given last, still wins every key both of them set.
pub const PROJECT_CONFIG: &str = ".cargo/config.toml";
/// The directory a build leaves, by the name [`STAGING_ENVIRONMENT`] gives `CARGO_TARGET_DIR`
/// inside the staging folder. It holds the linked program at `<triple>/release/<binary>`, which
/// is what the image step reads.
///
/// It is a **directory** output ([`crate::tool::PRODUCES_A_DIRECTORY`]), moved out of the staging
/// folder to the destination the caller named before the folder is removed. Without that the ELF
/// went with the folder and no image step could ever read it.
pub const TARGET_DIR: &str = "target";
/// The member **this adapter writes itself**, from [`vendored_config`], after the caller's tree is
/// staged: the Cargo configuration that replaces `crates-io` with the declared vendored registry.
/// It is passed with `--config`, which outranks every other configuration file, so the
/// replacement is this file's and no project in the tree can quietly point the build elsewhere.
/// A caller's tree that already holds this path is refused rather than overwritten
/// ([`crate::tool::WRITES_ITS_OWN`]).
pub const VENDORED_CONFIG: &str = ".lince/vendored-registry.toml";
/// What a job says when no vendored registry was declared. It names the directory and the
/// alternative, because the alternative is never a fetch: the worker has a network namespace with
/// no interfaces and `--offline` is a fixed word of `argv`.
pub const NEEDS_A_VENDORED_REGISTRY: &str =
    "this build resolves every locked dependency from a vendored registry directory, which was \
     not declared. Run the reviewed `cargo.vendor` capability — the step that produces one, by \
     running `cargo vendor --locked --versioned-dirs` as its own isolated job, and the only \
     reviewed capability granted a network — and declare the directory it wrote: it is granted \
     read and execute, never written, and its path is filled into this adapter's own \
     configuration template rather than into any argument. Fetching it from *this* job is not an \
     alternative — this job has no network interfaces and `--offline` is a fixed word of argv";

/// The directory [`VENDOR`] writes, by the relative name it is given on the command line: a tree
/// of every locked dependency's source, which is exactly what [`BUILD`] then reads as its one
/// declared read-only directory.
///
/// It is a **directory** output, so it is never adopted by hash
/// ([`crate::tool::PRODUCES_A_DIRECTORY`]): the launcher moves it out of the staging folder to
/// the destination the caller named, before the folder is removed.
pub const VENDOR_DIR: &str = "vendor";

/// What a vendor job says when no destination for that directory was named. Nothing inside a
/// job's staging folder outlives the job, so a tree with nowhere to go would simply be deleted.
pub const NEEDS_A_DESTINATION: &str =
    "a vendor job writes a directory, not a file: name where it goes with \
     `Invocation::produces_into`, as an absolute path that does not exist yet";

/// The targets this adapter was reviewed for: the C3 head, its atomic sibling, the Laboratory
/// emulator's RV32I subset (the controller's portable half, built to be emulated), the qualified
/// S3 camera board's ESP-IDF target, and the host triples this workspace is built and tested on
/// for the pure-Rust host tests.
pub const TARGETS: &[&str] = &[
    "riscv32imc-unknown-none-elf",
    "riscv32i-unknown-none-elf",
    "riscv32imac-unknown-none-elf",
    "xtensa-esp32s3-espidf",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
];

/// This host's triple, when it is one of the reviewed ones. `None` on a host this adapter was not
/// reviewed for, which is a refusal rather than a guess.
pub fn host() -> Option<&'static str> {
    let triple = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
        _ => return None,
    };
    TARGETS.iter().copied().find(|target| *target == triple)
}

/// `cargo build --locked --offline --target <target> --manifest-path <manifest>`.
pub const BUILD: Adapter = Adapter {
    id: "cargo.build",
    program: "cargo",
    // 1.93.0 is the toolchain the ESP32-C3 project pins (`RUST_TOOLCHAIN` in
    // `crates/ailuros/src/project/c3.rs`); its `build` arguments are the ones above, unchanged.
    reviewed: &["1.90.0", "1.91.0", "1.92.0", "1.93.0"],
    arguments: &[
        Arg::Word("build"),
        Arg::Word("--locked"),
        // The namespace has no interfaces, so nothing can be fetched; this makes Cargo say that
        // in its own words, and keeps a build script that starts Cargo itself offline too.
        Arg::Word("--offline"),
        // The firmware trail builds the release profile and records it in the artifact
        // (`PROFILE` in `crates/ailuros/src/project/c3.rs`), and the profile is what decides the
        // directory the ELF lands in: `target/<triple>/release/<binary>`, which is where the
        // image step then reads it from. A build whose profile did not match the artifact's would
        // record a profile it had not built.
        Arg::Word("--release"),
        Arg::Word("--target"),
        Arg::Choice {
            name: "target",
            allowed: TARGETS,
        },
        Arg::Word("--manifest-path"),
        // The staged tree's entry point: a real `Cargo.toml`, with `Cargo.lock` and `src/` beside
        // it, written at those paths by `Closure::stage_into`.
        Arg::Input(MANIFEST),
        // The project's own configuration: Cargo would not find it from the staging folder it
        // runs in. See [`PROJECT_CONFIG`].
        Arg::Word("--config"),
        Arg::Input(PROJECT_CONFIG),
        // The source replacement this adapter wrote itself, given last: `--config` files merge
        // left to right, so a locked dependency is resolved from the declared vendored directory
        // and from nowhere else, whatever the project's configuration says.
        Arg::Word("--config"),
        Arg::Input(VENDORED_CONFIG),
    ],
    // A tree, not handles: each name is the project-relative path the member is staged at.
    inputs: &[MANIFEST, LOCKFILE, TOOLCHAIN_FILE, PROJECT_CONFIG],
    needs: &[
        "the pinned toolchain and the selected target's standard library, already installed",
        "a project tree, not named handles: `Cargo.toml` with `Cargo.lock` and `src/` beside it, \
         staged at those paths inside this job's own read-only input folder",
        "a vendored registry directory holding every locked dependency, declared by the caller \
         and granted read and execute: the namespace has no interfaces and `--offline` is a fixed \
         word, so a missing package is named, never fetched",
        "the linker and linker script the board layer selects: a bare-metal RISC-V build links \
         with the `rust-lld` that ships inside the toolchain's own rustlib tree, which is why \
         that tree is declared whole rather than file by file",
        "a staging folder that is executable as well as writable, because a build script is \
         compiled into it and then run from it: declared by this adapter alone and reported with \
         every job",
        "the selected `cargo`'s own toolchain: `RUSTC` names the `rustc` beside it, and that \
         program and the toolchain's `lib/` are granted read and execute. A pinned rustup \
         toolchain is selected by its `cargo`; nothing else under a home directory is granted",
        "a destination for the target directory it leaves, outside its staging folder, because \
         the linked program is in it and nothing inside that folder outlives the job",
    ],
    // The compiler, the standard libraries and the linker Cargo starts. Read and execute: Cargo
    // execs `rustc`, which execs the linker driver. Nothing under a home directory is named, so
    // no Cargo configuration file, credential file or registry token is reachable. The one
    // addition at run time is the selected toolchain's own `rustc` and `lib/` ([`toolchain`]):
    // for a rustup toolchain that is `~/.rustup/toolchains/<name>/{bin/rustc,lib}`, never
    // `~/.cargo` and never a whole home directory.
    //
    // An entry that is absent on a host is left out of the grant rather than refused
    // (`readable_here`), and an entry that is **missing from this list** shows up as the tool
    // failing to start — never as a quiet widening. That is the safe direction, and it is why
    // this list is read from the top when a build will not start.
    runtime: &[
        // The toolchain: `rustc`, every target's standard library, and the bundled linkers
        // (`rust-lld`, `gcc-ld`) a `riscv32imc-unknown-none-elf` link uses.
        "/usr/lib/rustlib",
        "/usr/bin/rustc",
        "/usr/bin/cargo",
        // The C toolchain a build script that compiles C needs, and the linker driver a hosted
        // target links with. `cc` reads headers, so the system include tree is named too.
        "/usr/bin/cc",
        "/usr/bin/ld",
        "/usr/bin/ar",
        "/usr/lib/gcc",
        "/usr/libexec/gcc",
        "/usr/include",
        // Rust's `Command::output` opens it as the standard input of every program Cargo and
        // `rustc` start; without it that start fails "Permission denied". Read only: a device
        // with nothing in it, and not a program the kernel will execute.
        "/dev/null",
    ],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: crate::tool::supported,
    // One declared output, and it is a directory: the target directory, never adopted by hash,
    // moved out of staging to the destination the caller named ([`crate::tool::PRODUCES_A_DIRECTORY`]).
    outputs: &[TARGET_DIR],
    max_output_bytes: 0,
    validate: crate::tool::nothing,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits::FIRMWARE_BUILD,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "MIT OR Apache-2.0",
        redistribute: Redistribute::Permitted,
        notes: "Rust and esp-hal generally offer MIT or Apache-2.0 terms, but the entry that \
                matters is the actual resolved crate graph with the features this build enables, \
                the linked objects, the boot chain and any precompiled vendor library: \
                permission to distribute a binary does not supply its buildable source, and a \
                purchased device's boot ROM and vendor firmware are separate items with their \
                own update authority",
    },
    note: "this build compiles code and runs it: a build script is compiled into the job's \
           staging folder and executed from there, which is what `cargo build` means and what \
           Ailuros 14 asks for. The grant is one directory — this job's own staging tree, made \
           fresh and removed when the job ends — and nothing else changes: no network, memory, \
           CPU, task and wall-clock ceilings held by the kernel, no $HOME, no Cargo configuration \
           or credential of a person's own, and no path outside that tree, the selected \
           toolchain and the declared read-only inputs. A graph \
           that carries a build script is reported in the job's diagnostics, so a reader knows \
           one ran",
};

/// Only a disposable worker store receives the raw graph. Package IDs and source URLs can
/// include local paths and credentials. Only the reviewed projection belongs in a project.
pub const METADATA_REPORT: &str = "metadata.json";
pub const MAX_METADATA: usize = 16 * 1024 * 1024;

/// Ask Cargo to resolve default and manifest-enabled features for the selected target.
/// Cargo queries rustc for target configuration. No project binary or build script runs.
pub const METADATA: Adapter = Adapter {
    id: "cargo.metadata",
    program: "cargo",
    reviewed: BUILD.reviewed,
    arguments: &[
        Arg::Word("metadata"),
        Arg::Word("--format-version"),
        Arg::Word("1"),
        Arg::Word("--locked"),
        Arg::Word("--offline"),
        Arg::Word("--filter-platform"),
        Arg::Choice {
            name: "target",
            allowed: TARGETS,
        },
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        Arg::Word("--config"),
        Arg::Input(VENDORED_CONFIG),
    ],
    inputs: &[MANIFEST, LOCKFILE],
    needs: &[
        "the project manifest, lockfile and target sources",
        "an offline directory of locked dependencies, empty for a path-only workspace",
        "the selected toolchain's rustc to read the target configuration",
    ],
    runtime: &["/usr/bin/rustc", "/usr/lib/rustlib", "/dev/null"],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: Some(METADATA_REPORT),
    unsupported: crate::tool::supported,
    outputs: &[METADATA_REPORT],
    max_output_bytes: MAX_METADATA as u64,
    validate: validate_metadata,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits {
        memory: 512 << 20,
        cores: 1,
        processes: 16,
        wall: std::time::Duration::from_secs(60),
    },
    requirement: Requirement::Confined,
    rights: BUILD.rights,
    note: "Locked offline graph for one target. No build, network, credential or executable \
           staging grant. Detected license names need a separate review.",
};

fn validate_metadata(name: &str, bytes: &[u8]) -> Result<(), String> {
    if name != METADATA_REPORT || bytes.len() > MAX_METADATA {
        return Err("Expected one bounded Cargo metadata report".into());
    }
    let report: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "Cargo metadata is incomplete or invalid JSON")?;
    if report["version"] != 1
        || !report["packages"].as_array().is_some_and(|v| (1..=4096).contains(&v.len()))
        || !report["workspace_members"].as_array().is_some_and(|v| !v.is_empty())
        || !report["resolve"]["nodes"].as_array().is_some_and(|v| (1..=4096).contains(&v.len()))
    {
        return Err("Expected a resolved version 1 Cargo graph of at most 4096 crates".into());
    }
    Ok(())
}

/// The host triples [`TEST`] runs a project's own tests on: the ones this workspace is built and
/// tested on. A test binary runs where it was built, so a bare-metal target is never one.
pub const HOST_TARGETS: &[&str] = &["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"];

/// The captured standard output of [`TEST`]: the test harness's own report, one line per test.
pub const TEST_REPORT: &str = "tests.txt";

/// The most bytes [`TEST_REPORT`] may hold. A larger capture is refused unread, never cut.
pub const MAX_TEST_REPORT: u64 = 1024 * 1024;

/// `cargo test --locked --offline --target <host> --manifest-path <manifest> --config <project
/// config> --config <vendored> --lib --no-fail-fast -- --test-threads=1 --color never`: **the
/// project's own unit tests**, compiled for this host and run, in one confined job.
///
/// It is [`BUILD`] with one more grant spent the same way: the test binary is compiled into the
/// job's own staging folder and executed from there ([`crate::tool::RUNS_WHAT_IT_WRITES`]). The
/// same tree is staged ([`crate::tool::STAGES_A_TREE`]), the same vendored registry is the only
/// source of a locked dependency ([`crate::tool::WRITES_ITS_OWN`]), `--offline` is fixed and the
/// namespace has no interfaces. `--lib` keeps it to the package's own library tests: no
/// dependency's tests, no documentation tests, no example. It runs only when a person asks.
///
/// The report is the captured standard output ([`TEST_REPORT`], at most [`MAX_TEST_REPORT`]
/// bytes); a non-zero exit with a complete report is the harness saying a test failed
/// (`exit_code_violations`), and a capture with no `test result:` line — a compile error, a
/// crash — is refused rather than read as a pass. [`test_results`] reads each test's name and
/// whether it passed.
pub const TEST: Adapter = Adapter {
    id: "cargo.test",
    program: "cargo",
    reviewed: BUILD.reviewed,
    arguments: &[
        Arg::Word("test"),
        Arg::Word("--locked"),
        Arg::Word("--offline"),
        Arg::Word("--target"),
        Arg::Choice {
            name: "target",
            allowed: HOST_TARGETS,
        },
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        Arg::Word("--config"),
        Arg::Input(PROJECT_CONFIG),
        Arg::Word("--config"),
        Arg::Input(VENDORED_CONFIG),
        Arg::Word("--lib"),
        Arg::Word("--no-fail-fast"),
        Arg::Word("--"),
        Arg::Word("--test-threads=1"),
        Arg::Word("--color"),
        Arg::Word("never"),
    ],
    inputs: &[MANIFEST, LOCKFILE, TOOLCHAIN_FILE, PROJECT_CONFIG],
    needs: &[
        "the pinned toolchain and this host's standard library, already installed",
        "a project tree: `Cargo.toml` with `Cargo.lock` and `src/` beside it",
        "a vendored registry directory holding every locked dependency, declared by the caller: \
         `--offline` is fixed and the namespace has no interfaces",
        "a staging folder that is executable as well as writable, because the test binary is \
         compiled into it and run from it",
    ],
    runtime: BUILD.runtime,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: Some(TEST_REPORT),
    unsupported: crate::tool::supported,
    outputs: &[TEST_REPORT],
    max_output_bytes: MAX_TEST_REPORT,
    validate: validate_tests,
    diagnose: diagnose_tests,
    exit_code_violations: true,
    limits: Limits::FIRMWARE_BUILD,
    requirement: Requirement::Confined,
    rights: BUILD.rights,
    note: "this job compiles the project's own library tests for this host and runs them inside \
           its own staging folder, offline and confined: no network, no $HOME, no Cargo \
           configuration or credential of a person's own, and the kernel's memory, CPU, task and \
           wall-clock ceilings. A failing test is a report, not a broken job",
};

/// Each test the harness reported in `report`, by its full name, and whether it passed. An
/// ignored test is not listed: it neither passed nor failed.
pub fn test_results(report: &[u8]) -> Vec<(String, bool)> {
    String::from_utf8_lossy(report)
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("test ")?;
            let (name, verdict) = rest.rsplit_once(" ... ")?;
            match verdict.trim() {
                "ok" => Some((name.trim().to_owned(), true)),
                "FAILED" => Some((name.trim().to_owned(), false)),
                _ => None,
            }
        })
        .collect()
}

/// A report is complete only when the harness printed its summary.
fn validate_tests(name: &str, bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text"))?;
    if !text.lines().any(|line| line.starts_with("test result: ")) {
        return Err(format!(
            "{name} has no `test result:` line: the tests did not compile or did not finish"
        ));
    }
    Ok(())
}

/// One line per test, and the harness's summary.
fn diagnose_tests(_: &str, bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<String> = test_results(bytes)
        .into_iter()
        .map(|(name, passed)| format!("{name}: {}", if passed { "passed" } else { "failed" }))
        .collect();
    lines.extend(
        text.lines()
            .filter(|line| line.starts_with("test result: "))
            .map(str::to_owned),
    );
    lines
}

/// `cargo vendor --locked --manifest-path <manifest> --versioned-dirs <vendor>`: the step that
/// produces the directory [`BUILD`] resolves from, and **the one reviewed capability granted a
/// network** ([`crate::tool::NEEDS_NETWORK`]).
///
/// This is Cargo's own answer to "make an offline-reproducible dependency set", run as itself: no
/// fetcher is written here, no registry protocol is spoken here, and nothing here decides which
/// packages a graph needs — `--locked` makes Cargo refuse a graph that would change `Cargo.lock`,
/// so what is vendored is what the project already locked. `--versioned-dirs` puts each package
/// in a directory named with its version, which is what makes the result stable to read back.
///
/// **It is handed a project, not handles**, for the same reason [`BUILD`] is
/// ([`crate::tool::STAGES_A_TREE`]): Cargo resolves a manifest with its lockfile and its sources
/// beside it, and a renamed handle is not a project.
///
/// **What the network grant is, and what it is not.** The launcher unshares the user namespace
/// for this job and keeps this program's network namespace; the word `--network` is on the shim's
/// own argv, so `ps` shows it, and the job's
/// [`Enforcement`](crate::limits::Enforcement) says "interfaces: reachable, as cargo.vendor
/// declares" with a trust of "confined, with the network reachable". Everything else is a
/// confined job exactly as before: the same memory, CPU, process and descriptor ceilings, a
/// staging tree it alone may write and that is removed with the job, the declared read-only paths
/// and nothing outside them, no `$HOME`, no `~/.cargo`, no Cargo configuration of a person's own.
/// `CARGO_HOME` is a folder inside staging ([`VENDOR_STAGING_ENVIRONMENT`]), so **no registry
/// token can be read and none can be written**.
///
/// The grant is **two-sided**, and both sides are declared by this one capability: the namespace
/// keeps its interfaces ([`crate::launcher`] unshares the user namespace alone for such a job),
/// and the system-call filter admits exactly `socket`, `connect` and `bind`
/// ([`crate::seccomp::NETWORK_CALLS`]). `listen`, `accept` and `accept4` stay refused — a fetch
/// never accepts an inbound connection. Either side alone leaves the job unable to fetch rather
/// than quietly unconfined.
pub const VENDOR: Adapter = Adapter {
    id: "cargo.vendor",
    program: "cargo",
    reviewed: &["1.90.0", "1.91.0", "1.92.0", "1.93.0"],
    arguments: &[
        Arg::Word("vendor"),
        // The locked graph, or nothing: a vendor run that would change `Cargo.lock` is refused by
        // Cargo itself, so the set that is fetched is the set the project already committed to.
        Arg::Word("--locked"),
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        // Each package in a directory named with its version. A flag, not a value: the directory
        // that follows is `cargo vendor`'s positional argument.
        Arg::Word("--versioned-dirs"),
        Arg::Output(VENDOR_DIR),
    ],
    // A tree, not handles: each name is the project-relative path the member is staged at. The
    // sources travel with it — Cargo parses a manifest's targets, so a project without its `src/`
    // is not a project it can resolve.
    inputs: &[MANIFEST, LOCKFILE],
    needs: &[
        "the pinned toolchain, already installed: this runs `cargo` itself and writes no \
         registry protocol of its own. Cargo asks `rustc -vV` before it reads the lockfile, so \
         `RUSTC` names the `rustc` beside the selected `cargo` here too (`cargo::toolchain`)",
        "a project tree, not named handles: `Cargo.toml` with `Cargo.lock` and `src/` beside it, \
         staged at those paths inside this job's own read-only input folder",
        "a destination for the directory it writes, outside its staging folder, because nothing \
         inside that folder outlives the job",
        "a reachable network and a name service: this is the one reviewed capability granted \
         either, and the one job that cannot do its work without them",
        "the system-call filter's own permission to open a socket, which this capability \
         declares alongside the namespace: `crate::seccomp` admits `socket`, `connect` and \
         `bind` for this job alone and refuses them to every other confined process",
        "a registry graph, and only a registry graph. `git` is deliberately not a declared path \
         and this job cannot start one, so a locked graph carrying a git dependency fails to \
         vendor rather than quietly reaching for a program nothing reviewed. This is a boundary, \
         not a shortfall: every package the firmware graph names comes from crates.io, so \
         declaring `git` would add a second networked program, with its own configuration, \
         credential helpers and transports, to the one job in Lince that has a network, and buy \
         nothing. A graph that needs it is a graph this capability refuses",
    ],
    // What a fetch opens beyond the loader: the trust roots a TLS connection verifies against and
    // the files a name lookup reads. Read-only, by path, and nothing under a home directory — a
    // credential file or a registry token is unreachable whatever a configuration says. As for
    // `BUILD`, the selected toolchain's own `rustc` and `lib/` are added at run time
    // ([`toolchain`]), and nothing else of that installation.
    runtime: &[
        "/usr/bin/cargo",
        "/usr/bin/rustc",
        // The standard input of the `rustc -vV` Cargo asks before it reads the lockfile, as for
        // `BUILD`.
        "/dev/null",
        "/etc/ssl/certs",
        "/etc/ca-certificates",
        "/etc/pki/tls",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/services",
    ],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: crate::tool::supported,
    // One declared output, and it is a directory: never adopted by hash, moved out of staging to
    // the destination the caller named ([`crate::tool::PRODUCES_A_DIRECTORY`]).
    outputs: &[VENDOR_DIR],
    max_output_bytes: 0,
    validate: crate::tool::nothing,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits::LABORATORY,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "MIT OR Apache-2.0",
        redistribute: Redistribute::Permitted,
        notes: "Cargo's own terms cover the program; the packages it fetches carry their own, and \
                a vendored tree is a copy of other people's source. Reviewing those terms is the \
                dependency inventory's job and is not implied by having fetched them",
    },
    note: "this job reaches the network, which no other reviewed job does, and it does so to run \
           `cargo vendor` and nothing else: no device, no port, no path outside its own staging \
           tree and the declared read-only inputs, no $HOME and no credential. The directory it \
           writes is moved to the destination the caller named and is never adopted by hash",
};

/// The whole environment a vendor job is given. It is **not** a build's: there is no
/// `CARGO_NET_OFFLINE`, because fetching the locked graph is the whole of what this job does.
///
/// Nothing is inherited here either — no `$HOME`, no `PATH` of the person running Lince, no proxy
/// variable and no `CARGO_REGISTRIES_*` token.
pub const VENDOR_ENVIRONMENT: &[(&str, &str)] = &[
    ("PATH", "/usr/bin"),
    // Plain text in the captures a reviewer reads back.
    ("CARGO_TERM_COLOR", "never"),
];

/// A vendor job's writable locations, as plain folder names inside its own staging tree. A Cargo
/// home of its own is what makes a credential unreachable: there is no `~/.cargo` to read a token
/// from and nowhere to write one.
pub const VENDOR_STAGING_ENVIRONMENT: &[(&str, &str)] =
    &[("CARGO_HOME", "cargo-home"), ("TMPDIR", "tmp")];

/// The whole environment a build is given. Nothing is inherited — the shim `execve`s with exactly
/// this — so no `$HOME`, no `PATH` of the person running Lince, no proxy variable, no
/// `CARGO_REGISTRIES_*` token and no `RUSTFLAGS` from a shell can reach the compiler or a build
/// script.
///
/// `PATH` is the one directory the declared toolchain programs sit in, so a build script that
/// starts `cc` or `cargo` finds exactly the programs this adapter declared and nothing else; a
/// name that is not there is not found, and a path that is there but undeclared is denied by the
/// kernel.
pub const ENVIRONMENT: &[(&str, &str)] = &[
    ("PATH", "/usr/bin"),
    // The namespace has no interfaces, and `--offline` already says so in `argv`. This says it
    // again where a build script that starts Cargo itself will read it: argv does not travel,
    // the environment does.
    ("CARGO_NET_OFFLINE", "true"),
    // Plain text in the captures a reviewer reads back.
    ("CARGO_TERM_COLOR", "never"),
];

/// The variables whose value is a folder **inside this job's own staging tree**: the name, and the
/// plain folder name the launcher makes under staging and fills the absolute path in for
/// ([`crate::tool::staging_environment`]).
///
/// Every writable location a build needs is here, which is how the build never looks for one
/// outside: a Cargo home instead of `~/.cargo`, a toolchain home instead of `~/.rustup`, a target
/// directory instead of `target/` beside the read-only manifest, and a temporary directory
/// instead of `/tmp`. All four go with the staging tree when the job ends.
pub const STAGING_ENVIRONMENT: &[(&str, &str)] = &[
    ("CARGO_HOME", "cargo-home"),
    ("RUSTUP_HOME", "rustup-home"),
    ("CARGO_TARGET_DIR", "target"),
    ("TMPDIR", "tmp"),
];

/// Why this prepared invocation carries a build script, or `None` when its package graph declares
/// none. A **reported fact**, not a refusal: [`crate::tool::declared_facts`] puts it in the job's
/// diagnostics so a reader knows a build script was compiled and run inside the staging folder.
///
/// Read from the invocation's **own staged bytes** — the `manifest` handle, and the `sources`
/// handle when it is one of this crate's closure bundles — so the answer is about the graph that
/// was actually declared, not about a folder somebody might have on disk. A manifest that cannot
/// be read is reported as unanswered rather than as "none": a reader is told the question had no
/// answer instead of being told something comforting and wrong.
pub fn build_script(inv: &Invocation) -> Option<String> {
    let path = inv.input_dir().join(MANIFEST);
    let Ok(bytes) = fs::read(&path) else {
        return Some(
            "its manifest could not be read, so whether this graph runs a build script is \
             unknown"
                .into(),
        );
    };
    let manifest = String::from_utf8_lossy(&bytes);
    if let Some(why) = declares_build_script(&manifest) {
        return Some(why);
    }
    // A `build.rs` beside the manifest is a build script even when the manifest never says so.
    if inv.input_dir().join("build.rs").is_file() {
        return Some(
            "its tree carries build.rs beside the manifest, which Cargo runs as a build script \
             without being told to"
                .into(),
        );
    }
    None
}

/// The compiler a build runs with, and the one directory of its toolchain it needs beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    /// The `rustc` in the selected `cargo`'s own directory. `RUSTC` names it, so Cargo starts
    /// this compiler and not the first one `PATH` finds.
    pub rustc: PathBuf,
    /// The toolchain's `lib/`: the compiler's shared libraries, every installed target's standard
    /// library under `rustlib/`, and the `rust-lld` a bare-metal RISC-V link uses.
    pub lib: PathBuf,
}

/// The toolchain the selected `cargo` belongs to: `<root>/bin/cargo` beside `<root>/bin/rustc`,
/// with `<root>/lib`. `None` when either is missing — a rustup proxy in `~/.cargo/bin` has no
/// `lib/` beside it — and then nothing is granted and `RUSTC` is not set.
///
/// This is what makes a pinned toolchain reachable at all. The pin in `rust-toolchain.toml` is
/// read only by a rustup proxy, and a confined build starts the selected `cargo` itself with a
/// `PATH` of `/usr/bin`, so without `RUSTC` the compiler was always the system's, whatever the
/// builder selected and whatever version was reviewed.
pub fn toolchain(cargo: &Path) -> Option<Toolchain> {
    let bin = cargo.parent()?;
    let rustc = bin.join("rustc");
    let lib = bin.parent()?.join("lib");
    (rustc.is_file() && lib.is_dir()).then_some(Toolchain { rustc, lib })
}

/// The Cargo configuration this adapter writes into its own staged tree, from this fixed
/// template and no other text: `crates-io` is replaced by `directory`, so every locked dependency
/// is resolved from the one declared read-only directory and from nowhere else.
///
/// The caller chose the directory; every word around it is written here. It is passed with
/// `--config`, whose values outrank both the project's own `.cargo/config.toml` and the Cargo
/// home, so a tree that pointed somewhere else cannot win. The path is refused unless it is
/// absolute printable ASCII without a quote or a backslash, because a path that needed escaping
/// to sit in a TOML string is a path this template will not write.
pub fn vendored_config(directory: &Path) -> Result<String, String> {
    let text = directory
        .to_str()
        .ok_or_else(|| "the vendored registry's path is not text".to_string())?;
    if !text.starts_with('/') {
        return Err(format!("the vendored registry {text:?} is not an absolute path"));
    }
    if text.contains('"') || text.contains('\\') || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "the vendored registry {text:?} is not printable ASCII without a quote, a backslash \
             or whitespace"
        ));
    }
    Ok(format!(
        "# Written by Lince's cargo.build adapter from a fixed template, after the reviewed tree\n\
         # was staged. Every locked dependency resolves from the one declared read-only\n\
         # directory: there is no network to fall back to.\n\
         [net]\n\
         offline = true\n\
         \n\
         [source.crates-io]\n\
         replace-with = \"vendored\"\n\
         \n\
         [source.vendored]\n\
         directory = \"{text}\"\n"
    ))
}

/// What in `manifest` declares a build script, if anything: an explicit `build` key in
/// `[package]` that is not `false`, or any `build-dependencies` table (a plain one, or one under
/// a `target.…` section). Comments are stripped outside quoted values first.
pub fn declares_build_script(manifest: &str) -> Option<String> {
    let mut table = String::new();
    for raw in manifest.lines() {
        let line = uncommented(raw).trim();
        if let Some(inside) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            table = inside.trim_matches(['[', ']']).trim().to_string();
            if table.ends_with("build-dependencies") {
                return Some(format!("the manifest declares [{table}]"));
            }
            continue;
        }
        if table != "package" {
            continue;
        }
        let Some(value) = line.strip_prefix("build") else {
            continue;
        };
        let Some(value) = value.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim().trim_matches(['"', '\'']);
        if value != "false" {
            return Some(format!("the manifest's package declares build = {value:?}"));
        }
    }
    None
}

/// One manifest line without its comment. A `#` inside a quoted value is part of the value.
fn uncommented(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if open == c => quote = None,
            (None, '#') => return &line[..at],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_is_a_closed_set_and_nothing_here_reaches_a_device() {
        assert!(TARGETS.contains(&"riscv32imc-unknown-none-elf"));
        assert!(TARGETS.contains(&"xtensa-esp32s3-espidf"));
        assert!(BUILD.arguments.contains(&Arg::Word("--locked")));
        assert!(BUILD.arguments.contains(&Arg::Word("--offline")));
        // The profile decides where the ELF lands, and the firmware artifact records it.
        assert!(BUILD.arguments.contains(&Arg::Word("--release")));
        let allowed = BUILD
            .arguments
            .iter()
            .find_map(|arg| match arg {
                Arg::Choice {
                    name: "target",
                    allowed,
                } => Some(*allowed),
                _ => None,
            })
            .expect("the target is a closed set");
        assert_eq!(allowed, TARGETS);
        // No argument, input or output of this adapter names a port, a device or a write.
        for arg in BUILD.arguments {
            if let Arg::Word(word) = arg {
                assert!(
                    !word.contains("port") && !word.contains("flash") && !word.contains("write"),
                    "{word}"
                );
            }
        }
        // The image is collected separately: what a build leaves is its target directory, moved
        // out whole, and the image step reads the linked program from it.
        assert_eq!(BUILD.outputs, [TARGET_DIR]);
        assert_eq!(BUILD.produces_a_directory(), Some(TARGET_DIR));
        // The project's own configuration is read, and the adapter's replacement comes after it.
        let configs: Vec<&Arg> = BUILD
            .arguments
            .iter()
            .skip_while(|arg| **arg != Arg::Word("--config"))
            .collect();
        assert_eq!(
            configs,
            [
                &Arg::Word("--config"),
                &Arg::Input(PROJECT_CONFIG),
                &Arg::Word("--config"),
                &Arg::Input(VENDORED_CONFIG)
            ]
        );
        if let Some(triple) = host() {
            assert!(TARGETS.contains(&triple));
        }
    }

    #[test]
    fn a_graph_that_runs_a_build_script_is_named_and_one_without_is_not() {
        // The two ways a manifest asks for one, and the one way it declines.
        assert!(
            declares_build_script("[package]\nname = \"head\"\nbuild = \"build.rs\"\n")
                .expect("a build key")
                .contains("build.rs")
        );
        assert!(
            declares_build_script("[package]\nname = \"head\"\n\n[build-dependencies]\ncc = \"1\"\n")
                .expect("a build-dependencies table")
                .contains("build-dependencies")
        );
        assert!(
            declares_build_script(
                "[target.'cfg(unix)'.build-dependencies]\ncc = \"1\"\n"
            )
            .is_some(),
            "a target-specific build dependency runs a build script too"
        );
        assert_eq!(
            declares_build_script("[package]\nname = \"head\"\nbuild = false\n"),
            None,
            "a package that declines a build script declares none"
        );
        // A commented-out key declares nothing; a `#` inside a value is part of the value.
        assert_eq!(
            declares_build_script("[package]\n# build = \"build.rs\"\nname = \"head\"\n"),
            None
        );
        assert!(
            declares_build_script("[package]\nbuild = \"build.rs\" # the C shim\n")
                .expect("a build key")
                .contains("build.rs")
        );
        // A `build` key outside [package] is a different key altogether.
        assert_eq!(
            declares_build_script("[profile.release]\nbuild = \"whatever\"\n"),
            None
        );
        assert_eq!(declares_build_script("[package]\nname = \"head\"\n"), None);
        assert!(BUILD.note.contains("build script"), "{}", BUILD.note);
    }

    #[test]
    fn a_build_declares_that_it_runs_what_it_writes_and_an_environment_without_a_home() {
        // The one grant, declared here and nowhere else, and never a refusal any more.
        assert!(BUILD.runs_what_it_writes());
        assert!(BUILD.note.contains("staging"), "{}", BUILD.note);

        // Nothing in the environment names a home directory, and no value escapes staging: the
        // four writable locations a build needs are plain folder names the launcher makes inside
        // the staging tree.
        for (name, value) in ENVIRONMENT {
            assert!(*name != "HOME", "a build is given no home directory");
            assert!(!value.contains('$'), "{name}: no variable is expanded");
        }
        assert!(ENVIRONMENT.iter().any(|(name, _)| *name == "PATH"));
        for (name, folder) in STAGING_ENVIRONMENT {
            assert!(*name != "HOME");
            assert!(
                crate::staging::plain_name(folder),
                "{name}: {folder} must stay inside the staging tree"
            );
        }
        let named: Vec<&str> = STAGING_ENVIRONMENT.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            named,
            ["CARGO_HOME", "RUSTUP_HOME", "CARGO_TARGET_DIR", "TMPDIR"],
            "every writable location a build looks for is inside its own staging tree"
        );
        // The toolchain tree that carries rust-lld, which is what links a bare-metal RISC-V
        // binary, and the C toolchain a build script that compiles C needs.
        for path in ["/usr/lib/rustlib", "/usr/bin/rustc", "/usr/bin/cc", "/usr/include"] {
            assert!(BUILD.runtime.contains(&path), "{path} must be declared");
        }
        for path in BUILD.runtime {
            assert!(path.starts_with('/'), "{path} is not an absolute path");
            assert!(!path.contains(".."), "{path}");
        }
    }

    #[test]
    fn a_vendor_job_fetches_the_locked_graph_and_keeps_no_credential_within_reach() {
        // The Cargo-blessed way to make an offline dependency set, run as itself.
        assert_eq!(VENDOR.program, "cargo");
        assert!(VENDOR.arguments.contains(&Arg::Word("vendor")));
        assert!(VENDOR.arguments.contains(&Arg::Word("--locked")));
        assert!(VENDOR.arguments.contains(&Arg::Word("--versioned-dirs")));
        assert!(VENDOR.arguments.contains(&Arg::Output(VENDOR_DIR)));
        assert!(VENDOR.arguments.contains(&Arg::Input(MANIFEST)));
        // It is the one capability granted a network, and it never runs what it writes: a fetch
        // compiles nothing.
        assert!(VENDOR.needs_network());
        assert!(!VENDOR.runs_what_it_writes());
        assert!(!BUILD.needs_network());
        // Its one output is the directory, which is never adopted by hash.
        assert_eq!(VENDOR.produces_a_directory(), Some(VENDOR_DIR));
        assert_eq!(VENDOR.max_output_bytes, 0);

        // No credential is within reach: a Cargo home inside staging, no $HOME, and nothing the
        // environment could expand into one.
        for (name, value) in VENDOR_ENVIRONMENT {
            assert!(*name != "HOME", "a fetch is given no home directory");
            assert!(!value.contains('$') && !value.contains('~'), "{name}: {value}");
        }
        assert!(
            !VENDOR_ENVIRONMENT
                .iter()
                .any(|(name, _)| *name == "CARGO_NET_OFFLINE"),
            "fetching is the whole of what this job does"
        );
        let named: Vec<&str> = VENDOR_STAGING_ENVIRONMENT
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(named, ["CARGO_HOME", "TMPDIR"]);
        for (name, folder) in VENDOR_STAGING_ENVIRONMENT {
            assert!(
                crate::staging::plain_name(folder),
                "{name}: {folder} must stay inside the staging tree"
            );
        }
        for path in VENDOR.runtime {
            assert!(path.starts_with('/'), "{path} is not an absolute path");
            assert!(!path.contains("..") && !path.contains("home"), "{path}");
        }
        // The build's unavailable answer names the step that produces what it is missing.
        assert!(NEEDS_A_VENDORED_REGISTRY.contains("cargo.vendor"));
        assert!(NEEDS_A_VENDORED_REGISTRY.contains("cargo vendor"));
        // Nothing in either Cargo capability reaches a device.
        for arg in VENDOR.arguments {
            if let Arg::Word(word) = arg {
                assert!(
                    !word.contains("port") && !word.contains("flash") && !word.contains("write"),
                    "{word}"
                );
            }
        }
    }
}
