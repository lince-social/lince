//! Ailuros 13 and 14: `lince bounded-tool` is the confining shim of a reviewed tool — the program
//! the reference ngspice run and the firmware chain start again — never Lince itself. Started
//! without the channel only the worker launcher gives it, the shim's own refusal must answer.

#![cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]

use std::process::{Command, Stdio};

#[test]
fn bounded_tool_is_answered_by_the_confining_shim() {
    let output = Command::new(env!("CARGO_BIN_EXE_lince"))
        .arg("bounded-tool")
        .stdin(Stdio::null())
        .output()
        .expect("the program starts");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{said}");
    assert!(
        said.contains("bounded-tool: started without its channel"),
        "the shim answered, not Lince: {said}"
    );
}
