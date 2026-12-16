//! The launcher: starts a worker under its limits, gives it one job, ends it, and reports.
//!
//! **One run** ([`Launcher::run`]), on the calling thread, which must outlive the worker (the
//! worker is killed when the thread that started it ends):
//!
//! 1. The lease must cover the limits (admission happened before).
//! 2. A staging folder and a cgroup leaf with the limits are made.
//! 3. The worker starts: its channel at descriptor 3, its inputs after it, every other descriptor
//!    closed at exec; a network namespace of its own (inside a user namespace when unprivileged),
//!    a data-segment limit (the memory fallback), a CPU-time limit, a lower priority, a process
//!    group, death with this thread. A pidfd is opened on it.
//! 4. It is moved into its leaf before it is told anything; then it confines itself and says
//!    what it held. If the caller requires confinement and a limit is missing, it is ended.
//! 5. The job runs until the worker answers, exits, hits its process limit, passes its deadline or
//!    is cancelled.
//! 6. The worker is ended (cgroup kill, process group, pidfd), its leaf removed, its outputs
//!    hashed again and adopted, the staging folder removed, and the lease released, each step
//!    timed ([`Ending`]).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::process::{Pid, PidfdFlags, Signal};

use crate::admission::Lease;
use crate::cgroup::{self, Applied, Leaf};
use crate::child::{CHANNEL_FD, CHILD_COMMAND};
use crate::frame;
use crate::guest::GuestOutcome;
use crate::limits::{Enforcement, Hold, Limits, MIB, Requirement};
use crate::protocol::{Confinement, FromWorker, InputSlot, Job, JobResult, Probe, ToWorker};
use crate::sealed::SealedBlob;
use crate::staging::{self, Adopt, Adopted};

/// How long ending a worker may take, from the decision to the released lease: a proposed
/// starting bound, well inside R0806's 2 s release target.
pub const CANCELLATION_BUDGET: Duration = Duration::from_millis(250);

/// How long a worker has to start and confine itself.
const START_WAIT: Duration = Duration::from_secs(10);
/// How often a running job's process count is read.
const TICK: Duration = Duration::from_millis(20);
/// The most inputs one job takes.
pub const MAX_INPUTS: usize = 32;
/// Descriptors are first copied above this, so placing one never closes another.
const HIGH_FD: RawFd = 100;
/// `CLOSE_RANGE_CLOEXEC`.
const CLOSE_RANGE_CLOEXEC: libc::c_long = 4;
/// Slack over the memory limit for the data-segment limit: the program's own writable data.
const DATA_SLACK: u64 = 128 * MIB;

/// Names the leaves and staging folders of this process.
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// One input.
#[derive(Debug)]
pub enum Input {
    /// Sealed memory from the content store.
    Sealed(SealedBlob),
    /// A read-only descriptor from the content store, and its length.
    File { file: fs::File, len: u64 },
}

impl Input {
    /// A file opened read-only, at its current length.
    pub fn file(file: fs::File) -> io::Result<Input> {
        let len = file.metadata()?.len();
        Ok(Input::File { file, len })
    }

