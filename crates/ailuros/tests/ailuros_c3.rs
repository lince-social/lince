// non-lean-yet

//! `firmware_target` and `bench_firmware` from Ailuros 14.
//!
//! No test here opens a port, probes a chip, flashes an image or reads a
//! device. Every refusal is decided from the project files alone, which is the
//! point: a stale image must be rejected before any device write.

#![cfg(test)]

use std::{collections::BTreeMap, fs, path::Path};

use lince_ailuros::{
    firmware::{self, Outcome, Record, Stage},
    profile::{self, Chip},
    project::{
        self, Artifact, FirmwareMode, PinBindings, PinRole, RecoveryMode, Stale,
        c3, counter,
        revision::{self, Pad, Revision},
    },
    serial::{Cancellation, Identity},
};

const PARTITION_ENTRIES: [(u8, u8, u32, u32); 3] = [
    (1, 2, 0x9000, 0x6000),
    (1, 1, 0xf000, 0x1000),
    (0, 0, 0x10000, 0x177000),
];

fn partition_table() -> Vec<u8> {
    let mut table = Vec::new();
    for (kind, subtype, offset, size) in PARTITION_ENTRIES {
        let mut entry = [0_u8; 32];
        entry[..2].copy_from_slice(&0x50aa_u16.to_le_bytes());
        entry[2] = kind;
        entry[3] = subtype;
        entry[4..8].copy_from_slice(&offset.to_le_bytes());
        entry[8..12].copy_from_slice(&size.to_le_bytes());
        table.extend_from_slice(&entry);
    }
    table
}

/// The three images a merged flash image holds, by the bytes this fixture puts in it. The boot
/// loader begins with the ESP image magic, as a real one does.
fn bootloader() -> Vec<u8> {
    [&[c3::IMAGE_MAGIC][..], &[0x11; 63]].concat()
}

const APPLICATION_BYTES: [u8; 256] = [0x22; 256];

/// One merged flash image, the way `espflash save-image --merge --skip-padding` writes it: each
/// segment at its real flash offset, the gaps filled with the erase pattern, and nothing after the
/// application.
///
/// The span between the partition table and the application — `0x9000` to `0x10000` — is the
/// retained configuration and identity storage, and it is erase pattern here exactly as espflash
/// leaves it. `adopt_build` drops that span rather than installing it.
fn merged() -> Vec<u8> {
    let mut image = vec![c3::ERASED; c3::APPLICATION_OFFSET as usize];
    let table = partition_table();
    image[..bootloader().len()].copy_from_slice(&bootloader());
    let start = c3::PARTITION_TABLE_OFFSET as usize;
    image[start..start + table.len()].copy_from_slice(&table);
    image.extend_from_slice(&APPLICATION_BYTES);
    image
}

/// What an isolated job returns, by the one name [`c3::OUTPUTS`] admits.
fn outputs() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([(c3::MERGED.to_owned(), merged())])
}

/// The compiler line rustc 1.93.0 writes into an ELF's `.comment` section.
const COMPILER: &str = "rustc version 1.93.0 (254b59607 2026-01-19)";

/// Where [`APPLICATION_BYTES`]' image header says the application enters (bytes 4..8).
const APPLICATION_ENTRY: u32 = 0x2222_2222;

/// A minimal 32-bit little-endian ELF the way a linked build leaves one, reduced to what an
/// artifact reads from it: the machine, the entry address, a `.comment` section naming the
/// compiler and a `.debug_info` section.
fn elf_with(machine: u16, entry: u32, comment: &str, debug: bool) -> Vec<u8> {
    let names = b"\0.shstrtab\0.comment\0.debug_info\0";
    let comment = [b"Linker: LLD 21.1.2\0".as_slice(), comment.as_bytes(), b"\0"].concat();
    let debug_info: &[u8] = if debug { &[0x2a; 16] } else { &[] };
    let mut elf = vec![0_u8; 52];
    elf[..7].copy_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1]);
    elf[16..18].copy_from_slice(&2_u16.to_le_bytes());
    elf[18..20].copy_from_slice(&machine.to_le_bytes());
    elf[20..24].copy_from_slice(&1_u32.to_le_bytes());
    elf[24..28].copy_from_slice(&entry.to_le_bytes());
    let mut sections = vec![(0_u32, 0_u32, 0_usize, 0_usize)];
    for (name, kind, bytes) in [
        (1_u32, 3_u32, names.as_slice()),
        (11, 1, comment.as_slice()),
        (20, 1, debug_info),
    ] {
        sections.push((name, kind, elf.len(), bytes.len()));
        elf.extend_from_slice(bytes);
    }
    let table = elf.len() as u32;
    for (name, kind, offset, size) in sections {
        let mut header = [0_u8; 40];
        header[..4].copy_from_slice(&name.to_le_bytes());
        header[4..8].copy_from_slice(&kind.to_le_bytes());
        header[16..20].copy_from_slice(&(offset as u32).to_le_bytes());
        header[20..24].copy_from_slice(&(size as u32).to_le_bytes());
        elf.extend_from_slice(&header);
    }
    elf[32..36].copy_from_slice(&table.to_le_bytes());
    elf[40..42].copy_from_slice(&52_u16.to_le_bytes());
    elf[46..48].copy_from_slice(&40_u16.to_le_bytes());
    elf[48..50].copy_from_slice(&4_u16.to_le_bytes());
    elf[50..52].copy_from_slice(&1_u16.to_le_bytes());
    elf
}

/// The debug ELF of the fixture application.
fn debug_elf() -> Vec<u8> {
    elf_with(243, APPLICATION_ENTRY, COMPILER, true)
}

fn c3_project(folder: &Path) -> Artifact {
    c3::export(folder, profile::C3_BOARD).unwrap();
    c3::adopt_build(folder, &outputs(), &debug_elf()).unwrap()
}

#[test]
fn firmware_target_separates_three_results_and_rejects_a_stale_image() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = c3_project(folder.path());
    assert_eq!(artifact.chip, "esp32c3");
    assert_eq!(artifact.target, "riscv32imc-unknown-none-elf");
    assert_eq!(artifact.target().unwrap(), "riscv32imc-unknown-none-elf");
    assert_eq!(artifact.flash_bytes, 4 * 1024 * 1024);
    assert_eq!(artifact.images.len(), 3);
    assert_eq!(artifact.verify(folder.path()).unwrap().len(), 3);

    // The host test, the RISC-V library build and the separately linked board
    // image are three results, never one. A missing device leaves the first
    // two intact.
    let sources = artifact.source_sha384.clone();
    let ran = |outcome: Outcome| Record {
        outcome,
        sources: sources.clone(),
    };
    let mut results = firmware::Results::default();
    results.record(Stage::HostTests, ran(Outcome::Passed("host tests".into())));
    results.record(Stage::TargetBuild, ran(Outcome::Passed("target build".into())));
    results.record(
        Stage::Simulation,
        ran(Outcome::Unavailable("No emulator admits a C3 image".into())),
    );
    results.record(
        Stage::Installation,
        ran(Outcome::Unavailable("No identified board is connected".into())),
    );
    assert_eq!(Stage::ALL.len(), 5);
    assert_eq!(
        Stage::ALL
            .iter()
            .filter(|stage| results.of(**stage).is_some_and(|r| r.outcome.passed()))
            .count(),
        2
    );
    assert_ne!(results.of(Stage::Simulation), results.of(Stage::Installation));
    assert!(results.line(Stage::Simulation, &sources).starts_with("unavailable · "));
    assert!(results.line(Stage::Enrollment, &sources).starts_with("not run · "));

    let profile = project::board(folder.path()).unwrap();
    let bindings = c3::bindings(folder.path()).unwrap();
    let source = artifact.source_sha384.clone();
    let fingerprint = artifact.fingerprint().unwrap();
    project::admits(&artifact, &profile, &bindings, &source, &fingerprint).unwrap();

    // Change a pin after compilation and the image is refused, before any
    // device write, naming the pin bindings.
    let mut moved = bindings.clone();
    moved.by_signal.get_mut("indicator").unwrap().gpio = 9;
    let stale = project::admits(&artifact, &profile, &moved, &source, &fingerprint).unwrap_err();
    assert!(matches!(stale, Stale::PinsChanged { .. }));
    assert_eq!(stale.field(), "pin bindings");
    assert!(stale.to_string().contains("compile the project again"));

    // A changed source is its own refusal, not a pin refusal.
    let changed = project::admits(
        &artifact,
        &profile,
        &bindings,
        &"0".repeat(96),
        &fingerprint,
    )
    .unwrap_err();
    assert!(matches!(changed, Stale::SourceChanged { .. }));

    // A reviewed fingerprint that no longer matches is its own refusal too.
    let reviewed =
        project::admits(&artifact, &profile, &bindings, &source, &"0".repeat(96)).unwrap_err();
    assert!(matches!(reviewed, Stale::Fingerprint { .. }));
}

