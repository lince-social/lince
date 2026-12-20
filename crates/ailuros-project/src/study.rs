//! Experiment recipes and results: `experiments/*.json` and what each run established.
//!
//! An [`Experiment`] saves what is needed to ask the same question again: a stable id, the model
//! and its version, the input bindings with their units, the initial conditions, the time
//! convention, the solver choice and its tolerances, the stimuli, the probes and the expected
//! quantities. **A stored plot by itself cannot reproduce a simulation** — a picture carries no
//! topology, no tolerance and no tool version — so a trace is `derived` data beside the recipe,
//! never a substitute for it.
//!
//! A [`Result_`] pins the actual tool version, options, platform and outcome with each result, so
//! two installations can tell a disagreement about the design from a disagreement about the tool.
//!
//! **Invalidation follows what a result actually read** ([`invalidates`]): a topology or
//! resistance edit invalidates the generated circuit result; a purely mechanical cutout change
//! leaves an ideal electrical result *current*; a physical model that read the changed geometry
//! needs a new run. Nothing is invalidated because it merely sits nearby.
//!
//! **A pass is withheld, not inferred** ([`withhold`]). A failed worker is inconclusive, an absent
//! required input is blocked, and a physical trial that never ran is unrun. None of the three is
//! a failure and none of them is a pass.
//!
//! **Physical observations are immutable.** [`Observation`] has no mutating method: an instrument,
//! its configuration, its uncertainty and the reading are saved once, as `evidence`, separately
//! from the prediction they are compared with. Component spread, measurement uncertainty and
//! numerical error stay three separate numbers ([`Prediction`]): adding them up loses which one
//! would have to change for the comparison to close.

pub mod portable;
pub mod divider;
pub mod measurement;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::check;
use crate::objects::{ObjectRef, Quantity};

/// The schema the hand-written divider reference check carries.
pub const DIVIDER_CHECK_SCHEMA: &str = "ailuros.divider-check/1";

/// What one experiment input reads, and in which unit.
///
/// This is the experiment-local binding. The cross-editor terminal identity it resolves through
/// is [`crate::bindings::Binding`]; a probe here refers to a terminal by its electrical name and
/// the editor resolves it through that binding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// The object or port it reads.
    pub to: String,
    /// The SI unit it is read in.
    pub unit: String,
}

/// How samples between stated instants are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Interpolation {
    /// A value holds until the next stated instant.
    Constant,
    /// A value moves linearly between stated instants.
    Linear,
}

/// The time convention a recipe and its traces share.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeConvention {
    /// What instant zero is: "run start", "power on".
    pub origin: String,
    /// Always nanoseconds: integer, as every time on disk is.
    pub unit: String,
    pub interpolation: Interpolation,
}

impl TimeConvention {
    /// Nanoseconds from the start of the run, held between samples.
    pub fn from_run_start() -> TimeConvention {
        TimeConvention {
            origin: "run start".to_string(),
            unit: "ns".to_string(),
            interpolation: Interpolation::Constant,
        }
    }
}

/// Which solver answers the experiment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Solver {
    /// The native operating point.
    NativeDc,
    /// The native transient study.
    NativeTransient,
    /// The native mixed-signal path for thresholds and sampled receivers.
    NativeMixed,
    /// An isolated ngspice worker, for a reference run.
    Ngspice { options: String },
}

/// What counts as agreement for this experiment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tolerances {
    /// A relative bound applied to every expected quantity with no absolute bound of its own.
    pub relative: f64,
    /// Absolute bounds by expected-quantity name, in that quantity's unit.
    pub absolute: BTreeMap<String, f64>,
    /// The largest solver step allowed, nanoseconds.
    pub max_step_ns: u64,
}

/// What a stimulus does.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    /// A constant level.
    Dc { volts: f64 },
    /// One edge from `from_volts` to `to_volts`.
    Step { from_volts: f64, to_volts: f64 },
    /// A rectangular pulse of `width_ns`.
    Pulse {
        low_volts: f64,
        high_volts: f64,
        width_ns: u64,
    },
    /// A sine with an offset, amplitude, frequency and phase.
    Sine {
        offset_volts: f64,
        amplitude_volts: f64,
        hertz: f64,
        phase_degrees: f64,
    },
}

