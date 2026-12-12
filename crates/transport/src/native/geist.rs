use super::{NativeTool, error, json_argument};
use serde::Deserialize;
use serde_json::Value;
use std::sync::atomic::Ordering;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    #[serde(deserialize_with = "json_argument")]
    request: nucleus::geist::Request,
}

impl NativeTool {
    pub(super) async fn run_geist(&self, arguments: Value) -> Result<Value, String> {
        let Arguments { request } = serde_json::from_value(arguments).map_err(error)?;
        let session = {
            let state = self.native.state.lock().await;
            if state.closed
                || self.native.closed.load(Ordering::Acquire)
                || !state.session.subject_may_act().await
            {
                return Err("Fiote session closed or access removed".into());
            }
            state.session.fork_call()
        };
        let value = session.geist(request).await.map_err(error)?;
        if self.native.closed.load(Ordering::Acquire) || !session.subject_may_act().await {
            return Err("Fiote session changed before the reply arrived".into());
        }
        Ok(value)
    }
}
