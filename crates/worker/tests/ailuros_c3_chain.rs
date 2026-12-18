//! The ESP32-C3 firmware chain, run for real (Ailuros 14, "Test `firmware_target`").
//!
//! `lince_ailuros::project::c3` describes three jobs and starts none of them; this crate's
//! reviewed adapters are what run them. Here the two meet: a freshly exported C3 project goes
//! through `c3::steps` — `cargo.vendor`, `cargo.build`, `espflash.save-image` — each dispatched
//! as its own confined job through [`tool::run`] and the bounded-worker shim, and the image that
//! comes back is adopted with `c3::adopt_build`. Nothing here starts Cargo, `rustc` or espflash
//! directly; the only programs this file starts itself are `--version` queries, which is how a
//! builder tells the worker's profile which version it selected.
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

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use lince_ailuros::profile::{self, Chip};
use lince_ailuros::project::{self, Artifact, FirmwareMode, Stale, c3};
use lince_ailuros::serial::Cancellation;
use lince_worker::tool::profile::Profile;
use lince_worker::tool::{self, Outcome2, cargo, espflash, prepare, prepare_tree};
use lince_worker::{Budget, Cancel, Closure, ContentDir, Input, Limits, SealedBlob};

/// The toolchain the C3 project pins, as the plan's project generator writes it.
const PINNED: &str = "1.93.0";
/// `EM_RISCV`, the ELF machine number of a RISC-V object.
const EM_RISCV: u16 = 243;
/// The first byte of every ESP image, the boot ROM's own magic.
const ESP_IMAGE_MAGIC: u8 = 0xE9;
/// The first two bytes of an ESP-IDF partition table entry (`0x50AA`, little-endian).
const PARTITION_MAGIC: [u8; 2] = [0xAA, 0x50];

