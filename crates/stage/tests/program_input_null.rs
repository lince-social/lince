//! Pointer input for program windows on a Stage with no GPU (the owner: programs keep native
//! performance, with mice of 1,000–8,000 Hz). Every motion over a window reaches its program as it
//! comes, whatever the canvas holds, and the work per event does not grow with the canvas. The
//! measurement of the cost per event is ignored: run it under the measuring lock.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{PointerCtl, ProgramEv};
use lince_stage::surfaces::TreeSurface;
use lince_wire::WindowId;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// Zoom of the canvas: every card of the grid is in view.
const ZOOM: f64 = 0.065;

/// `cards` cards of 280 × 112 on H1's grid (40 columns, pitch 292 × 262) around the origin, at a
/// zoom that shows them all on the 800 × 480 output, and a program window of 4,000 × 3,000 units
/// (260 × 195 px) mapped on top of them at the centre.
fn start(cards: usize) -> (StageHandle, WindowId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], ZOOM);
        let (cols, pitch) = (40usize, [292.0, 262.0]);
        let rows = cards.div_ceil(cols).max(1);
        for k in 0..cards {
            let (c, r) = ((k % cols) as f64, (k / cols) as f64);
            let pos = [(c - cols as f64 * 0.5) * pitch[0], (r - rows as f64 * 0.5) * pitch[1]];
            s.add_item(ws, Pose::flat(pos[0], pos[1]), [140.0, 56.0, 0.0], 0xFF20_2020, Authority::Authored).expect("card");
        }
    })
    .expect("stage");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow { workspace: 0, pose: Pose::flat(0.0, 0.0), size: [4_000.0, 3_000.0], tree: vec![TreeSurface { surface: 1, offset: [0.0, 0.0], size: [4_000.0, 3_000.0] }], reply: tx }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    (stage, window)
}

/// Waits until the Stage has handled everything sent before (its control ring is handled in
/// order).
fn barrier(stage: &mut StageHandle) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
}

/// `n` motions on a small circle around the output's centre (inside the window), in bursts the
/// control ring holds.
fn motions(stage: &mut StageHandle, n: usize) {
    for k in 0..n {
        let a = k as f64 * 0.37;
        stage.send(StageCtl::Pointer { output: 0, pos: [400.0 + 40.0 * a.cos(), 240.0 + 30.0 * a.sin()], kind: PointerCtl::Motion });
        if k % 256 == 255 {
            barrier(stage);
        }
    }
    barrier(stage);
}

