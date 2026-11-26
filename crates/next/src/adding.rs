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

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use lince_content::jobs::Poster;
use lince_content::vocab::{CoverRect, ScreenPin, Visible};
use lince_content::world::World;
use lince_scene::{Area, Batch, BatchSink, Content, Group, NewPlacement, Pid, Placement, PlacementFlags, SceneOp, Text, UndoGroup, Value, Visibility, WorldPos, ZAt};
use lince_stage::host::Host;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::{ProgramInput, Stage};
use lince_stage::surfaces::{CaptureEvent, StageExtension, SurfaceEvent};
use lince_wire::ItemId;

use crate::programs::Programs;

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

/// Placements to add as one user action (one undo group).
pub struct Request {
    /// Bottom to top. An item that names another of the request (a member's owner, a reveal's
    /// trigger) comes after it.
    pub items: Vec<NewItem>,
    /// Groups the items name, added first.
    pub groups: Vec<Group>,
    /// The view whose centre the offsets start from.
    pub view: u32,
    /// Content's poster: `done` runs through it.
    pub poster: Poster,
    pub done: Done,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").field("items", &self.items.len()).field("groups", &self.groups.len()).field("view", &self.view).finish_non_exhaustive()
    }
}

/// What the Stage thread hands on once it has looked up items' persistent ids.
pub type Pids = Box<dyn FnOnce(Vec<Option<Pid>>) + Send>;

/// What the Stage thread does for the Program.
enum Job {
    Add(Request),
    /// The persistent ids of these items' placements (`None`: not saved), handed to the closure on
    /// the Stage thread (it only sends them on).
    Pids { items: Vec<ItemId>, then: Pids },
    /// The grants minted for a component's file gesture (DS-42), or why there are none.
    Granted { requester: ItemId, grants: Vec<lince_wire::files::FileGrant> },
    Refused { requester: ItemId, reason: Box<str> },
}

/// The way into the Stage thread's additions, for the Content thread and the Program's workers.
/// Sending never blocks.
#[derive(Clone, Debug)]
pub struct Adder {
    tx: mpsc::Sender<Job>,
    wake: Arc<UnixStream>,
}

impl Adder {
    fn job(&self, job: Job) -> bool {
        if self.tx.send(job).is_err() {
            return false;
        }
        // A full socket means the Stage has a wake-up waiting already.
        let _ = (&*self.wake).write(&[1]);
        true
    }

    /// Hands `request` to the Stage thread; false when the Stage has stopped.
    pub fn send(&self, request: Request) -> bool {
        self.job(Job::Add(request))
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
}

/// A fresh undo group of the Program's own range: the top bit set, so it never meets the Stage's
/// (its counter starts from the wall clock's milliseconds shifted by 16 and counts up).
fn first_group() -> UndoGroup {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    (1 << 63) | ((ms & ((1 << 47) - 1)) << 16)
}

/// The Program's Stage extension: the Compositor when it runs, and the additions.
pub struct Ext {
    pub programs: Option<Programs>,
    rx: mpsc::Receiver<Job>,
    /// The socket's reading end, non-blocking.
    wake: UnixStream,
    /// The Stage workspace of the canvas and its persistent id.
    canvas: u8,
    workspace: Pid,
    sink: Option<SharedSink>,
    next_group: UndoGroup,
    /// Where file gestures are minted (DS-42), and the list they are taken into.
    grants: Option<crate::grants::Grants>,
    gestures: Vec<lince_stage::shell::files::FileGesture>,
}

impl Ext {
    /// The extension and the handle that feeds it. `sink` is the journal's sender the Stage was
    /// also given (`None`: nothing is saved).
    pub fn new(programs: Option<Programs>, canvas: u8, workspace: Pid, sink: Option<SharedSink>) -> std::io::Result<(Ext, Adder)> {
        let (read, write) = UnixStream::pair()?;
        read.set_nonblocking(true)?;
        write.set_nonblocking(true)?;
        let (tx, rx) = mpsc::channel();
        Ok((Ext { programs, rx, wake: read, canvas, workspace, sink, next_group: first_group(), grants: None, gestures: Vec::new() }, Adder { tx, wake: Arc::new(write) }))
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
                Job::Add(request) => self.carry_out(stage, request),
                Job::Pids { items, then } => then(items.iter().map(|&i| stage.item_pid(i)).collect()),
                Job::Granted { requester, grants } => stage.file_granted(requester, grants),
                Job::Refused { requester, reason } => stage.file_refused(requester, reason),
            }
        }
    }

    fn carry_out<H: Host>(&mut self, stage: &mut Stage<H>, request: Request) {
        let Request { items, groups, view, poster, done } = request;
        let centre = stage.view_camera(view).map_or([0.0, 0.0], |(c, _)| c);
        let placed = place(stage, self.canvas, centre, &items);
        let mut ops: Vec<SceneOp> = groups.into_iter().map(|g| SceneOp::AddGroup { group: Box::new(g), settings: Vec::new() }).collect();
        for (n, item) in items.into_iter().zip(&placed) {
            if item.is_none() {
                eprintln!("lince-next: the Stage could not place “{}”", n.placement.summary.title);
                continue;
            }
            let NewItem { mut placement, area, settings } = n;
            placement.workspace = self.workspace;
            if placement.pin.is_none() {
                let off = placement.pos.to_units();
                placement.pos = WorldPos::from_units([centre[0] + off[0], centre[1] + off[1], off[2]]);
            }
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement { placement, at: ZAt::Top, area, settings })));
        }
        if let Some(sink) = self.sink.as_mut()
            && ops.iter().any(|op| matches!(op, SceneOp::AddPlacement(_)))
        {
            let group = self.next_group;
            self.next_group += 1;
            sink.push(Batch { group, ops });
        }
        poster.post(move |w: &mut World| done(w, &placed));
    }
}

