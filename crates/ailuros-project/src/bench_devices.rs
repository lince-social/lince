//! `bench/devices.json`: which enrolled device stands in which placement of the bench (Ailuros
//! 03 **Bind device**), read here so the file is a source family of its own (`bench-devices`) and
//! the first binding can be written whole through `Edit::Source` and undone like any edit.
//!
//! The schemas are `lince.bench-devices/2` and the earlier `lince.bench-devices/1`, written by
//! `lince_ailuros::bench::Bindings`. This crate cannot depend on that one, so this is an
//! independent reader of the same rules, and the test feeds it the bytes the binder writes:
//!
//! - exactly the fields `schema`, `bindings` and an optional `interfaces`, and nothing else;
//! - each binding names a placement and unit of plain text (not blank, no control character, at
//!   most 256 bytes), a session counted from 1 and an optional retention of `nothing` or
//!   `consented`;
//! - a schema 2 binding names its profile: `usb-camera`, `esp32c3`, `esp32s3` or
//!   `goouuu-esp32s3-cam-v1.5`; a schema 1 binding names none and is the
//!   `goouuu-esp32s3-cam-v1.5` migration case;
//! - the profile decides the rest: a `usb-camera` names its `camera` as the computer running the
//!   Workspace lists it and no `device` or `signal`; every other profile names its Karma `device`
//!   and `signal` and no `camera`; each named one is plain text;
//! - the kind is the profile's: `camera` for `usb-camera` and `goouuu-esp32s3-cam-v1.5`, `scalar`
//!   for `esp32c3` and `esp32s3`;
//! - a placement is bound once, and a device stands in one placement (bindings without a device
//!   are not compared);
//! - each interface names a placement and a content type of plain text, a kind and an age bound
//!   above zero, once per placement; a camera states its largest frame, of some size, and a
//!   scalar states none;
//! - every bound placement states the interface it expects, of the bound kind.
//!
//! It names a unit and a Karma device, never a key, token or grant: access is decided locally.

use serde::Deserialize;

use crate::Error;

/// Where a project keeps its bound devices.
pub const PATH: &str = "bench/devices.json";
/// The schema the binder writes, read with [`SCHEMA_V1`].
pub const SCHEMA: &str = "lince.bench-devices/2";
/// The schema written before bindings named a profile.
pub const SCHEMA_V1: &str = "lince.bench-devices/1";

/// What a bound device observes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A camera: frames.
    Camera,
    /// A sensor head: one decimal reading per observation.
    Scalar,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
            Kind::Scalar => "scalar",
        }
    }
}

/// The device profile a person selected when binding a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Profile {
    /// A purchased USB camera attached to the computer running the Workspace.
    #[serde(rename = "usb-camera")]
    UsbCamera,
    /// The ESP32-C3 scalar head.
    #[serde(rename = "esp32c3")]
    Esp32C3,
    /// The ESP32-S3 scalar board, a migration case.
    #[serde(rename = "esp32s3")]
    Esp32S3,
    /// The ESP32-S3 camera board, a migration case and every schema 1 binding.
    #[serde(rename = "goouuu-esp32s3-cam-v1.5")]
    GoouuuEsp32S3Cam,
}

impl Profile {
    /// The profile as the record names it.
    pub fn id(self) -> &'static str {
        match self {
            Profile::UsbCamera => "usb-camera",
            Profile::Esp32C3 => "esp32c3",
            Profile::Esp32S3 => "esp32s3",
            Profile::GoouuuEsp32S3Cam => "goouuu-esp32s3-cam-v1.5",
        }
    }

    /// What a unit of this profile observes.
    pub fn kind(self) -> Kind {
        match self {
            Profile::UsbCamera | Profile::GoouuuEsp32S3Cam => Kind::Camera,
            Profile::Esp32C3 | Profile::Esp32S3 => Kind::Scalar,
        }
    }

    /// Whether the unit is a camera of the computer running the Workspace, named by `camera`,
    /// rather than a microcontroller named by its Karma `device` and `signal`.
    pub fn on_workspace(self) -> bool {
        self == Profile::UsbCamera
    }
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub placement: String,
    /// The selected profile; `goouuu-esp32s3-cam-v1.5` for a schema 1 binding.
    pub profile: Profile,
    /// The Karma device a microcontroller was enrolled as.
    pub device: Option<String>,
    /// The Signal the microcontroller publishes to.
    pub signal: Option<String>,
    /// A USB camera's name, as the computer running the Workspace lists it.
    pub camera: Option<String>,
    pub unit: String,
    pub kind: Kind,
    pub session: u32,
    pub retention: Retention,
}

