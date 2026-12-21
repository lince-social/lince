// non-lean-yet

//! The ESP32-C3 RISC-V project: a `no_std` Cargo project under `firmware/`.
//!
//! Nothing in this module runs a compiler, a linker, a build script, an image
//! tool or a device tool. It reads and writes project files and **describes**
//! the three jobs that turn the sources into a flashable image, each of which
//! `lince-worker` runs as its own explicit isolated job:
//!
//! 1. `cargo.vendor` fetches the locked dependency graph once, into `vendor/`
//!    beside the project. It is the only job granted a network.
//! 2. `cargo.build` compiles offline against that directory and leaves an ELF.
//! 3. `espflash.save-image` turns that ELF into [`MERGED`]: **one** image
//!    holding the whole flash map, because `--merge` writes espflash's own
//!    bundled second stage boot loader and partition table into it beside the
//!    application. That is the step that closes the hole — the boot loader and
//!    the partition table are not derived from the ELF and nothing else in
//!    this chain can produce them.
//!
//! [`steps`] is that chain in order; [`build_request`] carries the build and
//! the image step together. Installation happens only through the authorized
//! device adapter in the parent module — a produced image is not evidence
//! that anything was installed.
//!
//! [`adopt_build`] takes the merged image apart again at the three offsets an
//! installation writes ([`INSTALLED`]), which is reading the flash map rather
//! than converting anything, and is what keeps the retained configuration and
//! identity storage at `0x9000` out of every write.
//!
//! The target, toolchain and board restrictions here are local to this
//! provider. The ESP-IDF C project and the iroh camera provider keep theirs.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde::{Deserialize, Serialize};

pub mod chain;
pub mod emulation;
pub mod host;
pub mod pins;

use crate::{
    Result,
    profile::{BoardProfile, Chip, architecture},
};

use super::{
    Artifact, Built, DebugElf, FirmwareMode, Image, digest, regular_bytes, source_digest,
};

/// The descriptor that identifies a build target, from 14.
pub const TARGET_SCHEMA: &str = "ailuros.firmware-target/1";
/// The versioned pin-binding document saved under `firmware/<name>/`.
pub const PIN_BINDINGS_SCHEMA: &str = "lince.pin-bindings/1";
/// The dependency and tool inventory saved with the project.
pub const DEPENDENCIES_SCHEMA: &str = "ailuros.dependencies/1";
/// The purchased development board from 14.
pub const BOARD: &str = "esp32-c3-devkitm-1";
/// The pinned Rust toolchain. Stable Rust carries the C3 target; no vendor
/// fork is required for the RISC-V path.
pub const RUST_TOOLCHAIN: &str = "1.93.0";
/// Refuses `program`, selected for the C3 job `id`, when it belongs to the S3's ESP Rust toolchain
/// (Ailuros 14, existing projects: "Verify that a C3 request cannot silently use it"). That
/// toolchain is the S3's own worker: the Xtensa compiler fork `espup` installs as
/// [`super::iroh::RUST_TOOLCHAIN`] (or as `esp`, its default name), on which the S3's known
/// codegen regression is run. Its `cargo` reports a 1.93 version too, so a stated version cannot
/// tell them apart; its toolchain folder does: its name, and the Xtensa targets under
/// `lib/rustlib`, which no upstream toolchain carries. Nothing is executed. Both the path as
/// selected and its resolved form are checked, so a link to it is refused too.
pub fn own_toolchain(id: &str, program: &Path) -> Result<()> {
    let mut seen = vec![program.to_path_buf()];
    if let Ok(real) = program.canonicalize() {
        seen.push(real);
    }
    for path in seen {
        let Some(toolchain) = path.parent().and_then(Path::parent) else {
            continue;
        };
        let named = toolchain
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == super::iroh::RUST_TOOLCHAIN || name == "esp");
        let xtensa = fs::read_dir(toolchain.join("lib/rustlib"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| entry.file_name().to_str().is_some_and(|n| n.starts_with("xtensa-")));
        if named || xtensa {
            return Err(format!(
                "The program selected for {id} ({}) belongs to the S3's ESP Rust toolchain, the \
                 S3's own worker. A C3 job never uses it: select the C3 project's own toolchain \
                 ({RUST_TOOLCHAIN}) for {id} in Tools",
                path.display()
            ));
        }
    }
    Ok(())
}

/// All three C3 job paths use the same compiler release, even if the generic
/// worker knows how to use other Cargo releases for unrelated projects.
fn pinned_program(id: &str, provider: &lince_worker::tool::profile::Provider) -> Result<()> {
    own_toolchain(id, &provider.path)?;
    if id.starts_with("cargo.") && provider.version.as_deref() != Some(RUST_TOOLCHAIN) {
        let reported = provider.version.as_deref().unwrap_or("unknown");
        return Err(format!(
            "{id} reports version {reported}, which is not reviewed for this C3 project. \
             Select the C3 toolchain {RUST_TOOLCHAIN} for {id} in Tools."
        ));
    }
    Ok(())
}

/// The pinned bare-metal board layer. It stands in the artifact's `idf` field
/// the way ESP-IDF does for the S3, so one field names the platform SDK of
/// whichever chip produced the image.
pub const BOARD_LAYER: &str = "esp-hal-1.0.0";
/// The Cargo profile the locked build uses.
pub const PROFILE: &str = "release";
/// The vendored registry directory, beside the project. A confined build has no network and
/// `--offline` is fixed, so every locked dependency must already be here; the `cargo.vendor`
/// capability ([`Step::Vendor`]) fills it once as its own isolated job, and `.cargo/config.toml`
/// replaces `crates-io` with it.
pub const VENDOR: &str = "vendor";
/// The files a confined build is given, by their project-relative path, before `src/**` and the
/// pin bindings are added. Nothing else travels: no `LICENSE`, no dependency inventory, no
/// `target.json`, no `board.json`.
pub const TREE: [(&str, u64); 4] = [
    ("Cargo.toml", 65536),
    ("Cargo.lock", 4 * 1024 * 1024),
    ("rust-toolchain.toml", 8192),
    (".cargo/config.toml", 16384),
];
/// The one image the chain produces: the **whole flash map**, from offset `0`, written by
/// `espflash save-image --merge` ([`Step::Image`]).
///
/// It is one file because the boot loader and the partition table have no other producer. They
/// are not derived from the ELF a build leaves, and `esptool elf2image` — the alternative route,
/// [`ALTERNATE_IMAGE_CAPABILITY`] — converts the ELF and nothing else, so it can only finish a
/// project where something already supplies those two (an ESP-IDF build does, which is what the
/// iroh provider adopts). espflash carries a reviewed copy of each, per chip, inside its own
/// binary, and `--merge` writes all three together. Nothing here reimplements a boot loader.
pub const MERGED: &str = "firmware.bin";

/// The second stage boot loader, installed at offset `0`: the first slice of [`MERGED`].
pub const BOOTLOADER: &str = "bootloader.bin";
/// The partition table, installed at offset `0x8000`: the second slice of [`MERGED`].
pub const PARTITION_TABLE: &str = "partition-table.bin";
/// The application image, installed at offset `0x10000`: the third slice of [`MERGED`], and the
/// one part of it that is what the ELF became.
pub const APPLICATION: &str = "head.bin";
/// The linked program the build left, with its debug sections, kept beside the images under this
/// name and recorded in the artifact by digest. It is never installed; it is what a debugger
/// reads against the running application.
pub const DEBUG_ELF: &str = "head.elf";

/// Where each installable image sits in the flash map, which is also where it sits in [`MERGED`].
/// These are `crate::project::installable_offsets` for the C3, named here because the slicing in
/// [`adopt_build`] reads the merged image at exactly them.
pub const BOOTLOADER_OFFSET: u32 = 0;
pub const PARTITION_TABLE_OFFSET: u32 = 0x8000;
pub const APPLICATION_OFFSET: u32 = 0x10000;
/// How much of the flash map the partition table may fill. The same bound `image_capacity` in the
/// parent module gives it, and where the retained configuration and identity storage begins
/// (`PARTITION_TABLE_OFFSET + PARTITION_TABLE_BYTES` is `0x9000`).
pub const PARTITION_TABLE_BYTES: u32 = 0x1000;

/// The file names `adopt_build` accepts back from the isolated job: **one**, the merged image, at
/// offset `0`.
///
/// It was three, and three was wrong for this chain: two of them had no producer in it. The image
/// step ran `esptool elf2image`, which writes the application image and only that, so a build that
/// completed still left `adopt_build` demanding a `bootloader.bin` and a `partition-table.bin`
/// that nothing had written — the chain could not finish. One merged image has one producer, and
/// the three installable images come out of it by [`INSTALLED`] rather than being asked for.
pub const OUTPUTS: [(&str, u32); 1] = [(MERGED, BOOTLOADER_OFFSET)];

/// The three images an installation writes, in installation order, taken out of [`MERGED`] by
/// [`adopt_build`] and recorded in the artifact.
///
/// Taking the map apart instead of installing the merged file whole is not cosmetic. A merged
/// image spans `0x9000`–`0x10000` as well, and that is the retained configuration and identity
/// storage (`crate::project::protected_storage`): writing the merged file at offset `0` would
/// erase it. Slicing at these three offsets drops that span, so an installation reaches only the
/// offsets `crate::project::installable_offsets` admits, exactly as before.
pub const INSTALLED: [(&str, u32); 3] = [
    (BOOTLOADER, BOOTLOADER_OFFSET),
    (PARTITION_TABLE, PARTITION_TABLE_OFFSET),
    (APPLICATION, APPLICATION_OFFSET),
];

/// The byte flash is erased to, and therefore the byte `espflash save-image --merge` pads the gaps
/// between segments with. A slice's trailing run of it is padding, not content, and
/// [`adopt_build`] trims it so each recorded image is the bytes the tool actually wrote.
pub const ERASED: u8 = 0xff;

/// The first byte of an ESP image: the boot ROM's own magic. A merged image begins with the boot
/// loader, so it begins with this byte, and [`adopt_build`] refuses one that does not.
pub const IMAGE_MAGIC: u8 = 0xE9;

/// The reviewed worker capabilities the three steps of a C3 image run as, by the identifier
/// `lince-worker`'s registry gives them. They are strings here because this crate describes the
/// job and never dispatches it: nothing in `crates/ailuros` links the worker, and nothing here
/// spawns a process.
pub const VENDOR_CAPABILITY: &str = "cargo.vendor";
pub const BUILD_CAPABILITY: &str = "cargo.build";
/// The image step this project names: `espflash save-image --chip <chip> --merge --skip-padding
/// --flash-freq 80mhz`.
/// It is preferred over [`ALTERNATE_IMAGE_CAPABILITY`] for one reason — it supplies the boot
/// loader and the partition table, and nothing else in this chain does.
pub const IMAGE_CAPABILITY: &str = "espflash.save-image";
/// The other registered image route, kept and not used here: `esptool elf2image` converts the ELF
/// into an application image and leaves the boot loader and the partition table to be supplied
/// from somewhere else. That is right for an ESP-IDF build, which writes all three itself
/// (`crates/ailuros/src/project/iroh.rs`), and not enough for a bare-metal Cargo project.
pub const ALTERNATE_IMAGE_CAPABILITY: &str = "esptool.elf2image";