#[test]
fn an_s3_artifact_is_refused_for_the_c3_selection_before_any_device_write() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = c3_project(folder.path());
    let c3_profile = project::board(folder.path()).unwrap();
    let bindings = c3::bindings(folder.path()).unwrap();

    // An image compiled for the qualified S3 camera board, fed to the C3.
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
    let fingerprint = s3.fingerprint().unwrap();
    let refused = project::admits(
        &s3,
        &c3_profile,
        &bindings,
        &artifact.source_sha384,
        &fingerprint,
    )
    .unwrap_err();
    assert_eq!(
        refused,
        Stale::WrongChip {
            expected: "esp32c3".into(),
            found: "esp32s3".into()
        }
    );
    assert_eq!(refused.field(), "chip");
    // `verify` refuses it a second time, independently of `admits`.
    assert!(s3.verify(folder.path()).is_err());

    // A C3 image that declares the wrong Rust target is a target refusal.
    let mut wrong = artifact.clone();
    wrong.target = "xtensa-esp32s3-espidf".into();
    let target = project::admits(
        &wrong,
        &c3_profile,
        &bindings,
        &artifact.source_sha384,
        &wrong.fingerprint().unwrap(),
    )
    .unwrap_err();
    assert!(matches!(target, Stale::WrongTarget { .. }));
}

#[test]
fn the_c3_profile_refuses_memory_it_does_not_have_and_the_s3_is_unchanged() {
    let c3 = profile::builtin(profile::C3_BOARD).unwrap();
    c3.validate().unwrap();
    assert_eq!(c3.chip(), Ok(Chip::Esp32C3));
    assert_eq!(c3.name, "ESP32-C3-DevKitM-1");
    assert!(c3.reference.contains("ESP32-C3-DevKitM-1"));
    assert_eq!(
        profile::architecture(Chip::Esp32C3),
        profile::Architecture {
            isa: "rv32imc",
            target: "riscv32imc-unknown-none-elf"
        }
    );

    let mut with_psram = c3.clone();
    with_psram.psram = Some(profile::Psram {
        mode: profile::PsramMode::Quad,
        speed_mhz: 40,
    });
    assert!(with_psram.validate().unwrap_err().contains("`psram`"));

    let camera = profile::builtin("goouuu-esp32s3-cam-v1.5").unwrap();
    let mut with_camera = c3.clone();
    with_camera.camera = camera.camera.clone();
    assert!(with_camera.validate().unwrap_err().contains("`camera`"));

    // The S3 profiles and the default selection did not move.
    assert_eq!(profile::DEFAULT_BOARD, "esp32s3");
    let s3 = profile::builtin(profile::DEFAULT_BOARD).unwrap();
    assert_eq!(s3.chip, "esp32s3");
    assert_eq!(s3.minimum_flash_bytes, 4 * 1024 * 1024);
    assert!(s3.psram.is_none() && s3.camera.is_none());
    assert_eq!(camera.minimum_flash_bytes, 16 * 1024 * 1024);
    assert_eq!(camera.camera.as_ref().unwrap().xclk_hz, 8_000_000);
    assert_eq!(
        profile::architecture(Chip::Esp32S3).target,
        "xtensa-esp32s3-espidf"
    );
    let ids: Vec<&str> = profile::catalog().into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["esp32s3", "goouuu-esp32s3-cam-v1.5", "esp32c3"]);
}

#[test]
fn an_image_outside_the_installable_offsets_is_still_refused() {
    let folder = tempfile::tempdir().unwrap();
    let mut artifact = c3_project(folder.path());
    assert_eq!(
        project::installable_offsets(Chip::Esp32C3),
        [0, 0x8000, 0x10000].as_slice()
    );
    assert_eq!(
        project::installable_offsets(Chip::Esp32S3),
        [0, 0x8000, 0x10000].as_slice()
    );
    assert!(
        project::protected_storage(Chip::Esp32C3)
            .iter()
            .any(|(offset, length)| *offset == 0x9000 && *length == 0x6000)
    );
    // The protected configuration/identity storage starts at 0x9000.
    let build = folder.path().join("build");
    fs::rename(build.join("bootloader.bin"), build.join("moved.bin")).unwrap();
    artifact.images[0].offset = 0x9000;
    artifact.images[0].path = "moved.bin".into();
    assert!(
        artifact
            .verify(folder.path())
            .unwrap_err()
            .contains("protected configuration/identity storage")
    );
}

#[test]
fn a_build_is_described_but_never_started_and_a_recovery_trial_is_not_automated() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    let request = project::build_request(folder.path(), Chip::Esp32C3).unwrap();
    assert_eq!(request.target, "riscv32imc-unknown-none-elf");
    assert_eq!(request.manifest, "Cargo.toml");
    assert_eq!(request.locked.profile, "release");
    assert_eq!(request.locked.toolchain, c3::RUST_TOOLCHAIN);
    let arguments = request.arguments();
    assert_eq!(arguments[0], "build");
    assert!(arguments.contains(&"--locked".to_owned()));
    assert!(arguments.contains(&"--offline".to_owned()));
    // Nothing was compiled, linked or written by describing the job.
    assert!(!folder.path().join("target").exists());
    assert!(!folder.path().join("build").exists());

    let locked = project::locked(folder.path()).unwrap();
    locked.locked_matches(&request.locked).unwrap();
    let mut other = locked.clone();
    other.lockfile_sha384 = "f".repeat(96);
    assert!(
        locked
            .locked_matches(&other)
            .unwrap_err()
            .contains("`lockfile_sha384`")
    );

    // An unexpected output from the job is refused by name.
    let mut tampered = outputs();
    tampered.insert("extra.bin".to_owned(), vec![0; 4]);
    assert!(
        c3::adopt_build(folder.path(), &tampered, &debug_elf())
            .unwrap_err()
            .contains("extra.bin")
    );

    let profile = project::board(folder.path()).unwrap();
    let recovery = project::recovery(&profile);
    assert!(matches!(recovery.mode, RecoveryMode::RomBootloader { .. }));
    assert!(recovery.entry.contains("download mode"));
    // The physical recovery test happens on an identified board, so no trial
    // is recorded here.
    assert_eq!(recovery.evidence, None);
}

#[test]
fn installation_requires_a_device_grant_and_never_a_port_alone() {
    let identity = Identity {
        protocol: 1,
        chip: "esp32c3".into(),
        public_key: format!("02{}", "a".repeat(64)),
        firmware: "lince-head-firmware 0.1.0".into(),
        provisioning: false,
        flash_bytes: 4 * 1024 * 1024,
        psram_bytes: 0,
    };
    let authorization = project::authorize(&identity, &identity.public_key).unwrap();
    assert_eq!(authorization.device(), Some(identity.public_key.as_str()));
    assert_eq!(authorization.chip(), "esp32c3");
    // Unbound: no hardware address and no reviewed artifact yet.
    assert_eq!(authorization.mac(), "");
    assert_eq!(authorization.fingerprint(), "");
    let bound = authorization
        .clone()
        .confirm("12:34:56:78:9a:bc", &"c".repeat(96))
        .unwrap();
    assert_eq!(bound.mac(), "12:34:56:78:9a:bc");
    assert!(
        authorization
            .clone()
            .confirm("not-a-mac", &"c".repeat(96))
            .is_err()
    );
    assert!(authorization.confirm("12:34:56:78:9a:bc", "short").is_err());
    // Another identity cannot stand in for the admitted one.
    assert!(project::authorize(&identity, &format!("03{}", "a".repeat(64))).is_err());
    let mut other = identity.clone();
    other.chip = "esp32".into();
    assert!(project::authorize(&other, &other.public_key).is_err());
}

/// What a confined Cargo build is handed: the project as a tree, and nothing beside it.
#[test]
fn a_staged_tree_carries_the_project_and_nothing_beside_it() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    // A private sibling left beside the project. Nothing walks the folder, so it is absent for a
    // structural reason: it was never named.
    fs::write(folder.path().join("salary.txt"), b"private").unwrap();
    // A module the builder added travels with the sources; a note beside it does not.
    fs::create_dir_all(folder.path().join("src/filters")).unwrap();
    fs::write(folder.path().join("src/filters/mod.rs"), b"pub fn mean() {}\n").unwrap();
    fs::write(folder.path().join("src/filters/notes.txt"), b"private").unwrap();

    let tree = c3::tree(folder.path(), Chip::Esp32C3).unwrap();
    assert_eq!(tree["src/filters/mod.rs"], b"pub fn mean() {}\n");
    assert!(!tree.contains_key("src/filters/notes.txt"));
    // A builder's own project is larger than a flat job's 32 handles: it travels as one tree,
    // bounded by its own file count.
    for n in 0..40 {
        fs::write(folder.path().join(format!("src/filters/f{n}.rs")), b"\n").unwrap();
    }
    assert!(c3::tree(folder.path(), Chip::Esp32C3).unwrap().len() > 40);
    for n in 40..c3::TREE_FILES {
        fs::write(folder.path().join(format!("src/filters/f{n}.rs")), b"\n").unwrap();
    }
    let refused = c3::tree(folder.path(), Chip::Esp32C3).unwrap_err();
    assert!(refused.contains("at most 256"), "{refused}");
    for n in 40..c3::TREE_FILES {
        fs::remove_file(folder.path().join(format!("src/filters/f{n}.rs"))).unwrap();
    }
    for named in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "pins.json",
    ] {
        assert!(tree.contains_key(named), "{named} must travel");
    }
    assert!(
        tree.keys().any(|path| path.starts_with("src/")),
        "the sources travel at their real paths"
    );
    for absent in ["salary.txt", "LICENSE", "target.json", "board.json"] {
        assert!(!tree.contains_key(absent), "{absent} must not travel");
    }
    // Every path is relative and names no way out of the root it is staged into.
    for path in tree.keys() {
        assert!(!path.starts_with('/'), "{path}");
        assert!(!path.contains(".."), "{path}");
        assert!(!path.contains('\\'), "{path}");
        assert!(!path.ends_with('/'), "{path}");
    }

    // The Cargo configuration is real: the C3 target, the linker script the board layer ships,
    // and the source replacement an offline build resolves every locked dependency through.
    let config = String::from_utf8(tree[".cargo/config.toml"].clone()).unwrap();
    assert!(config.contains("riscv32imc-unknown-none-elf"));
    assert!(config.contains("link-arg=-Tlinkall.x"));
    assert!(config.contains("replace-with = \"vendored\""));
    assert!(config.contains(&format!("directory = \"{}\"", c3::VENDOR)));

    // Both halves travel: the host-testable library, and the board shell that is the binary
    // target's entry point. Without the second a build links a library and leaves no ELF.
    for named in ["src/lib.rs", "src/main.rs"] {
        assert!(tree.contains_key(named), "{named} must travel");
    }

    // The manifest names the board layer the entry point is written against, with this chip.
    let manifest = String::from_utf8(tree["Cargo.toml"].clone()).unwrap();
    assert!(manifest.contains("esp-hal"), "{manifest}");
    assert!(manifest.contains("\"esp32c3\""), "{manifest}");

    // The job declares the directory the isolated build is granted to read.
    let request = project::build_request(folder.path(), Chip::Esp32C3).unwrap();
    assert!(
        request.vendored.ends_with(c3::VENDOR),
        "{}",
        request.vendored
    );
    assert!(
        Path::new(&request.vendored).is_absolute(),
        "{}",
        request.vendored
    );

    // The S3 keeps its ESP-IDF path, and describing the job compiles nothing.
    assert!(c3::tree(folder.path(), Chip::Esp32S3).is_err());
    assert!(!folder.path().join("target").exists());
    assert!(!folder.path().join("build").exists());
}

