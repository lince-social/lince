//! The plane step (P-11; `04c` C4 and C7): a fullscreen program's buffer goes to the display's
//! primary plane as it is and the Stage composes nothing; the buffer goes back to its program only
//! once the display gives it up; composition resumes as soon as anything else must be shown.
//!
//! Overlay planes: a video or a game in a window goes on an overlay plane, the composed frame
//! leaves it out, and its next frames go to the display alone with nothing composed.
//!
//! Runs the real Stage loop on the null host (no GPU), wrapped in a host with display planes.

use lince_stage::gpu::TargetImage;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::host::null::NullHost;
use lince_stage::host::{AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PlaneCandidate, PlanePlan, PresentInfo, ScanoutTranche};
use lince_stage::scene::damage::Region;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageReport, StageStatus};
use lince_stage::surfaces::{Attach, Commit, ContentType, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format};
use lince_stage::sync::{Sender, ThreadStats, mailbox};
use lince_stage::time::{Ns, now_ns};
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const W: u32 = 800;
const H: u32 = 480;
const SURFACE: u64 = 5;

/// What the host saw.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    /// A plan was asked for these candidates.
    Plan(Vec<u64>),
    /// A frame went out scanned out directly: its serial and the buffer.
    Direct(u64, u64),
    /// A composed frame.
    Frame(u64),
    /// The overlay planes a composed frame's commit carried: its serial and their buffers.
    Carried(u64, Vec<u64>),
    /// An overlay-only commit: its serial and the overlays' buffers.
    Overlays(u64, Vec<u64>),
    /// Where the plan's overlay candidates land: (buffer, x, y, w, h).
    Dst(Vec<(u64, [i32; 4])>),
}

#[derive(Default)]
struct Shared {
    seen: Vec<Seen>,
}

/// The null host with display planes: a candidate covering the whole output 1:1 and opaque goes
/// direct; with overlay planes, the other candidates go on them; a buffer stops being shown at the
/// flip of the commit that no longer shows it and is given back then.
struct PlaneHost {
    inner: NullHost,
    shared: Arc<Mutex<Shared>>,
    next_direct: Option<u64>,
    shown: Option<u64>,
    /// Buffers that stop being shown when frame `serial` flips.
    leaving: Vec<(u64, u64)>,
    released: Vec<u64>,
    /// The host has overlay planes.
    overlay_planes: bool,
    next_overlays: Vec<u64>,
    shown_overlays: Vec<u64>,
}

impl PlaneHost {
    fn replaced_by(&mut self, serial: u64, next: Option<u64>) {
        if let Some(old) = self.shown
            && Some(old) != next
        {
            self.leaving.push((serial, old));
        }
        self.shown = next;
        // The commit carries the planned overlays; those it no longer shows leave at its flip.
        for &b in &self.shown_overlays {
            if !self.next_overlays.contains(&b) && Some(b) != next {
                self.leaving.push((serial, b));
            }
        }
        self.shown_overlays = self.next_overlays.clone();
    }
}

/// What the test host's primary plane scans out.
fn tranche() -> ScanoutTranche {
    ScanoutTranche { device: 0xe280, formats: vec![(drm_format::XRGB8888, vec![drm_format::MOD_LINEAR])] }
}

