//! Other programs' windows (`04c` C7, `02d` Part 9): the Compositor inside the Stage's loop.
//!
//! A pass-through on the Stage thread (the Compositor workstream's glue map): the Compositor's
//! fd is in the Stage's `epoll` set; its events become the Stage's surface calls (imports on a
//! buffer's first attach, commits with the buffer's read fence, whole-window trees); the Stage's
//! surface events (releases, frame callbacks, presentation feedback) go back to it. Where a window
//! goes follows the saved scene: a Program placement of the shown workspace with the window's app
//! id, else the next free place in view (P-19).

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use lince_compositor as comp;
use lince_compositor::{
    BufferContent, BufferId, BufferUpdate, CommitSerial, Compositor, Event, OutputId,
    SurfaceCommit, SurfaceId,
};
use lince_stage::host::Host;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::{
    AxisSource, PointerConstraint, ProgramCursor, ProgramEv, ProgramInput, Stage,
};
use lince_stage::surfaces::{self, Attach, StageExtension, SurfaceEvent, TreeSurface};

mod automation;
mod guests;
mod lock;
mod opening;
pub mod profile;
pub use automation::{AutomationLink, park_page, parse_grants, spawn_helper};

/// The Program's engine file grants, filled once the backend is open: only the glue turns a
/// grant's source into a `file://` URI, on a drop the user makes onto a program (stage DS-43).
pub type FileGrantsSlot = Arc<std::sync::OnceLock<engine::file_grants::FileGrants>>;

/// The program windows the Stage shows and their titles, for the workspace components' model
/// (`Model::windows`, stage DS-48): the glue sets the list on the Stage thread when a window maps,
/// unmaps or changes its title; Content's side hears it through what it connected (its poster).
/// Nothing runs while no window changes.
#[derive(Clone, Default)]
pub struct WindowList(Arc<std::sync::Mutex<WindowListInner>>);

/// Who hears the window list: called with each new list.
pub type WindowListener = Box<dyn Fn(Vec<(lince_wire::WindowId, Arc<str>)>) + Send>;

/// Who hears which program windows are not responding: called with each new set, as sorted
/// Stage window ids.
pub type NotRespondingListener = Box<dyn Fn(Vec<lince_wire::WindowId>) + Send>;

/// Who hears which program windows are shared with a call's guests and how many guests may
/// operate each (stage 026): called with each new set, sorted by Stage window id.
pub type SharedListener = Box<dyn Fn(Vec<(lince_wire::WindowId, u8)>) + Send>;

#[derive(Default)]
struct WindowListInner {
    list: Vec<(lince_wire::WindowId, Arc<str>)>,
    to: Option<WindowListener>,
    not_responding: Vec<lince_wire::WindowId>,
    to_not_responding: Option<NotRespondingListener>,
    shared: Vec<(lince_wire::WindowId, u8)>,
    to_shared: Option<SharedListener>,
}

impl std::fmt::Debug for WindowList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowList").finish_non_exhaustive()
    }
}

impl WindowList {
    /// The glue's list: told to the listener when it differs from the last one.
    pub fn set(&self, list: Vec<(lince_wire::WindowId, Arc<str>)>) {
        let Ok(mut g) = self.0.lock() else { return };
        if g.list == list {
            return;
        }
        g.list = list;
        if let Some(to) = &g.to {
            to(g.list.clone());
        }
    }

    /// `to` hears the list now and at every change.
    pub fn connect(&self, to: WindowListener) {
        let Ok(mut g) = self.0.lock() else { return };
        to(g.list.clone());
        g.to = Some(to);
    }

    /// The windows whose program has not answered a ping for [`NOT_RESPONDING_AFTER`]: told to
    /// the listener when the set differs from the last one.
    fn set_not_responding(&self, list: Vec<lince_wire::WindowId>) {
        let Ok(mut g) = self.0.lock() else { return };
        if g.not_responding == list {
            return;
        }
        g.not_responding = list;
        if let Some(to) = &g.to_not_responding {
            to(g.not_responding.clone());
        }
    }

    /// The windows shared with a call's guests: told to the listener when the set differs from
    /// the last one.
    fn set_shared(&self, list: Vec<(lince_wire::WindowId, u8)>) {
        let Ok(mut g) = self.0.lock() else { return };
        if g.shared == list {
            return;
        }
        g.shared = list;
        if let Some(to) = &g.to_shared {
            to(g.shared.clone());
        }
    }

    /// `to` hears which windows are shared with a call's guests, now and at every change (a
    /// grant given, revoked, withdrawn or expired). The Program shows each as an ordinary
    /// element on its window.
    pub fn connect_shared(&self, to: SharedListener) {
        let Ok(mut g) = self.0.lock() else { return };
        to(g.shared.clone());
        g.to_shared = Some(to);
    }

    /// `to` hears which windows' programs are not responding, now and at every change (rare: a
    /// hang or a recovery), as sorted Stage window ids. The Program shows them as an ordinary
    /// element (the Compositor's W-09); `ProgramEv::Close` on such a window ends its program.
    pub fn connect_not_responding(&self, to: NotRespondingListener) {
        let Ok(mut g) = self.0.lock() else { return };
        to(g.not_responding.clone());
        g.to_not_responding = Some(to);
    }
}

/// A saved Program placement: app id, centre, size, persistent id.
pub type SavedPlace = (
    String,
    [f64; 2],
    [f32; 2],
    lince_scene::Pid,
    lince_scene::PlacementFlags,
);

/// How far each further window opened at the same view centre moves down and to the right, units
/// (P-45).
const CASCADE_STEP: f64 = 32.0;
/// Windows cascaded from one view centre; the next one starts from the centre again.
const CASCADE_MAX: u32 = 8;

/// Where new windows go (P-19, P-45): a saved Program placement of the shown workspace with the
/// window's app id (once), else the centre of the shown view — while the view stays there, each
/// further window a step down and to the right of the one before.
#[derive(Debug, Clone)]
pub struct Places {
    /// Each Stage workspace's saved Program placements not taken yet.
    saved: HashMap<u8, Vec<SavedPlace>>,
    /// The size a window without a saved placement is configured to, logical px.
    size: [f32; 2],
    /// The view centre the last windows went to, its Stage workspace, and the last one's step.
    cascade: Option<(u8, [f64; 2], u32)>,
}

impl Places {
    /// No saved placements yet; a window without one is configured to `size`.
    pub fn new(size: [f32; 2]) -> Places {
        Places {
            saved: HashMap::new(),
            size,
            cascade: None,
        }
    }

    /// The saved Program placements of Stage workspace `ws` (when it is placed).
    pub fn set_saved(&mut self, ws: u8, saved: Vec<SavedPlace>) {
        if saved.is_empty() {
            self.saved.remove(&ws);
        } else {
            self.saved.insert(ws, saved);
        }
    }

    /// The saved placement of a new window of `app_id` in Stage workspace `ws`: taken once.
    pub fn take_saved(&mut self, ws: u8, app_id: Option<&str>) -> Option<SavedPlace> {
        let app_id = app_id?;
        let list = self.saved.get_mut(&ws)?;
        let i = list.iter().position(|(id, ..)| id == app_id)?;
        Some(list.remove(i))
    }

    /// A saved placement taken and not used (its window closed first, or mapped elsewhere).
    pub fn give_back(&mut self, ws: u8, place: SavedPlace) {
        self.saved.entry(ws).or_default().push(place);
    }

    /// The size a window without a saved placement is configured to.
    pub fn size(&self) -> [f32; 2] {
        self.size
    }

    /// The centre of a new window without a saved placement, in Stage workspace `ws` whose view
    /// is centred at `centre`: there, or a step on from the last window put there while the view
    /// stayed within a step of it.
    pub fn at_view(&mut self, ws: u8, centre: [f64; 2]) -> [f64; 2] {
        let (base, n) = match self.cascade {
            Some((w, c, n))
                if w == ws
                    && (c[0] - centre[0]).abs() < CASCADE_STEP
                    && (c[1] - centre[1]).abs() < CASCADE_STEP
                    && n + 1 < CASCADE_MAX =>
            {
                (c, n + 1)
            }
            _ => (centre, 0),
        };
        self.cascade = Some((ws, base, n));
        let d = f64::from(n) * CASCADE_STEP;
        [base[0] + d, base[1] + d]
    }
}

/// The saved Program placements of workspace `ws`.
pub fn saved_places(scene: &lince_scene::Scene, ws: lince_scene::Pid) -> Vec<SavedPlace> {
    scene
        .placements
        .values()
        .filter(|p| p.workspace == ws)
        .filter_map(|p| match &p.content {
            lince_scene::Content::Program { app_id, .. } => {
                let c = p.pos.to_units();
                Some((app_id.to_string(), [c[0], c[1]], p.natural, p.pid, p.flags))
            }
            _ => None,
        })
        .collect()
}

/// One surface's counts, for the record: which surfaces a program commits on, and how often.
#[cfg(feature = "measure")]
#[derive(Debug, Default, Clone, Copy)]
pub struct SurfaceCount {
    pub role: Option<comp::Role>,
    pub commits: u64,
    /// Frame callbacks done.
    pub frames: u64,
    /// New buffers attached.
    pub buffers: u64,
}

/// What the glue did, for the record of a run.
#[derive(Debug, Default, Clone)]
pub struct ProgramStats {
    /// Per surface id (cumulative over the run).
    #[cfg(feature = "measure")]
    pub surfaces: HashMap<u64, SurfaceCount>,
    pub clients: u64,
    pub toplevels: u64,
    pub mapped: u64,
    pub commits: u64,
    pub imports_dmabuf: u64,
    pub imports_shm: u64,
    pub import_failures: u64,
    pub releases: u64,
    pub frames_done: u64,
    pub presented: u64,
    pub discarded: u64,
    pub dispatch_errors: u64,
    /// Input events delivered to programs.
    pub input: u64,
    /// Xwayland: the display it was given, and whether its window manager runs.
    pub x_display: Option<u32>,
    pub x_ready: bool,
    pub x_exited: u64,
    /// Drags programs started, drops on the canvas read, and their bytes.
    pub drags: u64,
    pub drops: u64,
    pub drop_bytes: u64,
    pub drops_truncated: u64,
    /// Capture: sessions started and refused, frames asked, done and failed.
    pub capture_sessions: u64,
    pub captures_refused: u64,
    pub capture_frames: u64,
    pub captures_done: u64,
    pub captures_failed: u64,
    /// Requests to enter or leave fullscreen.
    pub fullscreen_requests: u64,
    /// A program's own move, resize, maximise and minimise requests carried to the Stage, and
    /// dialogs told to it with their parents.
    pub window_requests: u64,
    pub dialogs: u64,
    /// Commands helpers invoked through desktop automation (run or refused).
    pub automation: u64,
    /// When things happened, for the run record's per-second timeline.
    #[cfg(feature = "measure")]
    pub events: GlueEvents,
}

/// The most events of each kind [`GlueEvents`] keeps (minutes of a 60 Hz program).
#[cfg(feature = "measure")]
const EVENTS_CAP: usize = 100_000;

/// When the glue saw each commit (its surface, and the new buffer it attached, if any), each
/// buffer's release (its surface, when it was attached), and each frame callback answered
/// (monotonic ns): what the run record's timeline and per-frame trace read to tell whether a
/// program lost frames because lince-interface released its buffers late or answered its callbacks out
/// of phase.
#[cfg(feature = "measure")]
#[derive(Debug, Default, Clone)]
pub struct GlueEvents {
    /// (time, surface, new buffer).
    pub commits: Vec<(u64, u64, Option<u64>)>,
    /// (surface, buffer, attached, released).
    pub releases: Vec<(u64, u64, u64, u64)>,
    /// (time, surface).
    pub dones: Vec<(u64, u64)>,
    /// Buffers attached and not released yet: buffer → (surface, when).
    pub attached: HashMap<u64, (u64, u64)>,
}

#[cfg(feature = "measure")]
impl GlueEvents {
    fn commit(&mut self, now: u64, surface: u64, buffer: Option<u64>) {
        if self.commits.len() < EVENTS_CAP {
            self.commits.push((now, surface, buffer));
        }
        if let Some(b) = buffer
            && self.attached.len() < EVENTS_CAP
        {
            self.attached.insert(b, (surface, now));
        }
    }

    fn release(&mut self, buffer: u64, now: u64) {
        if let Some((surface, at)) = self.attached.remove(&buffer)
            && self.releases.len() < EVENTS_CAP
        {
            self.releases.push((surface, buffer, at, now));
        }
    }

    fn done(&mut self, now: u64, surface: u64) {
        if self.dones.len() < EVENTS_CAP {
            self.dones.push((now, surface));
        }
    }

    /// The surface with the most commits: a video player's video surface.
    pub fn busiest(&self) -> Option<u64> {
        let mut n: HashMap<u64, usize> = HashMap::new();
        for c in &self.commits {
            *n.entry(c.1).or_default() += 1;
        }
        n.into_iter()
            .max_by_key(|&(s, k)| (k, std::cmp::Reverse(s)))
            .map(|(s, _)| s)
    }
}

#[cfg(feature = "measure")]
impl ProgramStats {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "clients": self.clients, "toplevels": self.toplevels, "mapped": self.mapped, "commits": self.commits,
            "imports_dmabuf": self.imports_dmabuf, "imports_shm": self.imports_shm, "import_failures": self.import_failures,
            "releases": self.releases, "frames_done": self.frames_done, "presented": self.presented, "discarded": self.discarded,
            "dispatch_errors": self.dispatch_errors, "input": self.input,
            "x_display": self.x_display, "x_ready": self.x_ready, "x_exited": self.x_exited,
            "drags": self.drags, "drops": self.drops, "drop_bytes": self.drop_bytes, "drops_truncated": self.drops_truncated,
            "capture_sessions": self.capture_sessions, "captures_refused": self.captures_refused, "capture_frames": self.capture_frames,
            "captures_done": self.captures_done, "captures_failed": self.captures_failed,
            "fullscreen_requests": self.fullscreen_requests, "window_requests": self.window_requests, "dialogs": self.dialogs, "automation": self.automation,
            "surfaces": self.surfaces_json(),
        })
    }

    /// The surfaces programs committed on: how many, the totals by role, and the twelve busiest.
    fn surfaces_json(&self) -> serde_json::Value {
        let role = |c: &SurfaceCount| {
            c.role
                .map_or_else(|| "none".to_string(), |r| format!("{r:?}"))
        };
        let mut by_role: std::collections::BTreeMap<String, [u64; 4]> =
            std::collections::BTreeMap::new();
        for c in self.surfaces.values() {
            let e = by_role.entry(role(c)).or_default();
            e[0] += 1;
            e[1] += c.commits;
            e[2] += c.frames;
            e[3] += c.buffers;
        }
        let mut busiest: Vec<(&u64, &SurfaceCount)> = self.surfaces.iter().collect();
        busiest.sort_unstable_by_key(|(id, c)| (std::cmp::Reverse(c.commits), **id));
        serde_json::json!({
            "count": self.surfaces.len(),
            "by_role": by_role.iter().map(|(r, v)| (r.clone(), serde_json::json!({ "surfaces": v[0], "commits": v[1], "frames": v[2], "buffers": v[3] }))).collect::<serde_json::Map<_, _>>(),
            "busiest": busiest.iter().take(12).map(|(id, c)| serde_json::json!({ "id": id, "role": role(c), "commits": c.commits, "frames": c.frames, "buffers": c.buffers })).collect::<Vec<_>>(),
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Fullscreen {
    output: usize,
    size: [i32; 2],
}

impl Fullscreen {
    fn on<H: Host>(stage: &Stage<H>, output: usize) -> Option<Self> {
        let descs = stage.output_descs();
        let o = descs.get(output)?;
        let scale = o.scale.max(1e-3);
        Some(Self {
            output,
            size: [o.width, o.height].map(|px| (px as f32 / scale).round() as i32),
        })
    }
}

#[derive(Debug)]
struct Window {
    /// The Stage's window, while mapped.
    stage: Option<u32>,
    /// The size it is configured to while not fullscreen.
    size: [f32; 2],
    /// The saved placement it took at its first configure, with that placement's Stage workspace,
    /// until it first maps.
    saved: Option<(u8, SavedPlace)>,
    /// Where it went when it first mapped (later maps keep it), and the saved placement's id when
    /// it went to one.
    centre: Option<[f64; 2]>,
    /// With its whole flags (stage DS-86).
    pid: Option<(lince_scene::Pid, lince_scene::PlacementFlags)>,
    /// The visible frame inside the root surface (without client-side shadows).
    geometry: Option<comp::Rect>,
    /// Every visible surface, as the Compositor last reported.
    entries: Vec<comp::WindowSurface>,
    /// The requested output and its size in logical px while the program is fullscreen.
    fullscreen: Option<Fullscreen>,
    /// The surface whose pointer constraint (lock or confinement) the Stage holds for this
    /// window.
    constrained: Option<SurfaceId>,
    /// What the Stage last asked the program to be told of its window besides the size (stage
    /// DS-91): a tile, maximised, fullscreen, an edge being dragged.
    states: lince_stage::shell::sizing::WindowStates,
    /// The window has the keyboard: its program draws it active.
    activated: bool,
    /// The newest configure sent to the program and the newest its commits acknowledged.
    configured: Option<comp::ConfigureSerial>,
    acked: Option<comp::ConfigureSerial>,
    /// The Stage's ask the program has not answered: its serial, and the configure whose
    /// acknowledging commit answers it (none for an X11 window: its next commit does).
    asked: Option<(u32, Option<comp::ConfigureSerial>)>,
    /// The window it belongs to (`xdg_toplevel.set_parent`, X11's `WM_TRANSIENT_FOR`): a dialog's
    /// parent. The Stage keeps the dialog over it, above it and with it (stage DS-96).
    parent: Option<SurfaceId>,
    /// Its app id, as its program set it (desktop automation's window list).
    app_id: Option<String>,
    /// Where its popups may go, as last told to the Compositor (`Stage::window_popup_area`).
    popup_area: Option<comp::Rect>,
}

/// The layer of a fullscreen window: above the canvas and the pinned controls, below the edit
/// panel, menus, dialogs and the tutorial (`05m` §10).
const FULLSCREEN_LAYER: u8 = lince_wire::screen::layer::CORNER + 1;

/// A program window that gets input is pinged at most this often (the Compositor's W-09).
const PING_EVERY_NS: u64 = 1_000_000_000;
/// A program that has not answered a ping for this long is not responding (as Mutter judges).
const NOT_RESPONDING_AFTER: Duration = Duration::from_secs(5);

/// The Compositor as the Stage's extension.
pub struct Programs {
    comp: Compositor,
    pub(crate) sharing_changed: bool,
    events: Vec<Event>,
    /// The Compositor's id of each Stage output, by the Stage's output number.
    outputs: Vec<OutputId>,
    /// What programs were last told of each of those outputs (`wl_output`, `xdg_output`): told
    /// again when the Stage's output changes (`SurfaceEvent::OutputChanged`).
    told: Vec<comp::OutputDesc>,
    workspace: u8,
    places: Places,
    windows: HashMap<SurfaceId, Window>,
    /// The root surface of each window the Stage shows, by the Stage's window id: routed input
    /// finds its window without looking at the others.
    by_stage: HashMap<u32, SurfaceId>,
    /// Buffers whose import failed: their later attaches are released at once.
    refused: HashSet<u64>,
    /// Drops on the canvas read by workers; a worker wakes the Stage's loop through `wake`.
    drops: (mpsc::Sender<DropRead>, mpsc::Receiver<DropRead>),
    wake: (UnixStream, UnixStream),
    /// Serial of the Stage's keymap last given to the Compositor (0: none yet).
    keymap_serial: u64,
    /// Toplevels that asked for fullscreen before their first configure (a game does it first
    /// thing): they are configured fullscreen from the start.
    fullscreen_first: HashMap<SurfaceId, usize>,
    /// Toplevels that asked to be maximised before they were shown (a program that starts
    /// maximised asks first thing): maximised when they map.
    maximised_first: HashSet<SurfaceId>,
    /// Native content being dragged into programs (DS-43): what it offers, until the program it
    /// was dropped on has it.
    canvas_offer: Option<Arc<[lince_wire::DragData]>>,
    file_grants: FileGrantsSlot,
    /// The element a program's drag was released over (off every window), until its drop is read.
    drop_on: Option<lince_wire::ItemId>,
    /// Where the last drag released off every window, in the world of the canvas: what the drop
    /// becomes is placed there ([`Programs::take_drop_at`]).
    drop_at: Option<[f64; 2]>,
    /// Files dropped onto elements, for the Program's grants (read only; [`Programs::take_dropped`]).
    dropped: Vec<lince_stage::shell::files::FileGesture>,
    /// What else was dropped on the bare canvas, with its type, for Content
    /// ([`Programs::take_canvas_drops`]).
    canvas_drops: Vec<(String, Vec<u8>)>,
    /// A drag the canvas can take started (`true`) or ended since the last call
    /// ([`Programs::take_drag_over`]): the drop chooser says "Release to choose a Sand" meanwhile.
    drag_over: Option<bool>,
    /// Programs' selections read by workers for native pastes (stage DS-90): the Stage's ticket
    /// and what was read; a worker wakes the Stage's loop through `wake`.
    pastes: (mpsc::Sender<SelectionRead>, mpsc::Receiver<SelectionRead>),
    /// Windows whose programs answered the Stage's asks in this dispatch, with the asks' serials
    /// (stage DS-91).
    answered: Vec<(u32, u32)>,
    /// Each toplevel's title, as its program set it.
    titles: HashMap<SurfaceId, Arc<str>>,
    /// The windows shown and their titles, for the workspace components.
    window_list: WindowList,
    /// When each window was last pinged, by its input's time: input pings its window at most
    /// once every [`PING_EVERY_NS`].
    pinged: HashMap<SurfaceId, u64>,
    /// Programs that stopped answering pings: Wayland programs by client, X11 windows each.
    unresponsive: HashSet<comp::ClientId>,
    unresponsive_x11: HashSet<SurfaceId>,
    /// Desktop automation for external helpers (`automation`): the snapshot helpers read and the
    /// owner's link.
    automation: automation::AutomationState,
    /// The opening rules and what they decided for windows not mapped yet (`opening`, P-90).
    opening: opening::Opening,
    /// The session lock: the locker's surfaces and whether it waits to be told "locked" (`lock`).
    lock: lock::Lock,
    /// Where each window's saved placement lives, for its return (`profile`, P-91).
    profile: profile::Homes,
    pub stats: ProgramStats,
}

/// A program's selection as a worker read it for a native paste: the Stage's ticket and the data,
/// or `None` when the read failed, passed its limit or ran out of time.
type SelectionRead = (u64, Option<Arc<[u8]>>);

/// What a window's program is told: its size — the output's while it is fullscreen at its own
/// request, else the one last asked of it — and its states: active while it has the keyboard, and
/// what the Stage asked (a tile on every edge, maximised, fullscreen, an edge being dragged; stage
/// DS-91). `bounds`: the largest useful size.
fn toplevel_configure(w: &Window, bounds: Option<[i32; 2]>) -> comp::ToplevelConfigure {
    let size = w
        .fullscreen
        .map(|f| f.size)
        .unwrap_or([w.size[0].round() as i32, w.size[1].round() as i32]);
    let t = w.states.tiled;
    let states = comp::ToplevelStates {
        activated: w.activated,
        fullscreen: w.fullscreen.is_some() || w.states.fullscreen,
        maximized: w.states.maximised,
        resizing: w.states.resizing,
        tiled: comp::Edges {
            top: t,
            bottom: t,
            left: t,
            right: t,
        },
        ..Default::default()
    };
    comp::ToplevelConfigure {
        size: Some(size),
        states,
        bounds,
        ..Default::default()
    }
}

/// The Compositor's name for the clipboard or the primary selection.
fn selection_kind(primary: bool) -> comp::SelectionKind {
    if primary {
        comp::SelectionKind::Primary
    } else {
        comp::SelectionKind::Clipboard
    }
}

/// The data of a drop on the canvas, as a worker read it.
#[derive(Debug)]
struct DropRead {
    mime: String,
    bytes: Vec<u8>,
    /// The data went past the limit of its kind; what is here is the beginning.
    truncated: bool,
    /// The element it was dropped onto, if any.
    on: Option<lince_wire::ItemId>,
}

/// The most files one drop grants.
const MAX_DROPPED: usize = 256;

/// The local files a dropped URI list names (RFC 2483: a URI a line, `#` comments): `file://` URIs
/// of this machine (no host, or `localhost`), percent-decoded; anything else is left out, and so is
/// the last, partial line of a list cut at its limit.
fn dropped_paths(list: &[u8], truncated: bool) -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut lines: Vec<&[u8]> = list.split(|&b| b == b'\n').collect();
    if truncated {
        lines.pop();
    }
    let decode = |s: &[u8]| -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(s.len());
        let mut i = 0;
        while i < s.len() {
            if s[i] == b'%' {
                out.push(
                    u8::from_str_radix(std::str::from_utf8(s.get(i + 1..i + 3)?).ok()?, 16).ok()?,
                );
                i += 3;
            } else {
                out.push(s[i]);
                i += 1;
            }
        }
        Some(out)
    };
    lines
        .into_iter()
        .filter_map(|line| {
            let line = line.trim_ascii();
            if line.len() < 7 || !line[..7].eq_ignore_ascii_case(b"file://") {
                return None;
            }
            let rest = &line[7..];
            let slash = rest.iter().position(|&b| b == b'/')?;
            if !(slash == 0 || rest[..slash].eq_ignore_ascii_case(b"localhost")) {
                return None;
            }
            let path = decode(&rest[slash..]).filter(|p| !p.contains(&0))?;
            Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
        })
        .take(MAX_DROPPED)
        .collect()
}

/// What a drop from another program becomes, best first (05d §11: files and URIs, images,
/// models, documents, text), with the limit of each kind. The type is the one the program offered.
fn drop_choice(offered: &[String]) -> Option<(String, usize)> {
    const KINDS: [(&str, usize); 14] = [
        ("text/uri-list", 64 << 10),
        ("image/png", 64 << 20),
        ("image/jpeg", 64 << 20),
        ("image/gif", 64 << 20),
        ("image/webp", 64 << 20),
        ("model/gltf-binary", 128 << 20),
        ("model/gltf+json", 128 << 20),
        ("application/pdf", 256 << 20),
        ("application/epub+zip", 256 << 20),
        ("text/plain;charset=utf-8", 16 << 10),
        ("text/plain", 16 << 10),
        ("UTF8_STRING", 16 << 10),
        ("STRING", 16 << 10),
        ("TEXT", 16 << 10),
    ];
    KINDS.iter().find_map(|(kind, limit)| {
        offered
            .iter()
            .find(|t| t.eq_ignore_ascii_case(kind))
            .map(|t| (t.clone(), *limit))
    })
}

impl std::fmt::Debug for Programs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Programs")
            .field("windows", &self.windows.len())
            .finish_non_exhaustive()
    }
}

