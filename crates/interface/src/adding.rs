//! Saved placements added while the program runs (P-36): an item of the store's kind
//! (`Op::AddItem`), a custom Castle's items (CC12), a component from the Organ library.
//!
//! What to add is decided on the Content thread or a worker of the Program ([`Request`]) and
//! handed to the Stage thread through the Program's Stage extension ([`Ext`]): a request goes into
//! a channel and one byte onto a socket pair whose other end is among the extension's sources, so
//! the Stage's loop wakes and dispatches it at step 4 (`StageExtension::sources` and `dispatch`,
//! the Stage's own extension API; no change to the Stage). On the Stage thread each new placement
//! becomes an item of the canvas workspace at the centre of the view plus its offset, with its
//! persistent id, so that the Stage saves the user's later changes to it (J-21); pinned, filling,
//! layered and shown by its rule like a restored element. The batch that adds them is one undo
//! group and goes into the journal through the Stage's own sink ([`SharedSink`]: one lane, so it
//! is ahead of any batch the Stage pushes after it). Then Content runs the request's `done` with
//! the new items, through its poster, and declares their builders.
//!
//! At rest nothing here runs: the Stage sleeps on the socket with its other sources.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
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

/// One placement to add.
#[derive(Clone, Debug)]
pub struct NewItem {
    /// The saved placement, with a fresh id. Its `pos` is an offset from where the request puts
    /// its items (x and y from the view's centre, z its elevation); its workspace is the canvas's,
    /// set where it is placed. A placement pinned to the screen keeps its pin.
    pub placement: Placement,
    /// Its Area record, when its content is an Area.
    pub area: Option<Area>,
    pub settings: Vec<(Text, Value)>,
}

/// What the Content thread runs once the Stage has placed a request's items: their item ids, in
/// the request's order (`None` where the Stage could not place one).
pub type Done = Box<dyn FnOnce(&mut World, &[Option<ItemId>]) + Send>;

/// The 3D records a request's items bring with them (a custom Castle's, P-83): the materials their
/// slabs show, added to the workspace the items go to, and the items' own records — a light's, a
/// terrain effect's, a model's — by the placements' ids.
#[derive(Clone, Debug, Default)]
pub struct World3d {
    pub materials: Vec<lince_scene::spatial::MaterialSpec>,
    pub records: Vec<(Pid, lince_scene::spatial::Spatial)>,
}

/// Placements to add as one user action (one undo group).
pub struct Request {
    /// Bottom to top. An item that names another of the request (a member's owner, a reveal's
    /// trigger) comes after it.
    pub items: Vec<NewItem>,
    /// Groups the items name, added first.
    pub groups: Vec<Group>,
    /// The items' 3D records, saved in the same batch.
    pub world: World3d,
    /// The view whose centre the offsets start from.
    pub view: u32,
    /// Content's poster: `done` runs through it.
    pub poster: Poster,
    pub done: Done,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("items", &self.items.len())
            .field("groups", &self.groups.len())
            .field("view", &self.view)
            .finish_non_exhaustive()
    }
}

/// What the Stage thread hands on once it has looked up items' persistent ids.
pub type Pids = Box<dyn FnOnce(Vec<Option<Pid>>) + Send>;

/// What the Content thread runs once the Stage has placed a saved workspace (P-44): what it placed,
/// or `None` when the Stage holds as many workspaces as it can.
pub type SpaceDone = Box<dyn FnOnce(&mut World, Option<crate::spaces::Placed>) + Send>;

/// What the Content thread runs with what each saved workspace the Stage holds shows (Overview,
/// P-46).
pub type HeldDone = Box<dyn FnOnce(&mut World, Vec<crate::overview::Held>) + Send>;

/// What runs on the Content thread once a workspace turned to 3D or flat: whether it changed.
pub type SpatialDone = Box<dyn FnOnce(&mut World, bool) + Send>;

/// How the Stage holds one item's placement: its Stage workspace, whether it is hidden, what
/// moves it, and whether its pose changed within the last second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub workspace: u8,
    pub hidden: bool,
    pub moved_by: &'static str,
    pub moving: bool,
}

/// What the Stage thread hands on once it has looked up how it holds items (`None`: no placement
/// shows that item).
pub type Standings = Box<dyn FnOnce(Vec<Option<Standing>>) + Send>;

type UndoReply = mpsc::Sender<Option<(usize,usize)>>;
struct UndoReview {
    version:u64,
    workspace:Pid,
    expires_at_ms:i64,
    reply:UndoReply,
}

