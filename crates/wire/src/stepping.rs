//! The stepping interface of the one time and event kernel (Workspace architecture M5, stage
//! 044a, EVT.T04).
//!
//! Every simulation domain — a Dynamics world, an activity of functional devices, later a network
//! solver, an emulator or an external worker — is advanced by one master through the same few
//! operations: its ports with their units and causality, advance to a time, get state, set state.
//! The kernel itself (`lince-kernel`) orders events, keeps timers, checks the one typed form and
//! is the master; a Dynamics world implements [`Stepping`] in `lince-dynamics` beside its thread,
//! which keeps its own 120 Hz loop.
//!
//! # Time and order (M5.R1, D03.7)
//!
//! - A time is an integer count of nanoseconds on a domain's clock ([`Time`]). A clock declares
//!   its rate ([`Clock`]); tick `k` of a fixed-step clock is exactly `k × period`, so the
//!   Dynamics tick ([`DYNAMICS`], 8,333,333 ns) maps onto it with no rounding.
//! - Events order by time, then microstep, then source id ([`Stamp`], whose derived order is that
//!   one). Equal events have one order on every machine: nothing in it depends on an address, a
//!   hash seed or a thread.
//!
//! # Units (M5.R4)
//!
//! A real value carries a dimension ([`Dim`], exponents of the seven SI base quantities) and a
//! frame ([`Frame`]); values cross ports in SI base units. The kernel's one checker refuses an
//! operation, a connection or an assignment whose dimensions or frames differ.

use std::any::Any;
use std::fmt;

/// A time on a domain's clock: nanoseconds.
pub type Time = u64;
/// The order of events at one time: an event caused with no delay takes the next microstep.
pub type Microstep = u32;
/// What caused an event: a node of an activity, or [`SOURCE_INPUT`].
pub type SourceId = u32;
/// A port of a domain, by index into [`Stepping::ports`].
pub type PortId = u16;
/// A frame of reference a real value is expressed in; [`NO_FRAME`] for a scalar.
pub type Frame = u32;

/// The source of an input from outside a domain: before every node at the same microstep.
pub const SOURCE_INPUT: SourceId = 0;
/// A value that is in no frame.
pub const NO_FRAME: Frame = 0;
/// Nanoseconds in a second.
pub const SECOND: Time = 1_000_000_000;

/// When an event happens, and its place among the events of the same time.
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

    /// The stamp of an event that `source` causes at this one after `delay` ns: the next
    /// microstep of the same time when there is no delay, microstep 0 of the later time otherwise.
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

/// A domain's clock: integer ticks at a declared rate (D03.7). A period of 0 is a clock driven
/// by events alone, which has no ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Clock {
    pub period: Time,
}

/// The Dynamics thread's clock: its fixed 1/120 s step.
pub const DYNAMICS: Clock = Clock::fixed(crate::dynamics::TICK_NS);

impl Clock {
    /// A clock driven by events alone.
    pub const EVENTS: Clock = Clock { period: 0 };

    pub const fn fixed(period: Time) -> Clock {
        Clock { period }
    }

    /// The time of tick `tick`: exactly `tick × period`.
    pub const fn time_of(self, tick: u64) -> Time {
        tick.saturating_mul(self.period)
    }

    /// The ticks completed by time `t`; 0 for a clock of events.
    pub fn ticks_at(self, t: Time) -> u64 {
        t.checked_div(self.period).unwrap_or(0)
    }

    /// The first tick time strictly after `t`; `None` for a clock of events.
    pub fn next_after(self, t: Time) -> Option<Time> {
        t.checked_div(self.period)
            .map(|ticks| self.time_of(ticks.saturating_add(1)))
    }
}

/// A quantity's dimension: the exponents of length, mass, time, current, temperature, amount and
/// luminous intensity, in that order.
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

    /// The dimension of a product.
    pub const fn times(self, other: Dim) -> Dim {
        let mut d = [0i8; 7];
        let mut i = 0;
        while i < 7 {
            d[i] = self.0[i].saturating_add(other.0[i]);
            i += 1;
        }
        Dim(d)
    }

    /// The dimension of a quotient.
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

/// The type of a port, a state slot or a node of the typed form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Bool,
    Int,
    Real { dim: Dim, frame: Frame },
}

impl Ty {
    /// A real of dimension `dim`, in no frame.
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

/// A value at a port or in a state slot; a real is in SI base units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Real(f64),
}

impl Value {
    /// The value a slot or port of type `ty` starts with.
    pub const fn zero(ty: Ty) -> Value {
        match ty {
            Ty::Bool => Value::Bool(false),
            Ty::Int => Value::Int(0),
            Ty::Real { .. } => Value::Real(0.0),
        }
    }

