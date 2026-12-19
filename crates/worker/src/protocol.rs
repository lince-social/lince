//! What the launcher and a worker say to each other, one [`frame`](crate::frame) each.
//!
//! The launcher sends [`ToWorker::Confine`] (the staging folder, the paths it may read, its
//! inputs' descriptors); the worker confines itself and answers [`FromWorker::Ready`] with what
//! it could hold. The launcher moves it into its cgroup before that, so nothing the worker does
//! runs outside its limits; then sends [`ToWorker::Run`], and the worker answers
//! [`FromWorker::Done`] once, and exits.
//!
//! **A reviewed external tool** ([`Job::Tool`]) speaks none of this: it is a foreign program. The
//! launcher writes the same two frames to the confining shim
//! ([`child::exec_tool`](crate::child::exec_tool)) **before** waiting, because the shim needs the
//! program's own path in its Landlock rule set to be allowed to run it at all; the shim answers
//! [`FromWorker::Ready`] once, and then `exec`s. After that there is no protocol left: the tool's
//! exit status comes from `wait`, and the only further frame the shim ever sends is
//! [`JobResult::Failed`], which it sends when the tool did **not** start.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::guest::{GuestLimits, GuestOutcome};
use crate::limits::Hold;
use crate::staging::plain_name;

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
    /// A reviewed external program, `exec`'d by the shim once it has confined itself. Every
    /// variant above keeps the tag it has always had.
    Tool(ToolJob),
    /// An FMI 3 Co-Simulation session ([`crate::fmi`]): the worker unpacks and loads the FMU of
    /// input `archive` and then answers one [`crate::fmi::Call`] per frame with one
    /// [`crate::fmi::Answer`], instead of running once. Started only by
    /// [`Launcher::open_fmi`](crate::launcher::Launcher::open_fmi). Last on purpose, after
    /// [`Job::Tool`], so every earlier tag is unchanged.
    Fmi(crate::fmi::Open),
}

/// What the shim is told to exec. Every string here was built by a reviewed
/// [`Adapter`](crate::tool::Adapter); the shim performs no substitution of its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolJob {
    /// The reviewed program, by absolute path. The shim searches no `PATH` and resolves nothing:
    /// a relative path would resolve inside `work`, which the tool itself can write.
    pub program: PathBuf,
    /// Complete argv after the program, already fixed by the adapter. The shim passes each word
    /// through as it stands and adds only argv[0], which is `program`.
    pub argv: Vec<String>,
    /// The only directory the tool may write: its staging folder, and its working directory.
    /// [`run_tool`](crate::launcher::Launcher::run_tool) fills this in with the folder it will
    /// make, before the job is checked and before anything exists on disk — a caller's value is
    /// replaced, because the one writable directory must be the one the launcher made, confines,
    /// adopts from and removes. A caller names what it writes **relative** to this.
    pub work: PathBuf,
    /// Where stdout and stderr are captured, relative to `work`.
    pub stdout: String,
    pub stderr: String,
    /// Environment the tool needs, already reviewed. Nothing is inherited.
    pub env: Vec<(String, String)>,
}

impl ToolJob {
    /// Whether this job names only what a shim can carry out: an absolute program and working
    /// directory, two different plain capture names, and no word the exec table cannot hold (a
    /// NUL byte anywhere, an environment name that is empty or holds `=`).
    ///
    /// Checked by the launcher before anything is started, and again by the shim, which trusts no
    /// frame it is handed.
    pub fn check(&self) -> Result<(), String> {
        whole("the program", &self.program)?;
        whole("the working directory", &self.work)?;
        for (what, name) in [("stdout", &self.stdout), ("stderr", &self.stderr)] {
            if !plain_name(name) {
                return Err(format!("{what} {name:?} is not a plain file name"));
            }
        }
        if self.stdout == self.stderr {
            return Err(format!(
                "stdout and stderr are both {:?}: a capture file is not shared",
                self.stdout
            ));
        }
        for word in &self.argv {
            if word.contains('\0') {
                return Err(format!("the argument {word:?} holds a NUL byte"));
            }
        }
        for (name, value) in &self.env {
            if name.is_empty() || name.contains('=') || name.contains('\0') {
                return Err(format!("{name:?} is not an environment name"));
            }
            if value.contains('\0') {
                return Err(format!("the value of {name:?} holds a NUL byte"));
            }
        }
        Ok(())
    }
}

/// One absolute path the exec table can hold.
fn whole(what: &str, path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("{what} {} is not an absolute path", path.display()));
    }
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(format!("{what} holds a NUL byte"));
    }
    Ok(())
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
    /// A reviewed external tool reached an exit of its own, with the declared outputs it left in
    /// staging. **A non-zero status is not a failure here**: a tool that signals its findings
    /// that way (`kicad-cli --exit-code-violations`) exits non-zero when it worked perfectly.
    /// Reading the status is the adapter layer's decision
    /// ([`tool::interpret`](crate::tool::interpret)), never the launcher's.
    ///
    /// Last in this enum on purpose: every variant above keeps the tag it has always had.
    Tool { status: i32, outputs: Vec<Output> },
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
            JobResult::Tool { status, outputs } => format!(
                "the tool exited {status} with {} declared output(s)",
                outputs.len()
            ),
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
