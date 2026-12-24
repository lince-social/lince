use std::any::Any;
use std::fmt;

pub type Time = u64;
pub type Microstep = u32;
pub type SourceId = u32;
pub type PortId = u16;
pub type Frame = u32;

pub const SOURCE_INPUT: SourceId = 0;
pub const NO_FRAME: Frame = 0;
pub const SECOND: Time = 1_000_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stamp {
    pub time: Time,
    pub micro: Microstep,
    pub source: SourceId,
}

impl Stamp {
    pub const fn new(time: Time, micro: Microstep, source: SourceId) -> Stamp {
        Stamp {
            time,
            micro,
            source,
        }
    }

    pub const fn after(self, delay: Time, source: SourceId) -> Stamp {
        if delay == 0 {
            Stamp {
                time: self.time,
                micro: self.micro.saturating_add(1),
                source,
            }
        } else {
            Stamp {
                time: self.time.saturating_add(delay),
                micro: 0,
                source,
            }
        }
    }
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{:09} s · µ{} · source {}",
            self.time / SECOND,
            self.time % SECOND,
            self.micro,
            self.source
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Clock {
    pub period: Time,
}

pub const DYNAMICS: Clock = Clock::fixed(crate::dynamics::TICK_NS);

impl Clock {
    pub const EVENTS: Clock = Clock { period: 0 };

    pub const fn fixed(period: Time) -> Clock {
        Clock { period }
    }

    pub const fn time_of(self, tick: u64) -> Time {
        tick.saturating_mul(self.period)
    }

    pub fn ticks_at(self, t: Time) -> u64 {
        t.checked_div(self.period).unwrap_or(0)
    }

