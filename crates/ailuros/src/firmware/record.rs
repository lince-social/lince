//! The build record of a controller's firmware inside the `.ailuros` project (Ailuros 14,
//! "Capture features, compiler version, build inputs, debug ELF and the target-specific
//! installation images, offsets and digests. Link them to the exact project and board revision.
//! Keep credentials out of the archive").
//!
//! **What is kept.** One C3 build ([`crate::project::c3::adopt_build`]) leaves an [`Artifact`]:
//! the locked inputs (toolchain, target, lockfile digest, profile, features), the compiler the ELF
//! names itself, the debug ELF's digest, the three installation images with their offsets and
//! digests, the source and pin-map digests and the verified board revision. [`staged`] turns it
//! into the project members under `firmware/<folder>/build/`: the merged image, the three images,
//! the debug ELF, and [`FILE`], a [`Record`] linking all of them to the exact project (its
//! identity, the revision it was opened at and every source path with the digest it was read at)
//! and to the tools that ran. Every image and the ELF are checked against the digests the
//! artifact names before anything is staged.
//!
//! **Credentials stay out.** [`credentials`] names every member that carries a private key, or a
//! password, secret, token or pre-shared key written as a value; [`staged`] refuses a build whose
//! sources or outputs carry one, so none reaches the archive. A firmware project's Wi-Fi password
//! and a device's enrollment keys belong to the unit and to Karma, never to the design.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};

use super::Controller;
use crate::Result;
use crate::project::Artifact;
use crate::project::c3::{DEBUG_ELF, MERGED};

pub const SCHEMA: &str = "ailuros.firmware-build/1";
/// The record, under the controller's `build/` folder.
pub const FILE: &str = "build/build.json";
/// Where a build's members live inside the controller's firmware project.
pub const BUILD: &str = "build/";

/// One step of the chain as it ran: its capability and the provider version the worker reported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub capability: String,
    pub version: Option<String>,
    /// Why it did not need to run, when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// One build of one controller's firmware, linked to the exact project it was built from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub schema: String,
    /// The project's identity, which survives every revision.
    pub project: String,
    /// The saved revision the project was opened at, `None` for a project never saved.
    pub revision: Option<String>,
    /// The controller occurrence and its firmware folder.
    pub placement: String,
    pub folder: String,
    /// Every source the build read, by project path, with the digest it was read at.
    pub sources: BTreeMap<String, String>,
    /// The chain's steps as they ran.
    pub steps: Vec<Step>,
    /// What the build adopted: locked inputs, compiler, debug ELF, images with their offsets and
    /// digests, and the verified board revision.
    pub artifact: Artifact,
}

