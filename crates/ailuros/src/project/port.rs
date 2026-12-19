//! An old firmware project, opened as it is, and the reviewed Rust port offered for it (Ailuros 14,
//! existing projects).
//!
//! **Open.** [`open`] reads an ESP-IDF project folder (the S3 C project [`super::export_for_board`]
//! writes, with its iroh and protocol parts) through the walk [`super::source_sha384`] digests,
//! and writes nothing. Its package manifest and S3 board profile are read as the S3 worker reads
//! them.
//!
//! **Review.** [`review`] sorts every file of it against the reviewed table below, by its path and
//! by its bytes against the reviewed original the app ships ([`super::source_files`]). What is
//! ported is named with what it covers. Every driver, logic and test part that has no Rust
//! counterpart is an explicit gap with its reason. A file the builder changed since the reviewed
//! original withdraws the reviewed port it feeds, named as such. A file nobody reviewed is listed
//! as unreviewed. Board-specific memory, boot and calibration data are listed as kept with the
//! original device.
//!
//! **Port.** [`files`] is the port: the ESP32-C3 starter ([`super::c3::starter`]), the reviewed
//! `src/signing.rs` when every file it ports is the reviewed original, and [`FILE`] with the
//! whole review. It copies no file of the old project, so the old board profile, its boot
//! settings, its partition layout and the device's stored identity and calibration stay with the
//! S3 and the board it was installed on. [`write`] reads the old project again, refuses when the
//! review no longer matches it, and writes the port into a new empty folder outside it.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    Result,
    profile::{BoardProfile, Chip},
};

/// The review a port carries, beside `Cargo.toml`.
pub const FILE: &str = "port.json";
pub const SCHEMA: &str = "ailuros.firmware-port/1";
/// Where the reviewed signing port goes in the Rust project.
pub const SIGNING: &str = "src/signing.rs";
const SIGNING_RS: &str = include_str!("../../firmware/c3/src/signing.rs");
const MAX_REVIEW: usize = 256 * 1024;

/// The reviewed port: the C files it ports, all of which must be the reviewed originals, and what
/// it covers.
const PORTED: (&[&str], &str) = (
    &[
        "components/lince_core/protocol.c",
        "components/lince_core/configuration.c",
        "components/lince_core/test/protocol_test.c",
    ],
    "lince_reading_payload, lince_stream_payload and lince_json_positive_u64 (protocol.c) and \
     lince_decimal_valid (configuration.c), with every check they make, and 4 of the 5 cases of \
     protocol_test.c under their C names. The same bytes are signed; nothing in the port signs.",
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Driver,
    Logic,
    Test,
    Device,
}