/// The flash read mode and clock frequency written into the image header for the purchased
/// ESP32-C3-DevKitM-1.
///
/// `dio` and `80m` are the conservative pair, and they are what this board is qualified with: the
/// module's in-package flash is wired for it, the ROM loader reads a `dio` header on every C3
/// module whatever the die carries, and a quad mode (`qio`) depends on which flash part a given
/// batch was built with. The S3 camera board's own ESP-IDF configuration already fixes the same
/// pair (`CONFIG_ESPTOOLPY_FLASHMODE="dio"`, `CONFIG_ESPTOOLPY_FLASHFREQ="80m"`), so one answer
/// covers both boards and neither is a caller's choice.
///
/// **Both image routes write exactly this pair, and neither is a caller's choice.** `esptool
/// elf2image` ([`ALTERNATE_IMAGE_CAPABILITY`]) writes them into the header as `--flash_mode` and
/// `--flash_freq`, taking these very words, each matched against that adapter's own closed set
/// first. The preferred `espflash save-image` route reaches the same header from the other
/// direction: espflash's own default mode is already `dio`, so that one is left unspoken, and its
/// default clock is 40 MHz, so the clock **is** spelled — `--flash-freq 80mhz`, which is this
/// constant in espflash's own `clap` spelling. The two spellings differ (`80m` here for esptool's
/// closed set, `80mhz` there for clap's) because the two programs accept different words for the
/// one frequency; the frequency is the same, and it is the one this board is qualified with.
///
/// The spelling is tied to this constant by comment and by test rather than by type, because
/// nothing links the two crates in either direction: see `crates/worker/src/tool/espflash.rs` for
/// the adapter's argv and `crates/worker/tests/ailuros_tools.rs` for the assertion that it is
/// the only flash-configuration flag that travels.
pub const FLASH_MODE: &str = "dio";
pub const FLASH_FREQ: &str = "80m";

/// `firmware/head/target.json`. A verified board binding and installation map
/// are separate requirements recorded in `board.json` and `pins.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetDescriptor {
    pub schema: String,
    pub board: String,
    pub chip: String,
    pub target: String,
    pub manifest: String,
    pub transport: String,
}

impl Default for TargetDescriptor {
    fn default() -> Self {
        Self {
            schema: TARGET_SCHEMA.into(),
            board: BOARD.into(),
            chip: Chip::Esp32C3.id().into(),
            target: architecture(Chip::Esp32C3).target.into(),
            manifest: "Cargo.toml".into(),
            transport: "wired".into(),
        }
    }
}

impl TargetDescriptor {
    pub fn validate(&self) -> Result<()> {
        let chip = Chip::parse(&self.chip)?;
        if self.schema != TARGET_SCHEMA {
            return Err(format!(
                "Firmware target document must declare `{TARGET_SCHEMA}`"
            ));
        }
        if self.target != architecture(chip).target {
            return Err(format!(
                "Target `{}` does not build for {}; expected {}",
                self.target,
                chip.id(),
                architecture(chip).target
            ));
        }
        if self.manifest != "Cargo.toml" {
            return Err(
                "Firmware target `manifest` must name Cargo.toml in the project root".into(),
            );
        }
        if self.board.is_empty()
            || self.board.len() > 64
            || !self
                .board
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err("Firmware target `board` must name the purchased board".into());
        }
        // Prefer wired operation for the first head. A radio build pulls in the
        // vendor stack and needs its own dependency review before adoption.
        if !["wired", "radio"].contains(&self.transport.as_str()) {
            return Err("Firmware target `transport` must be `wired` or `radio`".into());
        }
        Ok(())
    }
}

/// Read `target.json` from a Rust firmware project root.
pub fn descriptor(root: &Path) -> Result<TargetDescriptor> {
    TargetDescriptor::read(&regular_bytes(&root.join("target.json"), 16384)?)
}

impl TargetDescriptor {
    /// Reads and validates the bytes of a `target.json`, wherever they are kept: a project folder
    /// on disk or a member of an `.ailuros` session.
    pub fn read(bytes: &[u8]) -> Result<TargetDescriptor> {
        if bytes.len() > 16384 {
            return Err("Firmware target document exceeds 16 KiB".into());
        }
        let document: TargetDescriptor =
            serde_json::from_slice(bytes).map_err(|_| "Invalid firmware target document")?;
        document.validate()?;
        Ok(document)
    }

    /// The document's bytes, pretty-printed with a final newline.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

/// How a mapped signal reaches the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PinRole {
    Input,
    Output,
    OpenDrain,
    Analog,
    Clock,
    Reset,
}

/// One mapped pin. `net` references an actual net from 10 for a wired build
/// and stays absent while the binding is still a bench exercise.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub gpio: u8,
    pub net: Option<String>,
    pub role: PinRole,
}

/// The pin map edited in the Inspector, by signal name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinBindings {
    pub by_signal: BTreeMap<String, Pin>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinDocument {
    schema: String,
    by_signal: BTreeMap<String, Pin>,
}

/// GPIOs this board cannot offer: the in-package flash lines on the C3 and the
/// flash/PSRAM and USB lines on the S3.
fn reserved(chip: Chip) -> &'static [(u8, u8, &'static str)] {
    match chip {
        Chip::Esp32C3 => &[
            (11, 17, "in-package SPI flash"),
            (18, 19, "USB Serial/JTAG"),
            (20, 21, "UART0 console"),
        ],
        Chip::Esp32S3 => &[
            (19, 20, "USB-OTG"),
            (22, 25, "not bonded out"),
            (26, 37, "SPI flash and PSRAM"),
            (43, 44, "UART0 console"),
        ],
    }
}

pub(super) fn highest_gpio(chip: Chip) -> u8 {
    match chip {
        Chip::Esp32C3 => 21,
        Chip::Esp32S3 => 48,
    }
}

impl PinBindings {
    pub fn is_empty(&self) -> bool {
        self.by_signal.is_empty()
    }

    /// Explain conflicts before compiling: an out-of-range pin, a reserved
    /// pin, a duplicate pin or an unusable net is named with its signal.
    pub fn validate(&self, chip: Chip) -> Result<()> {
        if self.by_signal.len() > 64 {
            return Err("A pin map carries at most 64 signals".into());
        }
        let mut used: BTreeMap<u8, &str> = BTreeMap::new();
        for (signal, pin) in &self.by_signal {
            if signal.is_empty()
                || signal.len() > 64
                || !signal
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            {
                return Err(format!("Invalid signal name `{signal}` in the pin map"));
            }
            if pin.gpio > highest_gpio(chip) {
                return Err(format!(
                    "Signal `{signal}` uses GPIO{} which {} does not have",
                    pin.gpio,
                    chip.id()
                ));
            }
            if let Some((_, _, reason)) = reserved(chip)
                .iter()
                .find(|(low, high, _)| (*low..=*high).contains(&pin.gpio))
            {
                return Err(format!(
                    "Signal `{signal}` uses GPIO{} which {} reserves for the {reason}",
                    pin.gpio,
                    chip.id()
                ));
            }
            if pin.role == PinRole::Analog && chip == Chip::Esp32C3 && pin.gpio > 4 {
                return Err(format!(
                    "Signal `{signal}` reads an analog value on GPIO{}; the ESP32-C3 converts GPIO0–GPIO4 only",
                    pin.gpio
                ));
            }
            if let Some(other) = used.insert(pin.gpio, signal) {
                return Err(format!(
                    "Signals `{other}` and `{signal}` both claim GPIO{}",
                    pin.gpio
                ));
            }
            if let Some(net) = &pin.net
                && (net.is_empty() || net.len() > 128 || net.chars().any(char::is_control))
            {
                return Err(format!("Signal `{signal}` references an unusable net name"));
            }
        }
        Ok(())
    }

    /// Reads and validates the bytes of a `pins.json` for `chip`, wherever they are kept.
    pub fn read(bytes: &[u8], chip: Chip) -> Result<PinBindings> {
        if bytes.len() > 65536 {
            return Err("Pin binding document exceeds 64 KiB".into());
        }
        let document: PinDocument =
            serde_json::from_slice(bytes).map_err(|_| "Invalid pin binding document")?;
        if document.schema != PIN_BINDINGS_SCHEMA {
            return Err(format!(
                "Pin binding document must declare `{PIN_BINDINGS_SCHEMA}`"
            ));
        }
        let bindings = PinBindings {
            by_signal: document.by_signal,
        };
        bindings.validate(chip)?;
        Ok(bindings)
    }

    /// The document's bytes for `chip`. Validation happens first, so an unusable map is never
    /// written.
    pub fn bytes(&self, chip: Chip) -> Result<Vec<u8>> {
        self.validate(chip)?;
        let document = PinDocument {
            schema: PIN_BINDINGS_SCHEMA.into(),
            by_signal: self.by_signal.clone(),
        };
        serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())
    }

    /// Whether this map can drive a wired build over `nets`, the actual nets of the project's
    /// sheet (10): every signal must name one of them. Each signal without a net, and each net
    /// the sheet does not have, is named.
    pub fn wired(&self, nets: &BTreeSet<String>) -> Result<()> {
        if self.by_signal.is_empty() {
            return Err("A wired build needs at least one mapped pin".into());
        }
        let mut problems = Vec::new();
        for (signal, pin) in &self.by_signal {
            match &pin.net {
                None => problems.push(format!("`{signal}` (GPIO{}) names no net", pin.gpio)),
                Some(net) if !nets.contains(net) => problems.push(format!(
                    "`{signal}` (GPIO{}) names `{net}`, which the sheet does not have",
                    pin.gpio
                )),
                Some(_) => {}
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "A wired build needs every pin on an actual net: {}",
                problems.join("; ")
            ))
        }
    }

    /// The nets referenced from 10, for the wired-build cross-check.
    pub fn nets(&self) -> BTreeSet<&str> {
        self.by_signal
            .values()
            .filter_map(|pin| pin.net.as_deref())
            .collect()
    }
}

/// The digest an artifact records so a pin change after compilation rejects
/// the stale image. An empty map digests to the empty string, which is what an
/// ESP-IDF project without a pin map carries, so S3 artifacts stay unchanged.
pub fn bindings_sha384(bindings: &PinBindings) -> Result<String> {
    if bindings.is_empty() {
        return Ok(String::new());
    }
    let document = PinDocument {
        schema: PIN_BINDINGS_SCHEMA.into(),
        by_signal: bindings.by_signal.clone(),
    };
    Ok(digest(
        &serde_json::to_vec(&document).map_err(|e| e.to_string())?,
    ))
}