    pub fn len(&self) -> u64 {
        match self {
            Input::Sealed(blob) => blob.len(),
            Input::File { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn fd(&self) -> BorrowedFd<'_> {
        match self {
            Input::Sealed(blob) => blob.as_fd(),
            Input::File { file, .. } => file.as_fd(),
        }
    }
}

/// A job and what it runs with.
#[derive(Debug)]
pub struct Request {
    /// A short name for the leaf and the staging folder ("greedy", "cad-rebuild").
    pub name: String,
    pub job: Job,
    pub inputs: Vec<Input>,
    pub limits: Limits,
    /// Paths it may read besides its inputs.
    pub readable: Vec<PathBuf>,
    pub requirement: Requirement,
}

/// Cancels one run from any thread.
#[derive(Debug)]
pub struct Cancel {
    asked: AtomicBool,
    at: Mutex<Option<Instant>>,
    wake: UnixStream,
    wait: UnixStream,
    dispatch: Option<std::sync::mpsc::SyncSender<Instant>>,
}

impl Cancel {
    pub fn new() -> io::Result<Cancel> {
        let (wake, wait) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        Ok(Cancel {
            asked: AtomicBool::new(false),
            at: Mutex::new(None),
            wake,
            wait,
            dispatch: None,
        })
    }

    /// Observe when this run's job was sent to a ready worker. This marks
    /// successful dispatch, not the first instruction of the job. Neither
    /// a slow observer nor a dropped receiver may block the launcher.
    pub fn observing_dispatch() -> io::Result<(Self, std::sync::mpsc::Receiver<Instant>)> {
        let mut token = Self::new()?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        token.dispatch = Some(tx);
        Ok((token, rx))
    }

    /// Asks the run to end; the first call's instant starts the ending's clock.
    pub fn cancel(&self) {
        {
            let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
            if at.is_none() {
                *at = Some(Instant::now());
            }
        }
        self.asked.store(true, Ordering::Release);
        let _ = (&self.wake).write_all(&[1]);
    }

    pub fn is_cancelled(&self) -> bool {
        self.asked.load(Ordering::Acquire)
    }

    fn requested(&self) -> Option<Instant> {
        *self.at.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The limit a worker stopped at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    Memory,
    Processes,
    Time,
    SystemCall,
    /// A guest's fuel, after `used` instructions.
    Fuel {
        used: u64,
    },
}

impl Limit {
    pub fn words(&self) -> String {
        match self {
            Limit::Memory => "memory limit".into(),
            Limit::Processes => "process limit".into(),
            Limit::Time => "time limit".into(),
            Limit::SystemCall => "system-call filter".into(),
            Limit::Fuel { used } => format!("fuel limit after {used} instructions"),
        }
    }
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The worker answered.
    Completed(JobResult),
    /// Ended at a limit: the job failed.
    Stopped(Limit),
    Cancelled,
    /// Ended otherwise: it crashed, broke the protocol, or its outputs did not match.
    Failed(String),
    /// Not run.
    Refused(String),
}

impl Outcome {
    pub fn words(&self) -> String {
        match self {
            // The worker answered that the job failed: the job failed, it did not complete.
            Outcome::Completed(JobResult::Failed(why)) => format!("failed: {why}"),
            Outcome::Completed(result) => format!("completed: {}", result.words()),
            Outcome::Stopped(limit) => format!("stopped at its {}", limit.words()),
            Outcome::Cancelled => "cancelled".into(),
            Outcome::Failed(why) => format!("failed: {why}"),
            Outcome::Refused(why) => format!("refused: {why}"),
        }
    }

    /// Whether the job failed (anything but an answer).
    pub fn is_failure(&self) -> bool {
        !matches!(self, Outcome::Completed(_))
    }
}

/// Bytes counted on the way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// The inputs' bytes (they travel as descriptors).
    pub input_bytes: u64,
    /// Bytes of frames sent to the worker.
    pub channel_out: u64,
    /// Bytes of frames read from it.
    pub channel_in: u64,
    /// The most memory the worker's cgroup held, when the kernel says.
    pub worker_memory_peak: Option<u64>,
}

/// Why a worker was ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// It answered (or exited) by itself.
    Finished,
    Cancelled,
    Limit,
    Deadline,
    /// It broke the protocol or could not be confined as required.
    Fault,
}

/// One of the four events of an ending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelEvent {
    Acknowledged,
    DispatchStopped,
    WorkerEnded,
    LeaseReleased,
}

impl CancelEvent {
    pub fn word(self) -> &'static str {
        match self {
            CancelEvent::Acknowledged => "acknowledged",
            CancelEvent::DispatchStopped => "dispatch stopped",
            CancelEvent::WorkerEnded => "worker ended",
            CancelEvent::LeaseReleased => "lease released",
        }
    }
}

/// An ending, timed from its decision (a cancellation's request, a limit's detection).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ending {
    pub cause: Cause,
    pub acknowledged: Duration,
    pub dispatch_stopped: Duration,
    pub worker_ended: Duration,
    pub lease_released: Duration,
}

impl Ending {
    pub fn events(&self) -> [(CancelEvent, Duration); 4] {
        [
            (CancelEvent::Acknowledged, self.acknowledged),
            (CancelEvent::DispatchStopped, self.dispatch_stopped),
            (CancelEvent::WorkerEnded, self.worker_ended),
            (CancelEvent::LeaseReleased, self.lease_released),
        ]
    }

