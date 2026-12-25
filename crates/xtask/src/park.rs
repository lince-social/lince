use std::ffi::OsString;

use super::{Result, cargo_command, checked};

pub fn dispatch(arguments: &[OsString]) -> Result<()> {
    match arguments.first().and_then(|argument| argument.to_str()) {
        Some("release") => release(&arguments[1..]),
        Some("ci") if arguments.len() == 1 => {
            for arguments in [
                vec!["check", "--locked", "-p", "lince", "--features", "park"],
                vec!["check", "--locked", "-p", "lince"],
                vec![
                    "check",
                    "--locked",
                    "-p",
                    "lince",
                    "--no-default-features",
                    "--features",
                    "instinct",
                ],
                vec![
                    "check",
                    "--locked",
                    "-p",
                    "lince-interface",
                    "--lib",
                    "--bins",
                    "--tests",
                ],
                vec![
                    "test",
                    "--locked",
                    "-p",
                    "lince-utils",
                    "--lib",
                    "instance::",
                ],
            ] {
                checked(
                    cargo_command()
                        .args(arguments)
                        .env("RUST_MIN_STACK", "33554432"),
                )?;
            }
            Ok(())
        }
        Some("session") => {
            let mut command = cargo_command();
            command.args([
                "run",
                "--locked",
                "-p",
                "lince",
                "--features",
                "park",
                "--",
                "--park",
            ]);
            command.args(&arguments[1..]);
            checked(&mut command)
        }
        Some("nested") => {
            let mut command = cargo_command();
            command.args([
                "run",
                "--locked",
                "-p",
                "lince",
                "--features",
                "park",
                "--",
                "--park-nested",
            ]);
            command.args(&arguments[1..]);
            checked(&mut command)
        }
        None | Some("help" | "--help" | "-h") => {
            println!("cargo xtask park <session|nested|ci|release>");
            println!(
                "session runs Lince as the desktop session on the displays themselves (from a free virtual terminal); nested runs the same session in a window inside the current desktop."
            );
            println!(
                "Both take Lince's own options; nested also takes --park-outputs N, --park-duration N and -- PROGRAM ARGUMENTS."
            );
            println!(
                "Use park ci for compiler checks and the instance-claim tests without a desktop session."
            );
            println!(
                "The interface's cases run with cargo xtask test-interface (the driver; a temporary Cell per case)."
            );
            Ok(())
        }
        _ => Err("unknown Park task; use cargo xtask park help".into()),
    }
}

pub(super) fn release(arguments: &[OsString]) -> Result<()> {
    let mut target = None;
    let mut headless = false;
    let mut cached = false;
    let mut desktop_only = false;
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--target") if target.is_none() => {
                target = Some(
                    arguments
                        .next()
                        .ok_or("--target requires a target triple")?,
                );
            }
            Some("--headless") if !headless => headless = true,
            Some("--desktop-only") if !desktop_only => desktop_only = true,
            Some("--cached") if !cached => cached = true,
            _ => return Err("Use cargo xtask release [--target TARGET] [--headless] [--desktop-only] [--cached]".into()),
        }
    }
    if headless && (desktop_only || cached) {
        return Err("The desktop build options require the interface".into());
    }
    let host = OsString::from(rustc_print("host-tuple")?);
    let target = target.unwrap_or(&host);
    let park = !headless && target.to_string_lossy().ends_with("-linux-gnu");
    if cached && (target != &host || !park) {
        return Err("Cached linking requires a native GNU/Linux build".into());
    }
    let revision = match std::env::var("LINCE_REVISION") {
        Ok(revision) if !revision.trim().is_empty() => revision,
        _ => {
            let output = std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .map_err(|error| error.to_string())?;
            if !output.status.success() {
                return Err("Set LINCE_REVISION when releasing outside a Git checkout".into());
            }
            String::from_utf8(output.stdout)
                .map_err(|error| error.to_string())?
                .trim()
                .to_owned()
        }
    };
    let mut command = release_command();
    let operation = match (cached, desktop_only) {
        (true, _) => "rustc",
        (false, true) => "build",
        (false, false) => "run",
    };
    command
        .args([
            operation,
            "--release",
            "--locked",
            "--package",
            "lince",
            "--bin",
            "lince",
            "--features",
            if park {
                "instinct,park,facade"
            } else {
                "instinct"
            },
            "--target",
        ])
        .arg(target)
        .arg("--timings")
        .env("LINCE_REVISION", revision)
        .env("RUST_MIN_STACK", "33554432");
    if headless {
        command.arg("--no-default-features");
    }
    if cached {
        cached_link(&mut command, target)?;
    } else if !desktop_only {
        command.args(["--", "--build-info"]);
    }
    checked(&mut command)?;
    if desktop_only {
        return Ok(());
    }
    if cached {
        checked(std::process::Command::new(release_dir(target).join("lince")).arg("--build-info"))?;
    }
    released_kernel(target)
}

