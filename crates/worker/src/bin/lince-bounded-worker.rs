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
