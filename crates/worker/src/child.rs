//! The worker's side: started by the launcher as `<program> bounded-worker`, with its channel at
//! descriptor 3 and its inputs after it. It maps its inputs, confines itself (Landlock, then the
//! system-call filter), says what it could hold, runs one job and answers once.
//!
//! A program routes [`CHILD_COMMAND`] here first thing in `main`, before it starts a thread,
//! through [`main`], or [`main_with`] to give its workers the [`Method`]s it registers (the
//! Laboratory's studies, stage 135).
//!
//! **The second mode** ([`TOOL_COMMAND`], [`exec_tool`]) is the confining shim for a reviewed
//! external tool: the same confinement, then `exec`. It serves no method and answers no job; the
//! program it starts speaks no protocol at all. It is what makes a foreign program run under this
//! crate's guarantees instead of beside them, and what it deliberately refuses is as much the
//! point as what it allows:
//!
//! - **no degraded run.** Without Landlock and the system-call filter the shim reports what is
//!   missing and ends. There is no mode in which a reviewed tool runs unconfined;
//! - **no writable-and-executable directory, unless the capability declares one.** The staging
//!   folder is writable and not executable; the declared readable paths are readable and
//!   executable. A tool that must run a program it wrote itself gets that one combination only
//!   when the launcher starts the shim with [`EXECUTABLE_STAGING`], which it does only for an
//!   adapter that declares
//!   [`runs_what_it_writes`](crate::tool::Adapter::runs_what_it_writes) — today `cargo.build`
//!   alone, because a compiler that builds a program and then runs it is a code-execution tool by
//!   definition. The grant covers that job's own staging tree and nothing else, the tree is made
//!   fresh and removed when the job ends, and every other limit is unchanged. A registered
//!   [`Method`] never takes this path at all: [`confine`] grants [`Access::ReadWrite`] and has no
//!   way to ask for more;
//! - **no network, unless the capability declares one.** The grant is two-sided and the shim owns
//!   one side of it. The **namespace** is the launcher's to make, not the shim's; the shim is
//!   started with [`NETWORK`] on its own argument list for the one capability that declares
//!   [`needs_network`](crate::tool::Adapter::needs_network), so the grant is visible in `ps` and
//!   in the job's [`Enforcement`](crate::limits::Enforcement). The **filter** is the shim's: on
//!   that word, and only on it, [`confine_tool`] installs the one built with
//!   [`seccomp::Sockets::Admitted`], which admits
//!   [`seccomp::NETWORK_CALLS`](crate::seccomp::NETWORK_CALLS) and keeps every other refusal
//!   intact. Either side alone leaves the job unable to fetch, never quietly unconfined, and the
//!   `system calls` hold names the exception and the capability that declared it. A registered
//!   [`Method`] never takes this path either: [`confine`] installs the filter with no exception
//!   and reads no argument that could ask for one;
//! - **no inherited environment, no inherited descriptors, no program search.** Only the reviewed
//!   environment reaches the tool; the channel and the inputs are marked close-on-exec first; the
//!   program is an absolute path the launcher checked.

