#![cfg(target_os = "linux")]

use std::process::Command;

#[test]
fn laboratory_checks_grid_live_window_and_screenshot_keys() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let report = root.join("report.json");
    let content = root.join("content");
    std::fs::create_dir(&content).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_lince-interface"))
        .args(["drive", "--suite", "3d", "--limit", "90", "--report"])
        .arg(&report)
        .env("HOME", root)
        .env("TMPDIR", root)
        .env("XDG_RUNTIME_DIR", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("LINCE_CONTENT", content)
        .env_remove("LINCE_DATA_DIR")
        .env_remove("LINCE_INTERFACE_DATA")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value =
        serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    assert_eq!(result["host"], "headless");
    assert_eq!(result["passed"], 1);
    assert!(
        result["cases"][0]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| {
                step["detail"]["window_frames"] == 8
                    && step["detail"]["screenshots"] == serde_json::json!(["Print", "Ctrl+Print"])
            })
    );
}
