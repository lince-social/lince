//! A local procedure for replacing a hosted divider model. One service can
//! qualify exactly this operation. A generic citation cannot stand in for it.
use super::{Change, Review};
use crate::{
    objects::ObjectRef,
    session::{Edit, Session, sha256_hex},
};
use lince_ailuros_package::Role;
use lince_ecad::kicad::sheet::SheetFile;
use lince_network_solver::{Element, Model, groups};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const OPERATION: &str = "validate divider operating point";
pub const METHOD: &str = "native divider";
pub const PREFIX: &str = "evidence/independence/";
const LIMIT: f64 = 1e-3;
const PRODUCER: &str = concat!("native-divider/1 project ", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Procedure {
    pub service: String,
    pub revision: String,
    pub sheet: String,
    pub connector: String,
    pub high: String,
    pub low: String,
    pub volts: f64,
    pub meter_ohm: f64,
    pub expected_v: [f64; 2],
    pub tolerance_v: f64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    schema: String,
    model: Procedure,
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    schema: String,
    operation: String,
    pub model: Procedure,
    service_pin: String,
    solver: String,
    /// This reference describes the source revision before the test and decision.
    based_on: Option<String>,
    inputs: BTreeMap<String, String>,
    pub arms_ohm: [f64; 2],
    pub observed_v: [f64; 2],
    pub passed: bool,
}

fn service<'a>(review: &'a Review, id: &str) -> Result<&'a str, String> {
    let entry = review
        .entry_of(id)
        .ok_or("Declare the service and its operation first.")?;
    if entry.kind != "service"
        || entry.alternative.as_deref() != Some(METHOD)
        || review.operations(id) != [OPERATION]
        || entry.included
    {
        return Err(format!(
            "Use an external service for {OPERATION} with alternative {METHOD}."
        ));
    }
    Ok(&entry.input)
}
pub fn path(id: &str) -> String {
    format!(
        "experiments/independent-{}.study.json",
        &sha256_hex(id.as_bytes())[..24]
    )
}

/// Only accept a complete two-arm sheet with distinct supply, tap and return.
/// Connections come from the editable graph. A value alone cannot establish topology.
pub(crate) fn divider_arms(
    s: &Session,
    sheet: &str,
    connector: &str,
    high: &str,
    low: &str,
) -> Result<[f64; 2], String> {
    let file = SheetFile::parse(sheet, s.bytes_of(sheet).ok_or("Missing sheet.")?)?;
    if file.symbols().len() != 3 || !file.sheets().is_empty() {
        return Err(
            "Choose a single divider sheet. Additional components require a different model."
                .into(),
        );
    }
    let netlist = file.graph()?;
    let mut pins = BTreeMap::new();
    for (i, group) in netlist.groups.iter().enumerate() {
        for pin in group {
            if pins
                .insert((pin.symbol.as_str(), pin.number.as_str()), i)
                .is_some()
            {
                return Err("Ambiguous sheet pin.".into());
            }
        }
    }
    let pin = |part: &str, number: &str| -> Result<usize, String> {
        let placed = file
            .symbol_by_reference(part)
            .ok_or_else(|| format!("Missing {part}."))?;
        pins.get(&(placed.uuid.as_str(), number))
            .copied()
            .ok_or_else(|| format!("Missing {part}.{number}."))
    };
    let vin = pin(connector, "1")?;
    let tap = pin(connector, "2")?;
    let ret = pin(connector, "3")?;
    if BTreeSet::from([vin, tap, ret]).len() != 3 || pins.len() != 7 {
        return Err("Expected seven connected terminals in three separate nets.".into());
    }
    let ohms = |part: &str, a, b| -> Result<f64, String> {
        if BTreeSet::from([pin(part, "1")?, pin(part, "2")?]) != BTreeSet::from([a, b]) {
            return Err(format!(
                "The sheet does not connect {part} across the selected arm."
            ));
        }
        let v = &file
            .symbol_by_reference(part)
            .ok_or("Missing resistor.")?
            .value;
        let q = crate::bench::parse_quantity(v)
            .or_else(|_| crate::bench::parse_quantity(&format!("{v}Ω")))
            .map_err(|e| e.to_string())?;
        if q.unit != "Ω" || q.value <= 0. {
            return Err(format!("{part} needs a positive resistance."));
        }
        Ok(q.value)
    };
    Ok([ohms(high, vin, tap)?, ohms(low, tap, ret)?])
}

