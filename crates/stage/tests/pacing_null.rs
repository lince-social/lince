//! A program that paces on its frame callbacks keeps the display's rate (render's DR-62): any
//! half-rate pattern with spare frame budget breaks within a few frames.
//!
//! The Program's park-mode table found Firefox `--kiosk` inside lince-interface locked at 30 Hz for a
//! whole run after a late start (26 November, fast-r8, run 1): the callback of its callback-only
//! commit was answered at a quiet output's late latch (class Partial, about 2 ms before the vblank)
//! while its buffers' frames latched at the full frame's lead (about 9 ms, a slow GPU). Its
//! callbacks then came 9.7 and 23.8 ms apart in turn, and a buffer drawn on the late one made only
//! the latch after next.
//!
//! The Stage runs on the null host wrapped to show a frame at once while idle, as the nested host
//! does, with a full-screen window, and simulated GPU times (7.5 ms a frame: the full frame's lead
//! about 9 ms, as on the GPU at its low clock). The client draws Firefox's way: a buffer commit
//! without a callback, then a callback-only commit, 1.6 ms after each done it draws on.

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
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format,
};
use lince_stage::sync::{ThreadStats, mailbox};
use lince_stage::time::Ns;
use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PERIOD: u64 = 16_666_667;
const MS: u64 = 1_000_000;
const W: u32 = 800;
const H: u32 = 480;

/// The null host, showing a frame at once while idle and reporting no `TargetReady` after a flip,
/// as the nested host does (`callbacks_spin_null`'s host).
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

type Ctl = lince_stage::sync::Sender<StageCtl>;

fn eventfd() -> std::os::fd::OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

/// A Stage on the at-once null host whose frames take `gpu_script` then `gpu_steady` ns on the
/// simulated GPU, with one full-screen window (surface 1) and two buffers (1, 2).
fn start(
    gpu_script: &[u64],
    gpu_steady: u64,
) -> (
    Ctl,
    Arc<StageStatus>,
    std::thread::JoinHandle<lince_stage::stage::StageReport>,
) {
    let output = HeadlessOutput {
        name: "P".into(),
        width: W,
        height: H,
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
    let script = gpu_script.to_vec();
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
        s.simulate_gpu_ns(&script, gpu_steady);
        let report = s.run();
        s.shutdown();
        report
    });
    let _ = TargetImage::null;
    let (tx, rx) = mpsc::channel();
    let size = [W as f32, H as f32];
    ctl.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size,
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size,
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(30))
        .expect("reply")
        .expect("a window");
    for buffer in 1..=2 {
        let (tx, rx) = mpsc::channel();
        let desc = DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: W,
            height: H,
            modifier: drm_format::MOD_LINEAR,
            y_inverted: false,
            planes: vec![DmabufPlane {
                fd: eventfd(),
                offset: 0,
                stride: W * 4,
            }],
        };
        ctl.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer,
            desc,
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(30))
            .expect("reply")
            .expect("imported");
    }
    (ctl, status, join)
}

/// When the client draws on a done.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Client {
    /// On every done but one, which it skips a second in (the coordinator's case: one skipped
    /// callback, then a draw on each done).
    SkipOne,
    /// Like Firefox in the run: it skips one callback a second in, then every one that comes less
    /// than 10 ms after its last draw (it drew 1.2–2 ms after callbacks ≥ 15 ms after its draw and
    /// skipped those 8 ms after).
    NotTooSoon,
}

/// What one run saw: buffers presented in its last second, and a trace of its last 300 ms.
struct Run {
    rate: f64,
    trace: String,
}

