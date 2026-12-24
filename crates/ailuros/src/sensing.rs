//! What a sensor's calibration keeps with the project (Ailuros 16 "A Workspace on the table":
//! `institute/trails/final/ailuros/16-sensing.lingua`, the second Rust implementation checkbox).
//!
//! **A calibration revision names what an observation was taken under** ([`revision`]): the
//! physical unit, the instant its installation began and, when one is recorded, a digest of the
//! installation's pose calibration, the transform the person selected. A new unit, a new
//! installation or a new transform is a new revision, so an observation kept under one is never
//! read as taken under another.
//!
//! **Calibration observations are evidence, and only when permitted** ([`Calibration`]). The
//! reference points a person captured, the lens, the mounting frame they were checked against,
//! the pose error and the fitted transform are kept as one record under
//! `evidence/calibration/<placement>/session-<n>/`, written only while the bound session retains
//! consented samples ([`Retention::Consented`]) and only for the unit bound there. The selected
//! transform itself is design data and lives in `assembly/scene.json` as the installation's pose
//! calibration, never here.
//!
//! ```json
//! { "schema": "lince.sensor-calibration/1", "placement": "…", "unit": "U-1", "session": 1,
//!   "revision": "U-1 installed from 1 · no pose calibration",
//!   "lens": { "focal": [800, 800], "centre": [320, 240], "at": [640, 480], "distortion": [0, 0] },
//!   "mounting": { "at_m": [0, 0, 1], "rotation": [1, 0, 0, 0] },
//!   "points": [ { "base_m": [0.1, 0, 0], "pixel": [408, 240], "frame": [640, 480],
//!                 "sequence": 7, "age_ms": 30,
//!                 "revision": "U-1 installed from 1 · no pose calibration",
//!                 "miss_px": 8.0, "miss_mm": 10.0 } ],
//!   "worst_px": 8.0, "worst_mm": 10.0, "rms_px": 4.6,
//!   "fitted": { "at_m": [0.01, 0, 1], "rotation": [1, 0, 0, 0] }, "retention": "consented" }
//! ```
//!
//! No credential, key, grant or frame is part of it: only what the person measured.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Result;
use crate::bench::{Bindings, Kind, Retention};

/// The schema of a calibration record this build writes and reads.
pub const SCHEMA: &str = "lince.sensor-calibration/1";

/// The calibration revision of `unit`, installed from instant `from`, with the pose calibration
/// `pose` (metres and a unit quaternion in the placement's frame) when one is recorded.
pub fn revision(unit: &str, from: u64, pose: Option<([f64; 3], [f64; 4])>) -> String {
    match pose {
        None => format!("{unit} installed from {from} · no pose calibration"),
        Some((at, rotation)) => {
            let mut hash = Sha256::new();
            for v in at.iter().chain(rotation.iter()) {
                hash.update(v.to_le_bytes());
            }
            let digest: String = hash
                .finalize()
                .iter()
                .take(6)
                .map(|b| format!("{b:02x}"))
                .collect();
            format!("{unit} installed from {from} · pose calibration {digest}")
        }
    }
}

/// A camera's lens as the calibration used it: focal lengths and principal point in pixels at
/// the frame size `at`, and the radial distortion k1, k2.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lens {
    pub focal: [f64; 2],
    pub centre: [f64; 2],
    pub at: [u32; 2],
    pub distortion: [f64; 2],
}

/// A rigid camera-to-base pose: metres and a unit quaternion `[x, y, z, w]`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub at_m: [f64; 3],
    pub rotation: [f64; 4],
}

/// One captured reference point: where it was surveyed, where it was marked, in which frame,
/// how old that frame was and, when a pose error was computed, how far the mounting frame missed
/// it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub base_m: [f64; 3],
    pub pixel: [f64; 2],
    pub frame: [u32; 2],
    pub sequence: u64,
    pub age_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_ms: Option<u64>,
    /// The calibration revision the frame was taken under.
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss_mm: Option<f64>,
}

/// One calibration of a bound camera, as kept under `evidence/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    pub schema: String,
    pub placement: String,
    pub unit: String,
    pub session: u32,
    /// The calibration revision the points were captured under.
    pub revision: String,
    pub lens: Lens,
    /// The mounting frame from 05 the points were checked against.
    pub mounting: Pose,
    pub points: Vec<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rms_px: Option<f64>,
    /// The camera-to-base pose fitted to the points, when one was fitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fitted: Option<Pose>,
    pub retention: Retention,
}

impl Calibration {
    /// The folder the calibrations of `placement`'s `session` are kept in.
    pub fn folder(placement: &str, session: u32) -> String {
        format!(
            "evidence/calibration/{}/session-{session}",
            placement.replace('/', ".")
        )
    }

