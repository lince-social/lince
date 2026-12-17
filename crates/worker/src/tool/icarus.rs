//! The reviewed Icarus Verilog invocations (Ailuros 22 Logic): **simulation only**.
//!
//! Two capabilities, from the Record's own commands:
//!
//! | Capability | Arguments |
//! | --- | --- |
//! | `icarus.compile` | `-g2012 -s tb -o <vvp> <source> <testbench>` |
//! | `icarus.simulate` | `<vvp>` |
//!
//! **Simulation and synthesis stay separate capabilities.** This file provides simulation and
//! nothing else. "Verify that a missing synthesis provider leaves the simulation evidence
//! readable and the hardware claim open" only means anything if the two cannot be confused: an
//! Icarus run says the design behaves as the reference says, and says nothing about gates, area,
//! timing or an FPGA. A synthesis adapter is a separate reviewed invocation with its own
//! provider, its own rights review and its own evidence, and it is deliberately absent here.
//!
//! The testbench is compiled with the design and simulated; only the design is ever synthesized,
//! which is why `source` and `testbench` are separate declared handles rather than one list.
//!
//! **The trace is validated before adoption.** `icarus.simulate` declares `pixels.vcd`, checked
//! as a VCD header with a timescale and an `$enddefinitions` marker. The testbench writes it
//! through `$dumpfile` into its working directory, which is now the staging folder the launcher
//! makes, confines the tool to and adopts from — so a relative `$dumpfile` name lands exactly
//! where the declared output is collected, and nowhere else is writable.
//!
//! **Both programs start other programs.** `iverilog` runs its own preprocessor and code
//! generator, and `vvp` loads the VPI modules of the same installation, so
//! [`Adapter::runtime`](crate::tool::Adapter::runtime) names that installation's library tree by
//! path: the shim grants read **and execute** over it and over nothing else. A tree this host
//! does not have is not granted, and the tool then fails to start rather than running
//! half-confined.

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, supported, text};

/// Where an Icarus installation keeps `ivlpp`, `ivl`, the VPI modules and the system include
/// files. Read and execute: `iverilog` execs the first two.
const RUNTIME: &[&str] = &[
    "/usr/lib/ivl",
    "/usr/lib64/ivl",
    "/usr/local/lib/ivl",
    "/usr/include/iverilog",
];

const RIGHTS: Rights = Rights {
    licence: "GPL-2.0-or-later",
    redistribute: Redistribute::NotBundled,
    notes: "Icarus Verilog is distributed under the GNU GPL; running it imposes no licence on an \
            original SystemVerilog design, while redistributing the tool or integrating its code \
            are separate decisions; the accepted language subset differs per backend and is \
            itself a thing to verify, and a licensed IP block or a vendor programming tool would \
            introduce a dependency this entry does not cover",
};

/// `iverilog -g2012 -s tb -o <vvp> <source> <testbench>`.
pub const COMPILE: Adapter = Adapter {
    id: "icarus.compile",
    program: "iverilog",
    reviewed: &["12.0", "13.0"],
    arguments: &[
        Arg::Word("-g2012"),
        Arg::Word("-s"),
        Arg::Word("tb"),
        Arg::Word("-o"),
        Arg::Output("design.vvp"),
        Arg::Input("source"),
        Arg::Input("testbench"),
    ],
    inputs: &["source", "testbench"],
    needs: &["the Icarus system task and VPI modules its own installation ships"],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["design.vvp"],
    max_output_bytes: 16 * 1024 * 1024,
    validate: validate_vvp,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits::CAD_KERNEL,
    requirement: Requirement::Confined,
    rights: RIGHTS,
    note: "it compiles only; a synthesis capability is a separate reviewed invocation",
};

/// `vvp <vvp>`.
pub const SIMULATE: Adapter = Adapter {
    id: "icarus.simulate",
    program: "vvp",
    reviewed: &["12.0", "13.0"],
    arguments: &[Arg::Input("design.vvp")],
    inputs: &["design.vvp"],
    needs: &["the Icarus system task and VPI modules its own installation ships"],
    runtime: RUNTIME,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["pixels.vcd"],
    max_output_bytes: 64 * 1024 * 1024,
    validate: validate_vcd,
    diagnose: diagnose_vcd,
    exit_code_violations: false,
    limits: Limits::LABORATORY,
    requirement: Requirement::Confined,
    rights: RIGHTS,
    note: "the testbench's `$dumpfile` writes into the staging folder the launcher adopts from, \
           which is the only writable directory it has",
};

/// A compiled `vvp` program begins with its own interpreter line and version record.
fn validate_vvp(name: &str, bytes: &[u8]) -> Result<(), String> {
    let head = &bytes[..bytes.len().min(4096)];
    let head = std::str::from_utf8(head)
        .map_err(|e| format!("{name} does not begin with readable text: {e}"))?;
    if !head.starts_with("#!") || !head.contains("vvp") {
        return Err(format!("{name} is not a compiled vvp program"));
    }
    if !head.contains(":ivl_version") {
        return Err(format!("{name} carries no :ivl_version record"));
    }
    Ok(())
}

/// A VCD begins with its declaration commands and closes them with `$enddefinitions`.
fn validate_vcd(name: &str, bytes: &[u8]) -> Result<(), String> {
    text(name, bytes)?;
    let body = std::str::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8: {e}"))?;
    let first = body
        .split_ascii_whitespace()
        .next()
        .unwrap_or_default();
    if !matches!(first, "$date" | "$version" | "$comment" | "$timescale") {
        return Err(format!(
            "{name} begins with {first:?}, not a VCD declaration command"
        ));
    }
    if !body.contains("$timescale") {
        return Err(format!("{name} declares no timescale"));
    }
    if !body.contains("$enddefinitions") {
        return Err(format!("{name} never closes its declarations"));
    }
    if !body.contains("$var") {
        return Err(format!("{name} declares no signal"));
    }
    Ok(())
}

fn diagnose_vcd(name: &str, bytes: &[u8]) -> Vec<String> {
    let Ok(body) = std::str::from_utf8(bytes) else {
        return vec![format!("{name} is not readable text")];
    };
    let signals = body.matches("$var").count();
    let scopes = body.matches("$scope").count();
    vec![format!(
        "{name}: {signals} signal(s) in {scopes} scope(s), {} bytes",
        bytes.len()
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_is_its_own_capability_and_names_no_synthesis() {
        assert_eq!(COMPILE.program, "iverilog");
        assert_eq!(SIMULATE.program, "vvp");
        assert!(
            crate::tool::adapters()
                .iter()
                .all(|a| !a.id.contains("synth")),
            "a synthesis capability must be registered and reviewed on its own"
        );
        assert!(validate_vcd("pixels.vcd", b"not a trace").is_err());
        assert!(
            validate_vcd(
                "pixels.vcd",
                b"$date Mon $end\n$timescale 1ns $end\n$scope module dut $end\n\
                  $var wire 8 ! result $end\n$upscope $end\n$enddefinitions $end\n#0\n"
            )
            .is_ok()
        );
    }
}
