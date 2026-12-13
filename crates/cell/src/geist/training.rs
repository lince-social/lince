//! Keep a binding-owned job tied to its exact activation. A job launched
//! directly by an operator has no parent binding and keeps its own lifetime.
use super::*;
use serde::Deserialize;

#[derive(Clone, serde::Serialize, Deserialize)]
pub(super) struct Grant {
    pub(super) binding: Revision,
    pub(super) epoch: u64,
    pub(super) ticket: String,
    pub(super) deadline: i64,
}

tokio::task_local! {
    pub(super) static GRANT: Grant;
}

pub(in crate::geist) async fn bound_laboratory(
    engine: &Engine,
    actor: Option<&str>,
    call: &Call,
    ticket: &str,
    parent: &Trace,
) -> Result<Value, String> {
    let grant = Grant {
        binding: parent.binding.clone(),
        epoch: parent.epoch,
        ticket: parent.ticket.clone(),
        deadline: parent.expires_at_ms,
    };
    GRANT
        .scope(grant, lab::apply(engine, actor, call, ticket))
        .await
}

impl Grant {
    pub(super) async fn ready(
        &self,
        store: &Private,
        engine: &Engine,
        actor: Option<&str>,
        first: bool,
        cancel: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<(), String> {
        loop {
            if cancel.is_some_and(|cancelled| cancelled()) {
                return Err("Training was stopped".into());
            }
            let h = store.get(&self.binding)?;
            if h.status != Status::Enabled || h.epoch != self.epoch {
                return Err("Training activation ended".into());
            }
            let pending = if first {
                let receipt = store
                    .trace(&self.binding, &self.ticket)?
                    .ok_or("Missing training receipt")?;
                if receipt.epoch != self.epoch {
                    return Err("Training receipt belongs to another activation".into());
                }
                match receipt.status.as_str() {
                    "dispatching" | "acknowledged" => true,
                    "committed" => false,
                    _ => return Err("Training dispatch was not committed".into()),
                }
            } else {
                false
            };
            let waiting = pending
                || (self.ticket.starts_with("karma:")
                    && !engine
                        .karma_geist_job_ready(
                            actor,
                            &self.binding.uid,
                            self.binding.revision,
                            &self.ticket,
                        )
                        .await
                        .map_err(error)?);
            if !waiting {
                if self.ticket.starts_with("wake:") {
                    if let Some(ticket) = &h.started_by {
                        engine
                            .revalidate_karma_geist_start(
                                actor,
                                &self.binding.uid,
                                self.binding.revision,
                                ticket,
                            )
                            .await
                            .map_err(error)?;
                    } else if h.draft.wake.as_ref().is_none_or(|wake| wake.on_start) {
                        return Err("Training schedule is not active".into());
                    }
                }
                return Ok(());
            }
            if now() >= self.deadline || cancel.is_none() {
                return Err("Training activation was interrupted before commit".into());
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }
}