/// Places `items` on the Stage, each an item of canvas workspace `canvas` with its persistent id:
/// at `centre` plus its offset, or pinned to the screen; filling, layered and shown by its rule; a
/// reveal whose trigger is not among them is shown always; a member is bound to its owner among
/// them (its row's card is this item). The item ids in order, `None` where the Stage made none.
pub fn place<H: Host>(stage: &mut Stage<H>, canvas: u8, centre: [f64; 2], items: &[NewItem]) -> Vec<Option<ItemId>> {
    let ids: Vec<Option<ItemId>> = items
        .iter()
        .map(|n| {
            let p = &n.placement;
            let off = p.pos.to_units();
            let at = if p.pin.is_some() { [0.0, 0.0] } else { [centre[0] + off[0], centre[1] + off[1]] };
            let half = [p.natural[0] / 2.0, p.natural[1] / 2.0, 0.0];
            let item = stage.add_item(canvas, Pose::flat(at[0], at[1]), half, crate::window::literal_colour(p.summary.colour), Authority::Authored)?;
            stage.set_item_pid(item, p.pid);
            Some(item)
        })
        .collect();
    let by_pid: HashMap<Pid, ItemId> = items.iter().zip(&ids).filter_map(|(n, id)| id.map(|i| (n.placement.pid, i))).collect();
    for (n, id) in items.iter().zip(&ids) {
        let Some(item) = *id else { continue };
        let p = &n.placement;
        if let Some(pin) = p.pin {
            stage.set_item_pin(item, Some(ScreenPin { anchor: pin.anchor, offset: pin.offset, scale: pin.scale }));
        }
        if p.flags.has(PlacementFlags::FULLSCREEN) {
            stage.set_item_fill(item, Some(CoverRect::Output));
        } else if p.flags.has(PlacementFlags::MAXIMISED) {
            stage.set_item_fill(item, Some(CoverRect::Usable));
        }
        if p.layer != 0 {
            stage.set_layer(item, p.layer);
        }
        match p.visibility {
            Visibility::Always => {}
            Visibility::EditMode => stage.set_visible(item, Visible::EditMode),
            Visibility::OnDemand => stage.set_visible(item, Visible::Shown(false)),
            Visibility::Reveal { trigger, hide_ms } => match by_pid.get(&trigger) {
                Some(&t) => stage.set_reveal(item, t, hide_ms),
                None => stage.set_visible(item, Visible::Always),
            },
        }
        if let Content::Member { owner, key, .. } = &p.content
            && let Some(&o) = by_pid.get(owner)
        {
            stage.bind_member(o, *key, item);
        }
    }
    ids
}

impl<H: Host> StageExtension<H> for Ext {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        let mut fds = self.programs.as_ref().map(|p| <Programs as StageExtension<H>>::sources(p)).unwrap_or_default();
        fds.push(self.wake.as_fd());
        fds
    }

    fn dispatch(&mut self, stage: &mut Stage<H>, now: lince_stage::time::Ns) {
        self.take_requests(stage);
        if let Some(p) = self.programs.as_mut() {
            p.dispatch(stage, now);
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
    /// this thread, which does not wait on files. Without one they are refused at once.
    fn file_gestures(&mut self, stage: &mut Stage<H>) {
        stage.take_file_gestures(&mut self.gestures);
        if self.gestures.is_empty() {
            return;
        }
        match &self.grants {
            Some(g) => g.gestures(std::mem::take(&mut self.gestures)),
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
pub fn new_placement(content: Content, offset: [f64; 2], natural: [f32; 2], title: &str) -> Placement {
    let mut p = Placement::new(Pid::generate(), Pid::NIL, content, WorldPos { cell: [0; 3], offset: [offset[0], offset[1], 0.0] }, natural);
    p.summary.title = Text::from(title);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_undo_groups_never_meet_the_stages() {
        let g = first_group();
        assert_ne!(g & (1 << 63), 0, "the top bit marks the Program's groups");
        // The Stage's counter starts at the wall clock's milliseconds shifted by 16 and counts
        // up by one per action: below the top bit for many lifetimes.
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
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
        ext_side.push(Batch { group: 1, ops: vec![SceneOp::Setting { pid: Pid::NIL, key: "a".into(), value: None }] });
        stage_side.push(Batch { group: 2, ops: vec![SceneOp::Setting { pid: Pid::NIL, key: "b".into(), value: None }] });
        assert_eq!(*kept.lock().unwrap(), [1, 2], "in the order pushed, through one sender");
        assert!(stage_side.pump());
    }
}