/// Every reviewed part of the old project with no Rust counterpart in the port, and why.
const GAPS: [(&str, Kind, &str); 23] = [
    (
        "components/lince_camera/camera.c",
        Kind::Driver,
        "The OV2640 camera through esp32-camera on the S3's camera interface. The ESP32-C3 has \
         no camera interface, and no Rust camera driver is offered.",
    ),
    (
        "components/lince_core/network.c",
        Kind::Driver,
        "Wi-Fi, HTTPS and the websocket client of ESP-IDF. The port is a wired build: no radio \
         stack is in its locked set, and no Rust network driver is offered.",
    ),
    (
        "components/lince_core/identity.c",
        Kind::Driver,
        "The device key: P-256, generated and kept in NVS, signing through Mbed TLS. No reviewed \
         no_std key store or signer is offered, so the port signs nothing.",
    ),
    (
        "components/lince_core/verification.c",
        Kind::Driver,
        "ECDSA verification through Mbed TLS. No reviewed no_std verifier is offered.",
    ),
    (
        "components/lince_core/provisioning.c",
        Kind::Driver,
        "Setup over the USB console of ESP-IDF. No Rust console driver is offered.",
    ),
    (
        "components/lince_core/bootstrap.c",
        Kind::Driver,
        "NVS, the event loop and the network brought up on ESP-IDF. The port's entry point \
         brings up only the wired starter's board.",
    ),
    (
        "components/lince_core/stream.c",
        Kind::Driver,
        "The camera frame stream over the websocket; it needs the camera and network drivers.",
    ),
    (
        "components/lince_workflows/camera.c",
        Kind::Driver,
        "The camera workflow: capture, JPEG and stream proofs over the camera and network \
         drivers.",
    ),
    (
        "main/main.c",
        Kind::Driver,
        "ESP-IDF's app_main. The port's entry point, src/main.rs, is the C3 starter's own and is \
         not a port of it.",
    ),
    (
        "components/lince_core/configuration.c",
        Kind::Logic,
        "The provisioned configuration: its cJSON validation and its NVS storage. Only \
         lince_decimal_valid is ported.",
    ),
    (
        "components/lince_core/outbox.c",
        Kind::Logic,
        "The signed reading outbox kept in NVS, with its journal and retry rules.",
    ),
    (
        "components/lince_core/lifecycle.c",
        Kind::Logic,
        "The device lifecycle and its states.",
    ),
    (
        "components/lince_workflows/scalar.c",
        Kind::Logic,
        "The scalar workflow that signs and sends readings. The port samples the C3 starter's \
         wired sensor (src/control.rs, src/driver.rs) instead; neither is a port of it.",
    ),
    (
        "components/lince_workflows/custom.c",
        Kind::Logic,
        "The custom workflow (scalar-demo).",
    ),
    (
        "components/lince_core/test/protocol_test.c",
        Kind::Test,
        "Its fifth case, the provisioned configuration's trust scope and fields, needs the \
         configuration validation that is not ported.",
    ),
    (
        "components/lince_core/test/outbox_test.c",
        Kind::Test,
        "Every case: the outbox it tests is not ported.",
    ),
    (
        "components/lince_core/test/lifecycle_test.c",
        Kind::Test,
        "Every case: the lifecycle it tests is not ported.",
    ),
    (
        "sdkconfig.defaults",
        Kind::Device,
        "The S3's boot and build settings: console, CPU clock, partition table and flash size.",
    ),
    (
        "sdkconfig",
        Kind::Device,
        "The S3's generated boot and build settings.",
    ),
    (
        "cmake/board.cmake",
        Kind::Device,
        "The S3 board settings applied when the project is configured.",
    ),
    (
        "iroh/partitions.csv",
        Kind::Device,
        "The iroh image's partition layout over the S3's flash.",
    ),
    (
        "iroh/sdkconfig.defaults",
        Kind::Device,
        "The iroh image's boot and build settings for the S3.",
    ),
    (
        "board.json",
        Kind::Device,
        "The S3 board profile. The port carries the ESP32-C3 profile instead.",
    ),
];

/// An old firmware project as [`open`] read it.
#[derive(Clone, Debug)]
pub struct Old {
    /// Every source file, by its path inside the project.
    pub files: BTreeMap<String, Vec<u8>>,
    /// [`super::source_sha384`] of exactly these files.
    pub source_sha384: String,
    pub package: super::Package,
    pub board: BoardProfile,
}

/// What a port carries and what it leaves, as [`review`] found it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub schema: String,
    /// The old project's package name, board and chip, and the digest of its sources.
    pub package: String,
    pub board: String,
    pub chip: String,
    pub source_sha384: String,
    pub ported: Vec<Ported>,
    pub drivers: Vec<Gap>,
    pub logic: Vec<Gap>,
    pub tests: Vec<Gap>,
    pub kept_with_device: Vec<Gap>,
    /// Files no one reviewed: the builder's own additions. Each is a gap to port by hand.
    pub unreviewed: Vec<String>,
    /// Build, licence and header files of the old project, and the ESP-IDF components its
    /// component manager fetched. They stay with it.
    pub left: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ported {
    pub from: Vec<String>,
    pub to: String,
    pub covers: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub from: String,
    pub why: String,
}

