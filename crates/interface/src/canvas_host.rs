mod apply;
mod authoring;
pub(crate) mod checkpoint;
pub(crate) mod balloon;
pub(crate) mod compose;
pub(crate) mod desk;
mod environment;
mod editor;
mod factories;
pub(crate) use factories::area_effects::review as review_area_crossing;
mod history;
pub(crate) mod inspector;
mod item;
pub(crate) mod kanban;
#[path = "window/layout.rs"]
mod layout;
#[path = "window/crossings.rs"]
mod crossings;
#[path = "window/native.rs"]
pub(crate) mod native;
pub(crate) mod native_parts;
pub(crate) mod physical;
mod snapshot;
mod tiling;
pub(crate) use snapshot::workspace_id;
#[cfg(test)]
pub(crate) mod mounted_tests;
pub(crate) mod topology;

use crate::adding::{Adder, NewItem};
use lince_journal::Sender;
use lince_journal::service::CommitError;
use lince_scene::{Batch, Pid, Scene, SceneOp, Text, Value};
use nucleus::canvas as api;
use std::{
    collections::BTreeSet,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::{runtime::Handle, task::JoinHandle};

const STATE: &str = "canvas.action-history";
pub(crate) const SAVED_ID: &str = "canvas.placement-id";
pub(crate) const COMPONENT: &str = "canvas.component";
pub(crate) const METADATA: &str = "canvas.metadata";

#[derive(Clone)]
pub(crate) struct View {
    pub output: u8,
    pub active: Option<Pid>,
    pub selected: BTreeSet<Pid>,
    pub locked: bool,
}

pub(crate) fn uid(kind: &str, pid: Pid) -> String {
    format!("{kind}_{}", nucleus::ulid_from(pid.unix_ms(), pid.0))
}

fn setting<'a>(scene: &'a Scene, pid: Pid, key: &str) -> Option<&'a str> {
    match scene.settings.get(&(pid, key.into())) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

pub(crate) fn saved(scene: &Scene, pid: Pid) -> Option<NewItem> {
    Some(NewItem {
        placement: scene.placements.get(&pid)?.clone(),
        area: scene.areas.get(&pid).cloned(),
        settings: scene
            .settings_of(pid)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    })
}

fn placement_id(scene: &Scene, pid: Pid) -> String {
    setting(scene, pid, SAVED_ID)
        .filter(|s| nucleus::valid_uid(s, "placement"))
        .map(str::to_owned)
        .unwrap_or_else(|| uid("placement", pid))
}