#[test]
fn the_shared_controller_separates_its_clocked_update_from_the_board_driver() {
    let sources: BTreeMap<&str, &str> = project::controller_source().into_iter().collect();
    for name in [
        "src/lib.rs",
        "src/sample.rs",
        "src/control.rs",
        "src/driver.rs",
    ] {
        assert!(sources.contains_key(name), "{name} is missing");
    }
    // The clocked update names no register, pin or bus.
    let control = sources["src/control.rs"];
    assert!(control.contains("pub fn update"));
    assert!(control.contains("Limits"));
    for hardware in ["GPIO", "esp_hal", "esp-hal", "0x"] {
        assert!(
            !control.contains(hardware),
            "control.rs mentions {hardware}"
        );
    }
    // The driver is the boundary; the same logic runs on either side of it.
    let driver = sources["src/driver.rs"];
    assert!(driver.contains("pub trait Board"));
    assert!(driver.contains("pub fn step"));
    // The portable sample function is exactly the one from the trail.
    let sample = sources["src/sample.rs"];
    assert!(sample.contains("pub fn sample(sequence: u16, counts: u16) -> Option<[u8; 4]>"));
    assert!(sample.contains("if counts > 4095"));
    assert!(sources["src/lib.rs"].contains("#![no_std]"));
}

/// The generated entry point is a real bare-metal program, not a placeholder: it is what the ELF
/// the image step reads comes from.
#[test]
fn the_generated_entry_point_is_a_real_bare_metal_program_over_the_library() {
    let sources: BTreeMap<&str, &str> = c3::source_files().into_iter().collect();
    let main = sources["src/main.rs"];

    // The two attributes a program with no operating system under it must carry, the entry point
    // attribute esp-hal 1.0 provides, and a panic handler, which a `no_std` binary must define
    // itself.
    assert!(main.contains("#![no_std]"));
    assert!(main.contains("#![no_main]"));
    assert!(main.contains("#[main]"));
    assert!(main.contains("#[panic_handler]"));
    assert!(main.contains("fn main() -> !"));

    // Peripheral initialisation: the clock, the watchdogs and the peripheral singletons all come
    // from one call, and nothing here pokes a register.
    assert!(main.contains("esp_hal::init("));
    assert!(main.contains("CpuClock::max()"));
    assert!(!main.contains("write_volatile"));
    assert!(!main.contains("unsafe"));

    // The scalar sensor read loop of stage 14: a conversion on the analog pin, the presence input,
    // and the indicator output, over the library's own clocked update and limits.
    assert!(main.contains("read_oneshot"));
    assert!(main.contains("Attenuation::_11dB"));
    assert!(main.contains("Reading::Unavailable"));
    assert!(main.contains("high_counts: 2048"), "the trail's threshold");
    assert!(main.contains("full_scale: 4095"));

    // It crosses the library's own boundary rather than reimplementing the decision: the clocked
    // update stays library code, which is what lets the same logic run in a host test.
    assert!(main.contains("impl Board for Head"));
    assert!(main.contains("step(&mut head, &mut controller, &LIMITS)"));
    assert!(main.contains("lince_head_firmware::"));
    assert!(main.contains("stale_periods: 4"));
    // The sequence arithmetic stays in `control.rs`; the shell never advances it itself.
    assert!(!main.contains("wrapping_add"));

    // The three signals it binds are exactly the three the pin map carries.
    let bindings = c3::starter_bindings();
    assert_eq!(bindings.by_signal.len(), 3);
    for (signal, pin) in &bindings.by_signal {
        assert!(
            main.contains(signal),
            "{signal} is not named in the entry point"
        );
        assert!(
            main.contains(&format!("GPIO{}", pin.gpio)),
            "GPIO{} is not bound in the entry point",
            pin.gpio
        );
    }

    // And the library half it sits on is unchanged: the clocked update still names no peripheral.
    let lib: BTreeMap<&str, &str> = project::controller_source().into_iter().collect();
    assert!(
        !lib.contains_key("src/main.rs"),
        "the shell is not the library"
    );
    assert!(lib["src/control.rs"].contains("pub fn update"));
}

/// The pad's high level, from the circuit of `lince_mixed_signal::firmware_pin::Pin`: a 3.3 V
/// push-pull stage with 20 Ω on-resistance into a 100 kΩ load.
const PAD_HIGH_VOLTS: f64 = 3.3 * 100_000. / 100_020.;

/// Within a microvolt (or a microampere): the solvers are iterative, and the pad's driver keeps
/// a 1 TΩ off-resistance, so a low pad is nanovolts above 0 V.
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{actual} is not {expected}"
    );
}

