mod access;
mod actions;
mod edits;
mod parts;
pub(super) use actions::Completion;
#[cfg(test)]
mod tests;
pub(crate) use edits::{free, free_beside};
mod view;
use super::{Host, View, placement_id, saved, snapshot};
use crate::{castles, sands};
pub(crate) use access::{
    Controls, controls, grants, pending, revoke, show_copy, show_sketch, stop, switched, turn,
};
use engine::canvas::WorkspaceCall;
use lince_content::jobs::Poster;
use lince_scene::{Content, Pid, Scene, SceneOp};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tokio::sync::mpsc;

type Key = (String, String);
type Answer = Result<Value, String>;

#[derive(Clone)]
struct Grant {
    ws: Pid,
    subject: Option<Pid>,
    pairing: Option<Pid>,
    existing: Arc<Pieces>,
    label: String,
    editable: bool,
    relation: bool,
    parts: Option<parts::Scope>,
    live: Arc<AtomicBool>,
    images: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
}
impl Grant {
    fn permits(&self, request: &Value) -> bool {
        !self.relation
            || match request["op"].as_str() {
                Some("nearby" | "inspect" | "undo") => true,
                Some("edit") => request["protein"].is_string() && request.get("pieces").is_none(),
                _ => false,
            }
    }

    fn interrupt(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
    fn revoke(&self) {
        self.live.store(false, Ordering::Release);
        self.images.store(false, Ordering::Release);
    }
}

pub(super) struct Work {
    call: WorkspaceCall,
    placement: Option<(Option<Pid>, crate::store::Entry)>,
    grant: Grant,
    generation: u64,
}
impl Work {
    fn key(&self) -> Key {
        (self.call.record.clone(), self.call.thread.clone())
    }
    fn live(&self) -> bool {
        self.call.live.load(Ordering::Acquire)
            && self.grant.live.load(Ordering::Acquire)
            && self.generation == self.grant.generation.load(Ordering::Acquire)
            && !self.call.reply.is_closed()
    }
    fn fail(self, reason: &str) {
        let _ = self.call.reply.send(Err(reason.into()));
    }
    fn guard(&self) -> Box<dyn FnOnce() -> bool + Send> {
        let live = self.call.live.clone();
        let grant = self.grant.clone();
        let generation = self.generation;
        Box::new(move || {
            live.load(Ordering::Acquire)
                && grant.live.load(Ordering::Acquire)
                && generation == grant.generation.load(Ordering::Acquire)
        })
    }
}

#[derive(Default, Clone)]
struct Pieces {
    ids: BTreeMap<String, Pid>,
    placed: BTreeSet<Pid>,
    groups: BTreeMap<String, Pid>,
    written: BTreeMap<Pid, Arc<str>>,
}
struct Receipt {
    canvas: Option<String>,
    hash: blake3::Hash,
    result: Value,
    created: BTreeMap<Pid, blake3::Hash>,
    anchor: Option<(Pid, blake3::Hash)>,
    undone: bool,
}
struct SavedCastle {
    file: String,
    digest: blake3::Hash,
    source_group: Pid,
}
struct Session {
    grant: Grant,
    origin: [f64; 2],
    pieces: Pieces,
    files: BTreeMap<String, SavedCastle>,
    inspection: Option<parts::Inspection>,
    inspected_generation: Option<u64>,
    receipts: BTreeMap<String, Receipt>,
}

impl Session {
    fn sketch(&self) -> Vec<Pid> {
        self.pieces
            .ids
            .values()
            .copied()
            .filter(|id| Some(*id) != self.grant.subject)
            .chain(self.pieces.placed.iter().copied())
            .collect()
    }
}

pub(super) struct Desk {
    canvas: String,
    pending: BTreeMap<String, actions::Pending>,
    complete: mpsc::Sender<actions::Completion>,
    pub(super) completed: mpsc::Receiver<Completion>,
    poster: Option<Poster>,
    library: castles::Library,
    send: mpsc::Sender<Work>,
    sessions: BTreeMap<Key, Session>,
}

pub(super) fn open(
    engine: &engine::Engine,
    poster: Option<Poster>,
    data: PathBuf,
    canvas: String,
) -> (mpsc::Receiver<WorkspaceCall>, mpsc::Receiver<Work>, Desk) {
    let requests = if poster.is_some() {
        engine.attach_workspace()
    } else {
        mpsc::channel(1).1
    };
    let (send, rx) = mpsc::channel(16);
    let (complete, completed) = mpsc::channel(16);
    (
        requests,
        rx,
        Desk {
            canvas,
            pending: Default::default(),
            complete,
            completed,
            poster,
            library: castles::Library::new(&data),
            send,
            sessions: Default::default(),
        },
    )
}

fn kind(p: &lince_scene::Placement) -> Option<&str> {
    match &p.content {
        Content::Native { kind } => Some(kind),
        _ => None,
    }
}

fn relation(scene: &Scene, p: &lince_scene::Placement) -> Option<&'static str> {
    if !matches!(p.content, Content::Area)
        || !crate::store::store_relation(scene, p.pid)
        || super::setting(scene, p.pid, "area.layout") != Some("relation")
        || super::setting(scene, p.pid, super::METADATA).is_some_and(crate::theme::live::private)
        || super::setting(scene, p.pid, "backend.slot").is_some()
        || !parts::shareable(p)
    {
        return None;
    }
    Some(crate::records::RELATION)
}