pub(crate) fn start(
    rt: &Handle,
    cell: cell::CellRuntime,
    adder: Adder,
    home: Pid,
    writer: Sender,
    mut panel: tokio::sync::mpsc::Receiver<topology::Job>,
    poster: Option<lince_content::jobs::Poster>,
    data: std::path::PathBuf,
    assets: std::path::PathBuf,
    output_display: Option<physical::Display>,
) -> Result<JoinHandle<()>, String> {
    let registry = Arc::new(factories::registry());
    let mut receiver = cell.engine.register_canvas(
        uid("canvas", home),
        "Lince canvas".into(),
        registry.clone(),
    )?;
    let mut presentations = cell.engine.subscribe_components();
    let (mut requests, mut approved, mut desktop) = desk::open(&cell.engine, poster, data, uid("canvas",home));
    let mut local = native::Controller::new(&adder, home);
    let mut host = Host {
        editor: receiver.editor(),
        adder,
        writer,
        registry,
        assets,
        output_display,
        cell,
        clock: std::time::Instant::now(),
        physical: Default::default(),
        state: None,
        topology_seen: Default::default(),
    };
    Ok(rt.spawn(async move {
        let mut physical_ticks = tokio::time::interval(Duration::from_millis(175));
        physical_ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let request = tokio::select! {
                event = local.next() => Input::Native(event),
                Some(call) = requests.recv() => Input::Access(call),
                Some(work) = approved.recv() => Input::Work(work),
                Some(done) = desktop.completed.recv() => Input::Completed(done),
                Some(job) = panel.recv() => Input::Ui(Box::new(job)),
                _ = physical_ticks.tick(), if host.physical.values().any(physical::Session::active)=>Input::Tick,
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
                    Input::Ui(job) => match *job {
                        topology::Job::Edit(job) => topology::handle(&mut host, job),
                        topology::Job::Physical(job) => physical::handle(&mut host, job),
                        topology::Job::Planar(job) => kanban::gesture::handle(&mut host, job),
                        topology::Job::Item(job) => item::handle(&mut host, job),
                        topology::Job::Behavior(job) => topology::behavior::handle(&mut host, job),
                        topology::Job::Kanban(job) => kanban::arrange::handle(&mut host, job),
                        topology::Job::Compose(job) => compose::handle(&mut host, job),
                    },
                    Input::Native(event) => local.handle(&mut host, event),
                    Input::Tick=>physical::tick(&mut host),
                    Input::Access(call)=>desktop.request(&mut host,call),
                    Input::Work(work)=>desktop.handle(&mut host,work),
                    Input::Completed(done)=>desktop.finish(&mut host, done),
                    Input::Action(call) => {
                        let response = local.authorized(&mut host, &call)
                            .or_else(|| desktop.authorized(&mut host, &call))
                            .unwrap_or_else(|| host.action(&call));
                        if let Ok(call) = Arc::try_unwrap(call) { let _ = call.complete(response); }
                    }
                    Input::Present(message) => if let Err(e) = host.present(message) {
                        eprintln!("lince-interface: could not present the component: {e}");
                    },
                }
                (host, desktop, local)
            });
            let Ok(next) = task.await else { return };
            (host, desktop, local) = next;
        }
    }))
}

enum Input {
    Native(native::Event),
    Access(engine::canvas::WorkspaceCall),
    Work(desk::Work),
    Completed(desk::Completion),
    Ui(Box<topology::Job>),
    Tick,
    Action(Arc<engine::canvas::Call>),
    Present(nucleus::component::Presentation),
}
struct Host {
    editor: engine::canvas::Editor,
    output_display: Option<physical::Display>,
    assets: std::path::PathBuf,
    cell: cell::CellRuntime,
    clock: std::time::Instant,
    physical: std::collections::BTreeMap<Pid, physical::Session>,
    adder: Adder,
    writer: Sender,
    registry: Arc<Vec<api::Descriptor>>,
    state: Option<api::State>,
    topology_seen: std::collections::HashMap<Pid, Vec<(u64, Scene)>>,
}

impl Host {
    fn await_reply<T>(&mut self, answer: mpsc::Receiver<T>) -> Result<T, String> {
        Self::wait_for_writer(&mut self.writer, answer)
    }

    fn wait_for_writer<T>(writer: &mut Sender, answer: mpsc::Receiver<T>) -> Result<T, String> {
        let start = std::time::Instant::now();
        loop {
            writer.pump();
            match answer.recv_timeout(Duration::from_millis(10)) {
                Ok(v) => return Ok(v),
                Err(mpsc::RecvTimeoutError::Timeout)
                    if start.elapsed() < Duration::from_secs(5) =>
                {
                    ()
                }
                _ => return Err("The scene did not acknowledge the request.".into()),
            }
        }
    }

    fn view(&mut self) -> Result<View, String> {
        let view = self.adder.canvas_view().ok_or("The canvas is closed.")?;
        let view = self.await_reply(view)?;
        if view.locked {
            return Err("Unlock the canvas to use it.".into());
        }
        Ok(view)
    }

    fn read(&mut self) -> Result<(View, u64, Scene), String> {
        let view = self.view()?;
        let answer = self.writer.read_version();
        let (version, scene) = self.await_reply(answer)?;
        Ok((view, version, scene))
    }

