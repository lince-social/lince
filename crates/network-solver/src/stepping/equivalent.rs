//! One active representation of a supply loop. Switching is a clock
//! input, journalled alongside supply and demand. Integration ends before
//! the input batch. The new owner inherits those exact energy counters.
use super::IdealLoad;
use lince_wire::stepping::{
    Advanced, Clock, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};

pub const SELECT: PortId = 7;
pub const ACTIVE: PortId = 8;
pub const SOLVES: PortId = 9;

#[repr(i64)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Circuit = 0,
    Equivalent = 1,
    Response = 2,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Circuit => "DC group",
            Self::Equivalent => "algebraic equivalent",
            Self::Response => "recorded response",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub at: u64,
    pub supply: f64,
    pub current: f64,
    pub load: f64,
}

#[derive(Clone, Copy)]
struct Saved {
    point: super::LoadState,
    mode: Mode,
    next: Mode,
    dirty: bool,
    solves: i64,
    error_v: f64,
}
impl Saved {
    fn hash(&self, model: u64) -> u64 {
        let mut h = StateHasher::new();
        h.u64(model);
        h.u64(self.point.hash());
        h.i64(self.mode as i64);
        h.i64(self.next as i64);
        h.i64(self.solves);
        h.u32(u32::from(self.dirty));
        h.f64(self.error_v);
        h.finish()
    }
}

pub struct Switchable {
    ports: Vec<Port>,
    observed: Vec<Reading>,
    bound_v: f64,
    model: u64,
    state: Saved,
    failure: Option<String>,
}