fn rustc_print(what: &str) -> Result<String> {
    let output = std::process::Command::new("rustc")
        .args(["--print", what])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!("rustc could not report {what}"));
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|e| e.to_string())?
        .trim()
        .into())
}

fn release_dir(target: &OsString) -> std::path::PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "target".into())
        .join(target)
        .join("release")
}

#[cfg(not(target_os = "linux"))]
fn cached_link(_: &mut std::process::Command, _: &OsString) -> Result<()> {
    Err("Cached linking requires a native Linux build".into())
}

#[cfg(target_os = "linux")]
fn cached_link(command: &mut std::process::Command, target: &OsString) -> Result<()> {
    use std::{
        fs,
        os::unix::fs::symlink,
        path::PathBuf,
        process::{Command, Stdio},
    };

    let lld = PathBuf::from(rustc_print("sysroot")?)
        .join("lib/rustlib")
        .join(target)
        .join("bin/rust-lld");
    let cache =
        std::path::absolute(release_dir(target).join("thinlto")).map_err(|e| e.to_string())?;
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let linker = cache.join("ld.lld");
    if fs::read_link(&linker).as_ref().ok() != Some(&lld) {
        if linker.is_symlink() {
            fs::remove_file(&linker).map_err(|e| e.to_string())?;
        }
        symlink(&lld, &linker).map_err(|e| e.to_string())?;
    }
    for program in [std::path::Path::new("clang"), &linker] {
        checked(Command::new(program).arg("--version").stdout(Stdio::null()))?;
    }
    let jobs = std::thread::available_parallelism().map_err(|e| e.to_string())?;
    cache_arguments(command, &cache, jobs.get());
    Ok(())
}

#[cfg(target_os = "linux")]
fn cache_arguments(command: &mut std::process::Command, cache: &std::path::Path, jobs: usize) {
    command
        .env("CARGO_PROFILE_RELEASE_LTO", "thin")
        .args(["--", "-Clinker-plugin-lto", "-Clinker=clang"])
        .arg(format!(
            "-Clink-arg=--ld-path={}",
            cache.join("ld.lld").display()
        ))
        .arg(format!(
            "-Clink-arg=-Wl,--thinlto-cache-dir={}",
            cache.display()
        ))
        .arg("-Clink-arg=-Wl,--lto-O3")
        .arg("-Clink-arg=-Wl,--lto-CGO3")
        .arg(format!("-Clink-arg=-Wl,--thinlto-jobs={jobs}"));
}

fn release_command() -> std::process::Command {
    let mut command = cargo_command();
    if std::env::var_os("CARGO_PROFILE_RELEASE_LTO").is_none() {
        command.env("CARGO_PROFILE_RELEASE_LTO", "thin");
    }
    command
}

const RELEASED_KERNEL: &str = "brepkit";

fn released_kernel(target: &OsString) -> Result<()> {
    let program = format!("lince-cad-{RELEASED_KERNEL}");
    let mut command = release_command();
    command
        .args(["build", "--locked", "--release", "--manifest-path"])
        .arg(format!(
            "crates/laboratory/cad-workers/{RELEASED_KERNEL}/Cargo.toml"
        ))
        .arg("--target")
        .arg(target)
        .args(["--target-dir", "target/cad"]);
    checked(&mut command)?;
    let built = std::path::Path::new("target/cad")
        .join(target)
        .join("release")
        .join(&program);
    let beside = release_dir(target).join(&program);
    std::fs::copy(&built, &beside).map_err(|error| {
        format!(
            "could not place {} beside the application at {}: {error}",
            built.display(),
            beside.display()
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_conflicting_desktop_options() {
        for option in ["--cached", "--desktop-only"] {
            let error = release(&["--headless".into(), option.into()]).unwrap_err();
            assert!(error.contains("require the interface"));
            let error = release(&[option.into(), option.into()]).unwrap_err();
            assert!(error.contains("Use cargo xtask release"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cached_link_flags_apply_only_to_the_final_binary() {
        let mut command = std::process::Command::new("cargo");
        command.args(["rustc", "--release", "--bin", "lince"]);
        cache_arguments(&mut command, std::path::Path::new("target/test cache"), 3);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert_eq!(&args[..5], &["rustc", "--release", "--bin", "lince", "--"]);
        assert!(args.contains(&"-Clinker-plugin-lto"));
        assert!(args.contains(&"-Clink-arg=-Wl,--thinlto-cache-dir=target/test cache"));
        assert!(args.contains(&"-Clink-arg=-Wl,--lto-O3"));
        assert!(args.contains(&"-Clink-arg=-Wl,--lto-CGO3"));
        assert!(args.contains(&"-Clink-arg=-Wl,--thinlto-jobs=3"));
        let env: Vec<_> = command.get_envs().collect();
        assert_eq!(
            env,
            [("CARGO_PROFILE_RELEASE_LTO".as_ref(), Some("thin".as_ref()))]
        );
    }
}
