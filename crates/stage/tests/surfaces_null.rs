use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{Stage, SurfaceProbe};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, ShmDesc, StageExtension, SurfaceEvent, TreeSurface,
    drm_format,
};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WIN: u64 = 7;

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

fn dmabuf() -> DmabufDesc {
    DmabufDesc {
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
    }
}

fn start() -> StageHandle {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
    })
    .expect("stage");
    stage
}

fn map(stage: &mut StageHandle, surfaces: &[u64]) -> u32 {
    let (tx, rx) = mpsc::channel();
    let tree: Vec<TreeSurface> = surfaces
        .iter()
        .enumerate()
        .map(|(k, &s)| TreeSurface {
            surface: s,
            offset: [k as f32 * 10.0, k as f32 * 10.0],
            size: [200.0, 100.0],
        })
        .collect();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [200.0, 100.0],
        tree,
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window")
}

fn import(stage: &mut StageHandle, buffer: u64) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
        buffer,
        desc: dmabuf(),
        reply: Some(tx),
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("imported");
}

fn probe(stage: &mut StageHandle, surface: u64) -> Option<SurfaceProbe> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::Probe { surface, reply: tx }));
    rx.recv_timeout(Duration::from_secs(2)).expect("reply")
}

fn commit(stage: &mut StageHandle, surface: u64, c: Commit) {
    stage.send(StageCtl::Surface(SurfaceCtl::Commit { surface, commit: c }));
}

fn events(stage: &StageHandle) -> Vec<SurfaceEvent> {
    stage.status.surface_events.lock().expect("events").clone()
}

fn wait_event(stage: &StageHandle, what: &str, pred: impl Fn(&SurfaceEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if events(stage).iter().any(&pred) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no {what} event; got {:?}", events(stage));
}

fn wait_current(stage: &mut StageHandle, surface: u64, buffer: u64) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if probe(stage, surface).and_then(|p| p.current) == Some(buffer) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!(
        "buffer {buffer} never became current: {:?}",
        probe(stage, surface)
    );
}

#[test]
fn a_buffer_is_shown_only_once_its_fence_signals_and_the_previous_one_comes_back_after() {
    let mut stage = start();
    let _window = map(&mut stage, &[WIN]);
    import(&mut stage, 1);
    import(&mut stage, 2);

    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            wants_frame: true,
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 1);
    wait_event(&stage, "frame done", |e| {
        matches!(e, SurfaceEvent::FrameDone { surface: WIN, .. })
    });
    wait_event(&stage, "presented 1", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 1,
                ..
            }
        )
    });
    assert!(
        stage.settle(Duration::from_millis(30), Duration::from_secs(3)),
        "settles"
    );

    let fence = eventfd();
    let theirs = fence.try_clone().expect("dup");
    let frames_before = stage.status.frames[0].load(Ordering::Relaxed);
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            ready: Some(theirs),
            wants_frame: true,
            wants_feedback: true,
            ..Default::default()
        },
    );
    std::thread::sleep(Duration::from_millis(60));
    let p = probe(&mut stage, WIN).expect("surface");
    assert_eq!(
        (p.current, p.pending),
        (Some(1), Some(2)),
        "an unfinished buffer is never latched"
    );
    assert!(
        !events(&stage)
            .iter()
            .any(|e| matches!(e, SurfaceEvent::Release { buffer: 1 })),
        "the shown buffer is not released"
    );
    assert_eq!(
        stage.status.frames[0].load(Ordering::Relaxed),
        frames_before,
        "no frame while the fence is pending"
    );

    signal(&fence);
    wait_current(&mut stage, WIN, 2);
    wait_event(&stage, "release of 1", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 1 })
    });
    wait_event(&stage, "presented 2", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 2,
                ..
            }
        )
    });
    assert!(
        !events(&stage)
            .iter()
            .any(|e| matches!(e, SurfaceEvent::Release { buffer: 2 })),
        "the shown buffer stays"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_commit_replaced_before_it_was_shown_is_released_and_its_feedback_discarded() {
    let mut stage = start();
    let _window = map(&mut stage, &[WIN]);
    for b in 1..=3 {
        import(&mut stage, b);
    }
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 1);
    let fence = eventfd();
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            ready: Some(fence.try_clone().expect("dup")),
            wants_feedback: true,
            ..Default::default()
        },
    );
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 3,
            attach: Attach::Buffer(3),
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 3);
    wait_event(&stage, "release of 2", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 2 })
    });
    wait_event(&stage, "discarded 2", |e| {
        matches!(
            e,
            SurfaceEvent::Discarded {
                surface: WIN,
                through: 2
            }
        )
    });
    wait_event(&stage, "release of 1", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 1 })
    });
    wait_event(&stage, "presented 3", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 3,
                ..
            }
        )
    });
    signal(&fence);
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(probe(&mut stage, WIN).and_then(|p| p.current), Some(3));
    stage.stop().expect("clean stop");
}

