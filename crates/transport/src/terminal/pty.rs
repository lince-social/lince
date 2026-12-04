//! A program on a pseudo-terminal, for a terminal in this process (the interface's sessions).
//!
//! [`Pty::spawn`] opens a pseudo-terminal and starts the program with `posix_spawn`: until the
//! child executes the program it shares this process's memory (vfork semantics), so nothing of
//! this process is copied. A fork — what `portable-pty` does, since it runs code in the child —
//! copies the page tables of the whole process while holding its memory map lock, so every
//! thread that faults meanwhile waits, and write-protects every page, so every thread that
//! writes afterwards takes a fault per page: in an interface process of a gigabyte, a stall of
//! milliseconds on the frame path. The child becomes a session leader (`POSIX_SPAWN_SETSID`) and
//! opens the terminal by its path, which makes it its controlling terminal (job control works);
//! its signal dispositions and mask start at their defaults and it inherits no descriptor but
//! the terminal.
//!
//! Every descriptor is non-blocking and waited on with `poll`: the master (the program's output
//! and input), the program's process descriptor (readable once it has ended) and a cancel
//! descriptor, so a reader waiting on a quiet program wakes when its terminal goes. Nothing here
//! wakes on a timer.

use std::{
    ffi::{CStr, CString, OsStr, OsString},
    fs::OpenOptions,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

/// What to start on a pseudo-terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PtyCommand {
    /// The program: a path, or a name looked up in `PATH`.
    pub program: OsString,
    /// Its arguments after its name.
    pub args: Vec<OsString>,
    /// Where it starts; `None`: this process's working directory.
    pub cwd: Option<PathBuf>,
    /// Variables set (`Some`) or removed (`None`) over this process's environment, in order (a
    /// later change of a name wins).
    pub env: Vec<(OsString, Option<OsString>)>,
    /// The terminal's size in cells.
    pub cols: u16,
    pub rows: u16,
}

impl PtyCommand {
    /// `program` with no arguments, in this process's directory, with the terminal's variables:
    /// an xterm with 24-bit colour; this process's prompt variables (another shell's syntax,
    /// perhaps) and size variables (they would override the terminal's size) are not inherited.
    pub fn new(program: impl Into<OsString>, cols: u16, rows: u16) -> PtyCommand {
        let mut env: Vec<(OsString, Option<OsString>)> = vec![
            ("TERM".into(), Some("xterm-256color".into())),
            ("COLORTERM".into(), Some("truecolor".into())),
        ];
        for name in ["PS1", "PS2", "PS3", "PS4", "LINES", "COLUMNS"] {
            env.push((name.into(), None));
        }
        PtyCommand {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env,
            cols,
            rows,
        }
    }

    /// The user's shell (`$SHELL`, else `/bin/sh`), in the home directory.
    pub fn shell(cols: u16, rows: u16) -> PtyCommand {
        let shell = std::env::var_os("SHELL")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".into());
        let mut command = PtyCommand::new(shell, cols, rows);
        command.cwd = dirs::home_dir().filter(|home| home.is_dir());
        command
    }

    /// `command` run by the user's shell (`$SHELL -c command`), in the home directory.
    pub fn shell_command(command: &str, cols: u16, rows: u16) -> PtyCommand {
        let mut shell = PtyCommand::shell(cols, rows);
        shell.args = vec!["-c".into(), command.into()];
        shell
    }

    /// Sets `name` to `value` for the program (over an earlier change of it).
    pub fn set_env(&mut self, name: impl Into<OsString>, value: impl Into<OsString>) {
        let name = name.into();
        self.env.retain(|(n, _)| *n != name);
        self.env.push((name, Some(value.into())));
    }

    /// The program's environment: this process's, with the changes.
    fn environment(&self) -> Vec<OsString> {
        self.environment_over(std::env::vars_os())
    }

