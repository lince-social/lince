// non-lean-yet
// Scope: fn dispatch, fn release.
// BeautifulRust (baseline lines):
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input.
//
// Park is Lince's one interface as the desktop session: `lince --park` and `lince --park-nested`
// start it (`lince_next::product`). What validated the Park this replaced (`validate`, `control`,
// `showoff`, `screenshot` and the probes of `lince-park`'s examples and tests) is no longer a
// task here; `park/validation*` and `park/showoff.rs` are left on disk, unreferenced, for the
// removal of the old interface. The interface's own checks are the driver's
// (`cargo xtask test-interface`, `lince drive`).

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
                // The interface itself: its library, the development program and their tests.
                vec![
                    "check",
                    "--locked",
                    "-p",
                    "lince-next",
                    "--lib",
                    "--bins",
                    "--tests",
                ],
                // One running Lince per data directory: the claims Park and the window make.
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
        // The same session inside the running desktop, in a window: `--park-outputs N`,
        // `--park-duration N` and `-- PROGRAM ARGUMENTS` pass through.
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

fn release(arguments: &[OsString]) -> Result<()> {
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
    let target = target.ok_or("--target requires a target triple")?;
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
    let mut command = cargo_command();
    command
        .args([
            "run",
            "--release",
            "--locked",
            "--package",
            "lince",
            "--features",
            if park { "instinct,park" } else { "instinct" },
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
    )
}
