//! The one time and event kernel (Workspace architecture M5, stage 044a).
//!
//! Functional devices, behavior composition, the digital side of circuits, firmware and every
//! simulation domain share it, and add no clock or evaluator of their own.
//!
//! | Module | Requirement | Contents |
//! | --- | --- | --- |
//! | `lince_wire::stepping` | M5.R1, M5.R6, D03.7 | Integer time, the event order (time, microstep, source id), clocks, units, ports, the [`Stepping`] trait |
//! | [`agenda`] | M5.R1, M5.R3 | Pending events and armed timers in one heap: nothing ticks while nothing is due |
//! | [`form`] | M5.R4, DOA.1 | The one typed form, its one unit and type checker and its one evaluator |
//! | [`author`] | M5.R4 | Two authoring paths onto the form: a bounded expression and a control map |
//! | [`devices`] | D07.6 | Device templates on the form: the Timer and the Counter |
//! | [`activity`] | M5.R2, M5.R5, EVT.T03 | A network of nodes: state arrays, loops refused at connection, Step and Reset, the budget |
//! | [`trace`] | M5.R5 | The causal trace, a ring of fixed size |
//! | [`capture`] | D20.1, D20.3–D20.5 | A selected interval recorded as its command log and periodic snapshots, reopened, inspected and replayed (stage 143) |
//! | [`master`] | M5.R6, M5.R8 | The one master: communication points, wires, Run, Pause, Step, Reset, snapshots; the one clock authority of a coupled run ([`Authority`]) |
//! | [`sensor`] | D07.6 | When a sensor sees: analytic, the Dynamics tick, the coverage rule |
//! | [`units`] | M5.R4 | Unit symbols as dimensions and factors |
//! | [`ports`] | D04.5, M6.R1 | Typed ports (direction, kind, across and through quantities, units, accepted mappings), the connection check and the shared query path (stage 014) |

pub mod activity;
pub mod agenda;
pub mod author;
pub mod capture;
pub mod devices;
pub mod form;
pub mod master;
pub mod ports;
pub mod refusal;
pub mod sensor;
pub mod trace;
pub mod units;

pub use activity::{Activity, Budget, End, Link, NodeId};
pub use author::{ControlMap, control_map, expression};
pub use form::{Checked, Form, Quantity, check};
pub use lince_wire::stepping::{
    Advanced, Causality, Clock, Dim, Port, PortId, SECOND, Snapshot, Stamp, StepError, Stepping,
    Time, Ty, Value,
};
pub use master::{Authority, DomainId, Master, Mode, Wire, drive};
pub use refusal::Refusal;
pub use trace::{Entry, TraceRing, What};