    /// Whether the lease came back inside [`CANCELLATION_BUDGET`].
    pub fn within_budget(&self) -> bool {
        self.lease_released <= CANCELLATION_BUDGET
    }
}

/// What one run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub outcome: Outcome,
    /// What the kernel held (absent when the worker never started).
    pub enforcement: Option<Enforcement>,
    pub counters: Counters,
    pub adopted: Vec<Adopted>,
    pub ending: Option<Ending>,
    pub elapsed: Duration,
}

impl Report {
    /// The report in lines: the outcome, the trust, each limit, the counters, the ending.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.outcome.words()];
        if let Some(enforcement) = &self.enforcement {
            lines.push(format!("Worker: {}", enforcement.trust().words()));
            lines.extend(enforcement.lines());
        }
        let c = &self.counters;
        lines.push(format!(
            "Inputs {} bytes as descriptors · frames {} bytes out, {} in{}",
            c.input_bytes,
            c.channel_out,
            c.channel_in,
            c.worker_memory_peak
                .map(|p| format!(" · worker memory peak {:.1} MiB", p as f64 / MIB as f64))
                .unwrap_or_default()
        ));
        if let Some(ending) = &self.ending {
            let events: Vec<String> = ending
                .events()
                .iter()
                .map(|(event, at)| format!("{} {:.1} ms", event.word(), at.as_secs_f64() * 1e3))
                .collect();
            lines.push(format!("Ending: {}", events.join(" · ")));
        }
        lines
    }
}

/// Starts workers from one program.
#[derive(Debug)]
pub struct Launcher {
    program: PathBuf,
    args: Vec<OsString>,
    scratch: PathBuf,
    cgroups: Result<cgroup::Base, String>,
    nice: i32,
}

impl Launcher {
    /// Workers from `program args…`, their staging folders under `scratch`; the cgroup base is
    /// discovered ([`cgroup::Base::discover`]).
    pub fn new(
        program: impl Into<PathBuf>,
        args: Vec<OsString>,
        scratch: impl Into<PathBuf>,
    ) -> Launcher {
        Launcher {
            program: program.into(),
            args,
            scratch: scratch.into(),
            cgroups: cgroup::Base::discover(),
            nice: 10,
        }
    }

    /// Workers from this very program (`<this program> bounded-worker`).
    pub fn this_program(scratch: impl Into<PathBuf>) -> io::Result<Launcher> {
        Ok(Launcher::new(
            std::env::current_exe()?,
            vec![CHILD_COMMAND.into()],
            scratch,
        ))
    }

    /// Another cgroup base, or none (`Err(why)`).
    pub fn with_cgroups(mut self, cgroups: Result<cgroup::Base, String>) -> Launcher {
        self.cgroups = cgroups;
        self
    }

    /// The nice value workers start at (10 unless set).
    pub fn with_nice(mut self, nice: i32) -> Launcher {
        self.nice = nice;
        self
    }

    pub fn cgroups(&self) -> Result<&cgroup::Base, &str> {
        self.cgroups.as_ref().map_err(String::as_str)
    }

