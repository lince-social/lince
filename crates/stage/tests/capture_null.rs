//! Capture on a Stage with no GPU (DECISIONS.md DR-7–DR-10): the rules of `Stage::capture` that
//! need no pixels. `capture_gpu.rs` checks what the pictures show.
//!
//! - an immediate frame is filled at its carrier's next vblank, with full damage for a session's
//!   first frame; a later frame waits for the source's next change and reports what changed;
//! - a buffer that does not fit the source, or a format that is not 8-bit RGB, is refused with
//!   `BufferConstraints`; a source that does not exist, or a window not allowed, with `Stopped`;
//! - a window's frame that waits fills when the window commits; unmapping it stops its frames;
//! - a cancelled frame is never answered.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{
    Attach, CaptureDst, CaptureEvent, CaptureFailure, CaptureTarget, Commit, ShmDesc, TreeSurface,
    drm_format,
};
use lince_wire::ItemId;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const W: u32 = 800;
const H: u32 = 480;
const ROOT: u64 = 11;

fn shm(width: u32, height: u32) -> CaptureDst {
    CaptureDst::Shm {
        width,
        height,
        stride: width * 4,
        fourcc: drm_format::XRGB8888,
        write: Arc::new(|_, _, _| true),
    }
}

/// A Stage with one item (allowed for capture) and a window (not allowed yet).
fn start() -> (StageHandle, ItemId, u32) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, item) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let item = s
            .add_item(
                ws,
                Pose::flat(-200.0, 0.0),
                [50.0, 30.0, 0.0],
                premul_rgba8(200, 0, 0, 255),
                Authority::Authored,
            )
            .unwrap();
        let row = s.item_row(item).unwrap();
        s.set_capture_allowed(row, true);
        item
    })
    .expect("stage");
    let (tx, rx) = mpsc::channel();
    let tree = vec![TreeSurface {
        surface: ROOT,
        offset: [-10.0, -5.0],
        size: [220.0, 110.0],
    }];
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(200.0, 0.0),
        size: [200.0, 100.0],
        tree,
        reply: tx,
    }));
    let window = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    (stage, item, window)
}

fn events(stage: &StageHandle) -> Vec<CaptureEvent> {
    stage.status.capture_events.lock().expect("events").clone()
}

fn answer(stage: &StageHandle, frame: u64) -> Option<CaptureEvent> {
    events(stage).into_iter().find(|e| matches!(e, CaptureEvent::Done { frame: f, .. } | CaptureEvent::Failed { frame: f, .. } if *f == frame))
}

