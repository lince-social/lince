//! Exercise a relocated Icarus beside the system installation through the real shim.

use lince_worker::tool::{
    self, Adapter, Outcome2, icarus,
    profile::{Pins, Profile},
};
use lince_worker::{Budget, Cancel, ContentDir, Input, SealedBlob};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn run(
    bin: &Path,
    adapter: &'static Adapter,
    inputs: &[(&'static str, &[u8])],
) -> Result<Vec<u8>, String> {
    let scratch = tempfile::tempdir().unwrap();
    let sealed = inputs
        .iter()
        .map(|&(name, bytes)| {
            (
                name,
                Input::Sealed(SealedBlob::from_bytes(name, bytes).unwrap()),
            )
        })
        .collect();
    let mut profile = Profile::empty();
    profile
        .select(adapter.id, bin.join(adapter.program))
        .unwrap();
    let version = std::env::var("LINCE_ICARUS_VERSION").unwrap();
    let selected = profile.retest(adapter.id, Some(version)).unwrap();
    let invocation = tool::prepare(adapter, sealed, BTreeMap::new(), scratch.path())
        .unwrap()
        .provided_by(selected)
        .confined_by(super::shim());
    let mut store = ContentDir::new(scratch.path().join("store")).unwrap();
    let budget = Budget::new(adapter.limits.memory, adapter.limits.cores);
    match tool::run(invocation, &budget, &Cancel::new().unwrap(), &mut store) {
        Outcome2::Completed { outputs, .. } => {
            assert_eq!(outputs.len(), 1);
            Ok(fs::read(&outputs[0].kept).unwrap())
        }
        other => Err(format!("{}: {}", adapter.id, other.words())),
    }
}

#[test]
#[ignore = "needs the reviewed Icarus package and a delegated worker cgroup"]
fn relocated_icarus_uses_only_its_own_helpers() {
    let installed = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .find(|dir| dir.join("iverilog").is_file())
        .unwrap();
    let original = icarus::helpers(&installed.join("iverilog")).unwrap();
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    let helpers = root.path().join("lib/x86_64-linux-gnu/ivl");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&helpers).unwrap();
    for name in ["iverilog", "vvp"] {
        fs::copy(installed.join(name), bin.join(name)).unwrap();
    }
    for entry in fs::read_dir(original).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_file() {
            fs::copy(entry.path(), helpers.join(entry.file_name())).unwrap();
        }
    }
    let version = std::env::var("LINCE_ICARUS_VERSION").unwrap();
    let other = if version == "13.0" { "12.0" } else { "13.0" };
    for name in ["iverilog", "vvp"] {
        super::provider_versions::check_release(&bin.join(name), &version, other);
    }
    let source = b"module lince_top(input a, output q); assign q = ~a; endmodule";
    let private = helpers.join("private.txt");
    fs::write(&private, b"not a module").unwrap();
    let bench = format!(
        r#"module tb;
        reg a; wire q; lince_top dut(a, q);
        initial begin
            if ($fopen("{}", "r") != 0) $fatal(1, "unrelated file was readable");
            $dumpfile("pixels.vcd"); $dumpvars(0, q);
            a = 0; #1 a = 1; #1 $finish;
        end
    endmodule"#,
        private.display()
    );
    let compile = || {
        run(
            &bin,
            &icarus::COMPILE,
            &[("source", source), ("testbench", bench.as_bytes())],
        )
    };
    let design = compile().unwrap();
    let top = run(&bin, &icarus::ELABORATE, &[("design.sv", source)]).unwrap();
    for bytes in [&design, &top] {
        let text = std::str::from_utf8(bytes).unwrap();
        let modules: Vec<_> = text
            .lines()
            .filter(|s| s.starts_with(":vpi_module"))
            .collect();
        assert_eq!(modules.len(), 6);
        let prefix = format!(":vpi_module \"{}/", helpers.display());
        assert!(
            modules.iter().all(|s| s.starts_with(&prefix)),
            "{modules:?}"
        );
    }
    let inputs = [("design.vvp", design.as_slice())];
    let trace = String::from_utf8(run(&bin, &icarus::SIMULATE, &inputs).unwrap()).unwrap();
    let id = trace
        .lines()
        .find(|s| s.starts_with("$var ") && s.contains(" q "))
        .unwrap()
        .split_whitespace()
        .nth(3)
        .unwrap();
    let transitions: Vec<_> = trace
        .lines()
        .filter(|s| s.strip_prefix(['0', '1']) == Some(id))
        .collect();
    assert_eq!(transitions, [format!("1{id}"), format!("0{id}")]);

    // The original is still installed. It must never rescue a mismatched
    // simulator, missing target or redirected module.
    assert!(
        run(&installed, &icarus::SIMULATE, &inputs)
            .unwrap_err()
            .contains("VPI modules")
    );
    for (program, helper) in [("iverilog", "vvp.conf"), ("vvp", "system.vpi")] {
        let program = bin.join(program);
        let digest = blake3::hash(&fs::read(&program).unwrap()).to_hex();
        let pins = Pins::capture(&program, digest.as_str()).unwrap();
        pins.verify(&program).unwrap();
        let file = helpers.join(helper);
        let bytes = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        fs::write(&file, b"changed after selection").unwrap();
        assert!(pins.verify(&program).is_err());
        fs::write(&file, bytes).unwrap();
    }
    fs::remove_file(helpers.join("ivlpp")).unwrap();
    assert!(compile().unwrap_err().contains("ivlpp"));
    fs::remove_file(helpers.join("system.vpi")).unwrap();
    std::os::unix::fs::symlink(
        icarus::helpers(&installed.join("vvp"))
            .unwrap()
            .join("system.vpi"),
        helpers.join("system.vpi"),
    )
    .unwrap();
    assert!(
        run(&bin, &icarus::SIMULATE, &inputs)
            .unwrap_err()
            .contains("system.vpi")
    );
}
