//! ESP32-S3 worker protocol. The host pins both inputs and sends their bytes
//! sealed. Checkpoints replay the input schedule to reconstruct both cores,
//! chip memory and peripherals without serializing emulator internals.
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path};

pub const METHOD: &str = "electronics.xtensa-esp32s3/1";
const MAX_FLASH: usize = 8 << 20;
const MAX_ROM: usize = 8 << 20;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slice {
    pub cycles: u64,
    pub adc1: u16,
    pub gpio3: bool,
    pub reset: bool,
    pub single: bool,
    pub breakpoint: Option<u32>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub device: u8,
    pub rom_length: usize,
    pub rom: String,
    pub flash: String,
    pub steps: Vec<Slice>,
    pub checkpoints: Vec<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Observation {
    pub checkpoint: String,
    pub cycles: u64,
    pub retired: u64,
    pub clock_hz: u64,
    pub pc: [u32; 2],
    pub registers: [[u32; 16]; 2],
    pub resets: u64,
    pub interrupts: u64,
    pub serial_bytes: usize,
    pub ram_hash: String,
    pub flash_hash: String,
    pub edges: Vec<(u64, u8, bool)>,
    pub dropped: u64,
    pub stop: String,
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}
fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    if !path.is_file() {
        return Err("Choose a local ROM ELF and merged flash file".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err("Expected a nonempty file of at most 8 MiB".into());
    }
    Ok(bytes)
}
impl Schedule {
    pub fn validate<'a>(&self, bytes: &'a [u8]) -> Result<(&'a [u8], &'a [u8]), String> {
        if !(1..=2).contains(&self.device)
            || self.steps.is_empty()
            || self.steps.len() > 32
            || self.checkpoints.len() != self.steps.len() - 1
            || self
                .steps
                .iter()
                .any(|s| s.cycles == 0 || s.cycles > 240_000_000 || s.adc1 > 4095)
            || self.steps.iter().map(|s| s.cycles).sum::<u64>() > 480_000_000
        {
            return Err("Use device 1 or 2, ADC12, up to 32 slices, 240M cycles per slice and 480M per session".into());
        }
        if self.rom_length > MAX_ROM || self.rom_length > bytes.len() {
            return Err("Invalid S3 ROM length".into());
        }
        let (rom, flash) = bytes.split_at(self.rom_length);
        if !rom.starts_with(b"\x7fELF\x01\x01")
            || rom.get(18..20) != Some(&[94, 0][..])
            || flash.len() > MAX_FLASH
            || flash.len() < 24
            || flash[0] != 0xe9
            || flash[12..14] != [9, 0]
        {
            return Err("Expected an Xtensa ROM ELF and an ESP32-S3 merged flash with the bootloader at offset zero".into());
        }
        if digest(rom) != self.rom || digest(flash) != self.flash {
            return Err("ROM or flash revision changed. Power-cycle explicitly.".into());
        }
        Ok((rom, flash))
    }
}

pub fn advance(
    rom: &Path,
    flash: &Path,
    device: u8,
    previous: Option<Schedule>,
    next: Slice,
    cancel: &lince_worker::Cancel,
) -> Result<(Schedule, Observation), String> {
    let mut bytes = read(rom, MAX_ROM)?;
    let image = read(flash, MAX_FLASH)?;
    let mut plan = previous.unwrap_or_else(|| Schedule {
        device,
        rom_length: bytes.len(),
        rom: digest(&bytes),
        flash: digest(&image),
        steps: vec![],
        checkpoints: vec![],
    });
    if plan.device != device {
        return Err("A checkpoint belongs to a different occurrence".into());
    }
    bytes.extend_from_slice(&image);
    plan.steps.push(next);
    plan.validate(&bytes)?;
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let observation: Observation =
        crate::firmware_mcu::invoke(scratch.path(), &bytes, METHOD, &plan, cancel)?;
    if cancel.is_cancelled()
        || observation.edges.len() > 512
        || blake3::Hash::from_hex(&observation.checkpoint).is_err()
        || observation.clock_hz == 0
    {
        return Err("Interrupted or invalid ESP32-S3 response".into());
    }
    plan.checkpoints.push(observation.checkpoint.clone());
    Ok((plan, observation))
}
