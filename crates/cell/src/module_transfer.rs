//! Move the installed Cell without exporting the owner's authority. All
//! operations are local owner operations on stopped, simultaneously mounted
//! roots. No backup, project or network peer can grant itself a writer.
mod archive;
mod restart;
pub use restart::{Approval, Calibration, Review, activate, restore};
pub use store::writer::cancel_disconnected;
#[cfg(test)]
mod tests;
use engine::ailuros::modules::{Requirement, validate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use store::{
    transfer::{TransferState, Verified},
    writer::{self, CONTROL, Exchange, Ticket},
};

fn invalid(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
fn digest(bytes: &[u8]) -> String {
    Sha384::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn json<T: Serialize>(value: &T) -> io::Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(invalid)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub replacement: String,
    pub sockets: Vec<Requirement>,
}
impl Proposal {
    pub fn validate(&self) -> io::Result<()> {
        validate(&self.sockets).map_err(invalid)?;
        let wanted = self
            .sockets
            .iter()
            .find(|s| s.placement == self.replacement)
            .ok_or_else(|| invalid("State the replacement socket in Module requirements"))?;
        if !wanted.capabilities.contains("host") && !wanted.capabilities.contains("storage") {
            return Err(invalid("Move the Cell only for a host or storage exchange"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub destination: PathBuf,
    pub proposal: Proposal,
}

pub fn status(root: &Path) -> io::Result<String> {
    let state = writer::inspect(root)?;
    let mut report = state.report();
    if let Some(out) = state.outgoing {
        let action = match out.transfer.state {
            TransferState::Proposed => "Copy incomplete. Cancel and resume the original Cell.",
            TransferState::SnapshotTaken => "Verify and retire the original or cancel.",
            TransferState::WriterRetiring => "Repeat retirement. Both copies remain read-only.",
            TransferState::WriterRetired => {
                "Retired. Check destination status before restoring or returning."
            }
            _ => "Keep both copies read-only.",
        };
        report.push_str(&format!("\n{action}"));
    }
    Ok(report)
}
fn save_dir(pair: &Exchange) -> io::Result<PathBuf> {
    let id = &pair.movement()?.transfer.id;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("Bad transfer identifier"));
    }
    Ok(pair.target().join(CONTROL).join(id))
}

pub async fn prepare(root: &Path, request: Request) -> io::Result<String> {
    request.proposal.validate()?;
    let proposal = digest(&json(&request.proposal)?);
    let mut pair = Exchange::begin(root, &request.destination, proposal)?;
    let id = pair.movement()?.transfer.id.clone();
    let proof = archive::capture(&pair, request.proposal)
        .await
        .map_err(|e| {
            invalid(format!(
                "Transfer {id} blocked. Cancel before reopening the original. {e}"
            ))
        })?;
    pair.seal(proof)?;
    Ok(id)
}
pub async fn retire(root: &Path, to: &Path, id: &str) -> io::Result<()> {
    let mut pair = Exchange::resume(root, to, id)?;
    let restored = archive::recover(&pair).await?;
    pair.retire(&restored.proof, &restart::boot()?)
}
pub fn cancel(root: &Path, to: &Path, id: &str) -> io::Result<()> {
    let mut pair = Exchange::resume(root, to, id)?;
    pair.cancel()
}

/// The owner selects the original computer again. Once the replacement held
/// a generation it alone can initiate the return, with a new cut of its data.
pub async fn plan_return(
    root: &Path,
    to: &Path,
    id: &str,
    proposal: Proposal,
) -> io::Result<String> {
    proposal.validate()?;
    let current = writer::inspect(root)?;
    if current.may_write() {
        let retired = writer::inspect(to)?;
        if current
            .granted
            .as_ref()
            .is_none_or(|m| m.transfer.id != id || m.transfer.from != retired.ticket.endpoint)
            || retired.outgoing.as_ref().is_none_or(|m| {
                m.transfer.id != id || m.transfer.state != TransferState::WriterRetired
            })
        {
            return Err(invalid(
                "Return from the current writer to the original retired directory using its accepted transfer ID",
            ));
        }
        let next = prepare(
            root,
            Request {
                destination: to.to_owned(),
                proposal,
            },
        )
        .await?;
        Ok(format!(
            "Captured the current writer's latest save for transfer {next}. Retire it before physical exchange."
        ))
    } else {
        let mut pair = Exchange::resume(root, to, id)?;
        if pair.movement()?.return_plan.is_some() {
            return Err(invalid(
                "Return already recorded. Power off, restore and activate.",
            ));
        }
        let restored = archive::recover(&pair).await?;
        pair.confirm_retirement(&restored.proof)?;
        let plan = json(&proposal)?;
        writer::durable_file(&save_dir(&pair)?, "return.json", &plan)?;
        pair.redirect(&restored.proof, digest(&plan), &restart::boot()?)?;
        Ok(format!(
            "Transfer {id} will return to the original under a new generation. Power off, then restore and activate with the same directory arguments."
        ))
    }
}
