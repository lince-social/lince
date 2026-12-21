//! Fault trials on the instruments (Ailuros 13, "Inject an open, short or component drift into a
//! trial. Preserve the working design. Mark incomplete captures, cancellation, missed convergence
//! and unsupported models separately. Allow an accepted component change only after checking the
//! base revision again.").
//!
//! | Sentence | Where |
//! | --- | --- |
//! | Inject an open, short or component drift | [`Trial::inject`]: a part of the sheet or a source of the instruments, failed open (an ideal 0 A element in its place), failed short (an ideal 0 V element in its place) or drifted by a stated percentage of its value (a trial-only override of `lince-network-instruments`); [`prepare`] builds the instruments on the design as it stands and applies the faults to a copy of the solved circuit |
//! | Into a trial | [`Work::run`]: the instruments' experiment, probes, assertions, stimuli, clock, tolerances and scope run on the faulted circuit, then the same experiment on the working circuit for comparison, both cancellable |
//! | Preserve the working design | The faults live in their own recipe ([`trial_path`]) and the faulted circuit only in the run: no sheet byte, instrument recipe or instrument result changes; the working run is kept beside the trial's ([`TrialRecord::working`]) |
//! | Mark … separately | [`Mark`]: an unsupported model on the solved circuit (nothing solved), a cancellation and when, a missed convergence with the solver's reason and the design check of the faulted circuit, a step limit, and a record or capture that ended before what was asked of it — each said apart and never folded into another or into a failed assertion |
//! | Accept a component change only after checking the base revision again | [`accept`]: only a passed trial with one drift on a sheet part proposes a change; accepting rebuilds the instruments on the design as it stands, runs the drifted value as the one candidate fenced on the revision the trial ran on (`Experiment::adopt` refuses a moved revision as stale), refuses a changed recipe, and only then writes the value into the sheet field that states it |
//!
//! In the Castle: `Inject open`, `Inject short`, `Inject drift` (with `Trial part` and `Drift
//! percent`), `Clear faults`, `Run trial`, `Cancel trial` and `Accept drift` ([`controls`]); the
//! values `Trial setup`, `Trial results` and `Trial marks` ([`values`]).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lince_ailuros_package::Role;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;
use lince_network_instruments::diagnosis::{self, Reason, Severity};
use lince_network_instruments::experiment::{
    Experiment, Override, Parameter, Refusal, Results, Revision, RevisionId, Stop, Sweep, Verdict,
};
use lince_network_instruments::{Fault, Phase, Setup};
use lince_network_solver::{ElementId, Model};
use serde::{Deserialize, Serialize};

use super::instruments::{
    self, AUTHORITY, Instruments, RunRecord, ScopeRecord, parameter_of, phase_word, recipe_path,
    run_records, scope_record, time,
};
use super::selected::{PRODUCER, Sheet, finish, part_property_edit, part_value_edit};
use crate::driver::ailuros_project::Shared;

/// The schema of a saved trial.
pub const SCHEMA: &str = "ailuros.circuit-trial/1";
/// The schema of a kept trial result.
pub const RECORD_SCHEMA: &str = "ailuros.circuit-trial-results/2";

/// The trial of the instruments `id`: its faults, a project source.
pub fn trial_path(id: &str) -> String {
    format!("experiments/{id}.trial.json")
}

/// The faulted experiment as `lince-network-instruments` saves it, derived.
pub fn trial_experiment_path(id: &str) -> String {
    format!("experiments/{id}.trial.experiment.txt")
}

/// The trial's kept result, derived.
pub fn trial_results_path(id: &str) -> String {
    format!("experiments/{id}.trial.results.json")
}

/// One fault, on a part of the sheet or a source of the instruments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "fault", rename_all = "lowercase")]
pub enum Injection {
    /// The part fails open: an ideal 0 A element stands in its place.
    Open { part: String },
    /// The part fails short: an ideal 0 V element stands in its place.
    Short { part: String },
    /// The part's value moves by `percent` of itself, for the trial only.
    Drift { part: String, percent: f64 },
}

impl Injection {
    pub fn part(&self) -> &str {
        match self {
            Injection::Open { part } | Injection::Short { part } | Injection::Drift { part, .. } => {
                part
            }
        }
    }

    fn line(&self) -> String {
        match self {
            Injection::Open { part } => format!("{part} open"),
            Injection::Short { part } => format!("{part} shorted"),
            Injection::Drift { part, percent } => format!("{part} drifted {percent:+} %"),
        }
    }
}

/// The faults one trial injects into the instruments of the same id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// The instruments it runs.
    pub instruments: String,
    pub faults: Vec<Injection>,
}

impl Trial {
    pub fn new(instruments: &str) -> Trial {
        Trial {
            schema: SCHEMA.to_owned(),
            instruments: instruments.to_owned(),
            faults: Vec::new(),
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| format!("the trial could not be written: {e}"))
    }

    pub fn read(bytes: &[u8]) -> Result<Trial, String> {
        let trial: Trial =
            serde_json::from_slice(bytes).map_err(|e| format!("the trial cannot be read: {e}"))?;
        if trial.schema != SCHEMA {
            return Err(format!("the trial is {}, not {SCHEMA}", trial.schema));
        }
        Ok(trial)
    }

    /// Add a fault: `open`, `short` or `drift` (with `drift` typed as `10 %` or `-5 %`) on
    /// `part`, a placed part of `sheet` or a source of `setup`. A part takes one fault.
    pub fn inject(
        &mut self,
        sheet: &Sheet,
        setup: &Instruments,
        kind: &str,
        part: &str,
        drift: &str,
    ) -> Result<String, String> {
        let part = part.trim();
        if part.is_empty() {
            return Err("type the part to fault in Trial part".to_owned());
        }
        let on_sheet = !sheet.hierarchy.by_reference(part).is_empty();
        let a_source = setup.sources.iter().any(|s| s.name == part);
        if !on_sheet && !a_source {
            return Err(format!(
                "{part} is neither placed on {} nor a source of these instruments",
                sheet.path
            ));
        }
        if self.faults.iter().any(|f| f.part() == part) {
            return Err(format!("{part} already carries a fault; a part takes one"));
        }
        let fault = match kind {
            "open" => Injection::Open {
                part: part.to_owned(),
            },
            "short" => Injection::Short {
                part: part.to_owned(),
            },
            "drift" => Injection::Drift {
                part: part.to_owned(),
                percent: percent(drift)?,
            },
            other => return Err(format!("{other:?} is not a fault: open, short or drift")),
        };
        let said = fault.line();
        self.faults.push(fault);
        Ok(format!("{said} in the trial · the sheet is unchanged"))
    }

    pub fn lines(&self) -> Vec<String> {
        if self.faults.is_empty() {
            return vec!["no faults · inject an open, a short or a drift".to_owned()];
        }
        self.faults.iter().map(Injection::line).collect()
    }
}

/// A drift as typed: a finite percentage above −100 %, with its sign, such as `10 %` or `-5 %`.
fn percent(text: &str) -> Result<f64, String> {
    let bare = text.trim().trim_end_matches('%').trim();
    let p: f64 = bare
        .parse()
        .map_err(|_| format!("{text:?} is not a drift: type a percentage such as 10 % or -5 %"))?;
    if !p.is_finite() || p <= -100. || p == 0. {
        return Err(format!(
            "a drift of {p} % leaves no value or the same one: type one above -100 % and not 0"
        ));
    }
    Ok(p)
}

