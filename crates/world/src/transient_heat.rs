//! Implicit axial conduction. Half-capacity end nodes carry combined film and radiation
//! to the same enclosure on both ends. Other slab faces are insulated.
//!
//! ## Bounded runs and the single-temperature projection (Ailuros 07, Fidelity.lingua)
//!
//! [`run`] advances a slab for a fixed number of steps inside a study's element and wall-clock
//! budget, and reports the heat stored over the whole run. [`project`] reduces a temperature
//! profile to one temperature: it keeps the mean and the stored heat, and it **rejects** the
//! reduction when the local deviation from that mean exceeds the limit the study declared, or when
//! the Biot number exceeds the strict [`BIOT_LIMIT`]. A rejected projection still carries its
//! numbers, so the mean and the stored heat stay inspectable while the approximation does not.
//!
//! [`Slab::admits`] is the geometry precondition of [`crate::steady_heat::admits`]: a rod is not a
//! slab. It gates [`run`], not [`Slab::advance`], whose existing callers declare their own domain.

use crate::study::{Error as StudyError, StudySettings};
use crate::steady_heat::{SlabGeometry, Violation, admits};
use std::time::Instant;
#[derive(Clone, Copy, Debug)]
pub struct Slab {
    pub length: f64,
    pub area: f64,
    pub k: f64,
    pub density: f64,
    pub cp: f64,
    pub source_w: f64,
    pub ambient: f64,
    pub film: f64,
    pub emissivity: f64,
}
/// Implicit evolution for slabs connected by finite thermal contacts.
pub fn run_connected(network: &crate::connected_heat::Network, dt: f64, steps: usize, settings: &StudySettings)
    -> Result<crate::connected_heat::Trace, String> {
    crate::connected_heat::solve(network, Some((dt,steps)), settings)
}

/// The strict limit on the Biot number for reducing a field to one temperature. The classical
/// lumped-capacitance limit is 0.1; this one is half of it, so 0.05 is admitted and 0.1 is not.
pub const BIOT_LIMIT: f64 = 0.05;

/// A temperature field reduced to one temperature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reduction {
    pub mean_k: f64,
    /// The heat the capacity holds at that mean, joules.
    pub stored_j: f64,
    /// The greatest local departure from the mean, kelvin.
    pub deviation_k: f64,
    pub biot: f64,
}

impl Reduction {
    /// Whether the original field can be recovered from this one temperature, or must be
    /// recomputed. Only a uniform field can be recovered.
    pub fn recoverable(&self) -> bool {
        self.deviation_k == 0.
    }
}

/// What the projection decided. A rejection keeps the numbers it measured.
#[derive(Clone, Debug, PartialEq)]
pub enum Projection {
    Accepted(Reduction),
    Rejected { reason: String, reduction: Reduction },
}

impl Projection {
    pub fn reduction(&self) -> Reduction {
        match self {
            Self::Accepted(r) => *r,
            Self::Rejected { reduction, .. } => *reduction,
        }
    }

    pub fn accepted(&self) -> bool {
        matches!(self, Self::Accepted(_))
    }
}

/// Projects a temperature profile onto one temperature, with the stored heat its capacity holds.
///
/// `rise_k` is the profile across the thickness, end nodes included; its mean is taken with the
/// same half-weight ends [`Slab::mean`] uses, so a linear profile reduces to its midpoint.
pub fn project(
    capacity_j_per_k: f64,
    rise_k: &[f64],
    biot: f64,
    deviation_limit_k: f64,
) -> Result<Projection, String> {
    if !capacity_j_per_k.is_finite() || capacity_j_per_k <= 0. {
        return Err("a heat capacity must be positive and finite".into());
    }
    if rise_k.len() < 2 || !rise_k.iter().all(|t| t.is_finite()) {
        return Err("a profile needs at least two finite temperatures".into());
    }
    if !biot.is_finite() || biot < 0. || !deviation_limit_k.is_finite() || deviation_limit_k < 0. {
        return Err("the Biot number and the deviation limit must be magnitudes".into());
    }
    let mean_k = Slab::mean(rise_k);
    let deviation_k = rise_k
        .iter()
        .map(|t| (t - mean_k).abs())
        .fold(0.0_f64, f64::max);
    let reduction = Reduction {
        mean_k,
        stored_j: capacity_j_per_k * mean_k,
        deviation_k,
        biot,
    };
    if biot > BIOT_LIMIT {
        return Ok(Projection::Rejected {
            reason: format!(
                "a Biot number of {biot} is over the strict limit of {BIOT_LIMIT}: one temperature \
                 does not stand for this body"
            ),
            reduction,
        });
    }
    if deviation_k > deviation_limit_k {
        return Ok(Projection::Rejected {
            reason: format!(
                "the local deviation of {deviation_k} K is over the declared {deviation_limit_k} K: \
                 the mean and the stored heat hold, the single temperature does not"
            ),
            reduction,
        });
    }
    Ok(Projection::Accepted(reduction))
}

