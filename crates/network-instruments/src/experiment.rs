//! A repeatable circuit experiment (Workspace stage 119; EWB.T04, EWB.T05, D15a.2, DEB.8).
//!
//! An [`Experiment`] is saved on one identified circuit revision ([`RevisionId`]: its number and
//! a fingerprint of its elements) and holds everything a run needs, so that a reopened
//! experiment runs again to the same samples and verdicts:
//!
//! - **Overrides** ([`Override`]): parameter values for the trial only, in SI units, such as a
//!   supply held at 0 V before the stimulus.
//! - **An input timeline** ([`Change`]): parameter changes at integer simulated times. Each is
//!   an accepted solver edit at its time, which carries capacitor voltages and inductor currents
//!   over. A sample due at the change's time reads the state before it: the change takes the
//!   next microstep.
//! - **Observations**: probes of stage 117, recorded every `period_ns` from 0 to `stop_ns` by
//!   the bench's own capture. There is no second sampling path.
//! - **Assertions** ([`Assertion`]) with **tolerances** ([`Tolerances`]): output values,
//!   ranges and crossing times defined independently of any run. Each gives a [`Verdict`]; a
//!   record that ends before an assertion's time gives [`Verdict::Incomplete`], and an
//!   observation the circuit does not have gives [`Verdict::Unsupported`].
//! - **A finite parameter sweep** ([`Sweep`]): one element's parameter over listed values, each
//!   value a candidate run.
//! - **Limits** ([`Limits`], DEB.8): candidates, recorded values and solver steps per run are
//!   bounded. [`Experiment::check`] previews the runs and refuses an experiment past its limits
//!   before anything runs; a run that reaches its step limit stops there ([`Stop::Budget`]).
//!
//! **One clock, one master (D15a.2, M5.R1, M5.R6).** Every candidate is a domain of the event
//! kernel's one master, advanced to the stop time through the stepping interface. Time is an
//! integer count of nanoseconds; nothing depends on wall time, so a run is a function of the
//! experiment and the revision. Each run reports its group's unknowns, retained bytes and solver
//! steps per simulated millisecond ([`Budget`]); the sweep's wall time is measured beside it,
//! outside the [`Results::digest`].
//!
//! **Trial effects stay in the trial.** A run never changes the revision. Runs are compared with
//! [`Results::compare`]; one swept value is adopted explicitly with [`Experiment::adopt`], which
//! returns the next revision of the circuit with that value and nothing else changed (overrides
//! and the timeline belong to the experiment), and the edit that made it.
//!
//! **What is stored with the circuit revision.** The stimuli (the overrides and the timeline),
//! the model choices ([`Experiment::model_choices`]: which model revision each part was run
//! with), the simulation clock ([`Clock`]), the tolerances and the recorded digest all live in
//! the saved document beside [`Experiment::circuit`], the revision they are about.
//!
//! **A reading is an interval and a prediction is an interval** ([`agrees`]). Component spread,
//! measurement uncertainty and numerical error are three separate inputs ([`Uncertainty`]) and
//! are never added into one number; a reading that straddles a boundary leaves the decision open
//! rather than deciding it either way.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::time::Instant;

use lince_kernel::Master;
use lince_network_solver::{Element, ElementId, Error, Group, Model, Node, groups};
use lince_wire::stepping::{
    Advanced, Clock as StepClock, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time,
    Value,
};

use crate::bench::{Bench, Fault};
use crate::capture::{Edge, MAX_VALUES, Phase, Sample, Setup, Trigger};
use crate::diagnosis::PartModel;
use crate::probe::{Loading, Probe, Quantity};

/// The most candidates one sweep may have.
pub const MAX_CANDIDATES: usize = 64;
/// The most changes one input timeline may have.
pub const MAX_CHANGES: usize = 1024;
/// The most assertions one experiment may have.
pub const MAX_ASSERTIONS: usize = 256;

/// The solver authority of an experiment's trial groups.
const AUTHORITY: u64 = 119;
/// The first line of a saved experiment.
const HEADER: &str = "lince experiment 1";

/// One revision of a circuit: its elements, in SI units, and the node voltages are measured
/// against.
#[derive(Clone, Debug, PartialEq)]
pub struct Revision {
    pub name: String,
    pub revision: u64,
    pub reference: Node,
    pub elements: Vec<Element>,
}

/// What identifies a revision: its number and a fingerprint of its reference and elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RevisionId {
    pub revision: u64,
    pub fingerprint: u64,
}

impl Revision {
    pub fn id(&self) -> RevisionId {
        let mut h = StateHasher::new();
        h.u64(self.reference);
        h.u64(self.elements.len() as u64);
        for e in &self.elements {
            h.u64(e.id);
            h.u64(e.a);
            h.u64(e.b);
            let (tag, a, b, c) = model_words(e.model);
            h.u64(tag);
            h.f64(a);
            h.f64(b);
            h.u64(c);
            if let Model::Regulator { law, .. } = e.model {
                for word in law.words() {
                    h.f64(word);
                }
            }
        }
        RevisionId {
            revision: self.revision,
            fingerprint: h.finish(),
        }
    }

    pub fn element(&self, id: ElementId) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }
}

/// A model as words for a fingerprint: a tag, two reals and a flag.
fn model_words(model: Model) -> (u64, f64, f64, u64) {
    match model {
        Model::Resistor { ohms } => (0, ohms, 0., 0),
        Model::Voltage { volts } => (1, volts, 0., 0),
        Model::Current { amps } => (2, amps, 0., 0),
        Model::Capacitor {
            farads,
            initial_volts,
        } => (3, farads, initial_volts, 0),
        Model::Inductor {
            henries,
            initial_amps,
        } => (4, henries, initial_amps, 0),
        Model::Diode {
            saturation_amps,
            thermal_volts,
        } => (5, saturation_amps, thermal_volts, 0),
        Model::Switch {
            closed,
            on_ohms,
            off_ohms,
        } => (6, on_ohms, off_ohms, u64::from(closed)),
        Model::Heat { source } => (7, 0., 0., source),
        Model::Controlled { source, gain } => (8, gain, 0., source),
        Model::Regulator { input, .. } => (9, 0., 0., input),
    }
}

/// A parameter of an element's model, with its SI unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parameter {
    /// A resistor's resistance.
    Ohms,
    /// A capacitor's capacitance.
    Farads,
    /// An inductor's inductance.
    Henries,
    /// A voltage source's voltage.
    Volts,
    /// A current source's current.
    Amps,
    /// A capacitor's voltage at the start of a run: an initial condition.
    InitialVolts,
    /// An inductor's current at the start of a run: an initial condition.
    InitialAmps,
}

impl Parameter {
    pub const ALL: [Parameter; 7] = [
        Parameter::Ohms,
        Parameter::Farads,
        Parameter::Henries,
        Parameter::Volts,
        Parameter::Amps,
        Parameter::InitialVolts,
        Parameter::InitialAmps,
    ];

