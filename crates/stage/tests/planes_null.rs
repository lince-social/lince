//! The plane step (P-11; `04c` C4 and C7): a fullscreen program's buffer goes to the display's
//! primary plane as it is and the Stage composes nothing; the buffer goes back to its program only
//! once the display gives it up; composition resumes as soon as anything else must be shown.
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
use lince_stage::surfaces::{Attach, Commit, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format};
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
}

#[derive(Default)]
struct Shared {
    seen: Vec<Seen>,
}

/// The null host with display planes: a candidate covering the whole output 1:1 and opaque goes
/// direct; a buffer stops being shown at the flip of the next commit and is given back then.
struct PlaneHost {
    inner: NullHost,
    shared: Arc<Mutex<Shared>>,
    next_direct: Option<u64>,
    shown: Option<u64>,
    /// Buffers that stop being shown when frame `serial` flips.
    leaving: Vec<(u64, u64)>,
    released: Vec<u64>,
}

impl PlaneHost {
    fn replaced_by(&mut self, serial: u64, next: Option<u64>) {
        if let Some(old) = self.shown
            && Some(old) != next
        {
            self.leaving.push((serial, old));
        }
        self.shown = next;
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
        self.shared.lock().unwrap().seen.push(Seen::Frame(frame.serial));
        self.replaced_by(frame.serial, None);
        self.inner.present(o, frame, damage, cursor);
    }
    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns) {
        self.inner.frame_completed(o, serial, t_done);
    }
    fn plan_planes(&mut self, _o: OutputId, candidates: &[PlaneCandidate<'_>]) -> PlanePlan {
        self.shared.lock().unwrap().seen.push(Seen::Plan(candidates.iter().map(|c| c.buffer).collect()));
        self.next_direct = candidates.first().filter(|c| c.opaque && c.dst == [0, 0, W as i32, H as i32] && c.src == [0, 0, W, H] && c.dmabuf.width == W).map(|c| c.buffer);
        PlanePlan { direct: self.next_direct, overlays: Vec::new() }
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
            let host = PlaneHost { inner, shared: sh, next_direct: None, shown: None, leaving: Vec::new(), released: Vec::new() };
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
    let told = |candidate: bool| move |st: &StageStatus, _: &Shared| st.surface_events.lock().unwrap().iter().any(|e| *e == SurfaceEvent::Scanout { surface: SURFACE, output: 0, candidate });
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