/// A binding as either schema stores it: schema 1 names no profile.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    placement: String,
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    signal: Option<String>,
    #[serde(default)]
    camera: Option<String>,
    unit: String,
    kind: Kind,
    session: u32,
    #[serde(default)]
    retention: Retention,
}

/// What a placement expects of whatever unit stands in it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub placement: String,
    pub kind: Kind,
    pub content_type: String,
    pub max_age_ms: u64,
    /// The largest frame a camera may deliver, width and height in pixels; `None` for a scalar.
    #[serde(default)]
    pub max_frame: Option<[u32; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    bindings: Vec<Stored>,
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
    if file.schema != SCHEMA && file.schema != SCHEMA_V1 {
        return Err(format!(
            "declares the schema {:?}; this build reads {SCHEMA} and {SCHEMA_V1}",
            file.schema
        ));
    }
    let mut bindings: Vec<Binding> = Vec::with_capacity(file.bindings.len());
    for stored in file.bindings {
        let binding = checked(stored, file.schema == SCHEMA_V1)?;
        if bindings.iter().any(|b| b.placement == binding.placement) {
            return Err(format!(
                "binds placement {} twice; a placement holds one unit",
                binding.placement
            ));
        }
        if let Some(device) = &binding.device
            && let Some(other) = bindings.iter().find(|b| b.device.as_ref() == Some(device))
        {
            return Err(format!(
                "binds device {device} to placements {} and {}; a unit stands in one placement \
                 at a time",
                other.placement, binding.placement
            ));
        }
        bindings.push(binding);
    }
    let mut interfaces: Vec<Interface> = Vec::with_capacity(file.interfaces.len());
    for interface in file.interfaces {
        plain("placement", &interface.placement)?;
        plain("content type", &interface.content_type)?;
        if interface.max_age_ms == 0 || interface.max_frame.is_some_and(|f| f.contains(&0)) {
            return Err(format!(
                "placement {} expects observations no older than 0 ms or frames of no size; \
                 nothing could meet it",
                interface.placement
            ));
        }
        match (interface.kind, interface.max_frame) {
            (Kind::Camera, Some(_)) | (Kind::Scalar, None) => {}
            (Kind::Camera, None) => {
                return Err(format!(
                    "placement {} expects a camera and states no largest frame",
                    interface.placement
                ));
            }
            (Kind::Scalar, Some(_)) => {
                return Err(format!(
                    "placement {} expects scalar readings and states a frame size",
                    interface.placement
                ));
            }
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

/// The stored binding checked against its profile: a profile is required from schema 2 and absent
/// from schema 1, where it is the camera board's migration case.
fn checked(stored: Stored, schema_1: bool) -> Result<Binding, String> {
    let placement = stored.placement;
    plain("placement", &placement)?;
    plain("unit", &stored.unit)?;
    let profile = match (stored.profile, schema_1) {
        (Some(_), true) => {
            return Err(format!(
                "placement {placement} names a profile, which schema {SCHEMA_V1} does not have"
            ));
        }
        (None, true) => Profile::GoouuuEsp32S3Cam,
        (Some(profile), false) => profile,
        (None, false) => {
            return Err(format!("placement {placement} names no device profile"));
        }
    };
    if stored.session == 0 {
        return Err(format!(
            "placement {placement} has session 0; sessions are counted from 1"
        ));
    }
    if stored.kind != profile.kind() {
        return Err(format!(
            "placement {placement} binds a {} as a {}; that profile observes a {}",
            profile.id(),
            stored.kind.name(),
            profile.kind().name()
        ));
    }
    match (
        profile.on_workspace(),
        &stored.camera,
        &stored.device,
        &stored.signal,
    ) {
        (true, Some(camera), None, None) => plain("camera name", camera)?,
        (false, None, Some(device), Some(signal)) => {
            plain("device", device)?;
            plain("signal", signal)?;
        }
        (true, ..) => {
            return Err(format!(
                "placement {placement} binds a camera of the computer running the Workspace, \
                 which names its camera and no Karma device or Signal"
            ));
        }
        (false, ..) => {
            return Err(format!(
                "placement {placement} binds a microcontroller, which names its Karma device and \
                 Signal and no camera of the computer running the Workspace"
            ));
        }
    }
    Ok(Binding {
        placement,
        profile,
        device: stored.device,
        signal: stored.signal,
        camera: stored.camera,
        unit: stored.unit,
        kind: stored.kind,
        session: stored.session,
        retention: stored.retention,
    })
}
