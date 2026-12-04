//! When programs hear they may draw (DR-37): a program's frame callback goes out with the frame
//! that shows its commit — when that frame is submitted — not at the frame's flip, so its next
//! commit has a whole refresh until the latch of the frame after, whatever the output's lead.
//! Presentation feedback still waits for the flip.
//!
//! Runs the real Stage loop on the null host (no GPU), wrapped in a host that can hold back its
//! flips: a callback that arrives while the frame's flip is held back was sent before the flip.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::host::null::NullHost;
use lince_stage::host::{
    AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo,
};
use lince_stage::scene::damage::Region;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageReport, StageStatus};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format,
};
use lince_stage::sync::{Sender, ThreadStats, mailbox};
use lince_stage::time::Ns;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const W: u32 = 640;
const H: u32 = 400;
const SURFACE: u64 = 9;
/// The longest any wait here may take on a loaded machine (DS-37).
const PATIENCE: Duration = Duration::from_secs(5);

/// The null host whose flips (and the target-ready events that follow them) can be held back.
/// Letting them go writes `release`, one of the host's sources, so the Stage polls it again.
struct HeldFlips {
    inner: NullHost,
    hold: Arc<AtomicBool>,
    held: Vec<HostEvent>,
    release: Arc<OwnedFd>,
}

impl Host for HeldFlips {
    fn outputs(&self) -> &[OutputDesc] {
        self.inner.outputs()
    }
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        let mut fds = self.inner.sources();
        fds.push(self.release.as_fd());
        fds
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
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&*self.release, &mut buf);
        let at = events.len();
        self.inner.poll(now, events);
        if self.hold.load(Ordering::Acquire) {
            self.held.extend(events.drain(at..));
        } else if !self.held.is_empty() {
            let fresh: Vec<HostEvent> = events.drain(at..).collect();
            events.append(&mut self.held);
            events.extend(fresh);
        }
    }
}

struct Running {
    ctl: Sender<StageCtl>,
    status: Arc<StageStatus>,
    hold: Arc<AtomicBool>,
    release: Arc<OwnedFd>,
    join: std::thread::JoinHandle<Result<StageReport, String>>,
    _content: lince_wire::ContentEnds,
}

