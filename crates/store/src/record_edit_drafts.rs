mod reads;
mod writes;

use std::{collections::HashSet, fmt};

use nucleus::valid_uid;

use crate::StoreError;

pub use reads::{history_if_current, metadata, replay};
pub use writes::{retire, save};

pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_CHECKPOINT_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_REQUESTS: usize = MAX_BYTES / 64;
const MAX_UPDATES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub generation: String,
    pub sequence: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub stamp: Stamp,
    pub pending: Vec<String>,
    pub update_count: usize,
    pub update_bytes: usize,
    pub request_bytes: usize,
    pub checkpoint_bytes: usize,
    pub write_hash: String,
}

#[derive(Clone)]
pub struct PendingRequest {
    pub uid: String,
    pub payload: String,
}

impl fmt::Debug for PendingRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingRequest")
            .field("uid", &self.uid)
            .field("payload_bytes", &self.payload.len())
            .finish_non_exhaustive()
    }
}

pub struct Replay {
    pub metadata: Metadata,
    pub checkpoint: String,
    pub updates: Vec<Vec<u8>>,
    pub requests: Vec<PendingRequest>,
}

impl fmt::Debug for Replay {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Replay")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}

pub struct History {
    pub checkpoint: String,
    pub updates: Vec<Vec<u8>>,
}

impl fmt::Debug for History {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("History")
            .field("checkpoint_bytes", &self.checkpoint.len())
            .field("update_count", &self.updates.len())
            .finish_non_exhaustive()
    }
}

pub struct Write {
    pub expected: Option<Stamp>,
    pub generation: String,
    pub checkpoint: Option<String>,
    pub pending: Vec<String>,
    pub requests: Vec<PendingRequest>,
    pub updates: Vec<Vec<u8>>,
}

impl fmt::Debug for Write {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Write")
            .field("expected", &self.expected)
            .field("generation", &self.generation)
            .field(
                "checkpoint_bytes",
                &self.checkpoint.as_ref().map(String::len),
            )
            .field("pending_count", &self.pending.len())
            .field("request_count", &self.requests.len())
            .field("update_count", &self.updates.len())
            .finish_non_exhaustive()
    }
}

fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::Protocol(message.into())
}

fn identity(value: &str, maximum: usize) -> Result<(), StoreError> {
    if value.is_empty() || value.len() > maximum || value.contains('\0') {
        return Err(invalid("Invalid recovery journal identity"));
    }
    Ok(())
}

fn scope(source: &str, record: &str) -> Result<(), StoreError> {
    identity(source, 8192)?;
    if !valid_uid(record, "r") {
        return Err(invalid("Recovery journal requires a Record uid"));
    }
    Ok(())
}

fn pending(ids: &[String]) -> Result<HashSet<&str>, StoreError> {
    if ids.len() > MAX_REQUESTS {
        return Err(invalid("Too many pending recovery requests"));
    }
    let mut unique = HashSet::with_capacity(ids.len());
    for id in ids {
        identity(id, 128)?;
        if !unique.insert(id.as_str()) {
            return Err(invalid("Duplicate recovery request identity"));
        }
    }
    Ok(unique)
}

fn bounded_sum(values: impl IntoIterator<Item = usize>) -> Result<usize, StoreError> {
    values.into_iter().try_fold(0_usize, |sum, value| {
        sum.checked_add(value)
            .filter(|sum| *sum <= MAX_BYTES)
            .ok_or_else(|| invalid("Recovery journal exceeds its storage limit"))
    })
}