    /// Whether the value is of type `ty`'s kind (the dimension is the type's, not the value's).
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

/// Which way a port's value flows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Causality {
    /// Set from outside; its arrival is an event.
    Input,
    /// Set by the domain; read by whatever is connected to it.
    Output,
    /// Fixed for a run.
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

/// A port: its name, its type with its unit, and its causality.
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

/// A domain's state at a time, as [`Stepping::get_state`] gives it and [`Stepping::set_state`]
/// takes it back. Only the domain that made it reads `state`.
pub struct Snapshot {
    pub time: Time,
    /// [`Stepping::state_hash`] when it was taken.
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

/// What a domain refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepError {
    NoSuchPort(PortId),
    /// The port is not an input.
    NotAnInput(PortId),
    WrongType {
        port: PortId,
        expected: Ty,
    },
    /// The snapshot was taken from another kind of domain, or one of another shape.
    ForeignSnapshot,
    /// The domain has failed or its worker has closed.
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

/// What one advance did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Advanced {
    /// The domain's time after it: the time asked for, or earlier when the domain's budget ran
    /// out first (the rest is done at the next advance).
    pub reached: Time,
    /// Events processed or steps taken.
    pub work: u32,
}

/// The one interface every simulation domain implements (M5.R6). A domain is a function of its
/// state and its inputs at its own clock (M5.R7): the same state and the same inputs at the same
/// times give the same [`Stepping::state_hash`].
pub trait Stepping {
    /// The domain's name, for traces and refusals.
    fn name(&self) -> &str;
    fn clock(&self) -> Clock;
    fn ports(&self) -> &[Port];
    /// Pairs (input, output) where an input's arrival changes the output at the same time: what
    /// a master's check for zero-delay loops needs to know of the domain.
    fn feedthrough(&self) -> Vec<(PortId, PortId)>;
    /// The domain's time.
    fn now(&self) -> Time;
    /// When the domain next has work: `None` at rest, when nothing is due and only an input can
    /// wake it (a scene with nothing due makes no wake-ups, M5.R3).
    fn next_due(&self) -> Option<Time>;
    /// An input arrives at the domain's time.
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError>;
    /// An output's current value.
    fn output(&self, port: PortId) -> Option<Value>;
    /// Processes everything due up to and including `t`. A time before [`Stepping::now`] does
    /// nothing.
    fn advance_to(&mut self, t: Time) -> Advanced;
    /// Count of guarded instants in the current state. Checked coordinators
    /// compare before and after each advance, including a retried boundary.
    fn guard_trips(&self) -> u64 {
        0
    }
    /// Causal prefix retained for the most recent guard. Read on failure
    /// before the coordinator restores the previous domain state.
    fn guard_path(&self) -> Vec<Stamp> {
        Vec::new()
    }
    /// Where the last [`Stepping::advance_to`] stopped early at an event of the domain's own,
    /// on its clock: a co-simulated model may end a step at its last successful time instead of
    /// the time asked for (FMI 3 `earlyReturn`). `None` when the last advance reached the time
    /// asked for or did nothing. A checked coordinator rolls the peers that advanced farther back
    /// to this boundary and settles there once; any other path treats it as a failed advance.
    fn early_return(&self) -> Option<Time> {
        None
    }
    /// Why the domain can no longer advance — an external worker that was lost, a step its model
    /// refused — once it cannot. An advance that ends this way did not reach anything: a checked
    /// coordinator reports it as a failure at that point, never as progress.
    fn advance_failure(&self) -> Option<String> {
        None
    }
    /// A domain that can run only against a frozen recording must say so
    /// before a coordinator takes a speculative step on any peer.
    fn rollback_unavailable(&self) -> Option<String> {
        None
    }
    /// The coordinator must checkpoint peers before an advance that may
    /// stop early or lose a worker. The fast path is for closed domains.
    fn requires_checked_advance(&self) -> bool {
        false
    }
    /// Recover the last complete observation after a failed advance. A
    /// lost external runtime can restore its cached view here only if it
    /// continues to report failure and refuses any further progress.
    fn recover_failed_point(&mut self, saved: &Snapshot) -> Result<(), StepError> {
        self.set_state(saved)
    }
    fn get_state(&self) -> Snapshot;
    /// Opt in only for bounded, allocation-free input, advance and rollback
    /// with a stable port layout and feedthrough graph. The supplied snapshot
    /// was allocated by this domain at installation. Returning false keeps
    /// the owner on the checked path. Never change domain state here.
    fn save_into(&self, _slot: &mut Snapshot) -> bool {
        false
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError>;
    /// A hash of the whole state, the same on every run for the same state.
    fn state_hash(&self) -> u64;
}

/// A domain whose state can be written as bytes and read back, on any machine: what the
/// snapshots of a recording need (Workspace D20.1, stage 143). The bytes restore the state that
/// [`Stepping::get_state`] would give, with the same [`Stepping::state_hash`].
pub trait StateBytes: Stepping {
    fn state_bytes(&self) -> Vec<u8>;
    fn set_state_bytes(&mut self, bytes: &[u8]) -> Result<(), StepError>;
}

/// The hash of a domain's state: FNV-1a over little-endian bytes, the same on every machine.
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
