//! A program buffer whose fence had not signalled at its commit is looked at again by the next
//! latch, and joins the epoll set only if it still has not signalled then (render's DR-61): a
//! program whose GPU work ends before the latch costs the Stage no wake of its own, on a Stage
//! with no GPU (the same code runs on the GPU host).
//!
//! The output refreshes at 2 Hz, so a commit made right after a presentation has half a second
//! before its latch: the tests decide whether the fence signals before or after it.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::SurfaceProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format,
};
use std::os::fd::OwnedFd;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const WIN: u64 = 7;
const PERIOD_NS: u64 = 500_000_000;

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

fn signal(fd: &OwnedFd) {
    rustix::io::write(fd, &1u64.to_ne_bytes()).expect("write eventfd");
}

fn start() -> StageHandle {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput {
            name: "R".into(),
            width: 800,
            height: 480,
            period_ns: PERIOD_NS,
            scale: 1.0,
            phase_offset_ns: 0,
        }],
        ..Default::default()
    };
    let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
    })
    .expect("stage");
    stage
}

/// One window showing surface `WIN`, buffers 1 and 2 imported, buffer 1 shown and presented.
fn shown_window(stage: &mut StageHandle) {
    let (tx, rx) = mpsc::channel();
    let tree = vec![TreeSurface {
        surface: WIN,
        offset: [0.0, 0.0],
        size: [200.0, 100.0],
    }];
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [200.0, 100.0],
        tree,
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    for buffer in [1, 2] {
        let (tx, rx) = mpsc::channel();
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
        stage.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer,
            desc,
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(2))
            .expect("reply")
            .expect("imported");
    }
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: WIN,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            wants_feedback: true,
            ..Default::default()
        },
    }));
    wait(stage, "buffer 1 presented", |s| {
        events(s).iter().any(|e| {
            matches!(
                e,
                SurfaceEvent::Presented {
                    surface: WIN,
                    through: 1,
                    ..
                }
            )
        })
    });
}

fn probe(stage: &mut StageHandle) -> SurfaceProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::Probe {
        surface: WIN,
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("the surface")
}

fn events(stage: &StageHandle) -> Vec<SurfaceEvent> {
    stage.status.surface_events.lock().expect("events").clone()
}

fn wait(stage: &mut StageHandle, what: &str, pred: impl Fn(&mut StageHandle) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if pred(stage) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out waiting for {what}: {:?}", probe(stage));
}

/// As `wait`, but reading only the Stage's shared status: no message reaches the Stage while it
/// waits.
fn wait_quietly(stage: &StageHandle, what: &str, pred: impl Fn(&StageHandle) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if pred(stage) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out waiting for {what}: {:?}", events(stage));
}

#[test]
fn a_fence_that_signals_before_the_latch_is_latched_by_it_with_no_wake_of_its_own() {
    let mut stage = start();
    shown_window(&mut stage);
    let fence = eventfd();
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: WIN,
        commit: Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            ready: Some(fence.try_clone().expect("dup")),
            wants_feedback: true,
            ..Default::default()
        },
    }));
    let p = probe(&mut stage);
    assert_eq!(
        (p.current, p.pending, p.held_latched, p.held_watched),
        (Some(1), Some(2), 0, 0),
        "held, not watched, not latched"
    );
    signal(&fence);
    wait(&mut stage, "buffer 2 shown", |s| {
        probe(s).current == Some(2)
    });
    let p = probe(&mut stage);
    assert_eq!(
        (p.held_latched, p.held_watched),
        (1, 0),
        "the latch found it ready"
    );
    let report = stage.stop().expect("clean stop");
    assert_eq!(
        report.counters.woken_by_buffer_ready, 0,
        "no wake for the buffer's readiness"
    );
}

#[test]
fn a_fence_still_unsignalled_at_the_latch_joins_the_epoll_set_and_its_signal_shows_the_buffer() {
    let mut stage = start();
    shown_window(&mut stage);
    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    let fence = eventfd();
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: WIN,
        commit: Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            ready: Some(fence.try_clone().expect("dup")),
            wants_feedback: true,
            ..Default::default()
        },
    }));
    wait(&mut stage, "the latch to look at the fence", |s| {
        probe(s).held_watched == 1
    });
    let p = probe(&mut stage);
    assert_eq!(
        (p.current, p.pending, p.held_latched),
        (Some(1), Some(2), 0),
        "not shown before its fence"
    );
    assert_eq!(
        stage.status.frames[0].load(Ordering::Relaxed),
        frames,
        "nothing composed for a buffer not ready"
    );
    signal(&fence);
    wait_quietly(&stage, "buffer 2 presented", |s| {
        events(s).iter().any(|e| {
            matches!(
                e,
                SurfaceEvent::Presented {
                    surface: WIN,
                    through: 2,
                    ..
                }
            )
        })
    });
    assert_eq!(probe(&mut stage).current, Some(2), "buffer 2 shown");
    let report = stage.stop().expect("clean stop");
    assert!(
        report.counters.woken_by_buffer_ready >= 1,
        "woken by the buffer's readiness"
    );
}

#[test]
fn a_held_commit_replaced_before_its_latch_lets_its_fence_go() {
    let mut stage = start();
    shown_window(&mut stage);
    let fence = eventfd();
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: WIN,
        commit: Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            ready: Some(fence.try_clone().expect("dup")),
            ..Default::default()
        },
    }));
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: WIN,
        commit: Commit {
            serial: 3,
            attach: Attach::Buffer(1),
            damage: vec![[0, 0, 200, 100]],
            ..Default::default()
        },
    }));
    wait(&mut stage, "buffer 2 released", |s| {
        events(s)
            .iter()
            .any(|e| matches!(e, SurfaceEvent::Release { buffer: 2 }))
    });
    wait(&mut stage, "no commit pending", |s| {
        probe(s).pending.is_none()
    });
    let p = probe(&mut stage);
    assert_eq!(
        (p.current, p.held_latched, p.held_watched),
        (Some(1), 0, 0),
        "the held fence was let go"
    );
    signal(&fence);
    stage.stop().expect("clean stop");
}
