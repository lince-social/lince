use std::collections::{BTreeMap, HashMap, VecDeque};
#[cfg(target_os = "linux")]
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::{AsFd, BorrowedFd};
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use lince_content::jobs::Poster;
use lince_content::vocab::{ScreenPin, Visible};
use lince_content::world::World;
use lince_scene::{
    Area, Batch, BatchSink, Content, Group, NewPlacement, Pid, Placement, Scene, SceneOp, Text,
    UndoGroup, Value, Visibility, WorldPos, ZAt,
};
use lince_stage::host::Host;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::{ProgramInput, Stage};
use lince_stage::surfaces::{CaptureEvent, StageExtension, SurfaceEvent};
use lince_wire::ItemId;

use crate::programs::Programs;
mod floating;

#[derive(Clone, Debug)]
pub struct NewItem {
    pub placement: Placement,
    pub area: Option<Area>,
    pub settings: Vec<(Text, Value)>,
}

pub type Done = Box<dyn FnOnce(&mut World, Option<u8>, &[Option<ItemId>]) + Send>;

#[derive(Clone, Debug, Default)]
pub struct World3d {
    pub materials: Vec<lince_scene::spatial::MaterialSpec>,
    pub records: Vec<(Pid, lince_scene::spatial::Spatial)>,
}

pub struct Request {
    pub items: Vec<NewItem>,
    pub groups: Vec<Group>,
    pub world: World3d,
    pub poster: Poster,
    pub done: Done,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("items", &self.items.len())
            .field("groups", &self.groups.len())
            .finish_non_exhaustive()
    }
}

pub type Pids = Box<dyn FnOnce(Vec<Option<Pid>>) + Send>;

pub type SpaceDone = Box<dyn FnOnce(&mut World, Option<crate::spaces::Placed>) + Send>;

pub type HeldDone = Box<dyn FnOnce(&mut World, Vec<crate::overview::Held>) + Send>;

pub type SpatialDone = Box<dyn FnOnce(&mut World, bool) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub workspace: u8,
    pub hidden: bool,
    pub moved_by: &'static str,
    pub moving: bool,
}

pub type Standings = Box<dyn FnOnce(Vec<Option<Standing>>) + Send>;

type UndoReply = mpsc::Sender<Option<(usize,usize)>>;
struct UndoReview {
    version:u64,
    workspace:Pid,
    expires_at_ms:i64,
    reply:UndoReply,
}

enum Job {
    #[cfg(target_os = "linux")]
    ScreenshotKeys(lince_stage::stage::capture::ScreenshotKeys),
    Locate {
        output: usize,
        item: ItemId,
        slot: u32,
        rect: [f32; 4],
        reply: mpsc::Sender<Option<([f32; 4], bool)>>,
    },
    Standing {
        items: Vec<ItemId>,
        then: Standings,
    },
    Add(Request, Option<[f64; 2]>, Option<u8>),
    AddNear(Request, ItemId, Option<Vec<ItemId>>),
    Gallery {
        items: Vec<NewItem>,
        poster: Poster,
        done: crate::gallery::Done,
    },
    AddFrom {
        request: Request,
        owner: ItemId,
        workspace: Pid,
        beside: bool,
    },
    Pids {
        items: Vec<ItemId>,
        then: Pids,
    },
    Granted {
        requester: ItemId,
        grants: Vec<lince_wire::files::FileGrant>,
    },
    Refused {
        requester: ItemId,
        reason: Box<str>,
    },
    SceneFacts {
        want: Option<Pid>,
        showoff: Option<Pid>,
        then: crate::scene_doc::bridge::Facts,
    },
    Carry(Vec<SceneOp>),
    Toolbar(crate::elements::ToolbarChange),
    Save(Vec<SceneOp>),
    CanvasView(mpsc::Sender<crate::canvas_host::View>),
    NativeReview(u64, Box<lince_stage::shell::BoxEdit>, lince_wire::dynamics::CrossingReview, mpsc::Sender<Option<(ItemId, Poster)>>),
    NativeFinished(u64, bool, Option<String>),
    NativeTransfer(lince_stage::shell::moves::WorkspaceMove),
    ShowSketch(Pid, ItemId, Vec<Pid>),
    Sketch(u64, Vec<Pid>, mpsc::Sender<([u32; 2], Vec<u8>)>),
    EndSketch(u64),
    UndoAndTell {
        redo: bool,
        told: Option<mpsc::Sender<()>>,
        review: Option<UndoReview>,
    },
    PhysicalBoards(crate::canvas_host::physical::board::Read),
    ProjectedEffects(
        Vec<crate::canvas_host::physical::ProjectedEffect>,
        mpsc::Sender<Vec<(ItemId, Arc<lince_stage::stage::spatial::EffectPixels>)>>,
    ),
    CanvasDocument(Box<crate::scene_doc::canvas::Task>),
    CanvasCall(Pid, nucleus::component::CallStart),
    CanvasParts(Pid, mpsc::Sender<Vec<nucleus::canvas::authoring::PartInfo>>),
    CanvasEdits(Vec<SceneOp>, Vec<NewItem>, bool),
    CanvasSpaces(Vec<crate::workspace::Saved>, Vec<crate::spaces::Load>),
    Bind(Vec<(u32, u32, Option<u32>)>),
    Size {
        item: ItemId,
        size: [f32; 2],
    },
    Follow {
        leader: ItemId,
        follower: ItemId,
    },
    Show {
        workspace: Pid,
        item: Option<ItemId>,
        output: Option<u8>,
    },
    Doorways(Vec<lince_stage::stage::spatial::Doorway>),
    Arrive {
        from: Pid,
        to: Pid,
        output: u8,
        pose: lince_wire::scale::SurfacePose,
        poster: Poster,
    },
    Order(Vec<Pid>),
    Create {
        load: Box<crate::spaces::Load>,
        ops: Vec<SceneOp>,
        poster: Poster,
        done: SpaceDone,
    },
    Restore {
        workspace: Pid,
        poster: Poster,
        done: SpaceDone,
    },
    SaveCamera(Pid),
    WorkspaceDynamics(Pid, lince_wire::WorldSettings),
    Record(Vec<SceneOp>),
    Held {
        poster: Poster,
        done: HeldDone,
    },
    Spatial {
        workspace: Pid,
        spatial: bool,
        done: Option<(Poster, SpatialDone)>,
    },
    Moved {
        m: lince_stage::shell::moves::WorkspaceMove,
        verdict: Result<(), String>,
    },
    Content(Poster),
    Effects(Vec<crate::effects::Change>),
    LightReadings(Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)>),
    Floating(crate::effects::floating::Update),
    Bodies(Vec<(ItemId, Option<Arc<lince_world::effect::mesh::Geometry>>)>),
    #[cfg(test)]
    MeshProbe {
        materials: Vec<(u8, Pid)>,
        reply: mpsc::Sender<MeshProbe>,
    },
    Undone {
        undone: Option<lince_scene::Undone>,
        redo: bool,
        reply:Option<UndoReply>,
    },
    Desktop(crate::desktop_settings::StageJob),
    #[cfg(target_os = "linux")]
    ParkStatus(bool, mpsc::Sender<serde_json::Value>),
    Window(crate::tray::Message),
    Capture(crate::media::capture::Job),
    Hand(crate::media::hand::Job),
    CaptureSource(ItemId, Option<u32>),
    Canvas(Option<Pid>, crate::background::Canvas),
    Outline(u32),
    Locked(Arc<std::sync::atomic::AtomicBool>),
    Opening(crate::opening::Catalog),
    ReapplyOpening {
        command: u32,
        poster: Poster,
    },
    OpeningProbe(Poster),
}

#[derive(Clone, Debug)]
pub struct Adder {
    pub(crate) setup: crate::workspace::setup::Approvals,
    pub(crate) native: crate::canvas_host::native::Queue,
    tx: mpsc::Sender<Job>,
    #[cfg(target_os = "linux")]
    wake: Arc<UnixStream>,
    #[cfg(not(target_os = "linux"))]
    wake: std::thread::Thread,
}

impl Adder {
    #[cfg(target_os = "linux")]
    pub(crate) fn screenshot_keys(&self, keys: lince_stage::stage::capture::ScreenshotKeys) {
        self.job(Job::ScreenshotKeys(keys));
    }

    pub(crate) fn add_from(
        &self,
        request: Request,
        owner: ItemId,
        workspace: Pid,
        beside: bool,
    ) -> bool {
        self.job(Job::AddFrom {
            request,
            owner,
            workspace,
            beside,
        })
    }
    pub(crate) fn capture_source(&self, item: ItemId, window: Option<u32>) -> bool {
        self.job(Job::CaptureSource(item, window))
    }
    pub(crate) fn hand(&self, job: crate::media::hand::Job) -> bool {
        self.job(Job::Hand(job))
    }
    pub(crate) fn capture(&self, job: crate::media::capture::Job) -> bool {
        self.job(Job::Capture(job))
    }

    fn job(&self, job: Job) -> bool {
        if self.tx.send(job).is_err() {
            return false;
        }
        #[cfg(target_os = "linux")]
        let _ = (&*self.wake).write(&[1]);
        #[cfg(not(target_os = "linux"))]
        self.wake.unpark();
        true
    }

    pub fn locate(
        &self,
        output: usize,
        item: ItemId,
        slot: u32,
        rect: [f32; 4],
    ) -> Option<([f32; 4], bool)> {
        let (reply, answer) = mpsc::channel();
        if !self.job(Job::Locate {
            output,
            item,
            slot,
            rect,
            reply,
        }) {
            return None;
        }
        answer
            .recv_timeout(std::time::Duration::from_secs(5))
            .ok()
            .flatten()
    }

    pub fn standing(&self, items: Vec<ItemId>, then: Standings) -> bool {
        self.job(Job::Standing { items, then })
    }

    pub(crate) fn gallery(
        &self,
        items: Vec<NewItem>,
        poster: Poster,
        done: crate::gallery::Done,
    ) -> bool {
        self.job(Job::Gallery {
            items,
            poster,
            done,
        })
    }

    pub fn send(&self, request: Request) -> bool {
        self.job(Job::Add(request, None, None))
    }

    pub(crate) fn send_to(&self, workspace: u8, request: Request) -> bool {
        self.job(Job::Add(request, None, Some(workspace)))
    }

    pub fn send_at(&self, at: Option<[f64; 2]>, request: Request) -> bool {
        self.job(Job::Add(request, at, None))
    }

    pub fn send_near(&self, near: ItemId, request: Request) -> bool {
        self.job(Job::AddNear(request, near, None))
    }

    pub(crate) fn send_beside(&self, near: ItemId, neighbours: Vec<ItemId>, request: Request) -> bool {
        self.job(Job::AddNear(request, near, Some(neighbours)))
    }

    #[cfg(target_os = "linux")]
    pub fn drop_point(poster: &Poster, at: [f64; 2]) {
        poster.post(move |w: &mut World| crate::sands::outside_drop_at(w, at));
    }

    pub fn pids(&self, items: Vec<ItemId>, then: Pids) -> bool {
        self.job(Job::Pids { items, then })
    }

    pub fn granted(&self, requester: ItemId, grants: Vec<lince_wire::files::FileGrant>) -> bool {
        self.job(Job::Granted { requester, grants })
    }

    pub fn refused(&self, requester: ItemId, reason: Box<str>) -> bool {
        self.job(Job::Refused { requester, reason })
    }

    pub fn scene_facts(
        &self,
        want: Option<Pid>,
        showoff: Option<Pid>,
        then: crate::scene_doc::bridge::Facts,
    ) -> bool {
        self.job(Job::SceneFacts {
            want,
            showoff,
            then,
        })
    }

    pub fn carry(&self, ops: Vec<SceneOp>) -> bool {
        !ops.is_empty() && self.job(Job::Carry(ops))
    }

    pub(crate) fn toolbar(&self, change: crate::elements::ToolbarChange) -> bool {
        self.job(Job::Toolbar(change))
    }

    pub fn save(&self, ops: Vec<SceneOp>) -> bool {
        !ops.is_empty() && self.job(Job::Save(ops))
    }

    pub(crate) fn canvas_document(&self, task: crate::scene_doc::canvas::Task) -> bool {
        self.job(Job::CanvasDocument(Box::new(task)))
    }

    pub(crate) fn physical_boards(&self, read: crate::canvas_host::physical::board::Read) -> bool {
        self.job(Job::PhysicalBoards(read))
    }