impl Host for PlaneHost {
    fn scanout_tranche(&self, _o: OutputId) -> Option<ScanoutTranche> {
        Some(tranche())
    }
    fn outputs(&self) -> &[OutputDesc] {
        self.inner.outputs()
    }
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        self.inner.sources()
    }
    fn target_formats(&self) -> Vec<lince_stage::gpu::target::TargetFormat> {
        self.inner.target_formats()
    }
    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget> {
        self.inner.acquire(o)
    }
    fn present(&mut self, o: OutputId, frame: PresentInfo, damage: &Region, cursor: CursorUpdate) {
        {
            let mut sh = self.shared.lock().unwrap();
            sh.seen.push(Seen::Frame(frame.serial));
            if !self.next_overlays.is_empty() {
                sh.seen.push(Seen::Carried(frame.serial, self.next_overlays.clone()));
            }
        }
        self.replaced_by(frame.serial, None);
        self.inner.present(o, frame, damage, cursor);
    }
    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns) {
        self.inner.frame_completed(o, serial, t_done);
    }
    fn plan_planes(&mut self, _o: OutputId, candidates: &[PlaneCandidate<'_>]) -> PlanePlan {
        {
            let mut sh = self.shared.lock().unwrap();
            sh.seen.push(Seen::Plan(candidates.iter().map(|c| c.buffer).collect()));
            sh.seen.push(Seen::Dst(candidates.iter().map(|c| (c.buffer, c.dst)).collect()));
        }
        self.next_direct = candidates.first().filter(|c| c.opaque && c.dst == [0, 0, W as i32, H as i32] && c.src == [0, 0, W, H] && c.dmabuf.width == W).map(|c| c.buffer);
        let rest = &candidates[usize::from(self.next_direct.is_some())..];
        self.next_overlays = if self.overlay_planes { rest.iter().filter(|c| c.opaque).map(|c| c.buffer).collect() } else { Vec::new() };
        PlanePlan { direct: self.next_direct, overlays: self.next_overlays.iter().enumerate().map(|(k, &b)| (b, 40 + k as u32)).collect() }
    }
    fn present_overlays(&mut self, o: OutputId, serial: u64, target_vblank: Ns, _cursor: CursorUpdate) -> bool {
        if self.next_overlays.is_empty() || self.next_direct.is_some() {
            return false;
        }
        self.shared.lock().unwrap().seen.push(Seen::Overlays(serial, self.next_overlays.clone()));
        let shown = self.shown;
        self.replaced_by(serial, shown);
        // Nothing to render: the commit flips at its vblank like a frame.
        let d = &self.inner.outputs()[o];
        let target = TargetImage::null(d.width, d.height, 1);
        self.inner.present(o, PresentInfo { serial, target_vblank, target, present_wait: None }, &Region::default(), CursorUpdate::Unchanged);
        self.inner.frame_completed(o, serial, now_ns());
        true
    }
    fn present_direct(&mut self, o: OutputId, serial: u64, target_vblank: Ns, _cursor: CursorUpdate) -> bool {
        let Some(buffer) = self.next_direct.take() else {
            return false;
        };
        self.shared.lock().unwrap().seen.push(Seen::Direct(serial, buffer));
        self.replaced_by(serial, Some(buffer));
        // Nothing to render: the commit flips at its vblank like a frame.
        let d = &self.inner.outputs()[o];
        let target = TargetImage::null(d.width, d.height, 1);
        self.inner.present(o, PresentInfo { serial, target_vblank, target, present_wait: None }, &Region::default(), CursorUpdate::Unchanged);
        self.inner.frame_completed(o, serial, now_ns());
        true
    }
    fn take_released(&mut self, _o: OutputId) -> Vec<u64> {
        std::mem::take(&mut self.released)
    }
    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        let at = events.len();
        self.inner.poll(now, events);
        for ev in &events[at..] {
            if let HostEvent::Flip { serial, .. } = *ev {
                let mut k = 0;
                while k < self.leaving.len() {
                    if self.leaving[k].0 <= serial {
                        let (_, b) = self.leaving.swap_remove(k);
                        self.released.push(b);
                    } else {
                        k += 1;
                    }
                }
            }
        }
    }
}

struct Running {
    ctl: Sender<StageCtl>,
    status: Arc<StageStatus>,
    shared: Arc<Mutex<Shared>>,
    join: std::thread::JoinHandle<Result<StageReport, String>>,
    _content: lince_wire::ContentEnds,
}