    /// Its word in a saved experiment.
    pub fn word(self) -> &'static str {
        match self {
            Parameter::Ohms => "ohms",
            Parameter::Farads => "farads",
            Parameter::Henries => "henries",
            Parameter::Volts => "volts",
            Parameter::Amps => "amps",
            Parameter::InitialVolts => "initial-volts",
            Parameter::InitialAmps => "initial-amps",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Parameter::Ohms => "Ω",
            Parameter::Farads => "F",
            Parameter::Henries => "H",
            Parameter::Volts | Parameter::InitialVolts => "V",
            Parameter::Amps | Parameter::InitialAmps => "A",
        }
    }

    fn of_word(word: &str) -> Option<Parameter> {
        Parameter::ALL.into_iter().find(|p| p.word() == word)
    }

    /// Whether it is an initial condition, which only the start of a run can set.
    pub fn initial(self) -> bool {
        matches!(self, Parameter::InitialVolts | Parameter::InitialAmps)
    }

    /// Whether `value` is in the parameter's domain: finite, and positive for a resistance, a
    /// capacitance or an inductance.
    pub fn admissible(self, value: f64) -> bool {
        match self {
            Parameter::Ohms | Parameter::Farads | Parameter::Henries => {
                value.is_finite() && value > 0.
            }
            _ => value.is_finite(),
        }
    }

    /// Its value in `model`; `None` when the model has no such parameter.
    pub fn get(self, model: Model) -> Option<f64> {
        Some(match (self, model) {
            (Parameter::Ohms, Model::Resistor { ohms }) => ohms,
            (Parameter::Farads, Model::Capacitor { farads, .. }) => farads,
            (Parameter::InitialVolts, Model::Capacitor { initial_volts, .. }) => initial_volts,
            (Parameter::Henries, Model::Inductor { henries, .. }) => henries,
            (Parameter::InitialAmps, Model::Inductor { initial_amps, .. }) => initial_amps,
            (Parameter::Volts, Model::Voltage { volts }) => volts,
            (Parameter::Amps, Model::Current { amps }) => amps,
            _ => return None,
        })
    }

    /// `model` with this parameter set to `value`; `None` when the model has no such parameter.
    pub fn set(self, model: Model, value: f64) -> Option<Model> {
        Some(match (self, model) {
            (Parameter::Ohms, Model::Resistor { .. }) => Model::Resistor { ohms: value },
            (Parameter::Farads, Model::Capacitor { initial_volts, .. }) => Model::Capacitor {
                farads: value,
                initial_volts,
            },
            (Parameter::InitialVolts, Model::Capacitor { farads, .. }) => Model::Capacitor {
                farads,
                initial_volts: value,
            },
            (Parameter::Henries, Model::Inductor { initial_amps, .. }) => Model::Inductor {
                henries: value,
                initial_amps,
            },
            (Parameter::InitialAmps, Model::Inductor { henries, .. }) => Model::Inductor {
                henries,
                initial_amps: value,
            },
            (Parameter::Volts, Model::Voltage { .. }) => Model::Voltage { volts: value },
            (Parameter::Amps, Model::Current { .. }) => Model::Current { amps: value },
            _ => return None,
        })
    }
}

/// A parameter value for the trial only: the revision keeps its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Override {
    pub element: ElementId,
    pub parameter: Parameter,
    pub value: f64,
}

/// A change of the input timeline: at `time_ns` of simulated time the parameter takes `value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub time_ns: Time,
    pub element: ElementId,
    pub parameter: Parameter,
    pub value: f64,
}

/// A finite sweep: one element's parameter over listed values, each a candidate run.
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    pub element: ElementId,
    pub parameter: Parameter,
    pub values: Vec<f64>,
}

/// An expectation on an observation, defined independently of any run. `probe` is the index of
/// the observation in [`Experiment::probes`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Assertion {
    /// The observation at `time_ns`, a time on the sample grid, is `expected` within the value
    /// tolerance.
    At {
        probe: usize,
        time_ns: Time,
        expected: f64,
    },
    /// Every sample of the observation from `from_ns` to `to_ns` lies between `min` and `max`.
    Within {
        probe: usize,
        from_ns: Time,
        to_ns: Time,
        min: f64,
        max: f64,
    },
    /// The observation first goes through `level` in the edge's direction at `expected_ns`,
    /// within the time tolerance. The crossing is the first sample at or past the level, so the
    /// time tolerance may not be finer than the sample period.
    Crosses {
        probe: usize,
        edge: Edge,
        level: f64,
        expected_ns: Time,
    },
}

impl Assertion {
    /// The observation it is about.
    pub fn probe(&self) -> usize {
        match *self {
            Assertion::At { probe, .. }
            | Assertion::Within { probe, .. }
            | Assertion::Crosses { probe, .. } => probe,
        }
    }
}

/// How close is close enough.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerances {
    /// In the observation's unit.
    pub absolute: f64,
    /// A fraction of the expected value's magnitude, added to `absolute`.
    pub relative: f64,
    /// For a crossing's time.
    pub time_ns: Time,
}

impl Tolerances {
    /// The difference allowed from `expected`.
    pub fn allowed(&self, expected: f64) -> f64 {
        self.absolute + self.relative * expected.abs()
    }
}

impl Default for Tolerances {
    fn default() -> Tolerances {
        Tolerances {
            absolute: 1e-3,
            relative: 0.,
            time_ns: 10_000,
        }
    }
}

/// The bounds of an experiment (DEB.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Candidates of the sweep; at most [`MAX_CANDIDATES`].
    pub candidates: usize,
    /// Recorded values over every candidate (samples × probes × candidates); at most
    /// [`MAX_VALUES`].
    pub values: usize,
    /// Solver steps of one candidate's run.
    pub steps: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            candidates: 16,
            values: MAX_VALUES,
            steps: 200_000,
        }
    }
}

/// What an experiment refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The circuit is not the revision the experiment was saved on.
    Stale {
        saved: RevisionId,
        given: RevisionId,
    },
    /// Something the experiment needs is missing or out of its domain.
    Invalid(&'static str),
    /// The circuit has no element of that id.
    UnknownElement(ElementId),
    /// The element's model has no such parameter.
    NoSuchParameter(ElementId, Parameter),
    /// An initial condition in the input timeline, which changes a run in progress.
    InitialInTimeline,
    /// More candidates than the limits allow.
    TooManyCandidates { asked: usize, limit: usize },
    /// More recorded values than the limits allow.
    TooManyValues { asked: usize, limit: usize },
    /// The assertion of this index asks for a time off the sample grid.
    OffGrid(usize),
    /// A crossing's time tolerance is finer than the sample period, which cannot decide it.
    BelowResolution { tolerance_ns: Time, period_ns: Time },
    /// The solver refused the trial circuit.
    Circuit(Error),
    /// The trial circuit is not one connected group: it has this many.
    NotOneGroup(usize),
    /// The results are of another experiment or another revision.
    StaleResults,
    /// The experiment has no sweep, so there is no value to adopt.
    NoSweep,
    /// The results have no run of this index.
    NoSuchRun(usize),
    /// The run of this index did not pass every assertion.
    NotPassed(usize),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Stale { saved, given } => write!(
                f,
                "the experiment was saved on revision {}, not on revision {}",
                saved.revision, given.revision
            ),
            Refusal::Invalid(why) => f.write_str(why),
            Refusal::UnknownElement(id) => write!(f, "the circuit has no element {id}"),
            Refusal::NoSuchParameter(id, p) => {
                write!(f, "element {id} has no parameter in {}", p.unit())
            }
            Refusal::InitialInTimeline => {
                f.write_str("an initial condition can only be set at the start of a run")
            }
            Refusal::TooManyCandidates { asked, limit } => {
                write!(f, "{asked} candidates, more than the limit of {limit}")
            }
            Refusal::TooManyValues { asked, limit } => {
                write!(f, "{asked} recorded values, more than the limit of {limit}")
            }
            Refusal::OffGrid(i) => write!(f, "assertion {i} asks for a time between samples"),
            Refusal::BelowResolution {
                tolerance_ns,
                period_ns,
            } => write!(
                f,
                "a crossing tolerance of {tolerance_ns} ns is finer than the {period_ns} ns sample period"
            ),
            Refusal::Circuit(e) => write!(f, "the solver refused the trial circuit: {e:?}"),
            Refusal::NotOneGroup(n) => write!(f, "the trial circuit is {n} groups, not one"),
            Refusal::StaleResults => {
                f.write_str("the results are of another experiment or another revision")
            }
            Refusal::NoSweep => f.write_str("the experiment sweeps nothing"),
            Refusal::NoSuchRun(i) => write!(f, "there is no run {i}"),
            Refusal::NotPassed(_) => f.write_str("it did not pass every assertion"),
        }
    }
}