/// One applied input and the interval it covers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stimulus {
    /// Which input binding it drives.
    pub at: u32,
    pub shape: Shape,
    pub from_ns: u64,
    /// `None` runs to the end of the study.
    pub to_ns: Option<u64>,
}

/// One observation point of the experiment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub name: String,
    /// The terminal observed, by its electrical name.
    pub plus: String,
    /// The reference it is read against; `None` means the study's reference.
    pub minus: Option<String>,
    /// The probe's input resistance, ohms; `None` is ideal observation.
    pub loading: Option<f64>,
    pub unit: String,
}

/// An editable experiment: everything needed to ask the question again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Experiment {
    /// Stable within the project, independent of any file name.
    pub id: String,
    /// The model the experiment runs.
    pub model: String,
    /// That model's version, preserved as supplied.
    pub version: String,
    /// Input name to what it reads, with its unit.
    pub inputs: BTreeMap<String, Binding>,
    /// Initial conditions by state name.
    #[serde(with = "quantity_map")]
    pub initial: BTreeMap<String, Quantity>,
    pub time: TimeConvention,
    pub solver: Solver,
    pub tolerances: Tolerances,
    pub stimuli: Vec<Stimulus>,
    pub probes: Vec<Probe>,
    /// The quantities the experiment expects, by probe name.
    #[serde(with = "quantity_map")]
    pub expected: BTreeMap<String, Quantity>,
}

/// The on-disk form of a [`Quantity`] map: `{"name": {"value": 2.5, "unit": "V"}}`.
///
/// [`Quantity`] carries no serde derives of its own — its `text` is a display form, not data — so
/// the value and its SI unit are written and the text is regenerated on read. Units are explicit
/// on disk, always.
///
/// **Temporary.** This adaptor exists only because `objects::Quantity` derives
/// `Clone, Debug, PartialEq` and nothing else. Once it gains `Serialize, Deserialize`, delete this
/// module and the two `#[serde(with = "quantity_map")]` attributes above: a plain derive then
/// writes the same three fields. It is scaffolding, not a deliberate wire format.
mod quantity_map {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::objects::Quantity;

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wire {
        value: f64,
        unit: String,
    }

    pub(super) fn serialize<S: Serializer>(
        map: &BTreeMap<String, Quantity>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let wire: BTreeMap<&String, Wire> = map
            .iter()
            .map(|(name, quantity)| {
                (
                    name,
                    Wire {
                        value: quantity.value,
                        unit: quantity.unit.clone(),
                    },
                )
            })
            .collect();
        wire.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<String, Quantity>, D::Error> {
        let wire = BTreeMap::<String, Wire>::deserialize(deserializer)?;
        Ok(wire
            .into_iter()
            .map(|(name, Wire { value, unit })| {
                let text = format!("{value} {unit}");
                (
                    name,
                    Quantity {
                        value,
                        unit,
                        text,
                    },
                )
            })
            .collect())
    }
}

impl Experiment {
    /// Refuse a recipe that could not be re-run as written.
    pub fn validate(&self) -> Result<(), Error> {
        if self.id.trim().is_empty() {
            return Err(Error::Refused(
                "an experiment needs a stable id".to_string(),
            ));
        }
        if self.model.trim().is_empty() || self.version.trim().is_empty() {
            return Err(Error::Refused(format!(
                "{}: an experiment names its model and that model's version",
                self.id
            )));
        }
        if self.time.unit != "ns" {
            return Err(Error::Unsupported {
                what: self.time.unit.clone(),
                reason: "times on disk are integer nanoseconds".to_string(),
            });
        }
        for stimulus in &self.stimuli {
            if stimulus.at as usize >= self.inputs.len() {
                return Err(Error::Refused(format!(
                    "{}: a stimulus drives input {}, which the recipe does not declare",
                    self.id, stimulus.at
                )));
            }
            if matches!(stimulus.to_ns, Some(to) if to <= stimulus.from_ns) {
                return Err(Error::Refused(format!(
                    "{}: a stimulus interval ends at or before it starts",
                    self.id
                )));
            }
        }
        for name in self.expected.keys() {
            if !self.probes.iter().any(|p| p.name == *name) {
                return Err(Error::Refused(format!(
                    "{}: {name} is expected but no probe observes it",
                    self.id
                )));
            }
        }
        Ok(())
    }