impl Running {
    fn wait(&self, timeout: Duration, pred: impl Fn(&StageStatus, &Shared) -> bool) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if pred(&self.status, &self.shared.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        pred(&self.status, &self.shared.lock().unwrap())
    }

    fn seen(&self) -> Vec<Seen> {
        self.shared.lock().unwrap().seen.clone()
    }

    fn events(&self) -> Vec<SurfaceEvent> {
        self.status.surface_events.lock().unwrap().clone()
    }

    fn surface(&mut self, op: SurfaceCtl) {
        self.ctl.send(StageCtl::Surface(op));
    }

    fn import(&mut self, buffer: u64, fourcc: u32) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.surface(SurfaceCtl::ImportDmabuf { buffer, desc: dmabuf(fourcc), reply: Some(tx) });
        rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("imported");
    }

    fn commit(&mut self, buffer: u64, serial: u64) {
        self.surface(SurfaceCtl::Commit { surface: SURFACE, commit: Commit { serial, attach: Attach::Buffer(buffer), damage: vec![[0, 0, W as i32, H as i32]], ready: None, wants_frame: true, wants_feedback: false, ..Default::default() } });
    }

    fn stop(mut self) -> StageReport {
        self.ctl.send(StageCtl::Stop);
        self.join.join().expect("stage thread").expect("stage")
    }
}

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK).expect("eventfd")
}

/// A dmabuf description the null backend accepts (it only checks it): the fd is a stand-in.
fn dmabuf(fourcc: u32) -> DmabufDesc {
    DmabufDesc { fourcc, width: W, height: H, modifier: drm_format::MOD_LINEAR, y_inverted: false, planes: vec![DmabufPlane { fd: eventfd(), offset: 0, stride: W * 4 }] }
}

fn start() -> Running {
    start_with(true)
}

