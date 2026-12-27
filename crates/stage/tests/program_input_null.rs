use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{PointerConstraint, PointerCtl, ProgramEv, ProgramInput, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent, TreeSurface};
use lince_wire::WindowId;
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

const ZOOM: f64 = 0.065;

fn start(cards: usize) -> (StageHandle, WindowId) {
    start_with(cards, |_| {})
}

fn start_with(
    cards: usize,
    setup: impl FnOnce(&mut Stage<NullHost>) + Send + 'static,
) -> (StageHandle, WindowId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, move |s| {
        canvas(s, cards);
        setup(s);
    })
    .expect("stage");
    map_window(stage)
}

fn canvas(s: &mut Stage<NullHost>, cards: usize) {
    let ws = s.add_workspace();
    let v = s.add_view(0, ws);
    s.set_camera(v, [0.0, 0.0], ZOOM);
    let (cols, pitch) = (40usize, [292.0, 262.0]);
    let rows = cards.div_ceil(cols).max(1);
    for k in 0..cards {
        let (c, r) = ((k % cols) as f64, (k / cols) as f64);
        let pos = [
            (c - cols as f64 * 0.5) * pitch[0],
            (r - rows as f64 * 0.5) * pitch[1],
        ];
        s.add_item(
            ws,
            Pose::flat(pos[0], pos[1]),
            [140.0, 56.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("card");
    }
}

fn map_window(mut stage: StageHandle) -> (StageHandle, WindowId) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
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
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    (stage, window)
}

fn barrier(stage: &mut StageHandle) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
}

fn motions(stage: &mut StageHandle, n: usize) {
    for k in 0..n {
        let a = k as f64 * 0.37;
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [400.0 + 40.0 * a.cos(), 240.0 + 30.0 * a.sin()],
            kind: PointerCtl::Motion,
        });
        if k % 256 == 255 {
            barrier(stage);
        }
    }
    barrier(stage);
}

fn take_motions_when(
    stage: &StageHandle,
    window: WindowId,
    done: impl Fn(&[[f32; 2]]) -> bool,
) -> Vec<[f32; 2]> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        {
            let mut p = stage.status.program_input.lock().expect("input");
            let got: Vec<[f32; 2]> = p
                .iter()
                .filter(|i| i.window == window)
                .filter_map(|i| {
                    if let ProgramEv::Motion { local, .. } = i.ev {
                        Some(local)
                    } else {
                        None
                    }
                })
                .collect();
            if done(&got) {
                p.clear();
                return got;
            }
            assert!(
                Instant::now() < deadline,
                "timed out with {} motions",
                got.len()
            );
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn take_motions(stage: &StageHandle, window: WindowId, n: usize) -> Vec<[f32; 2]> {
    take_motions_when(stage, window, |m| m.len() >= n)
}

#[cfg(feature = "measure")]
fn stage_cpu_ns(stage: &StageHandle) -> u64 {
    let tid = stage.stats.tid.load(std::sync::atomic::Ordering::Relaxed);
    std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat"))
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0)
}

#[test]
fn every_motion_over_a_window_reaches_its_program_whatever_the_canvas_holds() {
    for cards in [0, 1_000] {
        let (mut stage, window) = start(cards);
        motions(&mut stage, 600);
        let got = take_motions(&stage, window, 600);
        assert_eq!(
            got.len(),
            600,
            "{cards} cards: every motion, none coalesced"
        );
        let a = 599.0 * 0.37f64;
        let want = [
            (2_000.0 + 40.0 * a.cos() / ZOOM) as f32,
            (1_500.0 + 30.0 * a.sin() / ZOOM) as f32,
        ];
        let last = got[got.len() - 1];
        assert!(
            (last[0] - want[0]).abs() < 0.5 && (last[1] - want[1]).abs() < 0.5,
            "{cards} cards: {last:?} for {want:?}"
        );
        stage.stop().expect("clean stop");
    }
}

