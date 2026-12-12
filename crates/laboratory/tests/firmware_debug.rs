//! Exercise the real pipe protocol and its confined RV32I worker.
use lince_laboratory::firmware_mcu::{fixture, image_hash};
use std::io::Write;
use std::process::{Command, Stdio};

fn packet(body: &str) -> String {
    let sum = body.bytes().fold(0u8, u8::wrapping_add);
    format!("${body}#{sum:02x}")
}

#[test]
fn debugger_steps_then_stops_before_the_requested_instruction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gpio.elf");
    let image = fixture();
    std::fs::write(&path, &image).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lince-firmware-debug"))
        .arg(path)
        .arg(image_hash(&image))
        .arg("high")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut expected = String::new();
    for (cmd, reply) in [
        ("?", "S05"),
        ("p20", "00000042"),
        ("m42000000,4", "b7400060"),
        ("s", "S05"),
        ("p20", "04000042"),
        ("p1", "00400060"),
        ("Z0,42000010,4", "OK"),
        ("c", "S05"),
        ("p20", "10000042"),
        ("p3", "08000000"),
        ("z0,42000010,4", "OK"),
        ("R00", "S05"),
        ("p20", "00000042"),
        ("p3", "00000000"),
        ("D", "OK"),
    ] {
        input.write_all(packet(cmd).as_bytes()).unwrap();
        expected.push('+');
        expected.push_str(&packet(reply));
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}