fn start_with(overlay_planes: bool) -> Running {
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    let status = Arc::new(StageStatus::default());
    let shared: Arc<Mutex<Shared>> = Arc::default();
    let wake = stage_ends.wake.clone();
    let (raster_tx, raster_req) = mailbox(64, None);
    let (raster_done, raster_rx) = mailbox(64, Some(wake.clone()));
    let (ctl, ctl_rx) = mailbox::<StageCtl>(4096, Some(wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let (st, sh) = (status.clone(), shared.clone());
    let join = std::thread::Builder::new()
        .name("stage".into())
        .spawn(move || -> Result<StageReport, String> {
            let _keep = (raster_req, raster_done);
            let outputs = [HeadlessOutput { name: "P".into(), width: W, height: H, period_ns: 4_166_667, scale: 1.0, phase_offset_ns: 0 }];
            let inner = NullHost::new(&outputs).map_err(|e| e.to_string())?;
            let host = PlaneHost { inner, shared: sh, next_direct: None, shown: None, leaving: Vec::new(), released: Vec::new(), overlay_planes, next_overlays: Vec::new(), shown_overlays: Vec::new() };
            let (mut stage, _grants) = Stage::new_null(host, links, StageConfig::default(), ThreadStats::new(), st).map_err(|e| e.to_string())?;
            let ws = stage.add_workspace();
            let view = stage.add_view(0, ws);
            // Device (0, 0) is world (0, 0): a window of 800 × 480 centred at (400, 240) covers the
            // output one buffer pixel per device pixel.
            stage.set_camera(view, [W as f64 * 0.5, H as f64 * 0.5], 1.0);
            let report = stage.run();
            stage.shutdown();
            Ok(report)
        })
        .unwrap();
    let r = Running { ctl, status, shared, join, _content: content };
    assert!(r.wait(Duration::from_secs(5), |s, _| s.flips[0].load(Ordering::Relaxed) >= 1 && s.idle[0].load(Ordering::Relaxed)), "the first frame flips");
    r
}

/// Maps the window of `SURFACE` at `centre`, `size` units, and returns once mapped.
fn map(r: &mut Running, centre: [f64; 2], size: [f32; 2]) -> u32 {
    let (tx, rx) = std::sync::mpsc::channel();
    r.surface(SurfaceCtl::MapWindow { workspace: 0, pose: Pose::flat(centre[0], centre[1]), size, tree: vec![TreeSurface { surface: SURFACE, offset: [0.0, 0.0], size }], reply: tx });
    rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("a window")
}

fn directs(seen: &[Seen]) -> Vec<u64> {
    seen.iter().filter_map(|s| if let Seen::Direct(_, b) = s { Some(*b) } else { None }).collect()
}

#[test]
fn a_fullscreen_opaque_program_is_scanned_out_and_its_buffers_go_back_only_after_the_display_lets_them_go() {
    let mut r = start();
    r.import(1, drm_format::XRGB8888);
    r.import(2, drm_format::XRGB8888);
    map(&mut r, [400.0, 240.0], [W as f32, H as f32]);
    r.commit(1, 1);
    // The first frame after the map rebuilds the view's list (composed); the next commit goes
    // direct.
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 2);
    assert!(r.wait(Duration::from_secs(2), |_, sh| directs(&sh.seen).contains(&1)), "buffer 1 scanned out: {:?}", r.seen());
    let composed_before = r.seen().iter().filter(|s| matches!(s, Seen::Frame(_))).count();
    // A new frame of the program: scanned out too, nothing composed.
    r.commit(2, 3);
    assert!(r.wait(Duration::from_secs(2), |_, sh| directs(&sh.seen).contains(&2)), "buffer 2 scanned out: {:?}", r.seen());
    // Buffer 1 goes back once the flip that replaced it has happened, not before.
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    std::thread::sleep(Duration::from_millis(20));
    assert!(r.events().iter().any(|e| matches!(e, SurfaceEvent::Release { buffer: 1 })), "buffer 1 released after the display let it go: {:?}", r.events());
    assert!(!r.events().iter().any(|e| matches!(e, SurfaceEvent::Release { buffer: 2 })), "buffer 2 is still shown");
    let composed_after = r.seen().iter().filter(|s| matches!(s, Seen::Frame(_))).count();
    assert_eq!(composed_after, composed_before, "nothing composed while the program is fullscreen: {:?}", r.seen());
    // Frame callbacks still come, at the direct frames' flips.
    assert!(r.events().iter().any(|e| matches!(e, SurfaceEvent::FrameDone { .. })), "frame callbacks: {:?}", r.events());
    let report = r.stop();
    assert!(report.counters.direct_frames >= 2);
}

#[test]
fn a_window_with_alpha_or_not_covering_the_output_is_composed() {
    let mut r = start();
    r.import(1, drm_format::ARGB8888);
    map(&mut r, [400.0, 240.0], [W as f32, H as f32]);
    r.commit(1, 1);
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 2);
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    std::thread::sleep(Duration::from_millis(30));
    assert!(directs(&r.seen()).is_empty(), "a buffer with alpha is composed: {:?}", r.seen());
    r.stop();

    let mut r = start();
    r.import(1, drm_format::XRGB8888);
    // Half a pixel off: not one buffer pixel per device pixel any more.
    map(&mut r, [401.0, 240.0], [W as f32, H as f32]);
    r.commit(1, 1);
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 2);
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    std::thread::sleep(Duration::from_millis(30));
    assert!(directs(&r.seen()).is_empty(), "a window off by a pixel is composed: {:?}", r.seen());
    r.stop();
}