/// A point the Stage reports for a window (`ProgramEv` `local`: measured from the origin of the
/// tree's offsets, the placement box's top-left) in the root surface's own coordinates: minus the
/// root surface's offset in the tree, which is minus the frame's offset inside the root surface.
fn root_point(local: [f32; 2], geometry: Option<comp::Rect>) -> [f64; 2] {
    let frame = geometry
        .filter(|g| !g.is_empty())
        .map_or([0, 0], |g| [g.x, g.y]);
    [
        f64::from(local[0]) + f64::from(frame[0]),
        f64::from(local[1]) + f64::from(frame[1]),
    ]
}

/// A window's size and its surfaces in the window's own space (the frame's origin at 0, 0).
fn window_tree(
    entries: &[comp::WindowSurface],
    geometry: Option<comp::Rect>,
) -> ([f32; 2], Vec<TreeSurface>) {
    let root = entries.first().map_or([0, 0], |e| e.size);
    let frame = geometry
        .filter(|g| !g.is_empty())
        .unwrap_or(comp::Rect::new(0, 0, root[0], root[1]));
    let tree = entries
        .iter()
        .map(|e| TreeSurface {
            surface: e.surface.0,
            offset: [
                (e.offset[0] - frame.x) as f32,
                (e.offset[1] - frame.y) as f32,
            ],
            size: [e.size[0] as f32, e.size[1] as f32],
        })
        .collect();
    ([frame.w.max(1) as f32, frame.h.max(1) as f32], tree)
}

/// A confinement's region in the window's space (the frame's origin at 0, 0), where the Stage
/// clamps the cursor. The region is in its surface's own coordinates; the surface sits at
/// `offset` from the root surface's origin and measures `size`. No region is the whole surface;
/// parts outside the surface are cut away (the pointer never goes there).
fn confine_region(
    region: Option<&comp::Region>,
    offset: [i32; 2],
    size: [i32; 2],
    geometry: Option<comp::Rect>,
) -> Vec<[f32; 4]> {
    let frame = geometry
        .filter(|g| !g.is_empty())
        .map_or([0, 0], |g| [g.x, g.y]);
    let whole = comp::Rect::new(0, 0, size[0], size[1]);
    let in_window = |r: comp::Rect| {
        [
            (r.x + offset[0] - frame[0]) as f32,
            (r.y + offset[1] - frame[1]) as f32,
            r.w as f32,
            r.h as f32,
        ]
    };
    let rects: Vec<[f32; 4]> = match region {
        Some(r) => r
            .rects()
            .into_iter()
            .filter_map(|q| q.intersection(&whole))
            .map(in_window)
            .collect(),
        None => Vec::new(),
    };
    if rects.is_empty() {
        vec![in_window(whole)]
    } else {
        rects
    }
}

/// Whether a program may be offered this kind of native content: bytes always; a file grant as
/// its `file://` URI (a URI list or plain text) once the grants are known.
fn canvas_offerable(d: &lince_wire::DragData, grants: bool) -> bool {
    match d.data {
        lince_wire::DragBytes::Bytes(_) => true,
        lince_wire::DragBytes::Grant(_) => {
            grants
                && (d.mime.eq_ignore_ascii_case("text/uri-list")
                    || d.mime.starts_with("text/plain"))
        }
    }
}

/// What a program receives for `mime` of native content's offer (DS-43): the bytes, or for a file
/// grant its `file://` URI, resolved inside the grant — a URI list for `text/uri-list`.
fn canvas_bytes(
    offer: &[lince_wire::DragData],
    mime: &str,
    grants: Option<&engine::file_grants::FileGrants>,
) -> Option<Vec<u8>> {
    let d = offer.iter().find(|d| &*d.mime == mime)?;
    match &d.data {
        lince_wire::DragBytes::Bytes(b) => Some(b.to_vec()),
        lince_wire::DragBytes::Grant(source) => {
            let uri = grant_uri(grants?, source)?;
            Some(
                if mime.eq_ignore_ascii_case("text/uri-list") {
                    format!("{uri}\r\n")
                } else {
                    uri
                }
                .into_bytes(),
            )
        }
    }
}

/// A grant's source (`file:<token>[/<path>]`) as a `file://` URI: the granted file, or a path
/// inside the granted folder made only of named components and still inside it once resolved.
fn grant_uri(grants: &engine::file_grants::FileGrants, source: &str) -> Option<String> {
    use engine::file_grants::{GrantToken, Scope};
    let rest = source.strip_prefix("file:")?;
    let (token, inner) = rest.split_once('/').unwrap_or((rest, ""));
    let grant = grants.grant(GrantToken::parse(token)?)?;
    let path = if inner.is_empty() {
        grant.path
    } else {
        let rel = std::path::Path::new(inner);
        if !matches!(grant.scope, Scope::Folder)
            || !rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return None;
        }
        let p = grant.path.join(rel).canonicalize().ok()?;
        if !p.starts_with(&grant.path) {
            return None;
        }
        p
    };
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    Some(uri)
}

/// A program's drop action as the Stage's: the canvas offers copy and move only, so an `ask`
/// is taken as the copy the user would choose by default.
fn drop_action(a: comp::DropAction) -> lince_wire::DropAction {
    match a {
        comp::DropAction::Move => lince_wire::DropAction::Move,
        comp::DropAction::Copy | comp::DropAction::Ask => lince_wire::DropAction::Copy,
    }
}

/// The Compositor's buffer transform as the Stage's (both numbered as `wl_output.transform`).
fn buffer_transform(t: comp::Transform) -> surfaces::BufferTransform {
    match t {
        comp::Transform::Normal => surfaces::BufferTransform::Normal,
        comp::Transform::Rotate90 => surfaces::BufferTransform::R90,
        comp::Transform::Rotate180 => surfaces::BufferTransform::R180,
        comp::Transform::Rotate270 => surfaces::BufferTransform::R270,
        comp::Transform::Flipped => surfaces::BufferTransform::Flipped,
        comp::Transform::Flipped90 => surfaces::BufferTransform::Flipped90,
        comp::Transform::Flipped180 => surfaces::BufferTransform::Flipped180,
        comp::Transform::Flipped270 => surfaces::BufferTransform::Flipped270,
    }
}

/// A single-pixel buffer (`wp_single_pixel_buffer_v1`, premultiplied 32-bit channels) as a 1 × 1
/// shared-memory buffer of the Stage.
fn single_pixel(px: [u32; 4]) -> surfaces::ShmDesc {
    let [r, g, b, a] = px.map(|v| (v >> 24) as u8);
    surfaces::ShmDesc {
        width: 1,
        height: 1,
        stride: 4,
        fourcc: surfaces::drm_format::ARGB8888,
        bytes_per_pixel: 4,
        copy: Arc::new(
            move |_: [i32; 4], dst: &mut [u8], _: usize| match dst.get_mut(..4) {
                Some(px) => {
                    px.copy_from_slice(&[b, g, r, a]);
                    true
                }
                None => false,
            },
        ),
    }
}

/// What programs are told of the Stage's outputs: each at its size in device pixels, its scale
/// and its refresh, side by side from the left in the Stage's order (each as wide as its logical
/// width).
fn output_descs(outputs: &[lince_stage::host::OutputDesc]) -> Vec<comp::OutputDesc> {
    let mut x = 0;
    outputs
        .iter()
        .map(|o| {
            let desc = comp::OutputDesc {
                name: o.name.clone(),
                description: format!("Lince Stage output {}", o.name),
                make: "Lince".into(),
                model: "Stage".into(),
                physical_size_mm: [
                    (o.width as f32 * 25.4 / 96.0).round() as i32,
                    (o.height as f32 * 25.4 / 96.0).round() as i32,
                ],
                mode: [o.width as i32, o.height as i32],
                refresh_mhz: (1e12 / o.period_ns.max(1) as f64).round() as i32,
                scale: f64::from(o.scale),
                transform: comp::Transform::Normal,
                position: [x, 0],
            };
            x += (o.width as f32 / o.scale.max(0.5)) as i32;
            desc
        })
        .collect()
}

impl Programs {
    /// The Compositor, listening on the first free `wayland-N`, offering the Stage's verified
    /// dmabuf formats and its outputs; with `xwayland`, an X server for X11 programs (from
    /// `PATH`). Called on the Stage thread.
    pub fn new<H: Host>(
        stage: &Stage<H>,
        workspace: u8,
        places: Places,
        xwayland: bool,
    ) -> Result<Programs, String> {
        let formats = stage.dmabuf_formats();
        let config = comp::Config {
            socket: comp::SocketConfig::Auto,
            dmabuf: (!formats.formats.is_empty())
                .then(|| comp::DmabufConfig::new(formats.main_device, formats.formats.clone())),
            explicit_sync: true,
            content_timing: true,
            default_scale: stage
                .output_descs()
                .first()
                .map_or(1.0, |o| f64::from(o.scale)),
            capture_formats: Some(stage.capture_dmabuf_formats().formats),
            ..comp::Config::default()
        };
        let mut c =
            Compositor::new(config).map_err(|e| format!("the compositor did not start: {e:?}"))?;
        let told = output_descs(&stage.output_descs());
        let outputs: Vec<OutputId> = told.iter().map(|d| c.add_output(d.clone())).collect();
        if let Some(first) = outputs.first() {
            c.set_active_output(*first);
        }
        let mut stats = ProgramStats::default();
        if xwayland {
            stats.x_display = crate::launch::at_base(|| c.start_xwayland(None)).ok();
        }
        let wake = UnixStream::pair().map_err(|e| format!("the drop wake-up: {e}"))?;
        wake.0
            .set_nonblocking(true)
            .map_err(|e| format!("the drop wake-up: {e}"))?;
        c.set_ping_timeout(Some(NOT_RESPONDING_AFTER));
        if let Ok(waker) = wake.1.try_clone()
            && waker.set_nonblocking(true).is_ok()
        {
            crate::media::guests::set_waker(waker);
        }
        let automation = automation::AutomationState::new(
            wake.1
                .try_clone()
                .map_err(|e| format!("the automation wake-up: {e}"))?,
        );
        Ok(Programs {
            comp: c,
            sharing_changed: true,
            events: Vec::new(),
            outputs,
            told,
            workspace,
            places,
            windows: HashMap::new(),
            by_stage: HashMap::new(),
            refused: HashSet::new(),
            drops: mpsc::channel(),
            wake,
            keymap_serial: 0,
            fullscreen_first: HashMap::new(),
            maximised_first: HashSet::new(),
            canvas_offer: None,
            file_grants: FileGrantsSlot::default(),
            drop_on: None,
            drop_at: None,
            dropped: Vec::new(),
            canvas_drops: Vec::new(),
            drag_over: None,
            pastes: mpsc::channel(),
            answered: Vec::new(),
            titles: HashMap::new(),
            window_list: WindowList::default(),
            pinged: HashMap::new(),
            unresponsive: HashSet::new(),
            unresponsive_x11: HashSet::new(),
            automation,
            opening: opening::Opening::default(),
            lock: lock::Lock::default(),
            profile: profile::Homes::default(),
            stats,
        })
    }

    /// The saved Program placements of a Stage workspace placed after the start (back from the
    /// trash).
    pub fn set_saved_places(&mut self, ws: u8, saved: Vec<SavedPlace>) {
        self.places.set_saved(ws, saved);
    }

    /// The X display programs use (`DISPLAY=:N`), when Xwayland was started.
    pub fn x_display(&self) -> Option<u32> {
        self.stats.x_display
    }

    /// The windows the Stage shows and their titles, for the workspace components' model.
    pub fn window_list(&self) -> WindowList {
        self.window_list.clone()
    }

    /// Tells the window list: every window the Stage shows, by its id, with its title (or its
    /// number when its program gave none).
    fn publish_windows(&self) {
        let mut list: Vec<(lince_wire::WindowId, Arc<str>)> = self
            .windows
            .iter()
            .filter_map(|(surface, w)| {
                w.stage.map(|id| {
                    (
                        id,
                        self.titles
                            .get(surface)
                            .cloned()
                            .unwrap_or_else(|| Arc::from(format!("Window {id}"))),
                    )
                })
            })
            .collect();
        list.sort_unstable_by_key(|(id, _)| *id);
        self.window_list.set(list);
        self.publish_not_responding();
    }

    /// Pings the window `root` got input in (the Compositor's W-09), at most once every
    /// [`PING_EVERY_NS`] of input time: a program that stopped answering is noticed while
    /// someone uses it, and nothing runs while no one does.
    fn ping_on_input(&mut self, root: SurfaceId, time: u64) {
        if self
            .pinged
            .get(&root)
            .is_some_and(|t| time.saturating_sub(*t) < PING_EVERY_NS)
        {
            return;
        }
        self.pinged.insert(root, time);
        self.comp.ping(root);
    }

    /// Whether the program of window `root` is not responding.
    fn not_responding(&self, root: SurfaceId) -> bool {
        self.unresponsive_x11.contains(&root)
            || self
                .comp
                .surface_client(root)
                .is_some_and(|c| self.unresponsive.contains(&c))
    }

    /// Tells the window list which shown windows' programs are not responding (nothing to look
    /// at while every program answers).
    fn publish_not_responding(&self) {
        let mut list: Vec<lince_wire::WindowId> = Vec::new();
        if !self.unresponsive.is_empty() || !self.unresponsive_x11.is_empty() {
            list.extend(
                self.windows
                    .iter()
                    .filter(|(root, _)| self.not_responding(**root))
                    .filter_map(|(_, w)| w.stage),
            );
            list.sort_unstable();
        }
        self.window_list.set_not_responding(list);
    }

    /// How long a pinged program has before it is not responding (tests shorten it).
    #[cfg(test)]
    fn set_not_responding_after(&mut self, after: Duration) {
        self.comp.set_ping_timeout(Some(after));
    }

    /// The files dropped onto elements since the last call, as gestures for the Program's grants
    /// (reading only, `FileOrigin::Dropped`).
    pub fn take_dropped(&mut self) -> Vec<lince_stage::shell::files::FileGesture> {
        std::mem::take(&mut self.dropped)
    }

