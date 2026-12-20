//! A directed SI wire with an explicit sign, sample-and-hold, and
//! transport delay. A change arriving at a sample instant follows that
//! instant's internal deadline. It first crosses at the *next* sample.
//! With no sampling, every change crosses after the stated delay.
use lince_wire::stepping::{
    Advanced, Clock, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Shape {
    ty: Ty,
    negate: bool,
    sample: Time,
    delay: Time,
}
#[derive(Clone)]
struct Saved {
    shape: Shape,
    now: Time,
    shown: Value,
    pending: BTreeMap<Time, Value>,
    failure: Option<&'static str>,
}
impl Saved {
    fn hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.bytes(format!("{:?}", self.shape).as_bytes());
        h.u64(self.now);
        h.value(self.shown);
        for (at, value) in &self.pending {
            h.u64(*at);
            h.value(*value);
        }
        if let Some(reason) = self.failure {
            h.bytes(reason.as_bytes())
        }
        h.finish()
    }
}

pub struct Exchange {
    ports: [Port; 2],
    state: Saved,
}
impl Exchange {
    /// The unwritten value of a stream differs from a valid frame at zero.
    pub fn idle(mut self, value: Value) -> Result<Self, &'static str> {
        if !value.fits(self.state.shape.ty) || value.as_real().is_some_and(|x| !x.is_finite()) {
            return Err("Wrong initial exchange value.");
        }
        self.state.shown = value;
        Ok(self)
    }

    pub fn new(ty: Ty, negate: bool, sample: Time, delay: Time) -> Result<Self, &'static str> {
        if negate && ty == Ty::Bool {
            return Err("Only numeric signals have a sign.");
        }
        if sample.checked_add(delay).is_none() {
            return Err("Sample plus delay exceeds the clock range.");
        }
        Ok(Self {
            ports: [Port::input("receive", ty), Port::output("send", ty)],
            state: Saved {
                shape: Shape {
                    ty,
                    negate,
                    sample,
                    delay,
                },
                now: 0,
                shown: Value::zero(ty),
                pending: BTreeMap::new(),
                failure: None,
            },
        })
    }
}
impl Stepping for Exchange {
    fn name(&self) -> &str {
        "Exchange"
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn clock(&self) -> Clock {
        Clock::fixed(self.state.shape.sample)
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        if self.state.shape.delay == 0 && self.state.shape.sample == 0 {
            vec![(0, 1)]
        } else {
            vec![]
        }
    }
    fn now(&self) -> Time {
        self.state.now
    }
    fn next_due(&self) -> Option<Time> {
        self.state.pending.keys().next().copied()
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        if port > 1 {
            return Err(StepError::NoSuchPort(port));
        }
        if port == 1 {
            return Err(StepError::NotAnInput(port));
        }
        let Shape {
            ty,
            negate,
            sample,
            delay,
        } = self.state.shape;
        let wrong = StepError::WrongType { port, expected: ty };
        if !value.fits(ty) || value.as_real().is_some_and(|x| !x.is_finite()) {
            return Err(wrong);
        }
        let value = match (negate, value) {
            (true, Value::Real(v)) => Value::Real(-v),
            (true, Value::Int(v)) => Value::Int(v.checked_neg().ok_or(wrong)?),
            _ => value,
        };
        let t = self.state.now;
        if sample == 0 && delay == 0 {
            self.state.shown = value;
            return Ok(());
        }
        let wait = if sample == 0 { 0 } else { sample - t % sample };
        let Some(due) = t.checked_add(wait).and_then(|x| x.checked_add(delay)) else {
            self.state.failure = Some("Transport deadline exceeds the clock range.");
            return Ok(());
        };
        if sample == 0 && self.state.pending.contains_key(&due) {
            self.state.failure = Some(
                "Transport delay cannot merge distinct microsteps. Give the edges distinct nanoseconds.",
            );
        } else if self.state.pending.len() >= 65536 && !self.state.pending.contains_key(&due) {
            self.state.failure =
                Some("More than 65,536 changes are waiting in one transport delay.");
        } else {
            self.state.pending.insert(due, value);
        }
        Ok(())
    }
    fn output(&self, p: PortId) -> Option<Value> {
        (p == 1).then_some(self.state.shown)
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0;
        while self.next_due().is_some_and(|at| at <= t) {
            if let Some((_, value)) = self.state.pending.pop_first() {
                self.state.shown = value;
                work += 1
            }
        }
        self.state.now = self.state.now.max(t);
        Advanced {
            reached: self.now(),
            work,
        }
    }
    fn advance_failure(&self) -> Option<String> {
        self.state.failure.map(str::to_owned)
    }
    fn state_hash(&self) -> u64 {
        self.state.hash()
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.state.clone()),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        let incoming = s
            .state
            .downcast_ref::<Saved>()
            .filter(|x| x.shape == self.state.shape && x.now == s.time && x.hash() == s.hash)
            .ok_or(StepError::ForeignSnapshot)?;
        self.state = incoming.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampled_before_delay_and_restored_with_both_values_in_flight() {
        let mut e = Exchange::new(Ty::Int, true, 25, 60).unwrap();
        e.advance_to(7);
        e.set_input(0, Value::Int(2)).unwrap();
        e.advance_to(24);
        e.set_input(0, Value::Int(3)).unwrap();
        e.advance_to(25);
        e.set_input(0, Value::Int(4)).unwrap();
        let before = e.get_state();
        for _ in 0..2 {
            assert_eq!(e.next_due(), Some(85));
            e.advance_to(85);
            assert_eq!(e.output(1), Some(Value::Int(-3)));
            e.advance_to(110);
            assert_eq!(e.output(1), Some(Value::Int(-4)));
            assert_eq!(e.next_due(), None);
            e.set_state(&before).unwrap();
        }
    }
    #[test]
    fn direct_sign_has_no_hidden_tick() {
        let mut e = Exchange::new(Ty::Int, true, 0, 0).unwrap();
        assert_eq!(e.feedthrough(), [(0, 1)]);
        e.set_input(0, Value::Int(3)).unwrap();
        assert_eq!(e.output(1), Some(Value::Int(-3)));
        assert!(e.set_input(0, Value::Int(i64::MIN)).is_err());
        assert!(Exchange::new(Ty::Bool, true, 1, 0).is_err());
    }
}
