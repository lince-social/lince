//! A reciprocal brushed winding and one rigid shaft on the same M6 timebase.
use crate::{Element, Error, Group, Model, groups};

#[derive(Clone, Copy, Debug)]
pub struct Motor {
    pub ohms: f64,
    pub henries: f64,
    pub newton_metres_per_amp: f64,
    pub rotor_kg_m2: f64,
    pub load_kg_m2: f64,
    pub viscous_nm_s: f64,
}
impl Default for Motor {
    fn default() -> Self {
        Self {
            ohms: 2.,
            henries: 0.04,
            newton_metres_per_amp: 0.1,
            rotor_kg_m2: 0.001,
            load_kg_m2: 0.002,
            viscous_nm_s: 0.002,
        }
    }
}
pub struct Shaft {
    group: Group,
    model: Motor,
    volts: f64,
    locked: bool,
}
#[derive(Debug)]
pub struct Exchange {
    pub end_ns: u64,
    pub amps: f64,
    pub radians_per_s: f64,
    pub torque_nm: f64,
    pub back_emf_v: f64,
    /// Net impulse for the rigid load, after its external opposing torque.
    pub load_impulse_nm_s: f64,
    pub supply_j: f64,
    pub losses_j: f64,
    pub load_work_j: f64,
    pub storage_change_j: f64,
}
impl Motor {
    pub fn connect(self, volts: f64, locked: bool) -> Result<Shaft, Error> {
        let k = self.newton_metres_per_amp;
        let inertia = self.rotor_kg_m2 + self.load_kg_m2;
        if !volts.is_finite()
            || [
                self.ohms,
                self.henries,
                k,
                self.rotor_kg_m2,
                self.load_kg_m2,
                self.viscous_nm_s,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
        {
            return Err(Error::InvalidModel);
        }
        let element = |id, a, b, model| Element { id, a, b, model };
        let mut parts = vec![
            element(1, 1, 0, Model::Voltage { volts }),
            element(2, 1, 2, Model::Resistor { ohms: self.ohms }),
            element(
                3,
                2,
                if locked { 0 } else { 3 },
                Model::Inductor {
                    henries: self.henries,
                    initial_amps: 0.,
                },
            ),
        ];
        if !locked {
            parts.extend([
                element(
                    4,
                    3,
                    0,
                    Model::Capacitor {
                        farads: inertia / (k * k),
                        initial_volts: 0.,
                    },
                ),
                element(
                    5,
                    3,
                    0,
                    Model::Resistor {
                        ohms: k * k / self.viscous_nm_s,
                    },
                ),
                element(6, 3, 0, Model::Current { amps: 0. }),
            ]);
        }
        let group = groups(1, 1, &parts, &[0])?
            .pop()
            .ok_or(Error::InvalidModel)?;
        Ok(Shaft {
            group,
            model: self,
            volts,
            locked,
        })
    }
}
impl Shaft {
    /// Set the mean armature voltage for the next mechanical interval. Editing
    /// the source leaves inductor current and angular velocity continuous.
    pub fn set_drive(&mut self, volts: f64) -> Result<(), Error> {
        if !volts.is_finite() {
            return Err(Error::InvalidModel);
        }
        if volts != self.volts {
            self.group
                .edit(self.group.revision(), 1, Model::Voltage { volts })?;
            self.volts = volts;
        }
        Ok(())
    }
    pub fn solve_size(&self) -> (usize, usize) {
        (self.group.unknowns(), self.group.retained_bytes())
    }

    fn speed(&self) -> Result<f64, Error> {
        if self.locked {
            Ok(0.)
        } else {
            Ok(self.group.volts(3)? / self.model.newton_metres_per_amp)
        }
    }
    pub fn advance(&mut self, end_ns: u64, opposing_nm: f64) -> Result<Exchange, Error> {
        let start = self.group.time_ns();
        if end_ns <= start {
            return Err(Error::PastTime);
        }
        if !opposing_nm.is_finite() {
            return Err(Error::InvalidModel);
        }
        // Fixed bound on meter samples per exchange. M6 chooses its own adaptive internal steps.
        let before = self.group.get_state();
        let result = self.exchange(start, end_ns, opposing_nm);
        if result.is_err() {
            self.group.set_state(&before)?;
        }
        result
    }
    fn exchange(&mut self, start: u64, end: u64, load: f64) -> Result<Exchange, Error> {
        let m = self.model;
        let k = m.newton_metres_per_amp;
        let w0 = self.speed()?;
        let i0 = self.group.amps(3)?;
        if !self.locked {
            self.group
                .edit(self.group.revision(), 6, Model::Current { amps: load / k })?;
        }
        let (mut i, mut w, mut supply, mut loss, mut work) = (i0, w0, 0., 0., 0.);
        let ticks = end - start;
        let n = ticks.min(8);
        for slot in 1..=n {
            let t = start + (u128::from(ticks) * u128::from(slot) / u128::from(n)) as u64;
            let dt = (t - self.group.time_ns()) as f64 * 1e-9;
            self.group.advance_to(t)?;
            let next_i = self.group.amps(3)?;
            let next_w = self.speed()?;
            supply += self.volts * (i + next_i) * 0.5 * dt;
            loss += (m.ohms * (i * i + next_i * next_i)
                + m.viscous_nm_s * (w * w + next_w * next_w))
                * 0.5
                * dt;
            work += load * (w + next_w) * 0.5 * dt;
            i = next_i;
            w = next_w;
        }
        let storage = 0.5
            * (m.henries * (i * i - i0 * i0) + (m.rotor_kg_m2 + m.load_kg_m2) * (w * w - w0 * w0));
        Ok(Exchange {
            end_ns: end,
            amps: i,
            radians_per_s: w,
            torque_nm: k * i,
            back_emf_v: k * w,
            load_impulse_nm_s: m.load_kg_m2 * (w - w0),
            supply_j: supply,
            losses_j: loss,
            load_work_j: work,
            storage_change_j: storage,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steady_references_and_energy() {
        for step in [5_000_000, 10_000_000, 20_000_000] {
            let m = Motor::default();
            let mut free = m.connect(6., false).unwrap();
            let mut locked = m.connect(6., true).unwrap();
            let mut residual = 0.;
            let mut p = 0.;
            for t in (step..=5_000_000_000u64).step_by(step as usize) {
                let x = free.advance(t, 0.).unwrap();
                p += x.load_impulse_nm_s;
                residual += x.supply_j - x.losses_j - x.storage_change_j;
                assert!((p / m.load_kg_m2 - x.radians_per_s).abs() < 1e-8);
            }
            assert!(residual.abs() < 0.02);
            assert!((free.speed().unwrap() - 0.6 / (0.004 + 0.01)).abs() < 0.01);
            let x = locked.advance(1_000_000_000, 0.).unwrap();
            assert_eq!(x.radians_per_s, 0.);
            assert!((x.amps - 3.).abs() < 1e-4);
            let x = free.advance(5_020_000_000, 0.08).unwrap();
            assert!(x.radians_per_s < 0.6 / 0.014);
        }
    }
}