    /// What was dropped on the bare canvas since the last call that is not a local file (a text,
    /// an address, a picture as data), with its type: Content makes of it what it can (`files`).
    pub fn take_canvas_drops(&mut self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.canvas_drops)
    }

    /// Whether a drag the canvas can take started (`Some(true)`) or ended since the last call.
    pub fn take_drag_over(&mut self) -> Option<bool> {
        self.drag_over.take()
    }

    /// Where the last drag released off every window, in the world of the canvas, once.
    pub fn take_drop_at(&mut self) -> Option<[f64; 2]> {
        self.drop_at.take()
    }

    /// Where the Program puts its engine's file grants once the backend is open: a dropped
    /// file's grant becomes a `file://` URI only on a drop onto a program.
    pub fn file_grants(&self) -> FileGrantsSlot {
        Arc::clone(&self.file_grants)
    }

    /// The socket programs connect to (the value for `WAYLAND_DISPLAY`).
    pub fn socket(&self) -> Option<String> {
        self.comp.socket_name()
    }

    /// Whether the session is locked, or a locker has asked to lock it (the Compositor's session
    /// lock): the Program's rule for the commands that may not run then (P-88).
    pub(crate) fn sharing(&self) -> Vec<crate::media::capture::Session> {
        self.comp
            .capture_sessions()
            .into_iter()
            .map(|(session, source, client)| {
                let label = match source {
                    comp::CaptureSource::Output(o) => format!("Output {}", o.0),
                    comp::CaptureSource::Window(s) => format!("Window {}", s.0),
                };
                crate::media::capture::Session {
                    id: session.0,
                    client: client.0,
                    label: label.into(),
                }
            })
            .collect()
    }
    pub(crate) fn stop_capture(&mut self, session: &crate::media::capture::Session) -> bool {
        if !self.sharing().contains(session) {
            return false;
        }
        self.comp.stop_capture(comp::CaptureSessionId(session.id));
        true
    }
    pub(crate) fn capture_surface(&self, window: u32) -> Option<u64> {
        self.by_stage.get(&window).map(|surface| surface.0)
    }
    pub(crate) fn allow_capture(&mut self, surface: u64, allowed: bool) {
        let surface = SurfaceId(surface);
        if let Some((_, flags)) = self
            .windows
            .get_mut(&surface)
            .and_then(|window| window.pid.as_mut())
        {
            *flags = flags.with(lince_scene::PlacementFlags::CAPTURE_OK, allowed);
        }
        self.comp.set_capture_allowed(surface, allowed);
    }

    pub fn locked(&self) -> bool {
        self.comp.is_locked()
    }

    fn import<H: Host>(&mut self, stage: &mut Stage<H>, b: &comp::Buffer) -> bool {
        let id = b.id.0;
        if !b.first {
            return !self.refused.contains(&id);
        }
        let ok = match &b.content {
            BufferContent::Dmabuf(d) => {
                let planes: Option<Vec<surfaces::DmabufPlane>> = d
                    .planes
                    .iter()
                    .map(|p| {
                        Some(surfaces::DmabufPlane {
                            fd: p.fd.try_clone().ok()?,
                            offset: p.offset,
                            stride: p.stride,
                        })
                    })
                    .collect();
                let desc = planes.map(|planes| surfaces::DmabufDesc {
                    fourcc: d.fourcc,
                    width: d.width,
                    height: d.height,
                    modifier: d.modifier,
                    y_inverted: d.y_inverted,
                    planes,
                });
                let ok = desc.is_some_and(|desc| stage.import_dmabuf(id, &desc).is_ok());
                self.stats.imports_dmabuf += u64::from(ok);
                ok
            }
            BufferContent::Shm(s) => {
                let d = s.clone();
                let desc = surfaces::ShmDesc {
                    width: s.width,
                    height: s.height,
                    stride: s.stride,
                    fourcc: s.fourcc,
                    bytes_per_pixel: s.bytes_per_pixel,
                    copy: Arc::new(move |r: [i32; 4], dst: &mut [u8], stride: usize| {
                        d.copy(r, dst, stride)
                    }),
                };
                let ok = stage.import_shm(id, desc).is_ok();
                self.stats.imports_shm += u64::from(ok);
                ok
            }
            BufferContent::SinglePixel(px) => stage.import_shm(id, single_pixel(*px)).is_ok(),
        };
        if !ok {
            self.stats.import_failures += 1;
            self.refused.insert(id);
        }
        ok
    }

    fn commit<H: Host>(&mut self, stage: &mut Stage<H>, sc: SurfaceCommit) {
        self.stats.commits += 1;
        #[cfg(feature = "measure")]
        {
            let count = self.stats.surfaces.entry(sc.surface.0).or_default();
            count.commits += 1;
            if sc.role.is_some() {
                count.role = sc.role;
            }
            if matches!(sc.buffer, BufferUpdate::New(_)) {
                count.buffers += 1;
            }
            self.stats.events.commit(
                lince_wire::now_ns(),
                sc.surface.0,
                if let BufferUpdate::New(b) = &sc.buffer {
                    Some(b.id.0)
                } else {
                    None
                },
            );
        }
        let mut ready = None;
        let attach = match &sc.buffer {
            BufferUpdate::Unchanged => Attach::Unchanged,
            BufferUpdate::Removed => Attach::Detach,
            BufferUpdate::New(b) => {
                if self.import(stage, b) {
                    if let BufferContent::Dmabuf(d) = &b.content
                        && sc.sync.is_none()
                    {
                        ready = d.export_read_fence().ok();
                    }
                    Attach::Buffer(b.id.0)
                } else {
                    self.comp.release_buffer(b.id);
                    Attach::Unchanged
                }
            }
        };
        if let Some(w) = self.windows.get_mut(&sc.surface)
            && sc.window_geometry.is_some()
            && sc.window_geometry != w.geometry
        {
            w.geometry = sc.window_geometry;
            if let Some(id) = w.stage {
                let (size, tree) = window_tree(&w.entries, w.geometry);
                stage.set_window_tree(id, size, &tree);
            }
        }
        let sync = sc.sync.as_ref().map(|s| surfaces::ExplicitSync {
            acquire: surfaces::SyncPoint {
                timeline: s.acquire.timeline.clone(),
                point: s.acquire.point,
            },
            release: surfaces::SyncPoint {
                timeline: s.release.timeline.clone(),
                point: s.release.point,
            },
        });
        if sc.opaque_changed {
            let rects: Vec<[i32; 4]> = sc.opaque.as_ref().map_or_else(Vec::new, |r| {
                r.rects().iter().map(|q| [q.x, q.y, q.w, q.h]).collect()
            });
            stage.set_opaque_region(sc.surface.0, &rects);
        }
        let release_unused = sc
            .release_unused
            .iter()
            .map(|p| surfaces::SyncPoint {
                timeline: p.timeline.clone(),
                point: p.point,
            })
            .collect();
        let commit = surfaces::Commit {
            serial: sc.serial.0,
            attach,
            damage: sc.buffer_damage_rects(),
            ready,
            wants_frame: sc.wants_frame,
            wants_feedback: sc.wants_feedback,
            source: sc.buffer_source().map(|s| s.map(|v| v as f32)),
            transform: buffer_transform(sc.buffer_transform),
            target_time: sc
                .target_time
                .map(|t| u64::try_from(t.as_nanos()).unwrap_or(u64::MAX)),
            fifo_barrier: sc.fifo_barrier,
            fifo_wait: sc.fifo_wait,
            presentation_hint: match sc.presentation_hint {
                comp::PresentationHint::Async => surfaces::PresentationHint::Async,
                comp::PresentationHint::Vsync => surfaces::PresentationHint::Vsync,
            },
            content_type: match sc.content_type {
                comp::ContentType::Photo => surfaces::ContentType::Photo,
                comp::ContentType::Video => surfaces::ContentType::Video,
                comp::ContentType::Game => surfaces::ContentType::Game,
                comp::ContentType::None => surfaces::ContentType::None,
            },
            cursor_hotspot: sc
                .cursor_hotspot
                .map(|h| [h[0] * sc.buffer_scale, h[1] * sc.buffer_scale]),
        };
        stage.commit_explicit(sc.surface.0, commit, sync, release_unused);
        if let Some(w) = self.windows.get_mut(&sc.surface) {
            w.acked = w.acked.max(sc.acked_configure);
            if let Some((serial, of)) = w.asked
                && of.is_none_or(|c| w.acked.is_some_and(|a| a >= c))
                && let Some(id) = w.stage
            {
                w.asked = None;
                self.answered.push((id, serial));
            }
        }
    }

    /// The Stage asks window `root`'s program for `size` with `states` (`ProgramEv::Configure`,
    /// stage DS-91): one configure — through the X11 window manager for an Xwayland window — and
    /// the Stage's ask is answered by the commit that acknowledges it; at once when the program
    /// already has all of it.
    fn ask_window<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        root: SurfaceId,
        window: u32,
        serial: u32,
        size: [f32; 2],
        states: lince_stage::shell::sizing::WindowStates,
    ) {
        let Some(w) = self.windows.get_mut(&root) else {
            if self.lock.is_surface(root) {
                stage.window_configured(window, serial);
            }
            return;
        };
        let preferred = w
            .fullscreen
            .map_or_else(|| stage.pointer_output(), |f| f.output);
        let output = stage
            .window_row(window)
            .and_then(|row| stage.output_for_row(row, Some(preferred)))
            .unwrap_or(preferred);
        let bounds = self
            .outputs
            .get(output)
            .and_then(|o| self.comp.usable_area(*o))
            .map(|r| [r.w, r.h]);
        if let Some(full) = &mut w.fullscreen {
            if let Some(current) = Fullscreen::on(stage, output) {
                full.size = current.size;
            }
        } else {
            w.size = size;
        }
        w.states = states;
        let cfg = toplevel_configure(w, bounds);
        let sent = self.comp.configure_toplevel(root, &cfg);
        let x11 = self.comp.is_x11(root);
        let Some(w) = self.windows.get_mut(&root) else {
            return;
        };
        match sent {
            Some(c) => {
                w.configured = Some(c);
                w.asked = Some((serial, Some(c)));
            }
            None if x11 => w.asked = Some((serial, None)),
            None if w.configured.is_some_and(|c| w.acked.is_none_or(|a| a < c)) => {
                w.asked = Some((serial, w.configured))
            }
            None => {
                w.asked = None;
                stage.window_configured(window, serial);
            }
        }
    }

    /// A window got or lost the keyboard: its program draws it active or not (a configure with
    /// the same size).
    fn set_activated(&mut self, root: SurfaceId, on: bool) {
        let bounds = self
            .outputs
            .first()
            .and_then(|o| self.comp.usable_area(*o))
            .map(|r| [r.w, r.h]);
        let Some(w) = self.windows.get_mut(&root).filter(|w| w.activated != on) else {
            return;
        };
        w.activated = on;
        let cfg = toplevel_configure(w, bounds);
        if let Some(c) = self.comp.configure_toplevel(root, &cfg)
            && let Some(w) = self.windows.get_mut(&root)
        {
            w.configured = Some(c);
        }
    }

    /// A capture client asks for a frame: the Stage fills its buffer (an output's picture without
    /// what is not allowed for capture, or one allowed window) and reports when it is done.
    fn capture<H: Host>(&mut self, stage: &mut Stage<H>, f: comp::CaptureFrame) {
        self.stats.capture_frames += 1;
        let target = match f.source {
            comp::CaptureSource::Output(output) => {
                match self.outputs.iter().position(|o| *o == output) {
                    Some(i) => surfaces::CaptureTarget::Output {
                        output: i,
                        region: f.region.map(|r| [r.x, r.y, r.w, r.h]),
                    },
                    None => {
                        return self
                            .comp
                            .capture_failed(f.frame, comp::CaptureFailure::Stopped);
                    }
                }
            }
            comp::CaptureSource::Window(root) => surfaces::CaptureTarget::Window { root: root.0 },
        };
        let dst = match &f.buffer.content {
            BufferContent::Dmabuf(d) => {
                if f.buffer.first {
                    let planes: Option<Vec<surfaces::DmabufPlane>> = d
                        .planes
                        .iter()
                        .map(|p| {
                            Some(surfaces::DmabufPlane {
                                fd: p.fd.try_clone().ok()?,
                                offset: p.offset,
                                stride: p.stride,
                            })
                        })
                        .collect();
                    let desc = planes.map(|planes| surfaces::DmabufDesc {
                        fourcc: d.fourcc,
                        width: d.width,
                        height: d.height,
                        modifier: d.modifier,
                        y_inverted: d.y_inverted,
                        planes,
                    });
                    if !desc.is_some_and(|desc| {
                        stage.import_capture_dmabuf(f.buffer.id.0, &desc).is_ok()
                    }) {
                        return self
                            .comp
                            .capture_failed(f.frame, comp::CaptureFailure::BufferConstraints);
                    }
                }
                surfaces::CaptureDst::Dmabuf {
                    buffer: f.buffer.id.0,
                }
            }
            BufferContent::Shm(sh) => {
                let d = sh.clone();
                let write: surfaces::ShmWrite =
                    Arc::new(move |r: [i32; 4], src: &[u8], stride: usize| {
                        d.write_rect(comp::Rect::new(r[0], r[1], r[2], r[3]), src, stride)
                            .is_ok()
                    });
                surfaces::CaptureDst::Shm {
                    width: sh.width,
                    height: sh.height,
                    stride: sh.stride,
                    fourcc: sh.fourcc,
                    write,
                }
            }
            BufferContent::SinglePixel(_) => {
                return self
                    .comp
                    .capture_failed(f.frame, comp::CaptureFailure::BufferConstraints);
            }
        };
        stage.capture(
            f.frame.0,
            f.session.0,
            target,
            dst,
            &f.buffer_damage,
            f.paint_cursors,
            f.immediate,
        );
    }

    /// Reads a drop on the canvas on a worker, never on the Stage thread (05d §11), at most the
    /// limit of its kind; the worker wakes the Stage's loop when it is done.
    fn read_drop(&mut self, mime: String) {
        let limit = drop_choice(std::slice::from_ref(&mime)).map_or(16 << 10, |(_, l)| l);
        let started = std::io::pipe().ok().and_then(|(reader, writer)| {
            self.comp
                .read_canvas_drop(mime.clone(), OwnedFd::from(writer))
                .ok()?;
            let wake = self.wake.1.try_clone().ok()?;
            Some((reader, wake))
        });
        let Some((reader, mut wake)) = started else {
            self.comp.cancel_drag();
            return;
        };
        let tx = self.drops.0.clone();
        let on = self.drop_on.take();
        let spawned = std::thread::Builder::new()
            .name("drop-read".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                let read = reader.take(limit as u64 + 1).read_to_end(&mut bytes);
                let truncated = bytes.len() > limit;
                bytes.truncate(limit);
                if read.is_ok() {
                    let _ = tx.send(DropRead {
                        mime,
                        bytes,
                        truncated,
                        on,
                    });
                }
                let _ = wake.write_all(&[1]);
            });
        if spawned.is_err() {
            self.comp.cancel_drag();
        }
    }

    /// Reads the clipboard (`primary`: the primary selection) a program holds, as `mime`, for a
    /// native paste (stage DS-90): the program writes into a pipe and a worker reads it — never the
    /// Stage thread —, at most `limit` bytes, giving up on a program that stops writing; the worker
    /// wakes the Stage's loop, which answers the paste (`dispatch`). A selection nobody holds, or
    /// not of that type, answers the paste with nothing at once.
    fn read_selection<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        ticket: u64,
        primary: bool,
        mime: &str,
        limit: usize,
    ) {
        use lince_stage::shell::clipboard::{PIPE_IDLE, PIPE_TOTAL, read_within};
        let started = std::io::pipe().ok().and_then(|(reader, writer)| {
            self.comp
                .request_selection(
                    selection_kind(primary),
                    mime.to_string(),
                    OwnedFd::from(writer),
                )
                .ok()?;
            let wake = self.wake.1.try_clone().ok()?;
            Some((reader, wake))
        });
        let Some((reader, mut wake)) = started else {
            stage.selection_read(ticket, None);
            return;
        };
        let tx = self.pastes.0.clone();
        let spawned = std::thread::Builder::new()
            .name("selection-read".into())
            .spawn(move || {
                let data = read_within(OwnedFd::from(reader), limit, PIPE_IDLE, PIPE_TOTAL)
                    .map(Arc::<[u8]>::from);
                let _ = tx.send((ticket, data));
                let _ = wake.write_all(&[1]);
            });
        if spawned.is_err() {
            stage.selection_read(ticket, None);
        }
    }

    /// Tells the Stage whom window `surface` belongs to, and which shown windows belong to it
    /// (stage DS-96): a dialog is put over its parent, stays above it, moves with it and takes its
    /// workspace, its screen layer when it is fullscreen or maximised, and its hiding. Told when
    /// either maps and when the parent changes; the Stage forgets a relation when either unmaps,
    /// so a parent shown again takes its dialogs back here.
    fn adopt<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        let Some((id, parent)) = self
            .windows
            .get(&surface)
            .and_then(|w| Some((w.stage?, w.parent)))
        else {
            return;
        };
        let parent_id = parent
            .filter(|p| *p != surface)
            .and_then(|p| self.windows.get(&p))
            .and_then(|p| p.stage);
        stage.set_window_parent(id, parent_id);
        self.stats.dialogs += u64::from(parent_id.is_some());
        for (child, w) in &self.windows {
            if w.parent == Some(surface)
                && *child != surface
                && let Some(c) = w.stage
            {
                stage.set_window_parent(c, Some(id));
            }
        }
    }

    /// Sends window `surface`'s program its size and states again: the answer to a request that
    /// changed nothing.
    fn tell_again(&mut self, surface: SurfaceId) {
        let bounds = self
            .outputs
            .first()
            .and_then(|o| self.comp.usable_area(*o))
            .map(|r| [r.w, r.h]);
        let Some(w) = self.windows.get_mut(&surface) else {
            return;
        };
        let cfg = toplevel_configure(w, bounds);
        if let Some(c) = self.comp.configure_toplevel(surface, &cfg) {
            w.configured = Some(c);
        }
    }

    /// A program asked to be fullscreen, or to leave it (`xdg_toplevel.set_fullscreen`): its window
    /// fills the output in [`FULLSCREEN_LAYER`], configured at the output's size; leaving, it goes
    /// back to the canvas where it shows, at its own size. Not saved: fullscreen is the program's
    /// state, asked again when it starts.
    fn fullscreen<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        surface: SurfaceId,
        on: bool,
        requested: Option<OutputId>,
    ) {
        let preferred = requested
            .and_then(|id| self.outputs.iter().position(|&o| o == id))
            .unwrap_or_else(|| stage.pointer_output());
        let Some(w) = self.windows.get_mut(&surface) else {
            if on {
                self.fullscreen_first.insert(surface, preferred);
            } else {
                self.fullscreen_first.remove(&surface);
            }
            return;
        };
        let row = w.stage.and_then(|id| stage.window_row(id));
        let output = row
            .and_then(|row| stage.output_for_row(row, Some(preferred)))
            .unwrap_or(preferred);
        w.fullscreen = if on {
            Fullscreen::on(stage, output)
        } else {
            None
        };
        let cfg = toplevel_configure(
            w,
            self.outputs
                .get(output)
                .and_then(|o| self.comp.usable_area(*o))
                .map(|r| [r.w, r.h]),
        );
        if let Some(c) = self.comp.configure_toplevel(surface, &cfg) {
            w.configured = Some(c);
        }
        self.stats.fullscreen_requests += 1;
        if let (Some(id), Some(row)) = (w.stage, row) {
            if let Some(full) = w.fullscreen {
                stage.fill_row_on(
                    row,
                    Some(lince_wire::screen::CoverRect::Output),
                    Some(full.output),
                );
                stage.set_window_layer(id, FULLSCREEN_LAYER);
            } else {
                stage.fill_row(row, None);
                stage.set_window_pin(id, None);
                stage.set_window_layer(id, 0);
            }
        }
    }

    /// A program's pointer constraint became active (`Some`) or ended, as the Compositor reports
    /// (its I-04: over the surface, inside the region, while the window has the keyboard). The
    /// Stage then holds the cursor still and sends only relative motion (a lock) or keeps it in
    /// the region (a confinement, given in the window's space); on the nested host it locks the
    /// parent's pointer too.
    fn pointer_constraint<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        surface: SurfaceId,
        kind: Option<&comp::PointerConstraintKind>,
    ) {
        let root = self.comp.window_root(surface).or_else(|| {
            self.windows
                .iter()
                .find(|(_, w)| w.constrained == Some(surface))
                .map(|(r, _)| *r)
        });
        let Some(w) = root.and_then(|r| self.windows.get_mut(&r)) else {
            return;
        };
        let Some(id) = w.stage else {
            return;
        };
        let constraint = kind.map(|k| match k {
            comp::PointerConstraintKind::Lock { .. } => PointerConstraint::Lock,
            comp::PointerConstraintKind::Confine { region } => {
                let (offset, size) = w
                    .entries
                    .iter()
                    .find(|e| e.surface == surface)
                    .map_or(([0, 0], [0, 0]), |e| (e.offset, e.size));
                PointerConstraint::Confine {
                    region: confine_region(region.as_ref(), offset, size, w.geometry),
                }
            }
        });
        w.constrained = constraint.is_some().then_some(surface);
        stage.set_pointer_constraint(id, constraint);
    }

    /// During a drag, the surface under the point `local` of the Stage's window `over`: a program
    /// surface, or nothing (the canvas, or a window that is not a program's).
    fn drag_target(&self, over: Option<u32>, local: [f32; 2]) -> Option<(SurfaceId, [f64; 2])> {
        let root = *self.by_stage.get(&over?)?;
        let geometry = self.windows.get(&root)?.geometry;
        self.comp.surface_under(root, root_point(local, geometry))
    }

    /// Handles what the Compositor reported since the last time.
    fn drain_events<H: Host>(&mut self, stage: &mut Stage<H>) {
        let mut events = std::mem::take(&mut self.events);
        self.comp.take_events(&mut events);
        for ev in events.drain(..) {
            self.event(stage, ev);
        }
        self.events = events;
        for (window, serial) in std::mem::take(&mut self.answered) {
            stage.window_configured(window, serial);
        }
    }

    fn event<H: Host>(&mut self, stage: &mut Stage<H>, ev: Event) {
        match ev {
            Event::Commit(group) => {
                for sc in group.surfaces {
                    self.commit(stage, sc);
                }
            }
            Event::WindowTreeChanged { root, entries } => {
                if self.lock_tree(stage, root, &entries) {
                    return;
                }
                if let Some(w) = self.windows.get_mut(&root) {
                    w.entries = entries;
                    if let Some(id) = w.stage {
                        let (size, tree) = window_tree(&w.entries, w.geometry);
                        stage.set_window_tree(id, size, &tree);
                    }
                }
            }
            Event::ToplevelNeedsConfigure {
                surface,
                title,
                app_id,
                parent,
                ..
            } => {
                let first = self.fullscreen_first.remove(&surface);
                let output = first.unwrap_or_else(|| stage.pointer_output());
                if !self.windows.contains_key(&surface) {
                    self.stats.toplevels += 1;
                    let ws = stage.shown_workspace(output).unwrap_or(self.workspace);
                    let saved = if parent.is_some() {
                        None
                    } else {
                        self.places
                            .take_saved(ws, app_id.as_deref())
                            .map(|p| (ws, p))
                    };
                    let size = saved.as_ref().map_or(self.places.size(), |(_, p)| p.2);
                    let size = if parent.is_some() {
                        size
                    } else {
                        self.opening_decide(surface, app_id.as_deref(), title.as_deref(), size)
                    };
                    self.windows.insert(
                        surface,
                        Window {
                            stage: None,
                            size,
                            saved,
                            centre: None,
                            pid: None,
                            geometry: None,
                            entries: Vec::new(),
                            fullscreen: None,
                            constrained: None,
                            states: Default::default(),
                            activated: true,
                            configured: None,
                            acked: None,
                            asked: None,
                            parent,
                            app_id: app_id.clone(),
                            popup_area: None,
                        },
                    );
                }
                self.comp.set_surface_outputs(surface, &self.outputs);
                let bounds = self
                    .outputs
                    .get(output)
                    .and_then(|o| self.comp.usable_area(*o))
                    .map(|r| [r.w, r.h]);
                let Some(w) = self.windows.get_mut(&surface) else {
                    return;
                };
                w.parent = parent;
                w.fullscreen = w
                    .fullscreen
                    .or_else(|| first.and_then(|o| Fullscreen::on(stage, o)));
                let cfg = toplevel_configure(w, bounds);
                let sent = self.comp.configure_toplevel(surface, &cfg);
                if let (Some(c), Some(w)) = (sent, self.windows.get_mut(&surface)) {
                    w.configured = Some(c);
                }
            }
            Event::Mapped {
                surface,
                role: comp::Role::Toplevel,
            } => {
                let entries = self.comp.window_tree(surface);
                // The pointer can move to a different monitor between configure and map.
                let output = self
                    .windows
                    .get(&surface)
                    .and_then(|w| w.fullscreen)
                    .map_or_else(|| stage.pointer_output(), |f| f.output);
                let ws = stage.shown_workspace(output).unwrap_or(self.workspace);
                let view_centre = stage
                    .canvas_view(output)
                    .and_then(|v| stage.view_camera(v))
                    .map_or([0.0, 0.0], |(c, _)| c);
                let opened = self.opening_take(surface);
                let (ws, view_centre) = match opened
                    .as_ref()
                    .and_then(|d| self.opening_workspace(stage, &d.properties))
                {
                    Some(to) if to != ws => (
                        to,
                        stage.workspace_camera(to).map_or(view_centre, |(c, _)| c),
                    ),
                    _ => (ws, view_centre),
                };
                let over_parent = self
                    .windows
                    .get(&surface)
                    .and_then(|w| w.parent)
                    .and_then(|p| self.windows.get(&p))
                    .is_some_and(|p| p.stage.is_some());
                if let Some(w) = self.windows.get_mut(&surface) {
                    w.entries = entries;
                    let (size, tree) = window_tree(&w.entries, w.geometry);
                    let centre = match (w.centre, w.saved.take()) {
                        (Some(c), _) => c,
                        (None, None) if over_parent => view_centre,
                        (None, Some((at, p))) if at == ws => {
                            w.pid = Some((p.3, p.4));
                            p.1
                        }
                        (None, saved) => {
                            if let Some((at, p)) = saved {
                                self.places.give_back(at, p);
                            }
                            self.places.at_view(ws, view_centre)
                        }
                    };
                    w.centre = Some(centre);
                    w.stage = stage.map_window(ws, Pose::flat(centre[0], centre[1]), size, &tree);
                    self.stats.mapped += u64::from(w.stage.is_some());
                    if let Some(id) = w.stage {
                        self.by_stage.insert(id, surface);
                        if let Some(full) = w.fullscreen
                            && let Some(row) = stage.window_row(id)
                        {
                            stage.fill_row_on(
                                row,
                                Some(lince_wire::screen::CoverRect::Output),
                                Some(full.output),
                            );
                            stage.set_window_layer(id, FULLSCREEN_LAYER);
                        }
                    }
                    if let (Some(id), Some((pid, flags))) = (w.stage, w.pid) {
                        stage.set_window_pid(id, pid);
                        stage.set_window_flags(id, flags);
                        self.comp.set_capture_allowed(
                            surface,
                            flags.has(lince_scene::PlacementFlags::CAPTURE_OK),
                        );
                    }
                }
                self.adopt(stage, surface);
                if let Some(d) = &opened {
                    self.opening_flags(stage, surface, &d.properties);
                }
                if self.maximised_first.remove(&surface)
                    && let Some(id) = self.windows.get(&surface).and_then(|w| w.stage)
                {
                    stage.program_maximise(id, true);
                }
                self.publish_windows();
            }
            Event::Unmapped {
                surface,
                role: comp::Role::Toplevel,
            } => {
                if let Some(w) = self.windows.get_mut(&surface)
                    && let Some(id) = w.stage.take()
                {
                    if w.constrained.take().is_some() {
                        stage.set_pointer_constraint(id, None);
                    }
                    self.by_stage.remove(&id);
                    stage.unmap_window(id);
                }
                self.publish_windows();
            }
            Event::ToplevelDestroyed { surface } => {
                let gone = self.windows.remove(&surface);
                if let Some(w) = gone.as_ref() {
                    self.profile_release(surface, w);
                }
                if let Some((at, p)) = gone.as_ref().and_then(|w| w.saved.clone()) {
                    self.places.give_back(at, p);
                }
                if let Some(w) = gone
                    && let Some(id) = w.stage
                {
                    if w.constrained.is_some() {
                        stage.set_pointer_constraint(id, None);
                    }
                    self.by_stage.remove(&id);
                    stage.unmap_window(id);
                }
                self.titles.remove(&surface);
                self.opening_forget(surface);
                self.fullscreen_first.remove(&surface);
                self.maximised_first.remove(&surface);
                self.pinged.remove(&surface);
                self.unresponsive_x11.remove(&surface);
                self.publish_windows();
            }
            Event::AppIdChanged { surface, app_id } => {
                if let Some(w) = self.windows.get_mut(&surface) {
                    w.app_id = Some(app_id);
                }
            }
            Event::AutomationSnapshot {
                request,
                revision,
                cursor,
            } => self.automation_snapshot(stage, request, revision, cursor),
            Event::AutomationInvoke {
                request,
                grants,
                body,
            } => self.automation_invoke(stage, request, grants, &body),
            Event::AutomationStatusChanged { status } => self.automation_status(stage, status),
            Event::TitleChanged { surface, title } => {
                self.titles.insert(surface, Arc::from(title));
                if self
                    .windows
                    .get(&surface)
                    .is_some_and(|w| w.stage.is_some())
                {
                    self.publish_windows();
                }
            }
            Event::PointerConstraintChanged {
                surface,
                kind,
                active,
            } => self.pointer_constraint(stage, surface, active.then_some(&kind)),
            Event::CursorChanged {
                image,
                surface: Some(surface),
            } => {
                if let Some(id) = self
                    .comp
                    .window_root(surface)
                    .and_then(|r| self.windows.get(&r))
                    .and_then(|w| w.stage)
                {
                    let cursor = match image {
                        comp::CursorImage::Hidden => ProgramCursor::Hidden,
                        comp::CursorImage::Named(name) => {
                            ProgramCursor::Shape(lince_wire::CursorShape::from_css_name(name))
                        }
                        comp::CursorImage::Surface(s) => ProgramCursor::Surface(s.0),
                    };
                    stage.set_program_cursor(id, cursor);
                }
            }
            Event::PointerConstraintRemoved { surface } => {
                self.pointer_constraint(stage, surface, None)
            }
            Event::FullscreenRequested {
                surface,
                fullscreen,
                output,
            } => self.fullscreen(stage, surface, fullscreen, output),
            Event::ParentChanged { surface, parent } => {
                if let Some(w) = self.windows.get_mut(&surface) {
                    w.parent = parent;
                    self.adopt(stage, surface);
                }
            }
            Event::MoveRequested {
                surface,
                source: comp::InputSource::Pointer,
            } => {
                if let Some(id) = self.windows.get(&surface).and_then(|w| w.stage)
                    && stage.program_move(id)
                {
                    self.comp
                        .pointer_taken((lince_wire::now_ns() / 1_000_000) as u32);
                    self.stats.window_requests += 1;
                }
            }
            Event::ResizeRequested {
                surface,
                edges,
                source: comp::InputSource::Pointer,
            } => {
                if let Some(id) = self.windows.get(&surface).and_then(|w| w.stage)
                    && stage.program_resize(id, edges.left, edges.right, edges.top, edges.bottom)
                {
                    self.comp
                        .pointer_taken((lince_wire::now_ns() / 1_000_000) as u32);
                    self.stats.window_requests += 1;
                }
            }
            Event::MaximizeRequested { surface, maximized } => {
                match self.windows.get(&surface).map(|w| w.stage) {
                    Some(Some(id)) => {
                        self.stats.window_requests += 1;
                        if !stage.program_maximise(id, maximized) {
                            self.tell_again(surface);
                        }
                    }
                    _ if maximized => {
                        self.maximised_first.insert(surface);
                    }
                    _ => {
                        self.maximised_first.remove(&surface);
                    }
                }
            }
            Event::MinimizeRequested { surface } => {
                if let Some(id) = self.windows.get(&surface).and_then(|w| w.stage) {
                    self.stats.window_requests += 1;
                    stage.program_minimise(id);
                }
            }
            Event::LockRequested => self.lock_requested(),
            Event::LockSurfaceCreated { surface, output } => self.lock_surface(surface, output),
            Event::Mapped {
                surface,
                role: comp::Role::Lock,
            } => self.lock_mapped(stage, surface),
            Event::Unmapped {
                surface,
                role: comp::Role::Lock,
            } => self.lock_unmapped(stage, surface),
            Event::Unlocked => self.lock_ended(stage),
            Event::SurfaceDestroyed { surface } => stage.destroy_surface(surface.0),
            Event::BufferDestroyed { buffer } => {
                self.refused.remove(&buffer.0);
                stage.destroy_buffer(buffer.0);
            }
            Event::ClientConnected { .. } => self.stats.clients += 1,
            Event::ClientUnresponsive { client } => {
                self.unresponsive.insert(client);
                self.publish_not_responding();
            }
            Event::ClientResponsive { client } => {
                self.unresponsive.remove(&client);
                self.publish_not_responding();
            }
            Event::WindowUnresponsive { window } => {
                self.unresponsive_x11.insert(window);
                self.publish_not_responding();
            }
            Event::WindowResponsive { window } => {
                self.unresponsive_x11.remove(&window);
                self.publish_not_responding();
            }
            Event::ClientDisconnected { client } => {
                if self.unresponsive.remove(&client) {
                    self.publish_not_responding();
                }
            }
            Event::DragStarted { mime_types, .. } => {
                self.stats.drags += 1;
                let accept =
                    drop_choice(&mime_types).map(|(mime, _)| (mime, comp::DropAction::Copy));
                if accept.is_some() {
                    self.drag_over = Some(true);
                }
                self.comp.set_canvas_drop(accept);
                stage.set_program_drag(true);
            }
            Event::DragEnded { .. } => {
                stage.set_program_drag(false);
                self.drag_over = Some(false);
            }
            Event::CanvasDrop { mime_type, .. } => self.read_drop(mime_type),
            Event::CanvasDragSend { mime_type, fd } => {
                if let Some(bytes) = self
                    .canvas_offer
                    .as_deref()
                    .and_then(|o| canvas_bytes(o, &mime_type, self.file_grants.get()))
                {
                    let _ =
                        std::thread::Builder::new()
                            .name("drag-write".into())
                            .spawn(move || {
                                let mut f = std::fs::File::from(fd);
                                let _ = f.write_all(&bytes);
                            });
                }
            }
            Event::CanvasDragTarget { action, .. } => {
                stage.canvas_drag_target(action.map(drop_action))
            }
            Event::CanvasDragFinished { action } => {
                self.canvas_offer = None;
                stage.canvas_drag_finished(action.map(drop_action));
            }
            Event::SelectionChanged { kind, mime_types } => stage.programs_selection(
                kind == comp::SelectionKind::Primary,
                mime_types.map(|m| m.into_iter().map(String::into_boxed_str).collect()),
            ),
            Event::SelectionRequested {
                kind,
                mime_type,
                fd,
            } => stage.selection_requested(kind == comp::SelectionKind::Primary, &mime_type, fd),
            Event::CaptureSessionStarted { .. } => {
                self.stats.capture_sessions += 1;
                self.sharing_changed = true;
            }
            Event::CaptureRefused { .. } => self.stats.captures_refused += 1,
            Event::CaptureFrame(f) => self.capture(stage, f),
            Event::CaptureFrameCancelled { frame } => stage.cancel_capture(frame.0),
            Event::CaptureSessionEnded { session } => {
                stage.end_capture_session(session.0);
                self.sharing_changed = true;
            }
            Event::XwaylandReady { display } => {
                self.stats.x_display = Some(display);
                self.stats.x_ready = true;
            }
            Event::XwaylandExited => {
                self.stats.x_ready = false;
                self.stats.x_exited += 1;
            }
            _ => {}
        }
    }
}

