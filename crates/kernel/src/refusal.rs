use std::fmt;

use lince_wire::stepping::{Causality, Dim, Frame, PortId, SourceId, Time, Ty};

use crate::form::{NodeIx, StateIx, TimerIx};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    UnitMismatch {
        op: &'static str,
        left: Dim,
        right: Dim,
    },
    FrameMismatch {
        op: &'static str,
        left: Frame,
        right: Frame,
    },
    TypeMismatch {
        op: &'static str,
        left: Ty,
        right: Ty,
    },
    Expected {
        what: &'static str,
        found: Ty,
    },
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
    BadConstant {
        name: String,
    },
    Causality {
        port: String,
        expected: Causality,
        found: Causality,
    },
    UnknownName(String),
    Syntax {
        at: usize,
        what: String,
    },
    Source(SourceId),
    ZeroDelayLoop {
        path: Vec<String>,
    },
    Past {
        now: Time,
        asked: Time,
    },
    Full {
        what: &'static str,
        limit: usize,
    },
    Duplicate {
        what: &'static str,
    },
    Retired {
        owner: u32,
        generation: u64,
    },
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