#[test]
fn a_buffer_with_alpha_whose_opaque_region_covers_it_is_scanned_out() {
    let mut r = start();
    r.import(1, drm_format::ARGB8888);
    map(&mut r, [400.0, 240.0], [W as f32, H as f32]);
    // What Vulkan's and most toolkits' opaque windows do: an alpha format, an opaque region over
    // all of the surface.
    r.surface(SurfaceCtl::OpaqueRegion { surface: SURFACE, rects: vec![[0, 0, W as i32, H as i32]] });
    r.commit(1, 1);
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 2);
    assert!(r.wait(Duration::from_secs(2), |_, sh| directs(&sh.seen).contains(&1)), "scanned out: {:?}", r.seen());
    // A region that leaves a strip out: composed again.
    r.surface(SurfaceCtl::OpaqueRegion { surface: SURFACE, rects: vec![[0, 0, W as i32, H as i32 - 1]] });
    let n = r.seen().len();
    r.commit(1, 3);
    assert!(r.wait(Duration::from_secs(2), |_, sh| sh.seen[n..].iter().any(|s| matches!(s, Seen::Frame(_)))), "composed: {:?}", r.seen());
    assert!(directs(&r.seen()[n..]).is_empty());
    r.stop();
}

#[test]
fn a_decoder_buffer_cropped_to_the_output_is_scanned_out_with_its_crop() {
    let mut r = start();
    // 800 × 488: eight padding rows below the picture, cropped away by the program's viewport.
    let (tx, rx) = std::sync::mpsc::channel();
    let desc = DmabufDesc { fourcc: drm_format::XRGB8888, width: W, height: H + 8, modifier: drm_format::MOD_LINEAR, y_inverted: false, planes: vec![DmabufPlane { fd: eventfd(), offset: 0, stride: W * 4 }] };
    r.surface(SurfaceCtl::ImportDmabuf { buffer: 1, desc, reply: Some(tx) });
    rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("imported");
    map(&mut r, [400.0, 240.0], [W as f32, H as f32]);
    let commit = |serial: u64, source: Option<[f32; 4]>| SurfaceCtl::Commit { surface: SURFACE, commit: Commit { serial, attach: Attach::Buffer(1), damage: vec![[0, 0, W as i32, H as i32 + 8]], wants_frame: true, source, ..Default::default() } };
    let crop = Some([0.0, 0.0, W as f32, H as f32]);
    r.surface(commit(1, crop));
    std::thread::sleep(Duration::from_millis(30));
    r.surface(commit(2, crop));
    assert!(r.wait(Duration::from_secs(2), |_, sh| directs(&sh.seen).contains(&1)), "scanned out: {:?}", r.seen());
    // Without the crop the buffer is taller than the output: composed.
    let n = r.seen().len();
    r.surface(commit(3, None));
    assert!(r.wait(Duration::from_secs(2), |_, sh| sh.seen[n..].iter().any(|s| matches!(s, Seen::Frame(_)))), "composed: {:?}", r.seen());
    assert!(directs(&r.seen()[n..]).is_empty());
    r.stop();
}

#[test]
fn a_window_that_covers_the_output_is_told_what_the_plane_scans_out_and_told_again_when_it_stops() {
    use lince_stage::surfaces::SurfaceEvent;
    let mut r = start();
    // Alpha and no opaque region: not scanned out, but it covers the output, so it hears what the
    // plane takes (it may reallocate).
    r.import(1, drm_format::ARGB8888);
    let w = map(&mut r, [400.0, 240.0], [W as f32, H as f32]);
    // The frame that first shows the window rebuilds the view's list; the next one says what the
    // output shows.
    r.commit(1, 1);
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 2);
    let told = |candidate: bool| move |st: &StageStatus, _: &Shared| st.surface_events.lock().unwrap().contains(&SurfaceEvent::Scanout { surface: SURFACE, output: 0, candidate });
    assert!(r.wait(Duration::from_secs(2), told(true)), "told it covers the output");
    let (tx, rx) = std::sync::mpsc::channel();
    r.surface(SurfaceCtl::ScanoutTranche { output: 0, reply: tx });
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).expect("reply"), Some(tranche()));
    // Smaller than the output: told it no longer covers it.
    let small = [W as f32 - 100.0, H as f32];
    r.surface(SurfaceCtl::SetWindowTree { window: w, size: small, tree: vec![TreeSurface { surface: SURFACE, offset: [0.0, 0.0], size: small }] });
    // That frame rebuilds the list; the program's next commit's frame decides.
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 3);
    assert!(r.wait(Duration::from_secs(2), told(false)), "told it no longer covers the output");
    r.stop();
}