#[test]
fn a_frame_callback_without_new_pixels_is_answered_at_the_next_vblank_without_a_frame() {
    let mut stage = start();
    let _window = map(&mut stage, &[WIN]);
    import(&mut stage, 1);
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 1);
    assert!(
        stage.settle(Duration::from_millis(30), Duration::from_secs(3)),
        "settles"
    );
    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    stage.status.surface_events.lock().expect("events").clear();
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 2,
            wants_frame: true,
            ..Default::default()
        },
    );
    wait_event(&stage, "frame done", |e| {
        matches!(e, SurfaceEvent::FrameDone { surface: WIN, .. })
    });
    assert_eq!(
        stage.status.frames[0].load(Ordering::Relaxed),
        frames,
        "nothing was drawn for it"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn an_empty_damage_list_means_no_pixels_changed_yet_the_buffer_is_latched_and_the_old_one_released()
{
    let mut stage = start();
    let _window = map(&mut stage, &[WIN]);
    import(&mut stage, 1);
    import(&mut stage, 2);
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 1);
    assert!(
        stage.settle(Duration::from_millis(30), Duration::from_secs(3)),
        "settles"
    );
    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    assert!(frames > 0, "first content was drawn");
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 2);
    wait_event(&stage, "release of 1", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 1 })
    });
    wait_event(&stage, "presented 2", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 2,
                ..
            }
        )
    });
    assert!(
        stage.settle(Duration::from_millis(30), Duration::from_secs(3)),
        "settles"
    );
    assert_eq!(
        stage.status.frames[0].load(Ordering::Relaxed),
        frames,
        "no pixels changed: no frame"
    );
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 3,
            attach: Attach::Buffer(1),
            damage: vec![[0, 0, 200, 100]],
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 1);
    assert!(
        stage.wait_until(Duration::from_secs(3), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > frames),
        "a full rectangle draws"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_hidden_window_gets_no_frame_callbacks() {
    let mut stage = start();
    let window = map(&mut stage, &[WIN]);
    import(&mut stage, 1);
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            ..Default::default()
        },
    );
    wait_current(&mut stage, WIN, 1);
    stage.send(StageCtl::Surface(SurfaceCtl::UnmapWindow { window }));
    assert!(
        stage.settle(Duration::from_millis(30), Duration::from_secs(3)),
        "settles"
    );
    stage.status.surface_events.lock().expect("events").clear();
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 2,
            wants_frame: true,
            ..Default::default()
        },
    );
    std::thread::sleep(Duration::from_millis(60));
    assert!(
        !events(&stage)
            .iter()
            .any(|e| matches!(e, SurfaceEvent::FrameDone { .. })),
        "D14: no callbacks while not shown"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn superseded_resize_copies_keep_the_old_texture_and_release_only_after_reading() {
    let mut stage = start();
    map(&mut stage, &[WIN]);
    let (open, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let (copies, copied) = mpsc::channel();
    for (id, width, height, fourcc) in [
        (1, 200, 100, drm_format::ARGB8888),
        (2, 800, 480, drm_format::ARGB8888),
        (3, 420, 220, drm_format::ARGB8888),
        (4, 160, 80, drm_format::ARGB8888),
        (5, 160, 80, drm_format::XRGB8888),
    ] {
        let gate = gate.clone();
        let copies = copies.clone();
        let desc = ShmDesc {
            width,
            height,
            stride: width * 4,
            fourcc,
            bytes_per_pixel: 4,
            copy: Arc::new(move |rect: [i32; 4], _dst: &mut [u8], stride: usize| {
                copies.send((id, rect)).expect("copy");
                if id == 2
                    && gate
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5))
                        .is_err()
                {
                    return false;
                }
                stride == width as usize * 4
            }),
        };
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Surface(SurfaceCtl::ImportShm {
            buffer: id,
            desc,
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    }
    let attach = |stage: &mut StageHandle, id| {
        commit(
            stage,
            WIN,
            Commit {
                serial: id,
                attach: Attach::Buffer(id),
                damage: vec![[1, 1, 2, 2]],
                wants_feedback: true,
                ..Default::default()
            },
        );
    };
    let copy = || copied.recv_timeout(Duration::from_secs(3)).expect("copy");
    let shown = |stage: &StageHandle, id| {
        wait_event(
            stage,
            "presented",
            |e| matches!(e, SurfaceEvent::Presented { surface: WIN, through, .. } if *through == id),
        );
    };
    attach(&mut stage, 1);
    assert_eq!(copy(), (1, [0, 0, 200, 100]));
    shown(&stage, 1);
    let original = probe(&mut stage, WIN).unwrap();
    attach(&mut stage, 2);
    assert_eq!(copy(), (2, [0, 0, 800, 480]));
    attach(&mut stage, 3);
    attach(&mut stage, 4);
    let held = probe(&mut stage, WIN).unwrap();
    let early = events(&stage);
    open.send(()).unwrap();
    assert_eq!(held.tex, original.tex);
    assert_eq!(held.pending, Some(4));
    assert!(
        !early
            .iter()
            .any(|e| matches!(e, SurfaceEvent::Release { buffer: 2 }))
    );
    assert_eq!(copy(), (4, [0, 0, 160, 80]));
    shown(&stage, 4);
    assert_eq!(
        events(&stage)
            .iter()
            .filter(|e| matches!(e, SurfaceEvent::Release { buffer: 2 }))
            .count(),
        1
    );
    let resized = probe(&mut stage, WIN).unwrap();
    assert_eq!(resized.size, [160, 80]);
    attach(&mut stage, 5);
    assert_eq!(copy(), (5, [0, 0, 160, 80]));
    shown(&stage, 5);
    assert_ne!(probe(&mut stage, WIN).unwrap().tex, resized.tex);
    stage.stop().expect("clean stop");
}

#[test]
fn shared_memory_rows_are_copied_by_a_worker_damaged_rows_only_and_the_buffer_released_after_the_copy()
 {
    let mut stage = start();
    let _window = map(&mut stage, &[WIN]);
    let calls: Arc<Mutex<Vec<[i32; 4]>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let main = std::thread::current().id();
    let copy = Arc::new(move |rect: [i32; 4], dst: &mut [u8], stride: usize| {
        assert_ne!(
            std::thread::current().id(),
            main,
            "copied off the test thread"
        );
        for row in 0..rect[3] as usize {
            let line = &mut dst[row * stride..row * stride + rect[2] as usize * 4];
            for px in line.as_chunks_mut::<4>().0 {
                *px = [0, 255, 255, 255];
            }
        }
        seen.lock().expect("calls").push(rect);
        true
    });
    let desc = ShmDesc {
        width: 200,
        height: 100,
        stride: 800,
        fourcc: drm_format::XRGB8888,
        bytes_per_pixel: 4,
        copy,
    };
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer: 5,
        desc,
        reply: Some(tx),
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("imported");

    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 1,
            attach: Attach::Buffer(5),
            damage: vec![[10, 10, 5, 5]],
            wants_feedback: true,
            ..Default::default()
        },
    );
    wait_event(&stage, "release of 5", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 5 })
    });
    assert_eq!(calls.lock().expect("calls").as_slice(), &[[0, 0, 200, 100]]);
    wait_event(&stage, "first shared memory frame", |e| {
        matches!(
            e,
            SurfaceEvent::Presented {
                surface: WIN,
                through: 1,
                ..
            }
        )
    });
    assert_ne!(
        probe(&mut stage, WIN).expect("surface").tex,
        0,
        "the copy is shown"
    );

    stage.status.surface_events.lock().expect("events").clear();
    commit(
        &mut stage,
        WIN,
        Commit {
            serial: 2,
            attach: Attach::Buffer(5),
            damage: vec![[190, 90, 50, 50]],
            ..Default::default()
        },
    );
    wait_event(&stage, "release of 5 again", |e| {
        matches!(e, SurfaceEvent::Release { buffer: 5 })
    });
    assert_eq!(
        calls.lock().expect("calls").as_slice(),
        &[[0, 0, 200, 100], [190, 90, 10, 10]]
    );
    stage.stop().expect("clean stop");
}

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

