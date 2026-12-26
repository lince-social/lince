use std::env;
use std::process::{Command, ExitCode};

fn main() -> std::io::Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    let mut rustc = Command::new(args.next().expect("Cargo must pass the path to rustc"));
    rustc.args(args);
    if let Some(name) = env::var_os("CARGO_CRATE_NAME") {
        rustc.env("RUSTC_BOOTSTRAP", &name);
        rustc.arg("-Zhigher-ranked-assumptions=yes");
        if name == "engine" {
            eprintln!("Compiling Engine with higher-ranked assumptions");
        }
    }
    let status = rustc.status()?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
