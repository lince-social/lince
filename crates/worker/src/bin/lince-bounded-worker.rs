//! The worker side on its own, for this crate's tests: the launcher starts it as
//! `lince-bounded-worker bounded-worker`.

fn main() -> std::process::ExitCode {
    lince_worker::child::main()
}