impl Running {
    fn wait(&self, what: &str, pred: impl Fn(&StageStatus) -> bool) {
        let end = Instant::now() + PATIENCE;
        while !pred(&self.status) {
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; events {:?}",
                self.events()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn events(&self) -> Vec<SurfaceEvent> {
        self.status.surface_events.lock().unwrap().clone()
    }

    fn count(&self, pred: impl Fn(&SurfaceEvent) -> bool) -> usize {
        self.status
            .surface_events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| pred(e))
            .count()
    }

    fn surface(&mut self, op: SurfaceCtl) {
        self.ctl.send(StageCtl::Surface(op));
    }

    fn commit(&mut self, buffer: u64, serial: u64) {
        let commit = Commit {
            serial,
            attach: Attach::Buffer(buffer),
            damage: vec![[0, 0, 200, 100]],
            wants_frame: true,
            wants_feedback: true,
            ..Default::default()
        };
        self.surface(SurfaceCtl::Commit {
            surface: SURFACE,
            commit,
        });
    }

    /// A commit that only asks for a frame callback: no new buffer, nothing damaged.
    fn ask_frame(&mut self, serial: u64) {
        self.surface(SurfaceCtl::Commit {
            surface: SURFACE,
            commit: Commit {
                serial,
                attach: Attach::Unchanged,
                wants_frame: true,
                ..Default::default()
            },
        });
    }

    /// Lets the held flips go, and wakes the Stage to take them.
    fn let_go(&self) {
        self.hold.store(false, Ordering::Release);
        rustix::io::write(&*self.release, &1u64.to_ne_bytes()).expect("write eventfd");
    }

    fn stop(mut self) -> StageReport {
        self.let_go();
        self.ctl.send(StageCtl::Stop);
        self.join.join().expect("stage thread").expect("stage")
    }
}

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

fn start() -> Running {
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    let status = Arc::new(StageStatus::default());
    let hold = Arc::new(AtomicBool::new(false));
    let release = Arc::new(eventfd());
    let wake = stage_ends.wake.clone();
    let (raster_tx, raster_req) = mailbox(64, None);
    let (raster_done, raster_rx) = mailbox(64, Some(wake.clone()));
    let (ctl, ctl_rx) = mailbox::<StageCtl>(4096, Some(wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let (st, h, rel) = (status.clone(), hold.clone(), release.clone());
    let join = std::thread::Builder::new()
        .name("stage".into())
        .spawn(move || -> Result<StageReport, String> {
            let _keep = (raster_req, raster_done);
            let outputs = [HeadlessOutput {
                name: "C".into(),
                width: W,
                height: H,
                period_ns: 16_666_667,
                scale: 1.0,
                phase_offset_ns: 0,
            }];
            let inner = NullHost::new(&outputs).map_err(|e| e.to_string())?;
            let host = HeldFlips {
                inner,
                hold: h,
                held: Vec::new(),
                release: rel,
            };
            let (mut stage, _grants) =
                Stage::new_null(host, links, StageConfig::default(), ThreadStats::new(), st)
                    .map_err(|e| e.to_string())?;
            let ws = stage.add_workspace();
            let view = stage.add_view(0, ws);
            stage.set_camera(view, [0.0, 0.0], 1.0);
            let report = stage.run();
            stage.shutdown();
            Ok(report)
        })
        .unwrap();
    let mut r = Running {
        ctl,
        status,
        hold,
        release,
        join,
        _content: content,
    };
    r.wait("the first frame's flip", |s| {
        s.flips[0].load(Ordering::Relaxed) >= 1 && s.idle[0].load(Ordering::Relaxed)
    });
    for buffer in [1, 2, 3] {
        let desc = DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: 200,
            height: 100,
            modifier: drm_format::MOD_LINEAR,
            y_inverted: false,
            planes: vec![DmabufPlane {
                fd: eventfd(),
                offset: 0,
                stride: 800,
            }],
        };
        let (tx, rx) = std::sync::mpsc::channel();
        r.surface(SurfaceCtl::ImportDmabuf {
            buffer,
            desc,
            reply: Some(tx),
        });
        rx.recv_timeout(PATIENCE).expect("reply").expect("imported");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    r.surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: SURFACE,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    });
    rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    r
}

fn frame_done(e: &SurfaceEvent) -> bool {
    matches!(
        e,
        SurfaceEvent::FrameDone {
            surface: SURFACE,
            ..
        }
    )
}

fn presented_through(e: &SurfaceEvent, serial: u64) -> bool {
    matches!(*e, SurfaceEvent::Presented { surface: SURFACE, through, .. } if through >= serial)
}

#[test]
fn a_programs_frame_callback_goes_out_with_the_frame_and_its_feedback_at_the_flip() {
    let mut r = start();
    r.commit(1, 1);
    r.wait("the first callback", |_| r.count(frame_done) >= 1);
    r.wait("the first presentation", |_| {
        r.count(|e| presented_through(e, 1)) >= 1
    });
    r.wait("idle", |s| s.idle[0].load(Ordering::Relaxed));

    let flips = r.status.flips[0].load(Ordering::Relaxed);
    r.hold.store(true, Ordering::Release);
    let callbacks = r.count(frame_done);
    r.commit(2, 2);
    r.wait("the callback of commit 2 before its flip", |_| {
        r.count(frame_done) > callbacks
    });
    assert_eq!(
        r.status.flips[0].load(Ordering::Relaxed),
        flips,
        "the frame's flip is still held back"
    );
    assert_eq!(
        r.count(|e| presented_through(e, 2)),
        0,
        "feedback waits for the flip: {:?}",
        r.events()
    );

    r.commit(3, 3);
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(
        r.count(|e| presented_through(e, 2)),
        0,
        "nothing presented while flips are held"
    );

    r.let_go();
    r.wait("commit 2 presented", |_| {
        r.count(|e| presented_through(e, 2)) >= 1
    });
    r.wait("commit 3 presented", |_| {
        r.count(|e| presented_through(e, 3)) >= 1
    });
    r.wait("the callback of commit 3", |_| {
        r.count(frame_done) >= callbacks + 2
    });
    let report = r.stop();
    assert!(
        report.frame_totals[0] >= 3,
        "frames: {:?}",
        report.frame_totals
    );
}

#[test]
fn a_frame_asked_for_with_nothing_new_is_answered_by_the_next_frame_without_a_flip() {
    let mut r = start();
    r.commit(1, 1);
    r.wait("the first callback", |_| r.count(frame_done) >= 1);
    r.wait("idle", |s| s.idle[0].load(Ordering::Relaxed));
    r.hold.store(true, Ordering::Release);
    let (callbacks, submissions) = (
        r.count(frame_done),
        r.status.submissions.load(Ordering::Relaxed),
    );
    r.ask_frame(2);
    r.wait("the callback of a frame request", |_| {
        r.count(frame_done) > callbacks
    });
    assert_eq!(
        r.status.submissions.load(Ordering::Relaxed),
        submissions,
        "nothing composed for it"
    );
    r.stop();
}