/// What the Stage thread does for the Program.
enum Job {
    /// Where a control is on an output (the driver, `driver::run`): its box there in logical px
    /// (`Stage::control_on_screen`) and whether the Stage hides its item; `None` when no view
    /// shows it on that output.
    Locate {
        output: usize,
        item: ItemId,
        slot: u32,
        rect: [f32; 4],
        reply: mpsc::Sender<Option<([f32; 4], bool)>>,
    },
    /// How the Stage holds these items' placements (the Laboratory's resource table,
    /// `driver::resources`), handed to the closure on the Stage thread (it only sends them on).
    Standing {
        items: Vec<ItemId>,
        then: Standings,
    },
    /// A request, and where its items' offsets start from when not the centre of its view (a
    /// drop's point in the canvas's world).
    Add(Request, Option<[f64; 2]>),
    /// A request whose items' offsets start from the centre of an item (the centre of its view
    /// when no placement shows that item).
    AddNear(Request, ItemId),
    /// The store's gallery (`gallery`): its items placed in a new Stage workspace no canvas
    /// shows, never saved; `done` runs on Content's thread with the workspace and the items.
    Gallery {
        items: Vec<NewItem>,
        poster: Poster,
        done: crate::gallery::Done,
    },
    /// A component opens another placement in its own currently shown workspace.
    AddFrom {
        request: Request,
        owner: ItemId,
        workspace: Pid,
        beside: bool,
    },
    /// The persistent ids of these items' placements (`None`: not saved), handed to the closure on
    /// the Stage thread (it only sends them on).
    Pids {
        items: Vec<ItemId>,
        then: Pids,
    },
    /// The grants minted for a component's file gesture (DS-42), or why there are none.
    Granted {
        requester: ItemId,
        grants: Vec<lince_wire::files::FileGrant>,
    },
    Refused {
        requester: ItemId,
        reason: Box<str>,
    },
    /// What a scene document's command reads of the canvas (`scene_doc::bridge`): the selected
    /// elements with their persistent ids, the element of placement `want`, and the saved rows
    /// of those (and of the Showoff's bracket in workspace `showoff`) on their way from the
    /// journal, which takes them where it keeps the scene: no copy of the scene is made.
    SceneFacts {
        want: Option<Pid>,
        showoff: Option<Pid>,
        then: crate::scene_doc::bridge::Facts,
    },
    /// Scene operations of the Program's that the Stage must show too (a scene document moved
    /// its linked item): replayed onto the Stage, then saved as one batch of the Program's
    /// undo range.
    Carry(Vec<SceneOp>),
    /// Scene operations of one user action of the Program's (the workspace model's, P-41): one
    /// batch of its undo range, through the Stage's own sink lane.
    Save(Vec<SceneOp>),
    /// What the canvas shows (its workspace, the selection), answered once every undo asked for
    /// before it has been applied: a scene read after it sees the undo.
    CanvasView(mpsc::Sender<crate::canvas_host::View>),
    /// A person chose Show on canvas in the Fiote access menu.
    ShowSketch(Pid, ItemId, Vec<Pid>),
    Sketch(u64, Vec<Pid>, mpsc::Sender<([u32; 2], Vec<u8>)>),
    EndSketch(u64),
    /// An undo (`redo`: a redo) asked for by a component (the Topology Castle's buttons), as the
    /// Stage's command asks one; `told` hears when it has been applied and replayed.
    UndoAndTell {
        redo: bool,
        told: Option<mpsc::Sender<()>>,
        review: Option<UndoReview>,
    },
    PhysicalBoards(crate::canvas_host::physical::board::Read),
    /// The flat and volume effects a projector shows a picture of (stage DR-114; gated): the
    /// Stage draws each small and copies it out, effects asked for before and not listed end,
    /// and the pictures read so far are sent back.
    ProjectedEffects(
        Vec<crate::canvas_host::physical::ProjectedEffect>,
        mpsc::Sender<Vec<(ItemId, Arc<lince_stage::stage::spatial::EffectPixels>)>>,
    ),
    CanvasDocument(crate::scene_doc::canvas::Task),
    CanvasCall(Pid, nucleus::component::CallStart),
    CanvasParts(Pid, mpsc::Sender<Vec<nucleus::canvas::authoring::PartInfo>>),
    CanvasEdits(Vec<SceneOp>, Vec<NewItem>),
    CanvasSpaces(Vec<crate::workspace::Saved>, Vec<crate::spaces::Load>),
    /// Key chords bound to Stage commands, or unbound (`Stage::set_binding`): mods as the wire's
    /// bits, the keysym, the command.
    Bind(Vec<(u32, u32, Option<u32>)>),
    /// The exact size the Layout panel asks for an element (`workspace::layout_panel`): its
    /// placement resized from its top-left corner, the size saved as one action.
    Size {
        item: ItemId,
        size: [f32; 2],
    },
    /// Element `follower` takes `leader`'s box, saved outside every undo group
    /// (`Stage::follow_box`: a Command Castle's Area of influence following its resize).
    Follow {
        leader: ItemId,
        follower: ItemId,
    },
    /// Show a saved workspace on the first output's canvas, then focus an item of it (P-44).
    Show {
        workspace: Pid,
        item: Option<ItemId>,
    },
    /// The user's order of the saved workspaces not in the trash.
    Order(Vec<Pid>),
    /// A new saved workspace: its scene operations saved as one batch of the Program's range, then
    /// the workspace placed; `done` runs on Content's thread with what was placed.
    Create {
        load: crate::spaces::Load,
        ops: Vec<SceneOp>,
        poster: Poster,
        done: SpaceDone,
    },
    /// A workspace back from the trash that the Stage does not hold yet (trashed before this run):
    /// placed, then `done` as for `Create`.
    Restore {
        workspace: Pid,
        poster: Poster,
        done: SpaceDone,
    },
    /// Save the camera of a saved workspace the canvas left, if it moved (not an undoable action).
    SaveCamera(Pid),
    WorkspaceDynamics(Pid, lince_wire::WorldSettings),
    /// Scene operations that are no user action (an output's record, P-45): one batch of group 0,
    /// never undone.
    Record(Vec<SceneOp>),
    /// What each saved workspace the Stage holds shows, for Overview (P-46).
    Held {
        poster: Poster,
        done: HeldDone,
    },
    /// Turn a saved workspace to 3D or flat (P-55): saved as one batch of the Program's range, then
    /// `done`, through its poster, with whether it changed.
    Spatial {
        workspace: Pid,
        spatial: bool,
        done: Option<(Poster, SpatialDone)>,
    },
    /// A move to another workspace the user asked for (stage DS-78), checked against the saved
    /// scene off this thread (J-25): carried out and saved, or refused with the reason.
    Moved {
        m: lince_stage::shell::moves::WorkspaceMove,
        verdict: Result<(), String>,
    },
    /// Content's poster, for what this thread tells Content of its own accord: Overview's items
    /// after a move was carried out (stage DS-81).
    Content(Poster),
    /// Effects shown on items or taken away (F5, P-73), on every canvas view; a mesh effect on
    /// the material its item's placement names (P-85).
    Effects(Vec<crate::effects::Change>),
    /// Items' task readings (`None`: none any more), for the lights attached to their placements
    /// (the old light drivers, `effects::LightReadings`).
    LightReadings(Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)>),
    Floating(crate::effects::floating::Update),
    /// Mesh effects' geometry for their items' bodies in 3D views, or `None` for the box again
    /// (`effects::mesh`, stage DR-104; gated).
    Bodies(Vec<(ItemId, Option<Arc<lince_world::effect::mesh::Geometry>>)>),
    /// What the mesh effects show and where the Stage has the materials asked for (the tests').
    #[cfg(test)]
    MeshProbe {
        materials: Vec<(u8, Pid)>,
        reply: mpsc::Sender<MeshProbe>,
    },
    /// The journal's answer to an undo (`redo`: a redo) asked for on the Stage's lane (P-71).
    Undone {
        undone: Option<lince_scene::Undone>,
        redo: bool,
        reply:Option<UndoReply>,
    },
    /// What the desktop settings do on the Stage thread (`desktop_settings`): give the Stage
    /// what it keeps of a saved setting, name the outputs.
    Desktop(crate::desktop_settings::StageJob),
    /// The tray's, a second launch's or the run's own word for the window's decision (`tray`):
    /// show it, quit, the tray came or left, the run's facts.
    Window(crate::tray::Message),
    Capture(crate::media::capture::Job),
    Hand(crate::media::hand::Job),
    CaptureSource(ItemId, Option<u32>),
    /// The theme's canvas (`None`) or a workspace's own changed (P-89): shown at once.
    Canvas(Option<Pid>, crate::background::Canvas),
    /// The theme's accent: the colour of the selection's outlines (`Stage::set_outline_colour`).
    Outline(u32),
    /// Content's flag for the session lock (P-88): kept current with the Compositor's.
    Locked(Arc<std::sync::atomic::AtomicBool>),
    /// The opening rules in the user's order, for the glue (P-90).
    Opening(crate::opening::Catalog),
    /// "Reapply opening rules" for the selected program windows (P-90): what was done comes back
    /// through the poster as lines; `command` names the command for a move the Stage refuses.
    ReapplyOpening {
        command: u32,
        poster: Poster,
    },
    /// What the opening rules decide now for the selected program windows (the opening rules'
    /// list, chunk 5d): answered through the poster; nothing is applied.
    OpeningProbe(Poster),
}