/// The preview of an experiment's runs, before anything runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Each candidate's swept value; `None` for the one run of an experiment without a sweep.
    pub candidates: Vec<Option<f64>>,
    /// Samples each run records.
    pub samples: usize,
    /// Recorded values over every candidate.
    pub values: usize,
    /// The largest trial group's unknowns.
    pub unknowns: usize,
    /// Retained bytes of every trial group and its record.
    pub bytes: usize,
    /// Solver steps each run may take.
    pub steps: u64,
}

/// Why a run stopped before its stop time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It reached its step limit.
    Budget,
    /// The solver or the bench refused to go on.
    Refused(Fault),
    /// The caller cancelled the run at this simulated time; what was recorded before it stays.
    Cancelled { at_ns: Time },
}

/// An assertion's outcome on one run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// Met; with the value (or, for a crossing, the time in ns) observed.
    Pass(f64),
    /// Not met; with the value (or crossing time) observed.
    Fail(f64),
    /// A crossing that did not happen by its expected time plus the tolerance.
    Missing,
    /// The record ended before the assertion's time.
    Incomplete,
    /// The circuit has no such observation.
    Unsupported,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Pass(_) => "pass",
            Verdict::Fail(_) => "fail",
            Verdict::Missing => "missing",
            Verdict::Incomplete => "incomplete",
            Verdict::Unsupported => "unsupported",
        }
    }

    pub fn passed(self) -> bool {
        matches!(self, Verdict::Pass(_))
    }

    /// A definite failure: the observation is there and does not meet the assertion.
    pub fn failed(self) -> bool {
        matches!(self, Verdict::Fail(_) | Verdict::Missing)
    }

    /// Why a pass is withheld, when it is; `None` for a pass.
    ///
    /// The four reasons never collapse into one another. Two of them are decided against the
    /// assertion ([`Verdict::Fail`], [`Verdict::Missing`]) and two leave it undecided
    /// ([`Verdict::Incomplete`], [`Verdict::Unsupported`]): a record that stopped too early and a
    /// circuit that cannot answer the question are not failures, and an unsupported model is not
    /// a failing model.
    pub fn withheld(self) -> Option<&'static str> {
        match self {
            Verdict::Pass(_) => None,
            Verdict::Fail(_) => Some("the observation is there and does not meet the assertion"),
            Verdict::Missing => Some("the crossing did not happen by its expected time"),
            Verdict::Incomplete => Some("the record ended before the assertion's time"),
            Verdict::Unsupported => Some("the circuit cannot answer this observation"),
        }
    }

    /// The verdict a part's authored model forces before any run.
    ///
    /// A model the native solver has no equations for cannot answer an assertion at all, so the
    /// decision is withheld as [`Verdict::Unsupported`]. It is never turned into a
    /// [`Verdict::Fail`]: an unavailable model is not zero resistance, not zero load and not a
    /// failed check.
    pub fn of_model(model: &PartModel) -> Option<Verdict> {
        match model {
            PartModel::Native(_) => None,
            PartModel::Other { .. } => Some(Verdict::Unsupported),
        }
    }
}

/// The simulation clock an experiment is timed on: where its zero sits on the project's shared
/// clock, and the tick its times are counted in.
///
/// Every time in an experiment is an integer count of nanoseconds from the run's own zero;
/// `origin_ns` says which instant of the project's shared simulation clock that zero was, so a
/// reopened experiment names the same instant. `resolution_ns` is the tick the sample grid and
/// the input timeline must land on, 1 ns being the kernel's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub origin_ns: Time,
    pub resolution_ns: Time,
}

impl Default for Clock {
    /// The kernel's clock from its zero: one nanosecond, origin 0.
    fn default() -> Clock {
        Clock {
            origin_ns: 0,
            resolution_ns: 1,
        }
    }
}

impl Clock {
    /// Whether `time_ns` lands on one of this clock's ticks.
    pub fn on_tick(&self, time_ns: Time) -> bool {
        self.resolution_ns != 0 && time_ns.is_multiple_of(self.resolution_ns)
    }

    /// The instant `time_ns` of a run on the shared clock.
    pub fn shared_ns(&self, time_ns: Time) -> Time {
        self.origin_ns.saturating_add(time_ns)
    }
}

/// A closed interval of one quantity, in its own unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub low: f64,
    pub high: f64,
}

impl Interval {
    /// The interval `centre ± half`.
    pub fn around(centre: f64, half: f64) -> Interval {
        Interval {
            low: centre - half.abs(),
            high: centre + half.abs(),
        }
    }

    pub fn width(&self) -> f64 {
        self.high - self.low
    }

    /// Whether every point of `other` is in this interval.
    pub fn holds(&self, other: Interval) -> bool {
        self.low <= other.low && other.high <= self.high
    }

    /// Whether the two share at least one point.
    pub fn meets(&self, other: Interval) -> bool {
        self.low <= other.high && other.low <= self.high
    }
}

/// How a reading stands against a prediction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreement {
    /// The whole reading, uncertainty included, lies inside the prediction.
    Inside,
    /// The reading and the prediction share no value at all.
    Outside,
    /// They overlap without the reading lying inside: the decision is open.
    Straddles,
}

impl Agreement {
    pub fn word(self) -> &'static str {
        match self {
            Agreement::Inside => "inside",
            Agreement::Outside => "outside",
            Agreement::Straddles => "straddles",
        }
    }

    /// Whether this agreement decides anything. A reading that straddles the boundary decides
    /// nothing: it is neither a pass nor a fail, and it asks for a better measurement.
    pub fn decided(self) -> bool {
        self != Agreement::Straddles
    }
}

/// A reading with its stated uncertainty, compared against a predicted interval. A reading that
/// straddles the boundary leaves the decision open; it is neither a pass nor a fail.
pub fn agrees(prediction: Interval, reading: f64, uncertainty: f64) -> Agreement {
    let measured = Interval::around(reading, uncertainty);
    if prediction.holds(measured) {
        Agreement::Inside
    } else if prediction.meets(measured) {
        Agreement::Straddles
    } else {
        Agreement::Outside
    }
}

/// The three uncertainties of a comparison, kept apart.
///
/// They answer three different questions and are never added into one number: the spread is what
/// the parts' own limits allow, the measurement uncertainty is what the instrument states, and
/// the numerical error is the solver's tolerance, which belongs to the analytic comparison alone
/// ([`Uncertainty::analytic`]) and not to the reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uncertainty {
    /// What the component tolerances allow, as worst-case bounds on the predicted quantity.
    pub spread: Interval,
    /// What the instrument states about one reading, in the reading's unit.
    pub measurement: f64,
    /// The solver's tolerance on the computed value, in the same unit.
    pub numerical: f64,
}

impl Uncertainty {
    /// How a measured reading stands against the component spread, with the instrument's
    /// uncertainty and nothing else.
    pub fn agreement(&self, reading: f64) -> Agreement {
        agrees(self.spread, reading, self.measurement)
    }

    /// Whether a solver's value matches the analytic one, within the numerical tolerance alone.
    pub fn analytic(&self, computed: f64, expected: f64) -> bool {
        (computed - expected).abs() <= self.numerical
    }
}

/// What one run cost (DEB.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// The trial group's unknowns.
    pub unknowns: usize,
    /// The group's retained bytes and the record's.
    pub bytes: usize,
    /// Solver steps taken.
    pub steps: u64,
    /// Simulated time reached.
    pub simulated_ns: Time,
}

impl Budget {
    pub fn steps_per_simulated_ms(&self) -> f64 {
        if self.simulated_ns == 0 {
            return 0.;
        }
        self.steps as f64 / (self.simulated_ns as f64 / 1e6)
    }
}

