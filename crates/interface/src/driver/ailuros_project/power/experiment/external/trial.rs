//! Only the operator's Run action can construct the worker job. The DTO
//! for a result contains neither the library nor a worker-local handle.
mod evidence;
use super::*;
use crate::driver::experiment::fmi as bridge;
use app::studies::{Generated, Inputs};
use evidence::{Repetition, Versions};
use lince_ailuros_project::fmi::{Binding, Capture, Causality};
use lince_worker::{Budget, Launcher};
use std::sync::LazyLock;

pub(super) const PRODUCER: &str = concat!(
    "lince-interface ",
    env!("CARGO_PKG_VERSION"),
    " · FMI thermal/2"
);
static BUDGET: LazyLock<Budget> =
    LazyLock::new(|| Budget::new(bridge::LIMITS.memory, bridge::LIMITS.cores));

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Initialization {
    model_identifier: String,
    instantiation_token: String,
    parameters: BTreeMap<String, f64>,
    inputs: BTreeMap<String, f64>,
    declared_starts: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Experiment {
    initial: Initialization,
    pub settings: Settings,
    pub map: Mapping,
    pub model: String,
    pub revision: String,
    pub sha256: String,
    pub platform: String,
    pub terms: String,
    pub authority: String,
    pub ports: BTreeMap<String, String>,
    pub schedule_ms: Vec<u64>,
}
impl Experiment {
    pub(super) fn plan(
        id: &str,
        s: &Session,
        candidate: &Candidate,
        settings: Settings,
        map: Mapping,
        authority: String,
    ) -> Result<(Self, Trace, Binding), String> {
        let platform = candidate.available()?;
        if authority.trim().is_empty()
            || authority.len() > 1024
            || authority.chars().any(char::is_control)
            || !lince_ailuros_project::dependencies::privacy::public_text(&authority)
        {
            return Err(
                "Use a public approval reference for local execution. Omit credentials, private paths and contract terms."
                    .into(),
            );
        }
        let trace = settings.reference(s)?;
        let binding = trace.connect(s.project(), id, &candidate.model, &map)?;
        let fmu = &candidate.model;
        let mut initial = Initialization {
            model_identifier: fmu.provenance.model_identifier.clone(),
            instantiation_token: fmu.provenance.instantiation_token.clone(),
            parameters: map.parameters.clone(),
            inputs: binding.initial_inputs.clone(),
            declared_starts: binding.starts.clone(),
        };
        for v in &fmu.interface {
            let values = match v.causality {
                Causality::Input => &mut initial.inputs,
                Causality::Parameter => &mut initial.parameters,
                _ => continue,
            };
            if !values.contains_key(&v.name) {
                values.insert(
                    v.name.clone(),
                    v.start
                        .ok_or_else(|| format!("Initialize {} first", v.name))?,
                );
            }
        }
        let exp = Self {
            initial,
            settings,
            map,
            model: fmu.id.clone(),
            revision: fmu.revision.clone(),
            sha256: candidate.digest.clone(),
            platform: platform.into(),
            terms: if lince_ailuros_project::dependencies::privacy::public_text(&fmu.rights.licence) {
                fmu.rights.licence.clone()
            } else {
                "undisclosed · review terms locally".into()
            },
            authority,
            ports: binding
                .ports
                .iter()
                .map(|(k, p)| (k.clone(), p.to_text()))
                .collect(),
            schedule_ms: binding.schedule_ms.clone(),
        };
        Ok((exp, trace, binding))
    }
    pub(super) fn text(&self) -> String {
        let values = |v: &BTreeMap<String, f64>| {
            if v.is_empty() {
                return "none".to_owned();
            }
            v.iter()
                .map(|(k, value)| format!("{k}={value}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "{} · {} · {} · {} · local use under {}\n{} W → {} · {} → {} K · {} point(s) from {} ns · {} K · {} J/K · ±{} K\n{} · parameters {} · initial inputs {}",
            self.model,
            self.revision,
            self.sha256,
            self.platform,
            self.authority,
            self.ports.get(&self.map.power).map_or("?", String::as_str),
            self.map.power,
            self.map.temperature,
            self.ports
                .get(&self.map.temperature)
                .map_or("?", String::as_str),
            self.schedule_ms.len(),
            self.settings.origin_ns,
            self.settings.initial_k,
            self.settings.capacity_j_k,
            self.settings.tolerance_k,
            self.initial.model_identifier,
            values(&self.initial.parameters),
            values(&self.initial.inputs)
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Verdict {
    pub peak_k: f64,
    pub at_ns: u64,
    pub final_error_k: f64,
    pub final_pass: bool,
    pub series_pass: bool,
}
impl Verdict {
    pub(super) fn of(trace: &Trace) -> Result<Self, String> {
        Self::against(trace, trace.points.iter().map(|p| p.native_k))
    }
    fn against(trace: &Trace, expect: impl ExactSizeIterator<Item = f64>) -> Result<Self, String> {
        trace.audit()?;
        if trace.points.len() != expect.len() {
            return Err("Missing comparison samples".into());
        }
        let tolerance = trace.settings.tolerance_k;
        if !tolerance.is_finite() || tolerance <= 0. {
            return Err("Missing comparison tolerance".into());
        }
        let mut peak_k = -1.;
        let mut at_ns = 0;
        let mut final_error_k = 0.;
        for (p, expected) in trace.points.iter().zip(expect) {
            let k = p.external_k.ok_or("No external temperature")?;
            if k < 0.
                || !(0.0..=10000.).contains(&p.native_k)
                || !p.dissipated_j.is_finite()
                || p.watts.is_some_and(|w| !w.is_finite() || w < 0.)
            {
                return Err(format!("Invalid result at {} ns", p.at_ns));
            }
            final_error_k = (k - expected).abs();
            if !final_error_k.is_finite() {
                return Err("Nonfinite temperature difference".into());
            }
            if final_error_k > peak_k {
                peak_k = final_error_k;
                at_ns = p.at_ns;
            }
        }
        Ok(Self {
            peak_k,
            at_ns,
            final_error_k,
            final_pass: final_error_k <= tolerance,
            series_pass: peak_k <= tolerance,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    pub experiment: Experiment,
    pub trace: Trace,
    pub version: String,
    pub library: String,
    pub library_digest: String,
    pub platform: String,
    pub capture: Capture,
    versions: Versions,
    pub log: Vec<String>,
    pub replay: Option<String>,
    pub verdict: Verdict,
}

impl Report {
    pub(super) fn verify(&self) -> Result<(), String> {
        evidence::runtime(self)?;
        if self.experiment.settings != self.trace.settings
            || self.experiment.schedule_ms != self.trace.schedule()?
            || self.verdict != Verdict::of(&self.trace)?
            || self
                .experiment
                .initial
                .inputs
                .get(&self.experiment.map.power)
                .copied()
                != self.trace.points.first().and_then(|p| p.watts)
            || self
                .experiment
                .map
                .parameters
                .iter()
                .any(|(name, value)| self.experiment.initial.parameters.get(name) != Some(value))
            || self.platform != self.experiment.platform
            || !self.library_digest.starts_with("blake3:")
            || self.library.is_empty()
            || self.trace.points.last().is_none_or(|p| p.watts.is_some())
            || self
                .trace
                .points
                .iter()
                .rev()
                .skip(1)
                .any(|p| p.watts.is_none())
        {
            return Err("Incomplete thermal comparison or inconsistent verdict".into());
        }
        Ok(())
    }
    pub(super) fn summary(&self, page: usize) -> String {
        let v = &self.verdict;
        let word = |pass| if pass { "passed" } else { "outside tolerance" };
        format!(
            "Final {} · |Δ| {:.9} K · trace {} · max |Δ| {:.9} K at {} ns · ±{} K\n{} · FMI {} · {} · {} · {}\n{} · {} log message(s)\n{}",
            word(v.final_pass),
            v.final_error_k,
            word(v.series_pass),
            v.peak_k,
            v.at_ns,
            self.trace.settings.tolerance_k,
            self.versions.text(),
            self.version,
            self.platform,
            self.library,
            self.library_digest,
            match &self.capture {
                Capture::Live => "Live rewind · replay recipe saved".to_string(),
                Capture::Durable => "Portable state verified".to_string(),
                Capture::None { reason } => format!("Replay only · {reason} · recipe saved"),
            },
            self.log.len(),
            evidence::messages(self, page)
        )
    }
}

pub(super) struct Trial {
    pub archive: Arc<[u8]>,
    pub experiment: Experiment,
    pub binding: Binding,
    pub reference: Trace,
}
impl Trial {
    fn run(self, cancel: Arc<Cancel>) -> Result<Report, String> {
        let directory = tempfile::tempdir().map_err(|e| e.to_string())?;
        let launcher = Launcher::this_program(directory.path()).map_err(|e| e.to_string())?;
        let mut execution = bridge::open(
            &launcher,
            &self.archive,
            &self.experiment.sha256,
            &self.binding,
            self.experiment.initial.parameters.clone(),
            &BUDGET,
            cancel.clone(),
            directory.path(),
        )?;
        let capture = execution.domain.capture().clone();
        let record = execution.domain.records_recipe();
        let trace = self
            .reference
            .compare(&mut execution.domain, || cancel.is_cancelled())?;
        let verdict = Verdict::of(&trace)?;
        let replay = if record {
            let file = &execution.run.recipe;
            if std::fs::metadata(file).map_err(|e| e.to_string())?.len() > 8 * 1024 * 1024 {
                return Err("Replay exceeds 8 MiB. Shorten the experiment.".into());
            }
            Some(std::fs::read_to_string(file).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let result = Report {
            versions: Versions::current(),
            experiment: self.experiment,
            trace,
            version: execution.version,
            library: execution.run.binary,
            platform: execution.run.platform,
            library_digest: execution.run.binary_digest,
            capture,
            log: std::mem::take(&mut *execution.messages.lock().unwrap_or_else(|e| e.into_inner())),
            replay,
            verdict,
        };
        result.verify()?;
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Sequence {
    Single,
    Rates,
    Both,
}
impl Sequence {
    pub(super) fn read(s: &str) -> Result<Self, String> {
        match s {
            "single" => Ok(Self::Single),
            "rates" => Ok(Self::Rates),
            "both" => Ok(Self::Both),
            _ => Err("Choose single, rates or both".into()),
        }
    }
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Rates => "rates",
            Self::Both => "both",
        }
    }
    pub(super) fn settings(self, settings: &Settings) -> Result<Vec<Settings>, String> {
        match self {
            Self::Single => Ok(vec![settings.clone()]),
            Self::Both => {
                if settings.switch_off_ms.is_some() || settings.source.recording.is_some() {
                    return Err("Choose ideal inputs and leave Switch off ms empty for the held and 350 ms series.".into());
                }
                let mut runs = Self::Rates.settings(settings)?;
                runs.extend(Self::Rates.settings(&Settings {
                    switch_off_ms: Some(350),
                    ..settings.clone()
                })?);
                Ok(runs)
            }
            Self::Rates => {
                if settings.interval_ms != 100 {
                    return Err("Begin the interval series at 100 ms".into());
                }
                Ok([100, 50, 25]
                    .into_iter()
                    .map(|interval_ms| Settings {
                        interval_ms,
                        ..settings.clone()
                    })
                    .collect())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub sequence: Sequence,
    pub runs: Vec<Experiment>,
}
impl Plan {
    pub(super) fn first(&self) -> Result<&Experiment, String> {
        let first = self.runs.first().ok_or("Missing comparison plan")?;
        let requested = self.sequence.settings(&first.settings)?;
        if self.runs.len() != requested.len()
            || self.runs.iter().zip(&requested).any(|(e, a)| {
                e.settings != *a
                    || e.initial != first.initial
                    || e.sha256 != first.sha256
                    || e.map != first.map
                    || e.authority != first.authority
                    || e.platform != first.platform
                    || e.ports != first.ports
                    || e.model != first.model
                    || e.revision != first.revision
                    || e.terms != first.terms
            })
        {
            return Err("The recorded series does not cover the planned inputs".into());
        }
        Ok(first)
    }
    pub(super) fn text(&self) -> Result<String, String> {
        let first = self.first()?;
        let steps = self
            .runs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let off = r
                    .settings
                    .switch_off_ms
                    .map(|ms| format!("off at {ms} ms"))
                    .unwrap_or_else(|| "held".into());
                format!(
                    "{} · {} ms · {off} · {} points",
                    i + 1,
                    r.settings.interval_ms,
                    r.schedule_ms.len()
                )
            })
            .collect::<Vec<_>>()
            .join(" | ");
        Ok(format!("{}\n{steps}", first.text()))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Series {
    pub sequence: Sequence,
    pub runs: Vec<Report>,
    repeat: Option<Repetition>,
}
impl Series {
    pub(super) fn verify(&self) -> Result<Plan, String> {
        let plan = Plan {
            sequence: self.sequence,
            runs: self.runs.iter().map(|r| r.experiment.clone()).collect(),
        };
        plan.first()?;
        let first = &self.runs[0];
        for r in &self.runs {
            r.verify()?;
            if r.versions != first.versions
                || r.library != first.library
                || r.library_digest != first.library_digest
                || r.version != first.version
            {
                return Err("The model binary or interface changed within this series".into());
            }
        }
        if let Some(repeat) = &self.repeat {
            repeat.verify(&self.runs)?;
        }
        Ok(plan)
    }
    pub(super) fn producer(&self) -> Result<&str, String> {
        self.repeat
            .as_ref()
            .map(|repeat| &repeat.runs)
            .unwrap_or(&self.runs)
            .first()
            .map(|r| r.versions.producer.as_str())
            .ok_or_else(|| "No solver recorded".into())
    }
    pub(super) fn current(&self) -> bool {
        let expected = Versions::current();
        self.runs.iter().all(|r| r.versions == expected)
            && self
                .repeat
                .as_ref()
                .is_none_or(|a| a.runs.iter().all(|r| r.versions == expected))
    }
    pub(super) fn accepted(&self) -> bool {
        self.runs
            .iter()
            .all(|r| r.verdict.series_pass && r.verdict.final_pass)
            && self.repeat.as_ref().is_none_or(Repetition::accepted)
    }
    pub(super) fn select(&self, index: usize, repeated: bool) -> Result<&Report, String> {
        let reports = if repeated {
            &self
                .repeat
                .as_ref()
                .ok_or("Authorize a repeat to compare with the first run")?
                .runs
        } else {
            &self.runs
        };
        reports
            .get(index)
            .ok_or_else(|| format!("Choose a comparison run from 1 to {}", reports.len()))
    }
    pub(super) fn repeat_text(&self) -> String {
        self.repeat
            .as_ref()
            .map(Repetition::text)
            .unwrap_or_else(|| "No repeat recorded".into())
    }
    pub(super) fn summary(&self) -> String {
        self.runs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let p = r.trace.points.last().expect("verified trace");
                format!(
                    "{} · {} ms · {} · {:.6} J · native {:.9} K · FMU {:.9} K · final {}",
                    i + 1,
                    r.experiment.settings.interval_ms,
                    r.experiment
                        .settings
                        .switch_off_ms
                        .map_or_else(|| "held".to_string(), |v| format!("off at {v} ms")),
                    p.dissipated_j,
                    p.native_k,
                    p.external_k.expect("verified temperature"),
                    if r.verdict.final_pass {
                        "passed"
                    } else {
                        "outside tolerance"
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub(super) struct Batch {
    pub plan: Plan,
    pub key: Key,
    pub runs: Vec<Trial>,
    pub baseline: Option<Series>,
}
impl Batch {
    pub(super) fn run(self, inputs: Inputs, cancel: Arc<Cancel>) -> Result<Generated, String> {
        let mut runs = Vec::new();
        for trial in self.runs {
            if cancel.is_cancelled() {
                return Err("Cancelled before the next comparison".into());
            }
            runs.push(trial.run(cancel.clone())?);
        }
        let series = if let Some(mut original) = self.baseline {
            original.repeat = Some(Repetition::compare(&original.runs, runs)?);
            original
        } else {
            Series {
                sequence: self.plan.sequence,
                runs,
                repeat: None,
            }
        };
        if series.verify()? != self.plan {
            return Err("The executed series differs from the recorded plan".into());
        }
        self.key.produce(inputs, PRODUCER, series, vec![])
    }
}

#[cfg(test)]
mod tests;