    /// Runs `request` on `lease`; outputs go to `store`. See the module for the steps.
    pub fn run(
        &self,
        request: Request,
        lease: Lease,
        cancel: &Cancel,
        store: &mut dyn Adopt,
    ) -> Report {
        let started = Instant::now();
        let mut counters = Counters {
            input_bytes: request.inputs.iter().map(Input::len).sum(),
            ..Counters::default()
        };
        let refuse = |why: String, counters: Counters| Report {
            outcome: Outcome::Refused(why),
            enforcement: None,
            counters,
            adopted: Vec::new(),
            ending: None,
            elapsed: started.elapsed(),
        };
        if !lease.covers(&request.limits) {
            return refuse("its lease does not cover its limits".into(), counters);
        }
        if request.inputs.len() > MAX_INPUTS {
            return refuse(format!("more than {MAX_INPUTS} inputs"), counters);
        }
        if cancel.is_cancelled() {
            return refuse("cancelled before it started".into(), counters);
        }
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            "lince-worker-{}-{serial}-{}",
            std::process::id(),
            request
                .name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .take(24)
                .collect::<String>()
        );
        let staging = self.scratch.join(&name);
        let made = fs::create_dir_all(&self.scratch)
            .and_then(|()| fs::DirBuilder::new().mode(0o700).create(&staging));
        if let Err(e) = made {
            return refuse(format!("its staging folder: {e}"), counters);
        }
        let (leaf, applied) = match &self.cgroups {
            Ok(base) => match Leaf::create(base, &name, &request.limits) {
                Ok((leaf, applied)) => (Some(leaf), applied),
                Err(e) => (
                    None,
                    Applied::missing(&format!(
                        "no cgroup could be made in {}: {e}",
                        base.dir().display()
                    )),
                ),
            },
            Err(why) => (None, Applied::missing(why)),
        };
        let data_limit = if applied.memory.is_kernel() {
            request.limits.memory.saturating_mul(2) + DATA_SLACK
        } else {
            request.limits.memory + DATA_SLACK
        };
        let spawned = self.spawn(&request, data_limit);
        let (child, channel) = match spawned {
            Ok(pair) => pair,
            Err(e) => {
                if let Some(leaf) = leaf {
                    let _ = leaf.remove(Duration::ZERO);
                }
                let _ = fs::remove_dir_all(&staging);
                return refuse(format!("the worker could not be started: {e}"), counters);
            }
        };
        let mut worker = Worker {
            child,
            channel,
            pidfd: None,
            leaf,
            staging,
        };
        let outcome = worker.drive(&request, applied, data_limit, cancel, &mut counters);
        let (outcome, enforcement, decided, cause, acknowledged) = outcome;
        // Dispatch stops: nothing more is sent or read.
        let _ = worker.channel.shutdown(std::net::Shutdown::Both);
        let dispatch_stopped = decided.elapsed();
        let stderr = worker.end();
        let worker_ended = decided.elapsed();
        let mut outcome = match outcome {
            Pending::Answered(result) => {
                let outputs = staging_outputs(&result)
                    .map(|outputs| outputs.to_vec())
                    .unwrap_or_default();
                match staging::adopt_outputs(&worker.staging, &outputs, store) {
                    Ok(adopted) => (completed(result), adopted),
                    Err(why) => (Outcome::Failed(why), Vec::new()),
                }
            }
            Pending::Exited(status) => (classify(status, worker.counters(), &stderr), Vec::new()),
            Pending::Decided(outcome) => (outcome, Vec::new()),
        };
        counters.worker_memory_peak = worker.counters().memory_peak;
        worker.remove();
        drop(lease);
        let lease_released = decided.elapsed();
        if let Outcome::Failed(why) = &mut outcome.0
            && !stderr.trim().is_empty()
        {
            why.push_str(&format!(" ({})", stderr.trim()));
        }
        Report {
            outcome: outcome.0,
            enforcement,
            counters,
            adopted: outcome.1,
            ending: Some(Ending {
                cause,
                acknowledged,
                dispatch_stopped,
                worker_ended,
                lease_released,
            }),
            elapsed: started.elapsed(),
        }
    }

    /// Starts the worker (see the module, step 3).
    fn spawn(&self, request: &Request, data_limit: u64) -> io::Result<(Child, UnixStream)> {
        let (ours, theirs) = UnixStream::pair()?;
        let mut sources: Vec<OwnedFd> = Vec::with_capacity(1 + request.inputs.len());
        sources.push(rustix::io::fcntl_dupfd_cloexec(&theirs, HIGH_FD)?);
        for input in &request.inputs {
            sources.push(rustix::io::fcntl_dupfd_cloexec(input.fd(), HIGH_FD)?);
        }
        drop(theirs);
        let raw: Vec<RawFd> = sources.iter().map(AsRawFd::as_raw_fd).collect();
        let cpu_seconds = request.limits.wall.as_secs() + 1;
        let nice = self.nice;
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(path) = std::env::var_os("LD_LIBRARY_PATH") {
            command.env("LD_LIBRARY_PATH", path);
        }
        // SAFETY: the closure runs in the child between fork and exec. It only reads `raw` (moved
        // in, never grown) and makes async-signal-safe system calls; it allocates nothing.
        unsafe {
            command.pre_exec(move || prepare(&raw, data_limit, cpu_seconds, nice));
        }
        let child = command.spawn()?;
        drop(sources);
        Ok((child, ours))
    }
}