/// The program on the bench, at one third and then two thirds of travel.
#[test]
fn bench_firmware() {
    // The program is a Rust RV32I image the emulator admits before it runs: every word is an
    // instruction of the subset, and it names the converter, GPIO and UART registers only.
    let requirements = lince_firmware_build::inspect(counter::ELF).unwrap();
    assert!(requirements.instructions.contains("wfi"));
    assert!(requirements.instructions.contains("lw"));
    assert!(
        requirements
            .peripherals
            .iter()
            .all(|address| lince_firmware_build::mcu::admitted(*address))
    );
    lince_firmware_build::certifies("laboratory-rv32i").unwrap();
    assert!(lince_firmware_build::certifies("esp32c3").is_err());
    // It compiles the C3 project's own sample.rs.
    assert!(counter::SOURCE.contains("#[path = \"../c3/src/sample.rs\"]"));
    assert!(c3::controller_source().contains(&(
        "src/sample.rs",
        include_str!("../firmware/c3/src/sample.rs")
    )));

    let mut bench = counter::Bench::new().unwrap();
    // Booting enabled GPIO2 low: the pad sits at 0 V before any request.
    close(bench.pad_volts(), 0.);

    bench.turn(1. / 3.).unwrap();
    let first = bench.request().unwrap();
    close(first.volts.unwrap(), 1.1);
    assert_eq!(first.reading, counter::Reading::Counts(1365));
    assert_eq!(first.bytes, Some([0x01, 0x00, 0x55, 0x05]));
    assert_eq!(first.sequence(), Some(1));
    assert_eq!(first.output, counter::Level::Low);
    close(first.pad_volts, 0.);
    close(first.load_amps, 0.);

    bench.turn(2. / 3.).unwrap();
    let second = bench.request().unwrap();
    close(second.volts.unwrap(), 2.2);
    assert_eq!(second.reading, counter::Reading::Counts(2730));
    assert_eq!(second.bytes, Some([0x02, 0x00, 0xaa, 0x0a]));
    assert_eq!(second.sequence(), Some(2));
    assert_eq!(second.output, counter::Level::High);
    // The pad and its modelled load, not only the register.
    close(second.pad_volts, PAD_HIGH_VOLTS);
    close(second.load_amps, PAD_HIGH_VOLTS / 100_000.);

    // One timeline, in device nanoseconds, never going back.
    let timeline = bench.timeline();
    assert!(timeline.windows(2).all(|pair| pair[0].ns <= pair[1].ns));
    // The output edges: low at boot, high at the second request, and nothing in between.
    let edges: Vec<(u64, Option<counter::Level>, &str)> = timeline
        .iter()
        .filter_map(|entry| match entry.what {
            counter::What::Output {
                level, instruction, ..
            } => Some((entry.ns, level, instruction)),
            _ => None,
        })
        .collect();
    assert_eq!(edges.len(), 2, "{edges:?}");
    assert_eq!(edges[0].1, Some(counter::Level::Low));
    assert_eq!(edges[1].1, Some(counter::Level::High));
    assert!(edges.iter().all(|(_, _, instruction)| *instruction == "sw"));

    // After the second knob movement: the input event, the request, the instruction that sampled
    // the converter and the voltage it saw, the conversion, four bytes, the output edge and the
    // pad's response, in that order.
    let input = timeline
        .iter()
        .rposition(|entry| matches!(entry.what, counter::What::Input { .. }))
        .unwrap();
    let kinds: Vec<&str> = timeline[input..]
        .iter()
        .map(|entry| match entry.what {
            counter::What::Input { .. } => "input",
            counter::What::Wiper { .. } => "wiper",
            counter::What::Request => "request",
            counter::What::Sampled { .. } => "sampled",
            counter::What::Conversion { .. } => "conversion",
            counter::What::Transmitted { .. } => "byte",
            counter::What::Output { .. } => "output",
            counter::What::Pad { .. } => "pad",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "input",
            "request",
            "sampled",
            "conversion",
            "byte",
            "byte",
            "byte",
            "byte",
            "output",
            "pad"
        ]
    );
    let after = &timeline[input..];
    assert_eq!(after[0].what, counter::What::Input { position: 2. / 3. });
    match after[2].what {
        counter::What::Sampled {
            pc,
            instruction,
            volts,
        } => {
            assert_eq!(instruction, "lw");
            assert!(pc >= 0x4200_0000);
            close(volts.unwrap(), 2.2);
        }
        ref other => panic!("{other:?}"),
    }
    assert_eq!(
        after[3].what,
        counter::What::Conversion {
            register: 2730,
            counts: Some(2730)
        }
    );
    let bytes: Vec<u8> = after[4..8]
        .iter()
        .map(|entry| match entry.what {
            counter::What::Transmitted { byte, .. } => byte,
            ref other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(bytes, [0x02, 0x00, 0xaa, 0x0a]);
    // The circuit answers within one Laboratory quantum of the instruction that drove it.
    assert!(after[9].ns.abs_diff(after[8].ns) <= lince_firmware_build::mcu::QUANTUM_NS);
    match after[9].what {
        counter::What::Pad { volts, load_amps } => {
            close(volts, PAD_HIGH_VOLTS);
            close(load_amps, PAD_HIGH_VOLTS / 100_000.);
        }
        ref other => panic!("{other:?}"),
    }
    // Every instruction retires at the Laboratory quantum, and the run says what it is not.
    assert_eq!(
        bench.mcu().ns(),
        bench.mcu().retired() * lince_firmware_build::mcu::QUANTUM_NS
    );
    assert!(
        lince_firmware_build::mcu::LABELS
            .iter()
            .any(|label| label.contains("not C3 timing"))
    );
}

/// Detach the wiper: the reading is unavailable, nothing is encoded and the sequence does not
/// advance, until an explicit bias model determines the input.
#[test]
fn bench_firmware_marks_a_detached_wiper_unavailable_unless_a_bias_determines_it() {
    let mut bench = counter::Bench::new().unwrap();
    bench.turn(2. / 3.).unwrap();
    assert_eq!(bench.request().unwrap().output, counter::Level::High);
    bench.detach_wiper();
    assert_eq!(bench.solve().unwrap(), None);
    let detached = bench.request().unwrap();
    assert_eq!(detached.volts, None);
    assert_eq!(detached.reading, counter::Reading::Unavailable);
    assert_eq!(detached.bytes, None);
    // The program drives the output low rather than holding a stale level.
    assert_eq!(detached.output, counter::Level::Low);
    close(detached.pad_volts, 0.);
    let conversion = bench
        .timeline()
        .iter()
        .rev()
        .find_map(|entry| match entry.what {
            counter::What::Conversion { register, counts } => Some((register, counts)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        conversion,
        (lince_firmware_build::mcu::ADC_UNAVAILABLE, None)
    );

    // A bias source of 1.1 V behind 100 kΩ: the unloaded input sits at 1.1 V.
    bench
        .bias_model(counter::Bias {
            volts: 1.1,
            ohms: 100_000.,
        })
        .unwrap();
    let biased = bench.request().unwrap();
    close(biased.volts.unwrap(), 1.1);
    assert_eq!(biased.reading, counter::Reading::Counts(1365));
    // Sequence 2: the unavailable reading did not consume a number.
    assert_eq!(biased.bytes, Some([0x02, 0x00, 0x55, 0x05]));

    // Reattached, the wiper is read again and the bias no longer applies.
    bench.attach_wiper();
    close(bench.request().unwrap().volts.unwrap(), 2.2);
}

/// A checkpoint holds the device and the circuit together, and replaying from it repeats the
/// run exactly. A second device from the same image keeps its own memory and history.
#[test]
fn a_checkpoint_restores_the_device_and_the_circuit_together() {
    let mut bench = counter::Bench::new().unwrap();
    bench.turn(1. / 3.).unwrap();
    bench.request().unwrap();
    let checkpoint = bench.checkpoint();
    let at = bench.mcu().ns();
    let length = bench.timeline().len();

    bench.turn(2. / 3.).unwrap();
    let ahead = bench.request().unwrap();
    assert_eq!(ahead.output, counter::Level::High);
    let ahead_timeline = bench.timeline()[length..].to_vec();
    assert!(bench.mcu().ns() > at);

    bench.restore(&checkpoint).unwrap();
    // The device is back: its clock, its program counter and its transmitted bytes.
    assert_eq!(bench.mcu().ns(), at);
    assert_eq!(bench.mcu().uart(), [0x01, 0x00, 0x55, 0x05]);
    // And so is the circuit: the knob, the wiper voltage and the pad.
    assert_eq!(bench.position(), 1. / 3.);
    close(bench.solve().unwrap().unwrap(), 1.1);
    close(bench.pad_volts(), 0.);
    assert_eq!(bench.timeline().len(), length);

    bench.turn(2. / 3.).unwrap();
    let replayed = bench.request().unwrap();
    assert_eq!(replayed, ahead);
    assert_eq!(bench.timeline()[length..], ahead_timeline[..]);

    // Another device from the same image never saw any of it.
    let mut other = counter::Bench::new().unwrap();
    assert!(other.mcu().uart().is_empty());
    other.turn(2. / 3.).unwrap();
    assert_eq!(
        other.request().unwrap().bytes,
        Some([0x01, 0x00, 0xaa, 0x0a])
    );
    assert!(other.mcu().resets().is_empty());
}

/// The checked-in image is what its Rust source builds to. Needs the target:
/// `rustup target add riscv32i-unknown-none-elf` for the repository toolchain.
#[test]
#[ignore = "needs rustup's riscv32i-unknown-none-elf target for the repository toolchain"]
fn bench_firmware_rebuilds_from_its_rust_source() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = manifest.join("firmware/bench");
    let version = std::process::Command::new("rustc")
        .arg("-V")
        .current_dir(&source)
        .output()
        .unwrap();
    let version = String::from_utf8(version.stdout).unwrap();
    assert!(
        version.starts_with(counter::TOOLCHAIN),
        "the image was built with {}; this rustc is {version}",
        counter::TOOLCHAIN
    );
    let scratch = tempfile::tempdir().unwrap();
    let output = scratch.path().join("bench_firmware.elf");
    let prefix = format!("{}=.", source.display());
    let arguments: Vec<String> = counter::BUILD
        .iter()
        .map(|argument| {
            if *argument == "<firmware/bench>=." {
                prefix.clone()
            } else {
                (*argument).to_owned()
            }
        })
        .collect();
    let built = std::process::Command::new("rustc")
        .args(&arguments)
        .arg("-o")
        .arg(&output)
        .arg("main.rs")
        .current_dir(&source)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert_eq!(fs::read(&output).unwrap(), counter::ELF);
}

/// The S3's ESP-IDF worker never takes a C3 request, and the C3's Cargo chain never takes an S3
/// project. A C3 image has no emulator, and that leaves its sources and its host test usable.
#[test]
fn a_c3_request_cannot_silently_use_the_s3_worker() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    // `Toolchain::Environment` would start `idf.py` from PATH; the refusal comes first, so the
    // message is the chip's and not a missing program's.
    for refused in [
        project::compile(
            folder.path(),
            project::Toolchain::Environment,
            &lince_ailuros::serial::Cancellation::default(),
        ),
        project::compile_tests(
            folder.path(),
            project::Toolchain::Environment,
            &lince_ailuros::serial::Cancellation::default(),
        ),
    ] {
        let refused = refused.unwrap_err();
        assert!(refused.contains("ESP32-S3 only"), "{refused}");
        assert!(refused.contains("esp32c3"), "{refused}");
    }
    assert!(!folder.path().join("build").exists());

    let s3 = tempfile::tempdir().unwrap();
    project::export_for_board(s3.path(), profile::DEFAULT_BOARD).unwrap();
    assert!(c3::steps(s3.path(), Chip::Esp32C3).is_err());
    assert!(c3::export(tempfile::tempdir().unwrap().path(), profile::DEFAULT_BOARD).is_err());

    // No emulator speaks for a C3 image ...
    assert!(
        lince_firmware_build::certifies("esp32c3")
            .unwrap_err()
            .reason()
            .contains("esp32c3")
    );
    // ... and the project's sources stay editable: an edit is read back and makes the project's
    // source digest move, which is what makes an earlier image stale.
    let artifact = c3::adopt_build(folder.path(), &outputs(), &debug_elf()).unwrap();
    let sample = folder.path().join("src/sample.rs");
    let edited = fs::read_to_string(&sample).unwrap() + "\n// edited without an emulator\n";
    fs::write(&sample, &edited).unwrap();
    assert_eq!(fs::read_to_string(&sample).unwrap(), edited);
    let profile = project::board(folder.path()).unwrap();
    let bindings = c3::bindings(folder.path()).unwrap();
    let stale = project::admits(
        &artifact,
        &profile,
        &bindings,
        &project::source_sha384(folder.path()).unwrap(),
        &artifact.fingerprint().unwrap(),
    )
    .unwrap_err();
    assert!(matches!(stale, Stale::SourceChanged { .. }), "{stale}");
    // The host test of the same sample source runs regardless:
    // `cargo test -p lince-ailuros --lib sample_boundaries`.
    assert_eq!(
        project::sample::sample(0x1234, 4095),
        Some([0x34, 0x12, 0xff, 0x0f])
    );
}

#[test]
fn a_pin_map_is_versioned_json_and_round_trips_through_the_project() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    let document = fs::read_to_string(folder.path().join("pins.json")).unwrap();
    assert!(document.contains("\"schema\": \"lince.pin-bindings/1\""));
    let bindings = c3::bindings(folder.path()).unwrap();
    assert_eq!(bindings.by_signal["sensor"].role, PinRole::Analog);
    assert_eq!(bindings.by_signal["indicator"].role, PinRole::Output);
    assert_eq!(bindings.by_signal["sensor"].net, None);

    // Reference an actual net from 10 for a wired build.
    let mut wired = bindings.clone();
    wired.by_signal.get_mut("sensor").unwrap().net = Some("/head/WIPER".into());
    project::write_bindings(folder.path(), &wired).unwrap();
    let read_back = c3::bindings(folder.path()).unwrap();
    assert_eq!(read_back, wired);
    assert_eq!(read_back.nets().len(), 1);
    assert_ne!(
        project::bindings_sha384(&read_back).unwrap(),
        project::bindings_sha384(&bindings).unwrap()
    );
    assert_eq!(
        project::bindings_sha384(&PinBindings::default()).unwrap(),
        ""
    );

    // An unusable map never lands on disk.
    let mut broken = bindings;
    broken.by_signal.get_mut("indicator").unwrap().gpio = 14;
    assert!(project::write_bindings(folder.path(), &broken).is_err());
    assert_eq!(c3::bindings(folder.path()).unwrap(), wired);
}

#[test]
fn the_image_set_an_isolated_job_returns_is_validated_against_the_project() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = c3_project(folder.path());
    let build = folder.path().join("build");
    for (name, _) in c3::OUTPUTS {
        assert!(
            build.join(name).is_file(),
            "{name} was adopted but not kept"
        );
    }
    // And the three images taken out of it, each at the offset an installation writes it at.
    for (name, offset) in c3::INSTALLED {
        assert!(build.join(name).is_file(), "{name} was not recorded");
        assert!(
            artifact
                .images
                .iter()
                .any(|image| image.path == name && image.offset == offset),
            "{name} is not in the artifact at {offset:#x}"
        );
    }
    // The boot loader slice carries the magic the boot ROM reads first, and the application slice
    // is the bytes the merged image held from 0x10000 on — nothing was converted.
    assert_eq!(
        fs::read(build.join("bootloader.bin")).unwrap(),
        bootloader()
    );
    assert_eq!(
        fs::read(build.join("head.bin")).unwrap(),
        APPLICATION_BYTES.to_vec()
    );
    assert_eq!(
        fs::read(build.join("partition-table.bin")).unwrap(),
        partition_table()
    );
    assert!(build.join("lince-artifact.json").is_file());
    assert_eq!(
        project::artifact(folder.path()).unwrap().chip,
        artifact.chip
    );

    // An image that no longer matches its digest is refused.
    fs::write(build.join("head.bin"), vec![0x33; 256]).unwrap();
    assert!(artifact.verify(folder.path()).is_err());

    // A truncated or empty image never becomes an artifact.
    let fresh = tempfile::tempdir().unwrap();
    c3::export(fresh.path(), profile::C3_BOARD).unwrap();
    let mut empty = outputs();
    empty.insert(c3::MERGED.to_owned(), Vec::new());
    assert!(c3::adopt_build(fresh.path(), &empty, &debug_elf()).is_err());

    // One adopted output, at offset 0, and three installable images taken out of it. The
    // installation offsets are unchanged: the merged image is the flash map, and reading it at
    // those offsets is what keeps the retained storage at 0x9000 out of every write.
    assert_eq!(c3::OUTPUTS.map(|(_, offset)| offset), [0]);
    assert_eq!(c3::OUTPUTS.map(|(name, _)| name), [c3::MERGED]);
    assert_eq!(
        c3::INSTALLED.map(|(_, offset)| offset),
        [0, 0x8000, 0x10000]
    );
    assert_eq!(
        c3::INSTALLED.map(|(_, offset)| offset).as_slice(),
        project::installable_offsets(Chip::Esp32C3)
    );

    // A merged image without the boot ROM's magic byte is refused, and so is one that stops
    // before the application: both are refused here, before anything is adopted.
    let other = tempfile::tempdir().unwrap();
    c3::export(other.path(), profile::C3_BOARD).unwrap();
    let mut blind = merged();
    blind[0] = 0x11;
    assert!(
        c3::adopt_build(
            other.path(),
            &BTreeMap::from([(c3::MERGED.to_owned(), blind)]),
            &debug_elf()
        )
        .unwrap_err()
        .contains("ESP image magic")
    );
    let short = merged()[..c3::APPLICATION_OFFSET as usize].to_vec();
    assert!(
        c3::adopt_build(
            other.path(),
            &BTreeMap::from([(c3::MERGED.to_owned(), short)]),
            &debug_elf()
        )
        .unwrap_err()
        .contains("head.bin"),
        "a map with no application names the image it is missing"
    );
    // And a missing one is refused by name.
    assert!(
        c3::adopt_build(other.path(), &BTreeMap::new(), &debug_elf())
            .unwrap_err()
            .contains(c3::MERGED)
    );
}

