//! The worker's side: started by the launcher as `<program> bounded-worker`, with its channel at
//! descriptor 3 and its inputs after it. It maps its inputs, confines itself (Landlock, then the
//! system-call filter), says what it could hold, runs one job and answers once.
//!
//! A program routes [`CHILD_COMMAND`] here first thing in `main`, before it starts a thread,
//! through [`main`], or [`main_with`] to give its workers the [`Method`]s it registers (the
//! Laboratory's studies, stage 135).

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use crate::frame;
use crate::guest::{self, GuestRuntime};
use crate::landlock::{self, Access};
use crate::limits::{Hold, MIB};
use crate::protocol::{
    Confinement, ConfinementReport, FromWorker, InputSlot, Job, JobResult, METHOD_ANSWER, Output,
    Probe, ProbeResult, ToWorker,
};
use crate::seccomp;

/// The first argument that starts a worker.
pub const CHILD_COMMAND: &str = "bounded-worker";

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
    frame::write(channel, &FromWorker::Ready(report))?;
    let (second, _): (ToWorker, u64) = frame::read(channel)?;
    let ToWorker::Run(job) = second else {
        return Err(other("the second frame was not a job"));
    };
    let result = run(job, &inputs, &confinement.staging, methods);
    frame::write(channel, &FromWorker::Done(result))?;
    Ok(())
}

fn confine(c: &Confinement) -> ConfinementReport {
    let mut rules: Vec<(&Path, Access)> = vec![(c.staging.as_path(), Access::ReadWrite)];
    rules.extend(c.readable.iter().map(|p| (p.as_path(), Access::Read)));
    let files = match landlock::restrict(&rules) {
        Ok(abi) => Hold::Kernel(format!(
            "Landlock ABI {abi}: reads only its inputs, writes only its staging folder"
        )),
        Err(why) => Hold::Missing(why),
    };
    let system_calls = match seccomp::install() {
        Ok(n) => Hold::Kernel(format!("seccomp filter: {n} kinds of system call end it")),
        Err(why) => Hold::Missing(why),
    };
    ConfinementReport {
        files,
        system_calls,
    }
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