    /// `base` with the changes. A program started in a directory of its own gets it as `PWD` too
    /// (`base`'s would name another directory).
    fn environment_over(&self, base: impl Iterator<Item = (OsString, OsString)>) -> Vec<OsString> {
        let changed = |name: &OsStr| self.env.iter().any(|(n, _)| n == name);
        let pwd = self.cwd.as_ref().filter(|_| !changed(OsStr::new("PWD")));
        let mut vars: Vec<OsString> = base
            .filter(|(name, _)| !changed(name) && !(pwd.is_some() && name == "PWD"))
            .map(|(name, value)| assignment(&name, &value))
            .collect();
        if let Some(cwd) = pwd {
            vars.push(assignment(OsStr::new("PWD"), cwd.as_os_str()));
        }
        for (i, (name, value)) in self.env.iter().enumerate() {
            let last = !self.env[i + 1..].iter().any(|(n, _)| n == name);
            if let (Some(value), true) = (value, last) {
                vars.push(assignment(name, value));
            }
        }
        vars
    }
}

fn assignment(name: &OsStr, value: &OsStr) -> OsString {
    let mut s = OsString::with_capacity(name.len() + value.len() + 1);
    s.push(name);
    s.push("=");
    s.push(value);
    s
}

/// What [`Pty::wait`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    /// Output can be read (or the terminal hung up: the read says so).
    pub output: bool,
    /// The program has ended ([`Pty::try_wait`] reaps it).
    pub exited: bool,
    /// [`Pty::cancel`] was called.
    pub cancelled: bool,
}

/// A program on a pseudo-terminal. Every method takes `&self`: a reader and a writer thread share
/// it. Dropping it hangs up a program still running (killing it if it lingers) and reaps it.
#[derive(Debug)]
pub struct Pty {
    master: OwnedFd,
    process: OwnedFd,
    cancel: OwnedFd,
    pid: libc::pid_t,
    /// The exit code once reaped (the pid is no longer ours to signal then).
    status: Mutex<Option<i32>>,
}

