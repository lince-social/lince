pub mod campaign;

use crate::RevisionId;
use crate::check;
use crate::objects::{Discipline, ObjectKey, ObjectRef, Quantity};
use crate::study::Observation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Analysis,
    Simulation,
    Inspection,
    Test,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Method::Analysis => "analysis",
            Method::Simulation => "simulation",
            Method::Inspection => "inspection",
            Method::Test => "test",
        }
    }

    pub fn needs_trial(self) -> bool {
        matches!(self, Method::Test | Method::Inspection)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Limit {
    AtMost(f64),
    AtLeast(f64),
    Between(f64, f64),
}

impl Limit {
    pub fn valid(self) -> bool {
        match self {
            Self::AtMost(n) | Self::AtLeast(n) => n.is_finite(),
            Self::Between(a,b) => a.is_finite() && b.is_finite() && a <= b,
        }
    }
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

    pub fn text(&self, unit: &str) -> String {
        match *self {
            Limit::AtMost(limit) => format!("at most {limit} {unit}"),
            Limit::AtLeast(limit) => format!("at least {limit} {unit}"),
            Limit::Between(lower, upper) => format!("{lower} to {upper} {unit}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Criterion {
    pub requirement: String,
    pub id: String,
    pub quantity: String,
    pub unit: String,
    pub limit: Limit,
    pub conditions: String,
    pub method: Method,
    pub set_before_trial: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub criterion: String,
    pub status: check::Status,
    pub prediction: Option<Quantity>,
    pub observation: Option<ObjectRef>,
    pub revision: RevisionId,
    pub unit_under_test: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Relimited {
    pub original: Verdict,
    pub new_criterion: String,
    pub revision: RevisionId,
    pub new_comparison: Option<String>,
    pub reason: String,
}

impl Verdict {
    pub fn relimit(&self, new: &Criterion, revision: &RevisionId) -> Relimited {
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

pub fn evaluate(
    project: &crate::ProjectId,
    revision: &RevisionId,
    criteria: &[Criterion],
    observations: &[Observation],
) -> Vec<Verdict> {
    criteria
        .iter()
        .map(|criterion| {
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

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    AddCriterion(Criterion),
    SetLimit {
        criterion: String,
        from: Limit,
        to: Limit,
        revision: RevisionId,
    },
    RecordObservation {
        criterion: String,
        observation: Observation,
    },
}
