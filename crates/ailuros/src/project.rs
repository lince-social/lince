// non-lean-yet

use std::{
    collections::VecDeque,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};

use crate::{
    Result,
    profile::{BoardProfile, Chip},
    serial::{Cancellation, Identity},
};

const SDK: &str = "5.5.2";
pub mod c3;
pub mod counter;
pub mod coupled;
pub mod iroh;
pub mod port;
pub mod revision;
/// The portable sample encoding of Ailuros 14, compiled here from the same file the C3 project
/// and the `bench_firmware` program compile, so its `sample_boundaries` test runs on the host.
#[path = "../firmware/c3/src/sample.rs"]
pub mod sample;
/// The signing payloads of the ESP-IDF project ported to Rust ([`port`]), compiled here from the
/// same file a port carries, so its tests, the C project's own cases, run on the host.
#[path = "../firmware/c3/src/signing.rs"]
pub mod signing;

pub use c3::{
    BuildRequest, Locked, Pin, PinBindings, PinRole, TargetDescriptor, adopt_build, bindings,
    bindings_sha384, build_request, controller_source, locked, write_bindings,
};
const NIX_SDK: &str =
    "github:mirrexagon/nixpkgs-esp-dev/5287d6e1ca9e15ebd5113c41b9590c468e1e001b#esp32s3-idf";

pub fn source_files() -> Vec<(&'static str, &'static str)> {
    macro_rules! source {
        ($path:literal) => {
            ($path, include_str!(concat!("../firmware/esp-idf/", $path)))
        };
    }
    let mut files = vec![
        ("LICENSE", include_str!("../../../LICENSE")),
        ("TESTING.txt", include_str!("../TESTING.txt")),
        source!("CREDITS.txt"),
        source!("licenses/esp-idf-Apache-2.0.txt"),
        source!("licenses/mbedtls-LICENSE.txt"),
        source!("licenses/esp32-camera-Apache-2.0.txt"),
        source!("licenses/esp-websocket-client-Apache-2.0.txt"),
        source!("licenses/esp-jpeg-Apache-2.0.txt"),
        source!("licenses/TJpgDec.txt"),
        source!("CMakeLists.txt"),
        source!("cmake/board.cmake"),
        source!(".gitignore"),
        source!("sdkconfig.defaults"),
        source!("dependencies.lock"),
        source!("resources.json"),
        source!("fixtures/decimals.json"),
        source!("main/CMakeLists.txt"),
        source!("main/idf_component.yml"),
        source!("main/main.c"),
        source!("components/lince_core/CMakeLists.txt"),
        source!("components/lince_core/include/lince_core.h"),
        source!("components/lince_core/bootstrap.c"),
        source!("components/lince_core/configuration.c"),
        source!("components/lince_core/identity.c"),
        source!("components/lince_core/verification.c"),
        source!("components/lince_core/network.c"),
        source!("components/lince_core/protocol.c"),
        source!("components/lince_core/outbox.c"),
        source!("components/lince_core/stream.c"),
        source!("components/lince_core/lifecycle.c"),
        source!("components/lince_core/include/lince_stream.h"),
        source!("components/lince_core/include/lince_provision.h"),
        source!("components/lince_core/include/lince_outbox.h"),
        source!("components/lince_core/provisioning.c"),
        source!("components/lince_core/test/CMakeLists.txt"),
        source!("components/lince_core/test/protocol_test.c"),
        source!("components/lince_core/test/outbox_test.c"),
        source!("components/lince_core/test/lifecycle_test.c"),
        source!("components/lince_workflows/CMakeLists.txt"),
        source!("components/lince_camera/CMakeLists.txt"),
        source!("components/lince_camera/Kconfig"),
        source!("components/lince_camera/idf_component.yml"),
        source!("components/lince_camera/include/lince_camera.h"),
        source!("components/lince_camera/camera.c"),
        source!("components/lince_workflows/include/lince_workflows.h"),
        source!("components/lince_workflows/camera.c"),
        source!("components/lince_workflows/scalar.c"),
        source!("components/lince_workflows/custom.c"),
    ];
    files.extend(iroh::source_files());
    files.extend([
        (
            "protocol/Cargo.toml",
            include_str!("../protocol/Cargo.toml"),
        ),
        (
            "protocol/src/lib.rs",
            include_str!("../protocol/src/lib.rs"),
        ),
        (
            "protocol/src/modules.rs",
            include_str!("../protocol/src/modules.rs"),
        ),
        (
            "protocol/.gitignore",
            include_str!("../protocol/.gitignore"),
        ),
        ("protocol/LICENSE", include_str!("../protocol/LICENSE")),
        (
            "protocol/CREDITS.txt",
            include_str!("../protocol/CREDITS.txt"),
        ),
        (
            "protocol/licenses/serde-MIT.txt",
            include_str!("../protocol/licenses/serde-MIT.txt"),
        ),
        (
            "protocol/licenses/bytes-MIT.txt",
            include_str!("../protocol/licenses/bytes-MIT.txt"),
        ),
        (
            "protocol/licenses/tokio-util-MIT.txt",
            include_str!("../protocol/licenses/tokio-util-MIT.txt"),
        ),
    ]);
    files
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub version: u32,
    pub name: String,
    pub chip: String,
    pub idf: String,
    pub workflows: Vec<String>,
    pub license: String,
}

impl Default for Package {
    fn default() -> Self {
        Self {
            version: 1,
            name: "Lince ESP camera and scalar starters".into(),
            chip: "esp32s3".into(),
            idf: SDK.into(),
            workflows: vec![
                "camera".into(),
                "scalar".into(),
                "custom".into(),
                "scalar-demo".into(),
            ],
            license: "MIT".into(),
        }
    }
}

impl Package {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || self.chip != "esp32s3"
            || self.idf != SDK
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.workflows.is_empty()
            || self.workflows.len() > 16
            || self.workflows.iter().any(|name| {
                name.is_empty()
                    || name.len() > 64
                    || !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            })
            || self.license.is_empty()
            || self.license.len() > 128
        {
            return Err("Invalid firmware package or unsupported target/SDK".into());
        }
        Ok(())
    }
}

pub fn export(destination: &Path) -> Result<()> {
    export_for_board(destination, crate::profile::DEFAULT_BOARD)
}