    pub(crate) fn projected_effects(
        &self,
        wants: Vec<crate::canvas_host::physical::ProjectedEffect>,
    ) -> Option<mpsc::Receiver<Vec<(ItemId, Arc<lince_stage::stage::spatial::EffectPixels>)>>> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::ProjectedEffects(wants, reply))
            .then_some(answer)
    }

    pub(crate) fn canvas_call(&self, pid: Pid, call: nucleus::component::CallStart) -> bool {
        self.job(Job::CanvasCall(pid, call))
    }

    pub(crate) fn canvas_parts(
        &self,
        pid: Pid,
    ) -> Option<mpsc::Receiver<Vec<nucleus::canvas::authoring::PartInfo>>> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::CanvasParts(pid, reply)).then_some(answer)
    }

    pub(crate) fn sketch_view(
        &self,
        frame: u64,
        ids: Vec<Pid>,
    ) -> Option<mpsc::Receiver<([u32; 2], Vec<u8>)>> {
        let (tx, rx) = mpsc::channel();
        self.job(Job::Sketch(frame, ids, tx)).then_some(rx)
    }
    pub(crate) fn show_sketch(&self, workspace: Pid, near: ItemId, pieces: Vec<Pid>) -> bool {
        self.job(Job::ShowSketch(workspace, near, pieces))
    }
    pub(crate) fn end_sketch(&self, frame: u64) {
        self.job(Job::EndSketch(frame));
    }

    pub(crate) fn native_transfer(&self, mut movement: lince_stage::shell::moves::WorkspaceMove) {
        movement.placements.retain(|p| p.pid.is_none());
        if !movement.placements.is_empty() {
            self.job(Job::NativeTransfer(movement));
        }
    }

    pub(crate) fn review_drop(
        &self,
        serial: u64,
        edit: lince_stage::shell::BoxEdit,
        review: lince_wire::dynamics::CrossingReview,
    ) -> Option<mpsc::Receiver<Option<(ItemId, Poster)>>> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::NativeReview(serial, Box::new(edit), review, reply)).then_some(answer)
    }

    pub(crate) fn native_finished(&self, serial: u64, accepted: bool, message: Option<String>) {
        self.job(Job::NativeFinished(serial, accepted, message));
    }

    pub(crate) fn canvas_view(&self) -> Option<mpsc::Receiver<crate::canvas_host::View>> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::CanvasView(reply)).then_some(answer)
    }

    pub(crate) fn undo_and_tell(&self, redo: bool) -> Option<mpsc::Receiver<()>> {
        let (told, answer) = mpsc::channel();
        self.job(Job::UndoAndTell { redo, told:Some(told), review:None }).then_some(answer)
    }

    pub(crate) fn undo_at(&self,redo:bool,version:u64,workspace:Pid,expires_at_ms:i64)
        ->Option<mpsc::Receiver<Option<(usize,usize)>>> {
        let (reply,answer)=mpsc::channel();
        let review=UndoReview{version,workspace,expires_at_ms,reply};
        self.job(Job::UndoAndTell{redo,told:None,review:Some(review)}).then_some(answer)
    }

    pub(crate) fn canvas_spaces(
        &self,
        updates: Vec<crate::workspace::Saved>,
        new: Vec<crate::spaces::Load>,
    ) -> bool {
        self.job(Job::CanvasSpaces(updates, new))
    }

    pub(crate) fn canvas_edits(&self, ops: Vec<SceneOp>, refresh: Vec<NewItem>) -> bool {
        self.job(Job::CanvasEdits(ops, refresh, false))
    }

    pub(crate) fn restore_native(&self, ops: Vec<SceneOp>, refresh: Vec<NewItem>) -> bool {
        self.job(Job::CanvasEdits(ops, refresh, true))
    }

    pub fn desktop(&self, job: crate::desktop_settings::StageJob) -> bool {
        self.job(Job::Desktop(job))
    }

    #[cfg(target_os = "linux")]
    pub fn park_status(&self, on_displays: bool, reply: mpsc::Sender<serde_json::Value>) {
        self.job(Job::ParkStatus(on_displays, reply));
    }

    pub fn window(&self, message: crate::tray::Message) -> bool {
        self.job(Job::Window(message))
    }

    pub fn bind(&self, chords: Vec<(u32, u32, Option<u32>)>) -> bool {
        !chords.is_empty() && self.job(Job::Bind(chords))
    }

    pub fn resize(&self, item: ItemId, size: [f32; 2]) -> bool {
        self.job(Job::Size { item, size })
    }

    pub fn follow(&self, leader: ItemId, follower: ItemId) -> bool {
        self.job(Job::Follow { leader, follower })
    }

    pub fn workspace_dynamics(&self, workspace: Pid, settings: lince_wire::WorldSettings) -> bool {
        self.job(Job::WorkspaceDynamics(workspace, settings))
    }

    pub fn show(&self, workspace: Pid, item: Option<ItemId>, output: Option<u8>) -> bool {
        self.job(Job::Show { workspace, item, output })
    }

    pub fn doorways(&self, doors: Vec<lince_stage::stage::spatial::Doorway>) -> bool {
        self.job(Job::Doorways(doors))
    }

    pub fn arrive(
        &self,
        from: Pid,
        to: Pid,
        output: u8,
        pose: lince_wire::scale::SurfacePose,
        poster: Poster,
    ) -> bool {
        self.job(Job::Arrive {
            from,
            to,
            output,
            pose,
            poster,
        })
    }

    pub fn order(&self, order: Vec<Pid>) -> bool {
        self.job(Job::Order(order))
    }

    pub fn create(
        &self,
        load: crate::spaces::Load,
        ops: Vec<SceneOp>,
        poster: Poster,
        done: SpaceDone,
    ) -> bool {
        self.job(Job::Create {
            load: Box::new(load),
            ops,
            poster,
            done,
        })
    }

    pub fn restore(&self, workspace: Pid, poster: Poster, done: SpaceDone) -> bool {
        self.job(Job::Restore {
            workspace,
            poster,
            done,
        })
    }

    pub fn save_camera(&self, workspace: Pid) -> bool {
        self.job(Job::SaveCamera(workspace))
    }

    pub fn record(&self, ops: Vec<SceneOp>) -> bool {
        !ops.is_empty() && self.job(Job::Record(ops))
    }

    pub fn held(&self, poster: Poster, done: HeldDone) -> bool {
        self.job(Job::Held { poster, done })
    }

    pub fn spatial(
        &self,
        workspace: Pid,
        spatial: bool,
        done: Option<(Poster, SpatialDone)>,
    ) -> bool {
        self.job(Job::Spatial {
            workspace,
            spatial,
            done,
        })
    }

    pub fn content(&self, poster: Poster) -> bool {
        self.job(Job::Content(poster))
    }

    pub fn opening(&self, catalog: crate::opening::Catalog) -> bool {
        self.job(Job::Opening(catalog))
    }

    pub fn reapply_opening(&self, command: u32, poster: Poster) -> bool {
        self.job(Job::ReapplyOpening { command, poster })
    }

    pub fn opening_probe(&self, poster: Poster) -> bool {
        self.job(Job::OpeningProbe(poster))
    }

    pub fn locked(&self, flag: Arc<std::sync::atomic::AtomicBool>) -> bool {
        self.job(Job::Locked(flag))
    }

    pub fn canvas(&self, workspace: Option<Pid>, canvas: crate::background::Canvas) -> bool {
        self.job(Job::Canvas(workspace, canvas))
    }

    pub fn outline(&self, colour: u32) -> bool {
        self.job(Job::Outline(colour))
    }

    pub(crate) fn floating(&self, changes: crate::effects::floating::Update) -> bool {
        self.job(Job::Floating(changes))
    }

    pub fn effects(&self, changes: Vec<crate::effects::Change>) -> bool {
        !changes.is_empty() && self.job(Job::Effects(changes))
    }

    pub fn light_readings(
        &self,
        readings: Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)>,
    ) -> bool {
        !readings.is_empty() && self.job(Job::LightReadings(readings))
    }

    pub fn bodies(
        &self,
        bodies: Vec<(ItemId, Option<Arc<lince_world::effect::mesh::Geometry>>)>,
    ) -> bool {
        !bodies.is_empty() && self.job(Job::Bodies(bodies))
    }

    #[cfg(test)]
    pub fn mesh_probe(&self, materials: Vec<(u8, Pid)>) -> Option<MeshProbe> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::MeshProbe { materials, reply });
        answer.recv_timeout(std::time::Duration::from_secs(60)).ok()
    }
}

type Shown = (Arc<str>, (u64, u64), bool);

fn effect_cadence(frozen: bool) -> lince_stage::stage::spatial::Cadence {
    use lince_stage::stage::spatial::Cadence;
    if frozen {
        Cadence::Frozen
    } else {
        Cadence::EveryFrame
    }
}

#[derive(Default)]
struct MeshEffects {
    wanted: BTreeMap<ItemId, Shown>,
    on_material: HashMap<(usize, u16), (ItemId, Pid, Shown)>,
    on_item: HashMap<ItemId, Shown>,
    seen: u64,
    bodies: HashMap<ItemId, Arc<lince_world::effect::mesh::Geometry>>,
    bodies_set: HashMap<ItemId, (u8, Pid, Arc<lince_world::effect::mesh::Geometry>)>,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub struct MeshProbe {
    pub on_material: Vec<(usize, u16, Pid, ItemId)>,
    pub on_item: Vec<ItemId>,
    pub views: usize,
    pub slots: Vec<Option<(usize, u16)>>,
}

#[derive(Clone)]
pub struct SharedSink(Arc<Mutex<Box<dyn BatchSink>>>);

impl SharedSink {
    pub fn new(sink: Box<dyn BatchSink>) -> SharedSink {
        SharedSink(Arc::new(Mutex::new(sink)))
    }
}

impl std::fmt::Debug for SharedSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedSink").finish_non_exhaustive()
    }
}

impl BatchSink for SharedSink {
    fn push(&mut self, batch: Batch) {
        if let Ok(mut s) = self.0.lock() {
            s.push(batch);
        }
    }

    fn pump(&mut self) -> bool {
        self.0.lock().map(|mut s| s.pump()).unwrap_or(true)
    }

    fn read_scene(&mut self) -> Option<mpsc::Receiver<Scene>> {
        self.0.lock().ok().and_then(|mut s| s.read_scene())
    }

    fn query(&mut self, query: lince_scene::op::Query) -> bool {
        self.0.lock().map(|mut s| s.query(query)).unwrap_or(false)
    }

    fn scene_copies(&self) -> Option<u64> {
        self.0.lock().ok().and_then(|s| s.scene_copies())
    }

    fn undo(&mut self, redo: bool) -> Option<mpsc::Receiver<Option<lince_scene::Undone>>> {
        self.0.lock().ok().and_then(|mut s| s.undo(redo))
    }
    fn undo_at(&mut self,redo:bool,version:u64,live:Box<dyn FnOnce()->bool+Send>)
        ->Option<mpsc::Receiver<Option<lince_scene::Undone>>> {
        self.0.lock().ok().and_then(|mut s|s.undo_at(redo,version,live))
    }
}

fn move_ops(m: &lince_stage::shell::moves::WorkspaceMove, to: Pid) -> Vec<SceneOp> {
    m.placements
        .iter()
        .filter_map(|p| p.pid)
        .flat_map(|pid| {
            let stack = SceneOp::Stack {
                pid,
                workspace: to,
                at: ZAt::Top,
            };
            let land = m.landing.map(|landing| SceneOp::SetPlacement {
                pid,
                value: lince_scene::PlacementValue::Pos(landing.position),
            });
            std::iter::once(stack).chain(land)
        })
        .collect()
}

fn refusal(e: &lince_scene::ApplyError) -> String {
    match e {
        lince_scene::ApplyError::InUse(_) => {
            "An Area moves together with its saved cards, which is not possible yet.".to_string()
        }
        lince_scene::ApplyError::Invalid(why) => {
            let mut c = why.chars();
            c.next().map_or_else(String::new, |f| {
                format!("{}{}.", f.to_uppercase(), c.as_str())
            })
        }
        other => format!("This cannot move to that workspace: {other}."),
    }
}

fn first_group() -> UndoGroup {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    (1 << 63) | ((ms & ((1 << 47) - 1)) << 16)
}

pub struct Ext {
    pub programs: Option<Programs>,
    rx: mpsc::Receiver<Job>,
    #[cfg(target_os = "linux")]
    wake: UnixStream,
    spaces: crate::spaces::Spaces,
    sink: Option<SharedSink>,
    next_group: UndoGroup,
    grants: Option<crate::grants::Grants>,
    gestures: Vec<lince_stage::shell::files::FileGesture>,
    assets: std::path::PathBuf,
    me: Adder,
    content: Option<Poster>,
    moves_checking: usize,
    undos_held: Vec<bool>,
    additions_held: VecDeque<Job>,
    undos_in_flight: usize,
    held_views: Vec<mpsc::Sender<crate::canvas_host::View>>,
    after_undos: Vec<mpsc::Sender<()>>,
    mesh: MeshEffects,
    floating: floating::Placed,
    canvas: crate::background::Looks,
    window: crate::tray::Window,
    locked: Option<Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(target_os = "linux")]
    mapped_seen: u64,
}