/// Why a trial says less than it was asked, each reason apart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mark", rename_all = "kebab-case")]
pub enum Mark {
    /// Parts with no model on the solved circuit, at their pins: nothing was solved. Or
    /// observations the trial circuit cannot answer.
    Unsupported {
        parts: Vec<String>,
        observations: Vec<String>,
    },
    /// The builder cancelled the trial at this simulated time: what it recorded before stays, and
    /// nothing in it passes.
    Cancelled { at_ns: u64 },
    /// The solver could not solve the trial circuit: when (if it started), why, and what the
    /// design check finds in the faulted circuit.
    Unconverged {
        at_ns: Option<u64>,
        why: Vec<String>,
        findings: Vec<String>,
    },
    /// The run reached its step limit at this simulated time.
    Budget { at_ns: u64 },
    /// A record that ended before what was asked of it, with no cancellation, solver stop or
    /// step limit to blame: the scope's phase, and the assertions left undecided.
    Incomplete {
        scope: Option<String>,
        assertions: Vec<String>,
    },
}

impl Mark {
    pub fn word(&self) -> &'static str {
        match self {
            Mark::Unsupported { .. } => "unsupported model",
            Mark::Cancelled { .. } => "cancelled",
            Mark::Unconverged { .. } => "missed convergence",
            Mark::Budget { .. } => "step limit",
            Mark::Incomplete { .. } => "incomplete capture",
        }
    }

    pub fn line(&self) -> String {
        fn joined(v: &[String]) -> String {
            v.join("; ")
        }
        match self {
            Mark::Unsupported {
                parts,
                observations,
            } => {
                let mut out = Vec::new();
                if !parts.is_empty() {
                    out.push(format!("nothing was solved: {}", joined(parts)));
                }
                if !observations.is_empty() {
                    out.push(format!(
                        "the trial circuit cannot answer {}",
                        joined(observations)
                    ));
                }
                format!("unsupported model · {}", out.join(" · "))
            }
            Mark::Cancelled { at_ns } => format!(
                "cancelled at {} · what was recorded before it stays; nothing in it passes",
                time(*at_ns)
            ),
            Mark::Unconverged {
                at_ns,
                why,
                findings,
            } => format!(
                "missed convergence{} · {}{}",
                at_ns.map_or_else(String::new, |t| format!(" at {}", time(t))),
                joined(why),
                if findings.is_empty() {
                    String::new()
                } else {
                    format!(" · the faulted circuit: {}", joined(findings))
                }
            ),
            Mark::Budget { at_ns } => {
                format!("step limit reached at {}; the rest is unchecked", time(*at_ns))
            }
            Mark::Incomplete { scope, assertions } => {
                let mut out = Vec::new();
                if let Some(phase) = scope {
                    out.push(format!("the scope is {phase}"));
                }
                if !assertions.is_empty() {
                    out.push(format!(
                        "the record ended before {}",
                        joined(assertions)
                    ));
                }
                format!("incomplete capture · {}", out.join(" · "))
            }
        }
    }
}

/// A drift a passed trial proposes as a component change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acceptable {
    pub part: String,
    /// The parameter's word in `lince-network-instruments`.
    pub parameter: String,
    pub from: f64,
    pub to: f64,
    pub unit: String,
}

/// A trial kept with everything it answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialRecord {
    /// Always [`RECORD_SCHEMA`].
    pub schema: String,
    pub id: String,
    pub sheet: String,
    pub sheet_digest: String,
    /// The instruments' recipe and the trial's, as they ran.
    pub recipe_digest: String,
    pub trial_digest: String,
    /// The working circuit: the base revision the trial ran on.
    pub base_revision: u64,
    pub base_fingerprint: String,
    /// The faulted circuit.
    pub trial_fingerprint: Option<String>,
    /// The faulted experiment's results; `None` when nothing ran.
    pub digest: Option<String>,
    /// Each fault as it entered the circuit.
    pub faults: Vec<String>,
    pub marks: Vec<Mark>,
    /// The faulted runs, and the working runs of the same experiment beside them.
    pub runs: Vec<RunRecord>,
    pub working: Vec<RunRecord>,
    /// The component change it proposes, or why it proposes none.
    pub acceptance: Result<Acceptable, String>,
}

impl TrialRecord {
    /// Why this record no longer answers the project, or `None` while it does.
    pub fn stale(&self, session: &Session) -> Option<String> {
        let now = Sheet::of(session).map(|s| s.digest).ok();
        if now.as_deref() != Some(self.sheet_digest.as_str()) {
            return Some("stale: the design changed since the trial ran".to_owned());
        }
        if digest_of(session, &recipe_path(&self.id)).ok() != Some(self.recipe_digest.clone()) {
            return Some("stale: the instruments changed since the trial ran".to_owned());
        }
        if digest_of(session, &trial_path(&self.id)).ok() != Some(self.trial_digest.clone()) {
            return Some("stale: the faults changed since the trial ran".to_owned());
        }
        None
    }

