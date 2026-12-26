use crate::error::Error;
#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, poll};
#[cfg(target_os = "linux")]
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::ffi::OsStr;
use std::io::Read;
#[cfg(target_os = "linux")]
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Hook = Box<dyn Fn(&mut Command) + Send + Sync>;

static HOOK: OnceLock<Hook> = OnceLock::new();
static TOOLS: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

pub fn set_command_hook(hook: impl Fn(&mut Command) + Send + Sync + 'static) -> bool {
    HOOK.set(Box::new(hook)).is_ok()
}

pub fn set_tool(name: &str, path: PathBuf) {
    if let Ok(mut tools) = TOOLS.lock() {
        tools.retain(|(n, _)| n != name);
        tools.push((name.to_owned(), path));
    }
}

pub fn tool(name: &str) -> Result<PathBuf, Error> {
    if let Ok(tools) = TOOLS.lock()
        && let Some((_, path)) = tools.iter().find(|(n, _)| n == name)
    {
        return Ok(path.clone());
    }
    let found = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| {
                #[cfg(windows)]
                return dir.join(name).with_extension("exe");
                #[cfg(unix)]
                dir.join(name)
            })
            .find(|candidate| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    candidate
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                }
                #[cfg(windows)]
                {
                    candidate.is_file()
                }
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

pub(crate) struct Child {
    child: std::process::Child,
    #[cfg(target_os = "linux")]
    pub out: std::process::ChildStdout,
    #[cfg(target_os = "linux")]
    err: Option<std::process::ChildStderr>,
    #[cfg(not(target_os = "linux"))]
    pub out: crate::pipe::Pipe,
    #[cfg(not(target_os = "linux"))]
    err: Option<crate::pipe::Pipe>,
    errors: Vec<u8>,
    reaped: bool,
}

impl std::fmt::Debug for Child {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Child")
            .field("pid", &self.child.id())
            .finish_non_exhaustive()
    }
}

const ERRORS_KEPT: usize = 2048;

#[cfg(target_os = "linux")]
fn set_nonblocking(fd: impl AsFd) {
    if let Ok(flags) = fcntl_getfl(&fd) {
        let _ = fcntl_setfl(&fd, flags | OFlags::NONBLOCK);
    }
}

impl Child {
    pub fn start(
        program: &PathBuf,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> Result<Child, Error> {
        #[cfg(unix)]
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        command.process_group(0);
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
        #[cfg(target_os = "linux")]
        set_nonblocking(&out);
        #[cfg(target_os = "linux")]
        if let Some(err) = &err {
            set_nonblocking(err);
        }
        #[cfg(not(target_os = "linux"))]
        let (out, err) = match crate::pipe::Pipe::start(out).and_then(|out| {
            err.map(crate::pipe::Pipe::start)
                .transpose()
                .map(|err| (out, err))
        }) {
            Ok(pipes) => pipes,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::NoDecoder(e.to_string()));
            }
        };
        Ok(Child {
            child,
            out,
            err,
            errors: Vec::new(),
            reaped: false,
        })
    }

    fn end(&mut self) {
        if self.reaped {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(group) = rustix::process::Pid::from_raw(self.child.id() as i32) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.reaped = true;
    }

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

    pub fn last_error(&mut self) -> Option<String> {
        self.drain_errors();
        let text = String::from_utf8_lossy(&self.errors);
        text.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_owned)
    }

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
                    #[cfg(target_os = "linux")]
                    {
                        let mut fds = [PollFd::new(&self.out, PollFlags::IN)];
                        let t = rustix::time::Timespec {
                            tv_sec: left.as_secs() as i64,
                            tv_nsec: i64::from(left.subsec_nanos()),
                        };
                        let _ = poll(&mut fds, Some(&t));
                    }
                    #[cfg(not(target_os = "linux"))]
                    std::thread::park_timeout(left);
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