/// Create the editable ESP-IDF C project. It is the ESP32-S3 path; the
/// ESP32-C3 has its own Rust project in [`c3::export`].
pub fn export_for_board(destination: &Path, board_id: &str) -> Result<()> {
    let profile = crate::profile::builtin(board_id)?;
    if profile.chip()? != Chip::Esp32S3 {
        return Err(
            "The ESP-IDF project builds for the ESP32-S3; create a Rust ESP32-C3 project instead"
                .into(),
        );
    }
    if destination.exists()
        && fs::read_dir(destination)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err("Choose an empty folder for the editable firmware project".into());
    }
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    if fs::symlink_metadata(destination)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        return Err("Firmware export folder cannot be a symlink".into());
    }
    for (name, text) in source_files() {
        let text = match name {
            "iroh/Cargo.toml" | "iroh/.cargo/config.toml" | "iroh/resources.json" => {
                std::borrow::Cow::Owned(
                    text.replace("../esp-idf", "..")
                        .replace("../../protocol", "../protocol"),
                )
            }
            _ => std::borrow::Cow::Borrowed(text),
        };
        let path = destination.join(name);
        fs::create_dir_all(path.parent().ok_or("Invalid firmware path")?)
            .map_err(|e| e.to_string())?;
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|e| e.to_string())?;
    }
    for (id, text) in crate::profile::catalog() {
        let directory = destination.join("boards");
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        fs::write(directory.join(format!("{id}.json")), text).map_err(|e| e.to_string())?;
    }
    fs::write(
        destination.join("board.json"),
        serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        destination.join("lince-firmware.json"),
        serde_json::to_vec_pretty(&Package::default()).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn select_board(root: &Path, board_id: &str) -> Result<BoardProfile> {
    let profile = crate::profile::builtin(board_id)?;
    if profile.chip()? != Chip::Esp32S3 {
        return Err(
            "This ESP-IDF project builds for the ESP32-S3; select an S3 profile or open the Rust ESP32-C3 project"
                .into(),
        );
    }
    let package: Package =
        serde_json::from_slice(&regular_bytes(&root.join("lince-firmware.json"), 16384)?)
            .map_err(|_| "Invalid firmware package manifest")?;
    package.validate()?;
    regular_bytes(&root.join("board.json"), 8192)?;
    fs::write(
        root.join("board.json"),
        serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(profile)
}

fn digest(bytes: &[u8]) -> String {
    Sha384::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn regular_bytes(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > limit {
        return Err("Firmware input must be a bounded regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Firmware input grew beyond its budget".into());
    }
    Ok(bytes)
}

fn source_digest(root: &Path) -> Result<String> {
    source_digest_matching(root, |_| true)
}

/// The digest of a project's sources as [`install`] compares it with an artifact's
/// `source_sha384`: every file outside `build/`, `target/` and `vendor/`.
pub fn source_sha384(root: &Path) -> Result<String> {
    source_digest(root)
}

/// Every source file of `root` as [`source_sha384`] digests it, read once, by its path inside
/// the project, with that digest. Nothing is written. A link, a non-file entry and the budgets
/// [`source_sha384`] keeps refuse the folder the same way.
pub fn read_sources(root: &Path) -> Result<(Vec<(String, Vec<u8>)>, String)> {
    let mut hash = Sha384::new();
    let mut total = 0_usize;
    let mut files = Vec::new();
    for path in source_paths(root)? {
        let bytes = regular_bytes(&root.join(&path), 8 * 1024 * 1024)?;
        total = total.saturating_add(bytes.len());
        if total > 32 * 1024 * 1024 {
            return Err("Firmware sources exceed 32 MiB".into());
        }
        let name = path.to_str().ok_or("Firmware source path must be UTF-8")?;
        hash_source(&mut hash, name, &bytes);
        files.push((name.to_owned(), bytes));
    }
    Ok((
        files,
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    ))
}

/// One file's part of a source digest: its path and its bytes, each after its length.
fn hash_source(hash: &mut Sha384, name: &str, bytes: &[u8]) {
    hash.update((name.len() as u64).to_le_bytes());
    hash.update(name.as_bytes());
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn source_digest_matching(root: &Path, include: impl Fn(&Path) -> bool) -> Result<String> {
    let mut hash = Sha384::new();
    let mut total = 0_usize;
    for path in source_paths(root)? {
        if !include(&path) {
            continue;
        }
        let bytes = regular_bytes(&root.join(&path), 8 * 1024 * 1024)?;
        total = total.saturating_add(bytes.len());
        if total > 32 * 1024 * 1024 {
            return Err("Firmware sources exceed 32 MiB".into());
        }
        let name = path.to_str().ok_or("Firmware source path must be UTF-8")?;
        hash_source(&mut hash, name, &bytes);
    }
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The source files of `root`, sorted, by their paths inside it: everything outside the build
/// outputs, the vendored registry and `.git`.
fn source_paths(root: &Path) -> Result<Vec<PathBuf>> {
    fn visit(
        root: &Path,
        directory: &Path,
        files: &mut Vec<PathBuf>,
        depth: usize,
        entries: &mut usize,
    ) -> Result<()> {
        if depth > 32 {
            return Err("Firmware source folders are nested too deeply".into());
        }
        for entry in fs::read_dir(directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let name = entry.file_name();
            // `vendor/` is the Rust project's vendored registry (`c3::VENDOR`): thousands of
            // files the `cargo.vendor` job wrote, every one pinned by its checksum in
            // `Cargo.lock`, which is digested here. Walking it would refuse the project as too
            // many source files.
            if (directory == root && matches!(name.to_str(), Some("build" | "target" | "vendor")))
                || (directory == root.join("iroh")
                    && matches!(name.to_str(), Some("build" | "target" | ".embuild")))
                || (directory == root.join("protocol")
                    && matches!(name.to_str(), Some("target" | "Cargo.lock")))
                || name == ".git"
                || name == "sdkconfig.old"
            {
                continue;
            }
            *entries += 1;
            if files.len() > 4096 || *entries > 8192 {
                return Err("Firmware project has too many source files".into());
            }
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err("Firmware source symlinks are not supported".into());
            }
            if kind.is_dir() {
                visit(root, &path, files, depth + 1, entries)?;
            } else if kind.is_file() {
                files.push(
                    path.strip_prefix(root)
                        .map_err(|e| e.to_string())?
                        .to_path_buf(),
                );
            } else {
                return Err("Firmware project contains a non-file input".into());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(root, root, &mut files, 0, &mut 0)?;
    files.sort();
    Ok(files)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub offset: u32,
    pub path: String,
    pub sha384: String,
}

/// A compiled firmware image set bound to one project and board.
///
/// `idf` names the pinned platform SDK of whichever chip produced the image:
/// ESP-IDF for the ESP32-S3, the pinned board layer for the ESP32-C3.
///
/// `bindings_sha384` and `target` were added for the C3 and are the migration
/// path for artifacts written before them: both default to the empty string,
/// are omitted from the serialized document when empty, and an empty `target`
/// resolves from `chip`. An ESP32-S3 artifact therefore still reads, still
/// serializes byte for byte and keeps the same fingerprint.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub version: u32,
    pub mode: FirmwareMode,
    pub chip: String,
    pub idf: String,
    pub flash_bytes: u32,
    pub source_sha384: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bindings_sha384: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub images: Vec<Image>,
    /// What a Cargo build recorded beside its images. The ESP-IDF and iroh providers leave it
    /// `None`, which is omitted from the document, so their artifacts and fingerprints are
    /// unchanged; a C3 artifact must carry it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Built>,
}

/// The record of one Cargo build (Ailuros 14, "Capture features, compiler version, build inputs,
/// debug ELF ... Link them to the exact project and board revision"). The project itself is
/// linked by [`Artifact::source_sha384`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Built {
    /// The locked inputs: toolchain, target, lockfile digest, profile and enabled features.
    pub locked: Locked,
    /// The compiler as the ELF names itself in `.comment`, such as
    /// `rustc version 1.93.0 (254b59607 2026-01-19)`.
    pub compiler: String,
    pub debug_elf: DebugElf,
    /// The verified board revision the occurrence was bound to. `None` for a bench exercise,
    /// which no installation accepts.
    pub revision: Option<revision::Bound>,
}

/// The linked program with its debug sections, under `build/`, never installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DebugElf {
    pub path: String,
    pub sha384: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FirmwareMode {
    Workflow,
    Tests,
    IrohQualification,
    IrohCamera,
}

impl Artifact {
    pub fn fingerprint(&self) -> Result<String> {
        Ok(digest(
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        ))
    }

    /// The Rust target this image was built for. An artifact written before
    /// the field existed resolves it from `chip`.
    pub fn target(&self) -> Result<&'static str> {
        if self.target.is_empty() {
            return Ok(crate::profile::architecture(Chip::parse(&self.chip)?).target);
        }
        let expected = crate::profile::architecture(Chip::parse(&self.chip)?).target;
        if self.target != expected {
            return Err(format!(
                "Artifact declares target `{}` which does not build for {}",
                self.target, self.chip
            ));
        }
        Ok(expected)
    }

    pub fn verify(&self, root: &Path) -> Result<Vec<Vec<u8>>> {
        let profile = board(root)?;
        let chip = Chip::parse(&self.chip)?;
        self.target()?;
        // The revision record is a project file, so a changed one also changes the source
        // digest below; it is checked first so the refusal names it.
        if let Some(built) = &self.build {
            built.revision_matches(root)?;
        }
        let platform = match chip {
            Chip::Esp32S3 => self.idf == SDK,
            Chip::Esp32C3 => self.idf == c3::BOARD_LAYER,
        };
        if self.chip != profile.chip
            || self.version != 1
            || !platform
            || !chip
                .flash_sizes()
                .contains(&(self.flash_bytes / (1024 * 1024)))
            || !self.flash_bytes.is_multiple_of(1024 * 1024)
            || self.images.len() != 3
            || source_digest(root)? != self.source_sha384
        {
            return Err("Firmware source or target changed; compile the project again".into());
        }
        let build = root
            .join("build")
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let mut ranges = std::collections::BTreeSet::new();
        let mut outputs = Vec::new();
        for image in &self.images {
            let relative = Path::new(&image.path);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                return Err("Invalid artifact path".into());
            }
            let path = build.join(relative);
            if !path
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(&build)
            {
                return Err("Artifact escaped its build folder".into());
            }
            let bytes = regular_bytes(&path, self.flash_bytes.into())?;
            let maximum = image_capacity(chip, image.offset, self.flash_bytes)?;
            if bytes.is_empty()
                || bytes.len() > maximum
                || !ranges.insert(image.offset)
                || digest(&bytes) != image.sha384
            {
                return Err("Firmware image changed or has an invalid flash range".into());
            }
            outputs.push(bytes);
        }
        let table = self
            .images
            .iter()
            .position(|image| image.offset == 0x8000)
            .ok_or("Firmware has no partition table")?;
        let app = self
            .images
            .iter()
            .position(|image| image.offset == 0x10000)
            .ok_or("Firmware has no application")?;
        validate_partitions(&outputs[table], outputs[app].len(), self.flash_bytes)?;
        match (chip, &self.build) {
            (Chip::Esp32C3, None) => {
                return Err("This C3 artifact records no build: its compiler, features, debug ELF and board revision are unknown; compile again".into());
            }
            (Chip::Esp32S3, Some(_)) => {
                return Err("An ESP-IDF artifact carries no Cargo build record".into());
            }
            (Chip::Esp32C3, Some(built)) => {
                built.verify(root, &build)?;
                let pins = c3::bindings(root)?;
                if self.bindings_sha384 != c3::bindings_sha384(&pins)? {
                    return Err("Firmware pin bindings do not match this build.".into());
                }
                if !pins.is_empty() || root.join("src/main.rs").exists() {
                    c3::pins::check(&regular_bytes(&root.join("src/main.rs"), 8 * 1024 * 1024)?, &pins)?;
                }
                let merged = regular_bytes(&build.join(c3::MERGED), self.flash_bytes.into())?;
                c3::verify_map(&merged, &self.images)?;
            }
            (Chip::Esp32S3, None) => {}
        }
        Ok(outputs)
    }
}

impl Built {
    /// The build record still describes the project: the same locked inputs, the debug ELF
    /// unchanged under `build/`, and the same board revision record.
    fn verify(&self, root: &Path, build: &Path) -> Result<()> {
        self.locked.locked_matches(&locked(root)?)?;
        if self.debug_elf.path != c3::DEBUG_ELF
            || digest(&regular_bytes(&build.join(c3::DEBUG_ELF), 64 * 1024 * 1024)?)
                != self.debug_elf.sha384
        {
            return Err("The debug ELF changed after compilation; compile the project again".into());
        }
        self.revision_matches(root)
    }

    /// The project still records the board revision this build was bound to.
    fn revision_matches(&self, root: &Path) -> Result<()> {
        let current = revision::read(root)?
            .map(|record| record.bound())
            .transpose()?;
        if current != self.revision {
            return Err(Stale::BoardRevision {
                expected: label(&current),
                found: label(&self.revision),
            }
            .to_string());
        }
        Ok(())
    }
}

fn label(bound: &Option<revision::Bound>) -> String {
    bound.as_ref().map_or_else(
        || "no board revision".to_owned(),
        |bound| format!("{} ({})", bound.label, bound.sha384),
    )
}

fn validate_partitions(table: &[u8], app_bytes: usize, flash_bytes: u32) -> Result<()> {
    let mut nvs = false;
    let mut app = false;
    let mut phy = false;
    for entry in table.as_chunks::<32>().0 {
        if entry[..2] != 0x50aa_u16.to_le_bytes() {
            break;
        }
        let offset = u32::from_le_bytes(
            entry[4..8]
                .try_into()
                .map_err(|_| "Invalid partition offset")?,
        );
        let size = u32::from_le_bytes(
            entry[8..12]
                .try_into()
                .map_err(|_| "Invalid partition size")?,
        );
        let flags = u32::from_le_bytes(
            entry[28..32]
                .try_into()
                .map_err(|_| "Invalid partition flags")?,
        );
        if flags != 0 {
            return Err("Protected/encrypted partition changes require a separately reviewed installation procedure".into());
        }
        match (entry[2], entry[3]) {
            (1, 2) if offset == 0x9000 && size == 0x6000 && !nvs => nvs = true,
            (1, 1) if offset == 0xf000 && size == 0x1000 && !phy => phy = true,
            (0, 0)
                if offset == 0x10000
                    && size > 0
                    && offset
                        .checked_add(size)
                        .is_some_and(|end| end <= flash_bytes)
                    && app_bytes <= size as usize
                    && !app =>
            {
                app = true
            }
            _ => {
                return Err(
                    "Partition layout would change the retained identity/configuration storage"
                        .into(),
                );
            }
        }
    }
    if !nvs || !app {
        return Err(
            "Firmware must retain its NVS partition and a bounded factory application".into(),
        );
    }
    Ok(())
}

/// The flash offsets an installation may write. Every other offset is
/// refused: the configuration and identity storage between them is retained
/// across installations, so an image can never reach it.
///
/// The two chips share these offsets today. They are listed per chip so a
/// future C3 layout change cannot silently move the S3's.
pub fn installable_offsets(chip: Chip) -> &'static [u32] {
    match chip {
        Chip::Esp32S3 => &[0, 0x8000, 0x10000],
        Chip::Esp32C3 => &[0, 0x8000, 0x10000],
    }
}

/// `(offset, length)` of the storage an installation must never overwrite:
/// the non-volatile settings and identity, and the radio calibration.
pub fn protected_storage(chip: Chip) -> &'static [(u32, u32)] {
    match chip {
        Chip::Esp32S3 => &[(0x9000, 0x6000), (0xf000, 0x1000)],
        Chip::Esp32C3 => &[(0x9000, 0x6000), (0xf000, 0x1000)],
    }
}

/// How many bytes may be written at an installable offset.
fn image_capacity(chip: Chip, offset: u32, flash_bytes: u32) -> Result<usize> {
    if !installable_offsets(chip).contains(&offset) {
        return Err("Artifact would overwrite protected configuration/identity storage".into());
    }
    match offset {
        0 => Ok(0x8000),
        0x8000 => Ok(0x1000),
        0x10000 => Ok((flash_bytes - 0x10000) as usize),
        _ => Err("Artifact would overwrite protected configuration/identity storage".into()),
    }
}

/// Why an image may not be installed. Checked BEFORE any device write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stale {
    PinsChanged { expected: String, found: String },
    SourceChanged { expected: String, found: String },
    WrongTarget { expected: String, found: String },
    WrongChip { expected: String, found: String },
    Fingerprint { expected: String, found: String },
    BoardRevision { expected: String, found: String },
}

