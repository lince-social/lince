//! `bench/devices.json`: which enrolled device stands in which placement of the bench (Ailuros
//! 03 **Bind device**), read here so the file is a source family of its own (`bench-devices`) and
//! the first binding can be written whole through `Edit::Source` and undone like any edit.
//!
//! The schema is `lince.bench-devices/1`, written by `lince_ailuros::bench::Bindings`. This crate
//! cannot depend on that one, so this is an independent reader of the same rules, and the test
//! feeds it the bytes the binder writes:
//!
//! - exactly the fields `schema`, `bindings` and an optional `interfaces`, and nothing else;
//! - each binding names a placement, device, unit and Signal of plain text (not blank, no control
//!   character, at most 256 bytes), a kind of `camera`, a session counted from 1 and an optional
//!   retention of `nothing` or `consented`;
//! - a placement is bound once and a device stands in one placement;
//! - each interface names a placement and a content type of plain text, a kind, an age bound
//!   above zero and a frame of some size, once per placement;
//! - every bound placement states the interface it expects, of the bound kind.
//!
//! It names a unit and a Karma device, never a key, token or grant: access is decided locally.

use serde::Deserialize;

use crate::Error;

/// Where a project keeps its bound devices.
pub const PATH: &str = "bench/devices.json";
/// The schema this build reads.
pub const SCHEMA: &str = "lince.bench-devices/1";

/// What a bound device observes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A camera whose frames arrive as JPEG on a memory-only Signal stream.
    Camera,
}

/// Which observations of a session may be kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retention {
    /// Observations are shown and discarded.
    #[default]
    Nothing,
    /// Consented samples are kept with their timing as evidence.
    Consented,
}

/// One placement and the unit standing in it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub placement: String,
    pub device: String,
    pub unit: String,
    pub signal: String,
    pub kind: Kind,
    pub session: u32,
    #[serde(default)]
    pub retention: Retention,
}

/// What a placement expects of whatever unit stands in it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub placement: String,
    pub kind: Kind,
    pub content_type: String,
    pub max_age_ms: u64,
    pub max_frame: [u32; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    bindings: Vec<Binding>,
    #[serde(default)]
    interfaces: Vec<Interface>,
}

/// A valid `bench/devices.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Devices {
    pub bindings: Vec<Binding>,
    pub interfaces: Vec<Interface>,
}

fn plain(what: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().any(char::is_control) || value.len() > 256 {
        return Err(format!("a bench binding needs a {what} of plain text"));
    }
    Ok(())
}

/// Reads and validates `bytes` as `path`; every refusal names the file.
pub fn read(path: &str, bytes: &[u8]) -> Result<Devices, Error> {
    check(bytes).map_err(|why| Error::Refused(format!("{path}: {why}")))
}

fn check(bytes: &[u8]) -> Result<Devices, String> {
    let file: File = serde_json::from_slice(bytes)
        .map_err(|e| format!("not a bench device record: {e}"))?;
    if file.schema != SCHEMA {
        return Err(format!(
            "declares the schema {:?}; this build reads {SCHEMA}",
            file.schema
        ));
    }
    let mut bindings: Vec<Binding> = Vec::with_capacity(file.bindings.len());
    for binding in file.bindings {
        for (what, value) in [
            ("placement", &binding.placement),
            ("device", &binding.device),
            ("unit", &binding.unit),
            ("signal", &binding.signal),
        ] {
            plain(what, value)?;
        }
        if binding.session == 0 {
            return Err(format!(
                "placement {} has session 0; sessions are counted from 1",
                binding.placement
            ));
        }
        if bindings.iter().any(|b| b.placement == binding.placement) {
            return Err(format!(
                "binds placement {} twice; a placement holds one unit",
                binding.placement
            ));
        }
        if let Some(other) = bindings.iter().find(|b| b.device == binding.device) {
            return Err(format!(
                "binds device {} to placements {} and {}; a unit stands in one placement at a time",
                binding.device, other.placement, binding.placement
            ));
        }
        bindings.push(binding);
    }
    let mut interfaces: Vec<Interface> = Vec::with_capacity(file.interfaces.len());
    for interface in file.interfaces {
        plain("placement", &interface.placement)?;
        plain("content type", &interface.content_type)?;
        if interface.max_age_ms == 0 || interface.max_frame.contains(&0) {
            return Err(format!(
                "placement {} expects observations no older than 0 ms or frames of no size; \
                 nothing could meet it",
                interface.placement
            ));
        }
        if interfaces.iter().any(|i| i.placement == interface.placement) {
            return Err(format!(
                "states the interface of placement {} twice",
                interface.placement
            ));
        }
        interfaces.push(interface);
    }
    for binding in &bindings {
        match interfaces.iter().find(|i| i.placement == binding.placement) {
            Some(i) if i.kind == binding.kind => {}
            Some(_) => {
                return Err(format!(
                    "placement {} expects another kind of device than the one bound",
                    binding.placement
                ));
            }
            None => {
                return Err(format!(
                    "placement {} is bound and states no interface it expects",
                    binding.placement
                ));
            }
        }
    }
    bindings.sort_by(|a, b| a.placement.cmp(&b.placement));
    interfaces.sort_by(|a, b| a.placement.cmp(&b.placement));
    Ok(Devices {
        bindings,
        interfaces,
    })
}