#[test]
fn a_motion_off_the_window_is_not_the_programs_and_coming_back_is() {
    let (mut stage, window) = start(1_000);
    motions(&mut stage, 10);
    assert_eq!(take_motions(&stage, window, 10).len(), 10);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [300.0, 240.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 50.0],
        kind: PointerCtl::Motion,
    });
    barrier(&mut stage);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [301.0, 241.0],
        kind: PointerCtl::Motion,
    });
    let back = (2_000.0 + (301.0 - 400.0) / ZOOM) as f32;
    let got = take_motions_when(&stage, window, |m| {
        m.iter().any(|l| (l[0] - back).abs() < 0.5)
    });
    assert_eq!(
        got.len(),
        2,
        "the motion off the window is not the program's: {got:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_window_that_locks_the_pointer_gets_relative_motion_and_the_cursor_stays() {
    let (mut stage, window) = start(1_000);
    motions(&mut stage, 1);
    take_motions(&stage, window, 1);
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(lince_stage::stage::PointerConstraint::Lock),
    });
    for k in 0..100 {
        let d = [1.0 + k as f64 * 0.01, -0.5];
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [500.0, 300.0],
            kind: PointerCtl::Relative {
                delta: d,
                unaccel: [d[0] * 0.8, d[1] * 0.8],
            },
        });
    }
    let deadline = Instant::now() + PATIENCE;
    let relative = |p: &[lince_stage::stage::ProgramInput]| {
        p.iter()
            .filter(|i| i.window == window && matches!(i.ev, ProgramEv::RelativeMotion { .. }))
            .count()
    };
    while relative(&stage.status.program_input.lock().expect("input")) < 100 {
        assert!(Instant::now() < deadline, "the relative motions arrive");
        std::thread::sleep(Duration::from_millis(1));
    }
    let p = stage.status.program_input.lock().expect("input");
    let rel: Vec<([f64; 2], [f64; 2])> = p
        .iter()
        .filter(|i| i.window == window)
        .filter_map(|i| {
            if let ProgramEv::RelativeMotion { delta, unaccel, .. } = i.ev {
                Some((delta, unaccel))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        rel.len(),
        100,
        "every relative motion reaches the locked window"
    );
    assert_eq!(rel[99], ([1.99, -0.5], [1.99 * 0.8, -0.4]));
    assert!(
        !p.iter().any(|i| matches!(i.ev, ProgramEv::Motion { .. })),
        "the cursor stays where it is: no motion"
    );
    drop(p);
    stage.stop().expect("clean stop");
}

fn take_events_when(
    stage: &StageHandle,
    window: WindowId,
    done: impl Fn(&[ProgramEv]) -> bool,
) -> Vec<ProgramEv> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        {
            let mut p = stage.status.program_input.lock().expect("input");
            let got: Vec<ProgramEv> = p
                .iter()
                .filter(|i| i.window == window)
                .map(|i| i.ev.clone())
                .collect();
            if done(&got) {
                p.clear();
                return got;
            }
            assert!(Instant::now() < deadline, "timed out with {got:?}");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn is_leave(e: &ProgramEv) -> bool {
    matches!(e, ProgramEv::Leave { .. })
}

fn pointer(stage: &mut StageHandle, pos: [f64; 2], kind: PointerCtl) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind,
    });
}

