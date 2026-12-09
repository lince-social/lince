//! The one-surface fast path on the GPU (render's DR-58): a program window's frames are submitted
//! through command buffers recorded for an equal frame before, with only the frame's view block and
//! commands rewritten. After every frame the output must show exactly the program's newest pixels
//! in the window's box and nothing changed around it, whichever of its buffers the frame sampled;
//! and the frames must have taken the fast path (recorded once per buffer, replayed after).
//!
//! Also: an opaque window in a format with alpha shows its colour whatever its alpha holds, as a
//! display plane shows it with blend mode None (render's DR-84), and blends by it otherwise.
//!
//! Needs a Vulkan device with dmabuf export and import; without one the test reports that and
//! passes vacuously. Runs on lavapipe with GPU-assisted validation, then on the GPU with the hang
//! watcher (`crates/stage/HANDOFF.md`).

use lince_stage::gpu::producer::{BLOCK, SyntheticProducer};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::{Rig, RigConfig};
use lince_stage::proof::{bring_up, settle};
use lince_stage::scene::types::surface_flags;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::SurfaceProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{Attach, Commit, TreeSurface};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const W: u32 = 640;
const H: u32 = 360;
/// The window's size in px at zoom 1, centred on the output.
const WIN_W: u32 = 200;
const WIN_H: u32 = 120;
const BUFFERS: usize = 3;
const FRAMES: usize = 12;

fn snapshot(rig: &mut Rig) -> Vec<u8> {
    let before = rig.status.snapshot_count.load(Ordering::Relaxed);
    rig.send(StageCtl::Snapshot { output: 0 });
    assert!(
        rig.wait_until(Duration::from_secs(10), |s| s
            .snapshot_count
            .load(Ordering::Relaxed)
            > before),
        "no snapshot"
    );
    rig.status
        .snapshots
        .lock()
        .unwrap()
        .pop()
        .expect("the headless host reads its image back")
        .bgra
}

