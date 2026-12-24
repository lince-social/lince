use std::process::{Command, Stdio};

#[test]
fn bounded_tool_is_answered_by_the_confining_shim() {
    assert_eq!(lince_worker::TOOL_COMMAND, "bounded-tool");
    let output = Command::new(env!("CARGO_BIN_EXE_lince-interface"))
        .arg(lince_worker::TOOL_COMMAND)
        .stdin(Stdio::null())
        .output()
        .expect("the program starts");
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(64), "{said}");
    assert!(
        said.contains("bounded-tool: started without its channel"),
        "the shim answered, not the interface: {said}"
    );
}
