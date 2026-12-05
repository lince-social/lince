//! Implicit axial conduction. Half-capacity end nodes carry combined film and radiation
//! to the same enclosure on both ends. Other slab faces are insulated.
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
#[derive(Debug)]
pub struct Step {
    pub temperature: Vec<f64>,
    pub absorbed_j: f64,
    pub lost_j: f64,
    pub imbalance_j: f64,
}
impl Slab {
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
        let n = before.len();
        if !(3..=257).contains(&n)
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
                    r += loss(t[i]);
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
                let absorbed = self.source_w * dt;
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
    }
}