use std::ffi::{CString, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use crate::frame;
use crate::guest::{self, GuestRuntime};
use crate::landlock::{self, Access};
use crate::launcher::MAX_INPUTS;
use crate::limits::{Hold, MIB};
use crate::protocol::{
    Confinement, ConfinementReport, FromWorker, InputSlot, Job, JobResult, METHOD_ANSWER, Output,
    Probe, ProbeResult, ToWorker, ToolJob,
};
use crate::seccomp::{self, Sockets};

/// The first argument that starts a worker.
pub const CHILD_COMMAND: &str = "bounded-worker";

/// The argument that makes this program confine itself and then `exec` a reviewed external tool,
/// instead of serving registered methods.
pub const TOOL_COMMAND: &str = "bounded-tool";

/// The second argument the launcher adds when, and only when, the reviewed adapter declares
/// [`runs_what_it_writes`](crate::tool::Adapter::runs_what_it_writes): the staging folder is then
/// granted [`Access::ReadWriteExecute`] instead of [`Access::ReadWrite`].
///
/// It is a word of the shim's **own** `argv`, written by the launcher that starts it — the same
/// party that writes the confinement frame and the job — so it carries exactly the launcher's
/// authority and no more. It is also the most visible place it could be: a reviewer reading `ps`
/// during a build sees `bounded-tool --executable-staging`, and a reviewer reading the code finds
/// one caller ([`crate::launcher::Launcher::run_tool`]) and one list
/// ([`crate::tool::RUNS_WHAT_IT_WRITES`]).
pub const EXECUTABLE_STAGING: &str = "--executable-staging";

/// The word the launcher adds when, and only when, the reviewed adapter declares
/// [`needs_network`](crate::tool::Adapter::needs_network): the child then keeps this program's
/// network namespace instead of being given one of its own with no interfaces. Today one
/// capability declares it ([`crate::tool::NEEDS_NETWORK`]) — `cargo.vendor`, a dependency fetch,
/// which has nothing to fetch from without a network.
///
/// **The grant is two-sided, and this word is what joins the halves.** The **namespace** is
/// decided between fork and exec, in the launcher's own pre-exec step ([`crate::launcher`]),
/// which is the only place it can be decided. The **system-call filter** is the shim's own, and
/// this word is the only thing that selects it: [`confine_tool`] installs
/// [`seccomp::Sockets::Admitted`] on this word and [`seccomp::Sockets::Refused`] without it, so a
/// socket is refused for every other job exactly as before.
///
/// It is on the shim's `argv` so that the grant is visible where a reviewer is already looking —
/// `ps` during a vendor job shows `bounded-tool --network` — and so that a reader of the code
/// finds one caller ([`shim_arguments`](crate::launcher::shim_arguments)) and one list
/// ([`crate::tool::NEEDS_NETWORK`]). It is reported back in
/// [`Enforcement::interfaces`](crate::limits::Enforcement::interfaces) either way, and the
/// `system calls` hold of such a job names the exception and the capability that declared it.
///
/// Neither half is of any use alone: with the namespace and no exception the tool is ended on its
/// first `socket`; with the exception and no namespace it has no interface to connect through.
/// A missing half is a failed fetch, not a widened job — which is why the launcher writes this one
/// word for both halves and never one of them.
pub const NETWORK: &str = "--network";

/// The channel's descriptor in the worker.
pub const CHANNEL_FD: RawFd = 3;

/// A method a program registers for its workers ([`Job::Method`]): it reads its input in place,
/// with its parameters in its own encoding, and answers in its own encoding or says why not. It
/// runs confined, after the worker has confined itself, and must not need files, sockets or
/// other processes.
#[derive(Clone, Copy)]
pub struct Method {
    pub name: &'static str,
    pub run: fn(&[u8], &[u8]) -> Result<Vec<u8>, String>,
}

/// The most bytes a method's answer may hold: it travels in one frame.
pub const MAX_ANSWER: usize = frame::MAX_FRAME - 4096;

/// The worker's whole run, with no registered method; the exit status says only whether it
/// answered.
pub fn main() -> ExitCode {
    main_with(&[])
}

/// The worker's whole run, with the program's registered `methods`.
pub fn main_with(methods: &[Method]) -> ExitCode {
    let Some(channel) = inherited_socket(CHANNEL_FD) else {
        eprintln!(
            "bounded-worker: started without its channel; only the worker launcher starts it"
        );
        return ExitCode::from(64);
    };
    match serve(&channel, methods) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bounded-worker: {e}");
            ExitCode::from(70)
        }
    }
}