#[test]
fn right_drag_moves_an_unfocused_program_but_a_focused_program_gets_the_click() {
    use lince_wire::button::{LEFT, RIGHT};

    let (mut stage, window) = start(0);
    let click = |s: &mut StageHandle, pos, button| {
        pointer(s, pos, PointerCtl::Press { button });
        pointer(s, pos, PointerCtl::Release { button });
    };
    let button_at = |events: &[ProgramEv], which, down| {
        events.iter().find_map(|e| match e {
            ProgramEv::Button {
                button,
                pressed,
                local,
                ..
            } if *button == which && *pressed == down => Some(*local),
            _ => None,
        })
    };
    let title = [400.0, 144.0];
    click(&mut stage, title, LEFT);
    click(&mut stage, title, RIGHT);
    let got = take_events_when(&stage, window, |e| button_at(e, RIGHT, false).is_some());
    let before = button_at(&got, RIGHT, true).expect("the program got its right click");
    stage.send(StageCtl::EditMode { on: true });
    take_events_when(&stage, window, |events| {
        events
            .iter()
            .any(|e| matches!(e, ProgramEv::Focus { gained: false, .. }))
    });
    let end = [465.0, 144.0];
    pointer(&mut stage, title, PointerCtl::Press { button: RIGHT });
    pointer(&mut stage, end, PointerCtl::Motion);
    pointer(&mut stage, end, PointerCtl::Release { button: RIGHT });
    assert!(stage.settle(Duration::from_millis(30), PATIENCE));
    click(&mut stage, end, LEFT);
    click(&mut stage, end, RIGHT);
    barrier(&mut stage);
    {
        let events = stage.status.program_input.lock().unwrap();
        assert!(!events.iter().any(|e| matches!(
            e.ev,
            ProgramEv::Button { .. } | ProgramEv::Focus { gained: true, .. }
        )));
    }
    stage.send(StageCtl::EditMode { on: false });
    click(&mut stage, end, LEFT);
    let got = take_events_when(&stage, window, |e| button_at(e, LEFT, false).is_some());
    assert!(button_at(&got, RIGHT, true).is_none());
    assert!(button_at(&got, RIGHT, false).is_none());
    let after = button_at(&got, LEFT, true).expect("left click refocuses the program");
    assert!(
        (after[0] - before[0]).abs() < 0.5,
        "the window moved with the pointer: {got:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_window_the_pointer_leaves_hears_it_before_anything_else_happens() {
    let (mut stage, window) = start(1_000);
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    pointer(&mut stage, [100.0, 50.0], PointerCtl::Motion);
    let got = take_events_when(&stage, window, |e| e.iter().any(is_leave));
    assert!(
        matches!(
            got.as_slice(),
            [ProgramEv::Motion { .. }, ProgramEv::Leave { .. }]
        ),
        "a motion, then the leave: {got:?}"
    );
    pointer(&mut stage, [301.0, 241.0], PointerCtl::Motion);
    pointer(&mut stage, [301.0, 241.0], PointerCtl::Leave);
    let got = take_events_when(&stage, window, |e| e.iter().any(is_leave));
    assert!(
        matches!(
            got.as_slice(),
            [ProgramEv::Motion { .. }, ProgramEv::Leave { .. }]
        ),
        "{got:?}"
    );
    pointer(&mut stage, [301.0, 241.0], PointerCtl::Leave);
    pointer(&mut stage, [90.0, 40.0], PointerCtl::Motion);
    barrier(&mut stage);
    pointer(&mut stage, [302.0, 242.0], PointerCtl::Motion);
    let got = take_events_when(&stage, window, |e| !e.is_empty());
    assert!(
        matches!(got.as_slice(), [ProgramEv::Motion { .. }]),
        "only the motion back in: {got:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_press_held_off_the_window_leaves_it_after_its_release() {
    let (mut stage, window) = start(0);
    let left = lince_wire::button::LEFT;
    pointer(
        &mut stage,
        [300.0, 240.0],
        PointerCtl::Press { button: left },
    );
    pointer(&mut stage, [100.0, 50.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [100.0, 50.0],
        PointerCtl::Release { button: left },
    );
    let got = take_events_when(&stage, window, |e| e.iter().any(is_leave));
    let kinds: Vec<&str> = got
        .iter()
        .map(|e| match e {
            ProgramEv::Button { pressed: true, .. } => "press",
            ProgramEv::Button { pressed: false, .. } => "release",
            ProgramEv::Motion { .. } => "motion",
            ProgramEv::Leave { .. } => "leave",
            ProgramEv::Focus { .. } => "focus",
            _ => "other",
        })
        .filter(|k| *k != "focus")
        .collect();
    assert_eq!(kinds, ["press", "motion", "release", "leave"], "{got:?}");
    stage.stop().expect("clean stop");
}

#[test]
fn a_drag_to_a_scaled_monitor_keeps_the_source_windows_coordinates() {
    let mut cfg = NullStageConfig::default();
    let mut second = cfg.outputs[0].clone();
    second.name = "HDMI".into();
    second.scale = 1.25;
    cfg.outputs.push(second);
    let (ends, _content, _dynamics) = lince_wire::channels().expect("channels");
    let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        canvas(s, 0);
        let ws = s.add_workspace();
        s.add_view(1, ws);
    })
    .expect("stage");
    let (mut stage, window) = map_window(stage);
    let button = lince_wire::button::LEFT;
    pointer(&mut stage, [400.0, 240.0], PointerCtl::Press { button });
    for kind in [PointerCtl::Motion, PointerCtl::Release { button }] {
        stage.send(StageCtl::Pointer {
            output: 1,
            pos: [125.0, 300.0],
            kind,
        });
    }
    let got = take_events_when(&stage, window, |e| e.iter().any(is_leave));
    let expected = (2_000.0 + 500.0 / ZOOM) as f32;
    let points: Vec<_> = got
        .iter()
        .filter_map(|e| match e {
            ProgramEv::Motion { local, .. }
            | ProgramEv::Button {
                pressed: false,
                local,
                ..
            } => Some(*local),
            _ => None,
        })
        .collect();
    assert_eq!(points.len(), 2, "{got:?}");
    for [x, y] in points {
        assert!(
            (x - expected).abs() < 0.5 && (y - 1500.0).abs() < 0.5,
            "{got:?}"
        );
    }
    stage.stop().expect("clean stop");
}

#[test]
fn absolute_motion_obeys_the_lock_and_the_confinement_of_the_window_with_the_pointer() {
    let (mut stage, window) = start(0);
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| !e.is_empty());
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(lince_stage::stage::PointerConstraint::Lock),
    });
    pointer(&mut stage, [500.0, 300.0], PointerCtl::Motion);
    pointer(&mut stage, [100.0, 50.0], PointerCtl::Motion);
    barrier(&mut stage);
    stage.send(StageCtl::Constraint {
        window,
        constraint: None,
    });
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(lince_stage::stage::PointerConstraint::Confine {
            region: vec![[500.0, 500.0, 1_000.0, 1_000.0]],
        }),
    });
    pointer(&mut stage, [10.0, 10.0], PointerCtl::Motion);
    let got = take_events_when(&stage, window, |e| !e.is_empty());
    let [ProgramEv::Motion { local, .. }] = got.as_slice() else {
        panic!("one motion, none while locked: {got:?}")
    };
    assert!(
        (local[0] - 500.0).abs() < 1.0 && (local[1] - 500.0).abs() < 1.0,
        "at the region's corner: {local:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn an_unmapped_window_lets_go_of_the_pointer_and_of_its_lock() {
    let (mut stage, window) = start(0);
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| !e.is_empty());
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(5_000.0, 0.0),
        size: [4_000.0, 3_000.0],
        tree: vec![TreeSurface {
            surface: 2,
            offset: [0.0, 0.0],
            size: [4_000.0, 3_000.0],
        }],
        reply: tx,
    }));
    let other = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(lince_stage::stage::PointerConstraint::Lock),
    });
    stage.send(StageCtl::Surface(SurfaceCtl::UnmapWindow { window }));
    pointer(
        &mut stage,
        [300.0, 240.0],
        PointerCtl::Relative {
            delta: [3.0, 1.0],
            unaccel: [3.0, 1.0],
        },
    );
    pointer(&mut stage, [700.0, 240.0], PointerCtl::Motion);
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = stage.status.program_input.lock().expect("input");
        if p.iter()
            .any(|i| i.window == other && matches!(i.ev, ProgramEv::Motion { .. }))
        {
            assert!(
                !p.iter().any(|i| i.window == window),
                "nothing for the unmapped window: {p:?}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the other window's motion arrives"
        );
        drop(p);
        std::thread::sleep(Duration::from_millis(1));
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_programs_cursor_shows_while_its_window_has_the_pointer() {
    use lince_stage::host::{CursorImage, CursorUpdate};
    use lince_stage::stage::ProgramCursor;
    use lince_wire::CursorShape;
    use std::sync::Arc;
    let image = |w: u32| CursorImage {
        width: w,
        height: w,
        hotspot: [1, 1],
        argb: Arc::from(vec![0xFF00_0000u32; (w * w) as usize]),
    };
    let (arrow, beam) = (image(24), image(16));
    let (a, b) = (arrow.clone(), beam.clone());
    let (mut stage, window) = start_with(0, move |s| {
        s.set_cursor_image(CursorShape::Default, Some(a));
        s.set_cursor_image(CursorShape::Text, Some(b));
    });
    let until = |stage: &mut StageHandle, want: &dyn Fn(&CursorUpdate) -> bool| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (tx, rx) = mpsc::channel();
            stage.send(StageCtl::Cursor {
                output: 0,
                reply: tx,
            });
            let c = rx.recv_timeout(PATIENCE).expect("cursor");
            if want(&c) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the cursor never became what was wanted: last {c:?}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    until(&mut stage, &|c| {
        matches!(c, CursorUpdate::Image { width: 24, .. })
    });
    stage.send(StageCtl::ProgramCursor {
        window,
        cursor: ProgramCursor::Hidden,
    });
    until(&mut stage, &|c| *c == CursorUpdate::Hide);
    stage.send(StageCtl::ProgramCursor {
        window,
        cursor: ProgramCursor::Shape(CursorShape::Text),
    });
    until(&mut stage, &|c| {
        matches!(
            c,
            CursorUpdate::Image {
                width: 16,
                x: 300.0,
                y: 240.0,
                ..
            }
        )
    });
    pointer(&mut stage, [100.0, 50.0], PointerCtl::Motion);
    until(&mut stage, &|c| {
        matches!(
            c,
            CursorUpdate::Image {
                width: 24,
                x: 100.0,
                y: 50.0,
                ..
            }
        )
    });
    pointer(&mut stage, [310.0, 250.0], PointerCtl::Motion);
    until(&mut stage, &|c| {
        matches!(
            c,
            CursorUpdate::Image {
                width: 16,
                x: 310.0,
                y: 250.0,
                ..
            }
        )
    });
    stage.send(StageCtl::ProgramCursor {
        window,
        cursor: ProgramCursor::Surface(7),
    });
    until(&mut stage, &|c| {
        matches!(c, CursorUpdate::Image { width: 24, .. })
    });
    stage.stop().expect("clean stop");
}

#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_the_cost_of_a_pointer_event_for_a_program() {
    const N: usize = 20_000;
    println!("Stage CPU per motion event over a program window (null host, 240 Hz):");
    for cards in [0, 1_000] {
        let mut runs = Vec::new();
        for _ in 0..3 {
            let (mut stage, window) = start(cards);
            motions(&mut stage, 1_000);
            take_motions(&stage, window, 1_000);
            let (c0, t0) = (stage_cpu_ns(&stage), Instant::now());
            motions(&mut stage, N);
            let got = take_motions(&stage, window, N).len();
            let (c1, wall) = (stage_cpu_ns(&stage), t0.elapsed());
            assert_eq!(got, N);
            runs.push((c1 - c0) as f64 / N as f64 / 1e3);
            let _ = wall;
            stage.stop().expect("clean stop");
        }
        runs.sort_by(f64::total_cmp);
        println!(
            "{cards:>5} cards: median {:.2} µs [{:.2}–{:.2}]",
            runs[1], runs[0], runs[2]
        );
    }
}

