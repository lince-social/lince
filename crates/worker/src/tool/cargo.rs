use std::fs;
use std::path::{Path, PathBuf};

use crate::limits::{Limits, Requirement};
use crate::tool::{Adapter, Arg, Invocation, Redistribute, Rights, STDERR, STDOUT};

pub const MANIFEST: &str = "Cargo.toml";
pub const LOCKFILE: &str = "Cargo.lock";
pub const TOOLCHAIN_FILE: &str = "rust-toolchain.toml";
pub const PROJECT_CONFIG: &str = ".cargo/config.toml";
pub const TARGET_DIR: &str = "target";
pub const VENDORED_CONFIG: &str = ".lince/vendored-registry.toml";
pub const NEEDS_A_VENDORED_REGISTRY: &str =
    "this build resolves every locked dependency from a vendored registry directory, which was \
     not declared. Run the reviewed `cargo.vendor` capability — the step that produces one, by \
     running `cargo vendor --locked --versioned-dirs` as its own isolated job, and the only \
     reviewed capability granted a network — and declare the directory it wrote: it is granted \
     read and execute, never written, and its path is filled into this adapter's own \
     configuration template rather than into any argument. Fetching it from *this* job is not an \
     alternative — this job has no network interfaces and `--offline` is a fixed word of argv";

pub const VENDOR_DIR: &str = "vendor";

pub const NEEDS_A_DESTINATION: &str =
    "a vendor job writes a directory, not a file: name where it goes with \
     `Invocation::produces_into`, as an absolute path that does not exist yet";

pub const TARGETS: &[&str] = &[
    "riscv32imc-unknown-none-elf",
    "riscv32i-unknown-none-elf",
    "riscv32imac-unknown-none-elf",
    "xtensa-esp32s3-espidf",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
];

pub fn host() -> Option<&'static str> {
    let triple = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
        _ => return None,
    };
    TARGETS.iter().copied().find(|target| *target == triple)
}

pub const BUILD: Adapter = Adapter {
    id: "cargo.build",
    program: "cargo",
    reviewed: &["1.90.0", "1.91.0", "1.92.0", "1.93.0"],
    arguments: &[
        Arg::Word("build"),
        Arg::Word("--locked"),
        Arg::Word("--offline"),
        Arg::Word("--release"),
        Arg::Word("--target"),
        Arg::Choice {
            name: "target",
            allowed: TARGETS,
        },
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        Arg::Word("--config"),
        Arg::Input(PROJECT_CONFIG),
        Arg::Word("--config"),
        Arg::Input(VENDORED_CONFIG),
    ],
    inputs: &[MANIFEST, LOCKFILE, TOOLCHAIN_FILE, PROJECT_CONFIG],
    needs: &[
        "the pinned toolchain and the selected target's standard library, already installed",
        "a project tree, not named handles: `Cargo.toml` with `Cargo.lock` and `src/` beside it, \
         staged at those paths inside this job's own read-only input folder",
        "a vendored registry directory holding every locked dependency, declared by the caller \
         and granted read and execute: the namespace has no interfaces and `--offline` is a fixed \
         word, so a missing package is named, never fetched",
        "the linker and linker script the board layer selects: a bare-metal RISC-V build links \
         with the `rust-lld` that ships inside the toolchain's own rustlib tree, which is why \
         that tree is declared whole rather than file by file",
        "a staging folder that is executable as well as writable, because a build script is \
         compiled into it and then run from it: declared by this adapter alone and reported with \
         every job",
        "the selected `cargo`'s own toolchain: `RUSTC` names the `rustc` beside it, and that \
         program and the toolchain's `lib/` are granted read and execute. A pinned rustup \
         toolchain is selected by its `cargo`; nothing else under a home directory is granted",
        "a destination for the target directory it leaves, outside its staging folder, because \
         the linked program is in it and nothing inside that folder outlives the job",
    ],
    runtime: &[
        "/usr/lib/rustlib",
        "/usr/bin/rustc",
        "/usr/bin/cargo",
        "/usr/bin/cc",
        "/usr/bin/ld",
        "/usr/bin/ar",
        "/usr/lib/gcc",
        "/usr/libexec/gcc",
        "/usr/include",
        "/dev/null",
    ],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: crate::tool::supported,
    outputs: &[TARGET_DIR],
    max_output_bytes: 0,
    validate: crate::tool::nothing,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits::FIRMWARE_BUILD,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "MIT OR Apache-2.0",
        redistribute: Redistribute::Permitted,
        notes: "Rust and esp-hal generally offer MIT or Apache-2.0 terms, but the entry that \
                matters is the actual resolved crate graph with the features this build enables, \
                the linked objects, the boot chain and any precompiled vendor library: \
                permission to distribute a binary does not supply its buildable source, and a \
                purchased device's boot ROM and vendor firmware are separate items with their \
                own update authority",
    },
    note: "this build compiles code and runs it: a build script is compiled into the job's \
           staging folder and executed from there, which is what `cargo build` means and what \
           Ailuros 14 asks for. The grant is one directory — this job's own staging tree, made \
           fresh and removed when the job ends — and nothing else changes: no network, memory, \
           CPU, task and wall-clock ceilings held by the kernel, no $HOME, no Cargo configuration \
           or credential of a person's own, and no path outside that tree, the selected \
           toolchain and the declared read-only inputs. A graph \
           that carries a build script is reported in the job's diagnostics, so a reader knows \
           one ran",
};

