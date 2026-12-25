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
            _ => return Err("Use cargo xtask park release --target TARGET [--headless]".into()),
        }
    }
    let host;
    let target = match target {
        Some(target) => target,
        None => {
            let output = std::process::Command::new("rustc")
                .arg("-vV")
                .output()
                .map_err(|error| error.to_string())?;
            host = OsString::from(
                std::str::from_utf8(&output.stdout)
                    .map_err(|error| error.to_string())?
                    .lines()
                    .find_map(|line| line.strip_prefix("host: "))
                    .ok_or("rustc did not report its host target")?,
            );
            &host
        }
    };
    let park = !headless && target.to_string_lossy().ends_with("-linux-gnu");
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
    command
        .args([
            "run",
            "--release",
            "--locked",
            "--package",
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
        .arg("--timings");
    if headless {
        command.arg("--no-default-features");
    }
    checked(
        command
            .args(["--", "--build-info"])
            .env("LINCE_REVISION", revision)
            .env("RUST_MIN_STACK", "33554432"),
    )?;
    released_kernel(target)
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
    let beside = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "target".into())
        .join(target)
        .join("release")
        .join(&program);
    std::fs::copy(&built, &beside).map_err(|error| {
        format!(
            "could not place {} beside the application at {}: {error}",
            built.display(),
            beside.display()
        )
    })?;
    Ok(())
}
