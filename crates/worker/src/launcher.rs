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
//!
//! **One tool run** ([`Launcher::run_tool`]) is the same six steps for a program that speaks no
//! protocol. It takes the same admission check, the same input limit, the same staging folder, the
//! same cgroup leaf, the same pre-exec preparation, the same descendant termination, the same
//! adoption by hash and the same ending accounting. Only four things differ, and each is forced by
//! the tool being foreign:
//!
//! - it starts `<this program> bounded-tool` — the confining shim
//!   ([`child::exec_tool`](crate::child::exec_tool)) — never the tool itself, and adds
//!   `--executable-staging` ([`EXECUTABLE_STAGING`]) only for a capability that declares it
//!   compiles a program into its staging folder and then runs it
//!   ([`ToolRequest::runs_what_it_writes`]). That one word is the whole difference between a
//!   staging tree that is writable and one that is writable and executable; it is reported back
//!   in [`Enforcement::staging`](crate::limits::Enforcement::staging), and a worker never gets
//!   it. It adds `--network` ([`NETWORK`]) the same way, for the one capability that declares it
//!   must reach the network ([`ToolRequest::needs_network`]): that child unshares the user
//!   namespace alone and keeps this program's network namespace, which is reported in
//!   [`Enforcement::interfaces`](crate::limits::Enforcement::interfaces) and which a worker never
//!   gets either;
//! - it sends a [`ToolJob`] instead of a method, and both frames before it waits, because the shim
//!   must know the program's path to be allowed to run it;
//! - it reads **one** [`ConfinementReport`](crate::protocol::ConfinementReport) and then waits for
//!   the process to exit, instead of waiting for an answer; the channel's end of file marks the
//!   exec, not the end of the run;
//! - the exit status comes from `wait`, and **any exit the tool reached completes**
//!   ([`JobResult::Tool`]). A non-zero status is a finding, not a failure:
//!   [`tool::interpret`](crate::tool::interpret) reads it, this module never does.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::process::{Pid, PidfdFlags, Signal};

use crate::admission::Lease;
use crate::cgroup::{self, Applied, Leaf};
use crate::child::{CHANNEL_FD, CHILD_COMMAND, EXECUTABLE_STAGING, NETWORK, TOOL_COMMAND};
use crate::frame;
use crate::guest::GuestOutcome;
use crate::limits::{Enforcement, Hold, Interfaces, Limits, MIB, Requirement, Staging};
use crate::protocol::{
    Confinement, FromWorker, InputSlot, Job, JobResult, Output, Probe, ToWorker, ToolJob,
};
use crate::sealed::SealedBlob;
use crate::staging::{self, Adopt, Adopted};

mod namespaces;
mod session;
pub use session::{CallError, Closed, Session};

/// How long ending a worker may take, from the decision to the released lease: a proposed
/// starting bound, well inside R0806's 2 s release target.
pub const CANCELLATION_BUDGET: Duration = Duration::from_millis(250);

/// How long a worker has to start and confine itself.
const START_WAIT: Duration = Duration::from_secs(10);
/// How often a running job's process count is read.
const TICK: Duration = Duration::from_millis(20);
/// The most inputs one job takes.
pub const MAX_INPUTS: usize = 32;
/// The most bytes of one capture file a tool run reads back ([`ToolReport::stdout`]).
///
/// The protocol's own frame bound ([`frame::MAX_FRAME`], 1 MiB): a capture is diagnostics, and a
/// tool that writes more than a mebibyte of them has stopped answering and started reporting. The
/// rest is left unread and said to be unread — [`ToolReport::stdout_truncated`] — never quietly
/// cut. A verdict a Record must keep belongs in a declared output file, which is adopted by hash
/// and has its own, larger, reviewed size.
pub const MAX_CAPTURE: usize = frame::MAX_FRAME;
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
    /// Only a cancellation discovered after reaping the worker. Dispatch
    /// and exit are already confirmed at acknowledgement, while the lease
    /// still covers removal of the staging directory.
    fn during_staging(requested: Instant, acknowledged: Duration) -> Self {
        Self {
            cause: Cause::Cancelled,
            acknowledged,
            dispatch_stopped: acknowledged,
            worker_ended: acknowledged,
            lease_released: requested.elapsed(),
        }
    }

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

