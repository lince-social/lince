//! An interactive session with one confined worker: the FMI 3 host ([`crate::fmi`]).
//!
//! [`Launcher::open_fmi`] takes the first four of [`Launcher::run`]'s six steps unchanged — the
//! lease and input checks, the staging folder and cgroup leaf, the start with its own network
//! namespace and resource limits, the leaf joined before anything is said and the confinement
//! report — and then, instead of one job and one answer, sends [`Job::Fmi`] and keeps the worker:
//! every [`Session::call`] is one frame out and one [`Answer`] back, under the same deadline, the
//! same process limit and the same cancellation as a run. [`Session::close`] is step 6.
//!
//! **A lost worker is an error, never a reached point.** A crash, a limit, the deadline, a
//! cancellation or a broken channel during a call ends the worker at once and answers
//! [`CallError::Lost`] with why, now and for every later call. Nothing a caller holds can turn
//! that into a step that happened.

use std::io;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};

use super::{
    Cancel, Cause, Counters, Ending, Input, Launcher, MAX_INPUTS, Request, START_WAIT, TICK, Wake,
    Worker, cancellation, classify, data_limit, held, input_slots,
};
use crate::admission::Lease;
use crate::fmi::{Answer, Call, Opened, Reply};
use crate::frame;
use crate::limits::{Enforcement, Interfaces, Requirement, Staging};
use crate::protocol::{Confinement, FromWorker, Job, ToWorker};

/// The capability an FMI session's staging grant is recorded under: the host maps the model's
/// library, unpacked into its own staging folder, as code.
pub const FMI_CAPABILITY: &str = "fmi.cosimulate";

/// Why one call did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The host or the model refused this call. The session goes on; a model that answered
    /// `fmi3Error` or `fmi3Fatal` refuses every later call by itself.
    Refused(String),
    /// The worker is gone — it crashed, hit a limit, passed its deadline, was cancelled or broke
    /// the protocol. Nothing was reached, and every later call answers the same.
    Lost(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Refused(why) => write!(f, "refused: {why}"),
            CallError::Lost(why) => write!(f, "the FMU worker was lost: {why}"),
        }
    }
}

/// What a session left behind once it ended (or could not open).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    /// What the kernel held (absent when the worker never confined itself).
    pub enforcement: Option<Enforcement>,
    pub counters: Counters,
    pub ending: Option<Ending>,
    /// Why it ended, when it did not end with a clean `fmi3Terminate`.
    pub failure: Option<String>,
    /// What the model logged over the whole session, bounded.
    pub log: Vec<String>,
    pub elapsed: Duration,
}

/// Log lines a session keeps.
const MAX_SESSION_LOG: usize = 1024;

/// One open FMI session: a confined worker holding one instantiated model.
#[derive(Debug)]
pub struct Session {
    worker: Worker,
    lease: Lease,
    enforcement: Enforcement,
    counters: Counters,
    opened: Opened,
    started: Instant,
    deadline: Instant,
    log: Vec<String>,
    lost: Option<String>,
    terminated: bool,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("pid", &self.child.id())
            .field("staging", &self.staging)
            .finish_non_exhaustive()
    }
}

/// What waiting for an answer woke for.
enum Heard {
    Answer(Answer),
    Exited,
    Cancelled,
    Deadline,
    ProcessLimit,
    Broken(String),
}