fn nearby(scene: &Scene, ws: Pid, anchor: Option<Pid>) -> Answer {
    let workspace = &scene.workspaces[&ws];
    let origin = if let Some(id) = anchor {
        scene
            .placements
            .get(&id)
            .filter(|p| p.workspace == ws && kind(p) == Some(crate::fiote::KIND))
            .ok_or("The sending Fiote moved or closed.")?
            .pos
            .to_units()
    } else {
        workspace.cameras.flat.centre.to_units()
    };
    let mut items = Vec::new();
    for &id in &workspace.z_order {
        let Some(p) = scene.placements.get(&id) else {
            continue;
        };
        if Some(id) == anchor
            || p.workspace != ws
            || !parts::shareable(p)
            || snapshot::protected(scene, p)
            || super::setting(scene, id, "backend.slot").is_some()
            || super::setting(scene, id, super::METADATA).is_some_and(crate::theme::live::private)
        {
            continue;
        }
        let Some(k) = kind(p).or_else(|| relation(scene, p)) else {
            continue;
        };
        let [x, y, _] = p.pos.to_units();
        let (dx, dy) = (x - origin[0], y - origin[1]);
        let distance = dx * dx + dy * dy;
        if distance > 4096. * 4096. {
            continue;
        }
        let at = items.partition_point(|(d, _, _, _, _)| *d <= distance);
        if at < 12 {
            items.insert(at, (distance, p, k, dx, dy));
            items.truncate(12);
        }
    }
    let items = items
        .into_iter()
        .map(|(_, p, k, dx, dy)| {
            json!({"placement":placement_id(scene,p.pid),"kind":k,"x":dx,"y":dy,
            "width":p.natural[0],"height":p.natural[1]})
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"relative_to":if anchor.is_some() {"conversation"} else {"view centre"},
        "nearby":items,"scope":"Up to 12 shareable items within 4096 units. Positive x is right, positive y is down. No contents or pixels. Request inspect with the desired placement as subject for separate approval."}),
    )
}

fn matches_subject(scene: &Scene, p: &lince_scene::Placement, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.starts_with("placement_") {
        return placement_id(scene, p.pid).eq_ignore_ascii_case(&q);
    }
    p.summary.title.to_lowercase().contains(&q)
        || kind(p).is_some_and(|k| k.contains(&q))
        || relation(scene, p).is_some_and(|k| q == "relation sand" || k.contains(&q))
}

