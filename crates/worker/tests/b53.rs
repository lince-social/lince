//! Fixture B53 (stage 058a): four hostile jobs (allocate past the cap, fork without end, open a
//! socket, read outside the inputs), one endless guest, one input of 64 MiB; each job ended and
//! reported, the test's own thread on time meanwhile, no copy of the large input, the lease back
//! within the cancellation budget.
//!
//! Every worker runs from this crate's `lince-bounded-worker` with a temporary scratch folder; no
//! test reads user data. A test whose limit the running kernel cannot hold (no delegated cgroup,
//! no unprivileged namespaces, no Landlock) says so on its error output and passes without
//! claiming the limit: the fork job, above all, never runs without a kernel process limit.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lince_worker::guest::{GuestLimits, modules};
use lince_worker::launcher::CANCELLATION_BUDGET;
use lince_worker::{
    Budget, CHILD_COMMAND, Cancel, ContentDir, Discard, Input, Job, JobResult, Launcher, Limit,
    Limits, MIB, Outcome, Probe, ProbeResult, Report, Request, Requirement, SealedBlob,
};

// The reference host unpacks the CI test and its worker side by side.
// An ordinary Cargo test always uses Cargo's binary, even if a sibling exists.
fn reference_host() -> bool {
    std::env::var_os("LINCE_TEST_SIBLING_WORKER").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn launcher(scratch: &Path) -> Launcher {
    let program = if reference_host() {
        std::env::current_exe()
            .expect("B53 test executable")
            .with_file_name("lince-bounded-worker")
    } else {
        env!("CARGO_BIN_EXE_lince-bounded-worker").into()
    };
    Launcher::new(program, vec![CHILD_COMMAND.into()], scratch)
}

fn record(report: &Report) {
    if reference_host() {
        eprintln!("{}", report.lines().join("\n"));
    }
}

fn limits(memory: u64, wall: Duration) -> Limits {
    Limits {
        memory,
        cores: 1,
        processes: 8,
        wall,
    }
}

fn request(name: &str, job: Job, inputs: Vec<Input>, limits: Limits) -> Request {
    Request {
        name: name.into(),
        job,
        inputs,
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    }
}

/// Runs `request` on a lease from a pool of exactly its size, and checks the pool is whole again.
fn run(launcher: &Launcher, request: Request) -> Report {
    let budget = Budget::new(request.limits.memory, request.limits.cores);
    let lease = budget.reserve(&request.limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let full = request.limits.memory;
    let report = launcher.run(request, lease, &cancel, &mut Discard);
    record(&report);
    assert_eq!(budget.free().memory, full, "the lease came back");
    report
}

fn skip(test: &str, why: &str) {
    eprintln!("{test}: not proved on this kernel: {why}");
}

#[test]
fn a_64_mib_input_reaches_the_worker_with_no_copy_and_its_output_is_adopted_by_hash() {
    let scratch = tempfile::tempdir().expect("scratch");
    let bytes: Vec<u8> = (0..64 * MIB).map(|i| (i % 251) as u8).collect();
    let blob = SealedBlob::from_bytes("b53-large-input", &bytes).expect("sealed");
    let expected = blob.hash();
    drop(bytes);
    let mut store = ContentDir::new(scratch.path().join("store")).expect("store");
    let launcher = launcher(&scratch.path().join("workers"));
    let limits = limits(48 * MIB, Duration::from_secs(30));
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let report = launcher.run(
        request(
            "large-input",
            Job::Digest { input: 0 },
            vec![Input::Sealed(blob)],
            limits,
        ),
        lease,
        &cancel,
        &mut store,
    );
    record(&report);
    let Outcome::Completed(JobResult::Digest { hash, mapped, .. }) = &report.outcome else {
        panic!("expected a digest, got {:?}", report.lines());
    };
    assert_eq!(hash, expected.as_bytes());
    assert_eq!(*mapped, 64 * MIB);
    // The byte counters: the input travelled as a descriptor, the frames are tiny.
    assert_eq!(report.counters.input_bytes, 64 * MIB);
    assert!(report.counters.channel_out + report.counters.channel_in < 4096);
    // Under a cgroup the worker's own memory stays below the input it read (it held a 48 MiB
    // cap while reading 64 MiB).
    if let Some(peak) = report.counters.worker_memory_peak {
        eprintln!(
            "B53 mapped {mapped} bytes · worker peak {peak} bytes · cap {} bytes",
            limits.memory
        );
        assert!(peak < 64 * MIB, "worker peak {peak}");
    } else {
        skip("64 MiB mapping: worker peak", "no memory.peak counter");
    }
    if !report
        .enforcement
        .as_ref()
        .is_some_and(|e| e.memory.is_kernel())
    {
        skip("64 MiB mapping: 48 MiB cap", "no kernel memory limit");
    }
    assert_eq!(report.adopted.len(), 1);
    assert!(store.contains(&blake3::hash(expected.as_bytes())));
    assert!(report.ending.expect("an ending").within_budget());
    assert_eq!(budget.free().memory, limits.memory);
}

#[test]
fn a_worker_that_allocates_past_its_cap_is_ended_and_its_job_fails() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    let report = run(
        &launcher,
        request(
            "greedy",
            Job::Probe(Probe::Allocate {
                step: 4 * MIB,
                ceiling: 1024 * MIB,
            }),
            Vec::new(),
            limits(64 * MIB, Duration::from_secs(30)),
        ),
    );
    assert_eq!(
        report.outcome,
        Outcome::Stopped(Limit::Memory),
        "{:?}",
        report.lines()
    );
    assert!(report.outcome.is_failure());
    assert!(report.enforcement.expect("started").memory.is_held());
}

#[test]
fn an_endless_guest_stops_at_its_fuel_limit() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    let module = SealedBlob::from_bytes("b53-endless-guest", modules::ENDLESS).expect("sealed");
    let report = run(
        &launcher,
        request(
            "endless",
            Job::Guest {
                module: 0,
                entry: "main".into(),
                limits: GuestLimits {
                    fuel: 2_000_000,
                    memory: 16 * MIB,
                },
            },
            vec![Input::Sealed(module)],
            limits(64 * MIB, Duration::from_secs(30)),
        ),
    );
    assert_eq!(
        report.outcome,
        Outcome::Stopped(Limit::Fuel { used: 2_000_000 }),
        "{:?}",
        report.lines()
    );
}

