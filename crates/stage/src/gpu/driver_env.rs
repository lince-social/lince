//! The GPU driver's settings the Stage asks for through the process environment (render's DR-79).
//!
//! A driver-specific tuning: Mesa reads some of its settings only from the environment, when a
//! device is created. The Stage wants one of them:
//!
//! - **`ANV_DEBUG=no-slab`** (Intel's Vulkan driver, Mesa's debug option). With ANV's slab
//!   allocator, every batch buffer a frame chains is a slab entry that is mapped when it is taken
//!   and unmapped when it is given back (`I915_GEM_MMAP_OFFSET`, `mmap` of the slab, `munmap` of
//!   the rest, and `munmap` again later), because a command buffer keeps only its first batch
//!   buffer across a reset: in H1 four mappings and eight unmappings a frame, 0.12 ms of a frame's
//!   recording. Without it, batch buffers are plain buffer objects that ANV's pool keeps mapped,
//!   and the driver's own memory falls from 37.5 to 20.2 MiB in H1 (its slabs: 2 MiB and more per
//!   size class, kept after a free). The cost: every small buffer object of the driver's is one
//!   more in each execbuffer's list (+0.01 ms a submit in H1, +0.13 ms with 200 pictures).
//!
//! Harmless on other drivers, which do not read the variable; a Mesa version that drops the
//! option returns to ANV's defaults and nothing breaks. The owner's own setting always wins: a
//! variable the environment already has is left as it is (`ANV_DEBUG=` with no value keeps ANV's
//! defaults).
//!
//! The environment can only be written safely while the process has one thread, so the program
//! that embeds the Stage calls [`set_for_process`] first thing in `main` (lince-interface, the proof),
//! and it refuses when the process has more. Programs launched from that process get the
//! environment the user gave, not the Stage's settings: [`remove_from`] on every `Command`.

use std::sync::OnceLock;

/// The settings, as (variable, value).
const SETTINGS: [(&str, &str); 1] = [("ANV_DEBUG", "no-slab")];

/// The variables [`set_for_process`] set (those the environment did not have).
static SET: OnceLock<Vec<&'static str>> = OnceLock::new();

/// Why [`set_for_process`] set nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSet {
    /// The process has more than one thread (or `/proc/self/task` cannot say): another thread
    /// may be reading the environment.
    Threads(Option<usize>),
}

/// The process's threads now, from `/proc/self/task`.
fn threads() -> Option<usize> {
    Some(std::fs::read_dir("/proc/self/task").ok()?.count())
}

/// Sets the Stage's driver settings in the process environment, each unless the environment
/// already has the variable. Only while the process has one thread — writing the environment
/// while another thread may read it is undefined behaviour in C's `getenv` — so call it at the
/// start of `main`; with more threads it sets nothing and says so. Later calls do nothing.
pub fn set_for_process() -> Result<(), NotSet> {
    if SET.get().is_some() {
        return Ok(());
    }
    match threads() {
        Some(1) => {}
        n => return Err(NotSet::Threads(n)),
    }
    SET.get_or_init(|| {
        let mut set = Vec::new();
        for (name, value) in SETTINGS {
            if std::env::var_os(name).is_none() {
                // SAFETY: the process has one thread (checked just above, in this thread, which
                // spawns none in between), so nothing reads the environment concurrently.
                unsafe { std::env::set_var(name, value) };
                set.push(name);
            }
        }
        set
    });
    Ok(())
}

/// The variables the Stage set in this process ([`set_for_process`]); none of the user's. Every
/// spawner removes them from the environment of what it launches, however it describes that
/// environment (a terminal's `PtyCommand` takes `(name, None)` pairs).
pub fn names() -> &'static [&'static str] {
    SET.get().map(Vec::as_slice).unwrap_or_default()
}

/// Takes the Stage's own driver settings out of a program's environment, so a program launched
/// from the Stage's process runs with the driver as the user configured it. A setting the user
/// made is inherited as usual.
pub fn remove_from(cmd: &mut std::process::Command) {
    for name in names() {
        cmd.env_remove(name);
    }
}

/// The settings in effect for this process's driver, for records: each variable the Stage
/// knows with its value now (`None` when unset).
pub fn in_effect() -> Vec<(&'static str, Option<String>)> {
    SETTINGS.iter().map(|&(name, _)| (name, std::env::var(name).ok())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_set_while_other_threads_run_and_a_launched_program_never_inherits_it() {
        // A test binary has more than one thread: the environment is left alone.
        let other = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(200)));
        assert!(matches!(set_for_process(), Err(NotSet::Threads(Some(n))) if n > 1), "refused with threads");
        other.join().expect("thread");
        // As a process that set it would have: the variable, inherited by a program it launches
        // (here given to the command, as inheritance would), is taken out of that program's
        // environment; another of the user's variables is kept.
        let _ = SET.set(vec!["ANV_DEBUG"]);
        assert_eq!(names(), ["ANV_DEBUG"], "what the Stage set, for spawners without a `Command`");
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo ${ANV_DEBUG-unset} ${OTHER-unset}"]).env("ANV_DEBUG", "no-slab").env("OTHER", "kept");
        remove_from(&mut cmd);
        let out = cmd.output().expect("a launched program");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "unset kept", "the launched program's environment");
        assert_eq!(in_effect().len(), SETTINGS.len());
    }
}
