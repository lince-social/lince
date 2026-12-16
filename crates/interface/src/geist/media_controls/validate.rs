use super::*;
use crate::adapter::media::valid_path;
use speech::Operation;

pub(super) const LAST_MS: u64 = i64::MAX as u64 / 1_000_000;

fn named(s:&str) -> bool {
    !s.trim().is_empty() && !s.chars().any(char::is_control)
}

fn endpoint(e:&speech::Endpoint) -> Result<(),String> {
    if e.url.contains(['@','?','#']) { return Err("Keep credentials in the speech editor".into()); }
    cell::speech::endpoint::Settings {
        url:e.url.clone(), model:e.model.clone(), allow_cloud:e.allow_cloud, requires_key:e.requires_key,
    }.validate()
}

fn speech(op:&Operation) -> Result<(),String> {
    match op {
        Operation::Inspect | Operation::Inputs | Operation::Mode(_) => Ok(()),
        Operation::Select(id) if cell::speech::ModelId::ALL.into_iter()
            .any(|m| format!("{m:?}")==*id) => Ok(()),
        Operation::Install(None) => Ok(()),
        Operation::Configure(e,None) => endpoint(e),
        Operation::Dictate {microphone:Some(mic),endpoint:e} if named(mic) =>
            e.as_ref().map_or(Ok(()),endpoint),
        _ => Err("Use a known speech model and explicit microphone. Supply files and credentials in the speech editor".into()),
    }
}

pub(super) fn request(req:&Request) -> Result<&'static str,String> {
    if nucleus::json::encoded_len(req).map_err(|e| e.to_string())? > 16_384 {
        return Err("Media request exceeds the native limit".into());
    }
    match req {
        Request::Library => Ok("recorder"),
        Request::Cameras | Request::Camera(_) => Ok("camera"),
        Request::Speech(op) => { speech(op)?; Ok("speech") }
        Request::Record {name,microphone:Some(mic)} if named(name) && name.len()<=180
            && named(mic) && mic.len()<=256 => Ok("recorder"),
        Request::Preview {path,effects,gain} if valid_path(path) && effects.is_none_or(|fx| fx.valid())
            && (0.0..=1.0).contains(gain) => Ok("recorder"),
        Request::Apply {path,effects} if valid_path(path) && effects.valid() => Ok("recorder"),
        Request::Resource {json,..} if named(json) => Ok("resource"),
        Request::Video(s) if named(&s.source) && s.position_ms<=LAST_MS => Ok("video"),
        Request::Configure {signal,kind,url} if named(signal)
            && matches!(kind.as_deref(), None|Some("jpeg"|"scalar"))
            && url.as_deref().is_none_or(|u| named(u) && (u.starts_with("ws://") || u.starts_with("wss://"))
                && !u.contains(['@','?','#'])) => Ok("video"),
        _ => Err("Check the selected media, microphone, gain, effects or Signal".into()),
    }
}