/// A reviewed external tool, confined by this program's own shim and then exec'd. The tool speaks
/// no protocol: the shim reports its confinement before exec, and the exit status comes from
/// `wait`.
#[derive(Debug)]
pub struct ToolRequest {
    /// A short name for the leaf and the staging folder ("kicad-sch-erc").
    pub name: String,
    /// [`Job::Tool`]; anything else is refused before the shim is started.
    pub job: Job,
    pub inputs: Vec<Input>,
    pub limits: Limits,
    /// Paths the tool may read **and execute** besides its inputs: its own shared libraries, its
    /// interpreter, the helper programs a reviewed invocation names. Nothing else is reachable.
    pub readable: Vec<PathBuf>,
    pub requirement: Requirement,
    /// Files the tool is expected to leave in its staging folder. Only these are adopted; every
    /// other name it leaves is listed in [`ToolReport::staged`] and goes with the folder.
    pub outputs: Vec<String>,
    /// Variables whose value is a folder **inside** the staging folder this launcher makes: the
    /// variable's name, and a plain folder name under staging. The launcher makes each folder and
    /// puts its absolute path in the job's environment, because only the launcher knows where
    /// staging is — the same substitution it already does for
    /// [`ToolJob::work`](crate::protocol::ToolJob::work), and the only one anybody does. A name
    /// that is not a plain file name is refused before anything starts.
    ///
    /// This is how a build gets a Cargo home, a target directory and a temporary directory
    /// without naming one path outside its own disposable folder.
    pub staging_env: Vec<(String, String)>,
    /// Whether this tool compiles a program into its staging folder and then runs it, which only
    /// an adapter on [`crate::tool::RUNS_WHAT_IT_WRITES`] declares (today `cargo.build`). The
    /// staging folder is then granted
    /// [`Access::ReadWriteExecute`](crate::landlock::Access::ReadWriteExecute) instead of
    /// `ReadWrite`, over that folder and nothing else, and the resulting
    /// [`Enforcement::staging`] says so. Everything else is identical: the same ceilings, the same
    /// network namespace with no interfaces, the same declared read-only paths, the same
    /// termination of descendants, and the same removal of the folder when the job ends.
    pub runs_what_it_writes: bool,
    /// Whether this tool must reach the network, which only an adapter on
    /// [`crate::tool::NEEDS_NETWORK`] declares (today `cargo.vendor`, a dependency fetch). The
    /// child then keeps this program's network namespace instead of being given one of its own
    /// with no interfaces; the user namespace is still unshared, the shim is started with
    /// [`NETWORK`] on its own argv so `ps` shows the grant, and the resulting
    /// [`Enforcement::interfaces`](crate::limits::Enforcement::interfaces) says which it was.
    /// The grant is two-sided: the shim also builds its filter with the socket exception
    /// ([`crate::seccomp::NETWORK_CALLS`] — `socket`, `connect` and `bind`, with `listen`,
    /// `accept` and `accept4` still refused), declared by the same capability, because a
    /// namespace with interfaces and a filter that kills the first socket would leave the job
    /// unable to fetch rather than confined. Everything else is identical: the same ceilings, the
    /// same staging tree, the same declared read-only paths and the same termination of
    /// descendants.
    pub needs_network: bool,
    /// The one declared output that is a **directory** rather than a file, and where this
    /// launcher moves it when the tool completes: `cargo.vendor`'s vendored registry, which is a
    /// tree of thousands of files and is never adopted by hash.
    ///
    /// The name is a plain file name in the staging folder, checked like any other output; the
    /// destination is the caller's and is this launcher's to write, because the staging folder is
    /// removed when the job ends and nothing in it outlives that. A destination that already
    /// exists is refused rather than merged into, and a move that fails makes the run
    /// [`Outcome::Failed`] instead of leaving a half-written tree reported as a completion.
    pub produces: Option<(String, PathBuf)>,
}

/// The shim's own argument list for `request`: [`TOOL_COMMAND`], and then the words of the
/// declared grants — [`EXECUTABLE_STAGING`] for a capability that compiles a program and runs it,
/// [`NETWORK`] for one that must reach the network.
///
/// Public because it is the whole of what the two grants look like from outside: a test asserts
/// that a vendor request carries `--network` and a build request does not, without starting
/// anything. [`Launcher::run_tool`] is its only other caller.
pub fn shim_arguments(request: &ToolRequest) -> Vec<OsString> {
    let mut args = vec![OsString::from(TOOL_COMMAND)];
    if request.runs_what_it_writes {
        args.push(OsString::from(EXECUTABLE_STAGING));
    }
    if request.needs_network {
        args.push(OsString::from(NETWORK));
    }
    args
}

/// What one tool run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolReport {
    pub outcome: Outcome,
    /// What the kernel held: the launcher's four holds, and the two the shim reported before it
    /// exec'd. Absent when the shim never started.
    pub enforcement: Option<Enforcement>,
    pub counters: Counters,
    pub adopted: Vec<Adopted>,
    pub ending: Option<Ending>,
    pub elapsed: Duration,
    /// The tool's own exit status, when it ran. Absent when it was ended on a signal, at a limit,
    /// by a cancellation, or when it never started.
    pub status: Option<i32>,
    /// Every name the tool left in its staging folder, declared or not, sorted: the adapter layer
    /// discards and names what it did not declare, which needs the whole listing, not the declared
    /// part of it. The two capture files are not here — the shim made them, not the tool.
    pub staged: Vec<String>,
    /// Captured streams, bounded by [`MAX_CAPTURE`] except for a declared metadata report.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Whether that capture held more bytes than were read.
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

