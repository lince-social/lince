//! A firmware output and an exclusive selector integrated as one domain.
//! Publishing only the resolved output prevents a same-time firmware edge
//! from escaping between two writes.

use super::MS;
use lince_kernel::{
    Advanced, Clock, Dim, Port, PortId, SECOND, Snapshot, StepError, Stepping, Time, Ty, Value,
};
use lince_wire::stepping::StateHasher;
use serde::{Deserialize, Serialize};

pub(super) const CONTROL: PortId = 0;
pub(super) const POWER: PortId = 1;
pub(super) const PERIOD: PortId = 2;
pub(super) const FIRMWARE: PortId = 3;
pub(super) const DELIVERED: PortId = 4;
pub(super) const CURRENT: PortId = 5;
pub(super) const BUSY: PortId = 6;
pub(super) const EDGE: PortId = 7;
pub(super) const GLOW: PortId = 8;
pub(super) const VISIBLE: PortId = 9;
pub(super) const MANUAL_HIGH: PortId = 10;
pub(super) const MANUAL_LOW: PortId = 11;
pub(super) const RELEASE: i64 = 0;
pub(super) const START: i64 = 1;
pub(super) const LOW: i64 = 2;
pub(super) const QUIET: i64 = 3;
const WIDTH: Time = 100 * MS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Handover {
    #[default]
    Immediate,
    /// Reveal firmware at its next low, or after one pulse width at most.
    Low,
}

