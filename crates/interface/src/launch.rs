//! Programs launched from lince-interface onto the Stage's socket (the window's `--program`).
//!
//! A program runs as the user configured it, not with the Stage's own settings: render's DR-79
//! sets the GPU driver's `ANV_DEBUG=no-slab` in this process's environment at start (`main`), and
//! [`program`] takes it out of every program's environment again (a value the user had set is
//! inherited as usual). The Stage's start-up re-exec does the same (`main`), so the restarted
//! process sets it itself and still knows it is its own. This file has no other dependency on the
//! crate: `tests/driver_env.rs` builds it into a one-threaded process of its own, where the real
//! `set_for_process` runs.
//!
//! Nor does a program start at a raised thread's priority (P-67): a nice value is a thread's own,
//! and a new process or thread copies its creator's, so a program the Stage's thread started
//! (Xwayland) would run at the Stage's −10. [`at_base`] runs a start with the calling thread at the
//! process's own nice value ([`remember_base_nice`], first thing in `main`), then gives the
//! thread its value back: what it starts begins at the base, with no window in between (a nice
//! value set on the child after it started would miss what it started meanwhile). It needs no
//! grant to lower the thread, and the grant that raised the thread to raise it again.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The nice value of the process before any of its threads was raised.
static BASE_NICE: OnceLock<i32> = OnceLock::new();

/// Remembers the calling thread's nice value as the one programs start at; `main` calls it before
/// any thread is raised. Returns the value remembered.
pub fn remember_base_nice() -> i32 {
    let nice = rustix::process::getpriority_process(None).unwrap_or(0);
    *BASE_NICE.get_or_init(|| nice)
}

/// Runs `start` with the calling thread at the process's base nice value (see the module), so a
/// program or thread it starts begins there; a thread at the base or below it runs `start` as it
/// is. Before [`remember_base_nice`], `start` runs as it is.
pub fn at_base<T>(start: impl FnOnce() -> T) -> T {
    match BASE_NICE.get() {
        Some(&base) => {
            let (out, back) = at_nice(base, start);
            if let Err(e) = back {
                eprintln!("lince-interface: a thread stays at nice {base}: its raised value was refused back ({e})");
            }
            out
        }
        None => start(),
    }
}

/// [`at_base`] with the base given: `start`'s result, and whether the thread took its own value
/// back afterwards (raising a thread again needs the grant that raised it).
pub fn at_nice<T>(base: i32, start: impl FnOnce() -> T) -> (T, rustix::io::Result<()>) {
    let Ok(own) = rustix::process::getpriority_process(None) else { return (start(), Ok(())) };
    // Only a raised thread moves: lowering a lowered thread's children to the base would need a
    // grant, and the backend's threads are lowered only when there is none (P-28).
    if own >= base || rustix::process::setpriority_process(None, base).is_err() {
        return (start(), Ok(()));
    }
    let out = start();
    (out, rustix::process::setpriority_process(None, own))
}

/// The command that starts `line` with `sh -c` as a client of the Stage's Wayland socket
/// `socket` (and of Xwayland's display `x_display` when it runs; otherwise it finds no X server),
/// with its toolkits asked for Wayland, against its own libraries (not the development shell's),
/// with no standard input, and without the Stage's driver settings.
pub fn program(line: &str, socket: &str, x_display: Option<u32>) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(line);
    as_client(command, socket, x_display)
}

/// The command that starts `program` with literal `arguments` (no shell reads them) in
/// `directory`, as a client of the Stage's socket exactly as [`program`] makes one: a session
/// program or an external command of the desktop's settings (`desktop.rs`).
pub fn direct(program: &str, arguments: &[String], directory: Option<&std::path::Path>, socket: &str, x_display: Option<u32>) -> Command {
    let mut command = Command::new(program);
    command.args(arguments);
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    as_client(command, socket, x_display)
}

/// What a program started by Lince is told of its session (`XDG_SESSION_TYPE`,
/// `XDG_CURRENT_DESKTOP`, `XDG_SESSION_DESKTOP`): the previous Park's values.
pub const SESSION_TYPE: &str = "wayland";
pub const DESKTOP: &str = "Lince";

/// `command` as a client of the Stage's socket (see [`program`]).
fn as_client(mut command: Command, socket: &str, x_display: Option<u32>) -> Command {
    match x_display {
        Some(d) => command.env("DISPLAY", format!(":{d}")),
        None => command.env_remove("DISPLAY"),
    };
    command
        .env_remove("LD_LIBRARY_PATH")
        .env("WAYLAND_DISPLAY", socket)
        .env("GDK_BACKEND", "wayland")
        .env("QT_QPA_PLATFORM", "wayland")
        .env("SDL_VIDEODRIVER", "wayland")
        // The session a program finds itself in is Lince's, on Wayland, whatever started Lince
        // (a display manager, a terminal, another desktop): what the previous Park's launcher
        // set per program, since nothing sets it for the whole process.
        .env("XDG_SESSION_TYPE", SESSION_TYPE)
        .env("XDG_CURRENT_DESKTOP", DESKTOP)
        .env("XDG_SESSION_DESKTOP", DESKTOP);
    // What belongs to whatever started Lince, never to a program on Lince's own displays (the
    // previous Park's launcher, in a session and nested alike): the host X server's authority
    // (`DISPLAY` is Xwayland's or none), the activation token Lince itself was started with (it
    // was for Lince's window), another compositor's control sockets, and the uwsm executable the
    // session's readiness is told with (`uwsm_finalize`).
    for name in INHERITED_ONLY {
        command.env_remove(name);
    }
    command.stdin(Stdio::null());
    lince_stage::gpu::driver_env::remove_from(&mut command);
    command
}