/// One candidate's run.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The swept value; `None` without a sweep.
    pub candidate: Option<f64>,
    /// For each probe of the experiment, its place in a sample's values; `None` when the circuit
    /// does not have it.
    pub slots: Vec<Option<usize>>,
    pub samples: Vec<Sample>,
    /// One per assertion, in order.
    pub verdicts: Vec<Verdict>,
    /// Why it stopped early; `None` when it reached the stop time.
    pub stop: Option<Stop>,
    pub budget: Budget,
}

impl Run {
    /// Whether it reached the stop time and met every assertion.
    pub fn passed(&self) -> bool {
        self.stop.is_none() && self.verdicts.iter().all(|v| v.passed())
    }

    /// Assertions passed and failed.
    pub fn counts(&self) -> (usize, usize) {
        let passed = self.verdicts.iter().filter(|v| v.passed()).count();
        let failed = self.verdicts.iter().filter(|v| v.failed()).count();
        (passed, failed)
    }

    /// A probe's reading at a sample time.
    pub fn value(&self, probe: usize, time_ns: Time) -> Option<f64> {
        let slot = self.slots.get(probe).copied().flatten()?;
        let i = self
            .samples
            .binary_search_by_key(&time_ns, |s| s.time_ns)
            .ok()?;
        self.samples[i].values.get(slot).copied()
    }

    /// The time of the last sample.
    pub fn end_ns(&self) -> Option<Time> {
        self.samples.last().map(|s| s.time_ns)
    }
}

/// Two runs side by side.
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    /// For each probe, the largest difference (second run minus first) in magnitude over their
    /// common sample times, and that time; `None` when a run lacks the probe.
    pub largest: Vec<Option<(Time, f64)>>,
    /// The assertions whose verdicts differ in kind.
    pub changed: Vec<usize>,
}

/// Every run of an experiment.
#[derive(Clone, Debug, PartialEq)]
pub struct Results {
    /// The fingerprint of the experiment that ran.
    pub experiment: u64,
    /// The revision it ran on.
    pub circuit: RevisionId,
    pub runs: Vec<Run>,
    /// The stop time.
    pub simulated_ns: Time,
    /// Wall time of the whole sweep: measured, not part of the digest.
    pub wall_ns: u64,
}

impl Results {
    /// A hash of everything the runs determine: samples, verdicts, stops and steps.
    pub fn digest(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.experiment);
        h.u64(self.circuit.revision);
        h.u64(self.circuit.fingerprint);
        h.u64(self.simulated_ns);
        for run in &self.runs {
            h.u64(run.candidate.map_or(u64::MAX, f64::to_bits));
            h.u64(run.samples.len() as u64);
            for s in &run.samples {
                h.u64(s.time_ns);
                for &v in &s.values {
                    h.f64(v);
                }
            }
            for v in &run.verdicts {
                let (tag, x) = match *v {
                    Verdict::Pass(x) => (0, x),
                    Verdict::Fail(x) => (1, x),
                    Verdict::Missing => (2, 0.),
                    Verdict::Incomplete => (3, 0.),
                    Verdict::Unsupported => (4, 0.),
                };
                h.u64(tag);
                h.f64(x);
            }
            match run.stop {
                None => h.u64(0),
                Some(Stop::Budget) => h.u64(1),
                Some(Stop::Refused(_)) => h.u64(2),
                Some(Stop::Cancelled { at_ns }) => {
                    h.u64(3);
                    h.u64(at_ns);
                }
            }
            h.u64(run.budget.steps);
        }
        h.finish()
    }

    /// Whether these results are the ones the experiment recorded.
    pub fn reproduces(&self, experiment: &Experiment) -> bool {
        experiment.recorded == Some(self.digest())
    }

    /// Run `b` against run `a`.
    pub fn compare(&self, a: usize, b: usize) -> Option<Difference> {
        let (ra, rb) = (self.runs.get(a)?, self.runs.get(b)?);
        let probes = ra.slots.len().max(rb.slots.len());
        let largest = (0..probes)
            .map(|p| {
                let sa = ra.slots.get(p).copied().flatten()?;
                let sb = rb.slots.get(p).copied().flatten()?;
                let mut best: Option<(Time, f64)> = None;
                for (x, y) in ra.samples.iter().zip(&rb.samples) {
                    if x.time_ns != y.time_ns {
                        continue;
                    }
                    let (Some(&va), Some(&vb)) = (x.values.get(sa), y.values.get(sb)) else {
                        continue;
                    };
                    let d = vb - va;
                    if best.is_none_or(|(_, m)| d.abs() > m.abs()) {
                        best = Some((x.time_ns, d));
                    }
                }
                best
            })
            .collect();
        let changed = ra
            .verdicts
            .iter()
            .zip(&rb.verdicts)
            .enumerate()
            .filter(|(_, (x, y))| x.word() != y.word())
            .map(|(i, _)| i)
            .collect();
        Some(Difference { largest, changed })
    }

    /// Simulated-time cost: wall time of the sweep per simulated millisecond per run.
    pub fn wall_ns_per_simulated_ms(&self) -> f64 {
        let runs = self.runs.len().max(1) as f64;
        let ms = (self.simulated_ns as f64 / 1e6).max(f64::MIN_POSITIVE);
        self.wall_ns as f64 / ms / runs
    }
}

/// The edit an adoption made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adopted {
    /// The revision it was made on.
    pub base: RevisionId,
    pub element: ElementId,
    pub parameter: Parameter,
    pub from: f64,
    pub to: f64,
}

/// An adopted value: the edit and the circuit's next revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Adoption {
    pub edit: Adopted,
    pub circuit: Revision,
}

impl Adoption {
    /// Undoes the adoption as another edit: the old value back, one revision later.
    pub fn undo(&self) -> Result<Revision, Refusal> {
        let mut elements = self.circuit.elements.clone();
        set(
            &mut elements,
            self.edit.element,
            self.edit.parameter,
            self.edit.from,
        )?;
        Ok(Revision {
            name: self.circuit.name.clone(),
            revision: next_revision(self.circuit.revision)?,
            reference: self.circuit.reference,
            elements,
        })
    }
}

fn next_revision(revision: u64) -> Result<u64, Refusal> {
    revision
        .checked_add(1)
        .ok_or(Refusal::Invalid("the circuit's revision cannot go higher"))
}

/// Sets a parameter of an element of `parts`; the element's new model.
fn set(
    parts: &mut [Element],
    id: ElementId,
    parameter: Parameter,
    value: f64,
) -> Result<Model, Refusal> {
    let e = parts
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or(Refusal::UnknownElement(id))?;
    let model = parameter
        .set(e.model, value)
        .ok_or(Refusal::NoSuchParameter(id, parameter))?;
    if !parameter.admissible(value) {
        return Err(Refusal::Invalid(
            "a parameter value is outside its model's domain",
        ));
    }
    e.model = model;
    Ok(model)
}

/// A saved experiment that cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenError {
    /// From 1.
    pub line: usize,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {} of the experiment cannot be read as an experiment's line",
            self.line
        )
    }
}

/// A repeatable experiment on one circuit revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Experiment {
    pub name: String,
    /// The revision it was saved on.
    pub circuit: RevisionId,
    /// Simulated time between samples.
    pub period_ns: Time,
    /// Simulated time the runs cover, from 0.
    pub stop_ns: Time,
    /// The observations, recorded in this order.
    pub probes: Vec<Probe>,
    pub overrides: Vec<Override>,
    pub timeline: Vec<Change>,
    pub sweep: Option<Sweep>,
    pub assertions: Vec<Assertion>,
    pub tolerances: Tolerances,
    pub limits: Limits,
    /// Which model the run used for each part, by the caller's own names: the part as the
    /// project names it against the model revision it was run with. The experiment carries them
    /// so a reopened result says what it was a result of; nothing here chooses a model.
    pub model_choices: BTreeMap<String, String>,
    /// The simulation clock its times are counted on.
    pub clock: Clock,
    /// The digest of results it recorded ([`Experiment::record`]).
    pub recorded: Option<u64>,
}