#[test]
fn a_confined_window_keeps_the_pointer_where_native_content_covers_it() {
    use lince_wire::screen::ScreenPin;
    let (mut stage, window) = start_with(0, |s| {
        let card = s
            .add_item(
                0,
                Pose::flat(0.0, 0.0),
                [50.0, 30.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("card");
        s.set_item_pin(card, Some(ScreenPin::at([380.0, 200.0])));
    });
    let left = lince_wire::button::LEFT;
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| !e.is_empty());
    pointer(&mut stage, [420.0, 230.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| e.iter().any(is_leave));
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| !e.is_empty());
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(PointerConstraint::Confine { region: Vec::new() }),
    });
    pointer(&mut stage, [420.0, 230.0], PointerCtl::Motion);
    pointer(
        &mut stage,
        [420.0, 230.0],
        PointerCtl::Press { button: left },
    );
    pointer(
        &mut stage,
        [420.0, 230.0],
        PointerCtl::Release { button: left },
    );
    pointer(
        &mut stage,
        [420.0, 230.0],
        PointerCtl::Wheel { steps: [0.0, 1.0] },
    );
    pointer(&mut stage, [10.0, 10.0], PointerCtl::Motion);
    let got = take_events_when(&stage, window, |e| {
        e.iter()
            .filter(|e| matches!(e, ProgramEv::Motion { .. }))
            .count()
            >= 2
            && e.iter().any(|e| matches!(e, ProgramEv::Axis { .. }))
    });
    assert!(
        !got.iter().any(is_leave),
        "no leave while confined: {got:?}"
    );
    let motions: Vec<[f32; 2]> = got
        .iter()
        .filter_map(|e| {
            if let ProgramEv::Motion { local, .. } = e {
                Some(*local)
            } else {
                None
            }
        })
        .collect();
    let over = [
        (2_000.0 + 20.0 / ZOOM) as f32,
        (1_500.0 - 10.0 / ZOOM) as f32,
    ];
    assert!(
        (motions[0][0] - over[0]).abs() < 0.5 && (motions[0][1] - over[1]).abs() < 0.5,
        "the motion over the card is the window's: {motions:?}"
    );
    assert!(
        motions[1][0].abs() < 0.5 && motions[1][1].abs() < 0.5,
        "clamped to the window's corner: {motions:?}"
    );
    let presses = got
        .iter()
        .filter(|e| matches!(e, ProgramEv::Button { pressed: true, .. }))
        .count();
    assert_eq!(
        presses, 1,
        "the press over the card is the window's: {got:?}"
    );
    stage.send(StageCtl::Constraint {
        window,
        constraint: None,
    });
    pointer(&mut stage, [420.0, 230.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| e.iter().any(is_leave));
    stage.stop().expect("clean stop");
}

