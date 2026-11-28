//! The local Cell's canvas endpoint. Scene reads, conversion and receipt history
//! live on a worker. The Stage only supplies view facts and replays accepted edits.
mod apply;
mod factories;
pub(crate) mod physical;
mod snapshot;
pub(crate) mod balloon;
mod authoring;
pub(crate) mod kanban;
pub(crate) mod native_parts;
pub(crate) mod topology;

use crate::adding::{Adder, NewItem};
use lince_journal::Sender;
use lince_scene::{Batch, Pid, Scene, SceneOp, Text, Value};
use nucleus::canvas as api;
use std::{collections::BTreeSet, sync::{Arc, mpsc}, time::Duration};
use tokio::{runtime::Handle, task::JoinHandle};

const STATE: &str = "canvas.action-history";
const SAVED_ID: &str = "canvas.placement-id";
const COMPONENT: &str = "canvas.component";
const METADATA: &str = "canvas.metadata";

pub(crate) struct View {
    pub active: Option<Pid>,
    pub selected: BTreeSet<Pid>,
    pub locked: bool,
}

fn uid(kind: &str, pid: Pid) -> String {
    format!("{kind}_{}", nucleus::ulid_from(pid.unix_ms(), pid.0))
}

fn setting<'a>(scene: &'a Scene, pid: Pid, key: &str) -> Option<&'a str> {
    match scene.settings.get(&(pid, key.into())) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

fn saved(scene: &Scene, pid: Pid) -> Option<NewItem> {
    Some(NewItem {
        placement: scene.placements.get(&pid)?.clone(),
        area: scene.areas.get(&pid).cloned(),
        settings: scene.settings_of(pid).map(|(k,v)| (k.clone(),v.clone())).collect(),
    })
}

fn placement_id(scene: &Scene, pid: Pid) -> String {
    setting(scene,pid,SAVED_ID).filter(|s| nucleus::valid_uid(s,"placement"))
        .map(str::to_owned).unwrap_or_else(|| uid("placement",pid))
}

pub(crate) fn start(rt: &Handle, cell:cell::CellRuntime, adder: Adder, home: Pid, writer: Sender, mut panel: tokio::sync::mpsc::Receiver<topology::Job>, assets: std::path::PathBuf) -> Result<JoinHandle<()>, String> {
    let registry = Arc::new(factories::registry());
    let mut receiver = cell.engine.register_canvas(uid("canvas",home), "Lince canvas".into(),registry.clone())?;
    let mut presentations = cell.engine.subscribe_components();
    let mut host = Host { adder, writer, registry, assets,cell,clock:std::time::Instant::now(),physical:Default::default(),state:None };
    Ok(rt.spawn(async move {
        loop {
            let request = tokio::select! {
                Some(job) = panel.recv() => Input::Ui(job),
                _ = tokio::time::sleep(Duration::from_millis(175)), if !host.physical.is_empty()=>Input::Tick,
                call = receiver.recv() => match call {
                    Some(call) => Input::Action(Arc::new(call)),
                    None => return,
                },
                message = presentations.recv() => match message {
                    Ok(message) => Input::Present(message),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                },
            };
            let task = tokio::task::spawn_blocking(move || {
                match request {
                    Input::Ui(topology::Job::Edit(job))=>topology::handle(&mut host,job),
                    Input::Ui(topology::Job::Physical(job))=>physical::handle(&mut host,job),
                    Input::Tick=>physical::tick(&mut host),
                    Input::Action(call) => {
                        let response = host.action(&call);
                        if let Ok(call) = Arc::try_unwrap(call) { let _ = call.complete(response); }
                    }
                    Input::Present(message) => if let Err(e) = host.present(message) {
                        eprintln!("lince-next: could not present the component: {e}");
                    },
                }
                host
            });
            let Ok(next) = task.await else { return };
            host = next;
        }
    }))
}