impl Programs {
    /// Where each shown window's popups may go (`Stage::window_popup_area`: the output's usable
    /// rectangle in the window's coordinates while it shows axis-aligned in a flat view), told to
    /// the Compositor when it changes, so a menu opened near the output's edge flips or slides
    /// back onto it (`02d` §9.2). O(windows) a turn.
    fn popup_areas<H: Host>(&mut self, stage: &Stage<H>) {
        for (&root, w) in self.windows.iter_mut() {
            let area = w.stage.and_then(|id| stage.window_popup_area(id)).map(|a| {
                let (x0, y0) = (a[0].floor(), a[1].floor());
                let (x1, y1) = ((a[0] + a[2]).ceil(), (a[1] + a[3]).ceil());
                comp::Rect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32)
            });
            if area != w.popup_area {
                w.popup_area = area;
                self.comp.set_popup_constraint(root, area);
            }
        }
    }

    /// The Stage's xkb state is the only one that interprets keys: programs get its keymap, given
    /// to the Compositor whenever its serial changes.
    fn forward_keymap<H: Host>(&mut self, stage: &Stage<H>) {
        if let Some((serial, text)) = stage.keymap()
            && serial != self.keymap_serial
            && self.comp.set_keymap_string(text.to_string()).is_ok()
        {
            self.keymap_serial = serial;
        }
    }
}