/// BGRA of output pixel (x, y).
fn px(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2], img[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

/// BGRA of an opaque RGB colour.
fn bgra(c: [f32; 4]) -> [u8; 4] {
    let b = |v: f32| (v * 255.0).round() as u8;
    [b(c[2]), b(c[1]), b(c[0]), 255]
}

fn probe(rig: &mut Rig, surface: u64) -> Option<SurfaceProbe> {
    let (tx, rx) = mpsc::channel();
    rig.send(StageCtl::Surface(SurfaceCtl::Probe { surface, reply: tx }));
    rx.recv_timeout(Duration::from_secs(2)).expect("reply")
}

fn wait_for(rig: &mut Rig, what: &str, pred: impl Fn(&mut Rig) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if pred(rig) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out waiting for {what}");
}

fn start() -> Option<Rig> {
    let mut cfg = RigConfig {
        second_output: false,
        headless_outputs: Some(vec![HeadlessOutput {
            name: "F".into(),
            width: W,
            height: H,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        }]),
        ..Default::default()
    };
    cfg.scene.items = 12;
    cfg.scene.cols = 4;
    cfg.scene.edges = 0;
    cfg.scene.idle_items = 0;
    cfg.scene.zoom = 1.0;
    match Rig::start(cfg) {
        Ok(rig) => Some(rig),
        Err(e)
            if e.contains("Vulkan") || e.contains("no suitable") || e.contains("non-uniform") =>
        {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn a_program_windows_frames_through_recorded_command_buffers_show_its_pixels_exactly() {
    let Some(mut rig) = start() else {
        return;
    };
    let mut producer = match SyntheticProducer::new(WIN_W, WIN_H, BUFFERS) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("skipped: no dmabuf export ({e})");
            rig.finish().expect("clean shutdown");
            return;
        }
    };
    bring_up(&rig).expect("bring-up");
    for b in 0..BUFFERS {
        let (tx, rx) = mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer: b as u64 + 1,
            desc: producer.desc(b).expect("desc"),
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(2))
            .expect("reply")
            .expect("import");
    }
    let (tx, rx) = mpsc::channel();
    let c = rig.info.centre;
    rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(c[0], c[1]),
        size: [WIN_W as f32, WIN_H as f32],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [WIN_W as f32, WIN_H as f32],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    rig.send(StageCtl::Surface(SurfaceCtl::OpaqueRegion {
        surface: 1,
        rects: vec![[0, 0, WIN_W as i32, WIN_H as i32]],
    }));
    let (x0, y0) = (W / 2 - WIN_W / 2, H / 2 - WIN_H / 2);
    let around = [
        (x0 - 2, y0 + WIN_H / 2),
        (x0 + WIN_W + 1, y0 + WIN_H / 2),
        (x0 + WIN_W / 2, y0 - 2),
        (x0 + WIN_W / 2, y0 + WIN_H + 1),
    ];
    let mut first: Option<Vec<[u8; 4]>> = None;
    for f in 0..FRAMES {
        let buffer = f % BUFFERS;
        let k = f as f32 / FRAMES as f32;
        let (base, block) = (
            [0.9 - 0.6 * k, 0.2 + 0.5 * k, 0.3, 1.0],
            [0.1, 0.1 + 0.8 * k, 0.9 - 0.4 * k, 1.0],
        );
        let at = [
            (10 + 13 * f as u32) % (WIN_W - BLOCK),
            (8 + 7 * f as u32) % (WIN_H - BLOCK),
        ];
        let ready = producer.render(buffer, base, block, at, 0).expect("render");
        rig.send(StageCtl::Surface(SurfaceCtl::Commit {
            surface: 1,
            commit: Commit {
                serial: f as u64 + 1,
                attach: Attach::Buffer(buffer as u64 + 1),
                damage: vec![[0, 0, WIN_W as i32, WIN_H as i32]],
                ready: Some(ready),
                wants_frame: true,
                ..Default::default()
            },
        }));
        wait_for(&mut rig, "the frame's buffer shown", |r| {
            probe(r, 1).is_some_and(|p| p.current == Some(buffer as u64 + 1) && p.pending.is_none())
        });
        settle(&rig, 1).expect("settles");
        let img = snapshot(&mut rig);
        for y in (y0..y0 + WIN_H).step_by(7) {
            for x in (x0..x0 + WIN_W).step_by(9) {
                let (bx, by) = (x - x0, y - y0);
                let in_block =
                    bx >= at[0] && bx < at[0] + BLOCK && by >= at[1] && by < at[1] + BLOCK;
                let want = bgra(if in_block { block } else { base });
                assert!(
                    near(px(&img, x, y), want),
                    "frame {f}, buffer {buffer}: ({x}, {y}) is {:?}, not {want:?}",
                    px(&img, x, y)
                );
            }
        }
        let now: Vec<[u8; 4]> = around.iter().map(|&(x, y)| px(&img, x, y)).collect();
        match &first {
            None => first = Some(now),
            Some(was) => assert_eq!(&now, was, "frame {f}: what lies around the window changed"),
        }
    }
    let report = rig.finish().expect("clean shutdown");
    let c = report.stage.counters;
    eprintln!(
        "fast path: {} frames replayed, {} recorded for it",
        c.fast_replays, c.fast_records
    );
    if std::env::var("LINCE_STAGE_FAST_PATH").is_ok_and(|v| v == "off" || v == "0") {
        assert_eq!(c.fast_replays + c.fast_records, 0, "the fast path is off");
    } else {
        assert!(
            c.fast_records >= 1 && c.fast_records <= BUFFERS as u64 + 2,
            "one recording per buffer (and target): {} recorded",
            c.fast_records
        );
        assert!(
            c.fast_replays >= (FRAMES - BUFFERS - 3) as u64,
            "the later frames replay: {} replayed",
            c.fast_replays
        );
    }
    let frames = report.stage.frame_totals.first().copied().unwrap_or(0);
    eprintln!(
        "frame fences: {} on the timeline, {} through sync files, of {frames} frames",
        c.fence_eventfds, c.fence_sync_files
    );
    assert!(
        c.fence_eventfds + c.fence_sync_files > 0
            && c.fence_eventfds + c.fence_sync_files <= frames,
        "each frame watched at most once"
    );
    assert!(
        c.fence_eventfds == 0 || c.fence_sync_files == 0,
        "one way for every frame: {} eventfds, {} sync files",
        c.fence_eventfds,
        c.fence_sync_files
    );
    if std::env::var("LINCE_STAGE_FENCE_WATCH").is_ok_and(|v| v == "sync-file") {
        assert_eq!(
            c.fence_eventfds, 0,
            "with the switch every frame exports a sync file"
        );
    } else if c.fence_eventfds > 0 {
        assert_eq!(c.fence_eventfds, frames, "every frame on the timeline");
    }
}

/// `a + b` per channel, saturating: premultiplied colour `a` with alpha 0 over `b`.
fn add(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    [
        a[0].saturating_add(b[0]),
        a[1].saturating_add(b[1]),
        a[2].saturating_add(b[2]),
        255,
    ]
}

#[test]
fn an_opaque_windows_colour_shows_whatever_its_alpha_holds_and_blends_by_it_otherwise() {
    let Some(mut rig) = start() else {
        return;
    };
    let mut producer = match SyntheticProducer::new(WIN_W, WIN_H, 1) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("skipped: no dmabuf export ({e})");
            rig.finish().expect("clean shutdown");
            return;
        }
    };
    bring_up(&rig).expect("bring-up");
    let (tx, rx) = mpsc::channel();
    rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
        buffer: 1,
        desc: producer.desc(0).expect("desc"),
        reply: Some(tx),
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("import");
    let (x0, y0) = (W / 2 - WIN_W / 2, H / 2 - WIN_H / 2);
    let spots: Vec<(u32, u32)> = (0..4)
        .flat_map(|i| (0..3).map(move |j| (x0 + 20 + 50 * i, y0 + 20 + 35 * j)))
        .collect();
    settle(&rig, 1).expect("settles");
    let img = snapshot(&mut rig);
    let under: Vec<[u8; 4]> = spots.iter().map(|&(x, y)| px(&img, x, y)).collect();
    let colour = [0.6, 0.25, 0.1, 0.0];
    let ready = producer
        .render(0, colour, colour, [0, 0], 0)
        .expect("render");
    let (tx, rx) = mpsc::channel();
    let c = rig.info.centre;
    rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(c[0], c[1]),
        size: [WIN_W as f32, WIN_H as f32],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [WIN_W as f32, WIN_H as f32],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    let commit = |serial: u64, ready| {
        StageCtl::Surface(SurfaceCtl::Commit {
            surface: 1,
            commit: Commit {
                serial,
                attach: Attach::Buffer(1),
                damage: vec![[0, 0, WIN_W as i32, WIN_H as i32]],
                ready,
                wants_frame: true,
                ..Default::default()
            },
        })
    };
    let flags = |rig: &mut Rig| probe(rig, 1).map_or(0, |p| p.flags);
    let check = |rig: &mut Rig, what: &str, want: &dyn Fn(usize) -> [u8; 4]| {
        settle(rig, 1).expect("settles");
        let img = snapshot(rig);
        for (k, &(x, y)) in spots.iter().enumerate() {
            assert!(
                near(px(&img, x, y), want(k)),
                "{what}: ({x}, {y}) is {:?}, not {:?}",
                px(&img, x, y),
                want(k)
            );
        }
    };
    let blended = |k: usize| add(bgra([colour[0], colour[1], colour[2], 1.0]), under[k]);
    let as_stored = |_: usize| bgra([colour[0], colour[1], colour[2], 1.0]);
    rig.send(commit(1, Some(ready)));
    wait_for(&mut rig, "the buffer shown", |r| {
        probe(r, 1).is_some_and(|p| p.current == Some(1) && p.pending.is_none())
    });
    check(&mut rig, "blended", &blended);
    rig.send(StageCtl::Surface(SurfaceCtl::OpaqueRegion {
        surface: 1,
        rects: vec![[0, 0, WIN_W as i32, WIN_H as i32]],
    }));
    rig.send(commit(2, None));
    wait_for(&mut rig, "the region in effect", |r| {
        flags(r) & surface_flags::OPAQUE != 0
    });
    check(&mut rig, "opaque", &as_stored);
    rig.send(StageCtl::Surface(SurfaceCtl::OpaqueRegion {
        surface: 1,
        rects: Vec::new(),
    }));
    rig.send(commit(3, None));
    wait_for(&mut rig, "the region gone", |r| {
        flags(r) & surface_flags::OPAQUE == 0
    });
    check(&mut rig, "blended again", &blended);
    rig.finish().expect("clean shutdown");
}
