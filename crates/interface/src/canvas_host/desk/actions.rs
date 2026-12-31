use super::super::api;
use super::*;
use api::{Mutation, Request, Response};
use lince_scene::Value as Setting;

pub(crate) struct Completion {
    id: String,
    result: Result<api::Receipt, String>,
}

pub(super) struct Pending {
    pub(super) work: Work,
    sequence: u64,
    request: Request,
    plan: Plan,
}

pub(super) struct Plan {
    pub(super) mutation: Mutation,
    pieces: Pieces,
    pub(super) created: BTreeMap<String, Pid>,
    groups: BTreeMap<Pid, String>,
    undo: Option<String>,
}

impl Session {
    pub(super) fn prepare(
        &self,
        scene: &Scene,
        view: &View,
        work: &Work,
        before: &api::Snapshot,
        library: &castles::Library,
    ) -> Result<Plan, String> {
        let req = &work.call.request;
        edits::alias(req["request_id"].as_str().ok_or("Include request_id")?)?;
        if self.receipts.len() >= 512 {
            return Err("Renew access for another editing session".into());
        }
        if req["revision"] != self.revision(scene) {
            return Err(WorkspaceCall::CHANGED.into());
        }
        self.inspect(scene)?;
        let mut pieces = self.pieces.clone();
        if req["op"] == "undo" {
            let id = req["receipt"].as_str().ok_or("Choose the edit receipt")?;
            let receipt = self
                .receipts
                .get(id)
                .filter(|r| !r.undone)
                .ok_or("Choose a completed edit")?;
            if receipt
                .created
                .iter()
                .any(|(pid, hash)| edits::fingerprint(scene, *pid) != *hash)
            {
                return Err("A person changed a created piece. Keep their edits.".into());
            }
            let receipt = receipt.canvas.clone().ok_or("Choose a Canvas receipt")?;
            return Ok(Plan {
                mutation: Mutation::UndoChanges { receipt },
                pieces,
                created: Default::default(),
                groups: Default::default(),
                undo: Some(id.into()),
            });
        }
        if req["op"] == "edit"
            && let Some(mutation) = self.patch_parts(scene, &req["pieces"])?
        {
            return Ok(Plan {
                mutation,
                pieces,
                created: Default::default(),
                groups: Default::default(),
                undo: None,
            });
        }
        let ops = self.proposed_ops(scene, &mut pieces, work, library)?;
        let mut trial = scene.clone();
        let mut created = BTreeMap::new();
        let mut groups = BTreeMap::new();
        let mut changed = BTreeSet::new();
        for op in ops {
            trial.apply(&op).map_err(|e| e.to_string())?;
            match op {
                SceneOp::AddGroup { group, .. } => {
                    groups.insert(group.pid, format!("{:032x}", group.pid.0));
                }
                SceneOp::AddPlacement(p) => {
                    let pid = p.placement.pid;
                    changed.insert(pid);
                    created.insert(placement_id(&trial, pid), pid);
                    pieces.remember_note(&trial, pid);
                }
                SceneOp::SetPlacement { pid, .. } => {
                    changed.insert(pid);
                }
                SceneOp::Setting { pid, key, .. } => {
                    changed.insert(pid);
                    if key.as_ref() == sands::key::AREAS {
                        pieces.remember_note(&trial, pid);
                    }
                }
                _ => return Err("Unsupported sketch operation.".into()),
            }
        }
        for (pid, group) in &groups {
            trial
                .apply(&SceneOp::Setting {
                    pid: *pid,
                    key: "canvas.group-id".into(),
                    value: Some(Setting::Text(group.as_str().into())),
                })
                .map_err(|e| e.to_string())?;
        }
        let index = snapshot::Index::new(&trial)?;
        let after = snapshot::capture(&trial, &index, view)?;
        let workspace = snapshot::workspace_id(scene, self.grant.ws);
        let mut mutations = Vec::new();
        for pid in changed {
            let placement = placement_id(&trial, pid);
            let a = after
                .placements
                .iter()
                .find(|p| p.id == placement && p.workspace == workspace)
                .ok_or("Sketch member is unavailable.")?;
            let confirmed = req["op"] == "place"
                && work.placement.is_some()
                && created.get(&placement) == Some(&pid)
                && pieces.placed.contains(&pid);
            if (!confirmed && !pieces.ids.values().any(|id| *id == pid))
                || trial.placements[&pid].room.is_some()
            {
                return Err("Choose a shared sketch piece outside a room.".into());
            }
            let b = before.placements.iter().find(|p| p.id == placement);
            if let Some(b) = b {
                if a.geometry.position != b.geometry.position {
                    mutations.push(Mutation::Move {
                        placement: placement.clone(),
                        workspace,
                        position: a.geometry.position,
                    });
                }
                if a.geometry.size != b.geometry.size {
                    mutations.push(Mutation::Resize {
                        placement: placement.clone(),
                        size: a.geometry.size,
                    });
                }
                if a.component != b.component {
                    mutations.push(Mutation::Configure {
                        placement: placement.clone(),
                        component: a.component.clone(),
                    });
                }
                if a.metadata.target != b.metadata.target {
                    let mut metadata = b.metadata.clone();
                    metadata.target.clone_from(&a.metadata.target);
                    mutations.push(Mutation::SetMetadata {
                        placement: placement.clone(),
                        metadata,
                    });
                }
                api::declaration::token_changes(
                    &mut mutations,
                    workspace,
                    Some(&placement),
                    &b.metadata.tokens,
                    &b.metadata.tokens,
                    &a.metadata.tokens,
                )?;
            } else {
                mutations.push(Mutation::AddWithMetadata {
                    placement: placement.clone(),
                    workspace,
                    geometry: a.geometry.clone(),
                    component: a.component.clone(),
                    metadata: a.metadata.clone(),
                });
            }
            if b.and_then(|p| p.group.as_ref()) != a.group.as_ref() {
                mutations.push(Mutation::Group {
                    placements: vec![placement],
                    group: a.group.clone(),
                });
            }
        }
        if mutations.is_empty() {
            return Err("The requested sketch already matches the workspace.".into());
        }
        Ok(Plan {
            mutation: Mutation::Batch { mutations },
            pieces,
            created,
            groups,
            undo: None,
        })
    }
}

