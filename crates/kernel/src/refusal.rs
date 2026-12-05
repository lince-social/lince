//! Why the kernel refuses a form, an expression, a connection or a node: one set of reasons,
//! said the same way whichever editor the refused thing came from.

use std::fmt;

use lince_wire::stepping::{Causality, Dim, Frame, PortId, SourceId, Ty};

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
        }
    }
}

impl std::error::Error for Refusal {}
