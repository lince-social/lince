// non-lean-yet

//! Moving a session between hosts.
//!
//! Three rules hold at every point, including through an interruption: at most
//! one authorized writer, no acknowledged edit lost, no retired write
//! accepted.
//!
//! The record below is persisted independently of the portable design. It
//! names no `.ailuros` path, carries no personal data, no live credential and
//! no recovery medium, and has no field for any of them: a transfer record is
//! an ownership decision, not a copy of the work.

use serde::{Deserialize, Serialize};

use crate::Result;

/// Which writer generation a host belongs to. A generation is granted once,
/// after retirement is verified, and never reused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Generation(pub u64);

/// A snapshot whose revision and digest were checked after restoring it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verified {
    pub revision: String,
    pub digest: String,
}

impl Verified {
    pub fn validate(&self) -> Result<()> {
        if self.revision.is_empty()
            || self.revision.len() > 128
            || self.revision.chars().any(char::is_control)
        {
            return Err("A verified snapshot must name its revision".into());
        }
        if self.digest.len() != 96
            || !self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("A verified snapshot must carry its SHA-384 digest".into());
        }
        Ok(())
    }
}

/// Where a transfer stands. The record persists in each of these, so an
/// interruption before or after retirement is resumed from what was written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferState {
    /// Proposed and not started. The original host still writes.
    Proposed,
    /// A consistent snapshot exists. Writes are blocked on both copies.
    SnapshotTaken,
    /// Retirement was started and may have been interrupted.
    WriterRetiring,
    /// Retirement is durable. Ownership is uncertain until acceptance, so
    /// both copies stay read-only.
    WriterRetired,
    /// The next generation was granted. The destination host writes.
    Accepted,
    Failed(String),
}

/// One move of the writer role from one host to another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub id: String,
    pub from: String,
    pub to: String,
    pub writer: Generation,
    pub snapshot: Option<Verified>,
    pub state: TransferState,
}

fn name(value: &str, what: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 128
        || value.chars().any(char::is_control)
        || value.trim() != value
    {
        return Err(format!("A transfer needs a usable {what}"));
    }
    Ok(())
}

impl Transfer {
    /// Propose a move. The original host keeps writing until it retires.
    pub fn propose(id: &str, from: &str, to: &str, writer: Generation) -> Result<Self> {
        name(id, "id")?;
        name(from, "source host")?;
        name(to, "destination host")?;
        if from == to {
            return Err("A transfer needs two different hosts".into());
        }
        Ok(Self {
            id: id.to_owned(),
            from: from.to_owned(),
            to: to.to_owned(),
            writer,
            snapshot: None,
            state: TransferState::Proposed,
        })
    }

    /// Exactly one host may accept edits, and in the middle of the move
    /// neither may: while the snapshot is consistent and while ownership is
    /// uncertain, both copies stay read-only.
    pub fn may_write(&self, host: &str) -> bool {
        match self.state {
            TransferState::Proposed => host == self.from,
            TransferState::Accepted => host == self.to,
            TransferState::SnapshotTaken
            | TransferState::WriterRetiring
            | TransferState::WriterRetired
            | TransferState::Failed(_) => false,
        }
    }

    /// The single host that may write now, if any.
    pub fn writer_host(&self) -> Option<&str> {
        match self.state {
            TransferState::Proposed => Some(&self.from),
            TransferState::Accepted => Some(&self.to),
            _ => None,
        }
    }

    /// Record a consistent backup. Writes stop here, before retirement, so the
    /// snapshot cannot be overtaken by an edit it does not contain.
    pub fn snapshot(&mut self, verified: Verified) -> Result<()> {
        verified.validate()?;
        match self.state {
            TransferState::Proposed => {
                self.snapshot = Some(verified);
                self.state = TransferState::SnapshotTaken;
                Ok(())
            }
            _ => Err(format!(
                "Transfer {} has already left the proposal state; take a snapshot before retiring",
                self.id
            )),
        }
    }

    /// Begin retirement. Persisting this state is what makes an interruption
    /// during retirement recoverable rather than ambiguous.
    pub fn begin_retirement(&mut self) -> Result<()> {
        match self.state {
            TransferState::SnapshotTaken | TransferState::WriterRetiring => {
                self.state = TransferState::WriterRetiring;
                Ok(())
            }
            _ => Err(format!(
                "Transfer {} must hold a verified snapshot before the writer retires",
                self.id
            )),
        }
    }

    /// Make retirement durable. After this no write from the original
    /// generation is accepted, even after a reconnect.
    pub fn retire(&mut self) -> Result<()> {
        match self.state {
            TransferState::SnapshotTaken | TransferState::WriterRetiring => {
                self.state = TransferState::WriterRetired;
                Ok(())
            }
            TransferState::Proposed => Err(format!(
                "Transfer {} must hold a verified snapshot before the writer retires",
                self.id
            )),
            _ => Err(format!(
                "Transfer {} has already retired its writer at generation {}",
                self.id, self.writer.0
            )),
        }
    }