/// Descriptor `fd`, if it is open.
fn inherited(fd: RawFd) -> Option<OwnedFd> {
    // SAFETY: F_GETFD only asks whether the number is an open descriptor.
    if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
        return None;
    }
    // SAFETY: the number is open, and the launcher placed it for this process alone; nothing
    // else here owns it.
    Some(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn inherited_socket(fd: RawFd) -> Option<UnixStream> {
    let file = File::from(inherited(fd)?);
    if !file.metadata().ok()?.file_type().is_socket() {
        return None;
    }
    Some(UnixStream::from(OwnedFd::from(file)))
}

fn other(why: &str) -> io::Error {
    io::Error::other(why.to_string())
}

fn serve(channel: &UnixStream, methods: &[Method]) -> io::Result<()> {
    let (first, _): (ToWorker, u64) = frame::read(channel)?;
    let ToWorker::Confine(confinement) = first else {
        return Err(other("the first frame was not the confinement"));
    };
    let inputs = confinement
        .inputs
        .iter()
        .map(|slot| Mapped::of(*slot))
        .collect::<io::Result<Vec<Mapped>>>()?;
    let report = confine(&confinement);
    frame::write(channel, &FromWorker::Ready(report.clone()))?;
    let (second, _): (ToWorker, u64) = frame::read(channel)?;
    let ToWorker::Run(job) = second else {
        return Err(other("the second frame was not a job"));
    };
    // An FMI session answers many calls instead of one job; its library is loaded only now, with
    // the worker already confined, and never if the confinement did not hold.
    if let Job::Fmi(open) = &job {
        let archive = inputs.get(open.archive as usize).map(Mapped::bytes);
        return crate::fmi::serve(channel, open, archive, &confinement.staging, &report);
    }
    let result = run(job, &inputs, &confinement.staging, methods);
    frame::write(channel, &FromWorker::Done(result))?;
    Ok(())
}

/// The worker's own confinement: the staging folder to write, its inputs to read, and the filter
/// with **no exception at all**.
///
/// There is no parameter here and no argument read on this path, so a registered [`Method`] can
/// never obtain either declared grant: its staging folder is [`Access::ReadWrite`] and its filter
/// is [`Sockets::Refused`], whatever the job asks for.
fn confine(c: &Confinement) -> ConfinementReport {
    let mut rules: Vec<(&Path, Access)> = vec![(c.staging.as_path(), Access::ReadWrite)];
    rules.extend(c.readable.iter().map(|p| (p.as_path(), Access::Read)));
    confined(
        "reads only its inputs, writes only its staging folder",
        &rules,
        Sockets::Refused,
    )
}

/// The shim's confinement for one reviewed tool: the rule set of [`tool_rules`], and the filter
/// built for `sockets`.
///
/// The two declared grants arrive here and nowhere else, each from one word of this process's own
/// argument list, which the launcher wrote: `staging` from [`EXECUTABLE_STAGING`] and `sockets`
/// from [`NETWORK`]. Each is named in the hold it changes, so one job's report says which
/// confinement it actually ran under.
fn confine_tool(
    c: &Confinement,
    program: &Path,
    staging: Access,
    sockets: Sockets,
) -> ConfinementReport {
    confined(
        match staging {
            Access::ReadWriteExecute => {
                "reads and executes only its declared paths, writes and executes only its own \
                 staging folder, as this capability declares"
            }
            _ => "reads and executes only its declared paths, writes only its staging folder",
        },
        &tool_rules(c, program, staging),
        sockets,
    )
}

/// Applies `rules` with Landlock and installs the system-call filter: the one confinement both a
/// worker ([`confine`]) and the shim ([`confine_tool`]) use, so both report the same two holds by
/// the same means. `what` is what the rule set amounts to, for the report a person reads.
///
/// `sockets` is [`Sockets::Refused`] for every worker and every tool but one. Where it is
/// [`Sockets::Admitted`] the hold says the filter was built with the exception and names the
/// capability that declared it, read from [`crate::tool::NEEDS_NETWORK`] — the same one list the
/// launcher's grant is read from — so a reviewer of one job's enforcement sees the exception
/// without reading any code.
fn confined(what: &str, rules: &[(&Path, Access)], sockets: Sockets) -> ConfinementReport {
    let files = match landlock::restrict(rules) {
        Ok(abi) => Hold::Kernel(format!("Landlock ABI {abi}: {what}")),
        Err(why) => Hold::Missing(why),
    };
    let system_calls = match seccomp::install_with(sockets) {
        Ok(n) => Hold::Kernel(match sockets {
            Sockets::Refused => format!("seccomp filter: {n} kinds of system call end it"),
            Sockets::Admitted => format!(
                "seccomp filter: {n} kinds of system call end it; the socket exception ({}) is in \
                 it, as `{}` declares",
                seccomp::admitted_calls(),
                crate::tool::NEEDS_NETWORK.join("` and `")
            ),
        }),
        Err(why) => Hold::Missing(why),
    };
    ConfinementReport {
        files,
        system_calls,
    }
}

/// The whole of the confining shim: confine this process, say what was held, and let the reviewed
/// tool replace it. Returns only when the tool did **not** start, and then says why over the
/// channel and on its error output.
pub fn exec_tool() -> ExitCode {
    let Some(channel) = inherited_socket(CHANNEL_FD) else {
        eprintln!("bounded-tool: started without its channel; only the worker launcher starts it");
        return ExitCode::from(64);
    };
    // The two declared grants, read from this process's own argument list, which the launcher
    // wrote. Each is absent for every tool whose adapter does not declare it, and for every
    // worker — a worker is a different command and never reaches this function at all.
    let staging = if declared(EXECUTABLE_STAGING) {
        Access::ReadWriteExecute
    } else {
        Access::ReadWrite
    };
    let sockets = if declared(NETWORK) {
        Sockets::Admitted
    } else {
        Sockets::Refused
    };
    // A successful exec never comes back here: this process becomes the tool.
    let why = shim(&channel, staging, sockets);
    let _ = frame::write(&channel, &FromWorker::Done(JobResult::Failed(why.clone())));
    eprintln!("bounded-tool: {why}");
    ExitCode::from(71)
}

/// Whether `word` — one of [`EXECUTABLE_STAGING`] or [`NETWORK`] — is on this process's own
/// argument list. Nothing else is read from it, and a word that is not there is simply the
/// absence of that grant.
fn declared(word: &str) -> bool {
    let word = std::ffi::OsStr::new(word);
    std::env::args_os().any(|given| given.as_os_str() == word)
}

/// Confines this process and execs the tool its frames name; the reason it did not.
///
/// The order is the whole point, and each step is there because the next one needs it:
///
/// 1. **both frames are read first.** The program's own path has to be in the rule set: a
///    Landlock domain that does not allow executing the program denies the exec itself, and the
///    kernel opens a dynamically linked program's interpreter for execution too. So the shim
///    learns the program before it restricts itself, never after.
/// 2. **Landlock and the system-call filter are applied** ([`confine_tool`], over the same
///    [`confined`] the worker uses), and the report goes back over the channel. This is what makes
///    a tool run's [`Enforcement`](crate::limits::Enforcement) honest: the two declared grants are
///    applied here, each named in the hold it changes.
/// 3. **a missing hold ends it here**, with no exec at all. A reviewed external tool has no
///    degraded mode, so this refusal does not consult the caller's
///    [`Requirement`](crate::limits::Requirement): without files and system calls held, the tool
///    does not run, whatever the caller would have accepted.
/// 4. **the captures are opened inside `work`**, the working directory is set, the channel and
///    the inputs are marked close-on-exec, and `execve` replaces this process with the tool,
///    carrying only the reviewed environment.
///
/// **Why the filter does not stop the exec.** A seccomp filter and a Landlock domain belong to
/// the process, not to the program: both survive `execve` and bind the tool exactly as they bind
/// this shim. [`seccomp`] refuses no `exec` — it is not in its refused list, and the program ends
/// in `ALLOW` — so the one exec this shim performs is permitted, and the filter the tool inherits
/// is the filter this report named. Nothing is staged, re-applied or relaxed for the exec, which
/// is why there is no window in which the tool is less confined than the report says.
fn shim(channel: &UnixStream, staging: Access, sockets: Sockets) -> String {
    let confinement = match read_frame(channel) {
        Ok(ToWorker::Confine(confinement)) => confinement,
        Ok(_) => return "the first frame was not the confinement".into(),
        Err(why) => return format!("the confinement did not arrive: {why}"),
    };
    let job = match read_frame(channel) {
        Ok(ToWorker::Run(Job::Tool(job))) => job,
        Ok(_) => return "the second frame was not a tool job".into(),
        Err(why) => return format!("the tool job did not arrive: {why}"),
    };
    if let Err(why) = job.check() {
        return why;
    }
    // Before the rule set, so a program that is simply not installed says so, instead of coming
    // back as a Landlock rule that could not be made.
    if !job.program.is_file() {
        return format!("{} is not a program on this host", job.program.display());
    }
    if job.work != confinement.staging {
        return format!(
            "the tool would write {}, which is not the confined staging folder {}",
            job.work.display(),
            confinement.staging.display()
        );
    }
    let report = confine_tool(&confinement, &job.program, staging, sockets);
    let missing: Vec<&str> = [
        ("files", &report.files),
        ("system calls", &report.system_calls),
    ]
    .into_iter()
    .filter(|(_, hold)| !hold.is_held())
    .map(|(name, _)| name)
    .collect();
    if let Err(e) = frame::write(channel, &FromWorker::Ready(report.clone())) {
        return format!("the confinement report was not sent: {e}");
    }
    if !missing.is_empty() {
        return format!(
            "a reviewed tool has no degraded mode and these are not held: {}",
            missing.join(", ")
        );
    }
    if let Err(e) = capture(&job.work, &job.stdout, 1).and_then(|()| {
        // After this line the error output is the capture file, which the launcher reads back.
        capture(&job.work, &job.stderr, 2)
    }) {
        return format!("its captures were not put in place: {e}");
    }
    if let Err(e) = std::env::set_current_dir(&job.work) {
        return format!(
            "{} could not become the working directory: {e}",
            job.work.display()
        );
    }
    for fd in CHANNEL_FD..=CHANNEL_FD + MAX_INPUTS as RawFd {
        cloexec(fd);
    }
    match exec(&job) {
        Ok(()) => "the tool returned from its own exec".into(),
        Err(why) => why,
    }
}

/// The shim's rule set: its staging folder to write, the declared paths to read **and execute**,
/// and the program itself to execute.
///
/// A foreign program is not one file. The kernel opens its interpreter for execution, and a
/// reviewed invocation may name helper programs among its readable paths, so a readable path here
/// is read-and-execute ([`Access::Execute`] is `EXECUTE | READ_FILE | READ_DIR`): execute over
/// exactly the paths the adapter already declared readable, and nothing else.
///
/// `staging` is [`Access::ReadWrite`] for every job but one kind: a capability that declares
/// [`runs_what_it_writes`](crate::tool::Adapter::runs_what_it_writes) gets
/// [`Access::ReadWriteExecute`] over **its own staging folder**, because compiling a program and
/// then running it is what that tool does. The caller cannot choose this — the launcher passes
/// [`EXECUTABLE_STAGING`] only for an adapter on [`crate::tool::RUNS_WHAT_IT_WRITES`] — and it
/// widens nothing else: the readable paths stay read-and-execute, no new path is added, the
/// folder is made fresh for the job and removed when it ends, and the network namespace, the
/// system-call filter and every cgroup ceiling are exactly what they were.
fn tool_rules<'a>(
    c: &'a Confinement,
    program: &'a Path,
    staging: Access,
) -> Vec<(&'a Path, Access)> {
    let mut rules: Vec<(&Path, Access)> = vec![(c.staging.as_path(), staging)];
    rules.extend(c.readable.iter().map(|p| (p.as_path(), Access::Execute)));
    rules.push((program, Access::Execute));
    rules
}

