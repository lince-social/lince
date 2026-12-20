//! Independent straight-line reference. Rolling eliminates the contact
//! multiplier analytically. One scalar wheel carries half the translating
//! mass, with both wheels contributing to the common voltage drop. Integrate
//! flux, momentum and the separate power integrals with explicit RK4. No
//! production bridge solve, midpoint energy term or contact impulse is used.
#[derive(Clone, Copy, Debug)]
pub struct FreeRoll {
    pub source: f64,
    pub other: f64,
    pub common: f64,
    pub lead: f64,
    pub copper: f64,
    pub winding_h: f64,
    pub k: f64,
    pub drag: f64,
    pub effective_inertia: f64,
    pub duty: f64,
    pub capacity: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct Reference {
    pub peak_a: f64,
    pub speed_rad_s: f64,
    pub rise_k: f64,
    pub balance_j: f64,
    pub source_j: f64,
    pub steps: u32,
}

type State = [f64; 7];
impl FreeRoll {
    fn derivative(&self, v: State) -> State {
        let current = v[0] / self.winding_h;
        let speed = v[1] / self.effective_inertia;
        let demand = self.other + 2. * self.duty * current;
        let supply = self.source - self.common * demand;
        [
            self.duty * supply - (self.lead + self.copper) * current - self.k * speed,
            self.k * current - self.drag * speed,
            self.copper * current * current,
            self.source * demand,
            self.other * supply,
            self.common * demand * demand + 2. * self.lead * current * current,
            2. * self.drag * speed * speed,
        ]
    }
    fn integrate(&self, duration: f64, n: u32) -> Result<Reference, String> {
        let h = duration / f64::from(n);
        let at = |v: State, f: State, scale: f64| std::array::from_fn(|i| v[i] + h * scale * f[i]);
        let mut state = [0.; 7];
        let mut peak = 0f64;
        for _ in 0..n {
            let a = self.derivative(state);
            let b = self.derivative(at(state, a, 0.5));
            let c = self.derivative(at(state, b, 0.5));
            let d = self.derivative(at(state, c, 1.));
            for i in 0..7 {
                state[i] += h * (a[i] + 2. * b[i] + 2. * c[i] + d[i]) / 6.;
            }
            peak = peak.max(state[0].abs() / self.winding_h);
        }
        let [flux, momentum, heat, source_j, other, loop_j, drag] = state;
        let balance_j = source_j
            - other
            - loop_j
            - drag
            - 2. * heat
            - flux * flux / self.winding_h
            - momentum * momentum / self.effective_inertia;
        let rise_k = heat / self.capacity;
        let speed_rad_s = momentum / self.effective_inertia;
        if ![peak, balance_j, rise_k, speed_rad_s, source_j]
            .iter()
            .all(|x| x.is_finite())
        {
            return Err("Nonfinite independent free-roll reference.".into());
        }
        Ok(Reference {
            peak_a: peak,
            speed_rad_s,
            rise_k,
            balance_j,
            source_j,
            steps: n,
        })
    }
    pub fn resolve(&self, duration: f64, limits: [f64; 4]) -> Result<Reference, String> {
        if ![
            self.source,
            self.copper,
            self.winding_h,
            self.k,
            self.effective_inertia,
            self.capacity,
            duration,
        ]
        .iter()
        .chain(&limits)
        .all(|&x| x.is_finite() && x > 0.)
            || ![self.other, self.common, self.lead, self.drag]
                .iter()
                .all(|&x| x.is_finite() && x >= 0.)
            || !(self.duty > 0. && self.duty <= 1.)
            || self.source <= self.other * self.common
        {
            return Err(
                "Review free-roll constants, current demand, duration and positive bounds.".into(),
            );
        }
        // Bound the explicit reference step independently of the exchange
        // rate. Refine until reference differences consume < 1% of each
        // declared budget, including sampled extrema and absolute closure.
        let rate = (self.copper + self.lead + 2. * self.common * self.duty * self.duty)
            / self.winding_h
            + self.drag / self.effective_inertia
            + self.k / (self.winding_h * self.effective_inertia).sqrt();
        let n = (duration * rate * 32.).ceil().max(4096.) as u32;
        if n > 262144 {
            return Err("Shorten the reference interval for this fast electrical load.".into());
        }
        let mut prev = self.integrate(duration, n)?;
        while prev.steps <= 262144 {
            let fine = self.integrate(duration, 2 * prev.steps)?;
            if [
                (fine.peak_a - prev.peak_a).abs(),
                (fine.speed_rad_s - prev.speed_rad_s).abs(),
                (fine.rise_k - prev.rise_k).abs(),
                fine.balance_j
                    .abs()
                    .max((fine.source_j - prev.source_j).abs()),
            ]
            .iter()
            .zip(limits)
            .all(|(&v, t)| v <= 0.01 * t)
            {
                return Ok(fine);
            }
            prev = fine;
        }
        Err("Reference unresolved within one percent of the declared budgets.".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn critically_damped_step_has_an_independent_closed_form() {
        let r = FreeRoll {
            source: 1.,
            other: 1.,
            common: 0.,
            lead: 0.,
            copper: 2.,
            winding_h: 1.,
            k: 1.,
            drag: 0.,
            effective_inertia: 1.,
            duty: 1.,
            capacity: 1.,
        };
        let a = r.resolve(2., [1e-6; 4]).unwrap();
        // i=t exp(-t), w=1-(1+t) exp(-t). Each winding heats by integral 2 i².
        assert!((a.peak_a - (-1f64).exp()).abs() < 1e-9);
        assert!((a.speed_rad_s - (1. - 3. * (-2f64).exp())).abs() < 1e-9);
        assert!((a.rise_k - 0.5 * (1. - 13. * (-4f64).exp())).abs() < 1e-9);
        assert!(a.balance_j.abs() < 1e-9);
    }
}
