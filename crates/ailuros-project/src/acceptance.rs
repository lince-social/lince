//! Stage 20: typed verdicts over acceptance criteria and physical observations.
//!
//! **Three things, never merged.** A [`Criterion`] is what was agreed *before* the trial: the
//! quantity, its unit, the limit, the conditions it holds under and the method that will measure
//! it. A [`crate::study::Observation`] is what an instrument read, immutable, saved as `evidence`.
//! A [`Verdict`] is the comparison of the two, derived from both and standing in for neither. A
//! prediction is a fourth thing again, and a [`Verdict`] carries it beside the observation rather
//! than in place of it: an accurate model can predict a failure.
//!
//! **The interval rule** ([`Limit::decide`]). For an upper limit, a pass needs the *entire*
//! bounded measurement interval at or below the limit; a fail needs its *lower* endpoint above
//! the limit; anything straddling the limit is inconclusive. A lower limit reverses the
//! inequalities. With a 2.0 mm maximum, 1.6 ± 0.2 mm passes, 2.3 ± 0.2 mm fails and 1.9 ± 0.2 mm
//! is inconclusive. A missing observation leaves the claim **open**
//! ([`crate::check::Status::Unrun`]), which is none of the three.
//!
//! **A new limit does not rewrite an old verdict** ([`Verdict::relimit`]). Changing a limit in a
//! new revision retains the original verdict at its own revision and identifies the new
//! comparison that has to be made.
//!
//! **No devices.** There is no device handle anywhere in this module: no capture, no motion, no
//! connection. Reopening a project here reads criteria and evidence and starts nothing, because
//! there is nothing it could start.

pub mod campaign;

use crate::RevisionId;
use crate::check;
use crate::objects::{Discipline, ObjectKey, ObjectRef, Quantity};
use crate::study::Observation;

/// How a criterion will be established.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// A closed-form calculation.
    Analysis,
    /// A solver run with declared conditions and tolerances.
    Simulation,
    /// A person looking, against a written instruction.
    Inspection,
    /// A physical trial on identified units.
    Test,
}

impl Method {
    /// How it is said on a report.
    pub fn label(self) -> &'static str {
        match self {
            Method::Analysis => "analysis",
            Method::Simulation => "simulation",
            Method::Inspection => "inspection",
            Method::Test => "test",
        }
    }

    /// Whether this method needs a physical trial to have happened.
    pub fn needs_trial(self) -> bool {
        matches!(self, Method::Test | Method::Inspection)
    }
}

/// The bound a criterion sets.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Limit {
    /// At most this value.
    AtMost(f64),
    /// At least this value.
    AtLeast(f64),
    /// Inside this closed range.
    Between(f64, f64),
}

impl Limit {
    pub fn valid(self) -> bool {
        match self {
            Self::AtMost(n) | Self::AtLeast(n) => n.is_finite(),
            Self::Between(a,b) => a.is_finite() && b.is_finite() && a <= b,
        }
    }
    /// The verdict a bounded measurement interval supports.
    ///
    /// The interval is `(low, high)`, both endpoints included. A pass needs the whole interval
    /// inside the bound; a fail needs the whole interval outside it; anything else straddles the
    /// bound and is inconclusive.
    pub fn decide(&self, (low, high): (f64, f64)) -> check::Status {
        if !(low.is_finite() && high.is_finite() && low <= high && self.valid()) {
            return check::Status::Inconclusive;
        }
        match *self {
            Limit::AtMost(limit) => {
                if high <= limit {
                    check::Status::Passed
                } else if low > limit {
                    check::Status::Failed
                } else {
                    check::Status::Inconclusive
                }
            }
            Limit::AtLeast(limit) => {
                if low >= limit {
                    check::Status::Passed
                } else if high < limit {
                    check::Status::Failed
                } else {
                    check::Status::Inconclusive
                }
            }
            Limit::Between(lower, upper) => {
                if low >= lower && high <= upper {
                    check::Status::Passed
                } else if high < lower || low > upper {
                    check::Status::Failed
                } else {
                    check::Status::Inconclusive
                }
            }
        }
    }

    /// How it is said, in the criterion's unit.
    pub fn text(&self, unit: &str) -> String {
        match *self {
            Limit::AtMost(limit) => format!("at most {limit} {unit}"),
            Limit::AtLeast(limit) => format!("at least {limit} {unit}"),
            Limit::Between(lower, upper) => format!("{lower} to {upper} {unit}"),
        }
    }
}

/// One acceptance criterion, agreed before the trial.
#[derive(Clone, Debug, PartialEq)]
pub struct Criterion {
    /// The requirement it belongs to.
    pub requirement: String,
    /// Its stable id within that requirement.
    pub id: String,
    /// What is measured: "registration error", "stopping distance".
    pub quantity: String,
    /// The SI unit it is measured in.
    pub unit: String,
    pub limit: Limit,
    /// The course, workload, payload, surface and ambient conditions it holds under.
    pub conditions: String,
    pub method: Method,
    /// Whether the limit was fixed before any trial. A limit set afterwards is not an acceptance
    /// criterion, and saying so is the point of recording it.
    pub set_before_trial: bool,
}

