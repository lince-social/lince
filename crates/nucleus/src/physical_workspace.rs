use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, to_vec};
use sha2::{Digest, Sha256};

use crate::{canvas::Pose, json::lowercase_hex};

mod devices;
mod geometry;
mod observations;
pub mod replay;
mod requests;

pub const MAX_DEVICES: usize = 16;
pub const MAX_SURFACES: usize = 32;
pub const MAX_OBSERVATIONS: usize = 64;
pub const MAX_REQUESTS: usize = 32;
pub const MAX_RUNNING: usize = 4;
pub const MAX_AGE_MS: u64 = 5_000;
const MAX_SNAPSHOT_BYTES: usize = 64 * 1024;
const MIN_SELECTION_CONFIDENCE: f64 = 0.8;

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
}

pub fn revision(value: &Value) -> Result<String, String> {
    let bytes = to_vec(value).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err("The source snapshot exceeds 64 KiB.".into());
    }
    Ok(lowercase_hex(&Sha256::digest(bytes)))
}

fn text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= limit
        && !value.chars().any(|c| c.is_control() && c != '\n')
}

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match the published variants"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceKind {
    Camera,
    Projector,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub resolution: [u32; 2],
}

impl Device {
    pub fn valid(&self) -> bool {
        let [width, height] = self.resolution;
        valid_id(&self.id)
            && text(&self.name, 128)
            && self.resolution.iter().all(|v| (1..=8192).contains(v))
            && u64::from(width) * u64::from(height) <= 16_777_216
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quad(
    pub [[f64; 2]; 4],
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub id: String,
    pub name: String,
    pub workspace: u64,
    pub projector: String,
    pub camera: Option<String>,
    pub physical_pose_meters: Pose,
    pub size_meters: [f64; 2],
    pub calibration_revision: u64,
    pub projector_quad: Quad,
    pub camera_quad: Quad,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub devices: Vec<Device>,
    pub surfaces: Vec<Surface>,
}

impl Configuration {
    pub fn validate(&self) -> Result<(), String> {
        if self.devices.len() > MAX_DEVICES || self.surfaces.len() > MAX_SURFACES {
            return Err("An installation supports sixteen devices and thirty-two surfaces.".into());
        }
        let mut devices = BTreeMap::new();
        for device in &self.devices {
            if !device.valid() || devices.insert(device.id.as_str(), device.kind).is_some() {
                return Err("Invalid or duplicate device.".into());
            }
        }
        let mut ids = BTreeSet::new();
        for surface in &self.surfaces {
            if !surface.valid()
                || !ids.insert(&surface.id)
                || devices.get(surface.projector.as_str()) != Some(&DeviceKind::Projector)
                || surface
                    .camera
                    .as_deref()
                    .is_some_and(|id| devices.get(id) != Some(&DeviceKind::Camera))
            {
                return Err("Invalid surface, duplicate ID or mismatched device.".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub session: String,
    pub capture_enabled: bool,
    sequence: u64,
    time_ms: u64,
}

impl Connection {
    pub fn next_sequence(&self) -> Option<u64> {
        self.sequence.checked_add(1)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub id: String,
    pub device: String,
    pub session: String,
    pub sequence: u64,
    pub captured_ms: u64,
    pub surface: String,
    pub calibration_revision: u64,
    pub confidence: f64,
    pub media: Option<String>,
    pub projected_content: bool,
}

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match the published variants"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Begin,
    Update,
    End,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interaction {
    pub evidence: Evidence,
    pub pointer: String,
    pub phase: Phase,
    pub camera_normalized: [f64; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pointer {
    pub surface: String,
    pub device: String,
    pub session: String,
    pub calibration_revision: u64,
    pub local: [f64; 2],
    pub updated_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub organ: String,
    pub record: String,
    pub revision: String,
}

impl Target {
    pub fn valid(&self) -> bool {
        valid_id(&self.organ) && valid_id(&self.record) && valid_id(&self.revision)
    }
}

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match the published variants"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Queued,
    Running,
    Waiting,
    Completed,
    Canceled,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub surface: String,
    pub user: String,
    pub target: Target,
    pub observations: Vec<String>,
    pub prompt: String,
    pub status: Status,
    pub calibration_revision: u64,
    pub result: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub pointer: String,
    pub surface: String,
    pub local: [f64; 2],
}

#[derive(Clone, Debug)]
pub struct Runtime {
    pub configuration: Configuration,
    pub connections: BTreeMap<String, Connection>,
    pub observations: BTreeMap<String, Evidence>,
    pub pointers: BTreeMap<String, Pointer>,
    pub requests: BTreeMap<String, Request>,
    pub blanked: bool,
    clock_ms: u64,
}

#[cfg(test)]
mod tests;
