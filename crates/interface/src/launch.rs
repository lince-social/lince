#[cfg(target_os = "linux")]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
static BASE_NICE: OnceLock<i32> = OnceLock::new();

#[cfg(target_os = "linux")]
pub fn remember_base_nice() -> i32 {
    let nice = rustix::process::getpriority_process(None).unwrap_or(0);
    *BASE_NICE.get_or_init(|| nice)
}

#[cfg(not(target_os = "linux"))]
pub fn at_base<T>(start: impl FnOnce() -> T) -> T {
    start()
}

#[cfg(target_os = "linux")]
pub fn at_base<T>(start: impl FnOnce() -> T) -> T {
    match BASE_NICE.get() {
        Some(&base) => {
            let (out, back) = at_nice(base, start);
            if let Err(e) = back {
                eprintln!(
                    "lince-interface: a thread stays at nice {base}: its raised value was refused back ({e})"
                );
            }
            out
        }
        None => start(),
    }
}

#[cfg(target_os = "linux")]
pub fn at_nice<T>(base: i32, start: impl FnOnce() -> T) -> (T, rustix::io::Result<()>) {
    let Ok(own) = rustix::process::getpriority_process(None) else {
        return (start(), Ok(()));
    };
    if own >= base || rustix::process::setpriority_process(None, base).is_err() {
        return (start(), Ok(()));
    }
    let out = start();
    (out, rustix::process::setpriority_process(None, own))
}

pub fn program(line: &str, socket: &str, x_display: Option<u32>) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(line);
    as_client(command, socket, x_display)
}

pub fn direct(
    program: &str,
    arguments: &[String],
    directory: Option<&std::path::Path>,
    socket: &str,
    x_display: Option<u32>,
) -> Command {
    let mut command = Command::new(program);
    command.args(arguments);
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    as_client(command, socket, x_display)
}

pub const SESSION_TYPE: &str = "wayland";
pub const DESKTOP: &str = "Lince";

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
        .env("XDG_SESSION_TYPE", SESSION_TYPE)
        .env("XDG_CURRENT_DESKTOP", DESKTOP)
        .env("XDG_SESSION_DESKTOP", DESKTOP);
    for name in INHERITED_ONLY {
        command.env_remove(name);
    }
    command.stdin(Stdio::null());
    lince_stage::gpu::driver_env::remove_from(&mut command);
    command
}

pub const INHERITED_ONLY: [&str; 5] = [
    "XAUTHORITY",
    "XDG_ACTIVATION_TOKEN",
    "NIRI_SOCKET",
    "SWAYSOCK",
    "LINCE_PARK_UWSM",
];

pub fn uwsm() -> Option<PathBuf> {
    let program = PathBuf::from(std::env::var_os("LINCE_PARK_UWSM")?);
    if !program.is_absolute() || std::env::var_os("NOTIFY_SOCKET").is_none_or(|v| v.is_empty()) {
        eprintln!(
            "lince-interface: LINCE_PARK_UWSM is set, but not to an absolute path under a unit with NOTIFY_SOCKET: uwsm is not told the session is ready"
        );
        return None;
    }
    Some(program)
}

pub fn uwsm_finalize(uwsm: &Path, socket: &str, x_display: Option<u32>) -> Command {
    let mut command = Command::new(uwsm);
    command.args(["finalize", "XDG_CURRENT_DESKTOP"]);
    as_client(command, socket, x_display)
}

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
        eprintln!(
            "lince-interface: uwsm was not told the session is ready: no thread for it ({e})"
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_inherits_neither_the_hosts_authority_nor_its_token_nor_its_compositors_sockets() {
        for command in [
            super::program("true", "wayland-9", Some(3)),
            super::direct("true", &[], None, "wayland-9", None),
        ] {
            for name in super::INHERITED_ONLY {
                assert!(
                    command.get_envs().any(|(k, v)| k == name && v.is_none()),
                    "{name} is removed"
                );
            }
            assert!(command.get_envs().any(|(k, v)| k == "XDG_CURRENT_DESKTOP"
                && v == Some(std::ffi::OsStr::new(super::DESKTOP))));
        }
    }

    #[test]
    fn uwsm_is_told_the_sessions_desktop_on_its_socket_and_xwaylands_display() {
        let command = super::uwsm_finalize(
            std::path::Path::new("/run/current-system/sw/bin/uwsm"),
            "wayland-1",
            Some(0),
        );
        assert_eq!(command.get_program(), "/run/current-system/sw/bin/uwsm");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["finalize", "XDG_CURRENT_DESKTOP"]
        );
        let env = |name: &str| {
            command
                .get_envs()
                .find(|(k, _)| *k == name)
                .and_then(|(_, v)| v)
        };
        assert_eq!(
            env("WAYLAND_DISPLAY"),
            Some(std::ffi::OsStr::new("wayland-1"))
        );
        assert_eq!(env("DISPLAY"), Some(std::ffi::OsStr::new(":0")));
        assert_eq!(
            env("XDG_CURRENT_DESKTOP"),
            Some(std::ffi::OsStr::new(super::DESKTOP))
        );
        assert!(
            command
                .get_envs()
                .any(|(k, v)| k == "LINCE_PARK_UWSM" && v.is_none())
        );
    }
}

#[cfg(target_os = "linux")]
pub fn driver_vars() -> Vec<OsString> {
    lince_stage::gpu::driver_env::names()
        .iter()
        .map(OsString::from)
        .collect()
}
