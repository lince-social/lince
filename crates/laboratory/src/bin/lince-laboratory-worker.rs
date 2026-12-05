//! A worker program with the laboratory's methods, for this crate's tests: the launcher starts
//! it as `lince-laboratory-worker bounded-worker`.

fn main() -> std::process::ExitCode {
    lince_worker::child::main_with(lince_laboratory::METHODS)
}