impl Stale {
    /// The project input that moved.
    pub fn field(&self) -> &'static str {
        match self {
            Self::PinsChanged { .. } => "pin bindings",
            Self::SourceChanged { .. } => "source",
            Self::WrongTarget { .. } => "target",
            Self::WrongChip { .. } => "chip",
            Self::Fingerprint { .. } => "fingerprint",
            Self::BoardRevision { .. } => "board revision",
        }
    }

    fn pair(&self) -> (&str, &str) {
        match self {
            Self::PinsChanged { expected, found }
            | Self::SourceChanged { expected, found }
            | Self::WrongTarget { expected, found }
            | Self::WrongChip { expected, found }
            | Self::Fingerprint { expected, found }
            | Self::BoardRevision { expected, found } => (expected, found),
        }
    }
}

impl std::fmt::Display for Stale {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (expected, found) = self.pair();
        let lead = match self {
            Self::Fingerprint { .. } => "Firmware selection changed; review the artifact again",
            Self::WrongChip { .. } => "This image was built for another controller",
            Self::WrongTarget { .. } => "This image was built for another target",
            Self::PinsChanged { .. } => {
                "A pin changed after compilation; compile the project again"
            }
            Self::SourceChanged { .. } => {
                "The source changed after compilation; compile the project again"
            }
            Self::BoardRevision { .. } => {
                "The board revision changed after compilation; validate the pins on it and compile again"
            }
        };
        write!(
            out,
            "{lead} · {} expected {expected}, found {found}",
            self.field()
        )
    }
}

