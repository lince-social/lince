//! A physical trial measures a predeclared quantity. It is never populated
//! from a computed value, and no pass is stored with the measurement.
use super::Setup;
use crate::{
    Error,
    check::Status,
    dependencies::privacy::public_text,
    session::{Session, revision_of, sha256_hex},
    study::portable::{Attempt, Selection},
};
use lince_ailuros_package::Role;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;

const TRIALS: &str = "experiments/physical-trials/";
const READINGS: &str = "evidence/physical-trials/";
const RULE: &str = "ailuros.physical-trial/1";
const MEASURED: &str = "ailuros.physical-reading/1";
pub(crate) fn reserved(path: &str) -> bool {
    path.starts_with(TRIALS) || path.starts_with(READINGS)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub id: String,
    pub kind: String,
    pub study: String,
    pub specimen: String,
    pub quantity: String,
    pub unit: String,
    pub at_ns: u64,
    pub tolerance: f64,
    pub revision: String,
    pub producer: String,
    pub input_basis: String,
    pub inputs: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub id: String,
    pub trial: String,
    pub trial_sha256: String,
    pub value: f64,
    pub acquisition: Setup,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry<T> {
    schema: String,
    body: T,
}
fn name(t: &str) -> bool {
    (1..=96).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn read<T: DeserializeOwned>(bytes: &[u8], schema: &str) -> Result<T, String> {
    if bytes.len() > 512 * 1024 {
        return Err("Trial record exceeds 512 KiB.".into());
    }
    let e: Entry<T> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if e.schema != schema {
        return Err(format!("Unknown trial schema · {}", e.schema));
    }
    Ok(e.body)
}
fn store<T: Serialize>(
    s: &mut Session,
    path: &str,
    schema: &str,
    body: &T,
    role: Role,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&Entry {
        schema: schema.into(),
        body,
    })
    .map_err(|e| e.to_string())?;
    s.stage_source(path, bytes, role).map_err(|e| e.to_string())
}
impl Trial {
    pub fn path(id: &str) -> String {
        format!("{TRIALS}{id}.json")
    }
    pub fn recipe(&self) -> String {
        format!("experiments/{}.{}.study.json", self.kind, self.study)
    }
    pub fn validate(&self) -> Result<(), String> {
        if !name(&self.id)
            || !name(&self.study)
            || self.revision.trim().is_empty()
            || !public_text(&self.revision)
            || self.producer.trim().is_empty()
            || !public_text(&self.producer)
            || !lince_ailuros_package::manifest::is_digest(&self.input_basis)
            || self.specimen.trim().is_empty()
            || !public_text(&self.specimen)
            || self.specimen.len() > 192
            || !self.tolerance.is_finite()
            || self.tolerance <= 0.
            || !self.inputs.contains_key(&self.recipe())
            || self.inputs.iter().any(|(p, h)| {
                lince_ailuros_package::PackagePath::read(p).is_err()
                    || !public_text(p)
                    || !lince_ailuros_package::manifest::is_digest(h)
            })
        {
            return Err("Check the trial name, specimen, revision, positive tolerance and original input digests.".into());
        }
        let supported = match self.kind.as_str() {
            "heat" => name(&self.quantity) && self.unit == "K",
            "elastic" => {
                matches!(self.quantity.as_str(), "x" | "y" | "z")
                    && self.unit == "mm"
                    && self.at_ns == 0
            }
            "motion" => matches!(self.quantity.as_str(), "body" | "wheel") && self.unit == "mm",
            _ => false,
        };
        if !supported {
            return Err("Compare one heat region in K, static x/y/z displacement in mm at 0 ns, or body/wheel travel in mm.".into());
        }
        Ok(())
    }
    pub fn freeze(&self, s: &mut Session) -> Result<(), String> {
        store(s, &Self::path(&self.id), RULE, self, Role::Source)
    }
    pub fn open(s: &Session, id: &str) -> Result<(Self, String), String> {
        if !name(id) {
            return Err("Give the physical trial a name.".into());
        }
        let file = s
            .sources()
            .get(&Self::path(id))
            .filter(|f| f.role == Role::Source)
            .ok_or("Freeze the comparison before recording a measurement.")?;
        let trial: Trial = read(&file.bytes, RULE)?;
        trial.validate()?;
        if trial.id != id {
            return Err("The comparison identity differs from the file name.".into());
        }
        Ok((trial, file.digest.clone()))
    }
    pub fn current(&self, s: &Session) -> Result<(), String> {
        self.validate()?;
        for (p, d) in &self.inputs {
            if s.require_current(p)?.digest != *d {
                return Err(format!(
                    "Earlier observation · {p} changed since {}.",
                    self.revision
                ));
            }
        }
        let path = format!("experiments/{}.{}.field.json", self.kind, self.study);
        let keys = self.inputs.keys().cloned().collect::<Vec<_>>();
        if Session::field_basis(s.sources(), &path, "", &self.producer, &keys)? != self.input_basis
        {
            return Err(format!(
                "Earlier observation · the study inputs changed since {}.",
                self.revision
            ));
        }
        Ok(())
    }
    fn calculation(&self, s: &Session) -> Result<Selection, String> {
        let c = Selection::current(s, &self.kind, &self.study)?;
        if c.inputs != self.inputs || c.producer != self.producer || !c.calculation.finished {
            return Err(
                "Repeat the original study with the frozen inputs and a complete run.".into(),
            );
        }
        Ok(c)
    }
    /// The tolerance is a declared absolute discrepancy band. Uncertainty
    /// that straddles a limit does not justify either a pass or a failure.
    fn compare(&self, reading: &Reading, predicted: f64) -> Status {
        if self.validate().is_err()
            || reading.trial != self.id
            || reading.check(self).is_err()
            || !predicted.is_finite()
        {
            return Status::Blocked;
        }
        let discrepancy = (reading.value - predicted).abs();
        let uncertainty = reading.acquisition.uncertainty;
        if !(discrepancy + uncertainty).is_finite() {
            return Status::Inconclusive;
        }
        if discrepancy + uncertainty <= self.tolerance {
            Status::Passed
        } else if discrepancy - uncertainty > self.tolerance {
            Status::Failed
        } else {
            Status::Inconclusive
        }
    }
}

impl Reading {
    pub fn path(id: &str) -> String {
        format!("{READINGS}{id}.json")
    }
    fn check(&self, t: &Trial) -> Result<(), String> {
        self.acquisition.validate(&t.unit)?;
        if self.trial != t.id
            || !name(&self.id)
            || !self.value.is_finite()
            || !(self.value.abs() + self.acquisition.uncertainty).is_finite()
            || self.trial_sha256
                != sha256_hex(
                    &serde_json::to_vec_pretty(&Entry {
                        schema: RULE.into(),
                        body: t,
                    })
                    .map_err(|e| e.to_string())?,
                )
        {
            return Err("Check the observation identity, value and original comparison.".into());
        }
        Ok(())
    }
    pub fn record(&self, s: &mut Session) -> Result<(), String> {
        store(s, &Self::path(&self.id), MEASURED, self, Role::Evidence)
    }
    pub fn open(s: &Session, id: &str) -> Result<(Self, Trial), String> {
        if !name(id) {
            return Err("Choose an observation.".into());
        }
        let file = s
            .sources()
            .get(&Self::path(id))
            .filter(|f| f.role == Role::Evidence)
            .ok_or("No such physical observation.")?;
        let r: Reading = read(&file.bytes, MEASURED)?;
        let (t, pin) = Trial::open(s, &r.trial)?;
        if r.id != id || r.trial_sha256 != pin {
            return Err("The observation refers to a different trial.".into());
        }
        r.check(&t)?;
        Ok((r, t))
    }
}

fn readings(s: &Session, trial: &str) -> Result<Vec<Reading>, String> {
    let mut rows = Vec::new();
    for path in s.sources().keys().filter(|p| p.starts_with(READINGS)) {
        let id = path
            .strip_prefix(READINGS)
            .and_then(|p| p.strip_suffix(".json"))
            .ok_or("Review the trial paths.")?;
        let (r, _) = Reading::open(s, id)?;
        if r.trial == trial {
            rows.push(r);
        }
    }
    rows.sort_by(|a, b| {
        a.acquisition
            .at_unix_ms
            .cmp(&b.acquisition.at_unix_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(rows)
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub trial: Trial,
    pub observations: Vec<Reading>,
    pub predicted: Option<f64>,
    pub status: Status,
    pub reason: String,
}

/// Ask the owner of the field for exactly the requested sample. The sample
/// is never serialized into a physical record, even for a matching value.
pub fn assess(
    s: &Session,
    id: &str,
    sample: impl FnOnce(&Trial, &Selection) -> Result<f64, String>,
) -> Result<Comparison, String> {
    let (trial, _) = Trial::open(s, id)?;
    let observations = readings(s, id)?;
    let mut report = Comparison {
        trial,
        observations,
        predicted: None,
        status: Status::Unrun,
        reason: String::new(),
    };
    let t = &report.trial;
    if report.observations.is_empty() {
        report.reason = "The physical trial has no recorded observation.".into();
    } else if let Err(e) = t.current(s) {
        report.status = Status::Blocked;
        report.reason = e;
    } else if let Err(e) = Attempt::check(s, &t.kind, &t.study) {
        report.status = Status::Inconclusive;
        report.reason = e;
    } else {
        match t.calculation(s).and_then(|c| sample(t, &c)) {
            Err(e) => {
                report.status = Status::Blocked;
                report.reason = e;
            }
            Ok(x) if !x.is_finite() => {
                report.status = Status::Blocked;
                report.reason = "The calculation has no finite sample.".into();
            }
            Ok(x) => {
                report.predicted = Some(x);
                report.status = report
                    .observations
                    .iter()
                    .map(|r| t.compare(r, x))
                    .max_by_key(|state| match state {
                        Status::Blocked => 4,
                        Status::Failed => 3,
                        Status::Inconclusive => 2,
                        Status::Unrun => 1,
                        Status::Passed => 0,
                    })
                    .unwrap_or(Status::Unrun);
                report.reason = match report.status {
                    Status::Passed => "Every measurement interval is inside the agreed band.",
                    Status::Failed => {
                        "At least one measurement interval is outside the agreed band."
                    }
                    Status::Inconclusive => "Measurement uncertainty crosses a limit.",
                    _ => "Review the physical measurements.",
                }
                .into();
            }
        }
    }
    Ok(report)
}
pub(crate) fn admit(s: &Session, path: &str, bytes: &[u8], role: Role) -> Result<(), Error> {
    let check = || -> Result<(), String> {
        if s.bytes_of(path).is_some() {
            return Err(
                "Preserve this record. Give the next trial or observation a new name.".into(),
            );
        }
        if path.starts_with(TRIALS) {
            let t: Trial = read(bytes, RULE)?;
            if path != Trial::path(&t.id) || role != Role::Source {
                return Err("Use the exact trial path and source role.".into());
            }
            t.current(s)?;
            if t.revision != revision_of(s.project(), s.entry(), s.sources()).0 {
                return Err("The draft changed before the trial was frozen.".into());
            }
            Attempt::check(s, &t.kind, &t.study)?;
            t.calculation(s)?;
        } else {
            let r: Reading = read(bytes, MEASURED)?;
            let (t, pin) = Trial::open(s, &r.trial)?;
            if path != Reading::path(&r.id) || r.trial_sha256 != pin || role != Role::Evidence {
                return Err("Use the original criterion and an unused evidence identity.".into());
            }
            t.current(s)?;
            r.check(&t)?;
        }
        Ok(())
    };
    check().map_err(Error::Refused)
}
