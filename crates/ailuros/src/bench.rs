use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Result;
use crate::sensing::{KeptLens, Lens, SelectedPose, Verified};

pub const PATH: &str = "bench/devices.json";
pub const SCHEMA: &str = "lince.bench-devices/2";
pub const SCHEMA_V1: &str = "lince.bench-devices/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Camera,
    Scalar,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
            Kind::Scalar => "scalar",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Workspace,
    Controller,
}

impl Host {
    pub fn describe(self) -> &'static str {
        match self {
            Host::Workspace => "attached to the computer running the Workspace",
            Host::Controller => "a microcontroller of its own, publishing to its Karma Signal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    pub const ALL: [Profile; 4] = [
        Profile::UsbCamera,
        Profile::Esp32C3,
        Profile::Esp32S3,
        Profile::GoouuuEsp32S3Cam,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Profile::UsbCamera => "usb-camera",
            Profile::Esp32C3 => "esp32c3",
            Profile::Esp32S3 => "esp32s3",
            Profile::GoouuuEsp32S3Cam => "goouuu-esp32s3-cam-v1.5",
        }
    }

    pub fn parse(id: &str) -> Result<Profile> {
        Profile::ALL
            .into_iter()
            .find(|p| p.id() == id)
            .ok_or_else(|| {
                format!(
                    "{id:?} is no device profile; choose one of {}",
                    Profile::ALL.map(Profile::id).join(", ")
                )
            })
    }

    pub fn name(self) -> &'static str {
        match self {
            Profile::UsbCamera => "purchased USB camera",
            Profile::Esp32C3 => "ESP32-C3 RISC-V scalar head",
            Profile::Esp32S3 => "ESP32-S3 (migration case)",
            Profile::GoouuuEsp32S3Cam => "Goouuu ESP32-S3-CAM v1.5 (migration case)",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Profile::UsbCamera | Profile::GoouuuEsp32S3Cam => Kind::Camera,
            Profile::Esp32C3 | Profile::Esp32S3 => Kind::Scalar,
        }
    }

    pub fn host(self) -> Host {
        match self {
            Profile::UsbCamera => Host::Workspace,
            Profile::Esp32C3 | Profile::Esp32S3 | Profile::GoouuuEsp32S3Cam => Host::Controller,
        }
    }

    pub fn migration(self) -> bool {
        matches!(self, Profile::Esp32S3 | Profile::GoouuuEsp32S3Cam)
    }

    pub fn reading_unit(self) -> Option<&'static str> {
        match self {
            Profile::Esp32C3 => Some("ADC counts (12-bit, 0–4095, uncalibrated)"),
            Profile::Esp32S3 => Some("the decimal configured on the device, no unit stated"),
            Profile::UsbCamera | Profile::GoouuuEsp32S3Cam => None,
        }
    }

    pub fn board(self) -> Option<&'static str> {
        match self.host() {
            Host::Workspace => None,
            Host::Controller => Some(self.id()),
        }
    }

    pub fn line(self) -> String {
        let observes = match self.kind() {
            Kind::Camera => "frames",
            Kind::Scalar => "decimal readings",
        };
        format!("{} · {observes} · {}", self.name(), self.host().describe())
    }

    pub fn left_behind(from: Profile, to: Profile) -> Option<String> {
        (from.migration() && !to.migration()).then(|| {
            format!(
                "The {} is a migration case: its pins (board profile {}), its firmware images and \
                 its Karma access stay with it and were not transferred to the {}",
                from.name(),
                from.id(),
                to.name()
            )
        })
    }

    pub fn admit(self, candidate: &Candidate) -> Result<Kind> {
        match (self.host(), candidate) {
            (Host::Workspace, Candidate::Workspace(camera)) => {
                named("camera name", &camera.name)?;
                Ok(Kind::Camera)
            }
            (Host::Workspace, Candidate::Karma(device)) => Err(format!(
                "{} is a Karma device, a microcontroller publishing to Signal {}. A {} is \
                 attached to the computer running the Workspace and is no Karma device: add it \
                 from this computer's cameras",
                device.name,
                device.signal,
                self.name()
            )),
            (Host::Controller, Candidate::Workspace(camera)) => Err(format!(
                "{} is a camera of the computer running the Workspace. The {} is a \
                 microcontroller of its own that publishes to a Karma Signal: enroll it in Karma \
                 Castle and add that device",
                camera.name,
                self.name()
            )),
            (Host::Controller, Candidate::Karma(device)) => match self.kind() {
                Kind::Camera => device.camera(),
                Kind::Scalar => device.scalar(self),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub placement: String,
    pub kind: Kind,
    pub content_type: String,
    pub max_age_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_frame: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<Measure>,
}

impl Interface {
    pub fn measure(&self) -> Measure {
        self.measure.clone().unwrap_or(Measure {
            quantity: match self.kind {
                Kind::Camera => Quantity::Frames,
                Kind::Scalar => Quantity::Counts,
            },
            unit: None,
        })
    }

    pub const CAMERA_MAX_AGE_MS: u64 = 100;
    pub const CAMERA_MAX_FRAME: [u32; 2] = [1920, 1080];
    pub const SCALAR_MAX_AGE_MS: u64 = 2_000;

    pub fn expected(placement: &str, kind: Kind) -> Interface {
        match kind {
            Kind::Camera => Interface {
                placement: placement.to_owned(),
                kind,
                content_type: "image/jpeg".into(),
                max_age_ms: Interface::CAMERA_MAX_AGE_MS,
                max_frame: Some(Interface::CAMERA_MAX_FRAME),
                measure: None,
            },
            Kind::Scalar => Interface {
                placement: placement.to_owned(),
                kind,
                content_type: "text/decimal".into(),
                max_age_ms: Interface::SCALAR_MAX_AGE_MS,
                max_frame: None,
                measure: None,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrolled {
    pub device: String,
    pub signal: String,
    pub key_epoch: i64,
    pub enabled: bool,
    pub expired: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    pub device_ns: u64,
    pub monotonic_ns: u64,
    pub offset_ns: i64,
    pub drift_ppm: f64,
    pub error_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample<'a> {
    pub signer: Option<(&'a str, i64)>,
    pub sequence: u64,
    pub captured_at_ms: i64,
    pub content_type: &'a str,
    pub bytes: &'a [u8],
    pub timing: Option<Timing>,
    pub age_ns: u64,
    pub verdict: &'a str,
    pub calibration: Option<&'a str>,
    pub raw: Option<&'a Raw>,
}

pub fn validity(timing: &Timing, max_age_ms: u64) -> [u64; 2] {
    let from = timing.monotonic_ns.saturating_sub(timing.error_ns);
    let span = timing
        .error_ns
        .saturating_mul(2)
        .saturating_add(max_age_ms.saturating_mul(1_000_000));
    [from, from.saturating_add(span)]
}

#[derive(Serialize)]
struct Record<'a> {
    schema: &'static str,
    placement: &'a str,
    unit: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key_epoch: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signal: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera: Option<&'a str>,
    session: u32,
    sequence: u64,
    captured_at_ms: i64,
    content_type: &'a str,
    file: &'a str,
    bytes: usize,
    sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    receiver: Option<Timing>,
    age_ns: u64,
    max_age_ms: u64,
    verdict: &'a str,
    retention: Retention,
    #[serde(skip_serializing_if = "Option::is_none")]
    calibration: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    validity_ns: Option<[u64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw: Option<&'a Raw>,
}

pub const SAMPLE_SCHEMA: &str = "lince.bench-sample/2";
pub const SAMPLE_SCHEMA_V1: &str = "lince.bench-sample/1";

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptSample {
    pub schema: String,
    pub placement: String,
    pub unit: String,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub key_epoch: Option<i64>,
    #[serde(default)]
    pub signal: Option<String>,
    #[serde(default)]
    pub camera: Option<String>,
    pub session: u32,
    pub sequence: u64,
    pub captured_at_ms: i64,
    pub content_type: String,
    pub file: String,
    pub bytes: usize,
    pub sha256: String,
    #[serde(default)]
    pub receiver: Option<Timing>,
    pub age_ns: u64,
    pub max_age_ms: u64,
    pub verdict: String,
    pub retention: Retention,
    #[serde(default)]
    pub calibration: Option<String>,
    #[serde(default)]
    pub validity_ns: Option<[u64; 2]>,
    #[serde(default)]
    pub raw: Option<Raw>,
}

impl KeptSample {
    pub fn read(bytes: &[u8]) -> Result<KeptSample> {
        let kept: KeptSample = serde_json::from_slice(bytes)
            .map_err(|e| format!("A kept sample's timing record does not read: {e}"))?;
        if kept.schema != SAMPLE_SCHEMA && kept.schema != SAMPLE_SCHEMA_V1 {
            return Err(format!(
                "A kept sample's timing record declares {:?}; this build reads {SAMPLE_SCHEMA} \
                 and {SAMPLE_SCHEMA_V1}",
                kept.schema
            ));
        }
        let signed = (&kept.device, kept.key_epoch, &kept.signal, &kept.camera);
        match signed {
            (Some(_), Some(_), Some(_), None) => {}
            (None, None, None, Some(_)) if kept.schema == SAMPLE_SCHEMA => {}
            _ => {
                return Err(
                    "A kept sample names either its signing device, key epoch and Signal, or the \
                     USB camera that took it"
                        .into(),
                );
            }
        }
        Ok(kept)
    }

    pub fn check(&self, body: &[u8]) -> Result<()> {
        let digest: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        if body.len() != self.bytes || digest != self.sha256 {
            return Err(format!(
                "{} is not the sample its record kept: {} byte(s) with SHA-256 {digest}, and the \
                 record states {} byte(s) with SHA-256 {}",
                self.file,
                body.len(),
                self.bytes,
                self.sha256
            ));
        }
        Ok(())
    }

    pub fn folder(placement: &str, session: u32) -> String {
        format!("evidence/bench/{}/session-{session}", placement.replace('/', "."))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retention {
    #[default]
    Nothing,
    Consented,
}

impl Retention {
    pub fn describe(self) -> &'static str {
        match self {
            Retention::Nothing => {
                "retain nothing · observations are shown and discarded until you choose to keep them"
            }
            Retention::Consented => {
                "retain consented samples · a sample you consent to is kept with its timing as \
                 evidence"
            }
        }
    }
}

impl Binding {
    pub fn resolve(&self, found: Option<&Enrolled>) -> Result<i64> {
        let (Some(device), Some(signal)) = (self.device.as_deref(), self.signal.as_deref()) else {
            return Err(format!(
                "{} is a {} {}: it is no Karma device, so it has no enrolment to resolve",
                self.unit,
                self.profile.name(),
                Host::Workspace.describe()
            ));
        };
        let Some(found) = found.filter(|f| f.device == device) else {
            return Err(format!(
                "Device {device} ({}) is not enrolled in this Cell, so the binding cannot resolve \
                 here. Enroll a unit in Karma Castle and bind it to this placement",
                self.unit
            ));
        };
        if found.signal != signal {
            return Err(format!(
                "{} now publishes to Signal {}, not the bound {signal}; bind it again",
                self.unit, found.signal
            ));
        }
        if !found.enabled {
            return Err(format!(
                "{}'s access is disabled in Karma; enabling it is Karma Castle's own action",
                self.unit
            ));
        }
        if found.expired {
            return Err(format!("{}'s access has expired in Karma", self.unit));
        }
        Ok(found.key_epoch)
    }

    pub fn source(&self, device: Option<&str>, key_epoch: i64, resolved_epoch: i64) -> Result<()> {
        let Some(bound) = self.device.as_deref() else {
            return Err(format!(
                "{} is {}, and no signed frame is one of its observations",
                self.unit,
                Host::Workspace.describe()
            ));
        };
        match device {
            None => Err(
                "the frame names no enrolled device, so it is not an observation of the bound unit"
                    .into(),
            ),
            Some(device) if device != bound => Err(format!(
                "the frame comes from device {device}, not the bound unit {} ({bound})",
                self.unit
            )),
            Some(_) if key_epoch != resolved_epoch => Err(format!(
                "the frame is signed under key epoch {key_epoch}, and {} resolved to epoch \
                 {resolved_epoch}",
                self.unit
            )),
            Some(_) => Ok(()),
        }
    }

    pub fn source_line(&self) -> String {
        match (&self.camera, &self.device, &self.signal) {
            (Some(camera), _, _) => format!(
                "{} · camera {camera:?} {} · no Karma device",
                self.profile.name(),
                Host::Workspace.describe()
            ),
            (None, Some(device), Some(signal)) => format!(
                "{} · Karma device {device} · {} on Signal {signal}",
                self.profile.name(),
                self.kind.name()
            ),
            _ => format!("{} · no source", self.profile.name()),
        }
    }

    pub fn host(&self) -> Host {
        self.profile.host()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub placement: String,
    pub profile: Profile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<(u64, usize)>,
    pub kind: Kind,
    pub session: u32,
    #[serde(default)]
    pub retention: Retention,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

impl Stored {
    fn binding(self, schema: &str) -> Result<Binding> {
        let profile = match (self.profile, schema == SCHEMA_V1) {
            (Some(_), true) => {
                return Err(format!(
                    "placement {} names a profile, which schema {SCHEMA_V1} does not have",
                    self.placement
                ));
            }
            (None, true) => Profile::GoouuuEsp32S3Cam,
            (Some(profile), false) => profile,
            (None, false) => {
                return Err(format!("placement {} names no device profile", self.placement));
            }
        };
        let binding = Binding {
            placement: self.placement,
            profile,
            device: self.device,
            signal: self.signal,
            camera: self.camera,
            unit: self.unit,
            installation: self.installation,
            kind: self.kind,
            session: self.session,
            retention: self.retention,
            correction: self.correction,
        };
        binding.check()?;
        Ok(binding)
    }
}

impl Binding {
    fn check(&self) -> Result<()> {
        named("placement", &self.placement)?;
        named("unit", &self.unit)?;
        if self.session == 0 {
            return Err(format!(
                "placement {} has session 0; sessions are counted from 1",
                self.placement
            ));
        }
        if self.kind != self.profile.kind() {
            return Err(format!(
                "placement {} binds a {} as a {}; that profile observes a {}",
                self.placement,
                self.profile.id(),
                self.kind.name(),
                self.profile.kind().name()
            ));
        }
        if let Some(correction) = &self.correction {
            if self.kind == Kind::Camera {
                return Err(format!(
                    "placement {} corrects a camera's frames; a correction curve is a sensor \
                     head's",
                    self.placement
                ));
            }
            correction
                .check()
                .map_err(|why| format!("placement {}: {why}", self.placement))?;
        }
        match (self.profile.host(), &self.camera, &self.device, &self.signal) {
            (Host::Workspace, Some(camera), None, None) => named("camera name", camera),
            (Host::Controller, None, Some(device), Some(signal)) => {
                named("device", device)?;
                named("signal", signal)
            }
            (Host::Workspace, ..) => Err(format!(
                "placement {} binds a camera of the computer running the Workspace, which names \
                 its camera and no Karma device or Signal",
                self.placement
            )),
            (Host::Controller, ..) => Err(format!(
                "placement {} binds a microcontroller, which names its Karma device and Signal \
                 and no camera of the computer running the Workspace",
                self.placement
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    pub value_type: String,
    pub upstream: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub uid: String,
    pub name: String,
    pub signal: String,
    pub stream: Option<Stream>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalCamera {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Candidate {
    Karma(Device),
    Workspace(LocalCamera),
}

impl Candidate {
    pub fn name(&self) -> &str {
        match self {
            Candidate::Karma(device) => &device.name,
            Candidate::Workspace(camera) => &camera.name,
        }
    }
}

impl Device {
    fn scalar(&self, profile: Profile) -> Result<Kind> {
        match &self.stream {
            None => Ok(Kind::Scalar),
            Some(stream) if stream.upstream => Err(format!(
                "Signal {} of {} reads from an upstream URL, so its readings do not come from the \
                 device; bind a device whose readings it signs itself",
                self.signal, self.name
            )),
            Some(stream) if stream.value_type == "scalar" => Ok(Kind::Scalar),
            Some(stream) => Err(format!(
                "{} streams {:?} values on Signal {}, and the {} publishes decimal readings; \
                 choose the profile of the board it is",
                self.name,
                stream.value_type,
                self.signal,
                profile.name()
            )),
        }
    }

    fn camera(&self) -> Result<Kind> {
        let Some(stream) = &self.stream else {
            return Err(format!(
                "{} publishes to Signal {}, for which Karma lists no stream. A camera board \
                 streams its frames: give the device a memory-only JPEG Signal in Karma Castle, \
                 then bind it",
                self.name, self.signal
            ));
        };
        if stream.upstream {
            return Err(format!(
                "Signal {} of {} reads from an upstream URL, so its frames do not come from the \
                 device; bind a device with a memory-only camera Signal",
                self.signal, self.name
            ));
        }
        match stream.value_type.as_str() {
            "jpeg" => Ok(Kind::Camera),
            "scalar" => Err(format!(
                "{} publishes scalar readings: it is a scalar head, so choose the ESP32-C3 RISC-V \
                 scalar head (or the ESP32-S3 migration case) as its profile",
                self.name
            )),
            other => Err(format!(
                "{} publishes {other:?} values, which this build cannot observe as a camera",
                self.name
            )),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    bindings: Vec<Stored>,
    #[serde(default)]
    retired: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    interfaces: Vec<Interface>,
    #[serde(default)]
    lenses: Vec<KeptLens>,
    #[serde(default)]
    poses: Vec<SelectedPose>,
}

#[derive(Serialize)]
struct Written<'a> {
    schema: &'static str,
    bindings: &'a [Binding],
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    retired: &'a std::collections::BTreeMap<String, u32>,
    interfaces: &'a [Interface],
    #[serde(skip_serializing_if = "nothing")]
    lenses: &'a [KeptLens],
    #[serde(skip_serializing_if = "nothing")]
    poses: &'a [SelectedPose],
}

fn nothing<T>(list: &&[T]) -> bool {
    list.is_empty()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    list: Vec<Binding>,
    retired: std::collections::BTreeMap<String, u32>,
    interfaces: Vec<Interface>,
    lenses: Vec<KeptLens>,
    poses: Vec<SelectedPose>,
}

fn named(what: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().any(char::is_control) || value.len() > 256 {
        return Err(format!("A bench binding needs a {what} of plain text"));
    }
    Ok(())
}

impl Bindings {
    pub fn read(bytes: Option<&[u8]>) -> Result<Bindings> {
        let Some(bytes) = bytes else {
            return Ok(Bindings::default());
        };
        let file: File = serde_json::from_slice(bytes)
            .map_err(|e| format!("{PATH} is not a bench device record: {e}"))?;
        if file.schema != SCHEMA && file.schema != SCHEMA_V1 {
            return Err(format!(
                "{PATH} declares the schema {:?}; this build reads {SCHEMA} and {SCHEMA_V1}",
                file.schema
            ));
        }
        let mut list: Vec<Binding> = Vec::with_capacity(file.bindings.len());
        for stored in file.bindings {
            let binding = stored
                .binding(&file.schema)
                .map_err(|e| format!("{PATH}: {e}"))?;
            if list.iter().any(|b| b.placement == binding.placement) {
                return Err(format!(
                    "{PATH} binds placement {} twice; a placement holds one unit",
                    binding.placement
                ));
            }
            if let Some(device) = &binding.device
                && let Some(other) = list.iter().find(|b| b.device.as_ref() == Some(device))
            {
                return Err(format!(
                    "{PATH} binds device {device} to placements {} and {}; a unit stands in one \
                     placement at a time",
                    other.placement, binding.placement
                ));
            }
            list.push(binding);
        }
        list.sort_by(|a, b| a.placement.cmp(&b.placement));
        let mut interfaces: Vec<Interface> = Vec::with_capacity(file.interfaces.len());
        for interface in file.interfaces {
            named("placement", &interface.placement).map_err(|e| format!("{PATH}: {e}"))?;
            named("content type", &interface.content_type).map_err(|e| format!("{PATH}: {e}"))?;
            if interface.max_age_ms == 0 || interface.max_frame.is_some_and(|f| f.contains(&0)) {
                return Err(format!(
                    "{PATH}: placement {} expects observations no older than 0 ms or frames of \
                     no size; nothing could meet it",
                    interface.placement
                ));
            }
            match (interface.kind, interface.max_frame) {
                (Kind::Camera, Some(_)) | (Kind::Scalar, None) => {}
                (Kind::Camera, None) => {
                    return Err(format!(
                        "{PATH}: placement {} expects a camera and states no largest frame",
                        interface.placement
                    ));
                }
                (Kind::Scalar, Some(_)) => {
                    return Err(format!(
                        "{PATH}: placement {} expects scalar readings and states a frame size",
                        interface.placement
                    ));
                }
            }
            if interfaces.iter().any(|i| i.placement == interface.placement) {
                return Err(format!(
                    "{PATH} states the interface of placement {} twice",
                    interface.placement
                ));
            }
            interfaces.push(interface);
        }
        for interface in &interfaces {
            if let Some(measure) = &interface.measure {
                measure
                    .check(interface.kind)
                    .map_err(|why| format!("{PATH}: placement {}: {why}", interface.placement))?;
            }
        }
        for binding in &list {
            if binding.correction.is_some()
                && let Some(i) = interfaces.iter().find(|i| i.placement == binding.placement)
                && !i.measure().quantity.corrected()
            {
                return Err(format!(
                    "{PATH}: placement {} corrects {} readings, which take no correction curve",
                    binding.placement,
                    i.measure().quantity.name()
                ));
            }
            match interfaces.iter().find(|i| i.placement == binding.placement) {
                Some(i) if i.kind == binding.kind => {}
                Some(i) => {
                    return Err(format!(
                        "{PATH}: placement {} expects a {} and is bound to a {}",
                        binding.placement,
                        i.kind.name(),
                        binding.kind.name()
                    ));
                }
                None => {
                    return Err(format!(
                        "{PATH}: placement {} is bound and states no interface it expects",
                        binding.placement
                    ));
                }
            }
        }
        interfaces.sort_by(|a, b| a.placement.cmp(&b.placement));
        let mut lenses = file.lenses;
        for lens in &lenses {
            lens.check().map_err(|e| format!("{PATH}: {e}"))?;
        }
        lenses.sort_by(|a, b| a.unit.cmp(&b.unit));
        if let Some(twice) = lenses.windows(2).find(|w| w[0].unit == w[1].unit) {
            return Err(format!("{PATH} keeps two lenses for {}", twice[0].unit));
        }
        let mut poses = file.poses;
        for pose in &poses {
            pose.check().map_err(|e| format!("{PATH}: {e}"))?;
        }
        poses.sort_by(|a, b| a.placement.cmp(&b.placement));
        if let Some(twice) = poses.windows(2).find(|w| w[0].placement == w[1].placement) {
            return Err(format!("{PATH} selects two poses for placement {}", twice[0].placement));
        }
        for (placement, n) in &file.retired {
            named("retired placement", placement)?;
            if *n == 0 || list.iter().any(|b| &b.placement == placement && b.session <= *n) {
                return Err(format!("{PATH} reuses a retired binding session at {placement}"));
            }
        }
        Ok(Bindings {
            list,
            retired: file.retired,
            interfaces,
            lenses,
            poses,
        })
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(&Written {
            schema: SCHEMA,
            bindings: &self.list,
            retired: &self.retired,
            interfaces: &self.interfaces,
            lenses: &self.lenses,
            poses: &self.poses,
        })
        .map_err(|e| format!("{PATH} could not be written: {e}"))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn retire(&mut self, serial: &str) {
        for b in self.list.iter().filter(|b| b.unit == serial) {
            self.retired.insert(b.placement.clone(), b.session);
        }
        self.list.retain(|b| b.unit != serial);
        self.lenses.retain(|r| r.unit != serial);
        self.poses.retain(|r| r.unit != serial);
    }

    pub fn all(&self) -> &[Binding] {
        &self.list
    }

    pub fn of(&self, placement: &str) -> Option<&Binding> {
        self.list.iter().find(|b| b.placement == placement)
    }

    pub fn interface(&self, placement: &str) -> Option<&Interface> {
        self.interfaces.iter().find(|i| i.placement == placement)
    }

    pub fn evidence(&self, placement: &str, sample: &Sample) -> Result<[(String, Vec<u8>); 2]> {
        let binding = self.of(placement).ok_or_else(|| {
            "Bind a device to this placement before keeping one of its samples".to_owned()
        })?;
        let interface = self.interface(placement).ok_or_else(|| {
            format!("{PATH} states no interface for placement {placement}")
        })?;
        if binding.retention != Retention::Consented {
            return Err(format!(
                "Session {} retains nothing; choose Retain consented samples before keeping one",
                binding.session
            ));
        }
        let (device, key_epoch, signal, camera) = match (binding.host(), sample.signer) {
            (Host::Controller, Some((device, key_epoch))) => {
                if binding.device.as_deref() != Some(device) {
                    return Err(format!(
                        "The sample comes from device {device}, not the bound unit {} ({})",
                        binding.unit,
                        binding.device.as_deref().unwrap_or("none")
                    ));
                }
                (Some(device), Some(key_epoch), binding.signal.as_deref(), None)
            }
            (Host::Controller, None) => {
                return Err(format!(
                    "The sample names no signing device, so it is not an observation of {}",
                    binding.unit
                ));
            }
            (Host::Workspace, None) => (None, None, None, binding.camera.as_deref()),
            (Host::Workspace, Some((device, _))) => {
                return Err(format!(
                    "The sample is signed by device {device}, and {} is a camera {}",
                    binding.unit,
                    Host::Workspace.describe()
                ));
            }
        };
        if sample.content_type != interface.content_type {
            return Err(format!(
                "The sample is {}, and the placement expects {}",
                sample.content_type, interface.content_type
            ));
        }
        if sample.bytes.is_empty() {
            return Err("The sample holds no bytes".into());
        }
        let extension = match sample.content_type {
            "image/jpeg" => "jpg",
            "text/decimal" | INERTIAL => "txt",
            _ => "bin",
        };
        let folder = KeptSample::folder(placement, binding.session);
        let name = format!("sequence-{}.{extension}", sample.sequence);
        let record = Record {
            schema: SAMPLE_SCHEMA,
            placement,
            unit: &binding.unit,
            device,
            key_epoch,
            signal,
            camera,
            session: binding.session,
            sequence: sample.sequence,
            captured_at_ms: sample.captured_at_ms,
            content_type: sample.content_type,
            file: &name,
            bytes: sample.bytes.len(),
            sha256: Sha256::digest(sample.bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            receiver: sample.timing,
            age_ns: sample.age_ns,
            max_age_ms: interface.max_age_ms,
            verdict: sample.verdict,
            retention: binding.retention,
            calibration: sample.calibration,
            validity_ns: sample.timing.map(|t| validity(&t, interface.max_age_ms)),
            raw: sample.raw,
        };
        let mut json = serde_json::to_vec_pretty(&record)
            .map_err(|e| format!("The sample's timing record could not be written: {e}"))?;
        json.push(b'\n');
        Ok([
            (format!("{folder}/{name}"), sample.bytes.to_vec()),
            (format!("{folder}/sequence-{}.json", sample.sequence), json),
        ])
    }

    pub fn bind(
        &mut self,
        placement: &str,
        profile: Profile,
        candidate: &Candidate,
        unit: &str,
    ) -> Result<&Binding> {
        self.bind_at(placement, profile, candidate, unit, None)
    }

    pub fn bind_at(
        &mut self,
        placement: &str,
        profile: Profile,
        candidate: &Candidate,
        unit: &str,
        installation: Option<(u64, usize)>,
    ) -> Result<&Binding> {
        named("placement", placement)?;
        named("unit serial", unit)?;
        let kind = profile.admit(candidate)?;
        if let Some(expected) = self.interface(placement)
            && expected.kind != kind
        {
            return Err(format!(
                "Placement {placement} expects a {}, and {} is a {}",
                expected.kind.name(),
                candidate.name(),
                kind.name()
            ));
        }
        let (device, signal, camera) = match candidate {
            Candidate::Karma(device) => {
                named("device", &device.uid)?;
                named("Signal", &device.signal)?;
                (Some(device.uid.clone()), Some(device.signal.clone()), None)
            }
            Candidate::Workspace(camera) => (None, None, Some(camera.name.trim().to_owned())),
        };
        if let Some(uid) = &device
            && let Some(other) = self
                .list
                .iter()
                .find(|b| b.device.as_ref() == Some(uid) && b.placement != placement)
        {
            return Err(format!(
                "{} already stands in placement {}; a unit stands in one placement at a time, so \
                 bind another unit here or rebind that placement first",
                candidate.name(),
                other.placement
            ));
        }
        if let Some(current) = self.of(placement)
            && current.device.is_some()
            && current.device == device
            && current.profile != profile
            && current.profile.migration()
            && !profile.migration()
        {
            return Err(format!(
                "{} was bound here as the {}. Its pins, firmware images and Karma access stay \
                 with that board and cannot be transferred to the {}: enroll the new controller \
                 in Karma Castle as its own device, give it its own firmware, then add it",
                candidate.name(),
                current.profile.name(),
                profile.name()
            ));
        }
        let session = match self.of(placement) {
            Some(current) => current.session.checked_add(1).ok_or_else(|| {
                format!("Placement {placement} has used every session number")
            })?,
            None => self.retired.get(placement).copied().unwrap_or(0).checked_add(1)
                .ok_or_else(|| format!("Placement {placement} has used every session number"))?,
        };
        let binding = Binding {
            placement: placement.to_owned(),
            profile,
            device,
            signal,
            camera,
            unit: unit.trim().to_owned(),
            installation,
            kind,
            session,
            retention: Retention::Nothing,
            correction: None,
        };
        binding.check()?;
        self.list.retain(|b| b.placement != placement);
        let at = self
            .list
            .partition_point(|b| b.placement.as_str() < placement);
        self.list.insert(at, binding);
        if self.interface(placement).is_none() {
            let at = self
                .interfaces
                .partition_point(|i| i.placement.as_str() < placement);
            self.interfaces
                .insert(at, Interface::expected(placement, kind));
        }
        Ok(&self.list[at])
    }

    pub fn retain(&mut self, placement: &str, retention: Retention) -> Result<&Binding> {
        let binding = self
            .list
            .iter_mut()
            .find(|b| b.placement == placement)
            .ok_or_else(|| {
                "Bind a device to this placement before choosing what to retain".to_owned()
            })?;
        binding.retention = retention;
        Ok(binding)
    }

    pub fn measure(
        &mut self,
        placement: &str,
        line: &str,
    ) -> Result<(Measure, Option<Correction>)> {
        let (measure, correction) = Measure::parse(line)?;
        let Some(at) = self.list.iter().position(|b| b.placement == placement) else {
            return Err(
                "Bind a device to this placement before stating what it measures".to_owned(),
            );
        };
        let interface = self
            .interfaces
            .iter_mut()
            .find(|i| i.placement == placement)
            .ok_or_else(|| format!("{PATH} states no interface for placement {placement}"))?;
        measure.check(interface.kind).map_err(|why| {
            format!(
                "Placement {placement} expects {}: {why}",
                match interface.kind {
                    Kind::Camera => "a camera's frames",
                    Kind::Scalar => "a sensor head's readings",
                }
            )
        })?;
        if interface.kind == Kind::Scalar {
            interface.content_type = match measure.quantity {
                Quantity::Inertial => INERTIAL.to_owned(),
                _ => "text/decimal".to_owned(),
            };
        }
        interface.measure = Some(measure.clone());
        self.list[at].correction = correction.clone();
        Ok((measure, correction))
    }
}

impl Bindings {
    pub fn lens_of(&self, unit: &str) -> Option<&KeptLens> {
        self.lenses.iter().find(|l| l.unit == unit)
    }

    pub fn keep_lens(&mut self, unit: &str, lens: Lens) -> Result<(KeptLens, bool)> {
        if !self
            .list
            .iter()
            .any(|b| b.unit == unit && b.kind == Kind::Camera)
        {
            return Err(format!(
                "{unit} is bound as no camera here, so no lens can be kept with it. Bind the \
                 camera first"
            ));
        }
        let revision = match self.lens_of(unit) {
            Some(kept) if kept.lens == lens => return Ok((kept.clone(), false)),
            Some(kept) => kept.revision.saturating_add(1),
            None => 1,
        };
        let kept = KeptLens {
            unit: unit.to_owned(),
            revision,
            lens,
        };
        kept.check()?;
        self.lenses.retain(|l| l.unit != unit);
        self.lenses.push(kept.clone());
        self.lenses.sort_by(|a, b| a.unit.cmp(&b.unit));
        Ok((kept, true))
    }

    pub fn pose_of(&self, placement: &str) -> Option<&SelectedPose> {
        self.poses.iter().find(|p| p.placement == placement)
    }

    pub fn select_pose(&mut self, pose: SelectedPose) -> Result<()> {
        let bound = self.of(&pose.placement).ok_or_else(|| {
            "Bind a camera to this placement before selecting its pose".to_owned()
        })?;
        if bound.kind != Kind::Camera || bound.unit != pose.unit {
            return Err(format!(
                "{} is bound at {}, not the camera {} the pose was fitted for",
                bound.unit, pose.placement, pose.unit
            ));
        }
        let kept = self.lens_of(&pose.unit).map(|l| l.revision);
        if kept != Some(pose.lens_revision) {
            return Err(format!(
                "The pose was fitted with lens revision {} of {}, and the lens kept with it is \
                 {}. Fit transform again",
                pose.lens_revision,
                pose.unit,
                kept.map_or("none".to_owned(), |r| format!("revision {r}"))
            ));
        }
        let pose = SelectedPose {
            verified: None,
            ..pose
        };
        pose.check()?;
        self.poses.retain(|p| p.placement != pose.placement);
        self.poses.push(pose);
        self.poses.sort_by(|a, b| a.placement.cmp(&b.placement));
        Ok(())
    }

    pub fn verify_pose(&mut self, placement: &str, verified: Verified) -> Result<&SelectedPose> {
        let at = self
            .poses
            .iter()
            .position(|p| p.placement == placement)
            .ok_or_else(|| format!("No camera-to-base pose is selected at {placement}"))?;
        let mut pose = self.poses[at].clone();
        pose.verified = Some(verified);
        pose.check()?;
        self.poses[at] = pose;
        Ok(&self.poses[at])
    }
}

pub const INERTIAL: &str = "text/inertial";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quantity {
    Frames,
    Counts,
    Temperature,
    Airflow,
    Inertial,
}

impl Quantity {
    pub const ALL: [Quantity; 5] = [
        Quantity::Frames,
        Quantity::Counts,
        Quantity::Temperature,
        Quantity::Airflow,
        Quantity::Inertial,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Quantity::Frames => "frames",
            Quantity::Counts => "counts",
            Quantity::Temperature => "temperature",
            Quantity::Airflow => "airflow",
            Quantity::Inertial => "inertial",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Quantity::Frames => Kind::Camera,
            _ => Kind::Scalar,
        }
    }

    pub fn values(self) -> usize {
        match self {
            Quantity::Frames => 0,
            Quantity::Inertial => 6,
            Quantity::Counts | Quantity::Temperature | Quantity::Airflow => 1,
        }
    }

    pub fn kept_unit(self) -> &'static str {
        match self {
            Quantity::Frames => "frame",
            Quantity::Counts => "counts",
            Quantity::Temperature => "K",
            Quantity::Airflow => "m³/s",
            Quantity::Inertial => "m/s², rad/s",
        }
    }

    pub fn units(self) -> &'static [(&'static str, f64, f64)] {
        match self {
            Quantity::Temperature => &[("K", 1.0, 0.0), ("°C", 1.0, 273.15)],
            Quantity::Airflow => &[("m³/s", 1.0, 0.0), ("L/min", 1.0 / 60_000.0, 0.0)],
            Quantity::Inertial => &[("m/s², rad/s", 1.0, 0.0)],
            Quantity::Counts | Quantity::Frames => &[],
        }
    }

    pub fn corrected(self) -> bool {
        matches!(self, Quantity::Counts | Quantity::Temperature | Quantity::Airflow)
    }

    pub fn parse(name: &str) -> Result<Quantity> {
        Quantity::ALL
            .into_iter()
            .find(|q| q.name() == name.trim())
            .ok_or_else(|| {
                format!(
                    "{name:?} is no measured quantity; choose one of {}",
                    Quantity::ALL.map(Quantity::name).join(", ")
                )
            })
    }
}

fn spelled(unit: &str) -> &str {
    match unit {
        "C" | "degC" | "°C" => "°C",
        "m3/s" | "m³/s" => "m³/s",
        "L/min" | "l/min" => "L/min",
        other => other,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub quantity: Quantity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

impl Measure {
    pub fn parse(line: &str) -> Result<(Measure, Option<Correction>)> {
        let mut words = line.split_whitespace();
        let quantity = Quantity::parse(words.next().ok_or("State what the placement measures")?)?;
        let rest: Vec<&str> = words.collect();
        let (unit, from) = match rest.iter().position(|w| *w == "from") {
            Some(at) => (&rest[..at], Some(&rest[at + 1..])),
            None => (&rest[..], None),
        };
        let unit = match (quantity, unit) {
            (Quantity::Frames | Quantity::Inertial, []) => None,
            (Quantity::Frames | Quantity::Inertial, extra) => {
                return Err(format!(
                    "{} takes no unit of its own; {:?} was given",
                    quantity.name(),
                    extra.join(" ")
                ));
            }
            (Quantity::Counts | Quantity::Temperature | Quantity::Airflow, []) => None,
            (_, words) => Some(spelled(&words.join(" ")).to_owned()),
        };
        let measure = Measure { quantity, unit };
        let correction = match from {
            None => None,
            Some([]) => {
                return Err("Name the unit the head sends after from".to_owned());
            }
            Some([sent, pairs @ ..]) => {
                let curve = pairs
                    .iter()
                    .map(|pair| {
                        let (raw, value) = pair.split_once('=').ok_or_else(|| {
                            format!("{pair:?} is no point of a curve; write sent=value")
                        })?;
                        let number = |text: &str| {
                            text.parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                                .ok_or_else(|| format!("{text:?} is no finite decimal"))
                        };
                        Ok([number(raw)?, number(value)?])
                    })
                    .collect::<Result<Vec<[f64; 2]>>>()?;
                Some(Correction {
                    sent: (*sent).to_owned(),
                    curve,
                })
            }
        };
        if let Some(correction) = &correction {
            if !quantity.corrected() {
                return Err(format!(
                    "{} readings take no correction curve: one curve maps one decimal",
                    quantity.name()
                ));
            }
            correction.check()?;
        }
        Ok((measure, correction))
    }

    pub fn check(&self, kind: Kind) -> Result<()> {
        let quantity = self.quantity;
        if quantity.kind() != kind {
            return Err(match kind {
                Kind::Camera => format!(
                    "{} is read from a sensor head, and a camera measures frames",
                    quantity.name()
                ),
                Kind::Scalar => format!(
                    "{} come from a camera, and a sensor head measures counts, temperature, \
                     airflow or inertial readings",
                    quantity.name()
                ),
            });
        }
        match (quantity, &self.unit) {
            (Quantity::Frames | Quantity::Inertial, None) | (Quantity::Counts, None) => Ok(()),
            (Quantity::Counts, Some(unit)) => named("unit", unit),
            (Quantity::Temperature | Quantity::Airflow, Some(unit))
                if quantity.units().iter().any(|(u, ..)| u == unit) =>
            {
                Ok(())
            }
            (Quantity::Frames | Quantity::Inertial, Some(unit)) => Err(format!(
                "{} takes no unit of its own; {unit:?} was given",
                quantity.name()
            )),
            (_, unit) => Err(format!(
                "{} is stated in {}; {} is not one of them",
                quantity.name(),
                quantity
                    .units()
                    .iter()
                    .map(|(u, ..)| *u)
                    .collect::<Vec<_>>()
                    .join(" or "),
                unit.as_deref().map_or("no unit".to_owned(), |u| format!("{u:?}"))
            )),
        }
    }

    pub fn line(&self) -> String {
        match (&self.unit, self.quantity) {
            (Some(unit), q) => format!("{} in {unit}, kept in {}", q.name(), q.kept_unit()),
            (None, Quantity::Counts) => "counts, in the unit the head states".to_owned(),
            (None, q) => format!("{} in {}", q.name(), q.kept_unit()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub sent: String,
    pub curve: Vec<[f64; 2]>,
}

impl Eq for Correction {}

impl Correction {
    pub fn check(&self) -> Result<()> {
        named("sent unit", &self.sent)?;
        if self.curve.len() < 2 {
            return Err("A correction curve needs at least two sent=value points".to_owned());
        }
        if self.curve.iter().flatten().any(|v| !v.is_finite()) {
            return Err("A correction curve holds only finite decimals".to_owned());
        }
        if self.curve.windows(2).any(|w| w[1][0] <= w[0][0]) {
            return Err(
                "A correction curve's sent values must strictly increase, so each maps once"
                    .to_owned(),
            );
        }
        Ok(())
    }

    pub fn apply(&self, sent: f64) -> Result<f64> {
        let (Some(first), Some(last)) = (self.curve.first(), self.curve.last()) else {
            return Err("The correction curve is empty".to_owned());
        };
        if sent < first[0] || sent > last[0] {
            return Err(format!(
                "{sent} {} lies outside the correction curve, {} to {}; extend the curve rather \
                 than guess",
                self.sent, first[0], last[0]
            ));
        }
        let at = self
            .curve
            .windows(2)
            .find(|w| sent <= w[1][0])
            .ok_or_else(|| format!("{sent} {} lies outside the correction curve", self.sent))?;
        let ([x0, y0], [x1, y1]) = (at[0], at[1]);
        Ok(y0 + (sent - x0) * (y1 - y0) / (x1 - x0))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Raw {
    pub samples: Vec<f64>,
    pub correction: Vec<[f64; 2]>,
    pub unit: String,
    pub uncertainty: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Measured {
    pub quantity: Quantity,
    pub raw: Vec<f64>,
    pub sent: String,
    pub correction: Vec<[f64; 2]>,
    pub uncertainty: f64,
    pub values: Vec<f64>,
}

impl Measured {
    pub fn raw(&self) -> Raw {
        Raw {
            samples: self.raw.clone(),
            correction: self.correction.clone(),
            unit: self.sent.clone(),
            uncertainty: self.uncertainty,
        }
    }
}

fn decimal(text: &str) -> Result<(f64, f64)> {
    let value = text
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{text:?} is no finite decimal"))?;
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().map_err(|_| format!("{text:?} has no exponent"))?),
        None => (text, 0),
    };
    let places = mantissa
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    let places = i32::try_from(places).map_err(|_| format!("{text:?} has too many digits"))?;
    Ok((value, 10f64.powi(exponent.saturating_sub(places))))
}

pub fn measured(interface: &Interface, binding: &Binding, decimal_text: &str) -> Result<Measured> {
    let measure = interface.measure();
    let quantity = measure.quantity;
    if quantity == Quantity::Frames {
        return Err(format!(
            "placement {} measures frames, and a decimal reading is none",
            interface.placement
        ));
    }
    let parts: Vec<&str> = decimal_text.trim().split(',').map(str::trim).collect();
    if parts.len() != quantity.values() {
        return Err(format!(
            "{} sent {} value(s), and placement {} measures {}, which takes {}",
            binding.unit,
            parts.len(),
            interface.placement,
            quantity.name(),
            quantity.values()
        ));
    }
    let read = parts
        .iter()
        .map(|part| decimal(part))
        .collect::<Result<Vec<(f64, f64)>>>()?;
    let raw: Vec<f64> = read.iter().map(|(v, _)| *v).collect();
    let step = read.iter().map(|(_, q)| *q).fold(0.0, f64::max);
    let sent = match (&binding.correction, &measure.unit) {
        (Some(correction), _) => correction.sent.clone(),
        (None, Some(unit)) => unit.clone(),
        (None, None) => binding
            .profile
            .reading_unit()
            .unwrap_or(quantity.kept_unit())
            .to_owned(),
    };
    let corrected = match &binding.correction {
        Some(correction) => raw
            .iter()
            .map(|v| correction.apply(*v))
            .collect::<Result<Vec<f64>>>()?,
        None => raw.clone(),
    };
    let (scale, offset) = match (&measure.unit, quantity.units()) {
        (_, []) => (1.0, 0.0),
        (Some(unit), units) => units
            .iter()
            .find(|(u, ..)| u == unit)
            .map(|(_, scale, offset)| (*scale, *offset))
            .ok_or_else(|| format!("{} is not stated in {unit}", quantity.name()))?,
        (None, [(_, scale, offset), ..]) => (*scale, *offset),
    };
    Ok(Measured {
        quantity,
        raw,
        sent,
        correction: binding
            .correction
            .as_ref()
            .map_or_else(Vec::new, |c| c.curve.clone()),
        uncertainty: step / 12f64.sqrt(),
        values: corrected.iter().map(|v| v * scale + offset).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(uid: &str, name: &str) -> Candidate {
        Candidate::Karma(Device {
            uid: uid.into(),
            name: name.into(),
            signal: format!("r_{uid}"),
            stream: Some(Stream {
                value_type: "jpeg".into(),
                upstream: false,
            }),
        })
    }

    fn head(uid: &str, name: &str, stream: Option<&str>) -> Candidate {
        Candidate::Karma(Device {
            uid: uid.into(),
            name: name.into(),
            signal: format!("r_{uid}"),
            stream: stream.map(|value_type| Stream {
                value_type: value_type.into(),
                upstream: false,
            }),
        })
    }

    fn usb(name: &str) -> Candidate {
        Candidate::Workspace(LocalCamera { name: name.into() })
    }

    const CAM: Profile = Profile::GoouuuEsp32S3Cam;

    #[test]
    fn reassignment_clears_the_binding_without_recycling_observations() {
        let mut all = Bindings::default();
        all.bind("front", CAM, &camera("first", "Old"), "A").unwrap();
        all.retire("A");
        let mut opened = Bindings::read(Some(&all.bytes().unwrap())).unwrap();
        assert!(opened.of("front").is_none());
        let b = opened.bind("front", CAM, &camera("second", "New"), "B").unwrap();
        assert_eq!(b.session, 2);
        assert_eq!(b.retention, Retention::Nothing);
        assert!(b.correction.is_none());
    }

    #[test]
    fn a_record_that_binds_one_unit_twice_or_a_placement_twice_is_refused() {
        let mut bindings = Bindings::default();
        bindings.bind("p1", CAM, &camera("e_1", "A"), "A").unwrap();
        let mut file: serde_json::Value = serde_json::from_slice(&bindings.bytes().unwrap()).unwrap();
        let first = file["bindings"][0].clone();
        file["bindings"].as_array_mut().unwrap().push(first.clone());
        let twice = serde_json::to_vec(&file).unwrap();
        assert!(Bindings::read(Some(&twice)).unwrap_err().contains("twice"));
        let mut moved = first;
        moved["placement"] = "p2".into();
        file["bindings"].as_array_mut().unwrap()[1] = moved;
        let shared = serde_json::to_vec(&file).unwrap();
        assert!(Bindings::read(Some(&shared)).unwrap_err().contains("one placement at a time"));
        file["schema"] = "lince.bench-devices/3".into();
        let newer = serde_json::to_vec(&file).unwrap();
        assert!(Bindings::read(Some(&newer)).unwrap_err().contains("this build reads"));
    }

    #[test]
    fn a_binding_resolves_locally_and_only_a_consented_sample_of_its_unit_is_evidence() {
        let mut bindings = Bindings::default();
        bindings.bind("p1", CAM, &camera("e_1", "A"), "A").unwrap();
        let binding = bindings.of("p1").unwrap().clone();
        let here = Enrolled {
            device: "e_1".into(),
            signal: "r_e_1".into(),
            key_epoch: 3,
            enabled: true,
            expired: false,
        };
        assert!(binding.resolve(None).unwrap_err().contains("not enrolled in this Cell"));
        let moved = Enrolled { signal: "r_other".into(), ..here.clone() };
        assert!(binding.resolve(Some(&moved)).unwrap_err().contains("bind it again"));
        let off = Enrolled { enabled: false, ..here.clone() };
        assert!(binding.resolve(Some(&off)).unwrap_err().contains("disabled"));
        let epoch = binding.resolve(Some(&here)).unwrap();
        assert_eq!(epoch, 3);
        binding.source(Some("e_1"), 3, epoch).unwrap();
        assert!(binding.source(None, 3, epoch).is_err());
        assert!(binding.source(Some("e_2"), 3, epoch).unwrap_err().contains("not the bound"));
        assert!(binding.source(Some("e_1"), 2, epoch).unwrap_err().contains("key epoch 2"));

        let timing = Timing {
            device_ns: 1_900_000_000_210_000_000,
            monotonic_ns: 1_900_000_000_250_000_000,
            offset_ns: 40_000_000,
            drift_ppm: 0.0,
            error_ns: 500_000,
        };
        let sample = Sample {
            signer: Some(("e_1", 3)),
            sequence: 7,
            captured_at_ms: 1_900_000_000_210,
            content_type: "image/jpeg",
            bytes: &[0xff, 0xd8, 0xff, 0xd9],
            timing: Some(timing),
            age_ns: 40_000_000,
            verdict: "admitted",
            calibration: Some("U installed from 1 · no pose calibration"),
            raw: None,
        };
        assert!(bindings.evidence("p1", &sample).unwrap_err().contains("retains nothing"));
        bindings.retain("p1", Retention::Consented).unwrap();
        let other = Sample { signer: Some(("e_2", 3)), ..sample };
        assert!(bindings.evidence("p1", &other).unwrap_err().contains("not the bound unit"));
        let unsigned = Sample { signer: None, ..sample };
        assert!(bindings.evidence("p1", &unsigned).unwrap_err().contains("no signing device"));
        let scalar = Sample { content_type: "text/decimal", ..sample };
        assert!(bindings.evidence("p1", &scalar).unwrap_err().contains("expects image/jpeg"));
        let [(frame, bytes), (record, json)] = bindings.evidence("p1", &sample).unwrap();
        assert_eq!(frame, "evidence/bench/p1/session-1/sequence-7.jpg");
        assert_eq!(record, "evidence/bench/p1/session-1/sequence-7.json");
        assert_eq!(bytes, sample.bytes);
        let kept: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let back = KeptSample::read(&json).unwrap();
        assert_eq!((back.sequence, back.session, back.unit.as_str()), (7, 1, "A"));
        assert_eq!(back.receiver, Some(timing));
        assert_eq!(
            back.calibration.as_deref(),
            Some("U installed from 1 · no pose calibration")
        );
        assert_eq!(
            back.validity_ns,
            Some([1_900_000_000_249_500_000, 1_900_000_000_350_500_000])
        );
        assert_eq!(KeptSample::folder("p1", 1), "evidence/bench/p1/session-1");
        assert_eq!(kept["schema"], SAMPLE_SCHEMA);
        assert_eq!(kept["unit"], "A");
        assert_eq!(kept["device"], "e_1");
        assert_eq!(kept["session"], 1);
        assert_eq!(kept["receiver"]["error_ns"], 500_000);
        assert_eq!(kept["max_age_ms"], 100);
        assert_eq!(kept["retention"], "consented");
        let text = String::from_utf8(json).unwrap();
        for secret in ["public_key", "token", "grant", "/home/"] {
            assert!(!text.contains(secret), "the record carries no {secret}");
        }

        let before = bindings.interface("p1").unwrap().clone();
        bindings.bind("p1", CAM, &camera("e_2", "B"), "B").unwrap();
        assert_eq!(bindings.interface("p1"), Some(&before));
        let back = Bindings::read(Some(&bindings.bytes().unwrap())).unwrap();
        assert_eq!(back, bindings);
        let mut file: serde_json::Value = serde_json::from_slice(&bindings.bytes().unwrap()).unwrap();
        file["interfaces"] = serde_json::json!([]);
        let bare = serde_json::to_vec(&file).unwrap();
        assert!(Bindings::read(Some(&bare)).unwrap_err().contains("states no interface"));
    }

    #[test]
    fn profiles_keep_the_workspace_computer_apart_and_transfer_nothing_from_an_s3() {
        for profile in Profile::ALL {
            assert_eq!(Profile::parse(profile.id()), Ok(profile));
            if let Some(board) = profile.board() {
                let built = crate::profile::builtin(board).unwrap();
                let chip = crate::profile::Chip::parse(&built.chip).unwrap();
                let expected = if profile == Profile::Esp32C3 {
                    crate::profile::Chip::Esp32C3
                } else {
                    crate::profile::Chip::Esp32S3
                };
                assert_eq!(chip, expected, "{}", profile.id());
                assert_eq!(profile.migration(), chip == crate::profile::Chip::Esp32S3);
            }
        }
        assert_eq!(Profile::UsbCamera.board(), None);
        assert_eq!(Profile::Esp32C3.host(), Host::Controller);
        assert_eq!(Profile::UsbCamera.host(), Host::Workspace);

        let mut bindings = Bindings::default();
        let karma = Profile::UsbCamera.admit(&camera("e_1", "A")).unwrap_err();
        assert!(karma.contains("is no Karma device"), "{karma}");
        let local = Profile::Esp32C3.admit(&usb("USB Camera")).unwrap_err();
        assert!(local.contains("enroll it in Karma Castle"), "{local}");
        let jpeg = Profile::Esp32C3.admit(&camera("e_1", "A")).unwrap_err();
        assert!(jpeg.contains("publishes decimal readings"), "{jpeg}");
        assert_eq!(Profile::Esp32C3.admit(&head("e_t", "T", None)), Ok(Kind::Scalar));
        assert_eq!(
            Profile::Esp32C3.admit(&head("e_t", "T", Some("scalar"))),
            Ok(Kind::Scalar)
        );

        let cam = bindings
            .bind("p1", Profile::UsbCamera, &usb(" USB Camera "), "A")
            .unwrap()
            .clone();
        assert_eq!(
            (cam.camera.as_deref(), cam.device.as_deref(), cam.signal.as_deref()),
            (Some("USB Camera"), None, None)
        );
        assert_eq!((cam.kind, cam.session), (Kind::Camera, 1));
        assert!(cam.resolve(None).unwrap_err().contains("no Karma device"));
        let s3 = bindings
            .bind("p2", Profile::Esp32S3, &head("e_s3", "S", Some("scalar")), "S")
            .unwrap()
            .clone();
        assert_eq!((s3.kind, s3.signal.as_deref()), (Kind::Scalar, Some("r_e_s3")));
        assert_eq!(bindings.interface("p2").unwrap().max_frame, None);
        assert_eq!(bindings.interface("p2").unwrap().content_type, "text/decimal");

        let moved = bindings
            .bind("p2", Profile::Esp32C3, &head("e_s3", "S", Some("scalar")), "C")
            .unwrap_err();
        assert!(moved.contains("cannot be transferred"), "{moved}");
        let c3 = bindings
            .bind("p2", Profile::Esp32C3, &head("e_c3", "C", None), "C")
            .unwrap()
            .clone();
        assert_eq!((c3.device.as_deref(), c3.session), (Some("e_c3"), 2));
        assert_eq!(c3.retention, Retention::Nothing);
        let note = Profile::left_behind(Profile::Esp32S3, Profile::Esp32C3).unwrap();
        assert!(note.contains("pins") && note.contains("firmware images"), "{note}");
        assert_eq!(Profile::left_behind(Profile::Esp32C3, Profile::Esp32C3), None);
        let scalar = bindings
            .bind("p1", Profile::Esp32C3, &head("e_x", "X", None), "X")
            .unwrap_err();
        assert!(scalar.contains("expects a camera"), "{scalar}");

        let bytes = bindings.bytes().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(SCHEMA));
        for local in ["/dev/", "index", "token", "public_key"] {
            assert!(!text.contains(local), "the record keeps no {local}");
        }
        assert_eq!(Bindings::read(Some(&bytes)).unwrap(), bindings);
        let mut file: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        file["bindings"][0]["device"] = "e_1".into();
        let both = serde_json::to_vec(&file).unwrap();
        assert!(
            Bindings::read(Some(&both))
                .unwrap_err()
                .contains("no Karma device or Signal")
        );

        let old = br#"{"schema": "lince.bench-devices/1", "bindings": [{"placement": "p1",
            "device": "e_1", "unit": "A", "signal": "r_e_1", "kind": "camera", "session": 1,
            "retention": "nothing"}], "interfaces": [{"placement": "p1", "kind": "camera",
            "content_type": "image/jpeg", "max_age_ms": 100, "max_frame": [1920, 1080]}]}"#;
        let read = Bindings::read(Some(old)).unwrap();
        assert_eq!(read.of("p1").unwrap().profile, Profile::GoouuuEsp32S3Cam);
        assert!(String::from_utf8(read.bytes().unwrap()).unwrap().contains(SCHEMA));
    }

    #[test]
    fn scalar_readings_and_usb_frames_are_kept_under_consent() {
        let mut bindings = Bindings::default();
        bindings
            .bind("head", Profile::Esp32C3, &head("e_t", "T", None), "T")
            .unwrap();
        bindings
            .bind("cam", Profile::UsbCamera, &usb("USB Camera"), "U")
            .unwrap();
        bindings.retain("head", Retention::Consented).unwrap();
        let reading = Sample {
            signer: Some(("e_t", 2)),
            sequence: 41,
            captured_at_ms: 9_000,
            content_type: "text/decimal",
            bytes: b"2048",
            timing: None,
            age_ns: 1_500_000_000,
            verdict: "fresh",
            calibration: None,
            raw: None,
        };
        let [(value, bytes), (record, json)] = bindings.evidence("head", &reading).unwrap();
        assert_eq!(value, "evidence/bench/head/session-1/sequence-41.txt");
        assert_eq!(bytes, b"2048");
        assert_eq!(record, "evidence/bench/head/session-1/sequence-41.json");
        let back = KeptSample::read(&json).unwrap();
        assert_eq!(
            (back.device.as_deref(), back.key_epoch, back.signal.as_deref()),
            (Some("e_t"), Some(2), Some("r_e_t"))
        );
        assert_eq!(back.max_age_ms, Interface::SCALAR_MAX_AGE_MS);
        back.check(b"2048").unwrap();
        assert!(back.check(b"2049").unwrap_err().contains("not the sample"));

        let frame = Sample {
            signer: None,
            sequence: 7,
            captured_at_ms: 1_000,
            content_type: "image/jpeg",
            bytes: &[0xff, 0xd8, 0xff, 0xd9],
            timing: None,
            age_ns: 40_000_000,
            verdict: "fresh",
            calibration: None,
            raw: None,
        };
        assert!(bindings.evidence("cam", &frame).unwrap_err().contains("retains nothing"));
        bindings.retain("cam", Retention::Consented).unwrap();
        let signed = Sample { signer: Some(("e_t", 2)), ..frame };
        assert!(bindings.evidence("cam", &signed).unwrap_err().contains("is a camera"));
        let [_, (_, json)] = bindings.evidence("cam", &frame).unwrap();
        let back = KeptSample::read(&json).unwrap();
        assert_eq!(
            (back.camera.as_deref(), back.device.as_deref(), back.receiver),
            (Some("USB Camera"), None, None)
        );
        let text = String::from_utf8(json).unwrap();
        assert!(!text.contains("\"device\""), "{text}");

        let old = br#"{"schema": "lince.bench-sample/1", "placement": "p1", "unit": "A",
            "device": "e_1", "key_epoch": 3, "signal": "r_e_1", "session": 1, "sequence": 7,
            "captured_at_ms": 1, "content_type": "image/jpeg", "file": "sequence-7.jpg",
            "bytes": 4, "sha256": "00", "receiver": {"device_ns": 1, "monotonic_ns": 2,
            "offset_ns": 1, "drift_ppm": 0.0, "error_ns": 1}, "age_ns": 1, "max_age_ms": 100,
            "verdict": "admitted", "retention": "consented"}"#;
        assert_eq!(KeptSample::read(old).unwrap().device.as_deref(), Some("e_1"));
    }
}