impl Ext {
    fn workspace_move<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        m: lince_stage::shell::moves::WorkspaceMove,
    ) {
        if stage.submit_workspace_move(&m) {
            return;
        }
        let pids: Vec<Pid> = m.placements.iter().filter_map(|p| p.pid).collect();
        let to = m.to_pid.filter(|_| !pids.is_empty());
        let scene = to.and_then(|_| self.sink.as_mut().and_then(BatchSink::read_scene));
        let (Some(to), Some(scene)) = (to, scene) else {
            stage.carry_out_workspace_move(&m);
            self.moved(stage);
            return;
        };
        let me = self.me.clone();
        self.moves_checking += 1;
        let spawned = std::thread::Builder::new()
            .name("workspace-move".into())
            .spawn(move || {
                let verdict = match scene.recv_timeout(std::time::Duration::from_secs(5)) {
                    Ok(scene) => pids
                        .iter()
                        .try_for_each(|&pid| scene.can_move(pid, to))
                        .map_err(|e| refusal(&e)),
                    Err(_) => Err("The workspaces could not be read: nothing moved.".to_string()),
                };
                me.job(Job::Moved { m, verdict });
            });
        if spawned.is_err() {
            self.moves_checking -= 1;
            eprintln!("lince-interface: a move to another workspace could not be checked");
        }
    }

    fn undo<H: Host>(&mut self, _stage: &mut Stage<H>, redo: bool) {
        if self.moves_checking > 0 || self.me.native.busy() {
            self.undos_held.push(redo);
            return;
        }
        let Some(answer) = self.sink.as_mut().and_then(|s| s.undo(redo)) else {
            return;
        };
        self.await_undo(redo,answer,None);
    }

    fn reviewed_undo<H:Host>(&mut self,stage:&mut Stage<H>,redo:bool,review:UndoReview) {
        let view=self.canvas_view_now(stage);
        let UndoReview{version,workspace,expires_at_ms,reply}=review;
        let live=move || nucleus::execution::now().timestamp_millis()<expires_at_ms;
        if self.moves_checking>0 || self.me.native.busy() || self.undos_pending() || view.locked
            || view.active!=Some(workspace) || !live() {
            let _=reply.send(None);
            return;
        }
        let Some(answer)=self.sink.as_mut().and_then(|s|s.undo_at(redo,version,Box::new(live))) else {
            let _=reply.send(None);
            return;
        };
        self.await_undo(redo,answer,Some(reply));
    }

    fn await_undo(&mut self,redo:bool,answer:mpsc::Receiver<Option<lince_scene::Undone>>,
        reply:Option<UndoReply>) {
        let me = self.me.clone();
        let spawned = std::thread::Builder::new()
            .name("undo".into())
            .spawn(move || {
                let undone = answer
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .ok()
                    .flatten();
                me.job(Job::Undone { undone, redo, reply });
            });
        match spawned {
            Ok(_) => self.undos_in_flight += 1,
            Err(_) => eprintln!("lince-interface: an undo could not be asked for"),
        }
    }

    fn undos_pending(&self) -> bool {
        self.undos_in_flight > 0 || !self.undos_held.is_empty()
    }

    fn canvas_view_now<H: Host>(&self, stage: &mut Stage<H>) -> crate::canvas_host::View {
        let active = stage.active_workspace().and_then(|ws| self.spaces.pid_of(ws));
        let selected = stage
            .selection()
            .into_iter()
            .filter_map(|item| stage.item_pid(item))
            .collect();
        let locked = self
            .locked
            .as_ref()
            .is_some_and(|l| l.load(std::sync::atomic::Ordering::Acquire));
        crate::canvas_host::View {
            output: stage.active_output() as u8,
            active,
            selected,
            locked,
        }
    }

    fn undos_settled<H: Host>(&mut self, stage: &mut Stage<H>) {
        if self.undos_pending() {
            return;
        }
        if !self.held_views.is_empty() {
            let view = self.canvas_view_now(stage);
            for reply in self.held_views.drain(..) {
                let _ = reply.send(view.clone());
            }
        }
        for told in self.after_undos.drain(..) {
            let _ = told.send(());
        }
    }

    fn undone<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        undone: Option<lince_scene::Undone>,
        redo: bool,
    ) {
        let done = undone.map(|u| {
            let spaces = &self.spaces;
            let mut replay = crate::undo::replay(stage, &|ws| spaces.stage_of(ws), &u.applied);
            let settings = u.applied.iter().filter_map(|op| match op {
                SceneOp::Setting { pid, key, .. } if !pid.is_nil()
                    && !replay.placed.iter().any(|(n, _, _)| n.placement.pid == *pid) =>
                {
                    Some((*pid, key.clone()))
                }
                _ => None,
            }).collect::<Vec<_>>();
            if !settings.is_empty() && let Some(sink) = self.sink.as_mut() {
                let me = self.me.clone();
                let count = settings.len();
                if sink.query(Box::new(move |scene| {
                    crate::canvas_host::native::restore_settings(&me, scene, settings);
                })) {
                    replay.later = replay.later.saturating_sub(count);
                }
            }
            crate::theme::replay(self.content.as_ref(), &u.applied);
            self.spaces.world_changes(stage, &u.applied);
            crate::spaces::components::surface::replay(self.content.as_ref(), &u.applied);
            (
                replay,
                u.label.unwrap_or_else(|| std::sync::Arc::from("change")),
                u.conflicts.len(),
            )
        });
        if done.is_some() {
            self.moved(stage);
        }
        if let Some(p) = &self.content {
            p.post(move |w: &mut World| crate::undo::apply(w, done, redo));
        }
        self.undos_in_flight = self.undos_in_flight.saturating_sub(1);
        self.undos_settled(stage);
    }

    #[cfg(test)]
    pub(crate) fn queued_additions(&mut self) -> Vec<Request> {
        self.rx.try_iter().map(|job| match job {
            Job::Add(request, None, _) => request,
            _ => panic!("expected a centred placement request"),
        }).collect()
    }

    pub fn new(
        programs: Option<Programs>,
        canvas: u8,
        workspace: Pid,
        sink: Option<SharedSink>,
    ) -> std::io::Result<(Ext, Adder)> {
        #[cfg(target_os = "linux")]
        let (read, write) = UnixStream::pair()?;
        #[cfg(target_os = "linux")]
        read.set_nonblocking(true)?;
        #[cfg(target_os = "linux")]
        write.set_nonblocking(true)?;
        let (tx, rx) = mpsc::channel();
        let adder = Adder {
            setup: Default::default(),
            native: Default::default(),
            tx,
            #[cfg(target_os = "linux")]
            wake: Arc::new(write),
            #[cfg(not(target_os = "linux"))]
            wake: std::thread::current(),
        };
        Ok((
            Ext {
                programs,
                rx,
                #[cfg(target_os = "linux")]
                wake: read,
                spaces: crate::spaces::Spaces::one(workspace, canvas),
                sink,
                next_group: first_group(),
                grants: None,
                gestures: Vec::new(),
                assets: std::path::PathBuf::new(),
                me: adder.clone(),
                content: None,
                mesh: MeshEffects::default(),
                floating: Default::default(),
                canvas: crate::background::Looks::default(),
                locked: None,
                window: crate::tray::Window::default(),
                #[cfg(target_os = "linux")]
                mapped_seen: 0,
                moves_checking: 0,
                undos_held: Vec::new(),
                additions_held: VecDeque::new(),
                undos_in_flight: 0,
                held_views: Vec::new(),
                after_undos: Vec::new(),
            },
            adder,
        ))
    }

    fn moved<H: Host>(&self, stage: &Stage<H>) {
        if let Some(p) = &self.content {
            let held = crate::overview::held(stage, &self.spaces.stages());
            p.post(move |w: &mut World| crate::workspace::refresh_overview(w, held));
        }
    }

    pub fn spaces_mut(&mut self) -> &mut crate::spaces::Spaces {
        &mut self.spaces
    }

    pub fn set_assets(&mut self, assets: std::path::PathBuf) {
        self.assets = assets;
    }

    pub fn set_canvas<H: Host>(&mut self, stage: &mut Stage<H>, looks: crate::background::Looks) {
        self.canvas = looks;
        self.paint(stage, None);
    }

    fn paint<H: Host>(&self, stage: &mut Stage<H>, only: Option<Pid>) {
        for ws in self.spaces.stages() {
            if let Some(pid) = self
                .spaces
                .pid_of(ws)
                .filter(|&pid| only.is_none_or(|o| o == pid))
            {
                stage.set_background(ws, self.canvas.background(pid));
            }
        }
    }

    pub fn place_saved<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        others: Vec<crate::spaces::Load>,
        held: Vec<crate::spaces::Load>,
        order: &[Pid],
    ) -> Vec<crate::spaces::Placed> {
        let room = crate::spaces::MAX_PLACED.saturating_sub(self.spaces.count());
        let mut others = others.into_iter();
        let placed: Vec<crate::spaces::Placed> = others
            .by_ref()
            .take(room)
            .map(|l| {
                let p = crate::spaces::place(stage, &l);
                self.spaces.placed(l.pid, p.stage, l.cameras);
                self.spaces.set_world(l.pid, p.world, &l);
                if let Some(programs) = self.programs.as_mut() {
                    programs.set_saved_places(p.stage, l.programs);
                }
                p
            })
            .collect();
        for l in held.into_iter().chain(others) {
            self.spaces.hold(l);
        }
        self.spaces.set_order(stage, order);
        placed
    }

    pub fn show_saved_outputs<H: Host>(
        &self,
        stage: &mut Stage<H>,
        saved: Option<&BTreeMap<lince_scene::Text, lince_scene::Output>>,
    ) -> Vec<(lince_scene::Text, Option<u8>)> {
        let names: Vec<lince_scene::Text> = stage
            .output_descs()
            .iter()
            .map(|o| lince_scene::Text::from(o.name.as_str()))
            .collect();
        names
            .into_iter()
            .enumerate()
            .map(|(o, key)| {
                if let (Some(view), Some(rec)) =
                    (stage.canvas_view(o), saved.and_then(|m| m.get(&key)))
                {
                    let want = rec
                        .workspace
                        .into_iter()
                        .chain(rec.history.iter().copied())
                        .find_map(|p| self.spaces.stage_of(p));
                    if let Some(ws) = want {
                        stage.restore_view_workspace(view, ws);
                    }
                }
                let shown = stage.shown_workspace(o);
                (key, shown)
            })
            .collect()
    }

    pub fn save_cameras<H: Host>(&mut self, stage: &Stage<H>) {
        let ops = self.spaces.camera_ops(stage);
        if let Some(sink) = self.sink.as_mut().filter(|_| !ops.is_empty()) {
            sink.push(Batch { group: 0, ops });
            for _ in 0..100 {
                if sink.pump() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    pub fn set_grants(&mut self, grants: crate::grants::Grants) {
        self.grants = Some(grants);
    }

    fn next_request<H: Host>(&mut self, stage: &mut Stage<H>) -> Option<Job> {
        loop {
            if !self.additions_held.is_empty() && !self.me.native.layout_pending() {
                let job = self.additions_held.pop_front()?;
                if !self.canvas_view_now(stage).locked {
                    return Some(job);
                }
                if let Job::Add(request, ..)
                | Job::AddNear(request, ..)
                | Job::AddFrom { request, .. } = job
                {
                    request.poster.post(move |w| (request.done)(w, None, &[]));
                }
                continue;
            }
            let mut job = self.rx.try_recv().ok()?;
            if matches!(job, Job::Add(..) | Job::AddNear(..) | Job::AddFrom { .. })
                && (!self.additions_held.is_empty() || self.me.native.layout_pending())
            {
                if let Job::Add(_, _, workspace) = &mut job
                    && workspace.is_none()
                {
                    *workspace = stage.active_workspace();
                }
                self.additions_held.push_back(job);
                continue;
            }
            return Some(job);
        }
    }

    fn take_requests<H: Host>(&mut self, stage: &mut Stage<H>) {
        #[cfg(target_os = "linux")]
        let mut buf = [0u8; 64];
        #[cfg(target_os = "linux")]
        while matches!(self.wake.read(&mut buf), Ok(n) if n > 0) {}
        while let Some(job) = self.next_request(stage) {
            match job {
                #[cfg(target_os = "linux")]
                Job::ScreenshotKeys(keys) => stage.set_screenshot_keys(keys),
                Job::Locate {
                    output,
                    item,
                    slot,
                    rect,
                    reply,
                } => {
                    let hidden = stage
                        .item_row(item)
                        .is_some_and(|row| stage.shell().placements.hidden(row));
                    let _ = reply.send(
                        stage
                            .control_on_screen(output, item, slot, rect)
                            .map(|b| (b, hidden)),
                    );
                }
                Job::Standing { items, then } => {
                    let (pl, now) = (&stage.shell().placements, lince_wire::now_ns());
                    then(
                        items
                            .iter()
                            .map(|&item| {
                                let row = stage.item_row(item)?;
                                let i = row as usize;
                                let moved_by = match pl.authority[i] {
                                    Authority::Authored => "its saved place",
                                    Authority::Tile => "the tiling",
                                    Authority::Physics => "physics",
                                    Authority::Held => "the pointer",
                                    Authority::Spring => "a spring",
                                };
                                let last = pl.last_move_ns[i];
                                Some(Standing {
                                    workspace: pl.workspace[i],
                                    hidden: pl.hidden(row),
                                    moved_by,
                                    moving: last != 0 && now.saturating_sub(last) < 1_000_000_000,
                                })
                            })
                            .collect(),
                    );
                }
                Job::Add(request, at, workspace) => {
                    self.carry_out(stage, request, at, workspace, None);
                }
                Job::AddNear(request, near, neighbours) => {
                    let Some(workspace) = stage.item_workspace(near) else {
                        request.poster.post(move |w| (request.done)(w, None, &[]));
                        continue;
                    };
                    let at = stage.item_row(near).map(|row| {
                        let pl = &stage.shell().placements;
                        let pose = pl.resolved[row as usize];
                        let centre = [pose.pos[0], pose.pos[1]];
                        let (Some(neighbours), [item]) = (neighbours, request.items.as_slice()) else {
                            return centre;
                        };
                        let size = item.placement.natural.map(f64::from);
                        let half = f64::from(pl.half_ext[row as usize][0] * pose.scale);
                        let occupied = neighbours.into_iter().filter_map(|id| {
                            use lince_stage::shell::placements::pl_flags;
                            let i = stage.item_row(id)? as usize;
                            if pl.workspace[i] != pl.workspace[row as usize]
                                || pl.flags[i] & (pl_flags::PINNED | pl_flags::HIDDEN | pl_flags::REMOVED) != 0
                            {
                                return None;
                            }
                            let p = pl.resolved[i];
                            let [width, height, _] = pl.half_ext[i].map(|v| 2. * f64::from(v * p.scale));
                            Some([p.pos[0], p.pos[1], width, height])
                        });
                        crate::canvas_host::desk::free_beside(centre, half, size, occupied)
                    });
                    self.carry_out(stage, request, at, Some(workspace), Some(near));
                }
                Job::Gallery {
                    items,
                    poster,
                    done,
                } => {
                    let (ws, ids) = crate::gallery::place(stage, &items);
                    poster.post(move |w: &mut World| done(w, ws, ids));
                }
                Job::AddFrom {
                    request,
                    owner,
                    workspace,
                    beside,
                } => {
                    let shown = stage.item_workspace(owner);
                    let row = stage.item_row(owner).filter(|&row| {
                        !stage.shell().placements.hidden(row)
                            && shown.and_then(|ws| self.spaces.pid_of(ws)) == Some(workspace)
                    });
                    if let Some(row) = row {
                        let pl = &stage.shell().placements;
                        let pose = pl.resolved[row as usize];
                        let at = beside.then(|| {
                            let owner_half =
                                f64::from(pl.half_ext[row as usize][0]) * f64::from(pose.scale);
                            let child_half = request
                                .items
                                .first()
                                .map_or(0., |n| f64::from(n.placement.natural[0]) * 0.5);
                            [pose.pos[0] + owner_half + 24. + child_half, pose.pos[1]]
                        });
                        self.carry_out(stage, request, at, shown, None);
                    } else {
                        request.poster.post(move |w| (request.done)(w, None, &[]));
                    }
                }
                Job::Pids { items, then } => {
                    then(items.iter().map(|&i| stage.item_pid(i)).collect())
                }
                Job::Granted { requester, grants } => stage.file_granted(requester, grants),
                Job::Refused { requester, reason } => stage.file_refused(requester, reason),
                Job::SceneFacts {
                    want,
                    showoff,
                    then,
                } => {
                    let selected: Vec<(ItemId, Option<Pid>)> = stage
                        .selection()
                        .into_iter()
                        .map(|item| (item, stage.item_pid(item)))
                        .collect();
                    let linked = want.and_then(|pid| {
                        let pl = &stage.shell().placements;
                        (0..pl.len() as usize).find_map(|row| match pl.content[row] {
                            lince_stage::shell::placements::ContentRef::Native(item)
                                if stage.item_pid(item) == Some(pid) =>
                            {
                                Some(item)
                            }
                            _ => None,
                        })
                    });
                    let wanted: Vec<Pid> = selected
                        .iter()
                        .filter_map(|(_, pid)| *pid)
                        .chain(want)
                        .collect();
                    let scene = self
                        .sink
                        .as_mut()
                        .and_then(|sink| crate::scene_doc::bridge::ask_rows(sink, wanted, showoff));
                    let copies = self.sink.as_ref().and_then(|sink| sink.scene_copies());
                    then(crate::scene_doc::bridge::StageFacts {
                        selected,
                        linked,
                        scene,
                        copies,
                    });
                }
                Job::Toolbar(change) => {
                    let Some((canvas, area, origin)) = stage.toolbar_layout(change.entry) else {
                        continue;
                    };
                    let Some(ws) = self.spaces.pid_of(canvas) else {
                        continue;
                    };
                    let Some(ops) = change.operations(stage, ws, area, origin) else {
                        continue;
                    };
                    if self.me.canvas_edits(ops.clone(), Vec::new()) {
                        self.me.save(ops);
                    }
                }
                Job::Carry(ops) => {
                    self.spaces.world_changes(stage, &ops);
                    let _ = crate::undo::replay(stage, &|ws| self.spaces.stage_of(ws), &ops);
                    if let Some(sink) = self.sink.as_mut() {
                        let group = self.next_group;
                        self.next_group += 1;
                        sink.push(Batch { group, ops });
                    }
                }
                Job::Save(ops) => {
                    self.spaces.world_changes(stage, &ops);
                    if let Some(sink) = self.sink.as_mut() {
                        let group = self.next_group;
                        self.next_group += 1;
                        sink.push(Batch { group, ops });
                    }
                }
                Job::CanvasDocument(task) => {
                    let view = self.canvas_view_now(stage);
                    if view.active != Some(task.workspace) || view.locked {
                        let _ = task.reply.send(Err(
                            "Scene request is outside the active local workspace.".into(),
                        ));
                    } else if let Some(poster) = self.content.as_ref() {
                        poster.post(move |w| crate::scene_doc::canvas::dispatch(w, *task));
                    }
                }
                Job::PhysicalBoards(read) => {
                    let view = self.canvas_view_now(stage);
                    if view.active != Some(read.workspace) || view.locked {
                        continue;
                    }
                    let Some(poster) = &self.content else {
                        continue;
                    };
                    let owners = stage
                        .shell()
                        .placements
                        .content
                        .iter()
                        .filter_map(|c| {
                            let lince_stage::shell::placements::ContentRef::Native(item) = c else {
                                return None;
                            };
                            let pid = stage.item_pid(*item)?;
                            read.placements.get(&pid).map(|id| (id.clone(), *item))
                        })
                        .collect();
                    poster.post(move |w| read.answer(w, owners));
                }
                Job::ProjectedEffects(wants, reply) => {
                    let locked = self
                        .locked
                        .as_ref()
                        .is_some_and(|l| l.load(std::sync::atomic::Ordering::Acquire));
                    let wants = if locked { Vec::new() } else { wants };
                    let keep: Vec<ItemId> = wants.iter().map(|want| want.item).collect();
                    stage.keep_effect_readbacks(&keep);
                    let mut read = Vec::new();
                    for want in wants {
                        let steps = crate::effects::volume::steps_of(&want.program).unwrap_or(0);
                        if stage.show_effect_readback(
                            want.item,
                            &want.program,
                            steps,
                            want.size,
                            want.frozen,
                            Some(want.report),
                        ) && let Some(pixels) = stage.effect_readback(want.item)
                        {
                            read.push((want.item, pixels));
                        }
                    }
                    let _ = reply.send(read);
                }
                Job::CanvasCall(pid, call) => {
                    if self
                        .locked
                        .as_ref()
                        .is_some_and(|l| l.load(std::sync::atomic::Ordering::Acquire))
                    {
                        continue;
                    }
                    let item = stage
                        .shell()
                        .placements
                        .content
                        .iter()
                        .find_map(|c| match c {
                            lince_stage::shell::placements::ContentRef::Native(i)
                                if stage.item_pid(*i) == Some(pid) =>
                            {
                                Some(*i)
                            }
                            _ => None,
                        });
                    if let (Some(owner), Some(poster)) = (item, self.content.as_ref()) {
                        poster.post(move |w| crate::canvas_host::balloon::call(w, owner, call));
                    }
                }
                Job::CanvasParts(pid, reply) => {
                    let item = stage
                        .shell()
                        .placements
                        .content
                        .iter()
                        .find_map(|c| match c {
                            lince_stage::shell::placements::ContentRef::Native(i)
                                if stage.item_pid(*i) == Some(pid) =>
                            {
                                Some(*i)
                            }
                            _ => None,
                        });
                    if let (Some(item), Some(poster)) = (item, self.content.as_ref()) {
                        poster.post(move |w| {
                            let _ = reply.send(crate::canvas_host::native_parts::describe(w, item));
                        });
                    } else {
                        let _ = reply.send(Vec::new());
                    }
                }
                Job::ShowSketch(workspace, near, ids) => {
                    let current = self.canvas_view_now(stage);
                    let Some(view) = stage.canvas_view(stage.active_output()) else {
                        continue;
                    };
                    let shown = stage.active_workspace();
                    if current.locked
                        || current.active != Some(workspace)
                        || shown.is_none()
                        || shown != stage.item_workspace(near)
                    {
                        continue;
                    }
                    let items: Vec<_> = sketch_items(stage, &ids)
                        .filter(|&i| stage.item_workspace(i) == shown)
                        .map(Some)
                        .collect();
                    bring_into_view(stage, view, near, &items, Reveal::FioteSketch);
                }
                Job::EndSketch(frame) => {
                    stage.cancel_capture(frame);
                    stage.end_capture_session(frame);
                }
                Job::Sketch(frame, ids, reply) => {
                    let view = self.canvas_view_now(stage);
                    if view.locked {
                        continue;
                    }
                    let Some(desc) = stage.output_descs().get(stage.active_output()).cloned() else {
                        continue;
                    };
                    let items = sketch_items(stage, &ids).collect();
                    let (width, height) = (desc.width, desc.height);
                    let write = Arc::new(move |rect: [i32; 4], bytes: &[u8], stride: usize| {
                        let size = width as usize * height as usize * 4;
                        if rect != [0, 0, width as i32, height as i32]
                            || stride != width as usize * 4
                            || bytes.len() < size
                        {
                            return false;
                        }
                        reply
                            .send(([width, height], bytes[..size].to_vec()))
                            .is_ok()
                    });
                    stage.capture_sketch(frame, items, write);
                }
                Job::NativeTransfer(m) => {
                    if m.to_pid.is_some_and(|id| stage.workspace_of_pid(id) == Some(m.to)) {
                        stage.carry_out_workspace_move(&m);
                        self.moved(stage);
                    }
                }
                Job::NativeReview(serial, edit, review, reply) => {
                    let target = self.content.clone().and_then(|poster| {
                        stage.review_drop(serial, &edit, review).map(|item| (item, poster))
                    });
                    let _ = reply.send(target);
                }
                Job::NativeFinished(serial, accepted, message) => {
                    if serial != 0 {
                        stage.resolve_gesture(serial, accepted);
                    }
                    if let Some(poster) = &self.content {
                        poster.post(move |w| {
                            if let Some(message) = message {
                                w.notices.push(message.into());
                            }
                        });
                    }
                    if self.moves_checking == 0 && !self.me.native.busy() {
                        for redo in std::mem::take(&mut self.undos_held) {
                            self.undo(stage, redo);
                        }
                        self.undos_settled(stage);
                    }
                }
                Job::CanvasView(reply) => {
                    stage.apply_arrived();
                    for r in stage.take_undo_requests() {
                        self.undo(stage, r.redo);
                    }
                    if self.undos_in_flight > 0 || (!self.undos_held.is_empty() && !self.me.native.busy()) {
                        self.held_views.push(reply);
                    } else {
                        let _ = reply.send(self.canvas_view_now(stage));
                    }
                }
                Job::UndoAndTell { redo, told, review } => {
                    stage.apply_arrived();
                    for r in stage.take_undo_requests() {
                        self.undo(stage, r.redo);
                    }
                    if let Some(review)=review {
                        self.reviewed_undo(stage,redo,review);
                    } else if let Some(told)=told {
                        self.undo(stage, redo);
                        self.after_undos.push(told);
                        self.undos_settled(stage);
                    }
                }
                Job::CanvasSpaces(updates, new) => {
                    let mut created = Vec::new();
                    for load in new {
                        if self.spaces.stage_of(load.pid).is_some() {
                            continue;
                        }
                        let space = crate::spaces::place(stage, &load);
                        self.spaces.placed(load.pid, space.stage, load.cameras);
                        self.spaces.set_world(load.pid, space.world, &load);
                        created.push(space);
                    }
                    if let Some(poster) = &self.content {
                        poster.post(move |w| crate::workspace::canvas_changed(w, updates, created));
                    }
                }
                Job::CanvasEdits(ops, refresh, force) => {
                    crate::theme::replay(self.content.as_ref(), &ops);
                    crate::spaces::components::surface::replay(self.content.as_ref(), &ops);
                    self.spaces.world_changes(stage, &ops);
                    let replay = crate::undo::replay(stage, &|ws| self.spaces.stage_of(ws), &ops);
                    let items = &stage.shell().placements.content;
                    let refreshed: Vec<_> = refresh
                        .into_iter()
                        .filter_map(|n| {
                            let item = items.iter().find_map(|c| match c {
                                lince_stage::shell::placements::ContentRef::Native(i)
                                    if stage.item_pid(*i) == Some(n.placement.pid) =>
                                {
                                    Some(*i)
                                }
                                _ => None,
                            })?;
                            Some((self.spaces.stage_of(n.placement.workspace)?, item, n))
                        })
                        .collect();
                    if let Some(poster) = &self.content {
                        poster.post(move |w| {
                            w.remove(&replay.removed);
                            crate::store::forget(w, &replay.removed);
                            for (n, ws, item) in replay.placed {
                                crate::store::declare_in(w, item, &n, Some(ws));
                            }
                            for (ws, item, n) in refreshed {
                                if !force && crate::canvas_host::native_parts::refresh(w, item, &n) {
                                    continue;
                                }
                                let early =
                                    w.items.get(&item).map(|old| lince_content::world::Early {
                                        config: Some((
                                            old.size_serial,
                                            old.size,
                                            old.px_per_logical,
                                        )),
                                        demand: Some(old.demand),
                                    });
                                w.remove_item(item);
                                if let Some(state) = early {
                                    w.early.insert(item, state);
                                }
                                crate::store::forget(w, &[item]);
                                crate::store::declare_in(w, item, &n, Some(ws));
                            }
                        });
                    }
                    self.moved(stage);
                }
                Job::Undone { undone, redo, reply } => {
                    let summary=undone.as_ref().map(|u|(u.applied.len(),u.conflicts.len()));
                    self.undone(stage,undone,redo);
                    if let Some(reply)=reply { let _=reply.send(summary); }
                }
                Job::Moved { m, verdict } => {
                    self.moves_checking = self.moves_checking.saturating_sub(1);
                    match verdict {
                        Err(reason) => stage.refuse_command(m.command, &reason),
                        Ok(()) if stage.portal_move_current(&m) => {
                            if let (Some(sink), Some(to)) = (self.sink.as_mut(), m.to_pid) {
                                let group = self.next_group;
                                self.next_group += 1;
                                sink.push(Batch {
                                    group,
                                    ops: move_ops(&m, to),
                                });
                            }
                            stage.carry_out_workspace_move(&m);
                            self.moved(stage);
                        }
                        Ok(()) => {}
                    }
                    if self.moves_checking == 0 {
                        for redo in std::mem::take(&mut self.undos_held) {
                            self.undo(stage, redo);
                        }
                    }
                }
                Job::Content(poster) => self.content = Some(poster),
                Job::Effects(changes) => {
                    let views: Vec<u32> = (0..stage.output_descs().len())
                        .filter_map(|o| stage.canvas_view(o))
                        .collect();
                    let mut mesh_moved = false;
                    for c in changes {
                        let (item, program, report, mesh, frozen) = match c {
                            crate::effects::Change::Hide { item } => {
                                if self.mesh.wanted.remove(&item).is_some() {
                                    self.mesh.on_item.remove(&item);
                                    mesh_moved = true;
                                }
                                for &v in &views {
                                    stage.hide_effect(v, item);
                                }
                                continue;
                            }
                            crate::effects::Change::Show {
                                item,
                                program,
                                report,
                                mesh,
                            } => (item, program, report, mesh, false),
                            crate::effects::Change::Snapshot {
                                item,
                                program,
                                report,
                                mesh,
                            } => (item, program, report, mesh, true),
                        };
                        if mesh {
                            if self
                                .mesh
                                .wanted
                                .insert(item, (program, report, frozen))
                                .is_none()
                            {
                                for &v in &views {
                                    stage.hide_effect(v, item);
                                }
                            }
                            mesh_moved = true;
                        } else {
                            if self.mesh.wanted.remove(&item).is_some() {
                                self.mesh.on_item.remove(&item);
                                mesh_moved = true;
                            }
                            match crate::effects::volume::steps_of(&program) {
                                Some(steps) => {
                                    for &v in &views {
                                        stage.show_volume_effect(
                                            v,
                                            item,
                                            &program,
                                            steps,
                                            effect_cadence(frozen),
                                            Some(report),
                                        );
                                    }
                                }
                                None => {
                                    for &v in &views {
                                        stage.show_effect(
                                            v,
                                            item,
                                            &program,
                                            effect_cadence(frozen),
                                            Some(report),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if mesh_moved {
                        self.match_mesh_effects(stage);
                    }
                }
                Job::LightReadings(readings) => {
                    let by_placement: Vec<_> = readings
                        .into_iter()
                        .filter_map(|(item, r)| Some((stage.item_pid(item)?, r)))
                        .collect();
                    self.spaces.light_readings(stage, &by_placement);
                }
                Job::Floating(changes) => {
                    self.floating.update(changes);
                    self.match_mesh_bodies(stage);
                    self.floating.sync(
                        stage,
                        &self.spaces,
                        &self.mesh.bodies,
                        self.content.as_ref(),
                    );
                }
                Job::Bodies(bodies) => {
                    for (item, mesh) in bodies {
                        match mesh {
                            Some(g) => {
                                self.mesh.bodies.insert(item, g);
                            }
                            None => {
                                self.mesh.bodies.remove(&item);
                            }
                        }
                    }
                    self.match_mesh_bodies(stage);
                    self.floating.sync(
                        stage,
                        &self.spaces,
                        &self.mesh.bodies,
                        self.content.as_ref(),
                    );
                }
                #[cfg(test)]
                Job::MeshProbe { materials, reply } => {
                    let mut on_material: Vec<(usize, u16, Pid, ItemId)> = self
                        .mesh
                        .on_material
                        .iter()
                        .map(|(at, shown)| (at.0, at.1, shown.1, shown.0))
                        .collect();
                    on_material.sort();
                    let mut on_item: Vec<ItemId> = self.mesh.on_item.keys().copied().collect();
                    on_item.sort();
                    let slots = materials
                        .iter()
                        .map(|(ws, material)| stage.world_material(*ws, *material))
                        .collect();
                    let _ = reply.send(MeshProbe {
                        on_material,
                        on_item,
                        views: stage.effects_probe().views,
                        slots,
                    });
                }
                Job::CaptureSource(item, window) => stage.capture_window_source(item, window),
                Job::Hand(job) => crate::media::hand::apply(
                    stage,
                    self.programs.as_ref().is_some_and(|p| p.locked()),
                    job,
                ),
                Job::Capture(job) => {
                    crate::media::capture::apply(stage, self.programs.as_mut(), job)
                }
                Job::Desktop(job) => job(stage),
                #[cfg(target_os = "linux")]
                Job::ParkStatus(on_displays, reply) => {
                    if let Some(programs) = &self.programs {
                        let _ = reply.send(programs.park_status(stage, on_displays));
                    }
                }
                Job::Window(message) => self.window.take(stage, message, self.content.as_ref()),
                Job::Bind(chords) => {
                    for (mods, keysym, cmd) in chords {
                        stage.set_binding(lince_wire::Mods(mods), keysym, cmd);
                    }
                }
                Job::Size { item, size } => {
                    stage.resize_item(item, size);
                    if let (Some(pid), Some(sink)) = (stage.item_pid(item), self.sink.as_mut()) {
                        let group = self.next_group;
                        self.next_group += 1;
                        sink.push(Batch {
                            group,
                            ops: vec![SceneOp::SetPlacement {
                                pid,
                                value: lince_scene::PlacementValue::Natural(size),
                            }],
                        });
                        stage.remember_size(item, size);
                    }
                }
                Job::Follow { leader, follower } => {
                    stage.follow_box(leader, follower);
                }
                Job::Show { workspace, item, output } => {
                    self.spaces.show(stage, workspace, item, output);
                }
                Job::Doorways(doors) => {
                    for door in &doors {
                        if door.depth != 0 {
                            self.spaces.prepare_world(stage, door.to, &self.assets);
                        }
                    }
                    stage.set_doorways(doors);
                }
                Job::Arrive {
                    from,
                    to,
                    output,
                    pose,
                    poster,
                } => {
                    let entered = if let (Some(view), Some(source), Some(target)) = (
                        stage.canvas_view(usize::from(output)),
                        self.spaces.stage_of(from),
                        self.spaces.stage_of(to),
                    ) {
                        if stage.shown_workspace(usize::from(output)) != Some(source) {
                            false
                        } else {
                            let op = self.spaces.set_spatial(stage, to, true, &self.assets);
                            let entered = stage.enter_door(view, source, target, pose);
                            if entered {
                                if let (Some(op), Some(sink)) = (op, self.sink.as_mut()) {
                                    let group = self.next_group;
                                    self.next_group += 1;
                                    sink.push(Batch {
                                        group,
                                        ops: vec![op],
                                    });
                                }
                                poster.post(move |w: &mut World| {
                                    crate::workspace::mark_spatial(w, target, true)
                                });
                            } else if op.is_some() {
                                self.spaces.set_spatial(stage, to, false, &self.assets);
                            }
                            entered
                        }
                    } else {
                        false
                    };
                    if !entered {
                        poster.post(|w: &mut World| {
                            w.notices.push("This entrance has no accessible landing.".into());
                        });
                    }
                }
                Job::Order(order) => self.spaces.set_order(stage, &order),
                Job::Create {
                    mut load,
                    ops,
                    poster,
                    done,
                } => {
                    let placed = (self.spaces.count() < crate::spaces::MAX_PLACED).then(|| {
                        if load.spatial.is_none()
                            && (load.cameras.dim == lince_scene::Dim::Spatial || ops.iter().any(|op| match op {
                                SceneOp::SetSpatial { .. } => true,
                                SceneOp::AddPlacement(p) => crate::world3d::has_pose(&p.placement),
                                _ => false,
                            }))
                        {
                            let mut scene = Scene::new();
                            for op in &ops {
                                let _ = scene.apply(op);
                            }
                            load.spatial = crate::world3d::records(&scene, load.pid, &self.assets);
                        }
                        if let Some(sink) = self.sink.as_mut() {
                            let group = self.next_group;
                            self.next_group += 1;
                            sink.push(Batch { group, ops });
                        }
                        let p = crate::spaces::place(stage, &load);
                        self.spaces.placed(load.pid, p.stage, load.cameras);
                        self.spaces.set_world(load.pid,p.world,&load);
                        self.paint(stage, Some(load.pid));
                        p
                    });
                    poster.post(move |w: &mut World| done(w, placed));
                }
                Job::Canvas(workspace, canvas) => {
                    self.canvas.put(workspace, canvas);
                    self.paint(stage, workspace);
                }
                Job::Outline(colour) => {
                    stage.set_outline_colour(colour);
                }
                Job::Opening(catalog) => {
                    if let Some(p) = self.programs.as_mut() {
                        p.set_opening(catalog);
                    }
                }
                Job::ReapplyOpening { command, poster } => {
                    let lines = match self.programs.as_mut() {
                        Some(p) => p.reapply_opening(stage, command),
                        None => vec![crate::desktop::NO_COMPOSITOR.to_string()],
                    };
                    poster.post(move |w: &mut World| {
                        w.notices.extend(lines.into_iter().map(Arc::<str>::from))
                    });
                }
                Job::OpeningProbe(poster) => {
                    let found = self.programs.as_ref().map(|p| p.opening_selected(stage));
                    poster.post(move |w: &mut World| {
                        crate::desktop_settings::opening_probed(w, found)
                    });
                }
                Job::Locked(flag) => {
                    if let Some(p) = self.programs.as_ref() {
                        flag.store(p.locked(), std::sync::atomic::Ordering::Relaxed);
                    }
                    self.me.native.set_lock(flag.clone());
                    self.locked = Some(flag);
                }
                Job::Restore {
                    workspace,
                    poster,
                    done,
                } => {
                    if let Some((p, saved)) = self.spaces.restore(stage, workspace) {
                        if let Some(programs) = self.programs.as_mut() {
                            programs.set_saved_places(p.stage, saved);
                        }
                        self.paint(stage, Some(p.pid));
                        poster.post(move |w: &mut World| done(w, Some(p)));
                    }
                }
                Job::WorkspaceDynamics(pid, settings) => {
                    if let Some(ws) = self.spaces.stage_of(pid) {
                        stage.configure_dynamics(ws, settings);
                    }
                }
                Job::SaveCamera(pid) => {
                    if let (Some(op), Some(sink)) =
                        (self.spaces.camera_op(stage, pid), self.sink.as_mut())
                    {
                        sink.push(Batch {
                            group: 0,
                            ops: vec![op],
                        });
                    }
                }
                Job::Record(ops) => {
                    self.spaces.world_changes(stage, &ops);
                    if let Some(sink) = self.sink.as_mut() {
                        sink.push(Batch { group: 0, ops });
                    }
                }
                Job::Held { poster, done } => {
                    let held = crate::overview::held(stage, &self.spaces.stages());
                    poster.post(move |w: &mut World| done(w, held));
                }
                Job::Spatial {
                    workspace,
                    spatial,
                    done,
                } => {
                    let op = self
                        .spaces
                        .set_spatial(stage, workspace, spatial, &self.assets);
                    let changed = op.is_some();
                    if let (Some(op), Some(sink)) = (op, self.sink.as_mut()) {
                        let group = self.next_group;
                        self.next_group += 1;
                        sink.push(Batch {
                            group,
                            ops: vec![op],
                        });
                    }
                    if let Some((poster, done)) = done {
                        poster.post(move |w: &mut World| done(w, changed));
                    }
                }
            }
            if self.spaces.world_rev() != self.mesh.seen {
                self.floating.world_changed(stage);
                self.match_mesh_effects(stage);
            }
        }
    }

    fn match_mesh_bodies<H: Host>(&mut self, stage: &mut Stage<H>) {
        if self.mesh.bodies.is_empty() && self.mesh.bodies_set.is_empty() {
            return;
        }
        let mut want: HashMap<ItemId, (u8, Pid, Arc<lince_world::effect::mesh::Geometry>)> =
            HashMap::new();
        for (&item, g) in &self.mesh.bodies {
            if self.floating.contains(item) || !self.mesh.wanted.contains_key(&item) {
                continue;
            }
            if let (Some(ws), Some(placement)) = (stage.item_workspace(item), stage.item_pid(item))
            {
                want.insert(item, (ws, placement, g.clone()));
            }
        }
        let same = |a: &(u8, Pid, Arc<lince_world::effect::mesh::Geometry>),
                    b: &(u8, Pid, Arc<lince_world::effect::mesh::Geometry>)| {
            a.0 == b.0 && a.1 == b.1 && Arc::ptr_eq(&a.2, &b.2)
        };
        self.mesh
            .bodies_set
            .retain(|_, set| stage.has_effect_mesh(set.0, set.1));
        let gone: Vec<ItemId> = self
            .mesh
            .bodies_set
            .iter()
            .filter(|(item, set)| want.get(*item).is_none_or(|w| !same(w, *set)))
            .map(|(item, _)| *item)
            .collect();
        for item in gone {
            if let Some((ws, placement, _)) = self.mesh.bodies_set.remove(&item) {
                stage.set_effect_mesh(ws, placement, None);
            }
        }
        for (item, w) in want {
            if self.mesh.bodies_set.contains_key(&item) {
                continue;
            }
            if stage.set_effect_mesh(w.0, w.1, Some(&*w.2)) {
                self.mesh.bodies_set.insert(item, w);
            }
        }
    }

    fn match_mesh_effects<H: Host>(&mut self, stage: &mut Stage<H>) {
        self.match_mesh_bodies(stage);
        self.mesh.seen = self.spaces.world_rev();
        if self.mesh.wanted.is_empty()
            && self.mesh.on_material.is_empty()
            && self.mesh.on_item.is_empty()
        {
            return;
        }
        let views: Vec<u32> = (0..stage.output_descs().len())
            .filter_map(|o| stage.canvas_view(o))
            .collect();
        let mut to_material: HashMap<(usize, u16), (ItemId, Pid, Shown)> = HashMap::new();
        let mut to_item: HashMap<ItemId, Shown> = HashMap::new();
        for (&item, shown) in &self.mesh.wanted {
            match stage
                .item_pid(item)
                .and_then(|placement| self.spaces.material_of(stage, placement))
            {
                Some((world, slot, material)) if !to_material.contains_key(&(world, slot)) => {
                    to_material.insert((world, slot), (item, material, shown.clone()));
                }
                _ => {
                    to_item.insert(item, shown.clone());
                }
            }
        }
        let gone: Vec<(usize, u16)> = self
            .mesh
            .on_material
            .iter()
            .filter(|(at, shown)| to_material.get(at).is_none_or(|want| want.1 != shown.1))
            .map(|(at, _)| *at)
            .collect();
        for at in gone {
            stage.hide_material_effect(at.0, at.1);
            self.mesh.on_material.remove(&at);
        }
        let left: Vec<ItemId> = self
            .mesh
            .on_item
            .keys()
            .copied()
            .filter(|item| !to_item.contains_key(item))
            .collect();
        for item in left {
            for &v in &views {
                stage.hide_effect(v, item);
            }
            self.mesh.on_item.remove(&item);
        }
        for (at, want) in to_material {
            if self.mesh.on_material.get(&at) == Some(&want) {
                continue;
            }
            if stage
                .show_effect_on_material(
                    at.0,
                    at.1,
                    &want.2.0,
                    effect_cadence(want.2.2),
                    Some(want.2.1),
                )
                .is_some()
            {
                self.mesh.on_material.insert(at, want);
            } else {
                to_item.insert(want.0, want.2);
            }
        }
        for (item, want) in to_item {
            if self.mesh.on_item.get(&item) == Some(&want) {
                continue;
            }
            for &v in &views {
                stage.show_effect(v, item, &want.0, effect_cadence(want.2), Some(want.1));
            }
            self.mesh.on_item.insert(item, want);
        }
    }

    fn carry_out<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        request: Request,
        at: Option<[f64; 2]>,
        target: Option<u8>,
        near: Option<ItemId>,
    ) {
        let Request {
            mut items,
            groups,
            poster,
            done,
            world,
        } = request;
        let Some(view) = target.or_else(|| stage.active_workspace())
            .and_then(|ws| store_view(stage, ws))
        else {
            poster.post(move |w| done(w, None, &[]));
            return;
        };
        let canvas = stage.shell().views[view as usize].workspace;
        let mut centre = at
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .unwrap_or_else(|| stage.view_camera(view).map_or([0.0, 0.0], |(c, _)| c));
        if let Some((offset, size)) = stage.view_work_area(view, lince_workspace::edit::RESERVE) {
            let mut use_room = target.is_some();
            if let [item] = items.as_mut_slice()
                && let Content::Native { kind } = &item.placement.content
                && kind.as_ref() == crate::driver::ailuros_project::ENTRY.kind
                && item.placement.pin.is_none()
            {
                for (length, limit) in item.placement.natural.iter_mut().zip(size) {
                    *length = length.min(limit as f32);
                }
                use_room = true;
            }
            if at.is_none() && use_room {
                centre[0] -= offset[0];
                centre[1] -= offset[1];
            }
        }
        let workspace = self.spaces.pid_of(canvas).unwrap_or(Pid::NIL);
        let contact = if stage.has_workspace_surface(canvas)
            && items.iter().any(|item| item.placement.pin.is_none()) {
            let Some(contact) = stage.placement_contact(view,at) else {
                poster.post(move|w| {
                    w.notices.push("Aim at the workspace floor to place this Sand.".into());
                    done(w,None,&[]);
                });
                return;
            };
            centre=[contact.point[0],contact.point[1]];
            Some(contact)
        } else {None};
        if self.spaces.has_world(canvas)
            && let Some(ws) = stage.shell().workspaces.get(canvas as usize)
        {
            for item in &mut items {
                let p=&mut item.placement;
                if p.pin.is_some(){continue}
                let mut pos=p.pos.to_units();
                pos[2]+=ws.view3d.working_plane;
                if let Some(c)=contact{
                    use lince_wire::scale::SurfaceAlignment;
                    use lince_world::math::{Quat,Vec3,DVec3};
                    pos[2]+=c.point[2];
                    if p.orientation.is_none() {
                        match c.alignment {
                            SurfaceAlignment::Upright => {
                                if let Some(cam)=stage.workspace_spatial_camera(canvas){
                                    let f=cam.forward();
                                    let q=lince_world::camera::yaw_pitch_orient(f.x.atan2(-f.y),0.);
                                    p.orientation=Some(q.to_array());
                                    pos[2]+=f64::from(p.natural[1])*0.5;
                                }
                            }
                            SurfaceAlignment::Ground=>{
                                let normal=DVec3::from_array(c.normal).as_vec3();
                                let right=Vec3::Y.cross(normal).normalize_or_zero();
                                p.orientation=Some(Quat::from_basis(right,normal.cross(right),normal).normalize().to_array());
                                p.flags=p.flags.with(lince_scene::PlacementFlags::FOLLOW_SLOPE,true);
                                pos[2]+=f64::from(p.depth)*0.5+0.25;
                            }
                            SurfaceAlignment::Free=>{}
                        }
                    }
                }
                p.pos=WorldPos::from_units(pos);
            }
        }
        if !groups.is_empty() {
            let placements = &stage.shell().placements;
            let available = (lince_stage::shell::placements::ROW_CAPACITY - placements.len()) as usize
                + placements.free_rows();
            if stage.shell().workspaces.get(canvas as usize).is_none() || items.len() > available {
                poster.post(move |w| done(w, None, &[]));
                return;
            }
        }
        let placed = place_in(stage, canvas, centre, &items, self.spaces.has_world(canvas));
        let mut ops: Vec<SceneOp> = groups
            .into_iter()
            .map(|g| SceneOp::AddGroup {
                group: Box::new(g),
                settings: Vec::new(),
            })
            .collect();
        ops.extend(world.materials.into_iter().map(|mut m| {
            m.workspace = workspace;
            SceneOp::SetMaterial(Box::new(m))
        }));
        let mut added: Vec<Pid> = Vec::new();
        for (n, item) in items.into_iter().zip(&placed) {
            if item.is_none() {
                eprintln!(
                    "lince-interface: the Stage could not place “{}”",
                    n.placement.summary.title
                );
                continue;
            }
            let NewItem {
                mut placement,
                area,
                settings,
            } = n;
            placement.workspace = workspace;
            if placement.pin.is_none() {
                let off = placement.pos.to_units();
                placement.pos =
                    WorldPos::from_units([centre[0] + off[0], centre[1] + off[1], off[2]]);
            }
            added.push(placement.pid);
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                placement,
                at: ZAt::Top,
                area,
                settings,
            })));
        }
        ops.extend(
            world
                .records
                .into_iter()
                .filter(|(pid, _)| added.contains(pid))
                .map(|(pid, record)| SceneOp::SetSpatial {
                    pid,
                    spatial: Some(Box::new(record)),
                }),
        );
        if ops.iter().any(|op| matches!(op, SceneOp::AddPlacement(_))) {
            self.spaces.world_changes(stage, &ops);
            if let Some(sink) = self.sink.as_mut() {
                let group = self.next_group;
                self.next_group += 1;
                sink.push(Batch { group, ops });
            }
        }
        if let Some(near) = near {
            bring_into_view(stage, view, near, &placed, Reveal::Placement);
        }
        poster.post(move |w: &mut World| done(w, Some(canvas), &placed));
    }
}

fn store_view<H: Host>(stage: &Stage<H>, workspace: u8) -> Option<u32> {
    stage.output_of_workspace(workspace)
        .and_then(|o| stage.canvas_view(o))
}

fn sketch_items<'a, H: Host>(
    stage: &'a Stage<H>,
    ids: &'a [Pid],
) -> impl Iterator<Item = ItemId> + 'a {
    stage.shell().placements.content.iter().filter_map(|c| {
        let lince_stage::shell::placements::ContentRef::Native(item) = c else {
            return None;
        };
        stage.item_pid(*item).filter(|pid| ids.contains(pid)).map(|_| *item)
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Reveal {
    Placement,
    FioteSketch,
}

fn frame_items(
    reveal: Reveal,
    zoom: f64,
    room: [f64; 2],
    items: [f64; 4],
    together: [f64; 4],
) -> (f64, [f64; 4]) {
    let fit = (0..2).fold(zoom, |z, axis| {
        z.min(room[axis] / (together[axis + 2] - together[axis]))
    });
    if fit == zoom
        || (reveal == Reveal::FioteSketch
            && fit >= zoom / lince_workspace::toolbar::ZOOM_STEP.powi(2))
    {
        (fit, together)
    } else {
        (zoom, items)
    }
}

fn bring_into_view<H: Host>(
    stage: &mut Stage<H>,
    view: u32,
    near: ItemId,
    items: &[Option<ItemId>],
    reveal: Reveal,
) {
    let Some((centre, zoom)) = stage.view_camera(view) else {
        return;
    };
    let Some(v) = stage.shell().views.get(view as usize) else {
        return;
    };
    let scale = f64::from(v.px_per_logical);
    if !(scale.is_finite() && scale > 0.0 && zoom.is_finite() && zoom > 0.0) {
        return;
    }
    let margin = 16.;
    let room = [
        (f64::from(v.target.x1 - v.target.x0) / scale - 2. * margin).max(0.),
        (f64::from(v.target.y1 - v.target.y0) / scale - 2. * margin).max(0.),
    ];
    let pl = &stage.shell().placements;
    let bounds = |item: ItemId| -> Option<[f64; 4]> {
        let row = stage.item_row(item)? as usize;
        let (pose, ext) = (pl.resolved.get(row)?, pl.half_ext.get(row)?);
        let s = f64::from(pose.scale);
        let (hx, hy) = (f64::from(ext[0]) * s, f64::from(ext[1]) * s);
        Some([
            pose.pos[0] - hx,
            pose.pos[1] - hy,
            pose.pos[0] + hx,
            pose.pos[1] + hy,
        ])
    };
    let union = |a: [f64; 4], b: [f64; 4]| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    };
    let Some(added) = items
        .iter()
        .flatten()
        .filter_map(|&i| bounds(i))
        .reduce(union)
    else {
        return;
    };
    if reveal == Reveal::Placement
        && (0..2).all(|axis| {
            let half = room[axis] / (2. * zoom);
            added[axis] >= centre[axis] - half && added[axis + 2] <= centre[axis] + half
        })
    {
        return;
    }
    let together = bounds(near).map_or(added, |n| union(added, n));
    let (next, shown) = frame_items(reveal, zoom, room, added, together);
    let half = room.map(|length| length / (2. * next));
    let mut to = centre;
    for axis in 0..2 {
        let (lo, hi) = (shown[axis], shown[axis + 2]);
        if hi - lo > 2.0 * half[axis] || lo < to[axis] - half[axis] {
            to[axis] = lo + half[axis];
        } else if hi > to[axis] + half[axis] {
            to[axis] = hi - half[axis];
        }
    }
    if !to.iter().all(|c| c.is_finite()) {
        return;
    }
    if reveal == Reveal::FioteSketch {
        stage.camera_op(
            usize::from(v.output),
            lince_wire::screen::CameraOp::Frame {
                rect: [to[0] - half[0], to[1] - half[1], 2. * half[0], 2. * half[1]],
                margin,
                max_zoom: next,
            },
        );
    } else if to != centre || next != zoom {
        stage.set_camera(view, to, next);
    }
}

#[cfg(test)]
pub fn place<H: Host>(
    stage: &mut Stage<H>,
    canvas: u8,
    centre: [f64; 2],
    items: &[NewItem],
) -> Vec<Option<ItemId>> {
    place_in(stage, canvas, centre, items, false)
}

pub fn place_in<H: Host>(
    stage: &mut Stage<H>,
    canvas: u8,
    centre: [f64; 2],
    items: &[NewItem],
    spatial: bool,
) -> Vec<Option<ItemId>> {
    place_with(stage, canvas, centre, items, spatial, &HashMap::new())
}

pub fn place_with<H: Host>(
    stage: &mut Stage<H>,
    canvas: u8,
    centre: [f64; 2],
    items: &[NewItem],
    spatial: bool,
    placed: &HashMap<Pid, ItemId>,
) -> Vec<Option<ItemId>> {
    let ids: Vec<Option<ItemId>> = items
        .iter()
        .map(|n| {
            let p = &n.placement;
            let off = p.pos.to_units();
            let at = if p.pin.is_some() { [0.0, 0.0] } else { [centre[0] + off[0], centre[1] + off[1]] };
            let plane = crate::canvas_host::kanban::spatial_region(p, &n.settings);
            let (pose, half) = if (spatial || plane) && p.pin.is_none() {
                (Pose { pos: [at[0], at[1], off[2]], ..crate::world3d::pose(p) }, crate::world3d::half_ext(p))
            } else {
                (Pose::flat(at[0], at[1]), [p.natural[0] / 2.0, p.natural[1] / 2.0, 0.0])
            };
            let item = stage.add_item(canvas, pose, half, crate::window::literal_colour(p.summary.colour), Authority::Authored)?;
            stage.set_item_pid(item, p.pid);
            if matches!(p.content, Content::Area) && crate::areas::is_drawn(&n.settings) {
                stage.mark_drawn_area(item);
            }
            if let Some(group) = p.group {
                stage.restore_item_group(item, group);
            }
            if matches!(&p.content,lince_scene::Content::Native {kind} if kind.as_ref()==crate::records::WINDOW) {stage.capture_window_source(item,None);}
            Some(item)
        })
        .collect();
    let by_pid: HashMap<Pid, ItemId> = items
        .iter()
        .zip(&ids)
        .filter_map(|(n, id)| id.map(|i| (n.placement.pid, i)))
        .collect();
    for (n, id) in items.iter().zip(&ids) {
        let Some(item) = *id else { continue };
        let p = &n.placement;
        if let Some(pin) = p.pin {
            stage.set_item_pin(
                item,
                Some(ScreenPin {
                    anchor: pin.anchor,
                    offset: pin.offset,
                    scale: pin.scale,
                }),
            );
        }
        stage.set_item_flags(item, p.flags);
        if matches!(p.content, Content::Native { .. } | Content::Area) {
            stage.keep_item_detail(item);
        }
        if p.layer != 0 {
            stage.set_layer(item, p.layer);
        }
        match p.visibility {
            Visibility::Always => {}
            Visibility::EditMode => stage.set_visible(item, Visible::EditMode),
            Visibility::OnDemand => stage.set_visible(item, Visible::Shown(false)),
            Visibility::Reveal { trigger, hide_ms } => {
                match by_pid.get(&trigger).or_else(|| placed.get(&trigger)) {
                    Some(&t) => stage.set_reveal(item, t, hide_ms),
                    None => stage.set_visible(item, Visible::Always),
                }
            }
        }
        if let Content::Member { owner, key, .. } = &p.content
            && let Some(&o) = by_pid.get(owner)
        {
            stage.bind_member(o, *key, item);
        }
    }
    ids
}

pub fn saved_groups(scene: &Scene, workspace: Pid) -> Vec<(Pid, Vec<Pid>)> {
    let mut by: BTreeMap<Pid, Vec<Pid>> = BTreeMap::new();
    for p in scene
        .placements
        .values()
        .filter(|p| p.workspace == workspace)
    {
        if let Some(g) = p.group {
            by.entry(g).or_default().push(p.pid);
        }
    }
    by.into_iter().collect()
}

pub fn restore_existing_groups<H: Host>(
    stage: &mut Stage<H>,
    groups: &[(Pid, Vec<Pid>)],
    placed: &HashMap<Pid, ItemId>,
) {
    for (g, members) in groups {
        for &item in members.iter().filter_map(|p| placed.get(p)) {
            stage.restore_item_group(item, *g);
        }
    }
}

impl<H: Host> StageExtension<H> for Ext {
    #[cfg(target_os = "linux")]
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        let mut fds = self
            .programs
            .as_ref()
            .map(|p| <Programs as StageExtension<H>>::sources(p))
            .unwrap_or_default();
        fds.push(self.wake.as_fd());
        fds
    }

    fn dispatch(&mut self, stage: &mut Stage<H>, now: lince_stage::time::Ns) {
        self.take_requests(stage);
        #[cfg(not(target_os = "linux"))]
        let _ = now;
        #[cfg(target_os = "linux")]
        if let Some(p) = self.programs.as_mut() {
            p.dispatch(stage, now);
            if p.sharing_changed
                && let Some(poster) = &self.content
            {
                p.sharing_changed = false;
                let sessions = p.sharing();
                poster.post(move |w| crate::media::capture::publish(w, sessions));
            }
            if let Some(flag) = &self.locked {
                flag.store(p.locked(), std::sync::atomic::Ordering::Release);
                self.me.native.check_lock();
            }
            if p.stats.mapped != self.mapped_seen {
                self.mapped_seen = p.stats.mapped;
                if let Some(sink) = self.sink.as_mut() {
                    let mut ops = Vec::new();
                    for new in p.unsaved_windows(stage) {
                        let Some(workspace) = self.spaces.pid_of(new.workspace) else {
                            continue;
                        };
                        let mut placement = Placement::new(
                            Pid::generate(),
                            workspace,
                            Content::Program {
                                app_id: Text::from(new.app_id.as_str()),
                                command: None,
                            },
                            WorldPos::from_units([new.centre[0], new.centre[1], 0.0]),
                            new.size,
                        );
                        placement.summary.title = Text::from(&*new.title);
                        stage.set_saved_window(new.window, placement.pid, new.centre, new.size);
                        p.window_saved(new.surface, placement.pid);
                        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                            placement,
                            at: ZAt::Top,
                            area: None,
                            settings: Vec::new(),
                        })));
                    }
                    if !ops.is_empty() {
                        sink.push(Batch { group: 0, ops });
                    }
                }
                if let Some(poster) = self.content.as_ref() {
                    let profiles = p.profiles();
                    poster.post(move |w: &mut World| crate::records::window_profiles(w, profiles));
                }
            }
            let dropped = p.take_dropped();
            let drops = p.take_canvas_drops();
            if (!dropped.is_empty() || !drops.is_empty())
                && let (Some(at), Some(poster)) = (p.take_drop_at(), self.content.as_ref())
            {
                Adder::drop_point(poster, at);
            }
            if let Some(g) = self.grants.as_ref().filter(|_| !dropped.is_empty()) {
                g.gestures(
                    dropped
                        .into_iter()
                        .map(|gesture| crate::grants::Asked {
                            gesture,
                            requester: None,
                        })
                        .collect(),
                );
            }
            if let (Some(on), Some(poster)) = (p.take_drag_over(), self.content.as_ref()) {
                poster.post(move |w| crate::files::drag_over(w, on));
            }
            if let Some(poster) = self.content.as_ref() {
                for (mime, bytes) in drops {
                    poster.post(move |w| crate::files::canvas_drop(w, &mime, &bytes));
                }
            }
        }
    }

    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[SurfaceEvent]) {
        if let Some(poster) = &self.content
            && events
                .iter()
                .any(|e| matches!(e, SurfaceEvent::OutputChanged { .. }))
        {
            let outputs = crate::desktop_settings::StageSide::outputs(stage);
            poster.post(move |w| crate::desktop_settings::outputs_changed(w, &outputs));
        }
        match self.programs.as_mut() {
            #[cfg(not(target_os = "linux"))]
            Some(p) => match *p {},
            #[cfg(target_os = "linux")]
            Some(p) => p.surface_events(stage, events),
            None => lince_stage::surfaces::NoExtension.surface_events(stage, events),
        }
    }

    fn program_input(&mut self, stage: &mut Stage<H>, input: &[ProgramInput]) {
        match self.programs.as_mut() {
            #[cfg(not(target_os = "linux"))]
            Some(p) => match *p {},
            #[cfg(target_os = "linux")]
            Some(p) => p.program_input(stage, input),
            None => lince_stage::surfaces::NoExtension.program_input(stage, input),
        }
    }

    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[CaptureEvent]) {
        match self.programs.as_mut() {
            #[cfg(not(target_os = "linux"))]
            Some(p) => match *p {},
            #[cfg(target_os = "linux")]
            Some(p) => p.capture_events(stage, events),
            None => lince_stage::surfaces::NoExtension.capture_events(stage, events),
        }
    }

    fn file_gestures(&mut self, stage: &mut Stage<H>) {
        #[cfg(target_os = "linux")]
        if let Some(p) = self.programs.as_mut().filter(|p| p.locked()) {
            p.lock_confirm(stage);
            return;
        }
        self.floating.sync(
            stage,
            &self.spaces,
            &self.mesh.bodies,
            self.content.as_ref(),
        );
        if stage.take_close_request() {
            self.window
                .take(stage, crate::tray::Message::Close, self.content.as_ref());
        }
        for m in stage.take_workspace_moves() {
            self.workspace_move(stage, m);
        }
        for r in stage.take_undo_requests() {
            self.undo(stage, r.redo);
        }
        stage.take_file_gestures(&mut self.gestures);
        if self.gestures.is_empty() {
            return;
        }
        match &self.grants {
            Some(g) => {
                let asked = self
                    .gestures
                    .drain(..)
                    .map(|mut gesture| {
                        let requester = if gesture.kept {
                            stage.item_pid(gesture.requester)
                        } else {
                            None
                        };
                        gesture.kept &= requester.is_some();
                        crate::grants::Asked { gesture, requester }
                    })
                    .collect();
                g.gestures(asked);
            }
            None => {
                for g in self.gestures.drain(..) {
                    stage.file_refused(g.requester, "Files cannot be opened here".into());
                }
            }
        }
    }
}