impl Record {
    /// One line a builder reads.
    pub fn line(&self) -> String {
        let images = self
            .artifact
            .images
            .iter()
            .map(|image| format!("{} at {:#x}", image.path, image.offset))
            .collect::<Vec<_>>()
            .join(", ");
        match &self.artifact.build {
            Some(built) => format!(
                "{} for {} · {} · features [{}] · {} · images {images} · board revision {}",
                self.artifact.chip,
                built.locked.target,
                built.compiler,
                built.locked.features.join(", "),
                built.debug_elf.path,
                built
                    .revision
                    .as_ref()
                    .map_or("none (a bench build installs nowhere)", |r| r.label.as_str())
            ),
            None => format!("{} · images {images} · no build record", self.artifact.chip),
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Record> {
        let record: Record = serde_json::from_slice(bytes)
            .map_err(|e| format!("The firmware build record does not read: {e}"))?;
        if record.schema != SCHEMA {
            return Err(format!("A firmware build record must declare `{SCHEMA}`"));
        }
        Ok(record)
    }
}

fn sha384(bytes: &[u8]) -> String {
    Sha384::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The credential `bytes` of the member `path` carry, in words, or `None`: a PEM or OpenSSH
/// private key anywhere, or, in a text member, a password, passphrase, secret, token, pre-shared
/// key or API key written as a non-empty quoted value (`WIFI_PASSWORD: &str = "…"`,
/// `"token": "…"`, `psk = "…"`).
pub fn credential(path: &str, bytes: &[u8]) -> Option<String> {
    let private = |text: &[u8]| {
        text.windows(11).any(|w| w == b"PRIVATE KEY")
            && text.windows(10).any(|w| w == b"-----BEGIN")
    };
    if private(bytes) {
        return Some(format!("{path} carries a private key"));
    }
    let text = std::str::from_utf8(bytes).ok()?;
    const WORDS: [&str; 7] = [
        "password",
        "passphrase",
        "secret",
        "token",
        "psk",
        "api_key",
        "apikey",
    ];
    for (number, line) in text.lines().enumerate() {
        let Some(at) = line.find(['=', ':']) else {
            continue;
        };
        let (name, value) = line.split_at(at);
        let name = name.to_ascii_lowercase();
        let Some(word) = WORDS.iter().find(|word| name.contains(*word)) else {
            continue;
        };
        // A value is a quoted, non-empty literal after the separator (`: &str =` included).
        let quoted = value
            .split('"')
            .nth(1)
            .is_some_and(|inside| !inside.trim().is_empty());
        if quoted {
            return Some(format!(
                "{path} line {} writes a {word} as a value",
                number + 1
            ));
        }
    }
    None
}

/// Every credential `members` carry, one sentence each; empty when none does.
pub fn credentials<'a>(members: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<String> {
    members
        .into_iter()
        .filter_map(|(path, bytes)| credential(path, bytes))
        .collect()
}

/// The project members one build of `controller` stages, by project path: the merged image, the
/// three installation images, the debug ELF and the [`Record`]. `outputs` are the build folder's
/// files by name; each image and the ELF must match the digest `record.artifact` names. Refused,
/// with nothing to stage, when a file is missing or differs, or when a source or an output
/// carries a credential ([`credentials`]).
pub fn staged(
    controller: &Controller,
    record: &Record,
    sources: &BTreeMap<String, Vec<u8>>,
    outputs: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<(String, Vec<u8>)>> {
    if record.schema != SCHEMA
        || record.placement != controller.placement
        || record.folder != controller.folder
    {
        return Err(format!(
            "The build record is not {}'s firmware build",
            controller.path("")
        ));
    }
    let built = record.artifact.build.as_ref().ok_or(
        "The build adopted no record of its inputs, compiler and debug ELF; compile again",
    )?;
    let mut members = Vec::new();
    let take = |name: &str| {
        outputs
            .get(name)
            .ok_or_else(|| format!("The build left no {name}"))
    };
    for image in &record.artifact.images {
        let bytes = take(&image.path)?;
        if sha384(bytes) != image.sha384 {
            return Err(format!(
                "{} is not the image the build recorded at {:#x}",
                image.path, image.offset
            ));
        }
        members.push((controller.path(&format!("{BUILD}{}", image.path)), bytes.clone()));
    }
    let elf = take(DEBUG_ELF)?;
    if built.debug_elf.path != DEBUG_ELF || sha384(elf) != built.debug_elf.sha384 {
        return Err("The debug ELF is not the one the build recorded".into());
    }
    members.push((controller.path(&format!("{BUILD}{DEBUG_ELF}")), elf.clone()));
    let merged = take(MERGED)?;
    // A valid digest for each separate output is insufficient: a different
    // aggregate could otherwise be kept beside the verified images. Re-read
    // the actual flash map and require the exact three positions and bytes.
    if merged.len() as u64 > u64::from(record.artifact.flash_bytes)
        || outputs.get("image.bin").is_some_and(|bytes| bytes != merged)
    {
        return Err("The merged flash image differs from the target output or exceeds the board.".into());
    }
    let parts = crate::project::c3::split(merged)?;
    if record.artifact.images.len() != parts.len() {
        return Err("A target build must keep all three installation images.".into());
    }
    for (image, (name, offset, bytes)) in record.artifact.images.iter().zip(parts) {
        if image.path != name || image.offset != offset || take(name)? != &bytes {
            return Err(format!("The merged flash image does not match {name} at {offset:#x}."));
        }
    }
    use crate::project::c3::{APPLICATION_OFFSET, PARTITION_TABLE_BYTES, PARTITION_TABLE_OFFSET};
    let reserved = (PARTITION_TABLE_OFFSET + PARTITION_TABLE_BYTES) as usize..APPLICATION_OFFSET as usize;
    if merged[reserved].iter().any(|&b| b != 0xff) {
        return Err("The merged flash image contains data in protected storage.".into());
    }
    members.push((controller.path(&format!("{BUILD}{MERGED}")), merged.clone()));
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    members.push((controller.path(FILE), bytes));
    let found = credentials(
        sources
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
            .chain(members.iter().map(|(path, bytes)| (path.as_str(), bytes.as_slice()))),
    );
    if !found.is_empty() {
        return Err(format!(
            "Nothing was staged: a credential never enters the archive. {}",
            found.join("; ")
        ));
    }
    if sources.len() != record.sources.len() || sources.is_empty() {
        return Err("The build did not record the exact set of firmware sources.".into());
    }
    let root = controller.path("");
    for (path, bytes) in sources {
        let digest = format!("{:x}", sha2::Sha256::digest(bytes));
        if !path.starts_with(&root) || record.sources.get(path) != Some(&digest) {
            return Err(format!("{path} does not match the source the build recorded."));
        }
    }
    Ok(members)
}

/// The emulation record, under the controller's `build/` folder.
pub const EMULATION_FILE: &str = "build/emulation.json";
pub const EMULATION_SCHEMA: &str = "ailuros.firmware-emulation/1";

/// One RV32I build of a controller's portable half for the Laboratory emulator
/// ([`crate::project::c3::emulation`]), linked to the exact project, and what its run reproduced.
/// It is a separate result from the target build: it certifies nothing about the C3 image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emulation {
    pub schema: String,
    pub project: String,
    pub revision: Option<String>,
    pub placement: String,
    pub folder: String,
    /// Every source the build read, by project path, with the digest it was read at.
    pub sources: BTreeMap<String, String>,
    /// The `cargo.build` job as it ran.
    pub step: Step,
    /// The target, [`crate::project::c3::emulation::TARGET`].
    pub target: String,
    /// The linked program's SHA-384.
    pub elf_sha384: String,
    /// The instructions and registers it uses, as the subset check read them.
    pub uses: String,
    /// What its run on two Laboratory devices reproduced, or why it did not.
    pub reproduced: std::result::Result<String, String>,
}

impl Emulation {
    pub fn read(bytes: &[u8]) -> Result<Emulation> {
        let record: Emulation = serde_json::from_slice(bytes)
            .map_err(|e| format!("The emulation record does not read: {e}"))?;
        if record.schema != EMULATION_SCHEMA {
            return Err(format!("An emulation record must declare `{EMULATION_SCHEMA}`"));
        }
        Ok(record)
    }

    /// One line a builder reads.
    pub fn line(&self) -> String {
        format!(
            "{} with {} {} · uses {} · {}",
            self.target,
            self.step.capability,
            self.step.version.as_deref().unwrap_or("of unknown version"),
            self.uses,
            match &self.reproduced {
                Ok(said) => said.clone(),
                Err(why) => format!("did not reproduce the known sequence: {why}"),
            }
        )
    }
}

/// The members one emulation build of `controller` stages: the linked program and the record,
/// the program checked against the digest the record names. Refused, with nothing to stage, when
/// the record is another controller's, the program differs, or a source carries a credential.
pub fn emulation_staged(
    controller: &Controller,
    record: &Emulation,
    sources: &BTreeMap<String, Vec<u8>>,
    elf: &[u8],
) -> Result<Vec<(String, Vec<u8>)>> {
    if record.schema != EMULATION_SCHEMA
        || record.placement != controller.placement
        || record.folder != controller.folder
    {
        return Err(format!(
            "The emulation record is not {}'s emulation build",
            controller.path("")
        ));
    }
    if sha384(elf) != record.elf_sha384 {
        return Err("The emulation program is not the one its record names".into());
    }
    let found = credentials(
        sources
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    );
    if !found.is_empty() {
        return Err(format!(
            "Nothing was staged: a credential never enters the archive. {}",
            found.join("; ")
        ));
    }
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(vec![
        (
            controller.path(&format!("{BUILD}{}", crate::project::c3::emulation::ELF)),
            elf.to_vec(),
        ),
        (controller.path(EMULATION_FILE), bytes),
    ])
}

/// The host-test record, under the controller's `build/` folder.
pub const HOST_TESTS_FILE: &str = "build/host-tests.json";
pub const HOST_TESTS_SCHEMA: &str = "ailuros.firmware-host-tests/1";

/// One run of a controller's own tests on the builder's host
/// ([`crate::project::c3::host`]), linked to the exact project: each test by its full name and
/// whether it passed. A separate result from the target build, the emulation, the installation
/// and the enrollment: it says what the portable logic does on a host, nothing about a device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostTests {
    pub schema: String,
    pub project: String,
    pub revision: Option<String>,
    pub placement: String,
    pub folder: String,
    /// Every source the tests were built from, by project path, with the digest it was read at.
    pub sources: BTreeMap<String, String>,
    /// The `cargo.test` job as it ran.
    pub step: Step,
    /// The host triple the tests ran on.
    pub host: String,
    /// Each test's full name, and whether it passed.
    pub tests: Vec<(String, bool)>,
}

impl HostTests {
    pub fn read(bytes: &[u8]) -> Result<HostTests> {
        let record: HostTests = serde_json::from_slice(bytes)
            .map_err(|e| format!("The host-test record does not read: {e}"))?;
        if record.schema != HOST_TESTS_SCHEMA {
            return Err(format!("A host-test record must declare `{HOST_TESTS_SCHEMA}`"));
        }
        if record.tests.is_empty() {
            return Err("A host-test record names at least one test".into());
        }
        Ok(record)
    }

