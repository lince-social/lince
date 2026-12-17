//! The worker side on its own, for this crate's tests: the launcher starts it as
//! `lince-bounded-worker bounded-worker`. It registers one method, `reverse`, for the tests of
//! registered methods.
//!
//! It answers the confining shim's argument too (`lince-bounded-worker bounded-tool`), so the
//! tests of a reviewed tool run have a shim to start; every other argument, and none at all, keeps
//! serving registered methods exactly as before.

fn reverse(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if parameters == b"refuse" {
        return Err("asked to refuse".into());
    }
    Ok(input.iter().rev().copied().collect())
}

fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some(lince_worker::TOOL_COMMAND) {
        return lince_worker::child::exec_tool();
    }
    lince_worker::child::main_with(&[lince_worker::Method {
        name: "reverse",
        run: reverse,
    }])
}
