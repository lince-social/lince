//! Which enrolled device stands in which placement of a project (Ailuros 03 "A working computer on
//! the bench", **Bind device**: `institute/trails/ailuros/03-bench.lingua`).
//!
//! The project keeps one record per bound placement in `bench/devices.json`, beside the virtual
//! build of `bench/layout.json` and `bench/contacts.csv`: this file is the *observed* prototype,
//! which unit was fitted where. It names the unit and the Karma device it was enrolled as, never
//! a key, token or grant, so a project can travel and be reopened anywhere. Whether the device is
//! reachable, and whether its access is enabled, is decided locally each time; a reopened binding
//! is present and inactive.
//!
//! ```json
//! {
//!   "schema": "lince.bench-devices/1",
//!   "bindings": [
//!     { "placement": "…", "device": "e_…", "unit": "A", "signal": "r_…", "kind": "camera",
//!       "session": 1, "retention": "nothing" }
//!   ]
//! }
//! ```
//!
//! **A binding has a session.** The first binding of a placement is session 1 and every rebinding
//! starts the next, whichever unit it fits, so a delayed message from an earlier session can be
//! refused rather than accepted late. A new session retains nothing until the operator chooses: a
//! unit never inherits its predecessor's retention, access or calibration.
//!
//! **Begin with a camera.** A device is bound when Karma lists a memory-only JPEG stream for its
//! Signal. A device publishing scalar readings is the separate Rust sensor head, which arrives
//! with the firmware of stage 14, and is refused here with that reason.
//!
//! **The expected interface is design data.** Beside the bindings the file keeps, per placement,
//! the [`Interface`] whatever unit stands there must offer: what it observes, the content type,
//! the oldest observation a consumer takes and the largest frame. It stays when the unit changes.
//!
//! **A live binding resolves locally** ([`Binding::resolve`]): against the enrolment this Cell
//! holds now, never against anything the file says about access. A frame is admitted to the
//! session only from the bound device under the key epoch it resolved to ([`Binding::source`]).
//!
//! **A consented sample is evidence** ([`Bindings::evidence`]): the observation's bytes and a
//! timing record under `evidence/bench/`, written only while the session's retention is
//! [`Retention::Consented`] and only for a sample of the bound unit.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Result;

/// Where a project keeps its bound devices.
pub const PATH: &str = "bench/devices.json";
/// The schema this build reads and writes.
pub const SCHEMA: &str = "lince.bench-devices/1";

/// What a bound device observes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A camera whose frames arrive as JPEG on a memory-only Signal stream.
    Camera,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
        }
    }
}

/// What a placement expects of the unit standing in it: design data, kept when the unit changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub placement: String,
    pub kind: Kind,
    /// The content type its observations arrive as.
    pub content_type: String,
    /// The oldest an observation may be, on the receiver's clock and with its whole bound, when
    /// a consumer of this placement takes it. Milliseconds.
    pub max_age_ms: u64,
    /// The largest frame it may deliver, width and height in pixels.
    pub max_frame: [u32; 2],
}

impl Interface {
    /// 03's bench consumer: "samples at most 100 ms old".
    pub const CAMERA_MAX_AGE_MS: u64 = 100;
    /// The largest frame the Cell's receiver decodes.
    pub const CAMERA_MAX_FRAME: [u32; 2] = [1920, 1080];

    /// The interface a placement first bound to a unit of `kind` expects.
    pub fn expected(placement: &str, kind: Kind) -> Interface {
        match kind {
            Kind::Camera => Interface {
                placement: placement.to_owned(),
                kind,
                content_type: "image/jpeg".into(),
                max_age_ms: Interface::CAMERA_MAX_AGE_MS,
                max_frame: Interface::CAMERA_MAX_FRAME,
            },
        }
    }
}

/// An enrolled device as the Cell holding the project knows it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrolled {
    pub device: String,
    pub signal: String,
    pub key_epoch: i64,
    pub enabled: bool,
    pub expired: bool,
}

/// The receiver's placement of one observation's capture on its own monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    /// The device's own stamp, nanoseconds.
    pub device_ns: u64,
    /// The same instant on the receiver's monotonic clock.
    pub monotonic_ns: u64,
    pub offset_ns: i64,
    pub drift_ppm: f64,
    /// The bound on the whole timestamp.
    pub error_ns: u64,
}

/// One observation of a bound unit that the operator consents to keep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample<'a> {
    /// The enrolled device that signed it, as the receiver states it.
    pub device: &'a str,
    pub key_epoch: i64,
    pub sequence: u64,
    /// The device's own capture stamp, Unix milliseconds.
    pub captured_at_ms: i64,
    pub content_type: &'a str,
    pub bytes: &'a [u8],
    pub timing: Timing,
    /// Its age on the receiver's clock when it was kept.
    pub age_ns: u64,
    /// Whether a consumer of the placement's interface would have taken it, in words.
    pub verdict: &'a str,
}

