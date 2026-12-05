//! Instruments on the native network solver (Workspace stage 117; DEB.4, EWB.T01, EWB.T02).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`probe`] | Ideal differential and current probes, and a voltmeter with declared input resistance |
//! | [`capture`] | A bounded capture against simulation time: edge or level trigger, samples before and after it, cursors |
//! | [`bench`] | One solver group with its probes and capture, a domain of the event kernel's master |
//!
//! There is one clock and one solver. A probe reads the solver's accepted state; a meter's
//! loading is an element of the circuit, added and removed by the solver's explicit topology
//! edit; the capture samples on the group's own time, which the master advances, and a crossing
//! the trigger needs is located by the solver.

pub mod bench;
pub mod capture;
pub mod probe;

pub use bench::{Bench, Fault};
pub use capture::{Capture, Edge, MAX_VALUES, Phase, Readout, Sample, Setup, SetupError, Trigger};
pub use lince_network_solver as solver;
pub use probe::{Loading, Probe, ProbeId, Quantity, VOLT};
