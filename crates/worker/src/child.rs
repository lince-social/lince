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

pub const CHILD_COMMAND: &str = "bounded-worker";

pub const TOOL_COMMAND: &str = "bounded-tool";

pub const EXECUTABLE_STAGING: &str = "--executable-staging";

pub const NETWORK: &str = "--network";

pub const CHANNEL_FD: RawFd = 3;

#[derive(Clone, Copy)]
pub struct Method {
    pub name: &'static str,
    pub run: fn(&[u8], &[u8]) -> Result<Vec<u8>, String>,
}

pub const MAX_ANSWER: usize = frame::MAX_FRAME - 4096;

pub fn main() -> ExitCode {
    main_with(&[])
}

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
    if let Job::Fmi(open) = &job {
        let archive = inputs.get(open.archive as usize).map(Mapped::bytes);
        return crate::fmi::serve(channel, open, archive, &confinement.staging, &report);
    }
    let result = run(job, &inputs, &confinement.staging, methods);
    frame::write(channel, &FromWorker::Done(result))?;
    Ok(())
}

fn confine(c: &Confinement) -> ConfinementReport {
    let mut rules: Vec<(&Path, Access)> = vec![(c.staging.as_path(), Access::ReadWrite)];
    rules.extend(c.readable.iter().map(|p| (p.as_path(), Access::Read)));
    confined(
        "reads only its inputs, writes only its staging folder",
        &rules,
        Sockets::Refused,
    )
}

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

pub fn exec_tool() -> ExitCode {
    let Some(channel) = inherited_socket(CHANNEL_FD) else {
        eprintln!("bounded-tool: started without its channel; only the worker launcher starts it");
        return ExitCode::from(64);
    };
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
    let why = shim(&channel, staging, sockets);
    let _ = frame::write(&channel, &FromWorker::Done(JobResult::Failed(why.clone())));
    eprintln!("bounded-tool: {why}");
    ExitCode::from(71)
}

fn declared(word: &str) -> bool {
    let word = std::ffi::OsStr::new(word);
    std::env::args_os().any(|given| given.as_os_str() == word)
}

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

fn read_frame(channel: &UnixStream) -> Result<ToWorker, String> {
    let read: io::Result<(ToWorker, u64)> = frame::read(channel);
    read.map(|(message, _)| message).map_err(|e| e.to_string())
}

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

fn exec(job: &ToolJob) -> Result<(), String> {
    let program = word(job.program.as_os_str().as_bytes())?;
    let mut argv: Vec<CString> = Vec::with_capacity(2 + job.argv.len());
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

fn word(bytes: &[u8]) -> Result<CString, String> {
    CString::new(bytes).map_err(|_| "a word of the exec table holds a NUL byte".to_string())
}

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
        Job::Tool(_) => JobResult::Failed(
            "a tool job reached a worker: a reviewed external program is exec'd by bounded-tool \
             and never run here"
                .to_string(),
        ),
        Job::Fmi(_) => JobResult::Failed(
            "an FMI co-simulation is a session opened by Launcher::open_fmi, not a job run once"
                .to_string(),
        ),
    }
}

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