fn wait_answer(stage: &StageHandle, frame: u64) -> CaptureEvent {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(e) = answer(stage, frame) {
            return e;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("frame {frame} was never answered: {:?}", events(stage));
}

fn capture(
    stage: &mut StageHandle,
    frame: u64,
    session: u64,
    target: CaptureTarget,
    dst: CaptureDst,
    immediate: bool,
) {
    stage.send(StageCtl::Surface(SurfaceCtl::Capture {
        frame,
        session,
        target,
        dst,
        damage: Vec::new(),
        immediate,
    }));
}

#[test]
fn an_output_session_is_whole_at_first_then_reports_what_changed() {
    let (mut stage, item, _) = start();
    assert!(stage.settle(Duration::from_millis(50), Duration::from_secs(5)));
    let output = CaptureTarget::Output {
        output: 0,
        region: None,
    };
    capture(&mut stage, 1, 100, output, shm(W, H), true);
    match wait_answer(&stage, 1) {
        CaptureEvent::Done {
            damage, transform, ..
        } => {
            assert_eq!(
                damage,
                vec![[0, 0, W as i32, H as i32]],
                "a session's first frame is whole"
            );
            assert_eq!(transform, 0);
        }
        e => panic!("{e:?}"),
    }
    capture(&mut stage, 2, 100, output, shm(W, H), false);
    std::thread::sleep(Duration::from_millis(100));
    assert!(answer(&stage, 2).is_none(), "no change, no frame");
    stage.send(StageCtl::Move {
        item,
        x: -190.0,
        y: 0.0,
    });
    let CaptureEvent::Done { damage, .. } = wait_answer(&stage, 2) else {
        panic!("refused")
    };
    assert!(
        !damage.is_empty() && damage.iter().all(|d| d[2] < W as i32 && d[3] < H as i32),
        "only what changed: {damage:?}"
    );
    let covers = |x: i32, y: i32| {
        damage
            .iter()
            .any(|d| x >= d[0] && x < d[0] + d[2] && y >= d[1] && y < d[1] + d[3])
    };
    assert!(
        covers(152, 240) && covers(258, 240),
        "old and new box: {damage:?}"
    );
    capture(
        &mut stage,
        3,
        101,
        CaptureTarget::Output {
            output: 0,
            region: Some([10, 20, 300, 200]),
        },
        shm(300, 200),
        true,
    );
    assert!(
        matches!(wait_answer(&stage, 3), CaptureEvent::Done { ref damage, .. } if damage == &vec![[0, 0, 300, 200]])
    );
    stage.stop().unwrap();
}

#[test]
fn buffers_that_do_not_fit_and_sources_that_are_gone_are_refused() {
    let (mut stage, _, _) = start();
    let output = CaptureTarget::Output {
        output: 0,
        region: None,
    };
    capture(&mut stage, 1, 1, output, shm(W / 2, H), true);
    capture(
        &mut stage,
        2,
        2,
        output,
        CaptureDst::Shm {
            width: W,
            height: H,
            stride: W * 4,
            fourcc: 0,
            write: Arc::new(|_, _, _| true),
        },
        true,
    );
    capture(
        &mut stage,
        3,
        3,
        CaptureTarget::Output {
            output: 3,
            region: None,
        },
        shm(W, H),
        true,
    );
    capture(
        &mut stage,
        4,
        4,
        CaptureTarget::Window { root: 999 },
        shm(10, 10),
        true,
    );
    capture(
        &mut stage,
        5,
        5,
        output,
        CaptureDst::Dmabuf { buffer: 77 },
        true,
    );
    assert_eq!(
        wait_answer(&stage, 1),
        CaptureEvent::Failed {
            frame: 1,
            reason: CaptureFailure::BufferConstraints
        }
    );
    assert_eq!(
        wait_answer(&stage, 2),
        CaptureEvent::Failed {
            frame: 2,
            reason: CaptureFailure::BufferConstraints
        }
    );
    assert_eq!(
        wait_answer(&stage, 3),
        CaptureEvent::Failed {
            frame: 3,
            reason: CaptureFailure::Stopped
        }
    );
    assert_eq!(
        wait_answer(&stage, 4),
        CaptureEvent::Failed {
            frame: 4,
            reason: CaptureFailure::Stopped
        }
    );
    assert_eq!(
        wait_answer(&stage, 5),
        CaptureEvent::Failed {
            frame: 5,
            reason: CaptureFailure::BufferConstraints
        },
        "a dmabuf never imported"
    );
    stage.stop().unwrap();
}

#[test]
fn a_window_is_captured_only_once_allowed_and_waits_for_its_next_commit() {
    let (mut stage, _, window) = start();
    let target = CaptureTarget::Window { root: ROOT };
    capture(&mut stage, 1, 7, target, shm(440, 220), true);
    assert_eq!(
        wait_answer(&stage, 1),
        CaptureEvent::Failed {
            frame: 1,
            reason: CaptureFailure::Stopped
        },
        "not allowed: private by default (R5)"
    );
    stage.send(StageCtl::Surface(SurfaceCtl::AllowWindowCapture {
        window,
        allowed: true,
    }));
    capture(&mut stage, 2, 7, target, shm(440, 300), true);
    assert_eq!(
        wait_answer(&stage, 2),
        CaptureEvent::Failed {
            frame: 2,
            reason: CaptureFailure::BufferConstraints
        },
        "the wrong aspect for its size"
    );
    capture(&mut stage, 3, 7, target, shm(440, 220), true);
    assert!(
        matches!(wait_answer(&stage, 3), CaptureEvent::Done { ref damage, .. } if damage == &vec![[0, 0, 440, 220]])
    );
    capture(&mut stage, 4, 7, target, shm(440, 220), false);
    std::thread::sleep(Duration::from_millis(100));
    assert!(answer(&stage, 4).is_none());
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer: 5,
        desc: ShmDesc {
            width: 220,
            height: 110,
            stride: 880,
            fourcc: drm_format::ARGB8888,
            bytes_per_pixel: 4,
            copy: Arc::new(|_, _, _| true),
        },
        reply: Some(tx),
    }));
    rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: ROOT,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(5),
            ..Default::default()
        },
    }));
    assert!(
        matches!(wait_answer(&stage, 4), CaptureEvent::Done { .. }),
        "filled after the commit"
    );
    capture(&mut stage, 5, 7, target, shm(440, 220), false);
    capture(
        &mut stage,
        6,
        8,
        CaptureTarget::Output {
            output: 0,
            region: None,
        },
        shm(W, H),
        false,
    );
    stage.send(StageCtl::Surface(SurfaceCtl::CancelCapture { frame: 6 }));
    stage.send(StageCtl::Surface(SurfaceCtl::UnmapWindow { window }));
    assert_eq!(
        wait_answer(&stage, 5),
        CaptureEvent::Failed {
            frame: 5,
            reason: CaptureFailure::Stopped
        }
    );
    stage.send(StageCtl::Redraw { output: 0 });
    std::thread::sleep(Duration::from_millis(100));
    assert!(answer(&stage, 6).is_none(), "cancelled");
    stage.stop().unwrap();
}
