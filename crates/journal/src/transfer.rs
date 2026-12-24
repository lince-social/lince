// non-lean-yet

use serde::{Deserialize, Serialize};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Generation(pub u64);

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferState {
    Proposed,
    SnapshotTaken,
    WriterRetiring,
    WriterRetired,
    Accepted,
    Failed(String),
}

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

    pub fn writer_host(&self) -> Option<&str> {
        match self.state {
            TransferState::Proposed => Some(&self.from),
            TransferState::Accepted => Some(&self.to),
            _ => None,
        }
    }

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

    pub fn accept(&mut self, verified: Verified) -> Result<()> {
        verified.validate()?;
        if self.state != TransferState::WriterRetired {
            return Err(format!(
                "Transfer {} cannot grant the next writer before retirement is durable",
                self.id
            ));
        }
        if self.snapshot.as_ref() != Some(&verified) {
            return Err("The restored revision or digest differs from the retired save".into());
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

    pub fn fail(&mut self, reason: &str) {
        self.state = TransferState::Failed(reason.to_owned());
    }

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

    pub fn last_acknowledged(&self) -> Option<&Verified> {
        self.snapshot.as_ref()
    }

    pub fn reactivates(&self) -> bool {
        false
    }

    pub fn record(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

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
        if matches!(
            transfer.state,
            TransferState::SnapshotTaken
                | TransferState::WriterRetiring
                | TransferState::WriterRetired
                | TransferState::Accepted
        ) && transfer.snapshot.is_none()
        {
            return Err("The transfer lost its verified save".into());
        }
        Ok(transfer)
    }
}
