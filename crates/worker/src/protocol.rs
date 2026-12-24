use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::guest::{GuestLimits, GuestOutcome};
use crate::limits::Hold;
use crate::staging::plain_name;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToWorker {
    Confine(Confinement),
    Run(Job),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confinement {
    pub staging: PathBuf,
    pub readable: Vec<PathBuf>,
    pub inputs: Vec<InputSlot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSlot {
    pub fd: i32,
    pub len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Job {
    Digest { input: u32 },
    Guest {
        module: u32,
        entry: String,
        limits: GuestLimits,
    },
    Probe(Probe),
    Method {
        name: String,
        input: u32,
        parameters: Vec<u8>,
    },
    StoredMethod {
        name: String,
        input: u32,
        parameters: Vec<u8>,
    },
    Tool(ToolJob),
    Fmi(crate::fmi::Open),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolJob {
    pub program: PathBuf,
    pub argv: Vec<String>,
    pub work: PathBuf,
    pub stdout: String,
    pub stderr: String,
    pub env: Vec<(String, String)>,
}

impl ToolJob {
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

fn whole(what: &str, path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(format!("{what} {} is not an absolute path", path.display()));
    }
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(format!("{what} holds a NUL byte"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Probe {
    Allocate { step: u64, ceiling: u64 },
    ForkWithoutEnd,
    OpenSocket { address: String },
    ReadOutside { path: PathBuf },
    Spin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FromWorker {
    Ready(ConfinementReport),
    Done(JobResult),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementReport {
    pub files: Hold,
    pub system_calls: Hold,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobResult {
    Digest {
        hash: [u8; 32],
        mapped: u64,
        outputs: Vec<Output>,
    },
    Guest(GuestOutcome),
    Probe(ProbeResult),
    Method {
        name: String,
        answer: Vec<u8>,
        outputs: Vec<Output>,
    },
    Failed(String),
    Tool { status: i32, outputs: Vec<Output> },
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    pub name: String,
    pub hash: [u8; 32],
    pub len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProbeResult {
    Denied(String),
    Escaped(String),
}