enum Input { Ui(topology::Job), Tick, Action(Arc<engine::canvas::Call>), Present(nucleus::component::Presentation) }
struct Host {
    assets:std::path::PathBuf,
    cell:cell::CellRuntime,
    clock:std::time::Instant,
    physical:std::collections::BTreeMap<Pid,physical::Session>,
    adder: Adder,
    writer: Sender,
    registry: Arc<Vec<api::Descriptor>>,
    state: Option<api::State>,
}

impl Host {
    fn await_reply<T>(&mut self, answer: mpsc::Receiver<T>) -> Result<T,String> {
        // The writer belongs to this worker. Backpressure can leave the request
        // on its sender until space opens, so continue pumping it while waiting.
        let start = std::time::Instant::now();
        loop {
            self.writer.pump();
            match answer.recv_timeout(Duration::from_millis(10)) {
                Ok(v) => return Ok(v),
                Err(mpsc::RecvTimeoutError::Timeout) if start.elapsed() < Duration::from_secs(5) => (),
                _ => return Err("The scene did not acknowledge the request.".into()),
            }
        }
    }

    fn read(&mut self) -> Result<(View,u64,Scene),String> {
        let view = self.adder.canvas_view().ok_or("The canvas is closed.")?;
        let view = self.await_reply(view)?;
        if view.locked { return Err("Unlock the canvas to use it.".into()); }
        let answer = self.writer.read_version();
        let (version, scene) = self.await_reply(answer)?;
        Ok((view,version,scene))
    }

    fn commit(&mut self, version: u64, ops: Vec<SceneOp>, refresh: Vec<NewItem>, scene: &Scene, live: Box<dyn FnOnce()->bool + Send>) -> Result<bool,String> {
        // A fresh user-action group, disjoint from Stage and ordinary Program groups.
        let group = (1u64 << 62) | (Pid::generate().0 as u64 & ((1u64 << 62)-1));
        for op in &ops {
            let content=match op{SceneOp::AddPlacement(n)=>Some(&n.placement.content),SceneOp::SetPlacement{value:lince_scene::PlacementValue::Content(c),..}=>Some(c),_=>None};
            let package=match content{Some(lince_scene::Content::Model{source})=>Some((source,lince_world::records::AssetKind::Model)),
                Some(lince_scene::Content::Splat{source})=>Some((source,lince_world::records::AssetKind::Splats)),_=>None};
            if let Some((id,kind))=package && (!lince_scene::spatial::is_asset_id(id) || lince_world::records::asset_source(&self.assets.join(id.as_ref()),kind).is_none()) {
                return Err("Choose a model or splat package imported in this installation.".into());
            }
        }
        let reply = self.writer.commit(version, live, Batch { group, ops: ops.clone() });
        self.await_reply(reply)??;
        let mut updated=BTreeSet::new();
        let mut created=BTreeSet::new();
        for op in &ops {match op {
            SceneOp::AddWorkspace(new)=>{updated.insert(new.workspace.pid);created.insert(new.workspace.pid);}
            SceneOp::SetWorkspace{pid,..}=>{updated.insert(*pid);}
            SceneOp::Setting{pid,key,..} if key.as_ref()==crate::workspace::TRASHED=>{updated.insert(*pid);}
            _=>(),
        }}
        if !updated.is_empty() {
            let mut after=scene.clone();
            for op in &ops {after.apply(op).map_err(|e|e.to_string())?;}
            let updates=updated.iter().filter_map(|pid|after.workspaces.get(pid).map(|w|crate::workspace::Saved::of(&after,w))).collect();
            // Placements follow in the replay, using the workspace already held by Stage.
            let loads=created.into_iter().map(|pid| {
                let mut only=Scene::new();
                if let Some(ws)=after.workspaces.get(&pid){only.workspaces.insert(pid,ws.clone());}
                crate::spaces::Load::of(&only,pid,Pid::NIL)
            }).collect();
            self.adder.canvas_spaces(updates,loads);
        }
        if !self.adder.canvas_edits(ops,refresh) { return Err("Scene saved while the canvas was closing.".into()); }
        Ok(self.writer.flush_blocking(Duration::from_secs(2)).is_ok())
    }

