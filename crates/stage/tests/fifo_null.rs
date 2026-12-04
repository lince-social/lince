//! `fifo-v1` and `commit-timing-v1` in the Stage's latch (DR-34, S-10), on a Stage with no GPU:
//! FIFO commits are shown one per refresh in order, none replaced; a timed commit is not shown
//! before its time; held-back commits are dropped, discarded and released, when the surface
//! detaches.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, SurfaceEvent, TreeSurface, drm_format,
};
use lince_stage::time::now_ns;
use std::os::fd::OwnedFd;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const WIN: u64 = 7;
/// The null harness's output: 240 Hz.
const PERIOD: u64 = 4_166_667;

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

fn start() -> StageHandle {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
    })
    .expect("stage");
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
    rx.recv_timeout(Duration::from_secs(5))
        .expect("reply")
        .expect("a window");
    for buffer in 1..=4 {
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
        rx.recv_timeout(Duration::from_secs(5))
            .expect("reply")
            .expect("imported");
    }
    stage
}

fn commit(stage: &mut StageHandle, c: Commit) {
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: WIN,
        commit: c,
    }));
}

fn events(stage: &StageHandle) -> Vec<SurfaceEvent> {
    stage.status.surface_events.lock().expect("events").clone()
}

fn wait_for(stage: &StageHandle, what: &str, pred: impl Fn(&SurfaceEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if events(stage).iter().any(&pred) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no {what}; got {:?}", events(stage));
}

/// (commit serial through, presentation time) of the surface's presentation feedback.
fn presented(stage: &StageHandle) -> Vec<(u64, u64)> {
    events(stage)
        .iter()
        .filter_map(|e| {
            if let SurfaceEvent::Presented {
                surface: WIN,
                through,
                time_ns,
                ..
            } = e
            {
                Some((*through, *time_ns))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn fifo_commits_are_shown_one_per_refresh_in_order_and_none_is_replaced() {
    let mut stage = start();
    commit(
        &mut stage,
        Commit {
            serial: 1,
            attach: Attach::Buffer(4),
            damage: vec![[0, 0, 200, 100]],
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_for(&stage, "the first commit shown", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 1,
                ..
            }
        )
    });
    for serial in 2..=4 {
        commit(
            &mut stage,
            Commit {
                serial,
                attach: Attach::Buffer(serial - 1),
                damage: vec![[0, 0, 200, 100]],
                wants_feedback: true,
                fifo_barrier: true,
                fifo_wait: true,
                ..Default::default()
            },
        );
    }
    wait_for(&stage, "the last commit shown", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 4,
                ..
            }
        )
    });
    let shown: Vec<(u64, u64)> = presented(&stage).into_iter().filter(|p| p.0 >= 2).collect();
    assert_eq!(
        shown.iter().map(|s| s.0).collect::<Vec<_>>(),
        vec![2, 3, 4],
        "each shown, in order: {shown:?}"
    );
    for w in shown.windows(2) {
        assert!(
            w[1].1 >= w[0].1 + PERIOD / 2,
            "a refresh apart at least: {shown:?}"
        );
    }
    let seqs: Vec<(u64, u64)> = events(&stage)
        .iter()
        .filter_map(|e| {
            if let SurfaceEvent::Presented {
                surface: WIN,
                through,
                seq,
                ..
            } = e
            {
                (*through >= 2).then_some((*seq, *through))
            } else {
                None
            }
        })
        .collect();
    for (w, t) in seqs.windows(2).zip(shown.windows(2)) {
        let refreshes = ((t[1].1 - t[0].1) + PERIOD / 2) / PERIOD;
        assert_eq!(
            w[1].0 - w[0].0,
            refreshes,
            "sequence gaps count refreshes: {seqs:?} at {shown:?}"
        );
    }
    assert!(
        !events(&stage)
            .iter()
            .any(|e| matches!(e, SurfaceEvent::Discarded { surface: WIN, .. })),
        "none replaced: {:?}",
        events(&stage)
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_timed_commit_is_not_shown_before_its_time() {
    let mut stage = start();
    commit(
        &mut stage,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            damage: vec![[0, 0, 200, 100]],
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_for(&stage, "the first commit shown", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 1,
                ..
            }
        )
    });
    let target = now_ns() + 60_000_000;
    commit(
        &mut stage,
        Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            damage: vec![[0, 0, 200, 100]],
            wants_feedback: true,
            target_time: Some(target),
            ..Default::default()
        },
    );
    wait_for(&stage, "the timed commit shown", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 2,
                ..
            }
        )
    });
    let (_, t) = presented(&stage)
        .into_iter()
        .find(|p| p.0 == 2)
        .expect("shown");
    assert!(
        t + 1_000_000 >= target,
        "shown {} ms before its time",
        (target - t) as f64 * 1e-6
    );
    assert!(
        t < target + 3 * PERIOD,
        "shown {} ms after its time",
        (t - target) as f64 * 1e-6
    );
    stage.stop().expect("clean stop");
}

#[test]
fn held_back_commits_are_discarded_and_released_when_the_surface_detaches() {
    let mut stage = start();
    commit(
        &mut stage,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            damage: vec![[0, 0, 200, 100]],
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_for(&stage, "the first commit shown", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 1,
                ..
            }
        )
    });
    commit(
        &mut stage,
        Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            damage: vec![[0, 0, 200, 100]],
            wants_feedback: true,
            target_time: Some(now_ns() + 10_000_000_000),
            ..Default::default()
        },
    );
    std::thread::sleep(Duration::from_millis(20));
    commit(
        &mut stage,
        Commit {
            serial: 3,
            attach: Attach::Detach,
            ..Default::default()
        },
    );
    wait_for(&stage, "the held-back commit discarded", |e| {
        matches!(
            e,
            SurfaceEvent::Discarded {
                surface: WIN,
                through: 2
            }
        )
    });
    wait_for(&stage, "its buffer released", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 2 })
    });
    assert!(!presented(&stage).iter().any(|p| p.0 == 2), "never shown");
    stage.stop().expect("clean stop");
}
