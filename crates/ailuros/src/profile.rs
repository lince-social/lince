// non-lean-yet

//! Board profiles for the Ailuros firmware targets.
//!
//! The ESP32-C3 is the RISC-V path: choose RISC-V wherever we choose the
//! processor. Its core runs the `riscv32imc-unknown-none-elf` Rust target with
//! a bare-metal board layer, so a builder can rebuild the whole controller
//! from source.
//!
//! The ESP32-S3 is retained for compatibility only. The existing ESP-IDF C
//! project and the qualified iroh camera board keep every rule they had, and
//! `DEFAULT_BOARD` still names the S3 so nothing existing moves.
//!
//! A profile describes hardware, never a person or a credential.

use serde::{Deserialize, Serialize};

use crate::{Result, configuration::CameraPins};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardProfile {
    pub version: u32,
    pub name: String,
    pub chip: String,
    pub minimum_flash_bytes: u32,
    pub psram: Option<Psram>,
    pub camera: Option<Camera>,
    pub reference: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Psram {
    pub mode: PsramMode,
    pub speed_mhz: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PsramMode {
    Quad,
    Octal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub sensor: String,
    pub pins: CameraPins,
    pub xclk_hz: u32,
}

/// The controllers Ailuros builds for. `BoardProfile::chip` keeps its `String`
/// field so every stored profile still reads; it is validated against this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Chip {
    #[serde(rename = "esp32s3")]
    Esp32S3,
    #[serde(rename = "esp32c3")]
    Esp32C3,
}

impl Chip {
    /// The stored identifier, refusing anything the firmware cannot build.
    pub fn parse(chip: &str) -> Result<Self> {
        match chip {
            "esp32s3" => Ok(Self::Esp32S3),
            "esp32c3" => Ok(Self::Esp32C3),
            _ => Err(format!(
                "Unsupported controller `{chip}`; Ailuros builds the ESP32-C3 RISC-V target and retains the ESP32-S3"
            )),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Esp32S3 => "esp32s3",
            Self::Esp32C3 => "esp32c3",
        }
    }

    /// Supported minimum physical flash capacities, in MiB.
    pub fn flash_sizes(self) -> &'static [u32] {
        match self {
            Self::Esp32S3 => &[4, 8, 16, 32],
            Self::Esp32C3 => &[4, 8, 16],
        }
    }
}

/// What the compiler must be told about the processor. `isa` is the
/// instruction set the build may use; `target` is the Rust target triple.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Architecture {
    pub isa: &'static str,
    pub target: &'static str,
}

/// The C3 is the RISC-V path. The S3 keeps its Xtensa target so the existing
/// ESP-IDF and iroh projects continue to build unchanged.
pub fn architecture(chip: Chip) -> Architecture {
    match chip {
        Chip::Esp32C3 => Architecture {
            isa: "rv32imc",
            target: "riscv32imc-unknown-none-elf",
        },
        Chip::Esp32S3 => Architecture {
            isa: "xtensa-lx7",
            target: "xtensa-esp32s3-espidf",
        },
    }
}

pub const DEFAULT_BOARD: &str = "esp32s3";
/// The purchased RISC-V development board from 14.
pub const C3_BOARD: &str = "esp32c3";

pub fn catalog() -> Vec<(&'static str, &'static str)> {
    vec![
        ("esp32s3", include_str!("../boards/esp32s3.json")),
        (
            "goouuu-esp32s3-cam-v1.5",
            include_str!("../boards/goouuu-esp32s3-cam-v1.5.json"),
        ),
        ("esp32c3", include_str!("../boards/esp32c3.json")),
    ]
}

pub fn builtin(id: &str) -> Result<BoardProfile> {
    let (_, json) = catalog()
        .into_iter()
        .find(|(name, _)| *name == id)
        .ok_or("Unknown board profile; list the available profiles first")?;
    let profile: BoardProfile = serde_json::from_str(json).map_err(|e| e.to_string())?;
    profile.validate()?;
    Ok(profile)
}

impl BoardProfile {
    /// The validated controller for this profile.
    pub fn chip(&self) -> Result<Chip> {
        Chip::parse(&self.chip)
    }

