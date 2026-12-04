//! Cursor-only commits (P-6; `04c` C4 step 7, C7 point 2): when only the cursor moved, the Stage
//! commits the cursor plane and renders nothing, at most once per refresh; a frame that is
//! composed anyway carries the cursor's change; a host without a cursor plane refuses once and
//! the cursor stops arming its clock.
//!
//! Runs the real Stage loop on the null host (no GPU), wrapped in a host that has a cursor plane.

use lince_stage::gpu::TargetImage;
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::host::null::NullHost;
use lince_stage::host::{
    AcquiredTarget, CursorImage, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo,
};
use lince_stage::scene::damage::Region;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, Stage, StageConfig, StageLinks, StageReport, StageStatus};
use lince_stage::sync::{Sender, ThreadStats, mailbox};
use lince_stage::time::{Ns, now_ns};
use lince_wire::CursorShape;
use std::os::fd::BorrowedFd;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PERIOD: u64 = 4_166_667;

/// What the host was given: (cursor-only commit, serial, target vblank, the cursor change).
type Log = Arc<Mutex<Vec<(bool, u64, Ns, CursorUpdate)>>>;

/// What a host that shows its parent's cursor was told (DR-47): a program's own image (width,
/// hotspot) or none, and the shapes.
#[derive(Clone, Debug, PartialEq)]
enum Told {
    Image(Option<(u32, [i32; 2])>),
    Shape(Option<CursorShape>),
}

type Calls = Arc<Mutex<Vec<Told>>>;

/// A gate every turn of the Stage passes before it reads its control messages (a turn asks its
/// host once whether it wants a poll, or polls it): while the test holds it, a turn waits there,
/// so the control messages sent meanwhile are all read by that one turn. Free, it costs a turn
/// one uncontended lock.
#[derive(Default)]
struct Gate {
    lock: Mutex<()>,
    /// The Stage's thread waits at the gate.
    parked: std::sync::atomic::AtomicBool,
}

impl Gate {
    fn pass(&self) {
        if self.lock.try_lock().is_ok() {
            return;
        }
        self.parked.store(true, Ordering::Release);
        drop(self.lock.lock().unwrap());
        self.parked.store(false, Ordering::Release);
    }
}

/// The null host with a cursor plane: a cursor-only commit flips at its target vblank like a frame.
struct CursorHost {
    inner: NullHost,
    plane: bool,
    log: Log,
    calls: Calls,
    gate: Arc<Gate>,
}

impl Host for CursorHost {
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
        self.log
            .lock()
            .unwrap()
            .push((false, frame.serial, frame.target_vblank, cursor.clone()));
        self.inner.present(o, frame, damage, cursor);
    }
    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns) {
        self.inner.frame_completed(o, serial, t_done);
    }
    fn has_cursor_plane(&self, _o: OutputId) -> bool {
        self.plane
    }
    fn present_cursor(
        &mut self,
        o: OutputId,
        serial: u64,
        target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        if !self.plane {
            return false;
        }
        self.log
            .lock()
            .unwrap()
            .push((true, serial, target_vblank, cursor.clone()));
        let d = &self.inner.outputs()[o];
        let target = TargetImage::null(d.width, d.height, 1);
        self.inner.present(
            o,
            PresentInfo {
                serial,
                target_vblank,
                target,
                present_wait: None,
            },
            &Region::default(),
            cursor,
        );
        self.inner.frame_completed(o, serial, now_ns());
        true
    }
    fn set_cursor_shape(&mut self, _o: OutputId, shape: Option<CursorShape>) {
        self.calls.lock().unwrap().push(Told::Shape(shape));
    }
    fn set_cursor_image(&mut self, _o: OutputId, image: Option<&CursorImage>) {
        self.calls
            .lock()
            .unwrap()
            .push(Told::Image(image.map(|i| (i.width, i.hotspot))));
    }
    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        self.gate.pass();
        self.inner.poll(now, events);
    }
    fn wants_poll(&self) -> bool {
        self.gate.pass();
        false
    }
}

struct Running {
    ctl: Sender<StageCtl>,
    status: Arc<StageStatus>,
    join: std::thread::JoinHandle<Result<StageReport, String>>,
    _content: lince_wire::ContentEnds,
    gate: Arc<Gate>,
}

impl Running {
    fn wait(&self, timeout: Duration, pred: impl Fn(&StageStatus) -> bool) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if pred(&self.status) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        pred(&self.status)
    }

    fn stop(mut self) -> StageReport {
        self.ctl.send(StageCtl::Stop);
        self.join.join().expect("stage thread").expect("stage")
    }
}

