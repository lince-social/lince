//! A measured physical surface is registered explicitly. Connections, evidence,
//! bytes, Fiote turns and adapter secrets live only while its local owner is active.
mod adapter;
pub(crate) mod board;
mod calibration;
mod inference;
mod media;
mod mesh;
mod panel;
mod pointing;
mod pixels;
pub(crate) use pixels::ProjectedEffect;
mod output;
pub(crate) use output::Display;
mod projection;
pub(crate) mod stationary;
use super::*;
use lince_content::{vocab::ItemId, world::World};
use nucleus::physical_workspace as model;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::rc::Rc;
type Mail = tokio::sync::mpsc::Sender<topology::Job>;
pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
    kind: "spaces.physical",
    name: "Physical Workspace",
    description: "Register calibrated cameras and projection surfaces and assign local placements.",
    size: [660., 680.],
    group: lince_workspace::model::StoreGroup::Castles,
};
const SAVED: &str = "physical.installation";
struct Service(Mail);
pub(crate) fn install(w: &mut World, tx: Mail) {
    w.set_ext(Rc::new(Service(tx)));
}
pub(crate) fn declare(w: &mut World, item: ItemId, n: &NewItem) -> bool {
    if !matches!(&n.placement.content,lince_scene::Content::Native{kind} if kind.as_ref()==ENTRY.kind)
    {
        return false;
    }
    let pid = n.placement.pid;
    w.add_item(
        item,
        ENTRY.name,
        Rc::new(move |w, _, root| panel::open(w, root, pid)),
    );
    true
}
#[derive(Clone, Serialize, Deserialize)]
struct Binding {
    surface: String,
    placement: String,
    rectangle: [f64; 4],
    canvas_origin: [f64; 2],
    canvas_span: [f64; 2],
    room: Option<String>,
}
impl Binding {
    fn rect(&self, pose: &api::Pose) -> [f64; 4] {
        let mut rect = self.rectangle;
        rect[0] += (pose.position[0] - self.canvas_origin[0]) / self.canvas_span[0];
        rect[1] += (pose.position[2] - self.canvas_origin[1]) / self.canvas_span[1];
        rect
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    configuration: model::Configuration,
    bindings: Vec<Binding>,
}
struct Drag {
    id: String,
    room: Option<String>,
    position: [f64; 2],
    local: [f64; 2],
    span: [f64; 2],
    revision: u64,
    frame: Option<api::Pose>,
    task: Option<board::Selection>,
}
pub(super) struct Session {
    model: model::Runtime,
    bindings: Vec<Binding>,
    owner: Pid,
    ws: u64,
    workspace: Pid,
    boards: board::Boards,
    images: mesh::Cache,
    outputs: BTreeMap<String, output::Output>,
    registration: Option<stationary::Registration>,
    hand: Option<pointing::Point>,
    output_error: Option<String>,
    saved_source: Option<Text>,
    pattern: Option<String>,
    snapshot: Option<(u64, Arc<api::Snapshot>)>,
    watch: Option<calibration::Watch>,
    drags: BTreeMap<String, Drag>,
    receipts: Vec<String>,
    frames: BTreeMap<String, nucleus::message::MessagePart>,
    endpoints: BTreeMap<String, adapter::Endpoint>,
    turns: BTreeMap<String, inference::Turn>,
}
fn shareable(scene: &Scene, p: &lince_scene::Placement) -> bool {
    !snapshot::protected(scene, p)
        && !matches!(&p.content, lince_scene::Content::Native { kind }
            if kind.as_ref() == "workspace.ailuros_project")
}

fn projected_ids(scene: &Scene, workspace: Pid) -> BTreeSet<String> {
    scene.placements.values().filter(|p| p.workspace == workspace
        && p.flags.has(lince_scene::PlacementFlags::CAPTURE_OK)
        && shareable(scene,p)).map(|p|placement_id(scene,p.pid)).collect()
}

impl Drop for Session {
    fn drop(&mut self) {
        // Closing the panel, switching workspaces and losing the host also
        // have to acknowledge the blank before releasing the installation.
        stationary::close(self);
    }
}

impl Session {
    // Assignments may outlive capture consent. Check before refreshing pictures,
    // starting an inspection or accepting input, even for restored settings.
    fn restrict(&mut self, allowed: &BTreeSet<String>) {
        let old = self.bindings.len();
        self.bindings.retain(|b| allowed.contains(&b.placement));
        if self.bindings.len() != old {
            stationary::close(self);
            self.drags.clear();
            self.model.pointers.clear();
            self.boards.clear();
            self.turns.clear();
            self.images = Default::default();
            if let Some(watch) = &mut self.watch { watch.present(Default::default()); }
        }
    }
    fn reload(&mut self, scene: &Scene) -> Result<(), String> {
        let source = setting(scene, self.workspace, SAVED);
        if self.saved_source.as_deref() == source {
            return Ok(());
        }
        stationary::close(self);
        self.outputs.clear();
        self.endpoints.clear();
        self.turns.clear();
        self.frames.clear();
        self.boards.clear();
        self.images = Default::default();
        self.drags.clear();
        self.receipts.clear();
        self.pattern = None;
        self.output_error = None;
        self.model.blank(true);
        self.model.cancel_all();
        for id in self.model.connections.keys().cloned().collect::<Vec<_>>() {
            self.model.disconnect(&id);
        }
        if let Some(watch) = &mut self.watch {
            watch.present(Default::default());
        }
        let saved: Saved = source
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        self.model = model::Runtime::new(saved.configuration)?;
        self.bindings = saved.bindings;
        self.saved_source = source.map(Text::from);
        Ok(())
    }
    fn released(&self) -> bool {
        self.watch
            .as_ref()
            .is_some_and(|watch| !watch.alive.load(std::sync::atomic::Ordering::Acquire))
    }
    pub(super) fn active(&self) -> bool {
        self.released()
            || !self.model.connections.is_empty()
            || !self.turns.is_empty()
            || !self.frames.is_empty()
    }
    fn saved(&self) -> Result<Text, String> {
        let body = serde_json::to_string(&Saved {
            configuration: self.model.configuration.clone(),
            bindings: self.bindings.clone(),
        })
        .map_err(|e| e.to_string())?;
        Ok(body.into())
    }
}
pub(crate) struct Request {
    owner: Pid,
    op: Op,
    reply: Box<dyn FnOnce(Result<Answer, String>) + Send>,
}
enum Op {
    Show,
    Close,
    Watch(calibration::Watch),
    Calibration(String),
    Output(String, bool),
    CloseOutput(String),
    Configure(String),
    Bind(String),
    ShareSelection(bool),
    Measure(Arc<stationary::Station>, String, String, String),
    Travel,
    Hand(Arc<stationary::Station>, Option<Box<crate::media::hand::Observation>>),
    Connect(String),
    Disconnect(String),
    Capture(String, bool),
    Blank(bool),
    Sample(String, u32),
    StartAdapter(String, Mail),
    StopAdapter,
    Input(adapter::Input),
    Ask {
        surface: String,
        thread: String,
        prompt: String,
        frame: bool,
    },
    Cancel(String),
    Dismiss(String),
    Undo,
}
#[derive(Default)]
struct Answer {
    status: String,
    configuration: String,
    workspace: u64,
    descriptor: Option<String>,
    now_ms: u64,
    receipt: Option<adapter::Outcome>,
    hand: Option<String>,
}
fn at(host: &Host) -> u64 {
    host.clock.elapsed().as_millis() as u64
}
fn surface_pose(
    p: &api::Placement,
    snap: &api::Snapshot,
) -> (api::Pose, Option<api::Pose>, Option<String>) {
    let pose = api::Pose {
        position: [
            p.geometry.position[0],
            p.metadata.spatial.elevation,
            p.geometry.position[1],
        ],
        rotation: p.metadata.spatial.rotation,
    };
    if let Some(m) = &p.metadata.room_member
        && let Some(r) = snap.placements.iter().find(|p| p.id == m.room)
    {
        let frame = api::Pose {
            position: [
                r.geometry.position[0],
                r.metadata.spatial.elevation,
                r.geometry.position[1],
            ],
            rotation: r.metadata.spatial.rotation,
        };
        return (
            api::room::relative(&frame, &pose),
            Some(frame),
            Some(r.id.clone()),
        );
    }
    (pose, None, None)
}
pub(super) fn handle(host: &mut Host, req: Request) {
    if matches!(req.op, Op::Close) {
        host.physical.retain(|_, s| s.owner != req.owner);
        (req.reply)(Ok(Answer::default()));
        return;
    }
    let result = (|| {
        let (view, version, scene) = host.read().inspect_err(|_| host.physical.clear())?;
        host.physical.retain(|&ws,s|view.active==Some(ws) && !s.released() &&
            scene.placements.get(&s.owner).is_some_and(|p|p.workspace==ws && matches!(&p.content,lince_scene::Content::Native{kind} if kind.as_ref()==ENTRY.kind)));
        let ws = view.active.ok_or("Choose a local workspace.")?;
        let owner=scene.placements.get(&req.owner).filter(|p|p.workspace==ws && matches!(&p.content,lince_scene::Content::Native{kind} if kind.as_ref()==ENTRY.kind)).ok_or("Open this installation on the active workspace.")?;
        let mut index = snapshot::Index::new(&scene)?;
        index.spaces.retain(|_, pid| *pid == ws);
        let ws_id = *index
            .spaces
            .iter()
            .find(|(_, p)| **p == ws)
            .ok_or("Physical surfaces require a local workspace.")?
            .0;
        let snapshot = snapshot::capture(&scene, &index, &view)?;
        let mut session = match host.physical.remove(&ws) {
            Some(session) => session,
            None => {
                let saved: Saved = setting(&scene, ws, SAVED)
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                Session {
                    model: model::Runtime::new(saved.configuration)?,
                    bindings: saved.bindings,
                    owner: owner.pid,
                    ws: ws_id,
                    workspace: ws,
                    saved_source: setting(&scene, ws, SAVED).map(Text::from),
                    output_error: None,
                    outputs: Default::default(),
                    registration: None,
                    hand: None,
                    boards: Default::default(),
                    images: Default::default(),
                    pattern: None,
                    snapshot: None,
                    watch: None,
                    drags: Default::default(),
                    receipts: vec![],
                    frames: Default::default(),
                    endpoints: Default::default(),
                    turns: Default::default(),
                }
            }
        };
        if session.owner != req.owner {
            host.physical.insert(ws, session);
            return Err("Close the installation controls already open in this workspace.".into());
        }
        let result = session
            .reload(&scene)
            .and_then(|()| command(host, &mut session, req.op, version, &scene, &snapshot));
        host.physical.insert(ws, session);
        result
    })();
    (req.reply)(result)
}
fn command(
    host: &mut Host,
    s: &mut Session,
    op: Op,
    version: u64,
    scene: &Scene,
    snap: &api::Snapshot,
) -> Result<Answer, String> {
    let now = at(host);
    s.model.advance(now)?;
    let mut reply = Answer {
        now_ms: now,
        workspace: s.ws,
        ..Default::default()
    };
    let preview = !matches!(&op, Op::Input(_) | Op::Hand(..));
    let mut allowed = projected_ids(scene, s.workspace);
    s.restrict(&allowed);
    stationary::reconcile(s);
    match op {
        Op::Show | Op::Close => (),
        Op::Watch(watch) => s.watch = Some(watch),
        Op::Calibration(id) => {
            let surface = s.model.surface(&id, s.ws)?;
            if !s.model.connections.contains_key(&surface.projector) {
                return Err(
                    "Connect the projector before displaying its calibration pattern.".into(),
                );
            }
            s.model.blank(false);
            s.model.pointers.clear();
            s.drags.clear();
            s.pattern = Some(id);
        }
        Op::Measure(station, id, rows, limits) => {
            stationary::register(s, station, &id, &rows, &limits)?;
        }
        Op::Travel => stationary::close(s),
        Op::Hand(station,frame) => {
            let result = pointing::apply(host,s,scene,snap,&station,frame);
            if result.is_err() && s.registration.as_ref().is_some_and(|r|Arc::ptr_eq(&station,&r.station)) {
                pointing::cancel(s);
            }
            reply.hand = Some(result?);
            return Ok(reply);
        }
        Op::Output(id, pattern) => {
            output::open(host, s, &id, pattern)?;
            s.output_error = None;
            if !pattern && s.pattern.as_ref() == Some(&id) {
                s.pattern = None;
            }
            s.model.blank(false);
            if pattern {
                s.model.pointers.clear();
                s.drags.clear();
            }
        }
        Op::CloseOutput(id) => {
            if s.outputs.contains_key(&id) { stationary::close(s); }
            s.outputs.remove(&id);
        }
        Op::Configure(raw) => {
            if raw.len() > 65536 {
                return Err("Calibration exceeds 64 KiB.".into());
            }
            let config: model::Configuration =
                serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            if config.surfaces.iter().any(|x| x.workspace != s.ws) {
                return Err("Use the workspace identity shown in these controls.".into());
            }
            let mut model = s.model.clone();
            model.configure(config)?;
            let mut bindings = s.bindings.clone();
            bindings.retain(|b| {
                model
                    .configuration
                    .surfaces
                    .iter()
                    .any(|a| a.id == b.surface)
            });
            let value = serde_json::to_string(&Saved {
                configuration: model.configuration.clone(),
                bindings: bindings.clone(),
            })
            .map_err(|e| e.to_string())?;
            let value: Text = value.into();
            host.commit(
                version,
                vec![SceneOp::Setting {
                    pid: s.workspace,
                    key: SAVED.into(),
                    value: Some(Value::Text(value.clone())),
                }],
                vec![],
                scene,
                Box::new(|| true),
            )?;
            s.saved_source = Some(value);
            stationary::close(s);
            s.outputs.clear();
            s.endpoints.clear();
            s.turns.clear();
            s.frames.clear();
            s.drags.clear();
            model.cancel_all();
            model.blank(true);
            for dev in model.connections.keys().cloned().collect::<Vec<_>>() {
                model.disconnect(&dev);
            }
            s.model = model;
            s.bindings = bindings;
            s.pattern = None;
        }
        Op::Connect(id) => s.model.connect(&id, &nucleus::new_uid("device"))?,
        Op::Disconnect(id) => {
            s.pattern = None;
            s.model.disconnect(&id);
            s.endpoints.remove(&id);
            s.frames
                .retain(|id, _| s.model.observations.contains_key(id));
        }
        Op::Blank(b) => {
            for output in s.outputs.values_mut() {
                output.pattern = false;
            }
            s.pattern = None;
            s.model.blank(b);
            if b {
                stationary::close(s);
                s.drags.clear();
            }
        }
        Op::Capture(id, enabled) => {
            s.model.capture(&id, enabled)?;
            if !enabled {
                s.endpoints.remove(&id);
                s.frames
                    .retain(|id, _| s.model.observations.contains_key(id));
            }
        }
        Op::Sample(surface, index) => media::sample(host, s, &surface, index)?,
        Op::StartAdapter(surface, sender) => {
            let descriptor = adapter::start(host, s, &surface, sender)?;
            reply.descriptor = Some(descriptor);
        }
        Op::StopAdapter => {
            for (device, _) in std::mem::take(&mut s.endpoints) {
                s.model.disconnect(&device);
            }
            s.frames.clear();
            s.drags.clear();
        }
        Op::ShareSelection(on) => {
            let selected: BTreeSet<_> = snap.placements.iter()
                .filter(|p| p.workspace == s.ws && p.selected).map(|p| p.id.as_str()).collect();
            let mut ops = Vec::new();
            for p in scene.placements.values().filter(|p| p.workspace == s.workspace && p.pid != s.owner) {
                let id = placement_id(scene, p.pid);
                if !selected.contains(id.as_str()) || (on && !shareable(scene, p)) { continue; }
                let flags = p.flags.with(lince_scene::PlacementFlags::CAPTURE_OK, on);
                ops.push(SceneOp::SetPlacement {pid: p.pid, value: lince_scene::PlacementValue::Flags(flags)});
                if !on { allowed.remove(&id); }
            }
            if !(1..=16).contains(&ops.len()) {
                return Err("Select one to sixteen local Sands. Protected controls stay private.".into());
            }
            s.restrict(&allowed);
            host.commit(version, ops, vec![], scene, Box::new(|| true))?;
        }
        Op::Bind(surface) => {
            s.model.surface(&surface, s.ws)?;
            let selected: Vec<_> = snap
                .placements
                .iter()
                .filter(|p| {
                    p.selected && p.workspace == s.ws && p.id != placement_id(scene, s.owner)
                        && allowed.contains(&p.id)
                })
                .collect();
            let count = selected.len();
            if !(1..=16).contains(&count) {
                return Err("Select one to sixteen capture-enabled Sands. Private Sands stay off the projector.".into());
            }
            let mut bindings = s.bindings.clone();
            bindings.retain(|b| b.surface != surface);
            for (i, p) in selected.into_iter().enumerate() {
                let (point, _, room) = surface_pose(p, snap);
                bindings.push(Binding {
                    surface: surface.clone(),
                    placement: p.id.clone(),
                    rectangle: [
                        0.05,
                        0.05 + i as f64 * 0.9 / count as f64,
                        0.9,
                        0.85 / count as f64,
                    ],
                    canvas_origin: [point.position[0], point.position[2]],
                    canvas_span: [
                        p.geometry.size[0] / 0.9,
                        p.geometry.size[1] * count as f64 / 0.85,
                    ],
                    room,
                });
            }
            if bindings.len() > 64 {
                return Err("Assign at most sixty-four placements.".into());
            }
            let mut old = std::mem::replace(&mut s.bindings, bindings);
            let result = s.saved().and_then(|source| {
                host.commit(
                    version,
                    vec![SceneOp::Setting {
                        pid: s.workspace,
                        key: SAVED.into(),
                        value: Some(Value::Text(source.clone())),
                    }],
                    vec![],
                    scene,
                    Box::new(|| true),
                )?;
                Ok(source)
            });
            match result {
                Ok(source) => s.saved_source = Some(source),
                Err(e) => {
                    std::mem::swap(&mut s.bindings, &mut old);
                    return Err(e);
                }
            }
        }
        Op::Input(input) => reply.receipt = adapter::apply(host, s, input, scene, snap)?,
        Op::Ask {
            surface,
            thread,
            prompt,
            frame,
        } => inference::ask(host, s, scene, snap, &surface, thread, prompt, frame)?,
        Op::Cancel(id) => {
            s.model.cancel(&id)?;
            s.turns.remove(&id);
        }
        Op::Dismiss(id) => s.model.dismiss(&id)?,
        Op::Undo => {
            let id = s.receipts.last().ok_or("No surface edit to undo.")?.clone();
            let rev = revision(host, s.ws)?;
            host.apply_request(
                api::Request::Mutate {
                    request_id: nucleus::new_uid("request"),
                    expected_revision: rev,
                    mutation: api::Mutation::Undo { receipt: id },
                },
                Box::new(|| true),
            )?;
            s.receipts.pop();
        }
    }
    if s.released() {
        stationary::close(s);
        return Err("The installation controls were closed.".into());
    }
    stationary::reconcile(s);
    if preview {
        board::refresh(&host.adder, s, scene, snap);
        update_preview(&host.cell, s, scene, snap);
    }
    reply.configuration =
        serde_json::to_string_pretty(&s.model.configuration).map_err(|e| e.to_string())?;
    let requests = s
        .model
        .requests
        .values()
        .map(|r| {
            format!(
                "{} · {:?}{}",
                r.id,
                r.status,
                r.result
                    .as_ref()
                    .map(|t| format!(" · {t}"))
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    reply.status = format!(
        "{} connected · {} projector windows · {} assigned · {} observations{}{}",
        s.model.connections.len(),
        s.outputs.len(),
        s.bindings.len(),
        s.model.observations.len(),
        if requests.is_empty() { "" } else { "\n" },
        requests
    );
    if let Some(registration) = &s.registration {
        reply.status.push_str("\n");
        reply.status.push_str(&registration.report);
    } else {
        reply.status.push_str("\nProjection disabled · confirm the stationary assembly and check withheld points.");
    }
    if let Some(error) = &s.output_error {
        reply.status.push_str("\n");
        reply.status.push_str(error);
    }
    Ok(reply)
}

fn update_preview(cell: &cell::CellRuntime, s: &mut Session, scene: &Scene, snap: &api::Snapshot) {
    if s.released() {
        stationary::close(s);
        return;
    }
    if s.watch.is_none() && s.outputs.is_empty() {
        return;
    }
    let mut frame = projected(cell, s, scene, snap);
    if s.released() {
        stationary::close(s);
        return;
    }
    output::update(s, &frame.surfaces);
    if let Some(surface) = s
        .pattern
        .as_ref()
        .and_then(|id| s.model.surface(id, s.ws).ok())
    {
        frame = Default::default();
        if !s.model.blanked && s.model.connections.contains_key(&surface.projector) {
            frame.pattern = Some(surface.projector_quad);
            frame.captions.push(format!("{} · calibration · red top left, green top right, blue bottom right, yellow bottom left",surface.name));
        }
    }
    if let Some(watch) = &mut s.watch {
        watch.present(frame);
    }
}

fn projected(
    cell: &cell::CellRuntime,
    s: &Session,
    scene: &Scene,
    snap: &api::Snapshot,
) -> calibration::Frame {
    let mut frame = calibration::Frame::default();
    let surfaces = &mut frame.surfaces;
    if !s.model.blanked {
        for surface in
            s.model.configuration.surfaces.iter().filter(|su| {
                su.workspace == s.ws && s.model.connections.contains_key(&su.projector)
            })
        {
            let canvas = surfaces.entry(surface.id.clone()).or_default();
            canvas.quad = surface.projector_quad;
            if !s.model.pointers.contains_key("local-hand") &&
                let Some(point) = s.hand.as_ref().and_then(|h|h.tip(surface)) {
                canvas.pointers.push(point);
            }
            canvas.pointers.extend(
                s.model
                    .pointers
                    .values()
                    .filter(|p| p.surface == surface.id)
                    .filter_map(|p| surface.projector_quad.map(p.local, false).ok()),
            );
        }
    }
    if !s.model.blanked {
        for b in &s.bindings {
            let Some(p) = snap
                .placements
                .iter()
                .find(|p| p.id == b.placement && p.workspace == s.ws)
            else {
                continue;
            };
            let (point, _, room) = surface_pose(p, snap);
            if room != b.room {
                continue;
            }
            let Some(surface) = s
                .model
                .configuration
                .surfaces
                .iter()
                .find(|su| su.id == b.surface)
            else {
                continue;
            };
            if !s.model.connections.contains_key(&surface.projector) {
                continue;
            }
            let [x, y, w, h] = b.rect(&point);
            if let Some(points) = board::corners(&surface.projector_quad, [x, y, w, h]) {
                let canvas = surfaces.entry(surface.id.clone()).or_default();
                if let Some(tile) = s.images.owners.get(&p.id).and_then(|&item| {
                    s.images
                        .tile(item, [x, y, w, h], surface.size_meters, false)
                }) {
                    canvas.images.insert(canvas.bounds.len(), tile);
                }
                canvas.bounds.push(points);
                if s.outputs
                    .get(&surface.id)
                    .is_some_and(|output| !output.pattern)
                {
                    canvas
                        .labels
                        .push(output::caption(cell, scene, s, surface, p));
                }
                frame
                    .captions
                    .push(format!("{} · {} · {:.2?}", surface.name, p.id, points));
                if let Some(board) = s.boards.get(&(surface.id.clone(), p.id.clone())) {
                    board.project(
                        [x, y, w, h],
                        &surface.projector_quad,
                        canvas,
                        &mut frame.captions,
                        &s.images,
                        surface.size_meters,
                    );
                }
            }
        }
    }
    frame
}
fn revision(host: &mut Host, ws: u64) -> Result<u64, String> {
    host.apply_request(
        api::Request::Inspect {
            workspace: Some(ws),
            selected_only: false,
            offset: 0,
            limit: 1,
        },
        Box::new(|| true),
    )?;
    host.state
        .as_ref()
        .map(|s| s.snapshot.revision)
        .ok_or("Canvas history is unavailable.".into())
}
pub(super) fn tick(host: &mut Host) {
    let Ok((view, version, scene)) = host.read() else {
        host.physical.clear();
        return;
    };
    host.physical.retain(|&ws,s|!s.released() && view.active==Some(ws)&&scene.placements.get(&s.owner).is_some_and(|p|p.workspace==ws && matches!(&p.content,lince_scene::Content::Native{kind} if kind.as_ref()==ENTRY.kind)));
    let now = at(host);
    let cell = host.cell.clone();
    for s in host.physical.values_mut() {
        if s.reload(&scene).is_err() {
            continue;
        }
        s.restrict(&projected_ids(&scene, s.workspace));
        stationary::reconcile(s);
        if s.model.advance(now).is_err() {
            stationary::close(s);
            continue;
        }
        s.frames
            .retain(|id, _| s.model.observations.contains_key(id));
        s.drags.retain(|id, _| s.model.pointers.contains_key(id));
        inference::poll(&cell, s, &scene, now);
        if s.snapshot.as_ref().is_none_or(|(rev, _)| *rev != version) {
            s.snapshot = snapshot::Index::new(&scene)
                .and_then(|mut index| {
                    index.spaces.retain(|_, pid| *pid == s.workspace);
                    snapshot::capture(&scene, &index, &view)
                })
                .ok()
                .map(|snap| (version, Arc::new(snap)));
        }
        let snapshot = s.snapshot.as_ref().map(|(_, snap)| snap.clone());
        if let Some(snap) = snapshot {
            board::refresh(&host.adder, s, &scene, &snap);
            update_preview(&cell, s, &scene, &snap);
        } else {
            stationary::close(s);
            s.images = Default::default();
            if let Some(watch) = &mut s.watch {
                watch.present(Default::default());
            }
        }
    }
}

#[cfg(test)]
mod privacy_tests {
    use super::*;
    use lince_scene::{Content, NewPlacement, NewWorkspace, PlacementFlags, PlacementValue, Workspace, ZAt};
    #[test]
    fn a_private_sand_never_joins_the_projection_even_after_assignment() {
        let ws = Pid::generate();
        let mut scene = Scene::new();
        scene.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Table", 0), settings: vec![],
        }))).unwrap();
        let mut p = crate::adding::new_placement(Content::Empty, [0.,0.], [180.,80.], "Test Sand");
        p.workspace = ws;
        p.flags = PlacementFlags::default();
        let pid = p.pid;
        scene.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement:p, at: ZAt::Top, area:None, settings:vec![],
        }))).unwrap();
        let id = placement_id(&scene,pid);
        assert!(projected_ids(&scene,ws).is_empty());
        for consent in [true,false] {
            let flags = PlacementFlags::default().with(PlacementFlags::CAPTURE_OK,consent);
            scene.apply(&SceneOp::SetPlacement{pid,value:PlacementValue::Flags(flags)}).unwrap();
            assert_eq!(projected_ids(&scene,ws).contains(&id),consent);
        }
    }
}