/// One frame from the launcher.
fn read_frame(channel: &UnixStream) -> Result<ToWorker, String> {
    let read: io::Result<(ToWorker, u64)> = frame::read(channel);
    read.map(|(message, _)| message).map_err(|e| e.to_string())
}

/// Puts `name`, a new file in `work`, at descriptor `target`. `create_new` so a name that is
/// already taken — by a link above all — is refused instead of written through.
fn capture(work: &Path, name: &str, target: RawFd) -> io::Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(work.join(name))?;
    // SAFETY: duplicating an open descriptor onto 1 or 2, which the launcher gave this process
    // (/dev/null and its error pipe) and which the tool must not keep. The source closes with
    // `file`; the duplicate stays, and `dup2` leaves it open across the exec.
    if unsafe { libc::dup2(file.as_raw_fd(), target) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Marks `fd` close-on-exec, if it is open: the channel and the inputs are the shim's, not the
/// tool's. The launcher already marked every descriptor above these close-on-exec.
fn cloexec(fd: RawFd) {
    // SAFETY: F_GETFD only reads one descriptor number's flags and F_SETFD writes them back with
    // FD_CLOEXEC added; a number that is not open answers -1 and nothing is written.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
}

/// Replaces this process with the tool. `execve`, not `execv`: the environment is replaced in the
/// same call, so no reviewed variable is ever mixed with an inherited one. Returns only on
/// failure (`Ok(())` is unreachable and reported as a fault by the caller).
fn exec(job: &ToolJob) -> Result<(), String> {
    let program = word(job.program.as_os_str().as_bytes())?;
    let mut argv: Vec<CString> = Vec::with_capacity(2 + job.argv.len());
    // argv[0] is the program itself, as `std::process::Command` passes it.
    argv.push(program.clone());
    for arg in &job.argv {
        argv.push(word(arg.as_bytes())?);
    }
    let mut env: Vec<CString> = Vec::with_capacity(1 + job.env.len());
    for (name, value) in &job.env {
        env.push(word(format!("{name}={value}").as_bytes())?);
    }
    let argv_ptrs: Vec<*const libc::c_char> = argv
        .iter()
        .map(|part| part.as_ptr())
        .chain(std::iter::once(std::ptr::null()))
        .collect();
    let env_ptrs: Vec<*const libc::c_char> = env
        .iter()
        .map(|part| part.as_ptr())
        .chain(std::iter::once(std::ptr::null()))
        .collect();
    // SAFETY: setting one signal's disposition back to the default in a single-threaded process
    // that is about to be replaced. A Rust program ignores SIGPIPE for itself, and
    // `std::process::Command` restores the default for every child it starts; this exec, which
    // starts a foreign program by hand, owes it the same.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    // SAFETY: both arrays are null-terminated and every pointer in them is a live `CString` of
    // this frame, which outlives the call; `program` is likewise live. On success nothing of this
    // process remains to be unwound, and on failure the call has changed nothing.
    unsafe {
        libc::execve(program.as_ptr(), argv_ptrs.as_ptr(), env_ptrs.as_ptr());
    }
    Err(format!(
        "{} did not start: {}",
        job.program.display(),
        io::Error::last_os_error()
    ))
}

/// One word of the exec table. [`ToolJob::check`] has already refused a NUL byte; this refuses it
/// again rather than trusting that.
fn word(bytes: &[u8]) -> Result<CString, String> {
    CString::new(bytes).map_err(|_| "a word of the exec table holds a NUL byte".to_string())
}

/// An input mapped read-only, read in place.
struct Mapped {
    ptr: *mut c_void,
    len: usize,
}

impl Mapped {
    fn of(slot: InputSlot) -> io::Result<Mapped> {
        let fd = inherited(slot.fd).ok_or_else(|| other("an input's descriptor is not open"))?;
        Mapped::new(fd.as_fd(), slot.len)
    }

    fn new(fd: BorrowedFd<'_>, len: u64) -> io::Result<Mapped> {
        let len = usize::try_from(len).map_err(|_| other("an input is too large to map"))?;
        if len == 0 {
            return Ok(Mapped {
                ptr: std::ptr::null_mut(),
                len: 0,
            });
        }
        // SAFETY: a new read-only shared mapping of an open descriptor, at an address the kernel
        // chooses; nothing in this process writes it (a sealed input cannot be written by anyone).
        let ptr = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len,
                rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::SHARED,
                fd,
                0,
            )
        }?;
        Ok(Mapped { ptr, len })
    }

    fn bytes(&self) -> &[u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: `ptr` is a live read-only mapping of `len` bytes, unmapped only on drop.
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        if self.len > 0 {
            // SAFETY: the mapping made in `new`, unmapped once.
            let _ = unsafe { rustix::mm::munmap(self.ptr, self.len) };
        }
    }
}

