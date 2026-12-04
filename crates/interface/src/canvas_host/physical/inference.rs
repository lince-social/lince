use super::*;

pub(super) struct Turn {
    thread: String,
    placement: String,
    target: model::Target,
    content: Vec<nucleus::message::MessagePart>,
    stop: Option<tokio::sync::watch::Sender<bool>>,
    result: Option<tokio::sync::oneshot::Receiver<Result<String, String>>>,
    progress: Option<tokio::sync::watch::Receiver<model::Status>>,
}
impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(true);
        }
    }
}
pub(super) fn record<'a>(scene: &'a Scene, p: &'a lince_scene::Placement) -> Option<&'a str> {
    if setting(scene, p.pid, crate::practice::KEY).is_some() {
        return None;
    }
    match &p.content {
        lince_scene::Content::Record { record, .. }
        | lince_scene::Content::Member { record, .. } => Some(record.as_ref()),
        lince_scene::Content::Native { kind } if kind.as_ref() == crate::records::CASTLE => {
            setting(scene, p.pid, "record.uid")
        }
        _ => None,
    }
}
pub(super) async fn record_revision<B: store::records::RecordBody>(
    cell: &cell::CellRuntime,
    row: &store::records::RecordRow<B>,
) -> Result<String, String> {
    let body = row.body.required().map_err(|e| e.to_string())?;
    let extensions = cell
        .engine
        .inspect_extensions(Some(&row.uid), false, &[], None)
        .await
        .map_err(|e| e.to_string())?;
    model::revision(
        &serde_json::json!({"uid":row.uid,"head":row.head,"body":body,"quantity":row.quantity,"extensions":extensions}),
    )
}
fn target(
    cell: &cell::CellRuntime,
    scene: &Scene,
    ws: Pid,
    placement: &str,
    thread: &str,
) -> Result<model::Target, String> {
    let p = scene
        .placements
        .values()
        .find(|p| p.workspace == ws && placement_id(scene, p.pid) == placement)
        .ok_or("The assigned placement is no longer local.")?;
    let uid = record(scene, p).ok_or("Choose a local Record card.")?;
    Handle::current().block_on(async {
        let pool = &cell.store.pool;
        let row = store::records::get(pool, uid)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("The source Record is unavailable.")?;
        let organ = store::organs::local(pool)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Local Organ unavailable.")?;
        if row
            .organ_uid
            .as_ref()
            .is_some_and(|owner| owner != &organ.uid)
        {
            return Err("The assigned Record belongs to another Organ.".into());
        }
        if !(row.kind == "thread" && uid == thread) {
            let predicate = store::concepts::resolve(pool, "thread-of")
                .await
                .map_err(|e| e.to_string())?
                .ok_or("Thread relation unavailable.")?;
            if !store::assertions::objects_from_subject(pool, thread, &predicate)
                .await
                .map_err(|e| e.to_string())?
                .iter()
                .any(|r| r.uid == uid)
            {
                return Err("Choose a conversation attached to the assigned Record.".into());
            }
        }
        let revision = record_revision(cell, &row).await?;
        Ok(model::Target {
            organ: "local".into(),
            record: uid.into(),
            revision,
        })
    })
}
pub(super) fn ask(
    host: &mut Host,
    s: &mut Session,
    scene: &Scene,
    snap: &api::Snapshot,
    surface: &str,
    thread: String,
    prompt: String,
    include_frame: bool,
) -> Result<(), String> {
    if !nucleus::valid_uid(&thread, "r") || host.cell.fiote.is_none() {
        return Err("Choose an existing local Fiote conversation.".into());
    }
    let mut selected = snap
        .placements
        .iter()
        .filter(|p| p.selected && p.workspace == s.ws);
    let p = selected
        .next()
        .ok_or("Select a connected Record assigned to the surface.")?;
    if selected.next().is_some()
        || !s
            .bindings
            .iter()
            .any(|b| b.surface == surface && b.placement == p.id)
    {
        return Err("Select exactly one Record assigned to this surface.".into());
    }
    if s.turns.values().any(|r| r.thread == thread) {
        return Err("A physical request is already active on this conversation.".into());
    }
    let target = target(&host.cell, scene, s.workspace, &p.id, &thread)?;
    let now = at(host);
    let latest = if include_frame {
        Some(
            s.model
                .observations
                .values()
                .filter(|e| e.surface == surface && s.frames.contains_key(&e.id))
                .max_by_key(|e| e.captured_ms)
                .ok_or("Capture a fresh independent observation.")?
                .id
                .clone(),
        )
    } else {
        None
    };
    let content = latest
        .as_ref()
        .and_then(|k| s.frames.get(k))
        .cloned()
        .into_iter()
        .collect();
    let id = nucleus::new_uid("physical");
    s.model.enqueue(
        model::Request {
            id: id.clone(),
            surface: surface.into(),
            user: "local-ui".into(),
            target: target.clone(),
            observations: latest.into_iter().collect(),
            prompt,
            status: model::Status::Queued,
            calibration_revision: s.model.surface(surface, s.ws)?.calibration_revision,
            result: None,
            created_ms: now,
            updated_ms: now,
        },
        s.ws,
        now,
    )?;
    s.turns.insert(
        id,
        Turn {
            thread,
            placement: p.id.clone(),
            target,
            content,
            stop: None,
            result: None,
            progress: None,
        },
    );
    Ok(())
}
pub(super) fn poll(cell: &cell::CellRuntime, s: &mut Session, scene: &Scene, now: u64) {
    if s.turns.is_empty() {
        return;
    }
    let Some(fiote) = &cell.fiote else {
        s.turns.clear();
        s.model.cancel_all();
        return;
    };
    for request in s.model.dispatch(s.ws, now).unwrap_or_default() {
        let Some(turn) = s.turns.get_mut(&request.id) else {
            continue;
        };
        let thread = turn.thread.clone();
        let content = std::mem::take(&mut turn.content);
        let fiote = fiote.clone();
        let (stop, mut stopping) = tokio::sync::watch::channel(false);
        let (reply, rx) = tokio::sync::oneshot::channel();
        let (tx, progress) = tokio::sync::watch::channel(model::Status::Running);
        turn.stop = Some(stop);
        turn.result = Some(rx);
        turn.progress = Some(progress);
        Handle::current().spawn(async move{
            let work=async{
                let running=fiote.start_physical_request_with_content(&request.id,&thread,&request.prompt,&content).await?;
                let started=std::time::Instant::now();
                loop{
                    if *stopping.borrow()||started.elapsed()>Duration::from_secs(120){fiote.stop_physical_request(&running).await?;return Err("Physical request canceled.".to_string());}
                    if let Some(answer)=fiote.physical_reply(&running).await?{return Ok(answer);}
                    let _=tx.send(if fiote.physical_waiting(&running).await?{model::Status::Waiting}else{model::Status::Running});
                    tokio::select!{_ = stopping.changed()=>(),_ = tokio::time::sleep(Duration::from_millis(150))=>()}
                }
            }.await;
            let _=reply.send(work);
        });
    }
    s.turns.retain(|id, t| {
        let Some(req) = s.model.requests.get(id) else {
            return false;
        };
        if req.terminal() {
            return false;
        }
        if !s
            .bindings
            .iter()
            .any(|b| b.placement == t.placement && b.surface == req.surface)
            || target(cell, scene, s.workspace, &t.placement, &t.thread).as_ref() != Ok(&t.target)
        {
            let _ = s.model.cancel(id);
            return false;
        }
        if let Some(rx) = &t.progress
            && let Some(r) = s.model.requests.get_mut(id)
        {
            r.status = *rx.borrow();
        }
        let Some(rx) = &mut t.result else { return true };
        match rx.try_recv() {
            Ok(Ok(answer)) => {
                let _ = s.model.finish(id, &t.target, "local-ui", answer, now);
                false
            }
            Ok(Err(_)) | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                if let Some(r) = s.model.requests.get_mut(id) {
                    r.status = model::Status::Failed;
                }
                false
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => true,
        }
    });
}
