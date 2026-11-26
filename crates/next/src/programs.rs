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
use lince_compositor::{BufferContent, BufferId, BufferUpdate, CommitSerial, Compositor, Event, OutputId, SurfaceCommit, SurfaceId};
use lince_stage::host::Host;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::{AxisSource, ProgramEv, ProgramInput, Stage};
use lince_stage::surfaces::{self, Attach, StageExtension, SurfaceEvent, TreeSurface};

/// A saved Program placement: app id, centre, size, persistent id.
pub type SavedPlace = (String, [f64; 2], [f32; 2], lince_scene::Pid);

/// Where new windows go: the shown workspace's saved Program placements, then places in a row
/// from `next`.
#[derive(Debug, Clone)]
pub struct Places {
    pub saved: Vec<SavedPlace>,
    pub next: [f64; 2],
    pub size: [f32; 2],
    pub gap: f64,
}

impl Places {
    /// The place of a new window of `app_id`: its saved placement once (with its persistent id),
    /// else the next free one.
    pub fn take(&mut self, app_id: Option<&str>) -> Place {
        if let Some(i) = app_id.and_then(|a| self.saved.iter().position(|(id, ..)| id == a)) {
            let (_, pos, size, pid) = self.saved.remove(i);
            return (pos, size, Some(pid));
        }
        let pos = self.next;
        self.next[0] += f64::from(self.size[0]) + self.gap;
        (pos, self.size, None)
    }
}

/// A window's place: centre, size, and the saved placement's persistent id when it has one.
pub type Place = ([f64; 2], [f32; 2], Option<lince_scene::Pid>);

/// The saved Program placements of the workspace `beside` is in.
pub fn saved_places(scene: &lince_scene::Scene, beside: lince_scene::Pid) -> Vec<SavedPlace> {
    let Some(ws) = scene.placements.get(&beside).map(|p| p.workspace) else { return Vec::new() };
    scene
        .placements
        .values()
        .filter(|p| p.workspace == ws)
        .filter_map(|p| match &p.content {
            lince_scene::Content::Program { app_id, .. } => {
                let c = p.pos.to_units();
                Some((app_id.to_string(), [c[0], c[1]], p.natural, p.pid))
            }
            _ => None,
        })
        .collect()
}

/// What the glue did, for the record of a run.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProgramStats {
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
}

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
            "fullscreen_requests": self.fullscreen_requests,
        })
    }
}

#[derive(Debug)]
struct Window {
    /// The Stage's window, while mapped.
    stage: Option<u32>,
    place: Place,
    /// The visible frame inside the root surface (without client-side shadows).
    geometry: Option<comp::Rect>,
    /// Every visible surface, as the Compositor last reported.
    entries: Vec<comp::WindowSurface>,
    /// The output's size (logical px) while the program is fullscreen.
    fullscreen: Option<[i32; 2]>,
}

/// The layer of a fullscreen window: above the canvas and the pinned controls, below the edit
/// panel, menus, dialogs and the tutorial (`05m` §10).
const FULLSCREEN_LAYER: u8 = lince_wire::screen::layer::CORNER + 1;

/// The Compositor as the Stage's extension.
pub struct Programs {
    comp: Compositor,
    events: Vec<Event>,
    /// The Compositor's id of each Stage output, by the Stage's output number.
    outputs: Vec<OutputId>,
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
    pub stats: ProgramStats,
}

/// The data of a drop on the canvas, as a worker read it.
#[derive(Debug)]
struct DropRead {
    mime: String,
    bytes: Vec<u8>,
    /// The data went past the limit of its kind; what is here is the beginning.
    truncated: bool,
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
    KINDS.iter().find_map(|(kind, limit)| offered.iter().find(|t| t.eq_ignore_ascii_case(kind)).map(|t| (t.clone(), *limit)))
}

impl std::fmt::Debug for Programs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Programs").field("windows", &self.windows.len()).finish_non_exhaustive()
    }
}

/// A point the Stage reports for a window (`ProgramEv` `local`: measured from the origin of the
/// tree's offsets, the placement box's top-left) in the root surface's own coordinates: minus the
/// root surface's offset in the tree, which is minus the frame's offset inside the root surface.
fn root_point(local: [f32; 2], geometry: Option<comp::Rect>) -> [f64; 2] {
    let frame = geometry.filter(|g| !g.is_empty()).map_or([0, 0], |g| [g.x, g.y]);
    [f64::from(local[0]) + f64::from(frame[0]), f64::from(local[1]) + f64::from(frame[1])]
}