/// Reads the old project at `root` and writes nothing: no file, folder or timestamp of it moves.
pub fn open(root: &Path) -> Result<Old> {
    let folder = std::fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !folder.is_dir() {
        return Err("Choose the old firmware project's folder, not a file or a link".into());
    }
    let (files, source_sha384) = super::read_sources(root)?;
    let files: BTreeMap<String, Vec<u8>> = files.into_iter().collect();
    let package: super::Package = files
        .get("lince-firmware.json")
        .ok_or("This folder is not an old firmware project: it has no lince-firmware.json")
        .and_then(|bytes| {
            serde_json::from_slice(bytes).map_err(|_| "Its lince-firmware.json does not read")
        })?;
    package.validate()?;
    let board: BoardProfile = files
        .get("board.json")
        .ok_or("This folder is not an old firmware project: it has no board.json")
        .and_then(|bytes| {
            serde_json::from_slice(bytes).map_err(|_| "Its board.json does not read")
        })?;
    board.validate()?;
    if board.chip()? != Chip::Esp32S3 {
        return Err(format!(
            "This project selects the {}; only an ESP32-S3 project has a reviewed Rust port",
            board.chip
        ));
    }
    Ok(Old {
        files,
        source_sha384,
        package,
        board,
    })
}

/// Sorts every file of `old` into what the port carries, its gaps, what stays with the device and
/// what stays with the old project.
pub fn review(old: &Old) -> Review {
    let originals: BTreeMap<&str, &str> = super::source_files().into_iter().collect();
    let unchanged = |path: &str| {
        originals
            .get(path)
            .zip(old.files.get(path))
            .is_some_and(|(text, bytes)| text.as_bytes() == bytes.as_slice())
    };
    let mut r = Review {
        schema: SCHEMA.into(),
        package: old.package.name.clone(),
        board: old.board.name.clone(),
        chip: old.board.chip.clone(),
        source_sha384: old.source_sha384.clone(),
        ported: Vec::new(),
        drivers: Vec::new(),
        logic: Vec::new(),
        tests: Vec::new(),
        kept_with_device: Vec::new(),
        unreviewed: Vec::new(),
        left: Vec::new(),
    };
    let (from, covers) = PORTED;
    let differ: Vec<&str> = from.iter().copied().filter(|p| !unchanged(*p)).collect();
    if differ.is_empty() {
        r.ported.push(Ported {
            from: from.iter().map(|p| (*p).to_owned()).collect(),
            to: SIGNING.into(),
            covers: covers.into(),
        });
    } else {
        for path in from {
            let why = if differ.contains(path) && old.files.contains_key(*path) {
                format!(
                    "Differs from the reviewed original, so the reviewed port in {SIGNING} is not \
                     offered. Port your change by hand."
                )
            } else if differ.contains(path) {
                format!("Absent, so the reviewed port in {SIGNING} is not offered.")
            } else {
                format!(
                    "Unchanged, but the reviewed port in {SIGNING} is not offered: {} differ \
                     from the reviewed original.",
                    differ.join(", ")
                )
            };
            r.logic.push(Gap {
                from: (*path).to_owned(),
                why,
            });
        }
    }
    let mut claimed: BTreeSet<&str> = from.iter().copied().collect();
    for (path, kind, why) in GAPS {
        claimed.insert(path);
        if !old.files.contains_key(path) {
            continue;
        }
        let why = if path == "board.json" {
            board_line(&old.board, why)
        } else {
            why.to_owned()
        };
        let gap = Gap {
            from: path.to_owned(),
            why,
        };
        match kind {
            Kind::Driver => r.drivers.push(gap),
            Kind::Logic => r.logic.push(gap),
            Kind::Test => r.tests.push(gap),
            Kind::Device => r.kept_with_device.push(gap),
        }
    }
    for (offset, length) in super::protected_storage(Chip::Esp32S3) {
        let (what, why) = match offset {
            0x9000 => (
                "NVS",
                "On the device: its identity key, Wi-Fi credentials and configuration. The port \
                 never reads, copies or writes them; the C3 board keeps its own.",
            ),
            _ => (
                "PHY calibration",
                "On the device: that board's own radio calibration. The port never reads, copies \
                 or writes it.",
            ),
        };
        r.kept_with_device.push(Gap {
            from: format!("{what} at {offset:#x} ({length:#x} bytes)"),
            why: why.into(),
        });
    }
    r.kept_with_device.push(Gap {
        from: "bootloader and partition table".into(),
        why: "The S3's, built from its own settings. The port's image carries the C3's own.".into(),
    });
    let (mut iroh, mut protocol) = (0_usize, 0_usize);
    for path in old.files.keys().map(String::as_str) {
        if claimed.contains(path) {
            continue;
        }
        if path.starts_with("iroh/") {
            iroh += 1;
        } else if path.starts_with("protocol/") {
            protocol += 1;
        } else if originals.contains_key(path)
            || path == "lince-firmware.json"
            || path.starts_with("boards/")
            || path.starts_with("managed_components/")
        {
            r.left.push(path.to_owned());
        } else {
            r.unreviewed.push(path.to_owned());
        }
    }
    if iroh > 0 {
        r.logic.push(Gap {
            from: "iroh/".into(),
            why: format!(
                "{iroh} file(s): the S3's Rust iroh project on ESP-IDF for xtensa-esp32s3-espidf. \
                 It stays its own provider; nothing of it is ported."
            ),
        });
    }
    if protocol > 0 {
        r.logic.push(Gap {
            from: "protocol/".into(),
            why: format!(
                "{protocol} file(s): the bounded frame codec of the iroh transport, on std, bytes \
                 and tokio-util. No no_std port is offered."
            ),
        });
    }
    r
}

