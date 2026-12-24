use lince_stage::gpu::TargetImage;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::host::null::NullHost;
use lince_stage::host::{
    AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo,
};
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
        let start = events.len();
        self.inner.poll(now, events);
        let mut k = start;
        while k < events.len() {
            if matches!(events[k], HostEvent::TargetReady { .. }) {
                events.remove(k);
            } else {
                k += 1;
            }
        }
    }
}

const PERIOD: u64 = 16_666_667;

fn shm() -> ShmDesc {
    ShmDesc {
        width: 64,
        height: 64,
        stride: 256,
        fourcc: drm_format::ARGB8888,
        bytes_per_pixel: 4,
        copy: Arc::new(|_, _, _| true),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Client {
    Callback,
    Buffer,
    Alternate,
}

type Ctl = lince_stage::sync::Sender<StageCtl>;

fn start() -> (
    Ctl,
    Arc<StageStatus>,
    std::thread::JoinHandle<lince_stage::stage::StageReport>,
) {
    let output = HeadlessOutput {
        name: "A".into(),
        width: 800,
        height: 480,
        period_ns: PERIOD,
        scale: 1.0,
        phase_offset_ns: 0,
    };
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
        let (mut s, _grants) = Stage::new_null(
            AtOnce { inner, descs },
            links,
            StageConfig::default(),
            ThreadStats::new(),
            st,
        )
        .expect("stage");
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let report = s.run();
        s.shutdown();
        report
    });
    let _ = TargetImage::null;
    let (tx, rx) = mpsc::channel();
    ctl.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [64.0, 64.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [64.0, 64.0],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(30))
        .expect("reply")
        .expect("a window");
    for b in 1..=2 {
        ctl.send(StageCtl::Surface(SurfaceCtl::ImportShm {
            buffer: b,
            desc: shm(),
            reply: None,
        }));
    }
    (ctl, status, join)
}

fn dones(status: &StageStatus) -> u64 {
    status
        .surface_events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, SurfaceEvent::FrameDone { surface: 1, .. }))
        .count() as u64
}

fn commit(ctl: &mut Ctl, serial: u64, buffer: bool) {
    let attach = if buffer {
        Attach::Buffer(1 + serial % 2)
    } else {
        Attach::Unchanged
    };
    let damage = if buffer {
        vec![[0, 0, 64, 64]]
    } else {
        Vec::new()
    };
    ctl.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 1,
        commit: Commit {
            serial,
            attach,
            damage,
            wants_frame: true,
            ..Default::default()
        },
    }));
}

fn wait_done(status: &StageStatus, seen: u64, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while dones(status) <= seen {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn dones_while_spinning(client: Client, secs: f64) -> (u64, u64) {
    let (mut ctl, status, join) = start();
    let mut serial = 1;
    commit(&mut ctl, serial, true);
    wait_done(&status, 0, "the first done");
    let (d0, t0) = (dones(&status), Instant::now());
    let mut seen = d0 - 1;
    while t0.elapsed().as_secs_f64() < secs {
        let d = dones(&status);
        if d > seen {
            seen = d;
            serial += 1;
            let buffer = match client {
                Client::Callback => false,
                Client::Buffer => true,
                Client::Alternate => serial % 2 == 1,
            };
            commit(&mut ctl, serial, buffer);
        }
        std::thread::yield_now();
    }
    let elapsed_ns = t0.elapsed().as_nanos() as u64;
    let got = dones(&status) - d0;
    ctl.send(StageCtl::Stop);
    join.join().expect("stage thread");
    eprintln!(
        "{client:?}: {got} dones over {} refreshes",
        elapsed_ns / PERIOD
    );
    (got, elapsed_ns / PERIOD)
}

#[test]
fn a_client_that_commits_nothing_new_on_every_done_gets_one_done_per_refresh() {
    let (got, refreshes) = dones_while_spinning(Client::Callback, 0.5);
    assert!(
        got >= refreshes * 2 / 3 && got <= refreshes + 2,
        "{got} dones over {refreshes} refreshes"
    );
}

#[test]
fn a_client_that_commits_a_new_buffer_on_every_done_is_held_to_the_refresh() {
    let (got, refreshes) = dones_while_spinning(Client::Buffer, 0.5);
    assert!(
        got >= refreshes / 2 && got <= refreshes + 2,
        "{got} dones over {refreshes} refreshes"
    );
}

#[test]
fn a_callback_asked_for_while_a_frame_is_in_flight_is_answered_at_the_next_refresh() {
    let (got, refreshes) = dones_while_spinning(Client::Alternate, 0.5);
    assert!(
        got >= refreshes * 2 / 3 && got <= refreshes + 2,
        "{got} dones over {refreshes} refreshes"
    );
}

#[test]
fn an_idle_output_answers_a_callback_only_commit_within_a_refresh() {
    let (mut ctl, status, join) = start();
    commit(&mut ctl, 1, true);
    wait_done(&status, 0, "the first done");
    std::thread::sleep(Duration::from_millis(100));
    let before = dones(&status);
    let t = Instant::now();
    commit(&mut ctl, 2, false);
    wait_done(
        &status,
        before,
        "the done of a callback-only commit on an idle output",
    );
    let waited = t.elapsed();
    assert!(
        waited < Duration::from_millis(60),
        "answered after {waited:?}"
    );
    ctl.send(StageCtl::Stop);
    join.join().expect("stage thread");
}