/// The timing record kept beside a sample.
#[derive(Serialize)]
struct Record<'a> {
    schema: &'static str,
    placement: &'a str,
    unit: &'a str,
    device: &'a str,
    key_epoch: i64,
    signal: &'a str,
    session: u32,
    sequence: u64,
    captured_at_ms: i64,
    content_type: &'a str,
    file: &'a str,
    bytes: usize,
    sha256: String,
    receiver: Timing,
    age_ns: u64,
    max_age_ms: u64,
    verdict: &'a str,
    retention: Retention,
}

/// The schema of a sample's timing record.
pub const SAMPLE_SCHEMA: &str = "lince.bench-sample/1";

/// Which observations of a session may be kept. Retention is a choice the operator makes for a
/// session, never implied by having the data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retention {
    /// Keep nothing: observations are shown and discarded.
    #[default]
    Nothing,
    /// Keep the samples the operator consents to, with their timing, as evidence.
    Consented,
}

impl Retention {
    /// The choice in a builder's words.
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
    /// Resolves this binding against `found`, the local enrolment of its device, and answers the
    /// key epoch a live frame must be signed under. Access, Signal and enrolment are decided
    /// here, on this Cell, every time; nothing in the project grants them.
    pub fn resolve(&self, found: Option<&Enrolled>) -> Result<i64> {
        let Some(found) = found.filter(|f| f.device == self.device) else {
            return Err(format!(
                "Device {} ({}) is not enrolled in this Cell, so the binding cannot resolve here. \
                 Enroll a unit in Karma Castle and bind it to this placement",
                self.device, self.unit
            ));
        };
        if found.signal != self.signal {
            return Err(format!(
                "{} now publishes to Signal {}, not the bound {}; bind it again",
                self.unit, found.signal, self.signal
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

    /// Whether a frame signed by `device` under `key_epoch` belongs to this binding's session,
    /// whose device resolved to `resolved_epoch`. A frame with no stated source is refused.
    pub fn source(&self, device: Option<&str>, key_epoch: i64, resolved_epoch: i64) -> Result<()> {
        match device {
            None => Err(
                "the frame names no enrolled device, so it is not an observation of the bound unit"
                    .into(),
            ),
            Some(device) if device != self.device => Err(format!(
                "the frame comes from device {device}, not the bound unit {} ({})",
                self.unit, self.device
            )),
            Some(_) if key_epoch != resolved_epoch => Err(format!(
                "the frame is signed under key epoch {key_epoch}, and {} resolved to epoch \
                 {resolved_epoch}",
                self.unit
            )),
            Some(_) => Ok(()),
        }
    }
}

/// One placement and the unit standing in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// The placement, as the project's scene names its slot.
    pub placement: String,
    /// The Karma device the unit was enrolled as.
    pub device: String,
    /// The serial of the physical unit installed at the placement when it was bound: the same
    /// serial Physical units records for that installation (`lince_ailuros_project::units`).
    /// Observations name it; a recording row of another unit is the wrong unit.
    pub unit: String,
    /// The Signal the device publishes to.
    pub signal: String,
    pub kind: Kind,
    /// Counted from 1 per placement; every rebinding starts the next.
    pub session: u32,
    #[serde(default)]
    pub retention: Retention,
}

/// The stream Karma lists for a device's Signal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// `jpeg` or `scalar`, as the Signal stream is configured.
    pub value_type: String,
    /// Whether the stream reads from an upstream URL rather than from the device.
    pub upstream: bool,
}

/// An enrolled device, as the device choice offers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub uid: String,
    pub name: String,
    pub signal: String,
    /// `None` when Karma lists no stream for its Signal.
    pub stream: Option<Stream>,
}

impl Device {
    /// What the device can be bound as, or why it cannot be bound yet.
    pub fn kind(&self) -> Result<Kind> {
        let Some(stream) = &self.stream else {
            return Err(format!(
                "{} publishes to Signal {}, for which Karma lists no stream. Begin with a camera: \
                 give the device a memory-only JPEG Signal in Karma Castle, then bind it",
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
                "{} publishes scalar readings: it is the separate Rust sensor head, which is \
                 bound after stage 14 gives it its firmware. Begin with a camera",
                self.name
            )),
            other => Err(format!(
                "{} publishes {other:?} values, which this build cannot observe; begin with a \
                 camera",
                self.name
            )),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    bindings: Vec<Binding>,
    #[serde(default)]
    interfaces: Vec<Interface>,
}

/// Every bound placement of one project, in placement order, and the interface each placement
/// expects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    list: Vec<Binding>,
    interfaces: Vec<Interface>,
}

fn named(what: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().any(char::is_control) || value.len() > 256 {
        return Err(format!("A bench binding needs a {what} of plain text"));
    }
    Ok(())
}

impl Bindings {
    /// Reads `bench/devices.json`; a project without one has no bound placement.
    pub fn read(bytes: Option<&[u8]>) -> Result<Bindings> {
        let Some(bytes) = bytes else {
            return Ok(Bindings::default());
        };
        let file: File = serde_json::from_slice(bytes)
            .map_err(|e| format!("{PATH} is not a bench device record: {e}"))?;
        if file.schema != SCHEMA {
            return Err(format!(
                "{PATH} declares the schema {:?}; this build reads {SCHEMA}",
                file.schema
            ));
        }
        let mut list: Vec<Binding> = Vec::with_capacity(file.bindings.len());
        for binding in file.bindings {
            for (what, value) in [
                ("placement", &binding.placement),
                ("device", &binding.device),
                ("unit", &binding.unit),
                ("signal", &binding.signal),
            ] {
                named(what, value).map_err(|e| format!("{PATH}: {e}"))?;
            }
            if binding.session == 0 {
                return Err(format!(
                    "{PATH}: placement {} has session 0; sessions are counted from 1",
                    binding.placement
                ));
            }
            if list.iter().any(|b| b.placement == binding.placement) {
                return Err(format!(
                    "{PATH} binds placement {} twice; a placement holds one unit",
                    binding.placement
                ));
            }
            if let Some(other) = list.iter().find(|b| b.device == binding.device) {
                return Err(format!(
                    "{PATH} binds device {} to placements {} and {}; a unit stands in one \
                     placement at a time",
                    binding.device, other.placement, binding.placement
                ));
            }
            list.push(binding);
        }
        list.sort_by(|a, b| a.placement.cmp(&b.placement));
        let mut interfaces: Vec<Interface> = Vec::with_capacity(file.interfaces.len());
        for interface in file.interfaces {
            named("placement", &interface.placement).map_err(|e| format!("{PATH}: {e}"))?;
            named("content type", &interface.content_type).map_err(|e| format!("{PATH}: {e}"))?;
            if interface.max_age_ms == 0 || interface.max_frame.contains(&0) {
                return Err(format!(
                    "{PATH}: placement {} expects observations no older than 0 ms or frames of \
                     no size; nothing could meet it",
                    interface.placement
                ));
            }
            if interfaces.iter().any(|i| i.placement == interface.placement) {
                return Err(format!(
                    "{PATH} states the interface of placement {} twice",
                    interface.placement
                ));
            }
            interfaces.push(interface);
        }
        for binding in &list {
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
        Ok(Bindings { list, interfaces })
    }

    /// The bytes of `bench/devices.json`: the same bindings always give the same bytes.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(&File {
            schema: SCHEMA.to_owned(),
            bindings: self.list.clone(),
            interfaces: self.interfaces.clone(),
        })
        .map_err(|e| format!("{PATH} could not be written: {e}"))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Every binding, in placement order.
    pub fn all(&self) -> &[Binding] {
        &self.list
    }