impl Procedure {
    fn validate(&self, s: &Session) -> Result<(), String> {
        service(s.review(), &self.service)?;
        for id in [
            &self.service,
            &self.revision,
            &self.connector,
            &self.high,
            &self.low,
        ] {
            if id.is_empty()
                || id.len() > 96
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            {
                return Err(
                    "Use a short local name for the model, service and each component.".into(),
                );
            }
        }
        if self.connector == self.high
            || self.connector == self.low
            || self.high == self.low
            || !self.high.starts_with('R')
            || !self.low.starts_with('R')
            || !self.sheet.starts_with("electronics/")
            || !self.sheet.ends_with(".kicad_sch")
            || !s
                .sources()
                .get(&self.sheet)
                .is_some_and(|v| v.role == Role::Source)
        {
            return Err(
                "Choose a project sheet, a three-pin connector and two different resistors.".into(),
            );
        }
        if !self.volts.is_finite()
            || self.volts <= 0.
            || !self.meter_ohm.is_finite()
            || self.meter_ohm <= 0.
            || !self
                .expected_v
                .iter()
                .all(|x| x.is_finite() && *x > 0. && *x < self.volts)
            || self.expected_v[1] >= self.expected_v[0]
            || !(self.tolerance_v > 0. && self.tolerance_v <= LIMIT)
        {
            return Err("Set positive supply and meter values, ideal and lower loaded reference voltages, and a tolerance up to 1 mV.".into());
        }
        Ok(())
    }
    pub fn edit(&self, s: &Session) -> Result<Edit, String> {
        self.validate(s)?;
        if s.bytes_of(&path(&self.service)).is_some() {
            let old = Self::read(s, &self.service)?;
            if self.expected_v != old.expected_v
                || self.tolerance_v != old.tolerance_v
                || self.volts != old.volts
                || self.meter_ohm != old.meter_ohm
            {
                return Err("Keep the original supply, meter and acceptance limits. Use another operation record for new criteria.".into());
            }
        }
        Ok(Edit::Source {
            path: path(&self.service),
            bytes: serde_json::to_vec_pretty(&Recipe {
                schema: "ailuros.study/1".into(),
                model: self.clone(),
            })
            .map_err(|e| e.to_string())?,
        })
    }
    pub fn read(s: &Session, id: &str) -> Result<Self, String> {
        let bytes = s
            .bytes_of(&path(id))
            .filter(|b| b.len() <= 16384)
            .ok_or("Save a local replacement model first.")?;
        let r: Recipe =
            serde_json::from_slice(bytes).map_err(|_| "Unreadable local replacement model.")?;
        if r.schema != "ailuros.study/1" || r.model.service != id {
            return Err("Review the local model identity.".into());
        }
        r.model.validate(s)?;
        Ok(r.model)
    }
    fn read_set(&self, s: &Session) -> BTreeMap<String, String> {
        [path(&self.service), self.sheet.clone()]
            .into_iter()
            .map(|p| {
                let pin = s.sources()[&p].digest.clone();
                (p, pin)
            })
            .collect()
    }
    fn arms(&self, s: &Session) -> Result<[f64; 2], String> {
        divider_arms(s, &self.sheet, &self.connector, &self.high, &self.low)
    }
    fn solve(&self, arms: [f64; 2], loaded: bool) -> Result<f64, String> {
        let mut elements = vec![
            Element {
                id: 1,
                a: 1,
                b: 0,
                model: Model::Voltage { volts: self.volts },
            },
            Element {
                id: 2,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms: arms[0] },
            },
            Element {
                id: 3,
                a: 2,
                b: 0,
                model: Model::Resistor { ohms: arms[1] },
            },
        ];
        if loaded {
            elements.push(Element {
                id: 4,
                a: 2,
                b: 0,
                model: Model::Resistor {
                    ohms: self.meter_ohm,
                },
            })
        }
        let solved =
            groups(1, 1, &elements, &[0]).map_err(|e| format!("Local divider failed · {e:?}"))?;
        let [group] = solved.as_slice() else {
            return Err("No single connected divider.".into());
        };
        group
            .volts(2)
            .map_err(|e| format!("The tap is unavailable · {e:?}"))
    }
    fn accepts(&self, observed: [f64; 2]) -> bool {
        self.expected_v
            .into_iter()
            .zip(observed)
            .all(|(expected, v)| v.is_finite() && (v - expected).abs() <= self.tolerance_v)
    }
}