impl<H: Host> StageExtension<H> for Programs {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.comp.poll_fd(), self.wake.0.as_fd()]
    }

    fn dispatch(&mut self, stage: &mut Stage<H>, _now: lince_stage::time::Ns) {
        self.forward_keymap(stage);
        stage.share_selections();
        let mut buf = [0u8; 64];
        while matches!(self.wake.0.read(&mut buf), Ok(n) if n > 0) {}
        self.automation_owner();
        self.lock_follow(stage);
        while let Ok((ticket, data)) = self.pastes.1.try_recv() {
            stage.selection_read(ticket, data);
        }
        while let Ok(read) = self.drops.1.try_recv() {
            self.comp.finish_canvas_drop();
            self.stats.drops += 1;
            self.stats.drop_bytes += read.bytes.len() as u64;
            self.stats.drops_truncated += u64::from(read.truncated);
            if let Some(on) = read.on
                && read.mime.eq_ignore_ascii_case("text/uri-list")
            {
                let paths = dropped_paths(&read.bytes, read.truncated);
                if !paths.is_empty() {
                    use lince_stage::shell::files::{FileGesture, FileOrigin};
                    use lince_wire::files::{FileMode, FileScope};
                    self.dropped.push(FileGesture {
                        requester: on,
                        name: "".into(),
                        paths,
                        mode: FileMode::Read,
                        scope: FileScope::File,
                        origin: FileOrigin::Dropped,
                        kept: false,
                    });
                    continue;
                }
            }
            if read.on.is_none() {
                let paths = if read.mime.eq_ignore_ascii_case("text/uri-list") {
                    dropped_paths(&read.bytes, read.truncated)
                } else {
                    Vec::new()
                };
                if !paths.is_empty() {
                    use lince_stage::shell::files::{FileGesture, FileOrigin};
                    use lince_wire::files::{FileMode, FileScope};
                    self.dropped.push(FileGesture {
                        requester: crate::files::DROP_REQUESTER,
                        name: "".into(),
                        paths,
                        mode: FileMode::Read,
                        scope: FileScope::File,
                        origin: FileOrigin::Dropped,
                        kept: false,
                    });
                } else if !read.truncated {
                    self.canvas_drops.push((read.mime, read.bytes));
                }
                continue;
            }
            eprintln!(
                "lince-interface: {} bytes of {} dropped on the canvas{}",
                read.bytes.len(),
                read.mime,
                if read.truncated {
                    " (cut at its limit)"
                } else {
                    ""
                }
            );
        }
        self.popup_areas(stage);
        if self.comp.dispatch().is_err() {
            self.stats.dispatch_errors += 1;
        }
        self.drain_events(stage);
        self.automation_refresh(stage);
        self.drain_events(stage);
        self.guests_follow(stage);
        self.comp.flush();
    }

    /// Input the Stage routed to program windows, in its order (keys already sequenced across
    /// focus hand-offs): on the Compositor's seat, at the surface under the point.
    fn program_input(&mut self, stage: &mut Stage<H>, input: &[ProgramInput]) {
        self.forward_keymap(stage);
        for i in input {
            let ms = (i.time / 1_000_000) as u32;
            match &i.ev {
                ProgramEv::DragMotion { over, local, .. } => {
                    let target = self.drag_target(*over, *local);
                    self.comp.pointer_motion(target, ms);
                    continue;
                }
                ProgramEv::DragRelease {
                    over,
                    local,
                    button,
                    item,
                    world,
                    ..
                } => {
                    self.drop_on = if over.is_none() { *item } else { None };
                    self.drop_at = if over.is_none() { Some(*world) } else { None };
                    let target = self.drag_target(*over, *local);
                    self.comp.pointer_motion(target, ms);
                    self.comp.pointer_button(*button, false, ms);
                    continue;
                }
                ProgramEv::DragCancel { .. } => {
                    self.comp.cancel_drag();
                    continue;
                }
                ProgramEv::CanvasDrag { offer, actions, .. } => {
                    let grants = self.file_grants.get().is_some();
                    let mimes: Vec<String> = offer
                        .iter()
                        .filter(|d| canvas_offerable(d, grants))
                        .map(|d| d.mime.to_string())
                        .collect();
                    let acts: Vec<comp::DropAction> = [
                        (actions.copy, comp::DropAction::Copy),
                        (actions.move_, comp::DropAction::Move),
                    ]
                    .into_iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, a)| a)
                    .collect();
                    if self.comp.start_canvas_drag(mimes, &acts, None) {
                        self.canvas_offer = Some(Arc::clone(offer));
                    } else {
                        stage.set_program_drag(false);
                    }
                    continue;
                }
                ProgramEv::Selection { primary, mimes, .. } => {
                    match mimes {
                        Some(m) => self.comp.set_selection(
                            selection_kind(*primary),
                            m.iter().map(|t| t.to_string()).collect(),
                        ),
                        None => self.comp.clear_selection(selection_kind(*primary)),
                    }
                    continue;
                }
                ProgramEv::SelectionRead {
                    ticket,
                    primary,
                    mime,
                    limit,
                    ..
                } => {
                    self.read_selection(stage, *ticket, *primary, mime, *limit);
                    continue;
                }
                _ => {}
            }
            let Some((root, geometry)) = self.by_stage.get(&i.window).and_then(|r| {
                self.windows
                    .get(r)
                    .map(|w| (*r, w.geometry))
                    .or_else(|| self.lock_window(*r))
            }) else {
                continue;
            };
            self.stats.input += 1;
            if matches!(
                i.ev,
                ProgramEv::Key { .. }
                    | ProgramEv::Button { .. }
                    | ProgramEv::Axis { .. }
                    | ProgramEv::Focus { gained: true, .. }
            ) {
                self.ping_on_input(root, i.time);
            }
            let at = |local: [f32; 2]| root_point(local, geometry);
            match &i.ev {
                ProgramEv::Key {
                    code,
                    pressed,
                    masks,
                    ..
                } => self.comp.forward_key_masks(*code, *pressed, ms, *masks),
                ProgramEv::Motion { local, .. } => {
                    let target = self.comp.surface_under(root, at(*local));
                    self.comp.pointer_motion(target, ms);
                }
                ProgramEv::Button {
                    button,
                    pressed,
                    local,
                    ..
                } => {
                    let target = self.comp.surface_under(root, at(*local));
                    self.comp.pointer_to(target, ms);
                    self.comp.pointer_button(*button, *pressed, ms);
                }
                ProgramEv::Axis { frame, local, .. } => {
                    let target = self.comp.surface_under(root, at(*local));
                    self.comp.pointer_to(target, ms);
                    let axis = |k: usize| {
                        (frame.delta[k] != 0.0 || frame.stop[k]).then(|| comp::AxisValue {
                            value: f64::from(frame.delta[k]),
                            v120: (frame.steps[k] != 0.0)
                                .then(|| (frame.steps[k] * 120.0).round() as i32),
                            stop: frame.stop[k],
                            inverted: frame.inverted,
                        })
                    };
                    let source = match frame.source {
                        AxisSource::Finger => comp::AxisSource::Finger,
                        AxisSource::Continuous => comp::AxisSource::Continuous,
                        AxisSource::WheelTilt => comp::AxisSource::WheelTilt,
                        _ => comp::AxisSource::Wheel,
                    };
                    self.comp.pointer_axis(
                        &comp::AxisEvent {
                            source,
                            vertical: axis(1),
                            horizontal: axis(0),
                        },
                        ms,
                    );
                }
                ProgramEv::Focus {
                    gained: true,
                    masks,
                    ..
                } => {
                    self.comp.set_modifier_masks(*masks);
                    self.comp.set_keyboard_focus(Some(root));
                    self.set_activated(root, true);
                    self.lock_focus(root, true);
                }
                ProgramEv::Focus { gained: false, .. } => {
                    let ours = |f: SurfaceId| {
                        f == root
                            || self
                                .windows
                                .get(&root)
                                .is_some_and(|w| w.entries.iter().any(|e| e.surface == f))
                    };
                    if self.comp.keyboard_focus().is_some_and(ours) {
                        self.comp.set_keyboard_focus(None);
                    }
                    self.set_activated(root, false);
                    self.lock_focus(root, false);
                }
                ProgramEv::Configure {
                    serial,
                    size,
                    states,
                    ..
                } => self.ask_window(stage, root, i.window, *serial, *size, *states),
                ProgramEv::Modifiers { masks, .. } => self.comp.set_modifier_masks(*masks),
                ProgramEv::RelativeMotion {
                    delta,
                    unaccel,
                    time_us,
                    ..
                } => self
                    .comp
                    .pointer_relative_motion(*delta, *unaccel, *time_us),
                ProgramEv::Leave { .. } => {
                    if self
                        .comp
                        .pointer_focus()
                        .and_then(|s| self.comp.window_root(s))
                        == Some(root)
                    {
                        self.comp.pointer_motion(None, ms);
                    }
                }
                ProgramEv::PressOutside { .. } => {
                    if self.comp.popup_grab_root() == Some(root) {
                        self.comp.dismiss_popup_grab();
                    }
                }
                ProgramEv::Close { .. } => {
                    if self.not_responding(root) {
                        self.comp.end_program(root);
                    } else {
                        self.comp.close_toplevel(root);
                    }
                }
                _ => {}
            }
        }
        self.lock_keyboard(stage);
        self.drain_events(stage);
        self.comp.flush();
    }

    fn capture_events(&mut self, _stage: &mut Stage<H>, events: &[surfaces::CaptureEvent]) {
        for e in events {
            match e {
                surfaces::CaptureEvent::Done {
                    frame,
                    damage,
                    time_ns,
                    ..
                } => {
                    self.stats.captures_done += 1;
                    self.comp.capture_done(
                        comp::CaptureFrameId(*frame),
                        damage,
                        Duration::from_nanos(*time_ns),
                        comp::Transform::Normal,
                    );
                }
                surfaces::CaptureEvent::Failed { frame, reason } => {
                    self.stats.captures_failed += 1;
                    let reason = match reason {
                        surfaces::CaptureFailure::BufferConstraints => {
                            comp::CaptureFailure::BufferConstraints
                        }
                        surfaces::CaptureFailure::Stopped => comp::CaptureFailure::Stopped,
                        surfaces::CaptureFailure::Unknown => comp::CaptureFailure::Unknown,
                    };
                    self.comp
                        .capture_failed(comp::CaptureFrameId(*frame), reason);
                }
            }
        }
        self.comp.flush();
    }

    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[SurfaceEvent]) {
        for e in events {
            match *e {
                SurfaceEvent::Release { buffer } => {
                    self.stats.releases += 1;
                    #[cfg(feature = "measure")]
                    self.stats.events.release(buffer, lince_wire::now_ns());
                    self.comp.release_buffer(BufferId(buffer));
                }
                SurfaceEvent::FrameDone { surface, time_ms } => {
                    self.stats.frames_done += 1;
                    #[cfg(feature = "measure")]
                    {
                        self.stats.events.done(lince_wire::now_ns(), surface);
                        self.stats.surfaces.entry(surface).or_default().frames += 1;
                    }
                    self.comp.frame_done(SurfaceId(surface), time_ms);
                }
                SurfaceEvent::Presented {
                    surface,
                    through,
                    output,
                    time_ns,
                    refresh_ns,
                    variable_refresh,
                    seq,
                    flags,
                } => {
                    self.stats.presented += 1;
                    let info = comp::PresentInfo {
                        output: self.outputs.get(output).copied().unwrap_or(OutputId(0)),
                        time: Duration::from_nanos(time_ns),
                        refresh_ns: u32::try_from(refresh_ns).unwrap_or(u32::MAX),
                        variable_refresh,
                        seq,
                        flags: comp::PresentFlags::from_bits(flags),
                    };
                    self.comp
                        .presented(SurfaceId(surface), CommitSerial(through), &info);
                }
                SurfaceEvent::Discarded { surface, through } => {
                    self.stats.discarded += 1;
                    self.comp
                        .discarded(SurfaceId(surface), CommitSerial(through));
                }
                SurfaceEvent::Scanout {
                    surface,
                    output,
                    candidate,
                } => {
                    let tranches = candidate
                        .then(|| stage.host().scanout_tranche(output))
                        .flatten()
                        .map(|t| {
                            vec![comp::DmabufTranche {
                                target_device: t.device,
                                scanout: true,
                                formats: t.formats.into_iter().collect(),
                            }]
                        });
                    let _ = self
                        .comp
                        .set_surface_dmabuf_feedback(SurfaceId(surface), tranches);
                }
                SurfaceEvent::WindowOutputs {
                    window,
                    outputs,
                    scale_120,
                } => {
                    if let Some(&root) = self.by_stage.get(&window) {
                        let on: Vec<OutputId> = self
                            .outputs
                            .iter()
                            .enumerate()
                            .filter(|&(i, _)| i < 32 && outputs & (1 << i) != 0)
                            .map(|(_, &o)| o)
                            .collect();
                        self.comp.set_surface_outputs(root, &on);
                        if outputs != 0 {
                            self.comp
                                .set_surface_scale(root, f64::from(scale_120) / 120.0);
                        }
                    }
                }
                SurfaceEvent::OutputChanged { .. } => {
                    // Every output's description is made again: one output's new width moves
                    // the positions of those right of it.
                    let now = output_descs(&stage.output_descs());
                    for ((&id, told), desc) in self.outputs.iter().zip(&mut self.told).zip(now) {
                        if *told != desc {
                            self.comp.update_output(id, desc.clone());
                            *told = desc;
                        }
                    }
                }
            }
        }
        self.comp.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window takes its workspace's saved placement of its app id once (P-19); else it goes to
    /// the shown view's centre, each further one there a step on while the view stays (P-45).
    #[test]
    fn windows_take_their_workspaces_saved_place_else_the_shown_view() {
        let pid = lince_scene::Pid::generate();
        let mut p = Places::new([900.0, 600.0]);
        p.set_saved(
            2,
            vec![(
                "vkcube".into(),
                [2_900.0, 2_100.0],
                [500.0, 500.0],
                pid,
                lince_scene::PlacementFlags::default(),
            )],
        );
        assert_eq!(p.take_saved(1, Some("vkcube")), None, "another workspace's");
        let taken = p.take_saved(2, Some("vkcube")).expect("its saved place");
        assert_eq!(
            (taken.1, taken.2, taken.3),
            ([2_900.0, 2_100.0], [500.0, 500.0], pid)
        );
        assert_eq!(p.take_saved(2, Some("vkcube")), None, "used once");
        p.give_back(2, taken);
        assert!(
            p.take_saved(2, Some("vkcube")).is_some(),
            "given back by a window that never mapped"
        );
        assert_eq!(
            p.take_saved(2, None),
            None,
            "a window without an app id has none"
        );
        assert_eq!(p.size(), [900.0, 600.0]);
        assert_eq!(p.at_view(0, [100.0, 50.0]), [100.0, 50.0]);
        assert_eq!(p.at_view(0, [100.0, 50.0]), [132.0, 82.0]);
        assert_eq!(
            p.at_view(0, [110.0, 40.0]),
            [164.0, 114.0],
            "the view barely moved"
        );
        assert_eq!(
            p.at_view(1, [110.0, 40.0]),
            [110.0, 40.0],
            "another workspace starts at its view"
        );
        assert_eq!(
            p.at_view(1, [900.0, 40.0]),
            [900.0, 40.0],
            "the view moved on"
        );
        for _ in 1..CASCADE_MAX {
            p.at_view(1, [900.0, 40.0]);
        }
        assert_eq!(
            p.at_view(1, [900.0, 40.0]),
            [900.0, 40.0],
            "after eight, from the centre again"
        );
    }

    #[test]
    fn a_window_tree_is_in_the_frames_space() {
        let s = |id: u64, offset: [i32; 2], size: [i32; 2]| comp::WindowSurface {
            surface: SurfaceId(id),
            offset,
            size,
        };
        let entries = [s(1, [0, 0], [952, 646]), s(2, [126, 223], [200, 300])];
        let (size, tree) = window_tree(&entries, Some(comp::Rect::new(26, 23, 900, 600)));
        assert_eq!(size, [900.0, 600.0]);
        assert_eq!(
            tree[0],
            TreeSurface {
                surface: 1,
                offset: [-26.0, -23.0],
                size: [952.0, 646.0]
            }
        );
        assert_eq!(tree[1].offset, [100.0, 200.0]);
        let (size, tree) = window_tree(&entries[..1], None);
        assert_eq!(size, [952.0, 646.0]);
        assert_eq!(tree[0].offset, [0.0, 0.0]);
    }

    #[test]
    fn the_stages_local_point_is_the_frames() {
        assert_eq!(
            root_point([100.0, 50.0], Some(comp::Rect::new(26, 23, 900, 600))),
            [126.0, 73.0]
        );
        assert_eq!(root_point([100.0, 50.0], None), [100.0, 50.0]);
        assert_eq!(
            root_point([100.0, 50.0], Some(comp::Rect::new(26, 23, 0, 0))),
            [100.0, 50.0],
            "an empty frame is no frame"
        );
    }

    #[test]
    fn native_content_offers_its_bytes_and_a_granted_files_uri() {
        use engine::file_grants::{FileGrants, Mode, Origin, Scope};
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("a note.md");
        std::fs::write(&file, b"# hi").expect("a file");
        std::fs::create_dir(dir.path().join("sub")).expect("a sub-folder");
        std::fs::write(dir.path().join("sub/b.txt"), b"b").expect("a file");
        let grants = FileGrants::with_data_folder(dir.path().join("data"));
        let file_token = grants
            .mint(&file, Mode::Read, Scope::File, Origin::Dropped, false)
            .expect("a file grant");
        let folder_token = grants
            .mint(
                dir.path(),
                Mode::Read,
                Scope::Folder,
                Origin::Dropped,
                false,
            )
            .expect("a folder grant");
        let canonical = file.canonicalize().expect("canonical");
        let offer = [
            lince_wire::DragData {
                mime: "text/plain;charset=utf-8".into(),
                data: lince_wire::DragBytes::Bytes(Arc::from(&b"a card's text"[..])),
            },
            lince_wire::DragData {
                mime: "text/uri-list".into(),
                data: lince_wire::DragBytes::Grant(file_token.source("").into()),
            },
        ];
        assert_eq!(
            canvas_bytes(&offer, "text/plain;charset=utf-8", None).as_deref(),
            Some(&b"a card's text"[..])
        );
        let uri = canvas_bytes(&offer, "text/uri-list", Some(&grants)).expect("the file's URI");
        assert_eq!(
            String::from_utf8(uri).expect("text"),
            format!(
                "file://{}\r\n",
                canonical.display().to_string().replace(' ', "%20")
            )
        );
        assert_eq!(
            canvas_bytes(&offer, "text/uri-list", None),
            None,
            "no grants, no URI"
        );
        assert!(canvas_offerable(&offer[1], true) && !canvas_offerable(&offer[1], false));
        assert!(
            grant_uri(&grants, &folder_token.source("sub/b.txt"))
                .is_some_and(|u| u.ends_with("/sub/b.txt"))
        );
        assert_eq!(grant_uri(&grants, &folder_token.source("../x")), None);
        assert_eq!(
            grant_uri(&grants, &file_token.source("sub/b.txt")),
            None,
            "a file grant has no inside"
        );
        assert_eq!(
            grant_uri(&grants, "file:00000000000000000000000000000000"),
            None,
            "an unknown token"
        );
    }

    #[test]
    fn a_confinement_is_given_in_the_windows_space() {
        let frame = Some(comp::Rect::new(26, 23, 900, 600));
        let region = |rects: &[comp::Rect]| comp::Region {
            ops: rects.iter().map(|r| comp::RegionOp::Add(*r)).collect(),
        };
        assert_eq!(
            confine_region(
                Some(&region(&[comp::Rect::new(100, 50, 200, 200)])),
                [0, 0],
                [952, 646],
                frame
            ),
            vec![[74.0, 27.0, 200.0, 200.0]]
        );
        assert_eq!(
            confine_region(None, [0, 0], [952, 646], frame),
            vec![[-26.0, -23.0, 952.0, 646.0]]
        );
        assert_eq!(
            confine_region(
                Some(&region(&[comp::Rect::new(-10, 0, 50, 20)])),
                [40, 60],
                [320, 240],
                frame
            ),
            vec![[14.0, 37.0, 40.0, 20.0]]
        );
        assert_eq!(
            confine_region(
                Some(&region(&[comp::Rect::new(500, 500, 10, 10)])),
                [0, 0],
                [100, 100],
                None
            ),
            vec![[0.0, 0.0, 100.0, 100.0]]
        );
    }

    /// What programs are told of an output follows the Stage's: the real Stage on its null host
    /// with the Compositor in its loop, and a real Wayland program bound to its `wl_output`. The
    /// host's output becomes 1,920 × 1,080 at scale 2 (the nested host's window resized, a mode
    /// set); once the Stage hears of it the program is told the new current mode and scale.
    mod outputs_follow {
        use crate::programs::{Places, Programs};
        use lince_stage::harness::{NullStageConfig, spawn_null_with};
        use lince_stage::host::HostEvent;
        use lince_stage::host::headless::HeadlessOutput;
        use lince_stage::stage::proto::StageCtl;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};
        use wayland_client::protocol::{wl_output, wl_registry};
        use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};

        /// What the program was told of the output: the current mode and scale at each `done`.
        #[derive(Default)]
        struct Told {
            output: Option<wl_output::WlOutput>,
            mode: Option<(i32, i32)>,
            scale: i32,
            done: Vec<((i32, i32), i32)>,
        }

        impl Dispatch<wl_registry::WlRegistry, ()> for Told {
            fn event(
                t: &mut Self,
                registry: &wl_registry::WlRegistry,
                event: wl_registry::Event,
                _: &(),
                _: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                if let wl_registry::Event::Global {
                    name,
                    interface,
                    version,
                } = event
                    && interface == "wl_output"
                    && t.output.is_none()
                {
                    t.output = Some(registry.bind(name, version.min(4), qh, ()));
                }
            }
        }

        impl Dispatch<wl_output::WlOutput, ()> for Told {
            fn event(
                t: &mut Self,
                _: &wl_output::WlOutput,
                event: wl_output::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    wl_output::Event::Mode {
                        flags: WEnum::Value(flags),
                        width,
                        height,
                        ..
                    } if flags.contains(wl_output::Mode::Current) => {
                        t.mode = Some((width, height));
                    }
                    wl_output::Event::Scale { factor } => t.scale = factor,
                    wl_output::Event::Done => t.done.push((t.mode.unwrap_or_default(), t.scale)),
                    _ => {}
                }
            }
        }

        /// Round trips until `done` holds (the Compositor answers from the Stage's loop).
        fn until(queue: &mut EventQueue<Told>, t: &mut Told, done: impl Fn(&Told) -> bool) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Err(e) = queue.roundtrip(t) {
                    eprintln!("the connection broke: {e:?}");
                    return false;
                }
                if done(t) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        }

        #[test]
        fn a_changed_stage_output_reaches_the_programs_wl_output() {
            let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
                eprintln!("no XDG_RUNTIME_DIR: the Compositor has nowhere to listen; skipped");
                return;
            };
            let (stage_ends, content, dynamics) = lince_wire::channels().expect("rings");
            std::mem::forget((content, dynamics));
            let output = HeadlessOutput {
                name: "N".into(),
                width: 1_280,
                height: 720,
                period_ns: 16_666_667,
                scale: 1.0,
                phase_offset_ns: 0,
            };
            let cfg = NullStageConfig {
                outputs: vec![output],
                ..NullStageConfig::default()
            };
            let (mut stage, _grants, socket) = spawn_null_with(cfg, stage_ends, move |stage| {
                let ws = stage.add_workspace();
                let view = stage.add_view(0, ws);
                stage.set_camera(view, [0.0, 0.0], 1.0);
                let p = Programs::new(stage, ws, Places::new([900.0, 600.0]), false)
                    .expect("the Compositor starts");
                let mut changed = stage.output_descs()[0].clone();
                changed.width = 1_920;
                changed.height = 1_080;
                changed.scale = 2.0;
                stage.host_mut().set_output(0, changed);
                (p.socket(), p)
            })
            .expect("the null Stage");
            let socket = socket.expect("a socket");
            let conn = Connection::from_socket(
                UnixStream::connect(std::path::Path::new(&runtime).join(&socket)).expect("connect"),
            )
            .expect("a connection");
            let mut queue = conn.new_event_queue();
            let qh = queue.handle();
            conn.display().get_registry(&qh, ());
            let mut t = Told::default();
            assert!(
                until(&mut queue, &mut t, |t| t.done.last()
                    == Some(&((1_280, 720), 1))),
                "the output as it started: {:?}",
                t.done
            );
            stage.send(StageCtl::Host(HostEvent::OutputChanged { output: 0 }));
            assert!(
                until(&mut queue, &mut t, |t| t.done.last()
                    == Some(&((1_920, 1_080), 2))),
                "the output after the change: {:?}",
                t.done
            );
            stage.stop().expect("clean stop");
        }
    }

    /// The whole path of a press on a program window: the real Stage on its null host with the
    /// Compositor in its loop, and a real Wayland program whose frame sits at (26, 23) inside its
    /// surface (client-side shadows). A press on a known pixel must reach the program at the
    /// surface point under it.
    mod end_to_end {
        use crate::programs::{Places, Programs};
        use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
        use lince_stage::host::headless::HeadlessOutput;
        use lince_stage::stage::PointerCtl;
        use lince_stage::stage::proto::StageCtl;
        use std::os::fd::AsFd;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};
        use wayland_client::protocol::{
            wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
            wl_data_source, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
            wl_shm_pool, wl_surface,
        };
        use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
        use wayland_protocols::wp::pointer_constraints::zv1::client::{
            zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
        };
        use wayland_protocols::wp::primary_selection::zv1::client::{
            zwp_primary_selection_device_manager_v1, zwp_primary_selection_device_v1,
            zwp_primary_selection_offer_v1, zwp_primary_selection_source_v1,
        };
        use wayland_protocols::wp::relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
        };
        use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

        #[derive(Default)]
        struct Program {
            compositor: Option<wl_compositor::WlCompositor>,
            outputs: Vec<wl_output::WlOutput>,
            shm: Option<wl_shm::WlShm>,
            wm_base: Option<xdg_wm_base::XdgWmBase>,
            seat: Option<wl_seat::WlSeat>,
            configure: Option<u32>,
            /// Where the pointer is, surface-local, as the program was told.
            at: Option<(f64, f64)>,
            pressed: Vec<(u32, (f64, f64))>,
            relative_manager: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
            constraints: Option<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
            /// `wl_pointer.motion` and `wl_pointer.leave` events so far.
            motions: u32,
            leaves: u32,
            /// Relative motion as the program read it: dx, dy, unaccelerated dx, dy.
            relative: Vec<(f64, f64, f64, f64)>,
            /// `locked` (true) and `unlocked` (false), in order; the same for a confinement.
            locked: Vec<bool>,
            confined: Vec<bool>,
            ddm: Option<wl_data_device_manager::WlDataDeviceManager>,
            /// The serial of the last button press, for a drag.
            press_serial: Option<u32>,
            /// What the program's drag source heard: `target:<type>`, `send:<type>`, `dropped`,
            /// `finished`, `cancelled`.
            source_events: Vec<String>,
            /// What its drag source sends when asked (default: a line of text).
            send_bytes: Option<Vec<u8>>,
            /// The sizes its toplevels were configured to, in order.
            sizes: Vec<(i32, i32)>,
            /// The states that came with each of those configures (`xdg_toplevel.state` values).
            states: Vec<Vec<u32>>,
            /// A drag's offer as the program heard it: the types offered, the offer with its
            /// enter serial, and whether it was dropped here.
            offered: Vec<String>,
            dnd: Option<(u32, wl_data_offer::WlDataOffer)>,
            dnd_dropped: bool,
            /// A hung program keeps its pings instead of answering them.
            ignore_pings: bool,
            pings: Vec<u32>,
            /// The clipboard as the program is offered it (`wl_data_device.selection`).
            selection: Option<wl_data_offer::WlDataOffer>,
            /// The primary selection: its manager, the offer the program is told of and the types
            /// that offer names.
            primary_manager:
                Option<zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1>,
            primary: Option<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1>,
            primary_offered: Vec<String>,
        }

        impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Program {
            fn event(
                p: &mut Self,
                _: &xdg_toplevel::XdgToplevel,
                event: xdg_toplevel::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_toplevel::Event::Configure {
                    width,
                    height,
                    states,
                } = event
                {
                    p.sizes.push((width, height));
                    p.states.push(
                        states
                            .chunks_exact(4)
                            .map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
                            .collect(),
                    );
                }
            }
        }

        impl Dispatch<wl_registry::WlRegistry, ()> for Program {
            fn event(
                p: &mut Self,
                registry: &wl_registry::WlRegistry,
                event: wl_registry::Event,
                _: &(),
                _: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                if let wl_registry::Event::Global {
                    name,
                    interface,
                    version,
                } = event
                {
                    match interface.as_str() {
                        "wl_compositor" => {
                            p.compositor = Some(registry.bind(name, version.min(4), qh, ()))
                        }
                        "wl_shm" => p.shm = Some(registry.bind(name, 1, qh, ())),
                        "wl_output" => p.outputs.push(registry.bind(name, 1, qh, ())),
                        "xdg_wm_base" => {
                            p.wm_base = Some(registry.bind(name, version.min(2), qh, ()))
                        }
                        "wl_seat" => p.seat = Some(registry.bind(name, version.min(5), qh, ())),
                        "zwp_relative_pointer_manager_v1" => {
                            p.relative_manager = Some(registry.bind(name, 1, qh, ()))
                        }
                        "zwp_pointer_constraints_v1" => {
                            p.constraints = Some(registry.bind(name, 1, qh, ()))
                        }
                        "wl_data_device_manager" => {
                            p.ddm = Some(registry.bind(name, version.min(3), qh, ()))
                        }
                        "zwp_primary_selection_device_manager_v1" => {
                            p.primary_manager = Some(registry.bind(name, 1, qh, ()))
                        }
                        _ => {}
                    }
                }
            }
        }

        impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Program {
            fn event(
                p: &mut Self,
                base: &xdg_wm_base::XdgWmBase,
                event: xdg_wm_base::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_wm_base::Event::Ping { serial } = event {
                    p.pings.push(serial);
                    if !p.ignore_pings {
                        base.pong(serial);
                    }
                }
            }
        }

        impl Dispatch<xdg_surface::XdgSurface, ()> for Program {
            fn event(
                p: &mut Self,
                _: &xdg_surface::XdgSurface,
                event: xdg_surface::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_surface::Event::Configure { serial } = event {
                    p.configure = Some(serial);
                }
            }
        }

        impl Dispatch<wl_pointer::WlPointer, ()> for Program {
            fn event(
                p: &mut Self,
                _: &wl_pointer::WlPointer,
                event: wl_pointer::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    wl_pointer::Event::Motion { .. } => p.motions += 1,
                    wl_pointer::Event::Leave { .. } => p.leaves += 1,
                    _ => {}
                }
                match event {
                    wl_pointer::Event::Enter {
                        surface_x,
                        surface_y,
                        ..
                    }
                    | wl_pointer::Event::Motion {
                        surface_x,
                        surface_y,
                        ..
                    } => p.at = Some((surface_x, surface_y)),
                    wl_pointer::Event::Button {
                        button,
                        serial,
                        state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                        ..
                    } => {
                        p.press_serial = Some(serial);
                        if let Some(at) = p.at {
                            p.pressed.push((button, at));
                        }
                    }
                    _ => {}
                }
            }
        }

        delegate_noop!(Program: ignore wl_compositor::WlCompositor);
        delegate_noop!(Program: ignore wl_output::WlOutput);
        delegate_noop!(Program: ignore wl_shm::WlShm);
        delegate_noop!(Program: ignore wl_shm_pool::WlShmPool);
        delegate_noop!(Program: ignore wl_buffer::WlBuffer);
        delegate_noop!(Program: ignore wl_surface::WlSurface);
        delegate_noop!(Program: ignore wl_seat::WlSeat);
        delegate_noop!(Program: ignore wl_region::WlRegion);
        delegate_noop!(Program: ignore zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1);
        delegate_noop!(Program: ignore zwp_pointer_constraints_v1::ZwpPointerConstraintsV1);

        delegate_noop!(Program: ignore wl_data_device_manager::WlDataDeviceManager);

        impl Dispatch<wl_data_offer::WlDataOffer, ()> for Program {
            fn event(
                p: &mut Self,
                _: &wl_data_offer::WlDataOffer,
                event: wl_data_offer::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let wl_data_offer::Event::Offer { mime_type } = event {
                    p.offered.push(mime_type);
                }
            }
        }

        impl Dispatch<wl_data_device::WlDataDevice, ()> for Program {
            fn event(
                p: &mut Self,
                _: &wl_data_device::WlDataDevice,
                event: wl_data_device::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    wl_data_device::Event::Enter {
                        serial,
                        id: Some(offer),
                        ..
                    } => p.dnd = Some((serial, offer)),
                    wl_data_device::Event::Drop => p.dnd_dropped = true,
                    wl_data_device::Event::Selection { id } => p.selection = id,
                    _ => {}
                }
            }

            wayland_client::event_created_child!(Program, wl_data_device::WlDataDevice, [
                wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
            ]);
        }

        impl Dispatch<wl_data_source::WlDataSource, ()> for Program {
            fn event(
                p: &mut Self,
                _: &wl_data_source::WlDataSource,
                event: wl_data_source::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    wl_data_source::Event::Target { mime_type } => p
                        .source_events
                        .push(format!("target:{}", mime_type.unwrap_or_default())),
                    wl_data_source::Event::Send { mime_type, fd } => {
                        p.source_events.push(format!("send:{mime_type}"));
                        let mut f = std::fs::File::from(fd);
                        let _ = std::io::Write::write_all(
                            &mut f,
                            p.send_bytes.as_deref().unwrap_or(b"dropped from a program"),
                        );
                    }
                    wl_data_source::Event::DndDropPerformed => {
                        p.source_events.push("dropped".into())
                    }
                    wl_data_source::Event::DndFinished => p.source_events.push("finished".into()),
                    wl_data_source::Event::Cancelled => p.source_events.push("cancelled".into()),
                    _ => {}
                }
            }
        }

        delegate_noop!(Program: ignore zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1);

        impl Dispatch<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, ()> for Program {
            fn event(
                p: &mut Self,
                _: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
                event: zwp_primary_selection_device_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let zwp_primary_selection_device_v1::Event::Selection { id } = event {
                    p.primary = id;
                }
            }

            wayland_client::event_created_child!(Program, zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, [
                zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()),
            ]);
        }

        impl Dispatch<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()> for Program {
            fn event(
                p: &mut Self,
                _: &zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
                event: zwp_primary_selection_offer_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
                    p.primary_offered.push(mime_type);
                }
            }
        }

        impl Dispatch<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1, ()> for Program {
            fn event(
                p: &mut Self,
                _: &zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
                event: zwp_primary_selection_source_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let zwp_primary_selection_source_v1::Event::Send { mime_type, fd } = event {
                    p.source_events.push(format!("primary-send:{mime_type}"));
                    let mut f = std::fs::File::from(fd);
                    let _ = std::io::Write::write_all(&mut f, b"selected in a program");
                }
            }
        }

        impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for Program {
            fn event(
                p: &mut Self,
                _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
                event: zwp_relative_pointer_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let zwp_relative_pointer_v1::Event::RelativeMotion {
                    dx,
                    dy,
                    dx_unaccel,
                    dy_unaccel,
                    ..
                } = event
                {
                    p.relative.push((dx, dy, dx_unaccel, dy_unaccel));
                }
            }
        }

        impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for Program {
            fn event(
                p: &mut Self,
                _: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
                event: zwp_locked_pointer_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    zwp_locked_pointer_v1::Event::Locked => p.locked.push(true),
                    zwp_locked_pointer_v1::Event::Unlocked => p.locked.push(false),
                    _ => {}
                }
            }
        }

        impl Dispatch<zwp_confined_pointer_v1::ZwpConfinedPointerV1, ()> for Program {
            fn event(
                p: &mut Self,
                _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1,
                event: zwp_confined_pointer_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    zwp_confined_pointer_v1::Event::Confined => p.confined.push(true),
                    zwp_confined_pointer_v1::Event::Unconfined => p.confined.push(false),
                    _ => {}
                }
            }
        }

        /// Round trips until `done` holds (the Compositor answers from the Stage's loop).
        fn until(
            queue: &mut EventQueue<Program>,
            p: &mut Program,
            done: impl Fn(&Program) -> bool,
        ) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if let Err(e) = queue.roundtrip(p) {
                    eprintln!("the connection broke: {e:?}");
                    return false;
                }
                if done(p) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        }

        /// The real Stage on its null host (one 1,280 × 720 output, zoom 1) with the Compositor in
        /// its loop, and a real Wayland program with one window: a 952 × 646 buffer whose frame,
        /// 900 × 600, sits at (26, 23) inside its surface (client-side shadows). The box is the
        /// frame, centred at (0, 0): its top-left is pixel (640 − 450, 360 − 300), so pixel
        /// (290, 110) is the box's (100, 50), the root surface's (126, 73).
        struct Opened {
            stage: StageHandle,
            queue: EventQueue<Program>,
            p: Program,
            qh: QueueHandle<Program>,
            surface: wl_surface::WlSurface,
            pointer: wl_pointer::WlPointer,
            /// The glue's list of windows and titles.
            windows: crate::programs::WindowList,
            _keep: (
                xdg_surface::XdgSurface,
                xdg_toplevel::XdgToplevel,
                wl_shm_pool::WlShmPool,
                wl_buffer::WlBuffer,
                std::fs::File,
            ),
        }

        /// `None` without `XDG_RUNTIME_DIR` (the Compositor has nowhere to listen).
        fn open_window() -> Option<Opened> {
            open_window_with(false).map(|(o, _)| o)
        }

        /// For a drop onto an element: the element (100 × 100 at (−545, 0), pixels (45..145,
        /// 310..410), left of the window), the engine's grants table the Program mints into, and
        /// Content's ends of the rings with the Stage's grants, for a test that plays Content or
        /// runs it.
        struct Dropping {
            item: lince_wire::ItemId,
            table: engine::file_grants::FileGrants,
            content: lince_wire::ContentEnds,
            grants: lince_wire::ContentGrants,
            _data: tempfile::TempDir,
        }

        /// As [`open_window`]; with `dropping`, the Stage's extension is the Program's own (the
        /// Compositor inside `adding::Ext`, with its file grants) and an element lies beside the
        /// window.
        fn open_window_with(dropping: bool) -> Option<(Opened, Option<Dropping>)> {
            open_window_cfg(dropping, None)
        }

        /// As [`open_window_with`]; with `not_responding_after`, a pinged program has that long
        /// to answer.
        fn open_window_cfg(
            dropping: bool,
            not_responding_after: Option<Duration>,
        ) -> Option<(Opened, Option<Dropping>)> {
            open_window_full(dropping, not_responding_after, None)
        }

        /// As [`open_window_cfg`]; with `fonts`, the Stage's font database (the one a test gives
        /// the Content it runs).
        fn open_window_full(
            dropping: bool,
            not_responding_after: Option<Duration>,
            fonts: Option<std::sync::Arc<lince_stage::text::font::FontDb>>,
        ) -> Option<(Opened, Option<Dropping>)> {
            let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
                eprintln!("no XDG_RUNTIME_DIR: the Compositor has nowhere to listen; skipped");
                return None;
            };
            let (stage_ends, content, _dynamics) = lince_wire::channels().expect("rings");
            std::mem::forget(_dynamics);
            let output = HeadlessOutput {
                name: "N".into(),
                width: 1_280,
                height: 720,
                period_ns: 16_666_667,
                scale: 1.0,
                phase_offset_ns: 0,
            };
            let cfg = NullStageConfig {
                outputs: vec![output],
                fonts,
                ..NullStageConfig::default()
            };
            let places = Places::new([900.0, 600.0]);
            let (mut stage, socket, dropping) = if dropping {
                let data = tempfile::tempdir().expect("a data folder");
                let table =
                    engine::file_grants::FileGrants::with_data_folder(data.path().join("files"));
                let minted = table.clone();
                let (stage, grants, ((socket, windows), item)) =
                    spawn_null_with(cfg, stage_ends, move |stage| {
                        let ws = stage.add_workspace();
                        let view = stage.add_view(0, ws);
                        stage.set_camera(view, [0.0, 0.0], 1.0);
                        let item = stage
                            .add_item(
                                ws,
                                lince_stage::shell::placements::Pose::flat(-545.0, 0.0),
                                [50.0, 50.0, 0.0],
                                0xFF20_2020,
                                lince_stage::shell::placements::Authority::Authored,
                            )
                            .expect("an element");
                        let mut p =
                            Programs::new(stage, ws, places, false).expect("the Compositor starts");
                        if let Some(after) = not_responding_after {
                            p.set_not_responding_after(after);
                        }
                        let socket = (p.socket(), p.window_list());
                        let _ = p.file_grants().set(minted.clone());
                        let (mut ext, adder) =
                            crate::adding::Ext::new(Some(p), ws, lince_scene::Pid::NIL, None)
                                .expect("the extension");
                        let minter = crate::grants::Grants::spawn(adder, Box::new(|| {}), None)
                            .expect("the grants' thread");
                        minter.engine_ready(minted);
                        ext.set_grants(minter);
                        ((socket, item), ext)
                    })
                    .expect("the null Stage");
                (
                    stage,
                    (socket, windows),
                    Some(Dropping {
                        item,
                        table,
                        content,
                        grants,
                        _data: data,
                    }),
                )
            } else {
                std::mem::forget(content);
                let (stage, _grants, socket) = spawn_null_with(cfg, stage_ends, move |stage| {
                    let ws = stage.add_workspace();
                    let view = stage.add_view(0, ws);
                    stage.set_camera(view, [0.0, 0.0], 1.0);
                    let mut p =
                        Programs::new(stage, ws, places, false).expect("the Compositor starts");
                    if let Some(after) = not_responding_after {
                        p.set_not_responding_after(after);
                    }
                    ((p.socket(), p.window_list()), p)
                })
                .expect("the null Stage");
                (stage, socket, None)
            };
            let (socket, windows) = socket;
            let socket = socket.expect("a socket");
            let conn = Connection::from_socket(
                UnixStream::connect(std::path::Path::new(&runtime).join(&socket)).expect("connect"),
            )
            .expect("a connection");
            let mut queue = conn.new_event_queue();
            let qh = queue.handle();
            conn.display().get_registry(&qh, ());
            let mut p = Program::default();
            assert!(
                until(&mut queue, &mut p, |p| p.compositor.is_some()
                    && p.shm.is_some()
                    && p.wm_base.is_some()
                    && p.seat.is_some()),
                "globals"
            );
            let (Some(compositor), Some(wm_base), Some(shm), Some(seat)) = (
                p.compositor.clone(),
                p.wm_base.clone(),
                p.shm.clone(),
                p.seat.clone(),
            ) else {
                panic!("globals")
            };
            let surface = compositor.create_surface(&qh, ());
            let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg.get_toplevel(&qh, ());
            surface.commit();
            assert!(
                until(&mut queue, &mut p, |p| p.configure.is_some()),
                "a configure"
            );
            xdg.ack_configure(p.configure.unwrap_or_default());
            xdg.set_window_geometry(26, 23, 900, 600);
            let (w, h) = (952, 646);
            let file = tempfile::tempfile().expect("a pool file");
            file.set_len((w * h * 4) as u64).expect("pool size");
            let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
            let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, w, h);
            surface.commit();
            let pointer = seat.get_pointer(&qh, ());
            let rows = 1 + usize::from(dropping.is_some());
            let deadline = Instant::now() + Duration::from_secs(10);
            while stage.probe(0).is_none_or(|v| v.visible.len() < rows) && Instant::now() < deadline
            {
                let _ = queue.roundtrip(&mut p);
                std::thread::sleep(Duration::from_millis(10));
            }
            Some((
                Opened {
                    stage,
                    queue,
                    p,
                    qh,
                    surface,
                    pointer,
                    windows,
                    _keep: (xdg, toplevel, pool, buffer, file),
                },
                dropping,
            ))
        }

        #[test]
        fn a_press_reaches_the_surface_point_under_it() {
            let Some(Opened {
                mut stage,
                mut queue,
                mut p,
                ..
            }) = open_window()
            else {
                return;
            };
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| !p.pressed.is_empty()),
                "the press reached the program"
            );
            assert_eq!(p.pressed[0], (lince_wire::button::LEFT, (126.0, 73.0)));
            drop(queue);
            let _ = stage.stop();
        }

        /// Game input end to end (DS-39, the Compositor's I-04): a program that has the pointer and
        /// the keyboard locks the pointer; every device motion reaches it as relative motion while
        /// the cursor stays; moving the keyboard elsewhere frees the pointer, and the cursor moves
        /// again.
        #[test]
        fn a_game_locks_the_pointer_and_reads_relative_motion_until_the_keyboard_leaves() {
            let Some(Opened {
                mut stage,
                mut queue,
                mut p,
                qh,
                surface,
                pointer,
                _keep,
                ..
            }) = open_window()
            else {
                return;
            };
            let (Some(relative), Some(constraints)) =
                (p.relative_manager.clone(), p.constraints.clone())
            else {
                panic!("relative pointer and constraints offered")
            };
            let _relative = relative.get_relative_pointer(&pointer, &qh, ());
            let at = [290.0, 110.0];
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| !p.pressed.is_empty()),
                "the click reached the program"
            );
            let _lock = constraints.lock_pointer(
                &surface,
                &pointer,
                None,
                zwp_pointer_constraints_v1::Lifetime::Persistent,
                &qh,
                (),
            );
            assert!(
                until(&mut queue, &mut p, |p| p.locked == [true]),
                "the lock is active: {:?}",
                p.locked
            );
            let motions = p.motions;
            for k in 0..10 {
                let d = [5.0 + f64::from(k), -3.0];
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [600.0 + 5.0 * f64::from(k), 400.0],
                    kind: PointerCtl::Relative {
                        delta: d,
                        unaccel: [d[0] * 0.75, -2.0],
                    },
                });
            }
            assert!(
                until(&mut queue, &mut p, |p| p.relative.len() == 10),
                "every relative motion: {:?}",
                p.relative
            );
            assert_eq!(p.relative[0], (5.0, -3.0, 3.75, -2.0));
            assert_eq!(p.relative[9], (14.0, -3.0, 10.5, -2.0));
            assert_eq!(
                p.motions, motions,
                "the cursor stays: no motion under the lock"
            );
            let pressed = p.pressed.len();
            for _ in 0..3 {
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [291.0, 110.0],
                    kind: PointerCtl::Press {
                        button: lince_wire::button::LEFT,
                    },
                });
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [291.0, 110.0],
                    kind: PointerCtl::Release {
                        button: lince_wire::button::LEFT,
                    },
                });
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [291.0, 110.0],
                    kind: PointerCtl::Wheel { steps: [0.0, 1.0] },
                });
            }
            assert!(
                until(&mut queue, &mut p, |p| p.pressed.len() == pressed + 3),
                "the clicks reached the game: {:?}",
                p.pressed
            );
            assert_eq!(
                p.motions, motions,
                "no motion under the lock across clicks and the wheel"
            );
            assert_eq!(p.locked, [true], "the lock holds");
            stage.send(StageCtl::Focus { item: 7 });
            assert!(
                until(&mut queue, &mut p, |p| p.locked == [true, false]),
                "the lock ended: {:?}",
                p.locked
            );
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [300.0, 120.0],
                kind: PointerCtl::Relative {
                    delta: [10.0, 10.0],
                    unaccel: [10.0, 10.0],
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.motions > motions),
                "the cursor moves"
            );
            assert_eq!(p.at, Some((136.0, 83.0)));
            drop(queue);
            let _ = stage.stop();
        }

        /// A confinement keeps the cursor in its region, given in the program's surface and
        /// clamped by the Stage in the window's space.
        #[test]
        fn a_confined_pointer_stays_in_its_region() {
            let Some(Opened {
                mut stage,
                mut queue,
                mut p,
                qh,
                surface,
                pointer,
                _keep,
                ..
            }) = open_window()
            else {
                return;
            };
            let (Some(compositor), Some(constraints)) =
                (p.compositor.clone(), p.constraints.clone())
            else {
                panic!("constraints offered")
            };
            let at = [290.0, 110.0];
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| !p.pressed.is_empty()),
                "the click reached the program"
            );
            let region = compositor.create_region(&qh, ());
            region.add(100, 50, 200, 200);
            let _confine = constraints.confine_pointer(
                &surface,
                &pointer,
                Some(&region),
                zwp_pointer_constraints_v1::Lifetime::Persistent,
                &qh,
                (),
            );
            assert!(
                until(&mut queue, &mut p, |p| p.confined == [true]),
                "the confinement is active: {:?}",
                p.confined
            );
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [900.0, 600.0],
                kind: PointerCtl::Relative {
                    delta: [610.0, 490.0],
                    unaccel: [610.0, 490.0],
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.at.is_some_and(|a| a.0 > 200.0)),
                "the cursor moved to the edge: {:?}",
                p.at
            );
            assert_eq!(p.at, Some((299.5, 249.5)));
            drop(queue);
            let _ = stage.stop();
        }

        /// The pointer leaving a window for the canvas is the program's `leave` (DS-40), once.
        #[test]
        fn a_program_hears_the_pointer_leave_for_the_canvas() {
            let Some(Opened {
                mut stage,
                mut queue,
                mut p,
                ..
            }) = open_window()
            else {
                return;
            };
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Motion,
            });
            assert!(
                until(&mut queue, &mut p, |p| p.at.is_some()),
                "the pointer entered"
            );
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [100.0, 360.0],
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [90.0, 380.0],
                kind: PointerCtl::Motion,
            });
            assert!(
                until(&mut queue, &mut p, |p| p.leaves > 0),
                "the program heard the pointer leave"
            );
            assert!(queue.roundtrip(&mut p).is_ok());
            assert_eq!(p.leaves, 1, "once");
            drop(queue);
            let _ = stage.stop();
        }

        /// A program's drag goes through the Stage's drag mode (DS-14): released over the canvas,
        /// which takes text, the drop is read from the program on a worker and finished.
        #[test]
        fn a_programs_drag_drops_on_the_canvas() {
            let Some(Opened {
                mut stage,
                mut queue,
                mut p,
                qh,
                surface,
                _keep,
                ..
            }) = open_window()
            else {
                return;
            };
            let (Some(ddm), Some(seat)) = (p.ddm.clone(), p.seat.clone()) else {
                panic!("a data device manager")
            };
            let device = ddm.get_data_device(&seat, &qh, ());
            let at = [290.0, 110.0];
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.press_serial.is_some()),
                "the press reached the program"
            );
            let source = ddm.create_data_source(&qh, ());
            source.offer("text/plain;charset=utf-8".into());
            source.set_actions(wl_data_device_manager::DndAction::Copy);
            device.start_drag(
                Some(&source),
                &surface,
                None,
                p.press_serial.unwrap_or_default(),
            );
            assert!(queue.roundtrip(&mut p).is_ok());
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [100.0, 360.0],
                kind: PointerCtl::Motion,
            });
            assert!(
                until(&mut queue, &mut p, |p| p
                    .source_events
                    .iter()
                    .any(|e| e == "target:text/plain;charset=utf-8")),
                "the canvas accepts: {:?}",
                p.source_events
            );
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [100.0, 360.0],
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p
                    .source_events
                    .iter()
                    .any(|e| e == "finished")),
                "the drop was read and finished: {:?}",
                p.source_events
            );
            let order: Vec<&str> = p
                .source_events
                .iter()
                .map(String::as_str)
                .filter(|e| !e.starts_with("target"))
                .collect();
            assert_eq!(
                order,
                ["dropped", "send:text/plain;charset=utf-8", "finished"]
            );
            drop(queue);
            let _ = stage.stop();
        }

        /// The glue's window list (the workspace components' `Model::windows`, DS-48): the shown window
        /// with its number until its program names it, then with its title; empty once it goes.
        #[test]
        fn the_window_list_follows_titles_and_unmapping() {
            let Some(Opened {
                stage,
                mut queue,
                mut p,
                surface,
                windows,
                _keep,
                ..
            }) = open_window()
            else {
                return;
            };
            let (tx, rx) = std::sync::mpsc::channel();
            windows.connect(Box::new(move |list| {
                let _ = tx.send(list.iter().map(|(_, t)| t.to_string()).collect::<Vec<_>>());
            }));
            let mut heard = |want: &dyn Fn(&[String]) -> bool| {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut last = Vec::new();
                while Instant::now() < deadline {
                    let _ = queue.roundtrip(&mut p);
                    while let Ok(l) = rx.try_recv() {
                        last = l;
                    }
                    if want(&last) {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                eprintln!("heard {last:?}");
                false
            };
            assert!(
                heard(&|l| l.len() == 1 && l[0].starts_with("Window ")),
                "the shown window, by its number"
            );
            let (xdg, toplevel, ..) = &_keep;
            toplevel.set_title("Notes".into());
            surface.commit();
            assert!(heard(&|l| l == ["Notes"]), "named by its program");
            toplevel.destroy();
            xdg.destroy();
            assert!(heard(&|l| l.is_empty()), "gone once its program closes it");
            drop(queue);
            let _ = stage.stop();
        }

        /// New windows go where the user looks (P-45), on the null Stage with a real Wayland
        /// program: two workspaces, Graph shown with its view centred at (3,000, 2,000) and Notes
        /// with a saved Program placement of app id `lince.places` at (300, 100), 400 × 300. A
        /// window without a saved placement opens at the shown view's centre, configured 900 ×
        /// 600: a press on pixel (290, 110) reaches its surface's (126, 73). Once Notes is shown,
        /// a window of `lince.places` opens at that saved placement, configured to its size: pixel
        /// (590, 210) is its box's (100, 50); Graph's window is not on Notes. After moving the
        /// pointer to the external monitor, the next window opens there on a separate canvas.
        #[test]
        fn a_new_window_opens_at_the_shown_view_or_its_saved_place() {
            use lince_stage::shell::workspaces::WorkspacesCtl;
            let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
                eprintln!("no XDG_RUNTIME_DIR: the Compositor has nowhere to listen; skipped");
                return;
            };
            let (stage_ends, content, dynamics) = lince_wire::channels().expect("rings");
            std::mem::forget(content);
            std::mem::forget(dynamics);
            let output = HeadlessOutput {
                name: "N".into(),
                width: 1_280,
                height: 720,
                period_ns: 16_666_667,
                scale: 1.0,
                phase_offset_ns: 0,
            };
            let cfg = NullStageConfig {
                outputs: vec![output, HeadlessOutput::reference_e()],
                ..NullStageConfig::default()
            };
            let pid = lince_scene::Pid::generate();
            let (mut stage, _grants, (socket, notes)) =
                spawn_null_with(cfg, stage_ends, move |stage| {
                    let graph = crate::window::start_canvas(stage, [3_000.0, 2_000.0], 1.0);
                    let external = stage.add_workspace();
                    stage.set_workspace_camera(external, [-2_000.0, 500.0], 1.0);
                    assert!(stage.set_view_workspace(stage.canvas_view(1).unwrap(), external));
                    let notes = stage.add_workspace();
                    stage.set_workspace_camera(notes, [0.0, 0.0], 1.0);
                    let mut places = Places::new([900.0, 600.0]);
                    places.set_saved(
                        notes,
                        vec![(
                            "lince.places".into(),
                            [300.0, 100.0],
                            [400.0, 300.0],
                            pid,
                            lince_scene::PlacementFlags::default(),
                        )],
                    );
                    let p =
                        Programs::new(stage, graph, places, false).expect("the Compositor starts");
                    ((p.socket().expect("a socket"), notes), p)
                })
                .expect("the null Stage");
            let conn = Connection::from_socket(
                UnixStream::connect(std::path::Path::new(&runtime).join(&socket)).expect("connect"),
            )
            .expect("a connection");
            let mut queue = conn.new_event_queue();
            let qh = queue.handle();
            conn.display().get_registry(&qh, ());
            let mut p = Program::default();
            assert!(
                until(&mut queue, &mut p, |p| p.compositor.is_some()
                    && p.shm.is_some()
                    && p.wm_base.is_some()
                    && p.seat.is_some()),
                "globals"
            );
            let (Some(compositor), Some(wm_base), Some(shm), Some(seat)) = (
                p.compositor.clone(),
                p.wm_base.clone(),
                p.shm.clone(),
                p.seat.clone(),
            ) else {
                panic!("globals")
            };
            let open = |queue: &mut EventQueue<Program>,
                        p: &mut Program,
                        stage: &mut StageHandle,
                        app_id: Option<&str>,
                        view: u32| {
                let surface = compositor.create_surface(&qh, ());
                let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
                let toplevel = xdg.get_toplevel(&qh, ());
                if let Some(a) = app_id {
                    toplevel.set_app_id(a.into());
                }
                p.configure = None;
                surface.commit();
                assert!(until(queue, p, |p| p.configure.is_some()), "a configure");
                xdg.ack_configure(p.configure.unwrap_or_default());
                xdg.set_window_geometry(26, 23, 900, 600);
                let (w, h) = (952, 646);
                let file = tempfile::tempfile().expect("a pool file");
                file.set_len((w * h * 4) as u64).expect("pool size");
                let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
                let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
                surface.attach(Some(&buffer), 0, 0);
                surface.damage_buffer(0, 0, w, h);
                surface.commit();
                let deadline = Instant::now() + Duration::from_secs(10);
                while stage.probe(view).is_none_or(|v| v.visible.is_empty())
                    && Instant::now() < deadline
                {
                    let _ = queue.roundtrip(p);
                    std::thread::sleep(Duration::from_millis(10));
                }
                (surface, xdg, toplevel, pool, buffer, file)
            };
            let press = |queue: &mut EventQueue<Program>,
                         p: &mut Program,
                         stage: &mut StageHandle,
                         output: u8,
                         at: [f64; 2]| {
                let n = p.pressed.len();
                let deadline = Instant::now() + Duration::from_secs(10);
                p.at = None;
                while p.at.is_none() && Instant::now() < deadline {
                    stage.send(StageCtl::Pointer {
                        output,
                        pos: at,
                        kind: PointerCtl::Motion,
                    });
                    let _ = queue.roundtrip(p);
                    std::thread::sleep(Duration::from_millis(20));
                    let _ = queue.roundtrip(p);
                }
                stage.send(StageCtl::Pointer {
                    output,
                    pos: at,
                    kind: PointerCtl::Press {
                        button: lince_wire::button::LEFT,
                    },
                });
                stage.send(StageCtl::Pointer {
                    output,
                    pos: at,
                    kind: PointerCtl::Release {
                        button: lince_wire::button::LEFT,
                    },
                });
                assert!(
                    until(queue, p, |p| p.pressed.len() > n),
                    "the press at {at:?} reached a window"
                );
                p.pressed[n]
            };
            // Ask for the external monitor before mapping, with the pointer still on N.
            assert_eq!(p.outputs.len(), 2);
            let surface = compositor.create_surface(&qh, ());
            let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
            let top = xdg.get_toplevel(&qh, ());
            top.set_fullscreen(Some(&p.outputs[1]));
            surface.commit();
            assert!(until(&mut queue, &mut p, |p| p.configure.is_some()));
            assert_eq!(p.sizes.last(), Some(&(1920, 1080)));
            top.destroy();
            xdg.destroy();
            surface.destroy();

            let _first = open(&mut queue, &mut p, &mut stage, None, 0);
            let _pointer = seat.get_pointer(&qh, ());
            assert_eq!(
                p.sizes.last(),
                Some(&(900, 600)),
                "the size of a window without a saved placement"
            );
            assert_eq!(
                press(&mut queue, &mut p, &mut stage, 0, [290.0, 110.0]),
                (lince_wire::button::LEFT, (126.0, 73.0)),
                "centred on the view"
            );
            stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
                view: 0,
                workspace: notes,
            }));
            let deadline = Instant::now() + Duration::from_secs(10);
            while stage
                .probe(0)
                .is_none_or(|v| !v.visible.is_empty() || v.centre != [0.0, 0.0])
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                stage.probe(0).map(|v| (v.visible.len(), v.centre)),
                Some((0, [0.0, 0.0])),
                "Notes shown, Graph's window not on it"
            );
            const ACTIVATED: u32 = 4;
            assert!(
                until(&mut queue, &mut p, |p| p
                    .states
                    .last()
                    .is_some_and(|s| !s.contains(&ACTIVATED))),
                "Graph's window is told it is not active: {:?}",
                p.states.last()
            );
            assert_eq!(p.sizes.last(), Some(&(900, 600)), "with the size it has");
            let sizes = p.sizes.len();
            let _second = open(&mut queue, &mut p, &mut stage, Some("lince.places"), 0);
            assert_eq!(
                p.sizes.get(sizes),
                Some(&(400, 300)),
                "configured to its saved size"
            );
            assert_eq!(
                press(&mut queue, &mut p, &mut stage, 0, [590.0, 210.0]),
                (lince_wire::button::LEFT, (126.0, 73.0)),
                "at its saved placement"
            );
            stage.send(StageCtl::Pointer {
                output: 1,
                pos: [960.0, 540.0],
                kind: PointerCtl::Motion,
            });
            assert_eq!(stage.probe(1).map(|v| v.centre), Some([-2_000.0, 500.0]));
            let _third = open(&mut queue, &mut p, &mut stage, None, 1);
            assert_eq!(
                press(&mut queue, &mut p, &mut stage, 1, [610.0, 290.0]),
                (lince_wire::button::LEFT, (126.0, 73.0)),
                "centred on the external display, receiving its input"
            );
            assert_eq!(stage.probe(0).map(|v| v.visible.len()), Some(1));
            drop(queue);
            let _ = stage.stop();
        }

        /// Files dragged from a program and released over an element, off every window, are
        /// granted to that element for reading (`05u` #40, P-38): the glue reads the URI list, the
        /// Program mints read-only grants (`Origin::Dropped`) on its grants thread, and Content
        /// hears `UiEvent::FileGranted` for the element; no path reaches it.
        #[test]
        fn files_dropped_on_an_element_are_granted_to_it_for_reading() {
            use engine::file_grants::{GrantToken, Mode, Origin};
            use lince_wire::files::{FileMode, FileScope};
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    qh,
                    surface,
                    _keep,
                    ..
                },
                Some(mut d),
            )) = open_window_with(true)
            else {
                return;
            };
            let dir = tempfile::tempdir().expect("a folder");
            let file = dir.path().join("a note.md");
            std::fs::write(&file, b"# hi").expect("a file");
            let canonical = file.canonicalize().expect("canonical");
            p.send_bytes = Some(
                format!(
                    "# dragged\r\nfile://{}\r\nhttps://example.com/x\r\n",
                    canonical.display().to_string().replace(' ', "%20")
                )
                .into_bytes(),
            );
            let (Some(ddm), Some(seat)) = (p.ddm.clone(), p.seat.clone()) else {
                panic!("a data device manager")
            };
            let device = ddm.get_data_device(&seat, &qh, ());
            let at = [290.0, 110.0];
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.press_serial.is_some()),
                "the press reached the program"
            );
            let source = ddm.create_data_source(&qh, ());
            source.offer("text/uri-list".into());
            source.set_actions(wl_data_device_manager::DndAction::Copy);
            device.start_drag(
                Some(&source),
                &surface,
                None,
                p.press_serial.unwrap_or_default(),
            );
            assert!(queue.roundtrip(&mut p).is_ok());
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [95.0, 360.0],
                kind: PointerCtl::Motion,
            });
            assert!(
                until(&mut queue, &mut p, |p| p
                    .source_events
                    .iter()
                    .any(|e| e == "target:text/uri-list")),
                "the canvas accepts: {:?}",
                p.source_events
            );
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [95.0, 360.0],
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p
                    .source_events
                    .iter()
                    .any(|e| e == "finished")),
                "the drop was read and finished: {:?}",
                p.source_events
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut granted = None;
            while granted.is_none() && Instant::now() < deadline {
                while let Some(ev) = d.content.ui_rx.recv() {
                    if let lince_wire::UiEvent::FileGranted { item, grants } = ev {
                        granted = Some((item, grants));
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let (item, grants) = granted.expect("the element hears its grant");
            assert_eq!(item, d.item, "granted to the element under the release");
            assert_eq!(
                grants.len(),
                1,
                "the file alone: neither the comment nor the web address"
            );
            let g = &grants[0];
            assert_eq!(
                (&*g.name, g.mode, g.scope),
                ("a note.md", FileMode::Read, FileScope::File)
            );
            assert!(
                !g.source.contains("note"),
                "a source says nothing of where the file is"
            );
            let token = GrantToken::parse(g.source.strip_prefix("file:").expect("a file source"))
                .expect("a token");
            let grant = d.table.grant(token).expect("in the engine's table");
            assert_eq!(
                (grant.path, grant.mode, grant.origin, grant.kept),
                (canonical, Mode::Read, Origin::Dropped, false)
            );
            drop(queue);
            let _ = stage.stop();
        }

        /// A granted file dragged out of a card into a program (DS-43, X-09, P-39), end to end:
        /// the card's press becomes Content's `DragOut` of the file's grant; over the window the
        /// program is offered a URI list and accepts it; dropped there, it reads the granted
        /// file's `file://` URI, written by the glue's worker, and then the file; Content hears
        /// that the program kept a copy (`DragOutFinished`, DS-65).
        #[test]
        fn a_granted_file_dragged_out_of_a_card_drops_into_a_program() {
            use engine::file_grants::{Mode, Origin, Scope};
            use lince_wire::{
                CursorShape, DragActions, DragBytes, DragData, HitMap, HitRegion, ItemUpdate,
                NodeRef, PointerKind, ShellRequest, Txn, UiEvent, hit_flags,
            };
            use std::sync::Arc;
            use std::sync::atomic::Ordering;
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    qh,
                    _keep,
                    ..
                },
                Some(mut d),
            )) = open_window_with(true)
            else {
                return;
            };
            let dir = tempfile::tempdir().expect("a folder");
            let file = dir.path().join("a note.md");
            std::fs::write(&file, b"# a granted note").expect("a file");
            let token = d
                .table
                .mint(&file, Mode::Read, Scope::File, Origin::Picked, false)
                .expect("a grant");
            let (Some(ddm), Some(seat)) = (p.ddm.clone(), p.seat.clone()) else {
                panic!("a data device manager")
            };
            let _device = ddm.get_data_device(&seat, &qh, ());
            assert!(queue.roundtrip(&mut p).is_ok());
            let send = |content: &mut lince_wire::ContentEnds, turn: u64, f: &dyn Fn(&mut Txn)| {
                let mut txn = Box::new(Txn {
                    turn,
                    ..Default::default()
                });
                f(&mut txn);
                content.txn_tx.send(txn);
                content.txn_tx.flush();
            };
            let item = d.item;
            let map = Arc::new(HitMap::new(vec![HitRegion::rect(
                [0.0, 0.0, 100.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            )]));
            send(&mut d.content, 1, &|t| {
                t.items.push(ItemUpdate {
                    item,
                    hit: Some(Arc::clone(&map)),
                    ..Default::default()
                })
            });
            let patience = Duration::from_secs(30);
            let deadline = Instant::now() + patience;
            let mut shown = false;
            while !shown && Instant::now() < deadline {
                stage.send(StageCtl::Redraw { output: 0 });
                let (tx, rx) = std::sync::mpsc::channel();
                stage.send(StageCtl::HitProbe { item, reply: tx });
                shown = rx
                    .recv_timeout(patience)
                    .is_ok_and(|h| !h.maps.is_empty() && h.flipped_turn.iter().all(|&t| t >= 1));
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(shown, "the drag region reached the screen");
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [95.0, 360.0],
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            let deadline = Instant::now() + patience;
            let mut pressed = None;
            while pressed.is_none() && Instant::now() < deadline {
                while let Some(e) = d.content.ui_rx.recv() {
                    if let UiEvent::Pointer {
                        item: on,
                        node,
                        kind: PointerKind::Press { .. },
                        ..
                    } = e
                        && on == item
                    {
                        pressed = Some(node);
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(
                pressed,
                Some(NodeRef(1)),
                "the press reached Content on the drag region"
            );
            let offer = vec![DragData {
                mime: "text/uri-list".into(),
                data: DragBytes::Grant(token.source("").into()),
            }];
            send(&mut d.content, 2, &|t| {
                t.shell.push(ShellRequest::DragOut {
                    item,
                    node: NodeRef(1),
                    offer: offer.clone(),
                    actions: DragActions {
                        copy: true,
                        move_: false,
                    },
                })
            });
            let deadline = Instant::now() + patience;
            while stage.status.txns.load(Ordering::Relaxed) < 2 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            let deadline = Instant::now() + patience;
            let mut x = 280.0;
            while p.dnd.is_none() && Instant::now() < deadline {
                x = if x == 280.0 { 290.0 } else { 280.0 };
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [x, 110.0],
                    kind: PointerCtl::Motion,
                });
                let _ = queue.roundtrip(&mut p);
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(p.dnd.is_some(), "the drag entered the program");
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Motion,
            });
            assert_eq!(p.offered, ["text/uri-list"]);
            let (serial, offer) = p.dnd.clone().expect("an offer");
            offer.accept(serial, Some("text/uri-list".into()));
            offer.set_actions(
                wl_data_device_manager::DndAction::Copy,
                wl_data_device_manager::DndAction::Copy,
            );
            assert!(queue.roundtrip(&mut p).is_ok());
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.dnd_dropped),
                "dropped on the program"
            );
            let (mut read, write) = std::io::pipe().expect("a pipe");
            offer.receive("text/uri-list".into(), write.as_fd());
            assert!(queue.roundtrip(&mut p).is_ok());
            drop(write);
            let mut uri = String::new();
            std::io::Read::read_to_string(&mut read, &mut uri).expect("the URI list");
            let canonical = file.canonicalize().expect("canonical");
            assert_eq!(
                uri,
                format!(
                    "file://{}\r\n",
                    canonical.display().to_string().replace(' ', "%20")
                )
            );
            let path = uri
                .trim_end()
                .strip_prefix("file://")
                .expect("a file URI")
                .replace("%20", " ");
            assert_eq!(
                std::fs::read(&path).expect("the granted file"),
                b"# a granted note"
            );
            offer.finish();
            assert!(queue.roundtrip(&mut p).is_ok());
            let deadline = Instant::now() + Duration::from_secs(10);
            let (mut finished, mut on_canvas) = (None, false);
            while finished.is_none() && Instant::now() < deadline {
                while let Some(e) = d.content.ui_rx.recv() {
                    match e {
                        UiEvent::DragOutFinished { item: of, action } => {
                            finished = Some((of, action))
                        }
                        UiEvent::DragOutEnded { .. } => on_canvas = true,
                        _ => {}
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(
                finished,
                Some((item, Some(lince_wire::DropAction::Copy))),
                "the program kept a copy"
            );
            assert!(!on_canvas, "a drop on a program is no drop on the canvas");
            drop(queue);
            let _ = stage.stop();
        }

        /// Native content moved into a program, end to end (the Compositor's X-09 and G-06,
        /// shell's DS-65, Content's C-114): a field's selected text dragged out of an element on
        /// the canvas into a program window, which takes it as a move — it reads the text and
        /// finishes with the move action — and Content, told of the move, removes the text from
        /// the field. The real Stage on its null host, the Program's extension with the
        /// Compositor, real Content and a real Wayland program.
        #[test]
        fn a_fields_text_moved_into_a_program_leaves_the_field() {
            use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
            use lince_content::world::{FieldBinding, World};
            use lince_wire::{Kind, Mods};
            use std::cell::Cell;
            use std::rc::Rc;
            const TEXT: &str = "text/plain;charset=utf-8";
            let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    qh,
                    _keep,
                    ..
                },
                Some(d),
            )) = open_window_full(true, None, Some(std::sync::Arc::clone(&fonts)))
            else {
                return;
            };
            let Dropping {
                item,
                content: ends,
                grants,
                _data,
                ..
            } = d;
            let (Some(ddm), Some(seat)) = (p.ddm.clone(), p.seat.clone()) else {
                panic!("a data device manager")
            };
            let _device = ddm.get_data_device(&seat, &qh, ());
            assert!(queue.roundtrip(&mut p).is_ok());
            let content = std::thread::spawn(move || {
                let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
                let field = Rc::new(Cell::new(None));
                let made = Rc::clone(&field);
                c.w.add_item(
                    item,
                    "Note",
                    Rc::new(move |w: &mut World, _, root| {
                        let ink = TextStyle {
                            face: 0,
                            size: 14.0,
                            line_height: 1.3,
                            colour: rgba(20, 22, 28, 255),
                        };
                        let f = w.field(
                            root,
                            LayoutStyle::default()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fixed(30.0)),
                            Visual::NONE,
                            ink,
                            FieldBinding::Local,
                            false,
                        );
                        w.set_field_text(f, "Buy milk");
                        made.set(Some(f));
                    }),
                );
                let c = c.run(ends, None);
                field
                    .get()
                    .and_then(|f| c.w.field_text(f).map(str::to_string))
            });
            let glyphs = |stage: &mut StageHandle| {
                stage.probe(0).map_or(0, |v| {
                    v.prims
                        .iter()
                        .filter(|p| p.kind_bits() == Kind::Glyph as u32)
                        .count()
                })
            };
            let patience = Duration::from_secs(30);
            let deadline = Instant::now() + patience;
            while glyphs(&mut stage) == 0 && Instant::now() < deadline {
                stage.send(StageCtl::Redraw { output: 0 });
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                glyphs(&mut stage) > 0,
                "the field's text reached the screen"
            );
            let on_text = [65.0, 325.0];
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: on_text,
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: on_text,
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: on_text,
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            std::thread::sleep(Duration::from_millis(300));
            for pressed in [true, false] {
                stage.send(StageCtl::KeyEvent {
                    keysym: 0x61,
                    code: 30,
                    pressed,
                    repeat: false,
                    mods: Mods(Mods::CTRL),
                    text: None,
                    t_dev: lince_wire::now_ns(),
                });
            }
            std::thread::sleep(Duration::from_millis(300));
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: on_text,
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            for k in 1..=4 {
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [on_text[0] + 3.0 * f64::from(k), on_text[1]],
                    kind: PointerCtl::Motion,
                });
            }
            let deadline = Instant::now() + patience;
            let mut x = 280.0;
            while p.dnd.is_none() && Instant::now() < deadline {
                x = if x == 280.0 { 290.0 } else { 280.0 };
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: [x, 110.0],
                    kind: PointerCtl::Motion,
                });
                let _ = queue.roundtrip(&mut p);
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(p.dnd.is_some(), "the drag entered the program");
            assert_eq!(p.offered, [TEXT]);
            let (serial, offer) = p.dnd.clone().expect("an offer");
            offer.accept(serial, Some(TEXT.into()));
            offer.set_actions(
                wl_data_device_manager::DndAction::Move,
                wl_data_device_manager::DndAction::Move,
            );
            assert!(queue.roundtrip(&mut p).is_ok());
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.dnd_dropped),
                "dropped on the program"
            );
            let (mut read, write) = std::io::pipe().expect("a pipe");
            offer.receive(TEXT.into(), write.as_fd());
            assert!(queue.roundtrip(&mut p).is_ok());
            drop(write);
            let mut text = String::new();
            std::io::Read::read_to_string(&mut read, &mut text).expect("the text");
            assert_eq!(text, "Buy milk");
            offer.finish();
            assert!(queue.roundtrip(&mut p).is_ok());
            let deadline = Instant::now() + patience;
            while glyphs(&mut stage) > 0 && Instant::now() < deadline {
                stage.send(StageCtl::Redraw { output: 0 });
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(queue);
            let _ = stage.stop();
            assert_eq!(
                content.join().expect("Content stops"),
                Some(String::new()),
                "the field gave its text away"
            );
        }

        /// Copy and paste between native content and a program, both ways and for both
        /// selections (stage DS-90): the real Stage on its null host, the Program's extension with
        /// the Compositor, and a real Wayland program; the test plays Content. What native content
        /// copied and selected is offered to the program that takes the keyboard, which pastes
        /// both — Content is asked for the data, a worker of the Stage writes the program's pipes.
        /// What the program then copies and selects is pasted into the element: the glue's worker
        /// reads the program's pipes and the pastes are answered with what the program wrote. When
        /// native content copies again, the program's source is cancelled.
        #[test]
        fn native_content_and_a_program_paste_from_each_other() {
            use lince_wire::{ContentEnds, ShellRequest, Txn, UiEvent};
            use std::sync::Arc;
            const TEXT: &str = "text/plain;charset=utf-8";
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    qh,
                    _keep,
                    ..
                },
                Some(mut d),
            )) = open_window_with(true)
            else {
                return;
            };
            let (Some(ddm), Some(seat), Some(pm)) =
                (p.ddm.clone(), p.seat.clone(), p.primary_manager.clone())
            else {
                panic!("the data device managers")
            };
            let device = ddm.get_data_device(&seat, &qh, ());
            let primary = pm.get_device(&seat, &qh, ());
            assert!(queue.roundtrip(&mut p).is_ok());
            let item = d.item;
            let patience = Duration::from_secs(30);
            let mut turn = 0;
            let mut send = |content: &mut ContentEnds, req: ShellRequest| {
                turn += 1;
                content.txn_tx.send(Box::new(Txn {
                    turn,
                    shell: vec![req],
                    ..Default::default()
                }));
                content.txn_tx.flush();
            };
            let answer = |content: &mut ContentEnds,
                          send: &mut dyn FnMut(&mut ContentEnds, ShellRequest),
                          id: u32,
                          data: &[u8]| {
                let deadline = Instant::now() + patience;
                loop {
                    while let Some(e) = content.ui_rx.recv() {
                        if let UiEvent::SelectionRequest { id: asked, mime } = e {
                            assert_eq!(
                                (asked, &*mime),
                                (id, TEXT),
                                "Content is asked for that selection as text"
                            );
                            send(
                                content,
                                ShellRequest::SelectionData {
                                    id,
                                    mime,
                                    data: Arc::from(data),
                                },
                            );
                            return;
                        }
                    }
                    assert!(
                        Instant::now() < deadline,
                        "Content is asked for selection {id}"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            send(
                &mut d.content,
                ShellRequest::SetSelection {
                    id: 1,
                    mimes: vec![TEXT.into()],
                },
            );
            send(
                &mut d.content,
                ShellRequest::SetPrimary {
                    id: 2,
                    mimes: vec![TEXT.into()],
                },
            );
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [290.0, 110.0],
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.selection.is_some()
                    && p.primary.is_some()),
                "the program is offered the clipboard and the primary selection"
            );
            assert_eq!(
                (p.offered.clone(), p.primary_offered.clone()),
                (vec![TEXT.to_string()], vec![TEXT.to_string()])
            );
            let (mut read, write) = std::io::pipe().expect("a pipe");
            p.selection
                .clone()
                .expect("the clipboard's offer")
                .receive(TEXT.into(), write.as_fd());
            assert!(queue.roundtrip(&mut p).is_ok());
            drop(write);
            answer(&mut d.content, &mut send, 1, b"Buy milk");
            let mut text = String::new();
            std::io::Read::read_to_string(&mut read, &mut text).expect("the clipboard's text");
            assert_eq!(text, "Buy milk");
            let (mut read, write) = std::io::pipe().expect("a pipe");
            p.primary
                .clone()
                .expect("the primary selection's offer")
                .receive(TEXT.into(), write.as_fd());
            assert!(queue.roundtrip(&mut p).is_ok());
            drop(write);
            answer(&mut d.content, &mut send, 2, b"milk");
            let mut text = String::new();
            std::io::Read::read_to_string(&mut read, &mut text).expect("the selected text");
            assert_eq!(text, "milk");
            let serial = p.press_serial.expect("the click's serial");
            p.send_bytes = Some(b"copied in a program".to_vec());
            let source = ddm.create_data_source(&qh, ());
            source.offer(TEXT.into());
            device.set_selection(Some(&source), serial);
            let selected = pm.create_source(&qh, ());
            selected.offer(TEXT.into());
            primary.set_selection(Some(&selected), serial);
            assert!(queue.roundtrip(&mut p).is_ok());
            let pasted =
                |d: &mut Dropping, queue: &mut EventQueue<Program>, p: &mut Program, seq: u64| {
                    let deadline = Instant::now() + patience;
                    loop {
                        let _ = queue.roundtrip(p);
                        while let Some(e) = d.content.ui_rx.recv() {
                            if let UiEvent::Paste {
                                seq: of,
                                item: on,
                                mime,
                                data,
                            } = e
                            {
                                assert_eq!((of, on), (seq, item));
                                return (mime.to_string(), data.to_vec());
                            }
                        }
                        assert!(Instant::now() < deadline, "paste {seq} is answered");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                };
            send(
                &mut d.content,
                ShellRequest::Paste {
                    item,
                    seq: 77,
                    mimes: Vec::new(),
                },
            );
            assert_eq!(
                pasted(&mut d, &mut queue, &mut p, 77),
                (TEXT.to_string(), b"copied in a program".to_vec())
            );
            send(
                &mut d.content,
                ShellRequest::PastePrimary {
                    item,
                    seq: 78,
                    mimes: vec!["image/png".into(), TEXT.into()],
                },
            );
            assert_eq!(
                pasted(&mut d, &mut queue, &mut p, 78),
                (TEXT.to_string(), b"selected in a program".to_vec())
            );
            assert!(
                p.source_events.iter().any(|e| e == &format!("send:{TEXT}"))
                    && p.source_events
                        .iter()
                        .any(|e| e == &format!("primary-send:{TEXT}")),
                "{:?}",
                p.source_events
            );
            send(
                &mut d.content,
                ShellRequest::Paste {
                    item,
                    seq: 79,
                    mimes: vec!["image/png".into()],
                },
            );
            assert_eq!(
                pasted(&mut d, &mut queue, &mut p, 79),
                (String::new(), Vec::new())
            );
            send(
                &mut d.content,
                ShellRequest::SetSelection {
                    id: 3,
                    mimes: vec![TEXT.into()],
                },
            );
            assert!(
                until(&mut queue, &mut p, |p| p
                    .source_events
                    .iter()
                    .any(|e| e == "cancelled")),
                "the program's copy is replaced: {:?}",
                p.source_events
            );
            drop(queue);
            let _ = stage.stop();
        }

        /// Copy and paste through the whole program (stage DS-90): the real Stage on its null
        /// host, the Program's extension with the Compositor, real Content with a field, and a
        /// real Wayland program. Ctrl+C in the field puts its text on the clipboard and the
        /// program, given the keyboard, pastes it; the program then copies, and Ctrl+V in the
        /// field replaces its text with what the program copied.
        #[test]
        fn a_field_and_a_program_copy_and_paste_each_others_text() {
            use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
            use lince_content::world::{FieldBinding, World};
            use lince_wire::{Kind, Mods};
            use std::cell::Cell;
            use std::rc::Rc;
            const TEXT: &str = "text/plain;charset=utf-8";
            let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    qh,
                    _keep,
                    ..
                },
                Some(d),
            )) = open_window_full(true, None, Some(std::sync::Arc::clone(&fonts)))
            else {
                return;
            };
            let Dropping {
                item,
                content: ends,
                grants,
                _data,
                ..
            } = d;
            let (Some(ddm), Some(seat)) = (p.ddm.clone(), p.seat.clone()) else {
                panic!("a data device manager")
            };
            let device = ddm.get_data_device(&seat, &qh, ());
            assert!(queue.roundtrip(&mut p).is_ok());
            let content = std::thread::spawn(move || {
                let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
                let field = Rc::new(Cell::new(None));
                let made = Rc::clone(&field);
                c.w.add_item(
                    item,
                    "Note",
                    Rc::new(move |w: &mut World, _, root| {
                        let ink = TextStyle {
                            face: 0,
                            size: 14.0,
                            line_height: 1.3,
                            colour: rgba(20, 22, 28, 255),
                        };
                        let f = w.field(
                            root,
                            LayoutStyle::default()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fixed(30.0)),
                            Visual::NONE,
                            ink,
                            FieldBinding::Local,
                            false,
                        );
                        w.set_field_text(f, "Buy milk");
                        made.set(Some(f));
                    }),
                );
                let c = c.run(ends, None);
                field
                    .get()
                    .and_then(|f| c.w.field_text(f).map(str::to_string))
            });
            let glyphs = |stage: &mut StageHandle| {
                stage.probe(0).map_or(0, |v| {
                    v.prims
                        .iter()
                        .filter(|p| p.kind_bits() == Kind::Glyph as u32)
                        .count()
                })
            };
            let patience = Duration::from_secs(30);
            let probe = |stage: &mut StageHandle| {
                let (tx, rx) = std::sync::mpsc::channel();
                stage.send(StageCtl::HitProbe { item, reply: tx });
                rx.recv_timeout(patience).expect("the Stage answers")
            };
            let deadline = Instant::now() + patience;
            loop {
                stage.send(StageCtl::Redraw { output: 0 });
                let h = probe(&mut stage);
                let mapped = h.maps.first().is_some_and(|(turn, map)| {
                    !map.is_empty()
                        && h.flipped_turn
                            .first()
                            .is_some_and(|flipped| flipped >= turn)
                });
                if mapped && glyphs(&mut stage) > 0 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the field and its hit map reached the screen"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            let before = glyphs(&mut stage);
            let settled = |stage: &mut StageHandle, on_item: bool| {
                let deadline = Instant::now() + patience;
                loop {
                    let h = probe(stage);
                    if h.in_flight == 0 && h.held == 0 && (!on_item || h.focus_item == Some(item)) {
                        return true;
                    }
                    if Instant::now() >= deadline {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            let click = |stage: &mut StageHandle, at: [f64; 2]| {
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: at,
                    kind: PointerCtl::Motion,
                });
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: at,
                    kind: PointerCtl::Press {
                        button: lince_wire::button::LEFT,
                    },
                });
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: at,
                    kind: PointerCtl::Release {
                        button: lince_wire::button::LEFT,
                    },
                });
            };
            let chord = |stage: &mut StageHandle, keysym: u32, code: u32| {
                for pressed in [true, false] {
                    stage.send(StageCtl::KeyEvent {
                        keysym,
                        code,
                        pressed,
                        repeat: false,
                        mods: Mods(Mods::CTRL),
                        text: None,
                        t_dev: lince_wire::now_ns(),
                    });
                }
            };
            let (on_text, on_window) = ([65.0, 325.0], [290.0, 110.0]);
            click(&mut stage, on_text);
            assert!(settled(&mut stage, true), "the field has the keyboard");
            chord(&mut stage, 0x61, 30);
            chord(&mut stage, 0x63, 46);
            assert!(settled(&mut stage, true), "Content handled the copy");
            click(&mut stage, on_window);
            assert!(
                until(&mut queue, &mut p, |p| p.selection.is_some()),
                "the program is offered the field's copy"
            );
            assert_eq!(p.offered, [TEXT]);
            let (mut read, write) = std::io::pipe().expect("a pipe");
            p.selection
                .clone()
                .expect("the clipboard's offer")
                .receive(TEXT.into(), write.as_fd());
            assert!(queue.roundtrip(&mut p).is_ok());
            drop(write);
            let mut text = String::new();
            std::io::Read::read_to_string(&mut read, &mut text).expect("the field's text");
            assert_eq!(text, "Buy milk");
            p.send_bytes = Some(b"Feed the cat".to_vec());
            let source = ddm.create_data_source(&qh, ());
            source.offer(TEXT.into());
            device.set_selection(Some(&source), p.press_serial.expect("the click's serial"));
            assert!(queue.roundtrip(&mut p).is_ok());
            click(&mut stage, on_text);
            assert!(
                settled(&mut stage, true),
                "the field has the keyboard again"
            );
            chord(&mut stage, 0x61, 30);
            chord(&mut stage, 0x76, 47);
            let deadline = Instant::now() + patience;
            while (glyphs(&mut stage) == before
                || !p.source_events.iter().any(|e| e.starts_with("send:")))
                && Instant::now() < deadline
            {
                let _ = queue.roundtrip(&mut p);
                stage.send(StageCtl::Redraw { output: 0 });
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                p.source_events.iter().any(|e| e == &format!("send:{TEXT}")),
                "the program was asked for its copy: {:?}",
                p.source_events
            );
            drop(queue);
            let _ = stage.stop();
            assert_eq!(
                content.join().expect("Content stops"),
                Some("Feed the cat".to_string()),
                "the field took the program's copy"
            );
        }

        /// A tiled program is asked for its slot and shown there (stage DS-91): the real Stage on
        /// its null host, the Program's extension with the Compositor and a real Wayland program;
        /// the test plays Content. Scrolling columns are turned on: the element takes the first
        /// column and the program is configured, once, to the second column's size as a tile on
        /// every edge. Nothing moves until it answers; when it has acknowledged the configure and
        /// committed a buffer of that size, the element and the window are in their slots — a
        /// press on a pixel of the window's slot reaches the surface point under it. When the
        /// keyboard goes elsewhere the program is told its window is no longer active.
        #[test]
        fn a_tiled_program_is_configured_to_its_slot_and_shown_there() {
            use lince_wire::screen::command;
            use lince_wire::{ShellRequest, Txn};
            const TILED: [u32; 4] = [5, 6, 7, 8];
            const ACTIVATED: u32 = 4;
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    qh,
                    surface,
                    pointer: _pointer,
                    _keep,
                    ..
                },
                Some(mut d),
            )) = open_window_with(true)
            else {
                return;
            };
            let item = d.item;
            let item_box = |stage: &mut StageHandle| {
                let (tx, rx) = std::sync::mpsc::channel();
                stage.send(StageCtl::ItemBox { item, reply: tx });
                rx.recv_timeout(Duration::from_secs(30)).ok().flatten()
            };
            let asked = p.sizes.len();
            d.content.txn_tx.send(Box::new(Txn {
                turn: 1,
                shell: vec![ShellRequest::Command {
                    command: command::LAYOUT_COLUMNS,
                }],
                ..Default::default()
            }));
            d.content.txn_tx.flush();
            assert!(
                until(&mut queue, &mut p, |p| p.sizes.len() > asked),
                "the program is configured"
            );
            assert_eq!(p.sizes[asked..], [(640, 720)], "once, to its slot's size");
            let states = p.states.last().cloned().unwrap_or_default();
            assert!(
                TILED.iter().all(|t| states.contains(t)),
                "a tile on every edge: {states:?}"
            );
            assert_eq!(item_box(&mut stage), Some(([-545.0, 0.0], [100.0, 100.0])));
            let (xdg, _, _, _, _) = &_keep;
            xdg.ack_configure(p.configure.expect("the configure's serial"));
            xdg.set_window_geometry(0, 0, 640, 720);
            let (w, h) = (640, 720);
            let file = tempfile::tempfile().expect("a pool file");
            file.set_len((w * h * 4) as u64).expect("pool size");
            let shm = p.shm.clone().expect("wl_shm");
            let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
            let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, w, h);
            surface.commit();
            let deadline = Instant::now() + Duration::from_secs(30);
            while item_box(&mut stage) != Some(([-320.0, 0.0], [640.0, 720.0]))
                && Instant::now() < deadline
            {
                let _ = queue.roundtrip(&mut p);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                item_box(&mut stage),
                Some(([-320.0, 0.0], [640.0, 720.0])),
                "the element in the first column"
            );
            let flips = stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed);
            let deadline = Instant::now() + Duration::from_secs(30);
            while stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed) < flips + 3
                && Instant::now() < deadline
            {
                stage.send(StageCtl::Redraw { output: 0 });
                let _ = queue.roundtrip(&mut p);
                std::thread::sleep(Duration::from_millis(5));
            }
            let n = p.pressed.len();
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [700.0, 100.0],
                kind: PointerCtl::Motion,
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [700.0, 100.0],
                kind: PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            });
            stage.send(StageCtl::Pointer {
                output: 0,
                pos: [700.0, 100.0],
                kind: PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            });
            assert!(
                until(&mut queue, &mut p, |p| p.pressed.len() > n),
                "the press reached the program"
            );
            assert_eq!(
                p.pressed[n],
                (lince_wire::button::LEFT, (60.0, 100.0)),
                "the window fills its slot"
            );
            assert_eq!(
                p.sizes[asked..],
                [(640, 720)],
                "configured once for the transaction"
            );
            stage.send(StageCtl::Focus { item });
            assert!(
                until(&mut queue, &mut p, |p| p
                    .states
                    .last()
                    .is_some_and(|s| !s.contains(&ACTIVATED))),
                "no longer active: {:?}",
                p.states.last()
            );
            assert_eq!(p.sizes.last(), Some(&(640, 720)), "with the same size");
            drop((pool, buffer, file));
            drop(queue);
            let _ = stage.stop();
        }

        /// A program that stops answering while someone uses it is not responding (the
        /// Compositor's W-09): a click pings its window, and after the deadline the window list
        /// names it; it answers late and the name goes. Closed while not responding (the delete
        /// dialog's `CloseWindows`), its program is ended — here its connection, since the
        /// test's own process is spared.
        #[test]
        fn a_program_that_stops_answering_is_not_responding_and_closing_ends_it() {
            use lince_wire::{ShellRequest, Txn};
            use std::sync::Arc;
            let Some((
                Opened {
                    mut stage,
                    mut queue,
                    mut p,
                    windows,
                    _keep,
                    ..
                },
                Some(d),
            )) = open_window_cfg(true, Some(Duration::from_millis(300)))
            else {
                return;
            };
            let seen: Arc<std::sync::Mutex<Vec<Vec<u32>>>> = Arc::default();
            let into = Arc::clone(&seen);
            windows.connect_not_responding(Box::new(move |list| {
                into.lock().expect("seen").push(list)
            }));
            let last = || {
                seen.lock()
                    .expect("seen")
                    .last()
                    .cloned()
                    .unwrap_or_default()
            };
            let click = |stage: &mut StageHandle| {
                let at = [290.0, 110.0];
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: at,
                    kind: PointerCtl::Motion,
                });
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: at,
                    kind: PointerCtl::Press {
                        button: lince_wire::button::LEFT,
                    },
                });
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos: at,
                    kind: PointerCtl::Release {
                        button: lince_wire::button::LEFT,
                    },
                });
            };
            p.ignore_pings = true;
            click(&mut stage);
            assert!(
                until(&mut queue, &mut p, |p| !p.pings.is_empty()),
                "the click pinged the program"
            );
            assert!(
                until(&mut queue, &mut p, |_| !last().is_empty()),
                "not responding after the deadline"
            );
            let hung = last();
            assert_eq!(hung.len(), 1, "its one window");
            let wm = p.wm_base.clone().expect("xdg_wm_base");
            wm.pong(*p.pings.last().expect("a ping"));
            assert!(
                until(&mut queue, &mut p, |_| last().is_empty()),
                "responding again"
            );
            std::thread::sleep(Duration::from_millis(1_050));
            click(&mut stage);
            assert!(
                until(&mut queue, &mut p, |p| p.pings.len() >= 2),
                "pinged again"
            );
            assert!(
                until(&mut queue, &mut p, |_| !last().is_empty()),
                "not responding again"
            );
            let mut txn = Box::new(Txn {
                turn: 1,
                ..Default::default()
            });
            txn.shell.push(ShellRequest::CloseWindows {
                windows: hung.clone(),
            });
            let mut content = d.content;
            content.txn_tx.send(txn);
            content.txn_tx.flush();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut ended = false;
            while !ended && Instant::now() < deadline {
                ended = queue.roundtrip(&mut p).is_err();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(ended, "the program was ended");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !last().is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                last().is_empty(),
                "an ended program's windows leave the set"
            );
            drop(queue);
            let _ = stage.stop();
        }
    }

    /// A dropped URI list's local files: `file://` URIs of this machine, percent-decoded; comments,
    /// other hosts, other schemes and a list's cut last line are left out.
    #[test]
    fn a_dropped_uri_list_names_local_files_only() {
        use std::os::unix::ffi::OsStrExt;
        let list = b"# a comment\r\nfile:///home/someone/a%20note.md\r\nFILE://localhost/tmp/b.txt\r\nfile://elsewhere/c.txt\r\nhttps://example.com/d\r\nfile:///tmp/caf%E9\r\nfile:///tmp/nul%00x\r\nfile:///tmp/bad%zz\r\n\r\nfile:///tmp/cut";
        let paths = dropped_paths(list, false);
        let expect: Vec<std::path::PathBuf> = vec![
            "/home/someone/a note.md".into(),
            "/tmp/b.txt".into(),
            std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9")),
            "/tmp/cut".into(),
        ];
        assert_eq!(paths, expect);
        assert_eq!(
            dropped_paths(list, true),
            expect[..3],
            "the last line of a cut list is partial"
        );
    }

    #[test]
    fn a_drop_takes_the_best_kind_offered() {
        let offered = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            drop_choice(&offered(&["text/plain", "image/png", "text/uri-list"])),
            Some(("text/uri-list".into(), 64 << 10)),
            "files and URIs first"
        );
        assert_eq!(
            drop_choice(&offered(&["TEXT", "image/JPEG"])),
            Some(("image/JPEG".into(), 64 << 20)),
            "the type as offered"
        );
        assert_eq!(
            drop_choice(&offered(&["UTF8_STRING", "text/html"])),
            Some(("UTF8_STRING".into(), 16 << 10))
        );
        assert_eq!(
            drop_choice(&offered(&["audio/ogg", "image/svg+xml"])),
            None,
            "refused kinds"
        );
    }

    #[test]
    fn a_single_pixel_is_one_argb_pixel() {
        let desc = single_pixel([u32::MAX, 0, u32::MAX / 2, u32::MAX]);
        let mut px = [0u8; 4];
        assert!((desc.copy)([0, 0, 1, 1], &mut px, 4));
        assert_eq!(px, [127, 0, 255, 255], "B, G, R, A");
        assert!(!(desc.copy)([0, 0, 1, 1], &mut [0u8; 2], 4));
    }
}