impl Launcher {
    /// Opens an FMI session for `request`, whose job must be [`Job::Fmi`], on `lease`. The whole
    /// session must fit in `request.limits.wall`; every call waits at most until then.
    ///
    /// Refused before anything starts, as [`Launcher::run`] refuses: a lease that does not cover
    /// the limits, more than [`MAX_INPUTS`] inputs, an archive that is not one of them, a
    /// cancellation already asked for. Then, with the worker started: a missing hold under
    /// [`Requirement::Confined`], and — whatever the requirement — files or system calls not held,
    /// because a model's library is foreign code with no degraded mode (the host refuses it too).
    /// A model that cannot be unpacked, loaded or instantiated answers why, and the worker ends.
    pub fn open_fmi(
        &self,
        request: Request,
        lease: Lease,
        cancel: &Cancel,
    ) -> Result<Session, Closed> {
        let started = Instant::now();
        let mut counters = Counters {
            input_bytes: request.inputs.iter().map(Input::len).sum(),
            ..Counters::default()
        };
        let refused = |why: String, counters: Counters| Closed {
            enforcement: None,
            counters,
            ending: None,
            failure: Some(why),
            log: Vec::new(),
            elapsed: started.elapsed(),
        };
        let Job::Fmi(open) = &request.job else {
            return Err(refused(
                "an FMI session runs Job::Fmi and nothing else".into(),
                counters,
            ));
        };
        if open.archive as usize >= request.inputs.len() {
            return Err(refused(
                format!("the archive is input {}, which it was not given", open.archive),
                counters,
            ));
        }
        if !lease.covers(&request.limits) {
            return Err(refused(
                "its lease does not cover its limits".into(),
                counters,
            ));
        }
        if request.inputs.len() > MAX_INPUTS {
            return Err(refused(format!("more than {MAX_INPUTS} inputs"), counters));
        }
        if cancel.is_cancelled() {
            return Err(refused("cancelled before it started".into(), counters));
        }
        let (name, staging) = self.names("fmi", &request.name);
        if let Err(e) = self.make_staging(&staging) {
            return Err(refused(format!("its staging folder: {e}"), counters));
        }
        let (leaf, applied) = self.leaf(&name, &request.limits);
        let data_limit = data_limit(&applied, &request.limits);
        let spawned = self.spawn(
            &self.program,
            &self.args,
            &request.inputs,
            data_limit,
            request.limits.wall.as_secs() + 1,
            // A model reaches no network: nothing on a request could ask for one.
            false,
        );
        let (child, channel) = match spawned {
            Ok(pair) => pair,
            Err(e) => {
                if let Some(leaf) = leaf {
                    let _ = leaf.remove(Duration::ZERO);
                }
                let _ = std::fs::remove_dir_all(&staging);
                return Err(refused(
                    format!("the worker could not be started: {e}"),
                    counters,
                ));
            }
        };
        let mut worker = Worker {
            child,
            channel,
            pidfd: None,
            leaf,
            staging,
        };
        let (applied, network) = worker.start(applied);
        let fault = |worker: Worker, lease: Lease, why: String, counters: Counters, enforcement| {
            finish(
                worker,
                Some(lease),
                Instant::now(),
                Cause::Fault,
                Duration::ZERO,
                counters,
                enforcement,
                Some(why),
                Vec::new(),
                started,
            )
        };
        let confinement = ToWorker::Confine(Confinement {
            staging: worker.staging.clone(),
            readable: request.readable.clone(),
            inputs: input_slots(&request.inputs),
        });
        match frame::write(&worker.channel, &confinement) {
            Ok(n) => counters.channel_out += n,
            Err(e) => {
                return Err(fault(
                    worker,
                    lease,
                    format!("the worker did not take its confinement: {e}"),
                    counters,
                    None,
                ));
            }
        }
        let report = match worker.wait(Instant::now() + START_WAIT, cancel, &mut counters) {
            Wake::Frame(FromWorker::Ready(report)) => report,
            Wake::Cancelled => {
                let (requested, acknowledged) = cancellation(cancel);
                return Err(finish(
                    worker,
                    Some(lease),
                    requested,
                    Cause::Cancelled,
                    acknowledged,
                    counters,
                    None,
                    Some("cancelled while the worker confined itself".into()),
                    Vec::new(),
                    started,
                ));
            }
            wake => {
                return Err(fault(
                    worker,
                    lease,
                    format!("the worker did not confine itself: {}", woke(&wake)),
                    counters,
                    None,
                ));
            }
        };
        let (memory, cpu) = held(&applied, data_limit);
        let enforcement = Enforcement {
            memory,
            cpu,
            processes: applied.processes,
            files: report.files,
            system_calls: report.system_calls,
            network,
            // The host maps the model's library, which it unpacked into this folder, as code: the
            // folder is recorded as executable for this one capability. Nothing is exec'd from it,
            // and it is made fresh for the session and removed when it ends.
            staging: Staging::Executable {
                declared_by: FMI_CAPABILITY.to_string(),
            },
            interfaces: Interfaces::None,
        };
        let missing = enforcement.missing();
        let foreign = !enforcement.files.is_held() || !enforcement.system_calls.is_held();
        if foreign || (request.requirement == Requirement::Confined && !missing.is_empty()) {
            return Err(fault(
                worker,
                lease,
                format!(
                    "an FMU runs only confined, and these limits are not held: {}",
                    missing.join(", ")
                ),
                counters,
                Some(enforcement),
            ));
        }
        match frame::write(&worker.channel, &ToWorker::Run(request.job.clone())) {
            Ok(n) => counters.channel_out += n,
            Err(e) => {
                return Err(fault(
                    worker,
                    lease,
                    format!("the session was not opened: {e}"),
                    counters,
                    Some(enforcement),
                ));
            }
        }
        if let Some(tx) = &cancel.dispatch {
            let _ = tx.try_send(Instant::now());
        }
        let deadline = started + request.limits.wall;
        let mut session = Session {
            worker,
            lease,
            enforcement,
            counters,
            opened: Opened {
                platform: String::new(),
                library: String::new(),
                library_blake3: String::new(),
                fmi_version: String::new(),
                state: Default::default(),
            },
            started,
            deadline,
            log: Vec::new(),
            lost: None,
            terminated: false,
        };
        match session.exchange(None, cancel) {
            Ok(Reply::Opened(opened)) => {
                session.opened = opened;
                Ok(session)
            }
            Ok(other) => {
                let why = format!("the host answered {other:?} instead of opening the model");
                Err(session.end(Some(why)))
            }
            Err(CallError::Refused(why)) => {
                Err(session.end(Some(format!("the model was not opened: {why}"))))
            }
            Err(CallError::Lost(why)) => Err(session.end(Some(why))),
        }
    }
}