/// The way into the Stage thread's additions, for the Content thread and the Program's workers.
/// Sending never blocks.
#[derive(Clone, Debug)]
pub struct Adder {
    tx: mpsc::Sender<Job>,
    wake: Arc<UnixStream>,
}

impl Adder {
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
        let _ = (&*self.wake).write(&[1]);
        true
    }

    /// Asks the Stage thread where a control's box (`World::region_of`: its item, inner slot and
    /// box) is on `output`, in logical px, and whether its item is hidden: the driver's clicks and
    /// expectations. Waits for the answer; `None` when no view shows it there, or the Stage
    /// stopped.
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

    /// Asks the Stage how it holds `items`' placements; `then` runs on the Stage thread with one
    /// answer per item. False when the Stage has stopped.
    pub fn standing(&self, items: Vec<ItemId>, then: Standings) -> bool {
        self.job(Job::Standing { items, then })
    }

    /// Places the store's gallery on the Stage thread (`gallery::place`), then runs `done` through
    /// `poster`; false when the Stage has stopped.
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

    /// Hands `request` to the Stage thread; false when the Stage has stopped.
    pub fn send(&self, request: Request) -> bool {
        self.job(Job::Add(request, None))
    }

    /// [`Adder::send`], with the items' offsets starting from `at` of the canvas's world (where
    /// something was dropped) instead of the centre of the request's view.
    pub fn send_at(&self, at: Option<[f64; 2]>, request: Request) -> bool {
        self.job(Job::Add(request, at))
    }

    /// [`Adder::send`], with the items' offsets starting from the centre of item `near` (a
    /// component's Castle opening another beside it) instead of the centre of the request's view;
    /// from the view's centre when no placement shows `near`.
    pub fn send_near(&self, near: ItemId, request: Request) -> bool {
        self.job(Job::AddNear(request, near))
    }

    /// Where another program's drag was just dropped on the bare canvas, for the Content side to
    /// place what comes of it there (`sands::outside_drop_at`).
    pub fn drop_point(poster: &Poster, at: [f64; 2]) {
        poster.post(move |w: &mut World| crate::sands::outside_drop_at(w, at));
    }

    /// Looks up the persistent ids of `items` on the Stage thread and hands them to `then` there.
    pub fn pids(&self, items: Vec<ItemId>, then: Pids) -> bool {
        self.job(Job::Pids { items, then })
    }

    /// Answers a file gesture with its grants (`Stage::file_granted` on the Stage thread).
    pub fn granted(&self, requester: ItemId, grants: Vec<lince_wire::files::FileGrant>) -> bool {
        self.job(Job::Granted { requester, grants })
    }

    /// Answers a file gesture with why nothing was granted (`Stage::file_refused`).
    pub fn refused(&self, requester: ItemId, reason: Box<str>) -> bool {
        self.job(Job::Refused { requester, reason })
    }

    /// Hands `then`, on the Stage thread, what a scene document's command reads of the canvas:
    /// the selection, the element of placement `want`, and the saved rows of those (and of the
    /// Showoff's bracket, for `showoff`) on their way from the journal.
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

    /// Carries scene operations out on the Stage and saves them as one batch of the Program's
    /// undo range (a scene document's linked item, moved to where the document says).
    pub fn carry(&self, ops: Vec<SceneOp>) -> bool {
        !ops.is_empty() && self.job(Job::Carry(ops))
    }

    /// Saves scene operations as one batch of the Program's undo range, ordered with the Stage's
    /// own batches.
    pub fn save(&self, ops: Vec<SceneOp>) -> bool {
        !ops.is_empty() && self.job(Job::Save(ops))
    }

    pub(crate) fn canvas_document(&self, task: crate::scene_doc::canvas::Task) -> bool {
        self.job(Job::CanvasDocument(task))
    }

    pub(crate) fn physical_boards(&self, read: crate::canvas_host::physical::board::Read) -> bool {
        self.job(Job::PhysicalBoards(read))
    }

    /// Asks the Stage for the pictures of these effects, for a projector (stage DR-114): the
    /// answer holds the pixels read so far, each with the report of the program that drew it.
    /// `None` when the Stage has stopped.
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

    pub(crate) fn canvas_view(&self) -> Option<mpsc::Receiver<crate::canvas_host::View>> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::CanvasView(reply)).then_some(answer)
    }

    /// Undoes (`redo`: redoes) the newest user action as the Stage's command does; the answer
    /// comes when it has been applied and replayed.
    pub(crate) fn undo_and_tell(&self, redo: bool) -> Option<mpsc::Receiver<()>> {
        let (told, answer) = mpsc::channel();
        self.job(Job::UndoAndTell { redo, told:Some(told), review:None }).then_some(answer)
    }

    /// A reviewed Topology undo is pinned to the active workspace and
    /// checked on the journal lane immediately before applying history.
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
        self.job(Job::CanvasEdits(ops, refresh))
    }

    /// Runs a desktop-settings job on the Stage thread; false when the Stage has stopped.
    pub fn desktop(&self, job: crate::desktop_settings::StageJob) -> bool {
        self.job(Job::Desktop(job))
    }

    /// Tells the window's decision on the Stage thread (`tray::Window`); false when the Stage
    /// has stopped.
    pub fn window(&self, message: crate::tray::Message) -> bool {
        self.job(Job::Window(message))
    }

    /// Binds or unbinds the Stage's key chords (the shortcut editor's saved bindings).
    pub fn bind(&self, chords: Vec<(u32, u32, Option<u32>)>) -> bool {
        !chords.is_empty() && self.job(Job::Bind(chords))
    }

    /// Gives an element the exact size the Layout panel asks; false when the Stage has stopped.
    pub fn resize(&self, item: ItemId, size: [f32; 2]) -> bool {
        self.job(Job::Size { item, size })
    }

    /// Gives element `follower` the box of element `leader` (`Stage::follow_box`); false when the
    /// Stage has stopped.
    pub fn follow(&self, leader: ItemId, follower: ItemId) -> bool {
        self.job(Job::Follow { leader, follower })
    }

    pub fn workspace_dynamics(&self, workspace: Pid, settings: lince_wire::WorldSettings) -> bool {
        self.job(Job::WorkspaceDynamics(workspace, settings))
    }

    /// Shows saved workspace `workspace` on the first output's canvas, then focuses `item` there.
    pub fn show(&self, workspace: Pid, item: Option<ItemId>) -> bool {
        self.job(Job::Show { workspace, item })
    }

    /// Gives the Stage the user's order of the saved workspaces not in the trash.
    pub fn order(&self, order: Vec<Pid>) -> bool {
        self.job(Job::Order(order))
    }

    /// Saves a new workspace's scene operations and places it; `done` runs through `poster`.
    pub fn create(
        &self,
        load: crate::spaces::Load,
        ops: Vec<SceneOp>,
        poster: Poster,
        done: SpaceDone,
    ) -> bool {
        self.job(Job::Create {
            load,
            ops,
            poster,
            done,
        })
    }

    /// Places a workspace back from the trash, if the Stage does not hold it yet.
    pub fn restore(&self, workspace: Pid, poster: Poster, done: SpaceDone) -> bool {
        self.job(Job::Restore {
            workspace,
            poster,
            done,
        })
    }

    /// Saves the camera of a workspace the canvas left, if it moved.
    pub fn save_camera(&self, workspace: Pid) -> bool {
        self.job(Job::SaveCamera(workspace))
    }

    /// Saves scene operations that are no user action (never undone), ordered with the Stage's
    /// batches.
    pub fn record(&self, ops: Vec<SceneOp>) -> bool {
        !ops.is_empty() && self.job(Job::Record(ops))
    }

    /// Hands what each saved workspace the Stage holds shows to `done`, through `poster`.
    pub fn held(&self, poster: Poster, done: HeldDone) -> bool {
        self.job(Job::Held { poster, done })
    }

    /// Turns saved workspace `workspace` to 3D or flat, then `done` through its poster.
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

    /// Gives the Stage thread Content's poster, for what it tells Content of its own accord.
    pub fn content(&self, poster: Poster) -> bool {
        self.job(Job::Content(poster))
    }

    /// Hands the glue the opening rules in the user's order (P-90).
    pub fn opening(&self, catalog: crate::opening::Catalog) -> bool {
        self.job(Job::Opening(catalog))
    }

    /// Applies the opening rules again to the selected program windows (P-90); the lines that
    /// say what was done are said through `poster`.
    pub fn reapply_opening(&self, command: u32, poster: Poster) -> bool {
        self.job(Job::ReapplyOpening { command, poster })
    }

    /// Asks which opening rule matches each selected program window; the desktop settings'
    /// list hears the answer through `poster`.
    pub fn opening_probe(&self, poster: Poster) -> bool {
        self.job(Job::OpeningProbe(poster))
    }

    /// Gives the Stage thread the flag that says whether the session is locked (P-88): it sets
    /// it from the Compositor's session lock after each of the programs' turns.
    pub fn locked(&self, flag: Arc<std::sync::atomic::AtomicBool>) -> bool {
        self.job(Job::Locked(flag))
    }

    /// Shows the theme's canvas background (`workspace` `None`) or a workspace's own (P-89).
    pub fn canvas(&self, workspace: Option<Pid>, canvas: crate::background::Canvas) -> bool {
        self.job(Job::Canvas(workspace, canvas))
    }

    /// Gives the Stage the theme's accent for the selection's outlines and the live rectangle,
    /// as the old interface drew them (premultiplied RGBA8).
    pub fn outline(&self, colour: u32) -> bool {
        self.job(Job::Outline(colour))
    }

    /// Shows effects on items, or takes them away (F5).
    pub(crate) fn floating(&self, changes: crate::effects::floating::Update) -> bool {
        self.job(Job::Floating(changes))
    }

    pub fn effects(&self, changes: Vec<crate::effects::Change>) -> bool {
        !changes.is_empty() && self.job(Job::Effects(changes))
    }

    /// Items' task readings changed: the lights attached to their placements follow them.
    pub fn light_readings(
        &self,
        readings: Vec<(ItemId, Option<lince_scene::spatial::TaskReading>)>,
    ) -> bool {
        !readings.is_empty() && self.job(Job::LightReadings(readings))
    }

    /// Gives items the geometry of their mesh effects for a body in 3D views, or the box again
    /// (`effects::mesh`, stage DR-104).
    pub fn bodies(
        &self,
        bodies: Vec<(ItemId, Option<Arc<lince_world::effect::mesh::Geometry>>)>,
    ) -> bool {
        !bodies.is_empty() && self.job(Job::Bodies(bodies))
    }

    /// Asks the Stage thread what the mesh effects show, and for the World and slot of each
    /// `(Stage workspace, material)` given.
    #[cfg(test)]
    pub fn mesh_probe(&self, materials: Vec<(u8, Pid)>) -> Option<MeshProbe> {
        let (reply, answer) = mpsc::channel();
        self.job(Job::MeshProbe { materials, reply });
        answer.recv_timeout(std::time::Duration::from_secs(60)).ok()
    }
}

