//! Reads this machine's KMS resources without DRM master and prints them: connectors, modes,
//! CRTCs, planes with their `IN_FORMATS`, properties and caps (`crates/host-drm`, B5).
//!
//! Safe inside a running desktop session: it never takes master, sets a mode, commits or forces
//! a connector probe, and it opens no input device.
//!
//! `drm-probe [--json FILE] [/dev/dri/cardN …]`. Without a node it reads every card node.

use lince_host_drm::kms::probe::{card_nodes, probe, summary, without_identity};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut json: Option<PathBuf> = None;
    let mut nodes: Vec<PathBuf> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" => match args.next() {
                Some(p) => json = Some(PathBuf::from(p)),
                None => {
                    eprintln!("drm-probe: --json needs a file");
                    return ExitCode::from(2);
                }
            },
            "-h" | "--help" => {
                println!(
                    "drm-probe [--json FILE] [/dev/dri/cardN …]: reads KMS resources without DRM master"
                );
                return ExitCode::SUCCESS;
            }
            _ => nodes.push(PathBuf::from(a)),
        }
    }
    if nodes.is_empty() {
        nodes = card_nodes();
    }
    let mut snapshots = Vec::new();
    let mut failed = false;
    for path in &nodes {
        match probe(path) {
            Ok((snap, node)) => {
                print!("{}", summary(path, node, &snap));
                snapshots.push(serde_json::json!({ "path": path.display().to_string(), "node": [node.0, node.1], "snapshot": without_identity(&snap) }));
            }
            Err(e) => {
                eprintln!("drm-probe: {}: {e}", path.display());
                failed = true;
            }
        }
    }
    if let Some(file) = json {
        let text =
            serde_json::to_string_pretty(&serde_json::Value::Array(snapshots)).unwrap_or_default();
        if let Err(e) = std::fs::write(&file, text) {
            eprintln!("drm-probe: cannot write {}: {e}", file.display());
            return ExitCode::FAILURE;
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