pub fn new_placement(
    content: Content,
    offset: [f64; 2],
    natural: [f32; 2],
    title: &str,
) -> Placement {
    let mut p = Placement::new(
        Pid::generate(),
        Pid::NIL,
        content,
        WorldPos {
            cell: [0; 3],
            offset: [offset[0], offset[1], 0.0],
        },
        natural,
    );
    if matches!(&p.content, Content::Native { kind } if kind.as_ref() == crate::life::TIME_CASTLE) {
        p.depth = 0.;
    }
    p.summary.title = Text::from(title);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_places_square_text_and_both_parts_of_fiote_in_the_initiating_views_work_area() {
        use lince_stage::harness::{NullStageConfig, spawn_null};
        use lince_stage::stage::PointerCtl;
        use std::rc::Rc;

        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "Second".into();
        cfg.outputs.push(other);
        let fonts = lince_stage::text::font::ui_font_db().unwrap();
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(cfg, ends, move |s| {
            let first = s.add_workspace();
            let second = s.add_workspace();
            let hidden = s.add_workspace();
            s.add_view(0, first);
            let view = s.add_view(1, second);
            let camera = [2000.0, 1000.0];
            s.set_camera(view, camera, 1.0);
            let button = lince_wire::button::LEFT;
            s.pointer(1, [600., 300.], PointerCtl::Press { button }, 1);
            s.pointer(1, [600., 300.], PointerCtl::Release { button }, 2);
            s.pointer(0, [100., 100.], PointerCtl::Motion, 3);
            s.set_edit_mode(true);
            assert_eq!(s.pointer_output(), 0);
            assert_eq!(s.active_workspace(), Some(second));
            let (offset, _) = s
                .view_work_area(view, lince_workspace::edit::RESERVE)
                .unwrap();
            assert_ne!(offset, [0.0, 0.0]);
            assert_eq!(store_view(s, hidden), None);
            let (mut ext, adder) = Ext::new(None, first, Pid::generate(), None).unwrap();
            ext.spaces_mut()
                .placed(Pid::generate(), second, Default::default());
            let (mut content, _block) = lince_content::harness::headless_content(fonts).unwrap();
            let w = &mut content.w;
            let components = lince_components::Components::install(w);
            let workspace = lince_workspace::Workspace::install(w, Default::default());
            w.set_ext(Rc::new(crate::store::Placing {
                components,
                workspace,
                adder: Some(adder),
                sands: Default::default(),
            }));
            for kind in [crate::sands::SQUARE, crate::sands::TEXT, crate::fiote::KIND] {
                assert!(crate::store::add_item_in(w, kind, Some(second)));
            }
            assert!(crate::store::add_item_in(
                w,
                crate::sands::SQUARE,
                Some(hidden)
            ));
            ext.take_requests(s);
            let shell = s.shell();
            assert!(shell.workspaces[first as usize].z_list.is_empty());
            assert!(shell.workspaces[hidden as usize].z_list.is_empty());
            let rows = &shell.workspaces[second as usize].z_list;
            assert_eq!(rows.len(), 4);
            let drawn = lince_stage::shell::placements::pl_flags::DRAWN_AREA;
            assert_ne!(shell.placements.flags[rows[2] as usize] & drawn, 0);
            assert_eq!(shell.placements.flags[rows[3] as usize] & drawn, 0);
            for &row in rows {
                assert_eq!(
                    shell.placements.resolved[row as usize].pos,
                    [camera[0] - offset[0], camera[1] - offset[1], 0.0]
                );
            }
            assert!(crate::store::add_item_in(w, crate::sands::SQUARE, None));
            assert!(crate::store::add_item_in(
                w,
                crate::sands::TEXT,
                Some(first)
            ));
            ext.take_requests(s);
            assert_eq!(s.shell().workspaces[first as usize].z_list.len(), 1);
            assert_eq!(s.shell().workspaces[second as usize].z_list.len(), 5);
            assert_eq!(s.active_workspace(), Some(second));
        })
        .expect("stage");
        stage.stop().expect("stage stops");
    }

    #[test]
    fn store_items_placed_or_restored_at_low_zoom_show_their_contents() {
        use lince_stage::harness::{NullStageConfig, spawn_null};
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let (ends, _content, _dynamics) = lince_wire::channels().expect("channels");
        let (mut stage, _grants, (view, rows)) =
            spawn_null(NullStageConfig::default(), ends, |s| {
                let ws = s.add_workspace();
                let view = s.add_view(0, ws);
                s.set_camera(view, [0.0, 0.0], 0.16);
                let square = crate::store::native_item(&crate::sands::ENTRIES[0]);
                let (fiote, _) = crate::fiote::placed("Xeno", Vec::new());
                let mut native = square.clone();
                native.placement.pid = Pid::generate();
                native.placement.content = Content::Native { kind: "custom".into() };
                let mut items = place(s, ws, [-600.0, 0.0], &[square]);
                items.extend(place_with(s, ws, [0.0, 0.0], &fiote, false, &HashMap::new()));
                items.extend(place(s, ws, [600.0, 0.0], &[native]));
                let rows: Vec<_> = items.into_iter().map(|item| s.item_row(item.unwrap()).unwrap()).collect();
                (view, rows)
            })
            .expect("stage");
        assert!(stage.wait_until(Duration::from_secs(5), |s| {
            s.frames[0].load(Ordering::Relaxed) > 0
        }));
        let visible = stage.probe(view).unwrap().visible;
        assert_eq!(rows.len(), 4);
        for row in rows {
            assert!(visible.contains(&(row, lince_wire::Lod::Live)));
        }
        stage.stop().expect("stage stops");
    }

    #[test]
    fn fiote_sketch_reveal_overrides_focus_follow_only_on_its_output() {
        use lince_stage::harness::{NullStageConfig, spawn_null};
        use lince_stage::input::route::Target;
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let mut cfg = NullStageConfig::default();
        let mut laptop = cfg.outputs[0].clone();
        laptop.name = "Laptop".into();
        laptop.width = 1152;
        laptop.height = 768;
        cfg.outputs.push(laptop);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (mut stage, _grants, (first, view)) = spawn_null(cfg, ends, |s| {
            let other = s.add_workspace();
            let first = s.add_view(0, other);
            s.set_camera(first, [300., 200.], 1.);
            let ws = s.add_workspace();
            let view = s.add_view(1, ws);
            let castle = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [440., 330., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            let card = s
                .add_item(
                    ws,
                    Pose::flat(-738., 0.),
                    [140., 120., 0.],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.set_focus(Target::Native(castle), true);
            bring_into_view(s, view, castle, &[Some(card)], Reveal::FioteSketch);
            (first, view)
        })
        .unwrap();
        assert!(stage.wait_until(Duration::from_secs(5), |s| {
            s.frames[1].load(Ordering::Relaxed) > 0
        }));
        let shown = stage.probe(view).unwrap();
        let other = stage.probe(first).unwrap();
        stage.stop().unwrap();
        assert_eq!(other.centre, [300., 200.]);
        assert_eq!(other.zoom, 1.);
        assert!((shown.zoom - 1120. / 1318.).abs() < 1e-6);
        assert!((shown.centre[0] + 219.).abs() < 1e-6);
        assert_eq!(shown.centre[1], 0.);
    }

    #[test]
    fn fiote_can_reveal_a_card_and_the_thread_list_together_on_a_laptop() {
        let card = [480., -120., 760., 120.];
        let both = [-440., -330., 760., 330.];
        let room = [1120., 736.];
        let sketch = Reveal::FioteSketch;
        assert_eq!(
            frame_items(sketch, 1., room, card, both),
            (1120. / 1200., both)
        );
        assert_eq!(
            frame_items(sketch, 1., [1248., 528.], card, both),
            (0.8, both)
        );
        assert_eq!(frame_items(sketch, 0.8, room, card, both), (0.8, both));
        assert_eq!(
            frame_items(Reveal::Placement, 1., room, card, both),
            (1., card)
        );
        let far = [-3000., -330., 760., 330.];
        assert_eq!(frame_items(sketch, 1., room, card, far), (1., card));
    }

    #[test]
    fn a_moves_ops_and_its_refusals() {
        use lince_stage::shell::moves::{Moved, MovedPlacement, WorkspaceMove};
        let (a, b, to) = (Pid(10), Pid(11), Pid(2));
        let m = WorkspaceMove {
            command: lince_wire::screen::command::move_to_workspace(1),
            to: 1,
            to_pid: Some(to),
            landing: None,
            placements: vec![
                MovedPlacement {
                    what: Moved::Item(5),
                    pid: Some(a),
                },
                MovedPlacement {
                    what: Moved::Item(6),
                    pid: None,
                },
                MovedPlacement {
                    what: Moved::Item(7),
                    pid: Some(b),
                },
            ],
        };
        assert_eq!(
            move_ops(&m, to),
            [
                SceneOp::Stack {
                    pid: a,
                    workspace: to,
                    at: ZAt::Top
                },
                SceneOp::Stack {
                    pid: b,
                    workspace: to,
                    at: ZAt::Top
                }
            ]
        );
        assert_eq!(
            refusal(&lince_scene::ApplyError::Invalid(
                "a material stays in its workspace"
            )),
            "A material stays in its workspace."
        );
        assert!(
            refusal(&lince_scene::ApplyError::InUse(
                lince_scene::Entity::Placement(a)
            ))
            .contains("saved cards")
        );
    }

    #[test]
    fn program_undo_groups_never_meet_the_stages() {
        let g = first_group();
        assert_ne!(g & (1 << 63), 0, "the top bit marks the Program's groups");
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert!((ms << 16) < (1 << 63));
    }

    #[test]
    fn the_shared_sink_is_one_lane() {
        let kept: Arc<Mutex<Vec<UndoGroup>>> = Arc::default();
        struct Keep(Arc<Mutex<Vec<UndoGroup>>>);
        impl BatchSink for Keep {
            fn push(&mut self, batch: Batch) {
                self.0.lock().unwrap().push(batch.group);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        let mut stage_side = SharedSink::new(Box::new(Keep(kept.clone())));
        let mut ext_side = stage_side.clone();
        ext_side.push(Batch {
            group: 1,
            ops: vec![SceneOp::Setting {
                pid: Pid::NIL,
                key: "a".into(),
                value: None,
            }],
        });
        stage_side.push(Batch {
            group: 2,
            ops: vec![SceneOp::Setting {
                pid: Pid::NIL,
                key: "b".into(),
                value: None,
            }],
        });
        assert_eq!(
            *kept.lock().unwrap(),
            [1, 2],
            "in the order pushed, through one sender"
        );
        assert!(stage_side.pump());
    }

    #[test]
    fn a_group_survives_a_restart() {
        use lince_scene::{NewWorkspace, PlacementValue, Workspace as SavedWorkspace};
        use lince_stage::stage::PointerCtl;
        use lince_stage::stage::proto::StageCtl;
        use lince_wire::{
            CursorShape, HitMap, HitRegion, ItemUpdate, Mods, NodeRef, ShellRequest, Txn, UiEvent,
            button, hit_flags, screen::command,
        };
        use std::time::{Duration, Instant};
        const PATIENCE: Duration = Duration::from_secs(10);
        struct ToTest(mpsc::Sender<Batch>);
        impl BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        let ws = Pid::generate();
        let mut scene = Scene::new();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(ws, "Canvas", 0),
                settings: Vec::new(),
            })))
            .expect("a workspace");
        let mut pids = Vec::new();
        for x in [-150.0, 150.0] {
            let mut p = new_placement(
                Content::Native {
                    kind: "test.card".into(),
                },
                [x, 0.0],
                [200.0, 100.0],
                "card",
            );
            p.workspace = ws;
            pids.push(p.pid);
            scene
                .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement: p,
                    at: ZAt::Top,
                    area: None,
                    settings: Vec::new(),
                })))
                .expect("a card");
        }
        let start = |scene: &Scene| {
            let (stage_ends, content, dynamics) = lince_wire::channels().expect("rings");
            std::mem::forget(dynamics);
            let (tx, batches) = mpsc::channel();
            let items: Vec<NewItem> = pids
                .iter()
                .map(|p| NewItem {
                    placement: scene.placements[p].clone(),
                    area: None,
                    settings: Vec::new(),
                })
                .collect();
            let (stage, _grants, cards) = lince_stage::harness::spawn_null(
                lince_stage::harness::NullStageConfig::default(),
                stage_ends,
                move |s| {
                    let canvas = s.add_workspace();
                    let v = s.add_view(0, canvas);
                    s.set_camera(v, [0.0, 0.0], 1.0);
                    s.set_workspace_pid(canvas, ws);
                    s.set_batch_sink(Box::new(ToTest(tx)));
                    let ids = place(s, canvas, [0.0, 0.0], &items);
                    [ids[0].expect("A placed"), ids[1].expect("B placed")]
                },
            )
            .expect("the null host starts");
            (stage, content, cards, batches)
        };
        let send = |content: &mut lince_wire::ContentEnds, turn: u64, f: &dyn Fn(&mut Txn)| {
            let mut txn = Box::new(Txn {
                turn,
                ..Default::default()
            });
            f(&mut txn);
            content.txn_tx.send(txn);
            content.txn_tx.flush();
        };
        let ready = |stage: &mut lince_stage::harness::StageHandle,
                     content: &mut lince_wire::ContentEnds,
                     cards: [ItemId; 2]| {
            let body = |n: u32| {
                std::sync::Arc::new(HitMap::new(vec![HitRegion::rect(
                    [0.0, 0.0, 200.0, 100.0],
                    NodeRef(n),
                    1,
                    hit_flags::DRAG,
                    CursorShape::Default,
                )]))
            };
            send(content, 1, &|t: &mut Txn| {
                t.items.push(ItemUpdate {
                    item: cards[0],
                    hit: Some(body(10)),
                    ..Default::default()
                });
                t.items.push(ItemUpdate {
                    item: cards[1],
                    hit: Some(body(20)),
                    ..Default::default()
                });
            });
            let deadline = Instant::now() + PATIENCE;
            loop {
                stage.send(StageCtl::Redraw { output: 0 });
                let (tx, rx) = mpsc::channel();
                stage.send(StageCtl::HitProbe {
                    item: cards[1],
                    reply: tx,
                });
                let p = rx.recv_timeout(PATIENCE).expect("probe");
                if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1) {
                    break;
                }
                assert!(Instant::now() < deadline, "the maps reached the screen");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(stage.settle(Duration::from_millis(20), PATIENCE));
        };
        let selection = |content: &mut lince_wire::ContentEnds| -> Vec<ItemId> {
            let deadline = Instant::now() + PATIENCE;
            while Instant::now() < deadline {
                while let Some(e) = content.ui_rx.recv() {
                    if let UiEvent::Selection { mut items, .. } = e {
                        items.sort_unstable();
                        return items;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("no selection heard");
        };
        let pointer =
            |stage: &mut lince_stage::harness::StageHandle, pos: [f64; 2], kind: PointerCtl| {
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos,
                    kind,
                })
            };

        let (mut stage, mut content, cards, batches) = start(&scene);
        let mut both = cards.to_vec();
        both.sort_unstable();
        ready(&mut stage, &mut content, cards);
        stage.send(StageCtl::Modifiers {
            mods: Mods(Mods::CTRL),
        });
        pointer(
            &mut stage,
            [100.0, 150.0],
            PointerCtl::Press {
                button: button::RIGHT,
            },
        );
        pointer(&mut stage, [700.0, 330.0], PointerCtl::Motion);
        pointer(
            &mut stage,
            [700.0, 330.0],
            PointerCtl::Release {
                button: button::RIGHT,
            },
        );
        stage.send(StageCtl::Modifiers { mods: Mods(0) });
        assert_eq!(selection(&mut content), both);
        send(&mut content, 2, &|t: &mut Txn| {
            t.shell.push(ShellRequest::Command {
                command: command::GROUP,
            })
        });
        let batch = batches.recv_timeout(PATIENCE).expect("grouping is saved");
        let g = match batch.ops.as_slice() {
            [
                SceneOp::AddGroup { group, .. },
                SceneOp::SetPlacement {
                    pid: a,
                    value: PlacementValue::Group(Some(ga)),
                },
                SceneOp::SetPlacement {
                    pid: b,
                    value: PlacementValue::Group(Some(gb)),
                },
            ] if *a == pids[0] && *b == pids[1] && *ga == group.pid && *gb == group.pid => {
                group.pid
            }
            ops => panic!("the group and both memberships: {ops:?}"),
        };
        for op in &batch.ops {
            scene.apply(op).expect("the batch applies");
        }
        stage.stop().expect("a clean stop");
        assert_eq!(saved_groups(&scene, ws), [(g, pids.clone())]);

        let (mut stage, mut content, cards, batches) = start(&scene);
        ready(&mut stage, &mut content, cards);
        pointer(
            &mut stage,
            [550.0, 270.0],
            PointerCtl::Press {
                button: button::RIGHT,
            },
        );
        pointer(&mut stage, [575.0, 285.0], PointerCtl::Motion);
        pointer(&mut stage, [600.0, 300.0], PointerCtl::Motion);
        pointer(
            &mut stage,
            [600.0, 300.0],
            PointerCtl::Release {
                button: button::RIGHT,
            },
        );
        let centre = |stage: &mut lince_stage::harness::StageHandle, item: ItemId| {
            let (tx, rx) = mpsc::channel();
            stage.send(StageCtl::ItemBox { item, reply: tx });
            rx.recv_timeout(PATIENCE).expect("a box").expect("placed").0
        };
        let moved = batches.recv_timeout(PATIENCE).expect("the move is saved");
        assert_eq!(
            centre(&mut stage, cards[1]),
            [200.0, 30.0],
            "the dragged card"
        );
        assert_eq!(
            centre(&mut stage, cards[0]),
            [-100.0, 30.0],
            "its group, by the same distance"
        );
        for pid in &pids {
            assert!(moved.ops.iter().any(|op| matches!(op, SceneOp::SetPlacement { pid: p, value: PlacementValue::Pos(_) } if p == pid)), "both saved where they went: {moved:?}");
        }
        stage.send(StageCtl::Modifiers {
            mods: Mods(Mods::CTRL),
        });
        pointer(
            &mut stage,
            [300.0, 270.0],
            PointerCtl::Press {
                button: button::RIGHT,
            },
        );
        pointer(
            &mut stage,
            [300.0, 270.0],
            PointerCtl::Release {
                button: button::RIGHT,
            },
        );
        stage.send(StageCtl::Modifiers { mods: Mods(0) });
        let mut both = cards.to_vec();
        both.sort_unstable();
        assert_eq!(selection(&mut content), both, "the group comes back whole");
        stage.stop().expect("a clean stop");
    }
}