fn shim() -> PathBuf {
    env!("CARGO_BIN_EXE_lince-bounded-worker").into()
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

/// The project tree the confined Cargo jobs are handed: exactly what `c3::tree` names.
fn closure_of(root: &Path) -> Closure {
    let mut closure = Closure::new();
    for (path, bytes) in c3::tree(root, Chip::Esp32C3).expect("the project tree") {
        closure.add_at(&path, bytes).expect("a tree member");
    }
    closure
}

/// One step's outcome, which must be a completion: anything else ends the test with the
/// worker's own words.
fn completed(
    step: &str,
    outcome: Outcome2,
    started: Instant,
) -> Vec<lince_worker::staging::Adopted> {
    match outcome {
        Outcome2::Completed {
            outputs,
            diagnostics,
            version,
            enforcement,
            ..
        } => {
            eprintln!(
                "{step}: completed in {:.1} s, provider version {version:?}",
                started.elapsed().as_secs_f64()
            );
            for line in enforcement.lines() {
                eprintln!("{step}: held: {line}");
            }
            for line in diagnostics {
                eprintln!("{step}: {line}");
            }
            outputs
        }
        other => panic!("{step} did not complete: {}", other.words()),
    }
}

#[test]
#[ignore = "needs network, rustup toolchain 1.93.0 with riscv32imc-unknown-none-elf, and espflash \
            3.3.0: nix develop .#ailuros-tools (or LINCE_ESPFLASH)"]
fn firmware_target_links_a_c3_image_through_isolated_jobs() {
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
    let espflash_path = espflash_program();
    let espflash_version = second_word(&version_line(&espflash_path, "--version"));
    eprintln!("espflash: {espflash_version} ({})", espflash_path.display());

    let mut tools = Profile::empty();
    for id in ["cargo.vendor", "cargo.build"] {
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

    // The chain, in the order `c3::steps` gives it, each step its own isolated job.
    let steps = c3::steps(&root, Chip::Esp32C3).expect("the three steps");
    let capabilities: Vec<&str> = steps.iter().map(c3::Step::capability).collect();
    assert_eq!(
        capabilities,
        ["cargo.vendor", "cargo.build", "espflash.save-image"]
    );
    let mut elf_path: Option<PathBuf> = None;
    let mut outputs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for step in &steps {
        let adapter = tool::adapter(step.capability()).expect("a registered capability");
        let provider = tools.provider(adapter.id).expect("a selected provider");
        assert!(
            provider.reviewed,
            "{} {:?} is reviewed",
            adapter.id, provider.version
        );
        let started = Instant::now();
        match step {
            c3::Step::Vendor { manifest, into, .. } => {
                assert_eq!(manifest, cargo::MANIFEST);
                let inv = prepare_tree(adapter, &closure_of(&root), BTreeMap::new(), None, &jobs)
                    .expect("a prepared vendor job")
                    .produces_into(into)
                    .provided_by(provider)
                    .confined_by(shim());
                let outcome = tool::run(inv, &budget, &cancel, &mut store);
                completed(adapter.id, outcome, started);
                assert!(
                    Path::new(into).join("esp-hal-1.0.0/Cargo.toml").is_file(),
                    "the vendored registry holds the board layer the manifest names"
                );
            }
            c3::Step::Build {
                manifest,
                target,
                vendored,
                elf,
                ..
            } => {
                assert_eq!(manifest, cargo::MANIFEST);
                assert_eq!(target, "riscv32imc-unknown-none-elf");
                let inv = prepare_tree(
                    adapter,
                    &closure_of(&root),
                    BTreeMap::from([("target", target.as_str())]),
                    Some(Path::new(vendored)),
                    &jobs,
                )
                .expect("a prepared build")
                .produces_into(root.join(cargo::TARGET_DIR))
                .provided_by(provider)
                .confined_by(shim());
                let outcome = tool::run(inv, &budget, &cancel, &mut store);
                completed(adapter.id, outcome, started);
                elf_path = Some(root.join(elf));
            }
            c3::Step::Image {
                chip, elf, output, ..
            } => {
                assert_eq!(chip, "esp32c3");
                assert_eq!(output, "firmware.bin");
                let elf_bytes = fs::read(root.join(elf)).expect("the linked program");
                let inv = prepare(
                    adapter,
                    BTreeMap::from([(
                        espflash::ELF,
                        Input::Sealed(SealedBlob::from_bytes("elf", &elf_bytes).expect("sealed")),
                    )]),
                    BTreeMap::from([("chip", chip.as_str())]),
                    &jobs,
                )
                .expect("a prepared image job")
                .provided_by(provider)
                .confined_by(shim());
                let outcome = tool::run(inv, &budget, &cancel, &mut store);
                let adopted = completed(adapter.id, outcome, started);
                assert_eq!(adopted.len(), 1, "one image: the whole flash map");
                assert_eq!(adopted[0].name, "firmware.bin");
                let bytes = fs::read(&adopted[0].kept).expect("the adopted image");
                assert_eq!(
                    *blake3::hash(&bytes).as_bytes(),
                    *adopted[0].hash.as_bytes()
                );
                outputs.insert(output.clone(), bytes);
            }
        }
        assert_eq!(budget.free(), free, "{}: the lease came back", adapter.id);
    }

    // `--locked`: the build changed nothing about the dependency set.
    assert_eq!(
        fs::read(root.join("Cargo.lock")).expect("the lockfile"),
        lock_before,
        "Cargo.lock is unchanged after the locked build"
    );

    // The debug ELF: a 32-bit little-endian RISC-V object with its debug sections, compiled by the
    // pinned compiler, which records itself in `.comment`.
    let elf_path = elf_path.expect("the build step ran");
    let elf = fs::read(&elf_path).expect("the debug ELF exists");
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
    let merged = outputs
        .get("firmware.bin")
        .expect("the merged image")
        .clone();
    assert_eq!(merged[0], ESP_IMAGE_MAGIC, "the boot loader begins the map");
    assert_eq!(
        merged[0x8000..0x8002],
        PARTITION_MAGIC,
        "the partition table"
    );
    assert_eq!(merged[0x10000], ESP_IMAGE_MAGIC, "the application image");

    // Adopted: three images at three offsets, verified against the project and the board.
    let artifact = c3::adopt_build(&root, &outputs, &elf).expect("the adopted build");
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
    let fingerprint = artifact.fingerprint().expect("a fingerprint");
    project::admits(&artifact, &c3_profile, &bindings, &source, &fingerprint)
        .expect("the fresh image is admitted");

    // An S3 artifact fed to the C3 selection is refused before any device write: by `admits`,
    // and by the installation path itself before it opens a port.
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
    let absent_port = scratch.path().join("no-such-port");
    let refused = project::flash(
        &root,
        &s3,
        &s3_fingerprint,
        absent_port.to_str().expect("a UTF-8 path"),
        "00:00:00:00:00:00",
        project::Toolchain::Environment,
        &Cancellation::default(),
    )
    .expect_err("an S3 image is never installed on the C3");
    assert!(
        refused.contains("built for another controller"),
        "{refused}"
    );
    assert!(!absent_port.exists(), "nothing was opened or written");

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

    eprintln!(
        "the chain ran end to end in {:.1} s",
        whole.elapsed().as_secs_f64()
    );
}