/// Read `pins.json`. A project without one has no bindings, not an error.
pub fn bindings(root: &Path) -> Result<PinBindings> {
    let path = root.join("pins.json");
    if !path.exists() {
        return Ok(PinBindings::default());
    }
    PinBindings::read(&regular_bytes(&path, 65536)?, super::board(root)?.chip()?)
}

/// Save `pins.json`. Validation happens first so an unusable map never lands.
pub fn write_bindings(root: &Path, bindings: &PinBindings) -> Result<()> {
    let bytes = bindings.bytes(super::board(root)?.chip()?)?;
    fs::write(root.join("pins.json"), bytes).map_err(|e| e.to_string())
}

/// The locked Cargo inputs the project carries: the pinned toolchain, the
/// target, the dependency lock, the build profile and the enabled features.
/// Two of these compared field by field tell a builder what moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Locked {
    pub toolchain: String,
    pub target: String,
    pub lockfile_sha384: String,
    pub profile: String,
    pub features: Vec<String>,
}

impl Locked {
    /// Name the first field that differs, so a changed build input is
    /// reported as itself rather than as a failed compilation.
    pub fn locked_matches(&self, other: &Locked) -> Result<()> {
        for (field, mine, theirs) in [
            ("toolchain", &self.toolchain, &other.toolchain),
            ("target", &self.target, &other.target),
            (
                "lockfile_sha384",
                &self.lockfile_sha384,
                &other.lockfile_sha384,
            ),
            ("profile", &self.profile, &other.profile),
        ] {
            if mine != theirs {
                return Err(format!(
                    "Locked build input `{field}` differs: expected {mine}, found {theirs}"
                ));
            }
        }
        if self.features != other.features {
            return Err(format!(
                "Locked build input `features` differs: expected [{}], found [{}]",
                self.features.join(", "),
                other.features.join(", ")
            ));
        }
        Ok(())
    }
}

fn metadata_table(manifest: &toml::Value) -> Option<&toml::value::Table> {
    manifest
        .get("package")?
        .get("metadata")?
        .get("lince-firmware")?
        .as_table()
}

/// Read the locked Cargo inputs from a Rust firmware project.
pub fn locked(root: &Path) -> Result<Locked> {
    let descriptor = descriptor(root)?;
    let manifest: toml::Value = toml::from_str(
        std::str::from_utf8(&regular_bytes(&root.join(&descriptor.manifest), 65536)?)
            .map_err(|_| "Firmware manifest must be UTF-8")?,
    )
    .map_err(|_| "Invalid firmware Cargo manifest")?;
    let settings = metadata_table(&manifest)
        .ok_or("Firmware manifest must declare [package.metadata.lince-firmware]")?;
    let profile = settings
        .get("profile")
        .and_then(toml::Value::as_str)
        .ok_or("Firmware manifest must declare the locked build profile")?;
    if profile != PROFILE {
        return Err(format!(
            "Firmware builds with the `{PROFILE}` profile; the manifest declares `{profile}`"
        ));
    }
    let mut features = Vec::new();
    for value in settings
        .get("features")
        .and_then(toml::Value::as_array)
        .ok_or("Firmware manifest must declare the enabled features, even when empty")?
    {
        let name = value
            .as_str()
            .ok_or("Firmware feature names must be strings")?;
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err(format!("Invalid firmware feature name `{name}`"));
        }
        features.push(name.to_owned());
    }
    features.sort();
    features.dedup();
    let toolchain: toml::Value = toml::from_str(
        std::str::from_utf8(&regular_bytes(&root.join("rust-toolchain.toml"), 8192)?)
            .map_err(|_| "Firmware toolchain file must be UTF-8")?,
    )
    .map_err(|_| "Invalid firmware toolchain file")?;
    let channel = toolchain
        .get("toolchain")
        .and_then(|value| value.get("channel"))
        .and_then(toml::Value::as_str)
        .ok_or("Firmware toolchain file must pin a channel")?;
    if channel != RUST_TOOLCHAIN {
        return Err(format!(
            "Firmware pins Rust {RUST_TOOLCHAIN}; the project selects {channel}"
        ));
    }
    let configured: toml::Value = toml::from_str(
        std::str::from_utf8(&regular_bytes(&root.join(".cargo/config.toml"), 16384)?)
            .map_err(|_| "Firmware Cargo configuration must be UTF-8")?,
    )
    .map_err(|_| "Invalid firmware Cargo configuration")?;
    if configured
        .get("build")
        .and_then(|value| value.get("target"))
        .and_then(toml::Value::as_str)
        != Some(descriptor.target.as_str())
    {
        return Err(
            "Firmware .cargo/config.toml must build for the target named in target.json".into(),
        );
    }
    Ok(Locked {
        toolchain: channel.to_owned(),
        target: descriptor.target,
        lockfile_sha384: digest(&regular_bytes(&root.join("Cargo.lock"), 4 * 1024 * 1024)?),
        profile: profile.to_owned(),
        features,
    })
}

/// One Cargo build, described but never started. `lince-worker`'s `cargo.build`
/// adapter runs it as an explicit isolated job with its own working directory
/// and this environment, and returns the images to [`adopt_build`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRequest {
    pub target: String,
    pub manifest: String,
    pub locked: Locked,
    pub env: BTreeMap<String, String>,
    /// The vendored registry the isolated job resolves every locked dependency from, as a
    /// declared read-only directory. The job grants it read and execute and never writes it;
    /// without it the job is unavailable and names this field, because a confined build has no
    /// network to fall back on.
    pub vendored: String,
    /// What turns the ELF this build leaves into a flashable image. A build alone produces no
    /// image: `cargo build` links a program, and an ESP32 boot ROM loads an image. This field is
    /// the second half, described and never started.
    pub image: ImageRequest,
}

/// One `espflash save-image --merge` run, described but never started: the step between a linked
/// program and an image a board can be written with.
///
/// **The chip is the only field that reaches `argv`**, and it is matched against the image
/// capability's own closed set before it does, so nothing a caller wrote can become a word of it.
/// The flash mode, frequency and capacity are carried as the board's recorded qualification: the
/// preferred route takes espflash's documented defaults for all three (see [`FLASH_MODE`]), and
/// the alternative `esptool` route writes them into the header from its own closed sets. Nothing
/// in it names a port, a transport or a device: an image is a file, and installing one stays with
/// the authorized device adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageRequest {
    /// The reviewed worker capability this runs as ([`IMAGE_CAPABILITY`]).
    pub capability: String,
    /// The chip the image header declares, as [`Chip::id`] writes it.
    pub chip: String,
    /// The flash read mode, clock frequency and capacity the header declares. The first two come
    /// from the board's own qualification ([`FLASH_MODE`], [`FLASH_FREQ`]); the capacity comes
    /// from the selected profile's `minimum_flash_bytes` ([`flash_size`]), never from a literal.
    pub flash_mode: String,
    pub flash_freq: String,
    pub flash_size: String,
    /// The linked program this reads, by the path it lands at **inside the build job's own
    /// staging folder**: `target/<triple>/<profile>/<binary>`. The build job's
    /// `CARGO_TARGET_DIR` is a `target` folder inside that staging tree, so this is where Cargo
    /// writes and where the caller finds what to hand on.
    pub elf: String,
    /// The image this writes, by the one name `adopt_build` admits ([`MERGED`]): the whole flash
    /// map, from offset `0`, with the boot loader and the partition table in it.
    pub output: String,
}

/// One step of a C3 image, in the order the steps run. A caller dispatches each as its own
/// isolated job — a separate reservation, a separate staging tree, a separate confinement — and
/// **this crate starts nothing**: these are descriptions, and the worker's reviewed capabilities
/// are what run them.
///
/// The order is the whole point, and each step exists because the next one cannot do its work
/// without it:
///
/// 1. [`Step::Vendor`] fetches the locked dependency graph once, into a directory beside the
///    project. It is the only step granted a network.
/// 2. [`Step::Build`] compiles, offline, resolving every dependency from that directory. It
///    leaves an ELF: a linked program, which no boot ROM can load.
/// 3. [`Step::Image`] turns that ELF into [`MERGED`], the whole flash map: the application image,
///    and beside it the second stage boot loader and the partition table, which espflash carries
///    itself. Its output is the one file [`adopt_build`] validates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// `cargo.vendor`: the locked graph, fetched once into `into`.
    ///
    /// `into` must not exist when the job starts — a vendored registry is written whole and
    /// merged into nothing — so a project that was vendored before has that directory removed
    /// first, by whoever asks for the step. Nothing here removes a builder's files.
    Vendor {
        capability: String,
        manifest: String,
        into: String,
    },
    /// `cargo.build`: the project compiled offline against `vendored`, leaving `elf`.
    Build {
        capability: String,
        manifest: String,
        target: String,
        vendored: String,
        elf: String,
    },
    /// `espflash.save-image`: `elf` becomes `output`, the merged flash map.
    Image {
        capability: String,
        chip: String,
        flash_mode: String,
        flash_freq: String,
        flash_size: String,
        elf: String,
        output: String,
    },
}

impl Step {
    /// The reviewed worker capability this step runs as.
    pub fn capability(&self) -> &str {
        match self {
            Step::Vendor { capability, .. }
            | Step::Build { capability, .. }
            | Step::Image { capability, .. } => capability,
        }
    }
}

impl BuildRequest {
    /// The exact argument vector the isolated job runs. `--locked` and
    /// `--offline` together make an absent dependency name the missing package
    /// before a build attempts any network access.
    pub fn arguments(&self) -> Vec<String> {
        let mut arguments = vec![
            "build".to_owned(),
            "--locked".to_owned(),
            "--offline".to_owned(),
            "--profile".to_owned(),
            self.locked.profile.clone(),
            "--target".to_owned(),
            self.target.clone(),
            "--manifest-path".to_owned(),
            self.manifest.clone(),
        ];
        if !self.locked.features.is_empty() {
            arguments.push("--no-default-features".to_owned());
            arguments.push("--features".to_owned());
            arguments.push(self.locked.features.join(","));
        }
        arguments
    }
}

