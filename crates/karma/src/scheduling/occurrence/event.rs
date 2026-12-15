//! Event identity is independent of ingestion time and the consumer's cursor.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{CanonicalHash, KarmaBoundaryError, TimestampMs, TriggerSource, canonical_hash};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    Manual,
    Startup,
    Owner,
    Boundary,
    Job,
    Fact,
    Signal,
    Decision,
    Receipt,
    Sync,
    /// One received Fact can also contain sealed evidence of a Signal.
    SyncSignal,
}

impl EventKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Startup => "startup",
            Self::Owner => "owner",
            Self::Boundary => "boundary",
            Self::Job => "job",
            Self::Fact => "fact",
            Self::Signal => "signal",
            Self::Decision => "decision",
            Self::Receipt => "receipt",
            Self::Sync => "sync",
            Self::SyncSignal => "sync-signal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub kind: EventKind,
    /// Record, Signal, Decision, receipt target or manually requested Program.
    pub subject: String,
    /// Fact UID, manual request ID, Decision revision or effect attempt.
    pub source: String,
    pub at: TimestampMs,
    /// Membership at emission, including ancestors. Never resolve on replay.
    pub concepts: BTreeSet<String>,
}

impl Event {
    pub(super) fn validate(&self) -> Result<(), KarmaBoundaryError> {
        if [&self.subject, &self.source]
            .iter()
            .any(|key| key.is_empty() || key.len() > 512 || key.chars().any(char::is_control))
        {
            return Err(KarmaBoundaryError::invalid_input(
                "invalid Karma event identity",
            ));
        }
        if !self.is_fact() && !self.concepts.is_empty() {
            return Err(KarmaBoundaryError::invalid_input(
                "only a Fact has concept membership",
            ));
        }
        Ok(())
    }

    pub fn identity(&self) -> Result<CanonicalHash, KarmaBoundaryError> {
        self.validate()?;
        canonical_hash("karma.event.v1", &(self.kind, &self.subject, &self.source))
    }

    pub const fn is_fact(&self) -> bool {
        matches!(
            self.kind,
            EventKind::Fact | EventKind::Signal | EventKind::Sync | EventKind::SyncSignal
        )
    }

    pub const fn is_signal(&self) -> bool {
        matches!(self.kind, EventKind::Signal | EventKind::SyncSignal)
    }

    /// Multiple matching triggers on the same node graph still produce one run.
    pub fn matches(&self, program: &str, source: &TriggerSource) -> bool {
        match source {
            TriggerSource::Manual => self.kind == EventKind::Manual && self.subject == program,
            TriggerSource::Startup => self.kind == EventKind::Startup,
            TriggerSource::Owner { channel } => self.kind == EventKind::Owner && self.subject == channel.as_str(),
            TriggerSource::Boundary { channel } => self.kind == EventKind::Boundary && self.subject == channel.as_str(),
            TriggerSource::Job { channel } => self.kind == EventKind::Job && self.subject == channel.as_str(),
            TriggerSource::Fact { record, concept } => {
                self.is_fact()
                    && record
                        .as_ref()
                        .is_none_or(|r| r.target.as_str() == self.subject)
                    && concept
                        .as_ref()
                        .is_none_or(|c| self.concepts.contains(c.target.as_str()))
            }
            TriggerSource::Signal { signal } => {
                self.is_signal() && self.subject == signal.target.as_str()
            }
            TriggerSource::Decision { decision } => {
                self.kind == EventKind::Decision && self.subject == decision.target.as_str()
            }
            TriggerSource::Receipt { receipt } => {
                self.kind == EventKind::Receipt && self.subject == receipt.target.as_str()
            }
            TriggerSource::Sync => matches!(self.kind, EventKind::Sync | EventKind::SyncSignal),
            TriggerSource::Frequency { .. } => false,
        }
    }
}
