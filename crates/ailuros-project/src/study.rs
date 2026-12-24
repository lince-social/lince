pub mod portable;
pub mod divider;
pub mod measurement;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::check;
use crate::objects::{ObjectRef, Quantity};

pub const DIVIDER_CHECK_SCHEMA: &str = "ailuros.divider-check/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub to: String,
    pub unit: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Interpolation {
    Constant,
    Linear,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeConvention {
    pub origin: String,
    pub unit: String,
    pub interpolation: Interpolation,
}

impl TimeConvention {
    pub fn from_run_start() -> TimeConvention {
        TimeConvention {
            origin: "run start".to_string(),
            unit: "ns".to_string(),
            interpolation: Interpolation::Constant,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Solver {
    NativeDc,
    NativeTransient,
    NativeMixed,
    Ngspice { options: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tolerances {
    pub relative: f64,
    pub absolute: BTreeMap<String, f64>,
    pub max_step_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    Dc { volts: f64 },
    Step { from_volts: f64, to_volts: f64 },
    Pulse {
        low_volts: f64,
        high_volts: f64,
        width_ns: u64,
    },
    Sine {
        offset_volts: f64,
        amplitude_volts: f64,
        hertz: f64,
        phase_degrees: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stimulus {
    pub at: u32,
    pub shape: Shape,
    pub from_ns: u64,
    pub to_ns: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub name: String,
    pub plus: String,
    pub minus: Option<String>,
    pub loading: Option<f64>,
    pub unit: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Experiment {
    pub id: String,
    pub model: String,
    pub version: String,
    pub inputs: BTreeMap<String, Binding>,
    #[serde(with = "quantity_map")]
    pub initial: BTreeMap<String, Quantity>,
    pub time: TimeConvention,
    pub solver: Solver,
    pub tolerances: Tolerances,
    pub stimuli: Vec<Stimulus>,
    pub probes: Vec<Probe>,
    #[serde(with = "quantity_map")]
    pub expected: BTreeMap<String, Quantity>,
}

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

    pub fn read(bytes: &[u8]) -> Result<Experiment, Error> {
        let experiment: Experiment = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("experiment recipe: {e}")))?;
        experiment.validate()?;
        Ok(experiment)
    }

    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::Io(format!("experiment recipe: {e}")))?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DividerCheck {
    pub schema: String,
    pub id: String,
    pub analysis: String,
    pub deck: String,
    pub expected: BTreeMap<String, f64>,
    pub absolute_tolerance: BTreeMap<String, f64>,
}

impl DividerCheck {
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

    pub fn read(bytes: &[u8]) -> Result<DividerCheck, Error> {
        let check: DividerCheck = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("divider check: {e}")))?;
        check.validate()?;
        Ok(check)
    }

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed(String),
    Cancelled,
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Result_ {
    pub experiment: String,
    pub read: BTreeMap<String, String>,
    pub tool: Option<String>,
    pub options: String,
    pub platform: String,
    pub outcome: Outcome,
}

impl Result_ {
    pub fn status(&self) -> check::Status {
        match &self.outcome {
            Outcome::Completed => check::Status::Passed,
            Outcome::Failed(_) => check::Status::Failed,
            Outcome::Cancelled => check::Status::Inconclusive,
            Outcome::Unavailable(_) => check::Status::Blocked,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Topology {
        at: ObjectRef,
        results: Vec<ObjectRef>,
    },
    Value {
        at: ObjectRef,
        from: Quantity,
        to: Quantity,
        results: Vec<ObjectRef>,
    },
    Geometry {
        at: ObjectRef,
        mechanical_only: bool,
        ideal_electrical: Vec<ObjectRef>,
        read_geometry: Vec<ObjectRef>,
    },
    ModelSelection {
        occurrence: String,
        results: Vec<ObjectRef>,
    },
    Tool {
        id: String,
        from: Option<String>,
        to: Option<String>,
        results: Vec<ObjectRef>,
    },
    Calibration {
        unit: String,
        results: Vec<ObjectRef>,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invalidation {
    pub stale: Vec<ObjectRef>,
    pub current: Vec<ObjectRef>,
    pub needs_run: Vec<ObjectRef>,
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum Withheld {
    WorkerFailed(String),
    MissingInput(ObjectRef),
    Cancelled,
    NeverRun { trial: String },
    Unsupported { capability: String, reason: String },
}

pub fn withhold(reason: Withheld) -> check::Status {
    match reason {
        Withheld::WorkerFailed(_) | Withheld::Cancelled => check::Status::Inconclusive,
        Withheld::MissingInput(_) | Withheld::Unsupported { .. } => check::Status::Blocked,
        Withheld::NeverRun { .. } => check::Status::Unrun,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    pub instrument: String,
    pub configuration: String,
    pub uncertainty: Quantity,
    pub at: String,
    pub value: Quantity,
}

impl Observation {
    pub fn subject(&self) -> &str {
        self.at.split_once('@').map_or(self.at.as_str(), |(s, _)| s)
    }

    pub fn unit_under_test(&self) -> Option<&str> {
        self.at.split_once('@').map(|(_, serial)| serial)
    }

    pub fn interval(&self) -> (f64, f64) {
        let half = self.uncertainty.value.abs();
        (self.value.value - half, self.value.value + half)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prediction {
    pub nominal: Quantity,
    pub component_spread: f64,
    pub numerical_error: f64,
}

impl Prediction {
    pub fn interval(&self) -> (f64, f64) {
        let half = self.component_spread.abs() + self.numerical_error.abs();
        (self.nominal.value - half, self.nominal.value + half)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreement {
    Inside,
    Outside,
    Straddles,
}

pub fn compare_interval(prediction: &Prediction, observation: &Observation) -> Agreement {
    let (low, high) = prediction.interval();
    agreement(low, high, observation.interval())
}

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
