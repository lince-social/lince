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
//! - every bound placement states the interface it expects, of the bound kind;
//! - an interface may state what it measures (Ailuros 16): `frames` for a camera; `counts`,
//!   `temperature`, `airflow` or `inertial` for a scalar head; temperature in `K` or `°C`, airflow
//!   in `m³/s` or `L/min`, counts in any plain unit or none, frames and inertial in none;
//! - a binding may carry the correction curve of its unit: a plain sent unit and at least two
//!   finite `[sent, corrected]` points, the sent values strictly increasing, and only where the
//!   placement measures counts, temperature or airflow;
//! - a lens may be kept with a camera unit (Ailuros 16), once per unit: a revision from 1,
//!   positive finite focal lengths, a finite principal point and distortion, a frame of some
//!   size;
//! - a camera-to-base pose may be selected for an installation, once per placement: its unit,
//!   the installation's first instant and the lens revision, each from 1, the mounting frame and
//!   the pose as finite rigid poses and, when verified, at least three finite points within a
//!   positive tolerance.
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

/// What a placement's observations measure (Ailuros 16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quantity {
    Frames,
    Counts,
    Temperature,
    Airflow,
    Inertial,
}

impl Quantity {
    fn name(self) -> &'static str {
        match self {
            Quantity::Frames => "frames",
            Quantity::Counts => "counts",
            Quantity::Temperature => "temperature",
            Quantity::Airflow => "airflow",
            Quantity::Inertial => "inertial",
        }
    }
}

/// The quantity a placement measures and the unit its readings are stated in.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub quantity: Quantity,
    #[serde(default)]
    pub unit: Option<String>,
}

/// The curve that turns a unit's decimal, sent in `sent`, into the placement's unit.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub sent: String,
    pub curve: Vec<[f64; 2]>,
}

// Every point is checked finite before a curve is returned, so equality on one is reflexive.
impl Eq for Correction {}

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
    /// Installation start and preceding interval count at this placement.
    pub installation: Option<(u64, usize)>,
    pub kind: Kind,
    pub session: u32,
    pub retention: Retention,
    /// The unit's correction curve, when it sends in another unit than the placement's.
    pub correction: Option<Correction>,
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
    #[serde(default)]
    installation: Option<(u64, usize)>,
    kind: Kind,
    session: u32,
    #[serde(default)]
    retention: Retention,
    #[serde(default)]
    correction: Option<Correction>,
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
    /// What the placement measures, once stated.
    #[serde(default)]
    pub measure: Option<Measure>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    bindings: Vec<Stored>,
    #[serde(default)]
    retired: std::collections::BTreeMap<String,u32>,
    #[serde(default)]
    interfaces: Vec<Interface>,
    #[serde(default)]
    lenses: Vec<KeptLens>,
    #[serde(default)]
    poses: Vec<SelectedPose>,
}

/// The lens kept with a camera unit (Ailuros 16).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeptLens {
    unit: String,
    revision: u32,
    lens: Lens,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lens {
    focal: [f64; 2],
    centre: [f64; 2],
    at: [u32; 2],
    distortion: [f64; 2],
}

