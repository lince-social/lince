//! The latch hold of a layout transaction (C2 g part 3; DS-92) on a Stage with no GPU: a tiled
//! program that commits its new size while the layout still waits for another keeps its tree, its
//! box and its old buffer on screen; when the last one answers — or after 150 ms — every window
//! shows its new buffer in its slot, in the same frame. Two commits during one hold; a window
//! mapped into a transaction; input that hits what is shown. The test's extension is a stand-in
//! glue (it records the sizes asked, the surface events and the presses routed to programs); the
//! test plays the programs (commits, trees, answers) and Content (commands).

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{PointerCtl, ProgramEv, ProgramInput, Stage};
use lince_stage::surfaces::{
    Attach, Commit, DmabufDesc, DmabufPlane, StageExtension, SurfaceEvent, TreeSurface, drm_format,
};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ShellRequest, Txn, WindowId, button};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
/// The windows' surfaces.
const S1: u64 = 11;
const S2: u64 = 12;
const SLOT: [f32; 2] = [400.0, 480.0];

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

#[derive(Default)]
struct Seen {
    /// (window, serial, size) of each size asked.
    asked: Vec<(WindowId, u32, [f32; 2])>,
    /// Buffers released to their programs.
    released: Vec<u64>,
    /// Presses routed to programs: the window and the point in it.
    pressed: Vec<(WindowId, [f32; 2])>,
}

struct Glue {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
    seen: Arc<Mutex<Seen>>,
}

impl StageExtension<NullHost> for Glue {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.fd.as_fd()]
    }
    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: lince_stage::time::Ns) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
        while let Some(f) = self.calls.lock().expect("calls").pop_front() {
            f(stage);
        }
    }
    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, events: &[SurfaceEvent]) {
        let mut seen = self.seen.lock().expect("seen");
        seen.released.extend(events.iter().filter_map(|e| {
            if let SurfaceEvent::Release { buffer } = e {
                Some(*buffer)
            } else {
                None
            }
        }));
    }
    fn program_input(&mut self, _stage: &mut Stage<NullHost>, input: &[ProgramInput]) {
        let mut seen = self.seen.lock().expect("seen");
        for i in input {
            match &i.ev {
                ProgramEv::Configure { serial, size, .. } => {
                    seen.asked.push((i.window, *serial, *size))
                }
                ProgramEv::Button {
                    pressed: true,
                    local,
                    ..
                } => seen.pressed.push((i.window, *local)),
                _ => {}
            }
        }
    }
}

struct Rig {
    stage: StageHandle,
    content: ContentEnds,
    calls: Arc<Mutex<VecDeque<Call>>>,
    seen: Arc<Mutex<Seen>>,
    kick: OwnedFd,
    turn: u64,
    ws: u8,
    windows: [WindowId; 2],
}

/// What the Stage shows of a window: the buffer its surface shows now and the one pending, and
/// its box (centre, size).
type Shown = (Option<u64>, Option<u64>, [f64; 2], [f32; 2]);

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

fn tree(surface: u64, size: [f32; 2]) -> Vec<TreeSurface> {
    vec![TreeSurface {
        surface,
        offset: [0.0, 0.0],
        size,
    }]
}