pub const METADATA_REPORT: &str = "metadata.json";
pub const MAX_METADATA: usize = 16 * 1024 * 1024;

pub const METADATA: Adapter = Adapter {
    id: "cargo.metadata",
    program: "cargo",
    reviewed: BUILD.reviewed,
    arguments: &[
        Arg::Word("metadata"),
        Arg::Word("--format-version"),
        Arg::Word("1"),
        Arg::Word("--locked"),
        Arg::Word("--offline"),
        Arg::Word("--filter-platform"),
        Arg::Choice {
            name: "target",
            allowed: TARGETS,
        },
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        Arg::Word("--config"),
        Arg::Input(VENDORED_CONFIG),
    ],
    inputs: &[MANIFEST, LOCKFILE],
    needs: &[
        "the project manifest, lockfile and target sources",
        "an offline directory of locked dependencies, empty for a path-only workspace",
        "the selected toolchain's rustc to read the target configuration",
    ],
    runtime: &["/usr/bin/rustc", "/usr/lib/rustlib", "/dev/null"],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: Some(METADATA_REPORT),
    unsupported: crate::tool::supported,
    outputs: &[METADATA_REPORT],
    max_output_bytes: MAX_METADATA as u64,
    validate: validate_metadata,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits {
        memory: 512 << 20,
        cores: 1,
        processes: 16,
        wall: std::time::Duration::from_secs(60),
    },
    requirement: Requirement::Confined,
    rights: BUILD.rights,
    note: "Locked offline graph for one target. No build, network, credential or executable \
           staging grant. Detected license names need a separate review.",
};

fn validate_metadata(name: &str, bytes: &[u8]) -> Result<(), String> {
    if name != METADATA_REPORT || bytes.len() > MAX_METADATA {
        return Err("Expected one bounded Cargo metadata report".into());
    }
    let report: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "Cargo metadata is incomplete or invalid JSON")?;
    if report["version"] != 1
        || !report["packages"].as_array().is_some_and(|v| (1..=4096).contains(&v.len()))
        || !report["workspace_members"].as_array().is_some_and(|v| !v.is_empty())
        || !report["resolve"]["nodes"].as_array().is_some_and(|v| (1..=4096).contains(&v.len()))
    {
        return Err("Expected a resolved version 1 Cargo graph of at most 4096 crates".into());
    }
    Ok(())
}

pub const HOST_TARGETS: &[&str] = &["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"];

pub const TEST_REPORT: &str = "tests.txt";

pub const MAX_TEST_REPORT: u64 = 1024 * 1024;