impl ToolReport {
    /// The report in lines: the outcome and status, the trust, each limit, the counters, what was
    /// staged, how much was captured, the ending.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![match self.status {
            Some(status) => format!("{} · exit status {status}", self.outcome.words()),
            None => self.outcome.words(),
        }];
        if let Some(enforcement) = &self.enforcement {
            lines.push(format!("Tool: {}", enforcement.trust().words()));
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
        lines.push(format!(
            "Staged {} · adopted {} · captured {} bytes out{}, {} bytes err{}",
            self.staged.join(", "),
            self.adopted.len(),
            self.stdout.len(),
            if self.stdout_truncated {
                " (truncated)"
            } else {
                ""
            },
            self.stderr.len(),
            if self.stderr_truncated {
                " (truncated)"
            } else {
                ""
            }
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
    shim: Option<PathBuf>,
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
            shim: None,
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

    /// The program [`Launcher::run_tool`] starts as `<shim> bounded-tool`. Without one it is this
    /// very program, which must then answer [`TOOL_COMMAND`]
    /// ([`child::exec_tool`](crate::child::exec_tool)); a caller whose own executable is not that
    /// program — a test harness, above all — names one here. It is never the tool: the tool is
    /// named in the [`ToolJob`], and only the shim ever execs it.
    pub fn with_shim(mut self, shim: impl Into<PathBuf>) -> Launcher {
        self.shim = Some(shim.into());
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
        if matches!(request.job, Job::Fmi(_)) {
            return refuse(
                "an FMI co-simulation answers many calls: open it with Launcher::open_fmi".into(),
                counters,
            );
        }
        let (name, staging) = self.names("worker", &request.name);
        if let Err(e) = self.make_staging(&staging) {
            return refuse(format!("its staging folder: {e}"), counters);
        }
        let (leaf, applied) = self.leaf(&name, &request.limits);
        let data_limit = data_limit(&applied, &request.limits);
        let spawned = self.spawn(
            &self.program,
            &self.args,
            &request.inputs,
            data_limit,
            request.limits.wall.as_secs() + 1,
            // A worker runs a registered method and never reaches a network: there is no field on
            // a `Request` that could ask for one.
            namespaces::Plan::Offline,
        );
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
                match staging::adopt_unless(&worker.staging, &outputs, store, &|| cancel.is_cancelled()) {
                    Ok(Some(adopted)) => (completed(result), adopted),
                    Ok(None) => (Outcome::Cancelled, Vec::new()),
                    Err(why) => (Outcome::Failed(why), Vec::new()),
                }
            }
            Pending::Exited(status) => (classify(status, worker.counters(), &stderr), Vec::new()),
            Pending::Decided(outcome) => (outcome, Vec::new()),
        };
        let cancelled = late_cancellation(cancel, cause, &outcome.0);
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
            ending: Some(cancelled.map_or(Ending {
                cause,
                acknowledged,
                dispatch_stopped,
                worker_ended,
                lease_released,
            }, |(at, ack)| Ending::during_staging(at, ack))),
            elapsed: started.elapsed(),
        }
    }

    /// Runs the reviewed tool `request` names on `lease`; its declared outputs go to `store`.
    ///
    /// The steps are [`Launcher::run`]'s, with the four differences the module header lists. What
    /// this guarantees, and the tests assert:
    ///
    /// - **nothing is adopted on any non-completion.** A signal, a limit, a cancellation, a
    ///   refusal or a shim that would not confine itself all reach [`adopt_outputs`] never, and
    ///   the staging tree goes;
    /// - **only declared outputs are adopted**, by hash, through the one audited path
    ///   ([`staging::adopt_outputs`]); everything else the tool left is named in
    ///   [`ToolReport::staged`] and removed with the folder;
    /// - **the lease is dropped on every path**, early return included;
    /// - **no queued tool starts after a confirmed cancellation**, by the same pre-spawn check the
    ///   method path has;
    /// - **the tool's descendants are ended** by the same four mechanisms, and a cgroup that could
    ///   not be delegated is a missing `processes` hold, which under [`Requirement::Confined`]
    ///   means the tool does not run at all;
    /// - **the staging folder is executable only where the capability declares it**
    ///   ([`ToolRequest::runs_what_it_writes`]), over that folder alone, and the
    ///   [`Enforcement`] that comes back says which it was. Nothing else about the run changes,
    ///   and the folder is removed when the job ends like every other;
    /// - **the network is reachable only where the capability declares it**
    ///   ([`ToolRequest::needs_network`]), through this program's own interfaces and no others,
    ///   and the [`Enforcement`] says which it was. Nothing else changes for such a job either;
    /// - **one declared output may be a directory** ([`ToolRequest::produces`]), moved to the
    ///   destination the caller named before the staging folder is removed, and only when the
    ///   tool exited zero. It is never adopted by hash, and a move that fails makes the run
    ///   [`Outcome::Failed`] rather than a completion with nothing behind it.
    ///
    /// [`adopt_outputs`]: staging::adopt_outputs
    pub fn run_tool(
        &self,
        request: ToolRequest,
        lease: Lease,
        cancel: &Cancel,
        store: &mut dyn Adopt,
    ) -> ToolReport {
        self.run_tool_captured(request, lease, cancel, store, MAX_CAPTURE)
    }

    /// The adapter that adopts a complete Cargo graph may need more than one message's
    /// worth of stdout. The capture stays local and stderr always has its usual bound.
    pub(crate) fn run_tool_captured(
        &self,
        mut request: ToolRequest,
        lease: Lease,
        cancel: &Cancel,
        store: &mut dyn Adopt,
        stdout_limit: usize,
    ) -> ToolReport {
        let started = Instant::now();
        let counters = Counters {
            input_bytes: request.inputs.iter().map(Input::len).sum(),
            ..Counters::default()
        };
        let early = |outcome: Outcome, counters: Counters| ToolReport {
            outcome,
            enforcement: None,
            counters,
            adopted: Vec::new(),
            ending: None,
            elapsed: started.elapsed(),
            status: None,
            staged: Vec::new(),
            stdout: Vec::new(),
            stderr: Vec::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        let refuse = |why: String, counters: Counters| early(Outcome::Refused(why), counters);
        if !lease.covers(&request.limits) {
            return refuse("its lease does not cover its limits".into(), counters);
        }
        if request.inputs.len() > MAX_INPUTS {
            return refuse(format!("more than {MAX_INPUTS} inputs"), counters);
        }
        // No queued tool starts after a confirmed cancellation; the lease goes back with this
        // return, before anything was spawned.
        if cancel.is_cancelled() {
            return early(Outcome::Cancelled, counters);
        }
        let Job::Tool(mut job) = request.job.clone() else {
            return refuse(
                "a tool run needs Job::Tool: this launcher execs nothing else".into(),
                counters,
            );
        };
        // The one writable directory is this launcher's own staging folder: the shim is told that
        // folder, confines itself to it and makes it the tool's working directory. A caller's
        // value is replaced, because adoption and removal both happen here. Naming it costs
        // nothing on disk, so it is named before the job is checked and before anything is made.
        let (name, staging) = self.names("tool", &request.name);
        job.work = staging.clone();
        // The variables whose value is a folder inside that staging folder. The folder name is
        // the caller's, the path is this launcher's: a name that is not a plain file name cannot
        // reach the environment, so no variable can point a build outside its own tree.
        for (variable, folder) in &request.staging_env {
            if !staging::plain_name(folder) {
                return refuse(
                    format!("the staging folder {folder:?} of {variable} is not a plain file name"),
                    counters,
                );
            }
            job.env
                .push((variable.clone(), staging.join(folder).display().to_string()));
        }
        // Every word of the exec table, the filled-in environment included, before anything is
        // made on disk and before any process exists.
        if let Err(why) = job.check() {
            return refuse(why, counters);
        }
        for name in request
            .outputs
            .iter()
            .chain(request.produces.iter().map(|(name, _)| name))
        {
            if !staging::plain_name(name) {
                return refuse(
                    format!("the output {name:?} is not a plain file name"),
                    counters,
                );
            }
            if *name == job.stdout || *name == job.stderr {
                return refuse(
                    format!("the output {name:?} is also a capture file"),
                    counters,
                );
            }
        }
        // The destination of a declared directory output is this launcher's to write and the
        // caller's to choose; it is checked before anything starts, so a job that could not hand
        // its tree over never runs at all.
        if let Some((name, to)) = &request.produces {
            if !to.is_absolute() {
                return refuse(
                    format!("the destination of {name:?} is not an absolute path"),
                    counters,
                );
            }
            if to.exists() {
                return refuse(
                    format!(
                        "{} already exists; a produced directory replaces nothing and merges into \
                         nothing",
                        to.display()
                    ),
                    counters,
                );
            }
        }
        let mut shim = match self.shim.clone().map_or_else(std::env::current_exe, Ok) {
            Ok(shim) => shim,
            Err(e) => return refuse(format!("this program's own path: {e}"), counters),
        };
        let namespaces = match namespaces::Plan::tool(&mut request, &mut job, &mut shim) {
            Ok(plan) => plan,
            Err(why) => return refuse(why, counters),
        };
        if let Err(e) = self.make_staging(&staging) {
            return refuse(format!("its staging folder: {e}"), counters);
        }
        for (_, folder) in &request.staging_env {
            if let Err(e) = fs::create_dir_all(staging.join(folder)) {
                let _ = fs::remove_dir_all(&staging);
                return refuse(format!("the staging folder {folder:?}: {e}"), counters);
            }
        }
        let (leaf, applied) = self.leaf(&name, &request.limits);
        let data_limit = data_limit(&applied, &request.limits);
        // The declared grants, and the only place either is ever asked for: the shim reads its own
        // argument list and grants `Access::ReadWriteExecute` over the staging folder it is told
        // about, and this launcher's own pre-exec step keeps the network namespace for a job that
        // declares a fetch. A worker (`CHILD_COMMAND`) never gets either word, and neither does a
        // tool whose adapter does not declare it.
        let shim_args = shim_arguments(&request);
        let spawned = self.spawn(
            &shim,
            &shim_args,
            &request.inputs,
            data_limit,
            request.limits.wall.as_secs() + 1,
            namespaces,
        );
        let (child, channel) = match spawned {
            Ok(pair) => pair,
            Err(e) => {
                if let Some(leaf) = leaf {
                    let _ = leaf.remove(Duration::ZERO);
                }
                let _ = fs::remove_dir_all(&staging);
                return refuse(format!("the shim could not be started: {e}"), counters);
            }
        };
        let mut counters = counters;
        let mut worker = Worker {
            child,
            channel,
            pidfd: None,
            leaf,
            staging,
        };
        let (ran, enforcement, decided, cause, acknowledged) =
            worker.drive_tool(&request, &job, applied, data_limit, cancel, &mut counters);
        // Dispatch stops: nothing more is sent or read.
        let _ = worker.channel.shutdown(std::net::Shutdown::Both);
        let dispatch_stopped = decided.elapsed();
        let shim_stderr = worker.end();
        let worker_ended = decided.elapsed();
        // The tool has ended: nothing changes its folder from here to the removal below.
        let (stdout, stdout_truncated) = capture_up_to(&worker.staging.join(&job.stdout), stdout_limit);
        let (stderr, stderr_truncated) = capture(&worker.staging.join(&job.stderr));
        let staged = staged_names(&worker.staging, &[job.stdout.as_str(), job.stderr.as_str()]);
        let (mut outcome, status, adopted) = match ran {
            Ran::Exited(exit) => {
                let outputs = declared_outputs_unless(&worker.staging, &request.outputs, &|| cancel.is_cancelled());
                match tool_outcome(exit, worker.counters(), &shim_stderr, outputs) {
                    // Any exit the tool reached completed, and this is the one place a tool's
                    // outputs are adopted.
                    (Outcome::Completed(JobResult::Tool { status, outputs }), _) => {
                        match staging::adopt_unless(&worker.staging, &outputs, store, &|| cancel.is_cancelled()) {
                            Ok(None) => (Outcome::Cancelled, None, Vec::new()),
                            Ok(Some(adopted)) => (
                                Outcome::Completed(JobResult::Tool { status, outputs }),
                                Some(status),
                                adopted,
                            ),
                            Err(why) => (Outcome::Failed(why), Some(status), Vec::new()),
                        }
                    }
                    // A signal: a limit or a fault, and nothing is adopted from either.
                    (outcome, status) => (outcome, status, Vec::new()),
                }
            }
            Ran::Decided(outcome) => (outcome, None, Vec::new()),
        };
        // The one declared output that is a directory, handed over before the staging folder is
        // removed and only for a run the tool itself completed cleanly: a tree is not adopted by
        // hash, and a half-written one is never handed on as a completion.
        let completed_cleanly = matches!(
            outcome,
            Outcome::Completed(JobResult::Tool { status: 0, .. })
        );
        if completed_cleanly
            && let Some((name, to)) = &request.produces
            && let Err(why) = move_out(&worker.staging.join(name), to)
        {
            outcome = Outcome::Failed(why);
        }
        let cancelled = late_cancellation(cancel, cause, &outcome);
        counters.worker_memory_peak = worker.counters().memory_peak;
        worker.remove();
        drop(lease);
        let lease_released = decided.elapsed();
        if let Outcome::Failed(why) = &mut outcome
            && !shim_stderr.trim().is_empty()
        {
            why.push_str(&format!(" ({})", shim_stderr.trim()));
        }
        ToolReport {
            outcome,
            enforcement,
            counters,
            adopted,
            ending: Some(cancelled.map_or(Ending {
                cause,
                acknowledged,
                dispatch_stopped,
                worker_ended,
                lease_released,
            }, |(at, ack)| Ending::during_staging(at, ack))),
            elapsed: started.elapsed(),
            status,
            staged,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
        }
    }

    /// The name a cgroup leaf and a staging folder share, and where that folder goes. `kind`
    /// tells the two apart on disk ("worker", "tool").
    fn names(&self, kind: &str, name: &str) -> (String, PathBuf) {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            "lince-{kind}-{}-{serial}-{}",
            std::process::id(),
            name.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .take(24)
                .collect::<String>()
        );
        let staging = self.scratch.join(&name);
        (name, staging)
    }

    /// The staging folder, readable by this user alone.
    fn make_staging(&self, staging: &Path) -> io::Result<()> {
        fs::create_dir_all(&self.scratch)
            .and_then(|()| fs::DirBuilder::new().mode(0o700).create(staging))
    }

    /// The cgroup leaf with these limits, or what could not be held without one.
    fn leaf(&self, name: &str, limits: &Limits) -> (Option<Leaf>, Applied) {
        match &self.cgroups {
            Ok(base) => match Leaf::create(base, name, limits) {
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
        }
    }

    /// Starts a child of this launcher (see the module, step 3): `program args…`, its channel at
    /// [`CHANNEL_FD`] and `inputs` after it.
    ///
    /// Only the reviewed dependency fetch keeps this program's network.
    /// The batch solver additionally gets a private mount for libc temporary files.
    fn spawn(
        &self,
        program: &Path,
        args: &[OsString],
        inputs: &[Input],
        data_limit: u64,
        cpu_seconds: u64,
        namespaces: namespaces::Plan,
    ) -> io::Result<(Child, UnixStream)> {
        let (ours, theirs) = UnixStream::pair()?;
        let mut sources: Vec<OwnedFd> = Vec::with_capacity(1 + inputs.len());
        sources.push(rustix::io::fcntl_dupfd_cloexec(&theirs, HIGH_FD)?);
        for input in inputs {
            sources.push(rustix::io::fcntl_dupfd_cloexec(input.fd(), HIGH_FD)?);
        }
        drop(theirs);
        let raw: Vec<RawFd> = sources.iter().map(AsRawFd::as_raw_fd).collect();
        let nice = self.nice;
        let mut command = Command::new(program);
        command
            .args(args)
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
            command.pre_exec(move || prepare(&raw, data_limit, cpu_seconds, nice, &namespaces));
        }
        let child = command.spawn()?;
        drop(sources);
        Ok((child, ours))
    }
}

