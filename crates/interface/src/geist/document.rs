use super::*;
use lince_workspace::{component, scene};

pub(super) fn read(w: &mut World, call: &Call) -> Result<Value, String> {
    if call.version != 1 {
        return Err("Refresh the document schema".into());
    }
    if call.member == "document" {
        let host = w.ext::<scene::Host>().ok_or("No document host")?;
        let ws = crate::workspace::active(w)
            .ok_or("No open workspace")?
            .ulid();
        if !call.subject.is_empty() && call.subject != ws {
            return Err("Workspace changed".into());
        }
        return Ok(json!({"workspace":ws,"view":(host.view)(w),"status":(host.status)(w)}));
    }
    let id = item(w, &call.subject)?;
    let paths = control::catalog(w, id)?
        .into_iter()
        .map(|p| (p.node, p.path))
        .collect::<std::collections::HashMap<_, _>>();
    let parts = component::parts(w, id)
        .into_iter()
        .filter_map(|p| {
            let path = paths.get(&p.node)?;
            Some(json!({"part":path,"role":p.role,"name":p.name,"size":p.size}))
        })
        .collect::<Vec<_>>();
    Ok(json!({"subject":call.subject,"parts":parts}))
}

fn command(call: &Call, family: &str) -> Result<Value, String> {
    let member = call
        .member
        .strip_prefix(family)
        .filter(|s| !s.is_empty())
        .ok_or("Missing editor operation")?;
    let mut value = json!({"op":member});
    if !call.args.is_null() {
        value["args"] = call.args.clone();
    }
    Ok(value)
}

pub(super) fn invoke(w: &mut World, call: &Call, apply: bool) -> Result<Value, String> {
    if w.gated() || w.has_live_modal() {
        return Err("Complete the active interaction first".into());
    }
    let host = w.ext::<scene::Host>().ok_or("No document host")?;
    let ws = crate::workspace::active(w)
        .ok_or("No active workspace")?
        .ulid();
    if ws != call.subject {
        return Err("Select the current workspace".into());
    }
    let mut read = call.clone();
    read.member = "document".into();
    let op: scene::Command =
        serde_json::from_value(command(call, "document/")?).map_err(|e| e.to_string())?;
    let [element] = call.part.as_slice() else {
        return Err("Specify one requesting placement in part".into());
    };
    let id = item(w, element)?;
    let guard =
        nucleus::json::sha256_hex(&(call, id, self::read(w, &read)?)).map_err(|e| e.to_string())?;
    if apply {
        (host.run)(w, id, op);
    }
    Ok(json!({"guard":guard,"review":true,"queued":apply}))
}

pub(super) fn is_component(intent: &Intent) -> bool {
    matches!(intent,Intent::Check(call)|Intent::Apply{call,..} if call.member.starts_with("component/"))
}

/// Resolve the requesting row again before asking Canvas for its revision.
/// The worker sends the actual native receipt, including failure, to the
/// same request channel. Never wait for a worker from the Content thread.
pub(super) fn dispatch_component(
    w: &mut World,
    intent: Intent,
    sender: tokio::sync::oneshot::Sender<Result<Value, String>>,
) {
    use crate::canvas_host::inspector::{self, Request};
    let resolved = (|| -> Result<_, String> {
        if w.gated() || w.has_live_modal() || w.pressed.is_some() {
            return Err("Complete the active interaction first".into());
        }
        let (call, request) = match intent {
            Intent::Check(call) => (call, Request::Review),
            Intent::Apply {
                call,
                expires_at_ms,
                ticket,
                guard,
                ..
            } => (
                call,
                Request::Commit {
                    guard,
                    expires: expires_at_ms,
                    ticket,
                },
            ),
            _ => return Err("Choose a component edit".into()),
        };
        if call.version != 1 {
            return Err("Refresh the component schema".into());
        }
        let id = item(w, &call.subject)?;
        let mut operation = command(&call, "component/")?;
        if matches!(
            operation["op"].as_str(),
            Some("apply" | "reset" | "remove" | "set")
        ) {
            let p = control::resolve(w, &call)?;
            let current = component::parts(w, id)
                .into_iter()
                .find(|p2| p2.node == p.node)
                .ok_or("Part unavailable")?;
            let fields = operation["args"]
                .as_object_mut()
                .ok_or("Supply edit parameters")?;
            if fields
                .get("part")
                .is_some_and(|part| part.as_str() != Some(current.name.as_ref()))
            {
                return Err("The named part does not match the selected part".into());
            }
            fields.insert("part".into(), json!(current.name));
        } else if !call.part.is_empty() {
            return Err("Select the component itself for this operation".into());
        }
        let op: component::Command =
            serde_json::from_value(operation).map_err(|e| e.to_string())?;
        Ok((id, op, request))
    })();
    match resolved {
        Ok((id, op, request)) => {
            let _ = inspector::submit(w, id, op, request, Some(sender));
        }
        Err(e) => {
            let _ = sender.send(Err(e));
        }
    }
}