struct CallExt {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
    events: Arc<Mutex<Vec<SurfaceEvent>>>,
    dispatches: Arc<std::sync::atomic::AtomicU64>,
}

impl StageExtension<NullHost> for CallExt {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.fd.as_fd()]
    }

    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: lince_stage::time::Ns) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
        self.dispatches.fetch_add(1, Ordering::Relaxed);
        while let Some(f) = self.calls.lock().expect("calls").pop_front() {
            f(stage);
        }
    }

    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, events: &[SurfaceEvent]) {
        self.events
            .lock()
            .expect("events")
            .extend_from_slice(events);
    }
}

#[test]
fn an_extension_is_dispatched_from_the_stage_loop_and_receives_the_surface_events() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let fd = eventfd();
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let events: Arc<Mutex<Vec<SurfaceEvent>>> = Arc::default();
    let dispatches: Arc<std::sync::atomic::AtomicU64> = Arc::default();
    let ext = CallExt {
        fd,
        calls: calls.clone(),
        events: events.clone(),
        dispatches: dispatches.clone(),
    };
    let (stage, _grants, ()) = spawn_null_with(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        ((), ext)
    })
    .expect("stage");
    calls
        .lock()
        .expect("calls")
        .push_back(Box::new(|s: &mut Stage<NullHost>| {
            s.map_window(
                0,
                Pose::flat(0.0, 0.0),
                [200.0, 100.0],
                &[TreeSurface {
                    surface: WIN,
                    offset: [0.0, 0.0],
                    size: [200.0, 100.0],
                }],
            )
            .expect("window");
            s.import_dmabuf(1, &dmabuf()).expect("import");
            s.commit(
                WIN,
                Commit {
                    serial: 1,
                    attach: Attach::Buffer(1),
                    wants_frame: true,
                    ..Default::default()
                },
            );
        }));
    signal(&kick);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !events
        .lock()
        .expect("events")
        .iter()
        .any(|e| matches!(e, SurfaceEvent::FrameDone { surface: WIN, .. }))
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(dispatches.load(Ordering::Relaxed) >= 1, "dispatched");
    assert!(
        events
            .lock()
            .expect("events")
            .iter()
            .any(|e| matches!(e, SurfaceEvent::FrameDone { surface: WIN, .. })),
        "the extension got the frame callback"
    );
    assert!(
        stage
            .status
            .surface_events
            .lock()
            .expect("events")
            .is_empty(),
        "events go to the extension, not the status"
    );
    stage.stop().expect("clean stop");
}