/// A bounded transient run: `steps` implicit steps of `dt`, with the heat stored over the whole
/// run.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub temperature: Vec<f64>,
    /// The rise of the mean temperature over the run, kelvin.
    pub rise_k: f64,
    /// The heat the body's capacity holds more of, joules.
    pub stored_j: f64,
    pub absorbed_j: f64,
    pub lost_j: f64,
    pub steps: usize,
}

/// Advances `slab` from `start` for `steps` steps of `dt`, inside the study's budget and only on a
/// geometry the 1-D model applies to.
pub fn run(
    slab: Slab,
    start: &[f64],
    dt: f64,
    steps: usize,
    settings: &StudySettings,
) -> Result<Run, StudyError> {
    run_with_faces(slab, start, dt, steps, [0.; 2], settings)
}

/// As in run, with prescribed total powers spread uniformly across the
/// lower and upper faces. Positive values heat the solid. The surface node
/// owns half a cell of heat capacity but receives the full boundary flux.
pub fn run_with_faces(
    slab: Slab, start: &[f64], dt: f64, steps: usize,
    face_w: [f64; 2], settings: &StudySettings,
) -> Result<Run, StudyError> {
    settings.admits()?;
    slab.admits()?;
    if steps == 0 || steps > 1_000_000 {
        return Err(StudyError::Budget {
            what: format!("{steps} steps"),
            limit: "1 to 1,000,000 steps".into(),
        });
    }
    if start.len() > settings.max_elements {
        return Err(StudyError::Budget {
            what: format!("{} nodes", start.len()),
            limit: format!("{} elements", settings.max_elements),
        });
    }
    if !(3..=257).contains(&start.len()) {
        return Err(StudyError::Geometry {
            condition: format!("an axial mesh of {} nodes is outside 3 to 257", start.len()),
        });
    }
    let clock = Instant::now();
    let before = Slab::mean(start);
    let mut temperature = start.to_owned();
    let (mut absorbed_j, mut lost_j) = (0., 0.);
    for taken in 0..steps {
        let step = slab
            .advance_with_faces(&temperature, dt, face_w)
            .map_err(|reason| StudyError::Geometry { condition: reason })?;
        temperature = step.temperature;
        absorbed_j += step.absorbed_j;
        lost_j += step.lost_j;
        if clock.elapsed().as_millis() > u128::from(settings.max_wall_ms) {
            return Err(StudyError::Budget {
                what: format!("the transient run, stopped after {} steps", taken + 1),
                limit: format!("{} ms of wall clock", settings.max_wall_ms),
            });
        }
    }
    let rise_k = Slab::mean(&temperature) - before;
    Ok(Run {
        temperature,
        rise_k,
        stored_j: slab.capacity() * rise_k,
        absorbed_j,
        lost_j,
        steps,
    })
}

#[derive(Debug)]
pub struct Step {
    pub temperature: Vec<f64>,
    pub absorbed_j: f64,
    pub lost_j: f64,
    pub imbalance_j: f64,
}
impl Slab {
    /// The geometry this slab stands for.
    pub fn geometry(self) -> SlabGeometry {
        SlabGeometry {
            length_m: self.length,
            area_m2: self.area,
        }
    }

    /// Whether the 1-D slab model applies to this body at all, naming the violated condition.
    pub fn admits(self) -> Result<(), Violation> {
        admits(self.geometry())
    }

    pub fn biot(self) -> f64 {
        self.film * self.length / (2. * self.k)
    }
    pub fn capacity(self) -> f64 {
        self.area * self.length * self.density * self.cp
    }
    pub fn mean(values: &[f64]) -> f64 {
        let last = values.len() - 1;
        (values.iter().sum::<f64>() - 0.5 * (values[0] + values[last])) / last as f64
    }
    pub fn advance(self, before: &[f64], dt: f64) -> Result<Step, String> {
        self.advance_with_faces(before, dt, [0.; 2])
    }