    fn action(&mut self, call: &Arc<engine::canvas::Call>) -> Result<api::Response,String> {
        if call.is_cancelled() {return Err("Canvas request expired.".into());}
        let call=call.clone();
        self.apply_request(call.request.clone(),Box::new(move||!call.is_cancelled()))
    }
    fn apply_request(&mut self,request:api::Request,live:Box<dyn FnOnce()->bool+Send>)->Result<api::Response,String>{
        let (view, version, scene) = self.read()?;
        let mut index = snapshot::Index::new(&scene)?;
        let current = snapshot::capture(&scene,&index,&view)?;
        let mut previous = self.state.clone().or_else(|| {
            let mut recovered:api::State=serde_json::from_str(setting(&scene,Pid::NIL,STATE)?).ok()?;
            recovered.mark_saved_through(recovered.snapshot.revision);
            Some(recovered)
        });
        if let Some(state) = &mut previous {
            state.refresh_registry(self.registry.clone())?;
            state.synchronize(current)?;
        } else {
            previous = Some(api::State::new(current,self.registry.clone())?);
        }
        let mut next = previous.ok_or("Canvas history is unavailable.")?;
        let before = next.snapshot.clone();
        let mut response = next.handle(&request)?;
        if let (api::Request::InspectElement {offset,limit,..},api::Response::Element {element}) = (&request,&mut response) {
            let pid=index.items[&element.placement.id];
            if matches!(api::authoring::base(&element.placement.component),api::Component::Native{..}) && !snapshot::protected(&scene,&scene.placements[&pid]) {
                let parts=self.adder.canvas_parts(pid).ok_or("Canvas closed.")?;
                let parts=self.await_reply(parts)?;
                element.total_parts=parts.len();
                element.next_offset=(offset.saturating_add(*limit)<parts.len()).then(||offset+limit);
                element.parts=parts.into_iter().skip(*offset).take(*limit).collect();
            } else {authoring::inspect(element,*offset,*limit);}
        }
        if next.snapshot != before {
            for a in &next.snapshot.placements{
                let api::Component::Authored{base,edits}=&a.component else{continue};
                if !matches!(&**base,api::Component::Native{..}){continue;}
                let old=before.placements.iter().find(|p|p.id==a.id);
                if old.is_some_and(|p|p.component==a.component){continue;}
                // Copies and Organ documents carry a source already validated on this installation.
                let source=old.or_else(||before.placements.iter().find(|p|api::authoring::base(&p.component)==base.as_ref())).ok_or("Mount the native base before editing its live parts.")?;
                let pid=index.items[&source.id];
                if snapshot::protected(&scene,&scene.placements[&pid]){return Err("This component owns a private draft or a managed control.".into());}
                let parts=self.adder.canvas_parts(pid).ok_or("Canvas closed.")?;
                let parts=self.await_reply(parts)?;
                if parts.is_empty(){return Err("Show the native component to inspect and edit its live parts.".into());}
                native_parts::validate(&parts,edits)?;
            }
            let mut changes = apply::plan(&scene,&mut index,&before,&next.snapshot)?;
            let body = serde_json::to_string(&next).map_err(|e|e.to_string())?;
            changes.ops.push(SceneOp::Setting { pid: Pid::NIL, key: STATE.into(), value: Some(Value::Text(body.into())) });
            let durable = self.commit(version,changes.ops,changes.refresh,&scene,live)?;
            if let Some(ws) = changes.show { self.adder.show(ws,None); }
            if durable && let api::Response::Receipt { receipt } = &mut response {
                next.mark_saved(&receipt.request_id)?;
                receipt.persistence=api::Persistence::Saved;
            }
        }
        self.state = Some(next);
        Ok(response)
    }

    fn present(&mut self, message:nucleus::component::Presentation) -> Result<(),String> {
        let (view,version,scene) = self.read()?;
        let (ops,refresh) = balloon::plan(&scene,view.active.ok_or("No active workspace.")?,message)?;
        if !ops.is_empty() { self.commit(version,ops,refresh,&scene,Box::new(||true))?; }
        Ok(())
    }
}