/// A window's size and its surfaces in the window's own space (the frame's origin at 0, 0).
fn window_tree(entries: &[comp::WindowSurface], geometry: Option<comp::Rect>) -> ([f32; 2], Vec<TreeSurface>) {
    let root = entries.first().map_or([0, 0], |e| e.size);
    let frame = geometry.filter(|g| !g.is_empty()).unwrap_or(comp::Rect::new(0, 0, root[0], root[1]));
    let tree = entries
        .iter()
        .map(|e| TreeSurface { surface: e.surface.0, offset: [(e.offset[0] - frame.x) as f32, (e.offset[1] - frame.y) as f32], size: [e.size[0] as f32, e.size[1] as f32] })
        .collect();
    ([frame.w.max(1) as f32, frame.h.max(1) as f32], tree)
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
        // ARGB8888 is B, G, R, A in memory.
        copy: Arc::new(move |_: [i32; 4], dst: &mut [u8], _: usize| match dst.get_mut(..4) {
            Some(px) => {
                px.copy_from_slice(&[b, g, r, a]);
                true
            }
            None => false,
        }),
    }
}

impl Programs {
    /// The Compositor, listening on the first free `wayland-N`, offering the Stage's verified
    /// dmabuf formats and its outputs; with `xwayland`, an X server for X11 programs (from
    /// `PATH`). Called on the Stage thread.
    pub fn new<H: Host>(stage: &Stage<H>, workspace: u8, places: Places, xwayland: bool) -> Result<Programs, String> {
        let formats = stage.dmabuf_formats();
        let config = comp::Config {
            socket: comp::SocketConfig::Auto,
            dmabuf: (!formats.formats.is_empty()).then(|| comp::DmabufConfig::new(formats.main_device, formats.formats.clone())),
            explicit_sync: true,
            // Commit timing and FIFO (S-10): the Stage latches one FIFO commit per refresh, in
            // order, and a timed commit at the first frame presented no earlier than its time
            // (render's DR-34), so Vulkan and video pace themselves without frame callbacks.
            content_timing: true,
            // The scale new windows are told before their first configure: the first output's.
            default_scale: stage.output_descs().first().map_or(1.0, |o| f64::from(o.scale)),
            // What capture clients may allocate: the Stage's capture formats, not its sampling ones.
            capture_formats: Some(stage.capture_dmabuf_formats().formats),
            ..comp::Config::default()
        };
        let mut c = Compositor::new(config).map_err(|e| format!("the compositor did not start: {e:?}"))?;
        let mut x = 0;
        let outputs: Vec<OutputId> = stage
            .output_descs()
            .iter()
            .map(|o| {
                let desc = comp::OutputDesc {
                    name: o.name.clone(),
                    description: format!("Lince Stage output {}", o.name),
                    make: "Lince".into(),
                    model: "Stage".into(),
                    // A physical size as at 96 dpi when the host gives none: programs compute
                    // pixel aspect and dpi from it, and mpv sized its window to nothing from 0 mm.
                    physical_size_mm: [(o.width as f32 * 25.4 / 96.0).round() as i32, (o.height as f32 * 25.4 / 96.0).round() as i32],
                    mode: [o.width as i32, o.height as i32],
                    refresh_mhz: (1e12 / o.period_ns.max(1) as f64).round() as i32,
                    scale: f64::from(o.scale),
                    transform: comp::Transform::Normal,
                    position: [x, 0],
                };
                x += (o.width as f32 / o.scale.max(0.5)) as i32;
                c.add_output(desc)
            })
            .collect();
        if let Some(first) = outputs.first() {
            c.set_active_output(*first);
        }
        let mut stats = ProgramStats::default();
        if xwayland {
            // The display number comes back at once; `XwaylandReady` follows when the server
            // and its window manager run, `XwaylandExited` if they do not.
            stats.x_display = c.start_xwayland(None).ok();
        }
        let wake = UnixStream::pair().map_err(|e| format!("the drop wake-up: {e}"))?;
        wake.0.set_nonblocking(true).map_err(|e| format!("the drop wake-up: {e}"))?;
        Ok(Programs { comp: c, events: Vec::new(), outputs, workspace, places, windows: HashMap::new(), by_stage: HashMap::new(), refused: HashSet::new(), drops: mpsc::channel(), wake, keymap_serial: 0, stats })
    }

    /// The X display programs use (`DISPLAY=:N`), when Xwayland was started.
    pub fn x_display(&self) -> Option<u32> {
        self.stats.x_display
    }

    /// The socket programs connect to (the value for `WAYLAND_DISPLAY`).
    pub fn socket(&self) -> Option<String> {
        self.comp.socket_name()
    }