/// Describe the Cargo job for a chip. Nothing here executes a compiler, a
/// linker or a build script; the parent module keeps `compile` and
/// `compile_tests` as the current Nix ESP-IDF path for the S3.
pub fn build_request(root: &Path, chip: Chip) -> Result<BuildRequest> {
    let descriptor = descriptor(root)?;
    if descriptor.chip != chip.id() {
        return Err(format!(
            "This project targets {}; the request names {}",
            descriptor.chip,
            chip.id()
        ));
    }
    let profile = super::board(root)?;
    if profile.chip != chip.id() {
        return Err(format!(
            "The selected board is {}; the request names {}",
            profile.chip,
            chip.id()
        ));
    }
    // The occurrence is bound to its board revision here, so a pin that reaches no connector,
    // sits on a part the board already drives or names no net is explained before compiling.
    super::revision::binding(root)?;
    let locked = locked(root)?;
    // Credentials never enter a build job. Only these variables are set, and
    // the adapter clears the rest of the environment.
    let env = BTreeMap::from([
        ("CARGO_TERM_COLOR".to_owned(), "never".to_owned()),
        ("CARGO_NET_OFFLINE".to_owned(), "true".to_owned()),
        ("CARGO_INCREMENTAL".to_owned(), "0".to_owned()),
        ("RUSTUP_TOOLCHAIN".to_owned(), locked.toolchain.clone()),
        ("SOURCE_DATE_EPOCH".to_owned(), "0".to_owned()),
    ]);
    let image = ImageRequest {
        capability: IMAGE_CAPABILITY.to_owned(),
        chip: chip.id().to_owned(),
        flash_mode: FLASH_MODE.to_owned(),
        flash_freq: FLASH_FREQ.to_owned(),
        // The board profile decides this, not a literal: a 4 MiB DevKitM-1 and an 8 MiB sibling
        // get different headers from the same project.
        flash_size: flash_size(&profile)?.to_owned(),
        elf: elf_path(root, &descriptor.target, &locked.profile)?,
        output: MERGED.to_owned(),
    };
    Ok(BuildRequest {
        target: descriptor.target,
        manifest: descriptor.manifest,
        locked,
        env,
        vendored: root.join(VENDOR).to_string_lossy().into_owned(),
        image,
    })
}

/// The `--flash_size` word for a board, from its own `minimum_flash_bytes` and from nothing else.
///
/// The image capability accepts a closed set of capacities; a profile whose capacity is not one
/// of them is refused here, while the project is still being described, rather than producing an
/// image header no loader would read. `BoardProfile::validate` already keeps a profile to whole
/// mebibytes its chip supports, so this is the second gate on the same fact.
pub fn flash_size(profile: &BoardProfile) -> Result<&'static str> {
    match profile.minimum_flash_bytes {
        4_194_304 => Ok("4MB"),
        8_388_608 => Ok("8MB"),
        16_777_216 => Ok("16MB"),
        33_554_432 => Ok("32MB"),
        other => Err(format!(
            "The board profile declares {other} bytes of flash, which is not one of the \
             capacities an image header may name (4MB, 8MB, 16MB, 32MB)"
        )),
    }
}

/// The package name the manifest declares, which is the name Cargo gives the binary it links.
fn package_name(root: &Path) -> Result<String> {
    let manifest: toml::Value = toml::from_str(
        std::str::from_utf8(&regular_bytes(&root.join("Cargo.toml"), 65536)?)
            .map_err(|_| "Firmware manifest must be UTF-8")?,
    )
    .map_err(|_| "Invalid firmware Cargo manifest")?;
    let name = manifest
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .ok_or("Firmware manifest must declare the package name")?;
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(format!("Invalid firmware package name `{name}`"));
    }
    Ok(name.to_owned())
}

/// Where the build leaves its linked program, by the path it lands at inside the build job's own
/// staging folder: `target/<triple>/<profile>/<binary>`.
///
/// The build job's `CARGO_TARGET_DIR` is a `target` folder inside that staging tree, and the
/// profile decides the directory under it, so this is the one path the image step reads. The
/// binary's name is the package's, which is what Cargo names a `src/main.rs` target.
fn elf_path(root: &Path, target: &str, profile: &str) -> Result<String> {
    let elf = format!("target/{target}/{profile}/{}", package_name(root)?);
    travels(&elf)?;
    Ok(elf)
}

/// The three steps that turn this project's sources into a flashable image, in the order they
/// run: fetch the locked dependencies, compile offline against them, and turn the linked program
/// into the merged flash map. Nothing here is started — see [`Step`].
///
/// Two things are checked here that only the whole chain can check, and both are refused while
/// the project is still being described rather than at a compiler or a loader:
///
/// - **the project declares a binary target.** A library leaves no ELF, so there would be nothing
///   for the image step to read. [`export`] writes `src/main.rs`, so a generated project has one;
///   this is the check that a project someone edited still does. The entry point is `src/main.rs`
///   or a `[[bin]]` section, and the refusal says so.
/// - **the locked features are the project's default features.** The reviewed `cargo.build`
///   capability passes no `--features` word — a feature list is caller text and never reaches
///   `argv` — so the features a build enables are the manifest's defaults. A project whose
///   locked set differs from its defaults would record features it had not built.
pub fn steps(root: &Path, chip: Chip) -> Result<Vec<Step>> {
    let request = build_request(root, chip)?;
    if !root.join("src/main.rs").is_file() && !has_binary_section(root)? {
        return Err(
            "This project declares no binary target, so a build links a library and leaves no \
             ELF for the image step. Add `src/main.rs`, or a `[[bin]]` section naming the entry \
             point, and build again"
                .into(),
        );
    }
    default_features_are_locked(root, &request.locked.features)?;
    Ok(vec![
        Step::Vendor {
            capability: VENDOR_CAPABILITY.to_owned(),
            manifest: request.manifest.clone(),
            into: request.vendored.clone(),
        },
        Step::Build {
            capability: BUILD_CAPABILITY.to_owned(),
            manifest: request.manifest.clone(),
            target: request.target.clone(),
            vendored: request.vendored.clone(),
            elf: request.image.elf.clone(),
        },
        Step::Image {
            capability: request.image.capability.clone(),
            chip: request.image.chip.clone(),
            flash_mode: request.image.flash_mode.clone(),
            flash_freq: request.image.flash_freq.clone(),
            flash_size: request.image.flash_size.clone(),
            elf: request.image.elf.clone(),
            output: request.image.output.clone(),
        },
    ])
}

/// Whether the manifest declares a `[[bin]]` section.
fn has_binary_section(root: &Path) -> Result<bool> {
    let manifest: toml::Value = toml::from_str(
        std::str::from_utf8(&regular_bytes(&root.join("Cargo.toml"), 65536)?)
            .map_err(|_| "Firmware manifest must be UTF-8")?,
    )
    .map_err(|_| "Invalid firmware Cargo manifest")?;
    Ok(manifest
        .get("bin")
        .and_then(toml::Value::as_array)
        .is_some_and(|bins| !bins.is_empty()))
}

/// Refuses a project whose locked features are not its default features, naming both sets.
fn default_features_are_locked(root: &Path, locked: &[String]) -> Result<()> {
    let manifest: toml::Value = toml::from_str(
        std::str::from_utf8(&regular_bytes(&root.join("Cargo.toml"), 65536)?)
            .map_err(|_| "Firmware manifest must be UTF-8")?,
    )
    .map_err(|_| "Invalid firmware Cargo manifest")?;
    let mut defaults: Vec<String> = manifest
        .get("features")
        .and_then(|features| features.get("default"))
        .and_then(toml::Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    defaults.sort();
    defaults.dedup();
    if defaults != locked {
        return Err(format!(
            "The reviewed build capability enables the manifest's default features, which are \
             [{}], while the locked build inputs name [{}]. Make them agree before building",
            defaults.join(", "),
            locked.join(", ")
        ));
    }
    Ok(())
}

/// Every file of the firmware project, by its project-relative path: `Cargo.toml`, `Cargo.lock`,
/// `rust-toolchain.toml`, `.cargo/config.toml`, `src/**` and the pin bindings the board profile
/// resolved. This is what a confined build is given; nothing else travels.
///
/// **Only `src/` is walked, for Rust sources.** Every other path is named here, read back as a
/// bounded regular file and checked to be relative before it enters the map; under `src/` every
/// regular `.rs` file travels, so a module the builder adds builds, within the bounds of
/// `rust_sources`. `LICENSE`, `requirements/dependencies.json`, `target.json`, `board.json`,
/// `build/`, `target/` and anything a builder left beside them are not named, so they cannot
/// travel — the same reason a closure has no `from_dir`.
///
/// The project's own locked inputs are read first ([`locked`]), so a tree that would not have
/// described a reproducible build is refused here rather than at the compiler. Nothing is
/// spawned: this describes the job, it never runs it.
pub fn tree(root: &Path, chip: Chip) -> Result<BTreeMap<String, Vec<u8>>> {
    if chip != Chip::Esp32C3 {
        return Err(
            "Stage a Cargo project tree only for the ESP32-C3; the S3 keeps its ESP-IDF path"
                .into(),
        );
    }
    let descriptor = descriptor(root)?;
    if descriptor.chip != chip.id() {
        return Err(format!(
            "This project targets {}; the request names {}",
            descriptor.chip,
            chip.id()
        ));
    }
    // Reads the manifest, the lockfile, the toolchain pin and `.cargo/config.toml`, and refuses
    // a project whose locked inputs do not agree. A tree is staged only for a build that is
    // already described.
    locked(root)?;
    let mut named: Vec<(String, Vec<u8>)> = Vec::new();
    for (path, limit) in TREE {
        named.push((path.to_owned(), regular_bytes(&root.join(path), limit)?));
    }
    // Every Rust source the builder keeps under `src/`, the entry point included when the
    // project has one ([`steps`] refuses a project without), and modules the builder added.
    named.extend(rust_sources(root)?);
    // Read the pin document only once and compare against the very bytes
    // that will enter the confined job, including any hand edits to Rust.
    let pins = root.join("pins.json");
    let bindings = if pins.exists() {
        let bytes = regular_bytes(&pins, 65536)?;
        let bindings = PinBindings::read(&bytes, chip)?;
        named.push(("pins.json".to_owned(), bytes));
        bindings
    } else {
        PinBindings::default()
    };
    if let Some((_, main)) = named.iter().find(|(path, _)| path == "src/main.rs") {
        pins::check(main, &bindings)?;
    } else if !bindings.is_empty() {
        return Err("Check the pin assignments in src/main.rs before building.".into());
    }

    if named.len() > TREE_FILES {
        return Err(format!(
            "A firmware project travels at most {TREE_FILES} files, and this one has {}",
            named.len()
        ));
    }
    let mut tree = BTreeMap::new();
    for (path, bytes) in named {
        travels(&path)?;
        if tree.insert(path.clone(), bytes).is_some() {
            return Err(format!("Firmware tree names `{path}` twice"));
        }
    }
    Ok(tree)
}

/// The most files a firmware project's tree may hold, its sources and manifests together. The
/// tree travels to the Cargo jobs as one input, so this is its whole bound
/// ([`chain`]'s tree limits), not the launcher's handle count.
pub const TREE_FILES: usize = 256;

/// The most Rust sources a firmware project's `src/` may hold, how deep its folders may nest and
/// how large one source may be.
const SOURCES: (usize, usize, u64) = (TREE_FILES, 8, 1024 * 1024);

/// Every Rust source under `root/src`, by its project-relative path: regular `.rs` files only,
/// within [`SOURCES`]. A link is refused by name rather than followed, and anything that is not a
/// Rust source (notes, keys, build output) stays behind.
fn rust_sources(root: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let (most, deepest, largest) = SOURCES;
    let mut found = Vec::new();
    let mut folders = vec![(root.join("src"), "src".to_owned(), 0usize)];
    while let Some((folder, at, depth)) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            if depth == 0 {
                continue;
            }
            return Err(format!("Firmware source folder `{at}` cannot be read"));
        };
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| format!("A name in `{at}` is not UTF-8"))?;
            let path = format!("{at}/{name}");
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err(format!("Firmware source `{path}` is a link, which never travels"));
            }
            if kind.is_dir() {
                if depth + 1 >= deepest {
                    return Err(format!("Firmware sources nest deeper than {deepest} folders"));
                }
                folders.push((entry.path(), path, depth + 1));
            } else if kind.is_file() && name.ends_with(".rs") {
                found.push((path, regular_bytes(&entry.path(), largest)?));
                if found.len() > most {
                    return Err(format!("A firmware project carries at most {most} Rust sources"));
                }
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Whether a project-relative path may travel in a staged tree: relative, `/`-separated, with no
/// empty, `.` or `..` component, no backslash and no drive letter. The worker enforces the same
/// rules when it stages the tree; naming them here means a path that could never be staged is
/// refused while the project is still being described.
fn travels(path: &str) -> Result<()> {
    if path.is_empty() || path.starts_with('/') || path.ends_with('/') {
        return Err(format!("Firmware tree path `{path}` must be relative"));
    }
    if path.contains('\\') || (path.len() >= 2 && path.as_bytes()[1] == b':') {
        return Err(format!(
            "Firmware tree path `{path}` must be `/`-separated and name no drive"
        ));
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!(
                "Firmware tree path `{path}` holds the component `{part}`, which cannot travel"
            ));
        }
    }
    Ok(())
}