/// An effect as the Stage is given it: the program it checks and the report that names the
/// user's text.
type Shown = (Arc<str>, (u64, u64), bool);

fn effect_cadence(frozen: bool) -> lince_stage::stage::spatial::Cadence {
    use lince_stage::stage::spatial::Cadence;
    if frozen {
        Cadence::Frozen
    } else {
        Cadence::EveryFrame
    }
}

/// The mesh effects the Program shows (F5's albedo rule, P-85). A mesh effect goes onto the
/// material its item's placement names (`3d.material`) while the item's workspace shows in 3D
/// and its World has that material; otherwise onto the item, as a surface effect does.
#[derive(Default)]
struct MeshEffects {
    /// Every item with a mesh effect.
    wanted: BTreeMap<ItemId, Shown>,
    /// Those shown as a material, by World and slot: for which item, and which material (its
    /// record's id: the World gives a removed material's slot to the next one).
    on_material: HashMap<(usize, u16), (ItemId, Pid, Shown)>,
    /// Those shown on their item, having no material to go to.
    on_item: HashMap<ItemId, Shown>,
    /// `Spaces::world_rev` when they were last matched to the Worlds.
    seen: u64,
    /// The geometry of the items whose mesh effect has one (`effects::mesh`, stage DR-104).
    bodies: HashMap<ItemId, Arc<lince_world::effect::mesh::Geometry>>,
    /// Those the Stage has as a body: in which Stage workspace's World, for which placement.
    bodies_set: HashMap<ItemId, (u8, Pid, Arc<lince_world::effect::mesh::Geometry>)>,
}

