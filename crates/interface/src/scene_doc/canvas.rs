//! Canvas broker requests operate on the same open document and draft as its inspector.
use super::*;
use nucleus::canvas::{
    Response,
    scene::operation::{Inspection, Request},
};
use nucleus::component::composition::Origin;
use std::sync::Weak;

/// The local operator can base a separate, full native design on the
/// currently open saved scene. The worker receives only the host's saved
/// folder and revision. Neither the provider nor the request names a path.
pub(crate) fn saved_for_design(
    w: &World,
) -> Result<((Pid, PathBuf, CanonicalHash), Adder), String> {
    let ws = crate::workspace::active(w).ok_or("Open a saved workspace first")?;
    let docs = w.ext::<Docs>().ok_or("Scene owner unavailable")?;
    let slots = docs.slots.borrow();
    let session = slots
        .get(&ws)
        .filter(|s| !s.waiting)
        .and_then(|s| s.session.as_ref())
        .ok_or("Open a saved scene and wait for its last edit")?;
    if session.dirty || session.scene.is_none() {
        return Err("Save the current scene before using it in a design".into());
    }
    let path = session
        .directory
        .as_ref()
        .ok_or("Choose the scene folder")?
        .path
        .clone();
    let stage = docs.adder.clone().ok_or("Canvas unavailable")?;
    Ok((
        (
            ws,
            path,
            session.revision.clone().ok_or("Save the scene first")?,
        ),
        stage,
    ))
}

pub(crate) struct Task {
    pub workspace: Pid,
    pub query: Request,
    pub origin: Option<Origin>,
    pub call: Weak<engine::canvas::Call>,
    pub canvas: bridge::Canvas,
    pub reply: mpsc::Sender<Result<Response, String>>,
}

pub(crate) fn dispatch(w: &mut World, mut task: Task) {
    let ws = task.workspace;
    let Some(docs) = w
        .ext::<Docs>()
        .filter(|_| crate::workspace::active(w) == Some(ws))
    else {
        let _ = task
            .reply
            .send(Err("Open a saved scene in this workspace first.".into()));
        return;
    };
    let (session, linked) = {
        let mut slots = docs.slots.borrow_mut();
        let Some(slot) = slots.get_mut(&ws) else {
            let _ = task
                .reply
                .send(Err("Open a saved scene in this workspace first.".into()));
            return;
        };
        if slot.waiting || slot.session.is_none() {
            let _ = task
                .reply
                .send(Err("The open scene is processing another request.".into()));
            return;
        }
        (slot.session.take().unwrap(), slot.linked)
    };
    if let Some((pid, Some(item))) = linked
        && let Some(host) = w.ext::<lince_component_hosts::ItemRecords>()
        && let Some(uid) = w.untrack(|w| (host.attached)(w, Placed::Item(item)))
    {
        task.canvas.attached.push((pid, uid));
    }
    let adder = docs.adder.clone();
    let _ = w.job(
        move || {
            let mut session = session;
            let mut moves = Vec::new();
            let cancelled = || {
                task.call.upgrade().is_none_or(|call| call.is_cancelled())
                    || adder
                        .as_ref()
                        .and_then(|a| a.canvas_view())
                        .and_then(|r| r.recv_timeout(Duration::from_millis(750)).ok())
                        .is_none_or(|v| v.locked || v.active != Some(ws))
            };
            let result = (|| {
                if cancelled() {
                    return Err("Scene request cancelled.".into());
                }
                let scene = session.scene.as_ref().ok_or("Open a saved scene first.")?;
                let revision = session.revision.as_ref().ok_or("Save this scene first.")?;
                let dir = &session
                    .directory
                    .as_ref()
                    .ok_or("Choose the scene folder first.")?
                    .path;
                match &task.query {
                    Request::Inspect => {
                        let current = workspace_scene::open(dir).map_err(|e| e.to_string())?;
                        if current.scene.document != scene.document {
                            return Err("The open document changed.".into());
                        }
                        let editable = !session.dirty && *revision == current.revision;
                        Ok(Response::Scene {
                            inspection: Inspection::new(
                                &current.scene,
                                current.revision,
                                editable,
                                current.last_receipt.as_ref(),
                            ),
                        })
                    }
                    Request::Receipt {
                        document,
                        request_id,
                    } => {
                        if document != &scene.document {
                            return Err("Receipt is outside the open document.".into());
                        }
                        let receipt =
                            workspace_scene::acceptance::receipt(dir, document, Some(request_id))
                                .map_err(|e| e.to_string())?;
                        if task.origin.is_some() && receipt.fiote != task.origin {
                            return Err("This receipt belongs to another Actor.".into());
                        }
                        Ok(Response::SceneReceipt { receipt })
                    }
                    Request::Submit { edit } => {
                        let receipt = accepted::submit(
                            &mut session,
                            edit,
                            Some(&task.canvas),
                            &mut moves,
                            task.origin.as_ref(),
                            cancelled,
                        )?;
                        Ok(Response::SceneReceipt { receipt })
                    }
                }
            })();
            let said = matches!(&task.query, Request::Submit { .. }).then(|| {
                result
                    .as_ref()
                    .map(|_| "Scene operation published.".to_owned())
                    .map_err(Clone::clone)
            });
            let view = session.view();
            let fx = super::assembly::Effects::default();
            (
                session,
                Outcome { said, moves, fx },
                view,
                task.reply,
                result,
            )
        },
        move |w, (session, outcome, view, reply, result)| {
            finish(w, ws, session, outcome, view);
            let _ = reply.send(result);
        },
    );
}