impl Session {
    /// The binary, platform and state capture this session actually runs with.
    pub fn opened(&self) -> &Opened {
        &self.opened
    }

    /// What the kernel holds for this worker.
    pub fn enforcement(&self) -> &Enforcement {
        &self.enforcement
    }

    /// Why the worker was lost, once it was.
    pub fn lost(&self) -> Option<&str> {
        self.lost.as_deref()
    }

    /// What the model has logged so far.
    pub fn log(&self) -> &[String] {
        &self.log
    }

    /// One call, one answer. A [`Reply::Refused`] comes back as [`CallError::Refused`]; a worker
    /// that is gone, or goes during the call, as [`CallError::Lost`].
    pub fn call(&mut self, call: &Call, cancel: &Cancel) -> Result<Reply, CallError> {
        if self.terminated {
            return Err(CallError::Refused("the session was terminated".into()));
        }
        self.exchange(Some(call), cancel)
    }

    /// Sends `call` (none: only listens, for the answer to opening) and reads its answer.
    fn exchange(&mut self, call: Option<&Call>, cancel: &Cancel) -> Result<Reply, CallError> {
        if let Some(why) = &self.lost {
            return Err(CallError::Lost(why.clone()));
        }
        if let Some(call) = call {
            match frame::write(&self.worker.channel, call) {
                Ok(n) => self.counters.channel_out += n,
                Err(e) => return Err(self.lose(format!("the call was not sent: {e}"))),
            }
        }
        let heard = hear(&mut self.worker, self.deadline, cancel, &mut self.counters);
        let answer = match heard {
            Heard::Answer(answer) => answer,
            Heard::Exited => return Err(self.lose("the worker ended during the call".into())),
            Heard::Cancelled => return Err(self.lose("the session was cancelled".into())),
            Heard::Deadline => {
                return Err(self.lose(format!(
                    "the session passed its time limit after {:.1} s",
                    self.started.elapsed().as_secs_f64()
                )));
            }
            Heard::ProcessLimit => return Err(self.lose("the worker hit its process limit".into())),
            Heard::Broken(why) => return Err(self.lose(why)),
        };
        let room = MAX_SESSION_LOG.saturating_sub(self.log.len());
        self.log.extend(answer.log.into_iter().take(room));
        match answer.reply {
            Reply::Refused(why) => Err(CallError::Refused(why)),
            Reply::Terminated => {
                self.terminated = true;
                Ok(Reply::Terminated)
            }
            reply => Ok(reply),
        }
    }

    /// Ends a worker that stopped answering, now, and keeps why: a crash is read from its exit
    /// status and its cgroup's counters, as a run's would be.
    fn lose(&mut self, why: String) -> CallError {
        let status = self.worker.reap(Duration::from_millis(100));
        let stderr = self.worker.end();
        let mut reason = match status {
            Some(status) => {
                let outcome = classify(status, self.worker.counters(), &stderr);
                format!("{why}: {}", outcome.words())
            }
            None => why,
        };
        if !stderr.trim().is_empty() {
            reason.push_str(&format!(" ({})", stderr.trim()));
        }
        self.lost = Some(reason.clone());
        CallError::Lost(reason)
    }