fn start(plane: bool, log: Log) -> Running {
    start_told(plane, log, Calls::default())
}

fn start_told(plane: bool, log: Log, calls: Calls) -> Running {
    let (stage_ends, content, _dynamics) = lince_wire::channels().unwrap();
    let status = Arc::new(StageStatus::default());
    let wake = stage_ends.wake.clone();
    let (raster_tx, _raster_req) = mailbox(64, None);
    let (_raster_done, raster_rx) = mailbox(64, Some(wake.clone()));
    let (ctl, ctl_rx) = mailbox::<StageCtl>(4096, Some(wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let st = status.clone();
    let gate: Arc<Gate> = Arc::default();
    let host_gate = gate.clone();
    let join = std::thread::Builder::new()
        .name("stage".into())
        .spawn(move || -> Result<StageReport, String> {
            let _keep = (_raster_req, _raster_done);
            let outputs = [HeadlessOutput {
                name: "C".into(),
                width: 800,
                height: 480,
                period_ns: PERIOD,
                scale: 1.0,
                phase_offset_ns: 0,
            }];
            let inner = NullHost::new(&outputs).map_err(|e| e.to_string())?;
            let (mut stage, _grants) = Stage::new_null(
                CursorHost {
                    inner,
                    plane,
                    log,
                    calls,
                    gate: host_gate,
                },
                links,
                StageConfig::default(),
                ThreadStats::new(),
                st,
            )
            .map_err(|e| e.to_string())?;
            let ws = stage.add_workspace();
            let view = stage.add_view(0, ws);
            stage.set_camera(view, [0.0, 0.0], 1.0);
            let report = stage.run();
            stage.shutdown();
            Ok(report)
        })
        .unwrap();
    let r = Running {
        ctl,
        status,
        join,
        _content: content,
        gate,
    };
    assert!(
        r.wait(Duration::from_secs(5), |s| s.flips[0]
            .load(Ordering::Relaxed)
            >= 1
            && s.idle[0].load(Ordering::Relaxed)),
        "the first frame flips and the output goes idle"
    );
    r
}

#[test]
fn only_the_cursor_moved_commits_the_cursor_plane_at_most_once_per_refresh() {
    let log: Log = Arc::default();
    let mut r = start(true, log.clone());
    let frames0 = r.status.frames[0].load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(20));
    let before = log.lock().unwrap().len();
    let t0 = now_ns();
    for k in 0..40 {
        r.ctl.send(StageCtl::Pointer {
            output: 0,
            pos: [100.0 + k as f64 * 3.0, 200.0],
            kind: PointerCtl::Motion,
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    let t1 = now_ns();
    assert!(
        r.wait(Duration::from_secs(2), |s| s.idle[0]
            .load(Ordering::Relaxed)),
        "idle again"
    );
    std::thread::sleep(Duration::from_millis(20));
    let all = log.lock().unwrap().clone();
    let entries = all[before..].to_vec();
    assert!(
        entries.iter().all(|e| e.0),
        "no frame was composed for the cursor: {entries:?}"
    );
    assert_eq!(
        r.status.frames[0].load(Ordering::Relaxed),
        frames0,
        "nothing rendered"
    );
    let n = entries.len() as u64;
    let refreshes = (t1 - t0) / PERIOD + 3;
    assert!(
        n >= 2 && n <= refreshes,
        "{n} cursor commits over {refreshes} refreshes"
    );
    let mut targets: Vec<Ns> = entries.iter().map(|e| e.2).collect();
    targets.dedup();
    assert_eq!(targets.len() as u64, n, "one commit per vblank at most");
    match &entries.last().unwrap().3 {
        CursorUpdate::Move { x, y } => assert_eq!((*x, *y), (217.0, 200.0)),
        other => panic!("a move, not {other:?}"),
    }
    let report = r.stop();
    assert_eq!(
        report.counters.cursor_commits,
        all.iter().filter(|e| e.0).count() as u64
    );
}

#[test]
fn a_frame_composed_anyway_carries_the_cursor() {
    let log: Log = Arc::default();
    let mut r = start(true, log.clone());
    r.ctl.send(StageCtl::Pointer {
        output: 0,
        pos: [200.0, 200.0],
        kind: PointerCtl::Motion,
    });
    assert!(
        r.wait(Duration::from_secs(2), |_| log
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.0)),
        "a cursor-only commit"
    );
    assert!(r.wait(Duration::from_secs(2), |s| {
        s.idle[0].load(Ordering::Relaxed)
    }));
    std::thread::sleep(Duration::from_millis(20));
    log.lock().unwrap().clear();
    let flips = r.status.flips[0].load(Ordering::Relaxed);
    {
        let gate = r.gate.clone();
        let held = gate.lock.lock().unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while !gate.parked.load(Ordering::Acquire) {
            r.ctl.send(StageCtl::SweepStop { view: 0 });
            assert!(Instant::now() < end, "a turn of the Stage reaches the gate");
            std::thread::sleep(Duration::from_millis(1));
        }
        r.ctl.send(StageCtl::Pointer {
            output: 0,
            pos: [300.0, 300.0],
            kind: PointerCtl::Motion,
        });
        r.ctl.send(StageCtl::Redraw { output: 0 });
        drop(held);
    }
    assert!(r.wait(
        Duration::from_secs(2),
        |s| s.flips[0].load(Ordering::Relaxed) > flips && s.idle[0].load(Ordering::Relaxed)
    ));
    let entries = log.lock().unwrap().clone();
    assert_eq!(entries.len(), 1, "one commit: {entries:?}");
    assert!(!entries[0].0, "a frame");
    assert_eq!(entries[0].3, CursorUpdate::Move { x: 300.0, y: 300.0 });
    r.stop();
}

#[test]
fn a_host_without_a_cursor_plane_is_never_asked_and_the_change_stays_for_the_program() {
    let log: Log = Arc::default();
    let mut r = start(false, log.clone());
    let frames0 = r.status.frames[0].load(Ordering::Relaxed);
    for k in 0..30 {
        r.ctl.send(StageCtl::Pointer {
            output: 0,
            pos: [50.0 + k as f64, 60.0],
            kind: PointerCtl::Motion,
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(r.wait(Duration::from_secs(2), |s| {
        s.idle[0].load(Ordering::Relaxed)
    }));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(
        r.status.frames[0].load(Ordering::Relaxed),
        frames0,
        "nothing rendered"
    );
    r.ctl.send(StageCtl::Redraw { output: 0 });
    assert!(r.wait(
        Duration::from_secs(2),
        |s| s.frames[0].load(Ordering::Relaxed) > frames0 && s.idle[0].load(Ordering::Relaxed)
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    r.ctl.send(StageCtl::Cursor {
        output: 0,
        reply: tx,
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CursorUpdate::Move { x: 79.0, y: 60.0 }
    );
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|e| e.3 == CursorUpdate::Unchanged || !e.0),
        "nothing was committed to a plane"
    );
    let report = r.stop();
    assert_eq!(report.counters.cursor_commits, 0);
}

/// A program's cursor surface (`Commit::cursor_hotspot`): its shared-memory buffer becomes its
/// cursor image at the commit, premultiplied ARGB with its hotspot; a commit without a buffer moves
/// the hotspot with a new serial; a buffer past 256 px gives none (the default arrow stands in).
#[test]
fn a_program_cursor_surface_becomes_its_cursor_image() {
    use lince_stage::surfaces::{Attach, Commit, ShmDesc, drm_format};
    let (stage_ends, _content, _dynamics) = lince_wire::channels().unwrap();
    let wake = stage_ends.wake.clone();
    let (raster_tx, _raster_req) = mailbox(64, None);
    let (_raster_done, raster_rx) = mailbox(64, Some(wake.clone()));
    let (_ctl, ctl_rx) = mailbox::<StageCtl>(16, Some(wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let outputs = [HeadlessOutput {
        name: "C".into(),
        width: 320,
        height: 240,
        period_ns: PERIOD,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let host = NullHost::new(&outputs).unwrap();
    let (mut stage, _grants) = Stage::new_null(
        host,
        links,
        StageConfig::default(),
        ThreadStats::new(),
        Arc::new(StageStatus::default()),
    )
    .unwrap();
    let px: [u32; 4] = [0xFFFF_0000, 0x8000_0000, 0xFF00_FF00, 0x0000_0000];
    let shm = |w: u32, h: u32| ShmDesc {
        width: w,
        height: h,
        stride: w * 4,
        fourcc: drm_format::ARGB8888,
        bytes_per_pixel: 4,
        copy: Arc::new(move |r: [i32; 4], dst: &mut [u8], stride: usize| {
            for y in 0..r[3] as usize {
                for x in 0..r[2] as usize {
                    let v = px[(y * 2 + x) % 4];
                    dst[y * stride + x * 4..y * stride + x * 4 + 4]
                        .copy_from_slice(&v.to_le_bytes());
                }
            }
            true
        }),
    };
    stage.import_shm(1, shm(2, 2)).unwrap();
    stage.import_shm(2, shm(300, 2)).unwrap();
    stage.commit(
        9,
        Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            damage: vec![[0, 0, 2, 2]],
            cursor_hotspot: Some([1, 0]),
            ..Default::default()
        },
    );
    let (s1, img) = stage
        .program_cursor_image(9)
        .map(|(s, i)| (s, i.clone()))
        .expect("an image");
    assert_eq!((img.width, img.height, img.hotspot), (2, 2, [1, 0]));
    assert_eq!(&img.argb[..], &px[..]);
    stage.commit(
        9,
        Commit {
            serial: 2,
            cursor_hotspot: Some([0, 1]),
            ..Default::default()
        },
    );
    let (s2, img) = stage
        .program_cursor_image(9)
        .map(|(s, i)| (s, i.clone()))
        .expect("still an image");
    assert!(s2 > s1, "a new serial");
    assert_eq!((img.hotspot, &img.argb[..]), ([0, 1], &px[..]));
    stage.commit(
        9,
        Commit {
            serial: 3,
            attach: Attach::Buffer(2),
            damage: vec![[0, 0, 300, 2]],
            cursor_hotspot: Some([0, 0]),
            ..Default::default()
        },
    );
    assert!(
        stage.program_cursor_image(9).is_none(),
        "past 256 px: the default arrow"
    );
    assert!(stage.program_cursor_image(10).is_none());
    stage.shutdown();
}

/// A shared-memory buffer of `w` × `h` px, every pixel `px` (premultiplied ARGB).
fn cursor_shm(w: u32, h: u32, px: u32) -> lince_stage::surfaces::ShmDesc {
    use lince_stage::surfaces::{ShmDesc, drm_format};
    ShmDesc {
        width: w,
        height: h,
        stride: w * 4,
        fourcc: drm_format::ARGB8888,
        bytes_per_pixel: 4,
        copy: Arc::new(move |r: [i32; 4], dst: &mut [u8], stride: usize| {
            for y in 0..r[3] as usize {
                for x in 0..r[2] as usize {
                    dst[y * stride + x * 4..y * stride + x * 4 + 4]
                        .copy_from_slice(&px.to_le_bytes());
                }
            }
            true
        }),
    }
}

/// A program window over the whole output, its cursor surface 9 with a 2 × 2 image (hotspot
/// [1, 0]) as its program's cursor, and the pointer on the window.
fn program_with_its_cursor(r: &mut Running) -> lince_wire::WindowId {
    use lince_stage::shell::placements::Pose;
    use lince_stage::stage::ProgramCursor;
    use lince_stage::stage::proto::SurfaceCtl;
    use lince_stage::surfaces::{Attach, Commit, TreeSurface};
    let (tx, rx) = std::sync::mpsc::channel();
    let flips = r.status.flips[0].load(Ordering::Relaxed);
    r.ctl.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [4_000.0, 3_000.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [4_000.0, 3_000.0],
        }],
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    assert!(
        r.wait(PATIENCE, |s| s.flips[0].load(Ordering::Relaxed) > flips
            && s.idle[0].load(Ordering::Relaxed)),
        "the window shown"
    );
    r.ctl.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer: 50,
        desc: cursor_shm(2, 2, 0xFF00_00FF),
        reply: None,
    }));
    r.ctl.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer: 51,
        desc: cursor_shm(3, 3, 0x8000_0000),
        reply: None,
    }));
    r.ctl.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 9,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(50),
            damage: vec![[0, 0, 2, 2]],
            cursor_hotspot: Some([1, 0]),
            ..Default::default()
        },
    }));
    r.ctl.send(StageCtl::ProgramCursor {
        window,
        cursor: ProgramCursor::Surface(9),
    });
    r.ctl.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 400.0],
        kind: PointerCtl::Motion,
    });
    window
}

