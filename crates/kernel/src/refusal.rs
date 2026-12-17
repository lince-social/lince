//! Why the kernel refuses a form, an expression, a connection, a node, a queued input or a
//! handover: one set of reasons, said the same way whichever editor the refused thing came from.

use std::fmt;

use lince_wire::stepping::{Causality, Dim, Frame, PortId, SourceId, Time, Ty};

use crate::form::{NodeIx, StateIx, TimerIx};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Two quantities of different dimensions met in one operation (`op`: "+", "<", "=", "→",
    /// "after", "if").
    UnitMismatch {
        op: &'static str,
        left: Dim,
        right: Dim,
    },
    /// Two quantities in different frames met in one operation.
    FrameMismatch {
        op: &'static str,
        left: Frame,
        right: Frame,
    },
    /// Two values of different kinds met in one operation.
    TypeMismatch {
        op: &'static str,
        left: Ty,
        right: Ty,
    },
    /// A value of the wrong kind where `what` was expected.
    Expected {
        what: &'static str,
        found: Ty,
    },
    /// A node of the form reads a node that comes after it.
    ForwardReference {
        node: NodeIx,
    },
    UnknownPort {
        port: PortId,
    },
    UnknownState {
        slot: StateIx,
    },
    UnknownTimer {
        timer: TimerIx,
    },
    /// A constant or a slot's first value is not of its declared type.
    BadConstant {
        name: String,
    },
    /// A port used against its causality: read where only inputs are read, written where only
    /// outputs are written, connected the wrong way.
    Causality {
        port: String,
        expected: Causality,
        found: Causality,
    },
    UnknownName(String),
    /// An expression that does not read: at byte `at`.
    Syntax {
        at: usize,
        what: String,
    },
    /// A source id that is reserved or already taken.
    Source(SourceId),
    /// A connection that would close a loop with no delay, named port by port, the loop's first
    /// port repeated at its end.
    ZeroDelayLoop {
        path: Vec<String>,
    },
    /// An instant the clock has already reached or passed, where only a later one can be acted
    /// on: a known future input queued for the present instant, an advance into the past, a
    /// handover at a settled time.
    Past {
        now: Time,
        asked: Time,
    },
    /// A bounded store that is full, or a budget of nothing: `what` holds at most `limit`.
    Full {
        what: &'static str,
        limit: usize,
    },
    /// The same thing twice where one is allowed; `what` names it.
    Duplicate {
        what: &'static str,
    },
    /// A result offered by an owner that no longer owns the work, or by a retired generation of
    /// the one that does: a late result from the model a switch replaced.
    Retired {
        owner: u32,
        generation: u64,
    },
    /// A communication point that did not settle, so nothing was swapped; `what` says how it
    /// failed, in the words of [`crate::master::SettleError`].
    Unsettled {
        at: Time,
        what: String,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::UnitMismatch { op, left, right } => {
                write!(f, "Mismatched units: {left} {op} {right}")
            }
            Refusal::FrameMismatch { op, left, right } => {
                write!(f, "Mismatched frames: frame {left} {op} frame {right}")
            }
            Refusal::TypeMismatch { op, left, right } => {
                write!(f, "Mismatched values: {left} {op} {right}")
            }
            Refusal::Expected { what, found } => write!(f, "Expected {what}, found {found}"),
            Refusal::ForwardReference { node } => {
                write!(f, "Node {node} reads a node that comes after it")
            }
            Refusal::UnknownPort { port } => write!(f, "There is no port {port}"),
            Refusal::UnknownState { slot } => write!(f, "There is no state slot {slot}"),
            Refusal::UnknownTimer { timer } => write!(f, "There is no timer {timer}"),
            Refusal::BadConstant { name } => {
                write!(f, "{name} does not hold a value of its own type")
            }
            Refusal::Causality {
                port,
                expected,
                found,
            } => write!(f, "{port} is {found}, not {expected}"),
            Refusal::UnknownName(name) => write!(f, "Nothing is called “{name}”"),
            Refusal::Syntax { at, what } => write!(f, "At character {at}: {what}"),
            Refusal::Source(s) => write!(f, "Source {s} is reserved or already taken"),
            Refusal::ZeroDelayLoop { path } => {
                write!(f, "A zero-delay loop: {}", path.join(" → "))
            }
            Refusal::Past { now, asked } => {
                write!(f, "{asked} ns has passed: the clock stands at {now} ns")
            }
            Refusal::Full { what, limit } => write!(f, "At most {limit} {what}"),
            Refusal::Duplicate { what } => write!(f, "There is already {what}"),
            Refusal::Retired { owner, generation } => {
                write!(f, "Owner {owner} generation {generation} is retired")
            }
            Refusal::Unsettled { at, what } => {
                write!(f, "Nothing settled at {at} ns: {what}")
            }
        }
    }
}

impl std::error::Error for Refusal {}