/// What `board.json` holds that belongs to the S3 board.
fn board_line(board: &BoardProfile, why: &str) -> String {
    let psram = board
        .psram
        .as_ref()
        .map_or_else(
            || "no PSRAM".to_owned(),
            |p| format!("{:?} PSRAM at {} MHz", p.mode, p.speed_mhz),
        );
    let camera = board
        .camera
        .as_ref()
        .map_or_else(|| "no camera".to_owned(), |c| format!("{} camera pins", c.sensor));
    format!(
        "{}: at least {} MiB of flash, {psram}, {camera}. {why}",
        board.name,
        board.minimum_flash_bytes / (1024 * 1024)
    )
}

/// Every file of the port, by its path inside the new project.
pub fn files(review: &Review) -> Result<Vec<(String, Vec<u8>)>> {
    let (_, mut files) = super::c3::starter(crate::profile::C3_BOARD)?;
    if review.ported.iter().any(|p| p.to == SIGNING) {
        let lib = files
            .iter_mut()
            .find(|(path, _)| path == "src/lib.rs")
            .ok_or("The C3 starter has no src/lib.rs")?;
        let text = String::from_utf8(lib.1.clone()).map_err(|e| e.to_string())?;
        let with = text.replacen("pub mod sample;\n", "pub mod sample;\npub mod signing;\n", 1);
        if with == text {
            return Err("The C3 starter's src/lib.rs does not declare its sample module".into());
        }
        lib.1 = with.into_bytes();
        files.push((SIGNING.into(), SIGNING_RS.as_bytes().to_vec()));
    }
    files.push((
        FILE.into(),
        serde_json::to_vec_pretty(review).map_err(|e| e.to_string())?,
    ));
    Ok(files)
}

/// Writes the port `reviewed` describes into `destination`: a new, empty folder outside the old
/// project at `old_root`. The old project is read again first, and nothing is written when its
/// review now differs. Returns the files written.
pub fn write(old_root: &Path, reviewed: &Review, destination: &Path) -> Result<Vec<String>> {
    if within(destination, old_root)? {
        return Err(
            "Choose a folder outside the old project: a port inside it would change its sources"
                .into(),
        );
    }
    let now = review(&open(old_root)?);
    if now != *reviewed {
        return Err(
            "The old project changed since its port was reviewed. Review the Rust port again; \
             nothing was written"
                .into(),
        );
    }
    let files = files(&now)?;
    let written = files.iter().map(|(path, _)| path.clone()).collect();
    super::c3::write_new(destination, files)?;
    Ok(written)
}

/// Whether `destination`, which may not exist yet, is `root` or inside it.
fn within(destination: &Path, root: &Path) -> Result<bool> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut nearest = destination.to_path_buf();
    while !nearest.as_os_str().is_empty() && std::fs::symlink_metadata(&nearest).is_err() {
        nearest.pop();
    }
    if nearest.as_os_str().is_empty() {
        nearest = std::path::PathBuf::from(".");
    }
    let nearest = nearest.canonicalize().map_err(|e| e.to_string())?;
    Ok(nearest.starts_with(&root))
}