/// The camera-to-base pose selected for one installation (Ailuros 16).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedPose {
    placement: String,
    unit: String,
    installed_from: u64,
    lens_revision: u32,
    mount: Rigid,
    camera: Rigid,
    #[serde(default)]
    verified: Option<Verified>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rigid {
    at_m: [f64; 3],
    rotation: [f64; 4],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verified {
    points_m: Vec<[f64; 3]>,
    worst_px: f64,
    worst_mm: f64,
    tolerance_mm: f64,
}

/// Whether the kept lenses and selected poses are whole, each named once.
fn sensing(lenses: &[KeptLens], poses: &[SelectedPose]) -> Result<(), String> {
    for (i, kept) in lenses.iter().enumerate() {
        plain("lens unit", &kept.unit)?;
        let l = &kept.lens;
        if kept.revision == 0
            || l.focal.iter().any(|f| !f.is_finite() || *f <= 0.0)
            || l.centre.iter().chain(&l.distortion).any(|v| !v.is_finite())
            || l.at.contains(&0)
        {
            return Err(format!("the lens kept with {} is no usable lens", kept.unit));
        }
        if lenses[..i].iter().any(|o| o.unit == kept.unit) {
            return Err(format!("two lenses are kept with {}", kept.unit));
        }
    }
    for (i, pose) in poses.iter().enumerate() {
        plain("pose placement", &pose.placement)?;
        plain("pose unit", &pose.unit)?;
        let rigid = |r: &Rigid| {
            r.at_m.iter().chain(&r.rotation).all(|v| v.is_finite())
                && (r.rotation.iter().map(|q| q * q).sum::<f64>().sqrt() - 1.0).abs() <= 1e-6
        };
        let verified = pose.verified.as_ref().is_none_or(|v| {
            v.points_m.len() >= 3
                && v.points_m
                    .iter()
                    .flatten()
                    .chain([&v.worst_px, &v.worst_mm])
                    .all(|x| x.is_finite())
                && v.tolerance_mm.is_finite()
                && v.tolerance_mm > 0.0
                && v.worst_mm <= v.tolerance_mm
        });
        if pose.installed_from == 0
            || pose.lens_revision == 0
            || !rigid(&pose.mount)
            || !rigid(&pose.camera)
            || !verified
        {
            return Err(format!(
                "the camera-to-base pose selected at {} is incomplete",
                pose.placement
            ));
        }
        if poses[..i].iter().any(|o| o.placement == pose.placement) {
            return Err(format!("two poses are selected at {}", pose.placement));
        }
    }
    Ok(())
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
    for (placement, n) in &file.retired {
        plain("retired placement", placement)?;
        if *n == 0 || bindings.iter().any(|b| &b.placement == placement && b.session <= *n) {
            return Err(format!("reused retired session at {placement}"));
        }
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
        if let Some(measure) = &interface.measure {
            measured(interface.kind, measure)
                .map_err(|why| format!("placement {}: {why}", interface.placement))?;
        }
        interfaces.push(interface);
    }
    for binding in &bindings {
        let measured = interfaces
            .iter()
            .find(|i| i.placement == binding.placement)
            .and_then(|i| i.measure.as_ref())
            .map_or(Quantity::Counts, |m| m.quantity);
        if binding.correction.is_some()
            && !matches!(
                measured,
                Quantity::Counts | Quantity::Temperature | Quantity::Airflow
            )
        {
            return Err(format!(
                "placement {} corrects {} readings, which take no correction curve",
                binding.placement,
                measured.name()
            ));
        }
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
    sensing(&file.lenses, &file.poses)?;
    Ok(Devices {
        bindings,
        interfaces,
    })
}

/// Whether a placement of `kind` can measure `measure`, in a unit of its quantity.
fn measured(kind: Kind, measure: &Measure) -> Result<(), String> {
    let camera = measure.quantity == Quantity::Frames;
    if camera != (kind == Kind::Camera) {
        return Err(format!(
            "a {} placement cannot measure {}",
            kind.name(),
            measure.quantity.name()
        ));
    }
    let units: &[&str] = match measure.quantity {
        Quantity::Temperature => &["K", "°C"],
        Quantity::Airflow => &["m³/s", "L/min"],
        Quantity::Frames | Quantity::Inertial | Quantity::Counts => &[],
    };
    match (measure.quantity, measure.unit.as_deref()) {
        (Quantity::Counts, Some(unit)) => plain("unit", unit),
        (Quantity::Counts | Quantity::Frames | Quantity::Inertial, None) => Ok(()),
        (_, Some(unit)) if units.contains(&unit) => Ok(()),
        (quantity, unit) => Err(format!(
            "{} cannot be stated in {}",
            quantity.name(),
            unit.unwrap_or("no unit")
        )),
    }
}

/// Whether a unit's correction curve can correct anything.
fn curve(correction: &Correction) -> Result<(), String> {
    plain("sent unit", &correction.sent)?;
    if correction.curve.len() < 2
        || correction.curve.iter().flatten().any(|v| !v.is_finite())
        || correction.curve.windows(2).any(|w| w[1][0] <= w[0][0])
    {
        return Err(
            "a correction curve needs at least two finite points, sent values strictly increasing"
                .into(),
        );
    }
    Ok(())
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
    if let Some(correction) = &stored.correction {
        curve(correction).map_err(|why| format!("placement {placement}: {why}"))?;
    }
    Ok(Binding {
        placement,
        profile,
        device: stored.device,
        signal: stored.signal,
        camera: stored.camera,
        unit: stored.unit,
        installation: stored.installation,
        kind: stored.kind,
        session: stored.session,
        retention: stored.retention,
        correction: stored.correction,
    })
}