impl Pty {
    /// Starts `command` on a new pseudo-terminal of its size.
    ///
    /// # Errors
    /// The terminal could not be opened, or the program could not be started (not found, not
    /// executable, its directory missing): nothing is left running.
    pub fn spawn(command: &PtyCommand) -> io::Result<Pty> {
        let master = open_master()?;
        let fd = master.as_raw_fd();
        set_size(fd, command.cols, command.rows)?;
        set_utf8(fd);
        let slave = slave_path(fd)?;
        let pid = spawn_on(&slave, command)?;
        // SAFETY: pidfd_open takes a process id and flags and returns a new descriptor or -1;
        // `pid` is our child, not reaped, so it names it.
        let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if pidfd < 0 {
            let error = io::Error::last_os_error();
            let mut status = 0;
            // SAFETY: `pid` is our child, not reaped: the signal and the wait reach only it, and
            // `status` is a live local the wait writes.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
            return Err(error);
        }
        // SAFETY: the descriptor was just returned by pidfd_open (close-on-exec by definition)
        // and nothing else owns it.
        let process = unsafe { OwnedFd::from_raw_fd(pidfd as RawFd) };
        // SAFETY: eventfd takes an initial value and flags and returns a new descriptor or -1.
        let cancel = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        let cancel = if cancel < 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: just returned by eventfd; nothing else owns it.
            Ok(unsafe { OwnedFd::from_raw_fd(cancel) })
        };
        let pty = Pty {
            master,
            process,
            cancel: match cancel {
                Ok(fd) => fd,
                Err(error) => {
                    let mut status = 0;
                    // SAFETY: as above, `pid` is our unreaped child; `status` is a live local.
                    unsafe {
                        libc::kill(pid, libc::SIGKILL);
                        libc::waitpid(pid, &mut status, 0);
                    }
                    return Err(error);
                }
            },
            pid,
            status: Mutex::new(None),
        };
        Ok(pty)
    }

    /// The program's process id.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// Reads what the program wrote: `Ok(0)` once no process has the terminal open any more,
    /// `WouldBlock` when nothing is waiting.
    ///
    /// # Errors
    /// `WouldBlock`, or a failed read.
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            // SAFETY: the master is open while self lives; `buf` is valid for `buf.len()` bytes
            // of writes.
            let n =
                unsafe { libc::read(self.master.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => {}
                Some(libc::EIO) => return Ok(0),
                _ => return Err(error),
            }
        }
    }

    /// Writes the program's input: how much the terminal took, `WouldBlock` when it is full (the
    /// program is not reading).
    ///
    /// # Errors
    /// `WouldBlock`, or a failed write (the program is gone).
    pub fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            // SAFETY: the master is open while self lives; `bytes` is valid for `bytes.len()`
            // bytes of reads.
            let n =
                unsafe { libc::write(self.master.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EINTR) {
                return Err(error);
            }
        }
    }

    /// Blocks until there is output to read (`output`: false leaves the terminal out — it hung
    /// up), the program has ended, or [`Pty::cancel`] was called. Nothing wakes it otherwise.
    ///
    /// # Errors
    /// A failed `poll`.
    pub fn wait(&self, output: bool) -> io::Result<Ready> {
        let mut fds = [
            libc::pollfd {
                fd: if output { self.master.as_raw_fd() } else { -1 },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.process.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.cancel.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        poll(&mut fds, None)?;
        let any = libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL;
        Ok(Ready {
            output: output && fds[0].revents & any != 0,
            exited: fds[1].revents & any != 0,
            cancelled: fds[2].revents & libc::POLLIN != 0,
        })
    }

    /// Waits at most `timeout` for the terminal to take input again; whether it can (or hung up:
    /// the write then says so).
    ///
    /// # Errors
    /// A failed `poll`.
    pub fn wait_writable(&self, timeout: Duration) -> io::Result<bool> {
        let mut fds = [libc::pollfd {
            fd: self.master.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        }];
        poll(&mut fds, Some(timeout))?;
        Ok(fds[0].revents != 0)
    }

    /// Wakes [`Pty::wait`] for good: every later wait returns `cancelled` at once.
    pub fn cancel(&self) {
        // SAFETY: the eventfd is open while self lives; the write adds 1 to its counter.
        unsafe {
            libc::eventfd_write(self.cancel.as_raw_fd(), 1);
        }
    }

    /// Tells the terminal its new size in cells; its foreground programs get `SIGWINCH`.
    ///
    /// # Errors
    /// The terminal refused it.
    pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        set_size(self.master.as_raw_fd(), cols, rows)
    }

    /// What closing a terminal does: `SIGHUP` (then `SIGCONT`, so a stopped job sees it) to the
    /// terminal's foreground jobs and to the program.
    pub fn hang_up(&self) {
        for signal in [libc::SIGHUP, libc::SIGCONT] {
            self.signal_all(signal);
        }
    }

    /// `SIGKILL` to the terminal's foreground jobs and to the program.
    pub fn kill(&self) {
        self.signal_all(libc::SIGKILL);
    }

    fn signal_all(&self, signal: libc::c_int) {
        if self.reaped() {
            return;
        }
        // SAFETY: the master is open; on a master, tcgetpgrp reads the foreground process group
        // of its terminal (no controlling-terminal check applies to the master side).
        let foreground = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        if foreground > 1 {
            // SAFETY: a negative id signals that process group: a job of the program's session.
            unsafe {
                libc::kill(-foreground, signal);
            }
        }
        // SAFETY: the process descriptor names our child exactly, reaped or not, so the signal
        // cannot reach another process; the info pointer may be null.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.process.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
    }

    fn reaped(&self) -> bool {
        self.status.lock().map(|s| s.is_some()).unwrap_or(true)
    }

    /// The program's exit code once it has ended, as a shell reports it (128 + the signal for a
    /// program a signal ended; -1 when its status was lost), reaping it; `None` while it runs.
    ///
    /// # Errors
    /// A failed `waitpid`.
    pub fn try_wait(&self) -> io::Result<Option<i32>> {
        let mut slot = self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(code) = *slot {
            return Ok(Some(code));
        }
        let mut status = 0;
        // SAFETY: `pid` is our child, not reaped (the slot is empty); `status` is a live local.
        let r = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
        let code = match r {
            0 => return Ok(None),
            r if r < 0 => {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ECHILD) {
                    return Err(error);
                }
                -1
            }
            _ if libc::WIFEXITED(status) => libc::WEXITSTATUS(status),
            _ if libc::WIFSIGNALED(status) => 128 + libc::WTERMSIG(status),
            _ => return Ok(None),
        };
        *slot = Some(code);
        Ok(Some(code))
    }

    /// Waits at most `timeout` for the program to end; its exit code, reaped, or `None`.
    ///
    /// # Errors
    /// A failed `poll` or `waitpid`.
    pub fn wait_exit(&self, timeout: Duration) -> io::Result<Option<i32>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(code) = self.try_wait()? {
                return Ok(Some(code));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let mut fds = [libc::pollfd {
                fd: self.process.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            }];
            poll(&mut fds, Some(left))?;
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if matches!(self.try_wait(), Ok(None)) {
            self.hang_up();
            if !matches!(self.wait_exit(Duration::from_millis(500)), Ok(Some(_))) {
                self.kill();
                let _ = self.wait_exit(Duration::from_secs(5));
            }
        }
    }
}