impl Review {
    /// A review as [`FILE`] keeps it.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_REVIEW {
            return Err(format!("{FILE} is larger than {MAX_REVIEW} bytes"));
        }
        let review: Self =
            serde_json::from_slice(bytes).map_err(|e| format!("{FILE} does not read: {e}"))?;
        if review.schema != SCHEMA {
            return Err(format!("{FILE} is not {SCHEMA}"));
        }
        Ok(review)
    }

    /// The review as the builder reads it before anything is written.
    pub fn lines(&self) -> Vec<String> {
        let group = |title: &str, gaps: &[Gap]| {
            let mut lines = vec![format!("{title} ({}):", gaps.len())];
            lines.extend(gaps.iter().map(|g| format!("  {}: {}", g.from, g.why)));
            lines
        };
        let mut lines = vec![format!(
            "Rust port of {} ({}, {}), sources {}. Nothing was written; the old project is \
             unchanged.",
            self.package,
            self.board,
            self.chip,
            &self.source_sha384[..self.source_sha384.len().min(16)]
        )];
        if self.ported.is_empty() {
            lines.push("Ported: nothing reviewed applies; the port is the C3 starter.".into());
        }
        for p in &self.ported {
            lines.push(format!("Ported to {}: {}", p.to, p.covers));
        }
        lines.extend(group("Driver gaps", self.drivers.as_slice()));
        lines.extend(group("Logic gaps", self.logic.as_slice()));
        lines.extend(group("Test gaps", self.tests.as_slice()));
        lines.extend(group("Kept with the original device", self.kept_with_device.as_slice()));
        if !self.unreviewed.is_empty() {
            lines.push(format!(
                "Not reviewed, port by hand ({}): {}",
                self.unreviewed.len(),
                self.unreviewed.join(", ")
            ));
        }
        lines.push(format!(
            "{} build, licence and header file(s) stay with the old project.",
            self.left.len()
        ));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(root: &Path) -> BTreeMap<String, (Vec<u8>, std::time::SystemTime)> {
        let (files, _) = crate::project::read_sources(root).unwrap();
        files
            .into_iter()
            .map(|(path, bytes)| {
                let modified = std::fs::metadata(root.join(&path))
                    .unwrap()
                    .modified()
                    .unwrap();
                (path, (bytes, modified))
            })
            .collect()
    }

    /// The builder's route on their own old project: open it, review the port, write it into a
    /// new folder. The old project is never rewritten; every driver and test with no Rust
    /// counterpart is named; the S3's board data stays behind; a change of the builder's own
    /// withdraws the port it feeds; and a stale review writes nothing.
    #[test]
    fn an_old_project_opens_unchanged_and_its_reviewed_port_names_every_gap() {
        let scratch = tempfile::tempdir().unwrap();
        let old_root = scratch.path().join("camera");
        crate::project::export_for_board(&old_root, "goouuu-esp32s3-cam-v1.5").unwrap();
        std::fs::write(old_root.join("components/notes.c"), b"/* mine */\n").unwrap();
        let before = snapshot(&old_root);

        let old = open(&old_root).unwrap();
        assert_eq!(old.source_sha384, crate::project::source_sha384(&old_root).unwrap());
        let reviewed = review(&old);
        assert_eq!(snapshot(&old_root), before, "opening and reviewing rewrote nothing");

        assert_eq!(reviewed.chip, "esp32s3");
        assert_eq!(reviewed.ported.len(), 1);
        assert_eq!(reviewed.ported[0].to, SIGNING);
        let named = |gaps: &[Gap]| gaps.iter().map(|g| g.from.clone()).collect::<Vec<_>>();
        for driver in [
            "components/lince_camera/camera.c",
            "components/lince_core/network.c",
            "components/lince_core/identity.c",
            "main/main.c",
        ] {
            assert!(named(reviewed.drivers.as_slice()).contains(&driver.to_owned()), "{driver}");
        }
        for test in [
            "components/lince_core/test/protocol_test.c",
            "components/lince_core/test/outbox_test.c",
            "components/lince_core/test/lifecycle_test.c",
        ] {
            assert!(named(reviewed.tests.as_slice()).contains(&test.to_owned()), "{test}");
        }
        assert!(named(reviewed.logic.as_slice()).contains(&"iroh/".to_owned()));
        assert_eq!(reviewed.unreviewed, ["components/notes.c"]);
        let kept = named(reviewed.kept_with_device.as_slice());
        for device in ["board.json", "sdkconfig.defaults", "iroh/partitions.csv"] {
            assert!(kept.contains(&device.to_owned()), "{device}");
        }
        assert!(kept.iter().any(|k| k.starts_with("NVS at 0x9000")));
        assert!(kept.iter().any(|k| k.starts_with("PHY calibration at 0xf000")));
        let at = kept.iter().position(|k| k == "board.json").unwrap();
        let board = &reviewed.kept_with_device[at];
        assert!(board.why.contains("16 MiB") && board.why.contains("ov2640"), "{}", board.why);
        // Every file of the old project is accounted for exactly once or under its folder.
        let accounted = reviewed.left.len()
            + reviewed.unreviewed.len()
            + old
                .files
                .keys()
                .filter(|p| {
                    p.starts_with("iroh/") && !GAPS.iter().any(|(g, _, _)| g == p)
                        || p.starts_with("protocol/")
                        || GAPS.iter().any(|(g, _, _)| g == p)
                        || PORTED.0.contains(&p.as_str())
                })
                .count();
        assert_eq!(accounted, old.files.len());

        // Inside the old project, nothing is written.
        let inside = write(&old_root, &reviewed, &old_root.join("rust")).unwrap_err();
        assert!(inside.contains("outside the old project"), "{inside}");
        assert_eq!(snapshot(&old_root), before);

        let port_root = scratch.path().join("camera-rust");
        let written = write(&old_root, &reviewed, &port_root).unwrap();
        assert_eq!(snapshot(&old_root), before, "writing the port rewrote the old project");
        assert!(written.contains(&SIGNING.to_owned()) && written.contains(&FILE.to_owned()));
        assert_eq!(
            std::fs::read_to_string(port_root.join(SIGNING)).unwrap(),
            SIGNING_RS
        );
        let lib = std::fs::read_to_string(port_root.join("src/lib.rs")).unwrap();
        assert!(lib.contains("pub mod sample;\npub mod signing;\n"), "{lib}");
        assert_eq!(
            Review::read(&std::fs::read(port_root.join(FILE)).unwrap()).unwrap(),
            reviewed
        );
        // The port is the C3's: its own board profile, and no file of the S3 project.
        assert_eq!(crate::project::board(&port_root).unwrap().chip, "esp32c3");
        for kept in ["sdkconfig.defaults", "iroh", "components", "lince-firmware.json"] {
            assert!(!port_root.join(kept).exists(), "{kept}");
        }

        // A change of the builder's own withdraws the reviewed port it feeds, by name, and a
        // review taken before the change writes nothing.
        let protocol = old_root.join("components/lince_core/protocol.c");
        let mut changed = std::fs::read(&protocol).unwrap();
        changed.extend_from_slice(b"/* changed */\n");
        std::fs::write(&protocol, changed).unwrap();
        let stale = write(&old_root, &reviewed, &scratch.path().join("again")).unwrap_err();
        assert!(stale.contains("changed since"), "{stale}");
        assert!(!scratch.path().join("again").exists());
        let now = review(&open(&old_root).unwrap());
        assert!(now.ported.is_empty());
        let withdrawn = now
            .logic
            .iter()
            .find(|g| g.from == "components/lince_core/protocol.c")
            .unwrap();
        assert!(withdrawn.why.contains("Differs from the reviewed original"));
        let bare = scratch.path().join("bare");
        let written = write(&old_root, &now, &bare).unwrap();
        assert!(!written.contains(&SIGNING.to_owned()));
        assert!(!std::fs::read_to_string(bare.join("src/lib.rs"))
            .unwrap()
            .contains("signing"));

        // A C3 project is not an old project.
        let c3 = scratch.path().join("c3");
        crate::project::c3::export(&c3, crate::profile::C3_BOARD).unwrap();
        assert!(open(&c3).is_err());
    }
}