    pub fn validate(&self) -> Result<()> {
        let chip = Chip::parse(&self.chip)?;
        if self.version != 1
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || !chip
                .flash_sizes()
                .iter()
                .map(|size| size * 1024 * 1024)
                .any(|size| size == self.minimum_flash_bytes)
            || self.reference.len() > 2048
            || self.reference.chars().any(char::is_control)
        {
            return Err(match chip {
                Chip::Esp32S3 => "Choose an ESP32-S3 profile with 4, 8, 16 or 32 MiB minimum physical flash; installation must retain the protected NVS layout".into(),
                Chip::Esp32C3 => "Choose an ESP32-C3 profile with 4, 8 or 16 MiB minimum physical flash; installation must retain the protected NVS layout".into(),
            });
        }
        // The purchased C3 development board has neither memory. Naming the
        // field keeps the refusal actionable in the Inspector.
        if chip == Chip::Esp32C3 {
            if self.psram.is_some() {
                return Err(
                    "Remove `psram` from an ESP32-C3 profile; this board has no PSRAM".into(),
                );
            }
            if self.camera.is_some() {
                return Err(
                    "Remove `camera` from an ESP32-C3 profile; this board has no camera interface"
                        .into(),
                );
            }
            return Ok(());
        }
        if let Some(psram) = &self.psram
            && ![40, 80].contains(&psram.speed_mhz)
        {
            return Err("Choose a supported PSRAM clock: 40 or 80 MHz".into());
        }
        if let Some(camera) = &self.camera {
            camera.pins.validate()?;
            if !(6_000_000..=24_000_000).contains(&camera.xclk_hz)
                || camera.sensor.is_empty()
                || camera.sensor.len() > 64
                || !camera
                    .sensor
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            {
                return Err(
                    "Specify the camera sensor and a verified 6–24 MHz external clock".into(),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_catalog_separates_unconfigured_hardware_from_the_verified_camera() {
        let generic = builtin(DEFAULT_BOARD).unwrap();
        assert!(generic.camera.is_none());
        assert!(generic.psram.is_none());
        let profile = builtin("goouuu-esp32s3-cam-v1.5").unwrap();
        assert_eq!(profile.name, "GOOUUU ESP32-S3-CAM V1.5");
        assert_eq!(profile.minimum_flash_bytes, 16 * 1024 * 1024);
        let camera = profile.camera.as_ref().unwrap();
        assert_eq!(camera.xclk_hz, 8_000_000);
        let pins = &camera.pins;
        assert_eq!(pins.data, [11, 9, 8, 10, 12, 18, 17, 16]);
        assert_eq!(pins.xclk, 15);
        let mut bad = profile;
        bad.chip = "esp32".into();
        assert!(bad.validate().is_err());
        assert!(builtin("../private-board").is_err());
    }

    #[test]
    fn custom_profiles_reject_invalid_memory_and_camera_settings() {
        let mut profile = builtin("goouuu-esp32s3-cam-v1.5").unwrap();
        profile.minimum_flash_bytes = 2 * 1024 * 1024;
        assert!(profile.validate().is_err());
        profile.minimum_flash_bytes = 8 * 1024 * 1024;
        profile.psram.as_mut().unwrap().speed_mhz = 120;
        assert!(profile.validate().is_err());
        profile.psram.as_mut().unwrap().speed_mhz = 40;
        profile.camera.as_mut().unwrap().xclk_hz = 0;
        assert!(profile.validate().is_err());
        profile.camera.as_mut().unwrap().xclk_hz = 16_000_000;
        profile.validate().unwrap();
        profile.camera.as_mut().unwrap().pins.sda = 11;
        assert!(profile.validate().is_err());
    }

    #[test]
    fn the_risc_v_board_is_a_distinct_profile_and_the_s3_rules_stay_its_own() {
        let c3 = builtin(C3_BOARD).unwrap();
        assert_eq!(c3.chip(), Ok(Chip::Esp32C3));
        assert_eq!(c3.minimum_flash_bytes, 4 * 1024 * 1024);
        assert!(c3.psram.is_none() && c3.camera.is_none());
        assert_eq!(
            architecture(Chip::Esp32C3).target,
            "riscv32imc-unknown-none-elf"
        );
        assert_eq!(architecture(Chip::Esp32S3).target, "xtensa-esp32s3-espidf");
        // 32 MiB exists on S3 modules only.
        let mut wide = c3.clone();
        wide.minimum_flash_bytes = 32 * 1024 * 1024;
        assert!(wide.validate().is_err());
        assert_eq!(DEFAULT_BOARD, "esp32s3");
        assert_eq!(
            serde_json::to_string(&Chip::Esp32C3).unwrap(),
            "\"esp32c3\""
        );
        assert_eq!(
            serde_json::to_string(&Chip::Esp32S3).unwrap(),
            "\"esp32s3\""
        );
    }
}
