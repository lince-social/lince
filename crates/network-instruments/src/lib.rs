//! Instruments on the native network solver (Workspace stage 117; DEB.4, EWB.T01, EWB.T02), the
//! diagnosis of circuit faults (stage 118; EWB.T03, EB.R11) and repeatable circuit experiments on
//! them (stage 119; EWB.T04, EWB.T05, D15a.2, DEB.8).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`probe`] | Ideal differential and current probes, a voltmeter with declared input resistance, probes placed on named terminals, and the ideal-against-loaded comparison |
//! | [`capture`] | A bounded capture against simulation time: edge or level trigger, samples before and after it, cursors, events, and reduction for display |
//! | [`bench`] | One solver group with its probes and capture, a domain of the event kernel's master |
//! | [`experiment`] | An experiment saved on a circuit revision: overrides, an input timeline, assertions with tolerances, a finite sweep, limits; runs compared, one value adopted as an edit |
//! | [`diagnosis`] | Findings told apart by class: wiring, model, solver, rating and damage, each linked to its terminals, limits and damage state; ratings evaluated over a run or over a record ([`evaluate`]) |
//! | [`watch`] | A circuit's run with its authored ratings (threshold plus dwell in simulated time), damage states, pause, reset, power cycle, restart and checkpoints |
//!
//! There is one clock and one solver. A probe reads the solver's accepted state; a meter's
//! loading is an element of the circuit, added and removed by the solver's explicit topology
//! edit; the capture samples on the group's own time, which the master advances, and a crossing
//! the trigger needs is located by the solver.
//!
//! **Solver data before display reduction.** Triggering ([`Capture::trigger_ns`]), the events of
//! a record ([`Capture::events`]), the cursors ([`Capture::readout`], [`Capture::measure`]) and
//! the rating checks ([`evaluate`]) all read recorded solver samples. Reducing a trace for a
//! display ([`Capture::drawn`]) borrows those samples and chooses which to draw, keeping the
//! peaks of what it compresses: a different display rate leaves every reading and the whole
//! event order unchanged.
//!
//! Two names appear twice, in the two senses the Records use them: [`diagnosis::Bound`] is what
//! a limit allows and [`probe::Bound`] is the net a placed probe's lead is on. Only the first is
//! re-exported here.

pub mod bench;
pub mod capture;
pub mod diagnosis;
pub mod experiment;
pub mod probe;
pub mod spectrum;
pub mod watch;

pub use bench::{Bench, Drive, Fault, Setting};
pub use capture::{
    Capture, CaptureCheckpoint, Drawn, Edge, Event, EventKind, MAX_VALUES, Measurement, Phase,
    Point, Readout, Reduction, Sample, Setup, SetupError, Trigger, circuit_fingerprint,
};
pub use diagnosis::{
    Bound, Circuit, Class, Damage, End, Finding, Kind, Limit, Part, PartModel, Rated, Rating,
    Reason, Severity, Terminal, check, diagnose, evaluate,
};
pub use experiment::{
    Agreement, Clock, Experiment, Interval, Revision, RevisionId, Uncertainty, Verdict, agrees,
};
pub use lince_network_solver as solver;
pub use probe::{
    Loading, Observed, Placed, Placement, Probe, ProbeId, Quantity, Unresolved, VOLT,
    compare_loading, loading_elements, place,
};
pub use watch::{Checkpoint, Policy, Reading, Readings, Watch};