    /// The path of the `number`th calibration of `placement`'s `session`, counted from 1.
    pub fn path(placement: &str, session: u32, number: usize) -> String {
        format!(
            "{}/calibration-{number}.json",
            Calibration::folder(placement, session)
        )
    }

    /// Reads a record written by [`Calibration::evidence`].
    pub fn read(bytes: &[u8]) -> Result<Calibration> {
        let record: Calibration = serde_json::from_slice(bytes)
            .map_err(|e| format!("A calibration record does not read: {e}"))?;
        if record.schema != SCHEMA {
            return Err(format!(
                "A calibration record declares {:?}; this build reads {SCHEMA}",
                record.schema
            ));
        }
        Ok(record)
    }

    /// The record as evidence of `bindings`' placement, numbered `number`: its path and bytes.
    /// Refused unless a camera is bound there in this record's session, its unit is this
    /// record's, and the session retains consented samples. The record's retention is the
    /// session's.
    pub fn evidence(&self, bindings: &Bindings, number: usize) -> Result<(String, Vec<u8>)> {
        let binding = bindings.of(&self.placement).ok_or_else(|| {
            "Bind a device to this placement before keeping its calibration".to_owned()
        })?;
        if binding.kind != Kind::Camera {
            return Err(format!(
                "{} is a {}; only a camera's calibration observations are kept",
                binding.unit,
                binding.kind.name()
            ));
        }
        if binding.session != self.session || binding.unit != self.unit {
            return Err(format!(
                "The calibration is of {} in session {}, and {} is bound there in session {} \
                 now: it was not kept",
                self.unit, self.session, binding.unit, binding.session
            ));
        }
        if binding.retention != Retention::Consented {
            return Err(format!(
                "Session {} retains nothing; choose Retain consented samples before keeping its \
                 calibration observations",
                binding.session
            ));
        }
        if self.points.is_empty() {
            return Err("The calibration captured no reference point, so there is nothing to keep".into());
        }
        if number == 0 {
            return Err("Calibrations are counted from 1".into());
        }
        let record = Calibration {
            schema: SCHEMA.to_owned(),
            retention: binding.retention,
            ..self.clone()
        };
        let mut json = serde_json::to_vec_pretty(&record)
            .map_err(|e| format!("The calibration record could not be written: {e}"))?;
        json.push(b'\n');
        Ok((
            Calibration::path(&self.placement, self.session, number),
            json,
        ))
    }
}

/// A lens calibration, kept with its camera (Ailuros 16 "Keep lens calibration with its
/// camera"): by the unit's serial, never by the placement or the binding, so the camera takes its
/// lens wherever it is installed and a replacement standing in its place never inherits it. A
/// different lens on the same camera is a new `revision`, counted from 1, and every pose
/// selected with an earlier one no longer holds. Kept in `bench/devices.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptLens {
    pub unit: String,
    pub revision: u32,
    pub lens: Lens,
}

// Every number is checked finite before a lens is kept ([`KeptLens::check`]).
impl Eq for KeptLens {}

impl KeptLens {
    /// Whether the lens can project anything: a named unit, a revision from 1, positive finite
    /// focal lengths, a finite principal point and distortion and a frame of some size.
    pub fn check(&self) -> Result<()> {
        if self.unit.trim().is_empty() || self.unit.chars().any(char::is_control) {
            return Err("A kept lens names the camera unit it belongs to".into());
        }
        if self.revision == 0 {
            return Err(format!("The lens of {} is counted from revision 1", self.unit));
        }
        let l = &self.lens;
        if l.focal.iter().any(|f| !f.is_finite() || *f <= 0.0)
            || l.centre.iter().chain(&l.distortion).any(|v| !v.is_finite())
            || l.at.contains(&0)
        {
            return Err(format!(
                "The lens of {} needs positive focal lengths, a finite principal point and \
                 distortion, and the frame size they hold for",
                self.unit
            ));
        }
        Ok(())
    }
}

/// The camera-to-base pose selected for one installation of a camera, with what it was measured
/// against (Ailuros 16): the mounting pose stays with the observed installation. It holds only
/// while the same unit stands in the same installation, its lens is still the `lens_revision`
/// it was fitted with and the placement's mounting frame from 05 (`mount`, without any pose
/// calibration) has not moved. It supplies no spatial observation until it is `verified` at
/// independent reference points. Kept in `bench/devices.json`; the transform itself is the
/// installation's pose calibration in `assembly/scene.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedPose {
    pub placement: String,
    pub unit: String,
    /// The instant the installation it was selected for began.
    pub installed_from: u64,
    pub lens_revision: u32,
    /// The placement's mounting frame in the base frame when the pose was selected.
    pub mount: Pose,
    /// The camera-to-base pose selected.
    pub camera: Pose,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<Verified>,
}

// Every number is checked finite before a pose is kept ([`SelectedPose::check`]).
impl Eq for SelectedPose {}