/// Runs the client for `secs`. Each buffer is ready `ready_after` after its commit (its fence is
/// signalled then, as a program's GPU work would; zero: no fence).
fn run(
    client: Client,
    gpu_script: &[u64],
    gpu_steady: u64,
    ready_after: Duration,
    secs: f64,
) -> Run {
    let (mut ctl, status, join) = start(gpu_script, gpu_steady);
    let (fence_tx, fence_rx) = mpsc::channel::<(std::os::fd::OwnedFd, Instant)>();
    let signaller = std::thread::spawn(move || {
        while let Ok((fd, at)) = fence_rx.recv() {
            let left = at.saturating_duration_since(Instant::now());
            std::thread::sleep(left);
            let _ = rustix::io::write(&fd, &1u64.to_ne_bytes());
        }
    });
    let t0 = Instant::now();
    let (mut serial, mut seen) = (0u64, 0usize);
    let mut buffer = 1u64;
    let mut skipped = false;
    let mut skip_at: Option<Instant> = None;
    let mut last_draw: Option<Instant> = None;
    let (mut presented, mut dones, mut draws) = (Vec::new(), Vec::new(), Vec::new());
    let draw = |ctl: &mut Ctl, serial: &mut u64, buffer: &mut u64| {
        *serial += 1;
        let ready = (!ready_after.is_zero()).then(|| {
            let fd = eventfd();
            let _ = fence_tx.send((fd.try_clone().expect("dup"), Instant::now() + ready_after));
            fd
        });
        let commit = Commit {
            serial: *serial,
            attach: Attach::Buffer(*buffer),
            damage: vec![[0, 0, W as i32, H as i32]],
            ready,
            wants_feedback: true,
            ..Default::default()
        };
        ctl.send(StageCtl::Surface(SurfaceCtl::Commit { surface: 1, commit }));
        *serial += 1;
        ctl.send(StageCtl::Surface(SurfaceCtl::Commit {
            surface: 1,
            commit: Commit {
                serial: *serial,
                attach: Attach::Unchanged,
                wants_frame: true,
                ..Default::default()
            },
        }));
        *buffer = 3 - *buffer;
    };
    draw(&mut ctl, &mut serial, &mut buffer);
    last_draw = last_draw.or(Some(Instant::now()));
    while t0.elapsed().as_secs_f64() < secs {
        let events: Vec<SurfaceEvent> = {
            let all = status.surface_events.lock().expect("events");
            let new = all[seen.min(all.len())..].to_vec();
            seen = all.len();
            new
        };
        for e in events {
            match e {
                SurfaceEvent::Presented { surface: 1, .. } => presented.push(Instant::now()),
                SurfaceEvent::FrameDone { surface: 1, .. } => {
                    let now = Instant::now();
                    dones.push(now);
                    let skip_one = !skipped && t0.elapsed() > Duration::from_secs(1);
                    skipped |= skip_one;
                    if skip_one {
                        skip_at = Some(now);
                    }
                    let draws_now = !skip_one
                        && match client {
                            Client::SkipOne => true,
                            Client::NotTooSoon => last_draw
                                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(10)),
                        };
                    if draws_now {
                        std::thread::sleep(
                            Duration::from_micros(1600).saturating_sub(now.elapsed()),
                        );
                        draw(&mut ctl, &mut serial, &mut buffer);
                        last_draw = Some(Instant::now());
                        draws.push(Instant::now());
                    } else {
                        serial += 1;
                        ctl.send(StageCtl::Surface(SurfaceCtl::Commit {
                            surface: 1,
                            commit: Commit {
                                serial,
                                attach: Attach::Unchanged,
                                wants_frame: true,
                                ..Default::default()
                            },
                        }));
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_micros(100));
    }
    ctl.send(StageCtl::Stop);
    let report = join.join().expect("stage thread");
    drop(fence_tx);
    signaller.join().expect("signaller");
    let end = Instant::now();
    let rate = presented
        .iter()
        .filter(|&&t| end.duration_since(t) <= Duration::from_secs(1))
        .count() as f64;
    #[cfg(feature = "measure")]
    let now_ns = lince_stage::time::now_ns();
    #[cfg(feature = "measure")]
    let frames = report.frames.first().cloned().unwrap_or_default();
    #[cfg(not(feature = "measure"))]
    let _ = report;
    let mut trace = String::new();
    let mut window = |name: &str, base: Instant, from: f64, to: f64, sign: f64| {
        let rel = |t: Instant| {
            sign * (if t >= base {
                t.duration_since(base).as_secs_f64()
            } else {
                -base.duration_since(t).as_secs_f64()
            }) * 1e3
        };
        let pick = |ts: &[Instant]| {
            ts.iter()
                .map(|&t| rel(t))
                .filter(|&x| x >= from && x <= to)
                .map(|x| format!("{x:.1}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        trace.push_str(&format!(
            "{name}\ncallbacks: {}\ndraws: {}\npresented: {}\n",
            pick(&dones),
            pick(&draws),
            pick(&presented)
        ));
        #[cfg(feature = "measure")]
        let base_ns =
            now_ns.saturating_sub(Instant::now().duration_since(base).as_nanos() as u64) as f64;
        #[cfg(feature = "measure")]
        for f in &frames {
            let at = |t: Ns| {
                if t == 0 {
                    f64::NAN
                } else {
                    sign * (t as f64 - base_ns) / 1e6
                }
            };
            let l = at(f.t_latch);
            if l >= from && l <= to {
                trace.push_str(&format!(
                    "frame {}: latch {:.1}, target {:.1}, class {}, flip {:.1}, late {}\n",
                    f.serial,
                    l,
                    at(f.target_vblank),
                    f.class,
                    at(f.t_flip),
                    f.late
                ));
            }
        }
    };
    if let Some(s) = skip_at {
        window(
            "around the skipped callback (ms from it)",
            s,
            -50.0,
            250.0,
            1.0,
        );
    }
    window("the last 300 ms (ms before the end)", end, 0.0, 300.0, -1.0);
    eprintln!(
        "{client:?} (ready after {ready_after:?}): {rate} buffers presented in the last second ({} in all over {secs} s)",
        presented.len()
    );
    Run { rate, trace }
}

/// The client draws at 60 a second again: 55 or more buffers presented in a run's last second.
/// The best of three runs: the test thread and the Stage run at the guards' idle priority on a
/// shared machine, where another workstream's load can stall them for a hundred milliseconds (the
/// Stage handling a flip that late is seen in the trace); the rules before DR-62 lock every run in.
fn assert_display_rate(f: impl Fn() -> Run) {
    let mut seen = Vec::new();
    for _ in 0..3 {
        let r = f();
        if r.rate >= 55.0 {
            return;
        }
        seen.push(r);
    }
    let rates: Vec<f64> = seen.iter().map(|r| r.rate).collect();
    let best = seen
        .iter()
        .max_by(|a, b| a.rate.total_cmp(&b.rate))
        .expect("three runs");
    panic!(
        "{rates:?} buffers a second in three runs: locked below the display's 60\n{}",
        best.trace
    );
}

const READY_AFTER: Duration = Duration::from_micros(1500);

#[test]
fn a_client_that_skips_one_callback_then_draws_on_each_keeps_the_display_rate() {
    assert_display_rate(|| run(Client::SkipOne, &[], 15 * MS / 2, READY_AFTER, 4.0));
}

#[test]
fn a_firefox_like_client_that_skipped_one_callback_returns_to_the_display_rate() {
    assert_display_rate(|| run(Client::NotTooSoon, &[], 15 * MS / 2, READY_AFTER, 4.0));
}

#[test]
fn two_late_frames_at_the_start_do_not_lock_a_firefox_like_client_at_half_rate() {
    let mut script = vec![15 * MS / 2; 20];
    script.extend([25 * MS, 25 * MS]);
    assert_display_rate(|| run(Client::NotTooSoon, &script, 15 * MS / 2, READY_AFTER, 4.0));
}

#[test]
fn a_client_whose_buffers_are_ready_at_their_commit_keeps_the_display_rate() {
    assert_display_rate(|| run(Client::NotTooSoon, &[], 15 * MS / 2, Duration::ZERO, 4.0));
}