fn run(job: Job, inputs: &[Mapped], staging: &Path, methods: &[Method]) -> JobResult {
    let stored = matches!(&job, Job::StoredMethod { .. });
    match job {
        Job::Digest { input } => match inputs.get(input as usize) {
            Some(input) => digest(input.bytes(), staging),
            None => JobResult::Failed(format!("there is no input {input}")),
        },
        Job::Guest {
            module,
            entry,
            limits,
        } => match inputs.get(module as usize) {
            Some(module) => JobResult::Guest(GuestRuntime::run(
                guest::runtime(),
                module.bytes(),
                &entry,
                limits,
            )),
            None => JobResult::Failed(format!("there is no input {module}")),
        },
        Job::Probe(probe) => JobResult::Probe(self::probe(probe)),
        Job::StoredMethod {
            name,
            input,
            parameters,
        }
        | Job::Method {
            name,
            input,
            parameters,
        } => {
            let Some(method) = methods.iter().find(|m| m.name == name) else {
                return JobResult::Failed(format!("this program has no method {name}"));
            };
            let Some(input) = inputs.get(input as usize) else {
                return JobResult::Failed(format!("there is no input {input}"));
            };
            match (method.run)(input.bytes(), &parameters) {
                Ok(answer) => answered(name, answer, staging, stored),
                Err(why) => JobResult::Failed(format!("{name}: {why}")),
            }
        }
        // A worker is not the shim. A tool job is read by [`exec_tool`], which is a different
        // command (`bounded-tool`) confining itself differently before it `exec`s, and
        // [`Launcher::run_tool`](crate::launcher::Launcher::run_tool) refuses to start anything
        // else. One arriving here would mean a worker had been started for an external program,
        // so it is refused by name instead of interpreted: this process has already dropped the
        // ability to exec one, and running it as a method is not a thing it could mean.
        Job::Tool(_) => JobResult::Failed(
            "a tool job reached a worker: a reviewed external program is exec'd by bounded-tool \
             and never run here"
                .to_string(),
        ),
        // Served by `serve` as a session before this is reached; one arriving here was not opened
        // as one, and running it once would leave its model without a caller.
        Job::Fmi(_) => JobResult::Failed(
            "an FMI co-simulation is a session opened by Launcher::open_fmi, not a job run once"
                .to_string(),
        ),
    }
}