/// Between fork and exec, in the worker: descriptors placed, the rest closed at exec, its own
/// network namespace, resource limits, priority, death with the starting thread.
///
/// Namespace setup is described in [`namespaces`].
fn prepare(
    fds: &[RawFd],
    data_limit: u64,
    cpu_seconds: u64,
    nice: i32,
    namespaces: &namespaces::Plan,
) -> io::Result<()> {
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
    namespaces.enter()?;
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

/// The data-segment limit (the memory fallback) for these limits: twice the memory cap when the
/// kernel holds the real one, the cap itself when it does not, plus the program's own data.
fn data_limit(applied: &Applied, limits: &Limits) -> u64 {
    if applied.memory.is_kernel() {
        limits.memory.saturating_mul(2) + DATA_SLACK
    } else {
        limits.memory + DATA_SLACK
    }
}

/// What the kernel holds for memory and CPU: the cgroup's own, or the resource limits that stand
/// in for it, named as the weaker mechanism they are.
fn held(applied: &Applied, data_limit: u64) -> (Hold, Hold) {
    let memory = if applied.memory.is_kernel() {
        applied.memory.clone()
    } else {
        Hold::Fallback(format!(
            "data-segment limit {} MiB (no cgroup: {})",
            data_limit / MIB,
            applied.memory.words()
        ))
    };
    let cpu = if applied.cpu.is_kernel() {
        applied.cpu.clone()
    } else {
        Hold::Fallback(format!(
            "CPU time and the deadline only, not a share of cores (no cgroup: {})",
            applied.cpu.words()
        ))
    };
    (memory, cpu)
}

/// Where each input sits in the child, and how much it holds.
fn input_slots(inputs: &[Input]) -> Vec<InputSlot> {
    inputs
        .iter()
        .enumerate()
        .map(|(i, input)| InputSlot {
            fd: CHANNEL_FD + 1 + i as RawFd,
            len: input.len(),
        })
        .collect()
}

/// When a cancellation was asked for, and how long the acknowledgement took.
fn late_cancellation(cancel: &Cancel, cause: Cause, outcome: &Outcome) -> Option<(Instant, Duration)> {
    (cause != Cause::Cancelled && *outcome == Outcome::Cancelled).then(|| cancellation(cancel))
}

fn cancellation(cancel: &Cancel) -> (Instant, Duration) {
    let now = Instant::now();
    let requested = cancel.requested().unwrap_or(now);
    (requested, now.saturating_duration_since(requested))
}

/// The outcome of an exit a **tool** reached, and the status to report with it.
///
/// Public because it is the rule most likely to be got wrong, and a test proves it here without a
/// kernel, a shim or a tool: **any exit the tool reached completed, zero or not**.
/// `kicad-cli --exit-code-violations` exits non-zero exactly when it worked and found something,
/// so reading the number is the adapter layer's decision
/// ([`tool::interpret`](crate::tool::interpret)); this module only reports it. A signal is the
/// other case, and the only one: there [`classify`] says whether a limit ended the tool (memory,
/// the process count, the system-call filter, CPU time) or whether it broke.
pub fn tool_outcome(
    status: ExitStatus,
    counters: cgroup::Counters,
    stderr: &str,
    outputs: Vec<Output>,
) -> (Outcome, Option<i32>) {
    match status.code() {
        Some(status) => (
            Outcome::Completed(JobResult::Tool { status, outputs }),
            Some(status),
        ),
        None => (classify(status, counters, stderr), None),
    }
}

/// Reads one capture file back, bounded by [`MAX_CAPTURE`]: its bytes, and whether there were more
/// than were read. A capture that was never made reads as empty, not as an error — a tool that
/// says nothing is a tool that said nothing.
pub fn capture(path: &Path) -> (Vec<u8>, bool) {
    capture_up_to(path, MAX_CAPTURE)
}

fn capture_up_to(path: &Path, limit: usize) -> (Vec<u8>, bool) {
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return (Vec::new(), false);
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return (Vec::new(), false);
    };
    let mut bytes = Vec::new();
    // One byte past the cap: reading it is how the truncation is known.
    if file
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        bytes.clear();
    }
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    (bytes, truncated)
}