/// Each installable image's span in a merged flash image: where it starts, and where the next
/// thing starts.
///
/// The application runs to the end of the image, so its bound is the image's own length. The span
/// between the partition table and the application — `0x9000` to `0x10000` — is the retained
/// configuration and identity storage, and it is deliberately not one of these: dropping it is how
/// a merged image becomes three installable images that reach only the offsets
/// `crate::project::installable_offsets` admits.
const SPANS: [(&str, u32, Option<u32>); 3] = [
    (BOOTLOADER, BOOTLOADER_OFFSET, Some(PARTITION_TABLE_OFFSET)),
    (
        PARTITION_TABLE,
        PARTITION_TABLE_OFFSET,
        Some(PARTITION_TABLE_OFFSET + PARTITION_TABLE_BYTES),
    ),
    (APPLICATION, APPLICATION_OFFSET, None),
];

/// Take a merged flash image apart into the three images an installation writes.
///
/// This converts nothing. `espflash save-image --merge` writes each segment at its real flash
/// address and fills the gaps with the erase pattern, so the merged image **is** the flash map and
/// reading it at [`SPANS`] is reading that map. The trailing erase pattern of each span is
/// padding the tool wrote and not content, so it is trimmed: what is recorded is the bytes the
/// tool actually put there, and the digest of each image is a digest of those bytes.
pub(crate) fn split(merged: &[u8]) -> Result<Vec<(&'static str, u32, Vec<u8>)>> {
    let length = merged.len();
    let mut images = Vec::with_capacity(SPANS.len());
    for (name, offset, bound) in SPANS {
        let start = offset as usize;
        let end = bound.map_or(length, |bound| (bound as usize).min(length));
        if start >= end {
            return Err(format!(
                "The merged image is {length} bytes and holds no `{name}` at offset \
                 {offset:#x}, so it is not a whole flash map"
            ));
        }
        let span = &merged[start..end];
        let kept = span
            .iter()
            .rposition(|byte| *byte != ERASED)
            .map_or(0, |last| last + 1);
        if kept == 0 {
            return Err(format!(
                "The merged image holds nothing but erased flash where `{name}` belongs, \
                 at offset {offset:#x}"
            ));
        }
        images.push((name, offset, span[..kept].to_vec()));
    }
    // split has already required a nonempty application at 0x10000.
    let reserved = (PARTITION_TABLE_OFFSET + PARTITION_TABLE_BYTES) as usize..APPLICATION_OFFSET as usize;
    if merged[reserved].iter().any(|&byte| byte != ERASED) {
        return Err("The merged flash image contains data in protected storage.".into());
    }
    Ok(images)
}

/// The separate segments have already been compared with their recorded
/// hashes. Read the kept map independently, including the gaps between
/// writable regions, both on import and when rechecking an artifact.
pub(crate) fn verify_map(merged: &[u8], images: &[Image]) -> Result<()> {
    let parts = split(merged)?;
    if images.len() != parts.len() {
        return Err("A target build must keep all three installation images.".into());
    }
    for (image, (name, offset, bytes)) in images.iter().zip(parts) {
        if image.path != name || image.offset != offset || image.sha384 != digest(&bytes) {
            return Err(format!("The merged flash image does not match {name} at {offset:#x}."));
        }
    }
    Ok(())
}

