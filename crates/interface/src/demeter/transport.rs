//! The Demeter namespace accepts only the Cell's typed commands. References resolve
//! on the same Cell which supplied a plan, including when a local practice Cell is in use.
use super::Command;
use crate::adapter::runs::{Run, RunCtx, Work};
use std::sync::Arc;

pub(super) const PREFIX: &str = "demeter.command ";
pub(super) const REFERENCE: &str = "demeter.reference ";
pub(super) const MAX_BODY: usize = 4 * 1024 * 1024;

enum Request {
    Command(Command),
    Reference(String),
}

pub(crate) fn run(
    spec: &str,
    _: Option<&str>,
    _: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    if let Some(token) = spec.strip_prefix(REFERENCE) {
        return Some(if token.is_empty() || token.len() > 512 {
            Err("Choose a Record reference.".into())
        } else {
            Ok(Box::new(Request::Reference(token.into())))
        });
    }
    let body = spec.strip_prefix(PREFIX)?;
    Some(if body.len() > MAX_BODY {
        Err("The meal plan exceeds the supported size.".into())
    } else {
        serde_json::from_str(body)
            .map(|c| Box::new(Request::Command(c)) as Box<dyn Run>)
            .map_err(|e| e.to_string())
    })
}

impl Run for Request {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _: RunCtx) -> Work {
        Box::pin(async move {
            let value = match *self {
                Request::Command(request) => engine
                    .act(engine::actions::Action::Demeter { request }, None)
                    .await
                    .map_err(|e| Arc::<str>::from(e.to_string()))?
                    .data
                    .ok_or("The Cell returned no meal plan data.")?,
                Request::Reference(token) => {
                    let uid = store::records::resolve_uid(&engine.store.pool, &token)
                        .await
                        .map_err(|e| Arc::<str>::from(e.to_string()))?
                        .ok_or("Record not found.")?;
                    engine
                        .refuse_unreadable(None, std::slice::from_ref(&uid))
                        .await
                        .map_err(|e| Arc::<str>::from(e.to_string()))?;
                    serde_json::Value::String(uid)
                }
            };
            Ok(Some(crate::bus::Reply::new(Arc::new(value))))
        })
    }
}