/// The whole chain from sources to images, described in order and started by nothing here:
/// fetch the locked dependencies, compile offline against them, turn the ELF into an image.
#[test]
fn the_three_steps_run_in_order_and_the_image_step_reads_what_the_build_leaves() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();

    // A generated project has an entry point, so the chain is describable straight away.
    let entry = folder.path().join("src/main.rs");
    assert!(entry.is_file(), "export writes the entry point");

    // Take it away and the chain says what is missing instead of describing a step whose input
    // would never appear: a library leaves no ELF.
    let kept = fs::read(&entry).unwrap();
    fs::remove_file(&entry).unwrap();
    let without = c3::steps(folder.path(), Chip::Esp32C3).unwrap_err();
    assert!(without.contains("binary target"), "{without}");
    assert!(without.contains("src/main.rs"), "{without}");
    fs::write(&entry, &kept).unwrap();

    let steps = c3::steps(folder.path(), Chip::Esp32C3).unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(
        steps
            .iter()
            .map(c3::Step::capability)
            .collect::<Vec<&str>>(),
        [
            c3::VENDOR_CAPABILITY,
            c3::BUILD_CAPABILITY,
            c3::IMAGE_CAPABILITY
        ],
        "the fetch, then the build, then the image"
    );

    let (vendored, into) = match &steps[0] {
        c3::Step::Vendor { manifest, into, .. } => {
            assert_eq!(manifest, "Cargo.toml");
            (into.clone(), into.clone())
        }
        other => panic!("the first step is the fetch: {other:?}"),
    };
    assert!(into.ends_with(c3::VENDOR), "{into}");
    assert!(Path::new(&into).is_absolute(), "{into}");

    // The build resolves from exactly the directory the fetch wrote, and leaves the ELF the
    // image step reads: the same path, named once by each step.
    let built = match &steps[1] {
        c3::Step::Build {
            target,
            vendored: from,
            elf,
            ..
        } => {
            assert_eq!(target, "riscv32imc-unknown-none-elf");
            assert_eq!(*from, vendored, "the build reads what the fetch wrote");
            elf.clone()
        }
        other => panic!("the second step is the build: {other:?}"),
    };
    assert_eq!(
        built, "target/riscv32imc-unknown-none-elf/release/lince-head-firmware",
        "the ELF lands under the profile the artifact records"
    );

    match &steps[2] {
        c3::Step::Image {
            capability,
            chip,
            flash_mode,
            flash_freq,
            flash_size,
            elf,
            output,
        } => {
            // The step that closes the boot loader hole, by name.
            assert_eq!(capability, "espflash.save-image");
            assert_eq!(*elf, built, "the image step reads what the build left");
            assert_eq!(chip, "esp32c3");
            assert_eq!(flash_mode, c3::FLASH_MODE);
            assert_eq!(flash_freq, c3::FLASH_FREQ);
            // The board profile, not a literal: this board declares 4 MiB.
            let profile = project::board(folder.path()).unwrap();
            assert_eq!(profile.minimum_flash_bytes, 4 * 1024 * 1024);
            assert_eq!(*flash_size, c3::flash_size(&profile).unwrap().to_owned());
            assert_eq!(flash_size, "4MB");
            // And its output is the one file `adopt_build` admits, at offset 0: the whole flash
            // map, boot loader and partition table included.
            assert_eq!(output, c3::MERGED);
            assert_eq!(c3::OUTPUTS, [(output.as_str(), 0)]);
        }
        other => panic!("the third step is the image: {other:?}"),
    }

    // The entry point travels with the project, because a build without it leaves no ELF.
    let tree = c3::tree(folder.path(), Chip::Esp32C3).unwrap();
    assert!(tree.contains_key("src/main.rs"));

    // Describing the chain started nothing and wrote nothing.
    assert!(!folder.path().join("target").exists());
    assert!(!folder.path().join("build").exists());
    assert!(!folder.path().join(c3::VENDOR).exists());

    // The S3 keeps its ESP-IDF path.
    assert!(c3::steps(folder.path(), Chip::Esp32S3).is_err());
}

