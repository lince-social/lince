//! The reviewed OpenROAD and OpenSTA invocations (Ailuros 23 Silicon).
//!
//! | Capability | Arguments |
//! | --- | --- |
//! | `openroad.flow` | `-no_init -exit <script>` |
//! | `opensta.timing` | `-no_init -exit <script>` |
//!
//! `-no_init` is not decoration: without it both tools read an initialisation file from the home
//! directory on start, which is exactly the "never execute a command, plugin, build script or
//! model on open" the Authoring Record refuses. `-exit` stops either tool from waiting at a
//! prompt inside a confined worker with no terminal.
//!
//! **The script is a declared input, the reports are declared outputs.** Everything the flow
//! reads — the netlist, the technology and cell LEF, the Liberty timing libraries, the SDC
//! constraints, the corner definitions — is a named input handle, so a run with a library
//! missing is refused by name before dispatch rather than producing a report that quietly
//! covered fewer corners.
//!
//! **The process kit, the libraries, the rules and the corners are separate rights items.** A
//! readable LEF, DEF, Liberty, SPEF or GDSII file can carry restricted data, and an open kit can
//! still have qualification limits. [`restricted_inputs`] names which members of a prepared
//! invocation are restricted, so a restricted input can never silently enter a shared package or
//! support an independent release: the caller asks before it packages anything, and the answer
//! comes from the declared roles, not from a guess about a file's contents.

use std::path::{Path, PathBuf};

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Invocation, Redistribute, Rights, STDERR, STDOUT, supported, text};

/// What either tool opens besides its inputs: its own Tcl distribution and the data its
/// installation ships. `-no_init` already stops both from reading an initialisation file from the
/// home directory, and no home directory is readable here either.
const RUNTIME: &[&str] = &[
    "/usr/share/openroad",
    "/usr/share/sta",
    "/usr/share/tcl8.6",
    "/usr/share/tcltk",
    "/usr/lib/tcl8.6",
];

/// Tcl loads its core library of scripts at startup. A Nix build puts it beside
/// the selected ELF dependency, outside the distribution's usual runtime paths.
/// Permit only the matching library directory of that immutable store entry.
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

/// The notes both adapters carry: one line per rights item a reviewer must open separately.
const NOTES: &str = "a process kit, standard cell library, memory block, timing data, rule deck \
                     and foundry agreement each need review";

/// The input roles whose bytes are restricted until a rights review says otherwise. A member in
/// this list never travels in a shared package on the strength of the design's own licence.
pub const RESTRICTED: [&str; 6] = [
    "liberty",
    "tech_lef",
    "cell_lef",
    "rules",
    "corners",
    "spef",
];

/// `openroad -no_init -exit <script>`.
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

/// `sta -no_init -exit <script>`.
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

/// The declared input roles of `inv` whose bytes are restricted. An empty answer means the whole
/// prepared set may be considered for sharing; anything named here must be withheld, or carried
/// only under a recorded decision on its own terms.
pub fn restricted_inputs(inv: &Invocation) -> Vec<String> {
    inv.names()
        .iter()
        .copied()
        .filter(|name| RESTRICTED.contains(name))
        .map(|name| name.to_string())
        .collect()
}

/// A routed DEF names its design and closes its component and net sections; a flow report is text.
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

/// A timing report must say which corner it covers and must not leave a required path
/// unconstrained: the Record rejects a timing pass with unconstrained required paths, so an
/// unconstrained path is a malformed report rather than a quiet success.
fn validate_timing(name: &str, bytes: &[u8]) -> Result<(), String> {
    text(name, bytes)?;
    let body = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    let lowered = body.to_ascii_lowercase();
    if !lowered.contains("corner") {
        return Err(format!("{name} names no corner"));
    }
    if lowered.contains("unconstrained") {
        // A failed worker cannot publish its report. Retain the bounded
        // check_setup diagnostic and pin locations for the editor.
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