pub const TEST: Adapter = Adapter {
    id: "cargo.test",
    program: "cargo",
    reviewed: BUILD.reviewed,
    arguments: &[
        Arg::Word("test"),
        Arg::Word("--locked"),
        Arg::Word("--offline"),
        Arg::Word("--target"),
        Arg::Choice {
            name: "target",
            allowed: HOST_TARGETS,
        },
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        Arg::Word("--config"),
        Arg::Input(PROJECT_CONFIG),
        Arg::Word("--config"),
        Arg::Input(VENDORED_CONFIG),
        Arg::Word("--lib"),
        Arg::Word("--no-fail-fast"),
        Arg::Word("--"),
        Arg::Word("--test-threads=1"),
        Arg::Word("--color"),
        Arg::Word("never"),
    ],
    inputs: &[MANIFEST, LOCKFILE, TOOLCHAIN_FILE, PROJECT_CONFIG],
    needs: &[
        "the pinned toolchain and this host's standard library, already installed",
        "a project tree: `Cargo.toml` with `Cargo.lock` and `src/` beside it",
        "a vendored registry directory holding every locked dependency, declared by the caller: \
         `--offline` is fixed and the namespace has no interfaces",
        "a staging folder that is executable as well as writable, because the test binary is \
         compiled into it and run from it",
    ],
    runtime: BUILD.runtime,
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: Some(TEST_REPORT),
    unsupported: crate::tool::supported,
    outputs: &[TEST_REPORT],
    max_output_bytes: MAX_TEST_REPORT,
    validate: validate_tests,
    diagnose: diagnose_tests,
    exit_code_violations: true,
    limits: Limits::FIRMWARE_BUILD,
    requirement: Requirement::Confined,
    rights: BUILD.rights,
    note: "this job compiles the project's own library tests for this host and runs them inside \
           its own staging folder, offline and confined: no network, no $HOME, no Cargo \
           configuration or credential of a person's own, and the kernel's memory, CPU, task and \
           wall-clock ceilings. A failing test is a report, not a broken job",
};

pub fn test_results(report: &[u8]) -> Vec<(String, bool)> {
    String::from_utf8_lossy(report)
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("test ")?;
            let (name, verdict) = rest.rsplit_once(" ... ")?;
            match verdict.trim() {
                "ok" => Some((name.trim().to_owned(), true)),
                "FAILED" => Some((name.trim().to_owned(), false)),
                _ => None,
            }
        })
        .collect()
}

fn validate_tests(name: &str, bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text"))?;
    if !text.lines().any(|line| line.starts_with("test result: ")) {
        return Err(format!(
            "{name} has no `test result:` line: the tests did not compile or did not finish"
        ));
    }
    Ok(())
}

fn diagnose_tests(_: &str, bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<String> = test_results(bytes)
        .into_iter()
        .map(|(name, passed)| format!("{name}: {}", if passed { "passed" } else { "failed" }))
        .collect();
    lines.extend(
        text.lines()
            .filter(|line| line.starts_with("test result: "))
            .map(str::to_owned),
    );
    lines
}