#[test]
fn a_locked_window_keeps_the_pointer_where_native_content_covers_it() {
    use lince_wire::screen::ScreenPin;
    let (mut stage, window) = start_with(0, |s| {
        let card = s
            .add_item(
                0,
                Pose::flat(0.0, 0.0),
                [50.0, 30.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("card");
        s.set_item_pin(card, Some(ScreenPin::at([380.0, 200.0])));
    });
    let left = lince_wire::button::LEFT;
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| !e.is_empty());
    pointer(&mut stage, [420.0, 230.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| e.iter().any(is_leave));
    stage.send(StageCtl::Constraint {
        window,
        constraint: Some(PointerConstraint::Lock),
    });
    pointer(
        &mut stage,
        [420.0, 230.0],
        PointerCtl::Press { button: left },
    );
    pointer(
        &mut stage,
        [420.0, 230.0],
        PointerCtl::Release { button: left },
    );
    pointer(
        &mut stage,
        [420.0, 230.0],
        PointerCtl::Wheel { steps: [0.0, 1.0] },
    );
    let got = take_events_when(&stage, window, |e| {
        e.iter().any(|e| matches!(e, ProgramEv::Axis { .. }))
    });
    assert!(!got.iter().any(is_leave), "no leave while locked: {got:?}");
    assert_eq!(
        got.iter()
            .filter(|e| matches!(e, ProgramEv::Button { pressed: true, .. }))
            .count(),
        1,
        "the press over the card is the window's: {got:?}"
    );
    assert!(
        got.iter()
            .any(|e| matches!(e, ProgramEv::Button { pressed: false, .. })),
        "and its release: {got:?}"
    );
    stage.send(StageCtl::Constraint {
        window,
        constraint: None,
    });
    pointer(&mut stage, [421.0, 230.0], PointerCtl::Motion);
    take_events_when(&stage, window, |e| e.iter().any(is_leave));
    stage.stop().expect("clean stop");
}

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

struct CallExt {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
    input: Arc<Mutex<Vec<ProgramInput>>>,
}

impl StageExtension<NullHost> for CallExt {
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

    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, _events: &[SurfaceEvent]) {}

    fn program_input(&mut self, _stage: &mut Stage<NullHost>, input: &[ProgramInput]) {
        self.input.lock().expect("input").extend_from_slice(input);
    }
}

#[test]
fn a_constraint_activated_in_the_turn_of_a_motion_keeps_that_motion_from_the_program() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let fd = rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd");
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let input: Arc<Mutex<Vec<ProgramInput>>> = Arc::default();
    let ext = CallExt {
        fd,
        calls: calls.clone(),
        input: input.clone(),
    };
    let (stage, _grants, ()) = spawn_null_with(NullStageConfig::default(), ends, move |s| {
        canvas(s, 0);
        ((), ext)
    })
    .expect("stage");
    let (mut stage, window) = map_window(stage);
    let turn = |input: &Arc<Mutex<Vec<ProgramInput>>>| -> Vec<ProgramEv> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            {
                let mut p = input.lock().expect("input");
                if p.iter()
                    .any(|i| matches!(i.ev, ProgramEv::RelativeMotion { .. }))
                {
                    return p
                        .drain(..)
                        .filter(|i| i.window == window)
                        .map(|i| i.ev)
                        .collect();
                }
            }
            assert!(Instant::now() < deadline, "the turn's input arrives");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let run = |f: Call| {
        calls.lock().expect("calls").push_back(f);
        rustix::io::write(&kick, &1u64.to_ne_bytes()).expect("kick");
    };
    pointer(&mut stage, [300.0, 240.0], PointerCtl::Motion);
    let deadline = Instant::now() + PATIENCE;
    while !input
        .lock()
        .expect("input")
        .iter()
        .any(|i| matches!(i.ev, ProgramEv::Motion { .. }))
    {
        assert!(Instant::now() < deadline, "the window has the pointer");
        std::thread::sleep(Duration::from_millis(1));
    }
    input.lock().expect("input").clear();
    run(Box::new(move |s| {
        s.pointer(
            0,
            [320.0, 250.0],
            PointerCtl::Motion,
            lince_stage::time::now_ns(),
        );
        s.set_pointer_constraint(window, Some(PointerConstraint::Lock));
        s.pointer(
            0,
            [320.0, 250.0],
            PointerCtl::Relative {
                delta: [3.0, 1.0],
                unaccel: [3.0, 1.0],
            },
            lince_stage::time::now_ns(),
        );
    }));
    let got = turn(&input);
    assert!(
        !got.iter().any(|e| matches!(e, ProgramEv::Motion { .. })),
        "no absolute motion after the lock: {got:?}"
    );
    run(Box::new(move |s| {
        s.set_pointer_constraint(window, None);
        s.pointer(
            0,
            [300.0, 240.0],
            PointerCtl::Motion,
            lince_stage::time::now_ns(),
        );
        s.set_pointer_constraint(
            window,
            Some(PointerConstraint::Confine {
                region: vec![[500.0, 500.0, 1_000.0, 1_000.0]],
            }),
        );
        s.pointer(
            0,
            [300.0, 240.0],
            PointerCtl::Relative {
                delta: [0.0, 0.0],
                unaccel: [0.0, 0.0],
            },
            lince_stage::time::now_ns(),
        );
    }));
    let got = turn(&input);
    let motions: Vec<[f32; 2]> = got
        .iter()
        .filter_map(|e| {
            if let ProgramEv::Motion { local, .. } = e {
                Some(*local)
            } else {
                None
            }
        })
        .collect();
    assert!(
        !motions.is_empty()
            && motions
                .iter()
                .all(|l| (500.0..1_500.0).contains(&l[0]) && (500.0..1_500.0).contains(&l[1])),
        "inside the region: {motions:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_popup_past_its_windows_edge_takes_the_pointer_there() {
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
        size: [400.0, 300.0],
        tree: vec![
            TreeSurface {
                surface: 1,
                offset: [0.0, 0.0],
                size: [400.0, 300.0],
            },
            TreeSurface {
                surface: 2,
                offset: [300.0, 250.0],
                size: [200.0, 120.0],
            },
        ],
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    let device = |local: [f64; 2]| [local[0] + 200.0, local[1] + 90.0];

    pointer(&mut stage, device([450.0, 100.0]), PointerCtl::Motion);
    barrier(&mut stage);
    pointer(&mut stage, device([450.0, 330.0]), PointerCtl::Motion);
    pointer(
        &mut stage,
        device([450.0, 330.0]),
        PointerCtl::Press {
            button: lince_wire::button::LEFT,
        },
    );
    pointer(
        &mut stage,
        device([450.0, 330.0]),
        PointerCtl::Release {
            button: lince_wire::button::LEFT,
        },
    );
    let got = take_events_when(&stage, window, |e| {
        e.iter()
            .any(|e| matches!(e, ProgramEv::Button { pressed: false, .. }))
    });
    let on_popup = |l: &[f32; 2]| (l[0] - 450.0).abs() < 0.5 && (l[1] - 330.0).abs() < 0.5;
    assert!(
        got.iter().all(|e| match e {
            ProgramEv::Motion { local, .. } => on_popup(local),
            ProgramEv::Button { local, .. } => on_popup(local),
            _ => true,
        }),
        "only the points on the popup are the program's: {got:?}"
    );
    assert!(
        got.iter().any(
            |e| matches!(e, ProgramEv::Button { pressed: true, local, .. } if on_popup(local))
        ),
        "the press on the popup past the window's edge reaches the program: {got:?}"
    );

    let left = lince_wire::button::LEFT;
    pointer(&mut stage, device([450.0, 100.0]), PointerCtl::Motion);
    pointer(
        &mut stage,
        device([450.0, 100.0]),
        PointerCtl::Press { button: left },
    );
    pointer(
        &mut stage,
        device([450.0, 100.0]),
        PointerCtl::Release { button: left },
    );
    let got = take_events_when(&stage, window, |e| {
        e.iter()
            .any(|e| matches!(e, ProgramEv::PressOutside { .. }))
    });
    assert!(
        !got.iter().any(|e| matches!(e, ProgramEv::Button { .. })),
        "the press on the canvas is not the program's: {got:?}"
    );
    stage.stop().expect("clean stop");
}
