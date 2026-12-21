//! Original inputs for a cubic specimen and a separate uniaxial coupon.
use super::{Stiffness, elastic};
use crate::properties::material::{Property, Source};
use crate::Result;
use serde::{Deserialize, Serialize};

/// The increments are between two points in the elastic range. The reported
/// uncertainty is the combined standard uncertainty of the measured modulus.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "study", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ElasticRecord {
    Grain {
        run: String,
        constants: String,
        grain_m: f64,
    },
    Tension {
        sample: String,
        calibration: String,
        temperature_k: f64,
        gauge_mm: f64,
        width_mm: f64,
        thickness_mm: f64,
        delta_n: f64,
        elongation_mm: f64,
        uncertainty_gpa: f64,
    },
}

/// The original C11, C12, C44 followed by their unit, in GPa or Pa.
pub fn crystal(text: &str) -> Result<Stiffness> {
    let t = text.trim();
    let (numbers, unit) = if let Some(n) = t.strip_suffix("GPa") {
        (n, "GPa")
    } else if let Some(n) = t.strip_suffix("Pa") {
        (n, "Pa")
    } else {
        return Err(format!("{text:?}: give C11, C12, C44 with their unit, GPa or Pa"));
    };
    let values = numbers
        .split(',')
        .map(|n| {
            n.trim()
                .parse::<f64>()
                .map_err(|_| format!("{text:?}: {:?} is no number", n.trim()))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let [c11, c12, c44] = values[..] else {
        return Err(format!("{text:?}: a cubic grain states three constants, C11, C12, C44"));
    };
    Stiffness::cubic(c11, c12, c44, unit)
}

impl ElasticRecord {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 64 * 1024 {
            return Err("An elastic record exceeds 64 KiB".into());
        }
        let record: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        record.check()?;
        Ok(record)
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        self.check()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Self::read(&bytes)?;
        Ok(bytes)
    }

    fn check(&self) -> Result<()> {
        match self {
            Self::Grain { run, constants, grain_m } => {
                if run.trim().is_empty() || !grain_m.is_finite() || *grain_m <= 0. {
                    return Err("Give the specimen run and a positive grain size".into());
                }
                let c = crystal(constants)?;
                elastic(&c, constants, run, "check", (1., 1.), *grain_m)?;
            }
            Self::Tension { .. } => {
                self.property("check", "check")?;
            }
        }
        Ok(())
    }

    /// A recorded source supports only the property it actually produced.
    pub fn confirms(&self, property: &Property) -> Result<bool> {
        let path = property.source.evidence();
        match self {
            Self::Grain { constants, grain_m, .. } => {
                let inputs = crystal(constants)?;
                Ok(elastic(&inputs, constants, path, &property.revision, property.valid_k, *grain_m)?
                    .into_iter().any(|value| &value.si == property))
            }
            Self::Tension { .. } => Ok(&self.property(path, &property.revision)? == property),
        }
    }

    /// Recover E = (ΔF/A)/(ΔL/L) in Pa from the saved independent observations.
    pub fn property(&self, path: &str, revision: &str) -> Result<Property> {
        let Self::Tension {
            sample, calibration, temperature_k, gauge_mm, width_mm, thickness_mm,
            delta_n, elongation_mm, uncertainty_gpa,
        } = self else {
            return Err("A grain calculation cannot serve as a tensile coupon".into());
        };
        if sample.trim().is_empty() || calibration.trim().is_empty() {
            return Err("Identify the tensile coupon and instrument calibration".into());
        }
        if [temperature_k, gauge_mm, width_mm, thickness_mm, delta_n, elongation_mm, uncertainty_gpa]
            .into_iter().any(|x| !x.is_finite() || *x <= 0.)
        {
            return Err("Tensile dimensions, increments, temperature and uncertainty must be positive".into());
        }
        let stress_pa = delta_n / (width_mm * thickness_mm) * 1e6;
        let strain = elongation_mm / gauge_mm;
        let modulus = stress_pa / strain;
        if !(modulus.is_finite() && modulus > 0.) {
            return Err("The tensile record has no finite positive modulus".into());
        }
        Property::new(
            "youngs_modulus.coupon", "Pa", modulus, uncertainty_gpa * 1e9,
            (*temperature_k, *temperature_k), Source::Measured { coupon: path.into() }, revision,
        )
    }
}

#[test]
fn recorded_grains_and_tensile_data_do_not_substitute_for_each_other() {
    let run = ElasticRecord::Grain {
        run: "Cubic reference".into(),
        constants: "120, 40, 40 GPa".into(),
        grain_m: 30e-6,
    };
    let grain = ElasticRecord::read(&run.write().unwrap()).unwrap();
    let tensile = ElasticRecord::Tension {
        sample: "T1".into(),
        calibration: "F3, E8".into(),
        temperature_k: 293.15,
        gauge_mm: 100.,
        width_mm: 10.,
        thickness_mm: 2.,
        delta_n: 2040.,
        elongation_mm: 0.1,
        uncertainty_gpa: 1.1,
    };
    let raw = tensile.write().unwrap();
    let test = ElasticRecord::read(&raw).unwrap();
    let mut modulus = test.property("evidence/tensile", "1").unwrap();
    // 102 MPa at 1 millistrain.
    assert_eq!(modulus.value, 102e9);
    assert_eq!(modulus.uncertainty, Some(1.1e9));
    assert_eq!(modulus.valid_k, (293.15, 293.15));
    assert!(test.confirms(&modulus).unwrap());
    assert!(!grain.confirms(&modulus).unwrap());
    assert!(grain.property("evidence/tensile", "1").is_err());
    modulus.value = 100e9;
    assert!(!test.confirms(&modulus).unwrap());
    for field in [
        "temperature_k", "gauge_mm", "width_mm", "thickness_mm", "delta_n",
        "elongation_mm", "uncertainty_gpa", "calibration", "sample",
    ] {
        let mut damaged: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        damaged[field] = if damaged[field].is_string() {
            serde_json::json!(" ")
        } else {
            serde_json::json!(0)
        };
        assert!(ElasticRecord::read(&serde_json::to_vec(&damaged).unwrap()).is_err(), "{field}");
    }
}