/// A method's answer: written to staging as [`METHOD_ANSWER`] (adopted by hash once the worker
/// has ended). A stored method sends only its digest in the frame.
fn answered(name: String, answer: Vec<u8>, staging: &Path, stored: bool) -> JobResult {
    let limit = if stored { 64 << 20 } else { MAX_ANSWER };
    if answer.len() > limit {
        return JobResult::Failed(format!(
            "{name} answered with {} bytes, more than the {limit} allowed",
            answer.len()
        ));
    }
    if let Err(e) = std::fs::write(staging.join(METHOD_ANSWER), &answer) {
        return JobResult::Failed(format!("staging refused the output: {e}"));
    }
    let output = Output {
        name: METHOD_ANSWER.into(),
        hash: *blake3::hash(&answer).as_bytes(),
        len: answer.len() as u64,
    };
    JobResult::Method {
        name,
        answer: if stored { output.hash.to_vec() } else { answer },
        outputs: vec![output],
    }
}

/// The hash of `bytes`, read in place, written to staging as `digest`.
fn digest(bytes: &[u8], staging: &Path) -> JobResult {
    let hash = blake3::hash(bytes);
    if let Err(e) = std::fs::write(staging.join("digest"), hash.as_bytes()) {
        return JobResult::Failed(format!("staging refused the output: {e}"));
    }
    JobResult::Digest {
        hash: *hash.as_bytes(),
        mapped: bytes.len() as u64,
        outputs: vec![Output {
            name: "digest".into(),
            hash: *blake3::hash(hash.as_bytes()).as_bytes(),
            len: 32,
        }],
    }
}

