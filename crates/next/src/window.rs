//! The first window: the canvas with the relation view's cards from the backend, in a window
//! inside the host compositor (Niri), with scripted pan, zoom and drag, and the frames measured.
//!
//! Threads (`05n` §1): the Stage (the nested host, all GPU submission; with `--compositor` the
//! Compositor in its loop), Content (its own loop over the wire rings and the bus), the Stage's
//! raster worker, the journal, the Cell's runtime with the adapter, the AccessKit adapter thread,
//! and with `--physics` the physics thread. H3's pan, zoom and drag go through the Stage's
//! pointer input (hit testing, gestures); H1's held card through the physics thread.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lince_content::bus::{BusEnds, FieldCatalogue, access_ring, bus_ring};
use lince_content::content::Content;
use lince_journal::{Journal, Options};
use lince_stage::gpu::{DeviceConfig, Gpu};
use lince_stage::host::nested::{NestedHost, NestedOptions};
use lince_stage::measure::FrameRec;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageStatus};
use lince_stage::surfaces::StageExtension;
use lince_stage::standin::raster::{self, RasterLinks};
use lince_stage::text::raster::{RasterDone, RasterRequest};
use lince_wire::{ThreadStats, Wake, mailbox};

use crate::access::Access;
use crate::adapter;
use crate::adapter::rows::Interner;
use crate::backend::Backend;
use crate::bus::Request;
use crate::config::{Config, WindowOptions};
use crate::{fields, programs};