/// A new image of surface 9: 3 × 3 with hotspot [2, 2].
fn new_cursor_image(r: &mut Running, serial: u64, hotspot: [i32; 2]) {
    use lince_stage::stage::proto::SurfaceCtl;
    use lince_stage::surfaces::{Attach, Commit};
    r.ctl.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 9,
        commit: Commit {
            serial,
            attach: Attach::Buffer(51),
            damage: vec![[0, 0, 3, 3]],
            cursor_hotspot: Some(hotspot),
            ..Default::default()
        },
    }));
}

/// The ceiling of a wait on a condition under load; a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// A program's own cursor image on a host without a cursor plane (DR-47): the host is given it
/// while the program's window has the pointer, again at each new image and hotspot, and the shape
/// after it when the program asks for one.
#[test]
fn a_programs_own_cursor_image_goes_to_a_host_without_a_cursor_plane() {
    use lince_stage::stage::ProgramCursor;
    let (log, calls) = (Log::default(), Calls::default());
    let mut r = start_told(false, log.clone(), calls.clone());
    let window = program_with_its_cursor(&mut r);
    let told = |want: &Told| calls.lock().unwrap().iter().any(|c| c == want);
    assert!(
        r.wait(PATIENCE, |_| told(&Told::Image(Some((2, [1, 0]))))),
        "the image: {:?}",
        calls.lock().unwrap()
    );
    new_cursor_image(&mut r, 2, [2, 2]);
    assert!(
        r.wait(PATIENCE, |_| told(&Told::Image(Some((3, [2, 2]))))),
        "the new image: {:?}",
        calls.lock().unwrap()
    );
    new_cursor_image(&mut r, 3, [0, 1]);
    assert!(
        r.wait(PATIENCE, |_| told(&Told::Image(Some((3, [0, 1]))))),
        "the moved hotspot: {:?}",
        calls.lock().unwrap()
    );
    calls.lock().unwrap().clear();
    r.ctl.send(StageCtl::ProgramCursor {
        window,
        cursor: ProgramCursor::Shape(CursorShape::Text),
    });
    assert!(
        r.wait(PATIENCE, |_| calls.lock().unwrap().ends_with(&[
            Told::Image(None),
            Told::Shape(Some(CursorShape::Text))
        ])),
        "the shape after the image: {:?}",
        calls.lock().unwrap()
    );
    r.ctl.send(StageCtl::ProgramCursor {
        window,
        cursor: ProgramCursor::Surface(9),
    });
    assert!(
        r.wait(PATIENCE, |_| calls.lock().unwrap().last()
            == Some(&Told::Image(Some((3, [0, 1]))))),
        "the image again: {:?}",
        calls.lock().unwrap()
    );
    assert!(
        log.lock().unwrap().iter().all(|e| !e.0),
        "no cursor-only commit"
    );
    r.stop();
}

