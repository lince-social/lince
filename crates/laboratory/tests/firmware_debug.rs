//! Exercise the real pipe protocol and its confined RV32I worker.
use lince_laboratory::firmware_mcu::{Capture, fixture, image_hash, run};
use lince_worker::{
    Limits,
    cgroup::{Base, Leaf},
};
use std::io::Write;
use std::process::{Command, Stdio};

fn packet(body: &str) -> String {
    let sum = body.bytes().fold(0u8, u8::wrapping_add);
    format!("${body}#{sum:02x}")
}

// The worker method itself can always be checked with the built-in fixture.
#[test]
fn step_continue_and_reset_on_the_same_image() {
    let image = fixture();
    let capture = |instructions: u32, after: u32| -> Capture {
        let request = serde_json::json!({
            "image_hash": image_hash(&image), "pin3": true,
            "instructions": instructions, "stop": [0x42000010u32], "after": after
        });
        let result = run(&image, &serde_json::to_vec(&request).unwrap()).unwrap();
        serde_json::from_slice(&result).unwrap()
    };
    let step = capture(1, 0);
    assert_eq!((step.pc, step.registers[1]), (0x42000004, 0x60004000));
    let stop = capture(4096, step.retired);
    assert_eq!((stop.pc, stop.registers[3]), (0x42000010, 8));
    assert!(!stop.halted);
    let reset = capture(0, 0);
    assert_eq!((reset.pc, reset.registers[3]), (0x42000000, 0));
}

fn process_limit_available() -> bool {
    let Ok(base) = Base::discover() else {
        return false;
    };
    let name = format!("lince-debug-check-{}", std::process::id());
    let Ok((leaf, held)) = Leaf::create(&base, &name, &Limits::EMULATOR) else {
        return false;
    };
    leaf.remove(std::time::Duration::from_secs(1)).unwrap();
    held.processes.is_kernel()
}

#[test]
fn debugger_uses_a_confined_worker_or_refuses_before_serving_packets() {
    let can_confine = process_limit_available();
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
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !can_confine {
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8(output.stderr).unwrap().trim(),
            "refused: confinement is required and these limits are not held: processes"
        );
        return;
    }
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}
