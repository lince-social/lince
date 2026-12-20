//! Each two-terminal component belongs to one physical solver. Positive
//! current enters at a and leaves at b. Only the solved observables and
//! source commands are visible on master wires.
use super::{POWER, VOLT};
use crate::{Element, Model, groups};
use lince_wire::stepping::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Voltage,
    Current,
    Resistance,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub key: String,
    pub a: u64,
    pub b: u64,
    pub kind: Kind,
    pub value: f64,
}

#[derive(Clone)]
struct Point {
    now: Time,
    settings: Vec<f64>,
    outputs: Vec<[f64; 3]>,
    dirty: bool,
    fault: Option<String>,
}
impl Point {
    fn hash(&self, model: u64) -> u64 {
        let mut h = StateHasher::new();
        h.u64(model);
        h.u64(self.now);
        h.u32(u32::from(self.dirty));
        for v in self.settings.iter().chain(self.outputs.iter().flatten()) {
            h.f64(*v)
        }
        if let Some(e) = &self.fault {
            h.bytes(e.as_bytes())
        }
        h.finish()
    }
}

pub struct Circuit {
    model: u64,
    branches: Vec<Branch>,
    ports: Vec<Port>,
    point: Point,
}
impl Circuit {
    pub fn new(branches: Vec<Branch>) -> Result<Self, String> {
        if !(2..=128).contains(&branches.len()) {
            return Err("Choose two to 128 two-terminal components per group.".into());
        }
        let mut h = StateHasher::new();
        let mut ports = Vec::new();
        for b in &branches {
            if b.key.is_empty()
                || b.a == b.b
                || !b.value.is_finite()
                || (b.kind == Kind::Resistance && b.value <= 0.)
            {
                return Err(format!(
                    "{} needs distinct nodes, a finite value and positive resistance.",
                    b.key
                ));
            }
            h.bytes(format!("{b:?}").as_bytes());
            let dim = match b.kind {
                Kind::Voltage => VOLT,
                Kind::Current => Dim::CURRENT,
                Kind::Resistance => VOLT.per(Dim::CURRENT),
            };
            ports.push(Port::input(&format!("{}.set", b.key), Ty::real(dim)));
            for (output, dim) in [
                ("voltage", VOLT),
                ("current", Dim::CURRENT),
                ("power", POWER),
            ] {
                ports.push(Port::output(&format!("{}.{output}", b.key), Ty::real(dim)));
            }
        }
        let point = Point {
            now: 0,
            settings: branches.iter().map(|b| b.value).collect(),
            outputs: vec![],
            dirty: false,
            fault: None,
        };
        let mut circuit = Self {
            point,
            branches,
            ports,
            model: h.finish(),
        };
        circuit
            .solve()
            .map_err(|e| format!("Electrical group · {e:?}"))?;
        Ok(circuit)
    }
    fn solve(&mut self) -> Result<(), crate::Error> {
        let elements = self
            .branches
            .iter()
            .zip(&self.point.settings)
            .enumerate()
            .map(|(i, (b, &x))| Element {
                id: i as u64 + 1,
                a: b.a,
                b: b.b,
                model: match b.kind {
                    Kind::Voltage => Model::Voltage { volts: x },
                    Kind::Current => Model::Current { amps: x },
                    Kind::Resistance => Model::Resistor { ohms: x },
                },
            })
            .collect::<Vec<_>>();
        let reference = self
            .branches
            .iter()
            .find(|b| b.kind == Kind::Voltage)
            .unwrap_or(&self.branches[0])
            .b;
        let mut solved = groups(1, 1, &elements, &[reference])?;
        if solved.len() != 1 {
            return Err(crate::Error::InvalidModel);
        }
        let g = solved.pop().ok_or(crate::Error::InvalidModel)?;
        let mut outputs = Vec::new();
        for e in &elements {
            let values = [g.volts(e.a)? - g.volts(e.b)?, g.amps(e.id)?, g.watts(e.id)?];
            if !values.iter().all(|x| x.is_finite()) {
                return Err(crate::Error::NonConverged);
            }
            outputs.push(values);
        }
        self.point.outputs = outputs;
        self.point.dirty = false;
        Ok(())
    }
}
impl Stepping for Circuit {
    fn name(&self) -> &str {
        "Assembly DC network"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        let n = self.ports.len() as PortId;
        (0..n)
            .step_by(4)
            .flat_map(|i| (0..n).filter(|p| p % 4 != 0).map(move |o| (i, o)))
            .collect()
    }
    fn now(&self) -> Time {
        self.point.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, p: PortId, v: Value) -> Result<(), StepError> {
        let port = self
            .ports
            .get(usize::from(p))
            .ok_or(StepError::NoSuchPort(p))?;
        if p % 4 != 0 {
            return Err(StepError::NotAnInput(p));
        }
        let i = usize::from(p / 4);
        let x = v
            .as_real()
            .filter(|x| x.is_finite() && (*x > 0. || self.branches[i].kind != Kind::Resistance))
            .ok_or(StepError::WrongType {
                port: p,
                expected: port.ty,
            })?;
        self.point.settings[i] = x;
        self.point.dirty = true;
        Ok(())
    }
    fn output(&self, p: PortId) -> Option<Value> {
        let output = self.point.outputs.get(usize::from(p / 4))?;
        Some(Value::Real(output[usize::from((p % 4).checked_sub(1)?)]))
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let dirty = self.point.dirty;
        if dirty && let Err(e) = self.solve() {
            self.point.fault = Some(format!("DC group failed · {e:?}"))
        }
        self.point.now = self.point.now.max(t);
        Advanced {
            reached: self.now(),
            work: u32::from(dirty),
        }
    }
    fn advance_failure(&self) -> Option<String> {
        self.point.fault.clone()
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.point.clone()),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        self.point = s
            .state
            .downcast_ref::<Point>()
            .filter(|p| p.now == s.time && p.hash(self.model) == s.hash)
            .ok_or(StepError::ForeignSnapshot)?
            .clone();
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        self.point.hash(self.model)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_switched_parallel_branch_resolves_all_device_currents_before_observation() {
        let branch = |key: &str, kind, value| Branch {
            key: key.into(),
            kind,
            value,
            a: 3,
            b: 1,
        };
        let mut c = Circuit::new(vec![
            branch("battery", Kind::Voltage, 6.),
            branch("a", Kind::Resistance, 3.),
            branch("b", Kind::Resistance, 6.),
        ])
        .unwrap();
        let read = |c: &Circuit, p| c.output(p).unwrap().as_real().unwrap();
        assert!((read(&c, 2) + 3.).abs() < 1e-9);
        c.set_input(8, Value::Real(1.5)).unwrap();
        c.advance_to(0);
        assert!((read(&c, 2) + 6.).abs() < 1e-9);
        assert!((read(&c, 3) + read(&c, 7) + read(&c, 11)).abs() < 1e-9);
    }
}
