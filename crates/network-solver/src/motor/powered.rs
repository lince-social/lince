//! An average-voltage bridge and two reciprocal DC windings sharing one
//! supply loop. The electrical and shaft equations are linear for one
//! held command. Solve them together at the midpoint, including the rail
//! drop from *both* motors. The contact solver uses the exact dependence
//! of the resulting end speeds on the two unknown reaction torques.
#[derive(Clone, Copy, Debug)]
pub struct Wheel {
    pub winding_ohm: f64,
    pub lead_ohm: f64,
    pub henry: f64,
    /// Both V per rad/s and N m per A (direct drive, reciprocal SI motor).
    pub k: f64,
    /// Spin inertia of this wheel/rotor from the mechanical assembly.
    pub inertia: f64,
    pub drag: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct Axle {
    pub supply_v: f64,
    pub shared_ohm: f64,
    pub other_a: f64,
    pub wheels: [Wheel; 2],
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub ns: u64,
    pub amps: [f64; 2],
    pub speed: [f64; 2],
    pub angle: [f64; 2],
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Energy {
    pub source: f64,
    pub auxiliary: f64,
    pub common: f64,
    pub leads: [f64; 2],
    pub winding: [f64; 2],
    pub drag: [f64; 2],
    pub shaft_work: [f64; 2],
    pub magnetic: [f64; 2],
    pub spin: [f64; 2],
}
impl Energy {
    pub fn residual(&self) -> f64 {
        self.source
            - self.auxiliary
            - self.common
            - [
                self.leads,
                self.winding,
                self.drag,
                self.shaft_work,
                self.magnetic,
                self.spin,
            ]
            .into_iter()
            .flatten()
            .sum::<f64>()
    }
    pub fn add(&mut self, x: &Self) {
        self.source += x.source;
        self.auxiliary += x.auxiliary;
        self.common += x.common;
        for i in 0..2 {
            self.leads[i] += x.leads[i];
            self.winding[i] += x.winding[i];
            self.drag[i] += x.drag[i];
            self.shaft_work[i] += x.shaft_work[i];
            self.magnetic[i] += x.magnetic[i];
            self.spin[i] += x.spin[i];
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub state: State,
    pub rail_v: f64,
    pub mid_rail_v: f64,
    pub source_a: f64,
    pub energy: Energy,
}
#[derive(Clone, Copy, Debug)]
pub struct Boundary {
    pub free_speed: [f64; 2],
    /// End rad/s lost per opposing N m. Includes the other wheel's rail coupling.
    pub response: [[f64; 2]; 2],
}

impl Axle {
    pub fn check(&self) -> Result<(), String> {
        if !(self.supply_v.is_finite() && self.supply_v > 0.)
            || [self.shared_ohm, self.other_a]
                .iter()
                .any(|x| !x.is_finite() || *x < 0.)
        {
            return Err("Invalid powered supply or external demand.".into());
        }
        for w in self.wheels {
            if ![w.winding_ohm, w.henry, w.k, w.inertia]
                .iter()
                .all(|x| x.is_finite() && *x > 0.)
                || ![w.lead_ohm, w.drag]
                    .iter()
                    .all(|x| x.is_finite() && *x >= 0.)
            {
                return Err("Each wheel needs positive resistance, inductance, motor constant and spin inertia, with nonnegative leads and drag.".into());
            }
        }
        Ok(())
    }
    /// Obtain the affine shaft boundary without committing any motor state.
    pub fn boundary(&self, s: State, end: u64, duty: [f64; 2]) -> Result<Boundary, String> {
        let free_speed = self.step(s, end, duty, [0.; 2])?.state.speed;
        let mut response = [[0.; 2]; 2];
        for j in 0..2 {
            let mut load = [0.; 2];
            load[j] = 1.;
            let next = self.step(s, end, duty, load)?;
            for i in 0..2 {
                response[i][j] = free_speed[i] - next.state.speed[i]
            }
        }
        Ok(Boundary {
            free_speed,
            response,
        })
    }
    pub fn step(
        &self,
        s: State,
        end: u64,
        duty: [f64; 2],
        opposing: [f64; 2],
    ) -> Result<Step, String> {
        self.check()?;
        if end <= s.ns
            || !duty.iter().all(|x| (-1.0..=1.).contains(x))
            || !opposing
                .iter()
                .chain(&s.amps)
                .chain(&s.speed)
                .chain(&s.angle)
                .all(|x| x.is_finite())
        {
            return Err(
                "Use a later boundary, finite shaft state and duty between -1 and 1.".into(),
            );
        }
        let dt = (end - s.ns) as f64 * 1e-9;
        let mut resistance = [0.; 2];
        let mut drag = [0.; 2];
        let mut emf = [0.; 2];
        let mut momentum = [0.; 2];
        let mut offset = self.other_a;
        let mut conductance = 0.;
        for (i, w) in self.wheels.iter().enumerate() {
            let inductive = 2. * w.henry / dt;
            let inertial = 2. * w.inertia / dt;
            drag[i] = inertial + w.drag;
            momentum[i] = inertial * s.speed[i] - opposing[i];
            resistance[i] = inductive + w.winding_ohm + w.lead_ohm + w.k * w.k / drag[i];
            emf[i] = inductive * s.amps[i] - w.k * momentum[i] / drag[i];
            offset += duty[i] * emf[i] / resistance[i];
            conductance += duty[i] * duty[i] / resistance[i];
        }
        let mid_rail_v =
            (self.supply_v - self.shared_ohm * offset) / (1. + self.shared_ohm * conductance);
        let mid_a = offset + conductance * mid_rail_v;
        let mut energy = Energy {
            source: mid_a * self.supply_v * dt,
            auxiliary: self.other_a * mid_rail_v * dt,
            common: mid_a * mid_a * self.shared_ohm * dt,
            ..Default::default()
        };
        let mut state = State { ns: end, ..s };
        let mut source_a = self.other_a;
        for (i, w) in self.wheels.iter().enumerate() {
            let amps = (emf[i] + duty[i] * mid_rail_v) / resistance[i];
            let speed = (momentum[i] + w.k * amps) / drag[i];
            state.amps[i] = 2. * amps - s.amps[i];
            state.speed[i] = 2. * speed - s.speed[i];
            state.angle[i] += speed * dt;
            source_a += duty[i] * state.amps[i];
            energy.leads[i] = w.lead_ohm * amps * amps * dt;
            energy.winding[i] = w.winding_ohm * amps * amps * dt;
            energy.drag[i] = w.drag * speed * speed * dt;
            energy.shaft_work[i] = opposing[i] * speed * dt;
            energy.magnetic[i] = w.henry * amps * (state.amps[i] - s.amps[i]);
            energy.spin[i] = w.inertia * speed * (state.speed[i] - s.speed[i]);
        }
        let rail_v = self.supply_v - self.shared_ohm * source_a;
        let residual = energy.residual();
        if !state
            .angle
            .iter()
            .chain(&state.amps)
            .chain(&state.speed)
            .chain([&rail_v, &mid_rail_v, &source_a, &residual])
            .all(|x| x.is_finite())
            || residual.abs()
                > 1e-8
                    * (1.
                        + energy.source.abs()
                        + energy.shaft_work.iter().map(|x| x.abs()).sum::<f64>())
        {
            return Err(format!(
                "Powered axle balance did not converge at {end} ns · residual {residual} J."
            ));
        }
        Ok(Step {
            state,
            rail_v,
            mid_rail_v,
            source_a,
            energy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Axle {
        let w = Wheel {
            winding_ohm: 1.8,
            lead_ohm: 0.,
            k: 0.02,
            henry: 0.04,
            inertia: 0.001,
            drag: 0.001,
        };
        Axle {
            supply_v: 5.,
            shared_ohm: 0.2,
            other_a: 0.,
            wheels: [w; 2],
        }
    }
    #[test]
    fn winding_start_is_inductive_and_the_second_motor_shares_the_rail() {
        let a = fixture();
        let s = State::default();
        let dx = a.step(s, 1000, [1.; 2], [0.; 2]).unwrap();
        // The initial derivative is V/L = 125 A/s.
        assert!((dx.state.amps[0] - 0.000125).abs() < 1e-8);
        assert!(dx.rail_v < a.step(s, 1000, [1., 0.], [0.; 2]).unwrap().rail_v);
        let b = a.boundary(s, 1_000_000, [1.; 2]).unwrap();
        let load = [0.01, 0.02];
        let r = a.step(s, 1_000_000, [1.; 2], load).unwrap();
        for i in 0..2 {
            assert!(
                (r.state.speed[i]
                    - (b.free_speed[i] - b.response[i][0] * load[0] - b.response[i][1] * load[1]))
                    .abs()
                    < 1e-12
            );
        }
        assert!(r.energy.residual().abs() < 1e-11);
    }
}