/// Whether an artifact may be installed on the selected board.
///
/// Call this before the port, the device probe and every write. The checks run
/// chip first, so an image built for the other controller is refused as a
/// wrong chip rather than as a changed source.
pub fn admits(
    artifact: &Artifact,
    profile: &BoardProfile,
    bindings: &PinBindings,
    source_sha384: &str,
    expected_fingerprint: &str,
) -> std::result::Result<(), Stale> {
    if artifact.chip != profile.chip {
        return Err(Stale::WrongChip {
            expected: profile.chip.clone(),
            found: artifact.chip.clone(),
        });
    }
    let expected_target = match profile.chip() {
        Ok(chip) => crate::profile::architecture(chip).target.to_owned(),
        Err(_) => {
            return Err(Stale::WrongChip {
                expected: crate::profile::DEFAULT_BOARD.to_owned(),
                found: profile.chip.clone(),
            });
        }
    };
    let found_target = match artifact.target() {
        Ok(target) => target.to_owned(),
        Err(_) => artifact.target.clone(),
    };
    if found_target != expected_target {
        return Err(Stale::WrongTarget {
            expected: expected_target,
            found: found_target,
        });
    }
    let expected_pins = bindings_sha384(bindings).unwrap_or_default();
    if artifact.bindings_sha384 != expected_pins {
        return Err(Stale::PinsChanged {
            expected: expected_pins,
            found: artifact.bindings_sha384.clone(),
        });
    }
    if artifact.source_sha384 != source_sha384 {
        return Err(Stale::SourceChanged {
            expected: source_sha384.to_owned(),
            found: artifact.source_sha384.clone(),
        });
    }
    let fingerprint = artifact.fingerprint().unwrap_or_default();
    if fingerprint != expected_fingerprint {
        return Err(Stale::Fingerprint {
            expected: expected_fingerprint.to_owned(),
            found: fingerprint,
        });
    }
    Ok(())
}

/// How a board that will not start is brought back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecoveryMode {
    /// The mask ROM download mode entered by holding a strapping pin.
    RomBootloader { strap: String },
    /// A serial download path with no strapping pin to hold.
    SerialDownload,
    /// No recovery path is described for this board.
    None,
}

/// The documented recovery path for a board.
///
/// `evidence` stays `None` until a trial is recorded: the physical recovery
/// test happens on an identified board with a person holding it and is not
/// automated here. Nothing in this crate enters download mode, resets a board
/// or writes to one while producing this value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recovery {
    pub mode: RecoveryMode,
    pub entry: String,
    pub evidence: Option<String>,
}

pub fn recovery(profile: &BoardProfile) -> Recovery {
    match profile.chip() {
        Ok(Chip::Esp32C3) => Recovery {
            mode: RecoveryMode::RomBootloader {
                strap: "Hold BOOT (GPIO9) low, pulse EN, then release BOOT".into(),
            },
            entry: "USB Serial/JTAG or UART0 download mode in the ESP32-C3 mask ROM. The ROM cannot be erased by an installation, so a bad application image is always recoverable over the cable.".into(),
            evidence: None,
        },
        Ok(Chip::Esp32S3) => Recovery {
            mode: RecoveryMode::RomBootloader {
                strap: "Hold BOOT (GPIO0) low, pulse EN, then release BOOT".into(),
            },
            entry: "USB-OTG, USB Serial/JTAG or UART0 download mode in the ESP32-S3 mask ROM. The retained NVS and PHY partitions survive, so board calibration and identity are not lost.".into(),
            evidence: None,
        },
        Err(_) => Recovery {
            mode: RecoveryMode::None,
            entry: "No recovery path is recorded for this controller. Do not install until one is.".into(),
            evidence: None,
        },
    }
}

// The five results a firmware project displays live in `crate::firmware` ([`crate::firmware::Stage`],
// [`crate::firmware::Results`]): one model, kept with the sources each result ran over.

/// Permission to write an image to one device.
///
/// The fields are private and there is no public constructor other than
/// [`authorize`], so an installation cannot be started from a port name alone.
/// The value carries no key material: only the public key the device reported,
/// the hardware address confirmed on it and the artifact fingerprint reviewed
/// for it.
#[derive(Clone, Debug)]
pub struct InstallAuthorization {
    device: Option<String>,
    chip: String,
    mac: String,
    fingerprint: String,
}

/// The authorized device adapter's grant: the device reported an identity and
/// it is the one expected.
pub fn authorize(device: &Identity, expected_public_key: &str) -> Result<InstallAuthorization> {
    let chip = Chip::parse(&device.chip)?;
    if device.protocol != 1
        || device.public_key.len() != 66
        || !matches!(device.public_key.get(..2), Some("02" | "03"))
        || !device
            .public_key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("This device does not report a compatible Lince firmware identity".into());
    }
    if expected_public_key.len() != device.public_key.len()
        || expected_public_key
            .bytes()
            .zip(device.public_key.bytes())
            .fold(0_u8, |differs, (a, b)| differs | (a ^ b))
            != 0
    {
        return Err("The device reports a different identity than the one admitted; installation is refused".into());
    }
    Ok(InstallAuthorization {
        device: Some(device.public_key.clone()),
        chip: chip.id().to_owned(),
        mac: String::new(),
        fingerprint: String::new(),
    })
}

impl InstallAuthorization {
    /// The grant for a device that has not enrolled an identity yet: the
    /// hardware address confirmed on the board is the only grant available.
    /// This is the compatibility path the deprecated [`flash`] wrapper uses.
    pub(crate) fn confirmed_hardware(
        chip: Chip,
        expected_mac: &str,
        expected_fingerprint: &str,
    ) -> Result<Self> {
        Self {
            device: None,
            chip: chip.id().to_owned(),
            mac: String::new(),
            fingerprint: String::new(),
        }
        .confirm(expected_mac, expected_fingerprint)
    }

    /// Bind the grant to the confirmed hardware address and the reviewed
    /// artifact. Installation requires both, so a grant cannot be reused for
    /// another board or another image.
    pub fn confirm(mut self, expected_mac: &str, expected_fingerprint: &str) -> Result<Self> {
        let mac = expected_mac.to_lowercase();
        if mac.len() != 17
            || !mac
                .split(':')
                .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Confirm the device hardware address before installing".into());
        }
        if expected_fingerprint.len() != 96
            || !expected_fingerprint
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("Review the artifact fingerprint before installing".into());
        }
        self.mac = mac;
        self.fingerprint = expected_fingerprint.to_owned();
        Ok(self)
    }

    /// The enrolled device identity, when the device reported one.
    pub fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }
    pub fn chip(&self) -> &str {
        &self.chip
    }
    pub fn mac(&self) -> &str {
        &self.mac
    }
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub enum Toolchain {
    #[default]
    Nix,
    Environment,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChipProbe {
    pub chip: String,
    pub mac: String,
    pub flash_bytes: u32,
}

/// [`parse_probe_for`] with the chip the tests use, so a case that is about the parsing and not
/// about the chip does not restate it. The product never takes a default chip: every caller comes
/// through [`probe`], which is given the selected one.
#[cfg(test)]
fn parse_probe(output: &str) -> Result<ChipProbe> {
    parse_probe_for(output, Chip::Esp32S3)
}

fn parse_probe_for(output: &str, chip: Chip) -> Result<ChipProbe> {
    let label = match chip {
        Chip::Esp32S3 => "Chip is ESP32-S3",
        Chip::Esp32C3 => "Chip is ESP32-C3",
    };
    if !output.lines().any(|line| line.trim().starts_with(label)) {
        return Err(format!(
            "The selected port did not identify an {}",
            match chip {
                Chip::Esp32S3 => "ESP32-S3",
                Chip::Esp32C3 => "ESP32-C3",
            }
        ));
    }
    let mac = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("MAC:"))
        .ok_or("Chip did not report its hardware identity")?
        .trim()
        .to_lowercase();
    if mac.len() != 17
        || !mac
            .split(':')
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("Invalid chip hardware identity".into());
    }
    let size = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("Detected flash size:"))
        .ok_or("Chip did not report its flash capacity")?
        .trim();
    let flash_bytes = if let Some(mb) = size.strip_suffix("MB") {
        mb.parse::<u32>()
            .ok()
            .and_then(|n| n.checked_mul(1024 * 1024))
    } else if let Some(kb) = size.strip_suffix("KB") {
        kb.parse::<u32>().ok().and_then(|n| n.checked_mul(1024))
    } else {
        None
    }
    .ok_or("Invalid flash capacity")?;
    Ok(ChipProbe {
        chip: chip.id().into(),
        mac,
        flash_bytes,
    })
}