/// A program's own cursor image on a cursor plane (DR-47): committed as an image while the
/// program's window has the pointer, again only when the image or its hotspot changes; a motion
/// moves it.
#[test]
fn a_programs_own_cursor_image_goes_to_the_cursor_plane_once_per_image() {
    let (log, calls) = (Log::default(), Calls::default());
    let mut r = start_told(true, log.clone(), calls.clone());
    program_with_its_cursor(&mut r);
    let images = |log: &Log| -> Vec<(u32, [i32; 2], f32, f32)> {
        log.lock()
            .unwrap()
            .iter()
            .filter_map(|e| match &e.3 {
                CursorUpdate::Image {
                    width,
                    hotspot,
                    x,
                    y,
                    ..
                } => Some((*width, *hotspot, *x, *y)),
                _ => None,
            })
            .collect()
    };
    assert!(
        r.wait(PATIENCE, |_| images(&log).contains(&(
            2,
            [1, 0],
            600.0,
            400.0
        ))),
        "the image at the pointer: {:?}",
        log.lock().unwrap()
    );
    let n = images(&log).len();
    for k in 1..=10 {
        r.ctl.send(StageCtl::Pointer {
            output: 0,
            pos: [600.0 + k as f64, 400.0],
            kind: PointerCtl::Motion,
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        r.wait(PATIENCE, |_| log
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.3 == CursorUpdate::Move { x: 610.0, y: 400.0 })),
        "moved: {:?}",
        log.lock().unwrap()
    );
    assert_eq!(images(&log).len(), n, "no image for a move");
    new_cursor_image(&mut r, 2, [2, 2]);
    assert!(
        r.wait(PATIENCE, |_| images(&log).contains(&(
            3,
            [2, 2],
            610.0,
            400.0
        ))),
        "the new image: {:?}",
        log.lock().unwrap()
    );
    assert_eq!(images(&log).len(), n + 1, "once");
    assert!(
        calls
            .lock()
            .unwrap()
            .iter()
            .all(|c| !matches!(c, Told::Image(_))),
        "{:?}",
        calls.lock().unwrap()
    );
    r.stop();
}
