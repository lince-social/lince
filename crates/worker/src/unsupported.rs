use crate::fmi::{Call, Opened, Reply};
use crate::launcher::{
    Cancel, Counters, Ending, Outcome, Report, Request, ToolReport, ToolRequest,
};
use crate::{Adopt, Enforcement, Lease};
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

pub(crate) const REASON: &str = "Bounded workers require Linux process isolation.";

pub mod child {
    pub const CHILD_COMMAND: &str = "bounded-worker";
    pub const TOOL_COMMAND: &str = "bounded-tool";
    pub const EXECUTABLE_STAGING: &str = "--executable-staging";
    pub const NETWORK: &str = "--network";
    pub const MAX_ANSWER: usize = crate::frame::MAX_FRAME - 4096;

    #[derive(Clone, Copy)]
    pub struct Method {
        pub name: &'static str,
        pub run: fn(&[u8], &[u8]) -> Result<Vec<u8>, String>,
    }

    pub fn main() -> std::process::ExitCode {
        eprintln!("{}", super::REASON);
        std::process::ExitCode::FAILURE
    }

    pub fn main_with(_: &[Method]) -> std::process::ExitCode {
        main()
    }
    pub fn exec_tool() -> std::process::ExitCode {
        main()
    }
}

pub mod seccomp {
    pub fn offline_interface() -> Result<(), String> {
        Err(super::REASON.into())
    }
}

pub mod cgroup {
    pub fn own_cgroup() -> Result<std::path::PathBuf, String> {
        Err(super::REASON.into())
    }
}

pub mod sealed {
    #[derive(Debug)]
    pub enum SealedBlob {}

    impl SealedBlob {
        pub fn from_bytes(_: &str, _: &[u8]) -> std::io::Result<Self> {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                super::REASON,
            ))
        }
        pub fn len(&self) -> u64 {
            match *self {}
        }
        pub fn is_empty(&self) -> bool {
            match *self {}
        }
    }
}

#[derive(Debug)]
pub struct Launcher;

impl Launcher {
    pub fn new(_: impl Into<PathBuf>, _: Vec<OsString>, _: impl Into<PathBuf>) -> Self {
        Self
    }
    pub fn this_program(_: impl Into<PathBuf>) -> io::Result<Self> {
        Err(io::Error::new(io::ErrorKind::Unsupported, REASON))
    }
    pub fn with_nice(self, _: i32) -> Self {
        self
    }
    pub fn with_shim(self, _: impl Into<PathBuf>) -> Self {
        self
    }

    pub fn run(&self, _: Request, _: Lease, _: &Cancel, _: &mut dyn Adopt) -> Report {
        Report {
            outcome: Outcome::Refused(REASON.into()),
            enforcement: None,
            counters: Counters::default(),
            adopted: Vec::new(),
            ending: None,
            elapsed: Duration::ZERO,
        }
    }

    pub fn run_tool(&self, _: ToolRequest, _: Lease, _: &Cancel, _: &mut dyn Adopt) -> ToolReport {
        ToolReport {
            outcome: Outcome::Refused(REASON.into()),
            enforcement: None,
            counters: Counters::default(),
            adopted: Vec::new(),
            ending: None,
            elapsed: Duration::ZERO,
            status: None,
            staged: Vec::new(),
            stdout: Vec::new(),
            stderr: Vec::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        }
    }

    pub(crate) fn run_tool_captured(
        &self,
        request: ToolRequest,
        lease: Lease,
        cancel: &Cancel,
        adopt: &mut dyn Adopt,
        _: usize,
    ) -> ToolReport {
        self.run_tool(request, lease, cancel, adopt)
    }

    pub fn open_fmi(&self, _: Request, _: Lease, _: &Cancel) -> Result<Session, Closed> {
        Err(Closed {
            enforcement: None,
            counters: Counters::default(),
            ending: None,
            failure: Some(REASON.into()),
            log: Vec::new(),
            elapsed: Duration::ZERO,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    Refused(String),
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    pub enforcement: Option<Enforcement>,
    pub counters: Counters,
    pub ending: Option<Ending>,
    pub failure: Option<String>,
    pub log: Vec<String>,
    pub elapsed: Duration,
}

#[derive(Debug)]
pub enum Session {}

impl Session {
    pub fn opened(&self) -> &Opened {
        match *self {}
    }
    pub fn enforcement(&self) -> &Enforcement {
        match *self {}
    }
    pub fn lost(&self) -> Option<&str> {
        match *self {}
    }
    pub fn log(&self) -> &[String] {
        match *self {}
    }
    pub fn call(&mut self, _: &Call, _: &Cancel) -> Result<Reply, CallError> {
        match *self {}
    }
    pub fn close(self, _: &Cancel) -> Closed {
        match self {}
    }
}
