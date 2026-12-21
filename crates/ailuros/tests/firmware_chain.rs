//! The ESP32-C3 firmware chain, run for real (Ailuros 14, "Test `firmware_target`").
//!
//! Three results, never one:
//!
//! 1. the host test: the plan's `sample.rs`, as the generated project carries it, compiled with
//!    `--test` by the pinned toolchain's own `rustc` and run;
//! 2. the RISC-V library build of the same source, by the same compiler, for the C3's target;
//! 3. the separately linked board image: a freshly exported C3 project through the product chain,
//!    `c3::chain::build` — `cargo.vendor`, `cargo.build` and `espflash.save-image`, each its own
//!    confined job through the worker's reviewed adapters and the bounded-worker shim — adopted
//!    with `c3::adopt_build`.
//!
//! Then a pin moves after compilation and the image is stale, and an S3 artifact is fed to the C3
//! selection: both are refused by the installation path itself before it connects to any device.
//! The project's Cargo, its build scripts and espflash only ever run inside the chain's jobs; this
//! file starts `rustc` for the plan's two scratch commands, `--version` queries, and the host test
//! it built.
//!
//! The shim is the worker crate's `lince-bounded-worker`: build it first
//! (`cargo build -p lince-worker --bin lince-bounded-worker`), or name it in
//! `LINCE_BOUNDED_WORKER`.
//!
//! It needs what a builder needs, so it is ignored by default:
//!
//! - the network, for the one `cargo.vendor` job;
//! - the pinned toolchain, `rustup toolchain install 1.93.0 --profile minimal --target
//!   riscv32imc-unknown-none-elf`, found in `$RUSTUP_HOME` (default `~/.rustup`) or at
//!   `LINCE_C3_TOOLCHAIN` (the toolchain's root, holding `bin/cargo`);
//! - espflash 3.3.0, at `LINCE_ESPFLASH` or else on `PATH`. The 4.x releases the adapter also
//!   reviewed refuse an `esp-hal` program that carries no ESP-IDF app descriptor, and this project
//!   carries none. The confined adapter grants the dynamic loader under `/lib`, `/lib64` and
//!   `/usr/lib` only, so an espflash whose interpreter lives in `/nix/store` cannot start inside
//!   it.
//!
//! Every expected value below is a literal from the plan or the boot ROM's image format, never a
//! value the code under test computed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use std::cell::Cell;

use lince_ailuros::firmware::{self, Outcome, Record, Stage};
use lince_ailuros::profile::{self, Chip};
use lince_ailuros::project::{self, Artifact, FirmwareMode, Stale, c3};
use lince_ailuros::serial::{Cancellation, Identity};
use lince_worker::tool::cargo;
use lince_worker::tool::profile::Profile;
use lince_worker::{Budget, Cancel, ContentDir, Limits};

/// A hardware address the installation is authorized for. No device answers to it: every
/// installation below must be refused before one is reached.
const MAC: &str = "12:34:56:78:9a:bc";

/// The device side of an installation. Reaching any of it is the failure under test.
struct NoDevice;

impl project::Device for NoDevice {
    fn identify(&mut self, _: Chip) -> Result<project::ChipProbe, String> {
        unreachable!("a refused image never identifies a device")
    }
    fn write(&mut self, _: Chip, _: &[(u32, &[u8])]) -> Result<(), String> {
        unreachable!("a refused image is never written")
    }
    fn read(&mut self, _: Chip, _: u32, _: usize) -> Result<Vec<u8>, String> {
        unreachable!("a refused image is never read back")
    }
    fn restart(&mut self, _: &Cancellation) -> Result<String, String> {
        unreachable!("a refused image never restarts a device")
    }
}

