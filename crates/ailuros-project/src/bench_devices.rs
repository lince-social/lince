use serde::Deserialize;

use crate::Error;

pub const PATH: &str = "bench/devices.json";
pub const SCHEMA: &str = "lince.bench-devices/2";
pub const SCHEMA_V1: &str = "lince.bench-devices/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Camera,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Profile {
    #[serde(rename = "usb-camera")]
    UsbCamera,
    #[serde(rename = "esp32c3")]
    Esp32C3,
    #[serde(rename = "esp32s3")]
    Esp32S3,
    #[serde(rename = "goouuu-esp32s3-cam-v1.5")]
    GoouuuEsp32S3Cam,
}

impl Profile {
    pub fn id(self) -> &'static str {
        match self {
            Profile::UsbCamera => "usb-camera",
            Profile::Esp32C3 => "esp32c3",
            Profile::Esp32S3 => "esp32s3",
            Profile::GoouuuEsp32S3Cam => "goouuu-esp32s3-cam-v1.5",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Profile::UsbCamera | Profile::GoouuuEsp32S3Cam => Kind::Camera,
            Profile::Esp32C3 | Profile::Esp32S3 => Kind::Scalar,
        }
    }

    pub fn on_workspace(self) -> bool {
        self == Profile::UsbCamera
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retention {
    #[default]
    Nothing,
    Consented,
}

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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub quantity: Quantity,
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub sent: String,
    pub curve: Vec<[f64; 2]>,
}

impl Eq for Correction {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub placement: String,
    pub profile: Profile,
    pub device: Option<String>,
    pub signal: Option<String>,
    pub camera: Option<String>,
    pub unit: String,
    pub installation: Option<(u64, usize)>,
    pub kind: Kind,
    pub session: u32,
    pub retention: Retention,
    pub correction: Option<Correction>,
}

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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub placement: String,
    pub kind: Kind,
    pub content_type: String,
    pub max_age_ms: u64,
    #[serde(default)]
    pub max_frame: Option<[u32; 2]>,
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