    /// Whether every test passed.
    pub fn passed(&self) -> bool {
        self.tests.iter().all(|(_, passed)| *passed)
    }

    /// One line a builder reads: the counts, then every test by name with its verdict.
    pub fn line(&self) -> String {
        let failed = self.tests.iter().filter(|(_, passed)| !passed).count();
        let each: Vec<String> = self
            .tests
            .iter()
            .map(|(name, passed)| {
                format!("{name} {}", if *passed { "passed" } else { "failed" })
            })
            .collect();
        format!(
            "{} passed, {failed} failed on {} with {} {}: {}",
            self.tests.len() - failed,
            self.host,
            self.step.capability,
            self.step.version.as_deref().unwrap_or("of unknown version"),
            each.join("; ")
        )
    }
}

/// The one member a host-test run of `controller` stages: its record. Refused, with nothing to
/// stage, when the record is another controller's or a source carries a credential.
pub fn host_tests_staged(
    controller: &Controller,
    record: &HostTests,
    sources: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<(String, Vec<u8>)>> {
    if record.schema != HOST_TESTS_SCHEMA
        || record.placement != controller.placement
        || record.folder != controller.folder
    {
        return Err(format!(
            "The host-test record is not {}'s host tests",
            controller.path("")
        ));
    }
    let found = credentials(
        sources
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    );
    if !found.is_empty() {
        return Err(format!(
            "Nothing was staged: a credential never enters the archive. {}",
            found.join("; ")
        ));
    }
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(vec![(controller.path(HOST_TESTS_FILE), bytes)])
}

/// [`sha384`] for a caller that records a program it built.
pub fn digest(bytes: &[u8]) -> String {
    sha384(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::c3::{APPLICATION, APPLICATION_OFFSET, BOOTLOADER, PARTITION_TABLE};
    use crate::project::{Built, DebugElf, FirmwareMode, Image};

    fn controller() -> Controller {
        Controller {
            placement: "slot-1".into(),
            folder: "head".into(),
        }
    }

    /// Three images, an ELF and a merged map of the test's own bytes, and the record naming them.
    fn build() -> (Record, BTreeMap<String, Vec<u8>>) {
        let outputs: BTreeMap<String, Vec<u8>> = [
            (BOOTLOADER, vec![0xe9, 1]),
            (PARTITION_TABLE, vec![0xaa, 0x50]),
            (APPLICATION, vec![0xe9, 2, 3]),
            (DEBUG_ELF, b"\x7fELF test".to_vec()),
            (MERGED, {
                let mut map = vec![0xff; 0x10003];
                map[..2].copy_from_slice(&[0xe9, 1]);
                map[0x8000..0x8002].copy_from_slice(&[0xaa, 0x50]);
                map[0x10000..].copy_from_slice(&[0xe9, 2, 3]);
                map
            }),
        ]
        .into_iter()
        .map(|(name, bytes)| (name.to_owned(), bytes))
        .collect();
        let image = |path: &str, offset| Image {
            offset,
            path: path.to_owned(),
            sha384: sha384(&outputs[path]),
        };
        let record = Record {
            schema: SCHEMA.into(),
            project: "project-1".into(),
            revision: Some("rev-7".into()),
            placement: "slot-1".into(),
            folder: "head".into(),
            sources: BTreeMap::from([(
                "firmware/head/src/main.rs".into(),
                "ef32637cb9c3ec2e3968c9cbdf26a5e9c172be94f88af533e14bd43f892d5297".into(),
            )]),
            steps: vec![Step {
                capability: "cargo.build".into(),
                version: Some("1.93.0".into()),
                skipped: None,
            }],
            artifact: Artifact {
                version: 1,
                mode: FirmwareMode::Workflow,
                chip: "esp32c3".into(),
                idf: "esp-hal-1.0.0".into(),
                flash_bytes: 4 * 1024 * 1024,
                source_sha384: "s".into(),
                bindings_sha384: "b".into(),
                target: "riscv32imc-unknown-none-elf".into(),
                images: vec![
                    image(BOOTLOADER, 0),
                    image(PARTITION_TABLE, 0x8000),
                    image(APPLICATION, APPLICATION_OFFSET),
                ],
                build: Some(Built {
                    locked: crate::project::c3::Locked {
                        toolchain: "1.93.0".into(),
                        target: "riscv32imc-unknown-none-elf".into(),
                        lockfile_sha384: "l".into(),
                        profile: "release".into(),
                        features: vec!["wired".into()],
                    },
                    compiler: "rustc version 1.93.0 (254b59607 2026-01-19)".into(),
                    debug_elf: DebugElf {
                        path: DEBUG_ELF.into(),
                        sha384: sha384(&outputs[DEBUG_ELF]),
                    },
                    revision: None,
                }),
            },
        };
        (record, outputs)
    }

    #[test]
    fn a_merged_map_and_its_record_must_match_every_frozen_input_and_segment() {
        let (record, outputs) = build();
        let mut sources = BTreeMap::from([(
            "firmware/head/src/main.rs".to_owned(),
            b"fn main() {}".to_vec(),
        )]);
        let accept = |record, sources, outputs| staged(&controller(), record, sources, outputs);
        accept(&record, &sources, &outputs).unwrap();
        for address in [0, 0x8000, 0x9000, 0x10001] {
            let mut wrong = outputs.clone();
            wrong.get_mut(MERGED).unwrap()[address] ^= 1;
            let reason = accept(&record, &sources, &wrong).unwrap_err();
            assert!(reason.contains("merged flash image"), "{address:#x}: {reason}");
        }
        let mut wrong = outputs.clone();
        wrong.insert("image.bin".into(), vec![0xe9]);
        assert!(accept(&record, &sources, &wrong).is_err());
        let mut short = record.clone();
        short.artifact.images.pop();
        assert!(accept(&short, &sources, &outputs).unwrap_err().contains("all three"));
        let mut moved = record.clone();
        moved.artifact.images[2].offset = 0x9000;
        assert!(accept(&moved, &sources, &outputs).unwrap_err().contains("0x10000"));
        sources.insert("firmware/head/src/helper.rs".into(), vec![]);
        assert!(accept(&record, &sources, &outputs).unwrap_err().contains("exact set"));
        sources.remove("firmware/head/src/helper.rs");
        sources.get_mut("firmware/head/src/main.rs").unwrap().push(b'\n');
        let why = accept(&record, &sources, &outputs).unwrap_err();
        assert!(why.contains("src/main.rs") && why.contains("source"), "{why}");
    }

    /// A build's images, ELF and record are staged under the controller's `build/`, the record
    /// naming the project, its revision and every source digest; it reads back. An image that is
    /// not the recorded one, a missing ELF and a record of another controller stage nothing.
    #[test]
    fn a_build_is_staged_with_its_record_linked_to_the_exact_project() {
        let (record, outputs) = build();
        let sources = BTreeMap::from([(
            "firmware/head/src/main.rs".to_owned(),
            b"fn main() {}".to_vec(),
        )]);
        let members = staged(&controller(), &record, &sources, &outputs).unwrap();
        let paths: Vec<&str> = members.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            paths,
            [
                "firmware/head/build/bootloader.bin",
                "firmware/head/build/partition-table.bin",
                "firmware/head/build/head.bin",
                "firmware/head/build/head.elf",
                "firmware/head/build/firmware.bin",
                "firmware/head/build/build.json",
            ]
        );
        let read = Record::read(&members[5].1).unwrap();
        assert_eq!((read.project.as_str(), read.revision.as_deref()), ("project-1", Some("rev-7")));
        assert_eq!(read.sources, record.sources);
        assert!(read.line().contains("features [wired]"), "{}", read.line());
        assert!(read.line().contains("head.bin at 0x10000"), "{}", read.line());

        let mut swapped = outputs.clone();
        swapped.insert(APPLICATION.into(), vec![0xe9, 7]);
        assert!(
            staged(&controller(), &record, &sources, &swapped)
                .unwrap_err()
                .contains("head.bin is not the image the build recorded at 0x10000")
        );
        let mut no_elf = outputs.clone();
        no_elf.remove(DEBUG_ELF);
        assert!(staged(&controller(), &record, &sources, &no_elf).is_err());
        let other = Controller {
            placement: "slot-2".into(),
            folder: "head".into(),
        };
        assert!(staged(&other, &record, &sources, &outputs).is_err());
    }

    /// An emulation build stages its program and its record under `build/`, the record reading
    /// back with its sources and what it reproduced; another program or controller stages nothing.
    #[test]
    fn an_emulation_build_is_staged_apart_from_the_target_build() {
        let elf = b"\x7fELF rv32i".to_vec();
        let record = Emulation {
            schema: EMULATION_SCHEMA.into(),
            project: "project-1".into(),
            revision: None,
            placement: "slot-1".into(),
            folder: "head".into(),
            sources: BTreeMap::from([("firmware/head/src/sample.rs".into(), "ab".into())]),
            step: Step {
                capability: "cargo.build".into(),
                version: Some("1.93.0".into()),
                skipped: None,
            },
            target: "riscv32i-unknown-none-elf".into(),
            elf_sha384: digest(&elf),
            uses: "40 instruction words".into(),
            reproduced: Ok("01 00 55 05 then 02 00 aa 0a".into()),
        };
        let sources = BTreeMap::new();
        let members = emulation_staged(&controller(), &record, &sources, &elf).unwrap();
        assert_eq!(members[0].0, "firmware/head/build/emulation.elf");
        assert_eq!(members[1].0, "firmware/head/build/emulation.json");
        let read = Emulation::read(&members[1].1).unwrap();
        assert_eq!(read, record);
        assert!(read.line().contains("01 00 55 05 then 02 00 aa 0a"), "{}", read.line());
        assert!(emulation_staged(&controller(), &record, &sources, b"other").is_err());
        let mut failed = record.clone();
        failed.reproduced = Err("At 1.1 V the program transmitted 00".into());
        assert!(failed.line().contains("did not reproduce the known sequence"));
    }

    /// A host-test run stages only its record, which reads back with every test by name and its
    /// verdict; a failing test is kept as a failure; another controller's record stages nothing.
    #[test]
    fn host_tests_are_staged_apart_with_each_test_and_its_verdict() {
        let record = HostTests {
            schema: HOST_TESTS_SCHEMA.into(),
            project: "project-1".into(),
            revision: Some("rev-1".into()),
            placement: "slot-1".into(),
            folder: "head".into(),
            sources: BTreeMap::from([("firmware/head/src/driver.rs".into(), "ab".into())]),
            step: Step {
                capability: "cargo.test".into(),
                version: Some("1.93.0".into()),
                skipped: None,
            },
            host: "x86_64-unknown-linux-gnu".into(),
            tests: vec![
                ("driver::tests::the_same_logic_runs_on_a_recorded_board".into(), true),
                ("sample::tests::sample_boundaries".into(), false),
            ],
        };
        let members = host_tests_staged(&controller(), &record, &BTreeMap::new()).unwrap();
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].0, "firmware/head/build/host-tests.json");
        let read = HostTests::read(&members[0].1).unwrap();
        assert_eq!(read, record);
        assert!(!read.passed());
        let line = read.line();
        assert!(line.starts_with("1 passed, 1 failed on x86_64"), "{line}");
        assert!(line.contains("sample::tests::sample_boundaries failed"), "{line}");
        let other = Controller {
            placement: "slot-2".into(),
            folder: "head".into(),
        };
        assert!(host_tests_staged(&other, &record, &BTreeMap::new()).is_err());
        let mut empty = record;
        empty.tests.clear();
        let bytes = serde_json::to_vec(&empty).unwrap();
        assert!(HostTests::read(&bytes).is_err(), "a run with no test is no record");
    }

