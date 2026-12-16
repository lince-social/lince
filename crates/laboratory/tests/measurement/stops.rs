//! Cancellation through the same admission and launcher as a saved study.
//! A dispatch notice proves the job was sent to a ready worker. It cannot
//! establish which instruction the child was executing when Stop arrived.
use crate::measurement::SEED;
use lince_laboratory::geist::{
    goals::Session,
    learning::{Study, performance},
    worker::{Subject, admission::pressure, dispatch},
};
use lince_worker::{CHILD_COMMAND, Cancel, Launcher, launcher::CANCELLATION_BUDGET};
use serde::Serialize;
use std::time::{Duration, Instant};

const DELAY: Duration = Duration::from_millis(1);
const SAMPLES: u64 = 100;

fn ns(d: Duration) -> u64 {
    d.as_nanos().try_into().unwrap()
}

fn study(seed: u64) -> Study {
    Study::Swing {
        seed,
        epochs: 2,
        reinforcement: false,
    }
}

#[derive(Serialize)]
struct Stop {
    seed: u64,
    submitted_to_dispatch_ns: u64,
    dispatch_to_request_ns: u64,
    launcher_acknowledgement_ns: u64,
    dispatch_stopped_ns: u64,
    worker_ended_ns: u64,
    sublease_released_ns: u64,
    coordinator_return_ns: u64,
}

fn launched(launcher: &Launcher, seed: u64) -> Stop {
    let before = pressure();
    assert_eq!(before.active, 0);
    let task = Subject::Learn(study(seed));
    let draft = task.draft();
    let mut session = Session::new(task.resolve(draft.clone()).unwrap()).unwrap();
    let (token, dispatched) = Cancel::observing_dispatch().unwrap();
    let cancel = &token;
    let (submitted, sent, requested, returned) = std::thread::scope(|scope| {
        let observer = scope.spawn(move || {
            let sent = dispatched.recv_timeout(Duration::from_secs(15));
            if let Ok(at) = &sent {
                std::thread::sleep((*at + DELAY).saturating_duration_since(Instant::now()));
            }
            let requested = Instant::now();
            // A dispatch timeout must still stop the job. It is not a sample.
            cancel.cancel();
            (sent, requested)
        });
        let submitted = Instant::now();
        let outcome = dispatch(launcher, &mut session, task, draft, cancel);
        let returned = Instant::now();
        let (sent, requested) = observer.join().unwrap();
        assert_eq!(outcome.err().as_deref(), Some("trial cancelled"));
        (
            submitted,
            sent.expect("worker did not receive the job"),
            requested,
            returned,
        )
    });
    let after = pressure();
    assert_eq!(after.admissions, before.admissions + 1);
    assert_eq!(after.cancellations, before.cancellations + 1);
    assert_eq!(
        (
            after.active,
            after.reserved_bytes,
            after.reserved_cores,
            after.reserved_tasks
        ),
        (0, 0, 0, 0)
    );
    let end = after.last_cancellation.unwrap();
    assert!(sent >= submitted && requested >= sent + DELAY && returned >= requested);
    assert!(
        end.acknowledged <= end.dispatch_stopped
            && end.dispatch_stopped <= end.worker_ended
            && end.worker_ended <= end.lease_released
            && end.lease_released <= returned - requested
    );
    Stop {
        seed,
        submitted_to_dispatch_ns: ns(sent - submitted),
        dispatch_to_request_ns: ns(requested - sent),
        launcher_acknowledgement_ns: ns(end.acknowledged),
        dispatch_stopped_ns: ns(end.dispatch_stopped),
        worker_ended_ns: ns(end.worker_ended),
        sublease_released_ns: ns(end.lease_released),
        coordinator_return_ns: ns(returned - requested),
    }
}

#[derive(Serialize)]
pub(super) struct Percentiles {
    p50_ns: u64,
    p95_ns: u64,
    p99_ns: u64,
    worst_ns: u64,
}

pub(super) fn percentiles(mut values: Vec<u64>) -> Percentiles {
    assert_eq!(values.len() as u64, SAMPLES);
    values.sort_unstable();
    let at = |p: usize| values[(values.len() * p).div_ceil(100) - 1];
    Percentiles {
        p50_ns: at(50),
        p95_ns: at(95),
        p99_ns: at(99),
        worst_ns: at(100),
    }
}

#[derive(Serialize)]
pub(super) struct Stops {
    clock: &'static str,
    scope: &'static str,
    budget_ns: u64,
    delay_ns: u64,
    first_launcher: Stop,
    launcher_samples: Vec<Stop>,
    launcher_acknowledgement: Percentiles,
    worker_ended: Percentiles,
    sublease_released: Percentiles,
    coordinator_return: Percentiles,
    first_cooperative: performance::Cancellation,
    #[serde(skip)]
    pub cooperative: Vec<performance::Cancellation>,
    cooperative_return: Option<Percentiles>,
    pub launcher_acknowledgement_met: bool,
    pub launcher_release_met: bool,
    pub cooperative_return_met: bool,
}

pub(super) fn run() -> Stops {
    let dir = tempfile::tempdir().unwrap();
    let worker =
        std::env::var_os("LINCE_GEIST_TEST_WORKER").expect("Use the bundled release worker");
    let launcher = Launcher::new(worker, vec![CHILD_COMMAND.into()], dir.path());
    let first_launcher = launched(&launcher, SEED);
    let launcher_samples: Vec<_> = (SEED..SEED + SAMPLES)
        .map(|seed| launched(&launcher, seed))
        .collect();
    let first_cooperative = performance::stop_latency(study(SEED), DELAY).unwrap();
    let cooperative: Vec<_> = (SEED..SEED + SAMPLES)
        .map(|seed| performance::stop_latency(study(seed), DELAY).unwrap())
        .collect();
    let samples = |f: fn(&Stop) -> u64| percentiles(launcher_samples.iter().map(f).collect());
    let budget_ns = ns(CANCELLATION_BUDGET);
    let stops = || {
        launcher_samples
            .iter()
            .chain(std::iter::once(&first_launcher))
    };
    let launcher_acknowledgement_met = stops().all(|s| s.launcher_acknowledgement_ns <= budget_ns);
    let launcher_release_met = stops().all(|s| s.sublease_released_ns <= budget_ns);
    let cooperative_return_met = cooperative
        .iter()
        .chain([&first_cooperative])
        .all(|s| s.acknowledgement_ns.is_some_and(|ns| ns <= budget_ns) && s.checkpoint_bytes > 0);
    Stops {
        clock: "Launcher intervals start at Cancel. Cooperative intervals include polling delay and checkpoint encoding.",
        scope: "The launcher acknowledged Stop after dispatch and terminated the worker. Only the in-process trainer cooperates.",
        budget_ns,
        delay_ns: ns(DELAY),
        launcher_acknowledgement: samples(|s| s.launcher_acknowledgement_ns),
        worker_ended: samples(|s| s.worker_ended_ns),
        sublease_released: samples(|s| s.sublease_released_ns),
        coordinator_return: samples(|s| s.coordinator_return_ns),
        cooperative_return: cooperative
            .iter()
            .map(|s| s.acknowledgement_ns)
            .collect::<Option<Vec<_>>>()
            .map(percentiles),
        first_launcher,
        launcher_samples,
        first_cooperative,
        cooperative,
        launcher_acknowledgement_met,
        launcher_release_met,
        cooperative_return_met,
    }
}