fn selected_subjects(scene: &Scene, mut turn: access::TurnContext) -> BTreeSet<Pid> {
    if let Some(id) = turn.conversation {
        turn.selected.remove(&id);
        if let Some(group) = scene.placements.get(&id).and_then(|p| p.group) {
            turn.selected.retain(|pid| {
                !scene
                    .placements
                    .get(pid)
                    .is_some_and(|p| p.group == Some(group) && matches!(p.content, Content::Area))
            });
        }
    }
    turn.selected
}

const PAIRING: &str = "Organ pairing in Xeno";

fn pairing_target(scene: &Scene, ws: Pid, pid: Pid) -> bool {
    scene.placements.get(&pid).is_some_and(|p| {
        p.workspace == ws
            && kind(p) == Some(crate::fiote::KIND)
            && super::setting(scene, pid, crate::practice::KEY).is_none()
            && !scene.settings.contains_key(&(pid, "backend.area".into()))
    })
}

fn pairing_candidates(
    scene: &Scene,
    ws: Pid,
    pages: Vec<Pid>,
) -> Result<Vec<access::Candidate>, String> {
    let choices = pages
        .into_iter()
        .filter(|&pid| pairing_target(scene, ws, pid))
        .map(|pid| {
            let [x, y, _] = scene.placements[&pid].pos.to_units();
            access::Candidate {
                pid,
                pairing: true,
                title: format!("{PAIRING} ({x:.0}, {y:.0})"),
                existing: None,
                editable: false,
                relation: false,
                parts: None,
            }
        })
        .collect::<Vec<_>>();
    if choices.is_empty() {
        return Err("Open Add contact or Nearby in Xeno to review pairing.".into());
    }
    Ok(choices)
}

fn candidates(
    scene: &Scene,
    view: &View,
    ws: Pid,
    query: Option<&str>,
) -> Result<Vec<access::Candidate>, String> {
    let q = query.unwrap_or("").trim().to_lowercase();
    let mut choices = Vec::new();
    for &id in &scene.workspaces[&ws].z_order {
        let Some(p) = scene.placements.get(&id) else {
            continue;
        };
        let matches = if q.is_empty() {
            view.selected.contains(&id)
        } else {
            matches_subject(scene, p, &q)
        };
        if !matches {
            continue;
        }
        let relation = relation(scene, p).is_some();
        if snapshot::protected(scene, p) || (kind(p).is_none() && !relation) {
            continue;
        }
        let parts = if relation {
            None
        } else {
            parts::Scope::subject(scene, p)
        };
        if parts::portable(p) && parts.is_none() {
            continue;
        }
        let editable = parts.is_none()
            && matches!(kind(p), Some(sands::SQUARE | sands::TEXT | sands::EDITABLE))
            && parts::shareable(p);
        let [x, y, _] = p.pos.to_units();
        choices.push(access::Candidate {
            pairing: false,
            pid: id,
            title: format!("{} ({x:.0}, {y:.0})", p.summary.title),
            existing: None,
            editable,
            relation,
            parts,
        });
    }
    if choices.iter().any(|c| view.selected.contains(&c.pid)) {
        choices.retain(|c| view.selected.contains(&c.pid));
    }
    if q.is_empty()
        && (2..=128).contains(&choices.len())
        && choices.len() == view.selected.len()
        && let Some(group) = scene.placements[&choices[0].pid].group
        && choices
            .iter()
            .all(|c| c.editable && scene.placements[&c.pid].group == Some(group))
        && scene
            .placements
            .values()
            .filter(|p| p.group == Some(group))
            .count()
            == choices.len()
    {
        let name = scene
            .groups
            .get(&group)
            .and_then(|g| g.name.as_deref())
            .unwrap_or("Selection");
        let mut existing = Pieces::default();
        existing.groups.insert("selection".into(), group);
        for (i, c) in choices.iter().enumerate() {
            existing.ids.insert(format!("piece_{}", i + 1), c.pid);
        }
        return Ok(vec![access::Candidate {
            pairing: false,
            pid: choices[0].pid,
            title: format!("{name} · {} selected Sands", choices.len()),
            editable: true,
            relation: false,
            parts: None,
            existing: Some(Arc::new(existing)),
        }]);
    }
    if choices.len() > 8 {
        return Err("Select one of the matching items first".into());
    }
    if choices.is_empty() && !q.is_empty() {
        return Err("No shareable match. To place a Store Sand or Castle, inspect without a subject, then use place with the Store name and revision.".into());
    }
    if choices.is_empty() && !view.selected.is_empty() {
        return Err(
            "No shareable match. Select the subject or clear selection for a blank sketch.".into(),
        );
    }
    Ok(choices)
}

