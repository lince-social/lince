//! Typed calls on already mounted media panels. A saved draft or a successful
//! review alone cannot enable a device. A physical request also needs a
//! one-use, in-memory grant from the protected editor for the same ticket.
use super::*;
use lince_media_components::{Request, calls, mounted, speech, video};
use nucleus::geist::Revision;
use std::{cell::RefCell, time::Instant};
mod validate;

pub(super) fn describe() -> Value {
    json!({
        "media-request":schemars::schema_for!(Request),
        "speech":schemars::schema_for!(speech::Operation),
        "video":schemars::schema_for!(video::Action),
        "call":schemars::schema_for!(calls::Command),
        "call-start":schemars::schema_for!(calls::Intent),
        "media_controls_address":{
            "target":"Use the mounted placement UID and no part. Supply the full tagged operation in args. The operation name must match <family>/<operation>.",
            "example":{"member":"video/Pause","args":{"Pause":true}},
            "call_start":"Supply Start with the selected thread, Person, intent and explicit inputs. Join needs an empty inputs object.",
            "start":schemars::schema_for!(calls::Start),
            "review":"Review before running. Live operations also need permission for this exact ticket under Behavior connections on Park. A queued receipt only confirms admission."
        }
    })
}

pub(super) fn handles(member: &str) -> bool {
    matches!(member.split_once('/'), Some(("media-request"|"speech"|"video"|"call"|"call-start",_)))
}

struct Permit {
    guard: Value,
    binding: Revision,
    ticket: String,
    until: Instant,
}

#[derive(Default)]
struct Permission(RefCell<Option<Permit>>);

pub(super) fn revoke(w: &World) {
    if let Some(perm) = w.ext::<Permission>() { perm.0.take(); }
}

pub(super) fn permit(w: &mut World, call:&Call, binding:Revision, ticket:String) -> Result<(),String> {
    if ticket.trim().is_empty() || ticket.len() > 512 || binding.uid.is_empty() || binding.revision == 0 {
        return Err("Choose a pending ticket and binding revision".into());
    }
    let check = invoke(w,call,true,false)?;
    if check["live_permission"] != true {
        return Err("This operation needs ordinary review only".into());
    }
    let permission = w.ext::<Permission>().unwrap_or_else(|| {
        let permission = Rc::new(Permission::default());
        w.set_ext(permission.clone());
        permission
    });
    permission.0.replace(Some(Permit {
        guard:check["guard"].clone(), binding, ticket, until:Instant::now()+Duration::from_secs(60),
    }));
    Ok(())
}

pub(super) fn consume(w: &World, check:&Value, binding:&Revision, ticket:&str) -> Result<(),String> {
    if check["live_permission"] != true { return Ok(()); }
    let permit = w.ext::<Permission>().and_then(|p| p.0.take())
        .ok_or("Allow this exact media operation once before approving the ticket")?;
    if permit.until <= Instant::now() || &permit.binding != binding || permit.ticket != ticket ||
        permit.guard != check["guard"] {
        return Err("Media permission expired or the operation changed".into());
    }
    Ok(())
}

fn operation(value:&Value) -> Option<&str> {
    value.as_str().or_else(|| value.as_object().filter(|m| m.len()==1)?.keys().next().map(String::as_str))
}

pub(super) fn invoke(w:&mut World,call:&Call,session:bool,apply:bool) -> Result<Value,String> {
    if call.owner != "desktop" || call.version != 1 || !call.part.is_empty() || !handles(&call.member) {
        return Err("Choose a mounted media control and its placement UID".into());
    }
    let (family,name) = call.member.split_once('/').ok_or("Missing media operation")?;
    let tag = if family=="call-start" { &call.args["intent"] } else { &call.args };
    if operation(tag) != Some(name) { return Err("Media operation and address differ".into()); }
    let id = item(w,&call.subject)?;
    let mounted = w.items.get(&id).ok_or("The media placement closed")?;
    if !w.control_permitted(mounted.root) { return Err("Media controls are unavailable".into()); }
    let live = Pid(*mounted.live_identity.get_or_init(|| Pid::generate().0)).ulid();
    let live_permission = !matches!((family,name),
        ("video",_) | ("speech","Inspect") | ("media-request","Library"));
    if live_permission && !session { return Err("This media operation requires Park".into()); }
    if nucleus::json::encoded_len(&call.args).map_err(|e| e.to_string())? > 16_384 {
        return Err("Media operation is too large".into());
    }
    let decode = |e:serde_json::Error| format!("Invalid media arguments. {e}");
    let (revision,witness) = match family {
        "call" => mounted::route(w,id,"call",&serde_json::from_value::<calls::Command>(call.args.clone()).map_err(decode)?,apply)?,
        "call-start" => {
            let start: calls::Start = serde_json::from_value(call.args.clone()).map_err(decode)?;
            start.reviewed()?;
            mounted::route(w,id,"call-start",&start,apply)?
        }
        "video" => {
            let action:video::Action = serde_json::from_value(call.args.clone()).map_err(decode)?;
            if matches!(action,video::Action::Seek(t) if t>validate::LAST_MS) {
                return Err("Playback position is out of range".into());
            }
            mounted::route(w,id,"playback",&action,apply)?
        }
        "speech" | "media-request" => {
            let req = if family=="speech" {
                Request::Speech(serde_json::from_value(call.args.clone()).map_err(decode)?)
            } else { serde_json::from_value(call.args.clone()).map_err(decode)? };
            let owner = validate::request(&req)?;
            mounted::route(w,id,owner,&req,apply)?
        }
        _ => return Err("Unknown media operation".into()),
    };
    if !apply {
        let guard = nucleus::json::sha256_hex(&(call,live,revision,witness)).map_err(|e| e.to_string())?;
        return Ok(json!({"guard":guard,"review":true,"live_permission":live_permission}));
    }
    let mut outcome = json!({"queued":true, "revision":revision, "member":call.member});
    if family=="video" {
        for field in ["position_ms","paused","muted"] {
            outcome[field] = witness["settings"][field].clone();
        }
    }
    Ok(outcome)
}