impl Desk {
    pub(super) fn submit(
        &mut self,
        host: &mut Host,
        work: Work,
        view: View,
        sequence: u64,
        scene: Scene,
    ) {
        let prepare = || -> Result<_, String> {
            if self.pending.len() >= 16 {
                return Err("The workspace is busy.".into());
            }
            let index = snapshot::Index::new(&scene)?;
            let state = host.synchronized(&scene, &view, &index)?;
            let session = self
                .sessions
                .get(&work.key())
                .ok_or("Expired workspace grant")?;
            let plan = session.prepare(&scene, &view, &work, &state.snapshot, &self.library)?;
            let id = nucleus::new_uid("request");
            let request = Request::Mutate {
                request_id: id.clone(),
                expected_revision: state.snapshot.revision,
                mutation: plan.mutation.clone(),
            };
            request.validate()?;
            Ok((id, request, plan))
        };
        let (id, request, plan) = match prepare() {
            Ok(plan) => plan,
            Err(e) => return work.fail(&e),
        };
        let engine = host.cell.engine.clone();
        let canvas = self.canvas.clone();
        let live = work.call.live.clone();
        self.pending.insert(
            id.clone(),
            Pending {
                work,
                sequence,
                request: request.clone(),
                plan,
            },
        );
        let complete = self.complete.clone();
        tokio::runtime::Handle::current().spawn(async move {
            let result = engine
                .act_workspace_edit(live, canvas, request)
                .await
                .and_then(|outcome| {
                    let response: Response =
                        serde_json::from_value(outcome.data.ok_or("Missing workspace receipt.")?)
                            .map_err(|e| e.to_string())?;
                    let Response::Receipt { receipt } = response else {
                        return Err("Expected a workspace receipt.".into());
                    };
                    Ok(receipt)
                });
            let _ = complete.send(Completion { id, result }).await;
        });
    }

    pub(in crate::canvas_host) fn authorized(
        &self,
        host: &mut Host,
        call: &Arc<engine::canvas::Call>,
    ) -> Option<Result<Response, String>> {
        let Request::Mutate { request_id, .. } = &call.request else {
            return None;
        };
        let pending = self.pending.get(request_id)?;
        let work = &pending.work;
        if !call.from_workspace(&work.call)
            || call.request != pending.request
            || !work.live()
            || call.is_cancelled()
            || call.context.origin.is_none()
        {
            return Some(Err("This workspace request was not approved.".into()));
        }
        let guard = work.guard();
        let call = call.clone();
        Some(host.read().and_then(|input| {
            if input.0.active != Some(work.grant.ws) || input.1 != pending.sequence {
                return Err(WorkspaceCall::CHANGED.into());
            }
            if work.grant.parts.is_some() {
                let poster = self.poster.as_ref().ok_or("Desktop unavailable.")?;
                let session = self
                    .sessions
                    .get(&work.key())
                    .ok_or("Workspace access expired.")?;
                if !Arc::ptr_eq(&session.grant.live, &work.grant.live)
                    || parts::Inspection::read(host, poster, work)? != session.inspection
                {
                    return Err(WorkspaceCall::CHANGED.into());
                }
                session.inspect(&input.2)?;
            }
            host.apply_received(
                call.request.clone(),
                Box::new(move || guard() && !call.is_cancelled()),
                input,
                &pending.plan.created,
            )
        }))
    }