/// Validate the merged image the chain returned, take it apart into the three
/// images an installation writes, and record them as an artifact. They are
/// written under `build/`, verified against the project and the selected
/// board, and only then written to `build/lince-artifact.json`.
///
/// **One output, three images.** The chain returns [`MERGED`] and nothing else
/// ([`OUTPUTS`]): the whole flash map, written by `espflash save-image
/// --merge`, holding espflash's own boot loader and partition table beside the
/// application the ELF became. That one file is what is validated here — a
/// name this project admits, bytes that are there, a size the selected board's
/// flash can hold, and the boot ROM's own magic byte first. The three images
/// recorded in the artifact are its slices at [`INSTALLED`]'s offsets, by
/// [`split`].
///
/// **The build record.** `elf` is the linked program the `cargo.build` job left at
/// [`BuildRequest`]'s `image.elf`, kept as [`DEBUG_ELF`] beside the images and never installed.
/// The artifact records it by digest with the locked inputs (toolchain, target, lockfile, profile,
/// features), the exact compiler the ELF names in its own `.comment` section, and the verified
/// board revision the occurrence was bound to. The ELF must be the application's: its entry
/// address is the one the application image header carries.
pub fn adopt_build(
    root: &Path,
    outputs: &BTreeMap<String, Vec<u8>>,
    elf: &[u8],
) -> Result<Artifact> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let profile = super::board(&root)?;
    let chip = profile.chip()?;
    if chip != Chip::Esp32C3 {
        return Err(
            "Adopt a Cargo build only for the ESP32-C3 project; the S3 keeps its ESP-IDF path"
                .into(),
        );
    }
    let descriptor = descriptor(&root)?;
    let bindings = bindings(&root)?;
    for name in outputs.keys() {
        if !OUTPUTS
            .iter()
            .any(|(expected, _)| *expected == name.as_str())
        {
            return Err(format!(
                "Cargo build returned an unexpected output `{name}`; expected {}",
                OUTPUTS
                    .iter()
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let merged = outputs
        .get(MERGED)
        .ok_or_else(|| format!("Cargo build produced no `{MERGED}`"))?;
    if merged.is_empty() || merged.len() > profile.minimum_flash_bytes as usize {
        return Err(format!(
            "Cargo build output `{MERGED}` does not fit the board"
        ));
    }
    // A merged image starts with the second stage boot loader, and the boot ROM reads its magic
    // byte first. A file without it is not an image, whatever produced it.
    if merged[0] != IMAGE_MAGIC {
        return Err(format!(
            "Cargo build output `{MERGED}` begins with 0x{:02x}, not the ESP image magic \
             0x{IMAGE_MAGIC:02x}",
            merged[0]
        ));
    }
    let pieces = split(merged)?;
    let locked = locked(&root)?;
    let (compiler, entry) = debug_elf(elf, &locked.toolchain)?;
    let application = pieces
        .iter()
        .find(|(_, offset, _)| *offset == APPLICATION_OFFSET)
        .and_then(|(_, _, bytes)| bytes.get(4..8))
        .ok_or("The application image has no header")?;
    let image_entry = u32::from_le_bytes(
        application
            .try_into()
            .map_err(|_| "The application image has no header")?,
    );
    if image_entry != entry {
        return Err(format!(
            "The build's ELF enters at {entry:#010x} but the application image enters at \
             {image_entry:#010x}: they are not the same program"
        ));
    }
    let revision = super::revision::binding(&root)?.map(|(bound, _)| bound);
    let build = root.join("build");
    fs::create_dir_all(&build).map_err(|e| e.to_string())?;
    // The adopted output is kept beside the images taken out of it, so what the tool wrote and
    // what an installation writes are both on disk and both reviewable.
    fs::write(build.join(MERGED), merged).map_err(|e| e.to_string())?;
    fs::write(build.join(DEBUG_ELF), elf).map_err(|e| e.to_string())?;
    let mut images = Vec::new();
    for (name, offset, bytes) in pieces {
        fs::write(build.join(name), &bytes).map_err(|e| e.to_string())?;
        images.push(Image {
            offset,
            path: name.to_owned(),
            sha384: digest(&bytes),
        });
    }
    let artifact = Artifact {
        version: 1,
        mode: FirmwareMode::Workflow,
        chip: chip.id().to_owned(),
        idf: BOARD_LAYER.to_owned(),
        flash_bytes: profile.minimum_flash_bytes,
        source_sha384: source_digest(&root)?,
        bindings_sha384: bindings_sha384(&bindings)?,
        target: descriptor.target,
        images,
        build: Some(Built {
            locked,
            compiler,
            debug_elf: DebugElf {
                path: DEBUG_ELF.to_owned(),
                sha384: digest(elf),
            },
            revision,
        }),
    };
    artifact.verify(&root)?;
    fs::write(
        build.join("lince-artifact.json"),
        serde_json::to_vec_pretty(&artifact).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(artifact)
}

/// Read the build's ELF for what an artifact records from it: that it is a 32-bit little-endian
/// RISC-V program, the compiler that wrote it (rustc's own `.comment` entry, which must be the
/// pinned `toolchain`) and that it kept its debug sections. Returns the compiler's entry and the
/// program's entry address.
pub fn debug_elf(elf: &[u8], toolchain: &str) -> Result<(String, u32)> {
    const SECTION_HEADER: usize = 40;
    /// `EM_RISCV`, the ELF machine number of a RISC-V program.
    const EM_RISCV: usize = 243;
    let field = |at: usize, width: usize| -> Result<usize> {
        let bytes = at
            .checked_add(width)
            .and_then(|end| elf.get(at..end))
            .ok_or("The build's ELF is truncated")?;
        Ok(bytes
            .iter()
            .rev()
            .fold(0, |value, byte| (value << 8) | usize::from(*byte)))
    };
    if elf.get(..4) != Some(b"\x7fELF".as_slice()) || elf.get(4) != Some(&1) || elf.get(5) != Some(&1)
    {
        return Err("The build did not leave a 32-bit little-endian ELF".into());
    }
    if field(18, 2)? != EM_RISCV {
        return Err("The build's ELF is not a RISC-V program".into());
    }
    let entry = u32::try_from(field(24, 4)?).map_err(|_| "Invalid ELF entry")?;
    let table = field(32, 4)?;
    let count = field(48, 2)?;
    let names_index = field(50, 2)?;
    if field(46, 2)? != SECTION_HEADER || count == 0 || names_index >= count {
        return Err("The build's ELF has no readable section table".into());
    }
    let section = |index: usize| -> Result<(usize, &[u8])> {
        let base = table + index * SECTION_HEADER;
        let (offset, size) = (field(base + 16, 4)?, field(base + 20, 4)?);
        let bytes = offset
            .checked_add(size)
            .and_then(|end| elf.get(offset..end))
            .ok_or("An ELF section lies outside the file")?;
        Ok((field(base, 4)?, bytes))
    };
    let (_, names) = section(names_index)?;
    let mut comment = None;
    let mut debug = false;
    for index in 1..count {
        let (name, bytes) = section(index)?;
        let name = names
            .get(name..)
            .and_then(|rest| rest.split(|byte| *byte == 0).next())
            .unwrap_or_default();
        match name {
            b".comment" => comment = Some(bytes),
            b".debug_info" => debug = !bytes.is_empty(),
            _ => {}
        }
    }
    let prefix = format!("rustc version {toolchain} (");
    let compiler = comment
        .ok_or("The build's ELF records no compiler: it has no `.comment` section")?
        .split(|byte| *byte == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .find(|entry| entry.starts_with(&prefix) && entry.ends_with(')'))
        .ok_or_else(|| format!("The build's ELF was not compiled by the pinned Rust {toolchain}"))?;
    if !debug {
        return Err(
            "The build's ELF carries no debug information; keep `debug = true` in the release \
             profile"
                .into(),
        );
    }
    Ok((compiler.to_owned(), entry))
}

const LIB_RS: &str = r#"//! The wired scalar head for the ESP32-C3.
//!
//! `sample` and `control` are portable: they name no register, pin or bus, so
//! the host test and the target build run the same code. `driver` is the
//! hardware adapter boundary, and `src/main.rs` is what crosses it on the real
//! board. `board` is a portable `Peripherals` abstraction over the same
//! boundary, compiled only for the target and only with its own feature.
#![no_std]
#![forbid(unsafe_code)]

pub mod control;
pub mod driver;
pub mod sample;

#[cfg(all(feature = "board", target_arch = "riscv32"))]
pub mod board;
"#;

/// The portable sample encoding, kept as a real file so the generated project and the RV32I
/// bench program of `bench_firmware` (`firmware/bench/main.rs`) compile the same source.
const SAMPLE_RS: &str = include_str!("../../firmware/c3/src/sample.rs");

const CONTROL_RS: &str = r#"//! The clocked update, over samples and limits only.
//!
//! One `update` per control period. No register, pin, bus or clock source
//! appears here, so the host test and the target build share this code
//! exactly. Stopping is sticky: recovery requires an explicit `rearm`, never
//! an automatic resume.

use crate::sample::sample;

/// The limits a person edits. Unknown limits are not defaults: construct this
/// only from a reviewed configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Highest valid conversion. The 12-bit converter reads 0..=4095.
    pub full_scale: u16,
    /// Counts at or above this set the output high.
    pub high_counts: u16,
    /// Control periods tolerated without a reading before stopping.
    pub stale_periods: u16,
}

impl Limits {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.full_scale == 0 || self.full_scale > 4095 {
            return Err("full_scale must be 1..=4095");
        }
        if self.high_counts > self.full_scale {
            return Err("high_counts must not exceed full_scale");
        }
        if self.stale_periods == 0 {
            return Err("stale_periods must be at least one control period");
        }
        Ok(())
    }
}

/// What the driver observed this period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Counts(u16),
    /// The input is not determined: a detached wiper with no bias model.
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Low,
    High,
}

/// Why the controller stopped. Every stop carries a visible reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Unavailable,
    AboveFullScale,
    Stale,
    LimitsUnknown,
}

/// One period's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Update {
    pub sequence: u16,
    pub message: Option<[u8; 4]>,
    pub output: Level,
    pub stop: Option<Stop>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Controller {
    sequence: u16,
    missed: u16,
    stopped: Option<Stop>,
}

impl Controller {
    pub const fn new() -> Self {
        Self {
            sequence: 0,
            missed: 0,
            stopped: None,
        }
    }

    pub fn stopped(&self) -> Option<Stop> {
        self.stopped
    }

    /// Clear a stop. A fresh explicit enable is required after any fault; the
    /// controller never clears its own stop.
    pub fn rearm(&mut self) {
        self.missed = 0;
        self.stopped = None;
    }

    /// Advance one control period.
    pub fn update(&mut self, reading: Reading, limits: &Limits) -> Update {
        if limits.validate().is_err() {
            self.stopped = Some(Stop::LimitsUnknown);
        }
        if let Some(stop) = self.stopped {
            return Update {
                sequence: self.sequence,
                message: None,
                output: Level::Low,
                stop: Some(stop),
            };
        }
        let counts = match reading {
            Reading::Unavailable => {
                self.missed = self.missed.saturating_add(1);
                self.stopped = Some(if self.missed >= limits.stale_periods {
                    Stop::Stale
                } else {
                    Stop::Unavailable
                });
                return Update {
                    sequence: self.sequence,
                    message: None,
                    output: Level::Low,
                    stop: self.stopped,
                };
            }
            Reading::Counts(counts) => counts,
        };
        if counts > limits.full_scale {
            self.stopped = Some(Stop::AboveFullScale);
            return Update {
                sequence: self.sequence,
                message: None,
                output: Level::Low,
                stop: self.stopped,
            };
        }
        self.missed = 0;
        self.sequence = self.sequence.wrapping_add(1);
        Update {
            sequence: self.sequence,
            message: sample(self.sequence, counts),
            output: if counts >= limits.high_counts {
                Level::High
            } else {
                Level::Low
            },
            stop: None,
        }
    }
}
"#;

const DRIVER_RS: &str = r#"//! The board driver boundary, separate from the clocked update.
//!
//! A target build implements `Board` over the real converter and output pin. A
//! host test implements it over recorded values. The controller above never
//! learns which one it is talking to.

use crate::control::{Controller, Level, Limits, Reading, Update};

pub trait Board {
    type Error;

    /// One conversion, or `Unavailable` when the input is not determined.
    fn read(&mut self) -> Result<Reading, Self::Error>;
    /// Drive the output pin. The controller drives it low on every stop.
    fn write_output(&mut self, level: Level) -> Result<(), Self::Error>;
}

/// Run one control period against a board.
pub fn step<B: Board>(
    board: &mut B,
    controller: &mut Controller,
    limits: &Limits,
) -> Result<Update, B::Error> {
    let reading = board.read()?;
    let update = controller.update(reading, limits);
    board.write_output(update.output)?;
    Ok(update)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Recorded {
        readings: [Reading; 3],
        index: usize,
        levels: [Level; 3],
        written: usize,
    }

    impl Board for Recorded {
        type Error = ();
        fn read(&mut self) -> Result<Reading, ()> {
            let reading = self.readings[self.index];
            self.index += 1;
            Ok(reading)
        }
        fn write_output(&mut self, level: Level) -> Result<(), ()> {
            self.levels[self.written] = level;
            self.written += 1;
            Ok(())
        }
    }

    #[test]
    fn the_same_logic_runs_on_a_recorded_board() {
        let limits = Limits {
            full_scale: 4095,
            high_counts: 2048,
            stale_periods: 2,
        };
        let mut board = Recorded {
            readings: [
                Reading::Counts(1365),
                Reading::Counts(2730),
                Reading::Unavailable,
            ],
            index: 0,
            levels: [Level::Low; 3],
            written: 0,
        };
        let mut controller = Controller::new();
        let first = step(&mut board, &mut controller, &limits).unwrap();
        assert_eq!(first.message, Some([0x01, 0x00, 0x55, 0x05]));
        assert_eq!(first.output, Level::Low);
        let second = step(&mut board, &mut controller, &limits).unwrap();
        assert_eq!(second.message, Some([0x02, 0x00, 0xaa, 0x0a]));
        assert_eq!(second.output, Level::High);
        let third = step(&mut board, &mut controller, &limits).unwrap();
        assert_eq!(third.stop, Some(crate::control::Stop::Unavailable));
        assert_eq!(board.levels, [Level::Low, Level::High, Level::Low]);
    }
}
"#;

const BOARD_RS: &str = r#"//! The board-specific entry point. Compiled only for the C3 target and only
//! with the `board` feature, which requires the pinned board layer named in
//! `requirements/dependencies.json`. Adding that dependency is a reviewed
//! step: it is not bundled here.
//!
//! The pin numbers come from `pins.json`, not from this file. Keep the pin map
//! in the Inspector so changing a pin rejects the compiled image.

use crate::control::{Controller, Level, Limits, Reading};
use crate::driver::Board;

/// Limits for the wired bench head. Edit them in the Inspector; they are
/// written here only as the generated starting point.
pub const BENCH_LIMITS: Limits = Limits {
    full_scale: 4095,
    high_counts: 2048,
    stale_periods: 4,
};

/// The board adapter the generated entry point fills in. Each method maps to
/// one peripheral operation and to one signal in `pins.json`.
pub trait Peripherals {
    type Error;
    /// `sensor` in the pin map: one conversion on an analog-capable GPIO.
    fn convert(&mut self) -> Result<u16, Self::Error>;
    /// `sensor_present` in the pin map: false detaches the input, which the
    /// controller reports as unavailable rather than as zero counts.
    fn input_attached(&mut self) -> Result<bool, Self::Error>;
    /// `indicator` in the pin map: the output pin.
    fn set_indicator(&mut self, high: bool) -> Result<(), Self::Error>;
    /// Block until the next control period.
    fn wait_period(&mut self) -> Result<(), Self::Error>;
}

pub struct Head<P>(pub P);

impl<P: Peripherals> Board for Head<P> {
    type Error = P::Error;

    fn read(&mut self) -> Result<Reading, P::Error> {
        if !self.0.input_attached()? {
            return Ok(Reading::Unavailable);
        }
        Ok(Reading::Counts(self.0.convert()?))
    }

    fn write_output(&mut self, level: Level) -> Result<(), P::Error> {
        self.0.set_indicator(level == Level::High)
    }
}

/// The control loop. It stops on the first fault and never resumes by itself.
pub fn run<P: Peripherals>(peripherals: P) -> Result<Controller, P::Error> {
    let mut head = Head(peripherals);
    let mut controller = Controller::new();
    while controller.stopped().is_none() {
        let update = crate::driver::step(&mut head, &mut controller, &BENCH_LIMITS)?;
        let _ = update.message;
        head.0.wait_period()?;
    }
    Ok(controller)
}
"#;

const MAIN_RS: &str = r#"//! The board shell for the ESP32-C3-DevKitM-1: the one file in this
//! project that names a peripheral.
//!
//! Everything that decides anything is in the library beside it
//! (`src/control.rs` over samples and limits, `src/sample.rs`, and the
//! `src/driver.rs` boundary), so the same clocked update runs in a host test
//! and on the board. This file binds that logic to three pins and one
//! converter and does nothing else; it is the only part of the project that
//! cannot be checked without hardware.
//!
//! Map a pin in the Inspector to edit both `pins.json` and the named
//! Rust assignments below. Rebuild to use the change. A disagreement
//! between the files stops the build before Cargo runs.
#![no_std]
#![no_main]

use esp_hal::{
    Blocking,
    analog::adc::{Adc, AdcConfig, AdcPin, Attenuation},
    clock::CpuClock,
    gpio::{Input, InputConfig, Level as PinLevel, Output, OutputConfig, Pull},
    main,
    peripherals::ADC1,
    time::{Duration, Instant},
};

use esp_hal::peripherals::GPIO3 as SensorPad;
use lince_head_firmware::{
    control::{Controller, Level, Limits, Reading},
    driver::{Board, step},
};

/// Limits for the wired bench head: a 12-bit converter, the output high from
/// 2048 counts, and four control periods tolerated without a reading before the
/// head stops. The same values `board::BENCH_LIMITS` carries. Edit them in the
/// Inspector; they are written here only as the generated starting point.
const LIMITS: Limits = Limits {
    full_scale: 4095,
    high_counts: 2048,
    stale_periods: 4,
};

/// One control period. The generated starting point; a real head sets it from
/// its own timing study.
const PERIOD: Duration = Duration::from_millis(10);

/// How many times one conversion is polled before the reading is reported as
/// unavailable.
///
/// `Adc::read_oneshot` is a non-blocking call: it answers `WouldBlock` until
/// the converter is done, and on this chip it has no other error. A bounded
/// poll is therefore the whole of it, and a converter that never finishes
/// becomes `Reading::Unavailable` — a reading the controller already knows how
/// to stop on — instead of a loop that never returns.
const CONVERSION_POLLS: u32 = 10_000;

/// A panic stops the head and leaves it stopped.
///
/// Recovery is an explicit reset by the board's owner, exactly as
/// `Controller::rearm` is explicit: nothing here resumes by itself, and the
/// ROM download mode is what a reset recovers into.
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

/// The three signals of `pins.json`, and the converter behind the analog one.
struct Head {
    adc: Adc<'static, ADC1<'static>, Blocking>,
    /// `sensor` uses an ADC1 channel.
    sensor: AdcPin<SensorPad<'static>, ADC1<'static>>,
    /// `sensor_present` is pulled up, so an unwired board reads absent
    /// rather than reporting a conversion of nothing as zero counts.
    present: Input<'static>,
    /// `indicator` starts low.
    indicator: Output<'static>,
}

impl Head {
    /// One conversion, or `None` when the converter did not finish in
    /// `CONVERSION_POLLS` polls.
    fn convert(&mut self) -> Option<u16> {
        for _ in 0..CONVERSION_POLLS {
            if let Ok(counts) = self.adc.read_oneshot(&mut self.sensor) {
                return Some(counts);
            }
        }
        None
    }
}

impl Board for Head {
    /// Nothing in this adapter can fail: a converter that does not answer is a
    /// *reading* the controller handles, not an error it is told about.
    type Error = core::convert::Infallible;

    fn read(&mut self) -> Result<Reading, Self::Error> {
        if self.present.is_high() {
            // Pulled up and open: no sensor is fitted.
            return Ok(Reading::Unavailable);
        }
        Ok(match self.convert() {
            Some(counts) => Reading::Counts(counts),
            None => Reading::Unavailable,
        })
    }

    fn write_output(&mut self, level: Level) -> Result<(), Self::Error> {
        self.indicator.set_level(match level {
            Level::High => PinLevel::High,
            Level::Low => PinLevel::Low,
        });
        Ok(())
    }
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    let pin_sensor = peripherals.GPIO3; // analog
    let pin_sensor_present = peripherals.GPIO4; // input
    let pin_indicator = peripherals.GPIO8; // output
    let indicator = Output::new(pin_indicator, PinLevel::Low, OutputConfig::default());
    let present = Input::new(pin_sensor_present, InputConfig::default().with_pull(Pull::Up));
    let mut converter = AdcConfig::new();
    let sensor = converter.enable_pin(pin_sensor, Attenuation::_11dB);
    let adc = Adc::new(peripherals.ADC1, converter);

    let mut head = Head {
        adc,
        sensor,
        present,
        indicator,
    };
    let mut controller = Controller::new();

    while controller.stopped().is_none() {
        let update = match step(&mut head, &mut controller, &LIMITS) {
            Ok(update) => update,
            Err(never) => match never {},
        };
        // The four bytes of this period. Sending them is enrollment's business
        // and is not part of a wired bench head.
        let _ = update.message;
        let started = Instant::now();
        while started.elapsed() < PERIOD {}
    }

    // Stopped, with the output already driven low on the way out. A stop is
    // sticky: the head waits for a reset and never resumes by itself.
    loop {
        core::hint::spin_loop();
    }
}
"#;

const CARGO_TOML: &str = r#"[package]
name = "lince-head-firmware"
version = "0.1.0"
edition = "2024"
# The pinned toolchain in rust-toolchain.toml. Cargo resolves the lockfile against it.
rust-version = "1.93"
license = "MIT"
publish = false

# The locked build inputs Lince reads back. Keep them beside the manifest so a
# project opened without a compiler still reports what the build needs.
[package.metadata.lince-firmware]
profile = "release"
features = ["wired"]

[features]
default = ["wired"]
# A wired bench head. No radio stack, so the link map stays comparable.
wired = []
# The portable `Peripherals` abstraction in src/board.rs, compiled only for the
# target. src/main.rs does not need it: it implements the `driver::Board`
# boundary over esp-hal directly, so a default build already has an entry point.
board = []

[dependencies]
# The bare-metal board layer. `esp32c3` selects the chip; `unstable` is what
# the analog-to-digital converter and the delay drivers are behind in 1.0, and
# the sensor read needs the converter. `rt` is on by default and is what
# provides `#[esp_hal::main]`, `esp_hal::init` and the linker scripts.
esp-hal = { version = "=1.0.0", features = ["esp32c3", "unstable"] }

[profile.release]
opt-level = "s"
lto = true
debug = true
overflow-checks = true
panic = "abort"
"#;

/// The firmware project's resolved lockfile, generated once by `cargo generate-lockfile` against
/// the manifest above and kept beside this crate as an asset.
///
/// It is **resolved, not hand-written**: 121 entries, every external one carrying the checksum
/// crates.io publishes for it. It was resolved by cargo 1.93.0, the pinned toolchain, so every
/// package in it builds with that compiler: newer `esp-metadata-generated`, `esp-rom-sys` and
/// `esp32c3` releases require rustc 1.100 and a build with them stops before compiling. Resolution needs the registry index, which no confined job has, so
/// it is done once here rather than asked of every builder — `cargo.vendor` fills `vendor/` from
/// this lockfile and every build after that is `--locked` and offline. Regenerate it by running
/// `cargo generate-lockfile` in an exported project and copying the result back.
///
/// **Every package in it comes from crates.io, and that is a requirement, not an observation.**
/// `cargo.vendor` does not declare `git` as an executable path, so a graph carrying a git
/// dependency would be refused rather than fetched; see that capability's own `needs` in
/// `crates/worker/src/tool/cargo.rs` for why the boundary is drawn there. The manifest above is a
/// fixed string naming one dependency, so nothing Lince generates can cross it, and
/// [`the_firmware_graph_is_registry_only`] holds the lockfile to it.
const CARGO_LOCK: &str = include_str!("../../firmware/c3/Cargo.lock");

const RUST_TOOLCHAIN_TOML: &str = r#"[toolchain]
channel = "1.93.0"
components = ["rust-src", "clippy", "rustfmt"]
targets = ["riscv32imc-unknown-none-elf"]
profile = "minimal"
"#;

const CARGO_CONFIG: &str = r#"[build]
target = "riscv32imc-unknown-none-elf"

[net]
offline = true

# A bare-metal RISC-V binary links with the `rust-lld` that ships inside the
# toolchain's own rustlib tree. The target itself names that linker, so there is
# no override here to get wrong, and a confined build declares that whole tree
# read-and-execute for exactly this reason.
#
# `linkall.x` is esp-hal's own linker script for this chip. Its build script
# writes the script set into OUT_DIR and adds that directory to the link search
# path, so naming the script here is the whole of it: the memory map, the vector
# table and the section placement are the board layer's, not this project's.
[target.riscv32imc-unknown-none-elf]
rustflags = [
  "-C",
  "link-arg=-Tlinkall.x",
  "-C",
  "force-frame-pointers=yes",
]

# Every locked dependency resolves from the vendored registry beside this
# project. There is no network in a confined build and `--offline` is a fixed
# argument, so `cargo vendor vendor/` fills this directory once and nothing
# else is ever consulted. The isolated job declares the same directory as a
# read-only path and writes its own copy of this replacement.
[source.crates-io]
replace-with = "vendored"

[source.vendored]
directory = "vendor"
"#;

const DEPENDENCIES_JSON: &str = r#"{
  "schema": "ailuros.dependencies/1",
  "chip": "esp32c3",
  "board": "esp32-c3-devkitm-1",
  "tools": [
    {
      "id": "cargo",
      "version": "1.93.0",
      "source": "rust-toolchain.toml",
      "required": true,
      "role": "build"
    },
    {
      "id": "rust-std-riscv32imc-unknown-none-elf",
      "version": "1.93.0",
      "source": "rust-toolchain.toml",
      "required": true,
      "role": "build"
    },
    {
      "id": "espflash",
      "version": "=3.3.0",
      "required": true,
      "role": "image",
      "note": "save-image --merge turns the ELF into the whole flash map, and carries the second stage boot loader and the partition table for this chip inside its own binary. Nothing else in this chain produces those two. It writes a file and touches no device."
    },
    {
      "id": "esptool",
      "version": ">=4.7.0",
      "required": false,
      "role": "image",
      "note": "The alternative image route (elf2image). It converts the ELF and nothing else, so it finishes only a project where the boot loader and the partition table are supplied from somewhere else."
    },
    {
      "id": "espflash",
      "version": "=3.3.0",
      "required": false,
      "role": "installation",
      "note": "The same program, a separate decision: installation runs through the authorized device adapter, never from a build or an image job."
    }
  ],
  "crates": [
    {
      "id": "esp-hal",
      "version": "=1.0.0",
      "features": ["esp32c3", "unstable"],
      "licence": "MIT OR Apache-2.0",
      "redistribute": "not-bundled",
      "note": "The bare-metal board layer the entry point in src/main.rs is written against: the reset vector, the linker scripts, the clock and watchdog setup, GPIO and the analog-to-digital converter. It carries build scripts and its own dependency graph; review both, and the linked objects, before adopting it."
    }
  ],
  "purchased": {
    "boot_rom": "Espressif mask ROM in the ESP32-C3 module. Not rebuildable and not replaceable; the download mode it provides is the recovery path.",
    "vendor_firmware": "None required for a wired build. The radio stack ships precompiled and is excluded from this project.",
    "update_authority": "The board owner. No supplier service participates in building, installing or recovering this image."
  }
}
"#;

