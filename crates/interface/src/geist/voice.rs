//! The behavior selects an operation, never a recording, recipient,
//! device, file handle or text. The private Assistant owns those values.
use super::*;
use lince_fiote_castle::session::voice::permission;
use nucleus::geist::Revision;

pub(super) fn describe() -> Value {
    json!({
        "fiote-voice":["Devices","EndConversation","Check","Example","Forget",
            "SaveExamples","Import","Listen","Read"],
        "fiote_voice_address":{
            "subject":"Mounted local Fiote placement UID",
            "part":[], "args":null,
            "permission":"Choose a one-time voice permission in Assistant, then review the exact operation within 60 seconds. Listening may incur provider costs.",
            "park_only":["Devices","EndConversation","Check","Example","Listen","Read"],
            "receipt":"Queued only. The Assistant shows progress and errors."
        }
    })
}

pub(super) fn install(w: &mut World) {
    permission::install(w, || Pid::generate().ulid());
}

pub(super) fn invoke(
    w: &mut World,
    call: &Call,
    session: bool,
    binding: Option<Revision>,
) -> Result<Value, String> {
    let op = call
        .member
        .strip_prefix("fiote-voice/")
        .ok_or("Choose a voice action")?;
    if call.owner != "desktop" || call.version != 1 || !call.args.is_null() || !call.part.is_empty()
    {
        return Err("Choose a Fiote Assistant placement without a part or arguments".into());
    }
    let id = item(w, &call.subject)?;
    let active = binding.as_ref().map(|key| (key.uid.as_str(), key.revision));
    let nonce = permission::dispatch(w, id, op, session, active)?;
    if binding.is_none() {
        let guard =
            nucleus::json::sha256_hex(&(call, session, nonce)).map_err(|e| e.to_string())?;
        return Ok(json!({"guard":guard,"review":true}));
    }
    Ok(json!({"queued":true,"member":call.member}))
}

pub(super) fn release(w: &mut World, binding: &Revision) -> usize {
    permission::release(w, &binding.uid, binding.revision)
}