    /// A private key, a Wi-Fi password in a source and a token in a configuration are each named
    /// by member and line, and stop the build from being staged; names alone are no credential.
    #[test]
    fn a_credential_never_enters_the_archive() {
        assert_eq!(
            credential(
                "firmware/head/src/main.rs",
                b"fn main() {}\nconst WIFI_PASSWORD: &str = \"hunter2\";\n"
            )
            .as_deref(),
            Some("firmware/head/src/main.rs line 2 writes a password as a value")
        );
        assert!(
            credential("k.pem", b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA")
                .unwrap()
                .contains("private key")
        );
        assert!(credential("c.json", b"{\n  \"token\": \"abc\"\n}").is_some());
        // A name with no value, and an empty one, carry nothing.
        assert_eq!(credential("a.rs", b"let password = read_password();\n"), None);
        assert_eq!(credential("b.toml", b"psk = \"\"\n"), None);
        assert_eq!(credential("c.rs", b"// the token stream\n"), None);

        let (record, outputs) = build();
        let sources = BTreeMap::from([(
            "firmware/head/src/main.rs".to_owned(),
            b"const WIFI_PSK: &str = \"secret-value\";\n".to_vec(),
        )]);
        let refused = staged(&controller(), &record, &sources, &outputs).unwrap_err();
        assert!(refused.starts_with("Nothing was staged: a credential"), "{refused}");
    }
}