fn probe_unlocked(
    port: &str,
    chip: Chip,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<ChipProbe> {
    if port.is_empty() || port.starts_with('-') || port.contains('\0') {
        return Err("Select a serial port".into());
    }
    let mut command = toolchain.command("python");
    command.args([
        "-m",
        "esptool",
        "--chip",
        chip.id(),
        "--port",
        port,
        "flash_id",
    ]);
    parse_probe_for(&run(command, cancellation)?, chip)
}

pub fn probe(port: &str, toolchain: Toolchain, cancellation: &Cancellation) -> Result<ChipProbe> {
    probe_chip(port, Chip::Esp32S3, toolchain, cancellation)
}

/// Identify the controller on a port. Reading an identity is not a write: a
/// probe never changes the flash.
pub fn probe_chip(
    port: &str,
    chip: Chip,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<ChipProbe> {
    let _lease = crate::serial::lease(port)?;
    probe_unlocked(port, chip, toolchain, cancellation)
}

impl Toolchain {
    fn command(self, tool: &str) -> Command {
        match self {
            Self::Nix => {
                let mut command = Command::new("nix");
                command
                    .env_remove("LD_LIBRARY_PATH")
                    .env_remove("LD_PRELOAD");
                command.args(["develop", NIX_SDK, "--command", tool]);
                command
            }
            Self::Environment => Command::new(tool),
        }
    }
}

fn tail(mut input: impl Read) -> String {
    let mut bytes = VecDeque::with_capacity(65536);
    let mut buffer = [0; 4096];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => {
                for byte in &buffer[..length] {
                    if bytes.len() == 65536 {
                        bytes.pop_front();
                    }
                    bytes.push_back(*byte);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&bytes.into_iter().collect::<Vec<_>>()).into_owned()
}

fn stop_descendants(id: u32) {
    #[cfg(unix)]
    if let Some(pid) = rustix::process::Pid::from_raw(id as i32) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    {
        let _ = id;
    }
}

fn run(mut command: Command, cancellation: &Cancellation) -> Result<String> {
    cancellation.check()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot start firmware tool: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Firmware tool output unavailable")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Firmware tool diagnostics unavailable")?;
    let output = std::thread::spawn(move || tail(stdout));
    let errors = std::thread::spawn(move || tail(stderr));
    let status = loop {
        if cancellation.check().is_err() {
            stop_descendants(child.id());
            let _ = child.kill();
            let _ = child.wait();
            let _ = output.join();
            let _ = errors.join();
            return Err(
                "Firmware operation cancelled; installation may require cable recovery".into(),
            );
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                stop_descendants(child.id());
                let _ = child.kill();
                let _ = child.wait();
                let _ = output.join();
                let _ = errors.join();
                return Err(format!("Firmware tool status unavailable: {error}"));
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    stop_descendants(child.id());
    let stdout = output.join().map_err(|_| "Firmware output worker failed")?;
    let stderr = errors
        .join()
        .map_err(|_| "Firmware diagnostic worker failed")?;
    if !status.success() {
        return Err(format!(
            "Firmware tool failed ({status}):\n{stderr}\n{stdout}"
        ));
    }
    Ok(stdout)
}

pub fn compile(root: &Path, toolchain: Toolchain, cancellation: &Cancellation) -> Result<Artifact> {
    compile_mode(root, toolchain, cancellation, FirmwareMode::Workflow)
}

pub fn compile_tests(
    root: &Path,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<Artifact> {
    compile_mode(root, toolchain, cancellation, FirmwareMode::Tests)
}

fn compile_mode(
    root: &Path,
    toolchain: Toolchain,
    cancellation: &Cancellation,
    mode: FirmwareMode,
) -> Result<Artifact> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    // The ESP-IDF worker is the S3's. Another chip is refused here, by name, before the package
    // manifest is read and before any tool starts: a C3 project never silently reaches it.
    let selected = board(&root)?;
    if selected.chip()? != Chip::Esp32S3 {
        return Err(format!(
            "The ESP-IDF worker builds the ESP32-S3 only; this project selects the {}. Build it through its own Cargo jobs",
            selected.chip
        ));
    }
    let package: Package =
        serde_json::from_slice(&regular_bytes(&root.join("lince-firmware.json"), 16384)?)
            .map_err(|_| "Invalid firmware package manifest")?;
    package.validate()?;
    selected.validate()?;
    source_digest(&root)?;
    let mut version = toolchain.command("idf.py");
    version.arg("--version").current_dir(&root);
    if !run(version, cancellation)?
        .trim()
        .ends_with(&format!("v{SDK}"))
    {
        return Err("Firmware requires the pinned ESP-IDF 5.5.2 toolchain".into());
    }
    let mut configure = toolchain.command("idf.py");
    configure
        .args(["-B", "build", "-DIDF_TARGET=esp32s3"])
        .arg(if mode == FirmwareMode::Tests {
            "-DLINCE_RUN_TESTS=ON"
        } else {
            "-DLINCE_RUN_TESTS=OFF"
        })
        .arg(if mode == FirmwareMode::Tests {
            "-DLINCE_COMPILE_TESTS=ON"
        } else {
            "-DLINCE_COMPILE_TESTS=OFF"
        })
        .arg("reconfigure")
        .current_dir(&root);
    run(configure, cancellation)?;
    let before = source_digest(&root)?;
    let mut command = toolchain.command("idf.py");
    command
        .args(["-B", "build", "-DIDF_TARGET=esp32s3", "build"])
        .current_dir(&root);
    run(command, cancellation)?;
    if before != source_digest(&root)? {
        return Err("Firmware sources changed during compilation; compile again".into());
    }
    let build = root.join("build");
    let arguments: serde_json::Value =
        serde_json::from_slice(&regular_bytes(&build.join("flasher_args.json"), 65536)?)
            .map_err(|_| "Invalid SDK flash manifest")?;
    let files = arguments["flash_files"]
        .as_object()
        .ok_or("SDK did not produce flash images")?;
    let flash_bytes = match arguments["flash_settings"]["flash_size"].as_str() {
        Some("4MB") => 4 * 1024 * 1024,
        Some("8MB") => 8 * 1024 * 1024,
        Some("16MB") => 16 * 1024 * 1024,
        Some("32MB") => 32 * 1024 * 1024,
        _ => return Err("SDK must declare an explicit supported flash capacity".into()),
    };
    let mut images = Vec::new();
    for (offset, path) in files {
        let offset = u32::from_str_radix(offset.trim_start_matches("0x"), 16)
            .map_err(|_| "Invalid flash offset")?;
        let path = path
            .as_str()
            .ok_or("Invalid firmware image path")?
            .to_string();
        let canonical = build
            .join(&path)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        if !canonical.starts_with(build.canonicalize().map_err(|e| e.to_string())?) {
            return Err("SDK image escaped build folder".into());
        }
        images.push(Image {
            offset,
            path,
            sha384: digest(&regular_bytes(&canonical, flash_bytes.into())?),
        });
    }
    finish_artifact(&root, mode, flash_bytes, images, &before)
}

fn finish_artifact(
    root: &Path,
    mode: FirmwareMode,
    flash_bytes: u32,
    images: Vec<Image>,
    source_sha384: &str,
) -> Result<Artifact> {
    // The ESP-IDF and iroh providers leave `bindings_sha384` and `target`
    // empty, which serializes to exactly the document they wrote before those
    // fields existed, so S3 fingerprints are unchanged.
    let artifact = Artifact {
        version: 1,
        mode,
        chip: board(root)?.chip,
        idf: SDK.into(),
        flash_bytes,
        source_sha384: source_sha384.into(),
        bindings_sha384: String::new(),
        target: String::new(),
        images,
        build: None,
    };
    artifact.verify(root)?;
    fs::write(
        root.join("build/lince-artifact.json"),
        serde_json::to_vec_pretty(&artifact).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(artifact)
}

pub fn artifact(root: &Path) -> Result<Artifact> {
    serde_json::from_slice(&regular_bytes(
        &root.join("build/lince-artifact.json"),
        65536,
    )?)
    .map_err(|_| "Invalid firmware artifact manifest".into())
}

pub fn board(root: &Path) -> Result<BoardProfile> {
    let profile: BoardProfile =
        serde_json::from_slice(&regular_bytes(&root.join("board.json"), 8192)?)
            .map_err(|_| "Invalid board profile")?;
    profile.validate()?;
    Ok(profile)
}

/// What an installation needs from the connected controller. [`install`] drives it through
/// esptool on a serial port; a test drives a fake one, so every decision [`install_on`] makes
/// runs without a board.
pub trait Device {
    /// Identify the controller: its chip, hardware address and flash capacity. Never writes.
    fn identify(&mut self, chip: Chip) -> Result<ChipProbe>;
    /// Write each image at its offset.
    fn write(&mut self, chip: Chip, images: &[(u32, &[u8])]) -> Result<()>;
    /// Read `length` bytes of flash from `offset`.
    fn read(&mut self, chip: Chip, offset: u32, length: usize) -> Result<Vec<u8>>;
    /// Reset into the installed program and return what the controller printed while starting.
    fn restart(&mut self, cancellation: &Cancellation) -> Result<String>;
}

/// A verified installation, and the only value that means success: the images were written,
/// read back unchanged from the same device, and — on the C3 — seen starting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Installation {
    pub chip: String,
    pub mac: String,
    pub fingerprint: String,
    /// Each image's offset and the digest of what the device held there after the write.
    pub images: Vec<(u32, String)>,
    /// The boot line that shows the boot loader started the application. `None` on the S3,
    /// whose ESP-IDF boot loader logs warnings only, so its start is not observable here.
    pub started: Option<String>,
}

/// Install an image on the device the adapter authorized, through esptool on `port`.
///
/// Every refusal that can be decided from the project is decided before the port is opened
/// ([`install_on`]). Success is returned only for a verified [`Installation`].
pub fn install(
    root: &Path,
    artifact: &Artifact,
    authorization: &InstallAuthorization,
    port: &str,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<()> {
    install_verified(root, artifact, authorization, port, toolchain, cancellation).map(|_| ())
}

/// [`install`], answering the verified [`Installation`] itself: the only value a caller may
/// record as success, because it exists only once the images were read back unchanged and, on
/// the C3, the application was seen starting.
pub fn install_verified(
    root: &Path,
    artifact: &Artifact,
    authorization: &InstallAuthorization,
    port: &str,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<Installation> {
    install_on(root, artifact, authorization, cancellation, || {
        if port.is_empty() || port.starts_with('-') || port.contains('\0') {
            return Err("Select a serial port".into());
        }
        Ok(Esptool {
            port,
            toolchain,
            cancellation,
            _lease: crate::serial::lease(port)?,
            staging: tempfile::tempdir().map_err(|e| e.to_string())?,
        })
    })
}

/// The installation decisions, over any [`Device`]. `connect` is called only after every check
/// the project alone can decide has passed, so a refused image never reaches a port.
///
/// 1. The artifact must match the project: chip, target, pins, source, reviewed fingerprint, the
///    board revision it was bound to ([`Stale`]), and its images on disk ([`Artifact::verify`]).
///    A C3 image must have been bound to a verified board revision.
/// 2. Immediately before the write the device is identified and the image is verified again: a
///    swapped device, another chip, too little flash or an image changed meanwhile is refused.
/// 3. After the write every image is read back and compared with its recorded digest, and the
///    device is identified again, so a write that did not land or a device swapped mid-way is
///    never recorded.
/// 4. On the C3 the device is restarted and must boot from flash once, load the application at
///    `0x10000` and report no error or crash while starting.
pub fn install_on<D: Device>(
    root: &Path,
    artifact: &Artifact,
    authorization: &InstallAuthorization,
    cancellation: &Cancellation,
    connect: impl FnOnce() -> Result<D>,
) -> Result<Installation> {
    let profile = board(root)?;
    let chip = profile.chip()?;
    if let Some(built) = &artifact.build {
        built.revision_matches(root)?;
    }
    let pins = bindings(root)?;
    admits(
        artifact,
        &profile,
        &pins,
        &source_digest(root)?,
        authorization.fingerprint(),
    )
    .map_err(|stale| stale.to_string())?;
    if chip == Chip::Esp32C3
        && artifact
            .build
            .as_ref()
            .and_then(|built| built.revision.as_ref())
            .is_none()
    {
        return Err(format!(
            "A physical write needs the verified board revision the image was built for: record \
             {}, bind every pin to it and compile again",
            revision::REVISION
        ));
    }
    if authorization.chip() != chip.id() {
        return Err(format!(
            "The authorized device is an {}; the selected board is an {}",
            authorization.chip(),
            chip.id()
        ));
    }
    if authorization.mac().is_empty() || authorization.fingerprint().is_empty() {
        return Err(
            "Installation requires a confirmed hardware address and a reviewed artifact".into(),
        );
    }
    let images = artifact.verify(root)?;
    cancellation.check()?;
    let mut device = connect()?;
    let detected = device.identify(chip)?;
    validate_hardware(
        &detected,
        &profile,
        authorization.mac(),
        artifact.flash_bytes,
    )?;
    if artifact.verify(root)? != images {
        return Err("The image changed while the device was checked; nothing was written".into());
    }
    cancellation.check()?;
    let plan: Vec<(u32, &[u8])> = artifact
        .images
        .iter()
        .zip(&images)
        .map(|(image, bytes)| (image.offset, bytes.as_slice()))
        .collect();
    // An interrupted write records nothing and says how to recover: the ROM's download mode,
    // then the same installation from the start, every check above run again.
    if let Err(why) = device.write(chip, &plan) {
        return Err(format!(
            "The write was interrupted: {why}. Nothing was recorded, and the device may hold part \
             of the image. Recover it over the cable ({}) and install again; every check runs \
             again from the start",
            recovery(&profile).entry
        ));
    }
    let mut held = Vec::new();
    for (image, bytes) in artifact.images.iter().zip(&images) {
        let found = digest(&device.read(chip, image.offset, bytes.len())?);
        if found != image.sha384 {
            return Err(format!(
                "After the write the device holds another image at {:#x}; the installation is \
                 not recorded. Recover it over the cable and install again",
                image.offset
            ));
        }
        held.push((image.offset, found));
    }
    let after = device.identify(chip)?;
    if after.mac != detected.mac || after.chip != detected.chip {
        return Err(
            "Another device answered after the write; the installation is not recorded".into(),
        );
    }
    let started = match chip {
        Chip::Esp32C3 => Some(started(&device.restart(cancellation)?)?),
        Chip::Esp32S3 => None,
    };
    Ok(Installation {
        chip: chip.id().to_owned(),
        mac: detected.mac,
        fingerprint: authorization.fingerprint().to_owned(),
        images: held,
        started,
    })
}

/// The boot line that shows the installed application started, read from what the controller
/// printed after its reset: the boot ROM booted from flash exactly once, the boot loader loaded
/// the application at `0x10000`, and nothing reported an error or a crash.
fn started(log: &str) -> Result<String> {
    let lines: Vec<String> = log.lines().map(plain).collect();
    let resets = lines.iter().filter(|line| line.contains("rst:")).count();
    if !lines
        .iter()
        .any(|line| line.contains("rst:") && line.contains("SPI_FAST_FLASH_BOOT"))
    {
        return Err("The device did not boot from flash after the installation".into());
    }
    if resets > 1 {
        return Err("The device restarted again while starting the installed image".into());
    }
    if let Some(line) = lines.iter().find(|line| {
        line.contains("Guru Meditation")
            || line.contains("abort() was called")
            || line.contains("panicked at")
            || line.trim_start().starts_with("E (")
    }) {
        return Err(format!(
            "The installed image failed while starting: {}",
            line.trim()
        ));
    }
    lines
        .iter()
        .find(|line| line.contains("Loaded app from partition at offset 0x10000"))
        .map(|line| line.trim().to_owned())
        .ok_or_else(|| "The boot loader did not start the application at 0x10000".into())
}

/// A console line without its colour escapes.
fn plain(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(next) = chars.next() {
        if next == '\u{1b}' {
            for code in chars.by_ref() {
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            text.push(next);
        }
    }
    text
}

/// The esptool-backed [`Device`], holding the port's lease for the whole installation.
struct Esptool<'a> {
    port: &'a str,
    toolchain: Toolchain,
    cancellation: &'a Cancellation,
    _lease: crate::serial::PortLease,
    staging: tempfile::TempDir,
}

impl Esptool<'_> {
    fn esptool(&self, chip: Chip) -> Command {
        let mut command = self.toolchain.command("python");
        command.args([
            "-m",
            "esptool",
            "--chip",
            chip.id(),
            "--port",
            self.port,
            "--baud",
            "460800",
        ]);
        command
    }
}

impl Device for Esptool<'_> {
    fn identify(&mut self, chip: Chip) -> Result<ChipProbe> {
        probe_unlocked(self.port, chip, self.toolchain, self.cancellation)
    }

    fn write(&mut self, chip: Chip, images: &[(u32, &[u8])]) -> Result<()> {
        let mut command = self.esptool(chip);
        command.arg("write_flash");
        for (index, (offset, bytes)) in images.iter().enumerate() {
            let path = self.staging.path().join(format!("image-{index}.bin"));
            fs::write(&path, bytes).map_err(|e| e.to_string())?;
            command.arg(format!("0x{offset:x}")).arg(path);
        }
        run(command, self.cancellation).map(|_| ())
    }

    fn read(&mut self, chip: Chip, offset: u32, length: usize) -> Result<Vec<u8>> {
        let path = self.staging.path().join(format!("read-{offset:x}.bin"));
        let mut command = self.esptool(chip);
        command
            .arg("read_flash")
            .arg(format!("0x{offset:x}"))
            .arg(format!("0x{length:x}"))
            .arg(&path);
        run(command, self.cancellation)?;
        regular_bytes(&path, length as u64)
    }

    /// Pulse the reset line the way esptool's hard reset does (RTS drives EN low while DTR keeps
    /// the boot strap released) and read the console for three seconds.
    fn restart(&mut self, cancellation: &Cancellation) -> Result<String> {
        let mut port = serialport::new(self.port, 115_200)
            .dtr_on_open(false)
            .timeout(Duration::from_millis(100))
            .open()
            .map_err(|error| format!("Cannot open the serial device to watch it start: {error}"))?;
        port.write_data_terminal_ready(false)
            .and_then(|()| port.write_request_to_send(true))
            .map_err(|error| format!("Cannot reset the device: {error}"))?;
        std::thread::sleep(Duration::from_millis(100));
        port.write_request_to_send(false)
            .map_err(|error| format!("Cannot release the reset line: {error}"))?;
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut log = Vec::new();
        let mut buffer = [0; 1024];
        while std::time::Instant::now() < deadline && log.len() < 65536 {
            cancellation.check()?;
            match port.read(&mut buffer) {
                Ok(length) => log.extend_from_slice(&buffer[..length]),
                Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {}
                Err(error) => return Err(format!("Cannot read the device console: {error}")),
            }
        }
        Ok(String::from_utf8_lossy(&log).into_owned())
    }
}

/// Deprecated: the pre-enrollment compatibility path, kept so the existing
/// ESP32-S3 callers keep working unchanged. It builds an
/// [`InstallAuthorization`] from the hardware address already confirmed on the
/// board and the artifact fingerprint already reviewed, then calls
/// [`install`]. New callers should authorize the device through
/// [`authorize`] and call [`install`] directly.
pub fn flash(
    root: &Path,
    artifact: &Artifact,
    expected_fingerprint: &str,
    port: &str,
    expected_mac: &str,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<()> {
    flash_verified(
        root,
        artifact,
        expected_fingerprint,
        port,
        expected_mac,
        toolchain,
        cancellation,
    )
    .map(|_| ())
}

/// [`flash`], answering the verified [`Installation`]: what Karma records, and nothing less.
pub fn flash_verified(
    root: &Path,
    artifact: &Artifact,
    expected_fingerprint: &str,
    port: &str,
    expected_mac: &str,
    toolchain: Toolchain,
    cancellation: &Cancellation,
) -> Result<Installation> {
    let authorization = InstallAuthorization::confirmed_hardware(
        board(root)?.chip()?,
        expected_mac,
        expected_fingerprint,
    )?;
    install_verified(
        root,
        artifact,
        &authorization,
        port,
        toolchain,
        cancellation,
    )
}

fn validate_hardware(
    chip: &ChipProbe,
    profile: &BoardProfile,
    expected_mac: &str,
    artifact_flash_bytes: u32,
) -> Result<()> {
    if chip.mac != expected_mac
        || chip.chip != profile.chip
        || chip.flash_bytes < profile.minimum_flash_bytes
        || chip.flash_bytes < artifact_flash_bytes
    {
        return Err("Selected hardware differs from the confirmed MAC, chip, board minimum or firmware flash capacity".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn completed_tools_cannot_leave_descendants_holding_output_pipes_open() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & printf ready"]);
        let start = std::time::Instant::now();
        assert_eq!(run(command, &Cancellation::default()).unwrap(), "ready");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    fn partition_table() -> Vec<u8> {
        let mut table = Vec::new();
        for (kind, subtype, offset, size) in [
            (1, 2, 0x9000_u32, 0x6000_u32),
            (1, 1, 0xf000, 0x1000),
            (0, 0, 0x10000, 0x177000),
        ] {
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

    #[test]
    fn hardware_probe_binds_target_mac_and_capacity_before_any_installation() {
        let chip = parse_probe("Chip is ESP32-S3 (QFN56) (revision v0.2)\nMAC: 12:34:56:78:9A:BC\nDetected flash size: 16MB\n").unwrap();
        assert_eq!(chip.mac, "12:34:56:78:9a:bc");
        assert_eq!(chip.flash_bytes, 16 * 1024 * 1024);
        assert!(
            parse_probe("Chip is ESP32\nMAC: 12:34:56:78:9a:bc\nDetected flash size: 16MB")
                .is_err()
        );
        assert!(
            parse_probe("Chip is ESP32-S3\nMAC: malformed\nDetected flash size: 16MB").is_err()
        );
        let mut table = partition_table();
        validate_partitions(&table, 1024, 4 * 1024 * 1024).unwrap();
        table[4..8].copy_from_slice(&0x80000_u32.to_le_bytes());
        assert!(validate_partitions(&table, 1024, 4 * 1024 * 1024).is_err());
    }

    #[test]
    fn tool_output_is_bounded_and_cancelled_jobs_never_spawn() {
        let output = tail(std::io::Cursor::new(vec![b'x'; 100_000]));
        assert_eq!(output.len(), 65536);
        let cancellation = Cancellation::default();
        cancellation.cancel();
        let error = run(Command::new("this-program-must-never-start"), &cancellation).unwrap_err();
        assert_eq!(error, "Operation cancelled");
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_terminates_an_active_tool_and_its_children() {
        let directory = tempfile::tempdir().unwrap();
        let ready = directory.path().join("ready");
        let cancellation = Cancellation::default();
        let token = cancellation.clone();
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & touch \"$1\"; wait", "ailuros-test"]);
        command.arg(&ready);
        let worker = std::thread::spawn(move || run(command, &token));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ready.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let started = ready.exists();
        cancellation.cancel();
        let error = worker.join().unwrap().unwrap_err();
        assert!(started, "tool did not reach its active state");
        assert!(error.contains("cancelled"));
        assert!(std::time::Instant::now() < deadline);
    }

    #[test]
    fn export_is_editable_and_never_overwrites_existing_work() {
        let folder = tempfile::tempdir().unwrap();
        export(folder.path()).unwrap();
        let package: Package =
            serde_json::from_slice(&fs::read(folder.path().join("lince-firmware.json")).unwrap())
                .unwrap();
        package.validate().unwrap();
        let before = source_digest(folder.path()).unwrap();
        fs::write(folder.path().join("main/main.c"), "custom workflow").unwrap();
        assert_ne!(before, source_digest(folder.path()).unwrap());
        assert!(export(folder.path()).is_err());
        assert_eq!(
            fs::read_to_string(folder.path().join("main/main.c")).unwrap(),
            "custom workflow"
        );
    }

    #[test]
    fn exports_and_profile_switches_preserve_custom_source_and_have_no_private_state() {
        // The ESP-IDF project is the ESP32-S3 path; the C3 catalog entry has
        // its own Rust project and is refused here on purpose.
        let s3: Vec<&str> = crate::profile::catalog()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|&id| {
                crate::profile::builtin(id).unwrap().chip() == Ok(crate::profile::Chip::Esp32S3)
            })
            .collect();
        assert_eq!(s3.len(), 2);
        assert!(export_for_board(tempfile::tempdir().unwrap().path(), "esp32c3").is_err());
        for id in s3 {
            let folder = tempfile::tempdir().unwrap();
            export_for_board(folder.path(), id).unwrap();
            let selected = board(folder.path()).unwrap();
            assert_eq!(selected.name, crate::profile::builtin(id).unwrap().name);
            assert!(folder.path().join("cmake/board.cmake").is_file());
            assert!(folder.path().join("boards/esp32s3.json").is_file());
            for absent in [
                "sdkconfig",
                "build",
                "managed_components",
                "keys",
                "tls",
                "enrollment.json",
            ] {
                assert!(!folder.path().join(absent).exists());
            }
            let custom = folder.path().join("components/lince_workflows/custom.c");
            fs::write(&custom, "owner's workflow").unwrap();
            let before = source_digest(folder.path()).unwrap();
            let other = if id == crate::profile::DEFAULT_BOARD {
                "goouuu-esp32s3-cam-v1.5"
            } else {
                crate::profile::DEFAULT_BOARD
            };
            select_board(folder.path(), other).unwrap();
            assert_ne!(source_digest(folder.path()).unwrap(), before);
            assert_eq!(fs::read_to_string(custom).unwrap(), "owner's workflow");
        }
        let folder = tempfile::tempdir().unwrap();
        assert!(export_for_board(folder.path(), "../unknown").is_err());
        assert!(folder.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn board_minimum_capacity_is_checked_independently_of_the_safe_image_layout() {
        let mut chip = ChipProbe {
            chip: "esp32s3".into(),
            mac: "12:34:56:78:9a:bc".into(),
            flash_bytes: 4 * 1024 * 1024,
        };
        let generic = crate::profile::builtin(crate::profile::DEFAULT_BOARD).unwrap();
        validate_hardware(&chip, &generic, &chip.mac, 4 * 1024 * 1024).unwrap();
        assert!(validate_hardware(&chip, &generic, &chip.mac, 16 * 1024 * 1024).is_err());
        let camera = crate::profile::builtin("goouuu-esp32s3-cam-v1.5").unwrap();
        assert!(validate_hardware(&chip, &camera, &chip.mac, 4 * 1024 * 1024).is_err());
        chip.flash_bytes = 16 * 1024 * 1024;
        validate_hardware(&chip, &camera, &chip.mac, 16 * 1024 * 1024).unwrap();
        assert!(validate_hardware(&chip, &camera, "another-device", 16 * 1024 * 1024).is_err());
        chip.chip = "esp32".into();
        assert!(validate_hardware(&chip, &camera, &chip.mac, 16 * 1024 * 1024).is_err());
    }

    #[test]
    fn larger_applications_preserve_nvs_and_must_fit_the_declared_flash() {
        let mut table = partition_table();
        table[72..76].copy_from_slice(&0x7f0000_u32.to_le_bytes());
        validate_partitions(&table, 5 * 1024 * 1024, 8 * 1024 * 1024).unwrap();
        assert!(validate_partitions(&table, 5 * 1024 * 1024, 4 * 1024 * 1024).is_err());
        assert!(validate_partitions(&table, 8 * 1024 * 1024, 8 * 1024 * 1024).is_err());
        table[72..76].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(validate_partitions(&table, 1024, 16 * 1024 * 1024).is_err());
        table[72..76].copy_from_slice(&0xff0000_u32.to_le_bytes());
        validate_partitions(&table, 5 * 1024 * 1024, 16 * 1024 * 1024).unwrap();
        table[8..12].copy_from_slice(&0x7000_u32.to_le_bytes());
        assert!(validate_partitions(&table, 1024, 16 * 1024 * 1024).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn selecting_a_profile_refuses_symlinks_without_touching_their_target() {
        let folder = tempfile::tempdir().unwrap();
        export(folder.path()).unwrap();
        let original = folder.path().join("original-board.json");
        fs::rename(folder.path().join("board.json"), &original).unwrap();
        let before = fs::read(&original).unwrap();
        std::os::unix::fs::symlink(&original, folder.path().join("board.json")).unwrap();
        assert!(select_board(folder.path(), "goouuu-esp32s3-cam-v1.5").is_err());
        assert_eq!(fs::read(original).unwrap(), before);
    }

    #[test]
    fn artifact_verification_rejects_changes_and_configuration_writes() {
        let folder = tempfile::tempdir().unwrap();
        export(folder.path()).unwrap();
        let build = folder.path().join("build");
        fs::create_dir(&build).unwrap();
        let mut images = Vec::new();
        for (index, offset) in [0, 0x8000, 0x10000].into_iter().enumerate() {
            let name = format!("image-{index}.bin");
            let bytes = if offset == 0x8000 {
                partition_table()
            } else {
                vec![index as u8; 64]
            };
            fs::write(build.join(&name), &bytes).unwrap();
            images.push(Image {
                offset,
                path: name,
                sha384: digest(&bytes),
            });
        }
        let mut artifact = Artifact {
            version: 1,
            mode: FirmwareMode::Workflow,
            chip: "esp32s3".into(),
            idf: SDK.into(),
            flash_bytes: 4 * 1024 * 1024,
            source_sha384: source_digest(folder.path()).unwrap(),
            bindings_sha384: String::new(),
            target: String::new(),
            images,
            build: None,
        };
        assert_eq!(artifact.verify(folder.path()).unwrap().len(), 3);
        let document = serde_json::to_string(&artifact).unwrap();
        assert!(!document.contains("bindings_sha384") && !document.contains("\"target\""));
        assert_eq!(artifact.target().unwrap(), "xtensa-esp32s3-espidf");
        let original_fingerprint = artifact.fingerprint().unwrap();
        artifact.flash_bytes = 16 * 1024 * 1024;
        assert_ne!(artifact.fingerprint().unwrap(), original_fingerprint);
        artifact.flash_bytes = 0;
        assert!(artifact.verify(folder.path()).is_err());
        artifact.flash_bytes = 4 * 1024 * 1024;
        artifact.mode = FirmwareMode::Tests;
        assert_ne!(artifact.fingerprint().unwrap(), original_fingerprint);
        artifact.mode = FirmwareMode::Workflow;
        artifact.images[0].offset = 0x9000;
        assert!(artifact.verify(folder.path()).is_err());
        artifact.images[0].offset = 0;
        artifact.images[0].path = "../outside.bin".into();
        assert!(artifact.verify(folder.path()).is_err());
        artifact.images[0].path = "image-0.bin".into();
        fs::write(build.join("image-0.bin"), [9; 64]).unwrap();
        assert!(artifact.verify(folder.path()).is_err());
        fs::write(build.join("image-0.bin"), [0; 64]).unwrap();
        select_board(folder.path(), "goouuu-esp32s3-cam-v1.5").unwrap();
        assert!(artifact.verify(folder.path()).is_err());
    }
}
