use super::{MAX_RESULT_BYTES, NativeTool, error, json_argument};
use nucleus::geist::{Request, Revision};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    #[serde(deserialize_with = "json_argument")]
    request: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Continue {
    cursor: String,
}

// A large schema, trace or experiment result must not require repeating a
// mutation. Retain at most one bounded response per authenticated connection.
pub(super) struct Reply {
    json: String,
    offset: usize,
    cursor: String,
    expires: Instant,
    binding: Option<Revision>,
}

impl Reply {
    fn start(value: &Value, binding: Option<Revision>) -> Result<Self, String> {
        Ok(Self {
            json: serde_json::to_string(value).map_err(error)?,
            offset: 0,
            cursor: String::new(),
            expires: Instant::now() + Duration::from_secs(120),
            binding,
        })
    }

    fn matches(&self, cursor: &str) -> bool {
        self.cursor == cursor && Instant::now() < self.expires
    }

    fn next(&mut self) -> Value {
        // Already serialized JSON needs at most two bytes for each byte
        // escaped again inside the page string. Keep room for metadata.
        let mut end = (self.offset + MAX_RESULT_BYTES / 2 - 1024).min(self.json.len());
        while !self.json.is_char_boundary(end) {
            end -= 1;
        }
        let more = end < self.json.len();
        self.cursor = nucleus::new_uid("page");
        let page = json!({
            "json_chunk": &self.json[self.offset..end],
            "offset": self.offset, "total": self.json.len(),
            "next": more.then(|| json!({"cursor":self.cursor}))
        });
        self.offset = end;
        page
    }
}

impl NativeTool {
    pub(super) async fn run_geist(&self, arguments: Value) -> Result<Value, String> {
        let Arguments { request } = serde_json::from_value(arguments).map_err(error)?;
        let revoked = self.native.geist_closed.notified();
        tokio::pin!(revoked);
        let _ = revoked.as_mut().enable();
        let closed = || self.native.closed.load(Ordering::Acquire);
        let session = {
            let state = self.native.state.lock().await;
            if state.closed
                || closed()
                || (state.session.geist_subject().is_none() && !state.session.local_authority())
                || self.native.context.agent.trim().is_empty()
                || self.native.context.thread.trim().is_empty()
            {
                return Err(
                    "Fiote requires an authenticated or local session and conversation".into(),
                );
            }
            state.session.fork_call()
        };
        if !session.subject_may_act().await || closed() {
            return Err("Fiote session closed or access removed".into());
        }

        if request.get("cursor").is_some() {
            let Continue { cursor } = serde_json::from_value(request).map_err(error)?;
            let stale = || "Expired or unknown Geist cursor".to_string();
            let binding = {
                let state = self.native.state.lock().await;
                state
                    .geist_reply
                    .as_ref()
                    .filter(|r| r.matches(&cursor))
                    .ok_or_else(stale)?
                    .binding
                    .clone()
            };
            self.native
                .engine
                .require_permission(session.geist_subject(), "record:read")
                .await
                .map_err(error)?;
            if let Some(binding) = binding {
                session
                    .geist(Request::Inspect { binding })
                    .await
                    .map_err(error)?;
            }
            let mut state = self.native.state.lock().await;
            let reply = state
                .geist_reply
                .as_mut()
                .filter(|r| !closed() && r.matches(&cursor))
                .ok_or_else(stale)?;
            let page = reply.next();
            if reply.offset == reply.json.len() {
                state.geist_reply = None;
            }
            return Ok(page);
        }

        let request: Request = serde_json::from_value(request).map_err(error)?;
        let binding = match &request {
            Request::Invoke { binding, .. }
            | Request::Inspect { binding }
            | Request::History { binding, .. }
            | Request::Replay { binding, .. } => Some(binding.clone()),
            _ => None,
        };
        // The owner can call back into this session. Never keep the native
        // state mutex or an Engine access scope around the supervisor.
        let value = tokio::select! {
            biased;
            _ = &mut revoked => return Err("Fiote session closed".into()),
            result = session.geist(request) => result.map_err(error)?,
        };
        if closed() || !session.subject_may_act().await {
            return Err("Fiote session changed before the reply arrived".into());
        }
        let bytes = nucleus::json::encoded_len(&value).map_err(error)?;
        if bytes <= MAX_RESULT_BYTES {
            return Ok(value);
        }
        if bytes > 16 << 20 {
            return Err(
                "Geist reply exceeds 16 MiB. Inspect the receipt or artifact before retrying."
                    .into(),
            );
        }
        let mut reply = Reply::start(&value, binding)?;
        let page = reply.next();
        let mut state = self.native.state.lock().await;
        if state.closed || closed() {
            return Err("Fiote session closed".into());
        }
        state.geist_reply = Some(reply);
        Ok(page)
    }
}
