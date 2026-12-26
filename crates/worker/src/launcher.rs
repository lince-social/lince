#[cfg(not(target_os = "linux"))]
pub use crate::unsupported::{CallError, Closed, Launcher, Session};
#[cfg(not(target_os = "linux"))]
use crate::{
    child::{EXECUTABLE_STAGING, NETWORK, TOOL_COMMAND},
    limits::{Enforcement, Limits, MIB, Requirement},
    protocol::{Job, JobResult},
    staging::Adopted,
};
use std::ffi::OsString;
use std::fs;
#[cfg(target_os = "linux")]
use std::io::{self, Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
#[cfg(target_os = "linux")]
use std::os::unix::fs::DirBuilderExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
#[cfg(target_os = "linux")]
use std::os::unix::process::{CommandExt, ExitStatusExt};
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
#[cfg(not(target_os = "linux"))]
use std::{
    io,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, Timespec};
#[cfg(target_os = "linux")]
use rustix::process::{Pid, PidfdFlags, Signal};

#[cfg(target_os = "linux")]
use crate::admission::Lease;
#[cfg(target_os = "linux")]
use crate::cgroup::{self, Applied, Leaf};
#[cfg(target_os = "linux")]
use crate::child::{CHANNEL_FD, CHILD_COMMAND, EXECUTABLE_STAGING, NETWORK, TOOL_COMMAND};
use crate::frame;
#[cfg(target_os = "linux")]
use crate::guest::GuestOutcome;
#[cfg(target_os = "linux")]
use crate::limits::{Enforcement, Hold, Interfaces, Limits, MIB, Requirement, Staging};
#[cfg(target_os = "linux")]
use crate::protocol::{
    Confinement, FromWorker, InputSlot, Job, JobResult, Output, Probe, ToWorker, ToolJob,
};
use crate::sealed::SealedBlob;
#[cfg(target_os = "linux")]
use crate::staging::{self, Adopt, Adopted};

#[cfg(target_os = "linux")]
mod namespaces;
#[cfg(target_os = "linux")]
mod session;
#[cfg(target_os = "linux")]
pub use session::{CallError, Closed, Session};

pub const CANCELLATION_BUDGET: Duration = Duration::from_millis(250);

#[cfg(target_os = "linux")]
const START_WAIT: Duration = Duration::from_secs(10);
#[cfg(target_os = "linux")]
const TICK: Duration = Duration::from_millis(20);
pub const MAX_INPUTS: usize = 32;
pub const MAX_CAPTURE: usize = frame::MAX_FRAME;
#[cfg(target_os = "linux")]
const HIGH_FD: RawFd = 100;
#[cfg(target_os = "linux")]
const CLOSE_RANGE_CLOEXEC: libc::c_long = 4;
#[cfg(target_os = "linux")]
const DATA_SLACK: u64 = 128 * MIB;

#[cfg(target_os = "linux")]
static SERIAL: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub enum Input {
    Sealed(SealedBlob),
    File { file: fs::File, len: u64 },
}

impl Input {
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

    #[cfg(target_os = "linux")]
    fn fd(&self) -> BorrowedFd<'_> {
        match self {
            Input::Sealed(blob) => blob.as_fd(),
            Input::File { file, .. } => file.as_fd(),
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub name: String,
    pub job: Job,
    pub inputs: Vec<Input>,
    pub limits: Limits,
    pub readable: Vec<PathBuf>,
    pub requirement: Requirement,
}

#[derive(Debug)]
pub struct Cancel {
    asked: AtomicBool,
    at: Mutex<Option<Instant>>,
    #[cfg(target_os = "linux")]
    wake: UnixStream,
    #[cfg(target_os = "linux")]
    wait: UnixStream,
    dispatch: Option<std::sync::mpsc::SyncSender<Instant>>,
}

impl Cancel {
    pub fn new() -> io::Result<Cancel> {
        #[cfg(target_os = "linux")]
        let (wake, wait) = UnixStream::pair()?;
        #[cfg(target_os = "linux")]
        wake.set_nonblocking(true)?;
        Ok(Cancel {
            asked: AtomicBool::new(false),
            at: Mutex::new(None),
            #[cfg(target_os = "linux")]
            wake,
            #[cfg(target_os = "linux")]
            wait,
            dispatch: None,
        })
    }

    pub fn observing_dispatch() -> io::Result<(Self, std::sync::mpsc::Receiver<Instant>)> {
        let mut token = Self::new()?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        token.dispatch = Some(tx);
        Ok((token, rx))
    }

    pub fn cancel(&self) {
        {
            let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
            if at.is_none() {
                *at = Some(Instant::now());
            }
        }
        self.asked.store(true, Ordering::Release);
        #[cfg(target_os = "linux")]
        let _ = (&self.wake).write_all(&[1]);
    }

    pub fn is_cancelled(&self) -> bool {
        self.asked.load(Ordering::Acquire)
    }

    #[cfg(target_os = "linux")]
    fn requested(&self) -> Option<Instant> {
        *self.at.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    Memory,
    Processes,
    Time,
    SystemCall,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed(JobResult),
    Stopped(Limit),
    Cancelled,
    Failed(String),
    Refused(String),
}

impl Outcome {
    pub fn words(&self) -> String {
        match self {
            Outcome::Completed(JobResult::Failed(why)) => format!("failed: {why}"),
            Outcome::Completed(result) => format!("completed: {}", result.words()),
            Outcome::Stopped(limit) => format!("stopped at its {}", limit.words()),
            Outcome::Cancelled => "cancelled".into(),
            Outcome::Failed(why) => format!("failed: {why}"),
            Outcome::Refused(why) => format!("refused: {why}"),
        }
    }

    pub fn is_failure(&self) -> bool {
        !matches!(self, Outcome::Completed(_))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub input_bytes: u64,
    pub channel_out: u64,
    pub channel_in: u64,
    pub worker_memory_peak: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Finished,
    Cancelled,
    Limit,
    Deadline,
    Fault,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ending {
    pub cause: Cause,
    pub acknowledged: Duration,
    pub dispatch_stopped: Duration,
    pub worker_ended: Duration,
    pub lease_released: Duration,
}

impl Ending {
    #[cfg(target_os = "linux")]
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

    pub fn within_budget(&self) -> bool {
        self.lease_released <= CANCELLATION_BUDGET
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub outcome: Outcome,
    pub enforcement: Option<Enforcement>,
    pub counters: Counters,
    pub adopted: Vec<Adopted>,
    pub ending: Option<Ending>,
    pub elapsed: Duration,
}

impl Report {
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

#[derive(Debug)]
pub struct ToolRequest {
    pub name: String,
    pub job: Job,
    pub inputs: Vec<Input>,
    pub limits: Limits,
    pub readable: Vec<PathBuf>,
    pub requirement: Requirement,
    pub outputs: Vec<String>,
    pub staging_env: Vec<(String, String)>,
    pub runs_what_it_writes: bool,
    pub needs_network: bool,
    pub produces: Option<(String, PathBuf)>,
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolReport {
    pub outcome: Outcome,
    pub enforcement: Option<Enforcement>,
    pub counters: Counters,
    pub adopted: Vec<Adopted>,
    pub ending: Option<Ending>,
    pub elapsed: Duration,
    pub status: Option<i32>,
    pub staged: Vec<String>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

impl ToolReport {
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

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct Launcher {
    program: PathBuf,
    args: Vec<OsString>,
    scratch: PathBuf,
    cgroups: Result<cgroup::Base, String>,
    nice: i32,
    shim: Option<PathBuf>,
}

#[cfg(target_os = "linux")]
impl Launcher {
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

    pub fn this_program(scratch: impl Into<PathBuf>) -> io::Result<Launcher> {
        Ok(Launcher::new(
            std::env::current_exe()?,
            vec![CHILD_COMMAND.into()],
            scratch,
        ))
    }

    pub fn with_cgroups(mut self, cgroups: Result<cgroup::Base, String>) -> Launcher {
        self.cgroups = cgroups;
        self
    }

    pub fn with_nice(mut self, nice: i32) -> Launcher {
        self.nice = nice;
        self
    }

    pub fn with_shim(mut self, shim: impl Into<PathBuf>) -> Launcher {
        self.shim = Some(shim.into());
        self
    }

    pub fn cgroups(&self) -> Result<&cgroup::Base, &str> {
        self.cgroups.as_ref().map_err(String::as_str)
    }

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

    pub fn run_tool(
        &self,
        request: ToolRequest,
        lease: Lease,
        cancel: &Cancel,
        store: &mut dyn Adopt,
    ) -> ToolReport {
        self.run_tool_captured(request, lease, cancel, store, MAX_CAPTURE)
    }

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
        if cancel.is_cancelled() {
            return early(Outcome::Cancelled, counters);
        }
        let Job::Tool(mut job) = request.job.clone() else {
            return refuse(
                "a tool run needs Job::Tool: this launcher execs nothing else".into(),
                counters,
            );
        };
        let (name, staging) = self.names("tool", &request.name);
        job.work = staging.clone();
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
        let _ = worker.channel.shutdown(std::net::Shutdown::Both);
        let dispatch_stopped = decided.elapsed();
        let shim_stderr = worker.end();
        let worker_ended = decided.elapsed();
        let (stdout, stdout_truncated) = capture_up_to(&worker.staging.join(&job.stdout), stdout_limit);
        let (stderr, stderr_truncated) = capture(&worker.staging.join(&job.stderr));
        let staged = staged_names(&worker.staging, &[job.stdout.as_str(), job.stderr.as_str()]);
        let (mut outcome, status, adopted) = match ran {
            Ran::Exited(exit) => {
                let outputs = declared_outputs_unless(&worker.staging, &request.outputs, &|| cancel.is_cancelled());
                match tool_outcome(exit, worker.counters(), &shim_stderr, outputs) {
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
                    (outcome, status) => (outcome, status, Vec::new()),
                }
            }
            Ran::Decided(outcome) => (outcome, None, Vec::new()),
        };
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
        let cause = match (&outcome, cause) {
            (Outcome::Stopped(_), Cause::Finished) => Cause::Limit,
            _ => cause,
        };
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

    fn make_staging(&self, staging: &Path) -> io::Result<()> {
        fs::create_dir_all(&self.scratch)
            .and_then(|()| fs::DirBuilder::new().mode(0o700).create(staging))
    }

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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn data_limit(applied: &Applied, limits: &Limits) -> u64 {
    if applied.memory.is_kernel() {
        limits.memory.saturating_mul(2) + DATA_SLACK
    } else {
        limits.memory + DATA_SLACK
    }
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn late_cancellation(cancel: &Cancel, cause: Cause, outcome: &Outcome) -> Option<(Instant, Duration)> {
    (cause != Cause::Cancelled && *outcome == Outcome::Cancelled).then(|| cancellation(cancel))
}

#[cfg(target_os = "linux")]
fn cancellation(cancel: &Cancel) -> (Instant, Duration) {
    let now = Instant::now();
    let requested = cancel.requested().unwrap_or(now);
    (requested, now.saturating_duration_since(requested))
}

#[cfg(target_os = "linux")]
pub fn tool_outcome(
    status: ExitStatus,
    counters: cgroup::Counters,
    stderr: &str,
    outputs: Vec<Output>,
) -> (Outcome, Option<i32>) {
    match status.code() {
        Some(status) if counters.process_limit_hits == 0 && counters.oom_kills == 0 => (
            Outcome::Completed(JobResult::Tool { status, outputs }),
            Some(status),
        ),
        _ => (classify(status, counters, stderr), None),
    }
}

#[cfg(target_os = "linux")]
pub fn capture(path: &Path) -> (Vec<u8>, bool) {
    capture_up_to(path, MAX_CAPTURE)
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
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

#[cfg(test)]
#[cfg(target_os = "linux")]
fn declared_outputs(staging: &Path, names: &[String]) -> Vec<Output> {
    declared_outputs_unless(staging, names, &|| false)
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
enum Pending {
    Answered(JobResult),
    Exited(ExitStatus),
    Decided(Outcome),
}

#[cfg(target_os = "linux")]
enum Ran {
    Exited(ExitStatus),
    Decided(Outcome),
}

#[cfg(target_os = "linux")]
enum Ended {
    Exited(ExitStatus),
    Shim(String),
    Gone,
    Cancelled,
    Deadline,
    ProcessLimit,
    Broken(String),
}

#[cfg(target_os = "linux")]
enum Wake {
    Frame(FromWorker),
    Exited,
    Cancelled,
    Deadline,
    ProcessLimit,
    Broken(String),
}

#[cfg(target_os = "linux")]
struct Worker {
    child: Child,
    channel: UnixStream,
    pidfd: Option<OwnedFd>,
    leaf: Option<Leaf>,
    staging: PathBuf,
}

#[cfg(target_os = "linux")]
type Driven = (Pending, Option<Enforcement>, Instant, Cause, Duration);
#[cfg(target_os = "linux")]
type Drove = (Ran, Option<Enforcement>, Instant, Cause, Duration);

#[cfg(target_os = "linux")]
impl Worker {
    fn counters(&self) -> cgroup::Counters {
        self.leaf.as_ref().map(Leaf::counters).unwrap_or_default()
    }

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
            staging: Staging::NoExecute,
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
            staging: Staging::NoExecute,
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

    fn remove(&mut self) {
        if let Some(leaf) = self.leaf.take() {
            let _ = leaf.remove(Duration::from_millis(100));
        }
        let _ = fs::remove_dir_all(&self.staging);
    }
}

#[cfg(target_os = "linux")]
impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        self.remove();
    }
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn staging_outputs(result: &JobResult) -> Option<&[crate::protocol::Output]> {
    match result {
        JobResult::Digest { outputs, .. } | JobResult::Method { outputs, .. } => Some(outputs),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn completed(result: JobResult) -> Outcome {
    match result {
        JobResult::Guest(GuestOutcome::FuelExhausted { fuel_used, .. }) => {
            Outcome::Stopped(Limit::Fuel { used: fuel_used })
        }
        other => Outcome::Completed(other),
    }
}

#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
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
