//! Program surfaces on the GPU (`04c` C7, `02d` §9.2, `05c` §1–2): a synthetic program renders
//! into its own dmabufs on its own Vulkan device and commits them with a sync file; a
//! shared-memory program's rows are copied by the upload worker. The output image must show
//! exactly their pixels in the window's box, the newest buffer only once its fence signalled.
//!
//! Needs a Vulkan device with dmabuf import; without one the test reports that and passes
//! vacuously.

use lince_stage::gpu::producer::{BLOCK, SyntheticProducer};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::{bring_up, settle};
use lince_stage::proof::{Rig, RigConfig};
use lince_stage::shell::placements::Pose;
use lince_stage::stage::SurfaceProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{Attach, Commit, ShmDesc, SurfaceEvent, TreeSurface, drm_format};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const W: u32 = 640;
const H: u32 = 360;
/// The window's size in px at zoom 1, centred on the output.
const WIN_W: u32 = 200;
const WIN_H: u32 = 120;
/// Damage of a whole buffer (an empty list means no pixels changed).
const FULL: [i32; 4] = [0, 0, WIN_W as i32, WIN_H as i32];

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

fn has_event(rig: &Rig, pred: impl Fn(&SurfaceEvent) -> bool) -> bool {
    rig.status.surface_events.lock().unwrap().iter().any(pred)
}

