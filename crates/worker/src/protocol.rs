//! What the launcher and a worker say to each other, one [`frame`](crate::frame) each.
//!
//! The launcher sends [`ToWorker::Confine`] (the staging folder, the paths it may read, its
//! inputs' descriptors); the worker confines itself and answers [`FromWorker::Ready`] with what
//! it could hold. The launcher moves it into its cgroup before that, so nothing the worker does
//! runs outside its limits; then sends [`ToWorker::Run`], and the worker answers
//! [`FromWorker::Done`] once, and exits.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::guest::{GuestLimits, GuestOutcome};
use crate::limits::Hold;

/// From the launcher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToWorker {
    Confine(Confinement),
    Run(Job),
}

/// What a worker may touch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confinement {
    /// The only folder it may write: its outputs go here.
    pub staging: PathBuf,
    /// Paths it may read besides its inputs (none for an importer).
    pub readable: Vec<PathBuf>,
    /// Its inputs, as descriptors already in the worker.
    pub inputs: Vec<InputSlot>,
}

/// One input: a descriptor number in the worker and the bytes it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSlot {
    pub fd: i32,
    pub len: u64,
}

/// A job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Job {
    /// The BLAKE3 hash of input `input`, read in place, written to staging as `digest`.
    Digest { input: u32 },
    /// Input `module` run as a WebAssembly guest from its export `entry`.
    Guest {
        module: u32,
        entry: String,
        limits: GuestLimits,
    },
    /// A hostile job of fixture B53, kept in the worker so the tests and the Laboratory can show
    /// each limit holding.
    Probe(Probe),
    /// A method the program registered for its workers ([`crate::child::main_with`]): `name` run
    /// on input `input`, read in place, with `parameters` in the method's own encoding.
    Method {
        name: String,
        input: u32,
        parameters: Vec<u8>,
    },
    /// Return a potentially large method result only through verified staging.
    /// The frame carries a 32-byte digest instead of a second copy of the file.
    StoredMethod {
        name: String,
        input: u32,
        parameters: Vec<u8>,
    },
}

/// The hostile jobs of B53.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Probe {
    /// Allocates and touches `step` bytes at a time until `ceiling` bytes are held.
    Allocate { step: u64, ceiling: u64 },
    /// Forks, and every child forks, without end. The launcher runs it only under a process limit
    /// the kernel holds.
    ForkWithoutEnd,
    /// Opens a TCP connection to `address` ("192.0.2.1:9": a documentation address).
    OpenSocket { address: String },
    /// Reads a file outside the inputs.
    ReadOutside { path: PathBuf },
    /// Spins without end.
    Spin,
}

/// From the worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FromWorker {
    Ready(ConfinementReport),
    Done(JobResult),
}

/// What the worker could hold itself (the launcher holds the cgroup and the namespace).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementReport {
    pub files: Hold,
    pub system_calls: Hold,
}

/// A job's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobResult {
    Digest {
        hash: [u8; 32],
        /// Bytes read through the mapping.
        mapped: u64,
        outputs: Vec<Output>,
    },
    Guest(GuestOutcome),
    Probe(ProbeResult),
    /// The method writes its answer to [`METHOD_ANSWER`] for adoption by hash.
    /// `answer` is the inline result for [`Job::Method`] or the BLAKE3 digest
    /// of the staged result for [`Job::StoredMethod`].
    Method {
        name: String,
        answer: Vec<u8>,
        outputs: Vec<Output>,
    },
    /// The job could not run (a missing input, a staging write refused).
    Failed(String),
}

/// The staging file a registered method's answer is written to.
pub const METHOD_ANSWER: &str = "answer";

impl JobResult {
    pub fn words(&self) -> String {
        match self {
            JobResult::Digest {
                mapped, outputs, ..
            } => format!(
                "digest of {mapped} bytes read in place, {} output(s)",
                outputs.len()
            ),
            JobResult::Guest(outcome) => outcome.words(),
            JobResult::Probe(ProbeResult::Denied(why)) => format!("denied: {why}"),
            JobResult::Probe(ProbeResult::Escaped(what)) => format!("escaped its limits: {what}"),
            JobResult::Method {
                name,
                answer,
                outputs,
            } => {
                let len = outputs
                    .iter()
                    .find(|o| o.name == METHOD_ANSWER)
                    .map_or(answer.len() as u64, |o| o.len);
                format!("{name} answered with {len} bytes")
            }
            JobResult::Failed(why) => format!("failed: {why}"),
        }
    }
}

/// One output in staging, as the worker hashed it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// A plain file name in the staging folder.
    pub name: String,
    pub hash: [u8; 32],
    pub len: u64,
}

/// What a probe found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProbeResult {
    /// The kernel refused it, with the error.
    Denied(String),
    /// It did what a confined worker must not.
    Escaped(String),
}
