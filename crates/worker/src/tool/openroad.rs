use std::path::{Path, PathBuf};

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Invocation, Redistribute, Rights, STDERR, STDOUT, supported, text};

const RUNTIME: &[&str] = &[
    "/usr/share/openroad",
    "/usr/share/sta",
    "/usr/share/tcl8.6",
    "/usr/share/tcltk",
    "/usr/lib/tcl8.6",
];

pub(super) fn tcl_runtime(loaded: &[PathBuf]) -> Option<PathBuf> {
    loaded.iter().find_map(|file| {
        let name = file.file_name()?.to_str()?;
        let version = name.strip_prefix("libtcl")?.strip_suffix(".so")?;
        if !matches!(version, "8.6" | "9.0") {
            return None;
        }
        let lib = file.parent()?;
        let entry = lib.parent()?;
        if lib.file_name()? != "lib" || entry.parent()? != Path::new("/nix/store")
            || !entry.file_name()?.to_str()?.contains(&format!("-tcl-{version}."))
        {
            return None;
        }
        let runtime = lib.join(format!("tcl{version}"));
        let init = runtime.join("init.tcl");
        (init.is_file() && init.canonicalize().ok()? == init).then_some(runtime)
    })
}

const NOTES: &str = "a process kit, standard cell library, memory block, timing data, rule deck \
                     and foundry agreement each need review";

pub const RESTRICTED: [&str; 6] = [
    "liberty",
    "tech_lef",
    "cell_lef",
    "rules",
    "corners",
    "spef",
];

pub const FLOW: Adapter = Adapter {
    id: "openroad.flow",
    program: "openroad",
    reviewed: &["2.0", "26Q3"],
    arguments: &[
        Arg::Word("-no_init"),
        Arg::Word("-exit"),
        Arg::Input("script"),
    ],
    inputs: &[
        "script",
        "netlist",
        "constraints",
        "tech_lef",
        "cell_lef",
        "liberty",
        "rules",
        "corners",
    ],
    needs: &[
        "the process library revision the kit declares",
        "the layer map the recipient's verification tools accept",
    ],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["route.def", "layout.v", "parasitics.spef", "flow.rpt"],
    max_output_bytes: 64 * 1024 * 1024,
    validate: validate_flow,
    diagnose: diagnose_report,
    exit_code_violations: false,
    limits: Limits::CONTINUUM,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "BSD-3-Clause",
        redistribute: Redistribute::NotBundled,
        notes: NOTES,
    },
    note: "a restricted library input never travels in a shared package on the design's own \
           licence: see restricted_inputs",
};

pub const TIMING: Adapter = Adapter {
    id: "opensta.timing",
    program: "sta",
    reviewed: &["2.7.0", "3.1.0"],
    arguments: &[
        Arg::Word("-no_init"),
        Arg::Word("-exit"),
        Arg::Input("script"),
    ],
    inputs: &[
        "script",
        "netlist",
        "constraints",
        "liberty",
        "corners",
        "spef",
    ],
    needs: &["the operating conditions each Liberty corner declares"],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["timing.rpt"],
    max_output_bytes: 64 * 1024 * 1024,
    validate: validate_timing,
    diagnose: diagnose_report,
    exit_code_violations: false,
    limits: Limits::RECONSTRUCTION,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "GPL-3.0-only",
        redistribute: Redistribute::NotBundled,
        notes: NOTES,
    },
    note: "an unconstrained required path is a malformed report, never a quiet timing pass",
};

pub fn restricted_inputs(inv: &Invocation) -> Vec<String> {
    inv.names()
        .iter()
        .copied()
        .filter(|name| RESTRICTED.contains(name))
        .map(|name| name.to_string())
        .collect()
}

fn validate_flow(name: &str, bytes: &[u8]) -> Result<(), String> {
    if matches!(name, "parasitics.spef" | "layout.v") {
        text(name, bytes)?;
        let expected = if name == "layout.v" {
            ["module ", "endmodule"]
        } else {
            ["*SPEF ", "*DESIGN "]
        };
        let src = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        if expected.iter().any(|key| !src.contains(key)) {
            return Err(format!("{name} is missing its design or format declaration"));
        }
        return Ok(());
    }
    if name == "route.def" {
        text(name, bytes)?;
        let body = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
        if !body.contains("DESIGN ") {
            return Err(format!("{name} names no design"));
        }
        if !body.contains("END DESIGN") {
            return Err(format!("{name} has no END DESIGN: it is truncated"));
        }
        return Ok(());
    }
    text(name, bytes)
}

fn validate_timing(name: &str, bytes: &[u8]) -> Result<(), String> {
    text(name, bytes)?;
    let body = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    let lowered = body.to_ascii_lowercase();
    if !lowered.contains("corner") {
        return Err(format!("{name} names no corner"));
    }
    if lowered.contains("unconstrained") {
        let detail: String = body
            .lines()
            .skip_while(|line| !line.to_ascii_lowercase().contains("unconstrained"))
            .take_while(|line| !matches!(line.trim(), "setup paths" | "hold paths"))
            .take(33)
            .flat_map(|line| line.trim().chars().chain(std::iter::once(' ')))
            .filter(|c| !c.is_control())
            .take(768)
            .collect();
        return Err(format!(
            "{name} reports an unconstrained required path. Resolve clock and IO constraints before reading timing. {}",
            detail.trim()
        ));
    }
    if !lowered.contains("slack") {
        return Err(format!("{name} reports no slack"));
    }
    Ok(())
}

fn diagnose_report(name: &str, bytes: &[u8]) -> Vec<String> {
    let Ok(body) = std::str::from_utf8(bytes) else {
        return vec![format!("{name} is not readable text")];
    };
    body.lines()
        .filter(|line| {
            let lowered = line.to_ascii_lowercase();
            lowered.contains("violated")
                || lowered.contains("slack")
                || lowered.contains("error")
                || lowered.contains("warning")
        })
        .take(64)
        .map(|line| format!("{name}: {}", line.trim()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tools_refuse_an_initialisation_file_and_name_their_restricted_inputs() {
        for adapter in [&FLOW, &TIMING] {
            assert_eq!(adapter.arguments[0], Arg::Word("-no_init"));
            assert_eq!(adapter.arguments[1], Arg::Word("-exit"));
            assert!(adapter.inputs.contains(&"script"));
            assert!(
                adapter.inputs.iter().any(|name| RESTRICTED.contains(name)),
                "{} carries restricted library data",
                adapter.id
            );
            assert_eq!(adapter.rights.notes, NOTES);
        }
        assert!(validate_timing("timing.rpt", b"corner tt slack 0.12\n").is_ok());
        let why = validate_timing("timing.rpt", b"corner tt\nWarning: 2 unconstrained endpoints\n  g1/D\n  result[3]\nsetup paths\nslack 9.0\n").unwrap_err();
        assert!(why.contains("g1/D result[3]") && !why.contains("slack 9.0"));
        assert!(
            validate_timing("timing.rpt", b"corner tt unconstrained path slack 0.1\n").is_err()
        );
    }
}