    pub fn next_after(self, t: Time) -> Option<Time> {
        t.checked_div(self.period)
            .map(|ticks| self.time_of(ticks.saturating_add(1)))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Dim(pub [i8; 7]);

const DIM_SYMBOLS: [&str; 7] = ["m", "kg", "s", "A", "K", "mol", "cd"];

impl Dim {
    pub const NONE: Dim = Dim([0; 7]);
    pub const LENGTH: Dim = Dim([1, 0, 0, 0, 0, 0, 0]);
    pub const MASS: Dim = Dim([0, 1, 0, 0, 0, 0, 0]);
    pub const TIME: Dim = Dim([0, 0, 1, 0, 0, 0, 0]);
    pub const CURRENT: Dim = Dim([0, 0, 0, 1, 0, 0, 0]);
    pub const TEMPERATURE: Dim = Dim([0, 0, 0, 0, 1, 0, 0]);
    pub const AMOUNT: Dim = Dim([0, 0, 0, 0, 0, 1, 0]);
    pub const LUMINOUS: Dim = Dim([0, 0, 0, 0, 0, 0, 1]);

    pub const fn times(self, other: Dim) -> Dim {
        let mut d = [0i8; 7];
        let mut i = 0;
        while i < 7 {
            d[i] = self.0[i].saturating_add(other.0[i]);
            i += 1;
        }
        Dim(d)
    }

    pub const fn per(self, other: Dim) -> Dim {
        let mut d = [0i8; 7];
        let mut i = 0;
        while i < 7 {
            d[i] = self.0[i].saturating_sub(other.0[i]);
            i += 1;
        }
        Dim(d)
    }

    pub fn is_none(self) -> bool {
        self == Dim::NONE
    }
}

impl fmt::Display for Dim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (symbol, &e) in DIM_SYMBOLS.iter().zip(self.0.iter()) {
            if e == 0 {
                continue;
            }
            if !first {
                f.write_str("·")?;
            }
            first = false;
            f.write_str(symbol)?;
            if e != 1 {
                write!(f, "^{e}")?;
            }
        }
        if first {
            f.write_str("1")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Bool,
    Int,
    Real { dim: Dim, frame: Frame },
}

impl Ty {
    pub const fn real(dim: Dim) -> Ty {
        Ty::Real {
            dim,
            frame: NO_FRAME,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Bool => f.write_str("a truth value"),
            Ty::Int => f.write_str("a whole number"),
            Ty::Real { dim, frame } if *frame == NO_FRAME => write!(f, "a quantity in {dim}"),
            Ty::Real { dim, frame } => write!(f, "a quantity in {dim}, frame {frame}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Real(f64),
}

impl Value {
    pub const fn zero(ty: Ty) -> Value {
        match ty {
            Ty::Bool => Value::Bool(false),
            Ty::Int => Value::Int(0),
            Ty::Real { .. } => Value::Real(0.0),
        }
    }

    pub const fn fits(self, ty: Ty) -> bool {
        matches!(
            (self, ty),
            (Value::Bool(_), Ty::Bool)
                | (Value::Int(_), Ty::Int)
                | (Value::Real(_), Ty::Real { .. })
        )
    }

    pub const fn as_bool(self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(b),
            _ => None,
        }
    }

    pub const fn as_int(self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(i),
            _ => None,
        }
    }

    pub const fn as_real(self) -> Option<f64> {
        match self {
            Value::Real(r) => Some(r),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Real(r) => write!(f, "{r}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Causality {
    Input,
    Output,
    Parameter,
}

impl fmt::Display for Causality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Causality::Input => "an input",
            Causality::Output => "an output",
            Causality::Parameter => "a parameter",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub ty: Ty,
    pub causality: Causality,
}

impl Port {
    pub fn input(name: &str, ty: Ty) -> Port {
        Port {
            name: name.to_string(),
            ty,
            causality: Causality::Input,
        }
    }

    pub fn output(name: &str, ty: Ty) -> Port {
        Port {
            name: name.to_string(),
            ty,
            causality: Causality::Output,
        }
    }

    pub fn parameter(name: &str, ty: Ty) -> Port {
        Port {
            name: name.to_string(),
            ty,
            causality: Causality::Parameter,
        }
    }
}

pub struct Snapshot {
    pub time: Time,
    pub hash: u64,
    pub state: Box<dyn Any + Send>,
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("time", &self.time)
            .field("hash", &format_args!("{:016x}", self.hash))
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepError {
    NoSuchPort(PortId),
    NotAnInput(PortId),
    WrongType {
        port: PortId,
        expected: Ty,
    },
    ForeignSnapshot,
    Unavailable,
}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StepError::NoSuchPort(p) => write!(f, "There is no port {p}."),
            StepError::NotAnInput(p) => write!(f, "Port {p} is not an input."),
            StepError::WrongType { port, expected } => {
                write!(f, "Port {port} takes {expected}.")
            }
            StepError::Unavailable => f.write_str("The domain cannot accept further inputs."),
            StepError::ForeignSnapshot => {
                f.write_str("The snapshot belongs to another domain or another shape.")
            }
        }
    }
}

impl std::error::Error for StepError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Advanced {
    pub reached: Time,
    pub work: u32,
}

pub trait Stepping {
    fn name(&self) -> &str;
    fn clock(&self) -> Clock;
    fn ports(&self) -> &[Port];
    fn feedthrough(&self) -> Vec<(PortId, PortId)>;
    fn now(&self) -> Time;
    fn next_due(&self) -> Option<Time>;
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError>;
    fn output(&self, port: PortId) -> Option<Value>;
    fn advance_to(&mut self, t: Time) -> Advanced;
    fn guard_trips(&self) -> u64 {
        0
    }
    fn guard_path(&self) -> Vec<Stamp> {
        Vec::new()
    }
    fn early_return(&self) -> Option<Time> {
        None
    }
    fn advance_failure(&self) -> Option<String> {
        None
    }
    fn rollback_unavailable(&self) -> Option<String> {
        None
    }
    fn requires_checked_advance(&self) -> bool {
        false
    }
    fn recover_failed_point(&mut self, saved: &Snapshot) -> Result<(), StepError> {
        self.set_state(saved)
    }
    fn get_state(&self) -> Snapshot;
    fn save_into(&self, _slot: &mut Snapshot) -> bool {
        false
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError>;
    fn state_hash(&self) -> u64;
}

pub trait StateBytes: Stepping {
    fn state_bytes(&self) -> Vec<u8>;
    fn set_state_bytes(&mut self, bytes: &[u8]) -> Result<(), StepError>;
}

#[derive(Clone, Copy, Debug)]
pub struct StateHasher(u64);

impl Default for StateHasher {
    fn default() -> Self {
        StateHasher::new()
    }
}

impl StateHasher {
    pub const fn new() -> StateHasher {
        StateHasher(0xcbf2_9ce4_8422_2325)
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    pub fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn i64(&mut self, v: i64) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }

    pub fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }

    pub fn value(&mut self, v: Value) {
        match v {
            Value::Bool(b) => self.bytes(&[0, b as u8]),
            Value::Int(i) => {
                self.bytes(&[1]);
                self.i64(i);
            }
            Value::Real(r) => {
                self.bytes(&[2]);
                self.f64(r);
            }
        }
    }

    pub fn stamp(&mut self, s: Stamp) {
        self.u64(s.time);
        self.u32(s.micro);
        self.u32(s.source);
    }

    pub const fn finish(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_order_by_time_then_microstep_then_source() {
        let mut v = [
            Stamp::new(2, 0, 1),
            Stamp::new(1, 1, 1),
            Stamp::new(1, 0, 2),
            Stamp::new(1, 0, 1),
        ];
        v.sort();
        assert_eq!(
            v,
            [
                Stamp::new(1, 0, 1),
                Stamp::new(1, 0, 2),
                Stamp::new(1, 1, 1),
                Stamp::new(2, 0, 1)
            ]
        );
        assert_eq!(Stamp::new(5, 3, 1).after(0, 7), Stamp::new(5, 4, 7));
        assert_eq!(Stamp::new(5, 3, 1).after(10, 7), Stamp::new(15, 0, 7));
    }

    #[test]
    fn the_dynamics_tick_maps_onto_time_exactly() {
        assert_eq!(DYNAMICS.time_of(120), 120 * crate::dynamics::TICK_NS);
        assert_eq!(DYNAMICS.ticks_at(DYNAMICS.time_of(7)), 7);
        assert_eq!(DYNAMICS.ticks_at(DYNAMICS.time_of(7) - 1), 6);
        assert_eq!(DYNAMICS.next_after(0), Some(crate::dynamics::TICK_NS));
        assert_eq!(Clock::EVENTS.next_after(5), None);
    }

    #[test]
    fn dimensions_multiply_divide_and_read() {
        let speed = Dim::LENGTH.per(Dim::TIME);
        assert_eq!(speed.times(Dim::TIME), Dim::LENGTH);
        assert_eq!(speed.to_string(), "m·s^-1");
        assert_eq!(Dim::NONE.to_string(), "1");
        assert!(Value::Real(1.0).fits(Ty::real(Dim::LENGTH)));
        assert!(!Value::Int(1).fits(Ty::real(Dim::LENGTH)));
    }

    #[test]
    fn the_state_hash_is_fnv1a() {
        let mut h = StateHasher::new();
        h.bytes(b"a");
        assert_eq!(h.finish(), 0xaf63_dc4c_8601_ec8c);
    }
}