pub const VENDOR: Adapter = Adapter {
    id: "cargo.vendor",
    program: "cargo",
    reviewed: &["1.90.0", "1.91.0", "1.92.0", "1.93.0"],
    arguments: &[
        Arg::Word("vendor"),
        Arg::Word("--locked"),
        Arg::Word("--manifest-path"),
        Arg::Input(MANIFEST),
        Arg::Word("--versioned-dirs"),
        Arg::Output(VENDOR_DIR),
    ],
    inputs: &[MANIFEST, LOCKFILE],
    needs: &[
        "the pinned toolchain, already installed: this runs `cargo` itself and writes no \
         registry protocol of its own. Cargo asks `rustc -vV` before it reads the lockfile, so \
         `RUSTC` names the `rustc` beside the selected `cargo` here too (`cargo::toolchain`)",
        "a project tree, not named handles: `Cargo.toml` with `Cargo.lock` and `src/` beside it, \
         staged at those paths inside this job's own read-only input folder",
        "a destination for the directory it writes, outside its staging folder, because nothing \
         inside that folder outlives the job",
        "a reachable network and a name service: this is the one reviewed capability granted \
         either, and the one job that cannot do its work without them",
        "the system-call filter's own permission to open a socket, which this capability \
         declares alongside the namespace: `crate::seccomp` admits `socket`, `connect` and \
         `bind` for this job alone and refuses them to every other confined process",
        "a registry graph, and only a registry graph. `git` is deliberately not a declared path \
         and this job cannot start one, so a locked graph carrying a git dependency fails to \
         vendor rather than quietly reaching for a program nothing reviewed. This is a boundary, \
         not a shortfall: every package the firmware graph names comes from crates.io, so \
         declaring `git` would add a second networked program, with its own configuration, \
         credential helpers and transports, to the one job in Lince that has a network, and buy \
         nothing. A graph that needs it is a graph this capability refuses",
    ],
    runtime: &[
        "/usr/bin/cargo",
        "/usr/bin/rustc",
        "/dev/null",
        "/etc/ssl/certs",
        "/etc/ca-certificates",
        "/etc/pki/tls",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/services",
    ],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: crate::tool::supported,
    outputs: &[VENDOR_DIR],
    max_output_bytes: 0,
    validate: crate::tool::nothing,
    diagnose: crate::tool::no_diagnostics,
    exit_code_violations: false,
    limits: Limits::LABORATORY,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "MIT OR Apache-2.0",
        redistribute: Redistribute::Permitted,
        notes: "Cargo's own terms cover the program; the packages it fetches carry their own, and \
                a vendored tree is a copy of other people's source. Reviewing those terms is the \
                dependency inventory's job and is not implied by having fetched them",
    },
    note: "this job reaches the network, which no other reviewed job does, and it does so to run \
           `cargo vendor` and nothing else: no device, no port, no path outside its own staging \
           tree and the declared read-only inputs, no $HOME and no credential. The directory it \
           writes is moved to the destination the caller named and is never adopted by hash",
};

pub const VENDOR_ENVIRONMENT: &[(&str, &str)] = &[
    ("PATH", "/usr/bin"),
    ("CARGO_TERM_COLOR", "never"),
];

pub const VENDOR_STAGING_ENVIRONMENT: &[(&str, &str)] =
    &[("CARGO_HOME", "cargo-home"), ("TMPDIR", "tmp")];

pub const ENVIRONMENT: &[(&str, &str)] = &[
    ("PATH", "/usr/bin"),
    ("CARGO_NET_OFFLINE", "true"),
    ("CARGO_TERM_COLOR", "never"),
];

pub const STAGING_ENVIRONMENT: &[(&str, &str)] = &[
    ("CARGO_HOME", "cargo-home"),
    ("RUSTUP_HOME", "rustup-home"),
    ("CARGO_TARGET_DIR", "target"),
    ("TMPDIR", "tmp"),
];

pub fn build_script(inv: &Invocation) -> Option<String> {
    let path = inv.input_dir().join(MANIFEST);
    let Ok(bytes) = fs::read(&path) else {
        return Some(
            "its manifest could not be read, so whether this graph runs a build script is \
             unknown"
                .into(),
        );
    };
    let manifest = String::from_utf8_lossy(&bytes);
    if let Some(why) = declares_build_script(&manifest) {
        return Some(why);
    }
    if inv.input_dir().join("build.rs").is_file() {
        return Some(
            "its tree carries build.rs beside the manifest, which Cargo runs as a build script \
             without being told to"
                .into(),
        );
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    pub rustc: PathBuf,
    pub lib: PathBuf,
}

pub fn toolchain(cargo: &Path) -> Option<Toolchain> {
    let bin = cargo.parent()?;
    let rustc = bin.join("rustc");
    let lib = bin.parent()?.join("lib");
    (rustc.is_file() && lib.is_dir()).then_some(Toolchain { rustc, lib })
}

pub fn vendored_config(directory: &Path) -> Result<String, String> {
    let text = directory
        .to_str()
        .ok_or_else(|| "the vendored registry's path is not text".to_string())?;
    if !text.starts_with('/') {
        return Err(format!("the vendored registry {text:?} is not an absolute path"));
    }
    if text.contains('"') || text.contains('\\') || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "the vendored registry {text:?} is not printable ASCII without a quote, a backslash \
             or whitespace"
        ));
    }
    Ok(format!(
        "# Written by Lince's cargo.build adapter from a fixed template, after the reviewed tree\n\
         # was staged. Every locked dependency resolves from the one declared read-only\n\
         # directory: there is no network to fall back to.\n\
         [net]\n\
         offline = true\n\
         \n\
         [source.crates-io]\n\
         replace-with = \"vendored\"\n\
         \n\
         [source.vendored]\n\
         directory = \"{text}\"\n"
    ))
}

