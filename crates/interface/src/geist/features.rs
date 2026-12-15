//! Typed adapters to the native libraries, placement editor and Transfer
//! draft builder. A library receipt acknowledges handoff to the outbox.
//! Placement requests go to the journal worker and await its actual reply.
use super::*;
use lince_components::{castles::{self, Castles}, organ::{Inspected, Organ}};
use lince_component_hosts::{PlacementEdit, TransferSimulationRequest};
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
enum OrganAction {
    Add { name: String, body: String },
    Save { name: String, items: Vec<String> },
    Replace { record: String, name: String, items: Vec<String> },
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
enum CastleAction {
    Save { name: String, items: Vec<String> },
    Add { file: String },
    Delete { file: String },
    Refresh,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
enum MeshAction {
    Colour(u32),
    UniformScalePermille(u32),
}

pub(super) fn describe() -> Value {
    json!({
        "organ":schemars::schema_for!(OrganAction),
        "castle":schemars::schema_for!(CastleAction),
        "transfer-simulation":schemars::schema_for!(TransferSimulationRequest),
        "mesh":schemars::schema_for!(MeshAction),
        "placement":schemars::schema_for!(PlacementEdit),
        "subjects":{
            "organ":"Local library. For save or replace, pass the selection UIDs returned by organ. Replace requires the inspected component UID.",
            "castle":"Use a file from the castle list or a list of selected placement UIDs. Refresh has no arguments.",
            "transfer-simulation":"An authorized Transfer projection, opened as a private draft.",
            "placement":"Active placement UID. Coordinates are in scene units. Rotate takes an axis index and radians. Room and anchor IDs are placement UIDs.",
            "mesh":"Model placement UID. Supply RGB as an integer or a scale in thousandths. The source package is immutable."
        }
    })
}

fn decode<T: DeserializeOwned>(op: &str, args: &Value) -> Result<T, String> {
    let mut cmd = json!({"op":op});
    if !args.is_null() {
        cmd["args"] = args.clone();
    }
    serde_json::from_value(cmd).map_err(|e| e.to_string())
}

fn names(w: &World, selection: &[ItemId]) -> Result<Vec<String>, String> {
    if selection.len() > castles::MAX_ITEMS {
        return Err("Select up to 256 placements".into());
    }
    selection.iter().map(|id| {
        let uid = subject(w, *id).ok_or("Selection unavailable")?;
        if uid.starts_with("live/") || item(w, &uid)? != *id {
            return Err("Choose saved placements".into());
        }
        Ok(uid)
    }).collect()
}

fn inspected(w: &World, o: &Organ) -> Option<(u64, String)> {
    let (id, Inspected::Ok { .. }) = w.peek(o.open).flatten()? else { return None };
    let keys = w.ext::<crate::canvas_host::balloon::LocalIds>()?;
    let book = keys.0.lock().ok()?;
    book.source(id).is_none().then_some((id, book.uid(id)?.to_string()))
}

fn library(w: &World, family: &str) -> Result<Value, String> {
    match family {
        "organ" => {
            let o = w.ext::<Organ>().ok_or("Organ unavailable")?;
            if w.peek(o.source).flatten().is_some() {
                return Err("Choose the local Organ".into());
            }
            Ok(json!({"status":w.peek(o.status).flatten(), "busy":w.peek(o.pending).flatten().is_some(),
                "record":inspected(w, &o).map(|(_, uid)| uid),
                "items":names(w,&w.peek(o.selection).unwrap_or_default())?}))
        }
        "castle" => {
            let c = w.ext::<Castles>().ok_or("Castles unavailable")?;
            let files = w.peek(c.list).unwrap_or_default().into_iter().map(|e|
                json!({"file":e.file,"name":e.name,"items":e.items,"bytes":e.bytes})).collect::<Vec<_>>();
            Ok(json!({"status":w.peek(c.status).flatten(), "busy":w.peek(c.busy).unwrap_or(true),
                "items":names(w,&w.peek(c.selection).unwrap_or_default())?,"files":files}))
        }
        "transfer-simulation" => Ok(json!({"workspace":crate::workspace::active(w).map(Pid::ulid)})),
        _ => Err("Unknown library".into()),
    }
}

pub(super) fn read(w: &World, call: &Call) -> Result<Value, String> {
    if call.version != 1 || !call.part.is_empty() || !call.args.is_null() || !call.subject.is_empty() {
        return Err("Use the local library without a subject or arguments".into());
    }
    library(w, &call.member)
}

pub(super) fn invoke(w: &mut World, call: &Call, apply: bool) -> Result<Value, String> {
    if w.gated() || w.has_live_modal() || !call.part.is_empty() || !call.subject.is_empty() {
        return Err("Choose the local library without a subject or finish the current interaction".into());
    }
    let (family, op) = call.member.split_once('/').ok_or("Missing library operation")?;
    let state = library(w, family)?;
    if state["busy"] == true {
        return Err("Wait for the previous library request".into());
    }
    let guard = nucleus::json::sha256_hex(&(call, &state, crate::workspace::active(w).map(Pid::ulid)))
        .map_err(|e| e.to_string())?;
    let selection = |uids: &[String]| -> Result<(), String> {
        if uids.is_empty() || state["items"] != json!(uids) {
            return Err("The saved selection changed".into());
        }
        Ok(())
    };
    match family {
        "organ" => {
            let o = w.ext::<Organ>().ok_or("Organ unavailable")?;
            match decode(op, &call.args)? {
                OrganAction::Add { name, body } => {
                    let name = castles::check_name(&name)?;
                    lince_components::composition::decode(&body)?;
                    if apply { o.add(name, body.into()); }
                }
                OrganAction::Save { name, items } => {
                    selection(&items)?;
                    castles::check_name(&name)?;
                    if apply { o.save_selection(w, &name).map_err(|e| e.to_string())?; }
                }
                OrganAction::Replace { record, name, items } => {
                    selection(&items)?;
                    castles::check_name(&name)?;
                    let (id, _) = inspected(w, &o).filter(|(_, key)| *key == record)
                        .ok_or("Inspect this local component before replacing it")?;
                    if apply { o.replace(w, id, &name).map_err(|e| e.to_string())?; }
                }
            }
        }
        "castle" => {
            let c = w.ext::<Castles>().ok_or("Castles unavailable")?;
            match decode(op, &call.args)? {
                CastleAction::Save { name, items } => {
                    selection(&items)?;
                    castles::check_name(&name)?;
                    let ids = w.peek(c.selection).unwrap_or_default();
                    if apply { c.save(w, &name, ids)?; }
                }
                CastleAction::Add { file } | CastleAction::Delete { file } => {
                    let entry = w.peek(c.list).unwrap_or_default().into_iter()
                        .find(|e| e.file.as_ref() == file).ok_or("Refresh the Castle list")?;
                    if apply {
                        if op == "add" { c.add(w, entry.file); } else { c.delete(w, entry.file); }
                    }
                }
                CastleAction::Refresh => if apply { c.refresh(w); },
            }
        }
        "transfer-simulation" => {
            if state["workspace"].is_null() || w.ext::<lince_component_hosts::TransferSimulation>().is_none() {
                return Err("Open a workspace with a simulation host".into());
            }
            crate::spaces::components::simulation::transfer(w, decode(op, &call.args)?, apply)?;
        }
        _ => return Err("Unsupported library".into()),
    }
    Ok(json!({"guard":guard,"review":true,"queued":apply,"readback":family}))
}

use crate::canvas_host::topology::behavior::{self, Change};
type Reply = tokio::sync::oneshot::Sender<Result<Value, String>>;

pub(super) fn handles(intent: &Intent) -> bool {
    match intent {
        Intent::Read(c) => c.member == "placement",
        Intent::Check(c) | Intent::Apply { call:c, .. } =>
            c.member.starts_with("placement/") || c.member.starts_with("mesh/"),
        _ => false,
    }
}

fn change(call: &Call) -> Result<Change, String> {
    if call.member == "placement" && call.args.is_null() {
        return Ok(Change::Read);
    }
    let (prefix, op) = call.member.split_once('/').ok_or("Unknown scene edit")?;
    if prefix == "mesh" {
        use lince_world::mesh_variants::Edit;
        return Ok(Change::Mesh(match decode(op, &call.args)? {
            MeshAction::Colour(rgb) => Edit::Colour(rgb),
            MeshAction::UniformScalePermille(k) => Edit::UniformScalePermille(k),
        }));
    }
    let mut args = call.args.clone();
    if matches!(op, "join-room" | "align-with") {
        for key in ["room", "anchor"] {
            if key == "anchor" && op == "join-room" { continue; }
            let pid = args[key].as_str().and_then(Pid::from_ulid).ok_or("Use a room or anchor UID")?;
            args[key] = json!(pid.0.to_string());
        }
    }
    Ok(Change::Placement(decode(op, &args)?))
}

pub(super) fn dispatch(w: &mut World, intent: Intent, reply: Reply) {
    let result = (|| {
        let (call, commit) = match intent {
            Intent::Read(call) | Intent::Check(call) => (call, None),
            Intent::Apply { call, ticket, expires_at_ms, guard, .. } =>
                (call, Some(behavior::Commit { ticket, expires_at_ms, guard })),
            _ => return Err("Unknown scene action".to_owned()),
        };
        if call.version != 1 || !call.part.is_empty() || w.gated()
            || (call.member != "placement" && (w.pressed.is_some() || w.has_live_modal())) {
            return Err("Complete the current interaction or refresh the placement".into());
        }
        let pid = Pid::from_ulid(&call.subject).ok_or("Choose a saved placement UID")?;
        let id = item(w, &call.subject)?;
        let change = change(&call)?;
        if let Change::Placement(PlacementEdit::ImportTexture { source, name }) = &change {
            if !source.starts_with("file:") || source.len() > 1024 || name.len() > 255
                || !name.rsplit_once('.').is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "png"|"jpg"|"jpeg"|"webp")) {
                return Err("Choose an image granted through the file picker".into());
            }
            let host = w.ext::<lince_component_hosts::ItemPlacement>().ok_or("No texture host")?;
            let guard = json!([call.subject,id,crate::workspace::active(w).map(Pid::ulid)]);
            let Some(c) = commit else { return Ok(Err(json!({"review":true,"guard":guard}))) };
            if guard != c.guard || c.expires_at_ms <= nucleus::execution::now().timestamp_millis() {
                return Err("Placement changed or texture request expired".into());
            }
            let Change::Placement(edit) = change else { unreachable!() };
            (host.edit)(w, id, edit);
            return Ok(Err(json!({"owner":"desktop","ticket":c.ticket,
                "outcome":{"queued":true,"readback":"placement"}})));
        }
        Ok(Ok((pid,id,change,commit)))
    })();
    match result {
        Ok(Ok((pid,id,change,commit))) => behavior::post(w, pid, id, change, commit, reply),
        Ok(Err(value)) => { let _ = reply.send(Ok(value)); }
        Err(why) => { let _ = reply.send(Err(why)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{harness::{headless_content, StageDouble}, vocab::Lod};

    fn call(member: &str, args: Value) -> Call {
        serde_json::from_value(json!({
            "owner":"desktop","version":1,"member":member,"args":args
        })).unwrap()
    }

    #[test]
    fn review_captures_the_local_selection_and_library_entries() {
        let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1024., 768.]);
        install(stage.w());
        stage.w().add_item(1, "Chair", Rc::new(|_,_,_| {}));
        stage.place(1, [0.,0.], [64.,64.], Lod::Live);
        stage.attach();
        let w = stage.w();
        let id = Pid::generate();
        crate::areas::placed(w, 1, id);
        let castle = Castles::new(w);
        let organ = Organ::new(w);
        castle.take_ops();
        w.set(castle.selection, vec![1]);
        w.set(organ.selection, vec![1]);
        let args = json!({"name":"Furniture","items":[id.ulid()]});
        let c = call("castle/save",args.clone());
        let o = call("organ/save",args);
        let preview = handle(w, Intent::Check(c.clone()),false).unwrap();
        assert_eq!(preview["review"],true);
        assert!(castle.take_ops().is_empty());
        assert_eq!(invoke(w, &o, false).unwrap()["queued"],false);
        assert!(organ.take_ops().is_empty());
        w.set(castle.selection, Vec::new());
        assert!(invoke(w, &c, true).is_err());
        assert_eq!(invoke(w, &o, true).unwrap()["queued"],true);
        assert!(matches!(organ.take_ops().as_slice(),[lince_components::organ::OrganOp::Save{..}]));
        let add = call("castle/add",json!({"file":"chairs"}));
        assert!(invoke(w, &add, true).is_err());
        castle.set_list(w,vec![castles::CastleEntry{
            file:"chairs".into(),name:"Chairs".into(),items:1,bytes:100,
        }]);
        let result = invoke(w, &add, true).unwrap();
        assert_eq!(result["queued"],true);
        assert!(matches!(castle.take_ops().as_slice(),[castles::CastleOp::Add{..}]));
    }

    #[test]
    fn placement_dispatch_resolves_stable_room_and_anchor_ids() {
        let (room, anchor) = (Pid::generate(), Pid::generate());
        let edit = call("placement/align-with",json!({"room":room.ulid(),"anchor":anchor.ulid()}));
        assert!(matches!(change(&edit).unwrap(),
            Change::Placement(PlacementEdit::AlignWith{room:r,anchor:a}) if r==room.0 && a==anchor.0));
        assert!(change(&call("placement/join-room",json!({"room":42}))).is_err());
        assert!(change(&call("placement/rotate",json!([2,0.5]))).is_ok());
        assert!(change(&call("placement/move",json!([0,1]))).is_err());
    }
}
