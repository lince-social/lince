//! Capture and delivery are different instants. Only signed nanosecond
//! timestamps cross the media boundary. No payload, URI or device lease
//! is reachable from this adapter or its snapshots.
use lince_wire::stepping::{
    Advanced, Clock, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};
#[derive(Clone, Copy)]
struct State {
    now: Time,
    captured: i64,
    received: Time,
    count: i64,
}
impl State {
    fn hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.now);
        h.i64(self.captured);
        h.u64(self.received);
        h.i64(self.count);
        h.finish()
    }
}
pub struct FrameClock {
    ports: [Port; 4],
    state: State,
}
impl Default for FrameClock {
    fn default() -> Self {
        Self {
            ports: [
                Port::input("capture", Ty::Int),
                Port::output("frame", Ty::Int),
                Port::output("count", Ty::Int),
                Port::output("age_ns", Ty::Int),
            ],
            state: State {
                now: 0,
                captured: -1,
                received: 0,
                count: 0,
            },
        }
    }
}
impl Stepping for FrameClock {
    fn name(&self) -> &str {
        "Frame timestamps"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![(0, 1), (0, 2), (0, 3)]
    }
    fn now(&self) -> Time {
        self.state.now
    }
    fn next_due(&self) -> Option<Time> {
        None
    }
    fn set_input(&mut self, p: PortId, v: Value) -> Result<(), StepError> {
        if p >= 4 {
            return Err(StepError::NoSuchPort(p));
        }
        if p != 0 {
            return Err(StepError::NotAnInput(p));
        }
        let s = &mut self.state;
        let Some(t) = v.as_int().filter(|&t| {
            t > s.captured && t >= 0 && (t as u64) <= s.now && s.now <= i64::MAX as u64
        }) else {
            return Err(StepError::WrongType {
                port: p,
                expected: Ty::Int,
            });
        };
        s.captured = t;
        s.received = s.now;
        s.count = s.count.saturating_add(1);
        Ok(())
    }
    fn output(&self, p: PortId) -> Option<Value> {
        Some(Value::Int(match p {
            1 => self.state.captured,
            2 => self.state.count,
            3 if self.state.count == 0 => -1,
            3 => self.state.received as i64 - self.state.captured,
            _ => return None,
        }))
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        self.state.now = self.state.now.max(t);
        Advanced {
            reached: self.now(),
            work: 0,
        }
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
        self.state = *s
            .state
            .downcast_ref::<State>()
            .filter(|x| x.now == s.time && x.hash() == s.hash)
            .ok_or(StepError::ForeignSnapshot)?;
        Ok(())
    }
}