    /// Terminates the model when it can still be called, then ends the worker, removes its leaf
    /// and staging folder and releases the lease (step 6, timed).
    pub fn close(mut self, cancel: &Cancel) -> Closed {
        let failure = if let Some(why) = self.lost.clone() {
            Some(why)
        } else if self.terminated {
            None
        } else {
            match self.exchange(Some(&Call::Terminate), cancel) {
                Ok(_) => None,
                Err(CallError::Refused(why)) => Some(format!("fmi3Terminate was refused: {why}")),
                Err(CallError::Lost(why)) => Some(why),
            }
        };
        self.end(failure)
    }

    fn end(self, failure: Option<String>) -> Closed {
        let Session {
            worker,
            lease,
            enforcement,
            counters,
            started,
            log,
            ..
        } = self;
        finish(
            worker,
            Some(lease),
            Instant::now(),
            if failure.is_some() {
                Cause::Fault
            } else {
                Cause::Finished
            },
            Duration::ZERO,
            counters,
            Some(enforcement),
            failure,
            log,
            started,
        )
    }
}

/// Step 6 for a session: dispatch stops, the worker and what it started end, its leaf and
/// staging folder go, the lease is released — each timed from `decided`.
#[allow(clippy::too_many_arguments)]
fn finish(
    mut worker: Worker,
    lease: Option<Lease>,
    decided: Instant,
    cause: Cause,
    acknowledged: Duration,
    mut counters: Counters,
    enforcement: Option<Enforcement>,
    failure: Option<String>,
    log: Vec<String>,
    started: Instant,
) -> Closed {
    let _ = worker.channel.shutdown(std::net::Shutdown::Both);
    let dispatch_stopped = decided.elapsed();
    let stderr = worker.end();
    let worker_ended = decided.elapsed();
    counters.worker_memory_peak = worker.counters().memory_peak;
    worker.remove();
    drop(lease);
    let lease_released = decided.elapsed();
    let failure = failure.map(|why| {
        if stderr.trim().is_empty() || why.contains(stderr.trim()) {
            why
        } else {
            format!("{why} ({})", stderr.trim())
        }
    });
    Closed {
        enforcement,
        counters,
        ending: Some(Ending {
            cause,
            acknowledged,
            dispatch_stopped,
            worker_ended,
            lease_released,
        }),
        failure,
        log,
        elapsed: started.elapsed(),
    }
}

/// What a wait woke for, in words.
fn woke(wake: &Wake) -> String {
    match wake {
        Wake::Frame(FromWorker::Ready(_)) => "it said it was ready".into(),
        Wake::Frame(FromWorker::Done(result)) => format!("it answered {}", result.words()),
        Wake::Exited => "it ended".into(),
        Wake::Cancelled => "it was cancelled".into(),
        Wake::Deadline => "it did not answer in time".into(),
        Wake::ProcessLimit => "it hit its process limit".into(),
        Wake::Broken(why) => why.clone(),
    }
}

/// Waits for one answer, the worker's exit, a cancellation, the deadline or the process limit:
/// [`Worker::wait`] for the host's frames.
fn hear(worker: &mut Worker, deadline: Instant, cancel: &Cancel, counters: &mut Counters) -> Heard {
    loop {
        if cancel.is_cancelled() {
            return Heard::Cancelled;
        }
        if worker.counters().process_limit_hits > 0 {
            return Heard::ProcessLimit;
        }
        let now = Instant::now();
        if now >= deadline {
            return Heard::Deadline;
        }
        let tick = (deadline - now).min(TICK);
        let timeout = Timespec {
            tv_sec: tick.as_secs() as _,
            tv_nsec: tick.subsec_nanos() as _,
        };
        let (readable, exited) = {
            let mut fds = vec![
                PollFd::new(&worker.channel, PollFlags::IN),
                PollFd::new(&cancel.wait, PollFlags::IN),
            ];
            if let Some(pidfd) = &worker.pidfd {
                fds.push(PollFd::new(pidfd, PollFlags::IN));
            }
            match rustix::event::poll(&mut fds, Some(&timeout)) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Heard::Broken(format!("waiting for the FMU worker: {e}")),
            }
            let ready = PollFlags::IN | PollFlags::HUP | PollFlags::ERR;
            (
                fds[0].revents().intersects(ready),
                fds.get(2).is_some_and(|fd| fd.revents().intersects(ready)),
            )
        };
        if readable {
            let read: io::Result<(Answer, u64)> = frame::read(&worker.channel);
            return match read {
                Ok((answer, n)) => {
                    counters.channel_in += n;
                    Heard::Answer(answer)
                }
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Heard::Exited,
                Err(_) if exited => Heard::Exited,
                Err(e) => Heard::Broken(format!("the FMU worker's frame: {e}")),
            };
        }
        if exited {
            return Heard::Exited;
        }
    }
}
