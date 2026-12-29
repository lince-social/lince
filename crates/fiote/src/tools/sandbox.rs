use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use crate::config::ProjectScope;

pub(super) const UNAVAILABLE: &str = "Cannot isolate the command. Install bubblewrap and enable unprivileged user namespaces for it, or use the folder's file tools.";

pub(crate) struct Sandbox {
    pub(crate) launcher: PathBuf,
    pub(crate) arguments: Vec<OsString>,
}

#[cfg(not(target_os = "linux"))]
impl Sandbox {
    pub(crate) fn new(_: &Path, _: ProjectScope, _: Option<&Path>) -> Result<Self, String> {
        Err("Isolated commands require Linux with bubblewrap. Use the folder's file tools.".into())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{env, fs, os::unix::fs::MetadataExt};

    const CHECK: &str = r#"set -eu
while [ "$1" != -- ]; do
    [ "$(/usr/bin/stat -Lc '%d:%i' -- "$1")" = "$2" ] || { echo 'A granted folder or executable changed. Select it again.' >&2; exit 126; }
    shift 2
done
shift
exec "$@""#;

    fn nix_store(path: &Path) -> bool {
        path.is_absolute()
            && path.parent() == Some(Path::new("/nix/store"))
            && path.file_name().is_some()
    }

    fn launcher() -> Result<PathBuf, String> {
        if let Some(path) = env::var_os("LINCE_FIOTE_BWRAP")
            .or_else(|| option_env!("LINCE_FIOTE_BWRAP").map(OsString::from))
        {
            let program = PathBuf::from(path);
            if let Some(package) = program.parent().and_then(Path::parent)
                && nix_store(package)
                && program == package.join("bin/bwrap")
                && program.is_file()
            {
                return Ok(program);
            }
        }
        [
            "/usr/bin/bwrap",
            "/bin/bwrap",
            "/run/current-system/sw/bin/bwrap",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|file| file.is_file())
        .ok_or_else(|| UNAVAILABLE.to_owned())
    }

    fn runtime(args: &mut Vec<OsString>) -> Result<(), String> {
        if let (Some(bin), Some(closure)) = (
            env::var_os("LINCE_FIOTE_TOOLS")
                .or_else(|| option_env!("LINCE_FIOTE_TOOLS").map(OsString::from)),
            env::var_os("LINCE_FIOTE_CLOSURE")
                .or_else(|| option_env!("LINCE_FIOTE_CLOSURE").map(OsString::from)),
        ) {
            let bin = PathBuf::from(bin);
            let closure = PathBuf::from(closure);
            if !nix_store(&bin) || !nix_store(&closure) {
                return Err("Invalid isolated tool paths.".into());
            }
            let paths = fs::read_to_string(closure.join("store-paths"))
                .map_err(|e| format!("Cannot load the isolated system tools. {e}"))?;
            for entry in paths.lines() {
                if !nix_store(Path::new(entry)) {
                    return Err("Invalid isolated tool dependency.".into());
                }
                args.extend(["--ro-bind".into(), entry.into(), entry.into()]);
            }
            for target in ["/bin", "/usr/bin"] {
                args.extend(["--symlink".into(), bin.join("bin").into(), target.into()]);
            }
        } else {
            for path in [
                "/bin",
                "/lib",
                "/lib64",
                "/usr/bin",
                "/usr/lib",
                "/usr/lib64",
                "/usr/libexec",
                "/usr/share/git-core",
                "/usr/share/locale",
                "/usr/share/zoneinfo",
            ] {
                if Path::new(path).exists() {
                    args.extend(["--ro-bind".into(), path.into(), path.into()]);
                }
            }
        }
        Ok(())
    }

    fn bind(
        args: &mut Vec<OsString>,
        checks: &mut Vec<OsString>,
        path: &Path,
        target: &Path,
        write: bool,
    ) -> Result<(), String> {
        let metadata = path.symlink_metadata().map_err(|error| error.to_string())?;
        if metadata.is_symlink() {
            return Err("Choose an existing folder or executable directly.".into());
        }
        args.extend([
            if write { "--bind" } else { "--ro-bind" }.into(),
            path.as_os_str().to_owned(),
            target.as_os_str().to_owned(),
        ]);
        checks.extend([
            target.as_os_str().to_owned(),
            format!("{}:{}", metadata.dev(), metadata.ino()).into(),
        ]);
        Ok(())
    }

    impl Sandbox {
        pub(crate) fn new(
            directory: &Path,
            scope: ProjectScope,
            agent: Option<&Path>,
        ) -> Result<Self, String> {
            let launcher = launcher()?;
            let parent = directory
                .parent()
                .filter(|_| directory.is_absolute())
                .ok_or("Choose a project folder below the filesystem root.")?;
            if [
                "/bin",
                "/usr",
                "/lib",
                "/lib64",
                "/nix",
                "/sys",
                "/proc",
                "/dev",
                "/run/fiote-agent",
                "/tmp/.fiote-home",
            ]
            .iter()
            .any(|path| directory.starts_with(path))
                || directory == Path::new("/tmp")
                || directory == Path::new("/run")
            {
                return Err("Select a project folder outside system and temporary roots.".into());
            }
            let mut arguments = [
                "--die-with-parent",
                "--new-session",
                "--unshare-user",
                "--unshare-pid",
                "--unshare-net",
                "--unshare-uts",
                "--unshare-ipc",
                "--disable-userns",
                "--cap-drop",
                "ALL",
                "--clearenv",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "--tmpfs",
                "/tmp",
                "--dir",
                "/tmp/.fiote-home",
                "--setenv",
                "HOME",
                "/tmp/.fiote-home",
                "--setenv",
                "TMPDIR",
                "/tmp",
                "--setenv",
                "PATH",
                "/usr/bin:/bin",
                "--setenv",
                "LANG",
                "C.UTF-8",
                "--setenv",
                "GIT_CONFIG_NOSYSTEM",
                "1",
                "--setenv",
                "GIT_OPTIONAL_LOCKS",
                "0",
            ]
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>();
            runtime(&mut arguments)?;
            let mut checks = Vec::new();
            if scope == ProjectScope::Bypass {
                ProjectScope::validate_sibling_parent(directory)?;
                for entry in parent.read_dir().map_err(|error| error.to_string())? {
                    let entry = entry.map_err(|error| error.to_string())?;
                    if entry.file_name().as_encoded_bytes().starts_with(b".")
                        || !entry
                            .file_type()
                            .map_err(|error| error.to_string())?
                            .is_dir()
                    {
                        continue;
                    }
                    let path = entry.path();
                    if path != directory {
                        if checks.len() >= 1024 {
                            return Err(
                                "Too many sibling folders. Choose a smaller project parent.".into(),
                            );
                        }
                        bind(&mut arguments, &mut checks, &path, &path, false)?;
                    }
                }
            }
            bind(&mut arguments, &mut checks, directory, directory, true)?;
            if let Some(agent) = agent {
                bind(
                    &mut arguments,
                    &mut checks,
                    agent,
                    Path::new("/run/fiote-agent"),
                    false,
                )?;
            }
            arguments.extend([
                "--setenv".into(),
                "GIT_CEILING_DIRECTORIES".into(),
                parent.as_os_str().to_owned(),
                "--remount-ro".into(),
                "/".into(),
                "--chdir".into(),
                directory.as_os_str().to_owned(),
                "--".into(),
                "/bin/sh".into(),
                "-c".into(),
                CHECK.into(),
                "fiote".into(),
            ]);
            arguments.extend(checks);
            arguments.push("--".into());
            if agent.is_some() {
                arguments.push("/run/fiote-agent".into());
            }
            Ok(Self {
                launcher,
                arguments,
            })
        }
    }
}