/// Between fork and exec, in the worker: descriptors placed, the rest closed at exec, its own
/// network namespace, resource limits, priority, death with the starting thread.
fn prepare(fds: &[RawFd], data_limit: u64, cpu_seconds: u64, nice: i32) -> io::Result<()> {
    for (i, &fd) in fds.iter().enumerate() {
        let target = CHANNEL_FD + i as RawFd;
        // SAFETY: duplicating an open descriptor onto a number below every source.
        if unsafe { libc::dup2(fd, target) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let first_free = libc::c_long::from(CHANNEL_FD) + fds.len() as libc::c_long;
    let last: libc::c_long = libc::c_long::from(u32::MAX);
    // SAFETY: marks every later descriptor close-on-exec; a kernel without close_range refuses,
    // and the descriptors keep their own flags (this program opens them close-on-exec).
    let _ = unsafe { libc::syscall(libc::SYS_close_range, first_free, last, CLOSE_RANGE_CLOEXEC) };
    // SAFETY: unshare in the one-threaded child; on refusal, a network namespace alone (which
    // needs privilege), else none, which the launcher reads and reports.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) } != 0 {
        // SAFETY: as above.
        let _ = unsafe { libc::unshare(libc::CLONE_NEWNET) };
    }
    let data = libc::rlimit {
        rlim_cur: data_limit,
        rlim_max: data_limit,
    };
    let cpu = libc::rlimit {
        rlim_cur: cpu_seconds,
        rlim_max: cpu_seconds + 1,
    };
    let core = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: lowering this process's own limits with live values.
    unsafe {
        libc::setrlimit(libc::RLIMIT_DATA, &data);
        libc::setrlimit(libc::RLIMIT_CPU, &cpu);
        libc::setrlimit(libc::RLIMIT_CORE, &core);
        libc::setpriority(libc::PRIO_PROCESS, 0, nice);
        libc::prctl(
            libc::PR_SET_PDEATHSIG,
            libc::c_ulong::from(libc::SIGKILL.unsigned_abs()),
        );
    }
    Ok(())
}

/// Where a run stood when the waiting ended.
enum Pending {
    Answered(JobResult),
    Exited(ExitStatus),
    Decided(Outcome),
}

/// What waiting woke for.
enum Wake {
    Frame(FromWorker),
    Exited,
    Cancelled,
    Deadline,
    ProcessLimit,
    Broken(String),
}

/// A started worker.
struct Worker {
    child: Child,
    channel: UnixStream,
    pidfd: Option<OwnedFd>,
    leaf: Option<Leaf>,
    staging: PathBuf,
}

type Driven = (Pending, Option<Enforcement>, Instant, Cause, Duration);

impl Worker {
    fn counters(&self) -> cgroup::Counters {
        self.leaf.as_ref().map(Leaf::counters).unwrap_or_default()
    }

    /// Steps 4 and 5: the leaf, the confinement, the job. Returns where it stood, what was held,
    /// when the end was decided, why, and how long the acknowledgement took.
    fn drive(
        &mut self,
        request: &Request,
        applied: Applied,
        data_limit: u64,
        cancel: &Cancel,
        counters: &mut Counters,
    ) -> Driven {
        let pid = self.child.id();
        self.pidfd = Pid::from_raw(pid as i32)
            .and_then(|p| rustix::process::pidfd_open(p, PidfdFlags::empty()).ok());
        let _ = self.channel.set_read_timeout(Some(Duration::from_secs(2)));
        let mut applied = applied;
        if let Some(leaf) = &self.leaf {
            let moved = leaf.adopt(pid).and_then(|()| {
                if leaf.holds(pid) {
                    Ok(())
                } else {
                    Err(io::Error::other("it is not in its cgroup"))
                }
            });
            if let Err(e) = moved {
                applied = Applied::missing(&format!("the worker could not join its cgroup: {e}"));
            }
        }
        let network = own_network(pid);
        let fault = |why: String| {
            let now = Instant::now();
            (
                Pending::Decided(Outcome::Failed(why)),
                None,
                now,
                Cause::Fault,
                Duration::ZERO,
            )
        };
        let slots: Vec<InputSlot> = request
            .inputs
            .iter()
            .enumerate()
            .map(|(i, input)| InputSlot {
                fd: CHANNEL_FD + 1 + i as RawFd,
                len: input.len(),
            })
            .collect();
        let confinement = ToWorker::Confine(Confinement {
            staging: self.staging.clone(),
            readable: request.readable.clone(),
            inputs: slots,
        });
        match frame::write(&self.channel, &confinement) {
            Ok(n) => counters.channel_out += n,
            Err(e) => return fault(format!("the worker did not take its confinement: {e}")),
        }
        let report = match self.wait(Instant::now() + START_WAIT, cancel, counters) {
            Wake::Frame(FromWorker::Ready(report)) => report,
            Wake::Frame(FromWorker::Done(_)) => {
                return fault("the worker answered before it was given a job".into());
            }
            Wake::Cancelled => return self.cancelled(cancel, None),
            Wake::Exited => {
                return fault("the worker ended before it was confined".into());
            }
            Wake::Deadline => return fault("the worker did not start in time".into()),
            Wake::ProcessLimit => {
                return fault("the worker hit its process limit while starting".into());
            }
            Wake::Broken(why) => return fault(why),
        };
        let memory = if applied.memory.is_kernel() {
            applied.memory
        } else {
            Hold::Fallback(format!(
                "data-segment limit {} MiB (no cgroup: {})",
                data_limit / MIB,
                applied.memory.words()
            ))
        };
        let cpu = if applied.cpu.is_kernel() {
            applied.cpu
        } else {
            Hold::Fallback(format!(
                "CPU time and the deadline only, not a share of cores (no cgroup: {})",
                applied.cpu.words()
            ))
        };
        let enforcement = Enforcement {
            memory,
            cpu,
            processes: applied.processes,
            files: report.files,
            system_calls: report.system_calls,
            network,
        };
        let refusal = match (&request.requirement, &request.job) {
            (Requirement::Confined, _) if !enforcement.missing().is_empty() => Some(format!(
                "confinement is required and these limits are not held: {}",
                enforcement.missing().join(", ")
            )),
            (_, Job::Probe(Probe::ForkWithoutEnd)) if !enforcement.processes.is_kernel() => Some(
                "a job that forks without end runs only under a process limit the kernel holds"
                    .to_string(),
            ),
            _ => None,
        };
        if let Some(why) = refusal {
            let now = Instant::now();
            return (
                Pending::Decided(Outcome::Refused(why)),
                Some(enforcement),
                now,
                Cause::Fault,
                Duration::ZERO,
            );
        }
        match frame::write(&self.channel, &ToWorker::Run(request.job.clone())) {
            Ok(n) => counters.channel_out += n,
            Err(e) => {
                let now = Instant::now();
                return (
                    Pending::Decided(Outcome::Failed(format!("the job was not sent: {e}"))),
                    Some(enforcement),
                    now,
                    Cause::Fault,
                    Duration::ZERO,
                );
            }
        }
        if let Some(tx) = &cancel.dispatch {
            let _ = tx.try_send(Instant::now());
        }
        let wake = self.wait(Instant::now() + request.limits.wall, cancel, counters);
        let now = Instant::now();
        let decided = |pending: Pending, cause: Cause| {
            (
                pending,
                Some(enforcement.clone()),
                now,
                cause,
                Duration::ZERO,
            )
        };
        match wake {
            Wake::Frame(FromWorker::Done(result)) => {
                decided(Pending::Answered(result), Cause::Finished)
            }
            Wake::Frame(FromWorker::Ready(_)) => decided(
                Pending::Decided(Outcome::Failed("the worker said it was ready twice".into())),
                Cause::Fault,
            ),
            Wake::Exited => match self.reap(Duration::from_millis(100)) {
                Some(status) => {
                    let cause = if status.success() {
                        Cause::Finished
                    } else {
                        Cause::Limit
                    };
                    decided(Pending::Exited(status), cause)
                }
                None => decided(
                    Pending::Decided(Outcome::Failed("the worker closed its channel".into())),
                    Cause::Fault,
                ),
            },
            Wake::Cancelled => self.cancelled(cancel, Some(enforcement.clone())),
            Wake::Deadline => decided(
                Pending::Decided(Outcome::Stopped(Limit::Time)),
                Cause::Deadline,
            ),
            Wake::ProcessLimit => decided(
                Pending::Decided(Outcome::Stopped(Limit::Processes)),
                Cause::Limit,
            ),
            Wake::Broken(why) => decided(Pending::Decided(Outcome::Failed(why)), Cause::Fault),
        }
    }

    /// A cancellation, timed from its request.
    fn cancelled(&self, cancel: &Cancel, enforcement: Option<Enforcement>) -> Driven {
        let now = Instant::now();
        let requested = cancel.requested().unwrap_or(now);
        (
            Pending::Decided(Outcome::Cancelled),
            enforcement,
            requested,
            Cause::Cancelled,
            now.saturating_duration_since(requested),
        )
    }

    /// Waits for a frame, the worker's exit, a cancellation, the deadline or the process limit.
    fn wait(&mut self, deadline: Instant, cancel: &Cancel, counters: &mut Counters) -> Wake {
        loop {
            if cancel.is_cancelled() {
                return Wake::Cancelled;
            }
            if self.counters().process_limit_hits > 0 {
                return Wake::ProcessLimit;
            }
            let now = Instant::now();
            if now >= deadline {
                return Wake::Deadline;
            }
            let tick = (deadline - now).min(TICK);
            let timeout = Timespec {
                tv_sec: tick.as_secs() as _,
                tv_nsec: tick.subsec_nanos() as _,
            };
            let (readable, exited) = {
                let mut fds = vec![
                    PollFd::new(&self.channel, PollFlags::IN),
                    PollFd::new(&cancel.wait, PollFlags::IN),
                ];
                if let Some(pidfd) = &self.pidfd {
                    fds.push(PollFd::new(pidfd, PollFlags::IN));
                }
                match rustix::event::poll(&mut fds, Some(&timeout)) {
                    Ok(_) => {}
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(e) => return Wake::Broken(format!("waiting for the worker: {e}")),
                }
                let ready = PollFlags::IN | PollFlags::HUP | PollFlags::ERR;
                (
                    fds[0].revents().intersects(ready),
                    fds.get(2).is_some_and(|fd| fd.revents().intersects(ready)),
                )
            };
            if readable {
                let read: io::Result<(FromWorker, u64)> = frame::read(&self.channel);
                return match read {
                    Ok((message, n)) => {
                        counters.channel_in += n;
                        Wake::Frame(message)
                    }
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Wake::Exited,
                    Err(_) if exited => Wake::Exited,
                    Err(e) => Wake::Broken(format!("the worker's frame: {e}")),
                };
            }
            if exited {
                return Wake::Exited;
            }
        }
    }

    /// Waits up to `within` for the worker to exit by itself; its status.
    fn reap(&mut self, within: Duration) -> Option<ExitStatus> {
        let until = Instant::now() + within;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(1)),
                _ => return None,
            }
        }
    }

    /// Step 6: ends the worker and everything it started; returns the end of what it wrote to
    /// its error output.
    fn end(&mut self) -> String {
        if let Some(leaf) = &self.leaf {
            let _ = leaf.kill();
        }
        if self.reap(Duration::ZERO).is_none() {
            if let Some(pid) = Pid::from_raw(self.child.id() as i32) {
                let _ = rustix::process::kill_process_group(pid, Signal::KILL);
            }
            match &self.pidfd {
                Some(pidfd) => {
                    let _ = rustix::process::pidfd_send_signal(pidfd, Signal::KILL);
                }
                None => {
                    let _ = self.child.kill();
                }
            }
        }
        let _ = self.child.wait();
        match self.child.stderr.take() {
            Some(stderr) => tail(stderr),
            None => String::new(),
        }
    }

    /// Removes the leaf and the staging folder.
    fn remove(&mut self) {
        if let Some(leaf) = self.leaf.take() {
            let _ = leaf.remove(Duration::from_millis(100));
        }
        let _ = fs::remove_dir_all(&self.staging);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        self.remove();
    }
}

