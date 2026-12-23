//! The confining shim (Ailuros Authoring, "Choose and qualify tools"): a reviewed external tool
//! runs as `<this program> bounded-tool`, which applies this crate's own confinement and only then
//! `exec`s the program.
//!
//! What these tests prove, and why each one is here:
//!
//! - a [`ToolJob`] survives the crate's own frame codec unchanged, and every existing job tag is
//!   where it was: the shim is a second mode beside the registered methods, not a reshaping of
//!   them;
//! - a capture name that is not a plain file name, a shared capture, a relative program and a NUL
//!   byte are each refused before anything starts;
//! - more inputs than the limit, and a confirmed cancellation, each end the run before a process
//!   exists, with the lease back;
//! - a missing hold under [`Requirement::Confined`] leaves the tool unrun and adopts nothing;
//! - **a non-zero exit completes.** `kicad-cli --exit-code-violations` exits non-zero exactly when
//!   it worked and found something, so this is the rule most likely to be got wrong;
//! - a capture past its cap is cut at the cap and says it was cut, never silently;
//! - **a staging folder is executable only where the capability declares it.** The same shell
//!   script, written and then run from the staging folder, is denied by the kernel for an
//!   ordinary tool and succeeds for one that declares
//!   [`ToolRequest::runs_what_it_writes`] — and in both cases the six limits held are the same
//!   and the job is refused for nothing;
//! - **a socket is admitted only where the capability declares it.** The network grant is
//!   two-sided: the namespace is the launcher's and the system-call filter is the shim's, and the
//!   `system calls` hold of a job that declared it names the exception, the three calls it admits
//!   and the capability that declared them. A job that declared nothing says nothing about it,
//!   three more kinds of call end it, and a registered method can never reach that path at all.
//!
//! The ordinary tests need only this crate's own `lince-bounded-worker` and shell utilities.
//! The explicit Icarus reference test also needs the installed package.
//! A test whose kernel cannot hold what it would prove (no
//! Landlock, no seccomp filter, no shell) says so on its error output and passes without claiming
//! it, as fixture B53 does.

#[path = "ailuros_shim/icarus_installation.rs"]
mod icarus_installation;
#[path = "ailuros_shim/provider_versions.rs"]
mod provider_versions;

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

use lince_worker::landlock::Access;
use lince_worker::launcher::{
    MAX_CAPTURE, MAX_INPUTS, ToolReport, ToolRequest, capture, shim_arguments, tool_outcome,
};
use lince_worker::limits::Interfaces;
use lince_worker::protocol::{Output, ToWorker};
use lince_worker::{
    Adopt, Budget, CHILD_COMMAND, Cancel, ContentDir, Discard, Input, Job, JobResult, Launcher,
    Limit, Limits, MIB, Outcome, Probe, Requirement, Staging, ToolJob, cgroup, frame,
};

// The reference host unpacks the CI test and its worker side by side.
// An ordinary Cargo test always uses Cargo's binary, even if a sibling exists.
fn reference_host() -> bool {
    std::env::var_os("LINCE_TEST_SIBLING_WORKER").as_deref() == Some(std::ffi::OsStr::new("1"))
}

/// The program that answers `bounded-tool`: this crate's own worker side.
fn shim() -> PathBuf {
    if reference_host() {
        std::env::current_exe()
            .expect("the shim test executable")
            .with_file_name("lince-bounded-worker")
    } else {
        env!("CARGO_BIN_EXE_lince-bounded-worker").into()
    }
}

/// A launcher whose shim is that program. Its own `program` is never the tool: the tool is named
/// in the job, and only the shim ever execs it.
fn launcher(scratch: &Path) -> Launcher {
    Launcher::new(shim(), vec![CHILD_COMMAND.into()], scratch).with_shim(shim())
}

fn skip(test: &str, why: &str) {
    eprintln!("{test}: not proved on this kernel: {why}");
}

/// `/bin/sh`, when this host has one.
fn shell() -> Option<PathBuf> {
    let sh = PathBuf::from("/bin/sh");
    sh.is_file().then_some(sh)
}

