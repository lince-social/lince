//! Network adapters on the Workspace clock. Each connected electrical
//! group is solved together. Its ports exchange SI quantities, never a
//! separate same-instant voltage/current feedback loop.

pub mod electrical;
pub mod equivalent;
use crate::{Element, Model, groups};
use lince_wire::stepping::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};

const ENERGY: Dim = Dim([2, 1, -2, 0, 0, 0, 0]);
const POWER: Dim = ENERGY.per(Dim::TIME);
const VOLT: Dim = POWER.per(Dim::CURRENT);

#[derive(Clone, Copy)]
struct LoadState {
    now: Time,
    ohms: f64,
    supply: f64,
    current: f64,
    rail: f64,
    watts: [f64; 3],
    joules: [f64; 3],
}

impl LoadState {
    fn solve(&mut self) -> Result<(), crate::Error> {
        let supply = Element {
            id: 1,
            a: 1,
            b: 0,
            model: Model::Voltage { volts: self.supply },
        };
        let mut elements = vec![supply];
        let rail = if self.ohms == 0. {
            1
        } else {
            elements.push(Element {
                id: 2,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms: self.ohms },
            });
            2
        };
        elements.push(Element {
            id: 3,
            a: rail,
            b: 0,
            model: Model::Current { amps: self.current },
        });
        let group = groups(1, 1, &elements, &[0])?
            .pop()
            .ok_or(crate::Error::InvalidModel)?;
        self.rail = group.volts(rail)?;
        self.watts = [
            -group.watts(1)?,
            group.watts(3)?,
            if rail == 1 { 0. } else { group.watts(2)? },
        ];
        if !self.rail.is_finite() || !self.watts.iter().all(|x| x.is_finite()) {
            return Err(crate::Error::InvalidModel);
        }
        Ok(())
    }
    fn hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.now);
        for x in [self.ohms, self.supply, self.current, self.rail]
            .into_iter()
            .chain(self.watts)
            .chain(self.joules)
        {
            h.f64(x)
        }
        h.finish()
    }
}

/// Constant-current branch. A change of supply or required current
/// re-solves the DC group at the communication point. Between changes
/// the integrated power is exactly the power of that solved interval.
pub struct IdealLoad {
    ports: Vec<Port>,
    state: LoadState,
}

impl IdealLoad {
    pub fn new(ohms: f64) -> Result<Self, crate::Error> {
        if !ohms.is_finite() || ohms < 0. {
            return Err(crate::Error::InvalidModel);
        }
        let mut state = LoadState {
            now: 0,
            ohms,
            supply: 0.,
            current: 0.,
            rail: 0.,
            watts: [0.; 3],
            joules: [0.; 3],
        };
        state.solve()?;
        Ok(Self {
            state,
            ports: vec![
                Port::output("rail", Ty::real(VOLT)),
                Port::output("loss", Ty::real(POWER)),
                Port::input("current", Ty::real(Dim::CURRENT)),
                Port::input("supply", Ty::real(VOLT)),
                Port::output("supplied", Ty::real(ENERGY)),
                Port::output("delivered", Ty::real(ENERGY)),
                Port::output("dissipated", Ty::real(ENERGY)),
            ],
        })
    }
}
impl Stepping for IdealLoad {
    fn name(&self) -> &str {
        "DC supply, loop and ideal load"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![(2, 0), (2, 1), (3, 0), (3, 1)]
    }
    fn now(&self) -> Time {
        self.state.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let Some(p) = self.ports.get(usize::from(port)) else {
            return Err(StepError::NoSuchPort(port));
        };
        if !matches!(port, 2 | 3) {
            return Err(StepError::NotAnInput(port));
        }
        let invalid = || StepError::WrongType {
            port,
            expected: p.ty,
        };
        let x = value
            .as_real()
            .filter(|x| x.is_finite())
            .ok_or_else(invalid)?;
        let mut next = self.state;
        if port == 2 {
            next.current = x
        } else {
            next.supply = x
        }
        next.solve().map_err(|_| invalid())?;
        self.state = next;
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        Some(Value::Real(match port {
            0 => self.state.rail,
            1 => self.state.watts[2],
            4..=6 => self.state.joules[usize::from(port - 4)],
            _ => return None,
        }))
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let dt = t.saturating_sub(self.state.now);
        if dt > 0 {
            for (j, w) in self.state.joules.iter_mut().zip(self.state.watts) {
                *j += w * (dt as f64 * 1e-9);
            }
            self.state.now = t;
        }
        Advanced {
            reached: self.state.now,
            work: u32::from(dt > 0),
        }
    }
    fn advance_failure(&self) -> Option<String> {
        (!self.state.joules.iter().all(|j| j.is_finite()))
            .then(|| "Electrical integral exceeds numeric range".into())
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.state.now,
            hash: self.state_hash(),
            state: Box::new(self.state),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        let incoming = s
            .state
            .downcast_ref::<LoadState>()
            .filter(|x| x.ohms == self.state.ohms && x.now == s.time && x.hash() == s.hash)
            .ok_or(StepError::ForeignSnapshot)?;
        self.state = *incoming;
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        self.state.hash()
    }
}