    fn commit(
        &mut self,
        version: u64,
        mut ops: Vec<SceneOp>,
        refresh: Vec<NewItem>,
        scene: &Scene,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Result<bool, CommitError> {
        let group = (1u64 << 62) | (Pid::generate().0 as u64 & ((1u64 << 62) - 1));
        for op in &ops {
            let content = match op {
                SceneOp::AddPlacement(n) => Some(&n.placement.content),
                SceneOp::SetPlacement {
                    value: lince_scene::PlacementValue::Content(c),
                    ..
                } => Some(c),
                _ => None,
            };
            let package = match content {
                Some(lince_scene::Content::Model { source }) => {
                    Some((source, lince_world::records::AssetKind::Model))
                }
                Some(lince_scene::Content::Splat { source }) => {
                    Some((source, lince_world::records::AssetKind::Splats))
                }
                _ => None,
            };
            if let Some((id, kind)) = package
                && (!lince_scene::spatial::is_asset_id(id)
                    || lince_world::records::asset_source(&self.assets.join(id.as_ref()), kind)
                        .is_none())
            {
                return Err(CommitError::Refused(
                    "Choose a model or splat package imported in this installation.".into(),
                ));
            }
        }
        let reply = self.writer.commit_status(
            version,
            live,
            Batch {
                group,
                ops: ops.clone(),
            },
        );
        let persistent = self.await_reply(reply)??;
        let mut updated = BTreeSet::new();
        let mut created = BTreeSet::new();
        let scale = scene.workspaces.keys().any(|pid| {
            scene.settings.contains_key(&(*pid, api::declaration::space::KEY.into()))
        });
        for op in &ops {
            match op {
                SceneOp::AddWorkspace(new) => {
                    updated.insert(new.workspace.pid);
                    created.insert(new.workspace.pid);
                }
                SceneOp::SetWorkspace { pid, .. } => {
                    updated.insert(*pid);
                }
                SceneOp::AddPlacement(new) if scale => {
                    updated.insert(new.placement.workspace);
                }
                SceneOp::Stack { pid, workspace, .. } if scale => {
                    updated.insert(*workspace);
                    updated.extend(scene.placements.get(pid).map(|p| p.workspace));
                }
                SceneOp::RemovePlacement(pid)
                | SceneOp::SetSpatial { pid, .. }
                | SceneOp::SetPlacement { pid, .. } if scale => {
                    updated.extend(scene.placements.get(pid).map(|p| p.workspace));
                }
                SceneOp::Setting { pid, key, .. } if matches!(key.as_ref(),crate::workspace::TRASHED|crate::workspace::config::RULES|api::declaration::space::KEY) => {
                    updated.insert(*pid);
                }
                _ => (),
            }
        }
        if !updated.is_empty() {
            let mut after = scene.clone();
            for op in &ops {
                after.apply(op).map_err(|e| e.to_string())?;
            }
            let updates = updated
                .iter()
                .filter_map(|pid| {
                    after
                        .workspaces
                        .get(pid)
                        .map(|w| crate::workspace::Saved::of(&after, w))
                })
                .collect();
            let mut installed = BTreeSet::new();
            let loads = created
                .into_iter()
                .map(|pid| {
                    let load = crate::spaces::Load::of(&after, pid, Pid::NIL)
                        .with_world(&after, &self.assets);
                    installed.extend(
                        after
                            .workspaces
                            .get(&pid)
                            .into_iter()
                            .flat_map(|w| w.z_order.iter().copied()),
                    );
                    load
                })
                .collect();
            ops.retain(
                |op| !matches!(op,SceneOp::AddPlacement(p) if installed.contains(&p.placement.pid)),
            );
            self.adder.canvas_spaces(updates, loads);
        }
        if !self.adder.canvas_edits(ops, refresh) {
            return Err(CommitError::Refused(
                "Scene saved while the canvas was closing.".into(),
            ));
        }
        Ok(persistent && self.writer.flush_blocking(Duration::from_secs(2)).is_ok())
    }

    fn action(&mut self, call: &Arc<engine::canvas::Call>) -> Result<api::Response, String> {
        if call.is_cancelled() {
            return Err("Canvas request expired.".into());
        }
        if call.context.origin.is_some()
            && self.cell.engine.workspace_attached()
            && !matches!(&call.request, api::Request::Registry)
        {
            return Err("Use lince_workspace with the operator's desktop permission.".into());
        }
        if let api::Request::Scene { workspace, query } = &call.request {
            call.request.validate()?;
            let (view, _, scene) = self.read()?;
            let ws = view.active.ok_or("No active workspace.")?;
            if lince_journal::temporary::is(&scene, ws) {
                return Err("Keep this workspace before using a saved scene document.".into());
            }
            if snapshot::workspace_id(&scene, ws) != *workspace {
                return Err("Open the requested scene in the active workspace.".into());
            }
            let (reply, result) = mpsc::channel();
            let task = crate::scene_doc::canvas::Task {
                workspace: ws,
                query: query.clone(),
                origin: call.context.origin.clone(),
                call: Arc::downgrade(call),
                canvas: crate::scene_doc::bridge::Canvas {
                    active: Some(ws),
                    scene: Some(crate::scene_doc::bridge::Rows::from(scene)),
                    ..Default::default()
                },
                reply,
            };
            if !self.adder.canvas_document(task) {
                return Err("Canvas closed.".into());
            }
            return self.await_reply(result)?;
        }
        let call = call.clone();
        self.apply_request(call.request.clone(), Box::new(move || !call.is_cancelled()))
    }
    fn apply_request(
        &mut self,
        request: api::Request,
        live: Box<dyn FnOnce() -> bool + Send>,
    ) -> Result<api::Response, String> {
        let input = self.read()?;
        self.apply_received(request, live, input, &Default::default())
    }

    fn synchronized(&self, scene: &Scene, view: &View, index: &snapshot::Index) -> Result<api::State, String> {
        let current = snapshot::capture(scene, index, view)?;
        match self.state.clone() {
            Some(mut state) => {
                state.refresh_registry(self.registry.clone())?;
                state.synchronize(current)?;
                Ok(state)
            }
            None => history::recover(scene, current, self.registry.clone()),
        }
    }

    fn apply_received(
        &mut self,
        request: api::Request,
        live: Box<dyn FnOnce() -> bool + Send>,
        input: (View,u64,Scene),
        reserved: &std::collections::BTreeMap<String,Pid>,
    ) -> Result<api::Response, String> {
        self.apply_received_with(request, live, input, reserved, None)
    }

    fn apply_received_with(
        &mut self,
        request: api::Request,
        mut live: Box<dyn FnOnce() -> bool + Send>,
        (view, version, scene): (View,u64,Scene),
        reserved: &std::collections::BTreeMap<String,Pid>,
        prepared: Option<(&mut native::Plan, snapshot::Index)>,
    ) -> Result<api::Response, String> {
        let (native, mut index) = match prepared {
            Some((plan, index)) => (Some(plan), index),
            None => (None, snapshot::Index::new(&scene)?),
        };
        if let api::Request::Export { placement, .. } = &request
            && index.items.get(placement).and_then(|p| scene.placements.get(p))
                .is_some_and(|p| lince_journal::temporary::is(&scene, p.workspace))
        {
            return Err("Keep this workspace before exporting its components.".into());
        }
        let mut next = if native.is_some() {
            self.state.clone().ok_or("The local canvas was closed.")?
        } else {
            self.synchronized(&scene, &view, &index)?
        };
        for (id,pid) in reserved {
            if index.items.insert(id.clone(), *pid).is_some() || scene.placements.contains_key(pid) {
                return Err("The proposed placement identity is no longer available.".into());
            }
        }
        let before = next.snapshot.clone();
        let mut response = next.handle(&request)?;
        if matches!(&request, api::Request::Inspect {workspace: None, offset: 0, ..}) {
            self.adder.setup.observe(&scene, &index.spaces, before.revision);
        }
        if let (
            api::Request::InspectElement { offset, limit, .. },
            api::Response::Element { element },
        ) = (&request, &mut response)
        {
            let pid = index.items[&element.placement.id];
            if matches!(
                api::authoring::base(&element.placement.component),
                api::Component::Native { .. }
            ) && scene
                .placements
                .get(&pid)
                .is_some_and(|p| !snapshot::protected(&scene, p))
            {
                let parts = self.adder.canvas_parts(pid).ok_or("Canvas closed.")?;
                let parts = self.await_reply(parts)?;
                element.total_parts = parts.len();
                element.next_offset =
                    (offset.saturating_add(*limit) < parts.len()).then(|| offset + limit);
                element.parts = parts.into_iter().skip(*offset).take(*limit).collect();
            } else {
                authoring::inspect(element, *offset, *limit);
            }
        }
        if next.snapshot != before {
            for a in &next.snapshot.placements {
                let api::Component::Authored { base, edits } = &a.component else {
                    continue;
                };
                if !matches!(&**base, api::Component::Native { .. }) {
                    continue;
                }
                let old = before.placements.iter().find(|p| p.id == a.id);
                if old.is_some_and(|p| p.component == a.component) {
                    continue;
                }
                let source = old
                    .or_else(|| {
                        before
                            .placements
                            .iter()
                            .find(|p| api::authoring::base(&p.component) == base.as_ref())
                    })
                    .ok_or("Mount the native base before editing its live parts.")?;
                let pid = index.items[&source.id];
                if scene
                    .placements
                    .get(&pid)
                    .is_none_or(|p| snapshot::protected(&scene, p))
                {
                    return Err("This component owns a private draft or a managed control.".into());
                }
                let parts = self.adder.canvas_parts(pid).ok_or("Canvas closed.")?;
                let parts = self.await_reply(parts)?;
                if parts.is_empty() {
                    return Err(
                        "Show the native component to inspect and edit its live parts.".into(),
                    );
                }
                native_parts::validate(&parts, edits)?;
            }
            let geometry = native.as_deref()
                .and_then(|plan| plan.geometry(&scene, &index, &before, &next.snapshot));
            let direct = geometry.is_some();
            let mut changes = match geometry {
                Some(changes) => changes,
                None => match native.as_deref().and_then(|plan| plan.gesture()).map(|g| &g.edit) {
                    Some(lince_stage::shell::LayoutEdit::Remove(ids)) =>
                        apply::plan_with_removals(&scene, &mut index, &before, &next.snapshot, ids)?,
                    _ => apply::plan(&scene, &mut index, &before, &next.snapshot)?,
                },
            };
            if let api::Request::Mutate { mutation, .. } = &request {
                let api::Response::Receipt { receipt } = &response else {
                    return Err("Missing canvas receipt.".into());
                };
                if let Some(setup) = self.adder.setup.record(
                    &scene, &index.spaces, before.active_workspace, &request, receipt,
                )? {
                    changes.ops.push(setup.operation);
                    live = Box::new(move || live() && (setup.live)());
                }
                layout::plan(
                    &scene, &index, &before, &next.snapshot,
                    (mutation, receipt), native.is_some(), &mut changes,
                )?;
                for member in mutation.operations() {
                    if let api::Mutation::Duplicate { placement, copy, .. } = member
                        && let (Some(&source), Some(&target)) =
                            (index.items.get(placement), index.items.get(copy))
                    {
                        if let Some(from) = scene.placements.get(&source)
                            && let Some(to) = next.snapshot.placements.iter().find(|p| &p.id == copy)
                            && let Some(&ws) = index.spaces.get(&to.workspace)
                            && ws != from.workspace
                            && (lince_journal::temporary::is(&scene, ws)
                                || lince_journal::temporary::is(&scene, from.workspace))
                        {
                            return Err("Keep this workspace before copying placements between workspaces.".into());
                        }
                        apply::duplicate_sand(&scene, source, target, &mut changes);
                    }
                }
            }
            if let Some(plan) = native.as_deref() {
                plan.adjust(&scene, &mut changes)?;
            }
            if !direct {
                let mut normalized = scene.clone();
                for op in &changes.ops {
                    normalized.apply(op).map_err(|e| e.to_string())?;
                }
                let reviews = crossings::check(
                    self, &scene, &normalized, &request, native.as_deref(),
                    &mut changes.ops,
                )?;
                if !reviews.is_empty() {
                    live = Box::new(move || live() && reviews.iter().all(|review| review.valid()));
                }
                let normalized_index = snapshot::Index::new(&normalized)?;
                let active = changes.show.or(view.active);
                let normalized_view = View {
                    output: view.output,
                    active,
                    selected: view.selected.clone(),
                    locked: false,
                };
                next.normalize_applied_snapshot(snapshot::capture(
                    &normalized,
                    &normalized_index,
                    &normalized_view,
                )?)?;
            }
            changes.ops.extend(history::record(&scene, &next, &index));
            let committed = version.checked_add(changes.ops.len() as u64);
            let durable = match self.commit(version, changes.ops, changes.refresh, &scene, live) {
                Err(CommitError::Changed) => {
                    if let Some(plan) = native {
                        plan.scene_changed();
                    }
                    return Err(CommitError::Changed.into());
                }
                result => result?,
            };
            let output = view.output;
            if direct && let (Some(plan), Some(stamp)) = (native, committed) {
                plan.remember(view, stamp, index, &next);
            }
            if let Some(ws) = changes.show {
                self.adder.show(ws, None, Some(output));
            }
            if durable && let api::Response::Receipt { receipt } = &mut response {
                next.mark_saved(&receipt.request_id)?;
                receipt.persistence = api::Persistence::Saved;
            }
        }
        self.state = Some(next);
        Ok(response)
    }

    fn present(&mut self, message: nucleus::component::Presentation) -> Result<(), String> {
        let (view, version, scene) = self.read()?;
        let active = view.active.ok_or("No active workspace.")?;
        let mut requested = Vec::new();
        balloon::calls(&message.component, &mut requested);
        let mut calls = Vec::new();
        for c in requested {
            let mut c = c.clone();
            for uid in [&mut c.thread, &mut c.person] {
                *uid = Handle::current()
                    .block_on(store::records::resolve(&self.cell.store.pool, uid))
                    .map_err(|e| e.to_string())?
                    .ok_or("Call target unavailable.")?
                    .uid;
                if !Handle::current()
                    .block_on(self.cell.engine.may_read_record(None, uid))
                    .map_err(|e| e.to_string())?
                {
                    return Err("Call target unavailable.".into());
                }
            }
            calls.push(c);
        }
        let slot = message.slot.clone();
        let (ops, refresh) = balloon::plan(&scene, active, message)?;
        let pid = scene
            .placements
            .values()
            .find(|p| {
                p.workspace == active && setting(&scene, p.pid, "backend.slot") == Some(&slot)
            })
            .map(|p| p.pid)
            .or_else(|| {
                ops.iter().find_map(|op| {
                    if let SceneOp::AddPlacement(p) = op {
                        p.settings
                            .iter()
                            .any(|(k, _)| k.as_ref() == "backend.slot")
                            .then_some(p.placement.pid)
                    } else {
                        None
                    }
                })
            });
        if !ops.is_empty() {
            self.commit_editor((api::Editor::Presentation, active), version, ops, refresh, &scene, Box::new(|| true))?;
        }
        if let Some(pid) = pid {
            for call in calls {
                self.adder.canvas_call(pid, call);
            }
        }
        Ok(())
    }
}