/// Every name in `dir` but those in `skip`, sorted. The whole listing: the adapter layer decides
/// what it did not declare, and cannot do that from the declared part alone.
fn staged_names(dir: &Path, skip: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !skip.contains(&name.as_str()))
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

/// Hands one declared **directory** output over: `from`, inside the staging folder the tool just
/// left, becomes `to`, which the caller named and this launcher writes.
///
/// A rename when the two sit on one filesystem, a copy when they do not, and nothing at all when
/// the tool left no such directory. A link inside the tree is refused rather than followed: a
/// vendored registry is files and folders, and a link out of it is not something this copies.
/// `to` was checked not to exist before the job started; it is checked again here, because the
/// job had a whole run to make one appear.
fn move_out(from: &Path, to: &Path) -> Result<(), String> {
    if !from.is_dir() {
        return Err(format!(
            "{} is not a directory the tool left",
            from.display()
        ));
    }
    if to.exists() {
        return Err(format!("{} appeared while the job ran", to.display()));
    }
    if let Some(parent) = to.parent()
        && let Err(e) = fs::create_dir_all(parent)
    {
        return Err(format!("{} could not be made: {e}", parent.display()));
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // A different filesystem: copied member by member, and a partial copy is removed rather than
    // left behind as though it were whole.
    if let Err(e) = copy_tree(from, to) {
        let _ = fs::remove_dir_all(to);
        return Err(format!(
            "{} could not be copied to {}: {e}",
            from.display(),
            to.display()
        ));
    }
    Ok(())
}

/// `from` copied into `to`, directories and regular files only.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        // `file_type` here does not follow links, so a link is seen as a link and refused.
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
        } else {
            return Err(io::Error::other(format!(
                "{} is neither a file nor a directory",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

/// The declared outputs the tool actually left, hashed here.
///
/// A foreign program reports no hashes, so the launcher hashes each file itself; the adoption that
/// follows re-opens it `O_NOFOLLOW`, checks its name is plain, hashes it again and only then hands
/// it over, which keeps that one audited path the only way anything reaches a store. The tool has
/// ended before this runs, so nothing changes the files meanwhile.
///
/// A declared name the tool did not leave, or left as something other than a regular file, is
/// simply absent. Whether that is a failure is the adapter layer's decision, not this one's.
#[cfg(test)]
fn declared_outputs(staging: &Path, names: &[String]) -> Vec<Output> {
    declared_outputs_unless(staging, names, &|| false)
}

fn declared_outputs_unless(staging: &Path, names: &[String], cancelled: &dyn Fn() -> bool) -> Vec<Output> {
    let mut outputs = Vec::with_capacity(names.len());
    for name in names {
        if cancelled() {
            break;
        }
        let path = staging.join(name);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        let hash = match staging::hash_unless(file, cancelled) {
            Ok(Some(hash)) => hash,
            Ok(None) => break,
            Err(_) => continue,
        };
        outputs.push(Output {
            name: name.clone(),
            hash: *hash.as_bytes(),
            len: meta.len(),
        });
    }
    outputs
}

/// Where a run stood when the waiting ended.
enum Pending {
    Answered(JobResult),
    Exited(ExitStatus),
    Decided(Outcome),
}

/// Where a tool run stood when the waiting ended. A tool answers nothing, so there is no third
/// case: either it reached an exit of its own, or this launcher decided for it.
enum Ran {
    Exited(ExitStatus),
    Decided(Outcome),
}

/// What waiting for a tool's exit woke for.
enum Ended {
    Exited(ExitStatus),
    /// The shim said the tool did not start.
    Shim(String),
    /// It is gone, with no status to read.
    Gone,
    Cancelled,
    Deadline,
    ProcessLimit,
    Broken(String),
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
type Drove = (Ran, Option<Enforcement>, Instant, Cause, Duration);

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
        let (applied, network) = self.start(applied);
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
        let confinement = ToWorker::Confine(Confinement {
            staging: self.staging.clone(),
            readable: request.readable.clone(),
            inputs: input_slots(&request.inputs),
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
        let (memory, cpu) = held(&applied, data_limit);
        let enforcement = Enforcement {
            memory,
            cpu,
            processes: applied.processes,
            files: report.files,
            system_calls: report.system_calls,
            network,
            // A registered method runs inside the worker and starts no program: its staging
            // folder is writable and never executable, and there is no word that would change
            // that on this path.
            staging: Staging::NoExecute,
            // Nor is there one that would give it an interface: a worker is always given a
            // network namespace of its own, and `Request` has no field that could ask otherwise.
            interfaces: Interfaces::None,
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
        let (requested, acknowledged) = cancellation(cancel);
        (
            Pending::Decided(Outcome::Cancelled),
            enforcement,
            requested,
            Cause::Cancelled,
            acknowledged,
        )
    }

    /// Step 4's first half, for either kind of child: a pidfd on it, a read timeout on the
    /// channel, and the child moved into its leaf **before it is told anything**, so nothing it
    /// does runs outside its limits. Returns what the leaf holds and whether the child has a
    /// network namespace of its own.
    fn start(&mut self, applied: Applied) -> (Applied, Hold) {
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
        (applied, own_network(pid))
    }

    /// Steps 4 and 5 for a tool: the leaf, the confinement, the exec, the exit.
    ///
    /// **The requirement is decided twice, and the tool runs only if both agree.** Before any
    /// frame is written, over the four holds this launcher owns — memory, CPU, the process count,
    /// the network namespace — all of which are known the moment the shim exists; and in the shim,
    /// which will not exec at all without Landlock and the system-call filter, whatever the caller
    /// would have settled for. The check after the report is therefore the same rule stated once
    /// more over the complete [`Enforcement`], and cannot fire with a tool already running.
    ///
    /// **Both frames go out before the wait**, because the shim has to have the program's path in
    /// its rule set to be allowed to run it; see [`child::exec_tool`](crate::child::exec_tool).
    fn drive_tool(
        &mut self,
        request: &ToolRequest,
        job: &ToolJob,
        applied: Applied,
        data_limit: u64,
        cancel: &Cancel,
        counters: &mut Counters,
    ) -> Drove {
        let (applied, network) = self.start(applied);
        // For a declared fetch the namespace was deliberately not made, so the hold says that
        // instead of `own_network`'s guess that the kernel refused one. It stays a `Missing`
        // hold, honestly: what keeps it from refusing the job is the declared grant beside it
        // ([`Interfaces::Declared`]), which `Enforcement::missing` does not count.
        let network = if request.needs_network {
            Hold::Missing(
                "no network namespace was made for it: this capability declares a dependency \
                 fetch"
                    .into(),
            )
        } else {
            network
        };
        let fault = |why: String| {
            (
                Ran::Decided(Outcome::Failed(why)),
                None,
                Instant::now(),
                Cause::Fault,
                Duration::ZERO,
            )
        };
        let (memory, cpu) = held(&applied, data_limit);
        let refused = |enforcement: Enforcement| {
            (
                Ran::Decided(Outcome::Refused(format!(
                    "confinement is required and these limits are not held: {}",
                    enforcement.missing().join(", ")
                ))),
                Some(enforcement),
                Instant::now(),
                Cause::Fault,
                Duration::ZERO,
            )
        };
        let unasked =
            || Hold::Missing("the tool was never started, so nothing confined it".into());
        let launcher_holds = Enforcement {
            memory,
            cpu,
            processes: applied.processes,
            files: unasked(),
            system_calls: unasked(),
            network,
            // Nothing has been confined yet, so nothing was executable yet either. The declared
            // grant is recorded below, once the shim says it applied its rule set.
            staging: Staging::NoExecute,
            // This one is known the moment the shim exists: the namespace was decided between
            // fork and exec, so it is recorded here and carried into the report below. It is why
            // a declared fetch is not refused by the check that follows — `missing` does not
            // count a grant.
            interfaces: if request.needs_network {
                Interfaces::Declared {
                    declared_by: request.name.clone(),
                }
            } else {
                Interfaces::None
            },
        };
        if request.requirement == Requirement::Confined
            && launcher_holds
                .missing()
                .iter()
                .any(|name| *name != "files" && *name != "system calls")
        {
            return refused(launcher_holds);
        }
        let confinement = ToWorker::Confine(Confinement {
            // The same staging directory as seen by the shim after its private mounts.
            staging: job.work.clone(),
            readable: request.readable.clone(),
            inputs: input_slots(&request.inputs),
        });
        match frame::write(&self.channel, &confinement) {
            Ok(n) => counters.channel_out += n,
            Err(e) => return fault(format!("the shim did not take its confinement: {e}")),
        }
        match frame::write(&self.channel, &ToWorker::Run(Job::Tool(job.clone()))) {
            Ok(n) => counters.channel_out += n,
            Err(e) => return fault(format!("the tool job was not sent: {e}")),
        }
        if let Some(tx) = &cancel.dispatch {
            let _ = tx.try_send(Instant::now());
        }
        let report = match self.wait(Instant::now() + START_WAIT, cancel, counters) {
            Wake::Frame(FromWorker::Ready(report)) => report,
            // The one frame a shim sends after its report: the tool did not start.
            Wake::Frame(FromWorker::Done(JobResult::Failed(why))) => return fault(why),
            Wake::Frame(FromWorker::Done(result)) => {
                return fault(format!("the shim answered a job: {}", result.words()));
            }
            Wake::Cancelled => {
                let (requested, acknowledged) = cancellation(cancel);
                return (
                    Ran::Decided(Outcome::Cancelled),
                    None,
                    requested,
                    Cause::Cancelled,
                    acknowledged,
                );
            }
            Wake::Exited => return fault("the shim ended before it was confined".into()),
            Wake::Deadline => return fault("the shim did not confine itself in time".into()),
            Wake::ProcessLimit => {
                return fault("the shim hit its process limit while starting".into());
            }
            Wake::Broken(why) => return fault(why),
        };
        let enforcement = Enforcement {
            files: report.files,
            system_calls: report.system_calls,
            // What the staging tree actually was, and the capability that asked for it. The shim
            // applies one rule set or refuses to exec at all, so a held `files` hold with this
            // request is exactly the grant the shim was started with — and a shim that could not
            // confine itself never ran the tool, whatever this says.
            staging: if request.runs_what_it_writes {
                Staging::Executable {
                    declared_by: request.name.clone(),
                }
            } else {
                Staging::NoExecute
            },
            ..launcher_holds
        };
        if request.requirement == Requirement::Confined && !enforcement.missing().is_empty() {
            return refused(enforcement);
        }
        let ended = self.wait_for_exit(Instant::now() + request.limits.wall, cancel, counters);
        let now = Instant::now();
        let decided = |ran: Ran, cause: Cause| {
            (ran, Some(enforcement.clone()), now, cause, Duration::ZERO)
        };
        match ended {
            // Any exit the tool reached is the tool finishing, whatever the number says.
            Ended::Exited(status) => decided(Ran::Exited(status), Cause::Finished),
            Ended::Shim(why) => decided(Ran::Decided(Outcome::Failed(why)), Cause::Fault),
            Ended::Gone => decided(
                Ran::Decided(Outcome::Failed(
                    "the tool went away with no exit status to read".into(),
                )),
                Cause::Fault,
            ),
            Ended::Cancelled => {
                let (requested, acknowledged) = cancellation(cancel);
                (
                    Ran::Decided(Outcome::Cancelled),
                    Some(enforcement.clone()),
                    requested,
                    Cause::Cancelled,
                    acknowledged,
                )
            }
            Ended::Deadline => decided(
                Ran::Decided(Outcome::Stopped(Limit::Time)),
                Cause::Deadline,
            ),
            Ended::ProcessLimit => decided(
                Ran::Decided(Outcome::Stopped(Limit::Processes)),
                Cause::Limit,
            ),
            Ended::Broken(why) => decided(Ran::Decided(Outcome::Failed(why)), Cause::Fault),
        }
    }

    /// Waits for the tool's exit, a frame from the shim, a cancellation, the deadline or the
    /// process limit.
    ///
    /// **The channel's end of file is not the end of the run here.** The shim marks the channel
    /// close-on-exec, so it closes the moment the tool starts: end of file means the exec
    /// happened, and the channel is simply dropped from the wait. Only the pidfd — or `wait`,
    /// where no pidfd could be opened — says the process is gone. That is the one place this path
    /// cannot share [`Worker::wait`], which must treat the same end of file as a worker that
    /// stopped answering.
    fn wait_for_exit(
        &mut self,
        deadline: Instant,
        cancel: &Cancel,
        counters: &mut Counters,
    ) -> Ended {
        let mut open = true;
        loop {
            if cancel.is_cancelled() {
                return Ended::Cancelled;
            }
            if self.counters().process_limit_hits > 0 {
                return Ended::ProcessLimit;
            }
            if self.pidfd.is_none()
                && let Ok(Some(status)) = self.child.try_wait()
            {
                return Ended::Exited(status);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ended::Deadline;
            }
            let tick = (deadline - now).min(TICK);
            let timeout = Timespec {
                tv_sec: tick.as_secs() as _,
                tv_nsec: tick.subsec_nanos() as _,
            };
            let (readable, exited) = {
                let mut fds = Vec::with_capacity(3);
                fds.push(PollFd::new(&cancel.wait, PollFlags::IN));
                let channel_at = open.then(|| {
                    fds.push(PollFd::new(&self.channel, PollFlags::IN));
                    fds.len() - 1
                });
                let pidfd_at = self.pidfd.as_ref().map(|pidfd| {
                    fds.push(PollFd::new(pidfd, PollFlags::IN));
                    fds.len() - 1
                });
                match rustix::event::poll(&mut fds, Some(&timeout)) {
                    Ok(_) => {}
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(e) => return Ended::Broken(format!("waiting for the tool: {e}")),
                }
                let ready = PollFlags::IN | PollFlags::HUP | PollFlags::ERR;
                (
                    channel_at.is_some_and(|at| fds[at].revents().intersects(ready)),
                    pidfd_at.is_some_and(|at| fds[at].revents().intersects(ready)),
                )
            };
            if readable {
                let read: io::Result<(FromWorker, u64)> = frame::read(&self.channel);
                match read {
                    Ok((FromWorker::Done(JobResult::Failed(why)), n)) => {
                        counters.channel_in += n;
                        return Ended::Shim(why);
                    }
                    Ok((message, n)) => {
                        counters.channel_in += n;
                        return Ended::Broken(format!(
                            "the shim sent {message:?} after its report"
                        ));
                    }
                    // The shim's channel closed: the tool has replaced it and speaks no protocol.
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => open = false,
                    Err(e) => return Ended::Broken(format!("the shim's frame: {e}")),
                }
            }
            if exited {
                return match self.reap(Duration::from_millis(100)) {
                    Some(status) => Ended::Exited(status),
                    None => Ended::Gone,
                };
            }
        }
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
    fn a_tool_folder_lists_all_it_left_and_only_declared_names_are_hashed() {
        let dir = tempfile::tempdir().expect("dir");
        let work = dir.path();
        fs::write(work.join("report.rpt"), b"violations: 0\n").expect("written");
        fs::write(work.join("scratch.tmp"), b"junk").expect("written");
        fs::write(work.join("out"), b"said\n").expect("written");
        fs::write(work.join("err"), b"").expect("written");
        // The whole listing, minus the shim's own captures: the adapter layer discards and names
        // what it did not declare, which it cannot do from the declared part alone.
        assert_eq!(
            staged_names(work, &["out", "err"]),
            ["report.rpt", "scratch.tmp"]
        );
        let declared = declared_outputs(
            work,
            &["report.rpt".to_string(), "absent.rpt".to_string()],
        );
        assert_eq!(declared.len(), 1, "a name the tool did not leave is absent");
        assert_eq!(declared[0].name, "report.rpt");
        assert_eq!(declared[0].len, 14);
        assert_eq!(
            declared[0].hash,
            *blake3::hash(b"violations: 0\n").as_bytes()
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
