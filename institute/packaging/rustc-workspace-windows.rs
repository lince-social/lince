use std::env;
use std::process::{Command, ExitCode};

fn main() -> std::io::Result<ExitCode> {
    let mut args = env::args_os().skip(1);
    let mut rustc = Command::new(args.next().expect("Cargo must pass the path to rustc"));
    let args: Vec<_> = args.collect();
    let name = args
        .windows(2)
        .find(|pair| pair[0] == "--crate-name")
        .map(|pair| &pair[1]);
    rustc.args(&args);
    if let Some(name) = name {
        rustc.env("RUSTC_BOOTSTRAP", name);
        rustc.arg("-Zhigher-ranked-assumptions=yes");
    }
    let status = rustc.status()?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