impl Switchable {
    pub fn new(ohms: f64, bound_v: f64, observed: Vec<Reading>) -> Result<Self, String> {
        let circuit = IdealLoad::new(ohms).map_err(|e| format!("Loop model · {e:?}"))?;
        if !(bound_v.is_finite() && bound_v >= 0.)
            || observed.windows(2).any(|p| p[0].at >= p[1].at)
            || observed
                .iter()
                .any(|r| ![r.supply, r.current, r.load].iter().all(|x| x.is_finite()))
        {
            return Err(
                "Give a nonnegative transition tolerance and increasing finite readings.".into(),
            );
        }
        let mut h = StateHasher::new();
        h.f64(ohms);
        h.f64(bound_v);
        for r in &observed {
            h.u64(r.at);
            h.f64(r.supply);
            h.f64(r.current);
            h.f64(r.load)
        }
        let mut ports = circuit.ports;
        ports.extend([
            Port::input("select model", Ty::Int),
            Port::output("active model", Ty::Int),
            Port::output("network solves", Ty::Int),
            Port::output("switch error", Ty::real(super::VOLT)),
        ]);
        Ok(Self {
            model: h.finish(),
            bound_v,
            observed,
            ports,
            state: Saved {
                point: circuit.state,
                mode: Mode::Circuit,
                next: Mode::Circuit,
                dirty: false,
                solves: 1,
                error_v: 0.,
            },
            failure: None,
        })
    }
    fn settle(&self, mut s: Saved) -> Result<Saved, String> {
        let p = &mut s.point;
        let expected = p.supply - p.current * p.ohms;
        if !expected.is_finite() {
            return Err("The loop voltage exceeds numeric range.".into());
        }
        if s.mode == Mode::Response && s.mode != s.next {
            return Err("The recording contains no internal heat history. Replay a compatible input journal in detail or restart the circuit.".into());
        }
        match s.next {
            Mode::Circuit => {
                p.solve()
                    .map_err(|e| format!("Loop at {} ns · {e:?}", p.now))?;
                s.solves += 1;
            }
            Mode::Equivalent => {
                p.rail = expected;
                p.watts = [
                    p.supply * p.current,
                    p.rail * p.current,
                    p.current * p.current * p.ohms,
                ];
            }
            Mode::Response => {
                let index = self.observed.partition_point(|r| r.at <= p.now);
                let r = index
                    .checked_sub(1)
                    .and_then(|i| self.observed.get(i))
                    .ok_or("No measured response covers this instant.")?;
                if self.observed.last().is_none_or(|x| p.now > x.at)
                    || r.supply != p.supply
                    || r.current != p.current
                {
                    return Err(format!(
                        "Recorded response has no matching voltage and load at {} ns. Replay the saved inputs or restart in detail.",
                        p.now
                    ));
                }
                p.rail = r.load;
                // The residual is unallocated. The loss and dissipation
                // ports are withdrawn for this entire interval.
                p.watts = [
                    p.supply * p.current,
                    p.rail * p.current,
                    (p.supply - p.rail) * p.current,
                ];
            }
        }
        if s.mode != s.next || s.next == Mode::Response {
            let error = (p.rail - expected).abs();
            if !error.is_finite() || error > self.bound_v {
                return Err(format!(
                    "{} ns · rail mismatch {error} V exceeds {} V. Keep the detailed study.",
                    p.now, self.bound_v
                ));
            }
            s.error_v = s.error_v.max(error);
        }
        if !p.watts.iter().all(|x| x.is_finite()) {
            return Err("Nonfinite boundary power.".into());
        }
        s.mode = s.next;
        s.dirty = false;
        Ok(s)
    }
}
impl Stepping for Switchable {
    fn name(&self) -> &str {
        "Selectable supply loop"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        [2, 3, SELECT]
            .into_iter()
            .flat_map(|i| [0, 1, ACTIVE, SOLVES, 10].map(|p| (i, p)))
            .collect()
    }
    fn now(&self) -> Time {
        self.state.point.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, p: PortId, v: Value) -> Result<(), StepError> {
        let ty = self
            .ports
            .get(usize::from(p))
            .ok_or(StepError::NoSuchPort(p))?
            .ty;
        let wrong = || StepError::WrongType {
            port: p,
            expected: ty,
        };
        match p {
            2 | 3 => {
                let x = v.as_real().filter(|x| x.is_finite()).ok_or_else(wrong)?;
                if p == 2 {
                    self.state.point.current = x
                } else {
                    self.state.point.supply = x
                }
            }
            SELECT => {
                self.state.next = match v.as_int() {
                    Some(0) => Mode::Circuit,
                    Some(1) => Mode::Equivalent,
                    Some(2) if !self.observed.is_empty() => Mode::Response,
                    _ => return Err(wrong()),
                }
            }
            _ => return Err(StepError::NotAnInput(p)),
        }
        self.state.dirty = true;
        Ok(())
    }
    fn output(&self, p: PortId) -> Option<Value> {
        let s = self.state;
        Some(match p {
            0 => Value::Real(s.point.rail),
            1 | 6 if s.mode == Mode::Response => return None,
            1 => Value::Real(s.point.watts[2]),
            4..=6 => Value::Real(s.point.joules[usize::from(p - 4)]),
            ACTIVE => Value::Int(s.mode as i64),
            SOLVES => Value::Int(s.solves),
            10 => Value::Real(s.error_v),
            _ => return None,
        })
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0;
        if self.state.dirty {
            match self.settle(self.state) {
                Ok(next) => self.state = next,
                Err(e) => self.failure = Some(e),
            }
            work += 1;
        }
        let p = &mut self.state.point;
        let dt = t.saturating_sub(p.now);
        if dt > 0 {
            for (j, w) in p.joules.iter_mut().zip(p.watts) {
                *j += w * (dt as f64 * 1e-9)
            }
            if !p.joules.iter().all(|j| j.is_finite()) {
                self.failure = Some("Nonfinite loop integral.".into())
            }
            if self.state.mode == Mode::Response && self.observed.last().is_none_or(|r| r.at < t) {
                self.failure = Some("The run outlasted the response recording.".into())
            }
            p.now = t;
            work += 1;
        }
        Advanced {
            reached: p.now,
            work,
        }
    }
    fn advance_failure(&self) -> Option<String> {
        self.failure.clone()
    }
    fn state_hash(&self) -> u64 {
        self.state.hash(self.model)
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.state),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        self.state = *s
            .state
            .downcast_ref::<Saved>()
            .filter(|x| x.point.now == s.time && x.hash(self.model) == s.hash)
            .ok_or(StepError::ForeignSnapshot)?;
        self.failure = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exactly_one_model_integrates_each_side_of_a_change() {
        let mut load = Switchable::new(0.2, 1e-6, vec![]).unwrap();
        load.set_input(3, Value::Real(5.)).unwrap();
        load.set_input(2, Value::Real(2.)).unwrap();
        load.advance_to(500_000_000);
        let solves = load.output(SOLVES);
        load.set_input(2, Value::Real(1.)).unwrap();
        load.set_input(SELECT, Value::Int(1)).unwrap();
        load.advance_to(900_000_000);
        assert_eq!(load.output(SOLVES), solves);
        load.set_input(SELECT, Value::Int(0)).unwrap();
        load.advance_to(1_000_000_000);
        for (p, want) in [(4, 7.5), (5, 7.), (6, 0.5)] {
            assert!((load.output(p).unwrap().as_real().unwrap() - want).abs() < 1e-9);
        }
    }
    #[test]
    fn no_silent_heat_or_reverse_map_from_a_measured_rail() {
        let response = [0, 100]
            .map(|at| Reading {
                at,
                supply: 5.,
                current: 2.,
                load: 4.61,
            })
            .to_vec();
        let mut load = Switchable::new(0.2, 0.02, response).unwrap();
        load.set_input(2, Value::Real(2.)).unwrap();
        load.set_input(3, Value::Real(5.)).unwrap();
        load.set_input(SELECT, Value::Int(2)).unwrap();
        load.advance_to(50);
        assert_eq!(load.output(0), Some(Value::Real(4.61)));
        assert_eq!(load.output(1), None);
        load.set_input(SELECT, Value::Int(0)).unwrap();
        load.advance_to(50);
        assert!(load.advance_failure().unwrap().contains("restart"));
    }
}