/// The solve group and ordered edits for one value in an experiment. A scope can
/// replay this circuit at its own sampling period without reinterpreting stimuli.
pub struct CandidateCircuit {
    pub group: Group,
    pub timeline: Vec<(Time, ElementId, Model)>,
}

impl Experiment {
    /// An experiment on `circuit` with nothing observed, asserted or swept yet.
    pub fn new(name: &str, circuit: &Revision, period_ns: Time, stop_ns: Time) -> Experiment {
        Experiment {
            name: name.to_string(),
            circuit: circuit.id(),
            period_ns,
            stop_ns,
            probes: Vec::new(),
            overrides: Vec::new(),
            timeline: Vec::new(),
            sweep: None,
            assertions: Vec::new(),
            tolerances: Tolerances::default(),
            limits: Limits::default(),
            model_choices: BTreeMap::new(),
            clock: Clock::default(),
            recorded: None,
        }
    }

    /// The same experiment saved on another revision, with nothing recorded.
    pub fn on(&self, circuit: &Revision) -> Experiment {
        Experiment {
            circuit: circuit.id(),
            recorded: None,
            ..self.clone()
        }
    }

    /// A hash of everything that determines its runs (its saved form without the record).
    pub fn fingerprint(&self) -> u64 {
        let mut h = StateHasher::new();
        h.bytes(self.body().as_bytes());
        h.finish()
    }

    /// Keeps the digest of `results` with the experiment, to check a later run against.
    pub fn record(&mut self, results: &Results) {
        self.recorded = Some(results.digest());
    }

    fn candidates(&self) -> Vec<Option<f64>> {
        match &self.sweep {
            Some(s) => s.values.iter().map(|&v| Some(v)).collect(),
            None => vec![None],
        }
    }

    /// A candidate's circuit: the revision's elements with the overrides, then the swept value.
    fn trial_circuit(
        &self,
        circuit: &Revision,
        candidate: Option<f64>,
    ) -> Result<Vec<Element>, Refusal> {
        let mut parts = circuit.elements.clone();
        let swept = self
            .sweep
            .as_ref()
            .zip(candidate)
            .map(|(s, v)| (s.element, s.parameter, v));
        let sets = self
            .overrides
            .iter()
            .map(|o| (o.element, o.parameter, o.value))
            .chain(swept);
        for (id, parameter, value) in sets {
            set(&mut parts, id, parameter, value)?;
        }
        Ok(parts)
    }

    /// The input timeline on a candidate's circuit, in time order (changes at one time keep
    /// their order), as the model each change gives its element.
    fn resolve(&self, parts: &[Element]) -> Result<Vec<(Time, ElementId, Model)>, Refusal> {
        let mut changes: Vec<&Change> = self.timeline.iter().collect();
        changes.sort_by_key(|c| c.time_ns);
        let mut current = parts.to_vec();
        let mut out = Vec::with_capacity(changes.len());
        for c in changes {
            if c.parameter.initial() {
                return Err(Refusal::InitialInTimeline);
            }
            let model = set(&mut current, c.element, c.parameter, c.value)?;
            out.push((c.time_ns, c.element, model));
        }
        Ok(out)
    }

    fn prepare_candidate(
        &self,
        circuit: &Revision,
        candidate: Option<f64>,
    ) -> Result<CandidateCircuit, Refusal> {
        let parts = self.trial_circuit(circuit, candidate)?;
        let timeline = self.resolve(&parts)?;
        let mut found = groups(AUTHORITY, circuit.revision, &parts, &[circuit.reference])
            .map_err(Refusal::Circuit)?;
        if found.len() != 1 {
            return Err(Refusal::NotOneGroup(found.len()));
        }
        let group = found.remove(0);
        Ok(CandidateCircuit { group, timeline })
    }

    /// Rebuild the circuit of a specific result for additional observations, including a
    /// candidate whose assertion failed. A replay never adopts the value into the design.
    pub fn replay_candidate(
        &self,
        circuit: &Revision,
        results: &Results,
        index: usize,
    ) -> Result<CandidateCircuit, Refusal> {
        let given = circuit.id();
        if given != self.circuit {
            return Err(Refusal::Stale {
                saved: self.circuit,
                given,
            });
        }
        if results.circuit != given || results.experiment != self.fingerprint() {
            return Err(Refusal::StaleResults);
        }
        let run = results.runs.get(index).ok_or(Refusal::NoSuchRun(index))?;
        let value = match &self.sweep {
            Some(s) => Some(*s.values.get(index).ok_or(Refusal::NoSuchRun(index))?),
            None if index == 0 => None,
            None => return Err(Refusal::NoSuchRun(index)),
        };
        if run.candidate != value {
            return Err(Refusal::StaleResults);
        }
        self.prepare_candidate(circuit, value)
    }

    /// The preview: what would run and what it would hold, or why it cannot run.
    pub fn check(&self, circuit: &Revision) -> Result<Plan, Refusal> {
        self.prepare(circuit).map(|(plan, _)| plan)
    }

    fn prepare(&self, circuit: &Revision) -> Result<(Plan, Vec<Trial>), Refusal> {
        let given = circuit.id();
        if given != self.circuit {
            return Err(Refusal::Stale {
                saved: self.circuit,
                given,
            });
        }
        if self.period_ns == 0 || self.stop_ns == 0 {
            return Err(Refusal::Invalid(
                "an experiment needs a sample period and a stop time",
            ));
        }
        if self.clock.resolution_ns == 0 {
            return Err(Refusal::Invalid(
                "the simulation clock needs a tick to count in",
            ));
        }
        let off_tick = !self.clock.on_tick(self.period_ns)
            || !self.clock.on_tick(self.stop_ns)
            || self.timeline.iter().any(|c| !self.clock.on_tick(c.time_ns));
        if off_tick {
            return Err(Refusal::Invalid(
                "a sample time or a change falls between the simulation clock's ticks",
            ));
        }
        if self.probes.is_empty() {
            return Err(Refusal::Invalid(
                "an experiment observes at least one probe",
            ));
        }
        if self.timeline.len() > MAX_CHANGES || self.assertions.len() > MAX_ASSERTIONS {
            return Err(Refusal::Invalid("too many timeline changes or assertions"));
        }
        if self.sweep.as_ref().is_some_and(|s| s.values.is_empty()) {
            return Err(Refusal::Invalid("a sweep needs at least one value"));
        }
        let t = self.tolerances;
        let non_negative = |v: f64| v.is_finite() && v >= 0.;
        if !non_negative(t.absolute) || !non_negative(t.relative) {
            return Err(Refusal::Invalid(
                "a tolerance is a finite number, not negative",
            ));
        }
        let candidates = self.candidates();
        let limit = self.limits.candidates.min(MAX_CANDIDATES);
        if candidates.len() > limit {
            return Err(Refusal::TooManyCandidates {
                asked: candidates.len(),
                limit,
            });
        }
        let post = usize::try_from(self.stop_ns / self.period_ns).ok();
        let samples = post.and_then(|p| p.checked_add(1));
        let values = samples
            .and_then(|s| s.checked_mul(self.probes.len()))
            .and_then(|v| v.checked_mul(candidates.len()));
        let value_limit = self.limits.values.min(MAX_VALUES);
        let (Some(post), Some(samples), Some(values)) = (post, samples, values) else {
            return Err(Refusal::TooManyValues {
                asked: usize::MAX,
                limit: value_limit,
            });
        };
        if values > value_limit {
            return Err(Refusal::TooManyValues {
                asked: values,
                limit: value_limit,
            });
        }
        for (i, a) in self.assertions.iter().enumerate() {
            match *a {
                Assertion::At {
                    time_ns, expected, ..
                } => {
                    if !time_ns.is_multiple_of(self.period_ns) {
                        return Err(Refusal::OffGrid(i));
                    }
                    if !expected.is_finite() {
                        return Err(Refusal::Invalid("an expected value is a finite number"));
                    }
                }
                Assertion::Within {
                    from_ns,
                    to_ns,
                    min,
                    max,
                    ..
                } => {
                    if from_ns > to_ns || min.is_nan() || max.is_nan() || min > max {
                        return Err(Refusal::Invalid(
                            "a range assertion needs its start before its end and its minimum under its maximum",
                        ));
                    }
                }
                Assertion::Crosses { level, .. } => {
                    if t.time_ns < self.period_ns {
                        return Err(Refusal::BelowResolution {
                            tolerance_ns: t.time_ns,
                            period_ns: self.period_ns,
                        });
                    }
                    if !level.is_finite() {
                        return Err(Refusal::Invalid("a crossing level is a finite number"));
                    }
                }
            }
        }
        let mut plan = Plan {
            candidates: candidates.clone(),
            samples,
            values,
            unknowns: 0,
            bytes: values.saturating_mul(size_of::<f64>()),
            steps: self.limits.steps,
        };
        let mut trials = Vec::with_capacity(candidates.len());
        for &candidate in &candidates {
            let CandidateCircuit { group, timeline } =
                self.prepare_candidate(circuit, candidate)?;
            plan.unknowns = plan.unknowns.max(group.unknowns());
            plan.bytes = plan.bytes.saturating_add(group.retained_bytes());
            let name = match candidate {
                Some(v) => format!("{} · {v:?}", self.name),
                None => self.name.clone(),
            };
            let mut trial = Trial::new(name, group, timeline, self.limits.steps);
            trial.observe(&self.probes, self.period_ns, post);
            trials.push(trial);
        }
        Ok((plan, trials))
    }