/// Installs `artifact` on the C3 at `root` with an authorization reviewed for it, and says why it
/// was refused; panics if the installation path reached for a device first.
fn refused_before_any_device(root: &Path, artifact: &Artifact, chip: &str) -> String {
    let identity = Identity {
        protocol: 1,
        chip: chip.into(),
        public_key: format!("02{}", "a".repeat(64)),
        firmware: "lince-head-firmware 0.1.0".into(),
        provisioning: false,
        flash_bytes: 4 * 1024 * 1024,
        psram_bytes: 0,
    };
    let authorization = project::authorize(&identity, &identity.public_key)
        .expect("a compatible identity")
        .confirm(MAC, &artifact.fingerprint().expect("a fingerprint"))
        .expect("a confirmed address and reviewed fingerprint");
    let connected = Cell::new(false);
    let refused = project::install_on(root, artifact, &authorization, &Cancellation::default(), || {
        connected.set(true);
        Ok(NoDevice)
    })
    .expect_err("the installation is refused");
    assert!(!connected.get(), "refused only after reaching for a device: {refused}");
    refused
}

/// The plan's two scratch commands with `rustc`: the host test, built and run, and the same source
/// as a library for the C3's target. Neither starts a device. Says what the host test reported.
fn host_test_and_risc_v_library(rustc: &Path, scratch: &Path) -> String {
    // The plan's sample.rs: the C3 project's own file, under `#![no_std]`.
    let generated = c3::controller_source()
        .into_iter()
        .find(|(name, _)| *name == "src/sample.rs")
        .expect("the generated project carries sample.rs")
        .1;
    fs::create_dir_all(scratch).expect("the scratch folder");
    fs::write(scratch.join("sample.rs"), format!("#![no_std]\n{generated}")).expect("sample.rs");
    let compile = |arguments: &[&str]| {
        let output = Command::new(rustc)
            .args(arguments)
            .current_dir(scratch)
            .output()
            .unwrap_or_else(|e| panic!("{}: {e}", rustc.display()));
        assert!(
            output.status.success(),
            "rustc {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    compile(&["--edition=2024", "--test", "sample.rs", "-o", "sample-test"]);
    let run = Command::new(scratch.join("sample-test"))
        .output()
        .expect("the host test runs");
    let report = String::from_utf8_lossy(&run.stdout).into_owned();
    assert!(run.status.success(), "{report}");
    assert!(report.contains("test tests::sample_boundaries ... ok"), "{report}");
    assert!(report.contains("1 passed; 0 failed"), "{report}");

    compile(&[
        "--edition=2024",
        "--crate-type=lib",
        "--target",
        "riscv32imc-unknown-none-elf",
        "sample.rs",
    ]);
    // The library holds a RISC-V ELF32 object.
    let library = fs::read(scratch.join("libsample.rlib")).expect("the RISC-V library");
    let object = library
        .windows(7)
        .position(|window| window == b"\x7fELF\x01\x01\x01")
        .expect("the rlib carries an ELF32 object");
    assert_eq!(
        u16::from_le_bytes([library[object + 18], library[object + 19]]),
        EM_RISCV
    );
    report
}

/// The toolchain the C3 project pins, as the plan's project generator writes it.
const PINNED: &str = "1.93.0";
/// `EM_RISCV`, the ELF machine number of a RISC-V object.
const EM_RISCV: u16 = 243;
/// The first byte of every ESP image, the boot ROM's own magic.
const ESP_IMAGE_MAGIC: u8 = 0xE9;
/// The first two bytes of an ESP-IDF partition table entry (`0x50AA`, little-endian).
const PARTITION_MAGIC: [u8; 2] = [0xAA, 0x50];

/// The worker crate's `lince-bounded-worker`, which answers `bounded-tool`: `LINCE_BOUNDED_WORKER`,
/// or the one Cargo built beside this test's own target folder.
fn shim() -> PathBuf {
    if let Some(path) = std::env::var_os("LINCE_BOUNDED_WORKER") {
        return path.into();
    }
    let exe = std::env::current_exe().expect("this test's own path");
    let beside = exe
        .parent()
        .and_then(Path::parent)
        .expect("the target folder")
        .join("lince-bounded-worker");
    assert!(
        beside.is_file(),
        "build the shim first: cargo build -p lince-worker --bin lince-bounded-worker ({} is absent)",
        beside.display()
    );
    beside
}

/// The pinned toolchain's root: `LINCE_C3_TOOLCHAIN`, or rustup's own toolchain folder.
fn toolchain_root() -> PathBuf {
    if let Some(root) = std::env::var_os("LINCE_C3_TOOLCHAIN") {
        return root.into();
    }
    let rustup = std::env::var_os("RUSTUP_HOME").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").expect("HOME is set")).join(".rustup"),
        PathBuf::from,
    );
    let host = cargo::host().expect("a host this adapter was reviewed for");
    rustup.join("toolchains").join(format!("{PINNED}-{host}"))
}

/// The espflash a builder selected: `LINCE_ESPFLASH`, or the first one on `PATH` — in
/// `nix develop .#ailuros-tools`, that shell's espflash 3.3.0 from `/nix/store`, whose loader and
/// libraries the worker grants from its own ELF.
fn espflash_program() -> PathBuf {
    if let Some(path) = std::env::var_os("LINCE_ESPFLASH") {
        return path.into();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join("espflash"))
        .find(|candidate| candidate.is_file())
        .expect("espflash is on PATH or at LINCE_ESPFLASH")
}

/// What `<program> --version` prints, first line, trimmed.
fn version_line(program: &Path, flag: &str) -> String {
    let out = Command::new(program)
        .arg(flag)
        .env_clear()
        .output()
        .unwrap_or_else(|e| panic!("{} {flag}: {e}", program.display()));
    assert!(out.status.success(), "{} {flag} failed", program.display());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The second word of a `<name> <version> …` line.
fn second_word(line: &str) -> String {
    line.split_whitespace()
        .nth(1)
        .unwrap_or_else(|| panic!("no version in {line:?}"))
        .to_string()
}

#[test]
#[ignore = "needs network, rustup toolchain 1.93.0 with riscv32imc-unknown-none-elf, and espflash \
            3.3.0: nix develop .#ailuros-tools (or LINCE_ESPFLASH)"]
fn firmware_target() {
    let whole = Instant::now();
    let scratch = tempfile::tempdir().expect("scratch");
    let root = scratch.path().join("firmware/head");
    let jobs = scratch.path().join("jobs");

    // A fresh project, exactly as Lince generates it.
    c3::export(&root, profile::C3_BOARD).expect("the C3 project");
    let pin = fs::read_to_string(root.join("rust-toolchain.toml")).expect("the pin");
    assert!(
        pin.contains("channel = \"1.93.0\""),
        "the project pins the plan's toolchain: {pin}"
    );
    let lock_before = fs::read(root.join("Cargo.lock")).expect("the lockfile");

    // The builder's selections: the pinned toolchain's own `cargo`, and espflash.
    let toolchain = toolchain_root();
    let cargo_program = toolchain.join("bin/cargo");
    assert!(
        cargo_program.is_file(),
        "install the pinned toolchain: rustup toolchain install 1.93.0 --profile minimal \
         --target riscv32imc-unknown-none-elf ({} is absent)",
        cargo_program.display()
    );
    let cargo_version = second_word(&version_line(&cargo_program, "-V"));
    assert_eq!(
        cargo_version, PINNED,
        "the selected cargo is the pinned one"
    );
    // The compiler the build job is given is the one beside the selected `cargo`; its own words.
    let compiler = cargo::toolchain(&cargo_program).expect("a whole toolchain beside cargo");
    let rustc_line = version_line(&compiler.rustc, "-V");
    eprintln!("compiler: {rustc_line} ({})", compiler.rustc.display());
    assert_eq!(second_word(&rustc_line), PINNED, "{rustc_line}");
    assert!(
        compiler
            .lib
            .join("rustlib/riscv32imc-unknown-none-elf/lib")
            .is_dir(),
        "the pinned toolchain carries the C3 target's standard library"
    );
    // Results 1 and 2: the host test and the RISC-V library, from the same source.
    let mut results = firmware::Results::default();
    let sources_at_export = project::source_sha384(&root).expect("the sources");
    let report = host_test_and_risc_v_library(&compiler.rustc, &scratch.path().join("sample"));
    results.record(
        Stage::HostTests,
        Record {
            outcome: Outcome::Passed(
                report
                    .lines()
                    .find(|line| line.starts_with("test result:"))
                    .expect("the host runner reported its result")
                    .to_owned(),
            ),
            sources: sources_at_export.clone(),
        },
    );
    assert!(results.line(Stage::HostTests, &sources_at_export).contains("1 passed"));
    // A passing host test and a RISC-V library cannot stand in for a linked board image.
    assert!(results.of(Stage::TargetBuild).is_none());
    let espflash_path = espflash_program();
    let espflash_version = second_word(&version_line(&espflash_path, "--version"));
    eprintln!("espflash: {espflash_version} ({})", espflash_path.display());

    let mut tools = Profile::empty();
    for id in ["cargo.vendor", "cargo.build", "cargo.test"] {
        tools.select(id, cargo_program.clone()).expect("selected");
        tools
            .retest(id, Some(cargo_version.clone()))
            .expect("retested");
    }
    tools
        .select("espflash.save-image", espflash_path.clone())
        .expect("selected");
    tools
        .retest("espflash.save-image", Some(espflash_version.clone()))
        .expect("retested");

    let budget = Budget::new(Limits::FIRMWARE_BUILD.memory, Limits::FIRMWARE_BUILD.cores);
    let free = budget.free();
    let cancel = Cancel::new().expect("a cancel");
    let mut store = ContentDir::new(scratch.path().join("store")).expect("a store");
    fs::create_dir_all(&jobs).expect("the jobs folder");
    let shim = shim();

    // The chain, in the order `c3::steps` gives it, each step its own isolated job.
    let steps = c3::chain::plan(&root, &tools).expect("every step can run");
    let capabilities: Vec<&str> = steps.iter().map(c3::Step::capability).collect();
    assert_eq!(
        capabilities,
        ["cargo.vendor", "cargo.build", "espflash.save-image"]
    );
    let started = Instant::now();
    let absent = c3::chain::build(
        &root,
        c3::chain::Jobs {
            tools: &tools,
            shim: &shim,
            scratch: &jobs,
            budget: &budget,
            cancel: &cancel,
            store: &mut store,
        },
        None,
        c3::chain::Fetch::Never,
    )
    .expect_err("offline must not implicitly fetch even with a selected provider");
    assert!(absent.contains("esp-hal-1.0.0"), "{absent}");
    assert!(!root.join(c3::VENDOR).exists());
    assert_eq!(budget.free(), free);
    let (artifact, ran) = c3::chain::build(
        &root,
        c3::chain::Jobs {
            tools: &tools,
            shim: &shim,
            scratch: &jobs,
            budget: &budget,
            cancel: &cancel,
            store: &mut store,
        },
        None,
        c3::chain::Fetch::Missing,
    )
    .unwrap_or_else(|why| panic!("the chain did not complete: {why}"));
    eprintln!("chain: completed in {:.1} s", started.elapsed().as_secs_f64());
    for step in &ran {
        eprintln!("{}: provider version {:?}", step.capability, step.version);
        for line in step.held.iter().chain(&step.diagnostics) {
            eprintln!("{}: {line}", step.capability);
        }
        assert!(step.skipped.is_none(), "a fresh project vendors once: {step:?}");
    }
    assert_eq!(ran.len(), 3, "three jobs, one per step");
    assert_eq!(budget.free(), free, "every lease came back");
    assert!(
        root.join(c3::VENDOR).join("esp-hal-1.0.0/Cargo.toml").is_file(),
        "the vendored registry holds the board layer the manifest names"
    );

    // Ailuros 14, host tests as their own confined job: the controller's portable sources, as the
    // project folder keeps them, compiled for this host and run offline with no dependency. The
    // known sequence (`01 00 55 05`, `02 00 aa 0a`) is the driver test, and it passes.
    let (tests, tested) = c3::chain::host_tests(
        &root,
        c3::chain::Jobs {
            tools: &tools,
            shim: &shim,
            scratch: &jobs,
            budget: &budget,
            cancel: &cancel,
            store: &mut store,
        },
    )
    .unwrap_or_else(|why| panic!("the host tests did not run: {why}"));
    for (name, passed) in &tests {
        eprintln!("host test {name}: {}", if *passed { "passed" } else { "failed" });
    }
    assert_eq!(tested.capability, "cargo.test");
    assert_eq!(tested.version.as_deref(), Some(PINNED));
    for line in tested.held.iter().chain(&tested.diagnostics) {
        eprintln!("cargo.test: {line}");
    }
    let known = "driver::tests::the_same_logic_runs_on_a_recorded_board".to_owned();
    assert!(tests.contains(&(known, true)), "{tests:?}");
    assert!(tests.iter().all(|(_, passed)| *passed), "{tests:?}");
    assert_eq!(budget.free(), free, "every lease came back");

    // `--locked`: the build changed nothing about the dependency set.
    assert_eq!(
        fs::read(root.join("Cargo.lock")).expect("the lockfile"),
        lock_before,
        "Cargo.lock is unchanged after the locked build"
    );

    // The debug ELF: a 32-bit little-endian RISC-V object with its debug sections, compiled by the
    // pinned compiler, which records itself in `.comment`.
    let elf = fs::read(root.join("build").join(c3::DEBUG_ELF)).expect("the kept debug ELF");
    assert_eq!(&elf[..4], b"\x7fELF");
    assert_eq!(elf[4], 1, "ELFCLASS32");
    assert_eq!(elf[5], 1, "little-endian");
    assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), EM_RISCV);
    let contains = |needle: &[u8]| elf.windows(needle.len()).any(|window| window == needle);
    assert!(
        contains(b"rustc version 1.93.0 ("),
        "the ELF's .comment names the pinned compiler"
    );
    assert!(
        contains(b".debug_info"),
        "a debug ELF keeps its debug sections"
    );

    // The image espflash wrote, read at the three offsets the boot ROM reads.
    let merged = fs::read(root.join("build").join(c3::MERGED)).expect("the kept merged image");
    assert_eq!(merged[0], ESP_IMAGE_MAGIC, "the boot loader begins the map");
    assert_eq!(
        merged[0x8000..0x8002],
        PARTITION_MAGIC,
        "the partition table"
    );
    assert_eq!(merged[0x10000], ESP_IMAGE_MAGIC, "the application image");

    // Adopted by the chain: three images at three offsets, verified against the project and the
    // board.
    let placed: Vec<(&str, u32)> = artifact
        .images
        .iter()
        .map(|image| (image.path.as_str(), image.offset))
        .collect();
    assert_eq!(
        placed,
        [
            ("bootloader.bin", 0),
            ("partition-table.bin", 0x8000),
            ("head.bin", 0x10000)
        ]
    );
    let images = artifact.verify(&root).expect("Artifact::verify passes");
    assert_eq!(images.len(), 3);
    assert_eq!(
        images[0][0], ESP_IMAGE_MAGIC,
        "the boot loader starts with 0xE9"
    );
    assert_eq!(images[1][..2], PARTITION_MAGIC);
    assert_eq!(images[2][0], ESP_IMAGE_MAGIC);
    assert_eq!(
        images[2][..],
        merged[0x10000..0x10000 + images[2].len()],
        "the application is the merged map's own bytes at 0x10000"
    );
    assert_eq!(artifact.chip, "esp32c3");
    assert_eq!(artifact.target, "riscv32imc-unknown-none-elf");
    // The build record: the compiler the ELF names, the locked features and the debug ELF itself.
    let built = artifact.build.as_ref().expect("a C3 artifact records its build");
    assert!(
        built.compiler.starts_with("rustc version 1.93.0 ("),
        "{}",
        built.compiler
    );
    assert_eq!(built.locked.features, ["wired"]);
    assert_eq!(built.locked.toolchain, PINNED);
    assert_eq!(
        fs::read(root.join("build").join(c3::DEBUG_ELF)).expect("the kept debug ELF"),
        elf,
        "the debug ELF is kept beside the images"
    );
    assert_eq!(built.revision, None, "a bench exercise binds no board revision");

    let c3_profile = project::board(&root).expect("the board");
    let bindings = c3::bindings(&root).expect("the pin map");
    let source = project::source_sha384(&root).expect("the sources");
    assert_eq!(source, sources_at_export, "building changed no source");
    // Result 3: the separately linked board image, kept apart from the first two.
    results.record(
        Stage::TargetBuild,
        Record {
            outcome: Outcome::Passed(format!(
                "image {}",
                artifact.fingerprint().expect("a fingerprint")
            )),
            sources: source.clone(),
        },
    );
    assert!(results.line(Stage::HostTests, &source).starts_with("passed · test result:"));
    assert!(results.line(Stage::TargetBuild, &source).starts_with("passed · image "));
    assert!(results.line(Stage::Installation, &source).starts_with("not run · "));
    let fingerprint = artifact.fingerprint().expect("a fingerprint");
    project::admits(&artifact, &c3_profile, &bindings, &source, &fingerprint)
        .expect("the fresh image is admitted");

    // A bench image binds no verified board revision, so even the fresh image never reaches a
    // device.
    let unbound = refused_before_any_device(&root, &artifact, "esp32c3");
    assert!(unbound.contains("verified board revision"), "{unbound}");

    // An S3 artifact fed to the C3 selection is refused before any device write: by `admits`,
    // and by the installation path itself before it reaches a device.
    let s3 = Artifact {
        version: 1,
        mode: FirmwareMode::Workflow,
        chip: "esp32s3".into(),
        idf: "5.5.2".into(),
        flash_bytes: 16 * 1024 * 1024,
        source_sha384: artifact.source_sha384.clone(),
        bindings_sha384: artifact.bindings_sha384.clone(),
        target: String::new(),
        images: artifact.images.clone(),
        build: None,
    };
    let s3_fingerprint = s3.fingerprint().expect("a fingerprint");
    assert_eq!(
        project::admits(&s3, &c3_profile, &bindings, &source, &s3_fingerprint),
        Err(Stale::WrongChip {
            expected: "esp32c3".into(),
            found: "esp32s3".into()
        })
    );
    let refused = refused_before_any_device(&root, &s3, "esp32c3");
    assert!(refused.contains("built for another controller"), "{refused}");
    // Authorized for the S3 itself, it is still refused against the C3 board.
    let refused = refused_before_any_device(&root, &s3, "esp32s3");
    assert!(refused.contains("built for another controller"), "{refused}");

    // A pin moved after compilation: the image is stale and refused, naming the pin bindings.
    let mut moved = bindings.clone();
    moved
        .by_signal
        .get_mut("indicator")
        .expect("indicator")
        .gpio = 9;
    c3::write_bindings(&root, &moved).expect("the moved pin is saved");
    let reread = c3::bindings(&root).expect("the saved pin map");
    assert_eq!(reread.by_signal["indicator"].gpio, 9);
    let stale = project::admits(
        &artifact,
        &c3_profile,
        &reread,
        &project::source_sha384(&root).expect("the sources"),
        &fingerprint,
    )
    .expect_err("a pin change after compilation is refused");
    assert!(matches!(stale, Stale::PinsChanged { .. }), "{stale}");
    assert_eq!(stale.field(), "pin bindings");
    // The installation path refuses it too, before any device, and the target build shows stale.
    let refused = refused_before_any_device(&root, &artifact, "esp32c3");
    assert!(refused.contains("pin bindings"), "{refused}");
    let moved_sources = project::source_sha384(&root).expect("the sources");
    assert_ne!(moved_sources, source);
    assert!(results.of(Stage::Installation).is_none());
    assert!(
        results.line(Stage::TargetBuild, &moved_sources).starts_with("stale · "),
        "{}",
        results.line(Stage::TargetBuild, &moved_sources)
    );

    // Editing just the document cannot produce an image with the old
    // Rust peripheral and the new map. Apply the Inspector's source edit
    // and rebuild against the already locked registry, without a fetch.
    let conflict = c3::tree(&root, Chip::Esp32C3).expect_err("the firmware still uses GPIO8");
    assert!(conflict.contains("pin_indicator") && conflict.contains("GPIO9"), "{conflict}");
    let main_path = root.join("src/main.rs");
    let main = fs::read(&main_path).unwrap();
    let edited = c3::pins::remap(&main, &bindings, &reread).unwrap();
    assert!(std::str::from_utf8(&edited).unwrap().contains("pin_indicator = peripherals.GPIO9;"));
    fs::write(&main_path, &edited).unwrap();
    // Another build may already own the local Cargo output. It must
    // survive the confined rebuild and cannot supply its linked program.
    let prior_target = root.join("target");
    assert!(!prior_target.exists(), "the earlier worker leaked its target tree");
    fs::create_dir(&prior_target).unwrap();
    let sentinel = prior_target.join("previous-output");
    fs::write(&sentinel, b"unrelated").unwrap();
    let (rebuilt, again) = c3::chain::build(
        &root,
        c3::chain::Jobs {
            tools: &tools,
            shim: &shim,
            scratch: &jobs,
            budget: &budget,
            cancel: &cancel,
            store: &mut store,
        },
        None,
        c3::chain::Fetch::Never,
    )
    .expect("link the changed board program offline");
    assert_eq!(fs::read(&sentinel).unwrap(), b"unrelated");
    assert_eq!(fs::read_dir(&prior_target).unwrap().count(), 1);
    assert_eq!(again.len(), 3);
    assert!(again[0].skipped.is_some(), "the original vendor tree was not reused");
    assert!(again[1..].iter().all(|step| step.skipped.is_none()));
    assert_eq!(budget.free(), free);
    assert_eq!(fs::read(&main_path).unwrap(), edited);
    assert_eq!(fs::read(root.join("Cargo.lock")).unwrap(), lock_before);
    assert_eq!(rebuilt.bindings_sha384, c3::bindings_sha384(&reread).unwrap());
    assert_eq!(rebuilt.source_sha384, project::source_sha384(&root).unwrap());
    let next = rebuilt.verify(&root).expect("verify the rebuilt map");
    assert_eq!(images[0], next[0], "unchanged boot loader");
    assert_eq!(images[1], next[1], "unchanged partition table");
    assert_ne!(images[2], next[2], "the application must drive the moved pin");
    assert!(rebuilt.build.as_ref().unwrap().revision.is_none());
    // A partially available registry must name the missing package
    // even if a network-capable vendor job was explicitly selected.
    let hal = root.join(c3::VENDOR).join("esp-hal-1.0.0");
    let saved = scratch.path().join("detached-board-layer");
    fs::rename(&hal, &saved).unwrap();
    let absent = c3::chain::build(
        &root,
        c3::chain::Jobs {
            tools: &tools,
            shim: &shim,
            scratch: &jobs,
            budget: &budget,
            cancel: &cancel,
            store: &mut store,
        },
        None,
        c3::chain::Fetch::Missing,
    )
    .expect_err("do not merge or fetch into an existing registry");
    assert!(absent.contains("esp-hal-1.0.0"), "{absent}");
    assert!(!hal.exists());
    assert_eq!(budget.free(), free);
    fs::rename(saved, hal).unwrap();
    eprintln!("GPIO8 → GPIO9: rebuilt offline and verified the changed application at 0x10000");

    eprintln!(
        "the chain ran end to end in {:.1} s",
        whole.elapsed().as_secs_f64()
    );
}