fn start() -> Option<Rig> {
    let mut cfg = RigConfig {
        second_output: false,
        headless_outputs: Some(vec![HeadlessOutput {
            name: "S".into(),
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

/// Maps a window of one surface at the camera centre; returns the output rectangle it covers.
fn map(rig: &mut Rig, surface: u64, dx: f64) -> (u32, u32) {
    let (tx, rx) = mpsc::channel();
    let c = rig.info.centre;
    rig.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(c[0] + dx, c[1]),
        size: [WIN_W as f32, WIN_H as f32],
        tree: vec![TreeSurface {
            surface,
            offset: [0.0, 0.0],
            size: [WIN_W as f32, WIN_H as f32],
        }],
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("a window");
    (
        ((W / 2 - WIN_W / 2) as i64 + dx as i64) as u32,
        H / 2 - WIN_H / 2,
    )
}

#[test]
fn a_programs_dmabufs_and_shared_memory_are_shown_pixel_for_pixel_and_only_when_ready() {
    let Some(mut rig) = start() else {
        return;
    };
    let mut producer = match SyntheticProducer::new(WIN_W, WIN_H, 2) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("skipped: no dmabuf export ({e})");
            rig.finish().expect("clean shutdown");
            return;
        }
    };
    bring_up(&rig).expect("bring-up");
    let formats = {
        let (tx, rx) = mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::Formats { reply: tx }));
        rx.recv_timeout(Duration::from_secs(2)).expect("formats")
    };
    assert!(
        formats
            .formats
            .get(&drm_format::ARGB8888)
            .is_some_and(|m| m.contains(&producer.modifier)),
        "the producer's modifier {:#x} is one the Stage advertises: {formats:?}",
        producer.modifier
    );
    assert_ne!(formats.main_device, 0, "the device node is known");

    for b in 0..2 {
        let (tx, rx) = mpsc::channel();
        rig.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
            buffer: b + 1,
            desc: producer.desc(b as usize).expect("desc"),
            reply: Some(tx),
        }));
        rx.recv_timeout(Duration::from_secs(2))
            .expect("reply")
            .expect("import");
    }
    let (x0, y0) = map(&mut rig, 1, 0.0);

    let ready = producer
        .render(0, [1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [10, 10], 0)
        .expect("render");
    rig.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 1,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(1),
            ready: Some(ready),
            wants_frame: true,
            wants_feedback: true,
            ..Default::default()
        },
    }));
    wait_for(&mut rig, "buffer 1 shown", |r| {
        probe(r, 1).and_then(|p| p.current) == Some(1)
    });
    settle(&rig, 1).expect("settles");
    let img = snapshot(&mut rig);
    let (red, green) = ([0, 0, 255, 255], [0, 255, 0, 255]);
    assert!(
        near(px(&img, x0 + WIN_W / 2, y0 + WIN_H / 2), red),
        "window centre is red: {:?}",
        px(&img, x0 + WIN_W / 2, y0 + WIN_H / 2)
    );
    assert!(
        near(px(&img, x0 + 10 + BLOCK / 2, y0 + 10 + BLOCK / 2), green),
        "the block is green: {:?}",
        px(&img, x0 + 10 + BLOCK / 2, y0 + 10 + BLOCK / 2)
    );
    assert!(
        near(px(&img, x0, y0), red) && near(px(&img, x0 + WIN_W - 1, y0 + WIN_H - 1), red),
        "corners"
    );
    assert!(
        !near(px(&img, x0 - 1, y0 + WIN_H / 2), red)
            && !near(px(&img, x0 + WIN_W, y0 + WIN_H / 2), red),
        "nothing outside the box"
    );
    assert!(
        has_event(&rig, |e| matches!(
            e,
            SurfaceEvent::FrameDone { surface: 1, .. }
        )),
        "frame callback"
    );
    assert!(
        has_event(&rig, |e| matches!(
            e,
            SurfaceEvent::Presented {
                surface: 1,
                through: 1,
                ..
            }
        )),
        "presentation feedback"
    );

    let ready = producer
        .render(
            1,
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
            [WIN_W - BLOCK, WIN_H - BLOCK],
            40,
        )
        .expect("render");
    rig.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 1,
        commit: Commit {
            serial: 2,
            attach: Attach::Buffer(2),
            damage: vec![FULL],
            ready: Some(ready),
            wants_feedback: true,
            ..Default::default()
        },
    }));
    wait_for(&mut rig, "buffer 2 shown", |r| {
        probe(r, 1).and_then(|p| p.current) == Some(2)
    });
    wait_for(&mut rig, "release of buffer 1", |r| {
        has_event(r, |e| matches!(e, SurfaceEvent::Release { buffer: 1 }))
    });
    settle(&rig, 1).expect("settles");
    let img = snapshot(&mut rig);
    assert!(
        near(px(&img, x0 + WIN_W / 2, y0 + WIN_H / 2), [255, 0, 0, 255]),
        "now blue: {:?}",
        px(&img, x0 + WIN_W / 2, y0 + WIN_H / 2)
    );
    assert!(
        near(
            px(&img, x0 + WIN_W - BLOCK / 2, y0 + WIN_H - BLOCK / 2),
            [255, 255, 255, 255]
        ),
        "white block bottom right"
    );

    let ready = producer
        .render(0, [1.0, 1.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], [0, 0], 0)
        .expect("render");
    rig.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 1,
        commit: Commit {
            serial: 3,
            attach: Attach::Buffer(1),
            damage: vec![FULL],
            ready: Some(ready),
            ..Default::default()
        },
    }));
    wait_for(&mut rig, "buffer 1 again", |r| {
        probe(r, 1).and_then(|p| p.current) == Some(1)
    });
    settle(&rig, 1).expect("settles");
    let img = snapshot(&mut rig);
    assert!(
        near(px(&img, x0 + WIN_W / 2, y0 + WIN_H / 2), [0, 255, 255, 255]),
        "yellow: {:?}",
        px(&img, x0 + WIN_W / 2, y0 + WIN_H / 2)
    );

    let pixels: Arc<Vec<u8>> = Arc::new([255u8, 0, 255, 255].repeat((WIN_W * WIN_H) as usize));
    let src = pixels.clone();
    let copy = Arc::new(move |r: [i32; 4], dst: &mut [u8], stride: usize| {
        for row in 0..r[3] as usize {
            let from = ((r[1] as usize + row) * WIN_W as usize + r[0] as usize) * 4;
            let n = r[2] as usize * 4;
            dst[row * stride..row * stride + n].copy_from_slice(&src[from..from + n]);
        }
        true
    });
    let (tx, rx) = mpsc::channel();
    rig.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer: 9,
        desc: ShmDesc {
            width: WIN_W,
            height: WIN_H,
            stride: WIN_W * 4,
            fourcc: drm_format::ARGB8888,
            bytes_per_pixel: 4,
            copy,
        },
        reply: Some(tx),
    }));
    rx.recv_timeout(Duration::from_secs(2))
        .expect("reply")
        .expect("shm import");
    let (sx, sy) = map(&mut rig, 2, -210.0);
    rig.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: 2,
        commit: Commit {
            serial: 1,
            attach: Attach::Buffer(9),
            ..Default::default()
        },
    }));
    wait_for(&mut rig, "release of the shm buffer", |r| {
        has_event(r, |e| matches!(e, SurfaceEvent::Release { buffer: 9 }))
    });
    wait_for(&mut rig, "the shm surface shown", |r| {
        probe(r, 2).is_some_and(|p| p.tex != 0)
    });
    settle(&rig, 1).expect("settles");
    let img = snapshot(&mut rig);
    let at = (sx + WIN_W / 2, sy + WIN_H / 2);
    assert!(
        near(px(&img, at.0, at.1), [255, 0, 255, 255]),
        "magenta: {:?}",
        px(&img, at.0, at.1)
    );
    drop(pixels);
    rig.finish().expect("clean shutdown");
}
