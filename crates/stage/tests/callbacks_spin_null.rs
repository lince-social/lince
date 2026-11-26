//! Frame callbacks are paced by the refresh on a host that shows at once when idle (DR-52): a
//! program that commits again on every `frame` done — with nothing new, or with a new buffer — gets
//! at most one done per refresh, never a commit → done → commit spin (the Firefox finding of 26
//! November: about 90 dones per output frame nested). Runs the real Stage loop on the null host,
//! wrapped so that it shows a frame as soon as it gets one while idle, as the nested host does.

use lince_stage::gpu::TargetImage;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::host::null::NullHost;
use lince_stage::host::{AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo};
use lince_stage::scene::damage::Region;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageStatus};
use lince_stage::surfaces::{Attach, Commit, ShmDesc, SurfaceEvent, TreeSurface, drm_format};
use lince_stage::sync::{ThreadStats, mailbox};
use lince_stage::time::Ns;
use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The null host, but showing a frame at once while idle (`OutputDesc::shows_at_once_when_idle`).
struct AtOnce {
    inner: NullHost,
    descs: Vec<OutputDesc>,
}

impl Host for AtOnce {
    fn outputs(&self) -> &[OutputDesc] {
        &self.descs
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
        self.inner.present(o, frame, damage, cursor);
    }
    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns) {
        self.inner.frame_completed(o, serial, t_done);
    }
    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        self.inner.poll(now, events);
    }
}

const PERIOD: u64 = 16_666_667;

fn shm() -> ShmDesc {
    ShmDesc { width: 64, height: 64, stride: 256, fourcc: drm_format::ARGB8888, bytes_per_pixel: 4, copy: Arc::new(|_, _, _| true) }
}

/// Dones received during `secs` while the client commits again on each done, with a new buffer
/// when `buffers`.
fn dones_while_spinning(buffers: bool, secs: f64) -> (u64, u64) {
    let output = HeadlessOutput { name: "A".into(), width: 800, height: 480, period_ns: PERIOD, scale: 1.0, phase_offset_ns: 0 };
    let (stage_ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let status = Arc::new(StageStatus::default());
    let wake = stage_ends.wake.clone();
    let (raster_tx, raster_req) = mailbox(64, None);
    let (raster_done, raster_rx) = mailbox(64, Some(wake.clone()));
    let (mut ctl, ctl_rx) = mailbox::<StageCtl>(4096, Some(wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let st = status.clone();
    let join = std::thread::spawn(move || {
        let _keep = (raster_req, raster_done);
        let inner = NullHost::new(&[output]).expect("null host");
        let mut descs = inner.outputs().to_vec();
        descs[0].shows_at_once_when_idle = true;
        let (mut s, _grants) = Stage::new_null(AtOnce { inner, descs }, links, StageConfig::default(), ThreadStats::new(), st).expect("stage");
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let report = s.run();
        s.shutdown();
        report
    });
    let _ = TargetImage::null;
    let (tx, rx) = mpsc::channel();
    ctl.send(StageCtl::Surface(SurfaceCtl::MapWindow { workspace: 0, pose: Pose::flat(0.0, 0.0), size: [64.0, 64.0], tree: vec![TreeSurface { surface: 1, offset: [0.0, 0.0], size: [64.0, 64.0] }], reply: tx }));
    rx.recv_timeout(Duration::from_secs(30)).expect("reply").expect("a window");
    for b in 1..=2 {
        ctl.send(StageCtl::Surface(SurfaceCtl::ImportShm { buffer: b, desc: shm(), reply: None }));
    }
    let dones = |status: &StageStatus| status.surface_events.lock().unwrap().iter().filter(|e| matches!(e, SurfaceEvent::FrameDone { surface: 1, .. })).count() as u64;
    let mut serial = 1;
    ctl.send(StageCtl::Surface(SurfaceCtl::Commit { surface: 1, commit: Commit { serial, attach: Attach::Buffer(1), damage: vec![[0, 0, 64, 64]], wants_frame: true, ..Default::default() } }));
    let deadline = Instant::now() + Duration::from_secs(30);
    while dones(&status) == 0 {
        assert!(Instant::now() < deadline, "the first done");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (d0, t0) = (dones(&status), Instant::now());
    // The first done is answered at once, as every later one is.
    let mut seen = d0 - 1;
    while t0.elapsed().as_secs_f64() < secs {
        let d = dones(&status);
        if d > seen {
            seen = d;
            serial += 1;
            let attach = if buffers { Attach::Buffer(1 + serial % 2) } else { Attach::Unchanged };
            let damage = if buffers { vec![[0, 0, 64, 64]] } else { Vec::new() };
            ctl.send(StageCtl::Surface(SurfaceCtl::Commit { surface: 1, commit: Commit { serial, attach, damage, wants_frame: true, ..Default::default() } }));
        }
        std::thread::yield_now();
    }
    let elapsed_ns = t0.elapsed().as_nanos() as u64;
    let got = dones(&status) - d0;
    ctl.send(StageCtl::Stop);
    join.join().expect("stage thread");
    (got, elapsed_ns / PERIOD)
}

#[test]
fn a_client_that_commits_nothing_new_on_every_done_gets_one_done_per_refresh() {
    let (got, refreshes) = dones_while_spinning(false, 0.5);
    assert!(got >= refreshes / 2 && got <= refreshes + 2, "{got} dones over {refreshes} refreshes");
}

#[test]
fn a_client_that_commits_a_new_buffer_on_every_done_is_held_to_the_refresh() {
    let (got, refreshes) = dones_while_spinning(true, 0.5);
    assert!(got >= refreshes / 2 && got <= refreshes + 2, "{got} dones over {refreshes} refreshes");
}