impl Trial {
    pub fn execute(s: &mut Session, id: &str) -> Result<(String, Self), String> {
        let model = Procedure::read(s, id)?;
        let input = service(s.review(), id)?.to_owned();
        let decision = s
            .review()
            .decision(id)
            .filter(|d| d.accepted)
            .ok_or("Review the service before substituting it.")?;
        if !decision.obligations.iter().any(|o| o.kind.blocks()) {
            return Err("Record which obligation requires a substitute.".into());
        }
        let arms = model.arms(s)?;
        let values = [model.solve(arms, false)?, model.solve(arms, true)?];
        let trial = Self {
            schema: "ailuros.independent-comparison/1".into(),
            operation: OPERATION.into(),
            service_pin: input,
            solver: lince_network_solver::VERSION.into(),
            based_on: s.base().map(|v| v.0.clone()),
            inputs: model.read_set(s),
            arms_ohm: arms,
            observed_v: values,
            passed: model.accepts(values),
            model,
        };
        let bytes = serde_json::to_vec_pretty(&trial).map_err(|e| e.to_string())?;
        let path = format!("{PREFIX}{}.json", sha256_hex(&bytes));
        let reads = trial.inputs.keys().cloned().collect();
        if let Some(old) = s.sources().get(&path) {
            if old.role != Role::Derived
                || old.bytes != bytes
                || old.inputs != reads
                || old.producer.as_deref() != Some(PRODUCER)
            {
                return Err("The evidence member is already occupied by another result.".into());
            }
        }
        // Repeating the same calculation may produce identical bytes even
        // after the declarations for its inputs were revised.
        s.stage_derived(&path, bytes, reads, PRODUCER.into())
            .map_err(|e| e.to_string())?;
        Ok((path, trial))
    }
    pub fn read(s: &Session, id: &str, at: &str) -> Result<Self, String> {
        if !s.sources().contains_key(at) {
            return Err("This comparison was omitted. Run the local model again.".into());
        }
        let member = s.require_current(at)?;
        if member.role != Role::Derived
            || member.bytes.len() > 32768
            || at != format!("{PREFIX}{}.json", member.digest)
            || member.producer.as_deref() != Some(PRODUCER)
        {
            return Err("Expected the original independent comparison record.".into());
        }
        let trial: Self =
            serde_json::from_slice(&member.bytes).map_err(|_| "Unreadable comparison record.")?;
        let model = Procedure::read(s, id)?;
        let inputs = model.read_set(s);
        if trial.schema != "ailuros.independent-comparison/1"
            || trial.operation != OPERATION
            || trial.model != model
            || trial.service_pin != service(s.review(), id)?
            || trial.solver != lince_network_solver::VERSION
            || trial.inputs != inputs
            || !inputs.keys().eq(member.inputs.iter())
            || trial.arms_ohm != model.arms(s)?
        {
            return Err(
                "The sheet, method, service or local model changed. Repeat the replacement.".into(),
            );
        }
        // Independent readback uses the passive divider law. No provider or solver runs on open.
        let [a, b] = trial.arms_ohm;
        for (lower, v) in [b, 1. / (1. / b + 1. / model.meter_ohm)]
            .into_iter()
            .zip(trial.observed_v)
        {
            let theoretical = model.volts / (1. + a / lower);
            if !theoretical.is_finite()
                || !v.is_finite()
                || (theoretical - v).abs() > 1e-9 * model.volts.max(1.)
            {
                return Err("Recorded voltage disagrees with the two-arm circuit.".into());
            }
        }
        if model.accepts(trial.observed_v) != trial.passed {
            return Err("Inconsistent verification verdict.".into());
        }
        Ok(trial)
    }
    pub fn cite(s: &Session, id: &str, at: &str) -> Result<Edit, String> {
        let trial = Self::read(s, id, at)?;
        if !trial.passed {
            return Err(
                "The local model missed the original limits. No passing evidence to cite.".into(),
            );
        }
        let mut decision = s
            .review()
            .decision(id)
            .cloned()
            .ok_or("Review service obligations first.")?;
        decision
            .evidence
            .retain(|r| !r.path().is_some_and(|p| p.starts_with(PREFIX)));
        decision
            .evidence
            .push(ObjectRef::source(s.project(), at).map_err(|e| e.to_string())?);
        Ok(Edit::Dependency(Change::Record(Box::new(decision))))
    }
}

pub(super) fn holds(s: &Session, id: &str, path: &str) -> bool {
    Trial::read(s, id, path).is_ok_and(|trial| trial.passed)
}