/// The last 4 KiB the worker wrote to its error output, without waiting for more.
fn tail(mut stderr: ChildStderr) -> String {
    let mut kept: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 4096];
    for _ in 0..64 {
        let zero = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let ready = {
            let mut fds = [PollFd::new(&stderr, PollFlags::IN)];
            rustix::event::poll(&mut fds, Some(&zero)).is_ok_and(|n| n > 0)
        };
        if !ready {
            break;
        }
        match stderr.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                kept.extend_from_slice(&buffer[..n]);
                if kept.len() > 4096 {
                    kept.drain(..kept.len() - 4096);
                }
            }
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Whether the worker is in a network namespace other than this program's.
fn own_network(pid: u32) -> Hold {
    let ours = fs::read_link("/proc/self/ns/net");
    let theirs = fs::read_link(format!("/proc/{pid}/ns/net"));
    match (ours, theirs) {
        (Ok(a), Ok(b)) if a != b => Hold::Kernel("a network namespace with no interfaces".into()),
        (Ok(_), Ok(_)) => Hold::Missing(
            "the kernel refused it a network namespace (unprivileged user namespaces may be off)"
                .into(),
        ),
        (Err(e), _) | (_, Err(e)) => Hold::Missing(format!("its namespace could not be read: {e}")),
    }
}

