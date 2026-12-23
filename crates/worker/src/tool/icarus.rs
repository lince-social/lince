//! The reviewed Icarus Verilog invocations (Ailuros 22 Logic): **simulation only**.
//!
//! The reviewed invocations use the selected installation's `<ivl>` directory.
//!
//! | Capability | Arguments |
//! | --- | --- |
//! | `icarus.elaborate` | `-B<ivl> -L<ivl> -g2012 -s lince_top -o <vvp> <design>` |
//! | `icarus.compile` | `-B<ivl> -L<ivl> -g2012 -s tb -o <vvp> <source> <testbench>` |
//! | `icarus.simulate` | `-M- -M<ivl> <vvp>` |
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
//! generator via system(3), and `vvp` loads VPI modules. Both get their own
//! installation's helper directory from [`helpers`]. Only the compiler needs
//! the system command interpreter and a private TMPDIR for intermediate files.
//! Lince supplies fixed arguments, never program text as a command.
//!
//! **The helper directory comes from the selected installation.** Distributions put it in
//! different places: `lib/ivl` on most, `lib/x86_64-linux-gnu/ivl` (multiarch) on Debian and
//! Ubuntu, and inside its own store path for a Nix installation, which no fixed list can name.
//! [`helpers`] finds it beside the selected program (`<prefix>/bin/iverilog` →
//! `<prefix>/lib…/ivl`) and the run grants the required files. An installation whose helpers are
//! in none of the known places is refused before anything starts, with the places it looked.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, elf, supported, text};

/// Where an installation keeps its helper directory, relative to its prefix: the plain layout,
/// the 64-bit library folder, and the Debian and Ubuntu multiarch folders.
pub const HELPERS: &[&str] = &[
    "lib/ivl",
    "lib64/ivl",
    "lib/x86_64-linux-gnu/ivl",
    "lib/aarch64-linux-gnu/ivl",
];

