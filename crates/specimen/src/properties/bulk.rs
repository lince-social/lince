//! Density from a balance and a volume measurement at stated conditions.
//! The two input gradients propagate their covariance through the quotient.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    pub material: String,
    pub source: String,
    pub conditions: String,
    pub mass_g: f64,
    pub sigma_g: f64,
    pub volume_cm3: f64,
    pub sigma_cm3: f64,
    pub correlation: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct Density {
    pub kg_m3: f64,
    pub sigma_kg_m3: f64,
}
#[derive(Clone, Copy)]
struct Dual {
    value: f64,
    gradient: [f64; 2],
}
impl std::ops::Div for Dual {
    type Output = Self;
    fn div(self, other: Self) -> Self {
        let ratio = self.value / other.value;
        Self {
            value: ratio,
            gradient: std::array::from_fn(|i| {
                (self.gradient[i] - ratio * other.gradient[i]) / other.value
            }),
        }
    }
}
impl Measurement {
    pub fn resolve(&self) -> Result<Density, String> {
        if [&self.material, &self.source, &self.conditions]
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 4096)
            || ![self.mass_g, self.volume_cm3]
                .iter()
                .all(|x| x.is_finite() && *x > 0.)
            || ![self.sigma_g, self.sigma_cm3]
                .iter()
                .all(|x| x.is_finite() && *x >= 0.)
            || !(-1.0..=1.).contains(&self.correlation)
        {
            return Err("invalid mass, volume, uncertainty, covariance or evidence".into());
        }
        let q = Dual {
            value: self.mass_g,
            gradient: [1., 0.],
        } / Dual {
            value: self.volume_cm3,
            gradient: [0., 1.],
        };
        let [a, b] = [q.gradient[0] * self.sigma_g, q.gradient[1] * self.sigma_cm3];
        let sigma = (a + self.correlation * b)
            .hypot(b * (1. - self.correlation * self.correlation).sqrt())
            * 1000.;
        let value = q.value * 1000.;
        if !value.is_finite() || !sigma.is_finite() {
            return Err("unrepresentable density or uncertainty".into());
        }
        Ok(Density {
            kg_m3: value,
            sigma_kg_m3: sigma,
        })
    }
    /// The candidate readings must have independent measurement errors between runs.
    pub fn compare(&self, other: &Self) -> Result<String, String> {
        if self.material != other.material || self.conditions != other.conditions {
            return Err("different material or conditions".into());
        }
        let a = self.resolve()?;
        let b = other.resolve()?;
        let diff = (a.kg_m3 - b.kg_m3).abs();
        let band = 1.96 * a.sigma_kg_m3.hypot(b.sigma_kg_m3);
        Ok(format!(
            "{}: |Δρ| {diff:.3} kg/m³, 95% normal difference interval ±{band:.3} kg/m³ (independent runs)",
            if diff <= band {
                "compatible"
            } else {
                "conflicting"
            }
        ))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    pub chosen: Measurement,
    pub comparison: Option<Measurement>,
}
impl Assignment {
    pub fn summary(&self) -> Result<String, String> {
        let p = self.chosen.resolve()?;
        let mut s = format!(
            "{} · ρ {:.3} ± {:.3} kg/m³ (one standard uncertainty, normal) · {} · {}",
            self.chosen.material,
            p.kg_m3,
            p.sigma_kg_m3,
            self.chosen.conditions,
            self.chosen.source
        );
        if let Some(c) = &self.comparison {
            s.push_str(&format!(" · {}", self.chosen.compare(c)?))
        }
        Ok(s)
    }
}
