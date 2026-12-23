//! Version queries for an explicit Tools self-test. Use the job's reviewed runtime,
//! environment, limits and confinement, with no design inputs or adopted outputs.

use super::{Adapter, Arg, Invocation, Refused, icarus, kicad, ngspice, prepare};
use std::collections::BTreeMap;
use std::path::Path;

const fn probe(job: Adapter, arguments: &'static [Arg]) -> Adapter {
    Adapter {
        arguments,
        inputs: &[],
        outputs: &[],
        from_stdout: None,
        exit_code_violations: false,
        ..job
    }
}

/// Prepare a fixed query. Only the compiler needs its selected helper directory.
/// The runtime's `-V` takes no design and loads no simulation modules.
pub fn prepare_version(program: &str, scratch: &Path) -> Result<Invocation, Refused> {
    const COMPILER: Adapter = probe(icarus::COMPILE, &[Arg::Word("-V")]);
    const RUNTIME: Adapter = probe(icarus::SIMULATE, &[Arg::Word("-V")]);
    const SPICE: Adapter = probe(ngspice::BATCH, &[Arg::Word("-v")]);
    const KICAD: Adapter = probe(kicad::NETLIST, &[Arg::Word("version")]);
    let adapter = match program {
        "iverilog" => &COMPILER,
        "vvp" => &RUNTIME,
        "ngspice" => &SPICE,
        "kicad-cli" => &KICAD,
        _ => {
            return Err(Refused::Argument {
                name: "version query".into(),
                value: program.into(),
            });
        }
    };
    let mut invocation = prepare(adapter, BTreeMap::new(), BTreeMap::new(), scratch)?;
    invocation.version_probe = true;
    Ok(invocation)
}

/// Match the program's own banner. In particular, vvp prints on stderr and
/// iverilog also runs its preprocessor, elaborator and code generator.
pub(super) fn check(
    program: &str,
    stated: &str,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<(), String> {
    let missing = || format!("could not verify the version reported by {program}");
    let out = std::str::from_utf8(stdout).map_err(|_| missing())?;
    let err = std::str::from_utf8(stderr).map_err(|_| missing())?;
    let lines = out.lines().chain(err.lines()).map(str::trim);
    let banner = |prefix: &str| {
        let mut found = lines.clone().filter_map(|line| line.strip_prefix(prefix));
        let first = found.next()?.split_ascii_whitespace().next()?;
        found.next().is_none().then_some(first)
    };
    let actual = match program {
        "iverilog" => banner("Icarus Verilog version "),
        "vvp" => banner("Icarus Verilog runtime version "),
        "ngspice" => banner("** ngspice-"),
        "kicad-cli" => Some(out.trim()),
        _ => None,
    }
    .ok_or_else(missing)?;
    if actual.is_empty()
        || actual.len() > 32
        || !actual
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(missing());
    }
    if actual != stated {
        return Err(format!(
            "{program} reports {actual}, but the selected version is {stated}"
        ));
    }
    if program == "iverilog" {
        for prefix in [
            "Icarus Verilog Preprocessor version ",
            "Icarus Verilog Parser/Elaborator version ",
            "vvp.tgt: Icarus Verilog VVP Code Generator ",
        ] {
            if banner(prefix) != Some(actual) {
                return Err(format!(
                    "could not verify {prefix}{actual} in the selected installation"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reviewed_version_must_equal_the_selected_programs_answer() {
        for (program, actual, wrong, out, err) in [
            (
                "ngspice",
                "45",
                "45.2",
                "******\n** ngspice-45 : Circuit level simulation program\n",
                "",
            ),
            (
                "vvp",
                "13.0",
                "12.0",
                "",
                "Icarus Verilog runtime version 13.0 (stable)\n",
            ),
            ("kicad-cli", "10.0.3", "10.0.1", "10.0.3\n", ""),
        ] {
            check(program, actual, out.as_bytes(), err.as_bytes()).unwrap();
            assert!(check(program, wrong, out.as_bytes(), err.as_bytes()).is_err());
            assert!(check(program, actual, b"", b"").is_err());
        }
        assert!(check("vvp", "13.0", b"Icarus Verilog version 13.0", b"").is_err());
        assert!(check("ngspice", "45", b"** ngspice-45\n** ngspice-45.2", b"").is_err());
        assert!(check("kicad-cli", "10.0", b"10.0.3", b"").is_err());
    }

    #[test]
    fn compiler_and_each_helper_must_identify_the_same_release() {
        let out = "Icarus Verilog version 12.0 (stable)\n\
                   Icarus Verilog Preprocessor version 12.0 (stable)\n\
                   Icarus Verilog Parser/Elaborator version 12.0 (stable)\n\
                   vvp.tgt: Icarus Verilog VVP Code Generator 12.0 (stable)";
        check("iverilog", "12.0", out.as_bytes(), b"").unwrap();
        assert!(check("iverilog", "13.0", out.as_bytes(), b"").is_err());
        let mixed = out.replace("Generator 12.0", "Generator 13.0");
        assert!(check("iverilog", "12.0", mixed.as_bytes(), b"").is_err());
        assert!(
            check(
                "iverilog",
                "12.0",
                out.lines().next().unwrap().as_bytes(),
                b""
            )
            .is_err()
        );
    }
}