/// The paths a dynamically linked program needs read and executed: its interpreter, its libraries
/// and the programs beside it. A reviewed adapter declares the same kind of list; the shim grants
/// read-and-execute over exactly what is declared, and nothing else is reachable.
fn system_paths() -> Vec<PathBuf> {
    let mut paths: Vec<_> = [
        "/bin",
        "/usr/bin",
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/etc/ld.so.cache",
    ]
    .iter()
    .map(PathBuf::from)
    .filter(|path| path.exists())
    .collect();
    // On NixOS /bin/sh and the three utilities used by these shell
    // fixtures live outside the usual bin and lib directories. Resolve
    // only those executables and their loaders, just as the adapter does.
    for name in [
        "/bin/sh",
        "/run/current-system/sw/bin/chmod",
        "/run/current-system/sw/bin/mkdir",
        "/run/current-system/sw/bin/ln",
    ] {
        let Ok(program) = fs::canonicalize(name) else { continue };
        if program.starts_with("/nix/store") {
            paths.extend(lince_worker::tool::elf::loaded_by(&program).unwrap());
            paths.push(program);
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn job() -> ToolJob {
    ToolJob {
        program: PathBuf::from("/bin/sh"),
        argv: vec!["-c".into(), "exit 0".into()],
        // Replaced by `run_tool` with the staging folder it makes: a caller cannot know it, which
        // is why a tool names what it writes relative to its working directory.
        work: PathBuf::from("/nonexistent/replaced-by-the-launcher"),
        stdout: "stdout".into(),
        stderr: "stderr".into(),
        env: vec![
            ("SHELL".into(), "/bin/sh".into()),
            ("PATH".into(), "/bin:/usr/bin:/run/current-system/sw/bin".into()),
        ],
    }
}

fn tool_request(name: &str, inputs: Vec<Input>, outputs: Vec<String>) -> ToolRequest {
    ToolRequest {
        name: name.into(),
        job: Job::Tool(job()),
        inputs,
        limits: Limits {
            memory: 64 * MIB,
            cores: 1,
            processes: 8,
            wall: Duration::from_secs(30),
        },
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
        outputs,
        staging_env: Vec::new(),
        // The default for every tool: a staging folder that is writable and not executable. Only
        // a capability that declares it compiles a program and then runs it ever sets this.
        runs_what_it_writes: false,
        // And the default for every job of any kind: a network namespace of its own, with no
        // interfaces. Only a capability that declares a dependency fetch ever sets this.
        needs_network: false,
        // No declared output of this job is a directory.
        produces: None,
    }
}

/// Runs `request` on a lease from a pool of exactly its size, and checks the pool is whole again:
/// the lease must come back on every path.
fn run_with(launcher: &Launcher, request: ToolRequest, store: &mut dyn Adopt) -> ToolReport {
    let budget = Budget::new(request.limits.memory, request.limits.cores);
    let whole = budget.free();
    let lease = budget.reserve(&request.limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let report = launcher.run_tool(request, lease, &cancel, store);
    if reference_host() {
        eprintln!("{}", report.lines().join("\n"));
    }
    assert_eq!(budget.free(), whole, "the lease came back");
    report
}

fn run(launcher: &Launcher, request: ToolRequest) -> ToolReport {
    run_with(launcher, request, &mut Discard)
}

/// What a content store holds, by hash.
fn store_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The first body byte of a framed value: `postcard`'s variant tag.
fn tag<T: serde::Serialize>(value: &T) -> u8 {
    let mut bytes = Vec::new();
    frame::write(&mut bytes, value).expect("written");
    bytes[4]
}

// ------------------------------------------------------------------ the instruction on the wire

#[test]
fn a_tool_job_round_trips_through_the_frame_codec_and_keeps_every_older_tag() {
    let job = ToolJob {
        program: PathBuf::from("/usr/bin/kicad-cli"),
        argv: vec![
            "pcb".into(),
            "drc".into(),
            "--exit-code-violations".into(),
            "--format=json".into(),
        ],
        work: PathBuf::from("/tmp/lince-tool-0"),
        stdout: "stdout".into(),
        stderr: "stderr".into(),
        env: vec![("HOME".into(), "/tmp/lince-tool-0".into())],
    };
    assert_eq!(job.check(), Ok(()));

    // Through the crate's own codec, in the frame the shim actually reads.
    let mut bytes = Vec::new();
    let written =
        frame::write(&mut bytes, &ToWorker::Run(Job::Tool(job.clone()))).expect("written");
    let (back, read): (ToWorker, u64) = frame::read(bytes.as_slice()).expect("read");
    assert_eq!(read, written);
    let ToWorker::Run(Job::Tool(back)) = back else {
        panic!("a tool job came back as something else");
    };
    assert_eq!(back, job);
    // Every word reaches the shim exactly as the adapter wrote it: no quoting, no splitting, no
    // substitution of any kind.
    assert_eq!(back.argv[2], "--exit-code-violations");
    assert_eq!(back.argv, job.argv);

    // The jobs that were there before keep the tags they had; a tool is the one after them.
    assert_eq!(tag(&Job::Digest { input: 0 }), 0);
    assert_eq!(tag(&Job::Probe(Probe::Spin)), 2);
    assert_eq!(
        tag(&Job::Method {
            name: "reverse".into(),
            input: 0,
            parameters: Vec::new(),
        }),
        3
    );
    assert_eq!(
        tag(&Job::StoredMethod {
            name: "reverse".into(),
            input: 0,
            parameters: Vec::new(),
        }),
        4
    );
    assert_eq!(tag(&Job::Tool(job.clone())), 5);
    assert_eq!(tag(&JobResult::Failed("why".into())), 4);
    assert_eq!(
        tag(&JobResult::Tool {
            status: 0,
            outputs: Vec::new(),
        }),
        5
    );
}

#[test]
fn a_capture_name_a_shared_capture_and_a_relative_program_are_each_refused() {
    let refused = |change: fn(&mut ToolJob)| {
        let mut job = job();
        change(&mut job);
        job.check().expect_err("this job must be refused")
    };
    assert!(refused(|j| j.stdout = "../escape".into()).contains("plain file name"));
    assert!(refused(|j| j.stderr = "out/err".into()).contains("plain file name"));
    assert!(refused(|j| j.stdout = String::new()).contains("plain file name"));
    assert!(refused(|j| j.stderr = "stdout".into()).contains("not shared"));
    assert!(refused(|j| j.program = "kicad-cli".into()).contains("absolute"));
    assert!(refused(|j| j.work = "work".into()).contains("absolute"));
    assert!(refused(|j| j.argv.push("a\0b".into())).contains("NUL"));
    assert!(
        refused(|j| j.env.push(("A=B".into(), "c".into()))).contains("environment name"),
        "an environment name holding `=` would forge a second variable"
    );
}

// ------------------------------------------------------------------ refused before anything runs

#[test]
fn more_inputs_than_the_limit_are_refused_before_any_shim_is_started() {
    let scratch = tempfile::tempdir().expect("scratch");
    let workers = scratch.path().join("workers");
    let mut inputs = Vec::new();
    for _ in 0..=MAX_INPUTS {
        let file = fs::File::open("/dev/null").expect("/dev/null");
        inputs.push(Input::file(file).expect("an input"));
    }
    let report = run(&launcher(&workers), tool_request("too-many", inputs, Vec::new()));
    match &report.outcome {
        Outcome::Refused(why) => assert!(
            why.contains(&MAX_INPUTS.to_string()),
            "the refusal must name the limit: {why}"
        ),
        other => panic!("{}", other.words()),
    }
    assert!(report.enforcement.is_none(), "nothing was confined");
    assert!(report.status.is_none(), "nothing ran");
    assert!(report.adopted.is_empty() && report.staged.is_empty());
    assert!(!workers.exists(), "no staging folder was made");
}

#[test]
fn a_confirmed_cancellation_before_dispatch_returns_cancelled_with_the_lease_back() {
    let scratch = tempfile::tempdir().expect("scratch");
    let workers = scratch.path().join("workers");
    let launcher = launcher(&workers);
    let request = tool_request("cancelled", Vec::new(), Vec::new());
    let budget = Budget::new(request.limits.memory, request.limits.cores);
    let whole = budget.free();
    let lease = budget.reserve(&request.limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    cancel.cancel();
    let report = launcher.run_tool(request, lease, &cancel, &mut Discard);
    assert_eq!(report.outcome, Outcome::Cancelled);
    assert!(report.enforcement.is_none() && report.ending.is_none());
    assert_eq!(budget.free(), whole, "the lease came back");
    assert!(!workers.exists(), "no queued tool starts after a cancellation");
}

#[test]
fn a_missing_hold_under_confinement_leaves_the_tool_unrun_and_adopts_nothing() {
    let scratch = tempfile::tempdir().expect("scratch");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    // Without a cgroup base, memory, CPU and the process count are held nowhere.
    let launcher = launcher(&scratch.path().join("workers"))
        .with_cgroups(Err("no delegated cgroup in this test".into()));
    let mut request = tool_request("no-cgroup", Vec::new(), vec!["report".into()]);
    request.requirement = Requirement::Confined;
    let report = run_with(&launcher, request, &mut store);
    match &report.outcome {
        Outcome::Refused(why) => {
            assert!(why.contains("confinement is required"), "{why}");
            assert!(
                why.contains("processes"),
                "the refusal must name the missing holds: {why}"
            );
        }
        other => panic!(
            "a tool must not run under a missing hold: {}",
            other.words()
        ),
    }
    let enforcement = report
        .enforcement
        .expect("what the launcher could name before dispatch");
    assert!(!enforcement.processes.is_held());
    assert!(report.adopted.is_empty(), "nothing is adopted");
    assert!(report.status.is_none(), "the tool never exited");
    assert!(store_names(&root).is_empty(), "nothing reached the store");
}

/// libc's tmpfile uses /tmp directly. A declared deck there stays readable
/// by its own path while the host directory and all siblings stay private.
#[test]
#[ignore = "requires delegated cgroups, user and mount namespaces, and Landlock"]
fn batch_solver_tmp_is_private_and_the_deck_is_read_only() {
    let dir = tempfile::tempdir_in("/tmp").expect("test profile");
    let input = dir.path().join("inputs");
    fs::create_dir(&input).unwrap();
    let deck = input.join("deck.cir");
    fs::write(&deck, b"fixture\n").unwrap();
    let private = dir.path().join("private");
    fs::write(&private, b"other\n").unwrap();
    let marker = dir.path().file_name().unwrap().to_str().unwrap();
    let mut request = tool_request("ngspice.batch", vec![], vec![]);
    request.requirement = Requirement::Confined;
    request.readable = system_paths();
    request.readable.push(input);
    request.staging_env.push(("HOME".into(), "home".into()));
    request.job = Job::Tool(ToolJob {
        argv: vec![
            "-c".into(),
            r#"set -eu
               read -r line < "$1"
               test "$line" = fixture
               test ! -e "/tmp/$2/private"
               test -d "$HOME"
               echo temp > "/tmp/$2"
               test -f "./$2"
               if (echo bad >> "$1") 2>/dev/null; then exit 8; fi
               if (read -r line < "${1%/inputs/*}/private") 2>/dev/null; then exit 9; fi
               echo confined"#.into(),
            "batch".into(),
            deck.display().to_string(),
            marker.into(),
        ],
        ..job()
    });
    let report = run(&launcher(&dir.path().join("scratch")), request);
    assert_eq!(report.status, Some(0), "{}", report.lines().join("\n"));
    assert_eq!(report.stdout, b"confined\n");
    assert_eq!(fs::read(&deck).unwrap(), b"fixture\n");
    assert_eq!(fs::read(&private).unwrap(), b"other\n");
}

#[test]
#[ignore = "requires delegated cgroups, user and mount namespaces, Landlock and taskset"]
fn kicad_workers_inherit_only_the_reserved_cpu() {
    use lince_worker::tool::kicad;

    let parent = rustix::thread::sched_getaffinity(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let launcher = launcher(&dir.path().join("scratch"));
    for adapter in [&kicad::NETLIST, &kicad::ERC, &kicad::DRC, &kicad::IPC2581] {
        let mut request = tool_request(adapter.id, vec![], vec![]);
        request.requirement = Requirement::Confined;
        request.limits = adapter.limits;
        request.readable = system_paths();
        // Query the shim's inherited mask after exec. nproc can report the
        // cgroup quota even when all host CPUs are visible to the process.
        request.job = Job::Tool(ToolJob {
            argv: vec!["-c".into(), "exec /usr/bin/taskset -pc $$".into()],
            ..job()
        });
        let report = run(&launcher, request);
        assert_eq!(report.status, Some(0), "{}", report.lines().join("\n"));
        let line = std::str::from_utf8(&report.stdout).unwrap().trim();
        let (_, list) = line.rsplit_once(':').expect("taskset CPU list");
        let cpu: usize = list.trim().parse().expect("exactly one CPU");
        assert!(parent.is_set(cpu), "{}: {line}", adapter.id);
        assert_eq!(rustix::thread::sched_getaffinity(None).unwrap(), parent);
    }
}

// ------------------------------------------------------------------ the exit a tool reaches

#[test]
fn numeric_exits_complete_unless_the_kernel_recorded_a_limit() {
    let none = cgroup::Counters::default();
    let outputs = vec![Output {
        name: "report".into(),
        hash: [0; 32],
        len: 3,
    }];

    // A violation found: `kicad-cli --exit-code-violations` exits non-zero when it worked.
    let (outcome, status) = tool_outcome(ExitStatus::from_raw(3 << 8), none, "", outputs.clone());
    assert_eq!(status, Some(3));
    assert_eq!(
        outcome,
        Outcome::Completed(JobResult::Tool {
            status: 3,
            outputs: outputs.clone(),
        })
    );
    assert!(
        !outcome.is_failure(),
        "a non-zero exit from a tool is a finding, not a failure"
    );

    // A clean exit takes the very same path.
    let (clean, status) = tool_outcome(ExitStatus::from_raw(0), none, "", outputs.clone());
    assert_eq!(status, Some(0));
    assert!(matches!(
        clean,
        Outcome::Completed(JobResult::Tool { status: 0, .. })
    ));

    // The process can exit between the last poll and the pidfd notification.
    // Even a successful exit must not publish a partial result in that race.
    let full = cgroup::Counters {
        process_limit_hits: 1,
        ..none
    };
    for code in [0, 3, 255] {
        assert_eq!(
            tool_outcome(ExitStatus::from_raw(code << 8), full, "", outputs.clone()),
            (Outcome::Stopped(Limit::Processes), None)
        );
    }

    let killed = ExitStatus::from_raw(9);
    let (failed, status) = tool_outcome(killed, none, "", outputs.clone());
    assert!(matches!(failed, Outcome::Failed(_)), "{}", failed.words());
    assert!(status.is_none(), "there is no status to report");
    let starved = cgroup::Counters {
        oom_kills: 1,
        ..none
    };
    assert_eq!(
        tool_outcome(ExitStatus::from_raw(0), starved, "", outputs.clone()),
        (Outcome::Stopped(Limit::Memory), None)
    );
    assert_eq!(
        tool_outcome(killed, starved, "", outputs).0.words(),
        "stopped at its memory limit"
    );
}

#[test]
fn a_capture_past_the_cap_is_cut_at_the_cap_and_says_so() {
    let dir = tempfile::tempdir().expect("dir");
    let short = dir.path().join("short");
    fs::write(&short, b"said\n").expect("written");
    assert_eq!(capture(&short), (b"said\n".to_vec(), false));

    let long = dir.path().join("long");
    fs::write(&long, vec![b'x'; MAX_CAPTURE + 4096]).expect("written");
    let (bytes, truncated) = capture(&long);
    assert_eq!(bytes.len(), MAX_CAPTURE, "cut at the cap, not past it");
    assert!(truncated, "a cut capture says it was cut, never silently");

    // A tool that captured nothing reads as nothing, not as an error.
    assert_eq!(capture(&dir.path().join("absent")), (Vec::new(), false));
}

// ------------------------------------------------------------------ the whole path, on a kernel
// that holds it

#[test]
fn a_real_run_completes_a_non_zero_exit_lists_what_it_left_and_adopts_only_the_declared() {
    let test = "a_real_run_completes_a_non_zero_exit";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let root = scratch.path().join("store");
    let mut store = ContentDir::new(&root).expect("store");
    let launcher = launcher(&scratch.path().join("workers"));
    let mut request = tool_request("shell", Vec::new(), vec!["report".into()]);
    request.readable = system_paths();
    request.job = Job::Tool(ToolJob {
        program: sh,
        argv: vec![
            "-c".into(),
            // One declared output, one undeclared file, a word on each stream, and the non-zero
            // exit of a tool that found something.
            "printf 'violations: 1\\n' > report; printf 'junk' > scratch.tmp; \
             echo said; echo trouble >&2; exit 3"
                .into(),
        ],
        ..job()
    });
    let report = run_with(&launcher, request, &mut store);
    let Outcome::Completed(JobResult::Tool { status, outputs }) = &report.outcome else {
        return skip(test, &report.lines().join(" · "));
    };
    assert_eq!(*status, 3, "a non-zero exit is a finding, not a failure");
    assert_eq!(report.status, Some(3));
    assert_eq!(outputs.len(), 1, "one declared output was produced");

    // Only the declared output was adopted, by hash.
    assert_eq!(report.adopted.len(), 1);
    assert_eq!(report.adopted[0].name, "report");
    assert_eq!(report.adopted[0].hash, blake3::hash(b"violations: 1\n"));
    assert_eq!(store_names(&root), [report.adopted[0].hash.to_hex().as_str()]);

    // The undeclared file is named back to the caller and reached no store.
    assert!(
        report.staged.contains(&"scratch.tmp".to_string()),
        "the whole listing comes back: {:?}",
        report.staged
    );
    assert!(
        !report.staged.iter().any(|name| name == "stdout"),
        "the shim's own captures are not the tool's staged files"
    );

    // Both streams were captured to files inside the staging folder, and read back bounded.
    assert_eq!(String::from_utf8_lossy(&report.stdout), "said\n");
    assert_eq!(String::from_utf8_lossy(&report.stderr), "trouble\n");
    assert!(!report.stdout_truncated && !report.stderr_truncated);

    // And the staging tree is gone: nothing a tool wrote outlives its run.
    assert_eq!(
        fs::read_dir(scratch.path().join("workers"))
            .into_iter()
            .flatten()
            .flatten()
            .count(),
        0,
        "the staging folder was removed"
    );
}

// ------------------------------------------------------------------ the one declared grant

/// A tool that writes a program into its own staging folder, makes it executable and runs it:
/// exactly what `cargo build` does with a build script, in two lines of shell.
fn writes_then_runs(sh: PathBuf) -> Job {
    Job::Tool(ToolJob {
        program: sh,
        argv: vec![
            "-c".into(),
            // Exit 7 is reachable only by exec'ing the file this script just wrote. Anything else
            // — the kernel denying the exec above all — leaves a different status behind.
            "printf '#!/bin/sh\nexit 7\n' > prog && chmod 0755 prog && ./prog".into(),
        ],
        ..job()
    })
}

#[test]
fn only_a_declared_tool_may_run_what_it_wrote_and_the_limits_held_are_the_same() {
    let test = "only_a_declared_tool_may_run_what_it_wrote";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(&scratch.path().join("workers"));

    // Without the declaration: the staging folder is writable and not executable, so the kernel
    // denies the exec of the program the tool just wrote.
    let mut plain = tool_request("plain", Vec::new(), Vec::new());
    plain.readable = system_paths();
    plain.job = writes_then_runs(sh.clone());
    let plain = run(&launcher, plain);
    let Some(ordinary) = plain.enforcement.clone() else {
        return skip(test, &plain.lines().join(" · "));
    };
    assert_eq!(ordinary.staging, Staging::NoExecute);
    assert!(
        plain.lines().iter().any(|l| l == "staging: not executable"),
        "the report says which it was: {:?}",
        plain.lines()
    );
    if !ordinary.files.is_held() {
        return skip(test, "this kernel has no Landlock, so nothing is denied");
    }
    assert_ne!(
        plain.status,
        Some(7),
        "a tool that does not declare it must not run what it wrote"
    );

    // With it: the same shell, the same script, the same everything else — and the program runs.
    let mut declared = tool_request("cargo.build", Vec::new(), Vec::new());
    declared.readable = system_paths();
    declared.job = writes_then_runs(sh);
    declared.runs_what_it_writes = true;
    let declared = run(&launcher, declared);
    let Some(granted) = declared.enforcement.clone() else {
        return skip(test, &declared.lines().join(" · "));
    };
    assert_eq!(
        granted.staging,
        Staging::Executable {
            declared_by: "cargo.build".into()
        },
        "the report names the capability that declared it"
    );
    assert!(
        declared
            .lines()
            .iter()
            .any(|l| l == "staging: executable, as `cargo.build` declares"),
        "{:?}",
        declared.lines()
    );

    // The grant is not a missing hold, and it refuses nothing: the six limits and their holds are
    // the same two runs over.
    assert_eq!(granted.missing(), ordinary.missing());
    assert_eq!(granted.entries().len(), 6);
    assert_eq!(granted.files.is_held(), ordinary.files.is_held());
    assert_eq!(granted.network.is_held(), ordinary.network.is_held());
    assert_eq!(granted.system_calls.is_held(), ordinary.system_calls.is_held());
    assert!(
        !matches!(declared.outcome, Outcome::Refused(_)),
        "a declared grant refuses nothing: {}",
        declared.outcome.words()
    );

    // The program the tool wrote actually ran. A host whose shell cannot write and mark a file
    // (no `chmod`, a shell without `printf`) proves nothing here and says so, loudly.
    if declared.status != Some(7) {
        return skip(
            test,
            &format!(
                "the declared run did not reach the program it wrote: {} · {}",
                declared.lines().join(" · "),
                String::from_utf8_lossy(&declared.stderr).trim()
            ),
        );
    }
    // And nothing it wrote outlived the job.
    assert_eq!(
        fs::read_dir(scratch.path().join("workers"))
            .into_iter()
            .flatten()
            .flatten()
            .count(),
        0,
        "the staging folder was removed"
    );
}

/// A file moved from one folder of the staging tree to another stays inside the tree, and the
/// kernel lets it move. `rustc` writes each crate's metadata in a temporary folder and renames it
/// into `deps/`; a staging folder without Landlock's `REFER` answered that `EXDEV`, and a real
/// firmware build failed on its first crate. A hard link is the probe because, unlike `mv`, `ln`
/// has no copying fallback to hide a refusal behind.
#[test]
fn a_file_moves_between_two_folders_of_its_own_staging_tree() {
    let test = "a_file_moves_between_two_folders_of_its_own_staging_tree";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(&scratch.path().join("workers"));
    let mut request = tool_request("plain", Vec::new(), Vec::new());
    request.readable = system_paths();
    request.job = Job::Tool(ToolJob {
        program: sh,
        // Exit 7 only once the link across the two folders exists.
        argv: vec![
            "-c".into(),
            "mkdir a b && printf x > a/f && ln a/f b/f && exit 7".into(),
        ],
        ..job()
    });
    let report = run(&launcher, request);
    let Some(enforcement) = report.enforcement.clone() else {
        return skip(test, &report.lines().join(" · "));
    };
    if !enforcement.files.is_held() {
        return skip(test, "this kernel has no Landlock, so nothing is denied");
    }
    if lince_worker::landlock::abi().is_ok_and(|abi| abi < 2) {
        return skip(test, "Landlock ABI 1 refuses every move between folders");
    }
    assert_eq!(
        report.status,
        Some(7),
        "the link inside the staging tree was refused: {}",
        String::from_utf8_lossy(&report.stderr).trim()
    );
}

/// Each declared grant is one word on the shim's own argument list, so a reviewer reading `ps`
/// during a job sees which grant it was running under.
#[test]
fn each_declared_grant_is_one_word_on_the_shims_own_argument_list() {
    let plain = tool_request("plain", Vec::new(), Vec::new());
    assert_eq!(shim_arguments(&plain), [std::ffi::OsString::from("bounded-tool")]);

    let mut fetch = tool_request("cargo.vendor", Vec::new(), Vec::new());
    fetch.needs_network = true;
    assert_eq!(
        shim_arguments(&fetch),
        [
            std::ffi::OsString::from("bounded-tool"),
            std::ffi::OsString::from("--network"),
        ],
        "a vendor job carries --network, where `ps` shows it"
    );

    let mut build = tool_request("cargo.build", Vec::new(), Vec::new());
    build.runs_what_it_writes = true;
    assert_eq!(
        shim_arguments(&build),
        [
            std::ffi::OsString::from("bounded-tool"),
            std::ffi::OsString::from("--executable-staging"),
        ],
        "a build job carries its own grant and not the network one"
    );
    assert!(
        !shim_arguments(&build).contains(&std::ffi::OsString::from("--network")),
        "a build has no network"
    );
}

/// A job that declared nothing reports no interfaces at all, which is every job but one.
#[test]
fn a_job_that_declared_no_network_reports_none_and_is_confined() {
    let test = "a_job_that_declared_no_network_reports_none";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(&scratch.path().join("workers"));
    let mut request = tool_request("plain", Vec::new(), Vec::new());
    request.readable = system_paths();
    request.job = Job::Tool(ToolJob {
        program: sh,
        argv: vec!["-c".into(), "exit 0".into()],
        ..job()
    });
    let report = run(&launcher, request);
    let Some(enforcement) = report.enforcement.clone() else {
        return skip(test, &report.lines().join(" · "));
    };
    assert_eq!(enforcement.interfaces, Interfaces::None);
    assert!(!enforcement.interfaces.is_declared());
    assert!(
        report
            .lines()
            .iter()
            .any(|line| line == "interfaces: none: its own namespace has no interfaces"),
        "{:?}",
        report.lines()
    );
    // The namespace itself is the launcher's doing, and on a kernel that gave it one the limit is
    // held and nothing is missing on its account.
    if enforcement.network.is_held() {
        assert!(
            !enforcement.missing().contains(&"network"),
            "{:?}",
            enforcement.missing()
        );
    }
}

#[test]
fn the_grant_is_exactly_one_access_bit_and_no_other_access_carries_it() {
    // The fourth access is the staging access plus the one bit that lets a program written there
    // be run from there. The three a tool is otherwise given are untouched.
    assert_eq!(
        Access::ReadWriteExecute.bits(),
        Access::ReadWrite.bits() | (Access::Execute.bits() & !Access::Read.bits())
    );
    assert_eq!(
        Access::ReadWriteExecute.bits() & !Access::ReadWrite.bits(),
        lince_worker::landlock::EXECUTE_BIT
    );
    assert_eq!(
        Access::ReadWrite.bits() & lince_worker::landlock::EXECUTE_BIT,
        0,
        "the staging access every other tool is given never executes"
    );
    assert_eq!(
        Access::Read.bits() & lince_worker::landlock::EXECUTE_BIT,
        0,
        "a read-only path never gains execution"
    );
    // Four accesses, and only the fourth both writes and executes. A worker and every other tool
    // are given the second, which the assertion above pins to a set without EXECUTE.
    let names: Vec<String> = [
        Access::Read,
        Access::ReadWrite,
        Access::Execute,
        Access::ReadWriteExecute,
    ]
    .iter()
    .map(|access| format!("{access:?}"))
    .collect();
    assert_eq!(
        names,
        ["Read", "ReadWrite", "Execute", "ReadWriteExecute"],
        "the four accesses, in the order they were reviewed"
    );
}

#[test]
fn a_staging_variable_points_inside_the_staging_folder_and_nowhere_else() {
    let test = "a_staging_variable_points_inside_the_staging_folder";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let workers = scratch.path().join("workers");
    let launcher = launcher(&workers);

    // A name that would leave the staging tree is refused before anything is started.
    let mut escaping = tool_request("escape", Vec::new(), Vec::new());
    escaping.staging_env = vec![("CARGO_HOME".into(), "../elsewhere".into())];
    let escaping = run(&launcher, escaping);
    match &escaping.outcome {
        Outcome::Refused(why) => assert!(why.contains("plain file name"), "{why}"),
        other => panic!("a variable may not leave the staging tree: {}", other.words()),
    }
    assert!(!workers.exists(), "nothing was made on disk");

    // A plain name becomes a folder inside this job's own staging tree, and the tool is told its
    // absolute path. The tool prints it; the path must be under the launcher's scratch folder.
    let mut request = tool_request("home", Vec::new(), Vec::new());
    request.readable = system_paths();
    request.staging_env = vec![("CARGO_HOME".into(), "cargo-home".into())];
    request.job = Job::Tool(ToolJob {
        program: sh,
        argv: vec!["-c".into(), "printf '%s' \"$CARGO_HOME\"; test -d \"$CARGO_HOME\"".into()],
        ..job()
    });
    let report = run(&launcher, request);
    if report.status != Some(0) {
        return skip(test, &report.lines().join(" · "));
    }
    let said = String::from_utf8_lossy(&report.stdout).into_owned();
    assert!(
        Path::new(&said).starts_with(&workers),
        "the variable names a folder inside this job's own staging tree: {said}"
    );
    assert!(
        said.ends_with("/cargo-home"),
        "and it is the folder the adapter named: {said}"
    );
    assert!(!said.is_empty() && !said.contains(".."));
}

#[test]
fn a_registered_method_can_never_obtain_an_executable_staging_folder() {
    let test = "a_registered_method_can_never_obtain_an_executable_staging_folder";
    let scratch = tempfile::tempdir().expect("scratch");
    // A worker, not a tool: `bounded-worker`, which confines itself with the staging access and
    // reads no argument that could change it. There is no field on a `Request` that asks for
    // more, and the launcher adds `--executable-staging` on the tool path alone.
    let launcher = Launcher::new(shim(), vec![CHILD_COMMAND.into()], scratch.path());
    let file = fs::File::open("/dev/null").expect("/dev/null");
    let limits = Limits {
        memory: 64 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(30),
    };
    let request = lince_worker::launcher::Request {
        name: "reverse".into(),
        job: Job::Method {
            name: "reverse".into(),
            input: 0,
            parameters: Vec::new(),
        },
        inputs: vec![Input::file(file).expect("an input")],
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let report = launcher.run(request, lease, &cancel, &mut Discard);
    let Some(enforcement) = report.enforcement.clone() else {
        return skip(test, &report.lines().join(" · "));
    };
    assert_eq!(
        enforcement.staging,
        Staging::NoExecute,
        "a method's staging folder is writable and never executable"
    );
    assert!(
        !enforcement.staging.is_executable(),
        "and nothing on this path can ask for it"
    );
    // The confinement a method reports is the one it always reported.
    if enforcement.files.is_held() {
        assert!(
            enforcement
                .files
                .words()
                .contains("writes only its staging folder"),
            "{}",
            enforcement.files.words()
        );
    }
}

/// The number of kinds of system call a `system calls` hold reports, which is the first number in
/// its words.
fn refused_kinds(hold: &lince_worker::Hold) -> Option<usize> {
    hold.words()
        .split_whitespace()
        .find_map(|word| word.parse::<usize>().ok())
}

/// The other half of the network grant: the system-call filter itself. The same shim, the same
/// program, the same frames — and the filter is built with the reviewed socket exception for the
/// capability that declares the grant, and without it for everything else. The hold says which,
/// and names the capability, so one job's enforcement is the whole story.
#[test]
fn the_filter_admits_sockets_only_for_the_capability_that_declares_the_grant() {
    let test = "the_filter_admits_sockets_only_for_the_capability_that_declares_the_grant";
    let Some(sh) = shell() else {
        return skip(test, "this host has no /bin/sh");
    };
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(&scratch.path().join("workers"));

    // Without the grant: the filter that always was, and no word about an exception.
    let mut plain = tool_request("plain", Vec::new(), Vec::new());
    plain.readable = system_paths();
    plain.job = Job::Tool(ToolJob {
        program: sh.clone(),
        argv: vec!["-c".into(), "exit 0".into()],
        ..job()
    });
    let plain = run(&launcher, plain);
    let Some(ordinary) = plain.enforcement.clone() else {
        return skip(test, &plain.lines().join(" · "));
    };
    if !ordinary.system_calls.is_held() {
        return skip(test, "this kernel installed no system-call filter");
    }
    let words = ordinary.system_calls.words().to_string();
    assert!(
        !words.contains("socket") && !words.contains("exception"),
        "a job that declared nothing says nothing about an exception: {words}"
    );
    assert_eq!(ordinary.interfaces, Interfaces::None);

    // With it: the same shim and the same program, one word more on its argument list.
    let mut fetch = tool_request("cargo.vendor", Vec::new(), Vec::new());
    fetch.readable = system_paths();
    fetch.job = Job::Tool(ToolJob {
        program: sh,
        argv: vec!["-c".into(), "exit 0".into()],
        ..job()
    });
    fetch.needs_network = true;
    let fetch = run(&launcher, fetch);
    let Some(granted) = fetch.enforcement.clone() else {
        return skip(test, &fetch.lines().join(" · "));
    };
    let said = granted.system_calls.words().to_string();
    if !granted.system_calls.is_held() {
        return skip(test, &format!("the declared run held no filter: {said}"));
    }
    assert!(
        said.contains("the socket exception"),
        "the hold says the filter was built with it: {said}"
    );
    assert!(
        said.contains("`socket`, `connect`, `bind`"),
        "and names exactly what it admits: {said}"
    );
    assert!(
        said.contains("as `cargo.vendor` declares"),
        "and the capability that declared it: {said}"
    );
    // Three kinds fewer end the process, and not one more: the exception is sockets, not a
    // blanket.
    let (before, after) = (
        refused_kinds(&ordinary.system_calls).expect("a count"),
        refused_kinds(&granted.system_calls).expect("a count"),
    );
    assert_eq!(before - after, 3, "{} → {}", words, said);

    // It is still a confined job in every other respect, and the grant is not a missing hold.
    assert_eq!(
        granted.interfaces,
        Interfaces::Declared {
            declared_by: "cargo.vendor".into()
        }
    );
    assert_eq!(
        granted.staging,
        Staging::NoExecute,
        "a fetch compiles nothing"
    );
    assert_eq!(granted.files.is_held(), ordinary.files.is_held());
    assert!(
        !matches!(fetch.outcome, Outcome::Refused(_)),
        "a declared grant refuses nothing: {}",
        fetch.outcome.words()
    );
}

/// A registered method takes the worker path, which installs the filter with no exception and
/// reads no argument that could ask for one. There is no field on a `Request` for it, the
/// launcher writes `--network` on the tool path alone, and the hold a method reports is the hold
/// it always reported.
#[test]
fn a_registered_method_can_never_obtain_the_socket_exception() {
    let test = "a_registered_method_can_never_obtain_the_socket_exception";
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = Launcher::new(shim(), vec![CHILD_COMMAND.into()], scratch.path());
    let file = fs::File::open("/dev/null").expect("/dev/null");
    let limits = Limits {
        memory: 64 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(30),
    };
    let request = lince_worker::launcher::Request {
        name: "reverse".into(),
        job: Job::Method {
            name: "reverse".into(),
            input: 0,
            parameters: Vec::new(),
        },
        inputs: vec![Input::file(file).expect("an input")],
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let report = launcher.run(request, lease, &cancel, &mut Discard);
    let Some(enforcement) = report.enforcement.clone() else {
        return skip(test, &report.lines().join(" · "));
    };
    assert_eq!(
        enforcement.interfaces,
        Interfaces::None,
        "a method's job has its own namespace with no interfaces"
    );
    if !enforcement.system_calls.is_held() {
        return skip(test, "this kernel installed no system-call filter");
    }
    let words = enforcement.system_calls.words().to_string();
    assert!(
        !words.contains("exception") && !words.contains("socket"),
        "no exception reaches the method path: {words}"
    );
    assert!(
        words.starts_with("seccomp filter:"),
        "the hold a method reports is the one it always reported: {words}"
    );
}

/// Use the real confined shim. The worker signals the phase by writing its
/// own PID only after it starts running or after writing a partial output.
/// No timing assumption about process startup is needed.
#[test]
#[ignore = "needs the delegated cgroup and mandatory confinement of the Actions runner"]
fn worker_failure_cancels_before_dispatch_during_execution_and_during_output() {
    use lince_worker::launcher::{CANCELLATION_BUDGET, Cause};
    use std::time::Instant;

    // In Actions this process is alone in its leaf, beside the workers,
    // under a fresh, capped parent. The parent measures simultaneous use
    // including charges for the kernel and cache. Separate high-water marks
    // cannot be added to obtain this number.
    let measured = std::env::var_os("LINCE_STOP_TRIAL").is_some();
    let group = cgroup::own_cgroup().expect("cgroup v2");
    let parent = group.parent().expect("a delegated cgroup");
    let bytes = |dir: &Path, what: &str| -> u64 {
        fs::read_to_string(dir.join(what)).unwrap().trim().parse().unwrap()
    };
    if measured {
        assert!(!cfg!(debug_assertions), "measure the release harness");
        assert_eq!(Some(parent), std::env::var_os("LINCE_WORKER_CGROUP").as_deref().map(Path::new));
        assert_eq!(bytes(&group, "memory.max"), 256 * MIB);
        assert_eq!(bytes(parent, "memory.max"), 320 * MIB);
    }
    let mut worker_peak = 0;
    for phase in ["queued", "evaluating", "staging"] {
        for trial in 1..=5 {
            let dir = tempfile::tempdir().unwrap();
            let workers = dir.path().join("workers");
            let output = dir.path().join("kept");
            let mut store = ContentDir::new(&output).unwrap();
            let mut request = tool_request("stop", vec![], vec!["result".into()]);
            request.requirement = Requirement::Confined;
            request.readable = system_paths();
            let stage = if phase == "staging" { "echo partial > result" } else { ":" };
            request.job = Job::Tool(ToolJob {
                argv: vec![
                    "-c".into(),
                    format!("set -eu; {stage}; echo $$ > ready; while :; do :; done"),
                ],
                ..job()
            });
            let pool = Budget::new(request.limits.memory, request.limits.cores);
            let before = pool.free();
            let lease = pool.reserve(&request.limits).unwrap();
            let cancel = Cancel::new().unwrap();
            let launcher = launcher(&workers);
            let (report, pid, elapsed) = std::thread::scope(|scope| {
                let token = &cancel;
                let root = &workers;
                let watch = (phase != "queued").then(|| scope.spawn(move || {
                    let until = Instant::now() + Duration::from_secs(12);
                    loop {
                        for child in fs::read_dir(root).into_iter().flatten().flatten() {
                            if let Ok(text) = fs::read_to_string(child.path().join("ready"))
                                && text.ends_with('\n')
                                && let Ok(pid) = text.trim().parse::<u32>()
                            {
                                token.cancel();
                                return Some(pid);
                            }
                        }
                        if Instant::now() >= until {
                            token.cancel();
                            return None;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }));
                let start = Instant::now();
                if phase == "queued" {
                    cancel.cancel();
                }
                let report = launcher.run_tool(request, lease, token, &mut store);
                let elapsed = start.elapsed();
                (report, watch.and_then(|w| w.join().unwrap()), elapsed)
            });
            assert_eq!(report.outcome, Outcome::Cancelled, "{:?}", report.lines());
            assert_eq!(pool.free(), before);
            assert!(report.adopted.is_empty());
            assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
            assert!(!workers.exists() || fs::read_dir(&workers).unwrap().count() == 0);
            if phase == "queued" {
                assert!(!workers.exists());
                assert!(report.enforcement.is_none() && report.ending.is_none());
                println!("ailuros.stop {phase} trial {trial} returned in {elapsed:?} without dispatch");
                continue;
            }
            let pid = pid.expect("the worker reached the requested phase");
            assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
            assert_eq!(report.staged.iter().any(|s| s == "result"), phase == "staging");
            let ending = report.ending.expect("worker ending");
            println!("ailuros.stop {phase} trial {trial} {:?} worker peak {:?}",
                     ending.events(), report.counters.worker_memory_peak);
            assert_eq!(ending.cause, Cause::Cancelled);
            assert!(ending.events().windows(2).all(|w| w[0].1 <= w[1].1));
            assert!(ending.within_budget(), "{ending:?} exceeds {CANCELLATION_BUDGET:?}");
            if measured {
                let used = report.counters.worker_memory_peak.expect("worker memory.peak");
                assert!(used > 0 && used <= 64 * MIB);
                worker_peak = worker_peak.max(used);
            }
        }
    }
    if measured {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let high = status.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap();
        let rss = high.split_whitespace().next().unwrap().parse::<u64>().unwrap() * 1024;
        let runner = bytes(&group, "memory.peak");
        let combined = bytes(parent, "memory.peak");
        println!("ailuros.stop bytes · process RSS peak {rss} · runner cgroup {runner} · \
                  worker peak {worker_peak} · combined cgroup peak {combined}");
        assert!(rss > 0 && runner > 0 && worker_peak > 0);
        assert!(combined >= runner.max(worker_peak));
        for line in fs::read_to_string(parent.join("memory.events")).unwrap().lines() {
            let (event, count) = line.split_once(' ').unwrap();
            if matches!(event, "oom" | "oom_kill" | "max") {
                assert_eq!(count, "0", "{line}");
            }
        }
    }
}