/// The helper directory of the Icarus installation `program` (`iverilog` or `vvp`) belongs to:
/// the program is resolved through its links to `<prefix>/bin/<program>`, and the first of
/// [`HELPERS`] under `<prefix>` that is a directory is the answer. Refused, naming every place
/// looked at, when there is none: the tool would otherwise start and fail half-confined.
pub fn helpers(program: &Path) -> Result<PathBuf, String> {
    let resolved = fs::canonicalize(program)
        .map_err(|e| format!("the Icarus program {} cannot be resolved: {e}", program.display()))?;
    let prefix = resolved
        .parent()
        .filter(|bin| bin.file_name().is_some_and(|name| name == "bin"))
        .and_then(Path::parent)
        .ok_or_else(|| {
            format!(
                "the Icarus program {} is not in an installation's bin folder, so its helper \
                 directory cannot be found",
                resolved.display()
            )
        })?;
    let looked: Vec<PathBuf> = HELPERS.iter().map(|helper| prefix.join(helper)).collect();
    let directory = looked.iter().find(|path| path.is_dir()).ok_or_else(|| {
        format!(
            "the Icarus installation at {} has its helper directory (ivlpp, ivl and the VPI \
             modules) in none of: {}",
            prefix.display(),
            looked
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let directory = fs::canonicalize(directory).map_err(|e| e.to_string())?;
    if !looked.contains(&directory) {
        return Err(format!(
            "Icarus helpers resolve outside the selected installation: {}",
            directory.display()
        ));
    }
    Ok(directory)
}

// The modules loaded by the reviewed -g2012 target in Icarus 12 and 13.
const MODULES: &[&str] = &[
    "system.vpi", "vhdl_sys.vpi", "vhdl_textio.vpi", "v2005_math.vpi", "va_math.vpi", "v2009.vpi",
];
const COMPILER: &[&str] = &["ivlpp", "ivl", "vvp.conf", "vvp.tgt"];

/// The file set used both for the installation fingerprint and at launch.
pub(super) fn installation(program: &Path) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let dir = helpers(program)?;
    // iverilog interpolates this path into a system(3) command.
    if !dir.as_os_str().as_encoded_bytes().iter()
        .all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(b))
    {
        return Err(
            "Choose an Icarus folder with only ASCII letters, digits, dots, +, - or _ in its path.".into(),
        );
    }
    let simulate = program.file_name().is_some_and(|name| name == SIMULATE.program);
    let extra = if simulate { &[][..] } else { COMPILER };
    let mut files = Vec::new();
    for name in MODULES.iter().chain(extra) {
        let file = dir.join(name);
        if !file.is_file() || !fs::canonicalize(&file).is_ok_and(|resolved| resolved == file) {
            return Err(format!("The selected Icarus installation needs its own {name}."));
        }
        files.push(file);
    }
    Ok((dir, files))
}

/// The selected compiler can have a different prefix from the one built into
/// its driver. Bind both its subprocesses (-B) and its module search (-L).
/// The runtime also needs an empty default search path (-M-) before -M.
pub(super) fn bind(
    adapter: &Adapter,
    program: &Path,
    inputs: &Path,
    argv: &mut Vec<String>,
) -> Result<Vec<PathBuf>, String> {
    let (dir, mut files) = installation(program)?;
    let path = dir.to_str().ok_or("The Icarus helper path is not UTF-8.")?;
    if adapter.id == SIMULATE.id {
        check_modules(&inputs.join("design.vvp"), path)?;
        argv.splice(..0, ["-M-".into(), format!("-M{path}")]);
        files.extend(elf::loaded_modules(program, &dir, MODULES)?);
    } else {
        argv.splice(..0, [format!("-B{path}"), format!("-L{path}")]);
        // On NixOS each of these executables can have a different loader
        // and different dependencies. Grant only the files their ELFs name.
        files.extend(elf::loaded_by(Path::new("/bin/sh"))?);
        files.extend(elf::loaded_by(&dir.join("ivlpp"))?);
        files.extend(elf::loaded_modules(&dir.join("ivl"), &dir, &["vvp.tgt"])?);
    }
    Ok(files)
}

/// Absolute module names in a compiled program bypass vvp's search path.
/// Refuse a program compiled against another installation before starting it.
fn check_modules(design: &Path, path: &str) -> Result<(), String> {
    let mut body = String::new();
    fs::File::open(design)
        .and_then(|file| file.take(COMPILE.max_output_bytes + 1).read_to_string(&mut body))
        .map_err(|e| format!("Cannot read the compiled Icarus design: {e}"))?;
    if body.len() as u64 > COMPILE.max_output_bytes {
        return Err("The compiled Icarus design exceeds the compiler output limit.".into());
    }
    let mut expected: Vec<_> = MODULES
        .iter()
        .map(|name| format!(":vpi_module \"{path}/{name}\";"))
        .collect();
    for line in body.lines().map(str::trim).filter(|line| line.starts_with(":vpi_module")) {
        let Some(index) = expected.iter().position(|record| record == line) else {
            return Err(
                "Compile the design with the selected Icarus installation's VPI modules.".into(),
            );
        };
        expected.swap_remove(index);
    }
    if !expected.is_empty() {
        return Err("The compiled design is missing required Icarus VPI modules.".into());
    }
    Ok(())
}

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
    runtime: &["/bin/sh"],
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

/// Elaborate just the selected design. The intermediate never becomes
/// an executable or a programming action.
pub const ELABORATE: Adapter = Adapter {
    id: "icarus.elaborate",
    arguments: &[
        Arg::Word("-g2012"), Arg::Word("-s"), Arg::Word("lince_top"),
        Arg::Word("-o"), Arg::Output("design.vvp"), Arg::Input("design.sv"),
    ],
    inputs: &["design.sv"],
    note: "Check named port connections and hierarchy with a design-only top.",
    ..COMPILE
};

/// `vvp <vvp>`.
pub const SIMULATE: Adapter = Adapter {
    id: "icarus.simulate",
    program: "vvp",
    reviewed: &["12.0", "13.0"],
    arguments: &[Arg::Input("design.vvp")],
    inputs: &["design.vvp"],
    needs: &["the Icarus system task and VPI modules its own installation ships"],
    // bind() grants the selected VPI files. The simulator needs no shell.
    runtime: &[],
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

    /// An installation laid out under `prefix` with `iverilog` in `bin` and the helper folders
    /// `dirs` under it.
    fn installation(prefix: &Path, dirs: &[&str]) -> PathBuf {
        fs::create_dir_all(prefix.join("bin")).unwrap();
        let program = prefix.join("bin/iverilog");
        fs::write(&program, b"#!/bin/false\n").unwrap();
        for dir in dirs {
            fs::create_dir_all(prefix.join(dir)).unwrap();
        }
        program
    }

    /// Debian and Ubuntu's multiarch folder is found beside the program, a plain `lib/ivl` wins
    /// over it, a link to the program resolves to the real installation (as a Nix profile's does),
    /// and an installation with no helper folder is refused naming each place looked at.
    #[test]
    fn the_helper_directory_is_found_beside_the_selected_installation() {
        let root = tempfile::tempdir().unwrap();
        let debian = root.path().join("debian");
        let program = installation(&debian, &["lib/x86_64-linux-gnu/ivl"]);
        let found = helpers(&program).unwrap();
        assert_eq!(
            found,
            fs::canonicalize(&debian).unwrap().join("lib/x86_64-linux-gnu/ivl")
        );

        let plain = root.path().join("plain");
        let program = installation(&plain, &["lib/x86_64-linux-gnu/ivl", "lib/ivl"]);
        assert!(helpers(&program).unwrap().ends_with("plain/lib/ivl"));

        let store = root.path().join("store/abc-iverilog-12.0");
        let real = installation(&store, &["lib/ivl"]);
        let profile = root.path().join("profile/bin");
        fs::create_dir_all(&profile).unwrap();
        std::os::unix::fs::symlink(&real, profile.join("iverilog")).unwrap();
        assert!(
            helpers(&profile.join("iverilog"))
                .unwrap()
                .ends_with("store/abc-iverilog-12.0/lib/ivl")
        );

        let bare = root.path().join("bare");
        let program = installation(&bare, &[]);
        let refused = helpers(&program).unwrap_err();
        for helper in HELPERS {
            assert!(refused.contains(helper), "{refused}");
        }
        assert!(refused.contains("helper directory"), "{refused}");

        let loose = root.path().join("iverilog");
        fs::write(&loose, b"").unwrap();
        assert!(helpers(&loose).unwrap_err().contains("not in an installation's bin folder"));
    }

    #[test]
    fn redirected_helpers_and_shell_syntax_in_the_installation_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let selected = root.path().join("selected");
        let program = installation(&selected, &["lib"]);
        let other = root.path().join("other");
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(other, selected.join("lib/ivl")).unwrap();
        assert!(helpers(&program).unwrap_err().contains("outside"));
        let program = installation(&root.path().join("tools;echo"), &["lib/ivl"]);
        assert!(super::installation(&program).unwrap_err().contains("folder"));
    }

    #[test]
    fn a_design_must_use_each_selected_module_exactly_once() {
        let root = tempfile::tempdir().unwrap();
        let design = root.path().join("design.vvp");
        let header = MODULES.iter()
            .map(|name| format!(":vpi_module \"/selected/{name}\";\n"))
            .collect::<String>();
        fs::write(&design, &header).unwrap();
        check_modules(&design, "/selected").unwrap();
        assert!(check_modules(&design, "/other").is_err());
        fs::write(&design, header.repeat(2)).unwrap();
        assert!(check_modules(&design, "/selected").is_err());
        fs::write(&design, header.lines().next().unwrap()).unwrap();
        assert!(check_modules(&design, "/selected").is_err());
    }

    #[test]
    fn simulation_is_its_own_capability_and_names_no_synthesis() {
        assert_eq!(COMPILE.program, "iverilog");
        assert_eq!(SIMULATE.program, "vvp");
        assert!(
            crate::tool::adapters()
                .iter()
                .filter(|a| a.id.starts_with("icarus."))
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