#[test]
fn a_job_that_forks_without_end_is_stopped_at_its_process_limit() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    if let Err(why) = launcher.cgroups() {
        return skip("fork without end", why);
    }
    let report = run(
        &launcher,
        request(
            "fork",
            Job::Probe(Probe::ForkWithoutEnd),
            Vec::new(),
            limits(64 * MIB, Duration::from_secs(20)),
        ),
    );
    match &report.outcome {
        Outcome::Refused(why) => skip("fork without end", why),
        outcome => {
            assert_eq!(
                outcome,
                &Outcome::Stopped(Limit::Processes),
                "{:?}",
                report.lines()
            );
            assert!(report.ending.expect("an ending").within_budget());
        }
    }
}

#[test]
fn a_hostile_job_cannot_open_a_socket() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    let report = run(
        &launcher,
        request(
            "socket",
            Job::Probe(Probe::OpenSocket {
                address: "192.0.2.1:9".into(),
            }),
            Vec::new(),
            limits(64 * MIB, Duration::from_secs(20)),
        ),
    );
    let enforcement = report.enforcement.clone().expect("started");
    if enforcement.system_calls.is_held() {
        assert_eq!(
            report.outcome,
            Outcome::Stopped(Limit::SystemCall),
            "{:?}",
            report.lines()
        );
    } else if enforcement.network.is_held() {
        assert!(
            matches!(
                report.outcome,
                Outcome::Completed(JobResult::Probe(ProbeResult::Denied(_)))
            ),
            "{:?}",
            report.lines()
        );
    } else {
        skip(
            "open a socket",
            "neither the filter nor the namespace is held",
        );
    }
}

#[test]
fn a_hostile_job_cannot_read_outside_its_inputs() {
    let scratch = tempfile::tempdir().expect("scratch");
    let outside = tempfile::tempdir().expect("outside");
    let secret = outside.path().join("secret");
    std::fs::write(&secret, b"not for the worker").expect("written");
    let launcher = launcher(&scratch.path().join("workers"));
    let report = run(
        &launcher,
        request(
            "read-outside",
            Job::Probe(Probe::ReadOutside { path: secret }),
            Vec::new(),
            limits(64 * MIB, Duration::from_secs(20)),
        ),
    );
    if report.enforcement.clone().expect("started").files.is_held() {
        assert!(
            matches!(
                report.outcome,
                Outcome::Completed(JobResult::Probe(ProbeResult::Denied(_)))
            ),
            "{:?}",
            report.lines()
        );
    } else {
        skip("read outside the inputs", "Landlock is not held");
    }
}

#[test]
fn cancellation_after_dispatch_requires_a_ready_worker_and_releases_its_lease() {
    use lince_worker::launcher::Cause;

    let scratch = tempfile::tempdir().unwrap();
    let launcher = launcher(scratch.path());
    let limits = limits(64 * MIB, Duration::from_secs(30));
    let budget = Budget::new(limits.memory, limits.cores);
    let job = || request("spin", Job::Probe(Probe::Spin), Vec::new(), limits);
    let (token, notice) = Cancel::observing_dispatch().unwrap();
    token.cancel();
    let refused = launcher.run(job(), budget.reserve(&limits).unwrap(), &token, &mut Discard);
    assert!(matches!(refused.outcome, Outcome::Refused(_)));
    assert!(refused.enforcement.is_none() && notice.try_recv().is_err());

    let (token, notice) = Cancel::observing_dispatch().unwrap();
    let cancel = &token;
    let report = std::thread::scope(|scope| {
        let observing = scope.spawn(move || {
            let sent = notice.recv_timeout(Duration::from_secs(15));
            cancel.cancel();
            assert!(sent.is_ok(), "missing dispatch for a ready worker");
            assert!(notice.try_recv().is_err(), "duplicate dispatch notice");
        });
        let report = launcher.run(job(), budget.reserve(&limits).unwrap(), cancel, &mut Discard);
        observing.join().unwrap();
        report
    });
    assert_eq!(report.outcome, Outcome::Cancelled);
    assert!(report.enforcement.is_some());
    assert_eq!(report.ending.unwrap().cause, Cause::Cancelled);
    assert_eq!(budget.free().memory, limits.memory);
}