    /// Grant the next generation, once, after verifying retirement.
    pub fn accept(&mut self, verified: Verified) -> Result<()> {
        verified.validate()?;
        if self.state != TransferState::WriterRetired {
            return Err(format!(
                "Transfer {} cannot grant the next writer before retirement is durable",
                self.id
            ));
        }
        self.writer = Generation(
            self.writer
                .0
                .checked_add(1)
                .ok_or("Writer generations are exhausted")?,
        );
        self.snapshot = Some(verified);
        self.state = TransferState::Accepted;
        Ok(())
    }

    /// Cancel before retirement and resume the original host. After
    /// retirement this refuses: returning to the original host also requires a
    /// new generation.
    pub fn cancel(&mut self, reason: &str) -> Result<()> {
        match self.state {
            TransferState::Proposed | TransferState::SnapshotTaken => {
                self.state = TransferState::Proposed;
                Ok(())
            }
            TransferState::WriterRetiring => Err(format!(
                "Transfer {} is retiring its writer; finish the retirement and grant a new generation ({reason})",
                self.id
            )),
            _ => Err(format!(
                "Transfer {} retired generation {}; even a return to {} needs a new generation ({reason})",
                self.id, self.writer.0, self.from
            )),
        }
    }

    /// Mark the transfer failed. Both copies stay read-only.
    pub fn fail(&mut self, reason: &str) {
        self.state = TransferState::Failed(reason.to_owned());
    }

    /// A write from a retired host is rejected, naming the generation.
    pub fn admit_write(&self, host: &str, generation: Generation) -> Result<()> {
        if generation != self.writer {
            return Err(format!(
                "Write from {host} at retired generation {} rejected; the authorized writer is generation {}",
                generation.0, self.writer.0
            ));
        }
        if !self.may_write(host) {
            return Err(match self.writer_host() {
                Some(writer) => format!(
                    "Write from {host} rejected; {writer} holds writer generation {}",
                    self.writer.0
                ),
                None => format!(
                    "Write from {host} rejected; ownership of transfer {} is uncertain and both copies are read-only",
                    self.id
                ),
            });
        }
        Ok(())
    }

    /// The last acknowledged save. It survives an interruption at every state
    /// after the snapshot, so no acknowledged edit is lost.
    pub fn last_acknowledged(&self) -> Option<&Verified> {
        self.snapshot.as_ref()
    }

    /// Always false. Reconnecting a host restores a record, never a service:
    /// enabling services again needs fresh device identification, calibration
    /// checks and explicit permission, which no reconnect can supply.
    pub fn reactivates(&self) -> bool {
        false
    }

    /// The persisted record: the transfer id, the writer generation, the
    /// verified snapshot and the retirement state, and nothing else.
    pub fn record(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    /// Restore a persisted record after an interruption.
    pub fn restore(record: &str) -> Result<Self> {
        let transfer: Self = serde_json::from_str(record).map_err(|_| "Invalid transfer record")?;
        name(&transfer.id, "id")?;
        name(&transfer.from, "source host")?;
        name(&transfer.to, "destination host")?;
        if transfer.from == transfer.to {
            return Err("A transfer needs two different hosts".into());
        }
        if let Some(snapshot) = &transfer.snapshot {
            snapshot.validate()?;
        }
        Ok(transfer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verified(revision: &str) -> Verified {
        Verified {
            revision: revision.to_owned(),
            digest: "a".repeat(96),
        }
    }

    #[test]
    fn at_most_one_host_writes_at_every_point_of_a_move() {
        let mut transfer = Transfer::propose("move-1", "desk", "base", Generation(7)).unwrap();
        assert!(transfer.may_write("desk") && !transfer.may_write("base"));
        transfer.snapshot(verified("r41")).unwrap();
        assert!(!transfer.may_write("desk") && !transfer.may_write("base"));
        transfer.begin_retirement().unwrap();
        assert_eq!(transfer.writer_host(), None);
        transfer.retire().unwrap();
        assert!(transfer.accept(verified("r41")).is_ok());
        assert_eq!(transfer.writer, Generation(8));
        assert!(transfer.may_write("base") && !transfer.may_write("desk"));
        assert!(!transfer.reactivates());
        let late = transfer.admit_write("desk", Generation(7)).unwrap_err();
        assert!(late.contains("retired generation 7") && late.contains("generation 8"));
        transfer.admit_write("base", Generation(8)).unwrap();
    }

    #[test]
    fn an_interruption_keeps_the_last_acknowledged_save_recoverable() {
        let mut transfer = Transfer::propose("move-2", "desk", "base", Generation(1)).unwrap();
        assert!(transfer.retire().is_err());
        transfer.snapshot(verified("r9")).unwrap();
        transfer.begin_retirement().unwrap();
        // Interrupted mid-retirement: the record is all that survives.
        let resumed = Transfer::restore(&transfer.record().unwrap()).unwrap();
        assert_eq!(resumed.state, TransferState::WriterRetiring);
        assert_eq!(resumed.last_acknowledged().unwrap().revision, "r9");
        let mut resumed = resumed;
        assert!(resumed.cancel("link lost").is_err());
        resumed.retire().unwrap();
        // Interrupted after retirement: ownership is still uncertain.
        let after = Transfer::restore(&resumed.record().unwrap()).unwrap();
        assert_eq!(after.writer_host(), None);
        assert_eq!(after.writer, Generation(1));
        assert!(after.admit_write("desk", Generation(1)).is_err());
    }
}