    /// Read the recipe.
    pub fn read(bytes: &[u8]) -> Result<Experiment, Error> {
        let experiment: Experiment = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("experiment recipe: {e}")))?;
        experiment.validate()?;
        Ok(experiment)
    }

    /// Write the recipe as UTF-8 JSON with a trailing newline.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Io(format!("experiment recipe: {e}")))?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

/// `experiments/divider-op.json`: the deliberately small recipe for the hand-written reference
/// deck. The circuit constants and the source live in that deck; this names the deck, what is
/// expected of it and how close is close enough.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DividerCheck {
    /// Always [`DIVIDER_CHECK_SCHEMA`].
    pub schema: String,
    pub id: String,
    /// The study kind, "operating-point".
    pub analysis: String,
    /// The deck's path inside the project.
    pub deck: String,
    /// Expected readings by name.
    pub expected: BTreeMap<String, f64>,
    /// The absolute bound for each, in that reading's unit.
    pub absolute_tolerance: BTreeMap<String, f64>,
}

impl DividerCheck {
    /// Refuse a check that cannot be evaluated.
    pub fn validate(&self) -> Result<(), Error> {
        if self.schema != DIVIDER_CHECK_SCHEMA {
            return Err(Error::Unsupported {
                what: self.schema.clone(),
                reason: format!("expected {DIVIDER_CHECK_SCHEMA}"),
            });
        }
        if self.id.trim().is_empty() || self.deck.trim().is_empty() {
            return Err(Error::Refused(
                "a divider check names its id and its deck".to_string(),
            ));
        }
        if self.analysis != "operating-point" || self.expected.is_empty()
            || !self.expected.keys().eq(self.absolute_tolerance.keys())
            || self.expected.values().any(|x| !x.is_finite())
        {
            return Err(Error::Refused("Select an operating point with finite readings and one limit per quantity.".into()));
        }
        for name in self.expected.keys() {
            if name.trim().is_empty() || !self.absolute_tolerance[name].is_finite() || self.absolute_tolerance[name]<0. {
                return Err(Error::Refused(format!(
                    "{}: {name} needs a nonnegative absolute tolerance",
                    self.id
                )));
            }
        }
        Ok(())
    }

