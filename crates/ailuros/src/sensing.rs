use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Result;
use crate::bench::{Bindings, Kind, Retention};

pub const SCHEMA: &str = "lince.sensor-calibration/1";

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lens {
    pub focal: [f64; 2],
    pub centre: [f64; 2],
    pub at: [u32; 2],
    pub distortion: [f64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub at_m: [f64; 3],
    pub rotation: [f64; 4],
}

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
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    pub schema: String,
    pub placement: String,
    pub unit: String,
    pub session: u32,
    pub revision: String,
    pub lens: Lens,
    pub mounting: Pose,
    pub points: Vec<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rms_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fitted: Option<Pose>,
    pub retention: Retention,
}

impl Calibration {
    pub fn folder(placement: &str, session: u32) -> String {
        format!(
            "evidence/calibration/{}/session-{session}",
            placement.replace('/', ".")
        )
    }

    pub fn path(placement: &str, session: u32, number: usize) -> String {
        format!(
            "{}/calibration-{number}.json",
            Calibration::folder(placement, session)
        )
    }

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptLens {
    pub unit: String,
    pub revision: u32,
    pub lens: Lens,
}

impl Eq for KeptLens {}

impl KeptLens {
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedPose {
    pub placement: String,
    pub unit: String,
    pub installed_from: u64,
    pub lens_revision: u32,
    pub mount: Pose,
    pub camera: Pose,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<Verified>,
}

impl Eq for SelectedPose {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verified {
    pub points_m: Vec<[f64; 3]>,
    pub worst_px: f64,
    pub worst_mm: f64,
    pub tolerance_mm: f64,
}

impl SelectedPose {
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
