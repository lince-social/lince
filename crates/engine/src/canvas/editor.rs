use super::{Call, Mutation, Receiver, Request, Response};
use crate::{Engine, actions::Action};
use nucleus::canvas::Receipt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct Editor {
    canvas: String,
    live: Arc<AtomicBool>,
}

struct Admission {
    owner: Arc<AtomicBool>,
    digest: [u8; 32],
    sender: mpsc::Sender<Call>,
}

tokio::task_local! {
    static ADMISSION: Admission;
}

impl Receiver {
    pub fn editor(&self) -> Editor {
        Editor {
            canvas: self.info.id.clone(),
            live: self.live.clone(),
        }
    }
}

pub(super) fn admit(request: &Request, owner: &Arc<AtomicBool>) -> Option<mpsc::Sender<Call>> {
    let digest = nucleus::json::sha256(request).ok()?;
    ADMISSION
        .try_with(|permit| {
            (Arc::ptr_eq(&permit.owner, owner)
                && owner.load(Ordering::Acquire)
                && permit.digest == digest)
                .then(|| permit.sender.clone())
        })
        .ok()
        .flatten()
}

impl Editor {
    pub async fn act(
        &self,
        engine: &Engine,
        request: Request,
        apply: impl FnOnce(Arc<Call>) -> Result<Receipt, String>,
    ) -> Result<Receipt, String> {
        if !self.live.load(Ordering::Acquire)
            || !matches!(
                &request,
                Request::Mutate {
                    mutation: Mutation::OwnerEdit { .. },
                    ..
                }
            )
            || crate::operation_origin::component_origin().is_some()
        {
            return Err("Use the current local editor.".into());
        }
        let (sender, mut receiver) = mpsc::channel(1);
        let permit = Admission {
            owner: self.live.clone(),
            digest: nucleus::json::sha256(&request).map_err(|e| e.to_string())?,
            sender,
        };
        let action = Action::Canvas {
            canvas: Some(self.canvas.clone()),
            request,
        };
        let task = ADMISSION.scope(permit, engine.act(action, None));
        tokio::pin!(task);
        let outcome = tokio::select! {
            result = &mut task => result,
            Some(call) = receiver.recv() => {
                if call.is_cancelled() {
                    return Err("Local editor request expired.".into());
                }
                let call = Arc::new(call);
                let result = apply(call.clone()).map(|receipt| Response::Receipt { receipt });
                let call = Arc::try_unwrap(call).map_err(|_| "Editor still has a pending commit.")?;
                call.complete(result)?;
                task.await
            }
        }
        .map_err(|e| e.to_string())?;
        let response = outcome.data.ok_or("Missing editor receipt.")?;
        match serde_json::from_value(response).map_err(|e| e.to_string())? {
            Response::Receipt { receipt } => Ok(receipt),
            _ => Err("Invalid editor response.".into()),
        }
    }
}