/// The outputs an answer names, if it names any.
fn staging_outputs(result: &JobResult) -> Option<&[crate::protocol::Output]> {
    match result {
        JobResult::Digest { outputs, .. } | JobResult::Method { outputs, .. } => Some(outputs),
        _ => None,
    }
}

/// An answer as an outcome: a guest at its fuel limit stopped there.
fn completed(result: JobResult) -> Outcome {
    match result {
        JobResult::Guest(GuestOutcome::FuelExhausted { fuel_used, .. }) => {
            Outcome::Stopped(Limit::Fuel { used: fuel_used })
        }
        other => Outcome::Completed(other),
    }
}

/// Why a worker that exited without answering ended.
fn classify(status: ExitStatus, counters: cgroup::Counters, stderr: &str) -> Outcome {
    if counters.oom_kills > 0 {
        return Outcome::Stopped(Limit::Memory);
    }
    if counters.process_limit_hits > 0 {
        return Outcome::Stopped(Limit::Processes);
    }
    match status.signal() {
        Some(libc::SIGSYS) => Outcome::Stopped(Limit::SystemCall),
        Some(libc::SIGXCPU) => Outcome::Stopped(Limit::Time),
        Some(libc::SIGABRT) if stderr.contains("memory allocation of") => {
            Outcome::Stopped(Limit::Memory)
        }
        Some(signal) => Outcome::Failed(format!("the worker ended on signal {signal}")),
        None => Outcome::Failed(format!("the worker exited ({status}) without answering")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exits_are_classified_by_counter_then_signal() {
        let none = cgroup::Counters::default();
        let killed = ExitStatus::from_raw(libc::SIGKILL);
        let oom = cgroup::Counters {
            oom_kills: 1,
            ..none
        };
        assert_eq!(classify(killed, oom, ""), Outcome::Stopped(Limit::Memory));
        assert_eq!(
            classify(ExitStatus::from_raw(libc::SIGSYS), none, ""),
            Outcome::Stopped(Limit::SystemCall)
        );
        assert_eq!(
            classify(
                ExitStatus::from_raw(libc::SIGABRT),
                none,
                "memory allocation of 4194304 bytes failed"
            ),
            Outcome::Stopped(Limit::Memory)
        );
        assert!(matches!(classify(killed, none, ""), Outcome::Failed(_)));
    }

    #[test]
    fn a_guest_at_its_fuel_limit_is_a_stop() {
        let fuel = completed(JobResult::Guest(GuestOutcome::FuelExhausted {
            fuel_used: 9,
            memory: 0,
            refused_growth: 0,
        }));
        assert_eq!(fuel, Outcome::Stopped(Limit::Fuel { used: 9 }));
        assert!(fuel.is_failure());
        assert_eq!(
            fuel.words(),
            "stopped at its fuel limit after 9 instructions"
        );
    }

    #[test]
    fn a_failure_the_worker_answers_reads_as_failed() {
        let failed = Outcome::Completed(JobResult::Failed("fold: no input".into()));
        assert_eq!(failed.words(), "failed: fold: no input");
        let answered = Outcome::Completed(JobResult::Method {
            name: "fold".into(),
            answer: vec![1, 2],
            outputs: Vec::new(),
        });
        assert_eq!(answered.words(), "completed: fold answered with 2 bytes");
    }
}