    /// Runs every candidate through the event kernel's one master to the stop time.
    pub fn run(&self, circuit: &Revision) -> Result<Results, Refusal> {
        self.run_cancellable(circuit, &|_| false)
    }

    /// As [`Experiment::run`], asking `cancel` before each sample period of simulated time. On
    /// cancellation every run stops there with [`Stop::Cancelled`]: its samples so far are kept,
    /// an assertion past them is [`Verdict::Incomplete`], and a cancelled run is never passed, so
    /// it can never be adopted. The circuit revision is never touched either way.
    pub fn run_cancellable(
        &self,
        circuit: &Revision,
        cancel: &dyn Fn(Time) -> bool,
    ) -> Result<Results, Refusal> {
        let (plan, trials) = self.prepare(circuit)?;
        let names: Vec<String> = trials.iter().map(|t| t.name.clone()).collect();
        let slots: Vec<Vec<Option<usize>>> = trials.iter().map(|t| t.slots.clone()).collect();
        let mut master = Master::new();
        for trial in trials {
            master.add(Box::new(trial));
        }
        let started = Instant::now();
        let mut cancelled = None;
        let mut reached = 0;
        while reached < self.stop_ns {
            if cancel(reached) {
                cancelled = Some(Stop::Cancelled { at_ns: reached });
                break;
            }
            reached = reached
                .saturating_add(self.period_ns.max(1))
                .min(self.stop_ns);
            master.advance_to(reached);
        }
        let wall_ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let snapshots = master.snapshots();
        let mut runs = Vec::with_capacity(snapshots.len());
        for (((snapshot, candidate), slots), name) in
            snapshots.iter().zip(plan.candidates).zip(slots).zip(&names)
        {
            let lost = Refusal::Invalid("a trial's state was lost");
            let saved = snapshot.state.downcast_ref::<Saved>().ok_or(lost)?;
            let bench = Bench::from_snapshot(name, &saved.bench).ok_or(lost)?;
            let samples: Vec<Sample> = bench
                .capture()
                .map(|c| c.samples().into_iter().cloned().collect())
                .unwrap_or_default();
            let stop = saved
                .stop
                .or(match bench.capture().map(|c| c.phase()) {
                    Some(Phase::Failed(e)) => Some(Stop::Refused(Fault::Solver(e))),
                    _ => None,
                })
                .or(cancelled);
            let record: usize = samples
                .iter()
                .map(|s| size_of::<Sample>() + s.values.len() * size_of::<f64>())
                .sum();
            let budget = Budget {
                unknowns: bench.group().unknowns(),
                bytes: bench.group().retained_bytes().saturating_add(record),
                steps: saved.steps,
                simulated_ns: bench.group().time_ns(),
            };
            let verdicts = self
                .assertions
                .iter()
                .map(|a| self.verdict(a, &samples, &slots))
                .collect();
            runs.push(Run {
                candidate,
                slots,
                samples,
                verdicts,
                stop,
                budget,
            });
        }
        Ok(Results {
            experiment: self.fingerprint(),
            circuit: self.circuit,
            runs,
            simulated_ns: self.stop_ns,
            wall_ns,
        })
    }

    fn verdict(&self, a: &Assertion, samples: &[Sample], slots: &[Option<usize>]) -> Verdict {
        let Some(slot) = slots.get(a.probe()).copied().flatten() else {
            return Verdict::Unsupported;
        };
        let end = samples.last().map(|s| s.time_ns);
        match *a {
            Assertion::At {
                time_ns, expected, ..
            } => {
                let found = samples
                    .binary_search_by_key(&time_ns, |s| s.time_ns)
                    .ok()
                    .and_then(|i| samples[i].values.get(slot).copied());
                match found {
                    None => Verdict::Incomplete,
                    Some(v) if (v - expected).abs() <= self.tolerances.allowed(expected) => {
                        Verdict::Pass(v)
                    }
                    Some(v) => Verdict::Fail(v),
                }
            }
            Assertion::Within {
                from_ns,
                to_ns,
                min,
                max,
                ..
            } => {
                if end.is_none_or(|e| e < to_ns) {
                    return Verdict::Incomplete;
                }
                // The sample with the least margin to either bound.
                let mut worst: Option<(f64, f64)> = None;
                for s in samples
                    .iter()
                    .filter(|s| (from_ns..=to_ns).contains(&s.time_ns))
                {
                    let Some(&v) = s.values.get(slot) else {
                        return Verdict::Unsupported;
                    };
                    let margin = (v - min).min(max - v);
                    if worst.is_none_or(|(m, _)| margin < m || margin.is_nan()) {
                        worst = Some((margin, v));
                    }
                }
                match worst {
                    None => Verdict::Incomplete,
                    Some((m, v)) if m >= 0. => Verdict::Pass(v),
                    Some((_, v)) => Verdict::Fail(v),
                }
            }
            Assertion::Crosses {
                edge,
                level,
                expected_ns,
                ..
            } => {
                let mut before: Option<f64> = None;
                for s in samples {
                    let Some(&v) = s.values.get(slot) else {
                        return Verdict::Unsupported;
                    };
                    let crossed = before.is_some_and(|b| match edge {
                        Edge::Rising => b < level && v >= level,
                        Edge::Falling => b > level && v <= level,
                    });
                    if crossed {
                        let t = s.time_ns as f64;
                        return if s.time_ns.abs_diff(expected_ns) <= self.tolerances.time_ns {
                            Verdict::Pass(t)
                        } else {
                            Verdict::Fail(t)
                        };
                    }
                    before = Some(v);
                }
                let deadline = expected_ns.saturating_add(self.tolerances.time_ns);
                if end.is_some_and(|e| e >= deadline) {
                    Verdict::Missing
                } else {
                    Verdict::Incomplete
                }
            }
        }
    }