/// The variables of Lince's own environment a program it starts never inherits.
pub const INHERITED_ONLY: [&str; 5] = ["XAUTHORITY", "XDG_ACTIVATION_TOKEN", "NIRI_SOCKET", "SWAYSOCK", "LINCE_PARK_UWSM"];

/// The uwsm executable a Park session started by uwsm tells it is ready with: `LINCE_PARK_UWSM`
/// (set by the park module's launcher), an absolute path, under a unit that waits for the notice
/// (`NOTIFY_SOCKET`). None otherwise: then nothing waits for it.
pub fn uwsm() -> Option<PathBuf> {
    let program = PathBuf::from(std::env::var_os("LINCE_PARK_UWSM")?);
    if !program.is_absolute() || std::env::var_os("NOTIFY_SOCKET").is_none_or(|v| v.is_empty()) {
        eprintln!("lince-interface: LINCE_PARK_UWSM is set, but not to an absolute path under a unit with NOTIFY_SOCKET: uwsm is not told the session is ready");
        return None;
    }
    Some(program)
}

/// `uwsm finalize XDG_CURRENT_DESKTOP`, as a client of the session's socket (and of Xwayland's
/// display when it runs): uwsm exports `WAYLAND_DISPLAY`, `DISPLAY` and `XDG_CURRENT_DESKTOP` to
/// systemd's activation environment and tells the session's unit the compositor is up, so the
/// login completes (the previous Park's readiness).
pub fn uwsm_finalize(uwsm: &Path, socket: &str, x_display: Option<u32>) -> Command {
    let mut command = Command::new(uwsm);
    command.args(["finalize", "XDG_CURRENT_DESKTOP"]);
    as_client(command, socket, x_display)
}

/// Runs [`uwsm_finalize`] on a thread of its own, started at the base nice, with five seconds to
/// finish; a failure is said in a line on standard error.
pub fn tell_uwsm_ready(uwsm: PathBuf, socket: String, x_display: Option<u32>) {
    let spawned = std::thread::Builder::new().name("uwsm".into()).stack_size(256 << 10).spawn(move || {
        let failed = match at_base(|| uwsm_finalize(&uwsm, &socket, x_display).spawn()) {
            Err(e) => format!("did not start ({e})"),
            Ok(mut child) => {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) if status.success() => return eprintln!("lince-interface: uwsm was told the session is ready"),
                        Ok(Some(status)) => break format!("ended with {status}"),
                        Err(e) => break format!("could not be waited for ({e})"),
                        Ok(None) if Instant::now() >= deadline => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break "exceeded its five-second deadline".to_string();
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                    }
                }
            }
        };
        eprintln!("lince-interface: `{} finalize` {failed}: uwsm was not told the session is ready, and may stop it", uwsm.display());
    });
    if let Err(e) = spawned {
        eprintln!("lince-interface: uwsm was not told the session is ready: no thread for it ({e})");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_inherits_neither_the_hosts_authority_nor_its_token_nor_its_compositors_sockets() {
        for command in [super::program("true", "wayland-9", Some(3)), super::direct("true", &[], None, "wayland-9", None)] {
            for name in super::INHERITED_ONLY {
                assert!(command.get_envs().any(|(k, v)| k == name && v.is_none()), "{name} is removed");
            }
            assert!(command.get_envs().any(|(k, v)| k == "XDG_CURRENT_DESKTOP" && v == Some(std::ffi::OsStr::new(super::DESKTOP))));
        }
    }

    #[test]
    fn uwsm_is_told_the_sessions_desktop_on_its_socket_and_xwaylands_display() {
        let command = super::uwsm_finalize(std::path::Path::new("/run/current-system/sw/bin/uwsm"), "wayland-1", Some(0));
        assert_eq!(command.get_program(), "/run/current-system/sw/bin/uwsm");
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["finalize", "XDG_CURRENT_DESKTOP"]);
        let env = |name: &str| command.get_envs().find(|(k, _)| *k == name).and_then(|(_, v)| v);
        assert_eq!(env("WAYLAND_DISPLAY"), Some(std::ffi::OsStr::new("wayland-1")));
        assert_eq!(env("DISPLAY"), Some(std::ffi::OsStr::new(":0")));
        assert_eq!(env("XDG_CURRENT_DESKTOP"), Some(std::ffi::OsStr::new(super::DESKTOP)));
        assert!(command.get_envs().any(|(k, v)| k == "LINCE_PARK_UWSM" && v.is_none()));
    }
}

/// The variables the Stage set in this process for its GPU driver (none of the user's): for a
/// launcher that builds no `std::process::Command` (a terminal session's program on its
/// pseudo-terminal, `adapter::terminal`).
pub fn driver_vars() -> Vec<OsString> {
    lince_stage::gpu::driver_env::names().iter().map(OsString::from).collect()
}
