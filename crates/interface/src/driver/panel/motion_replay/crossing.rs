//! Inert selected outputs for a single horizontal row. Recording the observed
//! position, coverage and membership as inputs keeps this copy free of World,
//! trigger callbacks and output dispatchers, even when seeking backwards.
use lince_dynamics::TICK_NS;
use lince_wire::stepping::{
    Advanced, Clock, DYNAMICS, Dim, Port, PortId, Snapshot, StateBytes, StateHasher, StepError,
    Stepping, Time, Ty, Value,
};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Sample {
    pub x: f64,
    pub inside: bool,
    pub covered: bool,
}
#[derive(Clone)]
pub(super) struct Crossing {
    ports: [Port; 3],
    now: Time,
    pub sample: Sample,
    pending: Sample,
}
impl Crossing {
    pub fn new() -> Self {
        Self {
            ports: [
                Port::input("horizontal position", Ty::real(Dim::NONE)),
                Port::input("inside Area", Ty::Bool),
                Port::input("observed", Ty::Bool),
            ],
            now: 0,
            sample: Sample::default(),
            pending: Sample::default(),
        }
    }
}
impl Stepping for Crossing {
    fn name(&self) -> &str {
        "Area crossing"
    }
    fn clock(&self) -> Clock {
        DYNAMICS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![]
    }
    fn now(&self) -> Time {
        self.now
    }
    fn next_due(&self) -> Option<Time> {
        DYNAMICS.next_after(self.now)
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        match (port, value) {
            (0, Value::Real(x)) if x.is_finite() => self.pending.x = x,
            (1, Value::Bool(inside)) => self.pending.inside = inside,
            (2, Value::Bool(covered)) => self.pending.covered = covered,
            _ => return Err(StepError::ForeignSnapshot),
        }
        Ok(())
    }
    fn output(&self, _: PortId) -> Option<Value> {
        None
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let due = self.next_due().is_some_and(|tick| tick <= t);
        if due {
            self.sample = self.pending;
        }
        self.now = self.now.max(t);
        Advanced {
            reached: self.now,
            work: u32::from(due),
        }
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.state_hash(),
            state: Box::new(self.clone()),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        self.clone_from(s.state.downcast_ref().ok_or(StepError::ForeignSnapshot)?);
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.bytes(&self.state_bytes());
        h.finish()
    }
}
impl StateBytes for Crossing {
    fn state_bytes(&self) -> Vec<u8> {
        let mut bytes = self.now.to_le_bytes().to_vec();
        for s in [self.sample, self.pending] {
            bytes.extend_from_slice(&s.x.to_le_bytes());
            bytes.extend_from_slice(&[s.inside as u8, s.covered as u8]);
        }
        bytes
    }
    fn set_state_bytes(&mut self, bytes: &[u8]) -> Result<(), StepError> {
        if bytes.len() != 28 {
            return Err(StepError::ForeignSnapshot);
        }
        let read = |i: usize| -> Result<[u8; 8], StepError> {
            bytes[i..i + 8]
                .try_into()
                .map_err(|_| StepError::ForeignSnapshot)
        };
        let sample = |i| -> Result<Sample, StepError> {
            let x = f64::from_le_bytes(read(i)?);
            if !x.is_finite() || bytes[i + 8] > 1 || bytes[i + 9] > 1 {
                return Err(StepError::ForeignSnapshot);
            }
            Ok(Sample {
                x,
                inside: bytes[i + 8] != 0,
                covered: bytes[i + 9] != 0,
            })
        };
        let now = u64::from_le_bytes(read(0)?);
        if now % TICK_NS != 0 {
            return Err(StepError::ForeignSnapshot);
        }
        (self.now, self.sample, self.pending) = (now, sample(8)?, sample(18)?);
        Ok(())
    }
}