impl Desk {
    pub(super) fn request(&mut self, host: &mut Host, call: WorkspaceCall) {
        self.sessions
            .retain(|_, s| s.grant.live.load(Ordering::Acquire));
        let key = (call.record.clone(), call.thread.clone());
        if call.request["op"] == "disconnect" && nucleus::valid_uid(&call.record, "mcp") {
            if let Some(session) = self.sessions.remove(&key) {
                session.grant.revoke();
            }
            if let Some(poster) = &self.poster {
                poster.post(move |w| access::remove(w, &key, "MCP connection closed."));
            }
            return;
        }
        if let Some(s) = self.sessions.get(&key) {
            let work = Work {
                call,
                placement: None,
                grant: s.grant.clone(),
                generation: s.grant.generation.load(Ordering::Acquire),
            };
            if !s.grant.permits(&work.call.request) {
                return work.fail("Access is limited to the chosen Relation graph's Protein. Revoke access to choose another task.");
            }
            let replay = work.call.request["request_id"]
                .as_str()
                .is_some_and(|id| s.receipts.contains_key(id));
            if work.call.request["op"] == "nearby" {
                let Some(poster) = &self.poster else {
                    return work.fail("The desktop is unavailable.");
                };
                let send = self.send.clone();
                poster.post(move |w| {
                    access::offer(
                        w,
                        access::Prompt {
                            workspace_name: work.grant.label.clone(),
                            work,
                            choices: Vec::new(),
                            send,
                            reuse: true,
                        },
                    )
                });
            } else if work.call.request["op"] == "place" && !replay {
                let Some(poster) = &self.poster else {
                    return work.fail("The desktop is unavailable.");
                };
                let entry = match edits::store_entry(&work.call.request) {
                    Ok(entry) => entry,
                    Err(e) => return work.fail(e),
                };
                let send = self.send.clone();
                poster.post(move |w| access::offer_placement(w, work, entry, send));
            } else {
                self.handle(host, work);
            }
            return;
        }
        let layout = call.request["op"] == "nearby";
        if !layout && call.request["op"] != "inspect" {
            let _ = call.reply.send(Err(
                "Inspect the subject first. The operator decides here.".into()
            ));
            return;
        }
        let Some(poster) = self.poster.as_ref() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let pairing = call.request["subject"].as_str() == Some(PAIRING);
        poster.post(move |w| {
            let pages = pairing.then(|| crate::geist::control::pairing_pages(w));
            let _ = tx.send((access::subject(w, &key), pages));
        });
        let prepared = host.read().and_then(|(mut view, _, scene)| {
            let (turn, pages) = host.await_reply(rx)?;
            if let Some(turn) = turn {
                if view.active != Some(turn.ws) {
                    return Err("Workspace changed since Send. Choose the subject again.".into());
                }
                view.selected = selected_subjects(&scene, turn);
            }
            let ws = view.active.ok_or("Open a workspace")?;
            if lince_journal::temporary::is(&scene, ws) {
                return Err("Keep this workspace before granting desktop access.".into());
            }
            let name = scene
                .workspaces
                .get(&ws)
                .ok_or("Workspace was removed")?
                .name
                .to_string();
            Ok((
                ws,
                name,
                if layout {
                    Vec::new()
                } else if let Some(pages) = pages {
                    pairing_candidates(&scene, ws, pages)?
                } else {
                    candidates(
                        &scene,
                        &view,
                        ws,
                        call.request.get("subject").and_then(Value::as_str),
                    )?
                },
            ))
        });
        match prepared {
            Err(e) => {
                let _ = call.reply.send(Err(e));
            }
            Ok((ws, workspace_name, choices)) => {
                let work = Work {
                    call,
                    placement: None,
                    generation: 0,
                    grant: Grant {
                        ws,
                        subject: None,
                        pairing: None,
                        existing: Default::default(),
                        editable: false,
                        relation: false,
                        parts: None,
                        label: String::new(),
                        live: Arc::new(AtomicBool::new(true)),
                        images: Default::default(),
                        generation: Default::default(),
                    },
                };
                let send = self.send.clone();
                if let Some(p) = &self.poster {
                    p.post(move |w| {
                        access::offer(
                            w,
                            access::Prompt {
                                work,
                                choices,
                                workspace_name,
                                send,
                                reuse: false,
                            },
                        )
                    });
                }
            }
        }
    }

