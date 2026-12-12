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

pub(super) fn invoke(w: &mut World, call: &Call, apply: bool) -> Result<Value, String> {
    if w.gated() || w.has_live_modal() {
        return Err("Complete the active interaction first".into());
    }
    let (family, member) = call
        .member
        .split_once('/')
        .ok_or("Missing document operation")?;
    let mut command = json!({"op":member});
    if !call.args.is_null() {
        command["args"] = call.args.clone();
    }
    let mut guard = Value::Null;
    if family == "document" {
        let host = w.ext::<scene::Host>().ok_or("No document host")?;
        let ws = crate::workspace::active(w)
            .ok_or("No active workspace")?
            .ulid();
        if ws != call.subject {
            return Err("Select the current workspace".into());
        }
        let mut read = call.clone();
        read.member = "document".into();
        guard =
            json!(nucleus::json::sha256_hex(&self::read(w, &read)?).map_err(|e| e.to_string())?);
        let op: scene::Command = serde_json::from_value(command).map_err(|e| e.to_string())?;
        let element = call
            .part
            .first()
            .ok_or("Specify the requesting placement in part")?;
        let id = item(w, element)?;
        if apply {
            (host.run)(w, id, op);
        }
    } else {
        let host = w
            .ext::<component::Host>()
            .ok_or("No component authoring host")?;
        let id = item(w, &call.subject)?;
        if matches!(member, "apply" | "reset" | "remove" | "set") {
            let p = control::resolve(w, call)?;
            let all = component::parts(w, id);
            let current = all
                .iter()
                .find(|row| row.node == p.node)
                .ok_or("Part unavailable")?;
            if all.iter().filter(|row| row.name == current.name).count() != 1 {
                return Err("Give this part a unique name before editing".into());
            }
            let fields = command["args"]
                .as_object_mut()
                .ok_or("Supply edit parameters")?;
            fields.insert("part".into(), json!(current.name));
            guard = json!([p.stamp, current.name, current.size]);
        }
        let op: component::Command = serde_json::from_value(command).map_err(|e| e.to_string())?;
        if apply {
            let status = (host.run)(w, id, op).map_err(|e| e.to_string())?;
            return Ok(json!({"applied":true,"status":status}));
        }
    }
    Ok(json!({"guard":guard,"review":true,"queued":apply}))
}
