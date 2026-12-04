//! External programs this crate starts (the product plays standard video through an external
//! FFmpeg): where they are found, the environment they get, and how they end.
//!
//! - **No fork of this process.** A program is named by its full path and started with
//!   `std::process::Command` with no `pre_exec`, so the standard library uses `posix_spawn`:
//!   the interface's address space (its GPU mappings among it) is never copied.
//! - **Never from the Stage thread.** Only media threads start programs.
//! - **The environment is the Program's.** [`set_command_hook`] is called on every command
//!   before it starts; the Program removes what children must not inherit (the Stage's driver
//!   variables).
//! - **A child always ends.** A child runs in a process group of its own; dropped, the whole
//!   group is killed and the child reaped, so a wrapper script leaves nothing behind. If this
//!   process dies first, a child writing to a pipe nobody reads any more gets `EPIPE` and exits
//!   by itself.

use crate::error::Error;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Hook = Box<dyn Fn(&mut Command) + Send + Sync>;

static HOOK: OnceLock<Hook> = OnceLock::new();
static TOOLS: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// Sets what is done to every command before it starts (its environment, mostly). Called once
/// by the Program, before any source is opened; `false` when a hook was already set.
pub fn set_command_hook(hook: impl Fn(&mut Command) + Send + Sync + 'static) -> bool {
    HOOK.set(Box::new(hook)).is_ok()
}

/// Names the file to run as `name` ("ffmpeg", "ffprobe") instead of searching `PATH`.
pub fn set_tool(name: &str, path: PathBuf) {
    if let Ok(mut tools) = TOOLS.lock() {
        tools.retain(|(n, _)| n != name);
        tools.push((name.to_owned(), path));
    }
}

/// The full path of program `name`: the one set with [`set_tool`], else the first executable of
/// that name on `PATH` (remembered once found).
pub fn tool(name: &str) -> Result<PathBuf, Error> {
    if let Ok(tools) = TOOLS.lock()
        && let Some((_, path)) = tools.iter().find(|(n, _)| n == name)
    {
        return Ok(path.clone());
    }
    let found = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|candidate| {
                use std::os::unix::fs::PermissionsExt;
                candidate
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
    });
    match found {
        Some(path) => {
            set_tool(name, path.clone());
            Ok(path)
        }
        None => Err(Error::NoDecoder(format!("{name} is not installed"))),
    }
}

/// A running program whose output this crate reads. Dropped, it is killed and reaped.
pub(crate) struct Child {
    child: std::process::Child,
    pub out: std::process::ChildStdout,
    err: Option<std::process::ChildStderr>,
    /// The end of what it wrote to its error stream.
    errors: Vec<u8>,
    /// It has exited and been reaped: its process group's number may belong to others now.
    reaped: bool,
}

impl std::fmt::Debug for Child {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Child")
            .field("pid", &self.child.id())
            .finish_non_exhaustive()
    }
}

/// The most of a child's error text kept.
const ERRORS_KEPT: usize = 2048;

fn set_nonblocking(fd: impl AsFd) {
    if let Ok(flags) = fcntl_getfl(&fd) {
        let _ = fcntl_setfl(&fd, flags | OFlags::NONBLOCK);
    }
}

impl Child {
    /// Starts `program` (a full path) with `args`: no input, its output and its error text
    /// through pipes read without blocking.
    pub fn start(
        program: &PathBuf,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> Result<Child, Error> {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(hook) = HOOK.get() {
            hook(&mut command);
        }
        let mut child = command
            .spawn()
            .map_err(|e| Error::NoDecoder(e.to_string()))?;
        let (Some(out), err) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::NoDecoder("the decoder has no output".into()));
        };
        set_nonblocking(&out);
        if let Some(err) = &err {
            set_nonblocking(err);
        }
        Ok(Child {
            child,
            out,
            err,
            errors: Vec::new(),
            reaped: false,
        })
    }

    /// Kills the child and everything in its process group, and reaps it. Only while it has not
    /// been reaped: until then its group's number cannot have passed to anything else.
    fn end(&mut self) {
        if self.reaped {
            return;
        }
        if let Some(group) = rustix::process::Pid::from_raw(self.child.id() as i32) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.reaped = true;
    }

    /// Takes what the child wrote to its error stream so far, keeping the end of it.
    pub fn drain_errors(&mut self) {
        let Some(err) = self.err.as_mut() else {
            return;
        };
        let mut buf = [0u8; 1024];
        loop {
            match err.read(&mut buf) {
                Ok(0) => {
                    self.err = None;
                    break;
                }
                Ok(n) => {
                    self.errors.extend_from_slice(&buf[..n]);
                    if self.errors.len() > ERRORS_KEPT {
                        let cut = self.errors.len() - ERRORS_KEPT;
                        self.errors.drain(..cut);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }

    /// The last line the child wrote to its error stream, if any.
    pub fn last_error(&mut self) -> Option<String> {
        self.drain_errors();
        let text = String::from_utf8_lossy(&self.errors);
        text.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_owned)
    }

    /// The child's output has ended: whether it ended well. One that has not exited within a
    /// moment is killed, and counts as having ended well (its output was complete).
    pub fn finish(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.reaped = true;
                    return status.success();
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                _ => {
                    self.end();
                    return true;
                }
            }
        }
    }

    /// Reads the child's whole output, at most `limit` bytes, giving it until `deadline`. A
    /// child that is not done by then is killed: `Error::Stuck`.
    pub fn read_all(mut self, limit: usize, deadline: Instant) -> Result<Vec<u8>, Error> {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match self.out.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    data.extend_from_slice(&buf[..n]);
                    if data.len() > limit {
                        return Err(Error::Decoder("the decoder said more than expected".into()));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(Error::Stuck);
                    }
                    self.drain_errors();
                    let mut fds = [PollFd::new(&self.out, PollFlags::IN)];
                    let t = rustix::time::Timespec {
                        tv_sec: left.as_secs() as i64,
                        tv_nsec: i64::from(left.subsec_nanos()),
                    };
                    let _ = poll(&mut fds, Some(&t));
                }
                Err(e) => return Err(Error::Decoder(e.to_string())),
            }
        }
        if self.finish() {
            Ok(data)
        } else {
            Err(Error::Open(
                self.last_error()
                    .unwrap_or_else(|| "the file could not be read".into()),
            ))
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.end();
    }
}
