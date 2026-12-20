//! What an assembly needs. A requirement contains no transport address,
//! credentials, sightings, command, local permission or recording.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub placement: String,
    pub identity: String,
    pub port: String,
    pub capabilities: BTreeSet<String>,
    pub permitted: BTreeSet<String>,
    pub drivers: BTreeSet<String>,
    pub minimum_kbps: u64,
}

pub const OBSERVATIONS: &[&str] = &[
    "scalar",
    "frames",
    "counts",
    "temperature",
    "airflow",
    "inertial",
    "position",
    "velocity",
    "voltage",
    "current",
    "status",
    "range",
    "pressure",
    "audio",
];
pub const FUNCTIONS: &[&str] = &[
    "host",
    "controller",
    "storage",
    "display",
    "network",
    "sensor",
    "drive",
    "media",
    "graphics",
    "compute",
    "loop",
    "usb",
    "uart",
    "ethernet",
    "wifi",
    "riscv64",
    "x86_64",
    "aarch64",
];
pub fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}
pub fn validate(sockets: &[Requirement]) -> Result<(), String> {
    if sockets.len() > 1024 {
        return Err("Too many module sockets".into());
    }
    let mut placements = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut ports = BTreeSet::new();
    for s in sockets {
        if s.placement.trim() != s.placement
            || s.placement.is_empty()
            || s.placement.len() > 200
            || s.placement.chars().any(char::is_control)
            || !identifier(&s.identity)
            || !identifier(&s.port)
            || s.drivers.len() > 64
            || !s.drivers.iter().all(|v| identifier(v))
        {
            return Err("Name a placement, hardware identity, physical port and driver IDs using short labels".into());
        }
        if !placements.insert(&s.placement) || !ids.insert(&s.identity) || !ports.insert(&s.port) {
            return Err(format!(
                "Duplicate intended placement, unit or port at {}",
                s.placement
            ));
        }
        if s.capabilities.is_empty()
            || !s
                .capabilities
                .iter()
                .all(|v| FUNCTIONS.contains(&v.as_str()) || OBSERVATIONS.contains(&v.as_str()))
        {
            return Err(format!(
                "Choose a capability from {} or {}",
                FUNCTIONS.join(", "),
                OBSERVATIONS.join(", ")
            ));
        }
        if !s.permitted.is_subset(&s.capabilities)
            || !s
                .permitted
                .iter()
                .all(|v| OBSERVATIONS.contains(&v.as_str()))
        {
            return Err(format!(
                "{} may request only named observation capabilities",
                s.placement
            ));
        }
    }
    Ok(())
}