/// Lumped, uniform slab with end films. Only the admitted projection can
/// initialize it. Heat is positive into the slab. Cooling to ambient is
/// integrated from the same balance, independently of render cadence.
#[derive(Clone, Copy)]
struct Slab {
    now: Time,
    initial: f64,
    ambient: f64,
    film: f64,
    power: f64,
    input_j: f64,
    field: crate::thermal_model::Projection,
    failed: bool,
}
impl Slab {
    fn hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.now);
        for x in [
            self.initial,
            self.ambient,
            self.film,
            self.power,
            self.input_j,
            self.field.kelvin,
            self.field.capacity,
            self.field.energy_j,
            self.field.max_error_k,
            self.field.biot,
        ] {
            h.f64(x)
        }
        h.u32(u32::from(self.failed));
        h.finish()
    }
}
pub struct Thermal {
    ports: Vec<Port>,
    state: Slab,
}
impl Thermal {
    pub fn new(
        nodes: &[f64],
        capacity: f64,
        biot: f64,
        map_error_k: f64,
        film: f64,
        ambient: f64,
    ) -> Result<Self, &'static str> {
        if !film.is_finite() || film <= 0. || !(0.0..=10000.).contains(&ambient) {
            return Err("State a positive film conductance and a finite ambient in K.");
        }
        let field = crate::thermal_model::project(nodes, capacity, biot, map_error_k)?;
        if !field.energy_j.is_finite() {
            return Err("The slab energy exceeds numeric range.");
        }
        Ok(Self {
            ports: vec![
                Port::output("temperature", Ty::real(Dim::TEMPERATURE)),
                Port::input("heat", Ty::real(POWER)),
                Port::input("ambient", Ty::real(Dim::TEMPERATURE)),
                Port::output("stored", Ty::real(ENERGY)),
                Port::output("released", Ty::real(ENERGY)),
            ],
            state: Slab {
                now: 0,
                initial: field.energy_j,
                ambient,
                film,
                power: 0.,
                input_j: 0.,
                field,
                failed: false,
            },
        })
    }
}
impl Stepping for Thermal {
    fn name(&self) -> &str {
        "Thermal slab"
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![]
    }
    fn now(&self) -> Time {
        self.state.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let ty = self
            .ports
            .get(usize::from(port))
            .ok_or(StepError::NoSuchPort(port))?
            .ty;
        if !matches!(port, 1 | 2) {
            return Err(StepError::NotAnInput(port));
        }
        let x = value
            .as_real()
            .filter(|x| x.is_finite() && (port == 1 || (0.0..=10000.).contains(x)))
            .ok_or(StepError::WrongType { port, expected: ty })?;
        if port == 1 {
            self.state.power = x
        } else {
            self.state.ambient = x
        }
        Ok(())
    }
    fn output(&self, p: PortId) -> Option<Value> {
        let change = self.state.field.energy_j - self.state.initial;
        Some(Value::Real(match p {
            0 => self.state.field.kelvin,
            3 => change,
            4 => self.state.input_j - change,
            _ => return None,
        }))
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let s = &mut self.state;
        let dt = t.saturating_sub(s.now);
        if dt > 0 {
            let kelvin =
                crate::thermal_model::advance(1, 1, s.now, t, s.field, s.film, s.ambient, s.power);
            let input = s.input_j + s.power * (dt as f64 * 1e-9);
            if let Ok(k) = kelvin
                && (0.0..=10000.).contains(&k)
                && (s.field.capacity * k).is_finite()
                && input.is_finite()
            {
                s.input_j = input;
                s.field.kelvin = k;
                s.field.energy_j = s.field.capacity * k;
                s.now = t;
            } else {
                s.failed = true
            }
        }
        Advanced {
            reached: s.now,
            work: u32::from(dt > 0),
        }
    }
    fn advance_failure(&self) -> Option<String> {
        self.state
            .failed
            .then(|| "Thermal advance failed. Check Kelvin range and applied heat.".into())
    }
    fn state_hash(&self) -> u64 {
        self.state.hash()
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.state),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        let x = s
            .state
            .downcast_ref::<Slab>()
            .filter(|x| {
                x.hash() == s.hash
                    && x.now == s.time
                    && x.initial == self.state.initial
                    && x.film == self.state.film
                    && x.field.capacity == self.state.field.capacity
                    && x.field.biot == self.state.field.biot
            })
            .ok_or(StepError::ForeignSnapshot)?;
        self.state = *x;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thermal_slab_delivers_one_interval_of_loss() {
        let mut adapter = Thermal::new(&[300.; 3], 10., 0.03, 0., 2., 300.).unwrap();
        adapter.set_input(1, Value::Real(4.)).unwrap();
        let before = adapter.get_state();
        for _ in 0..2 {
            adapter.advance_to(1_000_000_000);
            let read = |p| adapter.output(p).unwrap().as_real().unwrap();
            assert!((read(0) - (302. - 2. * (-0.2_f64).exp())).abs() < 0.005);
            assert!((read(3) + read(4) - 4.).abs() < 1e-8);
            adapter.set_state(&before).unwrap();
        }
        assert!(Thermal::new(&[300.; 3], 10., 0.1, 0., 2., 300.).is_err());
    }
}