// ---------------------------------------------------------------------------------------------
// Ailuros 14, "Build the missing Lince path": the occurrence bound to a verified board revision
// (:70), the build record (:71) and the checked, verified installation (:73).
// ---------------------------------------------------------------------------------------------

/// A board revision record as a builder writes it for the board they hold. Every value is a
/// fixture literal, not a claim about a real revision.
fn revision_record() -> Revision {
    let pad = |gpio: u8, package_pin: u16, name: &str, domain: &str, connector: Option<&str>| Pad {
        gpio,
        package_pin,
        pad: name.into(),
        domain: domain.into(),
        connector: connector.map(Into::into),
        board_use: None,
    };
    let mut boot = pad(9, 15, "GPIO9", "VDD3P3_CPU", Some("J3.5"));
    boot.board_use = Some("BOOT button".into());
    Revision {
        schema: revision::REVISION_SCHEMA.into(),
        board: c3::BOARD.into(),
        revision: "v1.0".into(),
        module: "ESP32-C3-MINI-1".into(),
        chip: "esp32c3".into(),
        evidence: "Checked against the board's silkscreen and its v1.0 schematic by the builder"
            .into(),
        evidence_revision: 1,
        crystal_hz: 40_000_000,
        cpu_hz: 160_000_000,
        flash_bytes: 4 * 1024 * 1024,
        psram_bytes: 0,
        domains: BTreeMap::from([("VDD3P3_CPU".into(), 3.3), ("VDD_SPI".into(), 1.8)]),
        buses: BTreeMap::from([("i2c0".into(), vec![5, 6])]),
        pads: vec![
            pad(2, 6, "GPIO2", "VDD3P3_CPU", None),
            pad(3, 8, "GPIO3", "VDD3P3_CPU", Some("J1.5")),
            pad(4, 9, "MTMS", "VDD3P3_CPU", Some("J3.11")),
            pad(5, 10, "MTDI", "VDD3P3_CPU", Some("J3.10")),
            pad(6, 12, "MTCK", "VDD3P3_CPU", Some("J3.9")),
            pad(7, 13, "MTDO", "VDD_SPI", Some("J3.8")),
            pad(8, 14, "GPIO8", "VDD3P3_CPU", Some("J3.6")),
            boot,
        ],
        firmware_buses: Vec::new(),
        symbol: None,
        connector: None,
    }
}

fn write_revision(root: &Path, record: &Revision) {
    fs::write(
        root.join(revision::REVISION),
        serde_json::to_vec_pretty(record).unwrap(),
    )
    .unwrap();
}

/// The starter pin map with a net from 10 on every signal: a wired build.
fn wired_pins() -> PinBindings {
    let mut pins = c3::starter_bindings();
    for (signal, net) in [
        ("sensor", "WIPER"),
        ("sensor_present", "PRESENT"),
        ("indicator", "LAMP"),
    ] {
        pins.by_signal.get_mut(signal).unwrap().net = Some(net.into());
    }
    pins
}

/// A C3 project bound to [`revision_record`] with [`wired_pins`], built and adopted.
fn wired_project(folder: &Path) -> Artifact {
    c3::export(folder, profile::C3_BOARD).unwrap();
    c3::write_bindings(folder, &wired_pins()).unwrap();
    write_revision(folder, &revision_record());
    c3::adopt_build(folder, &outputs(), &debug_elf()).unwrap()
}

/// The conflict `build_request` explains for a project whose revision record is `record` and
/// whose pin map is `pins`.
fn conflict(record: Option<&Revision>, pins: &PinBindings) -> String {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    c3::write_bindings(folder.path(), pins).unwrap();
    if let Some(record) = record {
        write_revision(folder.path(), record);
    }
    c3::build_request(folder.path(), Chip::Esp32C3).unwrap_err()
}

#[test]
fn an_occurrence_binds_to_a_verified_revision_and_follows_each_signal_to_its_connector() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    // A bench exercise — no net, no revision — binds nothing and is still described.
    assert_eq!(revision::binding(folder.path()).unwrap(), None);
    c3::build_request(folder.path(), Chip::Esp32C3).unwrap();

    // A net makes it a wired build, and a wired build needs a verified revision first.
    let missing = conflict(None, &wired_pins());
    assert!(missing.contains("revision.json"), "{missing}");
    assert!(missing.contains("wired build"), "{missing}");

    c3::write_bindings(folder.path(), &wired_pins()).unwrap();
    write_revision(folder.path(), &revision_record());
    c3::build_request(folder.path(), Chip::Esp32C3).unwrap();
    let (bound, traces) = revision::binding(folder.path()).unwrap().unwrap();
    assert_eq!(bound.label, "esp32-c3-devkitm-1 v1.0");
    assert_eq!(bound.sha384.len(), 96);
    let followed: Vec<(&str, u8, u16, &str, &str, &str)> = traces
        .iter()
        .map(|trace| {
            (
                trace.signal.as_str(),
                trace.gpio,
                trace.package_pin,
                trace.pad.as_str(),
                trace.net.as_str(),
                trace.connector.as_str(),
            )
        })
        .collect();
    assert_eq!(
        followed,
        [
            ("indicator", 8, 14, "GPIO8", "LAMP", "J3.6"),
            ("sensor", 3, 8, "GPIO3", "WIPER", "J1.5"),
            ("sensor_present", 4, 9, "MTMS", "PRESENT", "J3.11"),
        ]
    );
    assert!(traces.iter().all(|trace| trace.volts == 3.3));
    assert_eq!(traces[1].role, PinRole::Analog);

    // Every conflict is explained before compiling, by the signal and what it collides with.
    let with_pin = |signal: &str, gpio: u8| {
        let mut pins = wired_pins();
        pins.by_signal.get_mut(signal).unwrap().gpio = gpio;
        pins
    };
    let record = revision_record();
    let explained = conflict(Some(&record), &with_pin("indicator", 9));
    assert!(
        explained.contains("`indicator`") && explained.contains("BOOT button"),
        "{explained}"
    );
    let explained = conflict(Some(&record), &with_pin("indicator", 5));
    assert!(
        explained.contains("`indicator`") && explained.contains("`i2c0` bus"),
        "{explained}"
    );
    let explained = conflict(Some(&record), &with_pin("indicator", 2));
    assert!(
        explained.contains("`indicator`") && explained.contains("reaches no connector"),
        "{explained}"
    );
    let explained = conflict(Some(&record), &with_pin("indicator", 7));
    assert!(
        explained.contains("`indicator`") && explained.contains("`VDD_SPI` at 1.8 V"),
        "{explained}"
    );
    let explained = conflict(Some(&record), &with_pin("indicator", 10));
    assert!(
        explained.contains("GPIO10") && explained.contains("lists no pad"),
        "{explained}"
    );
    let mut unnamed = wired_pins();
    unnamed.by_signal.get_mut("sensor").unwrap().net = None;
    let explained = conflict(Some(&record), &unnamed);
    assert!(
        explained.contains("`sensor`") && explained.contains("names no net"),
        "{explained}"
    );

    // The record itself: verified, the right board, the clock and the memory the board needs.
    let mut unverified = revision_record();
    unverified.evidence = " ".into();
    assert!(conflict(Some(&unverified), &wired_pins()).contains("is not verified"));
    let mut other = revision_record();
    other.board = "esp32-c3-supermini".into();
    assert!(conflict(Some(&other), &wired_pins()).contains("`esp32-c3-supermini`"));
    let mut clock = revision_record();
    clock.crystal_hz = 26_000_000;
    assert!(conflict(Some(&clock), &wired_pins()).contains("40 MHz crystal"));
    let mut small = revision_record();
    small.flash_bytes = 2 * 1024 * 1024;
    assert!(conflict(Some(&small), &wired_pins()).contains("bytes of flash"));
    let mut doubled = revision_record();
    doubled.pads[3].connector = Some("J1.5".into());
    assert!(conflict(Some(&doubled), &wired_pins()).contains("same connector pin J1.5"));
    let mut shared = revision_record();
    shared.buses.insert("spi2".into(), vec![6]);
    assert!(conflict(Some(&shared), &wired_pins()).contains("both bus"));
}

