//! The worker side on its own, for this crate's tests: the launcher starts it as
//! `lince-bounded-worker bounded-worker`. It registers one method, `reverse`, for the tests of
//! registered methods.

fn reverse(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if parameters == b"refuse" {
        return Err("asked to refuse".into());
    }
    Ok(input.iter().rev().copied().collect())
}

fn main() -> std::process::ExitCode {
    lince_worker::child::main_with(&[lince_worker::Method {
        name: "reverse",
        run: reverse,
    }])
}