#[test]
fn composition_resumes_and_the_plan_is_cleared_when_the_window_moves() {
    let mut r = start();
    r.import(1, drm_format::XRGB8888);
    let w = map(&mut r, [400.0, 240.0], [W as f32, H as f32]);
    r.commit(1, 1);
    std::thread::sleep(Duration::from_millis(30));
    r.commit(1, 2);
    assert!(r.wait(Duration::from_secs(2), |_, sh| !directs(&sh.seen).is_empty()), "scanned out: {:?}", r.seen());
    let n = r.seen().len();
    // The window shrinks: it no longer covers the output.
    let small = [400.0, 240.0];
    r.surface(SurfaceCtl::SetWindowTree { window: w, size: small, tree: vec![TreeSurface { surface: SURFACE, offset: [0.0, 0.0], size: small }] });
    assert!(r.wait(Duration::from_secs(2), |_, sh| sh.seen[n..].iter().any(|s| matches!(s, Seen::Frame(_)))), "composed again: {:?}", r.seen());
    let later = r.seen()[n..].to_vec();
    assert!(later.contains(&Seen::Plan(Vec::new())), "the host's plan is cleared: {later:?}");
    assert!(directs(&later).is_empty(), "nothing direct once it does not cover the output: {later:?}");
    // Buffer 1 is back with its program once the composed frame has replaced it on the display —
    // or still the window's current buffer, sampled by the composed frames.
    r.stop();
}

/// A dmabuf of `w` × `h` (see `dmabuf`), imported as `buffer`.
fn import_sized(r: &mut Running, buffer: u64, fourcc: u32, w: u32, h: u32) {
    let (tx, rx) = std::sync::mpsc::channel();
    let desc = DmabufDesc { fourcc, width: w, height: h, modifier: drm_format::MOD_LINEAR, y_inverted: false, planes: vec![DmabufPlane { fd: eventfd(), offset: 0, stride: w * 4 }] };
    r.surface(SurfaceCtl::ImportDmabuf { buffer, desc, reply: Some(tx) });
    rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("imported");
}

/// Maps a window of one surface, `surface`, at `centre`, `size` units.
fn map_surface(r: &mut Running, surface: u64, centre: [f64; 2], size: [f32; 2]) -> u32 {
    let (tx, rx) = std::sync::mpsc::channel();
    r.surface(SurfaceCtl::MapWindow { workspace: 0, pose: Pose::flat(centre[0], centre[1]), size, tree: vec![TreeSurface { surface, offset: [0.0, 0.0], size }], reply: tx });
    rx.recv_timeout(Duration::from_secs(2)).expect("reply").expect("a window")
}

/// A commit of `buffer` to `surface`, all of it damaged, saying what it shows.
fn commit_as(r: &mut Running, surface: u64, buffer: u64, serial: u64, size: [u32; 2], content_type: ContentType) {
    r.surface(SurfaceCtl::Commit { surface, commit: Commit { serial, attach: Attach::Buffer(buffer), damage: vec![[0, 0, size[0] as i32, size[1] as i32]], wants_frame: true, content_type, ..Default::default() } });
}

/// Commits as `commit_as` and waits until a frame that latched it went out (its frame callback).
fn commit_shown(r: &mut Running, surface: u64, buffer: u64, serial: u64, size: [u32; 2], content_type: ContentType) {
    let dones = |st: &StageStatus| st.surface_events.lock().unwrap().iter().filter(|e| matches!(e, SurfaceEvent::FrameDone { surface: s, .. } if *s == surface)).count();
    let before = dones(&r.status);
    commit_as(r, surface, buffer, serial, size, content_type);
    assert!(r.wait(Duration::from_secs(2), |st, _| dones(st) > before), "a frame showed buffer {buffer}: {:?}", r.seen());
}

