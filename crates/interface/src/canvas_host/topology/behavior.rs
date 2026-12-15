//! The scene worker answers both the read and review with committed facts.
//! Generating a mesh package and journal changes only happens after approval.
use super::{Host, ItemId, Job, Pid, Service, World, copies, setting};
use crate::canvas_host::item;
use lince_component_hosts::PlacementEdit;
use lince_world::mesh_variants::Edit;
use serde_json::{Value, json};
use tokio::sync::oneshot;

pub(crate) enum Change {
    Read,
    Placement(PlacementEdit),
    Mesh(Edit),
}

pub(crate) struct Commit {
    pub ticket: String,
    pub expires_at_ms: i64,
    pub guard: Value,
}

type Reply = oneshot::Sender<Result<Value, String>>;

pub(crate) struct Request {
    pid: Pid,
    item: ItemId,
    change: Change,
    commit: Option<Commit>,
    reply: Reply,
}

pub(crate) fn post(
    w: &World, pid: Pid, item: ItemId, change: Change, commit: Option<Commit>, reply: Reply,
) {
    let Some(service) = w.ext::<Service>() else {
        let _ = reply.send(Err("Open a saved scene before controlling a placement".into()));
        return;
    };
    let job = Job::Behavior(Request { pid, item, change, commit, reply });
    if let Err(e) = service.0.try_send(job)
        && let Job::Behavior(request) = e.into_inner() {
        let _ = request.reply.send(Err("Scene worker busy or closed".into()));
    }
}

pub(in crate::canvas_host) fn handle(host: &mut Host, request: Request) {
    let value = perform(host, &request);
    let _ = request.reply.send(value);
}

fn now() -> i64 {
    nucleus::execution::now().timestamp_millis()
}

fn variant(edit: &Edit, scale: u32, rgb: Option<u32>) -> Result<(u32, Option<u32>), String> {
    match *edit {
        Edit::Colour(c) if c <= 0x00ff_ffff => Ok((scale, Some(c))),
        Edit::UniformScalePermille(k) if (1..=100_000).contains(&k) => Ok((k, rgb)),
        _ => Err("Use a 24-bit RGB value or a scale from 1 to 100000 thousandths".into()),
    }
}

fn perform(host: &mut Host, req: &Request) -> Result<Value, String> {
    let (view, version, scene) = host.read()?;
    let pid = req.pid;
    let p = scene.placements.get(&pid)
        .filter(|p| Some(p.workspace) == view.active && setting(&scene, pid, crate::practice::KEY).is_none())
        .ok_or("Open the original placement in the active workspace")?;
    let guard = json!([pid.ulid(),p.workspace.ulid(),req.item,version.to_string()]);
    if let Some(c) = &req.commit
        && (c.guard != guard || req.reply.is_closed() || c.expires_at_ms <= now()) {
        return Err("Scene changed or placement request expired".into());
    }
    let ops = match &req.change {
        Change::Read => {
            let facts = item::facts(&scene, pid, req.item, &host.assets)?;
            let choices = facts.room_choices.iter().map(|c| json!({
                "caption":c.caption, "room":Pid(c.room).ulid(),"anchor":c.anchor.map(|id| Pid(id).ulid())
            })).collect::<Vec<_>>();
            return Ok(json!({"uid":pid.ulid(),"version":version.to_string(),
                "position":p.pos.to_units(),"cell":p.pos.cell,"offset":p.pos.offset,"rotation_xyzw":p.orientation.unwrap_or([0.,0.,0.,1.]),
                "size":p.natural,"depth":facts.depth, "room":facts.room,"room_choices":choices,
                "material":facts.material,"light":facts.light,"group":p.group.map(Pid::ulid),
                "mesh":copies::shown(&scene,p).map(|(_,scale,rgb)|json!({"scale_permille":scale,"colour":rgb}))}));
        }
        Change::Placement(edit) => item::checked_ops(&scene, pid, edit, &host.assets)?,
        Change::Mesh(edit) => {
            let (_,scale,rgb) = copies::shown(&scene, p).ok_or("Choose a model placement")?;
            let (scale,rgb) = variant(edit, scale, rgb)?;
            if req.commit.is_none() {
                return Ok(json!({"guard":guard,"review":true,"scale_permille":scale,"colour":rgb}));
            }
            copies::edit(&scene, p.workspace, &[pid], scale, rgb, &host.assets)?
        }
    };
    let count = ops.len();
    let Some(commit) = &req.commit else {
        return Ok(json!({"guard":guard,"review":true,"operations":count}));
    };
    let expires = commit.expires_at_ms;
    if now() >= expires || req.reply.is_closed() {
        return Err("Placement request expired".into());
    }
    let flushed = if ops.is_empty() {
        true
    } else {
        host.commit(version, ops, Vec::new(), &scene, Box::new(move || now() < expires))?
    };
    if let Change::Placement(edit) = &req.change {
        item::reload(&scene, pid, edit);
    }
    Ok(json!({"ticket":commit.ticket,"owner":"desktop","outcome":{
        "applied":true,"operations":count,"flushed":flushed,"readback":"placement","subject":pid.ulid()
    }}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_an_instance_preserves_the_independent_mesh_property() {
        assert_eq!(variant(&Edit::Colour(0xabcdef), 1250, None).unwrap(), (1250, Some(0xabcdef)));
        assert_eq!(variant(&Edit::UniformScalePermille(600), 1250, Some(0)).unwrap(), (600, Some(0)));
        assert!(variant(&Edit::Colour(u32::MAX), 1000, None).is_err());
        assert!(variant(&Edit::UniformScalePermille(0), 1000, None).is_err());
    }
}
