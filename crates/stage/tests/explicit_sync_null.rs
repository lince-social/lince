//! Explicit synchronisation of program buffers (`linux-drm-syncobj-v1`, DECISIONS.md DR-11), on a
//! Stage with no GPU but with real DRM syncobjs from the machine's render node: a buffer is shown
//! only once its acquire point has signalled; a commit's release point signals once nothing reads
//! its buffer for it (replaced after it was shown, or replaced unshown, at once); points of
//! commits that never applied signal at once.
//!
//! Each timeline is imported once, not per point, and let go once nothing holds it (DR-38).
//!
//! Needs a DRM render node; without one the test reports that and passes.

use lince_stage::gpu::syncobj::DrmSync;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::Pose;
use lince_stage::stage::SurfaceProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, ExplicitSync, SyncPoint, TreeSurface, drm_format,
};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const WIN: u64 = 3;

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
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: WIN,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    for buffer in [1, 2] {
        let fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC).expect("eventfd");
        let desc = DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: 200,
            height: 100,
            modifier: drm_format::MOD_LINEAR,
            y_inverted: false,
            planes: vec![DmabufPlane {
                fd,
                offset: 0,
                stride: 800,
            }],
        };
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer,
            desc,
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(2))
            .expect("reply")
            .expect("imported");
    }
    stage
}

fn probe(stage: &mut StageHandle) -> SurfaceProbe {
    probe_of(stage, WIN)
}

fn probe_of(stage: &mut StageHandle, surface: u64) -> SurfaceProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::Probe { surface, reply: tx }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("the surface")
}

fn wait(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !pred() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn buffers_wait_for_their_acquire_point_and_release_points_follow_their_commits() {
    let drm = match DrmSync::open(None) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("skipped: no DRM render node ({e})");
            return;
        }
    };
    let (acq, rel) = (drm.create().unwrap(), drm.create().unwrap());
    let (acq_fd, rel_fd) = (
        Arc::new(drm.export(acq).unwrap()),
        Arc::new(drm.export(rel).unwrap()),
    );
    let sync = |a: u64, r: u64| {
        Some(ExplicitSync {
            acquire: SyncPoint {
                timeline: acq_fd.clone(),
                point: a,
            },
            release: SyncPoint {
                timeline: rel_fd.clone(),
                point: r,
            },
        })
    };
    let mut stage = start();
    let commit = |stage: &mut StageHandle,
                  serial: u64,
                  buffer: u64,
                  s: Option<ExplicitSync>,
                  unused: Vec<SyncPoint>| {
        stage.send(StageCtl::Surface(SurfaceCtl::CommitExplicit {
            surface: WIN,
            commit: Commit {
                serial,
                attach: Attach::Buffer(buffer),
                damage: vec![[0, 0, 200, 100]],
                ..Default::default()
            },
            sync: s,
            release_unused: unused,
        }));
    };

    commit(&mut stage, 1, 1, sync(1, 1), Vec::new());
    std::thread::sleep(Duration::from_millis(80));
    let p = probe(&mut stage);
    assert_eq!(
        (p.current, p.pending),
        (None, Some(1)),
        "waits for its acquire point"
    );
    drm.signal(acq, 1).unwrap();
    wait("buffer 1 shown", || probe(&mut stage).current == Some(1));
    assert!(
        !drm.is_signalled(rel, 1).unwrap(),
        "shown: its release point waits"
    );

    commit(&mut stage, 2, 2, sync(2, 2), Vec::new());
    drm.signal(acq, 2).unwrap();
    wait("buffer 2 shown", || probe(&mut stage).current == Some(2));
    wait("commit 1 released", || drm.is_signalled(rel, 1).unwrap());
    assert!(!drm.is_signalled(rel, 2).unwrap(), "commit 2 is shown");

    commit(&mut stage, 3, 1, sync(10, 3), Vec::new());
    commit(&mut stage, 4, 2, sync(2, 4), Vec::new());
    wait("commit 3 released unshown", || {
        drm.is_signalled(rel, 3).unwrap()
    });
    wait("commit 4 shown", || probe(&mut stage).pending.is_none());
    assert!(!drm.is_signalled(rel, 4).unwrap(), "commit 4 is shown");

    commit(
        &mut stage,
        5,
        2,
        sync(2, 5),
        vec![SyncPoint {
            timeline: rel_fd.clone(),
            point: 6,
        }],
    );
    wait("the unused point", || drm.is_signalled(rel, 6).unwrap());

    wait("commit 5 shown", || probe(&mut stage).pending.is_none());
    let p = probe(&mut stage);
    assert_eq!(
        (p.timelines, p.timeline_imports),
        (2, 2),
        "one import per timeline, not per point"
    );

    const OTHER: u64 = 4;
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(300.0, 0.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: OTHER,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: OTHER,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            damage: vec![[0, 0, 200, 100]],
            ..Default::default()
        },
    }));
    wait("the other surface shown", || {
        probe_of(&mut stage, OTHER).current == Some(1)
    });
    drop((acq_fd, rel_fd));
    stage.send(StageCtl::Surface(SurfaceCtl::DestroySurface {
        surface: WIN,
    }));
    wait("the timelines let go", || {
        probe_of(&mut stage, OTHER).timelines == 0
    });
    assert!(
        drm.is_signalled(rel, 5).unwrap(),
        "commit 5's release point signalled when its surface went"
    );
    stage.stop().unwrap();
}