impl Rig {
    fn call<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut Stage<NullHost>) -> R + Send + 'static,
    ) -> R {
        let (tx, rx) = mpsc::channel();
        self.calls
            .lock()
            .expect("calls")
            .push_back(Box::new(move |s| {
                let _ = tx.send(f(s));
            }));
        rustix::io::write(&self.kick, &1u64.to_ne_bytes()).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    fn command(&mut self, cmd: u32) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn {
            turn: self.turn,
            shell: vec![ShellRequest::Command { command: cmd }],
            ..Default::default()
        }));
        self.content.txn_tx.flush();
    }

    fn import(&mut self, buffer: u64, size: [u32; 2]) {
        let (tx, rx) = mpsc::channel();
        let desc = DmabufDesc {
            fourcc: drm_format::ARGB8888,
            width: size[0],
            height: size[1],
            modifier: drm_format::MOD_LINEAR,
            y_inverted: false,
            planes: vec![DmabufPlane {
                fd: eventfd(),
                offset: 0,
                stride: size[0] * 4,
            }],
        };
        self.stage.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer,
            desc,
            reply: Some(tx),
        }));
        rx.recv_timeout(PATIENCE).expect("reply").expect("imported");
    }

    fn shown(&mut self, window: WindowId, surface: u64) -> Shown {
        self.call(move |s| {
            let p = s.surface_probe(surface);
            let row = s.window_row(window).expect("row") as usize;
            let pl = &s.shell().placements;
            (
                p.as_ref().and_then(|p| p.current),
                p.as_ref().and_then(|p| p.pending),
                [pl.resolved[row].pos[0], pl.resolved[row].pos[1]],
                [2.0 * pl.half_ext[row][0], 2.0 * pl.half_ext[row][1]],
            )
        })
    }

    fn wait_current(&mut self, window: WindowId, surface: u64, buffer: u64) -> Shown {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let s = self.shown(window, surface);
            if s.0 == Some(buffer) {
                return s;
            }
            assert!(
                Instant::now() < deadline,
                "buffer {buffer} never became current: {s:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The sizes asked since the last look, once there are `n`.
    fn asked(&mut self, n: usize) -> Vec<(WindowId, u32, [f32; 2])> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            {
                let mut seen = self.seen.lock().expect("seen");
                if seen.asked.len() >= n {
                    return std::mem::take(&mut seen.asked);
                }
            }
            assert!(
                Instant::now() < deadline,
                "{n} sizes asked: {:?}",
                self.seen.lock().expect("seen").asked
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The program of `window` commits `buffer` on `surface` at `size`; with `serial`, that commit
    /// answers the Stage's ask.
    fn program_commits(
        &mut self,
        window: WindowId,
        surface: u64,
        buffer: u64,
        size: [f32; 2],
        serial: Option<u32>,
    ) {
        self.call(move |s| {
            s.commit(
                surface,
                Commit {
                    serial: buffer,
                    attach: Attach::Buffer(buffer),
                    ..Default::default()
                },
            );
            s.set_window_tree(window, size, &tree(surface, size));
            if let Some(serial) = serial {
                s.window_configured(window, serial);
            }
        });
    }

    /// As `program_commits`, the other way round: the window's new tree first, then its commit
    /// (the order the glue has for a window whose frame is given by its geometry).
    fn program_resizes(
        &mut self,
        window: WindowId,
        surface: u64,
        buffer: u64,
        size: [f32; 2],
        serial: u32,
    ) {
        self.call(move |s| {
            s.set_window_tree(window, size, &tree(surface, size));
            s.commit(
                surface,
                Commit {
                    serial: buffer,
                    attach: Attach::Buffer(buffer),
                    ..Default::default()
                },
            );
            s.window_configured(window, serial);
        });
    }

    /// Frames flip until the screen shows what is placed now (a press acts on what it shows).
    fn flipped(&mut self) {
        let from = self.stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed);
        let deadline = Instant::now() + PATIENCE;
        while self.stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed) < from + 3 {
            self.stage.send(StageCtl::Redraw { output: 0 });
            assert!(Instant::now() < deadline, "frames flip");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn released(&mut self) -> Vec<u64> {
        self.seen.lock().expect("seen").released.clone()
    }

    fn wait_released(&mut self, buffer: u64) {
        let deadline = Instant::now() + PATIENCE;
        while !self.released().contains(&buffer) {
            assert!(
                Instant::now() < deadline,
                "buffer {buffer} never came back: {:?}",
                self.released()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A left press at device `pos`: the window it reached and the point in it, if any. A second
    /// press follows on W2, which lies under device (650, 240) before and after any layout here:
    /// input reaches the glue in order, so once W2's press has arrived the first one has too, or
    /// it went to no program.
    fn press(&mut self, pos: [f64; 2]) -> Option<(WindowId, [f32; 2])> {
        self.seen.lock().expect("seen").pressed.clear();
        for at in [pos, [650.0, 240.0]] {
            self.stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Motion,
            });
            self.stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Press {
                    button: button::LEFT,
                },
            });
            self.stage.send(StageCtl::Pointer {
                output: 0,
                pos: at,
                kind: PointerCtl::Release {
                    button: button::LEFT,
                },
            });
        }
        let w2 = self.windows[1];
        let deadline = Instant::now() + PATIENCE;
        loop {
            let pressed = self.seen.lock().expect("seen").pressed.clone();
            if pressed.last().is_some_and(|p| p.0 == w2)
                && (pressed.len() > 1 || pressed.len() == 1)
            {
                return (pressed.len() > 1).then(|| pressed[0]);
            }
            assert!(
                Instant::now() < deadline,
                "W2's press reaches its program: {pressed:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// The canvas (view 0, 800 × 480 at zoom 1 on the origin: device = world + (400, 240)) with two
/// program windows of 300 × 200, W1 at (−150, 0) and W2 at (250, 0), each showing a buffer (1 and
/// 2). In scrolling columns W1 takes the first half and W2 the second: (−200, 0) and (200, 0),
/// 400 × 480 each.
fn start() -> Rig {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let fd = eventfd();
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let glue = Glue {
        fd,
        calls: calls.clone(),
        seen: seen.clone(),
    };
    let (stage, _grants, (ws, windows)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            let w1 = s
                .map_window(
                    ws,
                    Pose::flat(-150.0, 0.0),
                    [300.0, 200.0],
                    &tree(S1, [300.0, 200.0]),
                )
                .expect("w1");
            let w2 = s
                .map_window(
                    ws,
                    Pose::flat(250.0, 0.0),
                    [300.0, 200.0],
                    &tree(S2, [300.0, 200.0]),
                )
                .expect("w2");
            ((ws, [w1, w2]), glue)
        })
        .expect("stage");
    let mut r = Rig {
        stage,
        content,
        calls,
        seen,
        kick,
        turn: 0,
        ws,
        windows,
    };
    for (buffer, size) in [
        (1, [300, 200]),
        (2, [300, 200]),
        (3, [400, 480]),
        (4, [400, 480]),
        (5, [400, 480]),
        (6, [300, 200]),
    ] {
        r.import(buffer, size);
    }
    let [w1, w2] = r.windows;
    r.call(|s| {
        s.commit(
            S1,
            Commit {
                serial: 1,
                attach: Attach::Buffer(1),
                ..Default::default()
            },
        );
        s.commit(
            S2,
            Commit {
                serial: 2,
                attach: Attach::Buffer(2),
                ..Default::default()
            },
        );
    });
    r.wait_current(w1, S1, 1);
    r.wait_current(w2, S2, 2);
    r
}

#[test]
fn windows_that_resize_at_different_times_show_their_new_buffers_in_their_slots_together() {
    let mut r = start();
    let [w1, w2] = r.windows;
    r.command(command::LAYOUT_COLUMNS);
    let asked = r.asked(2);
    assert_eq!(
        asked.iter().map(|a| (a.0, a.2)).collect::<Vec<_>>(),
        vec![(w1, SLOT), (w2, SLOT)]
    );
    r.program_commits(w1, S1, 3, SLOT, Some(asked[0].1));
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        r.shown(w1, S1),
        (Some(1), Some(3), [-150.0, 0.0], [300.0, 200.0]),
        "held: its old picture where it was"
    );
    assert_eq!(r.press([390.0, 240.0]), Some((w1, [290.0, 100.0])));
    assert_eq!(
        r.press([120.0, 100.0]),
        None,
        "outside the old box: the canvas"
    );
    r.program_resizes(w2, S2, 4, SLOT, asked[1].1);
    let first = r.wait_current(w1, S1, 3);
    assert_eq!(
        (first.2, first.3),
        ([-200.0, 0.0], SLOT),
        "W1 in its slot at its new size with its new buffer"
    );
    assert_eq!(r.wait_current(w2, S2, 4).3, SLOT);
    assert_eq!(r.shown(w2, S2), (Some(4), None, [200.0, 0.0], SLOT));
    r.wait_released(1);
    r.wait_released(2);
    r.flipped();
    assert_eq!(r.press([120.0, 100.0]), Some((w1, [120.0, 100.0])));
    assert_eq!(r.call(|s| s.layout_transactions()), [1, 0]);
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_program_that_never_commits_holds_the_other_for_150_ms_and_two_commits_show_the_newest() {
    let mut r = start();
    let [w1, w2] = r.windows;
    let t = Instant::now();
    r.command(command::LAYOUT_COLUMNS);
    let asked = r.asked(2);
    r.program_commits(w1, S1, 3, SLOT, Some(asked[0].1));
    r.program_commits(w1, S1, 5, SLOT, None);
    assert_eq!(r.shown(w1, S1).0, Some(1), "held");
    let shown = r.wait_current(w1, S1, 5);
    assert!(
        t.elapsed() >= Duration::from_millis(140),
        "not before W2's time was up: {:?}",
        t.elapsed()
    );
    assert_eq!((shown.1, shown.2, shown.3), (None, [-200.0, 0.0], SLOT));
    r.wait_released(3);
    r.wait_released(1);
    assert!(
        !r.released().contains(&5),
        "the buffer shown stays with the Stage"
    );
    assert_eq!(
        r.shown(w2, S2),
        (Some(2), None, [0.0 + 150.0, -240.0 + 100.0], [300.0, 200.0])
    );
    assert_eq!(r.call(|s| s.layout_transactions()), [1, 1]);
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_window_mapped_while_a_layout_waits_appears_when_the_wait_ends() {
    let mut r = start();
    let [w1, _] = r.windows;
    let ws = r.ws;
    r.command(command::LAYOUT_COLUMNS);
    let asked = r.asked(2);
    const S3: u64 = 13;
    let w3 = r.call(move |s| {
        let w3 = s
            .map_window(
                ws,
                Pose::flat(0.0, 0.0),
                [300.0, 200.0],
                &tree(S3, [300.0, 200.0]),
            )
            .expect("w3");
        s.commit(
            S3,
            Commit {
                serial: 9,
                attach: Attach::Buffer(6),
                ..Default::default()
            },
        );
        w3
    });
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        r.call(move |s| s.surface_probe(S3).and_then(|p| p.window)),
        None,
        "kept aside while the layout waits"
    );
    r.program_commits(w1, S1, 3, SLOT, Some(asked[0].1));
    let deadline = Instant::now() + PATIENCE;
    while r.call(move |s| s.surface_probe(S3).and_then(|p| p.window)) != Some(w3) {
        assert!(
            Instant::now() < deadline,
            "the new window's first tree was lost"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    r.wait_current(w1, S1, 3);
    r.stage.stop().expect("clean stop");
}

/// Measures what the latch hold costs (build with `--features measure`, the `fast` profile,
/// `-- --ignored --nocapture`): on the null Stage at 60 Hz, 1920 × 1080, 30 program windows each
/// committing a buffer for every frame, the Stage's time per frame from its latch to its
/// submission — on a free canvas, where no transaction is ever open, and tiled with a layout
/// transaction open the whole time: every 100 ms the layout changes and every program is asked
/// another size, 29 commit it at once and one never does, so 29 windows' trees and commits wait
/// each time. 300 frames each, three runs each.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_windows_committing_every_frame_with_and_without_a_transaction_open() {
    use lince_stage::host::headless::HeadlessOutput;
    const N: u64 = 30;
    const FRAMES: usize = 300;
    for tiled in [false, true] {
        let mut medians = Vec::new();
        let mut p95s = Vec::new();
        let mut maxes = Vec::new();
        let mut held = [0u64; 2];
        for _ in 0..3 {
            let (ends, content, dynamics) = lince_wire::channels().expect("channels");
            std::mem::forget(dynamics);
            let fd = eventfd();
            let kick = fd.try_clone().expect("dup");
            let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
            let seen: Arc<Mutex<Seen>> = Arc::default();
            let glue = Glue {
                fd,
                calls: calls.clone(),
                seen: seen.clone(),
            };
            let cfg = NullStageConfig {
                outputs: vec![HeadlessOutput {
                    name: "M".into(),
                    width: 1920,
                    height: 1080,
                    period_ns: 16_666_667,
                    scale: 1.0,
                    phase_offset_ns: 0,
                }],
                ..NullStageConfig::default()
            };
            let (stage, _grants, (ws, windows)) = spawn_null_with(cfg, ends, move |s| {
                let ws = s.add_workspace();
                let v = s.add_view(0, ws);
                s.set_camera(v, [0.0, 0.0], 1.0);
                let windows: Vec<WindowId> = (0..N)
                    .map(|k| {
                        s.map_window(
                            ws,
                            Pose::flat(
                                (k % 6) as f64 * 310.0 - 800.0,
                                (k / 6) as f64 * 210.0 - 420.0,
                            ),
                            [300.0, 200.0],
                            &tree(100 + k, [300.0, 200.0]),
                        )
                        .expect("window")
                    })
                    .collect();
                ((ws, windows), glue)
            })
            .expect("stage");
            let mut r = Rig {
                stage,
                content,
                calls,
                seen,
                kick,
                turn: 0,
                ws,
                windows: [windows[0], windows[1]],
            };
            for k in 0..N {
                r.import(1000 + 2 * k, [300, 200]);
                r.import(1001 + 2 * k, [300, 200]);
            }
            let frames = |r: &mut Rig| r.call(|s| s.frame_records(0).len());
            let commit_all = |r: &mut Rig, n: u64| {
                r.call(move |s| {
                    for k in 0..N {
                        s.commit(
                            100 + k,
                            Commit {
                                serial: n,
                                attach: Attach::Buffer(1000 + 2 * k + n % 2),
                                ..Default::default()
                            },
                        );
                    }
                })
            };
            for n in 0..10 {
                commit_all(&mut r, n);
                std::thread::sleep(Duration::from_millis(17));
            }
            let first = frames(&mut r);
            let mut layout = 0u32;
            let mut n = 10u64;
            let deadline = Instant::now() + Duration::from_secs(120);
            while frames(&mut r) < first + FRAMES && Instant::now() < deadline {
                if tiled && n.is_multiple_of(6) {
                    layout += 1;
                    r.command(if layout.is_multiple_of(2) {
                        command::LAYOUT_GRID
                    } else {
                        command::LAYOUT_COLUMNS
                    });
                    let before = n;
                    let asked = {
                        let deadline = Instant::now() + Duration::from_millis(50);
                        loop {
                            let got = std::mem::take(&mut r.seen.lock().expect("seen").asked);
                            if !got.is_empty() || Instant::now() >= deadline {
                                break got;
                            }
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    };
                    let first_window = windows[0];
                    r.call(move |s| {
                        for (window, serial, size) in asked {
                            if window != first_window {
                                s.set_window_tree(
                                    window,
                                    size,
                                    &tree(100 + u64::from(window), size),
                                );
                                s.window_configured(window, serial);
                            }
                        }
                    });
                    let _ = before;
                }
                let at = frames(&mut r);
                commit_all(&mut r, n);
                n += 1;
                let wait = Instant::now() + Duration::from_millis(100);
                while frames(&mut r) == at && Instant::now() < wait {
                    std::thread::sleep(Duration::from_micros(500));
                }
            }
            let (recs, counts) = r.call(|s| (s.frame_records(0), s.layout_transactions()));
            let mut cpu: Vec<u64> = recs
                .iter()
                .skip(first)
                .map(|f| f.t_submitted.saturating_sub(f.t_latch))
                .collect();
            cpu.sort_unstable();
            let at = |q: f64| {
                cpu.get(((cpu.len() as f64 - 1.0) * q) as usize)
                    .copied()
                    .unwrap_or(0) as f64
                    / 1e3
            };
            medians.push(at(0.5));
            p95s.push(at(0.95));
            maxes.push(at(1.0));
            held = counts;
            r.stage.stop().expect("clean stop");
        }
        let mid = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            (v[1], v[0], v[2])
        };
        println!(
            "{N} windows committing every frame, {}: the Stage's time per frame, latch to submission — median {:?} µs, p95 {:?} µs, max {:?} µs (the middle of three runs, its least, its most); layout transactions in the last run {:?}",
            if tiled {
                "tiled, a transaction open throughout"
            } else {
                "a free canvas, no transaction"
            },
            mid(&mut medians),
            mid(&mut p95s),
            mid(&mut maxes),
            held
        );
    }
}