    /// Read the document.
    pub fn read(bytes: &[u8]) -> Result<DividerCheck, Error> {
        let check: DividerCheck = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("divider check: {e}")))?;
        check.validate()?;
        Ok(check)
    }

    /// The canonical UTF-8 JSON: the declared field order, two-space indent, the two maps on one
    /// line each, and a trailing newline. Floats are written in plain decimal, as the Record
    /// writes them.
    pub fn write(&self) -> Vec<u8> {
        let members = [
            format!("  \"schema\": {}", quoted(&self.schema)),
            format!("  \"id\": {}", quoted(&self.id)),
            format!("  \"analysis\": {}", quoted(&self.analysis)),
            format!("  \"deck\": {}", quoted(&self.deck)),
            format!("  \"expected\": {}", number_map(&self.expected)),
            format!(
                "  \"absolute_tolerance\": {}",
                number_map(&self.absolute_tolerance)
            ),
        ];
        format!("{{\n{}\n}}\n", members.join(",\n")).into_bytes()
    }

    /// Whether a reading agrees, by name. An unexpected name, or one with no reading, is refused
    /// rather than passed over.
    pub fn agrees(&self, read: &BTreeMap<String, f64>) -> Result<bool, Error> {
        self.validate()?;
        if !read.keys().eq(self.expected.keys()) || read.values().any(|v| !v.is_finite()) {
            return Err(Error::Refused(format!("{} needs the exact finite observations named in the recipe.",self.id)));
        }
        for (name, expected) in &self.expected {
            let tolerance = self.absolute_tolerance[name];
            let found = read.get(name).ok_or_else(|| {
                Error::Refused(format!("{}: the run read no {name}", self.id))
            })?;
            if (found - expected).abs() > tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn quoted(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

fn number_map(items: &BTreeMap<String, f64>) -> String {
    let pairs: Vec<String> = items
        .iter()
        .map(|(k, v)| format!("{}: {v}", quoted(k)))
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It ran and produced its declared outputs.
    Completed,
    /// It ran and failed, with the reason.
    Failed(String),
    /// It was stopped before it finished.
    Cancelled,
    /// It could not start, with the missing capability.
    Unavailable(String),
}

/// One saved result, bound to the read set and the tool that produced it.
///
/// Named with a trailing underscore so it never shadows [`std::result::Result`] at a call site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Result_ {
    /// The experiment id this answers.
    pub experiment: String,
    /// The frozen read set: source path to digest.
    pub read: BTreeMap<String, String>,
    /// The actual tool and version, "ngspice 44.2". `None` for the native solver.
    pub tool: Option<String>,
    /// The exact options the tool was given.
    pub options: String,
    /// The platform it ran on.
    pub platform: String,
    pub outcome: Outcome,
}

impl Result_ {
    /// The status this result supports on its own. A result that did not complete never carries
    /// a pass.
    pub fn status(&self) -> check::Status {
        match &self.outcome {
            Outcome::Completed => check::Status::Passed,
            Outcome::Failed(_) => check::Status::Failed,
            Outcome::Cancelled => check::Status::Inconclusive,
            Outcome::Unavailable(_) => check::Status::Blocked,
        }
    }
}

/// What an editor can change that a result may depend on.
///
/// Each variant carries the results it touches, so invalidation is answered from the change
/// itself rather than guessed from a directory.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A connection joined or separated.
    Topology {
        at: ObjectRef,
        results: Vec<ObjectRef>,
    },
    /// A component value changed.
    Value {
        at: ObjectRef,
        from: Quantity,
        to: Quantity,
        results: Vec<ObjectRef>,
    },
    /// Geometry changed.
    Geometry {
        at: ObjectRef,
        /// `true` when the change is purely mechanical: a cutout, a fillet, a cosmetic edge.
        mechanical_only: bool,
        /// Results that treat the circuit as ideal and read no geometry.
        ideal_electrical: Vec<ObjectRef>,
        /// Results produced by a physical model that read this geometry.
        read_geometry: Vec<ObjectRef>,
    },
    /// A different model was selected for an occurrence.
    ModelSelection {
        occurrence: String,
        results: Vec<ObjectRef>,
    },
    /// The producing tool or its version changed.
    Tool {
        id: String,
        from: Option<String>,
        to: Option<String>,
        results: Vec<ObjectRef>,
    },
    /// An instrument's calibration changed.
    Calibration {
        unit: String,
        results: Vec<ObjectRef>,
    },
}

/// What a change does to the results around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invalidation {
    /// No longer covers its inputs. Kept with its earlier revision, identified as stale.
    pub stale: Vec<ObjectRef>,
    /// Still covers its inputs: the change did not reach what it read.
    pub current: Vec<ObjectRef>,
    /// Still valid for its own inputs, but the question now needs a fresh run.
    pub needs_run: Vec<ObjectRef>,
}

/// What `change` invalidates.
///
/// A topology, value or model-selection edit makes the generated circuit result stale. A purely
/// mechanical geometry change leaves an ideal electrical result **current**, while any physical
/// model that read the changed geometry **needs a new run**. A tool or calibration change does
/// not make a result wrong about its own inputs, but the comparison has to be run again.
pub fn invalidates(change: &Change) -> Invalidation {
    let mut out = Invalidation::default();
    match change {
        Change::Topology { results, .. }
        | Change::Value { results, .. }
        | Change::ModelSelection { results, .. } => out.stale.clone_from(results),
        Change::Geometry {
            mechanical_only,
            ideal_electrical,
            read_geometry,
            ..
        } => {
            if *mechanical_only {
                out.current.clone_from(ideal_electrical);
            } else {
                out.stale.clone_from(ideal_electrical);
            }
            out.needs_run.clone_from(read_geometry);
        }
        Change::Tool { results, .. } | Change::Calibration { results, .. } => {
            out.needs_run.clone_from(results);
        }
    }
    out
}

/// Why a pass is withheld.
#[derive(Clone, Debug, PartialEq)]
pub enum Withheld {
    /// The worker that would answer failed.
    WorkerFailed(String),
    /// A required input is not there.
    MissingInput(ObjectRef),
    /// The run was stopped.
    Cancelled,
    /// A physical trial has never been performed.
    NeverRun { trial: String },
    /// The request lies outside the declared coverage of this capability.
    Unsupported { capability: String, reason: String },
}