    pub(super) fn handle(&mut self, host: &mut Host, work: Work) {
        if !work.live() {
            return;
        }
        let Some(poster) = &self.poster else { return };
        let (view, version, scene) = match host.read() {
            Ok(v) => v,
            Err(e) => return work.fail(&e),
        };
        let ws = work.grant.ws;
        if view.active != Some(ws) || !scene.workspaces.contains_key(&ws) {
            return work.fail("Return to the agreed workspace or revoke access and choose another");
        }
        let key = work.key();
        if work.call.request["op"] == "nearby" {
            let (tx, rx) = std::sync::mpsc::channel();
            poster.post(move |w| {
                let _ = tx.send(access::subject(w, &key));
            });
            let result = host.await_reply(rx).and_then(|turn| {
                if turn.as_ref().is_some_and(|t| t.ws != ws) {
                    return Err("The conversation moved. Request the layout again.".into());
                }
                nearby(&scene, ws, turn.and_then(|t| t.conversation))
            });
            if work.live() {
                let _ = work.call.reply.send(result);
            }
            return;
        }
        if self.pending.values().any(|p| p.work.key() == key) {
            return work.fail("Wait for the pending workspace edit to finish.");
        }
        let grant = work.grant.clone();
        let s = self.sessions.entry(key.clone()).or_insert_with(|| Session {
            origin: edits::free(
                &scene,
                ws,
                grant
                    .subject
                    .or_else(|| grant.existing.ids.values().next().copied()),
                [360., 480.],
            ),
            grant: grant.clone(),
            pieces: (*grant.existing).clone(),
            files: Default::default(),
            inspection: None,
            inspected_generation: None,
            receipts: Default::default(),
        });
        if !Arc::ptr_eq(&s.grant.live, &grant.live) {
            return work.fail("This workspace decision expired");
        }
        if let Some(id) = grant.subject {
            let Some(p) = scene
                .placements
                .get(&id)
                .filter(|p| p.workspace == ws && !snapshot::protected(&scene, p))
            else {
                return work.fail("The subject moved or became private. Choose it again.");
            };
            if grant.relation && relation(&scene, p).is_none() {
                return work.fail("The selected Relation graph changed. Choose it again.");
            }
            if grant.editable
                && !matches!(kind(p), Some(sands::SQUARE | sands::TEXT | sands::EDITABLE))
            {
                return work.fail("The subject changed type. Choose it again.");
            }
            s.pieces.ids.insert("subject".into(), id);
        }
        if grant
            .pairing
            .is_some_and(|id| !pairing_target(&scene, ws, id))
        {
            return work.fail("The approved Xeno is no longer available.");
        }
        if let Some(q) = work.call.request["subject"]
            .as_str()
            .filter(|q| !q.trim().is_empty())
            && !(grant.pairing.is_some() && q == PAIRING)
            && !grant
                .subject
                .is_some_and(|id| matches_subject(&scene, &scene.placements[&id], q))
        {
            return work.fail("This grant is for a different subject. Revoke access to change it.");
        }
        let op = work.call.request["op"].as_str().unwrap_or("");
        if op != "inspect" && s.inspected_generation != Some(work.generation) {
            return work.fail(WorkspaceCall::INSPECT_AGAIN);
        }
        if op == "inspect" {
            s.inspection = match parts::Inspection::read(host, poster, &work) {
                Ok(rows) => rows,
                Err(e) => return work.fail(&e),
            };
            s.inspected_generation = Some(work.generation);
        } else if grant.parts.is_some() {
            match parts::Inspection::read(host, poster, &work) {
                Ok(rows) if rows == s.inspection => (),
                _ => return work.fail(WorkspaceCall::CHANGED),
            }
        }
        if op == "inspect" || op == "navigate" {
            let mut answer = match s.inspect(&scene) {
                Ok(v) => v,
                Err(e) => return work.fail(&e),
            };
            answer["selected"] = json!(
                s.pieces
                    .ids
                    .iter()
                    .filter(|(_, id)| view.selected.contains(*id))
                    .map(|(alias, _)| alias)
                    .collect::<Vec<_>>()
            );
            answer["receipts"] = json!(
                s.receipts
                    .iter()
                    .map(|(id, r)| json!({
                        "id":id,"status":r.result["status"],"undone":r.undone,
                        "can_undo":!r.undone && r.canvas.is_some()
                    }))
                    .collect::<Vec<_>>()
            );
            let nav = op == "navigate";
            let organ = grant.pairing.is_some();
            let page = work.call.request["page"].as_str().map(str::to_owned);
            if nav && (!organ || page.is_none()) {
                return work.fail("Choose a listed Organ destination");
            }
            let sketch = s.sketch();
            poster.post(move |w| {
                if !work.live() || w.gated() || crate::workspace::active(w) != Some(ws) {
                    return work.fail("Workspace is no longer available");
                }
                if let Some(id) = grant
                    .subject
                    .or(grant.pairing)
                    .filter(|_| grant.parts.is_none() && !grant.relation)
                {
                    let Some(item) = w
                        .ext::<crate::areas::Placed>()
                        .and_then(|map| map.item_of(id))
                    else {
                        return work.fail("The subject is not mounted");
                    };
                    let controls = if organ {
                        crate::geist::control::pairing_controls(
                            w,
                            item,
                            if nav { page.as_deref() } else { None },
                        )
                    } else {
                        crate::geist::control::workspace_controls(w, item, None)
                    };
                    match controls {
                        Ok(value) => answer["controls"] = value,
                        Err(e) => return work.fail(&e),
                    }
                }
                access::status(w, key, &grant, "Access on".into(), sketch);
                if work.live() {
                    let _ = work.call.reply.send(Ok(answer));
                }
            });
            return;
        }
        if s.needs_action(&work.call.request) {
            return self.submit(host, work, view, version, scene);
        }
        let result = if op == "view" {
            s.view(host, &work, &scene, poster)
        } else {
            s.save_or_replay(host, &work, &scene, &self.library)
        };
        let status = match &result {
            Ok(v) => v["status"].as_str().unwrap_or("Updated").to_owned(),
            Err(_) => "Paused · check request".to_owned(),
        };
        let saved = op == "save" && result.is_ok();
        let sketch = s.sketch();
        let generation = work.generation;
        poster.post(move |w| {
            if saved && let Some(castles) = w.ext::<lince_components::castles::Castles>() {
                castles.refresh(w);
            }
            if generation == grant.generation.load(Ordering::Acquire) {
                access::status(w, key, &grant, status, sketch)
            }
        });
        if work.live() {
            let _ = work.call.reply.send(result);
        } else {
            work.fail("Workspace permission expired");
        }
    }
}