/// The motion events `window` got, once `done` holds for them (the Stage hands program input
/// over at the end of its turn, after the probe of a barrier is answered); then forgotten.
fn take_motions_when(stage: &StageHandle, window: WindowId, done: impl Fn(&[[f32; 2]]) -> bool) -> Vec<[f32; 2]> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        {
            let mut p = stage.status.program_input.lock().expect("input");
            let got: Vec<[f32; 2]> = p.iter().filter(|i| i.window == window).filter_map(|i| if let ProgramEv::Motion { local, .. } = i.ev { Some(local) } else { None }).collect();
            if done(&got) {
                p.clear();
                return got;
            }
            assert!(Instant::now() < deadline, "timed out with {} motions", got.len());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The first `n` motion events `window` gets (waiting for them), then forgotten.
fn take_motions(stage: &StageHandle, window: WindowId, n: usize) -> Vec<[f32; 2]> {
    take_motions_when(stage, window, |m| m.len() >= n)
}

/// CPU time the Stage thread has used, ns (`/proc/self/task/<tid>/schedstat`).
fn stage_cpu_ns(stage: &StageHandle) -> u64 {
    let tid = stage.stats.tid.load(std::sync::atomic::Ordering::Relaxed);
    std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat")).ok().and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok())).unwrap_or(0)
}

#[test]
fn every_motion_over_a_window_reaches_its_program_whatever_the_canvas_holds() {
    for cards in [0, 1_000] {
        let (mut stage, window) = start(cards);
        motions(&mut stage, 600);
        let got = take_motions(&stage, window, 600);
        assert_eq!(got.len(), 600, "{cards} cards: every motion, none coalesced");
        // The last point: the window's centre is the output's (0, 0 world), its local origin its
        // top-left corner; device px are world units times the zoom.
        let a = 599.0 * 0.37f64;
        let want = [(2_000.0 + 40.0 * a.cos() / ZOOM) as f32, (1_500.0 + 30.0 * a.sin() / ZOOM) as f32];
        let last = got[got.len() - 1];
        assert!((last[0] - want[0]).abs() < 0.5 && (last[1] - want[1]).abs() < 0.5, "{cards} cards: {last:?} for {want:?}");
        stage.stop().expect("clean stop");
    }
}

#[test]
fn a_motion_off_the_window_is_not_the_programs_and_coming_back_is() {
    let (mut stage, window) = start(1_000);
    motions(&mut stage, 10);
    assert_eq!(take_motions(&stage, window, 10).len(), 10);
    // The window is device 270–530 × 142.5–337.5: in, out over the cards, in again.
    stage.send(StageCtl::Pointer { output: 0, pos: [300.0, 240.0], kind: PointerCtl::Motion });
    stage.send(StageCtl::Pointer { output: 0, pos: [100.0, 50.0], kind: PointerCtl::Motion });
    barrier(&mut stage);
    stage.send(StageCtl::Pointer { output: 0, pos: [301.0, 241.0], kind: PointerCtl::Motion });
    // Program input arrives in order: once the motion back in is there, any before it is too.
    let back = (2_000.0 + (301.0 - 400.0) / ZOOM) as f32;
    let got = take_motions_when(&stage, window, |m| m.iter().any(|l| (l[0] - back).abs() < 0.5));
    assert_eq!(got.len(), 2, "the motion off the window is not the program's: {got:?}");
    stage.stop().expect("clean stop");
}

#[test]
fn a_window_that_locks_the_pointer_gets_relative_motion_and_the_cursor_stays() {
    let (mut stage, window) = start(1_000);
    // The pointer over the window: it has the pointer. Its program locks it.
    motions(&mut stage, 1);
    take_motions(&stage, window, 1);
    stage.send(StageCtl::Constraint { window, constraint: Some(lince_stage::stage::PointerConstraint::Lock) });
    for k in 0..100 {
        let d = [1.0 + k as f64 * 0.01, -0.5];
        stage.send(StageCtl::Pointer { output: 0, pos: [500.0, 300.0], kind: PointerCtl::Relative { delta: d, unaccel: [d[0] * 0.8, d[1] * 0.8] } });
    }
    // In order: once the hundredth relative motion is there, everything before it is too.
    let deadline = Instant::now() + PATIENCE;
    let relative = |p: &[lince_stage::stage::ProgramInput]| p.iter().filter(|i| i.window == window && matches!(i.ev, ProgramEv::RelativeMotion { .. })).count();
    while relative(&stage.status.program_input.lock().expect("input")) < 100 {
        assert!(Instant::now() < deadline, "the relative motions arrive");
        std::thread::sleep(Duration::from_millis(1));
    }
    let p = stage.status.program_input.lock().expect("input");
    let rel: Vec<([f64; 2], [f64; 2])> = p.iter().filter(|i| i.window == window).filter_map(|i| if let ProgramEv::RelativeMotion { delta, unaccel, .. } = i.ev { Some((delta, unaccel)) } else { None }).collect();
    assert_eq!(rel.len(), 100, "every relative motion reaches the locked window");
    assert_eq!(rel[99], ([1.99, -0.5], [1.99 * 0.8, -0.4]));
    assert!(!p.iter().any(|i| matches!(i.ev, ProgramEv::Motion { .. })), "the cursor stays where it is: no motion");
    drop(p);
    stage.stop().expect("clean stop");
}

#[test]
#[ignore = "a measurement: run it under the measuring lock"]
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
        println!("{cards:>5} cards: median {:.2} µs [{:.2}–{:.2}]", runs[1], runs[0], runs[2]);
    }
}