    /// The faulted runs against the working ones, and what the trial proposes.
    pub fn results_line(&self) -> String {
        let mut out = vec![format!(
            "base revision {} ({}) · {}{}",
            self.base_revision,
            self.base_fingerprint,
            self.faults.join("; "),
            self.trial_fingerprint
                .as_ref()
                .map_or_else(String::new, |f| format!(" · faulted circuit {f}"))
        )];
        if self.runs.is_empty() {
            out.push("nothing ran".to_owned());
        }
        for (i, run) in self.runs.iter().enumerate() {
            let passed = run.verdicts.iter().filter(|v| v.word == "pass").count();
            let working = self.working.get(i);
            let readings: Vec<String> = run
                .end
                .iter()
                .map(|r| {
                    let was = working
                        .and_then(|w| w.end.iter().find(|x| x.probe == r.probe))
                        .map_or_else(String::new, |x| {
                            format!(" (working {:.6} {})", x.value, x.unit)
                        });
                    format!("{} {:.6} {}{was}", r.probe, r.value, r.unit)
                })
                .collect();
            let verdicts: Vec<String> = run
                .verdicts
                .iter()
                .map(|v| format!("{}: {}", v.assertion, v.word))
                .collect();
            out.push(format!(
                "{}{passed} of {} assertions passed{} · at the end {}{}",
                run.candidate
                    .map_or_else(String::new, |c| format!("swept to {c}: ")),
                run.verdicts.len(),
                if run.passed { "" } else { ", not passed" },
                if readings.is_empty() {
                    "nothing".to_owned()
                } else {
                    readings.join(", ")
                },
                if verdicts.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", verdicts.join("; "))
                }
            ));
        }
        out.push(match &self.acceptance {
            Ok(a) => format!(
                "proposes {} {} {} → {} {} · press Accept drift",
                a.part, a.parameter, a.from, a.to, a.unit
            ),
            Err(why) => format!("no change to accept: {why}"),
        });
        out.join(" · ")
    }

    /// Each mark in its own words, or that there is none.
    pub fn marks_line(&self) -> String {
        if self.marks.is_empty() {
            return "unmarked: the trial ran to its stop time, solved, and every record is whole"
                .to_owned();
        }
        self.marks
            .iter()
            .map(Mark::line)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// A source's digest as the session holds it.
fn digest_of(session: &Session, path: &str) -> Result<String, String> {
    session
        .sources()
        .get(path)
        .map(|s| s.digest.clone())
        .ok_or_else(|| format!("{path} is not in this project"))
}

/// The saved trial of the instruments `id`, or a new one with no faults.
pub fn open(session: &Session, id: &str) -> Result<Trial, String> {
    match session.bytes_of(&trial_path(id)) {
        Some(bytes) => Trial::read(bytes),
        None => Ok(Trial::new(id)),
    }
}

/// Stage the trial as a project source.
pub fn save(session: &mut Session, trial: &Trial) -> Result<(), String> {
    session
        .stage_source(&trial_path(&trial.instruments), trial.to_bytes()?, Role::Source)
        .map_err(|e| e.to_string())
}

/// The kept trial result, if any.
pub fn record(session: &Session, id: &str) -> Result<Option<TrialRecord>, String> {
    let Some(bytes) = session.bytes_of(&trial_results_path(id)) else {
        return Ok(None);
    };
    let read: TrialRecord = serde_json::from_slice(bytes)
        .map_err(|e| format!("{} could not be read: {e}", trial_results_path(id)))?;
    if read.schema != RECORD_SCHEMA {
        return Err(format!("the trial results are {}, not {RECORD_SCHEMA}", read.schema));
    }
    Ok(Some(read))
}

/// A drift as it entered the trial.
struct Drifted {
    part: String,
    parameter: Parameter,
    from: f64,
    to: f64,
}

/// What runs off the Content thread: the working circuit and the faulted one, each with the
/// instruments' experiment, and the scope's setup.
pub struct Work {
    pub base: Revision,
    pub faulted: Revision,
    pub working: Experiment,
    pub trial: Experiment,
    pub scope: Option<Setup>,
}

/// What the runs answered.
pub struct Outcome {
    pub trial: Result<Results, Refusal>,
    pub working: Result<Results, Refusal>,
    /// In faulted run order. Retain the measured channels, never all the raw buffers.
    pub captures: Result<Vec<(Phase, ScopeRecord)>, String>,
    pub cancelled_at: Option<u64>,
}

impl Work {
    /// The faulted experiment, its scope, then the working experiment, each asking `cancel`
    /// once per sample period and stopping where it first says so.
    pub fn run(&self, cancel: &dyn Fn() -> bool) -> Outcome {
        let cancelled_at = std::cell::Cell::new(None);
        let stop = |at| {
            if cancelled_at.get().is_some() {
                return true;
            }
            if cancel() {
                cancelled_at.set(Some(at));
                return true;
            }
            false
        };
        let trial = self.trial.run_cancellable(&self.faulted, &stop);
        let captures = (|| {
            let mut captures = Vec::new();
            if let (Some(setup), Ok(results)) = (&self.scope, &trial) {
                for index in 0..results.runs.len() {
                    if cancelled_at.get().is_some() {
                        break;
                    }
                    let circuit = self
                        .trial
                        .replay_candidate(&self.faulted, results, index)
                        .map_err(|e| e.to_string())?;
                    let probes = &self.trial.probes;
                    let capture =
                        instruments::scope(circuit, &self.trial, probes, setup, Some(&stop))?;
                    captures.push((capture.phase(), scope_record(&capture, probes)));
                }
            }
            Ok(captures)
        })();
        let working = self.working.run_cancellable(&self.base, &stop);
        Outcome {
            trial,
            working,
            captures,
            cancelled_at: cancelled_at.get(),
        }
    }
}

/// What stays on the Content thread while the trial runs.
pub struct Landing {
    record: TrialRecord,
    setup: Instruments,
    trial: Trial,
    drift: Option<Drifted>,
    findings: Vec<String>,
}

/// A trial ready to run, or kept already because an unsupported model leaves nothing to solve.
pub enum Ready {
    Run(Box<(Work, Landing)>),
    Unsupported(Box<TrialRecord>),
}

/// The model parameter a drift moves: the part's value.
fn valued(model: Model) -> Option<Parameter> {
    [
        Parameter::Ohms,
        Parameter::Farads,
        Parameter::Henries,
        Parameter::Volts,
        Parameter::Amps,
    ]
    .into_iter()
    .find(|p| p.get(model).is_some())
}

/// The trial of the instruments `id` on the design as it stands: the instruments built, the
/// faults applied to a copy of the solved circuit, the sheet untouched.
pub fn prepare(session: &Session, id: &str) -> Result<Ready, String> {
    let trial = open(session, id)?;
    if trial.faults.is_empty() {
        return Err("inject an open, a short or a drift first".to_owned());
    }
    let setup = instruments::open(session, id)?;
    let sheet = Sheet::of(session)?;
    let mut record = TrialRecord {
        schema: RECORD_SCHEMA.to_owned(),
        id: id.to_owned(),
        sheet: sheet.path.clone(),
        sheet_digest: sheet.digest.clone(),
        recipe_digest: digest_of(session, &recipe_path(id))?,
        trial_digest: digest_of(session, &trial_path(id))?,
        base_revision: 0,
        base_fingerprint: String::new(),
        trial_fingerprint: None,
        digest: None,
        faults: trial.faults.iter().map(Injection::line).collect(),
        marks: Vec::new(),
        runs: Vec::new(),
        working: Vec::new(),
        acceptance: Err("nothing ran".to_owned()),
    };
    let built = match setup.assemble(&sheet)? {
        Ok(built) => built,
        Err(compiled) => {
            // A part with no model on the solved circuit: nothing is solved, and it is said.
            let parts: Vec<String> = compiled
                .checked
                .unsupported
                .iter()
                .map(|u| u.line(&sheet))
                .filter(|line| compiled.unsolved.iter().any(|u| u.starts_with(line.as_str())))
                .collect();
            if parts.is_empty() {
                return Err(format!("nothing is solved: {}", compiled.unsolved.join("; ")));
            }
            record.marks.push(Mark::Unsupported {
                parts,
                observations: Vec::new(),
            });
            record.acceptance = Err("nothing was solved".to_owned());
            return Ok(Ready::Unsupported(Box::new(record)));
        }
    };
    let base_id = built.revision.id();
    record.base_revision = base_id.revision;
    record.base_fingerprint = format!("{:016x}", base_id.fingerprint);

    let name = |id: ElementId| -> String {
        if let Some((n, _)) = built.sources.iter().find(|(_, e)| *e == id) {
            return n.clone();
        }
        built
            .compiled
            .checked
            .map
            .part_of(id)
            .map_or_else(|| format!("element {id}"), |p| p.reference.clone())
    };
    let experiment = &built.experiment;
    let driven = |element: ElementId| {
        experiment.overrides.iter().any(|o| o.element == element)
            || experiment.timeline.iter().any(|c| c.element == element)
            || experiment.sweep.as_ref().is_some_and(|s| s.element == element)
    };
    let mut faulted = built.revision.clone();
    let mut overrides = Vec::new();
    let mut said = Vec::new();
    let mut drift = None;
    let mut seen = BTreeSet::new();
    for fault in &trial.faults {
        let part = fault.part();
        if !seen.insert(part.to_owned()) {
            return Err(format!("{part} carries two faults; a part takes one"));
        }
        let element = built.target(part)?;
        if driven(element) {
            return Err(format!(
                "a stimulus or the sweep of these instruments drives {part}; a trial faults a \
                 part nothing else changes"
            ));
        }
        let e = faulted
            .elements
            .iter_mut()
            .find(|e| e.id == element)
            .ok_or_else(|| format!("{part} is not on the solved circuit"))?;
        match fault {
            Injection::Open { .. } => {
                e.model = Model::Current { amps: 0. };
                said.push(format!("{part} open: an ideal 0 A element in its place"));
            }
            Injection::Short { .. } => {
                e.model = Model::Voltage { volts: 0. };
                said.push(format!("{part} shorted: an ideal 0 V element in its place"));
            }
            Injection::Drift { percent, .. } => {
                let parameter =
                    valued(e.model).ok_or_else(|| format!("{part} has no value to drift"))?;
                let from = parameter
                    .get(e.model)
                    .ok_or_else(|| format!("{part} has no value to drift"))?;
                let to = from * (100. + percent) / 100.;
                if !parameter.admissible(to) {
                    return Err(format!(
                        "{part} drifted {percent:+} % is {to} {}, outside its model's domain",
                        parameter.unit()
                    ));
                }
                overrides.push(Override {
                    element,
                    parameter,
                    value: to,
                });
                said.push(format!(
                    "{part} drifted {percent:+} %: {from} {unit} to {to} {unit}",
                    unit = parameter.unit()
                ));
                drift = Some(Drifted {
                    part: part.to_owned(),
                    parameter,
                    from,
                    to,
                });
            }
        }
    }
    record.faults = said;
    record.trial_fingerprint = Some(format!("{:016x}", faulted.id().fingerprint));

    // What the design check finds in the faulted circuit, said if the solver cannot solve it.
    let circuit = diagnosis::Circuit {
        authority: AUTHORITY,
        parts: faulted
            .elements
            .iter()
            .map(|e| diagnosis::Part::native(e.id, &name(e.id), e.a, e.b, e.model))
            .collect(),
        references: vec![faulted.reference],
    };
    let findings = diagnosis::check(&circuit)
        .into_iter()
        .filter(|f| f.severity() == Severity::Error)
        .map(|f| format!("{} · {}", f.kind.title(), f.text))
        .collect();

    let mut faulted_experiment = experiment.on(&faulted);
    faulted_experiment.name = format!(
        "{} with {}",
        experiment.name,
        trial
            .faults
            .iter()
            .map(Injection::line)
            .collect::<Vec<_>>()
            .join(", ")
    );
    faulted_experiment.overrides.extend(overrides);
    let work = Work {
        base: built.revision.clone(),
        faulted,
        working: experiment.clone(),
        trial: faulted_experiment,
        scope: built.scope.clone(),
    };
    Ok(Ready::Run(Box::new((
        work,
        Landing {
            record,
            setup,
            trial,
            drift,
            findings,
        },
    ))))
}

/// The marks the outcome earns, each reason apart.
fn marks(
    setup: &Instruments,
    results: &Results,
    captures: &[(Phase, ScopeRecord)],
    mut cancelled: Option<u64>,
    findings: &[String],
) -> Result<Vec<Mark>, String> {
    let assertion =
        |i: usize| setup.assertion(i).unwrap_or_else(|| format!("assertion {i}"));
    let swept = |c: Option<f64>| c.map_or_else(String::new, |c| format!("swept to {c}: "));
    let mut unconverged: Option<(Option<u64>, Vec<String>)> = None;
    let mut budget = None;
    let mut unanswered = BTreeSet::new();
    let mut undecided = BTreeSet::new();
    for run in &results.runs {
        match run.stop {
            Some(Stop::Cancelled { at_ns }) => cancelled = Some(at_ns),
            Some(Stop::Refused(Fault::Solver(e))) => {
                let at = run.budget.simulated_ns;
                let entry = unconverged.get_or_insert((Some(at), Vec::new()));
                entry.0 = entry.0.map(|t| t.min(at));
                entry
                    .1
                    .push(format!("{}{}", swept(run.candidate), Reason::of(e).explain()));
            }
            Some(Stop::Refused(other)) => {
                return Err(format!("the trial's bench refused it: {other}"));
            }
            Some(Stop::Budget) => {
                budget = Some(budget.map_or(run.budget.simulated_ns, |t: u64| {
                    t.min(run.budget.simulated_ns)
                }));
            }
            None => {}
        }
        for (i, v) in run.verdicts.iter().enumerate() {
            match v {
                Verdict::Unsupported => {
                    unanswered.insert(i);
                }
                // Undecided because the record ended early, with nothing else to blame.
                Verdict::Incomplete if run.stop.is_none() => {
                    undecided.insert(i);
                }
                _ => {}
            }
        }
    }
    let mut incomplete = Vec::new();
    for (run, (phase, _)) in results.runs.iter().zip(captures) {
        match *phase {
            Phase::Done => {}
            Phase::Failed(e) => {
                let entry = unconverged.get_or_insert((None, Vec::new()));
                entry.1.push(format!(
                    "{}the scope: {}",
                    swept(run.candidate),
                    Reason::of(e).explain()
                ));
            }
            phase if cancelled.is_none() => {
                incomplete.push(format!("{}{}", swept(run.candidate), phase_word(phase)));
            }
            _ => {}
        }
    }
    let scope = (!incomplete.is_empty()).then(|| incomplete.join(" · "));
    let mut out = Vec::new();
    if !unanswered.is_empty() {
        out.push(Mark::Unsupported {
            parts: Vec::new(),
            observations: unanswered.into_iter().map(assertion).collect(),
        });
    }
    if let Some(at_ns) = cancelled {
        out.push(Mark::Cancelled { at_ns });
    }
    if let Some((at_ns, why)) = unconverged {
        out.push(Mark::Unconverged {
            at_ns,
            why,
            findings: findings.to_vec(),
        });
    }
    if let Some(at_ns) = budget {
        out.push(Mark::Budget { at_ns });
    }
    if scope.is_some() || !undecided.is_empty() {
        out.push(Mark::Incomplete {
            scope,
            assertions: undecided.into_iter().map(assertion).collect(),
        });
    }
    Ok(out)
}

/// Keep the record (and the faulted experiment as it saved itself, when it ran), both derived
/// from the trial, the instruments and every sheet the design is read from.
fn keep(session: &mut Session, record: &TrialRecord, saved: Option<String>) -> Result<(), String> {
    let sheet = Sheet::of(session)?;
    let mut inputs = vec![trial_path(&record.id), recipe_path(&record.id)];
    inputs.extend(sheet.members());
    if let Some(text) = saved {
        session
            .stage_derived(
                &trial_experiment_path(&record.id),
                text.into_bytes(),
                inputs.clone(),
                PRODUCER.to_owned(),
            )
            .map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(record)
        .map_err(|e| format!("the trial results could not be written: {e}"))?;
    session
        .stage_derived(
            &trial_results_path(&record.id),
            bytes,
            inputs,
            PRODUCER.to_owned(),
        )
        .map_err(|e| e.to_string())
}

/// Keep what the runs answered, if the design, the instruments and the faults are still what
/// the trial ran on; otherwise nothing is kept.
pub fn land(
    session: &mut Session,
    work: Work,
    landing: Landing,
    outcome: Outcome,
) -> Result<TrialRecord, String> {
    let Landing {
        mut record,
        setup,
        trial,
        drift,
        findings,
    } = landing;
    let sheet = Sheet::of(session)?;
    if sheet.digest != record.sheet_digest
        || digest_of(session, &recipe_path(&record.id))? != record.recipe_digest
        || digest_of(session, &trial_path(&record.id))? != record.trial_digest
    {
        return Err(
            "superseded: the design, the instruments or the faults changed while the trial ran; \
             nothing was kept from it, run it again"
                .to_owned(),
        );
    }
    let mut experiment = work.trial;
    let captures = outcome
        .captures
        .map_err(|why| format!("the trial's scope was refused: {why}"))?;
    let saved = match &outcome.trial {
        Err(Refusal::Circuit(e)) => {
            record.marks.push(Mark::Unconverged {
                at_ns: None,
                why: vec![Reason::of(*e).explain()],
                findings,
            });
            record.acceptance = Err("the trial circuit was not solved".to_owned());
            None
        }
        Err(other) => return Err(format!("the trial was refused: {other}")),
        Ok(results) => {
            record.marks = marks(&setup, results, &captures, outcome.cancelled_at, &findings)?;
            record.runs = run_records(&setup, &experiment.probes, results);
            record.digest = Some(format!("{:016x}", results.digest()));
            if let Ok(working) = &outcome.working {
                record.working = run_records(&setup, &work.working.probes, working);
            }
            for (run, (_, summary)) in record.runs.iter_mut().zip(captures) {
                run.scope = Some(summary);
            }
            record.acceptance = acceptance(&setup, &trial, drift.as_ref(), &record, results);
            experiment.record(results);
            Some(experiment.save())
        }
    };
    keep(session, &record, saved)?;
    Ok(record)
}

/// The component change a passed trial proposes, or why there is none.
fn acceptance(
    setup: &Instruments,
    trial: &Trial,
    drift: Option<&Drifted>,
    record: &TrialRecord,
    results: &Results,
) -> Result<Acceptable, String> {
    let ([Injection::Drift { .. }], Some(d)) = (trial.faults.as_slice(), drift) else {
        return Err(
            "only a trial with one drift and no other fault proposes a component change"
                .to_owned(),
        );
    };
    if setup.sources.iter().any(|s| s.name == d.part) {
        return Err(format!(
            "{} is a source of these instruments, not a part of the sheet",
            d.part
        ));
    }
    if setup.sweep.is_some() {
        return Err("these instruments sweep a part; clear the sweep to accept a drift".to_owned());
    }
    if setup.assertions.is_empty() {
        return Err("add an assertion: a change is accepted against what it must meet".to_owned());
    }
    if !record.marks.is_empty() {
        let words: Vec<&str> = record.marks.iter().map(Mark::word).collect();
        return Err(format!("the trial is marked {}", words.join(", ")));
    }
    if !results.runs.iter().all(|r| r.passed()) {
        return Err("the drifted design does not pass every assertion".to_owned());
    }
    Ok(Acceptable {
        part: d.part.clone(),
        parameter: d.parameter.word().to_owned(),
        from: d.from,
        to: d.to,
        unit: d.parameter.unit().to_owned(),
    })
}

/// Prepare, run and keep the trial in one step, asking `cancel` once per sample period: what
/// `Run trial` does across the waiting thread, here on one.
#[cfg(test)]
pub fn run_trial(
    session: &mut Session,
    id: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<TrialRecord, String> {
    match prepare(session, id)? {
        Ready::Unsupported(record) => {
            keep(session, &record, None)?;
            Ok(*record)
        }
        Ready::Run(ready) => {
            let (work, landing) = *ready;
            let outcome = work.run(cancel);
            land(session, work, landing, outcome)
        }
    }
}

/// An accepted drift: the sheet edit that writes it, and what it says.
pub struct Accepted {
    pub edit: Edit,
    pub what: String,
    pub part: String,
    pub parameter: Parameter,
    pub to: f64,
}

/// The drift the kept trial proposes, as a sheet edit, once the base revision is checked again:
/// the instruments rebuilt on the design as it stands and the drifted value run as the one
/// candidate, fenced on the revision the trial ran on, so a moved design is refused as stale; a
/// changed recipe is refused too.
pub fn accept(session: &Session, id: &str) -> Result<Accepted, String> {
    let kept = record(session, id)?.ok_or("run the trial first")?;
    let proposed = kept
        .acceptance
        .clone()
        .map_err(|why| format!("nothing to accept: {why}"))?;
    let setup = instruments::open(session, id)?;
    let sheet = Sheet::of(session)?;
    let built = setup.build(&sheet)?;
    let base = RevisionId {
        revision: kept.base_revision,
        fingerprint: u64::from_str_radix(&kept.base_fingerprint, 16)
            .map_err(|_| "the kept trial names no readable base revision".to_owned())?,
    };
    let element = built.target(&proposed.part)?;
    let parameter = parameter_of(&proposed.parameter)?;
    let fenced = Experiment {
        circuit: base,
        sweep: Some(Sweep {
            element,
            parameter,
            values: vec![proposed.to],
        }),
        recorded: None,
        ..built.experiment.clone()
    };
    let refused = |e: Refusal| match e {
        Refusal::Stale { saved, given } => format!(
            "the design is no longer the base revision the trial ran on (revision {}, now {}); \
             run the trial again",
            saved.revision, given.revision
        ),
        Refusal::NotPassed(_) => {
            "the drifted value no longer passes every assertion on the base revision".to_owned()
        }
        other => format!("the change was refused: {other}"),
    };
    let results = fenced.run(&built.revision).map_err(refused)?;
    let adoption = fenced
        .adopt(&built.revision, &results, 0)
        .map_err(refused)?;
    if let Some(why) = kept.stale(session) {
        return Err(format!("{why}; run the trial again before accepting"));
    }
    let to = adoption.edit.to;
    let (edit, field) = value_edit(&sheet, session, &proposed.part, parameter, to)?;
    Ok(Accepted {
        edit,
        what: format!(
            "{} {} {} → {to} {} ({field})",
            proposed.part,
            parameter.word(),
            adoption.edit.from,
            parameter.unit()
        ),
        part: proposed.part,
        parameter,
        to,
    })
}

/// The edit that writes `to` into the field that states `part`'s value: its `Sim.Params` entry
/// when it has one, its `Value` otherwise.
fn value_edit(
    sheet: &Sheet,
    session: &Session,
    part: &str,
    parameter: Parameter,
    to: f64,
) -> Result<(Edit, String), String> {
    let found = sheet.hierarchy.by_reference(part);
    let [(path, uuid)] = found.as_slice() else {
        return Err(format!("{part} is not one placed part of {}", sheet.path));
    };
    let placed = sheet
        .hierarchy
        .symbol(path, uuid)
        .ok_or_else(|| format!("{part} is not placed on {}", sheet.path))?;
    let own = |key: &str| {
        placed
            .properties
            .iter()
            .find(|p| p.key == key)
            .map(|p| p.value.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let library = |key: &str| {
        sheet
            .hierarchy
            .library(path, uuid)
            .and_then(|l| l.property(key))
            .map(|p| p.value.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let key = match parameter {
        Parameter::Ohms => "r",
        Parameter::Farads => "c",
        Parameter::Henries => "l",
        Parameter::Volts | Parameter::Amps => "dc",
        Parameter::InitialVolts | Parameter::InitialAmps => {
            return Err("an initial condition is not a component value".to_owned());
        }
    };
    let text = format!("{to}");
    let device = own("Sim.Device").or_else(|| library("Sim.Device"));
    let params = own("Sim.Params").or_else(|| library("Sim.Params"));
    if device.is_some()
        && let Some(params) = params
    {
        let mut states = false;
        let rewritten: Vec<String> = params
            .split_whitespace()
            .map(|pair| match pair.split_once('=') {
                Some((k, _)) if k.eq_ignore_ascii_case(key) => {
                    states = true;
                    format!("{k}={text}")
                }
                _ => pair.to_owned(),
            })
            .collect();
        if states {
            if params.contains("${") {
                return Err(format!(
                    "{part}'s Sim.Params is written with parameters; change the parameter"
                ));
            }
            if own("Sim.Params").is_none() {
                return Err(format!(
                    "{part}'s value is stated by its library symbol's Sim.Params; change it in \
                     the library"
                ));
            }
            let field = format!("Sim.Params {key}={text}");
            return Ok((
                part_property_edit(session, part, "Sim.Params", &rewritten.join(" "))?,
                field,
            ));
        }
    }
    if own("Value").is_some_and(|v| v.contains("${")) {
        return Err(format!(
            "{part}'s value is written with a parameter; change the parameter"
        ));
    }
    Ok((part_value_edit(session, part, &text)?, format!("Value {text}")))
}

/// Whether the design as it stands solves `part` with `to`: an accepted change read back.
pub fn reads(session: &Session, id: &str, accepted: &Accepted) -> Result<(), String> {
    let setup = instruments::open(session, id)?;
    let built = setup.build(&Sheet::of(session)?)?;
    let element = built.target(&accepted.part)?;
    let found = built
        .revision
        .element(element)
        .and_then(|e| accepted.parameter.get(e.model))
        .ok_or_else(|| format!("{} has no {} now", accepted.part, accepted.parameter.word()))?;
    if (found - accepted.to).abs() > 1e-9 * accepted.to.abs() {
        return Err(format!(
            "the sheet changed but {} reads {found} {}, not {} {}",
            accepted.part,
            accepted.parameter.unit(),
            accepted.to,
            accepted.parameter.unit()
        ));
    }
    Ok(())
}

/// The trial going, if any: `Cancel trial` raises its flag.
#[derive(Default)]
struct Going {
    flag: RefCell<Option<Arc<AtomicBool>>>,
}

/// The trial controls, mounted under the instruments over the session.
pub(super) fn controls(
    w: &mut World,
    body: NodeIdx,
    item: ItemId,
    shared: &Rc<Shared>,
    notice: Signal<Arc<str>>,
    held: &Rc<instruments::Held>,
) {
    let field = |w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32| {
        look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(width)),
            name,
            initial,
            64,
        )
    };
    let row = look::wrap_row(w, body);
    let part = field(w, row, "Trial part", "", 70.);
    let drift = field(w, row, "Drift percent", "10 %", 70.);
    for (button, kind) in [
        ("Inject open", "open"),
        ("Inject short", "short"),
        ("Inject drift", "drift"),
    ] {
        let (shared, held) = (shared.clone(), held.clone());
        look::button(w, row, button, move |w| {
            let said = (|| -> Result<String, String> {
                let id = held.current().ok_or("press New instruments first")?;
                let (part, drift) = (look::field_text(w, part), look::field_text(w, drift));
                let (trial, said) = {
                    let session = shared.session.borrow();
                    let setup = instruments::open(&session, &id)?;
                    let sheet = Sheet::of(&session)?;
                    let mut trial = open(&session, &id)?;
                    let said = trial.inject(&sheet, &setup, kind, &part, &drift)?;
                    (trial, said)
                };
                save(&mut shared.session.borrow_mut(), &trial)?;
                Ok(said)
            })();
            finish(w, &shared, notice, said);
        });
    }
    {
        let (shared, held) = (shared.clone(), held.clone());
        look::button(w, row, "Clear faults", move |w| {
            let said = (|| -> Result<String, String> {
                let id = held.current().ok_or("press New instruments first")?;
                let mut trial = open(&shared.session.borrow(), &id)?;
                trial.faults.clear();
                save(&mut shared.session.borrow_mut(), &trial)?;
                Ok("faults cleared".to_owned())
            })();
            finish(w, &shared, notice, said);
        });
    }

    let row = look::wrap_row(w, body);
    let going = Rc::new(Going::default());
    {
        let (shared, held, going) = (shared.clone(), held.clone(), going.clone());
        look::button(w, row, "Run trial", move |w| {
            let Some(id) = held.current() else {
                return finish(w, &shared, notice, Err("press New instruments first".to_owned()));
            };
            if going.flag.borrow().is_some() {
                return finish(
                    w,
                    &shared,
                    notice,
                    Err("a trial is running · Cancel trial stops it".to_owned()),
                );
            }
            let ready = prepare(&shared.session.borrow(), &id);
            let (work, landing) = match ready {
                Err(why) => return finish(w, &shared, notice, Err(why)),
                Ok(Ready::Unsupported(record)) => {
                    let said = keep(&mut shared.session.borrow_mut(), &record, None)
                        .map(|()| format!("trial {id} · {}", record.marks_line()));
                    return finish(w, &shared, notice, said);
                }
                Ok(Ready::Run(ready)) => *ready,
            };
            let flag = Arc::new(AtomicBool::new(false));
            *going.flag.borrow_mut() = Some(flag.clone());
            let (landed, ended) = (shared.clone(), going.clone());
            crate::study_waiter::wait(
                w,
                move || {
                    let outcome = work.run(&|| flag.load(Ordering::Relaxed));
                    (work, outcome)
                },
                move |w, (work, outcome)| {
                    *ended.flag.borrow_mut() = None;
                    let said = land(&mut landed.session.borrow_mut(), work, landing, outcome)
                        .map(|r| {
                            format!("trial {} · {} · {}", r.id, r.marks_line(), r.results_line())
                        });
                    finish(w, &landed, notice, said);
                },
            );
            finish(
                w,
                &shared,
                notice,
                Ok("trial running · Cancel trial stops it, and what it recorded is kept marked \
                    cancelled"
                    .to_owned()),
            );
        });
    }
    {
        let (shared, going) = (shared.clone(), going.clone());
        look::button(w, row, "Cancel trial", move |w| {
            let said = match going.flag.borrow().as_ref() {
                Some(flag) => {
                    flag.store(true, Ordering::Relaxed);
                    Ok("cancelling · the trial stops at its next sample and is kept marked \
                        cancelled"
                        .to_owned())
                }
                None => Err("no trial is running".to_owned()),
            };
            finish(w, &shared, notice, said);
        });
    }
    {
        let (shared, held) = (shared.clone(), held.clone());
        look::button(w, row, "Accept drift", move |w| {
            let Some(id) = held.current() else {
                return finish(w, &shared, notice, Err("press New instruments first".to_owned()));
            };
            let accepted = accept(&shared.session.borrow(), &id);
            let castle = crate::driver::ailuros_project::view_of(w, item);
            let said = match (accepted, castle) {
                (Err(why), _) => Err(why),
                (Ok(_), None) => Err("this view is not mounted in a Castle".to_owned()),
                (Ok(accepted), Some(castle)) => {
                    let sheet_now = || Sheet::of(&shared.session.borrow()).map(|s| s.digest);
                    let before = sheet_now();
                    let what = accepted.what.clone();
                    crate::driver::ailuros_project::apply_edit(
                        w,
                        &castle,
                        &shared,
                        &what,
                        accepted.edit.clone(),
                    );
                    if sheet_now() == before {
                        Err(format!(
                            "the sheet was not changed: the Castle's notice says why ({what} was \
                             asked)"
                        ))
                    } else {
                        reads(&shared.session.borrow(), &id, &accepted).map(|()| {
                            format!(
                                "accepted {what} on the base revision the trial ran on · the \
                                 trial and the instruments' results are now stale"
                            )
                        })
                    }
                }
            };
            finish(w, &shared, notice, said);
        });
    }
}

/// The trial's values: its faults, and the kept result and marks said stale once an input moved.
pub(super) fn values(
    w: &mut World,
    body: NodeIdx,
    shared: &Rc<Shared>,
    held: &Rc<instruments::Held>,
) {
    {
        let (shared, held) = (shared.clone(), held.clone());
        crate::driver::ailuros_project::value(w, body, "Trial setup", move |w| {
            let _ = w.get(shared.turn);
            let Some(id) = held.current() else {
                return Arc::from("no instruments yet · press New instruments");
            };
            Arc::from(match open(&shared.session.borrow(), &id) {
                Ok(trial) => trial.lines().join(" · "),
                Err(why) => why,
            })
        });
    }
    let kept = |name: &'static str, line: fn(&TrialRecord) -> String| {
        let (shared, held) = (shared.clone(), held.clone());
        move |w: &mut World| -> Arc<str> {
            let _ = w.get(shared.turn);
            let Some(id) = held.current() else {
                return Arc::from("no instruments yet · press New instruments");
            };
            let session = shared.session.borrow();
            Arc::from(match record(&session, &id) {
                Err(why) => why,
                Ok(None) => format!("{name} · not run · press Run trial"),
                Ok(Some(r)) => match r.stale(&session) {
                    Some(why) => format!("{} · {why}", line(&r)),
                    None => line(&r),
                },
            })
        }
    };
    for (name, line) in [
        ("Trial results", TrialRecord::results_line as fn(&TrialRecord) -> String),
        ("Trial marks", TrialRecord::marks_line),
    ] {
        crate::driver::ailuros_project::value(w, body, name, kept(name, line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::experiment::instruments::tests::{ARCHIVE, close, draw, drawn, opened};
    use crate::driver::experiment::instruments::{keep as keep_instruments, new_instruments};
    use std::sync::atomic::AtomicUsize;

    fn apply(session: &mut Session, edit: Edit) {
        let preview = session.preview(&edit).expect("the edit previews");
        session.apply(preview).expect("the edit applies");
    }

    fn inject(session: &mut Session, id: &str, faults: &[(&str, &str, &str)]) {
        let sheet = Sheet::of(session).expect("the sheet");
        let setup = instruments::open(session, id).expect("the instruments");
        let mut trial = Trial::new(id);
        for (kind, part, drift) in faults {
            trial
                .inject(&sheet, &setup, kind, part, drift)
                .expect("the fault is injected");
        }
        save(session, &trial).expect("the trial stages");
    }

    fn sense_end(runs: &[RunRecord]) -> f64 {
        runs[0]
            .end
            .iter()
            .find(|r| r.probe == "sense")
            .expect("sense is read at the end")
            .value
    }

    /// An open, a short and a drift on the published divider, then the drift accepted only on
    /// the revision it ran on.
    ///
    /// By hand, with a 5 V source on VIN and R1 = R2 = 1 kΩ: the working SENSE is 2.5 V. R2 open
    /// leaves no current in R1, so SENSE is 5 V and R2 carries 0 A. R1 shorted puts SENSE on
    /// VIN at 5 V, and R2 carries 5 V / 1 kΩ = 5 mA. R2 drifted +10 % is 1.1 kΩ: SENSE =
    /// 5 × 1.1 / 2.1 = 2.619048 V. With R1 edited to 1.2 kΩ: 5 × 1.1 / 2.3 = 2.391304 V.
    #[test]
    fn faults_leave_the_working_design_and_a_drift_is_accepted_only_on_its_base_revision() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let sheet_bytes = session
            .bytes_of("electronics/divider.kicad_sch")
            .expect("the published sheet")
            .to_vec();
        let (id, _) = new_instruments(&mut session, "RET", "27 °C").expect("instruments at RET");
        let sheet = Sheet::of(&session).expect("the sheet");
        let mut s = instruments::open(&session, &id).expect("staged");
        s.add_source(&sheet, "VS", "VIN", "5 V").expect("a source");
        s.add_voltage_probe(&sheet, "sense", "SENSE", "", "")
            .expect("an ideal probe on SENSE");
        s.add_current_probe("r2", "R2").expect("R2's current");
        s.set_clock("10 µs", "100 µs", "", "").expect("the clock");
        s.set_tolerances("1 mV", "0 %", "20 µs").expect("tolerances");
        s.add_assertion("sense", "within 0 s to 100 µs between 2.3 V and 2.7 V")
            .expect("a range");
        instruments::save(&mut session, &s).expect("staged");
        let working = keep_instruments(&mut session, &id).expect("the working run");
        close(working.runs[0].end[0].value, 2.5, 1e-9, "working SENSE");

        // No fault yet, an unknown part, a fault twice, a driven part.
        assert!(prepare(&session, &id).is_err(), "nothing injected");
        let mut t = Trial::new(&id);
        assert!(t.inject(&sheet, &s, "open", "R9", "").is_err());
        assert!(t.inject(&sheet, &s, "melt", "R1", "").is_err());
        assert!(t.inject(&sheet, &s, "drift", "R1", "0 %").is_err());
        t.inject(&sheet, &s, "open", "R1", "").expect("R1 open");
        assert!(t.inject(&sheet, &s, "short", "R1", "").is_err(), "one fault a part");

        // R2 open.
        inject(&mut session, &id, &[("open", "R2", "")]);
        let open_r2 = run_trial(&mut session, &id, &|| false).expect("the trial runs");
        assert_eq!(open_r2.marks, Vec::<Mark>::new());
        close(sense_end(&open_r2.runs), 5., 1e-6, "SENSE with R2 open");
        close(open_r2.runs[0].end[1].value, 0., 1e-9, "no current in an open R2");
        close(sense_end(&open_r2.working), 2.5, 1e-6, "the working SENSE beside it");
        assert!(!open_r2.runs[0].passed, "5 V is outside 2.3 V to 2.7 V");
        assert!(open_r2.acceptance.is_err(), "an open is no component change");
        assert_ne!(open_r2.trial_fingerprint, Some(open_r2.base_fingerprint.clone()));

        // R1 shorted.
        inject(&mut session, &id, &[("short", "R1", "")]);
        let short_r1 = run_trial(&mut session, &id, &|| false).expect("the trial runs");
        close(sense_end(&short_r1.runs), 5., 1e-6, "SENSE with R1 shorted");
        close(short_r1.runs[0].end[1].value.abs(), 5e-3, 1e-9, "5 mA in R2");

        // The working design is untouched: the sheet, the instruments and their result.
        assert_eq!(
            session.bytes_of("electronics/divider.kicad_sch"),
            Some(sheet_bytes.as_slice())
        );
        let still = instruments::record(&session, &id).expect("readable").expect("kept");
        assert_eq!(still.stale(&session), None, "the instruments' result still answers");
        assert_eq!(still.digest, working.digest);

        // R2 drifted +10 % passes, and proposes 1 kΩ → 1.1 kΩ.
        inject(&mut session, &id, &[("drift", "R2", "10 %")]);
        let drifted = run_trial(&mut session, &id, &|| false).expect("the trial runs");
        close(sense_end(&drifted.runs), 5. * 1.1 / 2.1, 1e-6, "R2 at 1.1 kΩ");
        assert!(drifted.runs[0].passed);
        let proposed = drifted.acceptance.clone().expect("a passed drift proposes a change");
        assert_eq!((proposed.part.as_str(), proposed.parameter.as_str()), ("R2", "ohms"));
        close(proposed.from, 1000., 1e-9, "from");
        close(proposed.to, 1100., 1e-9, "to");
        let kept = record(&session, &id).expect("readable").expect("kept");
        assert_eq!((kept.digest, kept.marks), (drifted.digest.clone(), Vec::new()));

        // The design moves: the base revision is checked again and the change refused.
        let r1 = part_value_edit(&session, "R1", "1.2k").expect("R1");
        apply(&mut session, r1);
        let refused = accept(&session, &id).err().expect("a moved design is refused");
        assert!(refused.contains("base revision"), "{refused}");
        assert!(record(&session, &id).expect("readable").and_then(|r| r.stale(&session)).is_some());

        // Run again on the new base, accept, and read it back.
        let again = run_trial(&mut session, &id, &|| false).expect("the trial runs again");
        close(sense_end(&again.runs), 5. * 1.1 / 2.3, 1e-6, "R1 1.2 kΩ, R2 1.1 kΩ");
        let accepted = accept(&session, &id).expect("the change is accepted");
        apply(&mut session, accepted.edit.clone());
        reads(&session, &id, &accepted).expect("R2 reads 1.1 kΩ");
        let after = keep_instruments(&mut session, &id).expect("the instruments on the new design");
        close(after.runs[0].end[0].value, 5. * 1.1 / 2.3, 1e-6, "the accepted design");
        assert!(accept(&session, &id).is_err(), "accepted once: the base moved");
    }

    #[test]
    fn each_faulted_sweep_candidate_has_its_own_trigger_and_a_late_cancel_blocks_adoption() {
        let mut session = opened(std::path::Path::new(ARCHIVE));
        let (id, _) = new_instruments(&mut session, "RET", "27 °C").expect("at RET");
        let sheet = Sheet::of(&session).expect("the sheet");
        let mut s = instruments::open(&session, &id).expect("staged");
        s.add_source(&sheet, "VS", "VIN", "5 V").expect("a source");
        s.add_voltage_probe(&sheet, "sense", "SENSE", "", "")
            .expect("an ideal probe");
        s.set_clock("10 µs", "100 µs", "", "").expect("clock");
        s.set_tolerances("1 mV", "0 %", "20 µs")
            .expect("tolerances");
        s.add_assertion("sense", "within 0 s to 100 µs between 2 V and 4.1 V")
            .expect("range");
        s.set_scope("sense", "", "above 3.6 V", "10 µs", "0", "7", "100 µs")
            .expect("scope");
        s.set_sweep("R2", "ohms", "1 kΩ, 2 kΩ").expect("sweep");
        instruments::save(&mut session, &s).expect("staged");
        inject(&mut session, &id, &[("drift", "R1", "-50 %")]);
        let kept = run_trial(&mut session, &id, &|| false).expect("the swept trial");
        // 5 × R2 / (500 + R2) is 10/3, then 4. Only 4 V triggers.
        assert_eq!(kept.runs.len(), 2);
        let low = kept.runs[0].scope.as_ref().expect("first record");
        assert_eq!(low.trigger_ns, None);
        let high = kept.runs[1].scope.as_ref().expect("second record");
        assert_eq!((high.phase.as_str(), high.samples), ("done", 8));
        close(high.channels[0].max, 4., 1e-6, "triggered at 2 kΩ");
        let [
            Mark::Incomplete {
                scope: Some(reason),
                ..
            },
        ] = kept.marks.as_slice()
        else {
            panic!("{:?}", kept.marks);
        };
        assert!(
            reason.contains("swept to 1000") && !reason.contains("swept to 2000"),
            "{reason}"
        );
        assert!(kept.acceptance.is_err());

        // With the sweep removed the drift passes. A stop after ten periods
        // must still cancel the trial, whether observed in the scope or the
        // final working-design comparison.
        s.sweep = None;
        s.set_scope("sense", "", "above 3 V", "10 µs", "0", "7", "100 µs")
            .expect("scope");
        instruments::save(&mut session, &s).expect("staged");
        inject(&mut session, &id, &[("drift", "R1", "-50 %")]);
        let passed = run_trial(&mut session, &id, &|| false).expect("passes");
        assert!(passed.acceptance.is_ok(), "{:?}", passed.acceptance);
        for stop in [10, 20] {
            let calls = AtomicUsize::new(0);
            let stopped = run_trial(&mut session, &id, &|| {
                calls.fetch_add(1, Ordering::Relaxed) == stop
            })
            .expect("cancelled");
            assert_eq!(stopped.marks, vec![Mark::Cancelled { at_ns: 0 }]);
            assert!(stopped.acceptance.is_err());
        }
    }

    /// Unsupported models, cancellation, missed convergence and an incomplete capture, each
    /// marked apart on a drawn RC.
    ///
    /// By hand: V1 is 5 V on VIN. R1 and R2 both shorted put 0 V elements from VIN to S and from
    /// S to GND, so VIN is held at 5 V and at 0 V at once: no solution. A scope triggered at
    /// 10 V on S, which never exceeds 5 V, never triggers. An assertion at 5 ms in a 1 ms run is
    /// past the record. A cancel raised on its sixth asking stops the run at 5 × 10 µs.
    #[test]
    fn unsupported_cancelled_unconverged_and_incomplete_are_marked_apart() {
        let mut session = drawn(&[], "");
        let (id, _) = new_instruments(&mut session, "GND", "27 °C").expect("instruments at GND");
        let sheet = Sheet::of(&session).expect("the sheet");
        let mut s = instruments::open(&session, &id).expect("staged");
        s.add_voltage_probe(&sheet, "sense", "S", "", "")
            .expect("an ideal probe on S");
        s.set_clock("10 µs", "1 ms", "", "").expect("the clock");
        s.set_tolerances("1 mV", "0 %", "20 µs").expect("tolerances");
        s.add_assertion("sense", "within 0 s to 1 ms between -0.1 V and 5.1 V")
            .expect("a range");
        instruments::save(&mut session, &s).expect("staged");
        let words = |r: &TrialRecord| -> Vec<&'static str> { r.marks.iter().map(Mark::word).collect() };

        // Cancelled: on its sixth asking, at 50 µs.
        inject(&mut session, &id, &[("drift", "R2", "10 %")]);
        let asked = AtomicUsize::new(0);
        let cancelled = run_trial(&mut session, &id, &|| asked.fetch_add(1, Ordering::Relaxed) >= 5)
            .expect("the trial is kept");
        assert_eq!(cancelled.marks, vec![Mark::Cancelled { at_ns: 50_000 }]);
        assert!(!cancelled.runs[0].passed);
        assert!(cancelled.acceptance.is_err(), "a cancelled trial accepts nothing");
        let unmarked = run_trial(&mut session, &id, &|| false).expect("the same, not cancelled");
        assert_eq!(unmarked.marks, Vec::<Mark>::new());
        assert!(unmarked.acceptance.is_ok());

        // Missed convergence: R1 and R2 shorted across V1.
        inject(&mut session, &id, &[("short", "R1", ""), ("short", "R2", "")]);
        let unsolved = run_trial(&mut session, &id, &|| false).expect("the trial is kept");
        assert_eq!(words(&unsolved), ["missed convergence"]);
        let Mark::Unconverged { why, findings, .. } = &unsolved.marks[0] else {
            panic!("{:?}", unsolved.marks);
        };
        assert!(!why.is_empty() && !findings.is_empty(), "{why:?} {findings:?}");
        assert!(unsolved.acceptance.is_err());

        // Incomplete: a scope that never triggers and an assertion past the stop time.
        let mut s = instruments::open(&session, &id).expect("staged");
        s.set_scope("sense", "sense", "rising 10 V", "10 µs", "8", "40", "1 ms")
            .expect("the scope");
        s.add_assertion("sense", "at 5 ms is 0 V").expect("past the stop time");
        instruments::save(&mut session, &s).expect("staged");
        inject(&mut session, &id, &[("open", "R2", "")]);
        let incomplete = run_trial(&mut session, &id, &|| false).expect("the trial is kept");
        assert_eq!(words(&incomplete), ["incomplete capture"]);
        let Mark::Incomplete { scope, assertions } = &incomplete.marks[0] else {
            panic!("{:?}", incomplete.marks);
        };
        assert!(scope.is_some(), "the scope never triggered");
        assert_eq!(assertions.len(), 1, "{assertions:?}");
        assert!(assertions[0].contains("5000 µs"), "{assertions:?}");

        // Unsupported: a part with no model on the solved circuit; nothing is solved.
        let mut session = drawn(
            &["Lince:Mystery"],
            &draw(4, ("Lince:Mystery", "U1", "MYSTERY"), ["S", "GND"], &[]),
        );
        let (id, _) = new_instruments(&mut session, "GND", "27 °C").expect("instruments at GND");
        let sheet = Sheet::of(&session).expect("the sheet");
        let mut s = instruments::open(&session, &id).expect("staged");
        s.add_voltage_probe(&sheet, "sense", "S", "", "")
            .expect("an ideal probe on S");
        instruments::save(&mut session, &s).expect("staged");
        inject(&mut session, &id, &[("drift", "R2", "10 %")]);
        let unsupported = run_trial(&mut session, &id, &|| false).expect("the trial is kept");
        assert_eq!(words(&unsupported), ["unsupported model"]);
        let Mark::Unsupported { parts, .. } = &unsupported.marks[0] else {
            panic!("{:?}", unsupported.marks);
        };
        assert!(parts.len() == 1 && parts[0].contains("U1"), "{parts:?}");
        assert!(unsupported.runs.is_empty(), "nothing was solved");
        assert_eq!(record(&session, &id).expect("readable"), Some(unsupported));
    }
}