#[test]
fn an_artifact_records_its_build_inputs_compiler_debug_elf_and_board_revision() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = wired_project(folder.path());
    let built = artifact.build.clone().expect("a C3 artifact records its build");
    assert_eq!(built.locked.toolchain, "1.93.0");
    assert_eq!(built.locked.target, "riscv32imc-unknown-none-elf");
    assert_eq!(built.locked.profile, "release");
    assert_eq!(built.locked.features, ["wired"]);
    assert_eq!(built.compiler, COMPILER);
    assert_eq!(built.debug_elf.path, "head.elf");
    assert_eq!(
        fs::read(folder.path().join("build/head.elf")).unwrap(),
        debug_elf()
    );
    let revision = built.revision.clone().expect("bound to the revision");
    assert_eq!(revision.label, "esp32-c3-devkitm-1 v1.0");
    // The record is written with the artifact and read back the same.
    let document = fs::read_to_string(folder.path().join("build/lince-artifact.json")).unwrap();
    assert!(document.contains("rustc version 1.93.0 (254b59607 2026-01-19)"));
    assert!(document.contains("esp32-c3-devkitm-1 v1.0"));
    assert_eq!(project::artifact(folder.path()).unwrap().build, Some(built));
    assert_eq!(artifact.verify(folder.path()).unwrap().len(), 3);
    // No credential reaches the archive: the record names inputs and digests only.
    for secret in ["password", "token", "private", "secret"] {
        assert!(!document.to_lowercase().contains(secret), "{secret}");
    }

    // A changed debug ELF and a changed revision both make the artifact stale, by name.
    fs::write(folder.path().join("build/head.elf"), b"\x7fELF changed").unwrap();
    assert!(
        artifact
            .verify(folder.path())
            .unwrap_err()
            .contains("debug ELF changed")
    );
    fs::write(folder.path().join("build/head.elf"), debug_elf()).unwrap();
    let mut moved = revision_record();
    moved.revision = "v1.1".into();
    write_revision(folder.path(), &moved);
    let stale = artifact.verify(folder.path()).unwrap_err();
    assert!(stale.contains("board revision changed"), "{stale}");
    assert!(stale.contains("esp32-c3-devkitm-1 v1.1"), "{stale}");

    // A build without these facts is not adopted.
    let refused = |elf: Vec<u8>| {
        let other = tempfile::tempdir().unwrap();
        c3::export(other.path(), profile::C3_BOARD).unwrap();
        c3::adopt_build(other.path(), &outputs(), &elf).unwrap_err()
    };
    assert!(
        refused(elf_with(243, APPLICATION_ENTRY, "rustc version 1.92.0 (ded5c06cf 2025-12-08)", true))
            .contains("not compiled by the pinned Rust 1.93.0")
    );
    assert!(
        refused(elf_with(243, APPLICATION_ENTRY, COMPILER, false)).contains("no debug information")
    );
    assert!(
        refused(elf_with(243, 0x4200_0000, COMPILER, true)).contains("not the same program")
    );
    assert!(refused(elf_with(94, APPLICATION_ENTRY, COMPILER, true)).contains("not a RISC-V"));
    assert!(refused(b"MZ".to_vec()).contains("32-bit little-endian ELF"));

    // An artifact without its build record is not a C3 artifact.
    let mut bare = artifact.clone();
    bare.build = None;
    write_revision(folder.path(), &revision_record());
    assert!(
        bare.verify(folder.path())
            .unwrap_err()
            .contains("records no build")
    );
}

/// A controller for [`project::install_on`] that keeps its flash in memory and records what it
/// was asked to do. Its faults are switched on one at a time.
#[derive(Default)]
struct Fake {
    chip: String,
    mac: String,
    flash_bytes: u32,
    flash: BTreeMap<u32, Vec<u8>>,
    identified: usize,
    writes: usize,
    corrupt: bool,
    mac_after_write: Option<String>,
    /// The cable is lost after this many images of a write.
    interrupt_after: Option<usize>,
    on_identify: Option<Box<dyn FnMut()>>,
    console: String,
}

const MAC: &str = "12:34:56:78:9a:bc";

/// What the ESP32-C3 boot ROM and boot loader print while starting an application, with the
/// boot loader's own colour codes.
const BOOT: &str = "ESP-ROM:esp32c3-api1-20210207\r\nBuild:Feb  7 2021\r\nrst:0x1 (POWERON),boot:0xc (SPI_FAST_FLASH_BOOT)\r\n\u{1b}[0;32mI (31) boot: ESP-IDF v5.1-beta1 2nd stage bootloader\u{1b}[0m\r\n\u{1b}[0;32mI (45) boot: Loaded app from partition at offset 0x10000\u{1b}[0m\r\n";

impl Fake {
    fn board() -> Self {
        Self {
            chip: "esp32c3".into(),
            mac: MAC.into(),
            flash_bytes: 4 * 1024 * 1024,
            console: BOOT.into(),
            ..Self::default()
        }
    }
}

impl project::Device for &mut Fake {
    fn identify(&mut self, _chip: Chip) -> Result<project::ChipProbe, String> {
        self.identified += 1;
        if let Some(change) = self.on_identify.as_mut() {
            change();
        }
        let mac = match (&self.mac_after_write, self.writes) {
            (Some(other), 1..) => other.clone(),
            _ => self.mac.clone(),
        };
        Ok(project::ChipProbe {
            chip: self.chip.clone(),
            mac,
            flash_bytes: self.flash_bytes,
        })
    }

    fn write(&mut self, _chip: Chip, images: &[(u32, &[u8])]) -> Result<(), String> {
        self.writes += 1;
        for (index, (offset, bytes)) in images.iter().enumerate() {
            if self.interrupt_after == Some(index) {
                return Err("the serial link closed during the write".into());
            }
            let mut bytes = bytes.to_vec();
            if self.corrupt && *offset == 0x10000 {
                bytes[0] ^= 0xff;
            }
            self.flash.insert(*offset, bytes);
        }
        Ok(())
    }

    fn read(&mut self, _chip: Chip, offset: u32, length: usize) -> Result<Vec<u8>, String> {
        let held = self.flash.get(&offset).cloned().unwrap_or_default();
        Ok(held.into_iter().take(length).collect())
    }

    fn restart(&mut self, _cancellation: &Cancellation) -> Result<String, String> {
        Ok(self.console.clone())
    }
}

fn authorized(artifact: &Artifact) -> project::InstallAuthorization {
    let identity = Identity {
        protocol: 1,
        chip: "esp32c3".into(),
        public_key: format!("02{}", "a".repeat(64)),
        firmware: "lince-head-firmware 0.1.0".into(),
        provisioning: false,
        flash_bytes: 4 * 1024 * 1024,
        psram_bytes: 0,
    };
    project::authorize(&identity, &identity.public_key)
        .unwrap()
        .confirm(MAC, &artifact.fingerprint().unwrap())
        .unwrap()
}

fn install(folder: &Path, artifact: &Artifact, fake: &mut Fake) -> Result<project::Installation, String> {
    project::install_on(
        folder,
        artifact,
        &authorized(artifact),
        &Cancellation::default(),
        || Ok(fake),
    )
}

#[test]
fn a_changed_merged_image_is_refused_before_opening_the_device() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = wired_project(folder.path());
    let path = folder.path().join("build").join(c3::MERGED);
    let clean = fs::read(&path).unwrap();
    for address in [0, 0x8000, 0x9000, 0xffff, 0x10000] {
        let mut changed = clean.clone();
        changed[address] ^= 1;
        fs::write(&path, changed).unwrap();
        let mut fake = Fake::board();
        let refused = install(folder.path(), &artifact, &mut fake).unwrap_err();
        assert!(refused.contains("merged flash image"), "{address:#x}: {refused}");
        assert_eq!(fake.identified, 0);
        assert!(fake.flash.is_empty());
    }
    fs::write(&path, clean).unwrap();
    artifact.verify(folder.path()).unwrap();
    let mut wrong = artifact;
    wrong.bindings_sha384 = "f".repeat(96);
    assert!(wrong.verify(folder.path()).unwrap_err().contains("pin bindings"));
}

/// Ailuros 14, recovery after interruption: a write cut off part-way records nothing and says how
/// to recover over the cable; the same installation run again goes through every check from the
/// start and leaves the verified running image. Its record is physical evidence for the board
/// revision it was made on: after moving to a Custom revision, with the Rust sources unchanged,
/// it no longer counts, and the bench image is refused before any device.
#[test]
fn an_interrupted_write_records_nothing_and_recovers_by_installing_again() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = wired_project(folder.path());

    let mut fake = Fake::board();
    fake.interrupt_after = Some(1);
    let refused = install(folder.path(), &artifact, &mut fake).unwrap_err();
    assert!(refused.contains("The write was interrupted"), "{refused}");
    assert!(refused.contains("Nothing was recorded"), "{refused}");
    assert!(refused.contains("download mode"), "the recovery path is named: {refused}");
    assert_eq!((fake.writes, fake.identified), (1, 1), "nothing after the cut was read");
    assert_eq!(fake.flash.len(), 1, "the device holds part of the image");
    assert!(!fake.flash.contains_key(&0x10000));

    // Recovery: the same installation again, from the start.
    fake.interrupt_after = None;
    let installed = install(folder.path(), &artifact, &mut fake).unwrap();
    assert_eq!((fake.writes, fake.identified), (2, 3));
    assert_eq!(fake.flash[&0x10000], APPLICATION_BYTES.to_vec());
    assert!(installed.started.is_some(), "seen starting before it is recorded");

    // The record holds for the board revision it was made on.
    let origin = firmware::origin::Origin {
        schema: firmware::origin::SCHEMA.into(),
        project: "project-1".into(),
        placement: "slot-1".into(),
        folder: "head".into(),
        revision: None,
    };
    let bench = firmware::origin::board_revision(folder.path()).unwrap();
    assert!(bench.is_some(), "the wired project is bound to a verified revision");
    let said = firmware::origin::Said {
        authorized: "the probed ESP and the compiled image",
        evidence: "read back unchanged and seen starting",
        at: "t",
    };
    let record = firmware::origin::installation(&origin, &installed, bench.clone(), said);
    assert!(firmware::origin::standing(&record, bench.as_ref()).is_ok());

    // Moving to Custom: the Rust sources are the same, the board revision is not.
    let main = fs::read(folder.path().join("src/main.rs")).unwrap();
    let mut custom = revision_record();
    custom.board = c3::BOARD.into();
    custom.revision = "custom-1".into();
    custom.evidence = "Measured on the first custom carrier by the builder".into();
    write_revision(folder.path(), &custom);
    assert_eq!(fs::read(folder.path().join("src/main.rs")).unwrap(), main);
    let now = firmware::origin::board_revision(folder.path()).unwrap();
    let stale = firmware::origin::standing(&record, now.as_ref()).unwrap_err();
    assert!(stale.contains("new physical evidence"), "{stale}");
    assert!(stale.contains("custom-1"), "{stale}");
    let mut untouched = Fake::board();
    let refused = install(folder.path(), &artifact, &mut untouched).unwrap_err();
    assert!(refused.contains("board revision changed"), "{refused}");
    assert_eq!(untouched.identified, 0, "fresh pin validation comes before any device");
}