    fn import<H: Host>(&mut self, stage: &mut Stage<H>, b: &comp::Buffer) -> bool {
        let id = b.id.0;
        if !b.first {
            return !self.refused.contains(&id);
        }
        let ok = match &b.content {
            BufferContent::Dmabuf(d) => {
                let planes: Option<Vec<surfaces::DmabufPlane>> = d.planes.iter().map(|p| Some(surfaces::DmabufPlane { fd: p.fd.try_clone().ok()?, offset: p.offset, stride: p.stride })).collect();
                let desc = planes.map(|planes| surfaces::DmabufDesc { fourcc: d.fourcc, width: d.width, height: d.height, modifier: d.modifier, y_inverted: d.y_inverted, planes });
                let ok = desc.is_some_and(|desc| stage.import_dmabuf(id, &desc).is_ok());
                self.stats.imports_dmabuf += u64::from(ok);
                ok
            }
            BufferContent::Shm(s) => {
                let d = s.clone();
                let desc = surfaces::ShmDesc { width: s.width, height: s.height, stride: s.stride, fourcc: s.fourcc, bytes_per_pixel: s.bytes_per_pixel, copy: Arc::new(move |r: [i32; 4], dst: &mut [u8], stride: usize| d.copy(r, dst, stride)) };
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
        let mut ready = None;
        let attach = match &sc.buffer {
            BufferUpdate::Unchanged => Attach::Unchanged,
            BufferUpdate::Removed => Attach::Detach,
            BufferUpdate::New(b) => {
                if self.import(stage, b) {
                    if let BufferContent::Dmabuf(d) = &b.content
                        && sc.sync.is_none()
                    {
                        // The buffer's "rendering finished" fence: the Stage latches it only
                        // once it signals, and never waits for it. With explicit sync the
                        // acquire point takes its place, so none is exported.
                        ready = d.export_read_fence().ok();
                    }
                    Attach::Buffer(b.id.0)
                } else {
                    // Not showable: the program may reuse it now; the previous content stays.
                    self.comp.release_buffer(b.id);
                    Attach::Unchanged
                }
            }
        };
        // A toplevel's frame moved inside its surface: the window's tree follows.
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
        // Explicit synchronisation (linux-drm-syncobj): the acquire point replaces the read fence,
        // and the release point is signalled when nothing reads the buffer for this commit.
        let sync = sc.sync.as_ref().map(|s| surfaces::ExplicitSync {
            acquire: surfaces::SyncPoint { timeline: s.acquire.timeline.clone(), point: s.acquire.point },
            release: surfaces::SyncPoint { timeline: s.release.timeline.clone(), point: s.release.point },
        });
        // The program's opaque region, given before the commit it belongs to, when it changed:
        // an opaque window hides what lies below it, which then is not drawn.
        if sc.opaque_changed {
            let rects: Vec<[i32; 4]> = sc.opaque.as_ref().map_or_else(Vec::new, |r| r.rects().iter().map(|q| [q.x, q.y, q.w, q.h]).collect());
            stage.set_opaque_region(sc.surface.0, &rects);
        }
        let release_unused = sc.release_unused.iter().map(|p| surfaces::SyncPoint { timeline: p.timeline.clone(), point: p.point }).collect();
        let commit = surfaces::Commit {
            serial: sc.serial.0,
            attach,
            damage: sc.buffer_damage_rects(),
            ready,
            wants_frame: sc.wants_frame,
            wants_feedback: sc.wants_feedback,
            // The viewport's source in buffer px (a decoder's padding rows cropped away), and the
            // program's buffer transform: the Stage samples exactly that part, the right way up.
            source: sc.buffer_source().map(|s| s.map(|v| v as f32)),
            transform: buffer_transform(sc.buffer_transform),
            // Content-update timing (S-10): the earliest time and the FIFO barriers.
            target_time: sc.target_time.map(|t| u64::try_from(t.as_nanos()).unwrap_or(u64::MAX)),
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
        };
        stage.commit_explicit(sc.surface.0, commit, sync, release_unused);
    }

    /// A capture client asks for a frame: the Stage fills its buffer (an output's picture without
    /// what is not allowed for capture, or one allowed window) and reports when it is done.
    fn capture<H: Host>(&mut self, stage: &mut Stage<H>, f: comp::CaptureFrame) {
        self.stats.capture_frames += 1;
        let target = match f.source {
            comp::CaptureSource::Output(output) => match self.outputs.iter().position(|o| *o == output) {
                Some(i) => surfaces::CaptureTarget::Output { output: i, region: f.region.map(|r| [r.x, r.y, r.w, r.h]) },
                None => return self.comp.capture_failed(f.frame, comp::CaptureFailure::Stopped),
            },
            comp::CaptureSource::Window(root) => surfaces::CaptureTarget::Window { root: root.0 },
        };
        let dst = match &f.buffer.content {
            BufferContent::Dmabuf(d) => {
                if f.buffer.first {
                    let planes: Option<Vec<surfaces::DmabufPlane>> = d.planes.iter().map(|p| Some(surfaces::DmabufPlane { fd: p.fd.try_clone().ok()?, offset: p.offset, stride: p.stride })).collect();
                    let desc = planes.map(|planes| surfaces::DmabufDesc { fourcc: d.fourcc, width: d.width, height: d.height, modifier: d.modifier, y_inverted: d.y_inverted, planes });
                    if !desc.is_some_and(|desc| stage.import_capture_dmabuf(f.buffer.id.0, &desc).is_ok()) {
                        return self.comp.capture_failed(f.frame, comp::CaptureFailure::BufferConstraints);
                    }
                }
                surfaces::CaptureDst::Dmabuf { buffer: f.buffer.id.0 }
            }
            BufferContent::Shm(sh) => {
                let d = sh.clone();
                let write: surfaces::ShmWrite = Arc::new(move |r: [i32; 4], src: &[u8], stride: usize| d.write_rect(comp::Rect::new(r[0], r[1], r[2], r[3]), src, stride).is_ok());
                surfaces::CaptureDst::Shm { width: sh.width, height: sh.height, stride: sh.stride, fourcc: sh.fourcc, write }
            }
            BufferContent::SinglePixel(_) => return self.comp.capture_failed(f.frame, comp::CaptureFailure::BufferConstraints),
        };
        stage.capture(f.frame.0, f.session.0, target, dst, &f.buffer_damage, f.paint_cursors, f.immediate);
    }

    /// Reads a drop on the canvas on a worker, never on the Stage thread (05d §11), at most the
    /// limit of its kind; the worker wakes the Stage's loop when it is done.
    fn read_drop(&mut self, mime: String) {
        let limit = drop_choice(std::slice::from_ref(&mime)).map_or(16 << 10, |(_, l)| l);
        let started = std::io::pipe().ok().and_then(|(reader, writer)| {
            self.comp.read_canvas_drop(mime.clone(), OwnedFd::from(writer)).ok()?;
            let wake = self.wake.1.try_clone().ok()?;
            Some((reader, wake))
        });
        let Some((reader, mut wake)) = started else {
            self.comp.cancel_drag();
            return;
        };
        let tx = self.drops.0.clone();
        let spawned = std::thread::Builder::new().name("drop-read".into()).spawn(move || {
            let mut bytes = Vec::new();
            let read = reader.take(limit as u64 + 1).read_to_end(&mut bytes);
            let truncated = bytes.len() > limit;
            bytes.truncate(limit);
            if read.is_ok() {
                let _ = tx.send(DropRead { mime, bytes, truncated });
            }
            let _ = wake.write_all(&[1]);
        });
        if spawned.is_err() {
            self.comp.cancel_drag();
        }
    }

    /// A program asked to be fullscreen, or to leave it (`xdg_toplevel.set_fullscreen`): its window
    /// fills the output in [`FULLSCREEN_LAYER`], configured at the output's size; leaving, it goes
    /// back to the canvas where it shows, at its own size. Not saved: fullscreen is the program's
    /// state, asked again when it starts.
    fn fullscreen<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId, on: bool) {
        let output = stage.output_descs().first().map(|o| {
            let s = o.scale.max(1e-3);
            [(o.width as f32 / s).round() as i32, (o.height as f32 / s).round() as i32]
        });
        let Some(w) = self.windows.get_mut(&surface) else {
            return;
        };
        w.fullscreen = if on { output } else { None };
        let size = w.fullscreen.unwrap_or([w.place.1[0].round() as i32, w.place.1[1].round() as i32]);
        // The bounds are the output's usable area, as other compositors give: programs size their
        // windows within it (mpv sized its window to nothing from bounds of 0 × 0).
        let cfg = comp::ToplevelConfigure { size: Some(size), states: comp::ToplevelStates { activated: true, fullscreen: w.fullscreen.is_some(), ..Default::default() }, bounds: self.outputs.first().and_then(|o| self.comp.usable_area(*o)).map(|r| [r.w, r.h]), ..Default::default() };
        let _ = self.comp.configure_toplevel(surface, &cfg);
        self.stats.fullscreen_requests += 1;
        if let Some(id) = w.stage
            && let Some(row) = stage.window_row(id)
        {
            if w.fullscreen.is_some() {
                stage.fill_row(row, Some(lince_wire::screen::CoverRect::Output));
                stage.set_window_layer(id, FULLSCREEN_LAYER);
            } else {
                stage.fill_row(row, None);
                stage.set_window_pin(id, None);
                stage.set_window_layer(id, 0);
            }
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
                if let Some(w) = self.windows.get_mut(&root) {
                    w.entries = entries;
                    if let Some(id) = w.stage {
                        let (size, tree) = window_tree(&w.entries, w.geometry);
                        stage.set_window_tree(id, size, &tree);
                    }
                }
            }
            Event::ToplevelNeedsConfigure { surface, app_id, .. } => {
                let place = match self.windows.get(&surface) {
                    Some(w) => w.place,
                    None => {
                        self.stats.toplevels += 1;
                        self.places.take(app_id.as_deref())
                    }
                };
                let fullscreen = self.windows.get(&surface).and_then(|w| w.fullscreen);
                let size = fullscreen.unwrap_or([place.1[0].round() as i32, place.1[1].round() as i32]);
                self.comp.set_surface_outputs(surface, &self.outputs);
                let cfg = comp::ToplevelConfigure { size: Some(size), states: comp::ToplevelStates { activated: true, fullscreen: fullscreen.is_some(), ..Default::default() }, bounds: self.outputs.first().and_then(|o| self.comp.usable_area(*o)).map(|r| [r.w, r.h]), ..Default::default() };
                let _ = self.comp.configure_toplevel(surface, &cfg);
                self.windows.entry(surface).or_insert(Window { stage: None, place, geometry: None, entries: Vec::new(), fullscreen: None });
            }
            Event::Mapped { surface, role: comp::Role::Toplevel } => {
                let entries = self.comp.window_tree(surface);
                if let Some(w) = self.windows.get_mut(&surface) {
                    w.entries = entries;
                    let (size, tree) = window_tree(&w.entries, w.geometry);
                    let centre = w.place.0;
                    w.stage = stage.map_window(self.workspace, Pose::flat(centre[0], centre[1]), size, &tree);
                    self.stats.mapped += u64::from(w.stage.is_some());
                    if let Some(id) = w.stage {
                        self.by_stage.insert(id, surface);
                    }
                    // A saved place: the user's changes to the window are saved to it (J-21).
                    if let (Some(id), Some(pid)) = (w.stage, w.place.2) {
                        stage.set_window_pid(id, pid);
                    }
                }
            }
            Event::Unmapped { surface, role: comp::Role::Toplevel } => {
                if let Some(id) = self.windows.get_mut(&surface).and_then(|w| w.stage.take()) {
                    self.by_stage.remove(&id);
                    stage.unmap_window(id);
                }
            }
            Event::ToplevelDestroyed { surface } => {
                if let Some(id) = self.windows.remove(&surface).and_then(|w| w.stage) {
                    self.by_stage.remove(&id);
                    stage.unmap_window(id);
                }
            }
            Event::FullscreenRequested { surface, fullscreen, .. } => self.fullscreen(stage, surface, fullscreen),
            Event::SurfaceDestroyed { surface } => stage.destroy_surface(surface.0),
            Event::BufferDestroyed { buffer } => {
                self.refused.remove(&buffer.0);
                stage.destroy_buffer(buffer.0);
            }
            Event::ClientConnected { .. } => self.stats.clients += 1,
            Event::DragStarted { mime_types, .. } => {
                // The canvas takes the best kind a drop can become, or refuses it.
                self.stats.drags += 1;
                let accept = drop_choice(&mime_types).map(|(mime, _)| (mime, comp::DropAction::Copy));
                self.comp.set_canvas_drop(accept);
            }
            Event::CanvasDrop { mime_type, .. } => self.read_drop(mime_type),
            Event::CaptureSessionStarted { .. } => self.stats.capture_sessions += 1,
            Event::CaptureRefused { .. } => self.stats.captures_refused += 1,
            Event::CaptureFrame(f) => self.capture(stage, f),
            Event::CaptureFrameCancelled { frame } => stage.cancel_capture(frame.0),
            Event::CaptureSessionEnded { session } => stage.end_capture_session(session.0),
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
        // Drops the workers finished reading: the dragging program is told the drop is done.
        let mut buf = [0u8; 64];
        while matches!(self.wake.0.read(&mut buf), Ok(n) if n > 0) {}
        while let Ok(read) = self.drops.1.try_recv() {
            self.comp.finish_canvas_drop();
            self.stats.drops += 1;
            self.stats.drop_bytes += read.bytes.len() as u64;
            self.stats.drops_truncated += u64::from(read.truncated);
            // Making an item of it is Content's, at the pointer's place, through a placeholder
            // that offers what it can become (05d §11; P-23).
            eprintln!("lince-next: {} bytes of {} dropped on the canvas{}", read.bytes.len(), read.mime, if read.truncated { " (cut at its limit)" } else { "" });
        }
        if self.comp.dispatch().is_err() {
            self.stats.dispatch_errors += 1;
        }
        let mut events = std::mem::take(&mut self.events);
        self.comp.take_events(&mut events);
        for ev in events.drain(..) {
            self.event(stage, ev);
        }
        self.events = events;
        self.comp.flush();
    }

    /// Input the Stage routed to program windows, in its order (keys already sequenced across
    /// focus hand-offs): on the Compositor's seat, at the surface under the point.
    fn program_input(&mut self, stage: &mut Stage<H>, input: &[ProgramInput]) {
        self.forward_keymap(stage);
        for i in input {
            // One lookup per event, nothing allocated: high-rate mice cost the same with any
            // number of windows.
            let Some((root, geometry)) = self.by_stage.get(&i.window).and_then(|r| self.windows.get(r).map(|w| (*r, w.geometry))) else {
                continue;
            };
            self.stats.input += 1;
            let ms = (i.time / 1_000_000) as u32;
            let at = |local: [f32; 2]| root_point(local, geometry);
            match &i.ev {
                ProgramEv::Key { code, pressed, masks, .. } => self.comp.forward_key_masks(*code, *pressed, ms, *masks),
                ProgramEv::Motion { local, .. } => {
                    let target = self.comp.surface_under(root, at(*local));
                    self.comp.pointer_motion(target, ms);
                }
                ProgramEv::Button { button, pressed, local, .. } => {
                    let target = self.comp.surface_under(root, at(*local));
                    self.comp.pointer_motion(target, ms);
                    self.comp.pointer_button(*button, *pressed, ms);
                }
                ProgramEv::Axis { frame, local, .. } => {
                    let target = self.comp.surface_under(root, at(*local));
                    self.comp.pointer_motion(target, ms);
                    // The Stage's frame, 1:1: logical px, wheel steps as v120, stops, direction.
                    let axis = |k: usize| {
                        (frame.delta[k] != 0.0 || frame.stop[k]).then(|| comp::AxisValue {
                            value: f64::from(frame.delta[k]),
                            v120: (frame.steps[k] != 0.0).then(|| (frame.steps[k] * 120.0).round() as i32),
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
                    self.comp.pointer_axis(&comp::AxisEvent { source, vertical: axis(1), horizontal: axis(0) }, ms);
                }
                ProgramEv::Focus { gained: true, masks, .. } => {
                    // The program enters with the Stage's modifiers.
                    self.comp.set_modifier_masks(*masks);
                    self.comp.set_keyboard_focus(Some(root));
                }
                ProgramEv::Focus { gained: false, .. } => {
                    let ours = |f: SurfaceId| f == root || self.windows.get(&root).is_some_and(|w| w.entries.iter().any(|e| e.surface == f));
                    if self.comp.keyboard_focus().is_some_and(ours) {
                        self.comp.set_keyboard_focus(None);
                    }
                }
                ProgramEv::Modifiers { masks, .. } => self.comp.set_modifier_masks(*masks),
                _ => {}
            }
        }
        self.comp.flush();
    }

    fn capture_events(&mut self, _stage: &mut Stage<H>, events: &[surfaces::CaptureEvent]) {
        for e in events {
            match e {
                surfaces::CaptureEvent::Done { frame, damage, time_ns, .. } => {
                    self.stats.captures_done += 1;
                    // Transforms are not built yet: always normal.
                    self.comp.capture_done(comp::CaptureFrameId(*frame), damage, Duration::from_nanos(*time_ns), comp::Transform::Normal);
                }
                surfaces::CaptureEvent::Failed { frame, reason } => {
                    self.stats.captures_failed += 1;
                    let reason = match reason {
                        surfaces::CaptureFailure::BufferConstraints => comp::CaptureFailure::BufferConstraints,
                        surfaces::CaptureFailure::Stopped => comp::CaptureFailure::Stopped,
                        surfaces::CaptureFailure::Unknown => comp::CaptureFailure::Unknown,
                    };
                    self.comp.capture_failed(comp::CaptureFrameId(*frame), reason);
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
                    self.comp.release_buffer(BufferId(buffer));
                }
                SurfaceEvent::FrameDone { surface, time_ms } => {
                    self.stats.frames_done += 1;
                    self.comp.frame_done(SurfaceId(surface), time_ms);
                }
                SurfaceEvent::Presented { surface, through, output, time_ns, refresh_ns, variable_refresh, seq, flags } => {
                    self.stats.presented += 1;
                    let info = comp::PresentInfo {
                        output: self.outputs.get(output).copied().unwrap_or(OutputId(0)),
                        time: Duration::from_nanos(time_ns),
                        refresh_ns: u32::try_from(refresh_ns).unwrap_or(u32::MAX),
                        variable_refresh,
                        seq,
                        flags: comp::PresentFlags::from_bits(flags),
                    };
                    self.comp.presented(SurfaceId(surface), CommitSerial(through), &info);
                }
                SurfaceEvent::Discarded { surface, through } => {
                    self.stats.discarded += 1;
                    self.comp.discarded(SurfaceId(surface), CommitSerial(through));
                }
                // A window covers an output exactly (or no longer does): while it does, its dmabuf
                // feedback offers the primary plane's formats first, flagged scan-out, so the
                // program can allocate buffers the plane takes (the Compositor keeps only those the
                // Stage also samples, B-07); then the default feedback again.
                SurfaceEvent::Scanout { surface, output, candidate } => {
                    let tranches = candidate
                        .then(|| stage.host().scanout_tranche(output))
                        .flatten()
                        .map(|t| vec![comp::DmabufTranche { target_device: t.device, scanout: true, formats: t.formats.into_iter().collect() }]);
                    let _ = self.comp.set_surface_dmabuf_feedback(SurfaceId(surface), tranches);
                }
            }
        }
        self.comp.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_take_their_saved_place_then_the_next_free_one() {
        let pid = lince_scene::Pid::generate();
        let mut p = Places { saved: vec![("vkcube".into(), [2_900.0, 2_100.0], [500.0, 500.0], pid)], next: [0.0, 0.0], size: [900.0, 600.0], gap: 40.0 };
        assert_eq!(p.take(Some("vkcube")), ([2_900.0, 2_100.0], [500.0, 500.0], Some(pid)));
        assert_eq!(p.take(Some("vkcube")), ([0.0, 0.0], [900.0, 600.0], None), "a saved place is used once");
        assert_eq!(p.take(None), ([940.0, 0.0], [900.0, 600.0], None));
    }

    #[test]
    fn a_window_tree_is_in_the_frames_space() {
        let s = |id: u64, offset: [i32; 2], size: [i32; 2]| comp::WindowSurface { surface: SurfaceId(id), offset, size };
        // A toplevel 952 × 646 with shadows around a 900 × 600 frame, and a popup.
        let entries = [s(1, [0, 0], [952, 646]), s(2, [126, 223], [200, 300])];
        let (size, tree) = window_tree(&entries, Some(comp::Rect::new(26, 23, 900, 600)));
        assert_eq!(size, [900.0, 600.0]);
        assert_eq!(tree[0], TreeSurface { surface: 1, offset: [-26.0, -23.0], size: [952.0, 646.0] });
        assert_eq!(tree[1].offset, [100.0, 200.0]);
        // Without a frame, the root surface is the frame.
        let (size, tree) = window_tree(&entries[..1], None);
        assert_eq!(size, [952.0, 646.0]);
        assert_eq!(tree[0].offset, [0.0, 0.0]);
    }

    #[test]
    fn the_stages_local_point_is_the_frames() {
        // Shadows of 26 × 23 px around the frame: the box's (100, 50) is the root surface's
        // (126, 73).
        assert_eq!(root_point([100.0, 50.0], Some(comp::Rect::new(26, 23, 900, 600))), [126.0, 73.0]);
        assert_eq!(root_point([100.0, 50.0], None), [100.0, 50.0]);
        assert_eq!(root_point([100.0, 50.0], Some(comp::Rect::new(26, 23, 0, 0))), [100.0, 50.0], "an empty frame is no frame");
    }

    /// The whole path of a press on a program window: the real Stage on its null host with the
    /// Compositor in its loop, and a real Wayland program whose frame sits at (26, 23) inside its
    /// surface (client-side shadows). A press on a known pixel must reach the program at the
    /// surface point under it.
    mod end_to_end {
        use lince_stage::harness::{NullStageConfig, spawn_null_with};
        use lince_stage::host::headless::HeadlessOutput;
        use lince_stage::stage::PointerCtl;
        use lince_stage::stage::proto::StageCtl;
        use crate::programs::{Places, Programs};
        use std::os::fd::AsFd;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};
        use wayland_client::protocol::{wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
        use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
        use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

        #[derive(Default)]
        struct Program {
            compositor: Option<wl_compositor::WlCompositor>,
            shm: Option<wl_shm::WlShm>,
            wm_base: Option<xdg_wm_base::XdgWmBase>,
            seat: Option<wl_seat::WlSeat>,
            configure: Option<u32>,
            /// Where the pointer is, surface-local, as the program was told.
            at: Option<(f64, f64)>,
            pressed: Vec<(u32, (f64, f64))>,
        }

        impl Dispatch<wl_registry::WlRegistry, ()> for Program {
            fn event(p: &mut Self, registry: &wl_registry::WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
                if let wl_registry::Event::Global { name, interface, version } = event {
                    match interface.as_str() {
                        "wl_compositor" => p.compositor = Some(registry.bind(name, version.min(4), qh, ())),
                        "wl_shm" => p.shm = Some(registry.bind(name, 1, qh, ())),
                        "xdg_wm_base" => p.wm_base = Some(registry.bind(name, 1, qh, ())),
                        "wl_seat" => p.seat = Some(registry.bind(name, version.min(5), qh, ())),
                        _ => {}
                    }
                }
            }
        }

        impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Program {
            fn event(_: &mut Self, base: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                if let xdg_wm_base::Event::Ping { serial } = event {
                    base.pong(serial);
                }
            }
        }

        impl Dispatch<xdg_surface::XdgSurface, ()> for Program {
            fn event(p: &mut Self, _: &xdg_surface::XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                if let xdg_surface::Event::Configure { serial } = event {
                    p.configure = Some(serial);
                }
            }
        }

        impl Dispatch<wl_pointer::WlPointer, ()> for Program {
            fn event(p: &mut Self, _: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    wl_pointer::Event::Enter { surface_x, surface_y, .. } | wl_pointer::Event::Motion { surface_x, surface_y, .. } => p.at = Some((surface_x, surface_y)),
                    wl_pointer::Event::Button { button, state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } => {
                        if let Some(at) = p.at {
                            p.pressed.push((button, at));
                        }
                    }
                    _ => {}
                }
            }
        }

        delegate_noop!(Program: ignore wl_compositor::WlCompositor);
        delegate_noop!(Program: ignore wl_shm::WlShm);
        delegate_noop!(Program: ignore wl_shm_pool::WlShmPool);
        delegate_noop!(Program: ignore wl_buffer::WlBuffer);
        delegate_noop!(Program: ignore wl_surface::WlSurface);
        delegate_noop!(Program: ignore wl_seat::WlSeat);
        delegate_noop!(Program: ignore xdg_toplevel::XdgToplevel);

        /// Round trips until `done` holds (the Compositor answers from the Stage's loop).
        fn until(queue: &mut EventQueue<Program>, p: &mut Program, done: impl Fn(&Program) -> bool) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if queue.roundtrip(p).is_err() {
                    return false;
                }
                if done(p) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        }

        #[test]
        fn a_press_reaches_the_surface_point_under_it() {
            let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
                eprintln!("no XDG_RUNTIME_DIR: the Compositor has nowhere to listen; skipped");
                return;
            };
            let (stage_ends, _content, _dynamics) = lince_wire::channels().expect("rings");
            let output = HeadlessOutput { name: "N".into(), width: 1_280, height: 720, period_ns: 16_666_667, scale: 1.0, phase_offset_ns: 0 };
            let cfg = NullStageConfig { outputs: vec![output], ..NullStageConfig::default() };
            let places = Places { saved: Vec::new(), next: [0.0, 0.0], size: [900.0, 600.0], gap: 40.0 };
            let (mut stage, _grants, socket) = spawn_null_with(cfg, stage_ends, move |stage| {
                let ws = stage.add_workspace();
                let view = stage.add_view(0, ws);
                stage.set_camera(view, [0.0, 0.0], 1.0);
                let p = Programs::new(stage, ws, places, false).expect("the Compositor starts");
                (p.socket(), p)
            })
            .expect("the null Stage");
            let socket = socket.expect("a socket");
            let conn = Connection::from_socket(UnixStream::connect(std::path::Path::new(&runtime).join(&socket)).expect("connect")).expect("a connection");
            let mut queue = conn.new_event_queue();
            let qh = queue.handle();
            conn.display().get_registry(&qh, ());
            let mut p = Program::default();
            assert!(until(&mut queue, &mut p, |p| p.compositor.is_some() && p.shm.is_some() && p.wm_base.is_some() && p.seat.is_some()), "globals");
            let (Some(compositor), Some(wm_base), Some(shm), Some(seat)) = (p.compositor.clone(), p.wm_base.clone(), p.shm.clone(), p.seat.clone()) else {
                panic!("globals")
            };
            let surface = compositor.create_surface(&qh, ());
            let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
            let _toplevel = xdg.get_toplevel(&qh, ());
            surface.commit();
            assert!(until(&mut queue, &mut p, |p| p.configure.is_some()), "a configure");
            xdg.ack_configure(p.configure.unwrap_or_default());
            // A 952 × 646 buffer whose frame is 900 × 600 at (26, 23).
            xdg.set_window_geometry(26, 23, 900, 600);
            let (w, h) = (952, 646);
            let file = tempfile::tempfile().expect("a pool file");
            file.set_len((w * h * 4) as u64).expect("pool size");
            let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
            let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, w, h);
            surface.commit();
            let _pointer = seat.get_pointer(&qh, ());
            // The Stage shows the window: one visible row.
            let deadline = Instant::now() + Duration::from_secs(10);
            while stage.probe(0).is_none_or(|v| v.visible.is_empty()) && Instant::now() < deadline {
                let _ = queue.roundtrip(&mut p);
                std::thread::sleep(Duration::from_millis(10));
            }
            // The box is the frame, centred at (0, 0): its top-left is pixel (640 − 450, 360 − 300)
            // on a 1,280 × 720 output at zoom 1. Pixel (290, 110) is the box's (100, 50), the
            // root surface's (126, 73).
            stage.send(StageCtl::Pointer { output: 0, pos: [290.0, 110.0], kind: PointerCtl::Motion });
            stage.send(StageCtl::Pointer { output: 0, pos: [290.0, 110.0], kind: PointerCtl::Press { button: lince_wire::button::LEFT } });
            assert!(until(&mut queue, &mut p, |p| !p.pressed.is_empty()), "the press reached the program");
            assert_eq!(p.pressed[0], (lince_wire::button::LEFT, (126.0, 73.0)));
            drop(queue);
            let _ = stage.stop();
        }
    }

    #[test]
    fn a_drop_takes_the_best_kind_offered() {
        let offered = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(drop_choice(&offered(&["text/plain", "image/png", "text/uri-list"])), Some(("text/uri-list".into(), 64 << 10)), "files and URIs first");
        assert_eq!(drop_choice(&offered(&["TEXT", "image/JPEG"])), Some(("image/JPEG".into(), 64 << 20)), "the type as offered");
        assert_eq!(drop_choice(&offered(&["UTF8_STRING", "text/html"])), Some(("UTF8_STRING".into(), 16 << 10)));
        assert_eq!(drop_choice(&offered(&["audio/ogg", "image/svg+xml"])), None, "refused kinds");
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