/// One scripted interaction and when it ran.
struct Phase {
    name: &'static str,
    start: lince_wire::Ns,
    end: lince_wire::Ns,
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn quantiles(mut v: Vec<f64>) -> serde_json::Value {
    if v.is_empty() {
        return serde_json::Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    serde_json::json!({ "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": at(1.0) })
}

/// Frames of one phase: how many, how many on time (over frames, and over the vblanks of the
/// phase as the Stage counts it, stage D-34), Stage CPU and GPU time.
fn phase_record(frames: &[FrameRec], overruns: &[lince_stage::watchdog::Overrun], phase: &Phase, period_ns: u64) -> serde_json::Value {
    let over: Vec<&lince_stage::watchdog::Overrun> = overruns.iter().filter(|o| o.since >= phase.start && o.since <= phase.end).collect();
    let f: Vec<&FrameRec> = frames.iter().filter(|r| r.t_latch >= phase.start && r.t_latch <= phase.end).collect();
    let presented = f.iter().filter(|r| r.t_presented != 0).count();
    let late = f.iter().filter(|r| r.late).count();
    let mut longest_late_run = 0;
    let mut run = 0;
    for r in &f {
        run = if r.late { run + 1 } else { 0 };
        longest_late_run = longest_late_run.max(run);
    }
    let vblanks = (phase.end - phase.start) / period_ns.max(1);
    let on_time = f.iter().filter(|r| r.t_presented != 0 && !r.late).count();
    serde_json::json!({
        "phase": phase.name,
        "seconds": ms(phase.end - phase.start) / 1e3,
        "vblanks": vblanks,
        "on_time_over_vblanks": if vblanks == 0 { 0.0 } else { on_time as f64 / vblanks as f64 },
        "frames": f.len(),
        "presented": presented,
        "late": late,
        "on_time_share": if f.is_empty() { 0.0 } else { (f.len() - late) as f64 / f.len() as f64 },
        "longest_late_run": longest_late_run,
        "stage_cpu_ms": quantiles(f.iter().map(|r| r.cpu_ns as f64 / 1e6).collect()),
        "gpu_ms": quantiles(f.iter().map(|r| r.gpu_total_ns as f64 / 1e6).collect()),
        "latch_to_presented_ms": quantiles(f.iter().filter(|r| r.t_presented > r.t_latch).map(|r| ms(r.t_presented - r.t_latch)).collect()),
        // Ours, then the host's: latch to the flip (our CPU and GPU work, the swap), and the flip
        // to presentation (a nested host's own frame in its compositor).
        "latch_to_flip_ms": quantiles(f.iter().filter(|r| r.t_flip > r.t_latch).map(|r| ms(r.t_flip - r.t_latch)).collect()),
        "flip_to_presented_ms": quantiles(f.iter().filter(|r| r.t_presented > r.t_flip && r.t_flip != 0).map(|r| ms(r.t_presented - r.t_flip)).collect()),
        // Back to back, the interval between frames is their cost (the headroom is the period
        // minus it).
        "frame_interval_ms": quantiles(f.windows(2).filter(|w| w[1].t_latch > w[0].t_latch).map(|w| ms(w[1].t_latch - w[0].t_latch)).collect()),
        "overruns": over.len(),
        "overruns_long": over.iter().filter(|o| o.long).count(),
        "overrun_worst_ms": over.iter().map(|o| o.seen_ns as f64 / 1e6).fold(0.0f64, f64::max),
    })
}

/// A position along a back-and-forth sweep: from 0 out to +`amp`, back through 0 to −`amp`,
/// and again, at `speed` per second.
fn triangle(t: f64, speed: f64, amp: f64) -> f64 {
    let p = (t * speed).rem_euclid(4.0 * amp);
    if p < amp {
        p
    } else if p < 3.0 * amp {
        2.0 * amp - p
    } else {
        p - 4.0 * amp
    }
}

/// The window's output, for pointer positions: device px and the output's scale.
struct Screen {
    size: [u32; 2],
    scale: f32,
}

impl Screen {
    fn centre(&self) -> [f64; 2] {
        [f64::from(self.size[0]) / 2.0, f64::from(self.size[1]) / 2.0]
    }

    fn px_per_unit(&self, zoom: f64) -> f64 {
        zoom * f64::from(self.scale)
    }

    fn to_screen(&self, world: [f64; 2], camera: [f64; 2], zoom: f64) -> [f64; 2] {
        let c = self.centre();
        [c[0] + (world[0] - camera[0]) * self.px_per_unit(zoom), c[1] + (world[1] - camera[1]) * self.px_per_unit(zoom)]
    }

    fn to_world(&self, px: [f64; 2], camera: [f64; 2], zoom: f64) -> [f64; 2] {
        let c = self.centre();
        [camera[0] + (px[0] - c[0]) / self.px_per_unit(zoom), camera[1] + (px[1] - c[1]) / self.px_per_unit(zoom)]
    }

    /// A point on screen over no card (the background: a press there pans), nearest the centre.
    fn background(&self, cards: &[crate::e2e::Card], camera: [f64; 2], zoom: f64) -> Option<[f64; 2]> {
        let clear = |w: [f64; 2]| cards.iter().all(|c| (w[0] - c.pos[0]).abs() > f64::from(c.natural[0]) / 2.0 + 8.0 || (w[1] - c.pos[1]).abs() > f64::from(c.natural[1]) / 2.0 + 8.0);
        let c = self.centre();
        for r in 0..60 {
            for k in 0..(8 * r).max(1) {
                let a = k as f64 / (8 * r).max(1) as f64 * std::f64::consts::TAU;
                let px = [c[0] + a.cos() * r as f64 * 10.0, c[1] + a.sin() * r as f64 * 10.0];
                if px[0] < 20.0 || px[1] < 20.0 || px[0] > f64::from(self.size[0]) - 20.0 || px[1] > f64::from(self.size[1]) - 20.0 {
                    continue;
                }
                if clear(self.to_world(px, camera, zoom)) {
                    return Some(px);
                }
            }
        }
        None
    }

    /// The screen centre of the card whose centre is nearest `aim`.
    fn card_near(&self, cards: &[crate::e2e::Card], camera: [f64; 2], zoom: f64, aim: [f64; 2]) -> Option<[f64; 2]> {
        cards.iter().map(|c| self.to_screen(c.pos, camera, zoom)).min_by(|a, b| {
            let d = |p: &[f64; 2]| (p[0] - aim[0]).powi(2) + (p[1] - aim[1]).powi(2);
            d(a).total_cmp(&d(b))
        })
    }
}

/// Each wheel step: the first frame latched at or after it was sent — its latency to
/// presentation and whether it was late — with quantiles over the steps.
fn zoom_steps(frames: &[FrameRec], sent: &[lince_wire::Ns]) -> serde_json::Value {
    let steps: Vec<(f64, bool)> = sent
        .iter()
        .filter_map(|t| frames.iter().filter(|r| r.t_latch >= *t && r.t_presented != 0).min_by_key(|r| r.t_latch).map(|r| (ms(r.t_presented - *t), r.late)))
        .collect();
    serde_json::json!({
        "steps": sent.len(),
        "shown": steps.len(),
        "late": steps.iter().filter(|(_, late)| *late).count(),
        "latency_ms": quantiles(steps.iter().map(|(l, _)| *l).collect()),
    })
}

/// Cards for the Stage to place, from the program's thread (the Cell answered).
struct PlaceBatch {
    /// Centre, natural size, colour of each card.
    cards: Vec<([f64; 2], [f32; 2], u32)>,
    /// Links between cards, by index.
    edges: Vec<(u32, u32)>,
}

/// What the Stage placed: each card's item and placement row.
struct Placed {
    items: Vec<Option<u32>>,
    rows: Vec<Option<u32>>,
}

/// The Stage's extension in the first window: places the cards when the Cell has answered (the
/// window does not wait for it), and runs the Compositor when there is one.
struct Placer {
    ws: u8,
    rx: mpsc::Receiver<PlaceBatch>,
    reply: mpsc::Sender<Placed>,
    /// The program's thread writes a byte here after sending a batch: it is in the epoll set.
    wake: std::os::unix::net::UnixStream,
    programs: Option<programs::Programs>,
}

impl<H: lince_stage::host::Host> StageExtension<H> for Placer {
    fn sources(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        use std::os::fd::AsFd;
        let mut fds = vec![self.wake.as_fd()];
        if let Some(p) = &self.programs {
            fds.extend(<programs::Programs as StageExtension<H>>::sources(p));
        }
        fds
    }

    fn dispatch(&mut self, stage: &mut Stage<H>, now: lince_wire::Ns) {
        use std::io::Read;
        let mut buf = [0u8; 16];
        while matches!(self.wake.read(&mut buf), Ok(n) if n > 0) {}
        while let Ok(batch) = self.rx.try_recv() {
            let items: Vec<Option<u32>> = batch.cards.iter().map(|(p, n, colour)| stage.add_item(self.ws, Pose::flat(p[0], p[1]), [n[0] / 2.0, n[1] / 2.0, 0.0], *colour, Authority::Authored)).collect();
            let rows: Vec<Option<u32>> = items.iter().map(|i| i.and_then(|i| stage.item_row(i))).collect();
            // Arrows: one edge primitive per link; the vertex stage follows both ends (C3, C5).
            let edges: Vec<lince_stage::shell::EdgeRec> = batch
                .edges
                .iter()
                .filter_map(|(a, b)| Some(lince_stage::shell::EdgeRec { a: (*rows.get(*a as usize)?)?, b: (*rows.get(*b as usize)?)?, style: lince_wire::StyleId(1), colour: 0x8AB4_F8C0, flags: lince_wire::prim_flags::ARROW_B }))
                .collect();
            stage.set_edges(self.ws, edges);
            let _ = self.reply.send(Placed { items, rows });
        }
        if let Some(p) = &mut self.programs {
            <programs::Programs as StageExtension<H>>::dispatch(p, stage, now);
        }
    }

    fn surface_events(&mut self, stage: &mut Stage<H>, events: &[lince_stage::surfaces::SurfaceEvent]) {
        if let Some(p) = &mut self.programs {
            <programs::Programs as StageExtension<H>>::surface_events(p, stage, events);
        }
    }

    fn program_input(&mut self, stage: &mut Stage<H>, input: &[lince_stage::stage::ProgramInput]) {
        if let Some(p) = &mut self.programs {
            <programs::Programs as StageExtension<H>>::program_input(p, stage, input);
        }
    }

    fn capture_events(&mut self, stage: &mut Stage<H>, events: &[lince_stage::surfaces::CaptureEvent]) {
        if let Some(p) = &mut self.programs {
            <programs::Programs as StageExtension<H>>::capture_events(p, stage, events);
        }
    }
}

/// What the Stage thread hands back once it has started: Content's grants, the saved Area's
/// item and row, the programs' socket.
struct Started {
    grants: lince_wire::ContentGrants,
    area_row: Option<u32>,
    socket: Option<String>,
    /// Xwayland's display, when it runs.
    x_display: Option<u32>,
    /// The first output's size in device px and its scale.
    output: ([u32; 2], f32),
}

/// The echo card for local echo: one editable field bound to a Record's title, where the
/// relation view leaves room (the ring's centre, below the other Records).
const ECHO_AT: [f64; 2] = [0.0, 2_500.0];
const ECHO_SIZE: [f32; 2] = [320.0, 64.0];

/// The evdev code of a lowercase letter or a space (`input-event-codes.h`).
fn key_code(c: char) -> Option<u32> {
    const LETTERS: [u32; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
    match c {
        'a'..='z' => Some(LETTERS[c as usize - 'a' as usize]),
        ' ' => Some(57),
        _ => None,
    }
}

/// Each keystroke: the first frame latched at or after it was sent — its latency to
/// presentation and whether it was late (local echo, `05o`: p95 ≤ 33.4 ms).
fn echo_record(frames: &[FrameRec], sent: &[lince_wire::Ns]) -> serde_json::Value {
    zoom_steps(frames, sent)
}

/// What the Stage thread needs to set up and run, on either host.
struct StageSetup {
    centre: [f64; 2],
    zoom: f64,
    physics_on: bool,
    area_geometry: ([f64; 2], [f32; 2], u32),
    compositor: bool,
    xwayland: bool,
    places: programs::Places,
    started_tx: mpsc::Sender<Started>,
    place_rx: mpsc::Receiver<PlaceBatch>,
    placed_tx: mpsc::Sender<Placed>,
    wake_read: std::os::unix::net::UnixStream,
}

/// The Stage thread's body: the workspace, the camera, the saved Area, the edge style, the
/// Compositor when asked for; then the loop until stopped.
fn run_stage<H: lince_stage::host::Host>(mut stage: Stage<H>, grants: lince_wire::ContentGrants, s: StageSetup) -> Result<(lince_stage::stage::StageReport, Option<programs::ProgramStats>), String> {
    let ws = stage.add_workspace();
    let view = stage.add_view(0, ws);
    stage.set_camera(view, s.centre, s.zoom);
    if s.physics_on {
        stage.set_dynamics(ws, lince_stage::shell::DynState::Settled);
    }
    let (p, n, colour) = s.area_geometry;
    let area = stage.add_item(ws, Pose::flat(p[0], p[1]), [n[0] / 2.0, n[1] / 2.0, 0.0], colour, Authority::Authored);
    let area_row = area.and_then(|i| stage.item_row(i));
    stage.define_style(lince_wire::StyleId(1), lince_wire::Style { params: [2.5, 0.0], ..Default::default() }).map_err(|e| e.to_string())?;
    let programs = if s.compositor { Some(programs::Programs::new(&stage, ws, s.places, s.xwayland)?) } else { None };
    let socket = programs.as_ref().and_then(programs::Programs::socket);
    let x_display = programs.as_ref().and_then(programs::Programs::x_display);
    let output = stage.output_descs().first().map_or(([1_600, 900], 1.0), |o| ([o.width, o.height], o.scale));
    let _ = s.started_tx.send(Started { grants, area_row, socket, x_display, output });
    let mut placer = Placer { ws, rx: s.place_rx, reply: s.placed_tx, wake: s.wake_read, programs };
    let report = stage.run_with(&mut placer);
    stage.shutdown();
    Ok((report, placer.programs.map(|p| p.stats)))
}

/// Runs the first window and returns its record.
pub fn run(config: &Config, opts: &WindowOptions) -> io::Result<serde_json::Value> {
    let t_start = Instant::now();
    let t_start_ns = lince_wire::now_ns();
    let since = || t_start.elapsed().as_secs_f64() * 1e3;
    // The saved scene, at once: the window shows it before the Cell answers (`05h` §5).
    let (journal, recovered, _senders) = Journal::open(&config.scene_dir(), Options::default())?;
    let rel = crate::e2e::relation(&recovered.scene)?;
    let def = crate::e2e::relation_def(&recovered.scene, &rel)?;
    let places = programs::Places { saved: programs::saved_places(&recovered.scene, rel.area), next: [rel.camera[0], rel.camera[1]], size: [900.0, 600.0], gap: 40.0 };
    let scene_restored_ms = since();

    let fonts = lince_stage::text::font::ui_font_db().map_err(io::Error::other)?;
    let (stage_ends, content_ends, dynamics_ends) = lince_wire::channels()?;
    let physics_on = opts.physics;

    // The Stage's own rings: its raster worker and the program's control.
    let stage_wake = stage_ends.wake.clone();
    let raster_wake = Wake::parked();
    let (raster_tx, raster_req_rx) = mailbox::<RasterRequest>(64, Some(raster_wake.clone()));
    let (raster_done_tx, raster_rx) = mailbox::<RasterDone>(64, Some(stage_wake.clone()));
    let (mut ctl, ctl_rx) = mailbox::<StageCtl>(4_096, Some(stage_wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let raster_fonts = Arc::clone(&fonts);
    let raster_stats = ThreadStats::new();
    let raster_join = thread::Builder::new()
        .name("raster".into())
        .spawn(move || raster::run(raster_fonts, RasterLinks { wake: raster_wake, rx: raster_req_rx, tx: raster_done_tx }, raster_stats))?;

    // The Stage: a window inside the host compositor showing the saved scene at once — the
    // relation Area as a box (its content waits for the Stage's graph arrangements, P-22) — then
    // the cards when the Cell answers; other programs' windows when asked for.
    let status = Arc::new(StageStatus::default());
    let stage_status = Arc::clone(&status);
    let area_geometry = (rel.pos, rel.size, rel.colour);
    let centre = opts.centre.unwrap_or(rel.camera);
    let zoom = opts.zoom;
    let nested = NestedOptions { outputs: 1, fullscreen: opts.fullscreen, size: (opts.width, opts.height), ..NestedOptions::default() };
    let compositor = opts.compositor || opts.xwayland || !opts.programs.is_empty();
    let xwayland = opts.xwayland;
    let (place_tx, place_rx) = mpsc::channel::<PlaceBatch>();
    let (placed_tx, placed_rx) = mpsc::channel::<Placed>();
    let (wake_read, mut wake_write) = std::os::unix::net::UnixStream::pair()?;
    wake_read.set_nonblocking(true)?;
    let (started_tx, started_rx) = mpsc::channel();
    let setup = StageSetup { centre, zoom, physics_on, area_geometry, compositor, xwayland, places, started_tx, place_rx, placed_tx, wake_read };
    let back_to_back = opts.back_to_back.then_some((opts.width, opts.height));
    let stage_join = thread::Builder::new().name("stage".into()).spawn(move || -> Result<(lince_stage::stage::StageReport, Option<programs::ProgramStats>), String> {
        match back_to_back {
            // Back to back: a headless output at 1000 Hz, so that frames follow each other at
            // once: their cost, and the headroom under the display's rate.
            Some((width, height)) => {
                let gpu = Gpu::new(DeviceConfig { wsi: false, validation: false }).map_err(|e| e.to_string())?;
                let out = lince_stage::host::headless::HeadlessOutput { name: "back-to-back".into(), width, height, period_ns: 1_000_000, scale: 1.0, phase_offset_ns: 0 };
                let host = lince_stage::host::headless::HeadlessHost::new(&gpu, &[out]).map_err(|e| e.to_string())?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
                run_stage(stage, grants, setup)
            }
            None => {
                let gpu = Gpu::new(DeviceConfig { wsi: true, validation: false }).map_err(|e| e.to_string())?;
                let host = NestedHost::new(&gpu, nested).map_err(|e| e.to_string())?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
                run_stage(stage, grants, setup)
            }
        }
    })?;
    let started = started_rx.recv_timeout(Duration::from_secs(60)).map_err(|_| io::Error::other("the Stage did not start: is a Wayland compositor running?"))?;
    let stage_started_ms = since();

    // The first frame, and the first frame showing the saved scene.
    let probe = |ctl: &mut lince_wire::Sender<StageCtl>| {
        let (reply, answer) = mpsc::channel();
        ctl.send(StageCtl::Probe { view: 0, reply });
        ctl.flush();
        answer.recv_timeout(Duration::from_secs(1)).ok()
    };
    let (mut first_frame_ms, mut scene_shown_ms) = (None, None);
    let deadline = Instant::now() + Duration::from_secs(20);
    while scene_shown_ms.is_none() && Instant::now() < deadline {
        if let Some(p) = probe(&mut ctl)
            && p.frames > 0
        {
            first_frame_ms.get_or_insert_with(&since);
            if started.area_row.is_none_or(|r| p.visible.iter().any(|(row, _)| *row == r)) {
                scene_shown_ms = Some(since());
            }
        }
        thread::sleep(Duration::from_millis(2));
    }

    // Other programs: started on the Stage's socket, ended with the run.
    let mut children = Vec::new();
    if let Some(socket) = &started.socket {
        eprintln!("lince-next: programs connect to WAYLAND_DISPLAY={socket}{}", started.x_display.map_or_else(String::new, |d| format!(" (X11: DISPLAY=:{d})")));
        for cmd in &opts.programs {
            let mut command = std::process::Command::new("sh");
            // X11 programs reach Xwayland when it runs; otherwise they find no X server.
            match started.x_display {
                Some(d) => command.env("DISPLAY", format!(":{d}")),
                None => command.env_remove("DISPLAY"),
            };
            // Programs link against their own libraries, not the development shell's.
            let child = command
                .arg("-c")
                .arg(cmd)
                .env_remove("LD_LIBRARY_PATH")
                .env("WAYLAND_DISPLAY", socket)
                .env("GDK_BACKEND", "wayland")
                .env("QT_QPA_PLATFORM", "wayland")
                .env("SDL_VIDEODRIVER", "wayland")
                .stdin(std::process::Stdio::null())
                .spawn()?;
            children.push(child);
        }
    }

    // The Cell, while the window already shows the saved scene.
    let backend = Backend::open(&config.cell_dir(), config.backend_threads)?;
    let cell_open_ms = since();
    let (cards, rows) = rel.cards(&backend)?;
    let cards = &cards;
    let query_ms = since();
    // The links among the cards (both ends shown, R28), as pairs of card indices: drawn as
    // arrows by the Stage, and with --physics the graph layout's springs (H1).
    let pairs = {
        let links: std::collections::HashMap<String, Vec<String>> = rows
            .iter()
            .map(|(uid, row)| {
                let others = row.get("links").and_then(serde_json::Value::as_array).map_or_else(Vec::new, |l| {
                    l.iter().filter_map(|x| x.get("other").and_then(serde_json::Value::as_str).map(str::to_string)).collect()
                });
                (uid.clone(), others)
            })
            .collect();
        crate::physics::link_pairs(cards, &links)
    };
    let link_count = pairs.len();
    // The echo card goes last, after the relation view's cards (local echo, H3 only).
    let echo = (!physics_on && opts.script).then(|| cards.first().map(|c| c.uid.clone())).flatten();
    let mut geometry: Vec<([f64; 2], [f32; 2], u32)> = cards.iter().map(|c| (c.pos, c.natural, c.colour)).collect();
    if echo.is_some() {
        geometry.push((ECHO_AT, ECHO_SIZE, 0x2A2A_2EFF));
    }
    let _ = place_tx.send(PlaceBatch { cards: geometry, edges: pairs.clone() });
    {
        use std::io::Write;
        wake_write.write_all(&[1])?;
    }
    let placed = placed_rx.recv_timeout(Duration::from_secs(30)).map_err(|_| io::Error::other("the Stage did not place the cards"))?;
    let cards_placed_ms = since();
    let card_of: std::collections::HashMap<u32, usize> = placed.rows.iter().take(cards.len()).enumerate().filter_map(|(i, r)| Some(((*r)?, i))).collect();
    let interner = Arc::new(Mutex::new(Interner::default()));
    let records: Vec<u64> = {
        let mut i = interner.lock().map_err(|_| io::Error::other("interner poisoned"))?;
        cards.iter().map(|c| i.id(&c.uid)).collect()
    };
    let items: Vec<(u32, u64, String)> = placed.items.iter().zip(&records).zip(cards).filter_map(|((item, record), card)| Some(((*item)?, *record, card.title.clone()))).collect();
    let echo_item = echo.as_ref().and_then(|uid| Some((placed.items.get(cards.len()).copied().flatten()?, interner.lock().ok()?.id(uid))));

    // H1: the physics thread runs the relation view's graph layout over the cards' rows.
    let physics = if physics_on {
        let bodies: Vec<(u32, [f64; 2], [f32; 2])> = cards.iter().zip(&placed.rows).filter_map(|(c, r)| Some(((*r)?, c.pos, c.natural))).collect();
        let links: Vec<(u32, u32)> = pairs.iter().filter_map(|(a, b)| Some(((*placed.rows.get(*a as usize)?)?, (*placed.rows.get(*b as usize)?)?))).collect();
        Some((crate::physics::start(dynamics_ends, &bodies, links), link_count))
    } else {
        drop(dynamics_ends);
        None
    };

    // The adapter and the AccessKit thread, now that the Cell is open.
    let (bus_tx, bus_rx) = bus_ring(&content_ends.wake, 4_096);
    let (actions_tx, actions_rx) = access_ring(&content_ends.wake, 64);
    let link = adapter::start(&backend.handle(), backend.cell().clone(), Box::new(bus_tx), interner);
    let access = opts.access.then(|| Access::start(true, Some(actions_tx))).transpose()?;

    // Content: the field catalogue, the tools, the relation view's cards, the echo card.
    let requests = link.requests.clone();
    let sink_acks = Arc::clone(&link.acks);
    let access_sink = access.as_ref().map(Access::sink);
    let grants = started.grants;
    let content_join = thread::Builder::new().name("content".into()).spawn(move || -> Result<u64, String> {
        let mut c = Content::new(grants, fonts)?;
        let catalogue: Vec<(&str, u32)> = fields::FIELDS.iter().map(|(id, name)| (*name, *id)).collect();
        c.w.schema = FieldCatalogue::new(&catalogue);
        let _tools = crate::tools::install_relation(&mut c, &def, None, &items);
        if let Some((item, record)) = echo_item {
            // One editable field bound to the Record's title (`05o`: local echo).
            let tpl = lince_components::card::compile(&mut c.w, &lince_components::card::CardDef { width: ECHO_SIZE[0], properties: vec![lince_components::card::Property::text("head").edit()], delete: false }, None);
            c.w.add_item(item, "Echo", std::rc::Rc::new(move |w: &mut lince_content::world::World, it, root| {
                if let Some(r) = w.items.get(&it).and_then(|i| i.record) {
                    w.instantiate(tpl, root, r);
                }
            }));
            if let Some(i) = c.w.items.get_mut(&item) {
                i.record = Some(record);
            }
        }
        let bus = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r: Request| {
                let _ = requests.send(r);
            }),
            acked: Some(Arc::new(move |sub, rev| sink_acks.set(sub, rev))),
            access_actions: access_sink.is_some().then_some(actions_rx),
            access: access_sink,
        };
        let c = c.run(content_ends, Some(bus));
        Ok(c.turn)
    })?;

    // Wait for the cards, then the scripted interactions, each measured on its own.
    let deadline = Instant::now() + Duration::from_secs(120);
    while link.stats.snapshots.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let ready_ms = since();
    // The first live content (`05h` §5): built cards on screen with their text.
    let mut first_useful_ms = None;
    let (mut live, mut glyphs) = (0, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(p) = probe(&mut ctl) {
            live = p.visible.iter().filter(|(row, l)| *l == lince_wire::Lod::Live && card_of.contains_key(row)).count();
            glyphs = p.prims.iter().filter(|q| q.kind_bits() == lince_wire::Kind::Glyph as u32).count();
            // At H1's overview zoom no card is built: labelled boxes are the useful frame.
            if (live > 0 || physics_on) && glyphs > 0 && p.frames > 0 {
                first_useful_ms = Some(since());
                break;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(1_500));
    let mut phases = Vec::new();
    let mut wheel_steps: Vec<lince_wire::Ns> = Vec::new();
    let mut keystrokes: Vec<lince_wire::Ns> = Vec::new();
    let now = lince_wire::now_ns;
    let step = |ctl: &mut lince_wire::Sender<StageCtl>, m: StageCtl| {
        ctl.flush();
        ctl.send(m);
    };
    let mut physics = physics;
    if opts.script && let Some((p, _)) = physics.as_mut() {
        // H1 (`05o` §3): the layout runs ten seconds; one card is held and dragged along a
        // 1,200-unit diagonal through the cluster over four seconds while the canvas pans
        // 3,000 units; then the layout settles.
        let start = now();
        thread::sleep(Duration::from_secs(10));
        phases.push(Phase { name: "layout", start, end: now() });
        let start = now();
        step(&mut ctl, StageCtl::Sweep { view: 0, x0: centre[0] - 1_500.0, x1: centre[0] + 1_500.0, speed: 750.0 });
        let origin = cards.first().map_or([0.0, 0.0], |c| c.pos);
        let held = placed.rows.first().copied().flatten().unwrap_or(0);
        for k in 0..=480 {
            let f = k as f64 / 480.0;
            p.cmd.send(lince_dynamics::DynCmd::Hold { row: held, target: lince_dynamics::Pose::flat(origin[0] + f * 850.0, origin[1] + f * 850.0) });
            p.cmd.flush();
            thread::sleep(Duration::from_micros(8_333));
        }
        p.cmd.send(lince_dynamics::DynCmd::Release { row: held });
        p.cmd.flush();
        step(&mut ctl, StageCtl::SweepStop { view: 0 });
        phases.push(Phase { name: "drag+pan", start, end: now() });
        let start = now();
        thread::sleep(Duration::from_secs(4));
        phases.push(Phase { name: "settling", start, end: now() });
    } else if opts.script {
        // H3 through real input (`05o` §3): the Stage's pointer path, hit testing and gestures.
        let screen = Screen { size: started.output.0, scale: started.output.1 };
        let pointer = |ctl: &mut lince_wire::Sender<StageCtl>, pos: [f64; 2], kind: PointerCtl| step(ctl, StageCtl::Pointer { output: 0, pos, kind });
        // Pan: a press on the background, then the pointer back and forth ±600 px at 750 px a
        // second for four seconds (3,000 units at zoom 1), at 120 Hz.
        let bg = screen.background(cards, centre, zoom).unwrap_or(screen.centre());
        pointer(&mut ctl, bg, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        pointer(&mut ctl, bg, PointerCtl::Press { button: lince_wire::button::LEFT });
        let t0 = Instant::now();
        let mut at = bg;
        while t0.elapsed() < Duration::from_secs(4) {
            at = [bg[0] + triangle(t0.elapsed().as_secs_f64(), 750.0, 600.0), bg[1]];
            pointer(&mut ctl, at, PointerCtl::Motion);
            thread::sleep(Duration::from_micros(8_333));
        }
        pointer(&mut ctl, at, PointerCtl::Release { button: lince_wire::button::LEFT });
        phases.push(Phase { name: "pan", start, end: now() });
        thread::sleep(Duration::from_millis(500));
        // Zoom: 16 wheel steps of × 1.2 around a background point from 0.164 to 3.0 and back.
        step(&mut ctl, StageCtl::Camera { view: 0, centre, zoom: 0.164 });
        thread::sleep(Duration::from_millis(300));
        let bg = screen.background(cards, centre, 0.164).unwrap_or(screen.centre());
        pointer(&mut ctl, bg, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        for dir in [-1.0f32, 1.0] {
            for _ in 0..16 {
                // When each step was sent, for its latency to the frame that shows it.
                wheel_steps.push(now());
                pointer(&mut ctl, bg, PointerCtl::Wheel { steps: [0.0, dir] });
                thread::sleep(Duration::from_millis(120));
            }
        }
        phases.push(Phase { name: "zoom", start, end: now() });
        thread::sleep(Duration::from_millis(500));
        // Drag: at zoom 0.5 one card is pressed (right button: the Stage's move) and carried
        // along a 1,200-unit diagonal (425 px each way) over four seconds, at 120 Hz.
        step(&mut ctl, StageCtl::Camera { view: 0, centre, zoom: 0.5 });
        thread::sleep(Duration::from_millis(300));
        let aim = [screen.centre()[0] - 212.0, screen.centre()[1] - 212.0];
        if let Some(p0) = screen.card_near(cards, centre, 0.5, aim) {
            pointer(&mut ctl, p0, PointerCtl::Motion);
            thread::sleep(Duration::from_millis(100));
            let start = now();
            pointer(&mut ctl, p0, PointerCtl::Press { button: lince_wire::button::RIGHT });
            let mut at = p0;
            for k in 0..=480 {
                let f = k as f64 / 480.0;
                at = [p0[0] + f * 425.0, p0[1] + f * 425.0];
                pointer(&mut ctl, at, PointerCtl::Motion);
                thread::sleep(Duration::from_micros(8_333));
            }
            pointer(&mut ctl, at, PointerCtl::Release { button: lince_wire::button::RIGHT });
            phases.push(Phase { name: "drag", start, end: now() });
        }
        thread::sleep(Duration::from_millis(500));
        let start = now();
        thread::sleep(Duration::from_secs(2));
        phases.push(Phase { name: "idle", start, end: now() });
        // Local echo (`05o`): the echo card's field takes the keyboard (a press on it), then
        // twenty keystrokes 120 ms apart; each is measured from its sending to the frame that
        // shows it. The field's text is the Record's title: Content shows it at once and saves
        // it through the backend behind (the backend's speed is not in this figure).
        if echo_item.is_some() {
            step(&mut ctl, StageCtl::Camera { view: 0, centre: ECHO_AT, zoom: 1.0 });
            thread::sleep(Duration::from_millis(1_000));
            let c = screen.centre();
            let field = [c[0] - f64::from(ECHO_SIZE[0]) / 2.0 + 40.0, c[1] - f64::from(ECHO_SIZE[1]) / 2.0 + 24.0];
            pointer(&mut ctl, field, PointerCtl::Motion);
            pointer(&mut ctl, field, PointerCtl::Press { button: lince_wire::button::LEFT });
            pointer(&mut ctl, field, PointerCtl::Release { button: lince_wire::button::LEFT });
            thread::sleep(Duration::from_millis(500));
            let start = now();
            for ch in " lince next echo now".chars() {
                let Some(code) = key_code(ch) else { continue };
                let text: Box<str> = ch.to_string().into();
                let t = now();
                keystrokes.push(t);
                step(&mut ctl, StageCtl::KeyEvent { keysym: ch as u32, code, pressed: true, repeat: false, mods: lince_wire::Mods(0), text: Some(text), t_dev: t });
                step(&mut ctl, StageCtl::KeyEvent { keysym: ch as u32, code, pressed: false, repeat: false, mods: lince_wire::Mods(0), text: None, t_dev: now() });
                thread::sleep(Duration::from_millis(120));
            }
            thread::sleep(Duration::from_millis(300));
            phases.push(Phase { name: "local echo", start, end: now() });
        }
    }
    let hold = Duration::from_secs(opts.seconds);
    if !hold.is_zero() {
        thread::sleep(hold);
    }
    step(&mut ctl, StageCtl::Stop);
    let (report, program_stats) = stage_join.join().map_err(|_| io::Error::other("the Stage thread panicked"))?.map_err(io::Error::other)?;
    let turns = content_join.join().map_err(|_| io::Error::other("the Content thread panicked"))?.map_err(io::Error::other)?;
    let _ = raster_join.join();
    let access_stats = access.map(Access::stop);
    for mut child in children {
        let _ = child.kill();
        let _ = child.wait();
    }
    let physics_record = match physics {
        Some((p, links)) => {
            // The Stage's shutdown sent the physics thread its stop.
            let report = p.join.join().map_err(|_| io::Error::other("the physics thread panicked"))?;
            serde_json::json!({
                "links": links,
                "steps": report.steps,
                "late_ticks": report.late_ticks,
                "step_ms_mean": report.step_ns_total as f64 / report.steps.max(1) as f64 / 1e6,
                "step_ms_max": report.step_ns_max as f64 / 1e6,
                "snapshots": report.snapshots,
            })
        }
        None => serde_json::Value::Null,
    };
    let frames: &[FrameRec] = report.frames.first().map_or(&[], Vec::as_slice);
    let period_ns = report.outputs.first().map_or(16_666_667, |o| o.period_ns);
    let record = serde_json::json!({
        "cards": cards.len(),
        "links": link_count,
        // Start-up (`05h` §5), in ms after the process started: the window does not wait for
        // the Cell.
        "startup": {
            "scene_restored_ms": scene_restored_ms,
            "stage_started_ms": stage_started_ms,
            "first_frame_ms": first_frame_ms,
            "scene_shown_ms": scene_shown_ms,
            "cell_open_ms": cell_open_ms,
            "query_ms": query_ms,
            "cards_placed_ms": cards_placed_ms,
            "snapshot_sent_ms": ready_ms,
            "first_live_content_ms": first_useful_ms,
        },
        "local_echo": echo_record(frames, &keystrokes),
        "live_cards": live,
        "glyphs_drawn": glyphs,
        "camera": { "centre": centre, "zoom": zoom },
        "output": report.outputs.first().map(|o| format!("{o:?}")),
        "frames_total": report.frame_totals.first(),
        "phases": phases.iter().map(|p| phase_record(frames, &report.overruns, p, period_ns)).collect::<Vec<_>>(),
        "stage": { "txns_applied": report.counters.txns_applied, "chunk_patches": report.counters.chunk_patches, "frames_skipped": report.counters.frames_skipped },
        // The watchdog (stage 2bf79bbc): Stage handler units over 4 ms, Content units over 2 ms,
        // long ones over 50 ms.
        "overruns": {
            "count": report.overruns.len(),
            "long": report.overruns.iter().filter(|o| o.long).count(),
            "worst": report.overruns.iter().max_by_key(|o| o.seen_ns).map(|o| serde_json::json!({ "thread": o.thread, "what": o.what, "ms": o.seen_ns as f64 / 1e6, "limit_ms": o.limit_ns as f64 / 1e6 })),
            "by_thread": report.overruns.iter().fold(std::collections::BTreeMap::<&str, usize>::new(), |mut m, o| { *m.entry(o.thread).or_default() += 1; m }),
            // Each one with when it began after the process started, and the phase it fell in
            // (none: start-up or between phases).
            "list": report.overruns.iter().map(|o| serde_json::json!({
                "thread": o.thread, "what": o.what, "ms": o.seen_ns as f64 / 1e6, "long": o.long,
                "at_ms": o.since.saturating_sub(t_start_ns) as f64 / 1e6,
                "phase": phases.iter().find(|p| o.since >= p.start && o.since <= p.end).map(|p| p.name),
            })).collect::<Vec<_>>(),
        },
        // Zoom per wheel step: from sending the step to the presentation of the first frame
        // latched after it, and whether that frame met its vblank.
        "zoom_steps": zoom_steps(frames, &wheel_steps),
        "content_turns": turns,
        "physics": physics_record,
        "adapter": { "snapshots": link.stats.snapshots.load(Ordering::Relaxed), "deltas": link.stats.deltas.load(Ordering::Relaxed) },
        "access": access_stats.map(|a| serde_json::json!({
            "updates": a.updates.load(Ordering::Relaxed),
            "nodes_sent": a.nodes.load(Ordering::Relaxed),
            "tree_nodes": a.tree_nodes.load(Ordering::Relaxed),
            "activations": a.activations.load(Ordering::Relaxed),
            "actions": a.actions.load(Ordering::Relaxed),
        })),
        "programs": program_stats.map(|p| p.json()),
        "status_txns": status.txns.load(Ordering::Relaxed),
    });
    backend.shutdown();
    journal.close();
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_goes_back_and_forth_at_its_speed() {
        let at = |t: f64| triangle(t, 750.0, 600.0);
        assert_eq!(at(0.0), 0.0);
        assert!((at(0.4) - 300.0).abs() < 1e-9);
        assert!((at(0.8) - 600.0).abs() < 1e-9);
        assert!(at(1.6).abs() < 1e-9);
        assert!((at(2.4) + 600.0).abs() < 1e-9);
        assert!(at(3.2).abs() < 1e-9, "one period is 4 × 600 / 750 s");
    }

    #[test]
    fn pointer_positions_come_from_the_saved_boxes() {
        let card = |x: f64, y: f64| crate::e2e::Card { uid: String::new(), title: String::new(), pos: [x, y], natural: [280.0, 112.0], colour: 0 };
        let s = Screen { size: [1_600, 900], scale: 1.0 };
        // A card under the screen's centre: the background point is beside it.
        let p = s.background(&[card(0.0, 0.0)], [0.0, 0.0], 1.0).expect("a free point");
        let w = s.to_world(p, [0.0, 0.0], 1.0);
        assert!(w[0].abs() > 148.0 || w[1].abs() > 64.0, "{w:?}");
        assert_eq!(s.to_screen(s.to_world([100.0, 200.0], [5.0, 6.0], 0.5), [5.0, 6.0], 0.5), [100.0, 200.0]);
        let near = s.card_near(&[card(-200.0, 0.0), card(300.0, 0.0)], [0.0, 0.0], 1.0, [1_100.0, 450.0]);
        assert_eq!(near, Some([1_100.0, 450.0]));
    }
}