/// How a selected pose was verified: the surveyed points, metres in the base frame, none of them
/// used to fit it, and how far the worst one landed from its survey under the tolerance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verified {
    pub points_m: Vec<[f64; 3]>,
    pub worst_px: f64,
    pub worst_mm: f64,
    pub tolerance_mm: f64,
}

impl SelectedPose {
    /// Whether the record is whole: named, from instant 1, finite rigid poses and, when
    /// verified, at least three finite points within a positive tolerance.
    pub fn check(&self) -> Result<()> {
        let plain = |v: &str| !v.trim().is_empty() && !v.chars().any(char::is_control);
        if !plain(&self.placement) || !plain(&self.unit) {
            return Err("A selected pose names its placement and camera unit".into());
        }
        if self.installed_from == 0 || self.lens_revision == 0 {
            return Err(format!(
                "The pose of {} names an installation and a lens revision, each from 1",
                self.placement
            ));
        }
        for pose in [&self.mount, &self.camera] {
            let length = pose.rotation.iter().map(|q| q * q).sum::<f64>().sqrt();
            if pose.at_m.iter().chain(&pose.rotation).any(|v| !v.is_finite())
                || (length - 1.0).abs() > 1e-6
            {
                return Err(format!(
                    "The pose of {} is no finite rigid pose",
                    self.placement
                ));
            }
        }
        if let Some(v) = &self.verified {
            if v.points_m.len() < 3
                || v.points_m
                    .iter()
                    .flatten()
                    .chain([&v.worst_px, &v.worst_mm])
                    .any(|x| !x.is_finite())
                || !v.tolerance_mm.is_finite()
                || v.tolerance_mm <= 0.0
                || v.worst_mm > v.tolerance_mm
            {
                return Err(format!(
                    "The pose of {} is recorded as verified without three finite points inside \
                     a positive tolerance",
                    self.placement
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{Candidate, LocalCamera, Profile};

    fn record() -> Calibration {
        Calibration {
            schema: SCHEMA.to_owned(),
            placement: "p1".into(),
            unit: "U".into(),
            session: 1,
            revision: revision("U", 1, None),
            lens: Lens {
                focal: [800.0, 800.0],
                centre: [320.0, 240.0],
                at: [640, 480],
                distortion: [0.0, 0.0],
            },
            mounting: Pose {
                at_m: [0.0, 0.0, 1.0],
                rotation: [1.0, 0.0, 0.0, 0.0],
            },
            points: vec![Point {
                base_m: [0.1, 0.0, 0.0],
                pixel: [408.0, 240.0],
                frame: [640, 480],
                sequence: 7,
                age_ms: 30,
                bound_ms: None,
                revision: revision("U", 1, None),
                miss_px: Some(8.0),
                miss_mm: Some(10.0),
            }],
            worst_px: Some(8.0),
            worst_mm: Some(10.0),
            rms_px: Some(8.0),
            fitted: None,
            retention: Retention::Nothing,
        }
    }

    #[test]
    fn a_calibration_is_kept_only_while_its_session_retains_consented_samples() {
        let mut bindings = Bindings::read(None).unwrap();
        bindings
            .bind(
                "p1",
                Profile::UsbCamera,
                &Candidate::Workspace(LocalCamera {
                    name: "USB Camera".into(),
                }),
                "U",
            )
            .unwrap();
        let refused = record().evidence(&bindings, 1).unwrap_err();
        assert!(refused.contains("retains nothing"), "{refused}");
        bindings.retain("p1", Retention::Consented).unwrap();
        let (path, json) = record().evidence(&bindings, 2).unwrap();
        assert_eq!(path, "evidence/calibration/p1/session-1/calibration-2.json");
        let back = Calibration::read(&json).unwrap();
        assert_eq!(back.retention, Retention::Consented);
        assert_eq!(back.points, record().points);
        let text = String::from_utf8(json).unwrap();
        for secret in ["token", "grant", "key_epoch", "/home/"] {
            assert!(!text.contains(secret), "the record carries no {secret}");
        }
        // Another unit or a later session keeps nothing of this one.
        let other = Calibration {
            unit: "V".into(),
            ..record()
        };
        assert!(other.evidence(&bindings, 1).unwrap_err().contains("was not kept"));
    }

    #[test]
    fn a_new_unit_installation_or_transform_is_a_new_revision() {
        let none = revision("U", 1, None);
        assert_eq!(none, "U installed from 1 · no pose calibration");
        assert_ne!(revision("V", 1, None), none);
        assert_ne!(revision("U", 2, None), none);
        let a = revision("U", 1, Some(([0.01, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])));
        let b = revision("U", 1, Some(([0.02, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])));
        assert!(a.starts_with("U installed from 1 · pose calibration "));
        assert_ne!(a, b);
        assert_eq!(
            a,
            revision("U", 1, Some(([0.01, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])))
        );
    }
}