/// `poll`, again after a signal; `None` waits without a limit.
fn poll(fds: &mut [libc::pollfd], timeout: Option<Duration>) -> io::Result<()> {
    let deadline = timeout.map(|t| Instant::now() + t);
    loop {
        let ms = match deadline {
            None => -1,
            Some(d) => {
                let left = d.saturating_duration_since(Instant::now());
                left.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int
            }
        };
        // SAFETY: `fds` is a valid array of `fds.len()` pollfd entries for the call.
        let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        if r >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINTR) {
            return Err(error);
        }
    }
}

/// A new pseudo-terminal's master: non-blocking, close-on-exec, never this process's
/// controlling terminal.
fn open_master() -> io::Result<OwnedFd> {
    let master: OwnedFd = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open("/dev/ptmx")?
        .into();
    // SAFETY: grantpt takes the master's descriptor, open here.
    if unsafe { libc::grantpt(master.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    if unsafe { libc::unlockpt(master.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(master)
}

/// The slave side's path (`/dev/pts/N`).
fn slave_path(master: RawFd) -> io::Result<CString> {
    let mut buf = [0 as libc::c_char; 128];
    // SAFETY: ptsname_r writes at most `buf.len()` bytes, the NUL included, into `buf`.
    let r = unsafe { libc::ptsname_r(master, buf.as_mut_ptr(), buf.len()) };
    if r != 0 {
        return Err(io::Error::from_raw_os_error(r));
    }
    // SAFETY: on success `buf` holds a NUL-terminated string.
    Ok(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_owned())
}

/// The terminal's size in cells (at least one of each); set on the master, it applies to the
/// slave side.
fn set_size(master: RawFd, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: rows.max(1),
        ws_col: cols.max(1),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCSWINSZ reads one winsize through the pointer, a live local.
    if unsafe { libc::ioctl(master, libc::TIOCSWINSZ, &size) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The line discipline counts UTF-8 characters (an erase removes a whole character). Best effort.
fn set_utf8(master: RawFd) {
    // SAFETY: termios is plain integers and arrays: all zeros is a valid value, filled below.
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: tcgetattr writes one termios through the pointer, a live local; on a master the
    // modes are the slave side's.
    if unsafe { libc::tcgetattr(master, &mut modes) } == 0 {
        modes.c_iflag |= libc::IUTF8;
        // SAFETY: tcsetattr reads one termios through the pointer, a live local.
        unsafe {
            libc::tcsetattr(master, libc::TCSANOW, &modes);
        }
    }
}

/// `posix_spawn` file actions, destroyed when dropped.
struct FileActions(libc::posix_spawn_file_actions_t);

impl FileActions {
    fn new() -> io::Result<FileActions> {
        // SAFETY: the type is plain data the init call fills; zeros are a valid start.
        let mut actions = FileActions(unsafe { std::mem::zeroed() });
        // SAFETY: init fills the actions in place.
        check(unsafe { libc::posix_spawn_file_actions_init(&mut actions.0) })?;
        Ok(actions)
    }
}

impl Drop for FileActions {
    fn drop(&mut self) {
        // SAFETY: initialised in `new`, destroyed once here.
        unsafe {
            libc::posix_spawn_file_actions_destroy(&mut self.0);
        }
    }
}

/// `posix_spawn` attributes, destroyed when dropped.
struct Attributes(libc::posix_spawnattr_t);

impl Attributes {
    fn new() -> io::Result<Attributes> {
        // SAFETY: the type is plain data the init call fills; zeros are a valid start.
        let mut attributes = Attributes(unsafe { std::mem::zeroed() });
        // SAFETY: init fills the attributes in place.
        check(unsafe { libc::posix_spawnattr_init(&mut attributes.0) })?;
        Ok(attributes)
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialised in `new`, destroyed once here.
        unsafe {
            libc::posix_spawnattr_destroy(&mut self.0);
        }
    }
}

/// A `posix_spawn` family result (an error number, not `errno`).
fn check(r: libc::c_int) -> io::Result<()> {
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(r))
    }
}

fn c_string(s: &OsStr) -> io::Result<CString> {
    CString::new(s.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a NUL byte in the command"))
}

/// Starts the program on the terminal whose slave side is `slave`; its process id.
fn spawn_on(slave: &CStr, command: &PtyCommand) -> io::Result<libc::pid_t> {
    let program = c_string(&command.program)?;
    let args = std::iter::once(command.program.as_os_str())
        .chain(command.args.iter().map(OsString::as_os_str))
        .map(c_string)
        .collect::<io::Result<Vec<_>>>()?;
    let env = command
        .environment()
        .iter()
        .map(|v| c_string(v))
        .collect::<io::Result<Vec<_>>>()?;
    let cwd = command
        .cwd
        .as_ref()
        .map(|p| c_string(p.as_os_str()))
        .transpose()?;
    let mut argv: Vec<*mut libc::c_char> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let mut envp: Vec<*mut libc::c_char> = env.iter().map(|v| v.as_ptr().cast_mut()).collect();
    envp.push(std::ptr::null_mut());

    let mut actions = FileActions::new()?;
    // SAFETY: the actions are initialised; the path is a NUL-terminated string that outlives
    // the spawn (the actions keep their own copy).
    check(unsafe {
        libc::posix_spawn_file_actions_addopen(&mut actions.0, 0, slave.as_ptr(), libc::O_RDWR, 0)
    })?;
    for fd in [1, 2] {
        // SAFETY: the actions are initialised.
        check(unsafe { libc::posix_spawn_file_actions_adddup2(&mut actions.0, 0, fd) })?;
    }
    if let Some(cwd) = &cwd {
        // SAFETY: the actions are initialised; the path is NUL-terminated (copied by the call).
        check(unsafe { libc::posix_spawn_file_actions_addchdir_np(&mut actions.0, cwd.as_ptr()) })?;
    }
    // SAFETY: the actions are initialised.
    check(unsafe { libc::posix_spawn_file_actions_addclosefrom_np(&mut actions.0, 3) })?;

    let mut attributes = Attributes::new()?;
    // SAFETY: sigset_t is plain data; sigemptyset and sigfillset initialise the locals in place.
    let (mut none, mut all): (libc::sigset_t, libc::sigset_t) =
        unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    // SAFETY: both point at live locals.
    unsafe {
        libc::sigemptyset(&mut none);
        libc::sigfillset(&mut all);
    }
    // SAFETY: the attributes are initialised; the sets are live locals (copied by the calls).
    check(unsafe { libc::posix_spawnattr_setsigmask(&mut attributes.0, &none) })?;
    // SAFETY: as above.
    check(unsafe { libc::posix_spawnattr_setsigdefault(&mut attributes.0, &all) })?;
    let flags = libc::c_int::from(libc::POSIX_SPAWN_SETSID)
        | libc::POSIX_SPAWN_SETSIGMASK
        | libc::POSIX_SPAWN_SETSIGDEF;
    // SAFETY: the attributes are initialised; the flags fit a c_short.
    check(unsafe { libc::posix_spawnattr_setflags(&mut attributes.0, flags as libc::c_short) })?;

    let mut pid: libc::pid_t = 0;
    // SAFETY: `program` is NUL-terminated; `argv` and `envp` are null-terminated arrays of
    // NUL-terminated strings, all alive in this frame for the call; the actions and attributes
    // are initialised; `pid` is a live local the call writes.
    check(unsafe {
        libc::posix_spawnp(
            &mut pid,
            program.as_ptr(),
            &actions.0,
            &attributes.0,
            argv.as_ptr(),
            envp.as_ptr(),
        )
    })?;
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::{Pty, PtyCommand};
    use std::time::{Duration, Instant};

    /// Everything the program writes until the terminal hangs up (or 10 s).
    fn output_of(pty: &Pty) -> String {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut open = true;
        while Instant::now() < deadline {
            let ready = pty.wait(open).expect("wait");
            if ready.output {
                loop {
                    match pty.read(&mut buf) {
                        Ok(0) => {
                            open = false;
                            break;
                        }
                        Ok(n) => out.extend_from_slice(&buf[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(e) => panic!("read: {e}"),
                    }
                }
            }
            if !open || ready.exited {
                while let Ok(n @ 1..) = pty.read(&mut buf) {
                    out.extend_from_slice(&buf[..n]);
                }
                break;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn sh(script: &str) -> PtyCommand {
        let mut command = PtyCommand::new("/bin/sh", 80, 24);
        command.args = vec!["-c".into(), script.into()];
        command
    }

    #[test]
    fn a_program_runs_on_its_terminal_with_its_size_and_environment() {
        let mut command =
            sh("stty size; echo \"$TERM $COLORTERM $X\"; test -t 0 && echo tty; exit 7");
        command.cols = 101;
        command.rows = 33;
        command.set_env("X", "x1");
        command.set_env("X", "x2");
        let pty = Pty::spawn(&command).expect("spawn");
        let out = output_of(&pty);
        assert!(out.contains("33 101"), "{out:?}");
        assert!(out.contains("xterm-256color truecolor x2"), "{out:?}");
        assert!(out.contains("tty"), "{out:?}");
        assert_eq!(
            pty.wait_exit(Duration::from_secs(5)).expect("wait"),
            Some(7)
        );
    }

    #[test]
    fn the_environment_drops_size_and_prompt_variables_and_names_the_directory() {
        let mut command = PtyCommand::new("/bin/sh", 80, 24);
        command.cwd = Some("/srv/work".into());
        command.set_env("X", "x1");
        command.set_env("X", "x2");
        let base = [
            ("LINES", "10"),
            ("COLUMNS", "20"),
            ("PS1", "> "),
            ("PWD", "/elsewhere"),
            ("TERM", "dumb"),
            ("HOME", "/home/u"),
        ]
        .into_iter()
        .map(|(n, v)| (n.into(), v.into()));
        let mut env: Vec<String> = command
            .environment_over(base)
            .into_iter()
            .map(|v| v.into_string().expect("text"))
            .collect();
        env.sort();
        assert_eq!(
            env,
            [
                "COLORTERM=truecolor",
                "HOME=/home/u",
                "PWD=/srv/work",
                "TERM=xterm-256color",
                "X=x2"
            ]
        );
    }

    /// What the program writes until `marker` appears (or 10 s).
    fn read_until(pty: &Pty, marker: &str) -> String {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !String::from_utf8_lossy(&out).contains(marker) {
            if pty.wait(true).expect("wait").output {
                while let Ok(n @ 1..) = pty.read(&mut buf) {
                    out.extend_from_slice(&buf[..n]);
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn the_terminal_is_the_programs_controlling_terminal() {
        let pty = Pty::spawn(&sh("exec 3</dev/tty && echo has-ctty; sleep 30")).expect("spawn");
        let out = read_until(&pty, "has-ctty");
        assert!(out.contains("has-ctty"), "{out:?}");
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pty.pid())).expect("stat");
        let fields: Vec<i32> = stat[stat.rfind(')').expect("comm") + 2..]
            .split_whitespace()
            .skip(1)
            .take(5)
            .map(|f| f.parse().expect("number"))
            .collect();
        let (pgrp, session, tty, foreground) = (fields[1], fields[2], fields[3], fields[4]);
        assert_eq!((pgrp, session), (pty.pid(), pty.pid()));
        assert_ne!(tty, 0);
        assert_eq!(foreground, pgrp);
        pty.hang_up();
        assert_eq!(
            pty.wait_exit(Duration::from_secs(5)).expect("wait"),
            Some(128 + libc::SIGHUP)
        );
    }

    #[test]
    fn a_resize_reaches_the_program_and_input_its_reads() {
        let pty = Pty::spawn(&sh("read line; stty size; echo \"got $line\"")).expect("spawn");
        pty.resize(120, 40).expect("resize");
        let mut written = 0;
        let input = b"hello\r";
        while written < input.len() {
            written += pty.write(&input[written..]).expect("write");
        }
        let out = output_of(&pty);
        assert!(out.contains("40 120"), "{out:?}");
        assert!(out.contains("got hello"), "{out:?}");
        assert_eq!(
            pty.wait_exit(Duration::from_secs(5)).expect("wait"),
            Some(0)
        );
    }

    #[test]
    fn hanging_up_ends_the_program_and_its_foreground_job() {
        let pty = Pty::spawn(&sh("sleep 30; echo not-reached")).expect("spawn");
        let started = Instant::now();
        pty.hang_up();
        let code = pty.wait_exit(Duration::from_secs(5)).expect("wait");
        assert_eq!(
            code,
            Some(128 + libc::SIGHUP),
            "a signal ends it as a shell reports it"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        pty.hang_up();
        assert_eq!(pty.try_wait().expect("reaped"), Some(128 + libc::SIGHUP));
    }

    #[test]
    fn cancel_wakes_a_waiting_reader_and_a_quiet_program_does_not() {
        let pty = std::sync::Arc::new(Pty::spawn(&sh("sleep 30")).expect("spawn"));
        let waiting = {
            let pty = pty.clone();
            std::thread::spawn(move || {
                let started = Instant::now();
                let ready = pty.wait(true).expect("wait");
                (ready, started.elapsed())
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(!waiting.is_finished(), "a quiet program wakes nothing");
        pty.cancel();
        let (ready, waited) = waiting.join().expect("join");
        assert!(ready.cancelled && !ready.exited, "{ready:?}");
        assert!(waited >= Duration::from_millis(150));
        assert!(
            pty.wait(true).expect("again").cancelled,
            "a cancel is for good"
        );
    }

    #[test]
    fn a_program_that_cannot_start_leaves_nothing_running() {
        let missing = Pty::spawn(&PtyCommand::new("/nonexistent/lince-shell", 80, 24));
        assert_eq!(
            missing.map(|_| ()).map_err(|e| e.kind()),
            Err(std::io::ErrorKind::NotFound)
        );
        let mut command = sh("true");
        command.cwd = Some("/nonexistent/lince-dir".into());
        assert!(Pty::spawn(&command).is_err());
    }

    /// The cost of starting a program from a big process, `posix_spawn` against `portable-pty`'s
    /// fork: the call's duration and the longest stall of another thread that keeps writing to
    /// its memory, with 1 GiB of this process touched. A measurement, built only with `measure`:
    /// `cargo test -p transport --features terminal,measure --lib -- --ignored --nocapture spawn_cost`.
    #[cfg(feature = "measure")]
    #[test]
    #[ignore = "a measurement; build with --features measure"]
    fn spawn_cost_from_a_big_process() {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

        let mut big = vec![0u8; 1 << 30];
        for page in big.chunks_mut(4096) {
            page[0] = 1;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let worst = Arc::new(AtomicU64::new(0));
        let writer = {
            let (stop, worst) = (stop.clone(), worst.clone());
            std::thread::spawn(move || {
                let mut mine = vec![0u8; 64 << 20];
                let mut last = Instant::now();
                let mut i = 0usize;
                while !stop.load(Ordering::Relaxed) {
                    mine[i] = mine[i].wrapping_add(1);
                    i = (i + 4096) % mine.len();
                    let now = Instant::now();
                    worst.fetch_max((now - last).as_nanos() as u64, Ordering::Relaxed);
                    last = now;
                }
                std::hint::black_box(&mine);
            })
        };
        std::thread::sleep(Duration::from_millis(300));
        let mut rows = Vec::new();
        for round in 0..6 {
            for method in ["posix_spawn", "fork"] {
                worst.store(0, Ordering::Relaxed);
                let started = Instant::now();
                let took = match method {
                    "posix_spawn" => {
                        let pty = Pty::spawn(&sh("exit 0")).expect("spawn");
                        let took = started.elapsed();
                        let _ = pty.wait_exit(Duration::from_secs(5));
                        took
                    }
                    _ => {
                        let pair = native_pty_system()
                            .openpty(PtySize {
                                rows: 24,
                                cols: 80,
                                pixel_width: 0,
                                pixel_height: 0,
                            })
                            .expect("openpty");
                        let mut cmd = CommandBuilder::new("/bin/sh");
                        cmd.args(["-c", "exit 0"]);
                        let mut child = pair.slave.spawn_command(cmd).expect("spawn");
                        let took = started.elapsed();
                        let _ = child.wait();
                        took
                    }
                };
                std::thread::sleep(Duration::from_millis(100));
                let stall = Duration::from_nanos(worst.load(Ordering::Relaxed));
                rows.push((round, method, took, stall));
            }
        }
        stop.store(true, Ordering::Relaxed);
        let _ = writer.join();
        std::hint::black_box(&big);
        for (round, method, took, stall) in &rows {
            println!(
                "round {round} {method:12} call {:8.3} ms   other thread's longest stall {:8.3} ms",
                took.as_secs_f64() * 1e3,
                stall.as_secs_f64() * 1e3
            );
        }
        for method in ["posix_spawn", "fork"] {
            let mut took: Vec<f64> = rows
                .iter()
                .filter(|r| r.1 == method)
                .map(|r| r.2.as_secs_f64() * 1e3)
                .collect();
            let mut stall: Vec<f64> = rows
                .iter()
                .filter(|r| r.1 == method)
                .map(|r| r.3.as_secs_f64() * 1e3)
                .collect();
            took.sort_by(f64::total_cmp);
            stall.sort_by(f64::total_cmp);
            println!(
                "{method:12} call median {:.3} ms [{:.3}–{:.3}]; stall median {:.3} ms [{:.3}–{:.3}]",
                took[took.len() / 2],
                took[0],
                took[took.len() - 1],
                stall[stall.len() / 2],
                stall[0],
                stall[stall.len() - 1]
            );
        }
    }
}