    /// Adopts run `run`'s swept value as an explicit edit of `circuit`: its next revision, with
    /// that value and nothing else changed. Only a run that passed every assertion, from these
    /// results of this experiment on this revision, can be adopted.
    pub fn adopt(
        &self,
        circuit: &Revision,
        results: &Results,
        run: usize,
    ) -> Result<Adoption, Refusal> {
        let given = circuit.id();
        if given != self.circuit {
            return Err(Refusal::Stale {
                saved: self.circuit,
                given,
            });
        }
        if results.experiment != self.fingerprint() || results.circuit != given {
            return Err(Refusal::StaleResults);
        }
        let sweep = self.sweep.as_ref().ok_or(Refusal::NoSweep)?;
        let chosen = results.runs.get(run).ok_or(Refusal::NoSuchRun(run))?;
        if !chosen.passed() {
            return Err(Refusal::NotPassed(run));
        }
        let to = chosen.candidate.ok_or(Refusal::NoSweep)?;
        let from = circuit
            .element(sweep.element)
            .ok_or(Refusal::UnknownElement(sweep.element))
            .and_then(|e| {
                sweep
                    .parameter
                    .get(e.model)
                    .ok_or(Refusal::NoSuchParameter(sweep.element, sweep.parameter))
            })?;
        let mut elements = circuit.elements.clone();
        set(&mut elements, sweep.element, sweep.parameter, to)?;
        Ok(Adoption {
            edit: Adopted {
                base: given,
                element: sweep.element,
                parameter: sweep.parameter,
                from,
                to,
            },
            circuit: Revision {
                name: circuit.name.clone(),
                revision: next_revision(circuit.revision)?,
                reference: circuit.reference,
                elements,
            },
        })
    }

    /// The experiment as text, its record included: one line per item, every real number in the
    /// shortest form that reads back exactly.
    pub fn save(&self) -> String {
        let mut s = self.body();
        if let Some(d) = self.recorded {
            let _ = writeln!(s, "recorded {d:016x}");
        }
        s
    }

    /// Everything but the record.
    fn body(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "{HEADER}");
        let _ = writeln!(s, "name {}", self.name.replace(['\n', '\r'], " "));
        let _ = writeln!(
            s,
            "circuit {} {:016x}",
            self.circuit.revision, self.circuit.fingerprint
        );
        let _ = writeln!(s, "sample {} {}", self.period_ns, self.stop_ns);
        let _ = writeln!(
            s,
            "clock {} {}",
            self.clock.origin_ns, self.clock.resolution_ns
        );
        for (part, model) in &self.model_choices {
            let part = part.replace([' ', '\n', '\r'], "_");
            let model = model.replace(['\n', '\r'], " ");
            let _ = writeln!(s, "model {part} {model}");
        }
        let t = self.tolerances;
        let _ = writeln!(
            s,
            "tolerance {:?} {:?} {}",
            t.absolute, t.relative, t.time_ns
        );
        let l = self.limits;
        let _ = writeln!(s, "limits {} {} {}", l.candidates, l.values, l.steps);
        for p in &self.probes {
            let name = p.name.replace(['\n', '\r'], " ");
            let _ = match (p.quantity, p.loading) {
                (Quantity::Voltage { plus, minus }, Loading::Ideal) => {
                    writeln!(s, "probe ideal {plus} {minus} {name}")
                }
                (Quantity::Voltage { plus, minus }, Loading::Input { ohms, element }) => {
                    writeln!(s, "probe meter {plus} {minus} {ohms:?} {element} {name}")
                }
                (Quantity::Current { element }, _) => {
                    writeln!(s, "probe current {element} {name}")
                }
            };
        }
        for o in &self.overrides {
            let _ = writeln!(
                s,
                "override {} {} {:?}",
                o.element,
                o.parameter.word(),
                o.value
            );
        }
        for c in &self.timeline {
            let _ = writeln!(
                s,
                "change {} {} {} {:?}",
                c.time_ns,
                c.element,
                c.parameter.word(),
                c.value
            );
        }
        if let Some(sweep) = &self.sweep {
            let _ = write!(s, "sweep {} {}", sweep.element, sweep.parameter.word());
            for v in &sweep.values {
                let _ = write!(s, " {v:?}");
            }
            s.push('\n');
        }
        for a in &self.assertions {
            let _ = match *a {
                Assertion::At {
                    probe,
                    time_ns,
                    expected,
                } => writeln!(s, "assert at {probe} {time_ns} {expected:?}"),
                Assertion::Within {
                    probe,
                    from_ns,
                    to_ns,
                    min,
                    max,
                } => writeln!(s, "assert within {probe} {from_ns} {to_ns} {min:?} {max:?}"),
                Assertion::Crosses {
                    probe,
                    edge,
                    level,
                    expected_ns,
                } => {
                    let edge = match edge {
                        Edge::Rising => "rising",
                        Edge::Falling => "falling",
                    };
                    writeln!(s, "assert crosses {probe} {edge} {level:?} {expected_ns}")
                }
            };
        }
        s
    }

    /// Reads an experiment [`Experiment::save`] wrote.
    pub fn open(text: &str) -> Result<Experiment, OpenError> {
        let mut lines = text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty());
        match lines.next() {
            Some((_, first)) if first.trim_end() == HEADER => {}
            Some((n, _)) => return Err(OpenError { line: n + 1 }),
            None => return Err(OpenError { line: 1 }),
        }
        let mut e = Experiment {
            name: String::new(),
            circuit: RevisionId {
                revision: 0,
                fingerprint: 0,
            },
            period_ns: 0,
            stop_ns: 0,
            probes: Vec::new(),
            overrides: Vec::new(),
            timeline: Vec::new(),
            sweep: None,
            assertions: Vec::new(),
            tolerances: Tolerances::default(),
            limits: Limits::default(),
            model_choices: BTreeMap::new(),
            clock: Clock::default(),
            recorded: None,
        };
        for (n, line) in lines {
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            read_line(&mut e, word, rest).ok_or(OpenError { line: n + 1 })?;
        }
        Ok(e)
    }
}

/// Exactly `N` fields separated by single spaces.
fn fields<const N: usize>(rest: &str) -> Option<[&str; N]> {
    let v: Vec<&str> = rest.split(' ').collect();
    v.try_into().ok()
}

fn read_line(e: &mut Experiment, word: &str, rest: &str) -> Option<()> {
    match word {
        "name" => e.name = rest.to_string(),
        "circuit" => {
            let [revision, fingerprint] = fields::<2>(rest)?;
            e.circuit = RevisionId {
                revision: revision.parse().ok()?,
                fingerprint: u64::from_str_radix(fingerprint, 16).ok()?,
            };
        }
        "sample" => {
            let [period, stop] = fields::<2>(rest)?;
            e.period_ns = period.parse().ok()?;
            e.stop_ns = stop.parse().ok()?;
        }
        // A document saved before the clock was stored has no such line and keeps the default.
        "clock" => {
            let [origin, resolution] = fields::<2>(rest)?;
            e.clock = Clock {
                origin_ns: origin.parse().ok()?,
                resolution_ns: resolution.parse().ok()?,
            };
        }
        "model" => {
            let (part, model) = rest.split_once(' ')?;
            e.model_choices.insert(part.to_string(), model.to_string());
        }
        "tolerance" => {
            let [absolute, relative, time] = fields::<3>(rest)?;
            e.tolerances = Tolerances {
                absolute: absolute.parse().ok()?,
                relative: relative.parse().ok()?,
                time_ns: time.parse().ok()?,
            };
        }
        "limits" => {
            let [candidates, values, steps] = fields::<3>(rest)?;
            e.limits = Limits {
                candidates: candidates.parse().ok()?,
                values: values.parse().ok()?,
                steps: steps.parse().ok()?,
            };
        }
        "probe" => e.probes.push(read_probe(rest)?),
        "override" => {
            let [element, parameter, value] = fields::<3>(rest)?;
            e.overrides.push(Override {
                element: element.parse().ok()?,
                parameter: Parameter::of_word(parameter)?,
                value: value.parse().ok()?,
            });
        }
        "change" => {
            let [time, element, parameter, value] = fields::<4>(rest)?;
            e.timeline.push(Change {
                time_ns: time.parse().ok()?,
                element: element.parse().ok()?,
                parameter: Parameter::of_word(parameter)?,
                value: value.parse().ok()?,
            });
        }
        "sweep" => {
            let mut it = rest.split(' ');
            let element = it.next()?.parse().ok()?;
            let parameter = Parameter::of_word(it.next()?)?;
            let values = it
                .map(|v| v.parse::<f64>().ok())
                .collect::<Option<Vec<f64>>>()?;
            e.sweep = Some(Sweep {
                element,
                parameter,
                values,
            });
        }
        "assert" => e.assertions.push(read_assertion(rest)?),
        "recorded" => e.recorded = Some(u64::from_str_radix(rest.trim(), 16).ok()?),
        _ => return None,
    }
    Some(())
}