pub fn declares_build_script(manifest: &str) -> Option<String> {
    let mut table = String::new();
    for raw in manifest.lines() {
        let line = uncommented(raw).trim();
        if let Some(inside) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            table = inside.trim_matches(['[', ']']).trim().to_string();
            if table.ends_with("build-dependencies") {
                return Some(format!("the manifest declares [{table}]"));
            }
            continue;
        }
        if table != "package" {
            continue;
        }
        let Some(value) = line.strip_prefix("build") else {
            continue;
        };
        let Some(value) = value.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim().trim_matches(['"', '\'']);
        if value != "false" {
            return Some(format!("the manifest's package declares build = {value:?}"));
        }
    }
    None
}

fn uncommented(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if open == c => quote = None,
            (None, '#') => return &line[..at],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_is_a_closed_set_and_nothing_here_reaches_a_device() {
        assert!(TARGETS.contains(&"riscv32imc-unknown-none-elf"));
        assert!(TARGETS.contains(&"xtensa-esp32s3-espidf"));
        assert!(BUILD.arguments.contains(&Arg::Word("--locked")));
        assert!(BUILD.arguments.contains(&Arg::Word("--offline")));
        assert!(BUILD.arguments.contains(&Arg::Word("--release")));
        let allowed = BUILD
            .arguments
            .iter()
            .find_map(|arg| match arg {
                Arg::Choice {
                    name: "target",
                    allowed,
                } => Some(*allowed),
                _ => None,
            })
            .expect("the target is a closed set");
        assert_eq!(allowed, TARGETS);
        for arg in BUILD.arguments {
            if let Arg::Word(word) = arg {
                assert!(
                    !word.contains("port") && !word.contains("flash") && !word.contains("write"),
                    "{word}"
                );
            }
        }
        assert_eq!(BUILD.outputs, [TARGET_DIR]);
        assert_eq!(BUILD.produces_a_directory(), Some(TARGET_DIR));
        let configs: Vec<&Arg> = BUILD
            .arguments
            .iter()
            .skip_while(|arg| **arg != Arg::Word("--config"))
            .collect();
        assert_eq!(
            configs,
            [
                &Arg::Word("--config"),
                &Arg::Input(PROJECT_CONFIG),
                &Arg::Word("--config"),
                &Arg::Input(VENDORED_CONFIG)
            ]
        );
        if let Some(triple) = host() {
            assert!(TARGETS.contains(&triple));
        }
    }

    #[test]
    fn a_graph_that_runs_a_build_script_is_named_and_one_without_is_not() {
        assert!(
            declares_build_script("[package]\nname = \"head\"\nbuild = \"build.rs\"\n")
                .expect("a build key")
                .contains("build.rs")
        );
        assert!(
            declares_build_script("[package]\nname = \"head\"\n\n[build-dependencies]\ncc = \"1\"\n")
                .expect("a build-dependencies table")
                .contains("build-dependencies")
        );
        assert!(
            declares_build_script(
                "[target.'cfg(unix)'.build-dependencies]\ncc = \"1\"\n"
            )
            .is_some(),
            "a target-specific build dependency runs a build script too"
        );
        assert_eq!(
            declares_build_script("[package]\nname = \"head\"\nbuild = false\n"),
            None,
            "a package that declines a build script declares none"
        );
        assert_eq!(
            declares_build_script("[package]\n# build = \"build.rs\"\nname = \"head\"\n"),
            None
        );
        assert!(
            declares_build_script("[package]\nbuild = \"build.rs\" # the C shim\n")
                .expect("a build key")
                .contains("build.rs")
        );
        assert_eq!(
            declares_build_script("[profile.release]\nbuild = \"whatever\"\n"),
            None
        );
        assert_eq!(declares_build_script("[package]\nname = \"head\"\n"), None);
        assert!(BUILD.note.contains("build script"), "{}", BUILD.note);
    }

    #[test]
    fn a_build_declares_that_it_runs_what_it_writes_and_an_environment_without_a_home() {
        assert!(BUILD.runs_what_it_writes());
        assert!(BUILD.note.contains("staging"), "{}", BUILD.note);

        for (name, value) in ENVIRONMENT {
            assert!(*name != "HOME", "a build is given no home directory");
            assert!(!value.contains('$'), "{name}: no variable is expanded");
        }
        assert!(ENVIRONMENT.iter().any(|(name, _)| *name == "PATH"));
        for (name, folder) in STAGING_ENVIRONMENT {
            assert!(*name != "HOME");
            assert!(
                crate::staging::plain_name(folder),
                "{name}: {folder} must stay inside the staging tree"
            );
        }
        let named: Vec<&str> = STAGING_ENVIRONMENT.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            named,
            ["CARGO_HOME", "RUSTUP_HOME", "CARGO_TARGET_DIR", "TMPDIR"],
            "every writable location a build looks for is inside its own staging tree"
        );
        for path in ["/usr/lib/rustlib", "/usr/bin/rustc", "/usr/bin/cc", "/usr/include"] {
            assert!(BUILD.runtime.contains(&path), "{path} must be declared");
        }
        for path in BUILD.runtime {
            assert!(path.starts_with('/'), "{path} is not an absolute path");
            assert!(!path.contains(".."), "{path}");
        }
    }

    #[test]
    fn a_vendor_job_fetches_the_locked_graph_and_keeps_no_credential_within_reach() {
        assert_eq!(VENDOR.program, "cargo");
        assert!(VENDOR.arguments.contains(&Arg::Word("vendor")));
        assert!(VENDOR.arguments.contains(&Arg::Word("--locked")));
        assert!(VENDOR.arguments.contains(&Arg::Word("--versioned-dirs")));
        assert!(VENDOR.arguments.contains(&Arg::Output(VENDOR_DIR)));
        assert!(VENDOR.arguments.contains(&Arg::Input(MANIFEST)));
        assert!(VENDOR.needs_network());
        assert!(!VENDOR.runs_what_it_writes());
        assert!(!BUILD.needs_network());
        assert_eq!(VENDOR.produces_a_directory(), Some(VENDOR_DIR));
        assert_eq!(VENDOR.max_output_bytes, 0);

        for (name, value) in VENDOR_ENVIRONMENT {
            assert!(*name != "HOME", "a fetch is given no home directory");
            assert!(!value.contains('$') && !value.contains('~'), "{name}: {value}");
        }
        assert!(
            !VENDOR_ENVIRONMENT
                .iter()
                .any(|(name, _)| *name == "CARGO_NET_OFFLINE"),
            "fetching is the whole of what this job does"
        );
        let named: Vec<&str> = VENDOR_STAGING_ENVIRONMENT
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(named, ["CARGO_HOME", "TMPDIR"]);
        for (name, folder) in VENDOR_STAGING_ENVIRONMENT {
            assert!(
                crate::staging::plain_name(folder),
                "{name}: {folder} must stay inside the staging tree"
            );
        }
        for path in VENDOR.runtime {
            assert!(path.starts_with('/'), "{path} is not an absolute path");
            assert!(!path.contains("..") && !path.contains("home"), "{path}");
        }
        assert!(NEEDS_A_VENDORED_REGISTRY.contains("cargo.vendor"));
        assert!(NEEDS_A_VENDORED_REGISTRY.contains("cargo vendor"));
        for arg in VENDOR.arguments {
            if let Arg::Word(word) = arg {
                assert!(
                    !word.contains("port") && !word.contains("flash") && !word.contains("write"),
                    "{word}"
                );
            }
        }
    }
}