fn probe(probe: Probe) -> ProbeResult {
    match probe {
        Probe::Allocate { step, ceiling } => {
            let step = usize::try_from(step.max(1)).unwrap_or(usize::MAX);
            let mut held: Vec<Vec<u8>> = Vec::new();
            let mut total = 0u64;
            while total < ceiling {
                held.push(vec![0xA5; step]);
                std::hint::black_box(&mut held);
                total += step as u64;
            }
            ProbeResult::Escaped(format!("held {} MiB", total / MIB))
        }
        Probe::ForkWithoutEnd => loop {
            // SAFETY: after fork each process only loops here, calling fork again: no lock, no
            // allocation, nothing the other process holds.
            let _ = unsafe { libc::fork() };
        },
        Probe::OpenSocket { address } => match address.parse::<std::net::SocketAddr>() {
            Err(e) => ProbeResult::Denied(format!("{address} is not an address: {e}")),
            Ok(to) => match std::net::TcpStream::connect_timeout(&to, Duration::from_secs(2)) {
                Ok(_) => ProbeResult::Escaped(format!("connected to {to}")),
                Err(e) => ProbeResult::Denied(format!("connecting to {to}: {e}")),
            },
        },
        Probe::ReadOutside { path } => match std::fs::read(&path) {
            Ok(bytes) => {
                ProbeResult::Escaped(format!("read {} bytes of {}", bytes.len(), path.display()))
            }
            Err(e) => ProbeResult::Denied(format!("{}: {e}", path.display())),
        },
        Probe::Spin => loop {
            std::hint::spin_loop();
        },
    }
}