/// The status a withheld pass carries. None of these is a failure and none of them is a pass.
pub fn withhold(reason: Withheld) -> check::Status {
    match reason {
        // A run that broke established nothing either way.
        Withheld::WorkerFailed(_) | Withheld::Cancelled => check::Status::Inconclusive,
        // An absent input or an unsupported request means the operation cannot proceed at all.
        Withheld::MissingInput(_) | Withheld::Unsupported { .. } => check::Status::Blocked,
        // Nothing has been measured yet. The claim stays open.
        Withheld::NeverRun { .. } => check::Status::Unrun,
    }
}

/// One physical reading, saved as `evidence`.
///
/// Immutable by construction: this type has no mutating method, and nothing in this crate edits
/// one after it is recorded. A source may change without rewriting a past measurement.
#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    /// The instrument that took it.
    pub instrument: String,
    /// The instrument's configuration at the time: range, coupling, averaging.
    pub configuration: String,
    /// Half the width of the bounded measurement interval, in the reading's unit.
    pub uncertainty: Quantity,
    /// What was observed, and on which unit: `<criterion-or-terminal>` or
    /// `<criterion-or-terminal>@<serial>`.
    pub at: String,
    pub value: Quantity,
}

impl Observation {
    /// The criterion or terminal this reading is about.
    pub fn subject(&self) -> &str {
        self.at.split_once('@').map_or(self.at.as_str(), |(s, _)| s)
    }

    /// The serial of the physical unit it was taken on, when the reading names one. Two identical
    /// pods share a design and keep separate wear and calibration histories, so the serial is
    /// part of the evidence.
    pub fn unit_under_test(&self) -> Option<&str> {
        self.at.split_once('@').map(|(_, serial)| serial)
    }

    /// The bounded measurement interval: value ± uncertainty.
    pub fn interval(&self) -> (f64, f64) {
        let half = self.uncertainty.value.abs();
        (self.value.value - half, self.value.value + half)
    }
}

/// A prediction with its three error sources kept apart.
///
/// Component spread, numerical error and the measurement's own uncertainty are three different
/// things: which one dominates decides whether to buy tighter parts, tighten the solver or buy a
/// better meter. Summing them would hide that.
#[derive(Clone, Debug, PartialEq)]
pub struct Prediction {
    pub nominal: Quantity,
    /// The parts' tolerance band, half-width in the nominal's unit.
    pub component_spread: f64,
    /// The solve's own error bound, half-width in the nominal's unit.
    pub numerical_error: f64,
}

impl Prediction {
    /// The predicted interval: nominal ± (component spread + numerical error).
    pub fn interval(&self) -> (f64, f64) {
        let half = self.component_spread.abs() + self.numerical_error.abs();
        (self.nominal.value - half, self.nominal.value + half)
    }
}

/// How a reading stands against a prediction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreement {
    /// The whole reading interval lies inside the predicted interval.
    Inside,
    /// The two intervals do not meet.
    Outside,
    /// They overlap without containment. The decision stays open.
    Straddles,
}

/// Compare a reading with a predicted interval.
///
/// The rule: `Inside` when the reading's bounded interval lies entirely within the prediction's,
/// `Outside` when the two do not meet, and `Straddles` otherwise — which decides nothing and says
/// so. Against a prediction of 2.475..=2.525 V, a reading of 2.510 ± 0.002 V is `Inside`,
/// 2.530 ± 0.002 V is `Outside`, and 2.525 ± 0.002 V `Straddles`.
pub fn compare_interval(prediction: &Prediction, observation: &Observation) -> Agreement {
    let (low, high) = prediction.interval();
    agreement(low, high, observation.interval())
}

/// Compare a reading with a single-valued prediction.
///
/// A bare [`Quantity`] carries no interval, so the prediction is taken as the degenerate interval
/// `[value, value]`: a reading whose own interval brackets it `Straddles` rather than agreeing,
/// because nothing has established how far the prediction itself may move. Use
/// [`compare_interval`] whenever the component spread and numerical error are known.
pub fn compare(prediction: &Quantity, observation: &Observation) -> Agreement {
    agreement(prediction.value, prediction.value, observation.interval())
}

fn agreement(low: f64, high: f64, (read_low, read_high): (f64, f64)) -> Agreement {
    if read_low >= low && read_high <= high {
        Agreement::Inside
    } else if read_high < low || read_low > high {
        Agreement::Outside
    } else {
        Agreement::Straddles
    }
}
