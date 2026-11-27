//! Programs launched from lince-next onto the Stage's socket (the window's `--program`).
//!
//! A program runs as the user configured it, not with the Stage's own settings: render's DR-79
//! sets the GPU driver's `ANV_DEBUG=no-slab` in this process's environment at start (`main`), and
//! [`program`] takes it out of every program's environment again (a value the user had set is
//! inherited as usual). The Stage's start-up re-exec does the same (`main`), so the restarted
//! process sets it itself and still knows it is its own. This file has no other dependency on the
//! crate: `tests/driver_env.rs` builds it into a one-threaded process of its own, where the real
//! `set_for_process` runs.

use std::ffi::OsString;
use std::process::{Command, Stdio};

/// The command that starts `line` with `sh -c` as a client of the Stage's Wayland socket
/// `socket` (and of Xwayland's display `x_display` when it runs; otherwise it finds no X server),
/// with its toolkits asked for Wayland, against its own libraries (not the development shell's),
/// with no standard input, and without the Stage's driver settings.
pub fn program(line: &str, socket: &str, x_display: Option<u32>) -> Command {
    let mut command = Command::new("sh");
    match x_display {
        Some(d) => command.env("DISPLAY", format!(":{d}")),
        None => command.env_remove("DISPLAY"),
    };
    command
        .arg("-c")
        .arg(line)
        .env_remove("LD_LIBRARY_PATH")
        .env("WAYLAND_DISPLAY", socket)
        .env("GDK_BACKEND", "wayland")
        .env("QT_QPA_PLATFORM", "wayland")
        .env("SDL_VIDEODRIVER", "wayland")
        .stdin(Stdio::null());
    lince_stage::gpu::driver_env::remove_from(&mut command);
    command
}

/// The variables the Stage set in this process for its GPU driver (none of the user's): for a
/// launcher that builds no `std::process::Command` (a terminal session's program on its
/// pseudo-terminal, `adapter::terminal`).
pub fn driver_vars() -> Vec<OsString> {
    lince_stage::gpu::driver_env::names().iter().map(OsString::from).collect()
}