fn read_probe(rest: &str) -> Option<Probe> {
    let (kind, rest) = rest.split_once(' ')?;
    match kind {
        "ideal" => {
            let mut it = rest.splitn(3, ' ');
            let plus = it.next()?.parse().ok()?;
            let minus = it.next()?.parse().ok()?;
            Some(Probe::ideal(it.next().unwrap_or(""), plus, minus))
        }
        "meter" => {
            let mut it = rest.splitn(5, ' ');
            let plus = it.next()?.parse().ok()?;
            let minus = it.next()?.parse().ok()?;
            let ohms = it.next()?.parse().ok()?;
            let element = it.next()?.parse().ok()?;
            Some(Probe::meter(
                it.next().unwrap_or(""),
                plus,
                minus,
                ohms,
                element,
            ))
        }
        "current" => {
            let mut it = rest.splitn(2, ' ');
            let element = it.next()?.parse().ok()?;
            Some(Probe::current(it.next().unwrap_or(""), element))
        }
        _ => None,
    }
}

fn read_assertion(rest: &str) -> Option<Assertion> {
    let (kind, rest) = rest.split_once(' ')?;
    Some(match kind {
        "at" => {
            let [probe, time, expected] = fields::<3>(rest)?;
            Assertion::At {
                probe: probe.parse().ok()?,
                time_ns: time.parse().ok()?,
                expected: expected.parse().ok()?,
            }
        }
        "within" => {
            let [probe, from, to, min, max] = fields::<5>(rest)?;
            Assertion::Within {
                probe: probe.parse().ok()?,
                from_ns: from.parse().ok()?,
                to_ns: to.parse().ok()?,
                min: min.parse().ok()?,
                max: max.parse().ok()?,
            }
        }
        "crosses" => {
            let [probe, edge, level, expected] = fields::<4>(rest)?;
            Assertion::Crosses {
                probe: probe.parse().ok()?,
                edge: match edge {
                    "rising" => Edge::Rising,
                    "falling" => Edge::Falling,
                    _ => return None,
                },
                level: level.parse().ok()?,
                expected_ns: expected.parse().ok()?,
            }
        }
        _ => return None,
    })
}

/// What a trial's snapshot holds.
struct Saved {
    bench: Snapshot,
    next: usize,
    steps: u64,
    stop: Option<Stop>,
}

/// One candidate's run: a bench with its record and the input timeline, a domain of the master.
/// Its time is its group's; it is due at its next sample or its next change, and not at all once
/// its record is complete or it has stopped.
struct Trial {
    name: String,
    bench: Bench,
    /// In time order: when, which element, the model it takes.
    timeline: Vec<(Time, ElementId, Model)>,
    /// The next change to apply.
    next: usize,
    steps: u64,
    max_steps: u64,
    stop: Option<Stop>,
    /// For each probe of the experiment, its place in a sample's values.
    slots: Vec<Option<usize>>,
}

impl Trial {
    fn new(
        name: String,
        group: Group,
        timeline: Vec<(Time, ElementId, Model)>,
        max_steps: u64,
    ) -> Trial {
        Trial {
            bench: Bench::new(&name, group),
            name,
            timeline,
            next: 0,
            steps: 0,
            max_steps,
            stop: None,
            slots: Vec::new(),
        }
    }

    /// Attaches the probes the circuit has and arms a record of every one of them: a sample
    /// every `period_ns` from now, `post` more after the first. A level every reading meets
    /// starts it at once.
    fn observe(&mut self, probes: &[Probe], period_ns: Time, post: usize) {
        let mut channels = Vec::new();
        let mut slots = Vec::with_capacity(probes.len());
        for p in probes {
            match self.bench.attach(p.clone()) {
                Ok(id) => {
                    slots.push(Some(channels.len()));
                    channels.push(id);
                }
                Err(_) => slots.push(None),
            }
        }
        self.slots = slots;
        let Some(&source) = channels.first() else {
            return;
        };
        let setup = Setup {
            channels,
            source,
            trigger: Trigger::Level {
                above: true,
                level: f64::MIN,
            },
            period_ns,
            pre: 0,
            post,
            window_ns: period_ns,
        };
        if let Err(fault) = self.bench.arm(setup) {
            self.stop = Some(Stop::Refused(fault));
        }
    }
}

impl Stepping for Trial {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> StepClock {
        StepClock::EVENTS
    }

    fn ports(&self) -> &[Port] {
        self.bench.ports()
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }

    fn now(&self) -> Time {
        self.bench.now()
    }

    fn next_due(&self) -> Option<Time> {
        if self.stop.is_some() {
            return None;
        }
        let sample = self.bench.next_due()?;
        Some(match self.timeline.get(self.next) {
            Some(&(at, _, _)) => at.min(sample),
            None => sample,
        })
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        self.bench.set_input(port, value)
    }

    fn output(&self, port: PortId) -> Option<Value> {
        self.bench.output(port)
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        let now = self.bench.now();
        if self.stop.is_some() || t < now {
            return Advanced {
                reached: now,
                work: 0,
            };
        }
        let mut work = 0u64;
        loop {
            let change = self
                .timeline
                .get(self.next)
                .copied()
                .filter(|&(at, _, _)| at <= t);
            let target = change.map_or(t, |(at, _, _)| at);
            let done = self.bench.advance_to(target);
            work = work.saturating_add(u64::from(done.work));
            self.steps = self.steps.saturating_add(u64::from(done.work));
            if let Some(fault) = self.bench.fault() {
                self.stop = Some(Stop::Refused(fault));
                break;
            }
            if self.steps > self.max_steps {
                self.stop = Some(Stop::Budget);
                break;
            }
            let Some((_, element, model)) = change else {
                break;
            };
            if let Err(fault) = self.bench.edit(element, model) {
                self.stop = Some(Stop::Refused(fault));
                break;
            }
            self.next += 1;
        }
        Advanced {
            reached: self.bench.now(),
            work: u32::try_from(work).unwrap_or(u32::MAX),
        }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(Saved {
                bench: self.bench.get_state(),
                next: self.next,
                steps: self.steps,
                stop: self.stop,
            }),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        self.bench.set_state(&saved.bench)?;
        self.next = saved.next;
        self.steps = saved.steps;
        self.stop = saved.stop;
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.bench.state_hash());
        h.u64(self.next as u64);
        h.u64(self.steps);
        match self.stop {
            None => h.u64(0),
            Some(Stop::Budget) => h.u64(1),
            Some(Stop::Refused(_)) => h.u64(2),
            Some(Stop::Cancelled { at_ns }) => {
                h.u64(3);
                h.u64(at_ns);
            }
        }
        h.finish()
    }
}
