//! NSM-154/1. Engineering strain and viscous internal strain are dimensionless.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    pub strain: f64,
    pub viscous: f64,
}
impl History {
    pub fn stress(self) -> f64 {
        1000. * self.strain + 10000. * self.strain.powi(3) + 400. * (self.strain - self.viscous)
    }
    pub fn energy(self) -> f64 {
        500. * self.strain.powi(2)
            + 2500. * self.strain.powi(4)
            + 200. * (self.strain - self.viscous).powi(2)
    }
    pub fn hold(&mut self, dt: f64) {
        self.viscous = (self.viscous + dt * self.strain) / (1. + dt)
    }
    pub fn strain_for(stress: f64, viscous: f64) -> f64 {
        let (mut lo, mut hi) = (-0.2, 0.2);
        for _ in 0..60 {
            let mid = (lo + hi) * 0.5;
            if (Self {
                strain: mid,
                viscous,
            })
            .stress()
                < stress
            {
                lo = mid
            } else {
                hi = mid
            }
        }
        (lo + hi) * 0.5
    }
}