/// The shared `no_std` controller sources that go under `firmware/`.
///
/// The clocked update over samples and limits (`control.rs`) is separate from
/// the board driver (`driver.rs`), so the same logic runs in host tests and in
/// the target build.
pub fn controller_source() -> Vec<(&'static str, &'static str)> {
    vec![
        ("src/lib.rs", LIB_RS),
        ("src/sample.rs", SAMPLE_RS),
        ("src/control.rs", CONTROL_RS),
        ("src/driver.rs", DRIVER_RS),
        ("src/board.rs", BOARD_RS),
    ]
}

/// Every file the generated C3 project carries, excluding `board.json` and
/// `pins.json`, which `export` writes from the selected profile.
pub fn source_files() -> Vec<(&'static str, &'static str)> {
    let mut files = vec![
        ("LICENSE", include_str!("../../../../LICENSE")),
        ("Cargo.toml", CARGO_TOML),
        ("Cargo.lock", CARGO_LOCK),
        ("rust-toolchain.toml", RUST_TOOLCHAIN_TOML),
        (".cargo/config.toml", CARGO_CONFIG),
        ("requirements/dependencies.json", DEPENDENCIES_JSON),
        // The binary target's entry point. Without it a build links a library and leaves no ELF,
        // so the image step would have nothing to read and [`steps`] would refuse the chain. It
        // is not part of [`controller_source`]: that is the host-testable half, and this is the
        // board shell around it, the one file that names a peripheral.
        ("src/main.rs", MAIN_RS),
    ];
    files.extend(controller_source());
    files
}