    /// The binding of `placement`.
    pub fn of(&self, placement: &str) -> Option<&Binding> {
        self.list.iter().find(|b| b.placement == placement)
    }

    /// The interface `placement` expects, whether or not a unit stands in it now.
    pub fn interface(&self, placement: &str) -> Option<&Interface> {
        self.interfaces.iter().find(|i| i.placement == placement)
    }

    /// The two evidence members that keep `sample` of `placement`: the observation's bytes and
    /// its timing record, at paths named by placement, session and sequence.
    ///
    /// Refused unless a unit is bound there, its session retains consented samples, the sample
    /// was signed by that unit and arrives as the placement's interface expects.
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
        if sample.device != binding.device {
            return Err(format!(
                "The sample comes from device {}, not the bound unit {} ({})",
                sample.device, binding.unit, binding.device
            ));
        }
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
            _ => "bin",
        };
        let folder = format!(
            "evidence/bench/{}/session-{}",
            placement.replace('/', "."),
            binding.session
        );
        let name = format!("sequence-{}.{extension}", sample.sequence);
        let record = Record {
            schema: SAMPLE_SCHEMA,
            placement,
            unit: &binding.unit,
            device: sample.device,
            key_epoch: sample.key_epoch,
            signal: &binding.signal,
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
        };
        let mut json = serde_json::to_vec_pretty(&record)
            .map_err(|e| format!("The sample's timing record could not be written: {e}"))?;
        json.push(b'\n');
        Ok([
            (format!("{folder}/{name}"), sample.bytes.to_vec()),
            (format!("{folder}/sequence-{}.json", sample.sequence), json),
        ])
    }

    /// Binds `device`, enrolled for the physical unit `unit` (its serial), to `placement` under a
    /// new session.
    ///
    /// The session is the placement's next one: 1 the first time, one more than its current
    /// session on every rebinding, even of the same unit. The new session retains nothing. A
    /// device already standing in another placement is refused rather than moved silently.
    pub fn bind(&mut self, placement: &str, device: &Device, unit: &str) -> Result<&Binding> {
        named("placement", placement)?;
        named("device", &device.uid)?;
        named("unit serial", unit)?;
        named("Signal", &device.signal)?;
        let kind = device.kind()?;
        if let Some(expected) = self.interface(placement)
            && expected.kind != kind
        {
            return Err(format!(
                "Placement {placement} expects a {}, and {} is a {}",
                expected.kind.name(),
                device.name,
                kind.name()
            ));
        }
        if let Some(other) = self
            .list
            .iter()
            .find(|b| b.device == device.uid && b.placement != placement)
        {
            return Err(format!(
                "{} already stands in placement {}; a unit stands in one placement at a time, so \
                 bind another unit here or rebind that placement first",
                device.name, other.placement
            ));
        }
        let session = match self.of(placement) {
            Some(current) => current.session.checked_add(1).ok_or_else(|| {
                format!("Placement {placement} has used every session number")
            })?,
            None => 1,
        };
        let binding = Binding {
            placement: placement.to_owned(),
            device: device.uid.clone(),
            unit: unit.trim().to_owned(),
            signal: device.signal.clone(),
            kind,
            session,
            retention: Retention::Nothing,
        };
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

    /// Records the operator's retention choice for the current session of `placement`.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(uid: &str, name: &str) -> Device {
        Device {
            uid: uid.into(),
            name: name.into(),
            signal: format!("r_{uid}"),
            stream: Some(Stream {
                value_type: "jpeg".into(),
                upstream: false,
            }),
        }
    }

    #[test]
    fn a_record_that_binds_one_unit_twice_or_a_placement_twice_is_refused() {
        let mut bindings = Bindings::default();
        bindings.bind("p1", &camera("e_1", "A"), "A").unwrap();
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
        file["schema"] = "lince.bench-devices/2".into();
        let newer = serde_json::to_vec(&file).unwrap();
        assert!(Bindings::read(Some(&newer)).unwrap_err().contains("this build reads"));
    }

    /// 03, the second checkbox: the binding resolves only against this Cell's enrolment, a frame
    /// is admitted only from the resolved device and epoch, a sample is kept as evidence only
    /// under consent, and the expected interface stays when the unit changes.
    #[test]
    fn a_binding_resolves_locally_and_only_a_consented_sample_of_its_unit_is_evidence() {
        let mut bindings = Bindings::default();
        bindings.bind("p1", &camera("e_1", "A"), "A").unwrap();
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
            device: "e_1",
            key_epoch: 3,
            sequence: 7,
            captured_at_ms: 1_900_000_000_210,
            content_type: "image/jpeg",
            bytes: &[0xff, 0xd8, 0xff, 0xd9],
            timing,
            age_ns: 40_000_000,
            verdict: "admitted",
        };
        assert!(bindings.evidence("p1", &sample).unwrap_err().contains("retains nothing"));
        bindings.retain("p1", Retention::Consented).unwrap();
        let other = Sample { device: "e_2", ..sample };
        assert!(bindings.evidence("p1", &other).unwrap_err().contains("not the bound unit"));
        let scalar = Sample { content_type: "text/decimal", ..sample };
        assert!(bindings.evidence("p1", &scalar).unwrap_err().contains("expects image/jpeg"));
        let [(frame, bytes), (record, json)] = bindings.evidence("p1", &sample).unwrap();
        assert_eq!(frame, "evidence/bench/p1/session-1/sequence-7.jpg");
        assert_eq!(record, "evidence/bench/p1/session-1/sequence-7.json");
        assert_eq!(bytes, sample.bytes);
        let kept: serde_json::Value = serde_json::from_slice(&json).unwrap();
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

        // A new unit in the placement keeps the interface the placement expects.
        let before = bindings.interface("p1").unwrap().clone();
        bindings.bind("p1", &camera("e_2", "B"), "B").unwrap();
        assert_eq!(bindings.interface("p1"), Some(&before));
        let back = Bindings::read(Some(&bindings.bytes().unwrap())).unwrap();
        assert_eq!(back, bindings);
        let mut file: serde_json::Value = serde_json::from_slice(&bindings.bytes().unwrap()).unwrap();
        file["interfaces"] = serde_json::json!([]);
        let bare = serde_json::to_vec(&file).unwrap();
        assert!(Bindings::read(Some(&bare)).unwrap_err().contains("states no interface"));
    }
}