#[test]
fn ending_a_worker_releases_its_lease_within_the_cancellation_budget() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    let limits = limits(64 * MIB, Duration::from_secs(30));
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).expect("a lease");
    let cancel = Arc::new(Cancel::new().expect("a cancel"));
    let canceller = {
        let cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            cancel.cancel();
        })
    };
    let report = launcher.run(
        request("spin", Job::Probe(Probe::Spin), Vec::new(), limits),
        lease,
        &cancel,
        &mut Discard,
    );
    canceller.join().expect("the canceller");
    record(&report);
    assert_eq!(report.outcome, Outcome::Cancelled, "{:?}", report.lines());
    let ending = report.ending.expect("an ending");
    let events = ending.events();
    assert!(events.windows(2).all(|w| w[0].1 <= w[1].1), "{events:?}");
    assert!(
        ending.within_budget(),
        "lease released after {:?}, budget {CANCELLATION_BUDGET:?}",
        ending.lease_released
    );
    assert_eq!(budget.free().memory, limits.memory);
}

#[test]
fn a_spinning_worker_stops_at_its_deadline_while_this_thread_stays_on_time() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    let done = Arc::new(AtomicBool::new(false));
    let meter = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let period = Duration::from_millis(8);
            let mut worst = Duration::ZERO;
            while !done.load(Ordering::Acquire) {
                let asked = Instant::now();
                std::thread::sleep(period);
                worst = worst.max(asked.elapsed().saturating_sub(period));
            }
            worst
        })
    };
    let report = run(
        &launcher,
        request(
            "deadline",
            Job::Probe(Probe::Spin),
            Vec::new(),
            limits(64 * MIB, Duration::from_millis(500)),
        ),
    );
    done.store(true, Ordering::Release);
    let worst = meter.join().expect("the meter");
    assert_eq!(
        report.outcome,
        Outcome::Stopped(Limit::Time),
        "{:?}",
        report.lines()
    );
    assert!(
        worst < Duration::from_millis(100),
        "worst lateness {worst:?}"
    );
}

#[test]
fn a_lease_too_small_for_the_limits_is_refused_before_anything_starts() {
    let scratch = tempfile::tempdir().expect("scratch");
    let launcher = launcher(scratch.path());
    let small = Budget::new(8 * MIB, 1);
    let lease = small
        .reserve(&limits(8 * MIB, Duration::from_secs(1)))
        .expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let report = launcher.run(
        request(
            "small",
            Job::Probe(Probe::Spin),
            Vec::new(),
            limits(64 * MIB, Duration::from_secs(1)),
        ),
        lease,
        &cancel,
        &mut Discard,
    );
    assert!(matches!(report.outcome, Outcome::Refused(_)));
    assert!(report.enforcement.is_none());
    assert_eq!(small.free().memory, 8 * MIB);
}

#[test]
fn a_registered_method_answers_once_and_its_answer_is_adopted_by_hash() {
    let scratch = tempfile::tempdir().expect("scratch");
    let mut store = ContentDir::new(scratch.path().join("store")).expect("store");
    let launcher = launcher(&scratch.path().join("workers"));
    let limits = limits(64 * MIB, Duration::from_secs(20));
    let method = |parameters: &[u8], name: &str| {
        let blob = SealedBlob::from_bytes("method-input", b"specimen").expect("sealed");
        request(
            "method",
            Job::Method {
                name: name.into(),
                input: 0,
                parameters: parameters.to_vec(),
            },
            vec![Input::Sealed(blob)],
            limits,
        )
    };
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).expect("a lease");
    let cancel = Cancel::new().expect("a cancel");
    let report = launcher.run(method(b"", "reverse"), lease, &cancel, &mut store);
    let Outcome::Completed(JobResult::Method { name, answer, .. }) = &report.outcome else {
        panic!("expected an answer, got {:?}", report.lines());
    };
    assert_eq!(name, "reverse");
    assert_eq!(answer.as_slice(), b"nemiceps");
    assert_eq!(report.adopted.len(), 1);
    assert!(store.contains(&blake3::hash(b"nemiceps")));

    let refused = run(&launcher, method(b"refuse", "reverse"));
    assert_eq!(
        refused.outcome,
        Outcome::Completed(JobResult::Failed("reverse: asked to refuse".into()))
    );
    let unknown = run(&launcher, method(b"", "fold"));
    assert_eq!(
        unknown.outcome,
        Outcome::Completed(JobResult::Failed("this program has no method fold".into()))
    );
}