    pub fn advance_with_faces(self, before: &[f64], dt: f64, face_w: [f64; 2]) -> Result<Step, String> {
        let n = before.len();
        if !(3..=257).contains(&n) || face_w.iter().any(|w| !w.is_finite())
            || ![
                self.length,
                self.area,
                self.k,
                self.density,
                self.cp,
                self.ambient,
                dt,
            ]
            .iter()
            .all(|x| x.is_finite() && *x > 0.)
            || !self.source_w.is_finite()
            || !(0.0..=1e8).contains(&self.film)
            || !(0.0..=1.).contains(&self.emissivity)
            || !before.iter().all(|x| (0.0..=10000.).contains(x))
        {
            return Err("invalid material, mesh, time or boundary".into());
        }
        let g = self.k * self.area * (n - 1) as f64 / self.length;
        let cap = self.capacity() / (n - 1) as f64;
        let power = self.source_w / (n - 1) as f64;
        let loss = |t: f64| {
            self.area
                * (self.film * (t - self.ambient)
                    + self.emissivity * 5.670374419e-8 * (t.powi(4) - self.ambient.powi(4)))
        };
        let derivative =
            |t: f64| self.area * (self.film + 4. * self.emissivity * 5.670374419e-8 * t.powi(3));
        let mut t = before.to_owned();
        for _ in 0..40 {
            let mut diag = vec![0.; n];
            let mut rhs = vec![0.; n];
            for i in 0..n {
                let face = i == 0 || i == n - 1;
                let fraction = if face { 0.5 } else { 1. };
                let mut r = (cap * (t[i] - before[i]) / dt - power) * fraction;
                diag[i] = cap * fraction / dt;
                if i > 0 {
                    r += g * (t[i] - t[i - 1]);
                    diag[i] += g
                }
                if i + 1 < n {
                    r += g * (t[i] - t[i + 1]);
                    diag[i] += g
                }
                if face {
                    r += loss(t[i]) - face_w[usize::from(i != 0)];
                    diag[i] += derivative(t[i])
                }
                rhs[i] = -r;
            }
            for i in 1..n {
                let ratio = g / diag[i - 1];
                diag[i] -= ratio * g;
                let previous_rhs = rhs[i - 1];
                rhs[i] += ratio * previous_rhs;
            }
            rhs[n - 1] /= diag[n - 1];
            for i in (0..n - 1).rev() {
                rhs[i] = (rhs[i] + g * rhs[i + 1]) / diag[i]
            }
            let mut change = 0f64;
            for (x, dx) in t.iter_mut().zip(rhs) {
                *x += dx;
                change = change.max(dx.abs());
                if !(0.0..=10000.).contains(x) {
                    return Err("temperature outside model range".into());
                }
            }
            if change < 1e-9 {
                let absorbed = (self.source_w + face_w[0] + face_w[1]) * dt;
                let lost = (loss(t[0]) + loss(t[n - 1])) * dt;
                let balance =
                    self.capacity() * (Self::mean(&t) - Self::mean(before)) - absorbed + lost;
                return Ok(Step {
                    temperature: t,
                    absorbed_j: absorbed,
                    lost_j: lost,
                    imbalance_j: balance,
                });
            }
        }
        Err("implicit thermal step did not converge".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uniform_heating_energy() {
        let slab = Slab {
            length: 0.1,
            area: 1.,
            k: 10.,
            density: 1000.,
            cp: 100.,
            source_w: 1000.,
            ambient: 300.,
            film: 0.,
            emissivity: 0.,
        };
        let step = slab.advance(&[300.; 9], 2.).unwrap();
        assert!((step.temperature[4] - 300.2).abs() < 1e-9);
        assert!(step.imbalance_j.abs() < 1e-7);
        let slab = Slab { source_w: 0., ..slab };
        let step = slab.advance_with_faces(&[300.; 9], 2., [0., 1000.]).unwrap();
        assert!(step.temperature[8] > step.temperature[7]);
        assert!((Slab::mean(&step.temperature) - 300.2).abs() < 1e-9);
        assert!((step.absorbed_j - 2000.).abs() < 1e-7);
        assert!(step.imbalance_j.abs() < 1e-7);
    }
}