/// What the mesh effects show (the tests').
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub struct MeshProbe {
    /// Effects shown as materials: World, slot, the material and the item, in order.
    pub on_material: Vec<(usize, u16, Pid, ItemId)>,
    /// Mesh effects shown on their items, in order.
    pub on_item: Vec<ItemId>,
    /// Every effect view the Stage holds.
    pub views: usize,
    /// `Stage::world_material` of each `(Stage workspace, material)` asked for.
    pub slots: Vec<Option<(usize, u16)>>,
}

/// The journal's sender as the Stage's sink and the extension's, both on the Stage thread: one
/// lane, so a batch the extension adds goes before every batch the Stage pushes after it. The
/// lock is never contended (one thread).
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

/// The scene operations of a checked move: each saved placement at the top of the destination,
/// bottom to top, so they keep their order there (J-25).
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

/// What the user reads when a move is refused (`Scene::can_move`'s reason as a sentence).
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

/// A fresh undo group of the Program's own range: the top bit set, so it never meets the Stage's
/// (its counter starts from the wall clock's milliseconds shifted by 16 and counts up).
fn first_group() -> UndoGroup {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    (1 << 63) | ((ms & ((1 << 47) - 1)) << 16)
}

/// The Program's Stage extension: the Compositor when it runs, and the additions.
pub struct Ext {
    pub programs: Option<Programs>,
    rx: mpsc::Receiver<Job>,
    /// The socket's reading end, non-blocking.
    wake: UnixStream,
    /// The saved workspaces the Stage holds (P-44): where additions go (the one the canvas shows).
    spaces: crate::spaces::Spaces,
    sink: Option<SharedSink>,
    next_group: UndoGroup,
    /// Where file gestures are minted (DS-42), and the list they are taken into.
    grants: Option<crate::grants::Grants>,
    gestures: Vec<lince_stage::shell::files::FileGesture>,
    /// The data directory's asset folder, for a World installed when a flat workspace turns
    /// spatial (P-55).
    assets: std::path::PathBuf,
    /// Its own queue, for the threads that check a move against the saved scene (P-61).
    me: Adder,
    /// Content's poster, once Content runs.
    content: Option<Poster>,
    /// Workspace moves being checked off this thread, and the undos held behind them (an undo
    /// must follow the action it undoes, shell's DS-84).
    moves_checking: usize,
    undos_held: Vec<bool>,
    /// Undos asked of the journal and not yet answered, and what waits for them all: canvas
    /// views (a scene read that follows an undo sees it) and components told when theirs is in.
    undos_in_flight: usize,
    held_views: Vec<mpsc::Sender<crate::canvas_host::View>>,
    after_undos: Vec<mpsc::Sender<()>>,
    /// F5's mesh effects, each on its material or on its item (P-85).
    mesh: MeshEffects,
    floating: floating::Placed,
    /// The canvas backgrounds: the theme's and each workspace's own (P-89).
    canvas: crate::background::Looks,
    /// The window closed to the tray, shown again, or the run ended by a close (`tray`).
    window: crate::tray::Window,
    /// Whether the session is locked, for Content's commands (P-88), once Content gave its flag.
    locked: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// The glue's count of mapped windows when their saved placements were last looked at (P-91).
    mapped_seen: u64,
}