/// One derived decision: the criterion, what was predicted, what was observed and the status
/// that follows. The three stay distinct.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// The criterion id this answers.
    pub criterion: String,
    pub status: check::Status,
    /// What the model said, if anything. Never a substitute for the observation.
    pub prediction: Option<Quantity>,
    /// The observation it rests on. `None` leaves the claim open.
    pub observation: Option<ObjectRef>,
    /// The revision the verdict was reached at.
    pub revision: RevisionId,
    /// The serial of the physical unit the trial was run on. Two identical pods keep separate
    /// wear and calibration histories, so a verdict names which one it is about.
    pub unit_under_test: Option<String>,
}

/// What a changed limit does to an existing verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Relimited {
    /// The verdict as it stood, unchanged, at its own revision.
    pub original: Verdict,
    /// The criterion id the new limit belongs to.
    pub new_criterion: String,
    /// The revision the new limit was set in.
    pub revision: RevisionId,
    /// The comparison the new limit asks for; `None` when the limit did not actually change.
    pub new_comparison: Option<String>,
    pub reason: String,
}

impl Verdict {
    /// The verdict a changed limit implies.
    ///
    /// The original verdict is retained exactly as it was: it was reached against the limit in
    /// force at its own revision, and a later edit cannot reach back and change what the evidence
    /// supported. What the new limit produces is a *new comparison*, identified here.
    pub fn relimit(&self, new: &Criterion, revision: &RevisionId) -> Relimited {
        // A limit set on another criterion asks nothing of this verdict.
        let about_this = new.id == self.criterion;
        Relimited {
            original: self.clone(),
            new_criterion: new.id.clone(),
            revision: revision.clone(),
            new_comparison: about_this.then(|| format!("{}@{}", new.id, revision.0)),
            reason: format!(
                "the limit of {} became {} in revision {}; the verdict of revision {} stands \
                 against the limit it was taken under and a new comparison is required",
                new.id,
                new.limit.text(&new.unit),
                revision.0,
                self.revision.0
            ),
        }
    }
}

/// Decide every criterion against the observations available.
///
/// An observation is matched to a criterion by its subject ([`Observation::subject`]): the part
/// of `Observation::at` before any `@`. A criterion with no observation is [`check::Status::Unrun`]
/// — the trial has not happened, which is neither a pass nor a fail. A unit mismatch between the
/// criterion and the reading is [`check::Status::Blocked`]: the comparison cannot be made at all,
/// and converting silently would be the one thing worse than refusing.
///
/// `project` and `revision` are what a verdict is *about*: a verdict with no revision could not
/// be reopened at the exact revision, sensor and procedure behind it, so both are required
/// rather than filled in with a placeholder.
pub fn evaluate(
    project: &crate::ProjectId,
    revision: &RevisionId,
    criteria: &[Criterion],
    observations: &[Observation],
) -> Vec<Verdict> {
    criteria
        .iter()
        .map(|criterion| {
            // Keep the decisive observation. A more favorable repetition
            // must not conceal a failed interval or incompatible units.
            let classify = |o: &Observation| {
                if !criterion.set_before_trial
                    || o.value.unit != criterion.unit || o.uncertainty.unit != criterion.unit
                    || !o.uncertainty.value.is_finite() || o.uncertainty.value < 0.
                    || !o.value.value.is_finite() || o.instrument.trim().is_empty()
                    || o.configuration.trim().is_empty()
                {
                    check::Status::Blocked
                } else {
                    criterion.limit.decide(o.interval())
                }
            };
            let found = observations.iter().filter(|o| o.subject() == criterion.id)
                .max_by_key(|o| match classify(o) {
                    check::Status::Blocked => 4,
                    check::Status::Failed => 3,
                    check::Status::Inconclusive => 2,
                    check::Status::Unrun => 1,
                    check::Status::Passed => 0,
                });
            let Some(observation) = found else {
                return Verdict {
                    criterion: criterion.id.clone(),
                    status: check::Status::Unrun,
                    prediction: None,
                    observation: None,
                    revision: revision.clone(),
                    unit_under_test: None,
                };
            };
            let status = classify(observation);
            Verdict {
                criterion: criterion.id.clone(),
                status,
                prediction: None,
                observation: Some(ObjectRef {
                    project: project.clone(),
                    occurrence: Vec::new(),
                    discipline: Discipline::Evidence,
                    key: ObjectKey::Criterion {
                        requirement: criterion.requirement.clone(),
                        criterion: criterion.id.clone(),
                    },
                }),
                revision: revision.clone(),
                unit_under_test: observation.unit_under_test().map(str::to_string),
            }
        })
        .collect()
}

/// What an editor can change about the acceptance set.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Add a criterion. Adding one after a trial is recorded as such
    /// ([`Criterion::set_before_trial`]).
    AddCriterion(Criterion),
    /// Change a limit in a new revision. The original verdict is retained
    /// ([`Verdict::relimit`]).
    SetLimit {
        criterion: String,
        from: Limit,
        to: Limit,
        revision: RevisionId,
    },
    /// Attach a physical observation to a criterion. The observation itself is immutable.
    RecordObservation {
        criterion: String,
        observation: Observation,
    },
}