#[test]
fn installation_checks_the_device_again_and_records_only_a_verified_running_image() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = wired_project(folder.path());

    let mut fake = Fake::board();
    let installed = install(folder.path(), &artifact, &mut fake).unwrap();
    assert_eq!(fake.writes, 1);
    assert_eq!(fake.identified, 2, "identified before the write and again after it");
    assert_eq!(installed.chip, "esp32c3");
    assert_eq!(installed.mac, MAC);
    assert_eq!(installed.fingerprint, artifact.fingerprint().unwrap());
    let recorded: Vec<(u32, String)> = artifact
        .images
        .iter()
        .map(|image| (image.offset, image.sha384.clone()))
        .collect();
    assert_eq!(installed.images, recorded);
    assert_eq!(
        installed.started.as_deref(),
        Some("I (45) boot: Loaded app from partition at offset 0x10000")
    );
    assert_eq!(fake.flash[&0x10000], APPLICATION_BYTES.to_vec());

    // A swapped device, another chip or too little flash: refused before any write.
    let mut swapped = Fake::board();
    swapped.mac = "12:34:56:78:9a:bd".into();
    let refused = install(folder.path(), &artifact, &mut swapped).unwrap_err();
    assert!(refused.contains("confirmed MAC"), "{refused}");
    assert_eq!(swapped.writes, 0);
    let mut other_chip = Fake::board();
    other_chip.chip = "esp32s3".into();
    assert!(install(folder.path(), &artifact, &mut other_chip).is_err());
    assert_eq!(other_chip.writes, 0);
    let mut small = Fake::board();
    small.flash_bytes = 2 * 1024 * 1024;
    assert!(install(folder.path(), &artifact, &mut small).is_err());
    assert_eq!(small.writes, 0);

    // The image is checked again after the device: one changed meanwhile is never written.
    let mut racing = Fake::board();
    let application = folder.path().join("build/head.bin");
    racing.on_identify = Some(Box::new(move || {
        fs::write(&application, [0x33; 256]).unwrap();
    }));
    assert!(install(folder.path(), &artifact, &mut racing).is_err());
    assert_eq!(racing.writes, 0);
    fs::write(folder.path().join("build/head.bin"), APPLICATION_BYTES).unwrap();

    // A write that did not land, or another device answering after it, is not recorded.
    let mut corrupt = Fake::board();
    corrupt.corrupt = true;
    let refused = install(folder.path(), &artifact, &mut corrupt).unwrap_err();
    assert!(refused.contains("another image at 0x10000"), "{refused}");
    let mut replaced = Fake::board();
    replaced.mac_after_write = Some("12:34:56:78:9a:bd".into());
    let refused = install(folder.path(), &artifact, &mut replaced).unwrap_err();
    assert!(refused.contains("Another device answered"), "{refused}");

    // The image must be seen starting: booted from flash once, loaded at 0x10000, no failure.
    for (console, expected) in [
        (
            "rst:0x1 (POWERON),boot:0x3 (DOWNLOAD(USB/UART0))\r\nwaiting for download\r\n"
                .to_owned(),
            "did not boot from flash",
        ),
        (
            BOOT.replace("I (45) boot: Loaded app", "I (45) boot: Skipped app"),
            "did not start the application at 0x10000",
        ),
        (
            format!("{BOOT}Guru Meditation Error: Core  0 panic'ed (Illegal instruction).\r\n"),
            "failed while starting: Guru Meditation Error",
        ),
        (format!("{BOOT}{BOOT}"), "restarted again"),
        (
            BOOT.replace(
                "I (45) boot: Loaded",
                "E (40) boot: Factory app partition is not bootable\r\nI (45) boot: Loaded",
            ),
            "failed while starting: E (40) boot: Factory app partition is not bootable",
        ),
    ] {
        let mut fake = Fake::board();
        fake.console = console;
        let refused = install(folder.path(), &artifact, &mut fake).unwrap_err();
        assert!(refused.contains(expected), "{refused}");
    }

    // A bench build carries no board revision, and no physical write accepts it.
    let bench = tempfile::tempdir().unwrap();
    let artifact = c3_project(bench.path());
    let mut untouched = Fake::board();
    let refused = install(bench.path(), &artifact, &mut untouched).unwrap_err();
    assert!(refused.contains("verified board revision"), "{refused}");
    assert_eq!(untouched.identified, 0, "no device was reached");

    // Moving to another revision needs fresh pin validation: the image built for the first one
    // is refused by name, before any device is reached.
    let folder = tempfile::tempdir().unwrap();
    let artifact = wired_project(folder.path());
    let mut custom = revision_record();
    custom.board = c3::BOARD.into();
    custom.revision = "custom-1".into();
    custom.evidence = "Measured on the first custom module by the builder".into();
    write_revision(folder.path(), &custom);
    let mut untouched = Fake::board();
    let refused = install(folder.path(), &artifact, &mut untouched).unwrap_err();
    assert!(refused.contains("board revision changed"), "{refused}");
    assert_eq!(untouched.identified, 0);
}

/// The actual peripheral fields in all three entry points must follow the
/// selected GPIO. Preserve a builder's unrelated references to the old pad.
#[test]
fn the_inspector_rebinds_every_c3_adapter_without_rewriting_user_code() {
    use lince_ailuros::firmware::{Application, Controller};
    let controller = Controller { placement: "17".into(), folder: "head".into() };
    for (app, signal, before, after) in [
        (Application::Sensor, "sensor", 3, 2),
        (Application::Sensor, "sensor_present", 4, 5),
        (Application::Sensor, "indicator", 8, 9),
        (Application::Isolated, "sim_tx", 7, 10),
        (Application::Paired, "watchdog", 1, 9),
    ] {
        let files = app.members(&controller, profile::C3_BOARD).unwrap()
            .into_iter().collect::<BTreeMap<_, _>>();
        let old = PinBindings::read(&files["firmware/head/pins.json"], Chip::Esp32C3).unwrap();
        let mut new = old.clone();
        let pad = new.by_signal.get_mut(signal).unwrap();
        assert_eq!(pad.gpio, before);
        pad.gpio = after;
        let mut source = files["firmware/head/src/main.rs"].clone();
        let note = format!("// Original assignment was peripherals.GPIO{before}\r\n");
        source.extend_from_slice(note.as_bytes());
        let updated = c3::pins::remap(&source, &old, &new).unwrap();
        let text = std::str::from_utf8(&updated).unwrap();
        assert!(text.ends_with(&note));
        assert!(text.contains(&format!("let pin_{signal} = peripherals.GPIO{after};")));
        if signal == "sensor" {
            assert!(text.contains("use esp_hal::peripherals::GPIO2 as SensorPad;"));
            assert!(!text.contains("GPIO3 as SensorPad"));
        }
        assert!(c3::pins::check(&source, &new).is_err());
        assert!(c3::pins::check(&updated, &old).is_err());
        assert_eq!(c3::pins::remap(&updated, &new, &old).unwrap(), source);
        let hand_edit = text.replace(&format!("let pin_{signal} ="), "let custom =");
        assert!(c3::pins::remap(hand_edit.as_bytes(), &new, &old).is_err());
        let duplicate = format!("{text}\nlet extra = peripherals.GPIO2;\n");
        assert!(c3::pins::check(duplicate.as_bytes(), &new).is_err());
    }
}

#[test]
fn a_comment_or_an_inactive_block_cannot_bind_a_physical_gpio() {
    let folder = tempfile::tempdir().unwrap();
    c3::export(folder.path(), profile::C3_BOARD).unwrap();
    let pins = c3::bindings(folder.path()).unwrap();
    let source = fs::read_to_string(folder.path().join("src/main.rs")).unwrap();
    let expected = "let pin_indicator = peripherals.GPIO8; // output";
    assert!(source.contains(expected));
    for replacement in [
        format!("/*\n{expected}\n*/\nlet pin_indicator = peripherals . GPIO9;"),
        format!("let _example = r#\"\n{expected}\n\"#;\nlet pin_indicator = peripherals . GPIO9;"),
        format!("#[cfg(any())]\n{expected}\nlet pin_indicator = peripherals . GPIO9;"),
        format!("if false {{\n{expected}\n}}\nlet pin_indicator = peripherals . GPIO9;"),
        format!("{expected}\nlet other = peripherals . GPIO10;"),
        format!("{expected}\nlet pin_indicator = pin_sensor_present;"),
    ] {
        let changed = source.replace(expected, &replacement);
        assert!(c3::pins::check(changed.as_bytes(), &pins).is_err(), "{replacement}");
        assert!(c3::pins::remap(changed.as_bytes(), &pins, &pins).is_err());
    }
    let annotated = format!("{source}\n/* peripherals.GPIO9 */\nconst NOTE: &str = \"peripherals.GPIO8\";\n");
    assert_eq!(c3::pins::remap(annotated.as_bytes(), &pins, &pins).unwrap(), annotated.as_bytes());
}
