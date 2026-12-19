//! 01-project.lingua line 18: the work at a selection, and stopping and resuming it.
//!
//! "Derive the affected work from what each result read. Display pending, stale, failed and
//! current results at the selection. Cancel or resume costly jobs and reuse unaffected results."
//!
//! The affected work of a selected object is every tracked target that read it — its file, or
//! the object itself as a field — every target the selection is or answers for, and every target
//! that consumes one of those, transitively ([`Session::consumers_of`]). Each is reported with
//! one [`WorkState`], from what the session knows and nothing it guesses:
//!
//! - **pending** while a run of it is in flight;
//! - **failed** when its newest finished run failed and no result has landed since;
//! - **stopped** when its newest run was cancelled; [`Session::resume`] starts it again;
//! - **stale** when its current result read something that has moved since;
//! - **current** when its current result still holds everything it read;
//! - **not run** when nothing has landed for it.
//!
//! A pending run does not hide the result beside it: [`Work::current`] still names the newest
//! landed result, and a superseded one stays attached to its own inputs.

use std::collections::BTreeSet;

use super::Session;
use crate::Error;
use crate::jobs::{self, Jobs};
use crate::objects::{ObjectKey, ObjectRef};

use super::consumers::Started;

/// What one affected target's work is doing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorkState {
    /// A run is in flight.
    Pending,
    /// Its newest finished run failed and nothing has landed since.
    Failed,
    /// Its newest run was cancelled; it can be resumed.
    Stopped,
    /// Its current result read something that has moved.
    Stale,
    /// Its current result still holds everything it read.
    Current,
    /// Nothing has landed for it.
    NotRun,
}

impl WorkState {
    /// The word a view shows.
    pub fn word(self) -> &'static str {
        match self {
            WorkState::Pending => "pending",
            WorkState::Failed => "failed",
            WorkState::Stopped => "stopped",
            WorkState::Stale => "stale",
            WorkState::Current => "current",
            WorkState::NotRun => "not run",
        }
    }
}

/// One affected target at a selection.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    /// The tracked target.
    pub target: ObjectRef,
    /// What its work is doing now.
    pub state: WorkState,
    /// The newest landed result, current or stale; `None` when nothing has landed.
    pub current: Option<ObjectRef>,
    /// The ids of its runs in flight.
    pub pending: Vec<u64>,
    /// Why its newest finished run failed, while that is the newest word on it.
    pub failed: Option<String>,
    /// Whether [`Session::resume`] can start it again.
    pub resumable: bool,
}

impl Session {
    /// The work a selected object affects: what read it, what it is or answers for, and what
    /// consumes those, each with its state. Ordered by target.
    pub fn work_at(&self, selected: &ObjectRef) -> Vec<Work> {
        let file = selected.path().map(str::to_owned).or_else(|| self.path_of(&selected.key));
        let answers_for = match &selected.key {
            ObjectKey::Result { .. } => self
                .evidence
                .get(selected)
                .map(|evidence| evidence.target.clone()),
            _ => None,
        };
        let direct: BTreeSet<ObjectRef> = self
            .tracked
            .iter()
            .filter(|(target, tracked)| {
                *target == selected
                    || Some(*target) == answers_for.as_ref()
                    || tracked.fields.contains_key(selected)
                    || file
                        .as_ref()
                        .is_some_and(|path| tracked.read.contains_key(path))
            })
            .map(|(target, _)| target.clone())
            .collect();
        self.consumers_of(direct)
            .into_iter()
            .map(|target| self.work_of(&target))
            .collect()
    }

    /// The state of one tracked target's work.
    pub fn work_of(&self, target: &ObjectRef) -> Work {
        let pending: Vec<u64> = self
            .runs
            .iter()
            .filter(|(_, evidence)| &evidence.target == target)
            .map(|(id, _)| *id)
            .collect();
        let current = self.ledger.current(target).cloned();
        let failed = self.failed.get(target).cloned();
        let resumable = self.stopped.contains_key(target);
        let holds = current.as_ref().map(|result| match self.evidence.get(result) {
            Some(evidence) => self.evidence_is_current(evidence),
            // A result delivered before evidence was kept: judged by the read set it froze.
            None => !self.stale_results().contains(target),
        });
        let state = if !pending.is_empty() {
            WorkState::Pending
        } else if failed.is_some() {
            WorkState::Failed
        } else if resumable {
            WorkState::Stopped
        } else {
            match holds {
                Some(true) => WorkState::Current,
                Some(false) => WorkState::Stale,
                None => WorkState::NotRun,
            }
        };
        Work {
            target: target.clone(),
            state,
            current,
            pending,
            failed,
            resumable,
        }
    }

    /// Start a stopped target's run again, with the spec it was stopped with.
    ///
    /// Through [`Session::run_or_reuse`]: the grant is checked first, and a result made from
    /// exactly those inputs that still holds is reused rather than run. Refused when nothing of
    /// `target` was stopped; a refusal from the runner keeps it resumable.
    pub fn resume(&mut self, target: &ObjectRef, runner: &dyn Jobs) -> Result<Started, Error> {
        let Some(spec) = self.stopped.remove(target) else {
            return Err(Error::Refused(format!(
                "nothing of {target} was stopped, so there is nothing to resume"
            )));
        };
        match self.run_or_reuse(spec.clone(), runner) {
            Ok(started) => Ok(started),
            Err(error) => {
                self.stopped.insert(target.clone(), spec);
                Err(error)
            }
        }
    }

    /// Record what a finished run says about its target's work: a landed result clears an
    /// earlier failure or stop, a failure is kept with its reason, and a cancelled run keeps its
    /// spec so it can be resumed.
    pub(super) fn note_outcome(
        &mut self,
        target: &ObjectRef,
        landed: &jobs::Landed,
        ended: Ended,
        spec: Option<jobs::JobSpec>,
    ) {
        match (landed, ended) {
            (jobs::Landed::Current { .. }, _) => {
                self.failed.remove(target);
                self.stopped.remove(target);
            }
            (jobs::Landed::Stale { reason }, Ended::Failed) => {
                self.failed.insert(target.clone(), reason.clone());
            }
            (_, Ended::Cancelled) => {
                if let Some(spec) = spec {
                    self.stopped.insert(target.clone(), spec);
                }
            }
            _ => {}
        }
    }
}

/// How a reply ended, as [`Session::note_outcome`] needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ended {
    /// It produced outputs.
    Completed,
    /// It ran and failed, or never started.
    Failed,
    /// It was cancelled.
    Cancelled,
}

impl Ended {
    pub(super) fn of(outcome: &jobs::Outcome) -> Ended {
        match outcome {
            jobs::Outcome::Completed { .. } => Ended::Completed,
            jobs::Outcome::Cancelled => Ended::Cancelled,
            _ => Ended::Failed,
        }
    }
}