pub fn greeting(start: u64) -> Option<([(u64, bool); 8], u64)> {
    let end = start.checked_add(8 * WIDTH)?;
    Some((
        std::array::from_fn(|i| (start + i as u64 * WIDTH, i % 2 == 0)),
        end,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    generation: u64,
    start: Time,
    handover: Handover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Signal {
    pub at: Time,
    period: Time,
    powered: bool,
    quiet: bool,
    generation: u64,
    pattern: Option<Pattern>,
    glow_until: Time,
    #[serde(default)]
    manual: Option<(bool, Time)>,
}

impl Default for Signal {
    fn default() -> Self {
        Self {
            at: 0,
            period: SECOND,
            powered: true,
            quiet: false,
            generation: 0,
            pattern: None,
            glow_until: 0,
            manual: None,
        }
    }
}

impl Signal {
    pub fn valid(self) -> bool {
        self.period > WIDTH
            && self.period <= 60 * SECOND
            && self.period.is_multiple_of(MS)
            && self.glow_until.is_multiple_of(MS)
            && self.glow_until <= self.at.saturating_add(60 * SECOND)
            && self.manual.is_none_or(|(_, end)| {
                self.pattern.is_none()
                    && end.is_multiple_of(MS)
                    && end > self.at
                    && end - self.at <= 60 * SECOND
            })
            && self.pattern.is_none_or(|p| {
                self.generation == p.generation
                    && p.start <= self.at
                    && p.start.is_multiple_of(MS)
                    && (self.at - p.start < 8 * WIDTH
                        || (p.handover == Handover::Low
                            && self.firmware()
                            && self.at - p.start < 9 * WIDTH))
            })
    }
    fn firmware(self) -> bool {
        self.at % self.period < WIDTH
    }
    fn delivered(self) -> bool {
        if let Some((high, _)) = self.manual {
            return high;
        }
        if let Some(p) = self.pattern {
            let interval = (self.at - p.start) / WIDTH;
            return interval < 8 && interval.is_multiple_of(2);
        }
        self.firmware() && (!self.quiet || (self.at / self.period).is_multiple_of(2))
    }
    fn edge(self) -> bool {
        self.pattern.is_some_and(|p| {
            let dt = self.at - p.start;
            dt < 8 * WIDTH && dt.is_multiple_of(WIDTH)
        })
    }
    fn retire(&mut self) {
        if self.manual.is_some_and(|(_, end)| self.at >= end) {
            self.manual = None;
        }
        if let Some(p) = self.pattern {
            let elapsed = self.at - p.start;
            if self.generation != p.generation
                || elapsed >= 8 * WIDTH
                    && (p.handover == Handover::Immediate
                        || !self.firmware()
                        || elapsed >= 9 * WIDTH)
            {
                self.pattern = None;
            }
        }
    }
    fn next(self) -> Option<Time> {
        let phase = self.at % self.period;
        let until = if phase < WIDTH {
            WIDTH - phase
        } else {
            self.period - phase
        };
        let ordinary = self.at.checked_add(until);
        let edge = self.pattern.and_then(|p| {
            let phase = (self.at - p.start) % WIDTH;
            self.at.checked_add(WIDTH - phase)
        });
        let glow = (self.glow_until > self.at).then_some(self.glow_until);
        [ordinary, edge, glow, self.manual.map(|(_, end)| end)]
            .into_iter()
            .flatten()
            .min()
    }
}

pub(super) struct Lamp {
    signal: Signal,
    ports: [Port; 12],
}

impl Lamp {
    pub fn new(signal: Signal) -> Self {
        Self {
            signal,
            ports: [
                Port::input("driver selector", Ty::Int),
                Port::input("powered", Ty::Bool),
                Port::input("firmware period ns", Ty::Int),
                Port::output("firmware", Ty::Bool),
                Port::output("driver", Ty::Bool),
                Port::output("current A", Ty::real(Dim::CURRENT)),
                Port::output("busy", Ty::Bool),
                Port::output("override edge", Ty::Bool),
                Port::input("lens glow until ns", Ty::Int),
                Port::output("visible", Ty::Bool),
                Port::input("manual high until ns", Ty::Int),
                Port::input("manual low until ns", Ty::Int),
            ],
        }
    }
}

impl Stepping for Lamp {
    fn name(&self) -> &str {
        "lamp driver"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        [CONTROL, POWER, PERIOD, GLOW, MANUAL_HIGH, MANUAL_LOW]
            .into_iter()
            .flat_map(|input| {
                [FIRMWARE, DELIVERED, CURRENT, BUSY, EDGE, VISIBLE].map(|out| (input, out))
            })
            .collect()
    }
    fn now(&self) -> Time {
        self.signal.at
    }
    fn next_due(&self) -> Option<Time> {
        self.signal.next()
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let expected = self
            .ports
            .get(usize::from(port))
            .ok_or(StepError::NoSuchPort(port))?
            .ty;
        let invalid = StepError::WrongType { port, expected };
        let s = &mut self.signal;
        match (port, value) {
            // An unplug retires only the policy's pending edges. Independent
            // edits to firmware, lens appearance and manual control survive.
            (CONTROL, Value::Int(RELEASE)) => s.pattern = None,
            (CONTROL, Value::Int(QUIET)) => s.quiet = true,
            (MANUAL_HIGH | MANUAL_LOW, Value::Int(end)) if end > s.at as i64 => {
                // Manual takeover cancels the sequence, it cannot resume stale
                // flashes when the higher-priority hold ends.
                s.pattern = None;
                s.manual = Some((port == MANUAL_HIGH, end as u64));
            }
            (CONTROL, Value::Int(code @ (START | LOW)))
                if s.pattern.is_none()
                    && s.manual.is_none()
                    && s.at.checked_add(9 * WIDTH).is_some() =>
            {
                s.generation = s.generation.checked_add(1).ok_or(invalid)?;
                s.pattern = Some(Pattern {
                    generation: s.generation,
                    start: s.at,
                    handover: if code == START {
                        Handover::Immediate
                    } else {
                        Handover::Low
                    },
                });
            }
            (POWER, Value::Bool(powered)) => s.powered = powered,
            (PERIOD, Value::Int(period))
                if period > WIDTH as i64 && period <= 60 * SECOND as i64 =>
            {
                s.period = period as u64
            }
            (GLOW, Value::Int(until)) if until >= 0 && until as u64 >= s.at => {
                s.glow_until = until as u64
            }
            (CONTROL | POWER | PERIOD | GLOW | MANUAL_HIGH | MANUAL_LOW, _) => return Err(invalid),
            _ => return Err(StepError::NotAnInput(port)),
        }
        s.retire();
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        let s = self.signal;
        let lit = s.powered && s.delivered();
        Some(match port {
            FIRMWARE => Value::Bool(s.firmware()),
            DELIVERED => Value::Bool(s.delivered()),
            CURRENT => Value::Real(if lit { 0.020 } else { 0.0 }),
            BUSY => Value::Bool(s.pattern.is_some() || s.manual.is_some()),
            EDGE => Value::Bool(s.edge()),
            VISIBLE => Value::Bool(lit || s.at < s.glow_until),
            _ => return None,
        })
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0;
        while let Some(next) = self.signal.next().filter(|&n| n <= t) {
            self.signal.at = next;
            self.signal.retire();
            work += 1;
            if work == 64 {
                break;
            }
        }
        if work < 64 {
            self.signal.at = self.signal.at.max(t);
        }
        Advanced {
            reached: self.now(),
            work,
        }
    }
    fn save_into(&self, slot: &mut Snapshot) -> bool {
        let Some(dst) = slot.state.downcast_mut::<Signal>() else { return false };
        *dst = self.signal;
        slot.time = self.now();
        slot.hash = self.state_hash();
        true
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.signal),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let s = snapshot
            .state
            .downcast_ref::<Signal>()
            .ok_or(StepError::ForeignSnapshot)?;
        if !s.valid() {
            return Err(StepError::ForeignSnapshot);
        }
        self.signal = *s;
        Ok(())
    }
    fn state_hash(&self) -> u64 {
        let mut hash = StateHasher::new();
        let s = self.signal;
        hash.u64(s.at);
        hash.u64(s.period);
        hash.u64(s.generation);
        hash.u64(s.glow_until);
        hash.bytes(&[u8::from(s.powered), u8::from(s.quiet)]);
        hash.bytes(&[u8::from(s.manual.is_some()), u8::from(s.pattern.is_some())]);
        if let Some((high, end)) = s.manual {
            hash.bytes(&[u8::from(high)]);
            hash.u64(end);
        }
        if let Some(p) = s.pattern {
            hash.u64(p.generation);
            hash.u64(p.start);
            hash.bytes(&[p.handover as u8]);
        }
        hash.finish()
    }
}