fn overlay_commits(seen: &[Seen]) -> Vec<Vec<u64>> {
    seen.iter().filter_map(|s| if let Seen::Overlays(_, b) = s { Some(b.clone()) } else { None }).collect()
}

/// A 320 × 180 video window whose device rectangle is (40, 60) to (360, 240).
const VIDEO: [u32; 2] = [320, 180];
const VIDEO_AT: [f64; 2] = [200.0, 150.0];

#[test]
fn a_video_window_goes_on_an_overlay_plane_and_its_next_frames_go_out_alone() {
    let mut r = start();
    for b in 1..=4 {
        import_sized(&mut r, b, drm_format::XRGB8888, VIDEO[0], VIDEO[1]);
    }
    map_surface(&mut r, SURFACE, VIDEO_AT, [VIDEO[0] as f32, VIDEO[1] as f32]);
    // The frame that first shows the window rebuilds the view's list; the next one is composed
    // with the window on an overlay plane, where it lands on the output.
    commit_shown(&mut r, SURFACE, 1, 1, VIDEO, ContentType::Video);
    commit_as(&mut r, SURFACE, 2, 2, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |_, sh| sh.seen.iter().any(|s| matches!(s, Seen::Carried(_, b) if b == &vec![2]))), "a composed frame carries the overlay: {:?}", r.seen());
    assert!(r.seen().contains(&Seen::Dst(vec![(2, [40, 60, 320, 180])])), "where it lands: {:?}", r.seen());
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    // Its next frames: the overlay alone, nothing composed.
    let composed = r.seen().iter().filter(|s| matches!(s, Seen::Frame(_))).count();
    commit_as(&mut r, SURFACE, 3, 3, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |_, sh| overlay_commits(&sh.seen).contains(&vec![3])), "buffer 3 alone on the overlay: {:?}", r.seen());
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    commit_as(&mut r, SURFACE, 4, 4, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |_, sh| overlay_commits(&sh.seen).contains(&vec![4])), "buffer 4 alone on the overlay: {:?}", r.seen());
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(r.seen().iter().filter(|s| matches!(s, Seen::Frame(_))).count(), composed, "nothing composed for the video's frames: {:?}", r.seen());
    // A buffer goes back once the commit that replaced it on the plane has flipped; the one shown
    // stays the display's.
    let events = r.events();
    for b in [2, 3] {
        assert!(events.iter().any(|e| matches!(e, SurfaceEvent::Release { buffer } if *buffer == b)), "buffer {b} released after the display let it go: {events:?}");
    }
    assert!(!events.iter().any(|e| matches!(e, SurfaceEvent::Release { buffer: 4 })), "buffer 4 is on the plane: {events:?}");
    assert!(events.iter().filter(|e| matches!(e, SurfaceEvent::FrameDone { .. })).count() >= 3, "frame callbacks with each frame: {events:?}");
    let report = r.stop();
    assert!(report.counters.overlay_frames >= 2, "{:?}", report.counters);
}