    pub(in crate::canvas_host) fn finish(&mut self, host: &mut Host, completion: Completion) {
        let Some(Pending { work, plan, .. }) = self.pending.remove(&completion.id) else {
            return;
        };
        let receipt = match completion.result {
            Ok(r) => r,
            Err(e) => return work.fail(&e),
        };
        let (view, _, scene) = match host.read() {
            Ok(input) => input,
            Err(e) => return work.fail(&e),
        };
        let key = work.key();
        let Some(session) = self
            .sessions
            .get_mut(&key)
            .filter(|s| Arc::ptr_eq(&s.grant.live, &work.grant.live))
        else {
            return work.fail("The workspace grant has changed.");
        };
        if !work.live() || view.active != Some(work.grant.ws) {
            return work.fail("Workspace access expired.");
        }
        let index = match snapshot::Index::new(&scene) {
            Ok(index) => index,
            Err(e) => return work.fail(&e),
        };
        let verified = host
            .synchronized(&scene, &view, &index)
            .is_ok_and(|state| state.snapshot.revision == receipt.revision);
        if let Some(prior) = &session.inspection {
            let Some(poster) = &self.poster else {
                return work.fail("Desktop unavailable.");
            };
            match parts::Inspection::read(host, poster, &work) {
                Ok(Some(next)) if prior.same_mount(&next) => session.inspection = Some(next),
                _ => return work.fail(WorkspaceCall::CHANGED),
            }
        }
        let result = match session.accept(&scene, &index, plan, &work, receipt, verified) {
            Ok(result) => result,
            Err(e) => return work.fail(&e),
        };
        let status = result["status"].as_str().unwrap_or("Updated").to_string();
        if let Some(poster) = self.poster.as_ref() {
            let grant = work.grant.clone();
            let sketch = session.sketch();
            poster.post(move |w| access::status(w, key, &grant, status, sketch));
        }
        if work.live() {
            let _ = work.call.reply.send(Ok(result));
        }
    }
}

impl Session {
    pub(super) fn accept(
        &mut self,
        scene: &Scene,
        index: &snapshot::Index,
        mut plan: Plan,
        work: &Work,
        receipt: api::Receipt,
        verified: bool,
    ) -> Answer {
        for id in plan.pieces.groups.values_mut() {
            if let Some(name) = plan.groups.get(id)
                && let Some(actual) = index.groups.get(name)
            {
                *id = *actual;
            }
        }
        plan.pieces
            .ids
            .retain(|_, pid| scene.placements.contains_key(pid));
        plan.pieces
            .groups
            .retain(|_, pid| scene.groups.contains_key(pid));
        plan.pieces
            .written
            .retain(|pid, _| scene.placements.contains_key(pid));
        plan.pieces
            .placed
            .retain(|pid| scene.placements.contains_key(pid));
        self.pieces = plan.pieces;
        if let Some(id) = &plan.undo
            && let Some(prev) = self.receipts.get_mut(id)
        {
            prev.undone = true;
        }
        let mut result = self.inspect(scene)?;
        let req = &work.call.request;
        let alias = req["request_id"].as_str().unwrap_or_default();
        let protein_change = req["op"] == "edit" && req["protein"].is_string();
        let verified = verified
            && (!protein_change
                || self.grant.subject.is_some_and(|pid| {
                    super::super::setting(scene, pid, crate::records::AREA_PROTEIN)
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                        .is_some_and(|stored| stored == req["resolved_query"])
                }));
        if verified && protein_change {
            result["protein"] = req["protein"].clone();
        }
        result["status"] = json!(match req["op"].as_str() {
            _ if !verified => "Edit applied · inspect again before continuing",
            Some("undo") => "Edit undone",
            Some("add") => "Copy added",
            Some("edit") if protein_change => "Relation Protein updated",
            Some("edit") if req["pieces"][0]["parts"].is_array() => "Component updated",
            _ => "Sketch updated",
        });
        if let Some((anchor, entry)) = work.placement
            && verified
            && let Some(item) = plan
                .created
                .values()
                .next()
                .and_then(|id| scene.placements.get(id))
        {
            let location = edits::placement_description(req, anchor);
            let [x, y, _] = item.pos.to_units();
            result["status"] = json!(format!("Placed {} {location}", entry.name));
            let mut placed = json!({"name": entry.name, "kind":entry.kind, "x":x, "y":y});
            if let Some(side) = req.get("side") {
                placed["side"] = side.clone();
            } else if anchor.is_some() && req.get("x").is_none() {
                placed["side"] = "right".into();
            }
            if let Some(protein) = req.get("protein") {
                placed["protein"] = protein.clone();
            }
            result["placed"] = placed;
        }
        result["receipt"] = json!(alias);
        result["flushed"] = json!(receipt.persistence == api::Persistence::Saved);
        result["verified"] = json!(verified);
        self.receipts.insert(
            alias.into(),
            Receipt {
                hash: blake3::hash(req.to_string().as_bytes()),
                result: result.clone(),
                canvas: Some(receipt.request_id),
                undone: false,
                anchor: work
                    .placement
                    .and_then(|(id, _)| id)
                    .map(|id| (id, edits::fingerprint(scene, id))),
                created: plan
                    .created
                    .values()
                    .map(|pid| (*pid, edits::fingerprint(scene, *pid)))
                    .collect(),
            },
        );
        Ok(result)
    }
}
