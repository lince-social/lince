use std::collections::BTreeSet;

use super::Session;
use crate::Error;
use crate::jobs::{self, Jobs};
use crate::objects::{ObjectKey, ObjectRef};

use super::consumers::Started;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorkState {
    Pending,
    Failed,
    Stopped,
    Stale,
    Current,
    NotRun,
}

impl WorkState {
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

#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub target: ObjectRef,
    pub state: WorkState,
    pub current: Option<ObjectRef>,
    pub pending: Vec<u64>,
    pub failed: Option<String>,
    pub resumable: bool,
}

impl Session {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ended {
    Completed,
    Failed,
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
