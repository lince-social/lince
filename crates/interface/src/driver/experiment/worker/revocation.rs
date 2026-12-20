//! Repeat the stop study through the project's grant boundary. A controlled
//! process supplies reproducible readiness signals instead of relying on
//! simulator speed. It runs under the real worker's mandatory confinement.
use super::{NEXT, RUNS};
use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{JobKind, JobSpec, Jobs, Running};
use lince_ailuros_project::session::{Capability, Seed, Session};
use lince_worker::launcher::{CANCELLATION_BUDGET, Cause, ToolRequest};
use lince_worker::{
    Budget, CHILD_COMMAND, Cancel, ContentDir, Job, Launcher, Limits, MIB, Outcome, Requirement,
    ToolJob,
};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

struct Grant {
    active: Cell<bool>,
    token: Arc<Cancel>,
}

impl Jobs for Grant {
    fn capabilities(&self) -> Vec<Capability> {
        let id = JobKind::Ngspice.id();
        vec![if self.active.get() {
            Capability::available(id)
        } else {
            Capability::unavailable(id, "tool selection withdrawn")
        }]
    }

    fn provider_key(&self, _: JobKind) -> Option<String> {
        self.active
            .get()
            .then(|| "controlled stop trial".to_owned())
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        assert!(self.active.get(), "dispatch after confirmed revocation");
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        RUNS.lock().unwrap().insert(id, self.token.clone());
        Ok(Running {
            id,
            kind: spec.kind,
            read_digest: spec.read_digest(),
        })
    }

    fn cancel(&self, running: &Running) -> Result<(), Error> {
        super::cancel(running.id);
        Ok(())
    }
}

fn await_worker(root: &Path) -> Option<u32> {
    let until = Instant::now() + Duration::from_secs(12);
    while Instant::now() < until {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            if let Ok(text) = fs::read_to_string(entry.path().join("ready"))
                && text.ends_with('\n')
                && let Ok(pid) = text.trim().parse()
            {
                return Some(pid);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

#[test]
#[ignore = "requires the delegated cgroup and bounded worker in Actions"]
fn revoking_a_grant_cancels_queued_evaluating_and_staging_workers() {
    let shim = PathBuf::from(std::env::var_os("LINCE_BOUNDED_WORKER").expect("bounded worker"));
    for phase in ["queued", "evaluating", "staging"] {
        for trial in 1..=5 {
            let mut session = Session::new_project("Head", Seed::Sheet).unwrap().0;
            let grant = Grant {
                active: Cell::new(true),
                token: Arc::new(Cancel::new().unwrap()),
            };
            session.offer(&grant);
            let spec = JobSpec::new(
                JobKind::Ngspice,
                Default::default(),
                serde_json::json!({"experiment":"stop"}),
            );
            let run = session.run(spec.clone(), &grant).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("workers");
            let kept = dir.path().join("results");
            let mut store = ContentDir::new(&kept).unwrap();
            let launcher = Launcher::new(&shim, vec![CHILD_COMMAND.into()], &root).with_shim(&shim);
            let stage = if phase == "staging" {
                "echo partial > print.txt"
            } else {
                ":"
            };
            let request = ToolRequest {
                name: "revocation".into(),
                job: Job::Tool(ToolJob {
                    program: "/bin/sh".into(),
                    argv: vec![
                        "-c".into(),
                        format!("set -eu; {stage}; echo $$ > ready; while :; do :; done"),
                    ],
                    work: root.clone(),
                    stdout: "stdout".into(),
                    stderr: "stderr".into(),
                    env: vec![],
                }),
                inputs: vec![],
                limits: Limits {
                    memory: 64 * MIB,
                    cores: 1,
                    processes: 8,
                    wall: Duration::from_secs(20),
                },
                readable: [
                    "/bin",
                    "/usr/bin",
                    "/lib",
                    "/lib64",
                    "/usr/lib",
                    "/usr/lib64",
                    "/etc/ld.so.cache",
                ]
                .into_iter()
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .collect(),
                requirement: Requirement::Confined,
                outputs: vec!["print.txt".into()],
                staging_env: vec![],
                runs_what_it_writes: false,
                needs_network: false,
                produces: None,
            };
            let pool = Budget::new(request.limits.memory, request.limits.cores);
            let before = pool.free();
            let lease = pool.reserve(&request.limits).unwrap();
            let token = grant.token.clone();
            let mut withdraw = || {
                let start = Instant::now();
                grant.active.set(false);
                let mut stopped = session.refresh_access(&grant);
                assert_eq!(stopped.len(), 1);
                let (job, result) = stopped.pop().unwrap();
                result.unwrap();
                assert_eq!(job, run);
                assert!(grant.token.is_cancelled());
                start
            };
            let execute = move || launcher.run_tool(request, lease, &token, &mut store);
            let (report, pid, elapsed) = if phase == "queued" {
                let start = withdraw();
                (execute(), None, start.elapsed())
            } else {
                std::thread::scope(|scope| {
                    let running = scope.spawn(execute);
                    let pid = await_worker(&root);
                    let start = withdraw();
                    (running.join().unwrap(), pid, start.elapsed())
                })
            };
            RUNS.lock().unwrap().remove(&run.id);
            assert_eq!(report.outcome, Outcome::Cancelled, "{:?}", report.lines());
            assert!(report.adopted.is_empty());
            assert_eq!(fs::read_dir(&kept).unwrap().count(), 0);
            assert!(!root.exists() || fs::read_dir(&root).unwrap().count() == 0);
            assert_eq!(pool.free(), before);
            assert!(session.ledger().in_flight().is_empty());
            assert!(session.run(spec, &grant).is_err());
            if phase == "queued" {
                assert!(!root.exists() && report.enforcement.is_none() && report.ending.is_none());
                println!("ailuros.stop revoked {phase} trial {trial}: {elapsed:?}, no dispatch");
            } else {
                let pid = pid.expect("worker reached the requested phase");
                assert!(!PathBuf::from(format!("/proc/{pid}")).exists());
                assert_eq!(
                    report.staged.iter().any(|p| p == "print.txt"),
                    phase == "staging"
                );
                let ending = report.ending.unwrap();
                println!(
                    "ailuros.stop revoked {phase} trial {trial}: {elapsed:?}, {:?}, peak {:?}",
                    ending.events(),
                    report.counters.worker_memory_peak
                );
                assert_eq!(ending.cause, Cause::Cancelled);
                assert!(ending.events().windows(2).all(|w| w[0].1 <= w[1].1));
                assert!(ending.within_budget());
            }
            assert!(
                elapsed <= CANCELLATION_BUDGET,
                "revocation took {elapsed:?}"
            );
        }
    }
}