impl Ext {
    /// A move to another workspace the user asked for (stage DS-78, P-61). With nothing saved to
    /// move (no persistent ids, an unsaved destination) or no journal, the Stage moves it for this
    /// run at once. Otherwise a thread of its own checks every saved placement with
    /// `Scene::can_move` on a copy of the saved scene the journal makes (never on this thread),
    /// and the verdict comes back as a job: refused with the first reason, or saved as one batch
    /// of the Program's undo range and carried out.
    fn workspace_move<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        m: lince_stage::shell::moves::WorkspaceMove,
    ) {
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

    /// An undo (`redo`: a redo) the Stage's command asked for: asked of the journal on the Stage's
    /// own lane (so it follows every batch saved before it), answered on a thread of its own, held
    /// while a workspace move is still being checked.
    fn undo<H: Host>(&mut self, _stage: &mut Stage<H>, redo: bool) {
        if self.moves_checking > 0 {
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
        if self.moves_checking>0 || self.undos_pending() || view.locked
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

    /// Whether an undo is asked for and not yet applied and replayed: held behind a move's
    /// check, or with the journal.
    fn undos_pending(&self) -> bool {
        self.undos_in_flight > 0 || !self.undos_held.is_empty()
    }

    /// What the canvas shows now: its active workspace, the selection and the lock.
    fn canvas_view_now<H: Host>(&self, stage: &mut Stage<H>) -> crate::canvas_host::View {
        let active = stage.canvas_view(0).and_then(|v| {
            self.spaces
                .pid_of(stage.shell().views[v as usize].workspace)
        });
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
            active,
            selected,
            locked,
        }
    }

    /// Every undo in: the views and the components that waited for them are answered.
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

    /// The journal's answer to an undo: replayed onto the Stage, then carried on by Content.
    fn undone<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        undone: Option<lince_scene::Undone>,
        redo: bool,
    ) {
        let done = undone.map(|u| {
            let spaces = &self.spaces;
            let replay = crate::undo::replay(stage, &|ws| spaces.stage_of(ws), &u.applied);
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

    /// Consume requests on an isolated test Stage before any real placements are made.
    #[cfg(test)]
    pub(crate) fn queued_additions(&mut self) -> Vec<Request> {
        self.rx.try_iter().map(|job| match job {
            Job::Add(request, None) => request,
            _ => panic!("expected a centred placement request"),
        }).collect()
    }

    /// The extension and the handle that feeds it. `sink` is the journal's sender the Stage was
    /// also given (`None`: nothing is saved).
    pub fn new(
        programs: Option<Programs>,
        canvas: u8,
        workspace: Pid,
        sink: Option<SharedSink>,
    ) -> std::io::Result<(Ext, Adder)> {
        let (read, write) = UnixStream::pair()?;
        read.set_nonblocking(true)?;
        write.set_nonblocking(true)?;
        let (tx, rx) = mpsc::channel();
        let adder = Adder {
            tx,
            wake: Arc::new(write),
        };
        Ok((
            Ext {
                programs,
                rx,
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
                mapped_seen: 0,
                moves_checking: 0,
                undos_held: Vec::new(),
                undos_in_flight: 0,
                held_views: Vec::new(),
                after_undos: Vec::new(),
            },
            adder,
        ))
    }

    /// A move was carried out: Overview's items and live previews from what each saved workspace
    /// shows now, for Content (stage DS-81: the moved item's button shows in its new card, and
    /// Overview focuses it, OV29). One pass over the placement table; moves are rare, so every
    /// carried-out move refreshes them — while Overview is closed nothing shows them, and opening
    /// it asks again.
    fn moved<H: Host>(&self, stage: &Stage<H>) {
        if let Some(p) = &self.content {
            let held = crate::overview::held(stage, &self.spaces.stages());
            p.post(move |w: &mut World| crate::workspace::refresh_overview(w, held));
        }
    }

    /// The saved workspaces the Stage holds, to register the others placed at start.
    pub fn spaces_mut(&mut self) -> &mut crate::spaces::Spaces {
        &mut self.spaces
    }

    /// Where a World installed for a workspace turned spatial finds its models (P-55).
    pub fn set_assets(&mut self, assets: std::path::PathBuf) {
        self.assets = assets;
    }

    /// The canvas backgrounds the scene held at start (P-89): every workspace the Stage holds
    /// shows its own from the first frame.
    pub fn set_canvas<H: Host>(&mut self, stage: &mut Stage<H>, looks: crate::background::Looks) {
        self.canvas = looks;
        self.paint(stage, None);
    }

    /// Gives the Stage the background of saved workspace `only`, or of every one it holds.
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

    /// The other saved workspaces at start (P-44): each placed as a Stage workspace (at most
    /// [`crate::spaces::MAX_PLACED`] in all), its programs' windows going to its saved Program
    /// placements (P-45); those in the trash, and those past the limit, held until restored; then
    /// the user's order. What was placed, for Content to declare at each one's first showing.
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

    /// Each output's canvas shows its saved workspace (P-45; `saved`: the outputs' records by
    /// name, `None` to leave every canvas as it is): the one it showed last, else the latest of
    /// its earlier ones the Stage holds (not in the trash). Each output's name and the Stage
    /// workspace its canvas shows, by the Stage's output number.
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
                        stage.set_view_workspace(view, ws);
                    }
                }
                let shown = stage.shown_workspace(o);
                (key, shown)
            })
            .collect()
    }

    /// Saves the camera of every saved workspace that moved (at the end of a run).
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

    /// Where the file gestures the Stage records go to be minted.
    pub fn set_grants(&mut self, grants: crate::grants::Grants) {
        self.grants = Some(grants);
    }

    /// Carries out the requests that came since the last time.
    fn take_requests<H: Host>(&mut self, stage: &mut Stage<H>) {
        let mut buf = [0u8; 64];
        while matches!(self.wake.read(&mut buf), Ok(n) if n > 0) {}
        while let Ok(job) = self.rx.try_recv() {
            match job {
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
                Job::Add(request, at) => {
                    self.carry_out(stage, request, at);
                }
                Job::AddNear(request, near) => {
                    let at = stage.item_row(near).map(|row| {
                        let pose = stage.shell().placements.resolved[row as usize];
                        [pose.pos[0], pose.pos[1]]
                    });
                    let view = request.view;
                    let placed = self.carry_out(stage, request, at);
                    bring_into_view(stage, view, near, &placed, Reveal::Placement);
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
                    let shown = stage.shown_workspace(0);
                    let row = stage.item_row(owner).filter(|&row| {
                        !stage.shell().placements.hidden(row)
                            && shown.is_some()
                            && shown == stage.item_workspace(owner)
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
                        self.carry_out(stage, request, at);
                    } else {
                        request.poster.post(move |w| (request.done)(w, &[]));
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
                    let active = stage.canvas_view(0).and_then(|v| {
                        self.spaces
                            .pid_of(stage.shell().views[v as usize].workspace)
                    });
                    if active != Some(task.workspace)
                        || self
                            .locked
                            .as_ref()
                            .is_some_and(|l| l.load(std::sync::atomic::Ordering::Acquire))
                    {
                        let _ = task.reply.send(Err(
                            "Scene request is outside the active local workspace.".into(),
                        ));
                    } else if let Some(poster) = self.content.as_ref() {
                        poster.post(move |w| crate::scene_doc::canvas::dispatch(w, task));
                    }
                }
                Job::PhysicalBoards(read) => {
                    let active = stage.canvas_view(0).and_then(|v| {
                        self.spaces
                            .pid_of(stage.shell().views[v as usize].workspace)
                    });
                    let locked = self
                        .locked
                        .as_ref()
                        .is_some_and(|l| l.load(std::sync::atomic::Ordering::Acquire));
                    if active != Some(read.workspace) || locked {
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
                    let Some(view) = stage.canvas_view(0) else {
                        continue;
                    };
                    let shown = stage.shown_workspace(0);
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
                    let Some(desc) = stage.output_descs().first().cloned() else {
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
                Job::CanvasView(reply) => {
                    // What Content asked before this (an undo command still in its transaction:
                    // the loop applies mail after the programs' requests) is applied first, the
                    // undos the Stage's command queued are asked for, and the view waits for
                    // every undo in flight: the scene read after it sees them.
                    stage.apply_arrived();
                    for r in stage.take_undo_requests() {
                        self.undo(stage, r.redo);
                    }
                    if self.undos_pending() {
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
                Job::CanvasEdits(ops, refresh) => {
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
                Job::Window(message) => self.window.take(stage, message),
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
                    }
                }
                Job::Follow { leader, follower } => {
                    stage.follow_box(leader, follower);
                }
                Job::Show { workspace, item } => {
                    self.spaces.show(stage, workspace, item);
                }
                Job::Order(order) => self.spaces.set_order(stage, &order),
                Job::Create {
                    load,
                    ops,
                    poster,
                    done,
                } => {
                    let placed = (self.spaces.count() < crate::spaces::MAX_PLACED).then(|| {
                        if let Some(sink) = self.sink.as_mut() {
                            let group = self.next_group;
                            self.next_group += 1;
                            sink.push(Batch { group, ops });
                        }
                        let p = crate::spaces::place(stage, &load);
                        self.spaces.placed(load.pid, p.stage, load.cameras);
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

    /// Matches every mesh effect to where it goes now (F5's albedo rule, P-85): the material its
    /// item's placement names, while that workspace shows in 3D and its World has the material;
    /// else the item itself.
    /// - It runs when an effect changes, and in the same extension turn as any change of a
    ///   World's records, of a workspace's World or of its mode (`Spaces::world_rev`), whoever
    ///   made the change (an addition, an undo, a load), so no frame is composed in between.
    /// - What no longer goes where it shows is hidden first: an effect never stays on a slot
    ///   whose material is gone, nor shows on the material that took the slot.
    /// - Two items that name one material: the first by item id has the material, the other
    ///   shows its effect on itself.
    ///
    /// (The notes above are `match_mesh_effects`'s, below; it runs this function first.)
    /// Matches every mesh effect's geometry to the body it is now (stage DR-104): the card of its
    /// item in the World of the item's workspace, while that workspace has one. A body whose
    /// item, workspace, placement or geometry changed gives the box back first. The Stage takes
    /// none without its gate (`mesh-effect`): nothing is then kept as set, and nothing asked
    /// again until something changes.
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

    /// Matches every mesh effect to where it goes now: see the notes above
    /// [`Ext::match_mesh_bodies`], which this runs first.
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

    /// Adds `request`'s items at `at` (else at its view's centre): the item ids in order, `None`
    /// where the Stage made none.
    fn carry_out<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        request: Request,
        at: Option<[f64; 2]>,
    ) -> Vec<Option<ItemId>> {
        let Request {
            mut items,
            groups,
            view,
            poster,
            done,
            world,
        } = request;
        let mut centre = at
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .unwrap_or_else(|| stage.view_camera(view).map_or([0.0, 0.0], |(c, _)| c));
        // Size a newly placed Ailuros editor before both placement and persistence.
        // Its controls wrap vertically. A desktop-sized frame centred on a phone
        // leaves the fields at either edge unreachable even after scrolling.
        if let [item] = items.as_mut_slice()
            && let lince_scene::Content::Native { kind } = &item.placement.content
            && kind.as_ref() == crate::driver::ailuros_project::ENTRY.kind
            && item.placement.pin.is_none()
            // The toolbar appears under the pointer. Keep even the last
            // visible row clear when a user scrolls to a wire or contact.
            && let Some((offset, size)) =
                stage.view_work_area(view, lince_workspace::edit::RESERVE)
        {
            for axis in 0..2 {
                let length = &mut item.placement.natural[axis];
                *length = length.min(size[axis] as f32);
                if at.is_none() {
                    centre[axis] -= offset[axis];
                }
            }
        }
        let canvas = stage
            .shown_workspace(0)
            .or_else(|| self.spaces.first())
            .unwrap_or(0);
        let workspace = self.spaces.pid_of(canvas).unwrap_or(Pid::NIL);
        if self.spaces.has_world(canvas)
            && let Some(ws) = stage.shell().workspaces.get(canvas as usize)
        {
            for item in &mut items {
                if item.placement.pin.is_none() {
                    let mut pos = item.placement.pos.to_units();
                    pos[2] += ws.view3d.working_plane;
                    item.placement.pos = WorldPos::from_units(pos);
                }
            }
        }
        let placed = place_in(stage, canvas, centre, &items, self.spaces.has_world(canvas));
        let by_pid: HashMap<Pid, ItemId> = items
            .iter()
            .zip(&placed)
            .filter_map(|(n, id)| id.map(|i| (n.placement.pid, i)))
            .collect();
        let members: Vec<(Pid, Vec<Pid>)> = groups
            .iter()
            .map(|g| {
                (
                    g.pid,
                    items
                        .iter()
                        .filter(|n| n.placement.group == Some(g.pid))
                        .map(|n| n.placement.pid)
                        .collect(),
                )
            })
            .collect();
        regroup(stage, &members, &by_pid);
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
        let out = placed.clone();
        poster.post(move |w: &mut World| done(w, &placed));
        out
    }
}

/// Resolve live sketch placements again after edits, moves and undo.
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

/// Show on canvas is an explicit request to see the sketch beside the conversation.
/// On smaller screens a pan alone can put Settings and the threads off the left edge.
/// Keep a distant sketch readable instead of shrinking the whole workspace to fit it.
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
    // At most two ordinary Zoom out steps, and only as far as necessary.
    if fit == zoom
        || (reveal == Reveal::FioteSketch
            && fit >= zoom / lince_workspace::toolbar::ZOOM_STEP.powi(2))
    {
        (fit, together)
    } else {
        (zoom, items)
    }
}

/// Pan by the least that shows the items. Ordinary placement leaves the zoom alone.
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
    // Keep 16 logical px free at each edge, independent of the camera's zoom.
    let scale = f64::from(v.px_per_logical);
    if !(scale.is_finite() && scale > 0.0 && zoom.is_finite() && zoom > 0.0) {
        return;
    }
    let room = [
        (f64::from(v.target.x1 - v.target.x0) / scale - 32.).max(0.),
        (f64::from(v.target.y1 - v.target.y0) / scale - 32.).max(0.),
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
    // What was added and is already in view stays where the person sees it: no pan at all.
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
    if (to != centre || next != zoom) && to.iter().all(|c| c.is_finite()) {
        stage.set_camera(view, to, next);
    }
}

/// [`place_in`] on a flat workspace (the tests': an addition asks whether its workspace has a
/// World, P-83).
#[cfg(test)]
pub fn place<H: Host>(
    stage: &mut Stage<H>,
    canvas: u8,
    centre: [f64; 2],
    items: &[NewItem],
) -> Vec<Option<ItemId>> {
    place_in(stage, canvas, centre, items, false)
}

/// Places `items` on the Stage, each an item of canvas workspace `canvas` with its persistent id:
/// at `centre` plus its offset, or pinned to the screen; filling, layered and shown by its rule; a
/// reveal whose trigger is not among them is shown always; a member is bound to its owner among
/// them (its row's card is this item). The item ids in order, `None` where the Stage made none.
/// In a `spatial` workspace each item that is not pinned stands at its 3D pose (its elevation and
/// orientation) with its slab's depth (`half_ext[2] = depth / 2`, P-47).
pub fn place_in<H: Host>(
    stage: &mut Stage<H>,
    canvas: u8,
    centre: [f64; 2],
    items: &[NewItem],
    spatial: bool,
) -> Vec<Option<ItemId>> {
    place_with(stage, canvas, centre, items, spatial, &HashMap::new())
}

/// [`place_in`], with the items placed before it (`placed`: the workspace's default elements, by
/// persistent id): a reveal may name one of them as its trigger (the bell, revealed by the corner
/// mark, P-69).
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

/// The saved groups of `workspace` (`05al` §7, stage DS-50): each group's scene id with the
/// placements that name it, in the scene's order.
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

/// Saved groups come back as groups (DS-50): the rows of each group's placed members form one
/// group with its scene id, so they are selected whole and move together; the Stage saves the
/// user's later Group, Ungroup and Detach itself. A group with fewer than two members placed is
/// left alone (one member is no group). Nothing is saved.
pub fn regroup<H: Host>(
    stage: &mut Stage<H>,
    groups: &[(Pid, Vec<Pid>)],
    placed: &HashMap<Pid, ItemId>,
) {
    for (g, members) in groups {
        let rows: Vec<lince_wire::dynamics::Row> = members
            .iter()
            .filter_map(|p| placed.get(p))
            .filter_map(|&i| stage.item_row(i))
            .collect();
        if rows.len() >= 2 {
            stage.group_rows(&rows, Some(*g));
        }
    }
}

impl<H: Host> StageExtension<H> for Ext {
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
                flag.store(p.locked(), std::sync::atomic::Ordering::Relaxed);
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
                        stage.set_window_pid(new.window, placement.pid);
                        p.window_saved(new.surface, new.workspace, placement.pid);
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
        match self.programs.as_mut() {
            Some(p) => p.surface_events(stage, events),
            None => lince_stage::surfaces::NoExtension.surface_events(stage, events),
        }
    }

    fn program_input(&mut self, stage: &mut Stage<H>, input: &[ProgramInput]) {
        match self.programs.as_mut() {
            Some(p) => p.program_input(stage, input),
            None => lince_stage::surfaces::NoExtension.program_input(stage, input),
        }
    }

    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[CaptureEvent]) {
        match self.programs.as_mut() {
            Some(p) => p.capture_events(stage, events),
            None => lince_stage::surfaces::NoExtension.capture_events(stage, events),
        }
    }

    /// Choices from the interface's picker go to the grants thread to be minted (DS-42): never on
    /// this thread, which does not wait on files. Without one they are refused at once. A grant to
    /// be kept goes with its requester's persistent id (P-39); an unsaved requester keeps it for
    /// this run only.
    fn file_gestures(&mut self, stage: &mut Stage<H>) {
        self.floating.sync(
            stage,
            &self.spaces,
            &self.mesh.bodies,
            self.content.as_ref(),
        );
        if stage.take_close_request() {
            self.window.take(stage, crate::tray::Message::Close);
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

/// A fresh placement of `content` for a request: offset `offset` from where the request puts its
/// items, `natural` units, titled `title`, with no colour of its own until Content draws it.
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
    p.summary.title = Text::from(title);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A checked move's ops keep the placements' order on top of the destination; unsaved ones
    /// add none; refusals read as sentences (P-61).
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

    /// A group survives a restart (stage DS-50): two saved cards grouped by the user's GROUP are
    /// saved in one batch (the group, both memberships); placed again from the saved scene and
    /// regrouped ([`regroup`]), a drag of one card while nothing is selected moves the other by the
    /// same distance, and a Ctrl + right click on one selects both.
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
            let groups = saved_groups(scene, ws);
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
                    let by_pid: HashMap<Pid, ItemId> = items
                        .iter()
                        .zip(&ids)
                        .filter_map(|(n, i)| i.map(|i| (n.placement.pid, i)))
                        .collect();
                    regroup(s, &groups, &by_pid);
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
