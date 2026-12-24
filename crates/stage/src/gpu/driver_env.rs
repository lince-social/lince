use std::sync::OnceLock;

const SETTINGS: [(&str, &str); 1] = [("ANV_DEBUG", "no-slab")];

static SET: OnceLock<Vec<&'static str>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSet {
    Threads(Option<usize>),
}

fn threads() -> Option<usize> {
    Some(std::fs::read_dir("/proc/self/task").ok()?.count())
}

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

pub fn names() -> &'static [&'static str] {
    SET.get().map(Vec::as_slice).unwrap_or_default()
}

pub fn remove_from(cmd: &mut std::process::Command) {
    for name in names() {
        cmd.env_remove(name);
    }
}

pub fn in_effect() -> Vec<(&'static str, Option<String>)> {
    SETTINGS
        .iter()
        .map(|&(name, _)| (name, std::env::var(name).ok()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_set_while_other_threads_run_and_a_launched_program_never_inherits_it() {
        let other =
            std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(200)));
        assert!(
            matches!(set_for_process(), Err(NotSet::Threads(Some(n))) if n > 1),
            "refused with threads"
        );
        other.join().expect("thread");
        let _ = SET.set(vec!["ANV_DEBUG"]);
        assert_eq!(
            names(),
            ["ANV_DEBUG"],
            "what the Stage set, for spawners without a `Command`"
        );
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo ${ANV_DEBUG-unset} ${OTHER-unset}"])
            .env("ANV_DEBUG", "no-slab")
            .env("OTHER", "kept");
        remove_from(&mut cmd);
        let out = cmd.output().expect("a launched program");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "unset kept",
            "the launched program's environment"
        );
        assert_eq!(in_effect().len(), SETTINGS.len());
    }
}