#[test]
fn a_window_that_shows_no_video_or_has_alpha_or_a_host_without_overlay_planes_is_composed() {
    for (fourcc, content, overlay_planes, why) in [
        (drm_format::XRGB8888, ContentType::None, true, "not a video or a game"),
        (drm_format::ARGB8888, ContentType::Video, true, "alpha"),
        (drm_format::XRGB8888, ContentType::Video, false, "no overlay planes"),
    ] {
        let mut r = start_with(overlay_planes);
        for b in 1..=3 {
            import_sized(&mut r, b, fourcc, VIDEO[0], VIDEO[1]);
        }
        map_surface(&mut r, SURFACE, VIDEO_AT, [VIDEO[0] as f32, VIDEO[1] as f32]);
        commit_shown(&mut r, SURFACE, 1, 1, VIDEO, content);
        commit_shown(&mut r, SURFACE, 2, 2, VIDEO, content);
        assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
        let n = r.seen().len();
        commit_as(&mut r, SURFACE, 3, 3, VIDEO, content);
        assert!(r.wait(Duration::from_secs(2), |_, sh| sh.seen[n..].iter().any(|s| matches!(s, Seen::Frame(_)))), "{why}: composed: {:?}", r.seen());
        let seen = r.seen();
        assert!(overlay_commits(&seen).is_empty() && !seen.iter().any(|s| matches!(s, Seen::Carried(..))), "{why}: no overlay: {seen:?}");
        if overlay_planes {
            assert!(!seen.iter().any(|s| matches!(s, Seen::Plan(b) if !b.is_empty())), "{why}: not offered: {seen:?}");
        }
        r.stop();
    }
}

#[test]
fn a_video_window_leaves_its_overlay_when_a_window_is_drawn_above_it_and_comes_back_when_it_goes() {
    const OTHER: u64 = 6;
    let mut r = start();
    for b in 1..=6 {
        import_sized(&mut r, b, drm_format::XRGB8888, VIDEO[0], VIDEO[1]);
    }
    import_sized(&mut r, 20, drm_format::ARGB8888, 100, 100);
    map_surface(&mut r, SURFACE, VIDEO_AT, [VIDEO[0] as f32, VIDEO[1] as f32]);
    commit_shown(&mut r, SURFACE, 1, 1, VIDEO, ContentType::Video);
    commit_as(&mut r, SURFACE, 2, 2, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |_, sh| sh.seen.iter().any(|s| matches!(s, Seen::Carried(_, b) if b == &vec![2]))), "on the overlay: {:?}", r.seen());
    // A window mapped above it, far from it: the video stays on its overlay.
    map_surface(&mut r, OTHER, [600.0, 400.0], [100.0, 100.0]);
    commit_shown(&mut r, OTHER, 20, 1, [100, 100], ContentType::None);
    commit_as(&mut r, SURFACE, 3, 3, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |_, sh| overlay_commits(&sh.seen).contains(&vec![3]) || sh.seen.iter().any(|s| matches!(s, Seen::Carried(_, b) if b == &vec![3]))), "still on the overlay: {:?}", r.seen());
    // A window above it over its rectangle: the video is composed again.
    let n = r.seen().len();
    let w = map_surface(&mut r, OTHER + 1, [200.0, 150.0], [100.0, 100.0]);
    commit_shown(&mut r, SURFACE, 4, 4, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |s, _| s.idle[0].load(Ordering::Relaxed)));
    std::thread::sleep(Duration::from_millis(20));
    let later = r.seen()[n..].to_vec();
    assert!(later.iter().any(|s| matches!(s, Seen::Frame(_))), "composed: {later:?}");
    assert!(!overlay_commits(&later).contains(&vec![4]) && !later.iter().any(|s| matches!(s, Seen::Carried(_, b) if b.contains(&4))), "not on an overlay under a window: {later:?}");
    // The window above goes: back on the overlay.
    r.surface(SurfaceCtl::UnmapWindow { window: w });
    commit_shown(&mut r, SURFACE, 5, 5, VIDEO, ContentType::Video);
    commit_as(&mut r, SURFACE, 6, 6, VIDEO, ContentType::Video);
    assert!(r.wait(Duration::from_secs(2), |_, sh| overlay_commits(&sh.seen).contains(&vec![6]) || sh.seen.iter().any(|s| matches!(s, Seen::Carried(_, b) if b == &vec![6]))), "back on the overlay: {:?}", r.seen());
    r.stop();
}