fn target_json() -> Result<String> {
    serde_json::to_string_pretty(&TargetDescriptor::default()).map_err(|e| e.to_string())
}

/// The generated pin map for the wired bench head. Every signal the board
/// entry point names appears here with no net yet: a wired build binds the
/// actual nets from 10 in the Inspector.
pub fn starter_bindings() -> PinBindings {
    PinBindings {
        by_signal: BTreeMap::from([
            (
                "sensor".to_owned(),
                Pin {
                    gpio: 3,
                    net: None,
                    role: PinRole::Analog,
                },
            ),
            (
                "sensor_present".to_owned(),
                Pin {
                    gpio: 4,
                    net: None,
                    role: PinRole::Input,
                },
            ),
            (
                "indicator".to_owned(),
                Pin {
                    gpio: 8,
                    net: None,
                    role: PinRole::Output,
                },
            ),
        ]),
    }
}

/// Every file of the editable Rust firmware project for `board_id`, by its path inside the
/// project, without touching a disk: the generated sources, `target.json`, the board profile as
/// `board.json` and the starter pin map as `pins.json`. It carries no credentials, keys or
/// enrollment state. [`export`] writes exactly these; an `.ailuros` session stages them under
/// `firmware/<name>/`.
pub fn starter(board_id: &str) -> Result<(BoardProfile, Vec<(String, Vec<u8>)>)> {
    let profile = crate::profile::builtin(board_id)?;
    if profile.chip()? != Chip::Esp32C3 {
        return Err(
            "The Rust firmware project targets the ESP32-C3; export the ESP-IDF project for an S3 board"
                .into(),
        );
    }
    let mut files: Vec<(String, Vec<u8>)> = source_files()
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text.as_bytes().to_vec()))
        .collect();
    files.push(("target.json".into(), target_json()?.into_bytes()));
    files.push((
        "board.json".into(),
        serde_json::to_vec_pretty(&profile).map_err(|e| e.to_string())?,
    ));
    files.push(("pins.json".into(), starter_bindings().bytes(Chip::Esp32C3)?));
    Ok((profile, files))
}

/// Create the editable Rust firmware project. It never overwrites existing
/// work and contains no credentials, keys or enrollment state.
pub fn export(destination: &Path, board_id: &str) -> Result<BoardProfile> {
    let (profile, files) = starter(board_id)?;
    write_new(destination, files)?;
    Ok(profile)
}

/// Writes `files`, each by its path inside the project, into `destination`, which must be empty
/// or absent and not a link. No file is replaced: each is created new.
pub fn write_new(destination: &Path, files: Vec<(String, Vec<u8>)>) -> Result<()> {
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
    for (name, bytes) in files {
        let path = destination.join(&name);
        fs::create_dir_all(path.parent().ok_or("Invalid firmware path")?)
            .map_err(|e| e.to_string())?;
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(&bytes))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_project_reads_back_its_own_locked_inputs() {
        let folder = tempfile::tempdir().unwrap();
        let profile = export(folder.path(), crate::profile::C3_BOARD).unwrap();
        assert_eq!(profile.chip, "esp32c3");
        let descriptor = descriptor(folder.path()).unwrap();
        assert_eq!(descriptor.target, "riscv32imc-unknown-none-elf");
        assert_eq!(descriptor.transport, "wired");
        let locked = locked(folder.path()).unwrap();
        assert_eq!(locked.toolchain, RUST_TOOLCHAIN);
        assert_eq!(locked.profile, PROFILE);
        assert_eq!(locked.features, ["wired"]);
        assert_eq!(locked.lockfile_sha384.len(), 96);
        locked.locked_matches(&locked.clone()).unwrap();
        let mut moved = locked.clone();
        moved.toolchain = "1.92.0".into();
        assert!(
            locked
                .locked_matches(&moved)
                .unwrap_err()
                .contains("`toolchain`")
        );
        let request = build_request(folder.path(), Chip::Esp32C3).unwrap();
        assert!(request.arguments().contains(&"--offline".to_owned()));
        assert!(request.arguments().contains(&"--locked".to_owned()));
        assert_eq!(request.env["CARGO_NET_OFFLINE"], "true");
        assert!(!request.env.keys().any(|key| key.contains("TOKEN")));
        // The build carries the image step with it: the ELF it leaves, and the image that ELF
        // becomes, with the flash parameters of the selected board and not of a literal.
        assert_eq!(request.image.capability, IMAGE_CAPABILITY);
        assert_eq!(request.image.chip, "esp32c3");
        assert_eq!(request.image.flash_size, "4MB", "the profile declares 4 MiB");
        assert_eq!(request.image.flash_mode, FLASH_MODE);
        assert_eq!(request.image.flash_freq, FLASH_FREQ);
        // One output, not three: the merged flash map, which is the only one with a producer.
        assert_eq!(request.image.output, MERGED);
        assert_eq!(OUTPUTS, [(MERGED, 0)]);
        assert_eq!(IMAGE_CAPABILITY, "espflash.save-image");
        assert_eq!(ALTERNATE_IMAGE_CAPABILITY, "esptool.elf2image");
        assert_eq!(
            request.image.elf,
            "target/riscv32imc-unknown-none-elf/release/lince-head-firmware"
        );
        // A profile with a capacity no image header may name is refused while the project is
        // still being described.
        let mut odd = crate::profile::builtin(crate::profile::C3_BOARD).unwrap();
        assert_eq!(flash_size(&odd).unwrap(), "4MB");
        odd.minimum_flash_bytes = 3 * 1024 * 1024;
        assert!(flash_size(&odd).unwrap_err().contains("4MB, 8MB, 16MB, 32MB"));
        assert!(build_request(folder.path(), Chip::Esp32S3).is_err());
        // No credentials, keys or enrollment state are generated.
        for absent in ["keys", "tls", "enrollment.json", "target", "build"] {
            assert!(!folder.path().join(absent).exists());
        }
        assert!(export(folder.path(), crate::profile::C3_BOARD).is_err());
        assert!(export(folder.path(), crate::profile::DEFAULT_BOARD).is_err());
    }

    /// `cargo.vendor` declares no `git` executable path, so the one graph Lince asks it to fetch
    /// has to be reachable from the registry alone. The manifest is a fixed string naming one
    /// crates.io dependency, and this holds the resolved lockfile to the same boundary: if a
    /// regeneration ever pulls in a git source, this fails here — while the project is being
    /// described — instead of at a confined fetch that cannot start the program it would need.
    #[test]
    fn the_firmware_graph_is_registry_only() {
        const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
        let mut sources = BTreeSet::new();
        let mut packages = 0;
        let mut checksums = 0;
        for line in CARGO_LOCK.lines() {
            let line = line.trim();
            if line == "[[package]]" {
                packages += 1;
            } else if let Some(source) = line.strip_prefix("source = ") {
                sources.insert(source.trim_matches('"').to_owned());
            } else if line.starts_with("checksum = ") {
                checksums += 1;
            }
        }
        assert_eq!(
            sources,
            BTreeSet::from([REGISTRY.to_owned()]),
            "every source in the firmware lockfile is the crates.io registry"
        );
        assert!(
            !CARGO_LOCK.contains("git+"),
            "no git source reaches a capability that cannot start git"
        );
        // One local member — the firmware crate itself, which carries neither source nor
        // checksum — and every other entry pinned by digest.
        assert!(packages > 1, "the lockfile is resolved, not a stub");
        assert_eq!(
            checksums,
            packages - 1,
            "every package but the local member states its checksum"
        );
        // The manifest it was resolved from names exactly one dependency, from the registry.
        assert!(CARGO_TOML.contains("esp-hal = { version = \"=1.0.0\""));
        assert!(
            !CARGO_TOML.contains("git ="),
            "nothing Lince generates can ask for a git dependency"
        );
    }

    #[test]
    fn a_pin_map_explains_its_conflicts_before_any_build() {
        let folder = tempfile::tempdir().unwrap();
        export(folder.path(), crate::profile::C3_BOARD).unwrap();
        let bindings = bindings(folder.path()).unwrap();
        assert_eq!(bindings.by_signal["sensor"].gpio, 3);
        assert!(bindings.nets().is_empty());
        let mut flash = bindings.clone();
        flash.by_signal.get_mut("indicator").unwrap().gpio = 12;
        let error = flash.validate(Chip::Esp32C3).unwrap_err();
        assert!(error.contains("indicator") && error.contains("in-package SPI flash"));
        let mut clash = bindings.clone();
        clash.by_signal.get_mut("indicator").unwrap().gpio = 3;
        assert!(clash.validate(Chip::Esp32C3).unwrap_err().contains("GPIO3"));
        let mut analog = bindings.clone();
        analog.by_signal.get_mut("sensor").unwrap().gpio = 8;
        assert!(
            analog
                .validate(Chip::Esp32C3)
                .unwrap_err()
                .contains("GPIO0–GPIO4")
        );
        let mut absent = bindings;
        absent.by_signal.clear();
        assert_eq!(bindings_sha384(&absent).unwrap(), "");
    }
}
